//! Lightweight, `OnceLock`-cached LaTeX symbol indexer supporting incremental per-file
//! updates while typing and background full-workspace hydration.
//!
//! Feeds autocomplete details, Go-to-Definition (`Ctrl+Enter`), and definition hover cards.

use crate::fileops::collect_workspace_files;
use crate::fileops::workspace::{
    canonical_wd_if_needed, relative_workspace_path_with_canon, tier_from_relative_path,
};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime};

/// Cap on raw modified `.tex` content buffered between Pass 1 and Pass 2 during workspace scan.
const MAX_PASS2_BUFFER_BYTES: usize = 2 * 1024 * 1024;

/// Compact file metadata used to distinguish untouched vs. modified files across rescans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStatus {
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl FileStatus {
    /// Captures `(len, modified)` via `stat` without reading file contents.
    pub fn from_path(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

/// Snapshot of compact file statuses and parsed per-file symbols reused by incremental rescans.
#[derive(Clone, Debug, Default)]
pub struct PrevScanSnapshot {
    pub file_statuses: HashMap<PathBuf, FileStatus>,
    pub per_file: HashMap<PathBuf, FileSymbolData>,
    pub indexed_macros: HashSet<String>,
}

/// Category of an indexed LaTeX symbol token inside an editor buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SymbolKind {
    Citation,
    Label,
    Macro,
    Acronym,
    Image,
    InputFile,
}

/// Resolved source target for Go-to-Definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolLocation {
    pub file: PathBuf,
    pub line: u32,
    pub char_start: usize,
    pub preview: String,
}

/// `\label{...}` declaration with optional enclosing `\caption{...}` text.
#[derive(Clone, Debug)]
pub struct LabelDef {
    pub name: String,
    pub file: PathBuf,
    pub line: u32,
    pub char_start: usize,
    pub caption: Option<String>,
}

/// Custom LaTeX macro definition (`\newcommand`, `\DeclareMathOperator`, ...).
#[derive(Clone, Debug)]
pub struct MacroDef {
    pub name: String,
    pub body: String,
    pub file: PathBuf,
    pub line: u32,
    pub char_start: usize,
}

/// Acronym declaration (`\newacronym` / `\acro`).
#[derive(Clone, Debug)]
pub struct AcronymDef {
    pub key: String,
    pub short: String,
    pub long: String,
    pub file: PathBuf,
    pub line: u32,
}

/// Inline symbol span in a file used for hover hit-testing, inlay hints, and Go-to-Def.
#[derive(Clone, Debug)]
pub struct TokenSpan {
    pub kind: SymbolKind,
    pub is_definition: bool,
    pub key: String,
    pub line: u32,
    pub char_start: usize,
    pub char_end: usize,
}

/// Usage site shown inside definition hover cards (`N refs:\n1. file:line — snippet`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefLocation {
    pub file: PathBuf,
    pub line: u32,
    pub char_start: usize,
    pub snippet: String,
}

/// Live-line hover target detected directly under the pointer without relying on stale char offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoverTarget {
    pub kind: SymbolKind,
    pub is_definition: bool,
    pub keys: Vec<String>,
}

/// Parsed per-file summary retained so typing in one file never re-reads other workspace files.
#[derive(Clone, Debug, Default)]
pub struct FileSymbolData {
    pub labels: Vec<LabelDef>,
    pub macros: Vec<MacroDef>,
    pub acronyms: Vec<AcronymDef>,
    pub tokens: Vec<TokenSpan>,
    pub has_definitions: bool,
    pub max_token_span: usize,
    /// Exact `[start_char, end_char)` spans of macro definitions skipped during Pass 2 usage counting.
    pub macro_def_char_spans: Vec<(usize, usize)>,
    pub ref_counts: HashMap<(SymbolKind, String), usize>,
    pub ref_locations: HashMap<(SymbolKind, String), Vec<RefLocation>>,
}

impl FileSymbolData {
    /// Returns `true` when `char_idx` falls inside any parsed macro definition header or body.
    fn is_in_macro_def(&self, char_idx: usize) -> bool {
        self.macro_def_char_spans
            .iter()
            .any(|&(s, e)| char_idx >= s && char_idx < e)
    }

    /// Sorts tokens by start position and caches O(1) hover-overlay metadata.
    fn finalize_tokens(&mut self) {
        self.tokens.sort_by_key(|t| (t.char_start, t.char_end));
        self.has_definitions = self.tokens.iter().any(|t| t.is_definition);
        self.max_token_span = self
            .tokens
            .iter()
            .map(|t| t.char_end.saturating_sub(t.char_start))
            .max()
            .unwrap_or(0);
    }
}

struct CompiledPatterns {
    label: Regex,
    ref_cmd: Regex,
    cite: Regex,
    img: Regex,
    input: Regex,
    acro_def: Regex,
    acro_use: Regex,
    env: Regex,
    caption: Regex,
}

fn patterns() -> &'static CompiledPatterns {
    static PATTERNS: OnceLock<CompiledPatterns> = OnceLock::new();
    PATTERNS.get_or_init(|| CompiledPatterns {
        label: Regex::new(r"\\label\{([^}]+)\}").unwrap(),
        ref_cmd: Regex::new(r"\\(?:eqref|cref|Cref|autoref|nameref|ref)\{([^}]+)\}").unwrap(),
        cite: Regex::new(
            r"\\(?:cite[a-zA-Z]*|Cite[a-zA-Z]*|footcite|textcite|parencite|nocite)(?:\[[^\]]*\])*\{([^}]+)\}",
        )
        .unwrap(),
        img: Regex::new(r"\\includegraphics(?:\[[^\]]*\])?\{([^}]+)\}").unwrap(),
        input: Regex::new(r"\\(?:input|include)\{([^}]+)\}").unwrap(),
        acro_def: Regex::new(r"\\(?:newacronym|acro)\{([^}]+)\}(?:\{([^}]+)\})?\{([^}]+)\}")
            .unwrap(),
        acro_use: Regex::new(r"\\(?:gls|glspl|Gls|ac|acp|Ac|acs|acl)\{([^}]+)\}").unwrap(),
        env: Regex::new(r"\\(begin|end)\{(?:figure\*?|table\*?|equation\*?|align\*?|gather\*?)\}")
            .unwrap(),
        caption: Regex::new(r"\\caption(?:\[[^\]]*\])?\{([^}]+)\}").unwrap(),
    })
}

/// Disjoint phase timings and Pass 2 status from [`LatexWorkspaceIndex::scan_workspace_with_seed`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanStats {
    pub pass1_ms: u128,
    pub pass2_ms: u128,
    pub pass2_skipped: bool,
    pub new_macro_count: usize,
    pub removed_macro_count: usize,
}

fn is_tex_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tex"))
}

