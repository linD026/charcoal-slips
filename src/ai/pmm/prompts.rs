//! System prompts and message templates for the agentic AI workflow and chat.

/// Builds the agentic workflow system prompt shared by Chat and builtin actions.
///
/// The system prompt defines assistant behavior and `grep_para` tool rules; task-specific
/// instructions (such as Grammar checking) are appended by `src/ai/actions/`.
pub fn build_chat_system_prompt(user_system_prompt: &str) -> String {
    let base = user_system_prompt.trim();
    let tool_note = "\n\nContext Tool Rules:\n\
- When reviewing selected LaTeX text, you have a single read-only tool `grep_para` (direction: \"prev\" | \"next\" | \"both\").\n\
- Call `grep_para` when surrounding paragraphs help verify transitions, pronoun references, terminology, or logical flow.\n\
- Comments (`% ...`) are stripped automatically by `grep_para`.\n\
- Be concise, accurate, and grounded in the provided LaTeX context.";
    if base.is_empty() {
        format!(
            "You are an expert academic LaTeX writing and research assistant.{}",
            tool_note
        )
    } else {
        format!("{}{}", base, tool_note)
    }
}

/// Formats a user message for General Chat, Contextual Chat, or a builtin action with selection.
pub fn build_user_prompt(
    selected_text: Option<&str>,
    user_message: &str,
    action_prompt: Option<&str>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(action) = action_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(action.to_string());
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
    "Tool call limit reached. Provide your final response now based on the context gathered so far."
}
