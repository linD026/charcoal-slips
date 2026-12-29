//! Shared procedural chamfer, color interpolation, and gradient mesh helpers
//! reused across theme packs (**Gilded Bastion Dark** and **Alabaster Citadel**).

use eframe::egui;

/// Returns the 8 vertices of a clockwise 45-degree chamfered rectangle clamped to fit `rect`.
pub fn chamfered_points(rect: egui::Rect, cut: f32) -> [egui::Pos2; 8] {
    let max_cut = (rect.width().min(rect.height()) * 0.45).max(0.0);
    let c = cut.clamp(0.0, max_cut);
    let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    [
        egui::pos2(l + c, t),
        egui::pos2(r - c, t),
        egui::pos2(r, t + c),
        egui::pos2(r, b - c),
        egui::pos2(r - c, b),
        egui::pos2(l + c, b),
        egui::pos2(l, b - c),
        egui::pos2(l, t + c),
    ]
}

/// Returns the 6 vertices of a clockwise rectangle with independent 45-degree chamfered
/// top-left and top-right corners and a flat bottom edge.
pub fn top_chamfered_points_asym(
    rect: egui::Rect,
    left_cut: f32,
    right_cut: f32,
) -> [egui::Pos2; 6] {
    let max_w = (rect.width() * 0.45).max(0.0);
    let max_h = (rect.height() * 0.85).max(0.0);
    let lc = left_cut.clamp(0.0, max_w.min(max_h));
    let rc = right_cut.clamp(0.0, max_w.min(max_h));
    let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    [
        egui::pos2(l + lc, t),
        egui::pos2(r - rc, t),
        egui::pos2(r, t + rc),
        egui::pos2(r, b),
        egui::pos2(l, b),
        egui::pos2(l, t + lc),
    ]
}

/// Linearly interpolates between two `Color32` values (`t` clamped to `0.0..=1.0`).
pub fn lerp_color(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| ((x as f32) + ((y as f32) - (x as f32)) * t).round() as u8;
    egui::Color32::from_rgba_premultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

fn bilinear_color(
    tl: egui::Color32,
    tr: egui::Color32,
    bl: egui::Color32,
    br: egui::Color32,
    u: f32,
    v: f32,
) -> egui::Color32 {
    lerp_color(lerp_color(tl, tr, u), lerp_color(bl, br, u), v)
}

/// Builds a filled chamfered polygon `egui::Shape` with smooth bilinear gradient vertex colors
/// and an optional perimeter stroke.
#[allow(clippy::too_many_arguments)]
pub fn chamfered_gradient_shape(
    rect: egui::Rect,
    cut: f32,
    tl: egui::Color32,
    tr: egui::Color32,
    bl: egui::Color32,
    br: egui::Color32,
    stroke: egui::Stroke,
) -> egui::Shape {
    let pts = chamfered_points(rect, cut);
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let mut mesh = egui::Mesh::default();
    let center = rect.center();
    mesh.colored_vertex(center, bilinear_color(tl, tr, bl, br, 0.5, 0.5));
    for p in pts {
        let u = (p.x - rect.left()) / w;
        let v = (p.y - rect.top()) / h;
        mesh.colored_vertex(p, bilinear_color(tl, tr, bl, br, u, v));
    }
    for i in 0u32..8 {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 8);
    }
    let mut shapes = vec![egui::Shape::mesh(mesh)];
    if stroke.width > 0.0 && stroke.color.a() > 0 {
        shapes.push(egui::Shape::closed_line(pts.to_vec(), stroke));
    }
    egui::Shape::Vec(shapes)
}

/// Builds a vertical linear gradient rectangle `egui::Shape`.
pub fn vertical_gradient_shape(
    rect: egui::Rect,
    top: egui::Color32,
    bot: egui::Color32,
) -> egui::Shape {
    if !rect.is_positive() {
        return egui::Shape::Noop;
    }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bot);
    mesh.colored_vertex(rect.left_bottom(), bot);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    egui::Shape::mesh(mesh)
}

/// Paints a vertical linear gradient inside a rectangle using a single `egui::Mesh`.
pub fn paint_vertical_gradient(
    painter: &egui::Painter,
    rect: egui::Rect,
    top: egui::Color32,
    bot: egui::Color32,
) {
    if !rect.is_positive() {
        return;
    }
    painter.add(vertical_gradient_shape(rect, top, bot));
}

/// Paints a symmetrical 3-stop horizontal gradient across `rect` (used for the top ribbon bar).
pub fn paint_horizontal_3stop_gradient(
    painter: &egui::Painter,
    rect: egui::Rect,
    left: egui::Color32,
    mid: egui::Color32,
    right: egui::Color32,
) {
    let cx = rect.center().x;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), left);
    mesh.colored_vertex(egui::pos2(cx, rect.top()), mid);
    mesh.colored_vertex(rect.right_top(), right);
    mesh.colored_vertex(rect.left_bottom(), left);
    mesh.colored_vertex(egui::pos2(cx, rect.bottom()), mid);
    mesh.colored_vertex(rect.right_bottom(), right);
    mesh.add_triangle(0, 1, 4);
    mesh.add_triangle(0, 4, 3);
    mesh.add_triangle(1, 2, 5);
    mesh.add_triangle(1, 5, 4);
    painter.add(egui::Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chamfer_helpers_clamp_on_tiny_rects() {
        let tiny = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(10.0, 8.0));
        let pts = chamfered_points(tiny, 20.0);
        assert!(pts[0].x <= pts[1].x);
        assert!(pts[2].y <= pts[3].y);

        let top_pts = top_chamfered_points_asym(tiny, 20.0, 20.0);
        assert!(top_pts[0].x <= top_pts[1].x);
        assert_eq!(top_pts[3].y, tiny.bottom());
        assert_eq!(top_pts[4].y, tiny.bottom());
    }
}
