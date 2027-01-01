//! Shared theme-agnostic UI palette, pill badges, duration formatting, startup
//! system Unicode fallback font loader, and standardized theme-pack facade.
//!
//! Each visual theme lives under `src/ui/theme/<topic>/` with its decorative PNG
//! overlays placed under `src/ui/theme/<topic>/figs/`:
//! - `figs/toolbar.png` (`DecorSlot::Toolbar`)
//! - `figs/chat_left.png` (`DecorSlot::ChatLeft`)
//! - `figs/chat_right.png` (`DecorSlot::ChatRight`)
//! - `figs/sidebar.png` (`DecorSlot::Sidebar`)
//! - `figs/pane_bg_left.png` (`DecorSlot::PaneBgLeft`)
//! - `figs/pane_bg_right.png` (`DecorSlot::PaneBgRight`)
//! - `figs/popup_list.png` (`DecorSlot::PopupList`)
//! - `figs/popup_detail.png` (`DecorSlot::PopupDetail`)
//! - `figs/modal_bg.png` (`DecorSlot::Modal`)
//! - `figs/modal_crest.png` (top crest inside floating modals)
//!
//! Callers outside `src/ui/theme/` should import through the facade re-exports below
//! (`theme::controls`, `theme::panels`, `theme::chat`, `theme::toolbar`, `theme::windows`,
//! `theme::popups`, `theme::apply_visuals`, `theme::DecorSlot`) rather than directly
//! referencing a specific theme module such as [`bastion`].

pub mod alabaster;
pub mod bastion;
pub mod controls;
pub mod geometry;
pub mod load_theme;
pub mod palette;
pub mod popups;
pub mod toolbar;
pub mod windows;

// Generic theme facade re-exports shared across dark (`bastion`) and light (`alabaster`) packs.
pub use crate::utils::format_duration_ms;
pub use geometry::{
    chamfered_gradient_shape, chamfered_points, lerp_color, paint_horizontal_3stop_gradient,
    paint_vertical_gradient, top_chamfered_points_asym, vertical_gradient_shape,
};
pub use load_theme::{DecorSlot, ThemeAssets};
pub use palette::{ResolvedCitadel, apply_visuals};

/// Shared sizing, hit-testing, and label rendering for the top-right `Sessions` button.
pub(crate) fn session_button_shell(
    ui: &mut egui::Ui,
    pad_w: f32,
    min_w: f32,
    text_offset_x: f32,
    fg: egui::Color32,
    paint_chrome: impl FnOnce(&egui::Painter, egui::Rect, bool),
) -> egui::Response {
    const LABEL: &str = "Sessions";
    let font_id = egui::FontId::proportional(11.5);
    let text_w = ui.fonts(|f| {
        f.layout_no_wrap(LABEL.to_string(), font_id.clone(), fg)
            .size()
            .x
    });
    let w = (text_w + pad_w).max(min_w);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 22.0), egui::Sense::click());
    let painter = ui.painter();
    paint_chrome(painter, rect, resp.hovered());
    painter.text(
        egui::pos2(rect.left() + text_offset_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        LABEL,
        font_id,
        fg,
    );
    resp
}

/// Unified panel boundary, interlocking tab, and editor surface interface.
///
/// Dispatches cleanly between **Gilded Bastion Dark** (`bastion::panels`) and
/// **Alabaster Citadel** (`alabaster::panels`) based on `ResolvedCitadel::is_dark`.
pub mod panels {
    use super::{ResolvedCitadel, alabaster, bastion};
    use eframe::egui;

    pub fn active_file_row_shape(rect: egui::Rect, c: &ResolvedCitadel) -> egui::Shape {
        if c.is_dark {
            bastion::panels::active_file_row_shape(rect, c)
        } else {
            alabaster::panels::active_file_row_shape(rect, c)
        }
    }

    pub fn paint_concentric_moat_frame(
        painter: &egui::Painter,
        rect: egui::Rect,
        c: &ResolvedCitadel,
        outer_cut: f32,
    ) {
        if c.is_dark {
            bastion::panels::paint_concentric_moat_frame(painter, rect, c, outer_cut);
        } else {
            alabaster::panels::paint_concentric_moat_frame(painter, rect, c, outer_cut);
        }
    }

