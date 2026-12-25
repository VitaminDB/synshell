use std::collections::{HashMap, HashSet};

use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::parse::split_identifier_tokens;
use crate::store::{item_row, row_to_item, Store, StoredItem, ITEM_COLS, ITEM_SELECT, SHADOW_JOIN};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ItemFilter {
    pub crate_name: Option<String>,
    pub kind: Option<String>,
    pub pub_only: bool,
    pub include_tests: bool,
}

impl ItemFilter {
    pub fn is_trivial(&self) -> bool {
        self.crate_name.is_none() && self.kind.is_none() && !self.pub_only && self.include_tests
    }

    fn sql(&self) -> &'static str {
        "(?2 IS NULL OR i.crate_name = ?2) AND (?3 IS NULL OR i.kind = ?3)
         AND (?4 = 0 OR i.visibility = 'pub') AND (?5 = 1 OR i.is_test = 0)"
    }
}

pub struct SymbolMatch {
    pub items: Vec<StoredItem>,
    pub fuzzy: bool,
}

#[derive(Debug, Clone)]
pub struct NamedItemRow {
    pub file_path: String,
    pub name: String,
    pub kind: crate::parse::ItemKind,
    pub start_line: usize,
    pub is_test: bool,
}

impl Store {
    pub fn all_named_items(&self) -> Result<Vec<NamedItemRow>> {
        let mut st = self.conn.prepare(
            "SELECT file_path, name, kind, start_line, is_test FROM items
             WHERE kind NOT IN ('impl', 'use')
             ORDER BY file_path, start_line",
        )?;
        let rows = st.query_map([], |r| {
            let kind_s: String = r.get(2)?;
            Ok(NamedItemRow {
                file_path: r.get(0)?,
                name: r.get(1)?,
                kind: crate::parse::ItemKind::from_str(&kind_s),
                start_line: r.get::<_, i64>(3)? as usize,
                is_test: r.get::<_, i64>(4)? != 0,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn all_rust_file_stamps(&self) -> Result<HashMap<String, (i64, i64)>> {
        let mut st = self.conn.prepare("SELECT path, mtime_ns, size_bytes FROM files WHERE language = 'rust'")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))))?;
        Ok(rows.collect::<std::result::Result<HashMap<_, _>, _>>()?)
    }

    pub fn get_items_by_ids(&self, ids: &[String]) -> Result<HashMap<String, StoredItem>> {
        let mut out = HashMap::new();
        let mut st = self.conn.prepare(&format!("{ITEM_SELECT} WHERE i.id = ?1"))?;
        for id in ids {
            if let Some(it) = st.query_row([id], item_row).optional()? {
                out.insert(it.id.clone(), it);
            }
        }
        Ok(out)
    }

    pub fn get_item(&self, id: &str) -> Result<Option<StoredItem>> {
        Ok(self.conn.query_row(&format!("{ITEM_SELECT} WHERE i.id = ?1"), [id], item_row).optional()?)
    }

    pub fn items_by_crate(&self, crate_name: &str, pub_only: bool) -> Result<Vec<StoredItem>> {
        let sql = format!(
            "{ITEM_SELECT} WHERE i.crate_name = ?1 AND (?2 = 0 OR i.visibility = 'pub') AND i.is_test = 0
             ORDER BY i.file_path, i.start_line"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params![crate_name, pub_only as i64], item_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn items_by_file(&self, rel_path: &str) -> Result<Vec<StoredItem>> {
        let mut st = self.conn.prepare(&format!("{ITEM_SELECT} WHERE i.file_path = ?1 ORDER BY i.start_line"))?;
        let rows = st.query_map([rel_path], item_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn items_by_norm_hash(&self, norm_hash: &str) -> Result<Vec<StoredItem>> {
        let mut st = self.conn.prepare(&format!("{ITEM_SELECT} WHERE i.norm_hash = ?1"))?;
        let rows = st.query_map([norm_hash], item_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn find_items_by_symbol(&self, symbol: &str) -> Result<SymbolMatch> {
        let tail = format!("%::{symbol}");
        let exact_sql = format!(
            "{ITEM_SELECT} WHERE i.name = ?1 OR i.qualified_name = ?1 OR i.qualified_name LIKE ?2
             ORDER BY i.is_test, CASE WHEN i.qualified_name = ?1 THEN 0 WHEN i.name = ?1 THEN 1 ELSE 2 END,
                      i.file_path, i.start_line"
        );
        let mut st = self.conn.prepare(&exact_sql)?;
        let items = st.query_map(params![symbol, tail], item_row)?.collect::<std::result::Result<Vec<_>, _>>()?;
        if !items.is_empty() {
            return Ok(SymbolMatch { items, fuzzy: false });
        }
        let like = format!("%{symbol}%");
        let mut st = self.conn.prepare(&format!(
            "{ITEM_SELECT} WHERE i.qualified_name LIKE ?1 AND i.is_test = 0 ORDER BY length(i.name), i.file_path LIMIT 20"
        ))?;
        let items = st.query_map([like], item_row)?.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(SymbolMatch { items, fuzzy: true })
    }

    pub fn edges_to(&self, kind: &str, tail: &str) -> Result<Vec<(StoredItem, String)>> {
        let sql = format!(
            "SELECT DISTINCT e.target, {ITEM_COLS} FROM edges e JOIN items i ON i.id = e.from_id {SHADOW_JOIN}
             WHERE e.kind = ?1 AND e.tail = ?2
             ORDER BY i.is_test, i.crate_name, i.file_path, i.start_line"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params![kind, tail], |r| Ok((row_to_item(r, 1)?, r.get::<_, String>(0)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn edges_from(&self, from_id: &str, kind: &str) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT DISTINCT target FROM edges WHERE from_id = ?1 AND kind = ?2 ORDER BY target")?;
        let rows = st.query_map(params![from_id, kind], |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn caller_count(&self, name: &str) -> Result<usize> {
        let c: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT from_id) FROM edges WHERE kind = 'calls' AND tail = ?1",
            [name],
            |r| r.get(0),
        )?;
        Ok(c as usize)
    }

    pub fn all_fn_items(&self, crate_filter: Option<&str>, min_lines: usize, include_tests: bool) -> Result<Vec<StoredItem>> {
        let sql = format!(
            "{ITEM_SELECT} WHERE i.kind IN ('fn', 'method') AND (i.end_line - i.start_line) >= ?1
               AND (?2 IS NULL OR i.crate_name = ?2) AND (?3 = 1 OR i.is_test = 0)
             ORDER BY (i.end_line - i.start_line) DESC, i.id"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(
            params![min_lines.saturating_sub(1) as i64, crate_filter, include_tests as i64],
            item_row,
        )?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn type_items(&self, include_tests: bool) -> Result<Vec<StoredItem>> {
        let sql = format!(
            "{ITEM_SELECT} WHERE i.kind IN ('struct', 'enum') AND (?1 = 1 OR i.is_test = 0) ORDER BY i.id"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([include_tests as i64], item_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn match_edges_for_arch_enums(&self, keywords: &[String]) -> Result<Vec<(String, StoredItem)>> {
        let sql = format!(
            "SELECT DISTINCT e.target, {ITEM_COLS} FROM edges e JOIN items i ON i.id = e.from_id {SHADOW_JOIN}
             WHERE e.kind = 'matches' ORDER BY e.target, i.crate_name, i.file_path, i.start_line"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, row_to_item(r, 1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (target, item) = row?;
            let tl = target.to_ascii_lowercase();
            if keywords.iter().any(|k| tl.contains(&k.to_ascii_lowercase())) {
                out.push((target, item));
            }
        }
        Ok(out)
    }

    pub fn fts_search(&self, query: &str, top_k: usize, filter: &ItemFilter) -> Result<Vec<(String, f32)>> {
        let tokens: Vec<String> = split_identifier_tokens(query)
            .split_whitespace()
            .filter(|t| t.len() >= 2)
            .map(|t| format!("\"{}\"", t.replace('"', "")))
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT fts_items.item_id, -bm25(fts_items, 0.0, 0.5, 4.0, 3.0, 2.5, 3.5, 1.0) AS score
             FROM fts_items JOIN items i ON i.id = fts_items.item_id
             WHERE fts_items MATCH ?1 AND {}
             ORDER BY bm25(fts_items, 0.0, 0.5, 4.0, 3.0, 2.5, 3.5, 1.0)
             LIMIT ?6",
            filter.sql()
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(
            params![
                tokens.join(" OR "),
                filter.crate_name,
                filter.kind,
                filter.pub_only as i64,
                filter.include_tests as i64,
                top_k as i64
            ],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)? as f32)),
        )?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn ids_matching(&self, filter: &ItemFilter) -> Result<HashSet<String>> {
        let sql = format!("SELECT i.id FROM items i WHERE ?1 = ?1 AND {}", filter.sql());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(
            params![0, filter.crate_name, filter.kind, filter.pub_only as i64, filter.include_tests as i64],
            |r| r.get::<_, String>(0),
        )?;
        Ok(rows.collect::<std::result::Result<HashSet<_>, _>>()?)
    }
}
