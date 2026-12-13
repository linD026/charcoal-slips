//! Shared workspace file operations, traversal utilities, and lifecycle hook API.

pub mod hooks;
pub mod workspace;

pub use hooks::{FileEvent, FileEventKind, FileOpHook, dispatch_file_hooks};
pub use workspace::{collect_workspace_files, list_sorted_dir_entries};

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
        let working_dir = PathBuf::from(&self.config.build.working_directory);
        let event = FileEvent {
            kind,
            path,
            working_dir: &working_dir,
        };
        dispatch_file_hooks(
            &event,
            &mut [
                &mut self.workspace_intel,
                &mut self.bib_cache,
                &mut self.label_cache,
            ],
        );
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
                        self.editor_text.clear();
                        self.current_file = None;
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
}
