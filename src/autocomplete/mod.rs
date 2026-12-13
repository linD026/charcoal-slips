//! Academic LaTeX intelligence: asynchronous workspace indexing, `.bib`/`.aux` resolution,
//! scrollable completions with selected-row detail, Go-to-Definition, and editor overlays.

pub mod aux_log;
pub mod bib;
pub mod editor_overlay;
pub mod latex_index;

use crate::CCslipsApp;
use crate::config::parse_hex;
use crate::fileops::{
    FileEvent, FileOpHook, collect_workspace_files, list_sorted_dir_entries,
};
use crate::monitor::{MonitoredResource, ResourceCategory, ResourceMetrics};
use aux_log::AuxIndex;
use bib::BibIndex;
use eframe::egui;
use latex_index::{LatexWorkspaceIndex, SymbolKind, SymbolLocation};
use regex::Regex;
use std::cmp::Ordering;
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
        badge: Option<String>,
        page: Option<String>,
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

struct WorkspaceScanResult {
    generation: u64,
    bib_index: BibIndex,
    latex_index: LatexWorkspaceIndex,
    aux_index: AuxIndex,
    bib_keys: Vec<String>,
    label_keys: Vec<String>,
    workspace_files: Vec<String>,
}

/// Background-hydrated workspace index triggered via [`FileOpHook`] (startup, save, create/delete, build).
#[derive(Default)]
pub struct WorkspaceIntelState {
    pub bib_index: BibIndex,
    pub latex_index: LatexWorkspaceIndex,
    pub aux_index: AuxIndex,
    pub bib_keys: Vec<String>,
    pub label_keys: Vec<String>,
    pub workspace_files: Vec<String>,
    pub hydrated: bool,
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

    /// Schedules a non-blocking full workspace `.bib`/`.tex`/`.aux`/file scan on a worker thread.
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
            let aux_index = AuxIndex::scan_workspace(&working_dir);

            let mut bib_keys: Vec<String> = bib_index.entries.keys().cloned().collect();
            bib_keys.sort();

            let mut label_keys: Vec<String> = latex_index.labels.keys().cloned().collect();
            label_keys.sort();

            let workspace_files = get_file_suggestions(&working_dir, "");

