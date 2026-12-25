pub mod adopt;
pub mod embed;
pub mod items;
pub mod schema;
pub mod scip;
pub mod vectors;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::Result;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::parse::cargo::CrateInfo;
use crate::parse::{split_identifier_tokens, CodeItem, ItemKind, Visibility};

pub use embed::{embed_text_hash, format_item_for_embedding};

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
    pub is_test: bool,
    pub embed_hash: String,
    pub shadow_ru: Option<String>,
    pub shadow_en: Option<String>,
    pub domain_tags: Option<String>,
}

impl StoredItem {
    pub fn lines(&self) -> usize {
        self.end_line.saturating_sub(self.start_line) + 1
    }

    pub fn is_callable(&self) -> bool {
        matches!(self.kind, ItemKind::Fn | ItemKind::Method)
    }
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
    pub test_items: usize,
    pub edges: usize,
    pub embedded_items: usize,
    pub vectors: usize,
    pub shadow_cards: usize,
    pub scip_symbols: usize,
    pub embed_model: String,
    pub scip_built_at: Option<String>,
    #[serde(default)]
    pub scip_stale_files: usize,
}

macro_rules! item_cols {
    () => {
        "i.id, i.crate_name, i.file_path, i.module_path, i.name, i.qualified_name,
         i.kind, i.visibility, i.parent_type, i.impl_trait, i.start_line, i.end_line,
         i.signature, i.body, i.body_hash, i.norm_hash, i.norm_tokens, i.is_test, i.embed_hash,
         s.summary_ru, s.summary_en, s.domain_tags"
    };
}

macro_rules! shadow_join {
    () => {
        "LEFT JOIN shadow_cards s ON s.body_hash = i.body_hash"
    };
}

pub(crate) const ITEM_COLS: &str = item_cols!();
pub(crate) const SHADOW_JOIN: &str = shadow_join!();
pub(crate) const ITEM_SELECT: &str = concat!("SELECT ", item_cols!(), " FROM items i ", shadow_join!());

