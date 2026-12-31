mod ai;
mod autocomplete;
mod config;
mod db;
mod editor;
mod fileops;
mod monitor;
mod pdf;
mod perf;
mod search;
mod shortcuts;
mod text_diff;
mod ui;
mod utils;

use ai::*;
use autocomplete::*;
use config::{CCslipsConfig, parse_hex};
use search::*;

use fileops::{FileEventKind, FileOperation};
use pdf::{BuildStatus, PdfViewerState};
use shortcuts::ShortcutRegistry;
use ui::windows::settings::SettingsState;

use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Instant, SystemTime};

pub const CONFIG_PATH: &str = ".ccslips/config_charcoal_slips.json";
pub const DB_PATH: &str = ".ccslips/ccslips.db";

const APP_ICON_PNG: &[u8] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/static/app_icon.png"));

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RightTab {
    Chat,
    Terminal,
    Monitor,
    Perf,
}

/// Result emitted by the background build thread upon process completion or spawn failure.
pub enum BuildEvent {
    Finished {
        success: bool,
        status_text: String,
        stdout: String,
        stderr: String,
    },
    SpawnError(String),
}

#[derive(Clone, Copy, Debug)]
pub struct VerticalCursor {
    pub anchor_line: usize,
    pub active_line: usize,
    pub col: usize,
}

pub struct CCslipsApp {
    pub config: CCslipsConfig,
    /// Active config file path (defaults to `CONFIG_PATH`, changeable via Settings).
    pub config_path: PathBuf,
    /// Last observed modification timestamp of `config_path` to avoid clobbering external edits.
    pub config_mtime: Option<SystemTime>,
    /// Guards against overwriting a malformed config file on exit.
    pub config_parse_error: bool,
    pub last_config_check: Instant,
    /// Triggers a PDF reload on the next `update()` frame after saving `CONFIG_PATH` in the editor.
    pub pending_pdf_reload: bool,
    pub current_file: Option<PathBuf>,
    pub editor: editor::VirtualCodeEditor,
    pub terminal_log: String,
    pub active_right_tab: RightTab,
    pub chat: chat::ChatState,
    pub tx_ai: Sender<AiEvent>,
    pub rx_ai: Receiver<AiEvent>,
    pub tx_build: Sender<BuildEvent>,
    pub rx_build: Receiver<BuildEvent>,
    pub jump_request: Option<(usize, usize)>,

    pub pdf_state: PdfViewerState,
    pub general_panel: ui::panels::general::GeneralPanelState,

    pub workspace_intel: WorkspaceIntelState,
    pub active_menu: Option<CompletionMenuState>,
    pub dismissed_prefix: Option<String>,
    pub hover_card: Option<autocomplete::editor_overlay::HoverCardState>,

    pub search_state: SearchState,

    // Keyboard Driven State
    pub vertical_cursor: Option<VerticalCursor>,
    pub scroll_to_vc: bool,
    pub last_vc_action_time: f64,

    pub shortcuts: ShortcutRegistry,
    pub tag_stack: shortcuts::TagStack,

    // Help, Settings & Tools Window States
    pub show_help_window: bool,
    pub show_tools_window: bool,
    pub settings_state: SettingsState,
    pub perf_panel: ui::panels::tabs::perf::PerfPanelState,
    pub frame_was_edit: bool,

    // FIle Operation States
    pub active_file_op: FileOperation,
    pub file_op_input: String,
    pub file_sync: fileops::OpenFileSyncState,
}

