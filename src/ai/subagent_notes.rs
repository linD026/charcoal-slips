//! Host-managed per-subagent note files and fixed-location `META_AGENT_NOTE.md` index.
//!
//! Layout under `<workspace>/.ccslips/sessions/<session-id>/` (kept strictly private from model
//! tool schemas, prompts, outputs, `read_file`/`list_dir`, PMM, and `AGENT_MEMORY.md`):
//! - `META_AGENT_NOTE.md` — structured registry split into `## Persistent Tasks`
//!   (preserved across `clear_all()` and app exit) and `## Session Tasks` (capped at
//!   `ai.subagent_notes_max_tasks` and automatically deleted on `clear_all()` / app exit).
//! - `subagents/<task_id>_SUBAGENT_<id>_NOTE.md` — atomic Markdown note containing
//!   metadata header, compact summary, and full worker output.

use crate::ai::AiStatus;
use crate::ai::subagent::SubagentOutcome;
use crate::fileops::workspace::atomic_write_file;
use crate::text_diff::truncate_chars;
use crate::utils::{strip_line_ending, truncate_utf8_bytes};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const PRIVATE_DIR_NAME: &str = ".ccslips";
const SESSIONS_DIR_NAME: &str = "sessions";
const SUBAGENTS_DIR_NAME: &str = "subagents";
const META_FILE_NAME: &str = "META_AGENT_NOTE.md";
const META_HEADER: &str =
    "<!-- ccslips meta-agent note index (host-managed; do not edit manually) -->";
const PERSISTENT_HEADING: &str = "## Persistent Tasks";
const SESSION_HEADING: &str = "## Session Tasks";
const SUMMARY_MAX_CHARS: usize = 220;
const REQUEST_MAX_CHARS: usize = 120;

/// Metadata for one persisted sub-agent note file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentNoteRecord {
    pub subagent_id: String,
    pub name: String,
    pub role: String,
    pub status: String,
    pub lines: usize,
    pub bytes: usize,
    /// Relative path inside `.ccslips/sessions/<session-id>/` (e.g., `subagents/<task>_SUBAGENT_S1_NOTE.md`).
    pub file_rel: String,
    pub summary: String,
}

/// One task wave stored in `META_AGENT_NOTE.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskNoteEntry {
    pub task_id: String,
    pub timestamp: String,
    pub request: String,
    pub subagents: Vec<SubagentNoteRecord>,
}

impl TaskNoteEntry {
    pub fn total_bytes(&self) -> usize {
        self.subagents.iter().map(|s| s.bytes).sum()
    }

    pub fn file_count(&self) -> usize {
        self.subagents.len()
    }

    /// Returns a concise one-line digest across all sub-agents in this task.
    pub fn brief_summary(&self) -> String {
        if !self.request.trim().is_empty() {
            return self.request.clone();
        }
        self.subagents
            .first()
            .map(|s| s.summary.clone())
            .unwrap_or_default()
    }
}

/// Parsed contents of `.ccslips/sessions/<session-id>/META_AGENT_NOTE.md`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MetaNotesIndex {
    pub persistent: Vec<TaskNoteEntry>,
    pub session: Vec<TaskNoteEntry>,
}

impl MetaNotesIndex {
    pub fn total_files(&self) -> usize {
        self.persistent
            .iter()
            .chain(self.session.iter())
            .map(TaskNoteEntry::file_count)
            .sum()
    }

    pub fn total_bytes(&self) -> usize {
        self.persistent
            .iter()
            .chain(self.session.iter())
            .map(TaskNoteEntry::total_bytes)
            .sum()
    }

    pub fn all_newest_first(&self) -> Vec<(bool, &TaskNoteEntry)> {
        let mut out = Vec::with_capacity(self.persistent.len() + self.session.len());
        for t in self.session.iter().rev() {
            out.push((false, t));
        }
        for t in self.persistent.iter().rev() {
            out.push((true, t));
        }
        out
    }
}

/// Result returned per sub-agent right after persisting a wave.
#[derive(Clone, Debug)]
pub struct PersistedSubagentNote {
    pub subagent_id: String,
    pub summary: String,
    pub lines: usize,
    pub bytes: usize,
    pub file_path: PathBuf,
}

/// Generates a restart-safe `task_id` (`YYYYMMDD_HHMMSS_J<job_id>`).
pub fn generate_task_id(job_id: u64) -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (y, m, d, hh, mm, ss) = unix_secs_to_utc(secs);
    format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}_J{}",
        y, m, d, hh, mm, ss, job_id
    )
}

fn format_utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (y, m, d, hh, mm, ss) = unix_secs_to_utc(secs);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        y, m, d, hh, mm, ss
    )
}

/// Converts Unix epoch seconds to `(year, month, day, hour, minute, second)` in UTC.
/// Uses Howard Hinnant's civil-from-days algorithm with zero external dependencies.
fn unix_secs_to_utc(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hh = (rem / 3_600) as u32;
    let mm = ((rem % 3_600) / 60) as u32;
    let ss = (rem % 60) as u32;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d, hh, mm, ss)
}

