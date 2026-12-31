# AI Chat, Unified Tools & Agent Subsystem (`src/ai/`)

`src/ai/` implements a streaming multi-turn AI Chat tab (`RightTab::Chat`), session-scoped conversation memory (PMM), unified executable and prompt-only tools (`ToolSpec`), and direct clients for both Ollama (`/api/chat` NDJSON + `/api/tags`) and OpenAI-compatible (`/chat/completions` SSE/JSON + `/models`) endpoints. Background requests run via `reqwest::blocking` and stream live `AiEvent` updates back to `egui` without blocking the UI thread.

## End-to-End Execution Flow

```mermaid
flowchart LR
    UI["Chat Composer / Toolbar / Ctrl+I\n(src/ui/panels/tabs/ai_chat/, toolbar.rs)"] --> Dispatch["send_chat_message / run_tool / rerun_entry\n(src/ai/chat.rs)"]
    Dispatch -->|"ChatState + PMM boundary"| Agent["run_agent_request\n(src/ai/agent.rs)"]
    Agent --> PMM["prompts.rs & context.rs\n(src/ai/pmm/)"]
    Agent <-->|"NDJSON stream: true"| Ollama["OllamaClient::chat_stream_attempt\n(src/ai/endpoints/ollama.rs)"]
    Agent <-->|"SSE / JSON"| OpenAi["OpenAiClient::chat_stream_attempt\n(src/ai/endpoints/openai.rs)"]
    Agent <-->|"ToolSpec registry"| Tools["list_paras / grep_para / read_file /\nlist_dir / memory / grammar /\nfork_subagents / report_status /\nsummarize_session\n(src/ai/tools/)"]
    Agent -->|"AiEvent::Delta / Step / Finished\n+ request_repaint()"| App["CCslipsApp::update\n(src/main.rs)"]
    App --> ChatUI["RightTab::Chat + Windows\n(ai_chat/{mod,cards}.rs, windows/{context,tools}.rs)"]
    ChatUI -->|"Markdown + Diff"| MD["src/ui/markdown.rs & src/text_diff.rs"]
```

## Module Layout

