//! **Gilded Bastion Dark** global toolbar backdrop painter.

use super::bastion::paint_horizontal_3stop_gradient;
use super::{DecorSlot, ResolvedCitadel, ThemeAssets};
use eframe::egui;

/// Paints the symmetrical 3-stop ribbon gradient, top/bottom dark-gold hairlines,
/// and right-weighted `Toolbar` decorative PNG behind toolbar controls.
pub fn paint_toolbar_backdrop(ui: &egui::Ui, rect: egui::Rect, c: &ResolvedCitadel) {
    paint_horizontal_3stop_gradient(
        ui.painter(),
        rect,
        c.toolbar_grad[0],
        c.toolbar_grad[1],
        c.toolbar_grad[2],
    );
    ui.painter().line_segment(
        [rect.left_top(), rect.right_top()],
        egui::Stroke::new(1.0, c.line_gold_dim),
    );
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        egui::Stroke::new(1.0, c.line_gold_dim),
    );
    ThemeAssets::get_for(ui.ctx(), c.is_dark).draw_decor(
        ui.painter(),
        rect,
        DecorSlot::Toolbar,
        c.constellation_opacity,
    );
}
