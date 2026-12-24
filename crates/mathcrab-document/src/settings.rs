//! Worksheet calculation options and result-formatting schema.
//!
//! Defaults, enum names, and validation bounds mirror Mathcad Prime 12:
//!
//! - Calculation defaults come from `calculation10` (`array-origin=0`,
//!   `convergence-tolerance=0.001`, `constraint-tolerance=0.001`,
//!   `random-seed=1`, `automatic-recalculation=true`,
//!   `matrix-strict-singularity-check=false`, `exact-boolean=true`,
//!   `units-in-symbolics=false`, `constants-in-symbolics=false`,
//!   `zero-over-zero=error`).
//! - Result-format defaults come from `NumberFormat`,
//!   `resultFormatType`, `matrixFormatType`, and `resultFormatTypeUnit`
//!   (`precision=3`, `show-trailing-zeros=false`, `use-e-notation=false`,
//!   `use-mixed-numbers=false`, `radix=dec`, `imaginary-value=i`,
//!   `exponential-threshold=3`, `zero-threshold=15`,
//!   `complex-threshold=10`, matrix viewport size `1x1` at offset `0,0`,
//!   `expand-nested-arrays=false`, `show-indices=false`,
//!   `format-units=true`, `simplify-units=true`,
//!   `fractional-unit-exponent=false`).
//!
//! Every public type implements [`Default`] with those values and exposes
//! strict [`validate`](CalculationSettings::validate) methods plus
//! [`clamped`](CalculationSettings::clamped) helpers for untrusted input.

use std::fmt;
use std::str::FromStr;

use mathcrab_core::{Environment, Number, Value};

/// Default worksheet array origin (`ORIGIN`).
pub const DEFAULT_ORIGIN: i32 = 0;
/// Default convergence tolerance (`TOL`).
pub const DEFAULT_TOL: f64 = 1e-3;
/// Default constraint tolerance (`CTOL`).
pub const DEFAULT_CTOL: f64 = 1e-3;
/// Default random-number seed (`random-seed`).
pub const DEFAULT_RANDOM_SEED: u64 = 1;
/// Minimum allowed `TOL`/`CTOL` value.
pub const MIN_TOLERANCE: f64 = 0.0;
/// Maximum allowed `TOL`/`CTOL` value.
pub const MAX_TOLERANCE: f64 = 1.0;
/// Default number of decimal places for result formatting.
pub const DEFAULT_PRECISION: u8 = 3;
/// Minimum allowed result-format precision.
pub const MIN_PRECISION: u8 = 0;
/// Maximum allowed result-format precision.
pub const MAX_PRECISION: u8 = 15;
/// Default `General` exponential threshold.
pub const DEFAULT_EXPONENTIAL_THRESHOLD: u8 = 3;
/// Minimum allowed exponential threshold.
pub const MIN_EXPONENTIAL_THRESHOLD: u8 = 0;
/// Maximum allowed exponential threshold.
pub const MAX_EXPONENTIAL_THRESHOLD: u8 = 15;
/// Default zero threshold.
pub const DEFAULT_ZERO_THRESHOLD: u16 = 15;
/// Default complex threshold.
pub const DEFAULT_COMPLEX_THRESHOLD: u16 = 10;
/// Minimum allowed zero/complex threshold.
pub const MIN_THRESHOLD: u16 = 0;
/// Maximum allowed zero/complex threshold.
pub const MAX_THRESHOLD: u16 = 307;

/// Error returned when a settings value violates a Prime 12 constraint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsError {
    /// Dotted path of the invalid field relative to the settings object.
    pub field: String,
    /// Human-readable description of the violated constraint.
    pub message: String,
}

impl SettingsError {
    fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid setting {}: {}", self.field, self.message)
    }
}

impl std::error::Error for SettingsError {}

/// Policy for evaluating `0/0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ZeroOverZeroPolicy {
    /// `0/0` returns an evaluation error (Prime default).
    #[default]
    Error,
    /// `0/0` evaluates to zero.
    Zero,
}

impl ZeroOverZeroPolicy {
    /// Return the canonical `.mcrab` token for this policy.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Zero => "zero",
        }
    }
}

