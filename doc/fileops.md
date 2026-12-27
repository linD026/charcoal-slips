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
2. **Scoped macro auto-scan update:** On `Saved` with `Some(path)`, calls `workspace_intel.auto_scan.rescan_saved_file(...)` (reads disk only for `.tex`/`.sty`/`.cls` inside `editor.autocomplete_scan_dirs`).
3. **Hook dispatch:** Dispatches `FileEvent` to `WorkspaceIntelState::on_file_event`:
   - `Saved` with `Some(path)` routes to `handle_saved_file(path)`:
     - Non-LaTeX extensions (other than `.bib`): no-op.
     - Unhydrated index or `.bib`: schedules a full background scan.
     - `.tex`/`.sty`/`.cls`: re-parses only `path` and updates `label_keys` in place; schedules a full background scan only when defined macro names changed or reading fails.
   - `Created`, `Deleted`, `Built`, `WorkspaceChanged`, `ExternalModified`: schedules a full background scan (seeded with `auto_scan.by_trigger` macro names).

## Filesystem & SQLite I/O Frequency Inventory

### 1. Per-Frame (Uncached)

| Operation | Type | Location | When / Frequency |
| --- | --- | --- | --- |
| `fs::metadata` (+ `fs::read_to_string` if `mtime` changed) | Stat / Read | `src/ui/panels/tabs/markdown_view.rs`, `src/ui/panels/general.rs` (`md.refresh(None)`) | **Every frame** while a Markdown tab is active **and** the file is not open in an editor pane (`is_live == false`). Live-buffer tabs skip disk I/O and compare `text_generation` in O(1). |

### 2. Periodic (TTL-Cached)

| Operation | Type | Location | Effective Frequency |
| --- | --- | --- | --- |
| `fs::metadata` (+ `fs::read_to_string` + JSON parse if `mtime` changed) | Stat / Read | `src/main.rs` (`last_config_check`), `src/config.rs` (`sync_config_from_disk_if_modified`) | At most **once every 500 ms** in `CCslipsApp::update()`. |
| `fs::read_dir` via `list_sorted_dir_entries` | Dir list | `src/fileops/workspace.rs`, called by `src/ui/panels/left.rs`, `src/ui/windows/modals.rs`, `src/ui/windows/settings.rs` | Called from UI trees, but cached for **500 ms TTL** (max 256 entries) and cleared immediately on non-`Saved` `FileEventKind`. |
| `fs::metadata` on `.ccslips/AGENT_MEMORY.md` | Stat | `src/ai/chat.rs` (`memory_file_size`) | At most **once every 2 s** while the AI chat panel renders. |

### 3. Editor & File Lifecycle Events (User-Triggered)

| Event / Action | Disk / DB Operations | Location | Frequency |
| --- | --- | --- | --- |
| **Open file (Central / General)** | `fs::read_to_string` + `fs::metadata` (snapshot), plus `save_config()` write on Central (skipped when attaching an existing `SharedBuffer`). | `src/fileops/mod.rs`, `src/ui/panels/general.rs`, `src/fileops/sync.rs` | Once per file open/switch. |
| **Close file (Central)** | Runs `save_current_file()`, then `save_config()`. | `src/fileops/mod.rs` | Once per close. |
| **External sync check (`sync_open_file_from_disk`)** | `fs::metadata` (reads full file only if `mtime` or `len` changed, or file reappeared). Zero periodic polling. | `src/fileops/sync.rs` | On `save_current_file`, `open_file`, `close_file`, and app exit (`close_requested`). |
| **Save (`Ctrl+S` / Build / Exit)** | External sync check (`metadata` + conditional read) -> `fs::write` (skipped if clean, conflicted, or deleted) -> `record_snapshot` (`metadata`) -> `notify_file_event(Saved)`. | `src/fileops/mod.rs`, `src/ui/panels/general.rs` | Once per dirty save. |
| **Post-save hooks (`FileEventKind::Saved`)** | `auto_scan.rescan_saved_file` (1 `fs::read_to_string` if `.tex`/`.sty`/`.cls` inside `autocomplete_scan_dirs`) + `handle_saved_file` (1 `fs::read_to_string` if `.tex`/`.sty`/`.cls`; full scan only on `.bib`, unhydrated state, read failure, or changed macro definitions). | `src/fileops/mod.rs`, `src/autocomplete/auto_scan.rs`, `src/autocomplete/mod.rs` | Once per save (`dir_cache` is preserved). |
| **Resolve last conflict block** | `fs::metadata` + `fs::read_to_string` (plus `ExternalModified` event from Central). | `src/fileops/sync.rs`, `src/ui/panels/general.rs` | Once when the final conflict block is applied or discarded. |
| **Create file / dir** | `OpenOptions::create_new` or `fs::create_dir_all`, invalidates `dir_cache`, emits `Created` (background scan), then opens created file. | `src/fileops/mod.rs` | Once per modal action. |
| **Delete file / dir** | `fs::remove_dir_all` or `fs::remove_file`, removes `auto_scan` rows in RAM (marks `dirty`), `save_config()` if active file deleted, invalidates `dir_cache`, emits `Deleted` (background scan). | `src/fileops/mod.rs` | Once per delete action. |
| **General `[+]` file picker open** | Recursive `list_sorted_dir_entries` (uses 500 ms cache), stored in `Option<PickerDir>`. | `src/ui/panels/general.rs` | Once per menu open. |
| **Save config / panel layout** | `file_mtime` (+ merge-read if modified externally) + `fs::create_dir_all` + `fs::write`. | `src/config.rs` | On config save, workspace switch, panel toggle/resize commit, tab open/close, and exit. |

