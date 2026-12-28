//! **Gilded Bastion Dark** theme subsystem.
//!
//! Hosts dark-mode procedural panel boundaries (`panels`) and AI Chat chrome (`chat`).
//! Shared palette resolution, geometry helpers, embedded PNG loading (`load_theme`),
//! and shared surface painters (`controls`, `toolbar`, `windows`, `popups`) live at
//! `src/ui/theme/` root and are exposed through the unified facade in `src/ui/theme/mod.rs`.

pub mod chat;
pub mod panels;
