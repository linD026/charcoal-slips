//! Lightweight, theme-aware Markdown renderer built on `egui::text::LayoutJob`.
//!
//! Supports headings (`#`–`######`), fenced code blocks, recursive/nested
//! blockquotes (`>`, `>>`), nested unordered (`-`, `*`, `+`) and ordered
//! (`1.`, `1)`) lists with painted vector bullets, task checkboxes (`[ ]`/`[x]`),
//! horizontal rules, and inline `**bold**`, `*italic*`, `` `code` ``, and
//! `~~strikethrough~~` spans without external dependencies.

use eframe::egui;
use eframe::egui::text::LayoutJob;

/// Maximum blockquote recursion depth to guard against pathological input.
const MAX_QUOTE_DEPTH: usize = 6;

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

/// Parsed list marker kind for an unordered, ordered, or task list item.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ListMarker<'a> {
    Bullet,
    Ordered(&'a str),
    Task { checked: bool },
}

/// Parsed list item with its indentation width (tabs expanded to 4 spaces).
#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedListItem<'a> {
    indent_spaces: usize,
    marker: ListMarker<'a>,
    text: &'a str,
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
                job.append(s, 0.0, egui::TextFormat::simple(prop.clone(), style.body));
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

/// Parses a Markdown heading prefix (`# `..`###### `), returning `(level, rest)`.
fn parse_heading(trimmed: &str) -> Option<(usize, &str)> {
    let level = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&level) && trimmed.as_bytes().get(level) == Some(&b' ') {
        return Some((level, trimmed[level + 1..].trim()));
    }
    None
}

/// Parses an ordered list prefix (`1. ` or `1) `), returning `(marker, rest)`.
fn parse_ordered_item(trimmed: &str) -> Option<(&str, &str)> {
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0
        && matches!(trimmed.as_bytes().get(digits), Some(b'.' | b')'))
        && trimmed.as_bytes().get(digits + 1) == Some(&b' ')
    {
        return Some((&trimmed[..digits + 1], trimmed[digits + 2..].trim()));
    }
    None
}

/// Strips exactly one leading blockquote marker (`> ` or `>`), preserving any nested `>`.
fn strip_blockquote_line(raw: &str) -> Option<&str> {
    let rest = raw.trim_start().strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// Measures leading indentation (tabs count as 4 spaces) and returns `(spaces, remainder)`.
fn split_leading_indent(raw: &str) -> (usize, &str) {
    let mut spaces = 0usize;
    let mut byte_idx = 0usize;
    for ch in raw.chars() {
        match ch {
            ' ' => {
                spaces += 1;
                byte_idx += 1;
            }
            '\t' => {
                spaces += 4;
                byte_idx += 1;
            }
            _ => break,
        }
    }
    (spaces, &raw[byte_idx..])
}

/// Parses an unordered (`-`, `*`, `+`), task (`- [ ]`/`- [x]`), or ordered (`1.`, `1)`) item
/// while preserving its leading indentation for nested list rendering.
fn parse_list_item(raw: &str) -> Option<ParsedListItem<'_>> {
    let (indent_spaces, rest) = split_leading_indent(raw);

    if let Some(after) = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .or_else(|| rest.strip_prefix("+ "))
    {
        if let Some(task_text) = after.strip_prefix("[ ] ") {
            return Some(ParsedListItem {
                indent_spaces,
                marker: ListMarker::Task { checked: false },
                text: task_text.trim(),
            });
        }
        if let Some(task_text) = after
            .strip_prefix("[x] ")
            .or_else(|| after.strip_prefix("[X] "))
        {
            return Some(ParsedListItem {
                indent_spaces,
                marker: ListMarker::Task { checked: true },
                text: task_text.trim(),
            });
        }
        return Some(ParsedListItem {
            indent_spaces,
            marker: ListMarker::Bullet,
            text: after.trim(),
        });
    }

    if let Some((marker, text)) = parse_ordered_item(rest) {
        return Some(ParsedListItem {
            indent_spaces,
            marker: ListMarker::Ordered(marker),
            text,
        });
    }

    None
}

/// Paints a crisp vector bullet whose shape varies by nesting depth (no missing font glyphs).
fn paint_list_bullet(ui: &mut egui::Ui, level: usize, font_size: f32, color: egui::Color32) {
    let size = font_size * 0.95;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, size), egui::Sense::hover());
    let center = egui::pos2(rect.center().x, rect.top() + font_size * 0.52);
    let painter = ui.painter();
    match level {
        0 => painter.circle_filled(center, 2.6, color),
        1 => painter.circle_stroke(center, 2.6, egui::Stroke::new(1.3, color)),
        _ => painter.rect_filled(
            egui::Rect::from_center_size(center, egui::vec2(4.4, 4.4)),
            0.5,
            color,
        ),
    };
}

