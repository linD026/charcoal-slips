use crate::CCslipsApp;
use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AppAction {
    // Global Actions
    SaveFile,
    CloseWindowOrFile,
    ZoomIn,
    ZoomOut,
    ToggleSearch,

    // Editor / Panel Specific Actions
    SendToAi,
    ToggleVerticalEdit,
    AbortOrClose,
    BoldText,
    GoToDefinition,
}

#[derive(Clone)]
pub struct ShortcutDef {
    pub trigger: egui::KeyboardShortcut,
    pub secondary_trigger: Option<egui::KeyboardShortcut>,
    pub action: AppAction,
    pub help: &'static str,
}

impl ShortcutDef {
    pub fn consume(&self, ctx: &egui::Context) -> bool {
        ctx.input_mut(|i| {
            let primary = i.consume_shortcut(&self.trigger);
            let secondary = self
                .secondary_trigger
                .as_ref()
                .map_or(false, |st| i.consume_shortcut(st));
            primary || secondary
        })
    }

    pub fn display_string(&self) -> String {
        let mut s = String::new();
        if self.trigger.modifiers.command {
            s.push_str("Ctrl/Cmd + ");
        }
        if self.trigger.modifiers.alt {
            s.push_str("Alt/Opt + ");
        }
        if self.trigger.modifiers.shift {
            s.push_str("Shift + ");
        }
        s.push_str(self.trigger.logical_key.name());
        s
    }
}

pub struct ShortcutRegistry {
    pub global: Vec<ShortcutDef>,
    pub editor: Vec<ShortcutDef>,
}

impl Default for ShortcutRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ShortcutRegistry {
    pub fn new() -> Self {
        let cmd = egui::Modifiers::COMMAND;
        let alt = egui::Modifiers::ALT;
        let none = egui::Modifiers::NONE;

        Self {
            global: vec![
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::S),
                    secondary_trigger: None,
                    action: AppAction::SaveFile,
                    help: "Save and build the current project",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::W),
                    secondary_trigger: None,
                    action: AppAction::CloseWindowOrFile,
                    help: "Close current file, or exit app if none open",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::Plus),
                    secondary_trigger: Some(egui::KeyboardShortcut::new(cmd, egui::Key::Equals)),
                    action: AppAction::ZoomIn,
                    help: "Zoom In (Scale entire UI)",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::Minus),
                    secondary_trigger: None,
                    action: AppAction::ZoomOut,
                    help: "Zoom Out (Scale entire UI)",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::F),
                    secondary_trigger: None,
                    action: AppAction::ToggleSearch,
                    help: "Open Find/Replace panel",
                },
            ],
            editor: vec![
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::B),
                    secondary_trigger: None,
                    action: AppAction::BoldText,
                    help: "Bold the selected text (\\textbf)",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::I),
                    secondary_trigger: None,
                    action: AppAction::SendToAi,
                    help: "Send highlighted text to AI",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(alt, egui::Key::V),
                    secondary_trigger: None,
                    action: AppAction::ToggleVerticalEdit,
                    help: "Toggle Vim-style Vertical Edit mode",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(none, egui::Key::Escape),
                    secondary_trigger: None,
                    action: AppAction::AbortOrClose,
                    help: "Cancel current operation / Close panels",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::Enter),
                    secondary_trigger: None,
                    action: AppAction::GoToDefinition,
                    help: "Go to definition (\\cite, \\ref, \\macro, \\input, or autocomplete item)",
                },
            ],
        }
    }

    pub fn check_action(&self, ctx: &egui::Context, action: AppAction) -> bool {
        for shortcut in self.global.iter().chain(self.editor.iter()) {
            if shortcut.action == action {
                return shortcut.consume(ctx);
            }
        }
        false
    }
}

impl CCslipsApp {
    /// Routes global and editor-level keyboard shortcuts for the current frame.
    pub fn process_shortcuts(&mut self, ctx: &egui::Context, editor_id: egui::Id) {
        let global_shortcuts = self.shortcuts.global.clone();
        for shortcut in global_shortcuts {
            if shortcut.consume(ctx) {
                match shortcut.action {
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
                            self.search_state.is_active = true;
                            self.search_state.focus_find = true;
                            let (start, end) = self.editor.selection_bounds();
                            if start != end {
                                self.search_state.find_query =
                                    self.editor.slice_chars_string(start, end);
                                self.perform_search(false, true);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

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
                self.search_state.reset_results();
                ctx.memory_mut(|mem| mem.request_focus(editor_id));
            }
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

        // Only consume Ctrl+Enter globally when no autocomplete popup wants Ctrl+Enter first.
        if self.active_menu.is_none() && self.shortcuts.check_action(ctx, AppAction::GoToDefinition)
        {
            self.go_to_definition_at_cursor(ctx, editor_id);
        }
    }
}
