//! Editor formatting shortcuts (e.g. `\textbf{...}` wrapping on `Ctrl+B`).

use crate::CCslipsApp;
use crate::shortcuts::AppAction;
use eframe::egui;

impl CCslipsApp {
    pub(crate) fn handle_editor_format_shortcuts(
        &mut self,
        ctx: &egui::Context,
        editor_id: egui::Id,
    ) {
        if !ctx.memory(|m| m.has_focus(editor_id)) {
            return;
        }
        if self.shortcuts.check_action(ctx, AppAction::BoldText) {
            let (start_char, end_char) = self.editor.selection_bounds();
            let new_char_pos = if start_char != end_char {
                let selected = self.editor.slice_chars_string(start_char, end_char);
                let replacement = format!("\\textbf{{{}}}", selected);
                let len = replacement.chars().count();
                self.editor
                    .replace_char_range(start_char, end_char, &replacement, true);
                start_char + len
            } else {
                self.editor
                    .replace_char_range(start_char, start_char, "\\textbf{}", true);
                start_char + 8
            };
            self.editor.set_cursor(new_char_pos, new_char_pos, true);
        }
    }
}
