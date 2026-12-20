//! Chat session state, prompt routing, PMM boundary enforcement, and model discovery.

use crate::ai::agent::{AgentRequest, run_agent_request};
use crate::ai::pmm::memory::ConversationMemory;
use crate::ai::pmm::prompts::build_user_prompt;
use crate::ai::providers::ollama::OllamaClient;
use crate::ai::tools::ToolSpec;
use crate::ai::{AgentStep, AiEvent, AiStatus, SelectionContext, TokenUsage, TurnOutput};
use crate::config::AiConfig;
use eframe::egui;
use std::mem::size_of;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::thread;

static NEXT_JOB_ID: AtomicU64 = AtomicU64::new(1);

/// One entry rendered in the right-panel `💬 Chat` timeline (stateful chat turn or stateless action).
#[derive(Clone, Debug)]
pub struct ChatEntry {
    pub job_id: u64,
    /// User message text (empty for pure builtin actions without extra user note).
    pub user_message: String,
    /// Optional tool display label (e.g. `"Grammar"`).
    pub action_label: Option<String>,
    /// Optional unified tool name (e.g. `"grammar"`) used when rerunning.
    pub tool_name: Option<String>,
    /// Optional editor selection attached when this request was dispatched.
    pub selection: Option<SelectionContext>,
    /// Prompt actually sent to the model (used when manually adding stateless entries to PMM).
    pub memory_user_prompt: String,
    /// Per-turn LLM outputs streamed independently (one card per non-empty turn).
    pub turns: Vec<TurnOutput>,
    /// Final assistant response text stored in PMM memory.
    pub response_text: String,
    pub status: AiStatus,
    /// Whether this entry's turn is currently recorded inside `ConversationMemory` (PMM).
    pub in_memory: bool,
    pub steps: Vec<AgentStep>,
    pub usage: TokenUsage,
    pub timestamp: chrono::DateTime<chrono::Local>,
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
}

