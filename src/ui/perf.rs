//! Right-panel `⚡ Perf` tab UI with throttled 4 Hz refresh, burst capture, and Markdown export.

use crate::perf::{
    PerfGroup, PerfSnapshot, PerfViewMode, is_enabled, report_for_mode, reset, set_enabled,
    snapshot, start_capture,
};
use eframe::egui;
use std::time::{Duration, Instant};

const REFRESH_INTERVAL: Duration = Duration::from_millis(250);
const CAPTURE_BURST_FRAMES: u64 = 120;

/// Persistent UI state for the `⚡ Perf` tab in the right panel.
pub struct PerfPanelState {
    pub view_mode: PerfViewMode,
    last_refresh: Option<Instant>,
    cached: Option<PerfSnapshot>,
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
    /// Renders profiler controls, summary strip, and grouped disjoint phase table (throttled at 4 Hz).
    pub fn render(&mut self, ui: &mut egui::Ui) {
        let mut force_refresh = false;

        ui.horizontal_wrapped(|ui| {
            let enabled = is_enabled();
            let toggle_label = if enabled { "⏸ Pause" } else { "▶ Record" };
            if ui.button(toggle_label).clicked() {
                set_enabled(!enabled);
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
            self.cached = Some(snapshot(self.view_mode));
            self.last_refresh = Some(Instant::now());
        }

        let Some(snap) = &self.cached else {
            return;
        };

        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let status = if let Some(rem) = snap.capture_remaining {
                format!("Capturing ({}f left)", rem)
            } else if snap.enabled {
                "Recording".to_string()
            } else {
                "Paused".to_string()
            };
            ui.strong(status);
            ui.weak(format!(
                "| Frames: {} ({} edit) | Total UI: {:.1} ms | Avg Frame: {:.2} ms",
                snap.all_frames, snap.edit_frames, snap.total_ui_ms, snap.avg_frame_ms
            ));
        });
        ui.separator();

        if snap.rows.is_empty() {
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
                        snap.rows.iter().filter(|r| r.group == group).collect();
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
                                ui.label(
                                    egui::RichText::new(format!("{:.1}", row.calls_per_frame))
                                        .monospace()
                                        .small(),
                                );
                                ui.label(
                                    egui::RichText::new(format!("{:.2} ms", row.mean_frame_ms))
                                        .monospace()
                                        .small(),
                                );
                                ui.label(
                                    egui::RichText::new(format!("{:.2} ms", row.max_frame_ms))
                                        .monospace()
                                        .small(),
                                );
                                ui.label(
                                    egui::RichText::new(format!("{:.1} ms", row.total_ms))
                                        .monospace()
                                        .small(),
                                );
                                let share = if row.group == PerfGroup::Background {
                                    "—".to_string()
                                } else {
                                    format!("{:.1}%", row.share_pct)
                                };
                                ui.label(egui::RichText::new(share).monospace().small());
                                ui.end_row();
                            }
                        });
                }
            });
    }
}
