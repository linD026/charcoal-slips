//! Floating status window for inspecting, pinning, opening, and pruning host-managed
//! sub-agent note files (`.ccslips/META_AGENT_NOTE.md` and `.ccslips/subagents/`).

use crate::CCslipsApp;
use crate::ai::subagent_notes::{
    TaskNoteEntry, load_meta_index, prune_session_tasks, remove_task, resolve_note_path,
    set_task_persistent,
};
use crate::ui::theme::UiPalette;
use crate::ui::theme::windows::with_window_backdrop;
use crate::ui::windows::floating_window;
use crate::utils::format_bytes;
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};

enum NotesAction {
    PruneSession,
    Pin { task_id: String, persistent: bool },
    Remove(String),
    OpenNote(PathBuf),
}

impl CCslipsApp {
    /// Renders the floating **Subagent Notes** status window (toggled by the `Notes` button
    /// beside `Memory` in the AI Chat footer strip).
    pub(crate) fn render_subagent_notes_window(&mut self, ctx: &egui::Context) {
        if !self.chat.show_notes_window {
            return;
        }
        let palette = UiPalette::from_app(self);
        let wd = self.config.build.working_directory.trim().to_string();
        let canon_root = (!wd.is_empty())
            .then(|| fs::canonicalize(&wd).ok())
            .flatten();
        let max_tasks = self.config.ai.subagent_notes_max_tasks.max(1);
        let mut is_open = self.chat.show_notes_window;
        let mut action: Option<NotesAction> = None;

        floating_window(ctx, "Subagent Notes")
            .open(&mut is_open)
            .default_width(540.0)
            .default_height(420.0)
            .min_width(380.0)
            .min_height(240.0)
            .show(ctx, |ui| {
                with_window_backdrop(ui, palette.citadel.as_ref(), |ui| {
                    let Some(root) = canon_root.as_deref() else {
                        ui.label(
                            egui::RichText::new("No workspace directory configured.")
                                .color(palette.muted),
                        );
                        return;
                    };
                    let index = load_meta_index(root);
                    let total_tasks = index.persistent.len() + index.session.len();
                    let total_files = index.total_files();
                    let total_bytes = index.total_bytes();

                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} task(s) · {} file(s) · {}  (session cap: {})",
                                total_tasks,
                                total_files,
                                format_bytes(total_bytes),
                                max_tasks
                            ))
                            .strong()
                            .color(palette.body),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let can_prune = !index.session.is_empty();
                            if ui
                                .add_enabled(can_prune, egui::Button::new("Prune Session").small())
                                .on_hover_text(
                                    "Delete all ephemeral session notes (persistent tasks are kept).",
                                )
                                .clicked()
                            {
                                action = Some(NotesAction::PruneSession);
                            }
                        });
                    });
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(
                                "Session tasks are automatically deleted on Clear and app exit. Pin a task to keep it in Persistent Tasks.",
                            )
                            .small()
                            .color(palette.muted),
                        )
                        .wrap(true),
                    );
                    ui.separator();

                    let scroll_w = ui.spacing().scroll.bar_width
                        + ui.spacing().scroll.bar_inner_margin
                        + ui.spacing().scroll.bar_outer_margin;
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_max_width((ui.available_width() - scroll_w).max(200.0));
                            ui.label(
                                egui::RichText::new(format!(
                                    "Persistent Tasks ({})",
                                    index.persistent.len()
                                ))
                                .strong()
                                .color(palette.info),
                            );
                            if index.persistent.is_empty() {
                                ui.label(
                                    egui::RichText::new("  (none pinned)")
                                        .small()
                                        .color(palette.muted),
                                );
                            } else {
                                for task in index.persistent.iter().rev() {
                                    render_task_card(ui, root, task, true, &palette, &mut action);
                                }
                            }

                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "Session Tasks ({} / {})",
                                    index.session.len(),
                                    max_tasks
                                ))
                                .strong()
                                .color(palette.body),
                            );
                            if index.session.is_empty() {
                                ui.label(
                                    egui::RichText::new("  (no session sub-agent notes yet)")
                                        .small()
                                        .color(palette.muted),
                                );
                            } else {
                                for task in index.session.iter().rev() {
                                    render_task_card(ui, root, task, false, &palette, &mut action);
                                }
                            }
                        });
                });
            });

        self.chat.show_notes_window = is_open;

        if let (Some(root), Some(act)) = (canon_root.as_deref(), action) {
            match act {
                NotesAction::PruneSession => match prune_session_tasks(root) {
                    Ok(n) => self.append_log(&format!(
                        "[AI] Pruned {} session sub-agent note task(s).",
                        n
                    )),
                    Err(e) => self.append_log(&format!("[AI] Failed to prune notes: {}", e)),
                },
                NotesAction::Pin {
                    task_id,
                    persistent,
                } => match set_task_persistent(root, &task_id, persistent, max_tasks) {
                    Ok(()) => {
                        let label = if persistent { "persistent" } else { "session" };
                        self.append_log(&format!("[AI] Moved task {} to {}.", task_id, label));
                    }
                    Err(e) => self.append_log(&format!("[AI] Failed to update task pin: {}", e)),
                },
                NotesAction::Remove(task_id) => match remove_task(root, &task_id) {
                    Ok(_) => {
                        self.append_log(&format!("[AI] Removed sub-agent note task {}.", task_id))
                    }
                    Err(e) => self.append_log(&format!("[AI] Failed to remove task: {}", e)),
                },
                NotesAction::OpenNote(path) => {
                    self.open_markdown_in_general(path);
                }
            }
        }
    }
}