impl FromStr for ZeroOverZeroPolicy {
    type Err = SettingsError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "error" => Ok(Self::Error),
            "zero" | "0" => Ok(Self::Zero),
            other => Err(SettingsError::new(
                "zero_over_zero",
                format!("unknown zero-over-zero policy {other:?}"),
            )),
        }
    }
}

/// Worksheet calculation options persisted with the document.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalculationSettings {
    /// Built-in array origin (`ORIGIN`), default `0`.
    pub origin: i32,
    /// Built-in convergence tolerance (`TOL`), in `0..=1`, default `1e-3`.
    pub tol: f64,
    /// Built-in constraint tolerance (`CTOL`), in `0..=1`, default `1e-3`.
    pub ctol: f64,
    /// Seed for random-number functions, default `1`.
    pub random_seed: u64,
    /// Whether visible results recalculate automatically, default `true`.
    pub auto_recalculate: bool,
    /// Whether matrix powers perform a strict singularity check, default `false`.
    pub strict_singularity_check: bool,
    /// Whether comparisons and truncation take numbers exactly, default `true`.
    /// When off, numbers that differ only by rounding count as equal.
    pub exact_boolean: bool,
    /// Whether the first character of a text is at `ORIGIN` instead of `0`,
    /// default `false`.
    pub strings_use_origin: bool,
    /// Whether symbolic expressions bind unit definitions, default `false`.
    pub units_in_symbolics: bool,
    /// Whether symbolic expressions bind constant definitions, default `false`.
    pub constants_in_symbolics: bool,
    /// Whether `0/0` produces an error or zero, default [`ZeroOverZeroPolicy::Error`].
    pub zero_over_zero: ZeroOverZeroPolicy,
}

impl Default for CalculationSettings {
    fn default() -> Self {
        Self {
            origin: DEFAULT_ORIGIN,
            tol: DEFAULT_TOL,
            ctol: DEFAULT_CTOL,
            random_seed: DEFAULT_RANDOM_SEED,
            auto_recalculate: true,
            strict_singularity_check: false,
            exact_boolean: true,
            strings_use_origin: false,
            units_in_symbolics: false,
            constants_in_symbolics: false,
            zero_over_zero: ZeroOverZeroPolicy::Error,
        }
    }
}

impl CalculationSettings {
    /// Validate all bounds, returning the first offending field.
    pub fn validate(&self) -> Result<(), SettingsError> {
        validate_tolerance("tol", self.tol)?;
        validate_tolerance("ctol", self.ctol)?;
        Ok(())
    }

    /// Return a copy with out-of-range values clamped into valid bounds.
    ///
    /// Non-finite tolerances fall back to the Prime defaults; finite
    /// tolerances are clamped to [`MIN_TOLERANCE`]`..=`[`MAX_TOLERANCE`].
    pub fn clamped(mut self) -> Self {
        self.tol = clamp_tolerance(self.tol, DEFAULT_TOL);
        self.ctol = clamp_tolerance(self.ctol, DEFAULT_CTOL);
        self
    }
}

fn validate_tolerance(field: &str, value: f64) -> Result<(), SettingsError> {
    if !value.is_finite() {
        return Err(SettingsError::new(field, "expected a finite number"));
    }
    if !(MIN_TOLERANCE..=MAX_TOLERANCE).contains(&value) {
        return Err(SettingsError::new(
            field,
            format!("value {value} is outside {MIN_TOLERANCE}..={MAX_TOLERANCE}"),
        ));
    }
    Ok(())
}

fn clamp_tolerance(value: f64, default: f64) -> f64 {
    if !value.is_finite() {
        default
    } else {
        value.clamp(MIN_TOLERANCE, MAX_TOLERANCE)
    }
}

/// Number display style for a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NumberStyle {
    /// Automatic general formatting (Prime default).
    #[default]
    General,
    /// Fixed decimal formatting.
    Decimal,
    /// Scientific notation (`m × 10ⁿ` or `E` notation).
    Scientific,
    /// Engineering notation (powers of ten in multiples of three).
    Engineering,
    /// Rational fraction display; mixed fractions are controlled by
    /// [`ResultFormat::use_mixed_numbers`].
    Fraction,
    /// Percentage display.
    Percent,
}

