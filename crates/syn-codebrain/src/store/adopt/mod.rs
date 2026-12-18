use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use rusqlite::{Connection, OpenFlags, OptionalExtension};

use super::schema::SCHEMA_VERSION;

pub fn versioned_name(stem: &str) -> String {
    format!("{stem}.v{SCHEMA_VERSION}.db")
}

fn legacy_path(db_path: &Path) -> Option<PathBuf> {
    let name = db_path.file_name()?.to_str()?;
    let stem = name.strip_suffix(&versioned_name(""))?;
    Some(db_path.with_file_name(format!("{stem}.db")))
}

pub fn adopt_legacy(db_path: &Path) -> Result<bool> {
    if db_path.exists() {
        return Ok(false);
    }
    let Some(old) = legacy_path(db_path).filter(|p| p.exists()) else {
        return Ok(false);
    };
    let conn = Connection::open_with_flags(&old, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(Duration::from_secs(60))?;
    let stored: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| r.get(0))
        .optional()
        .unwrap_or(None);
    if stored.as_deref() != Some(SCHEMA_VERSION.to_string().as_str()) {
        return Ok(false);
    }
    let part = db_path.with_extension(format!("part{}", std::process::id()));
    let _ = std::fs::remove_file(&part);
    let copied = conn.execute("VACUUM INTO ?1", [part.to_string_lossy().as_ref()]);
    drop(conn);
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&part);
        return Err(e.into());
    }
    if db_path.exists() {
        let _ = std::fs::remove_file(&part);
        return Ok(false);
    }
    std::fs::rename(&part, db_path)?;
    Ok(true)
}