fn render_task_card(
    ui: &mut egui::Ui,
    canon_root: &Path,
    task: &TaskNoteEntry,
    is_persistent: bool,
    palette: &UiPalette,
    action: &mut Option<NotesAction>,
) {
    ui.add_space(4.0);
    egui::Frame::none()
        .fill(palette.subtle_bg)
        .stroke(egui::Stroke::new(
            1.0,
            if is_persistent {
                palette.info
            } else {
                palette.assistant_border
            },
        ))
        .rounding(4.0)
        .inner_margin(egui::Margin::symmetric(8.0, 6.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Remove")
                        .on_hover_text("Delete this task's note files and index entry.")
                        .clicked()
                    {
                        *action = Some(NotesAction::Remove(task.task_id.clone()));
                    }
                    let pin_label = if is_persistent { "Unpin" } else { "Pin" };
                    let pin_tip = if is_persistent {
                        "Move back to ephemeral Session Tasks."
                    } else {
                        "Keep in Persistent Tasks across Clear and app exit."
                    };
                    if ui.small_button(pin_label).on_hover_text(pin_tip).clicked() {
                        *action = Some(NotesAction::Pin {
                            task_id: task.task_id.clone(),
                            persistent: !is_persistent,
                        });
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "{} · {} file(s) · {}",
                                    task.task_id,
                                    task.file_count(),
                                    format_bytes(task.total_bytes())
                                ))
                                .monospace()
                                .strong()
                                .color(palette.body),
                            )
                            .truncate(true),
                        );
                    });
                });
            });
            ui.add(
                egui::Label::new(
                    egui::RichText::new(task.brief_summary())
                        .small()
                        .color(palette.muted),
                )
                .wrap(true),
            );
            for sub in &task.subagents {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Ok(full_path) = resolve_note_path(canon_root, &sub.file_rel)
                            && ui.small_button("Open Note").clicked()
                        {
                            *action = Some(NotesAction::OpenNote(full_path));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!(
                                        "{} ({}) [{} | {} lines | {}] — {}",
                                        sub.subagent_id,
                                        sub.name,
                                        sub.status,
                                        sub.lines,
                                        format_bytes(sub.bytes),
                                        sub.summary
                                    ))
                                    .small()
                                    .color(palette.body),
                                )
                                .truncate(true),
                            );
                        });
                    });
                });
            }
        });
}
