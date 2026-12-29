//! Shared workspace file operations, traversal utilities, and lifecycle hook API.

pub mod hooks;
pub mod sync;
pub mod workspace;

pub use hooks::{FileEvent, FileEventKind, FileOpHook, dispatch_file_hooks};
pub use sync::{ExternalFileState, OpenFileSyncState};
pub use workspace::{
    collect_workspace_files, invalidate_dir_cache, list_sorted_dir_entries,
    sort_paths_by_workspace_priority, workspace_tier,
};

use crate::CCslipsApp;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Tracks the active file/directory modal operation.
#[derive(Clone, PartialEq, Debug)]
pub enum FileOperation {
    None,
    CreateFile(PathBuf),
    CreateDir(PathBuf),
    Delete(HashSet<PathBuf>),
}

impl CCslipsApp {
    /// Broadcasts a workspace file lifecycle event (`Saved`, `Created`, `Deleted`, `Built`,
    /// `WorkspaceChanged`) to all subscribed caches and background indexers.
    pub fn notify_file_event(&mut self, kind: FileEventKind, path: Option<&Path>) {
        if !matches!(kind, FileEventKind::Saved) {
            invalidate_dir_cache();
        }
        let working_dir = PathBuf::from(&self.config.build.working_directory);
        if kind == FileEventKind::Saved {
            if let Some(saved_path) = path {
                self.workspace_intel.handle_saved_file(
                    &working_dir,
                    &self.config.editor.autocomplete_scan_dirs,
                    saved_path,
                    None,
                );
            }
            return;
        }
        let event = FileEvent {
            kind,
            path,
            working_dir: &working_dir,
        };
        dispatch_file_hooks(&event, &mut [&mut self.workspace_intel]);
    }

