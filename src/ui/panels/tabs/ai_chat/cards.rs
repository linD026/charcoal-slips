//! Conversation turn cards, single-line telemetry bar, collapsible step traces,
//! and Markdown/diff rendering for `RightTab::Chat`.

use super::CardActions;
use crate::CCslipsApp;
use crate::ai::chat::ChatEntry;
use crate::ai::pmm::memory::estimate_tokens;
use crate::ai::response::{
    ParsedResponse, collect_diff_candidates, parse_assistant_response, pick_best_diff_source,
};
use crate::ai::{AgentStepKind, AiStatus, SubagentState};
use crate::text_diff::build_diff_layout_job;
use crate::ui::markdown::{MarkdownStyle, render_markdown};
use crate::ui::theme::{UiPalette, format_duration_ms, pill_badge_tip};
use eframe::egui;
use std::time::{Duration, Instant};

/// Number of visual lines shown in the collapsed live streaming thinking box.
const LIVE_THINK_PREVIEW_LINES: usize = 5;
/// Maximum visual lines when the live thinking box is expanded (scrollable beyond this).
const LIVE_THINK_EXPANDED_MAX_LINES: usize = 14;

/// Extracts the trailing snippet of `text` fitting approximately `max_lines` wrapped lines
/// of `chars_per_line` characters each, scanning backward so large thinking buffers stay fast.
/// Prepends `"..."` when earlier content is omitted.
fn tail_preview_for_lines(text: &str, max_lines: usize, chars_per_line: usize) -> String {
    let trimmed = text.trim_end();
    if trimmed.is_empty() || max_lines == 0 {
        return String::new();
    }
    let width = chars_per_line.max(16);
    let mut used_lines = 0usize;
    let mut start_byte = trimmed.len();
    let mut truncated = false;
    let mut offset = trimmed.len();

    for line in trimmed.rsplit('\n') {
        let line_start = offset - line.len();
        let line_chars = line.chars().count();
        let wrapped = line_chars.max(1).div_ceil(width);
        let remaining = max_lines.saturating_sub(used_lines);

        if wrapped <= remaining {
            start_byte = line_start;
            used_lines += wrapped;
            if used_lines >= max_lines {
                truncated = line_start > 0;
                break;
            }
        } else {
            let max_tail_chars = remaining.saturating_mul(width).saturating_sub(4).max(12);
            let mut slice_byte = offset;
            for (taken, (rel_idx, _)) in line.char_indices().rev().enumerate() {
                if taken >= max_tail_chars {
                    break;
                }
                slice_byte = line_start + rel_idx;
            }
            // Prefer starting on a word boundary when one sits near the front of the tail window.
            let candidate = &trimmed[slice_byte..offset];
            if slice_byte > line_start
                && let Some(ws_rel) = candidate.find(char::is_whitespace)
                && ws_rel < candidate.len() / 4
            {
                let after_ws = candidate[ws_rel..].trim_start();
                if !after_ws.is_empty() {
                    slice_byte = offset - after_ws.len();
                }
            }
            start_byte = slice_byte;
            truncated = true;
            break;
        }
        if line_start == 0 {
            break;
        }
        // Step past the preceding '\n' byte.
        offset = line_start - 1;
    }

    let tail = trimmed[start_byte..].trim_start_matches('\n');
    if truncated {
        format!("...{}", tail)
    } else {
        tail.to_string()
    }
}

/// Paints a crisp vector status circle so indicators never turn into missing-glyph squares.
/// Filled circle = terminal (`Done` / `Failed`); wire circle = active (`Running` / retrying).
fn paint_status_circle(ui: &mut egui::Ui, status: AiStatus, retrying: bool, palette: &UiPalette) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    let center = rect.center();
    let radius = 4.2;
    let painter = ui.painter();
    match (status, retrying) {
        (AiStatus::Done, _) => {
            painter.circle_filled(center, radius, palette.succ);
        }
        (AiStatus::Failed, _) => {
            painter.circle_filled(center, radius, palette.err);
        }
        (AiStatus::Running, true) => {
            painter.circle_stroke(center, radius, egui::Stroke::new(1.6, palette.warn));
        }
        (AiStatus::Running, false) => {
            painter.circle_stroke(center, radius, egui::Stroke::new(1.6, palette.info));
        }
    }
}

