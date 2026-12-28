//! **Gilded Bastion Dark** AI Chat backdrop, double-line gold chamfered card frames,
//! filigree section dividers, fortified composer chrome, and crimson diamond action chips.

use super::{ResolvedCitadel, ThemeAssets, chamfered_gradient_shape, chamfered_points, lerp_color};
use eframe::egui;

/// Paints the split AI Chat decorative backdrop (`figs/chat_left.png` + `figs/chat_right.png`).
pub fn paint_chat_backdrop(ui: &egui::Ui, rect: egui::Rect, c: &ResolvedCitadel) {
    let assets = ThemeAssets::get_for(ui.ctx(), c.is_dark);
    assets.draw_chat_backdrop(
        ui.painter(),
        rect,
        c.constellation_opacity * 0.85,
        c.constellation_opacity,
    );
}

/// Appends four crisp L/chamfer corner bracket accents onto `shapes` for a fortified card.
fn push_corner_brackets(
    shapes: &mut Vec<egui::Shape>,
    rect: egui::Rect,
    cut: f32,
    arm: f32,
    stroke: egui::Stroke,
) {
    let max_arm = (rect.width().min(rect.height()) * 0.22).max(0.0);
    let arm = arm.clamp(0.0, max_arm);
    if arm < 2.0 {
        return;
    }
    let pts = chamfered_points(rect, cut);
    // Walk each chamfer segment with short straight bracket arms along adjacent edges:
    // Top-left (pts[7] -> pts[0]), top-right (pts[1] -> pts[2]),
    // bottom-right (pts[3] -> pts[4]), bottom-left (pts[5] -> pts[6]).
    let corners = [
        [
            egui::pos2(pts[7].x, pts[7].y + arm),
            pts[7],
            pts[0],
            egui::pos2(pts[0].x + arm, pts[0].y),
        ],
        [
            egui::pos2(pts[1].x - arm, pts[1].y),
            pts[1],
            pts[2],
            egui::pos2(pts[2].x, pts[2].y + arm),
        ],
        [
            egui::pos2(pts[3].x, pts[3].y - arm),
            pts[3],
            pts[4],
            egui::pos2(pts[4].x - arm, pts[4].y),
        ],
        [
            egui::pos2(pts[5].x + arm, pts[5].y),
            pts[5],
            pts[6],
            egui::pos2(pts[6].x, pts[6].y - arm),
        ],
    ];
    for poly in corners {
        shapes.push(egui::Shape::line(poly.to_vec(), stroke));
    }
}

