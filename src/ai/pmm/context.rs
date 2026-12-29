//! Conversation context, deduplicated paragraph-fetch tracking, and budget trimming.

use crate::ai::endpoints::types::OllamaMessage;
use std::collections::HashSet;
use std::path::PathBuf;

/// Manages message history, char budget, explicit history framing, and tool-fetch deduplication.
pub struct AgentContext {
    pub messages: Vec<OllamaMessage>,
    /// Index of the current user request anchor protected alongside `system` (index `0`).
    current_user_idx: usize,
    pub max_chars: usize,
    pub listed_paras: bool,
    pub fetched_para_ids: HashSet<usize>,
    read_file_keys: HashSet<(PathBuf, usize, usize)>,
    listed_dir_keys: HashSet<(PathBuf, usize)>,
    memory_read: bool,
    memory_read_unchanged: bool,
    listed_subagent_note_keys: HashSet<(String, usize)>,
    fetched_subagent_note_keys: HashSet<(String, String, usize, usize)>,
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
            listed_paras: false,
            fetched_para_ids: HashSet::new(),
            read_file_keys: HashSet::new(),
            listed_dir_keys: HashSet::new(),
            memory_read: false,
            memory_read_unchanged: false,
            listed_subagent_note_keys: HashSet::new(),
            fetched_subagent_note_keys: HashSet::new(),
        };
        ctx.trim_to_budget();
        ctx
    }

    pub fn already_fetched_id(&self, id: usize) -> bool {
        self.fetched_para_ids.contains(&id)
    }

    pub fn mark_fetched_id(&mut self, id: usize) {
        self.fetched_para_ids.insert(id);
    }

    pub fn already_read_file(&self, key: &(PathBuf, usize, usize)) -> bool {
        self.read_file_keys.contains(key)
    }

    pub fn mark_read_file(&mut self, key: (PathBuf, usize, usize)) {
        self.read_file_keys.insert(key);
    }

    pub fn already_listed_dir(&self, key: &(PathBuf, usize)) -> bool {
        self.listed_dir_keys.contains(key)
    }

    pub fn mark_listed_dir(&mut self, key: (PathBuf, usize)) {
        self.listed_dir_keys.insert(key);
    }

    pub fn has_read_memory(&self) -> bool {
        self.memory_read
    }

    pub fn is_memory_read_unchanged(&self) -> bool {
        self.memory_read_unchanged
    }

    pub fn mark_memory_read(&mut self) {
        self.memory_read = true;
        self.memory_read_unchanged = true;
    }

    /// Invalidates consecutive-read dedup after any mutation; `knows_full_state` is `true`
    /// after `write` or `clear` (not `append`, which leaves unseen prior lines unread).
    pub fn mark_memory_mutated(&mut self, knows_full_state: bool) {
        if knows_full_state {
            self.memory_read = true;
        }
        self.memory_read_unchanged = false;
    }

    pub fn mark_listed_subagent_notes(&mut self, key: (String, usize)) -> bool {
        self.listed_subagent_note_keys.insert(key)
    }

    pub fn mark_fetched_subagent_note(&mut self, key: (String, String, usize, usize)) -> bool {
        self.fetched_subagent_note_keys.insert(key)
    }

    pub fn push_assistant(&mut self, msg: OllamaMessage) {
        self.messages.push(msg);
        self.trim_to_budget();
    }

    /// Appends tool output and its optional follow-up guideline without trimming mid-batch
    /// (call [`Self::trim_to_budget`] once all sibling tool results for the turn are appended
    /// so OpenAI `assistant.tool_calls` and `role: "tool"` pairs are never split).
    ///
    /// - When `tool_call_id` is `Some(id)` (OpenAI-compatible `/chat/completions`), emits a
    ///   `role: "tool"` message linked to that call ID.
    /// - When `tool_call_id` is `None` (native Ollama `/api/chat`), emits a single structured
    ///   `assistant` message without injecting a synthetic `user` turn.
    pub fn push_tool_result_deferred(
        &mut self,
        tool_name: &str,
        tool_call_id: Option<&str>,
        output: String,
        followup_prompt: Option<&str>,
    ) {
        let mut content = format!("[Tool Output: {}]\n{}", tool_name, output);
        if let Some(guidance) = followup_prompt.map(str::trim).filter(|s| !s.is_empty()) {
            content.push_str(&format!("\n\n[Next Step Guideline]\n{}", guidance));
        }
        let msg = match tool_call_id {
            Some(id) => OllamaMessage::tool_result(id, content),
            None => OllamaMessage::with_role_and_content("assistant", content),
        };
        self.messages.push(msg);
    }

    pub fn push_user(&mut self, content: String) {
        self.messages
            .push(OllamaMessage::with_role_and_content("user", content));
        self.trim_to_budget();
    }

    /// Replaces the pinned root system prompt (`messages[0]`) in place when transitioning
    /// workflow phases (e.g., `Plan` -> `Join`) without dropping history or tool outputs.
    pub fn set_system_prompt(&mut self, prompt: String) {
        if let Some(first) = self.messages.first_mut() {
            first.role = "system".to_string();
            first.content = Some(prompt);
        } else {
            self.messages
                .push(OllamaMessage::with_role_and_content("system", prompt));
        }
        self.trim_to_budget();
    }

    /// Drops oldest prior PMM messages first, then oldest intermediate intra-run groups
    /// after `current_user_idx` (keeping `assistant.tool_calls` paired with following
    /// `role: "tool"` messages so OpenAI-compatible endpoints never receive orphaned replies).
    pub fn trim_to_budget(&mut self) {
        let mut total = self.total_chars();
        while total > self.max_chars {
            if self.current_user_idx > 2 {
                // Keep `[Compressed Conversation Summary]` at `messages[2]` longer than older
                // uncompressed history messages right after it (`messages[3]`).
                let is_summary_at_2 = self.messages[2].role == "system"
                    && self.messages[2]
                        .content
                        .as_deref()
                        .is_some_and(|c| c.starts_with("[Compressed Conversation Summary]"));
                let drop_idx = if is_summary_at_2 && self.current_user_idx > 3 {
                    3
                } else {
                    2
                };
                let removed = self.messages.remove(drop_idx);
                total = total.saturating_sub(message_chars(&removed));
                self.current_user_idx -= 1;
            } else if self.current_user_idx == 2 {
                let removed = self.messages.remove(1);
                total = total.saturating_sub(message_chars(&removed));
                self.current_user_idx -= 1;
            } else if self.messages.len() > self.current_user_idx + 2 {
                let start = self.current_user_idx + 1;
                let mut end = start + 1;
                // Keep an assistant tool-call turn grouped with all its immediate tool replies
                // (OpenAI `role: "tool"` and native Ollama `assistant` `[Tool Output: ...]`).
                let has_tool_calls = self.messages[start]
                    .tool_calls
                    .as_ref()
                    .is_some_and(|c| !c.is_empty());
                if has_tool_calls {
                    while end < self.messages.len()
                        && (self.messages[end].role == "tool"
                            || (self.messages[end].role == "assistant"
                                && self.messages[end]
                                    .content
                                    .as_deref()
                                    .is_some_and(|c| c.starts_with("[Tool Output: "))))
                    {
                        end += 1;
                    }
                }
                if end >= self.messages.len() {
                    break;
                }
                for removed in self.messages.drain(start..end) {
                    total = total.saturating_sub(message_chars(&removed));
                }
                // Evicted tool outputs are no longer visible; allow re-fetching if needed.
                self.listed_paras = false;
                self.fetched_para_ids.clear();
                self.read_file_keys.clear();
                self.listed_dir_keys.clear();
                self.memory_read = false;
                self.memory_read_unchanged = false;
                self.listed_subagent_note_keys.clear();
                self.fetched_subagent_note_keys.clear();
            } else {
                break;
            }
        }
    }

    fn total_chars(&self) -> usize {
        self.messages.iter().map(message_chars).sum()
    }
}

fn message_chars(msg: &OllamaMessage) -> usize {
    let mut chars = msg.content.as_deref().map_or(0, |c| c.chars().count())
        + msg.thinking.as_deref().map_or(0, |t| t.chars().count());
    if let Some(ref calls) = msg.tool_calls {
        for tc in calls {
            chars += tc.function.name.chars().count()
                + crate::ai::endpoints::types::json_value_approx_bytes(&tc.function.arguments);
        }
    }
    chars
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

        assert!(!ctx.already_fetched_id(4));
        ctx.mark_fetched_id(4);
        assert!(ctx.already_fetched_id(4));
        assert!(!ctx.already_fetched_id(5));
        ctx.mark_fetched_id(5);
        assert!(ctx.already_fetched_id(5));

        let pad = "x".repeat(900);
        for i in 0..5 {
            ctx.push_tool_result_deferred(
                "grep_para",
                None,
                format!("tool output chunk {} {}", i, pad),
                Some("proceed"),
            );
        }
        ctx.trim_to_budget();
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
