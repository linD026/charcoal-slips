//! Read-only global paragraph indexer and ID-based extractor (`grep_para`).
//!
//! Operates strictly on the in-memory editor snapshot, strips all LaTeX `%` comments
//! (reusing [`crate::autocomplete::latex_index::is_escaped_byte`]), joins across
//! full-line comments transparently, and splits paragraphs on true blank lines and
//! LaTeX structural commands (`\section`, `\subsection`, `\begin{...}`, `\end{...}`).

use super::ToolSpec;
use crate::autocomplete::latex_index::is_escaped_byte;
use serde_json::{Value, json};

const MAX_PARAGRAPH_CHARS: usize = 2400;
/// Maximum characters shown in the UI hover preview for each indexed `[P#]` entry.
pub const PREVIEW_MAX_CHARS: usize = 120;
/// Canonical prefix used in formatted `grep_para` outputs and parsed by `src/ai/response.rs`.
pub const PARAGRAPH_HEADER_PREFIX: &str = "[Paragraph ";

/// Unified [`ToolSpec`] for fetching full comment-stripped paragraphs by ID (`P1`, `P2`, ...).
pub const GREP_PARA_TOOL: ToolSpec = ToolSpec {
    name: "grep_para",
    label: "Paragraph Fetch",
    tooltip: "Fetches full non-comment text for specific paragraph IDs returned by list_paras.",
    description: "Retrieve the full non-comment LaTeX text for one or more paragraph IDs (e.g., [\"P4\", \"P5\"]) listed by `list_paras`.",
    guideline: "Call `list_paras` first to see numbered paragraphs and the `[SELECTED]` or `[CURSOR]` marker, then call `grep_para` with the exact `ids` you need (e.g., [\"P4\", \"P5\"] for previous + current).",
    followup_prompt: "Use the retrieved paragraph(s) to reason about transitions, pronouns, terminology, grammar, or logical flow. Do not re-fetch the same paragraph IDs; proceed to the next step or final response.",
    has_executor: true,
    stateless_by_default: false,
    requires_selection: false,
    scope: super::ToolScope::Both,
    schema_fn: grep_para_tool_schema,
};

/// How the active editor caret/selection relates to an [`IndexedParagraph`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParaFocus {
    #[default]
    None,
    /// Active highlighted selection overlaps this paragraph.
    Selected,
    /// Unselected caret rests inside this paragraph.
    Cursor,
}

/// One comment-stripped prose paragraph discovered in top-to-bottom document order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedParagraph {
    /// 1-based paragraph number (`1`, `2`, ...).
    pub number: usize,
    /// Stable ID string (`"P1"`, `"P2"`, ...).
    pub id: String,
    /// Nearest enclosing section/subsection heading title (or `"Document"` if none precedes it).
    pub section: String,
    /// 1-indexed inclusive starting line number in the editor snapshot.
    pub start_line: usize,
    /// 1-indexed inclusive ending line number in the editor snapshot.
    pub end_line: usize,
    /// Cleaned paragraph text with `%` comments stripped and capped at [`MAX_PARAGRAPH_CHARS`].
    pub text: String,
    /// Marks whether this paragraph contains the active selection or cursor.
    pub focus: ParaFocus,
}

impl IndexedParagraph {
    /// Compact index line sent to the model (e.g., `"[P5] (Method, L22-L26) [SELECTED]"` or `"[CURSOR]"`).
    pub fn index_line(&self) -> String {
        let range = if self.start_line == self.end_line {
            format!("L{}", self.start_line)
        } else {
            format!("L{}-L{}", self.start_line, self.end_line)
        };
        match self.focus {
            ParaFocus::Selected => {
                format!("[{}] ({}, {}) [SELECTED]", self.id, self.section, range)
            }
            ParaFocus::Cursor => format!("[{}] ({}, {}) [CURSOR]", self.id, self.section, range),
            ParaFocus::None => format!("[{}] ({}, {})", self.id, self.section, range),
        }
    }

    /// Returns the first `max_chars` characters of single-line text for UI hover previews.
    pub fn preview(&self, max_chars: usize) -> String {
        let single_line = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if single_line.chars().count() <= max_chars {
            single_line
        } else {
            let mut out: String = single_line.chars().take(max_chars).collect();
            out.push('…');
            out
        }
    }

