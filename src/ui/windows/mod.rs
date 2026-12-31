pub mod context;
pub mod modals;
pub mod search;
pub mod sessions;
pub mod settings;
pub mod subagent_notes;
pub mod tools;

use eframe::egui;

/// Builds a floating [`egui::Window`] constrained to the full application viewport
/// (`ctx.screen_rect()`) rather than only the remaining `CentralPanel` rect.
pub fn floating_window<'a>(
    ctx: &egui::Context,
    title: impl Into<egui::WidgetText>,
) -> egui::Window<'a> {
    egui::Window::new(title)
        .constrain_to(ctx.screen_rect())
        .collapsible(false)
        .resizable(true)
}
