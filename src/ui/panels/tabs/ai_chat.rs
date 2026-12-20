//! Right-panel `💬 Chat` tab with Ollama runtime controls, PMM history, streaming responses,
//! builtin action chips, auto-attached selection pill, and LCS word diff rendering.

use crate::CCslipsApp;
use crate::ai::chat::{refresh_models, rerun_entry, run_tool, send_chat_message};
use crate::ai::providers::ollama::ThinkMode;
use crate::ai::tools::chip_tools;
use crate::ai::{AgentStepKind, AiStatus, SelectionContext};
use crate::config::parse_hex;
use crate::text_diff::build_diff_layout_job;
use crate::ui::markdown::{MarkdownStyle, render_markdown};
use eframe::egui;

/// Theme-aware color palette shared across the Chat panel controls, bubbles, and pills.
#[derive(Clone, Copy)]
struct ChatPalette {
    body: egui::Color32,
    muted: egui::Color32,
    user_bubble_bg: egui::Color32,
    user_bubble_border: egui::Color32,
    assistant_bg: egui::Color32,
    assistant_border: egui::Color32,
    panel_bg: egui::Color32,
    subtle_bg: egui::Color32,
    err: egui::Color32,
    succ: egui::Color32,
    info: egui::Color32,
    warn: egui::Color32,
}

impl ChatPalette {
    fn from_app(app: &CCslipsApp) -> Self {
        let term = &app.config.ui.active_theme().terminal;
        let (err, succ, info, warn) = (
            parse_hex(&term.error),
            parse_hex(&term.success),
            parse_hex(&term.info),
            parse_hex(&term.warning),
        );
        if app.config.ui.dark_mode {
            Self {
                body: egui::Color32::from_rgb(240, 243, 248),
                muted: egui::Color32::from_rgb(190, 198, 210),
                user_bubble_bg: egui::Color32::from_rgb(38, 56, 78),
                user_bubble_border: egui::Color32::from_rgb(72, 110, 152),
                assistant_bg: egui::Color32::from_rgb(34, 37, 43),
                assistant_border: egui::Color32::from_rgb(58, 63, 72),
                panel_bg: egui::Color32::from_rgb(30, 33, 39),
                subtle_bg: egui::Color32::from_rgb(25, 28, 33),
                err,
                succ,
                info,
                warn,
            }
        } else {
            Self {
                body: egui::Color32::from_rgb(24, 28, 34),
                muted: egui::Color32::from_rgb(80, 88, 98),
                user_bubble_bg: egui::Color32::from_rgb(224, 238, 255),
                user_bubble_border: egui::Color32::from_rgb(160, 196, 238),
                assistant_bg: egui::Color32::from_rgb(246, 248, 250),
                assistant_border: egui::Color32::from_rgb(212, 218, 226),
                panel_bg: egui::Color32::from_rgb(240, 243, 247),
                subtle_bg: egui::Color32::from_rgb(232, 236, 242),
                err,
                succ,
                info,
                warn,
            }
        }
    }

    fn markdown_style(&self, font_size: f32) -> MarkdownStyle {
        MarkdownStyle {
            font_size,
            body: self.body,
            muted: self.muted,
            heading: self.info,
            accent: self.succ,
            code_fg: self.warn,
            code_bg: self.subtle_bg,
            block_bg: self.subtle_bg,
            border: self.assistant_border,
        }
    }
}

/// Renders a compact rounded pill badge with tinted fill and crisp label text.
fn pill_badge(ui: &mut egui::Ui, text: &str, fg: egui::Color32, mono: bool) -> egui::Response {
    let fill = egui::Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 36);
    let border = egui::Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 110);
    egui::Frame::none()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, border))
        .rounding(6.0)
        .inner_margin(egui::Margin::symmetric(6.0, 1.5))
        .show(ui, |ui| {
            let mut rt = egui::RichText::new(text).color(fg).strong();
            if mono {
                rt = rt.monospace();
            }
            ui.label(rt);
        })
        .response
}

/// Renders a rounded pill badge with an explanatory hover tooltip.
fn pill_badge_tip(ui: &mut egui::Ui, text: &str, fg: egui::Color32, mono: bool, tooltip: &str) {
    pill_badge(ui, text, fg, mono).on_hover_text(tooltip);
}

