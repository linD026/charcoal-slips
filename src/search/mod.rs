//! Shared workspace search, replace tracking, and PDF-to-editor sync lookup.
//!
//! Centralizes file discovery across the configured workspace directory for both
//! the interactive Find & Replace window (`src/ui/search_window.rs`) and
//! plain-PDF / LaTeX macro fallback sync ([`pdf_sync`]).

pub mod pdf_sync;

use crate::CCslipsApp;
use crate::monitor::{MonitoredResource, ResourceCategory, ResourceMetrics};
use std::collections::BTreeMap;
use std::fs;
use std::mem::size_of;
use std::path::{Path, PathBuf};

/// Returns `true` when `path` is a regular file outside hidden directories (`.git`, `.ccslips`)
/// and build artifact directories (`target`), evaluated relative to `working_dir`.
pub fn is_searchable_workspace_file(working_dir: &Path, path: &Path) -> bool {
    let rel = path.strip_prefix(working_dir).unwrap_or(path);
    path.is_file()
        && !rel.components().any(|c| {
            let s = c.as_os_str().to_string_lossy();
            (s.starts_with('.') && s != "." && s != "..") || s == "target"
        })
}

/// Returns sorted workspace files under `working_dir`.
///
/// When `extensions` is `Some(&[...])`, keeps only files whose extension matches
/// one of the lowercase entries; otherwise returns all non-ignored regular files.
pub fn collect_workspace_files(working_dir: &Path, extensions: Option<&[&str]>) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(working_dir)
        .into_iter()
        .flatten()
        .map(|entry| entry.into_path())
        .filter(|path| {
            if !is_searchable_workspace_file(working_dir, path) {
                return false;
            }
            match extensions {
                Some(exts) => path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|ext| exts.iter().any(|allowed| ext.eq_ignore_ascii_case(allowed)))
                    .unwrap_or(false),
                None => true,
            }
        })
        .collect();
    files.sort();
    files
}

/// Counts non-overlapping byte-exact occurrences of `query` in `content` and pushes
/// character-indexed [`SearchResult`] entries into `out`. Returns the match count added.
fn collect_matches_in_text(
    file: &Path,
    content: &str,
    query: &str,
    out: &mut Vec<SearchResult>,
) -> usize {
    if query.is_empty() {
        return 0;
    }

    let query_char_len = query.chars().count();
    let mut absolute_byte_start = 0usize;
    let mut absolute_char_start = 0usize;
    let mut count = 0usize;

    while let Some(idx) = content[absolute_byte_start..].find(query) {
        let match_byte_pos = absolute_byte_start + idx;
        let skipped_chars = content[absolute_byte_start..match_byte_pos]
            .chars()
            .count();
        let char_start = absolute_char_start + skipped_chars;

        out.push(SearchResult {
            file: file.to_path_buf(),
            start: char_start,
            end: char_start + query_char_len,
        });
        count += 1;

        absolute_byte_start = match_byte_pos + query.len();
        absolute_char_start = char_start + query_char_len;
    }

    count
}

/// Single character-span match inside a workspace file.
#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub struct SearchResult {
    pub file: PathBuf,
    pub start: usize,
    pub end: usize,
}

/// Per-file match and replacement progress shown in the Find & Replace window.
#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub struct FileSearchSummary {
    pub file: PathBuf,
    /// Match count found when the search session began (`N` in `(Updated x/n)`).
    pub initial_matches: usize,
    /// Unreplaced matches currently remaining in this file.
    pub remaining_matches: usize,
    /// Replacements completed in this file (`x` in `(Updated x/n)`).
    pub replaced_count: usize,
}

/// Persistent state backing workspace Find & Replace and monitor telemetry.
#[derive(Default)]
pub struct SearchState {
    pub is_active: bool,
    pub find_query: String,
    pub replace_query: String,
    pub search_all_files: bool,
    pub matches: Vec<SearchResult>,
    pub current_match_idx: usize,
    pub has_reached_end: bool,
    pub focus_find: bool,
    pub focus_replace: bool,
    pub query_modified: bool,
    /// Number of files scanned in the most recent search run.
    pub searched_files_count: usize,
    /// Relative or display paths of files scanned with zero matches in the latest search.
    pub zero_match_files: Vec<PathBuf>,
    /// Matched files paired with initial, remaining, and replaced counts.
    pub file_summaries: Vec<FileSearchSummary>,
    /// Total matches found at the start of the active search/replace session (`N` in `Updated X/N`).
    pub replace_target_total: usize,
    /// Total replacements applied during the active search/replace session (`X` in `Updated X/N`).
    pub replaced_count: usize,
}

