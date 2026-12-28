# Virtualized Code Editor Subsystem (`src/editor/`)

`VirtualCodeEditor` replaces `egui::TextEdit::multiline` in both the Central Editor (`src/ui/panels/central.rs`) and General Panel Editor tabs (`src/ui/panels/document_pane.rs`, `src/ui/panels/general.rs`) with a `ropey::Rope`-backed, per-line `Arc<egui::Galley>` virtualized editor so keystrokes scale as `O(1 edited line + ~40 visible lines)` regardless of document size.

## Architecture & Modules

- **`src/editor/mod.rs`:**
  - Owns `buffer: Rc<RefCell<SharedBuffer>>` (sharing `ropey::Rope`, undo/redo history capped at `MAX_UNDO_HISTORY = 256` entries and `MAX_UNDO_BYTES = 16 MiB` while retaining at least one entry, `cached_flat_text`, `text_generation`, and `dirty_log` across split-view panes), per-pane selection `(anchor_char, head_char)`, `lines: Vec<CachedLine>`, `inline_spacers: Vec<(usize, f32)>`, and a pane-local `local_flat_cache`.
  - Split-view panes share a `SharedBuffer` via `shared_buffer()` / `attach_shared_buffer()` and reconcile changes lazily via `sync_from_shared()` while preserving independent cursors, scroll offsets (`(editor_id, "virtual_scroll")`), and wrap-width galley caches.
  - `CachedLine` stores `(start_state: LexerState, end_state: LexerState, galley: Option<Arc<egui::Galley>>)`.
  - `propagate_states_range(start_line, min_break_line)` (wrapped by `propagate_states_from`) propagates multi-line lexer states (`InlineMath`, `DisplayMath`, `VerbatimBlock`, `LabelBody`) forward and clears `galley = None` on dirty lines without shaping off-screen lines, forbidding early convergence breaks across multi-span syncs and full-buffer resets (`usize::MAX`).
  - Bounded language helpers (`find_matching_brackets`, `get_sync_env_edits`, `current_line_prefix`, `token_end_from`) read directly from `rope` without full-buffer string copies.
  - `center_on_cursor()` queues `Align::Center` scrolling (triggered on panel toggles, layout shifts in `sync_style`, and `jump_request` transitions).
  - Implements `MonitoredResource` (`RightTab::Monitor`) to track rope bytes, line metadata, and cached line galleys.
- **`src/editor/render.rs`:**
  - Uses `egui::ScrollArea::vertical().show_viewport(...)` with per-line soft-wrapping at `(available_width - gutter_width - 12.0)` and `line_y_offsets` prefix sums (`partition_point` lookup in `O(log N)`), including any vertical spacers registered via `set_inline_spacers`.
  - Strips trailing `\r\n` / `\n` (`line_str_trimmed`) before calling `highlight_latex_line` (`src/editor/syntax.rs`) and `ui.fonts().layout_job(...)` so `epaint` wraps only by width without adding phantom blank rows.
  - `show_with_inline_widgets` renders inline conflict diff boxes directly inside reserved spacers within the scrolled viewport (with `is_in_inline_spacer` keeping editor clicks/focus/hover out of those boxes).
  - Pre-shapes `target_line ± 20` on `Align::Center` jumps and recenters after layout if soft-wrapping shifts the caret.
  - Renders visible lines, optional full-width active logical cursor-line highlight (`ActiveLineStyle`, covering gutter + wrapped text rows behind selections/text/widgets/caret when focused without a multi-line selection), per-row wrapped selection rects, a solid always-visible vertical `|` caret while focused, IME anchor (`IMEOutput`), drag-edge auto-scroll, and lockstep gutter line numbers (brightened on the active cursor line) in a single pass, then evicts `galley = None` beyond `±150` lines from the viewport.
  - `strict_char_at_pos` maps pointer coordinates strictly to rendered glyph indices (returning `None` in margins, blank lines, inline spacers, or past line end) for live hover cards.
- **`src/editor/input.rs`:**
  - Installs `egui::EventFilter` (`tab`, `horizontal_arrows`, `vertical_arrows`) when focused.
  - Handles `Event::Copy`, `Event::Cut`, `Event::Paste`, `Event::Text`, `Ctrl+A/Z/Y`, visual-row `ArrowUp`/`ArrowDown` across soft-wrapped lines, word/line navigation, and pointer click/drag/double-click/triple-click selection.
- **`src/editor/vertical.rs`:**
  - Supports multi-line column editing entered via `Alt + V` (keyboard toggle), `Alt + Click`, or `Alt + Drag` (Overleaf-style column drag via `AltDragUpdate` and `line_col_for_alt_drag`, preserving column across shorter/blank lines).
  - Always follows the same `Alt + V` lifecycle: stays active after releasing `Alt + Click` or single-/multi-line `Alt + Drag`, and exits on `Escape`, `Alt + V`, or a plain (non-`Alt`) primary click.
