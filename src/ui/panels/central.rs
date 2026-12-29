//! Central LaTeX editor panel rendering `VirtualCodeEditor`, vertical-edit cursors,
//! visible search/bracket overlays, and autocomplete popups.

use crate::CCslipsApp;
use crate::config::parse_hex;
use crate::editor::VirtualEditorOutput;
use crate::ui::panels::document_pane::{
    DeletedNoticeAction, TabChipAction, apply_sync_env_edits_for, render_bracket_matches_for,
    render_conflict_bottom_bar, render_deleted_file_notice_bar, render_editor_with_conflicts,
    render_file_tab_chip, render_search_matches_for, render_vertical_cursors_for,
};
use crate::ui::panels::general::FocusedEditor;
use eframe::egui;

impl CCslipsApp {
    pub fn render_highlight_matches(&mut self, ui: &mut egui::Ui, output: &VirtualEditorOutput) {
        if output.changed && self.search_state.is_active {
            self.perform_search(false, false);
        }
        let theme = self.config.ui.active_theme();
        render_search_matches_for(
            ui,
            &mut self.editor,
            &self.search_state,
            self.current_file.as_deref(),
            &theme.search.match_bg,
            &theme.search.current_match_bg,
            output,
        );
    }

    pub fn render_bracket_matches(&mut self, ui: &mut egui::Ui, output: &VirtualEditorOutput) {
        let bracket_color = parse_hex(&self.config.ui.active_theme().syntax.bracket);
        render_bracket_matches_for(ui, &mut self.editor, bracket_color, output);
    }

    fn render_vertical_cursors(&mut self, ui: &mut egui::Ui, output: &VirtualEditorOutput) {
        let cursor_color = parse_hex(&self.config.ui.active_theme().ui.cursor);
        render_vertical_cursors_for(
            ui,
            &mut self.editor,
            self.vertical_cursor,
            self.last_vc_action_time,
            &mut self.scroll_to_vc,
            cursor_color,
            output,
        );
    }

    fn apply_pending_jump(&mut self, ctx: &egui::Context, editor_id: egui::Id) -> bool {
        if let Some((start, end)) = self.jump_request.take() {
            self.editor.set_cursor(start, end, false);
            self.editor.pending_scroll_char = Some((start, Some(egui::Align::Center)));
            ctx.memory_mut(|m| m.request_focus(editor_id));
            true
        } else {
            false
        }
    }

    fn render_deleted_file_notice(&mut self, ui: &mut egui::Ui) {
        let c_err = parse_hex(&self.config.ui.active_theme().terminal.error);
        match render_deleted_file_notice_bar(ui, &self.file_sync, c_err) {
            DeletedNoticeAction::Recreate => self.force_save_current_file(),
            DeletedNoticeAction::Dismiss => self.file_sync.clear_conflicts(),
            DeletedNoticeAction::None => {}
        }
    }

    fn render_conflict_bottom_banner(&mut self, ui: &mut egui::Ui) {
        let c_info = parse_hex(&self.config.ui.active_theme().terminal.info);
        if let Some(next_idx) =
            render_conflict_bottom_bar(ui, "external_conflict_bottom_bar", &self.file_sync, c_info)
        {
            self.jump_to_conflict_block_idx(next_idx);
        }
    }

