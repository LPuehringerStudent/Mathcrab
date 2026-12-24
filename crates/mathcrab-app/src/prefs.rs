//! Persistent desktop preferences stored as a tiny human-readable file.
//!
//! The file lives under the OS config directory via `directories`. Corrupt or
//! missing files fall back to defaults and never block opening a document.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::page_setup::{PageOrientation, PageSetup, PageSize};
use crate::redefinition::RedefinitionWarnings;
use crate::view_model::{DEFAULT_ZOOM, MAX_ZOOM, MIN_ZOOM};

/// File name used for preferences under the OS config directory.
pub const PREFERENCES_FILE: &str = "preferences.conf";

/// Maximum number of recent file entries retained (Mathcad MRU total list).
pub const MAX_RECENT_FILES: usize = 25;

/// Maximum number of recent file entries shown in menus (Mathcad MRU display cap).
pub const MAX_RECENT_DISPLAYED: usize = 15;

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
    /// Most-recently-opened worksheet paths, newest first, bounded to
    /// [`MAX_RECENT_FILES`].
    pub recent_files: Vec<PathBuf>,
    /// Whether periodic autosave recovery snapshots are written while dirty.
    pub autosave: bool,
    /// Page size, orientation and margins used for new/blank pages and PDF
    /// export.
    pub page_setup: PageSetup,
    /// Whether non-essential animations and smooth scrolling are disabled.
    pub reduce_motion: bool,
    /// Whether the worksheet page shows its layout grid.
    pub show_grid: bool,
    /// Which definitions of a name that already had a meaning are marked.
    pub redefinition_warnings: RedefinitionWarnings,
    /// Template of new worksheets, `None` for plain ones.
    pub default_template: Option<PathBuf>,
    /// Language of the spell check for worksheets that do not name one.
    pub language: crate::spelling::Language,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            zoom: DEFAULT_ZOOM,
            theme: ThemePreference::System,
            recent_files: Vec::new(),
            autosave: true,
            page_setup: PageSetup::default(),
            reduce_motion: false,
            show_grid: true,
            redefinition_warnings: RedefinitionWarnings::default(),
            default_template: None,
            language: crate::spelling::Language::default(),
        }
    }
}

impl Preferences {
    /// Record `path` at the front of the bounded recent-files list.
    pub fn add_recent(&mut self, path: &Path) {
        let path = path.to_path_buf();
        self.recent_files.retain(|existing| existing != &path);
        self.recent_files.insert(0, path);
        self.recent_files.truncate(MAX_RECENT_FILES);
    }

    /// Remove a recent path when it no longer exists.
    pub fn prune_missing_recent(&mut self) {
        self.recent_files.retain(|path| path.exists());
    }
}

fn escape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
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

/// Parse a preferences boolean token.
fn parse_bool(value: &str, default: bool) -> bool {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => true,
        "false" | "0" | "no" | "off" => false,
        _ => default,
    }
}

fn parse_margin(value: &str, fallback: f32) -> f32 {
    match value.trim().parse::<f32>() {
        Ok(number) if number.is_finite() => number.clamp(0.0, crate::page_setup::MAX_MARGIN_PT),
        _ => fallback,
    }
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
            "autosave" => prefs.autosave = parse_bool(value, prefs.autosave),
            "reduce_motion" => prefs.reduce_motion = parse_bool(value, prefs.reduce_motion),
            "redefinition_warnings" => {
                prefs.redefinition_warnings = RedefinitionWarnings::from_text(value);
            }
            "show_grid" => prefs.show_grid = parse_bool(value, prefs.show_grid),
            "page_size" => {
                if let Some(size) = PageSize::parse(value) {
                    prefs.page_setup.size = size;
                }
            }
            "orientation" => {
                if let Some(orientation) = PageOrientation::parse(value) {
                    prefs.page_setup.orientation = orientation;
                }
            }
            "margin_top" => {
                prefs.page_setup.margins.top = parse_margin(value, prefs.page_setup.margins.top);
            }
            "margin_right" => {
                prefs.page_setup.margins.right =
                    parse_margin(value, prefs.page_setup.margins.right);
            }
            "margin_bottom" => {
                prefs.page_setup.margins.bottom =
                    parse_margin(value, prefs.page_setup.margins.bottom);
            }
            "margin_left" => {
                prefs.page_setup.margins.left = parse_margin(value, prefs.page_setup.margins.left);
            }
            "language" => {
                if let Some(language) = crate::spelling::Language::for_tag(value.trim()) {
                    prefs.language = language;
                }
            }
            "default_template" => {
                prefs.default_template = Some(unescape_value(value))
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from);
            }
            "recent" => {
                let decoded = unescape_value(value);
                if !decoded.is_empty() && prefs.recent_files.len() < MAX_RECENT_FILES {
                    prefs.recent_files.push(PathBuf::from(decoded));
                }
            }
            _ => {}
        }
    }
    prefs.page_setup = prefs.page_setup.sanitized();
    prefs
}

