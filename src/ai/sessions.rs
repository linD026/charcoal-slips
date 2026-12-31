//! Multi-session metadata, lifecycle, SQLite storage, and Markdown export for AI Chat.
//!
//! Each workspace stores session metadata in `ai_sessions` inside `.ccslips/ccslips.db`
//! alongside session-keyed `pmm_messages` / `pmm_compression` rows (`src/ai/pmm/db.rs`)
//! and session-scoped sub-agent notes under `.ccslips/sessions/<session-id>/`
//! (`src/ai/subagent_notes.rs`). Fresh workspaces start on the `"main"` (`"Main"`) session.

use crate::ai::pmm::db::{
    PMM_SCHEMA_SQL, fork_pmm_in_tx, has_pmm_rows_in_tx, load_session_export_data, save_pmm_in_tx,
};
use crate::ai::pmm::memory::ConversationMemory;
use crate::ai::subagent_notes::{cow_fork_notes_dir, delete_session_notes_dir, session_dir_only};
use crate::db::{is_missing_table_err, open_existing_db_readonly, with_db_tx};
use crate::fileops::workspace::atomic_write_file;
use crate::text_diff::contains_ci_ascii;
use crate::utils::collapse_ws_truncate_chars;
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};
use std::collections::hash_map::RandomState;
use std::fmt::Write as _;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_SESSION_ID: &str = "main";
pub const DEFAULT_SESSION_TITLE: &str = "Main";

const SESSION_SELECT_COLS: &str = "id, title, description, tags_json, pinned, is_active, \
    token_count, msg_count, preview_user, preview_assistant, created_at, updated_at";

const SESSIONS_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS ai_sessions (
    id                TEXT PRIMARY KEY,
    title             TEXT NOT NULL,
    description       TEXT NOT NULL DEFAULT '',
    tags_json         TEXT NOT NULL DEFAULT '[]',
    pinned            INTEGER NOT NULL DEFAULT 0,
    is_active         INTEGER NOT NULL DEFAULT 0,
    token_count       INTEGER NOT NULL DEFAULT 0,
    msg_count         INTEGER NOT NULL DEFAULT 0,
    preview_user      TEXT NOT NULL DEFAULT '',
    preview_assistant TEXT NOT NULL DEFAULT '',
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_ai_sessions_single_active
    ON ai_sessions(is_active) WHERE is_active = 1;
";

static NEXT_SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

fn combined_schema_sql() -> &'static str {
    static SCHEMA: OnceLock<String> = OnceLock::new();
    SCHEMA.get_or_init(|| format!("{}\n{}", PMM_SCHEMA_SQL, SESSIONS_SCHEMA_SQL))
}

/// Persistent metadata record for one AI Chat session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionMeta {
    pub id: String,
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    pub pinned: bool,
    pub is_active: bool,
    pub token_count: usize,
    pub msg_count: usize,
    pub preview_user: String,
    pub preview_assistant: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Returns a fixed-precision UTC RFC 3339 timestamp so SQLite and Rust string ordering
/// remain strictly monotonic across DST transitions and timezone changes.
pub(crate) fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true)
}

impl SessionMeta {
    /// Constructs a new empty session record with the given `id` and `title`.
    pub fn new_empty(id: impl Into<String>, title: impl Into<String>, is_active: bool) -> Self {
        let now = now_rfc3339();
        Self {
            id: id.into(),
            title: title.into(),
            description: String::new(),
            tags: Vec::new(),
            pinned: false,
            is_active,
            token_count: 0,
            msg_count: 0,
            preview_user: String::new(),
            preview_assistant: String::new(),
            created_at: now.clone(),
            updated_at: now,
        }
    }

    /// Updates cached `token_count`, `msg_count`, and latest user/assistant preview snippets
    /// from an in-memory [`ConversationMemory`], tracking PMM message + summary tokens only
    /// (invariant across open/closed editor and workspace states).
    ///
    /// Pass `bump_updated_at = true` only when actual conversation content changed.
    pub fn refresh_stats_from_memory(
        &mut self,
        memory: &ConversationMemory,
        bump_updated_at: bool,
    ) {
        let msgs = memory.messages();
        self.msg_count = msgs.len();
        let mut last_user: Option<String> = None;
        let mut last_asst: Option<String> = None;
        for m in msgs.iter().rev() {
            if let Some(ref c) = m.content
                && !c.trim().is_empty()
            {
                if last_user.is_none() && m.role == "user" {
                    last_user = Some(collapse_ws_truncate_chars(c, 120));
                } else if last_asst.is_none() && m.role == "assistant" {
                    last_asst = Some(collapse_ws_truncate_chars(c, 120));
                }
                if last_user.is_some() && last_asst.is_some() {
                    break;
                }
            }
        }
        self.token_count = memory.content_tokens();
        if let Some(u) = last_user {
            self.preview_user = u;
        } else if msgs.is_empty() {
            self.preview_user.clear();
        }
        if let Some(a) = last_asst {
            self.preview_assistant = a;
        } else if msgs.is_empty() {
            self.preview_assistant.clear();
        }
        if bump_updated_at {
            self.updated_at = now_rfc3339();
        }
    }

