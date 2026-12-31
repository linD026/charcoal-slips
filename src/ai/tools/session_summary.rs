//! Main-only session abstract skill/tool (`summarize_session`).
//!
//! Generates a concise **1–2 word title** and a short description/abstract from a session's
//! conversation messages. Can be invoked either:
//! - On demand via the **Summarize** button in the floating **Session Ledger** window
//!   (runs `run_session_summary_request()` on a background thread using `Think: Off`, no tools,
//!   cooperative cancellation, and `RetryPolicy`).
//! - Directly by the main agent in Chat via tool calling (`summarize_session({ title, description })`).

use super::{ToolScope, ToolSpec};
use crate::ai::endpoints::types::{OllamaError, OllamaMessage};
use crate::ai::endpoints::{ActiveClient, EndpointCooldown, RetryPolicy};
use crate::ai::pmm::compress::build_filtered_context;
use crate::config::AiConfig;
use crate::utils::collapse_ws_truncate_chars;
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

/// Maximum Unicode scalar values allowed for the generated concise session description.
const MAX_ABSTRACT_CHARS: usize = 220;
/// Maximum Unicode scalar values allowed for the 1–2 word session title.
const MAX_TITLE_CHARS: usize = 28;
/// Maximum total filtered chars forwarded to the LLM for session summarization.
const MAX_SUMMARY_INPUT_CHARS: usize = 12_000;

pub const SUMMARIZE_SESSION_TOOL: ToolSpec = ToolSpec {
    name: "summarize_session",
    label: "Summarize",
    tooltip: "Generate a 1–2 word title and short abstract for the session",
    description: "Summarize the current session into a short 1–2 word `title` and a concise one-sentence `description` abstract.",
    guideline: "Call only when the user asks to summarize, rename, or label the current session. Keep `title` strictly to 1–2 words and `description` to one brief, concrete sentence.",
    followup_prompt: "Session title and abstract updated. Confirm briefly in one short sentence.",
    has_executor: true,
    stateless_by_default: false,
    requires_selection: false,
    scope: ToolScope::MainOnly,
    schema_fn: summarize_session_tool_schema,
};

/// Function-calling JSON schema describing the `summarize_session` tool.
pub fn summarize_session_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "summarize_session",
            "description": SUMMARIZE_SESSION_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {
                    "title": {
                        "type": "string",
                        "description": "Short 1–2 word session title (no quotes or trailing punctuation)."
                    },
                    "description": {
                        "type": "string",
                        "description": "Concise one-sentence abstract of what this session covers."
                    }
                },
                "required": ["title", "description"]
            }
        }
    })
}

/// System prompt sent to the LLM by the **Session Ledger** `Summarize` button.
pub fn session_summary_system_prompt() -> &'static str {
    "You summarize an AI chat session.\n\
Return STRICT JSON with exactly two string fields and no markdown fences or extra commentary:\n\
{\"title\":\"<1-2 words>\",\"description\":\"<one concise sentence, max 20 words>\"}\n\
Rules:\n\
- `title` must be 1 or 2 short words capturing the core topic (no quotes, colons, or punctuation).\n\
- `description` must be a single concrete sentence describing the task or outcome.\n\
- Do not mention model names, database paths, or boilerplate."
}

/// Normalizes a candidate session title to at most 2 concise words and [`MAX_TITLE_CHARS`] chars,
/// preserving word-internal symbols such as `C++` or `v2.0`.
pub fn clamp_short_title(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '*' | '#'));
    let mut cleaned = String::with_capacity(trimmed.len());
    let mut prev: Option<char> = None;
    let mut iter = trimmed.chars().peekable();
    while let Some(c) = iter.next() {
        let prev_alnum = prev.is_some_and(char::is_alphanumeric);
        let next_alnum = iter.peek().is_some_and(|n| n.is_alphanumeric());
        let keep_symbol = matches!(c, ' ' | '-' | '_')
            || (c == '+' && (prev_alnum || prev == Some('+')))
            || (c == '.' && prev_alnum && next_alnum);
        cleaned.push(if c.is_alphanumeric() || keep_symbol {
            c
        } else {
            ' '
        });
        prev = Some(c);
    }
    let words: Vec<&str> = cleaned.split_whitespace().take(2).collect();
    if words.is_empty() {
        return "Session".to_string();
    }
    let joined = words.join(" ");
    joined
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Normalizes a candidate session description into a single bounded line.
pub fn clamp_abstract(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '*'));
    if trimmed.is_empty() {
        return String::new();
    }
    collapse_ws_truncate_chars(trimmed, MAX_ABSTRACT_CHARS)
}

