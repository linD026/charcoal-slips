//! UI-thread state for the virtualized PDF viewer, GPU texture cache, and overlays.

use crate::monitor::{MonitoredResource, ResourceCategory, ResourceMetrics};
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

/// Cap GPU texture memory across large multi-page documents (entry count and decoded bytes).
const MAX_TEXTURE_CACHE_PAGES: usize = 24;
const MAX_TEXTURE_CACHE_BYTES: usize = 256 * 1024 * 1024;
/// Cap cached per-page character/link geometry so long PDFs stay bounded in RAM.
const MAX_METADATA_CACHE_PAGES: usize = 48;
/// Limit GPU texture uploads per frame to prevent scrolling/reload frame hitches.
const MAX_UPLOADS_PER_FRAME: usize = 2;
/// Wait for active zoom gestures to settle before queuing crisp high-DPI renders.
const ZOOM_DEBOUNCE_MS: u64 = 120;

/// Asynchronous LaTeX build status displayed in the global toolbar and PDF panel.
#[derive(Clone, Debug, PartialEq)]
pub enum BuildStatus {
    Idle,
    Compiling,
    Success,
    Failed(String),
}

/// Lazily extracted character geometry and links for a single PDF page.
#[derive(Clone, Debug)]
pub struct PageMetadata {
    pub chars: Vec<PdfCharInfo>,
    pub links: Vec<PdfLinkInfo>,
}

/// Cached GPU page textures, previous-generation fallback textures, and queued uploads.
pub struct PdfTextureCache {
    pub textures: LruCache<(u64, usize, u32), egui::TextureHandle>,
    pub prev_gen_textures: HashMap<usize, egui::TextureHandle>,
    pub pending_uploads: VecDeque<(u64, usize, u32, egui::ColorImage)>,
    pub in_flight_renders: HashMap<(u64, usize), u32>,
}

impl Default for PdfTextureCache {
    fn default() -> Self {
        Self {
            textures: LruCache::new(NonZeroUsize::new(MAX_TEXTURE_CACHE_PAGES).unwrap()),
            prev_gen_textures: HashMap::new(),
            pending_uploads: VecDeque::new(),
            in_flight_renders: HashMap::new(),
        }
    }
}

impl PdfTextureCache {
    /// Returns `(cached_pages, prev_gen_pages, pending_uploads, total_bytes)`.
    pub fn cache_metrics(&self) -> (usize, usize, usize, usize) {
        let tex_bytes: usize = self.textures.iter().map(|(_, h)| h.byte_size()).sum();
        let prev_bytes: usize = self.prev_gen_textures.values().map(|h| h.byte_size()).sum();
        let upload_bytes: usize = self
            .pending_uploads
            .iter()
            .map(|(_, _, _, img)| img.pixels.len() * 4)
            .sum();
        (
            self.textures.len(),
            self.prev_gen_textures.len(),
            self.pending_uploads.len(),
            tex_bytes + prev_bytes + upload_bytes,
        )
    }

    /// Releases cached PDF GPU textures and queued bitmaps; visible pages re-render automatically.
    pub fn clear(&mut self) {
        self.textures.clear();
        self.prev_gen_textures.clear();
        self.pending_uploads.clear();
        self.in_flight_renders.clear();
    }
}

impl MonitoredResource for PdfTextureCache {
    fn resource_name(&self) -> &str {
        "PDF GPU Textures"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Pdf
    }

    fn metrics(&self) -> ResourceMetrics {
        let (cached, prev_gen, pending, bytes) = self.cache_metrics();
        ResourceMetrics {
            item_count: cached + prev_gen,
            item_label: "pages",
            bytes,
            detail: Some(format!("{} prev-gen, {} queued", prev_gen, pending)),
        }
    }

    fn clear_resource(&mut self) {
        self.clear();
    }
}

/// Cached per-page character/link geometry, search matches, and active pointer selection.
pub struct PdfMetadataCache {
    pub page_metadata: LruCache<usize, PageMetadata>,
    pub requested_metadata: HashSet<(u64, usize)>,
    pub selection: Option<((usize, usize), (usize, usize))>,
    pub is_selecting: bool,
    pub search_matches: Vec<PdfSearchMatch>,
    pub active_match_idx: usize,
}

impl Default for PdfMetadataCache {
    fn default() -> Self {
        Self {
            page_metadata: LruCache::new(NonZeroUsize::new(MAX_METADATA_CACHE_PAGES).unwrap()),
            requested_metadata: HashSet::new(),
            selection: None,
            is_selecting: false,
            search_matches: Vec::new(),
            active_match_idx: 0,
        }
    }
}

