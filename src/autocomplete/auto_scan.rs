//! Auto-scanned LaTeX macro autocomplete entries with SQLite persistence.
//!
//! Parses `\newcommand`, `\renewcommand`, `\providecommand`, `\DeclareRobustCommand`,
//! `\DeclareMathOperator`, and `\def` (including multi-line bodies, nested braces,
//! `[N]` arg counts, optional `[default]` args, and `#1..#N` parameters) into
//! [`AutoMacroEntry`] templates persisted in `.ccslips/ccslips.db` under dedicated
//! tables keyed by canonical `workspace_root`.
//!
//! Lifecycle:
//! - First open of a workspace (no `autocomplete_scan_meta` row) triggers a background
//!   scan scoped to `editor.autocomplete_scan_dirs` (default `./src`, `./figs`, `./tab`).
//! - Subsequent opens load directly from SQLite with zero full-workspace scan.
//! - Saving a `.tex`/`.sty`/`.cls` file inside the scan scope re-parses only that file
//!   and replaces only its rows in memory.
//! - Deleting a file or directory removes matching rows.
//! - Normal app exit persists changes atomically only when `dirty`.

use crate::db::{open_existing_db, with_db_tx};
use crate::fileops::workspace::{
    collect_workspace_files, relative_workspace_path, tier_from_relative_path,
};
use crate::text_diff::truncate_chars;
use crate::utils::{is_escaped_byte, strip_tex_comment};
use eframe::egui;
use rusqlite::params;
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

const SCAN_EXTENSIONS: &[&str] = &["tex", "sty", "cls"];
const MAX_MACRO_BODY_BYTES: usize = 16_384;
const MAX_MACRO_BODY_LINES: usize = 200;
const MAX_STORED_BODY_CHARS: usize = 512;

const AUTOCOMPLETE_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS autocomplete_entries (
    workspace_root TEXT NOT NULL,
    trigger        TEXT NOT NULL,
    insert_tpl     TEXT NOT NULL,
    source_file    TEXT NOT NULL,
    arg_count      INTEGER NOT NULL,
    has_optional   INTEGER NOT NULL,
    body           TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_auto_entries_ws_file
    ON autocomplete_entries (workspace_root, source_file);
CREATE TABLE IF NOT EXISTS autocomplete_scan_meta (
    workspace_root TEXT PRIMARY KEY,
    scanned_at     TEXT NOT NULL,
    scan_dirs_json TEXT NOT NULL
);
";

/// One auto-generated macro autocomplete entry discovered by scanning LaTeX sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoMacroEntry {
    pub trigger: String,
    pub insert: String,
    /// Workspace-relative POSIX-style path of the defining file.
    pub source_file: String,
    pub arg_count: u8,
    pub has_optional: bool,
    pub body: String,
}

impl AutoMacroEntry {
    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.trigger.capacity()
            + self.insert.capacity()
            + self.source_file.capacity()
            + self.body.capacity()
    }
}

struct AutoScanOutcome {
    generation: u64,
    workspace_root: PathBuf,
    scan_dirs: Vec<String>,
    entries: Vec<AutoMacroEntry>,
}

/// Manages persisted auto-generated macro completions for the active workspace.
#[derive(Default)]
pub struct AutoAutocompleteState {
    workspace_root: Option<PathBuf>,
    pub entries: Vec<AutoMacroEntry>,
    /// Winner index in `entries` per `trigger` (first-wins by workspace tier then path).
    pub by_trigger: HashMap<String, usize>,
    has_scan_meta: bool,
    scan_dirs_used: Vec<String>,
    dirty: bool,
    scan_generation: u64,
    rx_scan: Option<Receiver<AutoScanOutcome>>,
    pub is_scanning: bool,
}

