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
            self.render_user_bubble(ui, entry, palette, msg_font_size, full_width);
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
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new("You")
                                        .strong()
                                        .color(palette.info),
                                );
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
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "📎 Selection ({})",
                                                sel.line_label()
                                            ))
                                            .strong()
                                            .color(palette.info),
                                        );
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
        let visible_turns = entry.visible_turns();
        let multi = visible_turns.len() > 1;
        let streaming_thinking = entry.joined_thinking();

        egui::Frame::none()
            .fill(palette.assistant_bg)
            .stroke(egui::Stroke::new(1.0, palette.assistant_border))
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                // 1. Header row: Assistant (model) + Status + Stateless + Timestamp.
                self.render_assistant_header(ui, entry, palette);
                ui.add_space(6.0);

                // 2. Grouped per-turn step outputs inside one Assistant card.
                let mut copy_text: Option<String> = None;
                let mut copy_is_improved = false;
                if visible_turns.is_empty() {
                    if entry.status == AiStatus::Running {
                        ui.label(
                            egui::RichText::new("Generating response...")
                                .size(msg_font_size)
                                .color(palette.muted)
                                .italics(),
                        );
                    }
                } else {
                    for (idx, turn_out) in visible_turns.iter().enumerate() {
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
                        if idx + 1 == visible_turns.len() {
                            copy_is_improved = entry.action_label.is_some()
                                && step_copy.as_deref() != Some(turn_out.content.as_str());
                            copy_text = step_copy;
                        }
                    }
                }

                // 3. Single-line summary bar & collapsible step trace.
                ui.add_space(8.0);
                self.render_summary_bar(ui, entry, palette);
                self.render_debug_details(ui, entry, &streaming_thinking, palette);

                // 4. Footer action row.
                self.render_card_footer(ui, entry, copy_text, copy_is_improved, actions);
            });
    }

    fn render_assistant_header(&self, ui: &mut egui::Ui, entry: &ChatEntry, palette: &UiPalette) {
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
                    pill_badge_tip(
                        ui,
                        "Streaming...",
                        palette.info,
                        false,
                        "Receiving live tokens from Ollama.",
                    );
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
                    "Not stored in PMM chat memory. Click '+ Add to Memory' below to include it in follow-up chats.",
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(entry.timestamp.format("%H:%M:%S").to_string())
                        .color(palette.muted),
                );
            });
        });
    }

    /// Renders the single-line summary bar: `Turns:X Steps:Y | Tokens In:A Out:B | ctx:<tag> | Z.Z s`.
    fn render_summary_bar(&self, ui: &mut egui::Ui, entry: &ChatEntry, palette: &UiPalette) {
        let ctx_tag = entry.usage.context_tag();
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
                            "Tokens In:{} Out:{}",
                            entry.usage.prompt_tokens, entry.usage.completion_tokens
                        ))
                        .monospace()
                        .color(palette.body),
                    );
                    sep(ui);
                    ui.label(
                        egui::RichText::new(format!("ctx:{}", ctx_tag))
                            .monospace()
                            .color(if ctx_tag == "none" {
                                palette.muted
                            } else {
                                palette.succ
                            }),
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

    /// Renders collapsible `Steps & Debug Details` with per-step context folded by default.
    fn render_debug_details(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        streaming_thinking: &str,
        palette: &UiPalette,
    ) {
        let has_debug = !entry.steps.is_empty() || !streaming_thinking.is_empty();
        if !has_debug && entry.status != AiStatus::Running {
            return;
        }

        ui.add_space(4.0);
        egui::CollapsingHeader::new(
            egui::RichText::new(format!("Steps & Debug Details ({})", entry.steps.len()))
                .color(palette.muted),
        )
        .id_source(("ai_chat_steps", entry.job_id))
        .default_open(entry.status == AiStatus::Failed)
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(format!(
                    "endpoint: {} · load {} · eval {}",
                    entry.usage.endpoint,
                    format_duration_ms(entry.usage.load_duration_ms),
                    format_duration_ms(entry.usage.eval_duration_ms),
                ))
                .monospace()
                .color(palette.muted),
            );
            if !streaming_thinking.is_empty() && entry.status == AiStatus::Running {
                ui.add_space(4.0);
                pill_badge_tip(
                    ui,
                    "Reasoning (live)",
                    palette.info,
                    false,
                    AgentStepKind::Reasoning.description(),
                );
                egui::Frame::none()
                    .fill(palette.subtle_bg)
                    .rounding(6.0)
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(streaming_thinking)
                                    .monospace()
                                    .color(palette.body),
                            )
                            .wrap(true),
                        );
                    });
            }
            for (s_idx, step) in entry.steps.iter().enumerate() {
                let badge_color = match step.kind {
                    AgentStepKind::Reasoning => palette.info,
                    AgentStepKind::ToolCall => palette.warn,
                    AgentStepKind::ToolResult => palette.succ,
                    AgentStepKind::Response => palette.succ,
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
                                    format!("T{}", step.turn)
                                } else {
                                    format!("T{} {}", step.turn, step.summary)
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
                                            "{} → {} tok",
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
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&step.detail)
                                                .monospace()
                                                .color(palette.body),
                                        )
                                        .wrap(true),
                                    );
                                });
                            }
                        });
                });
            }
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
        let show_add_mem = !entry.in_memory && entry.status == AiStatus::Done;
        let show_jump = entry.selection.is_some();
        let show_copy = copy_text.is_some();
        if !(show_rerun || show_add_mem || show_jump || show_copy) {
            return;
        }

        ui.add_space(6.0);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if show_rerun
                && ui
                    .button("↻ Rerun")
                    .on_hover_text(
                        "Drop this response from Chat & PMM and rerun using the current model and Think settings",
                    )
                    .clicked()
            {
                actions.rerun_id = Some(entry.job_id);
            }
            if show_add_mem
                && ui
                    .button("+ Add to Memory")
                    .on_hover_text("Insert this prompt and final response into PMM chat history")
                    .clicked()
            {
                actions.add_to_memory_id = Some(entry.job_id);
            }
            if show_jump
                && let Some(ref sel) = entry.selection
                && ui
                    .button("⮐ Jump to Selection")
                    .on_hover_text("Scroll and highlight the linked text in the editor")
                    .clicked()
            {
                actions.trigger_jump = Some((sel.file_path.clone(), sel.start_idx, sel.end_idx));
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
                    Some((label, _)) => format!("Improved Text (Diff vs {}):", label),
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
