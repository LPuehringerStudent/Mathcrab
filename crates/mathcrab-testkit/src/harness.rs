//! Reusable validation harness helpers with rich deterministic failures.
//!
//! Every `check_*` helper returns `Result<T, Failure>`. A [`Failure`] carries
//! the seed, caller context, offending source/document (when available) and a
//! concrete diagnostic, so property tests over generated corpora report enough
//! state to reproduce a failing case. The helpers also wrap execution in
//! `catch_unwind` so a panic in parser/core/document/render code is reported as
//! a structured failure instead of losing the seed/source context.
//!
//! Use [`expect_valid`] (or the `assert_*` wrappers) at test call sites to turn
//! a failure into a test panic with the full diagnostic.

use std::any::Any;
use std::fmt;

use mathcrab_core::{
    ComplexForm, Environment, Expr, FormatOptions, MAX_CALL_DEPTH, Statement, Value, ValueError,
    format_value,
};
use mathcrab_document::{
    RegionKind, Worksheet, from_mcrab_bytes, from_mcrab_str, to_mcrab_bytes, to_mcrab_string,
};
use mathcrab_parser::parse_statement;
use mathcrab_render::{LayoutBox, LayoutStyle, layout, to_text};

use crate::source::{expr_to_source, statement_to_source};

/// Structured validation failure carrying reproducible context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Seed of the generated or replayed case.
    pub seed: u64,
    /// Caller-supplied case label.
    pub context: String,
    /// Offending source or document, when available.
    pub source: Option<String>,
    /// Concrete invariant that failed.
    pub detail: String,
}

impl Failure {
    /// Create a failure without a source payload.
    pub fn new(seed: u64, context: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            seed,
            context: context.into(),
            source: None,
            detail: detail.into(),
        }
    }

    /// Create a failure with an offending source payload.
    pub fn with_source(
        seed: u64,
        context: impl Into<String>,
        source: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            seed,
            context: context.into(),
            source: Some(source.into()),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "testkit invariant failed [seed={} context={}]: {}",
            self.seed, self.context, self.detail
        )?;
        if let Some(source) = &self.source {
            write!(f, "\nsource: {source}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Failure {}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

fn caught<T>(
    seed: u64,
    context: &str,
    source: Option<&str>,
    body: impl FnOnce() -> Result<T, Failure>,
) -> Result<T, Failure> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(result) => result,
        Err(payload) => Err(Failure {
            seed,
            context: context.to_string(),
            source: source.map(str::to_string),
            detail: format!("panic: {}", panic_message(payload)),
        }),
    }
}

fn format_options_matrix() -> Vec<FormatOptions> {
    let base = FormatOptions::default();
    vec![
        base,
        FormatOptions {
            significant_digits: 4,
            ..base
        },
        FormatOptions {
            fixed_decimals: Some(2),
            ..base
        },
        FormatOptions {
            fixed_decimals: Some(0),
            ..base
        },
        FormatOptions {
            scientific: Some(true),
            ..base
        },
        FormatOptions {
            scientific: Some(false),
            ..base
        },
        FormatOptions {
            show_units: false,
            ..base
        },
        FormatOptions {
            use_display_unit: false,
            ..base
        },
        FormatOptions {
            complex_form: ComplexForm::Polar,
            ..base
        },
    ]
}

fn check_display_sanitized(display: &str) -> Result<(), String> {
    if display.is_empty() {
        return Err("display string is empty".to_string());
    }
    if let Some(ch) = display.chars().find(|ch| ch.is_control()) {
        return Err(format!(
            "display contains raw control character U+{:04X}",
            ch as u32
        ));
    }
    Ok(())
}

fn check_value_format_internal(
    seed: u64,
    context: &str,
    source: Option<&str>,
    value: &Value,
) -> Result<String, Failure> {
    let mut default_display = None;
    let default_options = FormatOptions::default();
    for options in format_options_matrix() {
        let first = format_value(value, &options);
        let second = format_value(value, &options);
        if first != second {
            return Err(Failure {
                seed,
                context: context.to_string(),
                source: source.map(str::to_string),
                detail: format!(
                    "format_value is not deterministic for options {options:?}: {first:?} vs {second:?}"
                ),
            });
        }
        check_display_sanitized(&first).map_err(|detail| Failure {
            seed,
            context: context.to_string(),
            source: source.map(str::to_string),
            detail: format!("{detail}; value={value:?}; options={options:?}"),
        })?;
        if options == default_options {
            default_display = Some(first);
        }
    }
    Ok(default_display.unwrap_or_default())
}

