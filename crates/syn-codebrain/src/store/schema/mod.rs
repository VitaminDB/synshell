use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};

pub const SCHEMA_VERSION: i64 = 2;

const TABLES: &[&str] = &[
    "meta", "crates", "crate_deps", "files", "items", "edges", "embeddings", "vectors",
    "shadow_cards", "fts_items", "scip_symbols", "scip_refs", "scip_impls",
];

pub fn init_db(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
         CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )?;
    let stored: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| r.get(0))
        .optional()?;
    if let Some(newer) = stored.as_deref().and_then(|s| s.parse::<i64>().ok()).filter(|&v| v > SCHEMA_VERSION) {
        anyhow::bail!("индекс создан более новой версией syn-codebrain (схема {newer}, у этого процесса {SCHEMA_VERSION}): перезапустите сервер");
    }
    if stored.as_deref() != Some(SCHEMA_VERSION.to_string().as_str()) {
        for t in TABLES {
            conn.execute_batch(&format!("DROP TABLE IF EXISTS {t};"))?;
        }
    }
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

        CREATE TABLE IF NOT EXISTS crates (name TEXT PRIMARY KEY, rel_root TEXT NOT NULL);

        CREATE TABLE IF NOT EXISTS crate_deps (
            crate_name TEXT NOT NULL,
            dep_name TEXT NOT NULL,
            PRIMARY KEY (crate_name, dep_name)
        );

        CREATE TABLE IF NOT EXISTS files (
            path TEXT PRIMARY KEY,
            crate_name TEXT NOT NULL,
            module_path TEXT NOT NULL,
            language TEXT NOT NULL,
            mtime_ns INTEGER NOT NULL,
            size_bytes INTEGER NOT NULL,
            blake3 TEXT NOT NULL,
            line_count INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS items (
            id TEXT PRIMARY KEY,
            crate_name TEXT NOT NULL,
            file_path TEXT NOT NULL,
            module_path TEXT NOT NULL,
            name TEXT NOT NULL,
            qualified_name TEXT NOT NULL,
            kind TEXT NOT NULL,
            visibility TEXT NOT NULL,
            parent_type TEXT,
            impl_trait TEXT,
            start_line INTEGER NOT NULL,
            end_line INTEGER NOT NULL,
            signature TEXT NOT NULL,
            body TEXT NOT NULL,
            body_hash TEXT NOT NULL,
            norm_hash TEXT NOT NULL,
            norm_tokens TEXT NOT NULL,
            is_test INTEGER NOT NULL,
            embed_hash TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_items_file ON items(file_path);
        CREATE INDEX IF NOT EXISTS idx_items_crate ON items(crate_name);
        CREATE INDEX IF NOT EXISTS idx_items_name ON items(name);
        CREATE INDEX IF NOT EXISTS idx_items_qual ON items(qualified_name);
        CREATE INDEX IF NOT EXISTS idx_items_norm_hash ON items(norm_hash);
        CREATE INDEX IF NOT EXISTS idx_items_trait ON items(impl_trait);
        CREATE INDEX IF NOT EXISTS idx_items_body_hash ON items(body_hash);
        CREATE INDEX IF NOT EXISTS idx_items_embed_hash ON items(embed_hash);

        CREATE TABLE IF NOT EXISTS edges (
            from_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            target TEXT NOT NULL,
            tail TEXT NOT NULL
        );

        DROP INDEX IF EXISTS idx_edges_from;
        CREATE INDEX IF NOT EXISTS idx_edges_from_kind ON edges(from_id, kind);
        CREATE INDEX IF NOT EXISTS idx_edges_tail ON edges(kind, tail);

        CREATE TABLE IF NOT EXISTS vectors (
            content_hash TEXT NOT NULL,
            model TEXT NOT NULL,
            dim INTEGER NOT NULL,
            vec BLOB NOT NULL,
            PRIMARY KEY (content_hash, model)
        );

        CREATE TABLE IF NOT EXISTS shadow_cards (
            body_hash TEXT PRIMARY KEY,
            summary_ru TEXT NOT NULL,
            summary_en TEXT NOT NULL,
            domain_tags TEXT NOT NULL,
            reusable INTEGER NOT NULL DEFAULT 0,
            model TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS scip_symbols (
            symbol TEXT PRIMARY KEY,
            item_id TEXT,
            file_path TEXT NOT NULL,
            line INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_scip_symbols_item ON scip_symbols(item_id);

        CREATE TABLE IF NOT EXISTS scip_refs (
            symbol TEXT NOT NULL,
            file_path TEXT NOT NULL,
            line INTEGER NOT NULL,
            from_item TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_scip_refs_symbol ON scip_refs(symbol);
        CREATE INDEX IF NOT EXISTS idx_scip_refs_from ON scip_refs(from_item);

        CREATE TABLE IF NOT EXISTS scip_impls (
            impl_item TEXT NOT NULL,
            trait_symbol TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_scip_impls_trait ON scip_impls(trait_symbol);

        CREATE VIRTUAL TABLE IF NOT EXISTS fts_items USING fts5(
            item_id UNINDEXED,
            crate_name,
            name,
            qualified_tokens,
            signature_tokens,
            shadow_text,
            body_tokens,
            tokenize = 'unicode61 remove_diacritics 2'
        );
        ",
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', ?1)",
        [SCHEMA_VERSION.to_string()],
    )?;
    Ok(())
}
