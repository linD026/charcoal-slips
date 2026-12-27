//! Lazy GPU texture loader and UV-clipped painters for embedded `bastion/*.png` assets.
//!
//! Only decorative layers (the seven sparse-to-dense constellation fields and the
//! floating-modal crimson crest) are loaded as PNGs; resizable pane walls, tabs,
//! cards, badges, and buttons stay procedural for crisp DPI scaling and live config
//! color overrides.

use eframe::egui;

const CONSTELLATION_TOOLBAR_PNG: &[u8] = include_bytes!("constellation_toolbar_lr.png");
const CONSTELLATION_CHAT_PNG: &[u8] = include_bytes!("constellation_chat_tl_br.png");
const CONSTELLATION_SIDEBAR_PNG: &[u8] = include_bytes!("constellation_sidebar_tb.png");
const CONSTELLATION_PANE_CORNERS_PNG: &[u8] = include_bytes!("constellation_pane_corners.png");
const CONSTELLATION_MODAL_PNG: &[u8] = include_bytes!("constellation_modal_tl_br.png");
const CONSTELLATION_POPUP_LIST_PNG: &[u8] = include_bytes!("constellation_popup_tb.png");
const CONSTELLATION_POPUP_DETAIL_PNG: &[u8] = include_bytes!("constellation_detail_tl_br.png");
const MODAL_CREST_PNG: &[u8] = include_bytes!("modal_crest.png");

/// Peak opacity used when generating `bastion/constellation_*.png` so textures stay
/// legible when inspected standalone; runtime tint divides target opacity by this base.
const CONSTELLATION_PNG_BASE_OPACITY: f32 = 0.68;

/// Inner trapezoid width fraction and height ratio baked into `bastion/modal_crest.png`.
const MODAL_CREST_WIDTH_FRAC: f32 = 0.90;
const MODAL_CREST_HEIGHT_SCALE: f32 = 24.0 / 14.0;

/// Surface slot selecting which embedded constellation PNG asset to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstellationSlot {
    /// Wide `LeftToRight` constellation along the top global toolbar.
    Toolbar,
    /// Tall `TopLeftToBottomRight` constellation behind the AI Chat timeline.
    ChatCanvas,
    /// Vertical `TopToBottom` constellation for flanking sidebars.
    Sidebar,
    /// Sparse `OuterCorners` constellation keeping central writing panes clean.
    PaneCorners,
    /// `TopLeftToBottomRight` constellation inside floating modals.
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
    pub constellation_chat: egui::TextureHandle,
    pub constellation_sidebar: egui::TextureHandle,
    pub constellation_pane_corners: egui::TextureHandle,
    pub constellation_modal: egui::TextureHandle,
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

/// Anchors a constellation texture within `clip_rect`, keeping aspect ratio locked where
/// density fades linearly and pinning outer-corner clusters directly to pane corners.
fn slot_draw_rect(
    tex_size: egui::Vec2,
    clip_rect: egui::Rect,
    slot: ConstellationSlot,
) -> egui::Rect {
    let tw = tex_size.x.max(1.0);
    let th = tex_size.y.max(1.0);
    let cw = clip_rect.width();
    let ch = clip_rect.height();
    match slot {
        ConstellationSlot::Toolbar => {
            let h = ch.max(20.0);
            let w = (h * (tw / th)).min(cw * 0.96);
            let draw_h = w * (th / tw);
            egui::Rect::from_min_size(
                egui::pos2(clip_rect.right() - w, clip_rect.center().y - draw_h * 0.5),
                egui::vec2(w, draw_h),
            )
        }
        ConstellationSlot::ChatCanvas
        | ConstellationSlot::Modal
        | ConstellationSlot::PopupDetail => {
            let scale = (cw / tw).min(ch / th);
            let w = (tw * scale).max(24.0);
            let h = (th * scale).max(16.0);
            egui::Rect::from_min_size(
                egui::pos2(clip_rect.right() - w, clip_rect.bottom() - h),
                egui::vec2(w, h),
            )
        }
        ConstellationSlot::Sidebar | ConstellationSlot::PopupList => {
            let scale = (cw / tw).min(ch / th);
            let w = (tw * scale).max(24.0);
            let h = (th * scale).max(16.0);
            egui::Rect::from_min_size(
                egui::pos2(clip_rect.center().x - w * 0.5, clip_rect.bottom() - h),
                egui::vec2(w, h),
            )
        }
        ConstellationSlot::PaneCorners => clip_rect,
    }
}

