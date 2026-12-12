//! Automatic quarter-turn detection for extracted labels.
//!
//! Two independent cues are used:
//!
//! * **Barcode geometry.** A 1D barcode consists of vertical bars. In an
//!   upright label there are many dark/light transitions when scanning a row,
//!   but few when scanning a column. If the column transitions dominate, the
//!   label was rotated by 90° or 270°.
//! * **Text geometry / logo position.** The DHL wordmark sits at the top of an
//!   upright label. A text box containing "DHL" in the lower half, or a strong
//!   ink concentration at the bottom, indicates a 180° rotation.
//!
//! The result is a heuristic. The UI always offers manual rotation buttons so
//! the user can correct unusual layouts.

use image::RgbaImage;

use crate::core::types::{Rotation, TextBox};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotationAnalysis {
    pub rotation: Rotation,
    pub confidence: f32,
    pub reason: &'static str,
}

impl RotationAnalysis {
    fn new(rotation: Rotation, confidence: f32, reason: &'static str) -> Self {
        Self {
            rotation,
            confidence,
            reason,
        }
    }
}

struct Scan {
    /// Transitions per sampled row, scanning left-to-right.
    row_h: Vec<f32>,
    /// Transitions per sampled column, scanning top-to-bottom.
    col_v: Vec<f32>,
    step: u32,
}

fn scan_transitions(image: &RgbaImage) -> Scan {
    let (w, h) = image.dimensions();
    let step = w.max(h).div_ceil(900).max(1);
    let dark = |x: u32, y: u32| {
        let p = image.get_pixel(x, y);
        if p[3] < 32 {
            return false;
        }
        (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000 < 150
    };

    let mut row_h = Vec::new();
    let mut y = step / 2;
    while y < h {
        let mut transitions = 0u32;
        let mut previous = false;
        for x in (step / 2..w).step_by(step as usize) {
            let current = dark(x, y);
            if current != previous {
                transitions += 1;
            }
            previous = current;
        }
        row_h.push(transitions as f32 * step as f32);
        y += step;
    }

    let mut col_v = Vec::new();
    let mut x = step / 2;
    while x < w {
        let mut transitions = 0u32;
        let mut previous = false;
        for y in (step / 2..h).step_by(step as usize) {
            let current = dark(x, y);
            if current != previous {
                transitions += 1;
            }
            previous = current;
        }
        col_v.push(transitions as f32 * step as f32);
        x += step;
    }

    Scan { row_h, col_v, step }
}

/// Infer the direction of rotated text from the order in which the PDF text
/// layer emits words. For text rotated 90° CCW the words advance upwards in
/// the rendered image (90° CW needed to read them); for 90° CW they advance
/// downwards (270° CW needed).
fn reading_direction(words: &[TextBox]) -> Option<Rotation> {
    let mut up = 0usize;
    let mut down = 0usize;
    for pair in words.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let same_column =
            (a.rect.center_x() - b.rect.center_x()).abs() <= a.rect.width.max(b.rect.width) * 0.9;
        let dy = b.rect.center_y() - a.rect.center_y();
        if same_column && dy.abs() > a.rect.height.max(b.rect.height) * 0.4 {
            if dy < 0.0 {
                up += 1;
            } else {
                down += 1;
            }
        }
    }
    if up > down {
        Some(Rotation::Deg90)
    } else if down > up {
        Some(Rotation::Deg270)
    } else {
        None
    }
}

fn weighted_centroid(profile: &[f32], step: u32) -> f32 {
    let total: f32 = profile.iter().sum();
    if total <= f32::EPSILON {
        return 0.5;
    }
    let sum: f32 = profile
        .iter()
        .enumerate()
        .map(|(i, &v)| v * ((i as f32 + 0.5) * step as f32))
        .sum();
    sum / total
}

