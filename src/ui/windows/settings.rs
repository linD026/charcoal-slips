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
    /// Persistent scratch buffers backing optional/CSV fields so rendering allocates nothing per frame.
    pdf_path_buf: String,
    pdfium_lib_buf: String,
    label_cmds_buf: String,
    scan_dirs_buf: String,
    api_key_buf: String,
}

impl Default for SettingsState {
    fn default() -> Self {
        let draft = CCslipsConfig::default();
        let raw_json = serde_json::to_string_pretty(&draft).unwrap_or_default();
        let browser_root = PathBuf::from(&draft.build.working_directory);
        let mut st = Self {
            is_open: false,
            active_tab: SettingsTab::Build,
            draft,
            path_input: CONFIG_PATH.to_string(),
            raw_json,
            raw_json_dirty: false,
            show_browser: false,
            browser_root,
            status_msg: None,
            pdf_path_buf: String::new(),
            pdfium_lib_buf: String::new(),
            label_cmds_buf: String::new(),
            scan_dirs_buf: String::new(),
            api_key_buf: String::new(),
        };
        st.sync_buffers_from_draft();
        st
    }
}

impl SettingsState {
    /// Lightweight placeholder swapped into `self.settings_state` while rendering the modal,
    /// avoiding per-frame `serde_json::to_string_pretty` and buffer cloning.
    fn empty_placeholder() -> Self {
        Self {
            is_open: false,
            active_tab: SettingsTab::Build,
            draft: CCslipsConfig::default(),
            path_input: String::new(),
            raw_json: String::new(),
            raw_json_dirty: false,
            show_browser: false,
            browser_root: PathBuf::new(),
            status_msg: None,
            pdf_path_buf: String::new(),
            pdfium_lib_buf: String::new(),
            label_cmds_buf: String::new(),
            scan_dirs_buf: String::new(),
            api_key_buf: String::new(),
        }
    }

    /// Opens the Settings modal seeded with a fresh copy of `cfg` and `active_path`.
    pub fn open_from(&mut self, cfg: &CCslipsConfig, active_path: &Path) {
        self.draft = cfg.clone();
        self.path_input = active_path.to_string_lossy().into_owned();
        self.raw_json = serde_json::to_string_pretty(&self.draft).unwrap_or_default();
        self.raw_json_dirty = false;
        self.browser_root = PathBuf::from(&cfg.build.working_directory);
        self.status_msg = None;
        self.sync_buffers_from_draft();
        self.is_open = true;
    }

    /// Releases draft JSON and scratch input buffers while the Settings modal is closed.
    fn release_buffers(&mut self) {
        self.draft = CCslipsConfig::default();
        self.raw_json.clear();
        self.raw_json.shrink_to(0);
        self.raw_json_dirty = false;
        self.status_msg = None;
        self.pdf_path_buf.clear();
        self.pdf_path_buf.shrink_to(0);
        self.pdfium_lib_buf.clear();
        self.pdfium_lib_buf.shrink_to(0);
        self.label_cmds_buf.clear();
        self.label_cmds_buf.shrink_to(0);
        self.scan_dirs_buf.clear();
        self.scan_dirs_buf.shrink_to(0);
        self.api_key_buf.clear();
        self.api_key_buf.shrink_to(0);
    }

