//! Academic LaTeX intelligence: asynchronous workspace indexing, `.bib` resolution,
//! scrollable completions with selected-row detail, Go-to-Definition, and editor overlays.

pub mod bib;
pub mod editor_overlay;
pub mod latex_index;

use crate::CCslipsApp;
use crate::config::{AutocompleteEntry, parse_hex};
use crate::fileops::{
    FileEvent, FileOpHook, collect_workspace_files, list_sorted_dir_entries,
};
use crate::monitor::{MonitoredResource, ResourceCategory, ResourceMetrics};
use bib::BibIndex;
use eframe::egui;
use latex_index::{LatexWorkspaceIndex, MacroDef, SymbolKind, SymbolLocation};
use regex::Regex;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::OnceLock;
use std::thread;
use std::time::SystemTime;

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
    pub prefix: String,
    pub items: Vec<CompletionItem>,
    pub selected_idx: usize,
    pub start_byte: usize,
    pub end_byte: usize,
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
        let (tx, rx) = channel();
        self.rx_scan = Some(rx);
        let ctx_clone = ctx.clone();

        thread::spawn(move || {
            let bib_index = BibIndex::scan_workspace(&working_dir, &bib_dir);
            let latex_index = LatexWorkspaceIndex::scan_workspace(&working_dir);

            let mut bib_keys: Vec<CachedKey> = bib_index
                .entries
                .keys()
                .cloned()
                .map(CachedKey::new)
                .collect();
            bib_keys.sort_by(|a, b| a.lower.cmp(&b.lower));

            let mut label_keys: Vec<CachedKey> = latex_index
                .labels
                .keys()
                .cloned()
                .map(CachedKey::new)
                .collect();
            label_keys.sort_by(|a, b| a.lower.cmp(&b.lower));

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

    /// Polls background workspace scan completion without running regex work on the UI thread.
    pub fn poll_and_update(&mut self, ctx: &egui::Context, working_dir: &Path, bib_dir: &str) {
        if self.workspace_scan_needed {
            self.start_background_scan(ctx, working_dir.to_path_buf(), bib_dir.to_string());
        }

        if let Some(rx) = &self.rx_scan {
            let mut latest: Option<WorkspaceScanResult> = None;
            while let Ok(res) = rx.try_recv() {
                if res.generation == self.scan_generation {
                    latest = Some(res);
                }
            }
            if let Some(res) = latest {
                self.bib_index = res.bib_index;
                self.latex_index = res.latex_index;
                self.bib_keys = res.bib_keys;
                self.label_keys = res.label_keys;
                self.workspace_files = res.workspace_files;
                self.hydrated = true;
                self.just_hydrated = true;
            }
        }
    }
}

impl FileOpHook for WorkspaceIntelState {
    fn on_file_event(&mut self, _event: &FileEvent<'_>) {
        self.request_workspace_scan();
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
            + self
                .workspace_files
                .iter()
                .map(|f| size_of::<CachedWorkspaceFile>() + f.rel_path.len() * 3)
                .sum::<usize>();
        ResourceMetrics {
            item_count: self.latex_index.labels.len()
                + self.latex_index.macros.len()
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
    }
}

/// Shared mtime-invalidated cache storing extracted string tokens per workspace file path.
#[derive(Default)]
struct MtimeStringCache {
    files: HashMap<PathBuf, (SystemTime, Vec<String>)>,
}

impl MtimeStringCache {
    fn new() -> Self {
        Self::default()
    }

    fn clear(&mut self) {
        self.files.clear();
    }

    fn counts_and_bytes(&self) -> (usize, usize, usize) {
        let num_files = self.files.len();
        let mut num_items = 0usize;
        let mut bytes = 0usize;
        for (path, (_, items)) in &self.files {
            num_items += items.len();
            bytes += size_of::<PathBuf>()
                + path.as_os_str().len()
                + size_of::<SystemTime>()
                + items.iter().map(|s| size_of::<String>() + s.len()).sum::<usize>();
        }
        (num_files, num_items, bytes)
    }

    fn resource_metrics(&self, item_label: &'static str, file_suffix: &str) -> ResourceMetrics {
        let (files, item_count, bytes) = self.counts_and_bytes();
        ResourceMetrics {
            item_count,
            item_label,
            bytes,
            detail: Some(format!("{} {} files", files, file_suffix)),
        }
    }

    fn collect_sorted(
        &mut self,
        paths: Vec<PathBuf>,
        mut extract: impl FnMut(&str) -> Vec<String>,
    ) -> Vec<String> {
        let mut all_items = Vec::new();
        for path in paths {
            let modified = fs::metadata(&path)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);

            let needs_update = match self.files.get(&path) {
                Some((last_mod, _)) => *last_mod < modified,
                None => true,
            };

            if needs_update && let Ok(content) = fs::read_to_string(&path) {
                let extracted = extract(&content);
                self.files.insert(path.clone(), (modified, extracted));
            }
            if let Some((_, cached)) = self.files.get(&path) {
                all_items.extend(cached.iter().cloned());
            }
        }
        all_items.sort();
        all_items.dedup();
        all_items
    }
}

pub struct BibCache {
    cache: MtimeStringCache,
}

impl BibCache {
    pub fn new() -> Self {
        Self {
            cache: MtimeStringCache::new(),
        }
    }

    pub fn get_metrics(&self) -> (usize, usize) {
        let (num_files, num_keys, _) = self.cache.counts_and_bytes();
        (num_files, num_keys)
    }

    /// Drops all cached BibTeX keys so they are re-parsed lazily on next autocomplete.
    pub fn clear(&mut self) {
        self.cache.clear();
    }

    pub fn get_keys(&mut self, workspace: &Path, bib_dir: &str) -> Vec<String> {
        static BIB_RE: OnceLock<Regex> = OnceLock::new();
        let full_dir = workspace.join(bib_dir);
        let (_, bib_files) = list_sorted_dir_entries(&full_dir, Some("bib"), true);
        let re = BIB_RE.get_or_init(|| Regex::new(r"@(?i)[a-zA-Z]+\s*\{\s*([^,\s]+)\s*,").unwrap());
        self.cache.collect_sorted(bib_files, |content| {
            re.captures_iter(content)
                .filter_map(|cap| {
                    let full_match = cap[0].to_lowercase();
                    if full_match.starts_with("@string") || full_match.starts_with("@comment") {
                        None
                    } else {
                        Some(cap[1].to_string())
                    }
                })
                .collect()
        })
    }
}

impl FileOpHook for BibCache {
    fn on_file_event(&mut self, event: &FileEvent<'_>) {
        if event.affects_extensions(&["bib"]) {
            self.clear();
        }
    }
}

impl MonitoredResource for BibCache {
    fn resource_name(&self) -> &str {
        "BibTeX Cache"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Autocomplete
    }

    fn metrics(&self) -> ResourceMetrics {
        self.cache.resource_metrics("keys", ".bib")
    }

    fn clear_resource(&mut self) {
        self.clear();
    }
}

pub struct LabelCache {
    cache: MtimeStringCache,
}

impl LabelCache {
    pub fn new() -> Self {
        Self {
            cache: MtimeStringCache::new(),
        }
    }

    pub fn get_metrics(&self) -> (usize, usize) {
        let (num_files, num_labels, _) = self.cache.counts_and_bytes();
        (num_files, num_labels)
    }

    /// Drops all cached LaTeX `\label` entries so they are re-scanned lazily on next autocomplete.
    pub fn clear(&mut self) {
        self.cache.clear();
    }

    pub fn get_labels(&mut self, workspace: &Path) -> Vec<String> {
        static LBL_RE: OnceLock<Regex> = OnceLock::new();
        let tex_files = collect_workspace_files(workspace, Some(&["tex"]), &[]);
        let re = LBL_RE.get_or_init(|| Regex::new(r"\\label\{([^}]+)\}").unwrap());
        self.cache.collect_sorted(tex_files, |content| {
            re.captures_iter(content)
                .map(|cap| cap[1].to_string())
                .collect()
        })
    }
}

impl FileOpHook for LabelCache {
    fn on_file_event(&mut self, event: &FileEvent<'_>) {
        if event.affects_extensions(&["tex"]) {
            self.clear();
        }
    }
}

impl MonitoredResource for LabelCache {
    fn resource_name(&self) -> &str {
        "LaTeX Label Cache"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Autocomplete
    }

    fn metrics(&self) -> ResourceMetrics {
        self.cache.resource_metrics("labels", ".tex")
    }

    fn clear_resource(&mut self) {
        self.clear();
    }
}

pub fn get_file_suggestions(workspace: &Path, prefix: &str) -> Vec<String> {
    let mut suggestions = Vec::new();
    let search_term = prefix.to_lowercase();

    for path in collect_workspace_files(workspace, None, &["build", "out"]) {
        if let Ok(rel_path) = path.strip_prefix(workspace) {
            let rel_path_str = rel_path.to_string_lossy().replace('\\', "/");
            if rel_path_str.to_lowercase().contains(&search_term) {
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

/// Fast UTF-8 character index to byte index conversion (O(1) for ASCII buffers).
fn char_to_byte_index_fast(s: &str, c_idx: usize) -> usize {
    if s.is_ascii() {
        c_idx.min(s.len())
    } else {
        s.char_indices()
            .nth(c_idx)
            .map(|(i, _)| i)
            .unwrap_or(s.len())
    }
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
        b_starts
            .cmp(&a_starts)
            .then_with(|| a.lower.cmp(&b.lower))
    });
    ranked.dedup_by(|a, b| a.raw == b.raw);
    ranked.truncate(12);
    ranked
}

enum MacroSource<'a> {
    Config(&'a AutocompleteEntry),
    Workspace(&'a str, &'a MacroDef),
}

struct MacroCandidate<'a> {
    display: Cow<'a, str>,
    lower_name: String,
    source: MacroSource<'a>,
}

impl CCslipsApp {
    /// Jumps editor focus and cursor to `loc`.
    pub fn jump_to_symbol_location(&mut self, loc: &SymbolLocation, ctx: &egui::Context) {
        self.open_file(loc.file.clone(), true);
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
            SymbolKind::Citation => self.workspace_intel.bib_index.entries.get(key).map(|e| {
                SymbolLocation {
                    file: e.file.clone(),
                    line: e.line,
                    char_start: 0,
                    preview: e.short_preview(),
                }
            }),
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

    /// Resolves and opens the definition of the token under the editor cursor (`Ctrl+Enter`).
    pub fn go_to_definition_at_cursor(&mut self, ctx: &egui::Context, editor_id: egui::Id) -> bool {
        let Some(file) = self.current_file.clone() else {
            return false;
        };
        let Some(state) = egui::TextEdit::load_state(ctx, editor_id) else {
            return false;
        };
        let Some(range) = state.cursor.char_range() else {
            return false;
        };
        let char_idx = range.primary.index;
        let Some(tok) = self
            .workspace_intel
            .latex_index
            .token_at_char(&file, char_idx)
            .cloned()
        else {
            return false;
        };

        if let Some(loc) = self.resolve_definition(tok.kind, &tok.key, Some(&file)) {
            self.jump_to_symbol_location(&loc, ctx);
            return true;
        }
        false
    }

    /// Handles keyboard navigation (`Up`/`Down`/`Tab`/`Enter`/`Ctrl+Enter`/`Esc`) on completions.
    pub fn intercept_autocomplete_navigation(
        &mut self,
        ui: &mut egui::Ui,
        editor_id: egui::Id,
    ) -> (bool, Option<(usize, usize)>) {
        let mut autocomplete_handled = false;
        let mut local_jump_request = None;

        if let Some(mut menu) = self.active_menu.clone() {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)) {
                if let Some(item) = menu.items.get(menu.selected_idx)
                    && let Some(loc) = item.go_to_def.clone()
                {
                    self.active_menu = None;
                    self.dismissed_prefix = None;
                    self.jump_to_symbol_location(&loc, ui.ctx());
                    return (true, None);
                }
            } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                menu.selected_idx = (menu.selected_idx + 1) % menu.items.len();
                menu.scroll_to_selected = true;
                self.active_menu = Some(menu);
                autocomplete_handled = true;
            } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                menu.selected_idx = if menu.selected_idx == 0 {
                    menu.items.len() - 1
                } else {
                    menu.selected_idx - 1
                };
                menu.scroll_to_selected = true;
                self.active_menu = Some(menu);
                autocomplete_handled = true;
            } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
                || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
            {
                let item = &menu.items[menu.selected_idx];
                local_jump_request = Some(self.apply_completion_item(
                    &item.insert.clone(),
                    menu.start_byte,
                    menu.end_byte,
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

    fn apply_completion_item(
        &mut self,
        insert_raw: &str,
        start_byte: usize,
        end_byte: usize,
    ) -> (usize, usize) {
        let mut insert_str = insert_raw.to_string();
        let cursor_offset = if let Some(idx) = insert_str.find("$CURSOR$") {
            let offset = insert_str.len() - (idx + "$CURSOR$".len());
            insert_str = insert_str.replace("$CURSOR$", "");
            offset
        } else {
            0
        };

        self.editor_text
            .replace_range(start_byte..end_byte, &insert_str);
        let new_byte_pos = start_byte + insert_str.len() - cursor_offset;
        let new_char_pos = self.editor_text[..new_byte_pos].chars().count();

        self.active_menu = None;
        self.dismissed_prefix = None;
        (new_char_pos, new_char_pos)
    }

    pub fn update_autocomplete_state(
        &mut self,
        output: &egui::text_edit::TextEditOutput,
        autocomplete_handled: bool,
    ) {
        let just_hydrated = std::mem::take(&mut self.workspace_intel.just_hydrated);

        if let Some(cursor_range) = output.cursor_range
            && cursor_range.primary.ccursor.index != cursor_range.secondary.ccursor.index
        {
            self.active_menu = None;
        }

        let evaluate_autocomplete =
            self.active_menu.is_some() || output.response.changed() || just_hydrated;
        if !(evaluate_autocomplete && output.response.has_focus() && !autocomplete_handled) {
            return;
        }

        let Some(cursor_range) = output.cursor_range else {
            return;
        };
        if cursor_range.primary.ccursor.index != cursor_range.secondary.ccursor.index {
            return;
        }

        let c_idx = cursor_range.primary.ccursor.index;
        let byte_idx = char_to_byte_index_fast(&self.editor_text, c_idx);
        let text_up_to_cursor = &self.editor_text[..byte_idx];
        let context = detect_context(text_up_to_cursor);

        let current_prefix = match &context {
            AutocompleteContext::Macro(p)
            | AutocompleteContext::Citation(p)
            | AutocompleteContext::Label(p)
            | AutocompleteContext::File(p) => p.as_str(),
            AutocompleteContext::None => "",
        };

        if !just_hydrated
            && let Some(menu) = &self.active_menu
            && menu.prefix == current_prefix
            && menu.end_byte == byte_idx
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
                self.set_completion_menu(prefix, items, byte_idx);
            }
            AutocompleteContext::Label(prefix) => {
                if !self.workspace_intel.hydrated {
                    self.active_menu = None;
                    return;
                }
                let search_term = prefix.to_lowercase();
                let top = top_matching_keys(&self.workspace_intel.label_keys, &search_term);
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
                            location: format!("{}:{}", d.file.display(), d.line),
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
                self.set_completion_menu(prefix, items, byte_idx);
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
                self.set_completion_menu(prefix, items, byte_idx);
            }
            AutocompleteContext::Macro(prefix) => {
                if self.dismissed_prefix.as_ref() != Some(&prefix) {
                    let is_at_trigger = prefix.starts_with('@');
                    let search_term = prefix.trim_start_matches(['\\', '@']).to_lowercase();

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
                            let c_name = c.trigger.trim_start_matches(['\\', '@']).to_lowercase();
                            c_name.contains(&search_term).then(|| MacroCandidate {
                                display: Cow::Borrowed(&c.trigger),
                                lower_name: c_name,
                                source: MacroSource::Config(c),
                            })
                        })
                        .collect();

                    if !is_at_trigger {
                        for (name, m) in &self.workspace_intel.latex_index.macros {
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
                    });
                    candidates.dedup_by(|a, b| a.display == b.display);
                    candidates.truncate(12);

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
                                        location: format!("{}:{}", m.file.display(), m.line),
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
                    self.set_completion_menu(prefix, items, byte_idx);
                }
            }
            AutocompleteContext::None => {
                self.active_menu = None;
                self.dismissed_prefix = None;
            }
        }
    }

    fn set_completion_menu(&mut self, prefix: String, items: Vec<CompletionItem>, byte_idx: usize) {
        if items.is_empty() {
            self.active_menu = None;
        } else {
            let prefix_len = prefix.len();
            self.active_menu = Some(CompletionMenuState {
                prefix,
                items,
                selected_idx: 0,
                start_byte: byte_idx.saturating_sub(prefix_len),
                end_byte: byte_idx,
                scroll_to_selected: true,
            });
        }
    }

    /// Renders a two-column autocomplete popout:
    /// - Left column: scrollable compact label rows.
    /// - Right column: structured detail card for the selected item plus `Ctrl+Enter: Go to def`.
    pub fn draw_autocomplete_popup(
        &mut self,
        ui: &mut egui::Ui,
        output: &egui::text_edit::TextEditOutput,
    ) {
        let Some(menu) = &mut self.active_menu else {
            return;
        };
        let Some(cursor_range) = output.cursor_range else {
            return;
        };

        let theme = self.config.ui.active_theme();
        let bg_color = parse_hex(&theme.ui.popup_bg);
        let highlight_color = parse_hex(&theme.ui.popup_selected_text);
        let detail_size = (self.config.editor.font_size * 0.95).max(13.0);
        let selected_idx = menu.selected_idx;
        let should_scroll = menu.scroll_to_selected;
        let start_byte = menu.start_byte;
        let end_byte = menu.end_byte;

        let galley = &output.galley;
        let pos_in_galley = galley.pos_from_ccursor(cursor_range.primary.ccursor);
        let screen_pos = output.galley_pos
            + pos_in_galley.min.to_vec2()
            + egui::vec2(0.0, self.config.editor.font_size * 1.5);

        let (list_rect, _, clicked_insert, clicked_def) = render_two_panel_completion_popout(
            ui.ctx(),
            screen_pos,
            bg_color,
            highlight_color,
            detail_size,
            &menu.items,
            selected_idx,
            should_scroll,
        );
        let _ = list_rect;
        menu.scroll_to_selected = false;

        if let Some(loc) = clicked_def {
            self.active_menu = None;
            self.dismissed_prefix = None;
            self.jump_to_symbol_location(&loc, ui.ctx());
        } else if let Some(insert_raw) = clicked_insert {
            let jump = self.apply_completion_item(&insert_raw, start_byte, end_byte);
            self.jump_request = Some(jump);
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
                                let prefix_marker = if is_selected { "▶" } else { " " };
                                let kind_padded = format!("{} {:<5}", prefix_marker, item.kind);

                                // 2. Apply egui::RichText styling
                                let mut type_text = egui::RichText::new(kind_padded)
                                    .size(12.0)
                                    .monospace();
                                let mut word_text =
                                    egui::RichText::new(&item.display).size(14.0);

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
                });
        });

    let list_rect = list_area.response.rect;
    let mut detail_rect = None;

    if show_right_pane && let Some(sel) = selected_item {
        let detail_x = (list_rect.max.x + 6.0)
            .min((ctx.screen_rect().max.x - 320.0).max(0.0));
        let detail_pos = egui::pos2(detail_x, list_rect.min.y);

        let detail_area = egui::Area::new(egui::Id::new("autocomplete_detail_popup"))
            .fixed_pos(detail_pos)
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(bg_color)
                    .show(ui, |ui| {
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
                    });
            });
        detail_rect = Some(detail_area.response.rect);
    }

    (list_rect, detail_rect, clicked_insert, clicked_def)
}

