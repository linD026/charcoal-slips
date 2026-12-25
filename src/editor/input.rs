//! Keyboard, clipboard, IME, and word/line navigation input handling for [`VirtualCodeEditor`].

use super::VirtualCodeEditor;
use eframe::egui;

impl VirtualCodeEditor {
    /// Installs `egui` focus-lock filters when `has_focus` and processes all text, clipboard,
    /// IME, undo/redo, and caret navigation events for the current frame.
    ///
    /// Returns `true` if `self.rope` was mutated on this frame.
    pub(crate) fn handle_keyboard_and_clipboard(
        &mut self,
        ui: &mut egui::Ui,
        editor_id: egui::Id,
        has_focus: bool,
        visible_line_count: usize,
    ) -> bool {
        if !has_focus {
            return false;
        }

        ui.ctx().memory_mut(|m| {
            m.set_focus_lock_filter(
                editor_id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: false,
                },
            );
        });

        let mut window_just_focused = false;
        let events = ui.input(|i| {
            if i.events.is_empty() {
                return Vec::new();
            }
            for e in &i.events {
                if let egui::Event::WindowFocused(true) = e {
                    window_just_focused = true;
                }
            }
            i.events.clone()
        });
        if events.is_empty() {
            return false;
        }

        let mut changed = false;

        for event in events {
            match event {
                egui::Event::Copy => {
                    let (s, e) = self.selection_bounds();
                    if s < e {
                        ui.ctx().copy_text(self.slice_chars_string(s, e));
                    }
                }
                egui::Event::Cut => {
                    let (s, e) = self.selection_bounds();
                    if s < e {
                        ui.ctx().copy_text(self.slice_chars_string(s, e));
                        self.replace_char_range(s, e, "", true);
                        changed = true;
                    }
                }
                egui::Event::Paste(text) => {
                    if !text.is_empty() {
                        let (s, e) = self.selection_bounds();
                        self.replace_char_range(s, e, &text, true);
                        changed = true;
                    }
                }
                egui::Event::Text(text) => {
                    if text.is_empty()
                        || (text == "\t" && window_just_focused)
                        || text
                            .chars()
                            .all(|c| c.is_control() && c != '\n' && c != '\t')
                    {
                        continue;
                    }
                    let (s, e) = self.selection_bounds();
                    self.replace_char_range(s, e, &text, true);
                    changed = true;
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if self.handle_key_event(
                        ui,
                        key,
                        modifiers,
                        window_just_focused,
                        visible_line_count,
                    ) {
                        changed = true;
                    }
                }
                _ => {}
            }
        }

