//! **Gilded Bastion Dark** panel, concentric moat wall, tab chip, and file-row painters.

use super::{
    DecorSlot, ResolvedCitadel, ThemeAssets, chamfered_points, lerp_color, paint_vertical_gradient,
    top_chamfered_points_asym,
};
use eframe::egui;

/// Returns the uniform inset from `outer_rect` to the inner 90-degree square boundary
/// inside [`paint_concentric_moat_frame`].
#[inline]
pub fn concentric_inner_inset(c: &ResolvedCitadel) -> f32 {
    c.outer_border_px + c.moat_trench_px
}

/// Shared muted dark slate-blue/gold stroke tone used for the inner 90-degree boundary,
/// active interlocking tab contour, and horizontal tab baseline.
#[inline]
pub fn bastion_inner_gold(c: &ResolvedCitadel) -> egui::Color32 {
    if c.is_dark {
        let slate_blue = lerp_color(c.line_inner_wall, c.decor_blue_line, 0.70);
        lerp_color(slate_blue, c.line_gold_primary, 0.26)
    } else {
        c.line_inner_wall
    }
}

/// Builds the selected file row wash with an antique-gold border (Dark) or ice-cyan wash
/// with tech amber-gold edge (Light / **Alabaster Citadel**).
pub fn active_file_row_shape(rect: egui::Rect, c: &ResolvedCitadel) -> egui::Shape {
    let (left_col, right_col, border_col, edge_col) = if c.is_dark {
        let gold = c.line_gold_primary;
        (
            egui::Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 46),
            egui::Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 10),
            egui::Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 145),
            c.line_gold_bright,
        )
    } else {
        let fill = c.decor_blue_fill;
        (
            egui::Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 230),
            egui::Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 90),
            c.line_gold_primary,
            c.accent_warm,
        )
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), left_col);
    mesh.colored_vertex(rect.right_top(), right_col);
    mesh.colored_vertex(rect.right_bottom(), right_col);
    mesh.colored_vertex(rect.left_bottom(), left_col);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    egui::Shape::Vec(vec![
        egui::Shape::mesh(mesh),
        egui::Shape::rect_stroke(rect, 0.0, egui::Stroke::new(1.0, border_col)),
        egui::Shape::line_segment(
            [rect.left_top(), rect.left_bottom()],
            egui::Stroke::new(2.0, edge_col),
        ),
    ])
}

/// Paints a straight horizontal or vertical hairline strip whose color ramps from
/// `corner_col` at both ends to `mid_col` within `corner_len` pixels of each corner.
fn paint_corner_gradient_rect(
    painter: &egui::Painter,
    rect: egui::Rect,
    width: f32,
    mid_col: egui::Color32,
    corner_col: egui::Color32,
    corner_len: f32,
) {
    let hw = (width * 0.5).max(0.5);
    let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    let mut mesh = egui::Mesh::default();

    let mut push_h = |y: f32| {
        let cl = corner_len.min((r - l) * 0.45).max(0.0);
        let xs = [
            (l - hw, corner_col),
            (l + cl, mid_col),
            (r - cl, mid_col),
            (r + hw, corner_col),
        ];
        let base = mesh.vertices.len() as u32;
        for (x, col) in xs {
            mesh.colored_vertex(egui::pos2(x, y - hw), col);
            mesh.colored_vertex(egui::pos2(x, y + hw), col);
        }
        for i in 0..3u32 {
            let v = base + i * 2;
            mesh.add_triangle(v, v + 2, v + 3);
            mesh.add_triangle(v, v + 3, v + 1);
        }
    };
    push_h(t);
    push_h(b);

    let mut push_v = |x: f32| {
        let ty = t + hw;
        let by = b - hw;
        if by <= ty {
            return;
        }
        let cl = corner_len.min((by - ty) * 0.45).max(0.0);
        let ys = [
            (ty, corner_col),
            (ty + cl, mid_col),
            (by - cl, mid_col),
            (by, corner_col),
        ];
        let base = mesh.vertices.len() as u32;
        for (y, col) in ys {
            mesh.colored_vertex(egui::pos2(x - hw, y), col);
            mesh.colored_vertex(egui::pos2(x + hw, y), col);
        }
        for i in 0..3u32 {
            let v = base + i * 2;
            mesh.add_triangle(v, v + 2, v + 3);
            mesh.add_triangle(v, v + 3, v + 1);
        }
    };
    push_v(l);
    push_v(r);
    painter.add(egui::Shape::mesh(mesh));
}

