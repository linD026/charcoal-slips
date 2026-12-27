//! Reusable document pane state and shared editor UI chrome.
//!
//! Used by both the Central LaTeX panel and every Editor tab inside the
//! General Panel so tab chips, dirty indicators, external conflict diff boxes,
//! vertical-edit cursors, bracket matching, and `\begin`/`\end` sync stay
//! implemented in one place.

use crate::VerticalCursor;
use crate::config::{SyntaxTheme, parse_hex};
use crate::editor::{VirtualCodeEditor, VirtualEditorOutput};
use crate::fileops::{ExternalFileState, OpenFileSyncState};
use crate::search::SearchState;
use crate::ui::panels::cycle_match_index;
use crate::ui::theme::UiPalette;
use eframe::egui;
use std::path::{Path, PathBuf};

/// One independent editor document inside a General Panel `Editor` tab.
pub struct DocumentPane {
    pub id: u64,
    pub file: Option<PathBuf>,
    pub editor: VirtualCodeEditor,
    pub file_sync: OpenFileSyncState,
    pub vertical_cursor: Option<VerticalCursor>,
    pub scroll_to_vc: bool,
    pub last_vc_action_time: f64,
    pub pending_jump: Option<(usize, usize)>,
}

impl DocumentPane {
    /// Creates a new editor pane with unique `id`.
    pub fn new(id: u64) -> Self {
        Self {
            id,
            file: None,
            editor: VirtualCodeEditor::new(),
            file_sync: OpenFileSyncState::new(),
            vertical_cursor: None,
            scroll_to_vc: false,
            last_vc_action_time: 0.0,
            pending_jump: None,
        }
    }

    /// Stable `egui::Id` for this pane's `VirtualCodeEditor` widget.
    pub fn editor_id(&self) -> egui::Id {
        egui::Id::new(("general_editor", self.id))
    }

    /// Returns `true` when this pane has unsaved edits relative to its recorded snapshot.
    pub fn is_dirty(&self) -> bool {
        self.file.is_some()
            && self
                .file_sync
                .is_buffer_dirty(self.editor.text_generation())
    }

    /// Applies any queued jump request inside this pane.
    pub fn apply_pending_jump(&mut self, ctx: &egui::Context) -> bool {
        if let Some((start, end)) = self.pending_jump.take() {
            self.editor.set_cursor(start, end, false);
            self.editor.pending_scroll_char = Some((start, Some(egui::Align::Center)));
            ctx.memory_mut(|m| m.request_focus(self.editor_id()));
            true
        } else {
            false
        }
    }
}

/// Result of clicking a file tab chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabChipAction {
    None,
    Select,
    Close,
}

/// Result of clicking an action button in the deleted-file notice banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeletedNoticeAction {
    None,
    Recreate,
    Dismiss,
}

/// Result of rendering the shared editor widget with inline conflict boxes.
pub struct EditorWithConflictsResult {
    pub output: VirtualEditorOutput,
    pub apply_conflict_id: Option<usize>,
    pub discard_conflict_id: Option<usize>,
    pub height_changed: bool,
}

/// Formats `path` relative to `working_dir`, falling back to its filename when outside.
pub fn format_workspace_rel_label(working_dir: &Path, path: &Path) -> String {
    let rel = crate::fileops::workspace::relative_workspace_path(working_dir, path);
    if rel.is_absolute() {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    } else {
        rel.display().to_string()
    }
}