    /// Approximate heap bytes owned by this metadata record (for `RightTab::Monitor`).
    pub fn approx_bytes(&self) -> usize {
        self.id.capacity()
            + self.title.capacity()
            + self.description.capacity()
            + self.tags.capacity() * std::mem::size_of::<String>()
            + self.tags.iter().map(String::capacity).sum::<usize>()
            + self.preview_user.capacity()
            + self.preview_assistant.capacity()
            + self.created_at.capacity()
            + self.updated_at.capacity()
    }

    /// Allocation-free case-insensitive ASCII substring filter over title, description, and tags.
    pub fn matches_query(&self, query: &str) -> bool {
        let q = query.trim();
        if q.is_empty() {
            return true;
        }
        let tag_q = q.trim_start_matches('#');
        contains_ci_ascii(&self.title, q)
            || contains_ci_ascii(&self.description, q)
            || self.tags.iter().any(|t| contains_ci_ascii(t, tag_q))
    }
}

/// Formats an RFC3339 timestamp into a compact relative age (`Just now`, `12m ago`, `2h ago`, `3d ago`).
pub fn relative_age_label(rfc3339: &str) -> String {
    let Ok(dt) = DateTime::parse_from_rfc3339(rfc3339) else {
        return "—".to_string();
    };
    let elapsed_secs = Utc::now()
        .signed_duration_since(dt.with_timezone(&Utc))
        .num_seconds()
        .max(0);
    if elapsed_secs < 60 {
        "Just now".to_string()
    } else if elapsed_secs < 3600 {
        format!("{}m ago", elapsed_secs / 60)
    } else if elapsed_secs < 86_400 {
        format!("{}h ago", elapsed_secs / 3600)
    } else {
        format!("{}d ago", elapsed_secs / 86_400)
    }
}

/// Generates a collision-resistant filesystem-safe session ID (`s_<32-hex>`) by hashing
/// nanosecond epoch time, PID, monotonic sequence counter, and OS-seeded `RandomState` entropy
/// through SHA-256 (128-bit hex prefix; UUID-equivalent collision margin).
fn generate_session_id() -> String {
    let seq = NEXT_SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let pid = std::process::id();
    let rs = RandomState::new();
    let mut h1 = rs.build_hasher();
    h1.write_u64(seq);
    h1.write_u128(nanos);
    let rand_a = h1.finish();
    let mut h2 = RandomState::new().build_hasher();
    h2.write_u32(pid);
    h2.write_u64(rand_a);
    let rand_b = h2.finish();

    let mut hasher = Sha256::new();
    hasher.update(nanos.to_le_bytes());
    hasher.update(pid.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(rand_a.to_le_bytes());
    hasher.update(rand_b.to_le_bytes());
    let digest = hasher.finalize();

    let mut out = String::with_capacity(34);
    out.push_str("s_");
    for byte in &digest[..16] {
        use std::fmt::Write;
        let _ = write!(&mut out, "{:02x}", byte);
    }
    out
}

/// Normalizes a single tag label (trimmed, leading `#` stripped).
pub(crate) fn normalize_tag(raw: &str) -> String {
    raw.trim().trim_start_matches('#').to_string()
}

/// Appends a normalized tag to `tags` if non-empty and not already present (ASCII case-insensitive).
pub(crate) fn try_push_tag(tags: &mut Vec<String>, raw: &str) -> bool {
    let clean = normalize_tag(raw);
    if clean.is_empty() || tags.iter().any(|e| e.eq_ignore_ascii_case(&clean)) {
        return false;
    }
    tags.push(clean);
    true
}

fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for t in tags {
        try_push_tag(&mut out, t);
    }
    out
}

fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionMeta> {
    let tags_json: String = row.get(3)?;
    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    Ok(SessionMeta {
        id: row.get(0)?,
        title: row.get(1)?,
        description: row.get(2)?,
        tags,
        pinned: row.get::<_, i64>(4)? != 0,
        is_active: row.get::<_, i64>(5)? != 0,
        token_count: row.get::<_, i64>(6)?.max(0) as usize,
        msg_count: row.get::<_, i64>(7)?.max(0) as usize,
        preview_user: row.get(8)?,
        preview_assistant: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

fn serialize_tags(tags: &[String]) -> String {
    serde_json::to_string(&normalize_tags(tags)).unwrap_or_else(|_| "[]".to_string())
}

fn write_session_in_tx(
    tx: &Transaction<'_>,
    meta: &SessionMeta,
    allow_update: bool,
) -> Result<(), rusqlite::Error> {
    let tags_json = serialize_tags(&meta.tags);
    let sql = if allow_update {
        "INSERT INTO ai_sessions \
         (id, title, description, tags_json, pinned, is_active, token_count, msg_count, \
          preview_user, preview_assistant, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
         ON CONFLICT(id) DO UPDATE SET \
           title = excluded.title, \
           description = excluded.description, \
           tags_json = excluded.tags_json, \
           pinned = excluded.pinned, \
           is_active = excluded.is_active, \
           token_count = excluded.token_count, \
           msg_count = excluded.msg_count, \
           preview_user = excluded.preview_user, \
           preview_assistant = excluded.preview_assistant, \
           updated_at = excluded.updated_at"
    } else {
        "INSERT INTO ai_sessions \
         (id, title, description, tags_json, pinned, is_active, token_count, msg_count, \
          preview_user, preview_assistant, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"
    };
    tx.execute(
        sql,
        params![
            meta.id,
            meta.title,
            meta.description,
            tags_json,
            i64::from(meta.pinned),
            i64::from(meta.is_active),
            meta.token_count as i64,
            meta.msg_count as i64,
            meta.preview_user,
            meta.preview_assistant,
            meta.created_at,
            meta.updated_at,
        ],
    )?;
    Ok(())
}

/// Updates non-message metadata fields (`title`, `description`, `tags`, `pinned`, `is_active`,
/// `updated_at`) without overwriting cached `token_count`, `msg_count`, or preview snippets.
fn update_session_meta_fields_in_tx(
    tx: &Transaction<'_>,
    meta: &SessionMeta,
    is_active: bool,
) -> Result<usize, rusqlite::Error> {
    let tags_json = serialize_tags(&meta.tags);
    tx.execute(
        "UPDATE ai_sessions \
         SET title = ?2, description = ?3, tags_json = ?4, pinned = ?5, is_active = ?6, updated_at = ?7 \
         WHERE id = ?1",
        params![
            meta.id,
            meta.title,
            meta.description,
            tags_json,
            i64::from(meta.pinned),
            i64::from(is_active),
            meta.updated_at,
        ],
    )
}

fn is_pk_constraint_err(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, msg)
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY
                || (e.code == rusqlite::ErrorCode::ConstraintViolation
                    && msg.as_deref().is_some_and(|m| m.contains("ai_sessions.id")))
    )
}

fn list_sessions_on_conn(conn: &Connection) -> Result<Vec<SessionMeta>, String> {
    let sql = format!(
        "SELECT {} FROM ai_sessions ORDER BY pinned DESC, updated_at DESC",
        SESSION_SELECT_COLS
    );
    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(e) if is_missing_table_err(&e) => {
            return Ok(vec![SessionMeta::new_empty(
                DEFAULT_SESSION_ID,
                DEFAULT_SESSION_TITLE,
                true,
            )]);
        }
        Err(e) => return Err(format!("Failed to prepare sessions list: {}", e)),
    };
    let rows = stmt
        .query_map([], row_to_session)
        .map_err(|e| format!("Failed to query sessions: {}", e))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| format!("Failed to decode session row: {}", e))?);
    }
    Ok(out)
}

fn query_session_opt_in_tx(
    tx: &Transaction<'_>,
    where_clause: &str,
) -> Result<Option<SessionMeta>, String> {
    let sql = format!(
        "SELECT {} FROM ai_sessions {}",
        SESSION_SELECT_COLS, where_clause
    );
    tx.query_row(&sql, [], row_to_session)
        .optional()
        .map_err(|e| format!("Failed to query session: {}", e))
}

fn ensure_active_or_fallback_in_tx(tx: &Transaction<'_>) -> Result<SessionMeta, String> {
    if let Some(meta) = query_session_opt_in_tx(tx, "WHERE is_active = 1 LIMIT 1")? {
        return Ok(meta);
    }
    if let Some(mut meta) =
        query_session_opt_in_tx(tx, "ORDER BY pinned DESC, updated_at DESC LIMIT 1")?
    {
        tx.execute(
            "UPDATE ai_sessions SET is_active = 1 WHERE id = ?1",
            params![meta.id],
        )
        .map_err(|e| format!("Failed to activate session: {}", e))?;
        meta.is_active = true;
        return Ok(meta);
    }
    let main = SessionMeta::new_empty(DEFAULT_SESSION_ID, DEFAULT_SESSION_TITLE, true);
    write_session_in_tx(tx, &main, false)
        .map_err(|e| format!("Failed to insert default session: {}", e))?;
    Ok(main)
}

