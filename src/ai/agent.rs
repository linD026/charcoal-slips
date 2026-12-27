//! Shared streaming turn and step controller for single-agent and multi-agent fork-join runs.
//!
//! Dispatches registered tools from `src/ai/tools/` with strict [`ToolScope`] enforcement
//! (`MainOnly`, `SubagentOnly`, `Both`). During `AgentPhase::Plan`, the main agent decides
//! whether to answer directly or invoke `fork_subagents`, after which the host runs bounded
//! parallel sub-agents via `src/ai/subagent.rs`, swaps `messages[0]` to `join_phase_prompt`,
//! removes `fork_subagents`, and continues multi-turn execution in `AgentPhase::Join`.

use crate::ai::endpoints::ollama::OllamaMessage;
use crate::ai::endpoints::{ActiveClient, EndpointCooldown, RetryPolicy};
use crate::ai::pmm::context::AgentContext;
use crate::ai::pmm::prompts::{final_turn_nudge, join_phase_prompt, plan_phase_prompt};
use crate::ai::subagent::{SubagentForkCtx, format_joined_results, run_subagents_fork};
use crate::ai::tools::fork_subagents::{FORK_SUBAGENTS_TOOL, parse_fork_subagents_arg};
use crate::ai::tools::grep_para::{
    IndexedParagraph, PREVIEW_MAX_CHARS, index_paragraphs, parse_para_ids_arg,
};
use crate::ai::tools::list_dir::execute_list_dir;
use crate::ai::tools::memory::execute_memory;
use crate::ai::tools::read_file::execute_read_file;
use crate::ai::tools::{ToolCaller, find_tool, push_unavailable_tools, tool_schemas_for};
use crate::ai::{AgentStep, AgentStepKind, AiEvent, AiStatus, RetryNotice, TokenUsage};
use crate::config::{AiApiFormat, AiConfig};
use eframe::egui;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// Execution phase of the main agent run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentPhase {
    /// Decides between direct single-agent execution and calling `fork_subagents`.
    Plan,
    /// Synthesizes joined sub-agent results across one or more post-join turns (no re-forking).
    Join,
}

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

/// Immutable workspace root and open-editor buffer snapshot passed to background AI runs.
#[derive(Clone, Debug, Default)]
pub struct WorkspaceContext {
    pub root: PathBuf,
    pub open_buffers: HashMap<PathBuf, String>,
}

/// Shares a canonicalized workspace root and open-editor snapshots across main and sub-agents.
pub struct SharedWorkspace {
    canon_root: Option<PathBuf>,
    open_buffers: HashMap<PathBuf, String>,
}

