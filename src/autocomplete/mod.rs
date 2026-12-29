//! Academic LaTeX intelligence: asynchronous workspace indexing, `.bib` resolution,
//! scrollable completions with selected-row detail, Go-to-Definition, and editor overlays.

pub mod auto_scan;
pub mod bib;
pub mod editor_overlay;
pub mod latex_index;

use crate::CCslipsApp;
use crate::config::{AutocompleteEntry, parse_hex};
use crate::editor::VirtualEditorOutput;
use crate::fileops::workspace::relative_workspace_path;
use crate::fileops::{FileEvent, FileEventKind, FileOpHook, collect_workspace_files};
use crate::monitor::{MonitoredResource, ResourceCategory, ResourceMetrics};
use crate::text_diff::{contains_ci_ascii, truncate_chars};
use bib::BibIndex;
use eframe::egui;
use latex_index::{LatexWorkspaceIndex, MacroDef, SymbolKind, SymbolLocation};
use std::borrow::Cow;
use std::collections::HashSet;
use std::fs;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

pub enum AutocompleteContext {
    Macro(String),
    Citation(String),
    File(String),
    Label(String),
    None,
}

/// Structured detail payload rendered in the right-hand popout pane for the active row.
#[derive(Clone, Debug)]
pub enum CompletionDetail {
    Bib {
        title: Option<String>,
        year: Option<String>,
        abstract_text: Option<String>,
        note: Option<String>,
    },
    Label {
        caption: Option<String>,
        refs: usize,
        location: String,
    },
    Macro {
        body: String,
        usages: usize,
        location: String,
    },
    File {
        path: String,
    },
}

/// Single completion row shown inside [`CompletionMenuState`].
#[derive(Clone, Debug)]
pub struct CompletionItem {
    pub display: String,
    pub insert: String,
    pub kind: &'static str,
    /// Structured metadata rendered in the right-hand detail card when this row is selected.
    pub detail: Option<CompletionDetail>,
    /// Definition target jumped to when pressing `Ctrl+Enter` on the highlighted row.
    pub go_to_def: Option<SymbolLocation>,
}

/// Active autocomplete dropdown state with scroll-tracking for keyboard navigation.
#[derive(Clone, Debug)]
pub struct CompletionMenuState {
    pub owner_editor_id: Option<egui::Id>,
    pub prefix: String,
    pub items: Vec<CompletionItem>,
    pub selected_idx: usize,
    pub start_char: usize,
    pub end_char: usize,
    pub scroll_to_selected: bool,
}

/// Pre-lowercased symbol key stored in [`WorkspaceIntelState`] for zero-allocation filtering.
#[derive(Clone, Debug)]
pub struct CachedKey {
    pub raw: String,
    pub lower: String,
}

impl CachedKey {
    fn new(raw: String) -> Self {
        let lower = raw.to_lowercase();
        Self { raw, lower }
    }
}

fn build_cached_keys<'a>(keys: impl Iterator<Item = &'a String>) -> Vec<CachedKey> {
    let mut out: Vec<CachedKey> = keys.cloned().map(CachedKey::new).collect();
    out.sort_by(|a, b| a.lower.cmp(&b.lower));
    out
}

/// Pre-lowercased workspace relative path stored in [`WorkspaceIntelState`] for fast `\input`/`\includegraphics` ranking.
#[derive(Clone, Debug)]
pub struct CachedWorkspaceFile {
    pub rel_path: String,
    pub lower_path: String,
    pub lower_name: String,
}

impl CachedWorkspaceFile {
    fn new(rel_path: String) -> Self {
        let lower_path = rel_path.to_lowercase();
        let lower_name = Path::new(&rel_path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        Self {
            rel_path,
            lower_path,
            lower_name,
        }
    }
}

struct WorkspaceScanResult {
    generation: u64,
    bib_index: BibIndex,
    latex_index: LatexWorkspaceIndex,
    bib_keys: Vec<CachedKey>,
    label_keys: Vec<CachedKey>,
    workspace_files: Vec<CachedWorkspaceFile>,
}

/// Background-hydrated workspace index triggered via [`FileOpHook`] (startup, save, create/delete, build).
#[derive(Default)]
pub struct WorkspaceIntelState {
    pub bib_index: BibIndex,
    pub latex_index: LatexWorkspaceIndex,
    pub bib_keys: Vec<CachedKey>,
    pub label_keys: Vec<CachedKey>,
    pub workspace_files: Vec<CachedWorkspaceFile>,
    pub hydrated: bool,
    pub just_hydrated: bool,
    scan_generation: u64,
    rx_scan: Option<Receiver<WorkspaceScanResult>>,
    pub workspace_scan_needed: bool,
    pub auto_scan: auto_scan::AutoAutocompleteState,
}

impl WorkspaceIntelState {
    /// Creates a new state scheduled for non-blocking background workspace hydration.
    pub fn new() -> Self {
        Self {
            workspace_scan_needed: true,
            ..Self::default()
        }
    }

    /// Schedules a non-blocking full workspace `.bib`/`.tex`/file scan on a worker thread.
    pub fn request_workspace_scan(&mut self) {
        self.workspace_scan_needed = true;
    }

    /// Spawns the background scanner thread without blocking the UI thread.
    pub fn start_background_scan(
        &mut self,
        ctx: &egui::Context,
        working_dir: PathBuf,
        bib_dir: String,
    ) {
        self.workspace_scan_needed = false;
        self.scan_generation = self.scan_generation.saturating_add(1);
        let gen_id = self.scan_generation;
        let seeded_macros: HashSet<String> = self
            .auto_scan
            .by_trigger
            .keys()
            .filter_map(|k| k.strip_prefix('\\'))
            .map(str::to_owned)
            .collect();
        let prev_snapshot =
            (!self.latex_index.file_statuses.is_empty()).then(|| self.latex_index.scan_snapshot());
        let (tx, rx) = channel();
        self.rx_scan = Some(rx);
        let ctx_clone = ctx.clone();

        thread::spawn(move || {
            let bib_index = BibIndex::scan_workspace(&working_dir, &bib_dir);
            let (latex_index, _stats) = LatexWorkspaceIndex::scan_workspace_incremental(
                &working_dir,
                &seeded_macros,
                prev_snapshot.as_ref(),
            );

            let bib_keys = build_cached_keys(bib_index.entries.keys());
            let label_keys = build_cached_keys(latex_index.labels.keys());

            let workspace_files: Vec<CachedWorkspaceFile> = get_file_suggestions(&working_dir, "")
                .into_iter()
                .map(CachedWorkspaceFile::new)
                .collect();

            let _ = tx.send(WorkspaceScanResult {
                generation: gen_id,
                bib_index,
                latex_index,
                bib_keys,
                label_keys,
                workspace_files,
            });
            ctx_clone.request_repaint();
        });
    }