fn sanitize_single_line(s: &str, max_chars: usize) -> String {
    let mut flat = String::with_capacity(s.len().min(max_chars.saturating_mul(2)));
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch == '\r' || ch == '\n' || ch == '\t' || ch == ' ' {
            if !prev_ws && !flat.is_empty() {
                flat.push(' ');
            }
            prev_ws = true;
        } else if ch == '|' {
            flat.push('/');
            prev_ws = false;
        } else if ch == '`' {
            flat.push('\'');
            prev_ws = false;
        } else {
            flat.push(ch);
            prev_ws = false;
        }
    }
    let trimmed = flat.trim();
    if trimmed.chars().count() > max_chars {
        truncate_chars(trimmed, max_chars)
    } else {
        trimmed.to_string()
    }
}

/// Extracts a concise single-line summary from a worker's output, preferring `## Summary`
/// when present and otherwise taking the first non-empty lines.
pub fn extract_compact_summary(output: &str, max_chars: usize) -> String {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return "(no output)".to_string();
    }
    let mut in_summary = false;
    let mut summary_lines = Vec::new();
    for line in trimmed.lines() {
        let lt = line.trim();
        let lower = lt.to_ascii_lowercase();
        if lower == "## summary" || lower == "### summary" || lower == "summary:" {
            in_summary = true;
            continue;
        }
        if in_summary {
            if lt.starts_with('#') {
                break;
            }
            if !lt.is_empty() {
                summary_lines.push(lt);
                if summary_lines.len() >= 3 {
                    break;
                }
            }
        }
    }
    let chosen = if !summary_lines.is_empty() {
        summary_lines.join(" ")
    } else {
        trimmed
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("---"))
            .take(3)
            .collect::<Vec<_>>()
            .join(" ")
    };
    sanitize_single_line(&chosen, max_chars)
}

/// Deduplicated disk usage summary across all `.ccslips/sessions/*/subagents/*` note files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CowDiskStats {
    pub sessions_with_notes: usize,
    pub total_links: usize,
    pub unique_files: usize,
    pub shared_files: usize,
    pub logical_bytes: u64,
    pub unique_bytes: u64,
    pub saved_bytes: u64,
    pub cow_supported: bool,
}

/// Validates that `dir` is a real (non-symlink) directory resolving strictly inside `canon_root`.
fn validate_dir_in_workspace(canon_root: &Path, dir: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err("Internal note storage directory is invalid.".to_string());
            }
            let canon_d = fs::canonicalize(dir)
                .map_err(|_| "Failed to resolve internal note storage.".to_string())?;
            if !canon_d.starts_with(canon_root) {
                return Err("Internal note storage escapes workspace.".to_string());
            }
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("Failed to inspect internal note storage.".to_string()),
    }
}

fn ensure_session_dirs(
    canon_root: &Path,
    session_id: &str,
    create: bool,
) -> Result<(PathBuf, PathBuf), String> {
    if !safe_id_component(session_id) {
        return Err("Invalid session identifier.".to_string());
    }
    let priv_dir = canon_root.join(PRIVATE_DIR_NAME);
    let sessions_dir = priv_dir.join(SESSIONS_DIR_NAME);
    let sess_dir = sessions_dir.join(session_id);
    let sub_dir = sess_dir.join(SUBAGENTS_DIR_NAME);

    for dir in [&priv_dir, &sessions_dir, &sess_dir, &sub_dir] {
        if !validate_dir_in_workspace(canon_root, dir)? {
            if create {
                fs::create_dir(dir)
                    .map_err(|_| "Failed to initialize internal note storage.".to_string())?;
            } else {
                // Short-circuit on the first missing parent when read-only.
                break;
            }
        }
    }
    Ok((sess_dir, sub_dir))
}

/// Resolves `.ccslips/sessions/<session_id>/` safely without creating an unused `subagents/`
/// directory (used by Markdown export).
pub fn session_dir_only(
    canon_root: &Path,
    session_id: &str,
    create: bool,
) -> Result<PathBuf, String> {
    if !safe_id_component(session_id) {
        return Err("Invalid session identifier.".to_string());
    }
    let priv_dir = canon_root.join(PRIVATE_DIR_NAME);
    let sessions_dir = priv_dir.join(SESSIONS_DIR_NAME);
    let sess_dir = sessions_dir.join(session_id);
    for dir in [&priv_dir, &sessions_dir, &sess_dir] {
        if !validate_dir_in_workspace(canon_root, dir)? {
            if create {
                fs::create_dir(dir)
                    .map_err(|_| "Failed to initialize internal session storage.".to_string())?;
            } else {
                break;
            }
        }
    }
    Ok(sess_dir)
}

