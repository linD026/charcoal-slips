//! Shared parsed palette metrics and `egui::Visuals` setup for theme packs
//! (**Gilded Bastion Dark** and **Alabaster Citadel**).

use crate::config::{CitadelTheme, parse_hex};
use eframe::egui;

/// Pre-parsed colors and geometry metrics for the active theme pack
/// (**Gilded Bastion Dark** or **Alabaster Citadel**).
#[derive(Clone, Copy, Debug)]
pub struct ResolvedCitadel {
    /// `true` for dark themes (**Gilded Bastion Dark**), `false` for light (**Alabaster Citadel**).
    pub is_dark: bool,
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
    pub accent_success: egui::Color32,
    pub accent_success_bg: egui::Color32,
    pub accent_warm: egui::Color32,
    pub text_primary: egui::Color32,
    pub text_secondary: egui::Color32,
    pub text_muted: egui::Color32,
    pub chat_user_bg: egui::Color32,
    pub chat_assistant_bg: egui::Color32,
}

impl ResolvedCitadel {
    /// Parses a dark-mode [`CitadelTheme`] into GPU-ready `Color32` values (tests only).
    #[cfg(test)]
    pub fn from_config(cfg: &CitadelTheme) -> Self {
        Self::from_config_with_mode(cfg, true)
    }

    /// Parses a [`CitadelTheme`] with explicit dark/light polarity (`is_dark`).
    pub fn from_config_with_mode(cfg: &CitadelTheme, is_dark: bool) -> Self {
        Self {
            is_dark,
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
            accent_success: parse_hex(&cfg.accent_success),
            accent_success_bg: parse_hex(&cfg.accent_success_bg),
            accent_warm: parse_hex(&cfg.accent_warm),
            text_primary: parse_hex(&cfg.text_primary),
            text_secondary: parse_hex(&cfg.text_secondary),
            text_muted: parse_hex(&cfg.text_muted),
            chat_user_bg: parse_hex(&cfg.chat_user_bg),
            chat_assistant_bg: parse_hex(&cfg.chat_assistant_bg),
        }
    }
}

/// Applies **Gilded Bastion Dark** or **Alabaster Citadel** surface, widget, and
/// floating-window chrome colors to `visuals`.
pub fn apply_visuals(visuals: &mut egui::Visuals, c: &ResolvedCitadel) {
    let input_round = egui::Rounding::same(c.chamfer_input_px);
    let (inactive_weak, hovered_weak, shadow_alpha_popup, shadow_alpha_win) = if c.is_dark {
        (
            egui::Color32::from_rgb(0x23, 0x21, 0x2D),
            egui::Color32::from_rgb(0x2C, 0x29, 0x38),
            150,
            180,
        )
    } else {
        (
            egui::Color32::from_rgb(0xF3, 0xF7, 0xFD),
            egui::Color32::from_rgb(0xE3, 0xEE, 0xFA),
            36,
            48,
        )
    };
    visuals.panel_fill = c.moat_bg;
    visuals.window_fill = c.keep_modal_grad[0];
    visuals.window_stroke = egui::Stroke::new(1.0, c.line_gold_primary);
    visuals.window_rounding = egui::Rounding::same(c.chamfer_modal_px);
    visuals.extreme_bg_color = c.input_bg;
    visuals.faint_bg_color = c.sidebar_grad[0];
    visuals.code_bg_color = c.input_bg;
    visuals.override_text_color = Some(c.text_primary);
    visuals.widgets.noninteractive.bg_fill = c.sidebar_grad[1];
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, c.line_gold_dim);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, c.text_secondary);
    visuals.widgets.noninteractive.rounding = input_round;
    visuals.widgets.inactive.bg_fill = c.input_bg;
    visuals.widgets.inactive.weak_bg_fill = inactive_weak;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, c.line_gold_dim);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, c.text_primary);
    visuals.widgets.inactive.rounding = input_round;
    visuals.widgets.hovered.bg_fill = c.keep_modal_grad[0];
    visuals.widgets.hovered.weak_bg_fill = hovered_weak;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, c.line_gold_primary);
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, c.text_primary);
    visuals.widgets.hovered.rounding = input_round;
    visuals.widgets.active.bg_fill = c.decor_blue_fill;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, c.line_gold_bright);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, c.text_primary);
    visuals.widgets.active.rounding = input_round;
    visuals.widgets.open.bg_fill = c.keep_modal_grad[0];
    visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0, c.line_gold_primary);
    visuals.widgets.open.fg_stroke = egui::Stroke::new(1.0, c.text_primary);
    visuals.widgets.open.rounding = input_round;
    visuals.selection.bg_fill = c.decor_blue_fill;
    visuals.popup_shadow.color = egui::Color32::from_black_alpha(shadow_alpha_popup);
    visuals.window_shadow.color = egui::Color32::from_black_alpha(shadow_alpha_win);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_no_fallback_colors(resolved: &ResolvedCitadel, check_warm: bool) {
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
        if check_warm {
            assert_ne!(
                resolved.accent_warm, magenta,
                "unexpected invalid hex fallback"
            );
        }
    }

    #[test]
    fn gilded_bastion_palette_parses_without_fallback() {
        let resolved = ResolvedCitadel::from_config(&CitadelTheme::gilded_bastion());
        assert_no_fallback_colors(&resolved, false);
        assert!(resolved.constellation_opacity > 0.0 && resolved.constellation_opacity <= 0.25);
    }

    #[test]
    fn alabaster_citadel_palette_parses_without_fallback_and_has_light_polarity() {
        let resolved =
            ResolvedCitadel::from_config_with_mode(&CitadelTheme::alabaster_citadel(), false);
        assert!(!resolved.is_dark);
        assert_no_fallback_colors(&resolved, true);
        assert_ne!(
            crate::ui::theme::alabaster::EDITOR_BG,
            crate::ui::theme::panels::editor_active_line_bg(&resolved)
        );
    }
}
