//! Editor `TextEdit` hover preview cards restricted to symbol definitions (e.g., `\label`,
//! `\newcommand`), formatted as a structured header + aligned reference table (`N refs`).

use crate::CCslipsApp;
use crate::autocomplete::latex_index::SymbolKind;
use eframe::egui;
use std::path::Path;

impl CCslipsApp {
    /// Renders pointer hover preview cards on definition tokens (e.g., `\label{...}`) showing
    /// numbered references across the workspace without altering `TextEdit` cursor indices.
    pub fn render_editor_intelligence_overlays(
        &self,
        ui: &mut egui::Ui,
        output: &egui::text_edit::TextEditOutput,
    ) {
        let Some(current_file) = self.current_file.as_deref() else {
            return;
        };

        self.render_definition_hover_card(ui, output, current_file);
    }

    fn render_definition_hover_card(
        &self,
        ui: &mut egui::Ui,
        output: &egui::text_edit::TextEditOutput,
        current_file: &Path,
    ) {
        if self.active_menu.is_some() || output.response.changed() || !output.response.hovered() {
            return;
        }
        let Some(hover_pos) = output.response.hover_pos() else {
            return;
        };
        let Some(file_data) = self.workspace_intel.latex_index.per_file.get(current_file) else {
            return;
        };
        if !file_data.has_definitions {
            return;
        }

        let rel_pos = hover_pos - output.galley_pos;
        let ccursor = output.galley.cursor_from_pos(rel_pos);
        let char_idx = ccursor.ccursor.index;

        let Some(tok) = self
            .workspace_intel
            .latex_index
            .token_at_char(current_file, char_idx)
        else {
            return;
        };

        if !tok.is_definition || !matches!(tok.kind, SymbolKind::Label | SymbolKind::Macro) {
            return;
        }

        let refs = self
            .workspace_intel
            .latex_index
            .ref_locations(tok.kind, &tok.key);
        let working_dir = Path::new(&self.config.build.working_directory);
        let symbol_header = match tok.kind {
            SymbolKind::Label => format!("\\label{{{}}}", tok.key),
            SymbolKind::Macro => format!("\\{}", tok.key),
            _ => tok.key.clone(),
        };
        let accent = egui::Color32::from_rgb(130, 185, 255);

        egui::show_tooltip_at_pointer(ui.ctx(), egui::Id::new("latex_hover_card"), |ui| {
            ui.set_min_width(280.0);
            ui.set_max_width(520.0);

            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&symbol_header).monospace().strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.colored_label(
                        accent,
                        egui::RichText::new(format!("{} refs", refs.len())).strong(),
                    );
                });
            });

            if refs.is_empty() {
                ui.separator();
                ui.weak("No references in workspace.");
                return;
            }

            ui.separator();
            egui::Grid::new("def_hover_refs_grid")
                .num_columns(3)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    for (idx, r) in refs.iter().take(15).enumerate() {
                        let rel = r.file.strip_prefix(working_dir).unwrap_or(&r.file);
                        ui.weak(format!("{}.", idx + 1));
                        ui.colored_label(
                            accent,
                            egui::RichText::new(format!("{}:{}", rel.display(), r.line))
                                .monospace(),
                        );
                        ui.add(egui::Label::new(&r.snippet).wrap(true));
                        ui.end_row();
                    }
                });

            if refs.len() > 15 {
                ui.add_space(4.0);
                ui.weak(format!("… and {} more", refs.len() - 15));
            }
        });
    }
}
