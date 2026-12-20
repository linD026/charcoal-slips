# Subsystem Rules: AI Chat, Actions & Agent (`src/ai/`)

Agents modifying `src/ai/` or `src/ui/panels/tabs/ai_chat.rs` must follow these rules:

1. **Direct Endpoint & Simple Provider Layer:**
   - Treat `AiConfig::url` as the exact chat endpoint URL in `src/ai/providers/ollama.rs`. Do not add legacy `/api/generate` rewriting or abstract cross-provider trait normalization layers.
   - Derive `GET {origin}/api/tags` using `origin_from_endpoint` for model listing (matching `scripts/test_remote.sh`).
2. **Strict PMM Memory Boundary:**
   - Only Chat requests (General Chat and Contextual Chat) read from or append to `ConversationMemory` (`src/ai/pmm/memory.rs`).
   - Builtin actions (`src/ai/actions/`, e.g., `Ctrl+I` `Grammar`) bypass PMM when `stateless_by_default == true` and expose a manual `+ Add to Memory` button on the completed card.
3. **Agentic System Prompt & Builtin Actions:**
   - Keep `build_chat_system_prompt` focused on the agentic workflow and `grep_para` rules; place task-specific instructions in individual modules under `src/ai/actions/`.
4. **Restrict Tools & Exclude LaTeX Comments:**
   - Only permit the read-only `grep_para` tool operating on the in-memory snapshot; reject unknown tool calls.
   - `grep_para` must strip full-line and unescaped inline `%` comments (reusing `autocomplete::latex_index::is_escaped_byte`) and stop at blank lines and structural commands (`\section`, `\subsection`, `\begin{...}`, `\end{...}`, etc.).
5. **Bounded Streaming & Live UI Events:**
   - Use `OllamaClient::chat_stream` (NDJSON `stream: true`) and emit `AiEvent::Delta`, `AiEvent::Step`, and `AiEvent::Finished` with `egui_ctx.request_repaint()`.
   - Respect `AiConfig::max_turns`, disable `tools` on the final turn, and serialize `ThinkMode` (`false` / `true` / `"low" | "medium" | "high"`) cleanly.
6. **Reference File & Monitor Accounting:**
   - Leave `./ollama.rs` untouched as a reference.
   - Keep `AiChatResource` (`src/monitor.rs`) updated for any new heap-allocated fields on `ChatState`, `ChatEntry`, or `ConversationMemory`.