/// COW-forks all sub-agent notes from `src_session_id` into `dst_session_id`.
///
/// Uses POSIX `fs::hard_link` (falling back to `fs::copy` on cross-device/unsupported
/// filesystems) for `subagents/*.md` and copies `META_AGENT_NOTE.md` independently.
/// Subsequent note writes always use atomic temp-file write + rename, guaranteeing true
/// copy-on-write isolation with zero refcount table and zero dangling links on delete.
pub fn cow_fork_notes_dir(
    canon_root: &Path,
    src_session_id: &str,
    dst_session_id: &str,
) -> Result<usize, String> {
    if !safe_id_component(src_session_id) || !safe_id_component(dst_session_id) {
        return Err("Invalid session identifier.".to_string());
    }
    if src_session_id == dst_session_id {
        return Err("Cannot fork a session's notes directory onto itself.".to_string());
    }
    let (src_dir, src_sub) = ensure_session_dirs(canon_root, src_session_id, false)?;
    let src_meta = src_dir.join(META_FILE_NAME);
    let has_meta = check_regular_non_symlink(canon_root, &src_meta)?;
    let note_paths: Vec<PathBuf> = if src_sub.is_dir() {
        fs::read_dir(&src_sub)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| check_regular_non_symlink(canon_root, p).unwrap_or(false))
            .collect()
    } else {
        Vec::new()
    };
    if !has_meta && note_paths.is_empty() {
        return Ok(0);
    }

    let dst_candidate = canon_root
        .join(PRIVATE_DIR_NAME)
        .join(SESSIONS_DIR_NAME)
        .join(dst_session_id);
    let dst_existed = validate_dir_in_workspace(canon_root, &dst_candidate).unwrap_or(false);
    let dst_dir = session_dir_only(canon_root, dst_session_id, true)?;
    let copy_result = (|| -> Result<usize, String> {
        if has_meta {
            let content = fs::read_to_string(&src_meta)
                .map_err(|_| "Failed to read source session note index.".to_string())?;
            atomic_write_file(&dst_dir.join(META_FILE_NAME), &content)
                .map_err(|_| "Failed to write forked session note index.".to_string())?;
        }
        let mut linked = 0usize;
        if !note_paths.is_empty() {
            let (_, dst_sub) = ensure_session_dirs(canon_root, dst_session_id, true)?;
            for src_path in &note_paths {
                let Some(name) = src_path.file_name() else {
                    continue;
                };
                let dst_path = dst_sub.join(name);
                let _ = fs::remove_file(&dst_path);
                if fs::hard_link(src_path, &dst_path).is_err() {
                    fs::copy(src_path, &dst_path)
                        .map_err(|_| "Failed to copy sub-agent note during fork.".to_string())?;
                }
                linked += 1;
            }
        }
        Ok(linked)
    })();
    if copy_result.is_err() && !dst_existed {
        let _ = fs::remove_dir_all(&dst_dir);
    }
    copy_result
}

/// Removes `.ccslips/sessions/<session_id>/` safely (surviving hardlinks in forked sessions remain intact).
pub fn delete_session_notes_dir(canon_root: &Path, session_id: &str) -> Result<bool, String> {
    if !safe_id_component(session_id) {
        return Err("Invalid session identifier.".to_string());
    }
    let priv_dir = canon_root.join(PRIVATE_DIR_NAME);
    let sessions_dir = priv_dir.join(SESSIONS_DIR_NAME);
    let dir = sessions_dir.join(session_id);
    if !validate_dir_in_workspace(canon_root, &priv_dir)?
        || !validate_dir_in_workspace(canon_root, &sessions_dir)?
        || !validate_dir_in_workspace(canon_root, &dir)?
    {
        return Ok(false);
    }
    fs::remove_dir_all(&dir).map_err(|e| format!("Failed to remove session note dir: {}", e))?;
    Ok(true)
}

/// Walks `.ccslips/sessions/*/subagents/*` and computes COW-deduplicated disk stats.
pub fn measure_cow_notes_stats(canon_root: &Path) -> CowDiskStats {
    let priv_dir = canon_root.join(PRIVATE_DIR_NAME);
    let sessions_dir = priv_dir.join(SESSIONS_DIR_NAME);
    if !validate_dir_in_workspace(canon_root, &priv_dir).unwrap_or(false)
        || !validate_dir_in_workspace(canon_root, &sessions_dir).unwrap_or(false)
    {
        return CowDiskStats {
            cow_supported: cfg!(unix),
            ..Default::default()
        };
    }
    let Ok(entries) = fs::read_dir(&sessions_dir) else {
        return CowDiskStats {
            cow_supported: cfg!(unix),
            ..Default::default()
        };
    };

    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(unix)]
    let mut seen: std::collections::HashMap<(u64, u64), (u64, usize)> =
        std::collections::HashMap::new();

    let mut stats = CowDiskStats {
        cow_supported: cfg!(unix),
        ..Default::default()
    };

    for sess_entry in entries.flatten() {
        let sess_path = sess_entry.path();
        let Ok(sess_meta) = fs::symlink_metadata(&sess_path) else {
            continue;
        };
        if sess_meta.file_type().is_symlink() || !sess_meta.is_dir() {
            continue;
        }
        let sub_dir = sess_path.join(SUBAGENTS_DIR_NAME);
        let Ok(sub_meta) = fs::symlink_metadata(&sub_dir) else {
            continue;
        };
        if sub_meta.file_type().is_symlink() || !sub_meta.is_dir() {
            continue;
        }
        let Ok(sub_entries) = fs::read_dir(&sub_dir) else {
            continue;
        };
        let mut session_has_note = false;
        for file_entry in sub_entries.flatten() {
            let path = file_entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            session_has_note = true;
            let len = meta.len();
            stats.total_links += 1;
            stats.logical_bytes += len;
            #[cfg(unix)]
            {
                let key = (meta.dev(), meta.ino());
                let entry = seen.entry(key).or_insert((len, 0));
                entry.1 += 1;
            }
            #[cfg(not(unix))]
            {
                stats.unique_files += 1;
                stats.unique_bytes += len;
            }
        }
        if session_has_note {
            stats.sessions_with_notes += 1;
        }
    }

    #[cfg(unix)]
    {
        stats.unique_files = seen.len();
        for (len, count) in seen.values() {
            stats.unique_bytes += *len;
            if *count > 1 {
                stats.shared_files += 1;
            }
        }
        stats.saved_bytes = stats.logical_bytes.saturating_sub(stats.unique_bytes);
    }

    stats
}

