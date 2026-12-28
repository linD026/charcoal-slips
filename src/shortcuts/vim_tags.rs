//! Vim-style tag stack navigation (`Ctrl+]` jump to definition, `Ctrl+T` pop back)
//! and `Ctrl+Enter` Go-to-Definition.

use crate::CCslipsApp;
use crate::monitor::{MonitoredResource, ResourceCategory, ResourceMetrics};
use crate::shortcuts::AppAction;
use eframe::egui;
use std::mem::size_of;
use std::path::PathBuf;

const MAX_TAG_STACK: usize = 64;

/// Saved cursor location pushed before jumping to a definition/tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagLocation {
    pub file: PathBuf,
    pub char_idx: usize,
}

/// Bounded LIFO stack supporting Vim-style `Ctrl+]` (push) and `Ctrl+T` (pop).
#[derive(Clone, Debug, Default)]
pub struct TagStack {
    entries: Vec<TagLocation>,
}

impl TagStack {
    pub fn push(&mut self, loc: TagLocation) {
        if self.entries.last() == Some(&loc) {
            return;
        }
        if self.entries.len() >= MAX_TAG_STACK {
            self.entries.remove(0);
        }
        self.entries.push(loc);
    }

    pub fn pop(&mut self) -> Option<TagLocation> {
        self.entries.pop()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl MonitoredResource for TagStack {
    fn resource_name(&self) -> &str {
        "Vim Tag Stack"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Buffers
    }

    fn metrics(&self) -> ResourceMetrics {
        let bytes = self
            .entries
            .iter()
            .map(|e| size_of::<TagLocation>() + e.file.as_os_str().len())
            .sum();
        ResourceMetrics {
            item_count: self.entries.len(),
            item_label: "tags",
            bytes,
            detail: Some(format!("cap {}", MAX_TAG_STACK)),
        }
    }

    fn clear_resource(&mut self) {
        self.entries.clear();
    }
}

impl CCslipsApp {
    pub(crate) fn handle_vim_tag_shortcuts(&mut self, ctx: &egui::Context, editor_id: egui::Id) {
        if !ctx.memory(|m| m.has_focus(editor_id)) {
            return;
        }
        let ctrl_bracket = self.shortcuts.check_action(ctx, AppAction::JumpToTag)
            || consume_ctrl_close_bracket_fallback(ctx);

        if ctrl_bracket {
            if self.jump_to_tag_at_cursor(ctx, editor_id) {
                self.active_menu = None;
                self.dismissed_prefix = None;
            }
            return;
        }

        if self.shortcuts.check_action(ctx, AppAction::PopTagStack) {
            self.active_menu = None;
            self.dismissed_prefix = None;
            self.pop_tag_stack(ctx, editor_id);
            return;
        }

        if self.active_menu.is_none() && self.shortcuts.check_action(ctx, AppAction::GoToDefinition)
        {
            self.jump_to_tag_at_cursor(ctx, editor_id);
        }
    }

    /// Resolves the symbol under the editor cursor (`Ctrl+]` / `Ctrl+Enter`), pushes the
    /// current `(file, char_idx)` onto `tag_stack`, and jumps to its definition.
    pub fn jump_to_tag_at_cursor(&mut self, ctx: &egui::Context, _editor_id: egui::Id) -> bool {
        let Some(file) = self.current_file.clone() else {
            return false;
        };
        let (_, char_idx) = self.editor.cursor_range();
        let target = self.resolve_editor_target_at_char(char_idx, true);

        let resolved = if let Some(t) = target {
            t.keys
                .iter()
                .find_map(|k| self.resolve_definition(t.kind, k, Some(&file)))
        } else {
            self.workspace_intel
                .latex_index
                .token_at_char(&file, char_idx)
                .cloned()
                .and_then(|tok| self.resolve_definition(tok.kind, &tok.key, Some(&file)))
        };

        if let Some(loc) = resolved {
            self.jump_to_symbol_location(&loc, ctx);
            return true;
        }
        false
    }

    /// Pops the previous cursor location from `tag_stack` (`Ctrl+T`) and restores it.
    pub fn pop_tag_stack(&mut self, ctx: &egui::Context, editor_id: egui::Id) -> bool {
        let Some(loc) = self.tag_stack.pop() else {
            return false;
        };
        if !self.open_file(loc.file.clone(), true) {
            // Only keep the tag entry when a dirty/conflicted save blocked switching; drop deleted files.
            if loc.file.exists() {
                self.tag_stack.push(loc);
            }
            return false;
        }
        self.jump_request = Some((loc.char_idx, loc.char_idx));
        ctx.memory_mut(|m| m.request_focus(editor_id));
        true
    }
}

/// Fallback for Linux X11/Wayland where `Ctrl+]` may arrive with `physical_key == CloseBracket`
/// or as ASCII GS (`\u{1d}`) instead of `logical_key == CloseBracket`.
fn consume_ctrl_close_bracket_fallback(ctx: &egui::Context) -> bool {
    ctx.input_mut(|i| {
        let mut matched = false;
        i.events.retain(|ev| {
            let is_match = match ev {
                egui::Event::Key {
                    pressed: true,
                    modifiers,
                    key,
                    physical_key,
                    ..
                } => {
                    modifiers.command
                        && !modifiers.alt
                        && (*key == egui::Key::CloseBracket
                            || *physical_key == Some(egui::Key::CloseBracket))
                }
                egui::Event::Text(text) => text == "\u{1d}",
                _ => false,
            };
            if is_match {
                matched = true;
                false
            } else {
                true
            }
        });
        matched
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_stack_pushes_pops_and_caps_history() {
        let mut stack = TagStack::default();
        assert!(stack.is_empty());

        let loc1 = TagLocation {
            file: PathBuf::from("a.tex"),
            char_idx: 10,
        };
        let loc2 = TagLocation {
            file: PathBuf::from("b.tex"),
            char_idx: 42,
        };

        stack.push(loc1.clone());
        stack.push(loc1.clone()); // consecutive duplicate ignored
        assert_eq!(stack.len(), 1);

        stack.push(loc2.clone());
        assert_eq!(stack.len(), 2);
        assert_eq!(stack.pop(), Some(loc2));
        assert_eq!(stack.pop(), Some(loc1));
        assert_eq!(stack.pop(), None);

        for i in 0..(MAX_TAG_STACK + 5) {
            stack.push(TagLocation {
                file: PathBuf::from("c.tex"),
                char_idx: i,
            });
        }
        assert_eq!(stack.len(), MAX_TAG_STACK);
    }
}
