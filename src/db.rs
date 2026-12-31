//! Shared SQLite connection and transaction helpers for `.ccslips/ccslips.db`.
//!
//! Each subsystem owns its own tables and schema SQL (e.g., AI PMM tables in
//! `src/ai/pmm/db.rs`, auto-scanned autocomplete tables in `src/autocomplete/auto_scan.rs`)
//! and routes DB access through [`open_db`], [`open_existing_db`], or [`with_db_tx`].

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use std::fs;
use std::path::Path;

const BUSY_TIMEOUT_MS: u64 = 5_000;

/// Opens (creating parent directories if needed) `db_path` and ensures `schema_sql` exists.
pub(crate) fn open_db(db_path: &Path, schema_sql: &str) -> Result<Connection, String> {
    if let Some(parent) = db_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
    }
    let conn = Connection::open(db_path)
        .map_err(|e| format!("Failed to open {}: {}", db_path.display(), e))?;
    conn.busy_timeout(std::time::Duration::from_millis(BUSY_TIMEOUT_MS))
        .map_err(|e| format!("Failed to configure busy timeout: {}", e))?;
    conn.execute_batch(schema_sql)
        .map_err(|e| format!("Failed to initialize DB schema: {}", e))?;
    Ok(conn)
}

/// Opens `db_path` with `flags` only if it already exists on disk (never creates an empty DB).
fn open_existing_with_flags(
    db_path: &Path,
    flags: OpenFlags,
) -> Result<Option<Connection>, String> {
    match std::fs::symlink_metadata(db_path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Failed to stat {}: {}", db_path.display(), e)),
    }
    let conn = Connection::open_with_flags(db_path, flags)
        .map_err(|e| format!("Failed to open {}: {}", db_path.display(), e))?;
    conn.busy_timeout(std::time::Duration::from_millis(BUSY_TIMEOUT_MS))
        .map_err(|e| format!("Failed to configure busy timeout: {}", e))?;
    Ok(Some(conn))
}

/// Opens `db_path` only if it already exists on disk (never creates an empty DB file).
pub(crate) fn open_existing_db(
    db_path: &Path,
    schema_sql: &str,
) -> Result<Option<Connection>, String> {
    let Some(conn) = open_existing_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?
    else {
        return Ok(None);
    };
    conn.execute_batch(schema_sql)
        .map_err(|e| format!("Failed to initialize DB schema: {}", e))?;
    Ok(Some(conn))
}

/// Opens `db_path` read-only without executing schema DDL (never creates or mutates the DB).
pub(crate) fn open_existing_db_readonly(db_path: &Path) -> Result<Option<Connection>, String> {
    open_existing_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

/// Returns `true` when `err` indicates a queried table does not yet exist in an older/partial DB.
pub(crate) fn is_missing_table_err(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, Some(msg))
            if e.code == rusqlite::ErrorCode::Unknown && msg.contains("no such table")
    )
}

/// Executes `f` inside an atomic SQLite `IMMEDIATE` transaction on `db_path` and commits on `Ok`.
pub(crate) fn with_db_tx<T, F>(db_path: &Path, schema_sql: &str, f: F) -> Result<T, String>
where
    F: FnOnce(&Transaction<'_>) -> Result<T, String>,
{
    let mut conn = open_db(db_path, schema_sql)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| format!("Failed to start transaction: {}", e))?;
    let out = f(&tx)?;
    tx.commit()
        .map_err(|e| format!("Failed to commit transaction: {}", e))?;
    Ok(out)
}
