# Subsystem Rules: AI Chat, Unified Tools & Agent (`src/ai/`)

Agents modifying `src/ai/`, `src/ui/panels/tabs/ai_chat/`, `src/ui/windows/context.rs`, `src/ui/windows/tools.rs`, `src/ui/windows/settings.rs`, or `src/ui/markdown.rs` must follow these rules:

1. **Direct Endpoint & Simple Provider Layer:**
   - Treat `AiConfig::url` as the exact chat endpoint URL in `src/ai/endpoints/ollama.rs` and `src/ai/endpoints/openai.rs`. Do not add legacy `/api/generate` rewriting or abstract cross-provider trait normalization layers.
   - Select the client directly via `AiConfig::api_format` (`"ollama"` vs. `"openai"`); do not add host- or vendor-specific branches.
   - For model listing, derive `GET {origin}/api/tags` for Ollama (`origin_from_endpoint`) and sibling `GET {base}/models` for OpenAI-compatible endpoints (`models_url_from_endpoint`).
   - Report response JSON decode failures as `OllamaError::Decode` with a truncated snippet (never as `ServerError(500)`).
   - Keep `tool_call_id` / `role: "tool"` for OpenAI-compatible tool turns and never log API keys or `Authorization` headers.
2. **Strict PMM Memory Boundary & Explicit Context Framing:**
   - Only Chat requests (General Chat and Contextual Chat) read from or append to `ConversationMemory` (`src/ai/pmm/memory.rs`).
   - Persist `ConversationMemory` (and optional `pmm_compression` checkpoint) to `.ccslips/ccslips.db` (`src/ai/pmm/db.rs`) on app exit **only** when `!memory.is_empty()` (never wipe saved rows when closing with empty PMM).
   - Hybrid compression (`src/ai/pmm/compress.rs`) must never delete or mutate original `ChatState::entries` or `pmm_messages` rows; send `memory.effective_history()` to models while keeping raw history intact for UI and DB.
   - Prompt-only tools with `stateless_by_default == true` (e.g., `Ctrl+I` `grammar`) bypass PMM and expose a manual `+ Add to Memory` button on the completed card.
   - `rerun_entry` drops and replaces the target entry in-place in both `ChatState::entries` and `ConversationMemory` (via `rebuild_memory()`).
   - `AgentContext::with_history` must explicitly mark `[Conversation History]` and `[Current Request]` and protect both `system` (index `0`) and `current_user_idx` during `trim_to_budget()`.
   - Combine tool output and `[Next Step Guideline]` into one structured `assistant` message for native Ollama `/api/chat` (no synthetic `user` turn), or a `role: "tool"` message with matching `tool_call_id` for OpenAI-compatible `/chat/completions`.
3. **Unified Tools Registry (`src/ai/tools/`) & Role Scoping:**
   - Represent executable tools (`list_paras`, `grep_para`, `fork_subagents`, `report_status`, `has_executor: true`) and prompt-only skills (`grammar`, `has_executor: false`) as `ToolSpec` entries under `src/ai/tools/`.
   - Declare `scope: ToolScope` (`MainOnly`, `SubagentOnly`, `Both`) on every `ToolSpec` and filter schemas/guidelines via `tool_schemas_for()` / `tool_guidelines_for()`; enforce `scope` at dispatch time so sub-agents can never call `fork_subagents` and the main agent never calls `report_status`.
   - Always auto-grant `report_status` to sub-agents, intersect requested `tools[]` strictly with `SubagentOnly | Both`, and reject unknown tool calls.
4. **Global Paragraph Indexing (`list_paras` → `grep_para`) & Comment Rules:**
   - `list_paras` indexes the active in-memory snapshot top-to-bottom as `[P#] (Section, Lstart-Lend) [SELECTED|CURSOR]` via lazy `SharedDocIndex` (shared read-only across main and sub-agents) and populates `AgentStep::previews` (120-char hover tooltips in the debug UI).
   - Tools remain enabled whenever a file is open (passing the cursor span as `ParaFocus::Cursor` when no text is highlighted); omit tool guidelines from `plan_phase_prompt()` / `join_phase_prompt()` when no file is open.
   - `grep_para` fetches full text by `ids` (`["P4", "P5"]`) and formats `[Paragraph P#]` headers reused by `src/ai/response.rs`.
   - Both strip full-line and unescaped inline `%` comments (reusing `autocomplete::latex_index::is_escaped_byte`), join across full-line comments transparently, and stop at true blank lines and structural commands (`\section`, `\subsection`, `\begin{...}`, `\end{...}`, etc.).