/// Paints the continuous two-line concentric bastion frame around a core pane:
/// 1. Inner boundary with sharp 90-degree square corners fading from muted slate-blue
///    along the straight runs to luminous light gold near each corner.
/// 2. Main outer golden boundary with 45-degree chamfered corners drawn directly on top,
///    intersecting the protruding inner 90-degree corners cleanly.
pub fn paint_concentric_moat_frame(
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
    outer_cut: f32,
) {
    let outer_rect = rect.shrink(0.5);
    let inner_inset = concentric_inner_inset(c);
    let inner_rect = outer_rect.shrink(inner_inset);
    let outer_w = (c.outer_border_px + 0.35).max(1.25);
    // Widen the outer chamfer proportionally to `inner_inset` so each inner 90° corner
    // extends cleanly past the diagonal intersection even with a wider moat trench.
    let eff_cut = if outer_cut >= 3.0 {
        (outer_cut + inner_inset * 1.6).min(outer_rect.width().min(outer_rect.height()) * 0.45)
    } else {
        outer_cut
    };
    let outer_pts = chamfered_points(outer_rect, eff_cut);

    if inner_rect.is_positive() {
        let mid_col = bastion_inner_gold(c);
        let corner_gold = if c.is_dark {
            lerp_color(c.line_gold_primary, c.line_gold_bright, 0.45)
        } else {
            c.accent_warm
        };
        let corner_len = (inner_rect.width().min(inner_rect.height()) * 0.12).clamp(24.0, 56.0);
        paint_corner_gradient_rect(
            painter,
            inner_rect,
            c.inner_border_px,
            mid_col,
            corner_gold,
            corner_len,
        );
    }

    painter.add(egui::Shape::closed_line(
        outer_pts.to_vec(),
        egui::Stroke::new(outer_w, c.line_gold_primary),
    ));
}

