//! Immediate-mode PDF reader `SidePanel` widget.
//!
//! Renders between the central LaTeX editor and the right utility panel,
//! providing virtualized multi-page scrolling, cursor-anchored zoom,
//! text selection, search highlights, link navigation, and inverse SyncTeX.

use crate::CCslipsApp;
use crate::pdf::BuildStatus;
use crate::pdf::transform::{PageTransform, PdfPoint, quantize_scale};
use crate::pdf::worker::LinkTarget;
use crate::ui::panel::{FoldStripButton, PanelSide, render_collapsible_side_panel};
use eframe::egui;

const PAGE_GAP_PX: f32 = 12.0;
const PAD_TOP_PX: f32 = 8.0;
const PAD_BOTTOM_PX: f32 = 16.0;
const PREFETCH_PAGES: usize = 2;

/// Precomputed content-space geometry for a single PDF page at the current zoom scale.
struct PageLayout {
    index: usize,
    width_pt: f32,
    height_pt: f32,
    x_left: f32,
    y_start: f32,
    w_px: f32,
    h_px: f32,
}

impl CCslipsApp {
    /// Polls the PDF worker, draws the collapsible PDF `SidePanel` (or slim `📄` strip when
    /// folded), and tracks hover/focus state for context-aware `Ctrl+F` and `Ctrl+C` routing.
    pub fn render_pdf_panel(&mut self, ctx: &egui::Context) {
        self.pdf_state.poll_worker(ctx);

        let mut is_open = self.config.ui.show_pdf_panel;
        let mut width = self.config.ui.pdf_panel_width;
        let strip = [FoldStripButton {
            icon: "📄",
            tooltip: "PDF Preview",
            active: false,
        }];

        // Rendered after `right_panel` so `egui` places it immediately to the left of `right_panel`.
        let res = render_collapsible_side_panel(
            ctx,
            "pdf_panel",
            PanelSide::Right,
            "📄 PDF",
            &mut is_open,
            &mut width,
            240.0,
            &strip,
            |_ui| {},
            |ui| {
                self.render_pdf_search_bar(ui);
                self.render_pdf_status_banners(ui);
                self.render_pdf_viewport(ui);
            },
        );

        self.config.ui.show_pdf_panel = is_open;
        self.config.ui.pdf_panel_width = width;
        if res.toggled {
            self.save_config();
        }

        self.pdf_panel_hovered = is_open
            && (res.response.hovered()
                || ctx.input(|i| {
                    i.pointer
                        .hover_pos()
                        .is_some_and(|p| res.response.rect.contains(p))
                }));
        if !is_open {
            self.pdf_search_has_focus = false;
        }
    }

