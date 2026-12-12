//! Loading of PDF documents (all pages) and common image formats.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use image::RgbaImage;
use pdfium_embed::Pdfium;

use crate::core::types::{RectF, SourceKind, SourcePage, TextBox};

/// Upper bound for a rendered page's longest edge. 6000 px covers A4 at 600 dpi.
const MAX_RENDER_DIMENSION: u32 = 6000;

/// True when the file looks like a PDF, by extension or by magic bytes.
pub fn is_pdf(path: &Path) -> Result<bool> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
    {
        return Ok(true);
    }
    let mut magic = [0u8; 5];
    use std::io::Read;
    let mut file = std::fs::File::open(path).with_context(|| path.display().to_string())?;
    let read = file.read(&mut magic)?;
    Ok(read == magic.len() && &magic == b"%PDF-")
}

/// Load every page of a PDF or a single image file.
pub fn load_file(path: &Path, dpi: u16) -> Result<Vec<SourcePage>> {
    anyhow::ensure!(
        (72..=1200).contains(&dpi),
        "DPI must be between 72 and 1200"
    );
    if is_pdf(path)? {
        load_pdf(path, dpi)
    } else {
        load_image(path)
    }
}

fn load_image(path: &Path) -> Result<Vec<SourcePage>> {
    let image = image::open(path)
        .with_context(|| format!("cannot open image {}", path.display()))?
        .into_rgba8();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Bild".to_owned());
    Ok(vec![SourcePage {
        name,
        path: path.to_path_buf(),
        kind: SourceKind::Image,
        image,
        words: Vec::new(),
    }])
}

fn load_pdf(path: &Path, dpi: u16) -> Result<Vec<SourcePage>> {
    let bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
    let pdfium = Pdfium::instance().context("cannot initialise PDF renderer")?;
    let base_name = path
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Dokument".to_owned());

    pdfium.with_document(&bytes, |document| {
        let count = document.num_pages() as usize;
        anyhow::ensure!(count > 0, "PDF contains no pages");
        let mut pages = Vec::with_capacity(count);

        for index in 0..count {
            let rendered = document.render_page(index as u32, dpi, MAX_RENDER_DIMENSION)?;
            let frame = document.page_display_frame(index as u32)?;
            let scale_x = rendered.width_pts / rendered.image.width() as f32;
            let scale_y = rendered.height_pts / rendered.image.height() as f32;
            // `page_text_words` reports raw PDF coordinates (bottom-left origin).
            // `normalized_rect` accounts for crop box and intrinsic page rotation.
            let words = document
                .page_text_words(index as u32)?
                .into_iter()
                .filter_map(|word| {
                    let normalized = frame.normalized_rect(word.bounds)?;
                    let rect = RectF::from_edges(
                        normalized.left * rendered.image.width() as f32,
                        normalized.top * rendered.image.height() as f32,
                        normalized.right * rendered.image.width() as f32,
                        normalized.bottom * rendered.image.height() as f32,
                    );
                    if rect.width < 1.0 || rect.height < 1.0 {
                        return None;
                    }
                    // Keep scale values for diagnostics, even though normalized coords
                    // already produce pixel positions.
                    let _ = (scale_x, scale_y);
                    Some(TextBox::new(word.text, rect))
                })
                .collect();

            pages.push(SourcePage {
                name: format!("{base_name} · {}/{}", index + 1, count),
                path: path.to_path_buf(),
                kind: SourceKind::Pdf {
                    page: index + 1,
                    total_pages: count,
                },
                image: rendered.image,
                words,
            });
        }
        Ok(pages)
    })
}

/// Render just the first page of a PDF. Handy for tests and batch export.
pub fn load_first_page(path: &Path, dpi: u16) -> Result<SourcePage> {
    load_file(path, dpi)?
        .into_iter()
        .next()
        .context("no page loaded")
}

/// Guess a readable document name for export file names.
pub fn export_stem(page: &SourcePage) -> String {
    let base = page
        .path
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "label".to_owned());
    let safe: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    match page.kind {
        SourceKind::Pdf { page: n, .. } => format!("{safe}_seite{n}"),
        SourceKind::Image => safe,
    }
}

/// Convert an arbitrary image to RGBA8 (useful for tests and future formats).
pub fn to_rgba(image: image::DynamicImage) -> RgbaImage {
    image.into_rgba8()
}

/// Path of a file next to `path` with a different extension.
pub fn with_extension(path: &Path, extension: &str) -> PathBuf {
    path.with_extension(extension)
}
