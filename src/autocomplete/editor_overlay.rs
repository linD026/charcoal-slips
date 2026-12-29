//! Non-interactive editor hover preview cards for symbol definitions (`\label`,
//! `\newcommand` -> `"N refs"` list) and references (`\ref`, `\cite`, `\macro`,
//! `\gls`, `\input` -> resolved source preview).

use crate::CCslipsApp;
use crate::autocomplete::latex_index::{RefLocation, SymbolKind, SymbolLocation};
use crate::config::parse_hex;
use crate::editor::VirtualEditorOutput;
use eframe::egui;
use std::path::Path;

/// Maximum number of reference snippets cloned into a definition hover card.
const MAX_HOVER_REFS_SHOWN: usize = 25;

/// Cached resolved payload for a hover card so stationary frames do zero index lookups.
#[derive(Clone, Debug)]
pub enum HoverCardBody {
    Definition {
        refs: Vec<RefLocation>,
        total_refs: usize,
    },
    References {
        entries: Vec<(String, Option<SymbolLocation>)>,
    },
}

/// Persistent hover-card state updated strictly from the hovered editor character.
#[derive(Clone, Debug)]
pub struct HoverCardState {
    pub owner_editor_id: Option<egui::Id>,
    pub kind: SymbolKind,
    pub is_definition: bool,
    pub keys: Vec<String>,
    pub body: HoverCardBody,
    pub anchor_pos: egui::Pos2,
    pub source_char_idx: Option<usize>,
    pub text_generation: u64,
}

