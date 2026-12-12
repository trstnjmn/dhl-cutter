//! Development helper: render a PDF page to a PNG for visual inspection.
//! Usage: cargo run --example dump_page -- <file> [dpi] [output]

use std::path::PathBuf;

use dhl_cutter::core::config::Config;
use dhl_cutter::core::document::load_file;
use dhl_cutter::core::layout::compose_label;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().map(PathBuf::from).unwrap_or_default();
    let dpi: u16 = args.next().and_then(|s| s.parse().ok()).unwrap_or(150);
    let output = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/opencode/page.png"));
    let pages = load_file(&path, dpi)?;
    println!("pages: {}", pages.len());
    for (i, page) in pages.iter().enumerate() {
        println!(
            "page {}: {}x{}, words {}",
            i + 1,
            page.image.width(),
            page.image.height(),
            page.words.len()
        );
        if i == 0 {
            image::DynamicImage::ImageRgba8(page.image.clone()).save(&output)?;
            println!("saved {}", output.display());

            let config = Config::default();
            let (crop, rotation, _) = dhl_cutter::app::suggestion_for(page, &config);
            let cropped = crop.rect.crop(&page.image);
            eprintln!("rotation: {rotation:?}");
            let label = compose_label(&cropped, rotation, config.dpi, config.fit_margin_mm);
            let label_path = output.with_file_name(
                output
                    .file_name()
                    .map(|n| format!("label-{}", n.to_string_lossy()))
                    .unwrap_or_else(|| "label.png".to_owned()),
            );
            image::DynamicImage::ImageRgba8(label).save(&label_path)?;
            println!("saved {} ({:?})", label_path.display(), crop);
        }
    }
    Ok(())
}