    /// Formats this paragraph with the canonical header consumed by [`parse_grep_para_sections`].
    pub fn format_block(&self) -> String {
        format!("{}{}]\n{}", PARAGRAPH_HEADER_PREFIX, self.id, self.text)
    }
}

/// Ollama tool schema describing ID-based `grep_para`.
pub fn grep_para_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "grep_para",
            "description": GREP_PARA_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {
                    "ids": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Paragraph IDs from `list_paras` to fetch (e.g., [\"P4\", \"P5\"])."
                    }
                },
                "required": ["ids"]
            }
        }
    })
}

/// Parses a paragraph ID string like `"P4"`, `"p4"`, or `"4"` into its 1-based number.
pub fn parse_para_id(raw: &str) -> Option<usize> {
    let trimmed = raw.trim();
    let digits = trimmed
        .strip_prefix('P')
        .or_else(|| trimmed.strip_prefix('p'))
        .unwrap_or(trimmed);
    let num: usize = digits.parse().ok()?;
    (num > 0).then_some(num)
}

/// Cap paragraph IDs fetched in a single `grep_para` call to avoid pinning huge tool outputs.
const MAX_GREP_PARA_IDS: usize = 32;

/// Extracts paragraph IDs from a JSON `ids` array (accepting strings like `"P4"` or integers like `4`).
pub fn parse_para_ids_arg(args: &Value) -> Vec<usize> {
    let Some(arr) = args.get("ids").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        if out.len() >= MAX_GREP_PARA_IDS {
            break;
        }
        let parsed = if let Some(s) = item.as_str() {
            parse_para_id(s)
        } else if let Some(n) = item.as_u64() {
            usize::try_from(n).ok().filter(|&v| v > 0)
        } else {
            None
        };
        if let Some(num) = parsed
            && !out.contains(&num)
        {
            out.push(num);
        }
    }
    out
}

/// Parses `[Paragraph P#]` blocks from formatted `grep_para` output so `src/ai/response.rs`
/// can match `Improved Text:` diffs against the actual retrieved paragraph(s).
pub fn parse_grep_para_sections(detail: &str) -> Vec<(String, &str)> {
    let mut out = Vec::new();
    let mut search_from = 0usize;

    while let Some(rel) = detail[search_from..].find(PARAGRAPH_HEADER_PREFIX) {
        let hdr_start = search_from + rel;
        let id_start = hdr_start + PARAGRAPH_HEADER_PREFIX.len();
        let Some(rel_close) = detail[id_start..].find(']') else {
            break;
        };
        let id_end = id_start + rel_close;
        let id = detail[id_start..id_end].trim();
        let body_start = detail[id_end + 1..]
            .find('\n')
            .map(|i| id_end + 1 + i + 1)
            .unwrap_or(detail.len());
        const NEXT_HEADER: &str = "\n[Paragraph ";
        let body_end = detail[body_start..]
            .find(NEXT_HEADER)
            .map(|i| body_start + i)
            .unwrap_or(detail.len());
        let body = detail[body_start..body_end].trim();
        let is_placeholder = body == "(already fetched)" || body.starts_with("(not found;");
        if !id.is_empty() && !body.is_empty() && !is_placeholder {
            out.push((format!("Paragraph {}", id), body));
        }
        search_from = body_end;
    }
    out
}

/// Strips unescaped `% ...` LaTeX comments from a single line.
fn strip_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'%' && !is_escaped_byte(bytes, idx) {
            return &line[..idx];
        }
    }
    line
}

const SECTION_HEADINGS: &[&str] = &[
    "\\part",
    "\\chapter",
    "\\section",
    "\\subsection",
    "\\subsubsection",
    "\\paragraph",
    "\\subparagraph",
];

/// Returns `Some(title)` when a line starts a sectioning command (`\section{Title}`, etc.),
/// handling optional `[short]` titles and nested braces cleanly.
fn parse_section_heading(trimmed: &str) -> Option<String> {
    for prefix in SECTION_HEADINGS {
        let Some(rest) = trimmed.strip_prefix(prefix) else {
            continue;
        };
        let mut rest = rest.strip_prefix('*').unwrap_or(rest).trim_start();
        if rest.starts_with('[')
            && let Some(close) = rest.find(']')
        {
            rest = rest[close + 1..].trim_start();
        }
        let Some(after_brace) = rest.strip_prefix('{') else {
            continue;
        };
        let mut depth = 1usize;
        let mut end = None;
        for (i, ch) in after_brace.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let title = end.map_or(after_brace, |e| &after_brace[..e]).trim();
        if !title.is_empty() {
            return Some(title.to_string());
        }
    }
    None
}