fn check_layout_box(node: &LayoutBox) -> Result<(), String> {
    let metrics = node.metrics();
    for (label, value) in [
        ("width", metrics.width.0),
        ("height", metrics.height.0),
        ("baseline", metrics.baseline.0),
    ] {
        if !value.is_finite() {
            return Err(format!("layout {label} is not finite: {value}"));
        }
    }
    if metrics.width.0 < 0.0 {
        return Err(format!("layout width is negative: {}", metrics.width.0));
    }
    if metrics.height.0 < 0.0 {
        return Err(format!("layout height is negative: {}", metrics.height.0));
    }
    if metrics.baseline.0 < 0.0 {
        return Err(format!(
            "layout baseline is negative: {}",
            metrics.baseline.0
        ));
    }
    if metrics.baseline.0 > metrics.height.0 + 1e-4 {
        return Err(format!(
            "layout baseline {} exceeds height {}",
            metrics.baseline.0, metrics.height.0
        ));
    }
    match node {
        LayoutBox::Text(_) => Ok(()),
        LayoutBox::Row(row) => {
            for child in &row.children {
                check_layout_box(child)?;
            }
            Ok(())
        }
        LayoutBox::Fraction(fraction) => {
            check_layout_box(&fraction.numerator)?;
            check_layout_box(&fraction.denominator)
        }
        LayoutBox::Superscript(script) => {
            check_layout_box(&script.base)?;
            check_layout_box(&script.script)
        }
        LayoutBox::Subscript(script) => {
            check_layout_box(&script.base)?;
            check_layout_box(&script.script)
        }
        LayoutBox::Radical(radical) => {
            if let Some(index) = &radical.index {
                check_layout_box(index)?;
            }
            check_layout_box(&radical.radicand)
        }
        LayoutBox::Matrix(matrix) => {
            for row in &matrix.rows {
                for cell in row {
                    check_layout_box(cell)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn check_layout_expr_internal(
    seed: u64,
    context: &str,
    source: Option<&str>,
    expr: &Expr,
) -> Result<LayoutBox, Failure> {
    let style = LayoutStyle::default();
    let first = layout(expr, &style);
    let second = layout(expr, &style);
    if first != second {
        return Err(Failure {
            seed,
            context: context.to_string(),
            source: source.map(str::to_string),
            detail: format!("layout is not deterministic for expr={expr:?}"),
        });
    }
    check_layout_box(&first).map_err(|detail| Failure {
        seed,
        context: context.to_string(),
        source: source.map(str::to_string),
        detail: format!("{detail}; expr={expr:?}"),
    })?;
    let styled_style = LayoutStyle::new(17.5);
    let styled = layout(expr, &styled_style);
    check_layout_box(&styled).map_err(|detail| Failure {
        seed,
        context: context.to_string(),
        source: source.map(str::to_string),
        detail: format!("{detail}; styled expr={expr:?}"),
    })?;

    let text_a = to_text(expr);
    let text_b = to_text(expr);
    if text_a != text_b {
        return Err(Failure {
            seed,
            context: context.to_string(),
            source: source.map(str::to_string),
            detail: format!("to_text is not deterministic: {text_a:?} vs {text_b:?}"),
        });
    }
    check_display_sanitized(&text_a).map_err(|detail| Failure {
        seed,
        context: context.to_string(),
        source: source.map(str::to_string),
        detail: format!("{detail}; to_text expr={expr:?}"),
    })?;
    Ok(first)
}

fn statement_exprs(statement: &Statement) -> Vec<&Expr> {
    match statement {
        Statement::Define { expr, .. } | Statement::GlobalDefine { expr, .. } => vec![expr],
        Statement::DefineElements { target, expr }
        | Statement::DefineDestructure { target, expr }
        | Statement::GlobalDefineDestructure { target, expr } => vec![target, expr],
        Statement::DefineFunction { body, .. } => vec![body],
        Statement::SymbolicEval { expr, keywords, .. } => {
            let mut out = vec![expr];
            for keyword in keywords {
                for argument in &keyword.arguments {
                    out.push(argument);
                }
            }
            out
        }
        Statement::SymbolicChain {
            base,
            symbolic,
            numeric,
        } => {
            let mut out = statement_exprs(base);
            for keyword in &symbolic.keywords {
                out.extend(&keyword.arguments);
            }
            out.extend(numeric.iter().filter_map(|numeric| numeric.unit.as_ref()));
            out
        }
        Statement::ShownDefinition { base, numeric } => {
            let mut out = statement_exprs(base);
            out.extend(numeric.unit.as_ref());
            out
        }
        Statement::Evaluate(expr) => vec![expr],
    }
}

fn check_statement_roundtrip_internal(
    seed: u64,
    context: &str,
    outer_source: Option<&str>,
    statement: &Statement,
) -> Result<(), Failure> {
    let rendered = statement_to_source(statement);
    let reparsed = parse_statement(&rendered).map_err(|error| Failure {
        seed,
        context: context.to_string(),
        source: Some(rendered.clone()),
        detail: format!(
            "statement source failed to parse: {error}; original={statement:?}; outer_source={outer_source:?}"
        ),
    })?;
    if reparsed != *statement {
        return Err(Failure {
            seed,
            context: context.to_string(),
            source: Some(rendered.clone()),
            detail: format!(
                "statement source roundtrip mismatch: expected={statement:?}; reparsed={reparsed:?}"
            ),
        });
    }
    let text = to_text(statement);
    let reparsed_text = to_text(&reparsed);
    if text != reparsed_text {
        return Err(Failure {
            seed,
            context: context.to_string(),
            source: Some(rendered),
            detail: format!("to_text mismatch after reparse: {text:?} vs {reparsed_text:?}"),
        });
    }
    check_display_sanitized(&text).map_err(|detail| Failure {
        seed,
        context: context.to_string(),
        source: outer_source.map(str::to_string),
        detail: format!("{detail}; statement={statement:?}"),
    })?;
    for expr in statement_exprs(statement) {
        check_layout_expr_internal(seed, context, outer_source, expr)?;
    }
    Ok(())
}

/// Check value display determinism across the option matrix and sanitization.
///
/// Returns the default-formatted display string. Fails when any formatting
/// option produces a raw control character or nondeterministic output.
pub fn check_value_format(seed: u64, context: &str, value: &Value) -> Result<String, Failure> {
    let owned = format!("{value:?}");
    caught(seed, context, Some(&owned), || {
        check_value_format_internal(seed, context, Some(&owned), value)
    })
}

/// Check layout determinism, metrics invariants and renderer presentation
/// determinism for one expression.
pub fn check_layout_expr(seed: u64, context: &str, expr: &Expr) -> Result<LayoutBox, Failure> {
    let owned = format!("{expr:?}");
    caught(seed, context, Some(&owned), || {
        check_layout_expr_internal(seed, context, Some(&owned), expr)
    })
}

/// Check that an expression's parser-compatible source parses back to the same
/// AST, and that renderer presentation stays consistent.
pub fn check_parser_roundtrip_expr(seed: u64, context: &str, expr: &Expr) -> Result<(), Failure> {
    let source = expr_to_source(expr);
    caught(seed, context, Some(&source), || {
        let parsed = parse_statement(&source).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: Some(source.clone()),
            detail: format!("expression source failed to parse: {error}; expr={expr:?}"),
        })?;
        let expected = Statement::Evaluate(expr.clone());
        if parsed != expected {
            return Err(Failure {
                seed,
                context: context.to_string(),
                source: Some(source.clone()),
                detail: format!(
                    "expression roundtrip mismatch: expected={expected:?}; parsed={parsed:?}"
                ),
            });
        }
        let env = Environment::new();
        let evaluated = env.eval(expr);
        let replayed = env.eval(expr);
        if evaluated != replayed {
            return Err(Failure {
                seed,
                context: context.to_string(),
                source: Some(source.clone()),
                detail: format!(
                    "expression evaluation is not deterministic: {evaluated:?} vs {replayed:?}"
                ),
            });
        }
        match &evaluated {
            Ok(value) => {
                check_value_format_internal(seed, context, Some(&source), value)?;
            }
            Err(error) => {
                let text = error.to_string();
                check_display_sanitized(&text).map_err(|detail| Failure {
                    seed,
                    context: context.to_string(),
                    source: Some(source.clone()),
                    detail: format!("{detail}; expr={expr:?}"),
                })?;
            }
        }
        check_layout_expr_internal(seed, context, Some(&source), expr)?;
        Ok(())
    })
}

/// Check that a statement's source parses back to the same AST, renders
/// consistently and evaluates without panic.
pub fn check_parser_roundtrip_statement(
    seed: u64,
    context: &str,
    statement: &Statement,
) -> Result<(), Failure> {
    let source = statement_to_source(statement);
    caught(seed, context, Some(&source), || {
        check_statement_roundtrip_internal(seed, context, Some(&source), statement)?;
        let mut env = Environment::new();
        let first = env.exec(statement);
        let second = env.exec(statement);
        if first != second {
            return Err(Failure {
                seed,
                context: context.to_string(),
                source: Some(source.clone()),
                detail: format!(
                    "statement evaluation is not deterministic: {first:?} vs {second:?}"
                ),
            });
        }
        match &first {
            Ok(value) => {
                check_value_format_internal(seed, context, Some(&source), value)?;
            }
            Err(error) => {
                let text = error.to_string();
                check_display_sanitized(&text).map_err(|detail| Failure {
                    seed,
                    context: context.to_string(),
                    source: Some(source.clone()),
                    detail: format!("{detail}; statement={statement:?}"),
                })?;
            }
        }
        Ok(())
    })
}

/// Parse and evaluate a single or multi-line math source twice, checking:
///
/// - every non-empty line parses and evaluates successfully;
/// - statement source round-trips to the same AST;
/// - `to_text` and `layout` are deterministic with valid metrics;
/// - evaluation values and display strings are identical across two fresh
///   environments;
/// - every display is deterministic across [`FormatOptions`] variants and free
///   of raw control characters;
/// - no step panics.
pub fn check_source(seed: u64, context: &str, source: &str) -> Result<Vec<Value>, Failure> {
    caught(seed, context, Some(source), || {
        let lines: Vec<&str> = source
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if lines.is_empty() {
            return Err(Failure::with_source(
                seed,
                context,
                source,
                "source contains no statements",
            ));
        }

        let mut first_values: Option<Vec<Value>> = None;
        let mut first_displays: Option<Vec<String>> = None;
        for run in 0..2 {
            let mut env = Environment::new();
            let mut values = Vec::with_capacity(lines.len());
            let mut displays = Vec::with_capacity(lines.len());
            for (index, line) in lines.iter().enumerate() {
                let statement = parse_statement(line).map_err(|error| Failure {
                    seed,
                    context: context.to_string(),
                    source: Some(source.to_string()),
                    detail: format!("line {} failed to parse: {error}; line={line:?}", index + 1),
                })?;
                if run == 0 {
                    check_statement_roundtrip_internal(seed, context, Some(source), &statement)?;
                }
                let value = env.exec(&statement).map_err(|error| Failure {
                    seed,
                    context: context.to_string(),
                    source: Some(source.to_string()),
                    detail: format!(
                        "line {} failed to evaluate: {error}; line={line:?}",
                        index + 1
                    ),
                })?;
                let display = check_value_format_internal(seed, context, Some(source), &value)?;
                displays.push(display);
                values.push(value);
            }
            if run == 0 {
                first_values = Some(values);
                first_displays = Some(displays);
            } else {
                let Some(expected_values) = &first_values else {
                    return Err(Failure::with_source(
                        seed,
                        context,
                        source,
                        "internal harness error: missing first run values",
                    ));
                };
                if &values != expected_values {
                    return Err(Failure::with_source(
                        seed,
                        context,
                        source,
                        format!(
                            "evaluation is not deterministic across fresh environments: {expected_values:?} vs {values:?}"
                        ),
                    ));
                }
                let Some(expected_displays) = &first_displays else {
                    return Err(Failure::with_source(
                        seed,
                        context,
                        source,
                        "internal harness error: missing first run displays",
                    ));
                };
                if &displays != expected_displays {
                    return Err(Failure::with_source(
                        seed,
                        context,
                        source,
                        format!(
                            "display output is not deterministic across fresh environments: {expected_displays:?} vs {displays:?}"
                        ),
                    ));
                }
            }
        }
        Ok(first_values.unwrap_or_default())
    })
}

/// Evaluate math regions of a worksheet in reading order twice, checking:
///
/// - each math statement source-round-trips and lays out consistently;
/// - evaluation succeeds in reading order without panics;
/// - values and formatted displays are deterministic across two runs;
/// - displays are sanitized.
pub fn check_worksheet_eval(
    seed: u64,
    context: &str,
    worksheet: &Worksheet,
) -> Result<Vec<Value>, Failure> {
    let owned = format!("{worksheet:?}");
    caught(seed, context, Some(&owned), || {
        for region in worksheet.regions() {
            if let RegionKind::Math(statement) = &region.kind {
                check_statement_roundtrip_internal(
                    seed,
                    &format!("{context}/region-{}", region.id),
                    Some(&owned),
                    statement,
                )?;
            }
        }
        let reading_order = worksheet.in_reading_order();
        let mut first_values: Option<Vec<Value>> = None;
        let mut first_displays: Option<Vec<String>> = None;
        for run in 0..2 {
            let mut env = Environment::new();
            let mut values = Vec::new();
            let mut displays = Vec::new();
            for region in &reading_order {
                let RegionKind::Math(statement) = &region.kind else {
                    continue;
                };
                let value = env.exec(statement).map_err(|error| Failure {
                    seed,
                    context: context.to_string(),
                    source: Some(owned.clone()),
                    detail: format!(
                        "worksheet region {} failed to evaluate in reading order: {error}; statement={statement:?}",
                        region.id
                    ),
                })?;
                let display = check_value_format_internal(seed, context, Some(&owned), &value)?;
                values.push(value);
                displays.push(display);
            }
            if run == 0 {
                first_values = Some(values);
                first_displays = Some(displays);
            } else {
                let expected = first_values.clone().unwrap_or_default();
                if values != expected {
                    return Err(Failure::with_source(
                        seed,
                        context,
                        owned.clone(),
                        format!(
                            "worksheet evaluation not deterministic: {expected:?} vs {values:?}"
                        ),
                    ));
                }
                let expected_displays = first_displays.clone().unwrap_or_default();
                if displays != expected_displays {
                    return Err(Failure::with_source(
                        seed,
                        context,
                        owned.clone(),
                        "worksheet display output not deterministic across runs",
                    ));
                }
            }
        }
        Ok(first_values.unwrap_or_default())
    })
}

fn check_canonical_mcrab_text(seed: u64, context: &str, text: &str) -> Result<(), Failure> {
    if text.is_empty() {
        return Err(Failure::with_source(
            seed,
            context,
            text,
            "canonical mcrab output is empty",
        ));
    }
    if text.as_bytes().starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err(Failure::with_source(
            seed,
            context,
            text,
            "canonical mcrab output starts with a UTF-8 BOM",
        ));
    }
    if text.contains('\r') {
        return Err(Failure::with_source(
            seed,
            context,
            text,
            "canonical mcrab output contains CR",
        ));
    }
    if !text.ends_with("}\n") || text.ends_with("\n\n") {
        return Err(Failure::with_source(
            seed,
            context,
            text,
            "canonical mcrab output must end with exactly one newline after the closing brace",
        ));
    }
    Ok(())
}

/// Check canonical `.mcrab` serialize -> deserialize -> serialize byte identity
/// and model equality, plus canonical text invariants.
///
/// Returns the canonical bytes.
pub fn check_mcrab_roundtrip(
    seed: u64,
    context: &str,
    worksheet: &Worksheet,
) -> Result<Vec<u8>, Failure> {
    let expected_debug = format!("{worksheet:?}");
    caught(seed, context, Some(&expected_debug), || {
        let text = to_mcrab_string(worksheet).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: None,
            detail: format!("to_mcrab_string failed: {error}; worksheet={expected_debug}"),
        })?;
        check_canonical_mcrab_text(seed, context, &text)?;
        let bytes = to_mcrab_bytes(worksheet).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: Some(text.clone()),
            detail: format!("to_mcrab_bytes failed: {error}"),
        })?;
        if bytes != text.as_bytes() {
            return Err(Failure::with_source(
                seed,
                context,
                text,
                "to_mcrab_bytes and to_mcrab_string differ",
            ));
        }
        let loaded = from_mcrab_bytes(&bytes).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: None,
            detail: format!("from_mcrab_bytes failed: {error}; original={expected_debug}"),
        })?;
        if loaded != *worksheet {
            return Err(Failure {
                seed,
                context: context.to_string(),
                source: None,
                detail: format!(
                    "mcrab model equality failed after load: expected={worksheet:?}; loaded={loaded:?}"
                ),
            });
        }
        let text2 = to_mcrab_string(&loaded).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: None,
            detail: format!("second to_mcrab_string failed: {error}"),
        })?;
        if text2 != text {
            return Err(Failure::with_source(
                seed,
                context,
                text,
                format!("second serialization differs: {text2}"),
            ));
        }
        let bytes2 = to_mcrab_bytes(&loaded).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: Some(text.clone()),
            detail: format!("second to_mcrab_bytes failed: {error}"),
        })?;
        if bytes2 != bytes {
            return Err(Failure::with_source(
                seed,
                context,
                text,
                "second byte serialization differs from first",
            ));
        }
        let loaded_str = from_mcrab_str(&text).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: Some(text.clone()),
            detail: format!("from_mcrab_str failed: {error}"),
        })?;
        if loaded_str != *worksheet {
            return Err(Failure::with_source(
                seed,
                context,
                text,
                "from_mcrab_str model differs from original",
            ));
        }
        Ok(bytes)
    })
}