/// Shared rounded frame wrapper for tab chips (PDF, Markdown, and Editor tabs).
/// Returns the foreground color matching the chip's active/inactive state.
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
        // Match the editor pane surface so the open-bottom active tab flows seamlessly downward,
        // framed in the same muted antique gold as the recessed square bastion wall (`expect.png`).
        let fill = if is_active {
            c.citadel_grad[0]
        } else {
            c.sidebar_grad[1]
        };
        let inner_gold = crate::ui::theme::bastion_inner_gold(&c);
        let tab_top_edge = crate::ui::theme::lerp_color(inner_gold, c.line_gold_primary, 0.45);
        let stroke_col = stroke_override.unwrap_or(if is_active {
            inner_gold
        } else {
            c.line_control
        });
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
        let rect = resp.rect;
        // Give the active tab a deeper 45° top-left chamfer so it echoes the outer pane corner
        // cleanly without crowding the top-left junction.
        let left_cut = if is_active {
            (c.chamfer_tab_active_px + 3.0).min(rect.height() * 0.55)
        } else {
            c.chamfer_tab_active_px
        };
        let right_cut = c.chamfer_tab_active_px;
        let pts = crate::ui::theme::top_chamfered_points_asym(rect, left_cut, right_cut);
        let open_bottom = vec![pts[4], pts[5], pts[0], pts[1], pts[2], pts[3]];
        if is_active {
            // Interlocking bastion tab contour: 45° flare shoulders step up out of the baseline
            // on the left, wrap across the top chamfers, and step down at 45° on the right.
            let y_base = rect.bottom() - 0.5;
            let flare = 3.0_f32.min((pts[4].y - pts[5].y - 1.0).max(0.0));
            let fill_rect =
                egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, y_base + 1.0));
            let fill_pts =
                crate::ui::theme::top_chamfered_points_asym(fill_rect, left_cut, right_cut);
            let mut shapes = vec![egui::Shape::convex_polygon(
                fill_pts.to_vec(),
                fill,
                egui::Stroke::NONE,
            )];
            // Split flare skirts into separate convex quads so `egui` never triangulates a concave outline.
            if flare > 0.0 {
                shapes.push(egui::Shape::convex_polygon(
                    vec![
                        egui::pos2(pts[4].x - flare, y_base),
                        egui::pos2(pts[4].x, y_base - flare),
                        egui::pos2(pts[4].x, y_base + 1.0),
                        egui::pos2(pts[4].x - flare, y_base + 1.0),
                    ],
                    fill,
                    egui::Stroke::NONE,
                ));
                shapes.push(egui::Shape::convex_polygon(
                    vec![
                        egui::pos2(pts[3].x, y_base - flare),
                        egui::pos2(pts[3].x + flare, y_base),
                        egui::pos2(pts[3].x + flare, y_base + 1.0),
                        egui::pos2(pts[3].x, y_base + 1.0),
                    ],
                    fill,
                    egui::Stroke::NONE,
                ));
            }
            let step_contour = vec![
                egui::pos2(pts[4].x - flare, y_base),
                egui::pos2(pts[4].x, y_base - flare),
                pts[5],
                pts[0],
                pts[1],
                pts[2],
                egui::pos2(pts[3].x, y_base - flare),
                egui::pos2(pts[3].x + flare, y_base),
            ];
            shapes.push(egui::Shape::line(
                step_contour,
                egui::Stroke::new(1.0, stroke_col),
            ));
            shapes.push(egui::Shape::line_segment(
                [pts[0], pts[1]],
                egui::Stroke::new(1.5, stroke_override.unwrap_or(tab_top_edge)),
            ));
            ui.painter().set(bg_idx, egui::Shape::Vec(shapes));
        } else {
            ui.painter().set(
                bg_idx,
                egui::Shape::Vec(vec![
                    egui::Shape::convex_polygon(pts.to_vec(), fill, egui::Stroke::NONE),
                    egui::Shape::line(open_bottom, egui::Stroke::new(1.0, c.line_control)),
                ]),
            );
        }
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

