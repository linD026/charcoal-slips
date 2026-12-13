//! Right-panel `⚡ Perf` tab UI with throttled 4 Hz refresh, burst capture, and Markdown export.

use crate::perf::{
    PerfGroup, PerfSnapshot, PerfViewMode, is_enabled, report_for_mode, reset, set_enabled,
    snapshot, start_capture,
};
use eframe::egui;
use std::time::{Duration, Instant};

const REFRESH_INTERVAL: Duration = Duration::from_millis(250);
const CAPTURE_BURST_FRAMES: u64 = 120;

struct FormattedPerfRow {
    name: &'static str,
    group: PerfGroup,
    calls: String,
    mean: String,
    max: String,
    total: String,
    share: String,
}

struct CachedPerfView {
    status: String,
    summary: String,
    rows: Vec<FormattedPerfRow>,
}

impl CachedPerfView {
    fn from_snapshot(snap: PerfSnapshot) -> Self {
        let status = if let Some(rem) = snap.capture_remaining {
            format!("Capturing ({}f left)", rem)
        } else if snap.enabled {
            "Recording".to_string()
        } else {
            "Paused".to_string()
        };
        let summary = format!(
            "| Frames: {} ({} edit) | Total UI: {:.1} ms | Avg Frame: {:.2} ms",
            snap.all_frames, snap.edit_frames, snap.total_ui_ms, snap.avg_frame_ms
        );
        let rows = snap
            .rows
            .into_iter()
            .map(|r| FormattedPerfRow {
                name: r.name,
                group: r.group,
                calls: format!("{:.1}", r.calls_per_frame),
                mean: format!("{:.2} ms", r.mean_frame_ms),
                max: format!("{:.2} ms", r.max_frame_ms),
                total: format!("{:.1} ms", r.total_ms),
                share: if r.group == PerfGroup::Background {
                    "—".to_string()
                } else {
                    format!("{:.1}%", r.share_pct)
                },
            })
            .collect();
        Self {
            status,
            summary,
            rows,
        }
    }
}

/// Persistent UI state for the `⚡ Perf` tab in the right panel.
pub struct PerfPanelState {
    pub view_mode: PerfViewMode,
    last_refresh: Option<Instant>,
    cached: Option<CachedPerfView>,
}

impl Default for PerfPanelState {
    fn default() -> Self {
        Self {
            view_mode: PerfViewMode::AllFrames,
            last_refresh: None,
            cached: None,
        }
    }
}

impl PerfPanelState {
    /// Renders minimal `⏸ Pause` control while recording, and full metrics/controls when paused.
    pub fn render(&mut self, ui: &mut egui::Ui) {
        let enabled = is_enabled();
        if enabled {
            ui.horizontal(|ui| {
                if ui.button("⏸ Pause").clicked() {
                    set_enabled(false);
                    self.last_refresh = None;
                }
                ui.weak("Recording… pause to inspect detailed metrics.");
            });
            return;
        }

        let mut force_refresh = false;

        ui.horizontal_wrapped(|ui| {
            if ui.button("▶ Start").clicked() {
                set_enabled(true);
                force_refresh = true;
            }
            if ui
                .button("⚡ Capture Burst (120f)")
                .on_hover_text("Reset counters and record the next 120 frames, then auto-pause")
                .clicked()
            {
                start_capture(Some(CAPTURE_BURST_FRAMES));
                force_refresh = true;
            }
            if ui.button("🗑 Reset").clicked() {
                reset();
                force_refresh = true;
            }
            if ui
                .button("📤 Export data")
                .on_hover_text("Copy performance report to clipboard")
                .clicked()
            {
                ui.ctx().copy_text(report_for_mode(self.view_mode));
            }
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.weak("View:");
            for (mode, label) in [
                (PerfViewMode::AllFrames, "All Frames"),
                (PerfViewMode::EditOnly, "Edit Only"),
                (PerfViewMode::Rolling120, "Rolling 120"),
            ] {
                if ui.selectable_label(self.view_mode == mode, label).clicked() {
                    self.view_mode = mode;
                    force_refresh = true;
                }
            }
        });

        let needs_refresh = force_refresh
            || self.cached.is_none()
            || self
                .last_refresh
                .is_none_or(|t| t.elapsed() >= REFRESH_INTERVAL);

        if needs_refresh {
            self.cached = Some(CachedPerfView::from_snapshot(snapshot(self.view_mode)));
            self.last_refresh = Some(Instant::now());
        }

        let Some(view) = &self.cached else {
            return;
        };

        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(&view.status);
            ui.weak(&view.summary);
        });
        ui.separator();

        if view.rows.is_empty() {
            ui.weak("No samples recorded yet. Type, scroll, or click Record / Capture Burst.");
            return;
        }

        egui::ScrollArea::vertical()
            .id_source("perf_panel_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let groups = [
                    PerfGroup::Frame,
                    PerfGroup::Panels,
                    PerfGroup::Editor,
                    PerfGroup::Background,
                    PerfGroup::Other,
                ];
                for group in groups {
                    let group_rows: Vec<_> =
                        view.rows.iter().filter(|r| r.group == group).collect();
                    if group_rows.is_empty() {
                        continue;
                    }

                    ui.add_space(4.0);
                    ui.strong(group.label());
                    egui::Grid::new(("perf_group_grid", group as u8))
                        .num_columns(6)
                        .spacing([10.0, 3.0])
                        .striped(true)
                        .show(ui, |ui| {
                            ui.weak("Phase");
                            ui.weak("Calls/Fr");
                            ui.weak("Mean/Fr");
                            ui.weak("Max/Fr");
                            ui.weak("Total");
                            ui.weak("% Share");
                            ui.end_row();

                            for row in group_rows {
                                ui.label(egui::RichText::new(row.name).monospace().small());
                                ui.label(egui::RichText::new(&row.calls).monospace().small());
                                ui.label(egui::RichText::new(&row.mean).monospace().small());
                                ui.label(egui::RichText::new(&row.max).monospace().small());
                                ui.label(egui::RichText::new(&row.total).monospace().small());
                                ui.label(egui::RichText::new(&row.share).monospace().small());
                                ui.end_row();
                            }
                        });
                }
            });
    }
}
