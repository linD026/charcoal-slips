//! Shared streaming turn and step controller for single-agent and multi-agent fork-join runs.
//!
//! Dispatches registered tools from `src/ai/tools/` with strict [`ToolScope`] enforcement
//! (`MainOnly`, `SubagentOnly`, `Both`). During `AgentPhase::Plan`, the main agent decides
//! whether to answer directly or invoke `fork_subagents`, after which the host runs bounded
//! parallel sub-agents via `src/ai/subagent.rs`, swaps `messages[0]` to `join_phase_prompt`,
//! removes `fork_subagents`, and continues multi-turn execution in `AgentPhase::Join`.

use crate::ai::endpoints::types::OllamaMessage;
use crate::ai::endpoints::{ActiveClient, EndpointCooldown, RetryPolicy};
use crate::ai::pmm::context::AgentContext;
use crate::ai::pmm::prompts::{final_turn_nudge, join_phase_prompt, plan_phase_prompt};
use crate::ai::runtime::{
    SharedDocIndex, SharedWorkspace, TurnError, WorkspaceContext, WorkspaceToolLimits,
    agent_char_budget, assign_tool_call_ids, execute_common_tool, format_tool_detail,
    run_inference_turn,
};
use crate::ai::subagent::{SubagentForkCtx, format_joined_results_manifest, run_subagents_fork};
use crate::ai::tools::fork_subagents::{FORK_SUBAGENTS_TOOL, parse_fork_subagents_arg};
use crate::ai::tools::{ToolCaller, push_unavailable_tools, tool_schemas_for};
use crate::ai::{AgentStep, AgentStepKind, AiEvent, AiStatus, TokenUsage};
use crate::config::{AiApiFormat, AiConfig};
use eframe::egui;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Instant;

/// Execution phase of the main agent run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentPhase {
    /// Decides between direct single-agent execution and calling `fork_subagents`.
    Plan,
    /// Synthesizes joined sub-agent results across one or more post-join turns (no re-forking).
    Join,
}

/// Parameters for one background streaming AI run (Chat or unified tool).
pub struct AgentRequest {
    pub job_id: u64,
    /// Active session ID targeted by `summarize_session` and sub-agent notes (independent of workspace).
    pub session_id: String,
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
    /// When `true`, forces sub-agent outputs into summary-only note manifests regardless of size.
    pub force_subagent_notes: bool,
    /// Shared per-`(endpoint, model)` cooldown gate across concurrent jobs and sub-agents.
    pub cooldown: Arc<EndpointCooldown>,
    /// Cooperative cancellation flag shared with all sub-agents spawned by this job.
    pub cancel: Arc<AtomicBool>,
    pub tx: Sender<AiEvent>,
    pub egui_ctx: egui::Context,
}

/// Persists a sub-agent wave unless cancelled; when cancelled, skips writing and removes any
/// existing note files for `task_id` so cancelled waves leave zero host artifacts behind.
#[allow(clippy::too_many_arguments)]
fn finalize_wave_notes(
    root: Option<&std::path::Path>,
    session_id: &str,
    task_id: &str,
    req_snippet: &str,
    outcomes: &[crate::ai::subagent::SubagentOutcome],
    task_roles: &[Option<String>],
    max_tasks: usize,
    cancelled: bool,
) -> Vec<crate::ai::subagent_notes::PersistedSubagentNote> {
    let Some(root) = root else {
        return Vec::new();
    };
    if cancelled {
        let _ = crate::ai::subagent_notes::remove_task(root, session_id, task_id);
        return Vec::new();
    }
    let clean_req = req_snippet
        .split_once("\n\n")
        .filter(|(h, _)| h.starts_with("[Subagent Notes Index]"))
        .map_or(req_snippet, |(_, rest)| rest);
    crate::ai::subagent_notes::persist_wave_notes(
        root, session_id, task_id, clean_req, outcomes, task_roles, max_tasks,
    )
    .unwrap_or_default()
}

