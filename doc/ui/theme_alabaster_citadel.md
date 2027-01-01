# Alabaster Citadel Light Theme (`src/ui/theme/alabaster/`, `src/config.rs`)

**Alabaster Citadel** is the built-in cyber-geometric light theme for **Charcoal Slips (`ccslips`)**. Its panel boundaries, interlocking cyan tabs, and AI Chat chrome live separately under `src/ui/theme/alabaster/{mod,panels,chat}.rs`, dispatched through the unified `crate::ui::theme::{panels,chat}` facade in `src/ui/theme/mod.rs` while sharing `ResolvedCitadel`, `ThemeAssets`, `load_theme`, `controls`, `toolbar`, `windows`, and `popups` under `src/ui/theme/` with **Gilded Bastion Dark** (`src/ui/theme/bastion/`).

When `ui.dark_mode` is `false` (including legacy configs where `light_theme.citadel` is `null`), `UiPalette::from_app()` and `src/main.rs` automatically apply `CitadelTheme::alabaster_citadel()`.

## 1. Visual Identity & Architectural Principles

- **Clean Blueprint-Mist Framing:** A pale blueprint-mist moat (`#DCE5F2`) frames four panes with `6px` gutters. Flanking sidebars (`Workspace` and right utility panel) use a cool light slate vertical gradient (`#EEF3FA -> #E6EDF7`). Core panes (`Central Editor` and `General Panel`) use crisp white/ice headers (`#FFFFFF -> #F7FAFE`) above a soft blush-white LaTeX editor surface (`#FCF6F9`) with a blush-pink active cursor line (`#F4E3EC`).
- **Dual-Line Technical Cyan Editor Boundary:** Core editor panes step an outer `45°`-chamfered ice-blue rim (`#9BD7F0`) around a crisp `90°` vivid cyan inner wall (`#00B8F5`) that rises cleanly into the interlocking active tab contour.
- **Color Hierarchy:**
  - Cool alabaster, mist, and carbon-navy (`#1A2433`) neutrals dominate the reading surface for calm, low-glare daylight editing.
  - **Vivid Cyan & Steel-Blue** (`#00B8F5` / `#3B8BB8` / `#7FA6D6` / `#86BBD8`) drive active tab contours, structural walls, composer/card perimeters, and primary CTAs (`#00B8F5 -> #1B66E0`).
  - **Muted Amber-Gold / Brass** (`#C68B2C` / `#E59F3C` / `#F5A623`) provides restrained warm micro-accents: corner ticks, active file left bar, search matches, CTA rim, and overlapping frame accents.
  - **Venetian Crimson** (`#B0364C`) marks the centered `96×3px` top crest strip inside floating modals and LaTeX brackets/errors.
  - **Verdigris Mint** (`#14A875` on `#DFF7F0`) marks completion badges (`Done`) and LaTeX comments.
- **Diversified Overlapping-Square Overlays:** Instead of repeating a single squares stamp across every slot, `chat_right.png` preserves the signature squares centerpiece while the other interlocking slots each carry a distinct overlapping-square mutation (`M02`, `M03`, `M05`, `M07`, `M08`, `M09`) painted strictly behind UI content at low `constellation_opacity` (`0.18`).

## 2. Surfaces, Gradients & Geometry (`CitadelTheme`)

Configured under `ui.light_theme.citadel` in `.ccslips/config_charcoal_slips.json` (defaults from `CitadelTheme::alabaster_citadel()` in `src/config.rs`):

