//! Shared theme-aware UI color palette, pill badges, and formatting helpers.
//!
//! Reused across `src/ui/panels/tabs/ai_chat/` and `src/ui/windows/tools.rs` so
//! dark/light contrast, badge geometry, and duration formatting stay consistent.

use crate::CCslipsApp;
use crate::config::{CitadelTheme, parse_hex};
use crate::ui::markdown::MarkdownStyle;
use eframe::egui;

/// Pre-parsed colors and geometry metrics for the **Gilded Bastion Dark** theme.
#[derive(Clone, Copy, Debug)]
pub struct ResolvedCitadel {
    pub pane_gap_px: f32,
    pub outer_border_px: f32,
    pub moat_trench_px: f32,
    pub inner_border_px: f32,
    pub chamfer_pane_px: f32,
    pub chamfer_modal_px: f32,
    pub chamfer_button_primary_px: f32,
    pub chamfer_tab_active_px: f32,
    pub chamfer_chat_card_px: f32,
    pub chamfer_input_px: f32,
    pub modal_crest_width_px: f32,
    pub modal_crest_height_px: f32,
    pub constellation_opacity: f32,
    pub moat_bg: egui::Color32,
    pub input_bg: egui::Color32,
    pub toolbar_grad: [egui::Color32; 3],
    pub sidebar_grad: [egui::Color32; 2],
    pub citadel_grad: [egui::Color32; 2],
    pub keep_modal_grad: [egui::Color32; 2],
    pub button_primary_grad: [egui::Color32; 2],
    pub line_gold_primary: egui::Color32,
    pub line_gold_bright: egui::Color32,
    pub line_gold_dim: egui::Color32,
    pub line_inner_wall: egui::Color32,
    pub line_control: egui::Color32,
    pub decor_blue_line: egui::Color32,
    pub decor_blue_accent: egui::Color32,
    pub decor_blue_fill: egui::Color32,
    pub accent_crimson: egui::Color32,
    pub accent_success: egui::Color32,
    pub accent_success_bg: egui::Color32,
    pub text_primary: egui::Color32,
    pub text_secondary: egui::Color32,
    pub text_muted: egui::Color32,
    pub chat_user_bg: egui::Color32,
    pub chat_assistant_bg: egui::Color32,
}

impl ResolvedCitadel {
    /// Parses a [`CitadelTheme`] into GPU-ready `Color32` values once per frame/palette build.
    pub fn from_config(cfg: &CitadelTheme) -> Self {
        Self {
            pane_gap_px: cfg.pane_gap_px.max(0.0),
            outer_border_px: cfg.outer_border_px.max(0.5),
            moat_trench_px: cfg.moat_trench_px.max(0.0),
            inner_border_px: cfg.inner_border_px.max(0.5),
            chamfer_pane_px: cfg.chamfer_pane_px.max(0.0),
            chamfer_modal_px: cfg.chamfer_modal_px.max(0.0),
            chamfer_button_primary_px: cfg.chamfer_button_primary_px.max(0.0),
            chamfer_tab_active_px: cfg.chamfer_tab_active_px.max(0.0),
            chamfer_chat_card_px: cfg.chamfer_chat_card_px.max(0.0),
            chamfer_input_px: cfg.chamfer_input_px.max(0.0),
            modal_crest_width_px: cfg.modal_crest_width_px.max(0.0),
            modal_crest_height_px: cfg.modal_crest_height_px.max(0.0),
            constellation_opacity: cfg.constellation_opacity.clamp(0.0, 0.5),
            moat_bg: parse_hex(&cfg.moat_bg),
            input_bg: parse_hex(&cfg.input_bg),
            toolbar_grad: [
                parse_hex(&cfg.toolbar_gradient[0]),
                parse_hex(&cfg.toolbar_gradient[1]),
                parse_hex(&cfg.toolbar_gradient[2]),
            ],
            sidebar_grad: [
                parse_hex(&cfg.sidebar_gradient[0]),
                parse_hex(&cfg.sidebar_gradient[1]),
            ],
            citadel_grad: [
                parse_hex(&cfg.citadel_gradient[0]),
                parse_hex(&cfg.citadel_gradient[1]),
            ],
            keep_modal_grad: [
                parse_hex(&cfg.keep_modal_gradient[0]),
                parse_hex(&cfg.keep_modal_gradient[1]),
            ],
            button_primary_grad: [
                parse_hex(&cfg.button_primary_gradient[0]),
                parse_hex(&cfg.button_primary_gradient[1]),
            ],
            line_gold_primary: parse_hex(&cfg.line_gold_primary),
            line_gold_bright: parse_hex(&cfg.line_gold_bright),
            line_gold_dim: parse_hex(&cfg.line_gold_dim),
            line_inner_wall: parse_hex(&cfg.line_inner_wall),
            line_control: parse_hex(&cfg.line_control),
            decor_blue_line: parse_hex(&cfg.decor_blue_line),
            decor_blue_accent: parse_hex(&cfg.decor_blue_accent),
            decor_blue_fill: parse_hex(&cfg.decor_blue_fill),
            accent_crimson: parse_hex(&cfg.accent_crimson),
            accent_success: parse_hex(&cfg.accent_success),
            accent_success_bg: parse_hex(&cfg.accent_success_bg),
            text_primary: parse_hex(&cfg.text_primary),
            text_secondary: parse_hex(&cfg.text_secondary),
            text_muted: parse_hex(&cfg.text_muted),
            chat_user_bg: parse_hex(&cfg.chat_user_bg),
            chat_assistant_bg: parse_hex(&cfg.chat_assistant_bg),
        }
    }
}

