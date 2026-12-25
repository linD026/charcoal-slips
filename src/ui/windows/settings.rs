//! Dynamic settings modal (`⚙ Settings`) for loading, editing, and saving configuration.
//!
//! Provides structured tabs (`Build`, `Editor`, `AI`, `UI`), a synchronized `Raw JSON`
//! tab, and an in-app `.json` workspace browser so users can switch or modify configs
//! live at runtime without restarting `ccslips`.

use crate::config::CCslipsConfig;
use crate::{CCslipsApp, CONFIG_PATH};
use eframe::egui;
use std::path::{Path, PathBuf};

/// Active section tab inside the Settings window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Build,
    Editor,
    Ai,
    Ui,
    RawJson,
}

/// Ephemeral UI draft state for the Settings window.
pub struct SettingsState {
    pub is_open: bool,
    pub active_tab: SettingsTab,
    pub draft: CCslipsConfig,
    pub path_input: String,
    pub raw_json: String,
    pub raw_json_dirty: bool,
    pub show_browser: bool,
    pub browser_root: PathBuf,
    /// `(is_error, message)` feedback banner inside the Settings window.
    pub status_msg: Option<(bool, String)>,
}

impl Default for SettingsState {
    fn default() -> Self {
        let draft = CCslipsConfig::default();
        let raw_json = serde_json::to_string_pretty(&draft).unwrap_or_default();
        let browser_root = PathBuf::from(&draft.build.working_directory);
        Self {
            is_open: false,
            active_tab: SettingsTab::Build,
            draft,
            path_input: CONFIG_PATH.to_string(),
            raw_json,
            raw_json_dirty: false,
            show_browser: false,
            browser_root,
            status_msg: None,
        }
    }
}

impl SettingsState {
    /// Opens the Settings modal seeded with a fresh copy of `cfg` and `active_path`.
    pub fn open_from(&mut self, cfg: &CCslipsConfig, active_path: &Path) {
        self.draft = cfg.clone();
        self.path_input = active_path.to_string_lossy().into_owned();
        self.raw_json = serde_json::to_string_pretty(&self.draft).unwrap_or_default();
        self.raw_json_dirty = false;
        self.browser_root = PathBuf::from(&cfg.build.working_directory);
        self.status_msg = None;
        self.is_open = true;
    }

    fn sync_raw_from_draft(&mut self) {
        if let Ok(json) = serde_json::to_string_pretty(&self.draft) {
            self.raw_json = json;
            self.raw_json_dirty = false;
        }
    }

    fn sync_draft_from_raw_if_dirty(&mut self) -> Result<(), String> {
        if !self.raw_json_dirty {
            return Ok(());
        }
        let parsed: CCslipsConfig =
            serde_json::from_str(&self.raw_json).map_err(|e| format!("Invalid JSON: {}", e))?;
        self.draft = parsed;
        self.raw_json_dirty = false;
        Ok(())
    }
}

impl CCslipsApp {
    /// Renders the floating `⚙ Settings` window when open.
    pub fn render_settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_state.is_open {
            return;
        }

        // Move draft state out temporarily so footer/file buttons can call `&mut self` config helpers.
        let mut st = std::mem::take(&mut self.settings_state);
        let mut window_open = st.is_open;
        let mut close_clicked = false;
        let mut load_requested: Option<PathBuf> = None;

        crate::ui::windows::floating_window(ctx, "⚙ Settings")
            .open(&mut window_open)
            .default_width(600.0)
            .default_height(460.0)
            .show(ctx, |ui| {
                // --- Config File Management Bar ---
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        ui.label("Config:");
                        ui.add(
                            egui::TextEdit::singleline(&mut st.path_input)
                                .desired_width((ui.available_width() - 255.0).max(120.0)),
                        );
                        if ui
                            .selectable_label(st.show_browser, "📂 Browse")
                            .on_hover_text("Browse .json config files in workspace")
                            .clicked()
                        {
                            st.show_browser = !st.show_browser;
                            if st.show_browser {
                                st.browser_root = PathBuf::from(&st.draft.build.working_directory);
                            }
                        }
                        if ui
                            .button("📥 Load")
                            .on_hover_text("Load config from specified path")
                            .clicked()
                        {
                            let p = PathBuf::from(st.path_input.trim());
                            load_requested = Some(p);
                        }
                        if ui
                            .button("🔄 Reload")
                            .on_hover_text("Reload active config from disk")
                            .clicked()
                        {
                            load_requested = Some(self.config_path.clone());
                        }
                    });