    fn sync_buffers_from_draft(&mut self) {
        self.pdf_path_buf = self.draft.build.pdf_path.clone().unwrap_or_default();
        self.pdfium_lib_buf = self.draft.build.pdfium_lib_path.clone().unwrap_or_default();
        self.label_cmds_buf = self.draft.editor.label_cmds.join(", ");
        self.scan_dirs_buf = self.draft.editor.autocomplete_scan_dirs.join(", ");
        self.api_key_buf = self.draft.ai.api_key.clone().unwrap_or_default();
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
        self.sync_buffers_from_draft();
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
        let palette = crate::ui::theme::UiPalette::from_app(self);
        let mut st =
            std::mem::replace(&mut self.settings_state, SettingsState::empty_placeholder());
        let mut window_open = st.is_open;
        let mut close_clicked = false;
        let mut load_requested: Option<PathBuf> = None;

        crate::ui::windows::floating_window(ctx, "⚙ Settings")
            .open(&mut window_open)
            .default_width(600.0)
            .default_height(480.0)
            .min_width(440.0)
            .show(ctx, |ui| {
                crate::ui::theme::windows::with_window_backdrop(
                    ui,
                    palette.citadel.as_ref(),
                    |ui| {
                        // --- Config File Management Bar ---
                        if let Some(p) =
                            render_config_bar(ui, &mut st, &self.config_path, palette.citadel.as_ref())
                        {
                            load_requested = Some(p);
                        }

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

                ui.add_space(6.0);

                // --- Section Tabs (top-chamfered chips flush onto a dark-gold baseline) ---
                let tab_baseline_slot = palette
                    .citadel
                    .map(|_| ui.painter().add(egui::Shape::Noop));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let tabs = [
                        (SettingsTab::Build, "🚀 Build & PDF"),
                        (SettingsTab::Editor, "📝 Editor"),
                        (SettingsTab::Ai, "🧠 AI"),
                        (SettingsTab::Ui, "🎨 UI"),
                        (SettingsTab::RawJson, "{ } Raw JSON"),
                    ];
                    for (tab, label) in tabs {
                        let is_sel = st.active_tab == tab;
                        let mut clicked = false;
                        crate::ui::widgets::render_tab_chip_frame(
                            ui,
                            &palette,
                            is_sel,
                            None,
                            None,
                            |ui, fg| {
                                let text = if is_sel {
                                    egui::RichText::new(label).color(fg).strong()
                                } else {
                                    egui::RichText::new(label).color(fg)
                                };
                                if ui.add(egui::Button::new(text).frame(false)).clicked() {
                                    clicked = true;
                                }
                            },
                        );
                        if clicked {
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
                if let (Some(c), Some(slot)) = (palette.citadel, tab_baseline_slot) {
                    // Draw behind the active tab so its open bottom flows directly into the pane.
                    let prev_y = ui.cursor().top() - ui.spacing().item_spacing.y;
                    crate::ui::theme::windows::paint_modal_tab_baseline(
                        ui.painter(),
                        slot,
                        ui.max_rect(),
                        prev_y,
                        &c,
                    );
                    ui.add_space(4.0);
                } else {
                    ui.separator();
                }

                // --- Tab Body ---
                let auto_count = self.workspace_intel.auto_scan.by_trigger.len();
                let auto_scanning = self.workspace_intel.auto_scan.is_scanning;
                if render_tab_body(
                    ui,
                    &mut st,
                    auto_count,
                    auto_scanning,
                    palette.citadel.as_ref(),
                ) {
                    // Use the active saved config so an unapplied draft cannot corrupt `auto_scan`.
                    let wd = PathBuf::from(&self.config.build.working_directory);
                    self.workspace_intel.auto_scan.start_background_scan(
                        wd,
                        self.config.editor.autocomplete_scan_dirs.clone(),
                        ctx,
                    );
                    st.status_msg = Some((
                        false,
                        "Rescanning macro definitions in background...".to_string(),
                    ));
                }

                ui.separator();

                // --- Status Banner & Footer Buttons ---
                if let Some((is_err, ref msg)) = st.status_msg {
                    let color = if is_err {
                        egui::Color32::from_rgb(240, 110, 110)
                    } else {
                        egui::Color32::from_rgb(110, 210, 130)
                    };
                    ui.add(egui::Label::new(egui::RichText::new(msg).color(color)).wrap(true));
                }

                ui.horizontal(|ui| {
                    if ui.button("✅ Apply").clicked() {
                        match st.sync_draft_from_raw_if_dirty() {
                            Ok(()) => match self.apply_config(st.draft.clone(), Some(ctx), false) {
                                Ok(()) => {
                                    st.sync_raw_from_draft();
                                    st.status_msg =
                                        Some((false, "Applied settings in memory.".to_string()));
                                }
                                Err(err) => st.status_msg = Some((true, err)),
                            },
                            Err(err) => st.status_msg = Some((true, err)),
                        }
                    }

                    if crate::ui::theme::controls::chamfered_cta_button(
                        ui,
                        palette.citadel.as_ref(),
                        "Save & Apply",
                        egui::vec2(96.0, 24.0),
                        true,
                    )
                    .clicked()
                    {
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

                    if ui
                        .button("Reset")
                        .on_hover_text("Discard unsaved edits and reload the active config")
                        .clicked()
                    {
                        st.open_from(&self.config, &self.config_path);
                        st.status_msg = Some((false, "Reset draft to active config.".to_string()));
                    }

                    if ui
                        .button("Defaults")
                        .on_hover_text(
                            "Load built-in default values into the draft (click Save & Apply to persist)",
                        )
                        .clicked()
                    {
                        st.draft = CCslipsConfig::default();
                        st.sync_buffers_from_draft();
                        st.sync_raw_from_draft();
                        st.status_msg = Some((
                            false,
                            "Loaded built-in defaults into draft (not yet saved).".to_string(),
                        ));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            close_clicked = true;
                        }
                    });
                });
                    },
                );
            });

        st.is_open = window_open && !close_clicked;
        if !st.is_open {
            st.release_buffers();
        }
        self.settings_state = st;
    }
}

/// Renders the config file selector bar and optional collapsible `.json` browser.
///
/// Right-aligns action buttons first so the path `TextEdit` fills only the exact remaining
/// width without a magic subtraction that can feed back into window auto-sizing.
fn render_config_bar(
    ui: &mut egui::Ui,
    st: &mut SettingsState,
    active_config_path: &Path,
    citadel: Option<&crate::ui::theme::ResolvedCitadel>,
) -> Option<PathBuf> {
    let mut load_requested = None;
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label("Config:");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("🔄 Reload")
                    .on_hover_text("Reload active config from disk")
                    .clicked()
                {
                    load_requested = Some(active_config_path.to_path_buf());
                }
                if ui
                    .button("📥 Load")
                    .on_hover_text("Load config from specified path")
                    .clicked()
                {
                    load_requested = Some(PathBuf::from(st.path_input.trim()));
                }
                let browse_btn = crate::ui::theme::controls::framed_toggle_button(
                    "📂 Browse",
                    st.show_browser,
                    citadel,
                );
                if ui
                    .add(browse_btn)
                    .on_hover_text("Browse .json config files in workspace")
                    .clicked()
                {
                    st.show_browser = !st.show_browser;
                    if st.show_browser {
                        let raw_root = PathBuf::from(&st.draft.build.working_directory);
                        st.browser_root = std::fs::canonicalize(&raw_root).unwrap_or(raw_root);
                    }
                }
                let input_w = (ui.available_width() - 2.0).max(80.0);
                ui.add(egui::TextEdit::singleline(&mut st.path_input).desired_width(input_w));
            });
        });

        if st.show_browser {
            ui.separator();
            let root = st.browser_root.clone();
            ui.horizontal(|ui| {
                if let Some(parent) = root.parent()
                    && !parent.as_os_str().is_empty()
                    && ui.small_button("Up").clicked()
                {
                    st.browser_root = parent.to_path_buf();
                }
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("Root: {}", root.display())).weak(),
                    )
                    .truncate(true),
                );
            });
            egui::ScrollArea::vertical()
                .id_source("settings_json_browser")
                .max_height(130.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if let Some(picked) = render_json_file_browser(ui, &root, &st.path_input) {
                        st.path_input = picked.to_string_lossy().into_owned();
                        load_requested = Some(picked);
                        st.show_browser = false;
                    }
                });
        }
    });
    load_requested
}