/// Scans `content` for `\name` control words matching `is_target` using an ASCII byte scanner
/// (skipping escaped `\\name`, unescaped `%` comments, and macro definition spans) and appends
/// usage counts, reference locations, and token spans to `pdata`. Returns the number of hits added.
fn collect_macro_calls_in_file(
    path: &Path,
    content: &str,
    pdata: &mut FileSymbolData,
    is_target: impl Fn(&str) -> bool,
) -> usize {
    let mut hits = 0usize;
    let mut line_char_offset = 0usize;
    for (line_idx, raw_line_full) in content.split_inclusive('\n').enumerate() {
        let raw_line = raw_line_full.trim_end_matches(['\r', '\n']);
        let line_1based = (line_idx + 1) as u32;
        let raw_chars = raw_line_full.chars().count();
        let code_line = strip_tex_comment(raw_line);
        if !code_line.trim().is_empty() {
            let bytes = code_line.as_bytes();
            let mut snippet: Option<String> = None;
            let mut i = 0usize;
            let mut last_byte = 0usize;
            let mut last_chars = 0usize;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    let start = i + 1;
                    let mut end = start;
                    while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
                        end += 1;
                    }
                    if end > start && !is_escaped_byte(bytes, i) {
                        let name = &code_line[start..end];
                        if is_target(name) {
                            last_chars += code_line[last_byte..i].chars().count();
                            last_byte = i;
                            let c_start = line_char_offset + last_chars;
                            // `\` and `[a-zA-Z]+` are single-byte ASCII characters.
                            let c_end = c_start + (end - i);
                            if !pdata.is_in_macro_def(c_start) {
                                hits += 1;
                                let key = (SymbolKind::Macro, name.to_string());
                                *pdata.ref_counts.entry(key.clone()).or_insert(0) += 1;
                                pdata
                                    .ref_locations
                                    .entry(key)
                                    .or_default()
                                    .push(RefLocation {
                                        file: path.to_path_buf(),
                                        line: line_1based,
                                        char_start: c_start,
                                        snippet: snippet
                                            .get_or_insert_with(|| trim_snippet(code_line))
                                            .clone(),
                                    });
                                pdata.tokens.push(TokenSpan {
                                    kind: SymbolKind::Macro,
                                    is_definition: false,
                                    key: name.to_string(),
                                    line: line_1based,
                                    char_start: c_start,
                                    char_end: c_end,
                                });
                            }
                        }
                    }
                    i = end;
                } else {
                    i += 1;
                }
            }
        }
        line_char_offset += raw_chars;
    }
    hits
}

/// Aggregated LaTeX workspace symbol index.
#[derive(Default, Clone, Debug)]
pub struct LatexWorkspaceIndex {
    pub working_dir: PathBuf,
    pub per_file: HashMap<PathBuf, FileSymbolData>,
    pub file_statuses: HashMap<PathBuf, FileStatus>,
    /// Macro names whose call sites are fully indexed across all `per_file` entries.
    pub indexed_macros: HashSet<String>,
    pub labels: HashMap<String, LabelDef>,
    pub macros: HashMap<String, MacroDef>,
    pub acronyms: HashMap<String, AcronymDef>,
    pub ref_counts: HashMap<(SymbolKind, String), usize>,
    pub refs_by_target: HashMap<(SymbolKind, String), Vec<RefLocation>>,
}

/// Parses `.tex` files fully; for `.sty`/`.cls` only extracts custom macro/acronym definitions.
impl LatexWorkspaceIndex {
    /// Captures compact statuses and parsed per-file data so a background rescan can skip
    /// re-reading untouched files from disk.
    pub fn scan_snapshot(&self) -> PrevScanSnapshot {
        PrevScanSnapshot {
            file_statuses: self.file_statuses.clone(),
            per_file: self.per_file.clone(),
            indexed_macros: self.indexed_macros.clone(),
        }
    }

    /// Scans all workspace `.tex`, `.sty`, and `.cls` files (safe to run on a background thread).
    pub fn scan_workspace(working_dir: &Path) -> Self {
        Self::scan_workspace_incremental(working_dir, &HashSet::new(), None).0
    }

    /// Scans all workspace `.tex`, `.sty`, and `.cls` files while seeding Pass 1 usage collection
    /// with cached macro names (without leading `\`).
    ///
    /// Pass 2 runs only for brand-new macro definitions absent from `seeded_macros`, skipping
    /// Pass 2 completely when no new macro appears. Removed seeded macros are pruned before
    /// rebuilding lookup tables once. `pass1_ms` and `pass2_ms` measure disjoint intervals.
    pub fn scan_workspace_with_seed(
        working_dir: &Path,
        seeded_macros: &HashSet<String>,
    ) -> (Self, ScanStats) {
        Self::scan_workspace_incremental(working_dir, seeded_macros, None)
    }