fn format_duration_ms(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.2} s", ms as f64 / 1000.0)
    } else {
        format!("{} ms", ms)
    }
}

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
        let palette = ChatPalette::from_app(self);
        let msg_font_size = (self.config.editor.font_size + 1.5).max(15.5);

        // --- 1. Bottom Composer & Runtime Controls (Selection / Actions / Input / Model / Think) ---
        let active_sel = self.current_editor_selection_context();
        if let Some(ref sel) = active_sel
            && let Some((ds, de)) = self.chat.dismissed_selection
            && (sel.start_idx != ds || sel.end_idx != de)
        {
            self.chat.dismissed_selection = None;
        }
        let attached_sel = active_sel
            .filter(|sel| self.chat.dismissed_selection != Some((sel.start_idx, sel.end_idx)));

        let mut trigger_jump = None;
        let mut add_to_memory_id = None;
        let mut rerun_id = None;

        egui::TopBottomPanel::bottom("ai_chat_composer")
            .resizable(false)
            .show_inside(ui, |ui| {
                let enter_send = self.render_chat_composer(ui, attached_sel.as_ref(), palette.info);
                ui.add_space(6.0);
                let can_send = !self.chat.input.trim().is_empty() && !self.chat.is_generating;
                let btn_send = self.render_chat_controls(ui, &palette, can_send);
                if (enter_send || btn_send) && !self.chat.input.trim().is_empty() {
                    let user_msg = std::mem::take(&mut self.chat.input).trim().to_string();
                    let sel_pair = attached_sel
                        .clone()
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
            });

        // --- 2. Scrollable Chat Timeline ---
        egui::ScrollArea::vertical()
            .id_source("ai_chat_timeline")
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.chat.entries.is_empty() {
                    ui.add_space(20.0);
                    egui::Frame::none()
                        .fill(palette.assistant_bg)
                        .stroke(egui::Stroke::new(1.0, palette.assistant_border))
                        .rounding(8.0)
                        .inner_margin(12.0)
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Ask a question in Chat (uses PMM history), or select text \
                                     and run a tool such as Grammar (stateless by default).",
                                )
                                .size(msg_font_size - 1.0)
                                .color(palette.muted),
                            );
                        });
                    return;
                }

                for entry in &self.chat.entries {
                    ui.push_id(entry.job_id, |ui| {
                        self.render_chat_entry(
                            ui,
                            entry,
                            &palette,
                            msg_font_size,
                            &mut trigger_jump,
                            &mut add_to_memory_id,
                            &mut rerun_id,
                        );
                        ui.add_space(12.0);
                    });
                }
            });

        if let Some(job_id) = rerun_id {
            let snapshot = Some(self.editor.flat_text().to_string());
            if rerun_entry(
                &mut self.chat,
                job_id,
                self.config.ai.clone(),
                snapshot,
                self.tx_ai.clone(),
                ui.ctx().clone(),
            ) {
                self.append_log("[AI] ↻ Rerunning entry (replaced in Chat & PMM)");
            }
        }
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
        palette: &ChatPalette,
        can_send: bool,
    ) -> bool {
        let mut config_changed = false;
        let mut send_clicked = false;

        egui::Frame::none()
            .fill(palette.panel_bg)
            .stroke(egui::Stroke::new(1.0, palette.assistant_border))
            .rounding(8.0)
            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(can_send, egui::Button::new("Send").min_size(egui::vec2(56.0, 44.0)))
                        .clicked()
                    {
                        send_clicked = true;
                    }

                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        // Row 1: Provider pill + Model dropdown + Refresh + Think selector.
                        ui.horizontal_wrapped(|ui| {
                            pill_badge(ui, "Ollama", palette.info, false);

                            let current_model = self.config.ai.model.clone();
                            egui::ComboBox::from_id_source("ai_chat_model_select")
                                .selected_text(if current_model.is_empty() {
                                    "Select model..."
                                } else {
                                    &current_model
                                })
                                .width(130.0)
                                .show_ui(ui, |ui| {
                                    if self.chat.available_models.is_empty() {
                                        ui.label(
                                            egui::RichText::new("Click Refresh to load models")
                                                .color(palette.muted),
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

                            let mut mode = ThinkMode::from_config(
                                self.config.ai.think,
                                &self.config.ai.think_effort,
                            );
                            ui.label(egui::RichText::new("Think:").color(palette.muted))
                                .on_hover_text(
                                    "Enable reasoning/thinking mode and choose effort level (for supported Ollama models).",
                                );
                            egui::ComboBox::from_id_source("ai_chat_think_mode")
                                .selected_text(mode.label())
                                .width(68.0)
                                .show_ui(ui, |ui| {
                                    for opt in ThinkMode::ALL {
                                        if ui
                                            .selectable_value(&mut mode, opt, opt.label())
                                            .changed()
                                        {
                                            self.config.ai.think = opt.is_enabled();
                                            self.config.ai.think_effort =
                                                opt.as_config_str().to_string();
                                            config_changed = true;
                                        }
                                    }
                                });
                        });

                        ui.add_space(4.0);

                        // Row 2: PMM pill + Clear PMM / Clear.
                        ui.horizontal_wrapped(|ui| {
                            let pmm_fg = if self.chat.memory.is_empty() {
                                palette.muted
                            } else {
                                palette.info
                            };
                            pill_badge_tip(
                                ui,
                                &format!("PMM: {} msg", self.chat.memory.len()),
                                pmm_fg,
                                true,
                                "Session conversation memory attached to Chat requests (bypassed by stateless actions like Grammar).",
                            );
                            if ui
                                .button("Clear PMM")
                                .on_hover_text(
                                    "Reset conversation memory without clearing visible cards",
                                )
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
                            if ui
                                .button("Tools")
                                .on_hover_text(
                                    "Inspect unified AI tools, compact guidelines, and follow-up system prompts",
                                )
                                .clicked()
                            {
                                self.show_tools_window = !self.show_tools_window;
                            }
                        });
                    });
                });

                if let Some(ref err) = self.chat.models_error {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(format!("Model list: {}", err)).color(palette.err));
                }
            });

        if config_changed {
            self.save_config();
        }
        send_clicked
    }

    fn render_chat_composer(
        &mut self,
        ui: &mut egui::Ui,
        attached_sel: Option<&SelectionContext>,
        c_info: egui::Color32,
    ) -> bool {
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
                                egui::RichText::new(format!(
                                    "📎 {} ({} chars)",
                                    line_label, char_count
                                ))
                                .color(c_info),
                            );
                            if ui
                                .small_button("✖")
                                .on_hover_text("Detach selection from next Chat message")
                                .clicked()
                            {
                                self.chat.dismissed_selection = Some((sel.start_idx, sel.end_idx));
                            }
                        });
                    });
            }

            for tool in chip_tools() {
                let can_run = !tool.requires_selection || attached_sel.is_some();
                let resp = ui
                    .add_enabled(can_run, egui::Button::new(tool.label))
                    .on_hover_text(tool.tooltip);
                if resp.clicked() {
                    let user_note = std::mem::take(&mut self.chat.input);
                    let sel_pair = attached_sel
                        .cloned()
                        .map(|s| (s, self.editor.flat_text().to_string()));
                    run_tool(
                        &mut self.chat,
                        tool,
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
        send_now
    }

    #[allow(clippy::too_many_arguments)]
    fn render_chat_entry(
        &self,
        ui: &mut egui::Ui,
        entry: &crate::ai::chat::ChatEntry,
        palette: &ChatPalette,
        msg_font_size: f32,
        trigger_jump: &mut Option<(std::path::PathBuf, usize, usize)>,
        add_to_memory_id: &mut Option<u64>,
        rerun_id: &mut Option<u64>,
    ) {
        let full_width = ui.available_width().max(120.0);

        // --- User Bubble (right-aligned) ---
        if !entry.user_message.trim().is_empty()
            || entry.selection.is_some()
            || entry.action_label.is_some()
        {
            self.render_user_bubble(ui, entry, palette, msg_font_size, full_width);
            ui.add_space(6.0);
        }

        // --- Assistant Card (left-aligned) ---
        self.render_assistant_card(
            ui,
            entry,
            palette,
            msg_font_size,
            trigger_jump,
            add_to_memory_id,
            rerun_id,
        );
    }

    fn render_user_bubble(
        &self,
        ui: &mut egui::Ui,
        entry: &crate::ai::chat::ChatEntry,
        palette: &ChatPalette,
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
                            // Role header: You + optional action pill + timestamp.
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new("You").strong().color(palette.info));
                                if let Some(ref label) = entry.action_label {
                                    pill_badge(ui, label, palette.warn, false);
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
                                let line_tag = if sel.start_line == sel.end_line {
                                    format!("L{}", sel.start_line + 1)
                                } else {
                                    format!("L{}-L{}", sel.start_line + 1, sel.end_line + 1)
                                };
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
                                                line_tag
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

    #[allow(clippy::too_many_arguments)]
    fn render_assistant_card(
        &self,
        ui: &mut egui::Ui,
        entry: &crate::ai::chat::ChatEntry,
        palette: &ChatPalette,
        msg_font_size: f32,
        trigger_jump: &mut Option<(std::path::PathBuf, usize, usize)>,
        add_to_memory_id: &mut Option<u64>,
        rerun_id: &mut Option<u64>,
    ) {
        let visible_turns: Vec<&crate::ai::TurnOutput> = entry
            .turns
            .iter()
            .filter(|t| !t.content.trim().is_empty())
            .collect();
        let multi = visible_turns.len() > 1;
        let streaming_thinking: String = entry
            .turns
            .iter()
            .filter(|t| !t.thinking.trim().is_empty())
            .map(|t| t.thinking.trim())
            .collect::<Vec<_>>()
            .join("\n\n");

        egui::Frame::none()
            .fill(palette.assistant_bg)
            .stroke(egui::Stroke::new(1.0, palette.assistant_border))
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                // 1. Role header row: Assistant (model) + Status + Stateless + Timestamp.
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

                ui.add_space(6.0);

                // 2. Grouped step outputs inside this single Assistant card.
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

                // 3. Single-line summary bar & collapsible details.
                ui.add_space(8.0);
                self.render_metadata_grid(ui, entry, palette);

                let has_debug = !entry.steps.is_empty() || !streaming_thinking.is_empty();
                if has_debug || entry.status == AiStatus::Running {
                    ui.add_space(4.0);
                    egui::CollapsingHeader::new(
                        egui::RichText::new(format!(
                            "Steps & Debug Details ({})",
                            entry.steps.len()
                        ))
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
                                            egui::RichText::new(&streaming_thinking)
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
                                                    egui::RichText::new(format_duration_ms(
                                                        step.duration_ms,
                                                    ))
                                                    .monospace()
                                                    .color(palette.muted),
                                                );
                                            }
                                            if step.prompt_tokens > 0 || step.completion_tokens > 0
                                            {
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
                                                egui::RichText::new("Context / Details")
                                                    .color(palette.muted),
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

                // 4. Dedicated Footer Action Row.
                let show_rerun = entry.status != AiStatus::Running;
                let show_add_mem = !entry.in_memory && entry.status == AiStatus::Done;
                let show_jump = entry.selection.is_some();
                let show_copy = copy_text.is_some();
                if show_rerun || show_add_mem || show_jump || show_copy {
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
                            *rerun_id = Some(entry.job_id);
                        }
                        if show_add_mem
                            && ui
                                .button("+ Add to Memory")
                                .on_hover_text(
                                    "Insert this prompt and final response into PMM chat history",
                                )
                                .clicked()
                        {
                            *add_to_memory_id = Some(entry.job_id);
                        }
                        if show_jump
                            && let Some(ref sel) = entry.selection
                            && ui
                                .button("⮐ Jump to Selection")
                                .on_hover_text("Scroll and highlight the linked text in the editor")
                                .clicked()
                        {
                            *trigger_jump =
                                Some((sel.file_path.clone(), sel.start_idx, sel.end_idx));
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
            });
    }

    /// Renders a single-line summary bar inside the assistant card.
    /// Detailed load/eval timings stay inside the collapsible Steps & Debug Details section.
    fn render_metadata_grid(
        &self,
        ui: &mut egui::Ui,
        entry: &crate::ai::chat::ChatEntry,
        palette: &ChatPalette,
    ) {
        let ctx_tag = match (entry.usage.fetched_prev, entry.usage.fetched_next) {
            (true, true) => "prev+next",
            (true, false) => "prev",
            (false, true) => "next",
            (false, false) => "none",
        };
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

    /// Renders assistant response text or structured `Errors Found` + LCS word diff.
    /// Returns the text payload for the footer Copy button.
    fn render_assistant_body(
        &self,
        ui: &mut egui::Ui,
        entry: &crate::ai::chat::ChatEntry,
        summary: &str,
        palette: &ChatPalette,
        msg_font_size: f32,
    ) -> Option<String> {
        let split_marker = if summary.contains("**Improved Text:**") {
            Some("**Improved Text:**")
        } else if summary.contains("Improved Text:") {
            Some("Improved Text:")
        } else {
            None
        };

        let md_style = palette.markdown_style(msg_font_size);

        if let Some(marker) = split_marker {
            let parts: Vec<&str> = summary.splitn(2, marker).collect();
            let before_improved = parts[0].trim();
            let improved_part = parts.get(1).unwrap_or(&"").trim();

            // Separate any introductory prose (e.g., greeting/summary) from the `Errors found:` block.
            let err_markers = [
                "**Errors and logical gaps found:**",
                "Errors and logical gaps found:",
                "**Errors found:**",
                "Errors found:",
            ];
            let err_split = err_markers.iter().find_map(|m| {
                before_improved.find(m).map(|idx| {
                    (
                        before_improved[..idx].trim(),
                        before_improved[idx + m.len()..].trim(),
                    )
                })
            });

            let (intro_part, clean_errors) = match err_split {
                Some((intro, errs)) => (intro, errs),
                None => ("", before_improved),
            };

            if !intro_part.is_empty() {
                render_markdown(ui, intro_part, &md_style);
                ui.add_space(8.0);
            }

            if !clean_errors.is_empty() {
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
                render_markdown(ui, clean_errors, &err_style);
                ui.add_space(8.0);
            }

            if !improved_part.is_empty() {
                let candidates = collect_diff_candidates(entry);
                let matched_source = pick_best_diff_source(&candidates, improved_part);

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
                                improved_part,
                                font_id,
                                palette.body,
                                palette.err,
                                palette.succ,
                            );
                            ui.add(egui::Label::new(job).wrap(true));
                        } else {
                            render_markdown(ui, improved_part, &md_style);
                        }
                    });
                return Some(improved_part.to_string());
            }
        }

        render_markdown(ui, summary, &md_style);
        Some(summary.to_string())
    }
}