/// Renders the scrollable body for the active Settings tab with pre-reserved scrollbar width
/// so widgets keep the exact same finite width whether or not the vertical scrollbar shows.
/// Returns `true` when the user requests a manual macro autocomplete rescan.
fn render_tab_body(
    ui: &mut egui::Ui,
    st: &mut SettingsState,
    auto_macro_count: usize,
    auto_scanning: bool,
    citadel: Option<&crate::ui::theme::ResolvedCitadel>,
) -> bool {
    let mut rescan_macros = false;
    let body_height = (ui.available_height() - 62.0).max(160.0);
    let scroll_style = ui.spacing().scroll;
    let scroll_reserve = scroll_style.bar_width
        + scroll_style.bar_inner_margin
        + scroll_style.bar_outer_margin
        + 6.0;
    let body_w = (ui.available_width() - scroll_reserve - 16.0).max(260.0);
    crate::ui::theme::windows::modal_section_frame(ui, citadel).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_source("settings_tab_body")
            .max_height(body_height)
            .auto_shrink([false, false])
            .show(ui, |ui| match st.active_tab {
                SettingsTab::Build => render_build_tab(
                    ui,
                    &mut st.draft,
                    &mut st.pdf_path_buf,
                    &mut st.pdfium_lib_buf,
                    body_w,
                    citadel,
                ),
                SettingsTab::Editor => {
                    rescan_macros = render_editor_tab(
                        ui,
                        &mut st.draft,
                        &mut st.label_cmds_buf,
                        &mut st.scan_dirs_buf,
                        auto_macro_count,
                        auto_scanning,
                        body_w,
                    );
                }
                SettingsTab::Ai => {
                    render_ai_tab(ui, &mut st.draft, &mut st.api_key_buf, body_w, citadel)
                }
                SettingsTab::Ui => render_ui_tab(ui, &mut st.draft, citadel),
                SettingsTab::RawJson => {
                    let resp = ui.add(
                        egui::TextEdit::multiline(&mut st.raw_json)
                            .code_editor()
                            .desired_width(body_w)
                            .desired_rows(16),
                    );
                    if resp.changed() {
                        st.raw_json_dirty = true;
                    }
                }
            });
    });
    rescan_macros
}

/// Computes the exact finite width for value-column inputs inside a two-column settings grid
/// by measuring the widest label in column 0 with the active UI font and subtracting spacing.
fn grid_field_width(ui: &egui::Ui, body_w: f32, col0_labels: &[&str], col_spacing: f32) -> f32 {
    let font_id = egui::TextStyle::Body.resolve(ui.style());
    let max_label_w = ui.fonts(|fonts| {
        col0_labels
            .iter()
            .map(|label| {
                fonts
                    .layout_no_wrap((*label).to_string(), font_id.clone(), egui::Color32::WHITE)
                    .size()
                    .x
            })
            .fold(0.0_f32, f32::max)
    });
    (body_w - max_label_w - col_spacing - 8.0).max(120.0)
}

/// Updates an `Option<String>` config field from a persistent edit buffer (blank clears to `None`).
fn set_optional_trimmed(slot: &mut Option<String>, buf: &str) {
    let trimmed = buf.trim();
    *slot = (!trimmed.is_empty()).then(|| trimmed.to_string());
}

fn render_build_tab(
    ui: &mut egui::Ui,
    draft: &mut CCslipsConfig,
    pdf_buf: &mut String,
    lib_buf: &mut String,
    body_w: f32,
    citadel: Option<&crate::ui::theme::ResolvedCitadel>,
) {
    let col_spacing = 12.0;
    let field_w = grid_field_width(
        ui,
        body_w,
        &[
            "Build Command:",
            "Working Directory:",
            "Built PDF Path:",
            "Custom PDFium Path:",
            "Auto-save Before Build:",
        ],
        col_spacing,
    );
    ui.add(
        egui::Label::new(
            egui::RichText::new("Configure how Ctrl/Cmd+S compiles your LaTeX project and which built PDF is shown.")
                .weak()
                .small(),
        )
        .wrap(true),
    );
    ui.add_space(6.0);

    egui::Grid::new("settings_build_grid")
        .num_columns(2)
        .spacing([col_spacing, 8.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label("Build Command:")
                .on_hover_text("Shell command run asynchronously on Ctrl/Cmd+S from Central (e.g. make, latexmk -pdf main.tex).");
            ui.add(
                egui::TextEdit::singleline(&mut draft.build.command)
                    .hint_text("e.g. make")
                    .desired_width(field_w),
            );
            ui.end_row();

            ui.label("Working Directory:")
                .on_hover_text("Project root used for builds, workspace file tree, and relative paths.");
            ui.add(
                egui::TextEdit::singleline(&mut draft.build.working_directory)
                    .desired_width(field_w),
            );
            ui.end_row();

            ui.label("Built PDF Path:")
                .on_hover_text("Relative (to working directory) or absolute path to the compiled PDF.");
            if ui
                .add(
                    egui::TextEdit::singleline(pdf_buf)
                        .hint_text("e.g. main.pdf (empty = unset)")
                        .desired_width(field_w),
                )
                .changed()
            {
                set_optional_trimmed(&mut draft.build.pdf_path, pdf_buf);
            }
            ui.end_row();

            ui.label("Custom PDFium Path:")
                .on_hover_text("Optional override for the PDFium shared library; leave empty to use the embedded build.");
            if ui
                .add(
                    egui::TextEdit::singleline(lib_buf)
                        .hint_text("Optional (leave empty to use embedded PDFium)")
                        .desired_width(field_w),
                )
                .changed()
            {
                set_optional_trimmed(&mut draft.build.pdfium_lib_path, lib_buf);
            }
            ui.end_row();

            ui.label("Auto-save Before Build:");
            crate::ui::theme::controls::themed_checkbox(
                ui,
                &mut draft.build.auto_save_before_build,
                "Enabled",
                citadel,
            )
            .on_hover_text("Saves dirty Central changes before running the build command (skipped if conflicted/deleted).");
            ui.end_row();
        });
}