| File | Responsibility |
| --- | --- |
| `src/ai/mod.rs` | Shared types: `AiStatus` (`Running`/`Done`/`Failed`), `AgentStep`, `AgentStepKind` (`Reasoning`, `Tool`, `Error` + hover `description()`), `TurnOutput`, `TokenUsage`, `SelectionContext`, `RetryNotice`, `SubagentState`, and `AiEvent` (including `ResetTurn` and boxed sub-agent events). |
| `src/ai/chat.rs` | `ChatEntry` (holding `turns: Vec<TurnOutput>`, `subagents: Vec<SubagentState>`, `tool_name`, `in_memory`, `steps`, `usage`), `ChatState`, `handle_event()`, `rebuild_memory()`, `send_chat_message()`, `run_tool()`, `rerun_entry()` (in-place replace in Chat & PMM), `refresh_models()` (via shared `ActiveClient`), and `approx_bytes()`. |
| `src/ai/agent.rs` | Shared streaming `run_agent_request()` orchestrator with `AgentPhase` (`Plan` -> `Join`), `SharedDocIndex`, `SharedWorkspace` (canonical root + open-editor buffer snapshot), `WorkspaceToolLimits`, shared `run_inference_turn()` helper (reused by `subagent.rs`), `execute_common_tool()` with `ToolScope` enforcement, per-step retry via `ActiveClient::chat_stream_with_retry()`, and live `AiEvent` streaming. |
| `src/ai/subagent.rs` | Bounded parallel fork-join runner (`run_subagents_fork()`, `format_joined_results()`) using `std::thread::scope` capped by `max_concurrent_subagents`, sharing `SharedDocIndex`, `SharedWorkspace`, and `Arc<EndpointCooldown>`. Sub-agents run statelessly with partial join (`[FAILED: ...]`) and never touch PMM. |
| `src/ai/endpoints/mod.rs` | Shared endpoint dispatch (`ActiveClient`), `EndpointCooldown` (per-`(endpoint, model)` shared backoff gate across concurrent agents), standardized transient-failure retry wrapper (`RetryPolicy`, `AttemptError`, `retry_with_policy()`, `parse_retry_after_header()`, `parse_retry_after_body()` — honors server-indicated delays or falls back to `retry_wait_secs`, default 60s), and blocking HTTP helpers (`build_http_client()`, `apply_auth()`, `map_send_error()`, `ensure_success()`, `get_text_checked()`, `origin_from_endpoint()`, `classify_http_error()`, single-pass `preview_snippet()`, `resolve_api_key()`). |
| `src/ai/endpoints/ollama.rs` | Direct blocking Ollama client. Adds `ThinkMode` (`Off`, `Auto`, `Low`, `Medium`, `High` serialized as `bool` or effort string), NDJSON `chat_stream_attempt()`, `OllamaError::is_retryable()`, and `list_models()` (`GET {origin}/api/tags`). Reports JSON decode failures via `OllamaError::Decode` with a truncated line preview (not HTTP 500). Never rewrites `AiConfig::url`. |
| `src/ai/endpoints/openai.rs` | Direct blocking OpenAI-compatible `/chat/completions` client. Streams SSE `data:` via a single `consume_sse_reader()` (including when `Content-Type` omits `text/event-stream`, peeking only the first non-empty line), falls back to plain JSON, detects JSON `null` rate limits, retries once without `temperature` in place (zero clones), and lists models via `GET {base}/models`. |
| `src/ai/tools/mod.rs` | Unified `ToolSpec` registry with `ToolScope` (`MainOnly`, `SubagentOnly`, `Both`) combining document tools (`list_paras`, `grep_para`), workspace tools (`read_file`, `list_dir`), persistent memory (`memory`), prompt-only skills (`grammar`), and multi-agent tools (`fork_subagents`, `report_status`). Provides `all_tools()`, `chip_tools()`, `find_tool()`, `push_unavailable_tools()`, `tool_schemas_for()`, and `tool_guidelines_for()`. |
| `src/ai/tools/memory.rs` | `MainOnly` persistent project memory tool (`MEMORY_TOOL`) backed privately by `<workspace>/.ccslips/AGENT_MEMORY.md` (path hidden from tool schema/guidelines/outputs/errors). Supports `read`, `append`, `write`, and `clear` with atomic temp-file rename, symlink escape checks, `memory_max_bytes` enforcement, read-before-`write`/`clear` guard on non-empty memory, and consecutive unchanged-read dedup. |
| `src/ai/tools/read_file.rs` | Workspace-scoped read-only file reader (`READ_FILE_TOOL`, `Both`). Accepts relative or in-workspace absolute paths, blocks traversal/symlink escapes and ignored/dot paths, prefers live Central/General Editor snapshots, streams disk reads via `BufReader` (rejecting binary/non-UTF-8 files), preserves `%` comments, numbers lines, and enforces `read_file_max_lines` / `read_file_max_bytes`. |
| `src/ai/tools/list_dir.rs` | Workspace-scoped read-only directory lister (`LIST_DIR_TOOL`, `Both`). Lists non-ignored dirs (`/`) and files (sizes via `monitor::format_bytes`) at optional `path` (default `"."`) and bounded `depth` (`1..=3`), enforces `list_dir_max_entries`, and guards against symlink escapes/cycles. |
| `src/ai/tools/fork_subagents.rs` | `MainOnly` fork-join orchestration tool validating `1..=max_subagents`, unique names, intersecting optional `tools[]` with `SubagentOnly \| Both`, and auto-granting `report_status`. |
| `src/ai/tools/report_status.rs` | `SubagentOnly` progress tool publishing short live status strings displayed in the parent card's inline Subagents panel. |
| `src/ai/tools/list_paras.rs` | Executable global paragraph indexer (`LIST_PARAS_TOOL`). Scans the active snapshot top-to-bottom and returns `[P1] (Section, Lstart-Lend) [SELECTED|CURSOR]` lines plus 120-char UI hover previews. |
| `src/ai/tools/grep_para.rs` | Executable ID-based paragraph extractor (`GREP_PARA_TOOL`). Fetches full comment-stripped `[Paragraph P#]` blocks for IDs picked from `list_paras`, joining across full-line `%` comments. |
| `src/ai/tools/session_summary.rs` | `MainOnly` executable skill/tool (`SUMMARIZE_SESSION_TOOL`, `summarize_session`) that generates a 1–2 word `title` and concise one-sentence `description` abstract. Exposes `run_session_summary_request()` (used by the Session Ledger `Summarize` button on a background thread with `Think: Off`, `tools: None`, `RetryPolicy`, typed `OllamaError::Cancelled`, single-pass input cap, and `build_filtered_context` over `uncompressed_messages()` + `compressed_summary`), `parse_summary_output()` (JSON/fenced JSON/balanced-brace scan/line fallback), and `execute_summarize_session_args()` for chat tool calls. |
| `src/ai/tools/grammar.rs` | Prompt-only skill tool (`GRAMMAR_TOOL`, `has_executor: false`, `stateless_by_default: true`). Skips code execution and attaches its `followup_prompt` for the next inference turn (works for both `Ctrl+I`/chip and LLM tool-calling). |
| `src/ai/pmm/memory.rs` | Session-scoped `ConversationMemory` (PMM) bounded by `max_messages` and `max_chars`, with non-destructive compression checkpoint (`compressed_summary`, `compressed_count`, `compression_strategy`), `effective_history()`, `estimate_tokens()`, `ContextUsageBreakdown`, and `approx_bytes()`. |
| `src/ai/pmm/compress.rs` | Hybrid two-stage PMM context compression: Stage 1 deterministically strips repeated system/tool boilerplate, framing tags, verbose `[Tool Output]` dumps, and long selection fences while keeping file/LaTeX anchors and building an extractive fallback digest; Stage 2 summarizes the filtered input with `Think: Off` and `tools: None`. |
| `src/ai/sessions.rs` | Multi-session management over `.ccslips/ccslips.db` (`ai_sessions` table with unique partial index `WHERE is_active = 1`). Fresh workspaces open on `"main"` (`"Main"`). Uses SHA-256 `s_<32-hex>` IDs (nanosecond epoch + PID + atomic counter + OS `RandomState` entropy), UTC fixed-precision RFC 3339 timestamps, lazy DB guards deferring DB creation until the first message is saved, `skip_if_empty = true` preservation on switch/fork/exit (so `Clear Chat Only` keeps saved DB rows and stats), read-only zero-DDL listing/counting, and cached schema SQL. Tracks PMM message + summary tokens only (invariant across open/closed editor and workspace states), restores the active session on restart, guards switches/forks while streaming, compressing, or queued, forks history + PMM summary + hardlink copy-on-write subagent notes (`fs::hard_link` with `fs::copy` fallback and partial-dir rollback), recreates `"main"` when deleting the last session, and atomically exports `.ccslips/sessions/<session-id>/export.md` without creating an unused `subagents/` dir. |
| `src/ai/pmm/db.rs` | Session-scoped SQLite persistence (`.ccslips/ccslips.db`, `pmm_messages` + `pmm_compression` keyed by `session_id`; clean schema with no legacy migration). Exposes `save_pmm_in_tx`, `fork_pmm_in_tx`, `has_pmm_rows_in_tx`, read-only zero-DDL `load_pmm_for_session`, single-connection `load_session_export_data` and `load_session_summary_data` (skipping `compressed_count` leading rows), tail-only `load_session_preview_messages` (trimming spaces, tabs, and CR/LF), and `clear_pmm_for_session` wired strictly to the active session's `Clear` menu. |
| `src/ai/pmm/prompts.rs` | Composable prompt builders: `generic_base_prompt()`, `plan_phase_prompt()`, `join_phase_prompt()`, `subagent_system_prompt()`, `build_user_prompt()`, `final_turn_nudge()`, and `compression_system_prompt()`. |
| `src/ai/pmm/context.rs` | `AgentContext` framing prior PMM history with `[Conversation History]` and `[Current Request]`, protecting `system` (index `0`) and `current_user_idx` in `trim_to_budget()`, supporting in-place `set_system_prompt()` for `Plan` -> `Join`, deduplicating `grep_para` IDs, `read_file` `(path, start_line, effective_end)` ranges, and `list_dir` `(path, depth)` calls, and combining tool output + `[Next Step Guideline]` into `role: "tool"` (OpenAI) or one `assistant` message (Ollama). |

