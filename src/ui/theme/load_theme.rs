//! Lazy GPU texture loader and UV-clipped painters for embedded `figs/*.png` theme assets
//! (**Gilded Bastion Dark** under `bastion/figs/` and **Alabaster Citadel** under `alabaster/figs/`).
//!
//! Only decorative layers (backdrop artwork and floating-modal crest) are loaded as PNGs;
//! resizable pane walls, tabs, cards, badges, and buttons stay procedural for crisp DPI
//! scaling and live config color overrides.

use eframe::egui;

const TOOLBAR_PNG: &[u8] = include_bytes!("bastion/figs/toolbar.png");
const CHAT_LEFT_PNG: &[u8] = include_bytes!("bastion/figs/chat_left.png");
const CHAT_RIGHT_PNG: &[u8] = include_bytes!("bastion/figs/chat_right.png");
const SIDEBAR_PNG: &[u8] = include_bytes!("bastion/figs/sidebar.png");
const PANE_BG_LEFT_PNG: &[u8] = include_bytes!("bastion/figs/pane_bg_left.png");
const PANE_BG_RIGHT_PNG: &[u8] = include_bytes!("bastion/figs/pane_bg_right.png");
const POPUP_LIST_PNG: &[u8] = include_bytes!("bastion/figs/popup_list.png");
const POPUP_DETAIL_PNG: &[u8] = include_bytes!("bastion/figs/popup_detail.png");
const MODAL_BG_PNG: &[u8] = include_bytes!("bastion/figs/modal_bg.png");
const MODAL_CREST_PNG: &[u8] = include_bytes!("bastion/figs/modal_crest.png");

const ALABASTER_TOOLBAR_PNG: &[u8] = include_bytes!("alabaster/figs/toolbar.png");
const ALABASTER_CHAT_LEFT_PNG: &[u8] = include_bytes!("alabaster/figs/chat_left.png");
const ALABASTER_CHAT_RIGHT_PNG: &[u8] = include_bytes!("alabaster/figs/chat_right.png");
const ALABASTER_SIDEBAR_PNG: &[u8] = include_bytes!("alabaster/figs/sidebar.png");
const ALABASTER_PANE_BG_LEFT_PNG: &[u8] = include_bytes!("alabaster/figs/pane_bg_left.png");
const ALABASTER_PANE_BG_RIGHT_PNG: &[u8] = include_bytes!("alabaster/figs/pane_bg_right.png");
const ALABASTER_POPUP_LIST_PNG: &[u8] = include_bytes!("alabaster/figs/popup_list.png");
const ALABASTER_POPUP_DETAIL_PNG: &[u8] = include_bytes!("alabaster/figs/popup_detail.png");
const ALABASTER_MODAL_BG_PNG: &[u8] = include_bytes!("alabaster/figs/modal_bg.png");
const ALABASTER_MODAL_CREST_PNG: &[u8] = include_bytes!("alabaster/figs/modal_crest.png");

/// Peak opacity baked into legacy procedurally generated overlay PNGs.
const LEGACY_PNG_BASE_OPACITY: f32 = 0.68;

/// Peak opacity baked into full-alpha vector PNG assets.
const FULL_ALPHA_PNG_BASE_OPACITY: f32 = 1.0;

/// Inner trapezoid width fraction and height ratio baked into `figs/modal_crest.png`.
const MODAL_CREST_WIDTH_FRAC: f32 = 0.90;
const MODAL_CREST_HEIGHT_SCALE: f32 = 24.0 / 14.0;

/// Standardized decorative surface slot selecting which `figs/*.png` asset to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecorSlot {
    /// Wide overlay along the top global toolbar (`figs/toolbar.png`).
    Toolbar,
    /// Top-left artwork (`figs/chat_left.png`) behind AI Chat.
    ChatLeft,
    /// Bottom-right artwork (`figs/chat_right.png`) behind AI Chat.
    ChatRight,
    /// Vertical overlay for flanking sidebars (`figs/sidebar.png`).
    Sidebar,
    /// Top-left sparse-to-dense editor/preview background (`figs/pane_bg_left.png`).
    PaneBgLeft,
    /// Bottom-right sparse-to-dense editor/preview background (`figs/pane_bg_right.png`).
    PaneBgRight,
    /// Full-size overlay inside floating modals (`figs/modal_bg.png`).
    Modal,
    /// Compact overlay inside the autocomplete list popup (`figs/popup_list.png`).
    PopupList,
    /// Compact overlay inside autocomplete detail/hover popups (`figs/popup_detail.png`).
    PopupDetail,
}