    /// Incrementally handles a saved file with a single disk read (or reuses `in_memory_text`),
    /// updating both `auto_scan` and `latex_index` together.
    ///
    /// - `.tex`/`.sty`/`.cls`: parses once, updates `auto_scan` if inside `scan_dirs`, reindexes
    ///   only `path` in `latex_index`, and schedules a background scan only if macro definitions
    ///   changed (or the file could not be read).
    /// - `.bib`: schedules a background workspace scan.
    /// - Any other extension: no-op.
    pub fn handle_saved_file(
        &mut self,
        working_dir: &Path,
        scan_dirs: &[String],
        path: &Path,
        in_memory_text: Option<&str>,
    ) {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return;
        };
        if ext.eq_ignore_ascii_case("bib") {
            self.request_workspace_scan();
            return;
        }
        let is_latex = ext.eq_ignore_ascii_case("tex")
            || ext.eq_ignore_ascii_case("sty")
            || ext.eq_ignore_ascii_case("cls");
        if !is_latex {
            return;
        }
        let owned_text;
        let text = match in_memory_text {
            Some(t) => t,
            None => match fs::read_to_string(path) {
                Ok(c) => {
                    owned_text = c;
                    &owned_text
                }
                Err(_) => {
                    self.request_workspace_scan();
                    return;
                }
            },
        };
        self.auto_scan
            .update_saved_file_text(working_dir, scan_dirs, path, text);
        if !self.hydrated {
            self.request_workspace_scan();
            return;
        }
        // Ignore saves outside the active indexed workspace to avoid polluting `per_file`.
        let canon_wd = fs::canonicalize(working_dir).ok();
        let in_ws = path.starts_with(working_dir)
            || canon_wd
                .as_deref()
                .zip(fs::canonicalize(path).ok())
                .is_some_and(|(wd, p)| p.starts_with(wd));
        if !in_ws {
            return;
        }
        let target_key = if self.latex_index.per_file.contains_key(path) {
            path.to_path_buf()
        } else {
            let rel_match = crate::fileops::workspace::relative_workspace_path(working_dir, path);
            let joined_rel = working_dir.join(&rel_match);
            if self.latex_index.per_file.contains_key(&rel_match) {
                rel_match
            } else if self.latex_index.per_file.contains_key(&joined_rel) {
                joined_rel
            } else {
                fs::canonicalize(path)
                    .ok()
                    .filter(|c| self.latex_index.per_file.contains_key(c))
                    .unwrap_or_else(|| path.to_path_buf())
            }
        };
        let macros_changed = self.latex_index.reindex_single_file(&target_key, text);
        if macros_changed {
            self.request_workspace_scan();
        } else if !self.workspace_scan_needed {
            self.label_keys = build_cached_keys(self.latex_index.labels.keys());
        }
    }

    /// Clears stale workspace index state when switching workspaces while scheduling a fresh scan.
    pub fn reset_for_workspace_change(&mut self) {
        self.clear_resource();
        self.request_workspace_scan();
    }

