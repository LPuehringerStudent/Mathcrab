//! Pure Include Worksheet resolution with cycle detection and diagnostics.
//!
//! `Include Worksheet` regions import definitions from another `.mcrab`
//! worksheet at the include's point in reading order. Resolution is recursive,
//! confined to the worksheet folder (relative `.mcrab` paths only), bounded by
//! [`MAX_INCLUDE_DEPTH`], and reports loaded/disabled/missing/cycle/invalid
//! status plus nested warnings for display on the region and in the UI.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use mathcrab_core::Statement;
use mathcrab_document::{McrabError, Region, RegionKind, Worksheet, read_mcrab_path};

use crate::controls::control_definition;
use crate::document_regions::table_column_statements;
use crate::session::linear_source_for_statement;
use crate::symbolic_bridge::SymbolicPass;

/// Maximum recursive include nesting depth (matches the document bound).
pub const MAX_INCLUDE_DEPTH: usize = 64;

/// Diagnostic status shown on an Include Worksheet region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IncludeStatus {
    /// Included worksheet files resolved successfully.
    Loaded {
        /// Number of included `.mcrab` files visited (including nested includes).
        files: usize,
        /// Number of definition statements imported in reading order.
        definitions: usize,
        /// Non-fatal warnings from nested includes or skipped control bindings.
        warnings: Vec<String>,
    },
    /// The include region is disabled from calculation.
    Disabled,
    /// The target file does not exist.
    Missing {
        /// Relative path stored on the include region.
        path: String,
        /// Human-readable diagnostic.
        message: String,
    },
    /// A direct or indirect circular include was detected.
    Cycle {
        /// Canonical include chain from the root to the repeated file.
        chain: Vec<String>,
    },
    /// The include path or target `.mcrab` file is invalid.
    Invalid {
        /// Relative path stored on the include region.
        path: String,
        /// Human-readable diagnostic.
        message: String,
    },
}

impl IncludeStatus {
    /// One-line status summary for the canvas and accessibility tree.
    pub fn summary(&self) -> String {
        match self {
            Self::Loaded {
                files,
                definitions,
                warnings,
            } => {
                let mut text = format!("Included {files} file(s), {definitions} definition(s)");
                if !warnings.is_empty() {
                    text.push_str(&format!(
                        " — {} warning(s): {}",
                        warnings.len(),
                        warnings[0]
                    ));
                }
                text
            }
            Self::Disabled => "Include disabled from calculation".to_string(),
            Self::Missing { path, message } => {
                format!("Include missing ({path}): {message}")
            }
            Self::Cycle { chain } => {
                format!("Recursive include detected: {}", chain.join(" -> "))
            }
            Self::Invalid { path, message } => {
                format!("Include invalid ({path}): {message}")
            }
        }
    }

    /// True when the include resolved and imported definitions.
    pub fn is_loaded(&self) -> bool {
        matches!(self, Self::Loaded { .. })
    }

    /// True for hard errors (missing, cycle, invalid).
    pub fn is_error(&self) -> bool {
        matches!(
            self,
            Self::Missing { .. } | Self::Cycle { .. } | Self::Invalid { .. }
        )
    }

    /// Number of imported definition statements.
    pub fn definitions(&self) -> usize {
        match self {
            Self::Loaded { definitions, .. } => *definitions,
            _ => 0,
        }
    }

    /// Warnings attached to a loaded include.
    pub fn warnings(&self) -> &[String] {
        match self {
            Self::Loaded { warnings, .. } => warnings,
            _ => &[],
        }
    }
}

/// Resolution of one include region: status plus definitions in reading order.
#[derive(Debug, Clone, PartialEq)]
pub struct IncludeResolution {
    /// Display status and warnings.
    pub status: IncludeStatus,
    /// Imported definition statements with their linear source, in the
    /// included worksheet's evaluation order.
    pub definitions: Vec<(String, Statement)>,
}

enum IncludeFailure {
    Cycle(Vec<PathBuf>),
    Missing(String),
    Invalid(String),
}

fn validate_include_path(path: &str) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("include path is empty".into());
    }
    if path.chars().any(char::is_control) {
        return Err("include path contains control characters".into());
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err("include path must be relative".into());
    }
    if path.len() >= 2 && path.as_bytes()[0].is_ascii_alphabetic() && path.as_bytes()[1] == b':' {
        return Err("include path must not contain a drive prefix".into());
    }
    for component in Path::new(path).components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(
                    "include path must not contain traversal or absolute components".into(),
                );
            }
        }
    }
    if !path.to_ascii_lowercase().ends_with(".mcrab") {
        return Err("include path must end with .mcrab".into());
    }
    Ok(())
}

