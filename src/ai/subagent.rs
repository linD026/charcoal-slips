//! Bounded parallel sub-agent runner for the `fork_subagents` workflow.
//!
//! Spawns up to `config.max_concurrent_subagents` worker threads inside `std::thread::scope`
//! sharing a single lazy [`SharedDocIndex`] and [`EndpointCooldown`] gate. Sub-agents are
//! strictly stateless (never reading from or writing to PMM / `.ccslips/ccslips.db`).

use crate::ai::OllamaMessage;
use crate::ai::endpoints::{ActiveClient, EndpointCooldown, RetryPolicy};
use crate::ai::pmm::context::AgentContext;
use crate::ai::pmm::prompts::{final_turn_nudge, subagent_system_prompt};
use crate::ai::runtime::{
    SharedDocIndex, SharedWorkspace, TurnError, WorkspaceToolLimits, agent_char_budget,
    assign_tool_call_ids, execute_common_tool, format_tool_detail, run_inference_turn,
};
use crate::ai::tools::fork_subagents::ParsedSubagentTask;
use crate::ai::tools::report_status::parse_status_arg;
use crate::ai::tools::{ToolCaller, push_unavailable_tools, tool_schemas_for};
use crate::ai::{
    AgentStep, AgentStepKind, AiEvent, AiStatus, RetryNotice, SubagentState, TokenUsage,
};
use crate::config::{AiApiFormat, AiConfig};
use eframe::egui;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

/// Final outcome returned from one sub-agent back to the main agent for the `Join` phase.
#[derive(Clone, Debug)]
pub struct SubagentOutcome {
    pub name: String,
    pub status: AiStatus,
    pub output: String,
    pub usage: TokenUsage,
}

/// Shared execution inputs passed to every forked sub-agent.
pub struct SubagentForkCtx<'a> {
    pub job_id: u64,
    pub after_turn: usize,
    pub config: &'a AiConfig,
    pub doc_index: &'a SharedDocIndex,
    pub workspace: &'a SharedWorkspace,
    pub cooldown: &'a Arc<EndpointCooldown>,
    pub cancel: &'a Arc<AtomicBool>,
    pub tx: &'a Sender<AiEvent>,
    pub egui_ctx: &'a egui::Context,
}