/// Renders one VS Code-style file tab chip with icon, relative label, vector dirty dot,
/// optional active highlight, and `×` close button.
#[allow(clippy::too_many_arguments)]
pub fn render_file_tab_chip(
    ui: &mut egui::Ui,
    palette: &UiPalette,
    working_dir: &Path,
    path: &Path,
    is_dirty: bool,
    ext_state: ExternalFileState,
    is_active: bool,
    close_tooltip: &str,
) -> TabChipAction {
    let label = format_workspace_rel_label(working_dir, path);
    let (fg_override, stroke_override, tip_extra) = match ext_state {
        ExternalFileState::Clean => (None, None, None),
        ExternalFileState::Conflict => (
            Some(palette.warn),
            Some(palette.warn),
            Some("External conflict — resolve inline conflict boxes before saving."),
        ),
        ExternalFileState::Deleted => (
            Some(palette.err),
            Some(palette.err),
            Some("File was deleted on disk."),
        ),
    };
    let icon = match ext_state {
        ExternalFileState::Clean => "📄",
        ExternalFileState::Conflict => "⚠",
        ExternalFileState::Deleted => "🗑",
    };
    let tooltip = match tip_extra {
        Some(extra) => format!("{}\n{}", path.display(), extra),
        None => path.display().to_string(),
    };

    let mut action = TabChipAction::None;
    render_tab_chip_frame(
        ui,
        palette,
        is_active,
        stroke_override,
        fg_override,
        |ui, fg| {
            let text = egui::RichText::new(format!("{} {}", icon, label)).color(fg);
            let label_resp = ui
                .add(egui::Button::new(text).frame(false))
                .on_hover_text(tooltip);
            if label_resp.clicked() {
                action = TabChipAction::Select;
            }

            if is_dirty {
                // Paint a crisp vector dot instead of `●` (missing in egui default fonts).
                let (dot_rect, dot_resp) =
                    ui.allocate_exact_size(egui::vec2(10.0, 12.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 3.5, palette.info);
                dot_resp.on_hover_text("Unsaved changes");
            }

            // Frameless close glyph (`expect.png`) so global dark-gold button borders stay off tabs.
            if ui
                .add(egui::Button::new(egui::RichText::new("×").color(fg)).frame(false))
                .on_hover_text(close_tooltip)
                .clicked()
            {
                action = TabChipAction::Close;
            }
        },
    );
    action
}

/// Renders the deleted-file warning banner when `file_sync.external_state == Deleted`.
pub fn render_deleted_file_notice_bar(
    ui: &mut egui::Ui,
    file_sync: &OpenFileSyncState,
    c_err: egui::Color32,
) -> DeletedNoticeAction {
    if file_sync.external_state != ExternalFileState::Deleted {
        return DeletedNoticeAction::None;
    }
    let mut action = DeletedNoticeAction::None;
    egui::Frame::none()
        .fill(egui::Color32::from_rgba_unmultiplied(
            c_err.r(),
            c_err.g(),
            c_err.b(),
            28,
        ))
        .stroke(egui::Stroke::new(1.0, c_err))
        .rounding(4.0)
        .inner_margin(egui::Margin::symmetric(8.0, 5.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("⚠ Active file was deleted externally (auto-save paused).")
                        .strong()
                        .color(c_err),
                );
                if ui.button("Save to Recreate").clicked() {
                    action = DeletedNoticeAction::Recreate;
                }
                if ui.button("Dismiss").clicked() {
                    action = DeletedNoticeAction::Dismiss;
                }
            });
        });
    ui.add_space(4.0);
    action
}

/// Renders the bottom external-conflict navigation bar. Returns the block index to jump to.
pub fn render_conflict_bottom_bar(
    ui: &mut egui::Ui,
    bar_id: impl Into<egui::Id>,
    file_sync: &OpenFileSyncState,
    c_info: egui::Color32,
) -> Option<usize> {
    if file_sync.external_state != ExternalFileState::Conflict
        || file_sync.conflict_blocks.is_empty()
    {
        return None;
    }
    let total = file_sync.conflict_blocks.len();
    let cur = file_sync.active_conflict_idx.min(total - 1);
    let mut step_forward: Option<bool> = None;

    egui::TopBottomPanel::bottom(bar_id)
        .resizable(false)
        .show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "External conflict: {} block(s) remaining — auto-save paused",
                        total
                    ))
                    .strong()
                    .color(c_info),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(">")
                        .on_hover_text("Next conflict block")
                        .clicked()
                    {
                        step_forward = Some(true);
                    }
                    ui.label(egui::RichText::new(format!("{} / {}", cur + 1, total)).monospace());
                    if ui
                        .button("<")
                        .on_hover_text("Previous conflict block")
                        .clicked()
                    {
                        step_forward = Some(false);
                    }
                });
            });
        });

    step_forward.map(|forward| cycle_match_index(cur, total, forward))
}

