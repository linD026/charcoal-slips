//! UI-thread state for the virtualized PDF viewer, GPU texture cache, and overlays.

use crate::pdf::synctex::{self, InverseJumpResult};
use crate::pdf::transform::{PdfBox, PdfPoint};
use crate::pdf::worker::{
    PdfCharInfo, PdfLinkInfo, PdfSearchMatch, WorkerCommand, WorkerEvent, spawn_worker,
};
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use lru::LruCache;
use std::collections::{HashMap, HashSet, VecDeque};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use synctex_parser::SyncTeXCache;

/// Cap GPU texture memory across large multi-page documents.
const MAX_TEXTURE_CACHE_PAGES: usize = 24;
/// Limit GPU texture uploads per frame to prevent scrolling/reload frame hitches.
const MAX_UPLOADS_PER_FRAME: usize = 2;
/// Wait for active zoom gestures to settle before queuing crisp high-DPI renders.
const ZOOM_DEBOUNCE_MS: u64 = 120;
/// Duration of the SyncTeX forward-search pulse highlight.
const SYNCTEX_PULSE_SECS: f32 = 1.5;

/// Asynchronous LaTeX build status displayed in the global toolbar and PDF panel.
#[derive(Clone, Debug, PartialEq)]
pub enum BuildStatus {
    Idle,
    Compiling,
    Success,
    Failed(String),
}

/// Active zoom policy for the PDF viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ZoomMode {
    FitWidth,
    FitPage,
    Custom(f32),
}

/// Lazily extracted character geometry and links for a single PDF page.
#[derive(Clone, Debug)]
pub struct PageMetadata {
    pub chars: Vec<PdfCharInfo>,
    pub links: Vec<PdfLinkInfo>,
}

/// UI-thread state coordinating async PDF rasterization, GPU texture caching,
/// zoom/scroll anchoring, text selection, search, and SyncTeX highlights.
pub struct PdfViewerState {
    tx_cmd: Option<Sender<WorkerCommand>>,
    rx_evt: Option<Receiver<WorkerEvent>>,

    pub doc_path: Option<PathBuf>,
    pub doc_generation: u64,
    pub loaded_generation: u64,
    pub page_sizes: Vec<(f32, f32)>,
    pub last_error: Option<String>,
    pub build_status: BuildStatus,
    pub waiting_for_build: bool,

    pub zoom_mode: ZoomMode,
    pub effective_zoom: f32,
    pub zoom_debounce_deadline: Option<Instant>,
    pub pending_cursor_anchor: Option<(usize, PdfPoint, egui::Pos2)>,

    pub current_page: usize,
    pub page_input_buf: String,
    pub scroll_anchor: Option<(usize, f32)>,
    pub pending_reload_scroll: Option<(usize, f32)>,
    pub scroll_to_target: Option<(usize, Option<f32>)>,

    textures: LruCache<(u64, usize, u32), egui::TextureHandle>,
    prev_gen_textures: HashMap<usize, egui::TextureHandle>,
    pending_uploads: VecDeque<(u64, usize, u32, egui::ColorImage)>,
    in_flight_renders: HashMap<(u64, usize), u32>,

    pub page_metadata: HashMap<usize, PageMetadata>,
    requested_metadata: HashSet<(u64, usize)>,

    pub selection: Option<((usize, usize), (usize, usize))>,
    pub is_selecting: bool,

    pub search_open: bool,
    pub focus_search_input: bool,
    pub search_query: String,
    pub last_searched_query: String,
    pub search_matches: Vec<PdfSearchMatch>,
    pub active_match_idx: usize,

    pub synctex_cache: SyncTeXCache,
    pub synctex_highlight: Option<(usize, PdfBox, Instant)>,
    pub synctex_status_msg: Option<String>,
    pub pending_inverse_jump: Option<InverseJumpResult>,
}

