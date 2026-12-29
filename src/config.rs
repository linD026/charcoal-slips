use crate::CCslipsApp;
use crate::fileops::FileEventKind;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

// --- Hex Parsing Utility ---
pub fn parse_hex(hex: &str) -> egui::Color32 {
    let hex = hex.trim_start_matches('#');
    let safe_default = egui::Color32::from_rgb(255, 0, 255); // Magenta fallback for errors

    if hex.len() == 6 {
        if let Ok(rgb) = u32::from_str_radix(hex, 16) {
            let r = ((rgb >> 16) & 0xFF) as u8;
            let g = ((rgb >> 8) & 0xFF) as u8;
            let b = (rgb & 0xFF) as u8;
            return egui::Color32::from_rgb(r, g, b);
        }
    } else if hex.len() == 8
        && let Ok(rgba) = u32::from_str_radix(hex, 16)
    {
        let r = ((rgba >> 24) & 0xFF) as u8;
        let g = ((rgba >> 16) & 0xFF) as u8;
        let b = ((rgba >> 8) & 0xFF) as u8;
        let a = (rgba & 0xFF) as u8;
        return egui::Color32::from_rgba_unmultiplied(r, g, b, a);
    }

    eprintln!(
        "[THEME ERROR] Invalid hex color code: '{}'. Falling back to safe default.",
        hex
    );
    safe_default
}

