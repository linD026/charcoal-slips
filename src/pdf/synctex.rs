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

/// Kind of LaTeX float detected around a clicked PDF position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatKind {
    Figure,
    Table,
}

/// Figure or table context extracted from the PDF page when clicking a float caption or body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloatHint {
    /// Whether the surrounding float is a figure or a table.
    pub kind: FloatKind,
    /// Caption text following the `Figure N:` / `Table N:` prefix, if present on the page.
    pub caption: String,
    /// Optional numeric or roman identifier (e.g. `"3"` from `Figure 3:`).
    pub number: Option<String>,
}

/// Extracted PDF word window around a clicked or selected span for plain-PDF fallback matching.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordContext {
    /// Words used to locate the passage uniquely in `.tex` source.
    pub words: Vec<String>,
    /// Index inside `words` where the editor cursor should land (start of clicked/selected text).
    pub target_offset: usize,
    /// Nearest numbered section heading above the clicked position, if detected on the page.
    pub section_hint: Option<String>,
    /// Enclosing figure or table float context, if the clicked text belongs to a float.
    pub float_hint: Option<FloatHint>,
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
            float_hint: None,
        };
    }

    let words = group_words(chars);
    if words.is_empty() {
        return WordContext {
            words: Vec::new(),
            target_offset: 0,
            section_hint: None,
            float_hint: None,
        };
    }

    let center_word_idx = nearest_word_index(&words, char_idx);
    let win_start = center_word_idx.saturating_sub(1);
    let win_end = (center_word_idx + radius).min(words.len());
    let lines = reconstruct_visual_lines(chars);
    let float_hint = find_line_index_for_char(&lines, char_idx)
        .and_then(|line_idx| extract_float_hint(&lines, line_idx));
    WordContext {
        words: words[win_start..win_end]
            .iter()
            .map(|(_, _, w)| w.clone())
            .collect(),
        target_offset: center_word_idx - win_start,
        section_hint: extract_section_hint(chars, char_idx),
        float_hint,
    }
}

/// Reconstructed visual line in PDF bottom-left coordinates with layout cues for float detection.
struct VisualLine {
    text: String,
    start_idx: usize,
    end_idx: usize,
    y_mid: f32,
    height: f32,
    left: f32,
    right: f32,
    has_wide_gap: bool,
}

fn reconstruct_visual_lines(chars: &[PdfCharInfo]) -> Vec<VisualLine> {
    let mut lines: Vec<VisualLine> = Vec::new();
    let mut cur_text = String::new();
    let mut start_idx: Option<usize> = None;
    let mut end_idx = 0usize;
    let mut y_sum = 0.0f32;
    let mut y_count = 0usize;
    let mut max_h = 0.0f32;
    let mut left = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    let mut prev_y: Option<f32> = None;
    let mut prev_right: Option<f32> = None;
    let mut has_wide_gap = false;

    let flush = |lines: &mut Vec<VisualLine>,
                 cur_text: &mut String,
                 start_idx: &mut Option<usize>,
                 end_idx: usize,
                 y_sum: &mut f32,
                 y_count: &mut usize,
                 max_h: &mut f32,
                 left: &mut f32,
                 right: &mut f32,
                 has_wide_gap: &mut bool| {
        let trimmed = cur_text.trim();
        if !trimmed.is_empty()
            && let Some(s) = *start_idx
            && *y_count > 0
        {
            lines.push(VisualLine {
                text: trimmed.to_string(),
                start_idx: s,
                end_idx,
                y_mid: *y_sum / *y_count as f32,
                height: (*max_h).max(6.0),
                left: *left,
                right: *right,
                has_wide_gap: *has_wide_gap,
            });
        }
        cur_text.clear();
        *start_idx = None;
        *y_sum = 0.0;
        *y_count = 0;
        *max_h = 0.0;
        *left = f32::INFINITY;
        *right = f32::NEG_INFINITY;
        *has_wide_gap = false;
    };

    for (idx, c) in chars.iter().enumerate() {
        let y_mid = 0.5 * (c.rect.bottom + c.rect.top);
        let ch_h = (c.rect.top - c.rect.bottom).abs();
        let line_break = c.ch == '\n' || prev_y.is_some_and(|py| (y_mid - py).abs() > 4.0);
        if line_break {
            flush(
                &mut lines,
                &mut cur_text,
                &mut start_idx,
                end_idx,
                &mut y_sum,
                &mut y_count,
                &mut max_h,
                &mut left,
                &mut right,
                &mut has_wide_gap,
            );
            prev_right = None;
            prev_y = None;
        }
        if c.ch != '\n' && c.ch != '\r' {
            if !c.ch.is_whitespace() {
                if let Some(pr) = prev_right
                    && c.rect.left - pr > ch_h.max(8.0) * 1.4
                {
                    has_wide_gap = true;
                }
                left = left.min(c.rect.left);
                right = right.max(c.rect.right);
                prev_right = Some(c.rect.right);
            }
            if start_idx.is_none() {
                start_idx = Some(idx);
            }
            end_idx = idx;
            cur_text.push(c.ch);
            y_sum += y_mid;
            y_count += 1;
            max_h = max_h.max(ch_h);
            prev_y = Some(y_mid);
        }
    }
    flush(
        &mut lines,
        &mut cur_text,
        &mut start_idx,
        end_idx,
        &mut y_sum,
        &mut y_count,
        &mut max_h,
        &mut left,
        &mut right,
        &mut has_wide_gap,
    );
    lines
}

