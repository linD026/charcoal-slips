//! PDF-to-editor text sync search sharing workspace traversal with [`crate::search`].
//!
//! When `.synctex.gz` is unavailable, locates clicked PDF phrases inside the active
//! editor buffer and workspace `.tex` files while expanding zero-argument LaTeX macros
//! (such as `\newcommand{\sys}{...}`) and skipping macro definition lines so jumps
//! land at the macro **usage** site rather than its preamble/macro definition.

use crate::autocomplete::latex_index::resolve_asset_path;
use crate::fileops::{collect_workspace_files, workspace_tier};
use crate::pdf::synctex::{FloatHint, FloatKind, InverseJumpResult, WordContext};
use crate::utils::is_escaped_byte;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_MACRO_EXPANSION_DEPTH: usize = 6;

const NEWCOMMAND_FAMILY: &[&str] = &[
    "newcommand",
    "renewcommand",
    "providecommand",
    "DeclareRobustCommand",
    "DeclareTextFontCommand",
];

const DEF_FAMILY: &[&str] = &["def", "gdef", "edef", "xdef"];

/// Mapping from LaTeX zero-argument command name (without leading `\`) to raw definition body.
pub type MacroTable = HashMap<String, String>;

/// Searches the active editor buffer first, then workspace `.tex` files, for `ctx`.
///
/// Builds a workspace macro table from `.tex`, `.sty`, and `.cls` files (with `active_text`
/// overriding disk for `active_file`), skips macro definition constructs, and expands
/// zero-argument macros inline mapped back to the `\macro` usage byte offset.
pub fn plain_pdf_fallback_jump(
    ctx: &WordContext,
    active_file: Option<&Path>,
    active_text: &str,
    working_dir: &Path,
) -> Option<InverseJumpResult> {
    if ctx.words.is_empty() || ctx.target_offset >= ctx.words.len() {
        return None;
    }

    let macros = collect_workspace_macros(working_dir, active_file, active_text);

    // Try progressively shorter word windows that always include `target_offset`.
    let mut candidates: Vec<(&[String], usize)> = Vec::new();
    for len in (1..=ctx.words.len()).rev() {
        for start in 0..=ctx.words.len() - len {
            let end = start + len;
            if ctx.target_offset < start || ctx.target_offset >= end {
                continue;
            }
            let slice = &ctx.words[start..end];
            if len == 1 && slice[0].chars().count() < 3 && ctx.words.len() > 1 {
                continue;
            }
            candidates.push((slice, ctx.target_offset - start));
        }
    }

    let ordered_files = prioritize_tex_files(
        working_dir,
        active_file,
        collect_workspace_files(working_dir, Some(&["tex"]), &[]),
    );
    let canon_active = active_file.and_then(|p| fs::canonicalize(p).ok());
    let is_active_path = |path: &Path| -> bool {
        active_file == Some(path)
            || canon_active
                .as_ref()
                .is_some_and(|ca| fs::canonicalize(path).ok().as_ref() == Some(ca))
    };
    let read_source = |path: &Path| -> Option<String> {
        if is_active_path(path) {
            Some(active_text.to_string())
        } else {
            fs::read_to_string(path).ok()
        }
    };

    // Pass 0: If the clicked text belongs to a figure or table (caption or float body),
    // search matching `\begin{figure}` / `\begin{table}` blocks (and their `\input` files)
    // first, prioritizing `fig/` for figures and `tab/` for tables so we never jump to
    // matching prose in the active file.
    if let Some(float_hint) = ctx.float_hint.as_ref()
        && let Some(hit) = search_float_hint(
            float_hint,
            &ctx.words,
            ctx.target_offset,
            working_dir,
            &ordered_files,
            &read_source,
            &macros,
        )
    {
        return Some(hit);
    }

    // Pass 1: If a section heading was detected above the clicked PDF word, search inside
    // that matching `\section{...}` / `\subsection{...}` scope first.
    // Run exact section title matches across `src/` -> root -> global before substring matches.
    if let Some(sec_hint) = ctx.section_hint.as_deref() {
        for allow_substring in [false, true] {
            for path in &ordered_files {
                let Some(content) = read_source(path) else {
                    continue;
                };
                if let Some(hit) =
                    search_section_first(&content, sec_hint, allow_substring, &candidates, &macros)
                {
                    return Some(InverseJumpResult {
                        file: path.clone(),
                        line: hit.0,
                        column: hit.1,
                        used_fallback: true,
                    });
                }
            }
        }
    }

    // Pass 2: Full-file fallback across `src/` -> root -> global when no section matched.
    for path in ordered_files {
        let Some(content) = read_source(&path) else {
            continue;
        };
        for &(words, target_in_window) in &candidates {
            if let Some((line, col)) =
                find_words_in_tex_with_macros(&content, words, target_in_window, &macros)
            {
                return Some(InverseJumpResult {
                    file: path,
                    line,
                    column: col,
                    used_fallback: true,
                });
            }
        }
    }

    None
}

/// Orders workspace `.tex` files hierarchically: `src/` -> root files -> global,
/// keeping `active_file` first within its tier (or appending it if outside `tex_files`).
fn prioritize_tex_files(
    working_dir: &Path,
    active_file: Option<&Path>,
    tex_files: Vec<PathBuf>,
) -> Vec<PathBuf> {
    let canon_active = active_file.and_then(|p| fs::canonicalize(p).ok());
    let mut tiers: [Vec<PathBuf>; 6] = Default::default();
    let mut seen_active = false;

    for path in tex_files {
        let is_active = active_file == Some(path.as_path())
            || canon_active
                .as_ref()
                .is_some_and(|ca| fs::canonicalize(&path).ok().as_ref() == Some(ca));
        if is_active {
            seen_active = true;
        }
        let tier = (workspace_tier(working_dir, &path) as usize).min(5);
        if is_active {
            tiers[tier].insert(0, path);
        } else {
            tiers[tier].push(path);
        }
    }
    if !seen_active && let Some(act) = active_file {
        let tier = (workspace_tier(working_dir, act) as usize).min(5);
        tiers[tier].insert(0, act.to_path_buf());
    }

    tiers.into_iter().flatten().collect()
}

