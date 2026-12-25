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
}