impl NumberStyle {
    /// Return the canonical `.mcrab` token for this style.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Decimal => "decimal",
            Self::Scientific => "scientific",
            Self::Engineering => "engineering",
            Self::Fraction => "fraction",
            Self::Percent => "percent",
        }
    }
}

impl FromStr for NumberStyle {
    type Err = SettingsError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "general" => Ok(Self::General),
            "decimal" => Ok(Self::Decimal),
            "scientific" => Ok(Self::Scientific),
            "engineering" => Ok(Self::Engineering),
            "fraction" => Ok(Self::Fraction),
            "percent" => Ok(Self::Percent),
            other => Err(SettingsError::new(
                "number_style",
                format!("unknown number style {other:?}"),
            )),
        }
    }
}

/// Integer radix used to display numeric results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Radix {
    /// Base 10 (Prime default).
    #[default]
    Decimal,
    /// Base 2.
    Binary,
    /// Base 8.
    Octal,
    /// Base 16.
    Hexadecimal,
}

impl Radix {
    /// Return the numeric base represented by this radix.
    pub const fn base(self) -> u32 {
        match self {
            Self::Decimal => 10,
            Self::Binary => 2,
            Self::Octal => 8,
            Self::Hexadecimal => 16,
        }
    }

    /// Prefix for literal notation (`0b`, `0o`, `0x`), or `""` for decimal.
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Decimal => "",
            Self::Binary => "0b",
            Self::Octal => "0o",
            Self::Hexadecimal => "0x",
        }
    }

    /// Suffix form accepted by Prime's Bin/Oct/Hex mode (`b`, `o`, `h`),
    /// or `""` for decimal.
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Decimal => "",
            Self::Binary => "b",
            Self::Octal => "o",
            Self::Hexadecimal => "h",
        }
    }

    /// Return the canonical Prime `radixType` token (`dec`/`bin`/`oct`/`hex`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Decimal => "dec",
            Self::Binary => "bin",
            Self::Octal => "oct",
            Self::Hexadecimal => "hex",
        }
    }
}

impl FromStr for Radix {
    type Err = SettingsError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "dec" | "decimal" => Ok(Self::Decimal),
            "bin" | "binary" => Ok(Self::Binary),
            "oct" | "octal" => Ok(Self::Octal),
            "hex" | "hexadecimal" => Ok(Self::Hexadecimal),
            other => Err(SettingsError::new(
                "radix",
                format!("unknown radix {other:?}"),
            )),
        }
    }
}

/// Display form for complex results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ComplexDisplay {
    /// Cartesian `a + b i` (Prime default).
    #[default]
    CartesianI,
    /// Cartesian `a + b j`.
    CartesianJ,
    /// Polar form with the angle in radians.
    PolarRadians,
    /// Polar form with the angle as a multiple of π.
    PolarPiRadians,
    /// Polar form with the angle in degrees.
    PolarDegrees,
}

impl ComplexDisplay {
    /// Return the canonical Prime `imaginary-value` token.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CartesianI => "i",
            Self::CartesianJ => "j",
            Self::PolarRadians => "polarRadians",
            Self::PolarPiRadians => "polarPiRadians",
            Self::PolarDegrees => "polarDegrees",
        }
    }
}

impl FromStr for ComplexDisplay {
    type Err = SettingsError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "i" => Ok(Self::CartesianI),
            "j" => Ok(Self::CartesianJ),
            "polarRadians" => Ok(Self::PolarRadians),
            "polarPiRadians" => Ok(Self::PolarPiRadians),
            "polarDegrees" => Ok(Self::PolarDegrees),
            other => Err(SettingsError::new(
                "complex_display",
                format!("unknown complex display {other:?}"),
            )),
        }
    }
}

/// Zero-based `(row, column)` matrix viewport coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TableCoordinate {
    /// Row index (zero-based).
    pub row: usize,
    /// Column index (zero-based).
    pub column: usize,
}

impl TableCoordinate {
    /// Construct a zero-based matrix coordinate.
    pub const fn new(row: usize, column: usize) -> Self {
        Self { row, column }
    }
}

