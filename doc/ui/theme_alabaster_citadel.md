# Alabaster Citadel Light Theme (`src/ui/theme/alabaster/`, `src/config.rs`)

**Alabaster Citadel** is the built-in cyber-geometric light theme for **Charcoal Slips (`ccslips`)**. Its panel boundaries, interlocking cyan tabs, and AI Chat chrome live separately under `src/ui/theme/alabaster/{mod,panels,chat}.rs`, dispatched through the unified `crate::ui::theme::{panels,chat}` facade in `src/ui/theme/mod.rs` while sharing `ResolvedCitadel`, `ThemeAssets`, the 8-slot `figs/*.png` contract, and unchanged `controls`/`toolbar`/`windows`/`popups` painters with **Gilded Bastion Dark** (`src/ui/theme/bastion/`).

When `ui.dark_mode` is `false` (including legacy configs where `light_theme.citadel` is `null`), `UiPalette::from_app()` and `src/main.rs` automatically apply `CitadelTheme::alabaster_citadel()`.

## 1. Visual Palette (`CitadelTheme::alabaster_citadel()`)

| Group | Field | Default | Role |
| --- | --- | --- | --- |
| Surfaces | `moat_bg` | `#DCE5F2` | Pale blueprint-mist moat canvas & gutters |
| Surfaces | `input_bg` | `#F1F6FC` | Recessed inputs & prompt box |
| Surfaces | `toolbar_gradient` | `["#EDF2FA", "#F7FAFF", "#EDF2FA"]` | Symmetrical 3-stop top toolbar ribbon |
| Surfaces | `sidebar_gradient` | `["#EEF3FA", "#E6EDF7"]` | Flanking `Workspace` & right utility panels |
| Surfaces | `citadel_gradient` | `["#FFFFFF", "#F7FAFE"]` | Core pane headers, PDF & Markdown tabs |
| Surfaces | `keep_modal_gradient` | `["#FFFFFF", "#F2F7FD"]` | Elevated floating modals (`Settings`, `Tools`, etc.) |
| Editor | `editor_surface_bg()` | `#FCF6F9` | Subtle blush-white recessed code editor section below tab baseline |
| Editor | `editor_active_line_bg()` | `#F4E3EC` | Soft blush-pink full-width wrapped cursor line |
| Borders | `line_gold_primary` | `#7FA6D6` | Steel-blue outer concentric wall & secondary accents |
| Borders | `line_inner_wall` | `#C5D8EE` | Pale-blue inner concentric wall & baselines |
| Borders | `line_gold_bright` | `#3B8BB8` | Slate-cerulean active tab top ridge & highlights |
| Borders | `line_gold_dim` | `#9BB8DA` | Soft steel-blue button & divider hairlines |
| Borders | `line_control` | `#C0D3E8` | Inactive controls & tab outlines |
| Accents | `button_primary_gradient` | `["#00B8F5", "#1B66E0"]` | Cyan-to-cobalt CTAs (`Build`, `Save & Apply`, `Send`) with white text & `#C68B2C` rim |
| Accents | `accent_warm` | `#C68B2C` | Muted brass corner joins, active file left edge, diamond pips |
| Accents | `decor_blue_accent` / `decor_blue_fill` | `#2D68B8` / `#D2E6FF` | Soft cobalt text accents, selection fill, active file wash |
| Accents | `accent_success` / `accent_success_bg` | `#14A875` / `#DFF7F0` | Verdigris mint `Done` badge and LaTeX comments |
| Accents | `accent_crimson` | `#B0364C` | Centered Venetian crimson trapezoid modal crest |
| Text | `text_primary` / `text_secondary` / `text_muted` | `#1A2433` / `#50657E` / `#8497B0` | Carbon navy prose, steel-blue labels, slate line numbers |
| Chat | `chat_user_bg` / `chat_assistant_bg` | `#E2F0FF` / `#F8FBFF` | `You` (right-aligned 90%) and `Assistant` double-line cards |

## 2. Syntax, Search, Terminal & Markdown

