//! Shared workspace file discovery and sorted directory-listing helpers.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const DIR_CACHE_TTL: Duration = Duration::from_millis(500);
const DIR_CACHE_MAX_ENTRIES: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct DirCacheKey {
    dir: PathBuf,
    file_ext_filter: Option<String>,
    skip_target: bool,
}

type DirCacheValue = Arc<(Vec<PathBuf>, Vec<PathBuf>)>;
type DirCacheMap = HashMap<DirCacheKey, (Instant, DirCacheValue)>;

fn dir_cache() -> &'static Mutex<DirCacheMap> {
    static CACHE: OnceLock<Mutex<DirCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Clears the shared [`list_sorted_dir_entries`] cache so workspace mutations show immediately.
pub fn invalidate_dir_cache() {
    if let Ok(mut cache) = dir_cache().lock() {
        cache.clear();
    }
}

/// Writes `content` to `path` atomically via a sibling temp file, `sync_all`, permission
/// preservation, and `rename` so crashes or concurrent readers never see truncated files.
pub(crate) fn atomic_write_file(path: &Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    // Resolve symlink target so atomic rename updates the target instead of unlinking the symlink.
    let target_buf = if fs::symlink_metadata(path)
        .ok()
        .is_some_and(|m| m.file_type().is_symlink())
    {
        fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let target = target_buf.as_path();

    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file_name = target.file_name().and_then(|n| n.to_str()).unwrap_or("tmp");
    let pid = std::process::id();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp_path = parent.join(format!(
        ".{}.ccslips-{}-{}-{}.tmp",
        file_name, pid, nanos, seq
    ));
    let existing_perms = fs::metadata(target).ok().map(|m| m.permissions());

    let mut created = false;
    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        created = true;
        if let Some(perms) = existing_perms {
            let _ = f.set_permissions(perms);
        }
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp_path, target)?;
        Ok(())
    })();

    if write_res.is_err() && created {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

/// Returns `true` for hidden dot-components (except `.` and `..`), `"target"`, or `extra_ignored`.
pub(crate) fn is_ignored_workspace_component(name: &str, extra_ignored: &[&str]) -> bool {
    (name.starts_with('.') && name != "." && name != "..")
        || name == "target"
        || extra_ignored.contains(&name)
}

/// Returns `true` when any normal component in `rel` is ignored (hidden dot, `.git`, `.ccslips`,
/// `target`, or in `extra_ignored`).
pub(crate) fn has_ignored_component(rel: &Path, extra_ignored: &[&str]) -> bool {
    rel.components().any(|c| match c {
        std::path::Component::Normal(part) => {
            is_ignored_workspace_component(&part.to_string_lossy(), extra_ignored)
        }
        _ => false,
    })
}

/// Resolves `raw_path` (relative to `canon_root` or absolute inside it) to `(canonical_path, rel_path)`.
///
/// Rejects empty paths, paths escaping `canon_root` via `..` or symlinks, and paths whose
/// relative components enter any ignored directory or dot-file/dir (`.git`, `.ccslips`, `target`, etc.).
pub(crate) fn resolve_workspace_path(
    canon_root: &Path,
    raw_path: &str,
) -> Result<(PathBuf, PathBuf), String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("Path must not be empty.".to_string());
    }
    let raw = Path::new(trimmed);
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        canon_root.join(raw)
    };
    let canon = fs::canonicalize(&candidate)
        .map_err(|err| format!("Path '{}' not found or inaccessible: {}", trimmed, err))?;
    if !canon.starts_with(canon_root) {
        return Err(format!(
            "Path '{}' resolves outside the workspace root.",
            trimmed
        ));
    }
    let rel = canon
        .strip_prefix(canon_root)
        .map(Path::to_path_buf)
        .unwrap_or_default();
    if has_ignored_component(&rel, &[]) {
        return Err(format!(
            "Path '{}' is ignored by workspace rules (hidden/dot, .git, .ccslips, or target).",
            trimmed
        ));
    }
    Ok((canon, rel))
}