impl ChatState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies an [`AiEvent`] emitted by a background AI worker or model-listing request.
    ///
    /// Returns an optional human-readable log message for the Terminal tab.
    pub fn handle_event(&mut self, evt: AiEvent) -> Option<(bool, String)> {
        match evt {
            AiEvent::Started(entry) => {
                self.entries.push(entry);
                self.is_generating = true;
                None
            }
            AiEvent::Delta {
                job_id,
                turn,
                thinking_delta,
                content_delta,
            } => {
                if let Some(entry) = self.entries.iter_mut().find(|e| e.job_id == job_id) {
                    let slot =
                        if let Some(existing) = entry.turns.iter_mut().find(|t| t.turn == turn) {
                            existing
                        } else {
                            entry.turns.push(TurnOutput {
                                turn,
                                ..TurnOutput::default()
                            });
                            entry.turns.last_mut().unwrap()
                        };
                    if !thinking_delta.is_empty() {
                        slot.thinking.push_str(&thinking_delta);
                    }
                    if !content_delta.is_empty() {
                        slot.content.push_str(&content_delta);
                    }
                }
                None
            }
            AiEvent::Step {
                job_id,
                step,
                usage,
            } => {
                if let Some(entry) = self.entries.iter_mut().find(|e| e.job_id == job_id) {
                    entry.steps.push(step);
                    entry.usage = usage;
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
                if let Some(entry) = self.entries.iter_mut().find(|e| e.job_id == job_id) {
                    entry.status = status;
                    entry.response_text = response_text.clone();
                    entry.usage = usage;
                    // Ensure error/non-streamed final text is visible as a turn card.
                    if !response_text.trim().is_empty()
                        && !entry
                            .turns
                            .iter()
                            .any(|t| t.content.trim() == response_text.trim())
                    {
                        let next_turn = entry.usage.turns_used.max(entry.turns.len() + 1);
                        entry.turns.push(TurnOutput {
                            turn: next_turn,
                            thinking: String::new(),
                            content: response_text.clone(),
                        });
                    }
                    // Append to PMM only when this request opted into memory and succeeded.
                    if entry.in_memory && status == AiStatus::Done {
                        self.rebuild_memory();
                    } else if status != AiStatus::Done {
                        entry.in_memory = false;
                        self.rebuild_memory();
                    }
                    log_msg = Some(if status == AiStatus::Failed {
                        (true, format!("[AI] ❌ Failed: {}", response_text))
                    } else {
                        (
                            false,
                            format!("[AI] ✅ Completed ({} chars)", response_text.len()),
                        )
                    });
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
                            format!(
                                "[AI] 📦 Loaded {} Ollama model(s)",
                                self.available_models.len()
                            ),
                        ))
                    }
                    Err(err) => {
                        self.models_error = Some(err.clone());
                        Some((true, format!("[AI] ⚠ Failed to list models: {}", err)))
                    }
                }
            }
        }
    }

    /// Manually inserts a stateless entry's prompt and response into PMM history.
    pub fn add_entry_to_memory(&mut self, job_id: u64) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.job_id == job_id) else {
            return false;
        };
        if entry.in_memory || entry.status != AiStatus::Done {
            return false;
        }
        self.memory.push_turn(
            entry.memory_user_prompt.clone(),
            entry.response_text.clone(),
        );
        entry.in_memory = true;
        true
    }

    /// Clears both UI entries and PMM conversation memory.
    pub fn clear_all(&mut self) {
        self.entries.clear();
        self.entries.shrink_to(0);
        self.memory.clear();
        self.is_generating = false;
    }

    /// Clears only PMM conversation memory (keeping visible cards, marking them out-of-memory).
    pub fn clear_memory(&mut self) {
        self.memory.clear();
        for entry in &mut self.entries {
            entry.in_memory = false;
        }
    }

    /// Rebuilds PMM history from all completed entries currently marked `in_memory`.
    pub fn rebuild_memory(&mut self) {
        self.memory.clear();
        for entry in &self.entries {
            if entry.in_memory && entry.status == AiStatus::Done {
                self.memory.push_turn(
                    entry.memory_user_prompt.clone(),
                    entry.response_text.clone(),
                );
            }
        }
    }

    /// Approximate heap bytes for `RightTab::Monitor` (entries + PMM + model list).
    pub fn approx_bytes(&self) -> usize {
        let mut bytes = self.memory.approx_bytes()
            + self.input.capacity()
            + self.entries.capacity() * size_of::<ChatEntry>()
            + self.available_models.capacity() * size_of::<String>();
        for m in &self.available_models {
            bytes += m.capacity();
        }
        for e in &self.entries {
            bytes += e.user_message.capacity()
                + e.memory_user_prompt.capacity()
                + e.response_text.capacity()
                + e.usage.model.capacity()
                + e.usage.endpoint.capacity()
                + e.turns.capacity() * size_of::<TurnOutput>()
                + e.steps.capacity() * size_of::<AgentStep>();
            for t in &e.turns {
                bytes += t.thinking.capacity() + t.content.capacity();
            }
            if let Some(ref sel) = e.selection {
                bytes += sel.text.capacity();
            }
            for s in &e.steps {
                bytes += s.summary.capacity() + s.detail.capacity();
            }
        }
        bytes
    }
}

/// Dispatches a stateful Chat request (General Chat or Contextual Chat with selection).
#[allow(clippy::too_many_arguments)]
pub fn send_chat_message(
    chat: &mut ChatState,
    config: AiConfig,
    user_message: String,
    selection: Option<(SelectionContext, String)>,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    chat.memory
        .update_limits(config.pmm_max_messages, config.pmm_max_chars);
    let history = chat.memory.messages().to_vec();
    dispatch_request(
        config,
        history,
        true,
        None,
        user_message,
        selection,
        tx,
        egui_ctx,
    );
}