/// High-contrast surface and semantic color palette derived from the active theme.
#[derive(Clone, Copy, Debug)]
pub struct UiPalette {
    pub body: egui::Color32,
    pub muted: egui::Color32,
    pub user_bubble_bg: egui::Color32,
    pub user_bubble_border: egui::Color32,
    pub assistant_bg: egui::Color32,
    pub assistant_border: egui::Color32,
    pub panel_bg: egui::Color32,
    pub subtle_bg: egui::Color32,
    pub err: egui::Color32,
    pub succ: egui::Color32,
    pub info: egui::Color32,
    pub warn: egui::Color32,
    pub citadel: Option<ResolvedCitadel>,
}

impl UiPalette {
    /// Builds a [`UiPalette`] from the app's active theme and dark/light mode setting.
    pub fn from_app(app: &CCslipsApp) -> Self {
        let theme = app.config.ui.active_theme();
        let term = &theme.terminal;
        let (err, succ, info, warn) = (
            parse_hex(&term.error),
            parse_hex(&term.success),
            parse_hex(&term.info),
            parse_hex(&term.warning),
        );
        let citadel_opt = theme
            .citadel
            .as_ref()
            .map(ResolvedCitadel::from_config)
            .or_else(|| {
                app.config
                    .ui
                    .dark_mode
                    .then(|| ResolvedCitadel::from_config(&CitadelTheme::gilded_bastion()))
            });
        if let Some(c) = citadel_opt {
            Self {
                body: c.text_primary,
                muted: c.text_secondary,
                user_bubble_bg: c.chat_user_bg,
                user_bubble_border: c.decor_blue_line,
                assistant_bg: c.chat_assistant_bg,
                assistant_border: c.line_gold_dim,
                panel_bg: c.sidebar_grad[0],
                subtle_bg: c.input_bg,
                err,
                succ: c.accent_success,
                info: c.decor_blue_accent,
                warn: c.line_gold_bright,
                citadel: Some(c),
            }
        } else {
            Self {
                body: egui::Color32::from_rgb(24, 28, 34),
                muted: egui::Color32::from_rgb(80, 88, 98),
                user_bubble_bg: egui::Color32::from_rgb(224, 238, 255),
                user_bubble_border: egui::Color32::from_rgb(160, 196, 238),
                assistant_bg: egui::Color32::from_rgb(246, 248, 250),
                assistant_border: egui::Color32::from_rgb(212, 218, 226),
                panel_bg: egui::Color32::from_rgb(240, 243, 247),
                subtle_bg: egui::Color32::from_rgb(232, 236, 242),
                err,
                succ,
                info,
                warn,
                citadel: None,
            }
        }
    }

    /// Derives a [`MarkdownStyle`] matching this palette at the requested font size.
    pub fn markdown_style(&self, font_size: f32) -> MarkdownStyle {
        if let Some(c) = self.citadel {
            // Exact Section 3 Markdown preview tokens for **Gilded Bastion Dark**.
            MarkdownStyle {
                font_size,
                body: egui::Color32::from_rgb(0xE6, 0xE1, 0xD9),
                muted: c.text_secondary,
                h1: egui::Color32::from_rgb(0xF5, 0xEF, 0xE6),
                heading: c.line_gold_bright,
                bold: egui::Color32::from_rgb(0xF4, 0xE1, 0xB3),
                accent: c.line_gold_primary,
                nested_accent: c.decor_blue_line,
                quote_accent: egui::Color32::from_rgb(0x5B, 0x7D, 0xB8),
                quote_bg: egui::Color32::from_rgba_unmultiplied(0x4D, 0x6A, 0x9E, 20),
                code_fg: c.line_gold_bright,
                code_bg: egui::Color32::from_rgb(0x1E, 0x1D, 0x28),
                block_bg: egui::Color32::from_rgb(0x10, 0x0F, 0x17),
                border: egui::Color32::from_rgb(0x2C, 0x29, 0x3A),
                table_header_bg: egui::Color32::from_rgb(0x1D, 0x1B, 0x28),
                table_stripe_bg: egui::Color32::from_rgb(0x13, 0x12, 0x1B),
            }
        } else {
            MarkdownStyle {
                font_size,
                body: self.body,
                muted: self.muted,
                h1: self.body,
                heading: self.info,
                bold: self.info,
                accent: self.succ,
                nested_accent: self.muted,
                quote_accent: self.succ,
                quote_bg: self.subtle_bg,
                code_fg: self.warn,
                code_bg: self.subtle_bg,
                block_bg: self.subtle_bg,
                border: self.assistant_border,
                table_header_bg: self.subtle_bg,
                table_stripe_bg: self.subtle_bg.linear_multiply(0.35),
            }
        }
    }
}

