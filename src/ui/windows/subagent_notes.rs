//! Floating status window for inspecting, pinning, opening, and pruning host-managed
//! sub-agent note files (`.ccslips/META_AGENT_NOTE.md` and `.ccslips/subagents/`).

use crate::CCslipsApp;
use crate::ai::subagent_notes::{
    TaskNoteEntry, load_meta_index, prune_session_tasks, remove_task, resolve_note_path,
    set_task_persistent,
};
use crate::ui::theme::windows::with_window_backdrop;
use crate::ui::theme::{UiPalette, pill_badge_tip};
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
                    self.toggle_markdown_in_general(path);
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
                    egui::RichText::new(task_status_meta(task))
                        .small()
                        .color(task_status_color(task, palette)),
                )
                .wrap(true),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(task.brief_summary())
                        .small()
                        .color(palette.muted),
                )
                .wrap(true),
            );
            if !task.subagents.is_empty() {
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(2.0);
            }
            for sub in &task.subagents {
                render_collapsible_subagent_row(
                    ui,
                    canon_root,
                    &task.task_id,
                    sub,
                    palette,
                    action,
                );
            }
        });
}

/// Returns `(badge_text, color, is_done, is_failed)` for a persisted note's status string.
fn note_status_style(
    status: &str,
    palette: &UiPalette,
) -> (&'static str, egui::Color32, bool, bool) {
    let upper = status.trim().to_ascii_uppercase();
    if upper == "DONE" {
        ("DONE", palette.succ, true, false)
    } else if upper == "FAILED" || upper == "FAIL" {
        ("FAIL", palette.err, false, true)
    } else {
        ("INFO", palette.warn, false, false)
    }
}

/// Formats the task-level timestamp and done/failed rollup line.
fn task_status_meta(task: &TaskNoteEntry) -> String {
    let done = task
        .subagents
        .iter()
        .filter(|s| s.status.trim().eq_ignore_ascii_case("DONE"))
        .count();
    let failed = task
        .subagents
        .iter()
        .filter(|s| {
            let u = s.status.trim();
            u.eq_ignore_ascii_case("FAILED") || u.eq_ignore_ascii_case("FAIL")
        })
        .count();
    let rollup = if failed > 0 {
        format!("{} done, {} failed", done, failed)
    } else if done > 0 {
        format!("{} done", done)
    } else {
        format!("{} note(s)", task.subagents.len())
    };
    let ts = task.timestamp.trim();
    if ts.is_empty() {
        rollup
    } else {
        format!("{}  ·  {}", ts, rollup)
    }
}

fn task_status_color(task: &TaskNoteEntry, palette: &UiPalette) -> egui::Color32 {
    let has_failed = task.subagents.iter().any(|s| {
        let u = s.status.trim();
        u.eq_ignore_ascii_case("FAILED") || u.eq_ignore_ascii_case("FAIL")
    });
    if has_failed {
        palette.warn
    } else if !task.subagents.is_empty()
        && task
            .subagents
            .iter()
            .all(|s| s.status.trim().eq_ignore_ascii_case("DONE"))
    {
        palette.succ
    } else {
        palette.muted
    }
}

/// Paints a crisp vector chevron triangle (`▸` when collapsed, `▾` when expanded) and status dot
/// so note headers never rely on font glyphs that might render as missing-glyph squares.
fn paint_chevron_and_dot(
    ui: &mut egui::Ui,
    expanded: bool,
    dot_color: egui::Color32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(24.0, 14.0), egui::Sense::click());
    let painter = ui.painter();
    let c = egui::pos2(rect.left() + 5.0, rect.center().y);
    let chev_color = ui.visuals().text_color();
    let pts = if expanded {
        vec![
            egui::pos2(c.x - 3.5, c.y - 2.0),
            egui::pos2(c.x + 3.5, c.y - 2.0),
            egui::pos2(c.x, c.y + 3.0),
        ]
    } else {
        vec![
            egui::pos2(c.x - 2.0, c.y - 3.5),
            egui::pos2(c.x + 3.0, c.y),
            egui::pos2(c.x - 2.0, c.y + 3.5),
        ]
    };
    painter.add(egui::Shape::convex_polygon(
        pts,
        chev_color,
        egui::Stroke::NONE,
    ));
    painter.circle_filled(
        egui::pos2(rect.left() + 17.0, rect.center().y),
        3.6,
        dot_color,
    );
    resp
}

