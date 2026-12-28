//! External file modification detection, non-destructive reload, and block-level conflict review.
//!
//! Runs on `close_file`, switching away in `open_file`, app exit (`close_requested`), and
//! pre-save (`Ctrl+S` / Build) — never via periodic polling. Clean buffers auto-reload via
//! `replace_char_range` so `Ctrl+Z` can undo external reloads. Dirty buffers never overwrite
//! external edits; instead, diffs are wrapped into editable inline [`ConflictBlock`] boxes
//! backed by [`crate::text_diff`], with a bottom status/iterator banner.

use crate::CCslipsApp;
use crate::fileops::FileEventKind;
use crate::monitor::{MonitoredResource, ResourceCategory, ResourceMetrics};
use crate::text_diff::{compute_diff_hunks, locate_text_block};
use eframe::egui;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::mem::size_of;
use std::path::Path;
use std::time::SystemTime;

/// Disk synchronization state for the currently opened editor file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ExternalFileState {
    #[default]
    Clean,
    Conflict,
    Deleted,
}

/// Editable modified block shown in the conflict review index when both local and disk changed.
#[derive(Clone, Debug)]
pub struct ConflictBlock {
    pub id: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub start_char: usize,
    pub local_text: String,
    /// User-editable replacement text initialized from the external file's version.
    pub edited_text: String,
    /// Measured rendered height of the inline conflict box for spacer reservation.
    pub cached_box_height: f32,
}

impl ConflictBlock {
    /// Returns the 0-based line index after which this block's inline box should be rendered.
    pub fn anchor_line(&self, total_lines: usize) -> usize {
        if total_lines == 0 {
            return 0;
        }
        let raw = if self.end_line > self.start_line {
            self.end_line - 1
        } else {
            self.start_line
        };
        raw.min(total_lines - 1)
    }
}

/// Tracks disk fingerprint and conflict review blocks for the active editor file.
#[derive(Clone)]
pub struct OpenFileSyncState {
    pub last_disk_mtime: Option<SystemTime>,
    pub last_disk_len: u64,
    pub last_disk_hash: u64,
    pub saved_text_generation: u64,
    pub external_state: ExternalFileState,
    pub conflict_blocks: Vec<ConflictBlock>,
    pub pending_disk_text: Option<String>,
    /// Disk fingerprint captured when conflict blocks were built (never overwritten by unseen edits).
    pub pending_disk_mtime: Option<SystemTime>,
    pub pending_disk_len: u64,
    /// Last disk hash for which we built conflict blocks (prevents re-logging duplicate checks).
    pub(crate) last_conflict_hash: Option<u64>,
    next_block_id: usize,
    /// Zero-based index of the currently focused conflict block in the bottom iterator banner.
    pub active_conflict_idx: usize,
}

impl Default for OpenFileSyncState {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenFileSyncState {
    pub fn new() -> Self {
        Self {
            last_disk_mtime: None,
            last_disk_len: 0,
            last_disk_hash: 0,
            saved_text_generation: 0,
            external_state: ExternalFileState::Clean,
            conflict_blocks: Vec::new(),
            pending_disk_text: None,
            pending_disk_mtime: None,
            pending_disk_len: 0,
            last_conflict_hash: None,
            next_block_id: 1,
            active_conflict_idx: 0,
        }
    }

    pub fn clear_conflicts(&mut self) {
        self.external_state = ExternalFileState::Clean;
        self.conflict_blocks.clear();
        self.pending_disk_text = None;
        self.pending_disk_mtime = None;
        self.pending_disk_len = 0;
        self.last_conflict_hash = None;
        self.active_conflict_idx = 0;
    }

    pub fn reset(&mut self) {
        self.last_disk_mtime = None;
        self.last_disk_len = 0;
        self.last_disk_hash = 0;
        self.saved_text_generation = 0;
        self.clear_conflicts();
    }

    pub fn record_snapshot(&mut self, path: &Path, content: &str, text_generation: u64) {
        let meta = fs::metadata(path).ok();
        self.last_disk_mtime = meta.as_ref().and_then(|m| m.modified().ok());
        self.last_disk_len = meta
            .as_ref()
            .map(|m| m.len())
            .unwrap_or(content.len() as u64);
        self.last_disk_hash = hash_text(content);
        self.saved_text_generation = text_generation;
        self.clear_conflicts();
    }

    pub fn is_buffer_dirty(&self, current_text_generation: u64) -> bool {
        current_text_generation != self.saved_text_generation
    }