    /// Scans workspace files incrementally using compact [`FileStatus`] entries from `prev`.
    ///
    /// Untouched files reuse `prev.per_file` without re-reading disk contents in Pass 1; modified
    /// `.tex` files buffer raw contents only up to `MAX_PASS2_BUFFER_BYTES` and overflow paths
    /// (plus untouched files needing newly added macros) stream one file at a time in Pass 2.
    pub fn scan_workspace_incremental(
        working_dir: &Path,
        seeded_macros: &HashSet<String>,
        prev: Option<&PrevScanSnapshot>,
    ) -> (Self, ScanStats) {
        let mut index = Self {
            working_dir: working_dir.to_path_buf(),
            ..Self::default()
        };
        let mut stats = ScanStats::default();
        let mut modified_tex_buffered: Vec<(PathBuf, String)> = Vec::new();
        let mut modified_tex_reread: Vec<PathBuf> = Vec::new();
        let mut untouched_tex_paths: Vec<PathBuf> = Vec::new();
        let mut untouched_set: HashSet<PathBuf> = HashSet::new();
        let mut buffered_bytes = 0usize;
        let mut dirty_token_files: HashSet<PathBuf> = HashSet::new();
        let has_seed = !seeded_macros.is_empty();

        let t_pass1 = Instant::now();
        for path in collect_workspace_files(working_dir, Some(&["tex", "sty", "cls"]), &[]) {
            let is_tex = is_tex_path(&path);
            let status = FileStatus::from_path(&path);
            if let Some(prev_snap) = prev
                && let Some(st) = status
                && prev_snap.file_statuses.get(&path) == Some(&st)
                && let Some(prev_data) = prev_snap.per_file.get(&path)
            {
                index.file_statuses.insert(path.clone(), st);
                index.per_file.insert(path.clone(), prev_data.clone());
                untouched_set.insert(path.clone());
                if is_tex {
                    untouched_tex_paths.push(path);
                }
                continue;
            }

            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let mut data = parse_single_tex_file(&path, &content);
            if is_tex
                && has_seed
                && collect_macro_calls_in_file(&path, &content, &mut data, |name| {
                    seeded_macros.contains(name)
                }) > 0
            {
                dirty_token_files.insert(path.clone());
            }
            if let Some(st) = status {
                index.file_statuses.insert(path.clone(), st);
            }
            index.per_file.insert(path.clone(), data);
            if is_tex {
                let len = content.len();
                if buffered_bytes.saturating_add(len) <= MAX_PASS2_BUFFER_BYTES {
                    buffered_bytes = buffered_bytes.saturating_add(len);
                    modified_tex_buffered.push((path, content));
                } else {
                    modified_tex_reread.push(path);
                }
            }
        }
        stats.pass1_ms = t_pass1.elapsed().as_millis();

        let defined_macros: HashSet<String> = index
            .per_file
            .values()
            .flat_map(|d| d.macros.iter().map(|m| m.name.clone()))
            .collect();
        // Keep `new_for_modified` strictly disjoint from `seeded_macros` so Pass 2 never double-counts.
        let new_for_modified: HashSet<&str> = defined_macros
            .iter()
            .map(String::as_str)
            .filter(|name| !seeded_macros.contains(*name))
            .collect();
        let new_for_untouched: HashSet<&str> = prev
            .map(|p| {
                defined_macros
                    .iter()
                    .map(String::as_str)
                    .filter(|name| !p.indexed_macros.contains(*name))
                    .collect()
            })
            .unwrap_or_default();
        let removed_for_modified: HashSet<&str> = seeded_macros
            .iter()
            .map(String::as_str)
            .filter(|name| !defined_macros.contains(*name))
            .collect();
        let removed_for_untouched: HashSet<&str> = prev
            .map(|p| {
                p.indexed_macros
                    .iter()
                    .map(String::as_str)
                    .filter(|name| !defined_macros.contains(*name))
                    .collect()
            })
            .unwrap_or_default();
        stats.new_macro_count = if untouched_set.is_empty() {
            new_for_modified.len()
        } else {
            new_for_modified.union(&new_for_untouched).count()
        };
        stats.removed_macro_count = if untouched_set.is_empty() {
            removed_for_modified.len()
        } else {
            removed_for_modified.union(&removed_for_untouched).count()
        };

        let need_mod_pass2 = !new_for_modified.is_empty()
            && (!modified_tex_buffered.is_empty() || !modified_tex_reread.is_empty());
        let need_untouched_pass2 = !new_for_untouched.is_empty() && !untouched_tex_paths.is_empty();
        if need_mod_pass2 || need_untouched_pass2 {
            let t_pass2 = Instant::now();
            if need_mod_pass2 {
                for (path, content) in &modified_tex_buffered {
                    if let Some(pdata) = index.per_file.get_mut(path)
                        && collect_macro_calls_in_file(path, content, pdata, |name| {
                            new_for_modified.contains(name)
                        }) > 0
                    {
                        dirty_token_files.insert(path.clone());
                    }
                }
                drop(modified_tex_buffered);
                for path in &modified_tex_reread {
                    if let Ok(content) = fs::read_to_string(path)
                        && let Some(pdata) = index.per_file.get_mut(path)
                        && collect_macro_calls_in_file(path, &content, pdata, |name| {
                            new_for_modified.contains(name)
                        }) > 0
                    {
                        dirty_token_files.insert(path.clone());
                    }
                }
            } else {
                drop(modified_tex_buffered);
            }
            if need_untouched_pass2 {
                for path in &untouched_tex_paths {
                    if let Ok(content) = fs::read_to_string(path)
                        && let Some(pdata) = index.per_file.get_mut(path)
                        && collect_macro_calls_in_file(path, &content, pdata, |name| {
                            new_for_untouched.contains(name)
                        }) > 0
                    {
                        dirty_token_files.insert(path.clone());
                    }
                }
            }
            stats.pass2_ms = t_pass2.elapsed().as_millis();
        } else {
            drop(modified_tex_buffered);
            stats.pass2_skipped = true;
        }

        if !removed_for_modified.is_empty() || !removed_for_untouched.is_empty() {
            for (path, pdata) in &mut index.per_file {
                let removed = if untouched_set.contains(path) {
                    &removed_for_untouched
                } else {
                    &removed_for_modified
                };
                if removed.is_empty() {
                    continue;
                }
                let prev_len = pdata.tokens.len();
                pdata.ref_counts.retain(|(kind, name), _| {
                    !(*kind == SymbolKind::Macro && removed.contains(name.as_str()))
                });
                pdata.ref_locations.retain(|(kind, name), _| {
                    !(*kind == SymbolKind::Macro && removed.contains(name.as_str()))
                });
                pdata.tokens.retain(|t| {
                    !(t.kind == SymbolKind::Macro
                        && !t.is_definition
                        && removed.contains(t.key.as_str()))
                });
                if pdata.tokens.len() != prev_len {
                    dirty_token_files.insert(path.clone());
                }
            }
        }

        for path in dirty_token_files {
            if let Some(pdata) = index.per_file.get_mut(&path) {
                pdata.finalize_tokens();
            }
        }
        index.indexed_macros = defined_macros;
        index.rebuild_lookups();

        (index, stats)
    }

    /// Incrementally re-parses `file` from its in-memory buffer, refreshes `.tex` macro usages
    /// against active workspace macros, and rebuilds lookup tables once.
    ///
    /// Returns `true` when the set of macro names defined in `file` changed, signaling callers
    /// that other `.tex` files need a Pass 2 usage refresh.
    pub fn reindex_single_file(&mut self, file: &Path, text: &str) -> bool {
        let old_macros: HashSet<String> = self
            .per_file
            .get(file)
            .map(|d| d.macros.iter().map(|m| m.name.clone()).collect())
            .unwrap_or_default();

        let mut data = parse_single_tex_file(file, text);
        let new_macros: HashSet<String> = data.macros.iter().map(|m| m.name.clone()).collect();
        let macros_changed = old_macros != new_macros;

        if is_tex_path(file) {
            let hits = if !macros_changed {
                if !self.macros.is_empty() {
                    collect_macro_calls_in_file(file, text, &mut data, |name| {
                        self.macros.contains_key(name)
                    })
                } else {
                    0
                }
            } else {
                // Compute post-edit macro names up front so `rebuild_lookups()` runs only once.
                let updated_macros: HashSet<&str> = self
                    .per_file
                    .iter()
                    .filter(|(p, _)| p.as_path() != file)
                    .flat_map(|(_, d)| d.macros.iter().map(|m| m.name.as_str()))
                    .chain(new_macros.iter().map(String::as_str))
                    .collect();
                if !updated_macros.is_empty() {
                    collect_macro_calls_in_file(file, text, &mut data, |name| {
                        updated_macros.contains(name)
                    })
                } else {
                    0
                }
            };
            if hits > 0 {
                data.finalize_tokens();
            }
        }
        // Invalidate cached disk status so the next background scan re-reads `file` from disk.
        self.file_statuses.remove(file);
        self.per_file.insert(file.to_path_buf(), data);
        self.rebuild_lookups();

        macros_changed
    }

    /// Rebuilds flattened lookup tables from per-file data in memory (zero disk I/O).
    ///
    /// Orders files once by `(tier, rel, path)` and applies the `has_local` (tier `< 5`) rule
    /// consistently to both `ref_counts` and `refs_by_target` in that single pass.
    pub fn rebuild_lookups(&mut self) {
        self.labels.clear();
        self.macros.clear();
        self.acronyms.clear();
        self.ref_counts.clear();
        self.refs_by_target.clear();

        let canon_wd = canonical_wd_if_needed(
            &self.working_dir,
            self.per_file.keys().map(PathBuf::as_path),
        );
        let mut ordered_files: Vec<(u8, PathBuf, &PathBuf, &FileSymbolData)> = self
            .per_file
            .iter()
            .map(|(p, data)| {
                let rel =
                    relative_workspace_path_with_canon(&self.working_dir, canon_wd.as_deref(), p);
                let tier = tier_from_relative_path(&rel);
                (tier, rel, p, data)
            })
            .collect();
        ordered_files.sort_by(|(ta, ra, pa, _), (tb, rb, pb, _)| {
            ta.cmp(tb).then_with(|| ra.cmp(rb)).then_with(|| pa.cmp(pb))
        });

        // `ordered_files` visits tiers 0..=4 before tier 5, so checking `has_local_ref`
        // keeps `ref_counts` and `refs_by_target` consistent without re-sorting.
        let mut has_local_ref: HashSet<(SymbolKind, String)> = HashSet::new();
        for (tier, _, _, data) in ordered_files {
            for lbl in &data.labels {
                self.labels
                    .entry(lbl.name.clone())
                    .or_insert_with(|| lbl.clone());
            }
            for mac in &data.macros {
                self.macros
                    .entry(mac.name.clone())
                    .or_insert_with(|| mac.clone());
            }
            for acr in &data.acronyms {
                self.acronyms
                    .entry(acr.key.clone())
                    .or_insert_with(|| acr.clone());
            }
            for (key, count) in &data.ref_counts {
                if tier < 5 {
                    has_local_ref.insert(key.clone());
                } else if has_local_ref.contains(key) {
                    continue;
                }
                *self.ref_counts.entry(key.clone()).or_insert(0) += *count;
            }
            for (key, locs) in &data.ref_locations {
                if tier == 5 && has_local_ref.contains(key) {
                    continue;
                }
                self.refs_by_target
                    .entry(key.clone())
                    .or_default()
                    .extend(locs.iter().cloned());
            }
        }
    }

