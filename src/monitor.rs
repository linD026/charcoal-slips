//! Unified memory resource monitor and cleanup registry.
//!
//! Exposes the [`MonitoredResource`] trait and adapter wrappers so every
//! caching/buffering subsystem in `ccslips` reports consistent metrics and
//! supports one-click cleanup from `RightTab::Monitor` (`src/ui/panels/right.rs`).
//!
//! Tracked subsystems and owning files:
//! - Editor Buffer & Line Galleys (`src/editor/mod.rs`: `VirtualCodeEditor`)
//! - Terminal Output Log (`src/main.rs`, `src/ui/panels/right.rs`)
//! - BibTeX, Label & Intelligence Index (`src/autocomplete/mod.rs`: `WorkspaceIntelState`)
//! - Vim Tag Stack (`src/shortcuts/vim_tags.rs`: `TagStack`)
//! - External File Sync Snapshot & Conflict Blocks (`src/fileops/sync.rs`: `OpenFileSyncState`)
//! - Editor Search Matches (`src/search/mod.rs`: `SearchState`, `src/ui/windows/search.rs`)
//! - PDF Sync Text Search (`src/search/pdf_sync.rs`)
//! - AI Chat Entries & PMM Memory (`src/ai/chat.rs`: `ChatState` in `CCslipsApp`)
//! - PDF GPU Textures, Page Text/Link Metadata & Search (`src/pdf/state.rs`, `src/ui/panels/pdf.rs`)
//! - SyncTeX Sidecar Cache (`src/pdf/state.rs`, `src/pdf/synctex.rs`)
//! - Embedded PDFium Shared Library (`src/pdf/worker.rs`, `build.rs`)

use crate::ai::chat::ChatState;
use crate::pdf::worker::embedded_pdfium_size_bytes;
pub use crate::utils::format_bytes;
use eframe::egui;
use std::sync::Arc;

/// Logical subsystem grouping shown as cards in the Monitor tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceCategory {
    Buffers,
    Autocomplete,
    Pdf,
    Subsystems,
    Runtime,
}

impl ResourceCategory {
    /// Display heading with icon for each resource group.
    pub fn label(self) -> &'static str {
        match self {
            Self::Buffers => "Text & Log Buffers",
            Self::Autocomplete => "Autocomplete Caches",
            Self::Pdf => "PDF & SyncTeX Caches",
            Self::Subsystems => "Search & AI Subsystems",
            Self::Runtime => "Runtime & Binary Assets",
        }
    }

    const ALL: [Self; 5] = [
        Self::Buffers,
        Self::Autocomplete,
        Self::Pdf,
        Self::Subsystems,
        Self::Runtime,
    ];
}

/// Snapshot of a resource's item count, byte footprint, and optional status detail.
#[derive(Clone, Debug)]
pub struct ResourceMetrics {
    pub item_count: usize,
    pub item_label: &'static str,
    pub bytes: usize,
    pub detail: Option<String>,
}

/// Unified interface implemented or adapted by every monitored memory resource.
pub trait MonitoredResource {
    /// Human-readable resource title shown in the Monitor card.
    fn resource_name(&self) -> &str;
    /// Category used to group related resources together.
    fn resource_category(&self) -> ResourceCategory;
    /// Whether this resource can be safely cleared from the Monitor UI.
    fn is_clearable(&self) -> bool {
        true
    }
    /// Current item counts and estimated (or exact) byte footprint.
    fn metrics(&self) -> ResourceMetrics;
    /// Releases cached memory for this resource (no-op when `!is_clearable()`).
    fn clear_resource(&mut self);
}

// ==========================================
// SUBSYSTEM RESOURCE ADAPTERS
// ==========================================

/// Monitors `CCslipsApp::terminal_log` (`src/main.rs`, `src/ui/panels/right.rs`).
/// Cleanup clears accumulated build/AI/system log history.
pub struct TerminalLogResource<'a>(pub &'a mut String);

