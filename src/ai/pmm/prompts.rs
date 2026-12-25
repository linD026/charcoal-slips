//! System prompts and message templates for the agentic AI workflow and chat.

use crate::ai::tools::tool_guidelines_block;

/// Builds the agentic workflow system prompt by combining the user's base prompt,
/// the decoupled `plan -> action 1 -> action 2 -> ...` execution rule, and the
/// compacted tool list & guidelines generated from `src/ai/tools/`.
///
/// When `has_document` is `false` (no file open in the editor), omits tool guidelines
/// so the model answers directly without attempting unavailable tool calls.
///
/// When `direct_tool` is `Some(name)` (e.g., user clicked `Grammar` / pressed `Ctrl+I`),
/// appends a short note so the model doesn't waste thinking tokens debating whether to
/// invoke that already-active prompt-only tool.
pub fn build_chat_system_prompt(
    user_system_prompt: &str,
    direct_tool: Option<&str>,
    has_document: bool,
) -> String {
    let base = user_system_prompt.trim();
    let header = if base.is_empty() {
        "You are an expert academic LaTeX writing and research assistant."
    } else {
        base
    };
    let workflow = "\n\nWorkflow Rules (Always Follow):\n\
- Decouple every task into explicit sequential steps: **Plan -> Action 1 -> Action 2 -> ... -> Final Response**.\n\
- Start by briefly stating your plan (which tool(s) or reasoning steps are needed and in what order).\n\
- Execute one distinct action per step (e.g., first call `list_paras`, then fetch picked IDs with `grep_para`, then apply a prompt-only tool such as `grammar`, then synthesize the next result).\n\
- Invoke tools using structured tool/function calls only—never write tool calls such as `list_paras()`, `grep_para(...)`, or `grammar()` as plain text.\n\
- Do not repeat greetings, summaries, or outputs you already sent in earlier steps; emit only the new progress or result for the current step.\n\
- Always finish with a non-empty, user-facing final output/result after all tool calls complete—never stop immediately after invoking a tool or leave the final response empty.\n\
- Keep actions separate instead of combining unrelated steps into a single leap.\n\
- For simple direct questions that need no tools, keep the plan to one brief line and answer directly.";
    let guidelines = if has_document {
        tool_guidelines_block()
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
    format!("{}{}{}{}", header, workflow, guidelines, active_note)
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
    fn system_prompt_enforces_decoupled_workflow_and_includes_tools() {
        let prompt = build_chat_system_prompt("Custom base.", None, true);
        assert!(prompt.contains("Custom base."));
        assert!(prompt.contains("Plan -> Action 1 -> Action 2"));
        assert!(prompt.contains("non-empty, user-facing final output/result"));
        assert!(prompt.contains("structured tool/function calls only"));
        assert!(prompt.contains("grep_para"));
        assert!(prompt.contains("grammar"));

        let no_doc = build_chat_system_prompt("Custom base.", None, false);
        assert!(!no_doc.contains("Available Tools & Guidelines:"));

        let direct = build_chat_system_prompt("Custom base.", Some("grammar"), true);
        assert!(direct.contains("[Active Tool: grammar]"));
    }
}