    /// Finds the inline token covering `char_idx` inside `file`, if any, using binary search.
    pub fn token_at_char(&self, file: &Path, char_idx: usize) -> Option<&TokenSpan> {
        let data = self.per_file.get(file)?;
        let upper = data.tokens.partition_point(|t| t.char_start <= char_idx);
        let min_start = char_idx.saturating_sub(data.max_token_span);
        data.tokens[..upper]
            .iter()
            .rev()
            .take_while(|t| t.char_start >= min_start)
            .filter(|t| char_idx >= t.char_start && char_idx <= t.char_end)
            .min_by_key(|t| match t.kind {
                SymbolKind::Macro => 1,
                _ => 0,
            })
    }

    /// Returns total reference occurrences for `(kind, key)`.
    pub fn ref_count(&self, kind: SymbolKind, key: &str) -> usize {
        self.ref_counts
            .get(&(kind, key.to_string()))
            .copied()
            .unwrap_or(0)
    }

    /// Returns sorted reference sites (`file`, `line`, `snippet`) for `(kind, key)`.
    pub fn ref_locations(&self, kind: SymbolKind, key: &str) -> &[RefLocation] {
        self.refs_by_target
            .get(&(kind, key.to_string()))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Detects the symbol or multi-key citation/ref group at `(line, col_char)` for mouse hover.
    ///
    /// - Hovering a specific key inside `\cite{BBBB, AAAA, CCC}` or `\ref{a, b}` returns only that key.
    /// - Hovering the command/brace prefix (e.g. `\cite{` or `\ref{`) returns all keys in that command.
    pub fn hover_target_at_line_col(&self, line: &str, col_char: usize) -> Option<HoverTarget> {
        self.target_at_line_col(line, col_char, false)
    }

    /// Detects the symbol or multi-key citation/ref group at `(line, col_char)` for cursor jumps
    /// (`Ctrl+]` / `Ctrl+Enter`), treating the end boundary of a key (`BBB|`) as inside that key.
    pub fn cursor_target_at_line_col(&self, line: &str, col_char: usize) -> Option<HoverTarget> {
        self.target_at_line_col(line, col_char, true)
    }

    /// Detects the symbol or multi-key citation/ref group at `(line, col_char)` on the live line.
    ///
    /// When `inclusive_end` is `true` (cursor jumps), `key|` at the end boundary still selects `key`.
    pub fn target_at_line_col(
        &self,
        line: &str,
        col_char: usize,
        inclusive_end: bool,
    ) -> Option<HoverTarget> {
        let code_line = strip_tex_comment(line);
        if !code_line.contains('\\') {
            return None;
        }
        let byte_pos = if inclusive_end && col_char == code_line.chars().count() {
            code_line.len()
        } else {
            code_line.char_indices().nth(col_char)?.0
        };
        let bytes = code_line.as_bytes();

        // 1. Check if `byte_pos` is inside an enclosing `{...}` argument of a `\cmd[...]{...}`
        //    (or right at `}` when `inclusive_end`).
        let search_back = if inclusive_end && byte_pos > 0 && bytes.get(byte_pos - 1) == Some(&b'}')
        {
            byte_pos - 1
        } else {
            byte_pos
        };
        if let Some((open_brace, close_brace)) = find_enclosing_braces(bytes, search_back)
            && let Some((cmd_start, cmd_name)) = find_cmd_before_brace(code_line, open_brace)
        {
            if let Some(hit) = resolve_braced_cmd(
                cmd_name,
                code_line,
                open_brace,
                close_brace,
                byte_pos,
                inclusive_end,
            ) {
                return Some(hit);
            }
            // Handle `\newcommand{\sys}` / `\DeclareMathOperator{\sys}` where `byte_pos` is inside `{\sys}`.
            if is_macro_def_cmd(cmd_name) {
                let inner = code_line[open_brace + 1..close_brace].trim();
                if let Some(name) = inner.strip_prefix('\\')
                    && !name.is_empty()
                    && name.bytes().all(|b| b.is_ascii_alphabetic())
                {
                    return Some(HoverTarget {
                        kind: SymbolKind::Macro,
                        is_definition: true,
                        keys: vec![name.to_string()],
                    });
                }
            }
            let _ = cmd_start;
        }

        // 2. Check if `byte_pos` is on a `\cmd` prefix itself (e.g. `\cite`, `\cite[p. 1]{`, `\sys`).
        if let Some((cmd_start, cmd_end, cmd_name)) =
            find_cmd_at_pos(code_line, byte_pos, inclusive_end)
        {
            if let Some((open_brace, close_brace)) = find_braced_arg_after(bytes, cmd_end)
                && let Some(hit) = resolve_braced_cmd(
                    cmd_name,
                    code_line,
                    open_brace,
                    close_brace,
                    byte_pos,
                    inclusive_end,
                )
            {
                return Some(hit);
            }
            if is_macro_def_prefix_before(code_line, cmd_start) {
                return Some(HoverTarget {
                    kind: SymbolKind::Macro,
                    is_definition: true,
                    keys: vec![cmd_name.to_string()],
                });
            }
            if self.macros.contains_key(cmd_name) {
                return Some(HoverTarget {
                    kind: SymbolKind::Macro,
                    is_definition: false,
                    keys: vec![cmd_name.to_string()],
                });
            }
            return None;
        }

        // 3. Check if `byte_pos` is inside `[...]{...}` or on `{` of `\cite[...]{...}`.
        if let Some((cmd_end, cmd_name)) =
            find_cmd_before_bracket_or_open_brace(code_line, byte_pos)
            && let Some((open_brace, close_brace)) = find_braced_arg_after(bytes, cmd_end)
            && byte_pos >= cmd_end
            && byte_pos <= open_brace
        {
            return resolve_braced_cmd(
                cmd_name,
                code_line,
                open_brace,
                close_brace,
                byte_pos,
                inclusive_end,
            );
        }

        None
    }
}

fn find_enclosing_braces(bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
    let mut i = pos.min(bytes.len());
    while i > 0 {
        i -= 1;
        if bytes[i] == b'}' && !is_escaped_byte(bytes, i) {
            return None;
        }
        if bytes[i] == b'{' && !is_escaped_byte(bytes, i) {
            let mut j = i + 1;
            while j < bytes.len() {
                if bytes[j] == b'}' && !is_escaped_byte(bytes, j) {
                    if pos <= j {
                        return Some((i, j));
                    }
                    return None;
                }
                j += 1;
            }
            return None;
        }
    }
    None
}

/// Returns `true` when `bytes[idx]` is preceded by an odd number of `\` characters.
pub fn is_escaped_byte(bytes: &[u8], idx: usize) -> bool {
    let mut backslashes = 0usize;
    let mut k = idx;
    while k > 0 && bytes[k - 1] == b'\\' {
        backslashes += 1;
        k -= 1;
    }
    !backslashes.is_multiple_of(2)
}

fn find_cmd_before_brace(line: &str, open_brace: usize) -> Option<(usize, &str)> {
    let bytes = line.as_bytes();
    let mut i = open_brace;
    // Skip optional `[...]` arguments and whitespace.
    loop {
        while i > 0 && bytes[i - 1].is_ascii_whitespace() {
            i -= 1;
        }
        if i > 0 && bytes[i - 1] == b']' {
            i -= 1;
            while i > 0 && bytes[i - 1] != b'[' {
                i -= 1;
            }
            if i == 0 {
                return None;
            }
            i -= 1;
            continue;
        }
        break;
    }
    // Optional `*` (e.g., `\newcommand*`, `\section*`).
    if i > 0 && bytes[i - 1] == b'*' {
        i -= 1;
    }
    let cmd_end = i;
    while i > 0 && bytes[i - 1].is_ascii_alphabetic() {
        i -= 1;
    }
    if i > 0 && bytes[i - 1] == b'\\' && i < cmd_end {
        Some((i - 1, &line[i..cmd_end]))
    } else {
        None
    }
}

fn find_cmd_at_pos(
    line: &str,
    byte_pos: usize,
    inclusive_end: bool,
) -> Option<(usize, usize, &str)> {
    let bytes = line.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut start = byte_pos.min(bytes.len());
    if start < bytes.len() && bytes[start] == b'\\' {
        let mut end = start + 1;
        while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
            end += 1;
        }
        if end > start + 1 {
            return Some((start, end, &line[start + 1..end]));
        }
        return None;
    }
    while start > 0 && bytes[start - 1].is_ascii_alphabetic() {
        start -= 1;
    }
    if start > 0 && bytes[start - 1] == b'\\' {
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
            end += 1;
        }
        let in_bounds = if inclusive_end {
            byte_pos <= end
        } else {
            byte_pos < end
        };
        if end > start && in_bounds {
            return Some((start - 1, end, &line[start..end]));
        }
    }
    None
}

