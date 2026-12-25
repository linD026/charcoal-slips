use crate::CCslipsApp;
use crate::fileops::FileOperation;
use crate::ui::panels::{FoldStripButton, PanelSide, render_collapsible_side_panel};
use eframe::egui;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

// Action enum to handle right-clicks and regular clicks
pub enum TreeAction {
    OpenFile(PathBuf),
    OpenInMarkdown(PathBuf),
    OpenInGeneralEditor(PathBuf),
    CreateFile(PathBuf),
    CreateDir(PathBuf),
    Delete(HashSet<PathBuf>),
}

pub fn render_dir_tree(
    ui: &mut egui::Ui,
    path: &Path,
    current_file: &Option<PathBuf>,
) -> Option<TreeAction> {
    let mut action = None;
    let (dirs, files) = crate::fileops::list_sorted_dir_entries(path, None, false);
    if !dirs.is_empty() || !files.is_empty() {
        for d in dirs {
            let name = d
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let header = egui::CollapsingHeader::new(format!("📁 {}", name)).default_open(false);

            let response = header
                .show(ui, |ui| {
                    if let Some(res) = render_dir_tree(ui, &d, current_file) {
                        action = Some(res);
                    }
                })
                .header_response;

            response.context_menu(|ui| {
                if ui.button("📄+ New File Here").clicked() {
                    action = Some(TreeAction::CreateFile(d.clone()));
                    ui.close_menu();
                }
                if ui.button("📁+ New Dir Here").clicked() {
                    action = Some(TreeAction::CreateDir(d.clone()));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("🗑 Delete Directory").clicked() {
                    let mut set = HashSet::new();
                    set.insert(d.clone());
                    action = Some(TreeAction::Delete(set));
                    ui.close_menu();
                }
            });
        }

        for f in files {
            let name = f
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let is_selected = current_file.as_ref() == Some(&f);

            let response = ui.selectable_label(is_selected, format!("📄 {}", name));
            if response.clicked() {
                action = Some(TreeAction::OpenFile(f.clone()));
            }

            response.context_menu(|ui| {
                if ui.button("📄 Open in General Editor").clicked() {
                    action = Some(TreeAction::OpenInGeneralEditor(f.clone()));
                    ui.close_menu();
                }
                if ui.button("📝 Open in Markdown Preview").clicked() {
                    action = Some(TreeAction::OpenInMarkdown(f.clone()));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("🗑 Delete File").clicked() {
                    let mut set = HashSet::new();
                    set.insert(f.clone());
                    action = Some(TreeAction::Delete(set));
                    ui.close_menu();
                }
            });
        }
    }
    action
}

impl CCslipsApp {
    /// Renders the collapsible Workspace Files left panel.
    pub fn render_left_panel(&mut self, ctx: &egui::Context) {
        let mut is_open = self.config.ui.show_left_panel;
        let mut width = self.config.ui.left_panel_width;
        let strip = [
            FoldStripButton {
                icon: "📁",
                tooltip: "Workspace Files",
                active: false,
            },
            FoldStripButton {
                icon: "🔍",
                tooltip: "Find & Replace",
                active: self.search_state.is_active,
            },
        ];

        let res = render_collapsible_side_panel(
            ctx,
            "left_panel",
            PanelSide::Left,
            "Workspace",
            &mut is_open,
            &mut width,
            160.0,
            &strip,
            |_ui| {},
            |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if let Some(action) = render_dir_tree(
                        ui,
                        Path::new(&self.config.build.working_directory),
                        &self.current_file,
                    ) {
                        match action {
                            TreeAction::OpenFile(path) => {
                                let is_md = path
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .is_some_and(|e| e.eq_ignore_ascii_case("md"));
                                if is_md {
                                    self.open_markdown_in_general(path);
                                } else {
                                    self.open_file(path, false);
                                }
                            }
                            TreeAction::OpenInMarkdown(path) => {
                                self.open_markdown_in_general(path);
                            }
                            TreeAction::OpenInGeneralEditor(path) => {
                                self.open_editor_in_general(path);
                            }
                            TreeAction::CreateFile(path) => {
                                self.active_file_op = FileOperation::CreateFile(path);
                                self.file_op_input.clear();
                            }
                            TreeAction::CreateDir(path) => {
                                self.active_file_op = FileOperation::CreateDir(path);
                                self.file_op_input.clear();
                            }
                            TreeAction::Delete(path) => {
                                self.active_file_op = FileOperation::Delete(path);
                            }
                        }
                    }
                });
            },
        );

        self.config.ui.show_left_panel = is_open;
        self.config.ui.left_panel_width = width;
        if res.strip_clicked == Some(1) {
            self.search_state.is_active = !self.search_state.is_active;
            if self.search_state.is_active {
                self.search_state.focus_find = true;
            }
        }
        if res.toggled {
            self.editor.center_on_cursor();
            self.save_config();
        }
    }
}