/// Detect the rotation that makes the label readable.
pub fn analyze_rotation(image: &RgbaImage, words: &[TextBox]) -> RotationAnalysis {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return RotationAnalysis::new(Rotation::Deg0, 0.0, "leeres Bild");
    }
    let scan = scan_transitions(image);
    if scan.row_h.is_empty() || scan.col_v.is_empty() {
        return RotationAnalysis::new(Rotation::Deg0, 0.0, "keine Daten");
    }

    let h_avg = scan.row_h.iter().sum::<f32>() / scan.row_h.len() as f32;
    let v_avg = scan.col_v.iter().sum::<f32>() / scan.col_v.len() as f32;

    // Tall word boxes are the most reliable cue for rotated text on DHL's
    // online-franking PDFs (whose page is sometimes rotated via /Rotate and
    // sometimes not). Without a text layer fall back to barcode geometry.
    let tall_words = words
        .iter()
        .filter(|word| word.rect.height > word.rect.width * 1.3)
        .count();
    let wide_words = words
        .iter()
        .filter(|word| word.rect.width > word.rect.height * 1.3)
        .count();
    let sideways = if tall_words + wide_words >= 4 {
        tall_words > wide_words
    } else {
        v_avg > h_avg * 1.2 && v_avg > 20.0
    };

    if sideways {
        // In an upright label the barcode sits at the bottom. A 90° CW
        // rotation moves it to the left (needs 270° CW to undo); a 90° CCW
        // rotation moves it to the right (needs 90° CW to undo). The text
        // reading order is even more reliable when a text layer exists.
        let cx = weighted_centroid(&scan.col_v, scan.step);
        let ratio = v_avg / h_avg.max(1.0);
        if let Some(direction) = reading_direction(words) {
            let reason = if direction == Rotation::Deg90 {
                "Text läuft nach oben – 90° nötig"
            } else {
                "Text läuft nach unten – 270° nötig"
            };
            return RotationAnalysis::new(direction, 0.85, reason);
        }
        if cx < w as f32 / 2.0 {
            RotationAnalysis::new(
                Rotation::Deg270,
                (0.6 + ratio * 0.05).min(0.9),
                "Barcode links – 270° nötig",
            )
        } else {
            RotationAnalysis::new(
                Rotation::Deg90,
                (0.6 + ratio * 0.05).min(0.9),
                "Barcode rechts – 90° nötig",
            )
        }
    } else {
        let logo_bottom = words.iter().any(|word| {
            word.text.to_ascii_lowercase().starts_with("dhl")
                && word.rect.width >= word.rect.height * 1.2
                && word.rect.center_y() > h as f32 * 0.62
        });
        if logo_bottom {
            RotationAnalysis::new(Rotation::Deg180, 0.8, "DHL-Logo unten")
        } else {
            // Without a text layer there is no reliable 180° cue: barcode bars
            // look identical after a half turn. The UI offers a manual button.
            RotationAnalysis::new(Rotation::Deg0, 0.65, "Barcode aufrecht")
        }
    }
}

/// Convenience wrapper returning only the rotation.
pub fn detect_rotation(image: &RgbaImage, words: &[TextBox]) -> Rotation {
    analyze_rotation(image, words).rotation
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::types::RectF;
    use image::{Rgba, RgbaImage};

    fn upright_fixture() -> RgbaImage {
        let mut img = RgbaImage::from_pixel(300, 450, Rgba([255, 255, 255, 255]));
        // Text-like ink in the upper part.
        for y in (30..150).step_by(12) {
            for x in 30..270 {
                if x % 7 < 4 {
                    img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
                }
            }
        }
        // Dense barcode (vertical bars) in the lower part.
        for y in 300..430 {
            for x in 30..270 {
                if x % 4 < 2 {
                    img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
                }
            }
        }
        img
    }

    #[test]
    fn upright_barcode_is_detected() {
        let result = analyze_rotation(&upright_fixture(), &[]);
        assert_eq!(result.rotation, Rotation::Deg0, "{result:?}");
    }

    #[test]
    fn ninety_degree_rotation_is_detected_and_reversible() {
        let rotated = image::imageops::rotate90(&upright_fixture());
        let result = analyze_rotation(&rotated, &[]);
        assert_eq!(result.rotation, Rotation::Deg270, "{result:?}");
        let restored = result.rotation.apply(&rotated);
        assert_eq!(restored.dimensions(), (300, 450));
    }

    #[test]
    fn two_hundred_seventy_degree_rotation_is_detected() {
        let rotated = image::imageops::rotate270(&upright_fixture());
        let result = analyze_rotation(&rotated, &[]);
        assert_eq!(result.rotation, Rotation::Deg90, "{result:?}");
    }

    #[test]
    fn tall_rotated_logo_does_not_trigger_180() {
        let img = upright_fixture();
        let rotated = image::imageops::rotate90(&img);
        let words = vec![TextBox::new(
            "DHL".to_owned(),
            RectF::from_edges(20.0, 300.0, 40.0, 400.0),
        )];
        let result = analyze_rotation(&rotated, &words);
        assert_ne!(result.rotation, Rotation::Deg180, "{result:?}");
    }

    #[test]
    fn logo_at_bottom_indicates_180_degrees() {
        let img = upright_fixture();
        let words = vec![TextBox::new(
            "DHL".to_owned(),
            RectF::from_edges(40.0, 400.0, 120.0, 430.0),
        )];
        let result = analyze_rotation(&img, &words);
        assert_eq!(result.rotation, Rotation::Deg180, "{result:?}");
    }
}