                    if st.show_browser {
                        ui.separator();
                        let root = st.browser_root.clone();
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("Root: {}", root.display())).weak(),
                            );
                            if let Some(parent) = root.parent()
                                && ui.small_button("Up").clicked()
                            {
                                st.browser_root = parent.to_path_buf();
                            }
                        });
                        egui::ScrollArea::vertical()
                            .id_source("settings_json_browser")
                            .max_height(130.0)
                            .show(ui, |ui| {
                                if let Some(picked) =
                                    render_json_file_browser(ui, &root, &st.path_input)
                                {
                                    st.path_input = picked.to_string_lossy().into_owned();
                                    load_requested = Some(picked);
                                    st.show_browser = false;
                                }
                            });
                    }
                });

                if let Some(path) = load_requested.take() {
                    match self.load_config_from_path(path, Some(ctx)) {
                        Ok(()) => {
                            let loaded_path = self.config_path.clone();
                            st.open_from(&self.config, &loaded_path);
                            st.status_msg = Some((
                                false,
                                format!("Loaded config from {}", loaded_path.display()),
                            ));
                        }
                        Err(err) => {
                            st.status_msg = Some((true, err));
                        }
                    }
                }

                ui.add_space(4.0);

                // --- Section Tabs ---
                ui.horizontal(|ui| {
                    let tabs = [
                        (SettingsTab::Build, "🚀 Build & PDF"),
                        (SettingsTab::Editor, "📝 Editor"),
                        (SettingsTab::Ai, "🧠 AI"),
                        (SettingsTab::Ui, "🎨 UI"),
                        (SettingsTab::RawJson, "{ } Raw JSON"),
                    ];
                    for (tab, label) in tabs {
                        if ui.selectable_label(st.active_tab == tab, label).clicked() {
                            if st.active_tab == SettingsTab::RawJson && tab != SettingsTab::RawJson
                            {
                                if let Err(err) = st.sync_draft_from_raw_if_dirty() {
                                    st.status_msg = Some((true, err));
                                    continue;
                                }
                            } else if tab == SettingsTab::RawJson && !st.raw_json_dirty {
                                st.sync_raw_from_draft();
                            }
                            st.active_tab = tab;
                        }
                    }
                });
                ui.separator();

                // --- Tab Body ---
                let body_height = (ui.available_height() - 62.0).max(160.0);
                egui::ScrollArea::vertical()
                    .id_source("settings_tab_body")
                    .max_height(body_height)
                    .show(ui, |ui| match st.active_tab {
                        SettingsTab::Build => render_build_tab(ui, &mut st.draft),
                        SettingsTab::Editor => render_editor_tab(ui, &mut st.draft),
                        SettingsTab::Ai => render_ai_tab(ui, &mut st.draft),
                        SettingsTab::Ui => render_ui_tab(ui, &mut st.draft),
                        SettingsTab::RawJson => {
                            let resp = ui.add(
                                egui::TextEdit::multiline(&mut st.raw_json)
                                    .code_editor()
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(16),
                            );
                            if resp.changed() {
                                st.raw_json_dirty = true;
                            }
                        }
                    });

                ui.separator();

                // --- Status Banner & Footer Buttons ---
                if let Some((is_err, ref msg)) = st.status_msg {
                    let color = if is_err {
                        egui::Color32::from_rgb(240, 110, 110)
                    } else {
                        egui::Color32::from_rgb(110, 210, 130)
                    };
                    ui.label(egui::RichText::new(msg).color(color));
                }

                ui.horizontal(|ui| {
                    if ui.button("✅ Apply").clicked() {
                        match st.sync_draft_from_raw_if_dirty() {
                            Ok(()) => {
                                let _ = self.apply_config(st.draft.clone(), Some(ctx), false);
                                st.sync_raw_from_draft();
                                st.status_msg =
                                    Some((false, "Applied settings in memory.".to_string()));
                            }
                            Err(err) => st.status_msg = Some((true, err)),
                        }
                    }

                    if ui.button("💾 Save & Apply").clicked() {
                        match st.sync_draft_from_raw_if_dirty() {
                            Ok(()) => {
                                let target = PathBuf::from(st.path_input.trim());
                                let res = if target.as_os_str().is_empty() {
                                    self.apply_config(st.draft.clone(), Some(ctx), true)
                                } else {
                                    self.save_config_as(target, st.draft.clone(), Some(ctx))
                                };
                                match res {
                                    Ok(()) => {
                                        st.sync_raw_from_draft();
                                        st.status_msg = Some((
                                            false,
                                            format!(
                                                "Saved & applied to {}",
                                                self.config_path.display()
                                            ),
                                        ));
                                    }
                                    Err(err) => st.status_msg = Some((true, err)),
                                }
                            }
                            Err(err) => st.status_msg = Some((true, err)),
                        }
                    }

                    if ui.button("Reset").clicked() {
                        st.open_from(&self.config, &self.config_path);
                        st.status_msg = Some((false, "Reset draft to active config.".to_string()));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            close_clicked = true;
                        }
                    });
                });
            });

        st.is_open = window_open && !close_clicked;
        self.settings_state = st;
    }
}

