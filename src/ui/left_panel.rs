use crate::CCslipsApp;
use crate::fileops::FileOperation;
use crate::ui::panel::{FoldStripButton, PanelSide, render_collapsible_side_panel};
use eframe::egui;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

// Action enum to handle right-clicks and regular clicks
pub enum TreeAction {
    OpenFile(PathBuf),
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
    if let Ok(entries) = fs::read_dir(path) {
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .starts_with('.')
            {
                continue;
            }
            if p.is_dir() {
                dirs.push(p);
            } else {
                files.push(p);
            }
        }
        dirs.sort();
        files.sort();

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
    /// Renders the collapsible Workspace / Search-and-Replace left panel.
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
                if self.search_state.is_active {
                    egui::TopBottomPanel::bottom("search_replace_panel")
                        .resizable(false)
                        .show_inside(ui, |ui| {
                            ui.add_space(4.0);
                            self.render_search_replace_panel(ui);
                            ui.add_space(4.0);
                        });
                }

                egui::CentralPanel::default().show_inside(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if let Some(action) = render_dir_tree(
                            ui,
                            Path::new(&self.config.build.working_directory),
                            &self.current_file,
                        ) {
                            match action {
                                TreeAction::OpenFile(path) => self.open_file(path, false),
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
                });
            },
        );

        self.config.ui.show_left_panel = is_open;
        self.config.ui.left_panel_width = width;
        if res.strip_clicked == Some(1) {
            self.search_state.is_active = true;
            self.search_state.focus_find = true;
        }
        if res.toggled {
            self.save_config();
        }
    }
}
