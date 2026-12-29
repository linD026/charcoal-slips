//! **Alabaster Citadel** light-mode AI Chat chrome: sharp 90-degree nested
//! corner-bracket cards and composer box, stepped canvas rails, clean white
//! quick-action buttons, and a right-aligned cyber circuit-trace live status line.

use super::{
    AMBER_ACCENT, BORDER_STEEL_CYAN, CHIP_BG, CHIP_BG_ACTIVE, CHIP_BG_HOVER, CHIP_BORDER,
    CHIP_BORDER_HOVER, CYAN_SOFT, CYAN_VIVID, SLATE_CANVAS_BG, SLATE_CARD_BORDER,
    SLATE_CYAN_ACCENT, SLATE_DOT_GRID, SLATE_HEADER_BG, SLATE_SHADOW, SLATE_USER_BORDER,
    STATUS_SLATE,
};
use crate::ui::theme::{ResolvedCitadel, ThemeAssets};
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

    // Top-corner L-reticles flanking the timeline top edge.
    let top_y = rect.top() + 3.0;
    for (edge_x, dx) in [(rect.left() + 2.0, 1.0_f32), (rect.right() - 2.0, -1.0_f32)] {
        shapes.push(egui::Shape::line(
            vec![
                egui::pos2(edge_x, top_y + 19.0),
                egui::pos2(edge_x, top_y),
                egui::pos2(edge_x + dx * 26.0, top_y),
            ],
            cyan_s,
        ));
        shapes.push(egui::Shape::rect_filled(
            egui::Rect::from_two_pos(
                egui::pos2(edge_x + dx * 5.0, top_y + 3.0),
                egui::pos2(edge_x + dx * 8.0, top_y + 6.0),
            ),
            0.0,
            AMBER_ACCENT,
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

/// Paints the **Alabaster Citadel** AI Chat backdrop: opaque cool ice-slate canvas
/// (`#ECF3F9`), faint `22px` dot-grid, `chat_left` / `chat_right` PNG overlays pushed to
/// `~9–12%` opacity so cards pop cleanly, plus all vertical tech rails, hatch ticks, and
/// top/bottom corner reticles.
pub fn paint_chat_backdrop(ui: &egui::Ui, rect: egui::Rect, c: &ResolvedCitadel) {
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, SLATE_CANVAS_BG);
    // Faint 22px blueprint dot-grid strictly behind PNG overlays and cards.
    if rect.width() > 48.0 && rect.height() > 48.0 {
        let mut dots = Vec::new();
        let mut y = rect.top() + 14.0;
        while y < rect.bottom() - 8.0 {
            let mut x = rect.left() + 14.0;
            while x < rect.right() - 8.0 {
                dots.push(egui::Shape::rect_filled(
                    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(1.4, 1.4)),
                    0.0,
                    SLATE_DOT_GRID,
                ));
                x += 22.0;
            }
            y += 22.0;
        }
        painter.add(egui::Shape::Vec(dots));
    }
    let assets = ThemeAssets::get_for(ui.ctx(), false);
    assets.draw_chat_backdrop(
        painter,
        rect,
        c.constellation_opacity * 0.52,
        c.constellation_opacity * 0.62,
    );
    paint_canvas_rails_and_corners(painter, rect);
}

/// Builds a 100% opaque sharp 90-degree geometric chat card with subtle cool-navy
/// elevation shadow, steel-blue border, mid-edge registration ticks, and preserved nested
/// corner brackets matching the Light-mode composer box.
pub fn chat_card_shape(
    rect: egui::Rect,
    fill: egui::Color32,
    _border: egui::Color32,
    _c: &ResolvedCitadel,
) -> egui::Shape {
    let is_user = fill == super::SLATE_USER_BG;
    let perimeter = if is_user {
        SLATE_USER_BORDER
    } else {
        SLATE_CARD_BORDER
    };
    let mut shapes = Vec::with_capacity(28);
    // Cool navy elevation shadow (#1A365D at ~7% alpha, offset downward by 2px).
    shapes.push(egui::Shape::rect_filled(
        rect.translate(egui::vec2(0.0, 2.0)).expand(1.5),
        3.0,
        SLATE_SHADOW,
    ));
    shapes.push(egui::Shape::rect_filled(rect, 0.0, fill));
    shapes.push(egui::Shape::rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, perimeter),
    ));
    if is_user {
        // Right-edge speaker accent bar (exclusive to User bubbles — no dark header strip).
        shapes.push(egui::Shape::rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rect.right() - 3.0, rect.top() + 10.0),
                egui::pos2(rect.right() - 1.0, rect.bottom() - 10.0),
            ),
            0.0,
            egui::Color32::from_rgba_unmultiplied(0x3B, 0x8B, 0xB8, 220),
        ));
    } else {
        // Subtle mid-edge side registration ticks on the white Assistant chassis.
        let mid_y = rect.center().y;
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(rect.left() + 1.0, mid_y),
                egui::pos2(rect.left() + 5.0, mid_y),
            ],
            egui::Stroke::new(1.0, CYAN_SOFT),
        ));
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(rect.right() - 5.0, mid_y),
                egui::pos2(rect.right() - 1.0, mid_y),
            ],
            egui::Stroke::new(1.0, CYAN_SOFT),
        ));
        shapes.push(egui::Shape::rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rect.right() - 3.0, mid_y - 6.0),
                egui::pos2(rect.right() - 1.0, mid_y - 3.5),
            ),
            0.0,
            AMBER_ACCENT,
        ));
    }
    push_nested_corner_brackets(&mut shapes, rect, 11.0, 4.5, CYAN_SOFT, BORDER_STEEL_CYAN);
    egui::Shape::Vec(shapes)
}

