//! **Gilded Bastion Dark** theme subsystem.
//!
//! Hosts dark-mode procedural panel boundaries (`panels`) and AI Chat chrome (`chat`).
//! Shared palette resolution, geometry helpers, embedded PNG loading (`load_theme`),
//! and shared surface painters (`controls`, `toolbar`, `windows`, `popups`) live at
//! `src/ui/theme/` root and are exposed through the unified facade in `src/ui/theme/mod.rs`.

pub mod chat;
pub mod panels;
pub mod sessions;

use eframe::egui;

/// Builds a filled/stroked diamond lozenge polygon centered at `center`.
pub(crate) fn diamond_shape(
    center: egui::Pos2,
    rx: f32,
    ry: f32,
    fill: egui::Color32,
    stroke: egui::Stroke,
) -> egui::Shape {
    egui::Shape::convex_polygon(
        vec![
            egui::pos2(center.x, center.y - ry),
            egui::pos2(center.x + rx, center.y),
            egui::pos2(center.x, center.y + ry),
            egui::pos2(center.x - rx, center.y),
        ],
        fill,
        stroke,
    )
}

/// Builds a crisp 4-point astra star (`✦`) as a triangulated `Mesh` fan around `center` so
/// concave notches never trigger `Shape::convex_polygon` winding or feathering artifacts.
pub(crate) fn star4_shape(
    center: egui::Pos2,
    outer_r: f32,
    inner_r: f32,
    color: egui::Color32,
) -> egui::Shape {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color);
    for k in 0..8 {
        let ang = (k as f32) * std::f32::consts::FRAC_PI_4 - std::f32::consts::FRAC_PI_2;
        let r = if k % 2 == 0 { outer_r } else { inner_r };
        mesh.colored_vertex(
            egui::pos2(center.x + ang.cos() * r, center.y + ang.sin() * r),
            color,
        );
    }
    for k in 0..8u32 {
        mesh.add_triangle(0, 1 + k, 1 + ((k + 1) % 8));
    }
    egui::Shape::mesh(mesh)
}
