//! **Alabaster Citadel** light theme module.
//!
//! Keeps light-mode procedural panel boundaries, interlocking cyan tabs, and
//! cyber-geometric AI Chat chrome decoupled from **Gilded Bastion Dark**
//! (`src/ui/theme/bastion/`), exposed through the unified facade in `src/ui/theme/mod.rs`.

pub mod chat;
pub mod panels;

use eframe::egui;

/// Crisp steel-cyan used for clean straight dividers, card perimeters, and composer walls.
pub(crate) const BORDER_STEEL_CYAN: egui::Color32 = egui::Color32::from_rgb(0x86, 0xBB, 0xD8);
/// Lighter ice-blue outer chamfered rim flanking the vivid cyan editor boundary.
pub(crate) const OUTER_ICE_BLUE: egui::Color32 = egui::Color32::from_rgb(0x9B, 0xD7, 0xF0);
/// Vivid technical cyan for the active interlocking editor tab and inner pane boundary.
pub(crate) const CYAN_VIVID: egui::Color32 = egui::Color32::from_rgb(0x00, 0xB8, 0xF5);
/// Soft cyan accent for vertical rail accents and micro-ticks.
pub(crate) const CYAN_SOFT: egui::Color32 = egui::Color32::from_rgb(0x6B, 0xC4, 0xE8);
/// Warm amber-orange micro-accent used in corner ornaments and circuit ticks.
pub(crate) const AMBER_ACCENT: egui::Color32 = egui::Color32::from_rgb(0xE5, 0x9F, 0x3C);
/// Dark slate-blue uppercase text tone for circuit-trace status and divider tags.
pub(crate) const STATUS_SLATE: egui::Color32 = egui::Color32::from_rgb(0x2E, 0x4A, 0x66);
/// Quick-action chip fill / hover / active / border tokens.
pub(crate) const CHIP_BG: egui::Color32 = egui::Color32::WHITE;
pub(crate) const CHIP_BG_HOVER: egui::Color32 = egui::Color32::from_rgb(0xEE, 0xF6, 0xFF);
pub(crate) const CHIP_BG_ACTIVE: egui::Color32 = egui::Color32::from_rgb(0xDC, 0xEC, 0xF8);
pub(crate) const CHIP_BORDER: egui::Color32 = egui::Color32::from_rgb(0x9B, 0xBA, 0xD1);
pub(crate) const CHIP_BORDER_HOVER: egui::Color32 = egui::Color32::from_rgb(0x56, 0xA6, 0xD2);
/// Recessed subtle blush-white editor surface and blush-pink active cursor line.
pub(crate) const EDITOR_BG: egui::Color32 = egui::Color32::from_rgb(0xFC, 0xF6, 0xF9);
pub(crate) const EDITOR_ACTIVE_LINE: egui::Color32 = egui::Color32::from_rgb(0xF4, 0xE3, 0xEC);
/// Soft ice-white fill for sharp rectangular divider label tags.
pub(crate) const TAG_BG: egui::Color32 = egui::Color32::from_rgb(0xF4, 0xF8, 0xFD);
/// Inactive interlocking tab surface fill.
pub(crate) const INACTIVE_TAB_BG: egui::Color32 = egui::Color32::from_rgb(0xEE, 0xF4, 0xFA);
