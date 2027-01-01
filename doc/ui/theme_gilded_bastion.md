# Gilded Bastion Dark Theme (`src/ui/theme/`, `src/config.rs`)

**Gilded Bastion Dark** is the built-in dark theme for **Charcoal Slips (`ccslips`)**, replacing the legacy dark mode and the earlier Bourtange Citadel iteration. `Light` mode (`default_light_theme`) remains intact and untouched whenever `ui.dark_mode` is `false`.

## 1. Visual Identity & Architectural Principles

- **Symmetrical Concentric Star Fortress Layout:** A deep obsidian moat (`#0E0E14`) frames four panes with `6px` gutters. Outer flanking sidebars (`Workspace` and `Assistant` / right utility panel) share a darker slate vertical gradient (`#16151E -> #111018`). Inner working panes (`Central Editor` and `General Panel`) step brighter (`#181620 -> #121119`) inside a two-line concentric frame (`paint_concentric_moat_frame()`, drawn after inner panels in Central so nothing paints over it): an inner `90°` square boundary (`paint_corner_gradient_rect()` fading from `bastion_inner_gold` `#676C78` along the straight runs to luminous antique gold `lerp_color(line_gold_primary, line_gold_bright, 0.45)` within `24..=56px` of each corner, inset by `concentric_inner_inset` = `4.5px` with `moat_trench_px: 3.5`) framing the left gutter and right scrollbar track inside it, and the main outer `45°`-chamfered golden boundary (`#C8A25A`, `outer_border_px + 0.35`, widened `eff_cut = outer_cut + inner_inset * 1.6` so each inner `90°` corner extends visibly outside and intersects underneath it) drawn directly on top.
- **45° Bastion Chamfers:** `8px` on central/general panes and floating modals, `5px` on active top tabs and primary gradient CTAs, `6px` on AI Chat cards, and `2px` on inputs/dense controls.
- **Color Hierarchy:**
  - Warm obsidian/slate neutrals occupy most of the viewport for comfortable reading.
  - **Antique Gold** (`#C8A25A` / `#DEC078` / `#6E5B37`) drives architectural frames, modal rims, active file washes, and AI Assistant box boundaries.
  - **Decorative Celestial Blue** (`#4D6A9E` / `#7FA3E0` / `#3B5585`) is strictly a secondary cool accent: faint constellation lines/nodes, user chat card hairline (`#4D6A9E`), active selection/checkbox fills (`#3B5585`), info accents, and nested Markdown bullets/blockquotes.
  - **Venetian Crimson** (`#B0364C -> #752032`) marks primary CTAs (`Build`, `Save & Apply`, `Send`) and the centered `96×3px` top crest strip inside `Settings`.
  - **Verdigris Sage** (`#6EC4A7` on `#1E3D36`) marks completion badges (`Done`) and LaTeX comments (`#73B8A0`).
- **No Heavy Watermarks:** The earlier 8-pointed star-compass emblems are removed in favor of subtle, deterministic sparse-to-dense geometric constellation linework painted strictly behind UI content.

## 2. Surfaces, Gradients & Geometry (`CitadelTheme`)

Configured under `ui.dark_theme.citadel` in `.ccslips/config_charcoal_slips.json` (defaults from `CitadelTheme::gilded_bastion()` in `src/config.rs`):

| Field | Default | Role |
| --- | --- | --- |
| `pane_gap_px` | `6.0` | Outer moat gutter spacing between panes |
| `outer_border_px` / `moat_trench_px` / `inner_border_px` | `1.0` / `3.5` / `1.0` | Concentric double-line wall geometry |
| `chamfer_pane_px` / `chamfer_modal_px` | `8.0` / `8.0` | 45° chamfer on inner panes and floating modals |
| `chamfer_button_primary_px` / `chamfer_tab_active_px` | `5.0` / `5.0` | Primary CTAs and active tab chips |
| `chamfer_chat_card_px` / `chamfer_input_px` | `6.0` / `2.0` | AI Chat cards and standard controls/inputs |
| `modal_crest_width_px` / `modal_crest_height_px` | `96.0` / `3.0` | Centered Venetian crimson crest bar inside `Settings` |
| `constellation_opacity` | `0.14` | Base max alpha multiplier for constellation linework (clamped `0.0..=0.5`) |
| `moat_bg` | `#0E0E14` | Deep moat canvas, gutters, concentric trench fill |
| `input_bg` | `#0D0C13` | Recessed ink inputs, editor tab strip fill, `code_bg_color` |
| `toolbar_gradient` | `["#12111A", "#1C1A26", "#12111A"]` | Symmetrical 3-stop horizontal top ribbon |
| `sidebar_gradient` | `["#16151E", "#111018"]` | Flanking `Workspace` & right utility panels |
| `citadel_gradient` | `["#181620", "#121119"]` | Central Editor & General Panel interiors |
| `keep_modal_gradient` | `["#1E1B26", "#15131D"]` | Floating window chrome (`[0]` sets opaque `visuals.window_fill`) |
| `button_primary_gradient` | `["#B0364C", "#752032"]` | Primary chamfered CTAs (`Build`, `Save & Apply`, `Send`) |
| `chat_user_bg` / `chat_assistant_bg` | `#171C2B` / `#151520` | `You` and `Assistant` chat card fills |