/// Persists `meta` and `memory` inside `tx` while preserving previously saved DB rows whenever
/// `skip_if_empty` is `true` and `memory` is empty (preventing `Clear Chat Only` or empty exit
/// saves from wiping persisted history or zeroing its DB stats).
///
/// Returns `Ok(true)` when existing DB PMM rows were preserved without overwriting stats.
fn persist_session_in_tx(
    tx: &Transaction<'_>,
    meta: &SessionMeta,
    memory: &ConversationMemory,
    target_active: bool,
    now: &str,
    skip_if_empty: bool,
) -> Result<bool, String> {
    if skip_if_empty && memory.is_empty() && has_pmm_rows_in_tx(tx, &meta.id)? {
        let updated = update_session_meta_fields_in_tx(tx, meta, target_active)
            .map_err(|e| format!("Failed to update session metadata: {}", e))?;
        if updated == 0 {
            let mut rec = meta.clone();
            rec.is_active = target_active;
            write_session_in_tx(tx, &rec, false)
                .map_err(|e| format!("Failed to insert session metadata: {}", e))?;
        }
        return Ok(true);
    }
    let mut rec = meta.clone();
    rec.is_active = target_active;
    if memory.is_empty() {
        rec.token_count = 0;
        rec.msg_count = 0;
        rec.preview_user.clear();
        rec.preview_assistant.clear();
    }
    write_session_in_tx(tx, &rec, true)
        .map_err(|e| format!("Failed to save session metadata: {}", e))?;
    save_pmm_in_tx(tx, &rec.id, memory, now, skip_if_empty)?;
    Ok(false)
}

/// Saves `outgoing_meta` (preserving saved DB rows if `outgoing_mem` is empty, e.g. after
/// `Clear Chat Only`) and clears `is_active`.
fn deactivate_and_save_outgoing_in_tx(
    tx: &Transaction<'_>,
    outgoing_meta: &SessionMeta,
    outgoing_mem: &ConversationMemory,
    now: &str,
) -> Result<(), String> {
    persist_session_in_tx(tx, outgoing_meta, outgoing_mem, false, now, true)?;
    tx.execute(
        "UPDATE ai_sessions SET is_active = 0 WHERE is_active = 1",
        [],
    )
    .map_err(|e| format!("Failed to deactivate current session: {}", e))?;
    Ok(())
}

/// Ensures the DB always has an active session (returning virtual `"main"` / `"Main"` on fresh
/// workspaces without creating an empty DB) and returns all sessions ordered by
/// `pinned DESC, updated_at DESC`.
pub fn load_or_init_sessions(db_path: &Path) -> Result<(SessionMeta, Vec<SessionMeta>), String> {
    let Some(ro_conn) = open_existing_db_readonly(db_path)? else {
        let main = SessionMeta::new_empty(DEFAULT_SESSION_ID, DEFAULT_SESSION_TITLE, true);
        return Ok((main.clone(), vec![main]));
    };

    // Fast read-only path: when an active row already exists, read everything on one connection.
    let list = list_sessions_on_conn(&ro_conn)?;
    if let Some(active) = list.iter().find(|s| s.is_active).cloned() {
        return Ok((active, list));
    }
    drop(ro_conn);

    // Repair/init path (DB exists without an active `ai_sessions` row).
    with_db_tx(db_path, combined_schema_sql(), |tx| {
        let active = ensure_active_or_fallback_in_tx(tx)?;
        let list = list_sessions_on_conn(tx)?;
        Ok((active, list))
    })
}

/// Lists all sessions from `db_path` (read-only, zero DDL), pinned first then most recently updated.
pub fn list_sessions(db_path: &Path) -> Result<Vec<SessionMeta>, String> {
    let Some(conn) = open_existing_db_readonly(db_path)? else {
        return Ok(vec![SessionMeta::new_empty(
            DEFAULT_SESSION_ID,
            DEFAULT_SESSION_TITLE,
            true,
        )]);
    };
    list_sessions_on_conn(&conn)
}

/// Persists the active session's metadata and PMM state atomically (used on switch and exit).
///
/// When `skip_if_empty` is `true` and `memory` is empty while the DB does not exist yet,
/// no empty DB file is created.
pub fn save_active_session(
    db_path: &Path,
    meta: &SessionMeta,
    memory: &ConversationMemory,
    skip_if_empty: bool,
) -> Result<bool, String> {
    if skip_if_empty && memory.is_empty() && !db_path.exists() {
        return Ok(false);
    }
    let now = now_rfc3339();
    with_db_tx(db_path, combined_schema_sql(), |tx| {
        tx.execute(
            "UPDATE ai_sessions SET is_active = 0 WHERE id != ?1 AND is_active = 1",
            params![meta.id],
        )
        .map_err(|e| format!("Failed to clear old active flag: {}", e))?;
        persist_session_in_tx(tx, meta, memory, true, &now, skip_if_empty)?;
        Ok(true)
    })
}

/// Resets cached message/token/preview stats for `session_id` when the DB already exists
/// (called on `Clear All` so persisted stats match deleted PMM rows immediately).
pub fn reset_session_stats_if_exists(db_path: &Path, session_id: &str) -> Result<bool, String> {
    if !db_path.exists() {
        return Ok(false);
    }
    let now = now_rfc3339();
    with_db_tx(db_path, combined_schema_sql(), |tx| {
        let updated = tx
            .execute(
                "UPDATE ai_sessions \
                 SET token_count = 0, msg_count = 0, preview_user = '', preview_assistant = '', updated_at = ?2 \
                 WHERE id = ?1",
                params![session_id, now],
            )
            .map_err(|e| format!("Failed to reset session stats: {}", e))?;
        Ok(updated > 0)
    })
}

