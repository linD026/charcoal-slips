//! Virtualized, `ropey::Rope`-backed code editor with per-line incremental LaTeX
//! highlighting and `Arc<egui::Galley>` caching.
//!
//! Only visible lines in the viewport (~40 rows) are shaped and painted per frame,
//! and distant galleys (> ±150 lines from the viewport) are evicted automatically.

pub mod input;
pub mod render;
pub mod syntax;
pub mod vertical;

use crate::config::SyntaxTheme;
use crate::monitor::{MonitoredResource, ResourceCategory, ResourceMetrics};
use eframe::egui;
use ropey::Rope;
use std::borrow::Cow;
use std::collections::HashSet;
use std::mem::size_of;
use std::sync::Arc;
use std::time::{Duration, Instant};
use syntax::{LexerState, SyntaxColors, highlight_latex_line};

const GALLEY_KEEP_RADIUS: usize = 150;
const UNDO_COALESCE_WINDOW: Duration = Duration::from_millis(500);
const MAX_UNDO_HISTORY: usize = 256;
const BRACKET_SEARCH_CHAR_LIMIT: usize = 32_768;

#[derive(Clone, Default)]
pub(crate) struct CachedLine {
    pub(crate) start_state: LexerState,
    pub(crate) end_state: LexerState,
    pub(crate) galley: Option<Arc<egui::Galley>>,
    pub(crate) height: f32,
}

#[derive(Clone, Debug)]
struct UndoEntry {
    start_char: usize,
    removed: String,
    inserted: String,
    anchor_before: usize,
    head_before: usize,
    anchor_after: usize,
    head_after: usize,
    timestamp: Instant,
    can_coalesce: bool,
}

/// Column-selection update emitted during an `Alt + drag` gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AltDragUpdate {
    pub anchor_line: usize,
    pub active_line: usize,
    pub col: usize,
    pub stopped: bool,
}

/// Output returned by [`VirtualCodeEditor::show`] for overlays and autocomplete.
pub struct VirtualEditorOutput {
    pub response: egui::Response,
    pub changed: bool,
    pub has_focus: bool,
    pub cursor_range: Option<(usize, usize)>,
    pub hovered_char_idx: Option<usize>,
    pub caret_screen_pos: Option<egui::Pos2>,
    pub line_height: f32,
    pub text_origin: egui::Pos2,
    pub visible_lines: std::ops::RangeInclusive<usize>,
    pub alt_drag: Option<AltDragUpdate>,
}

/// Virtualized LaTeX editor backed by [`ropey::Rope`] and per-line `Arc<egui::Galley>` caches.
pub struct VirtualCodeEditor {
    rope: Rope,
    anchor_char: usize,
    head_char: usize,
    pub(crate) lines: Vec<CachedLine>,
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,

    /// Lazily populated only by explicit on-demand callers (Save, Search, AI, SyncTeX).
    /// Never populated on per-frame typing paths.
    cached_flat_text: Option<String>,
    text_generation: u64,

    /// Style & wrap fingerprint for invalidating per-line `Galley` caches.
    font_size_bits: u32,
    pixels_per_point_bits: u32,
    wrap_width_bits: u32,
    dark_mode: bool,
    syntax_theme: Option<SyntaxTheme>,
    colors: Option<SyntaxColors>,
    label_cmds: Vec<String>,
    pub(crate) row_height: f32,
    pub(crate) line_y_offsets: Vec<f32>,
    pub(crate) offsets_dirty: bool,
    pub(crate) inline_spacers: Vec<(usize, f32)>,

    /// Navigation & viewport state.
    pub scroll_to_cursor: bool,
    pub pending_scroll_char: Option<(usize, Option<egui::Align>)>,
    pub last_caret_screen_pos: Option<egui::Pos2>,
    pub(crate) preferred_x: Option<f32>,
    pub(crate) is_dragging_selection: bool,
    pub(crate) is_alt_dragging: bool,
    /// `(anchor_line, active_line, last_col)` for the active `Alt + drag` gesture.
    pub(crate) alt_drag_state: Option<(usize, usize, usize)>,
    last_gutter_digits: usize,
    last_gutter_font_bits: u32,
    cached_gutter_width: f32,
}