/// Check that valid `.mcrab` bytes parse, canonicalize to stable bytes, and
/// reload to an equal model. Returns the loaded worksheet.
pub fn check_mcrab_bytes_roundtrip(
    seed: u64,
    context: &str,
    input: &[u8],
) -> Result<Worksheet, Failure> {
    let source_label = String::from_utf8_lossy(input).into_owned();
    caught(seed, context, Some(&source_label), || {
        let loaded = from_mcrab_bytes(input).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: Some(source_label.clone()),
            detail: format!("input mcrab failed to load: {error}"),
        })?;
        let first = to_mcrab_bytes(&loaded).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: Some(source_label.clone()),
            detail: format!("canonical serialization failed: {error}"),
        })?;
        let first_text = String::from_utf8_lossy(&first).into_owned();
        check_canonical_mcrab_text(seed, context, &first_text)?;
        let reloaded = from_mcrab_bytes(&first).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: Some(first_text.clone()),
            detail: format!("canonical bytes failed to reload: {error}"),
        })?;
        let second = to_mcrab_bytes(&reloaded).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: Some(first_text.clone()),
            detail: format!("second canonical serialization failed: {error}"),
        })?;
        if second != first {
            return Err(Failure::with_source(
                seed,
                context,
                first_text,
                "canonical serialization is not byte-identical on second pass",
            ));
        }
        let reloaded_again = from_mcrab_bytes(&second).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: Some(first_text.clone()),
            detail: format!("stable canonical bytes failed to reload: {error}"),
        })?;
        if reloaded_again != reloaded {
            return Err(Failure::with_source(
                seed,
                context,
                first_text,
                "canonical model is not stable across a second round-trip",
            ));
        }
        Ok(reloaded)
    })
}

