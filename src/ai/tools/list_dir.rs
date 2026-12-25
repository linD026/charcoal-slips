//! Workspace-scoped read-only directory listing tool (`list_dir`).
//!
//! Lists immediate or bounded-depth (`1..=3`) non-ignored entries strictly inside the
//! canonicalized workspace root, reusing `fileops::workspace::resolve_workspace_path`,
//! `is_ignored_workspace_component`, and `monitor::format_bytes`.

use super::ToolSpec;
use crate::ai::pmm::context::AgentContext;
use crate::fileops::workspace::{
    has_ignored_component, is_ignored_workspace_component, resolve_workspace_path,
};
use crate::monitor::format_bytes;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Maximum recursion depth allowed by `list_dir`.
pub const MAX_LIST_DIR_DEPTH: usize = 3;

pub const LIST_DIR_TOOL: ToolSpec = ToolSpec {
    name: "list_dir",
    label: "List Directory",
    tooltip: "Lists files and folders inside the current workspace (depth 1-3, bounded entries).",
    description: "List non-ignored directories (trailing `/`) and files (with sizes) inside a workspace directory, with optional `path` (default `\".\"`) and bounded `depth` (default `1`, max `3`).",
    guideline: "Call when you need to discover workspace files before reading them with `read_file`. Hidden/ignored paths (`.git`, `.ccslips`, `target`, dotfiles) and paths outside the workspace are skipped or blocked.",
    followup_prompt: "Pick the relevant file paths from the directory listing above and call `read_file` to inspect them.",
    has_executor: true,
    stateless_by_default: false,
    requires_selection: false,
    scope: super::ToolScope::Both,
    schema_fn: list_dir_tool_schema,
};

/// JSON tool schema describing `list_dir`.
pub fn list_dir_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "list_dir",
            "description": LIST_DIR_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Optional workspace-relative directory path (default: \".\")."
                    },
                    "depth": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 3,
                        "description": "Optional traversal depth (default: 1, clamped to 1..=3)."
                    }
                },
                "required": []
            }
        }
    })
}

/// Parses `(path, clamped_depth, was_clamped)` from `list_dir` JSON arguments.
pub fn parse_list_dir_args(args: &Value) -> Result<(String, usize, bool), String> {
    let path = match args.get("path") {
        None | Some(Value::Null) => ".".to_string(),
        Some(v) => {
            let s = v
                .as_str()
                .map(str::trim)
                .ok_or_else(|| "`path` must be a string.".to_string())?;
            if s.is_empty() {
                ".".to_string()
            } else {
                s.to_string()
            }
        }
    };

    let (depth, clamped) = match args.get("depth") {
        None | Some(Value::Null) => (1usize, false),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| "`depth` must be a positive integer (1..=3).".to_string())?;
            if n < 1 {
                return Err("`depth` must be >= 1.".to_string());
            }
            let d = usize::try_from(n).unwrap_or(usize::MAX);
            if d > MAX_LIST_DIR_DEPTH {
                (MAX_LIST_DIR_DEPTH, true)
            } else {
                (d, false)
            }
        }
    };

    Ok((path, depth, clamped))
}

/// Executes `list_dir` against `canon_root` with entry-count cap and per-agent dedup.
pub(crate) fn execute_list_dir(
    args: &Value,
    canon_root: Option<&Path>,
    max_entries: usize,
    agent_ctx: &mut AgentContext,
) -> String {
    let Some(root) = canon_root else {
        return "No valid workspace directory is configured.".to_string();
    };
    let (raw_path, depth, was_clamped) = match parse_list_dir_args(args) {
        Ok(parsed) => parsed,
        Err(err) => return err,
    };
    let (canon_dir, rel_dir) = match resolve_workspace_path(root, &raw_path) {
        Ok(pair) => pair,
        Err(err) => return err,
    };
    let display_rel = if rel_dir.as_os_str().is_empty() {
        ".".to_string()
    } else {
        rel_dir.to_string_lossy().into_owned()
    };

    let meta = match fs::metadata(&canon_dir) {
        Ok(m) => m,
        Err(err) => return format!("Failed to inspect '{}': {}", display_rel, err),
    };
    if !meta.is_dir() {
        return format!("Path '{}' is a file; use `read_file` instead.", display_rel);
    }

    let dedup_key = (canon_dir.clone(), depth);
    if agent_ctx.already_listed_dir(&dedup_key) {
        return format!("[Dir: {} | depth={}]\n(already listed)", display_rel, depth);
    }

    let cap = max_entries.max(1);
    let mut entries = Vec::new();
    let mut truncated = false;
    let mut visited = HashSet::new();
    visited.insert(canon_dir.clone());

    if let Err(err) = collect_dir_entries(
        root,
        &canon_dir,
        &canon_dir,
        1,
        depth,
        cap,
        &mut visited,
        &mut entries,
        &mut truncated,
    ) {
        return format!("Failed to list directory '{}': {}", display_rel, err);
    }

    agent_ctx.mark_listed_dir(dedup_key);

    let clamp_note = if was_clamped {
        format!(" | depth clamped to {}", MAX_LIST_DIR_DEPTH)
    } else {
        String::new()
    };
    let trunc_note = if truncated {
        format!(
            " | truncated at {} entries — narrow `path` or lower `depth`",
            cap
        )
    } else {
        String::new()
    };

    if entries.is_empty() {
        return format!(
            "[Dir: {} | depth={}{}]\n(empty directory)",
            display_rel, depth, clamp_note
        );
    }

    format!(
        "[Dir: {} | depth={} | {} entries{}{}]\n{}",
        display_rel,
        depth,
        entries.len(),
        clamp_note,
        trunc_note,
        entries.join("\n")
    )
}

