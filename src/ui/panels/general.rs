//! Generalized middle-right panel with dynamic tabs.
//!
//! Always pins the built PDF tab first (`[main.pdf 🔄]`), supports opening multiple
//! `Markdown` preview and `Editor` tabs from the `[+]` dropdown or Workspace tree
//! (`[src/intro.tex ×]`), shares backing [`crate::editor::SharedBuffer`]s for split
//! views, and supports swapping the Central file with the active General Editor tab.

use crate::CCslipsApp;
use crate::config::parse_hex;
use crate::editor::vertical::{apply_alt_drag_update_for, handle_vertical_edit_input_for};
use crate::fileops::FileEventKind;
use crate::fileops::workspace::{collect_workspace_files, sort_paths_by_workspace_priority};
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
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};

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
    Editor(DocumentPane),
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
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    /// Ensures the pinned PDF tab remains valid at index `0` and `active_idx` is in bounds.
    fn clamp_indices(&mut self) {
        if self.tabs.is_empty() {
            self.tabs.push(GeneralTabItem::Pdf);
        }
        if self.active_idx >= self.tabs.len() {
            self.active_idx = self.tabs.len() - 1;
        }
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
            GeneralTabItem::Editor(pane) => pane.file.as_deref() == Some(path),
            _ => false,
        })
    }

    /// Returns `true` if `path` is already open in any Markdown preview tab.
    pub fn find_markdown_tab(&self, path: &Path) -> Option<usize> {
        self.tabs.iter().position(|t| match t {
            GeneralTabItem::Markdown(md) => md.path == path,
            _ => false,
        })
    }
}

fn is_text_editable_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return true;
    };
    !matches!(
        ext.to_ascii_lowercase().as_str(),
        "pdf" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "zip" | "gz" | "tar"
            | "so" | "dylib" | "dll" | "exe" | "o" | "a" | "synctex" | "dvi" | "aux" | "fls"
            | "fdb_latexmk"
    )
}

