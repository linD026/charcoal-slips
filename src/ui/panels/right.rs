use crate::config::{TerminalTheme, parse_hex};
use crate::monitor::{
    AiChatResource, EmbeddedPdfiumResource, MonitoredResource, TerminalLogResource,
    render_monitor_view,
};
use crate::ui::panels::{FoldStripButton, PanelSide, render_collapsible_side_panel};
use crate::{CCslipsApp, RightTab};
use eframe::egui;

fn highlight_logs(text: &str, font_size: f32, theme: &TerminalTheme) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let font = egui::FontId::monospace(font_size);

    let c_success = parse_hex(&theme.success);
    let c_error = parse_hex(&theme.error);
    let c_info = parse_hex(&theme.info);
    let c_ai = parse_hex(&theme.ai);
    let c_text = parse_hex(&theme.text);

    for line in text.lines() {
        let color = if line.contains("[ERROR]") || line.contains("[STDERR]") || line.contains("❌")
        {
            c_error
        } else if line.contains("[SUCCESS]") || line.contains("[FILE]") || line.contains("✅") {
            c_success
        } else if line.contains("[BUILD]") || line.contains("[SYSTEM]") {
            c_info
        } else if line.contains("[AI]") {
            c_ai
        } else {
            c_text
        };
        job.append(line, 0.0, egui::TextFormat::simple(font.clone(), color));
        job.append("\n", 0.0, egui::TextFormat::simple(font.clone(), color));
    }
    job
}

impl CCslipsApp {
    /// Renders the collapsible AI Index / Terminal / Monitor right panel.
    pub fn render_right_panel(&mut self, ctx: &egui::Context) {
        let mut is_open = self.config.ui.show_right_panel;
        let mut width = self.config.ui.right_panel_width;
        let active_tab = std::cell::Cell::new(self.active_right_tab);

        let strip = [
            FoldStripButton {
                icon: "💬",
                tooltip: "Chat",
                active: active_tab.get() == RightTab::Chat,
            },
            FoldStripButton {
                icon: "💻",
                tooltip: "Terminal",
                active: active_tab.get() == RightTab::Terminal,
            },
            FoldStripButton {
                icon: "📊",
                tooltip: "Monitor",
                active: active_tab.get() == RightTab::Monitor,
            },
            FoldStripButton {
                icon: "⚡",
                tooltip: "Performance",
                active: active_tab.get() == RightTab::Perf,
            },
        ];

        let palette = crate::ui::theme::UiPalette::from_app(self);
        let res = render_collapsible_side_panel(
            ctx,
            "right_panel",
            PanelSide::Right,
            "",
            &mut is_open,
            &mut width,
            200.0,
            &strip,
            palette.citadel.as_ref(),
            false,
            |ui| {
                let tabs = [
                    (RightTab::Chat, "💬 Chat"),
                    (RightTab::Terminal, "💻 Terminal"),
                    (RightTab::Monitor, "📊 Monitor"),
                    (RightTab::Perf, "⚡ Perf"),
                ];
                for (tab, label) in tabs {
                    let is_sel = active_tab.get() == tab;
                    let text = if let Some(c) = palette.citadel {
                        if is_sel {
                            egui::RichText::new(label).strong().color(c.text_primary)
                        } else {
                            egui::RichText::new(label).color(c.text_secondary)
                        }
                    } else if is_sel {
                        egui::RichText::new(label).strong()
                    } else {
                        egui::RichText::new(label).weak()
                    };
                    let resp = ui.add(egui::Button::new(text).frame(false));
                    if is_sel && let Some(c) = palette.citadel {
                        // Paint the active tab accent without adding extra horizontal chip padding.
                        let r = resp.rect.expand2(egui::vec2(2.0, 1.0));
                        // Soften the active tab top edge halfway between sidebar fill and gold.
                        let tab_top_edge = crate::ui::theme::lerp_color(
                            c.sidebar_grad[0],
                            c.line_gold_primary,
                            0.45,
                        );
                        ui.painter().line_segment(
                            [
                                egui::pos2(r.left(), r.top()),
                                egui::pos2(r.right(), r.top()),
                            ],
                            egui::Stroke::new(2.0, tab_top_edge),
                        );
                    }
                    if resp.clicked() {
                        active_tab.set(tab);
                    }
                }
            },
            |ui| match active_tab.get() {
                RightTab::Chat => {
                    self.render_ai_chat_tab(ui);
                }
                RightTab::Terminal => {
                    let terminal_theme = self.config.ui.active_theme().terminal.clone();

                    egui::ScrollArea::both()
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            let mut layouter =
                                move |ui: &egui::Ui, string: &str, wrap_width: f32| {
                                    let mut job = highlight_logs(string, 12.0, &terminal_theme);
                                    job.wrap.max_width = wrap_width;
                                    ui.fonts(|f| f.layout_job(job))
                                };
                            let mut log_view = self.terminal_log.as_str();
                            ui.add(
                                egui::TextEdit::multiline(&mut log_view)
                                    .desired_width(f32::INFINITY)
                                    .frame(false)
                                    .layouter(&mut layouter),
                            );
                        });
                }
                RightTab::Monitor => {
                    let ctx = ui.ctx().clone();
                    let mut log_res = TerminalLogResource(&mut self.terminal_log);
                    let mut ai_res = AiChatResource(&mut self.chat);
                    let mut pdfium_res = EmbeddedPdfiumResource;
                    let mut perf_res = crate::perf::PerfResource;

                    let mut resources: Vec<&mut dyn MonitoredResource> = vec![
                        &mut self.editor,
                        &mut log_res,
                        &mut self.workspace_intel,
                        &mut self.tag_stack,
                        &mut self.file_sync,
                        &mut self.pdf_state.texture_cache,
                        &mut self.pdf_state.metadata_cache,
                        &mut self.pdf_state.synctex,
                        &mut self.search_state,
                        &mut ai_res,
                        &mut pdfium_res,
                        &mut perf_res,
                    ];
                    for tab in &mut self.general_panel.tabs {
                        if let crate::ui::panels::general::GeneralTabItem::Editor(pane) = tab {
                            resources.push(&mut pane.editor);
                            resources.push(&mut pane.file_sync);
                        }
                    }
                    render_monitor_view(ui, &ctx, &mut resources);
                }
                RightTab::Perf => {
                    let _g = crate::perf_scope!("panel.perf_ui");
                    self.perf_panel.render(ui);
                }
            },
        );

        self.config.ui.show_right_panel = is_open;
        self.config.ui.right_panel_width = width;
        if let Some(idx) = res.strip_clicked {
            self.active_right_tab = match idx {
                0 => RightTab::Chat,
                1 => RightTab::Terminal,
                2 => RightTab::Monitor,
                _ => RightTab::Perf,
            };
        } else {
            self.active_right_tab = active_tab.get();
        }
        if res.toggled {
            self.editor.center_on_cursor();
            self.save_config();
        }
    }
}
