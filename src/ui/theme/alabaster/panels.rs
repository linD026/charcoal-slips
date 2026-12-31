//! **Alabaster Citadel** light-mode panel frames, solid cyan interlocking tabs,
//! and editor surface helpers.

use super::{
    AMBER_ACCENT, BORDER_STEEL_CYAN, CYAN_SOFT, CYAN_VIVID, EDITOR_ACTIVE_LINE, EDITOR_BG,
    INACTIVE_TAB_BG, OUTER_ICE_BLUE, SLATE_CYAN_ACCENT, SLATE_HEADER_BG,
};
use crate::ui::theme::{
    DecorSlot, ResolvedCitadel, ThemeAssets, lerp_color, paint_vertical_gradient,
    top_chamfered_points_asym,
};
use eframe::egui;

/// Builds the selected file row wash with ice-cyan tint and warm amber left accent.
pub fn active_file_row_shape(rect: egui::Rect, c: &ResolvedCitadel) -> egui::Shape {
    let fill = c.decor_blue_fill;
    let left_col = egui::Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 230);
    let right_col = egui::Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 90);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), left_col);
    mesh.colored_vertex(rect.right_top(), right_col);
    mesh.colored_vertex(rect.right_bottom(), right_col);
    mesh.colored_vertex(rect.left_bottom(), left_col);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    egui::Shape::Vec(vec![
        egui::Shape::mesh(mesh),
        egui::Shape::rect_stroke(rect, 0.0, egui::Stroke::new(1.0, c.line_gold_primary)),
        egui::Shape::line_segment(
            [rect.left_top(), rect.left_bottom()],
            egui::Stroke::new(2.0, c.accent_warm),
        ),
    ])
}

/// Appends compact mid-left/mid-right stacked micro-bars and mid-bottom 5-pip accents
/// tucked strictly inside the `4.5px` moat gap between `outer` and `inner`.
fn push_perimeter_pips(shapes: &mut Vec<egui::Shape>, outer: egui::Rect, inner: egui::Rect) {
    if outer.height() >= 140.0 {
        let my = outer.center().y;
        let gap_l = (inner.left() - outer.left()).max(2.6);
        let w = 2.2_f32.min(gap_l - 1.0).max(1.4);
        let left_x = outer.left() + (gap_l - w) * 0.5;
        let right_x = outer.right() - (gap_l - w) * 0.5 - w;
        for x in [left_x, right_x] {
            shapes.push(egui::Shape::rect_filled(
                egui::Rect::from_min_max(egui::pos2(x, my - 7.0), egui::pos2(x + w, my - 1.5)),
                0.0,
                SLATE_HEADER_BG.linear_multiply(0.82),
            ));
            shapes.push(egui::Shape::rect_filled(
                egui::Rect::from_min_max(egui::pos2(x, my + 1.5), egui::pos2(x + w, my + 4.0)),
                0.0,
                SLATE_CYAN_ACCENT.linear_multiply(0.88),
            ));
            shapes.push(egui::Shape::rect_filled(
                egui::Rect::from_min_max(egui::pos2(x, my + 6.5), egui::pos2(x + w, my + 8.5)),
                0.0,
                AMBER_ACCENT.linear_multiply(0.90),
            ));
        }
    }

    if outer.width() >= 160.0 {
        let mx = outer.center().x;
        let by = outer.bottom();
        let top = (by - 3.4).max(inner.bottom() + 0.6);
        let bot = by - 0.8;
        if bot > top {
            for (ox, col) in [
                (-14.0, BORDER_STEEL_CYAN),
                (-7.0, SLATE_CYAN_ACCENT),
                (0.0, AMBER_ACCENT),
                (7.0, SLATE_HEADER_BG),
                (14.0, BORDER_STEEL_CYAN),
            ] {
                shapes.push(egui::Shape::rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(mx + ox - 1.6, top),
                        egui::pos2(mx + ox + 1.6, bot),
                    ),
                    0.0,
                    col.linear_multiply(0.90),
                ));
            }
        }
    }
}