/// Updates non-message metadata (`title`, `description`, `tags`, `pinned`, `updated_at`)
/// without creating an empty DB file on fresh workspaces or overwriting cached token/message stats.
/// Returns `Ok(true)` when persisted, or `Ok(false)` when skipped because `db_path` does not exist.
pub fn update_session_meta(db_path: &Path, meta: &SessionMeta) -> Result<bool, String> {
    if !db_path.exists() {
        return Ok(false);
    }
    with_db_tx(db_path, combined_schema_sql(), |tx| {
        let updated = update_session_meta_fields_in_tx(tx, meta, meta.is_active)
            .map_err(|e| format!("Failed to update session metadata: {}", e))?;
        if updated == 0 && meta.is_active {
            // DB existed (e.g., autocomplete tables) before the active `"main"` row was inserted.
            write_session_in_tx(tx, meta, false)
                .map_err(|e| format!("Failed to insert session metadata: {}", e))?;
            return Ok(true);
        }
        Ok(updated > 0)
    })
}

/// Creates a new empty session row and marks it active atomically after saving the outgoing session.
pub fn create_and_activate_session(
    db_path: &Path,
    outgoing_meta: &SessionMeta,
    outgoing_mem: &ConversationMemory,
    title: Option<&str>,
) -> Result<SessionMeta, String> {
    let now = now_rfc3339();
    let new_title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("New Session");

    with_db_tx(db_path, combined_schema_sql(), |tx| {
        deactivate_and_save_outgoing_in_tx(tx, outgoing_meta, outgoing_mem, &now)?;
        for attempt in 0..3 {
            let mut new_meta = SessionMeta::new_empty(generate_session_id(), new_title, true);
            new_meta.created_at = now.clone();
            new_meta.updated_at = now.clone();
            match write_session_in_tx(tx, &new_meta, false) {
                Ok(()) => return Ok(new_meta),
                Err(e) if is_pk_constraint_err(&e) && attempt < 2 => continue,
                Err(e) => return Err(format!("Failed to insert session: {}", e)),
            }
        }
        Err("Failed to allocate unique session ID.".to_string())
    })
}

/// Saves the outgoing session and marks `target_id` as the active session inside one transaction.
pub fn switch_active_session(
    db_path: &Path,
    outgoing_meta: &SessionMeta,
    outgoing_mem: &ConversationMemory,
    target_id: &str,
) -> Result<SessionMeta, String> {
    let now = now_rfc3339();
    with_db_tx(db_path, combined_schema_sql(), |tx| {
        deactivate_and_save_outgoing_in_tx(tx, outgoing_meta, outgoing_mem, &now)?;

        let sql = format!(
            "SELECT {} FROM ai_sessions WHERE id = ?1",
            SESSION_SELECT_COLS
        );
        let mut target: SessionMeta = tx
            .query_row(&sql, params![target_id], row_to_session)
            .map_err(|e| format!("Target session '{}' not found: {}", target_id, e))?;

        tx.execute(
            "UPDATE ai_sessions SET is_active = 1 WHERE id = ?1",
            params![target_id],
        )
        .map_err(|e| format!("Failed to activate session '{}': {}", target_id, e))?;
        target.is_active = true;
        Ok(target)
    })
}

/// Forks `src_meta` into a new session copying PMM messages, compression, metadata, and
/// hardlink COW-sharing `.ccslips/sessions/<src_id>/subagents/*.md` when `canon_root` is set.
///
/// Preserves existing saved DB rows when `src_mem_if_active` is empty (matching `Clear Chat Only`).
/// Returns `(forked_meta, optional_notes_warning)` so callers can surface post-commit FS errors.
pub fn fork_session(
    db_path: &Path,
    canon_root: Option<&Path>,
    src_meta: &SessionMeta,
    src_mem_if_active: Option<&ConversationMemory>,
) -> Result<(SessionMeta, Option<String>), String> {
    let now = now_rfc3339();
    let forked = with_db_tx(db_path, combined_schema_sql(), |tx| {
        let mut stats_source = src_meta.clone();
        if let Some(active_mem) = src_mem_if_active {
            let preserved_db = persist_session_in_tx(tx, src_meta, active_mem, true, &now, true)?;
            if preserved_db {
                // Mirror the preserved DB stats onto the fork so fork metadata matches copied rows.
                let sql = format!(
                    "SELECT {} FROM ai_sessions WHERE id = ?1",
                    SESSION_SELECT_COLS
                );
                if let Some(db_src) = tx
                    .query_row(&sql, params![src_meta.id], row_to_session)
                    .optional()
                    .map_err(|e| format!("Failed to read preserved source session: {}", e))?
                {
                    stats_source.token_count = db_src.token_count;
                    stats_source.msg_count = db_src.msg_count;
                    stats_source.preview_user = db_src.preview_user;
                    stats_source.preview_assistant = db_src.preview_assistant;
                }
            } else if active_mem.is_empty() {
                stats_source.token_count = 0;
                stats_source.msg_count = 0;
                stats_source.preview_user.clear();
                stats_source.preview_assistant.clear();
            }
        }
        for attempt in 0..3 {
            let mut cand = stats_source.clone();
            cand.id = generate_session_id();
            cand.title = format!("{} (Copy)", src_meta.title.trim());
            cand.pinned = false;
            cand.is_active = false;
            cand.created_at = now.clone();
            cand.updated_at = now.clone();
            match write_session_in_tx(tx, &cand, false) {
                Ok(()) => {
                    fork_pmm_in_tx(tx, &src_meta.id, &cand.id, &now)?;
                    return Ok(cand);
                }
                Err(e) if is_pk_constraint_err(&e) && attempt < 2 => continue,
                Err(e) => return Err(format!("Failed to insert forked session: {}", e)),
            }
        }
        Err("Failed to allocate unique forked session ID.".to_string())
    })?;

    let warning = canon_root
        .and_then(|root| cow_fork_notes_dir(root, &src_meta.id, &forked.id).err())
        .map(|err| {
            format!(
                "Forked session DB, but failed to fork subagent notes: {}",
                err
            )
        });
    Ok((forked, warning))
}

