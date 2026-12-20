# Subsystem Rules: AI Chat, Unified Tools & Agent (`src/ai/`)

Agents modifying `src/ai/`, `src/ui/panels/tabs/ai_chat.rs`, or `src/ui/windows/tools.rs` must follow these rules:

1. **Direct Endpoint & Simple Provider Layer:**
   - Treat `AiConfig::url` as the exact chat endpoint URL in `src/ai/providers/ollama.rs`. Do not add legacy `/api/generate` rewriting or abstract cross-provider trait normalization layers.
   - Derive `GET {origin}/api/tags` using `origin_from_endpoint` for model listing (matching `scripts/test_remote.sh`).
2. **Strict PMM Memory Boundary:**
   - Only Chat requests (General Chat and Contextual Chat) read from or append to `ConversationMemory` (`src/ai/pmm/memory.rs`).
   - Prompt-only tools with `stateless_by_default == true` (e.g., `Ctrl+I` `grammar`) bypass PMM and expose a manual `+ Add to Memory` button on the completed card.
   - `rerun_entry` drops and replaces the target entry in-place in both `ChatState::entries` and `ConversationMemory` (via `rebuild_memory()`).
3. **Unified Tools Registry (`src/ai/tools/`):**
   - Represent both executable context tools (`grep_para`, `has_executor: true`) and prompt-only skills (`grammar`, `has_executor: false`) as `ToolSpec` entries under `src/ai/tools/`.
   - Each `ToolSpec` must define a compact `guideline` (embedded in `build_chat_system_prompt` via `tool_guidelines_block()`) and a `followup_prompt` (attached after tool output, or in place of execution when `!has_executor`).
   - Only permit registered tools; reject unknown tool calls.
4. **Exclude LaTeX Comments in `grep_para`:**
   - `grep_para` must operate on the in-memory snapshot, strip full-line and unescaped inline `%` comments (reusing `autocomplete::latex_index::is_escaped_byte`), and stop at blank lines and structural commands (`\section`, `\subsection`, `\begin{...}`, `\end{...}`, etc.).
5. **Bounded Streaming & Live UI Events:**
   - Use `OllamaClient::chat_stream` (NDJSON `stream: true`) and emit turn-tagged `AiEvent::Delta`, `AiEvent::Step`, and `AiEvent::Finished` with `egui_ctx.request_repaint()`.
   - Store per-turn outputs in `ChatEntry::turns: Vec<TurnOutput>` and render them grouped inside one Assistant card.
   - Respect `AiConfig::max_turns`, disable `tools` on the final turn, and serialize `ThinkMode` (`false` / `true` / `"low" | "medium" | "high"`) cleanly.
6. **Reference File & Monitor Accounting:**
   - Leave `./ollama.rs` untouched as a reference.
   - Keep `AiChatResource` (`src/monitor.rs`) updated for any new heap-allocated fields on `ChatState`, `ChatEntry`, `TurnOutput`, or `ConversationMemory`.
