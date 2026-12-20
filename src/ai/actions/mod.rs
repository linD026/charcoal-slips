//! Builtin prompt actions layered on top of the agentic system prompt.
//!
//! Each builtin action lives in its own module and appends its task instructions
//! to the user turn while leaving the core agentic system prompt unchanged.

pub mod grammar;

/// Metadata and prompt definition for one builtin AI action.
#[derive(Clone, Copy, Debug)]
pub struct AiAction {
    pub label: &'static str,
    pub tooltip: &'static str,
    pub prompt: &'static str,
    /// When `true`, requests bypass PMM conversation history unless manually added.
    pub stateless_by_default: bool,
    pub requires_selection: bool,
}

/// Returns all registered builtin actions shown as quick chips in the Chat composer.
pub fn builtin_actions() -> &'static [AiAction] {
    &[grammar::GRAMMAR_ACTION]
}
