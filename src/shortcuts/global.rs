//! Global application shortcuts (save, close, UI zoom, and search dispatch).

use crate::CCslipsApp;
use crate::shortcuts::AppAction;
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
                self.save_current_file();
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
                self.config.ui.zoom_factor = (self.config.ui.zoom_factor + 0.1).clamp(0.5, 3.0);
            }
            AppAction::ZoomOut => {
                self.config.ui.zoom_factor = (self.config.ui.zoom_factor - 0.1).clamp(0.5, 3.0);
            }
            AppAction::ToggleSearch => {
                self.handle_toggle_search_shortcut();
            }
            _ => {}
        }
    }
}