/// Appends the **Alabaster Citadel** tab-bar decoration along `y` (`tab_decoration.png` style):
/// 1. Right-of-tab low overlapping cyan/amber/slate squares with opaque tinted fills so the
///    outer ice-blue rim never slices through the inner area, plus an L-branch and 3 fading pips.
/// 2. Far-right 2×5 dot grid and 4-bar ascending meter with amber pip seated cleanly above the
///    outer ice-blue rim.
///
/// Auto-hides either element when open tabs leave insufficient horizontal space.
fn push_tab_bar_square_decor(
    shapes: &mut Vec<egui::Shape>,
    right_x: f32,
    y: f32,
    tab_end_x: f32,
    c: &ResolvedCitadel,
) {
    let gap = (c.outer_border_px + c.moat_trench_px).max(3.0);
    let outer_y = y - gap;
    let sx = tab_end_x + 12.0;
    let rx = right_x - 14.0;
    let draw_cluster = right_x - sx > 88.0;
    let draw_meter = rx - 56.0 > tab_end_x + 98.0;

    if draw_cluster {
        let base_white = c.citadel_grad[0];
        let cyan_fill = lerp_color(base_white, CYAN_SOFT, 0.16);
        let amber_fill = lerp_color(base_white, AMBER_ACCENT, 0.14);
        let slate_fill = lerp_color(base_white, SLATE_HEADER_BG, 0.14);

        // Opaque filled squares prevent the outer ice-blue baseline from bleeding through.
        let big = egui::Rect::from_min_max(
            egui::pos2(sx + 4.0, y - 13.5),
            egui::pos2(sx + 16.5, y - 1.5),
        );
        shapes.push(egui::Shape::rect_filled(big, 0.0, cyan_fill));
        shapes.push(egui::Shape::rect_stroke(
            big,
            0.0,
            egui::Stroke::new(1.0, CYAN_VIVID),
        ));

        let amber_sq = egui::Rect::from_min_max(
            egui::pos2(sx + 12.0, y - 16.5),
            egui::pos2(sx + 20.5, y - 8.0),
        );
        shapes.push(egui::Shape::rect_filled(amber_sq, 0.0, amber_fill));
        shapes.push(egui::Shape::rect_stroke(
            amber_sq,
            0.0,
            egui::Stroke::new(0.95, AMBER_ACCENT),
        ));

        let slate_sq = egui::Rect::from_min_max(
            egui::pos2(sx + 0.5, y - 10.5),
            egui::pos2(sx + 5.0, y - 6.0),
        );
        shapes.push(egui::Shape::rect_filled(slate_sq, 0.0, slate_fill));
        shapes.push(egui::Shape::rect_stroke(
            slate_sq,
            0.0,
            egui::Stroke::new(0.85, SLATE_HEADER_BG),
        ));

        // Sleek L-branch trace + 3 fading micro-squares.
        shapes.push(egui::Shape::line(
            vec![
                egui::pos2(sx + 24.0, y - 7.5),
                egui::pos2(sx + 38.0, y - 7.5),
                egui::pos2(sx + 42.5, y - 3.0),
                egui::pos2(sx + 54.0, y - 3.0),
            ],
            egui::Stroke::new(0.95, BORDER_STEEL_CYAN),
        ));
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(sx + 30.0, y - 12.0),
                egui::pos2(sx + 30.0, y - 3.5),
            ],
            egui::Stroke::new(0.9, SLATE_CYAN_ACCENT),
        ));
        for (ox, col, alpha) in [
            (59.0, AMBER_ACCENT, 235u8),
            (65.0, SLATE_CYAN_ACCENT, 200u8),
            (71.0, BORDER_STEEL_CYAN, 150u8),
        ] {
            let tint = egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), alpha);
            shapes.push(egui::Shape::rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(sx + ox, y - 4.4),
                    egui::pos2(sx + ox + 2.8, y - 1.6),
                ),
                0.0,
                tint,
            ));
        }
    }

    if draw_meter {
        let meter_base = outer_y - 1.2;
        for row in 0..2 {
            for col in 0..5 {
                let px = rx - 46.0 + (col as f32) * 4.5;
                let py = meter_base - 8.5 + (row as f32) * 4.5;
                let alpha = (64 + col * 36).min(215) as u8;
                let dot_col = egui::Color32::from_rgba_unmultiplied(
                    SLATE_HEADER_BG.r(),
                    SLATE_HEADER_BG.g(),
                    SLATE_HEADER_BG.b(),
                    alpha,
                );
                shapes.push(egui::Shape::rect_filled(
                    egui::Rect::from_min_size(egui::pos2(px, py), egui::vec2(2.0, 2.0)),
                    0.0,
                    dot_col,
                ));
            }
        }
        for (k, (bh, col)) in [
            (4.5, SLATE_CYAN_ACCENT),
            (7.5, SLATE_HEADER_BG),
            (10.5, CYAN_VIVID),
            (7.0, BORDER_STEEL_CYAN),
        ]
        .into_iter()
        .enumerate()
        {
            let bx = rx - 20.0 + (k as f32) * 4.8;
            shapes.push(egui::Shape::rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(bx, meter_base - bh),
                    egui::pos2(bx + 3.0, meter_base),
                ),
                0.0,
                col.linear_multiply(0.90),
            ));
        }
        shapes.push(egui::Shape::rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rx - 0.8, meter_base - 3.0),
                egui::pos2(rx + 2.2, meter_base),
            ),
            0.0,
            AMBER_ACCENT,
        ));
    }
}

