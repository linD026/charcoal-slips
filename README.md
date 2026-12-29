# Charcoal Slips

<div style="text-align: center;">
  <img src="static/app_icon_512.png" alt="Charcoal Slips Logo" style="width: 32%;">
</div>

Charcoal Slips (`ccslips`) is a lightweight LaTeX editor with an integrated agentic assistant for writing and grammar checking.
It helps users check grammar, inspect workspace files, and navigate LaTeX projects alongside search/replace, syntax highlighting, autocompletion, and built-in PDF preview.
You can customize themes, build commands, autocomplete templates, and AI endpoints from JSON config or `Settings`.

## Build

To build `ccslips`, use the following commands:

```
# Ubuntu
$ sudo apt update
$ sudo apt install -y   \
    build-essential     \
    pkg-config          \
    libssl-dev          \
    libsqlite3-dev      \
    zlib1g-dev          \
    libx11-dev          \
    libxcb-render0-dev  \
    libxcb-shape0-dev   \
    libxcb-xfixes0-dev  \
    libxkbcommon-dev    \
    libgtk-3-dev

# MacOS
$ xcode-select --install
$ brew install pkg-config sqlite
  

# Build
$ make build                # or use: cargo build --release
$ ln -s ./target/release/ccslips <your-location>
```

## Agentic System

`ccslips` provides a minimal, tool-using agentic workflow with session-scoped conversation memory (PMM), hybrid context compression, persistent workspace memory (`.ccslips/AGENT_MEMORY.md` via the `MainOnly` `memory` tool), read-only workspace tools (`read_file`, `list_dir`), global paragraph indexing (`list_paras`, `grep_para`), bounded parallel sub-agents (`fork_subagents`), and a stateless `grammar` skill.
It supports Ollama (`/api/chat`) and OpenAI-compatible (`/chat/completions`) endpoints (tested with Gemma 4, Qwen 3.8, and `gpt-oss:120b`).

## Configuration

When you run ccslips, it will generate the config file, `.ccslips/config_charcoal_slips.json`.
You can modify `config_charcoal_slips.json` to change the configuration, such as color, autocomplete template, and more.

## Shortcuts

### Editor & Navigation

- `Ctrl`+`S` saves the focused editor pane (builds only from the Central Editor).
    > Note that switching away from Central auto-saves if clean of external conflicts.
    > You can customize the build command in `.ccslips/config_charcoal_slips.json` or `Settings`.
- `Ctrl`+`I` runs the stateless `Grammar` tool on the active selection (or cursor paragraph).
- `Ctrl`+`B` bolds the selected text.
- `Ctrl`+`W` closes the focused pane/tab (`Ctrl`+`PageUp`/`PageDown` cycles panes/tabs).
- `Ctrl`+`R` reloads the PDF preview.
- `Ctrl`+`]` / `Ctrl`+`T` jumps to / pops from the Vim-style tag stack; `Ctrl`+`Enter` goes to definition on the active autocomplete item.
- `Alt`+`V` (or `Alt`+Click / `Alt`+Drag) toggles multi-line vertical column editing.

### Search and Replace

- `Ctrl`+`F` opens PDF search (when PDF is focused) or the floating Find & Replace window.
    - `Esc` dismisses Autocomplete first, then PDF search, then Find & Replace.