fn render_collapsible_subagent_row(
    ui: &mut egui::Ui,
    canon_root: &Path,
    task_id: &str,
    sub: &crate::ai::subagent_notes::SubagentNoteRecord,
    palette: &UiPalette,
    action: &mut Option<NotesAction>,
) {
    let (badge, status_color, _is_done, is_failed) = note_status_style(&sub.status, palette);
    let toggle_id = egui::Id::new(("subagent_note_expanded", task_id, &sub.subagent_id));
    let mut expanded = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(toggle_id))
        .unwrap_or(is_failed);
    let full_path = resolve_note_path(canon_root, &sub.file_rel).ok();

    ui.add_space(2.0);
    let mut header_toggled = false;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(path) = full_path
                && ui
                    .small_button("Open Note")
                    .on_hover_text("Toggle this note file in General Panel Markdown preview.")
                    .clicked()
            {
                *action = Some(NotesAction::OpenNote(path));
            }
            ui.label(
                egui::RichText::new(format!("{}L · {}", sub.lines, format_bytes(sub.bytes)))
                    .monospace()
                    .small()
                    .color(palette.muted),
            );
            pill_badge_tip(
                ui,
                badge,
                status_color,
                false,
                &format!("Recorded status: {}", sub.status),
            );
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if paint_chevron_and_dot(ui, expanded, status_color)
                    .on_hover_text(if expanded {
                        "Collapse note details"
                    } else {
                        "Expand note details"
                    })
                    .clicked()
                {
                    header_toggled = true;
                }
                let id_resp = ui.add(
                    egui::Label::new(
                        egui::RichText::new(&sub.subagent_id)
                            .monospace()
                            .strong()
                            .small()
                            .color(palette.body),
                    )
                    .sense(egui::Sense::click()),
                );
                let name_resp = ui.add(
                    egui::Label::new(egui::RichText::new(&sub.name).small().color(palette.body))
                        .truncate(true)
                        .sense(egui::Sense::click()),
                );
                if id_resp.clicked() || name_resp.clicked() {
                    header_toggled = true;
                }
            });
        });
    });

    if header_toggled {
        expanded = !expanded;
        ui.ctx().data_mut(|d| d.insert_temp(toggle_id, expanded));
    }

    if expanded {
        ui.indent(("subagent_note_detail", task_id, &sub.subagent_id), |ui| {
            ui.add_space(2.0);
            let avail = ui.available_width().max(120.0);
            egui::Grid::new(("subagent_note_grid", task_id, &sub.subagent_id))
                .num_columns(2)
                .spacing([8.0, 2.0])
                .max_col_width((avail - 64.0).max(80.0))
                .show(ui, |ui| {
                    if !sub.role.trim().is_empty() {
                        ui.label(egui::RichText::new("Role").small().color(palette.muted));
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&sub.role).small().color(palette.body),
                            )
                            .wrap(true),
                        );
                        ui.end_row();
                    }
                    ui.label(egui::RichText::new("Size").small().color(palette.muted));
                    ui.label(
                        egui::RichText::new(format!(
                            "{} lines · {}",
                            sub.lines,
                            format_bytes(sub.bytes)
                        ))
                        .monospace()
                        .small()
                        .color(palette.body),
                    );
                    ui.end_row();

                    ui.label(egui::RichText::new("Summary").small().color(palette.muted));
                    let summary_text = if sub.summary.trim().is_empty() {
                        "(no summary)"
                    } else {
                        sub.summary.trim()
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(summary_text)
                                .small()
                                .color(palette.body),
                        )
                        .wrap(true),
                    );
                    ui.end_row();
                });
            ui.add_space(3.0);
        });
    }
}
