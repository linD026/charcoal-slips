//! **Gilded Bastion Dark** AI Chat backdrop and chamfered message card painters.

use super::{ConstellationSlot, ResolvedCitadel, ThemeAssets, chamfered_gradient_shape};
use eframe::egui;

/// Paints the diagonal `ChatCanvas` constellation PNG behind the scrollable chat timeline.
pub fn paint_chat_backdrop(ui: &egui::Ui, canvas_rect: egui::Rect, c: &ResolvedCitadel) {
    ThemeAssets::get(ui.ctx()).draw_constellation(
        ui.painter(),
        canvas_rect,
        ConstellationSlot::ChatCanvas,
        c.constellation_opacity * 0.95,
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
