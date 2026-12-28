//! **Alabaster Citadel** light-mode panel frames, solid cyan interlocking tabs,
//! and editor surface helpers.

use super::{CYAN_VIVID, EDITOR_ACTIVE_LINE, EDITOR_BG, INACTIVE_TAB_BG, OUTER_ICE_BLUE};
use crate::ui::theme::bastion::{
    DecorSlot, ResolvedCitadel, ThemeAssets, chamfered_points, lerp_color, paint_vertical_gradient,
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

/// Paints the crisp dual-line cyan/ice-blue frame around Central Editor and General Panel:
/// 1. Inner 90-degree square boundary in solid vivid cyan (`#00B8F5`), free of amber corners.
/// 2. Lighter ice-blue 45-degree chamfered outer rim drawn cleanly around it.
pub fn paint_concentric_moat_frame(
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
    outer_cut: f32,
) {
    let outer_rect = rect.shrink(0.5);
    let inner_inset = c.outer_border_px + c.moat_trench_px;
    let inner_rect = outer_rect.shrink(inner_inset);
    let eff_cut = if outer_cut >= 3.0 {
        (outer_cut + inner_inset * 1.6).min(outer_rect.width().min(outer_rect.height()) * 0.45)
    } else {
        outer_cut
    };
    let outer_pts = chamfered_points(outer_rect, eff_cut);

    if inner_rect.is_positive() {
        painter.rect_stroke(
            inner_rect,
            0.0,
            egui::Stroke::new(c.inner_border_px.max(1.15), CYAN_VIVID),
        );
    }

    painter.add(egui::Shape::closed_line(
        outer_pts.to_vec(),
        egui::Stroke::new(c.outer_border_px.max(1.1), OUTER_ICE_BLUE),
    ));
}

/// Paints the panel gradient, decorative overlay, and frame for a Light-mode side panel.
pub fn paint_panel_backdrop(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
    concentric_frame: bool,
) {
    if concentric_frame {
        paint_vertical_gradient(painter, rect, c.citadel_grad[0], c.citadel_grad[1]);
        ThemeAssets::get_for(ctx, false).draw_decor(
            painter,
            rect,
            DecorSlot::PaneBg,
            c.constellation_opacity * 0.35,
        );
        paint_concentric_moat_frame(painter, rect, c, c.chamfer_pane_px);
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

/// Draws the solid vivid cyan horizontal baseline connecting panel tabs flush to the inner wall.
pub fn paint_panel_tab_baseline(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    visual_rect: egui::Rect,
    y: f32,
    c: &ResolvedCitadel,
) {
    let inner_rect = visual_rect.shrink(0.5 + c.outer_border_px + c.moat_trench_px);
    painter.set(
        slot,
        egui::Shape::line_segment(
            [
                egui::pos2(inner_rect.left(), y),
                egui::pos2(inner_rect.right(), y),
            ],
            egui::Stroke::new(1.25, CYAN_VIVID),
        ),
    );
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

/// Paints the recessed blush-white editor interior with faint `PaneBg` linework layered above.
pub fn paint_editor_surface_backdrop(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
) {
    painter.rect_filled(rect, 0.0, EDITOR_BG);
    ThemeAssets::get_for(ctx, false).draw_decor(
        painter,
        rect,
        DecorSlot::PaneBg,
        c.constellation_opacity * 0.30,
    );
}

/// Draws the solid vivid cyan baseline beneath Central's editor tab bar flush to the inner wall.
pub fn paint_central_tab_bar_baseline(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    bar_rect: egui::Rect,
    y: f32,
    _c: &ResolvedCitadel,
) {
    let left_x = bar_rect.left() - 5.0 - 0.5;
    let right_x = bar_rect.right() + 4.0 + 0.5;
    painter.set(
        slot,
        egui::Shape::line_segment(
            [egui::pos2(left_x, y), egui::pos2(right_x, y)],
            egui::Stroke::new(1.25, CYAN_VIVID),
        ),
    );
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
        let y_base = rect.bottom() - 0.5;
        let flare = 3.0_f32.min((pts[4].y - pts[5].y - 1.0).max(0.0));
        let fill_rect = egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, y_base + 1.0));
        let fill_pts = top_chamfered_points_asym(fill_rect, left_cut, right_cut);
        let main_col = stroke_override.unwrap_or(CYAN_VIVID);
        let mut shapes = vec![egui::Shape::convex_polygon(
            fill_pts.to_vec(),
            fill,
            egui::Stroke::NONE,
        )];

        // Soft ice-blue outer contour echoing the outer chamfered pane boundary.
        let halo_rect = rect.expand2(egui::vec2(2.5, 2.5));
        let halo_pts = top_chamfered_points_asym(halo_rect, left_cut + 1.0, right_cut + 1.0);
        shapes.push(egui::Shape::line(
            vec![
                egui::pos2(halo_pts[4].x, y_base - 1.5),
                halo_pts[5],
                halo_pts[0],
                halo_pts[1],
                halo_pts[2],
                egui::pos2(halo_pts[3].x, y_base - 1.5),
            ],
            egui::Stroke::new(1.0, OUTER_ICE_BLUE),
        ));

        if flare > 0.0 {
            shapes.push(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(pts[4].x - flare, y_base),
                    egui::pos2(pts[4].x, y_base - flare),
                    egui::pos2(pts[4].x, y_base + 1.0),
                    egui::pos2(pts[4].x - flare, y_base + 1.0),
                ],
                fill,
                egui::Stroke::NONE,
            ));
            shapes.push(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(pts[3].x, y_base - flare),
                    egui::pos2(pts[3].x + flare, y_base),
                    egui::pos2(pts[3].x + flare, y_base + 1.0),
                    egui::pos2(pts[3].x, y_base + 1.0),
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
            egui::Stroke::new(1.85, main_col),
        ));
        painter.set(bg_idx, egui::Shape::Vec(shapes));
    } else {
        painter.set(
            bg_idx,
            egui::Shape::Vec(vec![
                egui::Shape::convex_polygon(pts.to_vec(), fill, egui::Stroke::NONE),
                egui::Shape::line(open_bottom, egui::Stroke::new(1.0, c.line_control)),
            ]),
        );
    }
}

/// Paints the vivid cyan top accent bar above the active frameless right-panel tab.
pub fn paint_right_tab_accent(painter: &egui::Painter, btn_rect: egui::Rect, _c: &ResolvedCitadel) {
    let r = btn_rect.expand2(egui::vec2(2.0, 1.0));
    painter.line_segment(
        [
            egui::pos2(r.left(), r.top()),
            egui::pos2(r.right(), r.top()),
        ],
        egui::Stroke::new(2.0, CYAN_VIVID),
    );
}