fn render_completion_detail_card(
    ui: &mut egui::Ui,
    item: &CompletionItem,
    detail_size: f32,
) {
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
                        egui::Label::new(
                            egui::RichText::new(t).size(detail_size + 1.0).strong(),
                        )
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
                            egui::RichText::new(y).size(detail_size).monospace().strong(),
                        );
                    });
                }

                if let Some(abs) = abstract_text {
                    ui.add_space(4.0);
                    ui.separator();
                    ui.weak(egui::RichText::new("Abstract").size(detail_size - 1.5));
                    ui.add(
                        egui::Label::new(egui::RichText::new(abs).size(detail_size)).wrap(true),
                    );
                }

                if let Some(n) = note {
                    ui.add_space(4.0);
                    ui.separator();
                    ui.weak(egui::RichText::new("Note").size(detail_size - 1.5));
                    ui.add(
                        egui::Label::new(egui::RichText::new(n).size(detail_size)).wrap(true),
                    );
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
                        egui::RichText::new(&item.display).size(detail_size).strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.weak(format!("{} refs", refs));
                    });
                });
                if let Some(cap) = caption {
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add(
                        egui::Label::new(egui::RichText::new(cap).size(detail_size)).wrap(true),
                    );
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
                    egui::RichText::new("Ctrl+Enter: Go to def").monospace().small(),
                );
            });
        }
    });
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let tex_src = "\\section{Intro}\\label{sec:intro}\nSee \\cite{doe25} and \\ref{sec:intro}.\n";
        fs::write(&tex_path, tex_src).unwrap();

        let mut intel = WorkspaceIntelState {
            bib_index: BibIndex::scan_workspace(tmp.path(), "."),
            latex_index: LatexWorkspaceIndex::scan_workspace(tmp.path()),
            ..WorkspaceIntelState::default()
        };

        assert_eq!(intel.bib_index.entries["doe25"].year.as_deref(), Some("2025"));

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
        assert_eq!(intel.latex_index.ref_count(SymbolKind::Label, "sec:intro"), 2);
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
                );
                list_rect = lr;
                detail_rect = dr.expect("detail card rect");
            });
            selected = 16;
        }

        assert!(list_rect.height() <= 280.0, "list height overflowed: {list_rect:?}");
        assert!(detail_rect.min.x >= list_rect.max.x + 5.0, "panels overlapped: {list_rect:?} vs {detail_rect:?}");
        assert!(detail_rect.height() < list_rect.height(), "detail should use independent compact height");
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
}
