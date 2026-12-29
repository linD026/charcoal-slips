//! Two-level disjoint performance profiler for UI frames, bursts, and background workers.
//!
//! Level 1 accumulates multiple calls to the same slot within a single frame into
//! `(frame_self_ns, frame_calls)` using a thread-local RAII span stack that automatically
//! subtracts nested child durations from parent spans (no double-counting).
//! Level 2 flushes once per frame into session buckets (`All Frames`, `Edit Only`, and a
//! `Rolling 120`-frame window) plus a separate `Background` bucket for worker threads.

use crate::monitor::{MonitoredResource, ResourceCategory, ResourceMetrics};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const ROLLING_WINDOW_FRAMES: usize = 120;

static ENABLED: AtomicBool = AtomicBool::new(false);

fn store() -> &'static Mutex<PerfRegistry> {
    static STORE: OnceLock<Mutex<PerfRegistry>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(PerfRegistry::default()))
}

/// Logical grouping for UI presentation and `% Share` isolation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PerfGroup {
    Frame,
    Panels,
    Editor,
    Background,
    Other,
}

impl PerfGroup {
    /// Human-readable group header in the Right Panel `⚡ Perf` table and Markdown report.
    pub fn label(self) -> &'static str {
        match self {
            Self::Frame => "Frame",
            Self::Panels => "Panels",
            Self::Editor => "Editor",
            Self::Background => "Background",
            Self::Other => "Other",
        }
    }

    fn from_name(name: &str) -> Self {
        if name.starts_with("frame.") {
            Self::Frame
        } else if name.starts_with("panel.") {
            Self::Panels
        } else if name.starts_with("editor.") {
            Self::Editor
        } else if name.starts_with("bg.") {
            Self::Background
        } else {
            Self::Other
        }
    }
}

/// Lightweight `Copy` handle for a registered profiler slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerfTimer {
    id: usize,
}

impl PerfTimer {
    /// Starts an RAII span that records disjoint self-time when dropped.
    #[inline]
    pub fn scope(self) -> PerfGuard {
        if ENABLED.load(Ordering::Relaxed) {
            push_span(self.id);
            PerfGuard {
                id: self.id,
                active: true,
            }
        } else {
            PerfGuard {
                id: self.id,
                active: false,
            }
        }
    }

    /// Begins a manual (non-lexical) span for this timer. Pair with [`PerfTimer::end`].
    #[allow(dead_code)]
    #[inline]
    pub fn start(self) {
        if ENABLED.load(Ordering::Relaxed) {
            push_span(self.id);
        }
    }

    /// Ends a manual span started with [`PerfTimer::start`].
    #[allow(dead_code)]
    #[inline]
    pub fn end(self) {
        if ENABLED.load(Ordering::Relaxed) {
            pop_span(self.id);
        }
    }

    /// Returns a formatted one-line summary for this timer across the current session.
    #[allow(dead_code)]
    pub fn report(self) -> String {
        let Ok(reg) = store().lock() else {
            return String::new();
        };
        let Some(slot) = reg.slots.get(self.id) else {
            return String::new();
        };
        let m = &slot.all;
        let mean_ms = if m.active_frames > 0 {
            (m.total_ns as f64 / m.active_frames as f64) / 1e6
        } else {
            0.0
        };
        let total_ms = m.total_ns as f64 / 1e6;
        let calls_per_fr = if m.active_frames > 0 {
            m.total_calls as f64 / m.active_frames as f64
        } else {
            0.0
        };
        format!(
            "{}: mean={:.3} ms/fr, calls={:.1}/fr, max={:.3} ms, total={:.2} ms ({} fr)",
            slot.name,
            mean_ms,
            calls_per_fr,
            m.max_frame_ns as f64 / 1e6,
            total_ms,
            m.active_frames,
        )
    }
}

/// RAII scope guard returned by [`PerfTimer::scope`].
pub struct PerfGuard {
    id: usize,
    active: bool,
}

impl Drop for PerfGuard {
    #[inline]
    fn drop(&mut self) {
        if self.active {
            pop_span(self.id);
        }
    }
}

