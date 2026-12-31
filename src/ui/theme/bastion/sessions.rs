//! **Gilded Bastion Dark** procedural chrome for the Session Ledger window body
//! and top-right button-only **`Sessions`** hex-tip control beside `Perf`.

use super::{diamond_shape, star4_shape};
use crate::ui::theme::{
    ResolvedCitadel, chamfered_gradient_shape, chamfered_points, session_button_shell,
    vertical_gradient_shape,
};
use eframe::egui;

/// Renders the button-only **Sessions** hex-tip control on the right edge of `RightTab::Chat`'s
/// tab strip (no status indicator, no active session title, no `token` or session count).
pub fn session_button(ui: &mut egui::Ui, active_open: bool, c: &ResolvedCitadel) -> egui::Response {
    session_button_shell(
        ui,
        40.0,
        86.0,
        26.0,
        c.text_primary,
        |painter, rect, hovered| {
            let tip = 8.0;
            let cy = rect.center().y;
            let poly = vec![
                egui::pos2(rect.left() + tip, rect.top()),
                egui::pos2(rect.right() - tip, rect.top()),
                egui::pos2(rect.right(), cy),
                egui::pos2(rect.right() - tip, rect.bottom()),
                egui::pos2(rect.left() + tip, rect.bottom()),
                egui::pos2(rect.left(), cy),
            ];
            let fill = if active_open || hovered {
                egui::Color32::from_rgb(0x28, 0x22, 0x36)
            } else {
                egui::Color32::from_rgb(0x1B, 0x18, 0x26)
            };
            let rim = if active_open || hovered {
                c.line_gold_bright
            } else {
                c.line_gold_primary
            };
            painter.add(egui::Shape::convex_polygon(
                poly,
                fill,
                egui::Stroke::new(1.0, rim),
            ));
            painter.line_segment(
                [
                    egui::pos2(rect.left() + tip + 1.5, rect.top()),
                    egui::pos2(rect.right() - tip - 1.5, rect.top()),
                ],
                egui::Stroke::new(1.0, c.line_gold_bright),
            );
            painter.add(diamond_shape(
                egui::pos2(rect.left() + 5.0, cy),
                1.7,
                1.7,
                c.line_gold_bright,
                egui::Stroke::NONE,
            ));
            painter.add(diamond_shape(
                egui::pos2(rect.right() - 5.0, cy),
                1.7,
                1.7,
                c.line_gold_primary,
                egui::Stroke::NONE,
            ));
            painter.add(star4_shape(
                egui::pos2(rect.left() + 17.5, cy),
                3.9,
                3.9 * 0.25,
                c.line_gold_bright,
            ));
        },
    )
}

/// Paints a Sample 2 **Starlit Ribbon** row background (active = glowing indigo/gold wash).
pub fn paint_ribbon_row_bg(
    painter: &egui::Painter,
    rect: egui::Rect,
    is_active: bool,
    is_selected: bool,
    row_idx: usize,
    c: &ResolvedCitadel,
) {
    if is_active || is_selected {
        let top = if is_active {
            egui::Color32::from_rgb(0x23, 0x29, 0x40)
        } else {
            egui::Color32::from_rgb(0x1E, 0x1D, 0x2C)
        };
        painter.add(vertical_gradient_shape(
            rect,
            top,
            egui::Color32::from_rgb(0x15, 0x16, 0x22),
        ));
        painter.line_segment(
            [rect.left_top(), rect.right_top()],
            egui::Stroke::new(
                1.0,
                if is_active {
                    c.line_gold_primary
                } else {
                    c.line_gold_dim
                },
            ),
        );
        painter.line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            egui::Stroke::new(1.0, c.line_gold_dim),
        );
        if is_active {
            painter.rect_filled(
                egui::Rect::from_min_max(
                    rect.left_top(),
                    egui::pos2(rect.left() + 3.0, rect.bottom()),
                ),
                0.0,
                c.button_primary_grad[0],
            );
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 3.0, rect.top() + 8.0),
                    egui::pos2(rect.left() + 4.5, rect.bottom() - 8.0),
                ),
                0.0,
                c.line_gold_bright,
            );
        }
    } else if row_idx > 0 {
        painter.line_segment(
            [
                egui::pos2(rect.left() + 8.0, rect.top()),
                egui::pos2(rect.right() - 8.0, rect.top()),
            ],
            egui::Stroke::new(1.0, c.line_inner_wall),
        );
    }
}