/// Declarative layout and opacity profile for one [`DecorSlot`].
#[derive(Clone, Copy, Debug)]
struct DecorPlacement {
    base_size: egui::Vec2,
    anchor: egui::Align2,
    inset: egui::Vec2,
    base_opacity: f32,
}

/// Cached GPU texture handles for a theme's `figs/*.png` decorative assets.
#[derive(Clone)]
pub struct ThemeAssets {
    pub toolbar: egui::TextureHandle,
    pub chat_left: egui::TextureHandle,
    pub chat_right: egui::TextureHandle,
    pub sidebar: egui::TextureHandle,
    pub pane_bg_left: egui::TextureHandle,
    pub pane_bg_right: egui::TextureHandle,
    pub popup_list: egui::TextureHandle,
    pub popup_detail: egui::TextureHandle,
    /// Full-size modal backdrop (`figs/modal_bg.png`) rendered with aspect-preserving cover.
    pub modal_bg: egui::TextureHandle,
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

/// Returns the declarative placement and baked base opacity for `slot`.
fn slot_placement(slot: DecorSlot) -> DecorPlacement {
    match slot {
        DecorSlot::Toolbar => DecorPlacement {
            base_size: egui::Vec2::ZERO, // Height-filled along the ribbon width.
            anchor: egui::Align2::RIGHT_CENTER,
            inset: egui::Vec2::ZERO,
            base_opacity: FULL_ALPHA_PNG_BASE_OPACITY,
        },
        DecorSlot::ChatLeft => DecorPlacement {
            base_size: egui::vec2(640.0, 640.0),
            anchor: egui::Align2::LEFT_TOP,
            inset: egui::Vec2::ZERO,
            base_opacity: FULL_ALPHA_PNG_BASE_OPACITY,
        },
        DecorSlot::ChatRight => DecorPlacement {
            base_size: egui::vec2(640.0, 640.0),
            anchor: egui::Align2::RIGHT_BOTTOM,
            inset: egui::vec2(4.0, 4.0),
            base_opacity: FULL_ALPHA_PNG_BASE_OPACITY,
        },
        DecorSlot::PaneBgLeft => DecorPlacement {
            base_size: egui::vec2(2048.0, 2048.0),
            anchor: egui::Align2::LEFT_TOP,
            inset: egui::vec2(10.0, 10.0),
            base_opacity: FULL_ALPHA_PNG_BASE_OPACITY,
        },
        DecorSlot::PaneBgRight => DecorPlacement {
            base_size: egui::vec2(2048.0, 2048.0),
            anchor: egui::Align2::RIGHT_BOTTOM,
            inset: egui::vec2(10.0, 10.0),
            base_opacity: FULL_ALPHA_PNG_BASE_OPACITY,
        },
        DecorSlot::Sidebar => DecorPlacement {
            base_size: egui::vec2(260.0, 560.0),
            anchor: egui::Align2::CENTER_BOTTOM,
            inset: egui::vec2(4.0, 6.0),
            base_opacity: LEGACY_PNG_BASE_OPACITY,
        },
        DecorSlot::PopupList => DecorPlacement {
            base_size: egui::vec2(260.0, 240.0),
            anchor: egui::Align2::CENTER_BOTTOM,
            inset: egui::vec2(4.0, 4.0),
            base_opacity: LEGACY_PNG_BASE_OPACITY,
        },
        DecorSlot::Modal | DecorSlot::PopupDetail => DecorPlacement {
            base_size: egui::vec2(360.0, 300.0),
            anchor: egui::Align2::RIGHT_BOTTOM,
            inset: egui::vec2(6.0, 6.0),
            base_opacity: LEGACY_PNG_BASE_OPACITY,
        },
    }
}

/// Fits a texture cleanly inside `clip_rect` (shrunk by `inset`) while preserving aspect ratio
/// and capping drawn dimensions to `max_size`. Used for slots whose full sparse-to-dense or
/// popup artwork should remain visible across narrow and wide panes alike.
fn fit_slot_rect(
    tex_size: egui::Vec2,
    clip_rect: egui::Rect,
    max_size: egui::Vec2,
    anchor: egui::Align2,
    inset: egui::Vec2,
) -> egui::Rect {
    let inner = clip_rect.shrink2(inset);
    let bounds = if inner.is_positive() {
        inner
    } else {
        clip_rect
    };
    let tw = tex_size.x.max(1.0);
    let th = tex_size.y.max(1.0);
    let cap_w = max_size.x.min(bounds.width());
    let cap_h = max_size.y.min(bounds.height());
    let scale = (cap_w / tw).min(cap_h / th);
    let size = egui::vec2((tw * scale).max(16.0), (th * scale).max(16.0));
    anchor.align_size_within_rect(size, bounds)
}

/// Anchors and bounds a decorative texture within `clip_rect`, preserving aspect ratio
/// regardless of source PNG pixel dimensions.
fn slot_draw_rect(
    tex_size: egui::Vec2,
    clip_rect: egui::Rect,
    slot: DecorSlot,
    user_scale: f32,
) -> egui::Rect {
    let s = user_scale.clamp(0.25, 1.5);
    if slot == DecorSlot::Toolbar {
        let h = clip_rect.height().max(20.0);
        let w = (h * (tex_size.x.max(1.0) / tex_size.y.max(1.0))).min(clip_rect.width() * 0.96);
        let draw_h = w * (tex_size.y.max(1.0) / tex_size.x.max(1.0));
        return egui::Rect::from_min_size(
            egui::pos2(clip_rect.right() - w, clip_rect.center().y - draw_h * 0.5),
            egui::vec2(w, draw_h),
        );
    }
    let p = slot_placement(slot);
    if matches!(
        slot,
        DecorSlot::PopupList | DecorSlot::PaneBgLeft | DecorSlot::PaneBgRight
    ) {
        // Fit PopupList so short autocomplete boxes never crop upper stars, and fit
        // PaneBgLeft / PaneBgRight to the live panel bounds (capped at 2048px) so
        // left-to-right sparse-to-dense framing scales smoothly on narrow and wide screens.
        return fit_slot_rect(tex_size, clip_rect, p.base_size * s, p.anchor, p.inset);
    }
    reveal_slot_rect(tex_size, clip_rect, p.base_size * s, p.anchor, p.inset)
}

#[inline]
fn slot_base_opacity(slot: DecorSlot) -> f32 {
    slot_placement(slot).base_opacity
}

#[inline]
fn opacity_tint(target_opacity: f32, base_opacity: f32) -> egui::Color32 {
    let scale = (target_opacity / base_opacity.max(f32::EPSILON)).clamp(0.0, 1.0);
    let a = (scale * 255.0).round() as u8;
    egui::Color32::from_rgba_unmultiplied(255, 255, 255, a)
}

impl ThemeAssets {
    /// Returns cached [`ThemeAssets`] for the active theme pack (`is_dark` selects
    /// **Gilded Bastion Dark** vs **Alabaster Citadel**). Stores only the single active
    /// set so toggling modes drops the inactive theme's GPU textures immediately.
    pub fn get_for(ctx: &egui::Context, is_dark: bool) -> Self {
        let id = egui::Id::new("ccslips_active_theme_assets");
        if let Some((cached_dark, cached)) = ctx.data(|d| d.get_temp::<(bool, Self)>(id))
            && cached_dark == is_dark
        {
            return cached;
        }
        let assets = if is_dark {
            Self {
                toolbar: load_texture(ctx, "gb_decor_toolbar", TOOLBAR_PNG),
                chat_left: load_texture(ctx, "gb_decor_chat_left", CHAT_LEFT_PNG),
                chat_right: load_texture(ctx, "gb_decor_chat_right", CHAT_RIGHT_PNG),
                sidebar: load_texture(ctx, "gb_decor_sidebar", SIDEBAR_PNG),
                pane_bg_left: load_texture(ctx, "gb_decor_pane_bg_left", PANE_BG_LEFT_PNG),
                pane_bg_right: load_texture(ctx, "gb_decor_pane_bg_right", PANE_BG_RIGHT_PNG),
                popup_list: load_texture(ctx, "gb_decor_popup_list", POPUP_LIST_PNG),
                popup_detail: load_texture(ctx, "gb_decor_popup_detail", POPUP_DETAIL_PNG),
                modal_bg: load_texture(ctx, "gb_decor_modal_bg", MODAL_BG_PNG),
                modal_crest: load_texture(ctx, "gb_modal_crest", MODAL_CREST_PNG),
            }
        } else {
            Self {
                toolbar: load_texture(ctx, "ac_decor_toolbar", ALABASTER_TOOLBAR_PNG),
                chat_left: load_texture(ctx, "ac_decor_chat_left", ALABASTER_CHAT_LEFT_PNG),
                chat_right: load_texture(ctx, "ac_decor_chat_right", ALABASTER_CHAT_RIGHT_PNG),
                sidebar: load_texture(ctx, "ac_decor_sidebar", ALABASTER_SIDEBAR_PNG),
                pane_bg_left: load_texture(
                    ctx,
                    "ac_decor_pane_bg_left",
                    ALABASTER_PANE_BG_LEFT_PNG,
                ),
                pane_bg_right: load_texture(
                    ctx,
                    "ac_decor_pane_bg_right",
                    ALABASTER_PANE_BG_RIGHT_PNG,
                ),
                popup_list: load_texture(ctx, "ac_decor_popup_list", ALABASTER_POPUP_LIST_PNG),
                popup_detail: load_texture(
                    ctx,
                    "ac_decor_popup_detail",
                    ALABASTER_POPUP_DETAIL_PNG,
                ),
                modal_bg: load_texture(ctx, "ac_decor_modal_bg", ALABASTER_MODAL_BG_PNG),
                modal_crest: load_texture(ctx, "ac_modal_crest", ALABASTER_MODAL_CREST_PNG),
            }
        };
        ctx.data_mut(|d| d.insert_temp(id, (is_dark, assets.clone())));
        assets
    }

