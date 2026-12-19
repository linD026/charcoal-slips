//! Right-panel `🧠 AI Index` tab rendering grammar-check cards with shared LCS word diffs.

use crate::CCslipsApp;
use crate::config::parse_hex;
use crate::text_diff::build_diff_layout_job;
use eframe::egui;

impl CCslipsApp {
    /// Renders the `🧠 AI Index` tab inside the collapsible right panel.
    pub fn render_ai_index_tab(&mut self, ui: &mut egui::Ui) {
        let mut trigger_jump = None;
        let term_theme = &self.config.ui.active_theme().terminal;
        let (c_err, c_succ, c_info) = (
            parse_hex(&term_theme.error),
            parse_hex(&term_theme.success),
            parse_hex(&term_theme.info),
        );

        egui::ScrollArea::vertical().show(ui, |ui| {
            for entry in &self.index_entries {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        if ui.button("⮐ Jump to Selection").clicked() {
                            trigger_jump =
                                Some((entry.file_path.clone(), entry.start_idx, entry.end_idx));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(entry.timestamp.format("%H:%M:%S").to_string())
                                    .weak(),
                            );
                        });
                    });

                    ui.separator();

                    let preview = if entry.selected_text.len() > 80 {
                        format!("\"{}...\"", &entry.selected_text[..80])
                    } else {
                        format!("\"{}\"", entry.selected_text)
                    };
                    ui.label(egui::RichText::new("Original Text:").small().color(c_info));
                    ui.label(egui::RichText::new(preview).weak().italics());
                    ui.add_space(8.0);

                    let summary = &entry.ai_summary;
                    let split_marker = if summary.contains("**Improved Text:**") {
                        Some("**Improved Text:**")
                    } else if summary.contains("Improved Text:") {
                        Some("Improved Text:")
                    } else {
                        None
                    };

                    if let Some(marker) = split_marker {
                        let parts: Vec<&str> = summary.split(marker).collect();
                        let errors_part = parts[0].trim();
                        let improved_part = parts.get(1).unwrap_or(&"").trim();

                        let clean_errors = errors_part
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

                                let cleaned_line =
                                    line.trim_start_matches('-').trim_start_matches('*').trim();
                                if let Some((title, context)) = cleaned_line.split_once(':') {
                                    let clean_title = title.replace("**", "").trim().to_string();
                                    let clean_context =
                                        context.replace("**", "").trim().to_string();

                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        ui.label(
                                            egui::RichText::new(format!("{}.", err_idx))
                                                .strong()
                                                .color(c_err),
                                        );
                                        ui.label(
                                            egui::RichText::new(format!("{}:", clean_title))
                                                .strong(),
                                        );
                                        ui.label(clean_context);
                                    });
                                } else {
                                    let clean_line = cleaned_line.replace("**", "");
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        ui.label(
                                            egui::RichText::new(format!("{}.", err_idx))
                                                .strong()
                                                .color(c_err),
                                        );
                                        ui.label(clean_line);
                                    });
                                }
                                err_idx += 1;
                            }
                            ui.add_space(8.0);
                        }

                        if !improved_part.is_empty() {
                            ui.label(
                                egui::RichText::new("Improved Text (Diff):")
                                    .strong()
                                    .color(c_succ),
                            );

                            let font_id = egui::FontId::proportional(self.config.editor.font_size);
                            let default_color = ui.visuals().text_color();
                            let job = build_diff_layout_job(
                                &entry.selected_text,
                                improved_part,
                                font_id,
                                default_color,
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
                        ui.label(egui::RichText::new("AI Response:").strong().color(c_info));
                        ui.label(summary);
                    }
                });
            }
        });

        if let Some((path, start, end)) = trigger_jump {
            self.open_file(path, true);
            self.jump_request = Some((start, end));
        }
    }
}
