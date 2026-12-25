//! Persistent-in-session conversation memory (PMM) for stateful Chat turns.
//!
//! Enforces a strict memory boundary: only Chat requests read from or append to
//! [`ConversationMemory`]. Stateless builtin actions (such as `Ctrl+I` Grammar)
//! bypass PMM by default unless the user explicitly clicks "Add to Memory".

use crate::ai::endpoints::ollama::OllamaMessage;
use std::mem::size_of;

/// Bounded in-memory chat history attached to stateful Chat requests.
#[derive(Clone, Debug)]
pub struct ConversationMemory {
    messages: Vec<OllamaMessage>,
    pub max_messages: usize,
    pub max_chars: usize,
}

impl Default for ConversationMemory {
    fn default() -> Self {
        Self::new(24, 32_768)
    }
}

impl ConversationMemory {
    pub fn new(max_messages: usize, max_chars: usize) -> Self {
        Self {
            messages: Vec::new(),
            max_messages: max_messages.max(2),
            max_chars: max_chars.max(1024),
        }
    }

    pub fn update_limits(&mut self, max_messages: usize, max_chars: usize) {
        self.max_messages = max_messages.max(2);
        self.max_chars = max_chars.max(1024);
        self.trim();
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn messages(&self) -> &[OllamaMessage] {
        &self.messages
    }

    pub fn push_message(&mut self, msg: OllamaMessage) {
        self.messages.push(msg);
        self.trim();
    }

    /// Appends one completed user/assistant turn into PMM history.
    pub fn push_turn(&mut self, user_content: String, assistant_content: String) {
        if !user_content.trim().is_empty() {
            self.messages
                .push(OllamaMessage::with_role_and_content("user", user_content));
        }
        if !assistant_content.trim().is_empty() {
            self.messages.push(OllamaMessage::with_role_and_content(
                "assistant",
                assistant_content,
            ));
        }
        self.trim();
    }

    /// Clears all stored PMM history and shrinks backing storage.
    pub fn clear(&mut self) {
        self.messages.clear();
        self.messages.shrink_to(0);
    }

    /// Approximate heap footprint in bytes for `RightTab::Monitor`.
    pub fn approx_bytes(&self) -> usize {
        let mut bytes = self.messages.capacity() * size_of::<OllamaMessage>();
        for m in &self.messages {
            bytes += m.role.capacity();
            if let Some(ref c) = m.content {
                bytes += c.capacity();
            }
            if let Some(ref t) = m.thinking {
                bytes += t.capacity();
            }
        }
        bytes
    }

    fn total_chars(&self) -> usize {
        self.messages
            .iter()
            .filter_map(|m| m.content.as_deref())
            .map(|c| c.chars().count())
            .sum()
    }

    /// Drops the oldest message(s) until both `max_messages` and `max_chars` are satisfied.
    fn trim(&mut self) {
        while self.messages.len() > self.max_messages {
            self.messages.remove(0);
        }
        while self.total_chars() > self.max_chars && !self.messages.is_empty() {
            self.messages.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_enforces_message_and_char_limits_and_clears() {
        let mut mem = ConversationMemory::new(4, 1200);
        mem.push_turn("u1".into(), "a1".into());
        mem.push_turn("u2".into(), "a2".into());
        mem.push_turn("u3".into(), "a3".into());
        assert_eq!(mem.len(), 4);
        assert_eq!(mem.messages()[0].content.as_deref(), Some("u2"));

        let big = "x".repeat(900);
        mem.push_turn(big.clone(), big);
        assert!(mem.len() <= 1);
        assert!(mem.approx_bytes() > 0);

        mem.clear();
        assert!(mem.is_empty());
    }
}