/// Returns the 8 vertices of a clockwise 45-degree chamfered rectangle clamped to fit `rect`.
pub fn chamfered_points(rect: egui::Rect, cut: f32) -> [egui::Pos2; 8] {
    let max_cut = (rect.width().min(rect.height()) * 0.45).max(0.0);
    let c = cut.clamp(0.0, max_cut);
    let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    [
        egui::pos2(l + c, t),
        egui::pos2(r - c, t),
        egui::pos2(r, t + c),
        egui::pos2(r, b - c),
        egui::pos2(r - c, b),
        egui::pos2(l + c, b),
        egui::pos2(l, b - c),
        egui::pos2(l, t + c),
    ]
}

/// Returns the 6 vertices of a clockwise rectangle with independent 45-degree chamfered
/// top-left and top-right corners and a flat bottom edge.
pub fn top_chamfered_points_asym(
    rect: egui::Rect,
    left_cut: f32,
    right_cut: f32,
) -> [egui::Pos2; 6] {
    let max_w = (rect.width() * 0.45).max(0.0);
    let max_h = (rect.height() * 0.85).max(0.0);
    let lc = left_cut.clamp(0.0, max_w.min(max_h));
    let rc = right_cut.clamp(0.0, max_w.min(max_h));
    let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    [
        egui::pos2(l + lc, t),
        egui::pos2(r - rc, t),
        egui::pos2(r, t + rc),
        egui::pos2(r, b),
        egui::pos2(l, b),
        egui::pos2(l, t + lc),
    ]
}

/// Linearly interpolates between two `Color32` values (`t` clamped to `0.0..=1.0`).
pub fn lerp_color(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| ((x as f32) + ((y as f32) - (x as f32)) * t).round() as u8;
    egui::Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

fn bilinear_color(
    tl: egui::Color32,
    tr: egui::Color32,
    bl: egui::Color32,
    br: egui::Color32,
    u: f32,
    v: f32,
) -> egui::Color32 {
    lerp_color(lerp_color(tl, tr, u), lerp_color(bl, br, u), v)
}

/// Builds a filled chamfered polygon `egui::Shape` with smooth bilinear gradient vertex colors
/// and an optional perimeter stroke.
#[allow(clippy::too_many_arguments)]
pub fn chamfered_gradient_shape(
    rect: egui::Rect,
    cut: f32,
    tl: egui::Color32,
    tr: egui::Color32,
    bl: egui::Color32,
    br: egui::Color32,
    stroke: egui::Stroke,
) -> egui::Shape {
    let pts = chamfered_points(rect, cut);
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let mut mesh = egui::Mesh::default();
    let center = rect.center();
    mesh.colored_vertex(center, bilinear_color(tl, tr, bl, br, 0.5, 0.5));
    for p in pts {
        let u = (p.x - rect.left()) / w;
        let v = (p.y - rect.top()) / h;
        mesh.colored_vertex(p, bilinear_color(tl, tr, bl, br, u, v));
    }
    for i in 0u32..8 {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 8);
    }
    let mut shapes = vec![egui::Shape::mesh(mesh)];
    if stroke.width > 0.0 && stroke.color.a() > 0 {
        shapes.push(egui::Shape::closed_line(pts.to_vec(), stroke));
    }
    egui::Shape::Vec(shapes)
}

/// Paints a vertical linear gradient inside a rectangle using a single `egui::Mesh`.
pub fn paint_vertical_gradient(
    painter: &egui::Painter,
    rect: egui::Rect,
    top: egui::Color32,
    bot: egui::Color32,
) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bot);
    mesh.colored_vertex(rect.left_bottom(), bot);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// Paints a symmetrical 3-stop horizontal gradient across `rect` (used for the top ribbon bar).
pub fn paint_horizontal_3stop_gradient(
    painter: &egui::Painter,
    rect: egui::Rect,
    left: egui::Color32,
    mid: egui::Color32,
    right: egui::Color32,
) {
    let cx = rect.center().x;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), left); // 0
    mesh.colored_vertex(egui::pos2(cx, rect.top()), mid); // 1
    mesh.colored_vertex(rect.right_top(), right); // 2
    mesh.colored_vertex(rect.left_bottom(), left); // 3
    mesh.colored_vertex(egui::pos2(cx, rect.bottom()), mid); // 4
    mesh.colored_vertex(rect.right_bottom(), right); // 5
    mesh.add_triangle(0, 1, 4);
    mesh.add_triangle(0, 4, 3);
    mesh.add_triangle(1, 2, 5);
    mesh.add_triangle(1, 5, 4);
    painter.add(egui::Shape::mesh(mesh));
}

