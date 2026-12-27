pub mod context;
pub mod modals;
pub mod search;
pub mod settings;
pub mod tools;

use eframe::egui;

/// Builds a floating [`egui::Window`] constrained to the full application viewport
/// (`ctx.screen_rect()`) rather than only the remaining `CentralPanel` rect.
pub fn floating_window<'a>(
    ctx: &egui::Context,
    title: impl Into<egui::WidgetText>,
) -> egui::Window<'a> {
    egui::Window::new(title)
        .constrain_to(ctx.screen_rect())
        .collapsible(false)
        .resizable(true)
}

/// Runs `body` inside a floating window while painting the shared **Gilded Bastion Dark**
/// modal backdrop strictly behind content: vertical keep gradient, faint geometric
/// constellation linework, subtle inner hairline, and centered Venetian crimson trapezoid crest.
pub fn with_window_constellation<R>(
    ui: &mut egui::Ui,
    citadel: Option<&crate::ui::theme::ResolvedCitadel>,
    seed: u64,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let slot = citadel.map(|_| ui.painter().add(egui::Shape::Noop));
    let out = body(ui);
    if let (Some(c), Some(slot)) = (citadel, slot) {
        let body_rect = ui.max_rect();
        let mut shapes = Vec::with_capacity(32);

        // 1. Vertical modal gradient fill strictly inside the body rect.
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(body_rect.left_top(), c.keep_modal_grad[0]);
        mesh.colored_vertex(body_rect.right_top(), c.keep_modal_grad[0]);
        mesh.colored_vertex(body_rect.right_bottom(), c.keep_modal_grad[1]);
        mesh.colored_vertex(body_rect.left_bottom(), c.keep_modal_grad[1]);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        shapes.push(egui::Shape::mesh(mesh));

        // 2. Faint sparse-to-dense geometric constellation linework behind controls.
        shapes.extend(crate::ui::theme::constellation_shapes(
            body_rect,
            c.decor_blue_line,
            c.decor_blue_accent,
            c.constellation_opacity * 0.45,
            seed,
            crate::ui::theme::ConstellationGradient::TopLeftToBottomRight,
            22,
        ));

        // 3. Subtle inner concentric wall hairline.
        let inner_rect = body_rect.shrink(1.0);
        if inner_rect.is_positive() {
            shapes.push(egui::Shape::rect_stroke(
                inner_rect,
                0.0,
                egui::Stroke::new(c.inner_border_px, c.line_inner_wall),
            ));
        }

        // 4. Centered Venetian crimson trapezoid crest along the top edge of the modal body.
        if c.modal_crest_width_px > 0.0 && c.modal_crest_height_px > 0.0 {
            let h = (c.modal_crest_height_px + 1.0).min(body_rect.height() * 0.1);
            let top_w = c.modal_crest_width_px.min(body_rect.width() * 0.6);
            let bevel = h.min(top_w * 0.15);
            let cx = body_rect.center().x;
            let top_y = body_rect.top();
            let bot_y = top_y + h;
            let crest = vec![
                egui::pos2(cx - top_w * 0.5, top_y),
                egui::pos2(cx + top_w * 0.5, top_y),
                egui::pos2(cx + top_w * 0.5 - bevel, bot_y),
                egui::pos2(cx - top_w * 0.5 + bevel, bot_y),
            ];
            shapes.push(egui::Shape::convex_polygon(
                crest,
                c.accent_crimson,
                egui::Stroke::NONE,
            ));
        }

        ui.painter().set(slot, egui::Shape::Vec(shapes));
    }
    out
}