impl CCslipsApp {
    /// Renders non-interactive hover preview cards for definitions (`N refs` usages)
    /// and references (`\ref`, `\cite`, `\macro`, `\gls`, `\input` -> source preview)
    /// for either Central (`None`) or a General Editor tab (`Some(tab_idx)`).
    pub fn render_editor_intelligence_overlays_on(
        &mut self,
        ui: &mut egui::Ui,
        output: &VirtualEditorOutput,
        editor_id: egui::Id,
        general_tab_idx: Option<usize>,
    ) {
        let owns_card = self
            .hover_card
            .as_ref()
            .is_some_and(|c| c.owner_editor_id == Some(editor_id));

        let Some(current_file) = self.file_for(general_tab_idx).map(Path::to_path_buf) else {
            if owns_card {
                self.hover_card = None;
            }
            return;
        };

        if self.active_menu.is_some() || output.changed {
            if owns_card {
                self.hover_card = None;
            }
            return;
        }
        if self.workspace_intel.just_hydrated && owns_card {
            self.hover_card = None;
        }

        let Some(text_gen) = self
            .editor_for(general_tab_idx)
            .map(|ed| ed.text_generation())
        else {
            return;
        };
        let pointer_pos = ui.input(|i| i.pointer.hover_pos());
        let mut next_card: Option<HoverCardState> = None;
        let mut changed_card = false;

        if output.response.hovered()
            && let Some(char_idx) = output.hovered_char_idx
            && let Some(pos) = pointer_pos
        {
            if let Some(prev) = &self.hover_card
                && prev.owner_editor_id == Some(editor_id)
                && prev.source_char_idx == Some(char_idx)
                && prev.text_generation == text_gen
                && self.workspace_intel.hydrated
            {
                next_card = Some(prev.clone());
            } else if let Some(target) =
                self.resolve_editor_target_at_char_on(general_tab_idx, char_idx, false)
            {
                let show_card = if target.is_definition {
                    matches!(target.kind, SymbolKind::Label | SymbolKind::Macro)
                } else {
                    true
                };
                if show_card {
                    if let Some(prev) = &self.hover_card
                        && prev.owner_editor_id == Some(editor_id)
                        && prev.text_generation == text_gen
                        && prev.kind == target.kind
                        && prev.is_definition == target.is_definition
                        && prev.keys == target.keys
                    {
                        let mut reused = prev.clone();
                        reused.source_char_idx = Some(char_idx);
                        next_card = Some(reused);
                    } else {
                        let body = if target.is_definition {
                            let key = target.keys.first().map(String::as_str).unwrap_or("");
                            let all_refs = self
                                .workspace_intel
                                .latex_index
                                .ref_locations(target.kind, key);
                            HoverCardBody::Definition {
                                refs: all_refs
                                    .iter()
                                    .take(MAX_HOVER_REFS_SHOWN)
                                    .cloned()
                                    .collect(),
                                total_refs: all_refs.len(),
                            }
                        } else {
                            let entries = target
                                .keys
                                .iter()
                                .map(|k| {
                                    let loc = self.resolve_definition(
                                        target.kind,
                                        k,
                                        Some(&current_file),
                                    );
                                    (k.clone(), loc)
                                })
                                .collect();
                            HoverCardBody::References { entries }
                        };
                        changed_card = true;
                        next_card = Some(HoverCardState {
                            owner_editor_id: Some(editor_id),
                            kind: target.kind,
                            is_definition: target.is_definition,
                            keys: target.keys,
                            body,
                            anchor_pos: pos + egui::vec2(0.0, 14.0),
                            source_char_idx: Some(char_idx),
                            text_generation: text_gen,
                        });
                    }
                }
            }
        }

        if next_card.is_some() {
            self.hover_card = next_card;
        } else if owns_card {
            self.hover_card = None;
            changed_card = true;
        }
        if changed_card {
            ui.ctx().request_repaint();
        }

        let Some(card) = self
            .hover_card
            .as_ref()
            .filter(|c| c.owner_editor_id == Some(editor_id))
            .cloned()
        else {
            return;
        };

        let working_dir = Path::new(&self.config.build.working_directory);
        let palette = crate::ui::theme::UiPalette::from_app(self);
        let theme = self.config.ui.active_theme();
        let bg_color = parse_hex(&theme.ui.popup_bg);
        let citadel = palette.citadel;
        let accent = if citadel.is_some_and(|c| !c.is_dark) {
            palette.info
        } else {
            egui::Color32::from_rgb(130, 185, 255)
        };

        egui::Area::new(egui::Id::new("latex_hover_card"))
            .fixed_pos(card.anchor_pos)
            .order(egui::Order::Tooltip)
            .interactable(false)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style())
                    .fill(bg_color)
                    .show(ui, |ui| {
                        let bg_slot = citadel
                            .as_ref()
                            .map(|_| ui.painter().add(egui::Shape::Noop));
                        ui.set_min_width(260.0);
                        ui.set_max_width(520.0);

                        if card.is_definition {
                            self.render_def_card_body(ui, &card, working_dir, accent);
                        } else {
                            self.render_ref_card_body(ui, &card, working_dir, accent);
                        }
                        if let (Some(c), Some(slot)) = (citadel.as_ref(), bg_slot) {
                            crate::ui::theme::popups::paint_popup_decor_slot(
                                ui.ctx(),
                                ui.painter(),
                                slot,
                                // `Area` leaves `ui.max_rect()` spanning to the screen edge; use
                                // `ui.min_rect()` so lines stay strictly inside the hover card box.
                                ui.min_rect(),
                                crate::ui::theme::DecorSlot::PopupDetail,
                                0.50,
                                c,
                            );
                        }
                    });
            });
    }

    fn render_def_card_body(
        &self,
        ui: &mut egui::Ui,
        card: &HoverCardState,
        working_dir: &Path,
        accent: egui::Color32,
    ) {
        let key = card.keys.first().map(String::as_str).unwrap_or("");
        let (refs, total_refs): (&[RefLocation], usize) = match &card.body {
            HoverCardBody::Definition { refs, total_refs } => (refs, *total_refs),
            HoverCardBody::References { .. } => (&[], 0),
        };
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
                    egui::RichText::new(format!("{} refs", total_refs)).strong(),
                );
            });
        });

        if total_refs == 0 {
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
                        for (idx, r) in refs.iter().enumerate() {
                            let rel = crate::fileops::workspace::relative_workspace_path(
                                working_dir,
                                &r.file,
                            );
                            ui.weak(format!("{}.", idx + 1));
                            ui.colored_label(
                                accent,
                                egui::RichText::new(format!("{}:{}", rel.display(), r.line))
                                    .monospace(),
                            );
                            ui.add(egui::Label::new(&r.snippet).wrap(true));
                            ui.end_row();
                        }
                    });
            });

        if total_refs > refs.len() {
            ui.add_space(4.0);
            ui.weak(format!("… and {} more", total_refs - refs.len()));
        }
    }

    fn render_ref_card_body(
        &self,
        ui: &mut egui::Ui,
        card: &HoverCardState,
        working_dir: &Path,
        accent: egui::Color32,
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

        let entries: &[(String, Option<SymbolLocation>)] = match &card.body {
            HoverCardBody::References { entries } => entries,
            HoverCardBody::Definition { .. } => &[],
        };

        if entries.len() <= 1 {
            let loc = entries.first().and_then(|(_, loc)| loc.as_ref());
            self.render_single_ref_entry(ui, loc, working_dir, accent);
        } else {
            for (idx, (key, loc)) in entries.iter().enumerate() {
                if idx > 0 {
                    ui.separator();
                }
                ui.label(egui::RichText::new(key).monospace().strong());
                self.render_single_ref_entry(ui, loc.as_ref(), working_dir, accent);
            }
        }
    }

    fn render_single_ref_entry(
        &self,
        ui: &mut egui::Ui,
        loc: Option<&SymbolLocation>,
        working_dir: &Path,
        accent: egui::Color32,
    ) {
        if let Some(loc) = loc {
            if !loc.preview.is_empty() {
                ui.add(egui::Label::new(&loc.preview).wrap(true));
                ui.add_space(4.0);
            }
            let rel = loc.file.strip_prefix(working_dir).unwrap_or(&loc.file);
            ui.colored_label(
                accent,
                egui::RichText::new(format!("{}:{}", rel.display(), loc.line)).monospace(),
            );
        } else if !self.workspace_intel.hydrated {
            ui.weak("Indexing workspace…");
        } else {
            ui.weak("Source definition not found in workspace.");
        }
    }

    /// Resolves a symbol target at `char_idx` from the live line, falling back to a 5-line
    /// window when a multi-key command (`\cite{A,\n B}`) spans multiple lines.
    pub(crate) fn resolve_editor_target_at_char(
        &self,
        char_idx: usize,
        inclusive_end: bool,
    ) -> Option<crate::autocomplete::latex_index::HoverTarget> {
        self.resolve_editor_target_at_char_on(None, char_idx, inclusive_end)
    }

    pub(crate) fn resolve_editor_target_at_char_on(
        &self,
        general_tab_idx: Option<usize>,
        char_idx: usize,
        inclusive_end: bool,
    ) -> Option<crate::autocomplete::latex_index::HoverTarget> {
        let editor = self.editor_for(general_tab_idx)?;
        let line_idx = editor.char_to_line(char_idx);
        let col = char_idx.saturating_sub(editor.line_to_char(line_idx));
        let line_text = editor.line_str_trimmed(line_idx);
        if let Some(hit) =
            self.workspace_intel
                .latex_index
                .target_at_line_col(&line_text, col, inclusive_end)
        {
            return Some(hit);
        }

        // Multi-line fallback: join up to 5 lines around `line_idx` into a single slice.
        let win_start = line_idx.saturating_sub(2);
        let win_end = (line_idx + 2).min(editor.line_count().saturating_sub(1));
        if win_start == win_end {
            return None;
        }
        let start_char = editor.line_to_char(win_start);
        let end_char = editor.line_to_char(win_end) + editor.line_len_chars_trimmed(win_end);
        let window_text = editor.slice_chars_string(start_char, end_char);
        // Blank `% ...` comments per line with spaces so character indices (`flat_col`) stay aligned.
        let mut flat_line = String::with_capacity(window_text.len());
        for (idx, line) in window_text.split('\n').enumerate() {
            if idx > 0 {
                flat_line.push(' ');
            }
            let line_no_cr = line.strip_suffix('\r').unwrap_or(line);
            let code = crate::utils::strip_tex_comment(line_no_cr);
            flat_line.push_str(code);
            let masked_chars = line_no_cr[code.len()..].chars().count();
            for _ in 0..masked_chars {
                flat_line.push(' ');
            }
            if line.len() != line_no_cr.len() {
                flat_line.push(' ');
            }
        }
        let flat_col = char_idx.saturating_sub(start_char);
        self.workspace_intel
            .latex_index
            .target_at_line_col(&flat_line, flat_col, inclusive_end)
    }
}