/// Canonicalizes `working_dir` at most once when any path in `paths` lacks a direct prefix match.
pub(crate) fn canonical_wd_if_needed<'a>(
    working_dir: &Path,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Option<PathBuf> {
    if paths
        .into_iter()
        .any(|p| p.strip_prefix(working_dir).is_err())
    {
        fs::canonicalize(working_dir).ok()
    } else {
        None
    }
}

/// Normalizes `path` relative to `working_dir`, using pre-canonicalized `canon_wd`
/// to avoid redundant `fs::canonicalize(working_dir)` syscalls during batch sorting.
pub(crate) fn relative_workspace_path_with_canon(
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
pub(crate) fn tier_from_relative_path(rel: &Path) -> u8 {
    let mut comps = rel.components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(first)), Some(_)) => {
            match first.to_string_lossy().as_ref() {
                "src" => 0,
                "bib" => 1,
                "fig" | "figs" => 2,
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
    let canon_wd = canonical_wd_if_needed(working_dir, paths.iter().map(PathBuf::as_path));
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
/// Returns `true` when `path` resolves strictly inside `canon_root` (following symlinks)
/// and does not enter any ignored workspace component.
pub(crate) fn is_within_workspace_canon(canon_root: &Path, path: &Path) -> bool {
    let Ok(canon_target) = fs::canonicalize(path) else {
        return false;
    };
    let Ok(rel) = canon_target.strip_prefix(canon_root) else {
        return false;
    };
    !has_ignored_component(rel, &[])
}

/// Validates a user-supplied creation path relative to `base_path` inside `working_dir`.
/// Rejects empty names, absolute paths, `..` traversal, ignored components, and escaping symlinks.
pub(crate) fn resolve_create_target(
    working_dir: &Path,
    base_path: &Path,
    name: &str,
) -> Result<PathBuf, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Name must not be empty.".to_string());
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(format!(
            "Refused path '{}': must stay relative inside the workspace.",
            trimmed
        ));
    }
    if has_ignored_component(rel, &[]) {
        return Err(format!(
            "Refused path '{}': cannot create inside hidden or ignored directories.",
            trimmed
        ));
    }
    let canon_root = fs::canonicalize(working_dir)
        .map_err(|e| format!("Failed to resolve workspace root: {e}"))?;
    let canon_base = fs::canonicalize(base_path)
        .map_err(|e| format!("Failed to resolve parent directory: {e}"))?;
    if !canon_base.starts_with(&canon_root) {
        return Err("Parent directory escapes the workspace root.".to_string());
    }
    let base_rel = canon_base
        .strip_prefix(&canon_root)
        .unwrap_or(Path::new(""));
    if has_ignored_component(base_rel, &[]) {
        return Err("Cannot create inside hidden or ignored directories.".to_string());
    }
    // Check existing intermediate ancestors stay inside the workspace (guards symlinked parents).
    let mut cur = canon_base.clone();
    for comp in rel.components() {
        if let std::path::Component::Normal(part) = comp {
            cur.push(part);
            if (cur.exists() || cur.symlink_metadata().is_ok())
                && !is_within_workspace_canon(&canon_root, &cur)
            {
                return Err(format!(
                    "Refused path '{}': existing ancestor escapes the workspace.",
                    trimmed
                ));
            }
        }
    }
    Ok(canon_base.join(rel))
}

