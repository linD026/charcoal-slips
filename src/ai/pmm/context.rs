//! Conversation context, deduplicated `grep_para` tracking, and budget trimming.

use crate::ai::providers::ollama::OllamaMessage;
use crate::ai::tools::grep_para::ParaDirection;

/// Manages message history, char budget, and tool-fetch deduplication for one agent run.
pub struct AgentContext {
    pub messages: Vec<OllamaMessage>,
    pub max_chars: usize,
    pub fetched_prev: bool,
    pub fetched_next: bool,
}

impl AgentContext {
    /// Creates an agent context with optional PMM history inserted between the system
    /// prompt and the current user message (stateless actions pass `&[]`).
    pub fn with_history(
        system_prompt: String,
        history: &[OllamaMessage],
        user_prompt: String,
        max_chars: usize,
    ) -> Self {
        let mut messages = Vec::with_capacity(history.len() + 2);
        messages.push(OllamaMessage::with_role_and_content("system", system_prompt));
        messages.extend(history.iter().cloned());
        messages.push(OllamaMessage::with_role_and_content("user", user_prompt));
        let mut ctx = Self {
            messages,
            max_chars: max_chars.max(1024),
            fetched_prev: false,
            fetched_next: false,
        };
        ctx.trim_to_budget();
        ctx
    }

    pub fn already_fetched(&self, dir: ParaDirection) -> bool {
        match dir {
            ParaDirection::Prev => self.fetched_prev,
            ParaDirection::Next => self.fetched_next,
            ParaDirection::Both => self.fetched_prev && self.fetched_next,
        }
    }

    pub fn mark_fetched(&mut self, dir: ParaDirection) {
        match dir {
            ParaDirection::Prev => self.fetched_prev = true,
            ParaDirection::Next => self.fetched_next = true,
            ParaDirection::Both => {
                self.fetched_prev = true;
                self.fetched_next = true;
            }
        }
    }

    pub fn push_assistant(&mut self, msg: OllamaMessage) {
        self.messages.push(msg);
        self.trim_to_budget();
    }

    /// Maps tool replies to `assistant` role to match Ollama `/api/chat` compatibility
    /// (matching Sashiko's `ollama.rs`).
    pub fn push_tool_result(&mut self, content: String) {
        self.messages
            .push(OllamaMessage::with_role_and_content("assistant", content));
        self.trim_to_budget();
    }

    pub fn push_user(&mut self, content: String) {
        self.messages
            .push(OllamaMessage::with_role_and_content("user", content));
        self.trim_to_budget();
    }

    /// Drops oldest intermediate messages beyond index 1 (keeping system + original selection)
    /// until total message chars fit inside `self.max_chars`.
    pub fn trim_to_budget(&mut self) {
        while self.total_chars() > self.max_chars && self.messages.len() > 3 {
            self.messages.remove(2);
        }
    }

    fn total_chars(&self) -> usize {
        self.messages
            .iter()
            .filter_map(|m| m.content.as_deref())
            .map(|c| c.chars().count())
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_deduplicates_fetch_directions_and_preserves_anchors() {
        let mut ctx = AgentContext::with_history("sys".into(), &[], "selected".into(), 40);
        assert!(!ctx.already_fetched(ParaDirection::Prev));
        ctx.mark_fetched(ParaDirection::Prev);
        assert!(ctx.already_fetched(ParaDirection::Prev));
        assert!(!ctx.already_fetched(ParaDirection::Both));
        ctx.mark_fetched(ParaDirection::Next);
        assert!(ctx.already_fetched(ParaDirection::Both));

        let pad = "x".repeat(900);
        for i in 0..5 {
            ctx.push_tool_result(format!("tool output chunk {} {}", i, pad));
        }
        assert_eq!(ctx.messages[0].content.as_deref(), Some("sys"));
        assert_eq!(ctx.messages[1].content.as_deref(), Some("selected"));
        assert!(ctx.messages.len() <= 3);
    }
}
