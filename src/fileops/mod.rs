//! Shared workspace file operations, traversal utilities, and lifecycle hook API.

pub mod hooks;
pub mod sync;
pub mod workspace;

pub use hooks::{FileEvent, FileEventKind, FileOpHook, dispatch_file_hooks};
pub use sync::{ExternalFileState, OpenFileSyncState};
pub use workspace::{
    collect_workspace_files, invalidate_dir_cache, list_sorted_dir_entries,
    relative_workspace_path, sort_paths_by_workspace_priority, workspace_tier,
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
                if !self.file_op_input.is_empty() {
                    let target = base_path.join(&self.file_op_input);
                    match fs::File::create(&target) {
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
                if !self.file_op_input.is_empty() {
                    let target = base_path.join(&self.file_op_input);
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
                for path in paths {
                    if !path.exists() {
                        continue;
                    }

                    if let Some(current) = &self.current_file
                        && current.starts_with(&path)
                    {
                        self.editor.clear();
                        self.current_file = None;
                        self.file_sync.reset();
                        self.config.editor.last_opened_file = None;
                        self.save_config();
                    }

                    if path.is_dir() {
                        match fs::remove_dir_all(&path) {
                            Ok(_) => {
                                deleted_any = true;
                                self.append_log(&format!(
                                    "[FILE] 🗑 Deleted directory: {}",
                                    path.display()
                                ));
                            }
                            Err(e) => self.append_log(&format!(
                                "[ERROR] ❌ Failed to delete directory: {}",
                                e
                            )),
                        }
                    } else {
                        match fs::remove_file(&path) {
                            Ok(_) => {
                                deleted_any = true;
                                self.append_log(&format!(
                                    "[FILE] 🗑 Deleted file: {}",
                                    path.display()
                                ));
                            }
                            Err(e) => {
                                self.append_log(&format!("[ERROR] ❌ Failed to delete file: {}", e))
                            }
                        }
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
        self.write_current_file_unchecked();
        true
    }

    /// Writes the active editor buffer to disk unconditionally and refreshes the sync snapshot.
    pub(crate) fn write_current_file_unchecked(&mut self) {
        if let Some(path) = self.current_file.clone() {
            let content = self.editor.flat_text().to_string();
            let text_gen = self.editor.text_generation();
            let shared_buf = self.editor.shared_buffer();
            match fs::write(&path, &content) {
                Ok(_) => {
                    self.finish_file_save(&path, &content, text_gen, &shared_buf, "Saved");
                }
                Err(e) => self.append_log(&format!("[ERROR] ❌ Save Failed: {}", e)),
            }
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
        if path == self.config_path || path.file_name() == self.config_path.file_name() {
            self.sync_config_from_disk_if_modified(None);
        }
        self.notify_file_event(FileEventKind::Saved, Some(path));
    }

    /// Saves any active file, reads `path` into the editor, and persists `last_opened_file`.
    ///
    /// Returns `false` (leaving the current file open) if external conflict/deletion blocked save.
    pub fn open_file(&mut self, path: PathBuf, _is_jump: bool) -> bool {
        if self.current_file.as_ref() != Some(&path) {
            if self.current_file.is_some() && !self.save_current_file() {
                return false;
            }

            if let Ok(content) = fs::read_to_string(&path) {
                self.editor.set_text(&content);
                self.current_file = Some(path.clone());
                self.record_open_file_snapshot(&path, &content);
                self.config.editor.last_opened_file = Some(path.to_string_lossy().to_string());
                self.save_config();
            }
        }
        true
    }

    /// Saves and closes the currently open file, clearing the editor buffer.
    ///
    /// Returns `false` (leaving the current file open) if external conflict/deletion blocked save.
    pub fn close_file(&mut self) -> bool {
        if self.current_file.is_some() {
            if !self.save_current_file() {
                return false;
            }
            self.editor.clear();
            self.current_file = None;
            self.file_sync.reset();
            self.config.editor.last_opened_file = None;
            self.save_config();
            self.append_log("[SYSTEM] 📁 Closed current file.");
        }
        true
    }
}