fn render_editor_tab(
    ui: &mut egui::Ui,
    draft: &mut CCslipsConfig,
    labels_csv: &mut String,
    scan_dirs_csv: &mut String,
    auto_macro_count: usize,
    auto_scanning: bool,
    body_w: f32,
) -> bool {
    let mut rescan_clicked = false;
    let col_spacing = 12.0;
    let field_w = grid_field_width(
        ui,
        body_w,
        &[
            "Font Size:",
            "BibTeX Directory:",
            "Label Commands:",
            "Macro Scan Dirs:",
            "Autocomplete Rules:",
        ],
        col_spacing,
    );
    ui.add(
        egui::Label::new(
            egui::RichText::new("Applies to both Central and General Panel Editor tabs. Font size scales with UI zoom.")
                .weak()
                .small(),
        )
        .wrap(true),
    );
    ui.add_space(6.0);

    egui::Grid::new("settings_editor_grid")
        .num_columns(2)
        .spacing([col_spacing, 8.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label("Font Size:");
            ui.add(egui::Slider::new(&mut draft.editor.font_size, 8.0..=32.0).step_by(0.5))
                .on_hover_text("Base editor monospace font size in points.");
            ui.end_row();

            ui.label("BibTeX Directory:").on_hover_text(
                "Directory containing .bib files indexed for \\cite autocomplete and hover cards.",
            );
            ui.add(egui::TextEdit::singleline(&mut draft.editor.bib_dir).desired_width(field_w));
            ui.end_row();

            ui.label("Label Commands:").on_hover_text(
                "Comma-separated LaTeX commands highlighted and indexed as references/labels.",
            );
            if ui
                .add(egui::TextEdit::singleline(labels_csv).desired_width(field_w))
                .changed()
            {
                draft.editor.label_cmds = labels_csv
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            ui.end_row();

            ui.label("Macro Scan Dirs:").on_hover_text(
                "Comma-separated workspace directories (e.g. ./src, ./figs, ./tab) scanned for \\newcommand, \\renewcommand, \\providecommand, \\DeclareRobustCommand, \\DeclareMathOperator, and \\def. Empty scans the entire workspace. Persisted in .ccslips/ccslips.db on exit; saves re-scan only the saved file.",
            );
            ui.horizontal(|ui| {
                ui.set_max_width(field_w);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_label = if auto_scanning {
                        "Scanning..."
                    } else {
                        "Rescan Macros"
                    };
                    if ui
                        .add_enabled(!auto_scanning, egui::Button::new(btn_label))
                        .on_hover_text(
                            "Manually re-scan configured Macro Scan Dirs and update cached completions.",
                        )
                        .clicked()
                    {
                        rescan_clicked = true;
                    }
                    let input_w = ui.available_width().max(80.0);
                    if ui
                        .add(
                            egui::TextEdit::singleline(scan_dirs_csv)
                                .hint_text("./src, ./figs, ./tab (empty = whole workspace)")
                                .desired_width(input_w),
                        )
                        .changed()
                    {
                        draft.editor.autocomplete_scan_dirs = scan_dirs_csv
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                    }
                });
            });
            ui.end_row();

            ui.label("Autocomplete Rules:");
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "{} manual (Raw JSON tab)  ·  {} auto-scanned (saved in DB on exit)",
                        draft.editor.autocomplete_cmds.len(),
                        auto_macro_count
                    ))
                    .weak(),
                )
                .wrap(true),
            );
            ui.end_row();
        });
    rescan_clicked
}

/// Renders a bold section heading with a short wrapped explanation inside Settings tabs.
fn setting_section_header(ui: &mut egui::Ui, title: &str, note: &str) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(title).strong());
    ui.add(egui::Label::new(egui::RichText::new(note).weak().small()).wrap(true));
    ui.add_space(2.0);
}

