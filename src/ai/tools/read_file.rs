//! Workspace-scoped read-only file reader tool (`read_file`).
//!
//! Restricts reads strictly to the canonicalized workspace root (blocking `..` traversal,
//! symlink escapes, and ignored/dot paths via `fileops::workspace::resolve_workspace_path`),
//! prefers live in-memory editor snapshots for open files, streams disk reads line-by-line
//! to reject binary/non-UTF-8 files early, and enforces configurable line and byte caps.

use super::ToolSpec;
use crate::ai::pmm::context::AgentContext;
use crate::fileops::workspace::resolve_workspace_path;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

pub const READ_FILE_TOOL: ToolSpec = ToolSpec {
    name: "read_file",
    label: "Read File",
    tooltip: "Reads a UTF-8 text file inside the current workspace (bounded by line and byte caps).",
    description: "Read raw UTF-8 text from a file inside the current workspace (preserves comments), with optional 1-indexed `start_line` and `end_line`. Uses live editor contents when the file is open.",
    guideline: "Pass a workspace-relative `path` (or an absolute path inside the workspace). Use `start_line` / `end_line` to paginate large files; hidden/ignored paths (`.git`, `.ccslips`, `target`, dotfiles) and paths outside the workspace are blocked.",
    followup_prompt: "Use the file contents above to answer or continue. If the output was truncated, call `read_file` again with the suggested `start_line` only if more lines are needed.",
    has_executor: true,
    stateless_by_default: false,
    requires_selection: false,
    scope: super::ToolScope::Both,
    schema_fn: read_file_tool_schema,
};

/// JSON tool schema describing `read_file`.
pub fn read_file_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "read_file",
            "description": READ_FILE_TOOL.description,
            "parameters": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Workspace-relative file path (e.g., \"chapters/intro.tex\") or an absolute path inside the workspace."
                    },
                    "start_line": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Optional 1-indexed first line to read (default: 1)."
                    },
                    "end_line": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Optional 1-indexed last line to read (inclusive)."
                    }
                },
                "required": ["path"]
            }
        }
    })
}

/// Parses `(path, start_line, end_line)` from `read_file` JSON arguments.
pub fn parse_read_file_args(args: &Value) -> Result<(String, usize, Option<usize>), String> {
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing or empty `path` string for `read_file`.".to_string())?
        .to_string();

    let start_line = match args.get("start_line") {
        None | Some(Value::Null) => 1usize,
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| "`start_line` must be a positive integer (>= 1).".to_string())?;
            if n < 1 {
                return Err("`start_line` must be >= 1.".to_string());
            }
            usize::try_from(n).unwrap_or(usize::MAX)
        }
    };

    let end_line = match args.get("end_line") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| "`end_line` must be a positive integer (>= 1).".to_string())?;
            if n < 1 {
                return Err("`end_line` must be >= 1.".to_string());
            }
            let end = usize::try_from(n).unwrap_or(usize::MAX);
            if end < start_line {
                return Err(format!(
                    "`end_line` ({}) must be >= `start_line` ({}).",
                    end, start_line
                ));
            }
            Some(end)
        }
    };

    Ok((path, start_line, end_line))
}