fn check_regular_non_symlink(canon_root: &Path, path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err("Internal note file is invalid.".to_string());
            }
            let canon_p = fs::canonicalize(path)
                .map_err(|_| "Failed to resolve internal note file.".to_string())?;
            if !canon_p.starts_with(canon_root) {
                return Err("Internal note file escapes workspace.".to_string());
            }
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("Failed to access internal note file.".to_string()),
    }
}

fn safe_id_component(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Validates and resolves a note's `file_rel` (stored inside `META_AGENT_NOTE.md`) for UI opening.
pub fn resolve_note_path(
    canon_root: &Path,
    session_id: &str,
    file_rel: &str,
) -> Result<PathBuf, String> {
    let rel = Path::new(file_rel.trim());
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err("Invalid note reference.".to_string());
    }
    let (sess_dir, sub_dir) = ensure_session_dirs(canon_root, session_id, false)?;
    let full = sess_dir.join(rel);
    if !full.starts_with(&sub_dir) {
        return Err("Note reference outside internal storage.".to_string());
    }
    if !check_regular_non_symlink(canon_root, &full)? {
        return Err("Note file not found.".to_string());
    }
    Ok(full)
}

fn render_meta_markdown(index: &MetaNotesIndex) -> String {
    let mut out = String::new();
    out.push_str(META_HEADER);
    out.push_str("\n\n");
    out.push_str(PERSISTENT_HEADING);
    out.push('\n');
    write_task_section(&mut out, &index.persistent);
    out.push('\n');
    out.push_str(SESSION_HEADING);
    out.push('\n');
    write_task_section(&mut out, &index.session);
    out
}

fn write_task_section(out: &mut String, tasks: &[TaskNoteEntry]) {
    if tasks.is_empty() {
        out.push_str("(none)\n");
        return;
    }
    for t in tasks {
        out.push_str(&format!("\n### Task `{}` ({})\n", t.task_id, t.timestamp));
        out.push_str(&format!("- Request: {}\n", t.request));
        out.push_str("- Subagents:\n");
        for s in &t.subagents {
            out.push_str(&format!(
                "  - `{}` (`{}`, role: `{}`) | Status: `{}` | Lines: `{}` | Bytes: `{}` | File: `{}`\n",
                s.subagent_id, s.name, s.role, s.status, s.lines, s.bytes, s.file_rel
            ));
            out.push_str(&format!("    - Summary: {}\n", s.summary));
        }
    }
}

fn extract_backticked_after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let rest = line.split_once(marker)?.1;
    let start = rest.find('`')? + 1;
    let end = rest[start..].find('`')? + start;
    Some(&rest[start..end])
}

/// Parses `.ccslips/sessions/<session-id>/META_AGENT_NOTE.md` into structured `Persistent` and `Session` sections.
pub fn parse_meta_markdown(text: &str) -> MetaNotesIndex {
    let mut index = MetaNotesIndex::default();
    let mut in_persistent: Option<bool> = None;
    let mut current_task: Option<TaskNoteEntry> = None;

    let flush =
        |index: &mut MetaNotesIndex, is_pers: Option<bool>, task: &mut Option<TaskNoteEntry>| {
            if let (Some(p), Some(t)) = (is_pers, task.take()) {
                if p {
                    index.persistent.push(t);
                } else {
                    index.session.push(t);
                }
            }
        };

    for raw_line in text.lines() {
        let line = raw_line.trim_end();
        let trimmed = line.trim();
        if trimmed == PERSISTENT_HEADING {
            flush(&mut index, in_persistent, &mut current_task);
            in_persistent = Some(true);
            continue;
        }
        if trimmed == SESSION_HEADING {
            flush(&mut index, in_persistent, &mut current_task);
            in_persistent = Some(false);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### Task `") {
            flush(&mut index, in_persistent, &mut current_task);
            if let Some(end_id) = rest.find('`') {
                let task_id = rest[..end_id].to_string();
                let ts = rest[end_id + 1..]
                    .trim()
                    .strip_prefix('(')
                    .and_then(|s| s.strip_suffix(')'))
                    .unwrap_or("")
                    .to_string();
                current_task = Some(TaskNoteEntry {
                    task_id,
                    timestamp: ts,
                    request: String::new(),
                    subagents: Vec::new(),
                });
            }
            continue;
        }
        let Some(task) = current_task.as_mut() else {
            continue;
        };
        if let Some(req) = trimmed.strip_prefix("- Request:") {
            task.request = req.trim().to_string();
            continue;
        }
        if let Some(sum) = trimmed.strip_prefix("- Summary:") {
            if let Some(last) = task.subagents.last_mut() {
                last.summary = sum.trim().to_string();
            }
            continue;
        }
        if line.starts_with("  - `") && line.contains("| Status:") {
            let after_lead = &line[5..];
            let Some(end_sid) = after_lead.find('`') else {
                continue;
            };
            let subagent_id = after_lead[..end_sid].to_string();
            let rest = &after_lead[end_sid + 1..];
            let name = extract_backticked_after(rest, "(")
                .unwrap_or("")
                .to_string();
            let role = extract_backticked_after(rest, "role:")
                .unwrap_or("")
                .to_string();
            let status = extract_backticked_after(rest, "Status:")
                .unwrap_or("Done")
                .to_string();
            let lines = extract_backticked_after(rest, "Lines:")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let bytes = extract_backticked_after(rest, "Bytes:")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let file_rel = extract_backticked_after(rest, "File:")
                .unwrap_or("")
                .to_string();
            task.subagents.push(SubagentNoteRecord {
                subagent_id,
                name,
                role,
                status,
                lines,
                bytes,
                file_rel,
                summary: String::new(),
            });
        }
    }
    flush(&mut index, in_persistent, &mut current_task);
    index
}