    /// Convenience wrapper returning **Gilded Bastion Dark** assets.
    #[cfg(test)]
    pub fn get(ctx: &egui::Context) -> Self {
        Self::get_for(ctx, true)
    }

    /// Builds a single clipped decorative quad shape for `slot` at default scale (`1.0`).
    pub fn decor_shape(
        &self,
        rect: egui::Rect,
        slot: DecorSlot,
        target_opacity: f32,
    ) -> Option<egui::Shape> {
        self.decor_shape_scaled(rect, slot, target_opacity, 1.0)
    }

    /// Builds a single clipped decorative quad shape for `slot` with a `user_scale` multiplier.
    pub fn decor_shape_scaled(
        &self,
        rect: egui::Rect,
        slot: DecorSlot,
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
        // Full-size modal overlay covers the whole window proportionally so left and right
        // motifs remain anchored across wide and tall popout sizes.
        if slot == DecorSlot::Modal {
            let ts = self.modal_bg.size_vec2();
            let tw = ts.x.max(1.0);
            let th = ts.y.max(1.0);
            let scale = (rect.width() / tw).max(rect.height() / th) * user_scale.clamp(0.25, 1.5);
            let draw_rect =
                egui::Rect::from_center_size(rect.center(), egui::vec2(tw * scale, th * scale));
            let tint = opacity_tint(target_opacity, FULL_ALPHA_PNG_BASE_OPACITY);
            return textured_quad_clipped(self.modal_bg.id(), draw_rect, rect, tint);
        }
        let tex = match slot {
            DecorSlot::Toolbar => &self.toolbar,
            DecorSlot::ChatLeft => &self.chat_left,
            DecorSlot::ChatRight => &self.chat_right,
            DecorSlot::Sidebar => &self.sidebar,
            DecorSlot::PaneBgLeft => &self.pane_bg_left,
            DecorSlot::PaneBgRight => &self.pane_bg_right,
            DecorSlot::PopupList => &self.popup_list,
            DecorSlot::Modal | DecorSlot::PopupDetail => &self.popup_detail,
        };
        let draw_rect = slot_draw_rect(tex.size_vec2(), rect, slot, user_scale);
        let tint = opacity_tint(target_opacity, slot_base_opacity(slot));
        textured_quad_clipped(tex.id(), draw_rect, rect, tint)
    }

