//! Bastion-styled reusable controls: chamfered crimson CTAs, steel-blue checkboxes,
//! and framed toggle buttons (`Settings`, `Browse`).

use super::bastion::{ResolvedCitadel, chamfered_gradient_shape, lerp_color};
use eframe::egui;

/// Renders a chamfered Venetian-crimson gradient primary CTA button (`Build`, `Save & Apply`, `Send`)
/// when **Gilded Bastion Dark** is active, falling back cleanly to a standard `egui::Button` in Light mode.
pub fn chamfered_cta_button(
    ui: &mut egui::Ui,
    citadel: Option<&ResolvedCitadel>,
    text: &str,
    min_size: egui::Vec2,
    enabled: bool,
) -> egui::Response {
    let Some(c) = citadel else {
        return ui.add_enabled(enabled, egui::Button::new(text).min_size(min_size));
    };

    let font_id = egui::TextStyle::Button.resolve(ui.style());
    let cta_fg = if !enabled {
        c.text_muted
    } else if c.is_dark {
        c.text_primary
    } else {
        egui::Color32::WHITE
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font_id, cta_fg);
    // Reuse `ui.spacing().button_padding` so CTA buttons match `egui::Button` width invariants.
    let pad = ui.spacing().button_padding;
    let desired = (galley.size() + pad * 2.0).max(min_size);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(desired, sense);
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };

    if ui.is_rect_visible(rect) {
        let (tl, br) = if !enabled {
            (c.sidebar_grad[0], c.sidebar_grad[1])
        } else if resp.is_pointer_button_down_on() {
            (c.button_primary_grad[1], c.button_primary_grad[1])
        } else if resp.hovered() {
            (
                lerp_color(c.button_primary_grad[0], egui::Color32::WHITE, 0.12),
                c.button_primary_grad[0],
            )
        } else {
            (c.button_primary_grad[0], c.button_primary_grad[1])
        };
        let mid = lerp_color(tl, br, 0.5);
        let stroke = if enabled {
            let rim = if c.is_dark {
                if resp.hovered() {
                    c.line_gold_bright
                } else {
                    c.line_gold_primary
                }
            } else if resp.hovered() {
                c.accent_warm
            } else {
                lerp_color(c.line_gold_primary, c.accent_warm, 0.55)
            };
            egui::Stroke::new(1.0, rim)
        } else {
            egui::Stroke::new(1.0, c.line_control)
        };
        ui.painter().add(chamfered_gradient_shape(
            rect,
            c.chamfer_button_primary_px,
            tl,
            mid,
            mid,
            br,
            stroke,
        ));
        let text_pos = rect.center() - galley.size() * 0.5;
        ui.painter().galley(text_pos, galley, cta_fg);
    }
    resp
}

/// Renders a checkbox styled with the muted steel-blue checked fill (`#3B5585`) under
/// **Gilded Bastion Dark**, delegating unchanged to `ui.checkbox` in Light mode.
pub fn themed_checkbox(
    ui: &mut egui::Ui,
    checked: &mut bool,
    text: impl Into<egui::WidgetText>,
    citadel: Option<&ResolvedCitadel>,
) -> egui::Response {
    if let Some(c) = citadel
        && *checked
    {
        let visuals = ui.visuals_mut();
        let prev_fill = visuals.widgets.inactive.bg_fill;
        let prev_stroke = visuals.widgets.inactive.bg_stroke;
        let prev_fg = visuals.widgets.inactive.fg_stroke;
        let prev_h_fill = visuals.widgets.hovered.bg_fill;
        let prev_h_stroke = visuals.widgets.hovered.bg_stroke;
        let (cb_fill, cb_stroke, cb_fg, cb_h_stroke) = if c.is_dark {
            (
                c.decor_blue_fill,
                c.decor_blue_accent,
                c.text_primary,
                c.text_primary,
            )
        } else {
            (
                c.decor_blue_fill,
                c.line_gold_bright,
                c.decor_blue_accent,
                c.decor_blue_accent,
            )
        };
        visuals.widgets.inactive.bg_fill = cb_fill;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, cb_stroke);
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.6, cb_fg);
        visuals.widgets.hovered.bg_fill = cb_fill;
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, cb_h_stroke);
        let resp = ui.checkbox(checked, text);
        let visuals = ui.visuals_mut();
        visuals.widgets.inactive.bg_fill = prev_fill;
        visuals.widgets.inactive.bg_stroke = prev_stroke;
        visuals.widgets.inactive.fg_stroke = prev_fg;
        visuals.widgets.hovered.bg_fill = prev_h_fill;
        visuals.widgets.hovered.bg_stroke = prev_h_stroke;
        return resp;
    }
    ui.checkbox(checked, text)
}

/// Builds a framed toggle button styled with elevated fill and gold rim when active under
/// **Gilded Bastion Dark**, or standard `Button::selected(true)` in Light mode.
pub fn framed_toggle_button(
    label: impl Into<egui::WidgetText>,
    is_active: bool,
    citadel: Option<&ResolvedCitadel>,
) -> egui::Button<'static> {
    let mut btn = egui::Button::new(label.into());
    if is_active {
        if let Some(c) = citadel {
            btn = btn
                .fill(c.keep_modal_grad[0])
                .stroke(egui::Stroke::new(1.0, c.line_gold_primary));
        } else {
            btn = btn.selected(true);
        }
    }
    btn
}
