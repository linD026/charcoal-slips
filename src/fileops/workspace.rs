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

/// Normalizes `path` relative to `working_dir`, using pre-canonicalized `canon_wd`
/// to avoid redundant `fs::canonicalize(working_dir)` syscalls during batch sorting.
fn relative_workspace_path_with_canon(
    working_dir: &Path,
    canon_wd: Option<&Path>,
    path: &Path,
) -> PathBuf {
    let rel = if let Ok(r) = path.strip_prefix(working_dir) {
        r.to_path_buf()
    } else if let (Some(wd), Ok(p)) = (canon_wd, fs::canonicalize(path)) {
        p.strip_prefix(wd).map(Path::to_path_buf).unwrap_or(p)
    } else {
        path.to_path_buf()
    };

    rel.components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect()
}

/// Normalizes `path` relative to `working_dir`, resolving relative/canonical mismatches and
/// stripping any leading `./` (`Component::CurDir`) components.
pub fn relative_workspace_path(working_dir: &Path, path: &Path) -> PathBuf {
    let canon_wd = if path.strip_prefix(working_dir).is_err() {
        fs::canonicalize(working_dir).ok()
    } else {
        None
    };
    relative_workspace_path_with_canon(working_dir, canon_wd.as_deref(), path)
}

/// Computes the hierarchical tier from an already-normalized relative path.
fn tier_from_relative_path(rel: &Path) -> u8 {
    let mut comps = rel.components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(first)), Some(_)) => {
            match first.to_string_lossy().as_ref() {
                "src" => 0,
                "bib" => 1,
                "fig" => 2,
                "tab" => 3,
                _ => 5,
            }
        }
        (Some(std::path::Component::Normal(_)), None) => 4,
        _ => 5,
    }
}

/// Returns hierarchical priority tier for a workspace path relative to `working_dir`:
/// `0` = `src/`, `1` = `bib/`, `2` = `fig/`, `3` = `tab/`, `4` = root file, `5` = global/other.
pub fn workspace_tier(working_dir: &Path, path: &Path) -> u8 {
    let rel = relative_workspace_path(working_dir, path);
    tier_from_relative_path(&rel)
}

/// Sorts `paths` in place by `(workspace_tier, relative_workspace_path)`.
///
/// Uses `sort_by_cached_key` and canonicalizes `working_dir` once so each path is
/// normalized once (O(N)) rather than on every comparator call (O(N log N)).
pub fn sort_paths_by_workspace_priority(working_dir: &Path, paths: &mut [PathBuf]) {
    let need_canon = paths.iter().any(|p| p.strip_prefix(working_dir).is_err());
    let canon_wd = if need_canon {
        fs::canonicalize(working_dir).ok()
    } else {
        None
    };
    paths.sort_by_cached_key(|p| {
        let rel = relative_workspace_path_with_canon(working_dir, canon_wd.as_deref(), p);
        let tier = tier_from_relative_path(&rel);
        (tier, rel, p.clone())
    });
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
    sort_paths_by_workspace_priority(working_dir, &mut files);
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
                tmp.path().join("main.tex"),
                tmp.path().join("chapters/intro.tex"),
            ]
        );

        let (dirs, json_files) = list_sorted_dir_entries(tmp.path(), Some("json"), true);
        assert_eq!(dirs, vec![tmp.path().join("chapters")]);
        assert_eq!(json_files, vec![tmp.path().join("cfg.json")]);
    }

    #[test]
    fn workspace_tier_normalizes_paths_and_follows_full_hierarchy() {
        let tmp = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(tmp.path().join("src")).unwrap();
        let abs_src = tmp.path().join("src/intro.tex");
        fs::write(&abs_src, "").unwrap();

        assert_eq!(
            workspace_tier(Path::new("."), Path::new("./src/intro.tex")),
            0
        );
        assert_eq!(workspace_tier(tmp.path(), &abs_src), 0);
        assert_eq!(
            workspace_tier(tmp.path(), &tmp.path().join("bib/refs.bib")),
            1
        );
        assert_eq!(
            workspace_tier(tmp.path(), &tmp.path().join("fig/arch.tex")),
            2
        );
        assert_eq!(
            workspace_tier(tmp.path(), &tmp.path().join("tab/res.tex")),
            3
        );
        assert_eq!(workspace_tier(tmp.path(), &tmp.path().join("main.tex")), 4);
        assert_eq!(
            workspace_tier(tmp.path(), &tmp.path().join("old/intro.tex")),
            5
        );
    }
}