impl MonitoredResource for TerminalLogResource<'_> {
    fn resource_name(&self) -> &str {
        "Terminal Log"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Buffers
    }

    fn metrics(&self) -> ResourceMetrics {
        let lines = self.0.lines().count();
        ResourceMetrics {
            item_count: lines,
            item_label: "lines",
            bytes: self.0.capacity().max(self.0.len()),
            detail: Some(format!("{} B text", self.0.len())),
        }
    }

    fn clear_resource(&mut self) {
        self.0.clear();
        self.0.shrink_to(0);
    }
}

/// Monitors `CCslipsApp::chat` (`src/ai/chat.rs`, `src/ui/panels/tabs/ai_chat/`).
/// Cleanup discards stored AI chat cards and PMM conversation history.
pub struct AiChatResource<'a>(pub &'a mut ChatState);

impl MonitoredResource for AiChatResource<'_> {
    fn resource_name(&self) -> &str {
        "AI Chat & PMM Memory"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Subsystems
    }

    fn metrics(&self) -> ResourceMetrics {
        let mem_msgs = self.0.memory.len();
        ResourceMetrics {
            item_count: self.0.entries.len(),
            item_label: "entries",
            bytes: self.0.approx_bytes(),
            detail: Some(format!(
                "{} PMM msg(s) · {} models",
                mem_msgs,
                self.0.available_models.len()
            )),
        }
    }

    fn clear_resource(&mut self) {
        self.0.clear_all();
    }
}

/// Monitors persisted AI sessions (`.ccslips/ccslips.db`) and COW-shared sub-agent notes
/// under `.ccslips/sessions/<session-id>/`.
pub struct SessionsResource {
    pub session_count: usize,
    /// Pre-formatted 1 Hz disk summary so `RightTab::Monitor` avoids per-frame string formatting.
    pub detail: Arc<str>,
}

impl SessionsResource {
    /// Formats the disk/COW summary once per sample interval (1 Hz).
    pub fn format_detail(
        db_bytes: u64,
        cow_stats: &crate::ai::subagent_notes::CowDiskStats,
    ) -> Arc<str> {
        let db_bytes = usize::try_from(db_bytes).unwrap_or(usize::MAX);
        let unique_bytes = usize::try_from(cow_stats.unique_bytes).unwrap_or(usize::MAX);
        let logical_bytes = usize::try_from(cow_stats.logical_bytes).unwrap_or(usize::MAX);
        let saved_bytes = usize::try_from(cow_stats.saved_bytes).unwrap_or(usize::MAX);
        let s = if cow_stats.cow_supported {
            format!(
                "Disk: DB {} · {} link(s) across {} session(s) · {} unique ({} shared, {}) · logical {} · saved {}",
                format_bytes(db_bytes),
                cow_stats.total_links,
                cow_stats.sessions_with_notes,
                cow_stats.unique_files,
                cow_stats.shared_files,
                format_bytes(unique_bytes),
                format_bytes(logical_bytes),
                format_bytes(saved_bytes),
            )
        } else {
            format!(
                "Disk: DB {} · {} note(s) · logical {} (COW dedup unavailable)",
                format_bytes(db_bytes),
                cow_stats.total_links,
                format_bytes(logical_bytes),
            )
        };
        Arc::from(s)
    }
}

impl MonitoredResource for SessionsResource {
    fn resource_name(&self) -> &str {
        "AI Sessions & COW Notes"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Subsystems
    }

    fn is_clearable(&self) -> bool {
        false
    }

    fn metrics(&self) -> ResourceMetrics {
        // Disk bytes stay in `detail` so Monitor's `total_tracked` reflects RAM only.
        ResourceMetrics {
            item_count: self.session_count,
            item_label: "sessions",
            bytes: 0,
            detail: Some(self.detail.to_string()),
        }
    }

    fn clear_resource(&mut self) {}
}

/// Monitors the compile-time embedded PDFium binary (`src/pdf/worker.rs`, `build.rs`).
/// Read-only static `.rodata` asset baked into the standalone executable.
pub struct EmbeddedPdfiumResource;