/// Executes `read_file` against `canon_root` and optional live `open_buffers` snapshot.
pub(crate) fn execute_read_file(
    args: &Value,
    canon_root: Option<&Path>,
    open_buffers: &HashMap<PathBuf, String>,
    max_lines: usize,
    max_bytes: usize,
    agent_ctx: &mut AgentContext,
) -> String {
    let Some(root) = canon_root else {
        return "No valid workspace directory is configured.".to_string();
    };
    let (raw_path, start_line, req_end_line) = match parse_read_file_args(args) {
        Ok(parsed) => parsed,
        Err(err) => return err,
    };
    let (canon_path, rel_path) = match resolve_workspace_path(root, &raw_path) {
        Ok(pair) => pair,
        Err(err) => return err,
    };
    let display_rel = if rel_path.as_os_str().is_empty() {
        ".".to_string()
    } else {
        rel_path.to_string_lossy().into_owned()
    };

    let cap_lines = max_lines.max(1);
    let cap_bytes = max_bytes.max(1);
    let capped_end = start_line.saturating_add(cap_lines.saturating_sub(1));
    let effective_end = req_end_line.map_or(capped_end, |e| e.min(capped_end));

    // Check live open-buffer snapshot before touching disk metadata.
    let result = if let Some(snapshot) = open_buffers.get(&canon_path) {
        let dedup_key = (canon_path.clone(), start_line, effective_end);
        if agent_ctx.already_read_file(&dedup_key) {
            return format!(
                "[File: {} | requested Lines {}-{}]\n(already read; pass a later start_line if truncated)",
                display_rel, start_line, effective_end
            );
        }
        read_from_snapshot(
            snapshot,
            &display_rel,
            start_line,
            effective_end,
            req_end_line,
            cap_lines,
            cap_bytes,
        )
    } else {
        let dedup_key = (canon_path.clone(), start_line, effective_end);
        if agent_ctx.already_read_file(&dedup_key) {
            return format!(
                "[File: {} | requested Lines {}-{}]\n(already read; pass a later start_line if truncated)",
                display_rel, start_line, effective_end
            );
        }
        read_from_disk(
            &canon_path,
            &display_rel,
            start_line,
            effective_end,
            req_end_line,
            cap_lines,
            cap_bytes,
        )
    };

    match result {
        Ok((formatted, Some(actual_end))) => {
            agent_ctx.mark_read_file((canon_path.clone(), start_line, actual_end));
            // Also record the requested effective_end when identical to avoid duplicate hits.
            if actual_end != effective_end {
                agent_ctx.mark_read_file((canon_path, start_line, effective_end));
            }
            formatted
        }
        Ok((formatted, None)) => formatted,
        Err(err) => err,
    }
}

struct ReadSlice {
    lines: Vec<String>,
    first_line: usize,
    last_line: usize,
    total_lines_if_eof: Option<usize>,
    has_more: bool,
    truncated_by_bytes: bool,
    truncated_mid_line: bool,
    is_live: bool,
}

pub(super) fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    let mut end = max_bytes.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn strip_line_ending(line: &str) -> &str {
    let no_lf = line.strip_suffix('\n').unwrap_or(line);
    no_lf.strip_suffix('\r').unwrap_or(no_lf)
}

fn push_numbered_line(
    out: &mut Vec<String>,
    used_bytes: &mut usize,
    line_no: usize,
    line_text: &str,
    cap_bytes: usize,
) -> (bool, bool) {
    let formatted = format!("{}: {}", line_no, line_text);
    let cost = formatted.len() + usize::from(!out.is_empty());
    if *used_bytes + cost <= cap_bytes {
        *used_bytes += cost;
        out.push(formatted);
        return (true, false);
    }
    if out.is_empty() {
        let prefix = format!("{}: ", line_no);
        let suffix = " ... [line truncated]";
        if cap_bytes > prefix.len() + suffix.len() {
            let budget = cap_bytes - prefix.len() - suffix.len();
            let clipped = truncate_utf8_bytes(line_text, budget);
            out.push(format!("{}{}{}", prefix, clipped, suffix));
        } else {
            let budget = cap_bytes.saturating_sub(prefix.len());
            let clipped = truncate_utf8_bytes(line_text, budget);
            out.push(format!("{}{} [truncated]", prefix, clipped));
        }
        *used_bytes = cap_bytes;
        return (true, true);
    }
    (false, true)
}

