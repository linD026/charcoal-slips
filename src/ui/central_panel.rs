use crate::config::{SyntaxTheme, parse_hex};
use crate::monitor::{MonitoredResource, ResourceCategory, ResourceMetrics};
use crate::syntax_highlights::highlight_latex;
use crate::CCslipsApp;
use eframe::egui;
use std::sync::Arc;

/// Caches the most recent [`egui::Galley`] produced for the LaTeX editor so idle frames
/// and `TextEdit`'s pre-input layout pass reuse `Arc<Galley>` without re-lexing or shaping.
#[derive(Default)]
pub struct EditorGalleyCache {
    galley: Option<Arc<egui::Galley>>,
    wrap_width_bits: u32,
    font_size_bits: u32,
    dark_mode: bool,
    syntax_theme: Option<SyntaxTheme>,
    label_cmds: Vec<String>,
}

impl EditorGalleyCache {
    /// Returns a cached `Arc<Galley>` when text and style inputs match, or lays out once and caches it.
    fn get_or_layout(
        &mut self,
        ui: &egui::Ui,
        text: &str,
        wrap_width: f32,
        font_size: f32,
        dark_mode: bool,
        syntax_theme: &SyntaxTheme,
        label_cmds: &[String],
    ) -> Arc<egui::Galley> {
        let wrap_bits = wrap_width.to_bits();
        let font_bits = font_size.to_bits();

        if let Some(cached) = &self.galley
            && self.wrap_width_bits == wrap_bits
            && self.font_size_bits == font_bits
            && self.dark_mode == dark_mode
            && self.syntax_theme.as_ref() == Some(syntax_theme)
            && self.label_cmds == label_cmds
            && cached.job.text == text
        {
            return Arc::clone(cached);
        }

        let mut layout_job = {
            let _g_lex = crate::perf_scope!("editor.highlight_lex");
            highlight_latex(text, font_size, syntax_theme, label_cmds)
        };
        layout_job.wrap.max_width = wrap_width;
        let galley = {
            let _g_layout = crate::perf_scope!("editor.font_layout");
            ui.fonts(|f| f.layout_job(layout_job))
        };

        self.galley = Some(Arc::clone(&galley));
        self.wrap_width_bits = wrap_bits;
        self.font_size_bits = font_bits;
        self.dark_mode = dark_mode;
        self.syntax_theme = Some(syntax_theme.clone());
        if self.label_cmds != label_cmds {
            self.label_cmds = label_cmds.to_vec();
        }
        galley
    }
}

impl MonitoredResource for EditorGalleyCache {
    fn resource_name(&self) -> &str {
        "Editor Galley Cache"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Buffers
    }

    fn metrics(&self) -> ResourceMetrics {
        let (rows, bytes) = match &self.galley {
            Some(g) => (
                g.rows.len(),
                g.job.text.len()
                    + g.job.sections.len() * std::mem::size_of::<egui::text::LayoutSection>()
                    + g.rows.len() * std::mem::size_of::<egui::epaint::text::Row>(),
            ),
            None => (0, 0),
        };
        ResourceMetrics {
            item_count: rows,
            item_label: "rows",
            bytes,
            detail: None,
        }
    }

    fn clear_resource(&mut self) {
        self.galley = None;
    }
}

