//! Conversation turn cards, single-line telemetry bar, collapsible step traces,
//! and Markdown/diff rendering for `RightTab::Chat`.

use super::CardActions;
use crate::CCslipsApp;
use crate::ai::chat::ChatEntry;
use crate::ai::response::{
    ParsedResponse, collect_diff_candidates, parse_assistant_response, pick_best_diff_source,
};
use crate::ai::{AgentStepKind, AiStatus};
use crate::text_diff::build_diff_layout_job;
use crate::ui::markdown::{MarkdownStyle, render_markdown};
use crate::ui::theme::{UiPalette, format_duration_ms, pill_badge_tip};
use eframe::egui;
use std::time::{Duration, Instant};

/// Returns remaining whole seconds (rounded up) until `resume_at`, or `0` once elapsed.
fn retry_remaining_secs(resume_at: Instant) -> u64 {
    let rem = resume_at.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        0
    } else {
        rem.as_secs() + u64::from(rem.subsec_nanos() > 0)
    }
}

/// Schedules a light repaint so the live retry countdown ticks roughly once per second.
fn request_retry_tick(ctx: &egui::Context, resume_at: Instant) {
    let rem = resume_at.saturating_duration_since(Instant::now());
    if !rem.is_zero() {
        ctx.request_repaint_after(rem.min(Duration::from_secs(1)));
    }
}

impl CCslipsApp {
    /// Renders one complete turn pair: right-aligned `You` bubble + left-aligned `Assistant` card.
    pub(super) fn render_chat_entry(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        palette: &UiPalette,
        msg_font_size: f32,
        actions: &mut CardActions,
    ) {
        let full_width = ui.available_width().max(120.0);

        if !entry.user_message.trim().is_empty()
            || entry.selection.is_some()
            || entry.action_label.is_some()
        {
            self.render_user_bubble(ui, entry, palette, msg_font_size, full_width, actions);
            ui.add_space(6.0);
        }

        self.render_assistant_card(ui, entry, palette, msg_font_size, actions);
    }

