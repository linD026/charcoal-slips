use crate::config::{SyntaxTheme, parse_hex};
use eframe::egui;
use std::collections::HashSet;

// ==========================================
// SYNTAX HIGHLIGHTERS
// ==========================================

/// Persistent multi-line lexer state carried across line boundaries in `VirtualCodeEditor`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LexerState {
    #[default]
    Normal,
    InlineMath,        // Locked until unescaped '$'
    DisplayMath,       // Locked until '$$' or '\]'
    VerbatimBlock,     // Locked until \end{verbatim}, \end{lstlisting}, or \end{minted}
    LabelWait,         // Waiting for '{' after a citation/label command
    LabelOptArg,       // Inside an optional argument [...]
    LabelBody,         // Inside {...} processing the actual labels
    EnvNameWait(bool), // Saw \begin or \end, waiting for '{'. bool = is_begin
    EnvName(bool),     // Inside \begin{...}. bool = is_begin
    VerbatimCmdWait,   // Saw \verb, waiting for delimiter
    VerbatimCmd(char), // Locked until saved delimiter
}

/// Pre-parsed [`egui::Color32`] palette for fast per-line highlighting without repeated hex parsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxColors {
    pub normal: egui::Color32,
    pub command: egui::Color32,
    pub comment: egui::Color32,
    pub bracket: egui::Color32,
    pub math: egui::Color32,
    pub label: egui::Color32,
}

impl SyntaxColors {
    /// Parses a [`SyntaxTheme`] into [`egui::Color32`] values once per theme change.
    pub fn from_theme(theme: &SyntaxTheme) -> Self {
        Self {
            normal: parse_hex(&theme.normal),
            command: parse_hex(&theme.command),
            comment: parse_hex(&theme.comment),
            bracket: parse_hex(&theme.bracket),
            math: parse_hex(&theme.math),
            label: parse_hex(&theme.label),
        }
    }
}

#[inline]
fn append_merged(
    job: &mut egui::text::LayoutJob,
    line: &str,
    pending_range: &mut Option<(usize, usize, egui::Color32)>,
    start: usize,
    end: usize,
    color: egui::Color32,
    font: &egui::FontId,
) {
    if start >= end {
        return;
    }
    if let Some((p_start, p_end, p_color)) = pending_range {
        if *p_color == color && *p_end == start {
            *p_end = end;
            return;
        }
        job.append(
            &line[*p_start..*p_end],
            0.0,
            egui::TextFormat::simple(font.clone(), *p_color),
        );
    }
    *pending_range = Some((start, end, color));
}

#[inline]
fn flush_pending(
    job: &mut egui::text::LayoutJob,
    line: &str,
    pending_range: &mut Option<(usize, usize, egui::Color32)>,
    font: &egui::FontId,
) {
    if let Some((p_start, p_end, p_color)) = pending_range.take() {
        job.append(
            &line[p_start..p_end],
            0.0,
            egui::TextFormat::simple(font.clone(), p_color),
        );
    }
}

