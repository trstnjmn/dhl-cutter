//! Development helper: query GitHub Releases for an available update.

use dhl_cutter::core::update;

fn main() -> anyhow::Result<()> {
    println!("current version: {}", update::current_version());
    println!("platform asset: {}", update::target_asset_name());
    match update::check_latest()? {
        Some(release) => println!(
            "update available: {} ({})",
            release.tag_name, release.html_url
        ),
        None => println!("no update available"),
    }
    Ok(())
}
