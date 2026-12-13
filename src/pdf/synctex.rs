//! Bidirectional SyncTeX lookup (forward: `.tex` -> PDF, inverse: PDF -> `.tex`).
//!
//! Uses pure-Rust `synctex-parser` as the primary engine and falls back to the
//! system `synctex` CLI when needed.

use crate::pdf::transform::PdfBox;
use std::path::{Path, PathBuf};
use std::process::Command;
use synctex_parser::{
    ForwardSource, InversePoint, Operation, SyncTeXCache, resolve_forward_with_selector,
    resolve_inverse_with_cache,
};

/// Target PDF page and highlight box returned by SyncTeX forward search.
#[derive(Clone, Debug)]
pub struct ForwardJumpResult {
    /// Zero-based PDF page index.
    pub page: usize,
    /// Target highlight rectangle in PDF bottom-left coordinates (points).
    pub rect: PdfBox,
}

/// Source file location returned by SyncTeX inverse search.
#[derive(Clone, Debug)]
pub struct InverseJumpResult {
    /// Path to the `.tex` source file reported by SyncTeX.
    pub file: PathBuf,
    /// One-based source line.
    pub line: u32,
    /// One-based source column.
    pub column: u32,
}

/// Performs forward search (editor source location -> PDF page and rectangle).
/// Uses pure-Rust `synctex-parser` first and falls back to the system `synctex` CLI.
pub fn forward_search(
    pdf_path: &Path,
    tex_file: &Path,
    line: u32,
    column: u32,
    build_dir: Option<&Path>,
    page_sizes: &[(f32, f32)],
) -> Result<ForwardJumpResult, String> {
    let line = line.max(1);
    let column = column.max(1);

    let context = ForwardSource {
        best_guess: true,
        anchor_only: false,
        page_hint: None,
        build_directory: build_dir,
    };

    match resolve_forward_with_selector(
        pdf_path,
        tex_file,
        line,
        column,
        context,
        |_pdf, _candidates, _word, anchor| Ok(anchor),
    ) {
        Ok(req) => {
            let page_idx = req.page.saturating_sub(1) as usize;
            let page_height = page_sizes
                .get(page_idx)
                .map(|(_, h)| *h)
                .unwrap_or(792.0);
            let r = req.rect();
            let rect = synctex_top_rect_to_pdf_box(
                r.left,
                r.top,
                r.right,
                r.bottom,
                page_height,
            );
            Ok(ForwardJumpResult {
                page: page_idx,
                rect,
            })
        }
        Err(primary_err) => {
            if let Ok(cli_res) = forward_search_cli(pdf_path, tex_file, line, column, page_sizes) {
                return Ok(cli_res);
            }
            Err(format!("SyncTeX forward search failed: {}", primary_err))
        }
    }
}

/// Performs inverse search (PDF point -> source file, line, column).
/// `pdf_y_from_bottom` is in PDF user-space points (bottom-left origin).
pub fn inverse_search(
    pdf_path: &Path,
    page_index: usize,
    pdf_x: f32,
    pdf_y_from_bottom: f32,
    page_height_pt: f32,
    cache: &mut SyncTeXCache,
) -> Result<InverseJumpResult, String> {
    let page_1based = (page_index + 1) as u32;
    // SyncTeX expects top-down Y coordinates, whereas `pdf_y_from_bottom` is PDF bottom-up.
    let y_from_top = (page_height_pt - pdf_y_from_bottom).clamp(0.0, page_height_pt.max(0.0));
    let point = InversePoint {
        page: page_1based,
        x: pdf_x.max(0.0),
        y_from_top,
        page_height_pt,
    };
    let op = Operation::default();

    match resolve_inverse_with_cache(pdf_path, point, None, 24, &op, true, Some(cache)) {
        Ok(res) => Ok(InverseJumpResult {
            file: PathBuf::from(&res.location.file),
            line: res.location.line.max(1),
            column: res.location.column.max(1) as u32,
        }),
        Err(primary_err) => {
            if let Ok(cli_res) = inverse_search_cli(pdf_path, page_1based, pdf_x, y_from_top) {
                return Ok(cli_res);
            }
            Err(format!("SyncTeX inverse search failed: {}", primary_err))
        }
    }
}

/// Converts SyncTeX top-down page coordinates into PDF bottom-left `PdfBox` points,
/// enforcing a minimum highlight size so zero-height/width TeX boxes stay visible.
fn synctex_top_rect_to_pdf_box(
    left: f32,
    top_from_top: f32,
    right: f32,
    bottom_from_top: f32,
    page_height_pt: f32,
) -> PdfBox {
    let width = (right - left).max(12.0);
    let height = (bottom_from_top - top_from_top).max(12.0);
    let pdf_top = (page_height_pt - top_from_top).clamp(0.0, page_height_pt);
    let pdf_bottom = (pdf_top - height).max(0.0);
    PdfBox {
        left: left.max(0.0),
        bottom: pdf_bottom,
        right: (left.max(0.0)) + width,
        top: pdf_top,
    }
}

