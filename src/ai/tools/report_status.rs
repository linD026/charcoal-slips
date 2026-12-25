//! Sub-agent progress reporting tool (`report_status`).
//!
//! Scoped strictly to [`super::ToolScope::SubagentOnly`] so sub-agents can publish concise
//! live status updates displayed as `(<status>) Subagent - <Name>: <status>` inside the
//! parent chat card without bloating output text.

use super::{ToolScope, ToolSpec};
use serde_json::{Value, json};

const MAX_STATUS_CHARS: usize = 96;

pub const REPORT_STATUS_TOOL: ToolSpec = ToolSpec {
    name: "report_status",
    label: "Report Status",
    tooltip: "Updates this sub-agent's live status line shown in the parent AI Chat card.",
    description: "Publish a concise one-line status update describing what you are currently doing (e.g., \"Reading paragraph P4\" or \"Checking grammar and transitions\").",
    guideline: "Call briefly when starting a major step so the user sees live progress in the parent card. Keep it under 10 words.",
    followup_prompt: "Status updated. Continue executing your assigned task.",
    has_executor: true,
    stateless_by_default: true,
    requires_selection: false,
    scope: ToolScope::SubagentOnly,
    schema_fn: report_status_tool_schema,
};

/// Extracts and normalizes a single-line status message from `report_status` arguments.
pub fn parse_status_arg(args: &Value) -> Option<String> {
    let raw = args.get("status").and_then(Value::as_str)?;
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(crate::text_diff::truncate_chars(
        &collapsed,
        MAX_STATUS_CHARS,
    ))
}

/// JSON tool schema describing `report_status`.
pub fn report_status_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "report_status",
            "description": REPORT_STATUS_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {
                    "status": {
                        "type": "string",
                        "description": "Concise single-line activity description (under 10 words)."
                    }
                },
                "required": ["status"]
            }
        }
    })
}
