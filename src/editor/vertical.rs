//! Vim-style vertical (column) multi-line editing and line/column coordinate helpers.

use super::{AltDragUpdate, VirtualCodeEditor};
use crate::shortcuts::AppAction;
use crate::{CCslipsApp, VerticalCursor};
use eframe::egui;

impl CCslipsApp {
    pub fn line_col_to_char_index(&self, line_idx: usize, col: usize) -> usize {
        self.editor.line_col_to_char(line_idx, col)
    }

    pub fn handle_vertical_edit_input(&mut self, ctx: &egui::Context, editor_id: egui::Id) {
        let toggle_mode = self
            .shortcuts
            .check_action(ctx, AppAction::ToggleVerticalEdit);
        if let Some(msg) = handle_vertical_edit_input_for(
            ctx,
            editor_id,
            toggle_mode,
            &mut self.editor,
            &mut self.vertical_cursor,
            &mut self.scroll_to_vc,
            &mut self.last_vc_action_time,
        ) {
            self.append_log(msg);
        }
    }

    /// Applies an `Alt + drag` column-selection update emitted by [`VirtualCodeEditor`].
    pub fn apply_alt_drag_update(
        &mut self,
        ctx: &egui::Context,
        editor_id: egui::Id,
        update: Option<AltDragUpdate>,
    ) {
        if let Some(msg) = apply_alt_drag_update_for(
            ctx,
            editor_id,
            update,
            &mut self.editor,
            &mut self.vertical_cursor,
            &mut self.last_vc_action_time,
        ) {
            self.append_log(msg);
        }
    }
}

