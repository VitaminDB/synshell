pub mod schema;
pub mod vectors;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::parse::cargo::CrateInfo;
use crate::parse::{split_identifier_tokens, CodeItem, ItemKind, Visibility};
use crate::store::vectors::{blob_to_vec, vec_to_blob, VectorIndex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredItem {
    pub id: String,
    pub crate_name: String,
    pub file_path: String,
    pub module_path: String,
    pub name: String,
    pub qualified_name: String,
    pub kind: ItemKind,
    pub visibility: Visibility,
    pub parent_type: Option<String>,
    pub impl_trait: Option<String>,
    pub start_line: usize,
    pub end_line: usize,
    pub signature: String,
    pub body: String,
    pub body_hash: String,
    pub norm_hash: String,
    pub norm_tokens: String,
    pub shadow_ru: Option<String>,
    pub shadow_en: Option<String>,
    pub domain_tags: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowCard {
    pub body_hash: String,
    pub summary_ru: String,
    pub summary_en: String,
    pub domain_tags: String,
    pub reusable: bool,
    pub model: String,
}

#[derive(Debug, Clone)]
pub struct FileStamp {
    pub mtime_ns: i64,
    pub size_bytes: i64,
    pub blake3: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreStats {
    pub crates: usize,
    pub files: usize,
    pub items: usize,
    pub edges: usize,
    pub embeddings: usize,
    pub shadow_cards: usize,
    pub embed_model: String,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        schema::init_db(&conn)?;
        Ok(Self { conn })
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn replace_crates(&mut self, crates: &[CrateInfo]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM crate_deps", [])?;
        tx.execute("DELETE FROM crates", [])?;
        {
            let mut st_c = tx.prepare("INSERT INTO crates(name, rel_root) VALUES (?1, ?2)")?;
            let mut st_d = tx.prepare(
                "INSERT OR IGNORE INTO crate_deps(crate_name, dep_name) VALUES (?1, ?2)",
            )?;
            for c in crates {
                st_c.execute(params![c.name, c.rel_root])?;
                for d in &c.workspace_deps {
                    st_d.execute(params![c.name, d])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_crates(&self) -> Result<Vec<CrateInfo>> {
        let mut st = self
            .conn
            .prepare("SELECT name, rel_root FROM crates ORDER BY name")?;
        let mut map: BTreeMap<String, CrateInfo> = BTreeMap::new();
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (name, rel_root) = row?;
            map.insert(
                name.clone(),
                CrateInfo {
                    name,
                    rel_root,
                    workspace_deps: Vec::new(),
                },
            );
        }
        let mut sd = self
            .conn
            .prepare("SELECT crate_name, dep_name FROM crate_deps ORDER BY dep_name")?;
        let drows = sd.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in drows {
            let (c, d) = row?;
            if let Some(info) = map.get_mut(&c) {
                info.workspace_deps.push(d);
            }
        }
        Ok(map.into_values().collect())
    }

    pub fn file_stamps(&self) -> Result<HashMap<String, FileStamp>> {
        let mut st = self
            .conn
            .prepare("SELECT path, mtime_ns, size_bytes, blake3 FROM files")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                FileStamp {
                    mtime_ns: r.get(1)?,
                    size_bytes: r.get(2)?,
                    blake3: r.get(3)?,
                },
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (p, s) = row?;
            out.insert(p, s);
        }
        Ok(out)
    }

    pub fn delete_file(&mut self, rel_path: &str) -> Result<Vec<String>> {
        let mut st = self
            .conn
            .prepare("SELECT id FROM items WHERE file_path = ?1")?;
        let ids: Vec<String> = st
            .query_map([rel_path], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(st);
        let tx = self.conn.transaction()?;
        for id in &ids {
            tx.execute("DELETE FROM edges WHERE from_id = ?1", [id])?;
            tx.execute("DELETE FROM embeddings WHERE item_id = ?1", [id])?;
            tx.execute("DELETE FROM fts_items WHERE item_id = ?1", [id])?;
        }
        tx.execute("DELETE FROM items WHERE file_path = ?1", [rel_path])?;
        tx.execute("DELETE FROM files WHERE path = ?1", [rel_path])?;
        tx.commit()?;
        Ok(ids)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_file(
        &mut self,
        rel_path: &str,
        crate_name: &str,
        module_path: &str,
        language: &str,
        mtime_ns: i64,
        size_bytes: i64,
        blake3: &str,
        line_count: usize,
        items: &[CodeItem],
    ) -> Result<Vec<String>> {
        let old_ids = self.delete_file(rel_path)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO files(path, crate_name, module_path, language, mtime_ns, size_bytes, blake3, line_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                rel_path,
                crate_name,
                module_path,
                language,
                mtime_ns,
                size_bytes,
                blake3,
                line_count as i64
            ],
        )?;
        {
            let mut st_item = tx.prepare(
                "INSERT OR REPLACE INTO items(
                    id, crate_name, file_path, module_path, name, qualified_name, kind, visibility,
                    parent_type, impl_trait, start_line, end_line, signature, body, body_hash, norm_hash, norm_tokens
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            )?;
            let mut st_edge =
                tx.prepare("INSERT INTO edges(from_id, kind, target) VALUES (?1, ?2, ?3)")?;
            let mut st_fts = tx.prepare(
                "INSERT INTO fts_items(item_id, crate_name, name, qualified_tokens, signature_tokens, shadow_text, body_tokens)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let mut st_shadow = tx.prepare(
                "SELECT summary_ru, summary_en, domain_tags FROM shadow_cards WHERE body_hash = ?1",
            )?;
            for it in items {
                st_item.execute(params![
                    it.id,
                    it.crate_name,
                    it.file_path,
                    it.module_path,
                    it.name,
                    it.qualified_name,
                    it.kind.as_str(),
                    it.visibility.as_str(),
                    it.parent_type,
                    it.impl_trait,
                    it.start_line as i64,
                    it.end_line as i64,
                    it.signature,
                    it.body,
                    it.body_hash,
                    it.norm_hash,
                    it.norm_tokens,
                ])?;
                for e in &it.edges {
                    st_edge.execute(params![it.id, e.kind.as_str(), e.target])?;
                }
                let shadow_text = st_shadow
                    .query_row([&it.body_hash], |r| {
                        let ru: String = r.get(0)?;
                        let en: String = r.get(1)?;
                        let tags: String = r.get(2)?;
                        Ok(format!("{ru} {en} {tags}"))
                    })
                    .optional()?
                    .unwrap_or_default();
                let body_snippet = if it.body.len() > 2400 {
                    &it.body[..it.body.floor_char_boundary(2400)]
                } else {
                    &it.body
                };
                st_fts.execute(params![
                    it.id,
                    it.crate_name,
                    split_identifier_tokens(&it.name),
                    split_identifier_tokens(&it.qualified_name),
                    split_identifier_tokens(&it.signature),
                    shadow_text,
                    split_identifier_tokens(body_snippet),
                ])?;
            }
        }
        tx.commit()?;
        Ok(old_ids)
    }

    pub fn upsert_embedding(
        &self,
        item_id: &str,
        model: &str,
        content_hash: &str,
        vec: &[f32],
    ) -> Result<()> {
        let blob = vec_to_blob(vec);
        self.conn.execute(
            "INSERT OR REPLACE INTO embeddings(item_id, model, content_hash, dim, vec)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![item_id, model, content_hash, vec.len() as i64, blob],
        )?;
        Ok(())
    }

    pub fn upsert_shadow_card(&mut self, card: &ShadowCard) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO shadow_cards(body_hash, summary_ru, summary_en, domain_tags, reusable, model)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                card.body_hash,
                card.summary_ru,
                card.summary_en,
                card.domain_tags,
                if card.reusable { 1 } else { 0 },
                card.model
            ],
        )?;
        let shadow_text = format!("{} {} {}", card.summary_ru, card.summary_en, card.domain_tags);
        let mut st = tx.prepare(
            "SELECT id, crate_name, name, qualified_name, signature, body FROM items WHERE body_hash = ?1",
        )?;
        let affected: Vec<(String, String, String, String, String, String)> = st
            .query_map([&card.body_hash], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(st);
        for (id, crate_name, name, qualified, sig, body) in affected {
            tx.execute("DELETE FROM fts_items WHERE item_id = ?1", [&id])?;
            let snip = if body.len() > 2400 {
                &body[..body.floor_char_boundary(2400)]
            } else {
                &body
            };
            tx.execute(
                "INSERT INTO fts_items(item_id, crate_name, name, qualified_tokens, signature_tokens, shadow_text, body_tokens)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    crate_name,
                    split_identifier_tokens(&name),
                    split_identifier_tokens(&qualified),
                    split_identifier_tokens(&sig),
                    shadow_text,
                    split_identifier_tokens(snip),
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn items_needing_embedding(&self, model: &str) -> Result<Vec<StoredItem>> {
        let mut st = self.conn.prepare(
            "SELECT i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                    i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                    i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                    s.summary_ru, s.summary_en, s.domain_tags, e.model, e.content_hash
             FROM items i
             LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
             LEFT JOIN embeddings e ON e.item_id = i.id",
        )?;
        let rows = st.query_map([], |r| {
            let item = row_to_stored_item(r)?;
            let emodel: Option<String> = r.get(20)?;
            let ehash: Option<String> = r.get(21)?;
            Ok((item, emodel, ehash))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (item, emodel, ehash) = row?;
            let want_hash = embedding_content_hash(&item);
            if emodel.as_deref() != Some(model) || ehash.as_deref() != Some(&want_hash) {
                out.push(item);
            }
        }
        Ok(out)
    }

    pub fn items_needing_shadow(&self, limit: usize) -> Result<Vec<StoredItem>> {
        let mut st = self.conn.prepare(
            "SELECT i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                    i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                    i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                    NULL, NULL, NULL
             FROM items i
             LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
             WHERE s.body_hash IS NULL
               AND i.kind IN ('fn', 'method', 'trait', 'struct', 'enum')
             GROUP BY i.body_hash
             ORDER BY CASE i.visibility WHEN 'pub' THEN 0 WHEN 'pub(crate)' THEN 1 ELSE 2 END,
                      (i.end_line - i.start_line) DESC
             LIMIT ?1",
        )?;
        let rows = st.query_map([limit as i64], row_to_stored_item)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn load_vector_index(&self, model: &str) -> Result<VectorIndex> {
        let mut st = self.conn.prepare(
            "SELECT item_id, dim, vec FROM embeddings WHERE model = ?1",
        )?;
        let mut idx = VectorIndex::new(0);
        let rows = st.query_map([model], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)? as usize,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?;
        for row in rows {
            let (id, dim, blob) = row?;
            let v = blob_to_vec(&blob);
            if v.len() == dim {
                idx.upsert(id, &v);
            }
        }
        Ok(idx)
    }

    pub fn fts_search(&self, query: &str, top_k: usize) -> Result<Vec<(String, f32)>> {
        let tokens: Vec<String> = split_identifier_tokens(query)
            .split_whitespace()
            .filter(|t| t.len() >= 2)
            .map(|t| format!("\"{}\"", t.replace('"', "")))
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let expr = tokens.join(" OR ");
        let mut st = self.conn.prepare(
            "SELECT item_id, -bm25(fts_items, 1.0, 4.0, 3.0, 2.5, 3.5, 1.0) AS score
             FROM fts_items
             WHERE fts_items MATCH ?1
             ORDER BY bm25(fts_items, 1.0, 4.0, 3.0, 2.5, 3.5, 1.0)
             LIMIT ?2",
        )?;
        let rows = st.query_map(params![expr, top_k as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)? as f32))
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn get_items_by_ids(&self, ids: &[String]) -> Result<HashMap<String, StoredItem>> {
        let mut out = HashMap::new();
        let mut st = self.conn.prepare(
            "SELECT i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                    i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                    i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                    s.summary_ru, s.summary_en, s.domain_tags
             FROM items i
             LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
             WHERE i.id = ?1",
        )?;
        for id in ids {
            if let Some(it) = st.query_row([id], row_to_stored_item).optional()? {
                out.insert(it.id.clone(), it);
            }
        }
        Ok(out)
    }

    pub fn items_by_crate(&self, crate_name: &str, pub_only: bool) -> Result<Vec<StoredItem>> {
        let sql = if pub_only {
            "SELECT i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                    i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                    i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                    s.summary_ru, s.summary_en, s.domain_tags
             FROM items i
             LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
             WHERE i.crate_name = ?1 AND i.visibility = 'pub'
             ORDER BY i.file_path, i.start_line"
        } else {
            "SELECT i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                    i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                    i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                    s.summary_ru, s.summary_en, s.domain_tags
             FROM items i
             LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
             WHERE i.crate_name = ?1
             ORDER BY i.file_path, i.start_line"
        };
        let mut st = self.conn.prepare(sql)?;
        let rows = st.query_map([crate_name], row_to_stored_item)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn items_by_norm_hash(&self, norm_hash: &str) -> Result<Vec<StoredItem>> {
        let mut st = self.conn.prepare(
            "SELECT i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                    i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                    i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                    s.summary_ru, s.summary_en, s.domain_tags
             FROM items i
             LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
             WHERE i.norm_hash = ?1",
        )?;
        let rows = st.query_map([norm_hash], row_to_stored_item)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn find_items_by_symbol(&self, symbol: &str) -> Result<Vec<StoredItem>> {
        let pattern = format!("%{symbol}%");
        let mut st = self.conn.prepare(
            "SELECT i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                    i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                    i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                    s.summary_ru, s.summary_en, s.domain_tags
             FROM items i
             LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
             WHERE i.name = ?1 OR i.qualified_name = ?1 OR i.qualified_name LIKE ?2
             ORDER BY CASE WHEN i.name = ?1 THEN 0 WHEN i.qualified_name = ?1 THEN 1 ELSE 2 END,
                      i.file_path, i.start_line
             LIMIT 50",
        )?;
        let rows = st.query_map(params![symbol, pattern], row_to_stored_item)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn edges_to(&self, kind: &str, target: &str) -> Result<Vec<StoredItem>> {
        let tail = format!("%::{target}");
        let mut st = self.conn.prepare(
            "SELECT DISTINCT i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                    i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                    i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                    s.summary_ru, s.summary_en, s.domain_tags
             FROM edges e
             JOIN items i ON i.id = e.from_id
             LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
             WHERE e.kind = ?1 AND (e.target = ?2 OR e.target LIKE ?3)
             ORDER BY i.crate_name, i.file_path, i.start_line
             LIMIT 100",
        )?;
        let rows = st.query_map(params![kind, target, tail], row_to_stored_item)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn edges_from(&self, from_id: &str, kind: &str) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT target FROM edges WHERE from_id = ?1 AND kind = ?2 ORDER BY target",
        )?;
        let rows = st.query_map(params![from_id, kind], |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn caller_count(&self, name: &str) -> Result<usize> {
        let tail = format!("%::{name}");
        let c: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT from_id) FROM edges WHERE kind = 'calls' AND (target = ?1 OR target LIKE ?2)",
            params![name, tail],
            |r| r.get(0),
        )?;
        Ok(c as usize)
    }

    pub fn stats(&self) -> Result<StoreStats> {
        let count = |tbl: &str| -> Result<usize> {
            let n: i64 = self
                .conn
                .query_row(&format!("SELECT COUNT(*) FROM {tbl}"), [], |r| r.get(0))?;
            Ok(n as usize)
        };
        let embed_model = self
            .get_meta("embed_model")?
            .unwrap_or_else(|| "none".into());
        Ok(StoreStats {
            crates: count("crates")?,
            files: count("files")?,
            items: count("items")?,
            edges: count("edges")?,
            embeddings: count("embeddings")?,
            shadow_cards: count("shadow_cards")?,
            embed_model,
        })
    }

    pub fn all_fn_items(
        &self,
        crate_filter: Option<&str>,
        min_lines: usize,
    ) -> Result<Vec<StoredItem>> {
        let min_span = min_lines.saturating_sub(1) as i64;
        if let Some(cr) = crate_filter {
            let mut st = self.conn.prepare(
                "SELECT i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                        i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                        i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                        s.summary_ru, s.summary_en, s.domain_tags
                 FROM items i
                 LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
                 WHERE i.kind IN ('fn', 'method')
                   AND (i.end_line - i.start_line) >= ?1
                   AND i.crate_name = ?2
                 ORDER BY (i.end_line - i.start_line) DESC",
            )?;
            let rows = st.query_map(params![min_span, cr], row_to_stored_item)?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        } else {
            let mut st = self.conn.prepare(
                "SELECT i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                        i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                        i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                        s.summary_ru, s.summary_en, s.domain_tags
                 FROM items i
                 LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
                 WHERE i.kind IN ('fn', 'method')
                   AND (i.end_line - i.start_line) >= ?1
                 ORDER BY (i.end_line - i.start_line) DESC",
            )?;
            let rows = st.query_map(params![min_span], row_to_stored_item)?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        }
    }

    pub fn match_edges_for_arch_enums(&self, keywords: &[&str]) -> Result<Vec<(String, StoredItem)>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT e.target,
                    i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
                    i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
                    i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens,
                    s.summary_ru, s.summary_en, s.domain_tags
             FROM edges e
             JOIN items i ON i.id = e.from_id
             LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash
             WHERE e.kind = 'matches'
             ORDER BY e.target, i.crate_name, i.file_path, i.start_line",
        )?;
        let rows = st.query_map([], |r| {
            let target: String = r.get(0)?;
            let kind_s: String = r.get(7)?;
            let vis_s: String = r.get(8)?;
            let item = StoredItem {
                id: r.get(1)?,
                crate_name: r.get(2)?,
                file_path: r.get(3)?,
                module_path: r.get(4)?,
                name: r.get(5)?,
                qualified_name: r.get(6)?,
                kind: ItemKind::from_str(&kind_s),
                visibility: Visibility::from_str(&vis_s),
                parent_type: r.get(9)?,
                impl_trait: r.get(10)?,
                start_line: r.get::<_, i64>(11)? as usize,
                end_line: r.get::<_, i64>(12)? as usize,
                signature: r.get(13)?,
                body: r.get(14)?,
                body_hash: r.get(15)?,
                norm_hash: r.get(16)?,
                norm_tokens: r.get(17)?,
                shadow_ru: r.get(18)?,
                shadow_en: r.get(19)?,
                domain_tags: r.get(20)?,
            };
            Ok((target, item))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (target, item) = row?;
            let tl = target.to_ascii_lowercase();
            if keywords.iter().any(|k| tl.contains(k)) {
                out.push((target, item));
            }
        }
        Ok(out)
    }
}

pub fn format_item_for_embedding(item: &StoredItem) -> String {
    let mut parts = Vec::new();
    parts.push(format!(
        "[{} | {} | {} | {}:{}..{}]",
        item.crate_name,
        item.kind.as_str(),
        item.visibility.as_str(),
        item.file_path,
        item.start_line,
        item.end_line
    ));
    parts.push(format!("path: {}", item.qualified_name));
    if let Some(tr) = &item.impl_trait {
        parts.push(format!("impl_trait: {tr}"));
    }
    parts.push(format!("signature: {}", item.signature));
    if let Some(ru) = &item.shadow_ru {
        parts.push(format!("summary_ru: {ru}"));
    }
    if let Some(en) = &item.shadow_en {
        parts.push(format!("summary_en: {en}"));
    }
    if let Some(tags) = &item.domain_tags {
        if !tags.is_empty() {
            parts.push(format!("tags: {tags}"));
        }
    }
    let body_cap = 3200;
    let body = if item.body.len() > body_cap {
        &item.body[..item.body.floor_char_boundary(body_cap)]
    } else {
        &item.body
    };
    parts.push(body.to_string());
    parts.join("\n")
}

pub fn embedding_content_hash(item: &StoredItem) -> String {
    let text = format_item_for_embedding(item);
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

fn row_to_stored_item(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredItem> {
    let kind_s: String = r.get(6)?;
    let vis_s: String = r.get(7)?;
    Ok(StoredItem {
        id: r.get(0)?,
        crate_name: r.get(1)?,
        file_path: r.get(2)?,
        module_path: r.get(3)?,
        name: r.get(4)?,
        qualified_name: r.get(5)?,
        kind: ItemKind::from_str(&kind_s),
        visibility: Visibility::from_str(&vis_s),
        parent_type: r.get(8)?,
        impl_trait: r.get(9)?,
        start_line: r.get::<_, i64>(10)? as usize,
        end_line: r.get::<_, i64>(11)? as usize,
        signature: r.get(12)?,
        body: r.get(13)?,
        body_hash: r.get(14)?,
        norm_hash: r.get(15)?,
        norm_tokens: r.get(16)?,
        shadow_ru: r.get(17)?,
        shadow_en: r.get(18)?,
        domain_tags: r.get(19)?,
    })
}
