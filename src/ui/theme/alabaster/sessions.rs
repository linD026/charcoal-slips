//! **Alabaster Citadel** procedural chrome for the Session Ledger window body
//! (**W2 Indexed CAD Ledger + Steel-Slate Header Strip**) and top-right
//! button-only **`Sessions`** chip with static left 3-bar accent meter.

use super::{
    AMBER_ACCENT, BORDER_STEEL_CYAN, CYAN_VIVID, OUTER_ICE_BLUE, SLATE_CARD_BORDER,
    SLATE_CYAN_ACCENT, SLATE_HEADER_BG, SLATE_SHADOW, SLATE_USER_BG,
};
use crate::ui::theme::{ResolvedCitadel, session_button_shell};
use eframe::egui;

/// Renders the button-only **Sessions** white orthogonal chip with the static 3-bar ascending
/// accent meter on the LEFT (no status indicator, no active session title, no `token`/count).
pub fn session_button(ui: &mut egui::Ui, active_open: bool, c: &ResolvedCitadel) -> egui::Response {
    session_button_shell(
        ui,
        36.0,
        82.0,
        24.0,
        c.text_primary,
        |painter, rect, hovered| {
            let bg = if active_open || hovered {
                egui::Color32::from_rgb(0xEE, 0xF6, 0xFF)
            } else {
                egui::Color32::WHITE
            };
            painter.rect_filled(rect, 0.0, bg);
            painter.rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(
                    1.0,
                    if active_open || hovered {
                        CYAN_VIVID
                    } else {
                        BORDER_STEEL_CYAN
                    },
                ),
            );
            painter.line_segment(
                [rect.left_top(), rect.right_top()],
                egui::Stroke::new(2.0, CYAN_VIVID),
            );
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(rect.right() - 4.0, rect.bottom() - 4.0),
                    egui::pos2(rect.right() - 1.0, rect.bottom() - 1.0),
                ),
                0.0,
                AMBER_ACCENT,
            );
            // Static 3-bar ascending accent meter on the LEFT.
            let base_y = rect.bottom() - 5.0;
            for (i, bh) in [4.0_f32, 7.0, 10.0].into_iter().enumerate() {
                let px = rect.left() + 8.0 + (i as f32) * 4.0;
                let col = if i < 2 { CYAN_VIVID } else { AMBER_ACCENT };
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(px, base_y - bh),
                        egui::pos2(px + 2.0, base_y),
                    ),
                    0.0,
                    col,
                );
            }
        },
    )
}

/// Paints one **W2 Indexed CAD Ledger** row (`01..04` left index column + sky-blue active wash).
pub fn paint_indexed_row_bg(
    painter: &egui::Painter,
    rect: egui::Rect,
    idx: usize,
    is_active: bool,
    is_selected: bool,
    is_pinned: bool,
    c: &ResolvedCitadel,
) {
    let idx_w = 28.0;
    let idx_rect = egui::Rect::from_min_max(
        rect.left_top(),
        egui::pos2(rect.left() + idx_w, rect.bottom()),
    );
    let body_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + idx_w, rect.top()),
        rect.right_bottom(),
    );

    painter.rect_filled(
        body_rect,
        0.0,
        if is_active {
            SLATE_USER_BG
        } else if is_selected {
            egui::Color32::from_rgb(0xEE, 0xF5, 0xFC)
        } else {
            egui::Color32::WHITE
        },
    );
    painter.rect_filled(
        idx_rect,
        0.0,
        if is_active {
            SLATE_HEADER_BG
        } else {
            egui::Color32::from_rgb(0xF3, 0xF7, 0xFB)
        },
    );
    if is_active {
        painter.line_segment(
            [rect.left_top(), rect.right_top()],
            egui::Stroke::new(1.5, CYAN_VIVID),
        );
        painter.rect_filled(
            egui::Rect::from_min_max(
                rect.left_top(),
                egui::pos2(rect.left() + 3.0, rect.bottom()),
            ),
            0.0,
            SLATE_CYAN_ACCENT,
        );
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(idx_rect.right() - 6.0, rect.top() + 3.0),
                egui::vec2(4.0, 4.0),
            ),
            0.0,
            AMBER_ACCENT,
        );
    } else {
        painter.line_segment(
            [idx_rect.right_top(), idx_rect.right_bottom()],
            egui::Stroke::new(1.0, c.line_inner_wall),
        );
        if is_pinned {
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(idx_rect.center().x - 2.0, rect.top() + 6.0),
                    egui::vec2(4.0, 4.0),
                ),
                0.0,
                AMBER_ACCENT,
            );
        }
    }
    painter.rect_stroke(rect, 0.0, egui::Stroke::new(0.8, c.line_inner_wall));
    painter.text(
        idx_rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("{:02}", idx + 1),
        egui::FontId::monospace(11.0),
        if is_active {
            egui::Color32::WHITE
        } else {
            c.text_muted
        },
    );
}

