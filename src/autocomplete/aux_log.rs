//! Parser for compiled `.aux` label numbering (`[Fig. 3]`, `[Eq. 12]`, `[Sec. 1]`)
//! surfaced in autocomplete details, editor hover cards, and ghost inlay hints.

use crate::fileops::collect_workspace_files;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// Resolved numbering extracted from a compiled `.aux` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuxLabelInfo {
    /// Formatted short badge shown inline or on hover (e.g., `[Fig. 3]`, `[Eq. 12]`).
    pub display_badge: String,
    /// Raw LaTeX counter value (e.g., `"3"`, `"2.1"`).
    pub number: String,
    /// Printed PDF page string from `.aux`.
    pub page: String,
}

/// Workspace `.aux` `\newlabel` lookup table.
#[derive(Default, Clone, Debug)]
pub struct AuxIndex {
    pub aux_labels: HashMap<String, AuxLabelInfo>,
}

impl AuxIndex {
    /// Scans compiled `.aux` files in `working_dir`.
    pub fn scan_workspace(working_dir: &Path) -> Self {
        let mut out = Self::default();
        for path in collect_workspace_files(working_dir, Some(&["aux"]), &[]) {
            if let Ok(text) = fs::read_to_string(&path) {
                parse_aux_into(&text, &mut out.aux_labels);
            }
        }
        out
    }
}

/// Parses `\newlabel{key}{{number}{page}...}` entries from `.aux` content.
pub fn parse_aux_into(aux_text: &str, out: &mut HashMap<String, AuxLabelInfo>) {
    for raw_line in aux_text.lines() {
        let line = raw_line.trim();
        let Some(rest) = line.strip_prefix("\\newlabel{") else {
            continue;
        };
        let Some(close_key) = rest.find('}') else {
            continue;
        };
        let key = &rest[..close_key];
        if key.is_empty() || key.ends_with("@cref") {
            continue;
        }

        let Some(after_key) = rest[close_key + 1..].trim_start().strip_prefix('{') else {
            continue;
        };
        let groups = extract_top_level_brace_groups(after_key);
        let Some(number) = groups.first().map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let page = groups
            .get(1)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let anchor = groups.get(3).map(String::as_str).unwrap_or("");

        let display_badge = match infer_label_prefix(key, anchor) {
            Some(p) => format!("[{} {}]", p, number),
            None => format!("[{}]", number),
        };

        out.insert(
            key.to_string(),
            AuxLabelInfo {
                display_badge,
                number: number.to_string(),
                page,
            },
        );
    }
}

fn extract_top_level_brace_groups(mut s: &str) -> Vec<String> {
    let mut groups = Vec::new();
    while let Some(open) = s.find('{') {
        let bytes = s.as_bytes();
        let mut depth = 1usize;
        let mut i = open + 1;
        while i < bytes.len() && depth > 0 {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == b'{' {
                depth += 1;
            } else if bytes[i] == b'}' {
                depth -= 1;
                if depth == 0 {
                    groups.push(s[open + 1..i].to_string());
                    s = &s[i + 1..];
                    break;
                }
            }
            i += 1;
        }
        if depth != 0 {
            break;
        }
    }
    groups
}

fn infer_label_prefix(key: &str, anchor: &str) -> Option<&'static str> {
    let anchor_lower = anchor.to_ascii_lowercase();
    let key_lower = key.to_ascii_lowercase();

    if anchor_lower.starts_with("figure") || key_lower.starts_with("fig:") {
        Some("Fig.")
    } else if anchor_lower.starts_with("table") || key_lower.starts_with("tab:") {
        Some("Tab.")
    } else if anchor_lower.starts_with("equation")
        || key_lower.starts_with("eq:")
        || key_lower.starts_with("eqn:")
    {
        Some("Eq.")
    } else if anchor_lower.starts_with("section")
        || anchor_lower.starts_with("subsection")
        || anchor_lower.starts_with("subsubsection")
        || key_lower.starts_with("sec:")
    {
        Some("Sec.")
    } else if anchor_lower.starts_with("algorithm") || key_lower.starts_with("alg:") {
        Some("Alg.")
    } else if anchor_lower.starts_with("listing") || key_lower.starts_with("lst:") {
        Some("Lst.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_aux_newlabel_with_and_without_hyperref() {
        let aux = r#"
\newlabel{fig:arch}{{3}{5}{System architecture}{figure.3}{}}
\newlabel{eq:loss}{{12}{7}}
\newlabel{fig:arch@cref}{{[figure][3][]3}{[1][5][]5}}
"#;
        let mut map = HashMap::new();
        parse_aux_into(aux, &mut map);
        assert_eq!(map.len(), 2);
        assert_eq!(map["fig:arch"].display_badge, "[Fig. 3]");
        assert_eq!(map["fig:arch"].page, "5");
        assert_eq!(map["eq:loss"].display_badge, "[Eq. 12]");
        assert_eq!(map["eq:loss"].page, "7");
    }
}
