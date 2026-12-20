//! System prompts and message templates for the restricted AI index agent.

/// Builds the system prompt by combining the user's configured editorial prompt with
/// instructions for the read-only `grep_para` tool.
pub fn build_system_prompt(user_system_prompt: &str) -> String {
    let base = user_system_prompt.trim();
    let tool_note = "\n\nContext Tool Rules:\n\
- You have a single read-only tool `grep_para` (direction: \"prev\" | \"next\" | \"both\").\n\
- Call `grep_para` when surrounding paragraphs help verify transitions, pronoun references, terminology, or logical flow around the selected text.\n\
- Comments (`% ...`) are stripped automatically by `grep_para`.\n\
- When ready, produce your final answer using `Errors found:` (or `Errors and logical gaps found:`) followed by `Improved Text:`.";
    if base.is_empty() {
        format!(
            "You are an expert academic LaTeX linguistic editor.{}",
            tool_note
        )
    } else {
        format!("{}{}", base, tool_note)
    }
}

/// Builds the initial user message wrapping the selected LaTeX passage.
pub fn build_user_prompt(selected_text: &str) -> String {
    format!(
        "Review and improve the following selected LaTeX text:\n\n{}",
        selected_text
    )
}

/// Nudge appended on the final turn (`tools: None`) when the agent has used its tool turns.
pub fn final_turn_nudge() -> &'static str {
    "Tool call limit reached. Provide your final response now with `Errors found:` and `Improved Text:` based on the context gathered so far."
}
