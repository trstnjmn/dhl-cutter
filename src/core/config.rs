//! Persistent user settings, stored as JSON in the platform config directory.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Colour theme of the desktop UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    /// Label of the button that switches *to* the other theme.
    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "☀️ Hell",
            Self::Light => "🌙 Dunkel",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Rasterisation and output resolution. Typical values: 203 and 300.
    pub dpi: u16,
    /// Extra margin around the detected label, in millimetres.
    pub crop_margin_mm: f32,
    /// White border around the fitted label, in millimetres.
    pub fit_margin_mm: f32,
    /// Whether the automatic rotation analysis is applied on load.
    pub auto_rotate: bool,
    /// Printers the user marked with a star.
    pub favorite_printers: Vec<String>,
    /// Last used printer name.
    pub last_printer: Option<String>,
    /// Optional default directory for PNG exports.
    pub output_dir: Option<PathBuf>,
    /// UI colour theme.
    pub theme: Theme,
    /// Check GitHub Releases for a newer version on startup.
    pub auto_check_updates: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            dpi: 300,
            crop_margin_mm: 2.0,
            fit_margin_mm: 1.5,
            auto_rotate: true,
            favorite_printers: Vec::new(),
            last_printer: None,
            output_dir: None,
            theme: Theme::Dark,
            auto_check_updates: true,
        }
    }
}

impl Config {
    pub fn config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("dhl-cutter").join("config.json"))
    }

    pub fn load() -> Self {
        Self::load_from(Self::config_path().as_deref())
    }

    fn load_from(path: Option<&Path>) -> Self {
        let Some(path) = path else {
            return Self::default();
        };
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path().context("no configuration directory found")?;
        self.save_to(&path)
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))
    }

    pub fn toggle_favorite(&mut self, printer: &str) {
        if let Some(pos) = self.favorite_printers.iter().position(|p| p == printer) {
            self.favorite_printers.remove(pos);
        } else {
            self.favorite_printers.push(printer.to_owned());
        }
    }

    pub fn is_favorite(&self, printer: &str) -> bool {
        self.favorite_printers.iter().any(|p| p == printer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sensible() {
        let config = Config::default();
        assert_eq!(config.dpi, 300);
        assert!(config.auto_rotate);
        assert!(config.crop_margin_mm >= 0.0);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut config = Config {
            dpi: 203,
            crop_margin_mm: 4.5,
            ..Config::default()
        };
        config.toggle_favorite("Labeldrucker");
        config.save_to(&path).unwrap();
        let loaded = Config::load_from(Some(&path));
        assert_eq!(loaded.dpi, 203);
        assert_eq!(loaded.crop_margin_mm, 4.5);
        assert!(loaded.is_favorite("Labeldrucker"));
    }

    #[test]
    fn unknown_fields_do_not_break_older_configs() {
        let json = r#"{"dpi":203,"future_setting":true}"#;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, json).unwrap();
        let config = Config::load_from(Some(&path));
        assert_eq!(config.dpi, 203);
        assert_eq!(config.fit_margin_mm, Config::default().fit_margin_mm);
    }

    #[test]
    fn theme_survives_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let config = Config {
            theme: Theme::Light,
            ..Config::default()
        };
        config.save_to(&path).unwrap();
        let loaded = Config::load_from(Some(&path));
        assert_eq!(loaded.theme, Theme::Light);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"theme\": \"Light\""));
    }

    #[test]
    fn theme_toggles_and_defaults_to_dark() {
        assert_eq!(Config::default().theme, Theme::Dark);
        assert_eq!(Theme::Dark.toggle(), Theme::Light);
        assert_eq!(Theme::Light.toggle(), Theme::Dark);
        let json = r#"{"dpi":203}"#;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, json).unwrap();
        assert_eq!(Config::load_from(Some(&path)).theme, Theme::Dark);
    }

    #[test]
    fn favorites_can_be_removed() {
        let mut config = Config::default();
        config.toggle_favorite("A");
        config.toggle_favorite("B");
        config.toggle_favorite("A");
        assert_eq!(config.favorite_printers, vec!["B".to_owned()]);
    }
}
