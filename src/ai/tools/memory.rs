//! Main-agent persistent project memory tool (`memory`).
//!
//! Backed privately by `<workspace>/.ccslips/AGENT_MEMORY.md`. The tool schema, guidelines,
//! outputs, and error messages deliberately omit the backing path and filename so the agent
//! interacts strictly through the `memory` interface (`read`, `append`, `write`, `clear`).
//! Scoped strictly to [`super::ToolScope::MainOnly`] so worker sub-agents remain stateless.

use super::ToolSpec;
use crate::ai::pmm::context::AgentContext;
use crate::utils::truncate_utf8_bytes;
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MEMORY_DIR_NAME: &str = ".ccslips";
const MEMORY_FILE_NAME: &str = "AGENT_MEMORY.md";
static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Returns the backing path for persistent agent memory under `workspace_root` (UI/internal only).
pub(crate) fn agent_memory_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join(MEMORY_DIR_NAME).join(MEMORY_FILE_NAME)
}

pub const MEMORY_TOOL: ToolSpec = ToolSpec {
    name: "memory",
    label: "Project Memory",
    tooltip: "Reads, appends, overwrites, or clears persistent cross-session project notes (main agent only).",
    description: "Read or update persistent project memory shared across sessions. Supports `action`: `\"read\"`, `\"append\"`, `\"write\"`, or `\"clear\"`.",
    guideline: "Use `memory` to recall or save durable project facts (conventions, macros, structure, recurring feedback). Call `memory(action=\"read\")` before `write` or `clear` when notes may already exist, and pass any relevant notes explicitly in each sub-agent's `task_prompt` when calling `fork_subagents` (sub-agents cannot access `memory`).",
    followup_prompt: "Use the persistent project memory result above to guide your next step or final answer. Keep saved notes concise and factual.",
    has_executor: true,
    stateless_by_default: false,
    requires_selection: false,
    scope: super::ToolScope::MainOnly,
    schema_fn: memory_tool_schema,
};

/// JSON tool schema describing `memory` (without exposing the backing storage path).
pub fn memory_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "memory",
            "description": MEMORY_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["read", "append", "write", "clear"],
                        "description": "Operation to perform on persistent project memory."
                    },
                    "content": {
                        "type": "string",
                        "description": "Markdown text required for `append` and `write` actions."
                    }
                },
                "required": ["action"]
            }
        }
    })
}

/// Validated arguments parsed from a `memory` tool call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryAction {
    Read,
    Append(String),
    Write(String),
    Clear,
}

/// Parses and validates the JSON arguments passed to `memory`.
pub fn parse_memory_args(args: &Value) -> Result<MemoryAction, String> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| {
            "Missing `action` string for `memory` (expected \"read\", \"append\", \"write\", or \"clear\")."
                .to_string()
        })?;

    match action.as_str() {
        "read" => Ok(MemoryAction::Read),
        "clear" => Ok(MemoryAction::Clear),
        "append" | "write" => {
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("Action '{}' requires a `content` string.", action))?;
            if content.trim().is_empty() {
                return if action == "write" {
                    Err("`content` must be non-empty for `write` (use `action: \"clear\"` to empty memory).".to_string())
                } else {
                    Err("`content` must be non-empty for `append`.".to_string())
                };
            }
            if action == "append" {
                Ok(MemoryAction::Append(content.to_string()))
            } else {
                Ok(MemoryAction::Write(content.to_string()))
            }
        }
        other => Err(format!(
            "Unknown `memory` action '{}' (expected \"read\", \"append\", \"write\", or \"clear\").",
            other
        )),
    }
}

/// Resolves the private storage dir/file inside `canon_root`, rejecting any symlink
/// (even in-workspace targets) so writes/clears can never redirect to another file.
fn resolve_memory_storage(canon_root: &Path) -> Result<(PathBuf, PathBuf), String> {
    let dir_candidate = canon_root.join(MEMORY_DIR_NAME);
    let resolved_dir = match fs::symlink_metadata(&dir_candidate) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err("Persistent project memory storage is invalid.".to_string());
            }
            let canon_dir = fs::canonicalize(&dir_candidate)
                .map_err(|_| "Persistent project memory storage is inaccessible.".to_string())?;
            if !canon_dir.starts_with(canon_root) || !canon_dir.is_dir() {
                return Err(
                    "Persistent project memory storage is outside the workspace.".to_string(),
                );
            }
            canon_dir
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => dir_candidate,
        Err(_) => return Err("Persistent project memory storage is inaccessible.".to_string()),
    };

    let file_candidate = resolved_dir.join(MEMORY_FILE_NAME);
    let resolved_file = match fs::symlink_metadata(&file_candidate) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err("Persistent project memory storage is invalid.".to_string());
            }
            let canon_file = fs::canonicalize(&file_candidate)
                .map_err(|_| "Persistent project memory storage is inaccessible.".to_string())?;
            if !canon_file.starts_with(canon_root) || !canon_file.is_file() {
                return Err("Persistent project memory storage is invalid.".to_string());
            }
            canon_file
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => file_candidate,
        Err(_) => return Err("Persistent project memory storage is inaccessible.".to_string()),
    };

    Ok((resolved_dir, resolved_file))
}