/// Renders the inline collapsible Subagents panel inside the parent Assistant card.
fn render_subagents_panel(
    ui: &mut egui::Ui,
    job_id: u64,
    subagents: &[SubagentState],
    palette: &UiPalette,
    msg_font_size: f32,
) {
    if subagents.is_empty() {
        return;
    }
    let done = subagents
        .iter()
        .filter(|s| s.status == AiStatus::Done)
        .count();
    let failed = subagents
        .iter()
        .filter(|s| s.status == AiStatus::Failed)
        .count();
    let summary = if failed > 0 {
        format!(
            "Subagents ({}/{} done, {} failed)",
            done,
            subagents.len(),
            failed
        )
    } else {
        format!("Subagents ({}/{} done)", done, subagents.len())
    };
    let md_style = palette.markdown_style(msg_font_size);

    egui::Frame::none()
        .fill(palette.subtle_bg)
        .stroke(egui::Stroke::new(1.0, palette.assistant_border))
        .rounding(6.0)
        .inner_margin(egui::Margin::symmetric(8.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(summary).strong().color(if failed > 0 {
                palette.warn
            } else {
                palette.info
            }));
            ui.add_space(4.0);

            for sub in subagents {
                let toggle_id = egui::Id::new(("ai_subagent_expanded", job_id, sub.id));
                let mut expanded = ui
                    .ctx()
                    .data_mut(|d| d.get_temp::<bool>(toggle_id))
                    .unwrap_or(false);
                let live_status = if sub.status == AiStatus::Running
                    && let Some(ref retry) = sub.active_retry
                {
                    format_retry_badge(ui.ctx(), retry)
                } else {
                    sub.status_text.clone()
                };
                let is_retrying = sub.status == AiStatus::Running && sub.active_retry.is_some();
                let tok_total = sub
                    .usage
                    .prompt_tokens
                    .saturating_add(sub.usage.completion_tokens);
                let meta = if tok_total > 0 || sub.usage.total_duration_ms > 0 {
                    format!(
                        "{} token · {}",
                        tok_total,
                        format_duration_ms(sub.usage.total_duration_ms)
                    )
                } else {
                    String::new()
                };

                ui.push_id(("sub_row", sub.id), |ui| {
                    let row_resp = ui
                        .horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            paint_status_circle(ui, sub.status, is_retrying, palette);
                            let line = format!("Subagent - {}: {}", sub.name, live_status);
                            ui.label(
                                egui::RichText::new(line)
                                    .color(if sub.status == AiStatus::Failed {
                                        palette.err
                                    } else if is_retrying {
                                        palette.warn
                                    } else {
                                        palette.body
                                    })
                                    .strong(),
                            );
                            if !meta.is_empty() {
                                ui.label(
                                    egui::RichText::new(meta).monospace().color(palette.muted),
                                );
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(if expanded { "[-]" } else { "[+]" })
                                            .monospace()
                                            .color(palette.muted),
                                    );
                                },
                            );
                        })
                        .response;

                    let click = ui
                        .interact(row_resp.rect, toggle_id.with("row"), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(if expanded {
                            "Click to collapse sub-agent details"
                        } else {
                            "Click to inspect task prompt, output, steps, and raw messages"
                        });
                    if click.clicked() {
                        expanded = !expanded;
                    }

                    if expanded {
                        ui.indent(("sub_detail", job_id, sub.id), |ui| {
                            ui.add_space(3.0);
                            if let Some(ref role) = sub.role {
                                ui.label(
                                    egui::RichText::new(format!("Role: {}", role))
                                        .italics()
                                        .color(palette.muted),
                                );
                            }
                            if let Some(ref note_path) = sub.note_file {
                                ui.horizontal(|ui| {
                                    let id_lbl = sub.subagent_note_id.as_deref().unwrap_or("note");
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Note {}: {} lines · {}",
                                            id_lbl,
                                            sub.note_lines,
                                            crate::utils::format_bytes(sub.note_bytes)
                                        ))
                                        .small()
                                        .color(palette.muted),
                                    );
                                    if ui.small_button("Open Note").clicked() {
                                        ui.ctx().data_mut(|d| {
                                            d.insert_temp(
                                                egui::Id::new("ccslips_open_subagent_note"),
                                                note_path.clone(),
                                            );
                                        });
                                    }
                                });
                            }
                            ui.label(
                                egui::RichText::new("Task Prompt:")
                                    .strong()
                                    .color(palette.muted),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&sub.task_prompt)
                                        .monospace()
                                        .color(palette.body),
                                )
                                .wrap(true),
                            );

                            if !sub.output.trim().is_empty() {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new("Output:").strong().color(palette.succ),
                                );
                                render_markdown(ui, sub.output.trim(), &md_style);
                            }

                            if !sub.steps.is_empty() {
                                ui.add_space(4.0);
                                egui::CollapsingHeader::new(
                                    egui::RichText::new(format!("Steps ({})", sub.steps.len()))
                                        .color(palette.muted),
                                )
                                .id_source(("sub_steps", job_id, sub.id))
                                .default_open(sub.status == AiStatus::Failed)
                                .show(ui, |ui| {
                                    let mut last_turn = 0usize;
                                    let mut step_in_turn = 0usize;
                                    for (idx, step) in sub.steps.iter().enumerate() {
                                        if step.turn != last_turn {
                                            last_turn = step.turn;
                                            step_in_turn = 1;
                                        } else {
                                            step_in_turn += 1;
                                        }
                                        let label = if step.summary.is_empty() {
                                            format!(
                                                "[{}] T{} Step {}",
                                                step.kind.label(),
                                                step.turn,
                                                step_in_turn
                                            )
                                        } else {
                                            format!(
                                                "[{}] T{} Step {} {}",
                                                step.kind.label(),
                                                step.turn,
                                                step_in_turn,
                                                step.summary
                                            )
                                        };
                                        egui::CollapsingHeader::new(
                                            egui::RichText::new(label).color(palette.body),
                                        )
                                        .id_source(("sub_step_item", job_id, sub.id, idx))
                                        .default_open(step.kind == AgentStepKind::Error)
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&step.detail)
                                                        .monospace()
                                                        .color(palette.muted),
                                                )
                                                .wrap(true),
                                            );
                                        });
                                    }
                                });
                            }

                            if !sub.raw_messages.is_empty() {
                                ui.add_space(4.0);
                                egui::CollapsingHeader::new(
                                    egui::RichText::new(format!(
                                        "Raw Messages ({}) — not in PMM",
                                        sub.raw_messages.len()
                                    ))
                                    .color(palette.muted),
                                )
                                .id_source(("sub_raw_msgs", job_id, sub.id))
                                .default_open(false)
                                .show(ui, |ui| {
                                    for (m_idx, msg) in sub.raw_messages.iter().enumerate() {
                                        let role_hdr = match msg.tool_call_id {
                                            Some(ref id) => {
                                                format!("#{} [{}] (id={})", m_idx, msg.role, id)
                                            }
                                            None => format!("#{} [{}]", m_idx, msg.role),
                                        };
                                        ui.label(
                                            egui::RichText::new(role_hdr)
                                                .strong()
                                                .color(palette.info),
                                        );
                                        if let Some(ref th) = msg.thinking
                                            && !th.trim().is_empty()
                                        {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(format!(
                                                        "(thinking) {}",
                                                        th.trim()
                                                    ))
                                                    .monospace()
                                                    .color(palette.muted),
                                                )
                                                .wrap(true),
                                            );
                                        }
                                        if let Some(ref c) = msg.content
                                            && !c.trim().is_empty()
                                        {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(c)
                                                        .monospace()
                                                        .color(palette.muted),
                                                )
                                                .wrap(true),
                                            );
                                        }
                                        if let Some(ref calls) = msg.tool_calls
                                            && !calls.is_empty()
                                        {
                                            for tc in calls {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(format!(
                                                            "tool_call {}({})",
                                                            tc.function.name, tc.function.arguments
                                                        ))
                                                        .monospace()
                                                        .color(palette.warn),
                                                    )
                                                    .wrap(true),
                                                );
                                            }
                                        }
                                        ui.add_space(2.0);
                                    }
                                });
                            }
                            ui.add_space(4.0);
                        });
                    }
                    ui.ctx().data_mut(|d| d.insert_temp(toggle_id, expanded));
                });
            }
        });
}

/// Renders the fixed-height (5-line) expandable live thinking preview box for one active turn.
#[allow(clippy::too_many_arguments)]
fn render_live_thinking_box(
    ui: &mut egui::Ui,
    job_id: u64,
    turn_num: usize,
    step_in_turn: usize,
    think_text: &str,
    started_at: Option<Instant>,
    palette: &UiPalette,
) {
    let toggle_id = egui::Id::new(("ai_live_think_expanded", job_id, turn_num));
    let mut expanded = ui
        .ctx()
        .data_mut(|d| d.get_temp::<bool>(toggle_id))
        .unwrap_or(false);

    let est_tokens = estimate_tokens(think_text);
    let elapsed_secs = started_at.map_or(0.0, |t| t.elapsed().as_secs_f64());
    // Tick gently while thinking so elapsed seconds advances even between sparse chunks.
    if started_at.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    egui::Frame::none()
        .fill(palette.subtle_bg)
        .stroke(egui::Stroke::new(1.0, palette.assistant_border))
        .rounding(6.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            let header_resp = ui
                .horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    pill_badge_tip(
                        ui,
                        "Thinking",
                        palette.info,
                        false,
                        AgentStepKind::Reasoning.description(),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "T{} Step {}  ~{} token · {:.1} s",
                            turn_num, step_in_turn, est_tokens, elapsed_secs
                        ))
                        .monospace()
                        .strong()
                        .color(palette.body),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let toggle_label = if expanded {
                            "[-] Collapse"
                        } else {
                            "[+] Expand"
                        };
                        ui.label(
                            egui::RichText::new(toggle_label)
                                .monospace()
                                .color(palette.muted),
                        );
                    });
                })
                .response;

            let header_click = ui
                .interact(
                    header_resp.rect,
                    toggle_id.with("hdr"),
                    egui::Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(if expanded {
                    "Click to collapse live thinking to 5 lines"
                } else {
                    "Click to expand full live thinking"
                });
            if header_click.clicked() {
                expanded = !expanded;
            }

            ui.add_space(3.0);
            let font_id = egui::TextStyle::Monospace.resolve(ui.style());
            let row_h = ui.fonts(|f| f.row_height(&font_id));
            let char_w = ui.fonts(|f| f.glyph_width(&font_id, 'x')).max(5.0);
            let inner_w = ui.available_width().max(80.0);
            let chars_per_line = (inner_w / char_w).floor().max(16.0) as usize;

            if expanded {
                let max_h = row_h * LIVE_THINK_EXPANDED_MAX_LINES as f32;
                egui::ScrollArea::vertical()
                    .id_source(("ai_live_think_scroll", job_id, turn_num))
                    .max_height(max_h)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(think_text)
                                    .monospace()
                                    .color(palette.muted),
                            )
                            .wrap(true),
                        );
                    });
            } else {
                let fixed_h = row_h * LIVE_THINK_PREVIEW_LINES as f32;
                let preview =
                    tail_preview_for_lines(think_text, LIVE_THINK_PREVIEW_LINES, chars_per_line);
                let body_resp = egui::ScrollArea::vertical()
                    .id_source(("ai_live_think_preview", job_id, turn_num))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .enable_scrolling(false)
                    .min_scrolled_height(fixed_h)
                    .max_height(fixed_h)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(preview)
                                    .monospace()
                                    .color(palette.muted),
                            )
                            .wrap(true),
                        );
                    })
                    .inner_rect;
                let body_click = ui
                    .interact(body_resp, toggle_id.with("body"), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Click to expand full live thinking");
                if body_click.clicked() {
                    expanded = true;
                }
            }
        });
    ui.ctx().data_mut(|d| d.insert_temp(toggle_id, expanded));
}