    fn render_user_bubble(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        palette: &UiPalette,
        msg_font_size: f32,
        full_width: f32,
        actions: &mut CardActions,
    ) {
        let bubble_max_w = (full_width * 0.90).max(160.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(bubble_max_w, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    egui::Frame::none()
                        .fill(palette.user_bubble_bg)
                        .stroke(egui::Stroke::new(1.0, palette.user_bubble_border))
                        .rounding(10.0)
                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                        .show(ui, |ui| {
                            // Single timestamp for the turn lives on the `You` bubble.
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new("You").strong().color(palette.info));
                                if let Some(ref label) = entry.action_label {
                                    pill_badge_tip(
                                        ui,
                                        label,
                                        palette.warn,
                                        false,
                                        "Unified tool invoked for this request.",
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(
                                                entry.timestamp.format("%H:%M:%S").to_string(),
                                            )
                                            .color(palette.muted),
                                        );
                                    },
                                );
                            });

                            if !entry.user_message.trim().is_empty() {
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&entry.user_message)
                                            .size(msg_font_size)
                                            .color(palette.body),
                                    )
                                    .wrap(true),
                                );
                            }

                            if let Some(ref sel) = entry.selection {
                                ui.add_space(6.0);
                                let preview = if sel.text.chars().count() > 140 {
                                    let head: String = sel.text.chars().take(140).collect();
                                    format!("\"{}...\"", head)
                                } else {
                                    format!("\"{}\"", sel.text)
                                };
                                egui::Frame::none()
                                    .fill(palette.subtle_bg)
                                    .rounding(6.0)
                                    .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                                    .show(ui, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "📎 Selection ({})",
                                                    sel.line_label()
                                                ))
                                                .strong()
                                                .color(palette.info),
                                            );
                                            if ui
                                                .small_button("Jump")
                                                .on_hover_text(
                                                    "Scroll and highlight this selection in the editor",
                                                )
                                                .clicked()
                                            {
                                                actions.trigger_jump = Some((
                                                    sel.file_path.clone(),
                                                    sel.start_idx,
                                                    sel.end_idx,
                                                ));
                                            }
                                        });
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(preview)
                                                    .color(palette.muted)
                                                    .italics(),
                                            )
                                            .wrap(true),
                                        );
                                    });
                            }
                        });
                },
            );
        });
    }

    fn render_assistant_card(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        palette: &UiPalette,
        msg_font_size: f32,
        actions: &mut CardActions,
    ) {
        let visible_count = entry.visible_turns().count();
        let multi = visible_count > 1;
        let live_thinking = (entry.status == AiStatus::Running)
            .then(|| entry.active_turn_thinking())
            .flatten();

        egui::Frame::none()
            .fill(palette.assistant_bg)
            .stroke(egui::Stroke::new(1.0, palette.assistant_border))
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                // 1. Header row: Assistant (model) + Status + Stateless / + Add to Memory.
                self.render_assistant_header(ui, entry, palette, actions);
                ui.add_space(6.0);

                // 2. Inline live reasoning for the active turn only (moves into Debug Details when done).
                if let Some((turn_num, think_text)) = live_thinking {
                    pill_badge_tip(
                        ui,
                        &format!("T{} Reasoning (live)", turn_num),
                        palette.info,
                        false,
                        AgentStepKind::Reasoning.description(),
                    );
                    ui.add_space(2.0);
                    egui::Frame::none()
                        .fill(palette.subtle_bg)
                        .stroke(egui::Stroke::new(1.0, palette.assistant_border))
                        .rounding(6.0)
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(think_text)
                                        .monospace()
                                        .color(palette.muted),
                                )
                                .wrap(true),
                            );
                        });
                    ui.add_space(6.0);
                }

                // 3. Grouped per-turn step outputs inside one Assistant card.
                let mut copy_text: Option<String> = None;
                let mut copy_is_improved = false;
                if visible_count == 0 {
                    if entry.status == AiStatus::Running
                        && live_thinking.is_none()
                        && entry.active_retry.is_none()
                    {
                        ui.label(
                            egui::RichText::new("Generating response...")
                                .size(msg_font_size)
                                .color(palette.muted)
                                .italics(),
                        );
                    }
                } else {
                    for (idx, turn_out) in entry.visible_turns().enumerate() {
                        if idx > 0 {
                            ui.add_space(6.0);
                            ui.separator();
                            ui.add_space(4.0);
                        }
                        if multi {
                            pill_badge_tip(
                                ui,
                                &format!("Step {}", turn_out.turn),
                                palette.info,
                                true,
                                "Output emitted by the model during this turn.",
                            );
                            ui.add_space(4.0);
                        }
                        let step_copy = self.render_assistant_body(
                            ui,
                            entry,
                            &turn_out.content,
                            palette,
                            msg_font_size,
                        );
                        if idx + 1 == visible_count {
                            copy_is_improved = entry.action_label.is_some()
                                && step_copy.as_deref() != Some(turn_out.content.as_str());
                            copy_text = step_copy;
                        }
                    }
                }

                // Inline live retry countdown (visible even when Steps & Debug Details is collapsed).
                if entry.status == AiStatus::Running
                    && let Some(ref retry) = entry.active_retry
                {
                    if visible_count > 0 {
                        ui.add_space(6.0);
                    }
                    let rem_secs = retry_remaining_secs(retry.resume_at);
                    request_retry_tick(ui.ctx(), retry.resume_at);
                    let next_attempt = retry.attempt.saturating_add(1).min(retry.max_attempts);
                    let status_line = if rem_secs > 0 {
                        format!(
                            "Attempt {}/{} failed — waiting {}s before retry {}/{} ({})...",
                            retry.attempt,
                            retry.max_attempts,
                            rem_secs,
                            next_attempt,
                            retry.max_attempts,
                            retry.wait_source_label()
                        )
                    } else {
                        format!(
                            "Attempt {}/{} failed — sending retry {}/{}...",
                            retry.attempt, retry.max_attempts, next_attempt, retry.max_attempts
                        )
                    };
                    egui::Frame::none()
                        .fill(palette.subtle_bg)
                        .stroke(egui::Stroke::new(1.0, palette.warn))
                        .rounding(6.0)
                        .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(status_line)
                                        .color(palette.warn)
                                        .strong(),
                                )
                                .wrap(true),
                            );
                            if !retry.reason.trim().is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&retry.reason)
                                            .monospace()
                                            .color(palette.muted),
                                    )
                                    .wrap(true),
                                );
                            }
                        });
                }

                // 4. Single-line summary bar & collapsible step trace (omitted on DB-restored cards without run metrics).
                if !entry.usage.endpoint.is_empty() || entry.usage.turns_used > 0 {
                    ui.add_space(8.0);
                    self.render_summary_bar(ui, entry, palette);
                } else {
                    ui.add_space(4.0);
                }
                self.render_debug_details(ui, entry, palette);

                // 5. Footer action row (`Rerun` and `Copy` only).
                self.render_card_footer(ui, entry, copy_text, copy_is_improved, actions);
            });
    }

    fn render_assistant_header(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        palette: &UiPalette,
        actions: &mut CardActions,
    ) {
        ui.horizontal_wrapped(|ui| {
            let header = if entry.usage.model.trim().is_empty() {
                "Assistant".to_string()
            } else {
                format!("Assistant ({})", entry.usage.model)
            };
            ui.label(egui::RichText::new(header).strong().color(palette.succ));
            match entry.status {
                AiStatus::Running => {
                    ui.spinner();
                    if let Some(ref retry) = entry.active_retry {
                        let rem_secs = retry_remaining_secs(retry.resume_at);
                        request_retry_tick(ui.ctx(), retry.resume_at);
                        let badge = if rem_secs > 0 {
                            format!(
                                "Retrying ({}/{}) in {}s...",
                                retry.attempt, retry.max_attempts, rem_secs
                            )
                        } else {
                            format!("Retrying ({}/{})...", retry.attempt, retry.max_attempts)
                        };
                        pill_badge_tip(
                            ui,
                            &badge,
                            palette.warn,
                            false,
                            &format!(
                                "Waiting before next attempt ({}).\n{}",
                                retry.wait_source_label(),
                                retry.reason
                            ),
                        );
                    } else {
                        pill_badge_tip(
                            ui,
                            "Streaming...",
                            palette.info,
                            false,
                            "Receiving live tokens from endpoint.",
                        );
                    }
                }
                AiStatus::Done => {
                    pill_badge_tip(
                        ui,
                        "Done",
                        palette.succ,
                        false,
                        "Response completed successfully.",
                    );
                }
                AiStatus::Failed => {
                    pill_badge_tip(
                        ui,
                        "Failed",
                        palette.err,
                        false,
                        "The request encountered an error. Check Steps & Debug Details.",
                    );
                }
            }
            if !entry.in_memory {
                pill_badge_tip(
                    ui,
                    "Stateless",
                    palette.muted,
                    true,
                    "Not stored in PMM chat memory.",
                );
                if entry.status == AiStatus::Done
                    && ui
                        .small_button("+ Add to Memory")
                        .on_hover_text(
                            "Insert this prompt and final response into PMM chat history",
                        )
                        .clicked()
                {
                    actions.add_to_memory_id = Some(entry.job_id);
                }
            }
        });
    }

    /// Renders the single-line summary bar: `Turns:X Steps:Y | Token In:A Out:B | Z.Z s`.
    fn render_summary_bar(&self, ui: &mut egui::Ui, entry: &ChatEntry, palette: &UiPalette) {
        let duration_secs = format!("{:.1} s", entry.usage.total_duration_ms as f64 / 1000.0);

        egui::Frame::none()
            .fill(palette.subtle_bg)
            .stroke(egui::Stroke::new(1.0, palette.assistant_border))
            .rounding(6.0)
            .inner_margin(egui::Margin::symmetric(8.0, 4.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let sep = |ui: &mut egui::Ui| {
                        ui.label(egui::RichText::new(" | ").monospace().color(palette.muted));
                    };
                    ui.label(
                        egui::RichText::new(format!(
                            "Turns:{} Steps:{}",
                            entry.usage.turns_used,
                            entry.steps.len()
                        ))
                        .monospace()
                        .color(palette.body),
                    );
                    sep(ui);
                    ui.label(
                        egui::RichText::new(format!(
                            "Token In:{} Out:{}",
                            entry.usage.prompt_tokens, entry.usage.completion_tokens
                        ))
                        .monospace()
                        .color(palette.body),
                    );
                    sep(ui);
                    ui.label(
                        egui::RichText::new(duration_secs)
                            .monospace()
                            .color(palette.body),
                    );
                });
            });
    }

    /// Renders collapsible `Steps & Debug Details` with structured run metadata (endpoint,
    /// format, think mode, sampling limits, timings, tokens, stop reason) followed by per-turn
    /// `T<n> Step <k>` trace cards with context folded by default.
    fn render_debug_details(&self, ui: &mut egui::Ui, entry: &ChatEntry, palette: &UiPalette) {
        let has_metadata = !entry.usage.endpoint.is_empty() || entry.usage.turns_used > 0;
        if entry.steps.is_empty() && !has_metadata {
            return;
        }

        ui.add_space(4.0);
        egui::CollapsingHeader::new(
            egui::RichText::new("Steps & Debug Details").color(palette.muted),
        )
        .id_source(("ai_chat_steps", entry.job_id))
        .default_open(entry.status == AiStatus::Failed)
        .show(ui, |ui| {
            self.render_run_metadata_card(ui, entry, palette);

            if entry.steps.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("No reasoning or tool steps recorded for this run.")
                        .italics()
                        .color(palette.muted),
                );
                return;
            }

            // Track 1-indexed step number within each turn (`T1 Step 1`, `T1 Step 2`, `T2 Step 1`).
            let mut last_turn = 0usize;
            let mut step_in_turn = 0usize;

            for (s_idx, step) in entry.steps.iter().enumerate() {
                if step.turn != last_turn {
                    last_turn = step.turn;
                    step_in_turn = 1;
                } else {
                    step_in_turn += 1;
                }

                let badge_color = match step.kind {
                    AgentStepKind::Reasoning => palette.info,
                    AgentStepKind::Tool => palette.warn,
                    AgentStepKind::Error => palette.err,
                };
                ui.push_id(s_idx, |ui| {
                    ui.add_space(4.0);
                    egui::Frame::none()
                        .fill(palette.subtle_bg)
                        .stroke(egui::Stroke::new(1.0, palette.assistant_border))
                        .rounding(6.0)
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                pill_badge_tip(
                                    ui,
                                    step.kind.label(),
                                    badge_color,
                                    false,
                                    step.kind.description(),
                                );
                                let header_text = if step.summary.is_empty() {
                                    format!("T{} Step {}", step.turn, step_in_turn)
                                } else {
                                    format!("T{} Step {} {}", step.turn, step_in_turn, step.summary)
                                };
                                ui.label(
                                    egui::RichText::new(header_text)
                                        .strong()
                                        .color(palette.body),
                                );
                                if step.duration_ms > 0 {
                                    ui.label(
                                        egui::RichText::new(format_duration_ms(step.duration_ms))
                                            .monospace()
                                            .color(palette.muted),
                                    );
                                }
                                if step.prompt_tokens > 0 || step.completion_tokens > 0 {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "In: {}, Out: {} Token",
                                            step.prompt_tokens, step.completion_tokens
                                        ))
                                        .monospace()
                                        .color(palette.muted),
                                    );
                                }
                            });
                            if !step.detail.is_empty() {
                                ui.add_space(2.0);
                                egui::CollapsingHeader::new(
                                    egui::RichText::new("Context / Details").color(palette.muted),
                                )
                                .id_source(("ai_step_detail", entry.job_id, s_idx))
                                .default_open(step.kind == AgentStepKind::Error)
                                .show(ui, |ui| {
                                    if !step.previews.is_empty() {
                                        // Render each `[P#]` index entry with a hover tooltip showing its first 120 chars.
                                        for line in step.detail.lines() {
                                            let trimmed = line.trim();
                                            let matched_preview =
                                                step.previews.iter().find_map(|(id, preview)| {
                                                    let tag = format!("[{}]", id);
                                                    trimmed
                                                        .starts_with(&tag)
                                                        .then_some(preview.as_str())
                                                });
                                            let resp = ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(line)
                                                        .monospace()
                                                        .color(palette.body),
                                                )
                                                .wrap(true),
                                            );
                                            if let Some(preview) = matched_preview {
                                                resp.on_hover_text(preview);
                                            }
                                        }
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&step.detail)
                                                    .monospace()
                                                    .color(palette.body),
                                            )
                                            .wrap(true),
                                        );
                                    }
                                });
                            }
                        });
                });
            }
        });
    }

    /// Renders a structured two-column metadata card inside `Steps & Debug Details`.
    fn render_run_metadata_card(&self, ui: &mut egui::Ui, entry: &ChatEntry, palette: &UiPalette) {
        let u = &entry.usage;
        let is_ollama = u.api_format == crate::config::AiApiFormat::Ollama;

        egui::Frame::none()
            .fill(palette.subtle_bg)
            .stroke(egui::Stroke::new(1.0, palette.assistant_border))
            .rounding(6.0)
            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
            .show(ui, |ui| {
                let card_w = ui.available_width();
                ui.set_width(card_w);
                egui::Grid::new(("ai_run_meta_grid", entry.job_id))
                    .num_columns(2)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        let key = |ui: &mut egui::Ui, label: &str| {
                            ui.label(egui::RichText::new(label).strong().color(palette.muted));
                        };

                        // Endpoint + format badge kept on a single truncated line so long URLs
                        // never bloat the card or widen the panel; hover to view, click to copy.
                        key(ui, "Endpoint");
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            ui.set_max_width((card_w - 72.0).max(90.0));
                            pill_badge_tip(
                                ui,
                                u.api_format.label(),
                                if is_ollama {
                                    palette.info
                                } else {
                                    palette.succ
                                },
                                false,
                                crate::config::AiApiFormat::COMPARISON_TOOLTIP,
                            );
                            if u.endpoint.is_empty() {
                                ui.label(egui::RichText::new("—").monospace().color(palette.muted));
                            } else {
                                let url_resp = ui
                                    .add(
                                        egui::Label::new(
                                            egui::RichText::new(&u.endpoint)
                                                .monospace()
                                                .color(palette.body),
                                        )
                                        .truncate(true)
                                        .sense(egui::Sense::click()),
                                    )
                                    .on_hover_text(format!("{}\n(Click to copy URL)", u.endpoint));
                                if url_resp.clicked() {
                                    ui.ctx().copy_text(u.endpoint.clone());
                                }
                            }
                        });
                        ui.end_row();

                        // Think mode + stop reason + memory mode.
                        key(ui, "Mode");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let think_color = if u.think_mode.is_enabled() {
                                palette.info
                            } else {
                                palette.muted
                            };
                            pill_badge_tip(
                                ui,
                                &format!("Think: {}", u.think_mode.label()),
                                think_color,
                                true,
                                "Reasoning mode sent for this run (Ollama `think` or OpenAI `reasoning_effort`).",
                            );
                            pill_badge_tip(
                                ui,
                                if entry.in_memory { "PMM" } else { "Stateless" },
                                if entry.in_memory {
                                    palette.info
                                } else {
                                    palette.muted
                                },
                                true,
                                if entry.in_memory {
                                    "Included session conversation memory (PMM)."
                                } else {
                                    "Ran without session PMM chat history."
                                },
                            );
                            if let Some(ref reason) = u.stop_reason {
                                let stop_color = if reason == "length" {
                                    palette.warn
                                } else if reason == "error" {
                                    palette.err
                                } else {
                                    palette.succ
                                };
                                pill_badge_tip(
                                    ui,
                                    &format!("Stop: {}", reason),
                                    stop_color,
                                    true,
                                    "Termination reason reported by the endpoint (e.g. stop, length, tool_calls).",
                                );
                            }
                        });
                        ui.end_row();

                        // Sampling & limits.
                        key(ui, "Config");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let temp_text = match u.temperature {
                                Some(t) => format!("temp {:.2}", t),
                                None => "temp default".to_string(),
                            };
                            ui.label(
                                egui::RichText::new(temp_text)
                                    .monospace()
                                    .color(palette.body),
                            );
                            if u.max_tokens > 0 {
                                ui.label(
                                    egui::RichText::new(format!("· max_out {}", u.max_tokens))
                                        .monospace()
                                        .color(palette.body),
                                );
                            }
                            if is_ollama && u.num_ctx > 0 {
                                ui.label(
                                    egui::RichText::new(format!("· ctx {}", u.num_ctx))
                                        .monospace()
                                        .color(palette.body),
                                );
                            }
                            if u.max_turns > 0 {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "· turns {}/{}",
                                        u.turns_used, u.max_turns
                                    ))
                                    .monospace()
                                    .color(palette.muted),
                                );
                            }
                        });
                        ui.end_row();

                        // Timings (with tok/s throughput when eval timing is reported).
                        key(ui, "Timing");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(
                                egui::RichText::new(format!(
                                    "total {}",
                                    format_duration_ms(u.total_duration_ms)
                                ))
                                .monospace()
                                .color(palette.body),
                            );
                            let load_text = if u.load_duration_ms > 0 {
                                format!("· load {}", format_duration_ms(u.load_duration_ms))
                            } else {
                                "· load —".to_string()
                            };
                            let load_resp = ui.label(
                                egui::RichText::new(load_text)
                                    .monospace()
                                    .color(if u.load_duration_ms > 0 {
                                        palette.body
                                    } else {
                                        palette.muted
                                    }),
                            );
                            if u.load_duration_ms == 0 {
                                load_resp.on_hover_text(
                                    "Model load time is reported by Ollama /api/chat and omitted by most OpenAI-compatible endpoints.",
                                );
                            }
                            let eval_text = if u.eval_duration_ms > 0 {
                                format!("· eval {}", format_duration_ms(u.eval_duration_ms))
                            } else {
                                "· eval —".to_string()
                            };
                            let eval_resp = ui.label(
                                egui::RichText::new(eval_text)
                                    .monospace()
                                    .color(if u.eval_duration_ms > 0 {
                                        palette.body
                                    } else {
                                        palette.muted
                                    }),
                            );
                            if u.eval_duration_ms == 0 {
                                eval_resp.on_hover_text(
                                    "Token eval time is reported by Ollama /api/chat; total time reflects wall-clock duration.",
                                );
                            }
                            if let Some(tps) = u.eval_tokens_per_sec() {
                                ui.label(
                                    egui::RichText::new(format!("({:.1} tok/s)", tps))
                                        .monospace()
                                        .color(palette.succ),
                                );
                            }
                        });
                        ui.end_row();

                        // Token accounting.
                        key(ui, "Tokens");
                        let total_tok = u.prompt_tokens.saturating_add(u.completion_tokens);
                        ui.label(
                            egui::RichText::new(format!(
                                "in {}  ·  out {}  ·  total {}",
                                u.prompt_tokens, u.completion_tokens, total_tok
                            ))
                            .monospace()
                            .color(palette.body),
                        );
                        ui.end_row();
                    });
            });
    }

    fn render_card_footer(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        copy_text: Option<String>,
        copy_is_improved: bool,
        actions: &mut CardActions,
    ) {
        let show_rerun = entry.status != AiStatus::Running;
        let show_copy = copy_text.is_some();
        if !(show_rerun || show_copy) {
            return;
        }

        ui.add_space(6.0);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if show_rerun
                && ui
                    .button("Rerun")
                    .on_hover_text(
                        "Drop this response from Chat & PMM and rerun using the current model and Think settings",
                    )
                    .clicked()
            {
                actions.rerun_id = Some(entry.job_id);
            }
            if let Some(text) = copy_text {
                let label = if copy_is_improved {
                    "📋 Copy Improved"
                } else {
                    "📋 Copy"
                };
                if ui
                    .button(label)
                    .on_hover_text("Copy the final response text to the clipboard")
                    .clicked()
                {
                    ui.output_mut(|o| o.copied_text = text);
                }
            }
        });
    }

    /// Renders assistant response Markdown or structured `Errors Found` + LCS word diff.
    /// Returns the text payload for the footer Copy button.
    fn render_assistant_body(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        summary: &str,
        palette: &UiPalette,
        msg_font_size: f32,
    ) -> Option<String> {
        let md_style = palette.markdown_style(msg_font_size);

        match parse_assistant_response(summary) {
            ParsedResponse::Plain(text) => {
                render_markdown(ui, text, &md_style);
                Some(text.to_string())
            }
            ParsedResponse::Structured {
                intro,
                errors,
                improved,
            } => {
                if !intro.is_empty() {
                    render_markdown(ui, intro, &md_style);
                    ui.add_space(8.0);
                }
                if !errors.is_empty() {
                    ui.label(
                        egui::RichText::new("Errors Found:")
                            .size(msg_font_size)
                            .strong()
                            .color(palette.err),
                    );
                    let err_style = MarkdownStyle {
                        accent: palette.err,
                        ..md_style
                    };
                    render_markdown(ui, errors, &err_style);
                    ui.add_space(8.0);
                }

                let candidates = collect_diff_candidates(entry);
                let matched_source = pick_best_diff_source(&candidates, improved);
                let heading = match matched_source {
                    Some((ref label, _)) => format!("Improved Text (Diff vs {}):", label),
                    None => "Improved Text:".to_string(),
                };
                ui.label(
                    egui::RichText::new(heading)
                        .size(msg_font_size)
                        .strong()
                        .color(palette.succ),
                );
                egui::Frame::none()
                    .fill(palette.subtle_bg)
                    .stroke(egui::Stroke::new(1.0, palette.assistant_border))
                    .rounding(6.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        if let Some((_, source_text)) = matched_source {
                            let font_id = egui::FontId::proportional(msg_font_size);
                            let job = build_diff_layout_job(
                                source_text,
                                improved,
                                font_id,
                                palette.body,
                                palette.err,
                                palette.succ,
                            );
                            ui.add(egui::Label::new(job).wrap(true));
                        } else {
                            render_markdown(ui, improved, &md_style);
                        }
                    });
                Some(improved.to_string())
            }
        }
    }
}