/// Extracts `[Previous Paragraph]` and `[Next Paragraph]` sections from a `grep_para` tool output.
fn parse_grep_para_sections(detail: &str) -> Vec<(&'static str, &str)> {
    let mut out = Vec::new();
    let markers = [
        ("[Previous Paragraph]", "Previous Paragraph"),
        ("[Next Paragraph]", "Next Paragraph"),
    ];
    for (header, label) in markers {
        if let Some(pos) = detail.find(header) {
            let after = detail[pos + header.len()..].trim_start_matches(['\r', '\n']);
            let end = after
                .find("\n[Previous Paragraph]")
                .into_iter()
                .chain(after.find("\n[Next Paragraph]"))
                .min()
                .unwrap_or(after.len());
            let body = after[..end].trim();
            if !body.is_empty() && !body.starts_with("(none in current section)") {
                out.push((label, body));
            }
        }
    }
    out
}

/// Collects all candidate source passages provided to the AI during this run
/// (editor selection + any paragraphs returned by `grep_para`).
fn collect_diff_candidates<'a>(
    entry: &'a crate::ai::chat::ChatEntry,
) -> Vec<(&'static str, &'a str)> {
    let mut candidates = Vec::new();
    if let Some(ref sel) = entry.selection
        && !sel.text.trim().is_empty()
    {
        candidates.push(("Selection", sel.text.as_str()));
    }
    for step in &entry.steps {
        if step.kind == AgentStepKind::ToolResult && step.summary == "grep_para" {
            candidates.extend(parse_grep_para_sections(&step.detail));
        }
    }
    candidates
}

