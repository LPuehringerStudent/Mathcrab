//! Worksheet templates: files that new worksheets start from.
//!
//! A template is a worksheet file with its own extension. Everything in it is
//! copied, so a new worksheet has the page setup, headers, styles, settings
//! and blocks of the template, but never writes to its file.

use std::fs;
use std::path::{Path, PathBuf};

use crate::domain::{Document, DocumentError, load_document};

/// Extension of our own template files.
pub const TEMPLATE_EXTENSION: &str = "mcrabt";

/// Extensions of the files a new worksheet can start from, ours first.
pub const TEMPLATE_SOURCES: [&str; 4] = [TEMPLATE_EXTENSION, "mctx", "mcrab", "mcdx"];

/// The most letters the name of a template may have.
const MAX_NAME_CHARS: usize = 100;

/// A template file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// File name without its extension.
    pub name: String,
    /// Where the file is.
    pub path: PathBuf,
}

impl Template {
    /// The template in `path`.
    pub fn at(path: &Path) -> Self {
        let name = path.file_stem().unwrap_or(path.as_os_str());
        Self {
            name: name.to_string_lossy().into_owned(),
            path: path.to_path_buf(),
        }
    }
}

/// The folder for templates beside the file with the preferences.
pub fn folder_for_preferences(preferences: &Path) -> Option<PathBuf> {
    preferences.parent().map(|folder| folder.join("templates"))
}

/// All templates in a folder by name. A folder that does not exist yet has
/// none.
pub fn templates_in(folder: &Path) -> Vec<Template> {
    let is_template = |path: &PathBuf| {
        let extension = path.extension().unwrap_or_default();
        path.is_file()
            && TEMPLATE_SOURCES
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
    };
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut templates: Vec<_> = files
        .map(|file| file.path())
        .filter(is_template)
        .map(|path| Template::at(&path))
        .collect();
    templates.sort_by_cached_key(|template| (template.name.to_lowercase(), template.path.clone()));
    templates
}

/// Where a new template with this name is saved, or what is wrong with the
/// name.
pub fn path_for_name(folder: &Path, name: &str) -> Result<PathBuf, &'static str> {
    // Names Windows keeps for devices, whatever the extension.
    const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];
    let name = name.trim();
    let lower = name.to_lowercase();
    let port = ["com", "lpt"].iter().any(|port| {
        lower
            .strip_prefix(port)
            .is_some_and(|number| number.len() == 1 && number.chars().all(|c| c.is_ascii_digit()))
    });
    if name.is_empty() {
        Err("Enter a name")
    } else if name.chars().count() > MAX_NAME_CHARS {
        Err("The name is too long")
    } else if name.contains(|c: char| c.is_control() || "/\\:*?\"<>|".contains(c)) {
        Err("A name cannot have any of / \\ : * ? \" < > |")
    } else if name.starts_with('.') || name.ends_with('.') {
        Err("A name cannot start or end with a dot")
    } else if port || DEVICES.contains(&lower.as_str()) {
        Err("Windows does not allow this name")
    } else {
        Ok(folder.join(format!("{name}.{TEMPLATE_EXTENSION}")))
    }
}

/// A new, unsaved worksheet with everything that is in a template.
pub fn new_document(template: &Path) -> Result<Document, DocumentError> {
    let mut document = load_document(template)?;
    document.path = None;
    document.imported_from = None;
    document.dirty = false;
    document.format = crate::domain::DocumentFormat::Mcrab;
    document.original_mcdx_bytes = None;
    document.mcdx_save_confirmed = false;
    document.worksheet.title = "Untitled".to_owned();
    Ok(document)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_files_that_every_system_can_store() {
        let folder = Path::new("templates");
        assert_eq!(
            path_for_name(folder, " Lab report v1.2 "),
            Ok(folder.join("Lab report v1.2.mcrabt"))
        );
        for name in [
            "", "  ", "a/b", "..", ".hidden", "a:b", "NUL", "com1", "a\tb",
        ] {
            assert!(path_for_name(folder, name).is_err(), "{name:?}");
        }
        assert!(path_for_name(folder, &"x".repeat(101)).is_err());
        assert!(path_for_name(folder, "company").is_ok());
    }

    #[test]
    fn a_missing_folder_has_no_templates() {
        assert_eq!(templates_in(Path::new("/no/such/folder")), []);
    }
}