impl Default for PdfViewerState {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfViewerState {
    /// Creates an uninitialized viewer state; the worker thread spawns lazily on first load.
    pub fn new() -> Self {
        Self {
            tx_cmd: None,
            rx_evt: None,
            doc_path: None,
            doc_generation: 0,
            loaded_generation: 0,
            page_sizes: Vec::new(),
            last_error: None,
            build_status: BuildStatus::Idle,
            waiting_for_build: false,
            zoom_mode: ZoomMode::FitWidth,
            effective_zoom: 1.0,
            zoom_debounce_deadline: None,
            pending_cursor_anchor: None,
            current_page: 0,
            page_input_buf: "1".to_string(),
            scroll_anchor: None,
            pending_reload_scroll: None,
            scroll_to_target: None,
            textures: LruCache::new(NonZeroUsize::new(MAX_TEXTURE_CACHE_PAGES).unwrap()),
            prev_gen_textures: HashMap::new(),
            pending_uploads: VecDeque::new(),
            in_flight_renders: HashMap::new(),
            page_metadata: HashMap::new(),
            requested_metadata: HashSet::new(),
            selection: None,
            is_selecting: false,
            search_open: false,
            focus_search_input: false,
            search_query: String::new(),
            last_searched_query: String::new(),
            search_matches: Vec::new(),
            active_match_idx: 0,
            synctex_cache: SyncTeXCache::default(),
            synctex_highlight: None,
            synctex_status_msg: None,
            pending_inverse_jump: None,
        }
    }

    /// Spawns the background PDF worker thread if it has not been started yet.
    pub fn ensure_worker(&mut self, ctx: &egui::Context) {
        if self.tx_cmd.is_none() {
            let (tx, rx, _handle) = spawn_worker(ctx.clone());
            self.tx_cmd = Some(tx);
            self.rx_evt = Some(rx);
        }
    }

    /// Increments `doc_generation` and triggers an atomic reload of `path` on the worker thread.
    pub fn load_or_reload(&mut self, ctx: &egui::Context, path: PathBuf, pdfium_lib_path: Option<String>) {
        self.ensure_worker(ctx);
        self.doc_generation = self.doc_generation.saturating_add(1);
        self.doc_path = Some(path.clone());
        self.in_flight_renders.clear();
        self.requested_metadata.clear();

        if !path.exists() {
            // If no previous valid PDF was loaded, report not found.
            if self.page_sizes.is_empty() {
                self.last_error = Some(format!("PDF not found: {}", path.display()));
            } else {
                self.last_error = Some(format!("PDF missing after build: {}", path.display()));
            }
            return;
        }

        if let Some(tx) = &self.tx_cmd {
            let _ = tx.send(WorkerCommand::LoadDocument {
                generation: self.doc_generation,
                path,
                pdfium_lib_path,
            });
        }
    }

    /// Clears viewer textures/pages and shows guidance when no `build.pdf_path` is configured.
    pub fn mark_unset_pdf(&mut self) {
        if self.doc_path.is_some() || self.last_error.is_none() {
            self.doc_path = None;
            self.page_sizes.clear();
            self.textures.clear();
            self.prev_gen_textures.clear();
            self.pending_uploads.clear();
            self.page_metadata.clear();
            self.search_matches.clear();
            self.selection = None;
            self.last_error = Some(
                "No built PDF configured. Set `build.pdf_path` in config_charcoal_slips.json."
                    .to_string(),
            );
        }
    }

