//! Shared text diffing, hunk extraction, fuzzy/exact block location, and `egui` diff formatting.
//!
//! Used by AI Chat grammar diffs (`src/ui/panels/tabs/ai_chat/cards.rs`) and external file
//! modification conflict review (`src/fileops/sync.rs`, `src/ui/panels/document_pane.rs`).

use eframe::egui;

/// Max `old_tokens * new_tokens` cell count before falling back from exact LCS DP.
const MAX_LCS_CELLS: usize = 250_000;

/// Edit classification for a token or line segment in a diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Keep,
    Insert,
    Delete,
}

/// Contiguous modified block (hunk) between a local buffer and external content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    /// Zero-based start line in `local`.
    pub start_line: usize,
    /// Zero-based exclusive end line in `local`.
    pub end_line: usize,
    /// Original local text for this block.
    pub local_text: String,
    /// Incoming external text for this block.
    pub external_text: String,
    /// Starting character offset of `local_text` in `local`.
    pub start_char: usize,
    /// Exclusive ending character offset of `local_text` in `local`.
    pub end_char: usize,
}

fn tokenize_words(s: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut word_start: Option<usize> = None;

    for (idx, c) in s.char_indices() {
        if c.is_alphanumeric() {
            if word_start.is_none() {
                word_start = Some(idx);
            }
        } else {
            if let Some(ws) = word_start.take() {
                tokens.push(&s[ws..idx]);
            }
            tokens.push(&s[idx..idx + c.len_utf8()]);
        }
    }
    if let Some(ws) = word_start {
        tokens.push(&s[ws..]);
    }
    tokens
}

fn push_diff(out: &mut Vec<(DiffKind, String)>, kind: DiffKind, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some((last_kind, last_text)) = out.last_mut()
        && *last_kind == kind
    {
        last_text.push_str(text);
    } else {
        out.push((kind, text.to_string()));
    }
}

/// Computes a compacted word-level diff between `old` and `new`.
///
/// For multi-line inputs, anchors unchanged lines via [`compute_diff_hunks`] first so
/// long paragraphs never blow past `MAX_LCS_CELLS`, and falls back to pairwise line
/// word-diffing if a single changed hunk still exceeds `MAX_LCS_CELLS`.
pub fn compute_word_diff(old: &str, new: &str) -> Vec<(DiffKind, String)> {
    if old == new {
        return if old.is_empty() {
            Vec::new()
        } else {
            vec![(DiffKind::Keep, old.to_string())]
        };
    }

    let mut result = Vec::new();
    if old.contains('\n') || new.contains('\n') {
        let old_lines = split_lines_keep_ends(old);
        let hunks = compute_diff_hunks(old, new);
        let mut cursor = 0usize;
        for hunk in hunks {
            if cursor < hunk.start_line {
                push_diff(
                    &mut result,
                    DiffKind::Keep,
                    &old_lines[cursor..hunk.start_line].concat(),
                );
            }
            compute_word_diff_block(&hunk.local_text, &hunk.external_text, &mut result);
            cursor = hunk.end_line;
        }
        if cursor < old_lines.len() {
            push_diff(&mut result, DiffKind::Keep, &old_lines[cursor..].concat());
        }
    } else {
        compute_word_diff_block(old, new, &mut result);
    }
    result
}

