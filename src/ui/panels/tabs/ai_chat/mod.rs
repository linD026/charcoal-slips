//! Right-panel `💬 Chat` tab with bottom composer, two-line Ollama/PMM controls bar,
//! unified tool chips, and scrollable conversation timeline.
//!
//! Card and debug rendering live in [`cards`]; pure response parsing and diff-target
//! matching live in `src/ai/response.rs`; shared colors/pills live in `src/ui/theme/mod.rs`.

mod cards;

use crate::CCslipsApp;
use crate::ai::SelectionContext;
use crate::ai::chat::{
    compress_pmm_memory, refresh_models, rerun_entry, run_tool, send_chat_message,
};
use crate::ai::endpoints::types::ThinkMode;
use crate::ai::pmm::memory::AUTO_COMPRESS_PCT;
use crate::ai::tools::chip_tools;
use crate::ui::theme::UiPalette;
use eframe::egui;

/// Actions emitted by rendered chat cards and executed after the scroll loop borrows end.
#[derive(Default)]
pub(super) struct CardActions {
    pub trigger_jump: Option<(std::path::PathBuf, usize, usize)>,
    pub add_to_memory_id: Option<u64>,
    pub rerun_id: Option<u64>,
    pub stop_id: Option<u64>,
}

impl CCslipsApp {
    /// Returns `(file_path, editor)` for the currently focused editor pane
    /// (the active General Editor tab when focused, otherwise Central).
    pub(crate) fn focused_editor_refs(
        &self,
    ) -> (Option<&std::path::Path>, &crate::editor::VirtualCodeEditor) {
        if self.general_panel.focused_editor == crate::ui::panels::general::FocusedEditor::General
            && let Some(idx) = self.general_panel.active_editor_tab_idx()
            && let Some(crate::ui::panels::general::GeneralTabItem::Editor(pane)) =
                self.general_panel.tabs.get(idx)
        {
            return (pane.file.as_deref(), &pane.editor);
        }
        (self.current_file.as_deref(), &self.editor)
    }

    /// Mutable counterpart to [`Self::focused_editor_refs`].
    fn focused_editor_mut(
        &mut self,
    ) -> (
        Option<std::path::PathBuf>,
        &mut crate::editor::VirtualCodeEditor,
    ) {
        if self.general_panel.focused_editor == crate::ui::panels::general::FocusedEditor::General
            && let Some(idx) = self.general_panel.active_editor_tab_idx()
            && let Some(crate::ui::panels::general::GeneralTabItem::Editor(pane)) =
                self.general_panel.tabs.get_mut(idx)
        {
            return (pane.file.clone(), &mut pane.editor);
        }
        (self.current_file.clone(), &mut self.editor)
    }

    /// Builds a [`SelectionContext`] for the given char range using the focused editor pane.
    pub(crate) fn selection_context_for_span(
        &self,
        path: &std::path::Path,
        start: usize,
        end: usize,
    ) -> Option<SelectionContext> {
        let (_, editor) = self.focused_editor_refs();
        if start >= end {
            return None;
        }
        let text = editor.slice_chars_string(start, end);
        if text.trim().is_empty() {
            return None;
        }
        let start_line = editor.char_to_line(start);
        let end_line = editor.char_to_line(end.saturating_sub(1).max(start));
        Some(SelectionContext {
            file_path: path.to_path_buf(),
            start_idx: start,
            end_idx: end,
            start_line,
            end_line,
            text,
        })
    }

    /// Captures the active selection from the focused editor pane (Central or General Editor).
    fn current_editor_selection_context(&self) -> Option<SelectionContext> {
        let (path, editor) = self.focused_editor_refs();
        let path = path?;
        let (start, end) = editor.selection_bounds();
        self.selection_context_for_span(path, start, end)
    }

    /// Snapshots `working_directory` and all open editor buffers (Central + General Editor tabs)
    /// for lock-free `read_file` and `list_dir` access on background agent threads.
    pub(crate) fn ai_workspace_context(&mut self) -> Option<crate::ai::runtime::WorkspaceContext> {
        let wd = self.config.build.working_directory.trim();
        if wd.is_empty() {
            return None;
        }
        let root = std::path::PathBuf::from(wd);
        let mut open_buffers = std::collections::HashMap::new();
        if let Some(ref path) = self.current_file {
            let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
            open_buffers.insert(key, self.editor.flat_text().to_string());
        }
        for tab in &mut self.general_panel.tabs {
            if let crate::ui::panels::general::GeneralTabItem::Editor(pane) = tab
                && let Some(ref path) = pane.file
            {
                let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                open_buffers
                    .entry(key)
                    .or_insert_with(|| pane.editor.flat_text().to_string());
            }
        }
        Some(crate::ai::runtime::WorkspaceContext {
            root,
            session_id: self.chat.active_session.id.clone(),
            open_buffers,
        })
    }

