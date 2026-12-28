//! Shared UI widgets and chrome helpers reused across `src/ui/panels/` and `src/ui/windows/`.

use crate::ui::theme::UiPalette;
use eframe::egui;

/// Advances or rewinds a match index with wrap-around across `total` matches.
pub fn cycle_match_index(current: usize, total: usize, forward: bool) -> usize {
    if total == 0 {
        return 0;
    }
    let idx = current.min(total - 1);
    if forward {
        (idx + 1) % total
    } else if idx == 0 {
        total - 1
    } else {
        idx - 1
    }
}

/// Renders a shared `[<]  current / total  [>]` search-match navigator.
/// Returns `Some(new_index)` when the user clicks Previous or Next.
pub fn render_match_navigator(
    ui: &mut egui::Ui,
    current: usize,
    total: usize,
    enabled: bool,
    reached_end: bool,
) -> Option<usize> {
    let label = if total == 0 {
        "0 / 0".to_string()
    } else if reached_end {
        format!("End ({} left)", total)
    } else {
        format!("{} / {}", current.min(total - 1) + 1, total)
    };

    let nav_enabled = enabled && total > 0;
    let mut next_target = None;

    if ui
        .add_enabled(nav_enabled, egui::Button::new("<"))
        .on_hover_text("Previous Match")
        .clicked()
    {
        next_target = Some(cycle_match_index(current, total, false));
    }

    ui.label(label);

    if ui
        .add_enabled(nav_enabled, egui::Button::new(">"))
        .on_hover_text("Next Match")
        .clicked()
    {
        next_target = Some(cycle_match_index(current, total, true));
    }

    next_target
}

/// Shared rounded frame wrapper for tab chips (PDF, Markdown, Editor, and Settings tabs).
/// Passes the foreground color matching the chip's active/inactive state into `add_contents`.
pub fn render_tab_chip_frame(
    ui: &mut egui::Ui,
    palette: &UiPalette,
    is_active: bool,
    stroke_override: Option<egui::Color32>,
    fg_override: Option<egui::Color32>,
    add_contents: impl FnOnce(&mut egui::Ui, egui::Color32),
) {
    let fg = fg_override.unwrap_or(if is_active {
        palette.body
    } else {
        palette.muted
    });

    if let Some(c) = palette.citadel {
        let bg_idx = ui.painter().add(egui::Shape::Noop);
        let resp = egui::Frame::none()
            .inner_margin(egui::Margin::symmetric(8.0, 3.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    add_contents(ui, fg);
                });
            })
            .response;
        crate::ui::theme::panels::paint_interlocking_tab(
            ui.painter(),
            bg_idx,
            resp.rect,
            is_active,
            stroke_override,
            &c,
        );
        return;
    }

    let fill = if is_active {
        palette.assistant_bg
    } else {
        palette.panel_bg
    };
    let stroke = stroke_override.unwrap_or(if is_active {
        palette.info
    } else {
        palette.assistant_border
    });

    egui::Frame::none()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, stroke))
        .rounding(4.0)
        .inner_margin(egui::Margin::symmetric(8.0, 2.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                add_contents(ui, fg);
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_match_index_wraps_both_directions() {
        assert_eq!(cycle_match_index(0, 0, true), 0);
        assert_eq!(cycle_match_index(0, 4, false), 3);
        assert_eq!(cycle_match_index(3, 4, true), 0);
        assert_eq!(cycle_match_index(2, 4, true), 3);
        assert_eq!(cycle_match_index(2, 4, false), 1);
    }
}