/// Word-level LCS diff for a single changed block, appending compacted runs into `result`.
fn compute_word_diff_block(old: &str, new: &str, result: &mut Vec<(DiffKind, String)>) {
    let old_tokens = tokenize_words(old);
    let new_tokens = tokenize_words(new);

    let prefix = old_tokens
        .iter()
        .zip(new_tokens.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let old_rem = &old_tokens[prefix..];
    let new_rem = &new_tokens[prefix..];
    let suffix = old_rem
        .iter()
        .rev()
        .zip(new_rem.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_mid = &old_rem[..old_rem.len() - suffix];
    let new_mid = &new_rem[..new_rem.len() - suffix];

    if prefix > 0 {
        push_diff(result, DiffKind::Keep, &old_tokens[..prefix].concat());
    }

    if old_mid.is_empty() && new_mid.is_empty() {
        return;
    }

    if old_mid.len().saturating_mul(new_mid.len()) > MAX_LCS_CELLS {
        // Oversized multi-line hunk: diff aligned lines word-by-word instead of emitting
        // one giant Delete + Insert pair for the whole block.
        let old_mid_str = old_mid.concat();
        let new_mid_str = new_mid.concat();
        let old_lines = split_lines_keep_ends(&old_mid_str);
        let new_lines = split_lines_keep_ends(&new_mid_str);
        if old_lines.len() > 1 && new_lines.len() > 1 {
            let paired = old_lines.len().min(new_lines.len());
            for idx in 0..paired {
                let lo = old_lines[idx];
                let ln = new_lines[idx];
                let lo_toks = tokenize_words(lo);
                let ln_toks = tokenize_words(ln);
                if lo_toks.len().saturating_mul(ln_toks.len()) > MAX_LCS_CELLS {
                    push_diff(result, DiffKind::Delete, lo);
                    push_diff(result, DiffKind::Insert, ln);
                } else {
                    compute_word_diff_lcs(&lo_toks, &ln_toks, result);
                }
            }
            if old_lines.len() > paired {
                push_diff(result, DiffKind::Delete, &old_lines[paired..].concat());
            }
            if new_lines.len() > paired {
                push_diff(result, DiffKind::Insert, &new_lines[paired..].concat());
            }
        } else {
            push_diff(result, DiffKind::Delete, &old_mid_str);
            push_diff(result, DiffKind::Insert, &new_mid_str);
        }
    } else {
        compute_word_diff_lcs(old_mid, new_mid, result);
    }

    if suffix > 0 {
        push_diff(
            result,
            DiffKind::Keep,
            &old_tokens[old_tokens.len() - suffix..].concat(),
        );
    }
}

/// Runs exact LCS DP over pre-tokenized `old_mid` and `new_mid` slices using a single flat buffer.
fn compute_word_diff_lcs(old_mid: &[&str], new_mid: &[&str], result: &mut Vec<(DiffKind, String)>) {
    let cols = new_mid.len() + 1;
    let mut dp = vec![0u32; (old_mid.len() + 1) * cols];
    for i in 1..=old_mid.len() {
        for j in 1..=new_mid.len() {
            dp[i * cols + j] = if old_mid[i - 1] == new_mid[j - 1] {
                dp[(i - 1) * cols + (j - 1)] + 1
            } else {
                dp[(i - 1) * cols + j].max(dp[i * cols + (j - 1)])
            };
        }
    }

    let mut mid_ops = Vec::new();
    let mut i = old_mid.len();
    let mut j = new_mid.len();
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && old_mid[i - 1] == new_mid[j - 1] {
            mid_ops.push((DiffKind::Keep, old_mid[i - 1]));
            i -= 1;
            j -= 1;
        } else if j > 0 && (i == 0 || dp[i * cols + (j - 1)] >= dp[(i - 1) * cols + j]) {
            mid_ops.push((DiffKind::Insert, new_mid[j - 1]));
            j -= 1;
        } else {
            mid_ops.push((DiffKind::Delete, old_mid[i - 1]));
            i -= 1;
        }
    }
    mid_ops.reverse();
    for (kind, tok) in mid_ops {
        push_diff(result, kind, tok);
    }
}

/// Renders a colored inline word-diff `LayoutJob` shared by AI Index and conflict review cards.
pub fn build_diff_layout_job(
    old: &str,
    new: &str,
    font_id: egui::FontId,
    default_color: egui::Color32,
    c_err: egui::Color32,
    c_succ: egui::Color32,
) -> egui::text::LayoutJob {
    let diffs = compute_word_diff(old, new);
    let mut job = egui::text::LayoutJob::default();

    for (kind, text) in diffs {
        let (color, bg_color, is_strike) = match kind {
            DiffKind::Keep => (default_color, egui::Color32::TRANSPARENT, false),
            DiffKind::Insert => (
                c_succ,
                egui::Color32::from_rgba_unmultiplied(c_succ.r(), c_succ.g(), c_succ.b(), 40),
                false,
            ),
            DiffKind::Delete => (
                c_err,
                egui::Color32::from_rgba_unmultiplied(c_err.r(), c_err.g(), c_err.b(), 40),
                true,
            ),
        };

        let mut format = egui::TextFormat::simple(font_id.clone(), color);
        format.background = bg_color;
        if is_strike {
            format.strikethrough = egui::Stroke::new(1.0, color);
        }
        job.append(&text, 0.0, format);
    }

    job
}

/// Splits text into line slices preserving line endings so hunk joining round-trips cleanly.
fn split_lines_keep_ends(s: &str) -> Vec<&str> {
    if s.is_empty() {
        Vec::new()
    } else {
        s.split_inclusive('\n').collect()
    }
}

/// Precomputes starting character offset for each line in `lines` plus total char length.
fn line_char_offsets(lines: &[&str]) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(lines.len() + 1);
    let mut acc = 0usize;
    offsets.push(0);
    for l in lines {
        acc += l.chars().count();
        offsets.push(acc);
    }
    offsets
}

