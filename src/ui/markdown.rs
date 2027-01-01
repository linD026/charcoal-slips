//! Lightweight, theme-aware Markdown renderer built on `egui::text::LayoutJob`.
//!
//! Supports headings (`#`–`######`), fenced code blocks, display math (`$$...$$`,
//! `\[...\]`) and inline math (`$...$`), recursive/nested blockquotes (`>`, `>>`),
//! nested unordered (`-`, `*`, `+`) and ordered (`1.`, `1)`) lists with painted
//! vector bullets and indented continuation blocks (code blocks, blockquotes,
//! math, tables, and prose), task checkboxes (`[ ]`/`[x]`), GFM pipe tables
//! (`| h | ... |`), horizontal rules, clickable `[label](url)` links with URL
//! hover cards, and inline `**bold**`, `*italic*`, `` `code` ``, and
//! `~~strikethrough~~` spans without external dependencies.

use eframe::egui;
use eframe::egui::text::LayoutJob;
use std::borrow::Cow;

/// Maximum blockquote recursion depth to guard against pathological input.
const MAX_QUOTE_DEPTH: usize = 6;
/// Maximum list recursion depth to guard against pathological input.
const MAX_LIST_DEPTH: usize = 6;

/// Color and typography configuration passed to [`render_markdown`].
#[derive(Clone, Copy, Debug)]
pub struct MarkdownStyle {
    pub font_size: f32,
    pub body: egui::Color32,
    pub muted: egui::Color32,
    pub h1: egui::Color32,
    pub heading: egui::Color32,
    pub bold: egui::Color32,
    pub accent: egui::Color32,
    pub nested_accent: egui::Color32,
    pub quote_accent: egui::Color32,
    pub quote_bg: egui::Color32,
    pub code_fg: egui::Color32,
    pub code_bg: egui::Color32,
    pub block_bg: egui::Color32,
    pub border: egui::Color32,
    pub table_header_bg: egui::Color32,
    pub table_stripe_bg: egui::Color32,
    pub link: egui::Color32,
}

/// One inline formatting span extracted from a single line of Markdown text.
#[derive(Clone, Debug, PartialEq, Eq)]
enum InlineSpan<'a> {
    Plain(&'a str),
    Bold(&'a str),
    Italic(&'a str),
    Code(&'a str),
    Strike(&'a str),
    Math(&'a str),
    Link { label: &'a str, url: &'a str },
}

/// Security and presentation classification for a parsed `[label](url)` destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkKind {
    Web,
    Mailto,
    Anchor,
    Relative,
    Other,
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

/// Column horizontal alignment declared by a GFM table delimiter row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TableAlign {
    Left,
    Center,
    Right,
}

/// Parsed GFM pipe table ready for wrapped column rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedTable<'a> {
    headers: Vec<Cow<'a, str>>,
    alignments: Vec<TableAlign>,
    rows: Vec<Vec<Cow<'a, str>>>,
}

/// Splits one GFM table row into trimmed cells, preserving `\|` and pipes inside `` `...` ``.
fn split_table_row(raw: &str) -> Vec<Cow<'_, str>> {
    fn push_cell<'a>(out: &mut Vec<Cow<'a, str>>, slice: &'a str) {
        let trimmed = slice.trim();
        if trimmed.contains("\\|") {
            out.push(Cow::Owned(trimmed.replace("\\|", "|")));
        } else {
            out.push(Cow::Borrowed(trimmed));
        }
    }

    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix('|') {
        s = rest;
    }
    if s.ends_with('|') && !crate::utils::is_escaped_byte(s.as_bytes(), s.len() - 1) {
        s = &s[..s.len() - 1];
    }

    let mut cells = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0;
    let mut i = 0;
    let mut in_code = false;

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if bytes[i] == b'|' && !in_code && !crate::utils::is_escaped_byte(bytes, i) {
            push_cell(&mut cells, &s[start..i]);
            start = i + 1;
        }
        i += 1;
    }
    push_cell(&mut cells, &s[start..]);
    cells
}

/// Parses a GFM table delimiter row (e.g., `|---|:---:|---:|`), returning column alignments.
fn parse_table_delimiter_row(raw: &str) -> Option<Vec<TableAlign>> {
    let trimmed = raw.trim();
    if !trimmed.contains('|') || !trimmed.contains('-') {
        return None;
    }
    let cells = split_table_row(trimmed);
    if cells.is_empty() {
        return None;
    }
    let mut aligns = Vec::with_capacity(cells.len());
    for cell in cells {
        let c = cell.trim();
        if c.is_empty() {
            return None;
        }
        let left = c.starts_with(':');
        let right = c.ends_with(':');
        let inner = c
            .strip_prefix(':')
            .unwrap_or(c)
            .strip_suffix(':')
            .unwrap_or(c.strip_prefix(':').unwrap_or(c));
        if inner.is_empty() || !inner.bytes().all(|b| b == b'-') {
            return None;
        }
        let align = match (left, right) {
            (true, true) => TableAlign::Center,
            (false, true) => TableAlign::Right,
            _ => TableAlign::Left,
        };
        aligns.push(align);
    }
    Some(aligns)
}

/// Attempts to parse a GFM table starting at `lines[*idx]`, advancing `*idx` past all rows.
fn consume_table<'a>(lines: &[&'a str], idx: &mut usize) -> Option<ParsedTable<'a>> {
    if *idx + 1 >= lines.len() {
        return None;
    }
    let header_line = lines[*idx].trim();
    if !header_line.contains('|') {
        return None;
    }
    let alignments = parse_table_delimiter_row(lines[*idx + 1])?;
    let mut headers = split_table_row(header_line);
    if headers.is_empty() || headers.len() != alignments.len() {
        return None;
    }

    let col_count = alignments.len();
    headers.truncate(col_count);
    *idx += 2;

    let mut rows = Vec::new();
    while *idx < lines.len() {
        let line = lines[*idx].trim();
        if line.is_empty() || !line.contains('|') {
            break;
        }
        let mut cells = split_table_row(line);
        cells.resize_with(col_count, || Cow::Borrowed(""));
        rows.push(cells);
        *idx += 1;
    }

    Some(ParsedTable {
        headers,
        alignments,
        rows,
    })
}

/// Splits a table cell on HTML `<br>` / `<br/>` / `<br />` tags (case-insensitive)
/// outside inline backtick code spans, without allocating strings.
fn split_br_lines(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = input.as_bytes();
    let mut start = 0;
    let mut i = 0;
    let mut in_code = false;

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if !in_code
            && bytes[i] == b'<'
            && let Some(tag_len) = br_tag_len(&input[i..])
        {
            parts.push(input[start..i].trim());
            i += tag_len;
            start = i;
            continue;
        }
        i += input[i..].chars().next().map_or(1, char::len_utf8);
    }
    parts.push(input[start..].trim());
    parts
}

/// Returns the byte length of a leading `<br>`, `<br/>`, or `<br />` tag (case-insensitive).
fn br_tag_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.len() < 4 || b[0] != b'<' || !b[1..3].eq_ignore_ascii_case(b"br") {
        return None;
    }
    let mut j = 3;
    while j < b.len() && b[j].is_ascii_whitespace() {
        j += 1;
    }
    if j < b.len() && b[j] == b'/' {
        j += 1;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
    }
    (j < b.len() && b[j] == b'>').then_some(j + 1)
}

