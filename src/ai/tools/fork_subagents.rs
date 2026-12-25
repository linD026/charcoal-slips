//! Main-agent orchestration tool (`fork_subagents`) for launching parallel sub-agents.
//!
//! Scoped strictly to [`super::ToolScope::MainOnly`] so sub-agents can never recurse or
//! spawn nested sub-agents. When invoked during the `Plan` phase, `src/ai/agent.rs` runs
//! the requested sub-agents via `src/ai/subagent.rs`, joins their outputs, and transitions
//! the main agent into the `Join` phase.

use super::{ToolCaller, ToolSpec, find_tool};
use serde_json::{Value, json};
use std::collections::HashSet;

pub const FORK_SUBAGENTS_TOOL: ToolSpec = ToolSpec {
    name: "fork_subagents",
    label: "Fork Sub-agents",
    tooltip: "Spawns bounded parallel sub-agents for independent subtasks (main agent only).",
    description: "Spawn 1 or more parallel stateless sub-agents to execute independent subtasks (e.g., checking grammar for separate paragraphs in parallel) and wait for all joined results.",
    guideline: "Use ONLY when the task splits cleanly into multiple independent subtasks (e.g., checking 3+ paragraphs separately). Pass unique short `name`s, focused `task_prompt`s, and optional `tools` (defaults to all sub-agent tools; `report_status` is always included). For simple single-step requests, skip this tool and answer directly.",
    followup_prompt: "All sub-agents have finished (or failed). Synthesize their joined results cleanly, note any `[FAILED: ...]` sub-agent gaps explicitly, and continue with follow-up read-only tools or your final user-facing response. Do not call `fork_subagents` again.",
    has_executor: true,
    stateless_by_default: false,
    requires_selection: false,
    scope: super::ToolScope::MainOnly,
    schema_fn: fork_subagents_tool_schema,
};

/// Validated specification for one sub-agent parsed from `fork_subagents` arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedSubagentTask {
    pub name: String,
    pub role: Option<String>,
    pub task_prompt: String,
    /// Validated subset of sub-agent-allowed tool names (always includes `"report_status"`).
    pub allowed_tools: Vec<String>,
}

/// Parses and validates the JSON arguments passed to `fork_subagents`.
///
/// Enforces `1..=max_subagents`, non-empty unique names, non-empty `task_prompt`s, and
/// intersects any requested `tools[]` strictly with `ToolCaller::Subagent` capabilities
/// (auto-granting `"report_status"`).
pub fn parse_fork_subagents_arg(
    args: &Value,
    max_subagents: usize,
) -> Result<Vec<ParsedSubagentTask>, String> {
    let cap = max_subagents.max(1);
    let arr = args
        .get("agents")
        .and_then(Value::as_array)
        .ok_or_else(|| "Missing `agents` array for `fork_subagents`.".to_string())?;
    if arr.is_empty() {
        return Err("`agents` array must contain at least 1 sub-agent.".to_string());
    }
    if arr.len() > cap {
        return Err(format!(
            "Requested {} sub-agents, exceeding limit `ai.max_subagents` ({}).",
            arr.len(),
            cap
        ));
    }

    let default_tools: Vec<String> = super::all_tools()
        .iter()
        .filter(|t| t.scope.allows(ToolCaller::Subagent))
        .map(|t| t.name.to_string())
        .collect();

    let mut seen_names = HashSet::new();
    let mut out = Vec::with_capacity(arr.len());

    for (idx, item) in arr.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("`agents[{}]` must be an object.", idx))?;
        let raw_name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("`agents[{}].name` must be a non-empty string.", idx))?;
        let mut name = raw_name.to_string();
        if !seen_names.insert(name.to_ascii_lowercase()) {
            let mut suffix = 2usize;
            while !seen_names.insert(format!("{} {}", raw_name.to_ascii_lowercase(), suffix)) {
                suffix += 1;
            }
            name = format!("{} {}", raw_name, suffix);
        }

        let role = obj
            .get("role")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let task_prompt = obj
            .get("task_prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("`agents[{}].task_prompt` must be a non-empty string.", idx))?
            .to_string();

        let allowed_tools = match obj.get("tools").and_then(Value::as_array) {
            Some(req_tools) => {
                let mut picked = Vec::new();
                for tv in req_tools {
                    let Some(tname) = tv.as_str().map(str::trim) else {
                        continue;
                    };
                    if let Some(spec) = find_tool(tname)
                        && spec.scope.allows(ToolCaller::Subagent)
                        && !picked.iter().any(|p: &String| p == spec.name)
                    {
                        picked.push(spec.name.to_string());
                    }
                }
                if !picked.iter().any(|p| p == "report_status") {
                    picked.push("report_status".to_string());
                }
                picked
            }
            None => default_tools.clone(),
        };

        out.push(ParsedSubagentTask {
            name,
            role,
            task_prompt,
            allowed_tools,
        });
    }

    Ok(out)
}

/// JSON tool schema describing `fork_subagents`.
pub fn fork_subagents_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "fork_subagents",
            "description": FORK_SUBAGENTS_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {
                    "agents": {
                        "type": "array",
                        "description": "Independent sub-agents to execute in parallel.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": {
                                    "type": "string",
                                    "description": "Short unique display name (e.g., \"Para P4\")."
                                },
                                "role": {
                                    "type": "string",
                                    "description": "Optional brief specialization (e.g., \"Grammar reviewer\")."
                                },
                                "task_prompt": {
                                    "type": "string",
                                    "description": "Self-contained instructions and target paragraph IDs for this sub-agent."
                                },
                                "tools": {
                                    "type": "array",
                                    "items": { "type": "string" },
                                    "description": "Optional allowed sub-agent tool names (`list_paras`, `grep_para`, `read_file`, `list_dir`, `grammar`). `report_status` is always included."
                                }
                            },
                            "required": ["name", "task_prompt"]
                        }
                    }
                },
                "required": ["agents"]
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_subagents_strips_main_only_tools_and_adds_report_status() {
        let args = json!({
            "agents": [
                {
                    "name": "Para P4",
                    "role": "Grammar",
                    "task_prompt": "Check P4",
                    "tools": ["grep_para", "fork_subagents", "shell"]
                },
                {
                    "name": "Para P4",
                    "task_prompt": "Check P5"
                }
            ]
        });
        let parsed = parse_fork_subagents_arg(&args, 3).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "Para P4");
        assert_eq!(parsed[0].allowed_tools, vec!["grep_para", "report_status"]);
        assert_eq!(parsed[1].name, "Para P4 2");
        assert!(parsed[1].allowed_tools.iter().any(|t| t == "list_paras"));
        assert!(parsed[1].allowed_tools.iter().any(|t| t == "report_status"));
        assert!(
            !parsed[1]
                .allowed_tools
                .iter()
                .any(|t| t == "fork_subagents")
        );

        assert!(parse_fork_subagents_arg(&args, 1).is_err());
        assert!(parse_fork_subagents_arg(&json!({ "agents": [] }), 3).is_err());
    }
}
