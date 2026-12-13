use crate::CCslipsApp;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Returns `true` for hidden dot-components (except `.` and `..`), `"target"`, or `extra_ignored`.
fn is_ignored_workspace_component(name: &str, extra_ignored: &[&str]) -> bool {
    (name.starts_with('.') && name != "." && name != "..")
        || name == "target"
        || extra_ignored.contains(&name)
}

/// Returns `true` when `path` is a regular file whose path relative to `working_dir` does not
/// enter any ignored directory (`.git`, `.ccslips`, `target`, or `extra_ignored_dirs`).
pub fn is_searchable_workspace_file(
    working_dir: &Path,
    path: &Path,
    extra_ignored_dirs: &[&str],
) -> bool {
    let rel = path.strip_prefix(working_dir).unwrap_or(path);
    path.is_file()
        && !rel.components().any(|c| {
            let s = c.as_os_str().to_string_lossy();
            is_ignored_workspace_component(&s, extra_ignored_dirs)
        })
}

/// Returns deterministically sorted workspace file paths under `working_dir`.
///
/// When `extensions` is `Some(&[...])`, filters to files whose extension matches any entry
/// case-insensitively. Directories named `.git`, `target`, hidden dot-dirs, or listed in
/// `extra_ignored_dirs` are pruned during traversal.
pub fn collect_workspace_files(
    working_dir: &Path,
    extensions: Option<&[&str]>,
    extra_ignored_dirs: &[&str],
) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(working_dir)
        .into_iter()
        .filter_entry(|entry| {
            // Keep the root entry even if `working_dir` sits inside a dot-prefixed temp path.
            if entry.depth() == 0 {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            !is_ignored_workspace_component(&name, extra_ignored_dirs)
        })
        .flatten()
        .map(|entry| entry.into_path())
        .filter(|path| {
            if !is_searchable_workspace_file(working_dir, path, extra_ignored_dirs) {
                return false;
            }
            match extensions {
                Some(exts) => path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|ext| exts.iter().any(|allowed| ext.eq_ignore_ascii_case(allowed)))
                    .unwrap_or(false),
                None => true,
            }
        })
        .collect();
    files.sort();
    files
}

/// Lists immediate non-hidden child `(directories, files)` of `dir`, sorted lexicographically.
///
/// When `skip_target` is `true`, omits entries named `"target"`. When `file_ext_filter` is
/// `Some(ext)`, includes only files with that lowercase extension.
pub fn list_sorted_dir_entries(
    dir: &Path,
    file_ext_filter: Option<&str>,
    skip_target: bool,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return (dirs, files);
    };

    for entry in entries.flatten() {
        let p = entry.path();
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with('.') || (skip_target && name == "target") {
            continue;
        }
        if p.is_dir() {
            dirs.push(p);
        } else if file_ext_filter.is_none_or(|ext| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        }) {
            files.push(p);
        }
    }

    dirs.sort();
    files.sort();
    (dirs, files)
}

// Tracks the active file/dir operation modal
#[derive(Clone, PartialEq, Debug)]
pub enum FileOperation {
    None,
    CreateFile(PathBuf),
    CreateDir(PathBuf),
    // tracks multiple selections
    Delete(HashSet<PathBuf>),
}

impl CCslipsApp {
    // ==========================================
    // FILE CREATION & DELETION SYSTEM
    // ==========================================
    pub fn execute_file_operation(&mut self) {
        // Take ownership of the operation so we don't borrow `self` during the loop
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
                            self.open_file(target, false); // Auto-open the new file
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
                        Ok(_) => self.append_log(&format!(
                            "[FILE] 📁 Created directory: {}",
                            target.display()
                        )),
                        Err(e) => self
                            .append_log(&format!("[ERROR] ❌ Failed to create directory: {}", e)),
                    }
                }
            }
            FileOperation::Delete(paths) => {
                for path in paths {
                    if !path.exists() {
                        continue;
                    }

                    if let Some(current) = &self.current_file {
                        if current.starts_with(&path) {
                            self.editor_text.clear();
                            self.current_file = None;
                            self.config.editor.last_opened_file = None;
                            self.save_config();
                        }
                    }

                    if path.is_dir() {
                        match fs::remove_dir_all(&path) {
                            Ok(_) => self.append_log(&format!(
                                "[FILE] 🗑 Deleted directory: {}",
                                path.display()
                            )),
                            Err(e) => self.append_log(&format!(
                                "[ERROR] ❌ Failed to delete directory: {}",
                                e
                            )),
                        }
                    } else {
                        match fs::remove_file(&path) {
                            Ok(_) => self
                                .append_log(&format!("[FILE] 🗑 Deleted file: {}", path.display())),
                            Err(e) => {
                                self.append_log(&format!("[ERROR] ❌ Failed to delete file: {}", e))
                            }
                        }
                    }
                }
            }
            FileOperation::None => {}
        }

        self.file_op_input.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_and_list_workspace_entries_skip_hidden_and_filter_ext() {
        let tmp = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(tmp.path().join(".git")).unwrap();
        fs::create_dir_all(tmp.path().join("target")).unwrap();
        fs::create_dir_all(tmp.path().join("chapters")).unwrap();
        fs::write(tmp.path().join("main.tex"), "").unwrap();
        fs::write(tmp.path().join("cfg.json"), "{}").unwrap();
        fs::write(tmp.path().join(".git/config"), "").unwrap();
        fs::write(tmp.path().join("target/out.tex"), "").unwrap();
        fs::write(tmp.path().join("chapters/intro.tex"), "").unwrap();

        let tex = collect_workspace_files(tmp.path(), Some(&["tex"]), &[]);
        assert_eq!(
            tex,
            vec![
                tmp.path().join("chapters/intro.tex"),
                tmp.path().join("main.tex"),
            ]
        );

        let (dirs, json_files) = list_sorted_dir_entries(tmp.path(), Some("json"), true);
        assert_eq!(dirs, vec![tmp.path().join("chapters")]);
        assert_eq!(json_files, vec![tmp.path().join("cfg.json")]);
    }
}