// ==========================================
// ENVIRONMENT SYNCHRONIZATION ENGINE
// ==========================================
// Finds the structurally matching \end or \begin tag, and returns a replacement action if they diverge
fn get_sync_env_edits(
    text: &str,
    cursor_byte_idx: usize,
) -> Option<(std::ops::Range<usize>, String)> {
    let max_lookback = cursor_byte_idx.saturating_sub(100);
    let mut brace_start = None;
    for (i, c) in text[max_lookback..cursor_byte_idx].char_indices().rev() {
        if c == '{' {
            brace_start = Some(max_lookback + i);
            break;
        }
        if c == '}' || c == '\n' {
            return None;
        }
    }
    let brace_start = brace_start?;

    let max_lookforward = (cursor_byte_idx + 100).min(text.len());
    let mut brace_end = None;
    for (i, c) in text[cursor_byte_idx..max_lookforward].char_indices() {
        if c == '}' {
            brace_end = Some(cursor_byte_idx + i);
            break;
        }
        if c == '{' || c == '\n' {
            return None;
        }
    }
    let brace_end = brace_end?;

    let before_brace = &text[..brace_start];
    let is_begin = if before_brace.ends_with("\\begin") {
        true
    } else if before_brace.ends_with("\\end") {
        false
    } else {
        return None;
    };

    let current_env_name = text[brace_start + 1..brace_end].to_string();

    if is_begin {
        // Structurally search forwards for matching \end
        let mut depth = 1;
        let mut search_idx = brace_end + 1;
        while search_idx < text.len() {
            let next_begin = text[search_idx..].find("\\begin{").map(|i| search_idx + i);
            let next_end = text[search_idx..].find("\\end{").map(|i| search_idx + i);

            match (next_begin, next_end) {
                (Some(b), Some(e)) => {
                    if b < e {
                        depth += 1;
                        search_idx = b + 7;
                    } else {
                        depth -= 1;
                        if depth == 0 {
                            if let Some(end_brace_offset) = text[e + 5..].find('}') {
                                let match_start = e + 5;
                                let match_end = match_start + end_brace_offset;
                                if &text[match_start..match_end] != current_env_name {
                                    return Some((match_start..match_end, current_env_name));
                                }
                            }
                            return None;
                        }
                        search_idx = e + 5;
                    }
                }
                (Some(b), None) => {
                    depth += 1;
                    search_idx = b + 7;
                }
                (None, Some(e)) => {
                    depth -= 1;
                    if depth == 0 {
                        if let Some(end_brace_offset) = text[e + 5..].find('}') {
                            let match_start = e + 5;
                            let match_end = match_start + end_brace_offset;
                            if &text[match_start..match_end] != current_env_name {
                                return Some((match_start..match_end, current_env_name));
                            }
                        }
                        return None;
                    }
                    search_idx = e + 5;
                }
                (None, None) => break,
            }
        }
    } else {
        // Structurally search backwards for matching \begin
        let mut depth = 1;
        let mut search_idx = before_brace.rfind("\\end").unwrap_or(0);
        while search_idx > 0 {
            let prev_begin = text[..search_idx].rfind("\\begin{");
            let prev_end = text[..search_idx].rfind("\\end{");

            match (prev_begin, prev_end) {
                (Some(b), Some(e)) => {
                    if e > b {
                        depth += 1;
                        search_idx = e;
                    } else {
                        depth -= 1;
                        if depth == 0 {
                            if let Some(end_brace_offset) = text[b + 7..].find('}') {
                                let match_start = b + 7;
                                let match_end = match_start + end_brace_offset;
                                if &text[match_start..match_end] != current_env_name {
                                    return Some((match_start..match_end, current_env_name));
                                }
                            }
                            return None;
                        }
                        search_idx = b;
                    }
                }
                (Some(b), None) => {
                    depth -= 1;
                    if depth == 0 {
                        if let Some(end_brace_offset) = text[b + 7..].find('}') {
                            let match_start = b + 7;
                            let match_end = match_start + end_brace_offset;
                            if &text[match_start..match_end] != current_env_name {
                                return Some((match_start..match_end, current_env_name));
                            }
                        }
                        return None;
                    }
                    search_idx = b;
                }
                (None, Some(e)) => {
                    depth += 1;
                    search_idx = e;
                }
                (None, None) => break,
            }
        }
    }
    None
}

