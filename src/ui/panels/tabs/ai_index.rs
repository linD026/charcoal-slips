//! Right-panel `🧠 AI Index` tab rendering live agent steps, debug telemetry, and LCS word diffs.

use crate::CCslipsApp;
use crate::ai::{AgentStepKind, IndexStatus};
use crate::config::parse_hex;
use crate::text_diff::build_diff_layout_job;
use eframe::egui;

impl CCslipsApp {
    /// Renders the `🧠 AI Index` tab inside the collapsible right panel.
    pub fn render_ai_index_tab(&mut self, ui: &mut egui::Ui) {
        let mut trigger_jump = None;
        let term_theme = &self.config.ui.active_theme().terminal;
        let (c_err, c_succ, c_info, c_warn) = (
            parse_hex(&term_theme.error),
            parse_hex(&term_theme.success),
            parse_hex(&term_theme.info),
            parse_hex(&term_theme.warning),
        );
        let muted_color = if self.config.ui.dark_mode {
            egui::Color32::from_rgb(200, 205, 213)
        } else {
            egui::Color32::from_rgb(72, 79, 88)
        };

        egui::ScrollArea::vertical().show(ui, |ui| {
            for entry in self.index_entries.iter().rev() {
                ui.push_id(entry.job_id, |ui| {
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            if ui.button("⮐ Jump to Selection").clicked() {
                                trigger_jump =
                                    Some((entry.file_path.clone(), entry.start_idx, entry.end_idx));
                            }
                            match entry.status {
                                IndexStatus::Running => {
                                    ui.spinner();
                                    ui.label(egui::RichText::new("Running...").color(c_info));
                                }
                                IndexStatus::Done => {
                                    ui.label(egui::RichText::new("Done").color(c_succ));
                                }
                                IndexStatus::Failed => {
                                    ui.label(egui::RichText::new("Failed").color(c_err));
                                }
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(
                                            entry.timestamp.format("%H:%M:%S").to_string(),
                                        )
                                        .color(muted_color),
                                    );
                                },
                            );
                        });

                        // Compact live telemetry summary strip.
                        let ctx_tag = match (entry.usage.fetched_prev, entry.usage.fetched_next) {
                            (true, true) => "prev+next",
                            (true, false) => "prev",
                            (false, true) => "next",
                            (false, false) => "none",
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "turns:{} | in:{} out:{} tok | {} ms | ctx:{}",
                                    entry.usage.turns_used,
                                    entry.usage.prompt_tokens,
                                    entry.usage.completion_tokens,
                                    entry.usage.total_duration_ms,
                                    ctx_tag
                                ))
                                .monospace()
                                .color(muted_color),
                            );
                        });

                        // Collapsible live step trace & debug details (auto-open while running/failed).
                        egui::CollapsingHeader::new(format!(
                            "Steps & Debug Details ({})",
                            entry.steps.len()
                        ))
                        .id_source(("ai_steps", entry.job_id))
                        .default_open(entry.status != IndexStatus::Done)
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "model: {} | endpoint: {} | load: {} ms | eval: {} ms",
                                    entry.usage.model,
                                    entry.usage.endpoint,
                                    entry.usage.load_duration_ms,
                                    entry.usage.eval_duration_ms
                                ))
                                .monospace()
                                .color(muted_color),
                            );
                            ui.separator();

                            if entry.steps.is_empty() {
                                ui.label(
                                    egui::RichText::new("Waiting for first model response...")
                                        .color(muted_color),
                                );
                            } else {
                                for (s_idx, step) in entry.steps.iter().enumerate() {
                                    let badge_color = match step.kind {
                                        AgentStepKind::Reasoning => c_info,
                                        AgentStepKind::ToolCall => c_warn,
                                        AgentStepKind::ToolResult => c_succ,
                                        AgentStepKind::Response => c_succ,
                                        AgentStepKind::Error => c_err,
                                    };
                                    ui.push_id(s_idx, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "[{}]",
                                                    step.kind.label()
                                                ))
                                                .strong()
                                                .monospace()
                                                .color(badge_color),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "T{} {}",
                                                    step.turn, step.summary
                                                ))
                                                .strong(),
                                            );
                                            if step.duration_ms > 0 {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "({} ms)",
                                                        step.duration_ms
                                                    ))
                                                    .color(muted_color),
                                                );
                                            }
                                            if step.prompt_tokens > 0 || step.completion_tokens > 0
                                            {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "in:{} out:{}",
                                                        step.prompt_tokens, step.completion_tokens
                                                    ))
                                                    .monospace()
                                                    .color(muted_color),
                                                );
                                            }
                                        });
                                        if !step.detail.is_empty() {
                                            egui::Frame::none()
                                                .fill(ui.visuals().faint_bg_color)
                                                .inner_margin(4.0)
                                                .show(ui, |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&step.detail)
                                                                .monospace(),
                                                        )
                                                        .wrap(true),
                                                    );
                                                });
                                        }
                                        ui.add_space(3.0);
                                    });
                                }
                            }
                        });

                        ui.separator();

                        let preview = if entry.selected_text.chars().count() > 80 {
                            let head: String = entry.selected_text.chars().take(80).collect();
                            format!("\"{}...\"", head)
                        } else {
                            format!("\"{}\"", entry.selected_text)
                        };
                        ui.label(egui::RichText::new("Original Text:").color(c_info));
                        ui.label(egui::RichText::new(preview).color(muted_color).italics());
                        ui.add_space(8.0);

                        if entry.ai_summary.is_empty() {
                            if entry.status == IndexStatus::Running {
                                ui.label(
                                    egui::RichText::new("Generating response...")
                                        .color(muted_color),
                                );
                            }
                            return;
                        }

                        let summary = &entry.ai_summary;
                        let split_marker = if summary.contains("**Improved Text:**") {
                            Some("**Improved Text:**")
                        } else if summary.contains("Improved Text:") {
                            Some("Improved Text:")
                        } else {
                            None
                        };

                        if let Some(marker) = split_marker {
                            let parts: Vec<&str> = summary.split(marker).collect();
                            let errors_part = parts[0].trim();
                            let improved_part = parts.get(1).unwrap_or(&"").trim();

                            let clean_errors = errors_part
                                .trim_start_matches("**Errors and logical gaps found:**")
                                .trim_start_matches("Errors and logical gaps found:")
                                .trim_start_matches("**Errors found:**")
                                .trim_start_matches("Errors found:")
                                .trim();

                            if !clean_errors.is_empty() {
                                ui.label(
                                    egui::RichText::new("Errors Found:").strong().color(c_err),
                                );
                                let mut err_idx = 1;
                                for line in clean_errors.lines() {
                                    let line = line.trim();
                                    if line.is_empty() {
                                        continue;
                                    }

                                    let cleaned_line =
                                        line.trim_start_matches('-').trim_start_matches('*').trim();
                                    if let Some((title, context)) = cleaned_line.split_once(':') {
                                        let clean_title =
                                            title.replace("**", "").trim().to_string();
                                        let clean_context =
                                            context.replace("**", "").trim().to_string();

                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ui.label(
                                                egui::RichText::new(format!("{}.", err_idx))
                                                    .strong()
                                                    .color(c_err),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!("{}:", clean_title))
                                                    .strong(),
                                            );
                                            ui.label(clean_context);
                                        });
                                    } else {
                                        let clean_line = cleaned_line.replace("**", "");
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ui.label(
                                                egui::RichText::new(format!("{}.", err_idx))
                                                    .strong()
                                                    .color(c_err),
                                            );
                                            ui.label(clean_line);
                                        });
                                    }
                                    err_idx += 1;
                                }
                                ui.add_space(8.0);
                            }

                            if !improved_part.is_empty() {
                                ui.label(
                                    egui::RichText::new("Improved Text (Diff):")
                                        .strong()
                                        .color(c_succ),
                                );

                                let font_id =
                                    egui::FontId::proportional(self.config.editor.font_size);
                                let default_color = ui.visuals().text_color();
                                let job = build_diff_layout_job(
                                    &entry.selected_text,
                                    improved_part,
                                    font_id,
                                    default_color,
                                    c_err,
                                    c_succ,
                                );

                                egui::Frame::none()
                                    .fill(ui.visuals().faint_bg_color)
                                    .inner_margin(6.0)
                                    .show(ui, |ui| {
                                        ui.add(egui::Label::new(job).wrap(true));
                                    });
                                ui.add_space(4.0);

                                if ui.button("📋 Copy Improved Text").clicked() {
                                    ui.output_mut(|o| o.copied_text = improved_part.to_string());
                                }
                            }
                        } else {
                            ui.label(egui::RichText::new("AI Response:").strong().color(c_info));
                            ui.label(summary);
                        }
                    });
                });
            }
        });

        if let Some((path, start, end)) = trigger_jump {
            self.open_file(path, true);
            self.jump_request = Some((start, end));
        }
    }
}