fn find_line_index_for_char(lines: &[VisualLine], char_idx: usize) -> Option<usize> {
    lines
        .iter()
        .position(|l| char_idx >= l.start_idx && char_idx <= l.end_idx)
        .or_else(|| {
            lines
                .iter()
                .enumerate()
                .min_by_key(|(_, l)| {
                    if char_idx < l.start_idx {
                        l.start_idx - char_idx
                    } else {
                        char_idx.saturating_sub(l.end_idx)
                    }
                })
                .map(|(i, _)| i)
        })
}

fn lines_horizontally_overlap(a: &VisualLine, b: &VisualLine) -> bool {
    let overlap = a.right.min(b.right) - a.left.max(b.left);
    if overlap > -12.0 {
        return true;
    }
    // Wide spanning caption/table header above a narrower label still aligns loosely.
    let a_w = (a.right - a.left).max(1.0);
    let b_w = (b.right - b.left).max(1.0);
    let a_mid = 0.5 * (a.left + a.right);
    let b_mid = 0.5 * (b.left + b.right);
    (a_mid - b_mid).abs() <= 0.5 * a_w.max(b_w)
}

fn is_prose_line(line: &VisualLine) -> bool {
    if line.has_wide_gap || parse_float_caption_prefix(&line.text).is_some() {
        return false;
    }
    if parse_numbered_heading_title(&line.text).is_some() {
        return false;
    }
    line.text.len() >= 55
}