/// Paints a compact task-list checkbox (`[ ]` / `[x]`).
fn paint_task_checkbox(
    ui: &mut egui::Ui,
    checked: bool,
    font_size: f32,
    style: &MarkdownStyle,
) {
    let box_sz = (font_size * 0.85).clamp(11.0, 15.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(box_sz + 2.0, font_size), egui::Sense::hover());
    let box_rect = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, rect.top() + font_size * 0.52),
        egui::vec2(box_sz, box_sz),
    );
    let painter = ui.painter();
    if checked {
        painter.rect_filled(box_rect, 2.5, style.accent);
        let p1 = egui::pos2(box_rect.left() + box_sz * 0.22, box_rect.center().y);
        let p2 = egui::pos2(
            box_rect.left() + box_sz * 0.44,
            box_rect.bottom() - box_sz * 0.22,
        );
        let p3 = egui::pos2(
            box_rect.right() - box_sz * 0.2,
            box_rect.top() + box_sz * 0.24,
        );
        painter.line_segment([p1, p2], egui::Stroke::new(1.6, style.block_bg));
        painter.line_segment([p2, p3], egui::Stroke::new(1.6, style.block_bg));
    } else {
        painter.rect(
            box_rect,
            2.5,
            style.block_bg,
            egui::Stroke::new(1.2, style.muted),
        );
    }
}

/// Renders Markdown blocks into `ui` using theme colors and proper word wrapping.
pub fn render_markdown(ui: &mut egui::Ui, text: &str, style: &MarkdownStyle) {
    render_markdown_inner(ui, text, style, 0);
}