    /// Drains worker events and uploads at most `MAX_UPLOADS_PER_FRAME` textures to the GPU.
    pub fn poll_worker(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(rx) = &self.rx_evt {
            while let Ok(evt) = rx.try_recv() {
                events.push(evt);
            }
        }

        for evt in events {
            match evt {
                WorkerEvent::DocumentLoaded {
                    generation,
                    path,
                    page_sizes,
                } => {
                    if generation < self.doc_generation {
                        continue;
                    }
                    // Snapshot one texture per page from the previous generation for flicker-free swap.
                    if self.loaded_generation > 0 && !page_sizes.is_empty() {
                        for ((g, page_idx, _), handle) in self.textures.iter() {
                            if *g == self.loaded_generation && !self.prev_gen_textures.contains_key(page_idx) {
                                self.prev_gen_textures.insert(*page_idx, handle.clone());
                            }
                        }
                        self.pending_reload_scroll = self.scroll_anchor;
                    }
                    self.textures.clear();
                    self.pending_uploads.clear();
                    self.in_flight_renders.clear();
                    self.page_metadata.clear();
                    self.requested_metadata.clear();
                    self.selection = None;

                    self.loaded_generation = generation;
                    self.doc_path = Some(path);
                    self.page_sizes = page_sizes;
                    self.last_error = None;

                    if self.current_page >= self.page_sizes.len() {
                        self.current_page = self.page_sizes.len().saturating_sub(1);
                    }
                    self.page_input_buf = (self.current_page + 1).to_string();

                    // Re-run active search against the newly reloaded document.
                    if self.search_open && !self.search_query.trim().is_empty() {
                        self.trigger_search();
                    } else {
                        self.search_matches.clear();
                    }
                }
                WorkerEvent::DocumentError {
                    generation,
                    error,
                } => {
                    if generation >= self.doc_generation {
                        self.last_error = Some(error);
                    }
                }
                WorkerEvent::PageRendered {
                    generation,
                    page_index,
                    scale_key,
                    image,
                } => {
                    self.in_flight_renders.remove(&(generation, page_index));
                    if generation == self.loaded_generation {
                        self.pending_uploads
                            .push_back((generation, page_index, scale_key, image));
                    }
                }
                WorkerEvent::PageMetadataReady {
                    generation,
                    page_index,
                    chars,
                    links,
                } => {
                    if generation == self.loaded_generation {
                        self.page_metadata
                            .insert(page_index, PageMetadata { chars, links });
                    }
                }
                WorkerEvent::SearchFinished {
                    generation,
                    query,
                    matches,
                } => {
                    if generation == self.loaded_generation && query == self.search_query {
                        self.search_matches = matches;
                        self.active_match_idx = 0;
                        if !self.search_matches.is_empty() {
                            self.jump_to_match(0);
                        }
                    }
                }
            }
        }

        // Throttle GPU texture uploads to avoid frame hitches.
        let mut uploaded = 0;
        while uploaded < MAX_UPLOADS_PER_FRAME {
            let Some((generation, page_index, scale_key, image)) = self.pending_uploads.pop_front()
            else {
                break;
            };
            if generation != self.loaded_generation {
                continue;
            }
            let tex_name = format!("pdf_p{}_g{}_s{}", page_index, generation, scale_key);
            let handle = ctx.load_texture(tex_name, image, egui::TextureOptions::LINEAR);
            self.textures.put((generation, page_index, scale_key), handle);
            self.prev_gen_textures.remove(&page_index);
            uploaded += 1;
        }

        if !self.pending_uploads.is_empty() {
            ctx.request_repaint();
        }

        if let Some((_, _, started)) = self.synctex_highlight {
            if started.elapsed().as_secs_f32() < SYNCTEX_PULSE_SECS {
                ctx.request_repaint();
            } else {
                self.synctex_highlight = None;
            }
        }
    }

    /// Resolves the logical zoom scale (`px / pt`) from the active `ZoomMode` and viewport size.
    pub fn compute_effective_zoom(&self, viewport_size: egui::Vec2) -> f32 {
        let (ref_w, ref_h) = self
            .page_sizes
            .get(self.current_page)
            .copied()
            .or_else(|| self.page_sizes.first().copied())
            .unwrap_or((612.0, 792.0));

        let avail_w = (viewport_size.x - 28.0).max(120.0);
        let avail_h = (viewport_size.y - 24.0).max(120.0);

        match self.zoom_mode {
            ZoomMode::FitWidth => (avail_w / ref_w.max(1.0)).clamp(0.25, 5.0),
            ZoomMode::FitPage => ((avail_w / ref_w.max(1.0)).min(avail_h / ref_h.max(1.0))).clamp(0.25, 5.0),
            ZoomMode::Custom(z) => z.clamp(0.25, 5.0),
        }
    }

