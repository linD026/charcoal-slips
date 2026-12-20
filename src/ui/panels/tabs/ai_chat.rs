//! Right-panel `💬 Chat` tab with Ollama runtime controls, PMM history, streaming responses,
//! builtin action chips, auto-attached selection pill, and LCS word diff rendering.

use crate::CCslipsApp;
use crate::ai::actions::builtin_actions;
use crate::ai::chat::{refresh_models, run_builtin_action, send_chat_message};
use crate::ai::providers::ollama::ThinkMode;
use crate::ai::{AgentStepKind, AiStatus, SelectionContext};
use crate::config::parse_hex;
use crate::text_diff::build_diff_layout_job;
use eframe::egui;

impl CCslipsApp {
    /// Builds a [`SelectionContext`] for the given char range using existing editor helpers.
    pub(crate) fn selection_context_for_span(
        &self,
        path: &std::path::Path,
        start: usize,
        end: usize,
    ) -> Option<SelectionContext> {
        if start >= end {
            return None;
        }
        let text = self.editor.slice_chars_string(start, end);
        if text.trim().is_empty() {
            return None;
        }
        let start_line = self.editor.char_to_line(start);
        let end_line = self.editor.char_to_line(end.saturating_sub(1).max(start));
        Some(SelectionContext {
            file_path: path.to_path_buf(),
            start_idx: start,
            end_idx: end,
            start_line,
            end_line,
            text,
        })
    }

    /// Captures the active editor selection as a [`SelectionContext`] when non-empty.
    fn current_editor_selection_context(&self) -> Option<SelectionContext> {
        let path = self.current_file.as_ref()?;
        let (start, end) = self.editor.selection_bounds();
        self.selection_context_for_span(path, start, end)
    }