/// Paints the **Sample 3 Bastion Dossier** hero card frame (warm gold-to-slate bevel + crimson left bar).
pub fn paint_dossier_hero_frame(painter: &egui::Painter, rect: egui::Rect, c: &ResolvedCitadel) {
    let pts = chamfered_points(rect, 5.0);
    painter.add(egui::Shape::convex_polygon(
        pts.to_vec(),
        egui::Color32::from_rgb(0x1C, 0x1E, 0x2F),
        egui::Stroke::NONE,
    ));
    painter.add(egui::Shape::closed_line(
        pts.to_vec(),
        egui::Stroke::new(1.0, c.line_gold_dim),
    ));
    painter.line_segment(
        [
            egui::pos2(rect.left() + 5.0, rect.top()),
            egui::pos2(rect.right() - 5.0, rect.top()),
        ],
        egui::Stroke::new(1.0, c.line_gold_primary),
    );
    painter.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(rect.left() + 1.5, rect.top() + 8.0),
            egui::pos2(rect.left() + 4.5, rect.bottom() - 8.0),
        ),
        0.0,
        c.button_primary_grad[0],
    );
}

/// Paints the left-side row symbol matching the locked Dark preview:
/// gold 4-point astra star for active, gold dot for pinned, blue dot otherwise.
pub fn paint_row_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    is_active: bool,
    is_pinned: bool,
    c: &ResolvedCitadel,
) {
    if is_active {
        painter.add(star4_shape(center, 4.4, 4.4 * 0.25, c.line_gold_bright));
    } else {
        let col = if is_pinned {
            c.line_gold_primary
        } else {
            c.decor_blue_line
        };
        painter.circle_filled(center, 3.0, col);
    }
}

/// Paints the gold 4-point astra star placed left of the dossier title in Dark mode.
pub fn paint_hero_astra(painter: &egui::Painter, center: egui::Pos2, c: &ResolvedCitadel) {
    painter.add(star4_shape(center, 4.8, 4.8 * 0.25, c.line_gold_bright));
}

/// Paints the small gold diamond pip centered along the left/right pane divider.
pub fn paint_divider_diamond(painter: &egui::Painter, center: egui::Pos2, c: &ResolvedCitadel) {
    painter.add(diamond_shape(
        center,
        3.0,
        3.0,
        c.line_gold_primary,
        egui::Stroke::NONE,
    ));
}

/// Paints a bordered chamfered tag chip with centered `#tag` text (`gold` for `#pinned`).
pub fn paint_tag_chip(
    painter: &egui::Painter,
    rect: egui::Rect,
    label: &str,
    font: egui::FontId,
    is_gold: bool,
    c: &ResolvedCitadel,
) {
    let accent = if is_gold {
        c.line_gold_primary
    } else {
        c.decor_blue_accent
    };
    let border = egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 185);
    let pts = chamfered_points(rect, 2.5);
    painter.add(egui::Shape::closed_line(
        pts.to_vec(),
        egui::Stroke::new(1.0, border),
    ));
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        accent,
    );
}

