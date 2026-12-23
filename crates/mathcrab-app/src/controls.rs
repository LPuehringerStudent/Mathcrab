//! Pure interactive input-control helpers and worksheet file-access policy.
//!
//! Input controls (`Slider`, `CheckBox`, `ComboBox`, `TextBox`, `RadioButton`)
//! are stored as document regions in `.mcrab` files and evaluate to ordinary
//! worksheet variable definitions in reading order. This module keeps variable
//! binding, display labels, authoring defaults, live value mutation, unique
//! variable naming, and worksheet-relative paths toolkit-free so they can be
//! unit-tested without a display.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use mathcrab_core::{Expr, Statement, is_valid_identifier};
use mathcrab_document::{
    ComboRow, ControlKind, ControlRegion, RadioOption, RegionKind, SliderOrientation, Worksheet,
};
use mathcrab_io::IoPolicy;

/// Default horizontal slider width in points.
pub const SLIDER_WIDTH_PT: f32 = 300.0;
/// Default horizontal slider height in points.
pub const SLIDER_HEIGHT_PT: f32 = 56.0;
/// Default vertical slider width in points.
pub const VERTICAL_SLIDER_WIDTH_PT: f32 = 96.0;
/// Default vertical slider height in points.
pub const VERTICAL_SLIDER_HEIGHT_PT: f32 = 200.0;
/// Default checkbox width in points.
pub const CHECKBOX_WIDTH_PT: f32 = 300.0;
/// Default checkbox height in points.
pub const CHECKBOX_HEIGHT_PT: f32 = 34.0;
/// Default combo-box width in points.
pub const COMBOBOX_WIDTH_PT: f32 = 300.0;
/// Default combo-box height in points.
pub const COMBOBOX_HEIGHT_PT: f32 = 62.0;
/// Default text-box width in points.
pub const TEXTBOX_WIDTH_PT: f32 = 300.0;
/// Default text-box height in points.
pub const TEXTBOX_HEIGHT_PT: f32 = 62.0;
/// Default radio-group width in points.
pub const RADIO_WIDTH_PT: f32 = 320.0;
/// Height of one radio option row in points.
pub const RADIO_ROW_HEIGHT_PT: f32 = 24.0;
/// Base height of a radio-group label row in points.
pub const RADIO_HEADER_HEIGHT_PT: f32 = 26.0;

/// Data-import helper variant offered by the Input/Output Ribbon tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataImportKind {
    /// Generate a `data := READCSV("file.csv")` definition.
    Csv,
    /// Generate a `data := READEXCEL("file.xlsx")` definition.
    Excel,
}

impl DataImportKind {
    /// Built-in Mathcrab function used by the generated definition.
    pub const fn function_name(self) -> &'static str {
        match self {
            Self::Csv => "READCSV",
            Self::Excel => "READEXCEL",
        }
    }

    /// Human-readable menu label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Csv => "Import CSV…",
            Self::Excel => "Import Excel…",
        }
    }

    /// File-extension filter for the native picker.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Excel => "xlsx",
        }
    }

    /// Default worksheet variable name for the generated definition.
    pub const fn default_variable(self) -> &'static str {
        "data"
    }
}

/// Build the definition statement for a quick Data Import helper.
pub fn data_import_statement(kind: DataImportKind, file_name: &str, variable: &str) -> Statement {
    Statement::Define {
        name: variable.to_string(),
        expr: Expr::Call {
            name: kind.function_name().to_string(),
            args: vec![Expr::String(file_name.to_string())],
        },
    }
}

/// Linear source shown/inserted for a quick Data Import definition.
pub fn data_import_source(kind: DataImportKind, file_name: &str, variable: &str) -> String {
    format!(
        "{variable} := {}(\"{}\")",
        kind.function_name(),
        file_name.replace('\\', "\\\\").replace('"', "\\\"")
    )
}

/// Default slider control.
pub fn slider_control(
    variable: impl Into<String>,
    label: impl Into<String>,
    min: f64,
    max: f64,
    step: f64,
    value: f64,
    unit: Option<&str>,
) -> ControlRegion {
    ControlRegion {
        variable: variable.into(),
        label: label.into(),
        kind: ControlKind::Slider {
            min,
            max,
            step,
            orientation: SliderOrientation::Horizontal,
            value: value.clamp(min, max),
            unit: unit.map(str::to_string),
        },
    }
}