impl AutoAutocompleteState {
    /// Loads cached entries for `working_dir` from `db_path`, or launches a background scan
    /// when this workspace has never been scanned before.
    pub fn load_for_workspace(
        &mut self,
        db_path: &Path,
        working_dir: &Path,
        scan_dirs: &[String],
        ctx: &egui::Context,
    ) -> Result<Option<usize>, String> {
        let root = canonical_workspace_root(working_dir);
        let root_key = root.to_string_lossy().into_owned();
        self.workspace_root = Some(root.clone());
        self.dirty = false;
        self.entries.clear();
        self.by_trigger.clear();
        self.has_scan_meta = false;
        self.rx_scan = None;
        self.is_scanning = false;

        let Some(conn) = open_existing_db(db_path, AUTOCOMPLETE_SCHEMA_SQL)? else {
            self.start_background_scan(working_dir.to_path_buf(), scan_dirs.to_vec(), ctx);
            return Ok(None);
        };

        let meta = match conn.query_row(
            "SELECT scan_dirs_json FROM autocomplete_scan_meta WHERE workspace_root = ?1",
            params![root_key],
            |row| row.get::<_, String>(0),
        ) {
            Ok(json) => Some(json),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(err) => {
                return Err(format!("Failed to query autocomplete scan meta: {}", err));
            }
        };

        let Some(dirs_json) = meta else {
            self.start_background_scan(working_dir.to_path_buf(), scan_dirs.to_vec(), ctx);
            return Ok(None);
        };

        self.scan_dirs_used =
            serde_json::from_str(&dirs_json).unwrap_or_else(|_| scan_dirs.to_vec());
        let mut stmt = conn
            .prepare(
                "SELECT trigger, insert_tpl, source_file, arg_count, has_optional, body \
                 FROM autocomplete_entries WHERE workspace_root = ?1",
            )
            .map_err(|e| format!("Failed to prepare autocomplete query: {}", e))?;
        let rows = stmt
            .query_map(params![root_key], |row| {
                Ok(AutoMacroEntry {
                    trigger: row.get(0)?,
                    insert: row.get(1)?,
                    source_file: row.get(2)?,
                    arg_count: row.get::<_, i64>(3)?.clamp(0, 9) as u8,
                    has_optional: row.get::<_, i64>(4)? != 0,
                    body: row.get(5)?,
                })
            })
            .map_err(|e| format!("Failed to query autocomplete entries: {}", e))?;
        for row in rows {
            self.entries
                .push(row.map_err(|e| format!("Failed to decode autocomplete row: {}", e))?);
        }
        self.has_scan_meta = true;
        self.rebuild_index();
        Ok(Some(self.entries.len()))
    }

    /// Launches a background scan across `scan_dirs` (replacing entries when finished).
    pub fn start_background_scan(
        &mut self,
        working_dir: PathBuf,
        scan_dirs: Vec<String>,
        ctx: &egui::Context,
    ) {
        let root = canonical_workspace_root(&working_dir);
        self.workspace_root = Some(root.clone());
        self.scan_generation = self.scan_generation.saturating_add(1);
        let generation = self.scan_generation;
        let (tx, rx) = channel();
        self.rx_scan = Some(rx);
        self.is_scanning = true;
        let ctx_clone = ctx.clone();

        thread::spawn(move || {
            let entries = scan_workspace_macros(&root, &scan_dirs);
            let _ = tx.send(AutoScanOutcome {
                generation,
                workspace_root: root,
                scan_dirs,
                entries,
            });
            ctx_clone.request_repaint();
        });
    }

