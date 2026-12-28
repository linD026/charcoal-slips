//! **Alabaster Citadel** light-mode AI Chat chrome: sharp 90-degree nested
//! corner-bracket cards and composer box, stepped canvas rails, clean white
//! quick-action buttons, and a right-aligned cyber circuit-trace live status line.

use super::{
    AMBER_ACCENT, BORDER_STEEL_CYAN, CHIP_BG, CHIP_BG_ACTIVE, CHIP_BG_HOVER, CHIP_BORDER,
    CHIP_BORDER_HOVER, CYAN_SOFT, CYAN_VIVID, STATUS_SLATE, TAG_BG,
};
use crate::ui::theme::ThemeAssets;
use crate::ui::theme::bastion::{ResolvedCitadel, lerp_color};
use eframe::egui;

/// Paints a small rotated square diamond outline or fill without relying on font glyphs.
fn push_diamond(
    shapes: &mut Vec<egui::Shape>,
    center: egui::Pos2,
    radius: f32,
    fill: egui::Color32,
    stroke: egui::Stroke,
) {
    let r = radius.max(1.5);
    let pts = vec![
        egui::pos2(center.x, center.y - r),
        egui::pos2(center.x + r, center.y),
        egui::pos2(center.x, center.y + r),
        egui::pos2(center.x - r, center.y),
    ];
    shapes.push(egui::Shape::convex_polygon(pts, fill, stroke));
}

/// Appends crisp 90-degree nested corner brackets (outer L + inner square + short ticks)
/// at all four corners of `rect`.
fn push_nested_corner_brackets(
    shapes: &mut Vec<egui::Shape>,
    rect: egui::Rect,
    arm: f32,
    box_size: f32,
    outer_col: egui::Color32,
    inner_col: egui::Color32,
) {
    let max_arm = (rect.width().min(rect.height()) * 0.25).max(0.0);
    let arm = arm.clamp(0.0, max_arm);
    let b = box_size.clamp(0.0, arm * 0.55);
    if arm < 4.0 {
        return;
    }
    let outer_s = egui::Stroke::new(1.15, outer_col);
    let inner_s = egui::Stroke::new(0.85, inner_col);
    let (l, r, t, bt) = (rect.left(), rect.right(), rect.top(), rect.bottom());

    let corners = [
        (egui::pos2(l, t), 1.0_f32, 1.0_f32),
        (egui::pos2(r, t), -1.0_f32, 1.0_f32),
        (egui::pos2(r, bt), -1.0_f32, -1.0_f32),
        (egui::pos2(l, bt), 1.0_f32, -1.0_f32),
    ];

    for (origin, dx, dy) in corners {
        // Outer L bracket hugging the 90-degree frame corner.
        shapes.push(egui::Shape::line(
            vec![
                egui::pos2(origin.x, origin.y + dy * arm),
                origin,
                egui::pos2(origin.x + dx * arm, origin.y),
            ],
            outer_s,
        ));
        if b >= 2.5 {
            // Nested inner bracket square + offset crosshair tick inside the corner.
            let sq = egui::Rect::from_two_pos(
                egui::pos2(origin.x + dx * 2.5, origin.y + dy * 2.5),
                egui::pos2(origin.x + dx * (2.5 + b), origin.y + dy * (2.5 + b)),
            );
            shapes.push(egui::Shape::rect_stroke(sq, 0.0, inner_s));
            let mid = 2.5 + b * 0.5;
            shapes.push(egui::Shape::line_segment(
                [
                    egui::pos2(origin.x + dx * (2.5 + b), origin.y + dy * mid),
                    egui::pos2(origin.x + dx * (arm - 1.5), origin.y + dy * mid),
                ],
                inner_s,
            ));
            shapes.push(egui::Shape::line_segment(
                [
                    egui::pos2(origin.x + dx * mid, origin.y + dy * (2.5 + b)),
                    egui::pos2(origin.x + dx * mid, origin.y + dy * (arm - 1.5)),
                ],
                inner_s,
            ));
        }
    }
}