/// Maps `workspace_tier` into float-preferred priority order:
/// - `Figure`: `fig/` -> `src/` -> root -> `tab/` -> `bib/` -> global
/// - `Table`:  `tab/` -> `src/` -> root -> `fig/` -> `bib/` -> global
fn float_file_tier(working_dir: &Path, path: &Path, kind: FloatKind) -> u8 {
    let base = workspace_tier(working_dir, path);
    match (kind, base) {
        (FloatKind::Figure, 2) | (FloatKind::Table, 3) => 0,
        (_, 0) => 1,
        (_, 4) => 2,
        (FloatKind::Figure, 3) | (FloatKind::Table, 2) => 3,
        (_, 1) => 4,
        _ => 5,
    }
}

/// Extracted `\begin{figure[*]}` or `\begin{table[*]}` block in a `.tex` file.
struct FloatBlock {
    start_byte: usize,
    end_byte: usize,
    captions: Vec<(usize, String)>,
    inputs: Vec<String>,
}

fn float_env_matches(env_name: &str, kind: FloatKind) -> bool {
    match kind {
        FloatKind::Figure => matches!(
            env_name,
            "figure" | "figure*" | "wrapfigure" | "sidewaysfigure" | "SCfigure"
        ),
        FloatKind::Table => matches!(
            env_name,
            "table" | "table*" | "wraptable" | "sidewaystable" | "longtable" | "SCtable"
        ),
    }
}

fn line_col_at_byte(source: &str, byte_offset: usize) -> (u32, u32) {
    let clamped = byte_offset.min(source.len());
    let before = &source[..clamped];
    let line = before.bytes().filter(|&b| b == b'\n').count() as u32 + 1;
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let col = source[line_start..clamped].chars().count() as u32 + 1;
    (line, col)
}

fn extract_float_blocks(source: &str, kind: FloatKind) -> Vec<FloatBlock> {
    let bytes = source.as_bytes();
    let mut blocks = Vec::new();
    let mut idx = 0usize;
    let mut in_comment = false;

    let mut active_start: Option<usize> = None;
    let mut active_env: Option<String> = None;
    let mut depth = 0usize;
    let mut captions: Vec<(usize, String)> = Vec::new();
    let mut inputs: Vec<String> = Vec::new();

    while idx < bytes.len() {
        let Some(ch) = source[idx..].chars().next() else {
            break;
        };
        let ch_len = ch.len_utf8();
        if advance_if_comment_or_newline(bytes, ch, ch_len, &mut idx, &mut in_comment) {
            continue;
        }
        if ch == '\\' {
            let cmd_pos = idx;
            let (cmd, after_cmd) = read_command_name(source, idx + 1);
            if cmd == "begin" || cmd == "end" {
                let cur = skip_ws_and_comments(source, after_cmd);
                if let Some((env_raw, after_env)) = read_braced_group(source, cur) {
                    let env_name = env_raw.trim();
                    if cmd == "begin" {
                        if active_start.is_none() && float_env_matches(env_name, kind) {
                            active_start = Some(cmd_pos);
                            active_env = Some(env_name.to_string());
                            depth = 1;
                            captions.clear();
                            inputs.clear();
                            idx = after_env;
                            continue;
                        } else if active_env.as_deref() == Some(env_name) {
                            depth += 1;
                            idx = after_env;
                            continue;
                        }
                    } else if active_env.as_deref() == Some(env_name) {
                        depth = depth.saturating_sub(1);
                        if depth == 0
                            && let Some(start_byte) = active_start.take()
                        {
                            blocks.push(FloatBlock {
                                start_byte,
                                end_byte: after_env,
                                captions: std::mem::take(&mut captions),
                                inputs: std::mem::take(&mut inputs),
                            });
                            active_env = None;
                        }
                        idx = after_env;
                        continue;
                    }
                }
                idx = after_cmd;
                continue;
            } else if active_start.is_some() && (cmd == "caption" || cmd == "captionof") {
                let mut cur = skip_ws_and_comments(source, after_cmd);
                if cmd == "captionof"
                    && let Some((_, after_kind)) = read_braced_group(source, cur)
                {
                    cur = skip_ws_and_comments(source, after_kind);
                }
                if bytes.get(cur) == Some(&b'*') {
                    cur = skip_ws_and_comments(source, cur + 1);
                }
                if bytes.get(cur) == Some(&b'[')
                    && let Some((_, after_opt)) = read_bracket_group(source, cur)
                {
                    cur = skip_ws_and_comments(source, after_opt);
                }
                if let Some((cap_raw, after_cap)) = read_braced_group(source, cur) {
                    captions.push((cmd_pos, cap_raw.to_string()));
                    idx = after_cap;
                    continue;
                }
            } else if active_start.is_some() && (cmd == "input" || cmd == "include") {
                let cur = skip_ws_and_comments(source, after_cmd);
                if let Some((inp_raw, after_inp)) = read_braced_group(source, cur) {
                    let trimmed = inp_raw.trim();
                    if !trimmed.is_empty() {
                        inputs.push(trimmed.to_string());
                    }
                    idx = after_inp;
                    continue;
                }
            }
            idx = after_cmd.max(cmd_pos + ch_len);
            continue;
        }
        idx += ch_len;
    }

    // Handle an unclosed float environment gracefully if encountered during editing.
    if let Some(start_byte) = active_start {
        blocks.push(FloatBlock {
            start_byte,
            end_byte: source.len(),
            captions,
            inputs,
        });
    }

    blocks
}

fn expand_tex_caption(raw_caption: &str, macros: &MacroTable) -> String {
    let mut visited = HashSet::new();
    expand_tex_caption_inner(raw_caption, macros, 0, &mut visited)
}

