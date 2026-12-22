//! Pure calculation-ribbon helpers: worksheet settings, unit-system display
//! conversion, and environment construction.
//!
//! # Reference source
//!
//! - `managed/Ptc.Controls.Core/Ptc.Controls/CalculationVariables.cs`
//!   (`Tol`, `CTol`, `IndexOrigin`, `RandSeed` defaults and names).
//! - `managed/Ptc.Controls.Core/Ptc.Controls/CalculationOptions.cs`
//!   (`StrictComparisions`, `StrictSingularityChecking`,
//!   `UnitsAndConstantsInSymbolics`, `IsAutoCalcOn`).
//! - `managed/MathcadPrime/Spirit/CalculationOptionsRibbonBar.cs`,
//!   `CalculationErrorTracingRibbonBar.cs`, `WorksheetCommands.cs`
//!   (`CalculateNow`, `ToggleAutoCalculation`, `StopRunningCalculations`,
//!   `GoToFirst/Previous/Next/LastError`).
//! - `crates/mathcrab-units/src/systems.rs` canonical display tables for
//!   `SI`, `USCS`, and `CGS`.

use mathcrab_core::{
    Dimension, Environment, FormatOptions, Number, Value, format_value, format_value_in_unit,
};
use mathcrab_document::{CalculationSettings, UnitSystem, Worksheet};

/// Metadata key recording a `Custom` worksheet unit-system selection in the
/// worksheet's preserved metadata map.
pub const CUSTOM_UNIT_SYSTEM_METADATA_KEY: &str = "mathcrab.unit_system";

/// Unit system choice offered by the Calculation ribbon tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum UnitSystemSetting {
    /// International System of Units.
    #[default]
    Si,
    /// US customary units.
    Us,
    /// Centimetre-gram-second units.
    Cgs,
    /// Dimensionless / no preferred unit system.
    None,
    /// User-customized system (SI base with per-dimension overrides in the
    /// full units model).
    Custom,
}

impl UnitSystemSetting {
    /// All unit systems in display order.
    pub const ALL: &'static [Self] = &[Self::Si, Self::Us, Self::Cgs, Self::None, Self::Custom];

    /// Human-readable label shown on ribbon controls.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Si => "SI",
            Self::Us => "USCS",
            Self::Cgs => "CGS",
            Self::None => "None",
            Self::Custom => "Custom",
        }
    }

    /// Stable token used in metadata.
    pub const fn token(self) -> &'static str {
        match self {
            Self::Si => "si",
            Self::Us => "uscs",
            Self::Cgs => "cgs",
            Self::None => "none",
            Self::Custom => "custom",
        }
    }

    /// Parse a unit-system token.
    pub fn parse(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "si" => Some(Self::Si),
            "uscs" | "us" => Some(Self::Us),
            "cgs" => Some(Self::Cgs),
            "none" => Some(Self::None),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    /// Read the unit-system selection from a worksheet.
    pub fn from_worksheet(worksheet: &Worksheet) -> Self {
        if let Some(value) = worksheet
            .metadata
            .get(CUSTOM_UNIT_SYSTEM_METADATA_KEY)
            .and_then(serde_json::Value::as_str)
            && let Some(setting) = Self::parse(value)
        {
            return setting;
        }
        match worksheet.settings.unit_system {
            UnitSystem::Si => Self::Si,
            UnitSystem::Us => Self::Us,
            UnitSystem::Cgs => Self::Cgs,
        }
    }

    /// Apply this selection to `worksheet`, returning `true` when anything
    /// changed (legacy unit system or custom metadata token).
    pub fn apply_to_worksheet(self, worksheet: &mut Worksheet) -> bool {
        let before = Self::from_worksheet(worksheet);
        let legacy = match self {
            Self::Si | Self::Custom | Self::None => UnitSystem::Si,
            Self::Us => UnitSystem::Us,
            Self::Cgs => UnitSystem::Cgs,
        };
        worksheet.settings.unit_system = legacy;
        if matches!(self, Self::Custom | Self::None) {
            worksheet.metadata.insert(
                CUSTOM_UNIT_SYSTEM_METADATA_KEY.to_string(),
                serde_json::Value::String(self.token().to_string()),
            );
        } else {
            worksheet.metadata.remove(CUSTOM_UNIT_SYSTEM_METADATA_KEY);
        }
        before != self
    }

    /// Canonical display unit for `dim` under this unit system.
    ///
    /// `SI`, `None` and `Custom` return `None` to preserve the core's coherent SI
    /// derived-unit formatter (`simplify_units`), or dimensionless output for
    /// `None`; `USCS` and `CGS` return the canonical display symbol matching
    /// Mathcad Prime's built-in tables.
    pub fn canonical_unit(self, dim: Dimension) -> Option<&'static str> {
        let lookup = |table: &[(&[i8; 7], &'static str)]| {
            table
                .iter()
                .find(|(exponents, _)| **exponents == dim.0)
                .map(|(_, symbol)| *symbol)
        };
        match self {
            Self::Si | Self::Custom | Self::None => None,
            Self::Us => lookup(USCS_UNITS),
            Self::Cgs => lookup(CGS_UNITS),
        }
    }

    /// True when results need display-unit conversion for this selection.
    pub const fn converts_display_units(self) -> bool {
        matches!(self, Self::Us | Self::Cgs)
    }
}

