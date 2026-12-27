//! Read-only Markdown preview tab for the General Panel.
//!
//! Reuses the shared [`crate::ui::markdown::render_markdown`] renderer and mirrors
//! any open editor buffer live when the same file is open in Central or a General
//! Editor tab; otherwise reads from disk and auto-reloads on mtime changes.

use crate::ui::markdown::render_markdown;
use crate::ui::theme::UiPalette;
use eframe::egui;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

const DISK_STAT_INTERVAL: Duration = Duration::from_millis(500);

/// Per-tab state for one rendered Markdown file inside the General Panel.
pub struct MarkdownTabState {
    pub id: u64,
    pub path: PathBuf,
    cached_text: String,
    cached_mtime: Option<SystemTime>,
    cached_generation: Option<u64>,
    last_stat_check: Option<Instant>,
    last_error: Option<String>,
    needs_reload: bool,
}

impl MarkdownTabState {
    /// Creates a new Markdown tab for `path`.
    pub fn new(id: u64, path: PathBuf) -> Self {
        Self {
            id,
            path,
            cached_text: String::new(),
            cached_mtime: None,
            cached_generation: None,
            last_stat_check: None,
            last_error: None,
            needs_reload: true,
        }
    }

    /// Forces a reload from disk on the next frame.
    pub fn request_reload(&mut self) {
        self.needs_reload = true;
        self.last_stat_check = None;
    }

    /// Returns `true` when the cached snapshot lags behind `live_gen` (avoids cloning
    /// the entire editor buffer on frames where `text_generation` is unchanged).
    pub fn needs_live_refresh(&self, live_gen: u64) -> bool {
        self.needs_reload || self.cached_generation != Some(live_gen)
    }

    /// Syncs cached Markdown text from `live_buffer` (`(text_generation, text)`) when
    /// the file is open in an editor pane, or from disk when mtime changes.
    pub fn refresh(&mut self, live_buffer: Option<(u64, &str)>) {
        if let Some((buf_gen, text)) = live_buffer {
            if self.cached_generation != Some(buf_gen) || self.needs_reload {
                self.cached_text.clear();
                self.cached_text.push_str(text);
                self.cached_generation = Some(buf_gen);
                self.last_error = None;
                self.needs_reload = false;
            }
            return;
        }

        let now = Instant::now();
        if !self.needs_reload
            && self.cached_generation.is_none()
            && self
                .last_stat_check
                .is_some_and(|t| now.duration_since(t) < DISK_STAT_INTERVAL)
        {
            return;
        }
        self.last_stat_check = Some(now);

        let disk_mtime = fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        let disk_changed = self.needs_reload
            || self.cached_generation.is_some()
            || disk_mtime != self.cached_mtime;
        if !disk_changed {
            return;
        }

        self.cached_generation = None;
        self.needs_reload = false;
        self.cached_mtime = disk_mtime;
        match fs::read_to_string(&self.path) {
            Ok(content) => {
                self.cached_text = content;
                self.last_error = None;
            }
            Err(err) => {
                self.cached_text.clear();
                self.last_error = Some(format!("Failed to read {}: {}", self.path.display(), err));
            }
        }
    }
}

/// Actions emitted by the Markdown preview toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownTabAction {
    None,
    Refresh,
    EditInGeneral,
}

/// Renders one Markdown preview tab body.
pub fn render_markdown_tab(
    ui: &mut egui::Ui,
    tab: &mut MarkdownTabState,
    palette: &UiPalette,
    font_size: f32,
    is_live: bool,
) -> MarkdownTabAction {
    let mut action = MarkdownTabAction::None;

    ui.horizontal(|ui| {
        let source_label = if is_live { "Live buffer" } else { "From disk" };
        let header = format!("{} ({})", tab.path.display(), source_label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("Edit")
                .on_hover_text("Open this file in a General Editor tab")
                .clicked()
            {
                action = MarkdownTabAction::EditInGeneral;
            }
            if !is_live
                && ui
                    .small_button("🔄")
                    .on_hover_text("Reload Markdown from disk")
                    .clicked()
            {
                action = MarkdownTabAction::Refresh;
            }
            ui.add(
                egui::Label::new(egui::RichText::new(&header).color(palette.muted).small())
                    .truncate(true),
            )
            .on_hover_text(&header);
        });
    });
    ui.separator();

    if let Some(ref err) = tab.last_error {
        ui.label(egui::RichText::new(err).color(palette.err));
        return action;
    }

    let md_style = palette.markdown_style(font_size.max(12.0));
    egui::ScrollArea::vertical()
        .id_source(("markdown_preview_scroll", tab.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if tab.cached_text.trim().is_empty() {
                ui.label(egui::RichText::new("(empty file)").color(palette.muted));
            } else {
                render_markdown(ui, &tab.cached_text, &md_style);
            }
        });

    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_tab_prefers_live_buffer_and_falls_back_to_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.md");
        fs::write(&path, "# Disk Title").unwrap();

        let mut tab = MarkdownTabState::new(1, path);
        tab.refresh(None);
        assert_eq!(tab.cached_text, "# Disk Title");
        assert!(tab.cached_generation.is_none());

        tab.refresh(Some((3, "# Live Edit")));
        assert_eq!(tab.cached_text, "# Live Edit");
        assert_eq!(tab.cached_generation, Some(3));

        // Falling back to disk reloads disk contents immediately.
        tab.refresh(None);
        assert_eq!(tab.cached_text, "# Disk Title");
        assert!(tab.cached_generation.is_none());
    }
}