    /// Updates `zoom_mode` immediately for 60 FPS texture scaling and arms the re-render debounce.
    pub fn request_zoom_change(&mut self, new_mode: ZoomMode) {
        self.zoom_mode = match new_mode {
            ZoomMode::Custom(z) => ZoomMode::Custom(z.clamp(0.25, 5.0)),
            other => other,
        };
        self.zoom_debounce_deadline =
            Some(Instant::now() + Duration::from_millis(ZOOM_DEBOUNCE_MS));
    }

    /// Returns `true` while an active zoom gesture is still inside its debounce window.
    pub fn is_zoom_debouncing(&self) -> bool {
        self.zoom_debounce_deadline
            .is_some_and(|deadline| Instant::now() < deadline)
    }

    /// Returns the best cached texture for `page_index`:
    /// exact `(loaded_gen, scale_key)` -> any `loaded_gen` scale -> previous generation fallback.
    pub fn texture_for_page(
        &mut self,
        page_index: usize,
        target_scale_key: u32,
    ) -> (Option<egui::TextureHandle>, bool) {
        let doc_gen = self.loaded_generation;
        if let Some(tex) = self.textures.get(&(doc_gen, page_index, target_scale_key)) {
            return (Some(tex.clone()), true);
        }

        // Look for any cached scale of the current generation (stale-texture scaling during zoom).
        let mut alt_key = None;
        for (k, _) in self.textures.iter() {
            if k.0 == doc_gen && k.1 == page_index {
                alt_key = Some(*k);
                break;
            }
        }
        if let Some(k) = alt_key
            && let Some(tex) = self.textures.get(&k)
        {
            return (Some(tex.clone()), false);
        }

        if let Some(prev) = self.prev_gen_textures.get(&page_index) {
            return (Some(prev.clone()), false);
        }

        (None, false)
    }

    /// Queues an async HiDPI rasterization if `(loaded_generation, page_index, scale_key)` is
    /// neither cached nor already in flight.
    pub fn queue_render_if_needed(
        &mut self,
        page_index: usize,
        target_px_width: u32,
        scale_key: u32,
        high_priority: bool,
    ) {
        if self.loaded_generation == 0 || page_index >= self.page_sizes.len() {
            return;
        }
        let doc_gen = self.loaded_generation;
        if self.textures.contains(&(doc_gen, page_index, scale_key)) {
            return;
        }
        if self.in_flight_renders.get(&(doc_gen, page_index)) == Some(&scale_key) {
            return;
        }
        if let Some(tx) = &self.tx_cmd {
            self.in_flight_renders.insert((doc_gen, page_index), scale_key);
            let _ = tx.send(WorkerCommand::RenderPage {
                generation: doc_gen,
                page_index,
                target_px_width,
                scale_key,
                high_priority,
            });
        }
    }

    /// Lazily requests character bounds and link annotations once per visible page generation.
    pub fn queue_metadata_if_needed(&mut self, page_index: usize) {
        if self.loaded_generation == 0 || page_index >= self.page_sizes.len() {
            return;
        }
        if self.page_metadata.contains_key(&page_index) {
            return;
        }
        let key = (self.loaded_generation, page_index);
        if self.requested_metadata.contains(&key) {
            return;
        }
        if let Some(tx) = &self.tx_cmd {
            self.requested_metadata.insert(key);
            let _ = tx.send(WorkerCommand::LoadPageMetadata {
                generation: self.loaded_generation,
                page_index,
            });
        }
    }

    /// Frees any remaining previous-generation fallback textures once all visible pages have
    /// been rendered in the new generation.
    pub fn cleanup_prev_gen_if_visible_ready(&mut self, visible_range: std::ops::RangeInclusive<usize>) {
        if self.prev_gen_textures.is_empty() {
            return;
        }
        let doc_gen = self.loaded_generation;
        let all_ready = visible_range.clone().all(|p| {
            self.textures.iter().any(|((g, idx, _), _)| *g == doc_gen && *idx == p)
        });
        if all_ready {
            self.prev_gen_textures.clear();
        }
    }