#[inline]
fn opacity_tint(target_opacity: f32) -> egui::Color32 {
    let scale = (target_opacity / CONSTELLATION_PNG_BASE_OPACITY).clamp(0.0, 1.0);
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
            constellation_chat: load_texture(ctx, "gb_constellation_chat", CONSTELLATION_CHAT_PNG),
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
            constellation_modal: load_texture(
                ctx,
                "gb_constellation_modal",
                CONSTELLATION_MODAL_PNG,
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

    /// Builds a single clipped constellation quad shape for `slot` scaled to `target_opacity`.
    pub fn constellation_shape(
        &self,
        rect: egui::Rect,
        slot: ConstellationSlot,
        target_opacity: f32,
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
            ConstellationSlot::ChatCanvas => &self.constellation_chat,
            ConstellationSlot::Sidebar => &self.constellation_sidebar,
            ConstellationSlot::PaneCorners => &self.constellation_pane_corners,
            ConstellationSlot::Modal => &self.constellation_modal,
            ConstellationSlot::PopupList => &self.constellation_popup_list,
            ConstellationSlot::PopupDetail => &self.constellation_popup_detail,
        };
        let draw_rect = slot_draw_rect(tex.size_vec2(), rect, slot);
        textured_quad_clipped(tex.id(), draw_rect, rect, opacity_tint(target_opacity))
    }

    /// Paints a clipped constellation PNG directly onto `painter`.
    pub fn draw_constellation(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        slot: ConstellationSlot,
        target_opacity: f32,
    ) {
        if let Some(shape) = self.constellation_shape(rect, slot, target_opacity) {
            painter.add(shape);
        }
    }

    /// Populates a pre-allocated background `ShapeIdx` slot with a clipped constellation PNG.
    pub fn draw_constellation_slot(
        &self,
        painter: &egui::Painter,
        shape_idx: egui::layers::ShapeIdx,
        rect: egui::Rect,
        slot: ConstellationSlot,
        target_opacity: f32,
    ) {
        if let Some(shape) = self.constellation_shape(rect, slot, target_opacity) {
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
    fn all_embedded_bastion_pngs_decode_with_alpha_and_expected_sizes() {
        let cases = [
            (CONSTELLATION_TOOLBAR_PNG, [1024, 128]),
            (CONSTELLATION_CHAT_PNG, [512, 768]),
            (CONSTELLATION_SIDEBAR_PNG, [320, 768]),
            (CONSTELLATION_PANE_CORNERS_PNG, [768, 768]),
            (CONSTELLATION_MODAL_PNG, [600, 480]),
            (CONSTELLATION_POPUP_LIST_PNG, [280, 260]),
            (CONSTELLATION_POPUP_DETAIL_PNG, [360, 300]),
            (MODAL_CREST_PNG, [384, 24]),
        ];
        for (bytes, expected) in cases {
            let img = decode_png_color_image(bytes).expect("valid PNG");
            assert_eq!(img.size, expected);
            assert!(
                img.pixels.iter().any(|p| p.a() == 0),
                "expected transparent background pixels"
            );
            assert!(
                img.pixels.iter().any(|p| p.a() > 140),
                "expected visible artwork pixels"
            );
        }
    }

    #[test]
    fn theme_assets_cache_per_context_and_clip_quads() {
        let ctx = egui::Context::default();
        let a1 = ThemeAssets::get(&ctx);
        let a2 = ThemeAssets::get(&ctx);
        assert_eq!(a1.constellation_chat.id(), a2.constellation_chat.id());
        assert_eq!(a1.modal_crest.id(), a2.modal_crest.id());

        let draw = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(100.0, 100.0));
        let clip = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(50.0, 40.0));
        let shape =
            textured_quad_clipped(a1.constellation_modal.id(), draw, clip, opacity_tint(0.14))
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
}
