//! Lightweight, `OnceLock`-cached LaTeX symbol indexer supporting incremental per-file
//! updates while typing and background full-workspace hydration.
//!
//! Feeds autocomplete details, Go-to-Definition (`Ctrl+Enter`), and definition hover cards.

use crate::fileops::collect_workspace_files;
use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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
    pub ref_counts: HashMap<(SymbolKind, String), usize>,
    pub ref_locations: HashMap<(SymbolKind, String), Vec<RefLocation>>,
}

impl FileSymbolData {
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
    macro_def: Regex,
    math_op: Regex,
    env: Regex,
    caption: Regex,
    macro_call: Regex,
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
        macro_def: Regex::new(
            r"\\(?:newcommand|renewcommand|providecommand|DeclareRobustCommand)\*?\{?\\([a-zA-Z]+)\}?(?:\[\d+\])?\{(.+)\}",
        )
        .unwrap(),
        math_op: Regex::new(r"\\DeclareMathOperator\*?\{?\\([a-zA-Z]+)\}?\{([^}]+)\}").unwrap(),
        env: Regex::new(r"\\(begin|end)\{(?:figure\*?|table\*?|equation\*?|align\*?|gather\*?)\}")
            .unwrap(),
        caption: Regex::new(r"\\caption(?:\[[^\]]*\])?\{([^}]+)\}").unwrap(),
        macro_call: Regex::new(r"\\([a-zA-Z]+)\b").unwrap(),
    })
}

/// Aggregated LaTeX workspace symbol index.
#[derive(Default, Clone, Debug)]
pub struct LatexWorkspaceIndex {
    pub per_file: HashMap<PathBuf, FileSymbolData>,
    pub labels: HashMap<String, LabelDef>,
    pub macros: HashMap<String, MacroDef>,
    pub acronyms: HashMap<String, AcronymDef>,
    pub ref_counts: HashMap<(SymbolKind, String), usize>,
    pub refs_by_target: HashMap<(SymbolKind, String), Vec<RefLocation>>,
}

/// Parses `.tex` files fully; for `.sty`/`.cls` only extracts custom macro/acronym definitions.
impl LatexWorkspaceIndex {
    /// Scans all workspace `.tex`, `.sty`, and `.cls` files (safe to run on a background thread).
    pub fn scan_workspace(working_dir: &Path) -> Self {
        let mut index = Self::default();
        let mut tex_contents: Vec<(PathBuf, String)> = Vec::new();

        for path in collect_workspace_files(working_dir, Some(&["tex", "sty", "cls"]), &[]) {
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let is_tex = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("tex"));

            let data = parse_single_tex_file(&path, &content);
            index.per_file.insert(path.clone(), data);
            if is_tex {
                tex_contents.push((path, content));
            }
        }
        index.rebuild_lookups();