/// Deletes `session_id` (DB rows + `.ccslips/sessions/<session_id>/`).
///
/// Never creates an empty DB file when `db_path` does not exist. If the deleted session was
/// active or was the last remaining session, guarantees another active session exists (creating
/// a fresh `"main"` / `"Main"` session when empty) and returns `(next_active, optional_warning)`.
pub fn delete_session(
    db_path: &Path,
    canon_root: Option<&Path>,
    session_id: &str,
) -> Result<(SessionMeta, Option<String>), String> {
    let new_active = if !db_path.exists() {
        SessionMeta::new_empty(DEFAULT_SESSION_ID, DEFAULT_SESSION_TITLE, true)
    } else {
        with_db_tx(db_path, combined_schema_sql(), |tx| {
            let was_active: bool = tx
                .query_row(
                    "SELECT is_active FROM ai_sessions WHERE id = ?1",
                    params![session_id],
                    |r| Ok(r.get::<_, i64>(0)? != 0),
                )
                .optional()
                .map_err(|e| format!("Failed to inspect session '{}': {}", session_id, e))?
                .unwrap_or(false);

            tx.execute(
                "DELETE FROM pmm_compression WHERE session_id = ?1",
                params![session_id],
            )
            .map_err(|e| format!("Failed to delete session compression: {}", e))?;
            tx.execute(
                "DELETE FROM pmm_messages WHERE session_id = ?1",
                params![session_id],
            )
            .map_err(|e| format!("Failed to delete session messages: {}", e))?;
            tx.execute("DELETE FROM ai_sessions WHERE id = ?1", params![session_id])
                .map_err(|e| format!("Failed to delete session metadata: {}", e))?;

            if !was_active
                && let Some(cur) = query_session_opt_in_tx(tx, "WHERE is_active = 1 LIMIT 1")?
            {
                return Ok(cur);
            }
            ensure_active_or_fallback_in_tx(tx)
        })?
    };

    let warning = canon_root
        .and_then(|root| delete_session_notes_dir(root, session_id).err())
        .map(|err| {
            format!(
                "Deleted session DB, but failed to remove notes dir: {}",
                err
            )
        });
    Ok((new_active, warning))
}

fn push_blockquote(out: &mut String, heading: &str, text: &str) {
    let _ = writeln!(out, "> **{}:**", heading);
    for line in text.trim().lines() {
        let _ = writeln!(out, "> {}", line.trim_end());
    }
    out.push('\n');
}

fn format_inline_code_tag(tag: &str) -> String {
    let max_run = tag.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(max_run + 1);
    if max_run > 0 {
        format!("{fence} #{tag} {fence}")
    } else {
        format!("`#{tag}`")
    }
}

