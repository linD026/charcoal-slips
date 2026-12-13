//! Overleaf-style PDF viewer subsystem.
//!
//! Decouples PDFium rasterization and text/link extraction onto a dedicated
//! background worker thread (`worker`) while keeping UI state (`state`),
//! coordinate projection (`transform`), and SyncTeX lookup (`synctex`) crisp
//! and non-blocking on the `egui` thread.

pub mod state;
pub mod synctex;
pub mod transform;
pub mod worker;

pub use state::{BuildStatus, PdfViewerState, ZoomMode};