/// Builds the open-top dual-line cyan/ice-blue frame for the editor body below `top_y`:
/// - Inner 90-degree boundary in solid vivid cyan (`#00B8F5`, `1.35px`).
/// - Outer parallel rim in lighter ice-blue (`#9BD7F0`, `1.0px`) spaced outward by the moat gap,
///   with subtle 45-degree bottom corner chamfers.
///
/// Painted in the tab baseline slot so the active tab's solid fill cleanly masks the top edge
/// beneath it, turning the outer frame and tab contour into one continuous silhouette.
fn body_dual_frame_shapes(
    outer_rect: egui::Rect,
    top_y: f32,
    c: &ResolvedCitadel,
) -> Vec<egui::Shape> {
    let gap = (c.outer_border_px + c.moat_trench_px).max(3.0);
    let inner = egui::Rect::from_min_max(
        egui::pos2(outer_rect.left() + 0.5 + gap, top_y),
        egui::pos2(
            outer_rect.right() - 0.5 - gap,
            outer_rect.bottom() - 0.5 - gap,
        ),
    );
    if !inner.is_positive() {
        return Vec::new();
    }
    let outer = egui::Rect::from_min_max(
        egui::pos2(outer_rect.left() + 0.5, top_y - gap),
        egui::pos2(outer_rect.right() - 0.5, outer_rect.bottom() - 0.5),
    );
    let bot_cut = c
        .chamfer_pane_px
        .min(outer.width().min(outer.height()) * 0.15)
        .max(0.0);
    let outer_pts = vec![
        egui::pos2(outer.left(), outer.top()),
        egui::pos2(outer.right(), outer.top()),
        egui::pos2(outer.right(), outer.bottom() - bot_cut),
        egui::pos2(outer.right() - bot_cut, outer.bottom()),
        egui::pos2(outer.left() + bot_cut, outer.bottom()),
        egui::pos2(outer.left(), outer.bottom() - bot_cut),
    ];
    let mut shapes = vec![
        egui::Shape::closed_line(outer_pts, egui::Stroke::new(1.0, OUTER_ICE_BLUE)),
        egui::Shape::rect_stroke(inner, 0.0, egui::Stroke::new(1.35, CYAN_VIVID)),
    ];
    push_perimeter_pips(&mut shapes, outer, inner);
    shapes
}

