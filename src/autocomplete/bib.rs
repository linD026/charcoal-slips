//! Structured BibTeX parser for autocomplete popup details, hover cards, and Go-to-Definition.

use crate::fileops::{collect_workspace_files, sort_paths_by_workspace_priority};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Parsed BibTeX bibliography record with source location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BibEntry {
    pub key: String,
    pub entry_type: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub year: Option<String>,
    pub venue: Option<String>,
    /// Paper abstract extracted from BibTeX `abstract` (or `description`).
    pub abstract_text: Option<String>,
    /// Supplementary BibTeX `note` field.
    pub note: Option<String>,
    pub file: PathBuf,
    /// One-based line number of `@type{key,` in `file`.
    pub line: u32,
}

impl BibEntry {
    /// Compact preview string for Go-to-Definition targets.
    pub fn short_preview(&self) -> String {
        match (&self.year, &self.title) {
            (Some(y), Some(t)) => format!("{} — {}", y, t),
            (None, Some(t)) => t.clone(),
            _ => format!("@{}", self.entry_type),
        }
    }
}

/// Aggregated bibliography index built from workspace `.bib` files.
#[derive(Default, Clone, Debug)]
pub struct BibIndex {
    pub entries: HashMap<String, BibEntry>,
}

impl BibIndex {
    /// Looks up a BibTeX entry by exact key first, then case-insensitively (per BibTeX rules).
    pub fn get_entry(&self, key: &str) -> Option<&BibEntry> {
        self.entries.get(key).or_else(|| {
            self.entries
                .values()
                .find(|e| e.key.eq_ignore_ascii_case(key))
        })
    }

    /// Scans `.bib` files under `workspace` and, when `bib_dir` resolves outside `workspace`,
    /// also scans `bib_dir` and merges both (ordered by workspace priority).
    pub fn scan_workspace(workspace: &Path, bib_dir: &str) -> Self {
        let mut index = Self::default();
        let target_dir = workspace.join(bib_dir);
        let mut bib_files = collect_workspace_files(workspace, Some(&["bib"]), &[]);
        let outside_ws = match (fs::canonicalize(workspace), fs::canonicalize(&target_dir)) {
            (Ok(cw), Ok(ct)) => !ct.starts_with(&cw),
            _ => !target_dir.starts_with(workspace),
        };
        if target_dir.is_dir() && outside_ws {
            let mut seen: std::collections::HashSet<PathBuf> = bib_files.iter().cloned().collect();
            for p in collect_workspace_files(&target_dir, Some(&["bib"]), &[]) {
                if seen.insert(p.clone()) {
                    bib_files.push(p);
                }
            }
            sort_paths_by_workspace_priority(workspace, &mut bib_files);
        }

        for path in bib_files {
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            for entry in parse_bib_file(&path, &content) {
                index.entries.entry(entry.key.clone()).or_insert(entry);
            }
        }

        index
    }
}

/// Parses all `@type{key, ...}` records in `content` anchored at `file`.
pub fn parse_bib_file(file: &Path, content: &str) -> Vec<BibEntry> {
    let mut entries = Vec::new();
    let bytes = content.as_bytes();
    let mut idx = 0usize;
    let mut prev_pos = 0usize;
    let mut prev_line = 1u32;

    while idx < bytes.len() {
        let Some(at_rel) = content[idx..].find('@') else {
            break;
        };
        let at_pos = idx + at_rel;
        let mut cur = at_pos + 1;

        while cur < bytes.len() && bytes[cur].is_ascii_alphabetic() {
            cur += 1;
        }
        let entry_type = content[at_pos + 1..cur].to_ascii_lowercase();
        if entry_type.is_empty() {
            idx = at_pos + 1;
            continue;
        }

        while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
            cur += 1;
        }
        let open_delim = match bytes.get(cur).copied() {
            Some(b'{') => b'}',
            Some(b'(') => b')',
            _ => {
                idx = cur.max(at_pos + 1);
                continue;
            }
        };

        let body_start = cur + 1;
        let Some(body_end) = find_matching_entry_end(content, cur, open_delim) else {
            idx = at_pos + 1;
            continue;
        };

        idx = body_end + 1;
        if matches!(entry_type.as_str(), "string" | "comment" | "preamble") {
            continue;
        }

        let body = &content[body_start..body_end];
        let Some(comma_rel) = body.find(',') else {
            continue;
        };
        let key = body[..comma_rel].trim().to_string();
        if key.is_empty() || key.contains(char::is_whitespace) {
            continue;
        }

        prev_line += content[prev_pos..at_pos]
            .bytes()
            .filter(|&b| b == b'\n')
            .count() as u32;
        prev_pos = at_pos;
        let line = prev_line;
        let fields = parse_bib_fields(&body[comma_rel + 1..]);

        let title = fields.get("title").cloned();
        let author = fields
            .get("author")
            .cloned()
            .or_else(|| fields.get("editor").cloned());
        let year = fields
            .get("year")
            .cloned()
            .or_else(|| fields.get("date").cloned());
        let venue = fields
            .get("booktitle")
            .cloned()
            .or_else(|| fields.get("journal").cloned())
            .or_else(|| fields.get("journaltitle").cloned())
            .or_else(|| fields.get("publisher").cloned())
            .or_else(|| fields.get("howpublished").cloned());
        let abstract_text = fields
            .get("abstract")
            .cloned()
            .or_else(|| fields.get("description").cloned());
        let note = fields.get("note").cloned();

        entries.push(BibEntry {
            key,
            entry_type,
            title,
            author,
            year,
            venue,
            abstract_text,
            note,
            file: file.to_path_buf(),
            line,
        });
    }

    entries
}

