//! Human-readable duration and byte-count formatting helpers.

/// Formats a byte count into a human-readable `B` / `KB` / `MB` string.
pub fn format_bytes(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.2} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}

/// Formats millisecond durations concisely (`"240 ms"` or `"1.42 s"`).
pub fn format_duration_ms(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.2} s", ms as f64 / 1000.0)
    } else {
        format!("{} ms", ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_bytes_scales_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.00 KB");
        assert_eq!(format_bytes(3 * 1024 * 1024), "3.00 MB");
    }

    #[test]
    fn format_duration_ms_formats_ms_and_seconds() {
        assert_eq!(format_duration_ms(240), "240 ms");
        assert_eq!(format_duration_ms(1420), "1.42 s");
    }
}
