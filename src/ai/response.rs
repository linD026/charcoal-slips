//! Structured assistant response parsing and grammar diff-target matching.
//!
//! Keeps pure text analysis out of the `egui` chat tab so callers share one
//! canonical parser for `Errors found:` / `Improved Text:` blocks and one
//! similarity matcher across editor selections and `grep_para` outputs.

use crate::ai::AgentStepKind;
use crate::ai::chat::ChatEntry;
use crate::ai::tools::grep_para::parse_grep_para_sections;
use std::collections::HashSet;

/// Minimum case-insensitive word-set Jaccard overlap required to show an inline diff.
/// Below this threshold, rendering raw Markdown avoids noisy full-red/green diffs.
const MIN_DIFF_JACCARD_OVERLAP: f32 = 0.15;

const IMPROVED_MARKERS: &[&str] = &["**Improved Text:**", "Improved Text:"];
const ERROR_MARKERS: &[&str] = &[
    "**Errors and logical gaps found:**",
    "Errors and logical gaps found:",
    "**Errors found:**",
    "Errors found:",
];

/// Parsed view of one assistant turn's text output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParsedResponse<'a> {
    /// General Markdown response without an `Improved Text:` block.
    Plain(&'a str),
    /// Grammar/editorial response split into optional intro prose, errors, and rewrite.
    Structured {
        /// Prose preceding `Errors found:` (e.g., greeting or summary).
        intro: &'a str,
        /// Bullet/prose list inside the `Errors found:` section.
        errors: &'a str,
        /// Rewritten target text following `Improved Text:`.
        improved: &'a str,
    },
}

/// Strips a single outer Markdown code fence (e.g., ```` ```latex\n...\n``` ````) when the
/// entire block is wrapped in one fenced span, leaving interior fences untouched.
fn strip_wrapping_code_fence(text: &str) -> &str {
    let trimmed = text.trim();
    let Some(after_open) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let Some(nl_idx) = after_open.find('\n') else {
        return trimmed;
    };
    let lang = after_open[..nl_idx].trim();
    if lang.contains('`') {
        return trimmed;
    }
    let body_and_close = &after_open[nl_idx + 1..];
    if body_and_close.trim() == "```" {
        return "";
    }
    let Some(close_idx) = body_and_close.rfind('\n') else {
        return trimmed;
    };
    if body_and_close[close_idx + 1..].trim() != "```" {
        return trimmed;
    }
    let inner = &body_and_close[..close_idx];
    // Bail out if an earlier line closes the opening fence (i.e., multiple separate fences).
    if inner.lines().any(|line| line.trim() == "```") {
        return trimmed;
    }
    inner.trim()
}

/// Finds the last line-anchored occurrence of an `IMPROVED_MARKERS` header so prose
/// mentioning the marker earlier does not swallow the actual rewritten section.
fn find_improved_marker(summary: &str) -> Option<(usize, &'static str)> {
    let mut best: Option<(usize, &'static str)> = None;
    let mut offset = 0usize;
    for line in summary.split_inclusive('\n') {
        let trimmed = line.trim();
        for &marker in IMPROVED_MARKERS {
            if trimmed == marker
                && let Some(rel) = line.find(marker)
            {
                best = Some((offset + rel, marker));
            }
        }
        offset += line.len();
    }
    best.or_else(|| {
        IMPROVED_MARKERS
            .iter()
            .filter_map(|&m| summary.rfind(m).map(|idx| (idx, m)))
            .max_by_key(|(idx, m)| (*idx + m.len(), m.len()))
    })
}

/// Splits an assistant response into [`ParsedResponse::Structured`] when an
/// `Improved Text:` marker is present, or [`ParsedResponse::Plain`] otherwise.
pub fn parse_assistant_response(summary: &str) -> ParsedResponse<'_> {
    let Some((marker_idx, marker)) = find_improved_marker(summary) else {
        return ParsedResponse::Plain(summary);
    };
    let before_improved = summary[..marker_idx].trim();
    let improved_raw = &summary[marker_idx + marker.len()..];
    let improved = strip_wrapping_code_fence(improved_raw);
    if improved.is_empty() {
        return ParsedResponse::Plain(summary);
    }

    // Separate any introductory prose (e.g., greeting/summary) from `Errors found:`.
    let err_split = ERROR_MARKERS.iter().find_map(|m| {
        before_improved.find(m).map(|idx| {
            (
                before_improved[..idx].trim(),
                before_improved[idx + m.len()..].trim(),
            )
        })
    });
    let (intro, errors) = match err_split {
        Some((i, e)) => (i, e),
        None => ("", before_improved),
    };

    ParsedResponse::Structured {
        intro,
        errors,
        improved,
    }
}

