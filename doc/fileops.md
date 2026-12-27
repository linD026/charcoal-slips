# File Operations, Sync & I/O Inventory (`src/fileops/`)

`src/fileops/` coordinates workspace file mutations, lifecycle hooks, external modification detection, and cached directory discovery. This document also catalogs every filesystem and SQLite operation across `src/` by execution frequency so I/O hotspots remain easy to audit.

## Module Layout

| File | Responsibility |
| --- | --- |
| `src/fileops/mod.rs` | `FileOperation` modal state, `CCslipsApp::notify_file_event`, create/delete execution, `save_current_file`, `write_current_file_unchecked`, `finish_file_save` (split-view snapshot sync), `open_file`, and `close_file`. |
| `src/fileops/hooks.rs` | `FileEventKind` (`Saved`, `Created`, `Deleted`, `Built`, `WorkspaceChanged`, `ExternalModified`), `FileEvent`, `FileOpHook`, and `dispatch_file_hooks`. |
| `src/fileops/sync.rs` | `OpenFileSyncState`, `ExternalFileState`, `ConflictBlock`, event-driven `sync_open_file_from_disk`, block-level apply/discard conflict resolution, and `MonitoredResource` reporting. |
| `src/fileops/workspace.rs` | `WalkDir`-based `collect_workspace_files`, `list_sorted_dir_entries` (500 ms TTL cache, max 256 entries, cleared by `invalidate_dir_cache`), `resolve_workspace_path`, `canonical_wd_if_needed`, `relative_workspace_path` / `relative_workspace_path_with_canon`, `tier_from_relative_path`, `workspace_tier`, and `sort_paths_by_workspace_priority`. |

## Lifecycle Hook Routing

`CCslipsApp::notify_file_event(kind, path)` runs:

1. **Directory cache invalidation:** Calls `invalidate_dir_cache()` for every event except `Saved`.
2. **Unified `Saved` handling:** On `Saved` with `Some(path)`, calls `workspace_intel.handle_saved_file(&working_dir, &autocomplete_scan_dirs, path, None)` — reading disk **once** to update both `auto_scan` (if inside `editor.autocomplete_scan_dirs`, without overwriting `has_scan_meta`/`scan_dirs_used`) and `latex_index` (re-parsing only `path` and refreshing `label_keys` in place; scheduling a full background scan only when macro definitions changed, the file is `.bib`, state is unhydrated, or reading failed).
3. **Other event dispatch:** Dispatches `Created`, `Deleted`, `Built`, `ExternalModified` (full background scan seeded with `auto_scan.by_trigger` macro names), and `WorkspaceChanged` (`reset_for_workspace_change()` clears stale workspace data before scheduling a fresh scan).

## Filesystem & SQLite I/O Frequency Inventory

### 1. Per-Frame (Uncached)

No uncached filesystem syscalls remain on idle rendered frames.

### 2. Periodic (TTL-Cached)

| Operation | Type | Location | Effective Frequency |
| --- | --- | --- | --- |
| `fs::metadata` (+ `fs::read_to_string` if `mtime` changed) | Stat / Read | `src/ui/panels/tabs/markdown_view.rs`, `src/ui/panels/general.rs` (`md.refresh(None)`) | At most **once every 500 ms** while a Markdown tab is active and not open in an editor pane (`is_live == false`). Live-buffer tabs skip disk I/O and compare `text_generation` in O(1). |
| `fs::metadata` (+ `fs::read_to_string` + JSON parse if `mtime` changed) | Stat / Read | `src/main.rs` (`last_config_check`), `src/config.rs` (`sync_config_from_disk_if_modified`) | At most **once every 500 ms** in `CCslipsApp::update()`. |
| `fs::read_dir` via `list_sorted_dir_entries` | Dir list | `src/fileops/workspace.rs`, called by `src/ui/panels/left.rs`, `src/ui/windows/modals.rs`, `src/ui/windows/settings.rs` | Cached behind `Arc` for **500 ms TTL** (max 256 entries, zero path-list clones per hit) and cleared immediately on non-`Saved` `FileEventKind`. |
| `fs::metadata` on `.ccslips/AGENT_MEMORY.md` | Stat | `src/ai/chat.rs` (`agent_memory_size`) | At most **once every 2 s** while the AI chat panel renders. |
| `fs::read_to_string("/proc/self/status")` (`VmRSS:`) | Procfs read | `src/monitor.rs` (`process_rss_bytes`) | At most **once every 1 s** while `RightTab::Monitor` is open (Linux only; page-size independent). |