// ==========================================
// BRACKET PAIR MATCHING (O(1) ASCII FAST PATH)
// ==========================================
fn find_matching_brackets(text: &str, cursor_idx: usize) -> Option<(usize, usize)> {
    if text.is_empty() {
        return None;
    }

    if text.is_ascii() {
        let bytes = text.as_bytes();
        let check_ascii_at = |idx: usize| -> Option<(usize, usize)> {
            let b = *bytes.get(idx)?;
            let (open, close, forward) = match b {
                b'(' => (b'(', b')', true),
                b'[' => (b'[', b']', true),
                b'{' => (b'{', b'}', true),
                b')' => (b'(', b')', false),
                b']' => (b'[', b']', false),
                b'}' => (b'{', b'}', false),
                _ => return None,
            };
            let mut depth = 1usize;
            if forward {
                for (offset, &ch) in bytes[idx + 1..].iter().enumerate() {
                    if ch == open {
                        depth += 1;
                    } else if ch == close {
                        depth -= 1;
                        if depth == 0 {
                            return Some((idx, idx + 1 + offset));
                        }
                    }
                }
            } else {
                for (rev_offset, &ch) in bytes[..idx].iter().rev().enumerate() {
                    if ch == close {
                        depth += 1;
                    } else if ch == open {
                        depth -= 1;
                        if depth == 0 {
                            return Some((idx - 1 - rev_offset, idx));
                        }
                    }
                }
            }
            None
        };

        return check_ascii_at(cursor_idx)
            .or_else(|| cursor_idx.checked_sub(1).and_then(check_ascii_at));
    }

    let pairs = [('(', ')'), ('[', ']'), ('{', '}')];
    let prev_target = cursor_idx.checked_sub(1);
    let mut prev_pos: Option<(usize, usize, char)> = None;
    let mut curr_pos: Option<(usize, usize, char)> = None;

    for (ci, (bi, ch)) in text.char_indices().enumerate() {
        if prev_target == Some(ci) {
            prev_pos = Some((ci, bi, ch));
        }
        if ci == cursor_idx {
            curr_pos = Some((ci, bi, ch));
            break;
        }
    }

    let check_resolved = |(target_char_idx, target_byte, c): (usize, usize, char)| -> Option<(usize, usize)> {
        for &(open, close) in &pairs {
            if c == open {
                let mut depth = 1usize;
                for (offset, ch) in text[target_byte + c.len_utf8()..].chars().enumerate() {
                    if ch == open {
                        depth += 1;
                    } else if ch == close {
                        depth -= 1;
                        if depth == 0 {
                            return Some((target_char_idx, target_char_idx + 1 + offset));
                        }
                    }
                }
            } else if c == close {
                let mut depth = 1usize;
                for (rev_offset, ch) in text[..target_byte].chars().rev().enumerate() {
                    if ch == close {
                        depth += 1;
                    } else if ch == open {
                        depth -= 1;
                        if depth == 0 {
                            return Some((target_char_idx - 1 - rev_offset, target_char_idx));
                        }
                    }
                }
            }
        }
        None
    };

    curr_pos
        .and_then(check_resolved)
        .or_else(|| prev_pos.and_then(check_resolved))
}

