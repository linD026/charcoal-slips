//! Floating `🛠 Tools` window inspecting registered unified tools & their prompts.

use crate::CCslipsApp;
use crate::ai::tools::{ToolCaller, ToolScope, all_tools, tool_guidelines_for};
use crate::ui::theme::windows::{modal_section_frame, with_window_backdrop};
use crate::ui::theme::{UiPalette, pill_badge_tip};
use crate::ui::windows::floating_window;
use eframe::egui;

impl CCslipsApp {
    /// Renders the movable floating window listing unified AI tools (executable + prompt-only).
    pub fn render_tools_window(&mut self, ctx: &egui::Context) {
        if !self.show_tools_window {
            return;
        }
        let mut is_open = self.show_tools_window;
        let palette = UiPalette::from_app(self);

        floating_window(ctx, "🛠 AI Tools & System Prompts")
            .open(&mut is_open)
            .default_size([560.0, 480.0])
            .min_size([360.0, 260.0])
            .show(ctx, |ui| {
                with_window_backdrop(
                    ui,
                    palette.citadel.as_ref(),
                    |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                    modal_section_frame(ui, palette.citadel.as_ref()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(
                                "Unified tools combine executable context tools and prompt-only skills. \
                                 Each tool contributes a compact guideline to the general system prompt \
                                 and a follow-up prompt attached after tool output (or in place of execution \
                                 for prompt-only tools).",
                            )
                            .color(palette.muted),
                        );
                    });
                    ui.add_space(8.0);

                    for tool in all_tools() {
                        ui.push_id(tool.name, |ui| {
                            modal_section_frame(ui, palette.citadel.as_ref()).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("{} ({})", tool.label, tool.name))
                                            .strong()
                                            .color(palette.info),
                                    );
                                    let (kind_color, kind_tip) = if tool.has_executor {
                                        (
                                            palette.succ,
                                            "Runs local read-only code against the in-memory editor snapshot or workspace.",
                                        )
                                    } else {
                                        (
                                            palette.warn,
                                            "Skips code execution and injects its follow-up prompt on the next turn.",
                                        )
                                    };
                                    pill_badge_tip(
                                        ui,
                                        tool.kind_label(),
                                        kind_color,
                                        true,
                                        kind_tip,
                                    );
                                    let (scope_color, scope_tip) = match tool.scope {
                                        ToolScope::MainOnly => (
                                            palette.info,
                                            "Exposed only to the main orchestrator agent.",
                                        ),
                                        ToolScope::SubagentOnly => (
                                            palette.warn,
                                            "Exposed only to forked sub-agents.",
                                        ),
                                        ToolScope::Both => (
                                            palette.muted,
                                            "Available to both the main agent and sub-agents.",
                                        ),
                                    };
                                    pill_badge_tip(
                                        ui,
                                        tool.scope.label(),
                                        scope_color,
                                        true,
                                        scope_tip,
                                    );
                                    if tool.stateless_by_default {
                                        pill_badge_tip(
                                            ui,
                                            "Stateless",
                                            palette.muted,
                                            true,
                                            "Bypasses PMM history when triggered directly; opt in manually via '+ Add to Memory'.",
                                        );
                                    }
                                });
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new(tool.description).color(palette.body));
                                ui.add_space(6.0);

                                ui.label(
                                    egui::RichText::new(
                                        "Compact Guideline (in General System Prompt):",
                                    )
                                    .strong()
                                    .color(palette.succ),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(tool.guideline).color(palette.body),
                                    )
                                    .wrap(true),
                                );
                                ui.add_space(6.0);

                                ui.label(
                                    egui::RichText::new("Follow-Up / Execution System Prompt:")
                                        .strong()
                                        .color(palette.warn),
                                );
                                egui::Frame::none()
                                    .fill(palette.subtle_bg)
                                    .stroke(egui::Stroke::new(1.0, palette.assistant_border))
                                    .rounding(6.0)
                                    .inner_margin(6.0)
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(tool.followup_prompt)
                                                    .monospace()
                                                    .color(palette.body),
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
                                                    .color(palette.muted),
                                            )
                                            .wrap(true),
                                        );
                                    });
                            });
                            ui.add_space(6.0);
                        });
                    }

                    ui.separator();
                    egui::CollapsingHeader::new(
                        "Compiled Tool Guidelines Block (Main Agent Plan Phase)",
                    )
                    .id_source("compiled_tool_guidelines")
                    .show(ui, |ui| {
                        let block = tool_guidelines_for(ToolCaller::Main, None, &[]);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(block.trim())
                                    .monospace()
                                    .color(palette.body),
                            )
                            .wrap(true),
                        );
                    });
                });
                    },
                );
            });

        self.show_tools_window = is_open;
    }
}