## Prompt Routing & PMM Memory Boundary

| Entry Point | System Prompt | PMM History | Default Behavior |
| --- | --- | --- | --- |
| **General Chat** (no selection) | Agentic + Workflow Rules + Tool Guidelines | Included | Stateful; appended to PMM on `Done`. |
| **Contextual Chat** (selection + message) | Agentic + Workflow Rules + Tool Guidelines | Included | Stateful; doc, workspace, `memory`, and `fork_subagents` tools enabled; appended to PMM on `Done`. |
| **Prompt-only Tool** (`Ctrl+I` or `Grammar` chip) | Agentic + Workflow Rules + Tool Guidelines | Bypassed (`&[]`) | Stateless by default (`Stateless` pill + manual `+ Add to Memory` button). |
| **In-Place Rerun** (`Rerun`) | Current `AiConfig` | Prior turns before target index | Replaces old card in-place and calls `rebuild_memory()`. |

## Persistent Project Memory (`memory` Tool / `.ccslips/AGENT_MEMORY.md`)

`memory` (`src/ai/tools/memory.rs`) is an **explicit tool-call only**, `MainOnly` tool backed privately by `<workspace>/.ccslips/AGENT_MEMORY.md`. Its contents are never auto-injected into `messages[0]`, and its backing path and filename are never exposed to the model.