impl CCslipsApp {
    pub fn render_editor_with_gutters(
        &mut self,
        ui: &mut egui::Ui,
        editor_id: egui::Id,
    ) -> egui::text_edit::TextEditOutput {
        let font = egui::FontId::monospace(self.config.editor.font_size);
        let font_size = self.config.editor.font_size;

        let active_theme = self.config.ui.active_theme();
        let syntax_theme = active_theme.syntax.clone();
        let gutter_color = parse_hex(&active_theme.ui.gutter_text);
        let editor_selection_bg = parse_hex(&active_theme.ui.editor_selection_bg);
        let dark_mode = self.config.ui.dark_mode;

        let label_cmds = self.config.editor.label_cmds.clone();

        if self.vertical_cursor.is_some() {
            ui.visuals_mut().selection.bg_fill = egui::Color32::TRANSPARENT;
            ui.visuals_mut().text_cursor.color = egui::Color32::TRANSPARENT;
        } else {
            ui.visuals_mut().selection.bg_fill = editor_selection_bg;
        }
        ui.visuals_mut().selection.stroke.color = egui::Color32::TRANSPARENT;

        let galley_cache = &mut self.editor_galley_cache;
        let mut layouter = move |ui: &egui::Ui, string: &str, wrap_width: f32| {
            galley_cache.get_or_layout(
                ui,
                string,
                wrap_width,
                font_size,
                dark_mode,
                &syntax_theme,
                &label_cmds,
            )
        };

        let mut window_just_focused = false;
        ui.input(|i| {
            for e in &i.events {
                if let egui::Event::WindowFocused(true) = e {
                    window_just_focused = true;
                }
            }
        });

        ui.input_mut(|i| {
            i.events.retain(|e| {
                if let egui::Event::Text(text) = e {
                    if text == "\t" && (i.modifiers.alt || window_just_focused) {
                        return false;
                    }
                }
                if let egui::Event::Key {
                    key: egui::Key::Tab,
                    ..
                } = e
                {
                    if i.modifiers.alt || window_just_focused {
                        return false;
                    }
                }
                true
            });
        });

        let gutter_width = {
            let _g = crate::perf_scope!("editor.gutter_count");
            let total_lines = self.editor_text.as_bytes().iter().filter(|&&b| b == b'\n').count() + 1;
            ui.fonts(|f| {
                f.layout_no_wrap(
                    total_lines.to_string(),
                    font.clone(),
                    ui.visuals().text_color(),
                )
            })
            .rect
            .width()
                + 15.0
        };

        let output = ui
            .horizontal_top(|ui| {
                ui.add_space(gutter_width);
                let _g = crate::perf_scope!("editor.text_edit_ui");
                egui::TextEdit::multiline(&mut self.editor_text)
                    .id(editor_id)
                    .font(font.clone())
                    .code_editor()
                    .desired_width(f32::INFINITY)
                    .frame(false)
                    .margin(egui::vec2(0.0, 0.0))
                    .layouter(&mut layouter)
                    .show(ui)
            })
            .inner;

        let padding_height = font_size * 1.5 * 40.0;
        ui.add_space(padding_height);

        let painter = ui.painter();
        let galley = &output.galley;

        {
            let _g_gutter = crate::perf_scope!("editor.gutter_paint");
            let mut current_logical_line = 1;
            let mut is_start_of_line = true;

            for row in &galley.rows {
                if is_start_of_line {
                    let pos = egui::pos2(
                        output.galley_pos.x - 10.0,
                        output.galley_pos.y + row.rect.min.y,
                    );
                    painter.text(
                        pos,
                        egui::Align2::RIGHT_TOP,
                        current_logical_line.to_string(),
                        font.clone(),
                        gutter_color,
                    );
                    current_logical_line += 1;
                }
                is_start_of_line = row.ends_with_newline;
            }

            if self.editor_text.ends_with('\n') {
                let pos = egui::pos2(
                    output.galley_pos.x - 10.0,
                    output.galley_pos.y + galley.mesh_bounds.max.y,
                );
                painter.text(
                    pos,
                    egui::Align2::RIGHT_TOP,
                    current_logical_line.to_string(),
                    font,
                    gutter_color,
                );
            }
        }

        if let Some(vc) = &self.vertical_cursor {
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
                for line_idx in start_l..=end_l {
                    let line_str = self.editor_text.split('\n').nth(line_idx).unwrap_or("");
                    let actual_col = line_str.chars().count().min(vc.col);
                    let abs_index = self.line_col_to_char_index(line_idx, actual_col);
                    let ccursor = egui::text::CCursor::new(abs_index);
                    let cursor_pos = galley.pos_from_ccursor(ccursor);
                    let rect = cursor_pos.translate(output.galley_pos.to_vec2());
                    painter
                        .line_segment([rect.min, rect.max], egui::Stroke::new(2.0, cursor_color));
                }
            }

            if self.scroll_to_vc {
                let active_line_str = self
                    .editor_text
                    .split('\n')
                    .nth(vc.active_line)
                    .unwrap_or("");
                let active_actual_col = active_line_str.chars().count().min(vc.col);
                let active_abs_idx = self.line_col_to_char_index(vc.active_line, active_actual_col);
                let ccursor = egui::text::CCursor::new(active_abs_idx);
                let cursor_pos = galley.pos_from_ccursor(ccursor);
                let rect = cursor_pos.translate(output.galley_pos.to_vec2());
                ui.scroll_to_rect(rect, None);
                self.scroll_to_vc = false;
            }
        }

