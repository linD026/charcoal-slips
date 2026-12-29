//! Global application shortcuts (save/build, PDF reload, close, UI zoom, and search dispatch).

use crate::CCslipsApp;
use crate::pdf::BuildStatus;
use crate::shortcuts::AppAction;
use crate::ui::panels::general::FocusedEditor;
use eframe::egui;

impl CCslipsApp {
    pub(crate) fn handle_global_shortcut(
        &mut self,
        action: AppAction,
        ctx: &egui::Context,
        editor_id: egui::Id,
    ) {
        match action {
            AppAction::SaveFile => {
                if self.config.ui.show_general_panel
                    && self.general_panel.focused_editor == FocusedEditor::General
                    && let Some(tab_idx) = self.general_panel.active_editor_tab_idx()
                {
                    self.save_general_editor_at(tab_idx);
                    return;
                }
                // Save exactly once even if `execute_build` skips saving (busy/empty command/setting off).
                if self.pdf_state.build_status == BuildStatus::Compiling
                    || !self.config.build.auto_save_before_build
                    || self.config.build.command.trim().is_empty()
                {
                    self.save_current_file();
                }
                self.execute_build(ctx);
            }
            AppAction::ReloadPdf => {
                self.reload_active_pdf(ctx);
            }
            AppAction::CloseWindowOrFile => {
                if self.config.ui.show_general_panel && self.general_panel.focus_on_general_panel {
                    if self.general_panel.tabs.is_empty() {
                        // Pressing Ctrl+W again on an empty General Panel collapses it back to Central.
                        self.config.ui.show_general_panel = false;
                        self.general_panel.focus_on_general_panel = false;
                        self.general_panel.focused_editor = FocusedEditor::Central;
                        self.editor.center_on_cursor();
                        self.save_config();
                        ctx.memory_mut(|m| m.request_focus(editor_id));
                    } else {
                        let active = self.general_panel.active_idx;
                        self.close_general_tab(active);
                    }
                } else if self.config.ui.show_general_panel
                    && self.general_panel.focused_editor == FocusedEditor::General
                    && let Some(tab_idx) = self.general_panel.active_editor_tab_idx()
                {
                    self.close_general_tab(tab_idx);
                } else if self.current_file.is_some() {
                    if self.close_file() {
                        ctx.memory_mut(|mem| mem.surrender_focus(editor_id));
                    }
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            AppAction::ZoomIn => {
                self.config.ui.zoom_factor = (self.config.ui.zoom_factor + 0.1).clamp(0.5, 3.0);
            }
            AppAction::ZoomOut => {
                self.config.ui.zoom_factor = (self.config.ui.zoom_factor - 0.1).clamp(0.5, 3.0);
            }
            AppAction::ToggleSearch => {
                self.handle_toggle_search_shortcut();
            }
            AppAction::PrevPaneTab => {
                self.cycle_pane_tab(ctx, editor_id, false);
            }
            AppAction::NextPaneTab => {
                self.cycle_pane_tab(ctx, editor_id, true);
            }
            _ => {}
        }
    }
}
