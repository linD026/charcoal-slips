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
use std::collections::VecDeque;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

static NEXT_JOB_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_SUMMARY_REQ_ID: AtomicU64 = AtomicU64::new(1);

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
    /// True while queued in `ChatState::pending_queue` waiting for the active run to finish.
    pub pending: bool,
    /// True after the user clicked Stop on this active run while the worker unwinds.
    pub stop_requested: bool,
    /// True after the run terminated via user Stop (pairs with `status == AiStatus::Failed`).
    pub stopped: bool,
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
            pending: false,
            stop_requested: false,
            stopped: false,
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

/// Deferred job waiting in `ChatState::pending_queue` until the active worker finishes.
#[derive(Clone, Debug)]
struct QueuedJob {
    job_id: u64,
    session_id: String,
    config: AiConfig,
    user_prompt: String,
    document_context: Option<(String, usize, usize, bool)>,
    workspace_context: Option<WorkspaceContext>,
    direct_tool_name: Option<String>,
    force_subagent_notes: bool,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
}

impl QueuedJob {
    fn approx_bytes(&self) -> usize {
        let doc_bytes = self
            .document_context
            .as_ref()
            .map_or(0, |(s, _, _, _)| s.capacity());
        let ws_bytes = self.workspace_context.as_ref().map_or(0, |ws| {
            ws.root.capacity()
                + ws.session_id.capacity()
                + ws.open_buffers
                    .iter()
                    .map(|(k, v)| k.capacity() + v.capacity())
                    .sum::<usize>()
        });
        self.session_id.capacity()
            + self.user_prompt.capacity()
            + self.direct_tool_name.as_ref().map_or(0, String::capacity)
            + doc_bytes
            + ws_bytes
    }
}

/// Complete runtime state for the right-panel Chat tab and its PMM history.
#[derive(Clone, Debug)]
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
    /// Cooperative cancel token for the single active background job `(job_id, cancel)`.
    active_cancel: Option<(u64, Arc<AtomicBool>)>,
    /// FIFO queue of pending requests dispatched one at a time after the active run finishes.
    pending_queue: VecDeque<QueuedJob>,
    pub is_compressing: bool,
    pub compression_error: Option<String>,
    /// Generation snapshot captured when starting a compression job (prevents stale apply).
    compression_gen: u64,
    /// Shared per-`(endpoint, model)` retry cooldown gate across concurrent jobs and sub-agents.
    pub shared_cooldown: Arc<EndpointCooldown>,
    pub show_context_window: bool,
    /// Opens the Subagent Notes status window (`Notes` button beside `Memory`).
    pub show_notes_window: bool,
    /// Opens the Session Ledger floating window (top-right `Sessions` button beside `Perf` on `Chat`).
    pub show_sessions_window: bool,
    /// Active session metadata persisted to `ai_sessions` on switch and exit.
    pub active_session: crate::ai::sessions::SessionMeta,
    /// Cached list of sessions displayed inside the Session Ledger window.
    pub sessions_list: Vec<crate::ai::sessions::SessionMeta>,
    /// Currently inspected session ID inside the Session Ledger window.
    pub selected_session_id: String,
    /// Filter query typed inside the Session Ledger search box.
    pub session_search: String,
    /// Draft tag text typed into the inspector's `+ tag` input.
    pub session_new_tag: String,
    /// Pending 1-click delete confirmation target session ID.
    pub session_confirm_delete: Option<String>,
    /// In-flight background session summary request target ID, if any.
    pub summarizing_session_id: Option<String>,
    /// Cooperative cancel token `(session_id, request_id, flag)` for the active background summary.
    session_summary_cancel: Option<(String, u64, Arc<AtomicBool>)>,
    /// Last error `(session_id, message)` from a failed session summary request.
    pub session_summary_error: Option<(String, String)>,
    /// Toggled by the `Subagent Note` button beside `Compress`; forces summary-only note manifests.
    pub force_subagent_notes: bool,
    /// Cached estimated token usage so per-frame UI bars avoid re-scanning PMM every frame.
    usage_cache: RefCell<Option<(ContextUsageKey, ContextUsageBreakdown)>>,
    /// Cached `(workspace_root, byte_len, checked_at)` for `.ccslips/AGENT_MEMORY.md`.
    memory_file_cache: RefCell<Option<(PathBuf, Option<u64>, Instant)>>,
}

