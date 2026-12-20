//! Modular AI chat, builtin actions, PMM memory, and Ollama provider (`src/ai/`).
//!
//! - `providers/ollama.rs`: Direct Ollama `/api/chat` (NDJSON streaming) & `/api/tags` client.
//! - `tools/grep_para.rs`: Comment-stripped prev/next paragraph tool bounded by structural lines.
//! - `pmm/{prompts,context,memory}.rs`: Agentic system prompt, turn context, and session PMM history.
//! - `actions/`: Builtin prompt actions (e.g. stateless `Grammar` check) layered on the agentic prompt.
//! - `agent.rs`: Shared streaming turn/step runner emitting live [`AiEvent`] updates.
//! - `chat.rs`: `ChatState`, message routing, memory boundary enforcement, and model discovery.

pub mod actions;
pub mod agent;
pub mod chat;
pub mod pmm;
pub mod providers;
pub mod tools;

use std::path::PathBuf;

/// Lifecycle status of one Chat / action entry card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiStatus {
    Running,
    Done,
    Failed,
}

/// Classification for a single recorded step inside an AI run.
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

/// Detailed trace entry displayed under "Steps & Debug Details" in `RightTab::Chat`.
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

/// Cumulative token, timing, and endpoint metadata for an AI run.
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

/// Snapshot of an editor text selection attached to a Chat turn or builtin action.
#[derive(Clone, Debug)]
pub struct SelectionContext {
    pub file_path: PathBuf,
    pub start_idx: usize,
    pub end_idx: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub text: String,
}

/// Live events streamed from background AI threads to `CCslipsApp::update`.
#[derive(Clone, Debug)]
pub enum AiEvent {
    Started(chat::ChatEntry),
    /// Incremental streaming delta for thinking and/or visible response content.
    Delta {
        job_id: u64,
        thinking_delta: String,
        content_delta: String,
    },
    Step {
        job_id: u64,
        step: AgentStep,
        usage: TokenUsage,
    },
    Finished {
        job_id: u64,
        status: AiStatus,
        response_text: String,
        usage: TokenUsage,
    },
    ModelsLoaded {
        models: Result<Vec<String>, String>,
    },
}
