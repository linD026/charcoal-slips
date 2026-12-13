//! Interactive editor hover preview cards for both symbol definitions (`\label`,
//! `\newcommand` -> clickable `"N refs"` list) and references (`\ref`, `\cite`, `\macro`,
//! `\gls`, `\input` -> clickable source target).
//!
//! Uses a hover-bridged `egui::Area` so the user can move the pointer from the hovered
//! token into the popup card and click any destination to jump.

use crate::CCslipsApp;
use crate::autocomplete::latex_index::{SymbolKind, SymbolLocation};
use crate::config::parse_hex;
use crate::editor::VirtualEditorOutput;
use eframe::egui;
use std::path::Path;

/// Persistent interactive hover-card state bridging pointer movement into the popup area.
#[derive(Clone, Debug)]
pub struct HoverCardState {
    pub kind: SymbolKind,
    pub is_definition: bool,
    pub keys: Vec<String>,
    pub anchor_pos: egui::Pos2,
    pub card_rect: Option<egui::Rect>,
}

impl CCslipsApp {
    /// Renders interactive hover preview cards for definitions (`N refs` -> clickable usages)
    /// and references (`\ref`, `\cite`, `\macro`, `\gls`, `\input` -> clickable source).
    pub fn render_editor_intelligence_overlays(
        &mut self,
        ui: &mut egui::Ui,
        output: &VirtualEditorOutput,
    ) {
        let Some(current_file) = self.current_file.clone() else {
            self.hover_card = None;
            return;
        };

        if self.active_menu.is_some() || output.changed {
            self.hover_card = None;
            return;
        }

        let pointer_pos = ui.input(|i| i.pointer.hover_pos());

        // Keep existing card alive while the pointer is inside the card (plus bridge gap).
        let in_card = pointer_pos.is_some_and(|pos| {
            self.hover_card
                .as_ref()
                .and_then(|c| c.card_rect)
                .is_some_and(|r| r.expand(14.0).contains(pos))
        });

        if !in_card {
            let mut next_card: Option<HoverCardState> = None;
            if output.response.hovered()
                && let Some(char_idx) = output.hovered_char_idx
                && let Some(pos) = pointer_pos
            {
                let line_idx = self.editor.char_to_line(char_idx);
                let col = char_idx.saturating_sub(self.editor.line_to_char(line_idx));
                let line_text = self.editor.line_str_trimmed(line_idx);
                if let Some(target) = self
                    .workspace_intel
                    .latex_index
                    .hover_target_at_line_col(&line_text, col)
                {
                    let show_card = if target.is_definition {
                        matches!(target.kind, SymbolKind::Label | SymbolKind::Macro)
                    } else {
                        true
                    };
                    if show_card {
                        let keep_anchor = self.hover_card.as_ref().and_then(|prev| {
                            (prev.kind == target.kind
                                && prev.is_definition == target.is_definition
                                && prev.keys == target.keys)
                                .then_some(prev.anchor_pos)
                        });
                        next_card = Some(HoverCardState {
                            kind: target.kind,
                            is_definition: target.is_definition,
                            keys: target.keys,
                            anchor_pos: keep_anchor.unwrap_or_else(|| pos + egui::vec2(0.0, 6.0)),
                            card_rect: None,
                        });
                    }
                }
            }
            self.hover_card = next_card;
        }

        let Some(card) = self.hover_card.clone() else {
            return;
        };

        let mut jump_target: Option<SymbolLocation> = None;
        let working_dir = Path::new(&self.config.build.working_directory);
        let bg_color = parse_hex(&self.config.ui.active_theme().ui.popup_bg);
        let accent = egui::Color32::from_rgb(130, 185, 255);

        let area_resp = egui::Area::new(egui::Id::new("latex_hover_card"))
            .fixed_pos(card.anchor_pos)
            .order(egui::Order::Tooltip)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style())
                    .fill(bg_color)
                    .show(ui, |ui| {
                        ui.set_min_width(260.0);
                        ui.set_max_width(520.0);

                        if card.is_definition {
                            self.render_def_card_body(
                                ui,
                                &card,
                                working_dir,
                                accent,
                                &mut jump_target,
                            );
                        } else {
                            self.render_ref_card_body(
                                ui,
                                &card,
                                &current_file,
                                working_dir,
                                accent,
                                &mut jump_target,
                            );
                        }
                    });
            });

        if let Some(active) = &mut self.hover_card {
            active.card_rect = Some(area_resp.response.rect);
        }

        if let Some(loc) = jump_target {
            self.hover_card = None;
            self.jump_to_symbol_location(&loc, ui.ctx());
        }
    }

    fn render_def_card_body(
        &self,
        ui: &mut egui::Ui,
        card: &HoverCardState,
        working_dir: &Path,
        accent: egui::Color32,
        jump_target: &mut Option<SymbolLocation>,
    ) {
        let key = card.keys.first().map(String::as_str).unwrap_or("");
        let refs = self
            .workspace_intel
            .latex_index
            .ref_locations(card.kind, key);
        let symbol_header = match card.kind {
            SymbolKind::Label => format!("\\label{{{}}}", key),
            SymbolKind::Macro => format!("\\{}", key),
            _ => key.to_string(),
        };

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&symbol_header).monospace().strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.colored_label(
                    accent,
                    egui::RichText::new(format!("{} refs", refs.len())).strong(),
                );
            });
        });

        if refs.is_empty() {
            ui.separator();
            ui.weak("No references in workspace.");
            return;
        }

        ui.separator();
        egui::ScrollArea::vertical()
            .id_source("def_hover_refs_scroll")
            .max_height(260.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Grid::new("def_hover_refs_grid")
                    .num_columns(3)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        for (idx, r) in refs.iter().take(25).enumerate() {
                            let rel = r.file.strip_prefix(working_dir).unwrap_or(&r.file);
                            ui.weak(format!("{}.", idx + 1));
                            let link = ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(format!(
                                            "{}:{}",
                                            rel.display(),
                                            r.line
                                        ))
                                        .color(accent)
                                        .monospace(),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if link.clicked() {
                                *jump_target = Some(SymbolLocation {
                                    file: r.file.clone(),
                                    line: r.line,
                                    char_start: r.char_start,
                                    preview: r.snippet.clone(),
                                });
                            }
                            ui.add(egui::Label::new(&r.snippet).wrap(true));
                            ui.end_row();
                        }
                    });
            });

        if refs.len() > 25 {
            ui.add_space(4.0);
            ui.weak(format!("… and {} more", refs.len() - 25));
        }
    }

    fn render_ref_card_body(
        &self,
        ui: &mut egui::Ui,
        card: &HoverCardState,
        current_file: &Path,
        working_dir: &Path,
        accent: egui::Color32,
        jump_target: &mut Option<SymbolLocation>,
    ) {
        let joined = card.keys.join(", ");
        let (kind_badge, header) = match card.kind {
            SymbolKind::Label => ("Label", format!("\\ref{{{}}}", joined)),
            SymbolKind::Citation => ("Bib", format!("\\cite{{{}}}", joined)),
            SymbolKind::Macro => ("Macro", format!("\\{}", joined)),
            SymbolKind::Acronym => ("Acronym", joined),
            SymbolKind::InputFile => ("File", joined),
            SymbolKind::Image => ("Image", joined),
        };

        ui.horizontal(|ui| {
            ui.add(egui::Label::new(egui::RichText::new(&header).monospace().strong()).wrap(true));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if card.keys.len() > 1 {
                    ui.colored_label(
                        accent,
                        egui::RichText::new(format!("{} items", card.keys.len())).strong(),
                    );
                } else {
                    ui.weak(kind_badge);
                }
            });
        });
        ui.separator();

        if card.keys.len() <= 1 {
            let key = card.keys.first().map(String::as_str).unwrap_or("");
            self.render_single_ref_entry(ui, card.kind, key, current_file, working_dir, accent, jump_target);
        } else {
            egui::ScrollArea::vertical()
                .id_source("ref_hover_multi_scroll")
                .max_height(280.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (idx, key) in card.keys.iter().enumerate() {
                        if idx > 0 {
                            ui.separator();
                        }
                        ui.label(egui::RichText::new(key).monospace().strong());
                        self.render_single_ref_entry(
                            ui,
                            card.kind,
                            key,
                            current_file,
                            working_dir,
                            accent,
                            jump_target,
                        );
                    }
                });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_single_ref_entry(
        &self,
        ui: &mut egui::Ui,
        kind: SymbolKind,
        key: &str,
        current_file: &Path,
        working_dir: &Path,
        accent: egui::Color32,
        jump_target: &mut Option<SymbolLocation>,
    ) {
        if let Some(loc) = self.resolve_definition(kind, key, Some(current_file)) {
            if !loc.preview.is_empty() {
                ui.add(egui::Label::new(&loc.preview).wrap(true));
                ui.add_space(4.0);
            }
            let rel = loc.file.strip_prefix(working_dir).unwrap_or(&loc.file);
            let link = ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(format!("↗ {}:{}", rel.display(), loc.line))
                            .color(accent)
                            .monospace(),
                    )
                    .frame(false),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Jump to source definition");
            if link.clicked() {
                *jump_target = Some(loc);
            }
        } else {
            ui.weak("Source definition not found in workspace.");
        }
    }
}