/// Paints the flush steel-slate header strip (`#748BA3`) behind Assistant card title/status
/// Assistant card title/status badges, complete with left cyan bar, dual diagonal slash
/// bars, telemetry dots, 4-segment mint meter pips, and a `1px` `#38BDF8` bottom seam.
pub fn paint_assistant_slate_header(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    rect: egui::Rect,
) {
    if !rect.is_positive() {
        return;
    }
    let mut shapes = Vec::with_capacity(18);
    shapes.push(egui::Shape::rect_filled(rect, 0.0, SLATE_HEADER_BG));
    // Left cyan accent strip.
    shapes.push(egui::Shape::rect_filled(
        egui::Rect::from_min_max(
            rect.left_top(),
            egui::pos2(rect.left() + 3.0, rect.bottom()),
        ),
        0.0,
        SLATE_CYAN_ACCENT,
    ));
    let r = rect.right();
    let t = rect.top();
    // Dual diagonal accent slash bars + sheen line on right side.
    if rect.width() > 220.0 {
        let slash_col = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 36);
        for (sx, w_sl) in [(r - 172.0, 15.0), (r - 150.0, 8.5)] {
            shapes.push(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(sx, t),
                    egui::pos2(sx + w_sl, t),
                    egui::pos2(sx + w_sl - 11.0, (t + 11.0).min(rect.bottom())),
                    egui::pos2(sx - 11.0, (t + 11.0).min(rect.bottom())),
                ],
                slash_col,
                egui::Stroke::NONE,
            ));
        }
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(r - 134.0, t + 5.5),
                egui::pos2(r - 58.0, t + 5.5),
            ],
            egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 68),
            ),
        ));
        // Three subtle telemetry indicator dots along lower right of header bar.
        for (i, col) in [
            SLATE_CYAN_ACCENT,
            AMBER_ACCENT,
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 115),
        ]
        .into_iter()
        .enumerate()
        {
            let dx = r - 122.0 + i as f32 * 9.0;
            shapes.push(egui::Shape::rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(dx, rect.bottom() - 8.5),
                    egui::vec2(3.0, 3.0),
                ),
                0.0,
                col,
            ));
        }
    }
    // 4-segment status meter pips at far right of header strip.
    if rect.width() > 90.0 {
        for i in 0..4 {
            let px = r - 42.0 + i as f32 * 7.0;
            let col = if i < 3 {
                egui::Color32::from_rgba_unmultiplied(0xA7, 0xE3, 0xC6, 235)
            } else {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 95)
            };
            shapes.push(egui::Shape::rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(px, rect.center().y - 4.0),
                    egui::vec2(4.0, 8.0),
                ),
                0.0,
                col,
            ));
        }
    }
    // Subtle 1px bright cyan bottom seam glow.
    shapes.push(egui::Shape::line_segment(
        [
            egui::pos2(rect.left(), rect.bottom()),
            egui::pos2(rect.right(), rect.bottom()),
        ],
        egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(0x38, 0xBD, 0xF8, 135),
        ),
    ));
    painter.set(slot, egui::Shape::Vec(shapes));
}