/// Serialize preferences to stable human-readable text.
pub fn serialize_preferences(prefs: &Preferences) -> String {
    let zoom = if prefs.zoom.is_finite() {
        prefs.zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        DEFAULT_ZOOM
    };
    let setup = prefs.page_setup.sanitized();
    let margins = setup.margins;
    let mut out = format!(
        "theme={}\nzoom={zoom}\nautosave={}\nreduce_motion={}\nshow_grid={}\nlanguage={}\nredefinition_warnings={}\npage_size={}\norientation={}\nmargin_top={}\nmargin_right={}\nmargin_bottom={}\nmargin_left={}\n",
        prefs.theme.as_str(),
        prefs.autosave,
        prefs.reduce_motion,
        prefs.show_grid,
        prefs.language.tag(),
        prefs.redefinition_warnings.to_text(),
        setup.size.as_str(),
        setup.orientation.as_str(),
        margins.top,
        margins.right,
        margins.bottom,
        margins.left
    );
    if let Some(template) = &prefs.default_template {
        out.push_str("default_template=");
        out.push_str(&escape_value(&template.to_string_lossy()));
        out.push('\n');
    }
    for recent in prefs.recent_files.iter().take(MAX_RECENT_FILES) {
        out.push_str("recent=");
        out.push_str(&escape_value(&recent.to_string_lossy()));
        out.push('\n');
    }
    out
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
    use crate::page_setup::Margins;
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
            recent_files: vec![
                PathBuf::from("/tmp/a.mcrab"),
                PathBuf::from("/tmp/b c.mcrab"),
            ],
            autosave: false,
            page_setup: PageSetup {
                size: PageSize::A4,
                orientation: PageOrientation::Landscape,
                margins: Margins {
                    top: 24.0,
                    right: 30.0,
                    bottom: 42.0,
                    left: 48.0,
                },
            },
            reduce_motion: true,
            show_grid: false,
            redefinition_warnings: RedefinitionWarnings::NONE,
            default_template: Some(PathBuf::from("/tmp/Lab report.mcrabt")),
            language: crate::spelling::Language::German,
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
        let bad_margins = parse_preferences("margin_top=NaN\nmargin_left=-5\nmargin_right=9999\n");
        assert_eq!(
            bad_margins.page_setup.margins.top,
            crate::page_setup::DEFAULT_MARGIN_PT
        );
        assert_eq!(bad_margins.page_setup.margins.left, 0.0);
        assert_eq!(
            bad_margins.page_setup.margins.right,
            crate::page_setup::MAX_MARGIN_PT
        );
        assert!(!bad_margins.reduce_motion);
    }

    #[test]
    fn page_setup_and_reduce_motion_round_trip_and_clamp() {
        let mut prefs = Preferences::default();
        prefs.page_setup.size = PageSize::A4;
        prefs.page_setup.orientation = PageOrientation::Landscape;
        prefs.page_setup.margins = Margins::uniform(72.0);
        prefs.reduce_motion = true;
        let text = serialize_preferences(&prefs);
        assert!(text.contains("page_size=a4"));
        assert!(text.contains("orientation=landscape"));
        assert!(text.contains("reduce_motion=true"));
        assert_eq!(parse_preferences(&text), prefs);

        let clamps = parse_preferences(
            "page_size=letter\norientation=portrait\nmargin_top=400\nmargin_left=18.5\n",
        );
        assert_eq!(clamps.page_setup.size, PageSize::Letter);
        assert_eq!(clamps.page_setup.orientation, PageOrientation::Portrait);
        assert_eq!(
            clamps.page_setup.margins.top,
            crate::page_setup::MAX_MARGIN_PT
        );
        assert_eq!(clamps.page_setup.margins.left, 18.5);

        // Older preference files without page/display fields keep defaults.
        let legacy = parse_preferences("theme=dark\nzoom=1.5\nautosave=true\n");
        assert_eq!(legacy.theme, ThemePreference::Dark);
        assert_eq!(legacy.page_setup, PageSetup::default());
        assert!(!legacy.reduce_motion);
        assert!(legacy.show_grid);
    }

    #[test]
    fn theme_cycles() {
        assert_eq!(ThemePreference::System.next(), ThemePreference::Light);
        assert_eq!(ThemePreference::Light.next(), ThemePreference::Dark);
        assert_eq!(ThemePreference::Dark.next(), ThemePreference::System);
    }

    #[test]
    fn recent_files_are_bounded_deduplicated_and_round_trip() {
        let mut prefs = Preferences::default();
        assert!(prefs.autosave);
        for index in 0..(MAX_RECENT_FILES + 5) {
            prefs.add_recent(Path::new(&format!("/tmp/sheet-{index}.mcrab")));
        }
        assert_eq!(prefs.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(
            prefs.recent_files[0],
            PathBuf::from(format!("/tmp/sheet-{}.mcrab", MAX_RECENT_FILES + 4))
        );
        prefs.add_recent(Path::new("/tmp/sheet-10.mcrab"));
        assert_eq!(prefs.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(prefs.recent_files[0], PathBuf::from("/tmp/sheet-10.mcrab"));
        let text = serialize_preferences(&prefs);
        assert_eq!(parse_preferences(&text), prefs);
        assert!(!parse_preferences("autosave=false\n").autosave);
    }
}
