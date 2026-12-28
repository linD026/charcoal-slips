//! **Gilded Bastion Dark** AI Chat backdrop and chamfered message card painters.

use super::{ResolvedCitadel, ThemeAssets, chamfered_gradient_shape};
use eframe::egui;

/// Paints the split AI Chat decorative backdrop (`figs/chat_left.png` + `figs/chat_right.png`).
pub fn paint_chat_backdrop(ui: &egui::Ui, rect: egui::Rect, c: &ResolvedCitadel) {
    let assets = ThemeAssets::get(ui.ctx());
    assets.draw_chat_backdrop(
        ui.painter(),
        rect,
        c.constellation_opacity * 0.85,
        c.constellation_opacity,
    );
}

/// Builds a solid 45-degree chamfered card shape for `You`, `Assistant`, or welcome chat cards.
pub fn chat_card_shape(
    rect: egui::Rect,
    fill: egui::Color32,
    border: egui::Color32,
    c: &ResolvedCitadel,
) -> egui::Shape {
    chamfered_gradient_shape(
        rect,
        c.chamfer_chat_card_px,
        fill,
        fill,
        fill,
        fill,
        egui::Stroke::new(1.0, border),
    )
}
