//! Lazy GPU texture loader and UV-clipped painters for embedded `bastion/*.png` assets.
//!
//! Only decorative layers (the sparse-to-dense constellation fields, chat astrolabe, and
//! floating-modal crimson crest) are loaded as PNGs; resizable pane walls, tabs, cards,
//! badges, and buttons stay procedural for crisp DPI scaling and live config overrides.

use eframe::egui;

const CONSTELLATION_TOOLBAR_PNG: &[u8] = include_bytes!("constellation_toolbar_lr.png");
const CONSTELLATION_CHAT_LEFT_PNG: &[u8] = include_bytes!("constellation_chat_tl_br_left.png");
const CONSTELLATION_CHAT_RIGHT_PNG: &[u8] = include_bytes!("constellation_chat_tl_br_right.png");
const CONSTELLATION_SIDEBAR_PNG: &[u8] = include_bytes!("constellation_sidebar_tb.png");
const CONSTELLATION_PANE_CORNERS_PNG: &[u8] = include_bytes!("constellation_pane_corners.png");
const CONSTELLATION_POPUP_LIST_PNG: &[u8] = include_bytes!("constellation_popup_tb.png");
const CONSTELLATION_POPUP_DETAIL_PNG: &[u8] = include_bytes!("constellation_detail_tl_br.png");
const MODAL_CREST_PNG: &[u8] = include_bytes!("modal_crest.png");

/// Peak opacity baked into legacy procedurally generated `bastion/constellation_*.png` files.
const LEGACY_CONSTELLATION_PNG_BASE_OPACITY: f32 = 0.68;

/// Peak opacity baked into full-alpha vector PNG assets.
const FULL_ALPHA_PNG_BASE_OPACITY: f32 = 1.0;

/// Inner trapezoid width fraction and height ratio baked into `bastion/modal_crest.png`.
const MODAL_CREST_WIDTH_FRAC: f32 = 0.90;
const MODAL_CREST_HEIGHT_SCALE: f32 = 24.0 / 14.0;

/// Surface slot selecting which embedded decorative PNG asset to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstellationSlot {
    /// Wide `LeftToRight` constellation along the top global toolbar.
    Toolbar,
    /// Top-left cropped astrolabe (`constellation_chat_tl_br_left.png`) behind AI Chat.
    ChatLeft,
    /// Bottom-right sparse-to-dense constellations (`constellation_chat_tl_br_right.png`) behind AI Chat.
    ChatRight,
    /// Vertical `TopToBottom` constellation for flanking sidebars.
    Sidebar,
    /// Aspect-preserved editor/preview background (`constellation_pane_corners.png`).
    PaneCorners,
    /// `TopLeftToBottomRight` constellation inside floating modals (reuses `constellation_detail_tl_br.png`).
    Modal,
    /// Compact `TopToBottom` constellation inside the autocomplete list popup.
    PopupList,
    /// Compact `TopLeftToBottomRight` constellation inside autocomplete detail/hover popups.
    PopupDetail,
}

/// Cached GPU texture handles for **Gilded Bastion Dark** decorative PNG assets.
#[derive(Clone)]
pub struct ThemeAssets {
    pub constellation_toolbar: egui::TextureHandle,
    pub constellation_chat_left: egui::TextureHandle,
    pub constellation_chat_right: egui::TextureHandle,
    pub constellation_sidebar: egui::TextureHandle,
    pub constellation_pane_corners: egui::TextureHandle,
    pub constellation_popup_list: egui::TextureHandle,
    pub constellation_popup_detail: egui::TextureHandle,
    pub modal_crest: egui::TextureHandle,
}

fn decode_png_color_image(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| format!("PNG decode failed: {e}"))?
        .into_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let pixels = img.into_raw();
    Ok(egui::ColorImage::from_rgba_unmultiplied(size, &pixels))
}

fn load_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> egui::TextureHandle {
    let image = decode_png_color_image(bytes).expect("embedded theme PNG must decode cleanly");
    ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
}