/// Paints subtle stepped vertical tech-rail accents and bottom-corner nested ornaments
/// along the edges of the middle AI Chat canvas.
fn paint_canvas_rails_and_corners(painter: &egui::Painter, rect: egui::Rect) {
    if rect.width() < 80.0 || rect.height() < 60.0 {
        return;
    }
    let mut shapes = Vec::with_capacity(24);
    let rail_s = egui::Stroke::new(0.9, BORDER_STEEL_CYAN);
    let cyan_s = egui::Stroke::new(1.0, CYAN_SOFT);
    let amber_s = egui::Stroke::new(1.0, AMBER_ACCENT);

    // Bottom-left and bottom-right nested corner brackets with amber inner diamond pips.
    let wing = 34.0_f32.min(rect.width() * 0.16);
    let rise = 30.0_f32.min(rect.height() * 0.22);
    let bt = rect.bottom() - 2.0;
    for (edge_x, dx) in [(rect.left() + 2.0, 1.0_f32), (rect.right() - 2.0, -1.0_f32)] {
        shapes.push(egui::Shape::line(
            vec![
                egui::pos2(edge_x, bt - rise),
                egui::pos2(edge_x, bt),
                egui::pos2(edge_x + dx * wing, bt),
            ],
            cyan_s,
        ));
        shapes.push(egui::Shape::line(
            vec![
                egui::pos2(edge_x + dx * 4.0, bt - rise * 0.55),
                egui::pos2(edge_x + dx * 4.0, bt - 4.0),
                egui::pos2(edge_x + dx * (wing * 0.65), bt - 4.0),
            ],
            rail_s,
        ));
        let pip_c = egui::pos2(edge_x + dx * 9.5, bt - 9.5);
        push_diamond(&mut shapes, pip_c, 4.2, egui::Color32::TRANSPARENT, cyan_s);
        push_diamond(&mut shapes, pip_c, 2.0, AMBER_ACCENT, egui::Stroke::NONE);
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(edge_x + dx * 15.0, bt - 7.5),
                egui::pos2(edge_x + dx * (wing * 0.85), bt - 7.5),
            ],
            amber_s,
        ));
    }

    // Subtle stepped vertical rail segments on left and right margins.
    if rect.height() > 140.0 {
        let mid_top = rect.top() + rect.height() * 0.24;
        let mid_bot = rect.bottom() - 48.0;
        if mid_bot > mid_top + 28.0 {
            let x_l = rect.left() + 3.0;
            let step = 5.0;
            shapes.push(egui::Shape::line(
                vec![
                    egui::pos2(x_l, mid_top),
                    egui::pos2(x_l + step, mid_top + 6.0),
                    egui::pos2(x_l + step, mid_bot - 6.0),
                    egui::pos2(x_l, mid_bot),
                ],
                rail_s,
            ));
            // Short diagonal hatch ticks along the upper half of the left rail.
            let mut ty = mid_top + 14.0;
            let tick_limit = (mid_top + 54.0).min(mid_bot - 12.0);
            while ty < tick_limit {
                shapes.push(egui::Shape::line_segment(
                    [egui::pos2(x_l + 1.0, ty), egui::pos2(x_l + 3.8, ty + 2.8)],
                    amber_s,
                ));
                ty += 6.5;
            }

            let x_r = rect.right() - 3.0;
            shapes.push(egui::Shape::line(
                vec![
                    egui::pos2(x_r, mid_top + 16.0),
                    egui::pos2(x_r - 4.0, mid_top + 22.0),
                    egui::pos2(x_r - 4.0, mid_bot - 14.0),
                    egui::pos2(x_r, mid_bot - 8.0),
                ],
                rail_s,
            ));
        }
    }

    painter.add(egui::Shape::Vec(shapes));
}