```text
+------------------------------------------------------------------------------+
|  UI Thread (ai_chat/mod.rs / toolbar.rs)                                     |
|  ai_workspace_context() -> WorkspaceContext { root, open_buffers }           |
+------------------------------------+-----------------------------------------+
                                     |
                                     v
+------------------------------------------------------------------------------+
|  Main Agent — Plan Phase (src/ai/agent.rs: run_agent_request)                |
|  SharedWorkspace::new(ws_ctx)  -->  canon_root = canonicalize(root)          |
|  has_workspace = canon_root.is_some()                                        |
|                                                                              |
|  push_unavailable_tools(&mut excl, has_doc, has_workspace)                   |
|    - !has_workspace  --> excludes "read_file", "list_dir", "memory"          |
|    - !has_doc        --> excludes "list_paras", "grep_para", "grammar"       |
|                                                                              |
|  AgentContext::messages:                                                     |
|    [0] system : plan_phase_prompt(...) = base + PLAN_PHASE_WORKFLOW          |
|                 + tool_guidelines_for(Main, None, &excl)                     |
|                   (usage guideline ONLY — no path, no file contents)         |
|    [1] system : [Conversation History ...]     (if PMM non-empty)            |
|    [..]       : prior PMM turns (effective_history())                        |
|    [k] user   : [Current Request] + user prompt                              |
+------------------------------------+-----------------------------------------+
                                     |
                    tool_call: memory({ action, content? })
                                     v
+------------------------------------------------------------------------------+
|  Dispatch Guard (src/ai/agent.rs: execute_common_tool)                       |
|    Main     --> ALLOWED                                                      |
|    Subagent --> REJECTED ("restricted to MainOnly scope")                    |
+------------------------------------+-----------------------------------------+
                                     |
                                     v
+------------------------------------------------------------------------------+
|  Private Storage Layer (src/ai/tools/memory.rs)                              |
|    resolve_memory_storage(canon_root): symlink_metadata + canonicalize       |
|      - rejects symlink escapes / non-dir / non-file with generic messages    |
|                                                                              |
|    AgentContext per-run state machine:                                       |
|      memory_read (false) / memory_read_unchanged (false)                     |
|      read   -> dedups repeat unchanged reads; UTF-8 safe clip if > cap       |
|                sets: memory_read=true, memory_read_unchanged=true            |
|      append -> joins existing + "\n\n" + content; checks <= memory_max_bytes |
|                atomic write (tmp -> flush -> rename)                         |
|                keeps memory_read as-is, sets memory_read_unchanged=false     |
|      write  -> refuses if non-empty exists && !memory_read                   |
|                checks <= memory_max_bytes; atomic write                      |
|                sets: memory_read=true, memory_read_unchanged=false           |
|      clear  -> refuses if non-empty exists && !memory_read                   |
|                removes file if present                                       |
|                sets: memory_read=true, memory_read_unchanged=false           |
|                                                                              |
|    Disk: <canon_root>/.ccslips/AGENT_MEMORY.md                               |
|    (also blocked from read_file / list_dir because .ccslips is ignored)      |
+------------------------------------+-----------------------------------------+
                                     |
                                     v
+------------------------------------------------------------------------------+
|  Next Turn (AgentContext::push_tool_result_deferred)                         |
|    OpenAI /chat/completions : role="tool", tool_call_id="call_{turn}_{i}"    |
|    Ollama /api/chat         : role="assistant"                               |
|    Payload: [Tool Output: memory] + [Project Memory ...] + [Next Step ...]   |
+------------------------------------+-----------------------------------------+
                                     |
          If Main calls fork_subagents(...)
                                     v
+------------------------------------------------------------------------------+
|  Sub-Agents (src/ai/subagent.rs)        |  Join Phase (main agent)           |
|  - `memory` excluded (`MainOnly`)       |  - messages[0] swapped to          |
|  - Main copies needed notes into each   |    join_phase_prompt(...)          |
|    worker's `task_prompt`               |  - `fork_subagents` dropped        |
|  - Cannot access AGENT_MEMORY.md        |  - `memory` stays available        |
+-----------------------------------------+------------------------------------+
```