/// Executes a bounded multi-turn streaming agent request on the current thread.
pub fn run_agent_request(req: AgentRequest) {
    let AgentRequest {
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
    } = req;

    let workspace = SharedWorkspace::new(workspace_context, &session_id);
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
    let mut wave_task_id: Option<String> = None;
    let is_cancelled = || cancel.load(Ordering::Relaxed);

    let emit_step = |step: AgentStep, usage_snap: &TokenUsage| {
        let _ = tx.send(AiEvent::Step {
            job_id,
            step: Box::new(step),
            usage: Box::new(usage_snap.clone()),
        });
        egui_ctx.request_repaint();
    };
    let finish_cancelled = |usage: TokenUsage, final_text: String, tid: Option<&str>| {
        if let (Some(root), Some(task_id)) = (workspace.canon_root(), tid) {
            let _ = crate::ai::subagent_notes::remove_task(root, workspace.session_id(), task_id);
        }
        let _ = tx.send(AiEvent::Finished {
            job_id,
            status: AiStatus::Failed,
            stopped: true,
            response_text: final_text,
            usage: Box::new(usage),
        });
        egui_ctx.request_repaint();
    };

    if is_cancelled() {
        finish_cancelled(usage, String::new(), None);
        return;
    }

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
                stopped: false,
                response_text: msg,
                usage: Box::new(usage),
            });
            egui_ctx.request_repaint();
            return;
        }
    };

    let max_chars = agent_char_budget(&config);
    // Auto-fetch compact `[Subagent Notes Index]` from META_AGENT_NOTE.md when available.
    let effective_user_prompt = if let Some(root) = workspace.canon_root()
        && let Some(meta_idx) = crate::ai::subagent_notes::render_meta_index_compact(
            root,
            workspace.session_id(),
            config.subagent_meta_max_bytes,
            config.subagent_notes_max_tasks.max(5),
        ) {
        format!("{}\n\n{}", meta_idx, user_prompt)
    } else {
        user_prompt
    };
    let req_snippet = effective_user_prompt.clone();
    let mut agent_ctx = AgentContext::with_history(
        plan_phase_prompt(
            &config.system_prompt,
            direct_tool_name.as_deref(),
            has_doc,
            has_workspace,
        ),
        &history,
        effective_user_prompt,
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
    let mut stopped = false;

    let mut turn_idx = 0usize;
    while turn_idx < max_turns {
        if is_cancelled() {
            stopped = true;
            status = AiStatus::Failed;
            break;
        }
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
            cancel.as_ref(),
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
            Err(TurnError::Cancelled) => {
                stopped = true;
                status = AiStatus::Failed;
                break;
            }
            Err(TurnError::Failed(err_msg)) => {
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
            if is_cancelled() {
                stopped = true;
                status = AiStatus::Failed;
                break;
            }
            let name = call.function.name.trim();
            let args_str = call.function.arguments.to_string();
            let tool_start = Instant::now();

            let (result_text, followup_prompt, previews) = if name == "summarize_session" {
                match crate::ai::tools::session_summary::execute_summarize_session_args(
                    &call.function.arguments,
                ) {
                    Ok((title, description)) => {
                        if is_cancelled() {
                            (
                                "Cancelled before updating session metadata.".to_string(),
                                None,
                                Vec::new(),
                            )
                        } else {
                            let _ = tx.send(AiEvent::SessionSummaryFinished {
                                session_id: workspace.session_id().to_string(),
                                request_id: 0,
                                cancelled: false,
                                result: Ok((title.clone(), description.clone())),
                            });
                            egui_ctx.request_repaint();
                            (
                                format!(
                                    "Updated session title to \"{}\" and abstract to \"{}\".",
                                    title, description
                                ),
                                Some(
                                    crate::ai::tools::session_summary::SUMMARIZE_SESSION_TOOL
                                        .followup_prompt,
                                ),
                                Vec::new(),
                            )
                        }
                    }
                    Err(err) => (
                        format!("Invalid `summarize_session` arguments: {}", err),
                        None,
                        Vec::new(),
                    ),
                }
            } else if name == "fork_subagents" {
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
                            let task_roles: Vec<Option<String>> =
                                tasks.iter().map(|t| t.role.clone()).collect();
                            let outcomes = run_subagents_fork(
                                tasks,
                                SubagentForkCtx {
                                    job_id,
                                    after_turn: turn_num,
                                    config: &config,
                                    doc_index: &doc_index,
                                    workspace: &workspace,
                                    cooldown: &cooldown,
                                    cancel: &cancel,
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
                            let task_id = crate::ai::subagent_notes::generate_task_id(job_id);
                            let wave_cancelled = is_cancelled();
                            let persisted = finalize_wave_notes(
                                workspace.canon_root(),
                                workspace.session_id(),
                                &task_id,
                                &req_snippet,
                                &outcomes,
                                &task_roles,
                                config.subagent_notes_max_tasks,
                                wave_cancelled,
                            );
                            if wave_cancelled {
                                stopped = true;
                                status = AiStatus::Failed;
                                break;
                            }
                            wave_task_id = Some(task_id.clone());
                            if !persisted.is_empty() {
                                let event_notes = persisted
                                    .iter()
                                    .enumerate()
                                    .map(|(i, n)| {
                                        (
                                            i,
                                            n.subagent_id.clone(),
                                            n.file_path.clone(),
                                            n.lines,
                                            n.bytes,
                                        )
                                    })
                                    .collect();
                                let _ = tx.send(AiEvent::SubagentNotesSaved {
                                    job_id,
                                    task_id: task_id.clone(),
                                    notes: event_notes,
                                });
                            }
                            let joined = format_joined_results_manifest(
                                &task_id,
                                &persisted,
                                &outcomes,
                                config.subagent_note_inline_max_bytes,
                                force_subagent_notes,
                            );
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
        if stopped {
            break;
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

    if stopped || is_cancelled() {
        finish_cancelled(usage, final_text, wave_task_id.as_deref());
        return;
    }

    let _ = tx.send(AiEvent::Finished {
        job_id,
        status,
        stopped: false,
        response_text: final_text,
        usage: Box::new(usage),
    });
    egui_ctx.request_repaint();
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
        let ws = SharedWorkspace::new(None, "main");
        let ws_limits = WorkspaceToolLimits {
            read_file_max_lines: 400,
            read_file_max_bytes: 24_576,
            list_dir_max_entries: 200,
            memory_max_bytes: 16_384,
            subagent_note_read_max_lines: 120,
            subagent_note_read_max_bytes: 16_384,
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

    #[test]
    fn finalize_wave_notes_skips_writes_and_removes_existing_task_when_cancelled() {
        let dir =
            std::env::temp_dir().join(format!("localleaf_cancel_wave_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let canon = std::fs::canonicalize(&dir).unwrap();

        let outcomes = vec![crate::ai::subagent::SubagentOutcome {
            name: "Worker A".into(),
            status: AiStatus::Done,
            output: "Some detailed note.".into(),
            usage: TokenUsage::default(),
        }];
        let roles = vec![Some("reviewer".to_string())];
        let task_id = "task_cancel_1";

        // First persist normally so an existing note file and META_AGENT_NOTE.md entry exist.
        let saved = finalize_wave_notes(
            Some(canon.as_path()),
            "main",
            task_id,
            "req",
            &outcomes,
            &roles,
            5,
            false,
        );
        assert_eq!(saved.len(), 1);
        assert!(canon.join(&saved[0].file_path).exists());

        // Cancelling removes the existing task note and skips creating new files.
        let cancelled_res = finalize_wave_notes(
            Some(canon.as_path()),
            "main",
            task_id,
            "req",
            &outcomes,
            &roles,
            5,
            true,
        );
        assert!(cancelled_res.is_empty());
        assert!(!canon.join(&saved[0].file_path).exists());
        assert!(
            finalize_wave_notes(
                Some(canon.as_path()),
                "main",
                "task_cancel_2",
                "req",
                &outcomes,
                &roles,
                5,
                true,
            )
            .is_empty()
        );
        let idx = crate::ai::subagent_notes::load_meta_index(&canon, "main");
        assert!(idx.session.is_empty() && idx.persistent.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
