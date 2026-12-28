# Subsystem Rules: LaTeX Intelligence, Autocomplete & Hover (`src/autocomplete/`)

Agents modifying `src/autocomplete/` must follow these rules:

1. **Single Unified Workspace Cache:**
   - Keep all BibTeX, LaTeX label/macro/acronym/reference, and workspace file intelligence inside `WorkspaceIntelState` (`src/autocomplete/mod.rs`); do not reintroduce separate duplicate mtime caches.
2. **Hierarchical Priority Order (`src/` → `bib/` → `fig/` → `tab/` → root → global):**
   - Always normalize paths via `fileops::relative_workspace_path` and order files/definitions/references via `fileops::workspace_tier` (`src` → `bib` → `fig` → `tab` → root → global).
   - Definitions (`labels`, `macros`, `acronyms`, `bib_index.entries`) are first-wins in tier order so `old/` / `archive/` never overwrite `src/` or root files.
   - Reference lists (`refs_by_target`) are sorted by tier and omit tier-5 (`global`) entries whenever tier `0..=4` references exist.
3. **Single-Shot, Full-Token Autocomplete Replacement:**
   - Clear `active_menu` before applying a `Tab`/`Enter` completion, and replace up to `VirtualCodeEditor::token_end_from(end_char)` for non-`$CURSOR$` insertions so mid-token accepts never leave duplicated key suffixes.
4. **Non-Interactive, Generation-Keyed Hover Cards:**
   - Keep `latex_hover_card` `.interactable(false)` and invalidate `HoverCardState` on `VirtualCodeEditor::text_generation()` changes and `WorkspaceIntelState::just_hydrated`.
   - Clone at most `MAX_HOVER_REFS_SHOWN` (25) `RefLocation` entries into `HoverCardBody::Definition` while displaying the full `total_refs` count.
5. **Save Fast Path vs. Incremental Background Rescan:**
   - Keep `handle_saved_file` → `reindex_single_file` as the single-file save path (re-parses only the saved file; triggers a background rescan only when its macro definitions change).
   - Background rescans use `LatexWorkspaceIndex::scan_workspace_incremental()` with compact `FileStatus { len, modified }` and `indexed_macros`: untouched files reuse `prev.per_file` without Pass 1 reads or raw-text buffering, modified `.tex` files buffer raw contents only up to `MAX_PASS2_BUFFER_BYTES` (2 MiB), and overflow paths (plus untouched files needing newly added macros) stream one file at a time in Pass 2.
   - `reindex_single_file()` removes `file` from `file_statuses` and does **not** add unindexed macros to `indexed_macros`, so follow-up background rescans still re-read the saved file from disk and run Pass 2 on untouched `.tex` files.
