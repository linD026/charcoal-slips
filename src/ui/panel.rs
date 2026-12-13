//! Shared collapsible side-panel abstraction and workspace path helpers.
//!
//! Unifies expand/fold header chrome, slim icon-strip rendering when collapsed,
//! width persistence, and target-directory resolution across `left_panel`,
//! `right_panel`, and `pdf_panel`.

use eframe::egui;
use std::path::PathBuf;

/// Fixed width (in logical pixels) of a folded side-panel icon strip.
const FOLDED_STRIP_WIDTH: f32 = 34.0;

/// Side of the main window where a collapsible panel is anchored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSide {
    Left,
    Right,
}

/// Quick-action icon button rendered on a folded side-panel strip.
pub struct FoldStripButton<'a> {
    pub icon: &'a str,
    pub tooltip: &'a str,
    pub active: bool,
}

/// Result returned by [`render_collapsible_side_panel`].
pub struct CollapsiblePanelResult {
    /// Outer `egui::Response` of the `SidePanel` container.
    pub response: egui::Response,
    /// `true` when the user toggled `is_open` via the fold/expand or strip buttons.
    pub toggled: bool,
    /// Index of the folded strip button clicked, if any (also sets `is_open = true`).
    pub strip_clicked: Option<usize>,
}

/// Renders a side panel that switches between a full resizable panel and a slim icon strip.
#[allow(clippy::too_many_arguments)]
pub fn render_collapsible_side_panel(
    ctx: &egui::Context,
    id: &'static str,
    side: PanelSide,
    title: &str,
    is_open: &mut bool,
    width: &mut f32,
    min_width: f32,
    strip_buttons: &[FoldStripButton<'_>],
    add_header_extra: impl FnOnce(&mut egui::Ui),
    add_body: impl FnOnce(&mut egui::Ui),
) -> CollapsiblePanelResult {
    let mut toggled = false;
    let mut strip_clicked = None;

    let inner = if *is_open {
        let panel = match side {
            PanelSide::Left => egui::SidePanel::left(id),
            PanelSide::Right => egui::SidePanel::right(id),
        }
        .resizable(true)
        .default_width(*width)
        .min_width(min_width);

        panel.show(ctx, |ui| {
            *width = ui.available_width();
            ui.horizontal(|ui| {
                match side {
                    PanelSide::Left => {
                        if !title.is_empty() {
                            ui.label(egui::RichText::new(title).strong());
                        }
                        add_header_extra(ui);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("◀").on_hover_text("Collapse panel").clicked() {
                                *is_open = false;
                                toggled = true;
                            }
                        });
                    }
                    PanelSide::Right => {
                        if ui.small_button("▶").on_hover_text("Collapse panel").clicked() {
                            *is_open = false;
                            toggled = true;
                        }
                        if !title.is_empty() {
                            ui.label(egui::RichText::new(title).strong());
                        }
                        add_header_extra(ui);
                    }
                }
            });
            ui.separator();
            add_body(ui);
        })
    } else {
        let panel = match side {
            PanelSide::Left => egui::SidePanel::left(id),
            PanelSide::Right => egui::SidePanel::right(id),
        }
        .resizable(false)
        .exact_width(FOLDED_STRIP_WIDTH);

        let expand_glyph = match side {
            PanelSide::Left => "▶",
            PanelSide::Right => "◀",
        };

        panel.show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(4.0);
                if ui
                    .small_button(expand_glyph)
                    .on_hover_text(format!("Expand {}", title))
                    .clicked()
                {
                    *is_open = true;
                    toggled = true;
                }
                if !strip_buttons.is_empty() {
                    ui.separator();
                    for (idx, btn) in strip_buttons.iter().enumerate() {
                        if ui
                            .selectable_label(btn.active, btn.icon)
                            .on_hover_text(btn.tooltip)
                            .clicked()
                        {
                            *is_open = true;
                            toggled = true;
                            strip_clicked = Some(idx);
                        }
                    }
                }
            });
        })
    };

    CollapsiblePanelResult {
        response: inner.response,
        toggled,
        strip_clicked,
    }
}

/// Resolves the directory used by global file/folder creation actions:
/// the parent of `current_file` when a file is open, otherwise `working_directory`.
pub fn active_target_dir(current_file: Option<&PathBuf>, working_dir: &str) -> PathBuf {
    if let Some(current) = current_file {
        if current.is_dir() {
            return current.clone();
        }
        if let Some(parent) = current.parent() {
            return parent.to_path_buf();
        }
    }
    PathBuf::from(working_dir)
}