/// Executes `tasks` in parallel (bounded by `config.max_concurrent_subagents`) and returns
/// all outcomes in original plan order (partial join: failed sub-agents carry `AiStatus::Failed`).
pub fn run_subagents_fork(
    tasks: Vec<ParsedSubagentTask>,
    ctx: SubagentForkCtx<'_>,
) -> Vec<SubagentOutcome> {
    let total = tasks.len();
    // Emit every planned sub-agent upfront so the UI shows queued rows immediately.
    for (id, task) in tasks.iter().enumerate() {
        let initial = SubagentState {
            id,
            name: task.name.clone(),
            role: task.role.clone(),
            task_prompt: task.task_prompt.clone(),
            after_turn: ctx.after_turn,
            status: AiStatus::Running,
            status_text: "Queued".to_string(),
            active_retry: None,
            output: String::new(),
            steps: Vec::new(),
            usage: TokenUsage::from_config(ctx.config),
            raw_messages: Vec::new(),
            task_id: None,
            subagent_note_id: None,
            note_file: None,
            note_lines: 0,
            note_bytes: 0,
        };
        let _ = ctx.tx.send(AiEvent::SubagentStarted {
            job_id: ctx.job_id,
            state: Box::new(initial),
        });
    }
    ctx.egui_ctx.request_repaint();

    let worker_count = total.min(ctx.config.max_concurrent_subagents.max(1));
    let next_idx = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<SubagentOutcome>>> = Mutex::new(vec![None; total]);
    let tasks_ref = &tasks;
    let ctx_ref = &ctx;

    // Build one HTTP client per wave so concurrent workers share its TLS/connection pool
    // and any learned endpoint capability flags (`temperature_unsupported`, `stream_options`).
    let shared_client = ActiveClient::from_config(ctx.config);
    let shared_client_ref = &shared_client;

    thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| {
                loop {
                    let id = next_idx.fetch_add(1, Ordering::Relaxed);
                    if id >= total {
                        break;
                    }
                    if ctx_ref.cancel.load(Ordering::Relaxed) {
                        let msg = "Stopped by user".to_string();
                        let _ = ctx_ref.tx.send(AiEvent::SubagentStatus {
                            job_id: ctx_ref.job_id,
                            sub_id: id,
                            status_text: "Stopped".to_string(),
                            retry: None,
                        });
                        let _ = ctx_ref.tx.send(AiEvent::SubagentFinished {
                            job_id: ctx_ref.job_id,
                            sub_id: id,
                            status: AiStatus::Failed,
                            output: msg.clone(),
                            usage: Box::new(TokenUsage::from_config(ctx_ref.config)),
                            raw_messages: Vec::new(),
                        });
                        ctx_ref.egui_ctx.request_repaint();
                        if let Ok(mut guard) = results.lock() {
                            guard[id] = Some(SubagentOutcome {
                                name: tasks_ref[id].name.clone(),
                                status: AiStatus::Failed,
                                output: msg,
                                usage: TokenUsage::from_config(ctx_ref.config),
                            });
                        }
                        continue;
                    }
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run_single_subagent(id, &tasks_ref[id], ctx_ref, shared_client_ref)
                    }))
                    .unwrap_or_else(|_| {
                        let msg = "Sub-agent panicked unexpectedly.".to_string();
                        let _ = ctx_ref.tx.send(AiEvent::SubagentFinished {
                            job_id: ctx_ref.job_id,
                            sub_id: id,
                            status: AiStatus::Failed,
                            output: msg.clone(),
                            usage: Box::new(TokenUsage::from_config(ctx_ref.config)),
                            raw_messages: Vec::new(),
                        });
                        ctx_ref.egui_ctx.request_repaint();
                        SubagentOutcome {
                            name: tasks_ref[id].name.clone(),
                            status: AiStatus::Failed,
                            output: msg,
                            usage: TokenUsage::from_config(ctx_ref.config),
                        }
                    });
                    if let Ok(mut guard) = results.lock() {
                        guard[id] = Some(outcome);
                    }
                }
            });
        }
    });

    results
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .enumerate()
        .map(|(id, opt)| {
            opt.unwrap_or_else(|| SubagentOutcome {
                name: tasks[id].name.clone(),
                status: AiStatus::Failed,
                output: "Sub-agent exited without returning an outcome.".to_string(),
                usage: TokenUsage::from_config(ctx.config),
            })
        })
        .collect()
}

/// Formats joined sub-agent outcomes for injection as `[Tool Output: fork_subagents]`.
#[cfg(test)]
pub fn format_joined_results(outcomes: &[SubagentOutcome]) -> String {
    let mut blocks = Vec::with_capacity(outcomes.len());
    for out in outcomes {
        let header = match out.status {
            AiStatus::Done => format!("[Subagent: {} | Status: Done]", out.name),
            AiStatus::Failed => format!("[Subagent: {} | Status: FAILED]", out.name),
            AiStatus::Running => format!("[Subagent: {} | Status: Incomplete]", out.name),
        };
        let body = if out.status == AiStatus::Failed && !out.output.starts_with("[FAILED:") {
            format!("[FAILED: {}]", out.output.trim())
        } else {
            out.output.trim().to_string()
        };
        blocks.push(format!("{}\n{}", header, body));
    }
    blocks.join("\n\n")
}

/// Formats joined sub-agent outcomes using persisted note manifests.
///
/// When `force_notes` is `false` and a worker's full output is `<= inline_max_bytes`,
/// includes the full output inline to avoid an extra round-trip (the note file is still
/// persisted on disk). Otherwise emits a compact summary manifest directing the main
/// agent to call `read_subagent_note` selectively.
pub fn format_joined_results_manifest(
    task_id: &str,
    persisted: &[crate::ai::subagent_notes::PersistedSubagentNote],
    outcomes: &[SubagentOutcome],
    inline_max_bytes: usize,
    force_notes: bool,
) -> String {
    let mut blocks = Vec::with_capacity(outcomes.len() + 1);
    blocks.push(format!("[Subagent Wave task_id={}]", task_id));
    for (idx, out) in outcomes.iter().enumerate() {
        let note = persisted.get(idx);
        let sid = note.map(|n| n.subagent_id.as_str()).unwrap_or("S?");
        let status_label = match out.status {
            AiStatus::Done => "Done",
            AiStatus::Failed => "FAILED",
            AiStatus::Running => "Incomplete",
        };
        let raw_body = if out.status == AiStatus::Failed && !out.output.starts_with("[FAILED:") {
            format!("[FAILED: {}]", out.output.trim())
        } else {
            out.output.trim().to_string()
        };
        let inline = !force_notes && raw_body.len() <= inline_max_bytes;
        if inline {
            if let Some(n) = note {
                blocks.push(format!(
                    "[Subagent: {} ({}) | Status: {} | {} lines | {} bytes | saved]\n{}",
                    sid, out.name, status_label, n.lines, n.bytes, raw_body
                ));
            } else {
                blocks.push(format!(
                    "[Subagent: {} ({}) | Status: {}]\n{}",
                    sid, out.name, status_label, raw_body
                ));
            }
        } else if let Some(n) = note {
            blocks.push(format!(
                "[Subagent: {} ({}) | Status: {} | {} lines | {} bytes | Summary Only]\nSummary: {}\nCall `read_subagent_note(task_id=\"{}\", subagent_id=\"{}\")` to read full details.",
                sid, out.name, status_label, n.lines, n.bytes, n.summary, task_id, sid
            ));
        } else {
            blocks.push(format!(
                "[Subagent: {} ({}) | Status: {}]\n{}",
                sid, out.name, status_label, raw_body
            ));
        }
    }
    blocks.join("\n\n")
}