/// Check that invalid source fails parsing cleanly without panicking.
///
/// Returns a failure when the input unexpectedly parses.
pub fn check_invalid_source(seed: u64, context: &str, source: &str) -> Result<(), Failure> {
    caught(seed, context, Some(source), || {
        match parse_statement(source) {
            Ok(statement) => Err(Failure::with_source(
                seed,
                context,
                source,
                format!("expected parse error but input parsed as {statement:?}"),
            )),
            Err(error) => {
                if error.to_string().is_empty() {
                    return Err(Failure::with_source(
                        seed,
                        context,
                        source,
                        "parse error formatted as an empty message",
                    ));
                }
                Ok(())
            }
        }
    })
}

/// Check that invalid `.mcrab` bytes fail loading cleanly without panicking.
///
/// Returns a failure when the input unexpectedly loads.
pub fn check_invalid_mcrab(seed: u64, context: &str, bytes: &[u8]) -> Result<(), Failure> {
    let source_label = String::from_utf8_lossy(bytes).into_owned();
    caught(
        seed,
        context,
        Some(&source_label),
        || match from_mcrab_bytes(bytes) {
            Ok(worksheet) => Err(Failure::with_source(
                seed,
                context,
                source_label.clone(),
                format!(
                    "expected mcrab rejection but input loaded {} region(s)",
                    worksheet.regions().len()
                ),
            )),
            Err(error) => {
                if error.to_string().is_empty() {
                    return Err(Failure::with_source(
                        seed,
                        context,
                        source_label.clone(),
                        "mcrab error formatted as an empty message",
                    ));
                }
                Ok(())
            }
        },
    )
}

