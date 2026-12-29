//! Viewport-virtualized soft-wrapped rendering, lockstep gutter painting, selection/caret
//! drawing, and pointer hit-testing for [`VirtualCodeEditor`].

use super::{VirtualCodeEditor, VirtualEditorOutput};
use crate::config::SyntaxTheme;
use eframe::egui;

impl VirtualCodeEditor {
    /// Renders the virtualized, soft-wrapped code editor + lockstep line-number gutter inside `ui`.
    ///
    /// Only lines intersecting the visible viewport are shaped (`Arc<Galley>`) and painted.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        editor_id: egui::Id,
        font_size: f32,
        dark_mode: bool,
        syntax_theme: &SyntaxTheme,
        label_cmds: &[String],
        gutter_color: egui::Color32,
        selection_bg: egui::Color32,
        cursor_color: egui::Color32,
        hide_caret_and_selection: bool,
    ) -> VirtualEditorOutput {
        self.show_with_inline_widgets(
            ui,
            editor_id,
            font_size,
            dark_mode,
            syntax_theme,
            label_cmds,
            gutter_color,
            selection_bg,
            cursor_color,
            hide_caret_and_selection,
            |_, _, _, _, _| {},
        )
    }

    /// Renders the editor and invokes `inline_widgets` inside the same scrolled viewport so
    /// inline conflict/diff boxes clip, scroll, and interact seamlessly inside reserved spacers.
    #[allow(clippy::too_many_arguments)]
    pub fn show_with_inline_widgets<F>(
        &mut self,
        ui: &mut egui::Ui,
        editor_id: egui::Id,
        font_size: f32,
        dark_mode: bool,
        syntax_theme: &SyntaxTheme,
        label_cmds: &[String],
        gutter_color: egui::Color32,
        selection_bg: egui::Color32,
        cursor_color: egui::Color32,
        hide_caret_and_selection: bool,
        mut inline_widgets: F,
    ) -> VirtualEditorOutput
    where
        F: FnMut(
            &mut egui::Ui,
            egui::Pos2,
            f32,
            &std::ops::RangeInclusive<usize>,
            &dyn Fn(usize) -> (f32, f32),
        ),
    {
        let pixels_per_point = ui.ctx().pixels_per_point();
        let font = egui::FontId::monospace(font_size);
        let row_height = ui.fonts(|f| f.row_height(&font)).max(font_size * 1.2);
        let gutter_width = {
            let _g = crate::perf_scope!("editor.gutter_count");
            self.gutter_width(ui, &font)
        };

        let avail_w = ui.available_width();
        let wrap_width = (avail_w - gutter_width - 12.0).max(80.0);
        self.sync_from_shared();
        self.sync_style(
            font_size,
            pixels_per_point,
            wrap_width,
            row_height,
            dark_mode,
            syntax_theme,
            label_cmds,
        );
        self.ensure_offsets();

        let total_lines = self.line_count();
        let bottom_padding = row_height * 40.0;
        let total_height = *self.line_y_offsets.last().unwrap_or(&0.0) + bottom_padding;

        let mut output_opt: Option<VirtualEditorOutput> = None;

        let mut scroll_area = egui::ScrollArea::vertical()
            .id_source((editor_id, "virtual_scroll"))
            .auto_shrink([false, false]);
        let mut recenter_after_layout = false;
        if let Some((target_char, Some(egui::Align::Center))) = self.pending_scroll_char {
            self.pending_scroll_char = None;
            recenter_after_layout = true;
            let target_line = self.char_to_line(target_char);
            let win_start = target_line.saturating_sub(20);
            let win_end = (target_line + 20).min(total_lines.saturating_sub(1));
            for idx in win_start..=win_end {
                self.ensure_line_galley(ui, idx);
            }
            self.ensure_offsets();
            let target_y = self.line_y_offsets.get(target_line).copied().unwrap_or(0.0);
            let avail_h = ui.available_height();
            let centered_offset = (target_y - avail_h * 0.5 + row_height * 0.5).max(0.0);
            scroll_area = scroll_area.vertical_scroll_offset(centered_offset);
        }

        scroll_area.show_viewport(ui, |ui, viewport| {
            let desired_width = avail_w.max(gutter_width + 80.0);
            let (_, full_rect) = ui.allocate_space(egui::vec2(desired_width, total_height));
            let mut response = ui.interact(full_rect, editor_id, egui::Sense::click_and_drag());

            let text_origin = egui::pos2(full_rect.min.x + gutter_width, full_rect.min.y);
            let first_line = self
                .line_y_offsets
                .partition_point(|&y| y <= viewport.min.y)
                .saturating_sub(1)
                .min(total_lines.saturating_sub(1));
            let last_line = self
                .line_y_offsets
                .partition_point(|&y| y < viewport.max.y)
                .min(total_lines.saturating_sub(1));
            let visible_lines_count = last_line.saturating_sub(first_line) + 1;

            // Ensure visible galleys are laid out and heights/offsets are up to date before hit-testing.
            for line_idx in first_line..=last_line {
                self.ensure_line_galley(ui, line_idx);
            }
            self.ensure_offsets();

            let pointer_in_spacer = response
                .interact_pointer_pos()
                .or_else(|| response.hover_pos())
                .is_some_and(|pos| self.is_in_inline_spacer(text_origin, pos));

            if response.hovered() && !pointer_in_spacer {
                let icon = if self.is_alt_dragging || ui.input(|i| i.modifiers.alt) {
                    egui::CursorIcon::Crosshair
                } else {
                    egui::CursorIcon::Text
                };
                ui.ctx().set_cursor_icon(icon);
            }

            if (response.clicked() || response.drag_started()) && !pointer_in_spacer {
                response.request_focus();
            }

            let has_focus = response.has_focus();
            let mut drag_scroll_to_pointer = false;
            let mut alt_drag: Option<super::AltDragUpdate> = None;

            if let Some(pointer_pos) = response.interact_pointer_pos() {
                if self.is_alt_dragging && response.dragged() {
                    let (anchor_line, _, fallback_col) = self.alt_drag_state.unwrap_or_else(|| {
                        let hit = self.char_at_pos(ui, text_origin, row_height, pointer_pos);
                        let line = self.char_to_line(hit);
                        let col = hit.saturating_sub(self.line_to_char(line));
                        (line, line, col)
                    });
                    let (active_line, col) =
                        self.line_col_for_alt_drag(ui, text_origin, pointer_pos, fallback_col);
                    self.alt_drag_state = Some((anchor_line, active_line, col));
                    let active_char = self.line_col_to_char(active_line, col);
                    self.set_cursor(active_char, active_char, false);
                    alt_drag = Some(super::AltDragUpdate {
                        anchor_line,
                        active_line,
                        col,
                        stopped: false,
                    });
                    let rel_y = pointer_pos.y - text_origin.y;
                    if rel_y < viewport.min.y || rel_y > viewport.max.y {
                        drag_scroll_to_pointer = true;
                    }
                } else if !pointer_in_spacer {
                    let hit_char = self.char_at_pos(ui, text_origin, row_height, pointer_pos);
                    if response.triple_clicked() {
                        let line_idx = self.char_to_line(hit_char);
                        let ls = self.line_to_char(line_idx);
                        let le = ls + self.line_len_chars_trimmed(line_idx);
                        self.set_cursor(ls, le, false);
                    } else if response.double_clicked() {
                        let (ws, we) = self.word_bounds_at(hit_char);
                        self.set_cursor(ws, we, false);
                    } else if response.drag_started() {
                        let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
                        if alt {
                            self.is_alt_dragging = true;
                            self.is_dragging_selection = false;
                            let press_pos = ui
                                .input(|i| i.pointer.press_origin())
                                .unwrap_or(pointer_pos);
                            let anchor_char =
                                self.char_at_pos(ui, text_origin, row_height, press_pos);
                            let anchor_line = self.char_to_line(anchor_char);
                            let anchor_col =
                                anchor_char.saturating_sub(self.line_to_char(anchor_line));
                            let (active_line, col) = self.line_col_for_alt_drag(
                                ui,
                                text_origin,
                                pointer_pos,
                                anchor_col,
                            );
                            self.alt_drag_state = Some((anchor_line, active_line, col));
                            let active_char = self.line_col_to_char(active_line, col);
                            self.set_cursor(active_char, active_char, false);
                            alt_drag = Some(super::AltDragUpdate {
                                anchor_line,
                                active_line,
                                col,
                                stopped: false,
                            });
                            let rel_y = pointer_pos.y - text_origin.y;
                            if rel_y < viewport.min.y || rel_y > viewport.max.y {
                                drag_scroll_to_pointer = true;
                            }
                        } else {
                            self.is_dragging_selection = true;
                            if shift {
                                self.head_char = hit_char;
                            } else {
                                self.set_cursor(hit_char, hit_char, false);
                            }
                        }
                    } else if response.dragged() && self.is_dragging_selection {
                        self.head_char = hit_char;
                        self.preferred_x = None;
                        let rel_y = pointer_pos.y - text_origin.y;
                        if rel_y < viewport.min.y || rel_y > viewport.max.y {
                            drag_scroll_to_pointer = true;
                        }
                    } else if response.clicked() {
                        let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
                        if alt {
                            let line = self.char_to_line(hit_char);
                            let col = hit_char.saturating_sub(self.line_to_char(line));
                            self.set_cursor(hit_char, hit_char, false);
                            alt_drag = Some(super::AltDragUpdate {
                                anchor_line: line,
                                active_line: line,
                                col,
                                stopped: true,
                            });
                        } else if shift {
                            self.head_char = hit_char;
                        } else {
                            self.set_cursor(hit_char, hit_char, false);
                        }
                    }
                }
            }
            if response.drag_stopped() {
                self.is_dragging_selection = false;
                if self.is_alt_dragging {
                    self.is_alt_dragging = false;
                    if let Some((anchor_line, active_line, col)) = self.alt_drag_state.take() {
                        alt_drag = Some(super::AltDragUpdate {
                            anchor_line,
                            active_line,
                            col,
                            stopped: true,
                        });
                    }
                }
            }
            let hide_caret_and_selection = hide_caret_and_selection || self.is_alt_dragging;

            let (changed, was_undo_or_redo) =
                self.handle_keyboard_and_clipboard(ui, editor_id, has_focus, visible_lines_count);
            if changed {
                response.mark_changed();
            }
            self.ensure_offsets();

            let updated_total = self.line_count();
            let first_vis = first_line.min(updated_total.saturating_sub(1));
            let last_vis = last_line.min(updated_total.saturating_sub(1));
            // Pre-shape visible lines and refresh cumulative Y offsets before painting so
            // wrapped-line height changes never overlap subsequent lines or gutter numbers.
            for line_idx in first_vis..=last_vis {
                self.ensure_line_galley(ui, line_idx);
            }
            self.ensure_offsets();

            let (sel_start, sel_end) = self.selection_bounds();
            let has_selection = sel_start < sel_end;
            let head_line = self.char_to_line(self.head_char.min(self.len_chars()));
            let is_multiline_sel = has_selection
                && self.char_to_line(sel_start)
                    != self.char_to_line(sel_end.saturating_sub(1).max(sel_start));
            let active_line_style = if has_focus && !is_multiline_sel && !hide_caret_and_selection {
                self.active_line_style
            } else {
                None
            };

            {
                let _g_ui = crate::perf_scope!("editor.text_edit_ui");

                // Paint the active logical cursor-line band across gutter + text area strictly
                // behind selections, text galleys, inline conflict widgets, and the caret.
                // Use the line's galley height so wrapped rows highlight fully without bleeding
                // into any inline conflict diff spacer below the line.
                if let Some(style) = active_line_style
                    && head_line >= first_vis
                    && head_line <= last_vis
                {
                    let line_y = text_origin.y + self.line_y_offsets[head_line];
                    let line_galley = self.ensure_line_galley(ui, head_line);
                    let line_h = line_galley.rect.height().max(row_height);
                    let band_rect = egui::Rect::from_min_max(
                        egui::pos2(full_rect.min.x, line_y),
                        egui::pos2(full_rect.max.x, line_y + line_h),
                    );
                    ui.painter().rect_filled(band_rect, 0.0, style.bg);
                }

                let painter = ui.painter();

                // Paint visible wrapped lines and per-row selection rects in one pass.
                for line_idx in first_vis..=last_vis {
                    let line_y = text_origin.y + self.line_y_offsets[line_idx];
                    let line_pos = egui::pos2(text_origin.x, line_y);
                    let galley = self.ensure_line_galley(ui, line_idx);

                    if has_selection && !hide_caret_and_selection {
                        let line_start = self.line_to_char(line_idx);
                        let line_len = self.line_len_chars_trimmed(line_idx);
                        let line_end = line_start + line_len;

                        if sel_end > line_start && sel_start <= line_end {
                            let local_start = sel_start.saturating_sub(line_start).min(line_len);
                            let local_end = sel_end.saturating_sub(line_start).min(line_len);
                            let mut row_char_offset = 0usize;
                            for row in &galley.rows {
                                let row_chars = row.char_count_excluding_newline();
                                let row_start = row_char_offset;
                                let row_end = row_start + row_chars;
                                row_char_offset = row_end;

                                if local_end >= row_start && local_start <= row_end {
                                    let rs = local_start.max(row_start) - row_start;
                                    let re = local_end.min(row_end) - row_start;
                                    let x0 = row.x_offset(rs);
                                    let mut x1 = row.x_offset(re);
                                    if sel_end > line_end && row_end == line_len {
                                        x1 += font_size * 0.5;
                                    }
                                    if x1 > x0 {
                                        let sel_rect = egui::Rect::from_min_max(
                                            egui::pos2(
                                                line_pos.x + x0,
                                                line_pos.y + row.rect.min.y,
                                            ),
                                            egui::pos2(
                                                line_pos.x + x1,
                                                line_pos.y + row.rect.max.y,
                                            ),
                                        );
                                        painter.rect_filled(sel_rect, 0.0, selection_bg);
                                    }
                                }
                            }
                        }
                    }

                    painter.galley(line_pos, galley, egui::Color32::TRANSPARENT);
                }
            }

            // Lockstep gutter painting only for visible logical lines (top row of each wrapped line).
            {
                let _g_gutter = crate::perf_scope!("editor.gutter_paint");
                let painter = ui.painter();
                let gutter_x = full_rect.min.x + gutter_width - 10.0;
                // Reuse one stack buffer to avoid a heap `String` allocation per visible line.
                let mut num_buf = [0u8; 20];
                for line_idx in first_vis..=last_vis {
                    let line_y = text_origin.y + self.line_y_offsets[line_idx];
                    let line_str = format_line_number(line_idx + 1, &mut num_buf);
                    let num_color = match active_line_style {
                        Some(style) if line_idx == head_line => style.gutter_color,
                        _ => gutter_color,
                    };
                    painter.text(
                        egui::pos2(gutter_x, line_y),
                        egui::Align2::RIGHT_TOP,
                        line_str,
                        font.clone(),
                        num_color,
                    );
                }
            }

            // Render inline widgets (e.g., external conflict diff boxes) inside the same ScrollArea.
            if !self.inline_spacers.is_empty() {
                let offsets = &self.line_y_offsets;
                let lines_ref = &self.lines;
                let default_h = self.row_height;
                let metrics = |idx: usize| -> (f32, f32) {
                    let y = offsets.get(idx).copied().unwrap_or(0.0);
                    let h = lines_ref
                        .get(idx)
                        .map(|l| if l.height > 0.0 { l.height } else { default_h })
                        .unwrap_or(default_h);
                    (y, h)
                };
                let vis = first_vis..=last_vis;
                inline_widgets(ui, text_origin, wrap_width, &vis, &metrics);
            }

            // Compute & paint caret + IME anchor + scroll-to-cursor.
            let head_line = self.char_to_line(self.head_char);
            let head_col = self.head_char.saturating_sub(self.line_to_char(head_line));
            let head_galley = self.ensure_line_galley(ui, head_line);
            self.ensure_offsets();
            let caret_in_galley = head_galley
                .pos_from_ccursor(egui::text::CCursor {
                    index: head_col,
                    prefer_next_row: self.head_prefer_next_row,
                })
                .min;
            let caret_y = text_origin.y + self.line_y_offsets[head_line] + caret_in_galley.y;
            let caret_pos = egui::pos2(text_origin.x + caret_in_galley.x, caret_y);
            let caret_rect = egui::Rect::from_min_size(caret_pos, egui::vec2(2.0, row_height));
            let caret_screen_pos = Some(caret_pos);
            self.last_caret_screen_pos = Some(caret_pos);

            // Always paint a solid vertical `|` caret while focused so idle repaints never leave it hidden.
            if has_focus && !hide_caret_and_selection {
                ui.painter().line_segment(
                    [caret_rect.left_top(), caret_rect.left_bottom()],
                    egui::Stroke::new(1.5, cursor_color),
                );
                ui.ctx().output_mut(|o| {
                    o.ime = Some(egui::output::IMEOutput {
                        rect: full_rect,
                        cursor_rect: caret_rect,
                    });
                });
            }

            if let Some((target_char, align)) = self.pending_scroll_char.take() {
                let rect = self.rect_for_char(ui, text_origin, row_height, target_char);
                ui.scroll_to_rect(rect.expand(4.0), align);
            } else if recenter_after_layout {
                let caret_rel_y = caret_rect.center().y - text_origin.y;
                if (caret_rel_y - viewport.center().y).abs() > row_height * 1.5 {
                    ui.scroll_to_rect(caret_rect.expand(4.0), Some(egui::Align::Center));
                    ui.ctx().request_repaint();
                }
            } else if self.scroll_to_cursor || drag_scroll_to_pointer {
                self.scroll_to_cursor = false;
                ui.scroll_to_rect(caret_rect.expand(4.0), None);
            }

            // Hovered character index from the single visible wrapped line under pointer.
            let hovered_char_idx = if response.hovered()
                && !changed
                && let Some(hover_pos) = response.hover_pos()
            {
                self.strict_char_at_pos(ui, text_origin, hover_pos)
            } else {
                None
            };

            self.evict_distant_galleys(first_vis, last_vis);

            output_opt = Some(VirtualEditorOutput {
                response,
                changed,
                was_undo_or_redo,
                has_focus,
                cursor_range: Some((self.anchor_char, self.head_char)),
                hovered_char_idx,
                caret_screen_pos,
                line_height: row_height,
                text_origin,
                visible_lines: first_vis..=last_vis,
                alt_drag,
            });
        });

        output_opt.expect("ScrollArea::show_viewport always runs closure")
    }

    /// Maps a screen position inside the editor viewport to the nearest rope character index.
    pub fn char_at_pos(
        &mut self,
        ui: &egui::Ui,
        text_origin: egui::Pos2,
        _row_height: f32,
        pos: egui::Pos2,
    ) -> usize {
        self.ensure_offsets();
        let total = self.line_count();
        let rel_y = (pos.y - text_origin.y).max(0.0);
        let line_idx = self
            .line_y_offsets
            .partition_point(|&y| y <= rel_y)
            .saturating_sub(1)
            .min(total.saturating_sub(1));
        let local_y = (rel_y - self.line_y_offsets[line_idx]).max(0.0);
        let rel_x = (pos.x - text_origin.x).max(0.0);
        let galley = self.ensure_line_galley(ui, line_idx);
        let ccursor = galley.cursor_from_pos(egui::vec2(rel_x, local_y));
        let col = ccursor
            .ccursor
            .index
            .min(self.line_len_chars_trimmed(line_idx));
        self.line_to_char(line_idx) + col
    }

    /// Maps a pointer position during an `Alt + drag` gesture to `(line_idx, col)`.
    ///
    /// Preserves `fallback_col` when the pointer sits past the end of a shorter or
    /// blank line so dragging straight down maintains the column alignment.
    pub fn line_col_for_alt_drag(
        &mut self,
        ui: &egui::Ui,
        text_origin: egui::Pos2,
        pos: egui::Pos2,
        fallback_col: usize,
    ) -> (usize, usize) {
        self.ensure_offsets();
        let total = self.line_count();
        if total == 0 {
            return (0, 0);
        }
        let rel_y = (pos.y - text_origin.y).max(0.0);
        let line_idx = self
            .line_y_offsets
            .partition_point(|&y| y <= rel_y)
            .saturating_sub(1)
            .min(total.saturating_sub(1));
        let local_y = (rel_y - self.line_y_offsets[line_idx]).max(0.0);
        let rel_x = (pos.x - text_origin.x).max(0.0);
        let line_len = self.line_len_chars_trimmed(line_idx);
        if line_len == 0 {
            return (line_idx, fallback_col);
        }
        let galley = self.ensure_line_galley(ui, line_idx);
        let ccursor = galley.cursor_from_pos(egui::vec2(rel_x, local_y));
        let col = ccursor.ccursor.index.min(line_len);
        if let Some(row) = galley.rows.get(ccursor.rcursor.row)
            && rel_x > row.rect.max.x + 1.0
        {
            return (line_idx, fallback_col);
        }
        (line_idx, col)
    }

    fn is_in_inline_spacer(&self, text_origin: egui::Pos2, pos: egui::Pos2) -> bool {
        if self.inline_spacers.is_empty() || pos.y < text_origin.y {
            return false;
        }
        let rel_y = pos.y - text_origin.y;
        let line_idx = self
            .line_y_offsets
            .partition_point(|&y| y <= rel_y)
            .saturating_sub(1);
        let Some(line) = self.lines.get(line_idx) else {
            return false;
        };
        let line_h = if line.height > 0.0 {
            line.height
        } else {
            self.row_height
        };
        let local_y = rel_y - self.line_y_offsets[line_idx];
        local_y > line_h
    }

    /// Maps a screen position strictly onto an actual rendered character glyph, returning `None`
    /// when the pointer is in margins, blank lines, or whitespace past the end of a line.
    pub fn strict_char_at_pos(
        &mut self,
        ui: &egui::Ui,
        text_origin: egui::Pos2,
        pos: egui::Pos2,
    ) -> Option<usize> {
        self.ensure_offsets();
        let total = self.line_count();
        if total == 0 || pos.x < text_origin.x || pos.y < text_origin.y {
            return None;
        }
        let rel_y = pos.y - text_origin.y;
        let line_idx = self
            .line_y_offsets
            .partition_point(|&y| y <= rel_y)
            .saturating_sub(1);
        if line_idx >= total {
            return None;
        }
        let line_h = self.lines[line_idx].height;
        let local_y = rel_y - self.line_y_offsets[line_idx];
        if local_y < 0.0 || local_y > line_h {
            return None;
        }
        let rel_x = pos.x - text_origin.x;
        let line_len = self.line_len_chars_trimmed(line_idx);
        if line_len == 0 {
            return None;
        }
        let galley = self.ensure_line_galley(ui, line_idx);
        let ccursor = galley.cursor_from_pos(egui::vec2(rel_x, local_y));
        let row = galley.rows.get(ccursor.rcursor.row)?;
        if rel_x > row.rect.max.x + 2.0 {
            return None;
        }
        let mut col = ccursor.ccursor.index.min(line_len);
        if col > 0 {
            let caret_x = galley.pos_from_ccursor(ccursor.ccursor).min.x;
            if rel_x < caret_x && caret_x - rel_x > 0.5 {
                col -= 1;
            }
        }
        if col >= line_len {
            return None;
        }
        Some(self.line_to_char(line_idx) + col)
    }

    /// Returns the 1-character caret rect for `char_idx` using its cached wrapped line galley.
    pub fn rect_for_char(
        &mut self,
        ui: &egui::Ui,
        text_origin: egui::Pos2,
        row_height: f32,
        char_idx: usize,
    ) -> egui::Rect {
        self.ensure_offsets();
        let clamped = char_idx.min(self.len_chars());
        let line_idx = self.char_to_line(clamped);
        let line_start = self.line_to_char(line_idx);
        let col = clamped.saturating_sub(line_start);
        let galley = self.ensure_line_galley(ui, line_idx);
        let p0 = galley.pos_from_ccursor(egui::text::CCursor::new(col));
        let p1 = galley.pos_from_ccursor(egui::text::CCursor::new(col + 1));
        let line_y = text_origin.y + self.line_y_offsets[line_idx];
        let x0 = p0.min.x;
        let x1 = if (p1.min.y - p0.min.y).abs() < 1.0 && p1.min.x > p0.min.x {
            p1.min.x
        } else {
            p0.min.x + row_height * 0.55
        };
        egui::Rect::from_min_max(
            egui::pos2(text_origin.x + x0, line_y + p0.min.y),
            egui::pos2(
                text_origin.x + x1,
                line_y + p0.max.y.max(p0.min.y + row_height),
            ),
        )
    }
}

/// Formats a 1-based gutter line number into `buf` without allocating a `String`.
fn format_line_number(mut n: usize, buf: &mut [u8; 20]) -> &str {
    let mut i = buf.len();
    if n == 0 {
        i -= 1;
        buf[i] = b'0';
    } else {
        while n > 0 {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("")
}
