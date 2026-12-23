//! Read-only adjacent paragraph extractor (`grep_para`) for the restricted AI index agent.
//!
//! Operates strictly on the in-memory editor snapshot, strips all LaTeX `%` comments
//! (reusing [`crate::autocomplete::latex_index::is_escaped_byte`]), and stops paragraph
//! boundaries at blank lines as well as LaTeX structural commands (`\section`, `\subsection`,
//! `\begin{...}`, `\end{...}`, etc.).

use super::ToolSpec;
use crate::autocomplete::latex_index::is_escaped_byte;
use serde_json::{Value, json};

const MAX_PARAGRAPH_CHARS: usize = 2400;

/// Canonical section headers shared by `grep_para` formatting and response diff parsing.
pub const PREV_HEADER: &str = "[Previous Paragraph]";
pub const NEXT_HEADER: &str = "[Next Paragraph]";
pub const NONE_SENTINEL: &str = "(none in current section)";

/// Unified [`ToolSpec`] for the read-only executable `grep_para` context tool.
pub const GREP_PARA_TOOL: ToolSpec = ToolSpec {
    name: "grep_para",
    label: "Paragraph Context",
    tooltip: "Reads adjacent non-comment paragraphs around the selected LaTeX text.",
    description: "Retrieve the immediately preceding and/or following non-comment paragraph surrounding the selected LaTeX text.",
    guideline: "Call when surrounding paragraphs help verify transitions, pronouns, terminology, or logical flow around a selection.",
    followup_prompt: "Use the retrieved adjacent paragraph(s) to verify transitions, pronoun references, terminology, and logical flow. Do not re-fetch the same direction; proceed to answer the user's request.",
    has_executor: true,
    stateless_by_default: false,
    requires_selection: true,
    schema_fn: grep_para_tool_schema,
};

/// Direction requested by the agent when calling `grep_para`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParaDirection {
    Prev,
    Next,
    Both,
}

impl ParaDirection {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "prev" | "previous" | "before" => Some(Self::Prev),
            "next" | "after" => Some(Self::Next),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Prev => "prev",
            Self::Next => "next",
            Self::Both => "both",
        }
    }
}

/// Comment-stripped adjacent paragraphs around a selected span.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrepParaResult {
    pub prev: Option<String>,
    pub next: Option<String>,
}

impl GrepParaResult {
    /// Formats retrieved paragraphs using canonical headers consumed by both the model
    /// and [`parse_grep_para_sections`].
    pub fn format_sections(&self, direction: ParaDirection) -> String {
        let mut sections = Vec::new();
        if matches!(direction, ParaDirection::Prev | ParaDirection::Both) {
            let body = self.prev.as_deref().unwrap_or(NONE_SENTINEL);
            sections.push(format!("{}\n{}", PREV_HEADER, body));
        }
        if matches!(direction, ParaDirection::Next | ParaDirection::Both) {
            let body = self.next.as_deref().unwrap_or(NONE_SENTINEL);
            sections.push(format!("{}\n{}", NEXT_HEADER, body));
        }
        sections.join("\n\n")
    }
}

/// Extracts non-empty `[Previous Paragraph]` and `[Next Paragraph]` sections from
/// formatted `grep_para` tool output, skipping [`NONE_SENTINEL`] placeholders.
pub fn parse_grep_para_sections(detail: &str) -> Vec<(&'static str, &str)> {
    let mut out = Vec::new();
    let markers = [
        (PREV_HEADER, "Previous Paragraph"),
        (NEXT_HEADER, "Next Paragraph"),
    ];
    for (header, label) in markers {
        if let Some(pos) = detail.find(header) {
            let after = detail[pos + header.len()..].trim_start_matches(['\r', '\n']);
            let next_prev = after.find(&format!("\n{}", PREV_HEADER));
            let next_next = after.find(&format!("\n{}", NEXT_HEADER));
            let end = next_prev.into_iter().chain(next_next).min().unwrap_or(after.len());
            let body = after[..end].trim();
            if !body.is_empty() && !body.starts_with(NONE_SENTINEL) {
                out.push((label, body));
            }
        }
    }
    out
}

/// Ollama tool schema describing `grep_para`.
pub fn grep_para_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "grep_para",
            "description": "Retrieve the immediately preceding and/or following non-comment paragraph surrounding the selected LaTeX text for reasoning about transitions, pronouns, terminology, and flow.",
            "parameters": {
                "type": "object",
                "properties": {
                    "direction": {
                        "type": "string",
                        "enum": ["prev", "next", "both"],
                        "description": "Which adjacent paragraph(s) to retrieve."
                    }
                },
                "required": ["direction"]
            }
        }
    })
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