/// Matrix viewport dimensions in rows and columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableSize {
    /// Visible rows; must be at least 1.
    pub rows: usize,
    /// Visible columns; must be at least 1.
    pub columns: usize,
}

impl TableSize {
    /// Construct a viewport size, clamping each dimension to at least 1
    /// (matching Prime's `MatrixFormat.Size` setter).
    pub const fn new(rows: usize, columns: usize) -> Self {
        Self {
            rows: if rows == 0 { 1 } else { rows },
            columns: if columns == 0 { 1 } else { columns },
        }
    }

    /// True when both dimensions are at least 1.
    pub const fn is_valid(self) -> bool {
        self.rows >= 1 && self.columns >= 1
    }
}

impl Default for TableSize {
    fn default() -> Self {
        // Prime's `MatrixFormat` constructor uses `new TableSize(1, 1)`.
        Self {
            rows: 1,
            columns: 1,
        }
    }
}

/// Matrix display options for result formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MatrixFormat {
    /// Expand nested matrices instead of collapsing them (schema attribute
    /// `expand-nested-arrays`, default `false`).
    pub expand_nested_arrays: bool,
    /// Always show row and column indices (default `false`).
    pub show_indices: bool,
    /// Top-left viewport coordinate (default `0,0`).
    pub offset: TableCoordinate,
    /// Viewport dimensions (default `1x1`).
    pub size: TableSize,
}

impl MatrixFormat {
    /// Validate the matrix viewport size.
    pub fn validate(&self) -> Result<(), SettingsError> {
        self.validate_at("")
    }

    fn validate_at(&self, prefix: &str) -> Result<(), SettingsError> {
        let join = |field: &str| {
            if prefix.is_empty() {
                field.to_string()
            } else {
                format!("{prefix}.{field}")
            }
        };
        if self.size.rows == 0 {
            return Err(SettingsError::new(
                join("size.rows"),
                "matrix viewport rows must be at least 1",
            ));
        }
        if self.size.columns == 0 {
            return Err(SettingsError::new(
                join("size.columns"),
                "matrix viewport columns must be at least 1",
            ));
        }
        Ok(())
    }

    /// Return a copy with viewport dimensions clamped to at least 1.
    pub fn clamped(mut self) -> Self {
        self.size = TableSize::new(self.size.rows, self.size.columns);
        self
    }
}

/// Partial matrix-format override attached to a single region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MatrixFormatOverride {
    /// Override for [`MatrixFormat::expand_nested_arrays`].
    pub expand_nested_arrays: Option<bool>,
    /// Override for [`MatrixFormat::show_indices`].
    pub show_indices: Option<bool>,
    /// Override for [`MatrixFormat::offset`].
    pub offset: Option<TableCoordinate>,
    /// Override for [`MatrixFormat::size`].
    pub size: Option<TableSize>,
}

impl MatrixFormatOverride {
    /// True when no matrix field is overridden.
    pub const fn is_empty(&self) -> bool {
        self.expand_nested_arrays.is_none()
            && self.show_indices.is_none()
            && self.offset.is_none()
            && self.size.is_none()
    }

    /// Validate overridden matrix fields.
    pub fn validate(&self) -> Result<(), SettingsError> {
        self.validate_at("")
    }

    fn validate_at(&self, prefix: &str) -> Result<(), SettingsError> {
        if let Some(size) = self.size
            && !size.is_valid()
        {
            let field = if size.rows == 0 {
                "size.rows"
            } else {
                "size.columns"
            };
            let field = if prefix.is_empty() {
                field.to_string()
            } else {
                format!("{prefix}.{field}")
            };
            return Err(SettingsError::new(
                field,
                "matrix viewport dimensions must be at least 1",
            ));
        }
        Ok(())
    }

    /// Return a copy with overridden viewport dimensions clamped to at least 1.
    pub fn clamped(mut self) -> Self {
        self.size = self
            .size
            .map(|size| TableSize::new(size.rows, size.columns));
        self
    }

