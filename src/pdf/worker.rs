//! Background PDFium worker thread.
//!
//! Owns the PDFium library instance and active `PdfDocument`, servicing document
//! loads, prioritized page rasterizations, lazy text/link extraction, and
//! cancellable full-document search off the `egui` UI thread.

use crate::pdf::transform::PdfBox;
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use pdfium_render::prelude::*;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::thread;

/// Shared library bytes embedded at compile time by `build.rs` so the app runs standalone.
const EMBEDDED_PDFIUM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libpdfium_embedded"));

/// Returns the byte size of the compile-time embedded PDFium shared library.
pub fn embedded_pdfium_size_bytes() -> usize {
    EMBEDDED_PDFIUM.len()
}
/// Keeps the temporary directory holding the unpacked PDFium library alive for the process lifetime
/// (required on platforms like Windows that cannot unlink a mapped DLL).
static EMBEDDED_TEMP_DIR: OnceLock<tempfile::TempDir> = OnceLock::new();

/// Character glyph and bounding box in PDF points for selection hit-testing.
#[derive(Clone, Debug)]
pub struct PdfCharInfo {
    pub ch: char,
    pub rect: PdfBox,
}

/// Destination of a PDF link annotation.
#[derive(Clone, Debug)]
pub enum LinkTarget {
    Internal { page: usize, y_pt: Option<f32> },
    Uri(String),
}

/// Clickable link annotation bounds and resolved target.
#[derive(Clone, Debug)]
pub struct PdfLinkInfo {
    pub rect: PdfBox,
    pub target: LinkTarget,
}

/// Single search hit on a page (split into one or more bounding rectangles across line wraps).
#[derive(Clone, Debug)]
pub struct PdfSearchMatch {
    pub page_index: usize,
    pub rects: Vec<PdfBox>,
}

/// Commands sent from the UI thread to the PDF background worker.
#[derive(Debug)]
pub enum WorkerCommand {
    LoadDocument {
        generation: u64,
        path: PathBuf,
        pdfium_lib_path: Option<String>,
    },
    RenderPage {
        generation: u64,
        page_index: usize,
        target_px_width: u32,
        scale_key: u32,
        high_priority: bool,
    },
    LoadPageMetadata {
        generation: u64,
        page_index: usize,
    },
    Search {
        generation: u64,
        query: String,
    },
    Shutdown,
}

/// Events sent from the PDF background worker back to the UI thread.
pub enum WorkerEvent {
    DocumentLoaded {
        generation: u64,
        path: PathBuf,
        page_sizes: Vec<(f32, f32)>,
        page_crop_origins: Vec<(f32, f32)>,
    },
    DocumentError {
        generation: u64,
        error: String,
    },
    PageRendered {
        generation: u64,
        page_index: usize,
        scale_key: u32,
        image: egui::ColorImage,
    },
    PageRenderFailed {
        generation: u64,
        page_index: usize,
        scale_key: u32,
    },
    PageMetadataReady {
        generation: u64,
        page_index: usize,
        chars: Vec<PdfCharInfo>,
        links: Vec<PdfLinkInfo>,
    },
    SearchFinished {
        generation: u64,
        query: String,
        matches: Vec<PdfSearchMatch>,
    },
}

#[derive(Clone, Copy, Debug)]
struct PendingRender {
    generation: u64,
    page_index: usize,
    target_px_width: u32,
    scale_key: u32,
    high_priority: bool,
    seq: u64,
}

/// Spawns the dedicated PDF render worker thread and returns its command/event channels.
pub fn spawn_worker(
    ctx: egui::Context,
) -> (
    Sender<WorkerCommand>,
    Receiver<WorkerEvent>,
    thread::JoinHandle<()>,
) {
    let (tx_cmd, rx_cmd) = crossbeam_channel::unbounded();
    let (tx_evt, rx_evt) = crossbeam_channel::unbounded();

    let handle = thread::Builder::new()
        .name("pdf-render-worker".to_string())
        .spawn(move || {
            worker_loop(ctx, rx_cmd, tx_evt);
        })
        .expect("Failed to spawn PDF render worker thread");

    (tx_cmd, rx_evt, handle)
}

