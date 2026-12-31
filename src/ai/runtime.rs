//! Shared agent/sub-agent execution primitives (`SharedDocIndex`, `SharedWorkspace`,
//! `WorkspaceToolLimits`, `run_inference_turn`, `execute_common_tool`, and formatting helpers).
//!
//! Keeps shared streaming/tool-dispatch logic out of `agent.rs` so `agent.rs` and
//! `subagent.rs` avoid mutual imports.

use crate::ai::endpoints::types::OllamaMessage;
use crate::ai::endpoints::{ActiveClient, EndpointCooldown, RetryPolicy};
use crate::ai::pmm::context::AgentContext;
use crate::ai::tools::grep_para::{
    IndexedParagraph, PREVIEW_MAX_CHARS, index_paragraphs, parse_para_ids_arg,
};
use crate::ai::tools::list_dir::execute_list_dir;
use crate::ai::tools::memory::execute_memory;
use crate::ai::tools::read_file::execute_read_file;
use crate::ai::tools::subagent_notes::{execute_list_subagent_notes, execute_read_subagent_note};
use crate::ai::tools::{ToolCaller, find_tool, push_unavailable_tools};
use crate::ai::{AgentStep, AgentStepKind, RetryNotice, TokenUsage};
use crate::config::AiConfig;
use crate::utils::format_duration_ms;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Lazily computes and shares the read-only paragraph index across main and all sub-agents.
pub struct SharedDocIndex {
    doc: Option<(String, usize, usize, bool)>,
    cached: OnceLock<Vec<IndexedParagraph>>,
}

impl SharedDocIndex {
    pub fn new(doc: Option<(String, usize, usize, bool)>) -> Self {
        Self {
            doc,
            cached: OnceLock::new(),
        }
    }

    pub fn has_document(&self) -> bool {
        self.doc.is_some()
    }

    pub fn paragraphs(&self) -> &[IndexedParagraph] {
        let Some((ref snap, start_char, end_char, is_sel)) = self.doc else {
            return &[];
        };
        self.cached
            .get_or_init(|| index_paragraphs(snap, start_char, end_char, is_sel))
            .as_slice()
    }
}

/// Immutable workspace root, active session ID, and open-editor buffer snapshot passed to background AI runs.
#[derive(Clone, Debug, Default)]
pub struct WorkspaceContext {
    pub root: PathBuf,
    pub session_id: String,
    pub open_buffers: HashMap<PathBuf, String>,
}

/// Shares a canonicalized workspace root, active session ID, and open-editor snapshots across main and sub-agents.
pub struct SharedWorkspace {
    canon_root: Option<PathBuf>,
    session_id: String,
    open_buffers: HashMap<PathBuf, String>,
}

impl SharedWorkspace {
    pub fn new(ctx: Option<WorkspaceContext>, session_id: &str) -> Self {
        let resolved_sid = {
            let trimmed = session_id.trim();
            if !trimmed.is_empty() {
                trimmed.to_string()
            } else if let Some(ws_sid) = ctx
                .as_ref()
                .map(|ws| ws.session_id.trim())
                .filter(|s| !s.is_empty())
            {
                ws_sid.to_string()
            } else {
                crate::ai::sessions::DEFAULT_SESSION_ID.to_string()
            }
        };
        match ctx {
            Some(ws) => {
                let canon_root = std::fs::canonicalize(&ws.root).ok();
                Self {
                    canon_root,
                    session_id: resolved_sid,
                    open_buffers: ws.open_buffers,
                }
            }
            None => Self {
                canon_root: None,
                session_id: resolved_sid,
                open_buffers: HashMap::new(),
            },
        }
    }

    pub fn has_workspace(&self) -> bool {
        self.canon_root.is_some()
    }

    pub fn canon_root(&self) -> Option<&Path> {
        self.canon_root.as_deref()
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn open_buffers(&self) -> &HashMap<PathBuf, String> {
        &self.open_buffers
    }
}

/// Configurable workspace tool output caps shared between main and sub-agents.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WorkspaceToolLimits {
    pub read_file_max_lines: usize,
    pub read_file_max_bytes: usize,
    pub list_dir_max_entries: usize,
    pub memory_max_bytes: usize,
    pub subagent_note_read_max_lines: usize,
    pub subagent_note_read_max_bytes: usize,
}

impl WorkspaceToolLimits {
    pub fn from_config(config: &AiConfig) -> Self {
        Self {
            read_file_max_lines: config.read_file_max_lines,
            read_file_max_bytes: config.read_file_max_bytes,
            list_dir_max_entries: config.list_dir_max_entries,
            memory_max_bytes: config.memory_max_bytes,
            subagent_note_read_max_lines: config.subagent_note_read_max_lines,
            subagent_note_read_max_bytes: config.subagent_note_read_max_bytes,
        }
    }
}