/// Computes bounded column widths summing to `avail_w`, weighted by `sqrt(max_line_chars)`.
fn compute_table_col_widths(table: &ParsedTable<'_>, avail_w: f32, min_col_w: f32) -> Vec<f32> {
    let longest_line_chars = |s: &str| {
        if s.contains('<') {
            split_br_lines(s)
                .into_iter()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(1)
        } else {
            s.chars().count()
        }
    };
    let cols = table.alignments.len();
    let mut weights = Vec::with_capacity(cols);
    for c in 0..cols {
        let mut max_chars = table
            .headers
            .get(c)
            .map_or(1, |h| longest_line_chars(h).max(1));
        for row in &table.rows {
            if let Some(cell) = row.get(c) {
                max_chars = max_chars.max(longest_line_chars(cell));
            }
        }
        // Square-root weighting gives prose columns room to breathe without starving short label columns.
        weights.push((max_chars as f32).sqrt().max(2.0));
    }
    let total_w: f32 = weights.iter().sum();
    let mut widths: Vec<f32> = weights
        .into_iter()
        .map(|w| (avail_w * (w / total_w)).max(min_col_w))
        .collect();

    // Scale down excess above `min_col_w` so columns fit `avail_w` whenever mathematically possible.
    let min_total = min_col_w * cols as f32;
    let sum: f32 = widths.iter().sum();
    if avail_w > min_total && sum > avail_w {
        let excess_avail = avail_w - min_total;
        let excess_cur = sum - min_total;
        if excess_cur > 0.0 {
            for w in &mut widths {
                *w = min_col_w + (*w - min_col_w) * (excess_avail / excess_cur);
            }
        }
    }
    widths
}

/// Renders table cell content, handling `<br>` line breaks as well as bullet (`•`, `-`, `*`, `+`),
/// task (`- [ ]`/`- [x]`), and numbered (`1.`, `1)`) items inside the cell.
fn render_table_cell_content(
    ui: &mut egui::Ui,
    text: &str,
    style: &MarkdownStyle,
    font_size: f32,
    bold: bool,
) {
    if !text.contains('<') && parse_list_item(text).is_none() {
        render_inline_markdown_styled(ui, text, style, font_size, bold);
        return;
    }

    let lines = if text.contains('<') {
        split_br_lines(text)
    } else {
        vec![text]
    };
    for (idx, line) in lines.into_iter().enumerate() {
        if idx > 0 {
            ui.add_space(1.5);
        }
        if line.is_empty() {
            ui.add_space(2.0);
            continue;
        }
        if let Some(item) = parse_list_item(line) {
            render_list_item_row(ui, &item, 0, 0.0, style, font_size, bold, None, 0, 0);
        } else {
            render_inline_markdown_styled(ui, line, style, font_size, bold);
        }
    }
}

/// Renders one unordered, ordered, or task list item row with hanging-indent text wrapping
/// and optional indented continuation blocks aligned to the item's text column.
#[allow(clippy::too_many_arguments)]
fn render_list_item_row(
    ui: &mut egui::Ui,
    item: &ParsedListItem<'_>,
    level: usize,
    left_pad: f32,
    style: &MarkdownStyle,
    font_size: f32,
    bold: bool,
    continuation_body: Option<&str>,
    quote_depth: usize,
    next_list_depth: usize,
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        if left_pad > 0.0 {
            ui.add_space(left_pad);
        }
        match item.marker {
            ListMarker::Bullet => {
                let bullet_color = if level == 0 {
                    style.accent
                } else {
                    style.nested_accent
                };
                paint_list_bullet(ui, level, font_size, bullet_color);
            }
            ListMarker::Ordered(marker) => {
                ui.label(
                    egui::RichText::new(marker)
                        .size(font_size)
                        .strong()
                        .color(style.accent),
                );
            }
            ListMarker::Task { checked } => {
                paint_task_checkbox(ui, checked, font_size, style);
            }
        }
        // Wrap continuation lines and nested blocks cleanly at the text column rather than under the marker.
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            render_inline_markdown_styled(ui, item.text, style, font_size, bold);
            if let Some(body) = continuation_body {
                ui.add_space(1.5);
                render_markdown_inner(ui, body, style, quote_depth, next_list_depth);
            }
        });
    });
}

/// Renders one row of a GFM table with exact column widths, alignment, dividers, and striping.
#[allow(clippy::too_many_arguments)]
fn render_table_row(
    ui: &mut egui::Ui,
    cells: &[Cow<'_, str>],
    col_widths: &[f32],
    alignments: &[TableAlign],
    bg: Option<egui::Color32>,
    style: &MarkdownStyle,
    cell_font_size: f32,
    is_header: bool,
) {
    let pad_x = 8.0;
    let pad_y = 5.0;
    let total_w: f32 = col_widths.iter().sum();
    let start_pos = ui.cursor().min;

    let mut cell_style = *style;
    if is_header {
        cell_style.body = style.heading;
        cell_style.bold = style.heading;
    }

    // Reserve a background slot only when filled so cell text paints above it after measuring height.
    let bg_layer = bg.map(|_| ui.painter().add(egui::Shape::Noop));
    let mut max_h = cell_font_size + pad_y * 2.0;
    let mut x = start_pos.x;

    for (c_idx, col_w) in col_widths.iter().enumerate() {
        let text = cells.get(c_idx).map_or("", Cow::as_ref);
        let align = match alignments.get(c_idx).copied().unwrap_or(TableAlign::Left) {
            TableAlign::Left => egui::Align::LEFT,
            TableAlign::Center => egui::Align::Center,
            TableAlign::Right => egui::Align::RIGHT,
        };
        let inner_w = (*col_w - pad_x * 2.0).max(20.0);
        let cell_rect = egui::Rect::from_min_size(
            egui::pos2(x + pad_x, start_pos.y + pad_y),
            egui::vec2(inner_w, cell_font_size),
        );
        let mut child_ui = ui.child_ui(cell_rect, egui::Layout::top_down(align));
        child_ui.set_width(inner_w);
        child_ui.set_max_width(inner_w);
        render_table_cell_content(&mut child_ui, text, &cell_style, cell_font_size, is_header);
        max_h = max_h.max(child_ui.min_rect().height() + pad_y * 2.0);
        x += *col_w;
    }

    let row_rect = egui::Rect::from_min_size(start_pos, egui::vec2(total_w, max_h));
    if let (Some(slot), Some(fill)) = (bg_layer, bg) {
        ui.painter()
            .set(slot, egui::Shape::rect_filled(row_rect, 0.0, fill));
    }

    let stroke = egui::Stroke::new(1.0, style.border);
    let painter = ui.painter();
    let bottom_stroke = if is_header {
        egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(
                style.accent.r(),
                style.accent.g(),
                style.accent.b(),
                153,
            ),
        )
    } else {
        stroke
    };
    painter.line_segment(
        [row_rect.left_bottom(), row_rect.right_bottom()],
        bottom_stroke,
    );

    // Internal vertical column separators.
    let mut div_x = row_rect.left();
    for col_w in col_widths.iter().take(col_widths.len().saturating_sub(1)) {
        div_x += *col_w;
        painter.line_segment(
            [
                egui::pos2(div_x, row_rect.top()),
                egui::pos2(div_x, row_rect.bottom()),
            ],
            stroke,
        );
    }

    // Advance parent cursor past the full height of the tallest wrapped cell in this row.
    ui.advance_cursor_after_rect(row_rect);
}