/// Shared vertical-edit keyboard/toggle handler usable by any editor pane.
/// Returns an optional system log message when vertical mode activates or deactivates.
pub fn handle_vertical_edit_input_for(
    ctx: &egui::Context,
    editor_id: egui::Id,
    toggle_mode: bool,
    editor: &mut VirtualCodeEditor,
    vertical_cursor: &mut Option<VerticalCursor>,
    scroll_to_vc: &mut bool,
    last_vc_action_time: &mut f64,
) -> Option<&'static str> {
    let has_focus = ctx.memory(|m| m.has_focus(editor_id));
    if !has_focus {
        if vertical_cursor.is_some() {
            *vertical_cursor = None;
            return Some("[SYSTEM] Vertical edit mode deactivated.");
        }
        return None;
    }

    if toggle_mode {
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Paste(_) => false,
                egui::Event::Text(t) if t.eq_ignore_ascii_case("v") || t == "√" => false,
                _ => true,
            });
        });

        if let Some(vc) = *vertical_cursor {
            let active_idx = editor.line_col_to_char(vc.active_line, vc.col);
            editor.set_cursor(active_idx, active_idx, true);
            ctx.memory_mut(|mem| mem.request_focus(editor_id));
            *vertical_cursor = None;
            return Some("[SYSTEM] Vertical edit mode deactivated.");
        } else {
            let (_, cursor_index) = editor.cursor_range();
            let line = editor.char_to_line(cursor_index);
            let col = cursor_index.saturating_sub(editor.line_to_char(line));

            *vertical_cursor = Some(VerticalCursor {
                anchor_line: line,
                active_line: line,
                col,
            });
            *scroll_to_vc = true;
            *last_vc_action_time = ctx.input(|i| i.time);
            return Some("[SYSTEM] Vertical edit mode activated.");
        }
    }

    let mut vc = (*vertical_cursor)?;
    let mut clear_vc = false;
    let mut restore_focus = false;
    let mut cursor_moved = false;
    let mut text_changed = false;
    let total_lines = editor.line_count();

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
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => match key {
                    egui::Key::Escape => {
                        clear_vc = true;
                        restore_focus = true;
                        consume = true;
                    }
                    egui::Key::Z if modifiers.command && modifiers.shift => {
                        editor.redo();
                        consume = true;
                        text_changed = true;
                    }
                    egui::Key::Z if modifiers.command => {
                        editor.undo();
                        consume = true;
                        text_changed = true;
                    }
                    egui::Key::Y if modifiers.command => {
                        editor.redo();
                        consume = true;
                        text_changed = true;
                    }
                    egui::Key::ArrowUp => {
                        vc.active_line = vc.active_line.saturating_sub(1);
                        consume = true;
                        cursor_moved = true;
                    }
                    egui::Key::ArrowDown => {
                        vc.active_line = (vc.active_line + 1).min(total_lines.saturating_sub(1));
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
                        vc.col = apply_vertical_backspace_on(editor, &vc);
                        consume = true;
                        text_changed = true;
                        cursor_moved = true;
                    }
                    egui::Key::Delete => {
                        apply_vertical_delete_on(editor, &vc);
                        consume = true;
                        text_changed = true;
                        cursor_moved = true;
                    }
                    egui::Key::Tab if !modifiers.alt && !modifiers.command => {
                        vc.col = apply_vertical_insert_on(editor, &vc, "\t");
                        consume = true;
                        text_changed = true;
                        cursor_moved = true;
                    }
                    egui::Key::Enter => {
                        vc.col = apply_vertical_insert_on(editor, &vc, "\n");
                        consume = true;
                        text_changed = true;
                        cursor_moved = true;
                    }
                    _ => {}
                },
                egui::Event::CompositionEnd(text) => {
                    if !text.is_empty() {
                        vc.col = apply_vertical_insert_on(editor, &vc, text);
                        consume = true;
                        text_changed = true;
                        cursor_moved = true;
                    }
                }
                egui::Event::Text(text) => {
                    if !(text == "\t" && i.modifiers.alt) {
                        vc.col = apply_vertical_insert_on(editor, &vc, text);
                        consume = true;
                        text_changed = true;
                        cursor_moved = true;
                    }
                }
                egui::Event::Paste(text) => {
                    vc.col = apply_vertical_insert_on(editor, &vc, text);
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
        let active_idx = editor.line_col_to_char(vc.active_line, vc.col);
        editor.set_cursor(active_idx, active_idx, true);
        if restore_focus {
            ctx.memory_mut(|mem| mem.request_focus(editor_id));
        }
        *vertical_cursor = None;
        Some("[SYSTEM] Vertical edit mode deactivated.")
    } else {
        let new_total = editor.line_count();
        vc.anchor_line = vc.anchor_line.min(new_total.saturating_sub(1));
        vc.active_line = vc.active_line.min(new_total.saturating_sub(1));
        *vertical_cursor = Some(vc);

        if text_changed || cursor_moved {
            *last_vc_action_time = ctx.input(|i| i.time);
            *scroll_to_vc = true;
            let active_idx = editor.line_col_to_char(vc.active_line, vc.col);
            editor.set_cursor(active_idx, active_idx, false);
        }
        None
    }
}

/// Applies an `Alt + mouse` / `Alt + drag` update to any editor pane.
///
/// Simply enters/updates `vertical_cursor` (single- or multi-line) and leaves
/// deactivation strictly to the shared `Alt + V` rules (`Esc`, `Alt + V`, or a
/// plain non-`Alt` click).
pub fn apply_alt_drag_update_for(
    ctx: &egui::Context,
    editor_id: egui::Id,
    update: Option<AltDragUpdate>,
    editor: &mut VirtualCodeEditor,
    vertical_cursor: &mut Option<VerticalCursor>,
    last_vc_action_time: &mut f64,
) -> Option<&'static str> {
    let update = update?;
    let was_active = vertical_cursor.is_some();

    *vertical_cursor = Some(VerticalCursor {
        anchor_line: update.anchor_line,
        active_line: update.active_line,
        col: update.col,
    });
    *last_vc_action_time = ctx.input(|i| i.time);
    let active_idx = editor.line_col_to_char(update.active_line, update.col);
    editor.set_cursor(active_idx, active_idx, false);

    if update.stopped {
        ctx.memory_mut(|mem| mem.request_focus(editor_id));
    }
    (!was_active).then_some("[SYSTEM] Vertical edit mode activated.")
}