impl SearchState {
    /// Clears all search matches, file summaries, and `(Updated X/N)` replacement counters.
    pub fn reset_results(&mut self) {
        self.matches.clear();
        self.current_match_idx = 0;
        self.has_reached_end = false;
        self.searched_files_count = 0;
        self.zero_match_files.clear();
        self.file_summaries.clear();
        self.replace_target_total = 0;
        self.replaced_count = 0;
    }

    /// Recomputes `remaining_matches` across [`Self::file_summaries`] from [`Self::matches`]
    /// while preserving `initial_matches` and `replaced_count`.
    pub fn sync_remaining_counts(&mut self) {
        let mut counts: BTreeMap<&PathBuf, usize> = BTreeMap::new();
        for m in &self.matches {
            *counts.entry(&m.file).or_insert(0) += 1;
        }
        for summary in &mut self.file_summaries {
            summary.remaining_matches = counts.get(&summary.file).copied().unwrap_or(0);
        }
    }

    /// Records `delta` replacements applied to `file`, clamping overall and per-file totals safely.
    pub fn record_file_replaced(&mut self, file: &Path, delta: usize) {
        if delta == 0 {
            return;
        }
        self.replaced_count = self.replaced_count.saturating_add(delta);
        if self.replaced_count > self.replace_target_total {
            self.replace_target_total = self.replaced_count;
        }
        if let Some(summary) = self.file_summaries.iter_mut().find(|s| s.file == file) {
            summary.replaced_count = summary.replaced_count.saturating_add(delta);
            if summary.replaced_count > summary.initial_matches {
                summary.initial_matches = summary.replaced_count;
            }
        }
    }
}

impl MonitoredResource for SearchState {
    fn resource_name(&self) -> &str {
        "Editor Search Matches"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Subsystems
    }

    fn metrics(&self) -> ResourceMetrics {
        let match_bytes: usize = self
            .matches
            .iter()
            .map(|m| size_of::<SearchResult>() + m.file.as_os_str().len())
            .sum();
        let summary_bytes: usize = self
            .file_summaries
            .iter()
            .map(|s| size_of::<FileSearchSummary>() + s.file.as_os_str().len())
            .sum();
        let zero_bytes: usize = self
            .zero_match_files
            .iter()
            .map(|p| size_of::<PathBuf>() + p.as_os_str().len())
            .sum();
        ResourceMetrics {
            item_count: self.matches.len(),
            item_label: "matches",
            bytes: match_bytes + summary_bytes + zero_bytes,
            detail: (!self.file_summaries.is_empty())
                .then(|| format!("{} files", self.file_summaries.len())),
        }
    }

    fn clear_resource(&mut self) {
        self.reset_results();
        self.matches.shrink_to_fit();
        self.file_summaries.shrink_to_fit();
        self.zero_match_files.shrink_to_fit();
    }
}