| Field | Default | Role |
| --- | --- | --- |
| `pane_gap_px` | `6.0` | Outer moat gutter spacing between panes |
| `outer_border_px` / `moat_trench_px` / `inner_border_px` | `1.0` / `3.5` / `1.0` | Concentric double-line wall geometry |
| `chamfer_pane_px` / `chamfer_modal_px` | `8.0` / `8.0` | 45° chamfer on inner panes and floating modals |
| `chamfer_button_primary_px` / `chamfer_tab_active_px` | `5.0` / `5.0` | Primary CTAs and active tab chips |
| `chamfer_chat_card_px` / `chamfer_input_px` | `6.0` / `2.0` | AI Chat cards and standard controls/inputs |
| `modal_crest_width_px` / `modal_crest_height_px` | `96.0` / `3.0` | Centered Venetian crimson crest bar inside modals |
| `constellation_opacity` | `0.18` | Base max alpha multiplier for decorative PNG overlays (clamped `0.0..=0.5`) |
| `moat_bg` | `#DCE5F2` | Pale blueprint-mist moat canvas & gutters |
| `input_bg` | `#F1F6FC` | Recessed inputs, prompt box, Markdown code blocks |
| `toolbar_gradient` | `["#EDF2FA", "#F7FAFF", "#EDF2FA"]` | Symmetrical 3-stop horizontal top ribbon |
| `sidebar_gradient` | `["#EEF3FA", "#E6EDF7"]` | Flanking `Workspace` & right utility panels |
| `citadel_gradient` | `["#FFFFFF", "#F7FAFE"]` | Core pane headers, PDF & Markdown tabs |
| `keep_modal_gradient` | `["#FFFFFF", "#F2F7FD"]` | Floating window chrome (`[0]` sets opaque `visuals.window_fill`) |
| `button_primary_gradient` | `["#00B8F5", "#1B66E0"]` | Cyan-to-cobalt CTAs (`Build`, `Save & Apply`, `Send`) with white text |
| `chat_user_bg` / `chat_assistant_bg` | `#DCEBFA` / `#FFFFFF` | Opaque `You` (cool sky-blue, right-aligned 90%) and `Assistant` (pure white framed body) chat cards |
| `editor_surface_bg()` (`alabaster::EDITOR_BG`) | `#FCF6F9` | Recessed blush-white code editor interior below tab baseline |
| `editor_active_line_bg()` (`alabaster::EDITOR_ACTIVE_LINE`) | `#F4E3EC` | Soft blush-pink full-width wrapped active cursor line |

## 3. Structural Lines, Accents & Typography

| Field | Default | Usage |
| --- | --- | --- |
| `line_gold_primary` | `#7FA6D6` | Steel-blue outer concentric wall, floating modal rim, secondary accents |
| `line_gold_bright` | `#3B8BB8` | Slate-cerulean active tab ridge & highlights |
| `line_gold_dim` | `#9BB8DA` | Soft steel-blue button & divider hairlines |
| `line_inner_wall` | `#C5D8EE` | Pale-blue inner concentric wall, baselines, Markdown border |
| `line_control` | `#C0D3E8` | Inactive controls & tab outlines |
| `decor_blue_line` | `#3B8BB8` | `You` chat card border (`UiPalette::user_bubble_border`) |
| `decor_blue_accent` | `#2D68B8` | Soft cobalt text accents, `UiPalette::info` |
| `decor_blue_fill` | `#D2E6FF` | Active selection fill, active file wash |
| `accent_crimson` | `#B0364C` | Centered Venetian crimson trapezoid modal crest |
| `accent_success` / `accent_success_bg` | `#14A875` / `#DFF7F0` | Verdigris mint `Done` badge foreground/fill and success states |
| `accent_warm` | `#C68B2C` | Muted brass corner joins, active file left edge, CTA rim, `UiPalette::warn` |
| `text_primary` / `text_secondary` / `text_muted` | `#1A2433` / `#50657E` / `#8497B0` | Carbon navy prose, steel-blue labels, slate line numbers |

Additional theme-local constants live in `src/ui/theme/alabaster/mod.rs`: `BORDER_STEEL_CYAN` (`#86BBD8`), `OUTER_ICE_BLUE` (`#9BD7F0`), `CYAN_VIVID` (`#00B8F5`), `CYAN_SOFT` (`#6BC4E8`), `AMBER_ACCENT` (`#E59F3C`), `STATUS_SLATE` (`#2E4A66`), `CHIP_BG` (`#FFFFFF`), `CHIP_BG_HOVER` (`#EEF6FF`), `CHIP_BG_ACTIVE` (`#DCECF8`), `CHIP_BORDER` (`#9BBAD1`), `CHIP_BORDER_HOVER` (`#56A6D2`), `TAG_BG` (`#F4F8FD`), and `INACTIVE_TAB_BG` (`#EEF4FA`).