fn apply_vertical_line_edit_on(
    editor: &mut VirtualCodeEditor,
    vc: &VerticalCursor,
    mut edit_line: impl FnMut(&mut VirtualCodeEditor, usize, usize, usize),
) {
    let start_l = vc.anchor_line.min(vc.active_line);
    let end_l = vc
        .anchor_line
        .max(vc.active_line)
        .min(editor.line_count().saturating_sub(1));

    for line_idx in (start_l..=end_l).rev() {
        let line_start = editor.line_to_char(line_idx);
        let line_len = editor.line_len_chars_trimmed(line_idx);
        let col_pos = line_len.min(vc.col);
        edit_line(editor, line_start, col_pos, line_len);
    }
}

fn apply_vertical_insert_on(
    editor: &mut VirtualCodeEditor,
    vc: &VerticalCursor,
    text: &str,
) -> usize {
    apply_vertical_line_edit_on(editor, vc, |ed, line_start, col_pos, _| {
        let pos = line_start + col_pos;
        ed.replace_char_range(pos, pos, text, true);
    });
    if text.contains('\n') {
        if text.ends_with('\n') {
            0
        } else {
            text.rsplit('\n').next().map_or(0, |s| s.chars().count())
        }
    } else {
        vc.col + text.chars().count()
    }
}

fn apply_vertical_backspace_on(editor: &mut VirtualCodeEditor, vc: &VerticalCursor) -> usize {
    if vc.col == 0 {
        return 0;
    }
    apply_vertical_line_edit_on(editor, vc, |ed, line_start, col_pos, line_len| {
        // Only delete on lines that actually reach `vc.col`, leaving shorter lines intact.
        if line_len >= vc.col && col_pos > 0 {
            let del_end = line_start + col_pos;
            ed.replace_char_range(del_end - 1, del_end, "", true);
        }
    });
    vc.col.saturating_sub(1)
}

