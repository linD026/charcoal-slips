//! Search and Escape-to-close shortcut handlers for PDF and editor Find/Replace.

use crate::CCslipsApp;
use crate::shortcuts::AppAction;
use eframe::egui;

impl CCslipsApp {
    pub(crate) fn handle_toggle_search_shortcut(&mut self) {
        let pdf_targeted = self.config.ui.show_general_panel
            && self.general_panel.is_pdf_active()
            && (self.general_panel.panel_hovered || self.general_panel.pdf_search_has_focus);
        if pdf_targeted {
            self.pdf_state.search_open = true;
            self.pdf_state.focus_search_input = true;
        } else {
            self.search_state.is_active = true;
            self.search_state.focus_find = true;
            let (_, ed) = self.focused_editor_refs();
            let (start, end) = ed.selection_bounds();
            if start != end {
                self.search_state.find_query = ed.slice_chars_string(start, end);
                self.perform_search(false, true);
            }
        }
    }

    pub(crate) fn handle_search_abort_shortcut(
        &mut self,
        ctx: &egui::Context,
        editor_id: egui::Id,
    ) {
        // Let active modals, autocomplete menus, or vertical edit mode handle Escape first.
        let general_vertical_active = self.config.ui.show_general_panel
            && self
                .general_panel
                .active_editor_tab_idx()
                .and_then(|idx| self.general_panel.tabs.get(idx))
                .is_some_and(|tab| {
                    matches!(
                        tab,
                        crate::ui::panels::general::GeneralTabItem::Editor(p)
                            if p.vertical_cursor.is_some()
                    )
                });
        if self.active_file_op != crate::fileops::FileOperation::None
            || self.active_menu.is_some()
            || self.vertical_cursor.is_some()
            || general_vertical_active
        {
            return;
        }
        let pdf_targeted = self.config.ui.show_general_panel
            && self.general_panel.is_pdf_active()
            && (self.general_panel.panel_hovered
                || self.general_panel.pdf_search_has_focus
                || !self.search_state.is_active);
        if self.pdf_state.search_open && pdf_targeted {
            if self.shortcuts.check_action(ctx, AppAction::AbortOrClose) {
                self.pdf_state.search_open = false;
                self.pdf_state.metadata_cache.search_matches.clear();
                self.pdf_state.last_searched_query.clear();
                self.pdf_state.metadata_cache.active_match_idx = 0;
            }
        } else if self.search_state.is_active
            && self.shortcuts.check_action(ctx, AppAction::AbortOrClose)
        {
            self.search_state.is_active = false;
            self.search_state.reset_results();
            ctx.memory_mut(|mem| mem.request_focus(editor_id));
        }
    }
}
