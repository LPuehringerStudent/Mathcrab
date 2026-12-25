//! Per-region result formatting, 2D matrix result layout, and identifier
//! label styling for the Mathcrab desktop app.
//!
//! This module is pure and toolkit-free. It mirrors Mathcad Prime 12's
//! `ResultFormat` / `NumberFormat` / `MatrixFormat` semantics from
//! `managed/Ptc.Controls.Core/NumberFormat.cs` and
//! `notes/result-formatting.md`, and implements the per-region
//! [`ResultFormatOverride`] schema from `mathcrab-document`.

use std::collections::BTreeMap;

use crate::struct_editor::structured_unit_layout;
use mathcrab_core::{
    BinOp, ComplexForm, Expr, FormatOptions, NameLabel, Number, Value, format_value,
    lookup_unit_text,
};
pub use mathcrab_document::symbolic::symbolic_result_expr;
use mathcrab_document::{
    ComplexDisplay, MatrixFormat, MatrixFormatOverride, NumberStyle, Radix, ResultFormat,
    ResultFormatOverride, TableCoordinate, TableSize, UnitFormatOverride, Worksheet,
};
use mathcrab_render::{
    Baseline, Height, LayoutBox, LayoutStyle, Matrix, Metrics, Row, Text, TextShaper, TextStyle,
    Width, layout_fraction, layout_matrix, layout_superscript,
};

/// Semantic identifier label styles from Mathcad Prime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum IdentifierLabel {
    /// Infer the label from context (default).
    #[default]
    Auto,
    /// Mathematical variable (italic).
    Variable,
    /// Physical unit or built-in unit constant (upright).
    Unit,
    /// Built-in mathematical constant such as `π` or `e` (upright bold).
    Constant,
    /// Function name such as `sin` (upright).
    Function,
    /// Worksheet setting such as `TOL` (bold).
    System,
    /// Language keyword such as `if` or `true` (bold).
    Keyword,
}

impl IdentifierLabel {
    /// All selectable label styles in Ribbon order.
    pub const ALL: &'static [Self] = &[
        Self::Auto,
        Self::Variable,
        Self::Unit,
        Self::Constant,
        Self::Function,
        Self::System,
        Self::Keyword,
    ];

    /// Human-readable label for Ribbon buttons and tooltips.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Variable => "Variable",
            Self::Unit => "Unit",
            Self::Constant => "Constant",
            Self::Function => "Function",
            Self::System => "System",
            Self::Keyword => "Keyword",
        }
    }

    /// Typical name with this label, for menus.
    pub const fn example(self) -> &'static str {
        match self {
            Self::Auto => "as Mathcrab reads it",
            Self::Variable => "x",
            Self::Unit => "kg",
            Self::Constant => "π",
            Self::Function => "sin",
            Self::System => "TOL",
            Self::Keyword => "if",
        }
    }

    /// Distinct visual style for this label.
    ///
    /// Mirrors `FontConstants.GetDefaultIdLabelFormat`: variables are italic,
    /// units are bold italic (dark navy), constants are bold italic, functions
    /// upright, and keywords/system labels bold upright.
    pub const fn text_style(self) -> TextStyle {
        match self {
            Self::Auto | Self::Function => TextStyle::NORMAL,
            Self::Variable => TextStyle::ITALIC,
            Self::Unit | Self::Constant => TextStyle::BOLD_ITALIC,
            Self::System | Self::Keyword => TextStyle::BOLD,
        }
    }

    /// Parse a label name from source or `.mcrab` metadata.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "Auto" | "auto" => Some(Self::Auto),
            "Variable" | "variable" | "VARIABLE" => Some(Self::Variable),
            "Unit" | "unit" | "UNIT" => Some(Self::Unit),
            "Constant" | "constant" | "CONSTANT" => Some(Self::Constant),
            "Function" | "function" | "FUNCTION" => Some(Self::Function),
            "System" | "system" | "SYSTEM" => Some(Self::System),
            "Keyword" | "keyword" | "KEYWORD" => Some(Self::Keyword),
            _ => None,
        }
    }

    /// Label written into a name, `None` for `Auto`.
    pub const fn name_label(self) -> Option<NameLabel> {
        Some(match self {
            Self::Auto => return None,
            Self::Variable => NameLabel::Variable,
            Self::Unit => NameLabel::Unit,
            Self::Constant => NameLabel::Constant,
            Self::Function => NameLabel::Function,
            Self::System => NameLabel::System,
            Self::Keyword => NameLabel::Keyword,
        })
    }

    /// `name` with this label in place of the one it has.
    pub fn on(self, name: &str) -> String {
        match self.name_label() {
            Some(label) => label.apply(name),
            None => NameLabel::base(name).to_string(),
        }
    }

    /// True when this label is an explicit override rather than `Auto`.
    pub const fn is_explicit(self) -> bool {
        !matches!(self, Self::Auto)
    }
}

impl From<Option<NameLabel>> for IdentifierLabel {
    fn from(label: Option<NameLabel>) -> Self {
        match label {
            None => Self::Auto,
            Some(NameLabel::Variable) => Self::Variable,
            Some(NameLabel::Unit) => Self::Unit,
            Some(NameLabel::Constant) => Self::Constant,
            Some(NameLabel::Function) => Self::Function,
            Some(NameLabel::System) => Self::System,
            Some(NameLabel::Keyword) => Self::Keyword,
        }
    }
}

/// Contextual classification used when a token has no explicit label override.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelContext<'a> {
    /// A unit symbol (`kg`, `m`, `°C`, …).
    Unit,
    /// A numeric literal or boolean keyword.
    Literal,
    /// A built-in mathematical constant (`π`, `e`, `∞`).
    Constant,
    /// A known function name (`sin`, `sqrt`, …).
    Function,
    /// A plain identifier.
    Identifier(&'a str),
}

/// Classify a token under Mathcad's auto-label rules.
pub fn auto_label(text: &str, context: LabelContext<'_>) -> IdentifierLabel {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return IdentifierLabel::Auto;
    }
    if matches!(
        trimmed,
        "if" | "else"
            | "for"
            | "while"
            | "return"
            | "break"
            | "continue"
            | "try"
            | "on"
            | "error"
            | "true"
            | "false"
    ) {
        return IdentifierLabel::Keyword;
    }
    match context {
        LabelContext::Unit => IdentifierLabel::Unit,
        LabelContext::Literal => IdentifierLabel::Auto,
        LabelContext::Constant => IdentifierLabel::Constant,
        LabelContext::Function => IdentifierLabel::Function,
        LabelContext::Identifier(_) => {
            if matches!(trimmed, "π" | "pi" | "e" | "∞" | "NaN" | "undefined") {
                IdentifierLabel::Constant
            } else {
                IdentifierLabel::Variable
            }
        }
    }
}

/// Resolve the visual [`TextStyle`] for an identifier token.
pub fn resolved_label_style(text: &str, is_identifier: bool, is_unit: bool) -> TextStyle {
    if is_unit {
        return IdentifierLabel::Unit.text_style();
    }
    if !is_identifier {
        return TextStyle::NORMAL;
    }
    auto_label(text, LabelContext::Identifier(text)).text_style()
}

/// Formats a numeric result according to Mathcad Prime's `ResultFormat`.
///
/// Handles general/decimal/scientific/engineering/percent/fraction styles,
/// trailing zeros, radix conversion, complex display styles, thresholds, and
/// matrix/vector cell formatting.
pub fn format_value_with_result_format(value: &Value, format: &ResultFormat) -> String {
    format_value_with_base(value, format, None)
}

/// Formats a value using a per-region [`ResultFormatOverride`] applied on top
/// of a worksheet baseline format.
pub fn format_value_with_override(
    value: &Value,
    base: &ResultFormat,
    override_format: Option<&ResultFormatOverride>,
) -> String {
    let effective = override_format.map_or(*base, |ov| base.apply_override(ov));
    format_value_with_result_format(value, &effective)
}

fn format_value_with_base(
    value: &Value,
    format: &ResultFormat,
    display_unit: Option<&str>,
) -> String {
    match value {
        Value::Number(number) => format_number_with_format(*number, format),
        Value::Quantity(quantity) => format_quantity_with_format(quantity, format),
        Value::Bool(flag) => if *flag { "true" } else { "false" }.to_string(),
        Value::String(text) => {
            mathcrab_core::format_value(&Value::String(text.clone()), &FormatOptions::default())
        }
        Value::Vector(items) => {
            let grid =
                formatted_matrix_from_values(items.len().max(1), 1, items, format, display_unit);
            grid.flat_text()
        }
        Value::Matrix(matrix) => {
            let grid = formatted_matrix_from_values(
                matrix.rows,
                matrix.cols,
                &matrix.data,
                format,
                display_unit,
            );
            grid.flat_text()
        }
        Value::Range(_) | Value::Function(_) | Value::Error(_) | Value::Undefined => {
            format_value(value, &FormatOptions::default())
        }
    }
}

/// Format a value while converting to an explicit display unit first.
pub fn format_value_in_unit_with_result_format(
    value: &Value,
    unit: &str,
    format: &ResultFormat,
) -> Result<String, String> {
    match value {
        Value::Quantity(quantity) => {
            let (_, dim) =
                lookup_unit_text(unit).ok_or_else(|| format!("unknown unit {unit:?}"))?;
            if dim != quantity.dim {
                return Err("incompatible units".into());
            }
            let converted = convert_number_to_unit(quantity.value, unit)?;
            let mut out = format_number_with_format(converted, format);
            if format.unit.format_units {
                if is_exponential_number_text(&out) {
                    out = format!("({out})");
                }
                out.push(' ');
                out.push_str(unit);
            }
            Ok(out)
        }
        Value::Number(number) => {
            let (_, dim) =
                lookup_unit_text(unit).ok_or_else(|| format!("unknown unit {unit:?}"))?;
            if !dim.is_dimensionless() {
                return Err("incompatible units".into());
            }
            let converted = convert_number_to_unit(*number, unit)?;
            let mut out = format_number_with_format(converted, format);
            if format.unit.format_units {
                if is_exponential_number_text(&out) {
                    out = format!("({out})");
                }
                out.push(' ');
                out.push_str(unit);
            }
            Ok(out)
        }
        Value::Vector(_) | Value::Matrix(_) => {
            // Convert each scalar element to the requested unit.
            match value {
                Value::Vector(items) => {
                    let mut converted = Vec::with_capacity(items.len());
                    for item in items {
                        converted.push(convert_value_to_unit(item, unit, format)?);
                    }
                    let grid = formatted_matrix_from_values(
                        converted.len().max(1),
                        1,
                        &converted,
                        format,
                        Some(unit),
                    );
                    Ok(grid.flat_text())
                }
                Value::Matrix(matrix) => {
                    let mut converted = Vec::with_capacity(matrix.data.len());
                    for item in &matrix.data {
                        converted.push(convert_value_to_unit(item, unit, format)?);
                    }
                    let grid = formatted_matrix_from_values(
                        matrix.rows,
                        matrix.cols,
                        &converted,
                        format,
                        Some(unit),
                    );
                    Ok(grid.flat_text())
                }
                _ => unreachable!(),
            }
        }
        _ => Err("value cannot be converted to a unit".into()),
    }
}

fn convert_value_to_unit(
    value: &Value,
    unit: &str,
    format: &ResultFormat,
) -> Result<Value, String> {
    match value {
        Value::Quantity(quantity) => {
            let (_, dim) =
                lookup_unit_text(unit).ok_or_else(|| format!("unknown unit {unit:?}"))?;
            if dim != quantity.dim {
                return Err("incompatible units".into());
            }
            let converted = convert_number_to_unit(quantity.value, unit)?;
            Value::quantity(converted, quantity.dim, Some(unit.to_string()))
                .map_err(|err| err.to_string())
                .map(|value| {
                    let mut qty = value;
                    if let Value::Quantity(q) = &mut qty {
                        q.display = Some(unit.to_string());
                    }
                    let _ = format;
                    qty
                })
        }
        other => Ok(other.clone()),
    }
}

fn convert_number_to_unit(number: Number, unit: &str) -> Result<Number, String> {
    let (scale, _) = lookup_unit_text(unit).ok_or_else(|| format!("unknown unit {unit:?}"))?;
    let re = scale.from_si(number.re());
    let im = scale.from_si(number.im());
    if !re.is_finite() || !im.is_finite() {
        return Err("non-finite converted value".into());
    }
    Number::complex(re, im).map_err(|err| err.to_string())
}

fn format_quantity_with_format(
    quantity: &mathcrab_core::QuantityValue,
    format: &ResultFormat,
) -> String {
    let mut number = quantity.value;
    let suffix = if format.unit.format_units {
        if let Some(symbol) = &quantity.display {
            if lookup_unit_text(symbol).is_some() {
                let converted = convert_number_to_unit(number, symbol);
                if let Ok(converted) = converted {
                    number = converted;
                    Some(symbol.clone())
                } else {
                    fallback_unit_suffix(quantity, format)
                }
            } else {
                fallback_unit_suffix(quantity, format)
            }
        } else {
            fallback_unit_suffix(quantity, format)
        }
    } else {
        None
    };
    join_unit(number, suffix.as_deref(), format)
}