## 3. Structural Lines, Accents & Typography

| Field | Default | Usage |
| --- | --- | --- |
| `line_gold_primary` | `#C8A25A` | Concentric outer walls, floating modal rim, CTA rim, active file row border |
| `line_gold_bright` | `#DEC078` | Active file row left bar, CTA hover rim, active widget stroke, `warn` accent |
| `line_gold_dim` | `#6E5B37` | Toolbar bottom hairline, AI Assistant chat box & inner card boundary (`UiPalette::assistant_border`), `Tools`/`Context` card borders |
| `line_inner_wall` | `#343140` | Inner concentric pane hairline, editor tab bar stroke, `Settings` inner hairline |
| `line_control` | `#3A3748` | Flanking sidebar borders, inactive controls, disabled CTA rim |
| `decor_blue_line` | `#4D6A9E` | Constellation segments, `You` chat card border (`UiPalette::user_bubble_border`) |
| `decor_blue_accent` | `#7FA3E0` | Constellation nodes, hovered widgets, `UiPalette::info` |
| `decor_blue_fill` | `#3B5585` | Active widget/checkbox fill, global `visuals.selection.bg_fill` |
| `accent_crimson` | `#B0364C` | `Settings` top crest strip, top stop of primary CTAs |
| `accent_success` / `accent_success_bg` | `#6EC4A7` / `#1E3D36` | `Done` badge foreground/fill and success states |
| `accent_warm` | `#DE7288` | Retained in `CitadelTheme` schema for palette parity (LaTeX arguments/errors) |
| `text_primary` / `text_secondary` / `text_muted` | `#EFEAE2` / `#AAA5B8` / `#6B677A` | Primary prose, secondary labels, line numbers/placeholders |

### Component-Specific Refinements

- **Secondary Buttons & Dividers (`src/ui/theme/bastion/mod.rs`, `src/ui/theme/bastion/controls.rs`):** `apply_visuals()` sets `visuals.widgets.inactive.weak_bg_fill` to `#23212D` (hover `#2C2938`), `inactive.bg_stroke` and `noninteractive.bg_stroke` to dark gold `line_gold_dim` (`#6E5B37`), and `hovered.bg_stroke` to antique gold `line_gold_primary` (`#C8A25A`). Toggle buttons `Settings` (toolbar) and `Browse` (`Settings -> Config:`) share `framed_toggle_button()`.
- **Blended Open-Bottom Active Top Tabs (`src/ui/theme/bastion/panels.rs`):** To avoid harsh bright gold lines right next to dark pane backgrounds, active tabs blend between the panel surface and `line_gold_primary` (`#C8A25A`) via `lerp_color()` and use an open-bottom 6-vertex top-chamfered stroke sitting over a continuous baseline slot:
  - **Central, General & `Settings` Tabs** (`paint_interlocking_tab()`, `paint_central_tab_bar_baseline()`, `paint_panel_tab_baseline()`, `paint_modal_tab_baseline()`): active tab fills match `citadel_grad[0]` with an asymmetric deeper top-left `45°` chamfer (`left_cut = chamfer_tab_active_px + 3.0`, `right_cut = chamfer_tab_active_px`) and interlocking `45°` flared shoulder contours (`3px` flare stepping up out of the baseline and back down into it, masking the baseline cleanly underneath), `bastion_inner_gold` (`#676C78`) perimeter, brightened top ridge (`lerp_color(bastion_inner_gold, line_gold_primary, 0.45)`), frameless `×`/`🔄` glyphs, and recessed `line_control` (`#3A3748`) outlines on inactive tabs. Explicit `stroke_override` values remain untouched. Both Central (`7px + 2px = 9px` top, `left: 5px`) and General (`9px` top, plus `8px` leading header spacing before `[>]` to clear the `15.2px` top-left chamfer) share the exact same dynamic tab-row height and meet the inner `90°` wall flush on both sides. On Central and General baselines, `push_lancet_tab_bar_decor()` adds a 3-line parallel `\\` shoulder rail with a `✦` terminus right of the tabs and a low-profile (`11.5px`) Gothic lancet peak (3 parallel `//` left and `\\` right curves in antique gold, dim gold, and celestial blue cradling a Venetian crimson diamond and spire star) when space permits, paired with compact mid-left/mid-right (`3.6px`, inside the `4.5px` moat gap) and mid-bottom (`7.2px`) lancet buds via `push_perimeter_lancet_buds()`.
  - **Right Panel Tabs** (`paint_right_tab_accent()`): top edge `lerp_color(sidebar_grad[0], line_gold_primary, 0.45)` (`#665439`), keeping buttons frameless (`0px` extra horizontal width).
