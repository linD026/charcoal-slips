//! Chat session state, prompt routing, PMM boundary enforcement, in-place rerun,
//! and Ollama model discovery.

use crate::ai::agent::{AgentRequest, run_agent_request};
use crate::ai::endpoints::types::OllamaMessage;
use crate::ai::endpoints::{ActiveClient, EndpointCooldown};
use crate::ai::pmm::compress::build_filtered_context;
use crate::ai::pmm::memory::{ContextUsageBreakdown, ConversationMemory, estimate_tokens};
use crate::ai::pmm::prompts::{build_user_prompt, compression_system_prompt, plan_phase_prompt};
use crate::ai::runtime::WorkspaceContext;
use crate::ai::tools::{ToolCaller, ToolSpec, push_unavailable_tools, tool_guidelines_for};
use crate::ai::{
    AgentStep, AiEvent, AiStatus, RetryNotice, SelectionContext, SubagentState, TokenUsage,
    TurnOutput,
};
use crate::config::AiConfig;
use eframe::egui;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

static NEXT_JOB_ID: AtomicU64 = AtomicU64::new(1);

/// One entry rendered in the right-panel `💬 Chat` timeline (stateful chat turn or tool run).
#[derive(Clone, Debug)]
pub struct ChatEntry {
    pub job_id: u64,
    /// User message text (empty for pure tool invocations without an extra note).
    pub user_message: String,
    /// Optional tool display label (e.g., `"Grammar"`).
    pub action_label: Option<String>,
    /// Optional unified tool name (e.g., `"grammar"`) preserved for reruns.
    pub tool_name: Option<String>,
    /// Optional editor selection attached when this request was dispatched.
    pub selection: Option<SelectionContext>,
    /// Fully formatted prompt actually sent to the model (used for PMM storage and rerun).
    pub memory_user_prompt: String,
    /// Per-turn LLM outputs streamed independently (grouped inside one Assistant card).
    pub turns: Vec<TurnOutput>,
    /// Final assistant response text stored in PMM memory.
    pub response_text: String,
    pub status: AiStatus,
    /// Active retry countdown shown inline while waiting to retry a failed turn attempt.
    pub active_retry: Option<RetryNotice>,
    /// Forked sub-agents executed during this run (viewable in-card; never merged into PMM).
    pub subagents: Vec<SubagentState>,
    /// Whether this entry's turn is currently recorded inside `ConversationMemory` (PMM).
    pub in_memory: bool,
    pub steps: Vec<AgentStep>,
    pub usage: TokenUsage,
    pub timestamp: chrono::DateTime<chrono::Local>,
}

impl ChatEntry {
    /// Creates a new `Running` entry initialized from the active [`AiConfig`].
    #[allow(clippy::too_many_arguments)]
    pub fn new_running(
        job_id: u64,
        user_message: String,
        action_label: Option<String>,
        tool_name: Option<String>,
        selection: Option<SelectionContext>,
        memory_user_prompt: String,
        in_memory: bool,
        config: &AiConfig,
    ) -> Self {
        Self {
            job_id,
            user_message,
            action_label,
            tool_name,
            selection,
            memory_user_prompt,
            turns: Vec::new(),
            response_text: String::new(),
            status: AiStatus::Running,
            active_retry: None,
            subagents: Vec::new(),
            in_memory,
            steps: Vec::new(),
            usage: TokenUsage::from_config(config),
            timestamp: chrono::Local::now(),
        }
    }

    /// Yields turns that produced non-empty user-facing output in chronological order
    /// without allocating a temporary `Vec` on every UI frame.
    pub fn visible_turns(&self) -> impl Iterator<Item = &TurnOutput> {
        self.turns.iter().filter(|t| !t.content.trim().is_empty())
    }

    /// Returns the active turn's live thinking text and start timestamp only if that turn
    /// has not yet recorded a completed `Reasoning` step (preventing duplicate display across turns).
    pub fn active_turn_thinking(&self) -> Option<(usize, &str, Option<std::time::Instant>)> {
        let turn_out = self
            .turns
            .iter()
            .rev()
            .find(|t| !t.thinking.trim().is_empty())?;
        let already_logged = self
            .steps
            .iter()
            .any(|s| s.kind == crate::ai::AgentStepKind::Reasoning && s.turn == turn_out.turn);
        if already_logged {
            None
        } else {
            Some((turn_out.turn, turn_out.thinking.trim(), turn_out.started_at))
        }
    }

