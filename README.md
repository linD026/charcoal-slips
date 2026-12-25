# Charcoal Slips

Charcoal Slips (`ccslips`) is a lightweight LaTeX editor with an integrated agentic assistant for writing and grammar checking.
It helps users check grammar, inspect workspace files, and navigate LaTeX projects alongside search/replace, syntax highlighting, autocompletion, and built-in PDF preview.
You can customize themes, build commands, autocomplete templates, and AI endpoints from JSON config or `Settings`.

## Build

To build `ccslips`, use the following commands:

```
cargo build --release
cp ./target/release/ccslips <your-location>
```

## Agentic System

`ccslips` provides a minimal, tool-using agentic workflow with session-scoped conversation memory (PMM), hybrid context compression, persistent workspace memory (`.ccslips/AGENT_MEMORY.md` via the `MainOnly` `memory` tool), read-only workspace tools (`read_file`, `list_dir`), global paragraph indexing (`list_paras`, `grep_para`), bounded parallel sub-agents (`fork_subagents`), and a stateless `grammar` skill.
It supports Ollama (`/api/chat`) and OpenAI-compatible (`/chat/completions`) endpoints (tested with Gemma 4, Qwen 3.8, and `gpt-oss:120b`).

## Configuration

When you run ccslips, it will generate the config file, `.ccslips/config_charcoal_slips.json`.
You can modify `config_charcoal_slips.json` to change the configuration, such as color, autocomplete template, and more.

## Shortcuts

### Editor

- `Ctrl`+`S` to save the current file and build.
    > Note that ccslips performs auto-save when you switch to another file.
    > You can customize the build command in the configuration.
- `Ctrl`+`I` to send the selected words to LLM.
    > You can customize the system prompt and inference platform in the configuration.
- `Ctrl + B` to bold the selected text.

### Search and Replace

- `Ctrl`+`f` to open the panel.
    - `Esc` to close the panel.
    - `Ctrl`+`r` to switch from search input to replace input.
        > Note that you only can use this when you open the panel.