/// Dispatches a unified prompt-only tool (e.g. `Grammar`) using the agentic prompt
/// plus `tool.followup_prompt`.
///
/// Respects `tool.stateless_by_default`: when `true`, PMM history is bypassed and the
/// resulting card exposes a manual "+ Add to Memory" button.
#[allow(clippy::too_many_arguments)]
pub fn run_tool(
    chat: &mut ChatState,
    tool: &ToolSpec,
    config: AiConfig,
    user_note: String,
    selection: Option<(SelectionContext, String)>,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    chat.memory
        .update_limits(config.pmm_max_messages, config.pmm_max_chars);
    let stateful = !tool.stateless_by_default;
    let history = if stateful {
        chat.memory.messages().to_vec()
    } else {
        Vec::new()
    };
    dispatch_request(
        config,
        history,
        stateful,
        Some(tool),
        user_note,
        selection,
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
    file_snapshot: Option<String>,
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

    let history = if old.in_memory {
        let mut prior = ConversationMemory::new(config.pmm_max_messages, config.pmm_max_chars);
        for e in &chat.entries[..idx] {
            if e.in_memory && e.status == AiStatus::Done {
                prior.push_turn(e.memory_user_prompt.clone(), e.response_text.clone());
            }
        }
        prior.messages().to_vec()
    } else {
        Vec::new()
    };

    let tool_snapshot = match (&old.selection, file_snapshot) {
        (Some(meta), Some(snapshot)) => Some((snapshot, meta.start_idx, meta.end_idx)),
        _ => None,
    };

    let fresh = ChatEntry {
        job_id: new_job_id,
        user_message: old.user_message,
        action_label: old.action_label,
        tool_name: old.tool_name,
        selection: old.selection,
        memory_user_prompt: old.memory_user_prompt.clone(),
        turns: Vec::new(),
        response_text: String::new(),
        status: AiStatus::Running,
        in_memory: old.in_memory,
        steps: Vec::new(),
        usage: TokenUsage {
            model: config.model.clone(),
            endpoint: config.url.trim().to_string(),
            ..TokenUsage::default()
        },
        timestamp: chrono::Local::now(),
    };
    chat.entries[idx] = fresh;
    chat.rebuild_memory();
    chat.is_generating = true;
    egui_ctx.request_repaint();

    thread::spawn(move || {
        run_agent_request(AgentRequest {
            job_id: new_job_id,
            config,
            history,
            user_prompt: old.memory_user_prompt,
            selection_context: tool_snapshot,
            tx,
            egui_ctx,
        });
    });
    true
}

#[allow(clippy::too_many_arguments)]
fn dispatch_request(
    config: AiConfig,
    history: Vec<crate::ai::providers::ollama::OllamaMessage>,
    in_memory: bool,
    tool: Option<&ToolSpec>,
    user_message: String,
    selection: Option<(SelectionContext, String)>,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    let job_id = NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed);
    let (sel_meta, tool_snapshot) = match selection {
        Some((meta, snapshot)) => {
            let span = (snapshot, meta.start_idx, meta.end_idx);
            (Some(meta), Some(span))
        }
        None => (None, None),
    };

    let sel_text = sel_meta.as_ref().map(|s| s.text.as_str());
    let tool_prompt = tool.map(|t| t.followup_prompt);
    let memory_user_prompt = build_user_prompt(sel_text, &user_message, tool_prompt);

    let initial = ChatEntry {
        job_id,
        user_message,
        action_label: tool.map(|t| t.label.to_string()),
        tool_name: tool.map(|t| t.name.to_string()),
        selection: sel_meta,
        memory_user_prompt: memory_user_prompt.clone(),
        turns: Vec::new(),
        response_text: String::new(),
        status: AiStatus::Running,
        in_memory,
        steps: Vec::new(),
        usage: TokenUsage {
            model: config.model.clone(),
            endpoint: config.url.trim().to_string(),
            ..TokenUsage::default()
        },
        timestamp: chrono::Local::now(),
    };
    let _ = tx.send(AiEvent::Started(initial));
    egui_ctx.request_repaint();

    thread::spawn(move || {
        run_agent_request(AgentRequest {
            job_id,
            config,
            history,
            user_prompt: memory_user_prompt,
            selection_context: tool_snapshot,
            tx,
            egui_ctx,
        });
    });
}

/// Queries Ollama `GET /api/tags` on a background thread and posts [`AiEvent::ModelsLoaded`].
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
        let result = OllamaClient::from_config(&config)
            .and_then(|client| client.list_models())
            .map_err(|e| e.to_string());
        let _ = tx.send(AiEvent::ModelsLoaded { models: result });
        egui_ctx.request_repaint();
    });
}