/// Format `quantity` as a multiple of `factor` SI units, which are written as
/// `unit`.
pub fn format_quantity_with_unit_text(
    quantity: &mathcrab_core::QuantityValue,
    factor: f64,
    unit: &str,
    format: &ResultFormat,
) -> String {
    let value = quantity.value;
    let number = Number::complex(value.re() / factor, value.im() / factor).unwrap_or(value);
    join_unit(
        number,
        Some(&mathcrab_core::format_unicode_exponents(unit)),
        format,
    )
}

fn join_unit(number: Number, unit: Option<&str>, format: &ResultFormat) -> String {
    let mut rendered = format_number_with_format(number, format);
    if let Some(unit) = unit {
        // Mathcad Prime wraps complex and exponential/scientific mantissas in
        // parentheses before a unit (`(2.207 · 10³) J`, `(3 + 4i) V`).
        let needs_parens = matches!(number, Number::Complex(c) if c.re != 0.0)
            || is_exponential_number_text(&rendered);
        if needs_parens {
            rendered = format!("({rendered}) {unit}");
        } else {
            rendered.push(' ');
            rendered.push_str(unit);
        }
    }
    rendered
}

/// True when a formatted real number uses exponential notation
/// (`a · 10ⁿ` or `a × 10ⁿ`, including `E` notation).
fn is_exponential_number_text(text: &str) -> bool {
    text.contains("· 10")
        || text.contains("× 10")
        || text.contains("·10")
        || text.contains("×10")
        || (text.contains('E')
            && text
                .trim_start_matches(['-', '−'])
                .starts_with(|c: char| c.is_ascii_digit()))
}

fn fallback_unit_suffix(
    quantity: &mathcrab_core::QuantityValue,
    format: &ResultFormat,
) -> Option<String> {
    let opts = FormatOptions {
        show_units: true,
        simplify_units: format.unit.simplify_units,
        unicode_exponents: true,
        ..FormatOptions::default()
    };
    let text = format_value(&Value::Quantity(quantity.clone()), &opts);
    // Strip the leading formatted number token (up to the first space) and keep
    // the dimension suffix produced by mathcrab-core.
    text.split_once(' ')
        .map(|(_, suffix)| suffix.trim().to_string())
        .filter(|suffix| !suffix.is_empty())
}

/// Format a Mathcrab [`Number`] according to `format`.
pub fn format_number_with_format(number: Number, format: &ResultFormat) -> String {
    let threshold = 10_f64.powi(-i32::from(format.zero_threshold));
    let mut re = number.re();
    let mut im = number.im();
    if re.abs() < threshold {
        re = 0.0;
    }
    if im.abs() < threshold {
        im = 0.0;
    }
    if re != 0.0 && im != 0.0 {
        let complex_threshold = 10_f64.powi(i32::from(format.complex_threshold));
        if (re / im).abs() > complex_threshold {
            im = 0.0;
        } else if (im / re).abs() > complex_threshold {
            re = 0.0;
        }
    }
    if im == 0.0 {
        return format_real_with_format(re, format);
    }
    let complex = mathcrab_core::Complex::new(re, im);
    match format.complex_display {
        ComplexDisplay::CartesianI => format_cartesian_complex(re, im, 'i', format),
        ComplexDisplay::CartesianJ => format_cartesian_complex(re, im, 'j', format),
        ComplexDisplay::PolarRadians => {
            let magnitude = complex.magnitude().unwrap_or(0.0);
            let angle = complex.arg().unwrap_or(0.0);
            format!(
                "{} ∠ {} rad",
                format_real_with_format(magnitude, format),
                format_real_with_format(angle, format)
            )
        }
        ComplexDisplay::PolarPiRadians => {
            let magnitude = complex.magnitude().unwrap_or(0.0);
            let ratio = complex.arg().unwrap_or(0.0) / std::f64::consts::PI;
            let frac = approximate_rational(ratio, 1000);
            let angle = if frac.0 == 0 {
                "0".to_string()
            } else if frac.1 == 1 {
                if frac.0 == 1 {
                    "π".to_string()
                } else if frac.0 == -1 {
                    "-π".to_string()
                } else {
                    format!("{}π", frac.0)
                }
            } else if frac.0 == 1 {
                format!("π/{}", frac.1)
            } else if frac.0 == -1 {
                format!("-π/{}", frac.1)
            } else {
                format!("{}π/{}", frac.0, frac.1)
            };
            format!("{} ∠ {}", format_real_with_format(magnitude, format), angle)
        }
        ComplexDisplay::PolarDegrees => {
            let magnitude = complex.magnitude().unwrap_or(0.0);
            let angle = complex.arg().unwrap_or(0.0).to_degrees();
            format!(
                "{} ∠ {}°",
                format_real_with_format(magnitude, format),
                format_real_with_format(angle, format)
            )
        }
    }
}

fn format_cartesian_complex(re: f64, im: f64, imaginary: char, format: &ResultFormat) -> String {
    let re_text = format_real_with_format(re, format);
    let sign = if im < 0.0 { '-' } else { '+' };
    let abs_im = im.abs();
    let im_text = if (abs_im - 1.0).abs() < 1e-12 {
        imaginary.to_string()
    } else {
        format!("{}{}", format_real_with_format(abs_im, format), imaginary)
    };
    if re == 0.0 {
        if im < 0.0 {
            format!("-{im_text}")
        } else {
            im_text
        }
    } else {
        format!("{re_text} {sign} {im_text}")
    }
}

/// Format a real value using a Mathcad [`ResultFormat`].
pub fn format_real_with_format(value: f64, format: &ResultFormat) -> String {
    if !value.is_finite() {
        return "non-finite".to_string();
    }
    let zero_threshold = 10_f64.powi(-i32::from(format.zero_threshold));
    let value = if value.abs() < zero_threshold || value == 0.0 {
        0.0
    } else {
        value
    };
    if format.number_style != NumberStyle::Fraction
        && format.radix != Radix::Decimal
        && value.abs() < 9.0e15
    {
        if value.fract().abs() < 1e-9 {
            return format_radix_integer(value as i128, format.radix);
        }
        if !should_display_scientific(value, format) {
            return format_radix_real(value, format);
        }
    }
    match format.number_style {
        NumberStyle::General => {
            if should_display_scientific(value, format) {
                format_exponential(value, 1, format)
            } else {
                format_fixed_decimal(value, format)
            }
        }
        NumberStyle::Decimal => format_fixed_decimal(value, format),
        NumberStyle::Scientific => format_exponential(value, 1, format),
        NumberStyle::Engineering => format_exponential(value, 3, format),
        NumberStyle::Percent => {
            let scaled = value * 100.0;
            format!("{}%", format_fixed_decimal(scaled, format))
        }
        NumberStyle::Fraction => {
            if format.use_mixed_numbers {
                format_mixed_number(value)
            } else {
                let (num, den) = approximate_rational(value, 1_000_000);
                if den == 1 {
                    num.to_string()
                } else {
                    format!("{num}/{den}")
                }
            }
        }
    }
}

fn should_display_scientific(value: f64, format: &ResultFormat) -> bool {
    if value == 0.0 || !value.is_finite() {
        return false;
    }
    let threshold = format.exponential_threshold.max(1);
    let base = f64::from(format.radix.base());
    let abs = value.abs();
    let low_exp = i32::from(threshold.saturating_sub(1));
    let high_exp = i32::from(threshold);
    abs < base.powi(-low_exp) || abs >= base.powi(high_exp)
}

fn format_fixed_decimal(value: f64, format: &ResultFormat) -> String {
    let places = usize::from(format.precision.min(15));
    format_fixed_decimal_with(value, places, format.show_trailing_zeros)
}

/// Round a finite real value to `places` decimal places using Mathcad Prime's
/// half-away-from-zero rule.
///
/// Prime formats through .NET's custom numeric format strings
/// (`RealNumberFormatter.GetFormatStringForDouble` -> `"0." + '#'/'0' * n`),
/// which convert the double to its shortest round-trippable decimal form and
/// then round decimal midpoints away from zero (for example `1.2345` with
/// `0.###` -> `1.235`, `2.5` with `0` -> `3`, `0.125` with `0.00` -> `0.13`).
/// Rust's `{:.n}` formatting rounds exact ties to even instead, so this helper
/// implements the Prime rule directly on the shortest decimal representation.
fn format_fixed_decimal_with(value: f64, places: usize, show_trailing_zeros: bool) -> String {
    if !value.is_finite() {
        return "non-finite".to_string();
    }
    let negative = value.is_sign_negative() && value != 0.0;
    // Rust's `Display` for f64 emits the shortest round-trippable decimal
    // expansion (never E-notation), matching .NET's pre-rounding digits.
    let raw = format!("{}", value.abs());
    let (integer_part, fraction_part) = raw.split_once('.').unwrap_or((raw.as_str(), ""));

    let mut digits: Vec<u8> = integer_part
        .bytes()
        .filter(|byte| byte.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        digits.push(b'0');
    }
    let fraction: Vec<u8> = fraction_part
        .bytes()
        .filter(|byte| byte.is_ascii_digit())
        .collect();
    let kept_fraction_len = places;
    for index in 0..kept_fraction_len {
        digits.push(*fraction.get(index).unwrap_or(&b'0'));
    }

    let round_up = fraction
        .get(kept_fraction_len)
        .is_some_and(|digit| *digit >= b'5');
    if round_up {
        let mut carry = true;
        for digit in digits.iter_mut().rev() {
            if *digit == b'9' {
                *digit = b'0';
            } else {
                *digit += 1;
                carry = false;
                break;
            }
        }
        if carry {
            digits.insert(0, b'1');
        }
    }

    let split_at = digits.len().saturating_sub(kept_fraction_len);
    let integer: String = digits[..split_at]
        .iter()
        .map(|digit| *digit as char)
        .collect();
    let integer = integer.trim_start_matches('0');
    let integer = if integer.is_empty() { "0" } else { integer };

    let mut fraction_text: String = digits[split_at..]
        .iter()
        .map(|digit| *digit as char)
        .collect();
    if !show_trailing_zeros {
        while fraction_text.ends_with('0') {
            fraction_text.pop();
        }
    }
    let is_zero = integer == "0" && fraction_text.bytes().all(|byte| byte == b'0');

    let mut out = String::new();
    if negative && !is_zero {
        out.push('-');
    }
    out.push_str(integer);
    if !fraction_text.is_empty() {
        out.push('.');
        out.push_str(&fraction_text);
    }
    out
}

fn superscript_exponent(exponent: i32) -> String {
    let mut out = String::new();
    if exponent < 0 {
        out.push('⁻');
    }
    for digit in exponent.unsigned_abs().to_string().chars() {
        out.push(match digit {
            '0' => '⁰',
            '1' => '¹',
            '2' => '²',
            '3' => '³',
            '4' => '⁴',
            '5' => '⁵',
            '6' => '⁶',
            '7' => '⁷',
            '8' => '⁸',
            '9' => '⁹',
            _ => '?',
        });
    }
    out
}

fn format_exponential(value: f64, power_base: i32, format: &ResultFormat) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let abs = value.abs();
    let raw_exp = abs.log10().floor() as i32;
    let exp = raw_exp.div_euclid(power_base) * power_base;
    let mantissa = value / 10_f64.powi(exp);
    let places = usize::from(format.precision.clamp(0, 15));
    let mantissa_text = format_fixed_decimal_with(mantissa, places, format.show_trailing_zeros);
    if format.use_e_notation {
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{mantissa_text}E{sign}{:03}", exp.unsigned_abs().min(999))
    } else if exp == 0 {
        mantissa_text
    } else if exp == 1 {
        format!("{mantissa_text} · 10")
    } else {
        format!("{mantissa_text} · 10{}", superscript_exponent(exp))
    }
}

/// Format an integer in the requested radix the way Prime writes it: a `b`,
/// `o` or `h` suffix, lower-case digits, and a leading `0` whenever a
/// hexadecimal number would otherwise start with a letter (`0ffh`).
pub fn format_radix_integer(value: i128, radix: Radix) -> String {
    if radix == Radix::Decimal {
        return value.to_string();
    }
    format!("{}{}", radix_digits(value, radix), radix.suffix())
}