    /// Apply this override on top of a concrete matrix format.
    pub fn apply_to(&self, base: &MatrixFormat) -> MatrixFormat {
        let mut out = *base;
        if let Some(value) = self.expand_nested_arrays {
            out.expand_nested_arrays = value;
        }
        if let Some(value) = self.show_indices {
            out.show_indices = value;
        }
        if let Some(value) = self.offset {
            out.offset = value;
        }
        if let Some(value) = self.size {
            out.size = value;
        }
        out
    }
}

/// Unit display options for result formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitFormat {
    /// Display units alongside values (`format-units`, default `true`).
    pub format_units: bool,
    /// Simplify derived units (`simplify-units`, default `true`).
    pub simplify_units: bool,
    /// Display fractional unit exponents (`fractional-unit-exponent`,
    /// default `false`).
    pub fractional_unit_exponent: bool,
}

impl Default for UnitFormat {
    fn default() -> Self {
        Self {
            format_units: true,
            simplify_units: true,
            fractional_unit_exponent: false,
        }
    }
}

/// Partial unit-format override attached to a single region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UnitFormatOverride {
    /// Override for [`UnitFormat::format_units`].
    pub format_units: Option<bool>,
    /// Override for [`UnitFormat::simplify_units`].
    pub simplify_units: Option<bool>,
    /// Override for [`UnitFormat::fractional_unit_exponent`].
    pub fractional_unit_exponent: Option<bool>,
}

impl UnitFormatOverride {
    /// True when no unit-format field is overridden.
    pub const fn is_empty(&self) -> bool {
        self.format_units.is_none()
            && self.simplify_units.is_none()
            && self.fractional_unit_exponent.is_none()
    }

    /// Apply this override on top of concrete unit formatting.
    pub fn apply_to(&self, base: &UnitFormat) -> UnitFormat {
        let mut out = *base;
        if let Some(value) = self.format_units {
            out.format_units = value;
        }
        if let Some(value) = self.simplify_units {
            out.simplify_units = value;
        }
        if let Some(value) = self.fractional_unit_exponent {
            out.fractional_unit_exponent = value;
        }
        out
    }
}

/// Worksheet-wide default result formatting schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultFormat {
    /// Number display style, default [`NumberStyle::General`].
    pub number_style: NumberStyle,
    /// Decimal places (`0..=15`), default `3`.
    pub precision: u8,
    /// Show trailing zeros after the decimal point, default `false`.
    pub show_trailing_zeros: bool,
    /// Use `E` notation instead of `× 10ⁿ`, default `false`.
    pub use_e_notation: bool,
    /// Use mixed numbers for [`NumberStyle::Fraction`], default `false`.
    pub use_mixed_numbers: bool,
    /// Display radix, default [`Radix::Decimal`].
    pub radix: Radix,
    /// Complex-result display style, default [`ComplexDisplay::CartesianI`].
    pub complex_display: ComplexDisplay,
    /// General-format exponential threshold (`0..=15`), default `3`.
    pub exponential_threshold: u8,
    /// Values with magnitude below `10^-zero_threshold` display as zero
    /// (`0..=307`), default `15`.
    pub zero_threshold: u16,
    /// Complex parts smaller than this ratio display as zero (`0..=307`),
    /// default `10`.
    pub complex_threshold: u16,
    /// Matrix display/viewport settings.
    pub matrix: MatrixFormat,
    /// Unit display settings.
    pub unit: UnitFormat,
}

impl Default for ResultFormat {
    fn default() -> Self {
        Self {
            number_style: NumberStyle::General,
            precision: DEFAULT_PRECISION,
            show_trailing_zeros: false,
            use_e_notation: false,
            use_mixed_numbers: false,
            radix: Radix::Decimal,
            complex_display: ComplexDisplay::CartesianI,
            exponential_threshold: DEFAULT_EXPONENTIAL_THRESHOLD,
            zero_threshold: DEFAULT_ZERO_THRESHOLD,
            complex_threshold: DEFAULT_COMPLEX_THRESHOLD,
            matrix: MatrixFormat::default(),
            unit: UnitFormat::default(),
        }
    }
}

impl ResultFormat {
    /// Format of worksheets that don't come from Mathcad: like the default,
    /// but arrays inside arrays are shown in full.
    pub fn for_new_worksheets() -> Self {
        Self {
            matrix: MatrixFormat {
                expand_nested_arrays: true,
                ..MatrixFormat::default()
            },
            ..Self::default()
        }
    }