fn run_script_until_error(seed: u64, context: &str, source: &str) -> Result<ValueError, Failure> {
    let lines: Vec<&str> = source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return Err(Failure::with_source(
            seed,
            context,
            source,
            "source contains no statements",
        ));
    }
    let mut env = Environment::new();
    for (index, line) in lines.iter().enumerate() {
        let statement = parse_statement(line).map_err(|error| Failure {
            seed,
            context: context.to_string(),
            source: Some(source.to_string()),
            detail: format!("line {} failed to parse: {error}; line={line:?}", index + 1),
        })?;
        match env.exec(&statement) {
            Ok(_) => {}
            Err(error) => {
                let text = error.to_string();
                if text.is_empty() {
                    return Err(Failure::with_source(
                        seed,
                        context,
                        source,
                        "evaluation error formatted as an empty message",
                    ));
                }
                return Ok(error);
            }
        }
    }
    Err(Failure::with_source(
        seed,
        context,
        source,
        "expected an evaluation error but every statement succeeded",
    ))
}

/// Check that source parses, deterministically evaluates to the same error
/// twice without panicking, and formats the error cleanly.
pub fn check_eval_error(seed: u64, context: &str, source: &str) -> Result<ValueError, Failure> {
    caught(seed, context, Some(source), || {
        let first = run_script_until_error(seed, context, source)?;
        let second = run_script_until_error(seed, context, source)?;
        if first != second {
            return Err(Failure::with_source(
                seed,
                context,
                source,
                format!("evaluation error is not deterministic: {first:?} vs {second:?}"),
            ));
        }
        let text = first.to_string();
        check_display_sanitized(&text).map_err(|detail| {
            Failure::with_source(seed, context, source, format!("{detail}; error={first:?}"))
        })?;
        Ok(first)
    })
}