/// Paints the **Alabaster Citadel** dual-line cyan/ice-blue body frame starting at `rect.top()`.
///
/// For Light mode, `central.rs` passes the editor body rect starting at the tab baseline so no
/// flat horizontal pane wall floats above the active interlocking tab.
pub fn paint_concentric_moat_frame(
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
    _outer_cut: f32,
) {
    let gap = (c.outer_border_px + c.moat_trench_px).max(3.0);
    let inner = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 0.5 + gap, rect.top()),
        egui::pos2(rect.right() - 0.5 - gap, rect.bottom() - 0.5 - gap),
    );
    if !inner.is_positive() {
        return;
    }
    let outer = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 0.5, rect.top() - gap),
        egui::pos2(rect.right() - 0.5, rect.bottom() - 0.5),
    );
    let bot_cut = c
        .chamfer_pane_px
        .min(outer.width().min(outer.height()) * 0.15)
        .max(0.0);
    let outer_sides = vec![
        egui::pos2(outer.left(), outer.top()),
        egui::pos2(outer.left(), outer.bottom() - bot_cut),
        egui::pos2(outer.left() + bot_cut, outer.bottom()),
        egui::pos2(outer.right() - bot_cut, outer.bottom()),
        egui::pos2(outer.right(), outer.bottom() - bot_cut),
        egui::pos2(outer.right(), outer.top()),
    ];
    let inner_sides = vec![
        egui::pos2(inner.left(), inner.top()),
        egui::pos2(inner.left(), inner.bottom()),
        egui::pos2(inner.right(), inner.bottom()),
        egui::pos2(inner.right(), inner.top()),
    ];
    painter.add(egui::Shape::line(
        outer_sides,
        egui::Stroke::new(1.0, OUTER_ICE_BLUE),
    ));
    painter.add(egui::Shape::line(
        inner_sides,
        egui::Stroke::new(1.35, CYAN_VIVID),
    ));
    let mut pips = Vec::new();
    push_perimeter_pips(&mut pips, outer, inner);
    if !pips.is_empty() {
        painter.add(egui::Shape::Vec(pips));
    }
}

/// Paints the panel gradient and decorative overlay for a Light-mode side panel.
///
/// For `concentric_frame == true` (General Panel), the dual-line cyan/ice-blue frame is drawn
/// starting at the tab baseline inside [`paint_panel_tab_baseline`] so the silhouette steps
/// cleanly up around the active interlocking tab.
pub fn paint_panel_backdrop(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
    concentric_frame: bool,
) {
    if concentric_frame {
        paint_vertical_gradient(painter, rect, c.citadel_grad[0], c.citadel_grad[1]);
        ThemeAssets::get_for(ctx, false).draw_pane_backdrop(
            painter,
            rect,
            // Match Central Editor's sparse-left to dense-right interlocking square weights
            // (~0.30 left / ~0.44 right at default 0.18).
            c.constellation_opacity * (0.30 / 0.18),
            c.constellation_opacity * (0.44 / 0.18),
        );
    } else {
        paint_vertical_gradient(painter, rect, c.sidebar_grad[0], c.sidebar_grad[1]);
        ThemeAssets::get_for(ctx, false).draw_decor(
            painter,
            rect,
            DecorSlot::Sidebar,
            c.constellation_opacity * 0.42,
        );
        painter.rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(c.outer_border_px, c.line_control),
        );
    }
}

/// Draws the continuous dual-line cyan/ice-blue frame starting at the tab baseline (`y`)
/// behind the interlocking active tab so the active tab cleanly merges into the body below,
/// layered with the overlapping-square cluster and right-side meter flourish when space allows.
pub fn paint_panel_tab_baseline(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    visual_rect: egui::Rect,
    y: f32,
    tab_end_x: f32,
    c: &ResolvedCitadel,
) {
    let mut shapes = body_dual_frame_shapes(visual_rect, y, c);
    let gap = (c.outer_border_px + c.moat_trench_px).max(3.0);
    push_tab_bar_square_decor(
        &mut shapes,
        visual_rect.right() - 0.5 - gap,
        y,
        tab_end_x,
        c,
    );
    painter.set(slot, egui::Shape::Vec(shapes));
}

/// Soft blush-pink active cursor line band (distinct from `#FCF6F9` and blue selections).
#[inline]
pub fn editor_active_line_bg() -> egui::Color32 {
    EDITOR_ACTIVE_LINE
}

/// Darkened gutter line-number color on the active cursor line.
#[inline]
pub fn editor_active_gutter_color(c: &ResolvedCitadel) -> egui::Color32 {
    lerp_color(c.text_secondary, c.text_primary, 0.55)
}

/// Paints the central pane vertical gradient behind the tab header.
pub fn paint_central_backdrop(
    _ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
) {
    paint_vertical_gradient(painter, rect, c.citadel_grad[0], c.citadel_grad[1]);
}