    /// Paints a clipped decorative PNG directly onto `painter`.
    pub fn draw_decor(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        slot: DecorSlot,
        target_opacity: f32,
    ) {
        self.draw_decor_scaled(painter, rect, slot, target_opacity, 1.0);
    }

    /// Paints a clipped decorative PNG directly onto `painter` with a `user_scale` multiplier.
    pub fn draw_decor_scaled(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        slot: DecorSlot,
        target_opacity: f32,
        user_scale: f32,
    ) {
        if let Some(shape) = self.decor_shape_scaled(rect, slot, target_opacity, user_scale) {
            painter.add(shape);
        }
    }

    /// Paints both split AI Chat backdrop layers (`ChatLeft` + `ChatRight`).
    pub fn draw_chat_backdrop(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        left_opacity: f32,
        right_opacity: f32,
    ) {
        self.draw_decor(painter, rect, DecorSlot::ChatLeft, left_opacity);
        self.draw_decor(painter, rect, DecorSlot::ChatRight, right_opacity);
    }

    /// Paints both split editor/general pane backdrop layers (`PaneBgLeft` + `PaneBgRight`).
    pub fn draw_pane_backdrop(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        left_opacity: f32,
        right_opacity: f32,
    ) {
        self.draw_decor(painter, rect, DecorSlot::PaneBgLeft, left_opacity);
        self.draw_decor(painter, rect, DecorSlot::PaneBgRight, right_opacity);
    }

