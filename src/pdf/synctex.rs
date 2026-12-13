//! PDF -> Editor source lookup via SyncTeX and plain-PDF text fallback.
//!
//! Uses pure-Rust `synctex-parser` as primary (with system `synctex` CLI fallback)
//! when a `.synctex.gz` companion exists; when no SyncTeX sidecar is available,
//! falls back to word-context matching across the active editor buffer and workspace
//! `.tex` files using PDFium's extracted word boxes.

use crate::pdf::worker::PdfCharInfo;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use synctex_parser::{InversePoint, Operation, SyncTeXCache, resolve_inverse_with_cache};

/// Extracted PDF word window around a clicked or selected span for plain-PDF fallback matching.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordContext {
    /// Words used to locate the passage uniquely in `.tex` source.
    pub words: Vec<String>,
    /// Index inside `words` where the editor cursor should land (start of clicked/selected text).
    pub target_offset: usize,
}

/// Source file location returned by PDF -> Editor lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InverseJumpResult {
    /// Path to the `.tex` source file.
    pub file: PathBuf,
    /// One-based source line.
    pub line: u32,
    /// One-based source column.
    pub column: u32,
    /// `true` when resolved via plain-PDF text matching without `.synctex.gz`.
    pub used_fallback: bool,
}

/// Performs SyncTeX inverse search (PDF top-left point -> source file, line, column).
///
/// `synctex_x` and `synctex_y` use SyncTeX's top-left origin in PDF points (`1/72` in).
pub fn inverse_search(
    pdf_path: &Path,
    page_index: usize,
    synctex_x: f32,
    synctex_y: f32,
    page_height_pt: f32,
    cache: &mut SyncTeXCache,
) -> Result<InverseJumpResult, String> {
    let page_1based = (page_index + 1) as u32;
    let point = InversePoint {
        page: page_1based,
        x: synctex_x.max(0.0),
        y_from_top: synctex_y.clamp(0.0, page_height_pt.max(0.0)),
        page_height_pt,
    };
    let op = Operation::default();

    match resolve_inverse_with_cache(pdf_path, point, None, 24, &op, true, Some(cache)) {
        Ok(res) => Ok(InverseJumpResult {
            file: PathBuf::from(&res.location.file),
            line: res.location.line.max(1),
            column: res.location.column.max(1) as u32,
            used_fallback: false,
        }),
        Err(primary_err) => {
            if let Ok(cli_res) = inverse_search_cli(pdf_path, page_1based, synctex_x, synctex_y) {
                return Ok(cli_res);
            }
            Err(format!("SyncTeX inverse search failed: {}", primary_err))
        }
    }
}

/// Groups non-whitespace runs in `chars` into `(start_char_idx, end_char_idx, word)`.
fn group_words(chars: &[PdfCharInfo]) -> Vec<(usize, usize, String)> {
    let mut words = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i].ch.is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let start = i;
        let mut word = String::new();
        while i < chars.len() && !chars[i].ch.is_whitespace() {
            word.push(chars[i].ch);
            i += 1;
        }
        words.push((start, i - 1, word));
    }
    words
}

/// Returns the word index in `words` containing `char_idx` (or nearest to it).
fn nearest_word_index(words: &[(usize, usize, String)], char_idx: usize) -> usize {
    words
        .iter()
        .position(|(s, e, _)| char_idx >= *s && char_idx <= *e)
        .unwrap_or_else(|| {
            words
                .iter()
                .enumerate()
                .min_by_key(|(_, (s, e, _))| {
                    if char_idx < *s {
                        s - char_idx
                    } else {
                        char_idx.saturating_sub(*e)
                    }
                })
                .map(|(idx, _)| idx)
                .unwrap_or(0)
        })
}

