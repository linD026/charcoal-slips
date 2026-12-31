//! Cross-subsystem shared utilities (`format`, `text`, `latex`).
//!
//! Centralizes small domain-agnostic helpers reused across `ai`, `autocomplete`,
//! `editor`, `monitor`, `search`, and `ui` so sibling subsystems never import
//! internals from one another.

pub mod format;
pub mod latex;
pub mod text;

pub use format::{format_bytes, format_duration_ms};
pub use latex::{is_escaped_byte, strip_tex_comment};
pub use text::{
    collapse_blank_lines_truncate_chars, collapse_ws_truncate_chars, strip_line_ending,
    truncate_utf8_bytes,
};
