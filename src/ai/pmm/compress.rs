//! Hybrid two-stage PMM context compression.
//!
//! Stage 1 (deterministic pre-filter & extractive fallback, zero LLM cost):
//! - Strips repeated system prompts, tool guidelines/descriptions, framing tags, and verbose
//!   `[Tool Output: ...]` payloads (keeping only compact summaries such as tool name + item count).
//! - Trims long fenced `Selected LaTeX text:` blocks while preserving file paths, LaTeX section /
//!   label / cite / macro identifiers, and key user/assistant lines.
//! - Produces both the compact filtered input sent to the LLM and a ready-to-use extractive
//!   fallback digest in case the LLM call fails or is offline.
//!
//! Stage 2 (LLM rolling summary):
//! - Sends only the filtered Stage-1 context (never raw noisy history) with `tools: None` and
//!   `Think: Off` so summarization stays fast and cheap.

use crate::ai::endpoints::types::OllamaMessage;
use crate::text_diff::truncate_chars;
use std::collections::BTreeSet;

/// Maximum chars retained per individual message in the filtered LLM input.
const FILTERED_MSG_MAX_CHARS: usize = 600;
/// Maximum chars retained for fenced `Selected LaTeX text:` blocks during filtering.
const FILTERED_SELECTION_MAX_CHARS: usize = 200;
/// Maximum chars retained per bullet inside the deterministic extractive fallback digest.
const EXTRACTIVE_LINE_MAX_CHARS: usize = 160;
/// Maximum total chars for the deterministic extractive fallback digest.
const EXTRACTIVE_MAX_CHARS: usize = 3_200;

/// Output of Stage-1 deterministic filtering.
#[derive(Clone, Debug)]
pub struct FilteredContext {
    /// Compact context fed into the LLM compression prompt.
    pub llm_input: String,
    /// Zero-LLM fallback digest used if the LLM call fails or returns empty text.
    pub extractive_fallback: String,
}

/// Extracts compact code/paper anchor tokens (file paths and key LaTeX commands) from `text`.
fn collect_anchors(text: &str, out: &mut BTreeSet<String>) {
    for raw_tok in
        text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '[' | ']'))
    {
        if out.len() >= 24 {
            return;
        }
        let tok = raw_tok.trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '.' | ':' | '*'));
        if tok.is_empty() || tok.len() > 64 {
            continue;
        }
        let is_file_path = (tok.contains('/') || tok.contains('\\'))
            && (tok.ends_with(".tex")
                || tok.ends_with(".bib")
                || tok.ends_with(".md")
                || tok.ends_with(".rs")
                || tok.ends_with(".json")
                || tok.ends_with(".pdf"));
        let is_latex_anchor = tok.starts_with("\\section{")
            || tok.starts_with("\\subsection{")
            || tok.starts_with("\\label{")
            || tok.starts_with("\\ref{")
            || tok.starts_with("\\autoref{")
            || tok.starts_with("\\cite{")
            || tok.starts_with("\\newcommand{");
        if is_file_path || is_latex_anchor {
            out.insert(tok.to_string());
        }
    }
}

/// Strips repeated system/tool boilerplate, oversized tool outputs, and long selection fences.
fn filter_message_text(raw: &str) -> String {
    let mut out = Vec::new();
    let mut lines = raw.lines().peekable();
    let mut in_selection_fence = false;
    let mut selection_chars = 0usize;

    while let Some(line) = lines.next() {
        let trimmed = line.trim();

        // Drop injected framing headers and repeated workflow/tool description blocks.
        if trimmed.starts_with("[Conversation History")
            || trimmed == "[Current Request]"
            || trimmed.starts_with("Workflow Rules (")
            || trimmed.starts_with("Sub-Agent Rules:")
            || trimmed.starts_with("Available Tools & Guidelines:")
            || trimmed.starts_with("[Active Tool:")
            || trimmed.starts_with("[Next Step Guideline]")
            || trimmed.starts_with("[Subagent Notes Index]")
        {
            // Skip contiguous bullet/guidance lines belonging to dropped sections.
            let is_guideline_block = trimmed.starts_with("[Active Tool:")
                || trimmed.starts_with("[Next Step Guideline]");
            if trimmed.ends_with(':') || is_guideline_block {
                while let Some(&next) = lines.peek() {
                    let nt = next.trim();
                    if is_guideline_block {
                        if nt.is_empty()
                            || nt.starts_with("[Tool ")
                            || nt.starts_with("[Next Step")
                            || nt.starts_with("[Active Tool:")
                            || nt.starts_with("[Current Request]")
                        {
                            break;
                        }
                        lines.next();
                    } else if nt.is_empty() || nt.starts_with("- ") || nt.starts_with("Guideline:")
                    {
                        lines.next();
                    } else {
                        break;
                    }
                }
            }
            continue;
        }

        // Collapse verbose `[Tool Output: <name>]` payloads into one compact count line.
        if let Some(rest) = trimmed.strip_prefix("[Tool Output:") {
            let tool_name = rest.split(']').next().unwrap_or("tool").trim();
            let mut body_lines = 0usize;
            while let Some(&next) = lines.peek() {
                let nt = next.trim();
                if nt.starts_with('[') && (nt.starts_with("[Next Step") || nt.starts_with("[Tool "))
                {
                    break;
                }
                if !nt.is_empty() {
                    body_lines += 1;
                }
                lines.next();
            }
            out.push(format!(
                "[Tool {}: {} line(s) omitted]",
                tool_name, body_lines
            ));
            continue;
        }

        // Keep only a short excerpt of attached `Selected LaTeX text:` fenced blocks.
        if trimmed.starts_with("Selected LaTeX text:") {
            out.push("Selected LaTeX text:".to_string());
            if let Some(&next) = lines.peek()
                && next.trim().starts_with("```")
            {
                lines.next();
                in_selection_fence = true;
                selection_chars = 0;
            }
            continue;
        }
        if in_selection_fence {
            if trimmed.starts_with("```") {
                in_selection_fence = false;
                out.push("[/selection]".to_string());
            } else if selection_chars < FILTERED_SELECTION_MAX_CHARS {
                let remain = FILTERED_SELECTION_MAX_CHARS - selection_chars;
                let snippet = truncate_chars(trimmed, remain);
                selection_chars += snippet.chars().count();
                out.push(snippet);
            }
            continue;
        }

        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }

    truncate_chars(&out.join("\n"), FILTERED_MSG_MAX_CHARS)
}