- **Checked Checkboxes (`themed_checkbox` in `src/ui/theme/bastion/controls.rs`):** When checked under **Gilded Bastion Dark**, checkboxes temporarily render with muted steel-blue fill (`#3B5585`), celestial-blue rim (`#7FA3E0`), and ivory checkmark (`#EFEAE2`), delegating unchanged to `ui.checkbox` in Light mode.
- **Shared Floating Window Chrome (`with_window_backdrop` in `src/ui/theme/bastion/windows.rs`):** All popout windows (`Settings`, `Tools`, `Context & Compression`, `Help`, `Find & Replace`, and Create/Delete modals) inherit identical opaque `Frame::window` chrome (`visuals.window_fill = keep_modal_grad[0]`, `1px #C8A25A` rim, `8px` rounding) and share one behind-content backdrop: vertical `keep_modal_grad` fill, embedded `figs/popup_detail.png` (shared by `DecorSlot::Modal` and `DecorSlot::PopupDetail`), `1px` `#343140` inner hairline, and the centered Venetian crimson trapezoid crest PNG (`src/ui/theme/bastion/figs/modal_crest.png`) along the top edge of the modal body.
- **AI Assistant Chat Chrome (`src/ui/theme/bastion/chat.rs`, `src/ui/panels/tabs/ai_chat/{mod,cards}.rs`):**
  - **Cards (`chat_card_shape()`):** `You` stays right-aligned at 90% max width (`#171C2B` fill, `%H:%M:%S` timestamp) and `Assistant` spans full width (`#151520` fill, sage `Done` pill, full `render_summary_bar` inside); both use a double-line antique-gold chamfered frame (`c.line_gold_primary` outer, subtle recessed inner chamfer, corner bracket accents) with no crescent moon or 8-point star emblems.
  - **Filigree Dividers (`paint_filigree_divider()`):** Centered beveled gold ribbon plaque with flanking vector `✦` diamond pips below each Assistant card showing `TURN X · N token` (or `CONVERSATION` when empty/without metrics).
  - **Section Boundary (`paint_chat_section_boundary()`):** Stepped gold horizontal rule with corner brackets and a centered upward diamond apex separating the scrollable timeline from the bottom composer.
  - **Decoupled Bottom Composer & Footer Strip:**
    - Quick-action row: single crimson chamfered `✦` chip row (`crimson_chip_button()`) for real actions only (`Grammar`, `Compress`), alongside the dismissible selection pill when active.
    - Fortified prompt box (`paint_composer_frame()`): recessed `#0D0C13` fill, double-line gold rectangular frame, sculpted double-bar gilded brass corner clasps (with corner rivets, stepped end-collars, diamond finials, nested corner pocket braces, and midpoint side beads), and centered top filigree status ribbon (`READY`, `STREAMING...`, or `SELECTION ATTACHED`).
    - Controls Row 1: `[Ollama/OpenAI | Model | Refresh | Think: <dropdown> | Send]` with single-height right-aligned `Send` using exact measured width.
    - Footer Strip (Row 2): compact full-width `[PMM % | Clear | Tools | Memory]` strip beneath `paint_footer_strip_divider()`.
  - **Right-Panel Tab Flourish (`paint_right_tab_flourish()`):** Subtle geometric gold hairline and diamond pip on the right end of `[Chat | Terminal | Monitor | Perf]` for non-`Chat` tabs (no placeholder text).
  - **Session Ledger & `Sessions` Button (`src/ui/theme/bastion/sessions.rs`, `src/ui/windows/sessions.rs`):** On `RightTab::Chat` only, the right edge displays the button-only hex-tip **`Sessions`** control (pointed hex silhouette, tucked inner diamond pips, triangulated 4-point gold star mesh, fixed `"Sessions"` label; no status indicator, active session title, `|` bar, `token` count, or session count) with `figs/toolbar.png` (`DecorSlot::Toolbar`) filling the gap after `Perf`. Clicking toggles the floating **Session Ledger** window using the common `floating_window` title bar and `with_window_backdrop` modal frame, hosting the split-pane interior: left pane (`ACTIVE` pinned Starlit Ribbon card above virtualized `SESSIONS` list with gold astra/dot icons, `#EFEAE2`/`#D6D1DE` titles, gold `token` counts, and centered chamfered tag pills), Bastion Dossier hero card (`168px` tall, crimson left bar, gold astra star, borderless inline title, scrollable description bounded inside the card, bordered centered tag pills, no `ACTIVE` pill), 4 decorated value-only chamfered stat tiles (`token`, relative age, message(s), note(s) with gradient fill, top accent ridge, left notch, corner diamond pip, and vector glyphs), recessed `LATEST CONTEXT PREVIEW` box, and bottom-pinned unboxed action row (including `Summarize`).