    /// Approximate heap bytes owned by this entry (for `RightTab::Monitor`).
    pub fn approx_bytes(&self) -> usize {
        let mut bytes = self.user_message.capacity()
            + self.memory_user_prompt.capacity()
            + self.response_text.capacity()
            + self.usage.approx_bytes()
            + self.turns.capacity() * size_of::<TurnOutput>()
            + self.steps.capacity() * size_of::<AgentStep>();
        if let Some(ref label) = self.action_label {
            bytes += label.capacity();
        }
        if let Some(ref name) = self.tool_name {
            bytes += name.capacity();
        }
        if let Some(ref sel) = self.selection {
            bytes += sel.approx_bytes();
        }
        if let Some(ref retry) = self.active_retry {
            bytes += retry.approx_bytes();
        }
        bytes += self.subagents.capacity() * size_of::<SubagentState>();
        for sub in &self.subagents {
            bytes += sub.approx_bytes();
        }
        for turn in &self.turns {
            bytes += turn.approx_bytes();
        }
        for step in &self.steps {
            bytes += step.approx_bytes();
        }
        bytes
    }
}

/// Complete runtime state for the right-panel Chat tab and its PMM history.
#[derive(Clone, Debug, Default)]
pub struct ChatState {
    pub entries: Vec<ChatEntry>,
    pub memory: ConversationMemory,
    pub input: String,
    /// Tracks a dismissed selection span so the pill stays hidden until the selection changes.
    pub dismissed_selection: Option<(usize, usize)>,
    pub available_models: Vec<String>,
    pub models_loading: bool,
    pub models_error: Option<String>,
    pub is_generating: bool,
    pub is_compressing: bool,
    pub compression_error: Option<String>,
    /// Generation snapshot captured when starting a compression job (prevents stale apply).
    compression_gen: u64,
    /// Shared per-`(endpoint, model)` retry cooldown gate across concurrent jobs and sub-agents.
    pub shared_cooldown: Arc<EndpointCooldown>,
    pub show_context_window: bool,
    /// Opens the Subagent Notes status window (`Notes` button beside `Memory`).
    pub show_notes_window: bool,
    /// Toggled by the `Subagent Note` button beside `Compress`; forces summary-only note manifests.
    pub force_subagent_notes: bool,
    /// Cached estimated token usage so per-frame UI bars avoid re-scanning PMM every frame.
    usage_cache: RefCell<Option<(ContextUsageKey, ContextUsageBreakdown)>>,
    /// Cached `(workspace_root, byte_len, checked_at)` for `.ccslips/AGENT_MEMORY.md`.
    memory_file_cache: RefCell<Option<(PathBuf, Option<u64>, Instant)>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ContextUsageKey {
    mem_len: usize,
    mem_gen: u64,
    compressed_count: usize,
    summary_len: usize,
    last_msg_len: usize,
    num_ctx: usize,
    has_document: bool,
    has_workspace: bool,
    sys_prompt_hash: u64,
    active_tool_bytes: usize,
}

impl ChatState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reconstructs visible `ChatEntry` timeline cards from `self.memory` after loading from DB.
    ///
    /// Pairs consecutive `user`/`assistant` messages (while also preserving an orphan leading
    /// `assistant` or trailing `user` message if trimming split a turn).
    pub fn restore_entries_from_memory(&mut self) {
        self.entries.clear();
        let msgs = self.memory.messages();
        let mut i = 0;
        while i < msgs.len() {
            let msg = &msgs[i];
            let (user_text, assistant_msg) = if msg.role == "user" {
                let next_asst = msgs.get(i + 1).filter(|m| m.role == "assistant");
                i += if next_asst.is_some() { 2 } else { 1 };
                (msg.content.clone().unwrap_or_default(), next_asst)
            } else {
                i += 1;
                (String::new(), Some(msg))
            };

            let (response_text, thinking) = match assistant_msg {
                Some(a) => (
                    a.content.clone().unwrap_or_default(),
                    a.thinking.clone().unwrap_or_default(),
                ),
                None => (String::new(), String::new()),
            };

            let job_id = NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed);
            let turns = if response_text.trim().is_empty() && thinking.trim().is_empty() {
                Vec::new()
            } else {
                vec![TurnOutput {
                    turn: 1,
                    thinking,
                    content: response_text.clone(),
                    started_at: None,
                }]
            };
            self.entries.push(ChatEntry {
                job_id,
                user_message: user_text.clone(),
                action_label: None,
                tool_name: None,
                selection: None,
                memory_user_prompt: user_text,
                turns,
                response_text,
                status: AiStatus::Done,
                active_retry: None,
                subagents: Vec::new(),
                in_memory: true,
                steps: Vec::new(),
                usage: TokenUsage::default(),
                timestamp: chrono::Local::now(),
            });
        }
    }

    /// Applies an [`AiEvent`] emitted by a background AI worker or model-listing request.
    ///
    /// Returns an optional `(is_error, log_message)` tuple for the Terminal tab.
    pub fn handle_event(&mut self, evt: AiEvent) -> Option<(bool, String)> {
        match evt {
            AiEvent::Started(entry) => {
                self.entries.push(*entry);
                self.is_generating = true;
                None
            }
            AiEvent::Delta {
                job_id,
                turn,
                thinking_delta,
                content_delta,
            } => {
                if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id) {
                    entry.active_retry = None;
                    let slot = if let Some(existing) =
                        entry.turns.iter_mut().rev().find(|t| t.turn == turn)
                    {
                        existing
                    } else {
                        entry.turns.push(TurnOutput {
                            turn,
                            started_at: Some(std::time::Instant::now()),
                            ..TurnOutput::default()
                        });
                        entry.turns.last_mut().unwrap()
                    };
                    if slot.started_at.is_none() {
                        slot.started_at = Some(std::time::Instant::now());
                    }
                    if !thinking_delta.is_empty() {
                        slot.thinking.push_str(&thinking_delta);
                    }
                    if !content_delta.is_empty() {
                        slot.content.push_str(&content_delta);
                    }
                }
                None
            }
            AiEvent::ResetTurn {
                job_id,
                turn,
                retry,
            } => {
                if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id) {
                    entry.active_retry = retry;
                    if let Some(slot) = entry.turns.iter_mut().rev().find(|t| t.turn == turn) {
                        slot.thinking.clear();
                        slot.content.clear();
                        slot.started_at = None;
                    }
                }
                None
            }
            AiEvent::Step {
                job_id,
                step,
                usage,
            } => {
                if step.summary == "memory" {
                    self.memory_file_cache.borrow_mut().take();
                }
                if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id) {
                    // Non-error step progress confirms the attempt succeeded after any prior retry wait.
                    if step.kind != crate::ai::AgentStepKind::Error {
                        entry.active_retry = None;
                    }
                    entry.steps.push(*step);
                    entry.usage = *usage;
                }
                None
            }
            AiEvent::SubagentStarted { job_id, state } => {
                if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id) {
                    if let Some(existing) = entry.subagents.iter_mut().find(|s| s.id == state.id) {
                        *existing = *state;
                    } else {
                        entry.subagents.push(*state);
                    }
                }
                None
            }
            AiEvent::SubagentStatus {
                job_id,
                sub_id,
                status_text,
                retry,
            } => {
                if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id)
                    && let Some(sub) = entry.subagents.iter_mut().find(|s| s.id == sub_id)
                {
                    sub.status_text = status_text;
                    sub.active_retry = retry;
                }
                None
            }
            AiEvent::SubagentStep {
                job_id,
                sub_id,
                step,
                usage,
            } => {
                if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id)
                    && let Some(sub) = entry.subagents.iter_mut().find(|s| s.id == sub_id)
                {
                    sub.steps.push(*step);
                    sub.usage = *usage;
                }
                None
            }
            AiEvent::SubagentFinished {
                job_id,
                sub_id,
                status,
                output,
                usage,
                raw_messages,
            } => {
                if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id)
                    && let Some(sub) = entry.subagents.iter_mut().find(|s| s.id == sub_id)
                {
                    sub.status = status;
                    sub.active_retry = None;
                    sub.output = output;
                    sub.usage = *usage;
                    sub.raw_messages = raw_messages;
                }
                None
            }
            AiEvent::SubagentNotesSaved {
                job_id,
                task_id,
                notes,
            } => {
                if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id) {
                    for (sub_id, sid_label, file_path, lines, bytes) in notes {
                        if let Some(sub) = entry.subagents.iter_mut().find(|s| s.id == sub_id) {
                            sub.task_id = Some(task_id.clone());
                            sub.subagent_note_id = Some(sid_label);
                            sub.note_file = Some(file_path);
                            sub.note_lines = lines;
                            sub.note_bytes = bytes;
                        }
                    }
                }
                None
            }
            AiEvent::Finished {
                job_id,
                status,
                response_text,
                usage,
            } => {
                let mut log_msg = None;
                if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id) {
                    entry.status = status;
                    entry.active_retry = None;
                    entry.usage = *usage;
                    // Ensure non-streamed error/final text is still visible as a turn section.
                    let resp_trimmed = response_text.trim();
                    let needs_turn = !resp_trimmed.is_empty()
                        && !entry.turns.iter().any(|t| t.content.trim() == resp_trimmed);
                    if needs_turn {
                        let next_turn = entry.usage.turns_used.max(1);
                        entry.turns.push(TurnOutput {
                            turn: next_turn,
                            thinking: String::new(),
                            content: response_text.clone(),
                            started_at: None,
                        });
                    }
                    let resp_len = response_text.len();
                    entry.response_text = response_text;
                    // Rebuild PMM in entry order so in-place reruns preserve chronology.
                    let needs_rebuild = entry.in_memory;
                    if status != AiStatus::Done {
                        entry.in_memory = false;
                    }
                    log_msg = Some(if status == AiStatus::Failed {
                        (true, format!("[AI] ❌ Failed: {}", entry.response_text))
                    } else {
                        (false, format!("[AI] ✅ Completed ({} chars)", resp_len))
                    });
                    if needs_rebuild {
                        self.rebuild_memory();
                    }
                }
                self.is_generating = self.entries.iter().any(|e| e.status == AiStatus::Running);
                log_msg
            }
            AiEvent::ModelsLoaded { models } => {
                self.models_loading = false;
                match models {
                    Ok(list) => {
                        self.available_models = list;
                        self.models_error = None;
                        Some((
                            false,
                            format!("[AI] 📦 Loaded {} model(s)", self.available_models.len()),
                        ))
                    }
                    Err(err) => {
                        self.models_error = Some(err.clone());
                        Some((true, format!("[AI] ⚠ Failed to list models: {}", err)))
                    }
                }
            }
            AiEvent::CompressionFinished {
                generation,
                summary,
                strategy,
                covered_count,
                fallback_error,
            } => {
                if generation != self.compression_gen || generation != self.memory.generation() {
                    if generation == self.compression_gen {
                        self.is_compressing = false;
                    }
                    return Some((
                        false,
                        "[AI] Discarded stale compression result (memory changed while compacting)"
                            .to_string(),
                    ));
                }
                self.is_compressing = false;
                if summary.trim().is_empty() {
                    let msg = fallback_error
                        .unwrap_or_else(|| "Compression returned empty summary".to_string());
                    self.compression_error = Some(msg.clone());
                    Some((true, format!("[AI] Compression failed: {}", msg)))
                } else {
                    self.memory
                        .set_compression(summary, covered_count, &strategy);
                    self.compression_error = fallback_error.clone();
                    let note = if let Some(ref err) = fallback_error {
                        format!(
                            "[AI] Compressed {} msg via extractive fallback (LLM error: {})",
                            covered_count, err
                        )
                    } else {
                        format!(
                            "[AI] Compressed {} PMM message(s) ({})",
                            covered_count, strategy
                        )
                    };
                    Some((fallback_error.is_some(), note))
                }
            }
        }
    }

    /// Computes estimated per-category context usage against `config.num_ctx`, reusing the
    /// cached result when PMM history, compression state, prompt, and active tool steps match.
    ///
    /// Only counts `Tool` step tokens from currently `Running` entries because completed
    /// prior turns' tool outputs are kept only in debug UI and never re-sent in PMM.
    pub fn context_usage(
        &self,
        config: &AiConfig,
        has_document: bool,
        has_workspace: bool,
    ) -> ContextUsageBreakdown {
        let active_tool_bytes: usize = self
            .entries
            .iter()
            .filter(|e| e.status == AiStatus::Running)
            .flat_map(|e| e.steps.iter())
            .filter(|s| s.kind == crate::ai::AgentStepKind::Tool)
            .map(|s| s.detail.len())
            .sum();
        let mut hasher = DefaultHasher::new();
        config.system_prompt.hash(&mut hasher);
        let key = ContextUsageKey {
            mem_len: self.memory.len(),
            mem_gen: self.memory.generation(),
            compressed_count: self.memory.compressed_count(),
            summary_len: self.memory.compressed_summary().map_or(0, str::len),
            last_msg_len: self
                .memory
                .messages()
                .last()
                .and_then(|m| m.content.as_deref())
                .map_or(0, str::len),
            num_ctx: config.num_ctx,
            has_document,
            has_workspace,
            sys_prompt_hash: hasher.finish(),
            active_tool_bytes,
        };
        if let Some((cached_key, cached)) = *self.usage_cache.borrow()
            && cached_key == key
        {
            return cached;
        }

        let sys_prompt = plan_phase_prompt(&config.system_prompt, None, false, false);
        let sys_tools = if has_document || has_workspace {
            let mut excl = Vec::new();
            push_unavailable_tools(&mut excl, has_document, has_workspace);
            tool_guidelines_for(ToolCaller::Main, None, &excl)
        } else {
            String::new()
        };
        let tool_tokens: usize = self
            .entries
            .iter()
            .filter(|e| e.status == AiStatus::Running)
            .flat_map(|e| e.steps.iter())
            .filter(|s| s.kind == crate::ai::AgentStepKind::Tool)
            .map(|s| estimate_tokens(&s.detail))
            .sum();
        let computed = ContextUsageBreakdown::compute(
            &self.memory,
            &sys_prompt,
            &sys_tools,
            tool_tokens,
            config.num_ctx,
        );
        *self.usage_cache.borrow_mut() = Some((key, computed));
        computed
    }

    /// Manually inserts a completed stateless entry's prompt and response into PMM history.
    pub fn add_entry_to_memory(&mut self, job_id: u64) -> bool {
        let Some(idx) = self.entries.iter().position(|e| e.job_id == job_id) else {
            return false;
        };
        if self.entries[idx].in_memory || self.entries[idx].status != AiStatus::Done {
            return false;
        }
        let prior_msgs = count_memory_messages(&self.entries[..idx]);
        let comp_end = self.memory.dropped_leading_count + self.memory.compressed_count();
        // Inserting an older turn inside the trimmed or compressed prefix invalidates the checkpoint.
        if prior_msgs < comp_end {
            self.memory.reset_compression();
        }
        self.entries[idx].in_memory = true;
        self.rebuild_memory();
        true
    }

    /// Collects temporary `egui::Context` expand-toggle IDs associated with current chat entries
    /// so callers can remove them cleanly when clearing the timeline.
    pub fn collect_ui_toggle_ids(&self) -> Vec<eframe::egui::Id> {
        let mut ids = Vec::new();
        for entry in &self.entries {
            for sub in &entry.subagents {
                ids.push(eframe::egui::Id::new((
                    "ai_subagent_expanded",
                    entry.job_id,
                    sub.id,
                )));
            }
            for turn in &entry.turns {
                ids.push(eframe::egui::Id::new((
                    "ai_live_think_expanded",
                    entry.job_id,
                    turn.turn,
                )));
            }
        }
        ids
    }

    /// Clears both UI entries and PMM conversation memory.
    pub fn clear_all(&mut self) {
        self.entries.clear();
        self.entries.shrink_to(0);
        self.memory.clear();
        self.is_generating = false;
        self.is_compressing = false;
        self.compression_gen = self.memory.generation();
        self.compression_error = None;
        *self.usage_cache.borrow_mut() = None;
        self.memory_file_cache.borrow_mut().take();
    }

    /// Rebuilds PMM history in chronological order from completed `in_memory` entries,
    /// preserving any active compression checkpoint only if no leading messages were trimmed away.
    pub fn rebuild_memory(&mut self) {
        let next_gen = self.memory.generation().wrapping_add(1);
        let comp = self.snapshot_compression();
        let skip_leading = if comp.is_some() {
            self.memory.dropped_leading_count
        } else {
            0
        };
        let (mut mem, _dropped_prefix) = build_memory_from_entries_with_compression(
            &self.entries,
            self.memory.max_messages,
            self.memory.max_chars,
            comp,
            skip_leading,
        );
        mem.dropped_leading_count = mem.dropped_leading_count.saturating_add(skip_leading);
        // Keep `generation` monotonic across rebuilds so in-flight compressions cannot match stale state.
        mem.set_min_generation(next_gen);
        self.memory = mem;
        *self.usage_cache.borrow_mut() = None;
    }

    /// Returns the cached byte length of `.ccslips/AGENT_MEMORY.md` under `workspace_root`,
    /// refreshing on workspace change, immediately after any `memory` tool step, or every 2 s.
    pub fn agent_memory_size(&self, workspace_root: &Path) -> Option<u64> {
        const TTL: Duration = Duration::from_secs(2);
        let now = Instant::now();
        if let Some((ref cached_root, size, checked_at)) = *self.memory_file_cache.borrow()
            && cached_root == workspace_root
            && now.duration_since(checked_at) < TTL
        {
            return size;
        }
        let path = crate::ai::tools::memory::agent_memory_path(workspace_root);
        let size = std::fs::metadata(&path)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len());
        *self.memory_file_cache.borrow_mut() = Some((workspace_root.to_path_buf(), size, now));
        size
    }

    fn snapshot_compression(&self) -> Option<(String, usize, String)> {
        let summary = self.memory.compressed_summary()?;
        let count = self.memory.compressed_count();
        if count == 0 {
            return None;
        }
        let strategy = self
            .memory
            .compression_strategy()
            .unwrap_or("hybrid-llm")
            .to_string();
        Some((summary.to_string(), count, strategy))
    }

    /// Approximate heap bytes for `RightTab::Monitor` (entries + PMM + model list).
    pub fn approx_bytes(&self) -> usize {
        let mut bytes = self.memory.approx_bytes()
            + self.input.capacity()
            + self.models_error.as_ref().map_or(0, String::capacity)
            + self.compression_error.as_ref().map_or(0, String::capacity)
            + self
                .memory_file_cache
                .borrow()
                .as_ref()
                .map_or(0, |(p, _, _)| p.capacity())
            + self.entries.capacity() * size_of::<ChatEntry>()
            + self.available_models.capacity() * size_of::<String>();
        for model in &self.available_models {
            bytes += model.capacity();
        }
        for entry in &self.entries {
            bytes += entry.approx_bytes();
        }
        bytes
    }
}

