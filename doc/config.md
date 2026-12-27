# Configuration & Themes (`src/config.rs`)

### Part I: The JSON Theme Architecture

Hardcoded `egui` visuals have been entirely replaced by a highly configurable JSON structure (`ThemeConfig`) supporting dual Light/Dark modes, Hex string parsing, and distinct alpha-channel transparency.

* **Hex Parsing & Fallbacks:** The engine supports 6-character (`#RRGGBB`) and 8-character (`#RRGGBBAA`) hex codes. If an invalid string is provided in the JSON, the parser intercepts the failure, logs a terminal error, and gracefully falls back to a high-contrast default (Magenta) to prevent application crashes.
* **Visual Scoping (The "Translucent Conflict"):** Setting a global transparent selection background makes text highlighting beautiful but renders the File Tree selection invisible in Light Mode. 
    * *Global Scope:* The app applies a solid `ui_selection_bg` globally for the file tree and menus.
    * *Local Scope:* Directly before rendering `VirtualCodeEditor`, the app calls `ui.visuals_mut()` to temporarily override the selection background with the translucent `editor_selection_bg`.
* **Borrow-Safe Rendering Extraction:** Because `egui` requires mutable access to text buffers, passing configuration colors dynamically can trigger `E0500` / `E0502` borrow panics. The architecture avoids this by extracting/cloning the required theme values at the top of render functions (e.g., Central) or split-borrowing non-overlapping fields (e.g., General Editor tabs in `src/ui/panels/general.rs`) before mutable UI building begins.

### Part II: Configuration Schema (`CCslipsConfig` in `src/config.rs`)

`CCslipsConfig` is loaded from `.ccslips/config_charcoal_slips.json` (and hot-reloaded on external mtime changes every 500 ms). Missing newer fields default cleanly via `#[serde(default)]`:

- **`ai` (`AiConfig`):** `api_format` (`"ollama"` | `"openai"`), `url` (exact endpoint, never rewritten), `api_key` (optional Bearer token; env fallback `OLLAMA_API_KEY` or `OPENAI_API_KEY`/`LLM_API_KEY`), `model`, `system_prompt`, `think`, `think_effort` (`"off" | "auto" | "low" | "medium" | "high"`), `max_turns` (default `10`), `num_ctx`, `max_tokens`, `temperature` (optional), `timeout_secs`, `retry_max_attempts` (default `3`), `retry_wait_secs` (default `60`), `max_subagents` (default `6`), `max_concurrent_subagents` (default `3`), `subagent_max_turns` (default `8`), `post_join_min_turns` (default `2`), `pmm_max_messages`, `pmm_max_chars`, `read_file_max_lines` (default `400`), `read_file_max_bytes` (default `24576`), `list_dir_max_entries` (default `200`), `memory_max_bytes` (default `16384`). Configurable live in the floating `Settings -> AI` tab (`src/ui/windows/settings.rs`), which groups fields with plain-language descriptions and click-to-expand system prompt previews.
- **`build` (`BuildConfig`):** `command`, `working_directory`, `auto_save_before_build`, `pdf_path` (default `"main.pdf"`), `pdfium_lib_path` (optional override for embedded PDFium).
- **`editor` (`EditorConfig`):** `font_size`, `autocomplete_cmds`, `autocomplete_scan_dirs` (default `["./src", "./figs", "./tab"]`; empty scans whole workspace; editable as CSV with a `Rescan Macros` button in `Settings -> Editor`), `bib_dir`, `last_opened_file`, `label_cmds`.
- **`ui` (`UiConfig`):** `left_panel_width`, `general_panel_width`, `right_panel_width`, `show_left_panel`, `show_general_panel`, `show_right_panel`, `zoom_factor`, `dark_mode`, `light_theme`, `dark_theme`.
  - Each `ThemeConfig` carries a display `name` (`"Gilded Bastion Dark"` replaces the old dark theme; `"Light"` for light mode) and an optional `citadel` (`CitadelTheme`) geometry/gradient block powering 45° bastion chamfers (`8px` panes/modals, `5px` active tabs/CTAs, `6px` chat cards, `2px` inputs), concentric double-line moat framing (`#C8A25A` outer gold / `2px` `#0E0E14` trench / `#343140` inner wall), symmetrical toolbar & vertical panel gradients, Venetian crimson gradient CTAs (`#B0364C -> #752032` for `Build`, `Save & Apply`, `Send`), a centered `96×3px` Venetian crimson crest bar inside `Settings`, antique-gold active `Workspace` row wash, verdigris sage `Done` badges (`#6EC4A7` on `#1E3D36`), Markdown preview styling, and faint deterministic geometric constellation linework (`paint_constellation_field` in `src/ui/theme.rs`) biased across `LeftToRight` (toolbar), `TopLeftToBottomRight` (AI Chat canvas), `TopToBottom` (sidebars), and `OuterCorners` (central & general panes).

---