- **Code Editor Interior & Active Cursor Line (`src/ui/theme/bastion/panels.rs`, `src/editor/render.rs`, `src/ui/panels/{central,general}.rs`):** Both Central Editor and General Panel split Editor tabs keep their top tab bars on the lighter `citadel_gradient` surface (`paint_central_backdrop()` / `paint_panel_backdrop()`) while painting the code editor section below the tab baseline in recessed `input_bg` (`#0D0C13`) beneath the faint `figs/pane_bg_left.png` + `figs/pane_bg_right.png` overlays via `paint_editor_surface_backdrop()` (PDF/Markdown tabs stay on `citadel_gradient`). When focused without a multi-line selection, the full-width wrapped logical cursor line (gutter + text) renders with a soft lifted slate band (`editor_active_line_bg()` ≈ `#1D1B26`, `lerp_color(input_bg, line_inner_wall, 0.42)`) behind selections/text/widgets/caret and brightens its line number (`editor_active_gutter_color()`). Light mode leaves `active_line_style: None`.
- **Active Workspace File Row:** `active_file_row_shape()` paints a left-to-right gold wash (`rgba(200,162,90,0.18) -> rgba(200,162,90,0.04)`), a gold perimeter, and a `2px` `#DEC078` left edge.
- **Solid Floating Window Title Bars:** `src/main.rs` sets `visuals.window_fill = c.keep_modal_grad[0]` (`#1E1B26`), `visuals.window_stroke = 1px #C8A25A`, and `visuals.window_rounding = 8px` globally so `Settings`, `Help`, `Tools`, `Context & Compression`, `Find & Replace`, and file modals share identical opaque chrome.

## 4. LaTeX Syntax, Search & Terminal Tokens (`ui.dark_theme`)

| Group | Token | Default |
| --- | --- | --- |
| `ui` | `bg_color` / `popup_bg` | `#0E0E14` / `#1E1B26` |
| `ui` | `ui_selection_bg` / `ui_selection_text` | `#342E25` / `#EFEAE2` |
| `ui` | `editor_selection_bg` / `cursor` / `gutter_text` | `#C8A25A3D` / `#DEC078` / `#6B677A` |
| `ui` | `ai_button_bg` / `ai_button_text` | `#B0364C` / `#EFEAE2` |
| `ui` | `popup_selected_text` / `bracket_match_bg` / `bracket_match_stroke` | `#DEC078` / `#262334` / `#C8A25A` |
| `syntax` | `normal` / `command` / `comment` | `#EFEAE2` / `#DEC078` / `#73B8A0` |
| `syntax` | `bracket` / `label` / `math` | `#DE7288` / `#DE7288` / `#8BA9E6` |
| `search` | `match_bg` / `current_match_bg` | `#C8A25A3D` / `#B0364CA8` |
| `terminal` | `success` / `error` / `info` / `warning` / `ai` / `text` | `#6EC4A7` / `#DE7288` / `#7FA3E0` / `#DEC078` / `#8BA9E6` / `#AAA5B8` |

## 5. Markdown Preview Palette (`UiPalette::markdown_style`)

Used in both AI Chat responses and General Panel Markdown preview tabs (`src/ui/markdown.rs`):