/// US customary canonical display units (Mathcad Prime `SystemUSBase` /
/// `SystemUSDerived`).
const USCS_UNITS: &[(&[i8; 7], &str)] = &[
    (&[1, 0, 0, 0, 0, 0, 0], "ft"),
    (&[0, 1, 0, 0, 0, 0, 0], "lbm"),
    (&[0, 0, 1, 0, 0, 0, 0], "s"),
    (&[0, 0, 0, 1, 0, 0, 0], "A"),
    (&[0, 0, 0, 0, 1, 0, 0], "°F"),
    (&[0, 0, 0, 0, 0, 1, 0], "mol"),
    (&[0, 0, 0, 0, 0, 0, 1], "cd"),
    (&[1, 1, -2, 0, 0, 0, 0], "lbf"),
    (&[2, 1, -2, 0, 0, 0, 0], "BTU"),
    (&[2, 1, -3, 0, 0, 0, 0], "W"),
    (&[-1, 1, -2, 0, 0, 0, 0], "psi"),
    (&[0, 0, 1, 1, 0, 0, 0], "C"),
    (&[2, 1, -3, -1, 0, 0, 0], "V"),
    (&[-2, -1, 4, 2, 0, 0, 0], "F"),
    (&[2, 1, -3, -2, 0, 0, 0], "Ω"),
    (&[-2, -1, 3, 2, 0, 0, 0], "S"),
    (&[2, 1, -2, -1, 0, 0, 0], "Wb"),
    (&[0, 1, -2, -1, 0, 0, 0], "T"),
    (&[2, 1, -2, -2, 0, 0, 0], "H"),
    (&[3, 0, 0, 0, 0, 0, 0], "gal"),
    (&[-2, 0, 0, 0, 0, 0, 1], "lx"),
    (&[2, 0, -2, 0, 0, 0, 0], "Sv"),
    (&[0, 0, -1, 0, 0, 1, 0], "kat"),
    (&[2, 0, -1, 0, 0, 0, 0], "St"),
];