/// Highlights a single line (without trailing `\n` or `\r\n`) using `start_state`,
/// returning the `LayoutJob` wrapped at `wrap_width` and the resulting `LexerState`.
pub fn highlight_latex_line(
    line: &str,
    start_state: LexerState,
    font_size: f32,
    wrap_width: f32,
    colors: &SyntaxColors,
    label_cmds: &HashSet<String>,
) -> (egui::text::LayoutJob, LexerState) {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let font = egui::FontId::monospace(font_size);

    if line.is_empty() {
        return (job, start_state);
    }

    let mut state = start_state;
    let mut pending: Option<(usize, usize, egui::Color32)> = None;
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        let ch = line[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();

        match state {
            LexerState::Normal => {
                if ch == '%' {
                    append_merged(&mut job, line, &mut pending, i, len, colors.comment, &font);
                    i = len;
                } else if ch == '\\' {
                    let cmd_start = i;
                    i += ch_len;
                    if i < len {
                        let next = line[i..].chars().next().unwrap();
                        if next.is_alphabetic() || next == '@' {
                            i += next.len_utf8();
                            while i < len {
                                let c = line[i..].chars().next().unwrap();
                                if c.is_alphabetic() || c == '@' {
                                    i += c.len_utf8();
                                } else {
                                    break;
                                }
                            }
                            if i < len && bytes[i] == b'*' {
                                i += 1;
                                let cmd = &line[cmd_start..i];
                                append_merged(
                                    &mut job,
                                    line,
                                    &mut pending,
                                    cmd_start,
                                    i,
                                    colors.command,
                                    &font,
                                );
                                if cmd == "\\verb*" {
                                    state = LexerState::VerbatimCmdWait;
                                }
                            } else {
                                let cmd = &line[cmd_start..i];
                                append_merged(
                                    &mut job,
                                    line,
                                    &mut pending,
                                    cmd_start,
                                    i,
                                    colors.command,
                                    &font,
                                );
                                if cmd == "\\verb" {
                                    state = LexerState::VerbatimCmdWait;
                                } else if cmd == "\\begin" {
                                    state = LexerState::EnvNameWait(true);
                                } else if cmd == "\\end" {
                                    state = LexerState::EnvNameWait(false);
                                } else if label_cmds.contains(cmd) {
                                    state = LexerState::LabelWait;
                                }
                            }
                        } else if next == '[' {
                            i += 1;
                            append_merged(
                                &mut job,
                                line,
                                &mut pending,
                                cmd_start,
                                i,
                                colors.math,
                                &font,
                            );
                            state = LexerState::DisplayMath;
                        } else {
                            i += next.len_utf8();
                            append_merged(
                                &mut job,
                                line,
                                &mut pending,
                                cmd_start,
                                i,
                                colors.command,
                                &font,
                            );
                        }
                    } else {
                        append_merged(
                            &mut job,
                            line,
                            &mut pending,
                            cmd_start,
                            i,
                            colors.command,
                            &font,
                        );
                    }
                } else if ch == '$' {
                    if i + 1 < len && bytes[i + 1] == b'$' {
                        append_merged(&mut job, line, &mut pending, i, i + 2, colors.math, &font);
                        i += 2;
                        state = LexerState::DisplayMath;
                    } else {
                        append_merged(&mut job, line, &mut pending, i, i + 1, colors.math, &font);
                        i += 1;
                        state = LexerState::InlineMath;
                    }
                } else if matches!(ch, '{' | '}' | '[' | ']') {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.bracket,
                        &font,
                    );
                    i += ch_len;
                } else {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.normal,
                        &font,
                    );
                    i += ch_len;
                }
            }
            LexerState::InlineMath => {
                if ch == '\\' && i + 1 < len {
                    let next_len = line[i + 1..].chars().next().unwrap().len_utf8();
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + 1 + next_len,
                        colors.math,
                        &font,
                    );
                    i += 1 + next_len;
                } else if ch == '$' {
                    append_merged(&mut job, line, &mut pending, i, i + 1, colors.math, &font);
                    i += 1;
                    state = LexerState::Normal;
                } else {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.math,
                        &font,
                    );
                    i += ch_len;
                }
            }
            LexerState::DisplayMath => {
                if ch == '\\' && i + 1 < len && bytes[i + 1] == b']' {
                    append_merged(&mut job, line, &mut pending, i, i + 2, colors.math, &font);
                    i += 2;
                    state = LexerState::Normal;
                } else if ch == '\\' && i + 1 < len {
                    let next_len = line[i + 1..].chars().next().unwrap().len_utf8();
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + 1 + next_len,
                        colors.math,
                        &font,
                    );
                    i += 1 + next_len;
                } else if ch == '$' && i + 1 < len && bytes[i + 1] == b'$' {
                    append_merged(&mut job, line, &mut pending, i, i + 2, colors.math, &font);
                    i += 2;
                    state = LexerState::Normal;
                } else {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.math,
                        &font,
                    );
                    i += ch_len;
                }
            }
            LexerState::VerbatimCmdWait => {
                if ch == '*' {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + 1,
                        colors.command,
                        &font,
                    );
                    i += 1;
                } else if ch.is_whitespace() {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.normal,
                        &font,
                    );
                    i += ch_len;
                } else {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.bracket,
                        &font,
                    );
                    i += ch_len;
                    state = LexerState::VerbatimCmd(ch);
                }
            }
            LexerState::VerbatimCmd(delim) => {
                if ch == delim {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.bracket,
                        &font,
                    );
                    state = LexerState::Normal;
                } else {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.math,
                        &font,
                    );
                }
                i += ch_len;
            }
            LexerState::EnvNameWait(is_begin) => {
                if ch.is_whitespace() {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.normal,
                        &font,
                    );
                    i += ch_len;
                } else if ch == '{' {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + 1,
                        colors.bracket,
                        &font,
                    );
                    i += 1;
                    state = LexerState::EnvName(is_begin);
                } else {
                    state = LexerState::Normal;
                }
            }
            LexerState::EnvName(is_begin) => {
                let name_start = i;
                while i < len {
                    let c = line[i..].chars().next().unwrap();
                    if matches!(c, '}' | '\\' | '{') {
                        break;
                    }
                    i += c.len_utf8();
                }
                let env_name = &line[name_start..i];
                if i < len && bytes[i] == b'}' {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        name_start,
                        i,
                        colors.command,
                        &font,
                    );
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + 1,
                        colors.bracket,
                        &font,
                    );
                    i += 1;
                    if is_begin && matches!(env_name, "verbatim" | "lstlisting" | "minted") {
                        state = LexerState::VerbatimBlock;
                    } else {
                        state = LexerState::Normal;
                    }
                } else {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        name_start,
                        i,
                        colors.normal,
                        &font,
                    );
                    state = LexerState::Normal;
                }
            }
            LexerState::VerbatimBlock => {
                let ends = ["\\end{verbatim}", "\\end{lstlisting}", "\\end{minted}"];
                let mut earliest: Option<(usize, &str)> = None;
                for pat in ends {
                    if let Some(rel) = line[i..].find(pat) {
                        let abs = i + rel;
                        if earliest.is_none_or(|(best, _)| abs < best) {
                            earliest = Some((abs, pat));
                        }
                    }
                }
                if let Some((end_pos, pat)) = earliest {
                    append_merged(&mut job, line, &mut pending, i, end_pos, colors.math, &font);
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        end_pos,
                        end_pos + 4,
                        colors.command,
                        &font,
                    );
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        end_pos + 4,
                        end_pos + 5,
                        colors.bracket,
                        &font,
                    );
                    let env_end = end_pos + pat.len() - 1;
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        end_pos + 5,
                        env_end,
                        colors.command,
                        &font,
                    );
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        env_end,
                        env_end + 1,
                        colors.bracket,
                        &font,
                    );
                    i = end_pos + pat.len();
                    state = LexerState::Normal;
                } else {
                    append_merged(&mut job, line, &mut pending, i, len, colors.math, &font);
                    i = len;
                }
            }
            LexerState::LabelWait => {
                if ch.is_whitespace() {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.normal,
                        &font,
                    );
                    i += ch_len;
                } else if ch == '[' {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + 1,
                        colors.bracket,
                        &font,
                    );
                    i += 1;
                    state = LexerState::LabelOptArg;
                } else if ch == '{' {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + 1,
                        colors.bracket,
                        &font,
                    );
                    i += 1;
                    state = LexerState::LabelBody;
                } else {
                    state = LexerState::Normal;
                }
            }
            LexerState::LabelOptArg => {
                if ch == ']' {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + 1,
                        colors.bracket,
                        &font,
                    );
                    state = LexerState::LabelWait;
                } else {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.normal,
                        &font,
                    );
                }
                i += ch_len;
            }
            LexerState::LabelBody => {
                if ch == '}' {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + 1,
                        colors.bracket,
                        &font,
                    );
                    state = LexerState::Normal;
                } else if ch == ',' || ch.is_whitespace() {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.normal,
                        &font,
                    );
                } else {
                    append_merged(
                        &mut job,
                        line,
                        &mut pending,
                        i,
                        i + ch_len,
                        colors.label,
                        &font,
                    );
                }
                i += ch_len;
            }
        }
    }

    flush_pending(&mut job, line, &mut pending, &font);

    // Single-line transient states don't leak across newlines.
    let end_state = match state {
        LexerState::EnvNameWait(_)
        | LexerState::EnvName(_)
        | LexerState::VerbatimCmdWait
        | LexerState::VerbatimCmd(_) => LexerState::Normal,
        other => other,
    };

    (job, end_state)
}
