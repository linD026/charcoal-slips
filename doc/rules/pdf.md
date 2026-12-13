# Subsystem Rules: PDF Viewer & Sync (`src/pdf/`, `src/ui/panels/pdf.rs`, `src/search/pdf_sync.rs`)

Agents modifying PDF rendering, zoom/scroll handling, or PDF-to-editor inverse sync must follow these rules:

1. **Track PDF Scroll Offset Directly on `PdfViewerState`:**
   - Never rely on `egui::scroll_area::State::load(ui.ctx(), ...)` before `ScrollArea::show_viewport` to obtain `prev_scroll_offset`; state ID mismatches fall back to `Vec2::ZERO` and cause zoom operations to anchor at page 1.
   - Always read `prev_scroll_offset` from `PdfViewerState::last_scroll_offset` and update `self.pdf_state.last_scroll_offset = scroll_out.state.offset` immediately after `ScrollArea::show_viewport` in `src/ui/panels/pdf.rs`.
   - Keep `pending_cursor_anchor` / `pending_reload_scroll` (`scroll_anchor`) intact across zoom changes in `PdfViewerState::request_zoom_change` so zooming preserves the user's current PDF location.
2. **Search Section First in Plain-PDF Inverse Sync:**
   - In `plain_pdf_fallback_jump` (`src/search/pdf_sync.rs`), when `WordContext::section_hint` is available, always run Pass 1 (`search_section_first` scoped to `find_section_byte_span`) across the active file and workspace `.tex` files before falling back to Pass 2 full-file search, ensuring repeated words/phrases resolve inside the clicked PDF section first.