impl Default for ChatState {
    fn default() -> Self {
        let main = crate::ai::sessions::SessionMeta::new_empty(
            crate::ai::sessions::DEFAULT_SESSION_ID,
            crate::ai::sessions::DEFAULT_SESSION_TITLE,
            true,
        );
        Self {
            entries: Vec::new(),
            memory: ConversationMemory::default(),
            input: String::new(),
            dismissed_selection: None,
            available_models: Vec::new(),
            models_loading: false,
            models_error: None,
            is_generating: false,
            active_cancel: None,
            pending_queue: VecDeque::new(),
            is_compressing: false,
            compression_error: None,
            compression_gen: 0,
            shared_cooldown: Arc::new(EndpointCooldown::default()),
            show_context_window: false,
            show_notes_window: false,
            show_sessions_window: false,
            selected_session_id: main.id.clone(),
            sessions_list: vec![main.clone()],
            active_session: main,
            session_search: String::new(),
            session_new_tag: String::new(),
            session_confirm_delete: None,
            summarizing_session_id: None,
            session_summary_cancel: None,
            session_summary_error: None,
            force_subagent_notes: false,
            usage_cache: RefCell::new(None),
            memory_file_cache: RefCell::new(None),
        }
    }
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

    /// Returns the ID of the currently active session.
    pub fn active_session_id(&self) -> &str {
        &self.active_session.id
    }

    /// Returns `true` when generation, PMM compression, or queued pending requests are active.
    pub fn is_busy(&self) -> bool {
        self.is_generating || self.is_compressing || !self.pending_queue.is_empty()
    }

    /// Cancels an active background session summary (for `session_id` if given, or any if `None`).
    pub fn cancel_session_summary(&mut self, session_id: Option<&str>) {
        let matches = match (&self.session_summary_cancel, session_id) {
            (Some((id, _, _)), Some(target)) => id == target,
            (Some(_), None) => true,
            _ => false,
        };
        if matches && let Some((_, _, flag)) = self.session_summary_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        let clear_id = match (&self.summarizing_session_id, session_id) {
            (Some(id), Some(target)) => id == target,
            (Some(_), None) => true,
            _ => false,
        };
        if clear_id {
            self.summarizing_session_id = None;
        }
    }

    /// Returns `true` if a `SessionSummaryFinished` event should be accepted and persisted.
    pub fn should_accept_summary(
        &self,
        session_id: &str,
        request_id: u64,
        cancelled: bool,
    ) -> bool {
        if cancelled {
            return false;
        }
        let exists = self.active_session.id == session_id
            || self.sessions_list.iter().any(|s| s.id == session_id);
        if !exists {
            return false;
        }
        if request_id == 0 {
            return true;
        }
        self.session_summary_cancel
            .as_ref()
            .is_some_and(|(id, req_id, _)| id == session_id && *req_id == request_id)
    }

    /// Sorts `sessions_list` in canonical DB order (`pinned DESC, updated_at DESC`).
    pub fn sort_sessions_list(&mut self) {
        self.sessions_list.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
    }

    /// Mirrors `active_session` stats (`token_count`, `msg_count`, previews, optional `updated_at`)
    /// into its `sessions_list` slot in a single pass, inserting the slot if missing.
    pub fn mirror_active_stats_to_list(&mut self, bump_updated_at: bool) {
        let active_id = self.active_session.id.as_str();
        if let Some(slot) = self.sessions_list.iter_mut().find(|s| s.id == active_id) {
            slot.token_count = self.active_session.token_count;
            slot.msg_count = self.active_session.msg_count;
            slot.preview_user = self.active_session.preview_user.clone();
            slot.preview_assistant = self.active_session.preview_assistant.clone();
            if bump_updated_at {
                slot.updated_at = self.active_session.updated_at.clone();
            }
            slot.is_active = true;
        } else {
            self.sessions_list.insert(0, self.active_session.clone());
        }
    }

    /// Refreshes the active session's cached `token_count`, `msg_count`, and preview snippets
    /// from `self.memory`, mirroring only stats (never clobbering unblurred title/description/tags).
    pub fn sync_active_session_from_memory(&mut self, bump_updated_at: bool) {
        self.active_session
            .refresh_stats_from_memory(&self.memory, bump_updated_at);
        self.mirror_active_stats_to_list(bump_updated_at);
        if bump_updated_at {
            self.sort_sessions_list();
        }
    }