- **LaTeX Syntax:** `normal: #1A2433`, `command: #0077CC`, `comment: #14A875`, `bracket: #B0364C`, `math: #D97706`, `label: #4A5BD1`, `editor_selection_bg: #3B8BB82E`.
- **Search:** `match_bg: #C68B2C33`, `current_match_bg: #3B8BB852`.
- **Markdown Preview:** `#1A2433` body, `#1F4E79` headings/math/table headers, `#233E63` bold, `#8C6A3A` bullets/H1 rule, `#5A7A9A` nested bullets, `#3D6085` quote accents, `#1C6E58` inline code, `#F1F6FC` code blocks, `#E6EFFA` table headers, and scoped translucent drag-selection `rgba(0x3D, 0x60, 0x85, 0x70)` (keeping dark ink crisp under `egui::Label`'s on-top `linear_multiply(0.5)`).

## 3. Decoupled Light Chrome & AI Chat Layout

- Panel walls, tabs, and AI Chat chrome live in `src/ui/theme/alabaster/{mod,panels,chat}.rs` (no shared drawing code with `bastion/{panels,chat}.rs`); `controls`, `toolbar`, `windows`, and `popups` remain shared via `src/ui/theme/mod.rs`.
- **Editor & General Panel Boundaries:** lighter ice-blue (`#9BD7F0`) 45°-chamfered outer rim + solid vivid cyan (`#00B8F5`) inner 90° wall, solid cyan interlocking active tab contour, and solid cyan horizontal tab baseline (no amber corners on the editor baseline, no extra tab-bar ticks). Keeps `#FCF6F9` interior and blush-pink `#F4E3EC` active cursor line. Sidebars and floating modals keep their existing framing.
- **AI Chat Chrome:**
  - Straight steel-cyan (`#86BBD8`) horizontal boundary above the composer, subtle left/right stepped vertical tech-rail accents, and nested cyan/amber lower-corner canvas brackets.
  - Quick-action row: clean slightly rounded white `Grammar` / `Compress` buttons (`#9BBAD1` border, no diamond pips) + right-aligned stepped cyan/amber circuit trace showing real live status (`READY` / `STREAMING...` / `SELECTION ATTACHED`) in dark slate-blue `#2E4A66` with semantic-colored leading pip/ticks (shrinks/hides trace tail first on narrow widths).
  - Composer box & message cards: sharp 90° rectangles with `#86BBD8` perimeter and nested 90° cyan corner brackets (composer uses `#FFFFFF` fill and symmetric `8px` padding with no top plaque).
  - Dividers (`TURN X · N token`, `CONVERSATION`, footer strip): clean `#86BBD8` rules with sharp rectangular label tags (`#F4F8FD`) and tiny cyan/amber micro-ticks.
  - Bottom controls keep Row 1 `[Ollama/OpenAI | Model | Refresh | Think: | Send]` and Row 2 `[PMM | Clear | Tools | Memory]`.
- **Toolbar Toggle:** displays `☀ Alabaster` / `🌙 Bastion`.

## 4. Standardized Decorative PNG Assets (`src/ui/theme/alabaster/figs/`)

All 8 overlays are embedded via `include_bytes!` in `src/ui/theme/load_theme.rs` and cached per-context inside `ThemeAssets::get_for(ctx, false)`. While `chat_right.png` retains the signature `kei_halo` centerpiece nested inside thin framing lines and a 45° diamond ring, the other interlocking slots each use a distinct mutated overlapping-square layout (varied frame counts, overlap topology, notch positions, floating caps, and cyan/steel/amber role swaps) rather than repeating one stamp:

| Asset | Size | `DecorSlot` |
| --- | --- | --- |
| `toolbar.png` | `2048×128` | `Toolbar` (right-aligned height-fill with distinct `M02` horizontal triptych + `M07` bridged twin mutations) |
| `chat_left.png` | `640×640` | `ChatLeft` (top-left nested geometric orbits) |
| `chat_right.png` | `640×640` | `ChatRight` (bottom-right signature `kei_halo` interlocking nested-square centerpiece) |
| `sidebar.png` | `320×768` | `Sidebar` (vertical column anchored bottom-center with `M05` vertical spire mutation) |
| `pane_bg.png` | `768×768` | `PaneBg` (bottom-right subtle drafting rings with muted `M09` minimal 2-frame + cap mutation) |
| `popup_list.png` | `220×220` | `PopupList` (fit-to-bounds compact `M03` stepped 4-square stair) |
| `popup_detail.png` | `360×300` | `Modal` & `PopupDetail` (bottom-right `M08` inverted L-corner cluster) |
| `modal_crest.png` | `384×24` | Centered Venetian crimson trapezoid crest |
