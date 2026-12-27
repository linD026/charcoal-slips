//! Shared collapsible side-panel abstraction and workspace path helpers.
//!
//! Unifies expand/fold header chrome, slim icon-strip rendering when collapsed,
//! width persistence, and target-directory resolution across `left_panel`,
//! `right_panel`, and `pdf_panel`.

pub mod central;
pub mod document_pane;
pub mod general;
pub mod left;
pub mod pdf;
pub mod right;
pub mod tabs;

use crate::ui::theme::{
    ConstellationGradient, ResolvedCitadel, paint_constellation_field, paint_vertical_gradient,
};
use eframe::egui;
use std::path::PathBuf;

/// Fixed width (in logical pixels) of a folded side-panel icon strip.
const FOLDED_STRIP_WIDTH: f32 = 32.0;

/// Side of the main window where a collapsible panel is anchored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSide {
    Left,
    Right,
}

/// Quick-action icon button rendered on a folded side-panel strip.
pub struct FoldStripButton<'a> {
    pub icon: &'a str,
    pub tooltip: &'a str,
    pub active: bool,
}

/// Result returned by [`render_collapsible_side_panel`].
pub struct CollapsiblePanelResult {
    /// Outer `egui::Response` of the `SidePanel` container.
    pub response: egui::Response,
    /// `true` when the user toggled `is_open` via the fold/expand or strip buttons.
    pub toggled: bool,
    /// Index of the folded strip button clicked, if any (also sets `is_open = true`).
    pub strip_clicked: Option<usize>,
}