/// Builds the selected file row wash (`rgba(200,162,90,0.18) -> rgba(200,162,90,0.04)`)
/// with an antique-gold border and crisp bright-gold left edge matching **Gilded Bastion Dark**.
pub fn active_file_row_shape(rect: egui::Rect, c: &ResolvedCitadel) -> egui::Shape {
    let gold = c.line_gold_primary;
    let left_col = egui::Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 46);
    let right_col = egui::Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 10);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), left_col);
    mesh.colored_vertex(rect.right_top(), right_col);
    mesh.colored_vertex(rect.right_bottom(), right_col);
    mesh.colored_vertex(rect.left_bottom(), left_col);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    egui::Shape::Vec(vec![
        egui::Shape::mesh(mesh),
        egui::Shape::rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 145),
            ),
        ),
        egui::Shape::line_segment(
            [rect.left_top(), rect.left_bottom()],
            egui::Stroke::new(2.0, c.line_gold_bright),
        ),
    ])
}

/// Returns the uniform inset from `outer_rect` to the inner 45°-chamfered curtain wall
/// inside [`paint_concentric_moat_frame`].
#[inline]
pub fn concentric_inner_inset(c: &ResolvedCitadel) -> f32 {
    c.outer_border_px + c.moat_trench_px
}

/// Shared muted dark slate-blue/gold stroke tone used for the inner 90-degree boundary,
/// active interlocking tab contour, and horizontal tab baseline.
#[inline]
pub fn bastion_inner_gold(c: &ResolvedCitadel) -> egui::Color32 {
    let slate_blue = lerp_color(c.line_inner_wall, c.decor_blue_line, 0.70);
    lerp_color(slate_blue, c.line_gold_primary, 0.26)
}

/// Paints a straight horizontal or vertical hairline strip whose color ramps from
/// `corner_col` at both ends to `mid_col` within `corner_len` pixels of each corner.
fn paint_corner_gradient_rect(
    painter: &egui::Painter,
    rect: egui::Rect,
    width: f32,
    mid_col: egui::Color32,
    corner_col: egui::Color32,
    corner_len: f32,
) {
    let hw = (width * 0.5).max(0.5);
    let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    let mut mesh = egui::Mesh::default();

    let mut push_h = |y: f32| {
        let cl = corner_len.min((r - l) * 0.45).max(0.0);
        let xs = [
            (l - hw, corner_col),
            (l + cl, mid_col),
            (r - cl, mid_col),
            (r + hw, corner_col),
        ];
        let base = mesh.vertices.len() as u32;
        for (x, col) in xs {
            mesh.colored_vertex(egui::pos2(x, y - hw), col);
            mesh.colored_vertex(egui::pos2(x, y + hw), col);
        }
        for i in 0..3u32 {
            let v = base + i * 2;
            mesh.add_triangle(v, v + 2, v + 3);
            mesh.add_triangle(v, v + 3, v + 1);
        }
    };
    push_h(t);
    push_h(b);

    let mut push_v = |x: f32| {
        let ty = t + hw;
        let by = b - hw;
        if by <= ty {
            return;
        }
        let cl = corner_len.min((by - ty) * 0.45).max(0.0);
        let ys = [
            (ty, corner_col),
            (ty + cl, mid_col),
            (by - cl, mid_col),
            (by, corner_col),
        ];
        let base = mesh.vertices.len() as u32;
        for (y, col) in ys {
            mesh.colored_vertex(egui::pos2(x - hw, y), col);
            mesh.colored_vertex(egui::pos2(x + hw, y), col);
        }
        for i in 0..3u32 {
            let v = base + i * 2;
            mesh.add_triangle(v, v + 2, v + 3);
            mesh.add_triangle(v, v + 3, v + 1);
        }
    };
    push_v(l);
    push_v(r);
    painter.add(egui::Shape::mesh(mesh));
}

