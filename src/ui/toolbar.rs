//! Unified global top toolbar.
//!
//! Consolidates file management, async build controls, appearance/UI zoom,
//! AI indexing, PDF navigation/zoom/search/SyncTeX, and Help into a single
//! full-width `TopBottomPanel` with `❓ Help` always anchored last on the right.

use crate::ai::chat::run_tool;
use crate::ai::tools::grammar::GRAMMAR_TOOL;
use crate::config::parse_hex;
use crate::fileops::FileOperation;
use crate::pdf::BuildStatus;
use crate::shortcuts::AppAction;
use crate::ui::panels::active_target_dir;
use crate::ui::theme::{
    ConstellationGradient, UiPalette, chamfered_cta_button, paint_constellation_field,
    paint_horizontal_3stop_gradient,
};
use crate::{CCslipsApp, RightTab};
use eframe::egui;
use std::collections::HashSet;

const PDF_ZOOM_PRESETS: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

impl CCslipsApp {
    /// Renders the full-width global toolbar across the top of the window.
    pub fn render_global_toolbar(&mut self, ctx: &egui::Context) {
        let editor_id = egui::Id::new("latex_editor");
        let palette = UiPalette::from_app(self);

        let bar_frame = if palette.citadel.is_some() {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(8.0, 4.0))
        } else {
            egui::Frame::side_top_panel(&ctx.style())
        };

