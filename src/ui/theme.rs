//! Shared theme-aware UI color palette, pill badges, and formatting helpers.
//!
//! Reused across `src/ui/panels/tabs/ai_chat/` and `src/ui/windows/tools.rs` so
//! dark/light contrast, badge geometry, and duration formatting stay consistent.

use crate::CCslipsApp;
use crate::config::parse_hex;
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
}

impl UiPalette {
    /// Builds a [`UiPalette`] from the app's active theme and dark/light mode setting.
    pub fn from_app(app: &CCslipsApp) -> Self {
        let term = &app.config.ui.active_theme().terminal;
        let (err, succ, info, warn) = (
            parse_hex(&term.error),
            parse_hex(&term.success),
            parse_hex(&term.info),
            parse_hex(&term.warning),
        );
        if app.config.ui.dark_mode {
            Self {
                body: egui::Color32::from_rgb(240, 243, 248),
                muted: egui::Color32::from_rgb(190, 198, 210),
                user_bubble_bg: egui::Color32::from_rgb(38, 56, 78),
                user_bubble_border: egui::Color32::from_rgb(72, 110, 152),
                assistant_bg: egui::Color32::from_rgb(34, 37, 43),
                assistant_border: egui::Color32::from_rgb(58, 63, 72),
                panel_bg: egui::Color32::from_rgb(30, 33, 39),
                subtle_bg: egui::Color32::from_rgb(25, 28, 33),
                err,
                succ,
                info,
                warn,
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
            }
        }
    }

    /// Derives a [`MarkdownStyle`] matching this palette at the requested font size.
    pub fn markdown_style(&self, font_size: f32) -> MarkdownStyle {
        MarkdownStyle {
            font_size,
            body: self.body,
            muted: self.muted,
            heading: self.info,
            accent: self.succ,
            code_fg: self.warn,
            code_bg: self.subtle_bg,
            block_bg: self.subtle_bg,
            border: self.assistant_border,
        }
    }
}

/// Renders a compact rounded pill badge with tinted fill and crisp label text.
pub fn pill_badge(ui: &mut egui::Ui, text: &str, fg: egui::Color32, mono: bool) -> egui::Response {
    let fill = egui::Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 36);
    let border = egui::Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 110);
    egui::Frame::none()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, border))
        .rounding(6.0)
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

/// Renders a rounded pill badge with an explanatory hover tooltip.
pub fn pill_badge_tip(
    ui: &mut egui::Ui,
    text: &str,
    fg: egui::Color32,
    mono: bool,
    tooltip: &str,
) {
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