/// Paints the left cyan notch and right cyan/amber micro-pips on the recessed telemetry bar.
pub fn paint_assistant_telemetry_accent(painter: &egui::Painter, rect: egui::Rect) {
    if !rect.is_positive() {
        return;
    }
    painter.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(rect.left() + 1.0, rect.top() + 5.0),
            egui::pos2(
                rect.left() + 3.0,
                (rect.bottom() - 5.0).max(rect.top() + 6.0),
            ),
        ),
        0.0,
        SLATE_CYAN_ACCENT,
    );
    if rect.width() > 120.0 {
        let cy = rect.center().y;
        painter.rect_filled(
            egui::Rect::from_center_size(egui::pos2(rect.right() - 16.0, cy), egui::vec2(3.0, 6.0)),
            0.0,
            CYAN_SOFT,
        );
        painter.rect_filled(
            egui::Rect::from_center_size(egui::pos2(rect.right() - 10.0, cy), egui::vec2(3.0, 6.0)),
            0.0,
            AMBER_ACCENT,
        );
    }
}

/// Paints the footer cyan highlight segment and `///` micro-ticks at the right end of an
/// Assistant card's action row.
pub fn paint_assistant_footer_accent(painter: &egui::Painter, rect: egui::Rect) {
    if rect.width() < 160.0 {
        return;
    }
    let r = rect.right();
    let top = rect.top() - 4.0;
    painter.line_segment(
        [egui::pos2(r - 48.0, top), egui::pos2(r - 4.0, top)],
        egui::Stroke::new(1.0, CYAN_SOFT),
    );
    let cy = rect.center().y;
    for i in 0..3 {
        let sx = r - 30.0 + i as f32 * 7.5;
        let col = if i == 2 {
            AMBER_ACCENT
        } else {
            BORDER_STEEL_CYAN
        };
        painter.line_segment(
            [egui::pos2(sx, cy + 3.0), egui::pos2(sx + 3.5, cy - 3.0)],
            egui::Stroke::new(1.0, col),
        );
    }
    painter.rect_filled(
        egui::Rect::from_center_size(egui::pos2(r - 7.5, cy), egui::vec2(3.0, 3.0)),
        0.0,
        SLATE_CYAN_ACCENT,
    );
}

