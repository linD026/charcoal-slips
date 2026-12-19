# Subsystem Rules: PDF Viewer & Sync (`src/pdf/`, `src/ui/panels/pdf.rs`, `src/search/pdf_sync.rs`)

Agents modifying PDF rendering, zoom/scroll handling, or PDF-to-editor inverse sync must follow these rules:

1. **Track PDF Scroll Offset Directly on `PdfViewerState`:**
   - Never rely on `egui::scroll_area::State::load(ui.ctx(), ...)` before `ScrollArea::show_viewport` to obtain `prev_scroll_offset`; state ID mismatches fall back to `Vec2::ZERO` and cause zoom operations to anchor at page 1.
   - Always read `prev_scroll_offset` from `PdfViewerState::last_scroll_offset` and update `self.pdf_state.last_scroll_offset = scroll_out.state.offset` immediately after `ScrollArea::show_viewport` in `src/ui/panels/pdf.rs`.
   - Keep `pending_cursor_anchor` / `pending_reload_scroll` (`scroll_anchor`) intact across zoom changes in `PdfViewerState::request_zoom_change` so zooming preserves the user's current PDF location.
2. **Float-First, Hierarchical & Exact-Section-First Plain-PDF Inverse Sync:**
   - In `plain_pdf_fallback_jump` (`src/search/pdf_sync.rs`), when `WordContext::float_hint` is present (detected from figure/table captions or float bodies in `synctex::word_context_at`), search matching `\begin{figure}` / `\begin{table}` blocks (and their `\input` / `\include` files via `resolve_asset_path`) first—prioritizing `fig/` for figures and `tab/` for tables—before falling back to section or prose matching.
   - Otherwise, search workspace `.tex` files in the shared `fileops::workspace_tier` order: `src/` → `bib/` → `fig/` → `tab/` → root files → global (`prioritize_tex_files`).
   - When `WordContext::section_hint` is available, run exact section-title matching (`allow_substring = false`) across the hierarchy before substring section matching (`allow_substring = true`), and only then fall back to full-file search, so `"Related Work"` never resolves to `"Old Related Work"` when an exact match exists.
