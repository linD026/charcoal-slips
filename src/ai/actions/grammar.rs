//! Builtin stateless grammar & transition check action (`Ctrl+I` / Chat chip).

use super::AiAction;

pub const GRAMMAR_ACTION: AiAction = AiAction {
    label: "Grammar",
    tooltip: "Check grammar, clarity, and transitions for the selected text (stateless)",
    prompt: "Please complete these two steps in order for the selected LaTeX text:\n\
1. Error and Transition List: Briefly list grammar, spelling, or punctuation mistakes, plus abrupt shifts or logical gaps.\n\
2. Improved Text: Rewrite the text to fix all errors and improve clarity while preserving meaning and LaTeX commands.\n\n\
Use this exact output format:\n\
Errors found:\n\
- <type>: <issue>\n\n\
Improved Text:\n\
<revised text>",
    stateless_by_default: true,
    requires_selection: true,
};