/// Paints the flush `#748BA3` steel-slate dossier header strip with `#38BDF8` seam and
/// 4-segment mint meter pips (no `ACTIVE` pill; title is edited inline on top of this strip).
pub fn paint_dossier_header_strip(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect, 0.0, SLATE_HEADER_BG);
    painter.rect_filled(
        egui::Rect::from_min_max(
            rect.left_top(),
            egui::pos2(rect.left() + 3.5, rect.bottom()),
        ),
        0.0,
        SLATE_CYAN_ACCENT,
    );
    painter.line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        egui::Stroke::new(1.5, SLATE_CYAN_ACCENT),
    );
    // 4-segment mint meter pips on far right.
    for i in 0..4 {
        let px = rect.right() - 10.0 - (i as f32) * 6.0;
        let col = if i < 3 {
            egui::Color32::from_rgb(0x4D, 0xC7, 0xA2)
        } else {
            OUTER_ICE_BLUE
        };
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(px - 3.0, rect.top() + 8.0),
                egui::pos2(px, rect.bottom() - 8.0),
            ),
            0.0,
            col,
        );
    }
}

/// Paints the unified white orthogonal dossier card frame with soft shadow (Light mode W2).
pub fn paint_dossier_card_frame(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect.translate(egui::vec2(2.0, 2.0)), 0.0, SLATE_SHADOW);
    painter.rect_filled(rect, 0.0, egui::Color32::WHITE);
    painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.0, SLATE_CARD_BORDER));
}

/// Paints the left steel-slate accent bar on the Light-mode search box.
pub fn paint_search_accent(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(
        egui::Rect::from_min_max(
            rect.left_top(),
            egui::pos2(rect.left() + 3.0, rect.bottom()),
        ),
        0.0,
        SLATE_HEADER_BG,
    );
}

/// Paints a bordered orthogonal Light-mode tag chip with centered `#tag` text (`amber` for `#pinned`).
pub fn paint_tag_chip(
    painter: &egui::Painter,
    rect: egui::Rect,
    label: &str,
    font: egui::FontId,
    is_gold: bool,
    c: &ResolvedCitadel,
) {
    let fg = if is_gold {
        egui::Color32::from_rgb(0xC6, 0x8B, 0x2C)
    } else {
        c.decor_blue_accent
    };
    painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(0xF4, 0xF8, 0xFD));
    painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.0, c.line_inner_wall));
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, fg);
}

