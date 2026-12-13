//! Shared workspace file discovery and sorted directory-listing helpers.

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
