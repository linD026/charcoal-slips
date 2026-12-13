use crate::config::CCslipsConfig;
use crate::pdf::BuildStatus;
use crate::shortcuts::AppAction;
use crate::{BuildEvent, CCslipsApp, VerticalCursor};
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::SystemTime;

/// Reads and parses a [`CCslipsConfig`] JSON file from `path`.
pub fn parse_config_from_path(path: &Path) -> Result<CCslipsConfig, String> {
    let data = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read '{}': {}", path.display(), e))?;
    serde_json::from_str::<CCslipsConfig>(&data)
        .map_err(|e| format!("Failed to parse '{}': {}", path.display(), e))
}

/// Serializes `cfg` as pretty JSON to `path`, creating parent directories if needed.
pub fn write_config_to_path(path: &Path, cfg: &CCslipsConfig) -> Result<Option<SystemTime>, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create config dir '{}': {}", parent.display(), e))?;
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("Failed to serialize config: {}", e))?;
    fs::write(path, json).map_err(|e| format!("Failed to write '{}': {}", path.display(), e))?;
    Ok(fs::metadata(path).and_then(|m| m.modified()).ok())
}

impl CCslipsApp {
    pub fn append_log(&mut self, message: &str) {
        self.terminal_log.push_str(message);
        self.terminal_log.push('\n');
    }

    pub fn save_current_file(&mut self) {
        if let Some(path) = self.current_file.clone() {
            match fs::write(&path, &self.editor_text) {
                Ok(_) => {
                    self.append_log(&format!("[FILE] 💾 Saved: {}", path.display()));
                    if path == self.config_path
                        || path.file_name() == self.config_path.file_name()
                    {
                        self.sync_config_from_disk_if_modified(None);
                    }
                }
                Err(e) => self.append_log(&format!("[ERROR] ❌ Save Failed: {}", e)),
            }
        }
    }

    /// Loads a new config file from `path`, making it the active `config_path` and refreshing
    /// the PDF viewer if PDF/workspace settings changed.
    pub fn load_config_from_path(
        &mut self,
        path: PathBuf,
        ctx: Option<&egui::Context>,
    ) -> Result<(), String> {
        let new_cfg = parse_config_from_path(&path)?;
        let mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
        let pdf_changed = pdf_settings_changed(&self.config, &new_cfg);
        self.config = new_cfg;
        self.config_path = path.clone();
        self.config_mtime = mtime;
        self.config_parse_error = false;
        self.append_log(&format!("[CONFIG] 📂 Loaded: {}", path.display()));
        if pdf_changed {
            if let Some(ctx) = ctx {
                self.reload_built_pdf(ctx);
            } else {
                self.pending_pdf_reload = true;
            }
        }
        Ok(())
    }

    /// Applies an edited `new_cfg` in memory, optionally persists it to `self.config_path`,
    /// and triggers a PDF reload when PDF/workspace fields changed.
    pub fn apply_config(
        &mut self,
        new_cfg: CCslipsConfig,
        ctx: Option<&egui::Context>,
        save_to_disk: bool,
    ) -> Result<(), String> {
        let pdf_changed = pdf_settings_changed(&self.config, &new_cfg);
        self.config = new_cfg;
        self.config_parse_error = false;
        if save_to_disk {
            let mtime = write_config_to_path(&self.config_path, &self.config)?;
            self.config_mtime = mtime;
            self.append_log(&format!(
                "[CONFIG] 💾 Saved: {}",
                self.config_path.display()
            ));
        }
        if pdf_changed {
            if let Some(ctx) = ctx {
                self.reload_built_pdf(ctx);
            } else {
                self.pending_pdf_reload = true;
            }
        }
        Ok(())
    }

    /// Persists `new_cfg` to `new_path` and switches `self.config_path` to `new_path`.
    pub fn save_config_as(
        &mut self,
        new_path: PathBuf,
        new_cfg: CCslipsConfig,
        ctx: Option<&egui::Context>,
    ) -> Result<(), String> {
        self.config_path = new_path;
        self.apply_config(new_cfg, ctx, true)
    }