fn find_matching_entry_end(content: &str, open_idx: usize, close: u8) -> Option<usize> {
    let bytes = content.as_bytes();
    let open = bytes[open_idx];
    let mut depth = 1usize;
    let mut i = open_idx + 1;
    let mut in_quotes = false;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if b == b'"' && depth == 1 {
            in_quotes = !in_quotes;
        } else if !in_quotes {
            if b == open {
                depth += 1;
            } else if b == close {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

fn parse_bib_fields(raw: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let bytes = raw.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
        {
            i += 1;
        }
        let field_name = raw[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') || field_name.is_empty() {
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        let (val, next_i) = read_bib_value(raw, i);
        let cleaned = normalize_bib_value(&val);
        if !cleaned.is_empty() {
            out.insert(field_name, cleaned);
        }
        i = next_i;
    }
    out
}

fn read_bib_value(raw: &str, start: usize) -> (String, usize) {
    let bytes = raw.as_bytes();
    match bytes[start] {
        b'{' => {
            let mut depth = 1usize;
            let mut i = start + 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'{' {
                    depth += 1;
                } else if bytes[i] == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        return (raw[start + 1..i].to_string(), i + 1);
                    }
                }
                i += 1;
            }
            (raw[start + 1..].to_string(), bytes.len())
        }
        b'"' => {
            let mut depth = 0usize;
            let mut i = start + 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'{' {
                    depth += 1;
                } else if bytes[i] == b'}' {
                    depth = depth.saturating_sub(1);
                } else if bytes[i] == b'"' && depth == 0 {
                    return (raw[start + 1..i].to_string(), i + 1);
                }
                i += 1;
            }
            (raw[start + 1..].to_string(), bytes.len())
        }
        _ => {
            let mut i = start;
            while i < bytes.len() && bytes[i] != b',' && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            (raw[start..i].to_string(), i)
        }
    }
}

fn normalize_bib_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_ws = true;
    for ch in raw.chars() {
        if ch == '{' || ch == '}' {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiline_bib_fields_for_hover_and_detail() {
        let bib = r#"
@inproceedings{smith24leaf,
  author = {Alice Smith and Bob Lee},
  title = {{LocalLeaf}: Fast Local {LaTeX} Editing},
  booktitle = "Proceedings of {USENIX} {ATC}",
  year = {2024},
  abstract = {We present a lightweight editor.}
}

@misc{notes26,
  title = {Design Notes},
  note = {Accepted with best paper award.}
}
"#;
        let entries = parse_bib_file(Path::new("refs.bib"), bib);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].key, "smith24leaf");
        assert_eq!(entries[0].line, 2);
        assert_eq!(entries[0].year.as_deref(), Some("2024"));
        assert_eq!(
            entries[0].abstract_text.as_deref(),
            Some("We present a lightweight editor.")
        );
        assert_eq!(
            entries[0].short_preview(),
            "2024 — LocalLeaf: Fast Local LaTeX Editing"
        );
        assert_eq!(entries[1].key, "notes26");
        assert_eq!(
            entries[1].note.as_deref(),
            Some("Accepted with best paper award.")
        );
        assert!(entries[1].year.is_none());
    }
}