    /// Polls background workspace scan completion without running regex work on the UI thread.
    pub fn poll_and_update(&mut self, ctx: &egui::Context, working_dir: &Path, bib_dir: &str) {
        if self.workspace_scan_needed {
            self.start_background_scan(ctx, working_dir.to_path_buf(), bib_dir.to_string());
        }

        if let Some(rx) = &self.rx_scan {
            let mut latest: Option<WorkspaceScanResult> = None;
            let mut disconnected = false;
            loop {
                match rx.try_recv() {
                    Ok(res) => {
                        if res.generation == self.scan_generation {
                            latest = Some(res);
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if let Some(res) = latest {
                self.rx_scan = None;
                self.bib_index = res.bib_index;
                self.latex_index = res.latex_index;
                self.bib_keys = res.bib_keys;
                self.label_keys = res.label_keys;
                self.workspace_files = res.workspace_files;
                self.hydrated = true;
                self.just_hydrated = true;
            } else if disconnected {
                self.rx_scan = None;
            }
        }
    }
}

impl FileOpHook for WorkspaceIntelState {
    fn on_file_event(&mut self, event: &FileEvent<'_>) {
        match event.kind {
            FileEventKind::Saved => {
                if let Some(path) = event.path {
                    self.handle_saved_file(event.working_dir, &[], path, None);
                }
            }
            FileEventKind::WorkspaceChanged => self.reset_for_workspace_change(),
            _ => self.request_workspace_scan(),
        }
    }
}

impl MonitoredResource for WorkspaceIntelState {
    fn resource_name(&self) -> &str {
        "Workspace Symbol Index"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Autocomplete
    }

    fn metrics(&self) -> ResourceMetrics {
        let token_count: usize = self
            .latex_index
            .per_file
            .values()
            .map(|d| d.tokens.len())
            .sum();
        let bytes = self.bib_index.entries.len() * (size_of::<bib::BibEntry>() + 96)
            + self.latex_index.labels.len() * (size_of::<latex_index::LabelDef>() + 48)
            + token_count * size_of::<latex_index::TokenSpan>()
            + self.auto_scan.approx_bytes()
            + self
                .workspace_files
                .iter()
                .map(|f| size_of::<CachedWorkspaceFile>() + f.rel_path.len() * 3)
                .sum::<usize>();
        ResourceMetrics {
            item_count: self.latex_index.labels.len()
                + self.latex_index.macros.len()
                + self.auto_scan.by_trigger.len()
                + self.bib_index.entries.len(),
            item_label: "symbols",
            bytes,
            detail: Some(format!("{} files", self.latex_index.per_file.len())),
        }
    }

    fn clear_resource(&mut self) {
        self.bib_index = BibIndex::default();
        self.latex_index = LatexWorkspaceIndex::default();
        self.bib_keys.clear();
        self.label_keys.clear();
        self.workspace_files.clear();
        self.hydrated = false;
        self.just_hydrated = false;
        self.workspace_scan_needed = false;
        self.rx_scan = None;
        self.scan_generation = self.scan_generation.saturating_add(1);
    }
}

pub fn get_file_suggestions(workspace: &Path, prefix: &str) -> Vec<String> {
    let mut suggestions = Vec::new();
    let search_term = prefix.to_lowercase();
    let ascii_term = search_term.is_ascii();

    for path in collect_workspace_files(workspace, None, &["build", "out"]) {
        if let Ok(rel_path) = path.strip_prefix(workspace) {
            let rel_path_str = rel_path.to_string_lossy().replace('\\', "/");
            let matched = if ascii_term {
                contains_ci_ascii(&rel_path_str, &search_term)
            } else {
                rel_path_str.to_lowercase().contains(&search_term)
            };
            if matched {
                suggestions.push(rel_path_str);
            }
        }
    }

    suggestions.sort();
    suggestions.dedup();
    suggestions
}

pub fn detect_context(text_up_to_cursor: &str) -> AutocompleteContext {
    // Only inspect the active line so `{`, `\`, and `@` never scan back to byte 0.
    let current_line = text_up_to_cursor
        .rsplit_once('\n')
        .map_or(text_up_to_cursor, |(_, line)| line);

    if let Some(last_open_brace) = current_line.rfind('{') {
        let slice_after_brace = &current_line[last_open_brace + 1..];

        if !slice_after_brace.contains('}') {
            let mut cmd_search_area = current_line[..last_open_brace].trim_end();

            if cmd_search_area.ends_with(']')
                && let Some(bracket_start) = cmd_search_area.rfind('[')
                && !cmd_search_area[bracket_start..].contains('{')
            {
                cmd_search_area = cmd_search_area[..bracket_start].trim_end();
            }

            let extract_term = |raw: &str| -> String {
                let trimmed = raw.trim_start();
                match trimmed.rfind(',') {
                    Some(last_comma) => trimmed[last_comma + 1..].trim_start().to_string(),
                    None => trimmed.to_string(),
                }
            };

            if cmd_search_area.ends_with("\\cite")
                || cmd_search_area.ends_with("\\citep")
                || cmd_search_area.ends_with("\\citet")
                || cmd_search_area.ends_with("\\citealt")
                || cmd_search_area.ends_with("\\citealp")
                || cmd_search_area.ends_with("\\citeauthor")
                || cmd_search_area.ends_with("\\citeyear")
                || cmd_search_area.ends_with("\\footcite")
                || cmd_search_area.ends_with("\\textcite")
                || cmd_search_area.ends_with("\\parencite")
                || cmd_search_area.ends_with("\\nocite")
            {
                return AutocompleteContext::Citation(extract_term(slice_after_brace));
            } else if cmd_search_area.ends_with("\\ref")
                || cmd_search_area.ends_with("\\eqref")
                || cmd_search_area.ends_with("\\cref")
                || cmd_search_area.ends_with("\\Cref")
                || cmd_search_area.ends_with("\\autoref")
                || cmd_search_area.ends_with("\\nameref")
                || cmd_search_area.ends_with("\\label")
            {
                return AutocompleteContext::Label(extract_term(slice_after_brace));
            } else if cmd_search_area.ends_with("\\includegraphics")
                || cmd_search_area.ends_with("\\input")
                || cmd_search_area.ends_with("\\include")
                || cmd_search_area.ends_with("\\bibliographystyle")
                || cmd_search_area.ends_with("\\bibliography")
            {
                return AutocompleteContext::File(slice_after_brace.trim_start().to_string());
            }
        }
    }

    let slash_idx = current_line.rfind('\\');
    let at_idx = current_line.rfind('@');
    let idx = match (slash_idx, at_idx) {
        (Some(s), Some(a)) => s.max(a),
        (Some(s), None) => s,
        (None, Some(a)) => a,
        (None, None) => return AutocompleteContext::None,
    };

    let slice = &current_line[idx..];
    if !slice.contains(|c: char| c.is_whitespace() || c == '{' || c == '}') {
        return AutocompleteContext::Macro(slice.to_string());
    }

    AutocompleteContext::None
}

fn format_rel_location(working_dir: &Path, file: &Path, line: u32) -> String {
    let rel = relative_workspace_path(working_dir, file);
    format!("{}:{}", rel.to_string_lossy().replace('\\', "/"), line)
}

/// Filters, ranks, dedups, and truncates pre-lowercased keys to the top 12 BEFORE building
/// expensive `CompletionDetail` / `SymbolLocation` payloads.
fn top_matching_keys<'a>(keys: &'a [CachedKey], search_term: &str) -> Vec<&'a CachedKey> {
    let mut ranked: Vec<&'a CachedKey> = keys
        .iter()
        .filter(|k| k.lower.contains(search_term))
        .collect();
    ranked.sort_by(|a, b| {
        let a_starts = a.lower.starts_with(search_term);
        let b_starts = b.lower.starts_with(search_term);
        b_starts.cmp(&a_starts).then_with(|| a.lower.cmp(&b.lower))
    });
    ranked.dedup_by(|a, b| a.raw == b.raw);
    ranked.truncate(12);
    ranked
}

enum MacroSource<'a> {
    Config(&'a AutocompleteEntry),
    Auto(&'a auto_scan::AutoMacroEntry),
    Workspace(&'a str, &'a MacroDef),
}

impl MacroSource<'_> {
    fn priority(&self) -> u8 {
        match self {
            Self::Config(_) => 0,
            Self::Auto(_) => 1,
            Self::Workspace(_, _) => 2,
        }
    }
}

struct MacroCandidate<'a> {
    display: Cow<'a, str>,
    lower_name: String,
    source: MacroSource<'a>,
}

impl CCslipsApp {
    /// Jumps editor focus and cursor to `loc`, saving the current position on `tag_stack` for `Ctrl+T`.
    pub fn jump_to_symbol_location(&mut self, loc: &SymbolLocation, ctx: &egui::Context) {
        let prev = self
            .current_file
            .clone()
            .map(|file| crate::shortcuts::vim_tags::TagLocation {
                file,
                char_idx: self.editor.cursor_range().1,
            });
        if !self.open_file(loc.file.clone(), true) {
            return;
        }
        if let Some(prev_loc) = prev {
            self.tag_stack.push(prev_loc);
        }
        let char_idx = if loc.char_start > 0 {
            loc.char_start
        } else {
            self.line_col_to_char_index(loc.line.saturating_sub(1) as usize, 0)
        };
        self.jump_request = Some((char_idx, char_idx));
        ctx.memory_mut(|m| m.request_focus(egui::Id::new("latex_editor")));
    }

    /// Resolves definition location for `(kind, key)` (`\cite` -> `.bib`, `\ref` -> `\label`, etc.).
    pub fn resolve_definition(
        &self,
        kind: SymbolKind,
        key: &str,
        source_file: Option<&Path>,
    ) -> Option<SymbolLocation> {
        let working_dir = Path::new(&self.config.build.working_directory);
        match kind {
            SymbolKind::Citation => {
                self.workspace_intel
                    .bib_index
                    .get_entry(key)
                    .map(|e| SymbolLocation {
                        file: e.file.clone(),
                        line: e.line,
                        char_start: 0,
                        preview: e.short_preview(),
                    })
            }
            SymbolKind::Label => {
                self.workspace_intel
                    .latex_index
                    .labels
                    .get(key)
                    .map(|l| SymbolLocation {
                        file: l.file.clone(),
                        line: l.line,
                        char_start: l.char_start,
                        preview: l.caption.clone().unwrap_or_else(|| key.to_string()),
                    })
            }
            SymbolKind::Macro => {
                self.workspace_intel
                    .latex_index
                    .macros
                    .get(key)
                    .map(|m| SymbolLocation {
                        file: m.file.clone(),
                        line: m.line,
                        char_start: m.char_start,
                        preview: m.body.clone(),
                    })
            }
            SymbolKind::Acronym => {
                self.workspace_intel
                    .latex_index
                    .acronyms
                    .get(key)
                    .map(|a| SymbolLocation {
                        file: a.file.clone(),
                        line: a.line,
                        char_start: 0,
                        preview: format!("{} ({})", a.short, a.long),
                    })
            }
            SymbolKind::InputFile => latex_index::resolve_asset_path(
                working_dir,
                source_file.unwrap_or(working_dir),
                key,
                &["tex"],
            )
            .map(|p| SymbolLocation {
                file: p,
                line: 1,
                char_start: 0,
                preview: key.to_string(),
            }),
            SymbolKind::Image => None,
        }
    }

    pub(crate) fn editor_for(
        &self,
        general_tab_idx: Option<usize>,
    ) -> Option<&crate::editor::VirtualCodeEditor> {
        match general_tab_idx {
            None => Some(&self.editor),
            Some(idx) => match self.general_panel.tabs.get(idx) {
                Some(crate::ui::panels::general::GeneralTabItem::Editor(p)) => Some(&p.editor),
                _ => None,
            },
        }
    }

