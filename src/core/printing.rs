//! System printer discovery and direct printing of the exported PNG.
//!
//! On Linux and macOS this uses CUPS (`lpstat` / `lp`). On Windows printers are
//! queried with PowerShell and the PNG is drawn onto a custom 100 x 150 mm
//! `PrintDocument` page via System.Drawing.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::core::config::Config;
use crate::core::layout::{LABEL_HEIGHT_MM, LABEL_WIDTH_MM};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Printer {
    pub name: String,
    pub is_default: bool,
}

/// Parse the output of `lpstat -p -d`. Kept separate for testing.
pub fn parse_lpstat(output: &str) -> Vec<Printer> {
    let default = output
        .lines()
        .find_map(|line| line.strip_prefix("system default destination:"))
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut printers: Vec<Printer> = output
        .lines()
        .filter_map(|line| line.strip_prefix("printer "))
        .filter_map(|line| line.split_whitespace().next())
        .map(|name| Printer {
            name: name.to_owned(),
            is_default: default == Some(name),
        })
        .collect();
    printers.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.cmp(&b.name))
    });
    printers
}

/// Parse the two-line PowerShell responses used on Windows.
pub fn parse_powershell_printers(names: &str, default: Option<&str>) -> Vec<Printer> {
    let mut printers: Vec<Printer> = names
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|name| Printer {
            name: name.to_owned(),
            is_default: Some(name) == default,
        })
        .collect();
    printers.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.cmp(&b.name))
    });
    printers
}

#[cfg(not(target_os = "windows"))]
pub fn list_printers() -> Vec<Printer> {
    let output = Command::new("lpstat")
        .args(["-p", "-d"])
        .output()
        .ok()
        .filter(|out| out.status.success());
    match output {
        Some(out) => parse_lpstat(&String::from_utf8_lossy(&out.stdout)),
        None => Vec::new(),
    }
}

#[cfg(target_os = "windows")]
pub fn list_printers() -> Vec<Printer> {
    let names = run_powershell("Get-Printer | ForEach-Object { $_.Name }").unwrap_or_default();
    let default = run_powershell(
        "(Get-CimInstance -Class Win32_Printer | Where-Object { $_.Default } | Select-Object -First 1).Name",
    )
    .ok()
    .map(|s| s.trim().to_owned())
    .filter(|s| !s.is_empty());
    parse_powershell_printers(&names, default.as_deref())
}

#[cfg(target_os = "windows")]
fn run_powershell(script: &str) -> Result<String> {
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .context("cannot start PowerShell")?;
    if !out.status.success() {
        bail!(
            "PowerShell failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Print a PNG on the selected printer at the physical label size.
#[cfg(not(target_os = "windows"))]
pub fn print_png(path: &Path, printer: &str, _dpi: u16) -> Result<()> {
    let media = format!(
        "media=Custom.{}x{}mm",
        LABEL_WIDTH_MM as u32, LABEL_HEIGHT_MM as u32
    );
    let status = Command::new("lp")
        .arg("-d")
        .arg(printer)
        .arg("-o")
        .arg(media)
        .arg("-o")
        .arg("fit-to-page")
        .arg(path)
        .status()
        .with_context(|| format!("cannot start lp for printer '{printer}'"))?;
    if !status.success() {
        bail!("lp exited with {status}");
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn print_png(path: &Path, printer: &str, _dpi: u16) -> Result<()> {
    let image_path = path.to_string_lossy().replace('\'', "''");
    let printer = printer.replace('\'', "''");
    // 100 mm and 150 mm expressed in hundredths of an inch, as System.Drawing expects.
    let width = (LABEL_WIDTH_MM / 25.4 * 100.0).round() as i32;
    let height = (LABEL_HEIGHT_MM / 25.4 * 100.0).round() as i32;
    let script = format!(
        r#"
Add-Type -AssemblyName System.Drawing
$img = [System.Drawing.Image]::FromFile('{image_path}')
$doc = New-Object System.Drawing.Printing.PrintDocument
$doc.PrinterSettings.PrinterName = '{printer}'
$doc.DefaultPageSettings.PaperSize = New-Object System.Drawing.Printing.PaperSize('Label100x150', {width}, {height})
$doc.DefaultPageSettings.Margins = New-Object System.Drawing.Printing.Margins(0,0,0,0)
$handler = {{ param($sender, $e)
    $rect = New-Object System.Drawing.RectangleF(0, 0, $e.PageBounds.Width, $e.PageBounds.Height)
    $e.Graphics.DrawImage($img, $rect)
}}
$doc.add_PrintPage($handler)
$doc.Print()
$img.Dispose()
"#
    );
    run_powershell(&script).map(|_| ())
}

/// Order printers so that the user's favourites and last printer come first.
pub fn sort_by_preferences(printers: &mut [Printer], config: &Config) {
    printers.sort_by(|a, b| {
        let rank = |p: &Printer| {
            if config.last_printer.as_deref() == Some(p.name.as_str()) {
                3
            } else if config.is_favorite(&p.name) {
                2
            } else if p.is_default {
                1
            } else {
                0
            }
        };
        rank(b).cmp(&rank(a)).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cups_output() {
        let output = "printer Brother is idle. enabled since Mon\nprinter Zebra is idle. enabled since Mon\nsystem default destination: Zebra\n";
        let printers = parse_lpstat(output);
        assert_eq!(printers.len(), 2);
        assert_eq!(printers[0].name, "Zebra");
        assert!(printers[0].is_default);
        assert!(!printers[1].is_default);
    }

    #[test]
    fn parses_windows_output() {
        let names = "Microsoft Print to PDF\nZebra ZD421\n\n";
        let printers = parse_powershell_printers(names, Some("Zebra ZD421"));
        assert_eq!(printers.len(), 2);
        assert_eq!(printers[0].name, "Zebra ZD421");
        assert!(printers[0].is_default);
    }

    #[test]
    fn preferences_put_favourites_and_last_first() {
        let mut printers = vec![
            Printer {
                name: "A".into(),
                is_default: true,
            },
            Printer {
                name: "B".into(),
                is_default: false,
            },
            Printer {
                name: "C".into(),
                is_default: false,
            },
        ];
        let mut config = Config::default();
        config.toggle_favorite("B");
        config.last_printer = Some("C".into());
        sort_by_preferences(&mut printers, &config);
        assert_eq!(
            printers.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec!["C", "B", "A"]
        );
    }
}