/// Paints a compact vector 4-point star diamond (`✦`) without relying on font glyphs.
fn paint_diamond_pip(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    color: egui::Color32,
) {
    let r = radius.max(1.5);
    let inner = r * 0.36;
    let pts = vec![
        egui::pos2(center.x, center.y - r),
        egui::pos2(center.x + inner, center.y - inner),
        egui::pos2(center.x + r, center.y),
        egui::pos2(center.x + inner, center.y + inner),
        egui::pos2(center.x, center.y + r),
        egui::pos2(center.x - inner, center.y + inner),
        egui::pos2(center.x - r, center.y),
        egui::pos2(center.x - inner, center.y - inner),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
}

/// Appends a vector 4-point star diamond (`✦`) into a deferred `Shape::Vec`.
fn push_diamond_pip(
    shapes: &mut Vec<egui::Shape>,
    center: egui::Pos2,
    radius: f32,
    color: egui::Color32,
) {
    let r = radius.max(1.5);
    let inner = r * 0.36;
    let pts = vec![
        egui::pos2(center.x, center.y - r),
        egui::pos2(center.x + inner, center.y - inner),
        egui::pos2(center.x + r, center.y),
        egui::pos2(center.x + inner, center.y + inner),
        egui::pos2(center.x, center.y + r),
        egui::pos2(center.x - inner, center.y + inner),
        egui::pos2(center.x - r, center.y),
        egui::pos2(center.x - inner, center.y - inner),
    ];
    shapes.push(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
}

/// Builds a solid 45-degree chamfered card with double-line gold frame and corner brackets
/// for `You`, `Assistant`, or welcome chat cards.
pub fn chat_card_shape(
    rect: egui::Rect,
    fill: egui::Color32,
    border: egui::Color32,
    c: &ResolvedCitadel,
) -> egui::Shape {
    let cut = c.chamfer_chat_card_px;
    let outer_col = lerp_color(c.line_gold_dim, border, 0.85);
    let mut shapes = vec![chamfered_gradient_shape(
        rect,
        cut,
        fill,
        fill,
        fill,
        fill,
        egui::Stroke::new(1.0, outer_col),
    )];

    let inner_rect = rect.shrink(3.0);
    if inner_rect.width() > 14.0 && inner_rect.height() > 14.0 {
        let inner_cut = (cut - 1.5).max(1.5);
        let inner_col = lerp_color(fill, outer_col, 0.48);
        shapes.push(egui::Shape::closed_line(
            chamfered_points(inner_rect, inner_cut).to_vec(),
            egui::Stroke::new(0.85, inner_col),
        ));
    }

    let corner_col = if c.is_dark {
        egui::Color32::from_rgba_unmultiplied(
            c.line_gold_bright.r(),
            c.line_gold_bright.g(),
            c.line_gold_bright.b(),
            180,
        )
    } else {
        c.accent_warm
    };
    push_corner_brackets(
        &mut shapes,
        rect,
        cut,
        8.0,
        egui::Stroke::new(1.25, corner_col),
    );
    egui::Shape::Vec(shapes)
}

/// Builds the centered beveled filigree ribbon plaque (used both on dividers and atop the composer).
fn push_filigree_plaque(
    shapes: &mut Vec<egui::Shape>,
    painter: &egui::Painter,
    center: egui::Pos2,
    label: &str,
    text_color: egui::Color32,
    c: &ResolvedCitadel,
    max_width: f32,
) -> f32 {
    let font_id = egui::FontId::proportional(9.5);
    let galley = painter.layout_no_wrap(label.to_string(), font_id, text_color);
    let pip_gap = 10.0;
    let pad_x = 12.0;
    let desired_w = galley.size().x + (pad_x + pip_gap) * 2.0;
    let plaque_w = desired_w.min(max_width.max(48.0));
    let plaque_h = 16.0;
    let plaque_rect = egui::Rect::from_center_size(center, egui::vec2(plaque_w, plaque_h));

    let border_col = lerp_color(c.line_gold_dim, c.line_gold_primary, 0.85);
    shapes.push(chamfered_gradient_shape(
        plaque_rect,
        4.0,
        c.sidebar_grad[0],
        c.sidebar_grad[0],
        c.sidebar_grad[1],
        c.sidebar_grad[1],
        egui::Stroke::new(1.0, border_col),
    ));

    let pip_r = 3.2;
    let pip_col = if c.is_dark {
        c.line_gold_bright
    } else {
        c.accent_warm
    };
    push_diamond_pip(
        shapes,
        egui::pos2(plaque_rect.left() + 9.0, center.y),
        pip_r,
        pip_col,
    );
    push_diamond_pip(
        shapes,
        egui::pos2(plaque_rect.right() - 9.0, center.y),
        pip_r,
        pip_col,
    );

    let text_pos = egui::pos2(
        center.x - galley.size().x * 0.5,
        center.y - galley.size().y * 0.5,
    );
    shapes.push(egui::Shape::galley(text_pos, galley, text_color));
    plaque_w
}

/// Paints a centered beveled gold filigree divider (`✦ TURN X · N token ✦` or `✦ CONVERSATION ✦`)
/// spanning the full available width beneath each Assistant card.
pub fn paint_filigree_divider(ui: &mut egui::Ui, label: &str, c: &ResolvedCitadel) {
    let w = ui.available_width().max(80.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 20.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let cy = rect.center().y;
    let mut shapes = Vec::with_capacity(8);

    // Measure plaque first via a temporary Vec so horizontal hairlines stop flush at its edges.
    let mut plaque_shapes = Vec::new();
    let divider_text_col = if c.is_dark {
        c.line_gold_bright
    } else {
        c.text_secondary
    };
    let plaque_w = push_filigree_plaque(
        &mut plaque_shapes,
        ui.painter(),
        rect.center(),
        label,
        divider_text_col,
        c,
        (w - 24.0).max(48.0),
    );
    let left_end = (rect.center().x - plaque_w * 0.5 - 2.0).max(rect.left() + 4.0);
    let right_start = (rect.center().x + plaque_w * 0.5 + 2.0).min(rect.right() - 4.0);
    let dim = c.line_gold_dim;
    let bright = c.line_gold_primary;
    let stroke_l = egui::Stroke::new(1.0, dim);
    if left_end > rect.left() + 6.0 {
        shapes.push(egui::Shape::line_segment(
            [egui::pos2(rect.left() + 4.0, cy), egui::pos2(left_end, cy)],
            stroke_l,
        ));
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2((left_end - 22.0).max(rect.left() + 4.0), cy),
                egui::pos2(left_end, cy),
            ],
            egui::Stroke::new(1.0, bright),
        ));
    }
    if rect.right() - 6.0 > right_start {
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(right_start, cy),
                egui::pos2(rect.right() - 4.0, cy),
            ],
            stroke_l,
        ));
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(right_start, cy),
                egui::pos2((right_start + 22.0).min(rect.right() - 4.0), cy),
            ],
            egui::Stroke::new(1.0, bright),
        ));
    }

    shapes.extend(plaque_shapes);
    ui.painter().add(egui::Shape::Vec(shapes));
}