/// Digits of `value` in `radix`, with sign and leading zero but no suffix.
fn radix_digits(value: i128, radix: Radix) -> String {
    let base = u128::from(radix.base());
    let mut magnitude = value.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        let digit = u32::try_from(magnitude % base).unwrap_or(0);
        digits.push(char::from_digit(digit, radix.base()).unwrap_or('?'));
        magnitude /= base;
        if magnitude == 0 {
            break;
        }
    }
    if digits.last().is_some_and(char::is_ascii_alphabetic) {
        digits.push('0');
    }
    if value < 0 {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

/// Format a real in a non-decimal radix with up to `format.precision`
/// fractional digits (`255.5` → `0ff.8h`).
fn format_radix_real(value: f64, format: &ResultFormat) -> String {
    let base = f64::from(format.radix.base());
    let places = usize::from(format.precision.min(15));
    let mut whole = value.abs().trunc() as i128;
    let mut rest = value.abs().fract();
    let mut digits = Vec::with_capacity(places);
    for _ in 0..places {
        rest *= base;
        digits.push(rest.trunc() as u32);
        rest = rest.fract();
    }
    // Round half up on the first dropped digit and carry leftwards.
    if rest * 2.0 >= 1.0 {
        let mut carry = true;
        for digit in digits.iter_mut().rev() {
            *digit += 1;
            carry = *digit == format.radix.base();
            if !carry {
                break;
            }
            *digit = 0;
        }
        whole += i128::from(carry);
    }
    if !format.show_trailing_zeros {
        while digits.last() == Some(&0) {
            digits.pop();
        }
    }
    let negative = value < 0.0 && (whole != 0 || digits.iter().any(|digit| *digit != 0));
    let mut text = String::new();
    if negative {
        text.push('-');
    }
    text.push_str(&radix_digits(whole, format.radix));
    if !digits.is_empty() {
        text.push('.');
        text.extend(
            digits
                .iter()
                .filter_map(|digit| char::from_digit(*digit, format.radix.base())),
        );
    }
    text.push_str(format.radix.suffix());
    text
}

/// Approximate a real number as an exact rational `(numerator, denominator)`
/// using continued fractions with bounded denominator.
pub fn approximate_rational(value: f64, max_denominator: i128) -> (i128, i128) {
    if !value.is_finite() {
        return (0, 1);
    }
    let negative = value < 0.0;
    let x = value.abs();
    let max_den = max_denominator.max(1);
    let mut h_prev = 0_i128;
    let mut h = 1_i128;
    let mut k_prev = 1_i128;
    let mut k = 0_i128;
    let mut remainder = x;
    for _ in 0..64 {
        let a = remainder.floor();
        if !a.is_finite() || a.abs() > 1e15 {
            break;
        }
        let a = a as i128;
        let h_next = a.saturating_mul(h).saturating_add(h_prev);
        let k_next = a.saturating_mul(k).saturating_add(k_prev);
        if k_next > max_den && k_next != 0 {
            break;
        }
        h_prev = h;
        h = h_next;
        k_prev = k;
        k = k_next;
        let frac = remainder - a as f64;
        if frac.abs() < 1e-14 {
            break;
        }
        remainder = 1.0 / frac;
    }
    if k == 0 {
        return (0, 1);
    }
    let num = if negative { -h } else { h };
    (num, k)
}

fn format_mixed_number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let (num, den) = approximate_rational(value, 1_000_000);
    if den == 1 {
        return num.to_string();
    }
    let negative = num < 0;
    let abs_num = num.abs();
    let whole = abs_num / den;
    let rem = abs_num % den;
    let sign = if negative { "-" } else { "" };
    if whole == 0 {
        format!("{sign}{rem}/{den}")
    } else {
        format!("{sign}{whole} {rem}/{den}")
    }
}

/// A structured 2D matrix or vector result ready for bracketed typesetting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedMatrix {
    /// Visible row count.
    pub rows: usize,
    /// Visible column count.
    pub cols: usize,
    /// Row-major cell text.
    pub cells: Vec<String>,
    /// Whether row/column index headers are shown.
    pub show_indices: bool,
    /// Top row offset for viewport display.
    pub row_offset: usize,
    /// Left column offset for viewport display.
    pub col_offset: usize,
    /// Full underlying matrix row count.
    pub total_rows: usize,
    /// Full underlying matrix column count.
    pub total_cols: usize,
    /// Whether nested arrays should expand.
    pub expand_nested_arrays: bool,
    /// Grids of the visible cells that are arrays, by position in `cells`.
    pub nested: BTreeMap<usize, FormattedMatrix>,
    /// True when the source value was a 1D vector.
    pub is_vector: bool,
}

impl FormattedMatrix {
    /// Build a display grid from a runtime value, applying matrix format rules.
    pub fn from_value(value: &Value, format: &ResultFormat) -> Option<Self> {
        Self::from_value_with_unit(value, format, None)
    }

    /// Build a display grid with an optional display-unit conversion applied
    /// to quantity cells.
    pub fn from_value_with_unit(
        value: &Value,
        format: &ResultFormat,
        display_unit: Option<&str>,
    ) -> Option<Self> {
        match value {
            Value::Vector(items) => Some(formatted_matrix_from_values(
                items.len().max(1),
                1,
                items,
                format,
                display_unit,
            )),
            Value::Matrix(matrix) => Some(formatted_matrix_from_values(
                matrix.rows,
                matrix.cols,
                &matrix.data,
                format,
                display_unit,
            )),
            _ => None,
        }
    }