    /// Renders a slim active-file tab bar at the top of the editor panel.
    fn render_editor_tab_bar(&mut self, ui: &mut egui::Ui, palette: &crate::ui::theme::UiPalette) {
        let mut request_close = false;
        let (bar_fill, bar_stroke) = if palette.citadel.is_some() {
            // Transparent fill lets the pane's vertical gradient flow seamlessly into the bastion frame.
            (egui::Color32::TRANSPARENT, egui::Stroke::NONE)
        } else {
            (
                palette.panel_bg,
                egui::Stroke::new(1.0, palette.assistant_border),
            )
        };

        egui::TopBottomPanel::top("editor_file_tab_bar")
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(bar_fill)
                    .inner_margin(egui::Margin {
                        // Give the top-left corner breathing room beside the outer 45° bevel;
                        // 7px (central margin) + 2px = 9px top matches General Panel (9px).
                        left: 5.0,
                        right: 4.0,
                        top: 2.0,
                        bottom: 0.0,
                    })
                    .stroke(bar_stroke),
            )
            .show_inside(ui, |ui| {
                let baseline_slot = palette.citadel.map(|_| ui.painter().add(egui::Shape::Noop));
                let mut tab_end_x = ui.max_rect().left();
                // Scroll long filenames horizontally so the tab chip never forces CentralPanel
                // wider than its allocated rect onto adjacent panels.
                let tab_resp = egui::ScrollArea::horizontal()
                    .id_source("central_editor_tab_strip")
                    .auto_shrink([false, true])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let Some(ref path) = self.current_file else {
                                ui.label(egui::RichText::new("No file open").color(palette.muted));
                                tab_end_x = ui.min_rect().right();
                                return;
                            };

                            let wd = std::path::Path::new(&self.config.build.working_directory);
                            let is_dirty = self
                                .file_sync
                                .is_buffer_dirty(self.editor.text_generation());
                            if render_file_tab_chip(
                                ui,
                                palette,
                                wd,
                                path,
                                is_dirty,
                                self.file_sync.external_state,
                                true,
                                "Close file",
                            ) == TabChipAction::Close
                            {
                                request_close = true;
                            }
                            tab_end_x = ui.min_rect().right();
                        })
                    });
                if let (Some(c), Some(slot)) = (palette.citadel, baseline_slot)
                    && ui.max_rect().is_positive()
                {
                    // Extend the baseline flush to the inner 90° square boundary on both sides.
                    crate::ui::theme::panels::paint_central_tab_bar_baseline(
                        ui.painter(),
                        slot,
                        ui.max_rect(),
                        tab_resp.inner.response.rect.bottom() - 0.5,
                        tab_end_x.min(ui.max_rect().right()),
                        &c,
                    );
                }
            });
        ui.add_space(4.0);

        if request_close {
            self.close_file();
        }
    }

    pub fn render_central_panel(&mut self, ctx: &egui::Context) {
        let palette = crate::ui::theme::UiPalette::from_app(self);
        let frame = if let Some(c) = palette.citadel {
            let inset = c.outer_border_px + c.moat_trench_px + c.inner_border_px;
            egui::Frame::none()
                .fill(c.moat_bg)
                .inner_margin(egui::Margin::same(1.5 + inset))
        } else {
            egui::Frame::central_panel(&ctx.style())
        };
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let orig_rect = ui.max_rect();
            if !orig_rect.is_positive() {
                // Skip painting and interaction if an extreme window resize collapses the pane.
                return;
            }
            // Clip CentralPanel strictly to its own frame bounds so it cannot paint over or
            // intercept clicks from neighboring side panels sharing `LayerId::background()`.
            let frame_clip = if let Some(c) = palette.citadel {
                let inset = c.outer_border_px + c.moat_trench_px + c.inner_border_px;
                orig_rect.expand(inset + 0.5).intersect(ui.clip_rect())
            } else {
                orig_rect.intersect(ui.clip_rect())
            };
            ui.set_clip_rect(frame_clip);

            let panel_outer_rect = palette.citadel.map(|c| {
                let outer_rect =
                    orig_rect.expand(c.outer_border_px + c.moat_trench_px + c.inner_border_px);
                crate::ui::theme::panels::paint_central_backdrop(ctx, ui.painter(), orig_rect, &c);
                (c, outer_rect)
            });
            let editor_id = egui::Id::new("latex_editor");

            self.render_editor_tab_bar(ui, &palette);
            let mut light_body_top: Option<f32> = None;
            if let Some(c) = palette.citadel {
                // Start the recessed editor surface right below the tab bar baseline (4px above
                // `available_rect_before_wrap` after `render_editor_tab_bar`'s trailing spacer)
                // so Central's top tab bar stays on the lighter `citadel_grad` surface.
                let avail = ui.available_rect_before_wrap();
                let top_y = (avail.top() - 4.0).max(0.0);
                light_body_top = Some(top_y);
                let editor_rect =
                    egui::Rect::from_min_max(egui::pos2(avail.left(), top_y), avail.right_bottom());
                if editor_rect.is_positive() {
                    crate::ui::theme::panels::paint_editor_surface_backdrop(
                        ctx,
                        ui.painter(),
                        editor_rect,
                        &c,
                    );
                }
            }
            self.render_deleted_file_notice(ui);
            self.render_conflict_bottom_banner(ui);

            if self.general_panel.focused_editor == FocusedEditor::Central {
                self.handle_vertical_edit_input(ctx, editor_id);
            }

            let (autocomplete_handled, local_jump_request) = {
                let _g = crate::perf_scope!("editor.autocomplete");
                self.intercept_autocomplete_navigation(ui, editor_id)
            };
            if local_jump_request.is_some() {
                self.jump_request = local_jump_request;
            }
            self.apply_pending_jump(ctx, editor_id);

            let active_theme = self.config.ui.active_theme();
            let syntax_theme = active_theme.syntax.clone();
            let gutter_color = parse_hex(&active_theme.ui.gutter_text);
            let editor_selection_bg = parse_hex(&active_theme.ui.editor_selection_bg);
            let cursor_color = parse_hex(&active_theme.ui.cursor);
            let c_err = parse_hex(&active_theme.terminal.error);
            let c_succ = parse_hex(&active_theme.terminal.success);
            let c_info = parse_hex(&active_theme.terminal.info);
            let font_size = self.config.editor.font_size;
            let dark_mode = self.config.ui.dark_mode;
            let label_cmds = self.config.editor.label_cmds.clone();
            let hide_caret = self.vertical_cursor.is_some();
            self.editor.active_line_style =
                palette.citadel.map(|c| crate::editor::ActiveLineStyle {
                    bg: crate::ui::theme::panels::editor_active_line_bg(&c),
                    gutter_color: crate::ui::theme::panels::editor_active_gutter_color(&c),
                });

            let frame_res = render_editor_with_conflicts(
                ui,
                editor_id,
                &mut self.editor,
                &mut self.file_sync,
                font_size,
                dark_mode,
                &syntax_theme,
                &label_cmds,
                gutter_color,
                editor_selection_bg,
                cursor_color,
                c_err,
                c_succ,
                c_info,
                hide_caret,
            );
            let output = frame_res.output;
            if frame_res.height_changed {
                ctx.request_repaint();
            }
            if output.has_focus || output.response.clicked() || output.response.drag_started() {
                self.general_panel.focused_editor = FocusedEditor::Central;
                self.general_panel.focus_on_general_panel = false;
            }
            if let Some(id) = frame_res.apply_conflict_id {
                self.apply_conflict_block(id, ctx);
            } else if let Some(id) = frame_res.discard_conflict_id {
                self.discard_conflict_block(id);
            }

            self.apply_alt_drag_update(ctx, editor_id, output.alt_drag);
            self.render_vertical_cursors(ui, &output);

            // Intercept text changes to trigger synchronous paired environment updating.
            if output.changed || autocomplete_handled {
                self.frame_was_edit = true;
                if !output.was_undo_or_redo {
                    apply_sync_env_edits_for(&mut self.editor, &output);
                }
            }

            {
                let _g = crate::perf_scope!("editor.overlays");
                self.render_highlight_matches(ui, &output);
                self.render_bracket_matches(ui, &output);
                self.render_editor_intelligence_overlays_on(ui, &output, editor_id, None);
            }
            {
                let _g = crate::perf_scope!("editor.autocomplete");
                self.update_autocomplete_state_on(&output, autocomplete_handled, editor_id, None);
                self.draw_autocomplete_popup_on(ui, &output, editor_id, None);
            }

            if self.apply_pending_jump(ctx, editor_id) {
                ctx.request_repaint();
            }

            // Paint the concentric bastion wall last so inner tab/editor fills never cover it.
            // In Light mode (`!c.is_dark`), seat the frame at the tab baseline so the double
            // cyan/ice-blue rim steps cleanly around the active interlocking tab.
            if let Some((c, outer_rect)) = panel_outer_rect {
                let frame_rect = if !c.is_dark
                    && let Some(top_y) = light_body_top
                {
                    egui::Rect::from_min_max(
                        egui::pos2(outer_rect.left(), top_y),
                        outer_rect.right_bottom(),
                    )
                } else {
                    outer_rect
                };
                crate::ui::theme::panels::paint_concentric_moat_frame(
                    ui.painter(),
                    frame_rect,
                    &c,
                    c.chamfer_pane_px,
                );
            }
        });
    }
}