    /// Renders the inline PDF search bar when active (`Ctrl+F` or global toolbar 🔍).
    fn render_pdf_search_bar(&mut self, ui: &mut egui::Ui) {
        if !self.pdf_state.search_open {
            self.pdf_search_has_focus = false;
            return;
        }

        ui.horizontal(|ui| {
            ui.label("🔍");
            let edit_resp = ui.add(
                egui::TextEdit::singleline(&mut self.pdf_state.search_query)
                    .hint_text("Find in PDF...")
                    .desired_width((ui.available_width() - 150.0).max(90.0)),
            );
            if self.pdf_state.focus_search_input {
                edit_resp.request_focus();
                self.pdf_state.focus_search_input = false;
            }
            self.pdf_search_has_focus = edit_resp.has_focus();

            if self.pdf_state.search_query != self.pdf_state.last_searched_query {
                self.pdf_state.trigger_search();
            }
            if edit_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                if !self.pdf_state.metadata_cache.search_matches.is_empty() {
                    let next = (self.pdf_state.metadata_cache.active_match_idx + 1)
                        % self.pdf_state.metadata_cache.search_matches.len();
                    self.pdf_state.jump_to_match(next);
                }
                edit_resp.request_focus();
            }

            let count_label = if self.pdf_state.metadata_cache.search_matches.is_empty() {
                "0 / 0".to_string()
            } else {
                format!(
                    "{} / {}",
                    self.pdf_state.metadata_cache.active_match_idx + 1,
                    self.pdf_state.metadata_cache.search_matches.len()
                )
            };
            ui.label(count_label);

            let has_matches = !self.pdf_state.metadata_cache.search_matches.is_empty();
            if ui
                .add_enabled(has_matches, egui::Button::new("⬆"))
                .on_hover_text("Previous match")
                .clicked()
            {
                let len = self.pdf_state.metadata_cache.search_matches.len();
                let prev = if self.pdf_state.metadata_cache.active_match_idx == 0 {
                    len - 1
                } else {
                    self.pdf_state.metadata_cache.active_match_idx - 1
                };
                self.pdf_state.jump_to_match(prev);
            }
            if ui
                .add_enabled(has_matches, egui::Button::new("⬇"))
                .on_hover_text("Next match")
                .clicked()
            {
                let next = (self.pdf_state.metadata_cache.active_match_idx + 1)
                    % self.pdf_state.metadata_cache.search_matches.len();
                self.pdf_state.jump_to_match(next);
            }
            if ui.button("✖").on_hover_text("Close PDF Search (Esc)").clicked() {
                self.pdf_state.search_open = false;
                self.pdf_state.metadata_cache.search_matches.clear();
            }
        });
        ui.separator();
    }

    /// Displays non-destructive error/SyncTeX banners while preserving the last valid PDF view.
    fn render_pdf_status_banners(&mut self, ui: &mut egui::Ui) {
        if !self.pdf_state.page_sizes.is_empty() {
            if let BuildStatus::Failed(ref err) = self.pdf_state.build_status {
                egui::Frame::none()
                    .fill(egui::Color32::from_rgba_unmultiplied(180, 45, 45, 50))
                    .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "⚠ Build failed ({}) — showing last valid PDF",
                                    err
                                ))
                                .color(egui::Color32::from_rgb(245, 140, 120))
                                .small(),
                            );
                        });
                    });
            } else if let Some(ref err) = self.pdf_state.last_error {
                egui::Frame::none()
                    .fill(egui::Color32::from_rgba_unmultiplied(180, 120, 30, 45))
                    .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!("⚠ {}", err))
                                .color(egui::Color32::from_rgb(245, 200, 120))
                                .small(),
                        );
                    });
            }
        }

        if let Some(msg) = self.pdf_state.synctex.status_msg.clone() {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("SyncTeX: {}", msg))
                        .small()
                        .weak(),
                );
                if ui.small_button("✖").clicked() {
                    self.pdf_state.synctex.status_msg = None;
                }
            });
        }
    }

    /// Renders the virtualized `ScrollArea` viewport, prefetching ±2 pages and painting
    /// cached page textures plus search, selection, link, and SyncTeX overlays.
    fn render_pdf_viewport(&mut self, ui: &mut egui::Ui) {
        if self.pdf_state.page_sizes.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(40.0);
                    if self.pdf_state.waiting_for_build {
                        ui.spinner();
                        ui.add_space(8.0);
                        ui.label("Compiling PDF...");
                    } else if let Some(ref err) = self.pdf_state.last_error {
                        ui.label(egui::RichText::new("📄 PDF Not Available").strong());
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(err).weak().small());
                    } else {
                        ui.label(egui::RichText::new("📄 Waiting for built PDF...").weak());
                    }
                });
            });
            return;
        }

        let avail_size = ui.available_size();
        let scroll_origin = ui.cursor().min;

        // Handle Ctrl+Scroll / pinch zoom when pointer is inside the PDF viewport.
        let mut ctrl_zoom_delta: Option<(f32, Option<egui::Pos2>)> = None;
        let viewport_outer_rect = ui.available_rect_before_wrap();
        ui.ctx().input(|i| {
            let hover_pos = i.pointer.hover_pos();
            let in_viewport = hover_pos.is_some_and(|p| viewport_outer_rect.contains(p));
            if in_viewport {
                if i.modifiers.command && i.smooth_scroll_delta.y.abs() > 0.0 {
                    let factor = (1.0 + i.smooth_scroll_delta.y * 0.0025).clamp(0.75, 1.35);
                    ctrl_zoom_delta = Some((factor, hover_pos));
                } else if (i.zoom_delta() - 1.0).abs() > 0.001 {
                    ctrl_zoom_delta = Some((i.zoom_delta(), hover_pos));
                }
            }
        });

        let old_scale = self.pdf_state.zoom;
        let scroll_id = egui::Id::new("pdf_scroll_area");
        let prev_scroll_offset = egui::scroll_area::State::load(ui.ctx(), scroll_id)
            .map(|s| s.offset)
            .unwrap_or(egui::Vec2::ZERO);

        if let Some((factor, hover_pos)) = ctrl_zoom_delta {
            // Capture PDF point under cursor before changing zoom.
            if let Some(pos) = hover_pos {
                let mut y_acc = PAD_TOP_PX;
                let max_w_old = self
                    .pdf_state
                    .page_sizes
                    .iter()
                    .map(|(pw, _)| pw * old_scale)
                    .fold(0.0_f32, f32::max)
                    .max(avail_size.x - 12.0);
                for (idx, &(pw, ph)) in self.pdf_state.page_sizes.iter().enumerate() {
                    let w_px = pw * old_scale;
                    let h_px = ph * old_scale;
                    let x_left = ((max_w_old - w_px) * 0.5).max(8.0);
                    let content_rect = egui::Rect::from_min_size(
                        egui::pos2(
                            scroll_origin.x + x_left - prev_scroll_offset.x,
                            scroll_origin.y + y_acc - prev_scroll_offset.y,
                        ),
                        egui::vec2(w_px, h_px),
                    );
                    if content_rect.contains(pos) || (idx + 1 == self.pdf_state.page_sizes.len()) {
                        let tx = PageTransform::new(content_rect, pw);
                        let pdf_pt = tx.screen_to_pdf(pos);
                        self.pdf_state.pending_cursor_anchor = Some((idx, pdf_pt, pos));
                        break;
                    }
                    y_acc += h_px + PAGE_GAP_PX;
                }
            }
            let new_zoom = (old_scale * factor).clamp(0.25, 5.0);
            self.pdf_state.request_zoom_change(new_zoom);
        }

        let scale = self.pdf_state.zoom;

        let max_content_width = self
            .pdf_state
            .page_sizes
            .iter()
            .map(|(pw, _)| pw * scale)
            .fold(0.0_f32, f32::max)
            .max(avail_size.x - 12.0);

        let mut layouts = Vec::with_capacity(self.pdf_state.page_sizes.len());
        let mut y_cursor = PAD_TOP_PX;
        for (idx, &(pw, ph)) in self.pdf_state.page_sizes.iter().enumerate() {
            let w_px = pw * scale;
            let h_px = ph * scale;
            let x_left = ((max_content_width - w_px) * 0.5).max(8.0);
            layouts.push(PageLayout {
                index: idx,
                width_pt: pw,
                height_pt: ph,
                x_left,
                y_start: y_cursor,
                w_px,
                h_px,
            });
            y_cursor += h_px + PAGE_GAP_PX;
        }
        let total_height = (y_cursor + PAD_BOTTOM_PX).max(avail_size.y);

        // Compute explicit scroll offset overrides (cursor anchor, SyncTeX/link/search jump, reload).
        let mut override_offset: Option<egui::Vec2> = None;

        if let Some((anchor_page, pdf_pt, screen_pos)) = self.pdf_state.pending_cursor_anchor.take() {
            if let Some(lay) = layouts.get(anchor_page) {
                let content_x = lay.x_left + pdf_pt.x * scale;
                let content_y = lay.y_start + (lay.height_pt - pdf_pt.y) * scale;
                let off_x = (content_x - (screen_pos.x - scroll_origin.x)).max(0.0);
                let off_y = (content_y - (screen_pos.y - scroll_origin.y)).max(0.0);
                override_offset = Some(egui::vec2(off_x, off_y));
            }
        } else if let Some((target_page, opt_pdf_y)) = self.pdf_state.scroll_to_target.take() {
            if let Some(lay) = layouts.get(target_page.min(layouts.len() - 1)) {
                let y = if let Some(pdf_y) = opt_pdf_y {
                    let y_in_page = ((lay.height_pt - pdf_y) * scale).clamp(0.0, lay.h_px);
                    (lay.y_start + y_in_page - avail_size.y * 0.35).max(0.0)
                } else {
                    (lay.y_start - PAD_TOP_PX).max(0.0)
                };
                override_offset = Some(egui::vec2(prev_scroll_offset.x, y));
            }
        } else if let Some((anchor_page, norm_y)) = self.pdf_state.pending_reload_scroll.take()
            && let Some(lay) = layouts.get(anchor_page.min(layouts.len() - 1))
        {
            let y = (lay.y_start + norm_y.clamp(0.0, 1.0) * lay.h_px).max(0.0);
            override_offset = Some(egui::vec2(prev_scroll_offset.x, y));
        }

        let mut scroll_area = egui::ScrollArea::both()
            .id_source("pdf_scroll_area")
            .auto_shrink([false, false])
            // Suppress ScrollArea wheel scrolling during Ctrl+Scroll zoom so the page doesn't jump.
            .enable_scrolling(ctrl_zoom_delta.is_none());

        if let Some(off) = override_offset {
            scroll_area = scroll_area.scroll_offset(off);
        }

        let pixels_per_point = ui.ctx().pixels_per_point();
        let target_scale_key = quantize_scale(scale * pixels_per_point);
        let is_debouncing = self.pdf_state.is_zoom_debouncing();
        if is_debouncing {
            // Keep polling frames until the zoom debounce expires so high-DPI rasterization triggers promptly.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(30));
        }

        let mut click_link_action: Option<LinkTarget> = None;
        let mut inverse_sync_request: Option<(usize, PdfPoint)> = None;

        scroll_area.show_viewport(ui, |ui, viewport| {
            let (_id, canvas_rect) = ui.allocate_space(egui::vec2(max_content_width, total_height));
            let painter = ui.painter_at(canvas_rect);

            let vis_top = viewport.min.y;
            let vis_bottom = viewport.max.y;

            let first_vis = layouts
                .iter()
                .position(|l| l.y_start + l.h_px >= vis_top)
                .unwrap_or(0);
            let last_vis = layouts
                .iter()
                .rposition(|l| l.y_start <= vis_bottom)
                .unwrap_or(layouts.len().saturating_sub(1))
                .max(first_vis);

            // Update current page & normalized scroll anchor for reload preservation.
            let viewport_center_y = 0.5 * (vis_top + vis_bottom);
            if let Some(center_page) = layouts
                .iter()
                .find(|l| viewport_center_y >= l.y_start && viewport_center_y <= l.y_start + l.h_px)
                .or_else(|| layouts.get(first_vis))
                && self.pdf_state.current_page != center_page.index
            {
                self.pdf_state.current_page = center_page.index;
                self.pdf_state.page_input_buf = (center_page.index + 1).to_string();
            }
            if let Some(top_page) = layouts.get(first_vis) {
                let norm = ((vis_top - top_page.y_start) / top_page.h_px.max(1.0)).clamp(0.0, 1.0);
                self.pdf_state.scroll_anchor = Some((top_page.index, norm));
            }

            let prefetch_start = first_vis.saturating_sub(PREFETCH_PAGES);
            let prefetch_end = (last_vis + PREFETCH_PAGES).min(layouts.len().saturating_sub(1));

            for lay in layouts.iter().take(prefetch_end + 1).skip(prefetch_start) {
                let idx = lay.index;
                let is_visible = idx >= first_vis && idx <= last_vis;

                if !is_debouncing {
                    // During active zoom, stretch stale textures at 60 FPS and defer HiDPI renders until settled.
                    let target_px_w = (lay.width_pt * scale * pixels_per_point).round().max(16.0) as u32;
                    self.pdf_state.queue_render_if_needed(
                        idx,
                        target_px_w,
                        target_scale_key,
                        is_visible,
                    );
                }

                if !is_visible {
                    continue;
                }

                self.pdf_state.queue_metadata_if_needed(idx);

                let page_rect = egui::Rect::from_min_size(
                    egui::pos2(canvas_rect.left() + lay.x_left, canvas_rect.top() + lay.y_start),
                    egui::vec2(lay.w_px, lay.h_px),
                );

                // Drop shadow + page sheet background.
                painter.rect_filled(
                    page_rect.translate(egui::vec2(2.0, 3.0)),
                    2.0,
                    egui::Color32::from_rgba_unmultiplied(0, 0, 0, 55),
                );
                painter.rect_filled(page_rect, 0.0, egui::Color32::WHITE);

                let (tex_opt, _exact) = self.pdf_state.texture_for_page(idx, target_scale_key);
                if let Some(tex) = tex_opt {
                    painter.image(
                        tex.id(),
                        page_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                } else {
                    painter.text(
                        page_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("Rendering page {}...", idx + 1),
                        egui::FontId::proportional(13.0),
                        egui::Color32::GRAY,
                    );
                }

                let tx = PageTransform::new(page_rect, lay.width_pt);

                // Paint Search Match Highlights.
                for (m_idx, m) in self.pdf_state.metadata_cache.search_matches.iter().enumerate() {
                    if m.page_index != idx {
                        continue;
                    }
                    let color = if m_idx == self.pdf_state.metadata_cache.active_match_idx {
                        egui::Color32::from_rgba_unmultiplied(255, 130, 0, 145)
                    } else {
                        egui::Color32::from_rgba_unmultiplied(255, 200, 40, 95)
                    };
                    for r in &m.rects {
                        painter.rect_filled(tx.rect_pdf_to_screen(r), 2.0, color);
                    }
                }

                // Paint Text Selection Quads.
                if let Some(((s_page, s_char), (e_page, e_char))) =
                    self.pdf_state.normalized_selection()
                    && idx >= s_page
                    && idx <= e_page
                    && let Some(meta) = self.pdf_state.metadata_cache.page_metadata.get(&idx)
                    && !meta.chars.is_empty()
                {
                    let c0 = if idx == s_page { s_char } else { 0 };
                    let c1 = if idx == e_page {
                        e_char.min(meta.chars.len() - 1)
                    } else {
                        meta.chars.len() - 1
                    };
                    if c0 <= c1 && c0 < meta.chars.len() {
                        let sel_color = egui::Color32::from_rgba_unmultiplied(60, 140, 255, 75);
                        for ch in &meta.chars[c0..=c1] {
                            if ch.rect.right > ch.rect.left && ch.rect.top > ch.rect.bottom {
                                painter.rect_filled(tx.rect_pdf_to_screen(&ch.rect), 1.0, sel_color);
                            }
                        }
                    }
                }

                // Paint SyncTeX Forward Pulse Highlight.
                if let Some((pulse_box, alpha)) = self.pdf_state.synctex_pulse_alpha(idx) {
                    let a = (alpha * 255.0) as u8;
                    let screen_rect = tx.rect_pdf_to_screen(&pulse_box).expand(3.0);
                    painter.rect_filled(
                        screen_rect,
                        3.0,
                        egui::Color32::from_rgba_unmultiplied(255, 235, 59, a),
                    );
                    painter.rect_stroke(
                        screen_rect,
                        3.0,
                        egui::Stroke::new(
                            1.5,
                            egui::Color32::from_rgba_unmultiplied(230, 170, 0, a),
                        ),
                    );
                }

                // Interactive Page Hit-Testing (Links, Selection, Inverse SyncTeX).
                let page_resp = ui.interact(
                    page_rect,
                    egui::Id::new(("pdf_page_interact", idx)),
                    egui::Sense::click_and_drag(),
                );

                let hovered_link = page_resp.hover_pos().and_then(|pos| {
                    let pdf_pt = tx.screen_to_pdf(pos);
                    self.pdf_state
                        .metadata_cache
                        .page_metadata
                        .get(&idx)
                        .and_then(|m| m.links.iter().find(|l| l.rect.contains_point(pdf_pt)).cloned())
                });

                if let Some(ref link) = hovered_link {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    let r = tx.rect_pdf_to_screen(&link.rect);
                    painter.line_segment(
                        [egui::pos2(r.left(), r.bottom()), egui::pos2(r.right(), r.bottom())],
                        egui::Stroke::new(1.0, egui::Color32::from_rgb(70, 140, 240)),
                    );
                } else if page_resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                }

                // Inverse SyncTeX: Double-click or Ctrl+Click.
                let ctrl_down = ui.input(|i| i.modifiers.command);
                if page_resp.double_clicked() || (page_resp.clicked() && ctrl_down) {
                    if let Some(pos) = page_resp.interact_pointer_pos() {
                        inverse_sync_request = Some((idx, tx.screen_to_pdf(pos)));
                    }
                } else if page_resp.clicked() {
                    if let Some(link) = hovered_link {
                        click_link_action = Some(link.target);
                    } else if let Some(pos) = page_resp.interact_pointer_pos() {
                        if let Some(c_idx) = self.pdf_state.hit_test_char(idx, tx.screen_to_pdf(pos)) {
                            self.pdf_state.metadata_cache.selection =
                                Some(((idx, c_idx), (idx, c_idx)));
                        } else {
                            self.pdf_state.metadata_cache.selection = None;
                        }
                    }
                }

                if page_resp.drag_started()
                    && let Some(pos) = page_resp.interact_pointer_pos()
                    && let Some(c_idx) = self.pdf_state.hit_test_char(idx, tx.screen_to_pdf(pos))
                {
                    self.pdf_state.metadata_cache.selection = Some(((idx, c_idx), (idx, c_idx)));
                    self.pdf_state.metadata_cache.is_selecting = true;
                }
                if self.pdf_state.metadata_cache.is_selecting
                    && ui.input(|i| i.pointer.primary_down())
                    && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
                    && page_rect.contains(pos)
                    && let Some(c_idx) = self.pdf_state.hit_test_char(idx, tx.screen_to_pdf(pos))
                    && let Some((anchor, _)) = self.pdf_state.metadata_cache.selection
                {
                    self.pdf_state.metadata_cache.selection = Some((anchor, (idx, c_idx)));
                }
            }

            if !ui.input(|i| i.pointer.primary_down()) {
                self.pdf_state.metadata_cache.is_selecting = false;
            }

            // Release any leftover previous-generation textures once the visible viewport has swapped.
            self.pdf_state
                .cleanup_prev_gen_if_visible_ready(first_vis..=last_vis);
        });

        // Copy selected PDF text on Ctrl+C when hovering PDF panel or when PDF selection is active without editor focus.
        let copy_shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::C);
        let editor_has_focus = ui
            .ctx()
            .memory(|m| m.has_focus(egui::Id::new("latex_editor")));
        if self.pdf_state.metadata_cache.selection.is_some()
            && (self.pdf_panel_hovered || !editor_has_focus)
            && ui.ctx().input_mut(|i| i.consume_shortcut(&copy_shortcut))
        {
            let text = self.pdf_state.selected_text();
            if !text.is_empty() {
                ui.ctx().copy_text(text);
            }
        }

        if let Some(target) = click_link_action {
            match target {
                LinkTarget::Internal { page, y_pt } => {
                    self.pdf_state.scroll_to_target = Some((page, y_pt));
                }
                LinkTarget::Uri(url) => {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
            }
        }

        if let Some((page_idx, pdf_pt)) = inverse_sync_request {
            self.pdf_state.trigger_inverse_synctex(page_idx, pdf_pt);
        }
    }
}
