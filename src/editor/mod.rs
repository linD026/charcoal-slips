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
use std::cell::RefCell;
use std::collections::HashSet;
use std::mem::size_of;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use syntax::{LexerState, SyntaxColors, highlight_latex_line};

const GALLEY_KEEP_RADIUS: usize = 150;
const UNDO_COALESCE_WINDOW: Duration = Duration::from_millis(500);
const MAX_UNDO_HISTORY: usize = 256;
const MAX_UNDO_BYTES: usize = 16 * 1024 * 1024;
const BRACKET_SEARCH_CHAR_LIMIT: usize = 32_768;
const DIRTY_LOG_CAPACITY: usize = 64;

#[derive(Clone, Copy, Debug)]
struct DirtySpan {
    generation: u64,
    start_line: usize,
    added_lines: usize,
    removed_lines: usize,
    full_resync: bool,
}

/// Shared backing text buffer enabling two [`VirtualCodeEditor`] panes to edit the
/// same file in split view with independent cursors, scroll offsets, and wrap caches.
pub struct SharedBuffer {
    pub(crate) rope: Rope,
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
    cached_flat_text: Option<String>,
    text_generation: u64,
    dirty_log: Vec<DirtySpan>,
}

impl Default for SharedBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedBuffer {
    pub fn new() -> Self {
        Self {
            rope: Rope::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            cached_flat_text: None,
            text_generation: 0,
            dirty_log: Vec::new(),
        }
    }

    fn record_dirty(&mut self, span: DirtySpan) {
        if self.dirty_log.len() >= DIRTY_LOG_CAPACITY {
            self.dirty_log.remove(0);
        }
        self.dirty_log.push(span);
    }
}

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

/// Optional dark-mode highlight colors for the focused cursor line and its gutter number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveLineStyle {
    pub bg: egui::Color32,
    pub gutter_color: egui::Color32,
}

/// Output returned by [`VirtualCodeEditor::show`] for overlays and autocomplete.
pub struct VirtualEditorOutput {
    pub response: egui::Response,
    pub changed: bool,
    pub was_undo_or_redo: bool,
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
    pub(crate) buffer: Rc<RefCell<SharedBuffer>>,
    /// Generation of `buffer` that `self.lines` and cursor are synced to.
    seen_generation: u64,
    /// Pane-local cached flat snapshot keyed by `text_generation` for `&str` borrowing.
    local_flat_cache: Option<(u64, String)>,
    anchor_char: usize,
    head_char: usize,
    pub(crate) head_prefer_next_row: bool,
    pub(crate) ime_preedit: Option<(usize, usize)>,
    pub(crate) lines: Vec<CachedLine>,

