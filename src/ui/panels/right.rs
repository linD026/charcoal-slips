use crate::config::{TerminalTheme, parse_hex};
use crate::monitor::{
    AiChatResource, EmbeddedPdfiumResource, MonitoredResource, TerminalLogResource,
    render_monitor_view,
};
use crate::ui::panels::{FoldStripButton, PanelSide, render_collapsible_side_panel};
use crate::{CCslipsApp, RightTab};
use eframe::egui;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone)]
struct CachedTerminalGalley {
    log_len: usize,
    log_hash: u64,
    wrap_width_bits: u32,
    theme: TerminalTheme,
    galley: Arc<egui::Galley>,
}

fn hash_str(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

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
                            // Light-mode right panel uses a solid steel-slate active tab with white text.
                            let fg = if c.is_dark {
                                c.text_primary
                            } else {
                                egui::Color32::WHITE
                            };
                            egui::RichText::new(label).strong().color(fg)
                        } else {
                            egui::RichText::new(label).color(c.text_secondary)
                        }
                    } else if is_sel {
                        egui::RichText::new(label).strong()
                    } else {
                        egui::RichText::new(label).weak()
                    };
                    // Allocate the active-tab background slot before painting the label so T3's
                    // filled steel-slate tab backing always sits cleanly behind the text.
                    let bg_slot = (is_sel && palette.citadel.is_some())
                        .then(|| ui.painter().add(egui::Shape::Noop));
                    let resp = ui.add(egui::Button::new(text).frame(false));
                    if let Some(c) = palette.citadel {
                        if let Some(slot) = bg_slot {
                            crate::ui::theme::panels::paint_right_tab_accent_slot(
                                ui.painter(),
                                slot,
                                resp.rect,
                                &c,
                            );
                        } else {
                            crate::ui::theme::panels::paint_right_tab_inactive_tick(
                                ui.painter(),
                                resp.rect,
                                &c,
                            );
                        }
                    }
                    if resp.clicked() {
                        active_tab.set(tab);
                    }
                }
                if let Some(c) = palette.citadel {
                    let rem = ui.available_rect_before_wrap();
                    crate::ui::theme::chat::paint_right_tab_flourish(ui.painter(), rem, &c);
                }
            },
            |ui| match active_tab.get() {
                RightTab::Chat => {
                    self.render_ai_chat_tab(ui);
                }
                RightTab::Terminal => {
                    let terminal_theme = self.config.ui.active_theme().terminal.clone();
                    let cache_id = egui::Id::new("terminal_log_galley_cache");

                    egui::ScrollArea::both()
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            let mut layouter =
                                move |ui: &egui::Ui, string: &str, wrap_width: f32| {
                                    let log_len = string.len();
                                    let log_hash = hash_str(string);
                                    let wrap_width_bits = wrap_width.to_bits();
                                    if let Some(cached) = ui
                                        .ctx()
                                        .data(|d| d.get_temp::<CachedTerminalGalley>(cache_id))
                                        && cached.log_len == log_len
                                        && cached.log_hash == log_hash
                                        && cached.wrap_width_bits == wrap_width_bits
                                        && cached.theme == terminal_theme
                                    {
                                        return cached.galley;
                                    }
                                    let mut job = highlight_logs(string, 12.0, &terminal_theme);
                                    job.wrap.max_width = wrap_width;
                                    let galley = ui.fonts(|f| f.layout_job(job));
                                    ui.ctx().data_mut(|d| {
                                        d.insert_temp(
                                            cache_id,
                                            CachedTerminalGalley {
                                                log_len,
                                                log_hash,
                                                wrap_width_bits,
                                                theme: terminal_theme.clone(),
                                                galley: Arc::clone(&galley),
                                            },
                                        );
                                    });
                                    galley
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
