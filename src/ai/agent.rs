//! Shared streaming turn and step controller for Chat and builtin AI actions.
//!
//! Only the read-only `grep_para` tool is allowed (when a file snapshot and selection
//! span are attached). On the final turn (`max_turns - 1`), tools are disabled so the
//! model must emit its final answer.

use crate::ai::pmm::context::AgentContext;
use crate::ai::pmm::prompts::{build_chat_system_prompt, final_turn_nudge};
use crate::ai::providers::ollama::{OllamaClient, OllamaMessage};
use crate::ai::tools::grep_para::{ParaDirection, grep_para, grep_para_tool_schema};
use crate::ai::{AgentStep, AgentStepKind, AiEvent, AiStatus, TokenUsage};
use crate::config::AiConfig;
use eframe::egui;
use std::sync::mpsc::Sender;
use std::time::Instant;

/// Parameters for one background streaming AI run (Chat or builtin action).
pub struct AgentRequest {
    pub job_id: u64,
    pub config: AiConfig,
    /// PMM history for stateful Chat requests; empty for stateless builtin actions.
    pub history: Vec<OllamaMessage>,
    /// Fully assembled prompt for the current user turn.
    pub user_prompt: String,
    /// Optional editor file snapshot and char range enabling the `grep_para` tool.
    pub selection_context: Option<(String, usize, usize)>,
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
        selection_context,
        tx,
        egui_ctx,
    } = req;

    let max_turns = if selection_context.is_some() {
        config.max_turns.max(1)
    } else {
        1
    };
    let mut usage = TokenUsage {
        model: config.model.clone(),
        endpoint: config.url.trim().to_string(),
        ..TokenUsage::default()
    };

    let emit_step = |step: AgentStep, usage_snap: &TokenUsage| {
        let _ = tx.send(AiEvent::Step {
            job_id,
            step,
            usage: usage_snap.clone(),
        });
        egui_ctx.request_repaint();
    };

    let client = match OllamaClient::from_config(&config) {
        Ok(c) => c,
        Err(err) => {
            let msg = format!("Error: {}", err);
            emit_step(
                AgentStep {
                    turn: 1,
                    kind: AgentStepKind::Error,
                    summary: "Client initialization failed".into(),
                    detail: msg.clone(),
                    duration_ms: 0,
                    prompt_tokens: 0,
                    completion_tokens: 0,
                },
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
        build_chat_system_prompt(&config.system_prompt),
        &history,
        user_prompt,
        max_chars,
    );

    let tool_list = selection_context
        .as_ref()
        .map(|_| vec![grep_para_tool_schema()]);
    let mut turn_outputs: Vec<String> = Vec::new();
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
            tool_list.clone()
        };

        // Insert a paragraph break between consecutive streamed turns.
        if !turn_outputs.is_empty() {
            let _ = tx.send(AiEvent::Delta {
                job_id,
                thinking_delta: String::new(),
                content_delta: "\n\n".to_string(),
            });
            egui_ctx.request_repaint();
        }

        let turn_start = Instant::now();
        let tx_delta = tx.clone();
        let ctx_delta = egui_ctx.clone();
        let resp = match client.chat_stream(
            agent_ctx.messages.clone(),
            tools,
            |thinking_delta, content_delta| {
                let _ = tx_delta.send(AiEvent::Delta {
                    job_id,
                    thinking_delta: thinking_delta.to_string(),
                    content_delta: content_delta.to_string(),
                });
                ctx_delta.request_repaint();
            },
        ) {
            Ok(r) => r,
            Err(err) => {
                let elapsed_ms = turn_start.elapsed().as_millis() as u64;
                let msg = format!("Error: {}", err);
                emit_step(
                    AgentStep {
                        turn: turn_num,
                        kind: AgentStepKind::Error,
                        summary: format!("Turn {} failed", turn_num),
                        detail: msg.clone(),
                        duration_ms: elapsed_ms,
                        prompt_tokens: 0,
                        completion_tokens: 0,
                    },
                    &usage,
                );
                final_text = msg;
                status = AiStatus::Failed;
                break;
            }
        };
        let elapsed_ms = turn_start.elapsed().as_millis() as u64;

        usage.turns_used = turn_num;
        usage.prompt_tokens = usage.prompt_tokens.saturating_add(resp.prompt_eval_count);
        usage.completion_tokens = usage.completion_tokens.saturating_add(resp.eval_count);
        usage.total_duration_ms =
            usage
                .total_duration_ms
                .saturating_add(if resp.total_duration > 0 {
                    resp.total_duration / 1_000_000
                } else {
                    elapsed_ms
                });
        usage.load_duration_ms = usage
            .load_duration_ms
            .saturating_add(resp.load_duration / 1_000_000);
        usage.eval_duration_ms = usage
            .eval_duration_ms
            .saturating_add(resp.eval_duration / 1_000_000);

        if let Some(thinking) = resp.message.thinking.as_deref()
            && !thinking.trim().is_empty()
        {
            emit_step(
                AgentStep {
                    turn: turn_num,
                    kind: AgentStepKind::Reasoning,
                    summary: format!("Reasoning (turn {})", turn_num),
                    detail: thinking.trim().to_string(),
                    duration_ms: elapsed_ms,
                    prompt_tokens: resp.prompt_eval_count,
                    completion_tokens: resp.eval_count,
                },
                &usage,
            );
        }

        let tool_calls = resp.message.tool_calls.clone().unwrap_or_default();
        if tool_calls.is_empty() || is_last_turn || selection_context.is_none() {
            let content = resp.message.content.clone().unwrap_or_default();
            if !content.trim().is_empty() {
                turn_outputs.push(content.trim().to_string());
            }
            emit_step(
                AgentStep {
                    turn: turn_num,
                    kind: AgentStepKind::Response,
                    summary: format!("Final response (turn {})", turn_num),
                    detail: format!(
                        "in={} out={} tokens ({} ms)",
                        resp.prompt_eval_count, resp.eval_count, elapsed_ms
                    ),
                    duration_ms: elapsed_ms,
                    prompt_tokens: resp.prompt_eval_count,
                    completion_tokens: resp.eval_count,
                },
                &usage,
            );
            final_text = turn_outputs.join("\n\n");
            break;
        }

        // Preserve any user-facing output emitted alongside tool calls on intermediate turns.
        if let Some(intermediate) = resp.message.content.as_deref()
            && !intermediate.trim().is_empty()
        {
            let trimmed = intermediate.trim().to_string();
            turn_outputs.push(trimmed.clone());
            emit_step(
                AgentStep {
                    turn: turn_num,
                    kind: AgentStepKind::Response,
                    summary: format!("Output (turn {})", turn_num),
                    detail: trimmed,
                    duration_ms: elapsed_ms,
                    prompt_tokens: resp.prompt_eval_count,
                    completion_tokens: resp.eval_count,
                },
                &usage,
            );
        }

        let (file_snapshot, start_char, end_char) = selection_context.as_ref().unwrap();
        agent_ctx.push_assistant(resp.message);

        for call in tool_calls {
            let name = call.function.name.trim();
            let args_str = call.function.arguments.to_string();
            emit_step(
                AgentStep {
                    turn: turn_num,
                    kind: AgentStepKind::ToolCall,
                    summary: format!("Tool call: {}", name),
                    detail: args_str,
                    duration_ms: 0,
                    prompt_tokens: 0,
                    completion_tokens: 0,
                },
                &usage,
            );

            let tool_start = Instant::now();
            let result_text = execute_restricted_tool(
                name,
                &call.function.arguments,
                file_snapshot,
                *start_char,
                *end_char,
                &mut agent_ctx,
            );
            let tool_ms = tool_start.elapsed().as_millis() as u64;
            usage.fetched_prev = agent_ctx.fetched_prev;
            usage.fetched_next = agent_ctx.fetched_next;

            emit_step(
                AgentStep {
                    turn: turn_num,
                    kind: AgentStepKind::ToolResult,
                    summary: format!("Tool result: {}", name),
                    detail: result_text.clone(),
                    duration_ms: tool_ms,
                    prompt_tokens: 0,
                    completion_tokens: 0,
                },
                &usage,
            );
            agent_ctx.push_tool_result(result_text);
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

/// Dispatches only the allowed read-only `grep_para` tool; rejects all others.
fn execute_restricted_tool(
    name: &str,
    args: &serde_json::Value,
    snapshot: &str,
    start_char: usize,
    end_char: usize,
    agent_ctx: &mut AgentContext,
) -> String {
    if name != "grep_para" {
        return format!(
            "Tool '{}' is not permitted. Only 'grep_para' is available.",
            name
        );
    }

    let raw_dir = args
        .get("direction")
        .and_then(|v| v.as_str())
        .unwrap_or("both");
    let Some(dir) = ParaDirection::parse(raw_dir) else {
        return format!(
            "Invalid direction '{}'. Use 'prev', 'next', or 'both'.",
            raw_dir
        );
    };

    if agent_ctx.already_fetched(dir) {
        return format!("Adjacent '{}' paragraph was already fetched.", dir.label());
    }

    let res = grep_para(snapshot, start_char, end_char, dir);
    agent_ctx.mark_fetched(dir);

    let mut sections = Vec::new();
    if matches!(dir, ParaDirection::Prev | ParaDirection::Both) {
        match res.prev {
            Some(p) => sections.push(format!("[Previous Paragraph]\n{}", p)),
            None => sections.push("[Previous Paragraph]\n(none in current section)".to_string()),
        }
    }
    if matches!(dir, ParaDirection::Next | ParaDirection::Both) {
        match res.next {
            Some(n) => sections.push(format!("[Next Paragraph]\n{}", n)),
            None => sections.push("[Next Paragraph]\n(none in current section)".to_string()),
        }
    }
    sections.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn restricted_tool_allows_grep_para_once_and_rejects_unknown() {
        let mut ctx = AgentContext::with_history("sys".into(), &[], "user".into(), 4096);
        let doc = "Prev para.\n\nSelected para.\n\nNext para.\n";
        let start = doc.find("Selected").unwrap();
        let end = start + "Selected para.".len();

        let bad = execute_restricted_tool("shell", &json!({}), doc, start, end, &mut ctx);
        assert!(bad.contains("not permitted"));

        let ok = execute_restricted_tool(
            "grep_para",
            &json!({ "direction": "prev" }),
            doc,
            start,
            end,
            &mut ctx,
        );
        assert!(ok.contains("Prev para."));
        assert!(ctx.fetched_prev);
        assert!(!ctx.fetched_next);

        let dup = execute_restricted_tool(
            "grep_para",
            &json!({ "direction": "prev" }),
            doc,
            start,
            end,
            &mut ctx,
        );
        assert!(dup.contains("already fetched"));
    }
}
