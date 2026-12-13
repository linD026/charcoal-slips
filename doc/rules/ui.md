# Subsystem Rules: UI & Help Window (`src/ui/`)

Agents modifying user-facing UI, shortcuts, gestures, or modals must follow these rules:

1. **Help Window Guideline Synchronization:**
   - Whenever adding or modifying user-facing shortcuts, navigation gestures, editor/PDF behaviors, or panel workflows, update the user guidelines in `CCslipsApp::render_help_window` (`src/ui/windows/modals.rs`).
   - Match the existing Help window style: use numbered `ui.horizontal_wrapped` steps, highlight shortcuts/commands/tabs with `RichText::new(...).strong().code()`, and use only emoji icons verified to render in the app's UI font (e.g., `💡`, `🔍`, `📄`, `⚡`, `🛠`).