fn apply_vertical_delete_on(editor: &mut VirtualCodeEditor, vc: &VerticalCursor) {
    apply_vertical_line_edit_on(editor, vc, |ed, line_start, col_pos, line_len| {
        if col_pos < line_len {
            let del_start = line_start + col_pos;
            ed.replace_char_range(del_start, del_start + 1, "", true);
        }
    });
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
                let x_col6 = editor
                    .rect_for_char(ui, origin, editor.row_height, 6)
                    .left();
                let y_line1 = origin.y + editor.line_y_offsets[1] + 2.0;
                let y_line2 = origin.y + editor.line_y_offsets[2] + 2.0;
                let y_line3 = origin.y + editor.line_y_offsets[3] + 2.0;
                let x_col1 = editor
                    .rect_for_char(ui, origin, editor.row_height, 1)
                    .left();

                // Over blank line and shorter line past EOL: keep fallback_col = 6.
                results.push(editor.line_col_for_alt_drag(
                    ui,
                    origin,
                    egui::pos2(x_col6, y_line1),
                    6,
                ));
                results.push(editor.line_col_for_alt_drag(
                    ui,
                    origin,
                    egui::pos2(x_col6, y_line2),
                    6,
                ));
                // Over long line: resolves to the hit column (6).
                results.push(editor.line_col_for_alt_drag(
                    ui,
                    origin,
                    egui::pos2(x_col6, y_line3),
                    6,
                ));
                // Over shorter line *inside* its text: tracks the pointer horizontally (col 1).
                results.push(editor.line_col_for_alt_drag(
                    ui,
                    origin,
                    egui::pos2(x_col1, y_line2),
                    6,
                ));
            });
        });

        assert_eq!(results, vec![(1, 6), (2, 6), (3, 6), (2, 1)]);
    }

    #[test]
    fn alt_drag_stays_active_while_typing_until_escape() {
        let ctx = egui::Context::default();
        let mut editor = VirtualCodeEditor::new();
        editor.set_text("aaa\nbbb\nccc\nddd");
        let editor_id = egui::Id::new("test_vc_editor");
        let theme = crate::config::SyntaxTheme {
            normal: "#D4D4D4".into(),
            command: "#56B6C2".into(),
            comment: "#98C379".into(),
            bracket: "#E5C07B".into(),
            math: "#C678DD".into(),
            label: "#5C6370".into(),
        };
        let mut vc: Option<VerticalCursor> = None;
        let mut scroll_to_vc = false;
        let mut last_time = 0.0;

        let step = |ctx: &egui::Context,
                    raw: egui::RawInput,
                    editor: &mut VirtualCodeEditor,
                    vc: &mut Option<VerticalCursor>,
                    scroll_to_vc: &mut bool,
                    last_time: &mut f64| {
            let mut text_origin = egui::Pos2::ZERO;
            let mut y1 = 0.0;
            let mut y2 = 0.0;
            let mut x1 = 0.0;
            let _ = ctx.run(raw, |ctx| {
                handle_vertical_edit_input_for(
                    ctx,
                    editor_id,
                    false,
                    editor,
                    vc,
                    scroll_to_vc,
                    last_time,
                );
                egui::CentralPanel::default().show(ctx, |ui| {
                    let out = editor.show(
                        ui,
                        editor_id,
                        14.0,
                        true,
                        &theme,
                        &[],
                        egui::Color32::GRAY,
                        egui::Color32::BLUE,
                        egui::Color32::WHITE,
                        vc.is_some(),
                    );
                    text_origin = out.text_origin;
                    y1 = text_origin.y + editor.line_y_offsets[0] + 4.0;
                    y2 = text_origin.y + editor.line_y_offsets[2] + 4.0;
                    x1 = text_origin.x + 12.0;
                    apply_alt_drag_update_for(ctx, editor_id, out.alt_drag, editor, vc, last_time);
                });
            });
            (egui::pos2(x1, y1), egui::pos2(x1, y2))
        };

        let (p_start, p_end) = step(
            &ctx,
            egui::RawInput::default(),
            &mut editor,
            &mut vc,
            &mut scroll_to_vc,
            &mut last_time,
        );

        let alt_mod = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        // Press Alt + primary at line 0.
        let _ = step(
            &ctx,
            egui::RawInput {
                modifiers: alt_mod,
                events: vec![
                    egui::Event::PointerMoved(p_start),
                    egui::Event::PointerButton {
                        pos: p_start,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: alt_mod,
                    },
                ],
                ..Default::default()
            },
            &mut editor,
            &mut vc,
            &mut scroll_to_vc,
            &mut last_time,
        );
        // Drag to line 2.
        let _ = step(
            &ctx,
            egui::RawInput {
                modifiers: alt_mod,
                events: vec![egui::Event::PointerMoved(p_end)],
                ..Default::default()
            },
            &mut editor,
            &mut vc,
            &mut scroll_to_vc,
            &mut last_time,
        );
        // Release primary and Alt.
        let _ = step(
            &ctx,
            egui::RawInput {
                modifiers: egui::Modifiers::NONE,
                events: vec![egui::Event::PointerButton {
                    pos: p_end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            &mut editor,
            &mut vc,
            &mut scroll_to_vc,
            &mut last_time,
        );
        assert!(vc.is_some(), "vc should stay active after Alt+Drag release");

        // Type first character 'X', then 'Y'.
        let _ = step(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Text("X".into())],
                ..Default::default()
            },
            &mut editor,
            &mut vc,
            &mut scroll_to_vc,
            &mut last_time,
        );
        assert!(vc.is_some(), "vc should stay active after typing 'X'");
        let _ = step(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Text("Y".into())],
                ..Default::default()
            },
            &mut editor,
            &mut vc,
            &mut scroll_to_vc,
            &mut last_time,
        );
        assert_eq!(
            editor.flat_text(),
            "aXYaa\nbXYbb\ncXYcc\nddd",
            "XY should be inserted on lines 0..=2 at col 1"
        );
        assert!(vc.is_some(), "vc should stay active after typing 'Y'");

        // Press Escape to cancel.
        let _ = step(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            &mut editor,
            &mut vc,
            &mut scroll_to_vc,
            &mut last_time,
        );
        assert!(vc.is_none(), "Escape should deactivate vc");
    }
}
