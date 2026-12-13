# Charcoal Slips

Charcoal Slips (ccslips) is a latex editor with a LLM-based grammar checking.
It targets to help the user to check the grammar for the writing.
ccslips provides the basic latex editor features, such as search-replace, syntax highlighting, and autocompletion.
ccslips allows the user to configure the editor features statically (need to relaunch the program).

## Build

to build ccslips, use the following commands:

```
cargo build --release
cp ./target/debug/ccslips <your-location>
```

## Configuration

When you run ccslips, it will generate the config file, `config_charcoal_slips.json`.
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