    /// Cell at visible `(row, col)`.
    pub fn cell(&self, row: usize, col: usize) -> Option<&str> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        self.cells.get(row * self.cols + col).map(String::as_str)
    }

    /// Plain-text row strings used for accessibility labels.
    pub fn text_rows(&self) -> Vec<String> {
        (0..self.rows)
            .map(|row| {
                (0..self.cols)
                    .map(|col| self.cell(row, col).unwrap_or("").to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .collect()
    }

    /// Compact single-line fallback representation (`[a, b; c, d]`).
    pub fn flat_text(&self) -> String {
        format!("[{}]", self.text_rows().join("; "))
    }

    /// Lay out the matrix/vector as a bracketed 2D grid.
    ///
    /// Row and column indices follow Mathcad Prime's `VisualMatrixNode`
    /// headings: smaller (`font_size - 2`) muted runs placed outside the
    /// brackets, right-aligned in the row-heading column with 2 pt padding and
    /// rotated `-90°` above each column. The returned box's baseline stays on
    /// the bracket grid baseline so `=` and adjacent text remain vertically
    /// centered on the matrix cells.
    pub fn to_layout(&self, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
        let base_size = if style.font_size.is_finite() {
            style.font_size.max(0.0)
        } else {
            0.0
        };
        let mut rows: Vec<Vec<LayoutBox>> = Vec::with_capacity(self.rows);
        for row in 0..self.rows {
            let mut row_boxes = Vec::with_capacity(self.cols);
            for col in 0..self.cols {
                let cell = self.cell(row, col).unwrap_or("");
                row_boxes.push(match self.nested.get(&(row * self.cols + col)) {
                    Some(grid) if self.expand_nested_arrays => grid.to_layout(style, shaper),
                    Some(grid) => text_box(
                        &format!("[{}×{}]", grid.total_rows, grid.total_cols),
                        style.font_size,
                        TextStyle::NORMAL,
                        shaper,
                    ),
                    None => formatted_result_layout(cell, style, shaper),
                });
            }
            rows.push(row_boxes);
        }
        let grid = layout_matrix(&rows, style);
        let (grid_metrics, grid_row_heights, grid_row_gap, grid_column_widths, grid_column_gap) =
            match &grid {
                LayoutBox::Matrix(matrix) => (
                    matrix.metrics,
                    matrix.row_heights.clone(),
                    matrix.row_gap,
                    matrix.column_widths.clone(),
                    matrix.column_gap,
                ),
                _ => unreachable!("layout_matrix always returns LayoutBox::Matrix"),
            };
        let gap = Width(base_size * 0.08);
        let open = delimiter_box("[", grid_metrics, style, shaper);
        let close = delimiter_box("]", grid_metrics, style, shaper);
        let open_width = open.width().0.max(0.0);
        let bracket_children = vec![open, grid, close];
        let bracket_metrics = row_metrics(
            &bracket_children
                .iter()
                .map(LayoutBox::metrics)
                .collect::<Vec<_>>(),
            gap.0,
            0.0,
        );
        let bracket_row = LayoutBox::Row(Row {
            metrics: bracket_metrics,
            children: bracket_children,
            gap,
        });
        if !self.show_indices {
            let width = bracket_row.width().0;
            let height = bracket_row.height().0;
            let baseline = grid_metrics.baseline.0.clamp(0.0, height);
            return LayoutBox::Matrix(Box::new(Matrix {
                metrics: Metrics::new(Width(width), Height(height), Baseline(baseline)),
                rows: vec![vec![bracket_row]],
                column_widths: vec![Width(width)],
                row_heights: vec![Height(height)],
                row_baselines: vec![grid_metrics.baseline],
                column_gap: Width::ZERO,
                row_gap: Height::ZERO,
            }));
        }

        // Mathcad Prime `VisualMatrixNode` headings: `font.Size - 2`, panel
        // opacity 0.6, 2 pt cell padding, row labels right-aligned beside the
        // left bracket, column labels rotated vertically above each column.
        const HEADING_FONT_DELTA: f32 = 2.0;
        const HEADING_PADDING: f32 = 2.0;
        const HEADING_GAP_BELOW: f32 = 2.0;
        let heading_font = (base_size - HEADING_FONT_DELTA).max(1.0);
        let row_labels: Vec<String> = (0..self.rows)
            .map(|row| (self.row_offset + row).to_string())
            .collect();
        let column_labels: Vec<String> = (0..self.cols)
            .map(|col| (self.col_offset + col).to_string())
            .collect();

        let row_label_boxes: Vec<LayoutBox> = row_labels
            .iter()
            .map(|label| heading_text_box(label, heading_font, 0.0, shaper))
            .collect();
        let row_max_width = row_label_boxes
            .iter()
            .map(|label| label.width().0.max(0.0))
            .fold(0.0_f32, f32::max);
        let row_heading_width = row_max_width + 2.0 * HEADING_PADDING;
        let mut row_heading_rows: Vec<Vec<LayoutBox>> = Vec::with_capacity(self.rows);
        let mut row_heading_baselines: Vec<Baseline> = Vec::with_capacity(self.rows);
        for (row, label) in row_label_boxes.into_iter().enumerate() {
            let label_metrics = label.metrics();
            let lead = HEADING_PADDING + (row_max_width - label_metrics.width.0).max(0.0);
            let row_height = grid_row_heights
                .get(row)
                .map_or(label_metrics.height.0, |height| height.0);
            let row_baseline = if row_height > label_metrics.height.0 {
                (row_height - label_metrics.height.0) / 2.0 + label_metrics.baseline.0
            } else {
                label_metrics.baseline.0
            };
            let cell = LayoutBox::Row(Row {
                metrics: Metrics::new(
                    Width(row_heading_width),
                    label_metrics.height,
                    label_metrics.baseline,
                ),
                children: vec![spacer_box(lead), label],
                gap: Width::ZERO,
            });
            row_heading_rows.push(vec![cell]);
            row_heading_baselines.push(Baseline(row_baseline));
        }
        let row_heading = LayoutBox::Matrix(Box::new(Matrix {
            metrics: Metrics::new(
                Width(row_heading_width),
                grid_metrics.height,
                grid_metrics.baseline,
            ),
            rows: row_heading_rows,
            column_widths: vec![Width(row_heading_width)],
            row_heights: grid_row_heights.clone(),
            row_baselines: row_heading_baselines,
            column_gap: Width::ZERO,
            row_gap: grid_row_gap,
        }));

        let column_label_boxes: Vec<LayoutBox> = column_labels
            .iter()
            .map(|label| heading_text_box(label, heading_font, -90.0, shaper))
            .collect();
        let column_heading_height = column_label_boxes
            .iter()
            .map(|label| label.height().0.max(0.0))
            .fold(0.0_f32, f32::max);
        let mut column_heading_cells = Vec::with_capacity(column_label_boxes.len());
        for (col, label) in column_label_boxes.into_iter().enumerate() {
            let column_width = grid_column_widths.get(col).map_or(0.0, |width| width.0);
            let label_width = label.width().0.max(0.0);
            let lead = ((column_width - label_width) / 2.0).max(0.0);
            column_heading_cells.push(LayoutBox::Row(Row {
                metrics: Metrics::new(
                    Width(column_width),
                    Height(column_heading_height),
                    Baseline(column_heading_height / 2.0),
                ),
                children: vec![spacer_box(lead), label],
                gap: Width::ZERO,
            }));
        }
        let column_heading = LayoutBox::Matrix(Box::new(Matrix {
            metrics: Metrics::new(
                grid_metrics.width,
                Height(column_heading_height),
                Baseline(column_heading_height / 2.0),
            ),
            rows: vec![column_heading_cells],
            column_widths: grid_column_widths,
            row_heights: vec![Height(column_heading_height)],
            row_baselines: vec![Baseline(column_heading_height / 2.0)],
            column_gap: grid_column_gap,
            row_gap: Height::ZERO,
        }));

        let main_children = vec![row_heading, bracket_row];
        let main_metrics = row_metrics(
            &main_children
                .iter()
                .map(LayoutBox::metrics)
                .collect::<Vec<_>>(),
            0.0,
            0.0,
        );
        let main_row = LayoutBox::Row(Row {
            metrics: main_metrics,
            children: main_children,
            gap: Width::ZERO,
        });
        let total_width = main_row.width().0;
        let column_offset = row_heading_width + open_width + gap.0;
        let column_heading_row = LayoutBox::Row(Row {
            metrics: Metrics::new(
                Width(total_width.max(column_offset + grid_metrics.width.0)),
                Height(column_heading_height),
                Baseline(column_heading_height / 2.0),
            ),
            children: vec![spacer_box(column_offset), column_heading],
            gap: Width::ZERO,
        });
        let total_height = column_heading_height + HEADING_GAP_BELOW + grid_metrics.height.0;
        let grid_offset = column_heading_height + HEADING_GAP_BELOW;
        let baseline = (grid_offset + grid_metrics.baseline.0).clamp(0.0, total_height);
        LayoutBox::Matrix(Box::new(Matrix {
            metrics: Metrics::new(
                Width(total_width.max(column_offset + grid_metrics.width.0)),
                Height(total_height),
                Baseline(baseline),
            ),
            rows: vec![vec![column_heading_row], vec![main_row]],
            column_widths: vec![Width(total_width.max(column_offset + grid_metrics.width.0))],
            row_heights: vec![Height(column_heading_height), grid_metrics.height],
            row_baselines: vec![Baseline(column_heading_height / 2.0), grid_metrics.baseline],
            column_gap: Width::ZERO,
            row_gap: Height(HEADING_GAP_BELOW),
        }))
    }
}

fn spacer_box(width: f32) -> LayoutBox {
    LayoutBox::Text(Text {
        label: None,
        metrics: Metrics::new(Width(width.max(0.0)), Height::ZERO, Baseline::ZERO),
        text: "".into(),
        font_size: 0.0,
        style: TextStyle::NORMAL,
        muted: false,
        rotation_deg: 0.0,
        source: None,
    })
}

fn heading_text_box(
    text: &str,
    font_size: f32,
    rotation_deg: f32,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let font_size = if font_size.is_finite() {
        font_size.max(0.0)
    } else {
        0.0
    };
    let raw = shaper.measure(text, font_size, TextStyle::NORMAL);
    let raw_width = if raw.width.0.is_finite() {
        raw.width.0.max(0.0)
    } else {
        0.0
    };
    let raw_height = if raw.height.0.is_finite() {
        raw.height.0.max(0.0)
    } else {
        0.0
    };
    let raw_baseline = if raw.baseline.0.is_finite() {
        raw.baseline.0.clamp(0.0, raw_height)
    } else {
        0.0
    };
    let (width, height, baseline) = if rotation_deg.abs() > 1.0e-6 {
        (raw_height, raw_width, raw_width / 2.0)
    } else {
        (raw_width, raw_height, raw_baseline)
    };
    LayoutBox::Text(Text {
        label: None,
        metrics: Metrics::new(
            Width(width.max(0.0)),
            Height(height.max(0.0)),
            Baseline(baseline.clamp(0.0, height.max(0.0))),
        ),
        text: text.into(),
        font_size,
        style: TextStyle::NORMAL,
        muted: true,
        rotation_deg,
        source: None,
    })
}

fn formatted_matrix_from_values(
    rows: usize,
    cols: usize,
    data: &[Value],
    format: &ResultFormat,
    display_unit: Option<&str>,
) -> FormattedMatrix {
    let rows = rows.max(1);
    let cols = cols.max(1);
    let total_rows = rows;
    let total_cols = cols;
    let format_matrix = format.matrix;
    let cell_count = rows.saturating_mul(cols);
    let use_viewport = cell_count > 2500
        || format_matrix.size != TableSize::default()
        || format_matrix.offset != TableCoordinate::default();
    let (row_start, col_start, visible_rows, visible_cols) = if use_viewport {
        let row_start = format_matrix.offset.row.min(rows.saturating_sub(1));
        let col_start = format_matrix.offset.column.min(cols.saturating_sub(1));
        let visible_rows = format_matrix.size.rows.min(rows - row_start).max(1);
        let visible_cols = format_matrix.size.columns.min(cols - col_start).max(1);
        (row_start, col_start, visible_rows, visible_cols)
    } else {
        (0, 0, rows, cols)
    };
    let mut cells = Vec::with_capacity(visible_rows * visible_cols);
    let mut nested = BTreeMap::new();
    // The visible part that was chosen belongs to the outer array.
    let mut nested_format = *format;
    nested_format.matrix.offset = TableCoordinate::default();
    nested_format.matrix.size = TableSize::default();
    for row in 0..visible_rows {
        for col in 0..visible_cols {
            let source_row = row_start + row;
            let source_col = col_start + col;
            let value = data.get(source_row * cols + source_col);
            if let Some(value) = value
                && let Some(grid) =
                    FormattedMatrix::from_value_with_unit(value, &nested_format, display_unit)
            {
                let text = grid.flat_text();
                nested.insert(cells.len(), grid);
                cells.push(text);
                continue;
            }
            let text = match value {
                Some(Value::Quantity(quantity)) => {
                    let cell_format = *format;
                    if let Some(unit) = display_unit {
                        match format_quantity_converted(quantity, unit, &cell_format) {
                            Some(text) => text,
                            None => format_quantity_with_format(quantity, &cell_format),
                        }
                    } else {
                        format_quantity_with_format(quantity, &cell_format)
                    }
                }
                Some(value) => format_value_with_base(value, format, display_unit),
                None => String::new(),
            };
            cells.push(text);
        }
    }
    FormattedMatrix {
        rows: visible_rows,
        cols: visible_cols,
        cells,
        show_indices: format_matrix.show_indices,
        row_offset: row_start,
        col_offset: col_start,
        total_rows,
        total_cols,
        expand_nested_arrays: format_matrix.expand_nested_arrays,
        nested,
        is_vector: cols == 1 && total_rows > 1,
    }
}

fn format_quantity_converted(
    quantity: &mathcrab_core::QuantityValue,
    unit: &str,
    format: &ResultFormat,
) -> Option<String> {
    let (_, dim) = lookup_unit_text(unit)?;
    if dim != quantity.dim {
        return None;
    }
    let converted = convert_number_to_unit(quantity.value, unit).ok()?;
    let mut out = format_number_with_format(converted, format);
    if format.unit.format_units {
        if is_exponential_number_text(&out) {
            out = format!("({out})");
        }
        out.push(' ');
        out.push_str(unit);
    }
    Some(out)
}

fn delimiter_box(
    glyph: &str,
    inner: Metrics,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let base = text_box(glyph, style.font_size, TextStyle::NORMAL, shaper);
    let base_metrics = base.metrics();
    let height = base_metrics.height.0.max(inner.height.0);
    let baseline = if inner.height.0 > base_metrics.height.0 {
        inner.baseline.0.clamp(0.0, height)
    } else {
        base_metrics.baseline.0.clamp(0.0, height)
    };
    LayoutBox::Text(Text {
        label: None,
        metrics: Metrics::new(
            base_metrics.width,
            Height(height.max(0.0)),
            Baseline(baseline.max(0.0)),
        ),
        text: glyph.into(),
        font_size: style.font_size.max(0.0),
        style: TextStyle::NORMAL,
        muted: false,
        rotation_deg: 0.0,
        source: None,
    })
}

fn text_box(text: &str, font_size: f32, style: TextStyle, shaper: &dyn TextShaper) -> LayoutBox {
    let font_size = if font_size.is_finite() {
        font_size.max(0.0)
    } else {
        0.0
    };
    let raw = shaper.measure(text, font_size, style);
    let width = if raw.width.0.is_finite() {
        raw.width.0.max(0.0)
    } else {
        0.0
    };
    let height = if raw.height.0.is_finite() {
        raw.height.0.max(0.0)
    } else {
        0.0
    };
    let baseline = if raw.baseline.0.is_finite() {
        raw.baseline.0.clamp(0.0, height)
    } else {
        0.0
    };
    LayoutBox::Text(Text {
        label: None,
        metrics: Metrics::new(Width(width), Height(height), Baseline(baseline)),
        text: text.into(),
        font_size,
        style,
        muted: false,
        rotation_deg: 0.0,
        source: None,
    })
}

fn row_metrics(metrics: &[Metrics], gap: f32, _baseline_shift: f32) -> Metrics {
    let width: f32 = metrics.iter().map(|m| m.width.0.max(0.0)).sum::<f32>()
        + gap * metrics.len().saturating_sub(1) as f32;
    let ascent = metrics
        .iter()
        .map(|m| m.baseline.0.max(0.0))
        .fold(0.0_f32, f32::max);
    let descent = metrics
        .iter()
        .map(|m| (m.height.0 - m.baseline.0).max(0.0))
        .fold(0.0_f32, f32::max);
    Metrics::new(
        Width(width.max(0.0)),
        Height(ascent + descent),
        Baseline(ascent),
    )
}

/// Combine `= ` and a result layout on a shared baseline (used when painting
/// a 2D matrix result beside an evaluation during live editing).
pub fn layout_equals_result(
    result: LayoutBox,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let eq = text_box("=", style.font_size, TextStyle::NORMAL, shaper);
    let gap = Width(style.font_size * style.operator_gap);
    let eq_metrics = eq.metrics();
    let result_metrics = result.metrics();
    let metrics = row_metrics(&[eq_metrics, result_metrics], gap.0, 0.0);
    LayoutBox::Row(Row {
        metrics,
        children: vec![eq, result],
        gap,
    })
}

/// Typeset the `= value` suffix of an equation embedded in a paragraph from
/// its [`crate::domain::EvalOutcome::embedded_text`].
pub fn embedded_result_layout(
    text: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let value = text.strip_prefix("= ").unwrap_or(text);
    layout_equals_result(formatted_result_layout(value, style, shaper), style, shaper)
}

/// Combine an expression layout and an evaluated result layout on a shared
/// baseline with a `= ` operator between them.
pub fn combine_with_result(
    expr: LayoutBox,
    result: LayoutBox,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let gap = Width(style.font_size * style.operator_gap);
    let eq = text_box("=", style.font_size, TextStyle::NORMAL, shaper);
    let children = vec![expr, eq, result];
    let metrics = row_metrics(
        &children.iter().map(LayoutBox::metrics).collect::<Vec<_>>(),
        gap.0,
        0.0,
    );
    LayoutBox::Row(Row {
        metrics,
        children,
        gap,
    })
}

/// Concrete [`ResultFormat`] edit produced by the Results Ribbon tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultFormatEdit {
    /// Set the number style override.
    SetNumberStyle(Option<NumberStyle>),
    /// Set the decimal precision override (`0..=15`).
    SetPrecision(Option<u8>),
    /// Set the trailing-zeros override.
    SetTrailingZeros(Option<bool>),
    /// Set the `E`-notation override.
    SetENotation(Option<bool>),
    /// Set the mixed-numbers override.
    SetMixedNumbers(Option<bool>),
    /// Set the radix override.
    SetRadix(Option<Radix>),
    /// Set the complex display override.
    SetComplex(Option<ComplexDisplay>),
    /// Set the exponential threshold override.
    SetExponentialThreshold(Option<u8>),
    /// Set the zero threshold override.
    SetZeroThreshold(Option<u16>),
    /// Set the complex threshold override.
    SetComplexThreshold(Option<u16>),
    /// Set/clear the matrix expand-nested-arrays override.
    SetMatrixExpandNested(Option<bool>),
    /// Set/clear the matrix show-indices override.
    SetMatrixShowIndices(Option<bool>),
    /// Set/clear the matrix viewport size override.
    SetMatrixSize(Option<TableSize>),
    /// Set/clear the matrix viewport offset override.
    SetMatrixOffset(Option<TableCoordinate>),
    /// Set/clear the unit formatting override.
    SetFormatUnits(Option<bool>),
    /// Set/clear the unit simplification override.
    SetSimplifyUnits(Option<bool>),
    /// Clear every per-region override (or reset worksheet formatting).
    ClearAll,
}

impl ResultFormatEdit {
    /// Apply this edit to a concrete worksheet-level [`ResultFormat`].
    pub fn apply_to_format(self, format: &mut ResultFormat) {
        match self {
            Self::SetNumberStyle(Some(value)) => format.number_style = value,
            Self::SetNumberStyle(None) => format.number_style = NumberStyle::General,
            Self::SetPrecision(Some(value)) => {
                format.precision = value.min(15);
            }
            Self::SetPrecision(None) => format.precision = 3,
            Self::SetTrailingZeros(Some(value)) => format.show_trailing_zeros = value,
            Self::SetTrailingZeros(None) => format.show_trailing_zeros = false,
            Self::SetENotation(Some(value)) => format.use_e_notation = value,
            Self::SetENotation(None) => format.use_e_notation = false,
            Self::SetMixedNumbers(Some(value)) => format.use_mixed_numbers = value,
            Self::SetMixedNumbers(None) => format.use_mixed_numbers = false,
            Self::SetRadix(Some(value)) => format.radix = value,
            Self::SetRadix(None) => format.radix = Radix::Decimal,
            Self::SetComplex(Some(value)) => format.complex_display = value,
            Self::SetComplex(None) => format.complex_display = ComplexDisplay::CartesianI,
            Self::SetExponentialThreshold(Some(value)) => {
                format.exponential_threshold = value.min(15);
            }
            Self::SetExponentialThreshold(None) => format.exponential_threshold = 3,
            Self::SetZeroThreshold(Some(value)) => {
                format.zero_threshold = value.min(307);
            }
            Self::SetZeroThreshold(None) => format.zero_threshold = 15,
            Self::SetComplexThreshold(Some(value)) => {
                format.complex_threshold = value.min(307);
            }
            Self::SetComplexThreshold(None) => format.complex_threshold = 10,
            Self::SetMatrixExpandNested(Some(value)) => {
                format.matrix.expand_nested_arrays = value;
            }
            Self::SetMatrixExpandNested(None) => {
                format.matrix.expand_nested_arrays = false;
            }
            Self::SetMatrixShowIndices(Some(value)) => {
                format.matrix.show_indices = value;
            }
            Self::SetMatrixShowIndices(None) => {
                format.matrix.show_indices = false;
            }
            Self::SetMatrixSize(Some(value)) => {
                format.matrix.size = TableSize::new(value.rows, value.columns);
            }
            Self::SetMatrixSize(None) => format.matrix.size = TableSize::default(),
            Self::SetMatrixOffset(Some(value)) => format.matrix.offset = value,
            Self::SetMatrixOffset(None) => format.matrix.offset = TableCoordinate::default(),
            Self::SetFormatUnits(Some(value)) => format.unit.format_units = value,
            Self::SetFormatUnits(None) => format.unit.format_units = true,
            Self::SetSimplifyUnits(Some(value)) => format.unit.simplify_units = value,
            Self::SetSimplifyUnits(None) => format.unit.simplify_units = true,
            Self::ClearAll => *format = ResultFormat::default(),
        }
    }

    /// Apply this edit to a per-region [`ResultFormatOverride`].
    pub fn apply_to_override(self, override_format: &mut ResultFormatOverride) {
        match self {
            Self::SetNumberStyle(value) => override_format.number_style = value,
            Self::SetPrecision(value) => {
                override_format.precision = value.map(|v| v.min(15));
            }
            Self::SetTrailingZeros(value) => override_format.show_trailing_zeros = value,
            Self::SetENotation(value) => override_format.use_e_notation = value,
            Self::SetMixedNumbers(value) => override_format.use_mixed_numbers = value,
            Self::SetRadix(value) => override_format.radix = value,
            Self::SetComplex(value) => override_format.complex_display = value,
            Self::SetExponentialThreshold(value) => {
                override_format.exponential_threshold = value.map(|v| v.min(15));
            }
            Self::SetZeroThreshold(value) => {
                override_format.zero_threshold = value.map(|v| v.min(307));
            }
            Self::SetComplexThreshold(value) => {
                override_format.complex_threshold = value.map(|v| v.min(307));
            }
            Self::SetMatrixExpandNested(value) => {
                let matrix = override_format
                    .matrix
                    .get_or_insert_with(MatrixFormatOverride::default);
                matrix.expand_nested_arrays = value;
            }
            Self::SetMatrixShowIndices(value) => {
                let matrix = override_format
                    .matrix
                    .get_or_insert_with(MatrixFormatOverride::default);
                matrix.show_indices = value;
            }
            Self::SetMatrixSize(value) => {
                let matrix = override_format
                    .matrix
                    .get_or_insert_with(MatrixFormatOverride::default);
                matrix.size = value.map(|size| TableSize::new(size.rows, size.columns));
            }
            Self::SetMatrixOffset(value) => {
                let matrix = override_format
                    .matrix
                    .get_or_insert_with(MatrixFormatOverride::default);
                matrix.offset = value;
            }
            Self::SetFormatUnits(value) => {
                let unit = override_format
                    .unit
                    .get_or_insert_with(UnitFormatOverride::default);
                unit.format_units = value;
            }
            Self::SetSimplifyUnits(value) => {
                let unit = override_format
                    .unit
                    .get_or_insert_with(UnitFormatOverride::default);
                unit.simplify_units = value;
            }
            Self::ClearAll => *override_format = ResultFormatOverride::default(),
        }
        if let Some(matrix) = &override_format.matrix
            && matrix.is_empty()
        {
            override_format.matrix = None;
        }
        if let Some(unit) = &override_format.unit
            && unit.is_empty()
        {
            override_format.unit = None;
        }
    }
}

/// Apply a [`ResultFormatEdit`] to `region_id`'s per-region override, or to
/// the worksheet-wide default when no region id is supplied.
pub fn apply_result_format_edit(
    worksheet: &mut Worksheet,
    region_id: Option<u64>,
    edit: ResultFormatEdit,
) {
    if let Some(region_id) = region_id
        && let Some(region) = worksheet.region_mut(region_id)
    {
        let mut override_format = region.result_format.clone().unwrap_or_default();
        edit.apply_to_override(&mut override_format);
        region.result_format = if override_format.is_empty() {
            None
        } else {
            Some(override_format)
        };
        return;
    }
    edit.apply_to_format(&mut worksheet.result_format);
}

/// Resolve the effective [`ResultFormat`] for a region.
pub fn effective_result_format(worksheet: &Worksheet, region_id: Option<u64>) -> ResultFormat {
    let base = worksheet.result_format;
    match region_id
        .and_then(|id| worksheet.region(id))
        .and_then(|region| region.result_format.as_ref())
    {
        Some(override_format) => base.apply_override(override_format),
        None => base,
    }
}

/// True when a result format differs from the Prime defaults.
pub fn is_custom_result_format(format: &ResultFormat) -> bool {
    *format != ResultFormat::default()
}

/// True when a region or the worksheet carries non-default formatting.
pub fn region_has_custom_format(worksheet: &Worksheet, region_id: u64) -> bool {
    is_custom_result_format(&worksheet.result_format)
        || worksheet
            .region(region_id)
            .and_then(|region| region.result_format.as_ref())
            .is_some_and(|override_format| !override_format.is_empty())
}

/// Convert a [`ResultFormat`] to the legacy core [`FormatOptions`] for
/// downstream helpers that still consume it.
pub fn to_legacy_format_options(format: &ResultFormat) -> FormatOptions {
    let mut opts = FormatOptions {
        significant_digits: format.precision.clamp(1, 15),
        show_units: format.unit.format_units,
        simplify_units: format.unit.simplify_units,
        unicode_exponents: true,
        complex_form: match format.complex_display {
            ComplexDisplay::CartesianI | ComplexDisplay::CartesianJ => ComplexForm::Rectangular,
            ComplexDisplay::PolarRadians
            | ComplexDisplay::PolarPiRadians
            | ComplexDisplay::PolarDegrees => ComplexForm::Polar,
        },
        ..FormatOptions::default()
    };
    match format.number_style {
        NumberStyle::General => {}
        NumberStyle::Decimal => {
            opts.fixed_decimals = Some(format.precision.min(15));
            opts.scientific = Some(false);
        }
        NumberStyle::Scientific => {
            opts.scientific = Some(true);
        }
        NumberStyle::Engineering => {
            opts.engineering = true;
        }
        NumberStyle::Fraction | NumberStyle::Percent => {}
    }
    opts
}

/// Build a layout box for a symbolic result string, attempting to parse the
/// canonical expression into a structured 2D layout.
pub fn symbolic_result_layout(
    result_text: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    if let Ok(statement) = mathcrab_parser::parse_statement(result_text)
        && let mathcrab_core::Statement::Evaluate(expr) = statement
    {
        let options = mathcrab_render::LayoutOptions::default();
        return mathcrab_render::layout_with_options(&expr, style, shaper, options);
    }
    text_box(result_text, style.font_size, TextStyle::NORMAL, shaper)
}

/// Build a worksheet-compatible [`ResultFormat`] from legacy core
/// [`FormatOptions`] (used when no per-region or worksheet override is set).
pub fn result_format_from_legacy_options(opts: &FormatOptions) -> ResultFormat {
    let mut fmt = ResultFormat {
        precision: opts.significant_digits.clamp(0, 15),
        unit: mathcrab_document::UnitFormat {
            format_units: opts.show_units,
            simplify_units: opts.simplify_units,
            fractional_unit_exponent: false,
        },
        ..ResultFormat::default()
    };
    if opts.scientific == Some(true) {
        fmt.number_style = NumberStyle::Scientific;
    } else if opts.engineering {
        fmt.number_style = NumberStyle::Engineering;
    } else if opts.fixed_decimals.is_some() || opts.scientific == Some(false) {
        fmt.number_style = NumberStyle::Decimal;
    }
    fmt.complex_display = match opts.complex_form {
        ComplexForm::Rectangular => ComplexDisplay::CartesianI,
        ComplexForm::Polar => ComplexDisplay::PolarDegrees,
    };
    fmt.unit.format_units = opts.show_units;
    fmt.unit.simplify_units = opts.simplify_units;
    fmt
}

/// Unit text with exponents as `^2` instead of in small raised digits.
pub(crate) fn plain_exponents(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut raised = false;
    for ch in text.chars() {
        let digit = "⁰¹²³⁴⁵⁶⁷⁸⁹⁻"
            .chars()
            .zip("0123456789-".chars())
            .find_map(|(small, digit)| (small == ch).then_some(digit));
        if digit.is_some() && !raised {
            out.push('^');
        }
        raised = digit.is_some();
        out.push(digit.unwrap_or(ch));
    }
    out
}

/// `(kg·m)/s^2` for `m·kg·s^-2`; any other text stays as it is.
fn unit_as_fraction(unit: &str) -> String {
    let (below, above): (Vec<&str>, Vec<&str>) =
        unit.split('·').partition(|factor| factor.contains("^-"));
    if below.is_empty() || unit.contains(['/', '(', ' ']) {
        return unit.to_string();
    }
    let below: Vec<String> = below
        .iter()
        .map(|factor| {
            let factor = factor.replace("^-", "^");
            factor.strip_suffix("^1").unwrap_or(&factor).to_string()
        })
        .collect();
    // The kilogram comes first, as in `kg·m`.
    let (mass, others): (Vec<&str>, Vec<&str>) = above
        .into_iter()
        .partition(|factor| factor.starts_with("kg"));
    let above = [mass, others].concat();
    let above = if above.is_empty() {
        "1".to_string()
    } else {
        above.join("·")
    };
    match below.as_slice() {
        [one] => format!("({above})/{one}"),
        many => format!("({above})/({})", many.join("·")),
    }
}

/// Construct a cancellation-friendly canonical source fragment for tests.
pub fn canonical_expr_text(expr: &Expr) -> String {
    match expr {
        Expr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
        } => format!(
            "{} + {}",
            canonical_expr_text(lhs),
            canonical_expr_text(rhs)
        ),
        _ => mathcrab_render::to_text(expr),
    }
}