/// Renders `editor` with inline conflict diff boxes directly below conflicted line ranges.
#[allow(clippy::too_many_arguments)]
pub fn render_editor_with_conflicts(
    ui: &mut egui::Ui,
    editor_id: egui::Id,
    editor: &mut VirtualCodeEditor,
    file_sync: &mut OpenFileSyncState,
    font_size: f32,
    dark_mode: bool,
    syntax_theme: &SyntaxTheme,
    label_cmds: &[String],
    gutter_color: egui::Color32,
    editor_selection_bg: egui::Color32,
    cursor_color: egui::Color32,
    c_err: egui::Color32,
    c_succ: egui::Color32,
    c_info: egui::Color32,
    hide_caret: bool,
) -> EditorWithConflictsResult {
    // Reserve inline spacer height directly below each conflicted block.
    let total_lines = editor.line_count();
    let is_conflict = file_sync.external_state == ExternalFileState::Conflict;
    let spacers: Vec<(usize, f32)> = if is_conflict {
        file_sync
            .conflict_blocks
            .iter()
            .map(|b| (b.anchor_line(total_lines), b.cached_box_height))
            .collect()
    } else {
        Vec::new()
    };
    editor.set_inline_spacers(spacers);

    let mut apply_conflict_id: Option<usize> = None;
    let mut discard_conflict_id: Option<usize> = None;
    let mut height_changed = false;
    let conflict_blocks = &mut file_sync.conflict_blocks;

    let output = editor.show_with_inline_widgets(
        ui,
        editor_id,
        font_size,
        dark_mode,
        syntax_theme,
        label_cmds,
        gutter_color,
        editor_selection_bg,
        cursor_color,
        hide_caret,
        |ui, text_origin, wrap_width, visible_lines, line_metrics| {
            if !is_conflict {
                return;
            }
            let vis_start = *visible_lines.start();
            let vis_end = *visible_lines.end();
            let box_w = wrap_width.max(220.0);
            let default_color = ui.visuals().text_color();

            for block in conflict_blocks.iter_mut() {
                let anchor = block.anchor_line(total_lines);
                let span_start = block.start_line.min(total_lines.saturating_sub(1));
                if anchor < vis_start.saturating_sub(1) && block.end_line < vis_start
                    || span_start > vis_end.saturating_add(1)
                {
                    continue;
                }

                // Highlight/wrap the affected local lines directly inside the editor.
                if block.end_line > block.start_line {
                    let (top_y, _) = line_metrics(span_start);
                    let (last_y, last_h) = line_metrics(anchor);
                    let wrap_rect = egui::Rect::from_min_max(
                        egui::pos2(text_origin.x - 4.0, text_origin.y + top_y),
                        egui::pos2(text_origin.x + box_w, text_origin.y + last_y + last_h),
                    );
                    let tint = egui::Color32::from_rgba_unmultiplied(
                        c_info.r(),
                        c_info.g(),
                        c_info.b(),
                        18,
                    );
                    ui.painter().rect(
                        wrap_rect,
                        2.0,
                        tint,
                        egui::Stroke::new(1.0, c_info.gamma_multiply(0.55)),
                    );
                }

                let (anchor_y, anchor_h) = line_metrics(anchor);
                let box_pos = egui::pos2(text_origin.x, text_origin.y + anchor_y + anchor_h + 3.0);
                let box_id = egui::Id::new((editor_id, "inline_conflict_box", block.id));
                let box_rect = egui::Rect::from_min_size(box_pos, egui::vec2(box_w, 400.0));

                ui.allocate_ui_at_rect(box_rect, |ui| {
                    ui.push_id(box_id, |ui| {
                        let frame_resp = egui::Frame::none()
                            .fill(ui.visuals().extreme_bg_color)
                            .stroke(egui::Stroke::new(1.2, c_info))
                            .rounding(4.0)
                            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                            .show(ui, |ui| {
                                ui.set_width((box_w - 14.0).max(160.0));

                                let header_label = if block.local_text.is_empty() {
                                    format!("External insertion (line {})", block.start_line + 1)
                                } else {
                                    format!(
                                        "External modification (lines {}-{})",
                                        block.start_line + 1,
                                        block.end_line.max(block.start_line + 1)
                                    )
                                };
                                ui.label(egui::RichText::new(header_label).strong().color(c_info));
                                ui.add_space(3.0);

                                let bar_rect = ui.available_rect_before_wrap();
                                let quote_resp = egui::Frame::none()
                                    .inner_margin(egui::Margin {
                                        left: 10.0,
                                        right: 4.0,
                                        top: 3.0,
                                        bottom: 3.0,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        let font =
                                            egui::FontId::monospace((font_size - 0.5).max(10.0));
                                        let job = if block.local_text.is_empty()
                                            && block.edited_text.is_empty()
                                        {
                                            let mut empty_job = egui::text::LayoutJob::default();
                                            empty_job.append(
                                                "(delete block)",
                                                0.0,
                                                egui::TextFormat {
                                                    font_id: font,
                                                    color: c_err,
                                                    ..Default::default()
                                                },
                                            );
                                            empty_job
                                        } else {
                                            crate::text_diff::build_diff_layout_job(
                                                &block.local_text,
                                                &block.edited_text,
                                                font,
                                                default_color,
                                                c_err,
                                                c_succ,
                                            )
                                        };
                                        ui.label(job);
                                    });
                                let bar_h = quote_resp.response.rect.height();
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_size(
                                        egui::pos2(bar_rect.min.x, quote_resp.response.rect.min.y),
                                        egui::vec2(3.0, bar_h),
                                    ),
                                    1.0,
                                    c_info,
                                );

                                ui.add_space(4.0);
                                let rows = block.edited_text.lines().count().clamp(1, 6);
                                ui.add(
                                    egui::TextEdit::multiline(&mut block.edited_text)
                                        .desired_rows(rows)
                                        .desired_width(f32::INFINITY)
                                        .font(egui::FontId::monospace((font_size - 0.5).max(10.0))),
                                );

                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Apply").clicked() {
                                        apply_conflict_id = Some(block.id);
                                    }
                                    if ui.button("Discard").clicked() {
                                        discard_conflict_id = Some(block.id);
                                    }
                                });
                            });

                        let measured_h = frame_resp.response.rect.height() + 8.0;
                        if (measured_h - block.cached_box_height).abs() > 1.0 {
                            block.cached_box_height = measured_h;
                            height_changed = true;
                        }
                    });
                });
            }
        },
    );

    EditorWithConflictsResult {
        output,
        apply_conflict_id,
        discard_conflict_id,
        height_changed,
    }
}