/// Core text-search runner operating on explicit state/buffer inputs (shared by app actions and tests).
pub(crate) fn run_workspace_search(
    state: &mut SearchState,
    active_file: Option<&Path>,
    active_text: &str,
    working_dir: &Path,
    keep_proximity: bool,
    preserve_replace_progress: bool,
) {
    state.query_modified = false;

    let old_current_match = if keep_proximity {
        state.matches.get(state.current_match_idx).cloned()
    } else {
        None
    };

    state.matches.clear();
    state.current_match_idx = 0;
    state.has_reached_end = false;
    if !preserve_replace_progress {
        state.searched_files_count = 0;
        state.zero_match_files.clear();
        state.file_summaries.clear();
        state.replace_target_total = 0;
        state.replaced_count = 0;
    }

    if state.find_query.is_empty() {
        return;
    }

    let query = state.find_query.clone();

    if state.search_all_files {
        let candidates = collect_workspace_files(working_dir, None);
        let mut new_summaries = Vec::new();
        let mut new_zero_files = Vec::new();
        let mut scanned = 0usize;

        for path in candidates {
            // Read live memory buffer for the currently open editor file instead of stale disk content.
            let content = if active_file == Some(path.as_path()) {
                Some(active_text.to_string())
            } else {
                fs::read_to_string(&path).ok()
            };
            let Some(content) = content else {
                continue;
            };
            scanned += 1;
            let count = collect_matches_in_text(&path, &content, &query, &mut state.matches);
            if count > 0 {
                new_summaries.push(FileSearchSummary {
                    file: path,
                    initial_matches: count,
                    remaining_matches: count,
                    replaced_count: 0,
                });
            } else {
                new_zero_files.push(path);
            }
        }

        if !preserve_replace_progress {
            state.searched_files_count = scanned;
            state.file_summaries = new_summaries;
            state.zero_match_files = new_zero_files;
            state.replace_target_total = state.matches.len();
        } else {
            state.sync_remaining_counts();
        }
    } else {
        let path = active_file.map(Path::to_path_buf).unwrap_or_default();
        let count = collect_matches_in_text(&path, active_text, &query, &mut state.matches);
        if !preserve_replace_progress {
            state.searched_files_count = usize::from(!path.as_os_str().is_empty() || !active_text.is_empty());
            if count > 0 {
                state.file_summaries = vec![FileSearchSummary {
                    file: path,
                    initial_matches: count,
                    remaining_matches: count,
                    replaced_count: 0,
                }];
            } else if !path.as_os_str().is_empty() {
                state.zero_match_files = vec![path];
            }
            state.replace_target_total = state.matches.len();
        } else {
            state.sync_remaining_counts();
        }
    }

    if let Some(old_m) = old_current_match {
        let mut closest_dist = usize::MAX;
        for (i, m) in state.matches.iter().enumerate() {
            if m.file == old_m.file {
                let dist = (m.start as isize - old_m.start as isize).unsigned_abs();
                if dist < closest_dist {
                    closest_dist = dist;
                    state.current_match_idx = i;
                }
            }
        }
    }
}

impl CCslipsApp {
    /// Runs Find across either the active buffer or all searchable workspace files.
    pub fn perform_search(&mut self, keep_proximity: bool, auto_jump: bool) {
        self.perform_search_internal(keep_proximity, auto_jump, false);
    }

    /// Re-runs search after editing or replacing, optionally preserving `(Updated X/N)` totals.
    pub(crate) fn perform_search_internal(
        &mut self,
        keep_proximity: bool,
        auto_jump: bool,
        preserve_replace_progress: bool,
    ) {
        let working_dir = PathBuf::from(&self.config.build.working_directory);
        run_workspace_search(
            &mut self.search_state,
            self.current_file.as_deref(),
            &self.editor_text,
            &working_dir,
            keep_proximity,
            preserve_replace_progress,
        );

        if auto_jump && !self.search_state.matches.is_empty() {
            self.jump_to_current_match();
        }
    }

    /// Opens the file for `current_match_idx` if needed and scrolls the editor to its span.
    pub fn jump_to_current_match(&mut self) {
        if self.search_state.matches.is_empty() {
            return;
        }

        self.search_state.current_match_idx = self
            .search_state
            .current_match_idx
            .min(self.search_state.matches.len().saturating_sub(1));

        let match_item = self.search_state.matches[self.search_state.current_match_idx].clone();
        self.open_match_file(&match_item.file);
        self.jump_request = Some((match_item.start, match_item.end));
    }

    /// Jumps to the first active match belonging to `file`, or opens `file` if all matches were replaced.
    pub fn jump_to_file_summary(&mut self, file: &Path) {
        if let Some(idx) = self
            .search_state
            .matches
            .iter()
            .position(|m| m.file == file)
        {
            self.search_state.has_reached_end = false;
            self.search_state.current_match_idx = idx;
            self.jump_to_current_match();
        } else {
            self.open_match_file(file);
        }
    }

    fn open_match_file(&mut self, file: &Path) {
        if self.current_file.as_deref() != Some(file) && file.exists() {
            // Persist live editor edits before switching to another file.
            if let Some(path) = &self.current_file {
                let _ = fs::write(path, &self.editor_text);
            }
            if let Ok(content) = fs::read_to_string(file) {
                self.editor_text = content;
                self.current_file = Some(file.to_path_buf());
            }
        }
    }