/// Validate a matrix format's viewport (helper used by Ribbon controls).
pub fn matrix_format_from_override(base: &MatrixFormat, ov: &MatrixFormatOverride) -> MatrixFormat {
    ov.apply_to(base)
}

/// True when linear source ends with an explicit evaluation `=` operator
/// (rather than `:=`, `==`, `<=`, `>=`, `!=`, or a bare expression).
pub fn source_has_explicit_eval(source: &str) -> bool {
    let trimmed = source.trim_end();
    let Some(before) = trimmed.strip_suffix('=') else {
        return false;
    };
    !before.ends_with([':', '=', '<', '>', '!', '≠', '≤', '≥', '≡'])
}

/// Build a 2D typeset layout for a formatted result string.
///
/// Recognizes the formats produced by [`format_value_with_result_format`]:
/// decimal/radix numbers, scientific/engineering `a · 10ⁿ` (with crisp
/// superscript exponent), stacked fractions and mixed numbers (`1 1/4`),
/// complex/polar numbers, and trailing physical-unit suffixes (rendered in
/// Mathcad's bold-italic unit face).
pub fn formatted_result_layout(
    text: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let trimmed = text.trim();
    let trimmed = trimmed
        .strip_prefix('=')
        .map(str::trim_start)
        .unwrap_or(trimmed);
    if trimmed.is_empty() {
        return text_box("", style.font_size, TextStyle::NORMAL, shaper);
    }
    // Text stays as it is, even if there are units or operators in it.
    if trimmed.starts_with('"') {
        return text_box(trimmed, style.font_size, TextStyle::NORMAL, shaper);
    }
    // Parenthesized numeric core followed by a unit: `(2.207 · 10³) J`.
    if let Some(close) = matching_outer_paren(trimmed) {
        let inner_text = &trimmed[1..close];
        let rest = trimmed[close + 1..].trim();
        if !rest.is_empty() {
            let open = text_box("(", style.font_size, TextStyle::NORMAL, shaper);
            let inner = formatted_result_layout(inner_text, style, shaper);
            let close_box = text_box(")", style.font_size, TextStyle::NORMAL, shaper);
            let parens = row_box(vec![open, inner, close_box], Width::ZERO);
            let unit = formatted_unit_layout(rest, style, shaper);
            return row_box(vec![parens, unit], Width(em(style, 0.22)));
        }
    }
    // Scientific/engineering mantissa × 10ⁿ with optional unit suffix.
    if let Some((layout, consumed)) = parse_scientific_prefix(trimmed, style, shaper) {
        return attach_unit_suffix(layout, &trimmed[consumed..], style, shaper);
    }
    // Mixed number or stacked fraction with optional unit suffix.
    if let Some((layout, consumed)) = parse_fraction_prefix(trimmed, style, shaper) {
        return attach_unit_suffix(layout, &trimmed[consumed..], style, shaper);
    }
    // Complex cartesian or polar expression without outer parentheses.
    if is_complex_result_text(trimmed) {
        return formatted_complex_layout(trimmed, style, shaper);
    }
    // Plain number followed by a unit (`735.75 N`, `9.81 m/s²`).
    let number_end = trimmed
        .find(|ch: char| ch.is_whitespace())
        .unwrap_or(trimmed.len());
    let head = &trimmed[..number_end];
    let rest = trimmed[number_end..].trim();
    let head_layout = text_box(
        &normalize_math_minus(head),
        style.font_size,
        TextStyle::NORMAL,
        shaper,
    );
    if !rest.is_empty() && starts_like_unit(rest) {
        let unit = formatted_unit_layout(rest, style, shaper);
        return row_box(vec![head_layout, unit], Width(em(style, 0.22)));
    }
    if rest.is_empty() {
        head_layout
    } else {
        // Generic fallback: keep operators spaced and apply minus glyphs.
        formatted_generic_layout(trimmed, style, shaper)
    }
}

