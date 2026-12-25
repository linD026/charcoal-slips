//! Minimal SQLite persistence for session PMM conversation memory (`.ccslips/ccslips.db`).
//!
//! Keeps the schema intentionally simple: a single `pmm_messages` table replaced atomically
//! inside a transaction when the app closes with a non-empty [`ConversationMemory`]. Closing
//! with an empty memory is a no-op so previously saved history is never wiped accidentally.

use crate::ai::endpoints::ollama::OllamaMessage;
use crate::ai::pmm::memory::ConversationMemory;
use rusqlite::{Connection, params};
use std::fs;
use std::path::Path;

const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS pmm_messages (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    role       TEXT NOT NULL,
    content    TEXT,
    thinking   TEXT,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS pmm_compression (
    id               INTEGER PRIMARY KEY CHECK (id = 1),
    summary          TEXT NOT NULL,
    compressed_count INTEGER NOT NULL,
    strategy         TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);
";

fn open_db(db_path: &Path) -> Result<Connection, String> {
    if let Some(parent) = db_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
    }
    let conn = Connection::open(db_path)
        .map_err(|e| format!("Failed to open {}: {}", db_path.display(), e))?;
    conn.execute_batch(SCHEMA_SQL)
        .map_err(|e| format!("Failed to initialize DB schema: {}", e))?;
    Ok(conn)
}

/// Persists `memory` into `db_path` if and only if `memory` is non-empty.
///
/// Returns `Ok(true)` when rows were written, or `Ok(false)` when skipped because `memory`
/// was empty (leaving any existing database untouched).
pub fn save_pmm_if_non_empty(db_path: &Path, memory: &ConversationMemory) -> Result<bool, String> {
    if memory.is_empty() {
        return Ok(false);
    }

    let mut conn = open_db(db_path)?;
    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed to start transaction: {}", e))?;
    tx.execute("DELETE FROM pmm_messages", [])
        .map_err(|e| format!("Failed to clear old PMM rows: {}", e))?;

    let now = chrono::Local::now().to_rfc3339();
    {
        let mut stmt = tx
            .prepare(
                "INSERT INTO pmm_messages (role, content, thinking, created_at) VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(|e| format!("Failed to prepare PMM insert: {}", e))?;
        for msg in memory.messages() {
            stmt.execute(params![msg.role, msg.content, msg.thinking, now])
                .map_err(|e| format!("Failed to insert PMM message: {}", e))?;
        }
    }

    tx.execute("DELETE FROM pmm_compression", [])
        .map_err(|e| format!("Failed to clear old PMM compression: {}", e))?;
    if let Some(summary) = memory.compressed_summary() {
        let strategy = memory.compression_strategy().unwrap_or("hybrid-llm");
        tx.execute(
            "INSERT INTO pmm_compression (id, summary, compressed_count, strategy, updated_at) VALUES (1, ?1, ?2, ?3, ?4)",
            params![summary, memory.compressed_count() as i64, strategy, now],
        )
        .map_err(|e| format!("Failed to insert PMM compression: {}", e))?;
    }

    tx.commit()
        .map_err(|e| format!("Failed to commit PMM save: {}", e))?;
    Ok(true)
}

/// Loads saved PMM messages from `db_path` into `memory` (respecting `memory`'s limits).
///
/// Returns `Ok(0)` when `db_path` does not yet exist.
pub fn load_pmm(db_path: &Path, memory: &mut ConversationMemory) -> Result<usize, String> {
    if !db_path.exists() {
        return Ok(0);
    }

    let conn = open_db(db_path)?;
    let mut stmt = conn
        .prepare("SELECT role, content, thinking FROM pmm_messages ORDER BY id ASC")
        .map_err(|e| format!("Failed to prepare PMM query: {}", e))?;

    let rows = stmt
        .query_map([], |row| {
            Ok(OllamaMessage {
                role: row.get(0)?,
                content: row.get(1)?,
                thinking: row.get(2)?,
                tool_calls: None,
                tool_call_id: None,
            })
        })
        .map_err(|e| format!("Failed to query PMM messages: {}", e))?;

    let mut messages = Vec::new();
    for row in rows {
        messages.push(row.map_err(|e| format!("Failed to decode PMM row: {}", e))?);
    }
    let count = messages.len();

    let comp = match conn.query_row(
        "SELECT summary, compressed_count, strategy FROM pmm_compression WHERE id = 1",
        [],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?.max(0) as usize,
                row.get::<_, String>(2)?,
            ))
        },
    ) {
        Ok(row) => Some(row),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(err) => return Err(format!("Failed to query PMM compression: {}", err)),
    };

    memory.restore_with_compression(messages, comp);
    Ok(count)
}