/// Builds a textured quad `egui::Shape` cropped strictly to `clip_rect` with proportional UVs
/// so artwork never bleeds outside its container (even inside deferred `ShapeIdx` slots).
pub fn textured_quad_clipped(
    tex_id: egui::TextureId,
    draw_rect: egui::Rect,
    clip_rect: egui::Rect,
    tint: egui::Color32,
) -> Option<egui::Shape> {
    if !draw_rect.is_positive() || !clip_rect.is_positive() || tint.a() == 0 {
        return None;
    }
    let vis = draw_rect.intersect(clip_rect);
    if !vis.is_positive() {
        return None;
    }
    let u0 = (vis.left() - draw_rect.left()) / draw_rect.width();
    let v0 = (vis.top() - draw_rect.top()) / draw_rect.height();
    let u1 = (vis.right() - draw_rect.left()) / draw_rect.width();
    let v1 = (vis.bottom() - draw_rect.top()) / draw_rect.height();
    let uv = egui::Rect::from_min_max(egui::pos2(u0, v0), egui::pos2(u1, v1));
    let mut mesh = egui::Mesh::with_texture(tex_id);
    mesh.add_rect_with_uv(vis, uv, tint);
    Some(egui::Shape::mesh(mesh))
}

/// Anchors a texture at a fixed logical size (scaled by `user_scale`) within `clip_rect`,
/// relying on `textured_quad_clipped` to reveal more of the artwork as the pane grows.
fn reveal_slot_rect(
    tex_size: egui::Vec2,
    clip_rect: egui::Rect,
    base_size: egui::Vec2,
    anchor: egui::Align2,
    inset: egui::Vec2,
) -> egui::Rect {
    let tw = tex_size.x.max(1.0);
    let th = tex_size.y.max(1.0);
    let scale = (base_size.x / tw).min(base_size.y / th);
    let size = egui::vec2((tw * scale).max(24.0), (th * scale).max(16.0));
    let frame = clip_rect.shrink2(inset);
    let bounds = if frame.is_positive() {
        frame
    } else {
        clip_rect
    };
    anchor.align_size_within_rect(size, bounds)
}

/// Anchors and bounds a decorative texture within `clip_rect`, preserving aspect ratio
/// regardless of source PNG pixel dimensions.
fn slot_draw_rect(
    tex_size: egui::Vec2,
    clip_rect: egui::Rect,
    slot: ConstellationSlot,
    user_scale: f32,
) -> egui::Rect {
    let s = user_scale.clamp(0.25, 1.5);
    match slot {
        ConstellationSlot::Toolbar => {
            let h = clip_rect.height().max(20.0);
            let w = (h * (tex_size.x.max(1.0) / tex_size.y.max(1.0))).min(clip_rect.width() * 0.96);
            let draw_h = w * (tex_size.y.max(1.0) / tex_size.x.max(1.0));
            egui::Rect::from_min_size(
                egui::pos2(clip_rect.right() - w, clip_rect.center().y - draw_h * 0.5),
                egui::vec2(w, draw_h),
            )
        }
        ConstellationSlot::ChatLeft => reveal_slot_rect(
            tex_size,
            clip_rect,
            egui::vec2(640.0 * s, 640.0 * s),
            egui::Align2::LEFT_TOP,
            egui::Vec2::ZERO,
        ),
        ConstellationSlot::ChatRight => reveal_slot_rect(
            tex_size,
            clip_rect,
            egui::vec2(640.0 * s, 640.0 * s),
            egui::Align2::RIGHT_BOTTOM,
            egui::vec2(4.0, 4.0),
        ),
        ConstellationSlot::PaneCorners => reveal_slot_rect(
            tex_size,
            clip_rect,
            egui::vec2(720.0 * s, 720.0 * s),
            egui::Align2::RIGHT_BOTTOM,
            egui::vec2(10.0, 10.0),
        ),
        ConstellationSlot::Sidebar | ConstellationSlot::PopupList => reveal_slot_rect(
            tex_size,
            clip_rect,
            egui::vec2(260.0 * s, 560.0 * s),
            egui::Align2::CENTER_BOTTOM,
            egui::vec2(4.0, 6.0),
        ),
        ConstellationSlot::Modal | ConstellationSlot::PopupDetail => reveal_slot_rect(
            tex_size,
            clip_rect,
            egui::vec2(360.0 * s, 300.0 * s),
            egui::Align2::RIGHT_BOTTOM,
            egui::vec2(6.0, 6.0),
        ),
    }
}