fn find_braced_arg_after(bytes: &[u8], mut i: usize) -> Option<(usize, usize)> {
    if i < bytes.len() && bytes[i] == b'*' {
        i += 1;
    }
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'[' {
            i += 1;
            while i < bytes.len() && bytes[i] != b']' {
                i += 1;
            }
            if i >= bytes.len() {
                return None;
            }
            i += 1;
            continue;
        }
        break;
    }
    if i < bytes.len() && bytes[i] == b'{' {
        let open = i;
        let mut close = open + 1;
        while close < bytes.len() {
            if bytes[close] == b'}' && !is_escaped_byte(bytes, close) {
                return Some((open, close));
            }
            close += 1;
        }
    }
    None
}

fn find_cmd_before_bracket_or_open_brace(line: &str, byte_pos: usize) -> Option<(usize, &str)> {
    let bytes = line.as_bytes();
    if byte_pos >= bytes.len() {
        return None;
    }
    if bytes[byte_pos] == b'{' {
        return find_cmd_before_brace(line, byte_pos).map(|(_, name)| (byte_pos, name));
    }
    // Check if inside `[...]` before `{...}`.
    let mut i = byte_pos;
    while i > 0 {
        if bytes[i] == b']' && i < byte_pos {
            return None;
        }
        if bytes[i] == b'[' {
            let mut end = i;
            while end > 0 && bytes[end - 1].is_ascii_whitespace() {
                end -= 1;
            }
            let mut s = end;
            while s > 0 && bytes[s - 1].is_ascii_alphabetic() {
                s -= 1;
            }
            if s > 0 && bytes[s - 1] == b'\\' && s < end {
                return Some((end, &line[s..end]));
            }
            return None;
        }
        i -= 1;
    }
    None
}

fn is_macro_def_cmd(cmd: &str) -> bool {
    matches!(
        cmd,
        "newcommand"
            | "renewcommand"
            | "providecommand"
            | "DeclareRobustCommand"
            | "DeclareMathOperator"
            | "def"
    )
}

fn is_macro_def_prefix_before(line: &str, cmd_start: usize) -> bool {
    let before = line[..cmd_start].trim_end();
    let trimmed = before.strip_suffix('{').unwrap_or(before).trim_end();
    let trimmed = trimmed.strip_suffix('*').unwrap_or(trimmed);
    is_macro_def_cmd(trimmed.rsplit('\\').next().unwrap_or(""))
}

fn resolve_braced_cmd(
    cmd: &str,
    code_line: &str,
    open_brace: usize,
    close_brace: usize,
    byte_pos: usize,
    inclusive_end: bool,
) -> Option<HoverTarget> {
    let inner = &code_line[open_brace + 1..close_brace];
    let is_cite = cmd.starts_with("cite")
        || cmd.starts_with("Cite")
        || matches!(cmd, "footcite" | "textcite" | "parencite" | "nocite");
    let is_ref = matches!(
        cmd,
        "ref" | "eqref" | "cref" | "Cref" | "autoref" | "nameref"
    );

    if is_cite || is_ref {
        let kind = if is_cite {
            SymbolKind::Citation
        } else {
            SymbolKind::Label
        };
        let spans = split_comma_spans(inner, open_brace + 1);
        if spans.is_empty() {
            return None;
        }
        for &(s, e, key) in &spans {
            let hit = if inclusive_end {
                byte_pos >= s && byte_pos <= e
            } else {
                byte_pos >= s && byte_pos < e
            };
            if hit {
                return Some(HoverTarget {
                    kind,
                    is_definition: false,
                    keys: vec![key.to_string()],
                });
            }
        }
        return Some(HoverTarget {
            kind,
            is_definition: false,
            keys: spans.into_iter().map(|(_, _, k)| k.to_string()).collect(),
        });
    }

    let key = inner.trim();
    if key.is_empty() {
        return None;
    }
    let (kind, is_definition) = match cmd {
        "label" => (SymbolKind::Label, true),
        "gls" | "glspl" | "Gls" | "ac" | "acp" | "Ac" | "acs" | "acl" => {
            (SymbolKind::Acronym, false)
        }
        "includegraphics" => (SymbolKind::Image, false),
        "input" | "include" => (SymbolKind::InputFile, false),
        _ => return None,
    };
    Some(HoverTarget {
        kind,
        is_definition,
        keys: vec![key.to_string()],
    })
}