/// Permanently deletes all saved PMM rows and compression state from `db_path`.
///
/// Returns `Ok(0)` when `db_path` does not yet exist (never creates an empty DB file).
pub fn clear_pmm(db_path: &Path) -> Result<usize, String> {
    if !db_path.exists() {
        return Ok(0);
    }

    let conn = open_db(db_path)?;
    let _ = conn.execute("DELETE FROM pmm_compression", []);
    conn.execute("DELETE FROM pmm_messages", [])
        .map_err(|e| format!("Failed to clear PMM rows: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_pmm_save_is_noop_and_non_empty_round_trips() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join(".ccslips").join("ccslips.db");

        let empty = ConversationMemory::default();
        assert_eq!(save_pmm_if_non_empty(&db_path, &empty).unwrap(), false);
        assert!(!db_path.exists());

        let mut mem = ConversationMemory::new(10, 4096);
        mem.push_turn("Hello".into(), "Hi there!".into());
        mem.set_compression("User greeted assistant.".into(), 2, "hybrid-llm");
        assert_eq!(save_pmm_if_non_empty(&db_path, &mem).unwrap(), true);
        assert!(db_path.exists());

        // Saving an empty memory afterward must not wipe previously stored messages.
        assert_eq!(save_pmm_if_non_empty(&db_path, &empty).unwrap(), false);

        let mut restored = ConversationMemory::new(10, 4096);
        let loaded = load_pmm(&db_path, &mut restored).unwrap();
        assert_eq!(loaded, 2);
        assert_eq!(restored.len(), 2);
        assert_eq!(
            restored.compressed_summary(),
            Some("User greeted assistant.")
        );
        assert_eq!(restored.compressed_count(), 2);
        assert_eq!(restored.compression_strategy(), Some("hybrid-llm"));
        assert_eq!(restored.messages()[0].role, "user");
        assert_eq!(restored.messages()[0].content.as_deref(), Some("Hello"));
        assert_eq!(restored.messages()[1].role, "assistant");
        assert_eq!(restored.messages()[1].content.as_deref(), Some("Hi there!"));

        // Verify loading does not prematurely drop compressed rows that exceed max_chars.
        let mut big_mem = ConversationMemory::new(10, 4096);
        big_mem.push_turn("x".repeat(900), "y".repeat(900));
        big_mem.set_compression("compact".into(), 2, "hybrid-llm");
        save_pmm_if_non_empty(&db_path, &big_mem).unwrap();

        let mut tight = ConversationMemory::new(10, 1024);
        assert_eq!(load_pmm(&db_path, &mut tight).unwrap(), 2);
        assert_eq!(tight.len(), 2);
        assert_eq!(tight.compressed_count(), 2);
        assert_eq!(tight.compressed_summary(), Some("compact"));

        assert_eq!(clear_pmm(&db_path).unwrap(), 2);
        let mut after_clear = ConversationMemory::new(10, 4096);
        assert_eq!(load_pmm(&db_path, &mut after_clear).unwrap(), 0);
        assert!(after_clear.is_empty());

        let missing = tmp.path().join("missing.db");
        assert_eq!(clear_pmm(&missing).unwrap(), 0);
        assert!(!missing.exists());
    }
}