/// Default vertical slider control.
pub fn vertical_slider_control(
    variable: impl Into<String>,
    label: impl Into<String>,
    min: f64,
    max: f64,
    step: f64,
    value: f64,
    unit: Option<&str>,
) -> ControlRegion {
    let mut control = slider_control(variable, label, min, max, step, value, unit);
    if let ControlKind::Slider { orientation, .. } = &mut control.kind {
        *orientation = SliderOrientation::Vertical;
    }
    control
}

/// Default checkbox control.
pub fn checkbox_control(
    variable: impl Into<String>,
    label: impl Into<String>,
    checked: bool,
    as_number: bool,
) -> ControlRegion {
    ControlRegion {
        variable: variable.into(),
        label: label.into(),
        kind: ControlKind::CheckBox { checked, as_number },
    }
}

/// Default combo-box control.
pub fn combobox_control(
    variable: impl Into<String>,
    label: impl Into<String>,
    rows: Vec<ComboRow>,
    selected: usize,
) -> ControlRegion {
    let selected = selected.min(rows.len().saturating_sub(1));
    ControlRegion {
        variable: variable.into(),
        label: label.into(),
        kind: ControlKind::ComboBox { rows, selected },
    }
}

/// Default text-box control.
pub fn textbox_control(
    variable: impl Into<String>,
    label: impl Into<String>,
    text: impl Into<String>,
    unit: Option<&str>,
) -> ControlRegion {
    ControlRegion {
        variable: variable.into(),
        label: label.into(),
        kind: ControlKind::TextBox {
            text: text.into(),
            unit: unit.map(str::to_string),
        },
    }
}

/// Default radio-button group.
pub fn radiobutton_control(
    variable: impl Into<String>,
    label: impl Into<String>,
    options: Vec<RadioOption>,
    selected: usize,
) -> ControlRegion {
    let selected = selected.min(options.len().saturating_sub(1));
    ControlRegion {
        variable: variable.into(),
        label: label.into(),
        kind: ControlKind::RadioButton { options, selected },
    }
}

/// Default steel-profile ComboBox rows (`value` is cross-sectional area).
pub fn default_beam_profile_rows() -> Vec<ComboRow> {
    vec![
        ComboRow::new("IPE 100", 10.3, Some("cm^2")),
        ComboRow::new("IPE 160", 20.1, Some("cm^2")),
        ComboRow::new("IPE 200", 28.5, Some("cm^2")),
        ComboRow::new("IPE 300", 53.8, Some("cm^2")),
    ]
}

/// Default material yield-strength RadioButton options.
pub fn default_material_options() -> Vec<RadioOption> {
    vec![
        RadioOption::new("Steel S235", 235.0, Some("MPa")),
        RadioOption::new("Aluminium 6061", 276.0, Some("MPa")),
        RadioOption::new("Titanium Ti-6Al-4V", 880.0, Some("MPa")),
    ]
}

/// Width and height in points for a control region's default layout.
pub fn control_size(control: &ControlRegion) -> (f32, f32) {
    match &control.kind {
        ControlKind::Slider { orientation, .. } => match orientation {
            SliderOrientation::Horizontal => (SLIDER_WIDTH_PT, SLIDER_HEIGHT_PT),
            SliderOrientation::Vertical => (VERTICAL_SLIDER_WIDTH_PT, VERTICAL_SLIDER_HEIGHT_PT),
        },
        ControlKind::CheckBox { .. } => (CHECKBOX_WIDTH_PT, CHECKBOX_HEIGHT_PT),
        ControlKind::ComboBox { .. } => (COMBOBOX_WIDTH_PT, COMBOBOX_HEIGHT_PT),
        ControlKind::TextBox { .. } => (TEXTBOX_WIDTH_PT, TEXTBOX_HEIGHT_PT),
        ControlKind::RadioButton { options, .. } => (
            RADIO_WIDTH_PT,
            RADIO_HEADER_HEIGHT_PT + RADIO_ROW_HEIGHT_PT * options.len() as f32,
        ),
    }
}

