//! Unified tool & skill registry (`src/ai/tools/`).
//!
//! Both executable tools (like `grep_para`, `fork_subagents`, `report_status`) and
//! prompt-only skill tools (like `grammar`) are represented as [`ToolSpec`] entries.
//! Each tool declares a [`ToolScope`] enforcing whether it is available to the main agent,
//! sub-agents, or both.

pub mod fork_subagents;
pub mod grammar;
pub mod grep_para;
pub mod list_dir;
pub mod list_paras;
pub mod memory;
pub mod read_file;
pub mod report_status;
pub mod session_summary;
pub mod subagent_notes;

use serde_json::Value;

/// Caller role used for tool schema exposure, guideline filtering, and runtime dispatch checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolCaller {
    Main,
    Subagent,
}

/// Declares which agent role(s) may see and execute a registered tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolScope {
    MainOnly,
    SubagentOnly,
    Both,
}

impl ToolScope {
    pub fn allows(self, caller: ToolCaller) -> bool {
        matches!(
            (self, caller),
            (Self::Both, _)
                | (Self::MainOnly, ToolCaller::Main)
                | (Self::SubagentOnly, ToolCaller::Subagent)
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MainOnly => "MainOnly",
            Self::SubagentOnly => "SubagentOnly",
            Self::Both => "Both",
        }
    }
}

/// Unified definition for an executable tool or a prompt-only skill tool.
#[derive(Clone, Copy)]
pub struct ToolSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub tooltip: &'static str,
    pub description: &'static str,
    /// Compact guideline embedded in the role-filtered system prompt tool list.
    pub guideline: &'static str,
    /// Next-step / execution system prompt attached after tool output (or in place of execution).
    pub followup_prompt: &'static str,
    /// When `false`, tool execution is skipped and `followup_prompt` is injected for the next turn.
    pub has_executor: bool,
    /// When `true`, direct invocations (chip / `Ctrl+I`) bypass PMM history by default.
    pub stateless_by_default: bool,
    pub requires_selection: bool,
    pub scope: ToolScope,
    pub schema_fn: fn() -> Value,
}

impl ToolSpec {
    pub fn schema(&self) -> Value {
        (self.schema_fn)()
    }

    pub fn kind_label(&self) -> &'static str {
        if self.has_executor {
            "Executable"
        } else {
            "Prompt-only"
        }
    }
}

/// Returns all registered unified tools (executable + prompt-only).
pub fn all_tools() -> &'static [ToolSpec] {
    &[
        list_paras::LIST_PARAS_TOOL,
        grep_para::GREP_PARA_TOOL,
        read_file::READ_FILE_TOOL,
        list_dir::LIST_DIR_TOOL,
        memory::MEMORY_TOOL,
        grammar::GRAMMAR_TOOL,
        fork_subagents::FORK_SUBAGENTS_TOOL,
        report_status::REPORT_STATUS_TOOL,
        session_summary::SUMMARIZE_SESSION_TOOL,
        subagent_notes::LIST_SUBAGENT_NOTES_TOOL,
        subagent_notes::READ_SUBAGENT_NOTE_TOOL,
    ]
}

/// Returns tools surfaced as quick action chips in the Chat composer.
pub fn chip_tools() -> impl Iterator<Item = &'static ToolSpec> {
    all_tools().iter().filter(|t| !t.has_executor)
}

/// Looks up a registered tool by its function name (e.g., `"grep_para"`, `"grammar"`).
pub fn find_tool(name: &str) -> Option<&'static ToolSpec> {
    let key = name.trim();
    all_tools().iter().find(|t| t.name == key)
}

/// Appends tool names whose required context (`has_document` or `has_workspace`) is absent.
pub fn push_unavailable_tools(out: &mut Vec<&str>, has_document: bool, has_workspace: bool) {
    if !has_document {
        out.extend(["list_paras", "grep_para", "grammar"]);
    }
    if !has_workspace {
        out.extend([
            "read_file",
            "list_dir",
            "memory",
            "list_subagent_notes",
            "read_subagent_note",
        ]);
    }
}

fn tool_matches_filter(
    tool: &ToolSpec,
    caller: ToolCaller,
    allowlist: Option<&[String]>,
    exclude: &[&str],
) -> bool {
    if !tool.scope.allows(caller) {
        return false;
    }
    if exclude.contains(&tool.name) {
        return false;
    }
    if let Some(allowed) = allowlist {
        return allowed.iter().any(|name| name == tool.name);
    }
    true
}

/// Returns function-calling JSON schemas filtered by caller role, optional allowlist, and exclusions.
pub fn tool_schemas_for(
    caller: ToolCaller,
    allowlist: Option<&[String]>,
    exclude: &[&str],
) -> Vec<Value> {
    all_tools()
        .iter()
        .filter(|t| tool_matches_filter(t, caller, allowlist, exclude))
        .map(ToolSpec::schema)
        .collect()
}

/// Formats the compact tool list and guidelines block filtered for `caller` and optional `allowlist`.
pub fn tool_guidelines_for(
    caller: ToolCaller,
    allowlist: Option<&[String]>,
    exclude: &[&str],
) -> String {
    let mut out = String::from("\n\nAvailable Tools & Guidelines:\n");
    let mut has_para_tools = false;
    for tool in all_tools() {
        if !tool_matches_filter(tool, caller, allowlist, exclude) {
            continue;
        }
        if matches!(tool.name, "list_paras" | "grep_para") {
            has_para_tools = true;
        }
        out.push_str(&format!(
            "- `{}` ({}): {}\n  Guideline: {}\n",
            tool.name,
            tool.kind_label(),
            tool.description,
            tool.guideline
        ));
    }
    if has_para_tools {
        out.push_str(
            "- Comments (`% ...`) are stripped automatically by `grep_para`.\n\
             - Paragraph entries from `list_paras`/`grep_para` may include figure/table contents and LaTeX commands/comments (e.g., `\\includegraphics`, `\\centering`, `\\label`, `\\ref`, tabular markup, or inline review/comment macros). Do not treat those non-prose commands or figure/table markup as words when checking grammar or transitions; skip figure/table markup unless specifically asked.\n",
        );
    }
    out.push_str("- Be concise, accurate, and grounded in the provided context.");
    out
}