    /// Triggers a full-document text search on the worker thread for `self.search_query`.
    pub fn trigger_search(&mut self) {
        if self.loaded_generation == 0 {
            return;
        }
        self.last_searched_query = self.search_query.clone();
        if self.search_query.trim().is_empty() {
            self.search_matches.clear();
            self.active_match_idx = 0;
            return;
        }
        if let Some(tx) = &self.tx_cmd {
            let _ = tx.send(WorkerCommand::Search {
                generation: self.loaded_generation,
                query: self.search_query.clone(),
            });
        }
    }

    /// Scrolls to the `index`-th search match and marks it as active.
    pub fn jump_to_match(&mut self, index: usize) {
        if self.search_matches.is_empty() {
            return;
        }
        let idx = index % self.search_matches.len();
        self.active_match_idx = idx;
        let m = &self.search_matches[idx];
        let y = m.rects.first().map(|r| r.top);
        self.scroll_to_target = Some((m.page_index, y));
    }

    /// Maps a PDF-space pointer coordinate to the nearest character index on `page_index`.
    pub fn hit_test_char(&self, page_index: usize, pt: PdfPoint) -> Option<usize> {
        let meta = self.page_metadata.get(&page_index)?;
        if meta.chars.is_empty() {
            return None;
        }
        if let Some(idx) = meta.chars.iter().position(|c| c.rect.contains_point(pt)) {
            return Some(idx);
        }
        // Fallback: closest character center within reasonable distance.
        let mut best: Option<(usize, f32)> = None;
        for (idx, c) in meta.chars.iter().enumerate() {
            let cx = 0.5 * (c.rect.left + c.rect.right);
            let cy = 0.5 * (c.rect.bottom + c.rect.top);
            let dx = pt.x - cx;
            let dy = pt.y - cy;
            let dist_sq = dx * dx + dy * dy;
            if best.is_none_or(|(_, d)| dist_sq < d) {
                best = Some((idx, dist_sq));
            }
        }
        best.and_then(|(idx, d)| if d < 40.0 * 40.0 { Some(idx) } else { None })
    }

    /// Returns the active selection ordered as `((start_page, start_char), (end_page, end_char))`.
    pub fn normalized_selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let (a, b) = self.selection?;
        if a <= b { Some((a, b)) } else { Some((b, a)) }
    }

    /// Extracts the plain text spanned by the current selection across pages.
    pub fn selected_text(&self) -> String {
        let Some((start, end)) = self.normalized_selection() else {
            return String::new();
        };
        let mut out = String::new();
        for page_idx in start.0..=end.0 {
            let Some(meta) = self.page_metadata.get(&page_idx) else {
                continue;
            };
            if meta.chars.is_empty() {
                continue;
            }
            let c_start = if page_idx == start.0 { start.1 } else { 0 };
            let c_end = if page_idx == end.0 {
                end.1.min(meta.chars.len().saturating_sub(1))
            } else {
                meta.chars.len().saturating_sub(1)
            };
            if c_start <= c_end && c_start < meta.chars.len() {
                for c in &meta.chars[c_start..=c_end] {
                    out.push(c.ch);
                }
            }
            if page_idx < end.0 && !out.ends_with('\n') {
                out.push('\n');
            }
        }
        out
    }

    /// Runs SyncTeX forward search from `(tex_file, line, column)` and starts a pulse highlight.
    pub fn trigger_forward_synctex(
        &mut self,
        tex_file: &Path,
        line: u32,
        column: u32,
        build_dir: Option<&Path>,
    ) {
        let Some(pdf_path) = &self.doc_path else {
            self.synctex_status_msg = Some("No built PDF loaded".to_string());
            return;
        };
        match synctex::forward_search(
            pdf_path,
            tex_file,
            line,
            column,
            build_dir,
            &self.page_sizes,
        ) {
            Ok(jump) => {
                self.synctex_status_msg = None;
                self.scroll_to_target = Some((jump.page, Some(jump.rect.top)));
                self.synctex_highlight = Some((jump.page, jump.rect, Instant::now()));
            }
            Err(err) => {
                self.synctex_status_msg = Some(err);
            }
        }
    }