/// Paints the background gradient, constellation PNG, and outer border/moat frame for a side panel.
pub fn paint_panel_backdrop(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
    concentric_frame: bool,
) {
    if concentric_frame {
        paint_vertical_gradient(painter, rect, c.citadel_grad[0], c.citadel_grad[1]);
        ThemeAssets::get_for(ctx, c.is_dark).draw_decor(
            painter,
            rect,
            DecorSlot::PaneBg,
            c.constellation_opacity * 0.35,
        );
        paint_concentric_moat_frame(painter, rect, c, c.chamfer_pane_px);
    } else {
        paint_vertical_gradient(painter, rect, c.sidebar_grad[0], c.sidebar_grad[1]);
        ThemeAssets::get_for(ctx, c.is_dark).draw_decor(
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

/// Draws the horizontal baseline connecting interlocking panel tabs flush to the inner square wall.
pub fn paint_panel_tab_baseline(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    visual_rect: egui::Rect,
    y: f32,
    c: &ResolvedCitadel,
) {
    let inner_rect = visual_rect.shrink(0.5 + concentric_inner_inset(c));
    painter.set(
        slot,
        egui::Shape::line_segment(
            [
                egui::pos2(inner_rect.left(), y),
                egui::pos2(inner_rect.right(), y),
            ],
            egui::Stroke::new(1.0, bastion_inner_gold(c)),
        ),
    );
}

/// Background fill for the code editor section below the tab baseline:
/// - **Gilded Bastion Dark:** recessed `input_bg` (`#0D0C13`).
/// - **Alabaster Citadel:** recessed subtle blush-white (`#FCF6F9`).
#[inline]
pub fn editor_surface_bg(c: &ResolvedCitadel) -> egui::Color32 {
    if c.is_dark {
        c.input_bg
    } else {
        egui::Color32::from_rgb(0xFC, 0xF6, 0xF9)
    }
}

/// Active cursor-line band inside code editors:
/// - **Gilded Bastion Dark:** soft lifted slate (`lerp_color(input_bg, line_inner_wall, 0.42)`).
/// - **Alabaster Citadel:** soft blush-pink (`#F4E3EC`), clearly distinct from `#FCF6F9` and blue selection.
#[inline]
pub fn editor_active_line_bg(c: &ResolvedCitadel) -> egui::Color32 {
    if c.is_dark {
        lerp_color(c.input_bg, c.line_inner_wall, 0.42)
    } else {
        egui::Color32::from_rgb(0xF4, 0xE3, 0xEC)
    }
}

/// Brightened (Dark) or darkened (Light) line-number color for the active cursor line.
#[inline]
pub fn editor_active_gutter_color(c: &ResolvedCitadel) -> egui::Color32 {
    if c.is_dark {
        lerp_color(c.text_muted, c.text_primary, 0.55)
    } else {
        lerp_color(c.text_secondary, c.text_primary, 0.55)
    }
}

/// Paints the central pane vertical gradient (`citadel_grad`) across the whole pane,
/// keeping the top tab bar aligned with General Panel's header surface.
pub fn paint_central_backdrop(
    _ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
) {
    paint_vertical_gradient(painter, rect, c.citadel_grad[0], c.citadel_grad[1]);
}

/// Paints the recessed editor section below the tab baseline with the ultra-faint
/// `PaneBg` decorative overlay layered subtly above it.
pub fn paint_editor_surface_backdrop(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
) {
    painter.rect_filled(rect, 0.0, editor_surface_bg(c));
    ThemeAssets::get_for(ctx, c.is_dark).draw_decor(
        painter,
        rect,
        DecorSlot::PaneBg,
        c.constellation_opacity * 0.30,
    );
}

/// Draws the horizontal baseline beneath Central's editor tab bar flush to the inner square wall.
pub fn paint_central_tab_bar_baseline(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    bar_rect: egui::Rect,
    y: f32,
    c: &ResolvedCitadel,
) {
    let left_x = bar_rect.left() - 5.0 - 0.5;
    let right_x = bar_rect.right() + 4.0 + 0.5;
    painter.set(
        slot,
        egui::Shape::line_segment(
            [egui::pos2(left_x, y), egui::pos2(right_x, y)],
            egui::Stroke::new(1.0, bastion_inner_gold(c)),
        ),
    );
}

/// Populates `bg_idx` with the asymmetric open-bottom interlocking bastion tab chip shape.
pub fn paint_interlocking_tab(
    painter: &egui::Painter,
    bg_idx: egui::layers::ShapeIdx,
    rect: egui::Rect,
    is_active: bool,
    stroke_override: Option<egui::Color32>,
    c: &ResolvedCitadel,
) {
    // Match the editor pane surface so the open-bottom active tab flows seamlessly downward.
    let fill = if is_active {
        c.citadel_grad[0]
    } else {
        c.sidebar_grad[1]
    };
    let inner_gold = bastion_inner_gold(c);
    let tab_top_edge = if c.is_dark {
        lerp_color(inner_gold, c.line_gold_primary, 0.45)
    } else {
        c.line_gold_bright
    };
    let stroke_col = stroke_override.unwrap_or(if is_active {
        inner_gold
    } else {
        c.line_control
    });
    // Deeper 45° top-left chamfer echoes the outer pane corner without crowding the junction.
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
        let mut shapes = vec![egui::Shape::convex_polygon(
            fill_pts.to_vec(),
            fill,
            egui::Stroke::NONE,
        )];
        // Split flare skirts into convex quads so `egui` never triangulates a concave outline.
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
            egui::Stroke::new(1.0, stroke_col),
        ));
        shapes.push(egui::Shape::line_segment(
            [pts[0], pts[1]],
            egui::Stroke::new(1.5, stroke_override.unwrap_or(tab_top_edge)),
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

/// Paints the blended antique-gold (Dark) or electric-cyan (Light) top accent bar above the
/// active frameless right-panel tab.
pub fn paint_right_tab_accent(painter: &egui::Painter, btn_rect: egui::Rect, c: &ResolvedCitadel) {
    let r = btn_rect.expand2(egui::vec2(2.0, 1.0));
    let tab_top_edge = if c.is_dark {
        lerp_color(c.sidebar_grad[0], c.line_gold_primary, 0.45)
    } else {
        c.line_gold_bright
    };
    painter.line_segment(
        [
            egui::pos2(r.left(), r.top()),
            egui::pos2(r.right(), r.top()),
        ],
        egui::Stroke::new(2.0, tab_top_edge),
    );
}
