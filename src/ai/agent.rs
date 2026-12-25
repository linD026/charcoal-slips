//! Shared streaming turn and step controller for Chat and unified AI tools.
//!
//! Dispatches registered tools from `src/ai/tools/` (executable tools such as `grep_para`
//! when a file snapshot and selection span are attached, and prompt-only tools such as
//! `grammar`). On the final turn (`max_turns - 1`), tools are disabled so the model must
//! emit its final answer.

use crate::ai::endpoints::ollama::OllamaMessage;
use crate::ai::endpoints::{ActiveClient, RetryPolicy};
use crate::ai::pmm::context::AgentContext;
use crate::ai::pmm::prompts::{build_chat_system_prompt, final_turn_nudge};
use crate::ai::tools::grep_para::{
    IndexedParagraph, PREVIEW_MAX_CHARS, index_paragraphs, parse_para_ids_arg,
};
use crate::ai::tools::{find_tool, tool_schemas_excluding};
use crate::ai::{AgentStep, AgentStepKind, AiEvent, AiStatus, RetryNotice, TokenUsage};
use crate::config::{AiApiFormat, AiConfig};
use eframe::egui;
use std::sync::mpsc::Sender;
use std::time::Instant;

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
    /// Name of a tool invoked directly by the user (e.g., `Ctrl+I` / `Grammar` chip),
    /// excluded from Ollama's `tools` array to avoid redundant self-calls during reasoning.
    pub direct_tool_name: Option<String>,
    pub tx: Sender<AiEvent>,
    pub egui_ctx: egui::Context,
}

