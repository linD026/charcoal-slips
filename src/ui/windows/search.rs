//! Floating workspace Find & Replace window.
//!
//! Displays global search/replace controls, overall searched-file counts,
//! `(Updated X/N)` replacement progress, and clickable per-file match summaries.
//! Backing search/replace execution lives in [`crate::search`].

use crate::CCslipsApp;
use crate::ui::widgets::{cycle_match_index, render_match_navigator};
use eframe::egui;
use std::path::Path;

fn display_rel_path(path: &Path, working_dir: &str) -> String {
    if path.as_os_str().is_empty() {
        return "(unsaved buffer)".to_string();
    }
    path.strip_prefix(working_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string()
}

fn updated_status_color(ui: &egui::Ui, replaced: usize, total: usize) -> egui::Color32 {
    if total > 0 && replaced >= total {
        egui::Color32::from_rgb(80, 200, 120)
    } else if replaced > 0 {
        egui::Color32::from_rgb(245, 185, 65)
    } else {
        ui.visuals().weak_text_color()
    }
}

impl CCslipsApp {
    /// Renders the floating Find & Replace window when `self.search_state.is_active` is true.
    pub fn render_search_window(&mut self, ctx: &egui::Context) {
        if !self.search_state.is_active {
            return;
        }

        let mut is_open = true;
        let mut jump_to_file: Option<std::path::PathBuf> = None;

        let citadel = crate::ui::theme::UiPalette::from_app(self).citadel;
        crate::ui::windows::floating_window(ctx, "🔍 Find & Replace")
            .default_size([470.0, 420.0])
            .min_width(360.0)
            .open(&mut is_open)
            .show(ctx, |ui| {
                crate::ui::theme::windows::with_window_backdrop(ui, citadel.as_ref(), |ui| {
                    crate::ui::theme::windows::modal_section_frame(ui, citadel.as_ref()).show(
                        ui,
                        |ui| {
                            ui.set_width(ui.available_width());
                            // --- Find Input Row ---
                            ui.horizontal(|ui| {
                                ui.label("Find:   ");
                                let find_res = ui.add(
                                    egui::TextEdit::singleline(&mut self.search_state.find_query)
                                        .desired_width(250.0)
                                        .hint_text("Search text..."),
                                );

                                if self.search_state.focus_find {
                                    find_res.request_focus();
                                    self.search_state.focus_find = false;
                                }

                                if find_res.changed() {
                                    self.search_state.query_modified = true;
                                    self.search_state.reset_results();
                                }

                                if find_res.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    if self.search_state.query_modified {
                                        self.perform_search(false, true);
                                    } else if !self.search_state.matches.is_empty() {
                                        self.search_state.has_reached_end = false;
                                        self.search_state.current_match_idx = cycle_match_index(
                                            self.search_state.current_match_idx,
                                            self.search_state.matches.len(),
                                            true,
                                        );
                                        self.jump_to_current_match();
                                    }
                                    find_res.request_focus();
                                }

                                if ui
                                    .add_enabled(
                                        !self.search_state.find_query.is_empty(),
                                        egui::Button::new("Search"),
                                    )
                                    .clicked()
                                {
                                    self.perform_search(false, true);
                                }
                            });

                            // --- Replace Input Row ---
                            ui.horizontal(|ui| {
                                ui.label("Replace:");
                                let replace_res = ui.add(
                                    egui::TextEdit::singleline(
                                        &mut self.search_state.replace_query,
                                    )
                                    .desired_width(250.0)
                                    .hint_text("Replacement text..."),
                                );

                                if self.search_state.focus_replace {
                                    replace_res.request_focus();
                                    self.search_state.focus_replace = false;
                                }

                                let replace_enabled = !self.search_state.query_modified
                                    && !self.search_state.has_reached_end
                                    && !self.search_state.matches.is_empty();
                                if ui
                                    .add_enabled(replace_enabled, egui::Button::new("Replace"))
                                    .clicked()
                                {
                                    self.replace_current_match();
                                }

                                let replace_all_enabled = !self.search_state.query_modified
                                    && !self.search_state.find_query.is_empty()
                                    && !self.search_state.matches.is_empty();
                                if ui
                                    .add_enabled(
                                        replace_all_enabled,
                                        egui::Button::new("Replace All"),
                                    )
                                    .clicked()
                                {
                                    self.replace_all_matches();
                                }
                            });

                            ui.add_space(4.0);

                            // --- Navigation & Scope Controls ---
                            ui.horizontal(|ui| {
                                if let Some(target_idx) = render_match_navigator(
                                    ui,
                                    self.search_state.current_match_idx,
                                    self.search_state.matches.len(),
                                    !self.search_state.query_modified,
                                    self.search_state.has_reached_end,
                                ) {
                                    self.search_state.has_reached_end = false;
                                    self.search_state.current_match_idx = target_idx;
                                    self.jump_to_current_match();
                                }

                                if crate::ui::theme::controls::themed_checkbox(
                                    ui,
                                    &mut self.search_state.search_all_files,
                                    "All Files",
                                    citadel.as_ref(),
                                )
                                .changed()
                                    && !self.search_state.query_modified
                                    && !self.search_state.find_query.is_empty()
                                {
                                    self.perform_search(false, true);
                                }
                            });

                            ui.separator();

                            // --- Summary & (Updated X/N) Status ---
                            ui.horizontal_wrapped(|ui| {
                                if self.search_state.find_query.is_empty() {
                                    ui.weak("Enter search text and press Enter or Search.");
                                } else if self.search_state.query_modified {
                                    ui.weak("Query changed — press Enter or click Search.");
                                } else {
                                    ui.strong(format!(
                                        "Searched {} {} • {} matched",
                                        self.search_state.searched_files_count,
                                        if self.search_state.searched_files_count == 1 {
                                            "file"
                                        } else {
                                            "files"
                                        },
                                        self.search_state.replace_target_total
                                    ));
                                    if self.search_state.replace_target_total > 0 {
                                        let x = self.search_state.replaced_count;
                                        let n = self.search_state.replace_target_total;
                                        let color = updated_status_color(ui, x, n);
                                        ui.colored_label(color, format!("(Updated {}/{})", x, n));
                                    }
                                }
                            });

                            ui.add_space(4.0);

                            // --- Per-File Match & Replacement Status List ---
                            let working_dir = self.config.build.working_directory.clone();
                            let current_active_match_file = self
                                .search_state
                                .matches
                                .get(self.search_state.current_match_idx)
                                .map(|m| m.file.clone());

                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if self.search_state.file_summaries.is_empty()
                                        && !self.search_state.query_modified
                                        && !self.search_state.find_query.is_empty()
                                    {
                                        ui.weak("No matches found.");
                                    }

                                    for summary in &self.search_state.file_summaries {
                                        let rel = display_rel_path(&summary.file, &working_dir);
                                        let is_active_file = current_active_match_file.as_ref()
                                            == Some(&summary.file);

                                        ui.horizontal(|ui| {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let status_color = updated_status_color(
                                                        ui,
                                                        summary.replaced_count,
                                                        summary.initial_matches,
                                                    );
                                                    ui.colored_label(
                                                        status_color,
                                                        format!(
                                                            "(Updated {}/{})",
                                                            summary.replaced_count,
                                                            summary.initial_matches
                                                        ),
                                                    );

                                                    let count_label = if summary.replaced_count > 0
                                                    {
                                                        format!(
                                                            "{} left / {} found",
                                                            summary.remaining_matches,
                                                            summary.initial_matches
                                                        )
                                                    } else if summary.initial_matches == 1 {
                                                        "1 match".to_string()
                                                    } else {
                                                        format!(
                                                            "{} matches",
                                                            summary.initial_matches
                                                        )
                                                    };
                                                    ui.weak(count_label);

                                                    ui.with_layout(
                                                        egui::Layout::left_to_right(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            let label_res =
                                                                ui.add(egui::SelectableLabel::new(
                                                                    is_active_file,
                                                                    egui::WidgetText::from(&rel),
                                                                ));
                                                            if label_res
                                                                .on_hover_text(&rel)
                                                                .clicked()
                                                            {
                                                                jump_to_file =
                                                                    Some(summary.file.clone());
                                                            }
                                                        },
                                                    );
                                                },
                                            );
                                        });
                                    }

                                    if !self.search_state.zero_match_files.is_empty() {
                                        ui.add_space(6.0);
                                        egui::CollapsingHeader::new(format!(
                                            "Other searched files with 0 matches ({})",
                                            self.search_state.zero_match_files.len()
                                        ))
                                        .default_open(false)
                                        .show(ui, |ui| {
                                            for path in &self.search_state.zero_match_files {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(display_rel_path(
                                                            path,
                                                            &working_dir,
                                                        ))
                                                        .weak(),
                                                    )
                                                    .truncate(true),
                                                );
                                            }
                                        });
                                    }
                                });
                        },
                    );
                });
            });

        if let Some(file) = jump_to_file {
            self.jump_to_file_summary(&file);
        }

        if !is_open {
            self.search_state.is_active = false;
            self.search_state.reset_results();
        }
    }
}
