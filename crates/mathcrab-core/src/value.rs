//! Runtime value model, constructors, and plain-text formatting.
//!
//! [`Value`] is the single result type for Mathcrab evaluation. Numeric
//! scalars are [`Number`] (real or complex), dimensioned magnitudes are
//! [`QuantityValue`], and the remaining variants cover booleans, strings,
//! arrays, ranges, functions, and worksheet sentinels.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use mathcrab_units::{
    Dimension, Quantity, UnitError, UnitScale, canonical_si_unit_for_dimension, is_affine_symbol,
    lookup_unit_text,
};

use crate::ast::Expr;
pub use crate::error::{EvalError, ValueError};
use crate::numeric::is_integer;
pub use crate::numeric::{Complex, Number};

/// Maximum number of elements a range may materialise.
pub const MAX_RANGE_LEN: usize = 1_000_000;

/// Maximum user-function call depth allowed by the evaluator.
pub const MAX_CALL_DEPTH: usize = 256;

/// Discriminant of [`Value`] used in diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValueKind {
    /// Dimensionless scalar number.
    Number,
    /// Dimensioned scalar quantity.
    Quantity,
    /// Boolean value.
    Bool,
    /// Text string.
    String,
    /// One-dimensional vector.
    Vector,
    /// Two-dimensional matrix.
    Matrix,
    /// Lazy range descriptor.
    Range,
    /// Callable function value.
    Function,
    /// Inert worksheet error sentinel.
    Error,
    /// Missing or unset worksheet value.
    Undefined,
}

impl fmt::Display for ValueKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Number => "number",
            Self::Quantity => "quantity",
            Self::Bool => "boolean",
            Self::String => "string",
            Self::Vector => "vector",
            Self::Matrix => "matrix",
            Self::Range => "range",
            Self::Function => "function",
            Self::Error => "error",
            Self::Undefined => "undefined",
        })
    }
}

/// A canonical SI magnitude plus dimension and optional display unit.
///
/// Construct through [`QuantityValue::new`] to enforce the invariants:
/// `dim` is never dimensionless, `value` is finite, and `display` (when
/// present) resolves in `mathcrab-units` with matching dimension. An affine
/// display symbol tags the quantity as an absolute temperature point.
#[derive(Debug, Clone, PartialEq)]
pub struct QuantityValue {
    /// Canonical SI magnitude. Real or complex; never non-finite.
    pub value: Number,
    /// Physical dimension; never dimensionless.
    pub dim: Dimension,
    /// Optional display unit symbol validated against mathcrab-units.
    pub display: Option<String>,
}

impl QuantityValue {
    /// Validate and construct a dimensioned value.
    pub fn new(value: Number, dim: Dimension, display: Option<String>) -> Result<Self, ValueError> {
        let value = validate_number(value)?;
        if dim.is_dimensionless() {
            return Err(ValueError::InvalidArgument(
                "a quantity must have a physical dimension".into(),
            ));
        }
        if let Some(symbol) = &display {
            let (scale, unit_dim) = lookup_unit_text(symbol)
                .ok_or_else(|| ValueError::Unit(UnitError::UnknownUnit(symbol.clone())))?;
            if unit_dim != dim {
                return Err(ValueError::DimensionMismatch);
            }
            if scale.is_affine() {
                if dim != Dimension::TEMPERATURE {
                    return Err(ValueError::InvalidArgument(
                        "affine units are only defined for temperature".into(),
                    ));
                }
                match value {
                    Number::Real(x) if x < 0.0 => {
                        return Err(ValueError::TemperatureBelowAbsoluteZero);
                    }
                    Number::Real(_) => {}
                    Number::Complex(_) => {
                        return Err(ValueError::InvalidTemperatureOperation);
                    }
                }
            }
        }
        Ok(Self {
            value,
            dim,
            display,
        })
    }

    /// Build a quantity from parts that are already known to be valid: a
    /// checked number, a physical dimension and a matching linear unit.
    pub(crate) fn linear(value: Number, dim: Dimension, display: Option<String>) -> Self {
        debug_assert!(!dim.is_dimensionless());
        Self {
            value,
            dim,
            display,
        }
    }

    /// True when this quantity is tagged as an affine temperature point.
    pub fn is_point(&self) -> bool {
        self.display.as_deref().is_some_and(is_affine_symbol)
    }

    /// Convert to the legacy linear real [`Quantity`] type.
    ///
    /// Succeeds only for real, non-affine quantities.
    pub fn as_quantity(&self) -> Result<Quantity, ValueError> {
        if self.is_point() {
            return Err(ValueError::TypeMismatch {
                expected: "a real non-affine quantity",
                found: ValueKind::Quantity,
            });
        }
        match self.value {
            Number::Real(x) => Ok(Quantity::new(x, self.dim)),
            Number::Complex(_) => Err(ValueError::TypeMismatch {
                expected: "a real quantity",
                found: ValueKind::Quantity,
            }),
        }
    }
}

fn validate_number(number: Number) -> Result<Number, ValueError> {
    match number {
        Number::Real(x) => Number::real(x),
        Number::Complex(c) => Number::complex(c.re, c.im),
    }
}

/// Two-dimensional row-major matrix. Its elements are scalars, missing values
/// or other arrays.
#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    /// Number of rows; non-zero.
    pub rows: usize,
    /// Number of columns; non-zero.
    pub cols: usize,
    /// Row-major elements, length `rows * cols`.
    pub data: Vec<Value>,
}

impl Matrix {
    /// Validate the shape and the kinds of the elements.
    pub fn new(rows: usize, cols: usize, data: Vec<Value>) -> Result<Self, ValueError> {
        if rows == 0 || cols == 0 {
            return Err(ValueError::InvalidArgument(
                "matrix dimensions must be non-zero".into(),
            ));
        }
        if data.len() != rows.saturating_mul(cols) {
            return Err(ValueError::InvalidArgument(format!(
                "matrix data length {} does not match {}x{}",
                data.len(),
                rows,
                cols
            )));
        }
        if !data.iter().all(is_array_element) {
            return Err(ValueError::InvalidArgument(
                "matrix elements must be numbers, quantities, booleans, strings or arrays".into(),
            ));
        }
        Ok(Self { rows, cols, data })
    }
}