/// Executes a bounded multi-turn streaming agent request on the current thread.
pub fn run_agent_request(req: AgentRequest) {
    let AgentRequest {
        job_id,
        config,
        history,
        user_prompt,
        document_context,
        direct_tool_name,
        tx,
        egui_ctx,
    } = req;

    let max_turns = if document_context.is_some() {
        config.max_turns.max(1)
    } else {
        1
    };
    let retry_policy = RetryPolicy::from_config(&config);
    let mut usage = TokenUsage::from_config(&config);

    let emit_step = |step: AgentStep, usage_snap: &TokenUsage| {
        let _ = tx.send(AiEvent::Step {
            job_id,
            step,
            usage: usage_snap.clone(),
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
                usage,
            });
            egui_ctx.request_repaint();
            return;
        }
    };

    // Rough char budget tied to configured `num_ctx` (~3 chars/token conservatively).
    let max_chars = config.num_ctx.saturating_mul(3).max(4096);
    let mut agent_ctx = AgentContext::with_history(
        build_chat_system_prompt(
            &config.system_prompt,
            direct_tool_name.as_deref(),
            document_context.is_some(),
        ),
        &history,
        user_prompt,
        max_chars,
    );

    let tool_list = document_context
        .as_ref()
        .map(|_| tool_schemas_excluding(direct_tool_name.as_deref()));
    // Index paragraphs once lazily when the first paragraph tool is invoked.
    let mut cached_paras: Option<Vec<IndexedParagraph>> = None;
    let mut final_text = String::new();
    let mut status = AiStatus::Done;

    for turn_idx in 0..max_turns {
        let turn_num = turn_idx + 1;
        let is_last_turn = turn_idx + 1 == max_turns;
        let tools = if is_last_turn {
            if turn_idx > 0 {
                agent_ctx.push_user(final_turn_nudge().to_string());
            }
            None
        } else {
            tool_list.as_deref()
        };

        let turn_start = Instant::now();
        let tx_delta = tx.clone();
        let ctx_delta = egui_ctx.clone();
        let tx_retry = tx.clone();
        let ctx_retry = egui_ctx.clone();
        // NOTE (future multi-agent workflow): Retry waits are currently scoped per reasoning
        // step inside `chat_stream_with_retry`. When concurrent agents share an endpoint,
        // coordinate this backoff through a shared cooldown state so all agents wait together.
        let resp = match client.chat_stream_with_retry(
            &retry_policy,
            &agent_ctx.messages,
            tools,
            |thinking_delta, content_delta| {
                let _ = tx_delta.send(AiEvent::Delta {
                    job_id,
                    turn: turn_num,
                    thinking_delta: thinking_delta.to_string(),
                    content_delta: content_delta.to_string(),
                });
                ctx_delta.request_repaint();
            },
            |attempt, max_attempts, wait, server_indicated, err| {
                let reason = err.to_string();
                let notice = RetryNotice {
                    attempt,
                    max_attempts,
                    resume_at: Instant::now() + wait,
                    server_indicated,
                    reason: reason.clone(),
                };
                let source = notice.wait_source_label();
                let _ = tx_retry.send(AiEvent::ResetTurn {
                    job_id,
                    turn: turn_num,
                    retry: Some(notice),
                });
                let wait_label = crate::ui::theme::format_duration_ms(wait.as_millis() as u64);
                let detail = format!(
                    "Attempt {}/{} failed: {}\nWaiting {} ({}) before retrying.",
                    attempt, max_attempts, reason, wait_label, source
                );
                let _ = tx_retry.send(AiEvent::Step {
                    job_id,
                    step: AgentStep::new(
                        turn_num,
                        AgentStepKind::Error,
                        format!("retry {}/{}", attempt, max_attempts),
                        detail,
                    ),
                    usage: usage.clone(),
                });
                ctx_retry.request_repaint();
            },
        ) {
            Ok(r) => r,
            Err(err) => {
                let elapsed_ms = turn_start.elapsed().as_millis() as u64;
                let msg = format!("Error: {}", err);
                emit_step(
                    AgentStep::new(
                        turn_num,
                        AgentStepKind::Error,
                        format!("Turn {} failed", turn_num),
                        msg.clone(),
                    )
                    .with_metrics(elapsed_ms, 0, 0),
                    &usage,
                );
                final_text = msg;
                status = AiStatus::Failed;
                break;
            }
        };
        let elapsed_ms = turn_start.elapsed().as_millis() as u64;
        usage.record_turn(turn_num, &resp, elapsed_ms);

        let tool_calls = resp.message.tool_calls.clone().unwrap_or_default();
        let is_final_step = tool_calls.is_empty() || is_last_turn || document_context.is_none();

        if let Some(thinking) = resp.message.thinking.as_deref()
            && !thinking.trim().is_empty()
        {
            emit_step(
                AgentStep::new(turn_num, AgentStepKind::Reasoning, "", thinking.trim())
                    .with_metrics(elapsed_ms, resp.prompt_eval_count, resp.eval_count),
                &usage,
            );
        }

        if is_final_step {
            let content = resp.message.content.clone().unwrap_or_default();
            let hit_length_limit = resp.done_reason.as_deref() == Some("length");
            if !content.trim().is_empty() {
                final_text = content.trim().to_string();
            }
            if hit_length_limit {
                let reason = if content.trim().is_empty() {
                    format!(
                        "Output truncated at max_tokens ({}) while thinking — no final answer was produced. Increase `ai.max_tokens` in Settings/config or lower Think effort.",
                        config.max_tokens
                    )
                } else {
                    format!(
                        "Output hit max_tokens ({}) and may be incomplete. Increase `ai.max_tokens` in Settings/config or lower Think effort.",
                        config.max_tokens
                    )
                };
                emit_step(
                    AgentStep::new(turn_num, AgentStepKind::Error, "Truncated", reason.clone()),
                    &usage,
                );
                if content.trim().is_empty() {
                    final_text = reason;
                    status = AiStatus::Failed;
                }
            } else if content.trim().is_empty()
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
                emit_step(
                    AgentStep::new(turn_num, AgentStepKind::Error, "Empty output", note.clone()),
                    &usage,
                );
                final_text = note;
                status = AiStatus::Failed;
            }
            break;
        }

        // Preserve any user-facing output emitted alongside tool calls on intermediate turns.
        if let Some(intermediate) = resp.message.content.as_deref()
            && !intermediate.trim().is_empty()
        {
            final_text = intermediate.trim().to_string();
        }

        let (file_snapshot, start_char, end_char, is_selection) =
            document_context.as_ref().unwrap();
        let mut assistant_msg = resp.message;
        // Ensure OpenAI-compatible tool calls always carry stable IDs matching their replies.
        let call_ids: Vec<Option<String>> = if config.api_format == AiApiFormat::OpenAi {
            if let Some(ref mut calls) = assistant_msg.tool_calls {
                calls
                    .iter_mut()
                    .enumerate()
                    .map(|(i, tc)| {
                        let id = tc.id.get_or_insert_with(|| format!("call_{}", i)).clone();
                        Some(id)
                    })
                    .collect()
            } else {
                Vec::new()
            }
        } else {
            vec![None; tool_calls.len()]
        };
        agent_ctx.push_assistant(assistant_msg);

        for (call, call_id) in tool_calls.into_iter().zip(call_ids.into_iter()) {
            let name = call.function.name.trim();
            let args_str = call.function.arguments.to_string();

            let tool_start = Instant::now();
            let paras = cached_paras.get_or_insert_with(|| {
                index_paragraphs(file_snapshot, *start_char, *end_char, *is_selection)
            });
            let (result_text, followup_prompt, previews) =
                execute_unified_tool(name, &call.function.arguments, paras, &mut agent_ctx);
            let tool_ms = tool_start.elapsed().as_millis() as u64;

            // Record tool call and output together as a single step.
            let combined_detail = if args_str.trim().is_empty() || args_str.trim() == "{}" {
                format!("Output:\n{}", result_text)
            } else {
                format!("Args: {}\n\nOutput:\n{}", args_str, result_text)
            };
            emit_step(
                AgentStep::new(turn_num, AgentStepKind::Tool, name, combined_detail)
                    .with_previews(previews)
                    .with_metrics(tool_ms, 0, 0),
                &usage,
            );
            agent_ctx.push_tool_result(name, call_id.as_deref(), result_text, followup_prompt);
        }
    }

    let _ = tx.send(AiEvent::Finished {
        job_id,
        status,
        response_text: final_text,
        usage,
    });
    egui_ctx.request_repaint();
}