/// Paints one decorated Light-mode orthogonal blueprint stat tile (`token`, age, messages, notes)
/// with left accent bar, corner micro-pips, subtle hairline tick, and vector glyph.
pub fn paint_stat_tile(
    painter: &egui::Painter,
    rect: egui::Rect,
    slot_idx: usize,
    value: &str,
    c: &ResolvedCitadel,
) {
    let (bar_col, fg) = match slot_idx {
        0 => (AMBER_ACCENT, egui::Color32::from_rgb(0xC6, 0x8B, 0x2C)),
        1 => (
            egui::Color32::from_rgb(0x14, 0xA8, 0x75),
            egui::Color32::from_rgb(0x14, 0xA8, 0x75),
        ),
        2 => (SLATE_CYAN_ACCENT, c.decor_blue_accent),
        _ => (SLATE_HEADER_BG, egui::Color32::from_rgb(0x33, 0x4E, 0x68)),
    };
    painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(0xF3, 0xF7, 0xFB));
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, egui::Color32::from_rgb(0xD4, 0xE1, 0xED)),
    );
    painter.rect_filled(
        egui::Rect::from_min_max(
            rect.left_top(),
            egui::pos2(rect.left() + 3.0, rect.bottom()),
        ),
        0.0,
        bar_col,
    );
    // Top-right corner square pip + faint secondary dot + bottom-right L-tick.
    painter.rect_filled(
        egui::Rect::from_min_size(
            egui::pos2(rect.right() - 6.0, rect.top() + 3.0),
            egui::vec2(3.5, 3.5),
        ),
        0.0,
        bar_col,
    );
    painter.rect_filled(
        egui::Rect::from_min_size(
            egui::pos2(rect.right() - 10.5, rect.top() + 4.0),
            egui::vec2(2.0, 2.0),
        ),
        0.0,
        OUTER_ICE_BLUE,
    );
    painter.add(egui::Shape::line(
        vec![
            egui::pos2(rect.right() - 8.0, rect.bottom() - 1.0),
            egui::pos2(rect.right() - 1.0, rect.bottom() - 1.0),
            egui::pos2(rect.right() - 1.0, rect.bottom() - 8.0),
        ],
        egui::Stroke::new(1.0, BORDER_STEEL_CYAN),
    ));

    // Minimal vector glyph left of the value.
    let gc = egui::pos2(rect.left() + 14.0, rect.center().y);
    match slot_idx {
        0 => {
            let by = gc.y + 4.0;
            for (i, bh) in [3.5_f32, 6.0, 8.5].into_iter().enumerate() {
                let px = gc.x - 4.0 + (i as f32) * 3.0;
                painter.rect_filled(
                    egui::Rect::from_min_max(egui::pos2(px, by - bh), egui::pos2(px + 1.8, by)),
                    0.0,
                    bar_col,
                );
            }
        }
        1 => {
            let cr = egui::Rect::from_center_size(gc, egui::vec2(7.0, 7.0));
            painter.rect_stroke(cr, 0.0, egui::Stroke::new(1.0, bar_col));
            painter.line_segment(
                [gc, egui::pos2(gc.x, gc.y - 2.3)],
                egui::Stroke::new(1.0, bar_col),
            );
            painter.line_segment(
                [gc, egui::pos2(gc.x + 2.2, gc.y)],
                egui::Stroke::new(1.0, bar_col),
            );
        }
        2 => {
            for (dy, w) in [(-2.2_f32, 7.0_f32), (0.5, 5.5), (3.0, 3.8)] {
                painter.line_segment(
                    [
                        egui::pos2(gc.x - 3.5, gc.y + dy),
                        egui::pos2(gc.x - 3.5 + w, gc.y + dy),
                    ],
                    egui::Stroke::new(1.2, bar_col),
                );
            }
        }
        _ => {
            let nr = egui::Rect::from_center_size(gc, egui::vec2(6.5, 8.0));
            painter.rect_stroke(nr, 0.0, egui::Stroke::new(1.0, bar_col));
            painter.rect_filled(
                egui::Rect::from_min_size(nr.left_top(), egui::vec2(nr.width(), 2.2)),
                0.0,
                bar_col,
            );
        }
    }

    let text_clip = rect.shrink2(egui::vec2(4.0, 2.0));
    painter.with_clip_rect(text_clip).text(
        egui::pos2(rect.left() + 24.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        value,
        egui::FontId::proportional(12.2),
        fg,
    );
}

/// Paints the 20-segment technical token meter bar inside the W2 dossier inspector.
pub fn paint_token_meter_bar(painter: &egui::Painter, rect: egui::Rect, ratio: f32) {
    let segs = 20usize;
    let gap = 2.0;
    let seg_w = ((rect.width() - gap * (segs as f32 - 1.0)) / (segs as f32)).max(2.0);
    let filled = (ratio.clamp(0.0, 1.0) * segs as f32).round() as usize;
    for i in 0..segs {
        let x0 = rect.left() + (i as f32) * (seg_w + gap);
        let col = if i < filled {
            if i < 12 { CYAN_VIVID } else { AMBER_ACCENT }
        } else {
            egui::Color32::from_rgb(0xE2, 0xEB, 0xF5)
        };
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(x0, rect.top()),
                egui::pos2(x0 + seg_w, rect.bottom()),
            ),
            0.0,
            col,
        );
    }
}

/// Paints a subtle cyan-notched light preview card frame.
pub fn paint_preview_card_bg(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(0xF3, 0xF7, 0xFB));
    painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.0, SLATE_CARD_BORDER));
    painter.rect_filled(
        egui::Rect::from_min_max(
            rect.left_top(),
            egui::pos2(rect.left() + 3.0, rect.bottom()),
        ),
        0.0,
        SLATE_CYAN_ACCENT,
    );
}