    /// Populates a pre-allocated background `ShapeIdx` slot with a clipped decorative PNG.
    pub fn draw_decor_slot(
        &self,
        painter: &egui::Painter,
        shape_idx: egui::layers::ShapeIdx,
        rect: egui::Rect,
        slot: DecorSlot,
        target_opacity: f32,
    ) {
        self.draw_decor_slot_scaled(painter, shape_idx, rect, slot, target_opacity, 1.0);
    }

    /// Populates a pre-allocated background `ShapeIdx` slot with a scaled decorative PNG.
    pub fn draw_decor_slot_scaled(
        &self,
        painter: &egui::Painter,
        shape_idx: egui::layers::ShapeIdx,
        rect: egui::Rect,
        slot: DecorSlot,
        target_opacity: f32,
        user_scale: f32,
    ) {
        if let Some(shape) = self.decor_shape_scaled(rect, slot, target_opacity, user_scale) {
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
    fn all_embedded_theme_figs_decode_with_alpha() {
        let cases = [
            ("bastion/figs/toolbar.png", TOOLBAR_PNG),
            ("bastion/figs/chat_left.png", CHAT_LEFT_PNG),
            ("bastion/figs/chat_right.png", CHAT_RIGHT_PNG),
            ("bastion/figs/sidebar.png", SIDEBAR_PNG),
            ("bastion/figs/pane_bg_left.png", PANE_BG_LEFT_PNG),
            ("bastion/figs/pane_bg_right.png", PANE_BG_RIGHT_PNG),
            ("bastion/figs/popup_list.png", POPUP_LIST_PNG),
            ("bastion/figs/popup_detail.png", POPUP_DETAIL_PNG),
            ("bastion/figs/modal_bg.png", MODAL_BG_PNG),
            ("bastion/figs/modal_crest.png", MODAL_CREST_PNG),
            ("alabaster/figs/toolbar.png", ALABASTER_TOOLBAR_PNG),
            ("alabaster/figs/chat_left.png", ALABASTER_CHAT_LEFT_PNG),
            ("alabaster/figs/chat_right.png", ALABASTER_CHAT_RIGHT_PNG),
            ("alabaster/figs/sidebar.png", ALABASTER_SIDEBAR_PNG),
            (
                "alabaster/figs/pane_bg_left.png",
                ALABASTER_PANE_BG_LEFT_PNG,
            ),
            (
                "alabaster/figs/pane_bg_right.png",
                ALABASTER_PANE_BG_RIGHT_PNG,
            ),
            ("alabaster/figs/popup_list.png", ALABASTER_POPUP_LIST_PNG),
            (
                "alabaster/figs/popup_detail.png",
                ALABASTER_POPUP_DETAIL_PNG,
            ),
            ("alabaster/figs/modal_bg.png", ALABASTER_MODAL_BG_PNG),
            ("alabaster/figs/modal_crest.png", ALABASTER_MODAL_CREST_PNG),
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
        let l1 = ThemeAssets::get_for(&ctx, false);
        let a3 = ThemeAssets::get_for(&ctx, true);
        assert_eq!(a1.chat_left.id(), a2.chat_left.id());
        assert_eq!(a1.chat_right.id(), a2.chat_right.id());
        assert_eq!(a1.pane_bg_left.id(), a2.pane_bg_left.id());
        assert_eq!(a1.pane_bg_right.id(), a2.pane_bg_right.id());
        assert_ne!(a1.pane_bg_left.id(), a1.pane_bg_right.id());
        assert_ne!(a1.pane_bg_left.id(), l1.pane_bg_left.id());
        assert_ne!(a1.pane_bg_right.id(), l1.pane_bg_right.id());
        assert_eq!(a1.modal_crest.id(), a2.modal_crest.id());
        assert_ne!(a1.modal_bg.id(), l1.modal_bg.id());
        assert_ne!(a1.toolbar.id(), l1.toolbar.id());
        // Single active slot: switching dark -> light -> dark replaces rather than pinning both.
        assert_ne!(a1.toolbar.id(), a3.toolbar.id());

        let draw = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(100.0, 100.0));
        let clip = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(50.0, 40.0));
        let tint = opacity_tint(0.14, slot_base_opacity(DecorSlot::Modal));
        let shape = textured_quad_clipped(a1.popup_detail.id(), draw, clip, tint)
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
        let huge_pane = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2400.0, 2200.0));
        let draw_left = slot_draw_rect(pane_tex, huge_pane, DecorSlot::PaneBgLeft, 1.0);
        let draw_right = slot_draw_rect(pane_tex, huge_pane, DecorSlot::PaneBgRight, 1.0);