/// Parses one `.tex`/`.sty`/`.cls` file using compiled static regexes.
pub fn parse_single_tex_file(file: &Path, text: &str) -> FileSymbolData {
    let re = patterns();
    let is_tex = is_tex_path(file);

    let mut data = FileSymbolData::default();
    let mut line_char_offset = 0usize;
    let mut active_caption: Option<String> = None;

    for (line_idx, raw_line_full) in text.split_inclusive('\n').enumerate() {
        let raw_line = raw_line_full.trim_end_matches(['\r', '\n']);
        let line_1based = (line_idx + 1) as u32;
        let line_chars = raw_line_full.chars().count();
        let code_line = strip_tex_comment(raw_line);

        if !code_line.trim().is_empty() {
            if is_tex {
                for cap in re.env.captures_iter(code_line) {
                    if &cap[1] == "end" {
                        active_caption = None;
                    }
                }

                if let Some(cap) = re.caption.captures(code_line) {
                    active_caption = Some(cap[1].trim().to_string());
                }
            }

            for cap in re.acro_def.captures_iter(code_line) {
                let m = cap.get(1).unwrap();
                let key = m.as_str().trim().to_string();
                let short = cap
                    .get(2)
                    .map(|s| s.as_str().trim().to_string())
                    .unwrap_or_else(|| key.clone());
                let long = cap[3].trim().to_string();
                data.acronyms.push(AcronymDef {
                    key,
                    short,
                    long,
                    file: file.to_path_buf(),
                    line: line_1based,
                });
            }

            if !is_tex {
                line_char_offset += line_chars;
                continue;
            }

            for cap in re.acro_use.captures_iter(code_line) {
                let m = cap.get(1).unwrap();
                let key = m.as_str().trim();
                if !key.is_empty() {
                    record_token(
                        file,
                        &mut data,
                        code_line,
                        line_1based,
                        line_char_offset,
                        m.start(),
                        m.end(),
                        SymbolKind::Acronym,
                        key,
                    );
                }
            }

            for cap in re.label.captures_iter(code_line) {
                let m = cap.get(1).unwrap();
                let name = m.as_str().trim();
                if name.is_empty() {
                    continue;
                }
                let c_start = line_char_offset + code_line[..m.start()].chars().count();
                let c_end = line_char_offset + code_line[..m.end()].chars().count();
                data.labels.push(LabelDef {
                    name: name.to_string(),
                    file: file.to_path_buf(),
                    line: line_1based,
                    char_start: c_start,
                    caption: active_caption.clone(),
                });
                data.tokens.push(TokenSpan {
                    kind: SymbolKind::Label,
                    is_definition: true,
                    key: name.to_string(),
                    line: line_1based,
                    char_start: c_start,
                    char_end: c_end,
                });
            }

            for cap in re.ref_cmd.captures_iter(code_line) {
                let m = cap.get(1).unwrap();
                for (s, e, key) in split_comma_spans(m.as_str(), m.start()) {
                    record_token(
                        file,
                        &mut data,
                        code_line,
                        line_1based,
                        line_char_offset,
                        s,
                        e,
                        SymbolKind::Label,
                        key,
                    );
                }
            }

            for cap in re.cite.captures_iter(code_line) {
                let m = cap.get(1).unwrap();
                for (s, e, key) in split_comma_spans(m.as_str(), m.start()) {
                    record_token(
                        file,
                        &mut data,
                        code_line,
                        line_1based,
                        line_char_offset,
                        s,
                        e,
                        SymbolKind::Citation,
                        key,
                    );
                }
            }

            for cap in re.img.captures_iter(code_line) {
                let m = cap.get(1).unwrap();
                let key = m.as_str().trim();
                if !key.is_empty() {
                    record_token(
                        file,
                        &mut data,
                        code_line,
                        line_1based,
                        line_char_offset,
                        m.start(),
                        m.end(),
                        SymbolKind::Image,
                        key,
                    );
                }
            }

            for cap in re.input.captures_iter(code_line) {
                let m = cap.get(1).unwrap();
                let key = m.as_str().trim();
                if !key.is_empty() {
                    record_token(
                        file,
                        &mut data,
                        code_line,
                        line_1based,
                        line_char_offset,
                        m.start(),
                        m.end(),
                        SymbolKind::InputFile,
                        key,
                    );
                }
            }
        }

        line_char_offset += line_chars;
    }

    // Reuse the balanced-brace parser from `auto_scan` so `\def` and multi-line macros
    // participate in hover cards, Go-to-Definition, and Pass 2 usage counting identically.
    for pm in super::auto_scan::parse_macros_with_spans(text) {
        data.macro_def_char_spans
            .push((pm.def_char_start, pm.def_char_end));
        data.macros.push(MacroDef {
            name: pm.name.clone(),
            body: pm.body,
            file: file.to_path_buf(),
            line: pm.line,
            char_start: pm.name_char_start,
        });
        data.tokens.push(TokenSpan {
            kind: SymbolKind::Macro,
            is_definition: true,
            key: pm.name,
            line: pm.line,
            char_start: pm.name_char_start,
            char_end: pm.name_char_end,
        });
    }

    data.finalize_tokens();
    data
}

#[allow(clippy::too_many_arguments)]
fn record_token(
    file: &Path,
    data: &mut FileSymbolData,
    code_line: &str,
    line_1based: u32,
    line_char_offset: usize,
    rel_start: usize,
    rel_end: usize,
    kind: SymbolKind,
    key: &str,
) {
    let c_start = line_char_offset + code_line[..rel_start].chars().count();
    let c_end = line_char_offset + code_line[..rel_end].chars().count();
    *data.ref_counts.entry((kind, key.to_string())).or_insert(0) += 1;
    if kind == SymbolKind::Label {
        data.ref_locations
            .entry((kind, key.to_string()))
            .or_default()
            .push(RefLocation {
                file: file.to_path_buf(),
                line: line_1based,
                char_start: c_start,
                snippet: trim_snippet(code_line),
            });
    }
    data.tokens.push(TokenSpan {
        kind,
        is_definition: false,
        key: key.to_string(),
        line: line_1based,
        char_start: c_start,
        char_end: c_end,
    });
}

fn trim_snippet(s: &str) -> String {
    crate::text_diff::truncate_chars(s.trim(), 71)
}

/// Resolves relative image or `.tex` paths from `\includegraphics` or `\input` cleanly.
pub fn resolve_asset_path(
    working_dir: &Path,
    source_file: &Path,
    raw: &str,
    candidate_exts: &[&str],
) -> Option<PathBuf> {
    let clean = raw.trim();
    if clean.is_empty() {
        return None;
    }

    let mut bases = vec![working_dir.to_path_buf()];
    if let Some(parent) = source_file.parent()
        && parent != working_dir
    {
        bases.push(parent.to_path_buf());
    }

    for base in bases {
        let direct = base.join(clean);
        if direct.is_file() {
            return Some(direct);
        }
        for ext in candidate_exts {
            let with_ext = base.join(format!("{}.{}", clean, ext));
            if with_ext.is_file() {
                return Some(with_ext);
            }
        }
    }
    None
}

pub(crate) fn strip_tex_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'%' && !is_escaped_byte(bytes, i) {
            return &line[..i];
        }
    }
    line
}

