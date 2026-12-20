//! Floating `🛠 Tools` window inspecting registered unified tools & their prompts.

use crate::CCslipsApp;
use crate::ai::tools::{all_tools, tool_guidelines_block};
use crate::config::parse_hex;
use crate::ui::windows::floating_window;
use eframe::egui;

impl CCslipsApp {
    /// Renders the movable floating window listing unified AI tools (executable + prompt-only).
    pub fn render_tools_window(&mut self, ctx: &egui::Context) {
        if !self.show_tools_window {
            return;
        }
        let mut is_open = self.show_tools_window;
        let term = &self.config.ui.active_theme().terminal;
        let c_info = parse_hex(&term.info);
        let c_succ = parse_hex(&term.success);
        let c_warn = parse_hex(&term.warning);
        let muted = if self.config.ui.dark_mode {
            egui::Color32::from_rgb(190, 198, 210)
        } else {
            egui::Color32::from_rgb(80, 88, 98)
        };
        let body = if self.config.ui.dark_mode {
            egui::Color32::from_rgb(240, 243, 248)
        } else {
            egui::Color32::from_rgb(24, 28, 34)
        };

        floating_window(ctx, "🛠 AI Tools & System Prompts")
            .open(&mut is_open)
            .default_size([560.0, 480.0])
            .min_size([360.0, 260.0])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(
                            "Unified tools combine executable context tools and prompt-only skills. \
                             Each tool contributes a compact guideline to the general system prompt \
                             and a follow-up prompt attached after tool output (or in place of execution \
                             for prompt-only tools).",
                        )
                        .color(muted),
                    );
                    ui.add_space(8.0);

                    for tool in all_tools() {
                        ui.push_id(tool.name, |ui| {
                            ui.group(|ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("{} ({})", tool.label, tool.name))
                                            .strong()
                                            .color(c_info),
                                    );
                                    let kind_color = if tool.has_executor { c_succ } else { c_warn };
                                    ui.label(
                                        egui::RichText::new(format!("[{}]", tool.kind_label()))
                                            .strong()
                                            .monospace()
                                            .color(kind_color),
                                    );
                                    if tool.stateless_by_default {
                                        ui.label(
                                            egui::RichText::new("[Stateless by default]")
                                                .monospace()
                                                .color(muted),
                                        );
                                    }
                                });
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new(tool.description).color(body));
                                ui.add_space(6.0);

                                ui.label(
                                    egui::RichText::new("Compact Guideline (in General System Prompt):")
                                        .strong()
                                        .color(c_succ),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(tool.guideline).color(body),
                                    )
                                    .wrap(true),
                                );
                                ui.add_space(6.0);

                                ui.label(
                                    egui::RichText::new("Follow-Up / Execution System Prompt:")
                                        .strong()
                                        .color(c_warn),
                                );
                                egui::Frame::none()
                                    .fill(ui.visuals().faint_bg_color)
                                    .rounding(6.0)
                                    .inner_margin(6.0)
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(tool.followup_prompt)
                                                    .monospace()
                                                    .color(body),
                                            )
                                            .wrap(true),
                                        );
                                    });

                                ui.add_space(4.0);
                                egui::CollapsingHeader::new("JSON Schema")
                                    .id_source(("tool_schema", tool.name))
                                    .show(ui, |ui| {
                                        let schema_str = serde_json::to_string_pretty(&tool.schema())
                                            .unwrap_or_default();
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(schema_str)
                                                    .monospace()
                                                    .color(muted),
                                            )
                                            .wrap(true),
                                        );
                                    });
                            });
                            ui.add_space(6.0);
                        });
                    }

                    ui.separator();
                    egui::CollapsingHeader::new("Compiled Tool Guidelines Block (attached to System Prompt)")
                        .id_source("compiled_tool_guidelines")
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(tool_guidelines_block().trim())
                                        .monospace()
                                        .color(body),
                                )
                                .wrap(true),
                            );
                        });
                });
            });

        self.show_tools_window = is_open;
    }
}