    /// Reloads the active `self.config_path` if its modification time changed on disk.
    pub fn sync_config_from_disk_if_modified(&mut self, ctx: Option<&egui::Context>) {
        let disk_mtime = fs::metadata(&self.config_path)
            .and_then(|m| m.modified())
            .ok();
        if disk_mtime.is_none() || disk_mtime == self.config_mtime {
            return;
        }
        self.config_mtime = disk_mtime;

        match parse_config_from_path(&self.config_path) {
            Ok(disk_cfg) => {
                let pdf_changed = pdf_settings_changed(&self.config, &disk_cfg);
                self.config = disk_cfg;
                self.config_parse_error = false;
                if pdf_changed {
                    if let Some(ctx) = ctx {
                        self.reload_built_pdf(ctx);
                    } else {
                        self.pending_pdf_reload = true;
                    }
                }
            }
            Err(err) => {
                self.config_parse_error = true;
                self.append_log(&format!("[CONFIG] ❌ {}", err));
            }
        }
    }

    /// Writes `self.config_path` while preserving external disk edits made while running.
    pub fn save_config(&mut self) {
        if self.config_parse_error {
            return;
        }
        // If the config file on disk was edited externally since our last load/save,
        // merge disk build/ai/editor settings before writing runtime UI state back.
        let disk_mtime = fs::metadata(&self.config_path)
            .and_then(|m| m.modified())
            .ok();
        if disk_mtime.is_some() && disk_mtime != self.config_mtime {
            match parse_config_from_path(&self.config_path) {
                Ok(disk_cfg) => {
                    let last_file = self.config.editor.last_opened_file.clone();
                    let ui_state = self.config.ui.clone();
                    self.config = disk_cfg;
                    self.config.editor.last_opened_file = last_file;
                    self.config.ui.left_panel_width = ui_state.left_panel_width;
                    self.config.ui.right_panel_width = ui_state.right_panel_width;
                    self.config.ui.pdf_panel_width = ui_state.pdf_panel_width;
                    self.config.ui.show_left_panel = ui_state.show_left_panel;
                    self.config.ui.show_right_panel = ui_state.show_right_panel;
                    self.config.ui.show_pdf_panel = ui_state.show_pdf_panel;
                    self.config.ui.zoom_factor = ui_state.zoom_factor;
                    self.config.ui.dark_mode = ui_state.dark_mode;
                }
                Err(_) => {
                    self.config_parse_error = true;
                    return;
                }
            }
        }

        if let Ok(mtime) = write_config_to_path(&self.config_path, &self.config) {
            self.config_mtime = mtime;
        }
    }

    pub fn open_file(&mut self, path: PathBuf, _is_jump: bool) {
        if self.current_file.as_ref() != Some(&path) {
            if self.current_file.is_some() {
                self.save_current_file();
            }

            if let Ok(content) = fs::read_to_string(&path) {
                self.editor_text = content;
                self.current_file = Some(path.clone());
                self.config.editor.last_opened_file = Some(path.to_string_lossy().to_string());
                self.save_config();
            }
        }
    }

    pub fn close_file(&mut self) {
        if self.current_file.is_some() {
            self.save_current_file();
            self.editor_text.clear();
            self.current_file = None;
            self.config.editor.last_opened_file = None;
            self.save_config();
            self.append_log("[SYSTEM] 📁 Closed current file.");
        }
    }

    /// Resolves `build.pdf_path` relative to `build.working_directory` when non-empty.
    pub fn resolve_built_pdf_path(&self) -> Option<PathBuf> {
        let raw = self
            .config
            .build
            .pdf_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let p = Path::new(raw);
        if p.is_absolute() {
            Some(p.to_path_buf())
        } else {
            Some(Path::new(&self.config.build.working_directory).join(p))
        }
    }

    /// Syncs config from disk if modified, then loads or reloads the configured built PDF.
    pub fn reload_built_pdf(&mut self, ctx: &egui::Context) {
        self.sync_config_from_disk_if_modified(None);
        if let Some(pdf_path) = self.resolve_built_pdf_path() {
            self.pdf_state.load_or_reload(
                ctx,
                pdf_path,
                self.config.build.pdfium_lib_path.clone(),
            );
        } else {
            self.pdf_state.mark_unset_pdf();
        }
    }

