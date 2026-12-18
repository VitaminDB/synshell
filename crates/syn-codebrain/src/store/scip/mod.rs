use std::collections::BTreeSet;

use anyhow::Result;
use rusqlite::params;

use crate::store::{item_row, Store, StoredItem, ITEM_COLS, SHADOW_JOIN};

pub struct ScipRef {
    pub symbol: String,
    pub file_path: String,
    pub line: usize,
    pub from_item: Option<String>,
}

#[derive(Default)]
pub struct ScipBatch {
    pub symbols: Vec<(String, Option<String>, String, usize)>,
    pub refs: Vec<ScipRef>,
    pub impls: Vec<(String, String)>,
}

pub struct RefSite {
    pub file_path: String,
    pub line: usize,
    pub from: Option<StoredItem>,
}

impl Store {
    pub fn replace_scip(&mut self, b: &ScipBatch, built_ns: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch("DELETE FROM scip_symbols; DELETE FROM scip_refs; DELETE FROM scip_impls;")?;
        {
            let mut st = tx.prepare("INSERT OR REPLACE INTO scip_symbols(symbol, item_id, file_path, line) VALUES (?1, ?2, ?3, ?4)")?;
            for (s, id, f, l) in &b.symbols {
                st.execute(params![s, id, f, *l as i64])?;
            }
            let mut st = tx.prepare("INSERT INTO scip_refs(symbol, file_path, line, from_item) VALUES (?1, ?2, ?3, ?4)")?;
            for r in &b.refs {
                st.execute(params![r.symbol, r.file_path, r.line as i64, r.from_item])?;
            }
            let mut st = tx.prepare("INSERT INTO scip_impls(impl_item, trait_symbol) VALUES (?1, ?2)")?;
            for (imp, tr) in &b.impls {
                st.execute(params![imp, tr])?;
            }
        }
        tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('scip_built_ns', ?1)", [built_ns.to_string()])?;
        tx.commit()?;
        Ok(())
    }

    pub fn has_scip(&self) -> bool {
        self.get_meta("scip_built_ns").ok().flatten().is_some()
    }

    pub fn scip_stale_files(&self) -> Result<BTreeSet<String>> {
        let built: i64 = self.get_meta("scip_built_ns")?.and_then(|s| s.parse().ok()).unwrap_or(i64::MAX);
        let mut st = self.conn.prepare("SELECT path FROM files WHERE mtime_ns > ?1")?;
        let rows = st.query_map([built], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<BTreeSet<_>, _>>()?)
    }

    pub fn scip_symbols_of(&self, item_id: &str) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT symbol FROM scip_symbols WHERE item_id = ?1")?;
        let rows = st.query_map([item_id], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn scip_refs_to(&self, symbol: &str) -> Result<Vec<RefSite>> {
        let sql = format!(
            "SELECT r.file_path, r.line, {ITEM_COLS} FROM scip_refs r LEFT JOIN items i ON i.id = r.from_item {SHADOW_JOIN}
             WHERE r.symbol = ?1 ORDER BY r.file_path, r.line"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([symbol], |r| {
            let from = match r.get::<_, Option<String>>(2)? {
                Some(_) => Some(crate::store::row_to_item(r, 2)?),
                None => None,
            };
            Ok(RefSite { file_path: r.get(0)?, line: r.get::<_, i64>(1)? as usize, from })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn scip_callees_of(&self, item_id: &str) -> Result<Vec<StoredItem>> {
        let sql = format!(
            "SELECT DISTINCT {ITEM_COLS} FROM scip_refs r JOIN scip_symbols d ON d.symbol = r.symbol
             JOIN items i ON i.id = d.item_id {SHADOW_JOIN}
             WHERE r.from_item = ?1 AND d.item_id != ?1 AND i.kind IN ('fn', 'method')
             ORDER BY i.crate_name, i.qualified_name"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([item_id], item_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn scip_referenced_items(&self, item_id: &str) -> Result<Vec<StoredItem>> {
        let sql = format!(
            "SELECT DISTINCT {ITEM_COLS} FROM scip_refs r JOIN scip_symbols d ON d.symbol = r.symbol
             JOIN items i ON i.id = d.item_id {SHADOW_JOIN}
             WHERE r.from_item = ?1 AND d.item_id != ?1
             ORDER BY i.kind, i.crate_name, i.qualified_name"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([item_id], item_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn scip_impls_of(&self, trait_symbol: &str) -> Result<Vec<StoredItem>> {
        let sql = format!(
            "SELECT {ITEM_COLS} FROM scip_impls m JOIN items i ON i.id = m.impl_item {SHADOW_JOIN}
             WHERE m.trait_symbol = ?1 ORDER BY i.is_test, i.crate_name, i.file_path"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([trait_symbol], item_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
}

pub fn utc_stamp(ns: i64) -> String {
    let secs = ns.div_euclid(1_000_000_000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC", rem / 3_600, rem % 3_600 / 60, rem % 60)
}