impl MonitoredResource for EmbeddedPdfiumResource {
    fn resource_name(&self) -> &str {
        "Embedded PDFium Binary"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Runtime
    }

    fn is_clearable(&self) -> bool {
        false
    }

    fn metrics(&self) -> ResourceMetrics {
        ResourceMetrics {
            item_count: 1,
            item_label: "shared lib",
            bytes: embedded_pdfium_size_bytes(),
            detail: Some("chromium/7881 (rodata)".to_string()),
        }
    }

    fn clear_resource(&mut self) {}
}

// ==========================================
// SYSTEM METRICS & UNIFIED MONITOR RENDERER
// ==========================================

/// Returns resident set size (RSS) in bytes from `/proc/self/status` on Linux, throttled to 1 Hz
/// so per-frame `RightTab::Monitor` rendering never reads procfs 60 times a second.
pub fn process_rss_bytes() -> Option<usize> {
    #[cfg(target_os = "linux")]
    {
        use std::sync::{Mutex, OnceLock};
        use std::time::{Duration, Instant};

        type RssCache = Mutex<Option<(Instant, Option<usize>)>>;
        static CACHE: OnceLock<RssCache> = OnceLock::new();
        let now = Instant::now();
        let cache = CACHE.get_or_init(|| Mutex::new(None));
        if let Ok(guard) = cache.lock()
            && let Some((ts, rss)) = *guard
            && now.duration_since(ts) < Duration::from_secs(1)
        {
            return rss;
        }
        // `VmRSS` reports KiB independent of kernel page size (4/16/64 KiB).
        let rss = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status.lines().find_map(|line| {
                    let rest = line.strip_prefix("VmRSS:")?;
                    let kb: usize = rest.split_whitespace().next()?.parse().ok()?;
                    Some(kb * 1024)
                })
            });
        if let Ok(mut guard) = cache.lock() {
            *guard = Some((now, rss));
        }
        rss
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Returns `(texture_count, total_gpu_bytes)` across all `egui`-managed textures.
pub fn egui_texture_stats(ctx: &egui::Context) -> (usize, usize) {
    let mgr = ctx.tex_manager();
    let guard = mgr.read();
    let mut count = 0usize;
    let mut bytes = 0usize;
    for (_, meta) in guard.allocated() {
        count += 1;
        bytes += meta.size[0] * meta.size[1] * meta.bytes_per_pixel;
    }
    (count, bytes)
}