/// Resolve one Include Worksheet region relative to `base_dir`.
pub fn resolve_include(
    base_dir: Option<&Path>,
    include_path: &str,
    disabled: bool,
) -> IncludeResolution {
    if disabled {
        return IncludeResolution {
            status: IncludeStatus::Disabled,
            definitions: Vec::new(),
        };
    }
    if let Err(message) = validate_include_path(include_path) {
        return IncludeResolution {
            status: IncludeStatus::Invalid {
                path: include_path.to_string(),
                message,
            },
            definitions: Vec::new(),
        };
    }
    let Some(base_dir) = base_dir else {
        return IncludeResolution {
            status: IncludeStatus::Invalid {
                path: include_path.to_string(),
                message: "worksheet folder is unavailable for relative include resolution"
                    .to_string(),
            },
            definitions: Vec::new(),
        };
    };
    let canonical_base = match std::fs::canonicalize(base_dir) {
        Ok(path) => path,
        Err(error) => {
            return IncludeResolution {
                status: IncludeStatus::Invalid {
                    path: include_path.to_string(),
                    message: format!(
                        "worksheet folder {} is unavailable: {error}",
                        base_dir.display()
                    ),
                },
                definitions: Vec::new(),
            };
        }
    };
    let target = base_dir.join(include_path);
    let canonical = match std::fs::canonicalize(&target) {
        Ok(path) => path,
        Err(error) => {
            return IncludeResolution {
                status: IncludeStatus::Missing {
                    path: include_path.to_string(),
                    message: error.to_string(),
                },
                definitions: Vec::new(),
            };
        }
    };
    if !canonical.starts_with(&canonical_base) {
        return IncludeResolution {
            status: IncludeStatus::Invalid {
                path: include_path.to_string(),
                message: "include path resolves outside the worksheet folder".to_string(),
            },
            definitions: Vec::new(),
        };
    }
    let mut definitions = Vec::new();
    let mut files = 0usize;
    let mut warnings = Vec::new();
    let mut chain = Vec::new();
    let result = collect_included_file(
        &canonical,
        &canonical_base,
        &mut chain,
        0,
        &mut definitions,
        &mut files,
        &mut warnings,
    );
    match result {
        Ok(()) => IncludeResolution {
            status: IncludeStatus::Loaded {
                files,
                definitions: definitions.len(),
                warnings,
            },
            definitions,
        },
        Err(IncludeFailure::Cycle(chain)) => IncludeResolution {
            status: IncludeStatus::Cycle {
                chain: chain
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect(),
            },
            definitions: Vec::new(),
        },
        Err(IncludeFailure::Missing(message)) => IncludeResolution {
            status: IncludeStatus::Missing {
                path: include_path.to_string(),
                message,
            },
            definitions: Vec::new(),
        },
        Err(IncludeFailure::Invalid(message)) => IncludeResolution {
            status: IncludeStatus::Invalid {
                path: include_path.to_string(),
                message,
            },
            definitions: Vec::new(),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_included_file(
    canonical: &Path,
    root_dir: &Path,
    chain: &mut Vec<PathBuf>,
    depth: usize,
    definitions: &mut Vec<(String, Statement)>,
    files: &mut usize,
    warnings: &mut Vec<String>,
) -> Result<(), IncludeFailure> {
    if chain.iter().any(|entry| entry == canonical) {
        let mut cycle = chain.clone();
        cycle.push(canonical.to_path_buf());
        return Err(IncludeFailure::Cycle(cycle));
    }
    if depth > MAX_INCLUDE_DEPTH {
        return Err(IncludeFailure::Invalid(format!(
            "include nesting exceeds maximum depth {MAX_INCLUDE_DEPTH}"
        )));
    }
    let worksheet = match read_mcrab_path(canonical) {
        Ok(worksheet) => worksheet,
        Err(McrabError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(IncludeFailure::Missing(format!(
                "file does not exist: {error}"
            )));
        }
        Err(error) => return Err(IncludeFailure::Invalid(error.to_string())),
    };
    chain.push(canonical.to_path_buf());
    *files += 1;
    let included_dir = canonical
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let result = collect_worksheet_definitions(
        &worksheet,
        &included_dir,
        root_dir,
        chain,
        depth,
        definitions,
        files,
        warnings,
    );
    chain.pop();
    result
}

#[allow(clippy::too_many_arguments)]
fn collect_worksheet_definitions(
    worksheet: &Worksheet,
    included_dir: &Path,
    root_dir: &Path,
    chain: &mut Vec<PathBuf>,
    depth: usize,
    definitions: &mut Vec<(String, Statement)>,
    files: &mut usize,
    warnings: &mut Vec<String>,
) -> Result<(), IncludeFailure> {
    let mut symbolic = SymbolicPass::new(true, &worksheet.calculation);
    for region in worksheet.evaluation_order() {
        if region.disable_calc {
            continue;
        }
        match &region.kind {
            RegionKind::Math(statement) => {
                let resolved = symbolic.resolve(statement);
                definitions.push((linear_source_for_statement(statement), resolved));
            }
            RegionKind::Table(table) => {
                for statement in table_column_statements(table) {
                    definitions.push((linear_source_for_statement(&statement), statement));
                }
            }
            RegionKind::Control(control) if control.variable.is_empty() => {}
            RegionKind::Control(control) => match control_definition(control) {
                Ok((source, statement)) => definitions.push((source, statement)),
                Err(error) => {
                    warnings.push(format!("Control '{}' skipped: {error}", control.variable))
                }
            },
            RegionKind::RichText(document) => {
                for embedded in document.embedded_math() {
                    if crate::struct_editor::statement_has_placeholders(embedded.statement) {
                        continue;
                    }
                    definitions.push((
                        linear_source_for_statement(embedded.statement),
                        symbolic.resolve(embedded.statement),
                    ));
                }
            }
            RegionKind::Include(include) => {
                let nested_path = &include.path;
                if let Err(message) = validate_include_path(nested_path) {
                    warnings.push(format!("Nested include '{nested_path}' skipped: {message}"));
                    continue;
                }
                let target = included_dir.join(nested_path);
                let nested_canonical = match std::fs::canonicalize(&target) {
                    Ok(path) => path,
                    Err(error) => {
                        warnings.push(format!("Nested include '{nested_path}' skipped: {error}"));
                        continue;
                    }
                };
                if !nested_canonical.starts_with(root_dir) {
                    warnings.push(format!(
                        "Nested include '{nested_path}' skipped: path resolves outside the worksheet folder"
                    ));
                    continue;
                }
                match collect_included_file(
                    &nested_canonical,
                    root_dir,
                    chain,
                    depth + 1,
                    definitions,
                    files,
                    warnings,
                ) {
                    Ok(()) => {}
                    Err(IncludeFailure::Cycle(cycle)) => {
                        return Err(IncludeFailure::Cycle(cycle));
                    }
                    Err(IncludeFailure::Missing(message))
                    | Err(IncludeFailure::Invalid(message)) => {
                        warnings.push(format!("Nested include '{nested_path}' skipped: {message}"));
                    }
                }
            }
            RegionKind::Area(_)
            | RegionKind::SolveBlock(_)
            | RegionKind::Image(_)
            | RegionKind::Plot(_)
            | RegionKind::Text(_) => {}
        }
    }
    Ok(())
}

/// Resolve every Include Worksheet region in `worksheet` (including includes
/// nested inside collapsible areas) for display status and warnings.
pub fn include_statuses(
    worksheet: &Worksheet,
    base_dir: Option<&Path>,
) -> BTreeMap<u64, IncludeStatus> {
    let disabled = crate::document_regions::disabled_region_ids(worksheet);
    let mut statuses = BTreeMap::new();
    for region in worksheet.evaluation_order() {
        collect_include_statuses(region, &disabled, base_dir, &mut statuses);
    }
    statuses
}

fn collect_include_statuses(
    region: &Region,
    disabled: &std::collections::BTreeSet<u64>,
    base_dir: Option<&Path>,
    out: &mut BTreeMap<u64, IncludeStatus>,
) {
    if let RegionKind::Include(include) = &region.kind {
        let resolution = resolve_include(base_dir, &include.path, disabled.contains(&region.id));
        out.insert(region.id, resolution.status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::Expr;
    use mathcrab_document::{Position, to_mcrab_string};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-include-{}-{label}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_ws(dir: &Path, name: &str, worksheet: &Worksheet) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, to_mcrab_string(worksheet).unwrap()).unwrap();
        path
    }

    fn define(name: &str, value: f64) -> Statement {
        Statement::Define {
            name: name.to_string(),
            expr: Expr::Number(value),
        }
    }

    #[test]
    fn resolves_definitions_recursively_in_reading_order() {
        let dir = temp_dir("chain");
        let mut leaf = Worksheet::new("leaf");
        leaf.add(
            Position { x: 0.0, y: 0.0 },
            RegionKind::Math(define("a", 2.0)),
        );
        leaf.add(
            Position { x: 0.0, y: 20.0 },
            RegionKind::Math(define("b", 3.0)),
        );
        write_ws(&dir, "leaf.mcrab", &leaf);

        let mut mid = Worksheet::new("mid");
        mid.add(
            Position { x: 0.0, y: 0.0 },
            RegionKind::Include(mathcrab_document::IncludeWorksheet {
                path: "leaf.mcrab".into(),
            }),
        );
        mid.add(
            Position { x: 0.0, y: 20.0 },
            RegionKind::Math(define("c", 4.0)),
        );
        write_ws(&dir, "mid.mcrab", &mid);

        let resolution = resolve_include(Some(&dir), "mid.mcrab", false);
        let IncludeStatus::Loaded {
            files, definitions, ..
        } = &resolution.status
        else {
            panic!("expected loaded, got {:?}", resolution.status);
        };
        assert_eq!(*files, 2);
        assert_eq!(*definitions, 3);
        let names: Vec<String> = resolution
            .definitions
            .iter()
            .filter_map(|(_, stmt)| match stmt {
                Statement::Define { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(names, vec!["a", "b", "c"]);

        let specs: Vec<crate::recalc::RegionSpec> = resolution
            .definitions
            .into_iter()
            .enumerate()
            .map(|(index, (source, stmt))| {
                crate::recalc::RegionSpec::math(index as u64 + 1, source, stmt)
            })
            .collect();
        let evaluations = crate::recalc::full_recompute(&specs);
        assert_eq!(
            evaluations.get(&2).and_then(|eval| eval.result.clone()),
            Some(Ok(mathcrab_core::Value::Number(
                mathcrab_core::Number::Real(3.0)
            )))
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn detects_direct_and_indirect_cycles() {
        let dir = temp_dir("cycle");
        let mut a = Worksheet::new("a");
        a.add(
            Position::default(),
            RegionKind::Include(mathcrab_document::IncludeWorksheet {
                path: "a.mcrab".into(),
            }),
        );
        write_ws(&dir, "a.mcrab", &a);
        let direct = resolve_include(Some(&dir), "a.mcrab", false);
        assert!(matches!(direct.status, IncludeStatus::Cycle { .. }));

        let mut b = Worksheet::new("b");
        b.add(
            Position::default(),
            RegionKind::Include(mathcrab_document::IncludeWorksheet {
                path: "c.mcrab".into(),
            }),
        );
        write_ws(&dir, "b.mcrab", &b);
        let mut c = Worksheet::new("c");
        c.add(
            Position::default(),
            RegionKind::Include(mathcrab_document::IncludeWorksheet {
                path: "b.mcrab".into(),
            }),
        );
        write_ws(&dir, "c.mcrab", &c);
        let indirect = resolve_include(Some(&dir), "b.mcrab", false);
        let IncludeStatus::Cycle { chain } = &indirect.status else {
            panic!("expected cycle, got {:?}", indirect.status);
        };
        assert!(chain.len() >= 3, "{chain:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reports_missing_invalid_and_disabled_includes() {
        let dir = temp_dir("status");
        assert!(matches!(
            resolve_include(Some(&dir), "missing.mcrab", false).status,
            IncludeStatus::Missing { .. }
        ));
        assert!(matches!(
            resolve_include(Some(&dir), "../escape.mcrab", false).status,
            IncludeStatus::Invalid { .. }
        ));
        assert_eq!(
            resolve_include(Some(&dir), "anything.mcrab", true).status,
            IncludeStatus::Disabled
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escape_outside_worksheet_folder() {
        let dir = temp_dir("symlink-root");
        let outside = temp_dir("symlink-outside");
        let mut target = Worksheet::new("outside");
        target.add(Position::default(), RegionKind::Math(define("secret", 1.0)));
        write_ws(&outside, "outside.mcrab", &target);
        std::os::unix::fs::symlink(outside.join("outside.mcrab"), dir.join("escape.mcrab"))
            .unwrap();
        let resolution = resolve_include(Some(&dir), "escape.mcrab", false);
        assert!(matches!(resolution.status, IncludeStatus::Invalid { .. }));
        assert!(resolution.status.summary().contains("outside"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn include_statuses_map_marks_each_include_region() {
        let dir = temp_dir("map");
        let mut root = Worksheet::new("root");
        let include_id = root.add(
            Position::default(),
            RegionKind::Include(mathcrab_document::IncludeWorksheet {
                path: "missing.mcrab".into(),
            }),
        );
        let disabled_id = root.add(
            Position { x: 0.0, y: 40.0 },
            RegionKind::Include(mathcrab_document::IncludeWorksheet {
                path: "missing.mcrab".into(),
            }),
        );
        root.region_mut(disabled_id).unwrap().disable_calc = true;
        let statuses = include_statuses(&root, Some(&dir));
        assert!(matches!(
            statuses.get(&include_id),
            Some(IncludeStatus::Missing { .. })
        ));
        assert_eq!(statuses.get(&disabled_id), Some(&IncludeStatus::Disabled));
        let _ = std::fs::remove_dir_all(dir);
    }
}
