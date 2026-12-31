//! Generalized middle-right panel with dynamic tabs.
//!
//! Always pins the built PDF tab first (`[main.pdf 🔄]`), supports opening multiple
//! `Markdown` preview and `Editor` tabs from the `[+]` dropdown or Workspace tree
//! (`[src/intro.tex ×]`), shares backing [`crate::editor::SharedBuffer`]s for split
//! views, and supports swapping the Central file with the active General Editor tab.

use crate::CCslipsApp;
use crate::config::parse_hex;
use crate::editor::vertical::{apply_alt_drag_update_for, handle_vertical_edit_input_for};
use crate::fileops::ExternalFileState;
use crate::ui::panels::document_pane::{
    DeletedNoticeAction, DocumentPane, TabChipAction, apply_sync_env_edits_for,
    format_workspace_rel_label, render_bracket_matches_for, render_conflict_bottom_bar,
    render_deleted_file_notice_bar, render_editor_with_conflicts, render_file_tab_chip,
    render_search_matches_for, render_vertical_cursors_for,
};
use crate::ui::panels::tabs::markdown_view::{
    MarkdownTabAction, MarkdownTabState, render_markdown_tab,
};
use crate::ui::panels::{FoldStripButton, PanelSide, render_collapsible_side_panel};
use crate::ui::theme::UiPalette;
use crate::ui::widgets::{cycle_match_index, render_tab_chip_frame};
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};

/// Header variant for dynamic General Panel tabs (`PDF`, `Markdown`, `Editor`).
enum TabHeaderKind {
    Pdf,
    Markdown,
    Editor,
}

/// Which editor pane currently owns keyboard focus for `Ctrl+S` / `Ctrl+W` routing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FocusedEditor {
    #[default]
    Central,
    General,
}

/// One tab inside the General Panel (`Pdf` is always pinned at index `0`).
pub enum GeneralTabItem {
    Pdf,
    Markdown(MarkdownTabState),
    Editor(Box<DocumentPane>),
}

/// Runtime state for the collapsible, dynamically tabbed General Panel.
pub struct GeneralPanelState {
    pub tabs: Vec<GeneralTabItem>,
    pub active_idx: usize,
    next_id: u64,
    pub panel_hovered: bool,
    pub pdf_search_has_focus: bool,
    /// Tracks which editor pane last held keyboard focus.
    pub focused_editor: FocusedEditor,
    /// `true` when focus/selection is inside the General Panel (including PDF/Markdown tabs),
    /// so `Ctrl+PageUp` / `Ctrl+PageDown` cycles cleanly through every slot.
    pub focus_on_general_panel: bool,
    /// Ephemeral cached `[+]` directory trees; populated while a submenu is open
    /// and cleared immediately when closed so zero filesystem scans run per frame
    /// and zero memory is retained when idle.
    picker_md_cache: Option<PickerDir>,
    picker_ed_cache: Option<PickerDir>,
    picker_pdf_cache: Option<PickerDir>,
}

impl Default for GeneralPanelState {
    fn default() -> Self {
        Self::new()
    }
}

impl GeneralPanelState {
    /// Creates a new General Panel containing only the pinned PDF tab.
    pub fn new() -> Self {
        Self {
            tabs: vec![GeneralTabItem::Pdf],
            active_idx: 0,
            next_id: 1,
            panel_hovered: false,
            pdf_search_has_focus: false,
            focused_editor: FocusedEditor::Central,
            focus_on_general_panel: false,
            picker_md_cache: None,
            picker_ed_cache: None,
            picker_pdf_cache: None,
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    /// Keeps `active_idx` in bounds without forcing a PDF tab when the panel is intentionally empty.
    fn clamp_indices(&mut self) {
        if self.tabs.is_empty() {
            self.active_idx = 0;
            self.focused_editor = FocusedEditor::Central;
            return;
        }
        if self.active_idx >= self.tabs.len() {
            self.active_idx = self.tabs.len() - 1;
        }
    }

    /// Returns the index of the single PDF tab if currently open in the General Panel.
    pub fn find_pdf_tab(&self) -> Option<usize> {
        self.tabs
            .iter()
            .position(|t| matches!(t, GeneralTabItem::Pdf))
    }

    /// Returns `true` when the pinned PDF tab is currently selected.
    pub fn is_pdf_active(&self) -> bool {
        matches!(self.tabs.get(self.active_idx), Some(GeneralTabItem::Pdf))
    }

    /// Returns the active tab index if it is an `Editor` tab.
    pub fn active_editor_tab_idx(&self) -> Option<usize> {
        matches!(
            self.tabs.get(self.active_idx),
            Some(GeneralTabItem::Editor(_))
        )
        .then_some(self.active_idx)
    }

    /// Returns `true` if `path` is already open in any General Editor tab.
    pub fn find_editor_tab(&self, path: &Path) -> Option<usize> {
        self.tabs.iter().position(|t| match t {
            GeneralTabItem::Editor(pane) => pane
                .file
                .as_deref()
                .is_some_and(|p| paths_match_tab(p, path)),
            _ => false,
        })
    }

    /// Returns `true` if `path` is already open in any Markdown preview tab.
    pub fn find_markdown_tab(&self, path: &Path) -> Option<usize> {
        self.tabs.iter().position(|t| match t {
            GeneralTabItem::Markdown(md) => paths_match_tab(&md.path, path),
            _ => false,
        })
    }
}

/// Fast path equality with canonical fallback so equivalent `./` vs absolute paths share one tab.
pub(crate) fn paths_match_tab(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn is_text_editable_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return true;
    };
    const BINARY_EXTS: &[&str] = &[
        "pdf",
        "png",
        "jpg",
        "jpeg",
        "gif",
        "webp",
        "bmp",
        "ico",
        "zip",
        "gz",
        "tar",
        "so",
        "dylib",
        "dll",
        "exe",
        "o",
        "a",
        "synctex",
        "dvi",
        "aux",
        "fls",
        "fdb_latexmk",
    ];
    !BINARY_EXTS.iter().any(|b| ext.eq_ignore_ascii_case(b))
}

pub(crate) fn is_markdown_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

fn is_pdf_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// Filtered hierarchical directory node used inside the General Panel's `[+]` file picker.
struct PickerDir {
    name: String,
    path: PathBuf,
    dirs: Vec<PickerDir>,
    files: Vec<PathBuf>,
}

/// Builds a pruned directory tree containing only files accepted by `allow_file`
/// and subdirectories that hold at least one matching descendant.
fn build_picker_dir(dir: &Path, allow_file: &dyn Fn(&Path) -> bool) -> Option<PickerDir> {
    let mut visited = std::collections::HashSet::new();
    build_picker_dir_inner(dir, allow_file, &mut visited, 0)
}

fn build_picker_dir_inner(
    dir: &Path,
    allow_file: &dyn Fn(&Path) -> bool,
    visited: &mut std::collections::HashSet<PathBuf>,
    depth: usize,
) -> Option<PickerDir> {
    const MAX_PICKER_DEPTH: usize = 16;
    if depth > MAX_PICKER_DEPTH {
        return None;
    }
    let canon = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !visited.insert(canon) {
        return None;
    }
    let listed = crate::fileops::list_sorted_dir_entries(dir, None, false);
    let (sub_dirs, raw_files) = &*listed;
    let dirs: Vec<PickerDir> = sub_dirs
        .iter()
        .filter_map(|d| build_picker_dir_inner(d, allow_file, visited, depth + 1))
        .collect();
    let files: Vec<PathBuf> = raw_files
        .iter()
        .filter(|f| allow_file(f))
        .cloned()
        .collect();
    if dirs.is_empty() && files.is_empty() {
        return None;
    }
    let name = dir
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Some(PickerDir {
        name,
        path: dir.to_path_buf(),
        dirs,
        files,
    })
}

/// Renders one filtered directory tree node using collapsible headers matching the Workspace tree.
fn render_picker_dir(
    ui: &mut egui::Ui,
    id_salt: &str,
    node: &PickerDir,
    file_icon: &str,
) -> Option<PathBuf> {
    let mut picked = None;
    for d in &node.dirs {
        egui::CollapsingHeader::new(format!("📁 {}", d.name))
            .id_source(("general_picker_dir", id_salt, &d.path))
            .default_open(false)
            .show(ui, |ui| {
                if let Some(p) = render_picker_dir(ui, id_salt, d, file_icon) {
                    picked = Some(p);
                }
            });
    }
    for f in &node.files {
        let name = f
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if ui.button(format!("{} {}", file_icon, name)).clicked() {
            picked = Some(f.clone());
        }
    }
    picked
}

/// Renders a scrollable hierarchical file picker submenu using `cache` so the
/// filesystem is walked once per menu open instead of every frame.
fn render_file_picker_menu(
    ui: &mut egui::Ui,
    root: &Path,
    id_salt: &str,
    cache: &mut Option<PickerDir>,
    allow_file: &dyn Fn(&Path) -> bool,
    file_icon: &str,
    empty_label: &str,
) -> Option<PathBuf> {
    let tree = cache.get_or_insert_with(|| {
        build_picker_dir(root, allow_file).unwrap_or_else(|| PickerDir {
            name: String::new(),
            path: root.to_path_buf(),
            dirs: Vec::new(),
            files: Vec::new(),
        })
    });
    if tree.dirs.is_empty() && tree.files.is_empty() {
        ui.label(egui::RichText::new(empty_label).weak());
        return None;
    }
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_source(("general_picker_scroll", id_salt))
        .max_height(320.0)
        .show(ui, |ui| {
            ui.set_min_width(180.0);
            picked = render_picker_dir(ui, id_salt, tree, file_icon);
        });
    picked
}

fn pdf_tab_display_name(loaded_path: Option<&Path>, pdf_path_cfg: Option<&str>) -> String {
    if let Some(p) = loaded_path
        && let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned())
    {
        return name;
    }
    let raw = pdf_path_cfg
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main.pdf");
    Path::new(raw)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| raw.to_string())
}