    pub(crate) fn editor_mut_for(
        &mut self,
        general_tab_idx: Option<usize>,
    ) -> Option<&mut crate::editor::VirtualCodeEditor> {
        match general_tab_idx {
            None => Some(&mut self.editor),
            Some(idx) => match self.general_panel.tabs.get_mut(idx) {
                Some(crate::ui::panels::general::GeneralTabItem::Editor(p)) => Some(&mut p.editor),
                _ => None,
            },
        }
    }

    pub(crate) fn file_for(&self, general_tab_idx: Option<usize>) -> Option<&Path> {
        match general_tab_idx {
            None => self.current_file.as_deref(),
            Some(idx) => match self.general_panel.tabs.get(idx) {
                Some(crate::ui::panels::general::GeneralTabItem::Editor(p)) => p.file.as_deref(),
                _ => None,
            },
        }
    }

    pub(crate) fn set_pending_jump_for(
        &mut self,
        general_tab_idx: Option<usize>,
        jump: (usize, usize),
    ) {
        match general_tab_idx {
            None => self.jump_request = Some(jump),
            Some(idx) => {
                if let Some(crate::ui::panels::general::GeneralTabItem::Editor(p)) =
                    self.general_panel.tabs.get_mut(idx)
                {
                    p.pending_jump = Some(jump);
                }
            }
        }
    }

    /// Handles keyboard navigation (`Up`/`Down`/`Tab`/`Enter`/`Ctrl+Enter`/`Esc`) on completions.
    pub fn intercept_autocomplete_navigation(
        &mut self,
        ui: &mut egui::Ui,
        editor_id: egui::Id,
    ) -> (bool, Option<(usize, usize)>) {
        self.intercept_autocomplete_navigation_on(ui, editor_id, None)
    }