fn ident(expr: &Expr) -> Option<&String> {
    match expr {
        Expr::Ident(name) => Some(name),
        _ => None,
    }
}

/// Whether an array can hold `value`: a scalar, the missing value `NaN`, a
/// function or another array.
pub(crate) fn is_array_element(value: &Value) -> bool {
    match value {
        Value::Undefined | Value::Function(_) => true,
        Value::Vector(items) => items.iter().all(is_array_element),
        Value::Matrix(matrix) => {
            matrix.data.len() == matrix.rows * matrix.cols
                && matrix.data.iter().all(is_array_element)
        }
        scalar => is_scalar_element(scalar),
    }
}

pub(crate) fn is_scalar_element(value: &Value) -> bool {
    match value {
        Value::Number(number) => number_components_finite(*number),
        Value::Quantity(quantity) => {
            !quantity.dim.is_dimensionless() && number_components_finite(quantity.value)
        }
        Value::Bool(_) | Value::String(_) => true,
        _ => false,
    }
}

fn number_components_finite(number: Number) -> bool {
    number.re().is_finite() && number.im().is_finite()
}

/// Lazy inclusive range descriptor with shared dimension and display unit.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeValue {
    /// Real start value in canonical SI.
    pub start: f64,
    /// Non-zero real step in canonical SI.
    pub step: f64,
    /// Real end value in canonical SI.
    pub end: f64,
    /// Shared physical dimension.
    pub dim: Dimension,
    /// Optional display symbol shared by all elements.
    pub display: Option<String>,
}

impl RangeValue {
    /// Validate endpoints, step direction, display metadata, and length cap.
    pub fn new(
        start: f64,
        step: f64,
        end: f64,
        dim: Dimension,
        display: Option<String>,
    ) -> Result<Self, ValueError> {
        let start = finite_component(start)?;
        let step = finite_component(step)?;
        let end = finite_component(end)?;
        if step == 0.0 {
            return Err(ValueError::InvalidRange("step must be non-zero".into()));
        }
        if start != end && ((step > 0.0 && end < start) || (step < 0.0 && end > start)) {
            return Err(ValueError::InvalidRange(
                "step does not progress toward the end value".into(),
            ));
        }
        if let Some(symbol) = &display {
            let (scale, unit_dim) = lookup_unit_text(symbol)
                .ok_or_else(|| ValueError::Unit(UnitError::UnknownUnit(symbol.clone())))?;
            if unit_dim != dim {
                return Err(ValueError::DimensionMismatch);
            }
            if scale.is_affine() {
                return Err(ValueError::InvalidTemperatureOperation);
            }
        }
        let count = range_count(start, step, end)?;
        if count > MAX_RANGE_LEN {
            return Err(ValueError::RangeTooLong {
                limit: MAX_RANGE_LEN,
            });
        }
        Ok(Self {
            start,
            step,
            end,
            dim,
            display,
        })
    }

    /// Number of elements in this range.
    pub fn len(&self) -> usize {
        range_count(self.start, self.step, self.end).unwrap_or(1)
    }

    /// True when this range has no elements (currently never for valid ranges).
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The elements as plain numbers, when they are dimensionless and finite.
    pub(crate) fn real_elements(&self) -> Option<RealWalk> {
        if !self.dim.is_dimensionless() {
            return None;
        }
        let (start, step, end, len) = (self.start, self.step, self.end, self.len());
        let interpolated = range_uses_interpolation(start, step, end, len);
        // No element exceeds these magnitudes.
        let extremes = if interpolated {
            [start * len as f64, end * len as f64]
        } else {
            [start, start + len as f64 * step]
        };
        let finite = extremes.iter().all(|x| x.is_finite()) && (end - start).is_finite();
        finite.then_some(RealWalk {
            start,
            step,
            end,
            len: len as f64,
            position: 0.0,
            interpolated,
        })
    }

    /// Iterate over every element, as [`RangeValue::element`] yields them.
    pub(crate) fn elements(&self) -> impl Iterator<Item = Result<Value, ValueError>> + '_ {
        let len = self.len();
        let plain = self.dim.is_dimensionless();
        let interpolated = range_uses_interpolation(self.start, self.step, self.end, len);
        (0..len).map(move |index| {
            if plain && !interpolated {
                Number::real(self.start + index as f64 * self.step).map(Value::Number)
            } else {
                self.element(index)
            }
        })
    }

    /// Materialise a single element without allocating the whole range.
    pub fn element(&self, index: usize) -> Result<Value, ValueError> {
        let len = self.len();
        if index >= len {
            return Err(ValueError::IndexOutOfBounds {
                axis: "index",
                index,
                len,
            });
        }
        let raw = finite_component(range_element_raw(self, index, len))?;
        if self.dim.is_dimensionless() {
            Number::real(raw).map(Value::Number)
        } else {
            QuantityValue::new(Number::real(raw)?, self.dim, self.display.clone())
                .map(Value::Quantity)
        }
    }
}

/// Iterator over the elements of a dimensionless range.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RealWalk {
    start: f64,
    step: f64,
    end: f64,
    /// Number of elements and of those already visited. Both are far below
    /// the limit up to which an `f64` counts exactly.
    len: f64,
    position: f64,
    interpolated: bool,
}

impl RealWalk {
    /// Walk a valid range from its endpoints and step.
    pub(crate) fn new(start: f64, step: f64, end: f64) -> Option<Self> {
        RangeValue::new(start, step, end, Dimension::DIMENSIONLESS, None)
            .ok()?
            .real_elements()
    }

    /// Walk `len` integers from `start` on.
    pub(crate) fn integers(start: i64, len: usize) -> Self {
        Self {
            start: start as f64,
            step: 1.0,
            end: start as f64,
            len: len as f64,
            position: 0.0,
            interpolated: false,
        }
    }