### Component-Specific Refinements

- **Decoupled Light Chrome (`src/ui/theme/alabaster/{mod,panels,chat}.rs`):** Panel walls, tabs, and AI Chat chrome share no drawing code with `bastion/{panels,chat}.rs`; `controls`, `toolbar`, `windows`, and `popups` are shared directly under `src/ui/theme/`.
- **Editor & General Panel Boundaries (`src/ui/theme/alabaster/panels.rs`, `src/ui/panels/central.rs`):** Lighter ice-blue (`#9BD7F0`) `45°`-chamfered outer rim + solid vivid cyan (`#00B8F5`) inner `90°` wall stepped cleanly around the interlocking active tab contour, with a solid cyan horizontal tab baseline (no amber corners on the editor baseline). Along the tab baseline (`push_tab_bar_square_decor()`), both panes add a low overlapping cyan/amber/slate square cluster (opaque tinted fills so the outer ice-blue rim never cuts through them), L-branch trace with 3 fading micro-squares, and a far-right `2×5` dot grid + 4-bar ascending meter with amber pip seated above the outer rim (auto-hidden when tabs crowd the bar), paired with compact mid-left/mid-right stacked micro-bars and mid-bottom 5-pip accents inside the `4.5px` moat gap (`push_perimeter_pips()`). Preserves the `#FCF6F9` editor interior and `#F4E3EC` active cursor line. Sidebars and floating modals keep their shared framing.
- **AI Assistant Chat Chrome (`src/ui/theme/alabaster/chat.rs`, `alabaster/panels.rs`):**
  - Preserves all existing Alabaster ornaments (straight `#86BBD8` composer boundary, stepped left/right vertical tech rails + amber diagonal hatch ticks, bottom-left/bottom-right nested corner brackets with amber diamond pips, nested `90°` card/composer brackets, `TURN` cyan/amber micro-squares, circuit-trace status line, and footer strip divider) while adding steel-slate layered card accents:
  - **Right-panel tab strip:** active tab uses a flush `#748BA3` steel-slate backing behind white label text (`paint_right_tab_accent_slot()`), `#38BDF8` top/left accent bars, and amber corner pip; inactive tabs show subtle `#86BBD8` bottom rail ticks; trailing flourish renders `▮▮▮▯ ▪`.
  - **Timeline canvas:** opaque `#ECF3F9` base fill + faint `22px` dot-grid (`rgba(90,133,176,32)`) + top-corner L-reticles flanking `chat_left` / `chat_right` overlays pushed softly to `~9–12%` opacity.
  - **Assistant card:** cool-navy soft drop shadow (`rgba(26,54,93,18)`, offset `y +2px`), opaque `#FFFFFF` chassis with `#9BB5CD` border and mid-edge registration ticks, flush `28px` `#748BA3` steel-slate header strip (white title, left `#38BDF8` notch, dual diagonal slashes, 3 telemetry dots, 4-segment mint meter pips, `1px` `#38BDF8` bottom seam), pale-mint `Done` pill (`#E1F7EC` / `#A7E3C6` / `#1E7E5A`), `#E2EAF2` `Stateless` pill, recessed `#F3F7FB` telemetry bar (`#D4E1ED` border, left `#38BDF8` notch, right cyan/amber pips), and `#F4F8FB` `Rerun` / `Copy` buttons with footer cyan highlight + `///` ticks.
  - **User bubble:** opaque `#DCEBFA` fill with `#8FB2D4` border (no dark header strip), right-edge `#3B8BB8` speaker accent bar, `#2B6CB0` / `#5A7694` header/timestamp, and subtle header underline rule.
  - **Dividers & composer:** opaque `#FFFFFF` `TURN` pill with left `#38BDF8` bar, stepped wing accents, and diagonal `//` ticks; white composer box with top-edge cyan/amber registration bars.
  - **Session Ledger (W2) & `Sessions` Button (`src/ui/theme/alabaster/sessions.rs`, `src/ui/windows/sessions.rs`):** On `RightTab::Chat` only, the right edge renders the button-only white `90°` **`Sessions`** chip (vivid cyan top bar, amber bottom-right corner pip, static 3-bar ascending meter on the left, fixed `"Sessions"` label; no status indicator, active session title, `|` bar, `token` count, or session count) with `figs/toolbar.png` (`DecorSlot::Toolbar`, light opacity scale `0.50 / 0.18`) filling the gap after `Perf`. Clicking toggles the **Session Ledger** floating window using the common `floating_window` title bar and `with_window_backdrop` modal frame, hosting the W2 split-pane interior: left pane (pinned `ACTIVE` `01` steel-slate card above virtualized `SESSIONS` indexed CAD ledger with `#F4F8FD` bordered centered tag chips), unified white dossier card with `#748BA3` steel-slate header strip (inline white title, 4 mint pips, no `ACTIVE` pill), `DESCRIPTION` (scrollable, bounded at `54px`) / `TAGS` sections, 4 decorated value-only orthogonal blueprint stat tiles (`token`, relative age, message(s), note(s) with left accent bar, corner pips, bottom-right L-tick, and vector glyphs), 20-segment `token` bar, inset cyan-notched preview card, and bottom-pinned unboxed action row (including `Summarize`).
