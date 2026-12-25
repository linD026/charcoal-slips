# Subsystem Rules: Virtualized Code Editor (`src/editor/`)

Agents modifying `src/editor/`, `src/ui/panels/central.rs`, `src/ui/panels/document_pane.rs`, or editor tabs in `src/ui/panels/general.rs` must follow these rules:

1. **Never Call `flat_text()` on Per-Frame or Keystroke Paths:**
   - `VirtualCodeEditor::flat_text()` materializes `rope.to_string()` and is strictly reserved for explicit on-demand operations (Save, Send-to-AI, Ctrl+F full search, SyncTeX inverse lookup).
   - Per-frame features (`autocomplete`, `overlays`, `find_matching_brackets`, `get_sync_env_edits`, `vertical_cursor`) must read bounded slices via `rope.line(...)` or `rope.slice(...)`.
2. **Strip Trailing Newlines Before `epaint` Layout:**
   - Always pass `line_str_trimmed(line_idx)` (no trailing `\r\n` / `\n`) to `highlight_latex_line` and `fonts().layout_job(...)` so `epaint` stays 1 visual row per logical line.
3. **Never Shape Off-Screen Lines:**
   - `propagate_states_from` may update `start_state`/`end_state` and clear `galley = None`, but `ensure_line_galley` may only be called for visible viewport lines (plus cursor caret / `move_vertical` target line). Keep `evict_distant_galleys` active at `±150` lines.
4. **Maintain `lines.len() == rope.len_lines().max(1)`:**
   - Every mutation to `self.rope` must go through `replace_char_range` / `apply_rope_splice` / `set_text` so `lines`, `cached_flat_text`, and `anchor_char`/`head_char` bounds stay synchronized.
5. **Preserve `egui` Focus Lock, IME & Native Clipboard Events:**
   - Keep `set_focus_lock_filter`, `IMEOutput`, and `Event::Copy`/`Cut`/`Paste` handling intact whenever modifying `input.rs` or `render.rs`.
6. **Invalidate Cached Galleys on `pixels_per_point` Changes:**
   - Always include `ui.ctx().pixels_per_point().to_bits()` in `VirtualCodeEditor::sync_style` so UI zoom (`Ctrl+=`/`Ctrl+-`) and DPI scale changes invalidate stale line galleys before `epaint` tessellation.
7. **Bind `editor_id` Directly via `ui.interact` (AccessKit Invariant):**
   - Never wrap `VirtualCodeEditor::show` in `ui.push_id(editor_id, ...)` or use `allocate_exact_size` with an auto-ID. Always allocate space and call `ui.interact(full_rect, editor_id, ...)` so `request_focus(editor_id)`, `set_focus_lock_filter(editor_id, ...)`, and the AccessKit focus tree node share the exact same `egui::Id`.
8. **Center Current Line on Panel Toggles, Layout Shifts & Jumps:**
   - Whenever a side/PDF panel is opened or collapsed (`res.toggled`), `VirtualCodeEditor::sync_style` invalidates line layouts (`had_prior_layout && layout_changed`), or a jump/tag action (`Ctrl+]`, `Ctrl+T`, `jump_request`) runs, call `center_on_cursor()` / `Align::Center` via `ScrollArea::vertical_scroll_offset` so the current cursor line stays centered in the middle of the editor.
