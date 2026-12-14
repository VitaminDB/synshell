use anyhow::Result;
use rusqlite::Connection;

pub const SCHEMA_VERSION: i64 = 1;

pub fn init_db(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA foreign_keys = ON;
        PRAGMA temp_store = MEMORY;

        CREATE TABLE IF NOT EXISTS meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS crates (
            name TEXT PRIMARY KEY,
            rel_root TEXT NOT NULL
        );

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
            norm_tokens TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_items_file ON items(file_path);
        CREATE INDEX IF NOT EXISTS idx_items_crate ON items(crate_name);
        CREATE INDEX IF NOT EXISTS idx_items_name ON items(name);
        CREATE INDEX IF NOT EXISTS idx_items_norm_hash ON items(norm_hash);
        CREATE INDEX IF NOT EXISTS idx_items_trait ON items(impl_trait);

        CREATE TABLE IF NOT EXISTS edges (
            from_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            target TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_edges_from ON edges(from_id);
        CREATE INDEX IF NOT EXISTS idx_edges_target ON edges(kind, target);

        CREATE TABLE IF NOT EXISTS embeddings (
            item_id TEXT PRIMARY KEY,
            model TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            dim INTEGER NOT NULL,
            vec BLOB NOT NULL
        );

        CREATE TABLE IF NOT EXISTS shadow_cards (
            body_hash TEXT PRIMARY KEY,
            summary_ru TEXT NOT NULL,
            summary_en TEXT NOT NULL,
            domain_tags TEXT NOT NULL,
            reusable INTEGER NOT NULL DEFAULT 0,
            model TEXT NOT NULL
        );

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