- **Shared Controls, Windows & Toolbar (`src/ui/theme/{controls,windows,toolbar,popups}.rs`):** Light mode applies `#F3F7FD` inactive / `#E3EEFA` hovered weak button fills and softer shadow alphas (`36` popup, `48` window) via `apply_visuals()`. Toolbar theme toggle displays `☀ Alabaster` / `🌙 Bastion`.

## 4. LaTeX Syntax, Search & Terminal Tokens (`ui.light_theme`)

Defaults from `Config::default()` in `src/config.rs`:

| Group | Token | Default |
| --- | --- | --- |
| `ui` | `bg_color` / `popup_bg` | `#DCE5F2` / `#FFFFFF` |
| `ui` | `ui_selection_bg` / `ui_selection_text` | `#CDD9E8` / `#1A2433` |
| `ui` | `editor_selection_bg` / `cursor` / `gutter_text` | `#3B8BB82E` / `#2D68B8` / `#8497B0` |
| `ui` | `ai_button_bg` / `ai_button_text` | `#2D68B8` / `#FFFFFF` |
| `ui` | `popup_selected_text` / `bracket_match_bg` / `bracket_match_stroke` | `#2D68B8` / `#D2E6FF` / `#C68B2C` |
| `syntax` | `normal` / `command` / `comment` | `#1A2433` / `#0077CC` / `#14A875` |
| `syntax` | `bracket` / `label` / `math` | `#B0364C` / `#4A5BD1` / `#D97706` |
| `search` | `match_bg` / `current_match_bg` | `#C68B2C33` / `#3B8BB852` |
| `terminal` | `success` / `error` / `info` / `warning` / `ai` / `text` | `#14A875` / `#B0364C` / `#2D68B8` / `#D97706` / `#4A5BD1` / `#50657E` |

## 5. Markdown Preview Palette (`UiPalette::markdown_style`)

Used in both AI Chat responses and General Panel Markdown preview tabs (`src/ui/theme/mod.rs`, `src/ui/markdown.rs`):