    /// Number of elements still to come.
    #[inline]
    pub(crate) fn remaining(&self) -> usize {
        (self.len - self.position) as usize
    }
}

impl Iterator for RealWalk {
    type Item = f64;

    #[inline]
    fn next(&mut self) -> Option<f64> {
        let position = self.position;
        if position >= self.len {
            return None;
        }
        self.position = position + 1.0;
        let raw = if self.interpolated {
            let intervals = self.len - 1.0;
            (self.start * (intervals - position) + self.end * position) / intervals
        } else {
            self.start + position * self.step
        };
        // Adding zero turns a negative zero into the canonical one.
        Some(raw + 0.0)
    }
}

fn finite_component(value: f64) -> Result<f64, ValueError> {
    if value.is_finite() {
        Ok(if value == 0.0 { 0.0 } else { value })
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

/// True when this range uses Mathcad's `RngValInterpolate` endpoint-exact
/// interpolation instead of a direct `start + i * step` walk.
fn range_uses_interpolation(start: f64, step: f64, end: f64, len: usize) -> bool {
    if len <= 1 || is_integer(step) {
        return false;
    }
    let intervals = (len - 1) as f64;
    let direct_last = start + intervals * step;
    // Mathcad uses the signed span here, so descending ranges stay direct.
    (direct_last - end).abs() <= (end - start) * 5e-12
}

fn range_element_raw(range: &RangeValue, index: usize, len: usize) -> f64 {
    if range_uses_interpolation(range.start, range.step, range.end, len) {
        let intervals = (len - 1) as f64;
        let i = index as f64;
        (range.start * (intervals - i) + range.end * i) / intervals
    } else {
        range.start + index as f64 * range.step
    }
}

fn range_count(start: f64, step: f64, end: f64) -> Result<usize, ValueError> {
    let steps = (end - start) / step;
    if !steps.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    // Mathcad RngVal.IncrRange: int(1.00000000001 * (last - first) / incr).
    let num_f = 1.000_000_000_01 * steps;
    if num_f <= -1.0 {
        return Err(ValueError::InvalidRange(
            "range does not contain any elements".into(),
        ));
    }
    if num_f >= MAX_RANGE_LEN as f64 {
        return Err(ValueError::RangeTooLong {
            limit: MAX_RANGE_LEN,
        });
    }
    Ok(num_f as usize + 1)
}

/// Callback backing a function value whose body is evaluated by the host
/// instead of being interpreted from the math AST.
pub type NativeFunction = Arc<dyn Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync>;

/// Named or anonymous user function value with a lexical capture snapshot.
#[derive(Clone)]
pub struct FunctionValue {
    /// Optional function name.
    pub name: Option<String>,
    /// Parameter names in declaration order.
    pub params: Vec<String>,
    /// Shared expression body.
    pub body: Arc<Expr>,
    /// Immutable lexical snapshot captured at definition time.
    pub captured: Arc<HashMap<String, Value>>,
    native: Option<NativeFunction>,
}

impl std::fmt::Debug for FunctionValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FunctionValue")
            .field("name", &self.name)
            .field("params", &self.params)
            .field("body", &self.body)
            .field("captured", &self.captured)
            .field("native", &self.native.is_some())
            .finish()
    }
}

impl PartialEq for FunctionValue {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.params == other.params
            && self.body == other.body
            && self.captured == other.captured
            && match (&self.native, &other.native) {
                (None, None) => true,
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                _ => false,
            }
    }
}

impl FunctionValue {
    /// Construct a function value from its parts.
    pub fn new(
        name: Option<String>,
        params: Vec<String>,
        body: Arc<Expr>,
        captured: Arc<HashMap<String, Value>>,
    ) -> Self {
        Self {
            name,
            params,
            body,
            captured,
            native: None,
        }
    }

    /// Construct a function value whose calls are handled by the host.
    pub fn from_native<F>(name: Option<String>, params: Vec<String>, native: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, ValueError> + Send + Sync + 'static,
    {
        Self {
            name,
            params,
            body: Arc::new(Expr::Number(0.0)),
            captured: Arc::default(),
            native: Some(Arc::new(native)),
        }
    }

    /// Host callback when this function is not interpreted from its AST.
    pub(crate) fn native(&self) -> Option<&NativeFunction> {
        self.native.as_ref()
    }
}

/// Runtime value produced by Mathcrab expressions.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Dimensionless real or complex scalar.
    Number(Number),
    /// Dimensioned scalar quantity.
    Quantity(QuantityValue),
    /// Boolean value.
    Bool(bool),
    /// Text string.
    String(String),
    /// One-dimensional vector.
    Vector(Vec<Value>),
    /// Two-dimensional matrix.
    Matrix(Matrix),
    /// Lazy range descriptor.
    Range(RangeValue),
    /// Callable function value.
    Function(Arc<FunctionValue>),
    /// First-class inert error for worksheet/document results.
    Error(Box<ValueError>),
    /// Missing or empty worksheet value.
    Undefined,
}

impl Value {
    /// Construct a scalar result, collapsing dimensionless quantities to
    /// [`Value::Number`].
    pub fn quantity(
        value: Number,
        dim: Dimension,
        display: Option<String>,
    ) -> Result<Self, ValueError> {
        let value = validate_number(value)?;
        if dim.is_dimensionless() {
            return Ok(Self::Number(value));
        }
        QuantityValue::new(value, dim, display).map(Self::Quantity)
    }

    /// [`Value::quantity`] for a checked number and an optional linear unit
    /// taken from an operand of the same dimension.
    pub(crate) fn linear_quantity(value: Number, dim: Dimension, display: Option<String>) -> Self {
        if dim.is_dimensionless() {
            Self::Number(value)
        } else {
            Self::Quantity(QuantityValue::linear(value, dim, display))
        }
    }

    /// Construct a validated vector of scalar elements.
    pub fn vector(data: Vec<Value>) -> Result<Self, ValueError> {
        if !data.iter().all(is_array_element) {
            return Err(ValueError::InvalidArgument(
                "vector elements must be numbers, quantities, booleans, strings or arrays".into(),
            ));
        }
        Ok(Self::Vector(data))
    }