#[inline]
fn slot_base_opacity(slot: ConstellationSlot) -> f32 {
    match slot {
        ConstellationSlot::Toolbar
        | ConstellationSlot::ChatLeft
        | ConstellationSlot::ChatRight
        | ConstellationSlot::PaneCorners => FULL_ALPHA_PNG_BASE_OPACITY,
        ConstellationSlot::Sidebar
        | ConstellationSlot::Modal
        | ConstellationSlot::PopupList
        | ConstellationSlot::PopupDetail => LEGACY_CONSTELLATION_PNG_BASE_OPACITY,
    }
}

#[inline]
fn opacity_tint(target_opacity: f32, base_opacity: f32) -> egui::Color32 {
    let scale = (target_opacity / base_opacity.max(f32::EPSILON)).clamp(0.0, 1.0);
    let a = (scale * 255.0).round() as u8;
    egui::Color32::from_rgba_unmultiplied(255, 255, 255, a)
}

impl ThemeAssets {
    /// Returns cached [`ThemeAssets`] for `ctx`, decoding embedded PNGs once on first access.
    pub fn get(ctx: &egui::Context) -> Self {
        let id = egui::Id::new("gilded_bastion_theme_assets");
        if let Some(cached) = ctx.data(|d| d.get_temp::<Self>(id)) {
            return cached;
        }
        let assets = Self {
            constellation_toolbar: load_texture(
                ctx,
                "gb_constellation_toolbar",
                CONSTELLATION_TOOLBAR_PNG,
            ),
            constellation_chat_left: load_texture(
                ctx,
                "gb_constellation_chat_left",
                CONSTELLATION_CHAT_LEFT_PNG,
            ),
            constellation_chat_right: load_texture(
                ctx,
                "gb_constellation_chat_right",
                CONSTELLATION_CHAT_RIGHT_PNG,
            ),
            constellation_sidebar: load_texture(
                ctx,
                "gb_constellation_sidebar",
                CONSTELLATION_SIDEBAR_PNG,
            ),
            constellation_pane_corners: load_texture(
                ctx,
                "gb_constellation_pane_corners",
                CONSTELLATION_PANE_CORNERS_PNG,
            ),
            constellation_popup_list: load_texture(
                ctx,
                "gb_constellation_popup_list",
                CONSTELLATION_POPUP_LIST_PNG,
            ),
            constellation_popup_detail: load_texture(
                ctx,
                "gb_constellation_popup_detail",
                CONSTELLATION_POPUP_DETAIL_PNG,
            ),
            modal_crest: load_texture(ctx, "gb_modal_crest", MODAL_CREST_PNG),
        };
        ctx.data_mut(|d| d.insert_temp(id, assets.clone()));
        assets
    }

    /// Builds a single clipped decorative quad shape for `slot` at default scale (`1.0`).
    pub fn constellation_shape(
        &self,
        rect: egui::Rect,
        slot: ConstellationSlot,
        target_opacity: f32,
    ) -> Option<egui::Shape> {
        self.constellation_shape_scaled(rect, slot, target_opacity, 1.0)
    }