### 4. Full-Workspace Scans & On-Demand Heavy I/O

| Operation | Disk / DB Operations | Location | Trigger / Frequency |
| --- | --- | --- | --- |
| **Background workspace index scan** | 3 `WalkDir` traversals (`bib`, `tex/sty/cls`, all files minus `build`/`out`) + 1 `fs::read_to_string` per `.bib`/`.tex`/`.sty`/`.cls` file (`tex_contents` kept in RAM for Pass 2 if new macros appear; Pass 2 skipped when all macros are seeded). | `src/autocomplete/mod.rs`, `src/autocomplete/bib.rs`, `src/autocomplete/latex_index.rs` | Startup, `Created`, `Deleted`, `Built`, `WorkspaceChanged`, `ExternalModified`, `.bib` save, or `.tex`/`.sty`/`.cls` save with changed macro definitions. |
| **Auto-scan full workspace** | `WalkDir` over `editor.autocomplete_scan_dirs` (or entire workspace when empty) + `fs::read_to_string` per `.tex`/`.sty`/`.cls`. | `src/autocomplete/auto_scan.rs` | Only when opening a workspace without an `autocomplete_scan_meta` row in SQLite, or on manual rescan. |
| **Workspace Search** | `WalkDir` over all files + `fs::canonicalize` per candidate + `fs::read_to_string` (active file served from RAM). | `src/search/mod.rs` | Once per workspace-wide search submit. |
| **Workspace Replace All** | `WalkDir` + `fs::read_to_string` per file + `fs::write` per modified file + `notify_file_event(Saved)` per modified file. | `src/search/mod.rs` | Once per Replace All action. |
| **PDF -> source sync jump** | 2 `WalkDir` scans (`tex`, and `tex/sty/cls`) + `fs::read_to_string` per file (active file served from RAM). | `src/search/pdf_sync.rs` | Once per PDF click/jump fallback. |
| **PDF load / reload** | `fs::read` whole PDF into memory (worker thread). | `src/pdf/worker.rs` | Startup (if configured), successful LaTeX build, or PDF config change. |
| **AI turn & tools** | Context build: `fs::canonicalize` on open buffers and workspace root. `read_file`: `File::open` + `metadata` (open buffers served from RAM). `list_dir`: `metadata` + `read_dir` + `canonicalize` per entry. `memory`: `symlink_metadata` + `canonicalize` + `File::open` (read), temp-file write + `fs::rename` (write/append), or `fs::remove_file` (clear). | `src/ui/panels/tabs/ai_chat/mod.rs`, `src/ai/agent.rs`, `src/ai/tools/{read_file,list_dir,memory}.rs` | On demand per AI request / tool call. |
| **Clear DB (AI menu)** | SQLite `DELETE` on `pmm_compression` and `pmm_messages` (only if DB exists). | `src/ai/pmm/db.rs` | User menu click only. |

### 5. Startup & Shutdown Only

| Event | Operations | Location | Frequency |
| --- | --- | --- | --- |
| **App startup** | Read (or create default) config JSON + `metadata`; probe/read system fallback font; read `last_opened_file` (+ `metadata`); SQLite `load_pmm` (skips if DB absent); SQLite `auto_scan.load_for_workspace`. | `src/main.rs`, `src/ui/theme.rs`, `src/ai/pmm/db.rs`, `src/autocomplete/auto_scan.rs` | Once per launch. |
| **First PDF worker init** | Extract embedded PDFium shared library to temp dir (`fs::write`, mode `0o700`). | `src/pdf/worker.rs` | Once per process (when no custom library path is configured). |
| **App exit (`close_requested`)** | Save dirty Central + General Editor tabs -> `save_config()` -> `save_pmm_if_non_empty()` (TX, skips if empty) -> `auto_scan.save_if_dirty()` (TX, skips if clean). | `src/main.rs`, `src/ai/pmm/db.rs`, `src/autocomplete/auto_scan.rs` | Once per close (`auto_scan.save_if_dirty()` also runs on workspace switch in `src/config.rs`). |

## Known Optimization Opportunities

1. **Uncached per-frame `fs::metadata` in Markdown preview:** `MarkdownTabState::refresh(None)` checks disk mtime every frame when viewing a Markdown file not open in an editor pane. Adding a short TTL (e.g., 500 ms–2 s matching the other caches) removes that syscall from idle frames.
2. **Duplicate read on `.tex`/`.sty`/`.cls` save inside scan scope:** `notify_file_event` reads the saved file once in `auto_scan.rescan_saved_file` and again in `workspace_intel.handle_saved_file`.
3. **Replace All event burst:** `src/search/mod.rs` emits `notify_file_event(Saved)` per modified file; when multiple files change macro definitions, redundant background scan generations are queued (coalesced by `scan_generation`, though each still triggers the duplicate file read above).