    /// Pane-aware keyboard navigation handler for Central (`None`) or General (`Some(tab_idx)`).
    pub fn intercept_autocomplete_navigation_on(
        &mut self,
        ui: &mut egui::Ui,
        editor_id: egui::Id,
        general_tab_idx: Option<usize>,
    ) -> (bool, Option<(usize, usize)>) {
        let mut autocomplete_handled = false;
        let mut local_jump_request = None;

        if !ui.ctx().memory(|m| m.has_focus(editor_id)) {
            return (false, None);
        }

        let no_alt_shift = ui.input(|i| !i.modifiers.alt && !i.modifiers.shift);
        if let Some(mut menu) = self.active_menu.clone() {
            if menu.owner_editor_id.is_some() && menu.owner_editor_id != Some(editor_id) {
                return (false, None);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)) {
                if let Some(item) = menu.items.get(menu.selected_idx)
                    && let Some(loc) = item.go_to_def.clone()
                {
                    self.active_menu = None;
                    self.dismissed_prefix = None;
                    self.jump_to_symbol_location(&loc, ui.ctx());
                    return (true, None);
                }
            } else if no_alt_shift
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown))
            {
                menu.selected_idx = (menu.selected_idx + 1) % menu.items.len();
                menu.scroll_to_selected = true;
                self.active_menu = Some(menu);
                autocomplete_handled = true;
            } else if no_alt_shift
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
            {
                menu.selected_idx = if menu.selected_idx == 0 {
                    menu.items.len() - 1
                } else {
                    menu.selected_idx - 1
                };
                menu.scroll_to_selected = true;
                self.active_menu = Some(menu);
                autocomplete_handled = true;
            } else if no_alt_shift
                && (ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
                    || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)))
            {
                let item_insert = menu.items[menu.selected_idx].insert.clone();
                let start_char = menu.start_char;
                let end_char = menu.end_char;
                self.active_menu = None;
                local_jump_request = Some(self.apply_completion_item_on(
                    &item_insert,
                    start_char,
                    end_char,
                    general_tab_idx,
                ));
                autocomplete_handled = true;
            } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                self.dismissed_prefix = Some(menu.prefix);
                self.active_menu = None;
                autocomplete_handled = true;
                ui.ctx().memory_mut(|mem| mem.request_focus(editor_id));
            }
        }
        (autocomplete_handled, local_jump_request)
    }

    fn apply_completion_item_on(
        &mut self,
        insert_raw: &str,
        start_char: usize,
        end_char: usize,
        general_tab_idx: Option<usize>,
    ) -> (usize, usize) {
        let mut insert_str = insert_raw.to_string();
        let cursor_offset_chars = if let Some(idx) = insert_str.find("$CURSOR$") {
            let suffix_chars = insert_str[idx + "$CURSOR$".len()..].chars().count();
            insert_str = insert_str.replace("$CURSOR$", "");
            suffix_chars
        } else {
            0
        };

        let inserted_chars = insert_str.chars().count();
        if let Some(editor) = self.editor_mut_for(general_tab_idx) {
            let replace_end = if insert_raw.contains("$CURSOR$") {
                end_char
            } else {
                editor.token_end_from(end_char).max(end_char)
            };
            editor.replace_char_range(start_char, replace_end, &insert_str, true);
        }
        let new_char_pos = start_char + inserted_chars.saturating_sub(cursor_offset_chars);

        self.active_menu = None;
        self.dismissed_prefix = None;
        (new_char_pos, new_char_pos)
    }

    pub fn update_autocomplete_state_on(
        &mut self,
        output: &VirtualEditorOutput,
        autocomplete_handled: bool,
        editor_id: egui::Id,
        general_tab_idx: Option<usize>,
    ) {
        let just_hydrated = std::mem::take(&mut self.workspace_intel.just_hydrated);

        let owns_menu = self
            .active_menu
            .as_ref()
            .is_some_and(|m| m.owner_editor_id == Some(editor_id));

        if let Some((anchor, head)) = output.cursor_range
            && anchor != head
            && owns_menu
        {
            self.active_menu = None;
        }

        if !output.has_focus {
            if owns_menu {
                self.active_menu = None;
            }
            return;
        }

        let evaluate_autocomplete = owns_menu || output.changed || just_hydrated;
        if !evaluate_autocomplete || autocomplete_handled {
            return;
        }

        let Some((anchor, head)) = output.cursor_range else {
            return;
        };
        if anchor != head {
            return;
        }

        let Some((_, line_prefix)) = self
            .editor_for(general_tab_idx)
            .map(|ed| ed.current_line_prefix(head))
        else {
            return;
        };
        let context = detect_context(&line_prefix);

        let current_prefix = match &context {
            AutocompleteContext::Macro(p)
            | AutocompleteContext::Citation(p)
            | AutocompleteContext::Label(p)
            | AutocompleteContext::File(p) => p.as_str(),
            AutocompleteContext::None => "",
        };

        if !just_hydrated
            && owns_menu
            && let Some(menu) = &self.active_menu
            && menu.prefix == current_prefix
            && menu.end_char == head
        {
            return;
        }

        match context {
            AutocompleteContext::Citation(prefix) => {
                if !self.workspace_intel.hydrated {
                    self.active_menu = None;
                    return;
                }
                let search_term = prefix.to_lowercase();
                let top = top_matching_keys(&self.workspace_intel.bib_keys, &search_term);
                let items: Vec<CompletionItem> = top
                    .into_iter()
                    .map(|k| {
                        let entry = self.workspace_intel.bib_index.entries.get(&k.raw);
                        CompletionItem {
                            detail: entry.map(|e| CompletionDetail::Bib {
                                title: e.title.clone(),
                                year: e.year.clone(),
                                abstract_text: e.abstract_text.as_deref().and_then(|d| {
                                    let trimmed = d.trim();
                                    (!trimmed.is_empty()).then(|| truncate_chars(trimmed, 260))
                                }),
                                note: e.note.as_deref().and_then(|n| {
                                    let trimmed = n.trim();
                                    (!trimmed.is_empty()).then(|| truncate_chars(trimmed, 180))
                                }),
                            }),
                            go_to_def: entry.map(|e| SymbolLocation {
                                file: e.file.clone(),
                                line: e.line,
                                char_start: 0,
                                preview: e.short_preview(),
                            }),
                            display: k.raw.clone(),
                            insert: k.raw.clone(),
                            kind: "bib",
                        }
                    })
                    .collect();
                self.set_completion_menu(prefix, items, head);
            }
            AutocompleteContext::Label(prefix) => {
                if !self.workspace_intel.hydrated {
                    self.active_menu = None;
                    return;
                }
                let search_term = prefix.to_lowercase();
                let top = top_matching_keys(&self.workspace_intel.label_keys, &search_term);
                let working_dir = Path::new(&self.config.build.working_directory);
                let items: Vec<CompletionItem> = top
                    .into_iter()
                    .map(|k| {
                        let label_def = self.workspace_intel.latex_index.labels.get(&k.raw);
                        let refs = self
                            .workspace_intel
                            .latex_index
                            .ref_count(SymbolKind::Label, &k.raw);
                        let detail = label_def.map(|d| CompletionDetail::Label {
                            caption: d.caption.clone(),
                            refs,
                            location: format_rel_location(working_dir, &d.file, d.line),
                        });
                        CompletionItem {
                            detail,
                            go_to_def: label_def.map(|l| SymbolLocation {
                                file: l.file.clone(),
                                line: l.line,
                                char_start: l.char_start,
                                preview: k.raw.clone(),
                            }),
                            display: k.raw.clone(),
                            insert: k.raw.clone(),
                            kind: "label",
                        }
                    })
                    .collect();
                self.set_completion_menu(prefix, items, head);
            }
            AutocompleteContext::File(prefix) => {
                if !self.workspace_intel.hydrated {
                    self.active_menu = None;
                    return;
                }
                let search_term = prefix.to_lowercase();
                let mut candidates: Vec<&CachedWorkspaceFile> = self
                    .workspace_intel
                    .workspace_files
                    .iter()
                    .filter(|f| f.lower_path.contains(&search_term))
                    .collect();

                candidates.sort_by(|a, b| {
                    let a_starts = a.lower_name.starts_with(&search_term);
                    let b_starts = b.lower_name.starts_with(&search_term);
                    let a_contains = a.lower_name.contains(&search_term);
                    let b_contains = b.lower_name.contains(&search_term);

                    b_starts
                        .cmp(&a_starts)
                        .then_with(|| b_contains.cmp(&a_contains))
                        .then_with(|| a.lower_path.cmp(&b.lower_path))
                });
                candidates.dedup_by(|a, b| a.rel_path == b.rel_path);
                candidates.truncate(12);

                let working_dir = Path::new(&self.config.build.working_directory);
                let items: Vec<CompletionItem> = candidates
                    .into_iter()
                    .map(|f| {
                        let full = working_dir.join(&f.rel_path);
                        CompletionItem {
                            detail: Some(CompletionDetail::File {
                                path: f.rel_path.clone(),
                            }),
                            go_to_def: full.is_file().then(|| SymbolLocation {
                                file: full,
                                line: 1,
                                char_start: 0,
                                preview: f.rel_path.clone(),
                            }),
                            display: f.rel_path.clone(),
                            insert: f.rel_path.clone(),
                            kind: "file",
                        }
                    })
                    .collect();
                self.set_completion_menu(prefix, items, head);
            }
            AutocompleteContext::Macro(prefix) => {
                if self.dismissed_prefix.as_ref() != Some(&prefix) {
                    let is_at_trigger = prefix.starts_with('@');
                    let search_term = prefix.trim_start_matches(['\\', '@']).to_lowercase();
                    let ascii_term = search_term.is_ascii();

                    let mut candidates: Vec<MacroCandidate<'_>> = self
                        .config
                        .editor
                        .autocomplete_cmds
                        .iter()
                        .filter_map(|c| {
                            let c_is_at = c.trigger.starts_with('@');
                            if is_at_trigger != c_is_at {
                                return None;
                            }
                            let trimmed = c.trigger.trim_start_matches(['\\', '@']);
                            if ascii_term && !contains_ci_ascii(trimmed, &search_term) {
                                return None;
                            }
                            let c_name = trimmed.to_lowercase();
                            c_name.contains(&search_term).then(|| MacroCandidate {
                                display: Cow::Borrowed(&c.trigger),
                                lower_name: c_name,
                                source: MacroSource::Config(c),
                            })
                        })
                        .collect();

                    if !is_at_trigger {
                        for &idx in self.workspace_intel.auto_scan.by_trigger.values() {
                            let entry = &self.workspace_intel.auto_scan.entries[idx];
                            let trimmed = entry.trigger.trim_start_matches('\\');
                            if ascii_term && !contains_ci_ascii(trimmed, &search_term) {
                                continue;
                            }
                            let lower_name = trimmed.to_lowercase();
                            if lower_name.contains(&search_term) {
                                candidates.push(MacroCandidate {
                                    display: Cow::Borrowed(&entry.trigger),
                                    lower_name,
                                    source: MacroSource::Auto(entry),
                                });
                            }
                        }
                        for (name, m) in &self.workspace_intel.latex_index.macros {
                            if ascii_term && !contains_ci_ascii(name, &search_term) {
                                continue;
                            }
                            let lower_name = name.to_lowercase();
                            if lower_name.contains(&search_term) {
                                candidates.push(MacroCandidate {
                                    display: Cow::Owned(format!("\\{}", name)),
                                    lower_name,
                                    source: MacroSource::Workspace(name.as_str(), m),
                                });
                            }
                        }
                    }

                    candidates.sort_by(|a, b| {
                        let a_starts = a.lower_name.starts_with(&search_term);
                        let b_starts = b.lower_name.starts_with(&search_term);
                        b_starts
                            .cmp(&a_starts)
                            .then_with(|| a.lower_name.cmp(&b.lower_name))
                            .then_with(|| a.display.cmp(&b.display))
                            .then_with(|| a.source.priority().cmp(&b.source.priority()))
                    });
                    candidates.dedup_by(|a, b| a.display == b.display);
                    candidates.truncate(12);

                    let working_dir = Path::new(&self.config.build.working_directory);
                    let items: Vec<CompletionItem> = candidates
                        .into_iter()
                        .map(|cand| match cand.source {
                            MacroSource::Config(c) => CompletionItem {
                                display: c.trigger.clone(),
                                insert: c.insert.clone(),
                                kind: "macro",
                                detail: None,
                                go_to_def: None,
                            },
                            MacroSource::Auto(entry) => {
                                let name = entry.trigger.trim_start_matches('\\');
                                let live = self.workspace_intel.latex_index.macros.get(name);
                                let usages = self
                                    .workspace_intel
                                    .latex_index
                                    .ref_count(SymbolKind::Macro, name);
                                let location = live
                                    .map(|m| format_rel_location(working_dir, &m.file, m.line))
                                    .unwrap_or_else(|| entry.source_file.clone());
                                let go_to_def = live.map(|m| SymbolLocation {
                                    file: m.file.clone(),
                                    line: m.line,
                                    char_start: m.char_start,
                                    preview: entry.body.clone(),
                                });
                                CompletionItem {
                                    display: entry.trigger.clone(),
                                    insert: entry.insert.clone(),
                                    kind: "auto",
                                    detail: Some(CompletionDetail::Macro {
                                        body: entry.body.clone(),
                                        usages,
                                        location,
                                    }),
                                    go_to_def,
                                }
                            }
                            MacroSource::Workspace(name, m) => {
                                let trig = cand.display.into_owned();
                                CompletionItem {
                                    display: trig.clone(),
                                    insert: trig,
                                    kind: "macro",
                                    detail: Some(CompletionDetail::Macro {
                                        body: m.body.clone(),
                                        usages: self
                                            .workspace_intel
                                            .latex_index
                                            .ref_count(SymbolKind::Macro, name),
                                        location: format_rel_location(working_dir, &m.file, m.line),
                                    }),
                                    go_to_def: Some(SymbolLocation {
                                        file: m.file.clone(),
                                        line: m.line,
                                        char_start: m.char_start,
                                        preview: m.body.clone(),
                                    }),
                                }
                            }
                        })
                        .collect();
                    self.set_completion_menu(prefix, items, head);
                }
            }
            AutocompleteContext::None => {
                self.active_menu = None;
                self.dismissed_prefix = None;
            }
        }
        if let Some(menu) = &mut self.active_menu {
            menu.owner_editor_id = Some(editor_id);
        }
    }

    fn set_completion_menu(&mut self, prefix: String, items: Vec<CompletionItem>, end_char: usize) {
        if items.is_empty() {
            self.active_menu = None;
        } else {
            let prefix_chars = prefix.chars().count();
            self.active_menu = Some(CompletionMenuState {
                owner_editor_id: None,
                prefix,
                items,
                selected_idx: 0,
                start_char: end_char.saturating_sub(prefix_chars),
                end_char,
                scroll_to_selected: true,
            });
        }
    }

    /// Renders a two-column autocomplete popout:
    /// - Left column: scrollable compact label rows.
    /// - Right column: structured detail card for the selected item plus `Ctrl+Enter: Go to def`.
    pub fn draw_autocomplete_popup_on(
        &mut self,
        ui: &mut egui::Ui,
        output: &VirtualEditorOutput,
        editor_id: egui::Id,
        general_tab_idx: Option<usize>,
    ) {
        let Some(menu) = &mut self.active_menu else {
            return;
        };
        if menu.owner_editor_id.is_some() && menu.owner_editor_id != Some(editor_id) {
            return;
        }
        let Some(caret_pos) = output.caret_screen_pos else {
            return;
        };

        let is_dark = self.config.ui.dark_mode;
        let theme = self.config.ui.active_theme();
        let citadel = theme
            .citadel
            .as_ref()
            .map(|cfg| crate::ui::theme::ResolvedCitadel::from_config_with_mode(cfg, is_dark))
            .or_else(|| {
                Some(if is_dark {
                    crate::ui::theme::ResolvedCitadel::from_config_with_mode(
                        &crate::config::CitadelTheme::gilded_bastion(),
                        true,
                    )
                } else {
                    crate::ui::theme::ResolvedCitadel::from_config_with_mode(
                        &crate::config::CitadelTheme::alabaster_citadel(),
                        false,
                    )
                })
            });
        let bg_color = parse_hex(&theme.ui.popup_bg);
        let highlight_color = parse_hex(&theme.ui.popup_selected_text);
        let detail_size = (self.config.editor.font_size * 0.95).max(13.0);
        let selected_idx = menu.selected_idx;
        let should_scroll = menu.scroll_to_selected;
        let start_char = menu.start_char;
        let end_char = menu.end_char;

        let screen = ui.ctx().screen_rect();
        let est_list_h = 260.0;
        let below_y = caret_pos.y + output.line_height;
        let y = if below_y + est_list_h > screen.max.y && caret_pos.y - est_list_h >= screen.min.y {
            caret_pos.y - est_list_h
        } else {
            below_y.clamp(screen.min.y, (screen.max.y - 120.0).max(screen.min.y))
        };
        let x = caret_pos
            .x
            .clamp(screen.min.x, (screen.max.x - 240.0).max(screen.min.x));
        let screen_pos = egui::pos2(x, y);

        let (list_rect, _, clicked_insert, clicked_def) = render_two_panel_completion_popout(
            ui.ctx(),
            screen_pos,
            bg_color,
            highlight_color,
            detail_size,
            &menu.items,
            selected_idx,
            should_scroll,
            citadel.as_ref(),
        );
        let _ = list_rect;
        menu.scroll_to_selected = false;

        if let Some(loc) = clicked_def {
            self.active_menu = None;
            self.dismissed_prefix = None;
            self.jump_to_symbol_location(&loc, ui.ctx());
        } else if let Some(insert_raw) = clicked_insert {
            let jump =
                self.apply_completion_item_on(&insert_raw, start_char, end_char, general_tab_idx);
            self.set_pending_jump_for(general_tab_idx, jump);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_two_panel_completion_popout(
    ctx: &egui::Context,
    screen_pos: egui::Pos2,
    bg_color: egui::Color32,
    highlight_color: egui::Color32,
    detail_size: f32,
    items: &[CompletionItem],
    selected_idx: usize,
    should_scroll: bool,
    citadel: Option<&crate::ui::theme::ResolvedCitadel>,
) -> (
    egui::Rect,
    Option<egui::Rect>,
    Option<String>,
    Option<SymbolLocation>,
) {
    let mut clicked_insert: Option<String> = None;
    let mut clicked_def: Option<SymbolLocation> = None;
    let selected_item = items.get(selected_idx);
    let show_right_pane =
        selected_item.is_some_and(|it| it.detail.is_some() || it.go_to_def.is_some());

    let list_area = egui::Area::new(egui::Id::new("autocomplete_list_popup"))
        .fixed_pos(screen_pos)
        .order(egui::Order::Tooltip)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(bg_color)
                .show(ui, |ui| {
                    let bg_slot = citadel.map(|_| ui.painter().add(egui::Shape::Noop));
                    ui.set_min_width(140.0);
                    ui.set_max_width(300.0);
                    egui::ScrollArea::vertical()
                        .id_source("ac_list_scroll")
                        .max_height(260.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (i, item) in items.iter().enumerate() {
                                let is_selected = i == selected_idx;

                                // 1. Format the raw strings first.
                                // Pad to 5 chars ("label", "macro", "bib  ", "file ")
                                let prefix_marker = if is_selected { ">" } else { " " };
                                let kind_padded = format!("{} {:<5}", prefix_marker, item.kind);

                                // 2. Apply egui::RichText styling
                                let mut type_text =
                                    egui::RichText::new(kind_padded).size(12.0).monospace();
                                let mut word_text = egui::RichText::new(&item.display).size(14.0);

                                if is_selected {
                                    type_text =
                                        type_text.color(highlight_color.linear_multiply(0.7));
                                    word_text = word_text.color(highlight_color).strong();
                                } else {
                                    type_text = type_text.weak();
                                }

                                // 3. Left-Aligned Row Layout with isolated IDs.
                                let row_resp = ui
                                    .push_id(("ac_row", i), |ui| {
                                        ui.horizontal(|ui| {
                                            let r1 = ui.add(
                                                egui::Label::new(type_text)
                                                    .sense(egui::Sense::click()),
                                            );
                                            let r2 = ui.add(
                                                egui::Label::new(word_text)
                                                    .sense(egui::Sense::click()),
                                            );
                                            r1.union(r2)
                                        })
                                        .inner
                                    })
                                    .inner;

                                if is_selected && should_scroll {
                                    row_resp.scroll_to_me(Some(egui::Align::Center));
                                }
                                if row_resp.clicked() {
                                    if ui.input(|inp| inp.modifiers.command)
                                        && let Some(loc) = &item.go_to_def
                                    {
                                        clicked_def = Some(loc.clone());
                                    } else {
                                        clicked_insert = Some(item.insert.clone());
                                    }
                                }
                            }
                        });
                    if let (Some(c), Some(slot)) = (citadel, bg_slot) {
                        crate::ui::theme::popups::paint_popup_decor_slot(
                            ctx,
                            ui.painter(),
                            slot,
                            // `Area` leaves `ui.max_rect()` spanning to the screen edge; use
                            // `ui.min_rect()` so lines stay strictly inside the popup box.
                            ui.min_rect(),
                            crate::ui::theme::DecorSlot::PopupList,
                            0.55,
                            c,
                        );
                    }
                });
        });

    let list_rect = list_area.response.rect;
    let mut detail_rect = None;

    if show_right_pane && let Some(sel) = selected_item {
        let screen = ctx.screen_rect();
        let detail_w = 360.0;
        let detail_x = if list_rect.max.x + 6.0 + detail_w <= screen.max.x {
            list_rect.max.x + 6.0
        } else if list_rect.min.x - 6.0 - detail_w >= screen.min.x {
            list_rect.min.x - 6.0 - detail_w
        } else {
            (screen.max.x - detail_w).max(screen.min.x)
        };
        let detail_y = list_rect
            .min
            .y
            .clamp(screen.min.y, (screen.max.y - 140.0).max(screen.min.y));
        let detail_pos = egui::pos2(detail_x, detail_y);

        let detail_area = egui::Area::new(egui::Id::new("autocomplete_detail_popup"))
            .fixed_pos(detail_pos)
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(bg_color)
                    .show(ui, |ui| {
                        let bg_slot = citadel.map(|_| ui.painter().add(egui::Shape::Noop));
                        ui.set_min_width(280.0);
                        ui.set_max_width(360.0);
                        egui::ScrollArea::vertical()
                            .id_source("ac_detail_scroll")
                            .max_height(300.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.push_id(("ac_detail", selected_idx), |ui| {
                                    render_completion_detail_card(ui, sel, detail_size);
                                });
                            });
                        if let (Some(c), Some(slot)) = (citadel, bg_slot) {
                            crate::ui::theme::popups::paint_popup_decor_slot(
                                ctx,
                                ui.painter(),
                                slot,
                                ui.min_rect(),
                                crate::ui::theme::DecorSlot::PopupDetail,
                                0.55,
                                c,
                            );
                        }
                    });
            });
        detail_rect = Some(detail_area.response.rect);
    }

    (list_rect, detail_rect, clicked_insert, clicked_def)
}

