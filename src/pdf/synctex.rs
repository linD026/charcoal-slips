//! PDF -> Editor source lookup via SyncTeX.
//!
//! Uses pure-Rust `synctex-parser` as primary (with system `synctex` CLI fallback)
//! when a `.synctex.gz` companion exists; when no SyncTeX sidecar is available,
//! callers invoke [`crate::search::pdf_sync::plain_pdf_fallback_jump`] using
//! word-context windows extracted by [`word_context_at`].

use crate::pdf::worker::PdfCharInfo;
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
    /// Nearest numbered section heading above the clicked position, if detected on the page.
    pub section_hint: Option<String>,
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
            section_hint: None,
        };
    }

    let words = group_words(chars);
    if words.is_empty() {
        return WordContext {
            words: Vec::new(),
            target_offset: 0,
            section_hint: None,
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
        section_hint: extract_section_hint(chars, char_idx),
    }
}

/// Scans backwards from `char_idx` across reconstructed visual lines in `chars` to find the
/// nearest numbered section/subsection heading (e.g., `3.2 System Design` -> `"System Design"`).
pub fn extract_section_hint(chars: &[PdfCharInfo], char_idx: usize) -> Option<String> {
    if chars.is_empty() {
        return None;
    }
    let end = (char_idx + 1).min(chars.len());
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut prev_y: Option<f32> = None;

    for c in &chars[..end] {
        let y_mid = 0.5 * (c.rect.bottom + c.rect.top);
        let line_break = c.ch == '\n' || prev_y.is_some_and(|py| (y_mid - py).abs() > 4.0);
        if line_break {
            let trimmed = cur.trim();
            if !trimmed.is_empty() {
                lines.push(trimmed.to_string());
            }
            cur.clear();
        }
        if c.ch != '\n' && c.ch != '\r' {
            cur.push(c.ch);
            prev_y = Some(y_mid);
        }
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() {
        lines.push(trimmed.to_string());
    }

    for line in lines.iter().rev() {
        if let Some(title) = parse_numbered_heading_title(line) {
            return Some(title);
        }
    }
    None
}

fn parse_numbered_heading_title(line: &str) -> Option<String> {
    if line.len() > 90 {
        return None;
    }
    let trimmed = line.trim();
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let prefix = parts.next()?.trim_end_matches('.');
    let rest = parts.next()?.trim();
    if rest.is_empty() || !rest.chars().any(char::is_alphabetic) {
        return None;
    }

    let is_arabic = !prefix.is_empty()
        && prefix
            .split('.')
            .all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_digit()));
    let is_roman = !prefix.is_empty()
        && prefix.len() <= 5
        && prefix
            .chars()
            .all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C'));
    let is_alpha = prefix.len() == 1 && prefix.chars().all(|c| c.is_ascii_uppercase());

    if is_arabic || is_roman || is_alpha {
        Some(rest.to_string())
    } else {
        None
    }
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
    parse_synctex_edit_output(&stdout).ok_or_else(|| "No SyncTeX inverse match found".to_string())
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
}
