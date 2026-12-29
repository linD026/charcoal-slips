//! Immediate-mode PDF reader `SidePanel` widget.
//!
//! Renders between the central LaTeX editor and the right utility panel,
//! providing virtualized multi-page scrolling, cursor-anchored zoom,
//! text selection, search highlights, link navigation, and inverse SyncTeX.

use crate::CCslipsApp;
use crate::pdf::BuildStatus;
use crate::pdf::transform::{PageTransform, PdfPoint, quantize_scale};
use crate::pdf::worker::LinkTarget;
use crate::ui::widgets::{cycle_match_index, render_match_navigator};
use eframe::egui;
use std::path::Path;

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
    /// Renders the PDF tab body (search bar, status banners, and virtualized viewport)
    /// inside the General Panel.
    pub fn render_pdf_tab_body(&mut self, ui: &mut egui::Ui) {
        self.render_pdf_search_bar(ui);
        self.render_pdf_status_banners(ui);
        self.render_pdf_viewport(ui);
    }

    /// Renders the inline PDF search bar when active (`Ctrl+F` or global toolbar 🔍).
    fn render_pdf_search_bar(&mut self, ui: &mut egui::Ui) {
        if !self.pdf_state.search_open {
            self.general_panel.pdf_search_has_focus = false;
            return;
        }

        ui.horizontal(|ui| {
            ui.label("🔍");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("×")
                    .on_hover_text("Close PDF Search (Esc)")
                    .clicked()
                {
                    self.pdf_state.search_open = false;
                    self.pdf_state.metadata_cache.search_matches.clear();
                    self.pdf_state.last_searched_query.clear();
                    self.pdf_state.metadata_cache.active_match_idx = 0;
                }
                let nav_target = ui
                    .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        render_match_navigator(
                            ui,
                            self.pdf_state.metadata_cache.active_match_idx,
                            self.pdf_state.metadata_cache.search_matches.len(),
                            true,
                            false,
                        )
                    })
                    .inner;
                if let Some(target_idx) = nav_target {
                    self.pdf_state.jump_to_match(target_idx);
                }
                let edit_w = ui.available_width().max(40.0);
                let edit_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.pdf_state.search_query)
                        .hint_text("Find in PDF...")
                        .desired_width(edit_w),
                );
                if self.pdf_state.focus_search_input {
                    edit_resp.request_focus();
                    self.pdf_state.focus_search_input = false;
                }
                self.general_panel.pdf_search_has_focus = edit_resp.has_focus();

                if self.pdf_state.search_query != self.pdf_state.last_searched_query {
                    self.pdf_state.trigger_search();
                }
                if edit_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if !self.pdf_state.metadata_cache.search_matches.is_empty() {
                        let next = cycle_match_index(
                            self.pdf_state.metadata_cache.active_match_idx,
                            self.pdf_state.metadata_cache.search_matches.len(),
                            true,
                        );
                        self.pdf_state.jump_to_match(next);
                    }
                    edit_resp.request_focus();
                }
            });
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
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "⚠ Build failed ({}) — showing last valid PDF",
                                    err
                                ))
                                .color(crate::ui::theme::UiPalette::from_app(self).err),
                            )
                            .wrap(true),
                        );
                    });
            } else if let Some(ref err) = self.pdf_state.last_error {
                egui::Frame::none()
                    .fill(egui::Color32::from_rgba_unmultiplied(180, 120, 30, 45))
                    .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("⚠ {}", err))
                                    .color(crate::ui::theme::UiPalette::from_app(self).warn),
                            )
                            .wrap(true),
                        );
                    });
            }
        }

        if let Some(msg) = self.pdf_state.synctex.status_msg.clone() {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").clicked() {
                        self.pdf_state.synctex.status_msg = None;
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("SyncTeX: {}", msg)).weak(),
                            )
                            .truncate(true),
                        );
                    });
                });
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
                        ui.label(egui::RichText::new(err).weak());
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
        let prev_scroll_offset = self.pdf_state.last_scroll_offset;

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

        if let Some((anchor_page, pdf_pt, screen_pos)) = self.pdf_state.pending_cursor_anchor.take()
        {
            if let Some(lay) = layouts.get(anchor_page) {
                let content_x = lay.x_left + pdf_pt.x * scale;
                let content_y = lay.y_start + (lay.height_pt - pdf_pt.y) * scale;
                let off_x = (content_x - (screen_pos.x - scroll_origin.x)).max(0.0);
                let off_y = (content_y - (screen_pos.y - scroll_origin.y)).max(0.0);
                override_offset = Some(egui::vec2(off_x, off_y));
            }
        } else if let Some((target_page, opt_pdf_y)) = self.pdf_state.scroll_to_target.take() {
            let clamped_page = target_page.min(layouts.len() - 1);
            if let Some(lay) = layouts.get(clamped_page) {
                let y = if let Some(pdf_y) = opt_pdf_y {
                    let crop_y = self
                        .pdf_state
                        .page_crop_origins
                        .get(clamped_page)
                        .map_or(0.0, |c| c.1);
                    let y_in_page =
                        ((lay.height_pt - (pdf_y - crop_y)) * scale).clamp(0.0, lay.h_px);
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

        // Keep both bottom (horizontal) and right (vertical) PDF scrollbars solid and permanently visible.
        let mut scroll_area = egui::ScrollArea::both()
            .id_source("pdf_scroll_area")
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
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
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(30));
        }

        let mut click_link_action: Option<LinkTarget> = None;
        let mut inverse_sync_request: Option<(usize, f32, f32, PdfPoint)> = None;

        let scroll_out = ui
            .scope(|ui| {
                ui.style_mut().spacing.scroll = egui::style::ScrollStyle::solid();
                scroll_area.show_viewport(ui, |ui, viewport| {
                    let (_id, canvas_rect) =
                        ui.allocate_space(egui::vec2(max_content_width, total_height));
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
                        .find(|l| {
                            viewport_center_y >= l.y_start
                                && viewport_center_y <= l.y_start + l.h_px
                        })
                        .or_else(|| layouts.get(first_vis))
                        && self.pdf_state.current_page != center_page.index
                    {
                        self.pdf_state.current_page = center_page.index;
                        self.pdf_state.page_input_buf = (center_page.index + 1).to_string();
                    }
                    if let Some(top_page) = layouts.get(first_vis) {
                        let norm =
                            ((vis_top - top_page.y_start) / top_page.h_px.max(1.0)).clamp(0.0, 1.0);
                        self.pdf_state.scroll_anchor = Some((top_page.index, norm));
                    }

                    let prefetch_start = first_vis.saturating_sub(PREFETCH_PAGES);
                    let prefetch_end =
                        (last_vis + PREFETCH_PAGES).min(layouts.len().saturating_sub(1));

                    for lay in layouts.iter().take(prefetch_end + 1).skip(prefetch_start) {
                        let idx = lay.index;
                        let is_visible = idx >= first_vis && idx <= last_vis;

                        if !is_debouncing {
                            // During active zoom, stretch stale textures at 60 FPS and defer HiDPI renders until settled.
                            let target_px_w =
                                (lay.width_pt * scale * pixels_per_point).round().max(16.0) as u32;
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
                            egui::pos2(
                                canvas_rect.left() + lay.x_left,
                                canvas_rect.top() + lay.y_start,
                            ),
                            egui::vec2(lay.w_px, lay.h_px),
                        );

                        // Drop shadow + page sheet background.
                        painter.rect_filled(
                            page_rect.translate(egui::vec2(2.0, 3.0)),
                            2.0,
                            egui::Color32::from_rgba_unmultiplied(0, 0, 0, 55),
                        );
                        painter.rect_filled(page_rect, 0.0, egui::Color32::WHITE);

                        let (tex_opt, _exact) =
                            self.pdf_state.texture_for_page(idx, target_scale_key);
                        if let Some(tex) = tex_opt {
                            painter.image(
                                tex.id(),
                                page_rect,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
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

                        let crop_origin = self
                            .pdf_state
                            .page_crop_origins
                            .get(idx)
                            .copied()
                            .map(|(x, y)| PdfPoint { x, y })
                            .unwrap_or(PdfPoint { x: 0.0, y: 0.0 });
                        let tx =
                            PageTransform::with_crop_origin(page_rect, lay.width_pt, crop_origin);

                        // Paint Search Match Highlights.
                        for (m_idx, m) in self
                            .pdf_state
                            .metadata_cache
                            .search_matches
                            .iter()
                            .enumerate()
                        {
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
                            && let Some(meta) =
                                self.pdf_state.metadata_cache.page_metadata.peek(&idx)
                            && !meta.chars.is_empty()
                        {
                            let c0 = if idx == s_page { s_char } else { 0 };
                            let c1 = if idx == e_page {
                                e_char.min(meta.chars.len() - 1)
                            } else {
                                meta.chars.len() - 1
                            };
                            if c0 <= c1 && c0 < meta.chars.len() {
                                let sel_color =
                                    egui::Color32::from_rgba_unmultiplied(60, 140, 255, 75);
                                let line_rects = merge_selection_line_rects(
                                    meta.chars[c0..=c1]
                                        .iter()
                                        .filter(|ch| {
                                            ch.rect.right > ch.rect.left
                                                && ch.rect.top > ch.rect.bottom
                                        })
                                        .map(|ch| tx.rect_pdf_to_screen(&ch.rect)),
                                );
                                for rect in line_rects {
                                    painter.rect_filled(rect, 1.0, sel_color);
                                }
                            }
                        }

                        // Interactive Page Hit-Testing with strict gesture priority:
                        // 1) Double-Click -> SyncTeX / plain-PDF source jump (to word start, no editor selection)
                        // 2) Single Click (without drag) on a link -> follow internal/URI link
                        // 3) Click / Drag -> select text across character boxes for Ctrl+C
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
                                .peek(&idx)
                                .and_then(|m| {
                                    m.links
                                        .iter()
                                        .find(|l| l.rect.contains_point(pdf_pt))
                                        .cloned()
                                })
                        });

                        if let Some(ref link) = hovered_link {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            let r = tx.rect_pdf_to_screen(&link.rect);
                            painter.line_segment(
                                [
                                    egui::pos2(r.left(), r.bottom()),
                                    egui::pos2(r.right(), r.bottom()),
                                ],
                                egui::Stroke::new(1.0, egui::Color32::from_rgb(70, 140, 240)),
                            );
                        } else if page_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                        }

                        if page_resp.double_clicked() {
                            if let Some(pos) = page_resp.interact_pointer_pos() {
                                let (sx, sy) = tx.screen_to_synctex(pos);
                                inverse_sync_request = Some((idx, sx, sy, tx.screen_to_pdf(pos)));
                            }
                        } else if page_resp.clicked() && !page_resp.drag_stopped() {
                            if let Some(link) = hovered_link {
                                click_link_action = Some(link.target);
                            } else if let Some(pos) = page_resp.interact_pointer_pos() {
                                if let Some(c_idx) =
                                    self.pdf_state.hit_test_char(idx, tx.screen_to_pdf(pos))
                                {
                                    self.pdf_state.metadata_cache.selection =
                                        Some(((idx, c_idx), (idx, c_idx)));
                                } else {
                                    self.pdf_state.metadata_cache.selection = None;
                                }
                            }
                        }

                        if page_resp.drag_started()
                            && let Some(pos) = page_resp.interact_pointer_pos()
                            && let Some(c_idx) =
                                self.pdf_state.hit_test_char(idx, tx.screen_to_pdf(pos))
                        {
                            self.pdf_state.metadata_cache.selection =
                                Some(((idx, c_idx), (idx, c_idx)));
                            self.pdf_state.metadata_cache.is_selecting = true;
                        }
                        if self.pdf_state.metadata_cache.is_selecting
                            && ui.input(|i| i.pointer.primary_down())
                            && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
                            && page_rect.contains(pos)
                            && let Some(c_idx) =
                                self.pdf_state.hit_test_char(idx, tx.screen_to_pdf(pos))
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
                })
            })
            .inner;
        self.pdf_state.last_scroll_offset = scroll_out.state.offset;

        // Copy selected PDF text on Ctrl+C only when no text input is focused
        // (prevents hovering the PDF from hijacking copy out of editors, Chat, or modals).
        let copy_shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::C);
        let any_widget_focused = ui.ctx().memory(|m| m.focused().is_some());
        if self.pdf_state.metadata_cache.selection.is_some()
            && self.general_panel.is_pdf_active()
            && !any_widget_focused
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

        if let Some((page_idx, synctex_x, synctex_y, pdf_pt)) = inverse_sync_request {
            // Only the configured built PDF supports source SyncTeX / inverse jump.
            if !self.is_loaded_pdf_built() {
                self.pdf_state.synctex.status_msg =
                    Some("Source jump is available only for the configured built PDF.".to_string());
            } else {
                let text_snapshot = self.editor.flat_text().to_string();
                self.pdf_state.trigger_pdf_to_editor_jump(
                    page_idx,
                    synctex_x,
                    synctex_y,
                    pdf_pt,
                    self.current_file.as_deref(),
                    &text_snapshot,
                    Path::new(&self.config.build.working_directory),
                );
            }
        }
    }
}