    /// Reconstructs visible `ChatEntry` timeline cards from `self.memory` after loading from DB.
    ///
    /// Pairs consecutive `user`/`assistant` messages (while also preserving an orphan leading
    /// `assistant` or trailing `user` message if trimming split a turn).
    pub fn restore_entries_from_memory(&mut self) {
        self.entries.clear();
        self.memory.dropped_leading_count = 0;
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
                pending: false,
                stop_requested: false,
                stopped: false,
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
                stopped,
                response_text,
                usage,
            } => {
                let mut log_msg = None;
                if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id) {
                    entry.status = status;
                    entry.pending = false;
                    entry.stop_requested = false;
                    entry.stopped = stopped;
                    entry.active_retry = None;
                    entry.usage = *usage;
                    // Safety net: ensure no sub-agent stays visually stuck on `Running` after Stop.
                    if stopped {
                        for sub in &mut entry.subagents {
                            if sub.status == AiStatus::Running {
                                sub.status = AiStatus::Failed;
                                sub.status_text = "Stopped".to_string();
                                sub.active_retry = None;
                            }
                        }
                    }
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
                    if status != AiStatus::Done || stopped {
                        entry.in_memory = false;
                    }
                    log_msg = Some(if stopped {
                        (false, "[AI] Stopped by user".to_string())
                    } else if status == AiStatus::Failed {
                        (true, format!("[AI] ❌ Failed: {}", entry.response_text))
                    } else {
                        (false, format!("[AI] ✅ Completed ({} chars)", resp_len))
                    });
                    if needs_rebuild {
                        self.rebuild_memory();
                        self.sync_active_session_from_memory(status == AiStatus::Done && !stopped);
                    }
                }
                if self
                    .active_cancel
                    .as_ref()
                    .is_some_and(|(id, _)| *id == job_id)
                {
                    self.active_cancel = None;
                }
                self.start_next_pending_if_idle();
                self.is_generating = self.active_cancel.is_some();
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
            AiEvent::SessionSummaryFinished {
                session_id,
                request_id,
                cancelled,
                result,
            } => {
                if request_id > 0 {
                    // Ignore stale or superseded background summaries without touching newer state.
                    let matches_active = self
                        .session_summary_cancel
                        .as_ref()
                        .is_some_and(|(id, req_id, _)| id == &session_id && *req_id == request_id);
                    if !matches_active {
                        return None;
                    }
                    self.session_summary_cancel = None;
                    if self.summarizing_session_id.as_deref() == Some(session_id.as_str()) {
                        self.summarizing_session_id = None;
                    }
                    if cancelled {
                        return None;
                    }
                } else {
                    // Direct chat-tool summary supersedes any in-flight background button summary.
                    self.cancel_session_summary(Some(&session_id));
                }

                let exists = self.active_session.id == session_id
                    || self.sessions_list.iter().any(|s| s.id == session_id);
                if !exists || cancelled {
                    return None;
                }
                match result {
                    Ok((title, description)) => {
                        if self
                            .session_summary_error
                            .as_ref()
                            .is_some_and(|(id, _)| id == &session_id)
                        {
                            self.session_summary_error = None;
                        }
                        let now = crate::ai::sessions::now_rfc3339();
                        if self.active_session.id == session_id {
                            self.active_session.title = title.clone();
                            self.active_session.description = description.clone();
                            self.active_session.updated_at = now.clone();
                        }
                        if let Some(meta) =
                            self.sessions_list.iter_mut().find(|s| s.id == session_id)
                        {
                            meta.title = title.clone();
                            meta.description = description.clone();
                            meta.updated_at = now;
                        }
                        self.sort_sessions_list();
                        Some((false, format!("[AI] Summarized session as \"{}\"", title)))
                    }
                    Err(err) => {
                        self.session_summary_error = Some((session_id, err.clone()));
                        Some((true, format!("[AI] Session summary failed: {}", err)))
                    }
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
            .filter(|e| e.status == AiStatus::Running && !e.pending)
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
            .filter(|e| e.status == AiStatus::Running && !e.pending)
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

    /// Number of queued requests waiting behind the active run.
    pub fn pending_count(&self) -> usize {
        self.pending_queue.len()
    }

    /// Cancels either a queued pending card (immediately, without hitting the LLM) or the
    /// active running job (setting its cooperative cancel token and marking `stop_requested`).
    /// Returns `Some(true)` if a pending job was cancelled, `Some(false)` if an active job was
    /// signalled to stop, or `None` if `job_id` is neither active nor pending.
    pub fn cancel_job(&mut self, job_id: u64) -> Option<bool> {
        if let Some(pos) = self.pending_queue.iter().position(|j| j.job_id == job_id) {
            self.pending_queue.remove(pos);
            if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id) {
                entry.pending = false;
                entry.stop_requested = false;
                entry.stopped = true;
                entry.status = AiStatus::Failed;
                entry.in_memory = false;
            }
            return Some(true);
        }
        if let Some((active_id, ref cancel)) = self.active_cancel
            && active_id == job_id
        {
            cancel.store(true, Ordering::Relaxed);
            if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.job_id == job_id) {
                entry.stop_requested = true;
            }
            return Some(false);
        }
        None
    }

