//! Composable system prompts and message templates for single-agent and multi-agent
//! fork-join workflows.
//!
//! Prompt layers:
//! - `generic_base_prompt()`: shared user/default assistant persona.
//! - `plan_phase_prompt()`: main-agent `Plan` phase deciding between direct execution and
//!   parallel `fork_subagents`.
//! - `join_phase_prompt()`: main-agent `Join` phase synthesizing joined sub-agent outputs
//!   (with follow-up read-only tools enabled, no re-forking).
//! - `subagent_system_prompt()`: isolated stateless sub-agent prompt with scoped tools and
//!   `report_status` guidance.

use crate::ai::tools::{ToolCaller, push_unavailable_tools, tool_guidelines_for};

/// Shared base persona derived from `AiConfig::system_prompt`.
pub fn generic_base_prompt(user_system_prompt: &str) -> &str {
    let base = user_system_prompt.trim();
    if base.is_empty() {
        "You are an expert academic LaTeX writing and research assistant."
    } else {
        base
    }
}

/// Built-in workflow instructions appended during the main agent's `Plan` phase.
pub const PLAN_PHASE_WORKFLOW: &str = "Workflow Rules (Plan Phase):\n\
- Decouple every task into explicit sequential steps: **Plan -> Action 1 -> Action 2 -> ... -> Final Response**.\n\
- Start by briefly stating your plan and deciding whether this request needs a **single-agent** path or the **multi-agent fork-join** workflow.\n\
- Use `fork_subagents` when the task splits cleanly into multiple independent subtasks (e.g., checking grammar for 3 separate paragraphs). Pass unique short names and self-contained `task_prompt`s.\n\
- For simple direct questions or single-paragraph requests, skip `fork_subagents` and execute directly.\n\
- Execute one distinct action per step (e.g., first list paragraphs or directory entries, then fetch target IDs/files or call `fork_subagents`).\n\
- Invoke tools using structured tool/function calls only—never write tool calls as plain text.\n\
- When a `[Subagent Notes Index]` is attached, you may selectively call `read_subagent_note` (or `list_subagent_notes`) by opaque `task_id` and `subagent_id` to inspect prior sub-agent findings.\n\
- Do not repeat greetings, summaries, or outputs you already sent in earlier steps; emit only new progress or results.\n\
- Always finish with a non-empty, user-facing final output/result after all tool calls complete.";

/// Built-in workflow instructions installed into `messages[0]` during the `Join` phase.
pub const JOIN_PHASE_WORKFLOW: &str = "Workflow Rules (Join & Summary Phase):\n\
- All forked sub-agents have finished and their outputs are attached under `[Tool Output: fork_subagents]`.\n\
- Synthesize the sub-agent outputs into one coherent, concise, user-facing final answer.\n\
- If any sub-agent reports `[FAILED: ...]`, explicitly mention what failed and cover any unaffected results accurately.\n\
- You may still call read-only follow-up tools (including `read_subagent_note` and `list_subagent_notes` to inspect full sub-agent note files selectively by opaque `task_id` / `subagent_id`) across multiple turns if needed to verify cross-paragraph consistency or fill small gaps, but do not call `fork_subagents` again.\n\
- Do not repeat raw greetings or duplicate entire sub-agent logs verbatim; merge insights cleanly and preserve LaTeX commands.";

/// Built-in rules governing each isolated stateless worker sub-agent.
pub const SUBAGENT_RULES: &str = "Sub-Agent Rules:\n\
- Focus strictly on your assigned task below. Do not greet the user or discuss unrelated parts of the paper.\n\
- Call `report_status` briefly when starting a major step so the user sees live progress (under 10 words).\n\
- Invoke tools using structured tool/function calls only—never print pseudo tool calls as text.\n\
- Finish with a concise, factual, self-contained result that the main agent can merge directly during the Join phase. For non-trivial answers, start with a short `## Summary` section (2-4 lines) before detailed findings.\n\
- You are a worker sub-agent and cannot spawn further sub-agents.";

/// System prompt for the main agent's `Plan` phase (may execute directly or call `fork_subagents`).
pub fn plan_phase_prompt(
    user_system_prompt: &str,
    direct_tool: Option<&str>,
    has_document: bool,
    has_workspace: bool,
) -> String {
    let header = generic_base_prompt(user_system_prompt);
    let guidelines = if has_document || has_workspace {
        let mut excl = Vec::new();
        push_unavailable_tools(&mut excl, has_document, has_workspace);
        if let Some(name) = direct_tool.map(str::trim).filter(|s| !s.is_empty()) {
            excl.push(name);
        }
        tool_guidelines_for(ToolCaller::Main, None, &excl)
    } else {
        String::new()
    };
    let active_note = match direct_tool.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => format!(
            "\n\n[Active Tool: {}]\nIts instructions are already included in the user request; execute them directly without invoking `{}` again.",
            name, name
        ),
        None => String::new(),
    };
    format!(
        "{}\n\n{}{}{}",
        header, PLAN_PHASE_WORKFLOW, guidelines, active_note
    )
}