    /// Style & wrap fingerprint for invalidating per-line `Galley` caches.
    font_size_bits: u32,
    pixels_per_point_bits: u32,
    wrap_width_bits: u32,
    dark_mode: bool,
    syntax_theme: Option<SyntaxTheme>,
    colors: Option<SyntaxColors>,
    label_cmds: Vec<String>,
    /// Pre-built hash set mirroring `label_cmds` so per-line lexing avoids allocating
    /// a temporary `HashSet` on every `ensure_line_galley` / `propagate_states_from` call.
    label_cmd_set: HashSet<String>,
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
    /// Optional active cursor-line highlight (enabled in Bastion Dark, `None` in Light mode).
    pub active_line_style: Option<ActiveLineStyle>,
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
            buffer: Rc::new(RefCell::new(SharedBuffer::new())),
            seen_generation: 0,
            local_flat_cache: None,
            anchor_char: 0,
            head_char: 0,
            head_prefer_next_row: false,
            ime_preedit: None,
            lines: vec![CachedLine::default()],
            font_size_bits: 0,
            pixels_per_point_bits: 0,
            wrap_width_bits: 0,
            dark_mode: true,
            syntax_theme: None,
            colors: None,
            label_cmds: Vec::new(),
            label_cmd_set: HashSet::new(),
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
            active_line_style: None,
        }
    }

    /// Returns a clone of the shared backing buffer handle for split-view editing.
    pub fn shared_buffer(&self) -> Rc<RefCell<SharedBuffer>> {
        Rc::clone(&self.buffer)
    }

    /// Returns `true` if `self` and `other` edit the exact same backing [`SharedBuffer`].
    pub fn shares_buffer_with(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.buffer, &other.buffer)
    }

    /// Attaches a sibling pane's [`SharedBuffer`] so edits stay live across both panes
    /// while preserving this pane's independent cursor, scroll offset, and galley cache.
    pub fn attach_shared_buffer(&mut self, buf: Rc<RefCell<SharedBuffer>>) {
        self.buffer = buf;
        self.seen_generation = u64::MAX;
        self.local_flat_cache = None;
        self.anchor_char = 0;
        self.head_char = 0;
        self.head_prefer_next_row = false;
        self.ime_preedit = None;
        self.preferred_x = None;
        self.sync_from_shared();
    }

    /// Detaches from any shared buffer and replaces it with a fresh empty standalone buffer.
    pub fn detach_to_empty(&mut self) {
        self.buffer = Rc::new(RefCell::new(SharedBuffer::new()));
        self.seen_generation = 0;
        self.local_flat_cache = None;
        self.anchor_char = 0;
        self.head_char = 0;
        self.head_prefer_next_row = false;
        self.ime_preedit = None;
        self.preferred_x = None;
        self.lines = vec![CachedLine {
            height: self.row_height,
            ..CachedLine::default()
        }];
        self.offsets_dirty = true;
    }

    /// Reconciles pane-local `lines`, lexer states, and cursor bounds if a sibling pane
    /// modified the shared [`SharedBuffer`] since this pane last synced.
    pub fn sync_from_shared(&mut self) {
        let (buf_gen, total_lines, total_chars, replay) = {
            let buf = self.buffer.borrow();
            if self.seen_generation == buf.text_generation {
                return;
            }
            let total_lines = buf.rope.len_lines().max(1);
            let total_chars = buf.rope.len_chars();
            let replay: Option<Vec<DirtySpan>> = if self.seen_generation == u64::MAX {
                None
            } else {
                let oldest = buf.dirty_log.first().map(|s| s.generation).unwrap_or(0);
                if buf.dirty_log.is_empty()
                    || self.seen_generation < oldest.saturating_sub(1)
                    || buf.text_generation < self.seen_generation
                {
                    None
                } else {
                    Some(
                        buf.dirty_log
                            .iter()
                            .copied()
                            .filter(|s| s.generation > self.seen_generation)
                            .collect(),
                    )
                }
            };
            (buf.text_generation, total_lines, total_chars, replay)
        };

        self.anchor_char = self.anchor_char.min(total_chars);
        self.head_char = self.head_char.min(total_chars);
        self.seen_generation = buf_gen;
        self.offsets_dirty = true;

        match replay {
            Some(spans) if !spans.is_empty() && spans.iter().all(|s| !s.full_resync) => {
                let mut earliest = usize::MAX;
                let mut latest = 0usize;
                let rh = self.row_height;
                for span in spans {
                    let splice_end =
                        (span.start_line + 1 + span.removed_lines).min(self.lines.len());
                    let carry = self
                        .lines
                        .get(span.start_line)
                        .map(|l| l.start_state)
                        .unwrap_or_default();
                    let replace_count = 1 + span.added_lines;
                    let safe_start = span.start_line.min(self.lines.len());
                    self.lines.splice(
                        safe_start..splice_end.max(safe_start),
                        std::iter::repeat_with(|| CachedLine {
                            start_state: carry,
                            end_state: carry,
                            galley: None,
                            height: rh,
                        })
                        .take(replace_count),
                    );
                    earliest = earliest.min(safe_start);
                    let removed_lines = splice_end.saturating_sub(safe_start);
                    if latest != usize::MAX {
                        if safe_start <= latest {
                            // Shift tracked dirty tail forward when an earlier span inserts/removes lines.
                            let delta = replace_count as isize - removed_lines as isize;
                            latest = (latest as isize + delta).max(0) as usize;
                        }
                        latest = latest.max(safe_start + replace_count.saturating_sub(1));
                    }
                }
                self.lines.resize_with(total_lines, || CachedLine {
                    height: rh,
                    ..CachedLine::default()
                });
                if earliest < self.lines.len() {
                    self.propagate_states_range(earliest, latest);
                }
            }
            _ => {
                let rh = self.row_height;
                self.lines = vec![
                    CachedLine {
                        height: rh,
                        ..CachedLine::default()
                    };
                    total_lines
                ];
                self.propagate_states_range(0, usize::MAX);
            }
        }
    }

    // ==========================================
    // BUFFER ACCESSORS (O(1) / O(log N) ROPE)
    // ==========================================

    #[inline]
    pub fn len_chars(&self) -> usize {
        self.buffer.borrow().rope.len_chars()
    }

    #[inline]
    pub fn len_bytes(&self) -> usize {
        self.buffer.borrow().rope.len_bytes()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.buffer.borrow().rope.len_chars() == 0
    }

    #[inline]
    pub fn line_count(&self) -> usize {
        self.buffer.borrow().rope.len_lines().max(1)
    }

    #[inline]
    pub fn ends_with_newline(&self) -> bool {
        let buf = self.buffer.borrow();
        let len = buf.rope.len_chars();
        len > 0 && buf.rope.char(len - 1) == '\n'
    }

    /// Returns line `line_idx` without any trailing `\r\n` or `\n`.
    pub fn line_str_trimmed(&self, line_idx: usize) -> String {
        let buf = self.buffer.borrow();
        if line_idx >= buf.rope.len_lines() {
            return String::new();
        }
        let mut owned = buf.rope.line(line_idx).to_string();
        while owned.ends_with(['\n', '\r']) {
            owned.pop();
        }
        owned
    }

    /// Character length of `line_idx` excluding trailing `\r\n` / `\n`.
    pub fn line_len_chars_trimmed(&self, line_idx: usize) -> usize {
        let buf = self.buffer.borrow();
        if line_idx >= buf.rope.len_lines() {
            return 0;
        }
        let line = buf.rope.line(line_idx);
        let mut len = line.len_chars();
        while len > 0 && matches!(line.char(len - 1), '\n' | '\r') {
            len -= 1;
        }
        len
    }

    #[inline]
    pub fn char_to_line(&self, char_idx: usize) -> usize {
        let buf = self.buffer.borrow();
        let clamped = char_idx.min(buf.rope.len_chars());
        buf.rope.char_to_line(clamped)
    }

    #[inline]
    pub fn line_to_char(&self, line_idx: usize) -> usize {
        let buf = self.buffer.borrow();
        let clamped = line_idx.min(buf.rope.len_lines().saturating_sub(1));
        buf.rope.line_to_char(clamped)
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
        let buf = self.buffer.borrow();
        let len = buf.rope.len_chars();
        let s = start.min(len);
        let e = end.clamp(s, len);
        buf.rope.slice(s..e).to_string()
    }

    /// Returns `(line_start_char, text_before_cursor_on_line)` using O(log N) rope slicing.
    pub fn current_line_prefix(&self, char_idx: usize) -> (usize, String) {
        let buf = self.buffer.borrow();
        let clamped = char_idx.min(buf.rope.len_chars());
        let line_idx = buf.rope.char_to_line(clamped);
        let line_start = buf.rope.line_to_char(line_idx);
        let text = buf.rope.slice(line_start..clamped).to_string();
        (line_start, text)
    }

    /// Materializes a flat `String` snapshot only for on-demand callers (Save, Search, AI, SyncTeX).
    pub fn flat_text(&mut self) -> &str {
        let buf_gen = self.buffer.borrow().text_generation;
        let needs_refresh = self
            .local_flat_cache
            .as_ref()
            .is_none_or(|(cached_gen, _)| *cached_gen != buf_gen);
        if needs_refresh {
            let text = {
                let mut buf = self.buffer.borrow_mut();
                if let Some(ref cached) = buf.cached_flat_text {
                    cached.clone()
                } else {
                    let s = buf.rope.to_string();
                    buf.cached_flat_text = Some(s.clone());
                    s
                }
            };
            self.local_flat_cache = Some((buf_gen, text));
        }
        &self.local_flat_cache.as_ref().unwrap().1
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
        self.buffer.borrow().text_generation
    }

    /// Scans forward from `char_idx` on the same line to the end of the current identifier/key
    /// token (stopping at `,`, `}`, `]`, `\`, or whitespace).
    pub fn token_end_from(&self, char_idx: usize) -> usize {
        let line_idx = self.char_to_line(char_idx);
        let line_start = self.line_to_char(line_idx);
        let line_end = line_start + self.line_len_chars_trimmed(line_idx);
        let clamped = char_idx.clamp(line_start, line_end);
        let mut pos = clamped;
        let buf = self.buffer.borrow();
        for ch in buf.rope.slice(clamped..line_end).chars() {
            if ch.is_whitespace() || matches!(ch, ',' | '}' | ']' | '\\' | '{' | '[') {
                break;
            }
            pos += 1;
        }
        pos
    }

    /// Updates cursor/selection clamped to `rope.len_chars()`.
    pub fn set_cursor(&mut self, anchor: usize, head: usize, scroll: bool) {
        let len = self.len_chars();
        self.anchor_char = anchor.min(len);
        self.head_char = head.min(len);
        self.preferred_x = None;
        if scroll {
            self.scroll_to_cursor = true;
        }
    }

    /// Replaces the entire editor contents (file open / reload / replace-all).
    pub fn set_text(&mut self, text: &str) {
        let (buf_gen, count) = {
            let mut buf = self.buffer.borrow_mut();
            buf.rope = Rope::from_str(text);
            buf.undo_stack.clear();
            buf.redo_stack.clear();
            buf.cached_flat_text = None;
            buf.text_generation = buf.text_generation.wrapping_add(1);
            let buf_gen = buf.text_generation;
            let count = buf.rope.len_lines().max(1);
            buf.record_dirty(DirtySpan {
                generation: buf_gen,
                start_line: 0,
                added_lines: 0,
                removed_lines: 0,
                full_resync: true,
            });
            (buf_gen, count)
        };
        self.seen_generation = buf_gen;
        self.local_flat_cache = None;
        self.anchor_char = 0;
        self.head_char = 0;
        self.preferred_x = None;
        self.lines = vec![
            CachedLine {
                height: self.row_height,
                ..CachedLine::default()
            };
            count
        ];
        self.offsets_dirty = true;
        self.propagate_states_range(0, usize::MAX);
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
        self.sync_from_shared();
        let (s, e, removed) = {
            let buf = self.buffer.borrow();
            let len = buf.rope.len_chars();
            let s = start_char.min(len);
            let e = end_char.clamp(s, len);
            let removed = if s < e {
                buf.rope.slice(s..e).to_string()
            } else {
                String::new()
            };
            (s, e, removed)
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
            let mut buf = self.buffer.borrow_mut();
            buf.redo_stack.clear();
            let now = Instant::now();
            let single_insert = removed.is_empty()
                && inserted_chars == 1
                && !replacement.chars().any(char::is_whitespace);

            let coalesced = if single_insert
                && let Some(top) = buf.undo_stack.last_mut()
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
                if buf.undo_stack.len() >= MAX_UNDO_HISTORY {
                    buf.undo_stack.remove(0);
                }
                buf.undo_stack.push(UndoEntry {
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
                let mut total_bytes: usize = buf
                    .undo_stack
                    .iter()
                    .map(|e| e.removed.len() + e.inserted.len())
                    .sum();
                while buf.undo_stack.len() > 1 && total_bytes > MAX_UNDO_BYTES {
                    let evicted = buf.undo_stack.remove(0);
                    total_bytes =
                        total_bytes.saturating_sub(evicted.removed.len() + evicted.inserted.len());
                }
            }
        }
    }

    pub fn undo(&mut self) -> bool {
        self.sync_from_shared();
        let Some(entry) = self.buffer.borrow_mut().undo_stack.pop() else {
            return false;
        };
        let end_char = entry.start_char + entry.inserted.chars().count();
        self.apply_rope_splice(entry.start_char, end_char, &entry.removed);
        let len = self.len_chars();
        self.anchor_char = entry.anchor_before.min(len);
        self.head_char = entry.head_before.min(len);
        self.preferred_x = None;
        self.scroll_to_cursor = true;
        self.buffer.borrow_mut().redo_stack.push(entry);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.sync_from_shared();
        let Some(entry) = self.buffer.borrow_mut().redo_stack.pop() else {
            return false;
        };
        let end_char = entry.start_char + entry.removed.chars().count();
        self.apply_rope_splice(entry.start_char, end_char, &entry.inserted);
        let len = self.len_chars();
        self.anchor_char = entry.anchor_after.min(len);
        self.head_char = entry.head_after.min(len);
        self.preferred_x = None;
        self.scroll_to_cursor = true;
        self.buffer.borrow_mut().undo_stack.push(entry);
        true
    }

    fn apply_rope_splice(&mut self, start_char: usize, end_char: usize, replacement: &str) {
        let old_total_lines = self.lines.len();
        let (start_line, removed_lines, added_lines, new_total_lines, buf_gen) = {
            let mut buf = self.buffer.borrow_mut();
            let start_line = buf.rope.char_to_line(start_char);
            let old_end_line = buf.rope.char_to_line(end_char);

            if start_char < end_char {
                buf.rope.remove(start_char..end_char);
            }
            if !replacement.is_empty() {
                buf.rope.insert(start_char, replacement);
            }
            buf.cached_flat_text = None;
            buf.text_generation = buf.text_generation.wrapping_add(1);
            let buf_gen = buf.text_generation;

            let new_total_lines = buf.rope.len_lines().max(1);
            let removed_lines = old_end_line.saturating_sub(start_line);
            let added_lines = (new_total_lines + removed_lines).saturating_sub(old_total_lines);
            buf.record_dirty(DirtySpan {
                generation: buf_gen,
                start_line,
                added_lines,
                removed_lines,
                full_resync: false,
            });
            (
                start_line,
                removed_lines,
                added_lines,
                new_total_lines,
                buf_gen,
            )
        };
        self.seen_generation = buf_gen;
        self.local_flat_cache = None;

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
        // Forbid early convergence breaks until past all newly spliced lines so multi-line
        // inserts (e.g. `plain\nplain\n$math`) finish propagating lexer state.
        self.propagate_states_range(start_line, start_line + replace_count.saturating_sub(1));
    }

    /// Re-lexes states from `start_line`, forbidding early convergence breaks until past
    /// `min_break_line` (pass `usize::MAX` after full-buffer resets where lines default to Normal).
    fn propagate_states_range(&mut self, start_line: usize, min_break_line: usize) {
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

            if idx > min_break_line && prev_start == cur_state && self.lines[idx].galley.is_some() {
                // Lexer state converged; downstream lines remain valid.
                break;
            }

            let line_str = self.line_str_trimmed(idx);
            let (_, new_end) = highlight_latex_line(
                &line_str,
                cur_state,
                font_size,
                wrap_width,
                &colors,
                &self.label_cmd_set,
            );
            self.lines[idx].start_state = cur_state;
            self.lines[idx].end_state = new_end;
            self.lines[idx].galley = None;
            cur_state = new_end;

            if idx > min_break_line
                && prev_start == self.lines[idx].start_state
                && prev_end == new_end
            {
                break;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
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
        let label_cmds_changed = self.label_cmds != label_cmds;
        let lex_changed = self.syntax_theme.as_ref() != Some(syntax_theme) || label_cmds_changed;
        let layout_changed = self.font_size_bits != font_bits
            || self.pixels_per_point_bits != ppp_bits
            || self.wrap_width_bits != wrap_bits
            || self.dark_mode != dark_mode;

        let colors_just_initialized = self.colors.is_none();
        self.row_height = row_height;
        if lex_changed || layout_changed {
            self.font_size_bits = font_bits;
            self.pixels_per_point_bits = ppp_bits;
            self.wrap_width_bits = wrap_bits;
            self.dark_mode = dark_mode;
            self.syntax_theme = Some(syntax_theme.clone());
            self.colors = Some(SyntaxColors::from_theme(syntax_theme));
            self.label_cmds = label_cmds.to_vec();
            self.label_cmd_set = label_cmds.iter().cloned().collect();
            self.last_gutter_digits = 0;
            for line in &mut self.lines {
                line.galley = None;
                line.height = row_height;
            }
            self.offsets_dirty = true;
            if colors_just_initialized || label_cmds_changed {
                self.propagate_states_range(0, usize::MAX);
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
                &self.label_cmd_set,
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
        let buf = self.buffer.borrow();
        let rope = &buf.rope;
        let total = rope.len_chars();
        if total == 0 {
            return None;
        }

        let check_at = |target_idx: usize| -> Option<(usize, usize)> {
            if target_idx >= total {
                return None;
            }
            let c = rope.char(target_idx);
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
            if is_escaped_in_rope(rope, target_idx) || is_commented_in_rope(rope, target_idx) {
                return None;
            }

            let mut depth = 1usize;
            if forward {
                let end_limit = (target_idx + BRACKET_SEARCH_CHAR_LIMIT).min(total);
                let mut idx = target_idx + 1;
                while idx < end_limit {
                    let ch = rope.char(idx);
                    if ch == '%' && !is_escaped_in_rope(rope, idx) {
                        // Skip to next newline.
                        let line = rope.char_to_line(idx);
                        idx = if line + 1 < rope.len_lines() {
                            rope.line_to_char(line + 1)
                        } else {
                            break;
                        };
                        continue;
                    }
                    if (ch == open || ch == close) && !is_escaped_in_rope(rope, idx) {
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
                let mut cur_line = rope.char_to_line(target_idx);
                let mut idx = target_idx;
                let mut line_comment_start = comment_start_char_on_line(rope, cur_line);
                while idx > start_limit {
                    idx -= 1;
                    let line_of_idx = rope.char_to_line(idx);
                    if line_of_idx != cur_line {
                        cur_line = line_of_idx;
                        line_comment_start = comment_start_char_on_line(rope, cur_line);
                    }
                    if line_comment_start.is_some_and(|cs| idx >= cs) {
                        continue;
                    }
                    let ch = rope.char(idx);
                    if (ch == open || ch == close) && !is_escaped_in_rope(rope, idx) {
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

        let mut lookback = byte_col.saturating_sub(100);
        while lookback > 0 && !line_str.is_char_boundary(lookback) {
            lookback -= 1;
        }
        let brace_start = line_str[lookback..byte_col]
            .rfind('{')
            .map(|r| lookback + r)?;
        if line_str[brace_start + 1..byte_col].contains('}') {
            return None;
        }
        let mut lookforward = (byte_col + 100).min(line_str.len());
        while lookforward < line_str.len() && !line_str.is_char_boundary(lookforward) {
            lookforward += 1;
        }
        let brace_end = line_str[byte_col..lookforward]
            .find('}')
            .map(|r| byte_col + r)?;
        if line_str[byte_col..brace_end].contains('{') {
            return None;
        }

        let before = &line_str[..brace_start];
        let (is_begin, tag_len) = if before.ends_with("\\begin") {
            (true, 6usize)
        } else if before.ends_with("\\end") {
            (false, 4usize)
        } else {
            return None;
        };
        let tag_start_byte = before.len() - tag_len;
        if crate::utils::latex::is_escaped_byte(line_str.as_bytes(), tag_start_byte)
            || is_in_latex_comment(&line_str, tag_start_byte)
        {
            return None;
        }

        let env_name = line_str[brace_start + 1..brace_end].to_string();
        let buf = self.buffer.borrow();
        let total = buf.rope.len_chars();
        let max_scan = 24_000usize;

        if is_begin {
            let search_start = line_start + line_str[..brace_end + 1].chars().count();
            let search_end = (search_start + max_scan).min(total);
            let window = buf.rope.slice(search_start..search_end).to_string();
            let mut depth = 1usize;
            let mut pos = 0usize;
            while pos < window.len() {
                let nb = find_next_unescaped_env_tag(&window, pos, "\\begin{");
                let ne = find_next_unescaped_env_tag(&window, pos, "\\end{");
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
            let window = buf.rope.slice(search_start..search_end).to_string();
            let mut depth = 1usize;
            let mut pos = window.len();
            while pos > 0 {
                let pb = find_prev_unescaped_env_tag(&window, pos, "\\begin{");
                let pe = find_prev_unescaped_env_tag(&window, pos, "\\end{");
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

/// Returns `true` if `byte_idx` falls after an unescaped `%` comment marker on its line.
fn is_in_latex_comment(text: &str, byte_idx: usize) -> bool {
    let line_start = text[..byte_idx].rfind('\n').map_or(0, |i| i + 1);
    let bytes = text.as_bytes();
    let mut i = line_start;
    while i < byte_idx {
        if bytes[i] == b'%' && !crate::utils::latex::is_escaped_byte(bytes, i) {
            return true;
        }
        i += 1;
    }
    false
}

fn find_next_unescaped_env_tag(window: &str, mut pos: usize, needle: &str) -> Option<usize> {
    while pos < window.len() {
        let rel = window[pos..].find(needle)?;
        let idx = pos + rel;
        if !crate::utils::latex::is_escaped_byte(window.as_bytes(), idx)
            && !is_in_latex_comment(window, idx)
        {
            return Some(idx);
        }
        pos = idx + needle.len();
    }
    None
}

fn find_prev_unescaped_env_tag(window: &str, mut pos: usize, needle: &str) -> Option<usize> {
    while pos > 0 {
        let idx = window[..pos].rfind(needle)?;
        if !crate::utils::latex::is_escaped_byte(window.as_bytes(), idx)
            && !is_in_latex_comment(window, idx)
        {
            return Some(idx);
        }
        pos = idx;
    }
    None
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
        let buf = self.buffer.borrow();
        let flat_bytes = buf.cached_flat_text.as_ref().map_or(0, String::capacity)
            + self
                .local_flat_cache
                .as_ref()
                .map_or(0, |(_, s)| s.capacity());
        let bytes = buf.rope.len_bytes()
            + self.lines.len() * size_of::<CachedLine>()
            + galley_bytes
            + flat_bytes;
        ResourceMetrics {
            item_count: buf.rope.len_lines().max(1),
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
        self.local_flat_cache = None;
        self.buffer.borrow_mut().cached_flat_text = None;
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

    #[test]
    fn shared_buffer_split_view_syncs_edits_without_cross_invalidating_wrap_width() {
        let cfg = CCslipsConfig::default();
        let syntax = &cfg.ui.active_theme().syntax;
        let mut a = VirtualCodeEditor::new();
        a.set_text("line one\nline two\nline three");
        a.sync_style(12.0, 1.0, 600.0, 16.0, true, syntax, &cfg.editor.label_cmds);

        let mut b = VirtualCodeEditor::new();
        b.attach_shared_buffer(a.shared_buffer());
        b.sync_style(12.0, 1.0, 320.0, 16.0, true, syntax, &cfg.editor.label_cmds);
        b.set_cursor(a.len_chars(), a.len_chars(), false);

        assert!(a.shares_buffer_with(&b));
        let b_wrap_before = b.wrap_width_bits;

        a.replace_char_range(0, 8, "LINE 1", true);
        b.sync_from_shared();

        assert_eq!(b.flat_text(), "LINE 1\nline two\nline three");
        assert_eq!(b.line_count(), 3);
        assert_eq!(b.wrap_width_bits, b_wrap_before);
        assert!(b.cursor_range().1 <= b.len_chars());

        b.detach_to_empty();
        assert!(!a.shares_buffer_with(&b));
        assert_eq!(a.flat_text(), "LINE 1\nline two\nline three");
        assert_eq!(b.flat_text(), "");
    }

    #[test]
    fn full_reset_propagates_lexer_state_past_initial_normal_lines() {
        let cfg = crate::config::CCslipsConfig::default();
        let syntax = &cfg.ui.dark_theme.syntax;
        let mut ed = VirtualCodeEditor::new();
        ed.sync_style(12.0, 1.0, 600.0, 16.0, true, syntax, &cfg.editor.label_cmds);
        ed.set_text("plain 1\nplain 2\n\\[\nx + y\n\\]");
        assert_eq!(ed.lines[3].start_state, LexerState::DisplayMath);
        assert_eq!(ed.lines[4].end_state, LexerState::Normal);
    }

    #[test]
    fn multiline_insert_propagates_lexer_state_past_newly_added_lines() {
        let cfg = crate::config::CCslipsConfig::default();
        let syntax = &cfg.ui.dark_theme.syntax;
        let mut ed = VirtualCodeEditor::new();
        ed.sync_style(12.0, 1.0, 600.0, 16.0, true, syntax, &cfg.editor.label_cmds);
        ed.set_text("alpha\nbeta\nomega");

        let pos = ed.line_to_char(1);
        ed.replace_char_range(pos, pos, "plain 1\nplain 2\n\\[\nx + y\n", true);
        let omega_line = ed.line_count() - 1;
        assert_eq!(ed.lines[omega_line].start_state, LexerState::DisplayMath);
    }
}