    /// Immediately signals active/pending chat jobs to stop without touching unrelated
    /// background session summaries.
    pub fn cancel_active_chat_jobs(&mut self) {
        if let Some((_, cancel)) = self.active_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.pending_queue.clear();
        self.is_generating = false;
    }

    /// Immediately signals any active background job and session summary to stop and drops all
    /// pending jobs. Safe to call on `Clear` and app exit.
    pub fn cancel_all(&mut self) {
        self.cancel_active_chat_jobs();
        self.cancel_session_summary(None);
    }

    /// Dequeues and spawns the next FIFO pending job when no background job is active.
    /// Builds PMM history fresh at dispatch time so queued turns see prior completed replies.
    fn start_next_pending_if_idle(&mut self) {
        while self.active_cancel.is_none() {
            let Some(job) = self.pending_queue.pop_front() else {
                self.is_generating = false;
                return;
            };
            let Some(idx) = self.entries.iter().position(|e| e.job_id == job.job_id) else {
                continue;
            };
            let entry_in_memory = self.entries[idx].in_memory;
            self.memory
                .update_limits(job.config.pmm_max_messages, job.config.pmm_max_chars);
            let history = if entry_in_memory {
                let comp = self.snapshot_compression();
                let skip_leading = if comp.is_some() {
                    self.memory.dropped_leading_count
                } else {
                    0
                };
                let (prior_mem, _dropped_prefix) = build_memory_from_entries_with_compression(
                    &self.entries[..idx],
                    job.config.pmm_max_messages,
                    job.config.pmm_max_chars,
                    comp,
                    skip_leading,
                );
                prior_mem.effective_history()
            } else {
                Vec::new()
            };

            let cancel = Arc::new(AtomicBool::new(false));
            self.entries[idx].pending = false;
            self.entries[idx].stop_requested = false;
            self.entries[idx].stopped = false;
            self.entries[idx].status = AiStatus::Running;
            self.entries[idx].usage = TokenUsage::from_config(&job.config);
            self.active_cancel = Some((job.job_id, Arc::clone(&cancel)));
            self.is_generating = true;
            job.egui_ctx.request_repaint();

            spawn_agent_job(
                job.job_id,
                job.session_id,
                job.config,
                history,
                job.user_prompt,
                job.document_context,
                job.workspace_context,
                job.direct_tool_name,
                job.force_subagent_notes,
                Arc::clone(&self.shared_cooldown),
                cancel,
                job.tx,
                job.egui_ctx,
            );
            return;
        }
    }

