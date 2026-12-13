use crate::config::parse_hex;
use crate::monitor::{
    AiIndexResource, EditorBufferResource, EmbeddedPdfiumResource, MonitoredResource,
    TerminalLogResource, render_monitor_view,
};
use crate::syntax_highlights::highlight_logs;
use crate::ui::panel::{FoldStripButton, PanelSide, render_collapsible_side_panel};
use crate::{CCslipsApp, RightTab};
use eframe::egui;

// ==========================================
// INLINE DIFF ENGINE (LCS ALGORITHM)
// ==========================================
#[derive(Clone, PartialEq)]
enum DiffKind {
    Keep,
    Insert,
    Delete,
}

fn compute_diff(old: &str, new: &str) -> Vec<(DiffKind, String)> {
    fn tokenize(s: &str) -> Vec<String> {
        let mut tokens = Vec::new();
        let mut buf = String::new();
        for c in s.chars() {
            if c.is_alphanumeric() {
                buf.push(c);
            } else {
                if !buf.is_empty() {
                    tokens.push(buf.clone());
                    buf.clear();
                }
                tokens.push(c.to_string());
            }
        }
        if !buf.is_empty() {
            tokens.push(buf);
        }
        tokens
    }

    let old_tokens = tokenize(old);
    let new_tokens = tokenize(new);
    let mut dp = vec![vec![0; new_tokens.len() + 1]; old_tokens.len() + 1];

    for i in 1..=old_tokens.len() {
        for j in 1..=new_tokens.len() {
            if old_tokens[i - 1] == new_tokens[j - 1] {
                dp[i][j] = dp[i - 1][j - 1] + 1;
            } else {
                dp[i][j] = dp[i - 1][j].max(dp[i][j - 1]);
            }
        }
    }

    let mut i = old_tokens.len();
    let mut j = new_tokens.len();
    let mut result = Vec::new();

    while i > 0 || j > 0 {
        if i > 0 && j > 0 && old_tokens[i - 1] == new_tokens[j - 1] {
            result.push((DiffKind::Keep, old_tokens[i - 1].clone()));
            i -= 1;
            j -= 1;
        } else if j > 0 && (i == 0 || dp[i][j - 1] >= dp[i - 1][j]) {
            result.push((DiffKind::Insert, new_tokens[j - 1].clone()));
            j -= 1;
        } else if i > 0 && (j == 0 || dp[i][j - 1] < dp[i - 1][j]) {
            result.push((DiffKind::Delete, old_tokens[i - 1].clone()));
            i -= 1;
        }
    }
    result.reverse();

    let mut compacted: Vec<(DiffKind, String)> = Vec::new();
    for (kind, text) in result {
        if let Some((last_kind, last_text)) = compacted.last_mut() {
            if *last_kind == kind {
                last_text.push_str(&text);
                continue;
            }
        }
        compacted.push((kind, text));
    }
    compacted
}

impl CCslipsApp {
    pub fn render_ai_index_tab(&mut self, ui: &mut egui::Ui) {
        let mut trigger_jump = None;
        let term_theme = &self.config.ui.active_theme().terminal;
        let (c_err, c_succ, c_info) = (
            parse_hex(&term_theme.error),
            parse_hex(&term_theme.success),
            parse_hex(&term_theme.info),
        );

        egui::ScrollArea::vertical().show(ui, |ui| {
            for entry in &self.index_entries {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        if ui.button("⮐ Jump to Selection").clicked() {
                            trigger_jump =
                                Some((entry.file_path.clone(), entry.start_idx, entry.end_idx));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(entry.timestamp.format("%H:%M:%S").to_string())
                                    .weak(),
                            );
                        });
                    });

                    ui.separator();

                    let preview = if entry.selected_text.len() > 80 {
                        format!("\"{}...\"", &entry.selected_text[..80])
                    } else {
                        format!("\"{}\"", entry.selected_text)
                    };
                    ui.label(egui::RichText::new("Original Text:").small().color(c_info));
                    ui.label(egui::RichText::new(preview).weak().italics());
                    ui.add_space(8.0);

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
                            .trim_start_matches("**Errors found:**")
                            .trim_start_matches("Errors found:")
                            .trim();