### 3. Editor & File Lifecycle Events (User-Triggered)

| Event / Action | Disk / DB Operations | Location | Frequency |
| --- | --- | --- | --- |
| **Open file (Central / General)** | `fs::read_to_string` + `fs::metadata` (snapshot), plus `save_config()` write on Central (skipped when attaching an existing `SharedBuffer`). | `src/fileops/mod.rs`, `src/ui/panels/general.rs`, `src/fileops/sync.rs` | Once per file open/switch. |
| **Close file (Central)** | Runs `save_current_file()`, then `save_config()`. | `src/fileops/mod.rs` | Once per close. |
| **External sync check (`sync_open_file_from_disk`)** | `fs::metadata` (reads full file only if `mtime` or `len` changed, or file reappeared). Zero periodic polling. | `src/fileops/sync.rs` | On `save_current_file`, `open_file`, `close_file`, and app exit (`close_requested`). |
| **Save (`Ctrl+S` / Build / Exit)** | External sync check (`metadata` + conditional read) -> `fs::write` (skipped if clean, conflicted, or deleted) -> `record_snapshot` (`metadata`) -> `notify_file_event(Saved)`. | `src/fileops/mod.rs`, `src/ui/panels/general.rs` | Once per dirty save. |
| **Post-save hook (`FileEventKind::Saved`)** | Single `fs::read_to_string` for `.tex`/`.sty`/`.cls` inside `workspace_intel.handle_saved_file` (updates both `auto_scan` and `latex_index`; full scan only on `.bib`, unhydrated state, read failure, or changed macro definitions). | `src/fileops/mod.rs`, `src/autocomplete/mod.rs`, `src/autocomplete/auto_scan.rs` | Once per save (`dir_cache` is preserved). |
| **Resolve last conflict block** | `fs::metadata` + `fs::read_to_string` (plus `ExternalModified` event from Central). | `src/fileops/sync.rs`, `src/ui/panels/general.rs` | Once when the final conflict block is applied or discarded. |
| **Create file / dir** | `OpenOptions::create_new` or `fs::create_dir_all`, invalidates `dir_cache`, emits `Created` (background scan), then opens created file. | `src/fileops/mod.rs` | Once per modal action. |
| **Delete file / dir** | `fs::remove_dir_all` or `fs::remove_file`, removes `auto_scan` rows in RAM (marks `dirty`), `save_config()` if active file deleted, invalidates `dir_cache`, emits `Deleted` (background scan). | `src/fileops/mod.rs` | Once per delete action. |
| **General `[+]` file picker open** | Recursive `list_sorted_dir_entries` (uses 500 ms cache), stored in `Option<PickerDir>`. | `src/ui/panels/general.rs` | Once per menu open. |
| **Save config / panel layout** | `file_mtime` (+ merge-read if modified externally) + `fs::create_dir_all` + `fs::write`. | `src/config.rs` | On config save, workspace switch, panel toggle/resize commit, `cycle_pane_tab` expanding the panel, `swap_central_and_general_editor`, active-file open/close/delete, and exit. |

### 4. Full-Workspace Scans & On-Demand Heavy I/O