    /// Replaces the currently selected match, increments `(Updated X/N)`, and advances to the next.
    pub fn replace_current_match(&mut self) {
        if self.search_state.matches.is_empty()
            || self.search_state.has_reached_end
            || self.search_state.query_modified
        {
            return;
        }

        self.jump_to_current_match();

        let current_order = self.search_state.current_match_idx;
        let match_item = self.search_state.matches[current_order].clone();
        let total_chars = self.editor_text.chars().count();
        let mut did_replace = false;

        if match_item.start <= total_chars && match_item.end <= total_chars {
            let before: String = self.editor_text.chars().take(match_item.start).collect();
            let after: String = self.editor_text.chars().skip(match_item.end).collect();
            self.editor_text = format!("{}{}{}", before, self.search_state.replace_query, after);
            did_replace = true;
        }

        if did_replace {
            self.search_state.record_file_replaced(&match_item.file, 1);
        }

        self.perform_search_internal(false, false, true);

        let mut target_idx = current_order;
        let inserted_len = self.search_state.replace_query.chars().count();

        if target_idx < self.search_state.matches.len() {
            let new_m = &self.search_state.matches[target_idx];
            if new_m.file == match_item.file
                && new_m.start >= match_item.start
                && new_m.start < match_item.start + inserted_len
            {
                target_idx += 1;
            }
        }

        if target_idx < self.search_state.matches.len() {
            self.search_state.current_match_idx = target_idx;
            self.jump_to_current_match();
        } else {
            self.search_state.has_reached_end = true;
            let new_end = match_item.start + inserted_len;
            self.jump_request = Some((new_end, new_end));
        }
    }

    /// Replaces every remaining match across the active buffer or workspace and records `(Updated X/N)`.
    pub fn replace_all_matches(&mut self) {
        if self.search_state.find_query.is_empty()
            || self.search_state.query_modified
            || self.search_state.matches.is_empty()
        {
            return;
        }

        let query = self.search_state.find_query.clone();
        let replace_with = self.search_state.replace_query.clone();

        if self.search_state.search_all_files {
            // Flush live buffer first so disk-backed workspace replacement stays consistent.
            if let Some(path) = &self.current_file {
                let _ = fs::write(path, &self.editor_text);
            }

            let files = collect_workspace_files(
                Path::new(&self.config.build.working_directory),
                None,
            );
            for path in files {
                let Ok(content) = fs::read_to_string(&path) else {
                    continue;
                };
                let count = content.matches(&query).count();
                if count > 0 {
                    let new_content = content.replace(&query, &replace_with);
                    let _ = fs::write(&path, &new_content);
                    if self.current_file.as_ref() == Some(&path) {
                        self.editor_text = new_content;
                    }
                    self.search_state.record_file_replaced(&path, count);
                }
            }
        } else {
            let count = self.editor_text.matches(&query).count();
            if count > 0 {
                let file = self.current_file.clone().unwrap_or_default();
                self.editor_text = self.editor_text.replace(&query, &replace_with);
                self.search_state.record_file_replaced(&file, count);
            }
        }

        self.perform_search_internal(false, false, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_summaries_and_replace_tracking_update_counts() {
        let tmp = tempfile::tempdir().expect("create temp workspace");
        let a_path = tmp.path().join("a.tex");
        let b_path = tmp.path().join("b.tex");
        let c_path = tmp.path().join("c.tex");
        fs::write(&a_path, "sys and sys").expect("write a.tex");
        fs::write(&b_path, "only sys here").expect("write b.tex");
        fs::write(&c_path, "no match here").expect("write c.tex");

        let mut state = SearchState {
            is_active: true,
            find_query: "sys".to_string(),
            replace_query: "tool".to_string(),
            search_all_files: true,
            ..SearchState::default()
        };

        run_workspace_search(&mut state, Some(&a_path), "sys and sys", tmp.path(), false, false);
        assert_eq!(state.searched_files_count, 3);
        assert_eq!(state.matches.len(), 3);
        assert_eq!(state.replace_target_total, 3);
        assert_eq!(state.replaced_count, 0);
        assert_eq!(state.file_summaries.len(), 2);
        assert_eq!(state.zero_match_files, vec![c_path]);

        // Simulate replacing one match in a.tex and re-running search preserving progress.
        state.record_file_replaced(&a_path, 1);
        run_workspace_search(&mut state, Some(&a_path), "tool and sys", tmp.path(), false, true);
        assert_eq!(state.replaced_count, 1);
        assert_eq!(state.replace_target_total, 3);
        assert_eq!(state.file_summaries[0].initial_matches, 2);
        assert_eq!(state.file_summaries[0].remaining_matches, 1);
        assert_eq!(state.file_summaries[0].replaced_count, 1);
        assert_eq!(state.file_summaries[1].initial_matches, 1);
        assert_eq!(state.file_summaries[1].remaining_matches, 1);
        assert_eq!(state.file_summaries[1].replaced_count, 0);
    }
}