    /// Construct a validated matrix of scalar elements.
    pub fn matrix(rows: usize, cols: usize, data: Vec<Value>) -> Result<Self, ValueError> {
        Matrix::new(rows, cols, data).map(Self::Matrix)
    }

    /// Construct a validated range value.
    pub fn range(
        start: f64,
        step: f64,
        end: f64,
        dim: Dimension,
        display: Option<String>,
    ) -> Result<Self, ValueError> {
        RangeValue::new(start, step, end, dim, display).map(Self::Range)
    }

    /// Kind discriminant for diagnostics.
    pub fn kind(&self) -> ValueKind {
        match self {
            Self::Number(_) => ValueKind::Number,
            Self::Quantity(_) => ValueKind::Quantity,
            Self::Bool(_) => ValueKind::Bool,
            Self::String(_) => ValueKind::String,
            Self::Vector(_) => ValueKind::Vector,
            Self::Matrix(_) => ValueKind::Matrix,
            Self::Range(_) => ValueKind::Range,
            Self::Function(_) => ValueKind::Function,
            Self::Error(_) => ValueKind::Error,
            Self::Undefined => ValueKind::Undefined,
        }
    }

    /// Convert a real scalar/quantity to the legacy [`Quantity`] type.
    pub fn as_quantity(&self) -> Result<Quantity, ValueError> {
        match self {
            Self::Number(Number::Real(x)) => Ok(Quantity::scalar(*x)),
            Self::Quantity(q) => q.as_quantity(),
            Self::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
                expected: "a real scalar",
                found: ValueKind::Number,
            }),
            other => Err(ValueError::TypeMismatch {
                expected: "a real scalar or quantity",
                found: other.kind(),
            }),
        }
    }

    /// True when the value is the inert error sentinel.
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    /// True when the value is the inert undefined sentinel.
    pub fn is_undefined(&self) -> bool {
        matches!(self, Self::Undefined)
    }
}

impl From<Quantity> for Value {
    fn from(quantity: Quantity) -> Self {
        let number = match Number::real(quantity.value) {
            Ok(n) => n,
            Err(err) => return Self::Error(Box::new(err)),
        };
        if quantity.dim.is_dimensionless() {
            Self::Number(number)
        } else {
            Self::Quantity(QuantityValue {
                value: number,
                dim: quantity.dim,
                display: None,
            })
        }
    }
}

/// Complex presentation style for [`format_value`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ComplexForm {
    /// `a + bi` rectangular form (default).
    #[default]
    Rectangular,
    /// `r ∠ θ°` polar form (presentation only).
    Polar,
}

/// Presentation options for [`format_value`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions {
    /// Maximum significant decimal digits (default 12).
    pub significant_digits: u8,
    /// Fixed decimal places, or `None` for automatic trimming.
    pub fixed_decimals: Option<u8>,
    /// Force scientific notation on/off, or `None` for magnitude thresholds.
    pub scientific: Option<bool>,
    /// Append unit/dimension suffixes (default true).
    pub show_units: bool,
    /// Use each quantity's preferred display unit when available (default true).
    pub use_display_unit: bool,
    /// Rectangular or polar display for complex values.
    pub complex_form: ComplexForm,
    /// Simplify canonical SI base-unit dimensions to coherent derived SI
    /// symbols (e.g. `m·kg·s^-2` -> `N`) when no display unit is set (default false).
    pub simplify_units: bool,
    /// Render ASCII exponent sequences in unit suffixes (e.g. `^-2`, `^2`)
    /// using Unicode superscript characters (`⁻²`, `²`) (default false).
    pub unicode_exponents: bool,
    /// Format numbers in engineering notation with base-10 exponents rounded
    /// down to a multiple of 3 (e.g. `12345` -> `12.35e3`, `0.00456` ->
    /// `4.56e-3`) (default false).
    pub engineering: bool,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            significant_digits: 12,
            fixed_decimals: None,
            scientific: None,
            show_units: true,
            use_display_unit: true,
            complex_form: ComplexForm::Rectangular,
            simplify_units: false,
            unicode_exponents: false,
            engineering: false,
        }
    }
}