| Element | Color / Styling |
| --- | --- |
| Body prose (`body`) | `#E6E1D9` |
| Muted text (`muted`) | `c.text_secondary` (`#AAA5B8`) |
| H1 (`h1`) | `#F5EFE6` + `1px` bottom rule `#C8A25A` at `55%` alpha (`140/255`) |
| H2 (`heading`) | `#DEC078` + `1px` bottom rule `#2C293A` |
| H3–H6 | 60/40 blend of `h1` and `heading` (`#ECE0C4`) |
| Inline `**bold**` (`bold`) | Warm champagne `#F4E1B3` (color-only distinction, no extra bold font; headings and table headers override `bold` so they retain their own colors) |
| Top-level bullets / ordered markers (`accent`) | `#C8A25A` |
| Nested bullets (`nested_accent`) | `#4D6A9E` |
| Inline code (`code_fg` / `code_bg`) | `#DEC078` on `#1E1D28` |
| Fenced code block (`block_bg` / `border`) | `#EAE5DD` (`body`) on `#100F17`, `1px` `#2C293A` border + `2px` `#C8A25A` left bar |
| Blockquote (`quote_bg` / `quote_accent`) | `rgba(77,106,158,0.08)` wash + `2px` `#5B7DB8` left bar (`nested_accent` for nested quotes) |
| Inline links `[label](url)` (`link`) | `#7FA3E0` (`c.decor_blue_accent`), underlined, pointing-hand cursor and soft hover wash; hover card shows scheme pill (`HTTPS`/`HTTP`/`MAILTO`/`ANCHOR`/`PATH`/`LINK`), action hint, and wrapped URL (`c.text_secondary` for non-openable targets) |
| Horizontal rule (`---`) | `1px` gradient `transparent -> #C8A25A -> transparent` |
| Tables (`table_header_bg` / `table_stripe_bg`) | `#1D1B28` header + `#C8A25A` (`60%`) bottom rule; alternating rows with `#13121B`; `#2C293A` grid |
| Checked task box | `#5B7DB8` (`quote_accent`) fill with `#F5EFE6` checkmark |

*Note:* Source-view `.md` syntax highlighting is not implemented in `src/editor/`; only LaTeX source files are syntax-highlighted in the editor.

## 6. Standardized Theme Pack & Decorative PNG Assets (`src/ui/theme/<topic>/figs/`)

Themes follow a standardized layout under `src/ui/theme/<topic>/` with decorative overlays stored under `src/ui/theme/<topic>/figs/*.png`. External callers import exclusively through the generic `crate::ui::theme::*` facade (`controls`, `panels`, `chat`, `toolbar`, `windows`, `popups`, `apply_visuals`, `paint_vertical_gradient`, `DecorSlot`) rather than hardcoding a specific theme module.

Decorative layers are embedded as true-alpha RGBA PNGs in `src/ui/theme/load_theme.rs` via `include_bytes!` (zero runtime disk access), decoded once per `egui::Context` using PNG-only `image` into `ctx.data_mut` via `ThemeAssets::get_for(ctx, is_dark)`, and drawn via `textured_quad_clipped()` (UV-cropped `egui::Shape::Mesh` quads). Resizable pane walls, tabs, cards, badges, rows, and CTAs stay procedural under `src/ui/theme/bastion/*.rs` for crisp DPI scaling and live `config_charcoal_slips.json` color overrides.

Textures are positioned declaratively via `slot_placement(DecorSlot)` and `reveal_slot_rect()` (fixed logical `base_size` scaled by `user_scale`, anchored inside `clip_rect`, revealing more of the artwork as the pane grows) through `decor_shape_scaled()` / `draw_decor_scaled()`. `Toolbar` fills ribbon height along the right edge (`2048×128` extended through the mid-right), and `PopupList` fits inside the popup bounds so short autocomplete lists never crop off the upper stars. Runtime tint scales target opacity against each slot's baked base opacity: `FULL_ALPHA_PNG_BASE_OPACITY` (`1.0`) for `Toolbar`, `ChatLeft`, `ChatRight`, `PaneBgLeft`, and `PaneBgRight`; `LEGACY_PNG_BASE_OPACITY` (`0.68`) for `Sidebar`, `Modal`, `PopupList`, and `PopupDetail`. `figs/modal_crest.png` (`384×24`) embeds the trapezoid at `90%` width and `14/24` height so `modal_crest_shape()` aligns it flush with the top edge of each modal body.