/// Returns `true` when a comment-stripped line is a LaTeX structural boundary.
fn is_structural_line(trimmed: &str) -> bool {
    if trimmed.starts_with("\\begin{") || trimmed.starts_with("\\end{") {
        return true;
    }
    SECTION_HEADINGS.iter().any(|p| {
        let Some(rest) = trimmed.strip_prefix(p) else {
            return false;
        };
        rest.is_empty() || matches!(rest.chars().next(), Some('*' | '{' | '[' | ' ' | '\t'))
    })
}

/// Returns `true` when a line is a true blank line or structural boundary separating paragraphs.
/// Full-line comments (`% ...`) are NOT boundaries: they are stripped and skipped transparently.
fn is_boundary_line(cleaned: &str, is_comment_only: bool) -> bool {
    if is_comment_only {
        return false;
    }
    let trimmed = cleaned.trim();
    trimmed.is_empty() || is_structural_line(trimmed)
}

fn char_to_line_index(lines: &[&str], char_idx: usize) -> usize {
    let mut acc = 0usize;
    for (idx, line) in lines.iter().enumerate() {
        let len = line.chars().count();
        if char_idx < acc + len {
            return idx;
        }
        acc += len;
    }
    lines.len().saturating_sub(1)
}

fn cap_chars(text: String) -> String {
    if text.chars().count() <= MAX_PARAGRAPH_CHARS {
        text
    } else {
        let mut out: String = text.chars().take(MAX_PARAGRAPH_CHARS).collect();
        out.push('…');
        out
    }
}

fn extract_paragraph_range(cleaned_lines: &[&str], start: usize, end: usize) -> Option<String> {
    let mut kept = Vec::new();
    for line in &cleaned_lines[start..=end] {
        let t = line.trim();
        if !t.is_empty() {
            kept.push(t);
        }
    }
    if kept.is_empty() {
        None
    } else {
        Some(cap_chars(kept.join("\n")))
    }
}