/// Format a value for plain-text display according to `opts`.
///
/// Formatting is presentation-only; stored values are never rounded.
pub fn format_value(value: &Value, opts: &FormatOptions) -> String {
    match value {
        Value::Number(n) => format_number(*n, opts),
        Value::Quantity(q) => format_quantity(q, opts),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::String(s) => format_string(s),
        Value::Vector(items) => {
            let parts: Vec<String> = items.iter().map(|v| format_value(v, opts)).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Matrix(matrix) => {
            let expected = matrix.rows.checked_mul(matrix.cols);
            if matrix.rows == 0 || matrix.cols == 0 || expected != Some(matrix.data.len()) {
                let parts: Vec<String> =
                    matrix.data.iter().map(|v| format_value(v, opts)).collect();
                return format!("[{}]", parts.join(", "));
            }
            let mut rows = Vec::with_capacity(matrix.rows);
            for r in 0..matrix.rows {
                let start = r * matrix.cols;
                let parts: Vec<String> = matrix.data[start..start + matrix.cols]
                    .iter()
                    .map(|v| format_value(v, opts))
                    .collect();
                rows.push(parts.join(", "));
            }
            format!("[{}]", rows.join("; "))
        }
        Value::Range(range) => format_range(range, opts),
        Value::Function(function) => {
            let params = function.params.join(", ");
            // A built-in function as a value only calls itself.
            let name = match (&function.name, &*function.body) {
                (Some(name), _) => name,
                (None, Expr::Call { name, args })
                    if args.iter().map(ident).eq(function.params.iter().map(Some)) =>
                {
                    return name.clone();
                }
                _ => "function",
            };
            format!("{name}({params})")
        }
        Value::Error(err) => format!("error: {err}"),
        Value::Undefined => "NaN".to_string(),
    }
}

/// Convert `value` into the requested display unit symbol and format it
/// according to `opts`.
///
/// Supports dimensioned quantities, dimensionless numbers (with dimensionless
/// units such as `deg` or `rad`), vectors, matrices, and ranges. Returns an
/// error if `unit_symbol` is unknown, dimensionally incompatible, or
/// unsupported for the value's kind.
pub fn format_value_in_unit(
    value: &Value,
    unit_symbol: &str,
    opts: &FormatOptions,
) -> Result<String, ValueError> {
    if let Some(split) = crate::stdlib::split_mixed_unit(value, unit_symbol) {
        return split.map(|value| match value {
            Value::String(text) => text,
            value => format_value(&value, opts),
        });
    }
    let (scale, unit_dim) = lookup_unit_text(unit_symbol)
        .ok_or_else(|| ValueError::Unit(UnitError::UnknownUnit(unit_symbol.to_string())))?;
    let mut fmt_opts = *opts;
    fmt_opts.use_display_unit = true;

    match value {
        Value::Quantity(q) => {
            let converted = QuantityValue::new(q.value, q.dim, Some(unit_symbol.to_string()))?;
            Ok(format_quantity(&converted, &fmt_opts))
        }
        Value::Number(n) => {
            if !unit_dim.is_dimensionless() {
                return Err(ValueError::DimensionMismatch);
            }
            let converted =
                convert_number_to_scale(*n, scale).ok_or(ValueError::NonFiniteResult)?;
            let rendered = format_number(converted, &fmt_opts);
            if fmt_opts.show_units {
                let unit = maybe_unicode_exponents(unit_symbol, &fmt_opts);
                let needs_parens = match converted {
                    Number::Complex(c) => {
                        c.re != 0.0 || fmt_opts.complex_form == ComplexForm::Polar
                    }
                    Number::Real(_) => false,
                };
                if needs_parens {
                    Ok(format!("({rendered}) {unit}"))
                } else {
                    Ok(format!("{rendered} {unit}"))
                }
            } else {
                Ok(rendered)
            }
        }
        Value::Vector(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(format_value_in_unit(item, unit_symbol, &fmt_opts)?);
            }
            Ok(format!("[{}]", parts.join(", ")))
        }
        Value::Matrix(matrix) => {
            let expected = matrix.rows.checked_mul(matrix.cols);
            if matrix.rows == 0 || matrix.cols == 0 || expected != Some(matrix.data.len()) {
                let mut parts = Vec::with_capacity(matrix.data.len());
                for item in &matrix.data {
                    parts.push(format_value_in_unit(item, unit_symbol, &fmt_opts)?);
                }
                return Ok(format!("[{}]", parts.join(", ")));
            }
            let mut rows = Vec::with_capacity(matrix.rows);
            for r in 0..matrix.rows {
                let start = r * matrix.cols;
                let mut parts = Vec::with_capacity(matrix.cols);
                for item in &matrix.data[start..start + matrix.cols] {
                    parts.push(format_value_in_unit(item, unit_symbol, &fmt_opts)?);
                }
                rows.push(parts.join(", "));
            }
            Ok(format!("[{}]", rows.join("; ")))
        }
        Value::Range(range) => {
            let converted = RangeValue::new(
                range.start,
                range.step,
                range.end,
                range.dim,
                Some(unit_symbol.to_string()),
            )?;
            Ok(format_range(&converted, &fmt_opts))
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a quantity, number, vector, matrix, or range",
            found: other.kind(),
        }),
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&format_value(self, &FormatOptions::default()))
    }
}

fn format_dimension_suffix(dim: Dimension, opts: &FormatOptions) -> String {
    if opts.simplify_units
        && let Some(sym) = canonical_si_unit_for_dimension(dim)
    {
        return sym.to_string();
    }
    dim.to_string()
}

fn maybe_unicode_exponents(unit: &str, opts: &FormatOptions) -> String {
    if opts.unicode_exponents {
        format_unicode_exponents(unit)
    } else {
        unit.to_string()
    }
}

/// Write exponents such as `s^-2` in `input` as `s⁻²`.
pub fn format_unicode_exponents(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '^' {
            out.push(ch);
            continue;
        }
        let mut lookahead = chars.clone();
        let sign = match lookahead.peek().copied() {
            Some('-') => {
                lookahead.next();
                Some('⁻')
            }
            Some('+') => {
                lookahead.next();
                Some('⁺')
            }
            _ => None,
        };
        let mut digits = String::new();
        while let Some(&d) = lookahead.peek() {
            if let Some(sup) = superscript_digit(d) {
                digits.push(sup);
                lookahead.next();
            } else {
                break;
            }
        }
        if digits.is_empty() {
            out.push('^');
        } else {
            if let Some(s) = sign {
                out.push(s);
            }
            out.push_str(&digits);
            chars = lookahead;
        }
    }
    out
}

fn superscript_digit(ch: char) -> Option<char> {
    match ch {
        '0' => Some('⁰'),
        '1' => Some('¹'),
        '2' => Some('²'),
        '3' => Some('³'),
        '4' => Some('⁴'),
        '5' => Some('⁵'),
        '6' => Some('⁶'),
        '7' => Some('⁷'),
        '8' => Some('⁸'),
        '9' => Some('⁹'),
        _ => None,
    }
}

fn format_quantity(quantity: &QuantityValue, opts: &FormatOptions) -> String {
    let mut number = quantity.value;
    let mut suffix: Option<String> = None;

    if opts.use_display_unit {
        if let Some(symbol) = &quantity.display {
            if let Some((scale, _)) = lookup_unit_text(symbol) {
                if let Some(converted) = convert_number_to_scale(number, scale) {
                    number = converted;
                    if opts.show_units {
                        suffix = Some(symbol.clone());
                    }
                } else if opts.show_units {
                    suffix = Some(format_dimension_suffix(quantity.dim, opts));
                }
            } else if opts.show_units {
                suffix = Some(format_dimension_suffix(quantity.dim, opts));
            }
        } else if opts.show_units {
            suffix = Some(format_dimension_suffix(quantity.dim, opts));
        }
    } else if opts.show_units {
        suffix = Some(format_dimension_suffix(quantity.dim, opts));
    }

    let rendered = format_number(number, opts);
    match suffix {
        Some(unit) => {
            let unit = maybe_unicode_exponents(&unit, opts);
            let needs_parens = match number {
                Number::Complex(c) => c.re != 0.0 || opts.complex_form == ComplexForm::Polar,
                Number::Real(_) => false,
            };
            if needs_parens {
                format!("({rendered}) {unit}")
            } else {
                format!("{rendered} {unit}")
            }
        }
        None => rendered,
    }
}