/// Counts sub-agent note records listed in `META_AGENT_NOTE.md` without allocating task/summary structs.
pub fn count_meta_note_files(canon_root: &Path, session_id: &str) -> usize {
    let Ok(sess_dir) = session_dir_only(canon_root, session_id, false) else {
        return 0;
    };
    let meta_path = sess_dir.join(META_FILE_NAME);
    if !check_regular_non_symlink(canon_root, &meta_path).unwrap_or(false) {
        return 0;
    }
    let Ok(file) = fs::File::open(&meta_path) else {
        return 0;
    };
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut count = 0usize;
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if line.starts_with("  - `") && line.contains("| Status:") {
                    count += 1;
                }
            }
        }
    }
    count
}

/// Loads `META_AGENT_NOTE.md` for `session_id` safely (returns empty index when absent).
pub fn load_meta_index(canon_root: &Path, session_id: &str) -> MetaNotesIndex {
    let Ok((sess_dir, _)) = ensure_session_dirs(canon_root, session_id, false) else {
        return MetaNotesIndex::default();
    };
    let meta_path = sess_dir.join(META_FILE_NAME);
    match check_regular_non_symlink(canon_root, &meta_path) {
        Ok(true) => fs::read_to_string(&meta_path)
            .map(|t| parse_meta_markdown(&t))
            .unwrap_or_default(),
        _ => MetaNotesIndex::default(),
    }
}

fn save_meta_index(
    canon_root: &Path,
    session_id: &str,
    index: &MetaNotesIndex,
) -> Result<(), String> {
    let (sess_dir, _) = ensure_session_dirs(canon_root, session_id, true)?;
    let meta_path = sess_dir.join(META_FILE_NAME);
    let _ = check_regular_non_symlink(canon_root, &meta_path)?;
    let content = render_meta_markdown(index);
    atomic_write_file(&meta_path, &content)
        .map_err(|_| "Failed to update internal note index.".to_string())
}

fn delete_task_files(canon_root: &Path, session_id: &str, task: &TaskNoteEntry) {
    for sub in &task.subagents {
        if let Ok(full) = resolve_note_path(canon_root, session_id, &sub.file_rel) {
            let _ = fs::remove_file(full);
        }
    }
}

fn status_label(status: AiStatus) -> &'static str {
    match status {
        AiStatus::Done => "Done",
        AiStatus::Failed => "FAILED",
        AiStatus::Running => "Incomplete",
    }
}

/// Atomically writes one note file per finished sub-agent, appends the task under
/// `## Session Tasks` in `META_AGENT_NOTE.md`, and prunes oldest session tasks past `max_tasks`.
pub fn persist_wave_notes(
    canon_root: &Path,
    session_id: &str,
    task_id: &str,
    request_snippet: &str,
    outcomes: &[SubagentOutcome],
    roles: &[Option<String>],
    max_session_tasks: usize,
) -> Result<Vec<PersistedSubagentNote>, String> {
    if !safe_id_component(task_id) {
        return Err("Invalid task identifier.".to_string());
    }
    let (_, sub_dir) = ensure_session_dirs(canon_root, session_id, true)?;
    let mut persisted = Vec::with_capacity(outcomes.len());
    let mut records = Vec::with_capacity(outcomes.len());

    for (idx, out) in outcomes.iter().enumerate() {
        let sid = format!("S{}", idx + 1);
        let file_name = format!("{}_SUBAGENT_{}_NOTE.md", task_id, sid);
        let file_rel = format!("{}/{}", SUBAGENTS_DIR_NAME, file_name);
        let full_path = sub_dir.join(&file_name);
        let _ = check_regular_non_symlink(canon_root, &full_path)?;

        let role = roles
            .get(idx)
            .and_then(|r| r.as_deref())
            .map(str::trim)
            .unwrap_or("");
        let safe_name = sanitize_single_line(&out.name, 48);
        let safe_role = sanitize_single_line(role, 48);
        let st_label = status_label(out.status);
        let summary = extract_compact_summary(&out.output, SUMMARY_MAX_CHARS);
        let body = format!(
            "---\n\
task_id: {}\n\
subagent_id: {}\n\
name: {}\n\
role: {}\n\
status: {}\n\
prompt_tokens: {}\n\
completion_tokens: {}\n\
duration_ms: {}\n\
---\n\n\
## Summary\n\
{}\n\n\
## Full Output\n\
{}\n",
            task_id,
            sid,
            safe_name,
            safe_role,
            st_label,
            out.usage.prompt_tokens,
            out.usage.completion_tokens,
            out.usage.total_duration_ms,
            summary,
            out.output.trim()
        );

        atomic_write_file(&full_path, &body)
            .map_err(|_| "Failed to save sub-agent note file.".to_string())?;
        let lines = body.lines().count();
        let bytes = body.len();

        records.push(SubagentNoteRecord {
            subagent_id: sid.clone(),
            name: safe_name.clone(),
            role: safe_role,
            status: st_label.to_string(),
            lines,
            bytes,
            file_rel,
            summary: summary.clone(),
        });
        persisted.push(PersistedSubagentNote {
            subagent_id: sid,
            summary,
            lines,
            bytes,
            file_path: full_path,
        });
    }

    let mut index = load_meta_index(canon_root, session_id);
    index.session.push(TaskNoteEntry {
        task_id: task_id.to_string(),
        timestamp: format_utc_now(),
        request: sanitize_single_line(request_snippet, REQUEST_MAX_CHARS),
        subagents: records,
    });

    let cap = max_session_tasks.max(1);
    while index.session.len() > cap {
        let evicted = index.session.remove(0);
        delete_task_files(canon_root, session_id, &evicted);
    }
    save_meta_index(canon_root, session_id, &index)?;
    Ok(persisted)
}

