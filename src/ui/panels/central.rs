//! Central LaTeX editor panel rendering `VirtualCodeEditor`, vertical-edit cursors,
//! visible search/bracket overlays, and autocomplete popups.

use crate::CCslipsApp;
use crate::config::parse_hex;
use crate::editor::VirtualEditorOutput;
use eframe::egui;

impl CCslipsApp {
    pub fn render_highlight_matches(&mut self, ui: &mut egui::Ui, output: &VirtualEditorOutput) {
        if output.changed && self.search_state.is_active {
            self.perform_search(false, false);
        }

        if self.search_state.is_active && !self.search_state.find_query.is_empty() {
            let current_file_path = self.current_file.clone().unwrap_or_default();
            let theme = self.config.ui.active_theme();
            let c_match = parse_hex(&theme.search.match_bg);
            let c_current = parse_hex(&theme.search.current_match_bg);

            let vis_start_char = self.editor.line_to_char(*output.visible_lines.start());
            let vis_end_line = *output.visible_lines.end();
            let vis_end_char = self.editor.line_to_char(vis_end_line)
                + self.editor.line_len_chars_trimmed(vis_end_line);

            let mut rects = Vec::new();
            for (i, match_item) in self.search_state.matches.iter().enumerate() {
                if match_item.file == current_file_path
                    && match_item.end >= vis_start_char
                    && match_item.start <= vis_end_char
                {
                    let is_current = i == self.search_state.current_match_idx;
                    let color = if is_current { c_current } else { c_match };
                    let start_rect = self.editor.rect_for_char(
                        ui,
                        output.text_origin,
                        output.line_height,
                        match_item.start,
                    );
                    let end_rect = self.editor.rect_for_char(
                        ui,
                        output.text_origin,
                        output.line_height,
                        match_item.end.saturating_sub(1).max(match_item.start),
                    );
                    let rect = egui::Rect::from_min_max(start_rect.min, end_rect.max);
                    rects.push((rect, color));
                }
            }

            let painter = ui.painter();
            for (rect, color) in rects {
                painter.rect_filled(rect, 2.0, color);
            }
        }
    }

