use crate::CCslipsApp;
use crate::fileops::{FileOperation, list_sorted_dir_entries};
use eframe::egui;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

// Renders a checkbox tree for the delete modal
pub fn render_delete_tree(
    ui: &mut egui::Ui,
    path: &Path,
    selected: &mut HashSet<PathBuf>,
    citadel: Option<&crate::ui::theme::ResolvedCitadel>,
) {
    let listed = list_sorted_dir_entries(path, None, false);
    let (dirs, files) = &*listed;
    if !dirs.is_empty() || !files.is_empty() {
        for d in dirs {
            let name = d
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            ui.horizontal(|ui| {
                let mut is_checked = selected.contains(d);
                if crate::ui::theme::controls::themed_checkbox(ui, &mut is_checked, "", citadel)
                    .clicked()
                {
                    if is_checked {
                        selected.insert(d.clone());
                    } else {
                        selected.remove(d);
                    }
                }
                egui::CollapsingHeader::new(format!("📁 {}", name))
                    .default_open(false)
                    .show(ui, |ui| {
                        render_delete_tree(ui, d, selected, citadel);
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
                let mut is_checked = selected.contains(f);
                if crate::ui::theme::controls::themed_checkbox(
                    ui,
                    &mut is_checked,
                    format!("📄 {}", name),
                    citadel,
                )
                .clicked()
                {
                    if is_checked {
                        selected.insert(f.clone());
                    } else {
                        selected.remove(f);
                    }
                }
            });
        }
    }
}

// Renders a radio-button tree for selecting a target directory
pub fn render_select_dir_tree(ui: &mut egui::Ui, path: &Path, selected: &mut PathBuf) {
    let listed = list_sorted_dir_entries(path, None, false);
    for d in &listed.0 {
        let name = d
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        ui.horizontal(|ui| {
            if ui.radio(*selected == *d, "").clicked() {
                *selected = d.clone();
            }
            egui::CollapsingHeader::new(format!("📁 {}", name))
                .default_open(false)
                .show(ui, |ui| {
                    render_select_dir_tree(ui, d, selected);
                });
        });
    }
}

impl CCslipsApp {
    // Renders the Help window overlay floating on top of the UI
    pub fn render_help_window(&mut self, ctx: &egui::Context) {
        let mut is_open = self.show_help_window;
        let filter_id = egui::Id::new("help_shortcut_filter");
        let mut filter_text = ctx
            .data_mut(|d| d.get_temp::<String>(filter_id))
            .unwrap_or_default();

        let citadel = crate::ui::theme::UiPalette::from_app(self).citadel;
        crate::ui::windows::floating_window(ctx, "❓ Keyboard Shortcuts & Help")
            .open(&mut is_open)
            .default_width(560.0)
            .default_height(560.0)
            .show(ctx, |ui| {
                crate::ui::theme::windows::with_window_backdrop(
                    ui,
                    citadel.as_ref(),
                    |ui| {
                // Quick shortcut filter bar (ephemeral UI temp state).
                let mut filter_changed = false;
                ui.horizontal(|ui| {
                    ui.label("Filter:");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !filter_text.is_empty()
                            && ui
                                .small_button("×")
                                .on_hover_text("Clear filter")
                                .clicked()
                        {
                            filter_text.clear();
                            filter_changed = true;
                        }
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut filter_text)
                                .hint_text("Search shortcuts (e.g. PDF, tag, Page, Save)...")
                                .desired_width(ui.available_width().max(120.0)),
                        );
                        filter_changed |= resp.changed();
                    });
                });
                if filter_changed {
                    ctx.data_mut(|d| d.insert_temp(filter_id, filter_text.clone()));
                }
                let q = filter_text.trim();
                ui.add_space(6.0);

                egui::ScrollArea::vertical().show(ui, |ui| {
                    let render_shortcut_table = |ui: &mut egui::Ui, id: &str, title: &str, list: &[crate::shortcuts::ShortcutDef]| {
                        let matched: Vec<_> = list
                            .iter()
                            .filter(|s| {
                                q.is_empty()
                                    || crate::text_diff::contains_ci_ascii(s.help, q)
                                    || crate::text_diff::contains_ci_ascii(&s.display_string(), q)
                            })
                            .collect();
                        if matched.is_empty() && !q.is_empty() {
                            return;
                        }
                        ui.heading(title);
                        ui.separator();
                        egui::Grid::new(id)
                            .num_columns(2)
                            .spacing([28.0, 6.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for shortcut in matched {
                                    ui.label(egui::RichText::new(shortcut.display_string()).strong().code());
                                    ui.label(shortcut.help);
                                    ui.end_row();
                                }
                            });
                        ui.add_space(14.0);
                    };

                    render_shortcut_table(ui, "global_shortcuts_grid", "Global Shortcuts", &self.shortcuts.global);
                    render_shortcut_table(ui, "editor_shortcuts_grid", "Editor Shortcuts", &self.shortcuts.editor);

                    // General Panel, Split View & Markdown Preview
                    crate::ui::theme::windows::modal_section_frame(ui, citadel.as_ref()).show(ui, |ui| {
                        ui.heading("General Panel, Split View & Markdown");
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("1.").strong());
                            ui.label("Dynamic Tabs: The middle-right General Panel pins");
                            ui.label(egui::RichText::new("[main.pdf]").strong().code());
                            ui.label("(with reload button) first. Click");
                            ui.label(egui::RichText::new("+").strong().code());
                            ui.label("to browse the workspace directory tree and open");
                            ui.label(egui::RichText::new("Markdown").strong().code());
                            ui.label("previews or additional");
                            ui.label(egui::RichText::new("Editor").strong().code());
                            ui.label("tabs. Close tabs with");
                            ui.label(egui::RichText::new("×").strong().code());
                            ui.label(".");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("2.").strong());
                            ui.label("Switching & Swapping: Press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + PageUp / PageDown").strong().code());
                            ui.label("to cycle across Central and all General Panel tabs. Click");
                            ui.label(egui::RichText::new("<-> Swap").strong().code());
                            ui.label("in the top toolbar to swap Central with the active General Editor tab.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("3.").strong());
                            ui.label("Focus-Aware Shortcuts:");
                            ui.label(egui::RichText::new("Ctrl/Cmd + S").strong().code());
                            ui.label("saves the focused pane (Central also triggers build; General saves without building).");
                            ui.label(egui::RichText::new("Ctrl/Cmd + W").strong().code());
                            ui.label("closes the focused file/tab (or the app if none are open).");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("4.").strong());
                            ui.label("Live Split View: Opening the same file in Central and a General Editor tab shares one live text buffer while keeping independent cursors, scroll positions, and line wrap widths.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("5.").strong());
                            ui.label("Markdown Preview: Clicking a");
                            ui.label(egui::RichText::new(".md").strong().code());
                            ui.label("file opens it in Markdown preview (nested");
                            ui.label(egui::RichText::new(">").strong().code());
                            ui.label("blockquotes, nested lists, task checkboxes, and");
                            ui.label(egui::RichText::new("$...$ / $$...$$").strong().code());
                            ui.label("LaTeX math). Mirrors open buffers live or auto-reloads from disk; click");
                            ui.label(egui::RichText::new("Edit").strong().code());
                            ui.label("to open it in a General Editor tab.");
                        });
                    });

                    ui.add_space(12.0);

                    // Vim Vertical Mode Tutorial
                    crate::ui::theme::windows::modal_section_frame(ui, citadel.as_ref()).show(ui, |ui| {
                        ui.heading("💡 How to use Vertical Edit Mode");
                        ui.separator();
                        ui.label("Edit multiple lines simultaneously at the same column (works in both Central and General Editor tabs).");
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| { ui.label(egui::RichText::new("1.").strong()); ui.label("Enter via"); ui.label(egui::RichText::new("Alt + Click").strong().code()); ui.label(","); ui.label(egui::RichText::new("Alt + Drag").strong().code()); ui.label("across lines, or"); ui.label(egui::RichText::new("Alt + V").strong().code()); ui.label("."); });
                        ui.horizontal_wrapped(|ui| { ui.label(egui::RichText::new("2.").strong()); ui.label("Expand or move the block with"); ui.label(egui::RichText::new("Up / Down / Left / Right").strong().code()); ui.label("(column is preserved across shorter or blank lines while dragging)."); });
                        ui.horizontal_wrapped(|ui| { ui.label(egui::RichText::new("3.").strong()); ui.label("Type, paste, press"); ui.label(egui::RichText::new("Backspace").strong().code()); ui.label(", or"); ui.label(egui::RichText::new("Enter").strong().code()); ui.label("to edit all lines in the block together."); });
                        ui.horizontal_wrapped(|ui| { ui.label(egui::RichText::new("4.").strong()); ui.label("Exit with"); ui.label(egui::RichText::new("Escape").strong().code()); ui.label(","); ui.label(egui::RichText::new("Alt + V").strong().code()); ui.label(", or a plain (non-Alt) click."); });
                    });

                    ui.add_space(12.0);

                    crate::ui::theme::windows::modal_section_frame(ui, citadel.as_ref()).show(ui, |ui| {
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
                            ui.label("to close. Custom macros (");
                            ui.label(egui::RichText::new("\\newcommand").strong().code());
                            ui.label("family,");
                            ui.label(egui::RichText::new("\\DeclareMathOperator").strong().code());
                            ui.label(",");
                            ui.label(egui::RichText::new("\\def").strong().code());
                            ui.label(") are auto-scanned on first workspace open across");
                            ui.label(egui::RichText::new("Macro Scan Dirs").strong().code());
                            ui.label("in");
                            ui.label(egui::RichText::new("Settings -> Editor").strong().code());
                            ui.label(", updated per file on save, and persisted in");
                            ui.label(egui::RichText::new(".ccslips/ccslips.db").strong().code());
                            ui.label("on exit.");
                        });
                    });

                    ui.add_space(12.0);

                    crate::ui::theme::windows::modal_section_frame(ui, citadel.as_ref()).show(ui, |ui| {
                        ui.heading("📄 PDF Reader & Editor Sync");
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("1.").strong());
                            ui.label("Inverse Sync:");
                            ui.label(egui::RichText::new("Double-click").strong().code());
                            ui.label("any word in the PDF to jump to its LaTeX source (SyncTeX when available, or float/section-first text fallback).");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("2.").strong());
                            ui.label("Zoom & Search: Use");
                            ui.label(egui::RichText::new("Ctrl/Cmd + Scroll").strong().code());
                            ui.label("over the PDF to zoom at the cursor while keeping your position. Press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + F").strong().code());
                            ui.label("while hovering the PDF tab to search inside it.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("3.").strong());
                            ui.label("Text Selection: Click and drag in the PDF to select text, then press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + C").strong().code());
                            ui.label("to copy.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("4.").strong());
                            ui.label("Tabs & Reload: Open the built PDF or any workspace PDF from");
                            ui.label(egui::RichText::new("+ -> PDF").strong().code());
                            ui.label("in the General Panel (inverse SyncTeX and build auto-reload apply only to the built PDF). Press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + R").strong().code());
                            ui.label("or click 🔄 on the open PDF tab to reload it. Press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + W").strong().code());
                            ui.label("to close the active tab (again on an empty General Panel collapses it).");
                        });
                    });

                    ui.add_space(12.0);

                    crate::ui::theme::windows::modal_section_frame(ui, citadel.as_ref()).show(ui, |ui| {
                        ui.heading("💡 AI Chat, Memory & Compression");
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("1.").strong());
                            ui.label("Chat & Grammar: Select text in Central or a General Editor tab and press");
                            ui.label(egui::RichText::new("Ctrl/Cmd + I").strong().code());
                            ui.label("(or click");
                            ui.label(egui::RichText::new("Grammar").strong().code());
                            ui.label(") for stateless checks. Regular Chat uses PMM history and supports in-place");
                            ui.label(egui::RichText::new("Rerun").strong().code());
                            ui.label(".");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("2.").strong());
                            ui.label("Endpoint Format: Switch");
                            ui.label(egui::RichText::new("Ollama").strong().code());
                            ui.label("(/api/chat NDJSON, /api/tags) or");
                            ui.label(egui::RichText::new("OpenAI").strong().code());
                            ui.label("(/chat/completions SSE/JSON, /models) in Chat or Settings -> AI. Hover the selector to compare details.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("3.").strong());
                            ui.label("Persistence & Clear: Non-empty PMM saves to");
                            ui.label(egui::RichText::new(".ccslips/ccslips.db").strong().code());
                            ui.label("on exit and restores on startup. Open");
                            ui.label(egui::RichText::new("Clear").strong().code());
                            ui.label("in Chat for");
                            ui.label(egui::RichText::new("Clear Chat Only").strong().code());
                            ui.label(",");
                            ui.label(egui::RichText::new("Clear DB Only").strong().code());
                            ui.label(", or");
                            ui.label(egui::RichText::new("Clear All").strong().code());
                            ui.label(".");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("4.").strong());
                            ui.label("Context & Compression: Click");
                            ui.label(egui::RichText::new("PMM").strong().code());
                            ui.label("in Chat for the token usage grid and summary preview. Click");
                            ui.label(egui::RichText::new("Compress").strong().code());
                            ui.label("for hybrid compression (auto-runs at 80% of");
                            ui.label(egui::RichText::new("num_ctx").strong().code());
                            ui.label("; raw chat and DB stay intact).");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("5.").strong());
                            ui.label("Multi-Agent & Retries: For multi-paragraph tasks, the agent can fork parallel stateless workers via");
                            ui.label(egui::RichText::new("fork_subagents").strong().code());
                            ui.label("and report live status inside the inline");
                            ui.label(egui::RichText::new("Subagents").strong().code());
                            ui.label("panel (expand any row for output, steps, and folded Raw Messages; never enters PMM). Configure limits, shared retries, and expandable system prompts in");
                            ui.label(egui::RichText::new("Settings -> AI").strong().code());
                            ui.label(".");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("6.").strong());
                            ui.label("Session Ledger: Click the");
                            ui.label(egui::RichText::new("Sessions").strong().code());
                            ui.label("button beside");
                            ui.label(egui::RichText::new("Perf").strong().code());
                            ui.label("on the");
                            ui.label(egui::RichText::new("Chat").strong().code());
                            ui.label("tab to create, switch, fork (hardlink copy-on-write notes under");
                            ui.label(egui::RichText::new(".ccslips/sessions/").strong().code());
                            ui.label("), pin, tag, delete,");
                            ui.label(egui::RichText::new("Summarize").strong().code());
                            ui.label("(1–2 word title + abstract via");
                            ui.label(egui::RichText::new("summarize_session").strong().code());
                            ui.label("), or");
                            ui.label(egui::RichText::new("Export MD").strong().code());
                            ui.label("chats. Switching is disabled while generating, compressing, or queued.");
                        });
                    });

                    ui.add_space(12.0);

                    crate::ui::theme::windows::modal_section_frame(ui, citadel.as_ref()).show(ui, |ui| {
                        ui.heading("🛠 AI Tools & Debug Details");
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("1.").strong());
                            ui.label("Scoped Tools:");
                            ui.label(egui::RichText::new("list_paras").strong().code());
                            ui.label("and");
                            ui.label(egui::RichText::new("grep_para").strong().code());
                            ui.label("mark");
                            ui.label(egui::RichText::new("[SELECTED]").strong().code());
                            ui.label("or");
                            ui.label(egui::RichText::new("[CURSOR]").strong().code());
                            ui.label("and strip");
                            ui.label(egui::RichText::new("%").strong().code());
                            ui.label("comments;");
                            ui.label(egui::RichText::new("read_file").strong().code());
                            ui.label("and");
                            ui.label(egui::RichText::new("list_dir").strong().code());
                            ui.label("inspect workspace files (read-only, ignoring");
                            ui.label(egui::RichText::new(".git").strong().code());
                            ui.label("/");
                            ui.label(egui::RichText::new(".ccslips").strong().code());
                            ui.label("/");
                            ui.label(egui::RichText::new("target").strong().code());
                            ui.label("and dotfiles, even with no file open);");
                            ui.label(egui::RichText::new("fork_subagents").strong().code());
                            ui.label("and");
                            ui.label(egui::RichText::new("memory").strong().code());
                            ui.label("(stores cross-session notes in");
                            ui.label(egui::RichText::new(".ccslips/AGENT_MEMORY.md").strong().code());
                            ui.label("; path hidden from the agent) are MainOnly, and");
                            ui.label(egui::RichText::new("report_status").strong().code());
                            ui.label("is SubagentOnly.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("2.").strong());
                            ui.label("Tools Inspector: Click");
                            ui.label(egui::RichText::new("Tools").strong().code());
                            ui.label("in the Chat bar to view each tool's");
                            ui.label(egui::RichText::new("ToolScope").strong().code());
                            ui.label("and");
                            ui.label(egui::RichText::new("Stateless").strong().code());
                            ui.label("badges, guideline, follow-up prompt, and JSON schema. Click");
                            ui.label(egui::RichText::new("Memory").strong().code());
                            ui.label("beside it (enabled when non-empty) to open");
                            ui.label(egui::RichText::new(".ccslips/AGENT_MEMORY.md").strong().code());
                            ui.label("in the General Panel Markdown preview.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("3.").strong());
                            ui.label("Live Thinking, Retries & Debug Metadata: Live reasoning is bounded to a click-to-expand 5-line box; retry waits show a live countdown inline. Expand");
                            ui.label(egui::RichText::new("Steps & Debug Details").strong().code());
                            ui.label("for format, endpoint URL (click to copy),");
                            ui.label(egui::RichText::new("Think").strong().code());
                            ui.label(",");
                            ui.label(egui::RichText::new("Stop").strong().code());
                            ui.label("reason, timings, and per-step context.");
                        });
                    });

                    ui.add_space(12.0);

                    crate::ui::theme::windows::modal_section_frame(ui, citadel.as_ref()).show(ui, |ui| {
                        ui.heading("⚡ File Sync, Perf & Monitor");
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("1.").strong());
                            ui.label("External File Edits: Checked on close, file switch, exit, and save. Clean buffers auto-reload (undoable with");
                            ui.label(egui::RichText::new("Ctrl/Cmd + Z").strong().code());
                            ui.label("). With unsaved edits, changed blocks open inline with");
                            ui.label(egui::RichText::new("Apply").strong().code());
                            ui.label("/");
                            ui.label(egui::RichText::new("Discard").strong().code());
                            ui.label("and a bottom");
                            ui.label(egui::RichText::new("< / >").strong().code());
                            ui.label("navigator banner.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("2.").strong());
                            ui.label(egui::RichText::new("Perf").strong().code());
                            ui.label(": Record or pause frame timings and export timing reports.");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("3.").strong());
                            ui.label(egui::RichText::new("Monitor").strong().code());
                            ui.label(": Inspect or clean up cached buffers, AI chat memory, and GPU textures.");
                        });
                    });
                });
                    },
                );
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

        let citadel = crate::ui::theme::UiPalette::from_app(self).citadel;
        crate::ui::windows::floating_window(ctx, title)
            .default_size([450.0, 400.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .open(&mut is_open)
            .show(ctx, |ui| {
                crate::ui::theme::windows::with_window_backdrop(ui, citadel.as_ref(), |ui| {
                    crate::ui::theme::windows::modal_section_frame(ui, citadel.as_ref()).show(
                        ui,
                        |ui| {
                            ui.set_width(ui.available_width());
                            match &mut current_op {
                                FileOperation::CreateFile(path)
                                | FileOperation::CreateDir(path) => {
                                    egui::TopBottomPanel::bottom("create_bottom_panel")
                                        .resizable(false)
                                        .frame(egui::Frame::none())
                                        .show_inside(ui, |ui| {
                                            ui.add_space(8.0);
                                            ui.horizontal(|ui| {
                                                ui.label("Name:");
                                                let response = ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut self.file_op_input,
                                                    )
                                                    .desired_width(ui.available_width().max(120.0)),
                                                );
                                                if ui.memory(|m| m.focused().is_none()) {
                                                    response.request_focus();
                                                }
                                                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                                    trigger_cancel = true;
                                                }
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
                                            ui.label(
                                                egui::RichText::new("Target Directory:").strong(),
                                            );
                                            let working_dir =
                                                PathBuf::from(&self.config.build.working_directory);
                                            egui::ScrollArea::vertical()
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        if ui
                                                            .radio(
                                                                *path == working_dir,
                                                                "📁 (Workspace Root)",
                                                            )
                                                            .clicked()
                                                        {
                                                            *path = working_dir.clone();
                                                        }
                                                    });
                                                    ui.indent("dir_tree", |ui| {
                                                        render_select_dir_tree(
                                                            ui,
                                                            &working_dir,
                                                            path,
                                                        );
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
                                                let btn_text =
                                                    format!("🗑 Delete ({})", selected.len());
                                                let del_btn = ui.add_enabled(
                                                    !selected.is_empty(),
                                                    egui::Button::new(
                                                        egui::RichText::new(btn_text)
                                                            .color(egui::Color32::RED),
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
                                            let working_dir =
                                                PathBuf::from(&self.config.build.working_directory);
                                            egui::ScrollArea::vertical()
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                    render_delete_tree(
                                                        ui,
                                                        &working_dir,
                                                        selected,
                                                        citadel.as_ref(),
                                                    );
                                                });
                                        });
                                }
                                FileOperation::None => {}
                            }
                        },
                    );
                });
            });

        self.active_file_op = current_op;

        if trigger_execute {
            self.execute_file_operation();
        } else if !is_open || trigger_cancel {
            self.active_file_op = FileOperation::None;
        }
    }
}