fn pdf_tab_display_name(pdf_path_cfg: Option<&str>) -> String {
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

        if self.current_file.as_deref() == Some(path.as_path()) {
            let shared = self.editor.shared_buffer();
            pane.editor.attach_shared_buffer(shared);
            pane.file = Some(path);
            pane.file_sync.last_disk_mtime = self.file_sync.last_disk_mtime;
            pane.file_sync.last_disk_len = self.file_sync.last_disk_len;
            pane.file_sync.last_disk_hash = self.file_sync.last_disk_hash;
            pane.file_sync.saved_text_generation = self.file_sync.saved_text_generation;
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

        self.general_panel.tabs.push(GeneralTabItem::Editor(pane));
        self.general_panel.active_idx = self.general_panel.tabs.len() - 1;
        self.general_panel.focused_editor = FocusedEditor::General;
        self.general_panel.focus_on_general_panel = true;
        true
    }

    /// Saves the General Editor tab at `tab_idx` without triggering a LaTeX build.
    pub fn save_general_editor_at(&mut self, tab_idx: usize) -> bool {
        let Some(GeneralTabItem::Editor(pane)) = self.general_panel.tabs.get_mut(tab_idx) else {
            return false;
        };
        let Some(path) = pane.file.clone() else {
            return false;
        };
        if pane.file_sync.external_state != crate::fileops::ExternalFileState::Clean {
            return false;
        }

        let content = pane.editor.flat_text().to_string();
        let text_gen = pane.editor.text_generation();
        let shares_central = pane.editor.shares_buffer_with(&self.editor);

        match fs::write(&path, &content) {
            Ok(()) => {
                pane.file_sync.record_snapshot(&path, &content, text_gen);
                if shares_central {
                    self.file_sync.record_snapshot(&path, &content, text_gen);
                }
                self.append_log(&format!("[FILE] Saved (General): {}", path.display()));
                if path == self.config_path || path.file_name() == self.config_path.file_name() {
                    self.sync_config_from_disk_if_modified(None);
                }
                self.notify_file_event(FileEventKind::Saved, Some(&path));
                true
            }
            Err(err) => {
                self.append_log(&format!("[ERROR] Save Failed (General): {}", err));
                false
            }
        }
    }

    /// Closes tab `tab_idx` in the General Panel (index `0`, the pinned PDF tab, cannot be closed).
    pub fn close_general_tab(&mut self, tab_idx: usize) -> bool {
        if tab_idx == 0 || tab_idx >= self.general_panel.tabs.len() {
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

        self.general_panel.tabs.remove(tab_idx);
        if self.general_panel.active_idx >= self.general_panel.tabs.len() {
            self.general_panel.active_idx = self.general_panel.tabs.len() - 1;
        }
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
        let next_slot = crate::ui::panels::cycle_match_index(cur_slot, total_slots, forward);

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

        self.editor.center_on_cursor();
        pane.editor.center_on_cursor();
        let general_name = pane
            .file
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(none)".to_string());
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
        let mut body_open_ed_req: Option<PathBuf> = None;

        // Snapshot header data before entering the panel closures so the body closure
        // can borrow `&mut self` exclusively.
        let palette = UiPalette::from_app(self);
        let wd_buf = PathBuf::from(&self.config.build.working_directory);
        let pdf_name = pdf_tab_display_name(self.config.build.pdf_path.as_deref());
        let active_tab_snapshot = self.general_panel.active_idx;
        let tab_headers: Vec<_> = self
            .general_panel
            .tabs
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(|(idx, item)| match item {
                GeneralTabItem::Pdf => None,
                GeneralTabItem::Markdown(md) => Some((idx, true, md.path.clone(), false, crate::fileops::ExternalFileState::Clean)),
                GeneralTabItem::Editor(pane) => pane.file.as_ref().map(|p| {
                    (idx, false, p.clone(), pane.is_dirty(), pane.file_sync.external_state)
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
            |ui| {
                let wd = wd_buf.as_path();

                egui::ScrollArea::horizontal()
                    .id_source("general_panel_tab_strip")
                    .auto_shrink([true, true])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;

                            // Pinned PDF tab: `[main.pdf 🔄]`
                            let is_pdf_sel = active_tab_snapshot == 0;
                            let pdf_fill = if is_pdf_sel {
                                palette.assistant_bg
                            } else {
                                palette.panel_bg
                            };
                            let pdf_stroke = if is_pdf_sel {
                                palette.info
                            } else {
                                palette.assistant_border
                            };
                            let pdf_fg = if is_pdf_sel {
                                palette.body
                            } else {
                                palette.muted
                            };
                            egui::Frame::none()
                                .fill(pdf_fill)
                                .stroke(egui::Stroke::new(1.0, pdf_stroke))
                                .rounding(4.0)
                                .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    egui::RichText::new(format!("📄 {}", pdf_name))
                                                        .color(pdf_fg),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_text("PDF Preview")
                                            .clicked()
                                        {
                                            select_tab = Some(0);
                                        }
                                        if ui
                                            .small_button("🔄")
                                            .on_hover_text("Reload Built PDF (Ctrl+R)")
                                            .clicked()
                                        {
                                            reload_pdf = true;
                                        }
                                    });
                                });

                            // Dynamic tabs (`Markdown` and `Editor`).
                            for (idx, is_md, path, is_dirty, ext_state) in &tab_headers {
                                let is_active = active_tab_snapshot == *idx;
                                if *is_md {
                                    let label = format_workspace_rel_label(wd, path);
                                    let fill = if is_active {
                                        palette.assistant_bg
                                    } else {
                                        palette.panel_bg
                                    };
                                    let stroke = if is_active {
                                        palette.info
                                    } else {
                                        palette.assistant_border
                                    };
                                    let fg = if is_active {
                                        palette.body
                                    } else {
                                        palette.muted
                                    };
                                    egui::Frame::none()
                                        .fill(fill)
                                        .stroke(egui::Stroke::new(1.0, stroke))
                                        .rounding(4.0)
                                        .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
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
                                                    .small_button("×")
                                                    .on_hover_text("Close tab")
                                                    .clicked()
                                                {
                                                    close_tab = Some(*idx);
                                                }
                                            });
                                        });
                                } else {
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

                            // `[+]` dropdown to add Markdown or Editor tabs from the workspace.
                            ui.menu_button("+", |ui| {
                                ui.set_min_width(180.0);
                                ui.menu_button("📝 Markdown", |ui| {
                                    let mut md_files =
                                        collect_workspace_files(wd, Some(&["md"]), &[]);
                                    sort_paths_by_workspace_priority(wd, &mut md_files);
                                    if md_files.is_empty() {
                                        ui.label(
                                            egui::RichText::new("No .md files in workspace")
                                                .weak(),
                                        );
                                    } else {
                                        egui::ScrollArea::vertical()
                                            .max_height(300.0)
                                            .show(ui, |ui| {
                                                for p in md_files {
                                                    let label = format_workspace_rel_label(wd, &p);
                                                    if ui.button(label).clicked() {
                                                        open_md_req = Some(p);
                                                        ui.close_menu();
                                                    }
                                                }
                                            });
                                    }
                                });
                                ui.menu_button("📄 Editor", |ui| {
                                    let mut files = collect_workspace_files(wd, None, &[]);
                                    files.retain(|p| is_text_editable_file(p));
                                    sort_paths_by_workspace_priority(wd, &mut files);
                                    if files.is_empty() {
                                        ui.label(
                                            egui::RichText::new("No files in workspace").weak(),
                                        );
                                    } else {
                                        egui::ScrollArea::vertical()
                                            .max_height(300.0)
                                            .show(ui, |ui| {
                                                for p in files {
                                                    let label = format_workspace_rel_label(wd, &p);
                                                    if ui.button(label).clicked() {
                                                        open_ed_req = Some(p);
                                                        ui.close_menu();
                                                    }
                                                }
                                            });
                                    }
                                });
                            })
                            .response
                            .on_hover_text("Open Markdown or Editor tab");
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
                        let live_snapshot = self.read_live_buffer_for_path(&target_path);
                        let is_live = live_snapshot.is_some();
                        let md_action = match &mut self.general_panel.tabs[active_idx] {
                            GeneralTabItem::Markdown(md) => {
                                let live_ref = live_snapshot
                                    .as_ref()
                                    .map(|(g, s)| (*g, s.as_str()));
                                md.refresh(live_ref);
                                render_markdown_tab(ui, md, &palette, font_size, is_live)
                            }
                            _ => MarkdownTabAction::None,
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
                    None => {}
                }
            },
        );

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
            self.reload_built_pdf(ctx);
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
    }

    fn read_live_buffer_for_path(&mut self, path: &Path) -> Option<(u64, String)> {
        if self.current_file.as_deref() == Some(path) {
            let text_gen = self.editor.text_generation();
            return Some((text_gen, self.editor.flat_text().to_string()));
        }
        for tab in &mut self.general_panel.tabs {
            if let GeneralTabItem::Editor(pane) = tab
                && pane.file.as_deref() == Some(path)
            {
                let text_gen = pane.editor.text_generation();
                return Some((text_gen, pane.editor.flat_text().to_string()));
            }
        }
        None
    }

    fn render_general_editor_tab_body(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        tab_idx: usize,
    ) {
        let active_theme = self.config.ui.active_theme().clone();
        let gutter_color = parse_hex(&active_theme.ui.gutter_text);
        let editor_selection_bg = parse_hex(&active_theme.ui.editor_selection_bg);
        let cursor_color = parse_hex(&active_theme.ui.cursor);
        let c_err = parse_hex(&active_theme.terminal.error);
        let c_succ = parse_hex(&active_theme.terminal.success);
        let c_info = parse_hex(&active_theme.terminal.info);
        let font_size = self.config.editor.font_size;
        let dark_mode = self.config.ui.dark_mode;
        let label_cmds = self.config.editor.label_cmds.clone();

        let toggle_vc = if self.general_panel.focused_editor == FocusedEditor::General {
            self.shortcuts
                .check_action(ctx, crate::shortcuts::AppAction::ToggleVerticalEdit)
        } else {
            false
        };

        let mut vc_log: Option<&'static str> = None;
        let mut changed_for_search = false;

        if let Some(GeneralTabItem::Editor(pane)) = self.general_panel.tabs.get_mut(tab_idx) {
            match render_deleted_file_notice_bar(ui, &pane.file_sync, c_err) {
                DeletedNoticeAction::Recreate => {
                    self.save_general_editor_at(tab_idx);
                }
                DeletedNoticeAction::Dismiss => {
                    if let Some(GeneralTabItem::Editor(p)) =
                        self.general_panel.tabs.get_mut(tab_idx)
                    {
                        p.file_sync.clear_conflicts();
                    }
                }
                DeletedNoticeAction::None => {}
            }
        }

        let Some(GeneralTabItem::Editor(pane)) = self.general_panel.tabs.get_mut(tab_idx) else {
            return;
        };
        let editor_id = pane.editor_id();
        let _ = render_conflict_bottom_bar(
            ui,
            egui::Id::new(("general_conflict_bar", pane.id)),
            &pane.file_sync,
            c_info,
        );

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

        let hide_caret = pane.vertical_cursor.is_some();
        let frame_res = render_editor_with_conflicts(
            ui,
            editor_id,
            &mut pane.editor,
            &mut pane.file_sync,
            font_size,
            dark_mode,
            &active_theme.syntax,
            &label_cmds,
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
        if frame_res.output.has_focus
            || frame_res.output.response.clicked()
            || frame_res.output.response.drag_started()
        {
            self.general_panel.focused_editor = FocusedEditor::General;
            self.general_panel.focus_on_general_panel = true;
        }

        let mut alt_log = apply_alt_drag_update_for(
            ctx,
            editor_id,
            frame_res.output.alt_drag,
            &mut pane.editor,
            &mut pane.vertical_cursor,
            &mut pane.last_vc_action_time,
        );
        if frame_res.output.response.clicked()
            && frame_res.output.alt_drag.is_none()
            && pane.vertical_cursor.is_some()
        {
            pane.vertical_cursor = None;
            alt_log = Some("[SYSTEM] Vertical edit mode deactivated.");
        }

        render_vertical_cursors_for(
            ui,
            &mut pane.editor,
            pane.vertical_cursor,
            pane.last_vc_action_time,
            &mut pane.scroll_to_vc,
            cursor_color,
            &frame_res.output,
        );

        if frame_res.output.changed {
            changed_for_search = true;
            apply_sync_env_edits_for(&mut pane.editor, &frame_res.output);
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
        render_bracket_matches_for(
            ui,
            &mut pane.editor,
            parse_hex(&active_theme.syntax.bracket),
            &frame_res.output,
        );

        if let Some(msg) = vc_log.or(alt_log) {
            self.append_log(msg);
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
        gp.tabs
            .push(GeneralTabItem::Markdown(MarkdownTabState::new(
                md_id,
                PathBuf::from("notes.md"),
            )));
        gp.tabs
            .push(GeneralTabItem::Editor(DocumentPane::new(ed_id)));
        let total_slots = 1 + gp.tabs.len();

        // Central(0) -> PDF(1) -> Markdown(2) -> Editor(3) -> Central(0)
        assert_eq!(crate::ui::panels::cycle_match_index(0, total_slots, true), 1);
        assert_eq!(crate::ui::panels::cycle_match_index(1, total_slots, true), 2);
        assert_eq!(crate::ui::panels::cycle_match_index(2, total_slots, true), 3);
        assert_eq!(crate::ui::panels::cycle_match_index(3, total_slots, true), 0);
        // Central(0) backward -> Editor(3)
        assert_eq!(
            crate::ui::panels::cycle_match_index(0, total_slots, false),
            3
        );
    }
}