impl SharedWorkspace {
    pub fn new(ctx: Option<WorkspaceContext>) -> Self {
        match ctx {
            Some(ws) => {
                let canon_root = std::fs::canonicalize(&ws.root).ok();
                Self {
                    canon_root,
                    open_buffers: ws.open_buffers,
                }
            }
            None => Self {
                canon_root: None,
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
}

impl WorkspaceToolLimits {
    pub fn from_config(config: &AiConfig) -> Self {
        Self {
            read_file_max_lines: config.read_file_max_lines,
            read_file_max_bytes: config.read_file_max_bytes,
            list_dir_max_entries: config.list_dir_max_entries,
            memory_max_bytes: config.memory_max_bytes,
        }
    }
}

/// Parameters for one background streaming AI run (Chat or unified tool).
pub struct AgentRequest {
    pub job_id: u64,
    pub config: AiConfig,
    /// PMM history for stateful Chat requests; empty for stateless prompt-only tools.
    pub history: Vec<OllamaMessage>,
    /// Fully assembled prompt for the current user turn.
    pub user_prompt: String,
    /// Optional active file snapshot, char span, and `is_selection` flag enabling tools.
    /// When `is_selection` is `false`, `list_paras` marks the caret's paragraph `[CURSOR]`.
    pub document_context: Option<(String, usize, usize, bool)>,
    /// Optional workspace root and open-editor snapshots enabling `read_file` and `list_dir`.
    pub workspace_context: Option<WorkspaceContext>,
    /// Name of a tool invoked directly by the user (e.g., `Ctrl+I` / `Grammar` chip),
    /// excluded from the `tools` array to avoid redundant self-calls during reasoning.
    pub direct_tool_name: Option<String>,
    /// Shared per-`(endpoint, model)` cooldown gate across concurrent jobs and sub-agents.
    pub cooldown: Arc<EndpointCooldown>,
    pub tx: Sender<AiEvent>,
    pub egui_ctx: egui::Context,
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

/// Shared single-turn streaming + retry + reasoning/truncation handler reused by both the
/// main agent (`src/ai/agent.rs`) and worker sub-agents (`src/ai/subagent.rs`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_inference_turn<FD, FR, FS>(
    client: &ActiveClient,
    retry_policy: &RetryPolicy,
    cooldown: Option<&EndpointCooldown>,
    max_tokens: u32,
    messages: &[OllamaMessage],
    tools: Option<&[serde_json::Value]>,
    turn_num: usize,
    force_final: bool,
    usage: &mut TokenUsage,
    mut on_delta: FD,
    mut on_retry: FR,
    mut on_step: FS,
) -> Result<TurnOutcome, String>
where
    FD: FnMut(&str, &str),
    FR: FnMut(RetryNotice),
    FS: FnMut(AgentStep, &TokenUsage),
{
    let turn_start = Instant::now();
    let mut retry_wait_ms = 0u64;
    let resp = match client.chat_stream_with_retry(
        retry_policy,
        cooldown,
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
            let wait_label = crate::ui::theme::format_duration_ms(wait_ms);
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
        Ok(r) => r,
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
            return Err(msg);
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
        } else if trimmed.is_empty()
            && resp
                .message
                .thinking
                .as_deref()
                .is_none_or(|t| t.trim().is_empty())
        {
            let stop = resp.done_reason.as_deref().unwrap_or("none");
            let note = format!(
                "Endpoint returned empty content ({} output token(s), stop={}). The model may have emitted hidden reasoning or an unsupported chunk format.",
                resp.eval_count, stop
            );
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

/// Executes a bounded multi-turn streaming agent request on the current thread.
pub fn run_agent_request(req: AgentRequest) {
    let AgentRequest {
        job_id,
        config,
        history,
        user_prompt,
        document_context,
        workspace_context,
        direct_tool_name,
        cooldown,
        tx,
        egui_ctx,
    } = req;

    let workspace = SharedWorkspace::new(workspace_context);
    let has_doc = document_context.is_some();
    let has_workspace = workspace.has_workspace();
    let has_any_tool = has_doc || has_workspace;
    let ws_limits = WorkspaceToolLimits::from_config(&config);
    let mut max_turns = if has_any_tool {
        config.max_turns.max(1)
    } else {
        1
    };
    let retry_policy = RetryPolicy::from_config(&config);
    let mut usage = TokenUsage::from_config(&config);

    let emit_step = |step: AgentStep, usage_snap: &TokenUsage| {
        let _ = tx.send(AiEvent::Step {
            job_id,
            step: Box::new(step),
            usage: Box::new(usage_snap.clone()),
        });
        egui_ctx.request_repaint();
    };

    let client = match ActiveClient::from_config(&config) {
        Ok(c) => c,
        Err(err) => {
            let msg = format!("Error: {}", err);
            emit_step(
                AgentStep::new(1, AgentStepKind::Error, "Client init failed", msg.clone()),
                &usage,
            );
            let _ = tx.send(AiEvent::Finished {
                job_id,
                status: AiStatus::Failed,
                response_text: msg,
                usage: Box::new(usage),
            });
            egui_ctx.request_repaint();
            return;
        }
    };

    let max_chars = agent_char_budget(&config);
    let mut agent_ctx = AgentContext::with_history(
        plan_phase_prompt(
            &config.system_prompt,
            direct_tool_name.as_deref(),
            has_doc,
            has_workspace,
        ),
        &history,
        user_prompt,
        max_chars,
    );

    let doc_index = SharedDocIndex::new(document_context);
    let mut plan_excl: Vec<&str> = Vec::new();
    push_unavailable_tools(&mut plan_excl, has_doc, has_workspace);
    if let Some(name) = direct_tool_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        plan_excl.push(name);
    }
    let mut phase = AgentPhase::Plan;
    let mut tool_list = has_any_tool.then(|| tool_schemas_for(ToolCaller::Main, None, &plan_excl));
    let mut final_text = String::new();
    let mut status = AiStatus::Done;

    let mut turn_idx = 0usize;
    while turn_idx < max_turns {
        let turn_num = turn_idx + 1;
        let is_last_turn = turn_num == max_turns;
        let tools = if is_last_turn {
            if turn_idx > 0 {
                agent_ctx.push_user(final_turn_nudge().to_string());
            }
            None
        } else {
            tool_list.as_deref()
        };

        let tx_delta = tx.clone();
        let ctx_delta = egui_ctx.clone();
        let tx_retry = tx.clone();
        let ctx_retry = egui_ctx.clone();

        let turn_res = run_inference_turn(
            &client,
            &retry_policy,
            Some(cooldown.as_ref()),
            config.max_tokens,
            &agent_ctx.messages,
            tools,
            turn_num,
            is_last_turn || !has_any_tool,
            &mut usage,
            |thinking_delta, content_delta| {
                let _ = tx_delta.send(AiEvent::Delta {
                    job_id,
                    turn: turn_num,
                    thinking_delta: thinking_delta.to_string(),
                    content_delta: content_delta.to_string(),
                });
                ctx_delta.request_repaint();
            },
            |notice| {
                let _ = tx_retry.send(AiEvent::ResetTurn {
                    job_id,
                    turn: turn_num,
                    retry: Some(notice),
                });
                ctx_retry.request_repaint();
            },
            |step, u| emit_step(step, u),
        );

        let step_res = match turn_res {
            Ok(res) => res,
            Err(err_msg) => {
                final_text = err_msg;
                status = AiStatus::Failed;
                break;
            }
        };

        if let Some(text) = step_res.text_output
            && !text.is_empty()
        {
            final_text = text;
        }
        if step_res.finished {
            if step_res.failed {
                status = AiStatus::Failed;
            }
            break;
        }

        let mut assistant_msg = step_res.assistant_msg;
        let tool_calls = assistant_msg.tool_calls.clone().unwrap_or_default();
        let call_ids = assign_tool_call_ids(
            &mut assistant_msg,
            turn_num,
            config.api_format == AiApiFormat::OpenAi,
        );
        agent_ctx.push_assistant(assistant_msg);

        let mut transitioned_to_join = false;
        for (call, call_id) in tool_calls.into_iter().zip(call_ids.into_iter()) {
            let name = call.function.name.trim();
            let args_str = call.function.arguments.to_string();
            let tool_start = Instant::now();

            let (result_text, followup_prompt, previews) = if name == "fork_subagents" {
                if phase == AgentPhase::Join || transitioned_to_join {
                    (
                        "`fork_subagents` was already executed in this run; synthesize the joined results instead."
                            .to_string(),
                        None,
                        Vec::new(),
                    )
                } else {
                    match parse_fork_subagents_arg(&call.function.arguments, config.max_subagents) {
                        Ok(tasks) => {
                            let outcomes = run_subagents_fork(
                                tasks,
                                SubagentForkCtx {
                                    job_id,
                                    after_turn: turn_num,
                                    config: &config,
                                    doc_index: &doc_index,
                                    workspace: &workspace,
                                    cooldown: &cooldown,
                                    tx: &tx,
                                    egui_ctx: &egui_ctx,
                                },
                            );
                            // Track sub-agent tokens separately so parent eval token/s stays accurate.
                            for out in &outcomes {
                                usage.subagent_prompt_tokens = usage
                                    .subagent_prompt_tokens
                                    .saturating_add(out.usage.prompt_tokens);
                                usage.subagent_completion_tokens = usage
                                    .subagent_completion_tokens
                                    .saturating_add(out.usage.completion_tokens);
                            }
                            let joined = format_joined_results(&outcomes);
                            transitioned_to_join = true;
                            (
                                joined,
                                Some(FORK_SUBAGENTS_TOOL.followup_prompt),
                                Vec::new(),
                            )
                        }
                        Err(err) => (
                            format!("Invalid `fork_subagents` arguments: {}", err),
                            None,
                            Vec::new(),
                        ),
                    }
                }
            } else {
                execute_common_tool(
                    ToolCaller::Main,
                    None,
                    name,
                    &call.function.arguments,
                    &doc_index,
                    &workspace,
                    ws_limits,
                    &mut agent_ctx,
                )
            };

            let tool_ms = tool_start.elapsed().as_millis() as u64;
            let combined_detail = format_tool_detail(&args_str, &result_text);
            emit_step(
                AgentStep::new(turn_num, AgentStepKind::Tool, name, combined_detail)
                    .with_previews(previews)
                    .with_metrics(tool_ms, 0, 0),
                &usage,
            );
            agent_ctx.push_tool_result_deferred(
                name,
                call_id.as_deref(),
                result_text,
                followup_prompt,
            );
        }
        agent_ctx.trim_to_budget();

        if transitioned_to_join {
            phase = AgentPhase::Join;
            agent_ctx.set_system_prompt(join_phase_prompt(
                &config.system_prompt,
                has_doc,
                has_workspace,
            ));
            let mut join_excl = plan_excl.clone();
            join_excl.push("fork_subagents");
            tool_list = has_any_tool.then(|| tool_schemas_for(ToolCaller::Main, None, &join_excl));
            // Guarantee at least `post_join_min_turns` remaining turns for synthesis/follow-ups.
            let min_total = turn_num.saturating_add(config.post_join_min_turns.max(1));
            if max_turns < min_total {
                max_turns = min_total;
                usage.max_turns = max_turns;
            }
        }

        turn_idx += 1;
    }

    let _ = tx.send(AiEvent::Finished {
        job_id,
        status,
        response_text: final_text,
        usage: Box::new(usage),
    });
    egui_ctx.request_repaint();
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unified_tool_lists_indexes_fetches_ids_and_enforces_scope() {
        let mut ctx = AgentContext::with_history("sys".into(), &[], "user".into(), 4096);
        let doc = "\\section{Intro}\nFirst para.\n\nSecond para.\n\nThird para.\n";
        let start = doc.find("Second").unwrap();
        let end = start + "Second para.".len();
        let doc_index = SharedDocIndex::new(Some((doc.to_string(), start, end, true)));
        let ws = SharedWorkspace::new(None);
        let ws_limits = WorkspaceToolLimits {
            read_file_max_lines: 400,
            read_file_max_bytes: 24_576,
            list_dir_max_entries: 200,
            memory_max_bytes: 16_384,
        };

        let (bad, bad_guide, _) = execute_common_tool(
            ToolCaller::Main,
            None,
            "shell",
            &json!({}),
            &doc_index,
            &ws,
            ws_limits,
            &mut ctx,
        );
        assert!(bad.contains("not permitted"));
        assert!(bad_guide.is_none());

        // Sub-agents cannot invoke MainOnly `fork_subagents`, and Main cannot invoke `report_status`.
        let (sub_fork, _, _) = execute_common_tool(
            ToolCaller::Subagent,
            None,
            "fork_subagents",
            &json!({}),
            &doc_index,
            &ws,
            ws_limits,
            &mut ctx,
        );
        assert!(sub_fork.contains("MainOnly"));
        let (main_status, _, _) = execute_common_tool(
            ToolCaller::Main,
            None,
            "report_status",
            &json!({}),
            &doc_index,
            &ws,
            ws_limits,
            &mut ctx,
        );
        assert!(main_status.contains("SubagentOnly"));

        let (sub_mem, _, _) = execute_common_tool(
            ToolCaller::Subagent,
            None,
            "memory",
            &json!({ "action": "read" }),
            &doc_index,
            &ws,
            ws_limits,
            &mut ctx,
        );
        assert!(sub_mem.contains("MainOnly"));

        let (list_out, list_guide, previews) = execute_common_tool(
            ToolCaller::Main,
            None,
            "list_paras",
            &json!({}),
            &doc_index,
            &ws,
            ws_limits,
            &mut ctx,
        );
        assert!(list_out.contains("[P1] (Intro"));
        assert!(list_out.contains("[P2] (Intro"));
        assert!(list_out.contains("[SELECTED]"));
        assert!(list_guide.is_some());
        assert_eq!(previews.len(), 3);
        assert_eq!(previews[0].0, "P1");
        assert!(previews[0].1.contains("First para."));

        let (fetched, ok_guide, _) = execute_common_tool(
            ToolCaller::Main,
            None,
            "grep_para",
            &json!({ "ids": ["P1", "P2"] }),
            &doc_index,
            &ws,
            ws_limits,
            &mut ctx,
        );
        assert!(fetched.contains("[Paragraph P1]\nFirst para."));
        assert!(fetched.contains("[Paragraph P2]\nSecond para."));
        assert!(ok_guide.is_some());
        assert!(ctx.already_fetched_id(1));
        assert!(ctx.already_fetched_id(2));
        assert!(!ctx.already_fetched_id(3));

        let (dup, _, _) = execute_common_tool(
            ToolCaller::Main,
            None,
            "grep_para",
            &json!({ "ids": ["P1"] }),
            &doc_index,
            &ws,
            ws_limits,
            &mut ctx,
        );
        assert!(dup.contains("already fetched"));

        let (gram_msg, gram_guide, _) = execute_common_tool(
            ToolCaller::Main,
            None,
            "grammar",
            &json!({}),
            &doc_index,
            &ws,
            ws_limits,
            &mut ctx,
        );
        assert!(gram_msg.contains("no executor"));
        assert!(gram_guide.unwrap().contains("Improved Text:"));
    }
}