/// Renders the summary header and all categorized resource cards with per-resource cleanup buttons.
pub fn render_monitor_view(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    resources: &mut [&mut dyn MonitoredResource],
) {
    let snapshots: Vec<ResourceMetrics> = resources.iter().map(|r| r.metrics()).collect();
    let total_tracked: usize = snapshots.iter().map(|m| m.bytes).sum();
    let total_clearable: usize = resources
        .iter()
        .zip(&snapshots)
        .filter(|(r, _)| r.is_clearable())
        .map(|(_, m)| m.bytes)
        .sum();
    let any_clearable_active = resources
        .iter()
        .zip(&snapshots)
        .any(|(r, m)| r.is_clearable() && (m.bytes > 0 || m.item_count > 0));
    let (egui_tex_count, egui_tex_bytes) = egui_texture_stats(ctx);

    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(4.0);

            // --- Summary Card ---
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Summary").strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(any_clearable_active, egui::Button::new("🗑 All").small())
                            .on_hover_text("Clear all caches and logs")
                            .clicked()
                        {
                            for res in resources.iter_mut() {
                                if res.is_clearable() {
                                    res.clear_resource();
                                }
                            }
                        }
                    });
                });
                ui.separator();

                egui::Grid::new("monitor_summary_grid")
                    .num_columns(2)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label("Tracked Footprint:");
                        ui.label(format_bytes(total_tracked));
                        ui.end_row();

                        ui.label("Clearable Caches:");
                        ui.label(format_bytes(total_clearable));
                        ui.end_row();

                        ui.label("egui GPU Textures:");
                        ui.label(format!(
                            "{} ({})",
                            egui_tex_count,
                            format_bytes(egui_tex_bytes)
                        ));
                        ui.end_row();

                        if let Some(rss) = process_rss_bytes() {
                            ui.label("OS Process RSS:");
                            ui.label(format_bytes(rss));
                            ui.end_row();
                        }
                    });
            });

            // --- Categorized Resource Cards ---
            for cat in ResourceCategory::ALL {
                let indices: Vec<usize> = resources
                    .iter()
                    .enumerate()
                    .filter_map(|(i, r)| (r.resource_category() == cat).then_some(i))
                    .collect();
                if indices.is_empty() {
                    continue;
                }

                ui.add_space(8.0);
                ui.group(|ui| {
                    ui.label(egui::RichText::new(cat.label()).strong());
                    ui.separator();

                    egui::Grid::new(("monitor_cat_grid", cat as u8))
                        .num_columns(4)
                        .spacing([6.0, 4.0])
                        .striped(true)
                        .show(ui, |ui| {
                            for idx in indices {
                                let res = &mut resources[idx];
                                let m = &snapshots[idx];
                                let clearable = res.is_clearable();

                                ui.label(res.resource_name());

                                let count_text = match &m.detail {
                                    Some(d) => format!("{} {} ({})", m.item_count, m.item_label, d),
                                    None => format!("{} {}", m.item_count, m.item_label),
                                };
                                ui.label(egui::RichText::new(count_text).small());

                                let size_text = if m.bytes > 0 {
                                    format_bytes(m.bytes)
                                } else {
                                    "—".to_string()
                                };
                                ui.label(size_text);

                                if clearable {
                                    let can_clean = m.bytes > 0 || m.item_count > 0;
                                    if ui
                                        .add_enabled(can_clean, egui::Button::new("🗑").small())
                                        .on_hover_text("Clear resource")
                                        .clicked()
                                    {
                                        res.clear_resource();
                                    }
                                } else {
                                    ui.label(egui::RichText::new("🔒").weak().small())
                                        .on_hover_text("Read-only");
                                }
                                ui.end_row();
                            }
                        });
                });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autocomplete::WorkspaceIntelState;
    use crate::search::{SearchResult, SearchState};
    use crate::shortcuts::vim_tags::{TagLocation, TagStack};
    use std::path::PathBuf;

    #[test]
    fn format_bytes_scales_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.00 KB");
        assert_eq!(format_bytes(3 * 1024 * 1024), "3.00 MB");
    }

    #[test]
    fn monitored_resources_report_and_clear() {
        let mut log = String::from("line 1\nline 2\n");
        let mut log_res = TerminalLogResource(&mut log);
        assert!(log_res.is_clearable());
        assert_eq!(log_res.metrics().item_count, 2);
        log_res.clear_resource();
        assert!(log.is_empty());

        let mut search = SearchState::default();
        search.matches.push(SearchResult {
            file: PathBuf::from("main.tex"),
            start: 0,
            end: 4,
        });
        assert_eq!(search.metrics().item_count, 1);
        search.clear_resource();
        assert_eq!(search.metrics().item_count, 0);

        let mut intel = WorkspaceIntelState::new();
        assert_eq!(intel.metrics().item_count, 0);
        intel.clear_resource();

        let mut tags = TagStack::default();
        tags.push(TagLocation {
            file: PathBuf::from("main.tex"),
            char_idx: 12,
        });
        assert_eq!(tags.metrics().item_count, 1);
        tags.clear_resource();
        assert_eq!(tags.metrics().item_count, 0);

        let mut pdfium = EmbeddedPdfiumResource;
        assert!(!pdfium.is_clearable());
        assert!(pdfium.metrics().bytes > 0);
        pdfium.clear_resource();
        assert!(pdfium.metrics().bytes > 0);
    }
}