/// Returns remaining whole seconds (rounded up) until `resume_at`, or `0` once elapsed.
fn retry_remaining_secs(resume_at: Instant) -> u64 {
    let rem = resume_at.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        0
    } else {
        rem.as_secs() + u64::from(rem.subsec_nanos() > 0)
    }
}

/// Formats the shared live retry pill text and schedules a 1 s repaint tick.
fn format_retry_badge(ctx: &egui::Context, retry: &crate::ai::RetryNotice) -> String {
    let rem = retry_remaining_secs(retry.resume_at);
    request_retry_tick(ctx, retry.resume_at);
    if rem > 0 {
        format!(
            "Retrying ({}/{}) in {}s...",
            retry.attempt, retry.max_attempts, rem
        )
    } else {
        format!("Retrying ({}/{})...", retry.attempt, retry.max_attempts)
    }
}

/// Schedules a light repaint so the live retry countdown ticks roughly once per second.
fn request_retry_tick(ctx: &egui::Context, resume_at: Instant) {
    let rem = resume_at.saturating_duration_since(Instant::now());
    if !rem.is_zero() {
        ctx.request_repaint_after(rem.min(Duration::from_secs(1)));
    }
}

impl CCslipsApp {
    /// Renders one complete turn pair: right-aligned `You` bubble + left-aligned `Assistant` card.
    pub(super) fn render_chat_entry(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        palette: &UiPalette,
        msg_font_size: f32,
        actions: &mut CardActions,
    ) {
        let full_width = ui.available_width().max(120.0);

        if !entry.user_message.trim().is_empty()
            || entry.selection.is_some()
            || entry.action_label.is_some()
        {
            self.render_user_bubble(ui, entry, palette, msg_font_size, full_width, actions);
            ui.add_space(6.0);
        }

        self.render_assistant_card(ui, entry, palette, msg_font_size, actions);
    }

    fn render_user_bubble(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        palette: &UiPalette,
        msg_font_size: f32,
        full_width: f32,
        actions: &mut CardActions,
    ) {
        let bubble_max_w = (full_width * 0.90).max(160.0).min(full_width);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(bubble_max_w, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    let bg_idx = ui.painter().add(egui::Shape::Noop);
                    let resp = egui::Frame::none()
                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                        .show(ui, |ui| {
                            // Single timestamp for the turn lives on the `You` bubble.
                            let (you_col, ts_col) = palette
                                .citadel
                                .as_ref()
                                .and_then(crate::ui::theme::chat::slate_user_header_colors)
                                .unwrap_or((palette.info, palette.muted));
                            let hdr_resp = ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new("You").strong().color(you_col));
                                if let Some(ref label) = entry.action_label {
                                    pill_badge_tip(
                                        ui,
                                        label,
                                        palette.warn,
                                        false,
                                        "Unified tool invoked for this request.",
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(
                                                entry.timestamp.format("%H:%M:%S").to_string(),
                                            )
                                            .color(ts_col),
                                        );
                                    },
                                );
                            });
                            if let Some(ref c) = palette.citadel {
                                crate::ui::theme::chat::paint_user_header_accent(
                                    ui.painter(),
                                    hdr_resp.response.rect,
                                    c,
                                );
                            }