/// Paints the continuous two-line concentric bastion frame around a core pane:
/// 1. Inner boundary with sharp 90-degree square corners fading from muted slate-blue
///    along the straight runs to luminous light gold near each corner.
/// 2. Main outer golden boundary with 45-degree chamfered corners drawn directly on top,
///    intersecting the protruding inner 90-degree corners cleanly.
pub fn paint_concentric_moat_frame(
    painter: &egui::Painter,
    rect: egui::Rect,
    c: &ResolvedCitadel,
    outer_cut: f32,
) {
    let outer_rect = rect.shrink(0.5);
    let inner_inset = concentric_inner_inset(c);
    let inner_rect = outer_rect.shrink(inner_inset);
    let outer_w = (c.outer_border_px + 0.35).max(1.25);
    // Widen the outer chamfer proportionally to `inner_inset` so each inner 90° corner
    // extends cleanly past the diagonal intersection even with a wider moat trench.
    let eff_cut = if outer_cut >= 3.0 {
        (outer_cut + inner_inset * 1.6).min(outer_rect.width().min(outer_rect.height()) * 0.45)
    } else {
        outer_cut
    };
    let outer_pts = chamfered_points(outer_rect, eff_cut);

    // 1. Inner 90-degree boundary: dark slate-blue along edges, warming to light gold at corners.
    if inner_rect.is_positive() {
        let mid_col = bastion_inner_gold(c);
        let corner_gold = lerp_color(c.line_gold_primary, c.line_gold_bright, 0.45);
        let corner_len = (inner_rect.width().min(inner_rect.height()) * 0.12).clamp(24.0, 56.0);
        paint_corner_gradient_rect(
            painter,
            inner_rect,
            c.inner_border_px,
            mid_col,
            corner_gold,
            corner_len,
        );
    }

    // 2. Main outer golden boundary with 45-degree chamfered corners painted directly on top.
    painter.add(egui::Shape::closed_line(
        outer_pts.to_vec(),
        egui::Stroke::new(outer_w, c.line_gold_primary),
    ));
}

/// Spatial density gradient direction for decorative geometric constellation linework.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstellationGradient {
    /// Sparse on the left edge, denser toward the right edge (e.g. top toolbar).
    LeftToRight,
    /// Sparse near top-left, denser toward bottom-right (e.g. AI Chat canvas).
    TopLeftToBottomRight,
    /// Sparse near the top edge, gently denser toward the bottom (e.g. flanking sidebars).
    TopToBottom,
    /// Faintest through the center writing zone, clustering softly toward outer corners.
    OuterCorners,
}

#[inline]
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
fn rand_unit(state: &mut u64) -> f32 {
    ((splitmix64(state) >> 40) as f32) / ((1u32 << 24) as f32)
}

#[inline]
fn constellation_density(u: f32, v: f32, direction: ConstellationGradient) -> f32 {
    match direction {
        ConstellationGradient::LeftToRight => u,
        ConstellationGradient::TopLeftToBottomRight => (0.55 * u + 0.55 * v).clamp(0.0, 1.0),
        ConstellationGradient::TopToBottom => v,
        ConstellationGradient::OuterCorners => {
            let ex = ((u - 0.5).abs() * 2.0).clamp(0.0, 1.0);
            let ey = ((v - 0.5).abs() * 2.0).clamp(0.0, 1.0);
            let edge = ex.max(ey);
            edge * edge
        }
    }
}