/// Registers `$name` once via `OnceLock` and opens a disjoint RAII [`PerfGuard`] for the current block.
#[macro_export]
macro_rules! perf_scope {
    ($name:expr) => {{
        static TIMER: std::sync::OnceLock<$crate::perf::PerfTimer> = std::sync::OnceLock::new();
        TIMER.get_or_init(|| $crate::perf::create($name)).scope()
    }};
}

/// Registers (or looks up) a named metric slot and returns a `Copy` [`PerfTimer`] handle.
pub fn create(name: &'static str) -> PerfTimer {
    let mut reg = store().lock().expect("perf registry poisoned");
    if let Some(&id) = reg.name_to_id.get(name) {
        return PerfTimer { id };
    }
    let id = reg.slots.len();
    reg.slots.push(SlotRecord::new(name));
    reg.name_to_id.insert(name, id);
    PerfTimer { id }
}

/// Starts a named span by string lookup (prefer caching [`create`] at hot call sites).
#[allow(dead_code)]
pub fn start(name: &'static str) {
    if ENABLED.load(Ordering::Relaxed) {
        create(name).start();
    }
}

/// Ends a named span started via [`start`].
#[allow(dead_code)]
pub fn end(name: &'static str) {
    if ENABLED.load(Ordering::Relaxed) {
        create(name).end();
    }
}

/// Enables or pauses profiling globally.
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    if !enabled && let Ok(mut reg) = store().lock() {
        reg.capture_remaining = None;
    }
}

/// Returns `true` when profiling is actively recording spans.
#[inline]
pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Resets all accumulated session counters and starts recording a burst (optionally auto-pausing
/// after `max_frames` UI frames).
pub fn start_capture(max_frames: Option<u64>) {
    reset();
    if let Ok(mut reg) = store().lock() {
        reg.capture_remaining = max_frames;
    }
    ENABLED.store(true, Ordering::Relaxed);
}

/// Clears all accumulated frame, edit, rolling, and background metrics while keeping registered slots.
pub fn reset() {
    TLS_STATE.with(|tls| {
        let state = &mut *tls.borrow_mut();
        state.stack.clear();
        for idx in state.active_slots.drain(..) {
            if let Some(acc) = state.frame_scratch.get_mut(idx) {
                *acc = FrameSlotAcc::default();
            }
        }
    });

    if let Ok(mut reg) = store().lock() {
        reg.all_frames = 0;
        reg.edit_frames = 0;
        reg.capture_remaining = None;
        for slot in &mut reg.slots {
            slot.clear_metrics();
        }
    }
}

/// Prepares the thread-local frame accumulator at the start of a UI frame.
#[inline]
pub fn begin_frame() {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    TLS_STATE.with(|tls| {
        let state = &mut *tls.borrow_mut();
        state.stack.clear();
        for idx in state.active_slots.drain(..) {
            if let Some(acc) = state.frame_scratch.get_mut(idx) {
                *acc = FrameSlotAcc::default();
            }
        }
    });
}

/// Flushes accumulated per-frame self-times into the global registry in a single lock acquisition.
pub fn end_frame(is_edit: bool) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }

    let mut flushed: Vec<(usize, u64, u32)> = Vec::new();
    TLS_STATE.with(|tls| {
        let state = &mut *tls.borrow_mut();
        // Close any leaked spans defensively in LIFO order.
        while let Some(span) = state.stack.last().copied() {
            pop_span_in_state(state, span.slot_id);
        }
        for idx in state.active_slots.drain(..) {
            let acc = &mut state.frame_scratch[idx];
            if acc.calls > 0 {
                flushed.push((idx, acc.self_ns, acc.calls));
                *acc = FrameSlotAcc::default();
            }
        }
    });

    let Ok(mut reg) = store().lock() else {
        return;
    };

    reg.all_frames = reg.all_frames.saturating_add(1);
    if is_edit {
        reg.edit_frames = reg.edit_frames.saturating_add(1);
    }
    let current_frame_id = reg.all_frames;

    for (slot_id, self_ns, calls) in flushed {
        if let Some(slot) = reg.slots.get_mut(slot_id) {
            slot.all.record(self_ns, calls);
            if is_edit {
                slot.edit.record(self_ns, calls);
            }
            slot.record_rolling(current_frame_id, self_ns, calls);
        }
    }

    // Prune rolling window entries older than `ROLLING_WINDOW_FRAMES`.
    let cutoff = current_frame_id.saturating_sub(ROLLING_WINDOW_FRAMES as u64);
    for slot in &mut reg.slots {
        while let Some(front) = slot.rolling.front() {
            if front.frame_id <= cutoff {
                slot.rolling.pop_front();
            } else {
                break;
            }
        }
    }

    if let Some(rem) = reg.capture_remaining {
        if rem <= 1 {
            reg.capture_remaining = None;
            ENABLED.store(false, Ordering::Relaxed);
        } else {
            reg.capture_remaining = Some(rem - 1);
        }
    }
}