// --- Theme Structures ---
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UiTheme {
    pub bg_color: String,
    pub ui_selection_bg: String,
    pub ui_selection_text: String,
    pub editor_selection_bg: String,
    pub cursor: String,
    pub gutter_text: String,
    pub ai_button_bg: String,
    pub ai_button_text: String,
    pub popup_bg: String,
    pub popup_selected_text: String,
    pub bracket_match_bg: String,
    pub bracket_match_stroke: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SyntaxTheme {
    pub normal: String,
    pub command: String,
    pub comment: String,
    pub bracket: String,
    pub math: String,
    pub label: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SearchTheme {
    pub match_bg: String,
    pub current_match_bg: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TerminalTheme {
    pub success: String,
    pub error: String,
    pub info: String,
    pub warning: String,
    pub ai: String,
    pub text: String,
}

/// Geometry and layered surface palette for the named Citadel / Gilded Bastion dark theme.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CitadelTheme {
    pub pane_gap_px: f32,
    pub outer_border_px: f32,
    pub moat_trench_px: f32,
    pub inner_border_px: f32,
    pub chamfer_pane_px: f32,
    pub chamfer_modal_px: f32,
    pub chamfer_button_primary_px: f32,
    pub chamfer_tab_active_px: f32,
    pub chamfer_chat_card_px: f32,
    pub chamfer_input_px: f32,
    pub modal_crest_width_px: f32,
    pub modal_crest_height_px: f32,
    pub constellation_opacity: f32,
    pub moat_bg: String,
    pub input_bg: String,
    pub toolbar_gradient: [String; 3],
    pub sidebar_gradient: [String; 2],
    pub citadel_gradient: [String; 2],
    pub keep_modal_gradient: [String; 2],
    pub button_primary_gradient: [String; 2],
    pub line_gold_primary: String,
    pub line_gold_bright: String,
    pub line_gold_dim: String,
    pub line_inner_wall: String,
    pub line_control: String,
    pub decor_blue_line: String,
    pub decor_blue_accent: String,
    pub decor_blue_fill: String,
    pub accent_crimson: String,
    pub accent_success: String,
    pub accent_success_bg: String,
    pub accent_warm: String,
    pub text_primary: String,
    pub text_secondary: String,
    pub text_muted: String,
    pub chat_user_bg: String,
    pub chat_assistant_bg: String,
}

impl CitadelTheme {
    /// Built-in **Gilded Bastion Dark** (*trace italienne* obsidian, antique gold,
    /// Venetian crimson CTAs, and decorative celestial-blue accents).
    pub fn gilded_bastion() -> Self {
        Self {
            pane_gap_px: 6.0,
            outer_border_px: 1.0,
            moat_trench_px: 3.5,
            inner_border_px: 1.0,
            chamfer_pane_px: 8.0,
            chamfer_modal_px: 8.0,
            chamfer_button_primary_px: 5.0,
            chamfer_tab_active_px: 5.0,
            chamfer_chat_card_px: 6.0,
            chamfer_input_px: 2.0,
            modal_crest_width_px: 96.0,
            modal_crest_height_px: 3.0,
            constellation_opacity: 0.14,
            moat_bg: "#0E0E14".into(),
            input_bg: "#0D0C13".into(),
            toolbar_gradient: ["#12111A".into(), "#1C1A26".into(), "#12111A".into()],
            sidebar_gradient: ["#16151E".into(), "#111018".into()],
            citadel_gradient: ["#181620".into(), "#121119".into()],
            keep_modal_gradient: ["#1E1B26".into(), "#15131D".into()],
            button_primary_gradient: ["#B0364C".into(), "#752032".into()],
            line_gold_primary: "#C8A25A".into(),
            line_gold_bright: "#DEC078".into(),
            line_gold_dim: "#6E5B37".into(),
            line_inner_wall: "#343140".into(),
            line_control: "#3A3748".into(),
            decor_blue_line: "#4D6A9E".into(),
            decor_blue_accent: "#7FA3E0".into(),
            decor_blue_fill: "#3B5585".into(),
            accent_crimson: "#B0364C".into(),
            accent_success: "#6EC4A7".into(),
            accent_success_bg: "#1E3D36".into(),
            accent_warm: "#DE7288".into(),
            text_primary: "#EFEAE2".into(),
            text_secondary: "#AAA5B8".into(),
            text_muted: "#6B677A".into(),
            chat_user_bg: "#171C2B".into(),
            chat_assistant_bg: "#151520".into(),
        }
    }

    /// Returns the built-in **Alabaster Citadel** (cyber-geometric light mode) theme configuration.
    pub fn alabaster_citadel() -> Self {
        Self {
            pane_gap_px: 6.0,
            outer_border_px: 1.0,
            moat_trench_px: 3.5,
            inner_border_px: 1.0,
            chamfer_pane_px: 8.0,
            chamfer_modal_px: 8.0,
            chamfer_button_primary_px: 5.0,
            chamfer_tab_active_px: 5.0,
            chamfer_chat_card_px: 6.0,
            chamfer_input_px: 2.0,
            modal_crest_width_px: 96.0,
            modal_crest_height_px: 3.0,
            constellation_opacity: 0.18,
            moat_bg: "#DCE5F2".into(),
            input_bg: "#F1F6FC".into(),
            toolbar_gradient: ["#EDF2FA".into(), "#F7FAFF".into(), "#EDF2FA".into()],
            sidebar_gradient: ["#EEF3FA".into(), "#E6EDF7".into()],
            citadel_gradient: ["#FFFFFF".into(), "#F7FAFE".into()],
            keep_modal_gradient: ["#FFFFFF".into(), "#F2F7FD".into()],
            button_primary_gradient: ["#00B8F5".into(), "#1B66E0".into()],
            line_gold_primary: "#7FA6D6".into(),
            line_gold_bright: "#3B8BB8".into(),
            line_gold_dim: "#9BB8DA".into(),
            line_inner_wall: "#C5D8EE".into(),
            line_control: "#C0D3E8".into(),
            decor_blue_line: "#3B8BB8".into(),
            decor_blue_accent: "#2D68B8".into(),
            decor_blue_fill: "#D2E6FF".into(),
            accent_crimson: "#B0364C".into(),
            accent_success: "#14A875".into(),
            accent_success_bg: "#DFF7F0".into(),
            accent_warm: "#C68B2C".into(),
            text_primary: "#1A2433".into(),
            text_secondary: "#50657E".into(),
            text_muted: "#8497B0".into(),
            chat_user_bg: "#DCEBFA".into(),
            chat_assistant_bg: "#FFFFFF".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ThemeConfig {
    #[serde(default)]
    pub name: String,
    pub ui: UiTheme,
    pub syntax: SyntaxTheme,
    pub search: SearchTheme,
    pub terminal: TerminalTheme,
    #[serde(default)]
    pub citadel: Option<CitadelTheme>,
}

// --- Existing Configs ---
fn default_ai_max_turns() -> usize {
    10
}

fn default_ai_num_ctx() -> usize {
    32_768
}

fn default_ai_max_tokens() -> u32 {
    16_384
}

fn default_ai_temperature() -> Option<f32> {
    Some(0.2)
}

fn default_ai_timeout_secs() -> u64 {
    300
}

fn default_ai_retry_max_attempts() -> usize {
    3
}

fn default_ai_retry_wait_secs() -> u64 {
    60
}

fn default_ai_max_subagents() -> usize {
    6
}

fn default_ai_max_concurrent_subagents() -> usize {
    3
}

fn default_ai_subagent_max_turns() -> usize {
    8
}

fn default_ai_post_join_min_turns() -> usize {
    2
}

fn default_ai_think_effort() -> String {
    "off".to_string()
}

fn default_pmm_max_messages() -> usize {
    24
}

fn default_pmm_max_chars() -> usize {
    32_768
}

fn default_ai_read_file_max_lines() -> usize {
    400
}

fn default_ai_read_file_max_bytes() -> usize {
    24_576
}

fn default_ai_list_dir_max_entries() -> usize {
    200
}

fn default_ai_memory_max_bytes() -> usize {
    16_384
}

fn default_ai_subagent_notes_max_tasks() -> usize {
    5
}

fn default_ai_subagent_note_inline_max_bytes() -> usize {
    1200
}

fn default_ai_subagent_note_read_max_lines() -> usize {
    120
}

fn default_ai_subagent_note_read_max_bytes() -> usize {
    16_384
}

fn default_ai_subagent_meta_max_bytes() -> usize {
    4_096
}

/// Wire protocol used by the configured generative chat endpoint.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AiApiFormat {
    /// Native Ollama `/api/chat` (NDJSON streaming) and `/api/tags`.
    #[default]
    Ollama,
    /// OpenAI-compatible `/chat/completions` (SSE streaming or JSON) and `/models`.
    OpenAi,
}

impl AiApiFormat {
    pub const ALL: [Self; 2] = [Self::Ollama, Self::OpenAi];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ollama => "Ollama",
            Self::OpenAi => "OpenAI",
        }
    }

    pub fn models_path_hint(self) -> &'static str {
        match self {
            Self::Ollama => "/api/tags",
            Self::OpenAi => "/models",
        }
    }

    pub fn endpoint_hint(self) -> &'static str {
        match self {
            Self::Ollama => "http://localhost:11434/api/chat",
            Self::OpenAi => "https://api.openai.com/v1/chat/completions",
        }
    }

    pub fn env_key_hint(self) -> &'static str {
        match self {
            Self::Ollama => "OLLAMA_API_KEY",
            Self::OpenAi => "OPENAI_API_KEY / LLM_API_KEY",
        }
    }

    /// Brief hover explanation contrasting the two supported wire formats.
    pub const COMPARISON_TOOLTIP: &'static str = "Ollama: native /api/chat (NDJSON stream), lists models via GET {origin}/api/tags, sends options/think fields, reads OLLAMA_API_KEY env fallback.\n\n\
         OpenAI: standard /chat/completions (SSE data: stream or JSON), lists models via GET {base}/models, sends top-level temperature/max_tokens/reasoning_effort and tool_call_id, reads OPENAI_API_KEY or LLM_API_KEY env fallback.";
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AiConfig {
    /// Wire format of `url`: `"ollama"` (`/api/chat` NDJSON) or `"openai"` (`/chat/completions` SSE/JSON).
    #[serde(default)]
    pub api_format: AiApiFormat,
    pub url: String,
    /// Optional Bearer API key sent as `Authorization: Bearer <key>`.
    /// Falls back to `OLLAMA_API_KEY` (`ollama`) or `OPENAI_API_KEY`/`LLM_API_KEY` (`openai`).
    #[serde(default)]
    pub api_key: Option<String>,
    pub model: String,
    pub system_prompt: String,
    pub think: bool,
    /// Thinking/reasoning effort level (`"off" | "auto" | "low" | "medium" | "high"`).
    #[serde(default = "default_ai_think_effort")]
    pub think_effort: String,
    /// Maximum agent turns (tool calls + final answer) per selection-scoped AI run.
    #[serde(default = "default_ai_max_turns")]
    pub max_turns: usize,
    /// Ollama `options.num_ctx` context window size.
    #[serde(default = "default_ai_num_ctx")]
    pub num_ctx: usize,
    /// Maximum generated tokens per turn (`options.num_predict` for Ollama, `max_tokens` for OpenAI).
    #[serde(default = "default_ai_max_tokens")]
    pub max_tokens: u32,
    /// Sampling temperature (`options.temperature` for Ollama, top-level `temperature` for OpenAI).
    #[serde(default = "default_ai_temperature")]
    pub temperature: Option<f32>,
    /// HTTP request timeout in seconds.
    #[serde(default = "default_ai_timeout_secs")]
    pub timeout_secs: u64,
    /// Maximum attempts per reasoning step on retryable failures (initial try + retries).
    #[serde(default = "default_ai_retry_max_attempts")]
    pub retry_max_attempts: usize,
    /// Default wait time in seconds before retrying when the server response does not
    /// indicate a retry delay (e.g., via `Retry-After`).
    ///
    /// Shared across concurrent sub-agents via `EndpointCooldown` keyed by `(endpoint, model)`.
    #[serde(default = "default_ai_retry_wait_secs")]
    pub retry_wait_secs: u64,
    /// Maximum number of sub-agents the main agent may spawn in one `fork_subagents` call.
    #[serde(default = "default_ai_max_subagents")]
    pub max_subagents: usize,
    /// Maximum number of sub-agents executing HTTP requests concurrently.
    #[serde(default = "default_ai_max_concurrent_subagents")]
    pub max_concurrent_subagents: usize,
    /// Maximum inference turns permitted per sub-agent run.
    #[serde(default = "default_ai_subagent_max_turns")]
    pub subagent_max_turns: usize,
    /// Minimum main-agent turns guaranteed after `fork_subagents` joins (for summary/follow-up tools).
    #[serde(default = "default_ai_post_join_min_turns")]
    pub post_join_min_turns: usize,
    /// Maximum number of messages retained in session PMM conversation memory.
    #[serde(default = "default_pmm_max_messages")]
    pub pmm_max_messages: usize,
    /// Maximum total character count retained in session PMM conversation memory.
    #[serde(default = "default_pmm_max_chars")]
    pub pmm_max_chars: usize,
    /// Maximum lines returned by one `read_file` tool call.
    #[serde(default = "default_ai_read_file_max_lines")]
    pub read_file_max_lines: usize,
    /// Maximum UTF-8 bytes returned by one `read_file` tool call.
    #[serde(default = "default_ai_read_file_max_bytes")]
    pub read_file_max_bytes: usize,
    /// Maximum entries returned by one `list_dir` tool call.
    #[serde(default = "default_ai_list_dir_max_entries")]
    pub list_dir_max_entries: usize,
    /// Maximum UTF-8 bytes allowed in persistent agent memory (`.ccslips/AGENT_MEMORY.md`).
    #[serde(default = "default_ai_memory_max_bytes")]
    pub memory_max_bytes: usize,
    /// Maximum number of ephemeral (non-persistent) sub-agent note tasks kept in the session.
    #[serde(default = "default_ai_subagent_notes_max_tasks")]
    pub subagent_notes_max_tasks: usize,
    /// Maximum worker output byte length included inline at Join when `Subagent Note` toggle is off.
    #[serde(default = "default_ai_subagent_note_inline_max_bytes")]
    pub subagent_note_inline_max_bytes: usize,
    /// Maximum lines returned by one `read_subagent_note` call.
    #[serde(default = "default_ai_subagent_note_read_max_lines")]
    pub subagent_note_read_max_lines: usize,
    /// Maximum UTF-8 bytes returned by one `read_subagent_note` call.
    #[serde(default = "default_ai_subagent_note_read_max_bytes")]
    pub subagent_note_read_max_bytes: usize,
    /// Maximum UTF-8 bytes auto-fetched from the sub-agent note meta index into prompts.
    #[serde(default = "default_ai_subagent_meta_max_bytes")]
    pub subagent_meta_max_bytes: usize,
}