/// Merges adjacent character selection rectangles on the same visual line into wider spans
/// so multi-word PDF selections emit one filled quad per line segment instead of one per glyph.
fn merge_selection_line_rects(rects: impl Iterator<Item = egui::Rect>) -> Vec<egui::Rect> {
    let mut merged: Vec<egui::Rect> = Vec::new();
    for rect in rects {
        if let Some(last) = merged.last_mut() {
            let max_h = last.height().max(rect.height()).max(1.0);
            let same_line = (rect.center().y - last.center().y).abs() <= max_h * 0.55;
            let close_x =
                rect.left() <= last.right() + max_h * 1.5 && rect.right() >= last.left() - max_h;
            if same_line && close_x {
                *last = last.union(rect);
                continue;
            }
        }
        merged.push(rect);
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_selection_line_rects_coalesces_same_line_and_splits_newlines() {
        let r = |x0, y0, x1, y1| egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
        let merged = merge_selection_line_rects(
            [
                r(10.0, 10.0, 18.0, 22.0),
                r(18.0, 10.0, 26.0, 22.0),
                r(30.0, 11.0, 38.0, 23.0),
                r(10.0, 30.0, 20.0, 42.0),
            ]
            .into_iter(),
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0], r(10.0, 10.0, 38.0, 23.0));
        assert_eq!(merged[1], r(10.0, 30.0, 20.0, 42.0));
    }
}