/// Renders a side panel that switches between a full resizable panel and a slim icon strip.
#[allow(clippy::too_many_arguments)]
pub fn render_collapsible_side_panel(
    ctx: &egui::Context,
    id: &'static str,
    side: PanelSide,
    title: &str,
    is_open: &mut bool,
    width: &mut f32,
    min_width: f32,
    strip_buttons: &[FoldStripButton<'_>],
    citadel: Option<&ResolvedCitadel>,
    concentric_frame: bool,
    add_header_extra: impl FnOnce(&mut egui::Ui),
    add_body: impl FnOnce(&mut egui::Ui),
) -> CollapsiblePanelResult {
    let mut toggled = false;
    let mut strip_clicked = None;

    // `egui 0.27`'s `SidePanel` calls `ui.set_min_width(width_range.min)` *inside* `frame.show`,
    // which causes any non-zero `frame.inner_margin` to push `rect.max.x` past `panel_rect`
    // into adjacent right-side panels. Keep the outer `SidePanel` frame margin at zero and apply
    // visual padding via an inner `Frame` instead.
    let mut outer_frame = egui::Frame::side_top_panel(&ctx.style());
    outer_frame.inner_margin = egui::Margin::ZERO;
    if let Some(c) = citadel {
        outer_frame.fill = c.moat_bg;
        outer_frame.stroke = egui::Stroke::NONE;
    }

    let inner = if *is_open {
        let panel_id = egui::Id::new(id);
        let panel = match side {
            PanelSide::Left => egui::SidePanel::left(panel_id),
            PanelSide::Right => egui::SidePanel::right(panel_id),
        }
        .resizable(true)
        .default_width(*width)
        .min_width(min_width)
        .frame(outer_frame);

        panel.show(ctx, |ui| {
            let panel_rect = ui.max_rect();
            let visual_rect = if let Some(c) = citadel {
                // Keep inner visual border inside the existing 8x6 padding so panel widths stay identical.
                let gap = if concentric_frame {
                    1.5
                } else {
                    (c.pane_gap_px * 0.5).min(3.0)
                };
                let r = egui::Rect::from_min_max(
                    egui::pos2(panel_rect.left() + gap, panel_rect.top() + gap),
                    egui::pos2(panel_rect.right() - gap, panel_rect.bottom() - gap),
                );
                if concentric_frame {
                    paint_vertical_gradient(ui.painter(), r, c.citadel_grad[0], c.citadel_grad[1]);
                    paint_constellation_field(
                        ui.painter(),
                        r,
                        c.decor_blue_line,
                        c.decor_blue_accent,
                        c.constellation_opacity * 0.35,
                        0x4745_4E50_414E_0005,
                        ConstellationGradient::OuterCorners,
                        20,
                    );
                    crate::ui::theme::paint_concentric_moat_frame(
                        ui.painter(),
                        r,
                        c,
                        c.chamfer_pane_px,
                    );
                } else {
                    paint_vertical_gradient(ui.painter(), r, c.sidebar_grad[0], c.sidebar_grad[1]);
                    let seed = if side == PanelSide::Left {
                        0x574F_524B_5350_0003
                    } else {
                        0x5349_4445_5249_0004
                    };
                    paint_constellation_field(
                        ui.painter(),
                        r,
                        c.decor_blue_line,
                        c.decor_blue_accent,
                        c.constellation_opacity * 0.42,
                        seed,
                        ConstellationGradient::TopToBottom,
                        16,
                    );
                    ui.painter().rect_stroke(
                        r,
                        0.0,
                        egui::Stroke::new(c.outer_border_px, c.line_control),
                    );
                }
                r
            } else {
                panel_rect
            };
            let _ = visual_rect;
            let inner_pad = if concentric_frame && citadel.is_some() {
                // Keep 8px horizontal margin (panel width unchanged) and match Central's 9px top start.
                egui::Margin {
                    left: 8.0,
                    right: 8.0,
                    top: 9.0,
                    bottom: 8.0,
                }
            } else {
                egui::Margin::symmetric(8.0, 6.0)
            };
            egui::Frame::none().inner_margin(inner_pad).show(ui, |ui| {
                let baseline_slot = (concentric_frame && citadel.is_some())
                    .then(|| ui.painter().add(egui::Shape::Noop));
                let header_resp = ui.horizontal(|ui| match side {
                    PanelSide::Left => {
                        if !title.is_empty() {
                            ui.label(egui::RichText::new(title).strong());
                        }
                        add_header_extra(ui);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("<")
                                .on_hover_text("Collapse panel")
                                .clicked()
                            {
                                *is_open = false;
                                toggled = true;
                            }
                        });
                    }
                    PanelSide::Right => {
                        if ui
                            .small_button(">")
                            .on_hover_text("Collapse panel")
                            .clicked()
                        {
                            *is_open = false;
                            toggled = true;
                        }
                        if !title.is_empty() {
                            ui.label(egui::RichText::new(title).strong());
                        }
                        add_header_extra(ui);
                    }
                });
                if let (Some(c), Some(slot)) = (citadel, baseline_slot) {
                    // Seat interlocking active tabs flush onto a baseline meeting the inner curtain wall.
                    // Allocate the full `available_width()` like `ui.separator()` so panel width never shrinks.
                    let inner_rect =
                        visual_rect.shrink(0.5 + crate::ui::theme::concentric_inner_inset(c));
                    let y = header_resp.response.rect.bottom() - 0.5;
                    ui.painter().set(
                        slot,
                        egui::Shape::line_segment(
                            [
                                egui::pos2(inner_rect.left(), y),
                                egui::pos2(inner_rect.right(), y),
                            ],
                            egui::Stroke::new(1.0, crate::ui::theme::bastion_inner_gold(c)),
                        ),
                    );
                    let _ = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 4.0),
                        egui::Sense::hover(),
                    );
                } else {
                    ui.separator();
                }
                add_body(ui);
            });
        })
    } else {
        // Use a dedicated Id so the folded strip never overwrites the expanded panel's saved width.
        let folded_id = egui::Id::new((id, "folded"));

        let panel = match side {
            PanelSide::Left => egui::SidePanel::left(folded_id),
            PanelSide::Right => egui::SidePanel::right(folded_id),
        }
        .resizable(false)
        .exact_width(FOLDED_STRIP_WIDTH)
        .frame(outer_frame);

        let expand_glyph = match side {
            PanelSide::Left => ">",
            PanelSide::Right => "<",
        };

        panel.show(ctx, |ui| {
            if let Some(c) = citadel {
                let r = ui.max_rect();
                paint_vertical_gradient(ui.painter(), r, c.sidebar_grad[0], c.sidebar_grad[1]);
                ui.painter().rect_stroke(
                    r,
                    0.0,
                    egui::Stroke::new(c.outer_border_px, c.line_control),
                );
            }
            egui::Frame::none()
                .inner_margin(egui::Margin::symmetric(2.0, 6.0))
                .show(ui, |ui| {
                    let inner_w = (FOLDED_STRIP_WIDTH - 4.0).max(20.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(inner_w, ui.available_height()),
                        egui::Layout::top_down(egui::Align::Center),
                        |ui| {
                            ui.add_space(4.0);
                            if ui
                                .small_button(expand_glyph)
                                .on_hover_text(format!("Expand {}", title))
                                .clicked()
                            {
                                *is_open = true;
                                toggled = true;
                            }
                            if !strip_buttons.is_empty() {
                                ui.separator();
                                for (idx, btn) in strip_buttons.iter().enumerate() {
                                    if ui
                                        .selectable_label(btn.active, btn.icon)
                                        .on_hover_text(btn.tooltip)
                                        .clicked()
                                    {
                                        *is_open = true;
                                        toggled = true;
                                        strip_clicked = Some(idx);
                                    }
                                }
                            }
                        },
                    );
                });
        })
    };

    if *is_open && !toggled {
        *width = inner.response.rect.width().max(min_width);
    }

    CollapsiblePanelResult {
        response: inner.response,
        toggled,
        strip_clicked,
    }
}

