//! Keyboard shortcut registry and feature-modularized dispatch.

pub mod editor_format;
pub mod global;
pub mod search;
pub mod vim_tags;

pub use vim_tags::TagStack;

use crate::CCslipsApp;
use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppAction {
    // Global Actions
    SaveFile,
    ReloadPdf,
    CloseWindowOrFile,
    ZoomIn,
    ZoomOut,
    ToggleSearch,
    PrevPaneTab,
    NextPaneTab,

    // Editor / Panel Specific Actions
    SendToAi,
    ToggleVerticalEdit,
    AbortOrClose,
    BoldText,
    GoToDefinition,
    JumpToTag,
    PopTagStack,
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
                .is_some_and(|st| i.consume_shortcut(st));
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
        let key_name = match self.trigger.logical_key {
            egui::Key::CloseBracket => "]",
            egui::Key::OpenBracket => "[",
            egui::Key::Plus => "+",
            egui::Key::Minus => "-",
            other => other.name(),
        };
        s.push_str(key_name);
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
                    help: "Save, build, and reload the PDF",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::R),
                    secondary_trigger: None,
                    action: AppAction::ReloadPdf,
                    help: "Reload the built PDF",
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
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::PageUp),
                    secondary_trigger: None,
                    action: AppAction::PrevPaneTab,
                    help: "Switch to previous pane/tab (Central & General Panel)",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::PageDown),
                    secondary_trigger: None,
                    action: AppAction::NextPaneTab,
                    help: "Switch to next pane/tab (Central & General Panel)",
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
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::CloseBracket),
                    secondary_trigger: None,
                    action: AppAction::JumpToTag,
                    help: "Vim tag jump to definition under cursor (push to tag stack)",
                },
                ShortcutDef {
                    trigger: egui::KeyboardShortcut::new(cmd, egui::Key::T),
                    secondary_trigger: None,
                    action: AppAction::PopTagStack,
                    help: "Vim tag pop back to previous cursor location",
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
        // Index loop avoids cloning `Vec<ShortcutDef>` on every frame.
        for idx in 0..self.shortcuts.global.len() {
            let action = {
                let shortcut = &self.shortcuts.global[idx];
                shortcut.consume(ctx).then_some(shortcut.action)
            };
            if let Some(action) = action {
                self.handle_global_shortcut(action, ctx, editor_id);
            }
        }

        self.handle_search_abort_shortcut(ctx, editor_id);
        self.handle_editor_format_shortcuts(ctx, editor_id);
        self.handle_vim_tag_shortcuts(ctx, editor_id);
    }
}