/// Accessible description of a control region including its bound variable and
/// current readout.
pub fn control_accessible_label(control: &ControlRegion) -> String {
    let kind = match &control.kind {
        ControlKind::Slider { .. } => "slider",
        ControlKind::CheckBox { .. } => "checkbox",
        ControlKind::ComboBox { .. } => "combobox",
        ControlKind::TextBox { .. } => "text box",
        ControlKind::RadioButton { .. } => "radio group",
    };
    format!(
        "{} {} bound to {}: {}",
        control.label,
        kind,
        control.variable,
        control.value_readout()
    )
}

/// Definition source and AST for a control region, with a readable error for
/// invalid TextBox content or unknown units.
pub fn control_definition(control: &ControlRegion) -> Result<(String, Statement), String> {
    control.definition_statement()
}

/// Collect every worksheet variable name already used by math definitions,
/// tables, controls, and included/embedded statements.
pub fn worksheet_defined_names(worksheet: &Worksheet) -> BTreeSet<String> {
    fn collect_statement(stmt: &Statement, names: &mut BTreeSet<String>) {
        match stmt {
            Statement::Define { name, .. }
            | Statement::GlobalDefine { name, .. }
            | Statement::DefineFunction { name, .. } => {
                names.insert(name.clone());
            }
            Statement::Evaluate(_) | Statement::SymbolicEval { .. } => {}
        }
    }
    let mut names = BTreeSet::new();
    for region in worksheet.evaluation_order() {
        match &region.kind {
            RegionKind::Math(stmt) => collect_statement(stmt, &mut names),
            RegionKind::Table(table) => {
                for column in &table.columns {
                    names.insert(column.name.clone());
                }
            }
            RegionKind::Control(control) => {
                names.insert(control.variable.clone());
            }
            RegionKind::RichText(document) => {
                for embedded in document.embedded_math() {
                    if crate::struct_editor::statement_has_placeholders(embedded.statement) {
                        continue;
                    }
                    collect_statement(embedded.statement, &mut names);
                }
            }
            _ => {}
        }
    }
    names
}

/// Return `base` if unused, otherwise `base_2`, `base_3`, … as a valid
/// worksheet identifier.
pub fn unique_control_variable(worksheet: &Worksheet, base: &str) -> String {
    let existing = worksheet_defined_names(worksheet);
    let sanitized: String = base
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, '_' | '\'' | '′') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let candidate_base = if sanitized.is_empty()
        || sanitized
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_digit())
        || !is_valid_identifier(&sanitized)
    {
        format!("value_{sanitized}")
    } else {
        sanitized
    };
    if !existing.contains(&candidate_base) {
        return candidate_base;
    }
    let mut index = 2usize;
    loop {
        let candidate = format!("{candidate_base}_{index}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        index = index.saturating_add(1);
    }
}

/// Clamp and snap a slider value to its step grid, returning the updated value.
pub fn snap_slider_value(min: f64, max: f64, step: f64, value: f64) -> f64 {
    if !min.is_finite() || !max.is_finite() || !step.is_finite() || step <= 0.0 || min >= max {
        return if value == 0.0 { 0.0 } else { value };
    }
    let clamped = value.clamp(min, max);
    let steps = ((clamped - min) / step).round();
    let snapped = min + steps * step;
    if snapped < min {
        min
    } else if snapped > max {
        max
    } else if snapped == 0.0 {
        0.0
    } else {
        snapped
    }
}

/// Update a slider control's value on a worksheet region (snapping to step).
pub fn set_slider_value(worksheet: &mut Worksheet, id: u64, value: f64) -> bool {
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Control(control) = &mut region.kind else {
        return false;
    };
    let ControlKind::Slider {
        min,
        max,
        step,
        value: current,
        ..
    } = &mut control.kind
    else {
        return false;
    };
    if !value.is_finite() {
        return false;
    }
    let next = snap_slider_value(*min, *max, *step, value);
    if *current == next {
        return false;
    }
    *current = next;
    true
}