fn render_ai_tab(
    ui: &mut egui::Ui,
    draft: &mut CCslipsConfig,
    key_buf: &mut String,
    body_w: f32,
    citadel: Option<&crate::ui::theme::ResolvedCitadel>,
) {
    let col_spacing = 12.0;
    let conn_field_w = grid_field_width(
        ui,
        body_w,
        &["API Format:", "Endpoint URL:", "API Key:", "Model:"],
        col_spacing,
    );

    // 1. Connection
    setting_section_header(
        ui,
        "Connection",
        "Choose where requests are sent. URLs are used verbatim without rewriting.",
    );
    egui::Grid::new("settings_ai_conn_grid")
        .num_columns(2)
        .spacing([col_spacing, 6.0])
        .striped(true)
        .show(ui, |ui| {
            let api_format = draft.ai.api_format;
            ui.label("API Format:")
                .on_hover_text(crate::config::AiApiFormat::COMPARISON_TOOLTIP);
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_source("settings_ai_api_format")
                    .width(120.0)
                    .selected_text(api_format.label())
                    .show_ui(ui, |ui| {
                        for fmt in crate::config::AiApiFormat::ALL {
                            ui.selectable_value(&mut draft.ai.api_format, fmt, fmt.label());
                        }
                    });
                ui.label(egui::RichText::new("?").weak().small())
                    .on_hover_text(crate::config::AiApiFormat::COMPARISON_TOOLTIP);
            });
            ui.end_row();

            ui.label("Endpoint URL:").on_hover_text(format!(
                "Exact chat endpoint URL (e.g. {}). Sent verbatim.",
                draft.ai.api_format.endpoint_hint()
            ));
            ui.add(
                egui::TextEdit::singleline(&mut draft.ai.url)
                    .hint_text(draft.ai.api_format.endpoint_hint())
                    .desired_width(conn_field_w),
            );
            ui.end_row();

            let env_hint = draft.ai.api_format.env_key_hint();
            ui.label("API Key:").on_hover_text(format!(
                "Optional Bearer token. Leave empty to use {} env var (or no auth for local endpoints).",
                env_hint
            ));
            ui.horizontal(|ui| {
                let reveal_id = egui::Id::new("settings_ai_reveal_api_key");
                let mut reveal = ui
                    .ctx()
                    .data_mut(|d| d.get_temp::<bool>(reveal_id))
                    .unwrap_or(false);
                ui.set_max_width(conn_field_w);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(if reveal { "Hide" } else { "Show" })
                        .on_hover_text("Toggle API key visibility")
                        .clicked()
                    {
                        reveal = !reveal;
                    }
                    let key_input_w = ui.available_width().max(80.0);
                    if ui
                        .add(
                            egui::TextEdit::singleline(key_buf)
                                .password(!reveal)
                                .hint_text(format!("Optional (or set {} env var)", env_hint))
                                .desired_width(key_input_w),
                        )
                        .changed()
                    {
                        set_optional_trimmed(&mut draft.ai.api_key, key_buf);
                    }
                });
                ui.ctx().data_mut(|d| d.insert_temp(reveal_id, reveal));
            });
            ui.end_row();

            ui.label("Model:")
                .on_hover_text("Model ID used for requests (also selectable in the Chat panel).");
            ui.add(egui::TextEdit::singleline(&mut draft.ai.model).desired_width(conn_field_w));
            ui.end_row();
        });

    // 2. Generation
    setting_section_header(
        ui,
        "Generation",
        "Controls response length, reasoning effort, and creativity. Raise Max Output if replies truncate while thinking.",
    );
    egui::Grid::new("settings_ai_gen_grid")
        .num_columns(2)
        .spacing([col_spacing, 6.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label("Reasoning:");
            ui.horizontal_wrapped(|ui| {
                use crate::ai::endpoints::types::ThinkMode;
                let mut mode = ThinkMode::from_config(draft.ai.think, &draft.ai.think_effort);
                let prev = mode;
                egui::ComboBox::from_id_source("settings_ai_think_mode")
                    .width(100.0)
                    .selected_text(mode.label())
                    .show_ui(ui, |ui| {
                        for opt in ThinkMode::ALL {
                            ui.selectable_value(&mut mode, opt, opt.label());
                        }
                    });
                if mode != prev {
                    draft.ai.think = mode.is_enabled();
                    draft.ai.think_effort = mode.as_config_str().to_string();
                }
                ui.label(
                    egui::RichText::new("Higher effort thinks longer (uses more output tokens)")
                        .weak()
                        .small(),
                );
            });
            ui.end_row();

            ui.label("Output / Context:");
            ui.horizontal_wrapped(|ui| {
                ui.label("Max Output (token):");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.max_tokens)
                        .clamp_range(128..=131_072)
                        .speed(128.0),
                )
                .on_hover_text("Maximum generated tokens per turn.");
                ui.add_space(8.0);
                ui.label("Context (token):");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.num_ctx)
                        .clamp_range(1_024..=131_072)
                        .speed(512.0),
                )
                .on_hover_text(
                    "Context window size (Ollama options.num_ctx and compression threshold).",
                );
            });
            ui.end_row();

            ui.label("Temperature:");
            let mut use_temp = draft.ai.temperature.is_some();
            ui.horizontal_wrapped(|ui| {
                if crate::ui::theme::controls::themed_checkbox(
                    ui,
                    &mut use_temp,
                    "Override",
                    citadel,
                )
                .on_hover_text("Uncheck to use the model's default temperature.")
                .changed()
                {
                    draft.ai.temperature = use_temp.then_some(0.2);
                }
                if let Some(ref mut temp) = draft.ai.temperature {
                    ui.add(egui::Slider::new(temp, 0.0..=2.0).step_by(0.05));
                }
                ui.label(
                    egui::RichText::new("Low = steadier, High = creative")
                        .weak()
                        .small(),
                );
            });
            ui.end_row();
        });

    // 3. Agent, Multi-Agent & Retry
    setting_section_header(
        ui,
        "Agent, Multi-Agent & Retry",
        "Controls step limits, parallel workers, and retries. Post-Join Min Turns guarantees the main agent enough turns after workers finish to write the final summary.",
    );
    egui::Grid::new("settings_ai_agent_grid")
        .num_columns(2)
        .spacing([col_spacing, 6.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label("Main Agent:");
            ui.horizontal_wrapped(|ui| {
                ui.label("Max Turns:");
                ui.add(egui::DragValue::new(&mut draft.ai.max_turns).clamp_range(1..=30))
                    .on_hover_text(
                        "Max reasoning/tool steps per run when a file is open or a workspace directory is set.",
                    );
                ui.add_space(8.0);
                ui.label("Request Timeout (s):");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.timeout_secs)
                        .clamp_range(10..=1_800)
                        .speed(10.0),
                )
                .on_hover_text("Seconds to wait for a single HTTP response before timing out.");
            });
            ui.end_row();

            ui.label("Sub-Agents:");
            ui.horizontal_wrapped(|ui| {
                ui.label("Max Workers:");
                ui.add(egui::DragValue::new(&mut draft.ai.max_subagents).clamp_range(1..=16))
                    .on_hover_text("Max sub-agents allowed in a single fork_subagents call.");
                ui.add_space(8.0);
                ui.label("Parallel:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.max_concurrent_subagents).clamp_range(1..=8),
                )
                .on_hover_text("Max sub-agents running HTTP requests at the same time.");
            });
            ui.end_row();

            ui.label("Worker Turns:");
            ui.horizontal_wrapped(|ui| {
                ui.label("Sub-Agent Turns:");
                ui.add(egui::DragValue::new(&mut draft.ai.subagent_max_turns).clamp_range(1..=20))
                    .on_hover_text("Max turns each forked worker can run before returning.");
                ui.add_space(8.0);
                ui.label("Post-Join Min Turns:");
                ui.add(egui::DragValue::new(&mut draft.ai.post_join_min_turns).clamp_range(1..=16))
                    .on_hover_text(
                        "Minimum turns guaranteed to the main agent after all workers finish (e.g. if fork runs on turn 9 of 10 with Post-Join Min = 2, max turns extends to 11).",
                    );
            });
            ui.end_row();

            ui.label("Retries:");
            ui.horizontal_wrapped(|ui| {
                ui.label("Attempts:");
                ui.add(egui::DragValue::new(&mut draft.ai.retry_max_attempts).clamp_range(1..=10))
                    .on_hover_text("Total tries per step on temporary errors (429, 5xx, timeout, JSON null).");
                ui.add_space(8.0);
                ui.label("Default Wait (s):");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.retry_wait_secs)
                        .clamp_range(0..=600)
                        .speed(5.0),
                )
                .on_hover_text("Wait time when the server sends no Retry-After hint. Shared across concurrent workers.");
            });
            ui.end_row();

            ui.label("Workspace Tools:");
            ui.horizontal_wrapped(|ui| {
                ui.label("Read Lines:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.read_file_max_lines)
                        .clamp_range(10..=5_000)
                        .speed(10.0),
                )
                .on_hover_text("Maximum lines returned per read_file call.");
                ui.add_space(8.0);
                ui.label("Read Bytes:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.read_file_max_bytes)
                        .clamp_range(1_024..=262_144)
                        .speed(512.0),
                )
                .on_hover_text("Maximum UTF-8 bytes returned per read_file call.");
                ui.add_space(8.0);
                ui.label("Dir Entries:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.list_dir_max_entries)
                        .clamp_range(10..=2_000)
                        .speed(10.0),
                )
                .on_hover_text("Maximum entries returned per list_dir call (depth 1-3).");
                ui.add_space(8.0);
                ui.label("Memory Bytes:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.memory_max_bytes)
                        .clamp_range(512..=262_144)
                        .speed(512.0),
                )
                .on_hover_text(
                    "Maximum UTF-8 bytes allowed in .ccslips/AGENT_MEMORY.md (main agent `memory` tool; path hidden from the agent).",
                );
            });
            ui.end_row();

            ui.label("Subagent Notes:");
            ui.horizontal_wrapped(|ui| {
                ui.label("Max Tasks:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.subagent_notes_max_tasks)
                        .clamp_range(1..=50)
                        .speed(1.0),
                )
                .on_hover_text(
                    "Maximum ephemeral session sub-agent note tasks kept before oldest are pruned (pinned persistent tasks are exempt).",
                );
                ui.add_space(8.0);
                ui.label("Inline Bytes:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.subagent_note_inline_max_bytes)
                        .clamp_range(0..=16_384)
                        .speed(128.0),
                )
                .on_hover_text(
                    "When the 'Subagent Note' toggle is off, worker outputs <= this byte count pass inline at Join (still saved as note files).",
                );
                ui.add_space(8.0);
                ui.label("Read Lines:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.subagent_note_read_max_lines)
                        .clamp_range(20..=1000)
                        .speed(10.0),
                );
                ui.add_space(8.0);
                ui.label("Read Bytes:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.subagent_note_read_max_bytes)
                        .clamp_range(1024..=131_072)
                        .speed(512.0),
                );
                ui.add_space(8.0);
                ui.label("Meta Bytes:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.subagent_meta_max_bytes)
                        .clamp_range(512..=32_768)
                        .speed(256.0),
                )
                .on_hover_text(
                    "Maximum UTF-8 bytes auto-fetched from .ccslips/sessions/<session-id>/META_AGENT_NOTE.md into main-agent prompts.",
                );
            });
            ui.end_row();
        });

    // 4. Conversation Memory (PMM)
    setting_section_header(
        ui,
        "Conversation Memory (PMM)",
        "Limits kept main-agent chat history (saved on exit and auto-compressed at 80% context). Sub-agents never enter PMM.",
    );
    egui::Grid::new("settings_ai_pmm_grid")
        .num_columns(2)
        .spacing([col_spacing, 6.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label("History Limits:");
            ui.horizontal_wrapped(|ui| {
                ui.label("Max Messages:");
                ui.add(egui::DragValue::new(&mut draft.ai.pmm_max_messages).clamp_range(2..=200))
                    .on_hover_text("Maximum messages retained in session conversation history.");
                ui.add_space(8.0);
                ui.label("Max Characters:");
                ui.add(
                    egui::DragValue::new(&mut draft.ai.pmm_max_chars)
                        .clamp_range(1_024..=200_000)
                        .speed(512.0),
                )
                .on_hover_text(
                    "Maximum total characters retained in session conversation history.",
                );
            });
            ui.end_row();
        });

    ui.add_space(6.0);
    render_ai_system_prompts(ui, draft, body_w);
}