| Asset (`src/ui/theme/bastion/figs/`) | `DecorSlot` / Role |
| --- | --- |
| `toolbar.png` | `Toolbar` (right-aligned height-fill rect, `1.00×` × `0.14`) |
| `chat_left.png` | `ChatLeft` (top-left anchored reveal rect, `0.85×` × `0.14`) |
| `chat_right.png` | `ChatRight` (bottom-right anchored reveal rect, `1.00×` × `0.14`) |
| `sidebar.png` | `Sidebar` (bottom-center reveal rect, `0.42×` × `0.14`) |
| `pane_bg_left.png` | `PaneBgLeft` (top-left responsive `fit_slot_rect` capped at `2048×2048`, minimal celestial constellations tucked into the left/top-left corner leaving center/right clear; General `0.25×`, Central `0.22×`) |
| `pane_bg_right.png` | `PaneBgRight` (bottom-right responsive `fit_slot_rect` capped at `2048×2048`, sparse-left to dense-right celestial constellations, 2-dot segments, and 1-dot fading rays; General `0.35×`, Central `0.30×`) |
| `popup_list.png` | `PopupList` (bottom-center inside `ui.min_rect()`, `0.55×` × `0.14`) |
| `popup_detail.png` | `PopupDetail` (bottom-right; detail `0.55×`, hover `0.50×`) |
| `modal_bg.png` | `Modal` (full-size cover overlay with top-left astrolabe & right constellations, `0.95×` × `0.14`, `FULL_ALPHA_PNG_BASE_OPACITY`) |
| `modal_crest.png` | Centered Venetian crimson trapezoid crest (`with_window_backdrop`) |

| Surface | Slot | Target Opacity × `0.14` | Helper / Z-Order |
| --- | --- | --- | --- |
| Global toolbar (`src/ui/toolbar.rs`) | `Toolbar` | `1.00×` (`0.14`) | `theme::toolbar::paint_toolbar_backdrop` behind toolbar buttons |
| AI Chat canvas (`src/ui/panels/tabs/ai_chat/mod.rs`) | `ChatLeft` / `ChatRight` | `0.85×` / `1.00×` | `theme::chat::paint_chat_backdrop` (`draw_chat_backdrop`) behind scroll timeline |
| Flanking sidebars (`src/ui/panels/mod.rs`) | `Sidebar` | `0.42×` (`~0.06`) | `theme::panels::paint_panel_backdrop` behind panel content |
| General panel concentric frame (`src/ui/panels/mod.rs`) | `PaneBgLeft` / `PaneBgRight` | `0.25×` (`~0.04`) / `0.35×` (`~0.05`) | `theme::panels::paint_panel_backdrop` (`draw_pane_backdrop`) behind PDF/MD/editor |
| Central editor pane (`src/ui/panels/central.rs`) | `PaneBgLeft` / `PaneBgRight` | `0.22×` (`~0.03`) / `0.30×` (`~0.04`) | `theme::panels::paint_editor_surface_backdrop` (`draw_pane_backdrop`) behind LaTeX text |
| `Session Ledger`, `Settings`, `Tools`, `Context`, `Help`, `Subagent Notes`, FileOp, `Find & Replace` (`src/ui/windows/`) | `Modal` | `0.95×` (`~0.13`) | `theme::windows::with_window_backdrop` (`modal_bg.png` full-size cover in `ui.min_rect()` + `modal_crest_height_px + 6.0` top clearance + `figs/modal_crest.png`) |
| Autocomplete list (`src/autocomplete/mod.rs`) | `PopupList` | `0.55×` (`~0.08`) | `theme::popups::paint_popup_decor_slot` inside popup `ui.min_rect()` |
| Autocomplete detail card (`src/autocomplete/mod.rs`) | `PopupDetail` | `0.55×` (`~0.08`) | `theme::popups::paint_popup_decor_slot` inside popup `ui.min_rect()` |
| LaTeX hover card (`src/autocomplete/editor_overlay.rs`) | `PopupDetail` | `0.50×` (`~0.07`) | `theme::popups::paint_popup_decor_slot` inside popup `ui.min_rect()` |

## 7. Light Mode Preservation

When `ui.dark_mode` is `false` (or `active_theme().citadel` is `None`), `UiPalette::from_app()` sets `citadel: None` and falls back to standard `egui::Visuals::light()`, flat rounded chrome, standard `egui::Button` CTAs, no constellation linework, and light-mode `MarkdownStyle` (`bold: self.info`, `assistant_border: rgb(212,218,226)`).