/// Formats combined tool call arguments and output for one `AgentStepKind::Tool` card.
pub(crate) fn format_tool_detail(args_str: &str, result_text: &str) -> String {
    if args_str.trim().is_empty() || args_str.trim() == "{}" {
        format!("Output:\n{}", result_text)
    } else {
        format!("Args: {}\n\nOutput:\n{}", args_str, result_text)
    }
}

/// Conservative character budget (~3 chars/token) derived from `num_ctx`.
pub(crate) fn agent_char_budget(config: &AiConfig) -> usize {
    config.num_ctx.saturating_mul(3).max(4096)
}

/// Outcome of one inference turn produced by [`run_inference_turn`].
pub(crate) struct TurnOutcome {
    pub assistant_msg: OllamaMessage,
    pub text_output: Option<String>,
    pub finished: bool,
    pub failed: bool,
}

/// Failure cause returned by [`run_inference_turn`], keeping user cancellation distinct from errors.
pub(crate) enum TurnError {
    Failed(String),
    Cancelled,
}

/// Shared single-turn streaming + retry + reasoning/truncation handler reused by both the
/// main agent (`src/ai/agent.rs`) and worker sub-agents (`src/ai/subagent.rs`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_inference_turn<FD, FR, FS>(
    client: &ActiveClient,
    retry_policy: &RetryPolicy,
    cooldown: Option<&EndpointCooldown>,
    cancel: &AtomicBool,
    max_tokens: u32,
    messages: &[OllamaMessage],
    tools: Option<&[serde_json::Value]>,
    turn_num: usize,
    force_final: bool,
    usage: &mut TokenUsage,
    mut on_delta: FD,
    mut on_retry: FR,
    mut on_step: FS,
) -> Result<TurnOutcome, TurnError>
where
    FD: FnMut(&str, &str),
    FR: FnMut(RetryNotice),
    FS: FnMut(AgentStep, &TokenUsage),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(TurnError::Cancelled);
    }
    let turn_start = Instant::now();
    let mut retry_wait_ms = 0u64;
    let resp = match client.chat_stream_with_retry(
        retry_policy,
        cooldown,
        Some(cancel),
        messages,
        tools,
        |thinking_delta, content_delta| on_delta(thinking_delta, content_delta),
        |attempt, max_attempts, wait, server_indicated, err| {
            let reason = err.to_string();
            let display_attempt = attempt.max(1);
            let notice = RetryNotice {
                attempt: display_attempt,
                max_attempts,
                resume_at: Instant::now() + wait,
                server_indicated,
                reason: reason.clone(),
            };
            let source = notice.wait_source_label();
            on_retry(notice);
            let wait_ms = wait.as_millis() as u64;
            retry_wait_ms = retry_wait_ms.saturating_add(wait_ms);
            let wait_label = format_duration_ms(wait_ms);
            let (summary, detail) = if attempt == 0 {
                (
                    format!("cooldown 1/{}", max_attempts),
                    format!(
                        "Waiting {} ({}) for shared endpoint cooldown before sending.",
                        wait_label, source
                    ),
                )
            } else {
                (
                    format!("retry {}/{}", attempt, max_attempts),
                    format!(
                        "Attempt {}/{} failed: {}\nWaiting {} ({}) before retrying.",
                        attempt, max_attempts, reason, wait_label, source
                    ),
                )
            };
            on_step(
                AgentStep::new(turn_num, AgentStepKind::Error, summary, detail),
                usage,
            );
        },
    ) {
        Ok(r) => {
            if cancel.load(Ordering::Relaxed) {
                return Err(TurnError::Cancelled);
            }
            r
        }
        Err(crate::ai::endpoints::types::OllamaError::Cancelled) => {
            return Err(TurnError::Cancelled);
        }
        Err(err) => {
            let elapsed_ms =
                (turn_start.elapsed().as_millis() as u64).saturating_sub(retry_wait_ms);
            let msg = format!("Error: {}", err);
            on_step(
                AgentStep::new(
                    turn_num,
                    AgentStepKind::Error,
                    format!("Turn {} failed", turn_num),
                    msg.clone(),
                )
                .with_metrics(elapsed_ms, 0, 0),
                usage,
            );
            return Err(TurnError::Failed(msg));
        }
    };

    let elapsed_ms = (turn_start.elapsed().as_millis() as u64).saturating_sub(retry_wait_ms);
    usage.record_turn(turn_num, &resp, elapsed_ms);

    let has_tool_calls = resp
        .message
        .tool_calls
        .as_ref()
        .is_some_and(|c| !c.is_empty());
    let is_final_step = !has_tool_calls || force_final;

    if let Some(thinking) = resp.message.thinking.as_deref()
        && !thinking.trim().is_empty()
    {
        on_step(
            AgentStep::new(turn_num, AgentStepKind::Reasoning, "", thinking.trim()).with_metrics(
                elapsed_ms,
                resp.prompt_eval_count,
                resp.eval_count,
            ),
            usage,
        );
    }

    if is_final_step {
        let content = resp.message.content.clone().unwrap_or_default();
        let trimmed = content.trim();
        let hit_length_limit = resp.done_reason.as_deref() == Some("length");
        let mut text_output = (!trimmed.is_empty()).then(|| trimmed.to_string());
        let mut failed = false;

        if hit_length_limit {
            let reason = if trimmed.is_empty() {
                format!(
                    "Output truncated at max_tokens ({}) while thinking — no final answer was produced. Increase `ai.max_tokens` in Settings/config or lower Think effort.",
                    max_tokens
                )
            } else {
                format!(
                    "Output hit max_tokens ({}) and may be incomplete. Increase `ai.max_tokens` in Settings/config or lower Think effort.",
                    max_tokens
                )
            };
            on_step(
                AgentStep::new(turn_num, AgentStepKind::Error, "Truncated", reason.clone()),
                usage,
            );
            if trimmed.is_empty() {
                text_output = Some(reason);
                failed = true;
            }
        } else if trimmed.is_empty() {
            let stop = resp.done_reason.as_deref().unwrap_or("none");
            let note = if let Some(diag) = resp
                .message
                .thinking
                .as_deref()
                .filter(|t| t.trim_start().starts_with("[diagnostic]"))
            {
                format!(
                    "Endpoint returned empty content ({} output token(s), stop={}). {}",
                    resp.eval_count,
                    stop,
                    diag.trim()
                )
            } else {
                format!(
                    "Endpoint returned empty content ({} output token(s), stop={}). The model may have emitted hidden reasoning or an unsupported chunk format.",
                    resp.eval_count, stop
                )
            };
            on_step(
                AgentStep::new(turn_num, AgentStepKind::Error, "Empty output", note.clone()),
                usage,
            );
            text_output = Some(note);
            failed = true;
        }

        return Ok(TurnOutcome {
            assistant_msg: resp.message,
            text_output,
            finished: true,
            failed,
        });
    }

    let intermediate = resp
        .message
        .content
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(TurnOutcome {
        assistant_msg: resp.message,
        text_output: intermediate,
        finished: false,
        failed: false,
    })
}