fn matching_outer_paren(text: &str) -> Option<usize> {
    if !text.starts_with('(') {
        return None;
    }
    let mut depth = 0i32;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn starts_like_unit(text: &str) -> bool {
    let first = text.chars().next();
    matches!(first, Some(ch) if ch.is_alphabetic() || matches!(ch, '°' | 'µ' | 'Ω' | '%'))
}

fn attach_unit_suffix(
    layout: LayoutBox,
    rest: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let rest = rest.trim();
    if rest.is_empty() {
        return layout;
    }
    if starts_like_unit(rest) {
        let unit = formatted_unit_layout(rest, style, shaper);
        return row_box(vec![layout, unit], Width(em(style, 0.22)));
    }
    // Percent / punctuation attached directly to the number.
    let suffix = text_box(rest, style.font_size, TextStyle::NORMAL, shaper);
    row_box(vec![layout, suffix], Width(em(style, 0.04)))
}

fn normalize_math_minus(text: &str) -> String {
    text.replace('-', "−")
}

fn em(style: &LayoutStyle, ratio: f32) -> f32 {
    if style.font_size.is_finite() {
        (style.font_size * ratio).max(0.0)
    } else {
        0.0
    }
}

fn is_superscript_char(ch: char) -> bool {
    matches!(
        ch,
        '⁻' | '⁺' | '⁰' | '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹'
    )
}

fn canonical_superscript(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        out.push(match ch {
            '⁻' => '−',
            '⁺' => '+',
            '⁰' => '0',
            '¹' => '1',
            '²' => '2',
            '³' => '3',
            '⁴' => '4',
            '⁵' => '5',
            '⁶' => '6',
            '⁷' => '7',
            '⁸' => '8',
            '⁹' => '9',
            other => other,
        });
    }
    out
}

