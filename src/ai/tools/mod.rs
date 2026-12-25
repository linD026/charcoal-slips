//! Unified tool & skill registry (`src/ai/tools/`).
//!
//! Both executable tools (like `grep_para`) and prompt-only skill tools (like `grammar`)
//! are represented as [`ToolSpec`] entries. Each tool contributes:
//! - A compacted `guideline` appended to the general system prompt.
//! - A `followup_prompt` attached after tool execution (or immediately on the next
//!   inference turn when `has_executor == false`).

pub mod grammar;
pub mod grep_para;
pub mod list_paras;

use serde_json::Value;

/// Unified definition for an executable tool or a prompt-only skill tool.
#[derive(Clone, Copy)]
pub struct ToolSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub tooltip: &'static str,
    pub description: &'static str,
    /// Compact guideline embedded in the general system prompt tool list.
    pub guideline: &'static str,
    /// Next-step / execution system prompt attached after tool output (or in place of execution).
    pub followup_prompt: &'static str,
    /// When `false`, tool execution is skipped and `followup_prompt` is injected for the next turn.
    pub has_executor: bool,
    /// When `true`, direct invocations (chip / `Ctrl+I`) bypass PMM history by default.
    pub stateless_by_default: bool,
    pub requires_selection: bool,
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
        grammar::GRAMMAR_TOOL,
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

/// Returns Ollama function-calling JSON schemas for all registered tools, optionally
/// excluding one tool name (e.g., skipping `grammar` when the user invoked it directly).
pub fn tool_schemas_excluding(exclude: Option<&str>) -> Vec<Value> {
    all_tools()
        .iter()
        .filter(|t| exclude.is_none_or(|ex| t.name != ex))
        .map(ToolSpec::schema)
        .collect()
}

/// Formats the compact tool list and guidelines block appended to the general system prompt.
pub fn tool_guidelines_block() -> String {
    let mut out = String::from("\n\nAvailable Tools & Guidelines:\n");
    for tool in all_tools() {
        out.push_str(&format!(
            "- `{}` ({}): {}\n  Guideline: {}\n",
            tool.name,
            tool.kind_label(),
            tool.description,
            tool.guideline
        ));
    }
    out.push_str(
        "- Comments (`% ...`) are stripped automatically by `grep_para`.\n\
         - Paragraph entries from `list_paras`/`grep_para` may include figure/table contents and LaTeX commands/comments (e.g., `\\includegraphics`, `\\centering`, `\\label`, `\\ref`, tabular markup, or inline review/comment macros). Do not treat those non-prose commands or figure/table markup as words when checking grammar or transitions; skip figure/table markup unless specifically asked.\n\
         - Be concise, accurate, and grounded in the provided LaTeX context.",
    );
    out
}
