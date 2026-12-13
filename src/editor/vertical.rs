//! Vim-style vertical (column) multi-line editing and line/column coordinate helpers.

use super::VirtualCodeEditor;
use crate::shortcuts::AppAction;
use crate::{CCslipsApp, VerticalCursor};
use eframe::egui;

impl CCslipsApp {
    fn char_index_to_line_col(&self, index: usize) -> (usize, usize) {
        let line = self.editor.char_to_line(index);
        let col = index.saturating_sub(self.editor.line_to_char(line));
        (line, col)
    }

    pub fn line_col_to_char_index(&self, line_idx: usize, col: usize) -> usize {
        self.editor.line_col_to_char(line_idx, col)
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
                let active_idx = self.line_col_to_char_index(vc.active_line, vc.col);
                self.editor.set_cursor(active_idx, active_idx, true);
                ctx.memory_mut(|mem| mem.request_focus(editor_id));

                self.vertical_cursor = None;
                self.append_log("[SYSTEM] Vertical edit mode deactivated.");
            } else {
                let (_, cursor_index) = self.editor.cursor_range();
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
            return;
        }

        let mut vc = match self.vertical_cursor {
            Some(v) => v,
            None => return,
        };

        let mut clear_vc = false;
        let mut restore_focus = false;
        let mut cursor_moved = false;
        let mut text_changed = false;
        let total_lines = self.editor.line_count();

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
                        clear_vc = true;
                    }
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => match key {
                        egui::Key::Escape => {
                            clear_vc = true;
                            restore_focus = true;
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
                    },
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
            i.events = unhandled;
        });

        if clear_vc {
            let active_idx = self.line_col_to_char_index(vc.active_line, vc.col);
            self.editor.set_cursor(active_idx, active_idx, true);
            if restore_focus {
                ctx.memory_mut(|mem| mem.request_focus(editor_id));
            }
            self.vertical_cursor = None;
            self.append_log("[SYSTEM] Vertical edit mode deactivated.");
        } else {
            let new_total = self.editor.line_count();
            vc.anchor_line = vc.anchor_line.min(new_total.saturating_sub(1));
            vc.active_line = vc.active_line.min(new_total.saturating_sub(1));
            self.vertical_cursor = Some(vc);

            if text_changed || cursor_moved {
                self.last_vc_action_time = ctx.input(|i| i.time);
                self.scroll_to_vc = true;
                let active_idx = self.line_col_to_char_index(vc.active_line, vc.col);
                self.editor.set_cursor(active_idx, active_idx, false);
            }
        }
    }

    fn apply_vertical_line_edit(
        &mut self,
        vc: &VerticalCursor,
        mut edit_line: impl FnMut(&mut VirtualCodeEditor, usize, usize, usize),
    ) {
        let start_l = vc.anchor_line.min(vc.active_line);
        let end_l = vc
            .anchor_line
            .max(vc.active_line)
            .min(self.editor.line_count().saturating_sub(1));

        for line_idx in (start_l..=end_l).rev() {
            let line_start = self.editor.line_to_char(line_idx);
            let line_len = self.editor.line_len_chars_trimmed(line_idx);
            let col_pos = line_len.min(vc.col);
            edit_line(&mut self.editor, line_start, col_pos, line_len);
        }
    }

    fn apply_vertical_insert_text(&mut self, vc: &VerticalCursor, text: &str) -> usize {
        self.apply_vertical_line_edit(vc, |editor, line_start, col_pos, _| {
            let pos = line_start + col_pos;
            editor.replace_char_range(pos, pos, text, true);
        });
        vc.col + text.chars().count()
    }

    fn apply_vertical_backspace(&mut self, vc: &VerticalCursor) -> usize {
        if vc.col == 0 {
            return 0;
        }
        self.apply_vertical_line_edit(vc, |editor, line_start, col_pos, _| {
            if col_pos > 0 {
                let del_end = line_start + col_pos;
                editor.replace_char_range(del_end - 1, del_end, "", true);
            }
        });
        vc.col.saturating_sub(1)
    }
}
