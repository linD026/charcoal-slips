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
}