impl Default for VirtualCodeEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualCodeEditor {
    /// Creates an empty virtualized editor buffer.
    pub fn new() -> Self {
        Self {
            rope: Rope::new(),
            anchor_char: 0,
            head_char: 0,
            lines: vec![CachedLine::default()],
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            cached_flat_text: None,
            text_generation: 0,
            font_size_bits: 0,
            pixels_per_point_bits: 0,
            wrap_width_bits: 0,
            dark_mode: true,
            syntax_theme: None,
            colors: None,
            label_cmds: Vec::new(),
            row_height: 16.0,
            line_y_offsets: vec![0.0, 16.0],
            offsets_dirty: true,
            inline_spacers: Vec::new(),
            scroll_to_cursor: false,
            pending_scroll_char: None,
            last_caret_screen_pos: None,
            preferred_x: None,
            is_dragging_selection: false,
            is_alt_dragging: false,
            alt_drag_state: None,
            last_gutter_digits: 0,
            last_gutter_font_bits: 0,
            cached_gutter_width: 30.0,
        }
    }

    // ==========================================
    // BUFFER ACCESSORS (O(1) / O(log N) ROPE)
    // ==========================================

    #[inline]
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    #[inline]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.rope.len_chars() == 0
    }

    #[inline]
    pub fn line_count(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    #[inline]
    pub fn ends_with_newline(&self) -> bool {
        let len = self.rope.len_chars();
        len > 0 && self.rope.char(len - 1) == '\n'
    }

    /// Returns line `line_idx` without any trailing `\r\n` or `\n`.
    pub fn line_str_trimmed(&self, line_idx: usize) -> Cow<'_, str> {
        if line_idx >= self.rope.len_lines() {
            return Cow::Borrowed("");
        }
        let slice = self.rope.line(line_idx);
        match slice.as_str() {
            Some(s) => Cow::Borrowed(s.trim_end_matches(['\r', '\n'])),
            None => {
                let mut owned = slice.to_string();
                while owned.ends_with(['\n', '\r']) {
                    owned.pop();
                }
                Cow::Owned(owned)
            }
        }
    }

    /// Character length of `line_idx` excluding trailing `\r\n` / `\n`.
    pub fn line_len_chars_trimmed(&self, line_idx: usize) -> usize {
        if line_idx >= self.rope.len_lines() {
            return 0;
        }
        let line = self.rope.line(line_idx);
        let mut len = line.len_chars();
        while len > 0 && matches!(line.char(len - 1), '\n' | '\r') {
            len -= 1;
        }
        len
    }

    #[inline]
    pub fn char_to_line(&self, char_idx: usize) -> usize {
        let clamped = char_idx.min(self.rope.len_chars());
        self.rope.char_to_line(clamped)
    }

    #[inline]
    pub fn line_to_char(&self, line_idx: usize) -> usize {
        let clamped = line_idx.min(self.rope.len_lines().saturating_sub(1));
        self.rope.line_to_char(clamped)
    }

    #[inline]
    pub fn line_col_to_char(&self, line_idx: usize, col: usize) -> usize {
        let clamped_line = line_idx.min(self.line_count().saturating_sub(1));
        let line_start = self.line_to_char(clamped_line);
        let line_len = self.line_len_chars_trimmed(clamped_line);
        line_start + col.min(line_len)
    }

    /// Returns a bounded character slice `[start..end]` directly from the rope.
    pub fn slice_chars_string(&self, start: usize, end: usize) -> String {
        let len = self.rope.len_chars();
        let s = start.min(len);
        let e = end.clamp(s, len);
        self.rope.slice(s..e).to_string()
    }

    /// Returns `(line_start_char, text_before_cursor_on_line)` using O(log N) rope slicing.
    pub fn current_line_prefix(&self, char_idx: usize) -> (usize, String) {
        let clamped = char_idx.min(self.rope.len_chars());
        let line_idx = self.rope.char_to_line(clamped);
        let line_start = self.rope.line_to_char(line_idx);
        let text = self.rope.slice(line_start..clamped).to_string();
        (line_start, text)
    }

    /// Materializes a flat `String` snapshot only for on-demand callers (Save, Search, AI, SyncTeX).
    pub fn flat_text(&mut self) -> &str {
        self.cached_flat_text
            .get_or_insert_with(|| self.rope.to_string())
    }

    /// Returns `(anchor_char, head_char)` cursor range.
    #[inline]
    pub fn cursor_range(&self) -> (usize, usize) {
        (self.anchor_char, self.head_char)
    }

    /// Returns sorted `(start_char, end_char)` selection bounds.
    #[inline]
    pub fn selection_bounds(&self) -> (usize, usize) {
        (
            self.anchor_char.min(self.head_char),
            self.anchor_char.max(self.head_char),
        )
    }

    /// Queues a viewport scroll that centers the current cursor line in the middle of the editor.
    pub fn center_on_cursor(&mut self) {
        self.pending_scroll_char = Some((self.head_char, Some(egui::Align::Center)));
    }

    /// Returns a monotonic counter incremented on every buffer edit or file load.
    pub fn text_generation(&self) -> u64 {
        self.text_generation
    }

    /// Scans forward from `char_idx` on the same line to the end of the current identifier/key
    /// token (stopping at `,`, `}`, `]`, `\`, or whitespace).
    pub fn token_end_from(&self, char_idx: usize) -> usize {
        let line_idx = self.char_to_line(char_idx);
        let line_start = self.line_to_char(line_idx);
        let line_end = line_start + self.line_len_chars_trimmed(line_idx);
        let clamped = char_idx.clamp(line_start, line_end);
        let mut pos = clamped;
        for ch in self.rope.slice(clamped..line_end).chars() {
            if ch.is_whitespace() || matches!(ch, ',' | '}' | ']' | '\\' | '{' | '[') {
                break;
            }
            pos += 1;
        }
        pos
    }

    /// Updates cursor/selection clamped to `rope.len_chars()`.
    pub fn set_cursor(&mut self, anchor: usize, head: usize, scroll: bool) {
        let len = self.rope.len_chars();
        self.anchor_char = anchor.min(len);
        self.head_char = head.min(len);
        self.preferred_x = None;
        if scroll {
            self.scroll_to_cursor = true;
        }
    }

    /// Replaces the entire editor contents (file open / reload / replace-all).
    pub fn set_text(&mut self, text: &str) {
        self.rope = Rope::from_str(text);
        self.anchor_char = 0;
        self.head_char = 0;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.cached_flat_text = None;
        self.text_generation = self.text_generation.wrapping_add(1);
        self.preferred_x = None;
        let count = self.line_count();
        self.lines = vec![
            CachedLine {
                height: self.row_height,
                ..CachedLine::default()
            };
            count
        ];
        self.offsets_dirty = true;
        self.propagate_states_from(0);
    }

    /// Clears the editor buffer and all undo/galley caches.
    pub fn clear(&mut self) {
        self.set_text("");
    }

    /// Replaces `[start_char..end_char]` with `replacement`, incrementally updating `lines`
    /// and propagating lexer states without shaping off-screen lines.
    pub fn replace_char_range(
        &mut self,
        start_char: usize,
        end_char: usize,
        replacement: &str,
        record_undo: bool,
    ) {
        let len = self.rope.len_chars();
        let s = start_char.min(len);
        let e = end_char.clamp(s, len);
        let removed = if s < e {
            self.rope.slice(s..e).to_string()
        } else {
            String::new()
        };

        if removed == replacement {
            return;
        }

        let anchor_before = self.anchor_char;
        let head_before = self.head_char;
        let inserted_chars = replacement.chars().count();
        let new_cursor = s + inserted_chars;

        self.apply_rope_splice(s, e, replacement);
        self.anchor_char = new_cursor;
        self.head_char = new_cursor;
        self.preferred_x = None;
        self.scroll_to_cursor = true;

        if record_undo {
            self.redo_stack.clear();
            let now = Instant::now();
            let single_insert = removed.is_empty()
                && inserted_chars == 1
                && !replacement.chars().any(char::is_whitespace);

            let coalesced = if single_insert
                && let Some(top) = self.undo_stack.last_mut()
                && top.can_coalesce
                && top.start_char + top.inserted.chars().count() == s
                && now.duration_since(top.timestamp) <= UNDO_COALESCE_WINDOW
            {
                top.inserted.push_str(replacement);
                top.anchor_after = new_cursor;
                top.head_after = new_cursor;
                top.timestamp = now;
                true
            } else {
                false
            };

            if !coalesced {
                if self.undo_stack.len() >= MAX_UNDO_HISTORY {
                    self.undo_stack.remove(0);
                }
                self.undo_stack.push(UndoEntry {
                    start_char: s,
                    removed,
                    inserted: replacement.to_string(),
                    anchor_before,
                    head_before,
                    anchor_after: new_cursor,
                    head_after: new_cursor,
                    timestamp: now,
                    can_coalesce: single_insert,
                });
            }
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undo_stack.pop() else {
            return false;
        };
        let end_char = entry.start_char + entry.inserted.chars().count();
        self.apply_rope_splice(entry.start_char, end_char, &entry.removed);
        self.anchor_char = entry.anchor_before.min(self.rope.len_chars());
        self.head_char = entry.head_before.min(self.rope.len_chars());
        self.preferred_x = None;
        self.scroll_to_cursor = true;
        self.redo_stack.push(entry);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.redo_stack.pop() else {
            return false;
        };
        let end_char = entry.start_char + entry.removed.chars().count();
        self.apply_rope_splice(entry.start_char, end_char, &entry.inserted);
        self.anchor_char = entry.anchor_after.min(self.rope.len_chars());
        self.head_char = entry.head_after.min(self.rope.len_chars());
        self.preferred_x = None;
        self.scroll_to_cursor = true;
        self.undo_stack.push(entry);
        true
    }

    fn apply_rope_splice(&mut self, start_char: usize, end_char: usize, replacement: &str) {
        let start_line = self.rope.char_to_line(start_char);
        let old_end_line = self.rope.char_to_line(end_char);

        if start_char < end_char {
            self.rope.remove(start_char..end_char);
        }
        if !replacement.is_empty() {
            self.rope.insert(start_char, replacement);
        }
        self.cached_flat_text = None;
        self.text_generation = self.text_generation.wrapping_add(1);

        let new_total_lines = self.line_count();
        let old_total_lines = self.lines.len();
        let removed_lines = old_end_line.saturating_sub(start_line);
        let added_lines = (new_total_lines + removed_lines).saturating_sub(old_total_lines);

        let splice_end = (start_line + 1 + removed_lines).min(self.lines.len());
        let replace_count = 1 + added_lines;
        let carry_state = self
            .lines
            .get(start_line)
            .map(|l| l.start_state)
            .unwrap_or_default();

        self.lines.splice(
            start_line..splice_end,
            std::iter::repeat_with(|| CachedLine {
                start_state: carry_state,
                end_state: carry_state,
                galley: None,
                height: self.row_height,
            })
            .take(replace_count),
        );

        // Keep exact alignment if splice edge cases occurred (e.g. empty rope -> 1 line).
        let rh = self.row_height;
        self.lines.resize_with(new_total_lines, || CachedLine {
            height: rh,
            ..CachedLine::default()
        });
        self.offsets_dirty = true;
        self.propagate_states_from(start_line);
    }

    /// Propagates `start_state` / `end_state` down `self.lines` starting at `start_line`,
    /// clearing `galley = None` on dirty lines WITHOUT shaping off-screen lines.
    fn propagate_states_from(&mut self, start_line: usize) {
        if self.lines.is_empty() {
            return;
        }
        let Some(colors) = self.colors else {
            // Theme not yet initialized; `sync_style` will lex on demand when visible.
            let start = start_line.min(self.lines.len());
            for line in &mut self.lines[start..] {
                line.galley = None;
            }
            return;
        };
        let label_set: HashSet<&str> = self.label_cmds.iter().map(String::as_str).collect();
        let font_size = f32::from_bits(self.font_size_bits).max(8.0);
        let wrap_width = f32::from_bits(self.wrap_width_bits).max(80.0);

        let mut cur_state = if start_line == 0 {
            LexerState::Normal
        } else {
            self.lines[start_line - 1].end_state
        };

        for idx in start_line..self.lines.len() {
            let prev_start = self.lines[idx].start_state;
            let prev_end = self.lines[idx].end_state;

            if idx > start_line && prev_start == cur_state && self.lines[idx].galley.is_some() {
                // Lexer state converged; downstream lines remain valid.
                break;
            }

            let line_str = self.line_str_trimmed(idx);
            let (_, new_end) = highlight_latex_line(
                &line_str, cur_state, font_size, wrap_width, &colors, &label_set,
            );
            self.lines[idx].start_state = cur_state;
            self.lines[idx].end_state = new_end;
            self.lines[idx].galley = None;
            cur_state = new_end;

            if idx > start_line && prev_start == self.lines[idx].start_state && prev_end == new_end
            {
                break;
            }
        }
    }

    pub(crate) fn sync_style(
        &mut self,
        font_size: f32,
        pixels_per_point: f32,
        wrap_width: f32,
        row_height: f32,
        dark_mode: bool,
        syntax_theme: &SyntaxTheme,
        label_cmds: &[String],
    ) {
        let had_prior_layout = self.wrap_width_bits != 0;
        let font_bits = font_size.to_bits();
        let ppp_bits = pixels_per_point.to_bits();
        let wrap_bits = wrap_width.to_bits();
        let lex_changed =
            self.syntax_theme.as_ref() != Some(syntax_theme) || self.label_cmds != label_cmds;
        let layout_changed = self.font_size_bits != font_bits
            || self.pixels_per_point_bits != ppp_bits
            || self.wrap_width_bits != wrap_bits
            || self.dark_mode != dark_mode;

        self.row_height = row_height;
        if lex_changed || layout_changed {
            self.font_size_bits = font_bits;
            self.pixels_per_point_bits = ppp_bits;
            self.wrap_width_bits = wrap_bits;
            self.dark_mode = dark_mode;
            self.syntax_theme = Some(syntax_theme.clone());
            self.colors = Some(SyntaxColors::from_theme(syntax_theme));
            self.label_cmds = label_cmds.to_vec();
            self.last_gutter_digits = 0;
            for line in &mut self.lines {
                line.galley = None;
                line.height = row_height;
            }
            self.offsets_dirty = true;
            if lex_changed {
                self.propagate_states_from(0);
            }
            if had_prior_layout && layout_changed && self.pending_scroll_char.is_none() {
                self.center_on_cursor();
            }
        }
    }

    /// Updates vertical spacers inserted immediately below specific lines (e.g. inline diff boxes).
    pub fn set_inline_spacers(&mut self, spacers: Vec<(usize, f32)>) {
        if self.inline_spacers != spacers {
            self.inline_spacers = spacers;
            self.offsets_dirty = true;
        }
    }

    pub(crate) fn ensure_offsets(&mut self) {
        if !self.offsets_dirty && self.line_y_offsets.len() == self.lines.len() + 1 {
            return;
        }
        self.line_y_offsets.clear();
        self.line_y_offsets.reserve(self.lines.len() + 1);
        let mut acc = 0.0f32;
        self.line_y_offsets.push(0.0);
        for (idx, line) in self.lines.iter().enumerate() {
            let h = if line.height > 0.0 {
                line.height
            } else {
                self.row_height
            };
            acc += h;
            if !self.inline_spacers.is_empty() {
                for &(anchor_line, extra_h) in &self.inline_spacers {
                    if anchor_line == idx {
                        acc += extra_h;
                    }
                }
            }
            self.line_y_offsets.push(acc);
        }
        self.offsets_dirty = false;
    }

    pub(crate) fn ensure_line_galley(
        &mut self,
        ui: &egui::Ui,
        line_idx: usize,
    ) -> Arc<egui::Galley> {
        if let Some(g) = &self.lines[line_idx].galley {
            return Arc::clone(g);
        }

        let font_size = f32::from_bits(self.font_size_bits).max(8.0);
        let wrap_width = f32::from_bits(self.wrap_width_bits).max(80.0);
        let colors = self
            .colors
            .expect("sync_style must run before ensure_line_galley");
        let label_set: HashSet<&str> = self.label_cmds.iter().map(String::as_str).collect();
        let start_state = if line_idx == 0 {
            LexerState::Normal
        } else {
            self.lines[line_idx - 1].end_state
        };

        let line_str = self.line_str_trimmed(line_idx);
        let (job, end_state) = {
            let _g_lex = crate::perf_scope!("editor.highlight_lex");
            highlight_latex_line(
                &line_str,
                start_state,
                font_size,
                wrap_width,
                &colors,
                &label_set,
            )
        };
        let galley = {
            let _g_layout = crate::perf_scope!("editor.font_layout");
            ui.fonts(|f| f.layout_job(job))
        };

        let new_h = galley.rect.height().max(self.row_height);
        if (self.lines[line_idx].height - new_h).abs() > 0.5 {
            self.lines[line_idx].height = new_h;
            self.offsets_dirty = true;
        }
        self.lines[line_idx].start_state = start_state;
        self.lines[line_idx].end_state = end_state;
        self.lines[line_idx].galley = Some(Arc::clone(&galley));
        galley
    }

    /// Drops `Arc<Galley>` caches beyond `±GALLEY_KEEP_RADIUS` lines from the viewport.
    pub(crate) fn evict_distant_galleys(&mut self, first_visible: usize, last_visible: usize) {
        let keep_start = first_visible.saturating_sub(GALLEY_KEEP_RADIUS);
        let keep_end = (last_visible + GALLEY_KEEP_RADIUS).min(self.lines.len());
        for line in &mut self.lines[..keep_start] {
            line.galley = None;
        }
        if keep_end < self.lines.len() {
            for line in &mut self.lines[keep_end..] {
                line.galley = None;
            }
        }
    }

    pub(crate) fn gutter_width(&mut self, ui: &egui::Ui, font: &egui::FontId) -> f32 {
        let total_lines = self.line_count();
        let digits = (total_lines.ilog10() as usize) + 1;
        let font_bits = font.size.to_bits();
        if digits != self.last_gutter_digits || font_bits != self.last_gutter_font_bits {
            let sample = "9".repeat(digits);
            self.cached_gutter_width = ui
                .fonts(|f| f.layout_no_wrap(sample, font.clone(), ui.visuals().text_color()))
                .rect
                .width()
                + 15.0;
            self.last_gutter_digits = digits;
            self.last_gutter_font_bits = font_bits;
        }
        self.cached_gutter_width
    }

    // ==========================================
    // BOUNDED ROPE LANGUAGE HELPERS
    // ==========================================

    /// Finds matching `()`, `[]`, `{}` around `cursor_idx` directly in the rope (bounded to
    /// `±32K` chars), skipping `%` line comments and `\{` / `\}` escaped braces.
    pub fn find_matching_brackets(&self, cursor_idx: usize) -> Option<(usize, usize)> {
        let total = self.rope.len_chars();
        if total == 0 {
            return None;
        }

        let check_at = |target_idx: usize| -> Option<(usize, usize)> {
            if target_idx >= total {
                return None;
            }
            let c = self.rope.char(target_idx);
            let (open, close, forward) = match c {
                '(' => ('(', ')', true),
                '[' => ('[', ']', true),
                '{' => ('{', '}', true),
                ')' => ('(', ')', false),
                ']' => ('[', ']', false),
                '}' => ('{', '}', false),
                _ => return None,
            };

            // Ignore escaped braces like `\{` / `\}`.
            if is_escaped_in_rope(&self.rope, target_idx)
                || is_commented_in_rope(&self.rope, target_idx)
            {
                return None;
            }

            let mut depth = 1usize;
            if forward {
                let end_limit = (target_idx + BRACKET_SEARCH_CHAR_LIMIT).min(total);
                let mut idx = target_idx + 1;
                while idx < end_limit {
                    let ch = self.rope.char(idx);
                    if ch == '%' && !is_escaped_in_rope(&self.rope, idx) {
                        // Skip to next newline.
                        let line = self.rope.char_to_line(idx);
                        idx = if line + 1 < self.rope.len_lines() {
                            self.rope.line_to_char(line + 1)
                        } else {
                            break;
                        };
                        continue;
                    }
                    if (ch == open || ch == close) && !is_escaped_in_rope(&self.rope, idx) {
                        if ch == open {
                            depth += 1;
                        } else {
                            depth -= 1;
                            if depth == 0 {
                                return Some((target_idx, idx));
                            }
                        }
                    }
                    idx += 1;
                }
            } else {
                let start_limit = target_idx.saturating_sub(BRACKET_SEARCH_CHAR_LIMIT);
                let mut cur_line = self.rope.char_to_line(target_idx);
                let mut idx = target_idx;
                let mut line_comment_start = comment_start_char_on_line(&self.rope, cur_line);
                while idx > start_limit {
                    idx -= 1;
                    let line_of_idx = self.rope.char_to_line(idx);
                    if line_of_idx != cur_line {
                        cur_line = line_of_idx;
                        line_comment_start = comment_start_char_on_line(&self.rope, cur_line);
                    }
                    if line_comment_start.is_some_and(|cs| idx >= cs) {
                        continue;
                    }
                    let ch = self.rope.char(idx);
                    if (ch == open || ch == close) && !is_escaped_in_rope(&self.rope, idx) {
                        if ch == close {
                            depth += 1;
                        } else {
                            depth -= 1;
                            if depth == 0 {
                                return Some((idx, target_idx));
                            }
                        }
                    }
                }
            }
            None
        };

        check_at(cursor_idx).or_else(|| cursor_idx.checked_sub(1).and_then(check_at))
    }

    /// Checks whether `cursor_char_idx` sits inside `\begin{...}` or `\end{...}` and returns
    /// `(target_char_start, target_char_end, new_env_name)` if the matching tag differs.
    pub fn get_sync_env_edits(&self, cursor_char_idx: usize) -> Option<(usize, usize, String)> {
        let line_idx = self.char_to_line(cursor_char_idx);
        let line_start = self.line_to_char(line_idx);
        let line_str = self.line_str_trimmed(line_idx);
        let col = cursor_char_idx.saturating_sub(line_start);
        let byte_col = char_idx_to_byte_in_str(&line_str, col);

        let lookback = byte_col.saturating_sub(100);
        let brace_start = line_str[lookback..byte_col]
            .rfind('{')
            .map(|r| lookback + r)?;
        if line_str[brace_start + 1..byte_col].contains('}') {
            return None;
        }
        let lookforward = (byte_col + 100).min(line_str.len());
        let brace_end = line_str[byte_col..lookforward]
            .find('}')
            .map(|r| byte_col + r)?;
        if line_str[byte_col..brace_end].contains('{') {
            return None;
        }

        let before = &line_str[..brace_start];
        let is_begin = if before.ends_with("\\begin") {
            true
        } else if before.ends_with("\\end") {
            false
        } else {
            return None;
        };

        let env_name = line_str[brace_start + 1..brace_end].to_string();
        let total = self.rope.len_chars();
        let max_scan = 24_000usize;

        if is_begin {
            let search_start = line_start + line_str[..brace_end + 1].chars().count();
            let search_end = (search_start + max_scan).min(total);
            let window = self.rope.slice(search_start..search_end).to_string();
            let mut depth = 1usize;
            let mut pos = 0usize;
            while pos < window.len() {
                let nb = window[pos..].find("\\begin{").map(|i| pos + i);
                let ne = window[pos..].find("\\end{").map(|i| pos + i);
                match (nb, ne) {
                    (Some(b), Some(e)) if b < e => {
                        depth += 1;
                        pos = b + 7;
                    }
                    (_, Some(e)) => {
                        depth -= 1;
                        if depth == 0 {
                            let name_byte_start = e + 5;
                            let rel_end = window[name_byte_start..].find('}')?;
                            let name_byte_end = name_byte_start + rel_end;
                            if window[name_byte_start..name_byte_end] != env_name {
                                let cs = search_start + window[..name_byte_start].chars().count();
                                let ce = search_start + window[..name_byte_end].chars().count();
                                return Some((cs, ce, env_name));
                            }
                            return None;
                        }
                        pos = e + 5;
                    }
                    (Some(b), None) => {
                        depth += 1;
                        pos = b + 7;
                    }
                    (None, None) => break,
                }
            }
        } else {
            let tag_start_chars = line_str[..before.len().saturating_sub(4)].chars().count();
            let search_end = line_start + tag_start_chars;
            let search_start = search_end.saturating_sub(max_scan);
            let window = self.rope.slice(search_start..search_end).to_string();
            let mut depth = 1usize;
            let mut pos = window.len();
            while pos > 0 {
                let pb = window[..pos].rfind("\\begin{");
                let pe = window[..pos].rfind("\\end{");
                match (pb, pe) {
                    (Some(b), Some(e)) if e > b => {
                        depth += 1;
                        pos = e;
                    }
                    (Some(b), _) => {
                        depth -= 1;
                        if depth == 0 {
                            let name_byte_start = b + 7;
                            let rel_end = window[name_byte_start..].find('}')?;
                            let name_byte_end = name_byte_start + rel_end;
                            if window[name_byte_start..name_byte_end] != env_name {
                                let cs = search_start + window[..name_byte_start].chars().count();
                                let ce = search_start + window[..name_byte_end].chars().count();
                                return Some((cs, ce, env_name));
                            }
                            return None;
                        }
                        pos = b;
                    }
                    (None, Some(e)) => {
                        depth += 1;
                        pos = e;
                    }
                    (None, None) => break,
                }
            }
        }
        None
    }
}