/// Indexes all non-empty, comment-stripped prose paragraphs in `snapshot` from top to bottom.
///
/// Marks any paragraph overlapping `[start_char..end_char]` with [`ParaFocus::Selected`] when
/// `is_selection` is `true`, or [`ParaFocus::Cursor`] when no text is highlighted.
/// Full-line `%` comments are joined across transparently; structural commands (`\section`,
/// `\begin{...}`, `\end{...}`) and true blank lines split paragraphs and update `section`.
pub fn index_paragraphs(
    snapshot: &str,
    start_char: usize,
    end_char: usize,
    is_selection: bool,
) -> Vec<IndexedParagraph> {
    if snapshot.is_empty() {
        return Vec::new();
    }

    let raw_lines: Vec<&str> = snapshot.split_inclusive('\n').collect();
    if raw_lines.is_empty() {
        return Vec::new();
    }

    let cleaned: Vec<&str> = raw_lines
        .iter()
        .map(|l| strip_line_comment(l.trim_end_matches(['\r', '\n'])))
        .collect();
    let comment_only: Vec<bool> = raw_lines
        .iter()
        .zip(cleaned.iter())
        .map(|(raw, clean)| {
            !raw.trim_end_matches(['\r', '\n']).trim().is_empty() && clean.trim().is_empty()
        })
        .collect();

    let sel_start_line = char_to_line_index(&raw_lines, start_char);
    let sel_end_char = end_char.saturating_sub(1).max(start_char);
    let sel_end_line = char_to_line_index(&raw_lines, sel_end_char);

    let mut result = Vec::new();
    let mut current_section = "Document".to_string();
    let mut idx = 0usize;

    while idx < cleaned.len() {
        if comment_only[idx] {
            idx += 1;
            continue;
        }
        let trimmed = cleaned[idx].trim();
        if trimmed.is_empty() {
            idx += 1;
            continue;
        }
        if is_structural_line(trimmed) {
            if let Some(title) = parse_section_heading(trimmed) {
                current_section = title;
            }
            idx += 1;
            continue;
        }

        // Collect one contiguous paragraph until the next blank/structural boundary.
        let p_start = idx;
        let mut p_end = idx;
        let mut last_content_line = idx;
        idx += 1;
        while idx < cleaned.len() && !is_boundary_line(cleaned[idx], comment_only[idx]) {
            p_end = idx;
            if !comment_only[idx] && !cleaned[idx].trim().is_empty() {
                last_content_line = idx;
            }
            idx += 1;
        }

        if let Some(text) = extract_paragraph_range(&cleaned, p_start, p_end) {
            let number = result.len() + 1;
            let overlaps = p_start <= sel_end_line && last_content_line >= sel_start_line;
            let focus = if overlaps {
                if is_selection {
                    ParaFocus::Selected
                } else {
                    ParaFocus::Cursor
                }
            } else {
                ParaFocus::None
            };
            result.push(IndexedParagraph {
                number,
                id: format!("P{}", number),
                section: current_section.clone(),
                start_line: p_start + 1,
                end_line: last_content_line + 1,
                text,
                focus,
            });
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_paragraphs_top_to_bottom_joining_across_comments() {
        let doc = "\
\\section{Intro}
% ignored heading comment
Line A % inline comment
% full-line comment inside para 1
Line C with 50\\% speedup.

% comment between paragraphs
Second paragraph here.

\\subsection{Details}
Third paragraph.
\\begin{figure}
caption inside figure
\\end{figure}
Fourth paragraph.
";
        let sel_start = doc.find("Second paragraph").unwrap();
        let sel_end = sel_start + "Second paragraph here.".len();
        let paras = index_paragraphs(doc, sel_start, sel_end, true);

        // Paragraphs: P1 (Intro), P2 (Intro, selected), P3 (Details), P4 (figure body), P5 (Details).
        assert!(paras.len() >= 4);
        assert_eq!(paras[0].id, "P1");
        assert_eq!(paras[0].section, "Intro");
        assert_eq!(paras[0].text, "Line A\nLine C with 50\\% speedup.");
        assert_eq!(paras[0].focus, ParaFocus::None);

        assert_eq!(paras[1].id, "P2");
        assert_eq!(paras[1].focus, ParaFocus::Selected);
        assert!(paras[1].index_line().contains("[SELECTED]"));
        assert_eq!(paras[2].section, "Details");

        let cursor_paras = index_paragraphs(doc, sel_start, sel_start, false);
        assert_eq!(cursor_paras[1].focus, ParaFocus::Cursor);
        assert!(cursor_paras[1].index_line().contains("[CURSOR]"));
    }

    #[test]
    fn parses_para_ids_and_round_trips_formatted_sections() {
        assert_eq!(parse_para_id("P4"), Some(4));
        assert_eq!(parse_para_id("p12"), Some(12));
        assert_eq!(parse_para_id("7"), Some(7));
        assert_eq!(parse_para_id("0"), None);
        assert_eq!(parse_para_id("bad"), None);

        let args = json!({ "ids": ["P4", "p5", 4, 6] });
        assert_eq!(parse_para_ids_arg(&args), vec![4, 5, 6]);

        let p4 = IndexedParagraph {
            number: 4,
            id: "P4".into(),
            section: "Intro".into(),
            start_line: 10,
            end_line: 12,
            text: "Fourth paragraph text.".into(),
            focus: ParaFocus::None,
        };
        let p5 = IndexedParagraph {
            number: 5,
            id: "P5".into(),
            section: "Intro".into(),
            start_line: 14,
            end_line: 16,
            text: "Fifth paragraph text.".into(),
            focus: ParaFocus::Selected,
        };
        let formatted = format!("{}\n\n{}", p4.format_block(), p5.format_block());
        let parsed = parse_grep_para_sections(&formatted);
        assert_eq!(
            parsed,
            vec![
                ("Paragraph P4".to_string(), "Fourth paragraph text."),
                ("Paragraph P5".to_string(), "Fifth paragraph text."),
            ]
        );

        let many: Vec<usize> = (1..=60).collect();
        let capped = parse_para_ids_arg(&json!({ "ids": many }));
        assert_eq!(capped.len(), MAX_GREP_PARA_IDS);
        assert_eq!(capped[0], 1);
        assert_eq!(*capped.last().unwrap(), MAX_GREP_PARA_IDS);
    }
}