fn format_read_slice(
    display_rel: &str,
    start_line: usize,
    req_end_line: Option<usize>,
    cap_lines: usize,
    cap_bytes: usize,
    slice: ReadSlice,
) -> String {
    let live_tag = if slice.is_live { " (live buffer)" } else { "" };
    if slice.lines.is_empty() {
        if let Some(total) = slice.total_lines_if_eof {
            if total == 0 {
                return format!(
                    "[File: {} | 0 lines{}]\n(empty file)",
                    display_rel, live_tag
                );
            }
            return format!(
                "[File: {} | start_line {} exceeds total {} line(s){}]",
                display_rel, start_line, total, live_tag
            );
        }
        return format!(
            "[File: {} | 0 lines{}]\n(empty file)",
            display_rel, live_tag
        );
    }

    let of_total = slice
        .total_lines_if_eof
        .map(|t| format!(" of {}", t))
        .unwrap_or_default();
    let hit_line_cap = req_end_line.is_none_or(|e| e > slice.last_line)
        && slice.lines.len() >= cap_lines
        && slice.has_more;
    let note = if slice.truncated_mid_line {
        format!(" | single line truncated at {} bytes", cap_bytes)
    } else if slice.truncated_by_bytes && slice.has_more {
        format!(
            " | truncated at {} bytes — pass start_line={} to continue",
            cap_bytes,
            slice.last_line + 1
        )
    } else if slice.truncated_by_bytes {
        format!(" | truncated at {} bytes (end of file)", cap_bytes)
    } else if hit_line_cap {
        format!(
            " | truncated at {} lines — pass start_line={} to continue",
            cap_lines,
            slice.last_line + 1
        )
    } else if slice.has_more {
        format!(" | pass start_line={} to continue", slice.last_line + 1)
    } else {
        String::new()
    };

    format!(
        "[File: {} | Lines {}-{}{}{}{}]\n{}",
        display_rel,
        slice.first_line,
        slice.last_line,
        of_total,
        live_tag,
        note,
        slice.lines.join("\n")
    )
}

fn read_from_snapshot(
    snapshot: &str,
    display_rel: &str,
    start_line: usize,
    effective_end: usize,
    req_end_line: Option<usize>,
    cap_lines: usize,
    cap_bytes: usize,
) -> Result<(String, Option<usize>), String> {
    if snapshot.as_bytes().contains(&0) {
        return Err(format!(
            "File '{}' appears to be binary or non-UTF-8 and cannot be read as text.",
            display_rel
        ));
    }
    let mut out = Vec::new();
    let mut used_bytes = 0usize;
    let mut first_line = 0usize;
    let mut last_line = 0usize;
    let mut total = 0usize;
    let mut truncated_by_bytes = false;

    if !snapshot.is_empty() {
        let trimmed_snap = snapshot.strip_suffix('\n').unwrap_or(snapshot);
        for (idx, raw) in trimmed_snap.split('\n').enumerate() {
            let line_no = idx + 1;
            total = line_no;
            if line_no < start_line {
                continue;
            }
            if line_no > effective_end || truncated_by_bytes {
                continue;
            }
            let text = raw.strip_suffix('\r').unwrap_or(raw);
            let (pushed, byte_hit) =
                push_numbered_line(&mut out, &mut used_bytes, line_no, text, cap_bytes);
            if pushed {
                if first_line == 0 {
                    first_line = line_no;
                }
                last_line = line_no;
            }
            if byte_hit {
                truncated_by_bytes = true;
            }
        }
    }

    let has_more = last_line > 0 && last_line < total;
    let actual_end = (!out.is_empty()).then_some(last_line);
    Ok((
        format_read_slice(
            display_rel,
            start_line,
            req_end_line,
            cap_lines,
            cap_bytes,
            ReadSlice {
                lines: out,
                first_line,
                last_line,
                total_lines_if_eof: Some(total),
                has_more,
                truncated_by_bytes,
                truncated_mid_line: false,
                is_live: true,
            },
        ),
        actual_end,
    ))
}

/// Reads up to `max_bytes` bytes (stopping at `b'\n'`) so unbounded lines never exhaust RAM.
fn read_line_bounded<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<(usize, bool)> {
    buf.clear();
    let limit = (max_bytes as u64).saturating_add(1);
    let n = reader.take(limit).read_until(b'\n', buf)?;
    let hit_cap = n as u64 == limit && !buf.ends_with(b"\n");
    Ok((n, hit_cap))
}

fn validate_line_utf8(bytes: &[u8], hit_cap: bool, display_rel: &str) -> Result<String, String> {
    if bytes.contains(&0) {
        return Err(format!(
            "File '{}' appears to be binary or non-UTF-8 and cannot be read as text.",
            display_rel
        ));
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => Ok(s.to_string()),
        Err(err) if hit_cap && bytes.len().saturating_sub(err.valid_up_to()) < 4 => {
            // Avoid failing when a bounded read splits a valid multi-byte UTF-8 sequence.
            Ok(std::str::from_utf8(&bytes[..err.valid_up_to()])
                .unwrap_or_default()
                .to_string())
        }
        Err(_) => Err(format!(
            "File '{}' appears to be binary or non-UTF-8 and cannot be read as text.",
            display_rel
        )),
    }
}