/// Writes a readable Markdown export of `meta` atomically to `.ccslips/sessions/<id>/export.md`
/// and returns its path.
pub fn export_session_md(
    db_path: &Path,
    canon_root: &Path,
    meta: &SessionMeta,
    active_mem: Option<&ConversationMemory>,
) -> Result<PathBuf, String> {
    let dir = session_dir_only(canon_root, &meta.id, true)?;
    let out_path = dir.join("export.md");

    let safe_title = collapse_ws_truncate_chars(&meta.title, 200);
    let mut md = String::new();
    let _ = write!(
        md,
        "# {}\n\n",
        if safe_title.is_empty() {
            "Session"
        } else {
            &safe_title
        }
    );
    if !meta.description.trim().is_empty() {
        let _ = write!(md, "{}\n\n", meta.description.trim());
    }
    if !meta.tags.is_empty() {
        let tags_line = meta
            .tags
            .iter()
            .map(|t| format_inline_code_tag(t))
            .collect::<Vec<_>>()
            .join(" ");
        let _ = writeln!(md, "**Tags:** {}  ", tags_line);
    }
    let _ = write!(
        md,
        "**Messages:** {} · **Estimated tokens:** {} token · **Updated:** {}\n\n---\n\n",
        meta.msg_count, meta.token_count, meta.updated_at
    );

    let (summary_opt, rows) = if let Some(mem) = active_mem {
        let summary = mem.compressed_summary().map(str::to_string);
        let rows = mem
            .messages()
            .iter()
            .map(|m| {
                (
                    m.role.clone(),
                    m.content.clone().unwrap_or_default(),
                    m.thinking.clone().unwrap_or_default(),
                )
            })
            .collect();
        (summary, rows)
    } else {
        let data = load_session_export_data(db_path, &meta.id)?;
        (data.summary, data.rows)
    };
    if let Some(summary) = summary_opt {
        push_blockquote(&mut md, "Compressed Summary", &summary);
    }

    if rows.is_empty() {
        md.push_str("*(No messages recorded in this session.)*\n");
    } else {
        let mut turn_num = 0usize;
        for (role, content, thinking) in &rows {
            match role.as_str() {
                "user" => {
                    turn_num += 1;
                    let _ = write!(md, "## Turn {} — You\n\n", turn_num);
                }
                "assistant" => md.push_str("### Assistant\n\n"),
                "system" => md.push_str("### System\n\n"),
                "tool" => md.push_str("### Tool\n\n"),
                other => {
                    let _ = write!(md, "### {}\n\n", other);
                }
            }
            if !thinking.trim().is_empty() {
                push_blockquote(&mut md, "Thinking", thinking);
            }
            md.push_str(content.trim());
            md.push_str("\n\n");
        }
    }

    atomic_write_file(&out_path, &md).map_err(|e| format!("Failed to write export.md: {}", e))?;
    Ok(out_path)
}

/// Returns approximate byte size of `db_path` (used by `RightTab::Monitor` / telemetry).
pub fn sessions_db_bytes(db_path: &Path) -> u64 {
    fs::metadata(db_path).map(|m| m.len()).unwrap_or(0)
}

