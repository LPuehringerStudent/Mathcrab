//! Persistent desktop preferences stored as a tiny human-readable file.
//!
//! The file lives under the OS config directory via `directories`. Corrupt or
//! missing files fall back to defaults and never block opening a document.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::view_model::{DEFAULT_ZOOM, MAX_ZOOM, MIN_ZOOM};

/// File name used for preferences under the OS config directory.
pub const PREFERENCES_FILE: &str = "preferences.conf";

/// Selected appearance theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreference {
    /// Follow the operating system theme.
    #[default]
    System,
    /// Always use the light theme.
    Light,
    /// Always use the dark theme.
    Dark,
}

impl ThemePreference {
    /// Parse a preference token; unknown tokens return `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

    /// Stable serialized token.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// Cycle to the next theme in toolbar order.
    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }
}

impl fmt::Display for ThemePreference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Desktop shell preferences.
#[derive(Debug, Clone, PartialEq)]
pub struct Preferences {
    /// Saved zoom factor, clamped to 25%..=400%.
    pub zoom: f32,
    /// Appearance theme selection.
    pub theme: ThemePreference,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            zoom: DEFAULT_ZOOM,
            theme: ThemePreference::System,
        }
    }
}

/// Default preferences path under the OS config directory, if available.
pub fn default_preferences_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("org", "Mathcrab", "Mathcrab")
        .map(|dirs| dirs.config_dir().join(PREFERENCES_FILE))
}

/// Load preferences, returning defaults for missing, unreadable or corrupt files.
pub fn load_preferences(path: &Path) -> Preferences {
    let Ok(text) = fs::read_to_string(path) else {
        return Preferences::default();
    };
    parse_preferences(&text)
}

/// Parse preferences text, ignoring unknown keys and malformed values.
pub fn parse_preferences(text: &str) -> Preferences {
    let mut prefs = Preferences::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "theme" => {
                if let Some(theme) = ThemePreference::parse(value) {
                    prefs.theme = theme;
                }
            }
            "zoom" => {
                if let Ok(zoom) = value.parse::<f32>()
                    && zoom.is_finite()
                {
                    prefs.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
                }
            }
            _ => {}
        }
    }
    prefs
}

/// Serialize preferences to stable human-readable text.
pub fn serialize_preferences(prefs: &Preferences) -> String {
    let zoom = if prefs.zoom.is_finite() {
        prefs.zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        DEFAULT_ZOOM
    };
    format!("theme={}\nzoom={zoom}\n", prefs.theme.as_str())
}

/// Save preferences atomically (temp sibling then rename).
pub fn save_preferences(path: &Path, prefs: &Preferences) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut temp = path.as_os_str().to_os_string();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    let text = serialize_preferences(prefs);
    if let Err(error) = fs::write(&temp, text) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

    fn temp_path(label: &str) -> PathBuf {
        let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "mathcrab-app-prefs-{}-{label}-{id}",
            std::process::id()
        ))
    }

    #[test]
    fn round_trips_preferences_and_clamps_zoom() {
        let dir = temp_path("dir");
        let path = dir.join("nested").join(PREFERENCES_FILE);
        let prefs = Preferences {
            zoom: 2.5,
            theme: ThemePreference::Dark,
        };
        save_preferences(&path, &prefs).unwrap();
        assert_eq!(load_preferences(&path), prefs);
        let clamped = parse_preferences("zoom=99\ntheme=light\n");
        assert_eq!(clamped.zoom, MAX_ZOOM);
        assert_eq!(clamped.theme, ThemePreference::Light);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_or_missing_file_falls_back_to_defaults() {
        let path = temp_path("missing");
        assert_eq!(load_preferences(&path), Preferences::default());
        let parsed = parse_preferences("garbage\nzoom=NaN\ntheme=neon\nunknown=1\n");
        assert_eq!(parsed, Preferences::default());
    }

    #[test]
    fn theme_cycles() {
        assert_eq!(ThemePreference::System.next(), ThemePreference::Light);
        assert_eq!(ThemePreference::Light.next(), ThemePreference::Dark);
        assert_eq!(ThemePreference::Dark.next(), ThemePreference::System);
    }
}