fn read_from_disk(
    canon_path: &Path,
    display_rel: &str,
    start_line: usize,
    effective_end: usize,
    req_end_line: Option<usize>,
    cap_lines: usize,
    cap_bytes: usize,
) -> Result<(String, Option<usize>), String> {
    let file = File::open(canon_path)
        .map_err(|err| format!("Failed to open '{}': {}", display_rel, err))?;
    let meta = file
        .metadata()
        .map_err(|err| format!("Failed to inspect '{}': {}", display_rel, err))?;
    if meta.is_dir() {
        return Err(format!(
            "Path '{}' is a directory; specify a file path (or use `list_dir`).",
            display_rel
        ));
    }
    if !meta.is_file() {
        return Err(format!("Path '{}' is not a regular file.", display_rel));
    }

    let mut reader = BufReader::new(file);
    let mut raw_buf = Vec::with_capacity(256);
    let mut out = Vec::new();
    let mut used_bytes = 0usize;
    let mut line_no = 0usize;
    let mut first_line = 0usize;
    let mut last_line = 0usize;
    let mut reached_eof = false;
    let mut has_more = false;
    let mut truncated_by_bytes = false;
    let skip_chunk_limit = cap_bytes.max(65_536);

    loop {
        if line_no + 1 < start_line {
            let (bytes, hit_cap) =
                read_line_bounded(&mut reader, &mut raw_buf, skip_chunk_limit)
                    .map_err(|err| format!("Failed to read '{}': {}", display_rel, err))?;
            if bytes == 0 {
                reached_eof = true;
                break;
            }
            if raw_buf.contains(&0) {
                return Err(format!(
                    "File '{}' appears to be binary or non-UTF-8 and cannot be read as text.",
                    display_rel
                ));
            }
            if !hit_cap {
                line_no += 1;
            }
            continue;
        }

        if line_no >= effective_end {
            has_more = reader.fill_buf().is_ok_and(|b| !b.is_empty());
            if !has_more {
                reached_eof = true;
            }
            break;
        }

        let (bytes, hit_cap) = read_line_bounded(&mut reader, &mut raw_buf, cap_bytes)
            .map_err(|err| format!("Failed to read '{}': {}", display_rel, err))?;
        if bytes == 0 {
            reached_eof = true;
            break;
        }
        let line_str = validate_line_utf8(&raw_buf, hit_cap, display_rel)?;
        line_no += 1;

        let trimmed = strip_line_ending(&line_str);
        let (pushed, byte_hit) =
            push_numbered_line(&mut out, &mut used_bytes, line_no, trimmed, cap_bytes);
        if pushed {
            if first_line == 0 {
                first_line = line_no;
            }
            last_line = line_no;
        }
        if byte_hit || hit_cap {
            truncated_by_bytes = true;
            if !pushed {
                has_more = true;
            } else if !hit_cap {
                has_more = reader.fill_buf().is_ok_and(|b| !b.is_empty());
                if !has_more {
                    reached_eof = true;
                }
            }
            break;
        }
    }

    let truncated_mid_line = truncated_by_bytes && !has_more && !reached_eof;
    let actual_end = (!out.is_empty()).then_some(last_line);
    Ok((
        format_read_slice(
            display_rel,
            start_line,
            req_end_line,
            cap_lines,
            cap_bytes,
            ReadSlice {
                lines: out,
                first_line,
                last_line,
                total_lines_if_eof: reached_eof.then_some(line_no),
                has_more,
                truncated_by_bytes,
                truncated_mid_line,
                is_live: false,
            },
        ),
        actual_end,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn new_ctx() -> AgentContext {
        AgentContext::with_history("sys".into(), &[], "u".into(), 4096)
    }

    #[test]
    fn read_file_enforces_workspace_boundary_and_ignore_rules() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let out_file = outside.path().join("secret.txt");
        fs::write(&out_file, "top secret").unwrap();
        fs::create_dir_all(root.join(".ccslips")).unwrap();
        fs::write(root.join(".ccslips/ccslips.db"), "db").unwrap();
        fs::write(root.join(".env"), "KEY=1").unwrap();
        fs::write(root.join("ok.tex"), "hello % comment\n").unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(&out_file, root.join("escape.tex")).unwrap();

        let mut ctx = new_ctx();
        let bufs = HashMap::new();

        let esc = execute_read_file(
            &json!({ "path": "../secret.txt" }),
            Some(&root),
            &bufs,
            100,
            4096,
            &mut ctx,
        );
        assert!(esc.contains("outside the workspace") || esc.contains("not found"));

        let abs_out = execute_read_file(
            &json!({ "path": out_file.to_string_lossy() }),
            Some(&root),
            &bufs,
            100,
            4096,
            &mut ctx,
        );
        assert!(abs_out.contains("outside the workspace"));

        #[cfg(unix)]
        {
            let sym = execute_read_file(
                &json!({ "path": "escape.tex" }),
                Some(&root),
                &bufs,
                100,
                4096,
                &mut ctx,
            );
            assert!(sym.contains("outside the workspace"));
        }

        let hidden = execute_read_file(
            &json!({ "path": ".ccslips/ccslips.db" }),
            Some(&root),
            &bufs,
            100,
            4096,
            &mut ctx,
        );
        assert!(hidden.contains("ignored"));

        let dot = execute_read_file(
            &json!({ "path": ".env" }),
            Some(&root),
            &bufs,
            100,
            4096,
            &mut ctx,
        );
        assert!(dot.contains("ignored"));

        let ok = execute_read_file(
            &json!({ "path": "ok.tex" }),
            Some(&root),
            &bufs,
            100,
            4096,
            &mut ctx,
        );
        assert!(ok.contains("1: hello % comment"));
        assert!(!ok.contains("truncated"));

        let dup = execute_read_file(
            &json!({ "path": "ok.tex" }),
            Some(&root),
            &bufs,
            100,
            4096,
            &mut ctx,
        );
        assert!(dup.contains("already read"));

        let dir_err = execute_read_file(
            &json!({ "path": "." }),
            Some(&root),
            &bufs,
            100,
            4096,
            &mut ctx,
        );
        assert!(dir_err.contains("directory"));
    }

    #[test]
    fn read_file_prefers_live_buffer_paginates_and_rejects_binary() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let path = root.join("paper.tex");
        fs::write(&path, "disk1\ndisk2\ndisk3\ndisk4\n").unwrap();
        fs::write(root.join("bin.dat"), b"abc\0def").unwrap();
        fs::write(root.join("bad.txt"), [0xff, 0xfe, 0xfd]).unwrap();
        fs::write(root.join("wide.txt"), "éééééééééééééééééééé\n").unwrap();

        let mut bufs = HashMap::new();
        bufs.insert(path.clone(), "live1\nlive2\nlive3\nlive4\n".to_string());
        let mut ctx = new_ctx();

        let p1 = execute_read_file(
            &json!({ "path": "paper.tex" }),
            Some(&root),
            &bufs,
            2,
            4096,
            &mut ctx,
        );
        assert!(p1.contains("(live buffer)"));
        assert!(p1.contains("1: live1\n2: live2"));
        assert!(p1.contains("start_line=3"));

        let p2 = execute_read_file(
            &json!({ "path": "paper.tex", "start_line": 3, "end_line": 4 }),
            Some(&root),
            &bufs,
            2,
            4096,
            &mut ctx,
        );
        assert!(p2.contains("3: live3\n4: live4"));
        assert!(!p2.contains("start_line="));

        let bin = execute_read_file(
            &json!({ "path": "bin.dat" }),
            Some(&root),
            &bufs,
            10,
            4096,
            &mut ctx,
        );
        assert!(bin.contains("binary"));

        let bad_utf8 = execute_read_file(
            &json!({ "path": "bad.txt" }),
            Some(&root),
            &bufs,
            10,
            4096,
            &mut ctx,
        );
        assert!(bad_utf8.contains("binary or non-UTF-8"));

        let wide = execute_read_file(
            &json!({ "path": "wide.txt" }),
            Some(&root),
            &bufs,
            10,
            12,
            &mut ctx,
        );
        assert!(wide.contains("[truncated]"));
        assert!(wide.contains("single line truncated at 12 bytes"));
        assert!(!wide.contains("start_line="));
    }
}