/// Paints the stepped gold horizontal boundary with corner brackets and a centered upward
/// diamond apex separating the scrollable middle chat timeline from the bottom composer.
pub fn paint_chat_section_boundary(ui: &mut egui::Ui, c: &ResolvedCitadel) {
    let w = ui.available_width().max(80.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 12.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let y = rect.bottom() - 3.5;
    let cx = rect.center().x;
    let l = rect.left() + 1.0;
    let r = rect.right() - 1.0;
    let dim_stroke = egui::Stroke::new(1.0, c.line_gold_dim);
    let gold_stroke = egui::Stroke::new(1.15, c.line_gold_primary);
    let mut shapes = Vec::with_capacity(8);

    // Subtle stepped wings framing left and right corners.
    shapes.push(egui::Shape::line(
        vec![
            egui::pos2(l, y - 5.0),
            egui::pos2(l + 5.0, y),
            egui::pos2(cx - 18.0, y),
        ],
        dim_stroke,
    ));
    shapes.push(egui::Shape::line(
        vec![
            egui::pos2(cx + 18.0, y),
            egui::pos2(r - 5.0, y),
            egui::pos2(r, y - 5.0),
        ],
        dim_stroke,
    ));

    // Centered chevron crest + crisp gold diamond apex.
    shapes.push(egui::Shape::line(
        vec![
            egui::pos2(cx - 18.0, y),
            egui::pos2(cx - 9.0, y),
            egui::pos2(cx, y - 6.0),
            egui::pos2(cx + 9.0, y),
            egui::pos2(cx + 18.0, y),
        ],
        gold_stroke,
    ));
    push_diamond_pip(
        &mut shapes,
        egui::pos2(cx, y - 1.0),
        3.0,
        c.line_gold_bright,
    );
    push_diamond_pip(
        &mut shapes,
        egui::pos2(l + 6.0, y - 2.0),
        2.0,
        c.line_gold_primary,
    );
    push_diamond_pip(
        &mut shapes,
        egui::pos2(r - 6.0, y - 2.0),
        2.0,
        c.line_gold_primary,
    );

    ui.painter().add(egui::Shape::Vec(shapes));
}

/// Populates a pre-allocated background `ShapeIdx` for the fortified bottom prompt box:
/// recessed fill, double-line gold chamfered frame, corner brackets, and centered top
/// filigree status ribbon (`READY`, `STREAMING...`, or `SELECTION ATTACHED`).
pub fn paint_composer_frame(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    rect: egui::Rect,
    badge_text: &str,
    badge_color: egui::Color32,
    c: &ResolvedCitadel,
) {
    let box_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left(), rect.top() + 7.0),
        rect.right_bottom(),
    );
    if !box_rect.is_positive() {
        return;
    }

    let cut = c.chamfer_chat_card_px;
    let mut shapes = vec![chamfered_gradient_shape(
        box_rect,
        cut,
        c.input_bg,
        c.input_bg,
        c.input_bg,
        c.input_bg,
        egui::Stroke::new(1.0, c.line_gold_primary),
    )];

    let inner_rect = box_rect.shrink(3.0);
    if inner_rect.width() > 14.0 && inner_rect.height() > 14.0 {
        let inner_col = lerp_color(c.input_bg, c.line_gold_dim, 0.72);
        shapes.push(egui::Shape::closed_line(
            chamfered_points(inner_rect, (cut - 1.5).max(1.5)).to_vec(),
            egui::Stroke::new(0.85, inner_col),
        ));
    }

    let composer_corner = if c.is_dark {
        c.line_gold_bright
    } else {
        c.accent_warm
    };
    push_corner_brackets(
        &mut shapes,
        box_rect,
        cut,
        8.0,
        egui::Stroke::new(1.25, composer_corner),
    );

    let ribbon_center = egui::pos2(box_rect.center().x, box_rect.top());
    push_filigree_plaque(
        &mut shapes,
        painter,
        ribbon_center,
        badge_text,
        badge_color,
        c,
        (box_rect.width() - 28.0).max(60.0),
    );

    painter.set(slot, egui::Shape::Vec(shapes));
}

