use crate::CCslipsApp;
use crate::fileops::{FileOperation, list_sorted_dir_entries};
use eframe::egui;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

// Renders a checkbox tree for the delete modal
pub fn render_delete_tree(ui: &mut egui::Ui, path: &Path, selected: &mut HashSet<PathBuf>) {
    let (dirs, files) = list_sorted_dir_entries(path, None, false);
    if !dirs.is_empty() || !files.is_empty() {
        for d in dirs {
            let name = d
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            ui.horizontal(|ui| {
                let mut is_checked = selected.contains(&d);
                if ui.checkbox(&mut is_checked, "").clicked() {
                    if is_checked {
                        selected.insert(d.clone());
                    } else {
                        selected.remove(&d);
                    }
                }
                egui::CollapsingHeader::new(format!("📁 {}", name))
                    .default_open(false)
                    .show(ui, |ui| {
                        render_delete_tree(ui, &d, selected);
                    });
            });
        }
        for f in files {
            let name = f
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            ui.horizontal(|ui| {
                let mut is_checked = selected.contains(&f);
                if ui
                    .checkbox(&mut is_checked, format!("📄 {}", name))
                    .clicked()
                {
                    if is_checked {
                        selected.insert(f.clone());
                    } else {
                        selected.remove(&f);
                    }
                }
            });
        }
    }
}

// Renders a radio-button tree for selecting a target directory
pub fn render_select_dir_tree(ui: &mut egui::Ui, path: &Path, selected: &mut PathBuf) {
    let (dirs, _) = list_sorted_dir_entries(path, None, false);
    for d in dirs {
        let name = d
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        ui.horizontal(|ui| {
            if ui.radio(*selected == d, "").clicked() {
                *selected = d.clone();
            }
            egui::CollapsingHeader::new(format!("📁 {}", name))
                .default_open(false)
                .show(ui, |ui| {
                    render_select_dir_tree(ui, &d, selected);
                });
        });
    }
}

