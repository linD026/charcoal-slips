//! **Alabaster Citadel** light theme module.
//!
//! Keeps light-mode procedural panel boundaries, interlocking cyan tabs, and
//! cyber-geometric AI Chat chrome decoupled from **Gilded Bastion Dark**
//! (`src/ui/theme/bastion/`), exposed through the unified facade in `src/ui/theme/mod.rs`.

pub mod chat;
pub mod panels;
pub mod sessions;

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
/// Inactive interlocking tab surface fill.
pub(crate) const INACTIVE_TAB_BG: egui::Color32 = egui::Color32::from_rgb(0xEE, 0xF4, 0xFA);

/// Steel-slate chat card and right-panel tab palette constants for **Alabaster Citadel**.
/// Keeps `BORDER_STEEL_CYAN` (`#86BBD8`) and existing Alabaster ornaments intact.
pub(crate) const SLATE_CANVAS_BG: egui::Color32 = egui::Color32::from_rgb(0xEC, 0xF3, 0xF9);
pub(crate) const SLATE_CARD_BORDER: egui::Color32 = egui::Color32::from_rgb(0x9B, 0xB5, 0xCD);
pub(crate) const SLATE_HEADER_BG: egui::Color32 = egui::Color32::from_rgb(0x74, 0x8B, 0xA3);
pub(crate) const SLATE_CYAN_ACCENT: egui::Color32 = egui::Color32::from_rgb(0x38, 0xBD, 0xF8);
pub(crate) const SLATE_DONE_BG: egui::Color32 = egui::Color32::from_rgb(0xE1, 0xF7, 0xEC);
pub(crate) const SLATE_DONE_BORDER: egui::Color32 = egui::Color32::from_rgb(0xA7, 0xE3, 0xC6);
pub(crate) const SLATE_DONE_TEXT: egui::Color32 = egui::Color32::from_rgb(0x1E, 0x7E, 0x5A);
pub(crate) const SLATE_TELEMETRY_BG: egui::Color32 = egui::Color32::from_rgb(0xF3, 0xF7, 0xFB);
pub(crate) const SLATE_TELEMETRY_BORDER: egui::Color32 = egui::Color32::from_rgb(0xD4, 0xE1, 0xED);
pub(crate) const SLATE_BTN_BG: egui::Color32 = egui::Color32::from_rgb(0xF4, 0xF8, 0xFB);
pub(crate) const SLATE_BTN_BORDER: egui::Color32 = egui::Color32::from_rgb(0xC3, 0xD4, 0xE4);
pub(crate) const SLATE_USER_BG: egui::Color32 = egui::Color32::from_rgb(0xDC, 0xEB, 0xFA);
pub(crate) const SLATE_USER_BORDER: egui::Color32 = egui::Color32::from_rgb(0x8F, 0xB2, 0xD4);
pub(crate) const SLATE_USER_TITLE: egui::Color32 = egui::Color32::from_rgb(0x2B, 0x6C, 0xB0);
pub(crate) const SLATE_USER_TIME: egui::Color32 = egui::Color32::from_rgb(0x5A, 0x76, 0x94);
pub(crate) const SLATE_BODY_TEXT: egui::Color32 = egui::Color32::from_rgb(0x1E, 0x29, 0x3B);
pub(crate) const SLATE_MUTED_TEXT: egui::Color32 = egui::Color32::from_rgb(0x33, 0x4E, 0x68);
pub(crate) const SLATE_STATELESS_BG: egui::Color32 = egui::Color32::from_rgb(0xE2, 0xEA, 0xF2);
pub(crate) const SLATE_STATELESS_BORDER: egui::Color32 = egui::Color32::from_rgb(0xB8, 0xCB, 0xE0);
/// Cool-navy drop shadow (`#1A365D` @ `18/255`) and faint canvas dot-grid (`#5A85B0` @ `32/255`).
pub(crate) const SLATE_SHADOW: egui::Color32 = egui::Color32::from_rgba_premultiplied(2, 4, 7, 18);
pub(crate) const SLATE_DOT_GRID: egui::Color32 =
    egui::Color32::from_rgba_premultiplied(11, 17, 22, 32);