/// Counts how many PMM messages completed `in_memory` entries contribute.
fn count_memory_messages(entries: &[ChatEntry]) -> usize {
    let mut count = 0usize;
    for entry in entries {
        if entry.in_memory && entry.status == AiStatus::Done {
            if !entry.memory_user_prompt.trim().is_empty() {
                count += 1;
            }
            if !entry.response_text.trim().is_empty() {
                count += 1;
            }
        }
    }
    count
}

/// Builds a bounded [`ConversationMemory`] from completed `in_memory` entries, applying any
/// valid compression checkpoint *before* trimming so already-compressed rows exceeding
/// `max_chars` survive (matching `ConversationMemory::restore_with_compression`).
fn build_memory_from_entries_with_compression(
    entries: &[ChatEntry],
    max_messages: usize,
    max_chars: usize,
    compression: Option<(String, usize, String)>,
    skip_leading: usize,
) -> (ConversationMemory, usize) {
    let mut messages = Vec::new();
    for entry in entries {
        if entry.in_memory && entry.status == AiStatus::Done {
            if !entry.memory_user_prompt.trim().is_empty() {
                messages.push(OllamaMessage::with_role_and_content(
                    "user",
                    entry.memory_user_prompt.clone(),
                ));
            }
            if !entry.response_text.trim().is_empty() {
                messages.push(OllamaMessage::with_role_and_content(
                    "assistant",
                    entry.response_text.clone(),
                ));
            }
        }
    }
    if skip_leading > 0 && skip_leading <= messages.len() {
        messages.drain(..skip_leading);
    }
    let inserted = messages.len();
    let valid_comp = compression.filter(|(summary, count, _)| {
        !summary.trim().is_empty() && *count > 0 && *count <= inserted
    });
    let mut mem = ConversationMemory::new(max_messages, max_chars);
    mem.restore_with_compression(messages, valid_comp);
    let dropped = inserted.saturating_sub(mem.len());
    (mem, dropped)
}

