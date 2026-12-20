//! Restricted multi-turn AI index agent (`src/ai/`).
//!
//! - `providers/ollama.rs`: Direct Ollama `/api/chat` HTTP client modeled on `./ollama.rs`.
//! - `tools/grep_para.rs`: Comment-stripped prev/next paragraph tool bounded by structural lines.
//! - `pmm/{prompts,context}.rs`: Prompt templates, message budget, and fetch deduplication.
//! - `agent.rs`: Turn/step runner emitting live [`AiEvent`] updates to `RightTab::Index`.

pub mod agent;
pub mod pmm;
pub mod providers;
pub mod tools;

use crate::config::AiConfig;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::thread;

static NEXT_JOB_ID: AtomicU64 = AtomicU64::new(1);

/// Lifecycle status of one AI index card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexStatus {
    Running,
    Done,
    Failed,
}

/// Classification for a single recorded step inside an AI index run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentStepKind {
    Reasoning,
    ToolCall,
    ToolResult,
    Response,
    Error,
}

impl AgentStepKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Reasoning => "THINK",
            Self::ToolCall => "TOOL",
            Self::ToolResult => "RESULT",
            Self::Response => "FINAL",
            Self::Error => "ERR",
        }
    }
}

/// Detailed trace entry displayed under "Steps & Debug Details" in `RightTab::Index`.
#[derive(Clone, Debug)]
pub struct AgentStep {
    pub turn: usize,
    pub kind: AgentStepKind,
    pub summary: String,
    pub detail: String,
    pub duration_ms: u64,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
}

/// Cumulative token, timing, and endpoint metadata for an AI index run.
#[derive(Clone, Debug, Default)]
pub struct TokenUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_duration_ms: u64,
    pub load_duration_ms: u64,
    pub eval_duration_ms: u64,
    pub turns_used: usize,
    pub fetched_prev: bool,
    pub fetched_next: bool,
    pub model: String,
    pub endpoint: String,
}

/// Entry rendered in the right-panel `🧠 AI Index` tab.
#[derive(Clone, Debug)]
pub struct IndexEntry {
    pub job_id: u64,
    pub file_path: PathBuf,
    pub start_idx: usize,
    pub end_idx: usize,
    pub selected_text: String,
    pub ai_summary: String,
    pub status: IndexStatus,
    pub steps: Vec<AgentStep>,
    pub usage: TokenUsage,
    pub timestamp: chrono::DateTime<chrono::Local>,
}

/// Live events streamed from the background AI agent thread to `CCslipsApp::update`.
#[derive(Clone, Debug)]
pub enum AiEvent {
    Started(IndexEntry),
    Step {
        job_id: u64,
        step: AgentStep,
        usage: TokenUsage,
    },
    Finished {
        job_id: u64,
        status: IndexStatus,
        ai_summary: String,
        usage: TokenUsage,
    },
}

/// Spawns the restricted AI index agent on a background thread and streams live [`AiEvent`]s.
#[allow(clippy::too_many_arguments)]
pub fn trigger_ai_indexing(
    config: AiConfig,
    path: PathBuf,
    file_snapshot: String,
    selected_str: String,
    start_idx: usize,
    end_idx: usize,
    tx: Sender<AiEvent>,
    egui_ctx: egui::Context,
) {
    let job_id = NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed);
    let initial = IndexEntry {
        job_id,
        file_path: path,
        start_idx,
        end_idx,
        selected_text: selected_str.clone(),
        ai_summary: String::new(),
        status: IndexStatus::Running,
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
        agent::run_index_agent(
            job_id,
            config,
            file_snapshot,
            selected_str,
            start_idx,
            end_idx,
            tx,
            egui_ctx,
        );
    });
}