/// Builds faint, deterministic geometric constellation lines and tiny nodes guaranteed to lie
/// within `rect`, biased from sparse to dense along `direction`.
#[allow(clippy::too_many_arguments)]
pub fn constellation_shapes(
    rect: egui::Rect,
    line_color: egui::Color32,
    node_color: egui::Color32,
    max_opacity: f32,
    seed: u64,
    direction: ConstellationGradient,
    node_count: usize,
) -> Vec<egui::Shape> {
    if !rect.is_positive()
        || rect.width() < 24.0
        || rect.height() < 16.0
        || node_count < 2
        || max_opacity <= 0.0
    {
        return Vec::new();
    }

    let max_opacity = max_opacity.clamp(0.0, 0.5);
    let pad_x = 4.0_f32.min(rect.width() * 0.1);
    let pad_y = 4.0_f32.min(rect.height() * 0.1);
    let inner = egui::Rect::from_min_max(
        egui::pos2(rect.left() + pad_x, rect.top() + pad_y),
        egui::pos2(rect.right() - pad_x, rect.bottom() - pad_y),
    );
    if !inner.is_positive() {
        return Vec::new();
    }

    let mut rng = seed;
    let mut nodes: Vec<(egui::Pos2, f32)> = Vec::with_capacity(node_count);
    let max_attempts = node_count * 16;
    for _ in 0..max_attempts {
        if nodes.len() >= node_count {
            break;
        }
        let u = rand_unit(&mut rng);
        let v = rand_unit(&mut rng);
        let d = constellation_density(u, v, direction);
        // Quadratic rejection probability produces a visible sparse-to-dense gradient.
        let accept = 0.06 + 0.94 * d * d;
        if rand_unit(&mut rng) <= accept {
            let p = egui::pos2(
                inner.left() + u * inner.width(),
                inner.top() + v * inner.height(),
            );
            nodes.push((p, d));
        }
    }
    if nodes.len() < 2 {
        return Vec::new();
    }

    let max_dist = inner.height().max(inner.width() * 0.16).clamp(44.0, 155.0);
    let max_dist_sq = max_dist * max_dist;
    let mut edges: Vec<(usize, usize, f32)> = Vec::new();
    for i in 0..nodes.len() {
        for j in (i + 1)..nodes.len() {
            let dx = nodes[i].0.x - nodes[j].0.x;
            let dy = nodes[i].0.y - nodes[j].0.y;
            let d2 = dx * dx + dy * dy;
            if d2 > 36.0 && d2 <= max_dist_sq {
                edges.push((i, j, d2.sqrt()));
            }
        }
    }
    edges.sort_by(|a, b| a.2.total_cmp(&b.2));

    let mut shapes = Vec::with_capacity(nodes.len() * 2 + edges.len().min(nodes.len() * 2));
    let mut deg = vec![0u8; nodes.len()];
    for (i, j, dist) in edges {
        if deg[i] >= 3 || deg[j] >= 3 {
            continue;
        }
        deg[i] += 1;
        deg[j] += 1;
        let mid_d = 0.5 * (nodes[i].1 + nodes[j].1);
        let fade = (1.0 - dist / max_dist).clamp(0.0, 1.0);
        let alpha = (max_opacity * (0.20 + 0.80 * mid_d) * (0.35 + 0.65 * fade) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
        if alpha > 0 {
            let col = egui::Color32::from_rgba_unmultiplied(
                line_color.r(),
                line_color.g(),
                line_color.b(),
                alpha,
            );
            shapes.push(egui::Shape::line_segment(
                [nodes[i].0, nodes[j].0],
                egui::Stroke::new(0.75, col),
            ));
        }
    }

    let allow_halo = pad_x.min(pad_y) >= 3.6;
    for (idx, (pos, d)) in nodes.into_iter().enumerate() {
        let alpha = (max_opacity * 1.45 * (0.28 + 0.72 * d) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
        if alpha == 0 {
            continue;
        }
        let dot_col = egui::Color32::from_rgba_unmultiplied(
            node_color.r(),
            node_color.g(),
            node_color.b(),
            alpha,
        );
        let radius = 1.0 + 0.65 * d;
        shapes.push(egui::Shape::circle_filled(pos, radius, dot_col));
        if allow_halo && idx % 6 == 0 && d > 0.72 {
            let halo = egui::Color32::from_rgba_unmultiplied(
                node_color.r(),
                node_color.g(),
                node_color.b(),
                alpha / 2,
            );
            shapes.push(egui::Shape::circle_stroke(
                pos,
                radius + 1.8,
                egui::Stroke::new(0.6, halo),
            ));
        }
    }
    shapes
}

/// Paints faint, deterministic geometric constellation lines and tiny nodes clipped to `rect`,
/// biased from sparse to dense along `direction`.
#[allow(clippy::too_many_arguments)]
pub fn paint_constellation_field(
    painter: &egui::Painter,
    rect: egui::Rect,
    line_color: egui::Color32,
    node_color: egui::Color32,
    max_opacity: f32,
    seed: u64,
    direction: ConstellationGradient,
    node_count: usize,
) {
    let shapes = constellation_shapes(
        rect,
        line_color,
        node_color,
        max_opacity,
        seed,
        direction,
        node_count,
    );
    if !shapes.is_empty() {
        painter.with_clip_rect(rect).add(egui::Shape::Vec(shapes));
    }
}

/// Populates a pre-allocated background `ShapeIdx` slot with constellation linework so it
/// renders strictly behind widgets inside popout windows and popup cards.
#[allow(clippy::too_many_arguments)]
pub fn paint_constellation_slot(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    rect: egui::Rect,
    line_color: egui::Color32,
    node_color: egui::Color32,
    max_opacity: f32,
    seed: u64,
    direction: ConstellationGradient,
    node_count: usize,
) {
    let shapes = constellation_shapes(
        rect,
        line_color,
        node_color,
        max_opacity,
        seed,
        direction,
        node_count,
    );
    if !shapes.is_empty() {
        painter.set(slot, egui::Shape::Vec(shapes));
    }
}

/// Renders a chamfered Venetian-crimson gradient primary CTA button (`Build`, `Save & Apply`, `Send`)
/// when **Gilded Bastion Dark** is active, falling back cleanly to a standard `egui::Button` in Light mode.
pub fn chamfered_cta_button(
    ui: &mut egui::Ui,
    palette: &UiPalette,
    text: &str,
    min_size: egui::Vec2,
    enabled: bool,
) -> egui::Response {
    let Some(c) = palette.citadel else {
        return ui.add_enabled(enabled, egui::Button::new(text).min_size(min_size));
    };

    let font_id = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        font_id,
        if enabled {
            c.text_primary
        } else {
            c.text_muted
        },
    );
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
            egui::Stroke::new(
                1.0,
                if resp.hovered() {
                    c.line_gold_bright
                } else {
                    c.line_gold_primary
                },
            )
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
        ui.painter().galley(text_pos, galley, c.text_primary);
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
        visuals.widgets.inactive.bg_fill = c.decor_blue_fill;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, c.decor_blue_accent);
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.6, c.text_primary);
        visuals.widgets.hovered.bg_fill = c.decor_blue_fill;
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, c.text_primary);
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

