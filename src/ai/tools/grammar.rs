//! Prompt-only grammar & transition checking tool (`grammar`).
//!
//! Because `has_executor == false`, calling `grammar` skips code execution and attaches
//! `followup_prompt` directly for the next inference turn (or immediately when triggered
//! via `Ctrl+I` or the Chat `Grammar` chip).

use super::ToolSpec;
use serde_json::{Value, json};

pub const GRAMMAR_TOOL: ToolSpec = ToolSpec {
    name: "grammar",
    label: "Grammar",
    tooltip: "Check grammar, clarity, and transitions for the selected text (prompt-only tool, stateless by default)",
    description: "Review target LaTeX text (selection, cursor paragraph, or retrieved paragraph) for grammar, spelling, punctuation, clarity, and logical flow.",
    guideline: "Call when the user asks to proofread, fix grammar/typos, or polish writing. Works on highlighted text, the cursor's current paragraph, or paragraphs fetched via `grep_para`. After invoking, follow the attached grammar output format strictly.",
    followup_prompt: "Please complete these two steps in order for the target text requested by the user (selected text or retrieved paragraph):\n\
1. Error and Transition List: Briefly list grammar, spelling, or punctuation mistakes, plus abrupt shifts or logical gaps.\n\
2. Improved Text: Rewrite the target text to fix all errors and improve clarity while preserving meaning and LaTeX commands.\n\n\
Ignore figure/table LaTeX markup, layout/reference commands (e.g., \\includegraphics, \\centering, \\label, tabular syntax), and inline review/comment macros—do not treat them as prose or flag them as grammar errors; keep them unchanged.\n\
Do not repeat earlier greetings or summaries from prior steps. Output the revised text directly as plain LaTeX (do not wrap it in markdown code fences such as ```latex ... ```). Use this exact output format:\n\
Errors found:\n\
- <type>: <issue>\n\n\
Improved Text:\n\
<revised text>",
    has_executor: false,
    stateless_by_default: true,
    requires_selection: true,
    scope: super::ToolScope::Both,
    schema_fn: grammar_tool_schema,
};

/// Ollama tool schema describing the prompt-only `grammar` skill tool.
pub fn grammar_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "grammar",
            "description": GRAMMAR_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {},
                "required": []
            }
        }
    })
}