impl CCslipsApp {
    // Renders the Help window overlay floating on top of the UI
    pub fn render_help_window(&mut self, ctx: &egui::Context) {
        let mut is_open = self.show_help_window;

        crate::ui::windows::floating_window(ctx, "❓ Keyboard Shortcuts & Help")
            .open(&mut is_open)
            .default_width(450.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Global Shortcuts");
                    ui.separator();
                    egui::Grid::new("global_shortcuts_grid").num_columns(2).spacing([40.0, 8.0]).striped(true).show(ui, |ui| {
                        for shortcut in &self.shortcuts.global {
                            ui.label(egui::RichText::new(shortcut.display_string()).strong());
                            ui.label(shortcut.help);
                            ui.end_row();
                        }
                    });
                    ui.add_space(20.0);

                    ui.heading("Editor Shortcuts");
                    ui.separator();
                    egui::Grid::new("editor_shortcuts_grid").num_columns(2).spacing([40.0, 8.0]).striped(true).show(ui, |ui| {
                        for shortcut in &self.shortcuts.editor {
                            ui.label(egui::RichText::new(shortcut.display_string()).strong());
                            ui.label(shortcut.help);
                            ui.end_row();
                        }
                    });

                    ui.add_space(20.0);

                    // Vim Vertical Mode Tutorial
                    ui.group(|ui| {
                        ui.heading("💡 How to use Vertical Edit Mode");
                        ui.separator();
                        ui.label("Vertical Edit mode allows you to edit multiple lines of code simultaneously (Vim-style block selection).");
                        ui.add_space(8.0);
                        ui.horizontal(|ui| { ui.label(egui::RichText::new("1.").strong()); ui.label("Move your cursor to the starting position."); });
                        ui.horizontal(|ui| { ui.label(egui::RichText::new("2.").strong()); ui.label("Hold"); ui.label(egui::RichText::new("Alt + Drag").strong().code()); ui.label("across lines, or press"); ui.label(egui::RichText::new("Alt + V").strong().code()); ui.label("to drop the anchor cursor."); });
                        ui.horizontal(|ui| { ui.label(egui::RichText::new("3.").strong()); ui.label("Use the"); ui.label(egui::RichText::new("Up").strong().code()); ui.label("and"); ui.label(egui::RichText::new("Down").strong().code()); ui.label("arrow keys to expand the block."); });
                        ui.horizontal(|ui| { ui.label(egui::RichText::new("4.").strong()); ui.label("Begin typing to push text to all lines simultaneously."); });
                        ui.horizontal(|ui| { ui.label(egui::RichText::new("5.").strong()); ui.label("Press"); ui.label(egui::RichText::new("Escape").strong().code()); ui.label("or click anywhere to return to normal editing."); });
                    });

                    ui.add_space(12.0);

                    ui.group(|ui| {
                        ui.heading("🔍 Navigation, Hover & Autocomplete");
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("1.").strong());
                            ui.label("Vim Tag Stack: Press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + ]").strong().code());
                            ui.label("or");
                            ui.label(egui::RichText::new("Ctrl/Cmd + Enter").strong().code());
                            ui.label("on a");
                            ui.label(egui::RichText::new("\\cite").strong().code());
                            ui.label("/");
                            ui.label(egui::RichText::new("\\ref").strong().code());
                            ui.label("/");
                            ui.label(egui::RichText::new("\\macro").strong().code());
                            ui.label("/");
                            ui.label(egui::RichText::new("\\gls").strong().code());
                            ui.label("/");
                            ui.label(egui::RichText::new("\\input").strong().code());
                            ui.label("to jump to its definition; press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + T").strong().code());
                            ui.label("to jump back.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("2.").strong());
                            ui.label("Live Hover Cards: Hover a specific key inside");
                            ui.label(egui::RichText::new("\\cite{B, A, C}").strong().code());
                            ui.label("or");
                            ui.label(egui::RichText::new("\\ref{...}").strong().code());
                            ui.label("to inspect that entry, or hover");
                            ui.label(egui::RichText::new("\\cite{").strong().code());
                            ui.label("/");
                            ui.label(egui::RichText::new("\\ref{").strong().code());
                            ui.label("to list all entries. Hover");
                            ui.label(egui::RichText::new("\\label{...}").strong().code());
                            ui.label("to browse clickable references.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("3.").strong());
                            ui.label("Autocomplete: Use");
                            ui.label(egui::RichText::new("Up / Down").strong().code());
                            ui.label("to select,");
                            ui.label(egui::RichText::new("Tab / Enter").strong().code());
                            ui.label("to insert,");
                            ui.label(egui::RichText::new("Ctrl/Cmd + Enter").strong().code());
                            ui.label("to jump to definition, and");
                            ui.label(egui::RichText::new("Esc").strong().code());
                            ui.label("to close.");
                        });
                    });

                    ui.add_space(12.0);

                    ui.group(|ui| {
                        ui.heading("📄 PDF Reader & Editor Sync");
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("1.").strong());
                            ui.label("Inverse Sync:");
                            ui.label(egui::RichText::new("Double-click").strong().code());
                            ui.label("any word in the PDF to jump to its LaTeX source (SyncTeX when available, or section-first text fallback).");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("2.").strong());
                            ui.label("Zoom & Search: Use");
                            ui.label(egui::RichText::new("Ctrl/Cmd + Scroll").strong().code());
                            ui.label("over the PDF to zoom at the cursor while keeping your position. Press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + F").strong().code());
                            ui.label("while hovering the PDF to search inside it.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("3.").strong());
                            ui.label("Text Selection: Click and drag in the PDF to select text, then press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + C").strong().code());
                            ui.label("to copy.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("4.").strong());
                            ui.label("Build & Reload: Press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + S").strong().code());
                            ui.label("to save, build, and reload the PDF, or");
                            ui.label(egui::RichText::new("Ctrl/Cmd + R").strong().code());
                            ui.label("to reload the built PDF directly.");
                        });
                    });

                    ui.add_space(12.0);

                    ui.group(|ui| {
                        ui.heading("🛠 Panels, Perf & Memory Monitor");
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("1.").strong());
                            ui.label("Panels & Settings: Fold or expand side/PDF panels from their headers. Open");
                            ui.label(egui::RichText::new("Settings").strong().code());
                            ui.label("(top-left) to edit and reload config.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("2.").strong());
                            ui.label("Perf & Monitor Tabs: Use");
                            ui.label(egui::RichText::new("⚡ Perf").strong().code());
                            ui.label("to record/pause frame timings and export reports, and");
                            ui.label(egui::RichText::new("Monitor").strong().code());
                            ui.label("to inspect or clean up cached buffers and GPU textures.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("3.").strong());
                            ui.label("External File Edits: Checked on close, file switch, exit, and save. Clean buffers auto-reload (undoable with");
                            ui.label(egui::RichText::new("Ctrl/Cmd + Z").strong().code());
                            ui.label("). If you have unsaved edits, closing pauses and each changed block opens inline with");
                            ui.label(egui::RichText::new("Apply").strong().code());
                            ui.label("/");
                            ui.label(egui::RichText::new("Discard").strong().code());
                            ui.label("and a bottom");
                            ui.label(egui::RichText::new("< / >").strong().code());
                            ui.label("navigator banner.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("4.").strong());
                            ui.label("AI Index Agent: Select text and press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + I").strong().code());
                            ui.label("to run grammar/transition checks with automatic comment-stripped");
                            ui.label(egui::RichText::new("grep_para").strong().code());
                            ui.label("context. Expand");
                            ui.label(egui::RichText::new("Steps & Debug Details").strong().code());
                            ui.label("to inspect reasoning, tool calls, and token usage.");
                        });
                    });
                });
            });

        self.show_help_window = is_open;
    }

    pub fn render_file_operation_modal(&mut self, ctx: &egui::Context) {
        if self.active_file_op == FileOperation::None {
            return;
        }

        let mut is_open = true;
        let mut trigger_execute = false;
        let mut trigger_cancel = false;

        let mut current_op = std::mem::replace(&mut self.active_file_op, FileOperation::None);

        let title = match &current_op {
            FileOperation::CreateFile(_) => "📄 Create New File",
            FileOperation::CreateDir(_) => "📁 Create New Directory",
            FileOperation::Delete(_) => "🗑 Select Items to Delete",
            FileOperation::None => "",
        };

        crate::ui::windows::floating_window(ctx, title)
            .default_size([450.0, 400.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .open(&mut is_open)
            .show(ctx, |ui| match &mut current_op {
                FileOperation::CreateFile(path) | FileOperation::CreateDir(path) => {
                    egui::TopBottomPanel::bottom("create_bottom_panel")
                        .resizable(false)
                        .frame(egui::Frame::none())
                        .show_inside(ui, |ui| {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.label("Name:");
                                let response = ui.add(
                                    egui::TextEdit::singleline(&mut self.file_op_input)
                                        .desired_width(f32::INFINITY),
                                );
                                response.request_focus();
                                if response.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    trigger_execute = true;
                                }
                            });
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if ui.button("Create").clicked() {
                                    trigger_execute = true;
                                }
                                if ui.button("Cancel").clicked() {
                                    trigger_cancel = true;
                                }
                            });
                        });

                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show_inside(ui, |ui| {
                            ui.label(egui::RichText::new("Target Directory:").strong());
                            let working_dir = PathBuf::from(&self.config.build.working_directory);
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if ui
                                            .radio(*path == working_dir, "📁 (Workspace Root)")
                                            .clicked()
                                        {
                                            *path = working_dir.clone();
                                        }
                                    });
                                    ui.indent("dir_tree", |ui| {
                                        render_select_dir_tree(ui, &working_dir, path);
                                    });
                                });
                        });
                }
                FileOperation::Delete(selected) => {
                    egui::TopBottomPanel::bottom("delete_bottom_panel")
                        .resizable(false)
                        .frame(egui::Frame::none())
                        .show_inside(ui, |ui| {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                let btn_text = format!("🗑 Delete ({})", selected.len());
                                let del_btn = ui.add_enabled(
                                    !selected.is_empty(),
                                    egui::Button::new(
                                        egui::RichText::new(btn_text).color(egui::Color32::RED),
                                    ),
                                );
                                if del_btn.clicked() {
                                    trigger_execute = true;
                                }
                                if ui.button("Cancel").clicked() {
                                    trigger_cancel = true;
                                }
                            });
                        });

                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show_inside(ui, |ui| {
                            ui.label(
                                "Select the files and directories you want to permanently delete:",
                            );
                            ui.add_space(8.0);
                            let working_dir = PathBuf::from(&self.config.build.working_directory);
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    render_delete_tree(ui, &working_dir, selected);
                                });
                        });
                }
                FileOperation::None => {}
            });

        self.active_file_op = current_op;

        if trigger_execute {
            self.execute_file_operation();
        } else if !is_open || trigger_cancel {
            self.active_file_op = FileOperation::None;
        }
    }
}
