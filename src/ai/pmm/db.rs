//! Session-scoped SQLite persistence for PMM conversation memory (`.ccslips/ccslips.db`).
//!
//! Stores per-session rows inside `pmm_messages` and `pmm_compression` keyed by `session_id`
//! (clean schema with no legacy migration). Writes happen atomically inside a transaction on
//! session switch and normal app exit; saving an empty memory for an existing session preserves
//! previously stored rows unless explicitly cleared.

use crate::ai::endpoints::types::OllamaMessage;
use crate::ai::pmm::memory::ConversationMemory;
use crate::db::{is_missing_table_err, open_existing_db_readonly, with_db_tx};
use rusqlite::{Connection, Params, Row, Transaction, params};
use std::path::Path;

pub(crate) const PMM_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS pmm_messages (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL,
    role       TEXT NOT NULL,
    content    TEXT,
    thinking   TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_pmm_messages_session
    ON pmm_messages(session_id, id);
CREATE TABLE IF NOT EXISTS pmm_compression (
    session_id       TEXT PRIMARY KEY,
    summary          TEXT NOT NULL,
    compressed_count INTEGER NOT NULL,
    strategy         TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);
";

/// Writes `memory` for `session_id` inside an already-open transaction.
///
/// When `skip_if_empty` is `true` and `memory` is empty, existing rows for `session_id` are
/// left untouched (protecting history against accidental empty exit saves).
pub(crate) fn save_pmm_in_tx(
    tx: &Transaction<'_>,
    session_id: &str,
    memory: &ConversationMemory,
    now: &str,
    skip_if_empty: bool,
) -> Result<bool, String> {
    if skip_if_empty && memory.is_empty() {
        return Ok(false);
    }

    tx.execute(
        "DELETE FROM pmm_messages WHERE session_id = ?1",
        params![session_id],
    )
    .map_err(|e| format!("Failed to clear old PMM rows: {}", e))?;

    {
        let mut stmt = tx
            .prepare(
                "INSERT INTO pmm_messages (session_id, role, content, thinking, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(|e| format!("Failed to prepare PMM insert: {}", e))?;
        for msg in memory.messages() {
            stmt.execute(params![
                session_id,
                msg.role,
                msg.content,
                msg.thinking,
                now
            ])
            .map_err(|e| format!("Failed to insert PMM message: {}", e))?;
        }
    }

    tx.execute(
        "DELETE FROM pmm_compression WHERE session_id = ?1",
        params![session_id],
    )
    .map_err(|e| format!("Failed to clear old PMM compression: {}", e))?;
    if let Some(summary) = memory.compressed_summary() {
        let strategy = memory.compression_strategy().unwrap_or("hybrid-llm");
        tx.execute(
            "INSERT INTO pmm_compression (session_id, summary, compressed_count, strategy, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                session_id,
                summary,
                memory.compressed_count() as i64,
                strategy,
                now
            ],
        )
        .map_err(|e| format!("Failed to insert PMM compression: {}", e))?;
    }
    Ok(true)
}

/// Copies all PMM messages and compression state from `src_session_id` to `dst_session_id`.
pub(crate) fn fork_pmm_in_tx(
    tx: &Transaction<'_>,
    src_session_id: &str,
    dst_session_id: &str,
    now: &str,
) -> Result<(), String> {
    tx.execute(
        "INSERT INTO pmm_messages (session_id, role, content, thinking, created_at) \
         SELECT ?1, role, content, thinking, created_at FROM pmm_messages \
         WHERE session_id = ?2 ORDER BY id ASC",
        params![dst_session_id, src_session_id],
    )
    .map_err(|e| format!("Failed to fork PMM messages: {}", e))?;

    tx.execute(
        "INSERT OR REPLACE INTO pmm_compression (session_id, summary, compressed_count, strategy, updated_at) \
         SELECT ?1, summary, compressed_count, strategy, ?2 FROM pmm_compression \
         WHERE session_id = ?3",
        params![dst_session_id, now, src_session_id],
    )
    .map_err(|e| format!("Failed to fork PMM compression: {}", e))?;
    Ok(())
}

/// Persists `memory` for `session_id` into `db_path` if and only if `memory` is non-empty.
#[cfg(test)]
pub fn save_pmm_for_session_if_non_empty(
    db_path: &Path,
    session_id: &str,
    memory: &ConversationMemory,
) -> Result<bool, String> {
    if memory.is_empty() {
        return Ok(false);
    }
    let now = chrono::Local::now().to_rfc3339();
    with_db_tx(db_path, PMM_SCHEMA_SQL, |tx| {
        save_pmm_in_tx(tx, session_id, memory, &now, true)
    })
}

/// Returns `true` when `session_id` currently has at least one row in `pmm_messages`.
pub(crate) fn has_pmm_rows_in_tx(tx: &Transaction<'_>, session_id: &str) -> Result<bool, String> {
    tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pmm_messages WHERE session_id = ?1 LIMIT 1)",
        params![session_id],
        |row| Ok(row.get::<_, i64>(0)? != 0),
    )
    .map_err(|e| format!("Failed to check PMM rows: {}", e))
}