impl PdfMetadataCache {
    /// Returns `(cached_pages, char_and_link_count, search_match_count, est_bytes)`.
    pub fn cache_metrics(&self) -> (usize, usize, usize, usize) {
        let mut items = 0usize;
        let mut bytes = 0usize;
        for (_, meta) in self.page_metadata.iter() {
            items += meta.chars.len() + meta.links.len();
            bytes += std::mem::size_of::<PageMetadata>()
                + meta.chars.len() * std::mem::size_of::<PdfCharInfo>()
                + meta
                    .links
                    .iter()
                    .map(|l| {
                        std::mem::size_of::<PdfLinkInfo>()
                            + match &l.target {
                                crate::pdf::worker::LinkTarget::Uri(u) => u.len(),
                                crate::pdf::worker::LinkTarget::Internal { .. } => 0,
                            }
                    })
                    .sum::<usize>();
        }
        let match_bytes: usize = self
            .search_matches
            .iter()
            .map(|m| {
                std::mem::size_of::<PdfSearchMatch>()
                    + m.rects.len() * std::mem::size_of::<PdfBox>()
            })
            .sum();
        (
            self.page_metadata.len(),
            items,
            self.search_matches.len(),
            bytes + match_bytes,
        )
    }

    /// Inserts `meta` for `(generation, page_index)` into the LRU cache and clears any
    /// evicted page from `requested_metadata` so scrolling back can re-request it.
    pub fn insert_page_metadata(&mut self, generation: u64, page_index: usize, meta: PageMetadata) {
        if let Some((evicted_page, _)) = self.page_metadata.push(page_index, meta)
            && evicted_page != page_index
        {
            self.requested_metadata.remove(&(generation, evicted_page));
        }
    }

    /// Releases cached per-page character/link geometry, search matches, and active selection.
    pub fn clear(&mut self) {
        self.page_metadata.clear();
        self.requested_metadata.clear();
        self.search_matches.clear();
        self.active_match_idx = 0;
        self.selection = None;
        self.is_selecting = false;
    }
}

impl MonitoredResource for PdfMetadataCache {
    fn resource_name(&self) -> &str {
        "PDF Text & Link Cache"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Pdf
    }

    fn metrics(&self) -> ResourceMetrics {
        let (pages, items, matches, bytes) = self.cache_metrics();
        ResourceMetrics {
            item_count: pages,
            item_label: "pages",
            bytes,
            detail: Some(format!("{} glyphs/links, {} matches", items, matches)),
        }
    }

    fn clear_resource(&mut self) {
        self.clear();
    }
}

/// Cached SyncTeX sidecar parser state for PDF -> Editor lookup.
#[derive(Default)]
pub struct PdfSyncTeXState {
    pub cache: SyncTeXCache,
    pub loaded: bool,
    pub status_msg: Option<String>,
    pub pending_inverse_jump: Option<InverseJumpResult>,
}

impl PdfSyncTeXState {
    /// Resets the cached SyncTeX sidecar parser state and clears status messages.
    pub fn clear(&mut self) {
        self.cache = SyncTeXCache::default();
        self.status_msg = None;
        self.loaded = false;
    }
}

impl MonitoredResource for PdfSyncTeXState {
    fn resource_name(&self) -> &str {
        "SyncTeX Sidecar Cache"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Pdf
    }

    fn metrics(&self) -> ResourceMetrics {
        ResourceMetrics {
            item_count: usize::from(self.loaded),
            item_label: if self.loaded { "loaded" } else { "idle" },
            bytes: 0,
            detail: Some(
                if self.loaded {
                    "parsed sheet cache active"
                } else {
                    "not queried yet"
                }
                .to_string(),
            ),
        }
    }

    fn clear_resource(&mut self) {
        self.clear();
    }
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
    pub page_crop_origins: Vec<(f32, f32)>,
    pub last_error: Option<String>,
    pub build_status: BuildStatus,
    pub waiting_for_build: bool,

    /// Active PDF zoom scale (`px / pt`), defaulting to `1.0` (100%).
    pub zoom: f32,
    pub zoom_debounce_deadline: Option<Instant>,
    pub pending_cursor_anchor: Option<(usize, PdfPoint, egui::Pos2)>,

