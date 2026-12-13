//! Bidirectional coordinate conversions between PDF point space and `egui` screen pixels.

use eframe::egui;

/// Point in PDF user space (bottom-left origin, 1/72 inch points).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfPoint {
    pub x: f32,
    pub y: f32,
}

/// Axis-aligned rectangle in PDF user space (bottom-left origin, `top >= bottom`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfBox {
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
    pub top: f32,
}

impl PdfBox {
    /// Returns `true` if `pt` (in PDF bottom-left coordinates) lies inside this box.
    pub fn contains_point(&self, pt: PdfPoint) -> bool {
        pt.x >= self.left && pt.x <= self.right && pt.y >= self.bottom && pt.y <= self.top
    }
}

/// Quantizes a zoom/DPI scale factor into an integer cache key (0.01 precision)
/// so minor floating-point jitter does not thrash the GPU texture cache.
pub fn quantize_scale(scale: f32) -> u32 {
    (scale.clamp(0.1, 12.0) * 100.0).round() as u32
}

/// Bidirectional coordinate transform between PDF points (bottom-left origin,
/// shifted by any non-zero `CropBox` origin), SyncTeX points (top-left origin),
/// and `egui` screen logical pixels (top-left origin).
#[derive(Clone, Copy, Debug)]
pub struct PageTransform {
    pub page_rect: egui::Rect,
    pub scale: f32,
    pub crop_origin: PdfPoint,
}

impl PageTransform {
    /// Builds a transform for a rendered page rectangle given the page's width in PDF points.
    pub fn new(page_rect: egui::Rect, page_width_pt: f32) -> Self {
        Self::with_crop_origin(page_rect, page_width_pt, PdfPoint { x: 0.0, y: 0.0 })
    }

    /// Builds a transform accounting for a non-zero PDF `CropBox` `(left, bottom)` origin.
    pub fn with_crop_origin(
        page_rect: egui::Rect,
        page_width_pt: f32,
        crop_origin: PdfPoint,
    ) -> Self {
        let scale = if page_width_pt > 0.0 {
            page_rect.width() / page_width_pt
        } else {
            1.0
        };
        Self {
            page_rect,
            scale,
            crop_origin,
        }
    }

    /// Projects a point from PDF user space (bottom-left origin) to `egui` screen coordinates.
    pub fn pdf_to_screen(&self, pdf_pt: PdfPoint) -> egui::Pos2 {
        // Flip Y relative to `page_rect.bottom()` because PDF Y grows upward while screen Y grows downward.
        egui::pos2(
            self.page_rect.left() + (pdf_pt.x - self.crop_origin.x) * self.scale,
            self.page_rect.bottom() - (pdf_pt.y - self.crop_origin.y) * self.scale,
        )
    }

    /// Projects a point from `egui` screen coordinates back into PDF user-space points (bottom-left origin).
    pub fn screen_to_pdf(&self, pos: egui::Pos2) -> PdfPoint {
        let inv = if self.scale > 0.0 {
            1.0 / self.scale
        } else {
            1.0
        };
        PdfPoint {
            x: self.crop_origin.x + (pos.x - self.page_rect.left()) * inv,
            y: self.crop_origin.y + (self.page_rect.bottom() - pos.y) * inv,
        }
    }

    /// Projects an `egui` screen coordinate directly into SyncTeX coordinates (top-left origin, points).
    pub fn screen_to_synctex(&self, pos: egui::Pos2) -> (f32, f32) {
        let inv = if self.scale > 0.0 {
            1.0 / self.scale
        } else {
            1.0
        };
        (
            (pos.x - self.page_rect.left()) * inv,
            (pos.y - self.page_rect.top()) * inv,
        )
    }

    /// Converts a PDF rectangle (`top >= bottom`) into an `egui::Rect` (`top <= bottom`).
    pub fn rect_pdf_to_screen(&self, box_pt: &PdfBox) -> egui::Rect {
        let top_left = self.pdf_to_screen(PdfPoint {
            x: box_pt.left,
            y: box_pt.top,
        });
        let bottom_right = self.pdf_to_screen(PdfPoint {
            x: box_pt.right,
            y: box_pt.bottom,
        });
        egui::Rect::from_two_pos(top_left, bottom_right)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_pdf_and_screen_coordinates() {
        let page_rect = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(300.0, 400.0));
        let tx = PageTransform::new(page_rect, 600.0); // scale = 0.5
        let pt = PdfPoint { x: 120.0, y: 200.0 };
        let screen = tx.pdf_to_screen(pt);
        assert!((screen.x - 160.0).abs() < 1e-4);
        assert!((screen.y - 350.0).abs() < 1e-4);

        let back = tx.screen_to_pdf(screen);
        assert!((back.x - pt.x).abs() < 1e-4);
        assert!((back.y - pt.y).abs() < 1e-4);

        let (sx, sy) = tx.screen_to_synctex(egui::pos2(160.0, 150.0));
        assert!((sx - 120.0).abs() < 1e-4);
        assert!((sy - 200.0).abs() < 1e-4);
    }

    #[test]
    fn crop_origin_offsets_pdf_projection() {
        let page_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(500.0, 700.0));
        let tx = PageTransform::with_crop_origin(
            page_rect,
            500.0,
            PdfPoint { x: 50.0, y: 40.0 },
        );
        let screen = tx.pdf_to_screen(PdfPoint { x: 50.0, y: 40.0 });
        assert!((screen.x - 0.0).abs() < 1e-4);
        assert!((screen.y - 700.0).abs() < 1e-4);
    }

    #[test]
    fn pdf_box_maps_to_top_left_egui_rect() {
        let page_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 800.0));
        let tx = PageTransform::new(page_rect, 600.0); // scale = 1.0
        let screen_rect = tx.rect_pdf_to_screen(&PdfBox {
            left: 50.0,
            bottom: 100.0,
            right: 150.0,
            top: 200.0,
        });
        assert!((screen_rect.left() - 50.0).abs() < 1e-4);
        assert!((screen_rect.right() - 150.0).abs() < 1e-4);
        assert!((screen_rect.top() - 600.0).abs() < 1e-4);
        assert!((screen_rect.bottom() - 700.0).abs() < 1e-4);
    }
}
