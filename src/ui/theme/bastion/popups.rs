//! **Gilded Bastion Dark** popup overlay helpers (`autocomplete` list, detail, hover).

use super::{DecorSlot, ResolvedCitadel, ThemeAssets};
use eframe::egui;

/// Populates a pre-allocated background `ShapeIdx` inside an `egui::Area` popup with the
/// matching decorative PNG cropped strictly to `rect` (pass `ui.min_rect()` from `Area`).
pub fn paint_popup_decor_slot(
    ctx: &egui::Context,
    painter: &egui::Painter,
    shape_idx: egui::layers::ShapeIdx,
    rect: egui::Rect,
    slot: DecorSlot,
    opacity_scale: f32,
    c: &ResolvedCitadel,
) {
    ThemeAssets::get(ctx).draw_decor_slot(
        painter,
        shape_idx,
        rect,
        slot,
        c.constellation_opacity * opacity_scale,
    );
}