    /// Runs SyncTeX inverse search at `(page_index, pdf_pt)` and queues an editor jump.
    pub fn trigger_inverse_synctex(&mut self, page_index: usize, pdf_pt: PdfPoint) {
        let Some(pdf_path) = &self.doc_path else {
            return;
        };
        let page_height_pt = self
            .page_sizes
            .get(page_index)
            .map(|(_, h)| *h)
            .unwrap_or(792.0);
        match synctex::inverse_search(
            pdf_path,
            page_index,
            pdf_pt.x,
            pdf_pt.y,
            page_height_pt,
            &mut self.synctex_cache,
        ) {
            Ok(res) => {
                self.synctex_status_msg = None;
                self.pending_inverse_jump = Some(res);
            }
            Err(err) => {
                self.synctex_status_msg = Some(err);
            }
        }
    }

    /// Returns `(highlight_box, alpha)` while the SyncTeX forward-search pulse animation is active.
    pub fn synctex_pulse_alpha(&self, page_index: usize) -> Option<(PdfBox, f32)> {
        let (p, rect, started) = self.synctex_highlight?;
        if p != page_index {
            return None;
        }
        let elapsed = started.elapsed().as_secs_f32();
        if elapsed >= SYNCTEX_PULSE_SECS {
            return None;
        }
        let t = 1.0 - (elapsed / SYNCTEX_PULSE_SECS);
        Some((rect, (t * 0.65).clamp(0.0, 0.65)))
    }
}

impl Drop for PdfViewerState {
    fn drop(&mut self) {
        if let Some(tx) = &self.tx_cmd {
            let _ = tx.send(WorkerCommand::Shutdown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_text_collects_chars_across_pages() {
        let mut state = PdfViewerState::new();
        let box_zero = PdfBox {
            left: 0.0,
            bottom: 0.0,
            right: 10.0,
            top: 10.0,
        };
        state.page_metadata.insert(
            0,
            PageMetadata {
                chars: vec![
                    PdfCharInfo { ch: 'H', rect: box_zero },
                    PdfCharInfo { ch: 'i', rect: box_zero },
                    PdfCharInfo { ch: '!', rect: box_zero },
                ],
                links: Vec::new(),
            },
        );
        state.page_metadata.insert(
            1,
            PageMetadata {
                chars: vec![
                    PdfCharInfo { ch: 'O', rect: box_zero },
                    PdfCharInfo { ch: 'K', rect: box_zero },
                ],
                links: Vec::new(),
            },
        );

        // Reverse drag order should normalize cleanly.
        state.selection = Some(((1, 0), (0, 1)));
        assert_eq!(state.selected_text(), "i!\nO");
    }

    #[test]
    fn config_deserializes_without_new_pdf_fields() {
        let default_cfg = crate::config::CCslipsConfig::default();
        let mut val = serde_json::to_value(&default_cfg).unwrap();
        val["build"].as_object_mut().unwrap().remove("pdf_path");
        val["build"].as_object_mut().unwrap().remove("pdfium_lib_path");
        val["ui"].as_object_mut().unwrap().remove("show_pdf_panel");
        val["ui"].as_object_mut().unwrap().remove("pdf_panel_width");

        let parsed: crate::config::CCslipsConfig = serde_json::from_value(val).unwrap();
        assert_eq!(parsed.build.pdf_path.as_deref(), Some("main.pdf"));
        assert!(parsed.ui.show_pdf_panel);
        assert!((parsed.ui.pdf_panel_width - 420.0).abs() < 1e-4);
    }
}