/// Filter mode for [`snapshot`] and the Right Panel `⚡ Perf` view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerfViewMode {
    AllFrames,
    EditOnly,
    Rolling120,
}

/// Immutable per-slot row for UI rendering and Markdown reporting.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct PerfRowSnapshot {
    pub name: &'static str,
    pub group: PerfGroup,
    pub calls_per_frame: f64,
    pub mean_frame_ms: f64,
    pub max_frame_ms: f64,
    pub total_ms: f64,
    pub share_pct: f64,
    pub active_frames: u64,
}

/// Point-in-time snapshot of the profiler session.
#[derive(Clone, Debug)]
pub struct PerfSnapshot {
    pub enabled: bool,
    pub capture_remaining: Option<u64>,
    pub all_frames: u64,
    pub edit_frames: u64,
    pub total_ui_ms: f64,
    pub avg_frame_ms: f64,
    pub rows: Vec<PerfRowSnapshot>,
}

/// Builds a point-in-time snapshot of all recorded metrics under `mode`.
pub fn snapshot(mode: PerfViewMode) -> PerfSnapshot {
    let Ok(reg) = store().lock() else {
        return PerfSnapshot {
            enabled: is_enabled(),
            capture_remaining: None,
            all_frames: 0,
            edit_frames: 0,
            total_ui_ms: 0.0,
            avg_frame_ms: 0.0,
            rows: Vec::new(),
        };
    };

    let mut ui_total_ns = 0u64;
    let mut frame_count_for_avg = match mode {
        PerfViewMode::AllFrames => reg.all_frames,
        PerfViewMode::EditOnly => reg.edit_frames,
        PerfViewMode::Rolling120 => reg.all_frames.min(ROLLING_WINDOW_FRAMES as u64),
    };

    // First pass: collect per-slot raw totals for the selected view mode and compute total UI ns.
    let mut raw: Vec<(&SlotRecord, u64, u64, u64, u64)> = Vec::with_capacity(reg.slots.len());
    for slot in &reg.slots {
        let (total_ns, total_calls, active_frames, max_ns) = match mode {
            PerfViewMode::AllFrames => (
                slot.all.total_ns,
                slot.all.total_calls,
                slot.all.active_frames,
                slot.all.max_frame_ns,
            ),
            PerfViewMode::EditOnly => (
                slot.edit.total_ns,
                slot.edit.total_calls,
                slot.edit.active_frames,
                slot.edit.max_frame_ns,
            ),
            PerfViewMode::Rolling120 => {
                let mut t_ns = 0u64;
                let mut t_calls = 0u64;
                let mut m_ns = 0u64;
                for sample in &slot.rolling {
                    t_ns = t_ns.saturating_add(sample.self_ns);
                    t_calls = t_calls.saturating_add(sample.calls as u64);
                    m_ns = m_ns.max(sample.self_ns);
                }
                (t_ns, t_calls, slot.rolling.len() as u64, m_ns)
            }
        };

        if slot.group != PerfGroup::Background {
            ui_total_ns = ui_total_ns.saturating_add(total_ns);
        }
        raw.push((slot, total_ns, total_calls, active_frames, max_ns));
    }

    // If `frame.update` ran, its active_frames matches Rolling120 active UI frames cleanly.
    if mode == PerfViewMode::Rolling120
        && let Some((_, _, _, af, _)) = raw.iter().find(|(s, ..)| s.name == "frame.update")
    {
        frame_count_for_avg = *af;
    }

    let mut rows: Vec<PerfRowSnapshot> = raw
        .into_iter()
        .filter(|(_, _, calls, active, _)| *calls > 0 || *active > 0)
        .map(|(slot, total_ns, total_calls, active_frames, max_ns)| {
            let denom = active_frames.max(1) as f64;
            let share_pct = if slot.group == PerfGroup::Background || ui_total_ns == 0 {
                0.0
            } else {
                (total_ns as f64 / ui_total_ns as f64) * 100.0
            };
            PerfRowSnapshot {
                name: slot.name,
                group: slot.group,
                calls_per_frame: total_calls as f64 / denom,
                mean_frame_ms: (total_ns as f64 / denom) / 1e6,
                max_frame_ms: max_ns as f64 / 1e6,
                total_ms: total_ns as f64 / 1e6,
                share_pct,
                active_frames,
            }
        })
        .collect();

    rows.sort_by(|a, b| {
        a.group
            .cmp(&b.group)
            .then_with(|| b.total_ms.total_cmp(&a.total_ms))
    });

    let total_ui_ms = ui_total_ns as f64 / 1e6;
    let avg_frame_ms = if frame_count_for_avg > 0 {
        total_ui_ms / frame_count_for_avg as f64
    } else {
        0.0
    };

    PerfSnapshot {
        enabled: is_enabled(),
        capture_remaining: reg.capture_remaining,
        all_frames: reg.all_frames,
        edit_frames: reg.edit_frames,
        total_ui_ms,
        avg_frame_ms,
        rows,
    }
}

