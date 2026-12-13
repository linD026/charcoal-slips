# Performance Profiler Subsystem (`src/perf/`)

The `perf` subsystem provides low-overhead, disjoint frame and burst profiling for `ccslips`, exposed via `src/perf/mod.rs` and rendered in the Right Panel's `⚡ Perf` tab (`src/ui/panels/tabs/perf.rs`).

## Design Goals

1. **Expose N+1 Loops:** Multiple calls to the same span within a single frame (e.g., per-line `painter.text` or per-folder `fs::read_dir`) accumulate into one per-frame total rather than reporting misleadingly small per-call averages.
2. **Isolate Bursts from Idle Time:** Typing bursts are separated from trailing idle frames via `Edit Only`, `Rolling 120`, and `Capture Burst (120f)` controls.
3. **Strict Disjoint Accounting:** Nested spans automatically subtract child time from parent self-time so `% Share` across UI phases sums cleanly to 100% without double-counting.

## Two-Level Accumulation Architecture

### Level 1: Thread-Local Disjoint Span Stack (Within-Frame)
- `perf::create("name")` registers a slot once (cached at call sites via `OnceLock` in `crate::perf_scope!("name")`) and returns a `Copy` `PerfTimer` (`id: usize`).
- Calling `.scope()` (or `.start()` / `.end()`) pushes `ActiveSpan { slot_id, start, child_ns }` onto a `thread_local!` stack.
- On exit (`PerfGuard::drop` or `end()`):
  - `elapsed_ns = start.elapsed()`
  - `self_ns = elapsed_ns.saturating_sub(child_ns)`
  - Parent span's `child_ns += elapsed_ns`
  - `(self_ns, +1 call)` is added to the thread-local `frame_scratch[slot_id]`.
- **Background threads:** Slots prefixed with `bg.` flush directly into the `Background` registry bucket when their root span exits, without calling `begin_frame()` / `end_frame()`.

### Level 2: Single-Lock Frame Flush & Session Buckets
- At the end of `CCslipsApp::update`, `perf::end_frame(is_edit)` flushes all touched `frame_scratch` slots into `OnceLock<Mutex<PerfRegistry>>` under one lock acquisition:
  - **All Frames (`all`):** `total_ns`, `total_calls`, `active_frames`, `last_frame_ns`, `max_frame_ns`.
  - **Edit Only (`edit`):** updated only on frames where editor text changed or autocomplete handled an edit.
  - **Rolling 120 (`rolling`):** bounded `VecDeque` keeping samples from the latest 120 UI frames.
- **Metrics Exposed (`PerfRowSnapshot`):**
  - `Calls/Fr = total_calls / active_frames`
  - `Mean/Fr (ms) = (total_ns / active_frames) / 1e6` (arithmetic mean)
  - `Max/Fr (ms) = max_frame_ns / 1e6`
  - `Total (ms) = total_ns / 1e6`
  - `% Share = slot.total_ns / sum(UI slot.total_ns) * 100` (`Background` excluded from UI `% Share`)

## Public API

- `perf::create(name: &'static str) -> PerfTimer` (and `crate::perf_scope!("name")`)
- `PerfTimer::{scope, start, end, report}`
- `perf::{start, end, begin_frame, end_frame, start_capture, set_enabled, is_enabled, reset, snapshot, report, report_for_mode}`
- `PerfResource`: `MonitoredResource` adapter registered in `RightTab::Monitor`.

## Right Panel UI (`src/ui/panels/tabs/perf.rs`)

- Tab `RightTab::Perf` (`⚡ Perf`) in `src/ui/panels/right.rs`.
- Starts paused by default (`ENABLED = false`) so no profiler overhead is incurred until the user clicks `▶ Start` or `⚡ Capture Burst (120f)`.
- While recording, renders only `⏸ Pause` so the Perf UI itself stays minimal; once paused, reveals `▶ Start`, `⚡ Capture Burst (120f)`, `Reset`, `Export data` (copies Markdown table to clipboard), the view selector (`All Frames` | `Edit Only` | `Rolling 120`), and the grouped metrics table (throttled at `250 ms` / 4 Hz).