impl CCslipsApp {
    /// Opens (or focuses) the single PDF tab in the General Panel and loads `pdf_path`.
    pub fn open_pdf_in_general(&mut self, ctx: &egui::Context, pdf_path: PathBuf) {
        self.config.ui.show_general_panel = true;
        if let Some(idx) = self.general_panel.find_pdf_tab() {
            self.general_panel.active_idx = idx;
        } else {
            self.general_panel.tabs.push(GeneralTabItem::Pdf);
            self.general_panel.active_idx = self.general_panel.tabs.len() - 1;
        }
        self.general_panel.focus_on_general_panel = true;
        self.general_panel.focused_editor = FocusedEditor::Central;
        self.load_pdf_path(ctx, pdf_path);
    }
    /// Opens (or focuses) a read-only Markdown preview tab for `path` in the General Panel.
    pub fn open_markdown_in_general(&mut self, path: PathBuf) {
        self.config.ui.show_general_panel = true;
        if let Some(idx) = self.general_panel.find_markdown_tab(&path) {
            self.general_panel.active_idx = idx;
            self.general_panel.focus_on_general_panel = true;
            return;
        }
        let id = self.general_panel.alloc_id();
        self.general_panel
            .tabs
            .push(GeneralTabItem::Markdown(MarkdownTabState::new(id, path)));
        self.general_panel.active_idx = self.general_panel.tabs.len() - 1;
        self.general_panel.focus_on_general_panel = true;
    }

    /// Toggles a Markdown preview tab for `path`: closes it if it is currently the active
    /// visible tab in the General Panel, otherwise opens or focuses it.
    pub fn toggle_markdown_in_general(&mut self, path: PathBuf) {
        if let Some(idx) = self.general_panel.find_markdown_tab(&path)
            && self.config.ui.show_general_panel
            && self.general_panel.active_idx == idx
        {
            self.close_general_tab(idx);
        } else {
            self.open_markdown_in_general(path);
        }
    }

    /// Opens (or focuses) an editable `Editor` tab for `path` in the General Panel.
    ///
    /// If `path` is already open in Central, attaches Central's shared buffer for
    /// live split-view editing with independent scroll offsets, carets, and wrap caches.
    pub fn open_editor_in_general(&mut self, path: PathBuf) -> bool {
        self.config.ui.show_general_panel = true;
        if let Some(idx) = self.general_panel.find_editor_tab(&path) {
            self.general_panel.active_idx = idx;
            self.general_panel.focused_editor = FocusedEditor::General;
            self.general_panel.focus_on_general_panel = true;
            return true;
        }

        let id = self.general_panel.alloc_id();
        let mut pane = DocumentPane::new(id);

        if self
            .current_file
            .as_deref()
            .is_some_and(|p| paths_match_tab(p, &path))
        {
            let shared = self.editor.shared_buffer();
            pane.editor.attach_shared_buffer(shared);
            pane.file = Some(path);
            pane.file_sync = self.file_sync.clone();
        } else {
            let content = match fs::read_to_string(&path) {
                Ok(c) => c,
                Err(err) => {
                    self.append_log(&format!(
                        "[ERROR] Failed to open {} in General Editor: {}",
                        path.display(),
                        err
                    ));
                    return false;
                }
            };
            pane.editor.set_text(&content);
            pane.file = Some(path.clone());
            pane.file_sync
                .record_snapshot(&path, &content, pane.editor.text_generation());
        }

        self.general_panel
            .tabs
            .push(GeneralTabItem::Editor(Box::new(pane)));
        self.general_panel.active_idx = self.general_panel.tabs.len() - 1;
        self.general_panel.focused_editor = FocusedEditor::General;
        self.general_panel.focus_on_general_panel = true;
        true
    }