fn strip_prefix_ci_ascii<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// Validates and normalizes `summarize_session` arguments supplied by LLM tool calling.
pub fn execute_summarize_session_args(args: &Value) -> Result<(String, String), String> {
    let raw_title = args
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required non-empty `title` string.".to_string())?;
    let raw_desc = args
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required non-empty `description` string.".to_string())?;
    Ok((clamp_short_title(raw_title), clamp_abstract(raw_desc)))
}

fn try_parse_summary_json(candidate: &str) -> Option<(String, String)> {
    let val = serde_json::from_str::<Value>(candidate).ok()?;
    let title = val
        .get("title")
        .and_then(Value::as_str)
        .map(clamp_short_title)
        .filter(|s| !s.is_empty())?;
    let desc = val
        .get("description")
        .or_else(|| val.get("abstract"))
        .and_then(Value::as_str)
        .map(clamp_abstract)
        .unwrap_or_default();
    Some((title, desc))
}

fn scan_json_object_for_summary(text: &str) -> Option<(String, String)> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    let mut in_str = false;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' if start.is_some() => in_str = true,
            b'{' => {
                if depth == 0 {
                    start = Some(idx);
                }
                depth += 1;
            }
            b'}' if depth > 0 => {
                depth -= 1;
                if depth == 0
                    && let Some(s) = start.take()
                    && let Some(parsed) = try_parse_summary_json(&text[s..=idx])
                {
                    return Some(parsed);
                }
            }
            _ => {}
        }
    }
    None
}

/// Parses an LLM response into `(title, description)` supporting raw JSON, fenced JSON,
/// JSON surrounded by prose containing braces, or `Title:` / `Description:` line fallback.
pub fn parse_summary_output(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. Direct JSON, fenced block JSON, then balanced JSON object scan.
    if let Some(parsed) = try_parse_summary_json(trimmed) {
        return Some(parsed);
    }
    if let Some(fence_start) = trimmed.find("```") {
        let after = &trimmed[fence_start + 3..];
        let body = after.find('\n').map_or(after, |nl| &after[nl + 1..]);
        if let Some(fence_end) = body.find("```")
            && let Some(parsed) = try_parse_summary_json(body[..fence_end].trim())
        {
            return Some(parsed);
        }
    }
    if let Some(parsed) = scan_json_object_for_summary(trimmed) {
        return Some(parsed);
    }

    // 2. Fallback: look for `Title:` and `Description:`/`Abstract:` prefixed lines.
    let mut title: Option<String> = None;
    let mut desc: Option<String> = None;
    for line in trimmed.lines() {
        let l = line.trim().trim_start_matches(['-', '*', ' ']);
        if let Some(rest) = strip_prefix_ci_ascii(l, "title:") {
            title = Some(clamp_short_title(rest));
        } else if let Some(rest) = strip_prefix_ci_ascii(l, "description:")
            .or_else(|| strip_prefix_ci_ascii(l, "abstract:"))
        {
            desc = Some(clamp_abstract(rest));
        }
    }
    if let Some(t) = title {
        return Some((t, desc.unwrap_or_default()));
    }

    // 3. Final fallback: first non-empty line as short title, remainder as abstract.
    let mut lines = trimmed.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next()?;
    let rest = lines.collect::<Vec<_>>().join(" ");
    Some((clamp_short_title(first), clamp_abstract(&rest)))
}

/// Bounds `input` to at most `max_chars`, retaining the opening context (30%) and most recent
/// turns (70%) in a single pass so very long sessions never blow past endpoint limits.
fn cap_summary_input(input: &str, max_chars: usize) -> String {
    if max_chars < 64 {
        return input.to_string();
    }
    let head_budget = (max_chars * 3) / 10;
    let tail_budget = max_chars.saturating_sub(head_budget + 32);
    let sep = "\n\n[…middle turns omitted…]\n\n";

    let mut head_end = input.len();
    let mut total = 0usize;
    for (byte_idx, _) in input.char_indices() {
        if total == head_budget {
            head_end = byte_idx;
        }
        total += 1;
    }
    if total <= max_chars {
        return input.to_string();
    }
    let tail_skip = total.saturating_sub(tail_budget);
    let tail_start = input
        .char_indices()
        .nth(tail_skip)
        .map_or(input.len(), |(idx, _)| idx);

    let head = input[..head_end].trim_end();
    let tail = input[tail_start..].trim_start();
    let mut out = String::with_capacity(head.len() + sep.len() + tail.len());
    out.push_str(head);
    out.push_str(sep);
    out.push_str(tail);
    out
}

