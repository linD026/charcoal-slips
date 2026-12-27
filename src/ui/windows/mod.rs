pub mod context;
pub mod modals;
pub mod search;
pub mod settings;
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

/// Runs `body` inside a floating window while painting faint **Gilded Bastion Dark**
/// geometric constellation lines strictly behind the window's content.
pub fn with_window_constellation<R>(
    ui: &mut egui::Ui,
    citadel: Option<&crate::ui::theme::ResolvedCitadel>,
    seed: u64,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let slot = citadel.map(|_| ui.painter().add(egui::Shape::Noop));
    let out = body(ui);
    if let (Some(c), Some(slot)) = (citadel, slot) {
        crate::ui::theme::paint_constellation_slot(
            ui.painter(),
            slot,
            ui.max_rect(),
            c.decor_blue_line,
            c.decor_blue_accent,
            c.constellation_opacity * 0.45,
            seed,
            crate::ui::theme::ConstellationGradient::TopLeftToBottomRight,
            22,
        );
    }
    out
}