        assert!(huge_pane.contains_rect(draw_left));
        assert!(huge_pane.contains_rect(draw_right));
        assert!(draw_left.width() <= 2048.01 && draw_left.height() <= 2048.01);
        assert!(draw_right.width() <= 2048.01 && draw_right.height() <= 2048.01);
        assert_eq!(draw_left.left_top(), egui::pos2(10.0, 10.0));
        assert_eq!(draw_right.right_bottom(), egui::pos2(2390.0, 2190.0));
        let expected_aspect = pane_tex.x / pane_tex.y;
        let actual_aspect = draw_right.width() / draw_right.height();
        assert!((expected_aspect - actual_aspect).abs() < 1e-3);

        let sq_tex = egui::vec2(2048.0, 2048.0);
        let narrow_pane = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 700.0));
        let narrow_left = slot_draw_rect(sq_tex, narrow_pane, DecorSlot::PaneBgLeft, 1.0);
        assert!(narrow_pane.contains_rect(narrow_left));
        assert!((narrow_left.width() - 400.0).abs() < 0.01);
        assert_eq!(narrow_left.left_top(), egui::pos2(10.0, 10.0));

        let wide_pane = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
        let wide_left = slot_draw_rect(sq_tex, wide_pane, DecorSlot::PaneBgLeft, 1.0);
        let wide_right = slot_draw_rect(sq_tex, wide_pane, DecorSlot::PaneBgRight, 1.0);
        assert!((wide_left.width() - 880.0).abs() < 0.01);
        assert!((wide_right.width() - 880.0).abs() < 0.01);
        assert_eq!(wide_left.left_top(), egui::pos2(10.0, 10.0));
        assert_eq!(wide_right.right_bottom(), egui::pos2(1590.0, 890.0));

        let chat_left = slot_draw_rect(
            egui::vec2(896.0, 1344.0),
            large_pane,
            DecorSlot::ChatLeft,
            1.0,
        );
        assert_eq!(chat_left.left_top(), large_pane.left_top());
        assert!(chat_left.width() <= 640.01 && chat_left.height() <= 640.01);

        // Short autocomplete popup must fit the whole PopupList constellation inside bounds.
        let short_popup = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(240.0, 120.0));
        let popup_draw = slot_draw_rect(
            egui::vec2(216.0, 232.0),
            short_popup,
            DecorSlot::PopupList,
            1.0,
        );
        assert!(short_popup.contains_rect(popup_draw));
        assert!(popup_draw.height() <= 112.01);
    }
}
