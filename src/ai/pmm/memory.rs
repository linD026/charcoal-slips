//! Persistent-in-session conversation memory (PMM) for stateful Chat turns.
//!
//! Enforces a strict memory boundary: only Chat requests read from or append to
//! [`ConversationMemory`]. Stateless builtin actions (such as `Ctrl+I` Grammar)
//! bypass PMM by default unless the user explicitly clicks "Add to Memory".

use crate::ai::endpoints::types::OllamaMessage;
use std::mem::size_of;

/// Auto-compression threshold percentage of `num_ctx`.
pub const AUTO_COMPRESS_PCT: usize = 80;

/// Coarse local token estimator (`~4 chars / token`) for pre-flight context budgeting.
pub fn estimate_tokens(text: &str) -> usize {
    let chars = text.chars().count();
    if chars == 0 { 0 } else { chars.div_ceil(4) }
}

/// Formats a token count compactly (e.g., `606` or `12.4k`).
pub fn format_tokens(tokens: usize) -> String {
    if tokens >= 1000 {
        format!("{:.1}k", tokens as f64 / 1000.0)
    } else {
        tokens.to_string()
    }
}

/// Per-category estimated token usage for the floating Context & Compression status window.
#[derive(Clone, Copy, Debug, Default)]
pub struct ContextUsageBreakdown {
    pub user_tokens: usize,
    pub assistant_tokens: usize,
    pub summary_tokens: usize,
    pub tool_tokens: usize,
    pub system_prompt_tokens: usize,
    pub system_tools_tokens: usize,
    pub used_tokens: usize,
    pub limit_tokens: usize,
    pub free_tokens: usize,
    pub usage_pct: f32,
}

impl ContextUsageBreakdown {
    /// Computes estimated token usage against `limit_tokens` (`config.ai.num_ctx`).
    pub fn compute(
        memory: &ConversationMemory,
        system_prompt: &str,
        system_tools: &str,
        tool_step_tokens: usize,
        limit_tokens: usize,
    ) -> Self {
        let mut user_tokens = 0usize;
        let mut assistant_tokens = 0usize;
        for msg in memory.uncompressed_messages() {
            let t = msg.content.as_deref().map_or(0, estimate_tokens)
                + msg.thinking.as_deref().map_or(0, estimate_tokens);
            if msg.role == "user" {
                user_tokens += t;
            } else {
                assistant_tokens += t;
            }
        }
        let summary_tokens = memory.compressed_summary().map_or(0, estimate_tokens);
        let system_prompt_tokens = estimate_tokens(system_prompt);
        let system_tools_tokens = estimate_tokens(system_tools);
        let limit_tokens = limit_tokens.max(1);
        let used_tokens = user_tokens
            + assistant_tokens
            + summary_tokens
            + tool_step_tokens
            + system_prompt_tokens
            + system_tools_tokens;
        let free_tokens = limit_tokens.saturating_sub(used_tokens);
        let usage_pct = ((used_tokens as f64 / limit_tokens as f64) * 100.0) as f32;

        Self {
            user_tokens,
            assistant_tokens,
            summary_tokens,
            tool_tokens: tool_step_tokens,
            system_prompt_tokens,
            system_tools_tokens,
            used_tokens,
            limit_tokens,
            free_tokens,
            usage_pct,
        }
    }

    pub fn should_auto_compress(&self, has_uncompressed: bool) -> bool {
        has_uncompressed
            && self.used_tokens.saturating_mul(100)
                >= self.limit_tokens.saturating_mul(AUTO_COMPRESS_PCT)
    }
}

/// Bounded in-memory chat history attached to stateful Chat requests.
///
/// Original turns remain intact in `messages` (and `.ccslips/ccslips.db`). When compressed,
/// `compressed_summary` replaces `messages[..compressed_count]` when building outgoing model
/// context while keeping `messages` untouched for display and persistence.
#[derive(Clone, Debug)]
pub struct ConversationMemory {
    messages: Vec<OllamaMessage>,
    compressed_summary: Option<String>,
    compressed_count: usize,
    compression_strategy: Option<String>,
    /// Monotonic counter bumped on `clear()`, `reset_compression()`, or front-trimming so
    /// stale background compression results are discarded instead of corrupting offsets.
    /// Count of leading messages evicted solely by `max_messages` trimming in this session
    /// so `ChatState` keeps compression checkpoints aligned against `ChatState::entries`.
    pub(crate) dropped_leading_count: usize,
    generation: u64,
    /// Monotonic counter bumped only when conversation messages change (not compression state).
    content_generation: u64,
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
            compressed_summary: None,
            compressed_count: 0,
            compression_strategy: None,
            dropped_leading_count: 0,
            generation: 0,
            content_generation: 0,
            max_messages: max_messages.max(2),
            max_chars: max_chars.max(1024),
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Monotonic counter incremented only when stored messages are added, cleared, or trimmed.
    pub fn content_generation(&self) -> u64 {
        self.content_generation
    }