    /// Captures the focused document snapshot + focus span for AI tools whenever a file is open.
    ///
    /// When `attached_sel` is `Some`, marks `[SELECTED]`; otherwise uses the caret's char index
    /// so `list_paras` marks the current paragraph `[CURSOR]`.
    pub(crate) fn active_document_context(
        &mut self,
        attached_sel: Option<&SelectionContext>,
    ) -> Option<(String, usize, usize, bool)> {
        let (path, editor) = self.focused_editor_mut();
        path?;
        let snapshot = editor.flat_text().to_string();
        if let Some(sel) = attached_sel {
            Some((snapshot, sel.start_idx, sel.end_idx, true))
        } else {
            let (_anchor, head) = editor.cursor_range();
            Some((snapshot, head, head, false))
        }
    }

    /// Resolves the paragraph containing the focused editor's cursor as a [`SelectionContext`],
    /// used when running `Grammar` without an explicit highlight.
    fn cursor_paragraph_context(&mut self) -> Option<SelectionContext> {
        let (path, editor) = self.focused_editor_mut();
        let path = path?;
        let (_anchor, head) = editor.cursor_range();
        let paras = {
            let snapshot = editor.flat_text();
            crate::ai::tools::grep_para::index_paragraphs(snapshot, head, head, false)
        };
        let para = paras
            .into_iter()
            .find(|p| p.focus == crate::ai::tools::grep_para::ParaFocus::Cursor)?;
        let start_idx = editor.line_col_to_char(para.start_line - 1, 0);
        let end_line_idx = para.end_line - 1;
        let end_idx =
            editor.line_to_char(end_line_idx) + editor.line_len_chars_trimmed(end_line_idx);
        Some(SelectionContext {
            file_path: path,
            start_idx,
            end_idx,
            start_line: para.start_line - 1,
            end_line: end_line_idx,
            text: para.text,
        })
    }

    /// Renders the `💬 Chat` tab inside the collapsible right panel.
    pub fn render_ai_chat_tab(&mut self, ui: &mut egui::Ui) {
        let palette = UiPalette::from_app(self);
        let msg_font_size = (self.config.editor.font_size + 1.5).max(15.5);

        // --- 1. Bottom Composer & Two-Line Controls Bar ---
        let active_sel = self.current_editor_selection_context();
        if let Some(ref sel) = active_sel
            && let Some((ds, de)) = self.chat.dismissed_selection
            && (sel.start_idx != ds || sel.end_idx != de)
        {
            self.chat.dismissed_selection = None;
        }
        let attached_sel = active_sel
            .filter(|sel| self.chat.dismissed_selection != Some((sel.start_idx, sel.end_idx)));

        let composer_frame = if palette.citadel.is_some() {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(0.0, 2.0))
        } else {
            egui::Frame::side_top_panel(ui.style())
        };
        egui::TopBottomPanel::bottom("ai_chat_composer")
            .resizable(false)
            .frame(composer_frame)
            .show_inside(ui, |ui| {
                if let Some(c) = palette.citadel {
                    crate::ui::theme::chat::paint_chat_section_boundary(ui, &c);
                }
                let enter_send = self.render_chat_composer(ui, attached_sel.as_ref(), &palette);
                ui.add_space(6.0);
                // Keep both Enter and Send enabled while busy so new prompts FIFO-queue as Pending.
                let can_send = !self.chat.input.trim().is_empty();
                let btn_send = self.render_chat_controls(ui, &palette, can_send);
                if (enter_send || btn_send) && !self.chat.input.trim().is_empty() {
                    let user_msg = std::mem::take(&mut self.chat.input).trim().to_string();
                    let doc_ctx = self.active_document_context(attached_sel.as_ref());
                    let ws_ctx = self.ai_workspace_context();
                    send_chat_message(
                        &mut self.chat,
                        self.config.ai.clone(),
                        user_msg,
                        attached_sel.clone(),
                        doc_ctx,
                        ws_ctx,
                        self.tx_ai.clone(),
                        ui.ctx().clone(),
                    );
                }
            });