/// Computes contiguous line-level diff hunks between `local` and `external`.
///
/// Trims common prefix/suffix lines first so typical single-paragraph edits diff in O(changed lines).
pub fn compute_diff_hunks(local: &str, external: &str) -> Vec<DiffHunk> {
    if local == external {
        return Vec::new();
    }

    let old_lines = split_lines_keep_ends(local);
    let new_lines = split_lines_keep_ends(external);
    let old_offsets = line_char_offsets(&old_lines);

    let prefix = old_lines
        .iter()
        .zip(new_lines.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let old_rem = &old_lines[prefix..];
    let new_rem = &new_lines[prefix..];
    let suffix = old_rem
        .iter()
        .rev()
        .zip(new_rem.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();

    let old_mid = &old_rem[..old_rem.len() - suffix];
    let new_mid = &new_rem[..new_rem.len() - suffix];

    if old_mid.is_empty() && new_mid.is_empty() {
        return Vec::new();
    }

    if old_mid.len().saturating_mul(new_mid.len()) > MAX_LCS_CELLS {
        let start_line = prefix;
        let end_line = prefix + old_mid.len();
        return vec![DiffHunk {
            start_line,
            end_line,
            local_text: old_mid.concat(),
            external_text: new_mid.concat(),
            start_char: old_offsets[start_line],
            end_char: old_offsets[end_line],
        }];
    }

    let cols = new_mid.len() + 1;
    let mut dp = vec![0u32; (old_mid.len() + 1) * cols];
    for i in 1..=old_mid.len() {
        for j in 1..=new_mid.len() {
            dp[i * cols + j] = if old_mid[i - 1] == new_mid[j - 1] {
                dp[(i - 1) * cols + (j - 1)] + 1
            } else {
                dp[(i - 1) * cols + j].max(dp[i * cols + (j - 1)])
            };
        }
    }

    // Backtrack into matched anchor indices `(old_idx, new_idx)` inside `mid`.
    let mut anchors: Vec<(usize, usize)> = Vec::new();
    let mut i = old_mid.len();
    let mut j = new_mid.len();
    while i > 0 && j > 0 {
        if old_mid[i - 1] == new_mid[j - 1] {
            anchors.push((i - 1, j - 1));
            i -= 1;
            j -= 1;
        } else if dp[i * cols + (j - 1)] >= dp[(i - 1) * cols + j] {
            j -= 1;
        } else {
            i -= 1;
        }
    }
    anchors.reverse();
    anchors.push((old_mid.len(), new_mid.len()));

    let mut hunks = Vec::new();
    let mut cur_old = 0usize;
    let mut cur_new = 0usize;
    for (anc_old, anc_new) in anchors {
        if cur_old < anc_old || cur_new < anc_new {
            let start_line = prefix + cur_old;
            let end_line = prefix + anc_old;
            hunks.push(DiffHunk {
                start_line,
                end_line,
                local_text: old_mid[cur_old..anc_old].concat(),
                external_text: new_mid[cur_new..anc_new].concat(),
                start_char: old_offsets[start_line],
                end_char: old_offsets[end_line],
            });
        }
        cur_old = anc_old + 1;
        cur_new = anc_new + 1;
    }

    hunks
}

/// Locates `needle` inside `haystack`, preferring the match closest to `hint_char`.
///
/// For pure insertions (`needle.is_empty()`), returns the clamped `(hint_char, hint_char)`.
/// Falls back to trimmed line-by-line matching if exact substring matching fails due to
/// minor whitespace changes, returning **character** offsets suitable for `VirtualCodeEditor`.
pub fn locate_text_block(haystack: &str, needle: &str, hint_char: usize) -> Option<(usize, usize)> {
    let total_chars = haystack.chars().count();
    if needle.is_empty() {
        let pos = hint_char.min(total_chars);
        return Some((pos, pos));
    }

    // Pass 1: exact substring match, advancing char count incrementally in O(N).
    let mut best: Option<(usize, usize, usize)> = None;
    let needle_chars = needle.chars().count();
    let mut search_byte = 0usize;
    let mut search_char = 0usize;
    while let Some(rel_byte) = haystack[search_byte..].find(needle) {
        let start_byte = search_byte + rel_byte;
        let start_char = search_char + haystack[search_byte..start_byte].chars().count();
        let end_char = start_char + needle_chars;
        let dist = start_char.abs_diff(hint_char);
        if best.is_none_or(|(bd, _, _)| dist < bd) {
            best = Some((dist, start_char, end_char));
        }
        let step = haystack[start_byte..]
            .chars()
            .next()
            .map_or(1, char::len_utf8);
        search_byte = start_byte + step;
        search_char = start_char + 1;
    }
    if let Some((_, s, e)) = best {
        return Some((s, e));
    }

    // Pass 2: trimmed-line fallback when leading/trailing whitespace shifted slightly.
    let needle_lines: Vec<&str> = needle.lines().map(str::trim).collect();
    if needle_lines.is_empty() || needle_lines.iter().all(|l| l.is_empty()) {
        return None;
    }
    let hay_lines = split_lines_keep_ends(haystack);
    if needle_lines.len() > hay_lines.len() {
        return None;
    }
    let offsets = line_char_offsets(&hay_lines);
    let mut best_line: Option<(usize, usize, usize)> = None;
    for start_l in 0..=hay_lines.len() - needle_lines.len() {
        let matches = needle_lines
            .iter()
            .enumerate()
            .all(|(k, nl)| hay_lines[start_l + k].trim() == *nl);
        if matches {
            let s = offsets[start_l];
            let mut e = offsets[start_l + needle_lines.len()];
            // Preserve the following line boundary when `needle` omits a trailing newline.
            if !needle.ends_with('\n') {
                let last_line = hay_lines[start_l + needle_lines.len() - 1];
                let trailing_nl =
                    last_line.len() - crate::utils::strip_line_ending(last_line).len();
                e = e.saturating_sub(trailing_nl);
            }
            let dist = s.abs_diff(hint_char);
            if best_line.is_none_or(|(bd, _, _)| dist < bd) {
                best_line = Some((dist, s, e));
            }
        }
    }
    best_line.map(|(_, s, e)| (s, e))
}

/// Truncates `text` to at most `max_chars` Unicode scalar values in one pass, appending `"..."`.
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let mut out = String::with_capacity(max_chars.min(text.len()));
    for ch in chars.by_ref().take(max_chars) {
        out.push(ch);
    }
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

/// Returns `true` when `haystack` contains `needle` ignoring ASCII case (zero allocations).
#[inline]
pub fn contains_ci_ascii(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    nb.len() <= hb.len() && hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_word_diff_compacts_edits() {
        let diff = compute_word_diff("fast local cache", "fast adaptive cache");
        assert_eq!(
            diff,
            vec![
                (DiffKind::Keep, "fast ".into()),
                (DiffKind::Delete, "local".into()),
                (DiffKind::Insert, "adaptive".into()),
                (DiffKind::Keep, " cache".into()),
            ]
        );
    }

    #[test]
    fn compute_word_diff_handles_large_multiline_inputs_without_collapsing() {
        let mut old_lines = Vec::new();
        let mut new_lines = Vec::new();
        for i in 0..35 {
            old_lines.push(format!(
                "Line {i} keeps oldword{i} with steady prose context."
            ));
            new_lines.push(format!(
                "Line {i} keeps newword{i} with steady prose context."
            ));
        }
        let old = old_lines.join("\n");
        let new = new_lines.join("\n");
        // Sanity check that naive single-block LCS would exceed MAX_LCS_CELLS.
        let total_cells = tokenize_words(&old).len() * tokenize_words(&new).len();
        assert!(total_cells > MAX_LCS_CELLS);

        let diff = compute_word_diff(&old, &new);
        assert!(
            diff.iter()
                .any(|(k, t)| *k == DiffKind::Keep && t.contains("steady prose context."))
        );
        let reconstructed_new: String = diff
            .iter()
            .filter(|(k, _)| *k != DiffKind::Delete)
            .map(|(_, t)| t.as_str())
            .collect();
        let reconstructed_old: String = diff
            .iter()
            .filter(|(k, _)| *k != DiffKind::Insert)
            .map(|(_, t)| t.as_str())
            .collect();
        assert_eq!(reconstructed_old, old);
        assert_eq!(reconstructed_new, new);
    }

    #[test]
    fn compute_diff_hunks_extracts_separate_modified_blocks() {
        let local = "line1\nlocalA\nline3\nline4\nlocalB\nline6\n";
        let ext = "line1\nextA\nline3\nline4\nextB\nline6\n";
        let hunks = compute_diff_hunks(local, ext);
        assert_eq!(hunks.len(), 2);

        assert_eq!(hunks[0].start_line, 1);
        assert_eq!(hunks[0].end_line, 2);
        assert_eq!(hunks[0].local_text, "localA\n");
        assert_eq!(hunks[0].external_text, "extA\n");

        assert_eq!(hunks[1].start_line, 4);
        assert_eq!(hunks[1].end_line, 5);
        assert_eq!(hunks[1].local_text, "localB\n");
        assert_eq!(hunks[1].external_text, "extB\n");
    }

    #[test]
    fn locate_text_block_picks_closest_match_and_handles_utf8() {
        let text = "αβγ foo bar\nmiddle\nfoo bar\n";
        // Near end -> picks the second "foo bar".
        let hint_second = text.rfind("foo bar").unwrap();
        let hint_second_char = text[..hint_second].chars().count();
        let (s, e) = locate_text_block(text, "foo bar", hint_second_char).unwrap();
        let found: String = text.chars().skip(s).take(e - s).collect();
        assert_eq!(found, "foo bar");
        assert_eq!(s, hint_second_char);

        // Exact substring match preserves leading indentation.
        let indented = "  hello world\n";
        let (is, ie) = locate_text_block(indented, "hello world\n", 0).unwrap();
        assert_eq!((is, ie), (2, indented.chars().count()));

        // Trimmed-line fallback matches when indentation differs (tab vs spaces).
        let (ts, te) = locate_text_block("\thello world\n", "  hello world\n", 0).unwrap();
        assert_eq!((ts, te), (0, "\thello world\n".chars().count()));
    }
}
