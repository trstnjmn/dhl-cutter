//! GitHub-Releases based self-updater.
//!
//! The application checks the latest release on startup (unless disabled),
//! downloads the asset matching the current platform and swaps the running
//! executable. On Windows the running exe cannot be overwritten, so a second
//! process of the same binary is started with `--apply-update <path>`; it waits
//! until the old process has released the file and then restarts the app.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

const REPO_OWNER: &str = "trstnjmn";
const REPO_NAME: &str = "dhl-cutter";
const API_URL: &str = "https://api.github.com/repos/trstnjmn/dhl-cutter/releases/latest";
const USER_AGENT: &str = "dhl-cutter-updater";

#[derive(Clone, Debug, Deserialize)]
pub struct ReleaseInfo {
    #[serde(default)]
    pub tag_name: String,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ReleaseAsset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub browser_download_url: String,
}

/// Version from Cargo.toml, e.g. "0.1.0".
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let trimmed = text.trim().trim_start_matches(['v', 'V']);
    let mut parts = trimmed.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

/// True when `candidate` is a newer semantic version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Asset produced by `.github/workflows/release.yml` for this platform.
pub fn target_asset_name() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "dhl-cutter-linux-x86_64.tar.gz",
        ("macos", "aarch64") => "dhl-cutter-macos-aarch64.tar.gz",
        ("macos", "x86_64") => "dhl-cutter-macos-x86_64.tar.gz",
        ("windows", "x86_64") => "dhl-cutter-windows-x86_64.zip",
        _ => "",
    }
}

pub fn asset_for<'a>(release: &'a ReleaseInfo, name: &str) -> Option<&'a ReleaseAsset> {
    release.assets.iter().find(|asset| asset.name == name)
}

fn fetch_bytes(url: &str) -> Result<Vec<u8>> {
    let mut response = ureq::get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call()
        .with_context(|| format!("request to {url} failed"))?;
    response
        .body_mut()
        .read_to_vec()
        .context("cannot read response body")
}

/// Ask GitHub for the newest release. Returns `None` when the user is current.
pub fn check_latest() -> Result<Option<ReleaseInfo>> {
    // A repository without releases answers 404; that means "no update" and
    // must not show an error to the user.
    let bytes = match ureq::get(API_URL)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call()
    {
        Ok(mut response) => response
            .body_mut()
            .read_to_vec()
            .context("cannot read release response")?,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(err) => return Err(err).context("cannot check for updates"),
    };
    let release: ReleaseInfo =
        serde_json::from_slice(&bytes).context("invalid release response")?;
    let asset_name = target_asset_name();
    let available = !asset_name.is_empty()
        && is_newer(&release.tag_name, current_version())
        && asset_for(&release, asset_name).is_some();
    Ok(available.then_some(release))
}

/// Extract the executable from a tar.gz release asset.
pub fn extract_tar_gz(archive: &[u8]) -> Result<Vec<u8>> {
    let decoder = flate2::read::GzDecoder::new(archive);
    let mut tar = tar::Archive::new(decoder);
    for entry in tar.entries().context("invalid tar.gz archive")? {
        let mut entry = entry.context("invalid tar entry")?;
        let path = entry.path().context("invalid tar entry path")?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if !entry.header().entry_type().is_file()
            || !(file_name == "dhl-cutter" || file_name == "dhl-cutter.exe")
        {
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        return Ok(bytes);
    }
    bail!("release archive contains no dhl-cutter binary")
}

/// Extract the executable from a Windows zip release asset.
pub fn extract_zip(archive: &[u8]) -> Result<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive)).context("invalid zip archive")?;
    for index in 0..archive.len() {
        let mut file = archive.by_index(index)?;
        let name = file.name().rsplit('/').next().unwrap_or_default();
        if !file.is_file() || name != "dhl-cutter.exe" {
            continue;
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        return Ok(bytes);
    }
    bail!("release archive contains no dhl-cutter.exe")
}

pub fn extract_release_asset(asset_name: &str, archive: &[u8]) -> Result<Vec<u8>> {
    if asset_name.ends_with(".zip") {
        extract_zip(archive)
    } else {
        extract_tar_gz(archive)
    }
}