/// Spawns [`run_agent_request`] on a dedicated background worker thread.
#[allow(clippy::too_many_arguments)]
fn spawn_agent_job(
    job_id: u64,
    config: AiConfig,
    history: Vec<OllamaMessage>,
    user_prompt: String,
    document_context: Option<(String, usize, usize, bool)>,
    workspace_context: Option<WorkspaceContext>,
    direct_tool_name: Option<String>,
    force_subagent_notes: bool,
    cooldown: Arc<EndpointCooldown>,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    thread::spawn(move || {
        run_agent_request(AgentRequest {
            job_id,
            config,
            history,
            user_prompt,
            document_context,
            workspace_context,
            direct_tool_name,
            force_subagent_notes,
            cooldown,
            tx,
            egui_ctx,
        });
    });
}

/// Dispatches a stateful Chat request (General Chat, Cursor-aware Chat, or Contextual Chat).
#[allow(clippy::too_many_arguments)]
pub fn send_chat_message(
    chat: &mut ChatState,
    config: AiConfig,
    user_message: String,
    selection: Option<SelectionContext>,
    document_context: Option<(String, usize, usize, bool)>,
    workspace_context: Option<WorkspaceContext>,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    chat.memory
        .update_limits(config.pmm_max_messages, config.pmm_max_chars);
    let history = chat.memory.effective_history();
    chat.is_generating = true;
    dispatch_request(
        config,
        history,
        true,
        None,
        user_message,
        selection,
        document_context,
        workspace_context,
        chat.force_subagent_notes,
        Arc::clone(&chat.shared_cooldown),
        tx,
        egui_ctx,
    );
}