/// Renders all AI system prompts as compact click-to-expand rows inside the AI Settings tab.
/// Keeps widths bounded to `body_w` so expanding any prompt never widens the Settings window.
fn render_ai_system_prompts(ui: &mut egui::Ui, draft: &mut CCslipsConfig, body_w: f32) {
    use crate::ai::pmm::prompts::{
        JOIN_PHASE_WORKFLOW, PLAN_PHASE_WORKFLOW, SUBAGENT_RULES, compression_system_prompt,
        plan_phase_prompt,
    };

    ui.label(egui::RichText::new("System Prompts (click to expand):").strong())
        .on_hover_text(
            "Only the Base System Prompt is editable here; phase prompts are built-in templates assembled into messages[0] alongside role-filtered tool guidelines.",
        );
    ui.add_space(2.0);

    let inner_w = (body_w - ui.spacing().indent - 12.0).max(160.0);

    egui::CollapsingHeader::new("Base System Prompt (Editable — ai.system_prompt)")
        .id_source("settings_ai_prompt_base")
        .default_open(false)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut draft.ai.system_prompt)
                    .desired_width(inner_w)
                    .desired_rows(6),
            );
        });

    let readonly_prompts: [(&str, &str, &str, &str); 4] = [
        (
            "settings_ai_prompt_plan",
            "Plan Phase Rules (Built-in — Main start)",
            "Decides single-agent vs. multi-agent fork_subagents execution at the start of a run.",
            PLAN_PHASE_WORKFLOW,
        ),
        (
            "settings_ai_prompt_join",
            "Join & Summary Rules (Built-in — Main after fork)",
            "Swapped into messages[0] after sub-agents finish (fork_subagents removed).",
            JOIN_PHASE_WORKFLOW,
        ),
        (
            "settings_ai_prompt_subagent",
            "Sub-Agent Rules (Built-in — Forked workers)",
            "Sent to each stateless parallel worker alongside its assigned role and allowed tools.",
            SUBAGENT_RULES,
        ),
        (
            "settings_ai_prompt_compression",
            "PMM Compression Prompt (Built-in — Compaction)",
            "Used by the hybrid two-stage context compression call (Think: Off, no tools).",
            compression_system_prompt(),
        ),
    ];

    for (id, title, tip, text) in readonly_prompts {
        egui::CollapsingHeader::new(title)
            .id_source(id)
            .default_open(false)
            .show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(tip).weak().small()).wrap(true));
                ui.add_space(2.0);
                egui::Frame::none()
                    .fill(ui.visuals().extreme_bg_color)
                    .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                    .rounding(4.0)
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.set_max_width(inner_w);
                        ui.add(
                            egui::Label::new(egui::RichText::new(text).monospace().small())
                                .wrap(true),
                        );
                    });
            });
    }

    // Build the full initial system prompt only when this preview header is expanded.
    egui::CollapsingHeader::new("Full Initial System Prompt Preview (Plan + Main tools)")
        .id_source("settings_ai_prompt_compiled_plan")
        .default_open(false)
        .show(ui, |ui| {
            let preview = plan_phase_prompt(&draft.ai.system_prompt, None, true, true);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "Exact initial system prompt assembled when a file is open and a workspace directory is set.",
                    )
                    .weak()
                    .small(),
                )
                .wrap(true),
            );
            ui.add_space(2.0);
            egui::Frame::none()
                .fill(ui.visuals().extreme_bg_color)
                .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                .rounding(4.0)
                .inner_margin(6.0)
                .show(ui, |ui| {
                    ui.set_max_width(inner_w);
                    ui.add(
                        egui::Label::new(egui::RichText::new(preview).monospace().small())
                            .wrap(true),
                    );
                });
        });
}