/// Renders a compact badge pill with explicit fill and border colors.
pub fn pill_badge_filled(
    ui: &mut egui::Ui,
    text: &str,
    fg: egui::Color32,
    fill: egui::Color32,
    border: egui::Color32,
    mono: bool,
) -> egui::Response {
    egui::Frame::none()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, border))
        .rounding(2.0)
        .inner_margin(egui::Margin::symmetric(6.0, 1.5))
        .show(ui, |ui| {
            let mut rt = egui::RichText::new(text).color(fg).strong();
            if mono {
                rt = rt.monospace();
            }
            ui.label(rt);
        })
        .response
}

/// Renders a compact badge pill with tinted fill and crisp label text.
pub fn pill_badge(ui: &mut egui::Ui, text: &str, fg: egui::Color32, mono: bool) -> egui::Response {
    let fill = egui::Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 36);
    let border = egui::Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 110);
    pill_badge_filled(ui, text, fg, fill, border, mono)
}

/// Renders a rounded pill badge with an explanatory hover tooltip.
pub fn pill_badge_tip(ui: &mut egui::Ui, text: &str, fg: egui::Color32, mono: bool, tooltip: &str) {
    pill_badge(ui, text, fg, mono).on_hover_text(tooltip);
}

/// Formats millisecond durations concisely (`"240 ms"` or `"1.42 s"`).
pub fn format_duration_ms(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.2} s", ms as f64 / 1000.0)
    } else {
        format!("{} ms", ms)
    }
}

const FALLBACK_FONT_NAME: &str = "system_symbol_fallback";
const MAX_FALLBACK_FONT_BYTES: u64 = 8 * 1024 * 1024;

/// Builds [`egui::FontDefinitions`] with `font_bytes` appended behind the default fonts
/// in both `Proportional` and `Monospace` families so primary metrics stay unchanged.
fn build_fallback_font_definitions(font_bytes: Vec<u8>) -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        FALLBACK_FONT_NAME.to_owned(),
        egui::FontData::from_owned(font_bytes),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push(FALLBACK_FONT_NAME.to_owned());
    }
    fonts
}