/// Dispatches a unified prompt-only tool (e.g., `Grammar`) using the agentic prompt
/// plus `tool.followup_prompt`.
///
/// Respects `tool.stateless_by_default`: when `true`, PMM history is bypassed and the
/// resulting card exposes a manual `+ Add to Memory` button.
#[allow(clippy::too_many_arguments)]
pub fn run_tool(
    chat: &mut ChatState,
    tool: &ToolSpec,
    config: AiConfig,
    user_note: String,
    selection: Option<SelectionContext>,
    document_context: Option<(String, usize, usize, bool)>,
    workspace_context: Option<WorkspaceContext>,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    chat.memory
        .update_limits(config.pmm_max_messages, config.pmm_max_chars);
    let stateful = !tool.stateless_by_default;
    let history = if stateful {
        chat.memory.effective_history()
    } else {
        Vec::new()
    };
    chat.is_generating = true;
    dispatch_request(
        config,
        history,
        stateful,
        Some(tool),
        user_note,
        selection,
        document_context,
        workspace_context,
        chat.force_subagent_notes,
        Arc::clone(&chat.shared_cooldown),
        tx,
        egui_ctx,
    );
}

/// Drops an existing entry's output from both Chat and PMM and reruns it in-place
/// using the current `config` (model & Think settings).
#[allow(clippy::too_many_arguments)]
pub fn rerun_entry(
    chat: &mut ChatState,
    job_id: u64,
    config: AiConfig,
    document_context: Option<(String, usize, usize, bool)>,
    workspace_context: Option<WorkspaceContext>,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) -> bool {
    let Some(idx) = chat.entries.iter().position(|e| e.job_id == job_id) else {
        return false;
    };
    let old = chat.entries[idx].clone();
    let new_job_id = NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed);

    chat.memory
        .update_limits(config.pmm_max_messages, config.pmm_max_chars);

    let prior_msgs = count_memory_messages(&chat.entries[..idx]);
    let comp_end = chat.memory.dropped_leading_count + chat.memory.compressed_count();
    // Rerunning a turn inside the trimmed or compressed prefix invalidates that checkpoint.
    if old.in_memory && prior_msgs < comp_end {
        chat.memory.reset_compression();
    }

    let history = if old.in_memory {
        let comp = chat.snapshot_compression();
        let skip_leading = if comp.is_some() {
            chat.memory.dropped_leading_count
        } else {
            0
        };
        let (prior_mem, _dropped_prefix) = build_memory_from_entries_with_compression(
            &chat.entries[..idx],
            config.pmm_max_messages,
            config.pmm_max_chars,
            comp,
            skip_leading,
        );
        prior_mem.effective_history()
    } else {
        Vec::new()
    };

    chat.entries[idx] = ChatEntry::new_running(
        new_job_id,
        old.user_message,
        old.action_label,
        old.tool_name.clone(),
        old.selection,
        old.memory_user_prompt.clone(),
        old.in_memory,
        &config,
    );
    chat.rebuild_memory();
    chat.is_generating = true;
    egui_ctx.request_repaint();

    spawn_agent_job(
        new_job_id,
        config,
        history,
        old.memory_user_prompt,
        document_context,
        workspace_context,
        old.tool_name,
        chat.force_subagent_notes,
        Arc::clone(&chat.shared_cooldown),
        tx,
        egui_ctx,
    );
    true
}