/// Renders a GFM pipe table bounded to the current container width (horizontal scroll if very narrow).
fn render_table(ui: &mut egui::Ui, table: &ParsedTable<'_>, style: &MarkdownStyle) {
    let cols = table.alignments.len();
    let avail_w = (ui.available_width() - 2.0).max(120.0);
    let min_col_w = 64.0_f32;
    let needs_hscroll = (cols as f32) * min_col_w > avail_w;
    let table_w = if needs_hscroll {
        (cols as f32) * min_col_w
    } else {
        avail_w
    };
    let col_widths = compute_table_col_widths(table, table_w, min_col_w);
    let cell_font_size = (style.font_size - 0.5).max(11.5);

    let paint_table = |ui: &mut egui::Ui| {
        let frame_resp = egui::Frame::none()
            .fill(style.block_bg)
            .stroke(egui::Stroke::new(1.0, style.border))
            .rounding(4.0)
            .inner_margin(0.0)
            .show(ui, |ui| {
                ui.set_width(table_w);
                ui.spacing_mut().item_spacing.y = 0.0;
                render_table_row(
                    ui,
                    &table.headers,
                    &col_widths,
                    &table.alignments,
                    Some(style.table_header_bg),
                    style,
                    cell_font_size,
                    true,
                );
                let stripe_bg = style.table_stripe_bg;
                for (r_idx, row) in table.rows.iter().enumerate() {
                    let bg = (r_idx % 2 == 1).then_some(stripe_bg);
                    render_table_row(
                        ui,
                        row,
                        &col_widths,
                        &table.alignments,
                        bg,
                        style,
                        cell_font_size,
                        false,
                    );
                }
            });
        // Re-stroke outer border on top so inner row fills do not cover its edges.
        ui.painter().rect_stroke(
            frame_resp.response.rect,
            4.0,
            egui::Stroke::new(1.0, style.border),
        );
    };

    if needs_hscroll {
        egui::ScrollArea::horizontal()
            .id_source(("md_table_hscroll", ui.next_auto_id()))
            .show(ui, |ui| paint_table(ui));
    } else {
        paint_table(ui);
    }
    ui.add_space(4.0);
}

fn flush_plain<'a>(spans: &mut Vec<InlineSpan<'a>>, input: &'a str, start: usize, end: usize) {
    if start < end {
        spans.push(InlineSpan::Plain(&input[start..end]));
    }
}

/// Parses an inline `[label](url)` Markdown link starting at `start` (the `[` byte).
/// Supports balanced nested brackets in `label`, backtick code spans inside `label`,
/// balanced parentheses or `<...>` angle brackets in `url`, and optional quoted titles.
fn parse_markdown_link(input: &str, start: usize) -> Option<(&str, &str, usize)> {
    let bytes = input.as_bytes();
    if bytes.get(start) != Some(&b'[') || crate::utils::is_escaped_byte(bytes, start) {
        return None;
    }

    let mut i = start + 1;
    let mut bracket_depth = 1usize;
    let mut in_code = false;
    let mut close_bracket = None;

    while i < bytes.len() {
        match bytes[i] {
            b'`' if !crate::utils::is_escaped_byte(bytes, i) => {
                in_code = !in_code;
            }
            b'[' if !in_code && !crate::utils::is_escaped_byte(bytes, i) => {
                bracket_depth += 1;
            }
            b']' if !in_code && !crate::utils::is_escaped_byte(bytes, i) => {
                bracket_depth -= 1;
                if bracket_depth == 0 {
                    close_bracket = Some(i);
                    break;
                }
            }
            _ => {}
        }
        i += input[i..].chars().next().map_or(1, char::len_utf8);
    }

    let close_bracket = close_bracket?;
    if bytes.get(close_bracket + 1) != Some(&b'(') {
        return None;
    }

    let mut j = close_bracket + 2;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }

    let (url, close_paren) = if bytes.get(j) == Some(&b'<') {
        let dest_start = j + 1;
        let mut k = dest_start;
        let mut dest_end = None;
        while k < bytes.len() {
            if bytes[k] == b'>' && !crate::utils::is_escaped_byte(bytes, k) {
                dest_end = Some(k);
                break;
            }
            k += input[k..].chars().next().map_or(1, char::len_utf8);
        }
        let dest_end = dest_end?;
        let mut after = dest_end + 1;
        while after < bytes.len() && bytes[after].is_ascii_whitespace() {
            after += 1;
        }
        let end_paren = find_link_closing_paren(input, after)?;
        (&input[dest_start..dest_end], end_paren)
    } else {
        let dest_start = j;
        let mut k = dest_start;
        let mut paren_depth = 0usize;
        let mut end_paren = None;
        while k < bytes.len() {
            match bytes[k] {
                b'(' if !crate::utils::is_escaped_byte(bytes, k) => {
                    paren_depth += 1;
                }
                b')' if !crate::utils::is_escaped_byte(bytes, k) => {
                    if paren_depth == 0 {
                        end_paren = Some(k);
                        break;
                    }
                    paren_depth -= 1;
                }
                _ => {}
            }
            k += input[k..].chars().next().map_or(1, char::len_utf8);
        }
        let end_paren = end_paren?;
        let raw_dest = input[dest_start..end_paren].trim();
        let dest = strip_optional_link_title(raw_dest);
        (dest, end_paren)
    };

    if url.is_empty() || url.chars().any(char::is_whitespace) {
        return None;
    }

    let label = &input[start + 1..close_bracket];
    Some((label, url, close_paren + 1))
}

/// Finds the closing `)` after an angle-bracketed link destination (skipping an optional title).
fn find_link_closing_paren(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    if bytes.get(start) == Some(&b')') {
        return Some(start);
    }
    let quote = match bytes.get(start).copied() {
        Some(q @ (b'"' | b'\'')) => q,
        _ => return None,
    };
    let mut k = start + 1;
    while k < bytes.len() {
        if bytes[k] == quote && !crate::utils::is_escaped_byte(bytes, k) {
            let mut after = k + 1;
            while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                after += 1;
            }
            return (bytes.get(after) == Some(&b')')).then_some(after);
        }
        k += input[k..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// Strips an optional trailing `"title"` or `'title'` separated by ASCII whitespace.
fn strip_optional_link_title(raw_dest: &str) -> &str {
    if let Some((idx, _)) = raw_dest.char_indices().find(|(_, c)| c.is_whitespace()) {
        let rest = raw_dest[idx..].trim();
        let has_title = (rest.starts_with('"') && rest.ends_with('"') && rest.len() >= 2)
            || (rest.starts_with('\'') && rest.ends_with('\'') && rest.len() >= 2);
        if has_title {
            return &raw_dest[..idx];
        }
    }
    raw_dest
}

/// Classifies a link URL so only safe external schemes (`http`, `https`, `mailto`) are opened.
fn classify_link_url(url: &str) -> LinkKind {
    if url.starts_with('#') {
        return LinkKind::Anchor;
    }
    if let Some(colon) = url.find(':') {
        let prefix = &url[..colon];
        let is_scheme = !prefix.is_empty()
            && prefix.as_bytes()[0].is_ascii_alphabetic()
            && prefix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
        if is_scheme {
            let rest = &url[colon + 1..];
            if (prefix.eq_ignore_ascii_case("http") || prefix.eq_ignore_ascii_case("https"))
                && rest.starts_with("//")
            {
                return LinkKind::Web;
            }
            if prefix.eq_ignore_ascii_case("mailto") {
                return LinkKind::Mailto;
            }
            return LinkKind::Other;
        }
    }
    LinkKind::Relative
}

/// Parses inline `**bold**`, `*italic*`, `` `code` ``, `~~strikethrough~~`, `$math$`, and
/// `[label](url)` link spans.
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

        // Inline display-style math: $$...$$
        if bytes[i] == b'$'
            && !crate::utils::is_escaped_byte(bytes, i)
            && bytes.get(i + 1) == Some(&b'$')
            && let Some(rel_close) = input[i + 2..].find("$$")
            && !input[i + 2..i + 2 + rel_close].trim().is_empty()
        {
            let close_idx = i + 2 + rel_close;
            flush_plain(&mut spans, input, plain_start, i);
            spans.push(InlineSpan::Math(input[i + 2..close_idx].trim()));
            i = close_idx + 2;
            plain_start = i;
            continue;
        }

        // Inline math: $...$ (avoid matching currency like "$5 and $10", `$$`, or `\$`).
        if bytes[i] == b'$'
            && !crate::utils::is_escaped_byte(bytes, i)
            && bytes
                .get(i + 1)
                .is_some_and(|&b| b != b'$' && !b.is_ascii_whitespace())
            && let Some(close_idx) = find_inline_math_end(input, i + 1)
        {
            flush_plain(&mut spans, input, plain_start, i);
            spans.push(InlineSpan::Math(&input[i + 1..close_idx]));
            i = close_idx + 1;
            plain_start = i;
            continue;
        }

        // Inline link: [label](url) (before emphasis so `*`/`_` inside URLs stay intact).
        if bytes[i] == b'['
            && let Some((label, url, next_i)) = parse_markdown_link(input, i)
        {
            flush_plain(&mut spans, input, plain_start, i);
            spans.push(InlineSpan::Link { label, url });
            i = next_i;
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

/// Finds the closing `$` for an inline math span starting at `start` (just after opening `$`).
fn find_inline_math_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut j = start;
    while j < bytes.len() {
        if bytes[j] == b'$'
            && !crate::utils::is_escaped_byte(bytes, j)
            && !bytes[j - 1].is_ascii_whitespace()
            && !bytes.get(j + 1).is_some_and(|b| b.is_ascii_digit())
        {
            return Some(j);
        }
        j += 1;
    }
    None
}

/// Renders a line of inline Markdown (recursing into `**bold**`, `*italic*`, and
/// `~~strike~~` so nested `$...$` math and `` `code` `` render properly).
///
/// Uses the fast single `Label` path when no inline math is present, and switches
/// to `horizontal_wrapped` with real 2D `MathBox` widgets when `$...$` appears so
/// subscripts (e.g., `$X_{a/b}$`), superscripts, fractions, and radicals align
/// vertically in `egui 0.27`.
fn render_inline_markdown(ui: &mut egui::Ui, text: &str, style: &MarkdownStyle, size: f32) {
    render_inline_markdown_styled(ui, text, style, size, false);
}

fn render_inline_markdown_styled(
    ui: &mut egui::Ui,
    text: &str,
    style: &MarkdownStyle,
    size: f32,
    bold: bool,
) {
    let spans = parse_inline_spans(text);
    // Fast-path: skip recursive scan on lines without `$` (math) or `[` (links).
    if (!text.contains('$') && !text.contains('[')) || !spans_contain_interactive(&spans) {
        let mut job = LayoutJob::default();
        append_inline_spans_to_job(&mut job, &spans, style, size, bold, false, false);
        ui.add(egui::Label::new(job).wrap(true));
        return;
    }

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        render_inline_spans_flow(ui, &spans, style, size, bold, false, false);
    });
}