    /// Manually inserts a completed stateless entry's prompt and response into PMM history.
    pub fn add_entry_to_memory(&mut self, job_id: u64) -> bool {
        let Some(idx) = self.entries.iter().position(|e| e.job_id == job_id) else {
            return false;
        };
        if self.entries[idx].in_memory
            || self.entries[idx].status != AiStatus::Done
            || self.entries[idx].stopped
            || self.entries[idx].pending
        {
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

    /// Clears UI entries and PMM memory. Pass `cancel_summaries = false` when switching/creating
    /// sessions so unrelated background summaries for other sessions can finish cleanly.
    pub fn clear_chat_state(&mut self, cancel_summaries: bool) {
        if cancel_summaries {
            self.cancel_all();
        } else {
            self.cancel_active_chat_jobs();
        }
        self.entries.clear();
        self.entries.shrink_to(0);
        self.memory.clear();
        self.is_compressing = false;
        self.compression_gen = self.memory.generation();
        self.compression_error = None;
        *self.usage_cache.borrow_mut() = None;
        self.memory_file_cache.borrow_mut().take();
    }

    /// Clears both UI entries and PMM conversation memory, cancelling active/pending jobs and summaries.
    pub fn clear_all(&mut self) {
        self.clear_chat_state(true);
    }

    /// Rebuilds PMM history in chronological order from completed `in_memory` entries,
    /// preserving any active compression checkpoint only if no leading messages were trimmed away.
    pub fn rebuild_memory(&mut self) {
        let next_gen = self.memory.generation().wrapping_add(1);
        let next_content_gen = self.memory.content_generation().wrapping_add(1);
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
        // Keep generations monotonic across rebuilds so in-flight compressions/previews stay aligned.
        mem.set_min_generations(next_gen, next_content_gen);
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
            + self.active_session.approx_bytes()
            + self.selected_session_id.capacity()
            + self.session_search.capacity()
            + self.session_new_tag.capacity()
            + self
                .session_confirm_delete
                .as_ref()
                .map_or(0, String::capacity)
            + self
                .summarizing_session_id
                .as_ref()
                .map_or(0, String::capacity)
            + self
                .session_summary_error
                .as_ref()
                .map_or(0, |(id, err)| id.capacity() + err.capacity())
            + self.input.capacity()
            + self.models_error.as_ref().map_or(0, String::capacity)
            + self.compression_error.as_ref().map_or(0, String::capacity)
            + self
                .memory_file_cache
                .borrow()
                .as_ref()
                .map_or(0, |(p, _, _)| p.capacity())
            + self.entries.capacity() * size_of::<ChatEntry>()
            + self.pending_queue.capacity() * size_of::<QueuedJob>()
            + self.available_models.capacity() * size_of::<String>()
            + self.sessions_list.capacity() * size_of::<crate::ai::sessions::SessionMeta>();
        for sess in &self.sessions_list {
            bytes += sess.approx_bytes();
        }
        for model in &self.available_models {
            bytes += model.capacity();
        }
        for entry in &self.entries {
            bytes += entry.approx_bytes();
        }
        for job in &self.pending_queue {
            bytes += job.approx_bytes();
        }
        bytes
    }
}

/// Counts how many PMM messages completed `in_memory` entries contribute.
fn count_memory_messages(entries: &[ChatEntry]) -> usize {
    let mut count = 0usize;
    for entry in entries {
        if entry.in_memory && entry.status == AiStatus::Done && !entry.stopped {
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
        if entry.in_memory && entry.status == AiStatus::Done && !entry.stopped {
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
    session_id: String,
    config: AiConfig,
    history: Vec<OllamaMessage>,
    user_prompt: String,
    document_context: Option<(String, usize, usize, bool)>,
    workspace_context: Option<WorkspaceContext>,
    direct_tool_name: Option<String>,
    force_subagent_notes: bool,
    cooldown: Arc<EndpointCooldown>,
    cancel: Arc<AtomicBool>,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    thread::spawn(move || {
        run_agent_request(AgentRequest {
            job_id,
            session_id,
            config,
            history,
            user_prompt,
            document_context,
            workspace_context,
            direct_tool_name,
            force_subagent_notes,
            cooldown,
            cancel,
            tx,
            egui_ctx,
        });
    });
}

/// Dispatches (or FIFO-queues as Pending) a stateful Chat request.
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
    dispatch_request(
        chat,
        config,
        true,
        None,
        user_message,
        selection,
        document_context,
        workspace_context,
        tx,
        egui_ctx,
    );
}

/// Dispatches (or FIFO-queues as Pending) a unified prompt-only tool (e.g., `Grammar`).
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
    dispatch_request(
        chat,
        config,
        stateful,
        Some(tool),
        user_note,
        selection,
        document_context,
        workspace_context,
        tx,
        egui_ctx,
    );
}

/// Drops an existing entry's output from both Chat and PMM and reruns (or FIFO-queues) it
/// in-place using the current `config` (model & Think settings).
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

    let restored_in_memory = if old.status == AiStatus::Failed {
        old.tool_name
            .as_deref()
            .and_then(crate::ai::tools::find_tool)
            .is_none_or(|t| !t.stateless_by_default)
    } else {
        old.in_memory
    };

    let mut replacement = ChatEntry::new_running(
        new_job_id,
        old.user_message,
        old.action_label,
        old.tool_name.clone(),
        old.selection,
        old.memory_user_prompt.clone(),
        restored_in_memory,
        &config,
    );
    replacement.pending = true;
    chat.entries[idx] = replacement;
    chat.rebuild_memory();

    chat.pending_queue.push_back(QueuedJob {
        job_id: new_job_id,
        session_id: chat.active_session.id.clone(),
        config,
        user_prompt: old.memory_user_prompt,
        document_context,
        workspace_context,
        direct_tool_name: old.tool_name,
        force_subagent_notes: chat.force_subagent_notes,
        tx,
        egui_ctx,
    });
    chat.start_next_pending_if_idle();
    true
}

#[allow(clippy::too_many_arguments)]
fn dispatch_request(
    chat: &mut ChatState,
    config: AiConfig,
    in_memory: bool,
    tool: Option<&ToolSpec>,
    user_message: String,
    selection: Option<SelectionContext>,
    document_context: Option<(String, usize, usize, bool)>,
    workspace_context: Option<WorkspaceContext>,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    let job_id = NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed);
    let sel_text = selection.as_ref().map(|s| s.text.as_str());
    let tool_prompt = tool.map(|t| t.followup_prompt);
    let memory_user_prompt = build_user_prompt(sel_text, &user_message, tool_prompt);

    let tool_name = tool.map(|t| t.name.to_string());
    let mut initial = ChatEntry::new_running(
        job_id,
        user_message,
        tool.map(|t| t.label.to_string()),
        tool_name.clone(),
        selection,
        memory_user_prompt.clone(),
        in_memory,
        &config,
    );
    initial.pending = true;
    chat.entries.push(initial);
    chat.pending_queue.push_back(QueuedJob {
        job_id,
        session_id: chat.active_session.id.clone(),
        config,
        user_prompt: memory_user_prompt,
        document_context,
        workspace_context,
        direct_tool_name: tool_name,
        force_subagent_notes: chat.force_subagent_notes,
        tx,
        egui_ctx,
    });
    chat.start_next_pending_if_idle();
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

/// Input source for [`start_session_summary`]: either an in-memory active snapshot or an
/// inactive session loaded off the UI thread from SQLite.
pub enum SummarySource {
    Memory {
        prior_summary: Option<String>,
        messages: Vec<OllamaMessage>,
    },
    Db {
        db_path: PathBuf,
    },
}

/// Summarizes a session's messages (plus optional compressed summary) into a
/// `(1–2 word title, concise abstract)` pair on a background thread with cancellation + retry.
pub fn start_session_summary(
    chat: &mut ChatState,
    config: AiConfig,
    session_id: String,
    source: SummarySource,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    if chat.summarizing_session_id.is_some() {
        return;
    }
    let request_id = NEXT_SUMMARY_REQ_ID.fetch_add(1, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    let cooldown = Arc::clone(&chat.shared_cooldown);
    chat.summarizing_session_id = Some(session_id.clone());
    chat.session_summary_cancel = Some((session_id.clone(), request_id, Arc::clone(&cancel)));
    chat.session_summary_error = None;
    egui_ctx.request_repaint();

    thread::spawn(move || {
        let (cancelled, result) = match source {
            SummarySource::Memory {
                prior_summary,
                messages,
            } => map_summary_result(
                crate::ai::tools::session_summary::run_session_summary_request(
                    &config,
                    prior_summary.as_deref(),
                    &messages,
                    Some(cancel.as_ref()),
                    Some(cooldown.as_ref()),
                ),
            ),
            SummarySource::Db { db_path } => {
                match crate::ai::pmm::db::load_session_summary_data(&db_path, &session_id) {
                    Ok(data) => {
                        let msgs: Vec<OllamaMessage> = data
                            .messages
                            .into_iter()
                            .map(|(role, content)| {
                                OllamaMessage::with_role_and_content(&role, content)
                            })
                            .collect();
                        map_summary_result(
                            crate::ai::tools::session_summary::run_session_summary_request(
                                &config,
                                data.summary.as_deref(),
                                &msgs,
                                Some(cancel.as_ref()),
                                Some(cooldown.as_ref()),
                            ),
                        )
                    }
                    Err(err) => (
                        false,
                        Err(format!("Failed to load session messages: {err}")),
                    ),
                }
            }
        };
        let _ = tx.send(AiEvent::SessionSummaryFinished {
            session_id,
            request_id,
            cancelled,
            result,
        });
        egui_ctx.request_repaint();
    });
}

fn map_summary_result(
    res: Result<(String, String), crate::ai::endpoints::types::OllamaError>,
) -> (bool, Result<(String, String), String>) {
    match res {
        Ok(pair) => (false, Ok(pair)),
        Err(crate::ai::endpoints::types::OllamaError::Cancelled) => {
            (true, Err("Stopped by user".to_string()))
        }
        Err(err) => (false, Err(err.to_string())),
    }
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

    #[test]
    fn fifo_pending_queue_cancel_and_stopped_entries_stay_out_of_pmm() {
        let mut chat = ChatState::new();
        let mut cfg = crate::config::CCslipsConfig::default().ai;
        cfg.url = "http://127.0.0.1:1/api/chat".into();
        cfg.timeout_secs = 1;
        cfg.retry_max_attempts = 1;
        let (tx, _rx) = std::sync::mpsc::channel();
        let ctx = egui::Context::default();

        // Simulate an active running entry holding `active_cancel`.
        let active_flag = Arc::new(AtomicBool::new(false));
        let mut active_entry = ChatEntry::new_running(
            101,
            "active q".into(),
            None,
            None,
            None,
            "active q".into(),
            true,
            &cfg,
        );
        active_entry.subagents.push(SubagentState {
            id: 0,
            name: "sub".into(),
            role: None,
            task_prompt: "task".into(),
            after_turn: 1,
            status: AiStatus::Running,
            status_text: "Running".into(),
            active_retry: None,
            output: String::new(),
            steps: Vec::new(),
            usage: TokenUsage::default(),
            raw_messages: Vec::new(),
            task_id: None,
            subagent_note_id: None,
            note_file: None,
            note_lines: 0,
            note_bytes: 0,
        });
        chat.entries.push(active_entry);
        chat.active_cancel = Some((101, Arc::clone(&active_flag)));
        chat.is_generating = true;

        // Sending while active queues as Pending instead of spawning concurrently.
        send_chat_message(
            &mut chat,
            cfg.clone(),
            "queued q1".into(),
            None,
            None,
            None,
            tx.clone(),
            ctx.clone(),
        );
        send_chat_message(
            &mut chat,
            cfg.clone(),
            "queued q2".into(),
            None,
            None,
            None,
            tx,
            ctx,
        );
        assert_eq!(chat.pending_count(), 2);
        let q1_id = chat.entries[1].job_id;
        let q2_id = chat.entries[2].job_id;
        assert!(chat.entries[1].pending && chat.entries[2].pending);

        // Cancelling a pending entry removes it from the queue immediately without touching active.
        assert_eq!(chat.cancel_job(q1_id), Some(true));
        assert_eq!(chat.pending_count(), 1);
        assert!(!active_flag.load(Ordering::Relaxed));
        assert_eq!(chat.entries[1].status, AiStatus::Failed);
        assert!(chat.entries[1].stopped);
        assert!(!chat.entries[1].in_memory);
        assert!(!chat.add_entry_to_memory(q1_id));

        // Stopping the active entry sets its cancel flag and marks `stop_requested`.
        assert_eq!(chat.cancel_job(101), Some(false));
        assert!(active_flag.load(Ordering::Relaxed));
        assert!(chat.entries[0].stop_requested);

        // When the stopped active entry finishes, its sub-agent is marked Stopped, it stays out of
        // PMM, and queued q2 is dequeued immediately (no longer pending).
        let log = chat.handle_event(AiEvent::Finished {
            job_id: 101,
            status: AiStatus::Failed,
            stopped: true,
            response_text: "partial".into(),
            usage: Box::new(TokenUsage::default()),
        });
        assert_eq!(log, Some((false, "[AI] Stopped by user".to_string())));
        assert!(chat.entries[0].stopped);
        assert!(!chat.entries[0].stop_requested);
        assert!(!chat.entries[0].in_memory);
        assert_eq!(chat.entries[0].subagents[0].status, AiStatus::Failed);
        assert_eq!(chat.entries[0].subagents[0].status_text, "Stopped");
        assert!(!chat.add_entry_to_memory(101));
        assert!(chat.memory.is_empty());

        assert_eq!(chat.pending_count(), 0);
        assert!(!chat.entries[2].pending);
        assert_eq!(chat.active_cancel.as_ref().map(|(id, _)| *id), Some(q2_id));
        chat.cancel_all();
        assert!(!chat.is_generating);
    }

    #[test]
    fn is_busy_includes_pending_queue_and_summary_cancel_ignores_deleted_session() {
        let mut chat = ChatState::default();
        assert!(!chat.is_busy());
        let (tx, _rx) = std::sync::mpsc::channel();
        chat.pending_queue.push_back(QueuedJob {
            job_id: 99,
            session_id: "main".into(),
            config: crate::config::CCslipsConfig::default().ai,
            user_prompt: "queued".into(),
            document_context: None,
            workspace_context: None,
            direct_tool_name: None,
            force_subagent_notes: false,
            tx,
            egui_ctx: egui::Context::default(),
        });
        assert!(chat.is_busy());
        chat.pending_queue.clear();
        assert!(!chat.is_busy());

        // Deleting a summarizing session cancels its token and ignores late completion events.
        let flag = Arc::new(AtomicBool::new(false));
        chat.summarizing_session_id = Some("deleted_s".into());
        chat.session_summary_cancel = Some(("deleted_s".into(), 7, Arc::clone(&flag)));
        chat.cancel_session_summary(Some("deleted_s"));
        assert!(flag.load(Ordering::Relaxed));
        assert!(chat.summarizing_session_id.is_none());
        let evt = chat.handle_event(AiEvent::SessionSummaryFinished {
            session_id: "deleted_s".into(),
            request_id: 7,
            cancelled: false,
            result: Ok(("Ghost".into(), "Should be ignored.".into())),
        });
        assert!(evt.is_none());
        assert_eq!(chat.active_session.title, "Main");

        // Cancelling a background summary for an existing session produces no error banner/log.
        let flag2 = Arc::new(AtomicBool::new(false));
        chat.summarizing_session_id = Some("main".into());
        chat.session_summary_cancel = Some(("main".into(), 8, Arc::clone(&flag2)));
        let cancel_evt = chat.handle_event(AiEvent::SessionSummaryFinished {
            session_id: "main".into(),
            request_id: 8,
            cancelled: true,
            result: Err("Stopped by user".into()),
        });
        assert!(cancel_evt.is_none());
        assert!(chat.session_summary_error.is_none());
        assert!(chat.summarizing_session_id.is_none());

        // Direct chat-tool summary (request_id = 0) cancels an active background summary for the same session.
        let flag3 = Arc::new(AtomicBool::new(false));
        chat.summarizing_session_id = Some("main".into());
        chat.session_summary_cancel = Some(("main".into(), 9, Arc::clone(&flag3)));
        assert!(chat.should_accept_summary("main", 0, false));
        let tool_evt = chat.handle_event(AiEvent::SessionSummaryFinished {
            session_id: "main".into(),
            request_id: 0,
            cancelled: false,
            result: Ok(("New Title".into(), "New abstract.".into())),
        });
        assert!(tool_evt.is_some());
        assert!(flag3.load(Ordering::Relaxed));
        assert_eq!(chat.active_session.title, "New Title");
        // Late background completion (request_id = 9) is ignored.
        assert!(!chat.should_accept_summary("main", 9, false));
        let late_evt = chat.handle_event(AiEvent::SessionSummaryFinished {
            session_id: "main".into(),
            request_id: 9,
            cancelled: false,
            result: Ok(("Stale".into(), "Stale abstract.".into())),
        });
        assert!(late_evt.is_none());
        assert_eq!(chat.active_session.title, "New Title");

        let base_bytes = chat.approx_bytes();
        chat.session_search = "x".repeat(64);
        assert!(chat.approx_bytes() > base_bytes);
    }
}
