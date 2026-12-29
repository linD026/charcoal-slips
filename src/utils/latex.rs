//! Low-level LaTeX byte-scanning helpers shared across `autocomplete`, `ai`, `search`, and `ui`.

/// Returns `true` when `bytes[idx]` is preceded by an odd number of `\` characters.
pub fn is_escaped_byte(bytes: &[u8], idx: usize) -> bool {
    let mut backslashes = 0usize;
    let mut k = idx.min(bytes.len());
    while k > 0 && bytes[k - 1] == b'\\' {
        backslashes += 1;
        k -= 1;
    }
    !backslashes.is_multiple_of(2)
}

/// Returns the portion of `line` before the first unescaped `%` comment marker.
pub fn strip_tex_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'%' && !is_escaped_byte(bytes, i) {
            return &line[..i];
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_and_comment_stripping_handle_backslashes() {
        assert!(!is_escaped_byte(br"%", 0));
        assert!(is_escaped_byte(br"\%", 1));
        assert!(!is_escaped_byte(br"\\%", 2));
        assert_eq!(strip_tex_comment(r"50\% ok % note"), r"50\% ok ");
        assert_eq!(strip_tex_comment(r"a \\% note"), r"a \\");
    }
}
