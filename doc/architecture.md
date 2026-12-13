# Charcoal Slips (`ccslips`) Architecture

`ccslips` is a standalone Rust/`eframe` (`egui`) LaTeX editor with integrated PDF preview, bidirectional SyncTeX, workspace symbol intelligence, multi-file search/replace, local AI grammar indexing, and built-in profiling/resource monitoring.

## Subsystem Map

| Subsystem | Location | Responsibility |
| --- | --- | --- |
| **App Shell & Frame Loop** | `src/main.rs`, `src/actions.rs`, `src/shortcuts.rs` | `CCslipsApp` state, config sync, shortcut routing, async channel polling, and `eframe::App::update` orchestration. |
| **Editor & Syntax Highlighting** | `src/editor/` (`mod.rs`, `input.rs`, `render.rs`), `src/ui/panels/central.rs`, `src/syntax_highlights.rs` | Virtualized `ropey::Rope` editor, per-line incremental LaTeX lexer (`highlight_latex_line`), `Arc<Galley>` cache, lockstep gutter, bracket matching, and `\begin`/`\end` sync (`doc/editor.md`). |
| **Panels & Windows** | `src/ui/` (`toolbar.rs`, `panels/{mod,left,central,pdf,right}.rs`, `panels/tabs/{ai_index,perf}.rs`, `windows/{modals,search,settings}.rs`) | Unified top toolbar, collapsible left workspace tree, right utility tabs (`Index`, `Terminal`, `Monitor`, `Perf`), PDF panel, and floating windows/modals. |
| **Autocomplete & Workspace Intel** | `src/autocomplete/` (`mod.rs`, `bib.rs`, `latex_index.rs`, `editor_overlay.rs`) | Background `.bib`/`.tex`/file indexing, current-line trigger detection, two-panel completion popup, `Ctrl+Enter` Go-to-Definition, and definition hover cards. |
| **File Operations & Hooks** | `src/fileops/` (`mod.rs`, `hooks.rs`, `workspace.rs`) | File/directory create & delete modals, shared `WalkDir` / directory listing helpers, and the `FileOpHook` lifecycle bus (`Saved`, `Created`, `Deleted`, `Built`, `WorkspaceChanged`). |
| **Search & PDF Sync** | `src/search/` (`mod.rs`, `pdf_sync.rs`) | Multi-file search/replace engine and plain-PDF / macro-usage fallback matching for PDF clicks. |
| **PDF Viewer & SyncTeX** | `src/pdf/` (`state.rs`, `worker.rs`, `transform.rs`, `synctex.rs`) | Embedded PDFium worker thread, LRU GPU texture cache, coordinate transforms, text selection, and SyncTeX forward/inverse lookup. |
| **Performance Profiler** | `src/perf/mod.rs`, `src/ui/panels/tabs/perf.rs` | Two-level disjoint frame/burst profiler and `RightTab::Perf` live UI (`doc/perf.md`). |
| **Memory Monitor** | `src/monitor.rs` | Unified `MonitoredResource` trait and cleanup UI in `RightTab::Monitor`. |
| **Configuration & AI** | `src/config.rs`, `src/ai.rs` | JSON config schema/themes (`doc/config.md`) and async LLM grammar-check client. |

## Frame & Threading Boundaries

1. **UI Thread (`CCslipsApp::update`):** Runs `perf::begin_frame()`, polls non-blocking channels (`rx_ai`, `rx_build`, `workspace_intel.poll_and_update`, `pdf_state.poll_worker`), renders panels/editor, and flushes `perf::end_frame(frame_was_edit)`.
2. **Background Workers:** PDF rasterization/text extraction (`src/pdf/worker.rs`), workspace `.bib`/`.tex`/file indexing (`src/autocomplete/mod.rs`), LaTeX build execution (`src/actions.rs`), and AI HTTP requests (`src/ai.rs`) run on worker threads and signal `ctx.request_repaint()` on completion.
3. **Documentation Convention:** Overall design lives here (`doc/architecture.md`), per-subsystem implementations live in `doc/<subsystem>.md`, and binding subsystem rules for AI agents live in `doc/rules/<subsystem>.md`.