    /// Polls any in-flight background scan and returns `Some(entry_count)` when applied.
    pub fn poll(&mut self) -> Option<usize> {
        let rx = self.rx_scan.as_ref()?;
        let mut latest = None;
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok(outcome) => {
                    if outcome.generation == self.scan_generation {
                        latest = Some(outcome);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        let Some(outcome) = latest else {
            if disconnected {
                self.rx_scan = None;
                self.is_scanning = false;
            }
            return None;
        };
        self.rx_scan = None;
        self.is_scanning = false;
        self.workspace_root = Some(outcome.workspace_root);
        self.scan_dirs_used = outcome.scan_dirs;
        self.entries = outcome.entries;
        self.has_scan_meta = true;
        self.dirty = true;
        self.rebuild_index();
        Some(self.entries.len())
    }

    /// Incrementally updates a saved `.tex`/`.sty`/`.cls` file using already-read `text`,
    /// avoiding a duplicate disk read. Does not overwrite `has_scan_meta` or `scan_dirs_used`
    /// so mid-startup saves cannot persist a partial single-file database.
    pub(crate) fn update_saved_file_text(
        &mut self,
        working_dir: &Path,
        scan_dirs: &[String],
        file_path: &Path,
        text: &str,
    ) -> Option<usize> {
        if !has_macro_extension(file_path) {
            return None;
        }
        let root = self
            .workspace_root
            .clone()
            .unwrap_or_else(|| canonical_workspace_root(working_dir));
        let rel = normalized_rel_string(&root, file_path)?;
        if !is_rel_in_scan_scope(&rel, scan_dirs) {
            return None;
        }
        let parsed = parse_macros_in_text(text, &rel);
        let count = parsed.len();

        self.workspace_root = Some(root);
        self.entries.retain(|e| e.source_file != rel);
        self.entries.extend(parsed);
        self.dirty = true;
        self.rebuild_index();
        Some(count)
    }

    /// Incrementally re-scans a single saved `.tex`/`.sty`/`.cls` file if inside `scan_dirs`.
    #[cfg(test)]
    pub fn rescan_saved_file(
        &mut self,
        working_dir: &Path,
        scan_dirs: &[String],
        file_path: &Path,
    ) -> Option<usize> {
        if !has_macro_extension(file_path) {
            return None;
        }
        let content = fs::read_to_string(file_path).ok()?;
        self.update_saved_file_text(working_dir, scan_dirs, file_path, &content)
    }

    /// Resolves `path` to its normalized workspace-relative POSIX key before deletion so
    /// symlinked or non-canonical paths still match after `fs::remove_*` runs.
    pub(crate) fn resolve_rel_for_delete(&self, working_dir: &Path, path: &Path) -> Option<String> {
        let root = self
            .workspace_root
            .clone()
            .unwrap_or_else(|| canonical_workspace_root(working_dir));
        normalized_rel_string(&root, path)
    }

    /// Drops stored entries whose `source_file` matches or resides under normalized `rel`.
    pub(crate) fn remove_deleted_rel(&mut self, rel: &str) -> bool {
        let prefix = format!("{}/", rel);
        let before = self.entries.len();
        self.entries
            .retain(|e| e.source_file != rel && !e.source_file.starts_with(&prefix));
        if self.entries.len() == before {
            return false;
        }
        self.dirty = true;
        self.rebuild_index();
        true
    }

    /// Drops stored entries whose `source_file` matches or resides under `deleted_path`.
    #[cfg(test)]
    pub fn remove_deleted_path(&mut self, working_dir: &Path, deleted_path: &Path) -> bool {
        let Some(rel) = self.resolve_rel_for_delete(working_dir, deleted_path) else {
            return false;
        };
        self.remove_deleted_rel(&rel)
    }

    /// Persists workspace entries and scan metadata atomically if modified this session.
    pub fn save_if_dirty(&mut self, db_path: &Path) -> Result<bool, String> {
        if !self.dirty || !self.has_scan_meta {
            return Ok(false);
        }
        let Some(ref root) = self.workspace_root else {
            return Ok(false);
        };
        let root_key = root.to_string_lossy().into_owned();
        let now = chrono::Local::now().to_rfc3339();
        let dirs_json =
            serde_json::to_string(&self.scan_dirs_used).unwrap_or_else(|_| "[]".to_string());

        with_db_tx(db_path, AUTOCOMPLETE_SCHEMA_SQL, |tx| {
            tx.execute(
                "DELETE FROM autocomplete_entries WHERE workspace_root = ?1",
                params![root_key],
            )
            .map_err(|e| format!("Failed to clear old autocomplete entries: {}", e))?;

            {
                let mut stmt = tx
                    .prepare(
                        "INSERT INTO autocomplete_entries \
                         (workspace_root, trigger, insert_tpl, source_file, arg_count, has_optional, body) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    )
                    .map_err(|e| format!("Failed to prepare autocomplete insert: {}", e))?;
                for entry in &self.entries {
                    stmt.execute(params![
                        root_key,
                        entry.trigger,
                        entry.insert,
                        entry.source_file,
                        entry.arg_count as i64,
                        i64::from(entry.has_optional),
                        entry.body
                    ])
                    .map_err(|e| format!("Failed to insert autocomplete entry: {}", e))?;
                }
            }

            tx.execute(
                "INSERT INTO autocomplete_scan_meta (workspace_root, scanned_at, scan_dirs_json) \
                 VALUES (?1, ?2, ?3) \
                 ON CONFLICT(workspace_root) DO UPDATE SET scanned_at = excluded.scanned_at, scan_dirs_json = excluded.scan_dirs_json",
                params![root_key, now, dirs_json],
            )
            .map_err(|e| format!("Failed to update autocomplete scan meta: {}", e))?;
            Ok(())
        })?;

        self.dirty = false;
        Ok(true)
    }

    /// Approximate heap bytes owned by auto-scanned entries (for `RightTab::Monitor`).
    pub fn approx_bytes(&self) -> usize {
        let entry_bytes: usize = self.entries.iter().map(AutoMacroEntry::approx_bytes).sum();
        let map_bytes = self.by_trigger.capacity()
            * (std::mem::size_of::<String>() + std::mem::size_of::<usize>());
        let root_bytes = self.workspace_root.as_ref().map_or(0, PathBuf::capacity);
        entry_bytes + map_bytes + root_bytes
    }

    fn rebuild_index(&mut self) {
        // `source_file` is already workspace-relative POSIX; classify directly with zero syscalls.
        self.entries.sort_by(|a, b| {
            let ta = tier_from_relative_path(Path::new(&a.source_file));
            let tb = tier_from_relative_path(Path::new(&b.source_file));
            ta.cmp(&tb)
                .then_with(|| a.source_file.cmp(&b.source_file))
                .then_with(|| a.trigger.cmp(&b.trigger))
        });
        self.by_trigger.clear();
        for (idx, entry) in self.entries.iter().enumerate() {
            self.by_trigger.entry(entry.trigger.clone()).or_insert(idx);
        }
    }
}

/// Scans all `.tex`, `.sty`, and `.cls` files inside `scan_dirs` (or the entire workspace
/// when `scan_dirs` is empty), returning deterministically ordered [`AutoMacroEntry`] items.
pub fn scan_workspace_macros(root: &Path, scan_dirs: &[String]) -> Vec<AutoMacroEntry> {
    let mut files = Vec::new();
    let normalized = normalize_scan_dirs(scan_dirs);
    if normalized.is_empty() {
        files = collect_workspace_files(root, Some(SCAN_EXTENSIONS), &[]);
    } else {
        for scope in normalized {
            let target = if scope.is_empty() {
                root.to_path_buf()
            } else {
                root.join(&scope)
            };
            if target.is_file() {
                if has_macro_extension(&target) {
                    files.push(target);
                }
            } else if target.is_dir() {
                files.extend(collect_workspace_files(&target, Some(SCAN_EXTENSIONS), &[]));
            }
        }
        files.sort();
        files.dedup();
    }

    let mut out = Vec::new();
    for file in files {
        let Some(rel) = normalized_rel_string(root, &file) else {
            continue;
        };
        if let Ok(content) = fs::read_to_string(&file) {
            out.extend(parse_macros_in_text(&content, &rel));
        }
    }
    out
}

fn canonical_workspace_root(working_dir: &Path) -> PathBuf {
    fs::canonicalize(working_dir).unwrap_or_else(|_| working_dir.to_path_buf())
}

fn has_macro_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SCAN_EXTENSIONS.iter().any(|a| ext.eq_ignore_ascii_case(a)))
}

/// Normalizes configured scope entries (`"./src, ./figs"` -> `["src", "figs"]`).
/// Returns an empty vector when the list is empty (meaning "scan whole workspace").
pub fn normalize_scan_dirs(scan_dirs: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in scan_dirs {
        let trimmed = raw.trim().replace('\\', "/");
        if trimmed.is_empty() {
            continue;
        }
        let clean: PathBuf = Path::new(&trimmed)
            .components()
            .filter(|c| !matches!(c, Component::CurDir))
            .collect();
        let s = clean.to_string_lossy().trim_matches('/').replace('\\', "/");
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn normalized_rel_string(root: &Path, path: &Path) -> Option<String> {
    let rel = relative_workspace_path(root, path);
    if rel.is_absolute() {
        return None;
    }
    let s = rel.to_string_lossy().replace('\\', "/");
    (!s.is_empty()).then_some(s)
}

/// Returns `true` when workspace-relative POSIX path `rel` falls inside `scan_dirs`
/// (always `true` when `scan_dirs` is empty or contains `"."`).
pub fn is_rel_in_scan_scope(rel: &str, scan_dirs: &[String]) -> bool {
    let scopes = normalize_scan_dirs(scan_dirs);
    if scopes.is_empty() {
        return true;
    }
    scopes
        .iter()
        .any(|s| s.is_empty() || rel == s || rel.starts_with(&format!("{}/", s)))
}

fn build_insert_template(name: &str, arg_count: u8, has_optional: bool) -> String {
    if arg_count == 0 {
        return format!("\\{}", name);
    }
    let rest = "{}".repeat(usize::from(arg_count - 1));
    if has_optional {
        format!("\\{}[$CURSOR$]{}", name, rest)
    } else {
        format!("\\{}{}{}", name, "{$CURSOR$}", rest)
    }
}

fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

fn read_cmd_name(bytes: &[u8], start: usize) -> (&str, usize) {
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
        end += 1;
    }
    let s = std::str::from_utf8(&bytes[start..end]).unwrap_or("");
    (s, end)
}

/// One macro definition parsed from LaTeX source with exact char offsets for indexing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedMacro {
    pub name: String,
    pub insert: String,
    pub arg_count: u8,
    pub has_optional: bool,
    pub body: String,
    pub line: u32,
    pub name_char_start: usize,
    pub name_char_end: usize,
    pub def_char_start: usize,
    pub def_char_end: usize,
}

/// Replaces unescaped `%...` comment bytes on each line with ASCII spaces (preserving `\r`/`\n`
/// and exact byte indices relative to `raw_text`).
fn blank_tex_comments(raw_text: &str) -> Vec<u8> {
    let mut out = raw_text.as_bytes().to_vec();
    let mut in_comment = false;
    for i in 0..out.len() {
        let b = out[i];
        if b == b'\n' || b == b'\r' {
            in_comment = false;
        } else if in_comment {
            out[i] = b' ';
        } else if b == b'%' && !is_escaped_byte(&out, i) {
            in_comment = true;
            out[i] = b' ';
        }
    }
    out
}

/// Strips `%` comments from each line of a matched macro body for clean preview storage.
fn clean_macro_body(raw_body: &str) -> String {
    let mut cleaned = String::with_capacity(raw_body.len());
    for (idx, line) in raw_body.split('\n').enumerate() {
        if idx > 0 {
            cleaned.push('\n');
        }
        cleaned.push_str(strip_tex_comment(line));
    }
    truncate_chars(cleaned.trim(), MAX_STORED_BODY_CHARS)
}

/// Reads a balanced delimiter group (`{...}` or `[...]`) in byte slice `bytes`, skipping
/// escaped delimiters and enforcing byte/line caps so unclosed braces cannot consume a file.
fn read_balanced_group(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<(usize, usize)> {
    if bytes.get(start) != Some(&open) {
        return None;
    }
    let mut depth = 1usize;
    let mut i = start + 1;
    let mut lines = 0usize;
    while i < bytes.len() {
        if i - start > MAX_MACRO_BODY_BYTES || lines > MAX_MACRO_BODY_LINES {
            return None;
        }
        let b = bytes[i];
        if b == b'\n' {
            lines += 1;
        } else if b == open && !is_escaped_byte(bytes, i) {
            depth += 1;
        } else if b == close && !is_escaped_byte(bytes, i) {
            depth -= 1;
            if depth == 0 {
                return Some((start + 1, i));
            }
        }
        i += 1;
    }
    None
}

/// Reads a target macro name formatted as `{\name}` or bare `\name`, returning
/// `(name, name_byte_start, name_byte_end, after_token_byte)`.
fn read_target_macro_name(bytes: &[u8], pos: usize) -> Option<(&str, usize, usize, usize)> {
    let i = skip_ws(bytes, pos);
    if bytes.get(i) == Some(&b'{') {
        let inner = skip_ws(bytes, i + 1);
        if bytes.get(inner) != Some(&b'\\') {
            return None;
        }
        let name_start = inner + 1;
        let (name, name_end) = read_cmd_name(bytes, name_start);
        if name.is_empty() {
            return None;
        }
        let after_ws = skip_ws(bytes, name_end);
        if bytes.get(after_ws) == Some(&b'}') {
            return Some((name, name_start, name_end, after_ws + 1));
        }
        None
    } else if bytes.get(i) == Some(&b'\\') {
        let name_start = i + 1;
        let (name, name_end) = read_cmd_name(bytes, name_start);
        (!name.is_empty()).then_some((name, name_start, name_end, name_end))
    } else {
        None
    }
}

/// Forward monotonic cursor mapping byte offsets in `raw_text` to `(line_1based, char_offset)`.
struct ByteToCharCursor<'a> {
    raw: &'a str,
    byte_pos: usize,
    char_pos: usize,
    line_1based: u32,
}

impl<'a> ByteToCharCursor<'a> {
    fn new(raw: &'a str) -> Self {
        Self {
            raw,
            byte_pos: 0,
            char_pos: 0,
            line_1based: 1,
        }
    }