/// Runs a query expected to return rows from `pmm_messages`, returning an empty `Vec` if the
/// table does not exist yet in an older/partial database.
fn query_pmm_rows<T, P, F>(
    conn: &Connection,
    sql: &str,
    bind: P,
    label: &str,
    mapper: F,
) -> Result<Vec<T>, String>
where
    P: Params,
    F: FnMut(&Row<'_>) -> rusqlite::Result<T>,
{
    let mut stmt = match conn.prepare(sql) {
        Ok(s) => s,
        Err(e) if is_missing_table_err(&e) => return Ok(Vec::new()),
        Err(e) => return Err(format!("Failed to prepare {} query: {}", label, e)),
    };
    let rows = stmt
        .query_map(bind, mapper)
        .map_err(|e| format!("Failed to query {}: {}", label, e))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| format!("Failed to decode {} row: {}", label, e))?);
    }
    Ok(out)
}

fn load_compression_row(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<(String, usize, String)>, String> {
    match conn.query_row(
        "SELECT summary, compressed_count, strategy FROM pmm_compression WHERE session_id = ?1",
        params![session_id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?.max(0) as usize,
                row.get::<_, String>(2)?,
            ))
        },
    ) {
        Ok(row) => Ok(Some(row)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(err) if is_missing_table_err(&err) => Ok(None),
        Err(err) => Err(format!("Failed to query PMM compression: {}", err)),
    }
}

/// Session summary payload loaded on a single read-only SQLite connection (skipping rows already
/// covered by `pmm_compression.compressed_count` so compressed history is never sent twice).
pub(crate) struct SessionSummaryData {
    pub summary: Option<String>,
    pub messages: Vec<(String, String)>,
}

/// Loads saved PMM messages for `session_id` from `db_path` into `memory` (read-only, zero DDL).
/// Returns `Ok(0)` when `db_path` does not yet exist or the session has no saved rows.
pub fn load_pmm_for_session(
    db_path: &Path,
    session_id: &str,
    memory: &mut ConversationMemory,
) -> Result<usize, String> {
    let Some(conn) = open_existing_db_readonly(db_path)? else {
        memory.clear();
        return Ok(0);
    };
    let messages = query_pmm_rows(
        &conn,
        "SELECT role, content, thinking FROM pmm_messages WHERE session_id = ?1 ORDER BY id ASC",
        params![session_id],
        "PMM",
        |row| {
            Ok(OllamaMessage {
                role: row.get(0)?,
                content: row.get(1)?,
                thinking: row.get(2)?,
                tool_calls: None,
                tool_call_id: None,
            })
        },
    )?;
    let count = messages.len();
    let comp = load_compression_row(&conn, session_id)?;
    memory.restore_with_compression(messages, comp);
    Ok(count)
}