    /// Builds a single clipped decorative quad shape for `slot` with a `user_scale` multiplier.
    pub fn constellation_shape_scaled(
        &self,
        rect: egui::Rect,
        slot: ConstellationSlot,
        target_opacity: f32,
        user_scale: f32,
    ) -> Option<egui::Shape> {
        if !rect.is_positive()
            || rect.width() < 24.0
            || rect.height() < 16.0
            || target_opacity <= 0.0
        {
            return None;
        }
        let tex = match slot {
            ConstellationSlot::Toolbar => &self.constellation_toolbar,
            ConstellationSlot::ChatLeft => &self.constellation_chat_left,
            ConstellationSlot::ChatRight => &self.constellation_chat_right,
            ConstellationSlot::Sidebar => &self.constellation_sidebar,
            ConstellationSlot::PaneCorners => &self.constellation_pane_corners,
            ConstellationSlot::PopupList => &self.constellation_popup_list,
            ConstellationSlot::Modal | ConstellationSlot::PopupDetail => {
                &self.constellation_popup_detail
            }
        };
        let draw_rect = slot_draw_rect(tex.size_vec2(), rect, slot, user_scale);
        let tint = opacity_tint(target_opacity, slot_base_opacity(slot));
        textured_quad_clipped(tex.id(), draw_rect, rect, tint)
    }

    /// Paints a clipped decorative PNG directly onto `painter`.
    pub fn draw_constellation(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        slot: ConstellationSlot,
        target_opacity: f32,
    ) {
        self.draw_constellation_scaled(painter, rect, slot, target_opacity, 1.0);
    }

    /// Paints a clipped decorative PNG directly onto `painter` with a `user_scale` multiplier.
    pub fn draw_constellation_scaled(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        slot: ConstellationSlot,
        target_opacity: f32,
        user_scale: f32,
    ) {
        if let Some(shape) = self.constellation_shape_scaled(rect, slot, target_opacity, user_scale)
        {
            painter.add(shape);
        }
    }

    /// Paints both split AI Chat backdrop layers (`ChatLeft` astrolabe + `ChatRight` constellations).
    pub fn draw_chat_backdrop(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        astrolabe_opacity: f32,
        constellation_opacity: f32,
    ) {
        self.draw_constellation(
            painter,
            rect,
            ConstellationSlot::ChatLeft,
            astrolabe_opacity,
        );
        self.draw_constellation(
            painter,
            rect,
            ConstellationSlot::ChatRight,
            constellation_opacity,
        );
    }

    /// Populates a pre-allocated background `ShapeIdx` slot with a clipped decorative PNG.
    pub fn draw_constellation_slot(
        &self,
        painter: &egui::Painter,
        shape_idx: egui::layers::ShapeIdx,
        rect: egui::Rect,
        slot: ConstellationSlot,
        target_opacity: f32,
    ) {
        self.draw_constellation_slot_scaled(painter, shape_idx, rect, slot, target_opacity, 1.0);
    }

    /// Populates a pre-allocated background `ShapeIdx` slot with a scaled decorative PNG.
    pub fn draw_constellation_slot_scaled(
        &self,
        painter: &egui::Painter,
        shape_idx: egui::layers::ShapeIdx,
        rect: egui::Rect,
        slot: ConstellationSlot,
        target_opacity: f32,
        user_scale: f32,
    ) {
        if let Some(shape) = self.constellation_shape_scaled(rect, slot, target_opacity, user_scale)
        {
            painter.set(shape_idx, shape);
        }
    }