/// Check bounded recursion safety: evaluate `source` on an 8 MiB worker stack
/// and require deterministic [`ValueError::RecursionLimitExceeded`].
pub fn check_recursion_limit(seed: u64, context: &str, source: &str) -> Result<(), Failure> {
    caught(seed, context, Some(source), || {
        let outcome = std::thread::scope(|scope| {
            let builder = std::thread::Builder::new()
                .name("testkit-recursion".to_string())
                .stack_size(8 * 1024 * 1024);
            match builder.spawn_scoped(scope, || check_eval_error(seed, context, source)) {
                Ok(handle) => match handle.join() {
                    Ok(result) => result,
                    Err(payload) => Err(Failure::with_source(
                        seed,
                        context,
                        source,
                        format!("panic in recursion worker: {}", panic_message(payload)),
                    )),
                },
                Err(error) => Err(Failure::with_source(
                    seed,
                    context,
                    source,
                    format!("failed to spawn recursion worker: {error}"),
                )),
            }
        });
        match outcome? {
            ValueError::RecursionLimitExceeded { limit, .. } => {
                if limit != MAX_CALL_DEPTH {
                    return Err(Failure::with_source(
                        seed,
                        context,
                        source,
                        format!(
                            "recursion limit {limit} does not match MAX_CALL_DEPTH {MAX_CALL_DEPTH}"
                        ),
                    ));
                }
                Ok(())
            }
            other => Err(Failure::with_source(
                seed,
                context,
                source,
                format!("expected RecursionLimitExceeded, got {other:?}"),
            )),
        }
    })
}