/// Paints the recessed blush-white editor interior with faint `PaneBgLeft` / `PaneBgRight`
/// linework layered above.
pub fn paint_editor_surface_backdrop(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
) {
    painter.rect_filled(rect, 0.0, EDITOR_BG);
    ThemeAssets::get_for(ctx, false).draw_pane_backdrop(
        painter,
        rect,
        // Keep Alabaster's editor square linework balanced (~0.30 left / ~0.44 right at default
        // 0.18) while staying crisp behind LaTeX syntax colors.
        c.constellation_opacity * (0.30 / 0.18),
        c.constellation_opacity * (0.44 / 0.18),
    );
}

/// Draws the dual-line cyan/ice-blue top baseline beneath Central's editor tab bar flush to
/// the inner and outer walls (masked cleanly behind the active interlocking tab), layered with
/// the overlapping-square cluster and right-side meter flourish when space allows.
pub fn paint_central_tab_bar_baseline(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    bar_rect: egui::Rect,
    y: f32,
    tab_end_x: f32,
    c: &ResolvedCitadel,
) {
    let gap = (c.outer_border_px + c.moat_trench_px).max(3.0);
    let left_x = bar_rect.left() - 5.0 - 0.5;
    let right_x = bar_rect.right() + 4.0 + 0.5;
    let outer_y = y - gap;
    let mut shapes = vec![
        egui::Shape::line_segment(
            [
                egui::pos2(left_x - gap, outer_y),
                egui::pos2(right_x + gap, outer_y),
            ],
            egui::Stroke::new(1.0, OUTER_ICE_BLUE),
        ),
        egui::Shape::line_segment(
            [egui::pos2(left_x, y), egui::pos2(right_x, y)],
            egui::Stroke::new(1.35, CYAN_VIVID),
        ),
    ];
    push_tab_bar_square_decor(&mut shapes, right_x, y, tab_end_x, c);
    painter.set(slot, egui::Shape::Vec(shapes));
}