/// System prompt for the main agent's `Join` phase after `fork_subagents` completes.
///
/// Installed into `messages[0]` via `AgentContext::set_system_prompt` so all prior turns
/// and joined sub-agent outputs remain visible while `fork_subagents` is removed.
pub fn join_phase_prompt(
    user_system_prompt: &str,
    has_document: bool,
    has_workspace: bool,
) -> String {
    let header = generic_base_prompt(user_system_prompt);
    let guidelines = if has_document || has_workspace {
        let mut excl = vec!["fork_subagents"];
        push_unavailable_tools(&mut excl, has_document, has_workspace);
        tool_guidelines_for(ToolCaller::Main, None, &excl)
    } else {
        String::new()
    };
    format!("{}\n\n{}{}", header, JOIN_PHASE_WORKFLOW, guidelines)
}

/// System prompt for one isolated, stateless sub-agent executing a single forked task.
pub fn subagent_system_prompt(
    name: &str,
    role: Option<&str>,
    allowed_tools: &[String],
    has_document: bool,
    has_workspace: bool,
) -> String {
    let role_clause = role
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|r| format!(" ({})", r))
        .unwrap_or_default();
    let mut excl = Vec::new();
    push_unavailable_tools(&mut excl, has_document, has_workspace);
    let guidelines = tool_guidelines_for(ToolCaller::Subagent, Some(allowed_tools), &excl);
    format!(
        "You are sub-agent \"{}\"{}, executing one independent subtask for a parent academic LaTeX assistant.\n\n{}{}",
        name, role_clause, SUBAGENT_RULES, guidelines
    )
}

/// Formats a user message for General Chat, Contextual Chat, or a tool invocation with selection.
pub fn build_user_prompt(
    selected_text: Option<&str>,
    user_message: &str,
    tool_prompt: Option<&str>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(prompt) = tool_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(prompt.to_string());
    }
    if let Some(sel) = selected_text.filter(|s| !s.trim().is_empty()) {
        parts.push(format!("Selected LaTeX text:\n```\n{}\n```", sel));
    }
    let msg = user_message.trim();
    if !msg.is_empty() {
        parts.push(msg.to_string());
    }
    parts.join("\n\n")
}

/// Nudge appended on the final turn (`tools: None`) when the agent has used its tool turns.
pub fn final_turn_nudge() -> &'static str {
    "Tool call limit reached. You must emit a non-empty final user-facing output/result now based on the tool outputs and context gathered so far."
}

/// System prompt for the PMM `Compression` tool that condenses chat history into one summary.
pub fn compression_system_prompt() -> &'static str {
    "You are compressing prior conversation history into a concise, factual context checkpoint.\n\
Summarize the key user goals, decisions, constraints, LaTeX macros/labels/file paths, errors resolved, and any open next steps.\n\
Merge any existing `[Compressed Conversation Summary]` with the new messages into one unified summary.\n\
Do not invent facts, do not include greetings, and keep the summary compact (bullet points preferred)."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_and_subagent_prompts_enforce_tool_scoping() {
        let plan = plan_phase_prompt("Custom base.", None, true, true);
        assert!(plan.contains("Custom base."));
        assert!(plan.contains("Plan Phase"));
        assert!(plan.contains("- `fork_subagents`"));
        assert!(plan.contains("- `read_file`"));
        assert!(plan.contains("- `list_dir`"));
        assert!(plan.contains("- `memory`"));
        assert!(!plan.contains("AGENT_MEMORY"));
        assert!(!plan.contains("- `report_status`"));

        let join = join_phase_prompt("Custom base.", true, true);
        assert!(join.contains("Join & Summary Phase"));
        assert!(!join.contains("- `fork_subagents`"));
        assert!(join.contains("`grep_para`"));
        assert!(join.contains("`read_file`"));

        let no_ctx = plan_phase_prompt("Custom base.", None, false, false);
        assert!(!no_ctx.contains("Available Tools & Guidelines:"));

        let ws_only = plan_phase_prompt("Custom base.", None, false, true);
        assert!(ws_only.contains("- `read_file`"));
        assert!(ws_only.contains("- `list_dir`"));
        assert!(ws_only.contains("- `memory`"));
        assert!(ws_only.contains("- `fork_subagents`"));
        assert!(!ws_only.contains("- `list_paras`"));
        assert!(!ws_only.contains("- `grep_para`"));
        assert!(!ws_only.contains("`grep_para`"));

        let direct = plan_phase_prompt("Custom base.", Some("grammar"), true, true);
        assert!(direct.contains("[Active Tool: grammar]"));

        let sub = subagent_system_prompt(
            "Para P4",
            Some("Grammar reviewer"),
            &[
                "grep_para".into(),
                "read_file".into(),
                "report_status".into(),
            ],
            true,
            true,
        );
        assert!(sub.contains("sub-agent \"Para P4\" (Grammar reviewer)"));
        assert!(sub.contains("`report_status`"));
        assert!(sub.contains("`grep_para`"));
        assert!(sub.contains("`read_file`"));
        assert!(!sub.contains("`fork_subagents`"));
        assert!(!sub.contains("- `memory`"));

        let sub_no_doc = subagent_system_prompt(
            "Reader",
            None,
            &[
                "grep_para".into(),
                "read_file".into(),
                "report_status".into(),
            ],
            false,
            true,
        );
        assert!(sub_no_doc.contains("`read_file`"));
        assert!(!sub_no_doc.contains("- `grep_para`"));
    }
}
