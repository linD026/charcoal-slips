# Subsystem Rules: Memory Monitor (`src/monitor.rs`, `src/ui/panels/tabs/monitor.rs`)

Agents introducing or modifying caches, stacks, buffers, or memory-accumulating internal state must follow these rules:

1. **Memory Resource Monitor Registration:**
   - Whenever introducing a new stack, cache, buffer, or internal state that can accumulate memory, implement `MonitoredResource` (`src/monitor.rs`) with accurate byte/item reporting and cleanup support, and register it in `RightTab::Monitor` (`src/ui/panels/tabs/monitor.rs`).