    /// Builds the centered Venetian crimson trapezoid modal crest along the top edge of `body_rect`.
    pub fn modal_crest_shape(
        &self,
        body_rect: egui::Rect,
        width_px: f32,
        height_px: f32,
    ) -> Option<egui::Shape> {
        if width_px <= 0.0 || height_px <= 0.0 || !body_rect.is_positive() {
            return None;
        }
        let h = (height_px + 1.0).min(body_rect.height() * 0.1);
        let w = width_px.min(body_rect.width() * 0.6);
        let draw_rect = egui::Rect::from_center_size(
            egui::pos2(body_rect.center().x, body_rect.top() + h * 0.5),
            egui::vec2(w / MODAL_CREST_WIDTH_FRAC, h * MODAL_CREST_HEIGHT_SCALE),
        );
        textured_quad_clipped(
            self.modal_crest.id(),
            draw_rect,
            body_rect,
            egui::Color32::WHITE,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_embedded_bastion_pngs_decode_with_alpha() {
        let cases = [
            ("constellation_toolbar_lr.png", CONSTELLATION_TOOLBAR_PNG),
            (
                "constellation_chat_tl_br_left.png",
                CONSTELLATION_CHAT_LEFT_PNG,
            ),
            (
                "constellation_chat_tl_br_right.png",
                CONSTELLATION_CHAT_RIGHT_PNG,
            ),
            ("constellation_sidebar_tb.png", CONSTELLATION_SIDEBAR_PNG),
            (
                "constellation_pane_corners.png",
                CONSTELLATION_PANE_CORNERS_PNG,
            ),
            ("constellation_popup_tb.png", CONSTELLATION_POPUP_LIST_PNG),
            (
                "constellation_detail_tl_br.png",
                CONSTELLATION_POPUP_DETAIL_PNG,
            ),
            ("modal_crest.png", MODAL_CREST_PNG),
        ];
        for (name, bytes) in cases {
            let img = decode_png_color_image(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(
                img.size[0] > 0 && img.size[1] > 0,
                "{name}: expected non-empty dimensions"
            );
            assert!(
                img.pixels.iter().any(|p| p.a() == 0),
                "{name}: expected transparent background pixels"
            );
            assert!(
                img.pixels.iter().any(|p| p.a() > 120),
                "{name}: expected visible artwork pixels"
            );
        }
    }

    #[test]
    fn theme_assets_cache_per_context_and_clip_quads() {
        let ctx = egui::Context::default();
        let a1 = ThemeAssets::get(&ctx);
        let a2 = ThemeAssets::get(&ctx);
        assert_eq!(
            a1.constellation_chat_left.id(),
            a2.constellation_chat_left.id()
        );
        assert_eq!(
            a1.constellation_chat_right.id(),
            a2.constellation_chat_right.id()
        );
        assert_eq!(a1.modal_crest.id(), a2.modal_crest.id());

        let draw = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(100.0, 100.0));
        let clip = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(50.0, 40.0));
        let tint = opacity_tint(0.14, slot_base_opacity(ConstellationSlot::Modal));
        let shape = textured_quad_clipped(a1.constellation_popup_detail.id(), draw, clip, tint)
            .expect("intersected quad");
        if let egui::Shape::Mesh(m) = shape {
            for v in &m.vertices {
                assert!(clip.expand(0.01).contains(v.pos));
                assert!((0.0..=1.0).contains(&v.uv.x) && (0.0..=1.0).contains(&v.uv.y));
            }
        } else {
            panic!("expected mesh shape");
        }
    }

    #[test]
    fn slot_draw_rect_preserves_aspect_ratio_and_caps_size() {
        let large_pane = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1000.0));
        let pane_tex = egui::vec2(896.0, 1152.0);
        let draw = slot_draw_rect(pane_tex, large_pane, ConstellationSlot::PaneCorners, 1.0);

        assert!(large_pane.contains_rect(draw));
        assert!(draw.width() <= 720.01 && draw.height() <= 720.01);
        let expected_aspect = pane_tex.x / pane_tex.y;
        let actual_aspect = draw.width() / draw.height();
        assert!((expected_aspect - actual_aspect).abs() < 1e-3);

        let chat_left = slot_draw_rect(
            egui::vec2(896.0, 1344.0),
            large_pane,
            ConstellationSlot::ChatLeft,
            1.0,
        );
        assert_eq!(chat_left.left_top(), large_pane.left_top());
        assert!(chat_left.width() <= 640.01 && chat_left.height() <= 640.01);
    }
}