/// Collects all candidate source passages provided to the AI during this run
/// (editor selection plus any `[Paragraph P#]` blocks returned by `grep_para`).
pub fn collect_diff_candidates(entry: &ChatEntry) -> Vec<(String, &str)> {
    let mut candidates = Vec::new();
    if let Some(ref sel) = entry.selection
        && !sel.text.trim().is_empty()
    {
        candidates.push(("Selection".to_string(), sel.text.as_str()));
    }
    for step in &entry.steps {
        if step.kind == AgentStepKind::Tool && step.summary == "grep_para" {
            let output = step
                .detail
                .split_once("\n\nOutput:\n")
                .map_or(step.detail.as_str(), |(_, out)| out);
            candidates.extend(parse_grep_para_sections(output));
        }
    }
    candidates
}

/// Picks the candidate source text with the highest word-set Jaccard overlap with `improved`.
/// Returns `None` when no candidate reaches [`MIN_DIFF_JACCARD_OVERLAP`].
pub fn pick_best_diff_source<'a>(
    candidates: &[(String, &'a str)],
    improved: &str,
) -> Option<(String, &'a str)> {
    let improved_words = normalized_word_set(improved);
    if improved_words.is_empty() {
        return None;
    }

    let mut best: Option<(f32, &str, &'a str)> = None;
    for (label, text) in candidates {
        let src_words = normalized_word_set(text);
        if src_words.is_empty() {
            continue;
        }
        let intersection = improved_words.intersection(&src_words).count() as f32;
        let union = improved_words.union(&src_words).count() as f32;
        let score = if union > 0.0 {
            intersection / union
        } else {
            0.0
        };
        if score >= MIN_DIFF_JACCARD_OVERLAP && best.is_none_or(|(b, _, _)| score > b) {
            best = Some((score, label.as_str(), *text));
        }
    }
    best.map(|(_, label, text)| (label.to_string(), text))
}

fn normalized_word_set(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\\')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_intro_prose_separately_from_errors_and_improved_text() {
        let raw = "Hello! Summary follows.\n\n**Errors found:**\n- grammar: bad verb\n\n**Improved Text:**\nGood sentence.";
        assert_eq!(
            parse_assistant_response(raw),
            ParsedResponse::Structured {
                intro: "Hello! Summary follows.",
                errors: "- grammar: bad verb",
                improved: "Good sentence.",
            }
        );
        assert_eq!(
            parse_assistant_response("Just a regular reply."),
            ParsedResponse::Plain("Just a regular reply.")
        );

        let fenced = "**Errors found:**\n- wording: weak verb\n\n**Improved Text:**\n```latex\nLine one.\nLine two.\n```";
        assert_eq!(
            parse_assistant_response(fenced),
            ParsedResponse::Structured {
                intro: "",
                errors: "- wording: weak verb",
                improved: "Line one.\nLine two.",
            }
        );

        let multi_fence = "```latex\nfirst\n```\nmiddle\n```\nsecond\n```";
        assert_eq!(strip_wrapping_code_fence(multi_fence), multi_fence);
    }

    #[test]
    fn picks_grep_para_paragraph_id_when_improved_text_matches_it() {
        let tool_out = "[Paragraph P4]\nTraditional testing tools often fail to scale across large kernels.\n\n[Paragraph P5]\nOur evaluation measures throughput on real workloads.";
        let parsed = parse_grep_para_sections(tool_out);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0, "Paragraph P4");
        assert_eq!(parsed[1].0, "Paragraph P5");

        let selection = "Static analysis tools detect semantic bugs using compiler passes.";
        let mut candidates = vec![("Selection".to_string(), selection)];
        candidates.extend(parsed);

        let improved_p4 =
            "Traditional testing tools often fail to scale effectively across large kernels.";
        let picked = pick_best_diff_source(&candidates, improved_p4).unwrap();
        assert_eq!(picked.0, "Paragraph P4");
        assert!(picked.1.contains("Traditional testing"));

        let unrelated = "Completely different sentence about weather forecasts tomorrow.";
        assert!(pick_best_diff_source(&candidates, unrelated).is_none());
    }
}