/// Returns `true` when a comment-stripped line is a LaTeX structural boundary.
fn is_structural_line(trimmed: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "\\part",
        "\\chapter",
        "\\section",
        "\\subsection",
        "\\subsubsection",
        "\\paragraph",
        "\\subparagraph",
        "\\begin{",
        "\\end{",
    ];
    PREFIXES.iter().any(|p| {
        let Some(rest) = trimmed.strip_prefix(p) else {
            return false;
        };
        if p.ends_with('{') {
            return true;
        }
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

/// Extracts the previous and/or next non-comment paragraph around `[start_char..end_char]`.
///
/// Full-line comments (`% this is comment`) and inline trailing comments are excluded,
/// and paragraph collection stops at blank lines or structural LaTeX commands.
pub fn grep_para(
    snapshot: &str,
    start_char: usize,
    end_char: usize,
    direction: ParaDirection,
) -> GrepParaResult {
    if snapshot.is_empty() {
        return GrepParaResult::default();
    }

    let raw_lines: Vec<&str> = snapshot.split_inclusive('\n').collect();
    if raw_lines.is_empty() {
        return GrepParaResult::default();
    }

    let cleaned: Vec<&str> = raw_lines
        .iter()
        .map(|l| strip_line_comment(l.trim_end_matches(['\r', '\n'])))
        .collect();
    // Distinguish full-line `%` comments (ignored/joined across) from true blank lines (paragraph breaks).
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

    let prev = if matches!(direction, ParaDirection::Prev | ParaDirection::Both) {
        // Expand to the start of the selected paragraph first, stopping at blank/structural lines.
        let mut cur_para_start = sel_start_line;
        while cur_para_start > 0
            && !is_boundary_line(
                cleaned[cur_para_start - 1],
                comment_only[cur_para_start - 1],
            )
        {
            cur_para_start -= 1;
        }
        // Walk past blank lines and comments; stop immediately if a structural line blocks us.
        let mut idx = cur_para_start;
        let mut blocked = false;
        while idx > 0 {
            let line = cleaned[idx - 1].trim();
            if line.is_empty() {
                idx -= 1;
                continue;
            }
            if is_structural_line(line) {
                blocked = true;
            }
            break;
        }
        if blocked || idx == 0 {
            None
        } else {
            let prev_end = idx - 1;
            let mut prev_start = prev_end;
            while prev_start > 0
                && !is_boundary_line(cleaned[prev_start - 1], comment_only[prev_start - 1])
            {
                prev_start -= 1;
            }
            extract_paragraph_range(&cleaned, prev_start, prev_end)
        }
    } else {
        None
    };

    let next = if matches!(direction, ParaDirection::Next | ParaDirection::Both) {
        // Expand to the end of the selected paragraph first, stopping at blank/structural lines.
        let mut cur_para_end = sel_end_line;
        while cur_para_end + 1 < cleaned.len()
            && !is_boundary_line(cleaned[cur_para_end + 1], comment_only[cur_para_end + 1])
        {
            cur_para_end += 1;
        }
        // Walk past blank lines and comments; stop immediately if a structural line blocks us.
        let mut idx = cur_para_end + 1;
        let mut blocked = false;
        while idx < cleaned.len() {
            let line = cleaned[idx].trim();
            if line.is_empty() {
                idx += 1;
                continue;
            }
            if is_structural_line(line) {
                blocked = true;
            }
            break;
        }
        if blocked || idx >= cleaned.len() {
            None
        } else {
            let next_start = idx;
            let mut next_end = next_start;
            while next_end + 1 < cleaned.len()
                && !is_boundary_line(cleaned[next_end + 1], comment_only[next_end + 1])
            {
                next_end += 1;
            }
            extract_paragraph_range(&cleaned, next_start, next_end)
        }
    } else {
        None
    };

    GrepParaResult { prev, next }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grep_para_strips_comments_and_stops_at_structural_lines() {
        let doc = "\
\\section{Intro}
% ignored heading comment
Previous paragraph line 1 % inline comment
with 50\\% speedup.

% this is comment
Selected sentence here. % trailing comment

% another comment
Next paragraph starts here.
\\subsection{Details}
Should not cross subsection boundary.
";
        let sel_start = doc.find("Selected sentence").unwrap();
        let sel_end = sel_start + "Selected sentence here.".len();
        let res = grep_para(doc, sel_start, sel_end, ParaDirection::Both);
        assert_eq!(
            res.prev.as_deref(),
            Some("Previous paragraph line 1\nwith 50\\% speedup.")
        );
        assert_eq!(res.next.as_deref(), Some("Next paragraph starts here."));

        // Selecting in the next paragraph must stop at `\subsection{Details}` going forward.
        let next_start = doc.find("Next paragraph").unwrap();
        let next_end = next_start + "Next paragraph starts here.".len();
        let res_next = grep_para(doc, next_start, next_end, ParaDirection::Next);
        assert_eq!(res_next.next, None);
    }

    #[test]
    fn grep_para_stops_at_begin_and_end_environments() {
        let doc = "\
\\begin{figure}
caption inside figure
\\end{figure}
Main text paragraph.
\\begin{table}
inside table
\\end{table}
";
        let start = doc.find("Main text").unwrap();
        let end = start + "Main text paragraph.".len();
        let res = grep_para(doc, start, end, ParaDirection::Both);
        assert_eq!(res.prev, None);
        assert_eq!(res.next, None);
    }

    #[test]
    fn grep_para_joins_across_full_line_comments() {
        let doc = "Line A\n% Comment B\nLine C\n\nSelected line.\n";
        let start = doc.find("Selected").unwrap();
        let end = start + "Selected line.".len();
        let res = grep_para(doc, start, end, ParaDirection::Prev);
        assert_eq!(res.prev.as_deref(), Some("Line A\nLine C"));
    }

    #[test]
    fn format_and_parse_sections_round_trip_and_skip_sentinel() {
        let res = GrepParaResult {
            prev: Some("Prev text.".into()),
            next: None,
        };
        let formatted = res.format_sections(ParaDirection::Both);
        let parsed = parse_grep_para_sections(&formatted);
        assert_eq!(parsed, vec![("Previous Paragraph", "Prev text.")]);
    }
}