fn expand_tex_caption_inner(
    raw_caption: &str,
    macros: &MacroTable,
    depth: usize,
    visited: &mut HashSet<String>,
) -> String {
    const MAX_EXPANDED_CHARS: usize = 256 * 1024;
    let mut out = String::with_capacity(raw_caption.len().min(MAX_EXPANDED_CHARS));
    let mut i = 0usize;
    let bytes = raw_caption.as_bytes();
    while i < bytes.len() && out.len() < MAX_EXPANDED_CHARS {
        let Some(ch) = raw_caption[i..].chars().next() else {
            break;
        };
        if ch == '\\' {
            let (cmd, after) = read_command_name(raw_caption, i + 1);
            if depth < MAX_MACRO_EXPANSION_DEPTH
                && let Some(body) = macros.get(cmd)
                && visited.insert(cmd.to_string())
            {
                let expanded = expand_tex_caption_inner(body, macros, depth + 1, visited);
                let remain = MAX_EXPANDED_CHARS.saturating_sub(out.len());
                if expanded.len() <= remain {
                    out.push_str(&expanded);
                } else {
                    let mut cut = remain;
                    while cut > 0 && !expanded.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    out.push_str(&expanded[..cut]);
                }
                visited.remove(cmd);
                i = after;
                continue;
            }
            if cmd.is_empty() {
                i += ch.len_utf8();
                continue;
            }
            i = after;
            out.push(' ');
            continue;
        }
        if matches!(ch, '{' | '}') {
            i += ch.len_utf8();
            continue;
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn normalize_alnum_words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .map(|tok| tok.to_lowercase())
        .collect()
}

fn score_caption_match(
    pdf_caption: &str,
    tex_caption_raw: &str,
    macros: &MacroTable,
) -> Option<usize> {
    let pdf_words: Vec<String> = normalize_alnum_words(pdf_caption)
        .into_iter()
        .filter(|w| w.len() >= 2)
        .collect();
    if pdf_words.is_empty() {
        return None;
    }
    let tex_expanded = expand_tex_caption(tex_caption_raw, macros);
    let tex_words: Vec<String> = normalize_alnum_words(&tex_expanded)
        .into_iter()
        .filter(|w| w.len() >= 2)
        .collect();
    if tex_words.is_empty() {
        return None;
    }

    let pdf_flat: String = pdf_words.concat();
    let tex_flat: String = tex_words.concat();
    if pdf_flat == tex_flat {
        return Some(10_000 + tex_flat.len());
    }
    if pdf_flat.len() >= 8
        && tex_flat.len() >= 8
        && (tex_flat.contains(&pdf_flat) || pdf_flat.contains(&tex_flat))
    {
        return Some(5_000 + pdf_flat.len().min(tex_flat.len()));
    }

    let pdf_set: HashSet<&str> = pdf_words.iter().map(String::as_str).collect();
    let tex_set: HashSet<&str> = tex_words.iter().map(String::as_str).collect();
    let overlap = pdf_set.intersection(&tex_set).count();
    let min_count = pdf_set.len().min(tex_set.len());
    let required = min_count.div_ceil(2).max(1);
    (overlap >= required).then_some(overlap * 100)
}

/// Builds candidate word windows after stripping a leading `Figure 3:` / `Table 1:` prefix
/// so clicking near the start of a PDF caption still matches LaTeX `\caption{...}`.
fn build_float_candidates(words: &[String], target_offset: usize) -> Vec<(Vec<String>, usize)> {
    let mut start_strip = 0usize;
    if let Some(first) = words.first() {
        let kw = first.trim_end_matches('.').to_ascii_lowercase();
        if matches!(kw.as_str(), "figure" | "fig" | "table" | "tab") {
            start_strip = 1;
            if let Some(second) = words.get(1) {
                let id_clean = second.trim_end_matches([':', '.', '—', '–', '-']);
                let is_id = !id_clean.is_empty()
                    && (id_clean
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.')
                        && id_clean.chars().any(|c| c.is_ascii_digit())
                        || id_clean
                            .chars()
                            .all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C')));
                if is_id {
                    start_strip = 2;
                    if words
                        .get(2)
                        .is_some_and(|t| matches!(t.as_str(), ":" | "." | "-" | "—" | "–"))
                    {
                        start_strip = 3;
                    }
                }
            }
        }
    }

    let stripped = if start_strip > 0 && start_strip < words.len() {
        &words[start_strip..]
    } else {
        words
    };
    let eff_target = if start_strip > 0 && start_strip < words.len() {
        target_offset.saturating_sub(start_strip)
    } else {
        target_offset
    };

    let mut out: Vec<(Vec<String>, usize)> = Vec::new();
    for len in (1..=stripped.len()).rev() {
        for start in 0..=stripped.len() - len {
            let end = start + len;
            if eff_target < start || eff_target >= end {
                continue;
            }
            let slice = &stripped[start..end];
            if len == 1 && slice[0].chars().count() < 3 && stripped.len() > 1 {
                continue;
            }
            out.push((slice.to_vec(), eff_target - start));
        }
    }
    out
}

fn search_slice_for_candidates(
    slice: &str,
    candidates: &[(Vec<String>, usize)],
    macros: &MacroTable,
) -> Option<(u32, u32)> {
    for (words, target_in_window) in candidates {
        if let Some((rel_line, col)) =
            find_words_in_tex_with_macros(slice, words, *target_in_window, macros)
        {
            return Some((rel_line, col));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn search_float_hint(
    hint: &FloatHint,
    words: &[String],
    target_offset: usize,
    working_dir: &Path,
    ordered_files: &[PathBuf],
    read_source: &dyn Fn(&Path) -> Option<String>,
    macros: &MacroTable,
) -> Option<InverseJumpResult> {
    let mut float_files = ordered_files.to_vec();
    float_files.sort_by_key(|p| float_file_tier(working_dir, p, hint.kind));
    let candidates = build_float_candidates(words, target_offset);

    // Pass F1: Score all float blocks of `hint.kind` whose `\caption` matches `hint.caption`.
    if !hint.caption.trim().is_empty() {
        type FloatCaptionHit = (usize, u8, PathBuf, usize, usize, Option<usize>, Vec<String>);
        let mut matched: Vec<FloatCaptionHit> = Vec::new();
        for path in &float_files {
            let tier = float_file_tier(working_dir, path, hint.kind);
            let Some(content) = read_source(path) else {
                continue;
            };
            for block in extract_float_blocks(&content, hint.kind) {
                let best_cap = block
                    .captions
                    .iter()
                    .filter_map(|(cap_byte, cap_raw)| {
                        score_caption_match(&hint.caption, cap_raw, macros)
                            .map(|score| (score, *cap_byte))
                    })
                    .max_by_key(|(score, _)| *score);
                if let Some((score, cap_byte)) = best_cap {
                    matched.push((
                        score,
                        tier,
                        path.clone(),
                        block.start_byte,
                        block.end_byte,
                        Some(cap_byte),
                        block.inputs,
                    ));
                }
            }
        }
        // Prefer non-global tiers (`< 5`), then highest caption score, then float-preferred tier.
        matched.sort_by(|a, b| {
            let a_global = a.1 >= 5;
            let b_global = b.1 >= 5;
            a_global
                .cmp(&b_global)
                .then_with(|| b.0.cmp(&a.0))
                .then_with(|| a.1.cmp(&b.1))
        });

        for (_, _, path, start_byte, end_byte, _cap_byte, inputs) in &matched {
            let Some(content) = read_source(path) else {
                continue;
            };
            let Some(slice) = content.get(*start_byte..*end_byte) else {
                continue;
            };
            if let Some((rel_line, col)) = search_slice_for_candidates(slice, &candidates, macros) {
                let base_line = content[..*start_byte]
                    .bytes()
                    .filter(|&b| b == b'\n')
                    .count() as u32
                    + 1;
                return Some(InverseJumpResult {
                    file: path.clone(),
                    line: base_line + rel_line - 1,
                    column: col,
                    used_fallback: true,
                });
            }
            // Follow `\input{...}` / `\include{...}` inside the matching float block (e.g. `tab/results.tex`).
            let canon_root = std::fs::canonicalize(working_dir).ok();
            for inp in inputs {
                if let Some(inp_path) = resolve_asset_path(working_dir, path, inp, &["tex"])
                    && canon_root.as_deref().is_some_and(|root| {
                        crate::fileops::workspace::is_within_workspace_canon(root, &inp_path)
                    })
                    && let Some(inp_text) = read_source(&inp_path)
                    && let Some((line, col)) =
                        search_slice_for_candidates(&inp_text, &candidates, macros)
                {
                    return Some(InverseJumpResult {
                        file: inp_path,
                        line,
                        column: col,
                        used_fallback: true,
                    });
                }
            }
        }

        // If the clicked words came from an embedded image/graphic or `Figure N:` label itself,
        // still land directly on the matching float's `\caption` (or `\begin{figure|table}`) line.
        if let Some((_, _, path, start_byte, _, cap_byte, _)) = matched.first()
            && let Some(content) = read_source(path)
        {
            let target_byte = cap_byte.unwrap_or(*start_byte);
            let (line, col) = line_col_at_byte(&content, target_byte);
            return Some(InverseJumpResult {
                file: path.clone(),
                line,
                column: col,
                used_fallback: true,
            });
        }
    }

    // Pass F2: No caption matched — still prioritize dedicated `fig/` / `tab/` files and
    // float blocks of `hint.kind` before falling back to prose sections.
    for path in &float_files {
        if float_file_tier(working_dir, path, hint.kind) != 0 {
            continue;
        }
        let Some(content) = read_source(path) else {
            continue;
        };
        if let Some((line, col)) = search_slice_for_candidates(&content, &candidates, macros) {
            return Some(InverseJumpResult {
                file: path.clone(),
                line,
                column: col,
                used_fallback: true,
            });
        }
    }
    for path in &float_files {
        let Some(content) = read_source(path) else {
            continue;
        };
        for block in extract_float_blocks(&content, hint.kind) {
            let slice = &content[block.start_byte..block.end_byte];
            if let Some((rel_line, col)) = search_slice_for_candidates(slice, &candidates, macros) {
                let base_line = content[..block.start_byte]
                    .bytes()
                    .filter(|&b| b == b'\n')
                    .count() as u32
                    + 1;
                return Some(InverseJumpResult {
                    file: path.clone(),
                    line: base_line + rel_line - 1,
                    column: col,
                    used_fallback: true,
                });
            }
        }
    }

    None
}

fn search_section_first(
    source: &str,
    section_hint: &str,
    allow_substring: bool,
    candidates: &[(&[String], usize)],
    macros: &MacroTable,
) -> Option<(u32, u32)> {
    let (sec_start, sec_end, base_line) =
        find_section_byte_span(source, section_hint, allow_substring)?;
    let slice = &source[sec_start..sec_end];
    for &(words, target_in_window) in candidates {
        if let Some((rel_line, col)) =
            find_words_in_tex_with_macros(slice, words, target_in_window, macros)
        {
            return Some((base_line + rel_line - 1, col));
        }
    }
    None
}

fn find_section_byte_span(
    source: &str,
    section_hint: &str,
    allow_substring: bool,
) -> Option<(usize, usize, u32)> {
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let target = norm(section_hint);
    if target.is_empty() {
        return None;
    }

    let cmds = [
        ("\\section", 1u8),
        ("\\subsection", 2u8),
        ("\\subsubsection", 3u8),
        ("\\paragraph", 4u8),
    ];

    let mut headings: Vec<(usize, u8, String)> = Vec::new();
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        let code_line = crate::utils::strip_tex_comment(line);
        let code_bytes = code_line.as_bytes();
        for &(cmd, level) in &cmds {
            let mut search_from = 0usize;
            while let Some(rel) = code_line[search_from..].find(cmd) {
                let cmd_rel = search_from + rel;
                search_from = cmd_rel + cmd.len();
                // Skip escaped `\\section` or longer command prefixes like `\sectioning`.
                if is_escaped_byte(code_bytes, cmd_rel) {
                    continue;
                }
                let mut after = &code_line[search_from..];
                if after
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic())
                {
                    continue;
                }
                after = after.strip_prefix('*').unwrap_or(after).trim_start();
                if after.starts_with('[')
                    && let Some((_, end_bracket)) = read_bracket_group(after, 0)
                {
                    after = after[end_bracket..].trim_start();
                }
                if after.starts_with('{')
                    && let Some((inner, _)) = read_braced_group(after, 0)
                {
                    let normalized = norm(inner);
                    if !normalized.is_empty() {
                        headings.push((offset + cmd_rel, level, normalized));
                    }
                    break;
                }
            }
        }
        offset += line.len();
    }

    let match_idx = headings
        .iter()
        .position(|(_, _, title)| title == &target)
        .or_else(|| {
            allow_substring.then(|| {
                headings
                    .iter()
                    .position(|(_, _, title)| title.contains(&target) || target.contains(title))
            })?
        })?;
    let (start_byte, match_level, _) = &headings[match_idx];
    let end_byte = headings[match_idx + 1..]
        .iter()
        .find(|(_, lvl, _)| lvl <= match_level)
        .map_or(source.len(), |(b, _, _)| *b);
    let base_line = source[..*start_byte]
        .bytes()
        .filter(|&b| b == b'\n')
        .count() as u32
        + 1;
    Some((*start_byte, end_byte, base_line))
}

/// Collects zero-argument LaTeX macro definitions across workspace `.tex`/`.sty`/`.cls` files.
pub fn collect_workspace_macros(
    working_dir: &Path,
    active_file: Option<&Path>,
    active_text: &str,
) -> MacroTable {
    let mut macros = MacroTable::new();
    let files = collect_workspace_files(working_dir, Some(&["tex", "sty", "cls"]), &[]);

    for path in files {
        let content = if active_file == Some(path.as_path()) {
            Some(active_text.to_string())
        } else {
            fs::read_to_string(&path).ok()
        };
        if let Some(text) = content {
            parse_macro_definitions_into(&text, &mut macros);
        }
    }

    if !active_text.is_empty() {
        parse_macro_definitions_into(active_text, &mut macros);
    }

    macros
}

/// Parses macro definitions inside `source` into `macros`.
pub fn parse_macro_definitions_into(source: &str, macros: &mut MacroTable) {
    let bytes = source.as_bytes();
    let mut idx = 0usize;
    let mut in_comment = false;

    while idx < bytes.len() {
        let Some(ch) = source[idx..].chars().next() else {
            break;
        };
        let ch_len = ch.len_utf8();
        if advance_if_comment_or_newline(bytes, ch, ch_len, &mut idx, &mut in_comment) {
            continue;
        }
        if ch == '\\'
            && let Some((end_idx, zero_arg)) = parse_macro_definition_at(source, idx)
        {
            if let Some((name, body)) = zero_arg {
                macros.insert(name, body);
            }
            idx = end_idx;
            continue;
        }
        idx += ch_len;
    }
}

/// Finds `words` inside LaTeX `source` using `macros` to expand zero-arg command invocations
/// (mapping hits back to the `\macro` usage location) while skipping macro definition statements.
pub fn find_words_in_tex_with_macros(
    source: &str,
    words: &[String],
    target_in_window: usize,
    macros: &MacroTable,
) -> Option<(u32, u32)> {
    let normalize_word = |w: &str| -> Vec<char> {
        w.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };

    let mut target_chars: Vec<char> = Vec::new();
    let mut prefix_alnum_len = 0usize;
    for (idx, w) in words.iter().enumerate() {
        let nw = normalize_word(w);
        if idx < target_in_window {
            prefix_alnum_len += nw.len();
        }
        target_chars.extend(nw);
    }
    if target_chars.is_empty() {
        return None;
    }

    let mut visited = HashSet::new();
    let mut norm_chars: Vec<char> = Vec::with_capacity(source.len() / 2);
    let mut norm_bytes: Vec<usize> = Vec::with_capacity(source.len() / 2);
    project_latex_source(
        source,
        macros,
        None,
        0,
        &mut visited,
        &mut norm_chars,
        &mut norm_bytes,
    );

    if target_chars.len() > norm_chars.len() {
        return None;
    }

    let match_pos = norm_chars
        .windows(target_chars.len())
        .position(|win| win == target_chars.as_slice())?;

    let target_norm_pos = (match_pos + prefix_alnum_len).min(norm_bytes.len() - 1);
    let start_byte = norm_bytes[target_norm_pos];

    let prefix = &source[..start_byte];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32 + 1;
    let line_start = prefix.rfind('\n').map(|p| p + 1).unwrap_or(0);
    let col = source[line_start..start_byte].chars().count() as u32 + 1;

    Some((line, col))
}

/// Projects `source` into normalized lowercase alphanumeric characters paired with source byte
/// offsets. When `override_byte` is `Some(b)` (inside macro expansion), all emitted characters map
/// back to the top-level `\macro` usage byte `b`.
fn project_latex_source(
    source: &str,
    macros: &MacroTable,
    override_byte: Option<usize>,
    depth: usize,
    visited: &mut HashSet<String>,
    norm_chars: &mut Vec<char>,
    norm_bytes: &mut Vec<usize>,
) {
    const MAX_PROJECTED_CHARS: usize = 256 * 1024;
    let bytes = source.as_bytes();
    let mut idx = 0usize;
    let mut in_comment = false;

    while idx < bytes.len() && norm_chars.len() < MAX_PROJECTED_CHARS {
        let Some(ch) = source[idx..].chars().next() else {
            break;
        };
        let ch_len = ch.len_utf8();
        if advance_if_comment_or_newline(bytes, ch, ch_len, &mut idx, &mut in_comment) {
            continue;
        }
        if ch == '\\' {
            // Never match text inside `\newcommand{...}{...}` or `\def...{...}` definitions.
            if override_byte.is_none()
                && let Some((end_idx, _)) = parse_macro_definition_at(source, idx)
            {
                idx = end_idx;
                continue;
            }

            let cmd_start = idx;
            let (cmd_name, after_cmd) = read_command_name(source, idx + ch_len);
            if !cmd_name.is_empty()
                && depth < MAX_MACRO_EXPANSION_DEPTH
                && !visited.contains(cmd_name)
                && let Some(body) = macros.get(cmd_name)
            {
                let anchor = override_byte.unwrap_or(cmd_start);
                visited.insert(cmd_name.to_string());
                project_latex_source(
                    body,
                    macros,
                    Some(anchor),
                    depth + 1,
                    visited,
                    norm_chars,
                    norm_bytes,
                );
                visited.remove(cmd_name);
                idx = after_cmd;
                continue;
            }

            // Unknown or built-in command (`\textbf`, `\section`, etc.): strip `\cmd` only.
            // For control symbols (`\\`, `\%`, `\_`, etc.), advance past the single symbol char
            // so `\\Subtitle` is not misparsed as `\Subtitle`.
            idx = if cmd_name.is_empty() {
                let next = (idx + ch_len).min(bytes.len());
                if let Some(sym) = source[next..].chars().next() {
                    (next + sym.len_utf8()).min(bytes.len())
                } else {
                    next
                }
            } else {
                after_cmd
            };
            continue;
        }

        if ch.is_alphanumeric() {
            let anchor = override_byte.unwrap_or(idx);
            for lc in ch.to_lowercase() {
                norm_chars.push(lc);
                norm_bytes.push(anchor);
            }
        }
        idx += ch_len;
    }
}

fn read_command_name(source: &str, start: usize) -> (&str, usize) {
    let bytes = source.as_bytes();
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
        end += 1;
    }
    (&source[start..end], end)
}

fn skip_ws_and_comments(source: &str, mut idx: usize) -> usize {
    let bytes = source.as_bytes();
    while idx < bytes.len() {
        let Some(ch) = source[idx..].chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            idx += ch.len_utf8();
        } else if ch == '%' && !is_escaped_byte(bytes, idx) {
            while idx < bytes.len() && bytes[idx] != b'\n' {
                idx += 1;
            }
        } else {
            break;
        }
    }
    idx
}

/// Consumes newlines and `%`-comment lines in LaTeX scanners, advancing `idx` when handled.
fn advance_if_comment_or_newline(
    bytes: &[u8],
    ch: char,
    ch_len: usize,
    idx: &mut usize,
    in_comment: &mut bool,
) -> bool {
    if ch == '\n' {
        *in_comment = false;
        *idx += ch_len;
        return true;
    }
    if *in_comment {
        *idx += ch_len;
        return true;
    }
    if ch == '%' && !is_escaped_byte(bytes, *idx) {
        *in_comment = true;
        *idx += ch_len;
        return true;
    }
    false
}

/// Reads a balanced `(open, close)` group starting at `open_idx`, returning `(inner, after_close_idx)`.
fn read_delimited_group(
    source: &str,
    open_idx: usize,
    open: char,
    close: char,
    respect_tex_escapes: bool,
) -> Option<(&str, usize)> {
    let bytes = source.as_bytes();
    if bytes.get(open_idx) != Some(&(open as u8)) {
        return None;
    }
    let mut depth = 1usize;
    let mut idx = open_idx + 1;
    let mut in_comment = false;

    while idx < bytes.len() {
        let ch = source[idx..].chars().next()?;
        let ch_len = ch.len_utf8();
        if respect_tex_escapes {
            if advance_if_comment_or_newline(bytes, ch, ch_len, &mut idx, &mut in_comment) {
                continue;
            }
            if ch == '\\' {
                // Skip escaped single character (`\{`, `\}`, `\\`) safely without breaking brace depth.
                idx += ch_len;
                if let Some(escaped) = source[idx..].chars().next()
                    && !escaped.is_ascii_alphabetic()
                {
                    idx += escaped.len_utf8();
                }
                continue;
            }
        }
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some((&source[open_idx + 1..idx], idx + 1));
            }
        }
        idx += ch_len;
    }
    None
}

