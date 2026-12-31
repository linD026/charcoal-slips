# Subsystem Rules: UI & Help Window (`src/ui/`)

Agents modifying user-facing UI, shortcuts, gestures, or modals must follow these rules:

1. **Help Window Guideline Synchronization:**
   - Whenever adding or modifying user-facing shortcuts, navigation gestures, editor/PDF behaviors, or panel workflows, update the user guidelines in `CCslipsApp::render_help_window` (`src/ui/windows/modals.rs`).
   - Match the existing Help window style: use numbered `ui.horizontal_wrapped` steps, highlight shortcuts/commands/tabs with `RichText::new(...).strong().code()`, and use only emoji icons verified to render in the app's UI font (e.g., `💡`, `🔍`, `📄`, `⚡`, `🛠`).
2. **Bounded Widths Inside Floating Windows & Grids:**
   - Never pass `desired_width(f32::INFINITY)` to `egui::TextEdit` inside a resizable `floating_window` or `egui::Grid` cell — `egui` expands the column and window toward the full viewport width.
   - Avoid subtracting magic pixel constants from `ui.available_width()` for inputs sharing a row with buttons, labels, or a `ScrollArea` scrollbar — even a 1–2 px underestimate creates a frame-by-frame width growth loop in `resizable(true)` windows. Instead:
     - For `horizontal` bars with trailing buttons, lay out the buttons first with `egui::Layout::right_to_left(...)` and let the `TextEdit` consume `ui.available_width()`.
     - For `ScrollArea::vertical()`, reserve `ui.spacing().scroll` (`bar_width + bar_inner_margin + bar_outer_margin`) up front and use `.auto_shrink([false, false])`.
     - For two-column `egui::Grid` forms, measure the widest column-0 label using `ui.fonts(...)` instead of guessing a fixed offset.
   - Set `.wrap(true)` or `.truncate(true)` on dynamic status, hint, or path labels so long text never stretches the window.
   - `desired_width(f32::INFINITY)` is allowed only inside containers with an explicit finite width (such as a `SidePanel` or a `Frame` where `ui.set_width`/`ui.set_max_width` is already set).
3. **Theme Documentation Format (`doc/ui/theme_<name>.md`):**
   - Every theme added under `src/ui/theme/<topic>/` must have a dedicated `doc/ui/theme_<name>.md` following the canonical 7-section structure established by `doc/ui/theme_gilded_bastion.md`:
     1. **Visual Identity & Architectural Principles** — layout geometry, framing/chamfers, color hierarchy, and overlay philosophy.
     2. **Surfaces, Gradients & Geometry (`CitadelTheme`)** — table listing every `CitadelTheme` metric/surface field, default hex/value, and role (including any theme-specific editor surface/active-line overrides).
     3. **Structural Lines, Accents & Typography** — table of line/accent/text tokens (plus any theme-local constants), followed by a `### Component-Specific Refinements` subsection documenting decoupled modules, tabs, AI Chat chrome, controls, and toolbar behavior.
     4. **LaTeX Syntax, Search & Terminal Tokens** — table of `ui`, `syntax`, `search`, and `terminal` defaults from `src/config.rs`.
     5. **Markdown Preview Palette (`UiPalette::markdown_style`)** — complete element-by-element table covering `body`, `muted`, `H1` (with bottom rule/alpha), `H2` (with bottom rule), `H3–H6` blend, inline `**bold**`, top-level and nested bullets, inline code, fenced code blocks, blockquotes, inline math (if customized), horizontal rule, tables (header/stripe/border/rule), checked task boxes, any surface-scoped drag-selection tint, and the `.md` source-highlighting note.
     6. **Standardized Theme Pack & Decorative PNG Assets (`src/ui/theme/<topic>/figs/`)** — asset loader/caching note (`src/ui/theme/load_theme.rs`, `ThemeAssets::get_for`), an asset table (`toolbar`, `chat_left`, `chat_right`, `sidebar`, `pane_bg_left`, `pane_bg_right`, `popup_list`, `popup_detail`, `modal_bg`, `modal_crest` with size and `DecorSlot`/role), and a surface Z-order table (`Surface | Slot | Target Opacity × base | Helper / Z-Order`).
     7. **Mode Counterpart & Fallback Preservation** — how the opposite dark/light mode or `citadel: None` fallback behaves.
   - Update the corresponding `doc/ui/theme_<name>.md` whenever theme colors, Markdown tokens, layout rules, or `figs/*.png` assets change.
