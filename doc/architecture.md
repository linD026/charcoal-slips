# Charcoal Slips (`ccslips`) Architecture

`ccslips` is a standalone Rust/`eframe` (`egui`) LaTeX editor with integrated PDF preview, bidirectional SyncTeX, workspace symbol intelligence, multi-file search/replace, local AI grammar indexing, and built-in profiling/resource monitoring.

## Subsystem Map

| Subsystem | Location | Responsibility |
| --- | --- | --- |
| **App Shell & Frame Loop** | `src/main.rs`, `src/shortcuts/` (`mod.rs`, `global.rs`, `search.rs`, `editor_format.rs`, `vim_tags.rs`) | `CCslipsApp` state, modular shortcut routing (`Ctrl+S` async save/build/reload, `Ctrl+R` PDF reload, Vim `Ctrl+]`/`Ctrl+T` tag stack), async channel polling, 500 ms + focus-gain disk sync, and `eframe::App::update` orchestration. |
| **Editor & Syntax Highlighting** | `src/editor/` (`mod.rs`, `input.rs`, `render.rs`, `syntax.rs`, `vertical.rs`), `src/ui/panels/central.rs` | Virtualized `ropey::Rope` editor, per-line incremental LaTeX lexer (`highlight_latex_line`), `Arc<Galley>` cache, lockstep gutter, solid focused `|` caret, inline spacer widgets for conflict diff boxes, bracket matching, and `\begin`/`\end` sync (`doc/editor.md`). |
| **Panels & Windows** | `src/ui/` (`toolbar.rs`, `panels/{mod,left,central,pdf,right}.rs`, `panels/tabs/{ai_index,perf}.rs`, `windows/{modals,search,settings}.rs`) | Unified top toolbar, collapsible left workspace tree, right utility tabs (`Index`, `Terminal`, `Monitor`, `Perf`), PDF panel with permanently visible solid scrollbars, and floating windows/modals including Help guidelines. |
| **Autocomplete & Workspace Intel** | `src/autocomplete/` (`mod.rs`, `bib.rs`, `latex_index.rs`, `editor_overlay.rs`) | Single unified `WorkspaceIntelState` (`.bib`/`.tex`/file indexing with case-insensitive BibTeX lookup), normalized `src → bib → fig → tab → root → global` priority order (first-wins defs, filtered refs), full-token completion replacement (`token_end_from`), and non-interactive generation-keyed live hover cards (per-key vs command prefix). |
| **File Operations, Hooks & Sync** | `src/fileops/` (`mod.rs`, `hooks.rs`, `sync.rs`, `workspace.rs`) | File/directory create & delete modals, shared `relative_workspace_path` / `workspace_tier` / `WalkDir` helpers, `FileOpHook` lifecycle bus (`Saved`, `Created`, `Deleted`, `Built`, `WorkspaceChanged`, `ExternalModified`), and `OpenFileSyncState` (500 ms + focus-gain + pre-save detection, undoable clean reload, guarded saves, and inline conflict blocks). |
| **Shared Text Diff & Matching** | `src/text_diff.rs` | Common prefix/suffix-trimmed LCS word diff, `LayoutJob` diff formatter, line-level `compute_diff_hunks`, and char-offset `locate_text_block` shared by AI Index and external conflict review. |
| **Search & PDF Sync** | `src/search/` (`mod.rs`, `pdf_sync.rs`) | Multi-file search/replace engine and float-first (`figure`/`table` + `\input`) → exact-section-first → hierarchical plain-PDF / macro-usage fallback matching for PDF clicks. |
| **PDF Viewer & SyncTeX** | `src/pdf/` (`state.rs`, `worker.rs`, `transform.rs`, `synctex.rs`) | Embedded PDFium worker thread, LRU GPU texture cache, direct `last_scroll_offset` zoom anchoring, coordinate transforms, visual-line `FloatHint` & `section_hint` extraction, text selection, and SyncTeX forward/inverse lookup. |
| **Performance Profiler** | `src/perf/mod.rs`, `src/ui/panels/tabs/perf.rs` | Two-level disjoint frame/burst profiler and `RightTab::Perf` live UI (`doc/perf.md`). |
| **Memory Monitor** | `src/monitor.rs` | Unified `MonitoredResource` trait and cleanup UI in `RightTab::Monitor` (covering editor, logs, `WorkspaceIntelState`, `TagStack`, `OpenFileSyncState`, PDF/SyncTeX caches, search, AI index, PDFium, and profiler). |
| **Configuration & AI** | `src/config.rs`, `src/ai/` (`mod.rs`, `agent.rs`, `providers/ollama.rs`, `tools/grep_para.rs`, `pmm/{prompts,context}.rs`) | JSON config schema/themes (`doc/config.md`) and restricted multi-turn Ollama `/api/chat` grammar/reasoning agent (`doc/ai.md`). |

## Frame & Threading Boundaries

1. **UI Thread (`CCslipsApp::update`):** Runs `perf::begin_frame()`, performs 500 ms + focus-gain config and active-file disk sync checks (scheduling `request_repaint_after(500ms)`), polls non-blocking channels (`rx_ai`, `rx_build`, `workspace_intel.poll_and_update`, `pdf_state.poll_worker`), renders panels/editor (including inline conflict diff boxes inside reserved viewport spacers), and flushes `perf::end_frame(frame_was_edit)`.
2. **Background Workers:** PDF rasterization/text extraction (`src/pdf/worker.rs`), workspace `.bib`/`.tex`/file indexing (`src/autocomplete/mod.rs`), LaTeX build execution (`src/pdf/mod.rs`), and AI HTTP requests (`src/ai.rs`) run on worker threads and signal `ctx.request_repaint()` on completion.
3. **Documentation Convention:** Overall design lives here (`doc/architecture.md`), per-subsystem implementations live in `doc/<subsystem>.md`, and binding subsystem rules for AI agents live in `doc/rules/<subsystem>.md`.