fn parse_scientific_prefix(
    text: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> Option<(LayoutBox, usize)> {
    let (sep_at, sep_len) = ["· 10", "× 10", "·10", "×10"]
        .iter()
        .filter_map(|needle| text.find(needle).map(|at| (at, needle.len())))
        .min_by_key(|(at, _)| *at)?;
    let mantissa = text[..sep_at].trim();
    if mantissa.is_empty() || !mantissa.chars().any(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let after_sep = sep_at + sep_len;
    let mut end = after_sep;
    let mut exponent = String::new();
    if let Some(rest) = text.get(after_sep..) {
        let sup_len: usize = rest
            .char_indices()
            .take_while(|(_, ch)| is_superscript_char(*ch))
            .map(|(idx, ch)| idx + ch.len_utf8())
            .last()
            .unwrap_or(0);
        if sup_len > 0 {
            exponent = canonical_superscript(&rest[..sup_len]);
            end = after_sep + sup_len;
        } else if let Some(rest2) = rest.strip_prefix('^') {
            let digits_len = rest2
                .char_indices()
                .take_while(|(_, ch)| ch.is_ascii_digit() || *ch == '-' || *ch == '+')
                .map(|(idx, ch)| idx + ch.len_utf8())
                .last()
                .unwrap_or(0);
            exponent = normalize_math_minus(&rest2[..digits_len]);
            end = after_sep + 1 + digits_len;
        } else if rest.starts_with("E+") || rest.starts_with("E-") {
            // E notation rendered as mantissa × 10ⁿ for consistency.
            exponent = normalize_math_minus(&rest[1..4]);
            end = after_sep + 4;
        }
    }
    let mantissa_box = text_box(
        &normalize_math_minus(mantissa),
        style.font_size,
        TextStyle::NORMAL,
        shaper,
    );
    let dot = text_box("·", style.font_size, TextStyle::BOLD, shaper);
    let base_ten = text_box("10", style.font_size, TextStyle::NORMAL, shaper);
    let power = if exponent.is_empty() {
        base_ten
    } else {
        let script_size = style.font_size * style.script_scale;
        let script = text_box(&exponent, script_size, TextStyle::NORMAL, shaper);
        layout_superscript(base_ten, script, style)
    };
    let layout = row_box(vec![mantissa_box, dot, power], Width(em(style, 0.10)));
    Some((layout, end))
}

fn parse_fraction_prefix(
    text: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> Option<(LayoutBox, usize)> {
    let start = 0usize;
    let (mut idx, negative) = if text.starts_with('-') || text.starts_with('−') {
        let ch_len = text.chars().next()?.len_utf8();
        (ch_len, true)
    } else {
        (start, false)
    };
    let whole_start = idx;
    let first_len = text[idx..]
        .char_indices()
        .take_while(|(_, ch)| ch.is_ascii_digit())
        .map(|(i, ch)| i + ch.len_utf8())
        .last()
        .unwrap_or(0);
    if first_len == 0 {
        return None;
    }
    idx += first_len;
    let first_digits = &text[whole_start..idx];
    // Simple fraction `num/den`.
    if text[idx..].starts_with('/') {
        let den_start = idx + 1;
        let den_len = text[den_start..]
            .char_indices()
            .take_while(|(_, ch)| ch.is_ascii_digit())
            .map(|(i, ch)| i + ch.len_utf8())
            .last()
            .unwrap_or(0);
        if den_len == 0 {
            return None;
        }
        let den = &text[den_start..den_start + den_len];
        let frac = layout_fraction(
            text_box(first_digits, style.font_size, TextStyle::NORMAL, shaper),
            text_box(den, style.font_size, TextStyle::NORMAL, shaper),
            style,
        );
        let layout = if negative {
            let sign = text_box("−", style.font_size, TextStyle::NORMAL, shaper);
            row_box(vec![sign, frac], Width(em(style, 0.02)))
        } else {
            frac
        };
        return Some((layout, den_start + den_len));
    }
    // Mixed number `whole num/den`.
    if text[idx..].starts_with(' ') {
        let num_start = idx + 1;
        let num_len = text[num_start..]
            .char_indices()
            .take_while(|(_, ch)| ch.is_ascii_digit())
            .map(|(i, ch)| i + ch.len_utf8())
            .last()
            .unwrap_or(0);
        if num_len == 0 {
            return None;
        }
        let slash = num_start + num_len;
        if !text[slash..].starts_with('/') {
            return None;
        }
        let den_start = slash + 1;
        let den_len = text[den_start..]
            .char_indices()
            .take_while(|(_, ch)| ch.is_ascii_digit())
            .map(|(i, ch)| i + ch.len_utf8())
            .last()
            .unwrap_or(0);
        if den_len == 0 {
            return None;
        }
        let num = &text[num_start..slash];
        let den = &text[den_start..den_start + den_len];
        let whole_box = text_box(first_digits, style.font_size, TextStyle::NORMAL, shaper);
        let frac = layout_fraction(
            text_box(num, style.font_size, TextStyle::NORMAL, shaper),
            text_box(den, style.font_size, TextStyle::NORMAL, shaper),
            style,
        );
        let core = row_box(vec![whole_box, frac], Width(em(style, 0.10)));
        let layout = if negative {
            let sign = text_box("−", style.font_size, TextStyle::NORMAL, shaper);
            row_box(vec![sign, core], Width(em(style, 0.02)))
        } else {
            core
        };
        return Some((layout, den_start + den_len));
    }
    None
}

fn is_complex_result_text(text: &str) -> bool {
    text.contains(" + ")
        || text.contains(" - ")
        || text.contains(" − ")
        || text.contains("∠")
        || text.ends_with('i')
        || text.ends_with('j')
}

fn formatted_complex_layout(text: &str, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    // Split out operators while preserving `i`/`j` and `π` styling.
    let mut parts: Vec<(String, bool)> = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if (ch == '+' || ch == '-' || ch == '∠') && !current.trim().is_empty() {
            parts.push((current.trim().to_string(), false));
            current.clear();
            parts.push((
                if ch == '-' {
                    "−".into()
                } else {
                    ch.to_string()
                },
                true,
            ));
            index += 1;
            if index < chars.len() && chars[index] == ' ' {
                index += 1;
            }
            continue;
        }
        current.push(ch);
        index += 1;
    }
    if !current.trim().is_empty() {
        parts.push((current.trim().to_string(), false));
    }
    let mut children = Vec::new();
    for (part, is_op) in parts {
        if is_op {
            children.push(text_box(&part, style.font_size, TextStyle::NORMAL, shaper));
        } else if part == "i" || part == "j" {
            children.push(text_box(&part, style.font_size, TextStyle::ITALIC, shaper));
        } else if part == "π" {
            children.push(text_box(
                &part,
                style.font_size,
                TextStyle::BOLD_ITALIC,
                shaper,
            ));
        } else {
            // Handle suffixes like `4i`, `2j`, `π/4`, `°`.
            if (part.ends_with('i') || part.ends_with('j'))
                && part.len() > 1
                && part[..part.len() - 1]
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '.')
            {
                let (num, suffix) = part.split_at(part.len() - 1);
                children.push(row_box(
                    vec![
                        text_box(num, style.font_size, TextStyle::NORMAL, shaper),
                        text_box(suffix, style.font_size, TextStyle::ITALIC, shaper),
                    ],
                    Width::ZERO,
                ));
            } else if let Some((num, den)) = part.split_once('/') {
                let frac = layout_fraction(
                    text_box(num, style.font_size, TextStyle::NORMAL, shaper),
                    text_box(den, style.font_size, TextStyle::NORMAL, shaper),
                    style,
                );
                children.push(frac);
            } else {
                children.push(text_box(
                    &normalize_math_minus(&part),
                    style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                ));
            }
        }
    }
    if children.is_empty() {
        text_box(
            &normalize_math_minus(text),
            style.font_size,
            TextStyle::NORMAL,
            shaper,
        )
    } else {
        row_box(children, Width(em(style, style.operator_gap)))
    }
}

fn formatted_generic_layout(text: &str, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    let mut children = Vec::new();
    for token in text.split_whitespace() {
        children.push(text_box(
            &normalize_math_minus(token),
            style.font_size,
            TextStyle::NORMAL,
            shaper,
        ));
    }
    if children.is_empty() {
        text_box("", style.font_size, TextStyle::NORMAL, shaper)
    } else {
        row_box(children, Width(em(style, style.operator_gap)))
    }
}

fn formatted_unit_layout(text: &str, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    if let Some(layout) =
        structured_unit_layout(&unit_as_fraction(&plain_exponents(text)), style, shaper)
    {
        return layout;
    }
    let mut children: Vec<LayoutBox> = Vec::new();
    let mut token = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    let flush = |token: &mut String, children: &mut Vec<LayoutBox>, exponent: Option<String>| {
        let base = std::mem::take(token).trim().to_string();
        if base.is_empty() {
            return;
        }
        let base_box = text_box(&base, style.font_size, TextStyle::BOLD_ITALIC, shaper);
        if let Some(exp) = exponent {
            let script = text_box(
                &exp,
                style.font_size * style.script_scale,
                TextStyle::NORMAL,
                shaper,
            );
            children.push(layout_superscript(base_box, script, style));
        } else {
            children.push(base_box);
        }
    };
    while index < chars.len() {
        let ch = chars[index];
        if is_superscript_char(ch) {
            let mut exp = String::new();
            while index < chars.len() && is_superscript_char(chars[index]) {
                exp.push(chars[index]);
                index += 1;
            }
            let base = token.trim().to_string();
            token.clear();
            if !base.is_empty() {
                let base_box = text_box(&base, style.font_size, TextStyle::BOLD_ITALIC, shaper);
                let script = text_box(
                    &canonical_superscript(&exp),
                    style.font_size * style.script_scale,
                    TextStyle::NORMAL,
                    shaper,
                );
                children.push(layout_superscript(base_box, script, style));
            }
            continue;
        }
        if ch == '^' {
            index += 1;
            let mut exp = String::new();
            while index < chars.len()
                && (chars[index].is_ascii_digit() || chars[index] == '-' || chars[index] == '+')
            {
                exp.push(chars[index]);
                index += 1;
            }
            flush(&mut token, &mut children, Some(normalize_math_minus(&exp)));
            continue;
        }
        if ch == '/' || ch == '·' || ch == '*' {
            flush(&mut token, &mut children, None);
            let glyph = if ch == '/' { "/" } else { "·" };
            children.push(text_box(glyph, style.font_size, TextStyle::NORMAL, shaper));
            index += 1;
            continue;
        }
        if ch.is_whitespace() {
            flush(&mut token, &mut children, None);
            index += 1;
            continue;
        }
        token.push(ch);
        index += 1;
    }
    flush(&mut token, &mut children, None);
    if children.is_empty() {
        text_box(text, style.font_size, TextStyle::BOLD_ITALIC, shaper)
    } else if children.len() == 1 {
        children.pop().unwrap()
    } else {
        row_box(children, Width(em(style, 0.05)))
    }
}

fn row_box(children: Vec<LayoutBox>, gap: Width) -> LayoutBox {
    let gap = Width(if gap.0.is_finite() {
        gap.0.max(0.0)
    } else {
        0.0
    });
    let metrics = row_metrics(
        &children.iter().map(LayoutBox::metrics).collect::<Vec<_>>(),
        gap.0,
        0.0,
    );
    LayoutBox::Row(Row {
        metrics,
        children,
        gap,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{Matrix, Number};
    use mathcrab_render::DeterministicShaper;

    #[test]
    fn percent_unit_override_scales_by_one_hundred_and_rounds_like_prime() {
        let fmt = ResultFormat::default();
        let number = |value| Value::Number(Number::real(value).unwrap());
        assert_eq!(
            format_value_in_unit_with_result_format(&number(0.8310157), "%", &fmt).unwrap(),
            "83.102 %"
        );
        assert_eq!(
            format_value_in_unit_with_result_format(&number(0.997985), "%", &fmt).unwrap(),
            "99.799 %"
        );
        // Core formatting agrees for exported HTML/RTF and CLI output.
        let core_opts = mathcrab_core::FormatOptions {
            fixed_decimals: Some(3),
            ..Default::default()
        };
        assert_eq!(
            mathcrab_core::format_value_in_unit(&number(0.8310157), "%", &core_opts).unwrap(),
            "83.102 %"
        );
    }

    #[test]
    fn number_styles_and_precision() {
        let mut fmt = ResultFormat {
            number_style: NumberStyle::Decimal,
            precision: 2,
            show_trailing_zeros: false,
            ..ResultFormat::default()
        };
        assert_eq!(format_real_with_format(std::f64::consts::PI, &fmt), "3.14");
        fmt.show_trailing_zeros = true;
        assert_eq!(format_real_with_format(3.0, &fmt), "3.00");
        fmt.number_style = NumberStyle::Scientific;
        fmt.precision = 3;
        fmt.show_trailing_zeros = false;
        let sci = format_real_with_format(12345.0, &fmt);
        assert_eq!(sci, "1.235 · 10⁴");
        fmt.use_e_notation = true;
        let e = format_real_with_format(12345.0, &fmt);
        assert_eq!(e, "1.235E+004");
        fmt.number_style = NumberStyle::Engineering;
        fmt.use_e_notation = false;
        let eng = format_real_with_format(12345.0, &fmt);
        assert_eq!(eng, "12.345 · 10³");
        fmt.precision = 2;
        fmt.show_trailing_zeros = true;
        assert_eq!(format_real_with_format(12345.0, &fmt), "12.35 · 10³");
        // Negative exponents use Unicode superscript minus/digits like
        // Prime's TickmarkFormatterHelper.Exponent.
        fmt.show_trailing_zeros = false;
        assert_eq!(format_real_with_format(0.00456, &fmt), "4.56 · 10⁻³");
        fmt.number_style = NumberStyle::Scientific;
        fmt.precision = 3;
        assert_eq!(format_real_with_format(12345.0, &fmt), "1.235 · 10⁴");
        assert_eq!(format_real_with_format(0.000123, &fmt), "1.23 · 10⁻⁴");
        // Prime emits `· 10` without an exponent glyph for exponent 1.
        fmt.precision = 2;
        assert_eq!(format_real_with_format(12.3, &fmt), "1.23 · 10");
        fmt.number_style = NumberStyle::Percent;
        fmt.precision = 1;
        let pct = format_real_with_format(0.125, &fmt);
        assert_eq!(pct, "12.5%");
    }

    #[test]
    fn prime_half_away_from_zero_rounding_and_trailing_zeros() {
        // Mathcad Prime uses .NET custom numeric format rounding on the
        // shortest decimal representation: midpoints round away from zero.
        let mut fmt = ResultFormat {
            number_style: NumberStyle::Decimal,
            precision: 1,
            show_trailing_zeros: false,
            ..ResultFormat::default()
        };
        assert_eq!(format_real_with_format(1.25, &fmt), "1.3");
        assert_eq!(format_real_with_format(-1.25, &fmt), "-1.3");
        assert_eq!(format_real_with_format(2.25, &fmt), "2.3");
        fmt.precision = 0;
        assert_eq!(format_real_with_format(2.5, &fmt), "3");
        assert_eq!(format_real_with_format(-2.5, &fmt), "-3");
        fmt.precision = 2;
        assert_eq!(format_real_with_format(0.125, &fmt), "0.13");
        fmt.precision = 3;
        assert_eq!(format_real_with_format(1.2345, &fmt), "1.235");
        assert_eq!(format_real_with_format(12.345, &fmt), "12.345");
        fmt.precision = 2;
        assert_eq!(format_real_with_format(12.345, &fmt), "12.35");
        assert_eq!(format_real_with_format(9.995, &fmt), "10");
        fmt.show_trailing_zeros = true;
        assert_eq!(format_real_with_format(0.0, &fmt), "0.00");
        assert_eq!(format_real_with_format(3.0, &fmt), "3.00");
        fmt.show_trailing_zeros = false;
        assert_eq!(format_real_with_format(-0.0001, &fmt), "0");
    }

    #[test]
    fn fraction_and_mixed_numbers() {
        let mut fmt = ResultFormat {
            number_style: NumberStyle::Fraction,
            use_mixed_numbers: false,
            ..ResultFormat::default()
        };
        assert_eq!(format_real_with_format(0.75, &fmt), "3/4");
        assert_eq!(format_real_with_format(-1.5, &fmt), "-3/2");
        fmt.use_mixed_numbers = true;
        assert_eq!(format_real_with_format(1.25, &fmt), "1 1/4");
        assert_eq!(format_real_with_format(-2.5, &fmt), "-2 1/2");
        assert_eq!(format_real_with_format(3.0, &fmt), "3");
    }

    #[test]
    fn radix_switching_formats_integers() {
        let mut fmt = ResultFormat {
            radix: Radix::Hexadecimal,
            ..ResultFormat::default()
        };
        assert_eq!(format_real_with_format(255.0, &fmt), "0ffh");
        fmt.radix = Radix::Binary;
        assert_eq!(format_real_with_format(10.0, &fmt), "1010b");
        fmt.radix = Radix::Octal;
        assert_eq!(format_real_with_format(64.0, &fmt), "100o");
        assert_eq!(format_radix_integer(-16, Radix::Hexadecimal), "-10h");
        assert_eq!(format_radix_integer(-10, Radix::Hexadecimal), "-0ah");
        assert_eq!(format_radix_integer(0, Radix::Binary), "0b");
        fmt.radix = Radix::Hexadecimal;
        assert_eq!(format_real_with_format(255.5, &fmt), "0ff.8h");
        assert_eq!(format_real_with_format(-10.0625, &fmt), "-0a.1h");
        assert_eq!(format_real_with_format(15.999_999_9, &fmt), "10h");
    }

    #[test]
    fn complex_display_styles_and_thresholds() {
        let mut fmt = ResultFormat {
            complex_display: ComplexDisplay::CartesianI,
            zero_threshold: 15,
            complex_threshold: 10,
            ..ResultFormat::default()
        };
        let z = Number::complex(3.0, 4.0).unwrap();
        assert_eq!(format_number_with_format(z, &fmt), "3 + 4i");
        fmt.complex_display = ComplexDisplay::CartesianJ;
        assert_eq!(format_number_with_format(z, &fmt), "3 + 4j");
        fmt.complex_display = ComplexDisplay::PolarDegrees;
        let polar = format_number_with_format(z, &fmt);
        assert!(polar.contains("5") && polar.contains("∠") && polar.contains('°'));
        fmt.complex_display = ComplexDisplay::PolarPiRadians;
        let pi_polar = format_number_with_format(Number::complex(0.0, 1.0).unwrap(), &fmt);
        assert!(pi_polar.contains("∠") && pi_polar.contains('π'));
        // Complex threshold suppresses negligible imaginary part.
        fmt.complex_display = ComplexDisplay::CartesianI;
        fmt.complex_threshold = 3;
        let tiny_imag = Number::complex(500.0, 1e-6).unwrap();
        assert_eq!(format_number_with_format(tiny_imag, &fmt), "500");
    }

    #[test]
    fn zero_threshold_rounds_tiny_values_to_zero() {
        let fmt = ResultFormat {
            zero_threshold: 3,
            ..ResultFormat::default()
        };
        assert_eq!(format_real_with_format(1e-4, &fmt), "0");
        assert_ne!(format_real_with_format(1e-2, &fmt), "0");
    }

    #[test]
    fn matrix_result_formats_cells_indices_and_viewport() {
        let values = vec![
            Value::Number(Number::real(1.0).unwrap()),
            Value::Number(Number::real(2.0).unwrap()),
            Value::Number(Number::real(3.0).unwrap()),
            Value::Number(Number::real(4.0).unwrap()),
        ];
        let matrix = Value::Matrix(Matrix::new(2, 2, values).unwrap());
        let mut fmt = ResultFormat::default();
        let grid = FormattedMatrix::from_value(&matrix, &fmt).unwrap();
        assert_eq!(grid.rows, 2);
        assert_eq!(grid.cols, 2);
        assert_eq!(grid.flat_text(), "[1, 2; 3, 4]");
        fmt.matrix.show_indices = true;
        fmt.matrix.size = TableSize::new(2, 2);
        let grid = FormattedMatrix::from_value(&matrix, &fmt).unwrap();
        assert!(grid.show_indices);
        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();
        let layout = grid.to_layout(&style, &shaper);
        let LayoutBox::Matrix(outer) = layout else {
            panic!("expected indexed matrix composite");
        };
        // Row 0 is the column-heading strip; row 1 holds the bracketed grid.
        assert_eq!(outer.rows.len(), 2);
        let LayoutBox::Row(main_row) = &outer.rows[1][0] else {
            panic!("expected row-heading + bracket row");
        };
        assert!(matches!(&main_row.children[0], LayoutBox::Matrix(_)));
        let LayoutBox::Row(bracket_row) = &main_row.children[1] else {
            panic!("expected bracket row");
        };
        let LayoutBox::Matrix(grid_matrix) = &bracket_row.children[1] else {
            panic!("expected bracketed cell grid");
        };
        assert_eq!(grid_matrix.rows.len(), 2);
        assert_eq!(grid_matrix.rows[0].len(), 2);
        // Indices live outside the brackets, are muted, use font_size - 2,
        // and column indices are rotated -90 degrees.
        let mut headings = Vec::new();
        fn collect_headings(node: &LayoutBox, out: &mut Vec<(String, f32, bool, f32)>) {
            match node {
                LayoutBox::Text(text) if text.muted => {
                    out.push((
                        text.text.to_string(),
                        text.font_size,
                        text.muted,
                        text.rotation_deg,
                    ));
                }
                LayoutBox::Row(row) => {
                    for child in &row.children {
                        collect_headings(child, out);
                    }
                }
                LayoutBox::Matrix(matrix) => {
                    for row in &matrix.rows {
                        for cell in row {
                            collect_headings(cell, out);
                        }
                    }
                }
                _ => {}
            }
        }
        collect_headings(&outer.rows[1][0], &mut headings);
        let row_headings: Vec<_> = headings
            .iter()
            .filter(|(_, _, _, rotation)| rotation.abs() < 1e-6)
            .collect();
        assert_eq!(row_headings.len(), 2, "row headings: {row_headings:?}");
        assert!(
            row_headings
                .iter()
                .all(|(_, size, muted, _)| *size == 10.0 && *muted)
        );
        assert_eq!(row_headings[0].0, "0");
        assert_eq!(row_headings[1].0, "1");
        let mut column_headings = Vec::new();
        collect_headings(&outer.rows[0][0], &mut column_headings);
        assert_eq!(column_headings.len(), 2);
        assert!(
            column_headings
                .iter()
                .all(|(_, size, muted, rotation)| *size == 10.0
                    && *muted
                    && (*rotation + 90.0).abs() < 1e-6),
            "column headings: {column_headings:?}"
        );
        // The grid itself contains only cells (indices are not inside brackets).
        let grid_texts: Vec<&str> = grid_matrix
            .rows
            .iter()
            .flatten()
            .filter_map(|cell| match cell {
                LayoutBox::Text(text) => Some(text.text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(grid_texts, vec!["1", "2", "3", "4"]);
    }

    #[test]
    fn override_edits_apply_per_region_or_worksheet() {
        let mut ws = Worksheet::new("fmt");
        let id = ws.add(
            mathcrab_document::Position::default(),
            mathcrab_document::RegionKind::Math(mathcrab_core::Statement::Evaluate(Expr::Number(
                1.0,
            ))),
        );
        apply_result_format_edit(
            &mut ws,
            Some(id),
            ResultFormatEdit::SetRadix(Some(Radix::Hexadecimal)),
        );
        apply_result_format_edit(&mut ws, Some(id), ResultFormatEdit::SetPrecision(Some(2)));
        let region = ws.region(id).unwrap();
        assert_eq!(
            region.result_format.as_ref().unwrap().radix,
            Some(Radix::Hexadecimal)
        );
        assert_eq!(region.result_format.as_ref().unwrap().precision, Some(2));
        assert_eq!(ws.result_format, ResultFormat::for_new_worksheets());
        let effective = effective_result_format(&ws, Some(id));
        assert_eq!(effective.radix, Radix::Hexadecimal);
        assert_eq!(effective.precision, 2);

        apply_result_format_edit(&mut ws, Some(id), ResultFormatEdit::ClearAll);
        assert!(ws.region(id).unwrap().result_format.is_none());

        apply_result_format_edit(
            &mut ws,
            None,
            ResultFormatEdit::SetNumberStyle(Some(NumberStyle::Engineering)),
        );
        assert_eq!(ws.result_format.number_style, NumberStyle::Engineering);
        apply_result_format_edit(&mut ws, None, ResultFormatEdit::ClearAll);
        assert_eq!(ws.result_format, ResultFormat::default());
    }

    #[test]
    fn identifier_label_styles_are_distinct() {
        let styles: Vec<TextStyle> = IdentifierLabel::ALL
            .iter()
            .map(|label| label.text_style())
            .collect();
        assert!(styles.contains(&TextStyle::ITALIC));
        assert!(styles.contains(&TextStyle::BOLD));
        assert!(styles.contains(&TextStyle::BOLD_ITALIC));
        assert_eq!(
            auto_label("π", LabelContext::Identifier("π")),
            IdentifierLabel::Constant
        );
        assert_eq!(
            auto_label("if", LabelContext::Identifier("if")),
            IdentifierLabel::Keyword
        );
    }

    #[test]
    fn symbolic_result_layout_parses_canonical_text() {
        let style = LayoutStyle::default();
        let shaper = DeterministicShaper::default();
        let layout = symbolic_result_layout("x^3 + 3*x^2 + 3*x + 1", &style, &shaper);
        assert!(layout.width().0 > 0.0);
    }

    #[test]
    fn default_general_format_matches_prime_thresholds_and_decimal_places() {
        let fmt = ResultFormat::default();
        assert_eq!(fmt.precision, 3);
        assert_eq!(fmt.exponential_threshold, 3);
        assert_eq!(format_real_with_format(735.75, &fmt), "735.75");
        assert_eq!(format_real_with_format(-735.75, &fmt), "-735.75");
        assert_eq!(format_real_with_format(2207.0, &fmt), "2.207 · 10³");
        assert_eq!(format_real_with_format(-2207.0, &fmt), "-2.207 · 10³");
        assert_eq!(format_real_with_format(999.9, &fmt), "999.9");
        assert_eq!(format_real_with_format(1000.0, &fmt), "1 · 10³");
        assert_eq!(format_real_with_format(0.01, &fmt), "0.01");
        assert_eq!(format_real_with_format(0.009, &fmt), "9 · 10⁻³");
        assert_eq!(format_real_with_format(1.23456, &fmt), "1.235");

        // Decimal style never switches to scientific at the threshold.
        let decimal = ResultFormat {
            number_style: NumberStyle::Decimal,
            ..fmt
        };
        assert_eq!(format_real_with_format(2207.0, &decimal), "2207");
        assert_eq!(format_real_with_format(735.75, &decimal), "735.75");

        // Scientific and engineering precision counts decimal places of the
        // mantissa, matching Prime's `0.###` mantissa format string.
        let scientific = ResultFormat {
            number_style: NumberStyle::Scientific,
            ..fmt
        };
        assert_eq!(format_real_with_format(2207.0, &scientific), "2.207 · 10³");
        assert_eq!(format_real_with_format(735.75, &scientific), "7.358 · 10²");
        let engineering = ResultFormat {
            number_style: NumberStyle::Engineering,
            ..fmt
        };
        assert_eq!(format_real_with_format(735.75, &engineering), "735.75");
        assert_eq!(format_real_with_format(2207.0, &engineering), "2.207 · 10³");
        assert_eq!(
            format_real_with_format(0.00456, &engineering),
            "4.56 · 10⁻³"
        );

        // Prime treats exponential threshold 0 as 1: scientific for
        // |v| < 1 or |v| >= base.
        let threshold_zero = ResultFormat {
            exponential_threshold: 0,
            ..fmt
        };
        assert_eq!(format_real_with_format(0.5, &threshold_zero), "5 · 10⁻¹");
        assert_eq!(format_real_with_format(5.0, &threshold_zero), "5");
        assert_eq!(format_real_with_format(10.0, &threshold_zero), "1 · 10");
    }

    #[test]
    fn matrix_fraction_formatting_uses_exact_values() {
        let values = vec![
            Value::Number(Number::real(-2.0 / 3.0).unwrap()),
            Value::Number(Number::real(-4.0 / 3.0).unwrap()),
            Value::Number(Number::real(1.0 / 6.0).unwrap()),
            Value::Number(Number::real(5.0 / 4.0).unwrap()),
        ];
        let matrix = Value::Matrix(Matrix::new(2, 2, values).unwrap());
        let mut fmt = ResultFormat {
            number_style: NumberStyle::Fraction,
            // Precision must not round the exact f64 before rational conversion.
            precision: 2,
            ..ResultFormat::default()
        };
        let grid = FormattedMatrix::from_value(&matrix, &fmt).unwrap();
        assert_eq!(grid.flat_text(), "[-2/3, -4/3; 1/6, 5/4]");
        assert_eq!(format_real_with_format(-2.0 / 3.0, &fmt), "-2/3");
        assert_eq!(format_real_with_format(-4.0 / 3.0, &fmt), "-4/3");
        assert_eq!(format_real_with_format(1.0 / 6.0, &fmt), "1/6");

        fmt.use_mixed_numbers = true;
        let grid = FormattedMatrix::from_value(&matrix, &fmt).unwrap();
        assert_eq!(grid.flat_text(), "[-2/3, -1 1/3; 1/6, 1 1/4]");
        assert_eq!(format_real_with_format(-2.0 / 3.0, &fmt), "-2/3");
        assert_eq!(format_real_with_format(-4.0 / 3.0, &fmt), "-1 1/3");
        assert_eq!(format_real_with_format(5.0 / 4.0, &fmt), "1 1/4");
    }

    #[test]
    fn matrix_general_cells_use_active_result_format_precision() {
        let values = vec![
            Value::Number(Number::real(1.0 / 3.0).unwrap()),
            Value::Number(Number::real(2207.0).unwrap()),
            Value::Number(Number::real(735.75).unwrap()),
            Value::Number(Number::real(2.0).unwrap()),
        ];
        let matrix = Value::Matrix(Matrix::new(2, 2, values).unwrap());
        let fmt = ResultFormat::default();
        let grid = FormattedMatrix::from_value(&matrix, &fmt).unwrap();
        assert_eq!(grid.flat_text(), "[0.333, 2.207 · 10³; 735.75, 2]");

        let override_fmt = ResultFormat {
            precision: 1,
            number_style: NumberStyle::Decimal,
            ..fmt
        };
        let grid = FormattedMatrix::from_value(&matrix, &override_fmt).unwrap();
        assert_eq!(grid.flat_text(), "[0.3, 2207; 735.8, 2]");
    }

    #[test]
    fn inner_arrays_are_drawn_in_full_or_as_their_size() {
        let inner = Value::vector(vec![Value::Number(Number::Real(1.0)); 2]).unwrap();
        let outer = Value::vector(vec![inner, Value::Undefined]).unwrap();
        let shaper = mathcrab_render::DeterministicShaper::default();
        let layout = |format: &ResultFormat| {
            let grid = FormattedMatrix::from_value(&outer, format).unwrap();
            assert_eq!(grid.flat_text(), "[[1; 1]; NaN]");
            format!("{:?}", grid.to_layout(&LayoutStyle::default(), &shaper))
        };
        assert!(layout(&ResultFormat::default()).contains("[2×1]"));
        assert!(!layout(&ResultFormat::for_new_worksheets()).contains("[2×1]"));
    }

    #[test]
    fn text_in_a_result_is_not_a_formula() {
        for text in ["\"(-) Avg\"", "\"Level of A\"", "\"2 m - 3\""] {
            let layout = formatted_result_layout(
                text,
                &LayoutStyle::default(),
                &mathcrab_render::DeterministicShaper::default(),
            );
            let LayoutBox::Text(found) = layout else {
                panic!("{text}: {layout:?}");
            };
            assert_eq!(found.text, text);
            assert_eq!(found.style, TextStyle::NORMAL);
        }
    }

    #[test]
    fn formatted_result_layout_typesets_scientific_fractions_and_units() {
        let style = LayoutStyle::default();
        let shaper = mathcrab_render::DeterministicShaper::default();
        fn has(node: &LayoutBox, pred: &dyn Fn(&LayoutBox) -> bool) -> bool {
            if pred(node) {
                return true;
            }
            match node {
                LayoutBox::Row(row) => row.children.iter().any(|child| has(child, pred)),
                LayoutBox::Fraction(fraction) => {
                    has(&fraction.numerator, pred) || has(&fraction.denominator, pred)
                }
                LayoutBox::Superscript(script) => {
                    has(&script.base, pred) || has(&script.script, pred)
                }
                LayoutBox::Subscript(script) => {
                    has(&script.base, pred) || has(&script.script, pred)
                }
                LayoutBox::Radical(radical) => {
                    radical
                        .index
                        .as_deref()
                        .is_some_and(|index| has(index, pred))
                        || has(&radical.radicand, pred)
                }
                LayoutBox::Matrix(matrix) => {
                    matrix.rows.iter().flatten().any(|cell| has(cell, pred))
                }
                LayoutBox::Text(_)
                | LayoutBox::Accent(_)
                | LayoutBox::Derivative(_)
                | LayoutBox::Integral(_)
                | LayoutBox::BigOperator(_)
                | LayoutBox::Limit(_)
                | LayoutBox::Program(_)
                | LayoutBox::Symbolic(_) => false,
            }
        }

        let sci = formatted_result_layout("(2.207 · 10³) J", &style, &shaper);
        assert!(has(&sci, &|node| matches!(node, LayoutBox::Superscript(_))));
        assert!(has(&sci, &|node| matches!(
            node,
            LayoutBox::Text(text)
                if text.text == "J" && text.style == TextStyle::BOLD_ITALIC
        )));
        assert!(has(&sci, &|node| matches!(
            node,
            LayoutBox::Text(text) if text.text == "("
        )));

        let fraction = formatted_result_layout("3/8", &style, &shaper);
        assert!(matches!(fraction, LayoutBox::Fraction(_)));

        let mixed = formatted_result_layout("1 1/4", &style, &shaper);
        assert!(has(&mixed, &|node| matches!(node, LayoutBox::Fraction(_))));
        assert!(has(&mixed, &|node| matches!(
            node,
            LayoutBox::Text(text) if text.text == "1"
        )));

        let negative = formatted_result_layout("-2/3", &style, &shaper);
        assert!(has(&negative, &|node| matches!(
            node,
            LayoutBox::Fraction(_)
        )));
        assert!(has(&negative, &|node| matches!(
            node,
            LayoutBox::Text(text) if text.text == "−"
        )));

        assert!(source_has_explicit_eval("3/4 ="));
        assert!(!source_has_explicit_eval("3/4"));
        assert!(!source_has_explicit_eval("x := 4"));
        assert!(!source_has_explicit_eval("x == 4"));
    }
}