| Element | Color / Styling |
| --- | --- |
| Body prose (`body`) | `#1A2433` (`c.text_primary`) |
| Muted text (`muted`) | `#50657E` (`c.text_secondary`) |
| H1 (`h1`) | `#1A2433` + `1px` bottom rule `#8C6A3A` at `55%` alpha (`140/255`) |
| H2 (`heading`) | `#1F4E79` + `1px` bottom rule `#C5D8EE` (`border`) |
| H3–H6 | 60/40 blend of `h1` and `heading` (`#1C354F`) |
| Inline `**bold**` (`bold`) | Steel sapphire blue `#1B5E9E` (color-only distinction, no extra bold font; headings and table headers override `bold` so they retain their own colors) |
| Top-level bullets / ordered markers (`accent`) | `#8C6A3A` |
| Nested bullets (`nested_accent`) | `#5A7A9A` |
| Inline code (`code_fg` / `code_bg`) | `#1C6E58` on `#F1F6FC` (`c.input_bg`) |
| Fenced code block (`block_bg` / `border`) | `#1A2433` (`body`) on `#F1F6FC` (`c.input_bg`), `1px` `#C5D8EE` border + `2px` `#8C6A3A` left bar |
| Blockquote (`quote_bg` / `quote_accent`) | `rgba(90,122,154,0.06)` (`16/255`) wash + `2px` `#3D6085` left bar (`#5A7A9A` `nested_accent` for nested quotes) |
| Inline math | Rendered in `#1F4E79` (`heading`) |
| Inline links `[label](url)` (`link`) | `#2D68B8` (`c.decor_blue_accent`), underlined, pointing-hand cursor and soft hover wash; hover card shows scheme pill (`HTTPS`/`HTTP`/`MAILTO`/`ANCHOR`/`PATH`/`LINK`), action hint, and wrapped URL (`#50657E` for non-openable targets) |
| Horizontal rule (`---`) | `1px` gradient `transparent -> #8C6A3A -> transparent` |
| Tables (`table_header_bg` / `table_stripe_bg`) | `#E6EFFA` header + `#8C6A3A` (`60%`, `153/255`) bottom rule; alternating rows with `#F7FAFE`; `#C5D8EE` grid |
| Checked task box | `#3D6085` (`quote_accent`) fill with `#1A2433` (`h1`) checkmark strokes |
| Drag selection tint (light surfaces) | Scoped `rgba(0x3D, 0x60, 0x85, 0x70)` (`selection.bg_fill`) inside `render_markdown()` so dark ink stays crisp under `egui::Label`'s on-top `linear_multiply(0.5)` |

*Note:* Source-view `.md` syntax highlighting is not implemented in `src/editor/`; only LaTeX source files are syntax-highlighted in the editor.

## 6. Standardized Theme Pack & Decorative PNG Assets (`src/ui/theme/alabaster/figs/`)

All 10 overlays are true-alpha RGBA PNGs embedded via `include_bytes!` in `src/ui/theme/load_theme.rs` and cached per-context inside `ThemeAssets::get_for(ctx, false)` (toggling dark/light drops the inactive texture set immediately). While `chat_right.png` retains the signature squares centerpiece nested inside thin framing lines and a `45°` diamond ring, the other interlocking slots each use a distinct mutated overlapping-square layout (varied frame counts, overlap topology, notch positions, floating caps, and cyan/steel/amber role swaps) rather than repeating one stamp:

| Asset (`src/ui/theme/alabaster/figs/`) | Size | `DecorSlot` / Role |
| --- | --- | --- |
| `toolbar.png` | `2048×128` | `Toolbar` (right-aligned height-fill with distinct `M02` horizontal triptych + `M07` bridged twin mutations) |
| `chat_left.png` | `640×640` | `ChatLeft` (top-left nested geometric orbits) |
| `chat_right.png` | `640×640` | `ChatRight` (bottom-right signature squares interlocking nested-square centerpiece) |
| `sidebar.png` | `320×768` | `Sidebar` (vertical column anchored bottom-center with `M05` vertical spire mutation) |
| `pane_bg_left.png` | `2048×2048` | `PaneBgLeft` (top-left responsive `fit_slot_rect` capped at `2048×2048`, minimal cyan/steel-blue/amber square chains tucked into the left/top-left corner leaving center/right clear) |
| `pane_bg_right.png` | `2048×2048` | `PaneBgRight` (bottom-right responsive `fit_slot_rect` capped at `2048×2048`, drafting rings with muted `M09` minimal 2-frame + cap mutation, plus sparse-left to dense-right cyan/steel-blue/amber square chains, 2-square links, and 1-square fading rays) |
| `popup_list.png` | `220×220` | `PopupList` (fit-to-bounds compact `M03` stepped 4-square stair) |
| `popup_detail.png` | `360×300` | `PopupDetail` (bottom-right `M08` inverted L-corner cluster) |
| `modal_bg.png` | `1200×800` | `Modal` (full-size cover overlay with top-left nested drafting squares, mutated bottom-right cluster, and left/right linked square constellations; `2.78×` × `0.18` ≈ `0.50`, `FULL_ALPHA_PNG_BASE_OPACITY`) |
| `modal_crest.png` | `384×24` | Centered Venetian crimson trapezoid crest (`with_window_backdrop`) |

