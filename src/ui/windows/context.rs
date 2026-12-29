//! Floating `Context & Compression` window visualizing PMM token usage by category
//! as a painted 2D cell grid and exposing hybrid compression controls.
//!
//! Uses pure `egui` painter shapes (filled rounded squares and hollow outlines) rather
//! than Unicode symbols like `◉` or `⛁` so rendering is crisp across all system fonts.

use crate::CCslipsApp;
use crate::ai::chat::compress_pmm_memory;
use crate::ai::pmm::memory::{AUTO_COMPRESS_PCT, format_tokens};
use crate::ui::theme::windows::{modal_section_frame, with_window_backdrop};
use crate::ui::theme::{UiPalette, pill_badge_tip};
use crate::ui::windows::floating_window;
use eframe::egui;

const GRID_COLS: usize = 16;
const GRID_ROWS: usize = 8;
const TOTAL_CELLS: usize = GRID_COLS * GRID_ROWS;

struct CategorySlice {
    label: &'static str,
    tokens: usize,
    color: egui::Color32,
    filled: bool,
}

impl CCslipsApp {
    /// Renders the movable floating `Context & Compression` status window when opened
    /// from the AI Chat `PMM` pill.
    pub fn render_context_window(&mut self, ctx: &egui::Context) {
        if !self.chat.show_context_window {
            return;
        }
        let mut is_open = self.chat.show_context_window;
        let palette = UiPalette::from_app(self);
        let has_ws = !self.config.build.working_directory.trim().is_empty();
        let usage = self.chat.context_usage(
            &self.config.ai,
            self.focused_editor_refs().0.is_some(),
            has_ws,
        );
        let auto_threshold = usage.limit_tokens.saturating_mul(AUTO_COMPRESS_PCT) / 100;

        let categories = [
            CategorySlice {
                label: "User messages",
                tokens: usage.user_tokens,
                color: palette.info,
                filled: true,
            },
            CategorySlice {
                label: "Assistant responses",
                tokens: usage.assistant_tokens,
                color: palette.succ,
                filled: true,
            },
            CategorySlice {
                label: "Compressed summary",
                tokens: usage.summary_tokens,
                color: egui::Color32::from_rgb(175, 140, 240),
                filled: true,
            },
            CategorySlice {
                label: "Tool calls & outputs",
                tokens: usage.tool_tokens,
                color: palette.warn,
                filled: true,
            },
            CategorySlice {
                label: "System prompt",
                tokens: usage.system_prompt_tokens,
                color: egui::Color32::from_rgb(110, 175, 195),
                filled: true,
            },
            CategorySlice {
                label: "System tools",
                tokens: usage.system_tools_tokens,
                color: egui::Color32::from_rgb(205, 150, 110),
                filled: true,
            },
            CategorySlice {
                label: "Free space",
                tokens: usage.free_tokens,
                color: palette.muted,
                filled: false,
            },
        ];

        // Allocate grid cells proportionally to each filled category; remainder is free space.
        let mut cell_colors: [Option<egui::Color32>; TOTAL_CELLS] = [None; TOTAL_CELLS];
        let mut cell_idx = 0usize;
        for cat in categories.iter().filter(|c| c.filled) {
            if cat.tokens == 0 {
                continue;
            }
            let frac = cat.tokens as f64 / usage.limit_tokens as f64;
            let count = ((frac * TOTAL_CELLS as f64).round() as usize).max(1);
            for _ in 0..count {
                if cell_idx >= TOTAL_CELLS {
                    break;
                }
                cell_colors[cell_idx] = Some(cat.color);
                cell_idx += 1;
            }
        }

        let mut compress_clicked = false;
        let mut reset_clicked = false;

        floating_window(ctx, "Context & Compression")
            .open(&mut is_open)
            .default_width(540.0)
            .default_height(360.0)
            .min_width(420.0)
            .show(ctx, |ui| {
                with_window_backdrop(
                    ui,
                    palette.citadel.as_ref(),
                    |ui| {
                let _inner_w = ui.available_width().max(320.0);
                modal_section_frame(ui, palette.citadel.as_ref()).show(ui, |ui| {
                    ui.set_width(ui.available_width());

                // Header: model · used/limit (pct%) + auto-compact note.
                let model_label = if self.config.ai.model.trim().is_empty() {
                    "(unset model)"
                } else {
                    self.config.ai.model.trim()
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}  ·  {}/{} tokens ({:.1}% est.)",
                            model_label,
                            format_tokens(usage.used_tokens),
                            format_tokens(usage.limit_tokens),
                            usage.usage_pct,
                        ))
                        .strong()
                        .color(if usage.usage_pct >= AUTO_COMPRESS_PCT as f32 {
                            palette.warn
                        } else {
                            palette.body
                        }),
                    );
                    let (strat_label, strat_color, strat_tip) =
                        match self.chat.memory.compression_strategy() {
                            Some("hybrid-llm") => (
                                "Hybrid LLM",
                                palette.succ,
                                "Older turns condensed by the LLM after deterministic boilerplate filtering.",
                            ),
                            Some("extractive-fallback") => (
                                "Extractive",
                                palette.warn,
                                "LLM call failed; deterministic extractive digest is active.",
                            ),
                            Some(other) => (other, palette.info, "Active compression strategy."),
                            None => (
                                "Uncompressed",
                                palette.muted,
                                "All PMM messages are currently sent verbatim.",
                            ),
                        };
                    pill_badge_tip(ui, strat_label, strat_color, true, strat_tip);
                });
                ui.label(
                    egui::RichText::new(format!(
                        "Auto-compact at {}% ({} tokens)  ·  Raw chat & .ccslips/ccslips.db keep all {} message(s)",
                        AUTO_COMPRESS_PCT,
                        format_tokens(auto_threshold),
                        self.chat.memory.len(),
                    ))
                    .small()
                    .color(palette.muted),
                );
                ui.add_space(8.0);

                // Main split: painted 2D usage grid (left) + category legend (right).
                ui.horizontal_top(|ui| {
                    let cell_sz = 10.0_f32;
                    let gap = 3.0_f32;
                    let grid_w = GRID_COLS as f32 * (cell_sz + gap) - gap;
                    let grid_h = GRID_ROWS as f32 * (cell_sz + gap) - gap;
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(grid_w, grid_h), egui::Sense::hover());
                    let painter = ui.painter();
                    for r in 0..GRID_ROWS {
                        for c in 0..GRID_COLS {
                            let idx = r * GRID_COLS + c;
                            let cell_rect = egui::Rect::from_min_size(
                                egui::pos2(
                                    rect.left() + c as f32 * (cell_sz + gap),
                                    rect.top() + r as f32 * (cell_sz + gap),
                                ),
                                egui::vec2(cell_sz, cell_sz),
                            );
                            if let Some(color) = cell_colors[idx] {
                                painter.rect_filled(cell_rect, 2.0, color);
                            } else {
                                painter.rect_stroke(
                                    cell_rect,
                                    2.0,
                                    egui::Stroke::new(1.0, palette.assistant_border),
                                );
                            }
                        }
                    }

                    ui.add_space(16.0);

                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("Token usage by category (est.)")
                                .strong()
                                .color(palette.body),
                        );
                        ui.add_space(4.0);
                        for cat in &categories {
                            let pct = (cat.tokens as f64 / usage.limit_tokens as f64) * 100.0;
                            ui.horizontal(|ui| {
                                let (swatch, _) = ui.allocate_exact_size(
                                    egui::vec2(9.0, 9.0),
                                    egui::Sense::hover(),
                                );
                                if cat.filled {
                                    ui.painter().rect_filled(swatch, 2.0, cat.color);
                                } else {
                                    ui.painter().rect_stroke(
                                        swatch,
                                        2.0,
                                        egui::Stroke::new(1.0, palette.assistant_border),
                                    );
                                }
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "{}: {} tokens ({:.1}%)",
                                            cat.label,
                                            format_tokens(cat.tokens),
                                            pct
                                        ))
                                        .monospace()
                                        .color(if cat.filled {
                                            palette.body
                                        } else {
                                            palette.muted
                                        }),
                                    )
                                    .wrap(true),
                                );
                            });
                        }
                    });
                });

                ui.add_space(10.0);
                ui.separator();

                // Action row.
                let has_uncompressed = !self.chat.memory.uncompressed_messages().is_empty();
                let has_summary = self.chat.memory.compressed_summary().is_some();
                ui.horizontal_wrapped(|ui| {
                    if self.chat.is_compressing {
                        ui.spinner();
                        ui.label(
                            egui::RichText::new("Compressing PMM context...")
                                .color(palette.info),
                        );
                    } else if ui
                        .add_enabled(has_uncompressed, egui::Button::new("Compress Now"))
                        .on_hover_text(
                            "Filter redundant boilerplate and summarize all current PMM messages into one compact checkpoint (keeps raw chat & DB intact).",
                        )
                        .clicked()
                    {
                        compress_clicked = true;
                    }
                    if has_summary
                        && ui
                            .button("Reset Compression")
                            .on_hover_text(
                                "Discard the compressed summary and send all raw PMM messages verbatim again.",
                            )
                            .clicked()
                    {
                        reset_clicked = true;
                    }
                    if has_summary {
                        ui.label(
                            egui::RichText::new(format!(
                                "Covers {} / {} message(s)",
                                self.chat.memory.compressed_count(),
                                self.chat.memory.len(),
                            ))
                            .small()
                            .color(palette.muted),
                        );
                    }
                });

                if let Some(ref err) = self.chat.compression_error {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("Note: {}", err))
                                .small()
                                .color(palette.warn),
                        )
                        .wrap(true),
                    );
                }

                if let Some(summary) = self.chat.memory.compressed_summary() {
                    ui.add_space(6.0);
                    egui::CollapsingHeader::new("Compressed Summary Preview")
                        .id_source("pmm_compressed_summary_preview")
                        .default_open(false)
                        .show(ui, |ui| {
                            let scroll_w = ui.spacing().scroll.bar_width
                                + ui.spacing().scroll.bar_inner_margin
                                + ui.spacing().scroll.bar_outer_margin;
                            let content_w = (ui.available_width() - scroll_w).max(160.0);
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .max_height(130.0)
                                .show(ui, |ui| {
                                    ui.set_max_width(content_w);
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(summary)
                                                .monospace()
                                                .color(palette.body),
                                        )
                                        .wrap(true),
                                    );
                                });
                        });
                }
                });
                    },
                );
            });

        self.chat.show_context_window = is_open;
        if compress_clicked {
            compress_pmm_memory(
                &mut self.chat,
                self.config.ai.clone(),
                self.tx_ai.clone(),
                ctx.clone(),
            );
        }
        if reset_clicked {
            self.chat.memory.reset_compression();
            self.chat.compression_error = None;
            self.append_log("[AI] Reset PMM compression checkpoint (raw history active)");
        }
    }
}