    /// Converts the active `latex_editor` cursor offset into 1-based `(line, col)` and jumps the PDF.
    pub fn trigger_forward_synctex_from_editor(&mut self, ctx: &egui::Context, editor_id: egui::Id) {
        let Some(tex_file) = self.current_file.clone() else {
            self.pdf_state.synctex.status_msg = Some("Open a .tex file first".to_string());
            return;
        };
        let cursor_char_idx = egui::TextEdit::load_state(ctx, editor_id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| r.primary.index)
            .unwrap_or(0);
        let (line_0, col_0) = self.char_index_to_line_col(cursor_char_idx);
        let build_dir = PathBuf::from(&self.config.build.working_directory);
        self.config.ui.show_pdf_panel = true;
        self.pdf_state.trigger_forward_synctex(
            &tex_file,
            line_0 as u32 + 1,
            col_0 as u32 + 1,
            Some(&build_dir),
        );
    }

    /// Spawns `build.command` asynchronously on a background thread and updates `pdf_state.build_status`.
    pub fn execute_build(&mut self, ctx: &egui::Context) {
        if self.pdf_state.build_status == BuildStatus::Compiling {
            self.append_log("[BUILD] ⏳ Build already in progress.");
            return;
        }
        if self.config.build.auto_save_before_build {
            self.save_current_file();
        }
        let cmd = self.config.build.command.clone();
        let parts: Vec<String> = cmd.split_whitespace().map(ToOwned::to_owned).collect();
        if parts.is_empty() {
            return;
        }

        let working_dir = self.config.build.working_directory.clone();
        let tx = self.tx_build.clone();
        let ctx_clone = ctx.clone();

        self.append_log(&format!("[BUILD] 🔄 Executing: {}", cmd));
        self.pdf_state.build_status = BuildStatus::Compiling;
        self.pdf_state.waiting_for_build = true;
        ctx.request_repaint();

        thread::spawn(move || {
            let event = match Command::new(&parts[0])
                .args(&parts[1..])
                .current_dir(&working_dir)
                .output()
            {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
                    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
                    BuildEvent::Finished {
                        success: out.status.success(),
                        status_text: format!("{}", out.status),
                        stdout,
                        stderr,
                    }
                }
                Err(e) => BuildEvent::SpawnError(format!("{}", e)),
            };
            let _ = tx.send(event);
            ctx_clone.request_repaint();
        });
    }

    // ==========================================
    // VERTICAL EDIT (MULTI-CURSOR) LOGIC
    // ==========================================

    fn char_index_to_line_col(&self, index: usize) -> (usize, usize) {
        let mut current_idx = 0;
        for (line_idx, line) in self.editor_text.split('\n').enumerate() {
            let line_len = line.chars().count();
            if current_idx + line_len >= index {
                return (line_idx, index - current_idx);
            }
            current_idx += line_len + 1; // +1 accounts for the \n char
        }
        (0, 0)
    }

    pub fn line_col_to_char_index(&self, line_idx: usize, col: usize) -> usize {
        let mut abs_index = 0;
        for (i, line) in self.editor_text.split('\n').enumerate() {
            if i < line_idx {
                abs_index += line.chars().count() + 1;
            } else if i == line_idx {
                abs_index += line.chars().count().min(col);
                break;
            }
        }
        abs_index
    }

    pub fn handle_vertical_edit_input(&mut self, ctx: &egui::Context, editor_id: egui::Id) {
        let toggle_mode = self
            .shortcuts
            .check_action(ctx, AppAction::ToggleVerticalEdit);

        if toggle_mode {
            ctx.input_mut(|i| {
                i.events.retain(|e| match e {
                    egui::Event::Paste(_) => false,
                    egui::Event::Text(t) if t.eq_ignore_ascii_case("v") || t == "√" => false,
                    _ => true,
                });
            });

            if let Some(vc) = self.vertical_cursor {
                //  Restore the native cursor state to the active column before toggling off!
                let active_idx = self.line_col_to_char_index(vc.active_line, vc.col);
                if let Some(mut state) = egui::TextEdit::load_state(ctx, editor_id) {
                    let ccursor = egui::text::CCursor::new(active_idx);
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(ccursor)));
                    egui::TextEdit::store_state(ctx, editor_id, state);
                }
                // Request focus back to the editor immediately
                ctx.memory_mut(|mem| mem.request_focus(editor_id));

                self.vertical_cursor = None;
                self.append_log("[SYSTEM] Vertical edit mode deactivated.");
            } else {
                if let Some(state) = egui::TextEdit::load_state(ctx, editor_id) {
                    let cursor_index = state
                        .cursor
                        .char_range()
                        .map(|r| r.primary.index)
                        .unwrap_or(0);
                    let (line, col) = self.char_index_to_line_col(cursor_index);

                    self.vertical_cursor = Some(VerticalCursor {
                        anchor_line: line,
                        active_line: line,
                        col,
                    });
                    self.scroll_to_vc = true;
                    self.last_vc_action_time = ctx.input(|i| i.time);
                    self.append_log("[SYSTEM] Vertical edit mode activated.");
                }
            }
            return;
        }

        let mut vc = match self.vertical_cursor {
            Some(v) => v,
            None => return,
        };

        let mut clear_vc = false;
        let mut restore_focus = false; // Track if we need to manually refocus
        let mut cursor_moved = false;
        let mut text_changed = false;
        let total_lines = self.editor_text.split('\n').count().max(1);

        ctx.input_mut(|i| {
            let mut unhandled = Vec::new();
            for e in i.events.drain(..) {
                let mut consume = false;
                match &e {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } => {
                        clear_vc = true; // Click drops the block, but we let focus go where they clicked
                    }
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => {
                        match key {
                            egui::Key::Escape => {
                                clear_vc = true;
                                restore_focus = true; // Escape should keep focus on the editor!
                                consume = true;
                            }
                            egui::Key::ArrowUp => {
                                vc.active_line = vc.active_line.saturating_sub(1);
                                consume = true;
                                cursor_moved = true;
                            }
                            egui::Key::ArrowDown => {
                                vc.active_line =
                                    (vc.active_line + 1).min(total_lines.saturating_sub(1));
                                consume = true;
                                cursor_moved = true;
                            }
                            egui::Key::ArrowLeft => {
                                vc.col = vc.col.saturating_sub(1);
                                consume = true;
                                cursor_moved = true;
                            }
                            egui::Key::ArrowRight => {
                                vc.col += 1;
                                consume = true;
                                cursor_moved = true;
                            }
                            egui::Key::Backspace => {
                                vc.col = self.apply_vertical_backspace(&vc);
                                consume = true;
                                text_changed = true;
                                cursor_moved = true;
                            }
                            egui::Key::Enter => {
                                vc.col = self.apply_vertical_insert_text(&vc, "\n");
                                consume = true;
                                text_changed = true;
                                cursor_moved = true;
                            }
                            _ => {}
                        }
                    }
                    egui::Event::Text(text) => {
                        if !(text == "\t" && i.modifiers.alt) {
                            vc.col = self.apply_vertical_insert_text(&vc, text);
                            consume = true;
                            text_changed = true;
                            cursor_moved = true;
                        }
                    }
                    egui::Event::Paste(text) => {
                        vc.col = self.apply_vertical_insert_text(&vc, text);
                        consume = true;
                        text_changed = true;
                        cursor_moved = true;
                    }
                    _ => {}
                }
                if !consume {
                    unhandled.push(e);
                }
            }
            i.events = unhandled; // Put back any events we didn't eat
        });

        if clear_vc {
            // Restore the native cursor position before dropping the state
            let active_idx = self.line_col_to_char_index(vc.active_line, vc.col);
            if let Some(mut state) = egui::TextEdit::load_state(ctx, editor_id) {
                let ccursor = egui::text::CCursor::new(active_idx);
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(ccursor)));
                egui::TextEdit::store_state(ctx, editor_id, state);
            }

            // Force focus back if exited via keyboard
            if restore_focus {
                ctx.memory_mut(|mem| mem.request_focus(editor_id));
            }

            self.vertical_cursor = None;
            self.append_log("[SYSTEM] Vertical edit mode deactivated.");
        } else {
            let new_total = self.editor_text.split('\n').count().max(1);
            vc.anchor_line = vc.anchor_line.min(new_total.saturating_sub(1));
            vc.active_line = vc.active_line.min(new_total.saturating_sub(1));
            self.vertical_cursor = Some(vc);

            if text_changed || cursor_moved {
                self.last_vc_action_time = ctx.input(|i| i.time);
                self.scroll_to_vc = true;

                // Sync the hidden native cursor to keep logic aligned
                let active_idx = self.line_col_to_char_index(vc.active_line, vc.col);
                if let Some(mut state) = egui::TextEdit::load_state(ctx, editor_id) {
                    let ccursor = egui::text::CCursor::new(active_idx);
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(ccursor)));
                    egui::TextEdit::store_state(ctx, editor_id, state);
                }
            }
        }
    }

    fn apply_vertical_insert_text(&mut self, vc: &VerticalCursor, text: &str) -> usize {
        let lines: Vec<&str> = self.editor_text.split('\n').collect();
        let mut new_text = String::new();
        let resulting_col = vc.col + text.chars().count();

        let start_l = vc.anchor_line.min(vc.active_line);
        let end_l = vc.anchor_line.max(vc.active_line);

        for (idx, line) in lines.iter().enumerate() {
            if idx >= start_l && idx <= end_l {
                let char_count = line.chars().count();
                let insert_pos = char_count.min(vc.col);

                let (left, right) = split_at_char_index(line, insert_pos);
                new_text.push_str(left);
                new_text.push_str(text);
                new_text.push_str(right);
            } else {
                new_text.push_str(line);
            }
            if idx < lines.len() - 1 {
                new_text.push('\n');
            }
        }
        self.editor_text = new_text;
        resulting_col
    }

    fn apply_vertical_backspace(&mut self, vc: &VerticalCursor) -> usize {
        if vc.col == 0 {
            return 0;
        }
        let lines: Vec<&str> = self.editor_text.split('\n').collect();
        let mut new_text = String::new();
        let resulting_col = vc.col.saturating_sub(1);

        let start_l = vc.anchor_line.min(vc.active_line);
        let end_l = vc.anchor_line.max(vc.active_line);

        for (idx, line) in lines.iter().enumerate() {
            if idx >= start_l && idx <= end_l {
                let char_count = line.chars().count();
                let remove_pos = char_count.min(vc.col);

                if remove_pos > 0 {
                    let (left, right) = split_at_char_index(line, remove_pos);
                    let left_trimmed = slice_chars(left, 0, left.chars().count() - 1);
                    new_text.push_str(left_trimmed);
                    new_text.push_str(right);
                } else {
                    new_text.push_str(line);
                }
            } else {
                new_text.push_str(line);
            }
            if idx < lines.len() - 1 {
                new_text.push('\n');
            }
        }
        self.editor_text = new_text;
        resulting_col
    }

    // ==========================================
    // ACTION & SHORTCUT ROUTING
    // ==========================================
    pub fn process_shortcuts(&mut self, ctx: &egui::Context, editor_id: egui::Id) {
        let global_shortcuts = self.shortcuts.global.clone();
        for shortcut in global_shortcuts {
            if shortcut.consume(ctx) {
                match shortcut.action {
                    AppAction::SaveFile => {
                        self.save_current_file();
                        //self.execute_build(); // Ctrl+S handles both!
                    }
                    AppAction::CloseWindowOrFile => {
                        if self.current_file.is_some() {
                            self.close_file();
                            ctx.memory_mut(|mem| mem.surrender_focus(editor_id));
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    AppAction::ZoomIn => {
                        self.config.ui.zoom_factor =
                            (self.config.ui.zoom_factor + 0.1).clamp(0.5, 3.0);
                    }
                    AppAction::ZoomOut => {
                        self.config.ui.zoom_factor =
                            (self.config.ui.zoom_factor - 0.1).clamp(0.5, 3.0);
                    }
                    AppAction::ToggleSearch => {
                        if self.config.ui.show_pdf_panel
                            && (self.pdf_panel_hovered || self.pdf_search_has_focus)
                        {
                            self.pdf_state.search_open = true;
                            self.pdf_state.focus_search_input = true;
                        } else {
                            self.config.ui.show_left_panel = true;
                            self.search_state.is_active = true;
                            self.search_state.focus_find = true;
                            if let Some(state) = egui::TextEdit::load_state(ctx, editor_id) {
                                if let Some(range) = state.cursor.char_range() {
                                    let start = range.primary.index.min(range.secondary.index);
                                    let end = range.primary.index.max(range.secondary.index);
                                    if start != end {
                                        self.search_state.find_query = self
                                            .editor_text
                                            .chars()
                                            .skip(start)
                                            .take(end - start)
                                            .collect();
                                        self.perform_search(false, true);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // --- RESTORED LOGIC BELOW ---

        if self.pdf_state.search_open
            && (self.pdf_panel_hovered || self.pdf_search_has_focus || !self.search_state.is_active)
        {
            if self.shortcuts.check_action(ctx, AppAction::AbortOrClose) {
                self.pdf_state.search_open = false;
                self.pdf_state.metadata_cache.search_matches.clear();
            }
        } else if self.search_state.is_active && self.active_menu.is_none() {
            if self.shortcuts.check_action(ctx, AppAction::AbortOrClose) {
                self.search_state.is_active = false;
                self.search_state.matches.clear();
                ctx.memory_mut(|mem| mem.request_focus(editor_id));
            }
        }

        if self.shortcuts.check_action(ctx, AppAction::ForwardSyncTeX) {
            self.trigger_forward_synctex_from_editor(ctx, editor_id);
        }

        if self.shortcuts.check_action(ctx, AppAction::BoldText) {
            if let Some(mut state) = egui::TextEdit::load_state(ctx, editor_id) {
                if let Some(range) = state.cursor.char_range() {
                    let start_char = range.primary.index.min(range.secondary.index);
                    let end_char = range.primary.index.max(range.secondary.index);

                    let start_byte = self
                        .editor_text
                        .char_indices()
                        .nth(start_char)
                        .map(|(i, _)| i)
                        .unwrap_or(self.editor_text.len());
                    let end_byte = self
                        .editor_text
                        .char_indices()
                        .nth(end_char)
                        .map(|(i, _)| i)
                        .unwrap_or(self.editor_text.len());

                    if start_byte != end_byte {
                        // Wraps selected text in \textbf{}
                        let selected = self.editor_text[start_byte..end_byte].to_string();
                        let replacement = format!("\\textbf{{{}}}", selected);
                        self.editor_text
                            .replace_range(start_byte..end_byte, &replacement);

                        let new_char_pos = start_char + replacement.chars().count();
                        let ccursor = egui::text::CCursor::new(new_char_pos);
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::one(ccursor)));
                        egui::TextEdit::store_state(ctx, editor_id, state);
                    } else {
                        // Inserts empty \textbf{} and puts cursor inside the braces
                        let replacement = "\\textbf{}";
                        self.editor_text.insert_str(start_byte, replacement);

                        let new_char_pos = start_char + 8; // length of "\textbf{"
                        let ccursor = egui::text::CCursor::new(new_char_pos);
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::one(ccursor)));
                        egui::TextEdit::store_state(ctx, editor_id, state);
                    }
                }
            }
        }
    }
}

/// Returns `true` if any setting affecting which PDF or PDFium binary is loaded changed.
fn pdf_settings_changed(a: &CCslipsConfig, b: &CCslipsConfig) -> bool {
    a.build.pdf_path != b.build.pdf_path
        || a.build.working_directory != b.build.working_directory
        || a.build.pdfium_lib_path != b.build.pdfium_lib_path
}

// Helpers for safe multi-byte unicode string slicing
fn split_at_char_index(s: &str, char_idx: usize) -> (&str, &str) {
    let byte_idx = s
        .char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    s.split_at(byte_idx)
}

fn slice_chars(s: &str, start: usize, end: usize) -> &str {
    let start_byte = s
        .char_indices()
        .nth(start)
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    let end_byte = s.char_indices().nth(end).map(|(i, _)| i).unwrap_or(s.len());
    &s[start_byte..end_byte]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_config_write_and_parse_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("nested/paper_config.json");

        let mut cfg = CCslipsConfig::default();
        cfg.build.pdf_path = Some("paper.pdf".to_string());
        cfg.build.command = "latexmk -pdf main.tex".to_string();
        cfg.editor.font_size = 14.5;

        let mtime = write_config_to_path(&cfg_path, &cfg).expect("write config");
        assert!(mtime.is_some());

        let loaded = parse_config_from_path(&cfg_path).expect("parse config");
        assert_eq!(loaded.build.pdf_path.as_deref(), Some("paper.pdf"));
        assert_eq!(loaded.build.command, "latexmk -pdf main.tex");
        assert!((loaded.editor.font_size - 14.5).abs() < 1e-4);
        assert!(pdf_settings_changed(&CCslipsConfig::default(), &loaded));
    }

    #[test]
    fn parse_config_rejects_invalid_json() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("broken.json");
        fs::write(&cfg_path, "{ not valid json").unwrap();

        let err = parse_config_from_path(&cfg_path).unwrap_err();
        assert!(err.contains("Failed to parse"));
        assert_eq!(fs::read_to_string(&cfg_path).unwrap(), "{ not valid json");
    }
}
