//! Shared data types for the cutting pipeline.

use image::RgbaImage;
use serde::{Deserialize, Serialize};

/// A pixel rectangle with a top-left origin. Coordinates are inclusive-exclusive:
/// `x + width <= image_width`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    pub fn bottom(&self) -> u32 {
        self.y.saturating_add(self.height)
    }

    pub fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    pub fn aspect(&self) -> f32 {
        if self.height == 0 {
            f32::INFINITY
        } else {
            self.width as f32 / self.height as f32
        }
    }

    /// Expand in all directions by `pad` pixels, clamped to `bounds`.
    pub fn padded(&self, pad: i64, bounds: (u32, u32)) -> Self {
        let x = (self.x as i64 - pad).clamp(0, i64::from(bounds.0)) as u32;
        let y = (self.y as i64 - pad).clamp(0, i64::from(bounds.1)) as u32;
        let right = (self.right() as i64 + pad).clamp(0, i64::from(bounds.0)) as u32;
        let bottom = (self.bottom() as i64 + pad).clamp(0, i64::from(bounds.1)) as u32;
        Self::new(x, y, right.saturating_sub(x), bottom.saturating_sub(y))
    }

    /// Crop an RGBA image. The returned image is never larger than `self`.
    pub fn crop(&self, image: &RgbaImage) -> RgbaImage {
        let x = self.x.min(image.width());
        let y = self.y.min(image.height());
        let w = self.width.min(image.width() - x);
        let h = self.height.min(image.height() - y);
        image::imageops::crop_imm(image, x, y, w, h).to_image()
    }
}

/// A floating point rectangle used for PDF text boxes, before rasterisation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RectF {
    pub fn from_edges(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            x: left,
            y: top,
            width: (right - left).max(0.0),
            height: (bottom - top).max(0.0),
        }
    }

    pub fn center_x(&self) -> f32 {
        self.x + self.width / 2.0
    }

    pub fn center_y(&self) -> f32 {
        self.y + self.height / 2.0
    }

    pub fn union(&self, other: &Self) -> Self {
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Self::from_edges(left, top, right, bottom)
    }

    /// Convert to pixel coordinates of a rendered page.
    pub fn to_pixels(&self, scale_x: f32, scale_y: f32) -> RectF {
        RectF {
            x: self.x * scale_x,
            y: self.y * scale_y,
            width: self.width * scale_x,
            height: self.height * scale_y,
        }
    }
}

/// A positioned text run, in pixel coordinates of a rendered page.
#[derive(Clone, Debug, PartialEq)]
pub struct TextBox {
    pub text: String,
    pub rect: RectF,
}

impl TextBox {
    pub fn new(text: String, rect: RectF) -> Self {
        Self { text, rect }
    }

    /// Move the box by an offset, e.g. after cropping a page.
    pub fn translated(&self, dx: f32, dy: f32) -> Self {
        Self {
            text: self.text.clone(),
            rect: RectF {
                x: self.rect.x + dx,
                y: self.rect.y + dy,
                width: self.rect.width,
                height: self.rect.height,
            },
        }
    }
}

/// Keep the text boxes inside `rect` and express them relative to its origin.
pub fn words_in_rect(words: &[TextBox], rect: &Rect) -> Vec<TextBox> {
    words
        .iter()
        .filter(|word| {
            word.rect.center_x() >= rect.x as f32
                && word.rect.center_x() <= rect.right() as f32
                && word.rect.center_y() >= rect.y as f32
                && word.rect.center_y() <= rect.bottom() as f32
        })
        .map(|word| word.translated(-(rect.x as f32), -(rect.y as f32)))
        .collect()
}

/// Where a page came from and which page of a multi-page source it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Pdf { page: usize, total_pages: usize },
    Image,
}

impl SourceKind {
    pub fn label(&self) -> String {
        match self {
            Self::Pdf { page, total_pages } => format!("PDF · Seite {page}/{total_pages}"),
            Self::Image => "Bild".to_owned(),
        }
    }
}

/// One renderable page, either a PDF page or an image file.
#[derive(Clone, Debug)]
pub struct SourcePage {
    pub name: String,
    pub path: std::path::PathBuf,
    pub kind: SourceKind,
    pub image: RgbaImage,
    /// Visible words with pixel coordinates. Empty for plain image files.
    pub words: Vec<TextBox>,
}

/// How the crop was determined; shown in the UI so users can judge the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropMethod {
    /// Almost exactly 100x150 mm already, nothing to cut.
    FullPage,
    /// A vertical whitespace gap separated a receipt from the label on the right.
    RightSideGap,
    /// A horizontal whitespace gap separated the label from a receipt below.
    TopSideGap,
    /// A printed cut line (with scissors) separated the label on the right.
    CutLineRight,
    /// A printed cut line (with scissors) separated the label at the top.
    CutLineTop,
    /// No clear gap found: used the standard right-half fallback.
    FallbackRightHalf,
    /// No useful content found at all: conservative right-half fallback.
    EmptyPage,
    /// The user adjusted the crop rectangle manually.
    Manual,
}

