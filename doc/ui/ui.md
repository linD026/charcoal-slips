# UI Subsystem Architecture (`src/ui/`)

Detailed design reference for Charcoal Slips (`ccslips`) panels, floating windows, shared theming helpers, Markdown/math rendering, and popup overlays. Theme palette tokens and constellation parameters live in [doc/ui/theme_gilded_bastion.md](theme_gilded_bastion.md); binding agent rules live in [doc/rules/ui.md](../rules/ui.md).

## 1. Layout Overview

```text
+---------------------------------------------------------------------------------+
| Global Toolbar (src/ui/toolbar.rs)   [Settings] [New/Del] [Build] [Theme] [Help]|
+---------------+------------------------+-----------------------+----------------+
| Left Sidebar  | Central Editor         | General Panel         | Right Utility  |
| Workspace     | (central.rs)           | (general.rs)          | (right.rs)     |
| (left.rs)     | [active.tex x]         | [main.pdf][md][tex][+]| Chat/Term/     |
| Dir tree &    | DocumentPane /         | PDF, Markdown preview,| Monitor/Perf   |
| context menus | VirtualCodeEditor      | or split Editor tabs  | (AI Chat UI)   |
+---------------+------------------------+-----------------------+----------------+
  Floating Windows (windows/): Settings, Tools, Context & Compression, Help,
                               Find & Replace, Create/Delete File Modals
  Popups (autocomplete/):      Two-panel Completion Popup, LaTeX Hover Card
```

## 2. Module Map

| File | Responsibility |
| --- | --- |
| `src/ui/mod.rs` | Module exports (`markdown`, `math`, `panels`, `theme`, `toolbar`, `windows`). |
| `src/ui/theme.rs` | `ResolvedCitadel`, `UiPalette`, chamfer geometry, gradient meshes, `lerp_color`, `active_file_row_shape`, `paint_concentric_moat_frame`, `constellation_shapes`/`paint_constellation_field`/`paint_constellation_slot`, `chamfered_cta_button`, `themed_checkbox`, `pill_badge`/`pill_badge_filled`/`pill_badge_tip`, `format_duration_ms`, and startup system Unicode fallback font loader (`install_system_fallback_font`, zero bundled TTFs). |
| `src/ui/toolbar.rs` | Full-width `TopBottomPanel` consolidating `Settings`, file actions (`📄+`, `📁+`, `🗑`), async `Build` CTA and status, named theme toggle (`🌙 Bastion` / `☀ Light`), UI zoom (`🔍-`/`🔍+`), AI Grammar action, PDF controls, and right-aligned `❓ Help`. |
| `src/ui/panels/mod.rs` | Shared `render_collapsible_side_panel()` chrome, `PanelSide`, `FoldStripButton` (`32px` folded icon strip), `cycle_match_index()`, and `render_match_navigator()`. |
| `src/ui/panels/left.rs` | Collapsible workspace directory tree (`render_dir_tree`), gold-washed active file row, and context menus (auto-opening `.md` in General Panel or routing to split Editor). |
| `src/ui/panels/central.rs` | `CentralPanel` hosting the active file tab bar, deleted-file notice, external conflict bottom banner, vertical-edit input routing, and primary `VirtualCodeEditor`. |
| `src/ui/panels/document_pane.rs` | Shared `DocumentPane` state/rendering used by both Central and General Editor tabs, tab chip rendering (`render_tab_chip_frame`, `render_file_tab_chip`), inline external conflict diff boxes, bottom conflict iterator bar, search/bracket overlays, and vertical-cursor rendering. |
| `src/ui/panels/general.rs` | Dynamically tabbed middle-right panel (`GeneralTabItem::{Pdf, Markdown, Editor}`), pinned `[main.pdf 🔄]` tab, ephemeral `[+]` directory picker cache (freed when closed), shared `SharedBuffer` split editing, and `<-> Swap` with Central. |
| `src/ui/panels/pdf.rs` | Embedded PDF viewer viewport, zoom/scroll anchoring, selection highlights, and forward/inverse SyncTeX click dispatch. |
| `src/ui/panels/right.rs` | Collapsible right utility panel with frameless `Chat`, `Terminal`, `Monitor`, and `Perf` tabs and live content views. |
| `src/ui/panels/tabs/ai_chat/mod.rs` | AI Chat tab layout, top controls bar (endpoint/model/think/PMM/Clear/Tools/Memory + exact-width `Send`), scrollable card timeline, constellation canvas, and deferred card actions (`Rerun`, `Add to Memory`, source jumps). |
| `src/ui/panels/tabs/ai_chat/cards.rs` | `You` and `Assistant` chamfered cards, status pills (`Done` using `pill_badge_filled` in verdigris sage), collapsible thinking boxes (4–5 line tail preview), live retry notices, sub-agent progress cards, word-level diff rendering, and `Steps & Debug Details`. |
| `src/ui/panels/tabs/markdown_view.rs` | General Panel Markdown tab state/rendering (prefers live in-memory buffer over disk). |
| `src/ui/panels/tabs/perf.rs` | Live `RightTab::Perf` profiler metrics and controls (`doc/perf.md`). |
| `src/ui/windows/mod.rs` | `floating_window()` helper (constrained to `ctx.screen_rect()`, collapsible disabled, resizable enabled) and `with_window_constellation()` shared modal backdrop (vertical keep gradient, faint constellation linework, inner hairline, centered Venetian crimson trapezoid crest). |
| `src/ui/windows/settings.rs` | Elevated `Settings` window (`Build`, `Editor`, `AI`, `UI`, `Raw JSON`) with flat `Config:` bar, top-chamfered section tabs on a dark-gold baseline, live `Panel Widths` reset logic, steel-blue checked checkboxes (`themed_checkbox`), and expandable AI system prompt previews. |
| `src/ui/windows/tools.rs` | Floating `🛠 AI Tools & System Prompts` inspector showing unified tools, `ToolScope`, and compiled main-agent guidelines. |
| `src/ui/windows/context.rs` | Floating `Context & Compression` window with painted 2D token cell grid (`16×8`), category breakdown, and hybrid compression controls. |
| `src/ui/windows/modals.rs` | `render_help_window()` (`❓ Keyboard Shortcuts & Help` with live filter) and Create/Delete file operation modals. |
| `src/ui/windows/search.rs` | Floating `🔍 Find & Replace` window with global counts, replacement progress, and clickable per-file match summaries. |
| `src/ui/markdown.rs` | Lightweight `LayoutJob` Markdown renderer: `#`–`######`, fenced code blocks with `2px` accent left bar, nested blockquotes (`MAX_QUOTE_DEPTH = 6`), nested unordered/ordered/task lists with vector bullets, GFM pipe tables (with `<br>` lists, escaped pipes, and horizontal scroll fallback), gradient horizontal rules, and inline `**bold**`/`*italic*`/`` `code` ``/`~~strike~~`/`$...$` spans. |
| `src/ui/math.rs` | 2D inline and display LaTeX math layout (`\frac`, `\sqrt`, subscripts/superscripts, style wrappers). |