fn forward_search_cli(
    pdf_path: &Path,
    tex_file: &Path,
    line: u32,
    column: u32,
    page_sizes: &[(f32, f32)],
) -> Result<ForwardJumpResult, String> {
    let input_arg = format!("{}:{}:{}", line, column, tex_file.display());
    let out = Command::new("synctex")
        .arg("view")
        .arg("-i")
        .arg(&input_arg)
        .arg("-o")
        .arg(pdf_path)
        .output()
        .map_err(|e| format!("Failed to invoke synctex CLI: {}", e))?;

    if !out.status.success() {
        return Err(format!("synctex view exited with {}", out.status));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_synctex_view_output(&stdout, page_sizes)
        .ok_or_else(|| "No SyncTeX forward match found".to_string())
}

fn inverse_search_cli(
    pdf_path: &Path,
    page_1based: u32,
    x_pt: f32,
    y_from_top_pt: f32,
) -> Result<InverseJumpResult, String> {
    let out_arg = format!("{}:{:.2}:{:.2}:{}", page_1based, x_pt, y_from_top_pt, pdf_path.display());
    let out = Command::new("synctex")
        .arg("edit")
        .arg("-o")
        .arg(&out_arg)
        .output()
        .map_err(|e| format!("Failed to invoke synctex CLI: {}", e))?;

    if !out.status.success() {
        return Err(format!("synctex edit exited with {}", out.status));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_synctex_edit_output(&stdout)
        .ok_or_else(|| "No SyncTeX inverse match found".to_string())
}

fn parse_synctex_view_output(output: &str, page_sizes: &[(f32, f32)]) -> Option<ForwardJumpResult> {
    let mut page: Option<usize> = None;
    let mut h: f32 = 0.0;
    let mut v: f32 = 0.0;
    let mut w: f32 = 72.0;
    let mut height: f32 = 14.0;

    for raw in output.lines() {
        let line = raw.trim();
        if let Some(val) = line.strip_prefix("Page:") {
            if let Ok(p) = val.trim().parse::<usize>() {
                page = Some(p.saturating_sub(1));
            }
        } else if let Some(val) = line.strip_prefix("h:") {
            h = val.trim().parse().unwrap_or(h);
        } else if let Some(val) = line.strip_prefix("v:") {
            v = val.trim().parse().unwrap_or(v);
        } else if let Some(val) = line.strip_prefix("W:") {
            w = val.trim().parse().unwrap_or(w);
        } else if let Some(val) = line.strip_prefix("H:") {
            height = val.trim().parse().unwrap_or(height);
            if let Some(page_idx) = page {
                let page_height = page_sizes
                    .get(page_idx)
                    .map(|(_, ph)| *ph)
                    .unwrap_or(792.0);
                let rect = synctex_top_rect_to_pdf_box(h, v - height, h + w, v, page_height);
                return Some(ForwardJumpResult {
                    page: page_idx,
                    rect,
                });
            }
        }
    }
    None
}

fn parse_synctex_edit_output(output: &str) -> Option<InverseJumpResult> {
    let mut file: Option<PathBuf> = None;
    let mut line_num: Option<u32> = None;
    let mut col_num: u32 = 1;

    for raw in output.lines() {
        let line = raw.trim();
        if let Some(val) = line.strip_prefix("Input:") {
            file = Some(PathBuf::from(val.trim()));
        } else if let Some(val) = line.strip_prefix("Line:") {
            line_num = val.trim().parse::<u32>().ok();
        } else if let Some(val) = line.strip_prefix("Column:") {
            if let Ok(c) = val.trim().parse::<i32>() {
                col_num = if c > 0 { c as u32 } else { 1 };
            }
            if let (Some(f), Some(l)) = (file.clone(), line_num) {
                return Some(InverseJumpResult {
                    file: f,
                    line: l.max(1),
                    column: col_num,
                });
            }
        }
    }

    if let (Some(f), Some(l)) = (file, line_num) {
        Some(InverseJumpResult {
            file: f,
            line: l.max(1),
            column: col_num,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synctex_view_cli_output() {
        let sample = "\
SyncTeX result begin
Output:main.pdf
Page:2
x:72.0
y:200.0
h:72.0
v:212.0
W:140.0
H:12.0
before:
offset:0
middle:
after:
SyncTeX result end
";
        let res = parse_synctex_view_output(sample, &[(612.0, 792.0), (612.0, 792.0)]).unwrap();
        assert_eq!(res.page, 1);
        assert!((res.rect.left - 72.0).abs() < 1e-4);
        assert!((res.rect.top - (792.0 - 200.0)).abs() < 1e-4);
        assert!((res.rect.bottom - (792.0 - 212.0)).abs() < 1e-4);
    }

    #[test]
    fn parses_synctex_edit_cli_output() {
        let sample = "\
SyncTeX result begin
Output:main.pdf
Input:chapters/intro.tex
Line:42
Column:7
Offset:0
Context:
SyncTeX result end
";
        let res = parse_synctex_edit_output(sample).unwrap();
        assert_eq!(res.file, PathBuf::from("chapters/intro.tex"));
        assert_eq!(res.line, 42);
        assert_eq!(res.column, 7);
    }
}