fn convert_number_to_scale(number: Number, scale: UnitScale) -> Option<Number> {
    match scale {
        UnitScale::Linear(factor) => {
            if factor == 0.0 || !factor.is_finite() {
                return None;
            }
            match number {
                Number::Real(x) => Number::real(x / factor).ok(),
                Number::Complex(c) => Number::complex(c.re / factor, c.im / factor).ok(),
            }
        }
        UnitScale::Affine { .. } => match number {
            Number::Real(x) => Number::real(scale.from_si(x)).ok(),
            Number::Complex(_) => None,
        },
    }
}

fn format_range(range: &RangeValue, opts: &FormatOptions) -> String {
    let mut start = range.start;
    let len = range.len();
    let next_raw = range_element_raw(range, usize::from(len > 1), len);
    let mut next = next_raw;
    let mut end = range.end;
    let mut suffix: Option<String> = None;

    if opts.use_display_unit
        && let Some(symbol) = &range.display
        && let Some((scale, _)) = lookup_unit_text(symbol)
        && let Some(converted_start) = convert_number_to_scale(Number::Real(start), scale)
        && let Some(converted_next) = convert_number_to_scale(Number::Real(next_raw), scale)
        && let Some(converted_end) = convert_number_to_scale(Number::Real(end), scale)
        && let (Number::Real(a), Number::Real(b), Number::Real(c)) =
            (converted_start, converted_next, converted_end)
    {
        start = a;
        next = b;
        end = c;
        if opts.show_units {
            suffix = Some(symbol.clone());
        }
    }

    if suffix.is_none() && opts.show_units && !range.dim.is_dimensionless() {
        suffix = Some(format_dimension_suffix(range.dim, opts));
    }

    let unit = suffix
        .map(|u| format!(" {}", maybe_unicode_exponents(&u, opts)))
        .unwrap_or_default();
    if range.step == 1.0 {
        format!(
            "{}..{}{unit}",
            format_f64(start, opts),
            format_f64(end, opts)
        )
    } else {
        format!(
            "{}, {} .. {}{unit}",
            format_f64(start, opts),
            format_f64(next, opts),
            format_f64(end, opts)
        )
    }
}

fn format_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn format_number(number: Number, opts: &FormatOptions) -> String {
    match number {
        Number::Real(x) => format_f64(x, opts),
        Number::Complex(c) => match opts.complex_form {
            ComplexForm::Rectangular => format_complex_rect(c, opts),
            ComplexForm::Polar => {
                let magnitude = c.magnitude().unwrap_or(0.0);
                let angle = c.arg().unwrap_or(0.0).to_degrees();
                let mut angle_opts = *opts;
                angle_opts.significant_digits = angle_opts.significant_digits.min(6);
                format!(
                    "{} ∠ {}°",
                    format_f64(magnitude, opts),
                    format_f64(angle, &angle_opts)
                )
            }
        },
    }
}

fn format_complex_rect(c: Complex, opts: &FormatOptions) -> String {
    if c.re == 0.0 {
        if c.im == 1.0 {
            "i".to_string()
        } else if c.im == -1.0 {
            "-i".to_string()
        } else {
            format!("{}i", format_f64(c.im, opts))
        }
    } else {
        let sign = if c.im < 0.0 { "-" } else { "+" };
        let imaginary = if c.im.abs() == 1.0 {
            "i".to_string()
        } else {
            format!("{}i", format_f64(c.im.abs(), opts))
        };
        format!("{} {sign} {imaginary}", format_f64(c.re, opts))
    }
}

fn format_f64(x: f64, opts: &FormatOptions) -> String {
    if !x.is_finite() {
        return "non-finite".to_string();
    }
    let x = if x == 0.0 { 0.0 } else { x };
    if let Some(decimals) = opts.fixed_decimals {
        let decimals = usize::from(decimals);
        let raw = format!("{x:.decimals$}");
        if raw.starts_with('-') && raw.chars().skip(1).all(|c| c == '0' || c == '.') {
            return raw[1..].to_string();
        }
        return raw;
    }
    if x == 0.0 {
        return "0".to_string();
    }
    let abs = x.abs();
    let significant = usize::from(opts.significant_digits.clamp(1, 17));
    if opts.engineering {
        return format_engineering(x, significant);
    }
    let use_scientific = match opts.scientific {
        Some(flag) => flag,
        None => abs >= 1e12 || abs < 1e-6,
    };
    if use_scientific {
        let raw = format!("{:.*e}", significant - 1, x);
        return normalize_scientific(&raw);
    }
    let floor = abs.log10().floor();
    let fractional = (i32::try_from(significant).unwrap_or(17) - 1 - floor as i32).max(0) as usize;
    let raw = format!("{x:.fractional$}");
    let trimmed = trim_decimal(&raw);
    if trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed
    }
}

fn format_engineering(x: f64, significant: usize) -> String {
    let abs = x.abs();
    let exp10 = abs.log10().floor() as i32;
    let mut eng_exp = exp10.div_euclid(3) * 3;
    let mut scaled = x / 10_f64.powi(eng_exp);
    let scaled_abs = scaled.abs();
    let int_digits = if scaled_abs >= 100.0 {
        3
    } else if scaled_abs >= 10.0 {
        2
    } else {
        1
    };
    let frac_digits = significant.saturating_sub(int_digits);
    let mut raw = format!("{scaled:.frac_digits$}");
    if raw.parse::<f64>().is_ok_and(|v| v.abs() >= 1000.0) {
        eng_exp += 3;
        scaled /= 1000.0;
        let rolled_frac = significant.saturating_sub(1);
        raw = format!("{scaled:.rolled_frac$}");
    }
    let mantissa = trim_decimal(&raw);
    let mantissa = if mantissa == "-0" {
        "0".to_string()
    } else {
        mantissa
    };
    format!("{mantissa}e{eng_exp}")
}