## 3. Shared Chrome & Theme Utilities (`src/ui/theme.rs`)

- **Palette Resolution:** `UiPalette::from_app()` parses the active theme's `terminal` semantic colors plus `citadel` (defaulting to `CitadelTheme::gilded_bastion()` when `dark_mode` is `true` and `citadel` is omitted). `UiPalette::markdown_style(font_size)` derives a complete `MarkdownStyle` for either dark or light mode.
- **Mesh & Polygon Primitives:** `chamfered_points()` (8-vertex clamped 45° octagon) and `top_chamfered_points_asym()` (6-vertex flat-bottom tab chip with independent top-left/top-right chamfers) back `chamfered_gradient_shape()`, `paint_vertical_gradient()`, `paint_horizontal_3stop_gradient()`, and `paint_concentric_moat_frame()`.
- **Behind-Content Constellation Slots:** `constellation_shapes()` produces pure `Vec<egui::Shape>` guaranteed to lie inside `rect` by convexity. Callers either paint immediately (`paint_constellation_field`) or reserve a `ShapeIdx` before emitting widgets and populate it after layout (`paint_constellation_slot`), ensuring constellation lines never cover text inside floating windows, autocomplete popups, or hover cards.
- **Shared Controls & Badges:** `chamfered_cta_button()` uses `ui.spacing().button_padding` so CTA buttons match `egui::Button` width invariants (`Send` never overflows the AI Chat row). `pill_badge_filled()` is shared by `pill_badge()` and `pill_badge_tip()` (and directly by the `Done` badge for explicit sage background fill).
- **System Symbol Fallback Font:** `install_system_fallback_font()` appends one installed system font containing `U+2192` (`→`) behind both `Proportional` and `Monospace` default families via `fc-list`/`fc-match` (Linux), system math/symbol fonts (macOS), or `WINDIR\Fonts` (Windows) without bundling TTF files.

