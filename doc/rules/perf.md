# Subsystem Rules: Performance Profiler (`src/perf/`)

Agents modifying `src/perf/`, `src/ui/panels/tabs/perf.rs`, or adding/editing instrumentation spans must follow these rules:

1. **Preserve Disjoint Span Accounting (`AGENTS.md` Rule 11):**
   - Never manually add or subtract sibling timers when nesting spans; always use `crate::perf_scope!("...")` or `PerfTimer::scope()` so the thread-local stack deducts child time from parent `self_ns` automatically.
   - Keep `frame.update` as the outermost UI frame wrapper inside `begin_frame()` / `end_frame(is_edit)`.
2. **Use Naming Prefixes for Group & Share Isolation:**
   - Prefix UI frame spans with `frame.`, panel spans with `panel.`, editor spans with `editor.`, and worker-thread spans with `bg.`.
   - Never mix `bg.*` spans into UI frame totals; background workers must not call `begin_frame()` or `end_frame()`.
3. **Cache Slot Handles at Hot Call Sites:**
   - Always use `crate::perf_scope!("name")` or a `OnceLock<PerfTimer>` initialized via `perf::create("name")`. Avoid calling `perf::start("name")` / `perf::end("name")` in tight loops where string hashing would add overhead.
4. **Keep Paused Overhead Negligible & UI Throttled:**
   - Gate hot instrumentation behind `ENABLED.load(Ordering::Relaxed)` without locking the global mutex on span entry/exit.
   - Keep `PerfPanelState::render` throttled (currently `250 ms`) and instrumented under `panel.perf_ui` so `panel.right` remains disjoint.
5. **Arithmetic Means Only:**
   - Compute `Mean/Fr` strictly from `total_ns / active_frames` (arithmetic mean). Do not report or sum medians as additive totals.