/// Differential check between `Environment::eval` and the legacy
/// `Environment::eval_quantity` adapter for one expression.
///
/// Both entry points must agree: equal converted `Quantity` when conversion is
/// defined, both errors otherwise, with identical evaluation errors.
pub fn check_quantity_adapter(seed: u64, context: &str, expr: &Expr) -> Result<(), Failure> {
    let source = expr_to_source(expr);
    caught(seed, context, Some(&source), || {
        let env = Environment::new();
        let value_result = env.eval(expr);
        let quantity_result = env.eval_quantity(expr);
        match (value_result, quantity_result) {
            (Ok(value), Ok(quantity)) => match value.as_quantity() {
                Ok(expected) if expected == quantity => Ok(()),
                Ok(expected) => Err(Failure::with_source(
                    seed,
                    context,
                    source.clone(),
                    format!(
                        "quantity adapter mismatch: eval={value:?} converted={expected:?} adapter={quantity:?}"
                    ),
                )),
                Err(error) => Err(Failure::with_source(
                    seed,
                    context,
                    source.clone(),
                    format!("quantity adapter accepted non-convertible value {value:?}: {error}"),
                )),
            },
            (Ok(value), Err(error)) => match value.as_quantity() {
                Ok(expected) => Err(Failure::with_source(
                    seed,
                    context,
                    source.clone(),
                    format!(
                        "quantity adapter rejected convertible value {value:?} ({expected:?}): {error}"
                    ),
                )),
                Err(_) => Ok(()),
            },
            (Err(error), Err(adapter_error)) => {
                if error == adapter_error {
                    Ok(())
                } else {
                    Err(Failure::with_source(
                        seed,
                        context,
                        source.clone(),
                        format!(
                            "eval and eval_quantity returned different errors: {error:?} vs {adapter_error:?}"
                        ),
                    ))
                }
            }
            (Err(error), Ok(quantity)) => Err(Failure::with_source(
                seed,
                context,
                source.clone(),
                format!("eval failed ({error:?}) but eval_quantity succeeded: {quantity:?}"),
            )),
        }
    })
}