## 4. Layout & Width Invariants

These invariants prevent frame-by-frame width drift and visual clipping under `egui 0.27`:

1. **Zero Outer `SidePanel` Margin:** `render_collapsible_side_panel()` keeps `outer_frame.inner_margin = egui::Margin::ZERO` because `egui 0.27` pushes `rect.max.x` past `panel_rect` when outer margins are non-zero. Visual padding is applied strictly via an inner `Frame` (`Margin::symmetric(8.0, 6.0)`), and Citadel borders are painted *inside* that existing padding so configured widths never shift.
2. **Separate Folded Panel IDs:** Collapsed `32px` icon strips use `egui::Id::new((id, "folded"))` so folding never overwrites persisted expanded widths (`left_panel_width`, `general_panel_width`, `right_panel_width`).
3. **Explicit Width Resets:** `finish_config_update()` (`src/config.rs`) clears cached `egui::containers::panel::PanelState` only when configured panel widths change explicitly (e.g., via `Settings -> UI`), letting saved changes apply live without fighting mouse drag resizing.
4. **Frameless Right Tabs & Exact `Send` Sizing:** Right panel tab headers use `.frame(false)` with an overlay `2px` top stroke (0 px extra horizontal width). In `ai_chat/mod.rs`, `send_w` is measured directly with `ui.fonts().layout_no_wrap("Send", ...)` + `ui.spacing().button_padding.x * 2.0` inside `inner_w = (panel_max_w - 18.0).max(100.0)` so the controls bar never triggers a panel expansion loop.
5. **Solid Floating Window Chrome:** All floating windows inherit `Frame::window` (with global `visuals.window_fill = c.keep_modal_grad[0]` set in `src/main.rs`). Never replace a floating window frame with `Frame::none()`, because `ui.painter()` clips strictly below the title bar and leaves the title bar transparent.
6. **Bounded Windows & Grids:** Resizable windows follow [doc/rules/ui.md](../rules/ui.md) — right-align trailing buttons first in input bars, reserve `ui.spacing().scroll` inside `ScrollArea`, and wrap dynamic labels.

## 5. Popup Overlays (`src/autocomplete/`)

- **Two-Panel Autocomplete Popup (`src/autocomplete/mod.rs`):** `autocomplete_list_popup` (compact kind/display rows, max height `260px`) sits next to `autocomplete_detail_popup` (structured BibTeX/macro/label detail card, max height `300px`). Both allocate a background `ShapeIdx` inside `egui::Frame::popup` and paint faint constellation linework via `paint_constellation_slot()`.
- **LaTeX Hover Card (`src/autocomplete/editor_overlay.rs`):** Non-interactive `latex_hover_card` tooltip showing definition/reference sites with the same behind-content `paint_constellation_slot()` pattern.

## 6. UI Regression Tests

- `ui::theme::tests::gilded_bastion_palette_parses_without_fallback_and_clamps_chamfers` — checks all `CitadelTheme::gilded_bastion()` hex strings parse cleanly, constellation density increases monotonically sparse→dense, and chamfer helpers clamp on tiny rects.
- `ui::theme::tests::fallback_font_definitions_append_after_defaults` & `read_candidate_font_rejects_non_ttf_and_missing_paths` — verify system symbol fallback installation.
- `ui::panels::tests::folded_and_expanded_panels_never_overlap` — verifies all open/folded combinations remain disjoint with stable widths under Gilded Bastion Dark.
- `ui::panels::tabs::ai_chat::tests::ai_chat_controls_width_stays_stable_under_citadel` — runs 20 frames confirming `right_panel` width never drifts under `chamfered_cta_button`.
- `ui::windows::settings::tests::settings_window_width_stays_bounded_across_all_tabs` — checks `Settings` never runs away across all 5 tabs.
- `autocomplete::tests::two_panel_autocomplete_popup_renders_independent_rects_without_overlap` — renders both completion popups with `CitadelTheme::gilded_bastion()` active and verifies bounded, non-overlapping rects.
- `ui::markdown::tests::*` and `ui::math::tests::*` — verify Markdown parsing, tables, `<br>` lists, nested blockquotes, and 2D math rendering without panicking.