- **Prompt & Schema Privacy:** `memory` exposes only `action` (`"read" | "append" | "write" | "clear"`) and optional `content` (no `path` field). Its `description`, `guideline`, `followup_prompt`, outputs, and error messages omit `.ccslips` and `AGENT_MEMORY.md`, referring only to persistent project memory. `read_file` and `list_dir` independently block `.ccslips/`.
- **Per-Run Lifecycle & Safety:**
  - `messages[0]` carries `memory`'s usage guideline only when `has_workspace == true` (0 bytes of saved notes are preloaded); `memory` remains available during `Join` phase after `fork_subagents` completes.
  - Non-empty existing memory cannot be overwritten (`write`) or deleted (`clear`) until `memory(action="read")` succeeds in the same run. Calling `append` alone does not satisfy the read guard because earlier unseen lines were not loaded.
  - Consecutive `read` calls with no intervening mutation return `"(already read above; unchanged)"`; any `append`, `write`, or `clear` clears `memory_read_unchanged`.
  - Writes create `<canon_root>/.ccslips/` if absent, re-verify `canonicalize(dir).starts_with(canon_root)`, flush to `.memory_tmp_<pid>_<nonce>`, and commit via `fs::rename()` (removing the temp file on failure). Externally edited files exceeding `ai.memory_max_bytes` are clipped safely on a UTF-8 boundary via `read_file::truncate_utf8_bytes()`.

| Aspect | `memory` tool (`.ccslips/AGENT_MEMORY.md`) | PMM (`ConversationMemory` / `.ccslips/ccslips.db`) |
| --- | --- | --- |
| **Control** | Main agent explicitly via tool calls (human-editable file) | App automatically (chat history + hybrid compression) |
| **Sent every request?** | No — only when `memory(action="read")` is called | Yes — `effective_history()` on stateful Chat turns |
| **Storage location** | `<workspace>/.ccslips/AGENT_MEMORY.md` (per workspace) | App's `.ccslips/ccslips.db` (`pmm_messages` + `pmm_compression`) |
| **Affected by Chat `Clear`?** | No — survives `Clear Chat Only`, `Clear DB Only`, and `Clear All` | Yes |
| **Sub-agent access** | None (`MainOnly`; main copies notes into `task_prompt`) | None |
| **Size bound** | `ai.memory_max_bytes` (default `16384` bytes) | `pmm_max_messages` / `pmm_max_chars` + 80% auto-compress |

## UI Components & Rendering