/// Reads at most `cap_bytes + 1` bytes from `file_path`, returning `(text, total_file_bytes)`.
fn read_existing_memory_bounded(
    file_path: &Path,
    cap_bytes: usize,
) -> Result<Option<(String, u64)>, String> {
    let file = match File::open(file_path) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Failed to read persistent project memory.".to_string()),
    };
    let meta = file
        .metadata()
        .map_err(|_| "Failed to inspect persistent project memory.".to_string())?;
    if !meta.is_file() {
        return Err("Persistent project memory storage is invalid.".to_string());
    }
    let total_len = meta.len();
    let limit = (cap_bytes as u64).saturating_add(1);
    let mut bytes = Vec::with_capacity(total_len.min(limit) as usize);
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|_| "Failed to read persistent project memory.".to_string())?;
    if bytes.contains(&0) {
        return Err("Persistent project memory contains invalid binary data.".to_string());
    }
    let text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) if total_len > cap_bytes as u64 && err.utf8_error().error_len().is_none() => {
            // Valid incomplete UTF-8 sequence split cleanly at the bounded read cap.
            let valid = err.utf8_error().valid_up_to();
            let mut raw = err.into_bytes();
            raw.truncate(valid);
            String::from_utf8(raw).unwrap_or_default()
        }
        Err(_) => return Err("Persistent project memory contains invalid UTF-8.".to_string()),
    };
    Ok(Some((text, total_len)))
}