fn read_braced_group(source: &str, open_idx: usize) -> Option<(&str, usize)> {
    read_delimited_group(source, open_idx, '{', '}', true)
}

fn read_bracket_group(source: &str, open_idx: usize) -> Option<(&str, usize)> {
    read_delimited_group(source, open_idx, '[', ']', false)
}

/// Parses a LaTeX macro definition starting at backslash `backslash_idx`.
///
/// Returns `Some((end_idx, Some((name, body))))` for zero-arg definitions, or
/// `Some((end_idx, None))` for parameterized definitions (so callers still skip the definition).
fn parse_macro_definition_at(
    source: &str,
    backslash_idx: usize,
) -> Option<(usize, Option<(String, String)>)> {
    let (cmd, mut idx) = read_command_name(source, backslash_idx + 1);

    if NEWCOMMAND_FAMILY.contains(&cmd) {
        let bytes = source.as_bytes();
        if bytes.get(idx) == Some(&b'*') {
            idx += 1;
        }
        idx = skip_ws_and_comments(source, idx);

        let macro_name = if bytes.get(idx) == Some(&b'{') {
            let (inner, next_idx) = read_braced_group(source, idx)?;
            idx = next_idx;
            let trimmed = inner.trim();
            trimmed
                .strip_prefix('\\')
                .map(str::to_string)
                .unwrap_or_default()
        } else if bytes.get(idx) == Some(&b'\\') {
            let (name, next_idx) = read_command_name(source, idx + 1);
            idx = next_idx;
            name.to_string()
        } else {
            return None;
        };

        if macro_name.is_empty() {
            return None;
        }

        idx = skip_ws_and_comments(source, idx);
        let mut nargs: usize = 0;
        if let Some((arg_str, next_idx)) = read_bracket_group(source, idx) {
            nargs = arg_str.trim().parse::<usize>().unwrap_or(1);
            idx = skip_ws_and_comments(source, next_idx);
            if let Some((_, opt_default_end)) = read_bracket_group(source, idx) {
                idx = skip_ws_and_comments(source, opt_default_end);
            }
        }

        let (body, end_idx) = read_braced_group(source, idx)?;
        let zero_arg = (nargs == 0).then(|| (macro_name, body.to_string()));
        return Some((end_idx, zero_arg));
    }

    if DEF_FAMILY.contains(&cmd) {
        idx = skip_ws_and_comments(source, idx);
        if source.as_bytes().get(idx) != Some(&b'\\') {
            return None;
        }
        let (name, mut cur) = read_command_name(source, idx + 1);
        if name.is_empty() {
            return None;
        }

        let mut has_params = false;
        let bytes = source.as_bytes();
        while cur < bytes.len() && bytes[cur] != b'{' {
            if !bytes[cur].is_ascii_whitespace() {
                has_params = true;
            }
            cur += 1;
        }
        let (body, end_idx) = read_braced_group(source, cur)?;
        let zero_arg = (!has_params).then(|| (name.to_string(), body.to_string()));
        return Some((end_idx, zero_arg));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::synctex::word_context_at;
    use crate::pdf::transform::PdfBox;
    use crate::pdf::worker::PdfCharInfo;

    fn chars_from(text: &str) -> Vec<PdfCharInfo> {
        let b = PdfBox {
            left: 0.0,
            bottom: 0.0,
            right: 5.0,
            top: 5.0,
        };
        text.chars().map(|ch| PdfCharInfo { ch, rect: b }).collect()
    }

    #[test]
    fn word_context_and_plain_pdf_fallback_find_latex_prose() {
        let chars = chars_from("distributed consensus latency");
        let ctx = word_context_at(&chars, 14, 3);
        assert_eq!(ctx.words, vec!["distributed", "consensus", "latency"]);
        assert_eq!(ctx.target_offset, 1);

        let tex = "% comment distributed consensus\n\\section{Introduction}\nWe measure \\textbf{distributed consensus} latency here.\n";
        let hit = plain_pdf_fallback_jump(&ctx, Some(Path::new("main.tex")), tex, Path::new("."))
            .expect("should match inside LaTeX markup");
        assert_eq!(hit.line, 3);
        let line3 = tex.lines().nth(2).unwrap();
        let expected_col = line3.find("consensus").unwrap() as u32 + 1;
        assert_eq!(hit.column, expected_col);
        assert!(hit.used_fallback);
    }

    #[test]
    fn pdf_click_on_defined_macro_jumps_to_usage_not_definition() {
        let tmp = tempfile::tempdir().expect("create temp workspace");
        let macros_path = tmp.path().join("macros.tex");
        let eval_path = tmp.path().join("eval.tex");

        // `macros.tex` sorts before `eval.tex`, so without definition-skipping it would win.
        fs::write(
            &macros_path,
            "\\newcommand{\\sysname}{LocalLeaf}\n\\newcommand{\\sys}{\\textsc{\\sysname}\\xspace}\n",
        )
        .expect("write macros.tex");
        let eval_src = "\\section{Evaluation}\nWe evaluate \\sys{} on NVMe storage.\n";
        fs::write(&eval_path, eval_src).expect("write eval.tex");

        // Double-click "LocalLeaf" rendered from \sys inside "We evaluate LocalLeaf on NVMe storage".
        let chars = chars_from("We evaluate LocalLeaf on NVMe");
        let target_idx = "We evaluate ".len() + 2;
        let ctx = word_context_at(&chars, target_idx, 4);

        let hit = plain_pdf_fallback_jump(&ctx, None, "", tmp.path())
            .expect("macro usage in eval.tex should resolve");
        assert_eq!(hit.file, eval_path);
        assert_eq!(hit.line, 2);
        let line2 = eval_src.lines().nth(1).unwrap();
        assert_eq!(hit.column, line2.find("\\sys").unwrap() as u32 + 1);

        // Even clicking single-word macro output alone must skip `macros.tex` definition and land on `\sys`.
        let single_ctx = WordContext {
            words: vec!["LocalLeaf".to_string()],
            target_offset: 0,
            section_hint: None,
            float_hint: None,
        };
        let single_hit = plain_pdf_fallback_jump(&single_ctx, None, "", tmp.path())
            .expect("single macro word should jump to usage, not definition");
        assert_eq!(single_hit.file, eval_path);
        assert_eq!(single_hit.line, 2);
        assert_eq!(single_hit.column, line2.find("\\sys").unwrap() as u32 + 1);

        // Section-first lookup should match inside the targeted section rather than earlier ones.
        let sec_tex = "\
\\section{Intro}
The latency is fast.
\\section{Evaluation}
The latency is fast.
";
        let sec_ctx = WordContext {
            words: vec!["latency".into(), "is".into(), "fast".into()],
            target_offset: 0,
            section_hint: Some("Evaluation".into()),
            float_hint: None,
        };
        let jump_sec =
            plain_pdf_fallback_jump(&sec_ctx, Some(&eval_path), sec_tex, tmp.path()).unwrap();
        assert_eq!(jump_sec.line, 4);
    }

    #[test]
    fn related_work_exact_section_and_hierarchical_order_win() {
        let tmp = tempfile::tempdir().expect("create temp workspace");
        let src_dir = tmp.path().join("src");
        let old_dir = tmp.path().join("archive");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&old_dir).unwrap();

        let old_tex = old_dir.join("old.tex");
        let root_tex = tmp.path().join("main.tex");
        let src_tex = src_dir.join("related.tex");

        // `archive/old.tex` sorts alphabetically before `main.tex` and `src/related.tex`,
        // and has an earlier substring heading "Old Related Work".
        fs::write(
            &old_tex,
            "\\section{Old Related Work}\nPrior systems cache pages.\n",
        )
        .unwrap();
        fs::write(
            &root_tex,
            "\\section{Related Work}\nPrior systems cache pages.\n",
        )
        .unwrap();
        fs::write(
            &src_tex,
            "\\section{Old Related Work}\nPrior systems cache pages.\n\\section{Related Work}\nPrior systems cache pages.\n",
        )
        .unwrap();

        let ctx = WordContext {
            words: vec!["Prior".into(), "systems".into(), "cache".into()],
            target_offset: 0,
            section_hint: Some("Related Work".into()),
            float_hint: None,
        };

        // 1. Hierarchical order: `src/` beats `main.tex` (root) and `archive/` (global).
        // 2. Exact match: within `src/related.tex`, `\section{Related Work}` (line 4) beats `\section{Old Related Work}` (line 2).
        let hit = plain_pdf_fallback_jump(&ctx, None, "", tmp.path()).unwrap();
        assert_eq!(hit.file, src_tex);
        assert_eq!(hit.line, 4);

        // If `src/` has no match, root (`main.tex`) must win over `archive/old.tex`.
        fs::write(&src_tex, "\\section{Intro}\nNothing here.\n").unwrap();
        let hit_root = plain_pdf_fallback_jump(&ctx, None, "", tmp.path()).unwrap();
        assert_eq!(hit_root.file, root_tex);
        assert_eq!(hit_root.line, 2);
    }

    #[test]
    fn clicking_table_or_figure_jumps_to_float_instead_of_active_prose() {
        let tmp = tempfile::tempdir().expect("create temp workspace");
        let src_dir = tmp.path().join("src");
        let tab_dir = tmp.path().join("tab");
        let fig_dir = tmp.path().join("fig");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&tab_dir).unwrap();
        fs::create_dir_all(&fig_dir).unwrap();

        let eval_tex = src_dir.join("eval.tex");
        let eval_src = "\
\\section{Evaluation}
LocalLeaf achieves low tail latency in our experiments.

\\begin{table}[t]
  \\caption{Throughput comparison across workloads.}
  \\begin{tabular}{lc}
    LocalLeaf & 1200 \\\\
  \\end{tabular}
\\end{table}

\\begin{table}[t]
  \\caption{Latency comparison across workloads.}
  \\begin{tabular}{lc}
    LocalLeaf & 12.4 \\\\
  \\end{tabular}
\\end{table}

\\begin{table}[t]
  \\caption{Memory footprint breakdown.}
  \\input{tab/mem}
\\end{table}
";
        let mem_tex = tab_dir.join("mem.tex");
        fs::write(&mem_tex, "LocalLeaf & 64 MB \\\\\n").unwrap();
        let arch_tex = fig_dir.join("arch.tex");
        fs::write(
            &arch_tex,
            "\\begin{figure}[t]\n  \\node {LocalLeaf Cache};\n  \\caption{System architecture overview.}\n\\end{figure}\n",
        )
        .unwrap();
        fs::write(&eval_tex, eval_src).unwrap();

        // 1. Clicking "LocalLeaf" in Table 2 must jump to line 14 (Latency table), not line 2 prose or Table 1.
        let tab_ctx = WordContext {
            words: vec!["LocalLeaf".into(), "12.4".into()],
            target_offset: 0,
            section_hint: Some("Evaluation".into()),
            float_hint: Some(FloatHint {
                kind: FloatKind::Table,
                caption: "Latency comparison across workloads.".into(),
                number: Some("2".into()),
            }),
        };
        let hit_tab =
            plain_pdf_fallback_jump(&tab_ctx, Some(&eval_tex), eval_src, tmp.path()).unwrap();
        assert_eq!(hit_tab.file, eval_tex);
        assert_eq!(hit_tab.line, 14);

        // 2. Clicking "LocalLeaf" inside an `\input{tab/mem}` table must follow the include into `tab/mem.tex`.
        let mem_ctx = WordContext {
            words: vec!["LocalLeaf".into(), "64".into(), "MB".into()],
            target_offset: 0,
            section_hint: Some("Evaluation".into()),
            float_hint: Some(FloatHint {
                kind: FloatKind::Table,
                caption: "Memory footprint breakdown.".into(),
                number: Some("3".into()),
            }),
        };
        let hit_mem =
            plain_pdf_fallback_jump(&mem_ctx, Some(&eval_tex), eval_src, tmp.path()).unwrap();
        assert_eq!(hit_mem.file, mem_tex);
        assert_eq!(hit_mem.line, 1);

        // 3. Clicking "LocalLeaf" in a figure must jump to `fig/arch.tex`, not active `src/eval.tex`.
        let fig_ctx = WordContext {
            words: vec!["LocalLeaf".into(), "Cache".into()],
            target_offset: 0,
            section_hint: Some("Evaluation".into()),
            float_hint: Some(FloatHint {
                kind: FloatKind::Figure,
                caption: "System architecture overview.".into(),
                number: Some("1".into()),
            }),
        };
        let hit_fig =
            plain_pdf_fallback_jump(&fig_ctx, Some(&eval_tex), eval_src, tmp.path()).unwrap();
        assert_eq!(hit_fig.file, arch_tex);
        assert_eq!(hit_fig.line, 2);

        // 4. Clicking on a caption prefix ("Figure 1: System architecture") strips the prefix and lands on `\caption`.
        let cap_ctx = WordContext {
            words: vec![
                "Figure".into(),
                "1:".into(),
                "System".into(),
                "architecture".into(),
            ],
            target_offset: 0,
            section_hint: Some("Evaluation".into()),
            float_hint: Some(FloatHint {
                kind: FloatKind::Figure,
                caption: "System architecture overview.".into(),
                number: Some("1".into()),
            }),
        };
        let hit_cap =
            plain_pdf_fallback_jump(&cap_ctx, Some(&eval_tex), eval_src, tmp.path()).unwrap();
        assert_eq!(hit_cap.file, arch_tex);
        assert_eq!(hit_cap.line, 3);
    }
}