- **Chat Panel (`src/ui/panels/tabs/ai_chat/{mod,cards}.rs`):**
  - **Bottom Composer & Two-Line Controls Bar:** Auto-attached dismissible selection pill (`L#–L#`), quick `chip_tools()` buttons (`Grammar`, `Compress`), multi-line input (`Enter` sends, `Shift+Enter` newline). Directly below sits the two-line controls bar (endpoint format selector `Ollama`/`OpenAI` with comparison tooltip | model dropdown | refresh/spinner | `Think:`, and `PMM: N · X%` | `Clear` | `Tools` | `Memory`) with a right-aligned `Send` button. Clicking `Memory` (enabled when `.ccslips/AGENT_MEMORY.md` exists and is non-empty; metadata cached with a 2 s TTL and invalidated immediately on `memory` tool steps) opens `.ccslips/AGENT_MEMORY.md` in the General Panel Markdown preview tab (with its `Edit` button).
  - **Chat Bubbles:** Right-aligned `You` bubble (single timestamp + Selection box containing `Jump` and quoted preview) and left-aligned `Assistant (<model>)` card (header with status + live `Retrying (1/3) in 42s...` pill when backing off + `Stateless` / `+ Add to Memory`, fixed 5-line expandable live `Thinking` box with `T<n> Step <k>  ~X token · Z.Z s` placed at its chronological turn position while keeping all non-thinking outputs visible, inline collapsible `Subagents` panel with vector-painted status circles and folded `Raw Messages` inspection, inline retry countdown box with error reason while waiting, grouped step outputs separated by thin dividers and `Step N` pills).
  - **Single-Line Summary Bar:** `Turns:X Steps:Y | Token In:A Out:B | Z.Z s` (summing main + sub-agent tokens while keeping parent `eval_tokens_per_sec()` accurate).
  - **Collapsible `Steps & Debug Details`:** Opens with a structured two-column run metadata card (`Endpoint` with `Ollama`/`OpenAI` badge and single-line truncated URL with hover preview & click-to-copy, `Mode` pills for `Think`, `PMM`/`Stateless`, and `Stop` reason, `Config` with `temp`/`max_out`/`ctx`/`turns`, `Timing` with `total`/`load`/`eval` and `token/s` throughput, and `Tokens` `in`/`out`/`total`), remaining visible even when no reasoning/tool steps were recorded. Below it, per-step cards are numbered per turn (`T1 Step 1`, `T1 Step 2`, `T2 Step 1`) with `In: X, Out: Y Token` and plain-English badges (`Reasoning`, `Tool`, `Error`) + hover tooltips. Each step's `Context / Details` text is **folded by default** (auto-open only on `Error`).
  - **Footer Actions:** `Rerun` and `Copy` / `Copy Improved`.
  - **Smart Grammar Diff Target:** Strips any single outer ```` ```latex ... ``` ```` code fence around `Improved Text:` (also instructed in `grammar`'s `followup_prompt`), collects `Selection` plus any `[Paragraph P#]` blocks from `grep_para` steps, selects the closest match via word-set Jaccard overlap (`>= 0.15`), labels the heading `Improved Text (Diff vs <source>):`, and falls back to plain Markdown if no candidate matches. Word diffs anchor unchanged lines via `compute_diff_hunks()` first and fall back to pairwise line word-diffing on oversized hunks so long paragraphs stay granular.
- **Shared Markdown & Math Renderer (`src/ui/markdown.rs`, `src/ui/math.rs`):** Renders headings (`#`–`######`), fenced code blocks, nested blockquotes, unordered/ordered/task lists (`[ ]`/`[x]`), horizontal rules, GFM pipe tables (with `<br>` lists), inline/display LaTeX math (`$...$`, `$$...$$`, `\[...\]` via 2D math box layout in `math.rs`), and inline `**bold**`, `*italic*`, `` `code` ``, and `~~strikethrough~~` spans across all assistant outputs and `Errors Found:` blocks.
- **Context & Compression Window (`src/ui/windows/context.rs`):** Opened by clicking the `PMM: N · X%` pill in the AI Chat controls bar (warning-colored at `>= 80%`). Displays a painted 2D token-usage cell grid, per-category estimated token breakdown (`User messages`, `Assistant responses`, `Compressed summary`, `Tool calls & outputs`, `System prompt`, `System tools`, `Free space`), strategy badge (`Hybrid LLM` / `Extractive` / `Uncompressed`), `Compress Now` / `Reset Compression` controls, and a collapsible summary preview. Auto-triggers after a completed turn when usage reaches `80%` of `num_ctx`.
- **Session Ledger Window (`src/ui/windows/sessions.rs`):** Toggled from the top-right **`Sessions`** button beside `Perf` on `RightTab::Chat` only (other right tabs keep the tab flourish). Uses the shared `floating_window` title bar and `with_window_backdrop` modal frame (`DecorSlot::Modal` + `modal_crest.png`), a split left pane (pinned `ACTIVE` card above a virtualized `ScrollArea::show_rows` `SESSIONS` list with no duplicate active row), `Arc`-cached live `LATEST CONTEXT PREVIEW` syncing from `ConversationMemory::content_generation()` (so compression does not bump `updated_at`), preview-matched bordered tag chips, a right dossier inspector without a top-right `ACTIVE` badge, and bottom-pinned unboxed actions (`Switch`/`Active`, `Fork`, `Summarize`/`Wait…`, `Pin`/`Unpin`, `Export MD`, 1-click inline `Confirm`/`Cancel` delete). `Summarize` runs `summarize_session` in the background (with off-UI-thread DB loading for inactive sessions, typed `cancelled` handling, and request-ID / manual-edit conflict guards) to populate a 1–2 word title and short abstract; the main agent can also invoke `summarize_session` directly via tool calling (using `AgentRequest::session_id` even when no workspace is set). Lists sessions with allocation-free search filtering (`title`, `description`, `#tag`), inline editing for `title`/`description`/`tags` (flushed on close, actions, and exit), relative age (`Just now`, `12m ago`, `2h ago`, `3d ago`), spelled-out `token` counts (PMM messages + compressed summary only, invariant across open/closed editor and workspace states), message counts, zero-alloc subagent note counts (4 decorated value-only stat tiles in both themes), and scrollable latest context preview (up to 6 recent multi-line messages up to 600 chars each, cached once per inactive session switch) while omitting model and workspace/DB paths.
- **Tools Inspector Window (`src/ui/windows/tools.rs`):** Movable floating window (reusing `floating_window`) opened from the `Tools` button, listing every registered `ToolSpec`, type (`Executable` / `Prompt-only`), `ToolScope` (`MainOnly`/`SubagentOnly`/`Both`), optional `Stateless` badge, compact guideline, follow-up system prompt, JSON schema, and compiled Main Plan Phase guidelines block.

## Configuration (`AiConfig` in `src/config.rs`)

| Field | Default | Purpose |
| --- | --- | --- |
| `api_format` | `"ollama"` | Wire protocol: `"ollama"` (`/api/chat` NDJSON, `/api/tags`) or `"openai"` (`/chat/completions` SSE/JSON, `/models`). |
| `url` | `"http://localhost:11434/api/chat"` | Exact generative chat endpoint URL (never rewritten). |
| `api_key` | `None` | Optional Bearer token (`Authorization: Bearer <key>`); falls back to `OLLAMA_API_KEY` (`ollama`) or `OPENAI_API_KEY`/`LLM_API_KEY` (`openai`). Never logged. |
| `model` | `"gemma4:e2b"` | Model identifier sent to the active endpoint. |
| `system_prompt` | Agentic LaTeX assistant prompt | Base system prompt combined with Workflow Rules and tool guidelines. |
| `think` | `false` | Enables reasoning mode (`OllamaChatBody::think` for Ollama; `reasoning_effort` for OpenAI when effort is `low`/`medium`/`high`). |
| `think_effort` | `"off"` | `"off" | "auto" | "low" | "medium" | "high"`. |
| `max_turns` | `10` | Maximum model turns per run when a file is open or a workspace directory is set (tools disabled on final turn; extends to `turn_num + post_join_min_turns` after `fork_subagents`). |
| `num_ctx` | `32768` | Context window size (Ollama `options.num_ctx`, `AgentContext` budget, and 80% auto-compression threshold). |
| `max_tokens` | `16384` | Maximum output tokens per turn (Ollama `options.num_predict`, OpenAI top-level `max_tokens`). |
| `temperature` | `Some(0.2)` | Sampling temperature (Ollama `options.temperature`, OpenAI top-level `temperature`). |
| `timeout_secs` | `300` | HTTP request timeout for `reqwest::blocking::Client`. |
| `retry_max_attempts` | `3` | Maximum attempts per reasoning step on retryable failures (`429`, `5xx`, `408`/`529`, transport errors, JSON `null`). |
| `retry_wait_secs` | `60` | Default retry wait time in seconds when the response does not specify `Retry-After` or a body delay hint (shared across concurrent sub-agents via `EndpointCooldown`). |
| `max_subagents` | `6` | Maximum sub-agents permitted in one `fork_subagents` call. |
| `max_concurrent_subagents` | `3` | Maximum sub-agents executing HTTP requests concurrently inside `std::thread::scope`. |
| `subagent_max_turns` | `8` | Maximum inference turns allowed per sub-agent run. |
| `post_join_min_turns` | `2` | Minimum main-agent turns guaranteed after `fork_subagents` joins for synthesis/follow-up tools. |
| `pmm_max_messages` | `24` | Maximum retained messages in session `ConversationMemory`. |
| `pmm_max_chars` | `32768` | Maximum retained characters in session `ConversationMemory`. |
| `read_file_max_lines` | `400` | Maximum numbered lines returned per `read_file` call. |
| `read_file_max_bytes` | `24576` | Maximum UTF-8 bytes returned per `read_file` call. |
| `list_dir_max_entries` | `200` | Maximum entries returned per `list_dir` call (depth `1..=3`). |
| `memory_max_bytes` | `16384` | Maximum UTF-8 bytes allowed in `.ccslips/AGENT_MEMORY.md` (`MainOnly` `memory` tool; path hidden from the agent). |

## Pane Routing & Metadata Lifecycle

- **Focused Editor Pane (`FocusedEditor`):** `GeneralPanelState::focused_editor` (`Central` | `General`) in `src/ui/panels/general.rs` tracks the last focused, clicked, or dragged editor pane. `focused_editor_refs()` / `focused_editor_mut()` in `src/ui/panels/tabs/ai_chat/mod.rs` resolves `General` + `active_editor_tab_idx()` to that tab's `DocumentPane`, falling back to Central whenever the PDF or Markdown tab is active.
  - Selections, `document_context`, cursor-paragraph fallback (`Grammar` without selection), toolbar `Grammar Check (Ctrl+I)`, quick-tool `can_run`, and `Rerun` all read from the focused editor pane.
  - Card `Jump` (`actions.trigger_jump`) matches `SelectionContext::file_path` against open General Editor tabs and Central, preferring the focused pane if the same file is open in split view.
- **Input Metadata:**
  - `SelectionContext` (`src/ai/mod.rs`): `file_path`, `start_idx`, `end_idx`, `start_line`, `end_line`, and `text`. Stored on `ChatEntry::selection` for display (`line_label()`) and `Jump`. Note: it does not record the originating pane (`Central` vs `General`).
  - `document_context` (`AgentRequest` in `src/ai/agent.rs`): Ephemeral `(snapshot, start_idx, end_idx, is_selection)` tuple (`true` → `[SELECTED]`, `false` → `[CURSOR]`). Not persisted on `ChatEntry`; `Rerun` rebuilds it from the currently focused pane.
- **Output & Telemetry Metadata (`ChatEntry` in `src/ai/chat.rs`):**
  - Replay/routing: `job_id`, `user_message`, `action_label`, `tool_name`, `selection`, `memory_user_prompt`, `in_memory`, `status`, `timestamp`.
  - Outputs & trace: `turns: Vec<TurnOutput>` (`turn`, `thinking`, `content`), `response_text`, `steps: Vec<AgentStep>` (`turn`, `kind`, `summary`, `detail`, `previews`, `duration_ms`, `prompt_tokens`, `completion_tokens`), and `usage: TokenUsage` (`prompt_tokens`, `completion_tokens`, `total_duration_ms`, `load_duration_ms`, `eval_duration_ms`, `turns_used`, `model`, `endpoint`).
- **Persistence & Known Gaps:**
  - Active session metadata (`ai_sessions`), `ConversationMemory` (`pmm_messages`), and compression checkpoints (`pmm_compression`) are keyed by `session_id` in `.ccslips/ccslips.db` (no legacy migration), persisted on session switch and normal app exit when non-empty (deferring DB creation until the first message is saved, and preserving saved rows with `skip_if_empty = true` after `Clear Chat Only`), and restored to the `is_active = 1` session on startup. Session-scoped subagent notes live under `.ccslips/sessions/<session-id>/` (`META_AGENT_NOTE.md`, `export.md`, `subagents/*_NOTE.md`), using POSIX hardlink copy-on-write on `Fork` with `atomic_write_file` breaking hardlinks cleanly on edits. `Clear` and exit pruning scope strictly to the active session. Rich card metadata (`SelectionContext`, `TokenUsage`, `AgentStep`, `SubagentState`, `active_retry`, and open General Panel tabs) remains **session-only (in-memory)**. Runtime UI fields persisted in JSON config are `left_panel_width`, `right_panel_width`, `general_panel_width`, `show_left_panel`, `show_right_panel`, `show_general_panel`, `zoom_factor`, `dark_mode`, and `editor.last_opened_file`.
  - Both Central (`write_current_file_unchecked`) and General Editor (`save_general_editor_at`) saves go through `finish_file_save` in `src/fileops/mod.rs`, keeping `OpenFileSyncState` snapshots synchronized across all split-view panes sharing a `SharedBuffer`.

## Memory Monitor (`src/monitor.rs`)

`AiChatResource` reports `ChatState::entries.len()`, PMM message count, loaded model count, and heap footprint via `ChatState::approx_bytes()` (covering entries, `TurnOutput` buffers, `SubagentState` + `raw_messages`, `active_retry`, `AgentStep` traces, `ConversationMemory`, composer input, `models_error`, `compression_error`, `memory_file_cache`, and cached model names). Cleanup calls `ChatState::clear_all()` (and UI clear actions remove temporary `ai_subagent_expanded` / `ai_live_think_expanded` flags from `egui::Context`). Read-only `SessionsResource` (sampled at 1 Hz in `src/ui/panels/right.rs` using `egui::Context` temp storage and pre-formatted `Arc<str>` detail) reports total DB session count, `.ccslips/ccslips.db` byte size, note link count, unique vs. shared files (in-tree `(dev, ino)` multiplicity `> 1` on Unix), logical bytes, and copy-on-write bytes saved.

## Memory & Stream Bounds

- **Visible History vs. Sub-Agent Inspection:** `ChatState::entries` retains all visible chat turns; finished `SubagentState::raw_messages` are capped in memory via `cap_raw_messages()` (`src/ai/subagent.rs`) at 8 KiB per `content`/`thinking` field (UTF-8-safe truncation with byte-count notice) and 64 KiB total per sub-agent (replacing oldest non-system bodies when over budget).
- **Endpoint & Tool Limits:** Streaming HTTP/SSE readers in `src/ai/endpoints/mod.rs` enforce `read_line_bounded()` (`MAX_STREAM_LINE_BYTES` = 4 MiB) and `read_to_string_bounded()` (`MAX_HTTP_BODY_BYTES` = 2 MiB; error snippets capped at 512 KiB). `grep_para` caps parsed ID lists at `MAX_GREP_PARA_IDS` = 32 (`src/ai/tools/grep_para.rs`).