/// Paints the Light-mode AI Chat decorative PNG backdrop plus crisp vertical tech rails
/// and lower-corner nested brackets.
pub fn paint_chat_backdrop(ui: &egui::Ui, rect: egui::Rect, c: &ResolvedCitadel) {
    let assets = ThemeAssets::get_for(ui.ctx(), false);
    assets.draw_chat_backdrop(
        ui.painter(),
        rect,
        c.constellation_opacity * 0.85,
        c.constellation_opacity,
    );
    paint_canvas_rails_and_corners(ui.painter(), rect);
}

/// Builds a sharp 90-degree rectangular chat card with thin steel-cyan border and nested
/// corner brackets matching the Light-mode composer box.
pub fn chat_card_shape(
    rect: egui::Rect,
    fill: egui::Color32,
    border: egui::Color32,
    _c: &ResolvedCitadel,
) -> egui::Shape {
    let perimeter = lerp_color(BORDER_STEEL_CYAN, border, 0.45);
    let mut shapes = vec![egui::Shape::rect_filled(rect, 0.0, fill)];
    shapes.push(egui::Shape::rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, perimeter),
    ));
    push_nested_corner_brackets(&mut shapes, rect, 11.0, 4.5, CYAN_SOFT, BORDER_STEEL_CYAN);
    egui::Shape::Vec(shapes)
}

/// Paints a clean steel-cyan horizontal turn/section divider with a sharp 90-degree
/// rectangular label tag and tiny cyan/amber micro-ticks.
pub fn paint_filigree_divider(ui: &mut egui::Ui, label: &str, _c: &ResolvedCitadel) {
    let w = ui.available_width().max(80.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 20.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let font_id = egui::FontId::proportional(9.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_id, STATUS_SLATE);
    let tag_w = (galley.size().x + 18.0).min((w - 24.0).max(48.0));
    let tag_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(tag_w, 15.0));
    let cy = rect.center().y;
    let line_s = egui::Stroke::new(1.0, BORDER_STEEL_CYAN);
    let mut shapes = Vec::with_capacity(12);

    if tag_rect.left() > rect.left() + 8.0 {
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(rect.left() + 4.0, cy),
                egui::pos2(tag_rect.left() - 3.0, cy),
            ],
            line_s,
        ));
        shapes.push(egui::Shape::rect_filled(
            egui::Rect::from_center_size(
                egui::pos2(tag_rect.left() - 8.0, cy),
                egui::vec2(3.5, 3.5),
            ),
            0.0,
            CYAN_VIVID,
        ));
    }
    if rect.right() - 8.0 > tag_rect.right() {
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(tag_rect.right() + 3.0, cy),
                egui::pos2(rect.right() - 4.0, cy),
            ],
            line_s,
        ));
        shapes.push(egui::Shape::rect_filled(
            egui::Rect::from_center_size(
                egui::pos2(tag_rect.right() + 8.0, cy),
                egui::vec2(3.5, 3.5),
            ),
            0.0,
            AMBER_ACCENT,
        ));
    }

    shapes.push(egui::Shape::rect_filled(tag_rect, 0.0, TAG_BG));
    shapes.push(egui::Shape::rect_stroke(tag_rect, 0.0, line_s));
    let text_pos = egui::pos2(
        tag_rect.center().x - galley.size().x * 0.5,
        tag_rect.center().y - galley.size().y * 0.5,
    );
    shapes.push(egui::Shape::galley(text_pos, galley, STATUS_SLATE));
    ui.painter().add(egui::Shape::Vec(shapes));
}