    pub fn paint_panel_backdrop(
        ctx: &egui::Context,
        painter: &egui::Painter,
        rect: egui::Rect,
        c: &ResolvedCitadel,
        concentric_frame: bool,
    ) {
        if c.is_dark {
            bastion::panels::paint_panel_backdrop(ctx, painter, rect, c, concentric_frame);
        } else {
            alabaster::panels::paint_panel_backdrop(ctx, painter, rect, c, concentric_frame);
        }
    }

    pub fn paint_panel_tab_baseline(
        painter: &egui::Painter,
        slot: egui::layers::ShapeIdx,
        visual_rect: egui::Rect,
        y: f32,
        tab_end_x: f32,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::panels::paint_panel_tab_baseline(painter, slot, visual_rect, y, tab_end_x, c);
        } else {
            alabaster::panels::paint_panel_tab_baseline(
                painter,
                slot,
                visual_rect,
                y,
                tab_end_x,
                c,
            );
        }
    }

    #[inline]
    pub fn editor_active_line_bg(c: &ResolvedCitadel) -> egui::Color32 {
        if c.is_dark {
            bastion::panels::editor_active_line_bg(c)
        } else {
            alabaster::panels::editor_active_line_bg()
        }
    }

    #[inline]
    pub fn editor_active_gutter_color(c: &ResolvedCitadel) -> egui::Color32 {
        if c.is_dark {
            bastion::panels::editor_active_gutter_color(c)
        } else {
            alabaster::panels::editor_active_gutter_color(c)
        }
    }

    pub fn paint_central_backdrop(
        ctx: &egui::Context,
        painter: &egui::Painter,
        rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::panels::paint_central_backdrop(ctx, painter, rect, c);
        } else {
            alabaster::panels::paint_central_backdrop(ctx, painter, rect, c);
        }
    }

    pub fn paint_editor_surface_backdrop(
        ctx: &egui::Context,
        painter: &egui::Painter,
        rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::panels::paint_editor_surface_backdrop(ctx, painter, rect, c);
        } else {
            alabaster::panels::paint_editor_surface_backdrop(ctx, painter, rect, c);
        }
    }

    pub fn paint_central_tab_bar_baseline(
        painter: &egui::Painter,
        slot: egui::layers::ShapeIdx,
        bar_rect: egui::Rect,
        y: f32,
        tab_end_x: f32,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::panels::paint_central_tab_bar_baseline(
                painter, slot, bar_rect, y, tab_end_x, c,
            );
        } else {
            alabaster::panels::paint_central_tab_bar_baseline(
                painter, slot, bar_rect, y, tab_end_x, c,
            );
        }
    }

    pub fn paint_interlocking_tab(
        painter: &egui::Painter,
        bg_idx: egui::layers::ShapeIdx,
        rect: egui::Rect,
        is_active: bool,
        stroke_override: Option<egui::Color32>,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::panels::paint_interlocking_tab(
                painter,
                bg_idx,
                rect,
                is_active,
                stroke_override,
                c,
            );
        } else {
            alabaster::panels::paint_interlocking_tab(
                painter,
                bg_idx,
                rect,
                is_active,
                stroke_override,
                c,
            );
        }
    }

    pub fn paint_right_tab_accent_slot(
        painter: &egui::Painter,
        slot: egui::layers::ShapeIdx,
        btn_rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::panels::paint_right_tab_accent(painter, btn_rect, c);
        } else {
            alabaster::panels::paint_right_tab_accent_slot(painter, slot, btn_rect);
        }
    }

    pub fn paint_right_tab_inactive_tick(
        painter: &egui::Painter,
        btn_rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if !c.is_dark {
            alabaster::panels::paint_right_tab_inactive_tick(painter, btn_rect);
        }
    }
}

/// Unified AI Chat backdrop, cards, dividers, quick-action chips, and composer chrome.
///
/// Dispatches cleanly between **Gilded Bastion Dark** (`bastion::chat`) and
/// **Alabaster Citadel** (`alabaster::chat`) based on `ResolvedCitadel::is_dark`.
pub mod chat {
    use super::{ResolvedCitadel, alabaster, bastion};
    use eframe::egui;