impl CCslipsApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let config_path = PathBuf::from(CONFIG_PATH);

        let mut config_parse_error = false;
        let mut startup_err: Option<String> = None;
        let config = match fs::read_to_string(&config_path) {
            Ok(data) => match serde_json::from_str(&data) {
                Ok(cfg) => cfg,
                Err(err) => {
                    config_parse_error = true;
                    startup_err = Some(format!(
                        "[CONFIG] ❌ Failed to parse {}: {} (using defaults without overwriting file)",
                        config_path.display(),
                        err
                    ));
                    CCslipsConfig::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let default_cfg = CCslipsConfig::default();
                let _ = config::write_config_to_path(&config_path, &default_cfg);
                default_cfg
            }
            Err(err) => {
                config_parse_error = true;
                startup_err = Some(format!(
                    "[CONFIG] ❌ Failed to read {}: {} (using defaults without overwriting file)",
                    config_path.display(),
                    err
                ));
                CCslipsConfig::default()
            }
        };
        let config_mtime = fs::metadata(&config_path).and_then(|m| m.modified()).ok();

        let (tx_ai, rx_ai) = channel();
        let (tx_build, rx_build) = channel();

        let mut app = Self {
            config,
            config_path,
            config_mtime,
            config_parse_error,
            last_config_check: Instant::now(),
            pending_pdf_reload: false,
            current_file: None,
            editor: editor::VirtualCodeEditor::new(),
            terminal_log: String::new(),
            active_right_tab: RightTab::Chat,
            chat: chat::ChatState::new(),
            tx_ai,
            rx_ai,
            tx_build,
            rx_build,
            jump_request: None,
            pdf_state: PdfViewerState::new(),
            general_panel: ui::panels::general::GeneralPanelState::new(),
            active_menu: None,
            dismissed_prefix: None,
            hover_card: None,
            workspace_intel: WorkspaceIntelState::new(),
            search_state: SearchState::default(),
            vertical_cursor: None,
            scroll_to_vc: false,
            last_vc_action_time: 0.0,
            shortcuts: ShortcutRegistry::new(),
            tag_stack: shortcuts::TagStack::default(),
            show_help_window: false,
            show_tools_window: false,
            settings_state: SettingsState::default(),
            perf_panel: ui::panels::tabs::perf::PerfPanelState::default(),
            frame_was_edit: false,
            active_file_op: FileOperation::None,
            file_op_input: String::new(),
            file_sync: fileops::OpenFileSyncState::new(),
        };
        app.append_log("[SYSTEM] Charcoal Slips Editor Initialized.");
        if let Some(font_name) = ui::theme::install_system_fallback_font(&cc.egui_ctx) {
            app.append_log(&format!(
                "[SYSTEM] Loaded Unicode fallback font: {}",
                font_name
            ));
        }
        if let Some(err) = startup_err {
            app.append_log(&err);
        }

        if let Some(last_file) = &app.config.editor.last_opened_file.clone() {
            let path = PathBuf::from(last_file);
            if path.exists()
                && path.is_file()
                && let Ok(content) = fs::read_to_string(&path)
            {
                app.editor.set_text(&content);
                app.current_file = Some(path.clone());
                app.record_open_file_snapshot(&path, &content);
                app.append_log(&format!("[SYSTEM] 📂 Restored session: {}", path.display()));
            }
        }
        app.restore_editor_session();

        app.chat
            .memory
            .update_limits(app.config.ai.pmm_max_messages, app.config.ai.pmm_max_chars);
        match ai::sessions::load_or_init_sessions(Path::new(DB_PATH)) {
            Ok((active, list)) => {
                app.chat.selected_session_id = active.id.clone();
                app.chat.active_session = active;
                app.chat.sessions_list = list;
            }
            Err(err) => app.append_log(&format!("[AI] Failed to load sessions DB: {}", err)),
        }
        let startup_sid = app.chat.active_session.id.clone();
        match ai::pmm::db::load_pmm_for_session(
            Path::new(DB_PATH),
            &startup_sid,
            &mut app.chat.memory,
        ) {
            Ok(n) if n > 0 => {
                app.chat.restore_entries_from_memory();
                app.append_log(&format!(
                    "[AI] Loaded {} PMM message(s) for session '{}' from {}",
                    n, app.chat.active_session.title, DB_PATH
                ));
            }
            Ok(_) => {}
            Err(err) => app.append_log(&format!("[AI] Failed to load PMM DB: {}", err)),
        }

        let wd = PathBuf::from(&app.config.build.working_directory);
        match app.workspace_intel.auto_scan.load_for_workspace(
            Path::new(DB_PATH),
            &wd,
            &app.config.editor.autocomplete_scan_dirs,
            &cc.egui_ctx,
        ) {
            Ok(Some(n)) => app.append_log(&format!(
                "[AUTO] Loaded {} macro completion(s) from {}",
                n, DB_PATH
            )),
            Ok(None) => {
                app.append_log("[AUTO] First workspace open: scanning macro definitions...")
            }
            Err(err) => app.append_log(&format!("[AUTO] Failed to load autocomplete DB: {}", err)),
        }

        if app.general_panel.find_pdf_tab().is_some() {
            app.reload_active_pdf(&cc.egui_ctx);
        }

        app
    }
}