/// Paints the straight steel-cyan horizontal boundary separating the scrollable middle
/// chat timeline from the bottom composer section.
pub fn paint_chat_section_boundary(ui: &mut egui::Ui, _c: &ResolvedCitadel) {
    let w = ui.available_width().max(80.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 8.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let y = rect.center().y;
    let l = rect.left() + 1.0;
    let r = rect.right() - 1.0;
    ui.painter().line_segment(
        [egui::pos2(l, y), egui::pos2(r, y)],
        egui::Stroke::new(1.0, BORDER_STEEL_CYAN),
    );
}

/// Paints the right-aligned stepped cyan/amber circuit trace and dark slate-blue live
/// status label (`READY`, `STREAMING...`, or `SELECTION ATTACHED`) on the quick-action row.
///
/// Automatically shortens or hides the decorative trace tail on narrow widths so buttons
/// and status never overlap or widen the panel.
pub fn paint_composer_status_trace(
    ui: &mut egui::Ui,
    badge_text: &str,
    badge_color: egui::Color32,
) {
    let avail = ui.available_width();
    if avail < 52.0 {
        return;
    }
    let font_id = egui::FontId::proportional(10.0);
    let galley = ui
        .painter()
        .layout_no_wrap(badge_text.to_string(), font_id, STATUS_SLATE);
    let pip_space = 11.0;
    let label_total = galley.size().x + pip_space + 4.0;
    let alloc_w = avail.max(label_total.min(avail));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(alloc_w, 22.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let mut shapes = Vec::with_capacity(14);
    let cy = rect.center().y;
    let text_x = (rect.right() - galley.size().x - 2.0).max(rect.left() + pip_space);
    let pip_center = egui::pos2(text_x - 7.0, cy);
    push_diamond(
        &mut shapes,
        pip_center,
        3.0,
        badge_color,
        egui::Stroke::NONE,
    );

    // Draw the stepped circuit trace strictly in whatever room remains left of the label.
    let trace_end = pip_center.x - 7.0;
    let trace_avail = trace_end - rect.left() - 6.0;
    if trace_avail >= 26.0 {
        let trace_start = (trace_end - trace_avail.min(130.0)).max(rect.left() + 6.0);
        let y_hi = cy - 3.0;
        let y_lo = cy + 3.0;
        let step_x = (trace_end - 22.0).max(trace_start + 12.0);
        let line_s = egui::Stroke::new(0.95, BORDER_STEEL_CYAN);
        shapes.push(egui::Shape::line(
            vec![
                egui::pos2(trace_start, y_hi),
                egui::pos2(step_x - 8.0, y_hi),
                egui::pos2(step_x, y_lo),
                egui::pos2(trace_end, y_lo),
            ],
            line_s,
        ));
        // Secondary fine top line echo + amber/cyan micro-ticks.
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(trace_start + 10.0, y_hi - 3.0),
                egui::pos2((step_x - 14.0).max(trace_start + 10.0), y_hi - 3.0),
            ],
            egui::Stroke::new(0.85, CYAN_SOFT),
        ));
        push_diamond(
            &mut shapes,
            egui::pos2(trace_start - 3.5, y_hi),
            2.0,
            badge_color,
            egui::Stroke::NONE,
        );
        // Micro-dash accents underneath the stepped segment.
        let tick_count = ((trace_end - step_x) / 5.0).floor().clamp(0.0, 5.0) as usize;
        for i in 0..tick_count {
            let tx = step_x + 2.0 + i as f32 * 4.2;
            let col = if i < 2 { AMBER_ACCENT } else { CYAN_SOFT };
            shapes.push(egui::Shape::rect_filled(
                egui::Rect::from_min_size(egui::pos2(tx, y_lo + 2.5), egui::vec2(2.4, 1.8)),
                0.0,
                col,
            ));
        }
    }

    let text_pos = egui::pos2(text_x, cy - galley.size().y * 0.5);
    shapes.push(egui::Shape::galley(text_pos, galley, STATUS_SLATE));
    ui.painter().add(egui::Shape::Vec(shapes));
}