fn spans_contain_interactive(spans: &[InlineSpan<'_>]) -> bool {
    spans.iter().any(|span| match span {
        InlineSpan::Math(_) | InlineSpan::Link { .. } => true,
        InlineSpan::Bold(s) | InlineSpan::Italic(s) | InlineSpan::Strike(s) => {
            spans_contain_interactive(&parse_inline_spans(s))
        }
        InlineSpan::Plain(_) | InlineSpan::Code(_) => false,
    })
}

/// Builds a [`egui::TextFormat`] for inline prose combining active bold/italic/strike flags.
fn build_inline_text_format(
    prop: &egui::FontId,
    style: &MarkdownStyle,
    bold: bool,
    italic: bool,
    strike: bool,
) -> egui::TextFormat {
    let color = if strike {
        style.muted
    } else if bold {
        style.bold
    } else {
        style.body
    };
    let mut fmt = egui::TextFormat::simple(prop.clone(), color);
    if bold {
        fmt.extra_letter_spacing = 0.15;
    }
    if italic {
        fmt.italics = true;
    }
    if strike {
        fmt.strikethrough = egui::Stroke::new(1.0, style.muted);
    }
    fmt
}

#[allow(clippy::too_many_arguments)]
fn append_link_label_spans_to_job(
    job: &mut LayoutJob,
    spans: &[InlineSpan<'_>],
    style: &MarkdownStyle,
    size: f32,
    bold: bool,
    italic: bool,
    strike: bool,
    link_color: egui::Color32,
) {
    let prop = egui::FontId::proportional(size);
    let mono = egui::FontId::monospace((size - 0.5).max(11.0));
    let underline = egui::Stroke::new(1.0, link_color);

    for span in spans {
        match span {
            InlineSpan::Plain(s) => {
                let mut fmt = egui::TextFormat::simple(prop.clone(), link_color);
                if bold {
                    fmt.extra_letter_spacing = 0.15;
                }
                if italic {
                    fmt.italics = true;
                }
                if strike {
                    fmt.strikethrough = egui::Stroke::new(1.0, style.muted);
                }
                fmt.underline = underline;
                job.append(s, 0.0, fmt);
            }
            InlineSpan::Bold(s) => {
                append_link_label_spans_to_job(
                    job,
                    &parse_inline_spans(s),
                    style,
                    size,
                    true,
                    italic,
                    strike,
                    link_color,
                );
            }
            InlineSpan::Italic(s) => {
                append_link_label_spans_to_job(
                    job,
                    &parse_inline_spans(s),
                    style,
                    size,
                    bold,
                    true,
                    strike,
                    link_color,
                );
            }
            InlineSpan::Strike(s) => {
                append_link_label_spans_to_job(
                    job,
                    &parse_inline_spans(s),
                    style,
                    size,
                    bold,
                    italic,
                    true,
                    link_color,
                );
            }
            InlineSpan::Code(s) => {
                let mut fmt = egui::TextFormat::simple(mono.clone(), link_color);
                fmt.background = style.code_bg;
                fmt.underline = underline;
                job.append(s, 0.0, fmt);
            }
            InlineSpan::Math(tex) => {
                let mut fmt = egui::TextFormat::simple(mono.clone(), link_color);
                fmt.underline = underline;
                job.append(tex, 0.0, fmt);
            }
            InlineSpan::Link { label, url } => {
                let inner = if label.is_empty() { *url } else { *label };
                let mut fmt = egui::TextFormat::simple(prop.clone(), link_color);
                fmt.underline = underline;
                job.append(inner, 0.0, fmt);
            }
        }
    }
}

/// Renders one `[label](url)` link with URL styling, hover highlight, hover card, and click-to-open.
#[allow(clippy::too_many_arguments)]
fn render_link_span(
    ui: &mut egui::Ui,
    label: &str,
    url: &str,
    style: &MarkdownStyle,
    size: f32,
    bold: bool,
    italic: bool,
    strike: bool,
) {
    let kind = classify_link_url(url);
    let openable = matches!(kind, LinkKind::Web | LinkKind::Mailto);
    let link_color = if openable { style.link } else { style.muted };

    let mut job = LayoutJob::default();
    if label.is_empty() {
        let mut fmt = egui::TextFormat::simple(egui::FontId::proportional(size), link_color);
        fmt.underline = egui::Stroke::new(1.0, link_color);
        job.append(url, 0.0, fmt);
    } else {
        append_link_label_spans_to_job(
            &mut job,
            &parse_inline_spans(label),
            style,
            size,
            bold,
            italic,
            strike,
            link_color,
        );
    }

    let sense = if openable {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let mut resp = ui.add(egui::Label::new(job).wrap(true).sense(sense));
    if openable {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    if resp.hovered() {
        let wash = egui::Color32::from_rgba_unmultiplied(
            link_color.r(),
            link_color.g(),
            link_color.b(),
            24,
        );
        ui.painter()
            .rect_filled(resp.rect.expand2(egui::vec2(1.0, 0.0)), 2.0, wash);
    }

    let scheme_label = match kind {
        LinkKind::Web if url.len() >= 5 && url[..5].eq_ignore_ascii_case("https") => "HTTPS",
        LinkKind::Web => "HTTP",
        LinkKind::Mailto => "MAILTO",
        LinkKind::Anchor => "ANCHOR",
        LinkKind::Relative => "PATH",
        LinkKind::Other => "LINK",
    };
    let hint = match kind {
        LinkKind::Web => "Click to open in browser",
        LinkKind::Mailto => "Click to open mail client",
        LinkKind::Anchor => "Section anchor",
        LinkKind::Relative => "Relative path (not opened externally)",
        LinkKind::Other => "Unsupported link scheme",
    };
    let badge_col = if openable { style.link } else { style.muted };
    let url_color = if openable { style.link } else { style.body };
    let tip_url_size = (style.font_size - 1.0).max(11.0);
    let tip_hint_size = (style.font_size - 1.5).max(10.5);

    resp = resp.on_hover_ui(|ui| {
        ui.set_max_width(420.0);
        ui.horizontal(|ui| {
            crate::ui::theme::pill_badge(ui, scheme_label, badge_col, true);
            ui.label(
                egui::RichText::new(hint)
                    .size(tip_hint_size)
                    .color(style.muted),
            );
        });
        ui.add_space(3.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(url)
                    .size(tip_url_size)
                    .monospace()
                    .color(url_color)
                    .underline(),
            )
            .wrap(true),
        );
    });

    if openable && resp.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

#[allow(clippy::too_many_arguments)]
fn append_inline_spans_to_job(
    job: &mut LayoutJob,
    spans: &[InlineSpan<'_>],
    style: &MarkdownStyle,
    size: f32,
    bold: bool,
    italic: bool,
    strike: bool,
) {
    let prop = egui::FontId::proportional(size);
    let mono = egui::FontId::monospace((size - 0.5).max(11.0));

    for span in spans {
        match span {
            InlineSpan::Plain(s) => {
                job.append(
                    s,
                    0.0,
                    build_inline_text_format(&prop, style, bold, italic, strike),
                );
            }
            InlineSpan::Bold(s) => {
                append_inline_spans_to_job(
                    job,
                    &parse_inline_spans(s),
                    style,
                    size,
                    true,
                    italic,
                    strike,
                );
            }
            InlineSpan::Italic(s) => {
                append_inline_spans_to_job(
                    job,
                    &parse_inline_spans(s),
                    style,
                    size,
                    bold,
                    true,
                    strike,
                );
            }
            InlineSpan::Strike(s) => {
                append_inline_spans_to_job(
                    job,
                    &parse_inline_spans(s),
                    style,
                    size,
                    bold,
                    italic,
                    true,
                );
            }
            InlineSpan::Code(s) => {
                let mut fmt = egui::TextFormat::simple(mono.clone(), style.code_fg);
                fmt.background = style.code_bg;
                job.append(s, 0.0, fmt);
            }
            // Invariant: callers check `!spans_contain_interactive(&spans)` before taking this fast path.
            InlineSpan::Math(_) | InlineSpan::Link { .. } => {
                unreachable!("math and link spans route through render_inline_spans_flow")
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_inline_spans_flow(
    ui: &mut egui::Ui,
    spans: &[InlineSpan<'_>],
    style: &MarkdownStyle,
    size: f32,
    bold: bool,
    italic: bool,
    strike: bool,
) {
    let prop = egui::FontId::proportional(size);
    let mono = egui::FontId::monospace((size - 0.5).max(11.0));

    for span in spans {
        match span {
            InlineSpan::Plain(s) => {
                // Split on whitespace runs so `horizontal_wrapped` wraps cleanly around math boxes.
                let mut idx = 0;
                while idx < s.len() {
                    let is_ws = s[idx..].chars().next().is_some_and(char::is_whitespace);
                    let next = s[idx..]
                        .char_indices()
                        .find(|(_, c)| c.is_whitespace() != is_ws)
                        .map(|(off, _)| idx + off)
                        .unwrap_or(s.len());
                    let chunk = &s[idx..next];
                    let mut job = LayoutJob::default();
                    job.append(
                        chunk,
                        0.0,
                        build_inline_text_format(&prop, style, bold, italic, strike),
                    );
                    ui.label(job);
                    idx = next;
                }
            }
            InlineSpan::Bold(s) => {
                render_inline_spans_flow(
                    ui,
                    &parse_inline_spans(s),
                    style,
                    size,
                    true,
                    italic,
                    strike,
                );
            }
            InlineSpan::Italic(s) => {
                render_inline_spans_flow(
                    ui,
                    &parse_inline_spans(s),
                    style,
                    size,
                    bold,
                    true,
                    strike,
                );
            }
            InlineSpan::Strike(s) => {
                render_inline_spans_flow(
                    ui,
                    &parse_inline_spans(s),
                    style,
                    size,
                    bold,
                    italic,
                    true,
                );
            }
            InlineSpan::Code(s) => {
                let mut fmt = egui::TextFormat::simple(mono.clone(), style.code_fg);
                fmt.background = style.code_bg;
                let mut job = LayoutJob::default();
                job.append(s, 0.0, fmt);
                ui.label(job);
            }
            InlineSpan::Math(tex) => {
                crate::ui::math::render_inline_math(ui, tex, size, style.heading);
            }
            InlineSpan::Link { label, url } => {
                render_link_span(ui, label, url, style, size, bold, italic, strike);
            }
        }
    }
}

/// Consumes a single- or multi-line display math block (`$$...$$` or `\[...\]`).
fn consume_display_math_block(lines: &[&str], idx: &mut usize, close_delim: &str) -> String {
    let trimmed = lines[*idx].trim();
    let open_delim = if close_delim == "$$" { "$$" } else { "\\[" };
    let after_open = trimmed.strip_prefix(open_delim).unwrap_or(trimmed);
    if let Some(inner) = after_open.strip_suffix(close_delim)
        && (close_delim != "$$" || !after_open.trim().is_empty())
    {
        *idx += 1;
        return inner.trim().to_string();
    }
    let mut math_lines = Vec::new();
    if !after_open.trim().is_empty() {
        math_lines.push(after_open);
    }
    *idx += 1;
    while *idx < lines.len() {
        let line = lines[*idx].trim();
        if let Some(before) = line.strip_suffix(close_delim) {
            if !before.trim().is_empty() {
                math_lines.push(before.trim());
            }
            *idx += 1;
            break;
        }
        math_lines.push(lines[*idx]);
        *idx += 1;
    }
    math_lines.join(" ")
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
    let mut count = 0usize;
    for b in trimmed.bytes() {
        if b == ch {
            count += 1;
        } else if b != b' ' {
            return false;
        }
    }
    count >= 3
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

/// Strips up to `max_cols` leading indentation columns (tabs count as 4 spaces),
/// preserving any remaining columns when a tab crosses the boundary.
fn strip_leading_cols(raw: &str, max_cols: usize) -> Cow<'_, str> {
    let mut cols = 0usize;
    let mut byte_idx = 0usize;
    for ch in raw.chars() {
        if cols >= max_cols {
            break;
        }
        match ch {
            ' ' => {
                cols += 1;
                byte_idx += 1;
            }
            '\t' => {
                if cols + 4 > max_cols {
                    let rem = cols + 4 - max_cols;
                    let mut owned = String::with_capacity(rem + raw.len() - (byte_idx + 1));
                    for _ in 0..rem {
                        owned.push(' ');
                    }
                    owned.push_str(&raw[byte_idx + 1..]);
                    return Cow::Owned(owned);
                }
                cols += 4;
                byte_idx += 1;
            }
            _ => break,
        }
    }
    Cow::Borrowed(&raw[byte_idx..])
}

/// Collects indented continuation lines belonging to a list item starting after its header line.
///
/// Blank lines are included only when followed by another indented continuation line (so trailing
/// blank lines stay outside the item). Lines inside an open fenced code block stay attached until
/// the closing fence. Returns `(dedented_body, next_line_idx)` where `next_line_idx` is the first
/// line after the item body.
fn collect_list_item_body(
    lines: &[&str],
    start: usize,
    item_indent: usize,
) -> (Option<String>, usize) {
    let mut j = start;
    let mut body_end = start;
    let mut in_fence = false;
    let mut min_indent = usize::MAX;

    while j < lines.len() {
        let line = lines[j];
        let trimmed = line.trim();

        if in_fence {
            j += 1;
            body_end = j;
            if trimmed.starts_with("```") {
                in_fence = false;
            }
            continue;
        }

        if trimmed.is_empty() {
            j += 1;
            continue;
        }

        let (indent, _) = split_leading_indent(line);
        if indent <= item_indent {
            break;
        }

        min_indent = min_indent.min(indent);
        if trimmed.starts_with("```") {
            in_fence = true;
        }
        j += 1;
        body_end = j;
    }

    if body_end <= start {
        return (None, start);
    }

    let strip_cols = if min_indent == usize::MAX {
        0
    } else {
        min_indent
    };
    let dedented = lines[start..body_end]
        .iter()
        .map(|l| strip_leading_cols(l, strip_cols))
        .collect::<Vec<_>>()
        .join("\n");
    (Some(dedented), body_end)
}

/// Parses an unordered (`-`, `*`, `+`, `•`), task (`- [ ]`/`- [x]`), or ordered (`1.`, `1)`) item
/// while preserving its leading indentation for nested list rendering.
fn parse_list_item(raw: &str) -> Option<ParsedListItem<'_>> {
    let (indent_spaces, rest) = split_leading_indent(raw);

    if let Some(after) = rest.strip_prefix("• ") {
        return Some(ParsedListItem {
            indent_spaces,
            marker: ListMarker::Bullet,
            text: after.trim(),
        });
    }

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
fn paint_task_checkbox(ui: &mut egui::Ui, checked: bool, font_size: f32, style: &MarkdownStyle) {
    let box_sz = (font_size * 0.85).clamp(11.0, 15.0);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(box_sz + 2.0, font_size), egui::Sense::hover());
    let box_rect = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, rect.top() + font_size * 0.52),
        egui::vec2(box_sz, box_sz),
    );
    let painter = ui.painter();
    if checked {
        painter.rect_filled(box_rect, 2.5, style.quote_accent);
        let p1 = egui::pos2(box_rect.left() + box_sz * 0.22, box_rect.center().y);
        let p2 = egui::pos2(
            box_rect.left() + box_sz * 0.44,
            box_rect.bottom() - box_sz * 0.22,
        );
        let p3 = egui::pos2(
            box_rect.right() - box_sz * 0.2,
            box_rect.top() + box_sz * 0.24,
        );
        painter.line_segment([p1, p2], egui::Stroke::new(1.6, style.h1));
        painter.line_segment([p2, p3], egui::Stroke::new(1.6, style.h1));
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
    let is_light_surface =
        (style.code_bg.r() as u16 + style.code_bg.g() as u16 + style.code_bg.b() as u16) > 384;
    let prev_sel = if is_light_surface {
        let prev = ui.visuals().selection.bg_fill;
        // `egui::Label` paints `selection.bg_fill.linear_multiply(0.5)` on top of text;
        // scope a lower-alpha muted slate-blue tint locally so light-mode drags stay
        // crisp and legible instead of milky, leaving menus and dark mode untouched.
        ui.visuals_mut().selection.bg_fill =
            egui::Color32::from_rgba_unmultiplied(0x3D, 0x60, 0x85, 0x70);
        Some(prev)
    } else {
        None
    };
    render_markdown_inner(ui, text, style, 0, 0);
    if let Some(prev) = prev_sel {
        ui.visuals_mut().selection.bg_fill = prev;
    }
}

fn render_markdown_inner(
    ui: &mut egui::Ui,
    text: &str,
    style: &MarkdownStyle,
    quote_depth: usize,
    list_depth: usize,
) {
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
            let (fence_indent, _) = split_leading_indent(raw);
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code_lines.push(strip_leading_cols(lines[i], fence_indent));
                i += 1;
            }
            if i < lines.len() {
                i += 1; // consume closing ```
            }
            let frame_resp = egui::Frame::none()
                .fill(style.block_bg)
                .stroke(egui::Stroke::new(1.0, style.border))
                .rounding(2.0)
                .inner_margin(egui::Margin {
                    left: 10.0,
                    right: 8.0,
                    top: 6.0,
                    bottom: 6.0,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if !lang.is_empty() {
                        ui.label(egui::RichText::new(lang).monospace().color(style.muted));
                        ui.add_space(2.0);
                    }
                    let code = code_lines
                        .iter()
                        .map(Cow::as_ref)
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(code)
                                .font(egui::FontId::monospace((style.font_size - 0.5).max(11.0)))
                                .color(style.body),
                        )
                        .wrap(true),
                    );
                });
            // Draw the crisp 2px left accent bar after layout so it spans the full block height.
            let r = frame_resp.response.rect;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 2.0, r.bottom())),
                0.0,
                style.accent,
            );
            ui.add_space(4.0);
            continue;
        }

        // Display math block: $$ ... $$ or \[ ... \] (single- or multi-line).
        let math_close = if trimmed.starts_with("$$") {
            Some("$$")
        } else if trimmed.starts_with("\\[") {
            Some("\\]")
        } else {
            None
        };
        if let Some(close_delim) = math_close {
            let tex = consume_display_math_block(&lines, &mut i, close_delim);
            crate::ui::math::render_display_math(
                ui,
                &tex,
                style.font_size,
                style.heading,
                style.block_bg,
                style.border,
            );
            ui.add_space(4.0);
            continue;
        }

        // Horizontal rule: faint transparent -> accent -> transparent gradient line.
        if is_hr(trimmed) {
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), egui::Sense::hover());
            let y = rect.center().y;
            let cx = rect.center().x;
            let transparent = egui::Color32::from_rgba_unmultiplied(
                style.accent.r(),
                style.accent.g(),
                style.accent.b(),
                0,
            );
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(egui::pos2(rect.left(), y - 0.5), transparent); // 0
            mesh.colored_vertex(egui::pos2(cx, y - 0.5), style.accent); // 1
            mesh.colored_vertex(egui::pos2(rect.right(), y - 0.5), transparent); // 2
            mesh.colored_vertex(egui::pos2(rect.left(), y + 0.5), transparent); // 3
            mesh.colored_vertex(egui::pos2(cx, y + 0.5), style.accent); // 4
            mesh.colored_vertex(egui::pos2(rect.right(), y + 0.5), transparent); // 5
            mesh.add_triangle(0, 1, 4);
            mesh.add_triangle(0, 4, 3);
            mesh.add_triangle(1, 2, 5);
            mesh.add_triangle(1, 5, 4);
            ui.painter().add(egui::Shape::mesh(mesh));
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
            let heading_color = match level {
                1 => style.h1,
                2 => style.heading,
                _ => {
                    let mix = |a: u8, b: u8| ((a as f32) * 0.6 + (b as f32) * 0.4).round() as u8;
                    egui::Color32::from_rgb(
                        mix(style.h1.r(), style.heading.r()),
                        mix(style.h1.g(), style.heading.g()),
                        mix(style.h1.b(), style.heading.b()),
                    )
                }
            };
            let h_style = MarkdownStyle {
                body: heading_color,
                h1: heading_color,
                bold: heading_color,
                ..*style
            };
            ui.add_space(if level <= 2 { 5.0 } else { 3.0 });
            render_inline_markdown_styled(ui, rest, &h_style, style.font_size + bump, true);
            if level == 1 || level == 2 {
                let (rule_rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 3.0),
                    egui::Sense::hover(),
                );
                let rule_col = if level == 1 {
                    egui::Color32::from_rgba_unmultiplied(
                        style.accent.r(),
                        style.accent.g(),
                        style.accent.b(),
                        140,
                    )
                } else {
                    style.border
                };
                let y = rule_rect.top() + 1.0;
                ui.painter().line_segment(
                    [
                        egui::pos2(rule_rect.left(), y),
                        egui::pos2(rule_rect.right(), y),
                    ],
                    egui::Stroke::new(1.0, rule_col),
                );
            }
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
                style.quote_accent
            } else {
                style.nested_accent
            };
            let frame_resp = egui::Frame::none()
                .fill(style.quote_bg)
                .rounding(egui::Rounding {
                    nw: 0.0,
                    ne: 2.0,
                    sw: 0.0,
                    se: 2.0,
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
                        let is_light = (style.code_bg.r() as u16
                            + style.code_bg.g() as u16
                            + style.code_bg.b() as u16)
                            > 384;
                        let inner_style = MarkdownStyle {
                            body: if is_light {
                                style.muted
                            } else {
                                style.muted.linear_multiply(1.15)
                            },
                            ..*style
                        };
                        render_markdown_inner(ui, &joined, &inner_style, quote_depth + 1, 0);
                    } else {
                        render_inline_markdown(ui, &joined, style, style.font_size);
                    }
                });
            // Draw the left accent bar *after* layout so height always matches wrapped content.
            let r = frame_resp.response.rect;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 2.0, r.bottom())),
                0.0,
                bar_color,
            );
            ui.add_space(4.0);
            continue;
        }

        // GFM pipe table: header row + delimiter row (|---|---|) + body rows.
        if let Some(table) = consume_table(&lines, &mut i) {
            render_table(ui, &table, style);
            continue;
        }

        // Unordered, ordered, and task lists (preserving nested lists and indented continuation blocks).
        if let Some(item) = parse_list_item(raw) {
            let level = list_depth.min(MAX_LIST_DEPTH);
            // Nested list bodies already start inside the parent item's text column.
            let left_pad = if list_depth == 0 { 6.0 } else { 0.0 };
            let (body, next_i) = if list_depth < MAX_LIST_DEPTH {
                collect_list_item_body(&lines, i + 1, item.indent_spaces)
            } else {
                (None, i + 1)
            };
            render_list_item_row(
                ui,
                &item,
                level,
                left_pad,
                style,
                style.font_size,
                false,
                body.as_deref(),
                quote_depth,
                (list_depth + 1).min(MAX_LIST_DEPTH),
            );
            ui.add_space(1.5);
            i = next_i;
            if i >= lines.len() || parse_list_item(lines[i]).is_none() {
                ui.add_space(2.0);
            }
            continue;
        }

        // Regular paragraph line.
        render_inline_markdown(ui, trimmed, style, style.font_size);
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
        assert_eq!(
            parse_ordered_item("2) Paren item"),
            Some(("2)", "Paren item"))
        );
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
            h1: egui::Color32::WHITE,
            heading: egui::Color32::WHITE,
            bold: egui::Color32::WHITE,
            accent: egui::Color32::LIGHT_BLUE,
            nested_accent: egui::Color32::GRAY,
            quote_accent: egui::Color32::LIGHT_BLUE,
            quote_bg: egui::Color32::BLACK,
            code_fg: egui::Color32::YELLOW,
            code_bg: egui::Color32::DARK_GRAY,
            block_bg: egui::Color32::BLACK,
            border: egui::Color32::GRAY,
            table_header_bg: egui::Color32::DARK_GRAY,
            table_stripe_bg: egui::Color32::BLACK,
            link: egui::Color32::LIGHT_BLUE,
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