    /// Estimated token count covering PMM messages and compressed summary only (excluding
    /// system prompts, tool schemas, and active run tool outputs).
    pub fn content_tokens(&self) -> usize {
        if self.messages.is_empty() {
            return 0;
        }
        ContextUsageBreakdown::compute(self, "", "", 0, 1).used_tokens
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

    pub fn compressed_summary(&self) -> Option<&str> {
        if self.compressed_count() == 0 {
            return None;
        }
        self.compressed_summary
            .as_deref()
            .filter(|s| !s.trim().is_empty())
    }

    pub fn compressed_count(&self) -> usize {
        self.compressed_count.min(self.messages.len())
    }

    pub fn compression_strategy(&self) -> Option<&str> {
        self.compression_strategy.as_deref()
    }

    /// Messages added after the active compression checkpoint.
    pub fn uncompressed_messages(&self) -> &[OllamaMessage] {
        let start = self.compressed_count();
        &self.messages[start..]
    }

    /// Restores raw messages and an optional compression checkpoint together before trimming
    /// so already-compressed rows are not prematurely counted against `max_chars`.
    pub fn restore_with_compression(
        &mut self,
        messages: Vec<OllamaMessage>,
        compression: Option<(String, usize, String)>,
    ) {
        self.dropped_leading_count = 0;
        self.messages = messages;
        self.content_generation = self.content_generation.wrapping_add(1);
        if let Some((summary, covered, strategy)) = compression {
            self.set_compression(summary, covered, &strategy);
        } else {
            self.reset_compression();
        }
        self.trim();
    }

    pub fn push_message(&mut self, msg: OllamaMessage) {
        self.messages.push(msg);
        self.generation = self.generation.wrapping_add(1);
        self.content_generation = self.content_generation.wrapping_add(1);
        self.trim();
    }

    /// Appends one completed user/assistant turn into PMM history.
    pub fn push_turn(&mut self, user_content: String, assistant_content: String) {
        let mut pushed = false;
        if !user_content.trim().is_empty() {
            self.messages
                .push(OllamaMessage::with_role_and_content("user", user_content));
            pushed = true;
        }
        if !assistant_content.trim().is_empty() {
            self.messages.push(OllamaMessage::with_role_and_content(
                "assistant",
                assistant_content,
            ));
            pushed = true;
        }
        if pushed {
            self.generation = self.generation.wrapping_add(1);
            self.content_generation = self.content_generation.wrapping_add(1);
        }
        self.trim();
    }

    /// Builds the outgoing model history: `[Compressed Summary]` (if present) followed by
    /// all uncompressed messages in order. Original `messages` remain intact for UI/DB.
    pub fn effective_history(&self) -> Vec<OllamaMessage> {
        let tail = self.uncompressed_messages();
        let Some(summary) = self.compressed_summary() else {
            return tail.to_vec();
        };
        let mut out = Vec::with_capacity(tail.len() + 1);
        out.push(OllamaMessage::with_role_and_content(
            "system",
            format!("[Compressed Conversation Summary]\n{}", summary.trim()),
        ));
        out.extend(tail.iter().cloned());
        out
    }

    /// Records a compressed summary covering `covered_count` leading messages,
    /// capping summary length so it cannot starve all subsequent turns in `trim()`.
    pub fn set_compression(&mut self, summary: String, covered_count: usize, strategy: &str) {
        let trimmed = summary.trim();
        let clamped = covered_count.min(self.messages.len());
        if trimmed.is_empty() || clamped == 0 {
            self.reset_compression();
            return;
        }
        // Reserve at least half of `max_chars` (or 256 chars) for uncompressed tail turns.
        let max_summary_chars = self.max_chars.saturating_sub(256).min(self.max_chars / 2);
        let capped = if max_summary_chars == 0 {
            String::new()
        } else {
            crate::text_diff::truncate_chars(trimmed, max_summary_chars)
        };
        if capped.trim().is_empty() {
            self.reset_compression();
            return;
        }
        self.compressed_summary = Some(capped.trim().to_string());
        self.compressed_count = clamped;
        self.compression_strategy = Some(strategy.to_string());
        self.generation = self.generation.wrapping_add(1);
    }

    /// Ensures `self.generation` and `self.content_generation` stay monotonic across rebuilds.
    pub(crate) fn set_min_generations(&mut self, min_gen: u64, min_content_gen: u64) {
        if self.generation < min_gen {
            self.generation = min_gen;
        }
        if self.content_generation < min_content_gen {
            self.content_generation = min_content_gen;
        }
    }

    /// Clears the compressed summary so all raw PMM messages are sent verbatim again.
    pub fn reset_compression(&mut self) {
        self.compressed_summary = None;
        self.compressed_count = 0;
        self.compression_strategy = None;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Clears all stored PMM history and compression state, shrinking backing storage.
    pub fn clear(&mut self) {
        let had_msgs = !self.messages.is_empty();
        self.messages.clear();
        self.messages.shrink_to(0);
        self.dropped_leading_count = 0;
        if had_msgs {
            self.content_generation = self.content_generation.wrapping_add(1);
        }
        self.reset_compression();
    }

    /// Approximate heap footprint in bytes for `RightTab::Monitor`.
    pub fn approx_bytes(&self) -> usize {
        let mut bytes = self.messages.capacity() * size_of::<OllamaMessage>()
            + self.compressed_summary.as_ref().map_or(0, String::capacity)
            + self
                .compression_strategy
                .as_ref()
                .map_or(0, String::capacity);
        for m in &self.messages {
            bytes += m.approx_bytes();
        }
        bytes
    }

    fn total_chars(&self) -> usize {
        let tail_chars: usize = self
            .uncompressed_messages()
            .iter()
            .map(|m| {
                m.content.as_deref().map_or(0, |c| c.chars().count())
                    + m.thinking.as_deref().map_or(0, |t| t.chars().count())
            })
            .sum();
        let summary_chars = self.compressed_summary().map_or(0, |s| s.chars().count());
        tail_chars + summary_chars
    }

    /// Drops the oldest message(s) until both `max_messages` and `max_chars` are satisfied.
    fn trim(&mut self) {
        let mut trimmed = false;
        let mut dropped_msg = false;
        while self.messages.len() > self.max_messages {
            self.messages.remove(0);
            self.dropped_leading_count = self.dropped_leading_count.saturating_add(1);
            self.compressed_count = self.compressed_count.saturating_sub(1);
            if self.compressed_count == 0 && self.compressed_summary.is_some() {
                self.compressed_summary = None;
                self.compression_strategy = None;
            }
            trimmed = true;
            dropped_msg = true;
        }
        // If `max_chars` was lowered below the stored summary, drop the summary before
        // evicting every new uncompressed turn.
        if self
            .compressed_summary
            .as_deref()
            .is_some_and(|s| s.chars().count() >= self.max_chars)
        {
            self.compressed_summary = None;
            self.compressed_count = 0;
            self.compression_strategy = None;
            trimmed = true;
        }
        let mut total = self.total_chars();
        while total > self.max_chars && !self.uncompressed_messages().is_empty() {
            let drop_idx = self.compressed_count();
            if drop_idx < self.messages.len() {
                let removed = self.messages.remove(drop_idx);
                if drop_idx == 0 {
                    self.dropped_leading_count += 1;
                }
                let removed_chars = removed.content.as_deref().map_or(0, |c| c.chars().count())
                    + removed.thinking.as_deref().map_or(0, |t| t.chars().count());
                total = total.saturating_sub(removed_chars);
                trimmed = true;
                dropped_msg = true;
            } else {
                break;
            }
        }
        if trimmed {
            self.generation = self.generation.wrapping_add(1);
        }
        if dropped_msg {
            self.content_generation = self.content_generation.wrapping_add(1);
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
        assert!(mem.compressed_summary().is_none());
    }

    #[test]
    fn compression_preserves_raw_messages_and_replaces_outgoing_history() {
        let mut mem = ConversationMemory::new(10, 4096);
        mem.push_turn("q1".into(), "a1".into());
        mem.push_turn("q2".into(), "a2".into());
        mem.set_compression("Summary of q1/q2".into(), mem.len(), "hybrid-llm");
        mem.push_turn("q3".into(), "a3".into());

        // Raw messages stay intact for Chat timeline and DB.
        assert_eq!(mem.len(), 6);
        assert_eq!(mem.compressed_count(), 4);
        assert_eq!(mem.uncompressed_messages().len(), 2);

        let eff = mem.effective_history();
        assert_eq!(eff.len(), 3);
        assert_eq!(eff[0].role, "system");
        assert!(
            eff[0]
                .content
                .as_deref()
                .unwrap()
                .contains("Summary of q1/q2")
        );
        assert_eq!(eff[1].content.as_deref(), Some("q3"));
        assert_eq!(eff[2].content.as_deref(), Some("a3"));

        let usage = ContextUsageBreakdown::compute(&mem, "sys prompt", "tools", 20, 100);
        assert!(usage.summary_tokens > 0);
        assert!(usage.user_tokens > 0);
        assert!(usage.tool_tokens == 20);
    }

    #[test]
    fn trim_clears_summary_when_compressed_prefix_evicted() {
        let mut mem = ConversationMemory::new(2, 4096);
        mem.push_turn("q1".into(), "a1".into());
        mem.set_compression("old summary".into(), 2, "hybrid-llm");
        assert!(mem.compressed_summary().is_some());

        mem.push_turn("q2".into(), "a2".into());
        assert_eq!(mem.compressed_count(), 0);
        assert!(mem.compressed_summary().is_none());
        assert_eq!(mem.effective_history().len(), 2);
    }
}