/// Initializes PDFium from `custom_lib_path` when configured, or falls back to unpacking
/// and binding the compile-time embedded shared library.
fn init_pdfium(custom_lib_path: Option<&str>) -> Result<Pdfium, String> {
    if let Some(custom) = custom_lib_path.map(str::trim).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(custom);
        let bindings = Pdfium::bind_to_library(&path)
            .or_else(|_| {
                Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(&path))
            })
            .map_err(|e| format!("Failed to load PDFium from '{}': {}", custom, e))?;
        return Ok(Pdfium::new(bindings));
    }

    // Reuse previously extracted temp library if already unpacked in this process.
    let lib_path = if let Some(dir) = EMBEDDED_TEMP_DIR.get() {
        dir.path().join(Pdfium::pdfium_platform_library_name())
    } else {
        let mut builder = tempfile::Builder::new();
        builder.prefix("ccslips-pdfium-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = builder
            .tempdir()
            .map_err(|e| format!("Failed to create temp dir for embedded PDFium: {}", e))?;
        let path = dir.path().join(Pdfium::pdfium_platform_library_name());
        fs::write(&path, EMBEDDED_PDFIUM)
            .map_err(|e| format!("Failed to write embedded PDFium library: {}", e))?;
        let _ = EMBEDDED_TEMP_DIR.set(dir);
        EMBEDDED_TEMP_DIR
            .get()
            .expect("EMBEDDED_TEMP_DIR initialized")
            .path()
            .join(Pdfium::pdfium_platform_library_name())
    };

    let bindings = Pdfium::bind_to_library(&lib_path)
        .map_err(|e| format!("Failed to bind embedded PDFium library: {}", e))?;
    Ok(Pdfium::new(bindings))
}

fn pdf_rect_to_box(r: PdfRect) -> PdfBox {
    PdfBox {
        left: r.left().value,
        bottom: r.bottom().value,
        right: r.right().value,
        top: r.top().value,
    }
}

/// Latest-wins work queue that drops stale-generation jobs and deduplicates per-page renders.
struct QueuedWork {
    active_generation: u64,
    pending_load: Option<(u64, PathBuf, Option<String>)>,
    pending_renders: HashMap<usize, PendingRender>,
    pending_metadata: Vec<(u64, usize)>,
    pending_search: Option<(u64, String)>,
    seq_counter: u64,
}

impl QueuedWork {
    fn new() -> Self {
        Self {
            active_generation: 0,
            pending_load: None,
            pending_renders: HashMap::new(),
            pending_metadata: Vec::new(),
            pending_search: None,
            seq_counter: 0,
        }
    }

    fn ingest(&mut self, cmd: WorkerCommand) -> bool {
        match cmd {
            WorkerCommand::Shutdown => return false,
            WorkerCommand::LoadDocument {
                generation,
                path,
                pdfium_lib_path,
            } => {
                if generation >= self.active_generation {
                    self.active_generation = generation;
                    self.pending_load = Some((generation, path, pdfium_lib_path));
                    self.pending_renders.clear();
                    self.pending_metadata.clear();
                    self.pending_search = None;
                }
            }
            WorkerCommand::RenderPage {
                generation,
                page_index,
                target_px_width,
                scale_key,
                high_priority,
            } => {
                if generation == self.active_generation {
                    self.seq_counter += 1;
                    self.pending_renders.insert(
                        page_index,
                        PendingRender {
                            generation,
                            page_index,
                            target_px_width,
                            scale_key,
                            high_priority,
                            seq: self.seq_counter,
                        },
                    );
                }
            }
            WorkerCommand::LoadPageMetadata {
                generation,
                page_index,
            } => {
                if generation == self.active_generation
                    && !self
                        .pending_metadata
                        .iter()
                        .any(|&(g, p)| g == generation && p == page_index)
                {
                    self.pending_metadata.push((generation, page_index));
                }
            }
            WorkerCommand::Search { generation, query } => {
                if generation == self.active_generation {
                    self.pending_search = Some((generation, query));
                }
            }
        }
        true
    }

