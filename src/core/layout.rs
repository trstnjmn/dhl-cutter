//! Composition of the extracted label into the final 100 x 150 mm PNG.

use std::io::Cursor;

use anyhow::Result;
use image::imageops::{FilterType, overlay, resize};
use image::{Rgba, RgbaImage};

use crate::core::types::Rotation;

pub const LABEL_WIDTH_MM: f32 = 100.0;
pub const LABEL_HEIGHT_MM: f32 = 150.0;

/// Pixel size of a 100 x 150 mm label at the given DPI.
pub fn output_pixels(dpi: u16) -> (u32, u32) {
    (
        (LABEL_WIDTH_MM / 25.4 * dpi as f32).round() as u32,
        (LABEL_HEIGHT_MM / 25.4 * dpi as f32).round() as u32,
    )
}

/// Millimetres to pixels at the given DPI.
pub fn mm_to_px(mm: f32, dpi: u16) -> i64 {
    (mm / 25.4 * dpi as f32).round() as i64
}

/// Rotate, scale and centre the crop on a white 100 x 150 mm canvas.
///
/// The aspect ratio is always preserved: the image is fitted into the canvas
/// (minus `fit_margin_mm` on every side) and any remaining space stays white.
pub fn compose_label(
    crop: &RgbaImage,
    rotation: Rotation,
    dpi: u16,
    fit_margin_mm: f32,
) -> RgbaImage {
    let (target_w, target_h) = output_pixels(dpi);
    let rotated = rotation.apply(crop);
    let margin = mm_to_px(fit_margin_mm.max(0.0), dpi)
        .clamp(0, target_w.min(target_h) as i64 / 2 - 1) as u32;
    let inner_w = target_w.saturating_sub(2 * margin).max(1);
    let inner_h = target_h.saturating_sub(2 * margin).max(1);

    let scale =
        (inner_w as f32 / rotated.width() as f32).min(inner_h as f32 / rotated.height() as f32);
    let new_w = ((rotated.width() as f32 * scale).round() as u32)
        .max(1)
        .min(inner_w);
    let new_h = ((rotated.height() as f32 * scale).round() as u32)
        .max(1)
        .min(inner_h);
    let fitted = if (new_w, new_h) == rotated.dimensions() {
        rotated
    } else {
        resize(&rotated, new_w, new_h, FilterType::Lanczos3)
    };

    let mut canvas = RgbaImage::from_pixel(target_w, target_h, Rgba([255, 255, 255, 255]));
    let x = (target_w - new_w) / 2;
    let y = (target_h - new_h) / 2;
    overlay(&mut canvas, &fitted, x as i64, y as i64);
    canvas
}

/// Encode an image as PNG bytes.
pub fn encode_png(image: &RgbaImage) -> Result<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image.clone()).write_to(&mut bytes, image::ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

/// Save an image as a PNG file.
pub fn save_png(image: &RgbaImage, path: &std::path::Path) -> Result<()> {
    std::fs::write(path, encode_png(image)?)
        .map_err(|e| anyhow::anyhow!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_dpi_pixel_sizes() {
        assert_eq!(output_pixels(203), (799, 1199));
        assert_eq!(output_pixels(300), (1181, 1772));
    }

    #[test]
    fn composed_label_has_exact_output_size() {
        let crop = RgbaImage::from_pixel(400, 600, Rgba([10, 20, 30, 255]));
        let result = compose_label(&crop, Rotation::Deg90, 203, 2.0);
        assert_eq!(result.dimensions(), output_pixels(203));
    }

    #[test]
    fn aspect_ratio_is_preserved_and_content_is_centred() {
        let crop = RgbaImage::from_pixel(200, 100, Rgba([0, 0, 0, 255]));
        let result = compose_label(&crop, Rotation::Deg0, 300, 0.0);
        let (tw, th) = output_pixels(300);
        // 200x100 -> 1181x591, centred vertically on a 1181x1772 canvas.
        let content_h = (100.0 * tw as f32 / 200.0).round() as usize;
        let top_blank = (0..th as usize)
            .take_while(|&y| result.get_pixel(tw / 2, y as u32).0 == [255, 255, 255, 255])
            .count();
        assert_eq!(top_blank, (th as usize - content_h) / 2);
        assert_eq!(result.get_pixel(tw / 2, th / 2).0, [0, 0, 0, 255]);
    }

    #[test]
    fn margin_leaves_white_border() {
        let crop = RgbaImage::from_pixel(1000, 1500, Rgba([0, 0, 0, 255]));
        let result = compose_label(&crop, Rotation::Deg0, 300, 5.0);
        let (tw, th) = output_pixels(300);
        let border = mm_to_px(5.0, 300) as u32;
        // The crop (1000x1500) is wider relative to the target than it is tall,
        // so the image is letterboxed vertically: y offset > configured margin.
        let scale = (tw - 2 * border) as f32 / 1000.0;
        let content_h = (1500.0 * scale).round() as u32;
        let y_offset = (th - content_h) / 2;
        assert!(y_offset >= border);
        assert_eq!(
            result.get_pixel(tw / 2, y_offset - 1).0,
            [255, 255, 255, 255]
        );
        assert_eq!(result.get_pixel(tw / 2, y_offset + 1).0, [0, 0, 0, 255]);
        assert_eq!(
            result.get_pixel(tw / 2, y_offset + content_h).0,
            [255, 255, 255, 255]
        );
    }

    #[test]
    fn png_roundtrip_keeps_pixels() {
        let img = RgbaImage::from_pixel(20, 30, Rgba([12, 34, 56, 255]));
        let bytes = encode_png(&img).unwrap();
        let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.dimensions(), img.dimensions());
        assert_eq!(decoded.get_pixel(1, 1).0, img.get_pixel(1, 1).0);
    }
}