        // Index usage locations ONLY for custom defined workspace macros across `.tex` files.
        if !index.macros.is_empty() {
            let re = patterns();
            for (path, content) in tex_contents {
                let mut line_char_offset = 0usize;
                for (line_idx, raw_line) in content.lines().enumerate() {
                    let line_1based = (line_idx + 1) as u32;
                    let line_chars = raw_line.chars().count();
                    let code_line = strip_tex_comment(raw_line);
                    if !code_line.trim().is_empty()
                        && !re.macro_def.is_match(code_line)
                        && !re.math_op.is_match(code_line)
                    {
                        let mut snippet: Option<String> = None;
                        for cap in re.macro_call.captures_iter(code_line) {
                            let full = cap.get(0).unwrap();
                            let name = &cap[1];
                            if index.macros.contains_key(name) {
                                let c_start =
                                    line_char_offset + code_line[..full.start()].chars().count();
                                let c_end =
                                    line_char_offset + code_line[..full.end()].chars().count();
                                *index
                                    .ref_counts
                                    .entry((SymbolKind::Macro, name.to_string()))
                                    .or_insert(0) += 1;
                                index
                                    .refs_by_target
                                    .entry((SymbolKind::Macro, name.to_string()))
                                    .or_default()
                                    .push(RefLocation {
                                        file: path.clone(),
                                        line: line_1based,
                                        char_start: c_start,
                                        snippet: snippet
                                            .get_or_insert_with(|| trim_snippet(code_line))
                                            .clone(),
                                    });
                                if let Some(pdata) = index.per_file.get_mut(&path) {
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
                    }
                    line_char_offset += line_chars + 1;
                }
            }
            for locs in index.refs_by_target.values_mut() {
                locs.sort_by(|a, b| a.file.cmp(&b.file).then_with(|| a.line.cmp(&b.line)));
            }
            for pdata in index.per_file.values_mut() {
                pdata.finalize_tokens();
            }
        }

        index
    }

    /// Incrementally re-parses `file` from its in-memory buffer and updates lookup tables.
    pub fn reindex_single_file(&mut self, file: &Path, text: &str) {
        let data = parse_single_tex_file(file, text);
        self.per_file.insert(file.to_path_buf(), data);
        self.rebuild_lookups();
    }

    /// Rebuilds flattened lookup tables from per-file data in memory (zero disk I/O).
    pub fn rebuild_lookups(&mut self) {
        self.labels.clear();
        self.macros.clear();
        self.acronyms.clear();
        self.ref_counts.clear();
        self.refs_by_target.clear();

        for data in self.per_file.values() {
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
                *self.ref_counts.entry(key.clone()).or_insert(0) += *count;
            }
            for (key, locs) in &data.ref_locations {
                self.refs_by_target
                    .entry(key.clone())
                    .or_default()
                    .extend(locs.iter().cloned());
            }
        }
        for locs in self.refs_by_target.values_mut() {
            locs.sort_by(|a, b| a.file.cmp(&b.file).then_with(|| a.line.cmp(&b.line)));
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

    /// Detects the symbol or multi-key citation/ref group at `(line, col_char)` on the live line.
    ///
    /// - Hovering a specific key inside `\cite{BBBB, AAAA, CCC}` or `\ref{a, b}` returns only that key.
    /// - Hovering the command/brace prefix (e.g. `\cite{` or `\ref{`) returns all keys in that command.
    pub fn hover_target_at_line_col(&self, line: &str, col_char: usize) -> Option<HoverTarget> {
        let code_line = strip_tex_comment(line);
        let (byte_pos, _) = code_line.char_indices().nth(col_char)?;
        let re = patterns();

        if let Some(hit) = match_comma_cmd(&re.cite, code_line, byte_pos, SymbolKind::Citation) {
            return Some(hit);
        }
        if let Some(hit) = match_comma_cmd(&re.ref_cmd, code_line, byte_pos, SymbolKind::Label) {
            return Some(hit);
        }
        if let Some(hit) = match_single_cmd(&re.label, code_line, byte_pos, SymbolKind::Label, true) {
            return Some(hit);
        }
        if let Some(hit) =
            match_single_cmd(&re.acro_use, code_line, byte_pos, SymbolKind::Acronym, false)
        {
            return Some(hit);
        }
        if let Some(hit) = match_single_cmd(&re.img, code_line, byte_pos, SymbolKind::Image, false) {
            return Some(hit);
        }
        if let Some(hit) =
            match_single_cmd(&re.input, code_line, byte_pos, SymbolKind::InputFile, false)
        {
            return Some(hit);
        }

        for pat in [&re.macro_def, &re.math_op] {
            for cap in pat.captures_iter(code_line) {
                let Some(name_m) = cap.get(1) else { continue };
                let start = name_m.start().saturating_sub(1);
                if byte_pos >= start && byte_pos < name_m.end() {
                    return Some(HoverTarget {
                        kind: SymbolKind::Macro,
                        is_definition: true,
                        keys: vec![name_m.as_str().to_string()],
                    });
                }
            }
        }

        for cap in re.macro_call.captures_iter(code_line) {
            let Some(full) = cap.get(0) else { continue };
            let Some(name_m) = cap.get(1) else { continue };
            if byte_pos >= full.start()
                && byte_pos < full.end()
                && self.macros.contains_key(name_m.as_str())
            {
                return Some(HoverTarget {
                    kind: SymbolKind::Macro,
                    is_definition: false,
                    keys: vec![name_m.as_str().to_string()],
                });
            }
        }

        None
    }
}

fn match_comma_cmd(
    re: &Regex,
    code_line: &str,
    byte_pos: usize,
    kind: SymbolKind,
) -> Option<HoverTarget> {
    for cap in re.captures_iter(code_line) {
        let full = cap.get(0)?;
        if byte_pos < full.start() || byte_pos >= full.end() {
            continue;
        }
        let inner = cap.get(1)?;
        let spans = split_comma_spans(inner.as_str(), inner.start());
        if spans.is_empty() {
            return None;
        }
        for &(s, e, key) in &spans {
            if byte_pos >= s && byte_pos < e {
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
    None
}

fn match_single_cmd(
    re: &Regex,
    code_line: &str,
    byte_pos: usize,
    kind: SymbolKind,
    is_definition: bool,
) -> Option<HoverTarget> {
    for cap in re.captures_iter(code_line) {
        let full = cap.get(0)?;
        if byte_pos < full.start() || byte_pos >= full.end() {
            continue;
        }
        let key = cap.get(1)?.as_str().trim();
        if !key.is_empty() {
            return Some(HoverTarget {
                kind,
                is_definition,
                keys: vec![key.to_string()],
            });
        }
    }
    None
}

/// Parses one `.tex`/`.sty`/`.cls` file using compiled static regexes.
pub fn parse_single_tex_file(file: &Path, text: &str) -> FileSymbolData {
    let re = patterns();
    let is_tex = file
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tex"));

    let mut data = FileSymbolData::default();
    let mut line_char_offset = 0usize;
    let mut active_caption: Option<String> = None;

    for (line_idx, raw_line) in text.lines().enumerate() {
        let line_1based = (line_idx + 1) as u32;
        let line_chars = raw_line.chars().count();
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

            if let Some(cap) = re.macro_def.captures(code_line) {
                let m = cap.get(1).unwrap();
                let name = m.as_str().to_string();
                let c_start = line_char_offset + code_line[..m.start()].chars().count();
                let c_end = line_char_offset + code_line[..m.end()].chars().count();
                data.macros.push(MacroDef {
                    name: name.clone(),
                    body: cap[2].trim().to_string(),
                    file: file.to_path_buf(),
                    line: line_1based,
                    char_start: c_start,
                });
                data.tokens.push(TokenSpan {
                    kind: SymbolKind::Macro,
                    is_definition: true,
                    key: name,
                    line: line_1based,
                    char_start: c_start,
                    char_end: c_end,
                });
            } else if let Some(cap) = re.math_op.captures(code_line) {
                let m = cap.get(1).unwrap();
                let name = m.as_str().to_string();
                let c_start = line_char_offset + code_line[..m.start()].chars().count();
                data.macros.push(MacroDef {
                    name,
                    body: cap[2].trim().to_string(),
                    file: file.to_path_buf(),
                    line: line_1based,
                    char_start: c_start,
                });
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
                line_char_offset += line_chars + 1;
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

        line_char_offset += line_chars + 1;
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
    let trimmed = s.trim();
    if trimmed.chars().count() <= 72 {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(71).collect();
        out.push('…');
        out
    }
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

fn strip_tex_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'%' {
            let mut backslashes = 0usize;
            let mut k = i;
            while k > 0 && bytes[k - 1] == b'\\' {
                backslashes += 1;
                k -= 1;
            }
            if backslashes.is_multiple_of(2) {
                return &line[..i];
            }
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
    }
}