/// Counts rows stored in `ai_sessions` without creating or mutating the DB.
/// Returns `Ok(1)` when `db_path` (or `ai_sessions`) does not exist yet (virtual `"main"`).
pub fn count_sessions_db(db_path: &Path) -> Result<usize, String> {
    let Some(conn) = open_existing_db_readonly(db_path)? else {
        return Ok(1);
    };
    match conn.query_row("SELECT COUNT(*) FROM ai_sessions", [], |r| {
        Ok(r.get::<_, i64>(0)?.max(0) as usize)
    }) {
        Ok(n) => Ok(n),
        Err(e) if is_missing_table_err(&e) => Ok(1),
        Err(e) => Err(format!("Failed to count sessions: {}", e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_session_id_is_s_prefixed_32_hex_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..256 {
            let id = generate_session_id();
            assert_eq!(id.len(), 34);
            assert!(id.starts_with("s_"));
            assert!(id[2..].bytes().all(|b| b.is_ascii_hexdigit()));
            assert!(seen.insert(id));
        }
    }

    #[test]
    fn lazy_db_guard_skips_file_creation_on_meta_update_and_delete() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join(".ccslips/ccslips.db");
        let main = SessionMeta::new_empty(DEFAULT_SESSION_ID, DEFAULT_SESSION_TITLE, true);
        assert!(!update_session_meta(&db, &main).unwrap());
        assert!(!db.exists());
        let (fallback, warn) = delete_session(&db, None, "main").unwrap();
        assert!(warn.is_none());
        assert_eq!(fallback.id, DEFAULT_SESSION_ID);
        assert!(!db.exists());
        assert_eq!(count_sessions_db(&db).unwrap(), 1);
    }

    #[test]
    fn session_crud_switch_fork_and_delete_last_recreates_main() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let db = root.join(".ccslips/ccslips.db");

        let (active, list) = load_or_init_sessions(&db).unwrap();
        assert_eq!(active.id, DEFAULT_SESSION_ID);
        assert_eq!(active.title, DEFAULT_SESSION_TITLE);
        assert_eq!(list.len(), 1);

        let mut mem = ConversationMemory::new(10, 4096);
        mem.push_turn("Draft intro".into(), "Refined intro text.".into());
        mem.set_compression("Earlier summary line".into(), 2, "hybrid-llm");
        let mut main_meta = active;
        main_meta.title = "Main\nInjected".into();
        main_meta.description = "Intro polish".into();
        main_meta.tags = vec!["intro".into(), "#polish".into()];
        main_meta.refresh_stats_from_memory(&mem, true);
        assert!(save_active_session(&db, &main_meta, &mem, false).unwrap());
        assert!(main_meta.matches_query("intro"));
        assert!(main_meta.matches_query("#polish"));
        assert!(!main_meta.matches_query("ablation"));

        let s2 = create_and_activate_session(&db, &main_meta, &mem, Some("Related Work")).unwrap();
        assert_ne!(s2.id, main_meta.id);
        assert!(s2.is_active);
        assert!(s2.id.starts_with("s_") && s2.id.len() == 34);

        let (forked, warn) = fork_session(&db, Some(&root), &main_meta, None).unwrap();
        assert!(warn.is_none());
        assert!(forked.title.contains("(Copy)"));
        assert_eq!(forked.msg_count, 2);

        let switched =
            switch_active_session(&db, &s2, &ConversationMemory::new(10, 4096), &main_meta.id)
                .unwrap();
        assert_eq!(switched.id, main_meta.id);
        assert!(switched.is_active);

        let export = export_session_md(&db, &root, &main_meta, Some(&mem)).unwrap();
        assert!(export.exists());
        let md = fs::read_to_string(&export).unwrap();
        assert!(md.starts_with("# Main Injected\n\n"));
        assert!(md.contains("Compressed Summary:"));
        assert!(md.contains("Earlier summary line"));
        assert!(md.contains("## Turn 1 — You"));
        assert!(md.contains("Draft intro") && md.contains("Refined intro text."));

        // Exporting must not create an unused `subagents/` directory when none exist.
        assert!(!root.join(".ccslips/sessions/main/subagents").exists());

        // `Clear Chat Only` (empty in-memory PMM) must preserve saved DB rows and stats on switch/fork.
        let empty = ConversationMemory::new(10, 4096);
        let (fork_after_clear, _) =
            fork_session(&db, Some(&root), &main_meta, Some(&empty)).unwrap();
        assert_eq!(fork_after_clear.msg_count, 2);
        let s3 = create_and_activate_session(&db, &main_meta, &empty, Some("After Clear")).unwrap();
        assert!(s3.is_active);
        let mut reloaded_main = ConversationMemory::new(10, 4096);
        assert_eq!(
            crate::ai::pmm::db::load_pmm_for_session(&db, &main_meta.id, &mut reloaded_main)
                .unwrap(),
            2
        );
        let listed_after_clear = list_sessions(&db).unwrap();
        let db_main = listed_after_clear
            .iter()
            .find(|s| s.id == main_meta.id)
            .unwrap();
        assert_eq!(db_main.msg_count, 2);

        // Delete all sessions; deleting the last must recreate fresh "main".
        let _ = delete_session(&db, Some(&root), &s2.id).unwrap();
        let _ = delete_session(&db, Some(&root), &s3.id).unwrap();
        let _ = delete_session(&db, Some(&root), &forked.id).unwrap();
        let _ = delete_session(&db, Some(&root), &fork_after_clear.id).unwrap();
        let (recreated, _) = delete_session(&db, Some(&root), &main_meta.id).unwrap();
        assert_eq!(recreated.id, DEFAULT_SESSION_ID);
        assert_eq!(recreated.title, DEFAULT_SESSION_TITLE);
        assert!(recreated.is_active);
        assert!(recreated.updated_at.ends_with('Z'));
    }

    #[test]
    fn export_escapes_backtick_tags() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let db = root.join(".ccslips/ccslips.db");
        let mut meta = SessionMeta::new_empty("main", "Ticks", true);
        meta.tags = vec!["a`b".into()];
        let path =
            export_session_md(&db, &root, &meta, Some(&ConversationMemory::default())).unwrap();
        let md = fs::read_to_string(path).unwrap();
        assert!(md.contains("`` #a`b ``"));
    }

    #[test]
    fn export_numbers_non_alternating_turns_accurately() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let db = root.join(".ccslips/ccslips.db");
        let meta = SessionMeta::new_empty("main", "Non-alt", true);
        let mut mem = ConversationMemory::new(10, 4096);
        mem.push_message(
            crate::ai::endpoints::types::OllamaMessage::with_role_and_content(
                "assistant",
                "orphan reply",
            ),
        );
        mem.push_message(
            crate::ai::endpoints::types::OllamaMessage::with_role_and_content("user", "first user"),
        );
        mem.push_message(
            crate::ai::endpoints::types::OllamaMessage::with_role_and_content("system", "sys note"),
        );
        mem.push_message(
            crate::ai::endpoints::types::OllamaMessage::with_role_and_content(
                "user",
                "second user",
            ),
        );
        let path = export_session_md(&db, &root, &meta, Some(&mem)).unwrap();
        let md = fs::read_to_string(path).unwrap();
        assert!(md.contains("### Assistant\n\norphan reply"));
        assert!(md.contains("## Turn 1 — You\n\nfirst user"));
        assert!(md.contains("### System\n\nsys note"));
        assert!(md.contains("## Turn 2 — You\n\nsecond user"));
    }

    #[test]
    fn relative_age_formats_min_hour_and_day() {
        let now = Utc::now();
        assert_eq!(relative_age_label(&now.to_rfc3339()), "Just now");
        assert_eq!(
            relative_age_label(&(now - chrono::Duration::minutes(12)).to_rfc3339()),
            "12m ago"
        );
        assert_eq!(
            relative_age_label(&(now - chrono::Duration::hours(3)).to_rfc3339()),
            "3h ago"
        );
        assert_eq!(
            relative_age_label(&(now - chrono::Duration::days(4)).to_rfc3339()),
            "4d ago"
        );
    }
}