/// Calls the configured endpoint with `Think: Off`, no tools, retry policy, and cooperative
/// cancellation to summarize `messages` (plus optional `prior_summary`) into `(title, abstract)`.
///
/// Returns `Err(OllamaError::Cancelled)` on cooperative cancellation so callers never have to
/// match error message strings.
pub fn run_session_summary_request(
    config: &AiConfig,
    prior_summary: Option<&str>,
    messages: &[OllamaMessage],
    cancel: Option<&AtomicBool>,
    cooldown: Option<&EndpointCooldown>,
) -> Result<(String, String), OllamaError> {
    if messages.is_empty() && prior_summary.is_none_or(|s| s.trim().is_empty()) {
        return Err(OllamaError::BadRequest(
            "Session has no messages to summarize.".to_string(),
        ));
    }
    let filtered = build_filtered_context(prior_summary, messages);
    if filtered.llm_input.trim().is_empty() {
        return Err(OllamaError::BadRequest(
            "Session contains no readable text to summarize.".to_string(),
        ));
    }
    let capped_input = cap_summary_input(&filtered.llm_input, MAX_SUMMARY_INPUT_CHARS);

    let mut cfg = config.clone();
    cfg.think = false;
    cfg.think_effort = "off".to_string();

    let req_msgs = [
        OllamaMessage::with_role_and_content("system", session_summary_system_prompt()),
        OllamaMessage::with_role_and_content("user", capped_input),
    ];
    let client = ActiveClient::from_config(&cfg)?;
    let policy = RetryPolicy::from_config(&cfg);
    let resp = client.chat_stream_with_retry(
        &policy,
        cooldown,
        cancel,
        &req_msgs,
        None,
        |_think, _content| {},
        |_attempt, _max, _wait, _indicated, _err| {},
    )?;
    let content = resp.message.content.unwrap_or_default();
    parse_summary_output(&content)
        .ok_or_else(|| OllamaError::Decode("Model returned an empty session summary.".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_short_title_keeps_one_or_two_words_and_internal_symbols() {
        assert_eq!(
            clamp_short_title("  \"Latex Macros: Deep Dive\" "),
            "Latex Macros"
        );
        assert_eq!(clamp_short_title("C++ Fix"), "C++ Fix");
        assert_eq!(clamp_short_title("v2.0 Sync"), "v2.0 Sync");
        assert_eq!(clamp_short_title("Proofreading"), "Proofreading");
        assert_eq!(clamp_short_title("   !!!  "), "Session");
    }

    #[test]
    fn parse_summary_output_handles_json_fences_prose_braces_and_lines() {
        let fenced = "```json\n{\"title\":\"BibTeX Sync Fix\",\"description\":\"Fixes duplicate citations across chapter files.\"}\n```";
        assert_eq!(
            parse_summary_output(fenced),
            Some((
                "BibTeX Sync".to_string(),
                "Fixes duplicate citations across chapter files.".to_string()
            ))
        );

        let prose_braces =
            "Note {v1}: {\"title\":\"LaTeX Build\",\"description\":\"Fixes bibtex race.\"}";
        assert_eq!(
            parse_summary_output(prose_braces),
            Some(("LaTeX Build".to_string(), "Fixes bibtex race.".to_string()))
        );

        let lines = "- Title: Session UI\n- Abstract: Aligns inspector layout and dark backdrop.";
        assert_eq!(
            parse_summary_output(lines),
            Some((
                "Session UI".to_string(),
                "Aligns inspector layout and dark backdrop.".to_string()
            ))
        );

        assert!(parse_summary_output("   \n\t ").is_none());
    }

    #[test]
    fn execute_summarize_session_args_validates_and_clamps() {
        let ok = json!({
            "title": "Theorem Proof Check",
            "description": "Verifies induction steps in section 3."
        });
        assert_eq!(
            execute_summarize_session_args(&ok).unwrap(),
            (
                "Theorem Proof".to_string(),
                "Verifies induction steps in section 3.".to_string()
            )
        );
        assert!(execute_summarize_session_args(&json!({"title": "Only"})).is_err());
        assert!(execute_summarize_session_args(&json!({"description": "Only"})).is_err());
    }

    #[test]
    fn cap_summary_input_bounds_long_text_keeping_head_and_tail() {
        let text = format!("{}{}", "A".repeat(200), "Z".repeat(200));
        let capped = cap_summary_input(&text, 120);
        assert!(capped.starts_with('A'));
        assert!(capped.ends_with('Z'));
        assert!(capped.contains("middle turns omitted"));
    }
}