    pub fn paint_chat_backdrop(ui: &egui::Ui, rect: egui::Rect, c: &ResolvedCitadel) {
        if c.is_dark {
            bastion::chat::paint_chat_backdrop(ui, rect, c);
        } else {
            alabaster::chat::paint_chat_backdrop(ui, rect, c);
        }
    }

    pub fn chat_card_shape(
        rect: egui::Rect,
        fill: egui::Color32,
        border: egui::Color32,
        c: &ResolvedCitadel,
    ) -> egui::Shape {
        if c.is_dark {
            bastion::chat::chat_card_shape(rect, fill, border, c)
        } else {
            alabaster::chat::chat_card_shape(rect, fill, border, c)
        }
    }

    pub fn paint_filigree_divider(ui: &mut egui::Ui, label: &str, c: &ResolvedCitadel) {
        if c.is_dark {
            bastion::chat::paint_filigree_divider(ui, label, c);
        } else {
            alabaster::chat::paint_filigree_divider(ui, label, c);
        }
    }

    pub fn paint_chat_section_boundary(ui: &mut egui::Ui, c: &ResolvedCitadel) {
        if c.is_dark {
            bastion::chat::paint_chat_section_boundary(ui, c);
        } else {
            alabaster::chat::paint_chat_section_boundary(ui, c);
        }
    }

    /// Paints the composer status trace on the quick-action row for themes that place status
    /// above the composer box (**Alabaster Citadel**). No-op under **Gilded Bastion Dark**,
    /// which renders status on the centered top filigree plaque inside `paint_composer_frame()`.
    pub fn paint_composer_status_trace(
        ui: &mut egui::Ui,
        badge_text: &str,
        badge_color: egui::Color32,
        c: &ResolvedCitadel,
    ) {
        if !c.is_dark {
            alabaster::chat::paint_composer_status_trace(ui, badge_text, badge_color);
        }
    }