pub(crate) fn row_to_item(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<StoredItem> {
    let kind_s: String = r.get(at + 6)?;
    let vis_s: String = r.get(at + 7)?;
    Ok(StoredItem {
        id: r.get(at)?,
        crate_name: r.get(at + 1)?,
        file_path: r.get(at + 2)?,
        module_path: r.get(at + 3)?,
        name: r.get(at + 4)?,
        qualified_name: r.get(at + 5)?,
        kind: ItemKind::from_str(&kind_s),
        visibility: Visibility::from_str(&vis_s),
        parent_type: r.get(at + 8)?,
        impl_trait: r.get(at + 9)?,
        start_line: r.get::<_, i64>(at + 10)? as usize,
        end_line: r.get::<_, i64>(at + 11)? as usize,
        signature: r.get(at + 12)?,
        body: r.get(at + 13)?,
        body_hash: r.get(at + 14)?,
        norm_hash: r.get(at + 15)?,
        norm_tokens: r.get(at + 16)?,
        is_test: r.get::<_, i64>(at + 17)? != 0,
        embed_hash: r.get(at + 18)?,
        shadow_ru: r.get(at + 19)?,
        shadow_en: r.get(at + 20)?,
        domain_tags: r.get(at + 21)?,
    })
}

pub(crate) fn item_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredItem> {
    row_to_item(r, 0)
}

pub struct Store {
    pub(crate) conn: Connection,
}

impl Store {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if let Err(e) = adopt::adopt_legacy(db_path) {
            tracing::warn!("перенос прежнего индекса не удался: {e:#}");
        }
        let conn = Connection::open(db_path)?;
        conn.busy_timeout(std::time::Duration::from_secs(60))?;
        schema::init_db(&conn)?;
        let store = Self { conn };
        let cur_pv: i64 = crate::parse::PARSE_VERSION.parse().unwrap_or(0);
        let stored_pv: i64 = store.get_meta("parse_version")?.and_then(|s| s.parse().ok()).unwrap_or(0);
        if stored_pv < cur_pv {
            store.conn.execute("DELETE FROM files", [])?;
            store.set_meta("parse_version", crate::parse::PARSE_VERSION)?;
        }
        Ok(store)
    }

    pub fn open_readonly(db_path: &Path) -> Result<Option<Self>> {
        if !db_path.is_file() {
            return Ok(None);
        }
        let Ok(conn) = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX) else {
            return Ok(None);
        };
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
        let store = Self { conn };
        let sv = store.get_meta("schema_version").ok().flatten();
        let pv = store.get_meta("parse_version").ok().flatten();
        if sv.as_deref() != Some(schema::SCHEMA_VERSION.to_string().as_str())
            || pv.as_deref() != Some(crate::parse::PARSE_VERSION)
        {
            return Ok(None);
        }
        let files_count: i64 = store.conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0)).unwrap_or(0);
        if files_count == 0 {
            return Ok(None);
        }
        Ok(Some(store))
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)", params![key, value])?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn index_gen(&self) -> i64 {
        self.get_meta("index_gen").ok().flatten().and_then(|s| s.parse().ok()).unwrap_or(0)
    }

    pub fn bump_index_gen(&self) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES ('index_gen', '1')
             ON CONFLICT(key) DO UPDATE SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT)",
            [],
        )?;
        Ok(())
    }

    pub fn replace_crates(&mut self, crates: &[CrateInfo]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM crate_deps", [])?;
        tx.execute("DELETE FROM crates", [])?;
        {
            let mut st_c = tx.prepare("INSERT INTO crates(name, rel_root) VALUES (?1, ?2)")?;
            let mut st_d = tx.prepare("INSERT OR IGNORE INTO crate_deps(crate_name, dep_name) VALUES (?1, ?2)")?;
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
        let mut map: BTreeMap<String, CrateInfo> = BTreeMap::new();
        let mut st = self.conn.prepare("SELECT name, rel_root FROM crates ORDER BY name")?;
        for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (name, rel_root) = row?;
            map.insert(name.clone(), CrateInfo { name, rel_root, workspace_deps: Vec::new() });
        }
        let mut sd = self.conn.prepare("SELECT crate_name, dep_name FROM crate_deps ORDER BY dep_name")?;
        for row in sd.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (c, d) = row?;
            if let Some(info) = map.get_mut(&c) {
                info.workspace_deps.push(d);
            }
        }
        Ok(map.into_values().collect())
    }

    pub fn file_stamps(&self) -> Result<HashMap<String, FileStamp>> {
        let mut st = self.conn.prepare("SELECT path, mtime_ns, size_bytes, blake3 FROM files")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, FileStamp { mtime_ns: r.get(1)?, size_bytes: r.get(2)?, blake3: r.get(3)? }))
        })?;
        Ok(rows.collect::<std::result::Result<HashMap<_, _>, _>>()?)
    }

    pub fn file_stamps_for_crate(&self, crate_name: &str) -> Result<HashMap<String, (i64, i64)>> {
        let mut st = self.conn.prepare("SELECT path, mtime_ns, size_bytes FROM files WHERE crate_name = ?1 AND language = 'rust'")?;
        let rows = st.query_map([crate_name], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))))?;
        Ok(rows.collect::<std::result::Result<HashMap<_, _>, _>>()?)
    }

    pub fn touch_file(&self, rel_path: &str, mtime_ns: i64, size_bytes: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE files SET mtime_ns = ?2, size_bytes = ?3 WHERE path = ?1",
            params![rel_path, mtime_ns, size_bytes],
        )?;
        Ok(())
    }

    pub fn delete_file(&mut self, rel_path: &str) -> Result<Vec<String>> {
        let tx = self.conn.transaction()?;
        let ids = delete_file_tx(&tx, rel_path)?;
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
        let tx = self.conn.transaction()?;
        let old_ids = delete_file_tx(&tx, rel_path)?;
        tx.execute(
            "INSERT OR REPLACE INTO files(path, crate_name, module_path, language, mtime_ns, size_bytes, blake3, line_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![rel_path, crate_name, module_path, language, mtime_ns, size_bytes, blake3, line_count as i64],
        )?;
        {
            let mut st_item = tx.prepare(
                "INSERT OR REPLACE INTO items(
                    id, crate_name, file_path, module_path, name, qualified_name, kind, visibility,
                    parent_type, impl_trait, start_line, end_line, signature, body, body_hash, norm_hash,
                    norm_tokens, is_test, embed_hash
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
            )?;
            let mut st_edge = tx.prepare("INSERT INTO edges(from_id, kind, target, tail) VALUES (?1, ?2, ?3, ?4)")?;
            let mut st_shadow =
                tx.prepare("SELECT summary_ru, summary_en, domain_tags FROM shadow_cards WHERE body_hash = ?1")?;
            for it in items {
                let shadow: Option<(String, String, String)> = st_shadow
                    .query_row([&it.body_hash], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .optional()?;
                let stored = stored_from_code(it, shadow.clone());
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
                    it.is_test as i64,
                    stored.embed_hash,
                ])?;
                for e in &it.edges {
                    st_edge.execute(params![it.id, e.kind.as_str(), e.target, edge_tail(&e.target)])?;
                }
                insert_fts(&tx, &stored)?;
            }
        }
        tx.commit()?;
        Ok(old_ids)
    }

    pub fn stats(&self) -> Result<StoreStats> {
        let count = |sql: &str| -> Result<usize> {
            let n: i64 = self.conn.query_row(sql, [], |r| r.get(0))?;
            Ok(n as usize)
        };
        let embed_model = self.get_meta("embed_model")?.unwrap_or_else(|| "none".into());
        let embedded_items = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM items i JOIN vectors v ON v.content_hash = i.embed_hash AND v.model = ?1",
                [&embed_model],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize;
        Ok(StoreStats {
            crates: count("SELECT COUNT(*) FROM crates")?,
            files: count("SELECT COUNT(*) FROM files")?,
            items: count("SELECT COUNT(*) FROM items")?,
            test_items: count("SELECT COUNT(*) FROM items WHERE is_test = 1")?,
            edges: count("SELECT COUNT(*) FROM edges")?,
            embedded_items,
            vectors: count("SELECT COUNT(*) FROM vectors")?,
            shadow_cards: count("SELECT COUNT(*) FROM shadow_cards")?,
            scip_symbols: count("SELECT COUNT(*) FROM scip_symbols")?,
            embed_model,
            scip_built_at: self.get_meta("scip_built_ns")?.and_then(|s| s.parse::<i64>().ok()).map(scip::utc_stamp),
            scip_stale_files: if self.has_scip() { self.scip_stale_files()?.len() } else { 0 },
        })
    }
}

