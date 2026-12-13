//! Unified global top toolbar.
//!
//! Consolidates file management, async build controls, appearance/UI zoom,
//! AI indexing, PDF navigation/zoom/search/SyncTeX, and Help into a single
//! full-width `TopBottomPanel` with `❓ Help` always anchored last on the right.

use crate::ai::trigger_ai_indexing;
use crate::config::parse_hex;
use crate::fileops::FileOperation;
use crate::pdf::BuildStatus;
use crate::shortcuts::AppAction;
use crate::ui::panel::active_target_dir;
use crate::{CCslipsApp, RightTab};
use eframe::egui;
use std::collections::HashSet;

const PDF_ZOOM_PRESETS: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

impl CCslipsApp {
    /// Renders the full-width global toolbar across the top of the window.
    pub fn render_global_toolbar(&mut self, ctx: &egui::Context) {
        let editor_id = egui::Id::new("latex_editor");

        egui::TopBottomPanel::top("global_toolbar").show(ctx, |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(self.settings_state.is_open, "⚙ Settings")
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

                self.render_toolbar_build_controls(ui);
                ui.separator();

                self.render_toolbar_appearance_controls(ui);
                ui.separator();

                self.render_toolbar_ai_action(ui, editor_id);
                ui.separator();

                self.render_toolbar_pdf_controls(ui, editor_id);

                // Always keep `❓ Help` as the final, right-aligned item on the toolbar.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("❓ Help").clicked() {
                        self.show_help_window = !self.show_help_window;
                    }
                });
            });
            ui.add_space(2.0);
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

    fn render_toolbar_build_controls(&mut self, ui: &mut egui::Ui) {
        let compiling = self.pdf_state.build_status == BuildStatus::Compiling;
        if ui
            .add_enabled(!compiling, egui::Button::new("🚀 Build"))
            .on_hover_text("Auto-save and run build command")
            .clicked()
        {
            self.execute_build(ui.ctx());
        }

        match &self.pdf_state.build_status {
            BuildStatus::Idle => {}
            BuildStatus::Compiling => {
                ui.spinner();
                ui.label(egui::RichText::new("Compiling...").small());
            }
            BuildStatus::Success => {
                ui.label(
                    egui::RichText::new("✅ Built")
                        .color(egui::Color32::from_rgb(100, 200, 120))
                        .small(),
                );
            }
            BuildStatus::Failed(_) => {
                if ui
                    .button(
                        egui::RichText::new("❌ Failed")
                            .color(egui::Color32::from_rgb(240, 100, 100))
                            .small(),
                    )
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
        let theme_icon = if self.config.ui.dark_mode {
            "🌙 Dark"
        } else {
            "☀️ Light"
        };
        if ui.button(theme_icon).clicked() {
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

    fn render_toolbar_ai_action(&mut self, ui: &mut egui::Ui, editor_id: egui::Id) {
        let current_selection = selected_editor_range(ui.ctx(), editor_id);
        let ai_triggered = self.shortcuts.check_action(ui.ctx(), AppAction::SendToAi);

        let (Some((start, end)), Some(path)) = (current_selection, self.current_file.as_ref()) else {
            let hint = if current_selection.is_some() {
                "Save file first to use AI"
            } else {
                "Highlight text to index..."
            };
            ui.add_enabled(false, egui::Button::new(hint));
            return;
        };

        let (ai_bg_hex, ai_fg_hex) = if self.config.ui.dark_mode {
            (
                self.config.ui.dark_theme.ui.ai_button_bg.as_str(),
                self.config.ui.dark_theme.ui.ai_button_text.as_str(),
            )
        } else {
            (
                self.config.ui.light_theme.ui.ai_button_bg.as_str(),
                self.config.ui.light_theme.ui.ai_button_text.as_str(),
            )
        };
        let ai_btn = egui::Button::new(
            egui::RichText::new("🧠 Send to AI (Ctrl+I)").color(parse_hex(ai_fg_hex)),
        )
        .fill(parse_hex(ai_bg_hex));

        if ui.add(ai_btn).clicked() || ai_triggered {
            let selected_str: String = self
                .editor_text
                .chars()
                .skip(start)
                .take(end - start)
                .collect();
            trigger_ai_indexing(
                self.config.ai.clone(),
                path.clone(),
                selected_str.clone(),
                start,
                end,
                self.tx_ai.clone(),
            );
            self.config.ui.show_right_panel = true;
            self.active_right_tab = RightTab::Index;
            self.is_generating = true;

            let clean_str = selected_str.replace('\n', " ");
            let preview = if clean_str.len() > 50 {
                format!("{}...", &clean_str[..50])
            } else {
                clean_str
            };
            self.append_log(&format!(
                "[AI] 📡 Sending request to backend: \"{}\"",
                preview
            ));
        }
    }

    fn render_toolbar_pdf_controls(&mut self, ui: &mut egui::Ui, editor_id: egui::Id) {
        let page_count = self.pdf_state.page_sizes.len();
        let has_doc = page_count > 0;

        if ui
            .add_enabled(has_doc && self.pdf_state.current_page > 0, egui::Button::new("◀"))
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
                egui::Button::new("▶"),
            )
            .on_hover_text("Next PDF Page")
            .clicked()
        {
            let target = (self.pdf_state.current_page + 1).min(page_count.saturating_sub(1));
            self.pdf_state.scroll_to_target = Some((target, None));
        }

        ui.separator();

        if ui
            .add_enabled(has_doc, egui::Button::new("−"))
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
            .add_enabled(has_doc, egui::SelectableLabel::new(self.pdf_state.search_open, "🔍"))
            .on_hover_text("Search in PDF (Ctrl+F while hovering PDF)")
            .clicked()
        {
            self.config.ui.show_pdf_panel = true;
            self.pdf_state.search_open = !self.pdf_state.search_open;
            if self.pdf_state.search_open {
                self.pdf_state.focus_search_input = true;
            } else {
                self.pdf_state.metadata_cache.search_matches.clear();
            }
        }

        if ui
            .add_enabled(has_doc && self.current_file.is_some(), egui::Button::new("🎯 Sync"))
            .on_hover_text("SyncTeX Forward Search: Editor -> PDF (Ctrl+J)")
            .clicked()
        {
            self.trigger_forward_synctex_from_editor(ui.ctx(), editor_id);
        }

        if ui.button("🔄").on_hover_text("Reload Built PDF").clicked() {
            self.reload_built_pdf(ui.ctx());
        }

        if ui
            .add_enabled(self.pdf_state.doc_path.is_some(), egui::Button::new("↗"))
            .on_hover_text("Open Built PDF Externally")
            .clicked()
            && let Some(ref p) = self.pdf_state.doc_path
        {
            let _ = open::that(p);
        }
    }
}

/// Returns the non-empty `(start, end)` character selection range of `editor_id`, if any.
fn selected_editor_range(ctx: &egui::Context, editor_id: egui::Id) -> Option<(usize, usize)> {
    let state = egui::TextEdit::load_state(ctx, editor_id)?;
    let range = state.cursor.char_range()?;
    let start = range.primary.index.min(range.secondary.index);
    let end = range.primary.index.max(range.secondary.index);
    (start != end).then_some((start, end))
}
