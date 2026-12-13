# Virtualized Code Editor Subsystem (`src/editor/`)

`VirtualCodeEditor` replaces `egui::TextEdit::multiline` in `src/ui/panels/central.rs` with a `ropey::Rope`-backed, per-line `Arc<egui::Galley>` virtualized editor so keystrokes scale as `O(1 edited line + ~40 visible lines)` regardless of document size.

## Architecture & Modules

- **`src/editor/mod.rs`:**
  - Owns `rope: ropey::Rope`, selection `(anchor_char, head_char)`, `lines: Vec<CachedLine>`, coalesced undo/redo history (`500 ms` window for single non-whitespace character inserts), and an on-demand `cached_flat_text: Option<String>`.
  - `CachedLine` stores `(start_state: LexerState, end_state: LexerState, galley: Option<Arc<egui::Galley>>)`.
  - `propagate_states_from(start_line)` propagates multi-line lexer states (`InlineMath`, `DisplayMath`, `VerbatimBlock`, `LabelBody`) forward and clears `galley = None` on dirty lines without shaping off-screen lines.
  - Bounded language helpers (`find_matching_brackets`, `get_sync_env_edits`, `current_line_prefix`) read directly from `rope` without full-buffer string copies.
  - Implements `MonitoredResource` (`RightTab::Monitor`) to track rope bytes, line metadata, and cached line galleys.
- **`src/editor/render.rs`:**
  - Uses `egui::ScrollArea::vertical().show_viewport(...)` with per-line soft-wrapping at `(available_width - gutter_width - 12.0)` and `line_y_offsets` prefix sums (`partition_point` lookup in `O(log N)`).
  - Strips trailing `\r\n` / `\n` (`line_str_trimmed`) before calling `highlight_latex_line` (`src/syntax_highlights.rs`) and `ui.fonts().layout_job(...)` so `epaint` wraps only by width without adding phantom blank rows.
  - Renders visible lines, per-row wrapped selection rects, blinking caret, IME anchor (`IMEOutput`), drag-edge auto-scroll, and lockstep gutter line numbers in a single pass, then evicts `galley = None` beyond `±150` lines from the viewport.
- **`src/editor/input.rs`:**
  - Installs `egui::EventFilter` (`tab`, `horizontal_arrows`, `vertical_arrows`) when focused.
  - Handles `Event::Copy`, `Event::Cut`, `Event::Paste`, `Event::Text`, `Ctrl+A/Z/Y`, visual-row `ArrowUp`/`ArrowDown` across soft-wrapped lines, word/line navigation, and pointer click/drag/double-click/triple-click selection.