/// Dispatches any registered unified tool.
///
/// Returns `(output_text, followup_prompt, ui_hover_previews)`.
/// - `list_paras`: returns compact `[P#] (Section, Lstart-Lend) [SELECTED]` lines plus
///   per-ID 120-char hover previews for the debug UI.
/// - `grep_para`: fetches full comment-stripped text for the requested `ids` (deduplicated).
/// - Prompt-only tools (e.g., `grammar`): skip execution and return `followup_prompt`.
fn execute_unified_tool(
    name: &str,
    args: &serde_json::Value,
    paragraphs: &[IndexedParagraph],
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
            if let Some(p) = paragraphs.iter().find(|p| p.number == id) {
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
    fn unified_tool_lists_indexes_fetches_ids_and_rejects_unknown() {
        let mut ctx = AgentContext::with_history("sys".into(), &[], "user".into(), 4096);
        let doc = "\\section{Intro}\nFirst para.\n\nSecond para.\n\nThird para.\n";
        let start = doc.find("Second").unwrap();
        let end = start + "Second para.".len();
        let paras = index_paragraphs(doc, start, end, true);

        let (bad, bad_guide, _) = execute_unified_tool("shell", &json!({}), &paras, &mut ctx);
        assert!(bad.contains("not permitted"));
        assert!(bad_guide.is_none());

        let (list_out, list_guide, previews) =
            execute_unified_tool("list_paras", &json!({}), &paras, &mut ctx);
        assert!(list_out.contains("[P1] (Intro"));
        assert!(list_out.contains("[P2] (Intro"));
        assert!(list_out.contains("[SELECTED]"));
        assert!(list_guide.is_some());
        assert_eq!(previews.len(), 3);
        assert_eq!(previews[0].0, "P1");
        assert!(previews[0].1.contains("First para."));

        let (fetched, ok_guide, _) = execute_unified_tool(
            "grep_para",
            &json!({ "ids": ["P1", "P2"] }),
            &paras,
            &mut ctx,
        );
        assert!(fetched.contains("[Paragraph P1]\nFirst para."));
        assert!(fetched.contains("[Paragraph P2]\nSecond para."));
        assert!(ok_guide.is_some());
        assert!(ctx.already_fetched_id(1));
        assert!(ctx.already_fetched_id(2));
        assert!(!ctx.already_fetched_id(3));

        let (dup, _, _) =
            execute_unified_tool("grep_para", &json!({ "ids": ["P1"] }), &paras, &mut ctx);
        assert!(dup.contains("already fetched"));

        let (gram_msg, gram_guide, _) =
            execute_unified_tool("grammar", &json!({}), &paras, &mut ctx);
        assert!(gram_msg.contains("no executor"));
        assert!(gram_guide.unwrap().contains("Improved Text:"));
    }
}
