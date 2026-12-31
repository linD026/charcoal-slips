//! `MainOnly` tools (`list_subagent_notes`, `read_subagent_note`) for inspecting
//! host-managed sub-agent note files by opaque `(task_id, subagent_id)`.
//!
//! Private backing paths under `.ccslips/` are never exposed in tool schemas,
//! guidelines, followup prompts, outputs, or error messages.

use crate::ai::pmm::context::AgentContext;
use crate::ai::subagent_notes::{list_notes_for_tool, read_note_slice};
use crate::ai::tools::{ToolScope, ToolSpec};
use serde_json::{Value, json};
use std::path::Path;

/// `MainOnly` tool returning the compact index of stored sub-agent note tasks.
pub const LIST_SUBAGENT_NOTES_TOOL: ToolSpec = ToolSpec {
    name: "list_subagent_notes",
    label: "List Subagent Notes",
    tooltip: "Browse saved sub-agent task summaries and note sizes.",
    description: "Lists saved sub-agent note tasks (persistent and session) with opaque task_id, subagent_id, status, line/byte counts, and brief summary.",
    guideline: "Call when the auto-fetched `[Subagent Notes Index]` is truncated or you need to inspect an earlier `task_id`. Never guess file paths; pass IDs from the index to `read_subagent_note`.",
    followup_prompt: "Inspect the listed task IDs and call `read_subagent_note` only for sub-agents whose detailed output you need.",
    has_executor: true,
    stateless_by_default: false,
    requires_selection: false,
    scope: ToolScope::MainOnly,
    schema_fn: list_subagent_notes_schema,
};

/// `MainOnly` tool reading a paginated slice from one sub-agent's note file.
pub const READ_SUBAGENT_NOTE_TOOL: ToolSpec = ToolSpec {
    name: "read_subagent_note",
    label: "Read Subagent Note",
    tooltip: "Read a paginated slice of a saved sub-agent note.",
    description: "Reads lines from one saved sub-agent note identified by `subagent_id` (e.g., \"S1\" or worker name) and optional `task_id` (defaults to the latest task).",
    guideline: "Read sub-agent notes selectively only when the inline summary is insufficient. Use `start_line` / `end_line` to paginate large notes; do not re-read identical slices.",
    followup_prompt: "Integrate the relevant details into your synthesis or paginate further if needed.",
    has_executor: true,
    stateless_by_default: false,
    requires_selection: false,
    scope: ToolScope::MainOnly,
    schema_fn: read_subagent_note_schema,
};

fn list_subagent_notes_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "list_subagent_notes",
            "description": LIST_SUBAGENT_NOTES_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {
                    "task_id": {
                        "type": "string",
                        "description": "Optional task_id filter to show only one task."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 50,
                        "description": "Maximum number of tasks to list (default 10)."
                    }
                }
            }
        }
    })
}

fn read_subagent_note_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "read_subagent_note",
            "description": READ_SUBAGENT_NOTE_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {
                    "task_id": {
                        "type": "string",
                        "description": "Optional opaque task_id from `[Subagent Notes Index]` (defaults to the most recent task)."
                    },
                    "subagent_id": {
                        "type": "string",
                        "description": "Sub-agent ID (e.g., \"S1\") or worker name within the task."
                    },
                    "start_line": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "1-based starting line number (default 1)."
                    },
                    "end_line": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Optional inclusive 1-based ending line number."
                    }
                },
                "required": ["subagent_id"]
            }
        }
    })
}

/// Executes `list_subagent_notes` against the host-managed note index.
pub fn execute_list_subagent_notes(
    args: &Value,
    canon_root: Option<&Path>,
    session_id: &str,
    agent_ctx: &mut AgentContext,
) -> String {
    let Some(root) = canon_root else {
        return "[Subagent Notes]\nWorkspace directory is not configured.".to_string();
    };
    let task_id = args.get("task_id").and_then(Value::as_str);
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(10, |n| n as usize);
    let key = (task_id.unwrap_or("").trim().to_string(), limit);
    if !agent_ctx.mark_listed_subagent_notes(key) {
        return "[Subagent Notes]\n(already listed above; call `read_subagent_note` for specific details)"
            .to_string();
    }
    list_notes_for_tool(root, session_id, task_id, limit)
}

/// Executes `read_subagent_note` with line/byte caps and per-run slice deduplication.
pub fn execute_read_subagent_note(
    args: &Value,
    canon_root: Option<&Path>,
    session_id: &str,
    max_lines: usize,
    max_bytes: usize,
    agent_ctx: &mut AgentContext,
) -> String {
    let Some(root) = canon_root else {
        return "[Subagent Note]\nWorkspace directory is not configured.".to_string();
    };
    let task_id = args.get("task_id").and_then(Value::as_str);
    let Some(subagent_id) = args.get("subagent_id").and_then(Value::as_str) else {
        return "[Subagent Note]\nMissing required `subagent_id` argument.".to_string();
    };
    let start_line = args
        .get("start_line")
        .and_then(Value::as_u64)
        .map_or(1, |n| n as usize);
    let end_line = args
        .get("end_line")
        .and_then(Value::as_u64)
        .map(|n| n as usize);

    match read_note_slice(
        root,
        session_id,
        task_id,
        subagent_id,
        start_line,
        end_line,
        max_lines,
        max_bytes,
    ) {
        Ok((text, resolved_tid, resolved_sid, last_line)) => {
            let eff_end = last_line.unwrap_or(start_line);
            if !agent_ctx.mark_fetched_subagent_note((
                resolved_tid,
                resolved_sid,
                start_line,
                eff_end,
            )) {
                return "[Subagent Note]\n(already read; pass a later start_line if truncated)"
                    .to_string();
            }
            text
        }
        Err(err) => format!("[Subagent Note]\n{}", err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_and_prompts_hide_internal_paths() {
        for tool in [LIST_SUBAGENT_NOTES_TOOL, READ_SUBAGENT_NOTE_TOOL] {
            let combined = format!(
                "{}\n{}\n{}\n{}\n{}",
                tool.description,
                tool.guideline,
                tool.followup_prompt,
                tool.schema(),
                tool.scope.label()
            );
            assert_eq!(tool.scope, ToolScope::MainOnly);
            assert!(
                !combined.contains(".ccslips"),
                "leaked .ccslips in {combined}"
            );
            assert!(
                !combined.contains("META_AGENT_NOTE"),
                "leaked META_AGENT_NOTE in {combined}"
            );
        }
    }
}
