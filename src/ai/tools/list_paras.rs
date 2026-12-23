//! Read-only global paragraph indexer tool (`list_paras`).
//!
//! Scans the active in-memory `.tex` snapshot from top to bottom and returns a compact
//! index of `[P#] (Section, Lstart-Lend) [SELECTED]` entries so the agent can pick any
//! paragraph IDs to fetch with `grep_para(ids: [...])`.

use super::ToolSpec;
use serde_json::{Value, json};

pub const LIST_PARAS_TOOL: ToolSpec = ToolSpec {
    name: "list_paras",
    label: "List Paragraphs",
    tooltip: "Indexes every non-comment paragraph in the active file from top to bottom.",
    description: "List all non-comment prose paragraphs in the active LaTeX file with IDs (P1, P2, ...), enclosing section, line range, and `[SELECTED]` marker.",
    guideline: "Call first when you need surrounding, earlier, or later paragraphs anywhere in the file, then pass the desired IDs (e.g., [\"P4\", \"P5\"]) to `grep_para`.",
    followup_prompt: "Pick the relevant paragraph ID(s) from the index above and call `grep_para` with `ids` (for example, to read the previous and selected paragraphs, pass both IDs).",
    has_executor: true,
    stateless_by_default: false,
    requires_selection: false,
    schema_fn: list_paras_tool_schema,
};

/// Ollama tool schema describing `list_paras`.
pub fn list_paras_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "list_paras",
            "description": LIST_PARAS_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {},
                "required": []
            }
        }
    })
}
