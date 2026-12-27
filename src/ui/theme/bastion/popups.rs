//! **Gilded Bastion Dark** popup overlay constellation helpers (`autocomplete` list, detail, hover).

use super::{ConstellationSlot, ResolvedCitadel, ThemeAssets};
use eframe::egui;

/// Populates a pre-allocated background `ShapeIdx` inside an `egui::Area` popup with the
/// matching constellation PNG cropped strictly to `rect` (pass `ui.min_rect()` from `Area`).
pub fn paint_popup_constellation_slot(
    ctx: &egui::Context,
    painter: &egui::Painter,
    shape_idx: egui::layers::ShapeIdx,
    rect: egui::Rect,
    slot: ConstellationSlot,
    opacity_scale: f32,
    c: &ResolvedCitadel,
) {
    ThemeAssets::get(ctx).draw_constellation_slot(
        painter,
        shape_idx,
        rect,
        slot,
        c.constellation_opacity * opacity_scale,
    );
}
