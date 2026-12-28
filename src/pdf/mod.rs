//! Overleaf-style PDF viewer subsystem.
//!
//! Decouples PDFium rasterization and text/link extraction onto a dedicated
//! background worker thread (`worker`) while keeping UI state (`state`),
//! coordinate projection (`transform`), and SyncTeX lookup (`synctex`) crisp
//! and non-blocking on the `egui` thread.

pub mod state;
pub mod synctex;
pub mod transform;
pub mod worker;

pub use state::{BuildStatus, PdfViewerState};

use crate::{BuildEvent, CCslipsApp};
use eframe::egui;
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

/// Maximum tail bytes retained per build stream (`stdout` / `stderr`) to bound RAM usage.
const MAX_BUILD_STREAM_BYTES: usize = 1024 * 1024;

/// Reads `reader` completely while retaining only the trailing `max_bytes` bytes.
///
/// Draining the full stream prevents the child process from blocking on full pipes; when
/// earlier bytes are omitted, a short header marks the dropped byte count.
fn read_stream_tail_capped(mut reader: impl Read, max_bytes: usize) -> String {
    let mut ring: VecDeque<u8> = VecDeque::new();
    let mut chunk = [0u8; 8192];
    let mut dropped = 0usize;
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                ring.extend(&chunk[..n]);
                if ring.len() > max_bytes {
                    let excess = ring.len() - max_bytes;
                    ring.drain(..excess);
                    dropped = dropped.saturating_add(excess);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let slice = ring.make_contiguous();
    let tail = String::from_utf8_lossy(slice);
    if dropped > 0 {
        format!("[... omitted {} earlier bytes ...]\n{}", dropped, tail)
    } else {
        tail.into_owned()
    }
}

impl CCslipsApp {
    /// Resolves `build.pdf_path` relative to `build.working_directory` when non-empty.
    pub fn resolve_built_pdf_path(&self) -> Option<PathBuf> {
        let raw = self
            .config
            .build
            .pdf_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let p = Path::new(raw);
        if p.is_absolute() {
            Some(p.to_path_buf())
        } else {
            Some(Path::new(&self.config.build.working_directory).join(p))
        }
    }

    /// Syncs config from disk if modified, then loads or reloads the configured built PDF.
    pub fn reload_built_pdf(&mut self, ctx: &egui::Context) {
        self.sync_config_from_disk_if_modified(None);
        self.pending_pdf_reload = false;
        if let Some(pdf_path) = self.resolve_built_pdf_path() {
            self.pdf_state
                .load_or_reload(ctx, pdf_path, self.config.build.pdfium_lib_path.clone());
        } else {
            self.pdf_state.mark_unset_pdf();
        }
    }

    /// Reloads the built PDF immediately when `ctx` is available, or defers to the next frame.
    pub fn schedule_pdf_reload(&mut self, ctx: Option<&egui::Context>) {
        if let Some(ctx) = ctx {
            self.reload_built_pdf(ctx);
        } else {
            self.pending_pdf_reload = true;
        }
    }

    /// Spawns `build.command` asynchronously on a background thread and updates `pdf_state.build_status`.
    pub fn execute_build(&mut self, ctx: &egui::Context) {
        if self.pdf_state.build_status == BuildStatus::Compiling {
            self.append_log("[BUILD] ⏳ Build already in progress.");
            return;
        }
        if self.config.build.auto_save_before_build && !self.save_all_open_editors() {
            self.append_log("[BUILD] ⚠ Aborted build: an open editor could not be saved.");
            return;
        }
        let cmd = self.config.build.command.clone();
        let parts: Vec<String> = cmd.split_whitespace().map(ToOwned::to_owned).collect();
        if parts.is_empty() {
            return;
        }

        let working_dir = self.config.build.working_directory.clone();
        let tx = self.tx_build.clone();
        let ctx_clone = ctx.clone();

        self.append_log(&format!("[BUILD] 🔄 Executing: {}", cmd));
        self.pdf_state.build_status = BuildStatus::Compiling;
        self.pdf_state.waiting_for_build = true;
        ctx.request_repaint();

        thread::spawn(move || {
            let event = match Command::new(&parts[0])
                .args(&parts[1..])
                .current_dir(&working_dir)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
            {
                Ok(mut child) => {
                    // Drain both pipes concurrently before `wait()` to avoid pipe deadlocks.
                    let stdout_handle = child.stdout.take().map(|r| {
                        thread::spawn(move || read_stream_tail_capped(r, MAX_BUILD_STREAM_BYTES))
                    });
                    let stderr_handle = child.stderr.take().map(|r| {
                        thread::spawn(move || read_stream_tail_capped(r, MAX_BUILD_STREAM_BYTES))
                    });
                    let wait_res = child.wait();
                    let stdout = stdout_handle
                        .and_then(|h| h.join().ok())
                        .unwrap_or_default();
                    let stderr = stderr_handle
                        .and_then(|h| h.join().ok())
                        .unwrap_or_default();
                    match wait_res {
                        Ok(status) => BuildEvent::Finished {
                            success: status.success(),
                            status_text: format!("{}", status),
                            stdout,
                            stderr,
                        },
                        Err(e) => BuildEvent::SpawnError(format!("{}", e)),
                    }
                }
                Err(e) => BuildEvent::SpawnError(format!("{}", e)),
            };
            let _ = tx.send(event);
            ctx_clone.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn build_stream_tail_cap_preserves_tail_and_marks_omission() {
        let small = read_stream_tail_capped(Cursor::new(b"ok\n".to_vec()), 16);
        assert_eq!(small, "ok\n");

        let large = read_stream_tail_capped(Cursor::new(b"0123456789abcdef".to_vec()), 6);
        assert!(large.starts_with("[... omitted 10 earlier bytes ...]\n"));
        assert!(large.ends_with("abcdef"));
    }
}