    pub fn paint_composer_frame(
        painter: &egui::Painter,
        slot: egui::layers::ShapeIdx,
        rect: egui::Rect,
        badge_text: &str,
        badge_color: egui::Color32,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::chat::paint_composer_frame(painter, slot, rect, badge_text, badge_color, c);
        } else {
            alabaster::chat::paint_composer_frame(painter, slot, rect, c);
        }
    }

    pub fn crimson_chip_button(
        ui: &mut egui::Ui,
        text: &str,
        enabled: bool,
        citadel: Option<&ResolvedCitadel>,
    ) -> egui::Response {
        match citadel {
            Some(c) if !c.is_dark => alabaster::chat::quick_action_chip(ui, text, enabled, c),
            other => bastion::chat::crimson_chip_button(ui, text, enabled, other),
        }
    }

    pub fn paint_footer_strip_divider(ui: &mut egui::Ui, c: &ResolvedCitadel) {
        if c.is_dark {
            bastion::chat::paint_footer_strip_divider(ui, c);
        } else {
            alabaster::chat::paint_footer_strip_divider(ui, c);
        }
    }

    pub fn paint_right_tab_flourish(
        painter: &egui::Painter,
        rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::chat::paint_right_tab_flourish(painter, rect, c);
        } else {
            alabaster::chat::paint_right_tab_flourish(painter, rect, c);
        }
    }

    /// Unified Session Ledger button and window-body chrome facade (the outer window uses
    /// the common `floating_window` + `with_window_backdrop` title bar and modal frame).
    pub fn session_button(
        ui: &mut egui::Ui,
        active_open: bool,
        c: &ResolvedCitadel,
    ) -> egui::Response {
        if c.is_dark {
            bastion::sessions::session_button(ui, active_open, c)
        } else {
            alabaster::sessions::session_button(ui, active_open, c)
        }
    }

    pub fn paint_session_row_bg(
        painter: &egui::Painter,
        rect: egui::Rect,
        idx: usize,
        is_active: bool,
        is_selected: bool,
        is_pinned: bool,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::sessions::paint_ribbon_row_bg(painter, rect, is_active, is_selected, idx, c);
        } else {
            alabaster::sessions::paint_indexed_row_bg(
                painter,
                rect,
                idx,
                is_active,
                is_selected,
                is_pinned,
                c,
            );
        }
    }

    /// Paints the session dossier card chrome (hero bevel on Dark; white card + slate header on Light).
    pub fn paint_session_dossier_shell(
        painter: &egui::Painter,
        card_rect: egui::Rect,
        header_rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::sessions::paint_dossier_hero_frame(painter, card_rect, c);
        } else {
            alabaster::sessions::paint_dossier_card_frame(painter, card_rect);
            alabaster::sessions::paint_dossier_header_strip(painter, header_rect);
        }
    }

    /// Paints theme-specific Session Ledger micro-ornaments (row icon, title astra, divider pip,
    /// search accent, and optional Light-mode token meter bar).
    pub fn paint_session_ornament(
        painter: &egui::Painter,
        rect: egui::Rect,
        is_active: bool,
        is_pinned: bool,
        kind: SessionOrnament,
        c: &ResolvedCitadel,
    ) {
        match (c.is_dark, kind) {
            (true, SessionOrnament::RowIcon) => {
                bastion::sessions::paint_row_icon(painter, rect.center(), is_active, is_pinned, c);
            }
            (true, SessionOrnament::HeroAstra) => {
                bastion::sessions::paint_hero_astra(painter, rect.center(), c);
            }
            (true, SessionOrnament::DividerDiamond) => {
                bastion::sessions::paint_divider_diamond(painter, rect.center(), c);
            }
            (false, SessionOrnament::SearchAccent) => {
                alabaster::sessions::paint_search_accent(painter, rect);
            }
            (false, SessionOrnament::TokenMeter(ratio)) => {
                alabaster::sessions::paint_token_meter_bar(painter, rect, ratio);
            }
            _ => {}
        }
    }

    pub fn paint_session_tag_chip(
        painter: &egui::Painter,
        rect: egui::Rect,
        label: &str,
        font: egui::FontId,
        is_gold: bool,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::sessions::paint_tag_chip(painter, rect, label, font, is_gold, c);
        } else {
            alabaster::sessions::paint_tag_chip(painter, rect, label, font, is_gold, c);
        }
    }

    pub fn paint_session_add_tag_outline(
        painter: &egui::Painter,
        rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::sessions::paint_add_tag_outline(painter, rect, c);
        } else {
            painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.0, c.line_inner_wall));
        }
    }

    pub fn paint_session_stat_tile(
        painter: &egui::Painter,
        rect: egui::Rect,
        slot_idx: usize,
        value: &str,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::sessions::paint_stat_tile(painter, rect, slot_idx, value, c);
        } else {
            alabaster::sessions::paint_stat_tile(painter, rect, slot_idx, value, c);
        }
    }

    pub fn paint_session_preview_card_bg(
        painter: &egui::Painter,
        rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if c.is_dark {
            bastion::sessions::paint_preview_box_bg(painter, rect, c);
        } else {
            alabaster::sessions::paint_preview_card_bg(painter, rect);
        }
    }

    /// Theme-specific Session Ledger accent primitive selector.
    #[derive(Clone, Copy)]
    pub enum SessionOrnament {
        RowIcon,
        HeroAstra,
        DividerDiamond,
        SearchAccent,
        TokenMeter(f32),
    }

    pub fn paint_assistant_slate_header(
        painter: &egui::Painter,
        slot: egui::layers::ShapeIdx,
        rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if !c.is_dark {
            alabaster::chat::paint_assistant_slate_header(painter, slot, rect);
        }
    }

    pub fn paint_assistant_telemetry_accent(
        painter: &egui::Painter,
        rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if !c.is_dark {
            alabaster::chat::paint_assistant_telemetry_accent(painter, rect);
        }
    }

    pub fn paint_assistant_footer_accent(
        painter: &egui::Painter,
        rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if !c.is_dark {
            alabaster::chat::paint_assistant_footer_accent(painter, rect);
        }
    }

    pub fn paint_user_header_accent(
        painter: &egui::Painter,
        rect: egui::Rect,
        c: &ResolvedCitadel,
    ) {
        if !c.is_dark {
            alabaster::chat::paint_user_header_accent(painter, rect);
        }
    }

    /// Returns `(telemetry_bg, telemetry_border, btn_bg, btn_border, body_fg, muted_fg)` for
    /// light-mode **Alabaster Citadel** slate-header cards (`None` under Bastion Dark / fallback).
    pub fn slate_card_colors(
        c: &ResolvedCitadel,
    ) -> Option<(
        egui::Color32,
        egui::Color32,
        egui::Color32,
        egui::Color32,
        egui::Color32,
        egui::Color32,
    )> {
        (!c.is_dark).then_some((
            alabaster::SLATE_TELEMETRY_BG,
            alabaster::SLATE_TELEMETRY_BORDER,
            alabaster::SLATE_BTN_BG,
            alabaster::SLATE_BTN_BORDER,
            alabaster::SLATE_BODY_TEXT,
            alabaster::SLATE_MUTED_TEXT,
        ))
    }

    /// `(bg, border, fg)` palette for one slate-header pill badge.
    pub type SlatePillColors = (egui::Color32, egui::Color32, egui::Color32);

    /// Returns `(done, stateless)` pill colors for light-mode card header badges.
    pub fn slate_header_pill_colors(
        c: &ResolvedCitadel,
    ) -> Option<(SlatePillColors, SlatePillColors)> {
        (!c.is_dark).then_some((
            (
                alabaster::SLATE_DONE_BG,
                alabaster::SLATE_DONE_BORDER,
                alabaster::SLATE_DONE_TEXT,
            ),
            (
                alabaster::SLATE_STATELESS_BG,
                alabaster::SLATE_STATELESS_BORDER,
                alabaster::SLATE_MUTED_TEXT,
            ),
        ))
    }

    /// Returns `(title_fg, time_fg)` for light-mode `You` bubble header text.
    pub fn slate_user_header_colors(c: &ResolvedCitadel) -> Option<(egui::Color32, egui::Color32)> {
        (!c.is_dark).then_some((alabaster::SLATE_USER_TITLE, alabaster::SLATE_USER_TIME))
    }
}