/// Per-message byte cap for retained sub-agent `raw_messages` inspection fields.
const MAX_SUBAGENT_RAW_MSG_BYTES: usize = 8 * 1024;
/// Total byte budget retained per finished sub-agent `raw_messages` transcript.
const MAX_SUBAGENT_RAW_TOTAL_BYTES: usize = 64 * 1024;
const RAW_MSG_BUDGET_PLACEHOLDER: &str = "[omitted to keep raw_messages within memory budget]";

fn truncate_utf8_with_notice(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let dropped = text.len() - max_bytes;
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.truncate(cut);
    text.push_str(&format!("\n… [truncated {} bytes]", dropped));
}

/// Bounds in-memory sub-agent `raw_messages` inspection snapshots without touching PMM.
///
/// Caps oversized `content`/`thinking` bodies first, then replaces oldest non-system
/// message bodies with a short placeholder if total bytes still exceed the per-sub-agent budget.
fn cap_raw_messages(messages: &mut [OllamaMessage]) {
    for msg in messages.iter_mut() {
        if let Some(ref mut content) = msg.content {
            truncate_utf8_with_notice(content, MAX_SUBAGENT_RAW_MSG_BYTES);
            content.shrink_to_fit();
        }
        if let Some(ref mut thinking) = msg.thinking {
            truncate_utf8_with_notice(thinking, MAX_SUBAGENT_RAW_MSG_BYTES);
            thinking.shrink_to_fit();
        }
    }
    let mut total_bytes: usize = messages.iter().map(OllamaMessage::approx_bytes).sum();
    if total_bytes <= MAX_SUBAGENT_RAW_TOTAL_BYTES {
        return;
    }
    // Preserve index 0 (system prompt) and newest messages when trimming to fit budget.
    for msg in messages.iter_mut().skip(1) {
        if total_bytes <= MAX_SUBAGENT_RAW_TOTAL_BYTES {
            break;
        }
        let before = msg.approx_bytes();
        if let Some(ref mut thinking) = msg.thinking {
            thinking.clear();
            thinking.shrink_to_fit();
        }
        if let Some(ref mut content) = msg.content
            && content.len() > RAW_MSG_BUDGET_PLACEHOLDER.len()
        {
            content.clear();
            content.push_str(RAW_MSG_BUDGET_PLACEHOLDER);
            content.shrink_to_fit();
        }
        let after = msg.approx_bytes();
        total_bytes = total_bytes.saturating_sub(before.saturating_sub(after));
    }
}