fn split_comma_spans(slice: &str, base_offset: usize) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for part in slice.split(',') {
        let trimmed = part.trim();
        if !trimmed.is_empty() {
            let leading = part.find(trimmed).unwrap_or(0);
            let start = base_offset + cursor + leading;
            let end = start + trimmed.len();
            out.push((start, end, trimmed));
        }
        cursor += part.len() + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_reindex_updates_labels_macros_acronyms_and_word_counts() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let main_tex = tmp.path().join("main.tex");
        let content = r#"
\newcommand{\sys}{\textsc{LocalLeaf}}
\newacronym{mr}{MR}{MapReduce}
\section{Introduction}
We evaluate \sys{} using \gls{mr} for fast storage~\cite{smith24}.
\begin{figure}
\caption{System Overview}
\label{fig:overview}
\end{figure}
As shown in \ref{fig:overview}, latency improves.
"#;
        fs::write(&main_tex, content).unwrap();

        let mut idx = LatexWorkspaceIndex::scan_workspace(tmp.path());
        assert_eq!(idx.macros["sys"].body, "\\textsc{LocalLeaf}");
        assert_eq!(idx.acronyms["mr"].long, "MapReduce");
        assert_eq!(
            idx.labels["fig:overview"].caption.as_deref(),
            Some("System Overview")
        );
        assert_eq!(idx.ref_count(SymbolKind::Label, "fig:overview"), 1);
        assert_eq!(
            idx.ref_locations(SymbolKind::Label, "fig:overview").len(),
            1
        );

        // Edit active buffer in memory without touching disk.
        let edited = format!("{}\nExtra ref \\ref{{fig:overview}}.\n", content);
        idx.reindex_single_file(&main_tex, &edited);
        assert_eq!(idx.ref_count(SymbolKind::Label, "fig:overview"), 2);
        let locs = idx.ref_locations(SymbolKind::Label, "fig:overview");
        assert_eq!(locs.len(), 2);
        assert_eq!(locs[0].line, 10);
        assert_eq!(locs[1].line, 12);
    }

    #[test]
    fn hover_target_distinguishes_specific_key_vs_command_prefix() {
        let mut idx = LatexWorkspaceIndex::default();
        idx.macros.insert(
            "sys".to_string(),
            MacroDef {
                name: "sys".to_string(),
                body: "\\textsc{LocalLeaf}".to_string(),
                file: PathBuf::from("main.tex"),
                line: 1,
                char_start: 0,
            },
        );

        let line = r"See \cite{BBBB, AAAA, CCC} and \cref{fig:a, fig:b} in \sys.";

        // Hovering "AAAA" -> only "AAAA"
        let aaaa_col = line.find("AAAA").unwrap() + 1;
        assert_eq!(
            idx.hover_target_at_line_col(line, aaaa_col),
            Some(HoverTarget {
                kind: SymbolKind::Citation,
                is_definition: false,
                keys: vec!["AAAA".to_string()],
            })
        );

        // Hovering "\cite{" -> all keys in that \cite
        let cite_col = line.find(r"\cite{").unwrap() + 2;
        assert_eq!(
            idx.hover_target_at_line_col(line, cite_col),
            Some(HoverTarget {
                kind: SymbolKind::Citation,
                is_definition: false,
                keys: vec!["BBBB".to_string(), "AAAA".to_string(), "CCC".to_string()],
            })
        );

        // Hovering "fig:b" -> only "fig:b"; hovering "\cref{" -> both labels
        let fig_b_col = line.find("fig:b").unwrap();
        assert_eq!(
            idx.hover_target_at_line_col(line, fig_b_col),
            Some(HoverTarget {
                kind: SymbolKind::Label,
                is_definition: false,
                keys: vec!["fig:b".to_string()],
            })
        );
        let cref_col = line.find(r"\cref{").unwrap();
        assert_eq!(
            idx.hover_target_at_line_col(line, cref_col),
            Some(HoverTarget {
                kind: SymbolKind::Label,
                is_definition: false,
                keys: vec!["fig:a".to_string(), "fig:b".to_string()],
            })
        );

        // Hovering "\sys" -> macro; hovering plain prose "See" -> None
        let sys_col = line.find(r"\sys").unwrap() + 1;
        assert_eq!(
            idx.hover_target_at_line_col(line, sys_col),
            Some(HoverTarget {
                kind: SymbolKind::Macro,
                is_definition: false,
                keys: vec!["sys".to_string()],
            })
        );
        assert_eq!(idx.hover_target_at_line_col(line, 1), None);

        // Cursor right at the end of "AAAA|" (before comma) or "CCC|" (before '}') still selects that key.
        let aaaa_end = line.find("AAAA").unwrap() + "AAAA".len();
        assert_eq!(
            idx.cursor_target_at_line_col(line, aaaa_end),
            Some(HoverTarget {
                kind: SymbolKind::Citation,
                is_definition: false,
                keys: vec!["AAAA".to_string()],
            })
        );
        let ccc_end = line.find("CCC").unwrap() + "CCC".len();
        assert_eq!(
            idx.cursor_target_at_line_col(line, ccc_end),
            Some(HoverTarget {
                kind: SymbolKind::Citation,
                is_definition: false,
                keys: vec!["CCC".to_string()],
            })
        );

        // Regression: real multi-label keys with `:` and `-`, single-line and CRLF-flattened.
        let multi_line = r"\cite{jimenez24:swe-bench, merrill26:terminal-bench, zhou24:web-arena}";
        for key in [
            "jimenez24:swe-bench",
            "merrill26:terminal-bench",
            "zhou24:web-arena",
        ] {
            let start = multi_line.find(key).unwrap();
            assert_eq!(
                idx.hover_target_at_line_col(multi_line, start + 2),
                Some(HoverTarget {
                    kind: SymbolKind::Citation,
                    is_definition: false,
                    keys: vec![key.to_string()],
                })
            );
            assert_eq!(
                idx.cursor_target_at_line_col(multi_line, start + key.len()),
                Some(HoverTarget {
                    kind: SymbolKind::Citation,
                    is_definition: false,
                    keys: vec![key.to_string()],
                })
            );
        }

        let crlf_flat =
            "\\cite{jimenez24:swe-bench,\r\n merrill26:terminal-bench,\r\n zhou24:web-arena}"
                .replace(['\r', '\n'], " ");
        let m_pos = crlf_flat.find("merrill26:terminal-bench").unwrap() + 4;
        assert_eq!(
            idx.hover_target_at_line_col(&crlf_flat, m_pos),
            Some(HoverTarget {
                kind: SymbolKind::Citation,
                is_definition: false,
                keys: vec!["merrill26:terminal-bench".to_string()],
            })
        );
    }

    #[test]
    fn ref_locations_follow_src_root_global_hierarchy() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src_dir = tmp.path().join("src");
        let old_dir = tmp.path().join("archive");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&old_dir).unwrap();

        let old_tex = old_dir.join("old.tex");
        let root_tex = tmp.path().join("main.tex");
        let src_tex = src_dir.join("intro.tex");

        fs::write(&old_tex, "\\label{sec:one}\nSee \\ref{sec:one}.\n").unwrap();
        fs::write(&root_tex, "See \\ref{sec:one}.\n").unwrap();
        fs::write(&src_tex, "\\label{sec:one}\nSee \\ref{sec:one}.\n").unwrap();

        let idx = LatexWorkspaceIndex::scan_workspace(tmp.path());
        assert_eq!(idx.labels["sec:one"].file, src_tex);

        let refs = idx.ref_locations(SymbolKind::Label, "sec:one");
        assert_eq!(refs.len(), 2);
        assert_eq!(idx.ref_count(SymbolKind::Label, "sec:one"), 2);
        assert_eq!(refs[0].file, src_tex);
        assert_eq!(refs[1].file, root_tex);
    }

    #[test]
    fn def_and_multiline_macros_share_usage_counting_and_hover() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src_dir = tmp.path().join("src");
        fs::create_dir_all(&src_dir).unwrap();
        let macros = src_dir.join("macros.tex");
        let body = src_dir.join("body.tex");

        let def_src = "\
\\def\\geminitfflash{{Gemini 2.5 Flash}\\xspace}
\\newcommand{\\takeaway}[2]{
    % comment with { stray brace
    \\textbf{Finding:} #1 \\textbf{Imp:} #2
}
";
        fs::write(&macros, def_src).unwrap();
        fs::write(
            &body,
            "Tested \\geminitfflash and \\geminitfflash.\n\\takeaway{A}{B}\n",
        )
        .unwrap();

        let idx = LatexWorkspaceIndex::scan_workspace(tmp.path());
        assert!(idx.macros.contains_key("geminitfflash"));
        assert!(idx.macros.contains_key("takeaway"));
        assert_eq!(idx.ref_count(SymbolKind::Macro, "geminitfflash"), 2);
        assert_eq!(idx.ref_count(SymbolKind::Macro, "takeaway"), 1);

        let def_line = def_src.lines().next().unwrap();
        let col = def_line.find("geminitfflash").unwrap() + 2;
        assert_eq!(
            idx.hover_target_at_line_col(def_line, col),
            Some(HoverTarget {
                kind: SymbolKind::Macro,
                is_definition: true,
                keys: vec!["geminitfflash".to_string()],
            })
        );
    }

    #[test]
    fn seeded_scan_skips_pass2_runs_only_new_and_prunes_removed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src_dir = tmp.path().join("src");
        fs::create_dir_all(&src_dir).unwrap();
        let defs = src_dir.join("defs.tex");
        let body = src_dir.join("body.tex");

        fs::write(
            &defs,
            "\\newcommand{\\alphaMac}{A}\n\\newcommand{\\betaMac}{B}\n",
        )
        .unwrap();
        let body_text = concat!(
            "café \\alphaMac and \\betaMac and \\ghostMac.\n",
            "Line break \\\\alphaMac ignored, triple \\\\\\alphaMac counted.\n",
            "% Commented \\alphaMac ignored.\n",
        );
        fs::write(&body, body_text).unwrap();

        let unseeded = LatexWorkspaceIndex::scan_workspace(tmp.path());
        assert_eq!(unseeded.ref_count(SymbolKind::Macro, "alphaMac"), 2);
        assert_eq!(unseeded.ref_count(SymbolKind::Macro, "betaMac"), 1);
        assert_eq!(unseeded.ref_count(SymbolKind::Macro, "ghostMac"), 0);

        // Verify exact UTF-8 char offset after multi-byte `é`.
        let alpha_char = body_text.chars().position(|c| c == '\\').unwrap();
        let tok = unseeded
            .token_at_char(&body, alpha_char)
            .expect("alphaMac token after unicode");
        assert_eq!(tok.kind, SymbolKind::Macro);
        assert_eq!(tok.key, "alphaMac");
        assert_eq!(tok.char_start, alpha_char);
        assert_eq!(tok.char_end, alpha_char + "\\alphaMac".len());

        // Case 1: exact seed skips Pass 2 entirely.
        let exact_seed: HashSet<String> = ["alphaMac", "betaMac"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let (seeded_exact, stats_exact) =
            LatexWorkspaceIndex::scan_workspace_with_seed(tmp.path(), &exact_seed);
        assert!(stats_exact.pass2_skipped);
        assert_eq!(stats_exact.new_macro_count, 0);
        assert_eq!(stats_exact.removed_macro_count, 0);
        assert_eq!(seeded_exact.ref_count(SymbolKind::Macro, "alphaMac"), 2);
        assert_eq!(seeded_exact.ref_count(SymbolKind::Macro, "betaMac"), 1);

        // Case 2: partial seed runs Pass 2 only for `betaMac` without double-counting `alphaMac`.
        let partial_seed: HashSet<String> = ["alphaMac"].into_iter().map(str::to_owned).collect();
        let (seeded_partial, stats_partial) =
            LatexWorkspaceIndex::scan_workspace_with_seed(tmp.path(), &partial_seed);
        assert!(!stats_partial.pass2_skipped);
        assert_eq!(stats_partial.new_macro_count, 1);
        assert_eq!(stats_partial.removed_macro_count, 0);
        assert_eq!(seeded_partial.ref_count(SymbolKind::Macro, "alphaMac"), 2);
        assert_eq!(seeded_partial.ref_count(SymbolKind::Macro, "betaMac"), 1);

        // Case 3: stale seeded macro `ghostMac` is pruned cleanly.
        let stale_seed: HashSet<String> = ["alphaMac", "betaMac", "ghostMac"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let (seeded_stale, stats_stale) =
            LatexWorkspaceIndex::scan_workspace_with_seed(tmp.path(), &stale_seed);
        assert!(stats_stale.pass2_skipped);
        assert_eq!(stats_stale.removed_macro_count, 1);
        assert_eq!(seeded_stale.ref_count(SymbolKind::Macro, "ghostMac"), 0);
        assert!(
            seeded_stale
                .ref_locations(SymbolKind::Macro, "ghostMac")
                .is_empty()
        );
        assert!(
            !seeded_stale.per_file[&body]
                .tokens
                .iter()
                .any(|t| t.kind == SymbolKind::Macro && t.key == "ghostMac")
        );
    }

    #[test]
    fn reindex_single_file_tracks_macro_usages_and_def_changes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let main_tex = tmp.path().join("main.tex");
        let base = "\\newcommand{\\sys}{Leaf}\nRun \\sys.\n";
        fs::write(&main_tex, base).unwrap();

        let mut idx = LatexWorkspaceIndex::scan_workspace(tmp.path());
        assert_eq!(idx.ref_count(SymbolKind::Macro, "sys"), 1);

        let more_usage = format!("{base}Again \\sys.\n");
        assert!(!idx.reindex_single_file(&main_tex, &more_usage));
        assert_eq!(idx.ref_count(SymbolKind::Macro, "sys"), 2);

        let added_def = format!("{more_usage}\\def\\extra{{X}}\nCall \\extra.\n");
        assert!(idx.reindex_single_file(&main_tex, &added_def));
        assert_eq!(idx.ref_count(SymbolKind::Macro, "extra"), 1);

        assert!(idx.reindex_single_file(&main_tex, base));
        assert!(!idx.macros.contains_key("extra"));
        assert_eq!(idx.ref_count(SymbolKind::Macro, "sys"), 1);
    }

    #[test]
    fn incremental_scan_reuses_untouched_status_and_handles_new_and_removed_macros() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let defs = tmp.path().join("defs.tex");
        let body = tmp.path().join("body.tex");
        fs::write(&defs, "\\newcommand{\\foo}{Foo}\n").unwrap();
        fs::write(&body, "Use \\foo here.\n").unwrap();

        let (first, _) =
            LatexWorkspaceIndex::scan_workspace_incremental(tmp.path(), &HashSet::new(), None);
        assert_eq!(first.ref_count(SymbolKind::Macro, "foo"), 1);
        assert_eq!(first.file_statuses.len(), 2);

        // Add a brand-new macro only in `defs.tex` while `body.tex` remains untouched on disk
        // (even though `body.tex` already contains `\bar` — Pass 2 must still pick it up).
        let body_text = "Use \\foo and \\bar here.\n";
        fs::write(&body, body_text).unwrap();
        let (mid, _) =
            LatexWorkspaceIndex::scan_workspace_incremental(tmp.path(), &HashSet::new(), None);
        let snap = mid.scan_snapshot();
        fs::write(&defs, "\\newcommand{\\bar}{Bar}\n").unwrap();
        let (after, stats) = LatexWorkspaceIndex::scan_workspace_incremental(
            tmp.path(),
            &HashSet::new(),
            Some(&snap),
        );
        assert!(!stats.pass2_skipped);
        assert_eq!(after.ref_count(SymbolKind::Macro, "foo"), 0);
        assert_eq!(after.ref_count(SymbolKind::Macro, "bar"), 1);
    }
}