    pub current_page: usize,
    pub page_input_buf: String,
    pub scroll_anchor: Option<(usize, f32)>,
    pub pending_reload_scroll: Option<(usize, f32)>,
    pub scroll_to_target: Option<(usize, Option<f32>)>,
    /// Ground-truth scroll offset from the most recent `ScrollArea::show_viewport` call.
    pub last_scroll_offset: egui::Vec2,

    pub texture_cache: PdfTextureCache,
    pub metadata_cache: PdfMetadataCache,
    pub synctex: PdfSyncTeXState,

    pub search_open: bool,
    pub focus_search_input: bool,
    pub search_query: String,
    pub last_searched_query: String,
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
            page_crop_origins: Vec::new(),
            last_error: None,
            build_status: BuildStatus::Idle,
            waiting_for_build: false,
            zoom: 1.0,
            zoom_debounce_deadline: None,
            pending_cursor_anchor: None,
            current_page: 0,
            page_input_buf: "1".to_string(),
            scroll_anchor: None,
            pending_reload_scroll: None,
            scroll_to_target: None,
            last_scroll_offset: egui::Vec2::ZERO,
            texture_cache: PdfTextureCache::default(),
            metadata_cache: PdfMetadataCache::default(),
            synctex: PdfSyncTeXState::default(),
            search_open: false,
            focus_search_input: false,
            search_query: String::new(),
            last_searched_query: String::new(),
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
    pub fn load_or_reload(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        pdfium_lib_path: Option<String>,
    ) {
        self.ensure_worker(ctx);
        if !path.exists() {
            // Preserve the current valid `doc_path`, `doc_generation`, and in-flight renders
            // when the requested replacement file does not exist yet.
            if self.page_sizes.is_empty() {
                self.last_error = Some(format!("PDF not found: {}", path.display()));
            } else {
                self.last_error = Some(format!("PDF missing after build: {}", path.display()));
            }
            return;
        }

        self.doc_generation = self.doc_generation.saturating_add(1);
        self.doc_path = Some(path.clone());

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
            self.page_crop_origins.clear();
            self.texture_cache.clear();
            self.metadata_cache.clear();
            self.last_error = Some(
                "No built PDF configured. Set `build.pdf_path` in Settings (.ccslips/config_charcoal_slips.json)."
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
                    page_crop_origins,
                } => {
                    if generation < self.doc_generation {
                        continue;
                    }
                    // Snapshot only pages near the active viewport from the previous generation
                    // for flicker-free reload of the same document without leaking across switches.
                    let same_doc = self
                        .doc_path
                        .as_deref()
                        .is_some_and(|cur| crate::ui::panels::general::paths_match_tab(cur, &path));
                    if same_doc && self.loaded_generation > 0 && !page_sizes.is_empty() {
                        let keep_start = self.current_page.saturating_sub(1);
                        let keep_end = self.current_page.saturating_add(2);
                        for ((g, page_idx, _), handle) in self.texture_cache.textures.iter() {
                            if *g == self.loaded_generation
                                && (*page_idx >= keep_start && *page_idx <= keep_end)
                                && !self.texture_cache.prev_gen_textures.contains_key(page_idx)
                            {
                                self.texture_cache
                                    .prev_gen_textures
                                    .insert(*page_idx, handle.clone());
                            }
                        }
                        self.pending_reload_scroll = self.scroll_anchor;
                    } else if !same_doc {
                        self.texture_cache.prev_gen_textures.clear();
                        self.pending_reload_scroll = None;
                    }
                    self.texture_cache.textures.clear();
                    self.texture_cache.pending_uploads.clear();
                    self.texture_cache.in_flight_renders.clear();
                    self.metadata_cache.clear();

                    self.loaded_generation = generation;
                    self.doc_path = Some(path);
                    self.page_sizes = page_sizes;
                    self.page_crop_origins = page_crop_origins;
                    self.last_error = None;

                    if self.current_page >= self.page_sizes.len() {
                        self.current_page = self.page_sizes.len().saturating_sub(1);
                    }
                    self.page_input_buf = (self.current_page + 1).to_string();

                    // Re-run active search against the newly reloaded document.
                    if self.search_open && !self.search_query.trim().is_empty() {
                        self.trigger_search();
                    }
                }
                WorkerEvent::DocumentError { generation, error } => {
                    if generation >= self.doc_generation {
                        self.last_error = Some(error);
                        self.texture_cache.in_flight_renders.clear();
                        self.metadata_cache
                            .requested_metadata
                            .retain(|(_, p)| self.metadata_cache.page_metadata.contains(p));
                    }
                }
                WorkerEvent::PageRendered {
                    generation,
                    page_index,
                    scale_key,
                    image,
                } => {
                    if self
                        .texture_cache
                        .in_flight_renders
                        .get(&(generation, page_index))
                        == Some(&scale_key)
                    {
                        self.texture_cache
                            .in_flight_renders
                            .remove(&(generation, page_index));
                    }
                    if generation == self.loaded_generation {
                        self.texture_cache
                            .pending_uploads
                            .retain(|(g, p, _, _)| !(*g == generation && *p == page_index));
                        self.texture_cache
                            .pending_uploads
                            .push_back((generation, page_index, scale_key, image));
                    }
                }
                WorkerEvent::PageRenderFailed {
                    generation,
                    page_index,
                    scale_key,
                } => {
                    if self
                        .texture_cache
                        .in_flight_renders
                        .get(&(generation, page_index))
                        == Some(&scale_key)
                    {
                        self.texture_cache
                            .in_flight_renders
                            .remove(&(generation, page_index));
                    }
                    if generation == self.loaded_generation {
                        self.texture_cache.prev_gen_textures.remove(&page_index);
                    }
                }
                WorkerEvent::PageMetadataReady {
                    generation,
                    page_index,
                    chars,
                    links,
                } => {
                    if generation == self.loaded_generation {
                        self.metadata_cache.insert_page_metadata(
                            generation,
                            page_index,
                            PageMetadata { chars, links },
                        );
                    }
                }
                WorkerEvent::SearchFinished {
                    generation,
                    query,
                    matches,
                } => {
                    if generation == self.loaded_generation && query == self.search_query {
                        self.metadata_cache.search_matches = matches;
                        self.metadata_cache.active_match_idx = 0;
                        if !self.metadata_cache.search_matches.is_empty() {
                            self.jump_to_match(0);
                        }
                    }
                }
            }
        }

        // Throttle GPU texture uploads to avoid frame hitches.
        let mut uploaded = 0;
        while uploaded < MAX_UPLOADS_PER_FRAME {
            let Some((generation, page_index, scale_key, image)) =
                self.texture_cache.pending_uploads.pop_front()
            else {
                break;
            };
            if generation != self.loaded_generation {
                continue;
            }
            let tex_name = format!("pdf_p{}_g{}_s{}", page_index, generation, scale_key);
            let handle = ctx.load_texture(tex_name, image, egui::TextureOptions::LINEAR);
            self.texture_cache
                .textures
                .put((generation, page_index, scale_key), handle);
            // Enforce decoded GPU byte cap alongside the page-count cap (keep at least 1 texture).
            let mut total_bytes: usize = self
                .texture_cache
                .textures
                .iter()
                .map(|(_, h)| h.byte_size())
                .sum();
            while total_bytes > MAX_TEXTURE_CACHE_BYTES && self.texture_cache.textures.len() > 1 {
                let Some((_, evicted)) = self.texture_cache.textures.pop_lru() else {
                    break;
                };
                total_bytes = total_bytes.saturating_sub(evicted.byte_size());
            }
            self.texture_cache.prev_gen_textures.remove(&page_index);
            uploaded += 1;
        }

        if !self.texture_cache.pending_uploads.is_empty() {
            ctx.request_repaint();
        }
    }

    /// Updates `zoom` immediately for 60 FPS texture scaling and arms the re-render debounce.
    ///
    /// Preserves the current `(top_page, normalized_y)` anchor when zooming via toolbar controls
    /// (where no `pending_cursor_anchor` was captured).
    pub fn request_zoom_change(&mut self, new_zoom: f32) {
        self.zoom = new_zoom.clamp(0.25, 5.0);
        if self.pending_cursor_anchor.is_none() && self.pending_reload_scroll.is_none() {
            self.pending_reload_scroll = self.scroll_anchor;
        }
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
        if let Some(tex) = self
            .texture_cache
            .textures
            .get(&(doc_gen, page_index, target_scale_key))
        {
            return (Some(tex.clone()), true);
        }

        // Look for any cached scale of the current generation (stale-texture scaling during zoom).
        let mut alt_key = None;
        for (k, _) in self.texture_cache.textures.iter() {
            if k.0 == doc_gen && k.1 == page_index {
                alt_key = Some(*k);
                break;
            }
        }
        if let Some(k) = alt_key
            && let Some(tex) = self.texture_cache.textures.get(&k)
        {
            return (Some(tex.clone()), false);
        }

        if let Some(prev) = self.texture_cache.prev_gen_textures.get(&page_index) {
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
        if self
            .texture_cache
            .textures
            .contains(&(doc_gen, page_index, scale_key))
        {
            return;
        }
        if self
            .texture_cache
            .in_flight_renders
            .get(&(doc_gen, page_index))
            == Some(&scale_key)
            || self
                .texture_cache
                .pending_uploads
                .iter()
                .any(|(g, p, s, _)| *g == doc_gen && *p == page_index && *s == scale_key)
        {
            return;
        }
        if let Some(tx) = &self.tx_cmd {
            self.texture_cache
                .in_flight_renders
                .insert((doc_gen, page_index), scale_key);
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
        if self.metadata_cache.page_metadata.get(&page_index).is_some() {
            return;
        }
        let key = (self.loaded_generation, page_index);
        if self.metadata_cache.requested_metadata.contains(&key) {
            return;
        }
        if let Some(tx) = &self.tx_cmd {
            self.metadata_cache.requested_metadata.insert(key);
            let _ = tx.send(WorkerCommand::LoadPageMetadata {
                generation: self.loaded_generation,
                page_index,
            });
        }
    }

    /// Frees any remaining previous-generation fallback textures once all visible pages have
    /// been rendered in the new generation.
    pub fn cleanup_prev_gen_if_visible_ready(
        &mut self,
        visible_range: std::ops::RangeInclusive<usize>,
    ) {
        if self.texture_cache.prev_gen_textures.is_empty() {
            return;
        }
        let doc_gen = self.loaded_generation;
        let all_ready = visible_range.clone().all(|p| {
            self.texture_cache
                .textures
                .iter()
                .any(|((g, idx, _), _)| *g == doc_gen && *idx == p)
        });
        if all_ready {
            self.texture_cache.prev_gen_textures.clear();
        }
    }

    /// Triggers a full-document text search on the worker thread for `self.search_query`.
    pub fn trigger_search(&mut self) {
        if self.loaded_generation == 0 {
            return;
        }
        self.last_searched_query = self.search_query.clone();
        if self.search_query.trim().is_empty() {
            self.metadata_cache.search_matches.clear();
            self.metadata_cache.active_match_idx = 0;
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
        if self.metadata_cache.search_matches.is_empty() {
            return;
        }
        let idx = index % self.metadata_cache.search_matches.len();
        self.metadata_cache.active_match_idx = idx;
        let m = &self.metadata_cache.search_matches[idx];
        let y = m.rects.first().map(|r| r.top);
        self.scroll_to_target = Some((m.page_index, y));
    }

    /// Maps a PDF-space pointer coordinate to the nearest character index on `page_index`.
    pub fn hit_test_char(&self, page_index: usize, pt: PdfPoint) -> Option<usize> {
        let meta = self.metadata_cache.page_metadata.peek(&page_index)?;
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
        let (a, b) = self.metadata_cache.selection?;
        if a <= b { Some((a, b)) } else { Some((b, a)) }
    }

    /// Extracts the plain text spanned by the current selection across pages.
    pub fn selected_text(&self) -> String {
        let Some((start, end)) = self.normalized_selection() else {
            return String::new();
        };
        let mut out = String::new();
        for page_idx in start.0..=end.0 {
            let Some(meta) = self.metadata_cache.page_metadata.peek(&page_idx) else {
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

    /// Resolves a PDF -> Editor jump at `(page_index, synctex_x, synctex_y, pdf_pt)`.
    ///
    /// Attempts `.synctex.gz` inverse search first; when no SyncTeX sidecar is available,
    /// falls back to PDFium word-context matching across `active_text` and workspace `.tex` files.
    #[allow(clippy::too_many_arguments)]
    pub fn trigger_pdf_to_editor_jump(
        &mut self,
        page_index: usize,
        synctex_x: f32,
        synctex_y: f32,
        pdf_pt: PdfPoint,
        active_file: Option<&Path>,
        active_text: &str,
        working_dir: &Path,
    ) {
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
            synctex_x,
            synctex_y,
            page_height_pt,
            &mut self.synctex.cache,
        ) {
            Ok(res) => {
                self.synctex.loaded = true;
                self.synctex.status_msg = None;
                self.synctex.pending_inverse_jump = Some(res);
            }
            Err(synctex_err) => {
                if let Some(char_idx) = self.hit_test_char(page_index, pdf_pt)
                    && let Some(meta) = self.metadata_cache.page_metadata.peek(&page_index)
                {
                    let mut words = synctex::word_context_at(&meta.chars, char_idx, 4);
                    if words.section_hint.is_none()
                        && page_index > 0
                        && let Some(prev_meta) =
                            self.metadata_cache.page_metadata.peek(&(page_index - 1))
                        && !prev_meta.chars.is_empty()
                    {
                        words.section_hint = synctex::extract_section_hint(
                            &prev_meta.chars,
                            prev_meta.chars.len() - 1,
                        );
                    }
                    if let Some(fallback) = crate::search::pdf_sync::plain_pdf_fallback_jump(
                        &words,
                        active_file,
                        active_text,
                        working_dir,
                    ) {
                        self.synctex.status_msg =
                            Some("Matched PDF text in source (no .synctex.gz sidecar)".to_string());
                        self.synctex.pending_inverse_jump = Some(fallback);
                        return;
                    }
                }
                self.synctex.status_msg = Some(synctex_err);
            }
        }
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
        state.metadata_cache.page_metadata.put(
            0,
            PageMetadata {
                chars: vec![
                    PdfCharInfo {
                        ch: 'H',
                        rect: box_zero,
                    },
                    PdfCharInfo {
                        ch: 'i',
                        rect: box_zero,
                    },
                    PdfCharInfo {
                        ch: '!',
                        rect: box_zero,
                    },
                ],
                links: Vec::new(),
            },
        );
        state.metadata_cache.page_metadata.put(
            1,
            PageMetadata {
                chars: vec![
                    PdfCharInfo {
                        ch: 'O',
                        rect: box_zero,
                    },
                    PdfCharInfo {
                        ch: 'K',
                        rect: box_zero,
                    },
                ],
                links: Vec::new(),
            },
        );

        // Reverse drag order should normalize cleanly.
        state.metadata_cache.selection = Some(((1, 0), (0, 1)));
        assert_eq!(state.selected_text(), "i!\nO");
        state.metadata_cache.clear();
        assert_eq!(state.metadata_cache.cache_metrics().0, 0);
    }

    #[test]
    fn config_deserializes_without_new_pdf_fields() {
        let default_cfg = crate::config::CCslipsConfig::default();
        let mut val = serde_json::to_value(&default_cfg).unwrap();
        val["build"].as_object_mut().unwrap().remove("pdf_path");
        val["build"]
            .as_object_mut()
            .unwrap()
            .remove("pdfium_lib_path");
        val["ui"].as_object_mut().unwrap().remove("show_left_panel");
        val["ui"]
            .as_object_mut()
            .unwrap()
            .remove("show_right_panel");
        val["ui"]
            .as_object_mut()
            .unwrap()
            .remove("show_general_panel");
        val["ui"]
            .as_object_mut()
            .unwrap()
            .remove("general_panel_width");

        let parsed: crate::config::CCslipsConfig = serde_json::from_value(val).unwrap();
        assert_eq!(parsed.build.pdf_path.as_deref(), Some("main.pdf"));
        assert!(parsed.ui.show_left_panel);
        assert!(parsed.ui.show_right_panel);
        assert!(parsed.ui.show_general_panel);
        assert!((parsed.ui.general_panel_width - 420.0).abs() < 1e-4);
    }

    #[test]
    fn zoom_change_preserves_scroll_anchor_when_no_cursor_anchor() {
        let mut state = PdfViewerState::new();
        state.scroll_anchor = Some((4, 0.35));
        state.request_zoom_change(1.5);
        assert_eq!(state.pending_reload_scroll, Some((4, 0.35)));
    }

    #[test]
    fn metadata_cache_lru_caps_pages_and_allows_rerequesting_evicted() {
        let mut state = PdfViewerState::new();
        state.loaded_generation = 7;
        for page in 0..=MAX_METADATA_CACHE_PAGES {
            state.metadata_cache.requested_metadata.insert((7, page));
            state.metadata_cache.insert_page_metadata(
                7,
                page,
                PageMetadata {
                    chars: Vec::new(),
                    links: Vec::new(),
                },
            );
        }
        assert_eq!(
            state.metadata_cache.page_metadata.len(),
            MAX_METADATA_CACHE_PAGES
        );
        assert!(!state.metadata_cache.page_metadata.contains(&0));
        assert!(!state.metadata_cache.requested_metadata.contains(&(7, 0)));
        assert!(
            state
                .metadata_cache
                .requested_metadata
                .contains(&(7, MAX_METADATA_CACHE_PAGES))
        );
    }
}
