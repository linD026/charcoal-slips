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
