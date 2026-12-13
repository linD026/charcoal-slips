//! PDF-to-editor text sync search sharing workspace traversal with [`crate::search`].
//!
//! When `.synctex.gz` is unavailable, locates clicked PDF phrases inside the active
//! editor buffer and workspace `.tex` files while expanding zero-argument LaTeX macros
//! (such as `\newcommand{\sys}{...}`) and skipping macro definition lines so jumps
//! land at the macro **usage** site rather than its preamble/macro definition.

use crate::fileops::collect_workspace_files;
use crate::pdf::synctex::{InverseJumpResult, WordContext};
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
    let read_source = |path: &Path| -> Option<String> {
        if active_file == Some(path) {
            Some(active_text.to_string())
        } else {
            fs::read_to_string(path).ok()
        }
    };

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
    let mut src_files = Vec::new();
    let mut root_files = Vec::new();
    let mut global_files = Vec::new();

    let tier_of = |path: &Path| -> u8 {
        let rel = path.strip_prefix(working_dir).unwrap_or(path);
        let mut comps = rel.components();
        match (comps.next(), comps.next()) {
            (Some(std::path::Component::Normal(first)), Some(_)) if first == "src" => 0,
            (Some(std::path::Component::Normal(_)), None) => 1,
            _ => 2,
        }
    };

    let push_to_tier = |path: PathBuf,
                        tier: u8,
                        src: &mut Vec<PathBuf>,
                        root: &mut Vec<PathBuf>,
                        global: &mut Vec<PathBuf>| {
        let bucket = match tier {
            0 => src,
            1 => root,
            _ => global,
        };
        if active_file == Some(path.as_path()) {
            bucket.insert(0, path);
        } else {
            bucket.push(path);
        }
    };

    let mut seen_active = false;
    for path in tex_files {
        if active_file == Some(path.as_path()) {
            seen_active = true;
        }
        let tier = tier_of(&path);
        push_to_tier(path, tier, &mut src_files, &mut root_files, &mut global_files);
    }
    if !seen_active && let Some(act) = active_file {
        let tier = tier_of(act);
        push_to_tier(
            act.to_path_buf(),
            tier,
            &mut src_files,
            &mut root_files,
            &mut global_files,
        );
    }

    src_files.extend(root_files);
    src_files.extend(global_files);
    src_files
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
        let trimmed = line.trim_start();
        if !trimmed.starts_with('%') {
            for &(cmd, level) in &cmds {
                if let Some(cmd_rel) = line.find(cmd) {
                    let after = &line[cmd_rel + cmd.len()..];
                    let after = after.strip_prefix('*').unwrap_or(after).trim_start();
                    if let Some(inner) = after.strip_prefix('{')
                        && let Some(close) = inner.rfind('}')
                    {
                        headings.push((offset + cmd_rel, level, norm(&inner[..close])));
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
    let base_line = source[..*start_byte].bytes().filter(|&b| b == b'\n').count() as u32 + 1;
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
            idx = if cmd_name.is_empty() {
                (idx + ch_len).min(bytes.len())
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

fn is_escaped_backslash(bytes: &[u8], pos: usize) -> bool {
    let mut count = 0usize;
    let mut cur = pos;
    while cur > 0 && bytes[cur - 1] == b'\\' {
        count += 1;
        cur -= 1;
    }
    count % 2 == 1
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
        } else if ch == '%' && !is_escaped_backslash(bytes, idx) {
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
    if ch == '%' && !is_escaped_backslash(bytes, *idx) {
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
}
