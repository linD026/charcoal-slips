//! Vim-style vertical (column) multi-line editing and line/column coordinate helpers.

use super::{AltDragUpdate, VirtualCodeEditor};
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
                        if !i.modifiers.alt {
                            clear_vc = true;
                        }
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

    /// Applies an `Alt + drag` column-selection update emitted by [`VirtualCodeEditor`].
    ///
    /// Keeps vertical edit mode active when a multi-line drag completes, and collapses
    /// back to a normal single caret if the drag stayed on a single line.
    pub fn apply_alt_drag_update(
        &mut self,
        ctx: &egui::Context,
        editor_id: egui::Id,
        update: Option<AltDragUpdate>,
    ) {
        let Some(update) = update else {
            return;
        };

        let was_multiline = self
            .vertical_cursor
            .is_some_and(|v| v.anchor_line != v.active_line);
        let is_multiline = update.anchor_line != update.active_line;

        if update.stopped && !is_multiline {
            let active_idx = self.line_col_to_char_index(update.active_line, update.col);
            self.editor.set_cursor(active_idx, active_idx, false);
            self.vertical_cursor = None;
            if was_multiline {
                self.append_log("[SYSTEM] Vertical edit mode deactivated.");
            }
            return;
        }

        self.vertical_cursor = Some(VerticalCursor {
            anchor_line: update.anchor_line,
            active_line: update.active_line,
            col: update.col,
        });
        self.last_vc_action_time = ctx.input(|i| i.time);
        let active_idx = self.line_col_to_char_index(update.active_line, update.col);
        self.editor.set_cursor(active_idx, active_idx, false);

        if is_multiline && !was_multiline {
            self.append_log("[SYSTEM] Vertical edit mode activated.");
        }
        if update.stopped {
            ctx.memory_mut(|mem| mem.request_focus(editor_id));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_drag_preserves_column_across_blank_and_short_lines() {
        let ctx = egui::Context::default();
        let mut editor = VirtualCodeEditor::new();
        editor.set_text("abcdefghij\n\nxy\n0123456789");
        let origin = egui::pos2(0.0, 0.0);
        let theme = crate::config::SyntaxTheme {
            normal: "#D4D4D4".into(),
            command: "#56B6C2".into(),
            comment: "#98C379".into(),
            bracket: "#E5C07B".into(),
            math: "#C678DD".into(),
            label: "#5C6370".into(),
        };

        let mut results = Vec::new();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                editor.sync_style(14.0, ctx.pixels_per_point(), 600.0, 18.0, true, &theme, &[]);
                editor.ensure_offsets();
                let x_col6 = editor.rect_for_char(ui, origin, editor.row_height, 6).left();
                let y_line1 = origin.y + editor.line_y_offsets[1] + 2.0;
                let y_line2 = origin.y + editor.line_y_offsets[2] + 2.0;
                let y_line3 = origin.y + editor.line_y_offsets[3] + 2.0;
                let x_col1 = editor.rect_for_char(ui, origin, editor.row_height, 1).left();

                // Over blank line and shorter line past EOL: keep fallback_col = 6.
                results.push(editor.line_col_for_alt_drag(ui, origin, egui::pos2(x_col6, y_line1), 6));
                results.push(editor.line_col_for_alt_drag(ui, origin, egui::pos2(x_col6, y_line2), 6));
                // Over long line: resolves to the hit column (6).
                results.push(editor.line_col_for_alt_drag(ui, origin, egui::pos2(x_col6, y_line3), 6));
                // Over shorter line *inside* its text: tracks the pointer horizontally (col 1).
                results.push(editor.line_col_for_alt_drag(ui, origin, egui::pos2(x_col1, y_line2), 6));
            });
        });

        assert_eq!(results, vec![(1, 6), (2, 6), (3, 6), (2, 1)]);
    }
}
