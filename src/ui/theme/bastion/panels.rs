//! **Gilded Bastion Dark** panel, concentric moat wall, tab chip, and file-row painters.

use crate::ui::theme::{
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
    let slate_blue = lerp_color(c.line_inner_wall, c.decor_blue_line, 0.70);
    lerp_color(slate_blue, c.line_gold_primary, 0.26)
}

/// Builds the selected file row wash with an antique-gold border and bright gold left edge.
pub fn active_file_row_shape(rect: egui::Rect, c: &ResolvedCitadel) -> egui::Shape {
    let gold = c.line_gold_primary;
    let left_col = egui::Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 46);
    let right_col = egui::Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 10);
    let border_col = egui::Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 145);
    let edge_col = c.line_gold_bright;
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

/// Appends points along a quadratic Bezier curve from `p0` to `p2` via `p1`.
fn push_quad_bezier(
    out: &mut Vec<egui::Pos2>,
    p0: egui::Pos2,
    p1: egui::Pos2,
    p2: egui::Pos2,
    steps: usize,
    skip_first: bool,
) {
    let start = usize::from(skip_first);
    for i in start..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        out.push(egui::pos2(
            u * u * p0.x + 2.0 * u * t * p1.x + t * t * p2.x,
            u * u * p0.y + 2.0 * u * t * p1.y + t * t * p2.y,
        ));
    }
}

/// Builds a strictly convex pointed Gothic lancet arch rising from `base_y`.
fn gothic_lancet_arch_pts(
    cx: f32,
    base_y: f32,
    half_w: f32,
    height: f32,
    steps: usize,
) -> Vec<egui::Pos2> {
    let mut pts = Vec::with_capacity(steps * 2 + 1);
    push_quad_bezier(
        &mut pts,
        egui::pos2(cx - half_w, base_y),
        egui::pos2(cx - half_w * 0.82, base_y - height * 0.72),
        egui::pos2(cx, base_y - height),
        steps,
        false,
    );
    push_quad_bezier(
        &mut pts,
        egui::pos2(cx, base_y - height),
        egui::pos2(cx + half_w * 0.82, base_y - height * 0.72),
        egui::pos2(cx + half_w, base_y),
        steps,
        true,
    );
    pts
}