use crate::CCslipsApp;
use crate::config::{CitadelTheme, parse_hex};
use crate::ui::markdown::MarkdownStyle;
use eframe::egui;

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
        let is_dark = app.config.ui.dark_mode;
        let citadel_opt = theme
            .citadel
            .as_ref()
            .map(|cfg| ResolvedCitadel::from_config_with_mode(cfg, is_dark))
            .or_else(|| {
                Some(if is_dark {
                    ResolvedCitadel::from_config_with_mode(&CitadelTheme::gilded_bastion(), true)
                } else {
                    ResolvedCitadel::from_config_with_mode(
                        &CitadelTheme::alabaster_citadel(),
                        false,
                    )
                })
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
                warn: if c.is_dark {
                    c.line_gold_bright
                } else {
                    c.accent_warm
                },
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
            if c.is_dark {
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
                    link: c.decor_blue_accent,
                }
            } else {
                // Calm, low-glare editorial Markdown tokens for **Alabaster Citadel**.
                MarkdownStyle {
                    font_size,
                    body: c.text_primary,
                    muted: c.text_secondary,
                    h1: c.text_primary,
                    heading: egui::Color32::from_rgb(0x1F, 0x4E, 0x79),
                    bold: egui::Color32::from_rgb(0x1B, 0x5E, 0x9E),
                    accent: egui::Color32::from_rgb(0x8C, 0x6A, 0x3A),
                    nested_accent: egui::Color32::from_rgb(0x5A, 0x7A, 0x9A),
                    quote_accent: egui::Color32::from_rgb(0x3D, 0x60, 0x85),
                    quote_bg: egui::Color32::from_rgba_unmultiplied(0x5A, 0x7A, 0x9A, 16),
                    code_fg: egui::Color32::from_rgb(0x1C, 0x6E, 0x58),
                    code_bg: c.input_bg,
                    block_bg: c.input_bg,
                    border: c.line_inner_wall,
                    table_header_bg: egui::Color32::from_rgb(0xE6, 0xEF, 0xFA),
                    table_stripe_bg: egui::Color32::from_rgb(0xF7, 0xFA, 0xFE),
                    link: c.decor_blue_accent,
                }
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
                link: self.info,
            }
        }
    }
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
}