        egui::TopBottomPanel::top("global_toolbar")
            .frame(bar_frame)
            .show(ctx, |ui| {
                if let Some(c) = palette.citadel {
                    let rect = ui.max_rect().expand2(egui::vec2(8.0, 4.0));
                    paint_horizontal_3stop_gradient(
                        ui.painter(),
                        rect,
                        c.toolbar_grad[0],
                        c.toolbar_grad[1],
                        c.toolbar_grad[2],
                    );
                    ui.painter().line_segment(
                        [rect.left_top(), rect.right_top()],
                        egui::Stroke::new(1.0, c.line_gold_dim),
                    );
                    ui.painter().line_segment(
                        [rect.left_bottom(), rect.right_bottom()],
                        egui::Stroke::new(1.0, c.line_gold_dim),
                    );
                    paint_constellation_field(
                        ui.painter(),
                        rect,
                        c.decor_blue_line,
                        c.decor_blue_accent,
                        c.constellation_opacity,
                        0x544F_4F4C_4241_5201,
                        ConstellationGradient::LeftToRight,
                        28,
                    );
                }
                ui.add_space(1.0);
                ui.horizontal(|ui| {
                    let mut settings_btn = egui::Button::new("⚙ Settings");
                    if self.settings_state.is_open
                        && let Some(c) = palette.citadel
                    {
                        settings_btn = settings_btn
                            .fill(c.keep_modal_grad[0])
                            .stroke(egui::Stroke::new(1.0, c.line_gold_primary));
                    } else if self.settings_state.is_open {
                        settings_btn = settings_btn.selected(true);
                    }
                    if ui
                        .add(settings_btn)
                        .on_hover_text("Open Settings to load or edit configuration")
                        .clicked()
                    {
                        if self.settings_state.is_open {
                            self.settings_state.is_open = false;
                        } else {
                            self.settings_state
                                .open_from(&self.config, &self.config_path);
                        }
                    }
                    ui.separator();

                    self.render_toolbar_file_actions(ui);
                    ui.separator();

                    self.render_toolbar_build_controls(ui, &palette);
                    ui.separator();

                    self.render_toolbar_appearance_controls(ui);
                    ui.separator();

                    self.render_toolbar_ai_action(ui, editor_id);
                    ui.separator();

                    self.render_toolbar_pdf_controls(ui);

                    // Always keep `❓ Help` as the final, right-aligned item on the toolbar.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("❓ Help").clicked() {
                            self.show_help_window = !self.show_help_window;
                        }
                    });
                });
                ui.add_space(1.0);
            });
    }

    fn render_toolbar_file_actions(&mut self, ui: &mut egui::Ui) {
        let target_dir = active_target_dir(
            self.current_file.as_ref(),
            &self.config.build.working_directory,
        );

        if ui
            .button("📄+")
            .on_hover_text("New File in Current Dir")
            .clicked()
        {
            self.active_file_op = FileOperation::CreateFile(target_dir.clone());
            self.file_op_input.clear();
        }
        if ui
            .button("📁+")
            .on_hover_text("New Folder in Current Dir")
            .clicked()
        {
            self.active_file_op = FileOperation::CreateDir(target_dir);
            self.file_op_input.clear();
        }
        if ui.button("🗑").on_hover_text("Delete Items").clicked() {
            self.active_file_op = FileOperation::Delete(HashSet::new());
        }
    }

    fn render_toolbar_build_controls(&mut self, ui: &mut egui::Ui, palette: &UiPalette) {
        let compiling = self.pdf_state.build_status == BuildStatus::Compiling;
        if chamfered_cta_button(ui, palette, "Build", egui::vec2(64.0, 22.0), !compiling)
            .on_hover_text("Auto-save and run build command")
            .clicked()
        {
            self.execute_build(ui.ctx());
        }

        match &self.pdf_state.build_status {
            BuildStatus::Idle => {}
            BuildStatus::Compiling => {
                ui.spinner();
                ui.label("Compiling...");
            }
            BuildStatus::Success => {
                ui.label(egui::RichText::new("✅ Built").color(palette.succ));
            }
            BuildStatus::Failed(_) => {
                if ui
                    .button(egui::RichText::new("❌ Failed").color(palette.err))
                    .on_hover_text("Open Terminal logs")
                    .clicked()
                {
                    self.config.ui.show_right_panel = true;
                    self.active_right_tab = RightTab::Terminal;
                }
            }
        }
    }

    fn render_toolbar_appearance_controls(&mut self, ui: &mut egui::Ui) {
        let active_name = self.config.ui.active_theme_name().to_string();
        let theme_label = if self.config.ui.dark_mode {
            if active_name.contains("Gilded Bastion") {
                "🌙 Bastion".to_string()
            } else {
                format!("🌙 {}", active_name)
            }
        } else {
            format!("☀ {}", active_name)
        };
        if ui
            .button(theme_label)
            .on_hover_text(format!("Active theme: {} (click to switch)", active_name))
            .clicked()
        {
            self.config.ui.dark_mode = !self.config.ui.dark_mode;
            self.save_config();
        }
        ui.separator();

        if ui.button("🔍-").on_hover_text("Zoom Out UI").clicked() {
            self.config.ui.zoom_factor = (self.config.ui.zoom_factor - 0.1).clamp(0.5, 3.0);
        }
        if ui.button("🔍+").on_hover_text("Zoom In UI").clicked() {
            self.config.ui.zoom_factor = (self.config.ui.zoom_factor + 0.1).clamp(0.5, 3.0);
        }
    }

    fn render_toolbar_ai_action(&mut self, ui: &mut egui::Ui, _editor_id: egui::Id) {
        let (focused_path, focused_editor) = self.focused_editor_refs();
        let (sel_start, sel_end) = focused_editor.selection_bounds();
        let current_selection = (sel_start < sel_end).then_some((sel_start, sel_end));
        let path_owned = focused_path.map(std::path::Path::to_path_buf);
        let ai_triggered = self.shortcuts.check_action(ui.ctx(), AppAction::SendToAi);

        let (Some((start, end)), Some(path)) = (current_selection, path_owned.as_deref()) else {
            let hint = if current_selection.is_some() {
                "Save file first to use AI"
            } else {
                "Highlight text to index..."
            };
            ui.add_enabled(false, egui::Button::new(hint));
            return;
        };

        let active_ui = &self.config.ui.active_theme().ui;
        let ai_btn = egui::Button::new(
            egui::RichText::new("💬 Grammar Check (Ctrl+I)")
                .color(parse_hex(&active_ui.ai_button_text)),
        )
        .fill(parse_hex(&active_ui.ai_button_bg));

        if ui.add(ai_btn).clicked() || ai_triggered {
            let Some(sel_ctx) = self.selection_context_for_span(path, start, end) else {
                return;
            };
            let selected_str = sel_ctx.text.clone();
            let doc_ctx = self.active_document_context(Some(&sel_ctx));
            let ws_ctx = self.ai_workspace_context();
            run_tool(
                &mut self.chat,
                &GRAMMAR_TOOL,
                self.config.ai.clone(),
                String::new(),
                Some(sel_ctx),
                doc_ctx,
                ws_ctx,
                self.tx_ai.clone(),
                ui.ctx().clone(),
            );
            self.config.ui.show_right_panel = true;
            self.active_right_tab = RightTab::Chat;

            let clean_str = selected_str.replace('\n', " ");
            let preview = crate::text_diff::truncate_chars(&clean_str, 50);
            self.append_log(&format!(
                "[AI] 📡 Running Grammar action (stateless): \"{}\"",
                preview
            ));
        }
    }

    fn render_toolbar_pdf_controls(&mut self, ui: &mut egui::Ui) {
        let page_count = self.pdf_state.page_sizes.len();
        let has_doc = page_count > 0;

        if ui
            .add_enabled(
                has_doc && self.pdf_state.current_page > 0,
                egui::Button::new("<"),
            )
            .on_hover_text("Previous PDF Page")
            .clicked()
        {
            let target = self.pdf_state.current_page.saturating_sub(1);
            self.pdf_state.scroll_to_target = Some((target, None));
        }

        let page_resp = ui.add_enabled(
            has_doc,
            egui::TextEdit::singleline(&mut self.pdf_state.page_input_buf).desired_width(30.0),
        );
        if page_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if let Ok(p) = self.pdf_state.page_input_buf.trim().parse::<usize>()
                && p >= 1
                && p <= page_count
            {
                self.pdf_state.scroll_to_target = Some((p - 1, None));
            }
            self.pdf_state.page_input_buf = (self.pdf_state.current_page + 1).to_string();
        }
        ui.label(format!("/ {}", page_count));

        if ui
            .add_enabled(
                has_doc && self.pdf_state.current_page + 1 < page_count,
                egui::Button::new(">"),
            )
            .on_hover_text("Next PDF Page")
            .clicked()
        {
            let target = (self.pdf_state.current_page + 1).min(page_count.saturating_sub(1));
            self.pdf_state.scroll_to_target = Some((target, None));
        }

        ui.separator();

        if ui
            .add_enabled(has_doc, egui::Button::new("-"))
            .on_hover_text("Zoom Out PDF")
            .clicked()
        {
            let z = (self.pdf_state.zoom / 1.15).clamp(0.25, 5.0);
            self.pdf_state.request_zoom_change(z);
        }

        let zoom_pct = (self.pdf_state.zoom * 100.0).round() as u32;
        ui.add_enabled_ui(has_doc, |ui| {
            egui::ComboBox::from_id_source("pdf_zoom_combo")
                .selected_text(format!("{}%", zoom_pct))
                .width(64.0)
                .show_ui(ui, |ui| {
                    for preset in PDF_ZOOM_PRESETS {
                        let label = format!("{}%", (preset * 100.0) as u32);
                        let selected = (self.pdf_state.zoom - preset).abs() < 0.02;
                        if ui.selectable_label(selected, label).clicked() {
                            self.pdf_state.request_zoom_change(preset);
                        }
                    }
                });
        });

        if ui
            .add_enabled(has_doc, egui::Button::new("+"))
            .on_hover_text("Zoom In PDF")
            .clicked()
        {
            let z = (self.pdf_state.zoom * 1.15).clamp(0.25, 5.0);
            self.pdf_state.request_zoom_change(z);
        }

        ui.separator();

        if ui
            .add_enabled(
                has_doc,
                egui::SelectableLabel::new(self.pdf_state.search_open, "🔍"),
            )
            .on_hover_text("Search in PDF (Ctrl+F while hovering PDF)")
            .clicked()
        {
            self.config.ui.show_general_panel = true;
            self.general_panel.active_idx = 0;
            self.pdf_state.search_open = !self.pdf_state.search_open;
            if self.pdf_state.search_open {
                self.pdf_state.focus_search_input = true;
            } else {
                self.pdf_state.metadata_cache.search_matches.clear();
            }
        }

        if ui.button("🔄").on_hover_text("Reload Built PDF").clicked() {
            self.reload_built_pdf(ui.ctx());
        }

        if ui
            .add_enabled(self.pdf_state.doc_path.is_some(), egui::Button::new("Open"))
            .on_hover_text("Open Built PDF Externally")
            .clicked()
            && let Some(ref p) = self.pdf_state.doc_path
        {
            let _ = open::that(p);
        }

        ui.separator();

        let can_swap = self.general_panel.active_editor_tab_idx().is_some();
        if ui
            .add_enabled(can_swap, egui::Button::new("<-> Swap"))
            .on_hover_text("Swap Central editor file with active General Editor tab")
            .clicked()
        {
            self.swap_central_and_general_editor();
        }
    }
}