#[allow(clippy::too_many_arguments)]
fn dispatch_request(
    config: AiConfig,
    history: Vec<OllamaMessage>,
    in_memory: bool,
    tool: Option<&ToolSpec>,
    user_message: String,
    selection: Option<SelectionContext>,
    document_context: Option<(String, usize, usize, bool)>,
    workspace_context: Option<WorkspaceContext>,
    force_subagent_notes: bool,
    cooldown: Arc<EndpointCooldown>,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    let job_id = NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed);
    let sel_text = selection.as_ref().map(|s| s.text.as_str());
    let tool_prompt = tool.map(|t| t.followup_prompt);
    let memory_user_prompt = build_user_prompt(sel_text, &user_message, tool_prompt);

    let tool_name = tool.map(|t| t.name.to_string());
    let initial = ChatEntry::new_running(
        job_id,
        user_message,
        tool.map(|t| t.label.to_string()),
        tool_name.clone(),
        selection,
        memory_user_prompt.clone(),
        in_memory,
        &config,
    );
    let _ = tx.send(AiEvent::Started(Box::new(initial)));
    egui_ctx.request_repaint();

    spawn_agent_job(
        job_id,
        config,
        history,
        memory_user_prompt,
        document_context,
        workspace_context,
        tool_name,
        force_subagent_notes,
        cooldown,
        tx,
        egui_ctx,
    );
}