/// Formats a Markdown table summarizing all recorded disjoint metrics.
#[allow(dead_code)]
pub fn report() -> String {
    report_for_mode(PerfViewMode::AllFrames)
}

/// Formats a Markdown table for a specific [`PerfViewMode`].
pub fn report_for_mode(mode: PerfViewMode) -> String {
    let snap = snapshot(mode);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Frames: {} ({} edit) | Total UI: {:.2} ms | Avg Frame: {:.3} ms\n",
        snap.all_frames, snap.edit_frames, snap.total_ui_ms, snap.avg_frame_ms
    );
    let _ = writeln!(
        out,
        "| Group | Phase | Calls/Fr | Mean/Fr (ms) | Max/Fr (ms) | Total (ms) | % Share |"
    );
    let _ = writeln!(out, "| --- | --- | ---: | ---: | ---: | ---: | ---: |");
    for row in &snap.rows {
        let share = if row.group == PerfGroup::Background {
            "—".to_string()
        } else {
            format!("{:.1}%", row.share_pct)
        };
        let _ = writeln!(
            out,
            "| {} | {} | {:.1} | {:.3} | {:.3} | {:.2} | {} |",
            row.group.label(),
            row.name,
            row.calls_per_frame,
            row.mean_frame_ms,
            row.max_frame_ms,
            row.total_ms,
            share
        );
    }
    out
}

/// `MonitoredResource` adapter exposing profiler memory usage and reset in `RightTab::Monitor`.
pub struct PerfResource;

impl MonitoredResource for PerfResource {
    fn resource_name(&self) -> &str {
        "Performance Profiler"
    }

    fn resource_category(&self) -> ResourceCategory {
        ResourceCategory::Runtime
    }

    fn metrics(&self) -> ResourceMetrics {
        let Ok(reg) = store().lock() else {
            return ResourceMetrics {
                item_count: 0,
                item_label: "slots",
                bytes: 0,
                detail: None,
            };
        };
        let rolling_items: usize = reg.slots.iter().map(|s| s.rolling.len()).sum();
        let bytes =
            reg.slots.len() * size_of::<SlotRecord>() + rolling_items * size_of::<RollingSample>();
        ResourceMetrics {
            item_count: reg.slots.len(),
            item_label: "slots",
            bytes,
            detail: Some(format!("{} frames", reg.all_frames)),
        }
    }