/// Resolves the directory used by global file/folder creation actions:
/// the parent of `current_file` when a file is open, otherwise `working_directory`.
pub fn active_target_dir(current_file: Option<&PathBuf>, working_dir: &str) -> PathBuf {
    if let Some(current) = current_file {
        if current.is_dir() {
            return current.clone();
        }
        if let Some(parent) = current.parent() {
            return parent.to_path_buf();
        }
    }
    PathBuf::from(working_dir)
}

/// Advances or rewinds a match index with wrap-around across `total` matches.
pub fn cycle_match_index(current: usize, total: usize, forward: bool) -> usize {
    if total == 0 {
        return 0;
    }
    let idx = current.min(total - 1);
    if forward {
        (idx + 1) % total
    } else if idx == 0 {
        total - 1
    } else {
        idx - 1
    }
}

/// Renders a shared `[<]  current / total  [>]` search-match navigator.
/// Returns `Some(new_index)` when the user clicks Previous or Next.
pub fn render_match_navigator(
    ui: &mut egui::Ui,
    current: usize,
    total: usize,
    enabled: bool,
    reached_end: bool,
) -> Option<usize> {
    let label = if total == 0 {
        "0 / 0".to_string()
    } else if reached_end {
        format!("End ({} left)", total)
    } else {
        format!("{} / {}", current.min(total - 1) + 1, total)
    };

    let nav_enabled = enabled && total > 0;
    let mut next_target = None;

    if ui
        .add_enabled(nav_enabled, egui::Button::new("<"))
        .on_hover_text("Previous Match")
        .clicked()
    {
        next_target = Some(cycle_match_index(current, total, false));
    }

    ui.label(label);

    if ui
        .add_enabled(nav_enabled, egui::Button::new(">"))
        .on_hover_text("Next Match")
        .clicked()
    {
        next_target = Some(cycle_match_index(current, total, true));
    }

    next_target
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_and_expanded_panels_never_overlap() {
        let ctx = egui::Context::default();
        let citadel = crate::ui::theme::ResolvedCitadel::from_config(
            &crate::config::CitadelTheme::gilded_bastion(),
        );
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 900.0),
            )),
            ..Default::default()
        };

        let cases = [
            (true, true, true),
            (true, true, false),
            (true, false, true),
            (false, true, true),
            (false, false, false),
        ];

        let mut left_w = 200.0;
        let mut right_w = 320.0;
        let mut pdf_w = 420.0;

        for (left_open, right_open, pdf_open) in cases {
            let mut l_open = left_open;
            let mut r_open = right_open;
            let mut p_open = pdf_open;

            let mut left_rect = egui::Rect::NOTHING;
            let mut right_rect = egui::Rect::NOTHING;
            let mut pdf_rect = egui::Rect::NOTHING;
            let mut central_rect = egui::Rect::NOTHING;

            let _ = ctx.run(raw.clone(), |ctx| {
                let l_res = render_collapsible_side_panel(
                    ctx,
                    "test_left",
                    PanelSide::Left,
                    "Workspace",
                    &mut l_open,
                    &mut left_w,
                    160.0,
                    &[
                        FoldStripButton {
                            icon: "📁",
                            tooltip: "Files",
                            active: false,
                        },
                        FoldStripButton {
                            icon: "🔍",
                            tooltip: "Search",
                            active: false,
                        },
                    ],
                    Some(&citadel),
                    false,
                    |_| {},
                    |ui| {
                        ui.label("tree");
                    },
                );
                left_rect = l_res.response.rect;

                let r_res = render_collapsible_side_panel(
                    ctx,
                    "test_right",
                    PanelSide::Right,
                    "",
                    &mut r_open,
                    &mut right_w,
                    200.0,
                    &[
                        FoldStripButton {
                            icon: "🧠",
                            tooltip: "AI Index",
                            active: true,
                        },
                        FoldStripButton {
                            icon: "💻",
                            tooltip: "Terminal",
                            active: false,
                        },
                        FoldStripButton {
                            icon: "📊",
                            tooltip: "Monitor",
                            active: false,
                        },
                    ],
                    Some(&citadel),
                    false,
                    |ui| {
                        for label in ["💬 Chat", "💻 Terminal", "📊 Monitor", "⚡ Perf"] {
                            let _ = ui.add(egui::Button::new(label).frame(false));
                        }
                    },
                    |ui| {
                        ui.label("right body");
                    },
                );
                right_rect = r_res.response.rect;

                let p_res = render_collapsible_side_panel(
                    ctx,
                    "test_pdf",
                    PanelSide::Right,
                    "📄 PDF",
                    &mut p_open,
                    &mut pdf_w,
                    240.0,
                    &[FoldStripButton {
                        icon: "📄",
                        tooltip: "PDF",
                        active: false,
                    }],
                    Some(&citadel),
                    true,
                    |_| {},
                    |ui| {
                        ui.label("pdf body");
                    },
                );
                pdf_rect = p_res.response.rect;

                central_rect = egui::CentralPanel::default()
                    .show(ctx, |ui| {
                        ui.label("editor");
                    })
                    .response
                    .rect;
            });

            assert!(
                left_rect.max.x <= central_rect.min.x + 0.5,
                "case ({left_open},{right_open},{pdf_open}): left {left_rect:?} overlapped central {central_rect:?}"
            );
            assert!(
                central_rect.max.x <= pdf_rect.min.x + 0.5,
                "case ({left_open},{right_open},{pdf_open}): central {central_rect:?} overlapped pdf {pdf_rect:?}"
            );
            assert!(
                pdf_rect.max.x <= right_rect.min.x + 0.5,
                "case ({left_open},{right_open},{pdf_open}): pdf {pdf_rect:?} overlapped right {right_rect:?}"
            );
        }

        // Configured widths must not drift upward under Citadel framing or fold/unfold.
        assert!((left_w - 200.0).abs() < 1.0, "left_w drifted to {left_w}");
        assert!((pdf_w - 420.0).abs() < 1.0, "pdf_w drifted to {pdf_w}");
        assert!(
            (right_w - 320.0).abs() < 1.0,
            "right_w drifted to {right_w}"
        );
    }

    #[test]
    fn cycle_match_index_wraps_both_directions() {
        assert_eq!(cycle_match_index(0, 0, true), 0);
        assert_eq!(cycle_match_index(0, 4, false), 3);
        assert_eq!(cycle_match_index(3, 4, true), 0);
        assert_eq!(cycle_match_index(2, 4, true), 3);
        assert_eq!(cycle_match_index(2, 4, false), 1);
    }
}
