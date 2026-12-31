//! UTF-8-safe slicing and line-ending helpers shared across subsystems.

/// Truncates `s` to at most `max_bytes` bytes without splitting a UTF-8 codepoint.
pub fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    let mut end = max_bytes.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Strips a single trailing `\r\n`, `\n`, or `\r` line ending from `line`.
pub fn strip_line_ending(line: &str) -> &str {
    let no_lf = line.strip_suffix('\n').unwrap_or(line);
    no_lf.strip_suffix('\r').unwrap_or(no_lf)
}

/// Flattens all whitespace runs to single spaces and truncates to `max_chars` scalar values
/// in a single pass, appending `…` when trimmed.
pub fn collapse_ws_truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return if text.split_whitespace().next().is_some() {
            "…".to_string()
        } else {
            String::new()
        };
    }
    let mut out = String::with_capacity(text.len().min(max_chars.saturating_mul(2)));
    let mut count = 0usize;
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if count > 0 {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            if count >= max_chars {
                out.push('…');
                return out;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= max_chars {
            let trimmed_len = out.trim_end().len();
            out.truncate(trimmed_len);
            out.push('…');
            return out;
        }
        out.push(ch);
        count += 1;
    }
    out
}

/// Preserves line breaks while collapsing runs of blank lines to at most one, trimming trailing
/// line whitespace, and truncating to `max_chars` scalar values in a single pass with `…` when trimmed.
pub fn collapse_blank_lines_truncate_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if max_chars == 0 {
        return "…".to_string();
    }
    let mut out = String::with_capacity(trimmed.len().min(max_chars.saturating_mul(2)));
    let mut count = 0usize;
    let mut first_line = true;
    let mut blank_run = 0usize;

    for raw_line in trimmed.lines() {
        let line = raw_line.trim_end();
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        if !first_line {
            if count >= max_chars {
                let trimmed_len = out.trim_end().len();
                out.truncate(trimmed_len);
                out.push('…');
                return out;
            }
            out.push('\n');
            count += 1;
        }
        first_line = false;
        for ch in line.chars() {
            if count >= max_chars {
                let trimmed_len = out.trim_end().len();
                out.truncate(trimmed_len);
                out.push('…');
                return out;
            }
            out.push(ch);
            count += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_utf8_bytes_preserves_char_boundaries() {
        assert_eq!(truncate_utf8_bytes("aé", 2), "a");
        assert_eq!(truncate_utf8_bytes("aé", 3), "aé");
        assert_eq!(truncate_utf8_bytes("abc", 10), "abc");
    }

    #[test]
    fn strip_line_ending_handles_crlf_lf_cr() {
        assert_eq!(strip_line_ending("hi\r\n"), "hi");
        assert_eq!(strip_line_ending("hi\n"), "hi");
        assert_eq!(strip_line_ending("hi\r"), "hi");
        assert_eq!(strip_line_ending("hi"), "hi");
    }

    #[test]
    fn collapse_helpers_truncate_cleanly() {
        assert_eq!(
            collapse_ws_truncate_chars("  hello\n\t world  ", 20),
            "hello world"
        );
        assert_eq!(collapse_ws_truncate_chars("abcdef", 4), "abcd…");
        assert_eq!(
            collapse_blank_lines_truncate_chars("a  \n\n\n\nb", 20),
            "a\n\nb"
        );
        assert_eq!(
            collapse_blank_lines_truncate_chars("line1\nline2", 5),
            "line1…"
        );
    }
}