    pub(crate) fn populate_conflict_blocks(
        &mut self,
        local_text: &str,
        disk_text: &str,
        disk_hash: u64,
        disk_mtime: Option<SystemTime>,
        disk_len: u64,
    ) {
        let hunks = compute_diff_hunks(local_text, disk_text);
        self.conflict_blocks = hunks
            .into_iter()
            .map(|h| {
                let id = self.next_block_id;
                self.next_block_id = self.next_block_id.wrapping_add(1);
                ConflictBlock {
                    id,
                    start_line: h.start_line,
                    end_line: h.end_line,
                    start_char: h.start_char,
                    local_text: h.local_text,
                    edited_text: h.external_text,
                    cached_box_height: 140.0,
                }
            })
            .collect();
        self.pending_disk_text = Some(disk_text.to_string());
        self.pending_disk_mtime = disk_mtime;
        self.pending_disk_len = disk_len;
        self.last_conflict_hash = Some(disk_hash);
        self.active_conflict_idx = 0;
        self.external_state = ExternalFileState::Conflict;
    }
}

impl MonitoredResource for OpenFileSyncState {
    fn resource_name(&self) -> &str {
        "External Sync Snapshot"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Buffers
    }

    fn is_clearable(&self) -> bool {
        self.external_state == ExternalFileState::Clean
    }

    fn metrics(&self) -> ResourceMetrics {
        let block_bytes: usize = self
            .conflict_blocks
            .iter()
            .map(|b| size_of::<ConflictBlock>() + b.local_text.len() + b.edited_text.len())
            .sum();
        let snap_bytes = self
            .pending_disk_text
            .as_ref()
            .map_or(0, |s| size_of::<String>() + s.len());
        let detail = match self.external_state {
            ExternalFileState::Clean => None,
            ExternalFileState::Conflict => Some("conflict".to_string()),
            ExternalFileState::Deleted => Some("deleted".to_string()),
        };
        ResourceMetrics {
            item_count: self.conflict_blocks.len(),
            item_label: "blocks",
            bytes: block_bytes + snap_bytes,
            detail,
        }
    }

    fn clear_resource(&mut self) {
        self.clear_conflicts();
    }
}

pub(crate) fn hash_text(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl CCslipsApp {
    /// Records the disk fingerprint and editor `text_generation` for the newly loaded or saved file.
    pub fn record_open_file_snapshot(&mut self, path: &Path, content: &str) {
        self.file_sync
            .record_snapshot(path, content, self.editor.text_generation());
    }

    /// Checks whether the currently open file was modified or deleted externally.
    ///
    /// - Clean buffer + external edit -> reloads in place via `replace_char_range` (undoable!).
    /// - Dirty buffer + external edit -> wraps differences into editable conflict blocks (no overwrite).
    pub fn sync_open_file_from_disk(&mut self, ctx: Option<&egui::Context>) {
        let Some(path) = self.current_file.clone() else {
            return;
        };

        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if self.file_sync.external_state != ExternalFileState::Deleted {
                    self.file_sync.external_state = ExternalFileState::Deleted;
                    self.file_sync.conflict_blocks.clear();
                    self.file_sync.pending_disk_text = None;
                    self.append_log(&format!(
                        "[FILE] ⚠ Active file was deleted externally: {}",
                        path.display()
                    ));
                    if let Some(c) = ctx {
                        c.request_repaint();
                    }
                }
                return;
            }
            Err(_) => return,
        };

        // If previously marked deleted and the file reappeared, continue below to diff/reload.
        let disk_mtime = meta.modified().ok();
        let disk_len = meta.len();
        if self.file_sync.external_state != ExternalFileState::Deleted
            && disk_mtime == self.file_sync.last_disk_mtime
            && disk_len == self.file_sync.last_disk_len
        {
            return;
        }

        // Guard against transient atomic-rename races where metadata exists momentarily before read.
        let Ok(disk_text) = fs::read_to_string(&path) else {
            return;
        };
        let disk_hash = hash_text(&disk_text);

        if disk_hash == self.file_sync.last_disk_hash {
            self.file_sync.last_disk_mtime = disk_mtime;
            self.file_sync.last_disk_len = disk_len;
            if self.file_sync.external_state == ExternalFileState::Deleted {
                self.file_sync.clear_conflicts();
            }
            return;
        }

        // Skip redundant rebuild if we are already showing conflict blocks for this exact disk hash.
        if self.file_sync.external_state == ExternalFileState::Conflict
            && self.file_sync.last_conflict_hash == Some(disk_hash)
        {
            return;
        }

        let is_dirty = self
            .file_sync
            .is_buffer_dirty(self.editor.text_generation());

        if !is_dirty {
            let old_len = self.editor.len_chars();
            let (old_anchor, old_head) = self.editor.cursor_range();
            // Record reload in undo history so Ctrl/Cmd+Z can revert it as documented.
            self.editor.replace_char_range(0, old_len, &disk_text, true);
            let new_len = self.editor.len_chars();
            self.editor
                .set_cursor(old_anchor.min(new_len), old_head.min(new_len), false);
            self.editor.center_on_cursor();

            let text_gen = self.editor.text_generation();
            let shared_buf = self.editor.shared_buffer();
            self.file_sync.last_disk_mtime = disk_mtime;
            self.file_sync.last_disk_len = disk_len;
            self.file_sync.last_disk_hash = disk_hash;
            self.file_sync.saved_text_generation = text_gen;
            self.file_sync.clear_conflicts();
            self.propagate_sync_snapshot(&shared_buf, text_gen);

            self.append_log(&format!(
                "[FILE] 🔄 Reloaded external modification: {}",
                path.display()
            ));
            self.notify_file_event(FileEventKind::ExternalModified, Some(&path));
            if let Some(c) = ctx {
                c.request_repaint();
            }
            return;
        }

        // Dirty buffer + external change: compute modified blocks without overwriting either side.
        let local_text = self.editor.flat_text().to_string();
        if hash_text(&local_text) == disk_hash {
            self.file_sync.last_disk_mtime = disk_mtime;
            self.file_sync.last_disk_len = disk_len;
            self.file_sync.last_disk_hash = disk_hash;
            self.file_sync.saved_text_generation = self.editor.text_generation();
            self.file_sync.clear_conflicts();
            return;
        }

        self.file_sync.populate_conflict_blocks(
            &local_text,
            &disk_text,
            disk_hash,
            disk_mtime,
            disk_len,
        );
        self.jump_to_conflict_block_idx(0);
        self.append_log(&format!(
            "[FILE] ⚠ External modification conflict ({} block(s)): {}",
            self.file_sync.conflict_blocks.len(),
            path.display()
        ));
        if let Some(c) = ctx {
            c.request_repaint();
        }
    }

