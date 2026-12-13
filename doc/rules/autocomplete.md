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