fn temp_binary_path(version: &str) -> PathBuf {
    let name = if cfg!(windows) {
        format!("dhl-cutter-update-{version}.exe")
    } else {
        format!("dhl-cutter-update-{version}")
    };
    std::env::temp_dir().join(name)
}

/// Download and unpack the platform asset into a temporary executable.
pub fn download_update(release: &ReleaseInfo) -> Result<PathBuf> {
    let asset_name = target_asset_name();
    if asset_name.is_empty() {
        bail!("automatic updates are not supported on this platform");
    }
    let asset = asset_for(release, asset_name)
        .with_context(|| format!("release {} has no asset {asset_name}", release.tag_name))?;
    let archive = fetch_bytes(&asset.browser_download_url).context("cannot download update")?;
    let binary = extract_release_asset(asset_name, &archive)?;

    let path = temp_binary_path(&release.tag_name);
    std::fs::write(&path, &binary).with_context(|| format!("cannot write {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(path)
}

fn set_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(windows)]
    let _ = path;
    Ok(())
}

fn replace_executable(new_binary: &Path) -> Result<PathBuf> {
    let current = std::env::current_exe()?;
    #[cfg(windows)]
    {
        // A running exe is locked on Windows: move it aside first.
        let backup = current.with_extension("old");
        if backup.exists() {
            let _ = std::fs::remove_file(&backup);
        }
        std::fs::rename(&current, &backup)?;
        if let Err(err) = std::fs::copy(new_binary, &current) {
            let _ = std::fs::rename(&backup, &current);
            return Err(err.into());
        }
        let _ = std::fs::remove_file(&backup);
    }
    #[cfg(not(windows))]
    {
        std::fs::copy(new_binary, &current)?;
    }
    set_executable(&current)?;
    Ok(current)
}

/// Start the helper process that replaces the running executable.
pub fn launch_updater(new_binary: &Path) -> Result<()> {
    let current = std::env::current_exe()?;
    Command::new(current)
        .arg("--apply-update")
        .arg(new_binary)
        .spawn()
        .context("cannot start updater")?;
    Ok(())
}

/// Helper entry point. Returns true when an update was applied and the app
/// should exit immediately.
pub fn handle_update_arg() -> Result<bool> {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else {
        return Ok(false);
    };
    if first != "--apply-update" {
        return Ok(false);
    }
    let new_binary = PathBuf::from(args.next().context("missing update path")?);

    // Give the parent process time to exit. On Windows the old exe stays
    // locked until then; the loop also handles slower filesystems.
    let mut last_error = None;
    for _ in 0..80 {
        match replace_executable(&new_binary) {
            Ok(path) => {
                let _ = std::fs::remove_file(&new_binary);
                Command::new(path)
                    .spawn()
                    .context("cannot restart after update")?;
                return Ok(true);
            }
            Err(err) => {
                last_error = Some(err);
                sleep(Duration::from_millis(250));
            }
        }
    }
    bail!(
        "could not replace executable: {}",
        last_error.map(|e| e.to_string()).unwrap_or_default()
    )
}

/// Repository URL shown in the UI.
pub fn releases_url() -> String {
    format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
        assert!(!is_newer("nonsense", "0.1.0"));
    }

    #[test]
    fn parses_release_and_finds_asset() {
        let json = r#"{
            "tag_name":"v9.9.9",
            "html_url":"https://example.test/release",
            "assets":[{"name":"asset.tar.gz","browser_download_url":"https://example.test/asset"}]
        }"#;
        let release: ReleaseInfo = serde_json::from_str(json).unwrap();
        assert!(asset_for(&release, "asset.tar.gz").is_some());
        assert!(asset_for(&release, "missing").is_none());
    }

    #[test]
    fn extracts_binary_from_tar_gz() {
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        let payload = b"fake binary";
        header.set_size(payload.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder
            .append_data(&mut header, "dhl-cutter", &payload[..])
            .unwrap();
        let tar_bytes = builder.into_inner().unwrap();

        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut encoder, &tar_bytes).unwrap();
        let archive = encoder.finish().unwrap();

        assert_eq!(
            extract_release_asset("label.tar.gz", &archive).unwrap(),
            payload
        );
    }

    #[test]
    fn target_asset_is_not_empty_on_supported_platforms() {
        if cfg!(any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "windows", target_arch = "x86_64")
        )) {
            assert!(!target_asset_name().is_empty());
        }
    }
}