/// Update a slider control's orientation.
pub fn set_slider_orientation(
    worksheet: &mut Worksheet,
    id: u64,
    orientation: SliderOrientation,
) -> bool {
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Control(control) = &mut region.kind else {
        return false;
    };
    let ControlKind::Slider {
        orientation: current,
        ..
    } = &mut control.kind
    else {
        return false;
    };
    if *current == orientation {
        return false;
    }
    *current = orientation;
    true
}

/// Update a checkbox control's checked state.
pub fn set_checkbox_checked(worksheet: &mut Worksheet, id: u64, checked: bool) -> bool {
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Control(control) = &mut region.kind else {
        return false;
    };
    let ControlKind::CheckBox {
        checked: current, ..
    } = &mut control.kind
    else {
        return false;
    };
    if *current == checked {
        return false;
    }
    *current = checked;
    true
}

/// Update a combo-box control's selected row.
pub fn set_combobox_selected(worksheet: &mut Worksheet, id: u64, selected: usize) -> bool {
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Control(control) = &mut region.kind else {
        return false;
    };
    let ControlKind::ComboBox {
        rows,
        selected: current,
    } = &mut control.kind
    else {
        return false;
    };
    if selected >= rows.len() || *current == selected {
        return false;
    }
    *current = selected;
    true
}

/// Update a text-box control's text value.
pub fn set_textbox_text(worksheet: &mut Worksheet, id: u64, text: impl Into<String>) -> bool {
    let text = text.into();
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Control(control) = &mut region.kind else {
        return false;
    };
    let ControlKind::TextBox { text: current, .. } = &mut control.kind else {
        return false;
    };
    if *current == text {
        return false;
    }
    *current = text;
    true
}

/// Update a radio-button group's selected option.
pub fn set_radiobutton_selected(worksheet: &mut Worksheet, id: u64, selected: usize) -> bool {
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Control(control) = &mut region.kind else {
        return false;
    };
    let ControlKind::RadioButton {
        options,
        selected: current,
    } = &mut control.kind
    else {
        return false;
    };
    if selected >= options.len() || *current == selected {
        return false;
    }
    *current = selected;
    true
}