/// Populates `bg_idx` with the asymmetric open-bottom interlocking tab chip in vivid cyan
/// flanked by a subtle outer ice-blue rim (matching the Light-mode editor boundary).
pub fn paint_interlocking_tab(
    painter: &egui::Painter,
    bg_idx: egui::layers::ShapeIdx,
    rect: egui::Rect,
    is_active: bool,
    stroke_override: Option<egui::Color32>,
    c: &ResolvedCitadel,
) {
    let fill = if is_active {
        c.citadel_grad[0]
    } else {
        INACTIVE_TAB_BG
    };
    let left_cut = if is_active {
        (c.chamfer_tab_active_px + 3.0).min(rect.height() * 0.55)
    } else {
        c.chamfer_tab_active_px
    };
    let right_cut = c.chamfer_tab_active_px;
    let pts = top_chamfered_points_asym(rect, left_cut, right_cut);
    let open_bottom = vec![pts[4], pts[5], pts[0], pts[1], pts[2], pts[3]];

    if is_active {
        let gap = (c.outer_border_px + c.moat_trench_px).max(3.0);
        let y_base = rect.bottom() - 0.5;
        let flare = 3.0_f32.min((pts[4].y - pts[5].y - 1.0).max(0.0));
        // Extend fill slightly past `y_base` and widen by the rim gap so the active tab masks
        // both horizontal lines behind it and rises seamlessly out of the editor body.
        let fill_rect = egui::Rect::from_min_max(
            egui::pos2(rect.min.x - gap + 0.5, rect.min.y - gap + 0.5),
            egui::pos2(rect.max.x + gap - 0.5, y_base + 1.5),
        );
        let fill_pts = top_chamfered_points_asym(fill_rect, left_cut + 1.0, right_cut + 1.0);
        let main_col = stroke_override.unwrap_or(CYAN_VIVID);
        let mut shapes = vec![egui::Shape::convex_polygon(
            fill_pts.to_vec(),
            fill,
            egui::Stroke::NONE,
        )];

        // Outer ice-blue contour stepping up cleanly from the outer horizontal rim around the tab.
        let halo_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() - gap, rect.top() - gap),
            egui::pos2(rect.right() + gap, y_base),
        );
        let halo_pts = top_chamfered_points_asym(halo_rect, left_cut + 1.0, right_cut + 1.0);
        shapes.push(egui::Shape::line(
            vec![
                egui::pos2(halo_pts[4].x - flare, y_base - gap),
                egui::pos2(halo_pts[4].x, y_base - gap),
                halo_pts[5],
                halo_pts[0],
                halo_pts[1],
                halo_pts[2],
                egui::pos2(halo_pts[3].x, y_base - gap),
                egui::pos2(halo_pts[3].x + flare, y_base - gap),
            ],
            egui::Stroke::new(1.0, OUTER_ICE_BLUE),
        ));

        if flare > 0.0 {
            shapes.push(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(pts[4].x - flare, y_base),
                    egui::pos2(pts[4].x, y_base - flare),
                    egui::pos2(pts[4].x, y_base + 1.5),
                    egui::pos2(pts[4].x - flare, y_base + 1.5),
                ],
                fill,
                egui::Stroke::NONE,
            ));
            shapes.push(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(pts[3].x, y_base - flare),
                    egui::pos2(pts[3].x + flare, y_base),
                    egui::pos2(pts[3].x + flare, y_base + 1.5),
                    egui::pos2(pts[3].x, y_base + 1.5),
                ],
                fill,
                egui::Stroke::NONE,
            ));
        }
        let step_contour = vec![
            egui::pos2(pts[4].x - flare, y_base),
            egui::pos2(pts[4].x, y_base - flare),
            pts[5],
            pts[0],
            pts[1],
            pts[2],
            egui::pos2(pts[3].x, y_base - flare),
            egui::pos2(pts[3].x + flare, y_base),
        ];
        shapes.push(egui::Shape::line(
            step_contour,
            egui::Stroke::new(1.35, main_col),
        ));
        shapes.push(egui::Shape::line_segment(
            [pts[0], pts[1]],
            egui::Stroke::new(2.2, main_col),
        ));
        painter.set(bg_idx, egui::Shape::Vec(shapes));
    } else {
        painter.set(
            bg_idx,
            egui::Shape::Vec(vec![
                egui::Shape::convex_polygon(pts.to_vec(), fill, egui::Stroke::NONE),
                egui::Shape::line(
                    open_bottom,
                    egui::Stroke::new(1.0, stroke_override.unwrap_or(c.line_control)),
                ),
            ]),
        );
    }
}

/// Populates a pre-allocated background `ShapeIdx` slot with the steel-slate active-tab
/// backing for the right-panel tab strip so crisp white label text stays strictly in front.
pub fn paint_right_tab_accent_slot(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    btn_rect: egui::Rect,
) {
    let r = btn_rect.expand2(egui::vec2(3.5, 2.0));
    let shapes = vec![
        egui::Shape::rect_filled(r, 0.0, super::SLATE_HEADER_BG),
        egui::Shape::line_segment(
            [
                egui::pos2(r.left(), r.top()),
                egui::pos2(r.right(), r.top()),
            ],
            egui::Stroke::new(2.0, super::SLATE_CYAN_ACCENT),
        ),
        egui::Shape::rect_filled(
            egui::Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 2.5, r.bottom())),
            0.0,
            super::SLATE_CYAN_ACCENT,
        ),
        egui::Shape::rect_filled(
            egui::Rect::from_center_size(
                egui::pos2(r.right() - 3.0, r.top() + 3.0),
                egui::vec2(2.6, 2.6),
            ),
            0.0,
            super::AMBER_ACCENT,
        ),
    ];
    painter.set(slot, egui::Shape::Vec(shapes));
}

/// Paints a subtle bottom rail tick under an inactive right-panel tab.
pub fn paint_right_tab_inactive_tick(painter: &egui::Painter, btn_rect: egui::Rect) {
    let y = btn_rect.bottom() + 1.5;
    painter.rect_filled(
        egui::Rect::from_center_size(egui::pos2(btn_rect.center().x, y), egui::vec2(3.0, 2.0)),
        0.0,
        super::BORDER_STEEL_CYAN,
    );
}