    /// Executes the active file/directory create or delete operation and notifies hooks.
    pub fn execute_file_operation(&mut self) {
        let op = std::mem::replace(&mut self.active_file_op, FileOperation::None);

        match op {
            FileOperation::CreateFile(base_path) => {
                let name = self.file_op_input.trim();
                if !name.is_empty() {
                    let wd = PathBuf::from(&self.config.build.working_directory);
                    let target = match workspace::resolve_create_target(&wd, &base_path, name) {
                        Ok(t) => t,
                        Err(e) => {
                            self.append_log(&format!("[ERROR] ❌ {}", e));
                            return;
                        }
                    };
                    match fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&target)
                    {
                        Ok(_) => {
                            self.append_log(&format!(
                                "[FILE] 📄 Created file: {}",
                                target.display()
                            ));
                            self.notify_file_event(FileEventKind::Created, Some(&target));
                            self.open_file(target, false);
                        }
                        Err(e) => {
                            self.append_log(&format!("[ERROR] ❌ Failed to create file: {}", e))
                        }
                    }
                }
            }
            FileOperation::CreateDir(base_path) => {
                let name = self.file_op_input.trim();
                if !name.is_empty() {
                    let wd = PathBuf::from(&self.config.build.working_directory);
                    let target = match workspace::resolve_create_target(&wd, &base_path, name) {
                        Ok(t) => t,
                        Err(e) => {
                            self.append_log(&format!("[ERROR] ❌ {}", e));
                            return;
                        }
                    };
                    match fs::create_dir_all(&target) {
                        Ok(_) => {
                            self.append_log(&format!(
                                "[FILE] 📁 Created directory: {}",
                                target.display()
                            ));
                            self.notify_file_event(FileEventKind::Created, Some(&target));
                        }
                        Err(e) => self
                            .append_log(&format!("[ERROR] ❌ Failed to create directory: {}", e)),
                    }
                }
            }
            FileOperation::Delete(paths) => {
                let mut deleted_any = false;
                let wd = PathBuf::from(&self.config.build.working_directory);
                let canon_root = fs::canonicalize(&wd).ok();
                for path in paths {
                    let Ok(sym_meta) = fs::symlink_metadata(&path) else {
                        continue;
                    };
                    // Confirm the entry's parent resides strictly inside the workspace root.
                    let in_workspace = canon_root.as_deref().is_some_and(|root| {
                        path.parent()
                            .and_then(|p| fs::canonicalize(p).ok())
                            .is_some_and(|canon_p| canon_p.starts_with(root))
                    });
                    if !in_workspace {
                        self.append_log(&format!(
                            "[ERROR] ❌ Refused delete outside workspace: {}",
                            path.display()
                        ));
                        continue;
                    }
                    let is_symlink = sym_meta.file_type().is_symlink();
                    // Resolve relative key before unlinking so symlinked paths still match.
                    let delete_rel = self
                        .workspace_intel
                        .auto_scan
                        .resolve_rel_for_delete(&wd, &path);

                    // Never follow symlinks when deleting: unlink the symlink itself via remove_file.
                    let removed_ok = if !is_symlink && sym_meta.is_dir() {
                        match fs::remove_dir_all(&path) {
                            Ok(_) => {
                                self.append_log(&format!(
                                    "[FILE] 🗑 Deleted directory: {}",
                                    path.display()
                                ));
                                true
                            }
                            Err(e) => {
                                self.append_log(&format!(
                                    "[ERROR] ❌ Failed to delete directory: {}",
                                    e
                                ));
                                false
                            }
                        }
                    } else {
                        match fs::remove_file(&path) {
                            Ok(_) => {
                                self.append_log(&format!(
                                    "[FILE] 🗑 Deleted file: {}",
                                    path.display()
                                ));
                                true
                            }
                            Err(e) => {
                                self.append_log(&format!(
                                    "[ERROR] ❌ Failed to delete file: {}",
                                    e
                                ));
                                false
                            }
                        }
                    };
                    if !removed_ok {
                        continue;
                    }
                    deleted_any = true;
                    if let Some(ref rel) = delete_rel {
                        self.workspace_intel.auto_scan.remove_deleted_rel(rel);
                    }

                    if let Some(current) = &self.current_file
                        && current.starts_with(&path)
                    {
                        self.editor.detach_to_empty();
                        self.current_file = None;
                        self.vertical_cursor = None;
                        self.file_sync.reset();
                        self.config.editor.last_opened_file = None;
                        self.save_config();
                    }
                    // Close General Panel PDF/Editor/Markdown tabs whose path was deleted.
                    let loaded_pdf = self.pdf_state.doc_path.clone();
                    self.general_panel.tabs.retain(|tab| match tab {
                        crate::ui::panels::general::GeneralTabItem::Pdf => {
                            loaded_pdf.as_ref().is_none_or(|p| !p.starts_with(&path))
                        }
                        crate::ui::panels::general::GeneralTabItem::Editor(pane) => {
                            pane.file.as_ref().is_none_or(|p| !p.starts_with(&path))
                        }
                        crate::ui::panels::general::GeneralTabItem::Markdown(md) => {
                            !md.path.starts_with(&path)
                        }
                    });
                    if self.general_panel.active_idx >= self.general_panel.tabs.len() {
                        self.general_panel.active_idx =
                            self.general_panel.tabs.len().saturating_sub(1);
                    }
                    if self.general_panel.active_editor_tab_idx().is_none() {
                        self.general_panel.focused_editor =
                            crate::ui::panels::general::FocusedEditor::Central;
                    }
                }
                if deleted_any {
                    self.notify_file_event(FileEventKind::Deleted, None);
                }
            }
            FileOperation::None => {}
        }