    fn has_work(&self) -> bool {
        self.pending_load.is_some()
            || !self.pending_renders.is_empty()
            || !self.pending_metadata.is_empty()
            || self.pending_search.is_some()
    }

    fn take_next_render(&mut self) -> Option<PendingRender> {
        let best_key = self
            .pending_renders
            .iter()
            .max_by_key(|(_, job)| (job.high_priority, job.seq))
            .map(|(&k, _)| k)?;
        self.pending_renders.remove(&best_key)
    }
}

/// Outer worker loop that initializes `Pdfium` and restarts the inner document session only
/// when `pdfium_lib_path` changes, avoiding lifetime conflicts with `PdfDocument<'_>`.
fn worker_loop(ctx: egui::Context, rx_cmd: Receiver<WorkerCommand>, tx_evt: Sender<WorkerEvent>) {
    let mut queue = QueuedWork::new();

    loop {
        if queue.pending_load.is_none() {
            match rx_cmd.recv() {
                Ok(cmd) => {
                    if !queue.ingest(cmd) {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
        for cmd in rx_cmd.try_iter() {
            if !queue.ingest(cmd) {
                return;
            }
        }

        let Some((generation, path, lib_path)) = queue.pending_load.take() else {
            continue;
        };

        let pdfium = match init_pdfium(lib_path.as_deref()) {
            Ok(p) => p,
            Err(err) => {
                let _ = tx_evt.send(WorkerEvent::DocumentError {
                    generation,
                    error: format!("{} ({})", err, path.display()),
                });
                ctx.request_repaint();
                continue;
            }
        };

        // Put the initial load back so `run_pdfium_session` executes it with `&pdfium`.
        queue.pending_load = Some((generation, path, lib_path.clone()));
        if !run_pdfium_session(&pdfium, &lib_path, &ctx, &rx_cmd, &tx_evt, &mut queue) {
            return;
        }
    }
}

fn run_pdfium_session(
    pdfium: &Pdfium,
    active_lib_path: &Option<String>,
    ctx: &egui::Context,
    rx_cmd: &Receiver<WorkerCommand>,
    tx_evt: &Sender<WorkerEvent>,
    queue: &mut QueuedWork,
) -> bool {
    let mut doc: Option<PdfDocument<'_>> = None;
    let mut doc_generation: u64 = 0;

    loop {
        if !queue.has_work() {
            match rx_cmd.recv() {
                Ok(cmd) => {
                    if !queue.ingest(cmd) {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }

        for cmd in rx_cmd.try_iter() {
            if !queue.ingest(cmd) {
                return false;
            }
        }

        // 1. Handle document load / reload first (highest priority).
        if let Some((generation, path, lib_path)) = queue.pending_load.take() {
            if &lib_path != active_lib_path {
                queue.pending_load = Some((generation, path, lib_path));
                return true;
            }

            match fs::read(&path) {
                Ok(bytes) => {
                    // Load from owned bytes in memory so external LaTeX rebuilds never hit file locks,
                    // keeping the previous valid `doc` intact until the replacement parses cleanly.
                    match pdfium.load_pdf_from_byte_vec(bytes, None) {
                        Ok(loaded) => {
                            let page_sizes: Vec<(f32, f32)> = loaded
                                .pages()
                                .iter()
                                .map(|p| (p.width().value, p.height().value))
                                .collect();
                            let page_crop_origins: Vec<(f32, f32)> = loaded
                                .pages()
                                .iter()
                                .map(|p| {
                                    p.boundaries()
                                        .crop()
                                        .map(|b| (b.bounds.left().value, b.bounds.bottom().value))
                                        .unwrap_or((0.0, 0.0))
                                })
                                .collect();
                            doc = Some(loaded);
                            doc_generation = generation;
                            let _ = tx_evt.send(WorkerEvent::DocumentLoaded {
                                generation,
                                path,
                                page_sizes,
                                page_crop_origins,
                            });
                            ctx.request_repaint();
                        }
                        Err(e) => {
                            if queue.pending_load.is_none() {
                                queue.active_generation = doc_generation;
                            }
                            let _ = tx_evt.send(WorkerEvent::DocumentError {
                                generation,
                                error: format!("Failed to parse PDF '{}': {}", path.display(), e),
                            });
                            ctx.request_repaint();
                        }
                    }
                }
                Err(e) => {
                    if queue.pending_load.is_none() {
                        queue.active_generation = doc_generation;
                    }
                    let _ = tx_evt.send(WorkerEvent::DocumentError {
                        generation,
                        error: format!("Failed to read PDF '{}': {}", path.display(), e),
                    });
                    ctx.request_repaint();
                }
            }
            continue;
        }

        // 2. Render one page at a time (latest-wins).
        if let Some(job) = queue.take_next_render() {
            if job.generation == doc_generation {
                let mut sent = false;
                if let Some(loaded) = doc.as_ref()
                    && let Ok(page) = loaded.pages().get(job.page_index as PdfPageIndex)
                {
                    let width_px = job.target_px_width.clamp(16, 4096) as Pixels;
                    let cfg = PdfRenderConfig::new()
                        .set_target_width(width_px)
                        .set_maximum_height(4096)
                        .set_clear_color(PdfColor::WHITE);
                    if let Ok(bitmap) = page.render_with_config(&cfg) {
                        let w = bitmap.width() as usize;
                        let h = bitmap.height() as usize;
                        let rgba = bitmap.as_rgba_bytes();
                        if w > 0 && h > 0 && w.saturating_mul(h).saturating_mul(4) == rgba.len() {
                            let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                            let _ = tx_evt.send(WorkerEvent::PageRendered {
                                generation: job.generation,
                                page_index: job.page_index,
                                scale_key: job.scale_key,
                                image,
                            });
                            sent = true;
                            ctx.request_repaint();
                        }
                    }
                }
                if !sent {
                    let _ = tx_evt.send(WorkerEvent::PageRenderFailed {
                        generation: job.generation,
                        page_index: job.page_index,
                        scale_key: job.scale_key,
                    });
                }
            }
            continue;
        }

        // 3. Extract text boxes & link annotations for visible pages.
        if let Some((generation, page_index)) = queue.pending_metadata.pop() {
            if generation == doc_generation
                && let Some(loaded) = doc.as_ref()
                && let Ok(page) = loaded.pages().get(page_index as PdfPageIndex)
            {
                let chars = extract_page_chars(&page);
                let links = extract_page_links(&page);
                let _ = tx_evt.send(WorkerEvent::PageMetadataReady {
                    generation,
                    page_index,
                    chars,
                    links,
                });
                ctx.request_repaint();
            }
            continue;
        }

        // 4. Run full-document text search.
        if let Some((generation, query)) = queue.pending_search.take()
            && generation == doc_generation
        {
            let (matches, shutdown) = if let Some(loaded) = doc.as_ref() {
                search_document(loaded, &query, rx_cmd, queue)
            } else {
                (Vec::new(), false)
            };
            if shutdown {
                return false;
            }
            if queue.active_generation == generation && queue.pending_search.is_none() {
                let _ = tx_evt.send(WorkerEvent::SearchFinished {
                    generation,
                    query,
                    matches,
                });
                ctx.request_repaint();
            }
        }
    }
}

fn extract_page_chars(page: &PdfPage<'_>) -> Vec<PdfCharInfo> {
    let mut out = Vec::new();
    let Ok(text) = page.text() else {
        return out;
    };
    for c in text.chars().iter() {
        let Some(ch) = c.unicode_char() else {
            continue;
        };
        let rect = c
            .loose_bounds()
            .or_else(|_| c.tight_bounds())
            .map(pdf_rect_to_box)
            .unwrap_or(PdfBox {
                left: 0.0,
                bottom: 0.0,
                right: 0.0,
                top: 0.0,
            });
        out.push(PdfCharInfo { ch, rect });
    }
    out
}

fn extract_page_links(page: &PdfPage<'_>) -> Vec<PdfLinkInfo> {
    let mut out = Vec::new();
    for link in page.links().iter() {
        let Ok(link_rect) = link.rect() else {
            continue;
        };
        let rect = pdf_rect_to_box(link_rect);
        let mut target = None;

        if let Some(action) = link.action() {
            match action {
                PdfAction::Uri(uri_action) => {
                    if let Ok(uri) = uri_action.uri() {
                        target = Some(LinkTarget::Uri(uri));
                    }
                }
                PdfAction::LocalDestination(local) => {
                    if let Ok(dest) = local.destination() {
                        target = destination_to_target(&dest);
                    }
                }
                _ => {}
            }
        }

        if target.is_none()
            && let Some(dest) = link.destination()
        {
            target = destination_to_target(&dest);
        }

        if let Some(target) = target {
            out.push(PdfLinkInfo { rect, target });
        }
    }
    out
}

fn destination_to_target(dest: &PdfDestination<'_>) -> Option<LinkTarget> {
    let page = dest.page_index().ok()? as usize;
    let y_pt = match dest.view_settings() {
        Ok(PdfDestinationViewSettings::SpecificCoordinatesAndZoom(_, y, _)) => y.map(|p| p.value),
        Ok(PdfDestinationViewSettings::FitPageHorizontallyToWindow(y)) => y.map(|p| p.value),
        Ok(PdfDestinationViewSettings::FitBoundsHorizontallyToWindow(y)) => y.map(|p| p.value),
        Ok(PdfDestinationViewSettings::FitPageToRectangle(r)) => Some(r.top().value),
        _ => None,
    };
    Some(LinkTarget::Internal { page, y_pt })
}

fn search_document(
    doc: &PdfDocument<'_>,
    query: &str,
    rx_cmd: &Receiver<WorkerCommand>,
    queue: &mut QueuedWork,
) -> (Vec<PdfSearchMatch>, bool) {
    let mut matches = Vec::new();
    if query.trim().is_empty() {
        return (matches, false);
    }

    let options = PdfSearchOptions::new();
    for (page_index, page) in doc.pages().iter().enumerate() {
        // Check periodically if search was superseded, doc reloaded, or shutdown requested.
        for cmd in rx_cmd.try_iter() {
            if !queue.ingest(cmd) {
                return (matches, true);
            }
        }
        if queue.pending_load.is_some() || queue.pending_search.is_some() {
            return (matches, false);
        }

        let Ok(text) = page.text() else {
            continue;
        };
        let Ok(search) = text.search(query, &options) else {
            continue;
        };
        while let Some(segments) = search.find_next() {
            let rects: Vec<PdfBox> = segments
                .iter()
                .map(|seg| pdf_rect_to_box(seg.bounds()))
                .collect();
            if !rects.is_empty() {
                matches.push(PdfSearchMatch { page_index, rects });
            }
        }
    }
    (matches, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_pdfium_binds_and_renders_minimal_pdf() {
        let pdfium = init_pdfium(None).expect("embedded PDFium should bind");
        let pdf_bytes = b"%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>\nendobj\n\
trailer\n<< /Root 1 0 R /Size 4 >>\n%%EOF"
            .to_vec();
        let doc = pdfium
            .load_pdf_from_byte_vec(pdf_bytes, None)
            .expect("should parse minimal PDF");
        assert_eq!(doc.pages().len(), 1);
        let page = doc.pages().get(0).expect("page 0");
        assert!((page.width().value - 200.0).abs() < 1e-2);
        assert!((page.height().value - 300.0).abs() < 1e-2);

        let cfg = PdfRenderConfig::new()
            .set_target_width(100)
            .set_clear_color(PdfColor::WHITE);
        let bitmap = page.render_with_config(&cfg).expect("render page");
        assert_eq!(bitmap.width(), 100);
        assert!(bitmap.height() > 0);
    }
}
