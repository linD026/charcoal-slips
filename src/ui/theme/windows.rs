//! **Gilded Bastion Dark** shared floating-window backdrop and modal section-tab baseline.

use super::{DecorSlot, ResolvedCitadel, ThemeAssets, vertical_gradient_shape};
use eframe::egui;

/// Returns the shared translucent card/section frame used inside floating windows so text,
/// controls, and striped grids stay crisp over the full-size modal backdrop artwork.
pub fn modal_section_frame(ui: &egui::Ui, citadel: Option<&ResolvedCitadel>) -> egui::Frame {
    if let Some(c) = citadel {
        let base = c.input_bg;
        let alpha = if c.is_dark { 208 } else { 178 };
        egui::Frame::none()
            .fill(egui::Color32::from_rgba_unmultiplied(
                base.r(),
                base.g(),
                base.b(),
                alpha,
            ))
            .stroke(egui::Stroke::new(1.0, c.line_gold_dim))
            .rounding(4.0)
            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
    } else {
        egui::Frame::group(ui.style())
    }
}

/// Runs `body` inside a floating window while painting the shared **Gilded Bastion Dark**
/// modal backdrop strictly behind content: vertical keep gradient, embedded constellation
/// PNG, subtle inner hairline, and centered Venetian crimson trapezoid crest PNG.
pub fn with_window_backdrop<R>(
    ui: &mut egui::Ui,
    citadel: Option<&ResolvedCitadel>,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let slot = citadel.map(|_| ui.painter().add(egui::Shape::Noop));
    let origin = ui.min_rect();
    if let Some(c) = citadel
        && c.modal_crest_height_px > 0.0
    {
        // Reserve clearance below the top-edge modal crest figure so content never crowds it.
        ui.add_space(c.modal_crest_height_px + 6.0);
    }
    let out = if let Some(c) = citadel {
        let stripe_base = if c.is_dark {
            c.input_bg
        } else {
            c.sidebar_grad[0]
        };
        let stripe_alpha = if c.is_dark { 184 } else { 178 };
        ui.scope(|ui| {
            // Keep striped grid rows consistent with `modal_section_frame` across all popouts.
            ui.visuals_mut().faint_bg_color = egui::Color32::from_rgba_unmultiplied(
                stripe_base.r(),
                stripe_base.g(),
                stripe_base.b(),
                stripe_alpha,
            );
            body(ui)
        })
        .inner
    } else {
        body(ui)
    };
    if let (Some(c), Some(slot)) = (citadel, slot) {
        // `egui::Window`'s `Resize` sets `ui.max_rect()` to `default_size` even when the rendered
        // frame shrinks tightly around content; use `ui.min_rect()` (unioned with `origin` to
        // preserve the top crest clearance) so the gradient, hairline, and bottom constellation
        // PNG never extend past the window border.
        let body_rect = ui.min_rect().union(origin);
        let assets = ThemeAssets::get_for(ui.ctx(), c.is_dark);
        let mut shapes = Vec::with_capacity(4);

        // 1. Vertical modal gradient fill strictly inside the body rect.
        shapes.push(vertical_gradient_shape(
            body_rect,
            c.keep_modal_grad[0],
            c.keep_modal_grad[1],
        ));

        // 2. Full-size decorative modal backdrop PNG behind content cards.
        let modal_opacity = if c.is_dark {
            c.constellation_opacity * 0.95
        } else {
            // Raise Alabaster's modal square pattern to ~0.50 at default 0.18 while keeping
            // Gilded Bastion Dark unchanged.
            c.constellation_opacity * (0.50 / 0.18)
        };
        if let Some(decor) = assets.decor_shape(body_rect, DecorSlot::Modal, modal_opacity) {
            shapes.push(decor);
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