/// Populates a pre-allocated background `ShapeIdx` for the sharp 90-degree rectangular
/// white composer prompt box with intricate nested cyan corner brackets (no top plaque).
pub fn paint_composer_frame(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    rect: egui::Rect,
    _c: &ResolvedCitadel,
) {
    if !rect.is_positive() {
        return;
    }
    let mut shapes = vec![
        egui::Shape::rect_filled(rect, 0.0, egui::Color32::WHITE),
        egui::Shape::rect_stroke(rect, 0.0, egui::Stroke::new(1.0, BORDER_STEEL_CYAN)),
    ];
    push_nested_corner_brackets(&mut shapes, rect, 14.0, 5.5, CYAN_SOFT, BORDER_STEEL_CYAN);
    painter.set(slot, egui::Shape::Vec(shapes));
}

/// Renders a clean slightly rounded white/ice-white quick-action button (`Grammar`,
/// `Compress`) with a thin steel-blue border and no diamond pip.
pub fn quick_action_chip(
    ui: &mut egui::Ui,
    text: &str,
    enabled: bool,
    c: &ResolvedCitadel,
) -> egui::Response {
    let font_id = egui::FontId::proportional(11.5);
    let fg = if enabled {
        c.text_primary
    } else {
        c.text_muted
    };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font_id, fg);
    let pad_x = 10.0;
    let pad_y = 3.5;
    let desired = egui::vec2(
        (galley.size().x + pad_x * 2.0).ceil(),
        (galley.size().y + pad_y * 2.0).max(22.0).ceil(),
    );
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
        let (fill, stroke_col) = if !enabled {
            (c.sidebar_grad[0], c.line_control)
        } else if resp.is_pointer_button_down_on() {
            (CHIP_BG_ACTIVE, CHIP_BORDER_HOVER)
        } else if resp.hovered() {
            (CHIP_BG_HOVER, CHIP_BORDER_HOVER)
        } else {
            (CHIP_BG, CHIP_BORDER)
        };
        ui.painter()
            .rect(rect, 4.0, fill, egui::Stroke::new(1.0, stroke_col));
        let text_pos = egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, fg);
    }
    resp
}

/// Paints the clean steel-cyan divider separating Composer (Section 1) from the Footer Strip.
pub fn paint_footer_strip_divider(ui: &mut egui::Ui, _c: &ResolvedCitadel) {
    let w = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 6.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let y = rect.center().y;
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        egui::Stroke::new(1.0, BORDER_STEEL_CYAN),
    );
    ui.painter().rect_filled(
        egui::Rect::from_center_size(egui::pos2(rect.left() + 3.0, y), egui::vec2(3.5, 3.5)),
        0.0,
        CYAN_VIVID,
    );
    ui.painter().rect_filled(
        egui::Rect::from_center_size(egui::pos2(rect.right() - 3.0, y), egui::vec2(3.5, 3.5)),
        0.0,
        AMBER_ACCENT,
    );
}

/// Paints a minimal cyan/amber tick ornament on the right end of the right-panel tab strip.
pub fn paint_right_tab_flourish(painter: &egui::Painter, rect: egui::Rect, _c: &ResolvedCitadel) {
    if rect.width() < 28.0 {
        return;
    }
    let r = rect.right() - 2.0;
    let cy = rect.center().y;
    let l = (r - 22.0).max(rect.left() + 4.0);
    painter.line_segment(
        [egui::pos2(l, cy), egui::pos2(r - 8.0, cy)],
        egui::Stroke::new(0.9, BORDER_STEEL_CYAN),
    );
    painter.rect_filled(
        egui::Rect::from_center_size(egui::pos2(r - 4.5, cy), egui::vec2(3.0, 3.0)),
        0.0,
        CYAN_VIVID,
    );
    painter.rect_filled(
        egui::Rect::from_center_size(egui::pos2(l - 4.0, cy), egui::vec2(2.5, 2.5)),
        0.0,
        AMBER_ACCENT,
    );
}