impl CCslipsApp {
    /// Appends a log line to the terminal buffer, capping total size so UI rendering stays bounded.
    pub fn append_log(&mut self, message: &str) {
        const MAX_LOG_BYTES: usize = 256 * 1024;
        self.terminal_log.push_str(message);
        self.terminal_log.push('\n');
        if self.terminal_log.len() > MAX_LOG_BYTES {
            let mut cut = self.terminal_log.len() - MAX_LOG_BYTES;
            while cut < self.terminal_log.len() && !self.terminal_log.is_char_boundary(cut) {
                cut += 1;
            }
            if let Some(nl) = self.terminal_log[cut..].find('\n') {
                cut += nl + 1;
            }
            self.terminal_log.drain(..cut);
        }
    }
}

impl eframe::App for CCslipsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        perf::begin_frame();
        self.frame_was_edit = false;
        let _g_frame = crate::perf_scope!("frame.update");

        if self.last_config_check.elapsed().as_millis() >= 500 {
            self.last_config_check = Instant::now();
            self.sync_config_from_disk_if_modified(Some(ctx));
        }
        if self.pending_pdf_reload {
            self.pending_pdf_reload = false;
            if self.general_panel.find_pdf_tab().is_some()
                && (self.pdf_state.doc_path.is_none() || self.is_loaded_pdf_built())
            {
                self.reload_built_pdf(ctx);
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            let close_ok = self.save_all_open_editors();
            if !close_ok {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.request_repaint();
            } else {
                // Always capture session positions and save config (preserving external disk edits)
                self.capture_editor_session();
                self.save_config();
                // Stop any active/pending AI workers immediately before saving active session and pruning notes.
                self.flush_pending_session_meta_edits(ctx);
                self.chat.cancel_all();
                self.sync_active_session_pmm(false);
                if let Err(err) = ai::sessions::save_active_session(
                    Path::new(DB_PATH),
                    &self.chat.active_session,
                    &self.chat.memory,
                    true,
                ) {
                    eprintln!("[AI] Failed to save active session: {}", err);
                    self.append_log(&format!("[AI] Failed to save active session: {}", err));
                }
                if let Err(err) = self
                    .workspace_intel
                    .auto_scan
                    .save_if_dirty(Path::new(DB_PATH))
                {
                    eprintln!("[AUTO] Failed to save autocomplete DB: {}", err);
                    self.append_log(&format!("[AUTO] Failed to save autocomplete DB: {}", err));
                }
                if let Some(canon_root) = self.canonical_workspace_root()
                    && let Err(err) = ai::subagent_notes::prune_session_tasks(
                        &canon_root,
                        self.chat.active_session_id(),
                    )
                {
                    eprintln!("[AI] Failed to prune session sub-agent notes: {}", err);
                }
            }
        }

        {
            let _g_vis = crate::perf_scope!("frame.visuals");
            let active_theme = self.config.ui.active_theme();
            let is_dark = self.config.ui.dark_mode;
            let zoom_bits = self.config.ui.zoom_factor.to_bits();
            let cache_id = egui::Id::new("ccslips_applied_visuals_key");
            let needs_visuals_update = ctx.data(|d| {
                !matches!(
                    d.get_temp::<(bool, u32, config::ThemeConfig)>(cache_id),
                    Some((prev_dark, prev_zoom, ref prev_theme))
                        if prev_dark == is_dark
                            && prev_zoom == zoom_bits
                            && prev_theme == active_theme
                )
            });
            if needs_visuals_update {
                let active_ui = &active_theme.ui;
                let bg_color = parse_hex(&active_ui.bg_color);
                let ui_selection_bg = parse_hex(&active_ui.ui_selection_bg);
                let ui_selection_text = parse_hex(&active_ui.ui_selection_text);
                let cursor_color = parse_hex(&active_ui.cursor);

                let mut visuals = if is_dark {
                    egui::Visuals::dark()
                } else {
                    egui::Visuals::light()
                };

                let c_cfg = active_theme.citadel.clone().unwrap_or_else(|| {
                    if is_dark {
                        config::CitadelTheme::gilded_bastion()
                    } else {
                        config::CitadelTheme::alabaster_citadel()
                    }
                });
                let c = ui::theme::ResolvedCitadel::from_config_with_mode(&c_cfg, is_dark);
                let _ = bg_color;
                ui::theme::apply_visuals(&mut visuals, &c);
                visuals.selection.bg_fill = ui_selection_bg;
                visuals.selection.stroke.color = ui_selection_text;
                visuals.text_cursor.color = cursor_color;

                ctx.set_visuals(visuals);
                ctx.style_mut(|style| {
                    use egui::{FontFamily, FontId, TextStyle};
                    style.text_styles = [
                        (
                            TextStyle::Heading,
                            FontId::new(18.0, FontFamily::Proportional),
                        ),
                        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
                        (
                            TextStyle::Button,
                            FontId::new(13.5, FontFamily::Proportional),
                        ),
                        (
                            TextStyle::Monospace,
                            FontId::new(13.5, FontFamily::Monospace),
                        ),
                        (
                            TextStyle::Small,
                            FontId::new(12.0, FontFamily::Proportional),
                        ),
                    ]
                    .into();
                });
                ctx.set_zoom_factor(self.config.ui.zoom_factor);
                ctx.data_mut(|d| {
                    d.insert_temp(cache_id, (is_dark, zoom_bits, active_theme.clone()));
                });
            }
        }

        // ==========================================
        // ACTION & SHORTCUT ROUTING
        // ==========================================
        let editor_id = egui::Id::new("latex_editor");
        {
            let _g_sc = crate::perf_scope!("frame.shortcuts");
            self.process_shortcuts(ctx, editor_id);
        }

        while let Ok(ai_evt) = self.rx_ai.try_recv() {
            if matches!(ai_evt, ai::AiEvent::SubagentNotesSaved { .. }) {
                ui::windows::sessions::invalidate_notes_count_cache(ctx);
            }
            let is_done = matches!(
                ai_evt,
                ai::AiEvent::Finished {
                    status: ai::AiStatus::Done,
                    ..
                }
            );
            let summary_saved_id = match &ai_evt {
                ai::AiEvent::SessionSummaryFinished {
                    session_id,
                    request_id,
                    cancelled,
                    result: Ok(_),
                } if self
                    .chat
                    .should_accept_summary(session_id, *request_id, *cancelled) =>
                {
                    Some(session_id.clone())
                }
                _ => None,
            };
            if let Some((is_err, msg)) = self.chat.handle_event(ai_evt) {
                self.append_log(&msg);
                if is_err && msg.contains("Failed:") {
                    self.config.ui.show_right_panel = true;
                    self.active_right_tab = RightTab::Chat;
                }
            }
            if let Some(sid) = summary_saved_id
                && let Some(meta) = self
                    .chat
                    .sessions_list
                    .iter()
                    .find(|s| s.id == sid)
                    .or_else(|| {
                        (self.chat.active_session.id == sid).then_some(&self.chat.active_session)
                    })
                && let Err(err) = ai::sessions::update_session_meta(Path::new(DB_PATH), meta)
            {
                self.append_log(&format!("[AI] Failed to persist summarized session: {err}"));
            }
            if is_done && !self.chat.is_compressing {
                let has_doc = self.focused_editor_refs().0.is_some();
                let has_ws = !self.config.build.working_directory.trim().is_empty();
                let usage = self.chat.context_usage(&self.config.ai, has_doc, has_ws);
                let has_uncompressed = !self.chat.memory.uncompressed_messages().is_empty();
                if usage.should_auto_compress(has_uncompressed) {
                    ai::chat::compress_pmm_memory(
                        &mut self.chat,
                        self.config.ai.clone(),
                        self.tx_ai.clone(),
                        ctx.clone(),
                    );
                    self.append_log(&format!(
                        "[AI] Auto-compressing PMM context ({:.1}% of {} tokens)",
                        usage.usage_pct,
                        ai::pmm::memory::format_tokens(usage.limit_tokens)
                    ));
                }
            }
        }

        while let Ok(build_evt) = self.rx_build.try_recv() {
            self.pdf_state.waiting_for_build = false;
            match build_evt {
                BuildEvent::Finished {
                    success,
                    status_text,
                    stdout,
                    stderr,
                } => {
                    if success {
                        self.append_log("[SUCCESS] ✅ Build Completed.");
                        self.pdf_state.build_status = BuildStatus::Success;
                        // Never auto-open a closed PDF tab or clobber a non-built workspace PDF.
                        if self.general_panel.find_pdf_tab().is_some() && self.is_loaded_pdf_built()
                        {
                            self.reload_built_pdf(ctx);
                        }
                        self.notify_file_event(FileEventKind::Built, None);
                    } else {
                        self.append_log(&format!("[ERROR] ❌ Build Failed: {}", status_text));
                        self.pdf_state.build_status = BuildStatus::Failed(status_text);
                        self.config.ui.show_right_panel = true;
                        self.active_right_tab = RightTab::Terminal;
                    }
                    if !stdout.is_empty() {
                        self.append_log(&format!("[STDOUT]\n{}", stdout));
                    }
                    if !stderr.is_empty() {
                        self.append_log(&format!("[STDERR]\n{}", stderr));
                    }
                }
                BuildEvent::SpawnError(err) => {
                    self.append_log(&format!("[ERROR] ❌ Pipeline failed: {}", err));
                    self.pdf_state.build_status = BuildStatus::Failed(err);
                    self.config.ui.show_right_panel = true;
                    self.active_right_tab = RightTab::Terminal;
                }
            }
        }

        // Poll non-blocking background workspace scan results.
        self.workspace_intel.poll_and_update(
            ctx,
            std::path::Path::new(&self.config.build.working_directory),
            &self.config.editor.bib_dir,
        );
        if let Some(n) = self.workspace_intel.auto_scan.poll() {
            self.append_log(&format!("[AUTO] Indexed {} macro completion(s).", n));
        }

        // --- RENDER PIPELINE ---
        // Render global toolbar first across full width, then side panels from outside in, then editor.
        {
            let _g = crate::perf_scope!("panel.toolbar");
            self.render_global_toolbar(ctx);
        }
        {
            let _g = crate::perf_scope!("panel.left_tree");
            self.render_left_panel(ctx);
        }
        {
            let _g = crate::perf_scope!("panel.right");
            self.render_right_panel(ctx);
        }
        {
            let _g = crate::perf_scope!("panel.general");
            self.render_general_panel(ctx);
        }
        self.render_central_panel(ctx);

        // Apply any inverse SyncTeX jump requested from the PDF panel.
        if let Some(inv) = self.pdf_state.synctex.pending_inverse_jump.take() {
            let target_path = if inv.file.is_absolute() || inv.file.exists() {
                inv.file
            } else {
                PathBuf::from(&self.config.build.working_directory).join(&inv.file)
            };
            if self.open_file(target_path, true) {
                let mut char_idx = self.line_col_to_char_index(
                    inv.line.saturating_sub(1) as usize,
                    inv.column.saturating_sub(1) as usize,
                );
                if !inv.used_fallback {
                    // SyncTeX inverse hits can land mid-word; step back to the start of that word on the line.
                    let (line_start, line_prefix) = self.editor.current_line_prefix(char_idx);
                    let chars: Vec<char> = line_prefix.chars().collect();
                    let mut local = chars.len();
                    while local > 0 {
                        let prev = chars[local - 1];
                        if prev.is_alphanumeric() || prev == '_' || prev == '-' {
                            local -= 1;
                        } else {
                            break;
                        }
                    }
                    char_idx = line_start + local;
                }
                // Place cursor at the start of the matched word/sentence without selecting text.
                self.jump_request = Some((char_idx, char_idx));
                ctx.memory_mut(|m| m.request_focus(editor_id));
            }
        }

        // Render Floating Overlays (Always Last!)
        self.render_help_window(ctx);
        self.render_tools_window(ctx);
        self.render_subagent_notes_window(ctx);
        self.render_sessions_window(ctx);
        self.render_context_window(ctx);
        self.render_settings_window(ctx);
        self.render_search_window(ctx);
        self.render_file_operation_modal(ctx);

        drop(_g_frame);
        perf::end_frame(self.frame_was_edit);
    }
}

fn load_app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(APP_ICON_PNG).expect("embedded app icon PNG must be valid")
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        hardware_acceleration: eframe::HardwareAcceleration::Preferred,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1400.0, 900.0])
            .with_app_id("ccslips")
            .with_icon(load_app_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "Charcoal Slips",
        //eframe::NativeOptions::default(),
        options,
        Box::new(|cc| Box::new(CCslipsApp::new(cc))),
    )
}