    /// Focuses and centers the editor on conflict block `idx` (clamped to available blocks).
    pub fn jump_to_conflict_block_idx(&mut self, idx: usize) {
        let len = self.file_sync.conflict_blocks.len();
        if len == 0 {
            self.file_sync.active_conflict_idx = 0;
            return;
        }
        let clamped = idx.min(len - 1);
        self.file_sync.active_conflict_idx = clamped;
        let block = &self.file_sync.conflict_blocks[clamped];
        let local_text = self.editor.flat_text().to_string();
        if let Some((s, e)) = locate_text_block(&local_text, &block.local_text, block.start_char) {
            self.jump_request = Some((s, e));
        }
    }

    /// Applies one conflict block (using its user-edited text) into the editor via string matching.
    pub fn apply_conflict_block(&mut self, block_id: usize, ctx: &egui::Context) -> bool {
        let Some(pos) = self
            .file_sync
            .conflict_blocks
            .iter()
            .position(|b| b.id == block_id)
        else {
            return false;
        };
        let block = self.file_sync.conflict_blocks.remove(pos);
        let local_text = self.editor.flat_text().to_string();
        let Some((start_char, end_char)) =
            locate_text_block(&local_text, &block.local_text, block.start_char)
        else {
            self.append_log(&format!(
                "[FILE] ⚠ Could not locate conflict block #{} in editor; keeping it open.",
                block.id
            ));
            self.file_sync.conflict_blocks.insert(pos, block);
            return false;
        };

        let inserted_chars = block.edited_text.chars().count();
        self.editor
            .replace_char_range(start_char, end_char, &block.edited_text, true);
        // Shift char-offset hints for remaining blocks after the edited span.
        let delta = inserted_chars as isize - (end_char.saturating_sub(start_char)) as isize;
        if delta != 0 {
            for rem in &mut self.file_sync.conflict_blocks {
                if rem.start_char > start_char {
                    rem.start_char = (rem.start_char as isize + delta).max(0) as usize;
                }
            }
        }
        let target = start_char + inserted_chars;
        self.jump_request = Some((start_char, target));
        ctx.request_repaint();

        self.finalize_conflict_if_empty();
        true
    }

    /// Discards one external conflict block without altering the editor buffer.
    pub fn discard_conflict_block(&mut self, block_id: usize) {
        self.file_sync.conflict_blocks.retain(|b| b.id != block_id);
        self.finalize_conflict_if_empty();
    }