    fn advance_to(&mut self, target_byte: usize) -> (u32, usize) {
        if target_byte > self.byte_pos
            && let Some(slice) = self.raw.get(self.byte_pos..target_byte)
        {
            for ch in slice.chars() {
                self.char_pos += 1;
                if ch == '\n' {
                    self.line_1based += 1;
                }
            }
            self.byte_pos = target_byte;
        }
        (self.line_1based, self.char_pos)
    }
}

/// Shared comment-aware balanced-brace macro parser reused by both `auto_scan` (DB templates)
/// and `latex_index` (workspace definitions, hover cards, Go-to-Definition, and usage counts).
pub(crate) fn parse_macros_with_spans(raw_text: &str) -> Vec<ParsedMacro> {
    let bytes = blank_tex_comments(raw_text);
    let mut cursor = ByteToCharCursor::new(raw_text);
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] != b'\\' || is_escaped_byte(&bytes, i) {
            i += 1;
            continue;
        }
        let (cmd, after_cmd) = read_cmd_name(&bytes, i + 1);
        if cmd.is_empty() {
            i += 1;
            continue;
        }

        let parsed = match cmd {
            "newcommand" | "renewcommand" | "providecommand" | "DeclareRobustCommand" => {
                let mut pos = skip_ws(&bytes, after_cmd);
                if bytes.get(pos) == Some(&b'*') {
                    pos += 1;
                }
                if let Some((name, ns, ne, next)) = read_target_macro_name(&bytes, pos) {
                    pos = skip_ws(&bytes, next);
                    let mut arg_count: u8 = 0;
                    if let Some((num_s, num_e)) = read_balanced_group(&bytes, pos, b'[', b']')
                        && let Ok(num_str) = std::str::from_utf8(&bytes[num_s..num_e])
                        && let Ok(n) = num_str.trim().parse::<u8>()
                        && n <= 9
                    {
                        arg_count = n;
                        pos = skip_ws(&bytes, num_e + 1);
                    }
                    let mut has_optional = false;
                    if arg_count >= 1
                        && let Some((_, opt_e)) = read_balanced_group(&bytes, pos, b'[', b']')
                    {
                        has_optional = true;
                        pos = skip_ws(&bytes, opt_e + 1);
                    }
                    read_balanced_group(&bytes, pos, b'{', b'}')
                        .map(|(bs, be)| (name, ns, ne, arg_count, has_optional, bs, be, be + 1))
                } else {
                    None
                }
            }
            "DeclareMathOperator" => {
                let mut pos = skip_ws(&bytes, after_cmd);
                if bytes.get(pos) == Some(&b'*') {
                    pos += 1;
                }
                if let Some((name, ns, ne, next)) = read_target_macro_name(&bytes, pos) {
                    pos = skip_ws(&bytes, next);
                    read_balanced_group(&bytes, pos, b'{', b'}')
                        .map(|(bs, be)| (name, ns, ne, 0u8, false, bs, be, be + 1))
                } else {
                    None
                }
            }
            "def" => {
                let mut pos = skip_ws(&bytes, after_cmd);
                if bytes.get(pos) == Some(&b'\\') {
                    let ns = pos + 1;
                    let (name, ne) = read_cmd_name(&bytes, ns);
                    if name.is_empty() {
                        None
                    } else {
                        pos = skip_ws(&bytes, ne);
                        let mut expected = 1u8;
                        let mut valid_params = true;
                        while pos < bytes.len() && bytes[pos] != b'{' {
                            if bytes[pos] == b'#'
                                && let Some(&digit) = bytes.get(pos + 1)
                                && digit.is_ascii_digit()
                                && (digit - b'0') == expected
                                && expected <= 9
                            {
                                expected += 1;
                                pos = skip_ws(&bytes, pos + 2);
                            } else {
                                valid_params = false;
                                break;
                            }
                        }
                        if valid_params {
                            read_balanced_group(&bytes, pos, b'{', b'}')
                                .map(|(bs, be)| (name, ns, ne, expected - 1, false, bs, be, be + 1))
                        } else {
                            None
                        }
                    }
                } else {
                    None
                }
            }
            _ => None,
        };