fn run_single_subagent(
    sub_id: usize,
    task: &ParsedSubagentTask,
    ctx: &SubagentForkCtx<'_>,
    shared_client: &Result<ActiveClient, crate::ai::endpoints::types::OllamaError>,
) -> SubagentOutcome {
    let job_id = ctx.job_id;
    let tx = ctx.tx;
    let egui_ctx = ctx.egui_ctx;
    let config = ctx.config;
    let mut usage = TokenUsage::from_config(config);
    let max_turns = config.subagent_max_turns.max(1);
    usage.max_turns = max_turns;

    let set_status = |text: String, retry: Option<RetryNotice>| {
        let _ = tx.send(AiEvent::SubagentStatus {
            job_id,
            sub_id,
            status_text: text,
            retry,
        });
        egui_ctx.request_repaint();
    };
    let emit_step = |step: AgentStep, usage_snap: &TokenUsage| {
        let _ = tx.send(AiEvent::SubagentStep {
            job_id,
            sub_id,
            step: Box::new(step),
            usage: Box::new(usage_snap.clone()),
        });
        egui_ctx.request_repaint();
    };

    set_status("Starting...".to_string(), None);

    if ctx.cancel.load(Ordering::Relaxed) {
        let msg = "Stopped by user".to_string();
        set_status("Stopped".to_string(), None);
        let _ = tx.send(AiEvent::SubagentFinished {
            job_id,
            sub_id,
            status: AiStatus::Failed,
            output: msg.clone(),
            usage: Box::new(usage.clone()),
            raw_messages: Vec::new(),
        });
        egui_ctx.request_repaint();
        return SubagentOutcome {
            name: task.name.clone(),
            status: AiStatus::Failed,
            output: msg,
            usage,
        };
    }

    let client = match shared_client {
        Ok(c) => c,
        Err(err) => {
            let msg = format!("Error: {}", err);
            emit_step(
                AgentStep::new(1, AgentStepKind::Error, "Client init failed", msg.clone()),
                &usage,
            );
            set_status("Failed".to_string(), None);
            let _ = tx.send(AiEvent::SubagentFinished {
                job_id,
                sub_id,
                status: AiStatus::Failed,
                output: msg.clone(),
                usage: Box::new(usage.clone()),
                raw_messages: Vec::new(),
            });
            egui_ctx.request_repaint();
            return SubagentOutcome {
                name: task.name.clone(),
                status: AiStatus::Failed,
                output: msg,
                usage,
            };
        }
    };

    let has_doc = ctx.doc_index.has_document();
    let has_workspace = ctx.workspace.has_workspace();
    let ws_limits = WorkspaceToolLimits::from_config(config);
    let max_chars = agent_char_budget(config);
    let sys_prompt = subagent_system_prompt(
        &task.name,
        task.role.as_deref(),
        &task.allowed_tools,
        has_doc,
        has_workspace,
    );
    // Strictly stateless: empty PMM history (`&[]`).
    let mut agent_ctx =
        AgentContext::with_history(sys_prompt, &[], task.task_prompt.clone(), max_chars);
    let mut sub_excl = Vec::new();
    push_unavailable_tools(&mut sub_excl, has_doc, has_workspace);
    let tool_list = tool_schemas_for(ToolCaller::Subagent, Some(&task.allowed_tools), &sub_excl);
    let retry_policy = RetryPolicy::from_config(config);

    let mut final_text = String::new();
    let mut status = AiStatus::Done;
    let mut stopped = false;

    for turn_idx in 0..max_turns {
        if ctx.cancel.load(Ordering::Relaxed) {
            final_text = "Stopped by user".to_string();
            status = AiStatus::Failed;
            stopped = true;
            break;
        }
        let turn_num = turn_idx + 1;
        let is_last_turn = turn_idx + 1 == max_turns;
        let tools = if is_last_turn {
            if turn_idx > 0 {
                agent_ctx.push_user(final_turn_nudge().to_string());
            }
            None
        } else {
            Some(tool_list.as_slice())
        };

        let saw_delta = std::sync::atomic::AtomicBool::new(false);
        let turn_out = run_inference_turn(
            client,
            &retry_policy,
            Some(ctx.cooldown.as_ref()),
            ctx.cancel.as_ref(),
            config.max_tokens,
            &agent_ctx.messages,
            tools,
            turn_num,
            is_last_turn,
            &mut usage,
            |_t, _c| {
                if !saw_delta.swap(true, Ordering::Relaxed) {
                    set_status("Generating...".to_string(), None);
                }
            },
            |notice| {
                saw_delta.store(false, Ordering::Relaxed);
                let text = format!("Retrying ({}/{})...", notice.attempt, notice.max_attempts);
                set_status(text, Some(notice));
            },
            |step, u| emit_step(step, u),
        );

        match turn_out {
            Ok(step_res) => {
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
                let call_ids = assign_tool_call_ids(
                    &mut assistant_msg,
                    turn_num,
                    config.api_format == AiApiFormat::OpenAi,
                );
                let calls = assistant_msg.tool_calls.clone().unwrap_or_default();
                agent_ctx.push_assistant(assistant_msg);

                for (call, call_id) in calls.into_iter().zip(call_ids.into_iter()) {
                    if ctx.cancel.load(Ordering::Relaxed) {
                        final_text = "Stopped by user".to_string();
                        status = AiStatus::Failed;
                        stopped = true;
                        break;
                    }
                    let name = call.function.name.trim();
                    let args_str = call.function.arguments.to_string();
                    let tool_start = Instant::now();

                    let (result_text, followup_prompt, previews) = if name == "report_status" {
                        if !task.allowed_tools.iter().any(|t| t == "report_status") {
                            (
                                "Tool 'report_status' is not permitted for this sub-agent."
                                    .to_string(),
                                None,
                                Vec::new(),
                            )
                        } else if let Some(msg) = parse_status_arg(&call.function.arguments) {
                            set_status(msg.clone(), None);
                            (
                                format!("Status set to: {}", msg),
                                Some(
                                    crate::ai::tools::report_status::REPORT_STATUS_TOOL
                                        .followup_prompt,
                                ),
                                Vec::new(),
                            )
                        } else {
                            (
                                "Missing non-empty `status` string.".to_string(),
                                None,
                                Vec::new(),
                            )
                        }
                    } else {
                        set_status(format!("Running {}...", name), None);
                        execute_common_tool(
                            ToolCaller::Subagent,
                            Some(&task.allowed_tools),
                            name,
                            &call.function.arguments,
                            ctx.doc_index,
                            ctx.workspace,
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
                if stopped {
                    break;
                }
                agent_ctx.trim_to_budget();
            }
            Err(TurnError::Cancelled) => {
                final_text = "Stopped by user".to_string();
                status = AiStatus::Failed;
                stopped = true;
                break;
            }
            Err(TurnError::Failed(err_msg)) => {
                final_text = err_msg;
                status = AiStatus::Failed;
                break;
            }
        }
    }

    let final_status_text = if stopped {
        "Stopped".to_string()
    } else {
        match status {
            AiStatus::Done => "Done".to_string(),
            AiStatus::Failed => "Failed".to_string(),
            AiStatus::Running => "Done".to_string(),
        }
    };
    set_status(final_status_text, None);
    let mut raw_messages = agent_ctx.messages;
    cap_raw_messages(&mut raw_messages);
    let _ = tx.send(AiEvent::SubagentFinished {
        job_id,
        sub_id,
        status,
        output: final_text.clone(),
        usage: Box::new(usage.clone()),
        raw_messages,
    });
    egui_ctx.request_repaint();

    SubagentOutcome {
        name: task.name.clone(),
        status,
        output: final_text,
        usage,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_joined_results_marks_failed_and_done_subagents() {
        let outcomes = vec![
            SubagentOutcome {
                name: "Para P4".into(),
                status: AiStatus::Done,
                output: "No grammar errors.".into(),
                usage: TokenUsage::default(),
            },
            SubagentOutcome {
                name: "Para P5".into(),
                status: AiStatus::Failed,
                output: "Timeout after 300s".into(),
                usage: TokenUsage::default(),
            },
        ];
        let joined = format_joined_results(&outcomes);
        assert!(joined.contains("[Subagent: Para P4 | Status: Done]\nNo grammar errors."));
        assert!(
            joined.contains("[Subagent: Para P5 | Status: FAILED]\n[FAILED: Timeout after 300s]")
        );
    }

    #[test]
    fn cap_raw_messages_truncates_oversized_bodies_and_enforces_total_budget() {
        let mut msgs = vec![OllamaMessage::with_role_and_content("system", "sys")];
        for i in 0..16 {
            let mut big = "é".repeat(MAX_SUBAGENT_RAW_MSG_BYTES);
            big.push_str(&format!("-{i}"));
            msgs.push(OllamaMessage::tool_result(format!("call_{i}"), big));
        }
        cap_raw_messages(&mut msgs);

        assert_eq!(msgs[0].content.as_deref(), Some("sys"));
        assert!(msgs.iter().all(|m| {
            m.content
                .as_deref()
                .is_some_and(|c| c.len() <= MAX_SUBAGENT_RAW_MSG_BYTES + 64)
        }));
        let total: usize = msgs.iter().map(OllamaMessage::approx_bytes).sum();
        assert!(total <= MAX_SUBAGENT_RAW_TOTAL_BYTES);
        assert_eq!(msgs[1].content.as_deref(), Some(RAW_MSG_BUDGET_PLACEHOLDER));
    }
}