fn normalize_scientific(raw: &str) -> String {
    let Some((mantissa, exponent)) = raw.split_once('e') else {
        return raw.to_string();
    };
    let mantissa = trim_decimal(mantissa);
    let exponent_value = exponent.parse::<i32>().unwrap_or(0);
    format!("{mantissa}e{exponent_value}")
}

fn trim_decimal(raw: &str) -> String {
    if raw.contains('.') {
        let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
        trimmed.to_string()
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_units::lookup_unit_info;

    #[test]
    fn format_default_number_examples() {
        let opts = FormatOptions::default();
        assert_eq!(format_f64(1.0 / 3.0, &opts), "0.333333333333");
        assert_eq!(format_f64(0.25, &opts), "0.25");
        assert_eq!(format_f64(1_000_000_000_000.0, &opts), "1e12");
        assert_eq!(format_f64(0.000_000_1, &opts), "1e-7");
        let mut fixed = opts;
        fixed.fixed_decimals = Some(2);
        assert_eq!(format_f64(1.0 / 3.0, &fixed), "0.33");
    }

    #[test]
    fn format_complex_examples() {
        let opts = FormatOptions::default();
        let v = |re, im| Value::Number(Number::complex(re, im).unwrap());
        assert_eq!(format_value(&v(3.0, 4.0), &opts), "3 + 4i");
        assert_eq!(format_value(&v(3.0, -4.0), &opts), "3 - 4i");
        assert_eq!(format_value(&v(0.0, 1.0), &opts), "i");
        assert_eq!(format_value(&v(0.0, -1.0), &opts), "-i");
        assert_eq!(format_value(&v(0.0, 2.0), &opts), "2i");
        let mut polar = opts;
        polar.complex_form = ComplexForm::Polar;
        assert_eq!(format_value(&v(3.0, 4.0), &polar), "5 ∠ 53.1301°");
    }

    #[test]
    fn quantity_display_and_complex_units() {
        let opts = FormatOptions::default();
        let ohm = lookup_unit_info("Ω").unwrap().dim;
        let q = Value::quantity(
            Number::complex(3.0, 4.0).unwrap(),
            ohm,
            Some("Ω".to_string()),
        )
        .unwrap();
        assert_eq!(format_value(&q, &opts), "(3 + 4i) Ω");
        let t = QuantityValue::new(
            Number::real(293.15).unwrap(),
            Dimension::TEMPERATURE,
            Some("°C".to_string()),
        )
        .unwrap();
        assert_eq!(format_value(&Value::Quantity(t), &opts), "20 °C");
    }

    #[test]
    fn range_and_validation_shapes() {
        let range = RangeValue::new(0.0, 2.0, 10.0, Dimension::DIMENSIONLESS, None).unwrap();
        assert_eq!(range.len(), 6);
        assert_eq!(
            format_value(&Value::Range(range), &FormatOptions::default()),
            "0, 2 .. 10"
        );
        assert!(matches!(
            RangeValue::new(0.0, 0.0, 5.0, Dimension::DIMENSIONLESS, None),
            Err(ValueError::InvalidRange(_))
        ));
        assert!(matches!(
            RangeValue::new(0.0, 1.0, 2_000_000.0, Dimension::DIMENSIONLESS, None),
            Err(ValueError::RangeTooLong { .. })
        ));
        assert!(Matrix::new(0, 1, vec![]).is_err());
        assert!(Matrix::new(2, 2, vec![Value::Bool(true)]).is_err());
        let m = Matrix::new(
            2,
            2,
            vec![
                Value::Number(Number::Real(1.0)),
                Value::Number(Number::Real(2.0)),
                Value::Number(Number::Real(3.0)),
                Value::Number(Number::Real(4.0)),
            ],
        )
        .unwrap();
        assert_eq!(
            format_value(&Value::Matrix(m), &FormatOptions::default()),
            "[1, 2; 3, 4]"
        );
    }

    #[test]
    fn format_options_default_unchanged() {
        let opts = FormatOptions::default();
        assert!(!opts.simplify_units);
        assert!(!opts.unicode_exponents);

        let force = Value::quantity(
            Number::real(735.75).unwrap(),
            lookup_unit_info("N").unwrap().dim,
            None,
        )
        .unwrap();
        assert_eq!(format_value(&force, &opts), "735.75 m·kg·s^-2");
    }

    #[test]
    fn simplify_units_derived_si_and_fallback() {
        let opts = FormatOptions {
            significant_digits: 4,
            simplify_units: true,
            ..FormatOptions::default()
        };

        let force = Value::quantity(
            Number::real(735.75).unwrap(),
            lookup_unit_info("N").unwrap().dim,
            None,
        )
        .unwrap();
        assert_eq!(format_value(&force, &opts), "735.8 N");

        let energy = Value::quantity(
            Number::real(2207.25).unwrap(),
            lookup_unit_info("J").unwrap().dim,
            None,
        )
        .unwrap();
        assert_eq!(format_value(&energy, &opts), "2207 J");

        // Explicit display unit still wins over simplify_units when use_display_unit is true.
        let force_kn = Value::quantity(
            Number::real(1500.0).unwrap(),
            lookup_unit_info("N").unwrap().dim,
            Some("kN".to_string()),
        )
        .unwrap();
        assert_eq!(format_value(&force_kn, &opts), "1.5 kN");

        // Dimensions without a canonical derived SI symbol fall back to base units.
        let accel = Value::quantity(
            Number::real(9.81).unwrap(),
            Dimension::LENGTH / Dimension::TIME.powi(2),
            None,
        )
        .unwrap();
        assert_eq!(format_value(&accel, &opts), "9.81 m·s^-2");
    }

    #[test]
    fn unicode_exponents_formatting() {
        let opts = FormatOptions {
            unicode_exponents: true,
            ..FormatOptions::default()
        };

        let accel = Value::quantity(
            Number::real(9.81).unwrap(),
            Dimension::LENGTH / Dimension::TIME.powi(2),
            None,
        )
        .unwrap();
        assert_eq!(format_value(&accel, &opts), "9.81 m·s⁻²");

        let volume =
            Value::quantity(Number::real(2.5).unwrap(), Dimension::LENGTH.powi(3), None).unwrap();
        assert_eq!(format_value(&volume, &opts), "2.5 m³");

        let energy = Value::quantity(
            Number::real(10.0).unwrap(),
            lookup_unit_info("J").unwrap().dim,
            None,
        )
        .unwrap();
        assert_eq!(format_value(&energy, &opts), "10 m²·kg·s⁻²");

        // Combined with simplify_units, derived SI symbol has no exponents to rewrite.
        let simplified = FormatOptions {
            simplify_units: true,
            unicode_exponents: true,
            ..FormatOptions::default()
        };
        assert_eq!(format_value(&energy, &simplified), "10 J");
        assert_eq!(format_value(&accel, &simplified), "9.81 m·s⁻²");

        // Non-exponent caret sequences stay untouched.
        assert_eq!(format_unicode_exponents("m^"), "m^");
        assert_eq!(format_unicode_exponents("m^-"), "m^-");
        assert_eq!(format_unicode_exponents("m^+2·s^-10"), "m⁺²·s⁻¹⁰");
    }

    #[test]
    fn format_value_in_unit_scalar_temperature_collections_and_errors() {
        let opts = FormatOptions::default();
        let force_dim = lookup_unit_info("N").unwrap().dim;
        let force = Value::quantity(Number::real(1000.0).unwrap(), force_dim, None).unwrap();

        assert_eq!(format_value_in_unit(&force, "kN", &opts).unwrap(), "1 kN");

        let opts_4sig = FormatOptions {
            significant_digits: 4,
            ..FormatOptions::default()
        };
        assert_eq!(
            format_value_in_unit(&force, "lbf", &opts_4sig).unwrap(),
            "224.8 lbf"
        );

        // Temperature conversions (K -> °C, °C -> °F, °C -> K).
        let temp_k = Value::quantity(
            Number::real(293.15).unwrap(),
            Dimension::TEMPERATURE,
            Some("K".to_string()),
        )
        .unwrap();
        assert_eq!(format_value_in_unit(&temp_k, "°C", &opts).unwrap(), "20 °C");
        let temp_c = Value::quantity(
            Number::real(293.15).unwrap(),
            Dimension::TEMPERATURE,
            Some("°C".to_string()),
        )
        .unwrap();
        assert_eq!(format_value_in_unit(&temp_c, "°F", &opts).unwrap(), "68 °F");
        assert_eq!(
            format_value_in_unit(&temp_c, "K", &opts).unwrap(),
            "293.15 K"
        );

        // Vector, matrix, and range conversion.
        let vec_val = Value::vector(vec![
            Value::quantity(Number::real(500.0).unwrap(), force_dim, None).unwrap(),
            Value::quantity(Number::real(1500.0).unwrap(), force_dim, None).unwrap(),
        ])
        .unwrap();
        assert_eq!(
            format_value_in_unit(&vec_val, "kN", &opts).unwrap(),
            "[0.5 kN, 1.5 kN]"
        );

        let mat_val = Value::matrix(
            2,
            2,
            vec![
                Value::quantity(Number::real(1000.0).unwrap(), force_dim, None).unwrap(),
                Value::quantity(Number::real(2000.0).unwrap(), force_dim, None).unwrap(),
                Value::quantity(Number::real(3000.0).unwrap(), force_dim, None).unwrap(),
                Value::quantity(Number::real(4000.0).unwrap(), force_dim, None).unwrap(),
            ],
        )
        .unwrap();
        assert_eq!(
            format_value_in_unit(&mat_val, "kN", &opts).unwrap(),
            "[1 kN, 2 kN; 3 kN, 4 kN]"
        );

        let range_val = Value::range(0.0, 500.0, 1000.0, force_dim, None).unwrap();
        assert_eq!(
            format_value_in_unit(&range_val, "kN", &opts).unwrap(),
            "0, 0.5 .. 1 kN"
        );

        // Unknown unit, incompatible dimension, and non-numeric value errors.
        assert!(matches!(
            format_value_in_unit(&force, "bogus", &opts),
            Err(ValueError::Unit(UnitError::UnknownUnit(_)))
        ));
        assert_eq!(
            format_value_in_unit(&force, "m", &opts),
            Err(ValueError::DimensionMismatch)
        );
        assert_eq!(
            format_value_in_unit(&Value::Number(Number::Real(1.0)), "m", &opts),
            Err(ValueError::DimensionMismatch)
        );
        assert!(matches!(
            format_value_in_unit(&Value::Bool(true), "m", &opts),
            Err(ValueError::TypeMismatch { .. })
        ));
    }

    #[test]
    fn engineering_notation_uses_multiples_of_three_exponents() {
        let opts = FormatOptions {
            significant_digits: 4,
            engineering: true,
            ..FormatOptions::default()
        };
        assert_eq!(format_f64(0.0, &opts), "0");
        assert_eq!(format_f64(12345.0, &opts), "12.35e3");
        assert_eq!(format_f64(-12345.0, &opts), "-12.35e3");
        assert_eq!(format_f64(0.00456, &opts), "4.56e-3");
        assert_eq!(format_f64(0.000_045_67, &opts), "45.67e-6");
        assert_eq!(format_f64(1_000_000.0, &opts), "1e6");
        assert_eq!(format_f64(5.0, &opts), "5e0");

        let opts_3 = FormatOptions {
            significant_digits: 3,
            engineering: true,
            ..FormatOptions::default()
        };
        assert_eq!(format_f64(999.99, &opts_3), "1e3");
        assert_eq!(format_f64(-999.99, &opts_3), "-1e3");
    }
}