| Operation | Disk / DB Operations | Location | Trigger / Frequency |
| --- | --- | --- | --- |
| **Background workspace index scan** | 3 `WalkDir` traversals (`bib`, `tex/sty/cls`, all files minus `build`/`out`) + 1 `fs::read_to_string` per `.bib`/`.tex`/`.sty`/`.cls` file (`tex_contents` kept in RAM for Pass 2 if new macros appear; Pass 2 skipped when all macros are seeded). | `src/autocomplete/mod.rs`, `src/autocomplete/bib.rs`, `src/autocomplete/latex_index.rs` | Startup, `Created`, `Deleted`, `Built`, `WorkspaceChanged`, `ExternalModified`, `.bib` save, or `.tex`/`.sty`/`.cls` save with changed macro definitions. |
| **Auto-scan full workspace** | `WalkDir` over `editor.autocomplete_scan_dirs` (or entire workspace when empty) + `fs::read_to_string` per `.tex`/`.sty`/`.cls`. | `src/autocomplete/auto_scan.rs` | Only when opening a workspace without an `autocomplete_scan_meta` row in SQLite, or on manual rescan. |
| **Workspace Search** | `WalkDir` over all files + `fs::canonicalize` per candidate + `fs::read_to_string` (active file served from RAM). | `src/search/mod.rs` | Once per workspace-wide search submit. |
| **Workspace Replace All** | `save_all_open_editors()` + `WalkDir` + `fs::read_to_string` per file + `fs::write` per modified file + in-memory `handle_saved_file(..., Some(&new_content))` + single `invalidate_dir_cache()`. | `src/search/mod.rs` | Once per Replace All action (zero re-reads). |
| **PDF -> source sync jump** | 2 `WalkDir` scans (`tex`, and `tex/sty/cls`) + `fs::read_to_string` per file (active file served from RAM). | `src/search/pdf_sync.rs` | Once per PDF click/jump fallback. |
| **PDF load / reload** | `fs::read` whole PDF into memory (worker thread). | `src/pdf/worker.rs` | Startup (if configured), successful LaTeX build, or PDF config change. |
| **AI turn & tools** | Context build: `fs::canonicalize` on open buffers and workspace root. `read_file`: `File::open` + `metadata` (open buffers served from RAM). `list_dir`: `metadata` + `read_dir` + `canonicalize` per entry. `memory`: `symlink_metadata` + `canonicalize` + `File::open` (read), temp-file write + `fs::rename` (write/append), or `fs::remove_file` (clear). | `src/ui/panels/tabs/ai_chat/mod.rs`, `src/ai/agent.rs`, `src/ai/tools/{read_file,list_dir,memory}.rs` | On demand per AI request / tool call. |
| **Clear DB (AI menu)** | SQLite `DELETE` on `pmm_compression` and `pmm_messages` (only if DB exists). | `src/ai/pmm/db.rs` | User menu click only. |

### 5. Startup & Shutdown Only

| Event | Operations | Location | Frequency |
| --- | --- | --- | --- |
| **App startup** | Read (or create default) config JSON + `metadata`; probe/read system fallback font; read `last_opened_file` (+ `metadata`); SQLite `load_pmm` (skips if DB absent); SQLite `auto_scan.load_for_workspace`. | `src/main.rs`, `src/ui/theme/mod.rs`, `src/ai/pmm/db.rs`, `src/autocomplete/auto_scan.rs` | Once per launch. |
| **First PDF worker init** | Extract embedded PDFium shared library to temp dir (`fs::write`, mode `0o700`). | `src/pdf/worker.rs` | Once per process (when no custom library path is configured). |
| **App exit (`close_requested`)** | Save dirty Central + General Editor tabs -> `save_config()` -> `save_pmm_if_non_empty()` (TX, skips if empty) -> `auto_scan.save_if_dirty()` (TX, skips if clean). | `src/main.rs`, `src/ai/pmm/db.rs`, `src/autocomplete/auto_scan.rs` | Once per close (`auto_scan.save_if_dirty()` also runs on workspace switch in `src/config.rs`). |

## Known Optimization Opportunities

1. **Plain-PDF inverse jump repeated reads:** `src/search/pdf_sync.rs` still reads `.tex` files across multiple fallback passes and projects LaTeX source per candidate window instead of caching file contents once per jump.
2. **Duplicate `save_general_editor_at` vs. `sync.rs` logic:** External conflict checking in `src/ui/panels/general.rs` remains partially separate from `src/fileops/sync.rs`.