        self.file_op_input.clear();
    }

    /// Writes the active editor buffer to `self.current_file` if it is dirty and not conflicted
    /// or deleted externally, then emits [`FileEventKind::Saved`].
    ///
    /// Returns `false` when external conflict or deletion blocks closing/switching away.
    pub fn save_current_file(&mut self) -> bool {
        if self.current_file.is_none() {
            return true;
        }
        // Check disk right before writing so we never clobber an external modification.
        self.sync_open_file_from_disk(None);
        match self.file_sync.external_state {
            ExternalFileState::Conflict => {
                self.append_log(
                    "[FILE] ⚠ Skipped save because external conflict blocks are pending.",
                );
                return false;
            }
            ExternalFileState::Deleted => {
                self.append_log(
                    "[FILE] ⚠ Skipped save because the active file was deleted externally.",
                );
                return false;
            }
            ExternalFileState::Clean => {}
        }
        if !self
            .file_sync
            .is_buffer_dirty(self.editor.text_generation())
        {
            return true;
        }
        self.write_current_file_unchecked()
    }

    /// Writes the active editor buffer to disk unconditionally and refreshes the sync snapshot.
    pub(crate) fn write_current_file_unchecked(&mut self) -> bool {
        if let Some(path) = self.current_file.clone() {
            let content = self.editor.flat_text().to_string();
            let text_gen = self.editor.text_generation();
            let shared_buf = self.editor.shared_buffer();
            match workspace::atomic_write_file(&path, &content) {
                Ok(_) => {
                    self.finish_file_save(&path, &content, text_gen, &shared_buf, "Saved");
                    true
                }
                Err(e) => {
                    self.append_log(&format!("[ERROR] ❌ Save Failed: {}", e));
                    false
                }
            }
        } else {
            true
        }
    }

    /// Synchronizes `OpenFileSyncState` snapshots across Central and every General Editor tab
    /// sharing `shared_buf` so split-view panes clear their dirty dots simultaneously after save.
    pub(crate) fn finish_file_save(
        &mut self,
        path: &Path,
        content: &str,
        text_gen: u64,
        shared_buf: &std::rc::Rc<std::cell::RefCell<crate::editor::SharedBuffer>>,
        log_label: &str,
    ) {
        if std::rc::Rc::ptr_eq(&self.editor.shared_buffer(), shared_buf) {
            self.file_sync.record_snapshot(path, content, text_gen);
        }
        for tab in &mut self.general_panel.tabs {
            if let crate::ui::panels::general::GeneralTabItem::Editor(pane) = tab
                && std::rc::Rc::ptr_eq(&pane.editor.shared_buffer(), shared_buf)
            {
                pane.file_sync.record_snapshot(path, content, text_gen);
            }
        }
        self.append_log(&format!("[FILE] 💾 {}: {}", log_label, path.display()));
        if path == self.config_path {
            self.sync_config_from_disk_if_modified(None);
        }
        self.notify_file_event(FileEventKind::Saved, Some(path));
    }

    /// Saves any active file, attaches an existing General Editor `SharedBuffer` if `path` is
    /// already open in split view (preserving unsaved edits and conflict state), or reads `path`
    /// from disk, and persists `last_opened_file`.
    ///
    /// Returns `false` if saving the previous file was blocked or reading `path` failed.
    pub fn open_file(&mut self, path: PathBuf, _is_jump: bool) -> bool {
        if self.current_file.as_ref() != Some(&path) {
            if self.current_file.is_some() && !self.save_current_file() {
                return false;
            }

            if let Some(tab_idx) = self.general_panel.find_editor_tab(&path)
                && let Some(crate::ui::panels::general::GeneralTabItem::Editor(pane)) =
                    self.general_panel.tabs.get(tab_idx)
            {
                let shared = pane.editor.shared_buffer();
                self.editor.attach_shared_buffer(shared);
                self.file_sync = pane.file_sync.clone();
            } else {
                match fs::read_to_string(&path) {
                    Ok(content) => {
                        // Detach before `set_text` so opening a new file in Central never
                        // overwrites a sibling split-view General Editor tab's shared buffer.
                        self.editor.detach_to_empty();
                        self.editor.set_text(&content);
                        self.record_open_file_snapshot(&path, &content);
                    }
                    Err(e) => {
                        self.append_log(&format!(
                            "[ERROR] ❌ Failed to open {}: {}",
                            path.display(),
                            e
                        ));
                        return false;
                    }
                }
            }
            self.current_file = Some(path.clone());
            self.vertical_cursor = None;
            self.config.editor.last_opened_file = Some(path.to_string_lossy().to_string());
            self.save_config();
        }
        true
    }

    /// Saves Central and all dirty General Editor tabs. Returns `false` if any save is blocked.
    pub(crate) fn save_all_open_editors(&mut self) -> bool {
        let mut all_ok = true;
        if self.current_file.is_some() && !self.save_current_file() {
            all_ok = false;
        }
        let editor_indices: Vec<usize> = self
            .general_panel
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(idx, tab)| {
                matches!(tab, crate::ui::panels::general::GeneralTabItem::Editor(_)).then_some(idx)
            })
            .collect();
        for tab_idx in editor_indices {
            if !self.save_general_editor_at(tab_idx)
                && let Some(crate::ui::panels::general::GeneralTabItem::Editor(pane)) =
                    self.general_panel.tabs.get(tab_idx)
                && pane.file.is_some()
            {
                all_ok = false;
            }
        }
        all_ok
    }

    /// Saves and closes the currently open file, clearing the editor buffer.
    ///
    /// Returns `false` (leaving the current file open) if external conflict/deletion blocked save.
    pub fn close_file(&mut self) -> bool {
        if self.current_file.is_some() {
            if !self.save_current_file() {
                return false;
            }
            // Detach instead of `clear()` so closing Central never wipes a split General tab.
            self.editor.detach_to_empty();
            self.current_file = None;
            self.file_sync.reset();
            self.vertical_cursor = None;
            self.config.editor.last_opened_file = None;
            self.save_config();
            self.append_log("[SYSTEM] 📁 Closed current file.");
        }
        true
    }
}