fn delete_file_tx(tx: &rusqlite::Transaction<'_>, rel_path: &str) -> Result<Vec<String>> {
    let ids: Vec<String> = {
        let mut st = tx.prepare("SELECT id FROM items WHERE file_path = ?1")?;
        let rows = st.query_map([rel_path], |r| r.get(0))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()?
    };
    for id in &ids {
        tx.execute("DELETE FROM edges WHERE from_id = ?1", [id])?;
        tx.execute("DELETE FROM fts_items WHERE item_id = ?1", [id])?;
    }
    tx.execute("DELETE FROM items WHERE file_path = ?1", [rel_path])?;
    tx.execute("DELETE FROM files WHERE path = ?1", [rel_path])?;
    Ok(ids)
}

pub(crate) fn insert_fts(tx: &Connection, it: &StoredItem) -> Result<()> {
    let shadow_text = match (&it.shadow_ru, &it.shadow_en, &it.domain_tags) {
        (Some(ru), Some(en), tags) => format!("{ru} {en} {}", tags.as_deref().unwrap_or("")),
        _ => String::new(),
    };
    let body_snippet = &it.body[..it.body.floor_char_boundary(2400)];
    tx.execute(
        "INSERT INTO fts_items(item_id, crate_name, name, qualified_tokens, signature_tokens, shadow_text, body_tokens)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            it.id,
            it.crate_name,
            split_identifier_tokens(&it.name),
            split_identifier_tokens(&it.qualified_name),
            split_identifier_tokens(&it.signature),
            shadow_text,
            split_identifier_tokens(body_snippet),
        ],
    )?;
    Ok(())
}

pub fn edge_tail(target: &str) -> &str {
    let t = target.strip_prefix('.').unwrap_or(target);
    t.rsplit("::").next().unwrap_or(t)
}

fn stored_from_code(it: &CodeItem, shadow: Option<(String, String, String)>) -> StoredItem {
    let (shadow_ru, shadow_en, domain_tags) = match shadow {
        Some((ru, en, tags)) => (Some(ru), Some(en), Some(tags)),
        None => (None, None, None),
    };
    let mut s = StoredItem {
        id: it.id.clone(),
        crate_name: it.crate_name.clone(),
        file_path: it.file_path.clone(),
        module_path: it.module_path.clone(),
        name: it.name.clone(),
        qualified_name: it.qualified_name.clone(),
        kind: it.kind,
        visibility: it.visibility,
        parent_type: it.parent_type.clone(),
        impl_trait: it.impl_trait.clone(),
        start_line: it.start_line,
        end_line: it.end_line,
        signature: it.signature.clone(),
        body: it.body.clone(),
        body_hash: it.body_hash.clone(),
        norm_hash: it.norm_hash.clone(),
        norm_tokens: it.norm_tokens.clone(),
        is_test: it.is_test,
        embed_hash: String::new(),
        shadow_ru,
        shadow_en,
        domain_tags,
    };
    s.embed_hash = embed_text_hash(&s);
    s
}