Inline math $E = mc^2$ and currency $5 and $10.

$$
\\frac{1}{n} \\sum_{i=1}^{n} x_i
$$
";
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_markdown(ui, md, &style);
            });
        });
    }

    #[test]
    fn parses_inline_math_without_matching_currency() {
        assert_eq!(
            parse_inline_spans("Energy is $E = mc^2$ today."),
            vec![
                InlineSpan::Plain("Energy is "),
                InlineSpan::Math("E = mc^2"),
                InlineSpan::Plain(" today."),
            ]
        );
        assert_eq!(
            parse_inline_spans("Costs $5 and $10."),
            vec![InlineSpan::Plain("Costs $5 and $10.")]
        );
        assert!(spans_contain_interactive(&parse_inline_spans(
            "**$FOO_{a/b}$**"
        )));
    }

    #[test]
    fn parses_gfm_table_headers_alignments_and_escaped_pipes() {
        let md = "\
| Problem | Existing approach | SHELF/Spice approach |
|:---|:---:|---:|
| Memory restore | Layout ≈ ELF (`a|b`) | SHELF \\| spliceVMA |
| Metadata restore | Many syscalls | Bulk in-kernel path |
";
        let lines: Vec<&str> = md.lines().collect();
        let mut idx = 0;
        let table = consume_table(&lines, &mut idx).expect("should parse table");
        assert_eq!(idx, 4);
        assert_eq!(
            table.headers,
            vec!["Problem", "Existing approach", "SHELF/Spice approach"]
        );
        assert_eq!(
            table.alignments,
            vec![TableAlign::Left, TableAlign::Center, TableAlign::Right]
        );
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0][1], "Layout ≈ ELF (`a|b`)");
        assert_eq!(table.rows[0][2], "SHELF | spliceVMA");
    }

    #[test]
    fn splits_br_tags_and_parses_unicode_bullet_items() {
        let cell = "• First<br>• Second<BR/>1. Third<br />`<br>` literal";
        assert_eq!(
            split_br_lines(cell),
            vec!["• First", "• Second", "1. Third", "`<br>` literal"]
        );
        assert_eq!(
            parse_list_item("• Clear, well-motivated problem"),
            Some(ParsedListItem {
                indent_spaces: 0,
                marker: ListMarker::Bullet,
                text: "Clear, well-motivated problem",
            })
        );
    }

    #[test]
    fn renders_table_with_br_bullets_and_ordered_items_without_panicking() {
        let ctx = egui::Context::default();
        let style = MarkdownStyle {
            font_size: 14.0,
            body: egui::Color32::WHITE,
            muted: egui::Color32::GRAY,
            h1: egui::Color32::WHITE,
            heading: egui::Color32::WHITE,
            bold: egui::Color32::WHITE,
            accent: egui::Color32::LIGHT_BLUE,
            nested_accent: egui::Color32::GRAY,
            quote_accent: egui::Color32::LIGHT_BLUE,
            quote_bg: egui::Color32::BLACK,
            code_fg: egui::Color32::YELLOW,
            code_bg: egui::Color32::DARK_GRAY,
            block_bg: egui::Color32::BLACK,
            border: egui::Color32::GRAY,
            table_header_bg: egui::Color32::DARK_GRAY,
            table_stripe_bg: egui::Color32::BLACK,
            link: egui::Color32::LIGHT_BLUE,
        };
        let md = "\
| Aspect | Notes |
|---|---|
| Strengths | • Clear, well-motivated problem<br>• Root-cause analysis goes beyond app-level fixes<br>• Elegant co-design (format + kernel primitive)<br>• Large, consistent speedups<br>• Practical: targets real languages |
| Steps | 1. Snapshot<br>2. Restore<br>3. Verify |
";
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(520.0, 500.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_markdown(ui, md, &style);
            });
        });
    }

    #[test]
    fn renders_markdown_table_without_panicking() {
        let ctx = egui::Context::default();
        let style = MarkdownStyle {
            font_size: 14.0,
            body: egui::Color32::WHITE,
            muted: egui::Color32::GRAY,
            h1: egui::Color32::WHITE,
            heading: egui::Color32::WHITE,
            bold: egui::Color32::WHITE,
            accent: egui::Color32::LIGHT_BLUE,
            nested_accent: egui::Color32::GRAY,
            quote_accent: egui::Color32::LIGHT_BLUE,
            quote_bg: egui::Color32::BLACK,
            code_fg: egui::Color32::YELLOW,
            code_bg: egui::Color32::DARK_GRAY,
            block_bg: egui::Color32::BLACK,
            border: egui::Color32::GRAY,
            table_header_bg: egui::Color32::DARK_GRAY,
            table_stripe_bg: egui::Color32::BLACK,
            link: egui::Color32::LIGHT_BLUE,
        };
        let md = "\
The Two Prongs and Why They're Coherent
| Problem | Existing approach | SHELF/Spice approach |
|---|---|---|
| Memory restore | On-disk layout ≈ virtual layout (ELF segments). Sparse or reordered mappings force copies, extra faults, or wasted I/O. | SHELF + spliceVMA: decouple physical storage order from virtual address layout. Pages can be stored compactly/sparingly and mapped into arbitrary VAs in-kernel, no copy, no fault storm. |
| Metadata restore | Thousands of syscalls from userspace (setrlimit, prctl, fcntl, …) to rebuild fd table, signal masks, thread state, etc. | Bulk in-kernel restore path: one (or few) kernel calls reconstruct the full process metadata. |
";
        for width in [320.0_f32, 720.0_f32] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_markdown(ui, md, &style);
                });
            });
        }
    }

    fn test_style() -> MarkdownStyle {
        MarkdownStyle {
            font_size: 14.0,
            body: egui::Color32::WHITE,
            muted: egui::Color32::GRAY,
            h1: egui::Color32::WHITE,
            heading: egui::Color32::WHITE,
            bold: egui::Color32::WHITE,
            accent: egui::Color32::from_rgb(0xC8, 0xA2, 0x5A),
            nested_accent: egui::Color32::GRAY,
            quote_accent: egui::Color32::from_rgb(0x5B, 0x7D, 0xB8),
            quote_bg: egui::Color32::BLACK,
            code_fg: egui::Color32::YELLOW,
            code_bg: egui::Color32::DARK_GRAY,
            block_bg: egui::Color32::BLACK,
            border: egui::Color32::GRAY,
            table_header_bg: egui::Color32::DARK_GRAY,
            table_stripe_bg: egui::Color32::BLACK,
            link: egui::Color32::from_rgb(0x7F, 0xA3, 0xE0),
        }
    }

    #[test]
    fn collects_indented_list_item_blocks_and_preserves_trailing_blank() {
        let md = "\
* First item
    ```rust
    fn a() {}
    ```

    > quote inside item

    ```sh
    echo ok
    ```

* Second item
";
        let lines: Vec<&str> = md.lines().collect();
        let (body, next_i) = collect_list_item_body(&lines, 1, 0);
        let body = body.expect("item should collect indented blocks");
        assert_eq!(
            body,
            "```rust\nfn a() {}\n```\n\n> quote inside item\n\n```sh\necho ok\n```"
        );
        // Trailing blank line before `* Second item` stays outside the item body.
        assert_eq!(lines[next_i], "");
        assert_eq!(lines[next_i + 1], "* Second item");

        // Partial tab strip preserves remaining column indentation.
        assert_eq!(strip_leading_cols("\tfoo", 2), "  foo");
        assert_eq!(strip_leading_cols("    bar", 4), "bar");

        // Unindented line inside an open fence stays attached and does not reset min_indent to 0.
        let fenced_md = "\
* Item
    ```sh
raw line
    ```
    > note
";
        let fenced_lines: Vec<&str> = fenced_md.lines().collect();
        let (fenced_body, fenced_next) = collect_list_item_body(&fenced_lines, 1, 0);
        assert_eq!(fenced_next, fenced_lines.len());
        assert_eq!(fenced_body.as_deref(), Some("```sh\nraw line\n```\n> note"));
    }

    #[test]
    fn renders_list_item_code_and_quote_blocks_indented_under_item() {
        let ctx = egui::Context::default();
        let style = test_style();
        let md = "\
* Item with blocks
    ```rust
    let x = 1;
    ```
    > note inside item

```rust
let top = 2;
```
";
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(520.0, 500.0),
            )),
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_markdown(ui, md, &style);
            });
        });

        let mut accent_bars = Vec::new();
        let mut quote_bars = Vec::new();
        for clipped in out.shapes {
            if let egui::Shape::Rect(r) = clipped.shape
                && (r.rect.width() - 2.0).abs() < 0.1
            {
                if r.fill == style.accent {
                    accent_bars.push(r.rect.left());
                } else if r.fill == style.quote_accent {
                    quote_bars.push(r.rect.left());
                }
            }
        }
        assert_eq!(
            accent_bars.len(),
            2,
            "expected nested and top-level code bars"
        );
        assert_eq!(quote_bars.len(), 1, "expected nested quote bar");
        // Indented code block and quote bar must sit cleanly inside the item's text column.
        assert!(
            accent_bars[0] > accent_bars[1] + 15.0,
            "nested code bar ({}) should be indented past top-level code bar ({})",
            accent_bars[0],
            accent_bars[1]
        );
        assert!(
            (quote_bars[0] - accent_bars[0]).abs() < 1.0,
            "nested quote bar ({}) should align with nested code bar ({})",
            quote_bars[0],
            accent_bars[0]
        );
    }

    #[test]
    fn parses_and_classifies_markdown_links() {
        let spans = parse_inline_spans(
            "See [Rust](https://en.wikipedia.org/wiki/Rust_(programming_language)), \
             [**Docs**](https://example.com/a_b*c \"Title\"), \
             `[code](https://ignored.example)`, \\[esc\\](https://ignored.example), and [](https://bare.example).",
        );
        assert_eq!(
            spans,
            vec![
                InlineSpan::Plain("See "),
                InlineSpan::Link {
                    label: "Rust",
                    url: "https://en.wikipedia.org/wiki/Rust_(programming_language)",
                },
                InlineSpan::Plain(", "),
                InlineSpan::Link {
                    label: "**Docs**",
                    url: "https://example.com/a_b*c",
                },
                InlineSpan::Plain(", "),
                InlineSpan::Code("[code](https://ignored.example)"),
                InlineSpan::Plain(", \\[esc\\](https://ignored.example), and "),
                InlineSpan::Link {
                    label: "",
                    url: "https://bare.example",
                },
                InlineSpan::Plain("."),
            ]
        );
        assert!(spans_contain_interactive(&spans));

        assert_eq!(classify_link_url("https://example.com"), LinkKind::Web);
        assert_eq!(classify_link_url("HTTP://example.com"), LinkKind::Web);
        assert_eq!(classify_link_url("mailto:a@b.com"), LinkKind::Mailto);
        assert_eq!(classify_link_url("#section-1"), LinkKind::Anchor);
        assert_eq!(classify_link_url("doc/ui/ui.md"), LinkKind::Relative);
        assert_eq!(classify_link_url("javascript:alert(1)"), LinkKind::Other);
    }

    #[test]
    fn clicking_safe_link_opens_url_while_unsafe_link_does_not() {
        let ctx = egui::Context::default();
        let style = test_style();
        let md = "[Open](https://example.com)\n\n[Blocked](javascript:alert(1))";

        let mut link_rects = Vec::new();
        let frame0 = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_markdown(ui, md, &style);
            });
        });
        for clipped in &frame0.shapes {
            if let egui::Shape::Text(t) = &clipped.shape {
                let text = t.galley.job.text.as_str();
                if text == "Open" || text == "Blocked" {
                    link_rects.push((text.to_string(), clipped.shape.visual_bounding_rect()));
                }
            }
        }
        assert_eq!(link_rects.len(), 2);

        let click_at = |pos: egui::Pos2| {
            let mut events_down = egui::RawInput::default();
            events_down.events.push(egui::Event::PointerMoved(pos));
            events_down.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
            let _ = ctx.run(events_down, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_markdown(ui, md, &style);
                });
            });
            let mut events_up = egui::RawInput::default();
            events_up.events.push(egui::Event::PointerMoved(pos));
            events_up.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            });
            ctx.run(events_up, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_markdown(ui, md, &style);
                });
            })
        };

        let open_pos = link_rects[0].1.center();
        let open_out = click_at(open_pos);
        assert_eq!(
            open_out
                .platform_output
                .open_url
                .as_ref()
                .map(|u| u.url.as_str()),
            Some("https://example.com")
        );

        let blocked_pos = link_rects[1].1.center();
        let blocked_out = click_at(blocked_pos);
        assert!(blocked_out.platform_output.open_url.is_none());
    }
}