/// Renders vertical-edit carets for one editor pane.
pub fn render_vertical_cursors_for(
    ui: &mut egui::Ui,
    editor: &mut VirtualCodeEditor,
    vertical_cursor: Option<VerticalCursor>,
    last_vc_action_time: f64,
    scroll_to_vc: &mut bool,
    cursor_color: egui::Color32,
    output: &VirtualEditorOutput,
) {
    let Some(vc) = vertical_cursor else {
        return;
    };
    let time = ui.input(|i| i.time);
    let blink_on = if time - last_vc_action_time < 0.5 {
        true
    } else {
        (time * 2.0).fract() < 0.5
    };

    let start_l = vc.anchor_line.min(vc.active_line);
    let end_l = vc.anchor_line.max(vc.active_line);
    if blink_on {
        let vis_s = start_l.max(*output.visible_lines.start());
        let vis_e = end_l.min(*output.visible_lines.end());
        let mut segments = Vec::new();
        for line_idx in vis_s..=vis_e {
            let abs_index = editor.line_col_to_char(line_idx, vc.col);
            let rect = editor.rect_for_char(ui, output.text_origin, output.line_height, abs_index);
            segments.push([rect.left_top(), rect.left_bottom()]);
        }
        let painter = ui.painter();
        for seg in segments {
            painter.line_segment(seg, egui::Stroke::new(2.0, cursor_color));
        }
    }

    if *scroll_to_vc {
        let active_abs_idx = editor.line_col_to_char(vc.active_line, vc.col);
        editor.pending_scroll_char = Some((active_abs_idx, None));
        *scroll_to_vc = false;
    }
}