fn render_build_tab(ui: &mut egui::Ui, draft: &mut CCslipsConfig) {
    egui::Grid::new("settings_build_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label("Build Command:");
            ui.add(
                egui::TextEdit::singleline(&mut draft.build.command).desired_width(f32::INFINITY),
            );
            ui.end_row();

            ui.label("Working Directory:");
            ui.add(
                egui::TextEdit::singleline(&mut draft.build.working_directory)
                    .desired_width(f32::INFINITY),
            );
            ui.end_row();

            ui.label("Built PDF Path:");
            let mut pdf_buf = draft.build.pdf_path.clone().unwrap_or_default();
            if ui
                .add(
                    egui::TextEdit::singleline(&mut pdf_buf)
                        .hint_text("e.g. main.pdf (empty = unset)")
                        .desired_width(f32::INFINITY),
                )
                .changed()
            {
                let trimmed = pdf_buf.trim();
                draft.build.pdf_path = (!trimmed.is_empty()).then(|| trimmed.to_string());
            }
            ui.end_row();

            ui.label("Custom PDFium Path:");
            let mut lib_buf = draft.build.pdfium_lib_path.clone().unwrap_or_default();
            if ui
                .add(
                    egui::TextEdit::singleline(&mut lib_buf)
                        .hint_text("Optional (leave empty to use embedded PDFium)")
                        .desired_width(f32::INFINITY),
                )
                .changed()
            {
                let trimmed = lib_buf.trim();
                draft.build.pdfium_lib_path = (!trimmed.is_empty()).then(|| trimmed.to_string());
            }
            ui.end_row();

            ui.label("Auto-save Before Build:");
            ui.checkbox(&mut draft.build.auto_save_before_build, "Enabled");
            ui.end_row();
        });
}

fn render_editor_tab(ui: &mut egui::Ui, draft: &mut CCslipsConfig) {
    egui::Grid::new("settings_editor_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label("Font Size:");
            ui.add(egui::Slider::new(&mut draft.editor.font_size, 8.0..=32.0).step_by(0.5));
            ui.end_row();

            ui.label("BibTeX Directory:");
            ui.add(
                egui::TextEdit::singleline(&mut draft.editor.bib_dir).desired_width(f32::INFINITY),
            );
            ui.end_row();

            ui.label("Label Commands:");
            let mut labels_csv = draft.editor.label_cmds.join(", ");
            if ui
                .add(egui::TextEdit::singleline(&mut labels_csv).desired_width(f32::INFINITY))
                .changed()
            {
                draft.editor.label_cmds = labels_csv
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            ui.end_row();

            ui.label("Autocomplete Rules:");
            ui.label(
                egui::RichText::new(format!(
                    "{} entries (edit in Raw JSON tab)",
                    draft.editor.autocomplete_cmds.len()
                ))
                .weak(),
            );
            ui.end_row();
        });
}