/// Runs Stage-1 deterministic filtering and builds both the LLM input and extractive fallback.
pub fn build_filtered_context(
    prior_summary: Option<&str>,
    messages: &[OllamaMessage],
) -> FilteredContext {
    let mut llm_parts = Vec::new();
    let mut fallback_lines = Vec::new();
    let mut anchors = BTreeSet::new();

    if let Some(summary) = prior_summary.map(str::trim).filter(|s| !s.is_empty()) {
        llm_parts.push(format!("[Compressed Conversation Summary]\n{}", summary));
        fallback_lines.push(summary.to_string());
    }

    for msg in messages {
        let Some(content) = msg.content.as_deref() else {
            continue;
        };
        if content.trim().is_empty() {
            continue;
        }

        // Skip redundant pure-system prompt messages (prior summary is handled above).
        if msg.role == "system" {
            continue;
        }

        collect_anchors(content, &mut anchors);
        let filtered = filter_message_text(content);
        if filtered.trim().is_empty() {
            continue;
        }

        let role_label = if msg.role == "user" {
            "User"
        } else if msg.role == "tool" {
            "Tool"
        } else {
            "Assistant"
        };
        llm_parts.push(format!("{}: {}", role_label, filtered));

        let first_line = filtered
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("");
        if !first_line.is_empty() {
            fallback_lines.push(format!(
                "- {}: {}",
                role_label,
                truncate_chars(first_line, EXTRACTIVE_LINE_MAX_CHARS)
            ));
        }
    }

    if !anchors.is_empty() {
        let list: Vec<&str> = anchors.iter().map(String::as_str).collect();
        let anchor_line = format!("Referenced files/symbols: {}", list.join(", "));
        llm_parts.push(anchor_line.clone());
        fallback_lines.push(format!("- {}", anchor_line));
    }

    let llm_input = llm_parts.join("\n\n");
    let extractive_fallback = truncate_chars(&fallback_lines.join("\n"), EXTRACTIVE_MAX_CHARS);

    FilteredContext {
        llm_input,
        extractive_fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_strips_tool_boilerplate_and_keeps_code_anchors() {
        let msgs = vec![
            OllamaMessage::with_role_and_content(
                "system",
                "Workflow Rules (Always Follow):\n- verbose rule\n",
            ),
            OllamaMessage::with_role_and_content(
                "user",
                "[Current Request]\nSelected LaTeX text:\n```\nlong text\n```\nCheck src/intro.tex and \\cite{foo24}.",
            ),
            OllamaMessage::with_role_and_content(
                "assistant",
                "[Tool Output: grep_para]\nline1\nline2\nline3\n[Next Step Guideline]\nProceed.\nUpdated \\label{sec:intro} in src/intro.tex.",
            ),
        ];

        let filtered = build_filtered_context(Some("Prior goal: tighten intro."), &msgs);
        assert!(filtered.llm_input.contains("Prior goal: tighten intro."));
        assert!(
            filtered
                .llm_input
                .contains("Tool grep_para: 3 line(s) omitted")
        );
        assert!(!filtered.llm_input.contains("Workflow Rules"));
        assert!(filtered.llm_input.contains("src/intro.tex"));
        assert!(filtered.llm_input.contains("\\cite{foo24}"));
        assert!(
            filtered
                .extractive_fallback
                .contains("Prior goal: tighten intro.")
        );
        assert!(filtered.extractive_fallback.contains("src/intro.tex"));
    }
}