impl MonitoredResource for VirtualCodeEditor {
    fn resource_name(&self) -> &str {
        "Editor Rope & Line Galleys"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Buffers
    }

    fn is_clearable(&self) -> bool {
        true
    }

    fn metrics(&self) -> ResourceMetrics {
        let mut cached_galleys = 0usize;
        let mut galley_bytes = 0usize;
        for line in &self.lines {
            if let Some(g) = &line.galley {
                cached_galleys += 1;
                galley_bytes += g.job.sections.len() * size_of::<egui::text::LayoutSection>()
                    + g.rows.len() * size_of::<egui::epaint::text::Row>();
            }
        }
        let flat_bytes = self.cached_flat_text.as_ref().map_or(0, String::capacity);
        let bytes = self.rope.len_bytes()
            + self.lines.len() * size_of::<CachedLine>()
            + galley_bytes
            + flat_bytes;
        ResourceMetrics {
            item_count: self.line_count(),
            item_label: "lines",
            bytes,
            detail: Some(format!("{} cached galleys", cached_galleys)),
        }
    }

    /// Evicts cached line galleys and flat-text cache while preserving the open document buffer.
    fn clear_resource(&mut self) {
        for line in &mut self.lines {
            line.galley = None;
        }
        self.cached_flat_text = None;
    }
}

