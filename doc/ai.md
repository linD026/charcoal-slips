# AI Index Agent Subsystem (`src/ai/`)

`src/ai/` implements a lightweight, restricted multi-turn agent for grammar, transition, and reasoning checks in `RightTab::Index`. It runs on a background thread using `reqwest::blocking` and streams live `AiEvent` updates back to the UI thread without blocking `egui`.

## End-to-End Execution Flow

```mermaid
flowchart LR
    UI["Toolbar / Ctrl+I\n(src/ui/toolbar.rs)"] -->|"snapshot + selection"| Spawn["trigger_ai_indexing\n(src/ai/mod.rs)"]
    Spawn -->|"AiEvent::Started"| App["CCslipsApp::update\n(src/main.rs)"]
    Spawn -->|"std::thread::spawn"| Agent["run_index_agent\n(src/ai/agent.rs)"]
    Agent --> PMM["prompts.rs & context.rs\n(src/ai/pmm/)"]
    Agent <-->|"OllamaRequest / Response"| Ollama["OllamaClient::chat\n(src/ai/providers/ollama.rs)"]
    Agent <-->|"grep_para(prev|next|both)"| Tool["grep_para\n(src/ai/tools/grep_para.rs)"]
    Agent -->|"AiEvent::Step / Finished\n+ request_repaint()"| App
    App --> IndexUI["RightTab::Index\n(src/ui/panels/tabs/ai_index.rs)"]
```

## Module Layout

| File | Responsibility |
| --- | --- |
| `src/ai/mod.rs` | Public `IndexEntry`, `IndexStatus` (`Running`/`Done`/`Failed`), `AgentStep`, `AgentStepKind`, `TokenUsage`, `AiEvent`, atomic `NEXT_JOB_ID`, and `trigger_ai_indexing(...)`. |
| `src/ai/agent.rs` | Bounded `max_turns` loop calling `OllamaClient::chat`, restricting tool dispatch strictly to `grep_para`, disabling `tools` on the final turn, appending `final_turn_nudge()` when `turn_idx > 0`, and emitting live `AiEvent` updates with `egui_ctx.request_repaint()`. |
| `src/ai/providers/ollama.rs` | Direct blocking Ollama `/api/chat` client modeled on Sashiko's `./ollama.rs` (`OllamaRequest`, `OllamaMessage`, `OllamaToolCall`, `OllamaOptions`, `OllamaResponse`, `OllamaError`). Sends directly to `config.ai.url` verbatim with no legacy URL rewriting and no abstract `AiProvider` trait layer. |
| `src/ai/tools/grep_para.rs` | Read-only adjacent paragraph extractor (`prev` / `next` / `both`) operating strictly on the in-memory editor snapshot, plus `grep_para_tool_schema()`. |
| `src/ai/pmm/prompts.rs` | System prompt builder combining `config.ai.system_prompt` with `grep_para` rules and structured output instructions (`Errors found:` + `Improved Text:`), user prompt wrapper, and final-turn nudge. |
| `src/ai/pmm/context.rs` | `AgentContext` owning `Vec<OllamaMessage>`, char budget trimming (`max_ctx * 3`, min `1024`/`4096` preserving anchors at indices `0` and `1`), and `fetched_prev` / `fetched_next` deduplication. |

## Provider Contract (`src/ai/providers/ollama.rs`)

- **Request:** `OllamaRequest { model, messages, stream: false, format, tools, options: OllamaOptions { temperature, num_ctx, num_predict }, think }`.
- **Response:** Decodes `message: OllamaMessage { role, content, thinking, tool_calls }` plus `prompt_eval_count`, `eval_count`, `total_duration`, `load_duration`, and `eval_duration` (nanoseconds converted to `ms` in `agent.rs`).
- **Errors:** Explicit variants for `400`, `404`, `429`, `500`, `502`, transport timeout/connection errors, and generic API status errors.
- **Tool Replies:** `AgentContext::push_tool_result` sends tool outputs back with role `"assistant"` to match Ollama compatibility (following `./ollama.rs`).

## `grep_para` Boundary & Comment Rules (`src/ai/tools/grep_para.rs`)

- **Comment Stripping:** Removes full-line `% ...` comments and unescaped inline trailing `% ...` comments by reusing `autocomplete::latex_index::is_escaped_byte`.
- **Paragraph Boundaries:** Expands the selected span to its enclosing paragraph and walks outward for `prev`/`next`, stopping at blank lines (after stripping comments) and structural LaTeX commands (`\part`, `\chapter`, `\section`, `\subsection`, `\subsubsection`, `\paragraph`, `\subparagraph`, `\begin{...}`, `\end{...}`, including starred variants).
- **Bounds:** Each returned paragraph is capped at `2400` characters (`MAX_PARAGRAPH_CHARS`).
- **Safety:** Pure in-memory function—no disk, subprocess, or network access. Any unknown tool call from the model is rejected with an error string returned to the agent.

## Configuration (`AiConfig` in `src/config.rs`)

All new agent fields use `#[serde(default)]` for backward-compatible deserialization:

| Field | Default | Purpose |
| --- | --- | --- |
| `url` | `"http://localhost:11434/api/chat"` | Exact generative chat endpoint URL (never rewritten). |
| `model` | `"gemma4:e2b"` | Ollama model identifier. |
| `system_prompt` | Editorial grammar/transition prompt | Base system prompt combined with `grep_para` instructions. |
| `think` | `false` | Passed through as `OllamaRequest::think`. |
| `max_turns` | `3` | Maximum model turns per indexing run (tools disabled on final turn). |
| `num_ctx` | `16384` | Passed to `options.num_ctx` and used to size `AgentContext`. |
| `max_tokens` | `2048` | Passed to `options.num_predict`. |
| `temperature` | `Some(0.2)` | Passed to `options.temperature`. |
| `timeout_secs` | `300` | HTTP request timeout for `reqwest::blocking::Client`. |

## Live Events, UI & Memory Monitor

- **Event Stream:** `AiEvent::Started(IndexEntry)` pushes the card immediately with `IndexStatus::Running`; `AiEvent::Step { job_id, step, usage }` appends `Reasoning` (`THINK`), `ToolCall` (`TOOL`), `ToolResult` (`RESULT`), `Response` (`FINAL`), or `Error` (`ERR`) steps live; `AiEvent::Finished` sets `Done` or `Failed` and stores `ai_summary` and final `TokenUsage`.
- **UI (`src/ui/panels/tabs/ai_index.rs`):** Renders cards newest-first with status spinner, compact telemetry (`turns`, `in`/`out` tokens, `ms`, `ctx`), collapsible `Steps & Debug Details` (auto-open while running or failed, displaying `model`, `endpoint`, `load`/`eval` ms, and each step's payload), and inline word diffs via `src/text_diff.rs::build_diff_layout_job`.
- **Monitor (`src/monitor.rs`):** `AiIndexResource` accounts for `IndexEntry`, `file_path`, `selected_text`, `ai_summary`, `usage.model`, `usage.endpoint`, and every `AgentStep`'s `summary`/`detail` bytes.
