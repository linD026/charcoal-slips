//! **Gilded Bastion Dark** shared floating-window backdrop and modal section-tab baseline.

use super::{ConstellationSlot, ResolvedCitadel, ThemeAssets};
use eframe::egui;

/// Runs `body` inside a floating window while painting the shared **Gilded Bastion Dark**
/// modal backdrop strictly behind content: vertical keep gradient, embedded constellation
/// PNG, subtle inner hairline, and centered Venetian crimson trapezoid crest PNG.
pub fn with_window_backdrop<R>(
    ui: &mut egui::Ui,
    citadel: Option<&ResolvedCitadel>,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let slot = citadel.map(|_| ui.painter().add(egui::Shape::Noop));
    let out = body(ui);
    if let (Some(c), Some(slot)) = (citadel, slot) {
        // `egui::Window`'s `Resize` sets `ui.max_rect()` to `default_size` even when the rendered
        // frame shrinks tightly around content; use `ui.min_rect()` so the gradient, hairline,
        // and bottom constellation PNG never extend past the window border.
        let body_rect = ui.min_rect();
        let assets = ThemeAssets::get(ui.ctx());
        let mut shapes = Vec::with_capacity(4);

        // 1. Vertical modal gradient fill strictly inside the body rect.
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(body_rect.left_top(), c.keep_modal_grad[0]);
        mesh.colored_vertex(body_rect.right_top(), c.keep_modal_grad[0]);
        mesh.colored_vertex(body_rect.right_bottom(), c.keep_modal_grad[1]);
        mesh.colored_vertex(body_rect.left_bottom(), c.keep_modal_grad[1]);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        shapes.push(egui::Shape::mesh(mesh));

        // 2. Faint sparse-to-dense constellation PNG behind controls.
        if let Some(constellation) = assets.constellation_shape(
            body_rect,
            ConstellationSlot::Modal,
            c.constellation_opacity * 0.45,
        ) {
            shapes.push(constellation);
        }

        // 3. Subtle inner concentric wall hairline.
        let inner_rect = body_rect.shrink(1.0);
        if inner_rect.is_positive() {
            shapes.push(egui::Shape::rect_stroke(
                inner_rect,
                0.0,
                egui::Stroke::new(c.inner_border_px, c.line_inner_wall),
            ));
        }

        // 4. Centered Venetian crimson trapezoid crest PNG along the top edge of the modal body.
        if let Some(crest) =
            assets.modal_crest_shape(body_rect, c.modal_crest_width_px, c.modal_crest_height_px)
        {
            shapes.push(crest);
        }

        ui.painter().set(slot, egui::Shape::Vec(shapes));
    }
    out
}

/// Draws the dark-gold baseline sitting behind top-chamfered modal section tabs (e.g. `Settings`).
pub fn paint_modal_tab_baseline(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    rect: egui::Rect,
    y: f32,
    c: &ResolvedCitadel,
) {
    painter.set(
        slot,
        egui::Shape::line_segment(
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
            egui::Stroke::new(1.0, c.line_gold_dim),
        ),
    );
}