5. **Multi-Agent Fork-Join, Bounded Streaming & UI Rendering:**
   - Multi-agent runs follow single-wave `Plan -> fork_subagents -> Sub-agents (parallel, stateless, partial join) -> Join -> Summary` with `AgentContext::set_system_prompt()` swapping `messages[0]` from `plan_phase_prompt()` to `join_phase_prompt()`, removing `fork_subagents`, and guaranteeing `post_join_max_turns` after join. Sub-agents never read or write PMM or `.ccslips/ccslips.db`; their `raw_messages` stay strictly in-card (`SubagentState`) for inspection.
   - Use `ActiveClient::chat_stream_with_retry()` (backed by `RetryPolicy` / `retry_with_policy()` and shared `EndpointCooldown` keyed by `(endpoint, model)` in `src/ai/endpoints/mod.rs`) so transient failures retry up to `ai.retry_max_attempts` (default `3`), honoring server-indicated delays (`Retry-After`, `Retry-After-Ms`, or body hints) and otherwise waiting `ai.retry_wait_secs` (default `60`s). Keep `ActiveClient` shared between `agent.rs` and `chat.rs`, emit `AiEvent::ResetTurn` with `RetryNotice` so partial output is cleared and the running card shows a live countdown (and step summary `retry X/Y`, rendering `T<n> Step <k> retry X/Y`).
   - Paint sub-agent status indicators as vector circles via `ui.painter()` (`circle_stroke` = wire circle for Running/Retrying; `circle_filled` = Done/Failed) to avoid missing-glyph squares like `●`.
   - Use `OllamaClient::chat_stream_attempt` (NDJSON `stream: true`) or `OpenAiClient::chat_stream_attempt` (SSE `data:` stream with plain JSON fallback) behind `ActiveClient`, and emit turn-tagged `AiEvent::Delta`, `AiEvent::ResetTurn`, `AiEvent::Step`, and `AiEvent::Finished` with `egui_ctx.request_repaint()`.
   - Store per-turn outputs in `ChatEntry::turns: Vec<TurnOutput>` and render them grouped inside one `Assistant (<model>)` card separated by dividers and `Step N` pills.
   - Keep turn timestamps on the `You` bubble, `Jump` inside the Selection box, `Stateless` + `+ Add to Memory` together in the Assistant header, and `Rerun` + `Copy` in the footer. Show only the active unlogged turn's live thinking in a fixed 5-line expandable box (`T<n> Step <k>  ~X token · Z.Z s`, click to expand/collapse) at its chronological turn position while keeping all non-thinking turn outputs visible.
   - Use `Turns:X Steps:Y | Token In:A Out:B | Z.Z s` in the summary bar, `Steps & Debug Details` (no count repeat) for the collapsible header, `T<n> Step <k>` per-turn step numbering, and `In: X, Out: Y Token` formatting.
   - Do not log `Response` as a debug step; combine tool call + output into one `AgentStepKind::Tool` step, keep `AgentStepKind` to `Reasoning` / `Tool` / `Error`, and keep per-step `Context / Details` folded by default (open only on errors).
   - Match `Improved Text:` diffs against all run candidates (`Selection` plus `[Paragraph P#]` blocks returned by `grep_para`) rather than blindly assuming the selection.
   - Render Markdown outputs via the shared `src/ui/markdown.rs` helper.
   - Respect `AiConfig::max_turns`, disable `tools` on the final turn, and serialize `ThinkMode` (`false` / `true` / `"low" | "medium" | "high"`) cleanly.
6. **Reference File & Monitor Accounting:**
   - Leave `./ollama.rs`, `./openai.rs`, `./openai_common.rs`, and `./openai_responses.rs` untouched as references.
   - Keep `AiChatResource` (`src/monitor.rs`) updated for any new heap-allocated fields on `ChatState`, `ChatEntry`, `SubagentState`, `TurnOutput`, or `ConversationMemory`.