fn render_completion_detail_card(ui: &mut egui::Ui, item: &CompletionItem, detail_size: f32) {
    let accent = egui::Color32::from_rgb(130, 185, 255);

    if let Some(detail) = &item.detail {
        match detail {
            CompletionDetail::Bib {
                title,
                year,
                abstract_text,
                note,
            } => {
                // Separate visual sections: Title, Year badge, then Abstract / Note (if present).
                if let Some(t) = title {
                    ui.add(
                        egui::Label::new(egui::RichText::new(t).size(detail_size + 1.0).strong())
                            .wrap(true),
                    );
                } else {
                    ui.strong(&item.display);
                }

                if let Some(y) = year {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.weak(egui::RichText::new("Year:").size(detail_size - 0.5));
                        ui.colored_label(
                            accent,
                            egui::RichText::new(y)
                                .size(detail_size)
                                .monospace()
                                .strong(),
                        );
                    });
                }

                if let Some(abs) = abstract_text {
                    ui.add_space(4.0);
                    ui.separator();
                    ui.weak(egui::RichText::new("Abstract").size(detail_size - 1.5));
                    ui.add(egui::Label::new(egui::RichText::new(abs).size(detail_size)).wrap(true));
                }

                if let Some(n) = note {
                    ui.add_space(4.0);
                    ui.separator();
                    ui.weak(egui::RichText::new("Note").size(detail_size - 1.5));
                    ui.add(egui::Label::new(egui::RichText::new(n).size(detail_size)).wrap(true));
                }
            }
            CompletionDetail::Label {
                caption,
                refs,
                location,
            } => {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        accent,
                        egui::RichText::new(&item.display)
                            .size(detail_size)
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.weak(format!("{} refs", refs));
                    });
                });
                if let Some(cap) = caption {
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add(egui::Label::new(egui::RichText::new(cap).size(detail_size)).wrap(true));
                }
                if !location.is_empty() {
                    ui.add_space(4.0);
                    ui.weak(egui::RichText::new(location).monospace().small());
                }
            }
            CompletionDetail::Macro {
                body,
                usages,
                location,
            } => {
                ui.weak(egui::RichText::new("Expansion").size(detail_size - 1.5));
                ui.add(
                    egui::Label::new(egui::RichText::new(body).size(detail_size).monospace())
                        .wrap(true),
                );
                ui.add_space(4.0);
                ui.weak(format!("{} • {} usages", location, usages));
            }
            CompletionDetail::File { path } => {
                ui.weak(egui::RichText::new("Workspace Path").size(detail_size - 1.5));
                ui.add(
                    egui::Label::new(egui::RichText::new(path).size(detail_size).monospace())
                        .wrap(true),
                );
            }
        }
    } else {
        ui.strong(&item.display);
    }

    // Separated shortcut footer row.
    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.weak(egui::RichText::new("Tab / Enter: Insert").small());
        if item.go_to_def.is_some() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.colored_label(
                    accent,
                    egui::RichText::new("Ctrl+Enter: Go to def")
                        .monospace()
                        .small(),
                );
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn workspace_intel_updates_active_file_incrementally() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let bib_path = tmp.path().join("refs.bib");
        let tex_path = tmp.path().join("main.tex");

        fs::write(
            &bib_path,
            "@article{doe25, author={Doe}, title={Paper}, journal={SIGOPS}, year={2025}}\n",
        )
        .unwrap();
        let tex_src =
            "\\section{Intro}\\label{sec:intro}\nSee \\cite{doe25} and \\ref{sec:intro}.\n";
        fs::write(&tex_path, tex_src).unwrap();

        let mut intel = WorkspaceIntelState {
            bib_index: BibIndex::scan_workspace(tmp.path(), "."),
            latex_index: LatexWorkspaceIndex::scan_workspace(tmp.path()),
            ..WorkspaceIntelState::default()
        };

        assert_eq!(
            intel.bib_index.entries["doe25"].year.as_deref(),
            Some("2025")
        );

        let cite_char = tex_src.find("doe25").unwrap();
        let tok = intel
            .latex_index
            .token_at_char(&tex_path, cite_char)
            .expect("cite token");
        assert_eq!(tok.kind, SymbolKind::Citation);
        assert_eq!(tok.key, "doe25");

        let updated_src = format!("{}\\ref{{sec:intro}}\n", tex_src);
        intel
            .latex_index
            .reindex_single_file(&tex_path, &updated_src);
        assert_eq!(
            intel.latex_index.ref_count(SymbolKind::Label, "sec:intro"),
            2
        );
    }

    #[test]
    fn two_panel_autocomplete_popup_renders_independent_rects_without_overlap() {
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };

        let items: Vec<CompletionItem> = (0..20)
            .map(|i| CompletionItem {
                display: format!("paper2024_{i}"),
                insert: format!("paper2024_{i}"),
                kind: "bib",
                detail: Some(CompletionDetail::Bib {
                    title: Some(format!("Paper Title {i}")),
                    year: Some("2024".to_string()),
                    abstract_text: Some("Longer abstract text for detail card.".to_string()),
                    note: None,
                }),
                go_to_def: None,
            })
            .collect();

        let mut selected = 15usize;
        let bg_color = egui::Color32::from_rgb(35, 35, 42);
        let highlight_color = egui::Color32::from_rgb(130, 185, 255);

        let mut list_rect = egui::Rect::NOTHING;
        let mut detail_rect = egui::Rect::NOTHING;

        let citadel = crate::ui::theme::ResolvedCitadel::from_config(
            &crate::config::CitadelTheme::gilded_bastion(),
        );
        for frame in 0..2 {
            let _ = ctx.run(raw.clone(), |ctx| {
                let (lr, dr, _, _) = render_two_panel_completion_popout(
                    ctx,
                    egui::pos2(100.0, 100.0),
                    bg_color,
                    highlight_color,
                    13.0,
                    &items,
                    selected,
                    frame == 0,
                    Some(&citadel),
                );
                list_rect = lr;
                detail_rect = dr.expect("detail card rect");
            });
            selected = 16;
        }

        assert!(
            list_rect.height() <= 280.0,
            "list height overflowed: {list_rect:?}"
        );
        assert!(
            detail_rect.min.x >= list_rect.max.x + 5.0,
            "panels overlapped: {list_rect:?} vs {detail_rect:?}"
        );
        assert!(
            detail_rect.height() < list_rect.height(),
            "detail should use independent compact height"
        );
    }

    #[test]
    fn detect_context_and_top_matching_keys_stay_scoped_and_bounded() {
        assert!(matches!(
            detect_context("\\section{Intro}\nPlain prose without trigger"),
            AutocompleteContext::None
        ));
        assert!(matches!(
            detect_context("First line {unclosed\nSee \\cite{smith"),
            AutocompleteContext::Citation(ref q) if q == "smith"
        ));

        let keys: Vec<CachedKey> = (0..30)
            .map(|i| CachedKey::new(format!("paper_{i:02}")))
            .collect();
        let top = top_matching_keys(&keys, "paper_");
        assert_eq!(top.len(), 12);
        assert_eq!(top[0].raw, "paper_00");
    }

    #[test]
    fn token_end_from_prevents_mid_token_suffix_duplication() {
        let mut editor = crate::editor::VirtualCodeEditor::new();
        editor.set_text(r"\cite{jimenez24:swe-bench, zhou24:web-arena}");
        let start = r"\cite{jimenez24:swe-bench, ".len();
        let mid_cursor = start + "zhou2".len();
        let replace_end = editor.token_end_from(mid_cursor);
        editor.replace_char_range(start, replace_end, "zhou24:web-arena", true);
        assert_eq!(
            editor.flat_text(),
            r"\cite{jimenez24:swe-bench, zhou24:web-arena}"
        );
    }

    #[test]
    fn saved_event_avoids_full_scan_until_macro_defs_or_bib_change() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let tex_path = tmp.path().join("main.tex");
        let bib_path = tmp.path().join("refs.bib");
        let md_path = tmp.path().join("notes.md");

        fs::write(&bib_path, "@article{a25, title={A}, year={2025}}\n").unwrap();
        fs::write(&md_path, "# Notes\n").unwrap();
        fs::write(
            &tex_path,
            "\\newcommand{\\sys}{Leaf}\n\\label{sec:a}\nUse \\sys.\n",
        )
        .unwrap();

        let latex_index = LatexWorkspaceIndex::scan_workspace(tmp.path());
        let label_keys = build_cached_keys(latex_index.labels.keys());
        let mut intel = WorkspaceIntelState {
            bib_index: BibIndex::scan_workspace(tmp.path(), "."),
            latex_index,
            label_keys,
            hydrated: true,
            workspace_scan_needed: false,
            ..WorkspaceIntelState::default()
        };

        // Non-LaTeX save is a no-op.
        intel.on_file_event(&FileEvent {
            kind: FileEventKind::Saved,
            path: Some(&md_path),
            working_dir: tmp.path(),
        });
        assert!(!intel.workspace_scan_needed);

        // Ordinary `.tex` edit updates labels and macro usages without scheduling a full scan.
        fs::write(
            &tex_path,
            "\\newcommand{\\sys}{Leaf}\n\\label{sec:a}\n\\label{sec:b}\nUse \\sys and \\sys.\n",
        )
        .unwrap();
        intel.on_file_event(&FileEvent {
            kind: FileEventKind::Saved,
            path: Some(&tex_path),
            working_dir: tmp.path(),
        });
        assert!(!intel.workspace_scan_needed);
        assert!(intel.label_keys.iter().any(|k| k.raw == "sec:b"));
        assert_eq!(intel.latex_index.ref_count(SymbolKind::Macro, "sys"), 2);

        // Macro definition change schedules a full scan so Pass 2 updates cross-file usages.
        fs::write(
            &tex_path,
            "\\newcommand{\\sys}{Leaf}\n\\newcommand{\\newmac}{N}\nUse \\sys.\n",
        )
        .unwrap();
        intel.on_file_event(&FileEvent {
            kind: FileEventKind::Saved,
            path: Some(&tex_path),
            working_dir: tmp.path(),
        });
        assert!(intel.workspace_scan_needed);

        // Saving `.bib` schedules a full scan.
        intel.workspace_scan_needed = false;
        intel.on_file_event(&FileEvent {
            kind: FileEventKind::Saved,
            path: Some(&bib_path),
            working_dir: tmp.path(),
        });
        assert!(intel.workspace_scan_needed);
    }
}