fn render_ai_tab(ui: &mut egui::Ui, draft: &mut CCslipsConfig) {
    egui::Grid::new("settings_ai_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label("Endpoint URL:");
            ui.add(egui::TextEdit::singleline(&mut draft.ai.url).desired_width(f32::INFINITY));
            ui.end_row();

            ui.label("Model:");
            ui.add(egui::TextEdit::singleline(&mut draft.ai.model).desired_width(f32::INFINITY));
            ui.end_row();

            ui.label("Think Mode:");
            ui.checkbox(&mut draft.ai.think, "Enable reasoning");
            ui.end_row();

            ui.label("Max Tokens:");
            ui.add(
                egui::DragValue::new(&mut draft.ai.max_tokens)
                    .clamp_range(128..=131_072)
                    .speed(128.0),
            )
            .on_hover_text("Maximum generated tokens per turn (Ollama options.num_predict).");
            ui.end_row();
        });

    ui.add_space(6.0);
    ui.label("System Prompt:");
    ui.add(
        egui::TextEdit::multiline(&mut draft.ai.system_prompt)
            .desired_width(f32::INFINITY)
            .desired_rows(7),
    );
}

fn render_ui_tab(ui: &mut egui::Ui, draft: &mut CCslipsConfig) {
    egui::Grid::new("settings_ui_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label("Dark Mode:");
            ui.checkbox(&mut draft.ui.dark_mode, "Enabled");
            ui.end_row();

            ui.label("UI Zoom Factor:");
            ui.add(egui::Slider::new(&mut draft.ui.zoom_factor, 0.5..=3.0).step_by(0.05));
            ui.end_row();

            ui.label("Panels Open:");
            ui.horizontal(|ui| {
                ui.checkbox(&mut draft.ui.show_left_panel, "Workspace");
                ui.checkbox(&mut draft.ui.show_general_panel, "General");
                ui.checkbox(&mut draft.ui.show_right_panel, "Tools");
            });
            ui.end_row();

            ui.label("Panel Widths:");
            ui.horizontal(|ui| {
                ui.label("L:");
                ui.add(
                    egui::DragValue::new(&mut draft.ui.left_panel_width).clamp_range(140.0..=600.0),
                );
                ui.label("Gen:");
                ui.add(
                    egui::DragValue::new(&mut draft.ui.general_panel_width)
                        .clamp_range(200.0..=1000.0),
                );
                ui.label("R:");
                ui.add(
                    egui::DragValue::new(&mut draft.ui.right_panel_width)
                        .clamp_range(160.0..=700.0),
                );
            });
            ui.end_row();
        });
}

/// Renders an in-app directory tree filtering to directories and `.json` config files.
fn render_json_file_browser(ui: &mut egui::Ui, dir: &Path, selected_path: &str) -> Option<PathBuf> {
    let mut picked = None;
    let (dirs, json_files) = crate::fileops::list_sorted_dir_entries(dir, Some("json"), true);

    for d in dirs {
        let name = d
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        egui::CollapsingHeader::new(format!("📁 {}", name))
            .id_source(&d)
            .default_open(false)
            .show(ui, |ui| {
                if let Some(sub) = render_json_file_browser(ui, &d, selected_path) {
                    picked = Some(sub);
                }
            });
    }

    for f in json_files {
        let name = f
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let is_selected = Path::new(selected_path) == f;
        if ui
            .selectable_label(is_selected, format!("⚙ {}", name))
            .clicked()
        {
            picked = Some(f);
        }
    }

    picked
}