/// Renders matching `()`, `[]`, `{}` bracket highlights for one editor pane.
pub fn render_bracket_matches_for(
    ui: &mut egui::Ui,
    editor: &mut VirtualCodeEditor,
    bracket_color: egui::Color32,
    output: &VirtualEditorOutput,
) {
    if let Some((anchor, head)) = output.cursor_range
        && anchor == head
        && let Some((m1, m2)) = editor.find_matching_brackets(head)
    {
        let rect1 = editor
            .rect_for_char(ui, output.text_origin, output.line_height, m1)
            .expand(1.5);
        let rect2 = editor
            .rect_for_char(ui, output.text_origin, output.line_height, m2)
            .expand(1.5);
        let bg_color = egui::Color32::from_rgba_unmultiplied(
            bracket_color.r(),
            bracket_color.g(),
            bracket_color.b(),
            40,
        );
        let painter = ui.painter();
        painter.rect(rect1, 2.0, bg_color, egui::Stroke::new(1.0, bracket_color));
        painter.rect(rect2, 2.0, bg_color, egui::Stroke::new(1.0, bracket_color));
    }
}

/// Renders visible search match highlight rects for `file_path` in `editor`.
pub fn render_search_matches_for(
    ui: &mut egui::Ui,
    editor: &mut VirtualCodeEditor,
    search_state: &SearchState,
    file_path: Option<&Path>,
    match_bg_hex: &str,
    current_bg_hex: &str,
    output: &VirtualEditorOutput,
) {
    if !search_state.is_active || search_state.find_query.is_empty() {
        return;
    }
    let Some(current_file_path) = file_path else {
        return;
    };
    let c_match = parse_hex(match_bg_hex);
    let c_current = parse_hex(current_bg_hex);
    let vis_start_char = editor.line_to_char(*output.visible_lines.start());
    let vis_end_line = *output.visible_lines.end();
    let vis_end_char =
        editor.line_to_char(vis_end_line) + editor.line_len_chars_trimmed(vis_end_line);

    let mut rects = Vec::new();
    for (i, match_item) in search_state.matches.iter().enumerate() {
        if match_item.file == current_file_path
            && match_item.end >= vis_start_char
            && match_item.start <= vis_end_char
        {
            let color = if i == search_state.current_match_idx {
                c_current
            } else {
                c_match
            };
            let start_rect =
                editor.rect_for_char(ui, output.text_origin, output.line_height, match_item.start);
            let end_rect = editor.rect_for_char(
                ui,
                output.text_origin,
                output.line_height,
                match_item.end.saturating_sub(1).max(match_item.start),
            );
            if (start_rect.min.y - end_rect.min.y).abs() <= output.line_height * 0.25 {
                rects.push((
                    egui::Rect::from_min_max(start_rect.min, end_rect.max),
                    color,
                ));
            } else {
                // Multi-line or soft-wrapped match: highlight row fragments without inverting X.
                let row_right = ui.max_rect().right().max(start_rect.max.x);
                let row_left = output.text_origin.x.min(end_rect.min.x);
                rects.push((
                    egui::Rect::from_min_max(
                        start_rect.min,
                        egui::pos2(row_right, start_rect.max.y),
                    ),
                    color,
                ));
                if end_rect.min.y > start_rect.max.y + 1.0 {
                    rects.push((
                        egui::Rect::from_min_max(
                            egui::pos2(row_left, start_rect.max.y),
                            egui::pos2(row_right, end_rect.min.y),
                        ),
                        color,
                    ));
                }
                rects.push((
                    egui::Rect::from_min_max(egui::pos2(row_left, end_rect.min.y), end_rect.max),
                    color,
                ));
            }
        }
    }

    let painter = ui.painter();
    for (rect, color) in rects {
        painter.rect_filled(rect, 2.0, color);
    }
}

/// Synchronizes matching `\begin{...}` / `\end{...}` names after a text edit.
pub fn apply_sync_env_edits_for(editor: &mut VirtualCodeEditor, output: &VirtualEditorOutput) {
    if let Some((_, head)) = output.cursor_range
        && let Some((cs, ce, new_name)) = editor.get_sync_env_edits(head)
    {
        let old_len = ce - cs;
        let new_len = new_name.chars().count();
        editor.replace_char_range(cs, ce, &new_name, true);
        if ce <= head {
            let diff = new_len as isize - old_len as isize;
            let new_head = (head as isize + diff).max(0) as usize;
            editor.set_cursor(new_head, new_head, false);
        } else {
            editor.set_cursor(head, head, false);
        }
    }
}