    /// Validate precision, thresholds, and matrix viewport bounds.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if !(MIN_PRECISION..=MAX_PRECISION).contains(&self.precision) {
            return Err(SettingsError::new(
                "precision",
                format!(
                    "precision {} is outside {MIN_PRECISION}..={MAX_PRECISION}",
                    self.precision
                ),
            ));
        }
        if !(MIN_EXPONENTIAL_THRESHOLD..=MAX_EXPONENTIAL_THRESHOLD)
            .contains(&self.exponential_threshold)
        {
            return Err(SettingsError::new(
                "exponential_threshold",
                format!(
                    "exponential threshold {} is outside \
                     {MIN_EXPONENTIAL_THRESHOLD}..={MAX_EXPONENTIAL_THRESHOLD}",
                    self.exponential_threshold
                ),
            ));
        }
        validate_threshold("zero_threshold", self.zero_threshold)?;
        validate_threshold("complex_threshold", self.complex_threshold)?;
        self.matrix.validate_at("matrix")?;
        Ok(())
    }

    /// Return a copy with numeric bounds and viewport size clamped.
    pub fn clamped(mut self) -> Self {
        self.precision = self.precision.clamp(MIN_PRECISION, MAX_PRECISION);
        self.exponential_threshold = self
            .exponential_threshold
            .clamp(MIN_EXPONENTIAL_THRESHOLD, MAX_EXPONENTIAL_THRESHOLD);
        self.zero_threshold = self.zero_threshold.clamp(MIN_THRESHOLD, MAX_THRESHOLD);
        self.complex_threshold = self.complex_threshold.clamp(MIN_THRESHOLD, MAX_THRESHOLD);
        self.matrix = self.matrix.clamped();
        self
    }

    /// Apply a per-region override, leaving unspecified fields unchanged.
    pub fn apply_override(&self, override_format: &ResultFormatOverride) -> Self {
        let mut out = *self;
        if let Some(value) = override_format.number_style {
            out.number_style = value;
        }
        if let Some(value) = override_format.precision {
            out.precision = value;
        }
        if let Some(value) = override_format.show_trailing_zeros {
            out.show_trailing_zeros = value;
        }
        if let Some(value) = override_format.use_e_notation {
            out.use_e_notation = value;
        }
        if let Some(value) = override_format.use_mixed_numbers {
            out.use_mixed_numbers = value;
        }
        if let Some(value) = override_format.radix {
            out.radix = value;
        }
        if let Some(value) = override_format.complex_display {
            out.complex_display = value;
        }
        if let Some(value) = override_format.exponential_threshold {
            out.exponential_threshold = value;
        }
        if let Some(value) = override_format.zero_threshold {
            out.zero_threshold = value;
        }
        if let Some(value) = override_format.complex_threshold {
            out.complex_threshold = value;
        }
        if let Some(matrix) = &override_format.matrix {
            out.matrix = matrix.apply_to(&out.matrix);
        }
        if let Some(unit) = &override_format.unit {
            out.unit = unit.apply_to(&out.unit);
        }
        out
    }
}

fn validate_threshold(field: &str, value: u16) -> Result<(), SettingsError> {
    if !(MIN_THRESHOLD..=MAX_THRESHOLD).contains(&value) {
        return Err(SettingsError::new(
            field,
            format!("threshold {value} is outside {MIN_THRESHOLD}..={MAX_THRESHOLD}"),
        ));
    }
    Ok(())
}

/// Per-region result-format override; every field is optional.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResultFormatOverride {
    /// Override for [`ResultFormat::number_style`].
    pub number_style: Option<NumberStyle>,
    /// Override for [`ResultFormat::precision`].
    pub precision: Option<u8>,
    /// Override for [`ResultFormat::show_trailing_zeros`].
    pub show_trailing_zeros: Option<bool>,
    /// Override for [`ResultFormat::use_e_notation`].
    pub use_e_notation: Option<bool>,
    /// Override for [`ResultFormat::use_mixed_numbers`].
    pub use_mixed_numbers: Option<bool>,
    /// Override for [`ResultFormat::radix`].
    pub radix: Option<Radix>,
    /// Override for [`ResultFormat::complex_display`].
    pub complex_display: Option<ComplexDisplay>,
    /// Override for [`ResultFormat::exponential_threshold`].
    pub exponential_threshold: Option<u8>,
    /// Override for [`ResultFormat::zero_threshold`].
    pub zero_threshold: Option<u16>,
    /// Override for [`ResultFormat::complex_threshold`].
    pub complex_threshold: Option<u16>,
    /// Partial matrix-format override.
    pub matrix: Option<MatrixFormatOverride>,
    /// Partial unit-format override.
    pub unit: Option<UnitFormatOverride>,
}