pub fn collect_workspace_files(
    working_dir: &Path,
    extensions: Option<&[&str]>,
    extra_ignored_dirs: &[&str],
) -> Vec<PathBuf> {
    let canon_root = fs::canonicalize(working_dir).ok();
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
        .filter(|entry| {
            let ft = entry.file_type();
            if ft.is_symlink() {
                entry.path().is_file()
                    && canon_root
                        .as_deref()
                        .is_some_and(|root| is_within_workspace_canon(root, entry.path()))
            } else {
                ft.is_file()
            }
        })
        .map(|entry| entry.into_path())
        .filter(|path| match extensions {
            Some(exts) => path
                .extension()
                .and_then(|e| e.to_str())
                .map(|ext| exts.iter().any(|allowed| ext.eq_ignore_ascii_case(allowed)))
                .unwrap_or(false),
            None => true,
        })
        .collect();
    sort_paths_by_workspace_priority(working_dir, &mut files);
    files
}

/// Lists immediate non-hidden child `(directories, files)` of `dir`, sorted lexicographically.
///
/// Uses `entry.file_type()` (falling back to `is_dir()` only for symlinks) to avoid redundant
/// `stat` syscalls, and caches results behind an `Arc` for a short TTL (cleared by
/// [`invalidate_dir_cache`]) so per-frame UI trees never clone path lists or hit disk 60x/s.
///
/// When `skip_target` is `true`, omits entries named `"target"`. When `file_ext_filter` is
/// `Some(ext)`, includes only files matching `ext` ASCII case-insensitively.
pub fn list_sorted_dir_entries(
    dir: &Path,
    file_ext_filter: Option<&str>,
    skip_target: bool,
) -> Arc<(Vec<PathBuf>, Vec<PathBuf>)> {
    let key = DirCacheKey {
        dir: dir.to_path_buf(),
        file_ext_filter: file_ext_filter.map(|e| e.to_ascii_lowercase()),
        skip_target,
    };
    let now = Instant::now();
    if let Ok(cache) = dir_cache().lock()
        && let Some((ts, cached)) = cache.get(&key)
        && now.duration_since(*ts) < DIR_CACHE_TTL
    {
        return Arc::clone(cached);
    }

    let canon_dir = fs::canonicalize(dir).ok();
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            if name.starts_with('.') || (skip_target && name == "target") {
                continue;
            }
            let ft = entry.file_type().ok();
            let is_symlink = ft.as_ref().is_some_and(|t| t.is_symlink());
            if is_symlink
                && !canon_dir
                    .as_deref()
                    .is_some_and(|root| is_within_workspace_canon(root, &p))
            {
                continue;
            }
            let is_dir = ft
                .map(|t| {
                    if t.is_symlink() {
                        p.is_dir()
                    } else {
                        t.is_dir()
                    }
                })
                .unwrap_or_else(|| p.is_dir());
            if is_dir {
                dirs.push(p);
            } else if key.file_ext_filter.as_deref().is_none_or(|ext| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(ext))
            }) {
                files.push(p);
            }
        }
    }

    dirs.sort();
    files.sort();
    let result = Arc::new((dirs, files));
    if let Ok(mut cache) = dir_cache().lock() {
        if cache.len() >= DIR_CACHE_MAX_ENTRIES {
            cache.clear();
        }
        cache.insert(key, (now, Arc::clone(&result)));
    }
    result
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

        let listed = list_sorted_dir_entries(tmp.path(), Some("json"), true);
        let (dirs, json_files) = &*listed;
        assert_eq!(dirs, &vec![tmp.path().join("chapters")]);
        assert_eq!(json_files, &vec![tmp.path().join("cfg.json")]);
    }

    #[test]
    fn dir_cache_invalidates_immediately_on_request() {
        let tmp = tempfile::tempdir().expect("tempdir");
        fs::write(tmp.path().join("a.tex"), "").unwrap();
        let listed1 = list_sorted_dir_entries(tmp.path(), Some("tex"), false);
        assert_eq!(listed1.1.len(), 1);

        fs::write(tmp.path().join("b.tex"), "").unwrap();
        invalidate_dir_cache();
        let listed2 = list_sorted_dir_entries(tmp.path(), Some("tex"), false);
        assert_eq!(listed2.1.len(), 2);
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