    fn clear_resource(&mut self) {
        reset();
    }
}

// ==========================================
// INTERNAL STORAGE & THREAD-LOCAL STACK
// ==========================================

#[derive(Clone, Copy, Default)]
struct BucketStats {
    total_ns: u64,
    total_calls: u64,
    active_frames: u64,
    last_frame_ns: u64,
    max_frame_ns: u64,
}

impl BucketStats {
    fn record(&mut self, frame_ns: u64, frame_calls: u32) {
        self.total_ns = self.total_ns.saturating_add(frame_ns);
        self.total_calls = self.total_calls.saturating_add(frame_calls as u64);
        self.active_frames = self.active_frames.saturating_add(1);
        self.last_frame_ns = frame_ns;
        self.max_frame_ns = self.max_frame_ns.max(frame_ns);
    }
}

#[derive(Clone, Copy)]
struct RollingSample {
    frame_id: u64,
    self_ns: u64,
    calls: u32,
}

struct SlotRecord {
    name: &'static str,
    group: PerfGroup,
    all: BucketStats,
    edit: BucketStats,
    rolling: VecDeque<RollingSample>,
}

impl SlotRecord {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            group: PerfGroup::from_name(name),
            all: BucketStats::default(),
            edit: BucketStats::default(),
            rolling: VecDeque::with_capacity(ROLLING_WINDOW_FRAMES),
        }
    }

    fn clear_metrics(&mut self) {
        self.all = BucketStats::default();
        self.edit = BucketStats::default();
        self.rolling.clear();
    }

    fn record_rolling(&mut self, frame_id: u64, self_ns: u64, calls: u32) {
        self.rolling.push_back(RollingSample {
            frame_id,
            self_ns,
            calls,
        });
        while self.rolling.len() > ROLLING_WINDOW_FRAMES {
            self.rolling.pop_front();
        }
    }
}

#[derive(Default)]
struct PerfRegistry {
    slots: Vec<SlotRecord>,
    name_to_id: HashMap<&'static str, usize>,
    all_frames: u64,
    edit_frames: u64,
    capture_remaining: Option<u64>,
}

#[derive(Clone, Copy)]
struct ActiveSpan {
    slot_id: usize,
    start: Instant,
    child_ns: u64,
}

#[derive(Clone, Copy, Default)]
struct FrameSlotAcc {
    self_ns: u64,
    calls: u32,
}

#[derive(Default)]
struct ThreadPerfState {
    stack: Vec<ActiveSpan>,
    frame_scratch: Vec<FrameSlotAcc>,
    active_slots: Vec<usize>,
}

thread_local! {
    static TLS_STATE: RefCell<ThreadPerfState> = RefCell::new(ThreadPerfState::default());
}

#[inline]
fn push_span(slot_id: usize) {
    TLS_STATE.with(|tls| {
        tls.borrow_mut().stack.push(ActiveSpan {
            slot_id,
            start: Instant::now(),
            child_ns: 0,
        });
    });
}

#[inline]
fn pop_span_in_state(state: &mut ThreadPerfState, slot_id: usize) {
    let Some(pos) = state.stack.iter().rposition(|s| s.slot_id == slot_id) else {
        return;
    };
    let span = state.stack.remove(pos);
    let elapsed_ns = span.start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
    let self_ns = elapsed_ns.saturating_sub(span.child_ns);

    if let Some(parent) = pos.checked_sub(1).and_then(|p| state.stack.get_mut(p)) {
        parent.child_ns = parent.child_ns.saturating_add(elapsed_ns);
    }

    if state.frame_scratch.len() <= slot_id {
        state
            .frame_scratch
            .resize(slot_id + 1, FrameSlotAcc::default());
    }
    let is_first = state.frame_scratch[slot_id].calls == 0;
    if is_first {
        state.active_slots.push(slot_id);
    }
    let acc = &mut state.frame_scratch[slot_id];
    acc.self_ns = acc.self_ns.saturating_add(self_ns);
    acc.calls = acc.calls.saturating_add(1);
}