/// Paints the subtle signal pip and divider rule under the `You` bubble header line.
pub fn paint_user_header_accent(painter: &egui::Painter, rect: egui::Rect) {
    let y = rect.bottom() + 2.0;
    painter.line_segment(
        [
            egui::pos2(rect.left(), y),
            egui::pos2(rect.right() - 2.0, y),
        ],
        egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(0x8F, 0xB2, 0xD4, 130),
        ),
    );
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
        // Stepped wing accent + diagonal `//` technical ticks.
        let wing_end = (rect.left() + 48.0).min(tag_rect.left() - 28.0);
        if wing_end > rect.left() + 18.0 {
            shapes.push(egui::Shape::line(
                vec![
                    egui::pos2(rect.left() + 4.0, cy),
                    egui::pos2(rect.left() + 14.0, cy - 3.0),
                    egui::pos2(wing_end, cy - 3.0),
                ],
                egui::Stroke::new(0.9, CYAN_SOFT),
            ));
        }
        if tag_rect.left() - rect.left() > 38.0 {
            for sx in [tag_rect.left() - 18.0, tag_rect.left() - 24.0] {
                shapes.push(egui::Shape::line_segment(
                    [egui::pos2(sx, cy + 3.0), egui::pos2(sx + 3.5, cy - 3.0)],
                    egui::Stroke::new(0.95, CYAN_SOFT),
                ));
            }
        }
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
        let wing_start = (rect.right() - 48.0).max(tag_rect.right() + 28.0);
        if rect.right() - 18.0 > wing_start {
            shapes.push(egui::Shape::line(
                vec![
                    egui::pos2(rect.right() - 4.0, cy),
                    egui::pos2(rect.right() - 14.0, cy + 3.0),
                    egui::pos2(wing_start, cy + 3.0),
                ],
                egui::Stroke::new(0.9, CYAN_SOFT),
            ));
        }
        if rect.right() - tag_rect.right() > 38.0 {
            for sx in [tag_rect.right() + 15.0, tag_rect.right() + 21.0] {
                shapes.push(egui::Shape::line_segment(
                    [egui::pos2(sx, cy + 3.0), egui::pos2(sx + 3.5, cy - 3.0)],
                    egui::Stroke::new(0.95, AMBER_ACCENT),
                ));
            }
        }
    }

    // Opaque white pill so horizontal divider lines stop cleanly at its edges.
    shapes.push(egui::Shape::rect_filled(
        tag_rect,
        0.0,
        egui::Color32::WHITE,
    ));
    shapes.push(egui::Shape::rect_stroke(tag_rect, 0.0, line_s));
    shapes.push(egui::Shape::rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(tag_rect.left() + 1.0, tag_rect.top() + 1.0),
            egui::pos2(tag_rect.left() + 3.0, tag_rect.bottom() - 1.0),
        ),
        0.0,
        SLATE_CYAN_ACCENT,
    ));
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
    // Top-edge cyan/amber registration bars (**1B**).
    if rect.width() > 96.0 {
        shapes.push(egui::Shape::rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(rect.left() + 22.0, rect.top()),
                egui::vec2(38.0, 2.0),
            ),
            0.0,
            SLATE_CYAN_ACCENT,
        ));
        shapes.push(egui::Shape::rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(rect.right() - 46.0, rect.top()),
                egui::vec2(22.0, 2.0),
            ),
            0.0,
            AMBER_ACCENT,
        ));
    }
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

/// Paints the right-panel tab strip telemetry flourish (`▮▮▮▯ ▪`).
pub fn paint_right_tab_flourish(painter: &egui::Painter, rect: egui::Rect, _c: &ResolvedCitadel) {
    if rect.width() < 34.0 {
        return;
    }
    let r = rect.right() - 3.0;
    let cy = rect.center().y;
    // Trailing amber pip + 4-segment cyan/mint/slate meter pips.
    painter.rect_filled(
        egui::Rect::from_center_size(egui::pos2(r - 2.0, cy), egui::vec2(3.0, 3.0)),
        0.0,
        AMBER_ACCENT,
    );
    for i in 0..4 {
        let px = r - 11.0 - (3 - i) as f32 * 5.5;
        let col = match i {
            0 | 1 => SLATE_CYAN_ACCENT,
            2 => egui::Color32::from_rgb(0x14, 0xA8, 0x75),
            _ => egui::Color32::from_rgba_unmultiplied(0x86, 0xBB, 0xD8, 120),
        };
        painter.rect_filled(
            egui::Rect::from_center_size(egui::pos2(px, cy), egui::vec2(3.4, 7.0)),
            0.0,
            col,
        );
    }
}