        changed
    }

    fn handle_key_event(
        &mut self,
        ui: &mut egui::Ui,
        key: egui::Key,
        modifiers: egui::Modifiers,
        window_just_focused: bool,
        visible_line_count: usize,
    ) -> bool {
        if modifiers.command {
            match key {
                egui::Key::A => {
                    self.set_cursor(0, self.len_chars(), false);
                    return false;
                }
                egui::Key::Z if modifiers.shift => return self.redo(),
                egui::Key::Z => return self.undo(),
                egui::Key::Y => return self.redo(),
                _ => {}
            }
        }

        // Ignore Alt+Tab / Alt-modified navigation when switching OS windows.
        if modifiers.alt {
            return false;
        }

        match key {
            egui::Key::Enter if !modifiers.command => {
                let (s, e) = self.selection_bounds();
                self.replace_char_range(s, e, "\n", true);
                true
            }
            egui::Key::Tab if !window_just_focused && !modifiers.command => {
                let (s, e) = self.selection_bounds();
                self.replace_char_range(s, e, "\t", true);
                true
            }
            egui::Key::Backspace => {
                let (s, e) = self.selection_bounds();
                if s < e {
                    self.replace_char_range(s, e, "", true);
                    true
                } else if s > 0 {
                    let del_start = if modifiers.command {
                        self.prev_word_boundary(s)
                    } else {
                        s - 1
                    };
                    self.replace_char_range(del_start, s, "", true);
                    true
                } else {
                    false
                }
            }
            egui::Key::Delete => {
                let (s, e) = self.selection_bounds();
                if s < e {
                    self.replace_char_range(s, e, "", true);
                    true
                } else if e < self.len_chars() {
                    let del_end = if modifiers.command {
                        self.next_word_boundary(e)
                    } else {
                        e + 1
                    };
                    self.replace_char_range(e, del_end, "", true);
                    true
                } else {
                    false
                }
            }
            egui::Key::ArrowLeft => {
                self.move_horizontal(false, modifiers.shift, modifiers.command);
                false
            }
            egui::Key::ArrowRight => {
                self.move_horizontal(true, modifiers.shift, modifiers.command);
                false
            }
            egui::Key::ArrowUp => {
                self.move_vertical(ui, -1, modifiers.shift);
                false
            }
            egui::Key::ArrowDown => {
                self.move_vertical(ui, 1, modifiers.shift);
                false
            }
            egui::Key::PageUp => {
                let jump = -(visible_line_count.max(1) as isize);
                self.move_vertical(ui, jump, modifiers.shift);
                false
            }
            egui::Key::PageDown => {
                let jump = visible_line_count.max(1) as isize;
                self.move_vertical(ui, jump, modifiers.shift);
                false
            }
            egui::Key::Home => {
                let target = if modifiers.command {
                    0
                } else {
                    let line = self.char_to_line(self.head_char);
                    self.line_to_char(line)
                };
                self.move_head(target, modifiers.shift);
                false
            }
            egui::Key::End => {
                let target = if modifiers.command {
                    self.len_chars()
                } else {
                    let line = self.char_to_line(self.head_char);
                    self.line_to_char(line) + self.line_len_chars_trimmed(line)
                };
                self.move_head(target, modifiers.shift);
                false
            }
            _ => false,
        }
    }

    fn move_head(&mut self, new_head: usize, keep_anchor: bool) {
        let clamped = new_head.min(self.len_chars());
        self.head_char = clamped;
        if !keep_anchor {
            self.anchor_char = clamped;
        }
        self.preferred_x = None;
        self.scroll_to_cursor = true;
    }

    fn move_horizontal(&mut self, right: bool, shift: bool, word: bool) {
        let (s, e) = self.selection_bounds();
        if !shift && s < e && !word {
            let target = if right { e } else { s };
            self.move_head(target, false);
            return;
        }

        let target = if word {
            if right {
                self.next_word_boundary(self.head_char)
            } else {
                self.prev_word_boundary(self.head_char)
            }
        } else if right {
            (self.head_char + 1).min(self.len_chars())
        } else {
            self.head_char.saturating_sub(1)
        };
        self.move_head(target, shift);
    }

    fn move_vertical(&mut self, ui: &egui::Ui, delta_lines: isize, shift: bool) {
        let cur_line = self.char_to_line(self.head_char);
        let cur_col = self.head_char.saturating_sub(self.line_to_char(cur_line));
        let cur_galley = self.ensure_line_galley(ui, cur_line);
        let cur_cursor = cur_galley.from_ccursor(egui::text::CCursor::new(cur_col));

        let x_target = self
            .preferred_x
            .unwrap_or_else(|| cur_galley.pos_from_cursor(&cur_cursor).min.x);

        // Step within wrapped visual rows of the current logical line before crossing lines.
        if delta_lines == -1 && cur_cursor.rcursor.row > 0 {
            let target_row_y = cur_galley.rows[cur_cursor.rcursor.row - 1].rect.center().y;
            let next_c = cur_galley.cursor_from_pos(egui::vec2(x_target, target_row_y));
            let col = next_c
                .ccursor
                .index
                .min(self.line_len_chars_trimmed(cur_line));
            let new_head = self.line_to_char(cur_line) + col;
            self.head_char = new_head;
            if !shift {
                self.anchor_char = new_head;
            }
            self.preferred_x = Some(x_target);
            self.scroll_to_cursor = true;
            return;
        }
        if delta_lines == 1 && cur_cursor.rcursor.row + 1 < cur_galley.rows.len() {
            let target_row_y = cur_galley.rows[cur_cursor.rcursor.row + 1].rect.center().y;
            let next_c = cur_galley.cursor_from_pos(egui::vec2(x_target, target_row_y));
            let col = next_c
                .ccursor
                .index
                .min(self.line_len_chars_trimmed(cur_line));
            let new_head = self.line_to_char(cur_line) + col;
            self.head_char = new_head;
            if !shift {
                self.anchor_char = new_head;
            }
            self.preferred_x = Some(x_target);
            self.scroll_to_cursor = true;
            return;
        }

        let target_line = if delta_lines < 0 {
            cur_line.saturating_sub(delta_lines.unsigned_abs())
        } else {
            (cur_line + delta_lines as usize).min(self.line_count().saturating_sub(1))
        };

        let target_galley = self.ensure_line_galley(ui, target_line);
        let row_y = if delta_lines < 0 && target_line < cur_line {
            target_galley.rows.last().map_or(0.0, |r| r.rect.center().y)
        } else {
            0.0
        };
        let ccursor = target_galley.cursor_from_pos(egui::vec2(x_target, row_y));
        let col = ccursor
            .ccursor
            .index
            .min(self.line_len_chars_trimmed(target_line));
        let new_head = self.line_to_char(target_line) + col;

        self.head_char = new_head;
        if !shift {
            self.anchor_char = new_head;
        }
        self.preferred_x = Some(x_target);
        self.scroll_to_cursor = true;
    }

    pub(crate) fn prev_word_boundary(&self, char_idx: usize) -> usize {
        let buf = self.buffer.borrow();
        let mut idx = char_idx.min(buf.rope.len_chars());
        while idx > 0 && !is_word_char(buf.rope.char(idx - 1)) {
            idx -= 1;
        }
        while idx > 0 && is_word_char(buf.rope.char(idx - 1)) {
            idx -= 1;
        }
        idx
    }

    pub(crate) fn next_word_boundary(&self, char_idx: usize) -> usize {
        let buf = self.buffer.borrow();
        let total = buf.rope.len_chars();
        let mut idx = char_idx.min(total);
        while idx < total && !is_word_char(buf.rope.char(idx)) {
            idx += 1;
        }
        while idx < total && is_word_char(buf.rope.char(idx)) {
            idx += 1;
        }
        idx
    }

    pub(crate) fn word_bounds_at(&self, char_idx: usize) -> (usize, usize) {
        let buf = self.buffer.borrow();
        let total = buf.rope.len_chars();
        if total == 0 {
            return (0, 0);
        }
        let idx = char_idx.min(total.saturating_sub(1));
        if !is_word_char(buf.rope.char(idx)) {
            return (idx, (idx + 1).min(total));
        }
        let mut start = idx;
        while start > 0 && is_word_char(buf.rope.char(start - 1)) {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < total && is_word_char(buf.rope.char(end)) {
            end += 1;
        }
        (start, end)
    }
}

#[inline]
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}