/// Runs hybrid two-stage compression over all current PMM messages (leaving original Chat
/// timeline cards and `.ccslips/ccslips.db` rows completely untouched).
///
/// Stage 1 filters out redundant tool boilerplate/system prompts/long excerpts and prepares
/// an extractive fallback digest; Stage 2 summarizes the filtered text with `Think: Off` and
/// `tools: None`, falling back to Stage 1's digest if the endpoint call fails.
pub fn compress_pmm_memory(
    chat: &mut ChatState,
    mut config: AiConfig,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    if chat.is_compressing || chat.memory.uncompressed_messages().is_empty() {
        return;
    }

    let generation = chat.memory.generation();
    let prior_summary = chat.memory.compressed_summary().map(str::to_string);
    let covered_count = chat.memory.len();
    let uncompressed = chat.memory.uncompressed_messages().to_vec();
    let filtered = build_filtered_context(prior_summary.as_deref(), &uncompressed);

    // Keep summarization fast and inexpensive (no thinking tokens or tool schemas).
    config.think = false;
    config.think_effort = "off".to_string();
    chat.is_compressing = true;
    chat.compression_gen = generation;
    chat.compression_error = None;
    egui_ctx.request_repaint();

    thread::spawn(move || {
        let msgs = [
            OllamaMessage::with_role_and_content("system", compression_system_prompt()),
            OllamaMessage::with_role_and_content("user", filtered.llm_input),
        ];

        let llm_res = ActiveClient::from_config(&config)
            .and_then(|client| client.chat_stream(&msgs, None, |_think, _content| {}));

        let (summary, strategy, fallback_error) = match llm_res {
            Ok(resp) => {
                let text = resp.message.content.unwrap_or_default();
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    (
                        filtered.extractive_fallback,
                        "extractive-fallback".to_string(),
                        Some("LLM returned empty summary; used extractive digest.".to_string()),
                    )
                } else {
                    (trimmed.to_string(), "hybrid-llm".to_string(), None)
                }
            }
            Err(err) => (
                filtered.extractive_fallback,
                "extractive-fallback".to_string(),
                Some(err.to_string()),
            ),
        };

        let _ = tx.send(AiEvent::CompressionFinished {
            generation,
            summary,
            strategy,
            covered_count,
            fallback_error,
        });
        egui_ctx.request_repaint();
    });
}