        // --- 2. Scrollable Chat Timeline ---
        if let Some(c) = palette.citadel {
            let canvas_rect = ui.available_rect_before_wrap();
            crate::ui::theme::chat::paint_chat_backdrop(ui, canvas_rect, &c);
        }
        let mut actions = CardActions::default();
        egui::ScrollArea::vertical()
            .id_source("ai_chat_timeline")
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.chat.entries.is_empty() {
                    ui.add_space(20.0);
                    let bg_idx = ui.painter().add(egui::Shape::Noop);
                    let resp = egui::Frame::none()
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
                        })
                        .response;
                    if let Some(c) = palette.citadel {
                        ui.painter().set(
                            bg_idx,
                            crate::ui::theme::chat::chat_card_shape(
                                resp.rect,
                                palette.assistant_bg,
                                c.line_gold_primary,
                                &c,
                            ),
                        );
                        ui.add_space(6.0);
                        crate::ui::theme::chat::paint_filigree_divider(ui, "CONVERSATION", &c);
                    } else {
                        ui.painter().set(
                            bg_idx,
                            egui::Shape::rect_stroke(
                                resp.rect,
                                8.0,
                                egui::Stroke::new(1.0, palette.assistant_border),
                            ),
                        );
                    }
                    return;
                }

                for entry in &self.chat.entries {
                    ui.push_id(entry.job_id, |ui| {
                        self.render_chat_entry(ui, entry, &palette, msg_font_size, &mut actions);
                        ui.add_space(if palette.citadel.is_some() { 6.0 } else { 12.0 });
                    });
                }
            });

        // --- 3. Deferred Card Actions ---
        if let Some(job_id) = actions.stop_id {
            match self.chat.cancel_job(job_id) {
                Some(true) => self.append_log("[AI] Cancelled pending request"),
                Some(false) => self.append_log("[AI] Stopping active request..."),
                None => {}
            }
        }
        if let Some(job_id) = actions.rerun_id {
            let doc_ctx = self.active_document_context(attached_sel.as_ref());
            let ws_ctx = self.ai_workspace_context();
            if rerun_entry(
                &mut self.chat,
                job_id,
                self.config.ai.clone(),
                doc_ctx,
                ws_ctx,
                self.tx_ai.clone(),
                ui.ctx().clone(),
            ) {
                self.append_log("[AI] Rerunning entry (replaced in Chat & PMM)");
            }
        }
        if let Some(job_id) = actions.add_to_memory_id
            && self.chat.add_entry_to_memory(job_id)
        {
            self.append_log("[AI] 🧠 Added entry context to PMM memory");
        }
        if let Some((path, start, end)) = actions.trigger_jump {
            let in_central = self.current_file.as_deref() == Some(path.as_path());
            let general_idx = self.general_panel.find_editor_tab(&path);
            let prefer_general = self.general_panel.focused_editor
                == crate::ui::panels::general::FocusedEditor::General
                && general_idx.is_some();

            if prefer_general || (!in_central && general_idx.is_some()) {
                let idx = general_idx.unwrap();
                self.config.ui.show_general_panel = true;
                self.general_panel.active_idx = idx;
                self.general_panel.focused_editor =
                    crate::ui::panels::general::FocusedEditor::General;
                if let Some(crate::ui::panels::general::GeneralTabItem::Editor(pane)) =
                    self.general_panel.tabs.get_mut(idx)
                {
                    pane.pending_jump = Some((start, end));
                }
            } else {
                self.open_file(path, true);
                self.jump_request = Some((start, end));
            }
        }
    }

    /// Renders the decoupled bottom controls:
    /// - Row 1 (Composer): `[Ollama/OpenAI | Model | Refresh | Think: <dropdown> | Send]`
    ///   with a single-height right-aligned `Send` button using its exact measured width.
    /// - Row 2 (Footer Strip): compact `[PMM % | Clear | Tools | Memory]` bar under a gold rule.
    fn render_chat_controls(
        &mut self,
        ui: &mut egui::Ui,
        palette: &UiPalette,
        can_send: bool,
    ) -> bool {
        let mut config_changed = false;
        let mut send_clicked = false;
        let mut clear_models_error = false;
        let panel_max_w = ui.available_width().max(120.0);

        let bar_frame = if palette.citadel.is_some() {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(0.0, 2.0))
        } else {
            egui::Frame::none()
                .fill(palette.panel_bg)
                .stroke(egui::Stroke::new(1.0, palette.assistant_border))
                .rounding(8.0)
                .inner_margin(egui::Margin::symmetric(8.0, 6.0))
        };

        bar_frame.show(ui, |ui| {
            // Fill the full panel width (minus frame padding) so widening the AI Chat panel
            // expands the model selector and footer strip while keeping `Send` right-aligned.
            let pad_h = if palette.citadel.is_some() {
                2.0
            } else {
                18.0
            };
            let inner_w = (panel_max_w - pad_h).max(100.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);

            let send_btn_pad = ui.spacing().button_padding.x * 2.0;
            let send_font = egui::TextStyle::Button.resolve(ui.style());
            let send_text_w = ui.fonts(|f| {
                f.layout_no_wrap("Send".to_string(), send_font, palette.body)
                    .size()
                    .x
            });
            // Reserve the exact rendered width of `Send` so Row 1 never overflows `inner_w`.
            let send_w = 52.0_f32.max((send_text_w + send_btn_pad).ceil());
            let row1_h = 24.0_f32;
            let row1_left_w = (inner_w - send_w - ui.spacing().item_spacing.x).max(60.0);

            // --- Bottom Section 1, Row 1: [Ollama/OpenAI | Model | Refresh | Think: | Send] ---
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(row1_left_w, row1_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let fmt_label = self.config.ai.api_format.label();
                        let prev_fmt = self.config.ai.api_format;
                        egui::ComboBox::from_id_source("ai_chat_endpoint_format")
                            .selected_text(fmt_label)
                            .width(64.0)
                            .show_ui(ui, |ui| {
                                for fmt in crate::config::AiApiFormat::ALL {
                                    if ui
                                        .selectable_value(
                                            &mut self.config.ai.api_format,
                                            fmt,
                                            fmt.label(),
                                        )
                                        .changed()
                                        && self.config.ai.api_format != prev_fmt
                                    {
                                        self.chat.available_models.clear();
                                        self.chat.models_error = None;
                                        config_changed = true;
                                    }
                                }
                            })
                            .response
                            .on_hover_text(crate::config::AiApiFormat::COMPARISON_TOOLTIP);

                        // Lay out trailing controls right-to-left so the model selector fills
                        // the exact remaining width as the panel is resized (no fixed cap).
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let mut mode = ThinkMode::from_config(
                                self.config.ai.think,
                                &self.config.ai.think_effort,
                            );
                            egui::ComboBox::from_id_source("ai_chat_think_mode")
                                .selected_text(mode.label())
                                .width(58.0)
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
                            ui.label(egui::RichText::new("Think:").color(palette.muted))
                                .on_hover_text(
                                    "Enable reasoning/thinking mode and choose effort level (Ollama think / OpenAI reasoning_effort).",
                                );

                            let models_path = self.config.ai.api_format.models_path_hint();
                            let fmt_label = self.config.ai.api_format.label();
                            if self.chat.models_loading {
                                ui.add_sized(
                                    egui::vec2(24.0, 20.0),
                                    egui::Spinner::new().size(15.0),
                                )
                                .on_hover_text(format!(
                                    "Loading models from {} ({})...",
                                    fmt_label, models_path
                                ));
                            } else if ui
                                .add_sized(egui::vec2(24.0, 20.0), egui::Button::new("🔄"))
                                .on_hover_text(format!(
                                    "Refresh available models from {} ({})",
                                    fmt_label, models_path
                                ))
                                .clicked()
                            {
                                refresh_models(
                                    &mut self.chat,
                                    self.config.ai.clone(),
                                    self.tx_ai.clone(),
                                    ui.ctx().clone(),
                                );
                            }

                            let model_w = (ui.available_width() - 2.0).max(60.0);
                            let current_model = self.config.ai.model.clone();
                            egui::ComboBox::from_id_source("ai_chat_model_select")
                                .selected_text(if current_model.is_empty() {
                                    "Model..."
                                } else {
                                    &current_model
                                })
                                .width(model_w)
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
                        });
                    },
                );

                if crate::ui::theme::controls::chamfered_cta_button(
                    ui,
                    palette.citadel.as_ref(),
                    "Send",
                    egui::vec2(send_w, row1_h),
                    can_send,
                )
                .clicked()
                {
                    send_clicked = true;
                }
            });

            if let Some(ref err) = self.chat.models_error {
                ui.add_space(4.0);
                let row_w = ui.available_width();
                ui.allocate_ui_with_layout(
                    egui::vec2(row_w, 0.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        if ui
                            .small_button("×")
                            .on_hover_text("Dismiss error message")
                            .clicked()
                        {
                            clear_models_error = true;
                        }
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("Model list: {}", err))
                                    .color(palette.err),
                            )
                            .truncate(true),
                        )
                        .on_hover_text(err);
                    },
                );
            }

            // --- Bottom Section 2: Compact full-width Footer Strip [PMM % | Clear | Tools | Memory] ---
            ui.add_space(4.0);
            if let Some(c) = palette.citadel {
                crate::ui::theme::chat::paint_footer_strip_divider(ui, &c);
            }
            let mut open_memory_path: Option<std::path::PathBuf> = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let has_ws = !self.config.build.working_directory.trim().is_empty();
                let usage = self.chat.context_usage(
                    &self.config.ai,
                    self.focused_editor_refs().0.is_some(),
                    has_ws,
                );
                let pmm_fg = if self.chat.is_compressing {
                    palette.info
                } else if usage.usage_pct >= AUTO_COMPRESS_PCT as f32 {
                    palette.warn
                } else if self.chat.memory.compressed_summary().is_some() {
                    palette.succ
                } else if self.chat.memory.is_empty() {
                    palette.muted
                } else {
                    palette.info
                };
                let pmm_label = if self.chat.is_compressing {
                    "PMM: compacting...".to_string()
                } else if self.chat.memory.compressed_summary().is_some() {
                    format!(
                        "PMM: {}* · {:.0}%",
                        self.chat.memory.len(),
                        usage.usage_pct
                    )
                } else {
                    format!("PMM: {} · {:.0}%", self.chat.memory.len(), usage.usage_pct)
                };
                let pmm_resp = ui
                    .add(
                        egui::Button::new(egui::RichText::new(pmm_label).color(pmm_fg)).small(),
                    )
                    .on_hover_text(format!(
                        "Estimated context: {:.1}% of {} tokens (auto-compact at {}%).\n\
                         Click to open Context & Compression details (* = compressed summary active).",
                        usage.usage_pct,
                        crate::ai::pmm::memory::format_tokens(usage.limit_tokens),
                        AUTO_COMPRESS_PCT,
                    ));
                if pmm_resp.clicked() {
                    self.chat.show_context_window = !self.chat.show_context_window;
                }
                egui::ComboBox::from_id_source("ai_chat_clear_menu")
                    .selected_text("Clear")
                    .width(58.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .button("Clear Chat Only")
                            .on_hover_text(
                                "Clear the current chat timeline and in-memory PMM (keeps saved rows in .ccslips/ccslips.db).",
                            )
                            .clicked()
                        {
                            self.clear_chat_with_ui_flags(ui.ctx());
                            self.append_log(
                                "[AI] Cleared chat timeline and session PMM memory",
                            );
                            ui.close_menu();
                        }
                        if ui
                            .button("Clear DB Only")
                            .on_hover_text(
                                "Delete saved PMM rows from .ccslips/ccslips.db (keeps current chat; switching sessions or closing with non-empty PMM saves it again).",
                            )
                            .clicked()
                        {
                            self.clear_pmm_db_logged(ui.ctx(), false);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui
                            .button("Clear All")
                            .on_hover_text(
                                "Clear the chat timeline, in-memory PMM, and saved rows in .ccslips/ccslips.db.",
                            )
                            .clicked()
                        {
                            self.clear_pmm_db_logged(ui.ctx(), true);
                            ui.close_menu();
                        }
                    })
                    .response
                    .on_hover_text(
                        "Clear session chat, persisted .ccslips/ccslips.db, or both",
                    );
                if ui
                    .add(egui::Button::new("Tools").small())
                    .on_hover_text(
                        "Inspect unified AI tools, compact guidelines, and follow-up system prompts",
                    )
                    .clicked()
                {
                    self.show_tools_window = !self.show_tools_window;
                }
                let wd = self.config.build.working_directory.trim();
                let (mem_path, mem_size) = if wd.is_empty() {
                    (None, None)
                } else {
                    let root = std::path::Path::new(wd);
                    (
                        Some(crate::ai::tools::memory::agent_memory_path(root)),
                        self.chat.agent_memory_size(root),
                    )
                };
                let has_mem = mem_size.is_some_and(|n| n > 0);
                let mem_tip = match (mem_path.as_ref(), mem_size) {
                    (None, _) => "No workspace directory configured.".to_string(),
                    (Some(_), Some(bytes)) if bytes > 0 => format!(
                        "Toggle .ccslips/AGENT_MEMORY.md ({} / {}) in General Panel Markdown preview (click Edit to modify).\nLoaded only when the agent calls the memory tool.",
                        crate::utils::format_bytes(
                            usize::try_from(bytes).unwrap_or(usize::MAX)
                        ),
                        crate::utils::format_bytes(self.config.ai.memory_max_bytes),
                    ),
                    (Some(_), _) => {
                        "No saved agent memory yet (.ccslips/AGENT_MEMORY.md).\nCreated when the main agent calls the memory tool."
                            .to_string()
                    }
                };
                let mem_resp = ui
                    .add_enabled(has_mem, egui::Button::new("Memory").small())
                    .on_hover_text(&mem_tip)
                    .on_disabled_hover_text(&mem_tip);
                if mem_resp.clicked() {
                    open_memory_path = mem_path;
                }
                if ui
                    .add(egui::Button::new("Notes").small())
                    .on_hover_text(
                        "Open Subagent Notes status window (Persistent & Session tasks, #files, size, Pin/Remove).",
                    )
                    .clicked()
                {
                    self.chat.show_notes_window = !self.chat.show_notes_window;
                }
            });
            if let Some(path) = open_memory_path {
                self.toggle_markdown_in_general(path);
            }
            if let Some(note_path) = ui
                .ctx()
                .data_mut(|d| d.remove_temp::<std::path::PathBuf>(egui::Id::new("ccslips_open_subagent_note")))
            {
                self.toggle_markdown_in_general(note_path);
            }
        });

        if clear_models_error {
            self.chat.models_error = None;
        }
        if config_changed {
            self.save_config();
        }
        send_clicked
    }

    /// Clears chat timeline, PMM memory, ephemeral session sub-agent notes, and UI toggle flags.
    pub(crate) fn clear_chat_with_ui_flags_mode(
        &mut self,
        ctx: &egui::Context,
        cancel_summaries: bool,
        prune_notes: bool,
    ) {
        let ids = self.chat.collect_ui_toggle_ids();
        self.chat.clear_chat_state(cancel_summaries);
        self.chat.session_confirm_delete = None;
        if cancel_summaries {
            self.chat.session_summary_error = None;
        }
        if prune_notes {
            self.chat.sync_active_session_from_memory(true);
            let sid = self.chat.active_session.id.clone();
            if let Some(canon_root) = self.canonical_workspace_root() {
                let _ = crate::ai::subagent_notes::prune_session_tasks(&canon_root, &sid);
            }
        }
        ctx.data_mut(|d| {
            for id in ids {
                d.remove_temp::<bool>(id);
            }
        });
    }

    fn clear_chat_with_ui_flags(&mut self, ctx: &egui::Context) {
        self.clear_chat_with_ui_flags_mode(ctx, true, true);
    }

    /// Deletes saved PMM rows from `.ccslips/ccslips.db`, optionally clearing session chat too.
    fn clear_pmm_db_logged(&mut self, ctx: &egui::Context, clear_session: bool) {
        if clear_session {
            self.clear_chat_with_ui_flags(ctx);
        }
        let sid = self.chat.active_session.id.clone();
        let db = std::path::Path::new(crate::DB_PATH);
        match crate::ai::pmm::db::clear_pmm_for_session(db, &sid) {
            Ok(deleted) if clear_session => {
                let _ = crate::ai::sessions::reset_session_stats_if_exists(db, &sid);
                self.append_log(&format!(
                    "[AI] Cleared chat and deleted {} PMM message(s) from {}",
                    deleted,
                    crate::DB_PATH
                ));
            }
            Ok(deleted) => self.append_log(&format!(
                "[AI] Deleted {} saved PMM message(s) from {}",
                deleted,
                crate::DB_PATH
            )),
            Err(err) if clear_session => self.append_log(&format!(
                "[AI] Cleared chat, but failed to clear PMM DB: {}",
                err
            )),
            Err(err) => self.append_log(&format!("[AI] Failed to clear PMM DB: {}", err)),
        }
    }

    /// Renders the dismissible selection pill, crimson chamfered quick-action chips
    /// (`Grammar`, `Compress`), and fortified gold-framed prompt box with live status ribbon.
    /// Returns `true` when the user presses `Enter` (without `Shift`) while focused.
    fn render_chat_composer(
        &mut self,
        ui: &mut egui::Ui,
        attached_sel: Option<&SelectionContext>,
        palette: &UiPalette,
    ) -> bool {
        ui.add_space(4.0);

        let pending_count = self.chat.pending_count();
        let pending_label = if pending_count > 0 {
            format!("PENDING ({})", pending_count)
        } else {
            String::new()
        };
        let badge = palette.citadel.map(|c| {
            if pending_count > 0 {
                (pending_label.as_str(), c.accent_warm)
            } else if self.chat.is_generating {
                ("STREAMING...", c.decor_blue_accent)
            } else if attached_sel.is_some() {
                (
                    "SELECTION ATTACHED",
                    if c.is_dark {
                        c.line_gold_bright
                    } else {
                        c.accent_warm
                    },
                )
            } else {
                ("READY", c.accent_success)
            }
        });

        if let Some(sel) = attached_sel {
            let char_count = sel.text.chars().count();
            egui::Frame::none()
                .fill(ui.visuals().faint_bg_color)
                .rounding(4.0)
                .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "📎 {} ({} chars)",
                                sel.line_label(),
                                char_count
                            ))
                            .color(palette.info),
                        );
                        if ui
                            .small_button("×")
                            .on_hover_text("Detach selection from next Chat message")
                            .clicked()
                        {
                            self.chat.dismissed_selection = Some((sel.start_idx, sel.end_idx));
                        }
                    });
                });
            ui.add_space(2.0);
        }

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for tool in chip_tools() {
                let has_focused_file = self.focused_editor_refs().0.is_some();
                let can_run =
                    !tool.requires_selection || attached_sel.is_some() || has_focused_file;
                let resp = crate::ui::theme::chat::crimson_chip_button(
                    ui,
                    tool.label,
                    can_run,
                    palette.citadel.as_ref(),
                )
                .on_hover_text(tool.tooltip);
                if resp.clicked() {
                    let user_note = std::mem::take(&mut self.chat.input);
                    let target_sel = attached_sel
                        .cloned()
                        .or_else(|| self.cursor_paragraph_context());
                    let doc_ctx = self.active_document_context(target_sel.as_ref());
                    let ws_ctx = self.ai_workspace_context();
                    run_tool(
                        &mut self.chat,
                        tool,
                        self.config.ai.clone(),
                        user_note,
                        target_sel,
                        doc_ctx,
                        ws_ctx,
                        self.tx_ai.clone(),
                        ui.ctx().clone(),
                    );
                }
            }

            let can_compress =
                !self.chat.is_compressing && !self.chat.memory.uncompressed_messages().is_empty();
            let comp_label = if self.chat.is_compressing {
                "Compressing..."
            } else {
                "Compress"
            };
            if crate::ui::theme::chat::crimson_chip_button(
                ui,
                comp_label,
                can_compress,
                palette.citadel.as_ref(),
            )
            .on_hover_text(
                "Hybrid compress all current PMM messages into one summary checkpoint (original chat & DB remain intact)",
            )
            .clicked()
            {
                compress_pmm_memory(
                    &mut self.chat,
                    self.config.ai.clone(),
                    self.tx_ai.clone(),
                    ui.ctx().clone(),
                );
            }

            let note_toggle_label = if self.chat.force_subagent_notes {
                "Subagent Note: ON"
            } else {
                "Subagent Note"
            };
            let note_resp = crate::ui::theme::chat::crimson_chip_button(
                ui,
                note_toggle_label,
                true,
                palette.citadel.as_ref(),
            )
            .on_hover_text(
                "Force sub-agent outputs into summary-only note manifests regardless of size (main agent calls read_subagent_note for details). When off, small outputs <= ai.subagent_note_inline_max_bytes pass inline.",
            );
            if note_resp.clicked() {
                self.chat.force_subagent_notes = !self.chat.force_subagent_notes;
            }

            if let (Some(c), Some((badge_text, badge_color))) = (palette.citadel, badge) {
                crate::ui::theme::chat::paint_composer_status_trace(
                    ui,
                    badge_text,
                    badge_color,
                    &c,
                );
            }
        });

        ui.add_space(4.0);

        let mut enter_send = false;
        let bg_slot = palette.citadel.map(|_| ui.painter().add(egui::Shape::Noop));
        let box_margin = match palette.citadel {
            Some(c) if c.is_dark => egui::Margin {
                left: 8.0,
                right: 8.0,
                top: 15.0,
                bottom: 8.0,
            },
            Some(_) => egui::Margin::same(8.0),
            None => egui::Margin::ZERO,
        };
        let box_resp = egui::Frame::none()
            .inner_margin(box_margin)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_source("ai_chat_input_scroll")
                    .max_height(72.0)
                    .show(ui, |ui| {
                        let edit = egui::TextEdit::multiline(&mut self.chat.input)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .frame(palette.citadel.is_none())
                            .hint_text(if attached_sel.is_some() {
                                "Ask about selection... (Enter to send)"
                            } else {
                                "Ask a question... (Enter to send)"
                            });
                        let input_resp = ui.add(edit);
                        if input_resp.has_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift)
                        {
                            enter_send = true;
                        }
                    });
            })
            .response;
        if let (Some(c), Some(slot), Some((badge_text, badge_color))) =
            (palette.citadel, bg_slot, badge)
        {
            crate::ui::theme::chat::paint_composer_frame(
                ui.painter(),
                slot,
                box_resp.rect,
                badge_text,
                badge_color,
                &c,
            );
        }
        enter_send
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_chat_controls_width_stays_stable_under_citadel() {
        let ctx = egui::Context::default();
        let citadel = crate::ui::theme::ResolvedCitadel::from_config(
            &crate::config::CitadelTheme::gilded_bastion(),
        );
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 900.0),
            )),
            ..Default::default()
        };

        let mut panel_w = 320.0_f32;
        let mut widths = Vec::new();
        for _ in 0..20 {
            let mut is_open = true;
            let _ = ctx.run(raw.clone(), |ctx| {
                let _ = crate::ui::panels::render_collapsible_side_panel(
                    ctx,
                    "test_ai_chat_panel",
                    crate::ui::panels::PanelSide::Right,
                    "",
                    &mut is_open,
                    &mut panel_w,
                    200.0,
                    &[],
                    Some(&citadel),
                    false,
                    |_| {},
                    |ui| {
                        let available = ui.available_width().max(120.0);
                        egui::Frame::none()
                            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                            .show(ui, |ui| {
                                let inner_w = (available - 18.0).max(100.0);
                                ui.set_width(inner_w);
                                ui.set_max_width(inner_w);
                                let palette = crate::ui::theme::UiPalette {
                                    body: citadel.text_primary,
                                    muted: citadel.text_secondary,
                                    user_bubble_bg: citadel.chat_user_bg,
                                    user_bubble_border: citadel.decor_blue_line,
                                    assistant_bg: citadel.chat_assistant_bg,
                                    assistant_border: citadel.line_gold_dim,
                                    panel_bg: citadel.sidebar_grad[0],
                                    subtle_bg: citadel.input_bg,
                                    err: citadel.button_primary_grad[0],
                                    succ: citadel.accent_success,
                                    info: citadel.decor_blue_accent,
                                    warn: citadel.line_gold_bright,
                                    citadel: Some(citadel),
                                };
                                let send_btn_pad = ui.spacing().button_padding.x * 2.0;
                                let send_font = egui::TextStyle::Button.resolve(ui.style());
                                let send_text_w = ui.fonts(|f| {
                                    f.layout_no_wrap("Send".to_string(), send_font, palette.body)
                                        .size()
                                        .x
                                });
                                let send_w = 52.0_f32.max((send_text_w + send_btn_pad).ceil());
                                let left_w =
                                    (inner_w - send_w - ui.spacing().item_spacing.x).max(60.0);
                                ui.horizontal(|ui| {
                                    ui.allocate_ui(egui::vec2(left_w, 44.0), |ui| {
                                        ui.label("controls");
                                    });
                                    let _ = crate::ui::theme::controls::chamfered_cta_button(
                                        ui,
                                        palette.citadel.as_ref(),
                                        "Send",
                                        egui::vec2(send_w, 44.0),
                                        true,
                                    );
                                });
                            });
                    },
                );
            });
            widths.push(panel_w);
        }

        let w2 = widths[2];
        let w_last = *widths.last().unwrap();
        assert!(
            (w_last - w2).abs() < 0.5 && (w_last - 320.0).abs() < 1.0,
            "AI chat panel width drifted under Citadel: w2={w2}, w_last={w_last}, all={widths:?}"
        );
    }
}
