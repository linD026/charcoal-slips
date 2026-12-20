//! Conversation context, deduplicated `grep_para` tracking, and budget trimming.

use crate::ai::providers::ollama::OllamaMessage;
use crate::ai::tools::grep_para::ParaDirection;

/// Manages message history, char budget, explicit history framing, and tool-fetch deduplication.
pub struct AgentContext {
    pub messages: Vec<OllamaMessage>,
    /// Index of the current user request anchor protected alongside `system` (index `0`).
    current_user_idx: usize,
    pub max_chars: usize,
    pub fetched_prev: bool,
    pub fetched_next: bool,
}

impl AgentContext {
    /// Creates an agent context with explicit framing separating prior PMM history
    /// (reference only) from the current user request.
    pub fn with_history(
        system_prompt: String,
        history: &[OllamaMessage],
        user_prompt: String,
        max_chars: usize,
    ) -> Self {
        let mut messages = Vec::with_capacity(history.len() + 4);
        messages.push(OllamaMessage::with_role_and_content(
            "system",
            system_prompt,
        ));

        if !history.is_empty() {
            messages.push(OllamaMessage::with_role_and_content(
                "system",
                "[Conversation History — prior turns for reference only; do not repeat earlier responses.]",
            ));
            messages.extend(history.iter().cloned());
        }

        let current_user_idx = messages.len();
        let framed_user = if history.is_empty() {
            user_prompt
        } else {
            format!("[Current Request]\n{}", user_prompt)
        };
        messages.push(OllamaMessage::with_role_and_content("user", framed_user));

        let mut ctx = Self {
            messages,
            current_user_idx,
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

    /// Appends tool output and its optional follow-up guideline as a single structured
    /// `assistant` message (matching Ollama `/api/chat` compatibility without inserting
    /// a synthetic `user` turn that causes models to restart their reply).
    pub fn push_tool_result(
        &mut self,
        tool_name: &str,
        output: String,
        followup_prompt: Option<&str>,
    ) {
        let mut content = format!("[Tool Output: {}]\n{}", tool_name, output);
        if let Some(guidance) = followup_prompt.map(str::trim).filter(|s| !s.is_empty()) {
            content.push_str(&format!("\n\n[Next Step Guideline]\n{}", guidance));
        }
        self.messages
            .push(OllamaMessage::with_role_and_content("assistant", content));
        self.trim_to_budget();
    }

    pub fn push_user(&mut self, content: String) {
        self.messages
            .push(OllamaMessage::with_role_and_content("user", content));
        self.trim_to_budget();
    }

    /// Drops oldest prior PMM messages first, then oldest intermediate tool messages after
    /// `current_user_idx`, always preserving `system` (index `0`) and the current request.
    pub fn trim_to_budget(&mut self) {
        while self.total_chars() > self.max_chars {
            if self.current_user_idx > 2 {
                // Remove oldest PMM turn message while keeping the history header at index 1.
                self.messages.remove(2);
                self.current_user_idx -= 1;
            } else if self.current_user_idx == 2 {
                // History header is the last pre-request message; drop it too.
                self.messages.remove(1);
                self.current_user_idx -= 1;
            } else if self.messages.len() > self.current_user_idx + 2 {
                // Remove oldest intermediate intra-run message right after the current request.
                self.messages.remove(self.current_user_idx + 1);
            } else {
                break;
            }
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
        let history = vec![
            OllamaMessage::with_role_and_content("user", "old q"),
            OllamaMessage::with_role_and_content("assistant", "old a"),
        ];
        let mut ctx = AgentContext::with_history("sys".into(), &history, "current".into(), 40);
        assert!(
            ctx.messages[1]
                .content
                .as_deref()
                .unwrap()
                .contains("Conversation History")
        );
        assert!(
            ctx.messages[ctx.current_user_idx]
                .content
                .as_deref()
                .unwrap()
                .contains("[Current Request]")
        );

        assert!(!ctx.already_fetched(ParaDirection::Prev));
        ctx.mark_fetched(ParaDirection::Prev);
        assert!(ctx.already_fetched(ParaDirection::Prev));
        assert!(!ctx.already_fetched(ParaDirection::Both));
        ctx.mark_fetched(ParaDirection::Next);
        assert!(ctx.already_fetched(ParaDirection::Both));

        let pad = "x".repeat(900);
        for i in 0..5 {
            ctx.push_tool_result(
                "grep_para",
                format!("tool output chunk {} {}", i, pad),
                Some("proceed"),
            );
        }
        assert_eq!(ctx.messages[0].content.as_deref(), Some("sys"));
        assert!(
            ctx.messages[ctx.current_user_idx]
                .content
                .as_deref()
                .unwrap()
                .contains("current")
        );
        assert!(ctx.messages.len() <= 3);
    }
}