impl ResultFormatOverride {
    /// True when no field at all is overridden.
    pub fn is_empty(&self) -> bool {
        self.number_style.is_none()
            && self.precision.is_none()
            && self.show_trailing_zeros.is_none()
            && self.use_e_notation.is_none()
            && self.use_mixed_numbers.is_none()
            && self.radix.is_none()
            && self.complex_display.is_none()
            && self.exponential_threshold.is_none()
            && self.zero_threshold.is_none()
            && self.complex_threshold.is_none()
            && self
                .matrix
                .as_ref()
                .is_none_or(MatrixFormatOverride::is_empty)
            && self.unit.as_ref().is_none_or(UnitFormatOverride::is_empty)
    }

    /// Validate any overridden bounds.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if let Some(precision) = self.precision
            && !(MIN_PRECISION..=MAX_PRECISION).contains(&precision)
        {
            return Err(SettingsError::new(
                "precision",
                format!("precision {precision} is outside {MIN_PRECISION}..={MAX_PRECISION}"),
            ));
        }
        if let Some(threshold) = self.exponential_threshold
            && !(MIN_EXPONENTIAL_THRESHOLD..=MAX_EXPONENTIAL_THRESHOLD).contains(&threshold)
        {
            return Err(SettingsError::new(
                "exponential_threshold",
                format!(
                    "exponential threshold {threshold} is outside \
                     {MIN_EXPONENTIAL_THRESHOLD}..={MAX_EXPONENTIAL_THRESHOLD}"
                ),
            ));
        }
        if let Some(value) = self.zero_threshold {
            validate_threshold("zero_threshold", value)?;
        }
        if let Some(value) = self.complex_threshold {
            validate_threshold("complex_threshold", value)?;
        }
        if let Some(matrix) = &self.matrix {
            matrix.validate_at("matrix")?;
        }
        Ok(())
    }

    /// Return a copy with overridden numeric bounds clamped.
    pub fn clamped(mut self) -> Self {
        self.precision = self
            .precision
            .map(|value| value.clamp(MIN_PRECISION, MAX_PRECISION));
        self.exponential_threshold = self
            .exponential_threshold
            .map(|value| value.clamp(MIN_EXPONENTIAL_THRESHOLD, MAX_EXPONENTIAL_THRESHOLD));
        self.zero_threshold = self
            .zero_threshold
            .map(|value| value.clamp(MIN_THRESHOLD, MAX_THRESHOLD));
        self.complex_threshold = self
            .complex_threshold
            .map(|value| value.clamp(MIN_THRESHOLD, MAX_THRESHOLD));
        self.matrix = self.matrix.map(MatrixFormatOverride::clamped);
        self
    }

    /// Apply this override to a baseline format.
    pub fn apply_to(&self, base: &ResultFormat) -> ResultFormat {
        base.apply_override(self)
    }
}

/// Build a fresh evaluation [`Environment`] configured from worksheet
/// calculation settings.
///
/// Applies the options that change results, `ORIGIN`, `TOL`, and `CTOL` (`Environment::set_tol` requires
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
    env.set_rules(mathcrab_core::CalculationRules {
        exact_comparisons: settings.exact_boolean,
        strings_from_origin: settings.strings_use_origin,
        strict_singularity: settings.strict_singularity_check,
        zero_over_zero_is_zero: settings.zero_over_zero == ZeroOverZeroPolicy::Zero,
    });
    env.define(
        "rand_seed",
        Value::Number(Number::Real(settings.random_seed as f64)),
    );
    env
}