    /// Saves the General Editor tab at `tab_idx` without triggering a LaTeX build.
    ///
    /// Skips redundant disk writes when the buffer is clean (matching Central's
    /// `save_current_file` policy), and updates sibling split-view snapshots via
    /// [`CCslipsApp::finish_file_save`].
    pub fn save_general_editor_at(&mut self, tab_idx: usize) -> bool {
        let (path, content, text_gen, shared_buf) = {
            let Some(GeneralTabItem::Editor(pane)) = self.general_panel.tabs.get_mut(tab_idx)
            else {
                return false;
            };
            let Some(path) = pane.file.clone() else {
                return false;
            };
            if pane.file_sync.external_state != crate::fileops::ExternalFileState::Clean {
                return false;
            }
            // Check disk right before writing so General tabs never overwrite external edits.
            match fs::metadata(&path) {
                Ok(meta) => {
                    let disk_changed = meta.modified().ok() != pane.file_sync.last_disk_mtime
                        || meta.len() != pane.file_sync.last_disk_len;
                    if disk_changed {
                        let Ok(disk_text) = fs::read_to_string(&path) else {
                            // Never clobber the file when reading the changed disk copy fails.
                            self.append_log(&format!(
                                "[FILE] ⚠ Skipped General save (failed to read disk copy): {}",
                                path.display()
                            ));
                            return false;
                        };
                        let disk_hash = crate::fileops::sync::hash_text(&disk_text);
                        if disk_hash != pane.file_sync.last_disk_hash {
                            let local_text = pane.editor.flat_text().to_string();
                            let local_hash = crate::fileops::sync::hash_text(&local_text);
                            if local_hash == disk_hash {
                                pane.file_sync.last_disk_mtime = meta.modified().ok();
                                pane.file_sync.last_disk_len = meta.len();
                                pane.file_sync.last_disk_hash = disk_hash;
                                pane.file_sync.saved_text_generation =
                                    pane.editor.text_generation();
                                return true;
                            }
                            if pane.is_dirty() {
                                pane.file_sync.populate_conflict_blocks(
                                    &local_text,
                                    &disk_text,
                                    disk_hash,
                                    meta.modified().ok(),
                                    meta.len(),
                                );
                                self.append_log(&format!(
                                    "[FILE] ⚠ Skipped General save (external conflict): {}",
                                    path.display()
                                ));
                                return false;
                            }
                            // Clean local buffer with newer disk contents: reload in-place so
                            // exit/build/replace-all are never blocked by a clean tab.
                            let len = pane.editor.len_chars();
                            pane.editor.replace_char_range(0, len, &disk_text, true);
                            pane.file_sync.last_disk_mtime = meta.modified().ok();
                            pane.file_sync.last_disk_len = meta.len();
                            pane.file_sync.last_disk_hash = disk_hash;
                            pane.file_sync.saved_text_generation = pane.editor.text_generation();
                            self.append_log(&format!(
                                "[FILE] Reloaded clean General tab from disk: {}",
                                path.display()
                            ));
                            return true;
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    pane.file_sync.external_state = crate::fileops::ExternalFileState::Deleted;
                    self.append_log(&format!(
                        "[FILE] ⚠ Skipped General save (file deleted): {}",
                        path.display()
                    ));
                    return false;
                }
                Err(_) => {}
            }
            if !pane.is_dirty() {
                return true;
            }
            (
                path,
                pane.editor.flat_text().to_string(),
                pane.editor.text_generation(),
                pane.editor.shared_buffer(),
            )
        };

        match crate::fileops::workspace::atomic_write_file(&path, &content) {
            Ok(()) => {
                self.finish_file_save(&path, &content, text_gen, &shared_buf, "Saved (General)");
                true
            }
            Err(err) => {
                self.append_log(&format!("[ERROR] Save Failed (General): {}", err));
                false
            }
        }
    }

    /// Closes tab `tab_idx` in the General Panel (including the optional PDF tab).
    pub fn close_general_tab(&mut self, tab_idx: usize) -> bool {
        if tab_idx >= self.general_panel.tabs.len() {
            return false;
        }
        if matches!(
            self.general_panel.tabs.get(tab_idx),
            Some(GeneralTabItem::Editor(_))
        ) && !self.save_general_editor_at(tab_idx)
        {
            // Keep tab open if saving failed or an external conflict/deletion is unresolved.
            if let Some(GeneralTabItem::Editor(pane)) = self.general_panel.tabs.get(tab_idx)
                && pane.file.is_some()
                && pane.is_dirty()
            {
                return false;
            }
        }

        let was_pdf = matches!(
            self.general_panel.tabs.get(tab_idx),
            Some(GeneralTabItem::Pdf)
        );
        self.general_panel.tabs.remove(tab_idx);
        if tab_idx < self.general_panel.active_idx {
            self.general_panel.active_idx = self.general_panel.active_idx.saturating_sub(1);
        }
        if was_pdf {
            self.general_panel.pdf_search_has_focus = false;
        }
        self.general_panel.clamp_indices();
        if self.general_panel.active_editor_tab_idx().is_none() {
            self.general_panel.focused_editor = FocusedEditor::Central;
        }
        true
    }

    /// Cycles focus across `[Central, General[0] (PDF), General[1], ...]` for
    /// `Ctrl+PageUp` (`forward = false`) and `Ctrl+PageDown` (`forward = true`).
    /// Automatically expands the General Panel when landing on one of its tabs.
    pub fn cycle_pane_tab(
        &mut self,
        ctx: &egui::Context,
        central_editor_id: egui::Id,
        forward: bool,
    ) {
        self.general_panel.clamp_indices();
        let total_slots = 1 + self.general_panel.tabs.len();
        let cur_slot = if self.general_panel.focus_on_general_panel {
            1 + self.general_panel.active_idx
        } else {
            0
        };
        let next_slot = cycle_match_index(cur_slot, total_slots, forward);

        if next_slot == 0 {
            self.general_panel.focus_on_general_panel = false;
            self.general_panel.focused_editor = FocusedEditor::Central;
            ctx.memory_mut(|m| m.request_focus(central_editor_id));
            return;
        }

        let tab_idx = next_slot - 1;
        if !self.config.ui.show_general_panel {
            self.config.ui.show_general_panel = true;
            self.editor.center_on_cursor();
            self.save_config();
        }
        self.general_panel.focus_on_general_panel = true;
        self.general_panel.active_idx = tab_idx;

        if let Some(GeneralTabItem::Editor(pane)) = self.general_panel.tabs.get(tab_idx) {
            let target_id = pane.editor_id();
            self.general_panel.focused_editor = FocusedEditor::General;
            ctx.memory_mut(|m| m.request_focus(target_id));
        } else {
            // Release editor focus when landing on PDF or Markdown so keys stay out of Central.
            ctx.memory_mut(|m| m.surrender_focus(central_editor_id));
        }
    }

    /// Swaps the Central panel's open file/buffer with the active General Editor tab.
    ///
    /// Returns `false` if no General Editor tab is currently active.
    pub fn swap_central_and_general_editor(&mut self) -> bool {
        let Some(tab_idx) = self.general_panel.active_editor_tab_idx() else {
            return false;
        };
        let Some(GeneralTabItem::Editor(pane)) = self.general_panel.tabs.get_mut(tab_idx) else {
            return false;
        };

        std::mem::swap(&mut self.current_file, &mut pane.file);
        std::mem::swap(&mut self.editor, &mut pane.editor);
        std::mem::swap(&mut self.file_sync, &mut pane.file_sync);
        std::mem::swap(&mut self.vertical_cursor, &mut pane.vertical_cursor);
        std::mem::swap(&mut self.scroll_to_vc, &mut pane.scroll_to_vc);
        std::mem::swap(&mut self.last_vc_action_time, &mut pane.last_vc_action_time);
        std::mem::swap(&mut self.jump_request, &mut pane.pending_jump);

        self.active_menu = None;
        self.dismissed_prefix = None;
        self.hover_card = None;

        self.editor.center_on_cursor();
        pane.editor.center_on_cursor();
        let general_file_after = pane.file.clone();
        let general_name = general_file_after
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(none)".to_string());
        let remove_ghost_or_dup = match general_file_after.as_deref() {
            None => true,
            Some(p) => self
                .general_panel
                .tabs
                .iter()
                .enumerate()
                .any(|(i, t)| {
                    i != tab_idx
                        && matches!(t, GeneralTabItem::Editor(other) if other.file.as_deref().is_some_and(|op| paths_match_tab(op, p)))
                }),
        };
        if remove_ghost_or_dup {
            self.general_panel.tabs.remove(tab_idx);
            self.general_panel.clamp_indices();
        }
        self.config.editor.last_opened_file = self
            .current_file
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        self.save_config();

        let central_name = self
            .current_file
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(none)".to_string());
        self.append_log(&format!(
            "[SYSTEM] Swapped Central ({}) <-> General ({}).",
            central_name, general_name
        ));
        true
    }

    /// Snapshots Central cursor line and all open General Panel tabs (PDF page,
    /// Markdown estimated scroll line, and Editor cursor line) into `config.editor.session`.
    pub fn capture_editor_session(&mut self) {
        use crate::config::{EditorSessionState, SessionGeneralTab};

        let central_line = if self.current_file.is_some() {
            let (_anchor, head) = self.editor.cursor_range();
            self.editor.char_to_line(head).saturating_add(1)
        } else {
            0
        };

        let mut general_tabs = Vec::with_capacity(self.general_panel.tabs.len());
        let built_pdf = self.resolve_built_pdf_path();
        for tab in &self.general_panel.tabs {
            match tab {
                GeneralTabItem::Pdf => {
                    let custom_path = self.pdf_state.doc_path.as_ref().and_then(|loaded| {
                        let is_built = built_pdf
                            .as_deref()
                            .is_some_and(|b| paths_match_tab(loaded, b));
                        (!is_built).then(|| loaded.to_string_lossy().into_owned())
                    });
                    general_tabs.push(SessionGeneralTab::Pdf {
                        page: self.pdf_state.current_page.saturating_add(1),
                        path: custom_path,
                    });
                }
                GeneralTabItem::Markdown(md) => {
                    general_tabs.push(SessionGeneralTab::Markdown {
                        path: md.path.to_string_lossy().into_owned(),
                        line: md.saved_line().saturating_add(1),
                    });
                }
                GeneralTabItem::Editor(pane) => {
                    if let Some(ref path) = pane.file {
                        let (_anchor, head) = pane.editor.cursor_range();
                        general_tabs.push(SessionGeneralTab::Editor {
                            path: path.to_string_lossy().into_owned(),
                            line: pane.editor.char_to_line(head).saturating_add(1),
                        });
                    }
                }
            }
        }

        self.config.editor.session = EditorSessionState {
            central_line,
            general_active_idx: self
                .general_panel
                .active_idx
                .min(general_tabs.len().saturating_sub(1)),
            general_tabs,
            has_saved_tabs: true,
        };
    }

    /// Restores saved Central cursor line and General Panel tabs (preserving `show_general_panel`).
    pub fn restore_editor_session(&mut self) {
        use crate::config::SessionGeneralTab;

        let session = self.config.editor.session.clone();
        let saved_show_general = self.config.ui.show_general_panel;

        if self.current_file.is_some() && session.central_line > 1 {
            let max_line = self.editor.line_count().saturating_sub(1);
            let target_line = session.central_line.saturating_sub(1).min(max_line);
            let char_idx = self.editor.line_to_char(target_line);
            self.editor.set_cursor(char_idx, char_idx, false);
            self.editor.center_on_cursor();
        }

        if session.has_saved_tabs {
            self.general_panel.tabs.clear();
        }

        let built_pdf = self.resolve_built_pdf_path();
        for entry in session.general_tabs {
            match entry {
                SessionGeneralTab::Pdf { page, path } => {
                    let resolved = path
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(PathBuf::from)
                        .filter(|p| p.is_file())
                        .or_else(|| built_pdf.clone());
                    if self.general_panel.find_pdf_tab().is_none() {
                        self.general_panel.tabs.push(GeneralTabItem::Pdf);
                    }
                    // Pre-populate doc_path so startup's `reload_active_pdf` preserves `page`
                    // and loads the exact saved workspace PDF instead of overwriting it.
                    self.pdf_state.doc_path = resolved;
                    if page > 1 {
                        let page_idx = page - 1;
                        self.pdf_state.current_page = page_idx;
                        self.pdf_state.page_input_buf = page.to_string();
                        self.pdf_state.pending_reload_scroll = Some((page_idx, 0.0));
                    }
                }
                SessionGeneralTab::Markdown { path, line } => {
                    let p = PathBuf::from(&path);
                    if p.is_file() {
                        self.open_markdown_in_general(p);
                        let idx = self.general_panel.active_idx;
                        if line > 1
                            && let Some(GeneralTabItem::Markdown(md)) =
                                self.general_panel.tabs.get_mut(idx)
                        {
                            md.pending_restore_line = Some(line - 1);
                        }
                    }
                }
                SessionGeneralTab::Editor { path, line } => {
                    let p = PathBuf::from(&path);
                    if p.is_file() && self.open_editor_in_general(p) && line > 1 {
                        let idx = self.general_panel.active_idx;
                        if let Some(GeneralTabItem::Editor(pane)) =
                            self.general_panel.tabs.get_mut(idx)
                        {
                            let max_line = pane.editor.line_count().saturating_sub(1);
                            let target_line = line.saturating_sub(1).min(max_line);
                            let char_idx = pane.editor.line_to_char(target_line);
                            pane.editor.set_cursor(char_idx, char_idx, false);
                            pane.editor.center_on_cursor();
                        }
                    }
                }
            }
        }

        self.general_panel.active_idx = session
            .general_active_idx
            .min(self.general_panel.tabs.len().saturating_sub(1));
        self.general_panel.focused_editor = FocusedEditor::Central;
        self.general_panel.focus_on_general_panel = false;
        self.config.ui.show_general_panel = saved_show_general;
    }

    /// Renders the collapsible middle-right General Panel (`[main.pdf 🔄] [...] [+]`).
    pub fn render_general_panel(&mut self, ctx: &egui::Context) {
        self.pdf_state.poll_worker(ctx);
        self.general_panel.clamp_indices();

        let mut is_open = self.config.ui.show_general_panel;
        let mut width = self.config.ui.general_panel_width;
        let pdf_active = self.general_panel.is_pdf_active();

        let strip = [FoldStripButton {
            icon: "📄",
            tooltip: "General Panel (PDF / Markdown / Editor)",
            active: pdf_active,
        }];

        let mut toggled_open = false;
        let mut select_tab: Option<usize> = None;
        let mut close_tab: Option<usize> = None;
        let mut reload_pdf = false;
        let mut open_md_req: Option<PathBuf> = None;
        let mut open_ed_req: Option<PathBuf> = None;
        let mut open_pdf_req: Option<PathBuf> = None;
        let mut body_open_ed_req: Option<PathBuf> = None;

        // Snapshot header data before entering the panel closures so the body closure
        // can borrow `&mut self` exclusively.
        let palette = UiPalette::from_app(self);
        let wd_buf = PathBuf::from(&self.config.build.working_directory);
        let built_pdf_opt = self.resolve_built_pdf_path();
        let loaded_pdf_is_built = self.is_loaded_pdf_built();
        let pdf_name = pdf_tab_display_name(
            self.pdf_state.doc_path.as_deref(),
            self.config.build.pdf_path.as_deref(),
        );
        let active_tab_snapshot = self.general_panel.active_idx;
        let mut picker_md_cache = self.general_panel.picker_md_cache.take();
        let mut picker_ed_cache = self.general_panel.picker_ed_cache.take();
        let mut picker_pdf_cache = self.general_panel.picker_pdf_cache.take();
        let mut md_menu_open = false;
        let mut ed_menu_open = false;
        let mut pdf_menu_open = false;
        let tab_headers: Vec<_> = self
            .general_panel
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| match item {
                GeneralTabItem::Pdf => Some((
                    idx,
                    TabHeaderKind::Pdf,
                    PathBuf::new(),
                    false,
                    crate::fileops::ExternalFileState::Clean,
                )),
                GeneralTabItem::Markdown(md) => Some((
                    idx,
                    TabHeaderKind::Markdown,
                    md.path.clone(),
                    false,
                    crate::fileops::ExternalFileState::Clean,
                )),
                GeneralTabItem::Editor(pane) => pane.file.as_ref().map(|p| {
                    (
                        idx,
                        TabHeaderKind::Editor,
                        p.clone(),
                        pane.is_dirty(),
                        pane.file_sync.external_state,
                    )
                }),
            })
            .collect();

        // Rendered after `right_panel` so `egui` places it immediately to the left of `right_panel`.
        let res = render_collapsible_side_panel(
            ctx,
            "general_panel",
            PanelSide::Right,
            "",
            &mut is_open,
            &mut width,
            240.0,
            &strip,
            palette.citadel.as_ref(),
            true,
            |ui| {
                let wd = wd_buf.as_path();

                egui::ScrollArea::horizontal()
                    .id_source("general_panel_tab_strip")
                    .auto_shrink([true, true])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;

                            // Dynamic tabs (`PDF`, `Markdown`, and `Editor`) in user order.
                            for (idx, kind, path, is_dirty, ext_state) in &tab_headers {
                                let is_active = active_tab_snapshot == *idx;
                                match kind {
                                    TabHeaderKind::Pdf => {
                                        let pdf_tip = if loaded_pdf_is_built {
                                            "Built PDF Preview (SyncTeX enabled)"
                                        } else {
                                            "Workspace PDF Preview (read-only; SyncTeX applies only to the built PDF)"
                                        };
                                        render_tab_chip_frame(
                                            ui,
                                            &palette,
                                            is_active,
                                            None,
                                            None,
                                            |ui, fg| {
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new(format!(
                                                                "📄 {}",
                                                                pdf_name
                                                            ))
                                                            .color(fg),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_text(pdf_tip)
                                                    .clicked()
                                                {
                                                    select_tab = Some(*idx);
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new("🔄").color(fg),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_text("Reload PDF (Ctrl+R)")
                                                    .clicked()
                                                {
                                                    reload_pdf = true;
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new("×").color(fg),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_text("Close tab")
                                                    .clicked()
                                                {
                                                    close_tab = Some(*idx);
                                                }
                                            },
                                        );
                                    }
                                    TabHeaderKind::Markdown => {
                                        let label = format_workspace_rel_label(wd, path);
                                        render_tab_chip_frame(
                                            ui,
                                            &palette,
                                            is_active,
                                            None,
                                            None,
                                            |ui, fg| {
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new(format!(
                                                                "📝 {}",
                                                                label
                                                            ))
                                                            .color(fg),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_text(path.display().to_string())
                                                    .clicked()
                                                {
                                                    select_tab = Some(*idx);
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new("×").color(fg),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_text("Close tab")
                                                    .clicked()
                                                {
                                                    close_tab = Some(*idx);
                                                }
                                            },
                                        );
                                    }
                                    TabHeaderKind::Editor => {
                                        match render_file_tab_chip(
                                            ui,
                                            &palette,
                                            wd,
                                            path,
                                            *is_dirty,
                                            *ext_state,
                                            is_active,
                                            "Save & close tab",
                                        ) {
                                            TabChipAction::Select => select_tab = Some(*idx),
                                            TabChipAction::Close => close_tab = Some(*idx),
                                            TabChipAction::None => {}
                                        }
                                    }
                                }
                            }

                            // `[+]` dropdown to add PDF, Markdown, or Editor tabs.
                            ui.menu_button("+", |ui| {
                                ui.set_min_width(180.0);
                                ui.menu_button("📄 PDF", |ui| {
                                    pdf_menu_open = true;
                                    ui.set_min_width(190.0);
                                    if let Some(ref built_path) = built_pdf_opt {
                                        let built_label = built_path
                                            .file_name()
                                            .map(|n| n.to_string_lossy().into_owned())
                                            .unwrap_or_else(|| "main.pdf".to_string());
                                        if ui
                                            .button(format!("★ {} (built)", built_label))
                                            .on_hover_text(
                                                "Open configured built PDF (SyncTeX & build reload enabled).",
                                            )
                                            .clicked()
                                        {
                                            open_pdf_req = Some(built_path.clone());
                                            ui.close_menu();
                                        }
                                    } else {
                                        ui.label(
                                            egui::RichText::new("(no built PDF configured)")
                                                .weak(),
                                        );
                                    }
                                    ui.separator();
                                    let built_for_filter = built_pdf_opt.as_deref();
                                    let filter = |p: &Path| {
                                        is_pdf_file(p)
                                            && built_for_filter
                                                .is_none_or(|b| !paths_match_tab(p, b))
                                    };
                                    if let Some(p) = render_file_picker_menu(
                                        ui,
                                        wd,
                                        "pdf",
                                        &mut picker_pdf_cache,
                                        &filter,
                                        "📄",
                                        "No other .pdf files in workspace",
                                    ) {
                                        open_pdf_req = Some(p);
                                        ui.close_menu();
                                    }
                                });
                                ui.menu_button("📝 Markdown", |ui| {
                                    md_menu_open = true;
                                    if let Some(p) = render_file_picker_menu(
                                        ui,
                                        wd,
                                        "markdown",
                                        &mut picker_md_cache,
                                        &is_markdown_file,
                                        "📝",
                                        "No .md files in workspace",
                                    ) {
                                        open_md_req = Some(p);
                                        ui.close_menu();
                                    }
                                });
                                ui.menu_button("📄 Editor", |ui| {
                                    ed_menu_open = true;
                                    if let Some(p) = render_file_picker_menu(
                                        ui,
                                        wd,
                                        "editor",
                                        &mut picker_ed_cache,
                                        &is_text_editable_file,
                                        "📄",
                                        "No files in workspace",
                                    ) {
                                        open_ed_req = Some(p);
                                        ui.close_menu();
                                    }
                                });
                            })
                            .response
                            .on_hover_text("Open PDF, Markdown, or Editor tab");
                        });
                    });
            },
            |ui| {
                let active_idx = self.general_panel.active_idx;
                match self.general_panel.tabs.get(active_idx) {
                    Some(GeneralTabItem::Pdf) => {
                        self.render_pdf_tab_body(ui);
                    }
                    Some(GeneralTabItem::Markdown(_)) => {
                        let palette = UiPalette::from_app(self);
                        let font_size = self.config.editor.font_size;
                        let target_path = match &self.general_panel.tabs[active_idx] {
                            GeneralTabItem::Markdown(md) => md.path.clone(),
                            _ => return,
                        };
                        let central_matches = self
                            .current_file
                            .as_deref()
                            .is_some_and(|p| paths_match_tab(p, &target_path));
                        let live_editor_idx = if central_matches {
                            None
                        } else {
                            self.general_panel
                                .tabs
                                .iter()
                                .enumerate()
                                .find_map(|(i, tab)| {
                                    if i != active_idx
                                        && let GeneralTabItem::Editor(pane) = tab
                                        && pane
                                            .file
                                            .as_deref()
                                            .is_some_and(|p| paths_match_tab(p, &target_path))
                                    {
                                        Some(i)
                                    } else {
                                        None
                                    }
                                })
                        };
                        // Borrow live editor text directly via disjoint fields or `split_at_mut`
                        // so live Markdown preview never duplicates the buffer.
                        let md_action = if central_matches {
                            let live_text = self.editor.flat_text();
                            match &mut self.general_panel.tabs[active_idx] {
                                GeneralTabItem::Markdown(md) => render_markdown_tab(
                                    ui,
                                    md,
                                    &palette,
                                    font_size,
                                    Some(live_text),
                                ),
                                _ => MarkdownTabAction::None,
                            }
                        } else if let Some(ed_idx) = live_editor_idx {
                            if ed_idx < active_idx {
                                let (left, right) =
                                    self.general_panel.tabs.split_at_mut(active_idx);
                                match (&mut left[ed_idx], &mut right[0]) {
                                    (
                                        GeneralTabItem::Editor(pane),
                                        GeneralTabItem::Markdown(md),
                                    ) => {
                                        let live_text = pane.editor.flat_text();
                                        render_markdown_tab(
                                            ui,
                                            md,
                                            &palette,
                                            font_size,
                                            Some(live_text),
                                        )
                                    }
                                    _ => MarkdownTabAction::None,
                                }
                            } else {
                                let (left, right) = self.general_panel.tabs.split_at_mut(ed_idx);
                                match (&mut left[active_idx], &mut right[0]) {
                                    (
                                        GeneralTabItem::Markdown(md),
                                        GeneralTabItem::Editor(pane),
                                    ) => {
                                        let live_text = pane.editor.flat_text();
                                        render_markdown_tab(
                                            ui,
                                            md,
                                            &palette,
                                            font_size,
                                            Some(live_text),
                                        )
                                    }
                                    _ => MarkdownTabAction::None,
                                }
                            }
                        } else {
                            match &mut self.general_panel.tabs[active_idx] {
                                GeneralTabItem::Markdown(md) => {
                                    render_markdown_tab(ui, md, &palette, font_size, None)
                                }
                                _ => MarkdownTabAction::None,
                            }
                        };
                        match md_action {
                            MarkdownTabAction::Refresh => {
                                if let Some(GeneralTabItem::Markdown(md)) =
                                    self.general_panel.tabs.get_mut(active_idx)
                                {
                                    md.request_reload();
                                }
                            }
                            MarkdownTabAction::EditInGeneral => {
                                body_open_ed_req = Some(target_path);
                            }
                            MarkdownTabAction::None => {}
                        }
                    }
                    Some(GeneralTabItem::Editor(_)) => {
                        self.render_general_editor_tab_body(ui, ctx, active_idx);
                    }
                    None => {
                        let palette = UiPalette::from_app(self);
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                egui::RichText::new(
                                    "No tab open — click + to open PDF, Markdown, or Editor.",
                                )
                                .color(palette.muted),
                            );
                        });
                    }
                }
            },
        );

        // Retain picker tree caches only while their submenu stays open (0 bytes when idle).
        self.general_panel.picker_md_cache = md_menu_open.then_some(picker_md_cache).flatten();
        self.general_panel.picker_ed_cache = ed_menu_open.then_some(picker_ed_cache).flatten();
        self.general_panel.picker_pdf_cache = pdf_menu_open.then_some(picker_pdf_cache).flatten();

        if res.toggled {
            toggled_open = true;
        }
        if let Some(idx) = select_tab {
            self.general_panel.active_idx = idx;
            self.general_panel.focus_on_general_panel = true;
            if matches!(
                self.general_panel.tabs.get(idx),
                Some(GeneralTabItem::Editor(_))
            ) {
                self.general_panel.focused_editor = FocusedEditor::General;
            }
        }
        if let Some(idx) = close_tab {
            self.close_general_tab(idx);
        }
        if reload_pdf {
            self.reload_active_pdf(ctx);
        }
        if let Some(p) = open_pdf_req {
            self.open_pdf_in_general(ctx, p);
        }
        if let Some(p) = open_md_req {
            self.open_markdown_in_general(p);
        }
        if let Some(p) = open_ed_req.or(body_open_ed_req) {
            self.open_editor_in_general(p);
        }

        self.config.ui.show_general_panel = is_open;
        self.config.ui.general_panel_width = width;
        if toggled_open {
            self.editor.center_on_cursor();
            self.save_config();
        }

        self.general_panel.panel_hovered = is_open
            && (res.response.hovered()
                || ctx.input(|i| {
                    i.pointer
                        .hover_pos()
                        .is_some_and(|p| res.response.rect.contains(p))
                }));
        if !is_open || !self.general_panel.is_pdf_active() {
            self.general_panel.pdf_search_has_focus = false;
        }
        if !is_open {
            self.general_panel.focus_on_general_panel = false;
            self.general_panel.focused_editor = FocusedEditor::Central;
        }
    }

    fn render_general_editor_tab_body(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        tab_idx: usize,
    ) {
        let active_theme = self.config.ui.active_theme();
        let gutter_color = parse_hex(&active_theme.ui.gutter_text);
        let editor_selection_bg = parse_hex(&active_theme.ui.editor_selection_bg);
        let cursor_color = parse_hex(&active_theme.ui.cursor);
        let c_err = parse_hex(&active_theme.terminal.error);
        let c_succ = parse_hex(&active_theme.terminal.success);
        let c_info = parse_hex(&active_theme.terminal.info);
        let bracket_color = parse_hex(&active_theme.syntax.bracket);
        let font_size = self.config.editor.font_size;
        let dark_mode = self.config.ui.dark_mode;
        let citadel = crate::ui::theme::UiPalette::from_app(self).citadel;

        let toggle_vc = if self.general_panel.focused_editor == FocusedEditor::General {
            self.shortcuts
                .check_action(ctx, crate::shortcuts::AppAction::ToggleVerticalEdit)
        } else {
            false
        };

        let mut vc_log: Option<&'static str> = None;
        let mut changed_for_search = false;

        let deleted_action = match self.general_panel.tabs.get(tab_idx) {
            Some(GeneralTabItem::Editor(pane)) => {
                render_deleted_file_notice_bar(ui, &pane.file_sync, c_err)
            }
            _ => DeletedNoticeAction::None,
        };
        match deleted_action {
            DeletedNoticeAction::Recreate => {
                // Force-write the deleted General Editor tab back to disk.
                let write_args = match self.general_panel.tabs.get_mut(tab_idx) {
                    Some(GeneralTabItem::Editor(pane)) => pane.file.clone().map(|p| {
                        (
                            p,
                            pane.editor.flat_text().to_string(),
                            pane.editor.text_generation(),
                            pane.editor.shared_buffer(),
                        )
                    }),
                    _ => None,
                };
                if let Some((path, content, text_gen, shared_buf)) = write_args {
                    match crate::fileops::workspace::atomic_write_file(&path, &content) {
                        Ok(()) => {
                            self.finish_file_save(
                                &path,
                                &content,
                                text_gen,
                                &shared_buf,
                                "Recreated (General)",
                            );
                        }
                        Err(err) => {
                            self.append_log(&format!("[ERROR] Recreate Failed (General): {}", err));
                        }
                    }
                }
            }
            DeletedNoticeAction::Dismiss => {
                if let Some(GeneralTabItem::Editor(p)) = self.general_panel.tabs.get_mut(tab_idx) {
                    p.file_sync.clear_conflicts();
                }
            }
            DeletedNoticeAction::None => {}
        }

        let editor_id = match self.general_panel.tabs.get(tab_idx) {
            Some(GeneralTabItem::Editor(pane)) => pane.editor_id(),
            _ => return,
        };
        let (autocomplete_handled, local_jump_request) =
            self.intercept_autocomplete_navigation_on(ui, editor_id, Some(tab_idx));
        // Split-borrow `self.config` immutably and `self.general_panel` mutably so we never
        // clone `ThemeConfig` or `label_cmds` per frame.
        let active_theme = self.config.ui.active_theme();
        let label_cmds = self.config.editor.label_cmds.as_slice();
        let Some(GeneralTabItem::Editor(pane)) = self.general_panel.tabs.get_mut(tab_idx) else {
            return;
        };
        if let Some(jump) = local_jump_request {
            pane.pending_jump = Some(jump);
        }
        let conflict_jump = render_conflict_bottom_bar(
            ui,
            egui::Id::new(("general_conflict_bar", pane.id)),
            &pane.file_sync,
            c_info,
        );
        if let Some(target_idx) = conflict_jump {
            let len = pane.file_sync.conflict_blocks.len();
            if len > 0 {
                let clamped = target_idx.min(len - 1);
                pane.file_sync.active_conflict_idx = clamped;
                let block = &pane.file_sync.conflict_blocks[clamped];
                let local_text = pane.editor.flat_text().to_string();
                if let Some((s, e)) = crate::text_diff::locate_text_block(
                    &local_text,
                    &block.local_text,
                    block.start_char,
                ) {
                    pane.pending_jump = Some((s, e));
                }
            }
        }

        if self.general_panel.focused_editor == FocusedEditor::General {
            vc_log = handle_vertical_edit_input_for(
                ctx,
                editor_id,
                toggle_vc,
                &mut pane.editor,
                &mut pane.vertical_cursor,
                &mut pane.scroll_to_vc,
                &mut pane.last_vc_action_time,
            );
        }
        pane.apply_pending_jump(ctx);

        if let Some(c) = citadel {
            // Paint the darker recessed editor interior (`input_bg`) behind split Editor tabs
            // with `PaneBgLeft` / `PaneBgRight` subtly layered above it, leaving the top tab bar, PDF, and Markdown tabs unchanged.
            crate::ui::theme::panels::paint_editor_surface_backdrop(
                ctx,
                ui.painter(),
                ui.available_rect_before_wrap(),
                &c,
            );
        }
        pane.editor.active_line_style = citadel.map(|c| crate::editor::ActiveLineStyle {
            bg: crate::ui::theme::panels::editor_active_line_bg(&c),
            gutter_color: crate::ui::theme::panels::editor_active_gutter_color(&c),
        });

        let hide_caret = pane.vertical_cursor.is_some();
        let frame_res = render_editor_with_conflicts(
            ui,
            editor_id,
            &mut pane.editor,
            &mut pane.file_sync,
            font_size,
            dark_mode,
            &active_theme.syntax,
            label_cmds,
            gutter_color,
            editor_selection_bg,
            cursor_color,
            c_err,
            c_succ,
            c_info,
            hide_caret,
        );
        if frame_res.height_changed {
            ctx.request_repaint();
        }
        let mut applied_conflict = false;
        if let Some(block_id) = frame_res.apply_conflict_id
            && let Some(pos) = pane
                .file_sync
                .conflict_blocks
                .iter()
                .position(|b| b.id == block_id)
        {
            let block = pane.file_sync.conflict_blocks.remove(pos);
            let local_text = pane.editor.flat_text().to_string();
            if let Some((s, e)) = crate::text_diff::locate_text_block(
                &local_text,
                &block.local_text,
                block.start_char,
            ) {
                let ins_chars = block.edited_text.chars().count();
                pane.editor
                    .replace_char_range(s, e, &block.edited_text, true);
                pane.pending_jump = Some((s, s + ins_chars));
                applied_conflict = true;
                ctx.request_repaint();
            } else {
                pane.file_sync.conflict_blocks.insert(pos, block);
            }
        }
        if let Some(block_id) = frame_res.discard_conflict_id {
            pane.file_sync.conflict_blocks.retain(|b| b.id != block_id);
            applied_conflict = true;
        }
        let mut notify_external_modified = None;
        if applied_conflict {
            if pane.file_sync.conflict_blocks.is_empty() {
                let resolved_path: Option<PathBuf> = pane.file.clone();
                if let Some(ref p) = resolved_path {
                    if !p.exists() {
                        pane.file_sync.external_state = ExternalFileState::Deleted;
                    } else {
                        let reviewed_mtime = pane.file_sync.pending_disk_mtime;
                        let reviewed_len = pane.file_sync.pending_disk_len;
                        let reviewed_hash = pane
                            .file_sync
                            .last_conflict_hash
                            .or_else(|| {
                                pane.file_sync
                                    .pending_disk_text
                                    .as_deref()
                                    .map(crate::fileops::sync::hash_text)
                            })
                            .unwrap_or(pane.file_sync.last_disk_hash);
                        pane.file_sync.last_disk_mtime = reviewed_mtime;
                        pane.file_sync.last_disk_len = reviewed_len;
                        pane.file_sync.last_disk_hash = reviewed_hash;
                        let local_now = pane.editor.flat_text().to_string();
                        if crate::fileops::sync::hash_text(&local_now) == reviewed_hash {
                            pane.file_sync.saved_text_generation = pane.editor.text_generation();
                        }
                        pane.file_sync.clear_conflicts();
                        notify_external_modified = Some((
                            p.clone(),
                            reviewed_mtime,
                            reviewed_len,
                            reviewed_hash,
                            pane.file_sync.saved_text_generation,
                        ));
                    }
                } else {
                    pane.file_sync.clear_conflicts();
                }
            } else {
                let max_idx = pane.file_sync.conflict_blocks.len() - 1;
                pane.file_sync.active_conflict_idx =
                    pane.file_sync.active_conflict_idx.min(max_idx);
            }
        }
        if frame_res.output.has_focus
            || frame_res.output.response.clicked()
            || frame_res.output.response.drag_started()
        {
            self.general_panel.focused_editor = FocusedEditor::General;
            self.general_panel.focus_on_general_panel = true;
        }

        let alt_log = apply_alt_drag_update_for(
            ctx,
            editor_id,
            frame_res.output.alt_drag,
            &mut pane.editor,
            &mut pane.vertical_cursor,
            &mut pane.last_vc_action_time,
        );

        render_vertical_cursors_for(
            ui,
            &mut pane.editor,
            pane.vertical_cursor,
            pane.last_vc_action_time,
            &mut pane.scroll_to_vc,
            cursor_color,
            &frame_res.output,
        );

        if frame_res.output.changed || autocomplete_handled {
            changed_for_search = true;
            self.frame_was_edit = true;
            if !frame_res.output.was_undo_or_redo {
                apply_sync_env_edits_for(&mut pane.editor, &frame_res.output);
            }
        }

        render_search_matches_for(
            ui,
            &mut pane.editor,
            &self.search_state,
            pane.file.as_deref(),
            &active_theme.search.match_bg,
            &active_theme.search.current_match_bg,
            &frame_res.output,
        );
        render_bracket_matches_for(ui, &mut pane.editor, bracket_color, &frame_res.output);

        let editor_output = frame_res.output;
        self.render_editor_intelligence_overlays_on(ui, &editor_output, editor_id, Some(tab_idx));
        self.update_autocomplete_state_on(
            &editor_output,
            autocomplete_handled,
            editor_id,
            Some(tab_idx),
        );
        self.draw_autocomplete_popup_on(ui, &editor_output, editor_id, Some(tab_idx));

        if let Some(msg) = vc_log.or(alt_log) {
            self.append_log(msg);
        }
        if let Some((p, mtime, len, hash, saved_gen)) = notify_external_modified {
            if self.current_file.as_deref() == Some(p.as_path()) {
                self.file_sync.last_disk_mtime = mtime;
                self.file_sync.last_disk_len = len;
                self.file_sync.last_disk_hash = hash;
                self.file_sync.saved_text_generation = saved_gen;
                self.file_sync.clear_conflicts();
            }
            for tab in &mut self.general_panel.tabs {
                if let GeneralTabItem::Editor(other) = tab
                    && other.file.as_deref() == Some(p.as_path())
                {
                    other.file_sync.last_disk_mtime = mtime;
                    other.file_sync.last_disk_len = len;
                    other.file_sync.last_disk_hash = hash;
                    other.file_sync.saved_text_generation = saved_gen;
                    other.file_sync.clear_conflicts();
                }
            }
            self.notify_file_event(crate::fileops::FileEventKind::ExternalModified, Some(&p));
        }
        if changed_for_search && self.search_state.is_active {
            self.perform_search(false, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_tab_slot_cycling_wraps_central_and_all_general_tabs() {
        let mut gp = GeneralPanelState::new();
        let md_id = gp.alloc_id();
        let ed_id = gp.alloc_id();
        gp.tabs.push(GeneralTabItem::Markdown(MarkdownTabState::new(
            md_id,
            PathBuf::from("notes.md"),
        )));
        gp.tabs
            .push(GeneralTabItem::Editor(Box::new(DocumentPane::new(ed_id))));
        let total_slots = 1 + gp.tabs.len();

        // Central(0) -> PDF(1) -> Markdown(2) -> Editor(3) -> Central(0)
        assert_eq!(cycle_match_index(0, total_slots, true), 1);
        assert_eq!(cycle_match_index(1, total_slots, true), 2);
        assert_eq!(cycle_match_index(2, total_slots, true), 3);
        assert_eq!(cycle_match_index(3, total_slots, true), 0);
        // Central(0) backward -> Editor(3)
        assert_eq!(cycle_match_index(0, total_slots, false), 3);
    }

    #[test]
    fn build_picker_dir_prunes_empty_dirs_and_filters_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("docs/sub")).unwrap();
        fs::create_dir_all(root.join("empty/nested")).unwrap();
        fs::write(root.join("README.md"), "# hi").unwrap();
        fs::write(root.join("docs/sub/guide.md"), "# guide").unwrap();
        fs::write(root.join("empty/nested/main.tex"), "\\doc").unwrap();

        let md_tree = build_picker_dir(root, &is_markdown_file).unwrap();
        assert_eq!(md_tree.dirs.len(), 1);
        assert_eq!(md_tree.dirs[0].name, "docs");
        assert_eq!(md_tree.dirs[0].dirs[0].name, "sub");
        assert_eq!(md_tree.files.len(), 1);
        assert!(md_tree.files[0].ends_with("README.md"));
    }

    #[test]
    fn optional_pdf_tab_can_be_empty_and_displays_loaded_pdf_name() {
        let mut gp = GeneralPanelState::new();
        assert_eq!(gp.find_pdf_tab(), Some(0));
        gp.tabs.clear();
        gp.clamp_indices();
        assert!(gp.tabs.is_empty());
        assert_eq!(gp.find_pdf_tab(), None);
        assert!(!gp.is_pdf_active());

        assert_eq!(
            pdf_tab_display_name(Some(Path::new("refs/survey.pdf")), Some("main.pdf")),
            "survey.pdf"
        );
        assert_eq!(pdf_tab_display_name(None, Some("paper.pdf")), "paper.pdf");
        assert!(is_pdf_file(Path::new("a/b/Doc.PDF")));
        assert!(!is_pdf_file(Path::new("a/b/notes.md")));
    }

    #[test]
    fn build_picker_dir_excludes_built_pdf_when_filtered() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let built = root.join("main.pdf");
        fs::write(&built, b"%PDF").unwrap();
        fs::write(root.join("other.pdf"), b"%PDF").unwrap();
        fs::write(root.join("notes.md"), "# md").unwrap();

        let filter = |p: &Path| is_pdf_file(p) && !paths_match_tab(p, &built);
        let tree = build_picker_dir(root, &filter).unwrap();
        assert_eq!(tree.files.len(), 1);
        assert!(tree.files[0].ends_with("other.pdf"));
    }
}