impl CropMethod {
    pub fn description(self) -> &'static str {
        match self {
            Self::FullPage => "Seite ist bereits im Label-Format",
            Self::RightSideGap => "Label rechts (Leerzeile erkannt)",
            Self::TopSideGap => "Label oben (Leerzeile erkannt)",
            Self::CutLineRight => "Label rechts (Schnittlinie erkannt)",
            Self::CutLineTop => "Label oben (Schnittlinie erkannt)",
            Self::FallbackRightHalf => "Standard-Ausschnitt rechte Seite",
            Self::EmptyPage => "Leere Seite – rechte Hälfte",
            Self::Manual => "Manuell nachjustiert",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropResult {
    pub rect: Rect,
    pub method: CropMethod,
    /// Heuristic confidence in [0, 1].
    pub confidence: f32,
}

/// Quarter turns clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rotation {
    #[default]
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl Rotation {
    /// Number of clockwise quarter turns.
    pub fn cw_steps(self) -> u8 {
        match self {
            Self::Deg0 => 0,
            Self::Deg90 => 1,
            Self::Deg180 => 2,
            Self::Deg270 => 3,
        }
    }

    pub fn from_steps(steps: u8) -> Self {
        match steps % 4 {
            0 => Self::Deg0,
            1 => Self::Deg90,
            2 => Self::Deg180,
            _ => Self::Deg270,
        }
    }

    pub fn combine(self, other: Self) -> Self {
        Self::from_steps(self.cw_steps() + other.cw_steps())
    }

    pub fn inverse(self) -> Self {
        Self::from_steps(4 - self.cw_steps())
    }

    pub fn degrees(self) -> u16 {
        self.cw_steps() as u16 * 90
    }

    pub fn label(self) -> String {
        format!("{}°", self.degrees())
    }

    pub fn apply(self, image: &RgbaImage) -> RgbaImage {
        match self {
            Self::Deg0 => image.clone(),
            Self::Deg90 => image::imageops::rotate90(image),
            Self::Deg180 => image::imageops::rotate180(image),
            Self::Deg270 => image::imageops::rotate270(image),
        }
    }

    /// Rotate positioned text boxes together with the page image.
    pub fn apply_to_words(self, words: &[TextBox], dimensions: (u32, u32)) -> Vec<TextBox> {
        let (w, h) = (dimensions.0 as f32, dimensions.1 as f32);
        words
            .iter()
            .map(|word| {
                let r = word.rect;
                let rect = match self {
                    Self::Deg0 => r,
                    Self::Deg90 => {
                        RectF::from_edges(h - (r.y + r.height), r.x, h - r.y, r.x + r.width)
                    }
                    Self::Deg180 => RectF::from_edges(
                        w - (r.x + r.width),
                        h - (r.y + r.height),
                        w - r.x,
                        h - r.y,
                    ),
                    Self::Deg270 => {
                        RectF::from_edges(r.y, w - (r.x + r.width), r.y + r.height, w - r.x)
                    }
                };
                TextBox::new(word.text.clone(), rect)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_padding_is_clamped_to_image() {
        let rect = Rect::new(10, 20, 30, 40);
        assert_eq!(rect.padded(5, (50, 70)), Rect::new(5, 15, 40, 50));
        assert_eq!(rect.padded(100, (50, 70)), Rect::new(0, 0, 50, 70));
    }

    #[test]
    fn words_rotate_with_the_page() {
        let words = vec![TextBox::new(
            "DHL".to_owned(),
            RectF::from_edges(10.0, 20.0, 60.0, 40.0),
        )];
        let rotated = Rotation::Deg90.apply_to_words(&words, (100, 200));
        assert_eq!(rotated[0].rect.x, 160.0);
        assert_eq!(rotated[0].rect.y, 10.0);
        assert_eq!(rotated[0].rect.width, 20.0);
        assert_eq!(rotated[0].rect.height, 50.0);
        let back = Rotation::Deg270.apply_to_words(&rotated, (200, 100));
        assert_eq!(back[0].rect, words[0].rect);
    }

    #[test]
    fn rotation_composition_wraps_around() {
        assert_eq!(Rotation::Deg270.combine(Rotation::Deg90), Rotation::Deg0);
        assert_eq!(Rotation::Deg90.inverse(), Rotation::Deg270);
        assert_eq!(Rotation::from_steps(5), Rotation::Deg90);
    }
}
