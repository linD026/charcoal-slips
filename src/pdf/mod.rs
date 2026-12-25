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
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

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
        if self.config.build.auto_save_before_build {
            if self.current_file.is_some() && !self.save_current_file() {
                self.append_log("[BUILD] ⚠ Aborted build: active file could not be saved.");
                return;
            }
            for tab_idx in 0..self.general_panel.tabs.len() {
                let needs_save = matches!(
                    self.general_panel.tabs.get(tab_idx),
                    Some(crate::ui::panels::general::GeneralTabItem::Editor(pane))
                        if pane.file.is_some() && pane.is_dirty()
                );
                if needs_save && !self.save_general_editor_at(tab_idx) {
                    self.append_log(
                        "[BUILD] ⚠ Aborted build: an open General Editor tab could not be saved.",
                    );
                    return;
                }
            }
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
                .output()
            {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
                    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
                    BuildEvent::Finished {
                        success: out.status.success(),
                        status_text: format!("{}", out.status),
                        stdout,
                        stderr,
                    }
                }
                Err(e) => BuildEvent::SpawnError(format!("{}", e)),
            };
            let _ = tx.send(event);
            ctx_clone.request_repaint();
        });
    }
}