fn render_markdown_inner(ui: &mut egui::Ui, text: &str, style: &MarkdownStyle, quote_depth: usize) {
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
                        ui.label(egui::RichText::new(lang).monospace().color(style.muted));
                        ui.add_space(2.0);
                    }
                    let code = code_lines.join("\n");
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(code)
                                .font(egui::FontId::monospace((style.font_size - 0.5).max(11.0)))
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

        // Heading (# .. ######).
        if let Some((level, rest)) = parse_heading(trimmed) {
            let bump = match level {
                1 => 4.5,
                2 => 3.0,
                3 => 1.8,
                4 => 0.8,
                _ => 0.0,
            };
            ui.add_space(if level <= 2 { 5.0 } else { 3.0 });
            let job = inline_markdown_job(rest, style, style.font_size + bump);
            ui.add(egui::Label::new(job).wrap(true));
            ui.add_space(2.0);
            i += 1;
            continue;
        }

        // Blockquote (> ..., supporting nested >> and inner Markdown blocks).
        if strip_blockquote_line(raw).is_some() {
            let mut quote_lines = Vec::new();
            while i < lines.len()
                && let Some(q) = strip_blockquote_line(lines[i])
            {
                quote_lines.push(q);
                i += 1;
            }
            let joined = quote_lines.join("\n");
            let bar_color = if quote_depth == 0 {
                style.accent
            } else {
                style.muted
            };
            let frame_resp = egui::Frame::none()
                .fill(style.block_bg)
                .rounding(egui::Rounding {
                    nw: 0.0,
                    ne: 4.0,
                    sw: 0.0,
                    se: 4.0,
                })
                .inner_margin(egui::Margin {
                    left: 12.0,
                    right: 8.0,
                    top: 5.0,
                    bottom: 5.0,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if quote_depth < MAX_QUOTE_DEPTH {
                        let inner_style = MarkdownStyle {
                            body: style.muted.linear_multiply(1.15),
                            ..*style
                        };
                        render_markdown_inner(ui, &joined, &inner_style, quote_depth + 1);
                    } else {
                        let job = inline_markdown_job(&joined, style, style.font_size);
                        ui.add(egui::Label::new(job).wrap(true));
                    }
                });
            // Draw the left accent bar *after* layout so height always matches wrapped content.
            let r = frame_resp.response.rect;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 3.0, r.bottom())),
                1.0,
                bar_color,
            );
            ui.add_space(4.0);
            continue;
        }

        // Unordered, ordered, and task lists (preserving nested indentation levels).
        if parse_list_item(raw).is_some() {
            let mut indent_stack: Vec<usize> = Vec::new();
            while i < lines.len()
                && let Some(item) = parse_list_item(lines[i])
            {
                let level = match indent_stack.last().copied() {
                    None => {
                        indent_stack.push(item.indent_spaces);
                        0
                    }
                    Some(top) if item.indent_spaces > top => {
                        indent_stack.push(item.indent_spaces);
                        indent_stack.len() - 1
                    }
                    Some(top) if item.indent_spaces == top => indent_stack.len() - 1,
                    Some(_) => {
                        while indent_stack.last().is_some_and(|&ind| ind > item.indent_spaces) {
                            indent_stack.pop();
                        }
                        if indent_stack.last().copied() != Some(item.indent_spaces) {
                            indent_stack.push(item.indent_spaces);
                        }
                        indent_stack.len().saturating_sub(1)
                    }
                };
                let level = level.min(6);
                let left_pad = 6.0 + level as f32 * 18.0;

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.add_space(left_pad);
                    match item.marker {
                        ListMarker::Bullet => {
                            paint_list_bullet(ui, level, style.font_size, style.accent);
                        }
                        ListMarker::Ordered(marker) => {
                            ui.label(
                                egui::RichText::new(marker)
                                    .size(style.font_size)
                                    .strong()
                                    .color(style.accent),
                            );
                        }
                        ListMarker::Task { checked } => {
                            paint_task_checkbox(ui, checked, style.font_size, style);
                        }
                    }
                    // Wrap continuation lines cleanly at the text column rather than under the marker.
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        let job = inline_markdown_job(item.text, style, style.font_size);
                        ui.add(egui::Label::new(job).wrap(true));
                    });
                });
                ui.add_space(1.5);
                i += 1;
            }
            ui.add_space(2.0);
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
        assert_eq!(parse_heading("###### Deep"), Some((6, "Deep")));
        assert_eq!(parse_heading("#NoSpace"), None);
        assert_eq!(
            parse_ordered_item("12. Item text"),
            Some(("12.", "Item text"))
        );
        assert_eq!(parse_ordered_item("2) Paren item"), Some(("2)", "Paren item")));
        assert_eq!(parse_ordered_item("12.NoSpace"), None);
        assert!(is_hr("---"));
        assert!(is_hr("***"));
        assert!(!is_hr("--"));
    }

    #[test]
    fn strips_single_blockquote_level_and_preserves_nesting() {
        assert_eq!(strip_blockquote_line("> hello"), Some("hello"));
        assert_eq!(strip_blockquote_line(">> nested"), Some("> nested"));
        assert_eq!(strip_blockquote_line("> > spaced"), Some("> spaced"));
        assert_eq!(strip_blockquote_line("  >"), Some(""));
        assert_eq!(strip_blockquote_line("plain text"), None);
    }

    #[test]
    fn parses_nested_bullets_ordered_and_task_items() {
        assert_eq!(
            parse_list_item("- Top"),
            Some(ParsedListItem {
                indent_spaces: 0,
                marker: ListMarker::Bullet,
                text: "Top",
            })
        );
        assert_eq!(
            parse_list_item("  * Child"),
            Some(ParsedListItem {
                indent_spaces: 2,
                marker: ListMarker::Bullet,
                text: "Child",
            })
        );
        assert_eq!(
            parse_list_item("\t+ Tabbed"),
            Some(ParsedListItem {
                indent_spaces: 4,
                marker: ListMarker::Bullet,
                text: "Tabbed",
            })
        );
        assert_eq!(
            parse_list_item("  - [x] Done task"),
            Some(ParsedListItem {
                indent_spaces: 2,
                marker: ListMarker::Task { checked: true },
                text: "Done task",
            })
        );
        assert_eq!(
            parse_list_item("    1. Nested numbered"),
            Some(ParsedListItem {
                indent_spaces: 4,
                marker: ListMarker::Ordered("1."),
                text: "Nested numbered",
            })
        );
    }

    #[test]
    fn renders_nested_blockquotes_and_lists_without_panicking() {
        let ctx = egui::Context::default();
        let style = MarkdownStyle {
            font_size: 14.0,
            body: egui::Color32::WHITE,
            muted: egui::Color32::GRAY,
            heading: egui::Color32::WHITE,
            accent: egui::Color32::LIGHT_BLUE,
            code_fg: egui::Color32::YELLOW,
            code_bg: egui::Color32::DARK_GRAY,
            block_bg: egui::Color32::BLACK,
            border: egui::Color32::GRAY,
        };
        let md = "\
> Outer quote
> > Nested quote
> - Quote bullet
>   - Nested quote bullet

- Level 0
  - Level 1
    - Level 2
  1. Ordered child
  - [x] Checked
  - [ ] Unchecked
";
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_markdown(ui, md, &style);
            });
        });
    }
}