    /// Renders the `💬 Chat` tab inside the collapsible right panel.
    pub fn render_ai_chat_tab(&mut self, ui: &mut egui::Ui) {
        let term_theme = &self.config.ui.active_theme().terminal;
        let (c_err, c_succ, c_info, c_warn) = (
            parse_hex(&term_theme.error),
            parse_hex(&term_theme.success),
            parse_hex(&term_theme.info),
            parse_hex(&term_theme.warning),
        );
        let (body_color, muted_color) = if self.config.ui.dark_mode {
            (
                egui::Color32::from_rgb(240, 243, 248),
                egui::Color32::from_rgb(200, 205, 213),
            )
        } else {
            (
                egui::Color32::from_rgb(24, 28, 34),
                egui::Color32::from_rgb(72, 79, 88),
            )
        };
        let msg_font_size = (self.config.editor.font_size + 1.5).max(15.5);

        // --- 1. Top Runtime Controls (Provider / Model / Thinking / PMM) ---
        self.render_chat_controls(ui, c_err, c_info, muted_color);
        ui.separator();

        // --- 2. Bottom Composer (Selection Pill / Action Chips / Input) ---
        // Reserve composer at bottom so timeline scrolls independently above it.
        let active_sel = self.current_editor_selection_context();
        if let Some(ref sel) = active_sel
            && let Some((ds, de)) = self.chat.dismissed_selection
            && (sel.start_idx != ds || sel.end_idx != de)
        {
            self.chat.dismissed_selection = None;
        }
        let attached_sel = active_sel.filter(|sel| {
            self.chat.dismissed_selection != Some((sel.start_idx, sel.end_idx))
        });

        let mut trigger_jump = None;
        let mut add_to_memory_id = None;

        egui::TopBottomPanel::bottom("ai_chat_composer")
            .resizable(false)
            .show_inside(ui, |ui| {
                self.render_chat_composer(ui, attached_sel.as_ref(), c_info, muted_color);
            });

        // --- 3. Scrollable Timeline ---
        egui::ScrollArea::vertical()
            .id_source("ai_chat_timeline")
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.chat.entries.is_empty() {
                    ui.add_space(16.0);
                    ui.label(
                        egui::RichText::new(
                            "Ask a question in Chat (uses PMM history), or select text and run a \
                             builtin action such as Grammar (stateless by default).",
                        )
                        .color(muted_color),
                    );
                    return;
                }

                for entry in &self.chat.entries {
                    ui.push_id(entry.job_id, |ui| {
                        ui.group(|ui| {
                            self.render_chat_entry(
                                ui,
                                entry,
                                c_err,
                                c_succ,
                                c_info,
                                c_warn,
                                body_color,
                                muted_color,
                                msg_font_size,
                                &mut trigger_jump,
                                &mut add_to_memory_id,
                            );
                        });
                        ui.add_space(4.0);
                    });
                }
            });

        if let Some(job_id) = add_to_memory_id
            && self.chat.add_entry_to_memory(job_id)
        {
            self.append_log("[AI] 🧠 Added entry context to PMM memory");
        }
        if let Some((path, start, end)) = trigger_jump {
            self.open_file(path, true);
            self.jump_request = Some((start, end));
        }
    }

    fn render_chat_controls(
        &mut self,
        ui: &mut egui::Ui,
        c_err: egui::Color32,
        c_info: egui::Color32,
        muted_color: egui::Color32,
    ) {
        let mut config_changed = false;

        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Ollama").strong().color(c_info));

            // Model selector populated via GET /api/tags.
            let current_model = self.config.ai.model.clone();
            egui::ComboBox::from_id_source("ai_chat_model_select")
                .selected_text(if current_model.is_empty() {
                    "Select model..."
                } else {
                    &current_model
                })
                .width(150.0)
                .show_ui(ui, |ui| {
                    if self.chat.available_models.is_empty() {
                        ui.label(
                            egui::RichText::new("Click Refresh to load models").color(muted_color),
                        );
                    } else {
                        for model in &self.chat.available_models {
                            if ui
                                .selectable_value(
                                    &mut self.config.ai.model,
                                    model.clone(),
                                    model,
                                )
                                .changed()
                            {
                                config_changed = true;
                            }
                        }
                    }
                });

            if ui
                .add_enabled(!self.chat.models_loading, egui::Button::new("🔄"))
                .on_hover_text("Refresh available models from Ollama (/api/tags)")
                .clicked()
            {
                refresh_models(
                    &mut self.chat,
                    self.config.ai.clone(),
                    self.tx_ai.clone(),
                    ui.ctx().clone(),
                );
            }
            if self.chat.models_loading {
                ui.spinner();
            }
        });

        ui.horizontal_wrapped(|ui| {
            let mut mode =
                ThinkMode::from_config(self.config.ai.think, &self.config.ai.think_effort);
            ui.label(egui::RichText::new("Think:").color(muted_color));
            egui::ComboBox::from_id_source("ai_chat_think_mode")
                .selected_text(mode.label())
                .width(80.0)
                .show_ui(ui, |ui| {
                    for opt in ThinkMode::ALL {
                        if ui.selectable_value(&mut mode, opt, opt.label()).changed() {
                            self.config.ai.think = opt.is_enabled();
                            self.config.ai.think_effort = opt.as_config_str().to_string();
                            config_changed = true;
                        }
                    }
                });

            ui.separator();
            ui.label(
                egui::RichText::new(format!("PMM: {} msg", self.chat.memory.len()))
                    .monospace()
                    .color(muted_color),
            );
            if ui
                .button("Clear PMM")
                .on_hover_text("Reset conversation memory without clearing visible cards")
                .clicked()
            {
                self.chat.clear_memory();
                self.append_log("[AI] 🧹 Cleared PMM conversation memory");
            }
            if ui
                .button("Clear")
                .on_hover_text("Clear chat timeline and PMM memory")
                .clicked()
            {
                self.chat.clear_all();
                self.append_log("[AI] 🧹 Cleared chat timeline and PMM memory");
            }
        });

        if let Some(ref err) = self.chat.models_error {
            ui.label(egui::RichText::new(format!("Model list: {}", err)).color(c_err));
        }

        if config_changed {
            self.save_config();
        }
    }

    fn render_chat_composer(
        &mut self,
        ui: &mut egui::Ui,
        attached_sel: Option<&SelectionContext>,
        c_info: egui::Color32,
        muted_color: egui::Color32,
    ) {
        ui.add_space(4.0);

        // Auto-attached dismissible selection pill + builtin action chips.
        ui.horizontal_wrapped(|ui| {
            if let Some(sel) = attached_sel {
                let char_count = sel.text.chars().count();
                let line_label = if sel.start_line == sel.end_line {
                    format!("L{}", sel.start_line + 1)
                } else {
                    format!("L{}-L{}", sel.start_line + 1, sel.end_line + 1)
                };
                egui::Frame::none()
                    .fill(ui.visuals().faint_bg_color)
                    .rounding(4.0)
                    .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("📎 {} ({} chars)", line_label, char_count))
                                    .color(c_info),
                            );
                            if ui
                                .small_button("✖")
                                .on_hover_text("Detach selection from next Chat message")
                                .clicked()
                            {
                                self.chat.dismissed_selection =
                                    Some((sel.start_idx, sel.end_idx));
                            }
                        });
                    });
            }

            for action in builtin_actions() {
                let can_run = !action.requires_selection || attached_sel.is_some();
                let resp = ui
                    .add_enabled(can_run, egui::Button::new(action.label))
                    .on_hover_text(action.tooltip);
                if resp.clicked() {
                    let user_note = std::mem::take(&mut self.chat.input);
                    let sel_pair = attached_sel
                        .cloned()
                        .map(|s| (s, self.editor.flat_text().to_string()));
                    run_builtin_action(
                        &mut self.chat,
                        action,
                        self.config.ai.clone(),
                        user_note,
                        sel_pair,
                        self.tx_ai.clone(),
                        ui.ctx().clone(),
                    );
                }
            }
        });

        ui.add_space(4.0);

        let mut send_now = false;
        let input_resp = ui.add(
            egui::TextEdit::multiline(&mut self.chat.input)
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .hint_text(if attached_sel.is_some() {
                    "Ask about the selected text... (Enter to send, Shift+Enter for newline)"
                } else {
                    "Ask a question... (Enter to send, Shift+Enter for newline)"
                }),
        );
        if input_resp.has_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift)
        {
            send_now = true;
        }

        ui.horizontal(|ui| {
            let can_send = !self.chat.input.trim().is_empty() && !self.chat.is_generating;
            if ui.add_enabled(can_send, egui::Button::new("Send")).clicked() {
                send_now = true;
            }
            if attached_sel.is_some() {
                ui.label(egui::RichText::new("Contextual + PMM").color(muted_color));
            } else {
                ui.label(egui::RichText::new("General + PMM").color(muted_color));
            }
        });

        if send_now && !self.chat.input.trim().is_empty() {
            let user_msg = std::mem::take(&mut self.chat.input).trim().to_string();
            let sel_pair = attached_sel
                .cloned()
                .map(|s| (s, self.editor.flat_text().to_string()));
            send_chat_message(
                &mut self.chat,
                self.config.ai.clone(),
                user_msg,
                sel_pair,
                self.tx_ai.clone(),
                ui.ctx().clone(),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_chat_entry(
        &self,
        ui: &mut egui::Ui,
        entry: &crate::ai::chat::ChatEntry,
        c_err: egui::Color32,
        c_succ: egui::Color32,
        c_info: egui::Color32,
        c_warn: egui::Color32,
        body_color: egui::Color32,
        muted_color: egui::Color32,
        msg_font_size: f32,
        trigger_jump: &mut Option<(std::path::PathBuf, usize, usize)>,
        add_to_memory_id: &mut Option<u64>,
    ) {
        // Header row: status, action badge, memory status, jump, timestamp.
        ui.horizontal_wrapped(|ui| {
            if let Some(ref label) = entry.action_label {
                ui.label(
                    egui::RichText::new(format!("[{}]", label))
                        .strong()
                        .color(c_warn),
                );
            }
            match entry.status {
                AiStatus::Running => {
                    ui.spinner();
                    ui.label(egui::RichText::new("Streaming...").color(c_info));
                }
                AiStatus::Done => {
                    ui.label(egui::RichText::new("Done").color(c_succ));
                }
                AiStatus::Failed => {
                    ui.label(egui::RichText::new("Failed").color(c_err));
                }
            }
            let mem_badge = if entry.in_memory { "PMM" } else { "Stateless" };
            ui.label(
                egui::RichText::new(mem_badge)
                    .monospace()
                    .color(if entry.in_memory { c_info } else { muted_color }),
            );
            if !entry.in_memory
                && entry.status == AiStatus::Done
                && ui
                    .button("+ Add to Memory")
                    .on_hover_text("Insert this prompt and response into PMM chat history")
                    .clicked()
            {
                *add_to_memory_id = Some(entry.job_id);
            }
            if let Some(ref sel) = entry.selection
                && ui.button("⮐ Jump").clicked()
            {
                *trigger_jump = Some((sel.file_path.clone(), sel.start_idx, sel.end_idx));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(entry.timestamp.format("%H:%M:%S").to_string())
                        .color(muted_color),
                );
            });
        });

        // User message & optional selection preview.
        if !entry.user_message.trim().is_empty() {
            ui.label(
                egui::RichText::new("You:")
                    .size(msg_font_size)
                    .strong()
                    .color(c_info),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&entry.user_message)
                        .size(msg_font_size)
                        .color(body_color),
                )
                .wrap(true),
            );
        }
        if let Some(ref sel) = entry.selection {
            let preview = if sel.text.chars().count() > 100 {
                let head: String = sel.text.chars().take(100).collect();
                format!("\"{}...\"", head)
            } else {
                format!("\"{}\"", sel.text)
            };
            ui.label(
                egui::RichText::new(format!("Selection (L{}-L{}):", sel.start_line + 1, sel.end_line + 1))
                    .color(c_info),
            );
            ui.label(egui::RichText::new(preview).color(muted_color).italics());
        }

        // Telemetry strip.
        let ctx_tag = match (entry.usage.fetched_prev, entry.usage.fetched_next) {
            (true, true) => "prev+next",
            (true, false) => "prev",
            (false, true) => "next",
            (false, false) => "none",
        };
        ui.label(
            egui::RichText::new(format!(
                "turns:{} | in:{} out:{} tok | {} ms | ctx:{}",
                entry.usage.turns_used,
                entry.usage.prompt_tokens,
                entry.usage.completion_tokens,
                entry.usage.total_duration_ms,
                ctx_tag
            ))
            .monospace()
            .color(muted_color),
        );

        // Collapsible step trace & live streaming thinking buffer.
        let has_debug = !entry.steps.is_empty() || !entry.streaming_thinking.is_empty();
        if has_debug || entry.status == AiStatus::Running {
            egui::CollapsingHeader::new(format!("Steps & Debug Details ({})", entry.steps.len()))
                .id_source(("ai_chat_steps", entry.job_id))
                .default_open(entry.status == AiStatus::Failed)
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "model: {} | endpoint: {} | load: {} ms | eval: {} ms",
                            entry.usage.model,
                            entry.usage.endpoint,
                            entry.usage.load_duration_ms,
                            entry.usage.eval_duration_ms
                        ))
                        .monospace()
                        .color(muted_color),
                    );
                    if !entry.streaming_thinking.is_empty() && entry.status == AiStatus::Running {
                        ui.separator();
                        ui.label(egui::RichText::new("[THINK] (streaming)").strong().color(c_info));
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&entry.streaming_thinking).monospace(),
                            )
                            .wrap(true),
                        );
                    }
                    ui.separator();
                    for (s_idx, step) in entry.steps.iter().enumerate() {
                        let badge_color = match step.kind {
                            AgentStepKind::Reasoning => c_info,
                            AgentStepKind::ToolCall => c_warn,
                            AgentStepKind::ToolResult => c_succ,
                            AgentStepKind::Response => c_succ,
                            AgentStepKind::Error => c_err,
                        };
                        ui.push_id(s_idx, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("[{}]", step.kind.label()))
                                        .strong()
                                        .monospace()
                                        .color(badge_color),
                                );
                                ui.label(
                                    egui::RichText::new(format!("T{} {}", step.turn, step.summary))
                                        .strong(),
                                );
                                if step.duration_ms > 0 {
                                    ui.label(
                                        egui::RichText::new(format!("({} ms)", step.duration_ms))
                                            .color(muted_color),
                                    );
                                }
                                if step.prompt_tokens > 0 || step.completion_tokens > 0 {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "in:{} out:{}",
                                            step.prompt_tokens, step.completion_tokens
                                        ))
                                        .monospace()
                                        .color(muted_color),
                                    );
                                }
                            });
                            if !step.detail.is_empty() {
                                egui::Frame::none()
                                    .fill(ui.visuals().faint_bg_color)
                                    .inner_margin(4.0)
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&step.detail).monospace(),
                                            )
                                            .wrap(true),
                                        );
                                    });
                            }
                            ui.add_space(3.0);
                        });
                    }
                });
        }

        ui.separator();

        if entry.response_text.is_empty() {
            if entry.status == AiStatus::Running {
                ui.label(egui::RichText::new("Generating response...").color(muted_color));
            }
            return;
        }

        // Reuse LCS word-diff view whenever response includes `Improved Text:` and selection exists.
        let summary = &entry.response_text;
        let split_marker = if summary.contains("**Improved Text:**") {
            Some("**Improved Text:**")
        } else if summary.contains("Improved Text:") {
            Some("Improved Text:")
        } else {
            None
        };

        if let (Some(marker), Some(sel)) = (split_marker, entry.selection.as_ref()) {
            let parts: Vec<&str> = summary.split(marker).collect();
            let errors_part = parts[0].trim();
            let improved_part = parts.get(1).unwrap_or(&"").trim();

            let clean_errors = errors_part
                .trim_start_matches("**Errors and logical gaps found:**")
                .trim_start_matches("Errors and logical gaps found:")
                .trim_start_matches("**Errors found:**")
                .trim_start_matches("Errors found:")
                .trim();

            if !clean_errors.is_empty() {
                ui.label(egui::RichText::new("Errors Found:").strong().color(c_err));
                let mut err_idx = 1;
                for line in clean_errors.lines() {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    let cleaned = line.trim_start_matches('-').trim_start_matches('*').trim();
                    if let Some((title, context)) = cleaned.split_once(':') {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(
                                egui::RichText::new(format!("{}.", err_idx))
                                    .strong()
                                    .color(c_err),
                            );
                            ui.label(
                                egui::RichText::new(format!("{}:", title.replace("**", "").trim()))
                                    .size(msg_font_size)
                                    .strong()
                                    .color(body_color),
                            );
                            ui.label(
                                egui::RichText::new(context.replace("**", "").trim())
                                    .size(msg_font_size)
                                    .color(body_color),
                            );
                        });
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(
                                egui::RichText::new(format!("{}.", err_idx))
                                    .strong()
                                    .color(c_err),
                            );
                            ui.label(
                                egui::RichText::new(cleaned.replace("**", ""))
                                    .size(msg_font_size)
                                    .color(body_color),
                            );
                        });
                    }
                    err_idx += 1;
                }
                ui.add_space(6.0);
            }

            if !improved_part.is_empty() {
                ui.label(
                    egui::RichText::new("Improved Text (Diff):")
                        .size(msg_font_size)
                        .strong()
                        .color(c_succ),
                );
                let font_id = egui::FontId::proportional(msg_font_size);
                let job = build_diff_layout_job(
                    &sel.text,
                    improved_part,
                    font_id,
                    body_color,
                    c_err,
                    c_succ,
                );
                egui::Frame::none()
                    .fill(ui.visuals().faint_bg_color)
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(job).wrap(true));
                    });
                ui.add_space(4.0);
                if ui.button("📋 Copy Improved Text").clicked() {
                    ui.output_mut(|o| o.copied_text = improved_part.to_string());
                }
            }
        } else {
            ui.label(
                egui::RichText::new("Assistant:")
                    .size(msg_font_size)
                    .strong()
                    .color(c_succ),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(summary)
                        .size(msg_font_size)
                        .color(body_color),
                )
                .wrap(true),
            );
        }
    }
}