/// Find the base directory used for worksheet-relative file paths.
///
/// Saved worksheets use their parent folder; unsaved worksheets fall back to
/// the process working directory so sandboxed I/O still has a concrete root.
pub fn worksheet_base_dir(worksheet_path: Option<&Path>) -> PathBuf {
    worksheet_path
        .and_then(Path::parent)
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Build the default sandboxed worksheet-relative I/O policy.
///
/// Relative paths are confined to the worksheet folder, `..` traversal and
/// absolute paths outside the folder are rejected, and symlink escapes fail.
pub fn worksheet_io_policy(worksheet_path: Option<&Path>) -> IoPolicy {
    IoPolicy::new(worksheet_base_dir(worksheet_path))
}

/// Sandboxed policy for an explicit worksheet folder, if supplied.
pub fn io_policy_for_base_dir(base_dir: Option<&Path>) -> Option<IoPolicy> {
    base_dir.map(IoPolicy::new)
}

/// Express `target` as a safe relative path inside the worksheet folder.
///
/// Both paths are canonicalized; paths outside the worksheet folder or with
/// unsupported components are rejected so persisted `.mcrab` references stay
/// portable and sandboxed.
pub fn relative_worksheet_path(
    target: &Path,
    worksheet_path: Option<&Path>,
) -> Result<String, String> {
    let base = worksheet_base_dir(worksheet_path);
    let canonical_base = std::fs::canonicalize(&base).map_err(|error| {
        format!(
            "cannot resolve worksheet folder {}: {error}",
            base.display()
        )
    })?;
    let canonical_target = std::fs::canonicalize(target)
        .map_err(|error| format!("cannot resolve {}: {error}", target.display()))?;
    let relative = canonical_target
        .strip_prefix(&canonical_base)
        .map_err(|_| {
            format!(
                "{} must be inside the worksheet folder {}",
                target.display(),
                canonical_base.display()
            )
        })?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                let text = part
                    .to_str()
                    .ok_or_else(|| "path contains non-UTF-8 characters".to_string())?;
                if text.is_empty() || text == "." || text == ".." {
                    return Err("path contains an invalid component".to_string());
                }
                parts.push(text.to_string());
            }
            _ => return Err("path contains an unsupported component".to_string()),
        }
    }
    if parts.is_empty() {
        return Err("path must name a file inside the worksheet folder".to_string());
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{Number, Value};
    use mathcrab_document::Position;

    #[test]
    fn control_definitions_bind_variables_with_units_and_booleans() {
        let slider = slider_control("load", "Load", 0.0, 10.0, 0.5, 2.5, Some("kN"));
        let (source, stmt) = control_definition(&slider).unwrap();
        assert_eq!(source, "load := 2.5 kN");
        let mut env = mathcrab_core::Environment::new();
        env.exec(&stmt).unwrap();
        let Value::Quantity(quantity) = env.get("load").unwrap() else {
            panic!("expected quantity");
        };
        assert!((quantity.value.re() - 2500.0).abs() < 1e-9);

        let checkbox = checkbox_control("enabled", "Enabled", true, false);
        let (_, stmt) = control_definition(&checkbox).unwrap();
        let mut env = mathcrab_core::Environment::new();
        env.exec(&stmt).unwrap();
        assert_eq!(env.get("enabled"), Some(&Value::Bool(true)));

        let numeric_checkbox = checkbox_control("flag", "Flag", true, true);
        let (_, stmt) = control_definition(&numeric_checkbox).unwrap();
        let mut env = mathcrab_core::Environment::new();
        env.exec(&stmt).unwrap();
        assert_eq!(env.get("flag"), Some(&Value::Number(Number::Real(1.0))));

        let combo = combobox_control(
            "area",
            "Profile",
            vec![
                ComboRow::new("IPE 100", 10.3, Some("cm^2")),
                ComboRow::new("IPE 200", 28.5, Some("cm^2")),
            ],
            1,
        );
        let (source, stmt) = control_definition(&combo).unwrap();
        assert_eq!(source, "area := 28.5 cm^2");
        let mut env = mathcrab_core::Environment::new();
        env.exec(&stmt).unwrap();
        let Value::Quantity(quantity) = env.get("area").unwrap() else {
            panic!("expected quantity");
        };
        assert!((quantity.value.re() - 28.5e-4).abs() < 1e-12);
        assert_eq!(quantity.dim.to_string(), "m^2");

        let text = textbox_control("factor", "Factor", "3.5", None);
        let (_, stmt) = control_definition(&text).unwrap();
        let mut env = mathcrab_core::Environment::new();
        env.exec(&stmt).unwrap();
        assert_eq!(env.get("factor"), Some(&Value::Number(Number::Real(3.5))));

        let radio = radiobutton_control("fy", "Material", default_material_options(), 0);
        let (source, stmt) = control_definition(&radio).unwrap();
        assert_eq!(source, "fy := 235 MPa");
        let mut env = mathcrab_core::Environment::new();
        env.exec(&stmt).unwrap();
        let Value::Quantity(quantity) = env.get("fy").unwrap() else {
            panic!("expected quantity");
        };
        assert!((quantity.value.re() - 235e6).abs() < 1e-3);

        let invalid = textbox_control("bad", "Bad", "not-a-number", None);
        assert!(control_definition(&invalid).is_err());

        let ratio = slider_control(
            "pressure",
            "Pressure",
            0.0,
            500.0,
            5.0,
            120.0,
            Some("N/mm^2"),
        );
        let (source, stmt) = control_definition(&ratio).unwrap();
        assert_eq!(source, "pressure := 120 N/mm^2");
        let mut env = mathcrab_core::Environment::new();
        env.exec(&stmt).unwrap();
        let Value::Quantity(quantity) = env.get("pressure").unwrap() else {
            panic!("expected quantity");
        };
        assert!((quantity.value.re() - 120e6).abs() < 1e-3);
        assert_eq!(quantity.dim.to_string(), "m^-1·kg·s^-2");

        let bad_slider = slider_control("q", "Q", 0.0, 1.0, 0.1, 0.5, Some("bogus^2"));
        assert!(control_definition(&bad_slider).is_err());
        assert!(mathcrab_document::validate_control_unit_symbol("cm^0").is_err());
        assert!(mathcrab_document::validate_control_unit_symbol("cm^").is_err());
        assert!(mathcrab_document::validate_control_unit_symbol("N//mm^2").is_err());
    }

    #[test]
    fn control_mutations_snap_values_and_preserve_bounds() {
        let mut ws = Worksheet::new("Controls");
        let slider = slider_control("load", "Load", 0.0, 10.0, 0.5, 1.0, None);
        let id = ws.add(Position::default(), RegionKind::Control(slider));
        assert!(set_slider_value(&mut ws, id, 3.26));
        let RegionKind::Control(control) = &ws.region(id).unwrap().kind else {
            panic!("control expected");
        };
        let ControlKind::Slider { value, .. } = &control.kind else {
            panic!("slider expected");
        };
        assert!((*value - 3.5).abs() < 1e-12);
        assert!(set_slider_value(&mut ws, id, 100.0));
        let RegionKind::Control(control) = &ws.region(id).unwrap().kind else {
            panic!("control expected");
        };
        let ControlKind::Slider { value, .. } = &control.kind else {
            panic!("slider expected");
        };
        assert!((*value - 10.0).abs() < 1e-12);
        assert!(!set_slider_value(&mut ws, id, 10.0));

        let checkbox = checkbox_control("flag", "Flag", false, false);
        let id = ws.add(Position::default(), RegionKind::Control(checkbox));
        assert!(set_checkbox_checked(&mut ws, id, true));
        assert!(!set_checkbox_checked(&mut ws, id, true));
        assert!(set_checkbox_checked(&mut ws, id, false));

        let combo = combobox_control("profile", "Profile", default_beam_profile_rows(), 0);
        let id = ws.add(Position::default(), RegionKind::Control(combo));
        assert!(set_combobox_selected(&mut ws, id, 2));
        assert!(!set_combobox_selected(&mut ws, id, 99));
        assert!(set_combobox_selected(&mut ws, id, 1));

        let text = textbox_control("factor", "Factor", "1", None);
        let id = ws.add(Position::default(), RegionKind::Control(text));
        assert!(set_textbox_text(&mut ws, id, "2.5"));
        assert!(!set_textbox_text(&mut ws, id, "2.5"));

        let radio = radiobutton_control("fy", "Material", default_material_options(), 0);
        let id = ws.add(Position::default(), RegionKind::Control(radio));
        assert!(set_radiobutton_selected(&mut ws, id, 1));
        assert!(!set_radiobutton_selected(&mut ws, id, 5));
    }

    #[test]
    fn unique_variable_avoids_existing_control_and_math_names() {
        let mut ws = Worksheet::new("Unique");
        ws.add(
            Position::default(),
            RegionKind::Control(slider_control("load", "Load", 0.0, 1.0, 0.1, 0.5, None)),
        );
        assert_eq!(unique_control_variable(&ws, "load"), "load_2");
        ws.add(
            Position::default(),
            RegionKind::Math(Statement::Define {
                name: "load_2".into(),
                expr: Expr::Number(1.0),
            }),
        );
        assert_eq!(unique_control_variable(&ws, "load"), "load_3");
        assert_eq!(unique_control_variable(&ws, "9 weird"), "value_9_weird");
    }

    #[test]
    fn data_import_helper_generates_definition_statements() {
        let stmt = data_import_statement(DataImportKind::Csv, "beam.csv", "data");
        assert_eq!(
            stmt,
            Statement::Define {
                name: "data".into(),
                expr: Expr::Call {
                    name: "READCSV".into(),
                    args: vec![Expr::String("beam.csv".into())],
                },
            }
        );
        assert_eq!(
            data_import_source(DataImportKind::Excel, "book.xlsx", "table"),
            "table := READEXCEL(\"book.xlsx\")"
        );
    }

    #[test]
    fn relative_paths_stay_inside_worksheet_folder() {
        let dir =
            std::env::temp_dir().join(format!("mathcrab-controls-relative-{}", std::process::id()));
        let nested = dir.join("data");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&nested).unwrap();
        let sheet = dir.join("sheet.mcrab");
        let target = nested.join("input.csv");
        std::fs::write(&sheet, b"{}").unwrap();
        std::fs::write(&target, b"1,2\n").unwrap();
        let relative = relative_worksheet_path(&target, Some(&sheet)).unwrap();
        assert_eq!(relative, "data/input.csv");
        let outside =
            std::env::temp_dir().join(format!("mathcrab-outside-{}.csv", std::process::id()));
        std::fs::write(&outside, b"1").unwrap();
        assert!(relative_worksheet_path(&outside, Some(&sheet)).is_err());
        let _ = std::fs::remove_file(outside);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn control_interactions_trigger_downstream_incremental_recalculation() {
        use crate::domain::region_specs;
        use crate::recalc::IncrementalEngine;
        use mathcrab_document::RegionKind;

        let mut ws = Worksheet::new("Controls recalc");
        let slider_id = ws.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::Control(slider_control("load", "Load", 0.0, 100.0, 5.0, 25.0, None)),
        );
        let combo_id = ws.add(
            Position { x: 72.0, y: 132.0 },
            RegionKind::Control(combobox_control(
                "profile",
                "Profile",
                vec![
                    ComboRow::new("IPE 100", 10.3, None),
                    ComboRow::new("IPE 300", 53.8, None),
                ],
                0,
            )),
        );
        let checkbox_id = ws.add(
            Position { x: 72.0, y: 200.0 },
            RegionKind::Control(checkbox_control("enabled", "Enabled", true, false)),
        );
        let total_id = ws.add(
            Position { x: 420.0, y: 260.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Binary {
                op: mathcrab_core::BinOp::Add,
                lhs: Box::new(Expr::Ident("load".into())),
                rhs: Box::new(Expr::Ident("profile".into())),
            })),
        );
        let gate_id = ws.add(
            Position { x: 420.0, y: 320.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Call {
                name: "if".into(),
                args: vec![
                    Expr::Ident("enabled".into()),
                    Expr::Number(1.0),
                    Expr::Number(0.0),
                ],
            })),
        );

        let mut engine = IncrementalEngine::new();
        let specs = region_specs(&ws, None);
        engine.sync(&specs);
        let total = engine.evaluation(total_id).unwrap().result.clone().unwrap();
        assert!(matches!(total, Ok(Value::Number(Number::Real(x))) if (x - 35.3).abs() < 1e-9));
        let gate = engine.evaluation(gate_id).unwrap().result.clone().unwrap();
        assert!(matches!(gate, Ok(Value::Number(Number::Real(x))) if (x - 1.0).abs() < 1e-9));

        // Mutating a slider changes its generated definition and marks only
        // dependent regions pending; incremental sync updates downstream math.
        assert!(set_slider_value(&mut ws, slider_id, 60.0));
        assert!(set_combobox_selected(&mut ws, combo_id, 1));
        assert!(set_checkbox_checked(&mut ws, checkbox_id, false));
        let specs = region_specs(&ws, None);
        let report = engine.sync(&specs);
        assert!(report.dirty.contains(&total_id));
        assert!(report.dirty.contains(&gate_id));
        let total = engine.evaluation(total_id).unwrap().result.clone().unwrap();
        assert!(matches!(total, Ok(Value::Number(Number::Real(x))) if (x - 113.8).abs() < 1e-9));
        let gate = engine.evaluation(gate_id).unwrap().result.clone().unwrap();
        assert!(matches!(gate, Ok(Value::Number(Number::Real(x))) if (x - 0.0).abs() < 1e-9));
    }

    #[test]
    fn io_policy_is_sandboxed_to_worksheet_folder() {
        let dir =
            std::env::temp_dir().join(format!("mathcrab-controls-policy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sheet = dir.join("sheet.mcrab");
        let policy = worksheet_io_policy(Some(&sheet));
        assert!(policy.is_sandboxed());
        assert!(!policy.is_read_only());
        assert_eq!(policy.base_dir(), dir.as_path());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