fn char_idx_to_byte_in_str(s: &str, char_idx: usize) -> usize {
    if s.is_ascii() {
        char_idx.min(s.len())
    } else {
        s.char_indices()
            .nth(char_idx)
            .map(|(i, _)| i)
            .unwrap_or(s.len())
    }
}

fn is_escaped_in_rope(rope: &Rope, char_idx: usize) -> bool {
    let mut backslashes = 0usize;
    let mut i = char_idx;
    while i > 0 {
        i -= 1;
        if rope.char(i) == '\\' {
            backslashes += 1;
        } else {
            break;
        }
    }
    backslashes % 2 == 1
}

fn comment_start_char_on_line(rope: &Rope, line_idx: usize) -> Option<usize> {
    let line_start = rope.line_to_char(line_idx);
    let line = rope.line(line_idx);
    let mut backslashes = 0usize;
    for (offset, ch) in line.chars().enumerate() {
        if ch == '%' && backslashes.is_multiple_of(2) {
            return Some(line_start + offset);
        }
        if ch == '\\' {
            backslashes += 1;
        } else {
            backslashes = 0;
        }
    }
    None
}

fn is_commented_in_rope(rope: &Rope, char_idx: usize) -> bool {
    let line = rope.char_to_line(char_idx);
    comment_start_char_on_line(rope, line).is_some_and(|cs| char_idx >= cs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CCslipsConfig;

    #[test]
    fn rope_editor_strips_trailing_newlines_and_propagates_states_lazily() {
        let mut ed = VirtualCodeEditor::new();
        let cfg = CCslipsConfig::default();
        ed.sync_style(
            12.0,
            1.0,
            600.0,
            16.0,
            true,
            &cfg.ui.active_theme().syntax,
            &cfg.editor.label_cmds,
        );
        ed.set_text("hello\n$math\nstill math$\nafter\n");

        assert_eq!(ed.line_count(), 5);
        assert_eq!(ed.line_str_trimmed(0), "hello");
        assert_eq!(ed.line_str_trimmed(1), "$math");
        assert_eq!(ed.lines[1].end_state, LexerState::InlineMath);
        assert_eq!(ed.lines[2].start_state, LexerState::InlineMath);
        assert_eq!(ed.lines[2].end_state, LexerState::Normal);
        // No off-screen lines should have been shaped into Galleys.
        assert!(ed.lines.iter().all(|l| l.galley.is_none()));
    }

    #[test]
    fn undo_coalesces_consecutive_chars_and_breaks_on_whitespace() {
        let mut ed = VirtualCodeEditor::new();
        for ch in ["a", "b", "c", " ", "d"] {
            let pos = ed.len_chars();
            ed.replace_char_range(pos, pos, ch, true);
        }
        assert_eq!(ed.flat_text(), "abc d");
        assert!(ed.undo());
        assert_eq!(ed.flat_text(), "abc ");
        assert!(ed.undo());
        assert_eq!(ed.flat_text(), "abc");
        assert!(ed.undo());
        assert_eq!(ed.flat_text(), "");
        assert!(ed.redo());
        assert_eq!(ed.flat_text(), "abc");
    }

    #[test]
    fn bracket_matching_ignores_comments_and_escaped_braces() {
        let mut ed = VirtualCodeEditor::new();
        ed.set_text("% { ignored\n\\{ \\cite{ok}");
        // Cursor on `{` of `\cite{ok}` (index 20)
        let open_pos = ed.flat_text().rfind('{').unwrap();
        let close_pos = ed.flat_text().rfind('}').unwrap();
        assert_eq!(
            ed.find_matching_brackets(open_pos),
            Some((open_pos, close_pos))
        );
        // Cursor on escaped `\{` (index 13) should not match.
        let esc_pos = ed.flat_text().find("\\{").unwrap() + 1;
        assert_eq!(ed.find_matching_brackets(esc_pos), None);
    }

    #[test]
    fn editor_widget_uses_exact_editor_id_for_focus_and_accesskit() {
        let ctx = egui::Context::default();
        let cfg = CCslipsConfig::default();
        let mut ed = VirtualCodeEditor::new();
        ed.set_text("hello world");
        let editor_id = egui::Id::new("latex_editor");
        let mut resp_id = egui::Id::NULL;

        let _ = ctx.run(Default::default(), |ctx| {
            ctx.memory_mut(|m| m.request_focus(editor_id));
            egui::CentralPanel::default().show(ctx, |ui| {
                let out = ed.show(
                    ui,
                    editor_id,
                    12.0,
                    true,
                    &cfg.ui.active_theme().syntax,
                    &cfg.editor.label_cmds,
                    egui::Color32::GRAY,
                    egui::Color32::BLUE,
                    egui::Color32::WHITE,
                    false,
                );
                resp_id = out.response.id;
            });
        });

        assert_eq!(resp_id, editor_id);
    }
}