#[allow(clippy::too_many_arguments)]
fn collect_dir_entries(
    canon_root: &Path,
    base_dir: &Path,
    current_dir: &Path,
    current_depth: usize,
    max_depth: usize,
    cap: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<String>,
    truncated: &mut bool,
) -> std::io::Result<()> {
    let read_dir = match fs::read_dir(current_dir) {
        Ok(rd) => rd,
        Err(err) if current_depth == 1 => return Err(err),
        Err(_) => return Ok(()),
    };

    let mut dirs: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    let mut files: Vec<(String, u64)> = Vec::new();

    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_ignored_workspace_component(&name, &[]) {
            continue;
        }
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let (target_path, is_dir, size) = if file_type.is_symlink() {
            let Ok(canon_target) = fs::canonicalize(&path) else {
                continue;
            };
            if !canon_target.starts_with(canon_root) {
                continue;
            }
            let rel_root = canon_target
                .strip_prefix(canon_root)
                .unwrap_or(Path::new(""));
            if has_ignored_component(rel_root, &[]) {
                continue;
            }
            let Ok(meta) = fs::metadata(&canon_target) else {
                continue;
            };
            (canon_target, meta.is_dir(), meta.len())
        } else if file_type.is_dir() {
            let canon_target = if current_depth < max_depth {
                fs::canonicalize(&path).unwrap_or_else(|_| path.clone())
            } else {
                path.clone()
            };
            (canon_target, true, 0)
        } else if file_type.is_file() {
            let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
            (path.clone(), false, len)
        } else {
            continue;
        };

        let rel_display = path
            .strip_prefix(base_dir)
            .unwrap_or(path.as_path())
            .to_string_lossy()
            .into_owned();
        if is_dir {
            dirs.push((rel_display, path, target_path));
        } else {
            files.push((rel_display, size));
        }
    }

    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    files.sort_by(|a, b| a.0.cmp(&b.0));

    for (rel_display, entry_path, canon_target) in dirs {
        if out.len() >= cap {
            *truncated = true;
            return Ok(());
        }
        out.push(format!("{}/", rel_display));
        if current_depth < max_depth && visited.insert(canon_target.clone()) {
            let _ = collect_dir_entries(
                canon_root,
                base_dir,
                &entry_path,
                current_depth + 1,
                max_depth,
                cap,
                visited,
                out,
                truncated,
            );
            // Pop on backtrack so symlinked subtrees visited deeper don't hide shallower occurrences.
            visited.remove(&canon_target);
            if *truncated {
                return Ok(());
            }
        }
    }

    for (rel_display, size) in files {
        if out.len() >= cap {
            *truncated = true;
            return Ok(());
        }
        let len = usize::try_from(size).unwrap_or(usize::MAX);
        out.push(format!("{} ({})", rel_display, format_bytes(len)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_ctx() -> AgentContext {
        AgentContext::with_history("sys".into(), &[], "u".into(), 4096)
    }

    #[test]
    fn list_dir_respects_depth_ignore_rules_caps_and_dedup() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(root.join("chapters/nested/deep")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("main.tex"), "hello").unwrap();
        fs::write(root.join(".env"), "x=1").unwrap();
        fs::write(root.join("chapters/a.tex"), "abc").unwrap();
        fs::write(root.join("chapters/nested/b.tex"), "def").unwrap();
        fs::write(root.join("chapters/nested/deep/c.tex"), "ghi").unwrap();
        fs::write(outside.path().join("ext.txt"), "nope").unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), root.join("ext_link")).unwrap();

        let mut ctx = new_ctx();
        let d1 = execute_list_dir(&json!({}), Some(&root), 50, &mut ctx);
        assert!(d1.contains("chapters/"));
        assert!(d1.contains("main.tex (5 B)"));
        assert!(!d1.contains(".git"));
        assert!(!d1.contains("target"));
        assert!(!d1.contains(".env"));
        assert!(!d1.contains("chapters/a.tex"));
        assert!(!d1.contains("ext_link"));

        let dup = execute_list_dir(&json!({ "path": "." }), Some(&root), 50, &mut ctx);
        assert!(dup.contains("already listed"));

        let clamped = execute_list_dir(&json!({ "depth": 9 }), Some(&root), 50, &mut ctx);
        assert!(clamped.contains("depth clamped to 3"));
        assert!(clamped.contains("chapters/a.tex"));
        assert!(clamped.contains("chapters/nested/b.tex"));
        assert!(!clamped.contains("chapters/nested/deep/c.tex"));

        let capped = execute_list_dir(
            &json!({ "path": "chapters", "depth": 3 }),
            Some(&root),
            2,
            &mut ctx,
        );
        assert!(capped.contains("truncated at 2 entries"));

        let file_err = execute_list_dir(&json!({ "path": "main.tex" }), Some(&root), 50, &mut ctx);
        assert!(file_err.contains("read_file"));
    }
}
