//! Lightweight, theme-aware Markdown renderer built on `egui::text::LayoutJob`.
//!
//! Supports headings, fenced code blocks, blockquotes, bullet/numbered lists, horizontal
//! rules, and inline `**bold**`, `*italic*`, `` `code` ``, and `~~strikethrough~~` spans
//! without external dependencies.

use eframe::egui;
use eframe::egui::text::LayoutJob;

/// Color and typography configuration passed to [`render_markdown`].
#[derive(Clone, Copy, Debug)]
pub struct MarkdownStyle {
    pub font_size: f32,
    pub body: egui::Color32,
    pub muted: egui::Color32,
    pub heading: egui::Color32,
    pub accent: egui::Color32,
    pub code_fg: egui::Color32,
    pub code_bg: egui::Color32,
    pub block_bg: egui::Color32,
    pub border: egui::Color32,
}

/// One inline formatting span extracted from a single line of Markdown text.
#[derive(Clone, Debug, PartialEq, Eq)]
enum InlineSpan<'a> {
    Plain(&'a str),
    Bold(&'a str),
    Italic(&'a str),
    Code(&'a str),
    Strike(&'a str),
}

fn flush_plain<'a>(spans: &mut Vec<InlineSpan<'a>>, input: &'a str, start: usize, end: usize) {
    if start < end {
        spans.push(InlineSpan::Plain(&input[start..end]));
    }
}

/// Parses inline `**bold**`, `*italic*`, `` `code` ``, and `~~strikethrough~~` spans.
fn parse_inline_spans(input: &str) -> Vec<InlineSpan<'_>> {
    let mut spans = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut plain_start = 0;

    while i < bytes.len() {
        // Inline code: `...`
        if bytes[i] == b'`'
            && let Some(rel_end) = input[i + 1..].find('`')
        {
            flush_plain(&mut spans, input, plain_start, i);
            let inner_end = i + 1 + rel_end;
            spans.push(InlineSpan::Code(&input[i + 1..inner_end]));
            i = inner_end + 1;
            plain_start = i;
            continue;
        }

        // Bold: **...** or __...__
        if i + 1 < bytes.len() && (bytes[i] == b'*' || bytes[i] == b'_') && bytes[i + 1] == bytes[i]
        {
            let marker = if bytes[i] == b'*' { "**" } else { "__" };
            if let Some(rel_end) = input[i + 2..].find(marker)
                && rel_end > 0
            {
                flush_plain(&mut spans, input, plain_start, i);
                let inner_end = i + 2 + rel_end;
                spans.push(InlineSpan::Bold(&input[i + 2..inner_end]));
                i = inner_end + 2;
                plain_start = i;
                continue;
            }
        }

        // Strikethrough: ~~...~~
        if i + 1 < bytes.len()
            && bytes[i] == b'~'
            && bytes[i + 1] == b'~'
            && let Some(rel_end) = input[i + 2..].find("~~")
            && rel_end > 0
        {
            flush_plain(&mut spans, input, plain_start, i);
            let inner_end = i + 2 + rel_end;
            spans.push(InlineSpan::Strike(&input[i + 2..inner_end]));
            i = inner_end + 2;
            plain_start = i;
            continue;
        }

        // Italic: *...* (avoid breaking on unmatched leading spaces like `* list`).
        if bytes[i] == b'*'
            && i + 1 < bytes.len()
            && !bytes[i + 1].is_ascii_whitespace()
            && let Some(rel_end) = input[i + 1..].find('*')
            && rel_end > 0
        {
            let inner = &input[i + 1..i + 1 + rel_end];
            if !inner.ends_with(char::is_whitespace) {
                flush_plain(&mut spans, input, plain_start, i);
                spans.push(InlineSpan::Italic(inner));
                i = i + 1 + rel_end + 1;
                plain_start = i;
                continue;
            }
        }

        // Advance one UTF-8 character safely.
        let step = input[i..].chars().next().map_or(1, char::len_utf8);
        i += step;
    }

    flush_plain(&mut spans, input, plain_start, input.len());
    spans
}

/// Builds a wrapped [`LayoutJob`] for one line of inline Markdown.
pub fn inline_markdown_job(text: &str, style: &MarkdownStyle, size: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let prop = egui::FontId::proportional(size);
    let mono = egui::FontId::monospace((size - 0.5).max(11.0));

    for span in parse_inline_spans(text) {
        match span {
            InlineSpan::Plain(s) => {
                job.append(
                    s,
                    0.0,
                    egui::TextFormat::simple(prop.clone(), style.body),
                );
            }
            InlineSpan::Bold(s) => {
                let mut fmt = egui::TextFormat::simple(prop.clone(), style.heading);
                fmt.extra_letter_spacing = 0.15;
                job.append(s, 0.0, fmt);
            }
            InlineSpan::Italic(s) => {
                let mut fmt = egui::TextFormat::simple(prop.clone(), style.body);
                fmt.italics = true;
                job.append(s, 0.0, fmt);
            }
            InlineSpan::Code(s) => {
                let mut fmt = egui::TextFormat::simple(mono.clone(), style.code_fg);
                fmt.background = style.code_bg;
                job.append(s, 0.0, fmt);
            }
            InlineSpan::Strike(s) => {
                let mut fmt = egui::TextFormat::simple(prop.clone(), style.muted);
                fmt.strikethrough = egui::Stroke::new(1.0, style.muted);
                job.append(s, 0.0, fmt);
            }
        }
    }
    job
}

/// Checks if a trimmed line is a horizontal rule (`---`, `***`, `___`).
fn is_hr(trimmed: &str) -> bool {
    if trimmed.len() < 3 {
        return false;
    }
    let ch = trimmed.as_bytes()[0];
    if !matches!(ch, b'-' | b'*' | b'_') {
        return false;
    }
    trimmed.bytes().all(|b| b == ch || b == b' ')
}

/// Parses a Markdown heading prefix (`# `..`#### `), returning `(level, rest)`.
fn parse_heading(trimmed: &str) -> Option<(usize, &str)> {
    let level = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=4).contains(&level)
        && trimmed.as_bytes().get(level) == Some(&b' ')
    {
        return Some((level, trimmed[level + 1..].trim()));
    }
    None
}

/// Parses an ordered list prefix (`1. `), returning `(marker, rest)`.
fn parse_ordered_item(trimmed: &str) -> Option<(&str, &str)> {
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0
        && trimmed.as_bytes().get(digits) == Some(&b'.')
        && trimmed.as_bytes().get(digits + 1) == Some(&b' ')
    {
        return Some((&trimmed[..digits + 1], trimmed[digits + 2..].trim()));
    }
    None
}

/// Renders Markdown blocks into `ui` using theme colors and proper word wrapping.
pub fn render_markdown(ui: &mut egui::Ui, text: &str, style: &MarkdownStyle) {
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();

        // Blank line -> compact vertical spacing.
        if trimmed.is_empty() {
            ui.add_space(4.0);
            i += 1;
            continue;
        }

        // Fenced code block: ```lang ... ```
        if let Some(lang) = trimmed.strip_prefix("```") {
            let lang = lang.trim();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1; // consume closing ```
            }
            egui::Frame::none()
                .fill(style.block_bg)
                .stroke(egui::Stroke::new(1.0, style.border))
                .rounding(6.0)
                .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if !lang.is_empty() {
                        ui.label(
                            egui::RichText::new(lang)
                                .monospace()
                                .color(style.muted),
                        );
                        ui.add_space(2.0);
                    }
                    let code = code_lines.join("\n");
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(code)
                                .font(egui::FontId::monospace(
                                    (style.font_size - 0.5).max(11.0),
                                ))
                                .color(style.code_fg),
                        )
                        .wrap(true),
                    );
                });
            ui.add_space(4.0);
            continue;
        }

        // Horizontal rule.
        if is_hr(trimmed) {
            ui.separator();
            i += 1;
            continue;
        }

        // Heading (# .. ####).
        if let Some((level, rest)) = parse_heading(trimmed) {
            let bump = match level {
                1 => 4.0,
                2 => 2.5,
                3 => 1.5,
                _ => 0.5,
            };
            ui.add_space(if level <= 2 { 5.0 } else { 3.0 });
            let job = inline_markdown_job(rest, style, style.font_size + bump);
            ui.add(egui::Label::new(job).wrap(true));
            ui.add_space(2.0);
            i += 1;
            continue;
        }

        // Blockquote (> ...).
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let q = lines[i].trim_start().trim_start_matches('>').trim_start();
                quote_lines.push(q);
                i += 1;
            }
            egui::Frame::none()
                .fill(style.block_bg)
                .inner_margin(egui::Margin {
                    left: 10.0,
                    right: 8.0,
                    top: 4.0,
                    bottom: 4.0,
                })
                .show(ui, |ui| {
                    let rect = ui.max_rect();
                    ui.painter().line_segment(
                        [
                            egui::pos2(rect.left() - 6.0, rect.top()),
                            egui::pos2(rect.left() - 6.0, rect.bottom()),
                        ],
                        egui::Stroke::new(3.0, style.accent),
                    );
                    let joined = quote_lines.join("\n");
                    let job = inline_markdown_job(&joined, style, style.font_size);
                    ui.add(egui::Label::new(job).wrap(true));
                });
            ui.add_space(3.0);
            continue;
        }

        // Unordered bullet item (- item / * item).
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            ui.horizontal_top(|ui| {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("•")
                        .size(style.font_size)
                        .strong()
                        .color(style.accent),
                );
                let job = inline_markdown_job(rest.trim(), style, style.font_size);
                ui.add(egui::Label::new(job).wrap(true));
            });
            i += 1;
            continue;
        }

        // Ordered list item (1. item).
        if let Some((marker, rest)) = parse_ordered_item(trimmed) {
            ui.horizontal_top(|ui| {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(marker)
                        .size(style.font_size)
                        .strong()
                        .color(style.accent),
                );
                let job = inline_markdown_job(rest, style, style.font_size);
                ui.add(egui::Label::new(job).wrap(true));
            });
            i += 1;
            continue;
        }

        // Regular paragraph line.
        let job = inline_markdown_job(trimmed, style, style.font_size);
        ui.add(egui::Label::new(job).wrap(true));
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_bold_italic_code_and_strike() {
        let spans = parse_inline_spans("Use **bold**, *italic*, `\\cite{a}`, and ~~old~~.");
        assert_eq!(
            spans,
            vec![
                InlineSpan::Plain("Use "),
                InlineSpan::Bold("bold"),
                InlineSpan::Plain(", "),
                InlineSpan::Italic("italic"),
                InlineSpan::Plain(", "),
                InlineSpan::Code("\\cite{a}"),
                InlineSpan::Plain(", and "),
                InlineSpan::Strike("old"),
                InlineSpan::Plain("."),
            ]
        );
    }

    #[test]
    fn parses_headings_ordered_items_and_hr() {
        assert_eq!(parse_heading("## Section"), Some((2, "Section")));
        assert_eq!(parse_heading("#NoSpace"), None);
        assert_eq!(parse_ordered_item("12. Item text"), Some(("12.", "Item text")));
        assert_eq!(parse_ordered_item("12.NoSpace"), None);
        assert!(is_hr("---"));
        assert!(is_hr("***"));
        assert!(!is_hr("--"));
    }
}