/// Paints one decorated Dark-mode value-only chamfered stat tile (`token`, age, messages, notes)
/// with a vertical gradient fill, top accent ridge, left notch, corner diamond pip, and vector glyph.
pub fn paint_stat_tile(
    painter: &egui::Painter,
    rect: egui::Rect,
    slot_idx: usize,
    value: &str,
    c: &ResolvedCitadel,
) {
    let accent = match slot_idx {
        0 => c.line_gold_bright,
        1 => c.accent_success,
        2 => c.decor_blue_accent,
        _ => c.line_gold_primary,
    };
    let top_fill = egui::Color32::from_rgb(0x1B, 0x1B, 0x2A);
    let bot_fill = egui::Color32::from_rgb(0x0F, 0x0E, 0x16);
    painter.add(chamfered_gradient_shape(
        rect,
        4.0,
        top_fill,
        top_fill,
        bot_fill,
        bot_fill,
        egui::Stroke::new(1.0, c.line_inner_wall),
    ));

    // Top accent ridge + left vertical notch + corner diamond pip.
    let ridge_col = egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 185);
    painter.line_segment(
        [
            egui::pos2(rect.left() + 8.0, rect.top() + 0.5),
            egui::pos2(rect.right() - 8.0, rect.top() + 0.5),
        ],
        egui::Stroke::new(1.0, ridge_col),
    );
    painter.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(rect.left() + 1.0, rect.top() + 9.0),
            egui::pos2(rect.left() + 3.5, rect.bottom() - 9.0),
        ),
        0.0,
        accent,
    );
    painter.add(diamond_shape(
        egui::pos2(rect.right() - 7.0, rect.bottom() - 7.0),
        1.9,
        1.9,
        accent,
        egui::Stroke::NONE,
    ));
    let bracket = egui::Color32::from_rgba_unmultiplied(
        c.line_gold_dim.r(),
        c.line_gold_dim.g(),
        c.line_gold_dim.b(),
        165,
    );
    painter.add(egui::Shape::line(
        vec![
            egui::pos2(rect.right() - 12.0, rect.bottom() - 1.0),
            egui::pos2(rect.right() - 4.0, rect.bottom() - 1.0),
            egui::pos2(rect.right() - 1.0, rect.bottom() - 4.0),
        ],
        egui::Stroke::new(1.0, bracket),
    ));

    // Minimal slot-specific vector glyph left of the value.
    let gc = egui::pos2(rect.left() + 16.0, rect.center().y);
    match slot_idx {
        0 => {
            painter.add(star4_shape(gc, 4.0, 4.0 * 0.25, accent));
        }
        1 => {
            painter.add(egui::Shape::closed_line(
                vec![
                    egui::pos2(gc.x, gc.y - 3.6),
                    egui::pos2(gc.x + 3.6, gc.y),
                    egui::pos2(gc.x, gc.y + 3.6),
                    egui::pos2(gc.x - 3.6, gc.y),
                ],
                egui::Stroke::new(1.0, accent),
            ));
            painter.circle_filled(gc, 1.1, accent);
        }
        2 => {
            for (dy, w) in [(-2.6_f32, 7.0_f32), (0.0, 5.5), (2.6, 4.0)] {
                painter.line_segment(
                    [
                        egui::pos2(gc.x - 3.5, gc.y + dy),
                        egui::pos2(gc.x - 3.5 + w, gc.y + dy),
                    ],
                    egui::Stroke::new(1.2, accent),
                );
            }
        }
        _ => {
            let nr = egui::Rect::from_center_size(gc, egui::vec2(6.5, 8.0));
            painter.rect_stroke(nr, 0.0, egui::Stroke::new(1.0, accent));
            painter.line_segment(
                [
                    egui::pos2(nr.left() + 1.5, nr.top() + 2.8),
                    egui::pos2(nr.right() - 1.5, nr.top() + 2.8),
                ],
                egui::Stroke::new(1.0, accent),
            );
            painter.line_segment(
                [
                    egui::pos2(nr.left() + 1.5, nr.top() + 5.2),
                    egui::pos2(nr.right() - 2.2, nr.top() + 5.2),
                ],
                egui::Stroke::new(1.0, accent),
            );
        }
    }

    let text_clip = rect.shrink2(egui::vec2(4.0, 2.0));
    painter.with_clip_rect(text_clip).text(
        egui::pos2(rect.left() + 27.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        value,
        egui::FontId::proportional(12.5),
        accent,
    );
}

/// Paints the recessed chamfered Dark-mode context preview card.
pub fn paint_preview_box_bg(painter: &egui::Painter, rect: egui::Rect, c: &ResolvedCitadel) {
    let pts = chamfered_points(rect, 4.0);
    painter.add(egui::Shape::convex_polygon(
        pts.to_vec(),
        c.input_bg,
        egui::Stroke::NONE,
    ));
    painter.add(egui::Shape::closed_line(
        pts.to_vec(),
        egui::Stroke::new(1.0, c.line_inner_wall),
    ));
}

/// Paints a chamfered gold-dim `+ tag` outline chip for Dark mode.
pub fn paint_add_tag_outline(painter: &egui::Painter, rect: egui::Rect, c: &ResolvedCitadel) {
    let pts = chamfered_points(rect, 2.5);
    painter.add(egui::Shape::closed_line(
        pts.to_vec(),
        egui::Stroke::new(1.0, c.line_gold_dim),
    ));
}