        if let Some((name, ns, ne, arg_count, has_optional, bs, be, def_end)) = parsed {
            let (_, def_char_start) = cursor.advance_to(i);
            let (line, name_char_start) = cursor.advance_to(ns);
            let (_, name_char_end) = cursor.advance_to(ne);
            let (_, def_char_end) = cursor.advance_to(def_end);
            let raw_body = raw_text.get(bs..be).unwrap_or("");
            out.push(ParsedMacro {
                name: name.to_string(),
                insert: build_insert_template(name, arg_count, has_optional),
                arg_count,
                has_optional,
                body: clean_macro_body(raw_body),
                line,
                name_char_start,
                name_char_end,
                def_char_start,
                def_char_end,
            });
            i = def_end;
        } else {
            i = after_cmd;
        }
    }

    out
}

/// Extracts custom LaTeX macro autocomplete entries from `raw_text` using the shared
/// balanced-brace parser [`parse_macros_with_spans`].
pub fn parse_macros_in_text(raw_text: &str, source_file: &str) -> Vec<AutoMacroEntry> {
    parse_macros_with_spans(raw_text)
        .into_iter()
        .map(|pm| AutoMacroEntry {
            trigger: format!("\\{}", pm.name),
            insert: pm.insert,
            source_file: source_file.to_string(),
            arg_count: pm.arg_count,
            has_optional: pm.has_optional,
            body: pm.body,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_world_newcommand_def_optional_and_multiline_macros() {
        let sample = r#"
\def\deepseekroeb{{DeepSeek-R1:32b}\xspace}
\def\qwentttb{{Qwen3-coder:30b}\xspace}
\def\pair#1#2{(#1,#2)}
\def\delim#1:#2{skip me}
\newcommand{\TODO}[1]{\textcolor{blue}{TODO: #1}}
\newcommand{\XXX}[0]{\textcolor{darkgreen}{XXX}}
\newcommand{\rev}[3]{{\leavevmode\color{olive}{Revision \##1: #2}}{\leavevmode\color{blue}{#3}}}
\newcommand{\modified}[1]{{\leavevmode\color{darkgreen}{MODIFIED: #1}}}
\newcommand{\removed}[1]{{\leavevmode\color{red}{REMOVED: #1}}}
\newcommand{\aaaa}[1]{{\textcolor{orange}{[AAAA: #1]}}}
\newcommand{\optcmd}[2][default]{#1: #2}
\DeclareMathOperator*{\argmin}{arg\,min}
\newcommand{\takeaway}[2]{
    % comment with unmatched { brace
    \begin{mdframed}[skipabove=10pt, skipbelow=10pt]
        \noindent \textbf{Finding:} #1
        \noindent \textbf{Implication:} #2
    \end{mdframed}
}
"#;
        let parsed = parse_macros_in_text(sample, "src/macros.tex");
        let find = |trig: &str| parsed.iter().find(|e| e.trigger == trig);

        assert_eq!(find("\\deepseekroeb").unwrap().insert, "\\deepseekroeb");
        assert_eq!(find("\\qwentttb").unwrap().insert, "\\qwentttb");
        assert_eq!(find("\\pair").unwrap().insert, "\\pair{$CURSOR$}{}");
        assert!(find("\\delim").is_none());
        assert_eq!(find("\\TODO").unwrap().insert, "\\TODO{$CURSOR$}");
        assert_eq!(find("\\XXX").unwrap().insert, "\\XXX");
        assert_eq!(find("\\rev").unwrap().insert, "\\rev{$CURSOR$}{}{}");
        assert_eq!(find("\\modified").unwrap().insert, "\\modified{$CURSOR$}");
        assert_eq!(find("\\removed").unwrap().insert, "\\removed{$CURSOR$}");
        assert_eq!(find("\\aaaa").unwrap().insert, "\\aaaa{$CURSOR$}");
        assert_eq!(find("\\optcmd").unwrap().insert, "\\optcmd[$CURSOR$]{}");
        assert!(find("\\optcmd").unwrap().has_optional);
        assert_eq!(find("\\argmin").unwrap().insert, "\\argmin");
        assert_eq!(find("\\takeaway").unwrap().insert, "\\takeaway{$CURSOR$}{}");
    }

    #[test]
    fn scope_save_delete_and_sqlite_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("figs")).unwrap();
        fs::create_dir_all(root.join("tab")).unwrap();
        fs::create_dir_all(root.join("old")).unwrap();
        fs::write(root.join("src/a.tex"), r"\newcommand{\alphaCmd}[1]{#1}").unwrap();
        fs::write(root.join("figs/f.tex"), r"\def\figMacro{fig}").unwrap();
        fs::write(root.join("old/skip.tex"), r"\newcommand{\skipMe}{x}").unwrap();

        let scope = vec!["./src".into(), "./figs".into(), "./tab".into()];
        let scanned = scan_workspace_macros(&root, &scope);
        assert!(scanned.iter().any(|e| e.trigger == "\\alphaCmd"));
        assert!(scanned.iter().any(|e| e.trigger == "\\figMacro"));
        assert!(!scanned.iter().any(|e| e.trigger == "\\skipMe"));

        let db_path = root.join(".ccslips/ccslips.db");
        let mut st = AutoAutocompleteState {
            workspace_root: Some(root.clone()),
            entries: scanned,
            has_scan_meta: true,
            scan_dirs_used: scope.clone(),
            dirty: true,
            ..Default::default()
        };
        st.rebuild_index();
        assert!(st.save_if_dirty(&db_path).unwrap());
        assert!(!st.save_if_dirty(&db_path).unwrap());

        // Single-file save replaces old macros in src/a.tex without touching figs/f.tex.
        fs::write(root.join("src/a.tex"), r"\newcommand{\betaCmd}{b}").unwrap();
        assert_eq!(
            st.rescan_saved_file(&root, &scope, &root.join("src/a.tex")),
            Some(1)
        );
        assert!(!st.by_trigger.contains_key("\\alphaCmd"));
        assert!(st.by_trigger.contains_key("\\betaCmd"));
        assert!(st.by_trigger.contains_key("\\figMacro"));
        // Out-of-scope save is ignored.
        assert_eq!(
            st.rescan_saved_file(&root, &scope, &root.join("old/skip.tex")),
            None
        );

        // Delete removes matching rows.
        assert!(st.remove_deleted_path(&root, &root.join("figs/f.tex")));
        assert!(!st.by_trigger.contains_key("\\figMacro"));
        assert!(st.save_if_dirty(&db_path).unwrap());

        // Fresh load reads from DB (no rescan needed).
        let ctx = egui::Context::default();
        let mut loaded = AutoAutocompleteState::default();
        let count = loaded
            .load_for_workspace(&db_path, &root, &scope, &ctx)
            .unwrap();
        assert_eq!(count, Some(1));
        assert!(loaded.by_trigger.contains_key("\\betaCmd"));
    }
}