/// Moves `task_id` between `## Session Tasks` and `## Persistent Tasks`.
pub fn set_task_persistent(
    canon_root: &Path,
    session_id: &str,
    task_id: &str,
    persistent: bool,
    max_session_tasks: usize,
) -> Result<(), String> {
    let mut index = load_meta_index(canon_root, session_id);
    if persistent {
        if let Some(pos) = index.session.iter().position(|t| t.task_id == task_id) {
            let task = index.session.remove(pos);
            index.persistent.push(task);
            save_meta_index(canon_root, session_id, &index)?;
        }
    } else if let Some(pos) = index.persistent.iter().position(|t| t.task_id == task_id) {
        let task = index.persistent.remove(pos);
        index.session.push(task);
        let cap = max_session_tasks.max(1);
        while index.session.len() > cap {
            let evicted = index.session.remove(0);
            delete_task_files(canon_root, session_id, &evicted);
        }
        save_meta_index(canon_root, session_id, &index)?;
    }
    Ok(())
}

/// Removes a single task (from either section) and deletes its note files.
pub fn remove_task(canon_root: &Path, session_id: &str, task_id: &str) -> Result<bool, String> {
    let mut index = load_meta_index(canon_root, session_id);
    let mut removed = None;
    if let Some(pos) = index.session.iter().position(|t| t.task_id == task_id) {
        removed = Some(index.session.remove(pos));
    } else if let Some(pos) = index.persistent.iter().position(|t| t.task_id == task_id) {
        removed = Some(index.persistent.remove(pos));
    }
    if let Some(task) = removed {
        delete_task_files(canon_root, session_id, &task);
        save_meta_index(canon_root, session_id, &index)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Deletes all ephemeral `## Session Tasks` note files while preserving `## Persistent Tasks`.
/// Returns the number of session tasks removed.
pub fn prune_session_tasks(canon_root: &Path, session_id: &str) -> Result<usize, String> {
    let mut index = load_meta_index(canon_root, session_id);
    if index.session.is_empty() {
        return Ok(0);
    }
    let count = index.session.len();
    let evicted = std::mem::take(&mut index.session);
    for task in &evicted {
        delete_task_files(canon_root, session_id, task);
    }
    save_meta_index(canon_root, session_id, &index)?;
    Ok(count)
}

/// Renders a bounded, path-free `[Subagent Notes Index]` block for auto-fetching into prompts.
pub fn render_meta_index_compact(
    canon_root: &Path,
    session_id: &str,
    max_bytes: usize,
    limit_tasks: usize,
) -> Option<String> {
    let index = load_meta_index(canon_root, session_id);
    let all = index.all_newest_first();
    if all.is_empty() || max_bytes == 0 {
        return None;
    }
    let mut out = String::from("[Subagent Notes Index]\n");
    for (is_pers, task) in all.into_iter().take(limit_tasks.max(1)) {
        let tag = if is_pers { "persistent" } else { "session" };
        let mut block = format!(
            "- Task `{}` ({}) — {}\n",
            task.task_id,
            tag,
            task.brief_summary()
        );
        for s in &task.subagents {
            block.push_str(&format!(
                "  - `{}` `{}` [{} | {} lines | {} bytes]: {}\n",
                s.subagent_id, s.name, s.status, s.lines, s.bytes, s.summary
            ));
        }
        if out.len() + block.len() > max_bytes {
            out.push_str("(truncated; call `list_subagent_notes` to browse more)\n");
            break;
        }
        out.push_str(&block);
    }
    Some(out.trim_end().to_string())
}

/// Formats model-facing output for `list_subagent_notes` (strictly path-free).
pub fn list_notes_for_tool(
    canon_root: &Path,
    session_id: &str,
    task_id_filter: Option<&str>,
    limit: usize,
) -> String {
    let index = load_meta_index(canon_root, session_id);
    let filter = task_id_filter.map(str::trim).filter(|s| !s.is_empty());
    let entries: Vec<(bool, &TaskNoteEntry)> = index
        .all_newest_first()
        .into_iter()
        .filter(|(_, t)| filter.is_none_or(|fid| t.task_id == fid))
        .take(limit.clamp(1, 50))
        .collect();
    if entries.is_empty() {
        return match filter {
            Some(fid) => format!("[Subagent Notes]\nNo task found matching `{}`.", fid),
            None => "[Subagent Notes]\n(no saved sub-agent notes yet)".to_string(),
        };
    }
    let mut out = String::from("[Subagent Notes]\n");
    for (is_pers, task) in entries {
        let tag = if is_pers { "persistent" } else { "session" };
        out.push_str(&format!(
            "- Task `{}` ({} | {}) — {}\n",
            task.task_id,
            tag,
            task.timestamp,
            task.brief_summary()
        ));
        for s in &task.subagents {
            out.push_str(&format!(
                "  - `{}` (`{}`) | {} | {} lines | {} bytes — {}\n",
                s.subagent_id, s.name, s.status, s.lines, s.bytes, s.summary
            ));
        }
    }
    out.trim_end().to_string()
}

/// Streams a bounded line/byte slice from one sub-agent note by opaque `(task_id, subagent_id)`.
/// Never reveals backing filesystem paths in outputs or errors.
#[allow(clippy::too_many_arguments)]
pub fn read_note_slice(
    canon_root: &Path,
    session_id: &str,
    task_id_opt: Option<&str>,
    subagent_id: &str,
    start_line: usize,
    end_line_opt: Option<usize>,
    max_lines: usize,
    max_bytes: usize,
) -> Result<(String, String, String, Option<usize>), String> {
    let target_sub = subagent_id.trim();
    if target_sub.is_empty() {
        return Err("Missing required `subagent_id` (e.g., \"S1\").".to_string());
    }
    let index = load_meta_index(canon_root, session_id);
    let all = index.all_newest_first();
    if all.is_empty() {
        return Err("No saved sub-agent notes are available.".to_string());
    }
    let req_task = task_id_opt.map(str::trim).filter(|s| !s.is_empty());
    let (_, task) = if let Some(tid) = req_task {
        all.into_iter()
            .find(|(_, t)| t.task_id == tid)
            .ok_or_else(|| format!("Sub-agent note task '{}' was not found.", tid))?
    } else {
        all[0]
    };
    let sub = task
        .subagents
        .iter()
        .find(|s| {
            s.subagent_id.eq_ignore_ascii_case(target_sub)
                || s.name.eq_ignore_ascii_case(target_sub)
        })
        .ok_or_else(|| {
            format!(
                "Sub-agent '{}' was not found in task '{}'.",
                target_sub, task.task_id
            )
        })?;

    let full_path = resolve_note_path(canon_root, session_id, &sub.file_rel)?;
    let file = fs::File::open(&full_path)
        .map_err(|_| "Failed to read requested sub-agent note.".to_string())?;
    let mut reader = BufReader::new(file);

    let start = start_line.max(1);
    let cap_lines = max_lines.max(1);
    let cap_bytes = max_bytes.max(128);
    let effective_end = end_line_opt
        .map(|e| e.max(start).min(start.saturating_add(cap_lines - 1)))
        .unwrap_or_else(|| start.saturating_add(cap_lines - 1));

    let mut buf = String::new();
    let mut line_no = 0usize;
    let mut used_bytes = 0usize;
    let mut out_lines = Vec::new();
    let mut last_line = 0usize;
    let mut has_more = false;
    let mut truncated_by_bytes = false;

    loop {
        buf.clear();
        let n = reader
            .read_line(&mut buf)
            .map_err(|_| "Failed to read requested sub-agent note.".to_string())?;
        if n == 0 {
            break;
        }
        line_no += 1;
        if line_no < start {
            continue;
        }
        if line_no > effective_end {
            has_more = true;
            break;
        }
        let clean = strip_line_ending(&buf);
        let formatted = format!("L{}: {}", line_no, clean);
        let line_bytes = formatted.len() + 1;
        if used_bytes + line_bytes > cap_bytes {
            if out_lines.is_empty() {
                let budget = cap_bytes.saturating_sub(16);
                let clipped = truncate_utf8_bytes(&formatted, budget);
                out_lines.push(format!("{} [truncated]", clipped));
                last_line = line_no;
            }
            truncated_by_bytes = true;
            has_more = true;
            break;
        }
        used_bytes += line_bytes;
        out_lines.push(formatted);
        last_line = line_no;
    }

    if out_lines.is_empty() {
        return Err(format!(
            "Requested start_line={} exceeds total lines ({}) for note '{}' in task '{}'.",
            start, line_no, sub.subagent_id, task.task_id
        ));
    }

    let hint = if has_more {
        let next = if truncated_by_bytes && last_line == start {
            start + 1
        } else {
            last_line + 1
        };
        format!(" | more — pass start_line={}", next)
    } else {
        " | end of note".to_string()
    };
    let header = format!(
        "[Subagent Note | task={} | id={} ({}) | lines {}-{}{}]",
        task.task_id, sub.subagent_id, sub.name, start, last_line, hint
    );
    let text = format!("{}\n{}", header, out_lines.join("\n"));
    Ok((
        text,
        task.task_id.clone(),
        sub.subagent_id.clone(),
        Some(last_line),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::TokenUsage;

    fn sample_outcome(name: &str, output: &str, status: AiStatus) -> SubagentOutcome {
        SubagentOutcome {
            name: name.to_string(),
            status,
            output: output.to_string(),
            usage: TokenUsage {
                prompt_tokens: 100,
                completion_tokens: 50,
                total_duration_ms: 420,
                ..Default::default()
            },
        }
    }

    #[test]
    fn persist_pin_prune_and_read_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let sid_key = "main";
        let outcomes = vec![
            sample_outcome(
                "intro",
                "## Summary\nFound 2 tense issues.\n\n## Details\nLine A\nLine B\nLine C",
                AiStatus::Done,
            ),
            sample_outcome("methods", "Clean section.", AiStatus::Done),
        ];
        persist_wave_notes(
            &root,
            sid_key,
            "20261228_180000_J1",
            "Check P1-P4",
            &outcomes,
            &[],
            5,
        )
        .unwrap();
        persist_wave_notes(
            &root,
            sid_key,
            "20261228_180100_J2",
            "Check P5",
            &outcomes,
            &[],
            5,
        )
        .unwrap();

        let idx = load_meta_index(&root, sid_key);
        assert_eq!(idx.session.len(), 2);
        assert!(idx.persistent.is_empty());

        set_task_persistent(&root, sid_key, "20261228_180000_J1", true, 5).unwrap();
        let pruned = prune_session_tasks(&root, sid_key).unwrap();
        assert_eq!(pruned, 1);

        let after = load_meta_index(&root, sid_key);
        assert_eq!(after.persistent.len(), 1);
        assert!(after.session.is_empty());
        assert_eq!(after.persistent[0].task_id, "20261228_180000_J1");

        let (text, tid, sid, _) = read_note_slice(
            &root,
            sid_key,
            Some("20261228_180000_J1"),
            "S1",
            1,
            Some(5),
            50,
            4096,
        )
        .unwrap();
        assert_eq!(tid, "20261228_180000_J1");
        assert_eq!(sid, "S1");
        assert!(!text.contains(".ccslips"));
        assert!(!text.contains("META_AGENT_NOTE"));

        let listed = list_notes_for_tool(&root, sid_key, None, 10);
        assert!(listed.contains("20261228_180000_J1"));
        assert!(!listed.contains(".ccslips"));
        assert!(!listed.contains("subagents/"));
        assert!(
            render_meta_index_compact(&root, sid_key, 4096, 5)
                .unwrap()
                .contains("Found 2 tense issues.")
        );
    }

    #[test]
    fn persist_prunes_oldest_session_tasks_beyond_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let out = vec![sample_outcome("w", "hello", AiStatus::Done)];
        for i in 1..=7 {
            let tid = format!("20261228_18000{}_J{}", i, i);
            persist_wave_notes(&root, "main", &tid, "req", &out, &[], 5).unwrap();
        }
        let idx = load_meta_index(&root, "main");
        assert_eq!(idx.session.len(), 5);
        assert_eq!(idx.session[0].task_id, "20261228_180003_J3");
        assert!(
            !root
                .join(".ccslips/sessions/main/subagents/20261228_180001_J1_SUBAGENT_S1_NOTE.md")
                .exists()
        );
    }

    #[cfg(unix)]
    #[test]
    fn cow_fork_shares_inodes_isolates_edits_and_measures_savings() {
        use std::os::unix::fs::MetadataExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let out = vec![sample_outcome("w", "Shared body content", AiStatus::Done)];
        persist_wave_notes(&root, "main", "T1", "req", &out, &[], 5).unwrap();

        let linked = cow_fork_notes_dir(&root, "main", "fork1").unwrap();
        assert_eq!(linked, 1);

        let p_main = root.join(".ccslips/sessions/main/subagents/T1_SUBAGENT_S1_NOTE.md");
        let p_fork = root.join(".ccslips/sessions/fork1/subagents/T1_SUBAGENT_S1_NOTE.md");
        assert_eq!(
            fs::metadata(&p_main).unwrap().ino(),
            fs::metadata(&p_fork).unwrap().ino()
        );

        let shared_stats = measure_cow_notes_stats(&root);
        assert_eq!(shared_stats.sessions_with_notes, 2);
        assert_eq!(shared_stats.total_links, 2);
        assert_eq!(shared_stats.unique_files, 1);
        assert_eq!(shared_stats.shared_files, 1);
        assert!(shared_stats.saved_bytes > 0);
        assert_eq!(
            shared_stats.logical_bytes,
            shared_stats.unique_bytes + shared_stats.saved_bytes
        );

        // Overwriting via persist_wave_notes (atomic temp+rename) breaks hardlink without mutating sibling.
        let new_out = vec![sample_outcome("w", "Fork modified body", AiStatus::Done)];
        persist_wave_notes(&root, "fork1", "T1", "req", &new_out, &[], 5).unwrap();
        assert_ne!(
            fs::metadata(&p_main).unwrap().ino(),
            fs::metadata(&p_fork).unwrap().ino()
        );
        assert!(fs::read_to_string(&p_main).unwrap().contains("Shared body"));
        assert!(
            fs::read_to_string(&p_fork)
                .unwrap()
                .contains("Fork modified")
        );

        // Reject self-forking so source files are never unlinked before hard_link fails.
        assert!(cow_fork_notes_dir(&root, "fork1", "fork1").is_err());

        // Deleting main leaves fork1's note intact.
        assert!(delete_session_notes_dir(&root, "main").unwrap());
        assert!(!p_main.exists());
        assert!(p_fork.exists());
        assert_eq!(
            count_meta_note_files(&root, "fork1"),
            load_meta_index(&root, "fork1").total_files()
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_meta_file() {
        let tmp = tempfile::tempdir().unwrap();
        let ext = tmp.path().join("outside.md");
        fs::write(&ext, "secret").unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(root.join(".ccslips/sessions/main")).unwrap();
        std::os::unix::fs::symlink(&ext, root.join(".ccslips/sessions/main/META_AGENT_NOTE.md"))
            .unwrap();
        let res = save_meta_index(&root, "main", &MetaNotesIndex::default());
        assert!(res.is_err());
    }
}