/// Queries available models on a background thread (`/api/tags` for Ollama, `/models` for
/// OpenAI-compatible endpoints) and posts [`AiEvent::ModelsLoaded`].
pub fn refresh_models(
    chat: &mut ChatState,
    config: AiConfig,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    if chat.models_loading {
        return;
    }
    chat.models_loading = true;
    chat.models_error = None;
    thread::spawn(move || {
        let result = ActiveClient::from_config(&config)
            .and_then(|client| client.list_models())
            .map_err(|e| e.to_string());
        let _ = tx.send(AiEvent::ModelsLoaded { models: result });
        egui_ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_entries_from_memory_pairs_turns_and_handles_orphan_assistant() {
        let mut chat = ChatState::new();
        chat.memory
            .push_message(OllamaMessage::with_role_and_content("assistant", "orphan"));
        chat.memory.push_turn("q1".into(), "a1".into());
        chat.memory.push_turn("q2".into(), "a2".into());

        chat.restore_entries_from_memory();
        assert_eq!(chat.entries.len(), 3);
        assert_eq!(chat.entries[0].user_message, "");
        assert_eq!(chat.entries[0].response_text, "orphan");
        assert_eq!(chat.entries[1].user_message, "q1");
        assert_eq!(chat.entries[1].response_text, "a1");
        assert_eq!(chat.entries[2].user_message, "q2");
        assert_eq!(chat.entries[2].response_text, "a2");
        assert!(
            chat.entries
                .iter()
                .all(|e| e.in_memory && e.status == AiStatus::Done)
        );
        assert!(chat.entries[1].visible_turns().count() == 1);

        let gen_before = chat.memory.generation();
        chat.rebuild_memory();
        assert_eq!(chat.memory.len(), 5);
        assert!(chat.memory.generation() > gen_before);
    }
}