fn render_ui_tab(
    ui: &mut egui::Ui,
    draft: &mut CCslipsConfig,
    citadel: Option<&crate::ui::theme::ResolvedCitadel>,
) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(
                "Panel layout and visual theme settings. Toggle panels anytime from their headers.",
            )
            .weak()
            .small(),
        )
        .wrap(true),
    );
    ui.add_space(6.0);

    egui::Grid::new("settings_ui_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label("Theme:");
            let theme_name = if draft.ui.dark_mode {
                if draft.ui.dark_theme.name.trim().is_empty() {
                    "Gilded Bastion Dark"
                } else {
                    draft.ui.dark_theme.name.trim()
                }
            } else if draft.ui.light_theme.name.trim().is_empty() {
                "Alabaster Citadel"
            } else {
                draft.ui.light_theme.name.trim()
            };
            crate::ui::theme::controls::themed_checkbox(ui, &mut draft.ui.dark_mode, theme_name, citadel)
                .on_hover_text("Toggle between Gilded Bastion Dark and Light themes (edit tokens in Raw JSON).");
            ui.end_row();

            ui.label("UI Zoom Factor:");
            ui.add(egui::Slider::new(&mut draft.ui.zoom_factor, 0.5..=3.0).step_by(0.05))
                .on_hover_text("Scales the entire interface including editor, hints, and dialogs (Ctrl/Cmd +/-).");
            ui.end_row();

            ui.label("Panels Open:");
            ui.horizontal(|ui| {
                crate::ui::theme::controls::themed_checkbox(
                    ui,
                    &mut draft.ui.show_left_panel,
                    "Workspace",
                    citadel,
                )
                .on_hover_text("Left directory tree and search shortcut strip.");
                crate::ui::theme::controls::themed_checkbox(
                    ui,
                    &mut draft.ui.show_general_panel,
                    "General",
                    citadel,
                )
                .on_hover_text("Middle-right tabbed panel (PDF, Markdown previews, secondary Editors).");
                crate::ui::theme::controls::themed_checkbox(
                    ui,
                    &mut draft.ui.show_right_panel,
                    "Tools",
                    citadel,
                )
                .on_hover_text("Right utility panel (Chat, Terminal, Monitor, Perf).");
            });
            ui.end_row();

            ui.label("Panel Widths:");
            ui.horizontal(|ui| {
                ui.label("L:");
                ui.add(
                    egui::DragValue::new(&mut draft.ui.left_panel_width).clamp_range(140.0..=600.0),
                )
                .on_hover_text("Workspace panel width (logical pixels).");
                ui.label("Gen:");
                ui.add(
                    egui::DragValue::new(&mut draft.ui.general_panel_width)
                        .clamp_range(200.0..=1000.0),
                )
                .on_hover_text("General Panel width (logical pixels).");
                ui.label("R:");
                ui.add(
                    egui::DragValue::new(&mut draft.ui.right_panel_width)
                        .clamp_range(160.0..=700.0),
                )
                .on_hover_text("Right utility panel width (logical pixels).");
            });
            ui.end_row();
        });
}