/// Optional compressed summary and raw `(role, content, thinking)` rows for Markdown export.
pub(crate) struct SessionExportData {
    pub summary: Option<String>,
    pub rows: Vec<(String, String, String)>,
}

/// Loads optional compressed summary and raw `(role, content, thinking)` triples for Markdown
/// export using a single read-only SQLite connection (zero DDL).
pub(crate) fn load_session_export_data(
    db_path: &Path,
    session_id: &str,
) -> Result<SessionExportData, String> {
    let Some(conn) = open_existing_db_readonly(db_path)? else {
        return Ok(SessionExportData {
            summary: None,
            rows: Vec::new(),
        });
    };
    let summary = load_compression_row(&conn, session_id)?
        .map(|(s, _, _)| s)
        .filter(|s| !s.trim().is_empty());
    let rows = query_pmm_rows(
        &conn,
        "SELECT role, COALESCE(content, ''), COALESCE(thinking, '') \
         FROM pmm_messages WHERE session_id = ?1 ORDER BY id ASC",
        params![session_id],
        "raw PMM",
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        },
    )?;
    Ok(SessionExportData { summary, rows })
}

/// Loads compressed summary and only uncompressed non-empty `(role, content)` messages on a
/// single read-only SQLite connection for background session summarization.
pub(crate) fn load_session_summary_data(
    db_path: &Path,
    session_id: &str,
) -> Result<SessionSummaryData, String> {
    let Some(conn) = open_existing_db_readonly(db_path)? else {
        return Ok(SessionSummaryData {
            summary: None,
            messages: Vec::new(),
        });
    };
    let comp = load_compression_row(&conn, session_id)?;
    let (summary, skip_count) = match comp {
        Some((s, count, _)) if count > 0 && !s.trim().is_empty() => (Some(s), count),
        _ => (None, 0),
    };
    // Offset over full chronological rows before filtering whitespace so `compressed_count`
    // stays aligned with stored message indices (matching `ConversationMemory`).
    let all_rows = query_pmm_rows(
        &conn,
        "SELECT role, COALESCE(content, '') FROM pmm_messages \
         WHERE session_id = ?1 ORDER BY id ASC LIMIT -1 OFFSET ?2",
        params![session_id, skip_count as i64],
        "PMM summary",
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    let messages = all_rows
        .into_iter()
        .filter(|(_, content)| !content.trim().is_empty())
        .collect();
    Ok(SessionSummaryData { summary, messages })
}

/// Loads the latest `limit` non-empty `(role, content)` messages in chronological order
/// without fetching `thinking` blobs (used by the Session Ledger preview box).
pub fn load_session_preview_messages(
    db_path: &Path,
    session_id: &str,
    limit: usize,
) -> Result<Vec<(String, String)>, String> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let Some(conn) = open_existing_db_readonly(db_path)? else {
        return Ok(Vec::new());
    };
    // SQLite `TRIM(x)` removes ASCII space only; explicitly trim tabs and CR/LF too.
    let mut out = query_pmm_rows(
        &conn,
        "SELECT role, COALESCE(content, '') FROM pmm_messages \
         WHERE session_id = ?1 AND TRIM(COALESCE(content, ''), ' \t\r\n') != '' \
         ORDER BY id DESC LIMIT ?2",
        params![session_id, limit as i64],
        "PMM preview",
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    out.reverse();
    Ok(out)
}

/// Permanently deletes all saved PMM rows and compression state for `session_id`.
pub fn clear_pmm_for_session(db_path: &Path, session_id: &str) -> Result<usize, String> {
    if !db_path.exists() {
        return Ok(0);
    }
    with_db_tx(db_path, PMM_SCHEMA_SQL, |tx| {
        tx.execute(
            "DELETE FROM pmm_compression WHERE session_id = ?1",
            params![session_id],
        )
        .map_err(|e| format!("Failed to clear PMM compression: {}", e))?;
        tx.execute(
            "DELETE FROM pmm_messages WHERE session_id = ?1",
            params![session_id],
        )
        .map_err(|e| format!("Failed to clear PMM rows: {}", e))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_scoped_pmm_round_trips_isolates_and_forks() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join(".ccslips").join("ccslips.db");

        let empty = ConversationMemory::default();
        assert!(!save_pmm_for_session_if_non_empty(&db_path, "main", &empty).unwrap());
        assert!(!db_path.exists());

        let mut main_mem = ConversationMemory::new(10, 4096);
        main_mem.push_turn("Hello main".into(), "Main reply".into());
        main_mem.set_compression("Main summary.".into(), 2, "hybrid-llm");
        assert!(save_pmm_for_session_if_non_empty(&db_path, "main", &main_mem).unwrap());

        let mut other_mem = ConversationMemory::new(10, 4096);
        other_mem.push_turn("Hello s2".into(), "S2 reply".into());
        assert!(save_pmm_for_session_if_non_empty(&db_path, "s2", &other_mem).unwrap());

        // Saving empty memory must not wipe existing rows.
        assert!(!save_pmm_for_session_if_non_empty(&db_path, "main", &empty).unwrap());

        let mut restored_main = ConversationMemory::new(10, 4096);
        assert_eq!(
            load_pmm_for_session(&db_path, "main", &mut restored_main).unwrap(),
            2
        );
        assert_eq!(restored_main.compressed_summary(), Some("Main summary."));
        assert_eq!(
            restored_main.messages()[0].content.as_deref(),
            Some("Hello main")
        );

        let now = chrono::Local::now().to_rfc3339();
        with_db_tx(&db_path, PMM_SCHEMA_SQL, |tx| {
            fork_pmm_in_tx(tx, "main", "fork1", &now)
        })
        .unwrap();

        // Clearing main must leave s2 and fork1 completely intact.
        assert_eq!(clear_pmm_for_session(&db_path, "main").unwrap(), 2);
        let mut check_s2 = ConversationMemory::new(10, 4096);
        assert_eq!(
            load_pmm_for_session(&db_path, "s2", &mut check_s2).unwrap(),
            2
        );
        let mut check_fork = ConversationMemory::new(10, 4096);
        assert_eq!(
            load_pmm_for_session(&db_path, "fork1", &mut check_fork).unwrap(),
            2
        );
        assert_eq!(check_fork.compressed_summary(), Some("Main summary."));
        assert_eq!(
            check_fork.messages()[1].content.as_deref(),
            Some("Main reply")
        );
        let export_data = load_session_export_data(&db_path, "fork1").unwrap();
        assert_eq!(export_data.summary, Some("Main summary.".to_string()));
        assert_eq!(export_data.rows.len(), 2);
        assert_eq!(
            load_session_preview_messages(&db_path, "fork1", 1).unwrap(),
            vec![("assistant".to_string(), "Main reply".to_string())]
        );
        // Compressed prefix (2 rows) is skipped when loading summary input so history is not duplicated.
        let sum_data = load_session_summary_data(&db_path, "fork1").unwrap();
        assert_eq!(sum_data.summary.as_deref(), Some("Main summary."));
        assert!(sum_data.messages.is_empty());
        // Whitespace-only rows (tabs/newlines) must not consume preview LIMIT slots.
        let mut ws_mem = ConversationMemory::new(10, 4096);
        ws_mem.push_message(OllamaMessage::with_role_and_content(
            "user",
            "Real question",
        ));
        ws_mem.push_message(OllamaMessage::with_role_and_content(
            "assistant",
            "\n\t\r\n",
        ));
        assert!(save_pmm_for_session_if_non_empty(&db_path, "ws_test", &ws_mem).unwrap());
        assert_eq!(
            load_session_preview_messages(&db_path, "ws_test", 1).unwrap(),
            vec![("user".to_string(), "Real question".to_string())]
        );
    }
}