/// CGS canonical display units (Mathcad Prime `SystemCGSBase` /
/// `SystemCGSDerived`).
const CGS_UNITS: &[(&[i8; 7], &str)] = &[
    (&[1, 0, 0, 0, 0, 0, 0], "cm"),
    (&[0, 1, 0, 0, 0, 0, 0], "g"),
    (&[0, 0, 1, 0, 0, 0, 0], "s"),
    (&[0, 0, 0, 1, 0, 0, 0], "A"),
    (&[0, 0, 0, 0, 1, 0, 0], "K"),
    (&[0, 0, 0, 0, 0, 1, 0], "mol"),
    (&[0, 0, 0, 0, 0, 0, 1], "cd"),
    (&[1, 1, -2, 0, 0, 0, 0], "dyn"),
    (&[2, 1, -2, 0, 0, 0, 0], "erg"),
    (&[2, 1, -3, 0, 0, 0, 0], "W"),
    (&[-1, 1, -2, 0, 0, 0, 0], "Ba"),
    (&[3, 0, 0, 0, 0, 0, 0], "mL"),
    (&[-2, 0, 0, 0, 0, 0, 1], "lx"),
    (&[2, 0, -2, 0, 0, 0, 0], "Sv"),
    (&[0, 0, -1, 0, 0, 1, 0], "kat"),
    (&[-1, 1, -1, 0, 0, 0, 0], "P"),
    (&[2, 0, -1, 0, 0, 0, 0], "St"),
];

/// Format a result value using a per-region display unit override or the
/// worksheet unit system's canonical display unit.
///
/// Returns `Err` when a per-region display unit is incompatible or unknown, so
/// callers can surface a clean region error instead of panicking.
pub fn format_result_for_unit_system(
    value: &Value,
    opts: &FormatOptions,
    display_unit: Option<&str>,
    system: UnitSystemSetting,
) -> Result<String, String> {
    if let Some(unit) = display_unit.map(str::trim).filter(|unit| !unit.is_empty()) {
        return format_value_in_unit(value, unit, opts).map_err(|error| error.to_string());
    }
    if system.converts_display_units() {
        if let Value::Quantity(quantity) = value
            && let Some(symbol) = system.canonical_unit(quantity.dim)
        {
            return match format_value_in_unit(value, symbol, opts) {
                Ok(formatted) => Ok(formatted),
                Err(_) => Ok(format_value(value, opts)),
            };
        }
        if let Value::Vector(items) = value {
            let parts: Vec<String> = items
                .iter()
                .map(|item| format_result_for_unit_system(item, opts, None, system))
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(format!("[{}]", parts.join(", ")));
        }
    }
    Ok(format_value(value, opts))
}

/// Build a fresh evaluation [`Environment`] configured from worksheet
/// calculation settings.
///
/// Applies `ORIGIN`, `TOL`, and `CTOL` (`Environment::set_tol` requires
/// `(0, 1]`; non-positive stored tolerances fall back to the Prime defaults so
/// the UI can accept `0` while evaluation stays well-defined) and binds the
/// worksheet `rand_seed` built-in variable.
pub fn environment_for_settings(settings: &CalculationSettings) -> Environment {
    let settings = settings.clamped();
    let mut env = Environment::new();
    env.set_origin(i64::from(settings.origin));
    let tol = if settings.tol > 0.0 {
        settings.tol
    } else {
        mathcrab_core::DEFAULT_TOL
    };
    let ctol = if settings.ctol > 0.0 {
        settings.ctol
    } else {
        mathcrab_core::DEFAULT_CTOL
    };
    let _ = env.set_tol(tol);
    let _ = env.set_ctol(ctol);
    env.define(
        "rand_seed",
        Value::Number(Number::Real(settings.random_seed as f64)),
    );
    env
}

/// True when two calculation settings produce the same evaluation results.
///
/// `auto_recalculate` only controls *when* evaluation runs, so toggling Auto
/// Calculation keeps previously computed results current instead of marking
/// every region stale.
pub fn same_evaluation_settings(left: &CalculationSettings, right: &CalculationSettings) -> bool {
    let left = left.clamped();
    let right = right.clamped();
    left.origin == right.origin
        && left.tol == right.tol
        && left.ctol == right.ctol
        && left.random_seed == right.random_seed
        && left.strict_singularity_check == right.strict_singularity_check
        && left.exact_boolean == right.exact_boolean
        && left.units_in_symbolics == right.units_in_symbolics
        && left.constants_in_symbolics == right.constants_in_symbolics
        && left.zero_over_zero == right.zero_over_zero
}