        output
    }

    pub fn render_highlight_matches(
        &mut self,
        ui: &mut egui::Ui,
        output: &egui::text_edit::TextEditOutput,
    ) {
        if output.response.changed() && self.search_state.is_active {
            self.perform_search(false, false);
        }

        if self.search_state.is_active && !self.search_state.find_query.is_empty() {
            let current_file_path = self.current_file.clone().unwrap_or_default();
            let painter = ui.painter();

            let theme = self.config.ui.active_theme();
            let c_match = parse_hex(&theme.search.match_bg);
            let c_current = parse_hex(&theme.search.current_match_bg);

            for (i, match_item) in self.search_state.matches.iter().enumerate() {
                if match_item.file == current_file_path {
                    let is_current = i == self.search_state.current_match_idx;
                    let color = if is_current { c_current } else { c_match };
                    let start_pos = output
                        .galley
                        .pos_from_ccursor(egui::text::CCursor::new(match_item.start));
                    let end_pos = output
                        .galley
                        .pos_from_ccursor(egui::text::CCursor::new(match_item.end));
                    let rect = egui::Rect::from_min_max(
                        output.galley_pos + start_pos.min.to_vec2(),
                        output.galley_pos + end_pos.max.to_vec2(),
                    );
                    painter.rect_filled(rect, 2.0, color);
                }
            }
        }
    }

    pub fn render_bracket_matches(
        &mut self,
        ui: &mut egui::Ui,
        output: &egui::text_edit::TextEditOutput,
        editor_id: egui::Id,
    ) {
        if let Some(state) = egui::TextEdit::load_state(ui.ctx(), editor_id) {
            if let Some(range) = state.cursor.char_range() {
                if range.primary.index == range.secondary.index {
                    if let Some((m1, m2)) =
                        find_matching_brackets(&self.editor_text, range.primary.index)
                    {
                        let bracket_color = parse_hex(&self.config.ui.active_theme().syntax.bracket);

                        let start1 = output.galley.pos_from_ccursor(egui::text::CCursor::new(m1));
                        let end1 = output
                            .galley
                            .pos_from_ccursor(egui::text::CCursor::new(m1 + 1));
                        let start2 = output.galley.pos_from_ccursor(egui::text::CCursor::new(m2));
                        let end2 = output
                            .galley
                            .pos_from_ccursor(egui::text::CCursor::new(m2 + 1));

                        let get_rect = |start: egui::Rect, end: egui::Rect| {
                            let mut width = end.min.x - start.min.x;
                            if end.min.y > start.min.y || width <= 0.0 {
                                width = (start.max.y - start.min.y) * 0.6;
                            }
                            egui::Rect::from_min_max(
                                output.galley_pos + start.min.to_vec2(),
                                output.galley_pos
                                    + egui::pos2(start.min.x + width, start.max.y).to_vec2(),
                            )
                            .expand(1.5)
                        };

                        let rect1 = get_rect(start1, end1);
                        let rect2 = get_rect(start2, end2);

                        let bg_color = egui::Color32::from_rgba_unmultiplied(
                            bracket_color.r(),
                            bracket_color.g(),
                            bracket_color.b(),
                            40,
                        );

                        ui.painter().rect(
                            rect1,
                            2.0,
                            bg_color,
                            egui::Stroke::new(1.0, bracket_color),
                        );
                        ui.painter().rect(
                            rect2,
                            2.0,
                            bg_color,
                            egui::Stroke::new(1.0, bracket_color),
                        );
                    }
                }
            }
        }
    }

    pub fn render_central_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let editor_id = egui::Id::new("latex_editor");

            self.handle_vertical_edit_input(ctx, editor_id);

            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let (autocomplete_handled, local_jump_request) = {
                        let _g = crate::perf_scope!("editor.autocomplete");
                        self.intercept_autocomplete_navigation(ui, editor_id)
                    };
                    if local_jump_request.is_some() {
                        self.jump_request = local_jump_request;
                    }

                    let output = self.render_editor_with_gutters(ui, editor_id);

                    // Intercept text changes to trigger synchronous paired environment updating
                    if output.response.changed() || autocomplete_handled {
                        self.frame_was_edit = true;
                        if let Some(cursor_range) = output.cursor_range {
                            let c_idx = cursor_range.primary.ccursor.index;
                            let byte_idx = self
                                .editor_text
                                .char_indices()
                                .nth(c_idx)
                                .map(|(i, _)| i)
                                .unwrap_or(self.editor_text.len());

                            if let Some((replace_range, new_name)) =
                                get_sync_env_edits(&self.editor_text, byte_idx)
                            {
                                let old_len = replace_range.len();
                                let new_len = new_name.len();
                                self.editor_text
                                    .replace_range(replace_range.clone(), &new_name);

                                // If the replacement shifted the string BEFORE the cursor, we must update the cursor location
                                if replace_range.end <= byte_idx {
                                    let diff = new_len as isize - old_len as isize;
                                    let new_byte_idx = (byte_idx as isize + diff).max(0) as usize;
                                    let new_char_pos =
                                        self.editor_text[..new_byte_idx].chars().count();

                                    if let Some(mut state) =
                                        egui::TextEdit::load_state(ui.ctx(), editor_id)
                                    {
                                        let ccursor = egui::text::CCursor::new(new_char_pos);
                                        state.cursor.set_char_range(Some(
                                            egui::text::CCursorRange::one(ccursor),
                                        ));
                                        egui::TextEdit::store_state(ui.ctx(), editor_id, state);
                                    }
                                }
                            }
                        }
                    }

                    {
                        let _g = crate::perf_scope!("editor.overlays");
                        self.render_highlight_matches(ui, &output);
                        self.render_bracket_matches(ui, &output, editor_id);
                        self.render_editor_intelligence_overlays(ui, &output);
                    }
                    {
                        let _g = crate::perf_scope!("editor.autocomplete");
                        self.update_autocomplete_state(&output, autocomplete_handled);
                        self.draw_autocomplete_popup(ui, &output);
                    }

                    if let Some((start, end)) = self.jump_request.take() {
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), editor_id) {
                            let ccursor_start = egui::text::CCursor::new(start);
                            let ccursor_end = egui::text::CCursor::new(end);
                            state
                                .cursor
                                .set_char_range(Some(egui::text::CCursorRange::two(
                                    ccursor_start,
                                    ccursor_end,
                                )));
                            egui::TextEdit::store_state(ui.ctx(), editor_id, state);
                            output.response.request_focus();

                            let pos = output.galley.pos_from_ccursor(ccursor_start);
                            let rect = pos.translate(output.galley_pos.to_vec2());
                            ui.scroll_to_rect(rect, Some(egui::Align::Center));
                        }
                    }
                });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{EditorGalleyCache, find_matching_brackets};
    use crate::config::CCslipsConfig;
    use eframe::egui;
    use std::sync::Arc;

    #[test]
    fn matching_brackets_supports_ascii_and_unicode_paths() {
        let ascii = "\\cite{a(b)c}";
        assert_eq!(find_matching_brackets(ascii, 5), Some((5, 11)));
        assert_eq!(find_matching_brackets(ascii, 12), Some((5, 11)));
        assert_eq!(find_matching_brackets(ascii, 2), None);

        let unicode = "α{β(γ)δ}";
        assert_eq!(find_matching_brackets(unicode, 1), Some((1, 7)));
        assert_eq!(find_matching_brackets(unicode, 8), Some((1, 7)));
    }

    #[test]
    fn editor_galley_cache_reuses_arc_until_inputs_change() {
        let ctx = egui::Context::default();
        let cfg = CCslipsConfig::default();
        let theme = cfg.ui.active_theme().syntax.clone();
        let cmds = vec!["\\cite".to_string()];
        let mut cache = EditorGalleyCache::default();

        let mut g1: Option<Arc<egui::Galley>> = None;
        let mut g2: Option<Arc<egui::Galley>> = None;
        let mut g3: Option<Arc<egui::Galley>> = None;

        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let a = cache.get_or_layout(ui, "\\section{Hi}", 400.0, 12.0, true, &theme, &cmds);
                let b = cache.get_or_layout(ui, "\\section{Hi}", 400.0, 12.0, true, &theme, &cmds);
                let c = cache.get_or_layout(ui, "\\section{Hi!}", 400.0, 12.0, true, &theme, &cmds);
                g1 = Some(a);
                g2 = Some(b);
                g3 = Some(c);
            });
        });

        assert!(Arc::ptr_eq(g1.as_ref().unwrap(), g2.as_ref().unwrap()));
        assert!(!Arc::ptr_eq(g1.as_ref().unwrap(), g3.as_ref().unwrap()));
    }
}