            let _ = tx.send(WorkspaceScanResult {
                generation: gen_id,
                bib_index,
                latex_index,
                aux_index,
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
                self.aux_index = res.aux_index;
                self.bib_keys = res.bib_keys;
                self.label_keys = res.label_keys;
                self.workspace_files = res.workspace_files;
                self.hydrated = true;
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
        "Workspace Symbol & Aux Index"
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
            + self.aux_index.aux_labels.len() * (size_of::<aux_log::AuxLabelInfo>() + 32)
            + self.workspace_files.iter().map(|s| size_of::<String>() + s.len()).sum::<usize>();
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
        self.aux_index = AuxIndex::default();
        self.bib_keys.clear();
        self.label_keys.clear();
        self.workspace_files.clear();
        self.hydrated = false;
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
    if let Some(last_open_brace) = text_up_to_cursor.rfind('{') {
        let slice_after_brace = &text_up_to_cursor[last_open_brace + 1..];

        if !slice_after_brace.contains('}') && !slice_after_brace.contains('\n') {
            let mut cmd_search_area = text_up_to_cursor[..last_open_brace].trim_end();

            if cmd_search_area.ends_with(']')
                && let Some(bracket_start) = cmd_search_area.rfind('[')
                && !cmd_search_area[bracket_start..].contains('{')
                && !cmd_search_area[bracket_start..].contains('\n')
            {
                cmd_search_area = cmd_search_area[..bracket_start].trim_end();
            }

            let mut search_term = slice_after_brace.trim_start().to_string();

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
                if let Some(last_comma) = search_term.rfind(',') {
                    search_term = search_term[last_comma + 1..].trim_start().to_string();
                }
                return AutocompleteContext::Citation(search_term);
            } else if cmd_search_area.ends_with("\\ref")
                || cmd_search_area.ends_with("\\eqref")
                || cmd_search_area.ends_with("\\cref")
                || cmd_search_area.ends_with("\\Cref")
                || cmd_search_area.ends_with("\\autoref")
                || cmd_search_area.ends_with("\\nameref")
                || cmd_search_area.ends_with("\\label")
            {
                if let Some(last_comma) = search_term.rfind(',') {
                    search_term = search_term[last_comma + 1..].trim_start().to_string();
                }
                return AutocompleteContext::Label(search_term);
            } else if cmd_search_area.ends_with("\\includegraphics")
                || cmd_search_area.ends_with("\\input")
                || cmd_search_area.ends_with("\\include")
                || cmd_search_area.ends_with("\\bibliographystyle")
                || cmd_search_area.ends_with("\\bibliography")
            {
                return AutocompleteContext::File(search_term);
            }
        }
    }

    let current_line = text_up_to_cursor.lines().last().unwrap_or("");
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

fn rank_completion_items(items: &mut Vec<CompletionItem>, search_term: &str) {
    items.sort_by(|a, b| {
        let a_lower = a.display.to_lowercase();
        let b_lower = b.display.to_lowercase();
        let a_starts = a_lower.starts_with(search_term);
        let b_starts = b_lower.starts_with(search_term);
        if a_starts && !b_starts {
            Ordering::Less
        } else if !a_starts && b_starts {
            Ordering::Greater
        } else {
            a_lower.cmp(&b_lower)
        }
    });
    items.dedup_by(|a, b| a.display == b.display);
    items.truncate(12);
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
        if let Some(cursor_range) = output.cursor_range
            && cursor_range.primary.ccursor.index != cursor_range.secondary.ccursor.index
        {
            self.active_menu = None;
        }

        let evaluate_autocomplete = self.active_menu.is_some() || output.response.changed();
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
        let byte_idx = self
            .editor_text
            .char_indices()
            .nth(c_idx)
            .map(|(i, _)| i)
            .unwrap_or(self.editor_text.len());
        let text_up_to_cursor = &self.editor_text[..byte_idx];
        let context = detect_context(text_up_to_cursor);

        let current_prefix = match &context {
            AutocompleteContext::Macro(p)
            | AutocompleteContext::Citation(p)
            | AutocompleteContext::Label(p)
            | AutocompleteContext::File(p) => p.clone(),
            AutocompleteContext::None => String::new(),
        };

        if let Some(menu) = &self.active_menu
            && menu.prefix == current_prefix
            && menu.end_byte == byte_idx
        {
            return;
        }

        let working_dir = PathBuf::from(&self.config.build.working_directory);
        match context {
            AutocompleteContext::Citation(prefix) => {
                let keys = if self.workspace_intel.hydrated {
                    self.workspace_intel.bib_keys.clone()
                } else {
                    self.bib_cache
                        .get_keys(&working_dir, &self.config.editor.bib_dir)
                };
                let search_term = prefix.to_lowercase();
                let mut items: Vec<CompletionItem> = keys
                    .into_iter()
                    .filter(|k| k.to_lowercase().contains(&search_term))
                    .map(|k| {
                        let entry = self.workspace_intel.bib_index.entries.get(&k);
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
                            display: k.clone(),
                            insert: k,
                            kind: "bib",
                        }
                    })
                    .collect();
                rank_completion_items(&mut items, &search_term);
                self.set_completion_menu(prefix, items, byte_idx);
            }
            AutocompleteContext::Label(prefix) => {
                let keys = if self.workspace_intel.hydrated {
                    self.workspace_intel.label_keys.clone()
                } else {
                    self.label_cache.get_labels(&working_dir)
                };
                let search_term = prefix.to_lowercase();
                let mut items: Vec<CompletionItem> = keys
                    .into_iter()
                    .filter(|k| k.to_lowercase().contains(&search_term))
                    .map(|k| {
                        let aux = self.workspace_intel.aux_index.aux_labels.get(&k);
                        let label_def = self.workspace_intel.latex_index.labels.get(&k);
                        let refs = self
                            .workspace_intel
                            .latex_index
                            .ref_count(SymbolKind::Label, &k);
                        let detail = if aux.is_some() || label_def.is_some() {
                            Some(CompletionDetail::Label {
                                badge: aux.map(|a| a.display_badge.clone()),
                                page: aux.map(|a| a.page.clone()),
                                caption: label_def.and_then(|l| l.caption.clone()),
                                refs,
                                location: label_def
                                    .map(|d| format!("{}:{}", d.file.display(), d.line))
                                    .unwrap_or_default(),
                            })
                        } else {
                            None
                        };
                        CompletionItem {
                            detail,
                            go_to_def: label_def.map(|l| SymbolLocation {
                                file: l.file.clone(),
                                line: l.line,
                                char_start: l.char_start,
                                preview: k.clone(),
                            }),
                            display: k.clone(),
                            insert: k,
                            kind: "label",
                        }
                    })
                    .collect();
                rank_completion_items(&mut items, &search_term);
                self.set_completion_menu(prefix, items, byte_idx);
            }
            AutocompleteContext::File(prefix) => {
                let search_term = prefix.to_lowercase();
                let files: Vec<String> = if self.workspace_intel.hydrated {
                    self.workspace_intel
                        .workspace_files
                        .iter()
                        .filter(|f| f.to_lowercase().contains(&search_term))
                        .cloned()
                        .collect()
                } else {
                    get_file_suggestions(&working_dir, &prefix)
                };
                let mut items: Vec<CompletionItem> = files
                    .into_iter()
                    .map(|f| {
                        let full = working_dir.join(&f);
                        CompletionItem {
                            detail: Some(CompletionDetail::File { path: f.clone() }),
                            go_to_def: full.is_file().then(|| SymbolLocation {
                                file: full,
                                line: 1,
                                char_start: 0,
                                preview: f.clone(),
                            }),
                            display: f.clone(),
                            insert: f,
                            kind: "file",
                        }
                    })
                    .collect();

                items.sort_by(|a, b| {
                    let a_lower = a.display.to_lowercase();
                    let b_lower = b.display.to_lowercase();
                    let a_name = Path::new(&a.display)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase();
                    let b_name = Path::new(&b.display)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase();

                    let a_starts = a_name.starts_with(&search_term);
                    let b_starts = b_name.starts_with(&search_term);
                    let a_contains = a_name.contains(&search_term);
                    let b_contains = b_name.contains(&search_term);

                    if a_starts && !b_starts {
                        Ordering::Less
                    } else if !a_starts && b_starts {
                        Ordering::Greater
                    } else if a_contains && !b_contains {
                        Ordering::Less
                    } else if !a_contains && b_contains {
                        Ordering::Greater
                    } else {
                        a_lower.cmp(&b_lower)
                    }
                });
                items.dedup_by(|a, b| a.display == b.display);
                items.truncate(12);
                self.set_completion_menu(prefix, items, byte_idx);
            }
            AutocompleteContext::Macro(prefix) => {
                if self.dismissed_prefix.as_ref() != Some(&prefix) {
                    let is_at_trigger = prefix.starts_with('@');
                    let search_term = prefix.trim_start_matches(['\\', '@']).to_lowercase();

                    let mut items: Vec<CompletionItem> = self
                        .config
                        .editor
                        .autocomplete_cmds
                        .iter()
                        .filter(|c| {
                            let c_is_at = c.trigger.starts_with('@');
                            if is_at_trigger != c_is_at {
                                return false;
                            }
                            let c_name = c.trigger.trim_start_matches(['\\', '@']).to_lowercase();
                            c_name.contains(&search_term)
                        })
                        .map(|c| CompletionItem {
                            display: c.trigger.clone(),
                            insert: c.insert.clone(),
                            kind: "macro",
                            detail: None,
                            go_to_def: None,
                        })
                        .collect();

                    if !is_at_trigger {
                        for (name, m) in &self.workspace_intel.latex_index.macros {
                            if name.to_lowercase().contains(&search_term) {
                                let trig = format!("\\{}", name);
                                items.push(CompletionItem {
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
                                });
                            }
                        }
                    }

                    items.sort_by(|a, b| {
                        let a_name = a.display.trim_start_matches(['\\', '@']).to_lowercase();
                        let b_name = b.display.trim_start_matches(['\\', '@']).to_lowercase();
                        let a_starts = a_name.starts_with(&search_term);
                        let b_starts = b_name.starts_with(&search_term);
                        if a_starts && !b_starts {
                            Ordering::Less
                        } else if !a_starts && b_starts {
                            Ordering::Greater
                        } else {
                            a_name.cmp(&b_name)
                        }
                    });
                    items.dedup_by(|a, b| a.display == b.display);
                    items.truncate(12);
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
        let Some(menu) = &self.active_menu else {
            return;
        };
        let Some(cursor_range) = output.cursor_range else {
            return;
        };

        let theme = self.config.ui.active_theme();
        let bg_color = parse_hex(&theme.ui.popup_bg);
        let highlight_color = parse_hex(&theme.ui.popup_selected_text);
        let detail_size = (self.config.editor.font_size * 0.95).max(13.0);
        let items = menu.items.clone();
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
            &items,
            selected_idx,
            should_scroll,
        );
        let _ = list_rect;

        if let Some(menu) = &mut self.active_menu {
            menu.scroll_to_selected = false;
        }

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
                badge,
                page,
                caption,
                refs,
                location,
            } => {
                ui.horizontal(|ui| {
                    if let Some(b) = badge {
                        ui.colored_label(
                            accent,
                            egui::RichText::new(b).size(detail_size).strong(),
                        );
                    }
                    if let Some(p) = page
                        && !p.is_empty()
                    {
                        ui.weak(format!("p. {}", p));
                    }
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
        let aux_path = tmp.path().join("main.aux");
        let tex_path = tmp.path().join("main.tex");

        fs::write(
            &bib_path,
            "@article{doe25, author={Doe}, title={Paper}, journal={SIGOPS}, year={2025}}\n",
        )
        .unwrap();
        fs::write(
            &aux_path,
            "\\newlabel{sec:intro}{{1}{1}{Intro}{section.1}{}}\n",
        )
        .unwrap();
        let tex_src = "\\section{Intro}\\label{sec:intro}\nSee \\cite{doe25} and \\ref{sec:intro}.\n";
        fs::write(&tex_path, tex_src).unwrap();

        let mut intel = WorkspaceIntelState {
            bib_index: BibIndex::scan_workspace(tmp.path(), "."),
            latex_index: LatexWorkspaceIndex::scan_workspace(tmp.path()),
            aux_index: AuxIndex::scan_workspace(tmp.path()),
            ..WorkspaceIntelState::default()
        };

        assert_eq!(intel.bib_index.entries["doe25"].year.as_deref(), Some("2025"));
        assert_eq!(
            intel.aux_index.aux_labels["sec:intro"].display_badge,
            "[Sec. 1]"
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
}