/// Parse a tolerance value for UI entry, returning `None` for non-finite or
/// non-numeric text.
pub fn parse_tolerance(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 1.0))
}

/// Clamp a user-entered tolerance to the Prime settings bounds `0..=1`.
pub fn clamp_tolerance_ui(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        mathcrab_document::DEFAULT_TOL
    }
}

/// Format a tolerance for compact ribbon display (`0.001` etc.).
pub fn format_tolerance(value: f64) -> String {
    if !value.is_finite() {
        return "0.001".to_string();
    }
    let mut text = format!("{value:.6}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

/// Short human-readable summary of the calculation settings for tooltips.
pub fn settings_summary(settings: &CalculationSettings) -> String {
    format!(
        "ORIGIN={} · TOL={} · CTOL={} · seed={} · auto={}",
        settings.origin,
        format_tolerance(settings.tol),
        format_tolerance(settings.ctol),
        settings.random_seed,
        if settings.auto_recalculate {
            "on"
        } else {
            "off"
        }
    )
}

/// Human-readable label for an `ORIGIN` value.
pub fn origin_label(origin: i32) -> String {
    format!("ORIGIN {origin}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{BinOp, Expr, Statement};
    use mathcrab_document::{Position, RegionKind, Worksheet};

    #[test]
    fn unit_systems_round_trip_and_respect_legacy_settings() {
        let mut ws = Worksheet::new("units");
        assert_eq!(
            UnitSystemSetting::from_worksheet(&ws),
            UnitSystemSetting::Si
        );
        for setting in [
            UnitSystemSetting::Us,
            UnitSystemSetting::Cgs,
            UnitSystemSetting::None,
            UnitSystemSetting::Custom,
            UnitSystemSetting::Si,
        ] {
            assert!(setting.apply_to_worksheet(&mut ws));
            assert_eq!(UnitSystemSetting::from_worksheet(&ws), setting);
            assert!(!setting.apply_to_worksheet(&mut ws));
        }
        ws.settings.unit_system = UnitSystem::Us;
        ws.metadata.remove(CUSTOM_UNIT_SYSTEM_METADATA_KEY);
        assert_eq!(
            UnitSystemSetting::from_worksheet(&ws),
            UnitSystemSetting::Us
        );
        assert_eq!(
            UnitSystemSetting::parse("USCS"),
            Some(UnitSystemSetting::Us)
        );
        assert_eq!(UnitSystemSetting::parse("nope"), None);
    }

    #[test]
    fn uscs_and_cgs_convert_length_and_force_results() {
        let opts = FormatOptions::default();
        let length = Value::quantity(
            Number::real(1.0).unwrap(),
            Dimension::LENGTH,
            Some("m".into()),
        )
        .unwrap();
        assert_eq!(
            format_result_for_unit_system(&length, &opts, None, UnitSystemSetting::Si).unwrap(),
            "1 m"
        );
        let uscs =
            format_result_for_unit_system(&length, &opts, None, UnitSystemSetting::Us).unwrap();
        assert!(uscs.ends_with("ft"), "{uscs}");
        assert!(uscs.starts_with("3.28"), "{uscs}");
        let cgs =
            format_result_for_unit_system(&length, &opts, None, UnitSystemSetting::Cgs).unwrap();
        assert!(cgs.ends_with("cm"), "{cgs}");
        assert!(cgs.starts_with("100"), "{cgs}");

        let force_dim = Dimension([1, 1, -2, 0, 0, 0, 0]);
        let force = Value::quantity(Number::real(1000.0).unwrap(), force_dim, None).unwrap();
        let us_force =
            format_result_for_unit_system(&force, &opts, None, UnitSystemSetting::Us).unwrap();
        assert!(us_force.contains("lbf"), "{us_force}");
        let cgs_force =
            format_result_for_unit_system(&force, &opts, None, UnitSystemSetting::Cgs).unwrap();
        assert!(cgs_force.contains("dyn"), "{cgs_force}");
    }

    #[test]
    fn explicit_display_unit_overrides_unit_system_and_reports_errors() {
        let opts = FormatOptions::default();
        let length = Value::quantity(
            Number::real(2.0).unwrap(),
            Dimension::LENGTH,
            Some("m".into()),
        )
        .unwrap();
        let formatted =
            format_result_for_unit_system(&length, &opts, Some("cm"), UnitSystemSetting::Us)
                .unwrap();
        assert_eq!(formatted, "200 cm");
        assert!(
            format_result_for_unit_system(&length, &opts, Some("s"), UnitSystemSetting::Us)
                .is_err()
        );
    }

    #[test]
    fn environment_applies_origin_tolerances_and_seed() {
        let settings = CalculationSettings {
            origin: 1,
            tol: 1e-4,
            ctol: 1e-5,
            random_seed: 42,
            ..CalculationSettings::default()
        };
        let env = environment_for_settings(&settings);
        assert_eq!(env.origin(), 1);
        assert!((env.tol() - 1e-4).abs() < 1e-12);
        assert!((env.ctol() - 1e-5).abs() < 1e-12);
        let seed = env.get("rand_seed").cloned().unwrap();
        assert_eq!(format_value(&seed, &FormatOptions::default()), "42");

        let zero_tol = CalculationSettings {
            tol: 0.0,
            ctol: 0.0,
            ..CalculationSettings::default()
        };
        let env = environment_for_settings(&zero_tol);
        assert!((env.tol() - mathcrab_core::DEFAULT_TOL).abs() < 1e-12);
        assert!((env.ctol() - mathcrab_core::DEFAULT_CTOL).abs() < 1e-12);
    }

    #[test]
    fn origin_changes_indexing_semantics() {
        let mut ws = Worksheet::new("origin");
        ws.add(
            Position { x: 10.0, y: 10.0 },
            RegionKind::Math(Statement::Define {
                name: "v".into(),
                expr: Expr::Vector(vec![Expr::Number(4.0), Expr::Number(5.0)]),
            }),
        );
        let mut env0 = environment_for_settings(&ws.calculation);
        for region in ws.evaluation_order() {
            if let RegionKind::Math(statement) = &region.kind {
                let _ = env0.exec(statement);
            }
        }
        assert_eq!(
            env0.eval(&Expr::Index {
                target: Box::new(Expr::Ident("v".into())),
                indices: vec![Expr::Number(0.0)],
            })
            .map(|v| format_value(&v, &FormatOptions::default()))
            .unwrap(),
            "4"
        );
        ws.calculation.origin = 1;
        let mut env1 = environment_for_settings(&ws.calculation);
        for region in ws.evaluation_order() {
            if let RegionKind::Math(statement) = &region.kind {
                let _ = env1.exec(statement);
            }
        }
        assert_eq!(
            env1.eval(&Expr::Index {
                target: Box::new(Expr::Ident("v".into())),
                indices: vec![Expr::Number(1.0)],
            })
            .map(|v| format_value(&v, &FormatOptions::default()))
            .unwrap(),
            "4"
        );
        assert!(
            env1.eval(&Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            })
            .is_ok()
        );
    }

    #[test]
    fn tolerances_parse_clamp_and_format() {
        assert_eq!(parse_tolerance(" 0.001 "), Some(0.001));
        assert_eq!(parse_tolerance("-1"), Some(0.0));
        assert_eq!(parse_tolerance("5"), Some(1.0));
        assert_eq!(parse_tolerance("NaN"), None);
        assert_eq!(parse_tolerance("abc"), None);
        assert_eq!(format_tolerance(0.001), "0.001");
        assert_eq!(format_tolerance(1.0), "1");
        assert_eq!(clamp_tolerance_ui(f64::NAN), mathcrab_document::DEFAULT_TOL);
        let summary = settings_summary(&CalculationSettings::default());
        assert!(summary.contains("ORIGIN=0"));
        assert!(summary.contains("auto=on"));
    }
}