/// Appends a crisp 4-point star (`✦`) polygon centered at `center`.
fn push_star4(
    shapes: &mut Vec<egui::Shape>,
    center: egui::Pos2,
    outer_r: f32,
    inner_r: f32,
    color: egui::Color32,
) {
    let mut pts = Vec::with_capacity(8);
    for k in 0..8 {
        let ang = (k as f32) * std::f32::consts::FRAC_PI_4;
        let r = if k % 2 == 0 { outer_r } else { inner_r };
        pts.push(egui::pos2(
            center.x + ang.cos() * r,
            center.y + ang.sin() * r,
        ));
    }
    shapes.push(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
}

/// Appends a diamond lozenge polygon with optional fill and stroke.
fn push_diamond(
    shapes: &mut Vec<egui::Shape>,
    center: egui::Pos2,
    rx: f32,
    ry: f32,
    fill: egui::Color32,
    stroke: egui::Stroke,
) {
    let pts = vec![
        egui::pos2(center.x, center.y - ry),
        egui::pos2(center.x + rx, center.y),
        egui::pos2(center.x, center.y + ry),
        egui::pos2(center.x - rx, center.y),
    ];
    shapes.push(egui::Shape::convex_polygon(pts, fill, stroke));
}

/// Appends compact mid-left, mid-right, and mid-bottom Gothic lancet buds hugging the outer
/// frame (`3.6px` side depth stays inside the `4.5px` concentric moat gap).
fn push_perimeter_lancet_buds(
    shapes: &mut Vec<egui::Shape>,
    outer_rect: egui::Rect,
    c: &ResolvedCitadel,
) {
    let gold = c.line_gold_primary;
    let bright = c.line_gold_bright;
    let crimson = c.button_primary_grad[0];

    if outer_rect.width() >= 160.0 {
        let mx = outer_rect.center().x;
        let by = outer_rect.bottom();
        let arch = gothic_lancet_arch_pts(mx, by, 16.0, 7.2, 12);
        shapes.push(egui::Shape::convex_polygon(
            arch.clone(),
            c.moat_bg,
            egui::Stroke::NONE,
        ));
        shapes.push(egui::Shape::line(arch, egui::Stroke::new(0.95, bright)));
        push_diamond(
            shapes,
            egui::pos2(mx, by - 3.0),
            2.5,
            2.4,
            crimson,
            egui::Stroke::new(0.65, bright),
        );
        push_star4(shapes, egui::pos2(mx - 21.0, by - 0.7), 2.2, 0.75, gold);
        push_star4(shapes, egui::pos2(mx + 21.0, by - 0.7), 2.2, 0.75, gold);
    }

    if outer_rect.height() >= 140.0 {
        let my = outer_rect.center().y;
        let side_depth = 3.6;
        for (rx, sign) in [(outer_rect.left(), 1.0_f32), (outer_rect.right(), -1.0_f32)] {
            let mut bud = Vec::with_capacity(21);
            push_quad_bezier(
                &mut bud,
                egui::pos2(rx, my - 15.0),
                egui::pos2(rx + sign * side_depth * 0.78, my - 5.0),
                egui::pos2(rx + sign * side_depth, my),
                10,
                false,
            );
            push_quad_bezier(
                &mut bud,
                egui::pos2(rx + sign * side_depth, my),
                egui::pos2(rx + sign * side_depth * 0.78, my + 5.0),
                egui::pos2(rx, my + 15.0),
                10,
                true,
            );
            shapes.push(egui::Shape::line(bud, egui::Stroke::new(0.9, gold)));
            push_star4(shapes, egui::pos2(rx + sign * 0.8, my), 3.2, 0.95, bright);
        }
    }
}

/// Appends the **Gilded Bastion Dark** tab-bar line decoration along `y`:
/// 1. Right-of-tab shoulder rail with 3 parallel downward-right (`\\`) curves.
/// 2. Far-right low Gothic lancet peak (`11.5px`) with 3 parallel `//` left and `\\` right
///    curves cradling a Venetian crimson diamond and spire star.
///
/// Automatically hides the shoulder rail or peak when open tabs leave insufficient space.
fn push_lancet_tab_bar_decor(
    shapes: &mut Vec<egui::Shape>,
    right_x: f32,
    y: f32,
    tab_end_x: f32,
    c: &ResolvedCitadel,
) {
    let gold = c.line_gold_primary;
    let bright = c.line_gold_bright;
    let dim = c.line_gold_dim;
    let blue = c.decor_blue_line;
    let crimson_top = c.button_primary_grad[0];
    let crimson_bot = c.button_primary_grad[1];

    let cx = right_x - 44.0;
    let draw_peak = cx - 56.0 > tab_end_x + 8.0;
    let sx = tab_end_x + 2.5;
    let draw_rail = draw_peak && (cx - 56.0 > sx + 70.0);

    let bez = |p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), steps: usize| -> Vec<egui::Pos2> {
        let mut pts = Vec::with_capacity(steps + 1);
        push_quad_bezier(
            &mut pts,
            egui::pos2(p0.0, p0.1),
            egui::pos2(p1.0, p1.1),
            egui::pos2(p2.0, p2.1),
            steps,
            false,
        );
        pts
    };

    if draw_rail {
        shapes.push(egui::Shape::line(
            bez(
                (sx, y - 12.0),
                (sx + 9.0, y - 11.2),
                (sx + 18.0, y - 3.6),
                14,
            ),
            egui::Stroke::new(0.95, gold),
        ));
        shapes.push(egui::Shape::line(
            bez((sx, y - 8.8), (sx + 7.2, y - 8.1), (sx + 14.5, y - 1.8), 14),
            egui::Stroke::new(0.82, dim),
        ));
        shapes.push(egui::Shape::line(
            bez((sx, y - 5.6), (sx + 5.0, y - 5.1), (sx + 10.2, y - 0.8), 12),
            egui::Stroke::new(0.75, blue),
        ));
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(sx + 18.0, y - 3.6),
                egui::pos2(sx + 58.0, y - 3.6),
            ],
            egui::Stroke::new(0.82, dim),
        ));
        push_star4(shapes, egui::pos2(sx + 63.0, y - 3.6), 3.4, 1.0, bright);
    }

    if draw_peak {
        // Left flank: 3 parallel curves sweeping up-right (`//`).
        shapes.push(egui::Shape::line(
            bez(
                (cx - 56.0, y),
                (cx - 28.0, y - 0.6),
                (cx - 13.5, y - 8.6),
                14,
            ),
            egui::Stroke::new(0.95, gold),
        ));
        shapes.push(egui::Shape::line(
            bez(
                (cx - 46.0, y),
                (cx - 24.0, y - 0.5),
                (cx - 13.5, y - 5.6),
                14,
            ),
            egui::Stroke::new(0.82, dim),
        ));
        shapes.push(egui::Shape::line(
            bez(
                (cx - 36.0, y),
                (cx - 20.0, y - 0.4),
                (cx - 13.5, y - 2.9),
                12,
            ),
            egui::Stroke::new(0.75, blue),
        ));

        // Right flank: 3 parallel curves sweeping down-right (`\\`).
        shapes.push(egui::Shape::line(
            bez(
                (cx + 13.5, y - 8.6),
                (cx + 26.0, y - 0.6),
                (cx + 41.0, y),
                14,
            ),
            egui::Stroke::new(0.95, gold),
        ));
        shapes.push(egui::Shape::line(
            bez(
                (cx + 13.5, y - 5.6),
                (cx + 23.0, y - 0.5),
                (cx + 35.0, y),
                14,
            ),
            egui::Stroke::new(0.82, dim),
        ));
        shapes.push(egui::Shape::line(
            bez(
                (cx + 13.5, y - 2.9),
                (cx + 19.0, y - 0.4),
                (cx + 28.0, y),
                12,
            ),
            egui::Stroke::new(0.75, blue),
        ));

        // Low-profile Gothic pointed arch cradling a Venetian crimson diamond + spire star.
        let outer_arch = gothic_lancet_arch_pts(cx, y, 14.5, 11.5, 14);
        shapes.push(egui::Shape::convex_polygon(
            outer_arch.clone(),
            c.citadel_grad[0],
            egui::Stroke::NONE,
        ));
        shapes.push(egui::Shape::line(outer_arch, egui::Stroke::new(0.95, gold)));

        let inner_arch = gothic_lancet_arch_pts(cx, y, 9.5, 8.0, 12);
        shapes.push(egui::Shape::convex_polygon(
            inner_arch.clone(),
            crimson_bot,
            egui::Stroke::NONE,
        ));
        shapes.push(egui::Shape::line(
            inner_arch,
            egui::Stroke::new(0.75, bright),
        ));

        push_diamond(
            shapes,
            egui::pos2(cx, y - 4.0),
            3.0,
            3.8,
            crimson_top,
            egui::Stroke::new(0.65, bright),
        );
        push_star4(shapes, egui::pos2(cx, y - 12.6), 3.3, 0.95, bright);
    }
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
    if !outer_rect.is_positive() {
        return;
    }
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
        let corner_gold = lerp_color(c.line_gold_primary, c.line_gold_bright, 0.45);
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

    let mut buds = Vec::new();
    push_perimeter_lancet_buds(&mut buds, outer_rect, c);
    if !buds.is_empty() {
        painter.add(egui::Shape::Vec(buds));
    }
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
        ThemeAssets::get_for(ctx, c.is_dark).draw_pane_backdrop(
            painter,
            rect,
            c.constellation_opacity * 0.25,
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

/// Draws the horizontal baseline connecting interlocking panel tabs flush to the inner square wall,
/// layered with the Gothic shoulder rail and low far-right lancet peak when space allows.
pub fn paint_panel_tab_baseline(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    visual_rect: egui::Rect,
    y: f32,
    tab_end_x: f32,
    c: &ResolvedCitadel,
) {
    let inner_rect = visual_rect.shrink(0.5 + concentric_inner_inset(c));
    let mut shapes = vec![egui::Shape::line_segment(
        [
            egui::pos2(inner_rect.left(), y),
            egui::pos2(inner_rect.right(), y),
        ],
        egui::Stroke::new(1.0, bastion_inner_gold(c)),
    )];
    push_lancet_tab_bar_decor(&mut shapes, inner_rect.right(), y, tab_end_x, c);
    painter.set(slot, egui::Shape::Vec(shapes));
}

/// Recessed background fill for the code editor section below the tab baseline (`#0D0C13`).
#[inline]
pub fn editor_surface_bg(c: &ResolvedCitadel) -> egui::Color32 {
    c.input_bg
}

/// Active cursor-line band inside code editors (`lerp_color(input_bg, line_inner_wall, 0.42)`).
#[inline]
pub fn editor_active_line_bg(c: &ResolvedCitadel) -> egui::Color32 {
    lerp_color(c.input_bg, c.line_inner_wall, 0.42)
}

/// Brightened line-number color for the active cursor line.
#[inline]
pub fn editor_active_gutter_color(c: &ResolvedCitadel) -> egui::Color32 {
    lerp_color(c.text_muted, c.text_primary, 0.55)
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
/// `PaneBgLeft` / `PaneBgRight` decorative overlays layered subtly above it.
pub fn paint_editor_surface_backdrop(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
) {
    painter.rect_filled(rect, 0.0, editor_surface_bg(c));
    ThemeAssets::get_for(ctx, c.is_dark).draw_pane_backdrop(
        painter,
        rect,
        c.constellation_opacity * 0.22,
        c.constellation_opacity * 0.30,
    );
}

/// Draws the horizontal baseline beneath Central's editor tab bar flush to the inner square wall,
/// layered with the Gothic shoulder rail and low far-right lancet peak when space allows.
pub fn paint_central_tab_bar_baseline(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    bar_rect: egui::Rect,
    y: f32,
    tab_end_x: f32,
    c: &ResolvedCitadel,
) {
    let left_x = bar_rect.left() - 5.0 - 0.5;
    let right_x = bar_rect.right() + 4.0 + 0.5;
    let mut shapes = vec![egui::Shape::line_segment(
        [egui::pos2(left_x, y), egui::pos2(right_x, y)],
        egui::Stroke::new(1.0, bastion_inner_gold(c)),
    )];
    push_lancet_tab_bar_decor(&mut shapes, right_x, y, tab_end_x, c);
    painter.set(slot, egui::Shape::Vec(shapes));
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
    let tab_top_edge = lerp_color(inner_gold, c.line_gold_primary, 0.45);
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
                egui::Shape::line(
                    open_bottom,
                    egui::Stroke::new(1.0, stroke_override.unwrap_or(c.line_control)),
                ),
            ]),
        );
    }
}

/// Paints the blended antique-gold top accent bar above the active frameless right-panel tab.
pub fn paint_right_tab_accent(painter: &egui::Painter, btn_rect: egui::Rect, c: &ResolvedCitadel) {
    let r = btn_rect.expand2(egui::vec2(2.0, 1.0));
    let tab_top_edge = lerp_color(c.sidebar_grad[0], c.line_gold_primary, 0.45);
    painter.line_segment(
        [
            egui::pos2(r.left(), r.top()),
            egui::pos2(r.right(), r.top()),
        ],
        egui::Stroke::new(2.0, tab_top_edge),
    );
}
