# Subsystem Rules: UI & Help Window (`src/ui/`)

Agents modifying user-facing UI, shortcuts, gestures, or modals must follow these rules:

1. **Help Window Guideline Synchronization:**
   - Whenever adding or modifying user-facing shortcuts, navigation gestures, editor/PDF behaviors, or panel workflows, update the user guidelines in `CCslipsApp::render_help_window` (`src/ui/windows/modals.rs`).
   - Match the existing Help window style: use numbered `ui.horizontal_wrapped` steps, highlight shortcuts/commands/tabs with `RichText::new(...).strong().code()`, and use only emoji icons verified to render in the app's UI font (e.g., `💡`, `🔍`, `📄`, `⚡`, `🛠`).
2. **Bounded Widths Inside Floating Windows & Grids:**
   - Never pass `desired_width(f32::INFINITY)` to `egui::TextEdit` inside a resizable `floating_window` or `egui::Grid` cell — `egui` expands the column and window toward the full viewport width.
   - Instead, compute a finite width from the window's inner `ui.available_width()` before entering `Grid` or `ScrollArea` (e.g., `let field_w = (inner_w - 165.0).max(160.0);`), and set `.wrap(true)` on dynamic status/error labels so long paths or messages never stretch the window.
   - `desired_width(f32::INFINITY)` is allowed only inside containers with an explicit finite width (such as a `SidePanel` or a `Frame` where `ui.set_width`/`ui.set_max_width` is already set).