/// Renders an in-app directory tree filtering to directories and `.json` config files.
fn render_json_file_browser(ui: &mut egui::Ui, dir: &Path, selected_path: &str) -> Option<PathBuf> {
    let mut picked = None;
    let listed = crate::fileops::list_sorted_dir_entries(dir, Some("json"), true);
    let (dirs, json_files) = &*listed;

    for d in dirs {
        let name = d
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        egui::CollapsingHeader::new(format!("📁 {}", name))
            .id_source(d)
            .default_open(false)
            .show(ui, |ui| {
                if let Some(sub) = render_json_file_browser(ui, d, selected_path) {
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
            picked = Some(f.to_path_buf());
        }
    }

    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_tab_width_test(tab: SettingsTab, show_browser: bool, zoom: f32) {
        let ctx = egui::Context::default();
        ctx.set_zoom_factor(zoom);
        let mut st = SettingsState {
            is_open: true,
            active_tab: tab,
            show_browser,
            ..Default::default()
        };
        st.browser_root = PathBuf::from(
            "very/long/nested/workspace/directory/path/that/should/truncate/instead/of/widening",
        );
        st.path_input =
            "very/long/path/to/some/nested/config/directory/config_charcoal_slips.json".into();
        st.draft.ai.url =
            "https://example.invalid/very/long/endpoint/path/with/many/segments/api/chat/completions"
                .into();
        st.draft.ai.api_key = Some("sk-example-very-long-api-key-value-0123456789abcdef".repeat(3));
        st.draft.ai.system_prompt = "Line one of a fairly long system prompt designed to exercise multiline wrapping inside the floating Settings window without widening it.\nLine two continues with additional text.".into();
        st.sync_raw_from_draft();
        st.raw_json.push_str(&format!("\n// {}", "x".repeat(220)));

        let active_cfg = PathBuf::from("config.json");
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 900.0),
            )),
            ..Default::default()
        };

        let citadel = crate::ui::theme::ResolvedCitadel::from_config(
            &crate::config::CitadelTheme::gilded_bastion(),
        );
        let mut widths = Vec::new();
        let mut last_outer = egui::Rect::NOTHING;
        let mut last_min = egui::Rect::NOTHING;
        for _ in 0..20 {
            let mut w = 0.0_f32;
            let _ = ctx.run(raw_input.clone(), |ctx| {
                let mut open = true;
                let win_frame = egui::Frame::window(&ctx.style());
                if let Some(resp) = crate::ui::windows::floating_window(ctx, "⚙ Settings")
                    .open(&mut open)
                    .default_width(600.0)
                    .default_height(480.0)
                    .min_width(440.0)
                    .frame(win_frame)
                    .show(ctx, |ui| {
                        crate::ui::theme::windows::with_window_backdrop(ui, Some(&citadel), |ui| {
                            let _ = render_config_bar(ui, &mut st, &active_cfg, Some(&citadel));
                            render_tab_body(ui, &mut st, 0, false, Some(&citadel));
                        });
                        last_min = ui.min_rect();
                    })
                {
                    w = resp.response.rect.width();
                    last_outer = resp.response.rect;
                }
            });
            widths.push(w);
        }
        assert!(
            last_min.bottom() <= last_outer.bottom() && last_min.right() <= last_outer.right(),
            "Settings backdrop rect {last_min:?} exceeded outer window rect {last_outer:?}"
        );

        let w2 = widths[2];
        let w_last = *widths.last().unwrap();
        assert!(
            (w_last - w2).abs() < 1.0,
            "Settings window width grew on tab {:?} (browser={}, zoom={}): frame2={:.1}, frame19={:.1}, all={:?}",
            tab,
            show_browser,
            zoom,
            w2,
            w_last,
            widths
        );
        assert!(
            w_last < 700.0,
            "Settings window width expanded too wide on tab {:?} (zoom={}): {:.1}",
            tab,
            zoom,
            w_last
        );
    }

    #[test]
    fn settings_window_width_stays_bounded_across_all_tabs() {
        for zoom in [1.0, 1.5] {
            for tab in [
                SettingsTab::Build,
                SettingsTab::Editor,
                SettingsTab::Ai,
                SettingsTab::Ui,
                SettingsTab::RawJson,
            ] {
                run_tab_width_test(tab, false, zoom);
            }
            run_tab_width_test(SettingsTab::Ai, true, zoom);
        }
    }
}
