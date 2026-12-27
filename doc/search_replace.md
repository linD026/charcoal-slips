# Search & Replace Engine (`src/search/`, `src/ui/windows/search.rs`)

The workspace search/replace engine is driven by `SearchState` (`src/search/mod.rs`) and rendered as a floating `🔍 Find & Replace` window (`src/ui/windows/search.rs`). It treats the live editor buffer as the source of truth and recalculates match positions after every mutation to avoid index-shift bugs.

## Core Mechanics

* **Unicode Byte-to-Char Mapping:** Rust's `String::find()` returns byte indices, whereas `VirtualCodeEditor` uses char indices (`anchor_char` / `head_char`). Before storing `matches`, the engine maps byte spans linearly to char indices so multi-byte UTF-8 characters stay aligned.
* **Search-on-Enter / Button vs. Typing:** Editing the Find input sets `query_modified = true`, clears `matches`, and disables Replace buttons. Execution runs on `Enter`, clicking `Search`, or toggling `All Files`.
* **Safe-Advance Mutation Logic:** Replacing text edits the buffer, re-runs the search from scratch to rebuild accurate indices, and jumps to the first new match strictly after the insertion point (preventing recursive replacement loops).
* **Memory vs. Disk Sync (`All Files`):** During workspace-wide searches, the active Central buffer is read from RAM (`self.editor.flat_text()`) instead of stale disk content. `Replace All` flushes Central and dirty General Editor tabs via `save_all_open_editors()`, writes modified files, syncs open panes, and passes in-memory `new_content` directly to `WorkspaceIntelState::handle_saved_file` (avoiding re-reads and per-file `Saved` bursts).

## Rendering & Navigation

* **Centered Viewport Scrolling:** Jumping to a match sets `pending_scroll_char` on `VirtualCodeEditor`, which uses `line_y_offsets` prefix sums and `ScrollArea::vertical_scroll_offset` to center the target line.
* **Translucent Painter Overlays:** Search hits are painted directly over text geometry (`src/ui/panels/document_pane.rs`) without mutating LaTeX syntax highlighting `LayoutJob`s. Multi-line or soft-wrapped matches render separate row fragments so highlight rectangles never invert horizontally.
* **Focus Flags:** `Ctrl/Cmd + F` sets `focus_find = true` to focus the Find input during the next render pass. (`Ctrl/Cmd + R` is reserved globally for `AppAction::ReloadPdf`.)

## Escape Priority Chain

`handle_search_abort_shortcut()` (`src/shortcuts/search.rs`) handles `Escape` in strict order:

1. Active Autocomplete popup dismisses first (without closing search).
2. Visible PDF search bar (`show_general_panel && pdf_state.search_open`) closes and clears PDF search highlights.
3. Active floating Find & Replace window closes, clears matches, and returns focus to the editor.
