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

    pub fn render_central_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let editor_id = egui::Id::new("latex_editor");

            self.handle_vertical_edit_input(ctx, editor_id);

            let (autocomplete_handled, local_jump_request) = {
                let _g = crate::perf_scope!("editor.autocomplete");
                self.intercept_autocomplete_navigation(ui, editor_id)
            };
            if local_jump_request.is_some() {
                self.jump_request = local_jump_request;
            }
            if let Some((start, end)) = self.jump_request.take() {
                self.editor.set_cursor(start, end, false);
                self.editor.pending_scroll_char = Some((start, Some(egui::Align::Center)));
                ctx.memory_mut(|m| m.request_focus(editor_id));
            }

            let active_theme = self.config.ui.active_theme();
            let syntax_theme = active_theme.syntax.clone();
            let gutter_color = parse_hex(&active_theme.ui.gutter_text);
            let editor_selection_bg = parse_hex(&active_theme.ui.editor_selection_bg);
            let cursor_color = parse_hex(&active_theme.ui.cursor);
            let font_size = self.config.editor.font_size;
            let dark_mode = self.config.ui.dark_mode;
            let label_cmds = self.config.editor.label_cmds.clone();
            let hide_caret = self.vertical_cursor.is_some();

            let output = self.editor.show(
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
            );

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

            if let Some((start, end)) = self.jump_request.take() {
                self.editor.set_cursor(start, end, false);
                self.editor.pending_scroll_char = Some((start, Some(egui::Align::Center)));
                ctx.memory_mut(|m| m.request_focus(editor_id));
                ctx.request_repaint();
            }
        });
    }
}