/// Ensures OpenAI-compatible tool calls carry stable turn-unique IDs matching `role: "tool"` replies.
pub(crate) fn assign_tool_call_ids(
    assistant_msg: &mut OllamaMessage,
    turn_num: usize,
    is_openai: bool,
) -> Vec<Option<String>> {
    if is_openai {
        if let Some(ref mut calls) = assistant_msg.tool_calls {
            calls
                .iter_mut()
                .enumerate()
                .map(|(i, tc)| {
                    Some(
                        tc.id
                            .get_or_insert_with(|| format!("call_{}_{}", turn_num, i))
                            .clone(),
                    )
                })
                .collect()
        } else {
            Vec::new()
        }
    } else {
        let len = assistant_msg.tool_calls.as_ref().map_or(0, Vec::len);
        vec![None; len]
    }
}

/// Dispatches shared document, workspace, memory, and skill tools (`list_paras`, `grep_para`,
/// `read_file`, `list_dir`, `memory`, `grammar`) with strict [`ToolScope`] and optional allowlist checks.
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_common_tool(
    caller: ToolCaller,
    allowlist: Option<&[String]>,
    name: &str,
    args: &serde_json::Value,
    doc_index: &SharedDocIndex,
    workspace: &SharedWorkspace,
    ws_limits: WorkspaceToolLimits,
    agent_ctx: &mut AgentContext,
) -> (String, Option<&'static str>, Vec<(String, String)>) {
    let Some(spec) = find_tool(name) else {
        return (
            format!(
                "Tool '{}' is not permitted. Check the available tools list.",
                name
            ),
            None,
            Vec::new(),
        );
    };
    if !spec.scope.allows(caller) {
        return (
            format!(
                "Tool '{}' is restricted to `{}` scope and cannot be called by {:?}.",
                spec.name,
                spec.scope.label(),
                caller
            ),
            None,
            Vec::new(),
        );
    }
    if let Some(allowed) = allowlist
        && !allowed.iter().any(|t| t == spec.name)
    {
        return (
            format!("Tool '{}' was not enabled for this sub-agent.", spec.name),
            None,
            Vec::new(),
        );
    }

    let mut unavail = Vec::new();
    push_unavailable_tools(
        &mut unavail,
        doc_index.has_document(),
        workspace.has_workspace(),
    );
    if unavail.contains(&spec.name) {
        return (
            format!(
                "Tool '{}' is unavailable because its required document or workspace context is absent.",
                spec.name
            ),
            None,
            Vec::new(),
        );
    }

    if !spec.has_executor {
        return (
            format!(
                "Prompt-only tool '{}' activated (no executor). Apply its attached guideline on the next turn.",
                spec.name
            ),
            Some(spec.followup_prompt),
            Vec::new(),
        );
    }

    if spec.name == "read_file" {
        let out = execute_read_file(
            args,
            workspace.canon_root(),
            workspace.open_buffers(),
            ws_limits.read_file_max_lines,
            ws_limits.read_file_max_bytes,
            agent_ctx,
        );
        let follow = out.starts_with("[File: ")
            && !out.ends_with("\n(already read; pass a later start_line if truncated)")
            && !out.contains("exceeds total");
        return (out, follow.then_some(spec.followup_prompt), Vec::new());
    }

    if spec.name == "list_dir" {
        let out = execute_list_dir(
            args,
            workspace.canon_root(),
            ws_limits.list_dir_max_entries,
            agent_ctx,
        );
        let follow = out.starts_with("[Dir: ") && !out.ends_with("\n(already listed)");
        return (out, follow.then_some(spec.followup_prompt), Vec::new());
    }

    if spec.name == "memory" {
        let out = execute_memory(
            args,
            workspace.canon_root(),
            ws_limits.memory_max_bytes,
            agent_ctx,
        );
        let follow = out.starts_with("[Project Memory")
            && !out.contains("Refused")
            && !out.ends_with("\n(already read above; unchanged)");
        return (out, follow.then_some(spec.followup_prompt), Vec::new());
    }

    if spec.name == "list_subagent_notes" {
        let out = execute_list_subagent_notes(
            args,
            workspace.canon_root(),
            workspace.session_id(),
            agent_ctx,
        );
        let follow = !out.contains("(already listed above");
        return (out, follow.then_some(spec.followup_prompt), Vec::new());
    }

    if spec.name == "read_subagent_note" {
        let out = execute_read_subagent_note(
            args,
            workspace.canon_root(),
            workspace.session_id(),
            ws_limits.subagent_note_read_max_lines,
            ws_limits.subagent_note_read_max_bytes,
            agent_ctx,
        );
        let follow = out.starts_with("[Subagent Note |") && !out.contains("(already read;");
        return (out, follow.then_some(spec.followup_prompt), Vec::new());
    }

    let paragraphs = doc_index.paragraphs();
    if spec.name == "list_paras" {
        if agent_ctx.listed_paras {
            return (
                "Paragraph index was already listed above; call `grep_para` with desired `ids`."
                    .to_string(),
                Some(spec.followup_prompt),
                Vec::new(),
            );
        }
        agent_ctx.listed_paras = true;
        if paragraphs.is_empty() {
            return (
                "(no prose paragraphs found in active file)".to_string(),
                None,
                Vec::new(),
            );
        }
        let lines: Vec<String> = paragraphs
            .iter()
            .map(IndexedParagraph::index_line)
            .collect();
        let previews: Vec<(String, String)> = paragraphs
            .iter()
            .map(|p| (p.id.clone(), p.preview(PREVIEW_MAX_CHARS)))
            .collect();
        return (lines.join("\n"), Some(spec.followup_prompt), previews);
    }

    if spec.name == "grep_para" {
        let ids = parse_para_ids_arg(args);
        if ids.is_empty() {
            return (
                "Missing or invalid `ids` array. Call `list_paras` first, then pass e.g. `{\"ids\": [\"P4\", \"P5\"]}`."
                    .to_string(),
                None,
                Vec::new(),
            );
        }
        let mut sections = Vec::new();
        for id in ids {
            if agent_ctx.already_fetched_id(id) {
                sections.push(format!("[Paragraph P{}]\n(already fetched)", id));
                continue;
            }
            if let Some(p) = id
                .checked_sub(1)
                .and_then(|idx| paragraphs.get(idx))
                .filter(|p| p.number == id)
            {
                agent_ctx.mark_fetched_id(id);
                sections.push(p.format_block());
            } else {
                sections.push(format!(
                    "[Paragraph P{}]\n(not found; valid range P1..P{})",
                    id,
                    paragraphs.len()
                ));
            }
        }
        return (
            sections.join("\n\n"),
            Some(spec.followup_prompt),
            Vec::new(),
        );
    }

    (
        format!("Tool '{}' has no registered handler.", spec.name),
        Some(spec.followup_prompt),
        Vec::new(),
    )
}