/// Renders a crimson chamfered quick-action chip (`Grammar`, `Compress`) with a leading
/// vector 4-point `✦` diamond under **Gilded Bastion Dark**, falling back to `egui::Button`
/// in Light mode.
pub fn crimson_chip_button(
    ui: &mut egui::Ui,
    text: &str,
    enabled: bool,
    citadel: Option<&ResolvedCitadel>,
) -> egui::Response {
    let Some(c) = citadel else {
        return ui.add_enabled(enabled, egui::Button::new(text));
    };

    let font_id = egui::FontId::proportional(11.5);
    let fg = if enabled {
        c.text_primary
    } else {
        c.text_muted
    };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font_id, fg);
    let pad_x = 8.0;
    let pad_y = 3.5;
    let pip_space = 11.0;
    let desired = egui::vec2(
        (galley.size().x + pip_space + pad_x * 2.0).ceil(),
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
        let (tl, br, stroke_col, pip_col) = if !enabled {
            (
                c.sidebar_grad[0],
                c.sidebar_grad[1],
                c.line_control,
                c.text_muted,
            )
        } else if c.is_dark {
            let (t, b) = if resp.is_pointer_button_down_on() {
                (c.button_primary_grad[1], c.button_primary_grad[1])
            } else if resp.hovered() {
                (
                    lerp_color(c.button_primary_grad[0], egui::Color32::WHITE, 0.14),
                    c.button_primary_grad[0],
                )
            } else {
                (c.button_primary_grad[0], c.button_primary_grad[1])
            };
            let s = if resp.hovered() {
                c.line_gold_bright
            } else {
                lerp_color(c.line_gold_dim, c.line_gold_primary, 0.72)
            };
            (t, b, s, c.line_gold_bright)
        } else {
            // Alabaster Citadel: pale ice-cyan bordered quick-action chips with cyan diamond pip.
            let fill = if resp.is_pointer_button_down_on() {
                c.decor_blue_fill
            } else if resp.hovered() {
                egui::Color32::from_rgb(0xE0, 0xF1, 0xFF)
            } else {
                egui::Color32::from_rgb(0xEE, 0xF6, 0xFF)
            };
            let s = if resp.hovered() {
                c.line_gold_bright
            } else {
                c.line_gold_primary
            };
            (fill, fill, s, c.line_gold_bright)
        };
        ui.painter().add(chamfered_gradient_shape(
            rect,
            4.0,
            tl,
            tl,
            br,
            br,
            egui::Stroke::new(1.0, stroke_col),
        ));
        paint_diamond_pip(
            ui.painter(),
            egui::pos2(rect.left() + pad_x + 3.0, rect.center().y),
            3.3,
            pip_col,
        );
        let text_pos = egui::pos2(
            rect.left() + pad_x + pip_space,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, fg);
    }
    resp
}

/// Paints the compact gold top divider separating Composer (Section 1) from the Footer Strip.
pub fn paint_footer_strip_divider(ui: &mut egui::Ui, c: &ResolvedCitadel) {
    let w = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 6.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let y = rect.center().y;
    let stroke = egui::Stroke::new(1.0, c.line_gold_dim);
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        stroke,
    );
    paint_diamond_pip(
        ui.painter(),
        egui::pos2(rect.left() + 4.0, y),
        2.0,
        c.line_gold_primary,
    );
    paint_diamond_pip(
        ui.painter(),
        egui::pos2(rect.right() - 4.0, y),
        2.0,
        c.line_gold_primary,
    );
}

/// Paints a subtle antique-gold corner flourish on the right end of the right-panel tab strip
/// (pure geometric ornament with zero placeholder text).
pub fn paint_right_tab_flourish(painter: &egui::Painter, rect: egui::Rect, c: &ResolvedCitadel) {
    if rect.width() < 28.0 {
        return;
    }
    let r = rect.right() - 2.0;
    let cy = rect.center().y;
    let l = (r - 24.0).max(rect.left() + 4.0);
    painter.line_segment(
        [egui::pos2(l, cy), egui::pos2(r - 7.0, cy)],
        egui::Stroke::new(1.0, c.line_gold_dim),
    );
    paint_diamond_pip(painter, egui::pos2(r - 3.0, cy), 2.8, c.line_gold_primary);
}