                        if !clean_errors.is_empty() {
                            ui.label(egui::RichText::new("Errors Found:").strong().color(c_err));
                            let mut err_idx = 1;
                            for line in clean_errors.lines() {
                                let line = line.trim();
                                if line.is_empty() {
                                    continue;
                                }

                                let cleaned_line =
                                    line.trim_start_matches('-').trim_start_matches('*').trim();
                                if let Some((title, context)) = cleaned_line.split_once(':') {
                                    let clean_title = title.replace("**", "").trim().to_string();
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

                            let diffs = compute_diff(&entry.selected_text, improved_part);
                            let mut job = egui::text::LayoutJob::default();

                            let font_id = egui::FontId::proportional(self.config.editor.font_size);
                            let default_color = ui.visuals().text_color();

                            for (kind, text) in diffs {
                                let (color, bg_color, is_strike) = match kind {
                                    DiffKind::Keep => {
                                        (default_color, egui::Color32::TRANSPARENT, false)
                                    }
                                    DiffKind::Insert => (
                                        c_succ,
                                        egui::Color32::from_rgba_unmultiplied(
                                            c_succ.r(),
                                            c_succ.g(),
                                            c_succ.b(),
                                            40,
                                        ),
                                        false,
                                    ),
                                    DiffKind::Delete => (
                                        c_err,
                                        egui::Color32::from_rgba_unmultiplied(
                                            c_err.r(),
                                            c_err.g(),
                                            c_err.b(),
                                            40,
                                        ),
                                        true,
                                    ),
                                };

                                let mut format = egui::TextFormat::simple(font_id.clone(), color);
                                format.background = bg_color;
                                if is_strike {
                                    format.strikethrough = egui::Stroke::new(1.0, color);
                                }
                                job.append(&text, 0.0, format);
                            }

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
            }
        });

        if let Some((path, start, end)) = trigger_jump {
            self.open_file(path, true);
            self.jump_request = Some((start, end));
        }
    }

    /// Renders the collapsible AI Index / Terminal / Monitor right panel.
    pub fn render_right_panel(&mut self, ctx: &egui::Context) {
        let mut is_open = self.config.ui.show_right_panel;
        let mut width = self.config.ui.right_panel_width;
        let active_tab = std::cell::Cell::new(self.active_right_tab);

        let strip = [
            FoldStripButton {
                icon: "🧠",
                tooltip: "AI Index",
                active: active_tab.get() == RightTab::Index,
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

        let res = render_collapsible_side_panel(
            ctx,
            "right_panel",
            PanelSide::Right,
            "",
            &mut is_open,
            &mut width,
            260.0,
            &strip,
            |ui| {
                let tabs = [
                    (RightTab::Index, "🧠 AI Index"),
                    (RightTab::Terminal, "💻 Terminal"),
                    (RightTab::Monitor, "📊 Monitor"),
                    (RightTab::Perf, "⚡ Perf"),
                ];
                for (tab, label) in tabs {
                    let text = if active_tab.get() == tab {
                        egui::RichText::new(label).strong()
                    } else {
                        egui::RichText::new(label).weak()
                    };
                    if ui.add(egui::Button::new(text).frame(false)).clicked() {
                        active_tab.set(tab);
                    }
                }
            },
            |ui| {
                match active_tab.get() {
                    RightTab::Index => {
                        self.render_ai_index_tab(ui);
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
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.terminal_log)
                                        .desired_width(f32::INFINITY)
                                        .frame(false)
                                        .layouter(&mut layouter),
                                );
                            });
                    }
                    RightTab::Monitor => {
                        let ctx = ui.ctx().clone();
                        let mut editor_res = EditorBufferResource(&self.editor_text);
                        let mut log_res = TerminalLogResource(&mut self.terminal_log);
                        let mut ai_res = AiIndexResource(&mut self.index_entries);
                        let mut pdfium_res = EmbeddedPdfiumResource;
                        let mut perf_res = crate::perf::PerfResource;

                        let mut resources: [&mut dyn MonitoredResource; 13] = [
                            &mut editor_res,
                            &mut self.editor_galley_cache,
                            &mut log_res,
                            &mut self.bib_cache,
                            &mut self.label_cache,
                            &mut self.workspace_intel,
                            &mut self.pdf_state.texture_cache,
                            &mut self.pdf_state.metadata_cache,
                            &mut self.pdf_state.synctex,
                            &mut self.search_state,
                            &mut ai_res,
                            &mut pdfium_res,
                            &mut perf_res,
                        ];
                        render_monitor_view(ui, &ctx, &mut resources);
                    }
                    RightTab::Perf => {
                        let _g = crate::perf_scope!("panel.perf_ui");
                        self.perf_panel.render(ui);
                    }
                }
            },
        );

        self.config.ui.show_right_panel = is_open;
        self.config.ui.right_panel_width = width;
        if let Some(idx) = res.strip_clicked {
            self.active_right_tab = match idx {
                0 => RightTab::Index,
                1 => RightTab::Terminal,
                2 => RightTab::Monitor,
                _ => RightTab::Perf,
            };
        } else {
            self.active_right_tab = active_tab.get();
        }
        if res.toggled {
            self.save_config();
        }
    }
}