    pub fn render_bracket_matches(&mut self, ui: &mut egui::Ui, output: &VirtualEditorOutput) {
        if let Some((anchor, head)) = output.cursor_range
            && anchor == head
            && let Some((m1, m2)) = self.editor.find_matching_brackets(head)
        {
            let bracket_color = parse_hex(&self.config.ui.active_theme().syntax.bracket);
            let rect1 = self
                .editor
                .rect_for_char(ui, output.text_origin, output.line_height, m1)
                .expand(1.5);
            let rect2 = self
                .editor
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

    fn render_vertical_cursors(&mut self, ui: &mut egui::Ui, output: &VirtualEditorOutput) {
        let Some(vc) = &self.vertical_cursor else {
            return;
        };

        let cursor_color = parse_hex(&self.config.ui.active_theme().ui.cursor);
        let time = ui.input(|i| i.time);
        let time_since_action = time - self.last_vc_action_time;
        let blink_on = if time_since_action < 0.5 {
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
                let abs_index = self.editor.line_col_to_char(line_idx, vc.col);
                let rect = self.editor.rect_for_char(
                    ui,
                    output.text_origin,
                    output.line_height,
                    abs_index,
                );
                segments.push([rect.left_top(), rect.left_bottom()]);
            }
            let painter = ui.painter();
            for seg in segments {
                painter.line_segment(seg, egui::Stroke::new(2.0, cursor_color));
            }
        }

        if self.scroll_to_vc {
            let active_abs_idx = self.editor.line_col_to_char(vc.active_line, vc.col);
            self.editor.pending_scroll_char = Some((active_abs_idx, None));
            self.scroll_to_vc = false;
        }
    }

    fn apply_pending_jump(&mut self, ctx: &egui::Context, editor_id: egui::Id) -> bool {
        if let Some((start, end)) = self.jump_request.take() {
            self.editor.set_cursor(start, end, false);
            self.editor.pending_scroll_char = Some((start, Some(egui::Align::Center)));
            ctx.memory_mut(|m| m.request_focus(editor_id));
            true
        } else {
            false
        }
    }

    fn render_deleted_file_notice(&mut self, ui: &mut egui::Ui) {
        if self.file_sync.external_state != crate::fileops::ExternalFileState::Deleted {
            return;
        }
        let c_err = parse_hex(&self.config.ui.active_theme().terminal.error);
        egui::Frame::group(ui.style())
            .fill(ui.visuals().faint_bg_color)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(
                            "⚠ Active file was deleted externally (auto-save paused).",
                        )
                        .strong()
                        .color(c_err),
                    );
                    if ui.button("Save to Recreate").clicked() {
                        self.force_save_current_file();
                    }
                    if ui.button("Dismiss").clicked() {
                        self.file_sync.clear_conflicts();
                    }
                });
            });
        ui.add_space(4.0);
    }

    fn render_conflict_bottom_banner(&mut self, ui: &mut egui::Ui) {
        if self.file_sync.external_state != crate::fileops::ExternalFileState::Conflict
            || self.file_sync.conflict_blocks.is_empty()
        {
            return;
        }
        let c_info = parse_hex(&self.config.ui.active_theme().terminal.info);
        let total = self.file_sync.conflict_blocks.len();
        let cur = self.file_sync.active_conflict_idx.min(total - 1);
        let mut step_forward: Option<bool> = None;

        egui::TopBottomPanel::bottom("external_conflict_bottom_bar")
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
                        ui.label(
                            egui::RichText::new(format!("{} / {}", cur + 1, total)).monospace(),
                        );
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

        if let Some(forward) = step_forward {
            let next_idx = crate::ui::panels::cycle_match_index(cur, total, forward);
            self.jump_to_conflict_block_idx(next_idx);
        }
    }

    /// Renders a slim VS Code-style active-file tab bar at the top of the editor panel.
    fn render_editor_tab_bar(&mut self, ui: &mut egui::Ui) {
        let palette = crate::ui::theme::UiPalette::from_app(self);
        let mut request_close = false;

        egui::TopBottomPanel::top("editor_file_tab_bar")
            .resizable(false)
            .exact_height(28.0)
            .frame(
                egui::Frame::none()
                    .fill(palette.panel_bg)
                    .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                    .stroke(egui::Stroke::new(1.0, palette.assistant_border)),
            )
            .show_inside(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let Some(ref path) = self.current_file else {
                        ui.label(egui::RichText::new("No file open").color(palette.muted));
                        return;
                    };

                    let wd = std::path::Path::new(&self.config.build.working_directory);
                    let rel = crate::fileops::workspace::relative_workspace_path(wd, path);
                    let label = if rel.is_absolute() {
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string())
                    } else {
                        rel.display().to_string()
                    };

                    let is_dirty = self
                        .file_sync
                        .is_buffer_dirty(self.editor.text_generation());
                    let ext_state = self.file_sync.external_state;
                    let (fg, stroke_color, tip_extra) = match ext_state {
                        crate::fileops::ExternalFileState::Clean => {
                            (palette.body, palette.assistant_border, None)
                        }
                        crate::fileops::ExternalFileState::Conflict => (
                            palette.warn,
                            palette.warn,
                            Some("External conflict — resolve inline conflict boxes before saving."),
                        ),
                        crate::fileops::ExternalFileState::Deleted => (
                            palette.err,
                            palette.err,
                            Some("File was deleted on disk."),
                        ),
                    };

                    egui::Frame::none()
                        .fill(palette.assistant_bg)
                        .stroke(egui::Stroke::new(1.0, stroke_color))
                        .rounding(4.0)
                        .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let icon = match ext_state {
                                    crate::fileops::ExternalFileState::Clean => "📄",
                                    crate::fileops::ExternalFileState::Conflict => "⚠",
                                    crate::fileops::ExternalFileState::Deleted => "🗑",
                                };
                                let tooltip = match tip_extra {
                                    Some(extra) => format!("{}\n{}", path.display(), extra),
                                    None => path.display().to_string(),
                                };
                                ui.label(egui::RichText::new(format!("{} {}", icon, label)).color(fg))
                                    .on_hover_text(tooltip);

                                if is_dirty {
                                    // Paint a crisp vector dot instead of `●` (missing in egui default fonts).
                                    let (dot_rect, dot_resp) = ui.allocate_exact_size(
                                        egui::vec2(10.0, 12.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        dot_rect.center(),
                                        3.5,
                                        palette.info,
                                    );
                                    dot_resp.on_hover_text("Unsaved changes");
                                }

                                if ui
                                    .small_button("×")
                                    .on_hover_text("Close file")
                                    .clicked()
                                {
                                    request_close = true;
                                }
                            });
                        });
                });
            });

        if request_close {
            self.close_file();
        }
    }

    pub fn render_central_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let editor_id = egui::Id::new("latex_editor");

            self.render_editor_tab_bar(ui);
            self.render_deleted_file_notice(ui);
            self.render_conflict_bottom_banner(ui);

            self.handle_vertical_edit_input(ctx, editor_id);

            let (autocomplete_handled, local_jump_request) = {
                let _g = crate::perf_scope!("editor.autocomplete");
                self.intercept_autocomplete_navigation(ui, editor_id)
            };
            if local_jump_request.is_some() {
                self.jump_request = local_jump_request;
            }
            self.apply_pending_jump(ctx, editor_id);

            let active_theme = self.config.ui.active_theme();
            let syntax_theme = active_theme.syntax.clone();
            let gutter_color = parse_hex(&active_theme.ui.gutter_text);
            let editor_selection_bg = parse_hex(&active_theme.ui.editor_selection_bg);
            let cursor_color = parse_hex(&active_theme.ui.cursor);
            let c_err = parse_hex(&active_theme.terminal.error);
            let c_succ = parse_hex(&active_theme.terminal.success);
            let c_info = parse_hex(&active_theme.terminal.info);
            let font_size = self.config.editor.font_size;
            let dark_mode = self.config.ui.dark_mode;
            let label_cmds = self.config.editor.label_cmds.clone();
            let hide_caret = self.vertical_cursor.is_some();

            // Reserve inline spacer height directly below each conflicted block.
            let total_lines = self.editor.line_count();
            let spacers: Vec<(usize, f32)> =
                if self.file_sync.external_state == crate::fileops::ExternalFileState::Conflict {
                    self.file_sync
                        .conflict_blocks
                        .iter()
                        .map(|b| (b.anchor_line(total_lines), b.cached_box_height))
                        .collect()
                } else {
                    Vec::new()
                };
            self.editor.set_inline_spacers(spacers);

            let mut apply_id: Option<usize> = None;
            let mut discard_id: Option<usize> = None;
            let mut height_changed = false;
            let conflict_blocks = &mut self.file_sync.conflict_blocks;
            let is_conflict =
                self.file_sync.external_state == crate::fileops::ExternalFileState::Conflict;

            let output = self.editor.show_with_inline_widgets(
                ui,
                editor_id,
                font_size,
                dark_mode,
                &syntax_theme,
                &label_cmds,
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
                                egui::pos2(text_origin.x - 6.0, text_origin.y + top_y),
                                egui::pos2(text_origin.x + box_w, text_origin.y + last_y + last_h),
                            );
                            let tint = egui::Color32::from_rgba_unmultiplied(
                                c_info.r(),
                                c_info.g(),
                                c_info.b(),
                                18,
                            );
                            ui.painter().rect_filled(wrap_rect, 2.0, tint);
                            ui.painter().line_segment(
                                [wrap_rect.left_top(), wrap_rect.left_bottom()],
                                egui::Stroke::new(3.0, c_info),
                            );
                        }

                        // Render the editable shadowed `>` diff box inline right below `anchor`.
                        let (anchor_y, anchor_h) = line_metrics(anchor);
                        let box_min =
                            egui::pos2(text_origin.x, text_origin.y + anchor_y + anchor_h + 2.0);
                        let box_rect = egui::Rect::from_min_size(
                            box_min,
                            egui::vec2(box_w, block.cached_box_height),
                        );

                        ui.allocate_ui_at_rect(box_rect, |ui| {
                            ui.push_id(block.id, |ui| {
                                let frame_resp = egui::Frame::group(ui.style())
                                    .fill(ui.visuals().extreme_bg_color)
                                    .stroke(egui::Stroke::new(1.0, c_info))
                                    .inner_margin(6.0)
                                    .show(ui, |ui| {
                                        ui.set_width((box_w - 14.0).max(160.0));
                                        let label = if block.start_line == block.end_line {
                                            format!(
                                                "⚠ External insert at L{}",
                                                block.start_line + 1
                                            )
                                        } else {
                                            format!(
                                                "⚠ External change L{}–L{}",
                                                block.start_line + 1,
                                                block.end_line
                                            )
                                        };
                                        ui.label(egui::RichText::new(label).strong().color(c_info));

                                        // Shadowed markdown `>` blockquote diff preview.
                                        let job = crate::text_diff::build_diff_layout_job(
                                            &block.local_text,
                                            &block.edited_text,
                                            egui::FontId::monospace((font_size - 1.0).max(10.0)),
                                            default_color,
                                            c_err,
                                            c_succ,
                                        );
                                        let quote_resp = egui::Frame::none()
                                            .fill(ui.visuals().faint_bg_color)
                                            .inner_margin(egui::Margin {
                                                left: 12.0,
                                                right: 6.0,
                                                top: 3.0,
                                                bottom: 3.0,
                                            })
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.add(egui::Label::new(job).wrap(true));
                                            });
                                        let qr = quote_resp.response.rect;
                                        ui.painter().line_segment(
                                            [
                                                egui::pos2(qr.left() + 4.0, qr.top() + 2.0),
                                                egui::pos2(qr.left() + 4.0, qr.bottom() - 2.0),
                                            ],
                                            egui::Stroke::new(2.5, c_info),
                                        );

                                        ui.add_space(3.0);
                                        ui.add(
                                            egui::TextEdit::multiline(&mut block.edited_text)
                                                .desired_rows(2)
                                                .desired_width(f32::INFINITY)
                                                .font(egui::FontId::monospace(
                                                    (font_size - 1.0).max(10.0),
                                                )),
                                        );

                                        ui.add_space(3.0);
                                        ui.horizontal(|ui| {
                                            if ui.button("Apply").clicked() {
                                                apply_id = Some(block.id);
                                            }
                                            if ui.button("Discard").clicked() {
                                                discard_id = Some(block.id);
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

            if height_changed {
                ctx.request_repaint();
            }
            if let Some(id) = apply_id {
                self.apply_conflict_block(id, ctx);
            } else if let Some(id) = discard_id {
                self.discard_conflict_block(id);
            }

            self.apply_alt_drag_update(ctx, editor_id, output.alt_drag);
            if output.response.clicked() && output.alt_drag.is_none() && self.vertical_cursor.is_some()
            {
                self.vertical_cursor = None;
                self.append_log("[SYSTEM] Vertical edit mode deactivated.");
            }
            self.render_vertical_cursors(ui, &output);

            // Intercept text changes to trigger synchronous paired environment updating.
            if output.changed || autocomplete_handled {
                self.frame_was_edit = true;
                if let Some((_, head)) = output.cursor_range
                    && let Some((cs, ce, new_name)) = self.editor.get_sync_env_edits(head)
                {
                    let old_len = ce - cs;
                    let new_len = new_name.chars().count();
                    self.editor.replace_char_range(cs, ce, &new_name, true);
                    if ce <= head {
                        let diff = new_len as isize - old_len as isize;
                        let new_head = (head as isize + diff).max(0) as usize;
                        self.editor.set_cursor(new_head, new_head, false);
                    } else {
                        self.editor.set_cursor(head, head, false);
                    }
                }
            }

            {
                let _g = crate::perf_scope!("editor.overlays");
                self.render_highlight_matches(ui, &output);
                self.render_bracket_matches(ui, &output);
                self.render_editor_intelligence_overlays(ui, &output);
            }
            {
                let _g = crate::perf_scope!("editor.autocomplete");
                self.update_autocomplete_state(&output, autocomplete_handled);
                self.draw_autocomplete_popup(ui, &output);
            }

            if self.apply_pending_jump(ctx, editor_id) {
                ctx.request_repaint();
            }
        });
    }
}