/// Parses a `Figure N:` / `Fig. N.` / `Table N:` / `Tab. N.` / `TABLE I` caption prefix.
///
/// Requires a caption delimiter (`:`, `.`, `—`, `–`, `-`) or end-of-line after the number
/// so prose references like `"Figure 3 shows..."` are never misclassified as captions.
pub fn parse_float_caption_prefix(line: &str) -> Option<(FloatKind, Option<String>, String)> {
    let trimmed = line.trim();
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let kw = parts.next()?.trim_end_matches('.');
    let kind = match kw.to_ascii_lowercase().as_str() {
        "figure" | "fig" => FloatKind::Figure,
        "table" | "tab" => FloatKind::Table,
        _ => return None,
    };

    let after_kw = parts.next()?.trim_start();
    let mut rest_parts = after_kw.splitn(2, char::is_whitespace);
    let num_tok = rest_parts.next()?;
    let tail = rest_parts.next().unwrap_or("").trim();

    let (num_raw, delim_in_tok) =
        if let Some(stripped) = num_tok.strip_suffix([':', '.', '—', '–', '-']) {
            (stripped, true)
        } else {
            (num_tok, false)
        };

    let is_valid_id = !num_raw.is_empty()
        && (num_raw.split('.').all(|seg| {
            !seg.is_empty()
                && seg.chars().all(|c| c.is_ascii_alphanumeric())
                && seg.chars().any(|c| c.is_ascii_digit())
        }) || (num_raw.len() <= 5
            && num_raw
                .chars()
                .all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C'))));

    if !is_valid_id {
        return None;
    }

    let (has_delim, caption_tail) = if delim_in_tok {
        (true, tail)
    } else if let Some(after_delim) = tail.strip_prefix([':', '.', '—', '–', '-']) {
        (true, after_delim.trim())
    } else {
        (false, "")
    };

    // Require a delimiter or standalone IEEE-style header (`TABLE I` / `Figure 3`).
    if !has_delim && !tail.is_empty() {
        return None;
    }

    Some((kind, Some(num_raw.to_string()), caption_tail.to_string()))
}

fn build_float_hint_from_caption_line(lines: &[VisualLine], cap_idx: usize) -> Option<FloatHint> {
    let (kind, number, mut caption) = parse_float_caption_prefix(&lines[cap_idx].text)?;

    // Gather tightly spaced continuation lines for wrapped captions (or IEEE title line after `TABLE I`).
    let mut prev = &lines[cap_idx];
    let allow_first_gap = if caption.is_empty() { 2.6 } else { 1.75 };
    for (step, next) in lines[cap_idx + 1..].iter().take(5).enumerate() {
        if parse_float_caption_prefix(&next.text).is_some()
            || parse_numbered_heading_title(&next.text).is_some()
            || next.has_wide_gap
        {
            break;
        }
        let dy = (prev.y_mid - next.y_mid).abs();
        let max_dy = prev.height.max(next.height) * if step == 0 { allow_first_gap } else { 1.65 };
        if dy > max_dy || !lines_horizontally_overlap(prev, next) {
            break;
        }
        if !caption.is_empty() {
            caption.push(' ');
        }
        caption.push_str(next.text.trim());
        prev = next;
    }

    Some(FloatHint {
        kind,
        caption,
        number,
    })
}

fn extract_float_hint(lines: &[VisualLine], clicked_idx: usize) -> Option<FloatHint> {
    let clicked = lines.get(clicked_idx)?;

    // 1. Clicked directly on a `Figure N:` / `Table N:` caption line.
    if parse_float_caption_prefix(&clicked.text).is_some() {
        return build_float_hint_from_caption_line(lines, clicked_idx);
    }

    // 2. Clicked on a wrapped continuation line of a caption right above.
    {
        let mut cur_idx = clicked_idx;
        let mut steps = 0usize;
        while cur_idx > 0 && steps < 5 {
            let cur = &lines[cur_idx];
            let prev = &lines[cur_idx - 1];
            let dy = (prev.y_mid - cur.y_mid).abs();
            let max_dy = prev.height.max(cur.height) * 1.75;
            if dy > max_dy || !lines_horizontally_overlap(prev, cur) {
                break;
            }
            if parse_float_caption_prefix(&prev.text).is_some() {
                return build_float_hint_from_caption_line(lines, cur_idx - 1);
            }
            if parse_numbered_heading_title(&prev.text).is_some() || prev.has_wide_gap {
                break;
            }
            cur_idx -= 1;
            steps += 1;
        }
    }

    // 3. Do not treat full-width body prose paragraphs as float contents.
    if is_prose_line(clicked) {
        return None;
    }

    // 4. Clicked inside a table body (caption above) or figure body (caption below).
    let max_scan = 25usize;

    // Search backwards for a `Table N:` / `Figure N:` caption above the float body.
    {
        let mut cur_idx = clicked_idx;
        let mut steps = 0usize;
        while cur_idx > 0 && steps < max_scan {
            let cur = &lines[cur_idx];
            let prev = &lines[cur_idx - 1];
            let dy = (prev.y_mid - cur.y_mid).abs();
            if dy > 36.0 && !lines_horizontally_overlap(prev, cur) {
                break;
            }
            if parse_float_caption_prefix(&prev.text).is_some() {
                return build_float_hint_from_caption_line(lines, cur_idx - 1);
            }
            if parse_numbered_heading_title(&prev.text).is_some() || is_prose_line(prev) {
                break;
            }
            cur_idx -= 1;
            steps += 1;
        }
    }

    // Search forwards for a `Figure N:` / `Table N:` caption below the float body.
    {
        let mut cur_idx = clicked_idx;
        let mut steps = 0usize;
        while cur_idx + 1 < lines.len() && steps < max_scan {
            let cur = &lines[cur_idx];
            let next = &lines[cur_idx + 1];
            let dy = (cur.y_mid - next.y_mid).abs();
            if dy > 48.0 && !lines_horizontally_overlap(cur, next) {
                break;
            }
            if parse_float_caption_prefix(&next.text).is_some() {
                return build_float_hint_from_caption_line(lines, cur_idx + 1);
            }
            if parse_numbered_heading_title(&next.text).is_some() || is_prose_line(next) {
                break;
            }
            cur_idx += 1;
            steps += 1;
        }
    }

    None
}

/// Scans backwards from `char_idx` across reconstructed visual lines in `chars` to find the
/// nearest numbered section/subsection heading (e.g., `3.2 System Design` -> `"System Design"`).
pub fn extract_section_hint(chars: &[PdfCharInfo], char_idx: usize) -> Option<String> {
    if chars.is_empty() {
        return None;
    }
    let end = (char_idx + 1).min(chars.len());
    let lines = reconstruct_visual_lines(&chars[..end]);

    for line in lines.iter().rev() {
        if line.has_wide_gap {
            continue;
        }
        if let Some(title) = parse_numbered_heading_title(&line.text) {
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
    let raw_prefix = parts.next()?;
    let has_dot = raw_prefix.ends_with('.');
    let prefix = raw_prefix.trim_end_matches('.');
    let rest = parts.next()?.trim();
    if rest.is_empty() || !rest.chars().any(char::is_alphabetic) {
        return None;
    }

    let is_arabic = !prefix.is_empty()
        && prefix
            .split('.')
            .all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_digit()));
    // Require a trailing period for single-letter/Roman prefixes so prose like "A cache ..."
    // or "I evaluated ..." is never misclassified as a section heading.
    let is_roman = has_dot
        && !prefix.is_empty()
        && prefix.len() <= 5
        && prefix
            .chars()
            .all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C'));
    let is_alpha = has_dot && prefix.len() == 1 && prefix.chars().all(|c| c.is_ascii_uppercase());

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

    fn make_line_chars(text: &str, y_top: f32) -> Vec<PdfCharInfo> {
        let mut x = 72.0f32;
        text.chars()
            .map(|ch| {
                let w = if ch == ' ' { 4.0 } else { 6.0 };
                let rect = crate::pdf::transform::PdfBox {
                    left: x,
                    bottom: y_top - 10.0,
                    right: x + w,
                    top: y_top,
                };
                x += w;
                PdfCharInfo { ch, rect }
            })
            .collect()
    }

    fn push_line(out: &mut Vec<PdfCharInfo>, text: &str, y_top: f32) -> usize {
        let start = out.len();
        out.extend(make_line_chars(text, y_top));
        out.push(PdfCharInfo {
            ch: '\n',
            rect: crate::pdf::transform::PdfBox {
                left: 0.0,
                bottom: y_top - 10.0,
                right: 0.0,
                top: y_top,
            },
        });
        start
    }

    #[test]
    fn word_context_extracts_figure_and_table_float_hints() {
        // Figure diagram text above caption, wrapped caption, and prose below.
        let mut chars = Vec::new();
        let diag_start = push_line(&mut chars, "Cache Layer", 700.0);
        let cap_start = push_line(&mut chars, "Figure 2: Overview of the LocalLeaf", 670.0);
        let wrap_start = push_line(&mut chars, "adaptive caching architecture.", 658.0);
        let prose_start = push_line(
            &mut chars,
            "As shown in Figure 2, LocalLeaf reduces latency significantly across all tested workloads.",
            620.0,
        );

        let diag_ctx = word_context_at(&chars, diag_start + 1, 4);
        assert_eq!(
            diag_ctx.float_hint,
            Some(FloatHint {
                kind: FloatKind::Figure,
                caption: "Overview of the LocalLeaf adaptive caching architecture.".into(),
                number: Some("2".into()),
            })
        );

        let cap_ctx = word_context_at(&chars, cap_start + 12, 4);
        assert_eq!(cap_ctx.float_hint, diag_ctx.float_hint);

        let wrap_ctx = word_context_at(&chars, wrap_start + 2, 4);
        assert_eq!(wrap_ctx.float_hint, diag_ctx.float_hint);

        let prose_ctx = word_context_at(&chars, prose_start + 25, 4);
        assert_eq!(prose_ctx.float_hint, None);

        // Table caption above tabular row.
        let mut tchars = Vec::new();
        push_line(
            &mut tchars,
            "Table 1: Latency comparison across workloads.",
            700.0,
        );
        let cell_start = push_line(&mut tchars, "LocalLeaf     12.4     28.1", 684.0);
        let cell_ctx = word_context_at(&tchars, cell_start + 2, 4);
        assert_eq!(
            cell_ctx.float_hint,
            Some(FloatHint {
                kind: FloatKind::Table,
                caption: "Latency comparison across workloads.".into(),
                number: Some("1".into()),
            })
        );
    }

    #[test]
    fn parse_float_caption_prefix_rejects_prose_mentions() {
        assert_eq!(
            parse_float_caption_prefix("Figure 3 shows lower latency."),
            None
        );
        assert_eq!(
            parse_float_caption_prefix("Table 2 compares systems."),
            None
        );
        assert_eq!(
            parse_float_caption_prefix("Fig. 3. System architecture."),
            Some((
                FloatKind::Figure,
                Some("3".into()),
                "System architecture.".into(),
            ))
        );
        assert_eq!(
            parse_float_caption_prefix("TABLE II"),
            Some((FloatKind::Table, Some("II".into()), String::new()))
        );
    }
}