| Surface | Slot | Target Opacity × `0.18` | Helper / Z-Order |
| --- | --- | --- | --- |
| Global toolbar (`src/ui/toolbar.rs`) | `Toolbar` | `2.78×` (`0.50`) | `theme::toolbar::paint_toolbar_backdrop` behind toolbar buttons (`0.50 / 0.18` light-only scale) |
| AI Chat canvas (`src/ui/panels/tabs/ai_chat/mod.rs`) | `ChatLeft` / `ChatRight` | `0.52×` (`~0.09`) / `0.62×` (`~0.11`) | `theme::chat::paint_chat_backdrop` (`#ECF3F9` base + `22px` dot-grid + `draw_chat_backdrop` behind cards) |
| Flanking sidebars (`src/ui/panels/mod.rs`) | `Sidebar` | `0.42×` (`~0.08`) | `theme::panels::paint_panel_backdrop` behind panel content |
| General panel concentric frame (`src/ui/panels/mod.rs`) | `PaneBgLeft` / `PaneBgRight` | `1.67×` (`0.30`) / `2.44×` (`0.44`) | `theme::panels::paint_panel_backdrop` (`draw_pane_backdrop`) behind PDF/MD/editor (`0.30 / 0.18` & `0.44 / 0.18` scale) |
| Central editor pane (`src/ui/panels/central.rs`) | `PaneBgLeft` / `PaneBgRight` | `1.67×` (`0.30`) / `2.44×` (`0.44`) | `theme::panels::paint_editor_surface_backdrop` (`draw_pane_backdrop`) behind LaTeX text (`0.30 / 0.18` & `0.44 / 0.18` scale) |
| `Session Ledger`, `Settings`, `Tools`, `Context`, `Help`, `Subagent Notes`, FileOp, `Find & Replace` (`src/ui/windows/`) | `Modal` | `2.78×` (`0.50`) | `theme::windows::with_window_backdrop` (`modal_bg.png` full-size cover in `ui.min_rect()` at `0.50 / 0.18` light-only scale + `modal_crest_height_px + 6.0` top clearance + translucent `modal_section_frame` alpha `178/255`, stripe `178/255` + `figs/modal_crest.png`) |
| Autocomplete list (`src/autocomplete/mod.rs`) | `PopupList` | `0.55×` (`~0.10`) | `theme::popups::paint_popup_decor_slot` inside popup `ui.min_rect()` |
| Autocomplete detail card (`src/autocomplete/mod.rs`) | `PopupDetail` | `0.55×` (`~0.10`) | `theme::popups::paint_popup_decor_slot` inside popup `ui.min_rect()` |
| LaTeX hover card (`src/autocomplete/editor_overlay.rs`) | `PopupDetail` | `0.50×` (`~0.09`) | `theme::popups::paint_popup_decor_slot` inside popup `ui.min_rect()` |

## 7. Dark Mode Counterpart & Fallback Preservation

When `ui.dark_mode` is `true`, `UiPalette::from_app()` and `src/main.rs` select **Gilded Bastion Dark** (`doc/ui/theme_gilded_bastion.md`, `src/ui/theme/bastion/`), dispatching `theme::panels` and `theme::chat` to `bastion::*` while swapping `ThemeAssets::get_for(ctx, true)` to `bastion/figs/*.png`. Both themes share `src/ui/theme/{controls,load_theme,popups,toolbar,windows}.rs`.