#[inline]
fn pop_span(slot_id: usize) {
    let mut background_flush: Option<Vec<(usize, u64, u32)>> = None;

    TLS_STATE.with(|tls| {
        let state = &mut *tls.borrow_mut();
        pop_span_in_state(state, slot_id);

        // Background threads flush root spans immediately into the Background bucket without `end_frame`.
        if state.stack.is_empty() && is_background_slot(slot_id) {
            let mut items = Vec::with_capacity(state.active_slots.len());
            for idx in state.active_slots.drain(..) {
                let a = &mut state.frame_scratch[idx];
                if a.calls > 0 {
                    items.push((idx, a.self_ns, a.calls));
                    *a = FrameSlotAcc::default();
                }
            }
            background_flush = Some(items);
        }
    });

    if let Some(items) = background_flush
        && let Ok(mut reg) = store().lock()
    {
        let fid = reg.all_frames;
        for (idx, self_ns, calls) in items {
            if let Some(slot) = reg.slots.get_mut(idx) {
                slot.all.record(self_ns, calls);
                slot.record_rolling(fid, self_ns, calls);
            }
        }
    }
}

#[inline]
fn is_background_slot(slot_id: usize) -> bool {
    store()
        .lock()
        .ok()
        .and_then(|reg| {
            reg.slots
                .get(slot_id)
                .map(|s| s.group == PerfGroup::Background)
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn test_lock() -> std::sync::MutexGuard<'static, ()> {
        static TEST_MUTEX: OnceLock<Mutex<()>> = OnceLock::new();
        TEST_MUTEX.get_or_init(|| Mutex::new(())).lock().unwrap()
    }

    #[test]
    fn nested_scopes_stay_disjoint_and_accumulate_within_frame() {
        let _guard = test_lock();
        start_capture(None);

        let outer = create("frame.test_outer");
        let inner = create("editor.test_inner");

        begin_frame();
        {
            let _g_outer = outer.scope();
            std::thread::sleep(Duration::from_millis(2));
            for _ in 0..3 {
                let _g_inner = inner.scope();
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        end_frame(true);

        let snap = snapshot(PerfViewMode::AllFrames);
        assert_eq!(snap.all_frames, 1);
        assert_eq!(snap.edit_frames, 1);

        let outer_row = snap
            .rows
            .iter()
            .find(|r| r.name == "frame.test_outer")
            .unwrap();
        let inner_row = snap
            .rows
            .iter()
            .find(|r| r.name == "editor.test_inner")
            .unwrap();

        assert_eq!(inner_row.calls_per_frame, 3.0);
        // Inner took ~6 ms across 3 calls; outer self-time should exclude inner (~2 ms, < 5 ms).
        assert!(
            inner_row.mean_frame_ms >= 5.0,
            "inner was {}",
            inner_row.mean_frame_ms
        );
        assert!(
            outer_row.mean_frame_ms < inner_row.mean_frame_ms,
            "outer self-time {} should exclude nested inner {}",
            outer_row.mean_frame_ms,
            inner_row.mean_frame_ms
        );
    }

    #[test]
    fn edit_only_and_capture_burst_auto_stop_work() {
        let _guard = test_lock();
        start_capture(Some(2));

        let work = create("editor.test_burst");

        begin_frame();
        {
            let _g = work.scope();
        }
        end_frame(false);
        assert!(is_enabled());

        begin_frame();
        {
            let _g = work.scope();
        }
        end_frame(true);
        // Auto-pauses after 2 frames.
        assert!(!is_enabled());

        let all_snap = snapshot(PerfViewMode::AllFrames);
        let edit_snap = snapshot(PerfViewMode::EditOnly);
        assert_eq!(all_snap.all_frames, 2);
        assert_eq!(edit_snap.edit_frames, 1);
        assert_eq!(
            all_snap
                .rows
                .iter()
                .find(|r| r.name == "editor.test_burst")
                .unwrap()
                .active_frames,
            2
        );
        assert_eq!(
            edit_snap
                .rows
                .iter()
                .find(|r| r.name == "editor.test_burst")
                .unwrap()
                .active_frames,
            1
        );
    }
}