/// Unwrap a harness result, panicking with the rich [`Failure`] diagnostic.
#[track_caller]
pub fn expect_valid<T>(result: Result<T, Failure>) -> T {
    match result {
        Ok(value) => value,
        Err(failure) => panic!("{failure}"),
    }
}

/// Assert [`check_parser_roundtrip_expr`].
#[track_caller]
pub fn assert_parser_roundtrip_expr(seed: u64, context: &str, expr: &Expr) {
    expect_valid(check_parser_roundtrip_expr(seed, context, expr));
}

/// Assert [`check_source`].
#[track_caller]
pub fn assert_source(seed: u64, context: &str, source: &str) -> Vec<Value> {
    expect_valid(check_source(seed, context, source))
}

/// Assert [`check_mcrab_roundtrip`].
#[track_caller]
pub fn assert_mcrab_roundtrip(seed: u64, context: &str, worksheet: &Worksheet) -> Vec<u8> {
    expect_valid(check_mcrab_roundtrip(seed, context, worksheet))
}

/// Assert [`check_worksheet_eval`].
#[track_caller]
pub fn assert_worksheet_eval(seed: u64, context: &str, worksheet: &Worksheet) -> Vec<Value> {
    expect_valid(check_worksheet_eval(seed, context, worksheet))
}

/// Assert [`check_invalid_source`].
#[track_caller]
pub fn assert_invalid_source(seed: u64, context: &str, source: &str) {
    expect_valid(check_invalid_source(seed, context, source));
}

/// Assert [`check_invalid_mcrab`].
#[track_caller]
pub fn assert_invalid_mcrab(seed: u64, context: &str, bytes: &[u8]) {
    expect_valid(check_invalid_mcrab(seed, context, bytes));
}