/// Checks that `path` is a reasonably sized `.ttf`/`.otf` font file and reads its bytes.
fn read_candidate_font(path: &std::path::Path) -> Option<Vec<u8>> {
    let ext = path.extension()?.to_str()?;
    if !(ext.eq_ignore_ascii_case("ttf") || ext.eq_ignore_ascii_case("otf")) {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_FALLBACK_FONT_BYTES {
        return None;
    }
    std::fs::read(path).ok()
}

/// Resolves one installed system Unicode/symbol font without bundling TTF files in the repo.
fn load_system_fallback_font() -> Option<(String, Vec<u8>)> {
    #[cfg(target_os = "linux")]
    {
        let try_load = |path_str: &str| -> Option<(String, Vec<u8>)> {
            let path = std::path::PathBuf::from(path_str.trim());
            let bytes = read_candidate_font(&path)?;
            let label = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("system font")
                .to_string();
            Some((label, bytes))
        };

        // Prefer a font explicitly verified by fontconfig to contain U+2192 (→).
        match std::process::Command::new("fc-list")
            .args([":charset=2192", "file"])
            .output()
        {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout);
                let mut fallback_line: Option<&str> = None;
                for raw_line in text.lines() {
                    let path_part = raw_line.split(':').next().unwrap_or("").trim();
                    if path_part.is_empty() {
                        continue;
                    }
                    if path_part.contains("DejaVuSans.ttf")
                        && let Some(found) = try_load(path_part)
                    {
                        return Some(found);
                    }
                    if fallback_line.is_none() {
                        fallback_line = Some(path_part);
                    }
                }
                if let Some(first) = fallback_line
                    && let Some(found) = try_load(first)
                {
                    return Some(found);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
            _ => {}
        }

        for pattern in ["DejaVu Sans", "Noto Sans Math", "Noto Sans Symbols"] {
            let output = match std::process::Command::new("fc-match")
                .args(["-f", "%{file}\n", pattern])
                .output()
            {
                Ok(out) => out,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
                Err(_) => continue,
            };
            if !output.status.success() {
                continue;
            }
            let path_str = String::from_utf8_lossy(&output.stdout);
            if let Some(found) = try_load(&path_str) {
                return Some(found);
            }
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        for candidate in [
            "/System/Library/Fonts/Supplemental/STIXTwoMath.otf",
            "/System/Library/Fonts/Apple Symbols.ttf",
        ] {
            let path = std::path::Path::new(candidate);
            if let Some(bytes) = read_candidate_font(path) {
                let label = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("system font")
                    .to_string();
                return Some((label, bytes));
            }
        }
        None
    }
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var_os("WINDIR")?;
        let fonts_dir = std::path::PathBuf::from(windir).join("Fonts");
        for name in ["seguisym.ttf", "DejaVuSans.ttf", "arial.ttf"] {
            let path = fonts_dir.join(name);
            if let Some(bytes) = read_candidate_font(&path) {
                return Some((name.to_string(), bytes));
            }
        }
        None
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// Installs one installed system Unicode/symbol font as a fallback for `egui` text rendering
/// (covering arrows like `→`, math operators, and symbols emitted in AI Chat or Markdown).
///
/// Returns the loaded font filename when installed, or `None` if no suitable font is found.
pub fn install_system_fallback_font(ctx: &egui::Context) -> Option<String> {
    let (label, bytes) = load_system_fallback_font()?;
    ctx.set_fonts(build_fallback_font_definitions(bytes));
    Some(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_font_definitions_append_after_defaults() {
        let defs = build_fallback_font_definitions(vec![0, 1, 2, 3]);
        assert!(defs.font_data.contains_key(FALLBACK_FONT_NAME));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            let list = defs.families.get(&family).expect("family present");
            assert!(list.len() >= 2);
            assert_eq!(list.last().map(String::as_str), Some(FALLBACK_FONT_NAME));
        }
    }

    #[test]
    fn read_candidate_font_rejects_non_ttf_and_missing_paths() {
        assert!(read_candidate_font(std::path::Path::new("nonexistent.ttf")).is_none());
        let tmp = tempfile::tempdir().unwrap();
        let bad_ext = tmp.path().join("font.ttc");
        std::fs::write(&bad_ext, [1, 2, 3]).unwrap();
        assert!(read_candidate_font(&bad_ext).is_none());
        let empty = tmp.path().join("empty.ttf");
        std::fs::write(&empty, []).unwrap();
        assert!(read_candidate_font(&empty).is_none());
    }

    #[test]
    fn gilded_bastion_palette_parses_without_fallback_and_clamps_chamfers() {
        let resolved = ResolvedCitadel::from_config(&CitadelTheme::gilded_bastion());
        let magenta = egui::Color32::from_rgb(255, 0, 255);
        for col in [
            resolved.moat_bg,
            resolved.input_bg,
            resolved.toolbar_grad[0],
            resolved.toolbar_grad[1],
            resolved.toolbar_grad[2],
            resolved.sidebar_grad[0],
            resolved.sidebar_grad[1],
            resolved.citadel_grad[0],
            resolved.citadel_grad[1],
            resolved.keep_modal_grad[0],
            resolved.keep_modal_grad[1],
            resolved.button_primary_grad[0],
            resolved.button_primary_grad[1],
            resolved.line_gold_primary,
            resolved.line_gold_bright,
            resolved.line_gold_dim,
            resolved.line_inner_wall,
            resolved.line_control,
            resolved.decor_blue_line,
            resolved.decor_blue_accent,
            resolved.decor_blue_fill,
            resolved.accent_crimson,
            resolved.accent_success,
            resolved.accent_success_bg,
            resolved.text_primary,
            resolved.text_secondary,
            resolved.text_muted,
            resolved.chat_user_bg,
            resolved.chat_assistant_bg,
        ] {
            assert_ne!(col, magenta, "unexpected invalid hex fallback");
        }
        assert!(resolved.constellation_opacity > 0.0 && resolved.constellation_opacity <= 0.25);

        // Density gradient increases strictly from sparse end to dense end.
        assert!(
            constellation_density(0.1, 0.5, ConstellationGradient::LeftToRight)
                < constellation_density(0.9, 0.5, ConstellationGradient::LeftToRight)
        );
        assert!(
            constellation_density(0.1, 0.1, ConstellationGradient::TopLeftToBottomRight)
                < constellation_density(0.9, 0.9, ConstellationGradient::TopLeftToBottomRight)
        );
        assert!(
            constellation_density(0.5, 0.5, ConstellationGradient::OuterCorners)
                < constellation_density(0.95, 0.95, ConstellationGradient::OuterCorners)
        );

        let tiny = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(10.0, 8.0));
        let pts = chamfered_points(tiny, 20.0);
        assert!(pts[0].x <= pts[1].x);
        assert!(pts[2].y <= pts[3].y);

        let top_pts = top_chamfered_points_asym(tiny, 20.0, 20.0);
        assert!(top_pts[0].x <= top_pts[1].x);
        assert_eq!(top_pts[3].y, tiny.bottom());
        assert_eq!(top_pts[4].y, tiny.bottom());
    }
}