                            if !entry.user_message.trim().is_empty() {
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&entry.user_message)
                                            .size(msg_font_size)
                                            .color(palette.body),
                                    )
                                    .wrap(true),
                                );
                            }

                            if let Some(ref sel) = entry.selection {
                                ui.add_space(6.0);
                                let preview = if sel.text.chars().count() > 140 {
                                    let head: String = sel.text.chars().take(140).collect();
                                    format!("\"{}...\"", head)
                                } else {
                                    format!("\"{}\"", sel.text)
                                };
                                egui::Frame::none()
                                    .fill(palette.subtle_bg)
                                    .rounding(6.0)
                                    .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                                    .show(ui, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "📎 Selection ({})",
                                                    sel.line_label()
                                                ))
                                                .strong()
                                                .color(palette.info),
                                            );
                                            if ui
                                                .small_button("Jump")
                                                .on_hover_text(
                                                    "Scroll and highlight this selection in the editor",
                                                )
                                                .clicked()
                                            {
                                                actions.trigger_jump = Some((
                                                    sel.file_path.clone(),
                                                    sel.start_idx,
                                                    sel.end_idx,
                                                ));
                                            }
                                        });
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(preview)
                                                    .color(palette.muted)
                                                    .italics(),
                                            )
                                            .wrap(true),
                                        );
                                    });
                            }
                        })
                        .response;
                    if let Some(c) = palette.citadel {
                        ui.painter().set(
                            bg_idx,
                            crate::ui::theme::chat::chat_card_shape(
                                resp.rect,
                                palette.user_bubble_bg,
                                c.line_gold_primary,
                                &c,
                            ),
                        );
                    } else {
                        ui.painter().set(
                            bg_idx,
                            egui::Shape::Vec(vec![
                                egui::Shape::rect_filled(resp.rect, 10.0, palette.user_bubble_bg),
                                egui::Shape::rect_stroke(
                                    resp.rect,
                                    10.0,
                                    egui::Stroke::new(1.0, palette.user_bubble_border),
                                ),
                            ]),
                        );
                    }
                },
            );
        });
    }

    fn render_assistant_card(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        palette: &UiPalette,
        msg_font_size: f32,
        actions: &mut CardActions,
    ) {
        let visible_count = entry.visible_turns().count();
        let multi = visible_count > 1;
        let live_thinking = (entry.status == AiStatus::Running)
            .then(|| entry.active_turn_thinking())
            .flatten();

        let is_slate_card = palette.citadel.is_some_and(|c| !c.is_dark);
        let bg_idx = ui.painter().add(egui::Shape::Noop);
        let outer_margin = if is_slate_card {
            egui::Margin::ZERO
        } else {
            egui::Margin::symmetric(10.0, 8.0)
        };
        let card_resp = egui::Frame::none()
            .inner_margin(outer_margin)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                // 1. Header row: Assistant (model) + Status + Stateless / action button.
                // Under Alabaster Citadel, paint a flush steel-slate header strip.
                if let Some(c) = palette.citadel.filter(|c| !c.is_dark) {
                    let hdr_slot = ui.painter().add(egui::Shape::Noop);
                    let hdr_resp = egui::Frame::none()
                        .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.set_min_height(18.0);
                            self.render_assistant_header(ui, entry, palette, actions);
                        });
                    crate::ui::theme::chat::paint_assistant_slate_header(
                        ui.painter(),
                        hdr_slot,
                        hdr_resp.response.rect,
                        &c,
                    );
                } else {
                    self.render_assistant_header(ui, entry, palette, actions);
                    ui.add_space(6.0);
                }

                let mut body_inner = |ui: &mut egui::Ui| {
                    // 2. Grouped per-turn step outputs inside one Assistant card, keeping all
                    // non-thinking text visible and placing the fixed-height expandable live
                    // thinking box at its chronological turn position.
                    let live_step_in_turn = live_thinking.map_or(1, |(turn_num, _, _)| {
                        entry.steps.iter().filter(|s| s.turn == turn_num).count() + 1
                    });
                    let fork_after_turn = entry.subagents.first().map(|s| s.after_turn);
                    let mut rendered_live_think = false;
                    let mut rendered_subagents = entry.subagents.is_empty();
                    let mut copy_text: Option<String> = None;
                    let mut copy_is_improved = false;
                    if visible_count == 0 {
                        let think_after_fork = live_thinking.is_some_and(|(t, _, _)| {
                            fork_after_turn.is_some_and(|after| t > after)
                        });
                        if !think_after_fork
                            && let Some((turn_num, think_text, started_at)) = live_thinking
                        {
                            render_live_thinking_box(
                                ui,
                                entry.job_id,
                                turn_num,
                                live_step_in_turn,
                                think_text,
                                started_at,
                                palette,
                            );
                            if !rendered_subagents {
                                ui.add_space(6.0);
                            }
                        }
                        if !rendered_subagents {
                            render_subagents_panel(
                                ui,
                                entry.job_id,
                                &entry.subagents,
                                palette,
                                msg_font_size,
                            );
                        }
                        if think_after_fork
                            && let Some((turn_num, think_text, started_at)) = live_thinking
                        {
                            ui.add_space(6.0);
                            render_live_thinking_box(
                                ui,
                                entry.job_id,
                                turn_num,
                                live_step_in_turn,
                                think_text,
                                started_at,
                                palette,
                            );
                        } else if entry.pending {
                            ui.label(
                                egui::RichText::new("Waiting in queue...")
                                    .size(msg_font_size)
                                    .color(palette.muted)
                                    .italics(),
                            );
                        } else if rendered_subagents
                            && live_thinking.is_none()
                            && entry.status == AiStatus::Running
                            && entry.active_retry.is_none()
                        {
                            ui.label(
                                egui::RichText::new(if entry.stop_requested {
                                    "Stopping..."
                                } else {
                                    "Generating response..."
                                })
                                .size(msg_font_size)
                                .color(palette.muted)
                                .italics(),
                            );
                        }
                    } else {
                        for (idx, turn_out) in entry.visible_turns().enumerate() {
                            if !rendered_subagents
                                && let Some(after) = fork_after_turn
                                && turn_out.turn > after
                            {
                                ui.add_space(6.0);
                                render_subagents_panel(
                                    ui,
                                    entry.job_id,
                                    &entry.subagents,
                                    palette,
                                    msg_font_size,
                                );
                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(4.0);
                                rendered_subagents = true;
                            } else if idx > 0 {
                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(4.0);
                            }
                            if !rendered_live_think
                                && let Some((think_turn, think_text, started_at)) = live_thinking
                                && think_turn <= turn_out.turn
                            {
                                render_live_thinking_box(
                                    ui,
                                    entry.job_id,
                                    think_turn,
                                    live_step_in_turn,
                                    think_text,
                                    started_at,
                                    palette,
                                );
                                ui.add_space(6.0);
                                rendered_live_think = true;
                            }
                            if multi {
                                pill_badge_tip(
                                    ui,
                                    &format!("Step {}", turn_out.turn),
                                    palette.info,
                                    true,
                                    "Output emitted by the model during this turn.",
                                );
                                ui.add_space(4.0);
                            }
                            let step_copy = self.render_assistant_body(
                                ui,
                                entry,
                                &turn_out.content,
                                palette,
                                msg_font_size,
                            );
                            if idx + 1 == visible_count {
                                copy_is_improved = entry.action_label.is_some()
                                    && step_copy.as_deref() != Some(turn_out.content.as_str());
                                copy_text = step_copy;
                            }
                        }
                        if !rendered_subagents {
                            ui.add_space(6.0);
                            render_subagents_panel(
                                ui,
                                entry.job_id,
                                &entry.subagents,
                                palette,
                                msg_font_size,
                            );
                        }
                        if !rendered_live_think
                            && let Some((think_turn, think_text, started_at)) = live_thinking
                        {
                            ui.add_space(6.0);
                            ui.separator();
                            ui.add_space(4.0);
                            render_live_thinking_box(
                                ui,
                                entry.job_id,
                                think_turn,
                                live_step_in_turn,
                                think_text,
                                started_at,
                                palette,
                            );
                        }
                    }

                    // Inline live retry countdown (visible even when Steps & Debug Details is collapsed).
                    if entry.status == AiStatus::Running
                        && !entry.pending
                        && let Some(ref retry) = entry.active_retry
                    {
                        if visible_count > 0 {
                            ui.add_space(6.0);
                        }
                        let rem_secs = retry_remaining_secs(retry.resume_at);
                        request_retry_tick(ui.ctx(), retry.resume_at);
                        let next_attempt = retry.attempt.saturating_add(1).min(retry.max_attempts);
                        let status_line = if rem_secs > 0 {
                            format!(
                                "Attempt {}/{} failed — waiting {}s before retry {}/{} ({})...",
                                retry.attempt,
                                retry.max_attempts,
                                rem_secs,
                                next_attempt,
                                retry.max_attempts,
                                retry.wait_source_label()
                            )
                        } else {
                            format!(
                                "Attempt {}/{} failed — sending retry {}/{}...",
                                retry.attempt, retry.max_attempts, next_attempt, retry.max_attempts
                            )
                        };
                        egui::Frame::none()
                            .fill(palette.subtle_bg)
                            .stroke(egui::Stroke::new(1.0, palette.warn))
                            .rounding(6.0)
                            .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(status_line)
                                            .color(palette.warn)
                                            .strong(),
                                    )
                                    .wrap(true),
                                );
                                if !retry.reason.trim().is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&retry.reason)
                                                .monospace()
                                                .color(palette.muted),
                                        )
                                        .wrap(true),
                                    );
                                }
                            });
                    }

                    if entry.stopped {
                        if visible_count > 0 || !entry.subagents.is_empty() {
                            ui.add_space(6.0);
                        }
                        egui::Frame::none()
                            .fill(palette.subtle_bg)
                            .stroke(egui::Stroke::new(1.0, palette.warn))
                            .rounding(6.0)
                            .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    egui::RichText::new(
                                        "Stopped by user — not recorded in PMM memory or database.",
                                    )
                                    .color(palette.warn)
                                    .strong(),
                                );
                            });
                    }

                    // 4. Single-line summary bar & collapsible step trace (omitted on DB-restored cards without run metrics).
                    if !entry.usage.endpoint.is_empty() || entry.usage.turns_used > 0 {
                        ui.add_space(8.0);
                        self.render_summary_bar(ui, entry, palette);
                    } else {
                        ui.add_space(4.0);
                    }
                    self.render_debug_details(ui, entry, palette);

                    // 5. Footer action row (`Rerun` and `Copy` only).
                    self.render_card_footer(
                        ui,
                        entry,
                        palette,
                        copy_text,
                        copy_is_improved,
                        actions,
                    );
                };
                if is_slate_card {
                    egui::Frame::none()
                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                        .show(ui, body_inner);
                } else {
                    body_inner(ui);
                }
            })
            .response;
        if let Some(c) = palette.citadel {
            ui.painter().set(
                bg_idx,
                crate::ui::theme::chat::chat_card_shape(
                    card_resp.rect,
                    palette.assistant_bg,
                    c.line_gold_primary,
                    &c,
                ),
            );
            ui.add_space(4.0);
            let total_tokens = entry
                .usage
                .total_prompt_tokens()
                .saturating_add(entry.usage.total_completion_tokens());
            let divider_label = if entry.usage.turns_used > 0 || total_tokens > 0 {
                format!(
                    "TURN {} · {} token",
                    entry.usage.turns_used.max(1),
                    total_tokens
                )
            } else {
                "CONVERSATION".to_string()
            };
            crate::ui::theme::chat::paint_filigree_divider(ui, &divider_label, &c);
        } else {
            ui.painter().set(
                bg_idx,
                egui::Shape::Vec(vec![
                    egui::Shape::rect_filled(card_resp.rect, 10.0, palette.assistant_bg),
                    egui::Shape::rect_stroke(
                        card_resp.rect,
                        10.0,
                        egui::Stroke::new(1.0, palette.assistant_border),
                    ),
                ]),
            );
        }
    }

    fn render_assistant_header(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        palette: &UiPalette,
        actions: &mut CardActions,
    ) {
        ui.horizontal_wrapped(|ui| {
            let slate_pills = palette
                .citadel
                .as_ref()
                .and_then(crate::ui::theme::chat::slate_header_pill_colors);
            let is_slate_card = slate_pills.is_some();
            let header = if entry.usage.model.trim().is_empty() {
                "Assistant".to_string()
            } else {
                format!("Assistant ({})", entry.usage.model)
            };
            let title_col = if is_slate_card {
                egui::Color32::WHITE
            } else {
                palette.succ
            };
            ui.label(egui::RichText::new(header).strong().color(title_col));
            // Status badges always precede interactive buttons: `[status] [status] [button]`.
            let mut stop_tooltip: Option<&str> = None;
            let light_pill = |ui: &mut egui::Ui,
                              label: &str,
                              fg: egui::Color32,
                              bg: egui::Color32,
                              border: egui::Color32,
                              tip: &str| {
                crate::ui::theme::pill_badge_filled(ui, label, fg, bg, border, false)
                    .on_hover_text(tip);
            };
            match entry.status {
                AiStatus::Running => {
                    if entry.pending {
                        if is_slate_card {
                            light_pill(
                                ui,
                                "Pending",
                                egui::Color32::from_rgb(0x8A, 0x52, 0x0A),
                                egui::Color32::from_rgb(0xFE, 0xF3, 0xDB),
                                egui::Color32::from_rgb(0xF2, 0xC9, 0x7D),
                                "Queued behind the active request; starts automatically when it finishes.",
                            );
                        } else {
                            pill_badge_tip(
                                ui,
                                "Pending",
                                palette.warn,
                                false,
                                "Queued behind the active request; starts automatically when it finishes.",
                            );
                        }
                        stop_tooltip = Some("Cancel this queued request before it starts");
                    } else if entry.stop_requested {
                        ui.spinner();
                        if is_slate_card {
                            light_pill(
                                ui,
                                "Stopping...",
                                egui::Color32::from_rgb(0x8A, 0x52, 0x0A),
                                egui::Color32::from_rgb(0xFE, 0xF3, 0xDB),
                                egui::Color32::from_rgb(0xF2, 0xC9, 0x7D),
                                "Waiting for the active request and any sub-agents to finish cancelling.",
                            );
                        } else {
                            pill_badge_tip(
                                ui,
                                "Stopping...",
                                palette.warn,
                                false,
                                "Waiting for the active request and any sub-agents to finish cancelling.",
                            );
                        }
                    } else {
                        ui.spinner();
                        if let Some(ref retry) = entry.active_retry {
                            let badge = format_retry_badge(ui.ctx(), retry);
                            let tip = format!(
                                "Waiting before next attempt ({}).\n{}",
                                retry.wait_source_label(),
                                retry.reason
                            );
                            if is_slate_card {
                                light_pill(
                                    ui,
                                    &badge,
                                    egui::Color32::from_rgb(0x8A, 0x52, 0x0A),
                                    egui::Color32::from_rgb(0xFE, 0xF3, 0xDB),
                                    egui::Color32::from_rgb(0xF2, 0xC9, 0x7D),
                                    &tip,
                                );
                            } else {
                                pill_badge_tip(ui, &badge, palette.warn, false, &tip);
                            }
                        } else if is_slate_card {
                            light_pill(
                                ui,
                                "Streaming...",
                                egui::Color32::from_rgb(0x1E, 0x4E, 0x8C),
                                egui::Color32::from_rgb(0xE0, 0xF0, 0xFE),
                                egui::Color32::from_rgb(0x9C, 0xC8, 0xF5),
                                "Receiving live tokens from endpoint.",
                            );
                        } else {
                            pill_badge_tip(
                                ui,
                                "Streaming...",
                                palette.info,
                                false,
                                "Receiving live tokens from endpoint.",
                            );
                        }
                        stop_tooltip = Some(
                            "Stop this request and exclude it from PMM memory and database",
                        );
                    }
                }
                AiStatus::Done => {
                    if let Some(((bg, border, fg), _)) = slate_pills {
                        light_pill(ui, "Done", fg, bg, border, "Response completed successfully.");
                    } else if let Some(c) = palette.citadel {
                        crate::ui::theme::pill_badge_filled(
                            ui,
                            "Done",
                            c.accent_success,
                            c.accent_success_bg,
                            egui::Color32::from_rgba_unmultiplied(
                                c.accent_success.r(),
                                c.accent_success.g(),
                                c.accent_success.b(),
                                120,
                            ),
                            false,
                        )
                        .on_hover_text("Response completed successfully.");
                    } else {
                        pill_badge_tip(
                            ui,
                            "Done",
                            palette.succ,
                            false,
                            "Response completed successfully.",
                        );
                    }
                }
                AiStatus::Failed => {
                    if entry.stopped {
                        if is_slate_card {
                            light_pill(
                                ui,
                                "Stopped",
                                egui::Color32::from_rgb(0x8A, 0x52, 0x0A),
                                egui::Color32::from_rgb(0xFE, 0xF3, 0xDB),
                                egui::Color32::from_rgb(0xF2, 0xC9, 0x7D),
                                "Stopped by user. Not recorded in PMM memory or database.",
                            );
                        } else {
                            pill_badge_tip(
                                ui,
                                "Stopped",
                                palette.warn,
                                false,
                                "Stopped by user. Not recorded in PMM memory or database.",
                            );
                        }
                    } else if is_slate_card {
                        light_pill(
                            ui,
                            "Failed",
                            egui::Color32::from_rgb(0x9B, 0x22, 0x35),
                            egui::Color32::from_rgb(0xFD, 0xE6, 0xE9),
                            egui::Color32::from_rgb(0xF0, 0xA8, 0xB3),
                            "The request encountered an error. Check Steps & Debug Details.",
                        );
                    } else {
                        pill_badge_tip(
                            ui,
                            "Failed",
                            palette.err,
                            false,
                            "The request encountered an error. Check Steps & Debug Details.",
                        );
                    }
                }
            }
            if !entry.in_memory {
                if let Some((_, (bg, border, fg))) = slate_pills {
                    light_pill(
                        ui,
                        "Stateless",
                        fg,
                        bg,
                        border,
                        "Not stored in PMM chat memory.",
                    );
                } else {
                    pill_badge_tip(
                        ui,
                        "Stateless",
                        palette.muted,
                        true,
                        "Not stored in PMM chat memory.",
                    );
                }
            }
            if let Some(tip) = stop_tooltip {
                let clicked = if is_slate_card {
                    ui.add(
                        egui::Button::new(
                            egui::RichText::new("Stop")
                                .small()
                                .color(egui::Color32::from_rgb(0x33, 0x4E, 0x68)),
                        )
                        .fill(egui::Color32::from_rgb(0xF4, 0xF8, 0xFB))
                        .stroke(egui::Stroke::new(
                            1.0,
                            egui::Color32::from_rgb(0xC3, 0xD4, 0xE4),
                        ))
                        .rounding(3.0)
                        .small(),
                    )
                    .on_hover_text(tip)
                    .clicked()
                } else {
                    ui.small_button("Stop").on_hover_text(tip).clicked()
                };
                if clicked {
                    actions.stop_id = Some(entry.job_id);
                }
            }
            if !entry.in_memory && entry.status == AiStatus::Done && !entry.stopped {
                let tip = "Insert this prompt and final response into PMM chat history";
                let clicked = if is_slate_card {
                    ui.add(
                        egui::Button::new(
                            egui::RichText::new("+ Add to Memory")
                                .small()
                                .color(egui::Color32::from_rgb(0x33, 0x4E, 0x68)),
                        )
                        .fill(egui::Color32::from_rgb(0xF4, 0xF8, 0xFB))
                        .stroke(egui::Stroke::new(
                            1.0,
                            egui::Color32::from_rgb(0xC3, 0xD4, 0xE4),
                        ))
                        .rounding(3.0)
                        .small(),
                    )
                    .on_hover_text(tip)
                    .clicked()
                } else {
                    ui.small_button("+ Add to Memory")
                        .on_hover_text(tip)
                        .clicked()
                };
                if clicked {
                    actions.add_to_memory_id = Some(entry.job_id);
                }
            }
        });
    }

    /// Renders the single-line summary bar: `Turns:X Steps:Y | Token In:A Out:B | Z.Z s`.
    fn render_summary_bar(&self, ui: &mut egui::Ui, entry: &ChatEntry, palette: &UiPalette) {
        let duration_secs = format!("{:.1} s", entry.usage.total_duration_ms as f64 / 1000.0);

        let slate = palette
            .citadel
            .as_ref()
            .and_then(crate::ui::theme::chat::slate_card_colors);
        let (fill, border, rounding, text_col, sep_col) = match slate {
            Some((t_bg, t_border, _, _, body_fg, muted_fg)) => {
                (t_bg, t_border, 3.0, body_fg, muted_fg)
            }
            None => (
                palette.subtle_bg,
                palette.assistant_border,
                6.0,
                palette.body,
                palette.muted,
            ),
        };
        let frame_resp = egui::Frame::none()
            .fill(fill)
            .stroke(egui::Stroke::new(1.0, border))
            .rounding(rounding)
            .inner_margin(egui::Margin::symmetric(8.0, 4.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let sep = |ui: &mut egui::Ui| {
                        ui.label(egui::RichText::new(" | ").monospace().color(sep_col));
                    };
                    ui.label(
                        egui::RichText::new(format!(
                            "Turns:{} Steps:{}",
                            entry.usage.turns_used,
                            entry.steps.len()
                        ))
                        .monospace()
                        .color(text_col),
                    );
                    sep(ui);
                    ui.label(
                        egui::RichText::new(format!(
                            "Token In:{} Out:{}",
                            entry.usage.total_prompt_tokens(),
                            entry.usage.total_completion_tokens()
                        ))
                        .monospace()
                        .color(text_col),
                    );
                    sep(ui);
                    ui.label(
                        egui::RichText::new(duration_secs)
                            .monospace()
                            .color(text_col),
                    );
                });
            });
        if let Some(ref c) = palette.citadel {
            crate::ui::theme::chat::paint_assistant_telemetry_accent(
                ui.painter(),
                frame_resp.response.rect,
                c,
            );
        }
    }

    /// Renders collapsible `Steps & Debug Details` with structured run metadata (endpoint,
    /// format, think mode, sampling limits, timings, tokens, stop reason) followed by per-turn
    /// `T<n> Step <k>` trace cards with context folded by default.
    fn render_debug_details(&self, ui: &mut egui::Ui, entry: &ChatEntry, palette: &UiPalette) {
        let has_metadata = !entry.usage.endpoint.is_empty() || entry.usage.turns_used > 0;
        if entry.steps.is_empty() && !has_metadata {
            return;
        }

        ui.add_space(4.0);
        egui::CollapsingHeader::new(
            egui::RichText::new("Steps & Debug Details").color(palette.muted),
        )
        .id_source(("ai_chat_steps", entry.job_id))
        .default_open(entry.status == AiStatus::Failed && !entry.stopped)
        .show(ui, |ui| {
            self.render_run_metadata_card(ui, entry, palette);

            if entry.steps.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("No reasoning or tool steps recorded for this run.")
                        .italics()
                        .color(palette.muted),
                );
                return;
            }

            // Track 1-indexed step number within each turn (`T1 Step 1`, `T1 Step 2`, `T2 Step 1`).
            let mut last_turn = 0usize;
            let mut step_in_turn = 0usize;

            for (s_idx, step) in entry.steps.iter().enumerate() {
                if step.turn != last_turn {
                    last_turn = step.turn;
                    step_in_turn = 1;
                } else {
                    step_in_turn += 1;
                }

                let badge_color = match step.kind {
                    AgentStepKind::Reasoning => palette.info,
                    AgentStepKind::Tool => palette.warn,
                    AgentStepKind::Error => palette.err,
                };
                ui.push_id(s_idx, |ui| {
                    ui.add_space(4.0);
                    egui::Frame::none()
                        .fill(palette.subtle_bg)
                        .stroke(egui::Stroke::new(1.0, palette.assistant_border))
                        .rounding(6.0)
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                pill_badge_tip(
                                    ui,
                                    step.kind.label(),
                                    badge_color,
                                    false,
                                    step.kind.description(),
                                );
                                let header_text = if step.summary.is_empty() {
                                    format!("T{} Step {}", step.turn, step_in_turn)
                                } else {
                                    format!("T{} Step {} {}", step.turn, step_in_turn, step.summary)
                                };
                                ui.label(
                                    egui::RichText::new(header_text)
                                        .strong()
                                        .color(palette.body),
                                );
                                if step.duration_ms > 0 {
                                    ui.label(
                                        egui::RichText::new(format_duration_ms(step.duration_ms))
                                            .monospace()
                                            .color(palette.muted),
                                    );
                                }
                                if step.prompt_tokens > 0 || step.completion_tokens > 0 {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "In: {}, Out: {} Token",
                                            step.prompt_tokens, step.completion_tokens
                                        ))
                                        .monospace()
                                        .color(palette.muted),
                                    );
                                }
                            });
                            if !step.detail.is_empty() {
                                ui.add_space(2.0);
                                egui::CollapsingHeader::new(
                                    egui::RichText::new("Context / Details").color(palette.muted),
                                )
                                .id_source(("ai_step_detail", entry.job_id, s_idx))
                                .default_open(step.kind == AgentStepKind::Error)
                                .show(ui, |ui| {
                                    if !step.previews.is_empty() {
                                        // Render each `[P#]` index entry with a hover tooltip (no per-line String alloc).
                                        for line in step.detail.lines() {
                                            let trimmed = line.trim();
                                            let matched_preview = trimmed
                                                .strip_prefix('[')
                                                .and_then(|rest| {
                                                    rest.split_once(']').map(|(id, _)| id)
                                                })
                                                .and_then(|id| {
                                                    step.previews
                                                        .iter()
                                                        .find(|(pid, _)| pid == id)
                                                        .map(|(_, p)| p.as_str())
                                                });
                                            let resp = ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(line)
                                                        .monospace()
                                                        .color(palette.body),
                                                )
                                                .wrap(true),
                                            );
                                            if let Some(preview) = matched_preview {
                                                resp.on_hover_text(preview);
                                            }
                                        }
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&step.detail)
                                                    .monospace()
                                                    .color(palette.body),
                                            )
                                            .wrap(true),
                                        );
                                    }
                                });
                            }
                        });
                });
            }
        });
    }

    /// Renders a structured two-column metadata card inside `Steps & Debug Details`.
    fn render_run_metadata_card(&self, ui: &mut egui::Ui, entry: &ChatEntry, palette: &UiPalette) {
        let u = &entry.usage;
        let is_ollama = u.api_format == crate::config::AiApiFormat::Ollama;

        egui::Frame::none()
            .fill(palette.subtle_bg)
            .stroke(egui::Stroke::new(1.0, palette.assistant_border))
            .rounding(6.0)
            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
            .show(ui, |ui| {
                let card_w = ui.available_width();
                ui.set_width(card_w);
                egui::Grid::new(("ai_run_meta_grid", entry.job_id))
                    .num_columns(2)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        let key = |ui: &mut egui::Ui, label: &str| {
                            ui.label(egui::RichText::new(label).strong().color(palette.muted));
                        };

                        // Endpoint + format badge kept on a single truncated line so long URLs
                        // never bloat the card or widen the panel; hover to view, click to copy.
                        let meta_col0_w = ui.fonts(|f| {
                            let fid = egui::TextStyle::Body.resolve(ui.style());
                            ["Endpoint", "Mode", "Config", "Timing", "Tokens"]
                                .iter()
                                .map(|l| {
                                    f.layout_no_wrap((*l).to_string(), fid.clone(), palette.muted)
                                        .size()
                                        .x
                                })
                                .fold(0.0_f32, f32::max)
                        });
                        let val_max_w = (card_w - meta_col0_w - 18.0).max(60.0);
                        key(ui, "Endpoint");
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            ui.set_max_width(val_max_w);
                            pill_badge_tip(
                                ui,
                                u.api_format.label(),
                                if is_ollama {
                                    palette.info
                                } else {
                                    palette.succ
                                },
                                false,
                                crate::config::AiApiFormat::COMPARISON_TOOLTIP,
                            );
                            if u.endpoint.is_empty() {
                                ui.label(egui::RichText::new("—").monospace().color(palette.muted));
                            } else {
                                let url_resp = ui
                                    .add(
                                        egui::Label::new(
                                            egui::RichText::new(&u.endpoint)
                                                .monospace()
                                                .color(palette.body),
                                        )
                                        .truncate(true)
                                        .sense(egui::Sense::click()),
                                    )
                                    .on_hover_text(format!("{}\n(Click to copy URL)", u.endpoint));
                                if url_resp.clicked() {
                                    ui.ctx().copy_text(u.endpoint.clone());
                                }
                            }
                        });
                        ui.end_row();

                        // Think mode + stop reason + memory mode.
                        key(ui, "Mode");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let think_color = if u.think_mode.is_enabled() {
                                palette.info
                            } else {
                                palette.muted
                            };
                            pill_badge_tip(
                                ui,
                                &format!("Think: {}", u.think_mode.label()),
                                think_color,
                                true,
                                "Reasoning mode sent for this run (Ollama `think` or OpenAI `reasoning_effort`).",
                            );
                            pill_badge_tip(
                                ui,
                                if entry.in_memory { "PMM" } else { "Stateless" },
                                if entry.in_memory {
                                    palette.info
                                } else {
                                    palette.muted
                                },
                                true,
                                if entry.in_memory {
                                    "Included session conversation memory (PMM)."
                                } else {
                                    "Ran without session PMM chat history."
                                },
                            );
                            if let Some(ref reason) = u.stop_reason {
                                let stop_color = if reason == "length" {
                                    palette.warn
                                } else if reason == "error" {
                                    palette.err
                                } else {
                                    palette.succ
                                };
                                pill_badge_tip(
                                    ui,
                                    &format!("Stop: {}", reason),
                                    stop_color,
                                    true,
                                    "Termination reason reported by the endpoint (e.g. stop, length, tool_calls).",
                                );
                            }
                        });
                        ui.end_row();

                        // Sampling & limits.
                        key(ui, "Config");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let temp_text = match u.temperature {
                                Some(t) => format!("temp {:.2}", t),
                                None => "temp default".to_string(),
                            };
                            ui.label(
                                egui::RichText::new(temp_text)
                                    .monospace()
                                    .color(palette.body),
                            );
                            if u.max_tokens > 0 {
                                ui.label(
                                    egui::RichText::new(format!("· max_out {}", u.max_tokens))
                                        .monospace()
                                        .color(palette.body),
                                );
                            }
                            if is_ollama && u.num_ctx > 0 {
                                ui.label(
                                    egui::RichText::new(format!("· ctx {}", u.num_ctx))
                                        .monospace()
                                        .color(palette.body),
                                );
                            }
                            if u.max_turns > 0 {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "· turns {}/{}",
                                        u.turns_used, u.max_turns
                                    ))
                                    .monospace()
                                    .color(palette.muted),
                                );
                            }
                        });
                        ui.end_row();

                        // Timings (with token/s throughput when eval timing is reported).
                        key(ui, "Timing");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(
                                egui::RichText::new(format!(
                                    "total {}",
                                    format_duration_ms(u.total_duration_ms)
                                ))
                                .monospace()
                                .color(palette.body),
                            );
                            let load_text = if u.load_duration_ms > 0 {
                                format!("· load {}", format_duration_ms(u.load_duration_ms))
                            } else {
                                "· load —".to_string()
                            };
                            let load_resp = ui.label(
                                egui::RichText::new(load_text)
                                    .monospace()
                                    .color(if u.load_duration_ms > 0 {
                                        palette.body
                                    } else {
                                        palette.muted
                                    }),
                            );
                            if u.load_duration_ms == 0 {
                                load_resp.on_hover_text(
                                    "Model load time is reported by Ollama /api/chat and omitted by most OpenAI-compatible endpoints.",
                                );
                            }
                            let eval_text = if u.eval_duration_ms > 0 {
                                format!("· eval {}", format_duration_ms(u.eval_duration_ms))
                            } else {
                                "· eval —".to_string()
                            };
                            let eval_resp = ui.label(
                                egui::RichText::new(eval_text)
                                    .monospace()
                                    .color(if u.eval_duration_ms > 0 {
                                        palette.body
                                    } else {
                                        palette.muted
                                    }),
                            );
                            if u.eval_duration_ms == 0 {
                                eval_resp.on_hover_text(
                                    "Token eval time is reported by Ollama /api/chat; total time reflects wall-clock duration.",
                                );
                            }
                            if let Some(tps) = u.eval_tokens_per_sec() {
                                ui.label(
                                    egui::RichText::new(format!("({:.1} token/s)", tps))
                                        .monospace()
                                        .color(palette.succ),
                                );
                            }
                        });
                        ui.end_row();

                        // Token accounting.
                        key(ui, "Tokens");
                        let total_tok = u.prompt_tokens.saturating_add(u.completion_tokens);
                        ui.label(
                            egui::RichText::new(format!(
                                "in {}  ·  out {}  ·  total {}",
                                u.prompt_tokens, u.completion_tokens, total_tok
                            ))
                            .monospace()
                            .color(palette.body),
                        );
                        ui.end_row();
                    });
            });
    }

    fn render_card_footer(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        palette: &UiPalette,
        copy_text: Option<String>,
        copy_is_improved: bool,
        actions: &mut CardActions,
    ) {
        let show_rerun = entry.status != AiStatus::Running;
        let show_copy = copy_text.is_some();
        if !(show_rerun || show_copy) {
            return;
        }

        let slate = palette
            .citadel
            .as_ref()
            .and_then(crate::ui::theme::chat::slate_card_colors);
        ui.add_space(6.0);
        ui.separator();
        let footer_resp = ui.horizontal_wrapped(|ui| {
            let slate_style = |ui: &mut egui::Ui, label: &str, tip: &str| {
                if let Some((_, _, btn_bg, btn_border, _, btn_fg)) = slate {
                    ui.add(
                        egui::Button::new(egui::RichText::new(label).color(btn_fg))
                            .fill(btn_bg)
                            .stroke(egui::Stroke::new(1.0, btn_border))
                            .rounding(3.0),
                    )
                    .on_hover_text(tip)
                } else {
                    ui.button(label).on_hover_text(tip)
                }
            };
            if show_rerun
                && slate_style(
                    ui,
                    "Rerun",
                    "Drop this response from Chat & PMM and rerun using the current model and Think settings",
                )
                .clicked()
            {
                actions.rerun_id = Some(entry.job_id);
            }
            if let Some(text) = copy_text {
                let label = if copy_is_improved {
                    "📋 Copy Improved"
                } else {
                    "📋 Copy"
                };
                if slate_style(ui, label, "Copy the final response text to the clipboard").clicked() {
                    ui.ctx().copy_text(text);
                }
            }
        });
        if let Some(ref c) = palette.citadel {
            crate::ui::theme::chat::paint_assistant_footer_accent(
                ui.painter(),
                footer_resp.response.rect,
                c,
            );
        }
    }

    /// Renders assistant response Markdown or structured `Errors Found` + LCS word diff.
    /// Returns the text payload for the footer Copy button.
    fn render_assistant_body(
        &self,
        ui: &mut egui::Ui,
        entry: &ChatEntry,
        summary: &str,
        palette: &UiPalette,
        msg_font_size: f32,
    ) -> Option<String> {
        let md_style = palette.markdown_style(msg_font_size);

        match parse_assistant_response(summary) {
            ParsedResponse::Plain(text) => {
                render_markdown(ui, text, &md_style);
                Some(text.to_string())
            }
            ParsedResponse::Structured {
                intro,
                errors,
                improved,
            } => {
                if !intro.is_empty() {
                    render_markdown(ui, intro, &md_style);
                    ui.add_space(8.0);
                }
                if !errors.is_empty() {
                    ui.label(
                        egui::RichText::new("Errors Found:")
                            .size(msg_font_size)
                            .strong()
                            .color(palette.err),
                    );
                    let err_style = MarkdownStyle {
                        accent: palette.err,
                        ..md_style
                    };
                    render_markdown(ui, errors, &err_style);
                    ui.add_space(8.0);
                }

                let candidates = collect_diff_candidates(entry);
                let matched_source = pick_best_diff_source(&candidates, improved);
                let heading = match matched_source {
                    Some((ref label, _)) => format!("Improved Text (Diff vs {}):", label),
                    None => "Improved Text:".to_string(),
                };
                ui.label(
                    egui::RichText::new(heading)
                        .size(msg_font_size)
                        .strong()
                        .color(palette.succ),
                );
                egui::Frame::none()
                    .fill(palette.subtle_bg)
                    .stroke(egui::Stroke::new(1.0, palette.assistant_border))
                    .rounding(6.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        if let Some((_, source_text)) = matched_source {
                            let font_id = egui::FontId::proportional(msg_font_size);
                            let job = build_diff_layout_job(
                                source_text,
                                improved,
                                font_id,
                                palette.body,
                                palette.err,
                                palette.succ,
                            );
                            ui.add(egui::Label::new(job).wrap(true));
                        } else {
                            render_markdown(ui, improved, &md_style);
                        }
                    });
                Some(improved.to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_preview_for_lines_keeps_short_text_and_slices_long_tail_safely() {
        assert_eq!(
            tail_preview_for_lines("line 1\nline 2", 5, 40),
            "line 1\nline 2"
        );

        let many = "L1\nL2\nL3\nL4\nL5\nL6\nL7\n";
        let tail = tail_preview_for_lines(many, 5, 40);
        assert_eq!(tail, "...L3\nL4\nL5\nL6\nL7");

        let long_line = format!("prefix {} suffix", "αβγδεζηθ ".repeat(30));
        let clipped = tail_preview_for_lines(&long_line, 2, 20);
        assert!(clipped.starts_with("..."));
        assert!(clipped.ends_with("suffix"));
        assert!(clipped.chars().count() <= 45);
    }
}