/// Default built PDF filename used when `build.pdf_path` is omitted from config JSON.
fn default_pdf_path() -> Option<String> {
    Some("main.pdf".to_string())
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BuildConfig {
    pub command: String,
    pub working_directory: String,
    pub auto_save_before_build: bool,
    /// Relative (to `working_directory`) or absolute path to the built PDF displayed in the PDF panel.
    #[serde(default = "default_pdf_path")]
    pub pdf_path: Option<String>,
    /// Optional explicit path to a custom `libpdfium` shared library (overrides embedded PDFium).
    #[serde(default)]
    pub pdfium_lib_path: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AutocompleteEntry {
    pub trigger: String,
    pub insert: String,
}

fn default_autocomplete_scan_dirs() -> Vec<String> {
    vec![
        "./src".to_string(),
        "./figs".to_string(),
        "./tab".to_string(),
    ]
}

/// Persisted session position for one General Panel tab (1-indexed page/line for readability).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionGeneralTab {
    Pdf {
        #[serde(default)]
        page: usize,
        /// Optional path to a non-built workspace PDF (`None` = configured `build.pdf_path`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    Markdown {
        path: String,
        #[serde(default)]
        line: usize,
    },
    Editor {
        path: String,
        #[serde(default)]
        line: usize,
    },
}

/// Persisted cursor, page, and General Panel tab state restored on startup.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct EditorSessionState {
    /// Last 1-indexed cursor line in the Central Editor (`0` means unset / line 1).
    #[serde(default)]
    pub central_line: usize,
    /// Ordered tabs inside the General Panel (`Pdf` is optional and may sit at any index).
    #[serde(default)]
    pub general_tabs: Vec<SessionGeneralTab>,
    /// Index of the active tab inside `general_tabs`.
    #[serde(default)]
    pub general_active_idx: usize,
    /// `true` once a session has been explicitly saved, distinguishing an intentionally empty
    /// General Panel (`0` tabs) from a fresh/legacy config (which opens the built PDF tab).
    #[serde(default)]
    pub has_saved_tabs: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EditorConfig {
    pub font_size: f32,
    pub autocomplete_cmds: Vec<AutocompleteEntry>,
    /// Workspace-relative directories (or files) scanned for macro autocomplete generation.
    /// Empty list scans the entire workspace.
    #[serde(default = "default_autocomplete_scan_dirs")]
    pub autocomplete_scan_dirs: Vec<String>,
    pub bib_dir: String,
    pub last_opened_file: Option<String>,
    /// Persisted cursor line, PDF page, Markdown scroll line, and General Panel open tabs.
    #[serde(default)]
    pub session: EditorSessionState,
    pub label_cmds: Vec<String>,
}

/// Default `true` flag for collapsible panel visibility fields omitted in legacy configs.
fn default_true() -> bool {
    true
}

/// Default width for the middle-right general panel when omitted from config JSON.
fn default_general_panel_width() -> f32 {
    420.0
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UiConfig {
    pub left_panel_width: f32,
    pub right_panel_width: f32,
    #[serde(default = "default_general_panel_width")]
    pub general_panel_width: f32,
    #[serde(default = "default_true")]
    pub show_left_panel: bool,
    #[serde(default = "default_true")]
    pub show_right_panel: bool,
    #[serde(default = "default_true")]
    pub show_general_panel: bool,
    pub zoom_factor: f32,
    pub dark_mode: bool,
    pub light_theme: ThemeConfig,
    pub dark_theme: ThemeConfig,
}

impl UiConfig {
    /// Returns the display name of the active theme, falling back cleanly for legacy JSON.
    pub fn active_theme_name(&self) -> &str {
        let name = self.active_theme().name.trim();
        if !name.is_empty() {
            return name;
        }
        if self.dark_mode {
            "Gilded Bastion Dark"
        } else {
            "Alabaster Citadel"
        }
    }

    /// Returns the active color palette (`dark_theme` or `light_theme`) based on `dark_mode`.
    pub fn active_theme(&self) -> &ThemeConfig {
        if self.dark_mode {
            &self.dark_theme
        } else {
            &self.light_theme
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CCslipsConfig {
    pub ai: AiConfig,
    pub build: BuildConfig,
    pub editor: EditorConfig,
    pub ui: UiConfig,
}

impl Default for CCslipsConfig {
    fn default() -> Self {
        let current_path = env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .to_string_lossy()
            .to_string();

        let mut default_autocomplete = Vec::new();
        let brace_cmds = [
            // default
            "\\documentclass",
            "\\author",
            "\\bibliography",
            "\\caption",
            "\\chapter",
            "\\date",
            "\\label",
            "\\paragraph",
            "\\subparagraph",
            "\\section",
            "\\subsection",
            "\\subsubsection",
            "\\title",
            "\\usepackage",
            "\\ref",
            "\\cref",
            "\\autoref",
            "\\nameref",
            "\\bibliographystyle",
            "\\input",
            // custom
            "\\para",
            "\\TODO",
            "\\modified",
        ];
        default_autocomplete.extend(brace_cmds.iter().map(|&cmd| AutocompleteEntry {
            trigger: cmd.into(),
            insert: format!("{}{{$CURSOR$}}", cmd),
        }));
        let no_brace_cmds = [
            // default
            "\\tiny",
            "\\scriptsize",
            "\\footnotesize",
            "\\small",
            "\\normalsize",
            "\\large",
            "\\Large",
            "\\LARGE",
            "\\huge",
            "\\Huge",
            "\\centering",
            "\\clearpage",
            "\\end",
            "\\item",
            "\\maketitle",
            "\\newline",
            "\\noindent",
            "\\tableofcontents",
            // custom
            "\\sys",
            "\\kernel",
        ];
        default_autocomplete.extend(no_brace_cmds.iter().map(|&cmd| AutocompleteEntry {
            trigger: cmd.into(),
            insert: cmd.into(),
        }));
        let formatting = [
            ("\\texttt", "texttt"),
            ("\\textrm", "textrm"),
            ("\\textsf", "textsf"),
            ("\\textmd", "textmd"),
            ("\\textbf", "textbf"),
            ("\\textup", "textup"),
            ("\\textit", "textit"),
            ("\\textsl", "textsl"),
            ("\\textsc", "textsc"),
            ("\\underline", "underline"),
            ("\\emph", "emph"),
        ];
        default_autocomplete.extend(formatting.iter().map(|&(t, _)| AutocompleteEntry {
            trigger: t.into(),
            insert: format!("{}{{$CURSOR$}}", t),
        }));

        let bib_cmds = [
            // Standard
            "\\cite",
            "\\nocite",
            // Natbib variations
            "\\citep",
            "\\citet",
            "\\citealt",
            "\\citealp",
            "\\citeauthor",
            "\\citeyear",
            // BibLaTeX variations
            "\\footcite",
            "\\textcite",
            "\\parencite",
        ];

        default_autocomplete.extend(bib_cmds.iter().map(|&cmd| AutocompleteEntry {
            trigger: cmd.into(),
            insert: format!("{}{{$CURSOR$}}", cmd),
        }));

        let math = [
            // Greek Letters (Lowercase)
            ("\\alpha", "\\alpha"),
            ("\\beta", "\\beta"),
            ("\\gamma", "\\gamma"),
            ("\\delta", "\\delta"),
            ("\\epsilon", "\\epsilon"),
            ("\\zeta", "\\zeta"),
            ("\\eta", "\\eta"),
            ("\\theta", "\\theta"),
            ("\\iota", "\\iota"),
            ("\\kappa", "\\kappa"),
            ("\\lambda", "\\lambda"),
            ("\\mu", "\\mu"),
            ("\\nu", "\\nu"),
            ("\\xi", "\\xi"),
            ("\\pi", "\\pi"),
            ("\\rho", "\\rho"),
            ("\\sigma", "\\sigma"),
            ("\\tau", "\\tau"),
            ("\\upsilon", "\\upsilon"),
            ("\\phi", "\\phi"),
            ("\\chi", "\\chi"),
            ("\\psi", "\\psi"),
            ("\\omega", "\\omega"),
            // Greek Letters (Uppercase)
            ("\\Gamma", "\\Gamma"),
            ("\\Delta", "\\Delta"),
            ("\\Theta", "\\Theta"),
            ("\\Lambda", "\\Lambda"),
            ("\\Xi", "\\Xi"),
            ("\\Pi", "\\Pi"),
            ("\\Sigma", "\\Sigma"),
            ("\\Upsilon", "\\Upsilon"),
            ("\\Phi", "\\Phi"),
            ("\\Psi", "\\Psi"),
            ("\\Omega", "\\Omega"),
            // Math Operations & Symbols
            ("\\times", "\\times"),
            ("\\div", "\\div"),
            ("\\pm", "\\pm"),
            ("\\mp", "\\mp"),
            ("\\cdot", "\\cdot"),
            ("\\circ", "\\circ"),
            ("\\infty", "\\infty"),
            ("\\approx", "\\approx"),
            ("\\neq", "\\neq"),
            ("\\leq", "\\leq"),
            ("\\geq", "\\geq"),
            ("\\equiv", "\\equiv"),
            ("\\sim", "\\sim"),
            ("\\simeq", "\\simeq"),
            // Arrows
            ("\\rightarrow", "\\rightarrow"),
            ("\\leftarrow", "\\leftarrow"),
            ("\\Rightarrow", "\\Rightarrow"),
            ("\\Leftarrow", "\\Leftarrow"),
            ("\\leftrightarrow", "\\leftrightarrow"),
            ("\\Leftrightarrow", "\\Leftrightarrow"),
            // Calculus & Sets
            ("\\int", "\\int_{$CURSOR$}^{}"),
            ("\\iint", "\\iint"),
            ("\\oint", "\\oint"),
            ("\\partial", "\\partial"),
            ("\\nabla", "\\nabla"),
            ("\\prod", "\\prod_{$CURSOR$}^{}"),
            ("\\in", "\\in"),
            ("\\notin", "\\notin"),
            ("\\subset", "\\subset"),
            ("\\cup", "\\cup"),
            ("\\cap", "\\cap"),
            ("\\emptyset", "\\emptyset"),
            // Functions
            ("\\sin", "\\sin"),
            ("\\cos", "\\cos"),
            ("\\tan", "\\tan"),
            ("\\ln", "\\ln"),
            ("\\log", "\\log"),
            ("\\exp", "\\exp"),
            // Matrices and Complex Environments
            ("\\[", "\\[\n    $CURSOR$\n\\]"),
            (
                "\\begin{pmatrix}",
                "\\begin{pmatrix}\n    $CURSOR$\n\\end{pmatrix}",
            ),
            (
                "\\begin{bmatrix}",
                "\\begin{bmatrix}\n    $CURSOR$\n\\end{bmatrix}",
            ),
            (
                "\\begin{vmatrix}",
                "\\begin{vmatrix}\n    $CURSOR$\n\\end{vmatrix}",
            ),
            (
                "\\begin{cases}",
                "\\begin{cases}\n    $CURSOR$ & \\text{if } \\\\\n    & \\text{otherwise}\n\\end{cases}",
            ),
            (
                "\\begin{align}",
                "\\begin{align}\n    $CURSOR$\n\\end{align}",
            ),
            (
                "\\begin{align*}",
                "\\begin{align*}\n    $CURSOR$\n\\end{align*}",
            ),
        ];

        default_autocomplete.extend(math.iter().map(|&(t, i)| AutocompleteEntry {
            trigger: t.into(),
            insert: i.into(),
        }));

        let envs = [
            ("\\begin", "\\begin{}\n    $CURSOR$\n\\end{}"),
            (
                "\\begin{document}",
                "\\begin{document}\n    $CURSOR$\n\\end{document}",
            ),
            (
                "\\begin{algorithm}",
                "\\begin{algorithm}\n    $CURSOR$\n\\end{algorithm}",
            ),
            (
                "\\begin{itemize}",
                "\\begin{itemize}\n    \\item $CURSOR$\n\\end{itemize}",
            ),
            (
                "\\begin{enumerate}",
                "\\begin{enumerate}\n    \\item $CURSOR$\n\\end{enumerate}",
            ),
            (
                "\\begin{table}",
                "\\begin{table}[$CURSOR$]\n    \\centering\n    \\begin{tabular}{c|c}\n         &  \\\\\n         & \n    \\end{tabular}\n    \\caption{Caption}\n    \\label{tab:placeholder}\n\\end{table}",
            ),
            (
                "\\begin{figure}",
                "\\begin{figure}[htpb]\n    \\centering\n    \\includegraphics[width=0.5\\linewidth]{$CURSOR$}\n    \\caption{Caption}\n    \\label{fig:placeholder}\n\\end{figure}",
            ),
        ];
        default_autocomplete.extend(envs.iter().map(|&(t, i)| AutocompleteEntry {
            trigger: t.into(),
            insert: i.into(),
        }));

        let bib_types = [(
            "@misc",
            "@misc{$CURSOR$,\n    author = {},\n    key = {},\n    title = {},\n    year = {},\n    note = {}\n}",
        )];
        default_autocomplete.extend(bib_types.iter().map(|&(t, i)| AutocompleteEntry {
            trigger: t.into(),
            insert: i.into(),
        }));

        // Default commands that trigger the label highlight
        let default_label_cmds: Vec<String> = vec![
            "\\cite",
            "\\citet",
            "\\citep",
            "\\nocite",
            "\\ref",
            "\\cref",
            "\\Cref",
            "\\autoref",
            "\\nameref",
            "\\pageref",
            "\\eqref",
            "\\label",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let default_light_theme = ThemeConfig {
            name: "Alabaster Citadel".into(),
            ui: UiTheme {
                bg_color: "#DCE5F2".into(),
                ui_selection_bg: "#CDD9E8".into(),
                ui_selection_text: "#1A2433".into(),
                editor_selection_bg: "#3B8BB82E".into(),
                cursor: "#2D68B8".into(),
                gutter_text: "#8497B0".into(),
                ai_button_bg: "#2D68B8".into(),
                ai_button_text: "#FFFFFF".into(),
                popup_bg: "#FFFFFF".into(),
                popup_selected_text: "#2D68B8".into(),
                bracket_match_bg: "#D2E6FF".into(),
                bracket_match_stroke: "#C68B2C".into(),
            },
            syntax: SyntaxTheme {
                normal: "#1A2433".into(),
                command: "#0077CC".into(),
                comment: "#14A875".into(),
                bracket: "#B0364C".into(),
                math: "#D97706".into(),
                label: "#4A5BD1".into(),
            },
            search: SearchTheme {
                match_bg: "#C68B2C33".into(),
                current_match_bg: "#3B8BB852".into(),
            },
            terminal: TerminalTheme {
                success: "#14A875".into(),
                error: "#B0364C".into(),
                info: "#2D68B8".into(),
                warning: "#D97706".into(),
                ai: "#4A5BD1".into(),
                text: "#50657E".into(),
            },
            citadel: Some(CitadelTheme::alabaster_citadel()),
        };

        let default_dark_theme = ThemeConfig {
            name: "Gilded Bastion Dark".into(),
            ui: UiTheme {
                bg_color: "#0E0E14".into(),
                ui_selection_bg: "#342E25".into(),
                ui_selection_text: "#EFEAE2".into(),
                editor_selection_bg: "#C8A25A3D".into(),
                cursor: "#DEC078".into(),
                gutter_text: "#6B677A".into(),
                ai_button_bg: "#B0364C".into(),
                ai_button_text: "#EFEAE2".into(),
                popup_bg: "#1E1B26".into(),
                popup_selected_text: "#DEC078".into(),
                bracket_match_bg: "#262334".into(),
                bracket_match_stroke: "#C8A25A".into(),
            },
            syntax: SyntaxTheme {
                normal: "#EFEAE2".into(),
                command: "#DEC078".into(),
                comment: "#73B8A0".into(),
                bracket: "#DE7288".into(),
                math: "#8BA9E6".into(),
                label: "#DE7288".into(),
            },
            search: SearchTheme {
                match_bg: "#C8A25A3D".into(),
                current_match_bg: "#B0364CA8".into(),
            },
            terminal: TerminalTheme {
                success: "#6EC4A7".into(),
                error: "#DE7288".into(),
                info: "#7FA3E0".into(),
                warning: "#DEC078".into(),
                ai: "#8BA9E6".into(),
                text: "#AAA5B8".into(),
            },
            citadel: Some(CitadelTheme::gilded_bastion()),
        };

        Self {
            ai: AiConfig {
                api_format: AiApiFormat::default(),
                url: "http://localhost:11434/api/chat".into(),
                api_key: None,
                model: "gemma4:e2b".into(),
                system_prompt: "You are an expert academic LaTeX writing and research assistant. Help the user reason about their paper, answer questions clearly, and execute requested editing actions accurately while preserving LaTeX commands and meaning.".into(),
                think: false,
                think_effort: default_ai_think_effort(),
                max_turns: default_ai_max_turns(),
                num_ctx: default_ai_num_ctx(),
                max_tokens: default_ai_max_tokens(),
                temperature: default_ai_temperature(),
                timeout_secs: default_ai_timeout_secs(),
                retry_max_attempts: default_ai_retry_max_attempts(),
                retry_wait_secs: default_ai_retry_wait_secs(),
                max_subagents: default_ai_max_subagents(),
                max_concurrent_subagents: default_ai_max_concurrent_subagents(),
                subagent_max_turns: default_ai_subagent_max_turns(),
                post_join_min_turns: default_ai_post_join_min_turns(),
                pmm_max_messages: default_pmm_max_messages(),
                pmm_max_chars: default_pmm_max_chars(),
                read_file_max_lines: default_ai_read_file_max_lines(),
                read_file_max_bytes: default_ai_read_file_max_bytes(),
                list_dir_max_entries: default_ai_list_dir_max_entries(),
                memory_max_bytes: default_ai_memory_max_bytes(),
                subagent_notes_max_tasks: default_ai_subagent_notes_max_tasks(),
                subagent_note_inline_max_bytes: default_ai_subagent_note_inline_max_bytes(),
                subagent_note_read_max_lines: default_ai_subagent_note_read_max_lines(),
                subagent_note_read_max_bytes: default_ai_subagent_note_read_max_bytes(),
                subagent_meta_max_bytes: default_ai_subagent_meta_max_bytes(),
            },
            build: BuildConfig {
                command: "make".into(),
                working_directory: current_path,
                auto_save_before_build: true,
                pdf_path: default_pdf_path(),
                pdfium_lib_path: None,
            },
            editor: EditorConfig {
                font_size: 14.0,
                autocomplete_cmds: default_autocomplete,
                autocomplete_scan_dirs: default_autocomplete_scan_dirs(),
                bib_dir: "bib/".into(),
                last_opened_file: None,
                session: EditorSessionState::default(),
                label_cmds: default_label_cmds,
            },
            ui: UiConfig {
                left_panel_width: 200.0,
                right_panel_width: 320.0,
                general_panel_width: default_general_panel_width(),
                show_left_panel: default_true(),
                show_right_panel: default_true(),
                show_general_panel: default_true(),
                zoom_factor: 1.0,
                dark_mode: true,
                light_theme: default_light_theme,
                dark_theme: default_dark_theme,
            },
        }
    }
}

/// Returns the modification timestamp of `path`, if accessible.
pub fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Reads and parses a [`CCslipsConfig`] JSON file from `path`.
pub fn parse_config_from_path(path: &Path) -> Result<CCslipsConfig, String> {
    let data = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read '{}': {}", path.display(), e))?;
    serde_json::from_str::<CCslipsConfig>(&data)
        .map_err(|e| format!("Failed to parse '{}': {}", path.display(), e))
}

/// Serializes `cfg` as pretty JSON to `path`, creating parent directories if needed.
pub fn write_config_to_path(
    path: &Path,
    cfg: &CCslipsConfig,
) -> Result<Option<SystemTime>, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create config dir '{}': {}", parent.display(), e))?;
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("Failed to serialize config: {}", e))?;
    fs::write(path, json).map_err(|e| format!("Failed to write '{}': {}", path.display(), e))?;
    Ok(file_mtime(path))
}

/// Returns `true` if any setting affecting which PDF or PDFium binary is loaded changed.
fn pdf_settings_changed(a: &CCslipsConfig, b: &CCslipsConfig) -> bool {
    a.build.pdf_path != b.build.pdf_path
        || a.build.working_directory != b.build.working_directory
        || a.build.pdfium_lib_path != b.build.pdfium_lib_path
}

impl CCslipsApp {
    fn finish_config_update(
        &mut self,
        prev_cfg: &CCslipsConfig,
        ctx: Option<&egui::Context>,
        clear_parse_error: bool,
    ) {
        if clear_parse_error {
            self.config_parse_error = false;
        }
        if pdf_settings_changed(prev_cfg, &self.config) {
            self.schedule_pdf_reload(ctx);
        }
        let wd_changed = prev_cfg.build.working_directory != self.config.build.working_directory;
        let bib_changed = prev_cfg.editor.bib_dir != self.config.editor.bib_dir;
        let scan_dirs_changed = crate::autocomplete::auto_scan::normalize_scan_dirs(
            &prev_cfg.editor.autocomplete_scan_dirs,
        ) != crate::autocomplete::auto_scan::normalize_scan_dirs(
            &self.config.editor.autocomplete_scan_dirs,
        );
        if let Some(ctx) = ctx {
            // Reset persisted `egui` panel state whenever config widths change explicitly
            // (e.g. `Settings -> UI` Apply) so `.default_width(*width)` takes effect immediately.
            for (changed, panel_id) in [
                (
                    (prev_cfg.ui.left_panel_width - self.config.ui.left_panel_width).abs() > 0.5,
                    "left_panel",
                ),
                (
                    (prev_cfg.ui.general_panel_width - self.config.ui.general_panel_width).abs()
                        > 0.5,
                    "general_panel",
                ),
                (
                    (prev_cfg.ui.right_panel_width - self.config.ui.right_panel_width).abs() > 0.5,
                    "right_panel",
                ),
            ] {
                if changed {
                    ctx.data_mut(|d| {
                        d.remove::<egui::containers::panel::PanelState>(egui::Id::new(panel_id));
                    });
                }
            }
            if wd_changed {
                if let Err(err) = self
                    .workspace_intel
                    .auto_scan
                    .save_if_dirty(Path::new(crate::DB_PATH))
                {
                    self.append_log(&format!("[AUTO] Failed to save autocomplete DB: {}", err));
                }
                let wd = PathBuf::from(&self.config.build.working_directory);
                if let Err(err) = self.workspace_intel.auto_scan.load_for_workspace(
                    Path::new(crate::DB_PATH),
                    &wd,
                    &self.config.editor.autocomplete_scan_dirs,
                    ctx,
                ) {
                    self.append_log(&format!("[AUTO] Failed to load autocomplete DB: {}", err));
                }
            } else if scan_dirs_changed {
                let wd = PathBuf::from(&self.config.build.working_directory);
                self.workspace_intel.auto_scan.start_background_scan(
                    wd,
                    self.config.editor.autocomplete_scan_dirs.clone(),
                    ctx,
                );
            }
        }
        if wd_changed || bib_changed {
            self.notify_file_event(FileEventKind::WorkspaceChanged, None);
        }
    }

    /// Loads a new config file from `path`, making it the active `config_path` and refreshing
    /// the PDF viewer if PDF/workspace settings changed.
    pub fn load_config_from_path(
        &mut self,
        path: PathBuf,
        ctx: Option<&egui::Context>,
    ) -> Result<(), String> {
        let new_cfg = parse_config_from_path(&path)?;
        let prev_cfg = std::mem::replace(&mut self.config, new_cfg);
        self.config_path = path.clone();
        self.config_mtime = file_mtime(&path);
        self.append_log(&format!("[CONFIG] 📂 Loaded: {}", path.display()));
        self.finish_config_update(&prev_cfg, ctx, true);
        Ok(())
    }

    /// Applies an edited `new_cfg` in memory, optionally persists it to `self.config_path`,
    /// and triggers a PDF reload when PDF/workspace fields changed.
    pub fn apply_config(
        &mut self,
        new_cfg: CCslipsConfig,
        ctx: Option<&egui::Context>,
        save_to_disk: bool,
    ) -> Result<(), String> {
        if save_to_disk {
            let mtime = write_config_to_path(&self.config_path, &new_cfg)?;
            self.config_mtime = mtime;
            self.append_log(&format!(
                "[CONFIG] 💾 Saved: {}",
                self.config_path.display()
            ));
        }
        let prev_cfg = std::mem::replace(&mut self.config, new_cfg);
        // Only clear `config_parse_error` when we actually overwrote the file on disk;
        // in-memory `Apply` must not let subsequent `save_config()` clobber malformed JSON.
        self.finish_config_update(&prev_cfg, ctx, save_to_disk);
        Ok(())
    }

    /// Persists `new_cfg` to `new_path` and switches `self.config_path` to `new_path` only on success.
    pub fn save_config_as(
        &mut self,
        new_path: PathBuf,
        new_cfg: CCslipsConfig,
        ctx: Option<&egui::Context>,
    ) -> Result<(), String> {
        let mtime = write_config_to_path(&new_path, &new_cfg)?;
        self.config_path = new_path;
        self.config_mtime = mtime;
        let prev_cfg = std::mem::replace(&mut self.config, new_cfg);
        self.append_log(&format!(
            "[CONFIG] 💾 Saved: {}",
            self.config_path.display()
        ));
        self.finish_config_update(&prev_cfg, ctx, true);
        Ok(())
    }

    /// Reloads the active `self.config_path` if its modification time changed on disk.
    pub fn sync_config_from_disk_if_modified(&mut self, ctx: Option<&egui::Context>) {
        let disk_mtime = file_mtime(&self.config_path);
        if disk_mtime.is_none() || disk_mtime == self.config_mtime {
            return;
        }
        self.config_mtime = disk_mtime;

        match parse_config_from_path(&self.config_path) {
            Ok(disk_cfg) => {
                let prev_cfg = std::mem::replace(&mut self.config, disk_cfg);
                self.finish_config_update(&prev_cfg, ctx, true);
            }
            Err(err) => {
                self.config_parse_error = true;
                self.append_log(&format!("[CONFIG] ❌ {}", err));
            }
        }
    }

    /// Writes `self.config_path` while preserving external disk edits made while running.
    pub fn save_config(&mut self) {
        if self.config_parse_error {
            return;
        }
        // If the config file on disk was edited externally since our last load/save,
        // merge disk build/ai/editor settings before writing runtime UI state back.
        let disk_mtime = file_mtime(&self.config_path);
        if disk_mtime.is_some() && disk_mtime != self.config_mtime {
            match parse_config_from_path(&self.config_path) {
                Ok(disk_cfg) => {
                    let last_file = self.config.editor.last_opened_file.clone();
                    let session = self.config.editor.session.clone();
                    let ui_state = self.config.ui.clone();
                    self.config = disk_cfg;
                    self.config.editor.last_opened_file = last_file;
                    self.config.editor.session = session;
                    self.config.ui.left_panel_width = ui_state.left_panel_width;
                    self.config.ui.right_panel_width = ui_state.right_panel_width;
                    self.config.ui.general_panel_width = ui_state.general_panel_width;
                    self.config.ui.show_left_panel = ui_state.show_left_panel;
                    self.config.ui.show_right_panel = ui_state.show_right_panel;
                    self.config.ui.show_general_panel = ui_state.show_general_panel;
                    self.config.ui.zoom_factor = ui_state.zoom_factor;
                    self.config.ui.dark_mode = ui_state.dark_mode;
                }
                Err(_) => {
                    self.config_parse_error = true;
                    return;
                }
            }
        }

        if let Ok(mtime) = write_config_to_path(&self.config_path, &self.config) {
            self.config_mtime = mtime;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_config_write_and_parse_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("nested/paper_config.json");

        let mut cfg = CCslipsConfig::default();
        cfg.build.pdf_path = Some("paper.pdf".to_string());
        cfg.build.command = "latexmk -pdf main.tex".to_string();
        cfg.editor.font_size = 14.5;

        let mtime = write_config_to_path(&cfg_path, &cfg).expect("write config");
        assert!(mtime.is_some());

        let loaded = parse_config_from_path(&cfg_path).expect("parse config");
        assert_eq!(loaded.build.pdf_path.as_deref(), Some("paper.pdf"));
        assert_eq!(loaded.build.command, "latexmk -pdf main.tex");
        assert!((loaded.editor.font_size - 14.5).abs() < 1e-4);
        assert!(pdf_settings_changed(&CCslipsConfig::default(), &loaded));
    }

    #[test]
    fn parse_config_rejects_invalid_json() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("broken.json");
        fs::write(&cfg_path, "{ not valid json").unwrap();

        let err = parse_config_from_path(&cfg_path).unwrap_err();
        assert!(err.contains("Failed to parse"));
        assert_eq!(fs::read_to_string(&cfg_path).unwrap(), "{ not valid json");
    }

    #[test]
    fn editor_session_round_trips_and_defaults_on_legacy_config() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("session_cfg.json");

        let mut cfg = CCslipsConfig::default();
        cfg.editor.session = EditorSessionState {
            central_line: 42,
            general_active_idx: 2,
            has_saved_tabs: true,
            general_tabs: vec![
                SessionGeneralTab::Pdf {
                    page: 7,
                    path: Some("refs/survey.pdf".to_string()),
                },
                SessionGeneralTab::Markdown {
                    path: "notes.md".to_string(),
                    line: 18,
                },
                SessionGeneralTab::Editor {
                    path: "src/intro.tex".to_string(),
                    line: 95,
                },
            ],
        };

        write_config_to_path(&cfg_path, &cfg).expect("write session config");
        let loaded = parse_config_from_path(&cfg_path).expect("parse session config");
        assert_eq!(loaded.editor.session, cfg.editor.session);

        // Legacy PDF entry without `path` and omitting `has_saved_tabs` still parses cleanly.
        let mut raw_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
        raw_val["editor"]["session"]
            .as_object_mut()
            .unwrap()
            .remove("has_saved_tabs");
        raw_val["editor"]["session"]["general_tabs"][0]
            .as_object_mut()
            .unwrap()
            .remove("path");
        let partial_path = dir.path().join("partial_cfg.json");
        fs::write(
            &partial_path,
            serde_json::to_string_pretty(&raw_val).unwrap(),
        )
        .unwrap();
        let partial = parse_config_from_path(&partial_path).expect("parse partial session");
        assert!(!partial.editor.session.has_saved_tabs);
        assert_eq!(
            partial.editor.session.general_tabs[0],
            SessionGeneralTab::Pdf {
                page: 7,
                path: None,
            }
        );

        // Legacy config JSON omitting `editor.session` still parses with empty defaults.
        raw_val["editor"].as_object_mut().unwrap().remove("session");
        let legacy_path = dir.path().join("legacy_cfg.json");
        fs::write(
            &legacy_path,
            serde_json::to_string_pretty(&raw_val).unwrap(),
        )
        .unwrap();
        let legacy = parse_config_from_path(&legacy_path).expect("parse legacy config");
        assert_eq!(legacy.editor.session, EditorSessionState::default());
    }
}