fn atomic_write_memory(
    canon_root: &Path,
    dir_path: &Path,
    file_path: &Path,
    content: &str,
) -> Result<(), String> {
    fs::create_dir_all(dir_path)
        .map_err(|_| "Failed to prepare persistent project memory storage.".to_string())?;
    let canon_dir = fs::canonicalize(dir_path)
        .map_err(|_| "Persistent project memory storage is inaccessible.".to_string())?;
    if !canon_dir.starts_with(canon_root) || !canon_dir.is_dir() {
        return Err("Persistent project memory storage is outside the workspace.".to_string());
    }

    let nonce = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = canon_dir.join(format!(".memory_tmp_{}_{}", std::process::id(), nonce));
    let write_res = (|| -> Result<(), String> {
        let mut f = File::create(&tmp_path)
            .map_err(|_| "Failed to write persistent project memory.".to_string())?;
        f.write_all(content.as_bytes())
            .map_err(|_| "Failed to write persistent project memory.".to_string())?;
        f.flush()
            .map_err(|_| "Failed to flush persistent project memory.".to_string())?;
        f.sync_all()
            .map_err(|_| "Failed to sync persistent project memory.".to_string())?;
        fs::rename(&tmp_path, file_path)
            .map_err(|_| "Failed to commit persistent project memory.".to_string())?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

/// Executes `memory` strictly against `canon_root` without exposing the storage path.
pub(crate) fn execute_memory(
    args: &Value,
    canon_root: Option<&Path>,
    max_bytes: usize,
    agent_ctx: &mut AgentContext,
) -> String {
    let Some(root) = canon_root else {
        return "Persistent project memory is unavailable (no workspace configured).".to_string();
    };
    let action = match parse_memory_args(args) {
        Ok(a) => a,
        Err(err) => return err,
    };
    let (dir_path, file_path) = match resolve_memory_storage(root) {
        Ok(pair) => pair,
        Err(err) => return err,
    };
    let cap_bytes = max_bytes.max(1);

    match action {
        MemoryAction::Read => {
            if agent_ctx.is_memory_read_unchanged() {
                return "[Project Memory]\n(already read above; unchanged)".to_string();
            }
            match read_existing_memory_bounded(&file_path, cap_bytes) {
                Ok(None) => {
                    agent_ctx.mark_memory_read();
                    "[Project Memory]\n(empty — no saved project memory yet)".to_string()
                }
                Ok(Some((text, total_len)))
                    if total_len <= cap_bytes as u64 && text.trim().is_empty() =>
                {
                    agent_ctx.mark_memory_read();
                    "[Project Memory]\n(empty — no saved project memory yet)".to_string()
                }
                Ok(Some((text, total_len))) => {
                    agent_ctx.mark_memory_read();
                    if total_len > cap_bytes as u64 {
                        let clipped = truncate_utf8_bytes(&text, cap_bytes);
                        format!(
                            "[Project Memory | truncated at {} of {} bytes — condense with action=\"write\"]\n{}",
                            clipped.len(),
                            total_len,
                            clipped
                        )
                    } else {
                        format!(
                            "[Project Memory | {} / {} bytes]\n{}",
                            text.len(),
                            cap_bytes,
                            text
                        )
                    }
                }
                Err(err) => {
                    // Mark read so the model can recover via `write` or `clear` after seeing the error.
                    agent_ctx.mark_memory_mutated(true);
                    err
                }
            }
        }
        MemoryAction::Append(addition) => {
            let existing = match read_existing_memory_bounded(&file_path, cap_bytes) {
                Ok(Some((_, total_len))) if total_len > cap_bytes as u64 => {
                    return format!(
                        "[Project Memory]\nRefused append: existing memory ({} bytes) already exceeds limit ({} bytes). Call `read` and condense with `write`.",
                        total_len, cap_bytes
                    );
                }
                Ok(Some((text, _))) => text,
                Ok(None) => String::new(),
                Err(err) => return err,
            };
            let combined = if existing.trim().is_empty() {
                addition
            } else {
                format!("{}\n\n{}", existing.trim_end(), addition.trim_start())
            };
            if combined.len() > cap_bytes {
                return format!(
                    "[Project Memory]\nRefused append: resulting size ({} bytes) exceeds limit ({} bytes). Call `read` and condense with `write`.",
                    combined.len(),
                    cap_bytes
                );
            }
            if let Err(err) = atomic_write_memory(root, &dir_path, &file_path, &combined) {
                return err;
            }
            agent_ctx.mark_memory_mutated(false);
            format!(
                "[Project Memory]\nAppended ({} / {} bytes stored).",
                combined.len(),
                cap_bytes
            )
        }
        MemoryAction::Write(content) => {
            let existing_non_empty = match read_existing_memory_bounded(&file_path, cap_bytes) {
                Ok(Some((text, total_len))) => {
                    total_len > cap_bytes as u64 || (total_len > 0 && !text.trim().is_empty())
                }
                Ok(None) => false,
                Err(_) => true,
            };
            if existing_non_empty && !agent_ctx.has_read_memory() {
                return "[Project Memory]\nRefused to overwrite existing project memory before reading it. Call `memory` with `action: \"read\"` first.".to_string();
            }
            if content.len() > cap_bytes {
                return format!(
                    "[Project Memory]\nRefused write: content size ({} bytes) exceeds limit ({} bytes).",
                    content.len(),
                    cap_bytes
                );
            }
            if let Err(err) = atomic_write_memory(root, &dir_path, &file_path, &content) {
                return err;
            }
            agent_ctx.mark_memory_mutated(true);
            format!(
                "[Project Memory]\nSaved ({} / {} bytes stored).",
                content.len(),
                cap_bytes
            )
        }
        MemoryAction::Clear => {
            let existing_non_empty = match read_existing_memory_bounded(&file_path, cap_bytes) {
                Ok(Some((text, total_len))) => {
                    total_len > cap_bytes as u64 || (total_len > 0 && !text.trim().is_empty())
                }
                Ok(None) => false,
                Err(_) => true,
            };
            if existing_non_empty && !agent_ctx.has_read_memory() {
                return "[Project Memory]\nRefused to clear existing project memory before reading it. Call `memory` with `action: \"read\"` first.".to_string();
            }
            match fs::remove_file(&file_path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return "Failed to clear persistent project memory.".to_string(),
            }
            agent_ctx.mark_memory_mutated(true);
            "[Project Memory]\nCleared.".to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_ctx() -> AgentContext {
        AgentContext::with_history("sys".into(), &[], "u".into(), 4096)
    }

    fn assert_no_path_leak(text: &str) {
        assert!(!text.contains(".ccslips"), "leaked .ccslips in: {}", text);
        assert!(
            !text.contains("AGENT_MEMORY"),
            "leaked AGENT_MEMORY in: {}",
            text
        );
    }

    #[test]
    fn memory_schema_and_prompts_hide_backing_path() {
        assert_no_path_leak(MEMORY_TOOL.description);
        assert_no_path_leak(MEMORY_TOOL.guideline);
        assert_no_path_leak(MEMORY_TOOL.followup_prompt);
        assert_no_path_leak(&MEMORY_TOOL.schema().to_string());
    }

    #[test]
    fn memory_supports_read_append_write_clear_guards_and_caps() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let mut ctx = new_ctx();

        // Initial read when absent.
        let r0 = execute_memory(&json!({ "action": "read" }), Some(&root), 64, &mut ctx);
        assert!(r0.contains("empty"));
        assert_no_path_leak(&r0);

        // Consecutive duplicate read deduplicates.
        let r_dup = execute_memory(&json!({ "action": "read" }), Some(&root), 64, &mut ctx);
        assert!(r_dup.contains("already read above"));

        // Append creates storage and invalidates unchanged-read flag.
        let a1 = execute_memory(
            &json!({ "action": "append", "content": "note 1" }),
            Some(&root),
            64,
            &mut ctx,
        );
        assert!(a1.contains("Appended"));
        assert_no_path_leak(&a1);
        assert!(root.join(".ccslips").join("AGENT_MEMORY.md").is_file());

        let a2 = execute_memory(
            &json!({ "action": "append", "content": "note 2" }),
            Some(&root),
            64,
            &mut ctx,
        );
        assert!(a2.contains("Appended"));

        let r1 = execute_memory(&json!({ "action": "read" }), Some(&root), 64, &mut ctx);
        assert!(r1.contains("note 1\n\nnote 2"));
        assert_no_path_leak(&r1);

        // Fresh context cannot overwrite or clear non-empty memory before reading.
        let mut fresh = new_ctx();
        let w_refused = execute_memory(
            &json!({ "action": "write", "content": "new" }),
            Some(&root),
            64,
            &mut fresh,
        );
        assert!(w_refused.contains("Refused"));
        assert_no_path_leak(&w_refused);

        let c_refused = execute_memory(&json!({ "action": "clear" }), Some(&root), 64, &mut fresh);
        assert!(c_refused.contains("Refused"));
        assert_no_path_leak(&c_refused);

        // Appending alone in a fresh context still does not bypass the read guard.
        let a3 = execute_memory(
            &json!({ "action": "append", "content": "note 3" }),
            Some(&root),
            64,
            &mut fresh,
        );
        assert!(a3.contains("Appended"));
        let w_still_refused = execute_memory(
            &json!({ "action": "write", "content": "new" }),
            Some(&root),
            64,
            &mut fresh,
        );
        assert!(w_still_refused.contains("Refused"));

        // After reading, write and clear succeed and enforce size cap.
        let _ = execute_memory(&json!({ "action": "read" }), Some(&root), 64, &mut fresh);
        let too_big = execute_memory(
            &json!({ "action": "write", "content": "x".repeat(65) }),
            Some(&root),
            64,
            &mut fresh,
        );
        assert!(too_big.contains("exceeds limit"));
        assert_no_path_leak(&too_big);

        let w_ok = execute_memory(
            &json!({ "action": "write", "content": "replaced" }),
            Some(&root),
            64,
            &mut fresh,
        );
        assert!(w_ok.contains("Saved"));
        let r2 = execute_memory(&json!({ "action": "read" }), Some(&root), 64, &mut fresh);
        assert!(r2.contains("replaced"));

        let c_ok = execute_memory(&json!({ "action": "clear" }), Some(&root), 64, &mut fresh);
        assert!(c_ok.contains("Cleared"));
        assert!(!root.join(".ccslips").join("AGENT_MEMORY.md").exists());

        // Oversized external file truncates safely on UTF-8 boundary.
        fs::write(root.join(".ccslips/AGENT_MEMORY.md"), "éééééééééé").unwrap();
        let r_trunc = execute_memory(&json!({ "action": "read" }), Some(&root), 7, &mut fresh);
        assert!(r_trunc.contains("truncated"));
        assert_no_path_leak(&r_trunc);
    }

    #[cfg(unix)]
    #[test]
    fn memory_rejects_symlink_escape() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(root.join(".ccslips")).unwrap();
        let ext = outside.path().join("leak.md");
        fs::write(&ext, "secret").unwrap();
        std::os::unix::fs::symlink(&ext, root.join(".ccslips/AGENT_MEMORY.md")).unwrap();

        let mut ctx = new_ctx();
        let res = execute_memory(&json!({ "action": "read" }), Some(&root), 1024, &mut ctx);
        assert!(res.contains("invalid") || res.contains("inaccessible"));
        assert_no_path_leak(&res);
    }
}