    /// Advances the recorded disk snapshot once all conflict blocks have been handled.
    fn finalize_conflict_if_empty(&mut self) {
        if !self.file_sync.conflict_blocks.is_empty() {
            let max_idx = self.file_sync.conflict_blocks.len() - 1;
            self.file_sync.active_conflict_idx = self.file_sync.active_conflict_idx.min(max_idx);
            return;
        }
        if let Some(path) = self.current_file.clone() {
            if !path.exists() {
                self.file_sync.external_state = ExternalFileState::Deleted;
                return;
            }
            // Stamp the exact version that the user actually reviewed so unseen V2 writes
            // are never silently marked clean and overwritten on the next Ctrl+S.
            let reviewed_mtime = self.file_sync.pending_disk_mtime;
            let reviewed_len = self.file_sync.pending_disk_len;
            let reviewed_hash = self
                .file_sync
                .last_conflict_hash
                .or_else(|| self.file_sync.pending_disk_text.as_deref().map(hash_text))
                .unwrap_or(self.file_sync.last_disk_hash);
            self.file_sync.last_disk_mtime = reviewed_mtime;
            self.file_sync.last_disk_len = reviewed_len;
            self.file_sync.last_disk_hash = reviewed_hash;
            let text_gen = self.editor.text_generation();
            let shared_buf = self.editor.shared_buffer();
            let matches_reviewed = hash_text(self.editor.flat_text()) == reviewed_hash;
            if matches_reviewed {
                self.file_sync.saved_text_generation = text_gen;
            }
            for tab in &mut self.general_panel.tabs {
                if let crate::ui::panels::general::GeneralTabItem::Editor(pane) = tab
                    && std::rc::Rc::ptr_eq(&pane.editor.shared_buffer(), &shared_buf)
                {
                    pane.file_sync.last_disk_mtime = reviewed_mtime;
                    pane.file_sync.last_disk_len = reviewed_len;
                    pane.file_sync.last_disk_hash = reviewed_hash;
                    if matches_reviewed {
                        pane.file_sync.saved_text_generation = text_gen;
                    }
                    pane.file_sync.clear_conflicts();
                }
            }
            self.notify_file_event(FileEventKind::ExternalModified, Some(&path));
        }
        self.file_sync.clear_conflicts();
    }

    /// Mirrors updated disk metadata & `saved_text_generation` onto sibling General Editor tabs.
    fn propagate_sync_snapshot(
        &mut self,
        shared_buf: &std::rc::Rc<std::cell::RefCell<crate::editor::SharedBuffer>>,
        text_gen: u64,
    ) {
        for tab in &mut self.general_panel.tabs {
            if let crate::ui::panels::general::GeneralTabItem::Editor(pane) = tab
                && std::rc::Rc::ptr_eq(&pane.editor.shared_buffer(), shared_buf)
            {
                pane.file_sync.last_disk_mtime = self.file_sync.last_disk_mtime;
                pane.file_sync.last_disk_len = self.file_sync.last_disk_len;
                pane.file_sync.last_disk_hash = self.file_sync.last_disk_hash;
                pane.file_sync.saved_text_generation = text_gen;
                pane.file_sync.clear_conflicts();
            }
        }
    }

    /// Explicitly writes the current editor buffer to disk, bypassing the conflict guard.
    pub fn force_save_current_file(&mut self) {
        self.file_sync.clear_conflicts();
        self.write_current_file_unchecked();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_state_tracks_dirty_and_populates_conflict_blocks() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("paper.tex");
        let initial = "alpha\nbeta\ngamma\n";
        fs::write(&path, initial).unwrap();

        let mut state = OpenFileSyncState::new();
        state.record_snapshot(&path, initial, 1);
        assert!(!state.is_buffer_dirty(1));
        assert!(state.is_buffer_dirty(2));

        let local = "alpha\nbeta-local\ngamma\n";
        let external = "alpha\nbeta-ext\ngamma\n";
        let h = hash_text(external);
        state.populate_conflict_blocks(local, external, h, None, external.len() as u64);
        assert_eq!(state.external_state, ExternalFileState::Conflict);
        assert_eq!(state.conflict_blocks.len(), 1);
        assert_eq!(state.conflict_blocks[0].local_text, "beta-local\n");
        assert_eq!(state.conflict_blocks[0].edited_text, "beta-ext\n");
        assert_eq!(state.metrics().item_count, 1);
        state.clear_resource();
        assert_eq!(state.metrics().item_count, 0);
    }
}