/// Picks the candidate source text with the highest word-set Jaccard overlap with `improved`.
/// Returns `None` when no candidate reaches the minimum similarity threshold (`0.15`).
fn pick_best_diff_source<'a>(
    candidates: &[(&'static str, &'a str)],
    improved: &str,
) -> Option<(&'static str, &'a str)> {
    let improved_words = normalized_word_set(improved);
    if improved_words.is_empty() {
        return None;
    }

    let mut best: Option<(f32, &'static str, &'a str)> = None;
    for &(label, text) in candidates {
        let src_words = normalized_word_set(text);
        if src_words.is_empty() {
            continue;
        }
        let intersection = improved_words.intersection(&src_words).count() as f32;
        let union = improved_words.union(&src_words).count() as f32;
        let score = if union > 0.0 {
            intersection / union
        } else {
            0.0
        };
        if score >= 0.15 && best.is_none_or(|(b, _, _)| score > b) {
            best = Some((score, label, text));
        }
    }
    best.map(|(_, label, text)| (label, text))
}

fn normalized_word_set(text: &str) -> std::collections::HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\\')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_grep_para_previous_paragraph_when_improved_text_matches_it() {
        let tool_out = "[Previous Paragraph]\nTraditional testing tools often fail to scale across large kernels.\n\n[Next Paragraph]\nOur evaluation measures throughput on real workloads.";
        let parsed = parse_grep_para_sections(tool_out);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0, "Previous Paragraph");
        assert_eq!(parsed[1].0, "Next Paragraph");

        let selection = "Static analysis tools detect semantic bugs using compiler passes.";
        let mut candidates = vec![("Selection", selection)];
        candidates.extend(parsed);

        let improved_prev =
            "Traditional testing tools often fail to scale effectively across large kernels.";
        let picked = pick_best_diff_source(&candidates, improved_prev).unwrap();
        assert_eq!(picked.0, "Previous Paragraph");
        assert!(picked.1.contains("Traditional testing"));

        let unrelated = "Completely different sentence about weather forecasts tomorrow.";
        assert!(pick_best_diff_source(&candidates, unrelated).is_none());
    }
}