/// Extracts the clicked word plus up to `radius` neighboring words from `chars` around `char_idx`,
/// keeping `target_offset` pointed at the clicked word so the cursor lands at its start.
pub fn word_context_at(chars: &[PdfCharInfo], char_idx: usize, radius: usize) -> WordContext {
    if chars.is_empty() || char_idx >= chars.len() {
        return WordContext {
            words: Vec::new(),
            target_offset: 0,
        };
    }

    let words = group_words(chars);
    if words.is_empty() {
        return WordContext {
            words: Vec::new(),
            target_offset: 0,
        };
    }

    let center_word_idx = nearest_word_index(&words, char_idx);
    let win_start = center_word_idx.saturating_sub(1);
    let win_end = (center_word_idx + radius).min(words.len());
    WordContext {
        words: words[win_start..win_end]
            .iter()
            .map(|(_, _, w)| w.clone())
            .collect(),
        target_offset: center_word_idx - win_start,
    }
}

/// Searches the active editor buffer first, then workspace `.tex` files, for `ctx`.
/// Tries full phrase first and falls back to shorter sub-phrases containing `target_offset`,
/// landing at the beginning of the target word/sentence without selecting text.
pub fn plain_pdf_fallback_jump(
    ctx: &WordContext,
    active_file: Option<&Path>,
    active_text: &str,
    working_dir: &Path,
) -> Option<InverseJumpResult> {
    if ctx.words.is_empty() || ctx.target_offset >= ctx.words.len() {
        return None;
    }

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

    if let Some(cur_path) = active_file {
        for &(words, target_in_window) in &candidates {
            if let Some((line, col)) = find_words_in_tex(active_text, words, target_in_window) {
                return Some(InverseJumpResult {
                    file: cur_path.to_path_buf(),
                    line,
                    column: col,
                    used_fallback: true,
                });
            }
        }
    }

    let mut tex_files: Vec<PathBuf> = walkdir::WalkDir::new(working_dir)
        .into_iter()
        .flatten()
        .map(|e| e.into_path())
        .filter(|p| {
            p.is_file()
                && p.extension().and_then(|e| e.to_str()) == Some("tex")
                && active_file != Some(p.as_path())
                && !p.components().any(|c| {
                    let s = c.as_os_str().to_string_lossy();
                    (s.starts_with('.') && s != ".") || s == "target"
                })
        })
        .collect();
    tex_files.sort();

    for path in tex_files {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        for &(words, target_in_window) in &candidates {
            if let Some((line, col)) = find_words_in_tex(&content, words, target_in_window) {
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

/// Finds `words` inside LaTeX `source` ignoring whitespace differences and inline `\cmd{...}`
/// boundaries, returning 1-based `(line, column)` at the start of `words[target_in_window]`.
fn find_words_in_tex(
    source: &str,
    words: &[String],
    target_in_window: usize,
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

    // Build an alphanumeric-only normalized projection of `source` paired with original byte offsets,
    // skipping `%` comment lines and `\command` names (keeping brace-enclosed prose arguments).
    let mut norm_chars: Vec<char> = Vec::with_capacity(source.len() / 2);
    let mut norm_bytes: Vec<usize> = Vec::with_capacity(source.len() / 2);

    let bytes = source.as_bytes();
    let mut idx = 0usize;
    let mut in_comment = false;
    while idx < bytes.len() {
        let ch = source[idx..].chars().next()?;
        let ch_len = ch.len_utf8();
        if ch == '\n' {
            in_comment = false;
            idx += ch_len;
            continue;
        }
        if in_comment {
            idx += ch_len;
            continue;
        }
        if ch == '%' && (idx == 0 || bytes[idx - 1] != b'\\') {
            in_comment = true;
            idx += ch_len;
            continue;
        }
        if ch == '\\' {
            // Skip the LaTeX command name (letters), leaving any subsequent `{prose}` intact.
            idx += ch_len;
            while idx < bytes.len() {
                let next = source[idx..].chars().next()?;
                if next.is_ascii_alphabetic() {
                    idx += next.len_utf8();
                } else {
                    break;
                }
            }
            continue;
        }
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                norm_chars.push(lc);
                norm_bytes.push(idx);
            }
        }
        idx += ch_len;
    }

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

fn inverse_search_cli(
    pdf_path: &Path,
    page_1based: u32,
    x_pt: f32,
    y_from_top_pt: f32,
) -> Result<InverseJumpResult, String> {
    let out_arg = format!(
        "{}:{:.2}:{:.2}:{}",
        page_1based,
        x_pt,
        y_from_top_pt,
        pdf_path.display()
    );
    let out = Command::new("synctex")
        .arg("edit")
        .arg("-o")
        .arg(&out_arg)
        .output()
        .map_err(|e| format!("Failed to invoke synctex CLI: {}", e))?;

    if !out.status.success() {
        return Err(format!("synctex edit exited with {}", out.status));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_synctex_edit_output(&stdout)
        .ok_or_else(|| "No SyncTeX inverse match found".to_string())
}

fn parse_synctex_edit_output(output: &str) -> Option<InverseJumpResult> {
    let mut file: Option<PathBuf> = None;
    let mut line_num: Option<u32> = None;
    let mut col_num: u32 = 1;

    for raw in output.lines() {
        let line = raw.trim();
        if let Some(val) = line.strip_prefix("Input:") {
            file = Some(PathBuf::from(val.trim()));
        } else if let Some(val) = line.strip_prefix("Line:") {
            line_num = val.trim().parse::<u32>().ok();
        } else if let Some(val) = line.strip_prefix("Column:") {
            if let Ok(c) = val.trim().parse::<i32>() {
                col_num = if c > 0 { c as u32 } else { 1 };
            }
            if let (Some(f), Some(l)) = (file.clone(), line_num) {
                return Some(InverseJumpResult {
                    file: f,
                    line: l.max(1),
                    column: col_num,
                    used_fallback: false,
                });
            }
        }
    }

    if let (Some(f), Some(l)) = (file, line_num) {
        Some(InverseJumpResult {
            file: f,
            line: l.max(1),
            column: col_num,
            used_fallback: false,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::transform::PdfBox;

    #[test]
    fn parses_synctex_edit_cli_output() {
        let sample = "\
SyncTeX result begin
Output:main.pdf
Input:chapters/intro.tex
Line:42
Column:7
Offset:0
Context:
SyncTeX result end
";
        let res = parse_synctex_edit_output(sample).unwrap();
        assert_eq!(res.file, PathBuf::from("chapters/intro.tex"));
        assert_eq!(res.line, 42);
        assert_eq!(res.column, 7);
        assert!(!res.used_fallback);
    }

    #[test]
    fn word_context_and_plain_pdf_fallback_find_latex_prose() {
        let b = PdfBox {
            left: 0.0,
            bottom: 0.0,
            right: 5.0,
            top: 5.0,
        };
        let chars: Vec<PdfCharInfo> = "distributed consensus latency"
            .chars()
            .map(|ch| PdfCharInfo { ch, rect: b })
            .collect();
        // Clicking inside "consensus" (index 14) should target "consensus" (offset 1), not "distributed".
        let ctx = word_context_at(&chars, 14, 3);
        assert_eq!(ctx.words, vec!["distributed", "consensus", "latency"]);
        assert_eq!(ctx.target_offset, 1);

        let tex = "% comment distributed consensus\n\\section{Introduction}\nWe measure \\textbf{distributed consensus} latency here.\n";
        let hit = plain_pdf_fallback_jump(
            &ctx,
            Some(Path::new("main.tex")),
            tex,
            Path::new("."),
        )
        .expect("should match inside LaTeX markup");
        assert_eq!(hit.line, 3);
        // Column should point at 'c' of "consensus", not 'd' of "distributed".
        let line3 = tex.lines().nth(2).unwrap();
        let expected_col = line3.find("consensus").unwrap() as u32 + 1;
        assert_eq!(hit.column, expected_col);
        assert!(hit.used_fallback);
    }
}
