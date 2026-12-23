//! Loading and evaluation of text, `.mcdx`, and native `.mcrab` worksheets.

use std::path::Path;

use mathcrab_core::{
    BinOp, CompareOp, Environment, Expr, FormatOptions, Statement, SymbolicKeyword, Value,
    format_value,
};
use mathcrab_document::{
    ImportReport, McrabError, Worksheet, environment_for_settings, read_mcdx_bytes_with_report,
    read_mcrab_path,
};
use mathcrab_io::IoPolicy;
use mathcrab_parser::parse_statement;
use mathcrab_symbolic::{
    CommandResult, NoCancel, SymbolicCommand, SymbolicContext, parse_command, render_canonical,
};

/// Format options matching the app's worksheet settings presentation rules.
fn worksheet_format_options(worksheet: &Worksheet) -> FormatOptions {
    FormatOptions {
        significant_digits: worksheet.settings.precision.clamp(1, 15),
        show_units: worksheet.settings.show_units,
        simplify_units: true,
        unicode_exponents: true,
        ..FormatOptions::default()
    }
}

/// Which input format produced an evaluation report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceKind {
    Text,
    Mcdx,
    Mcrab,
}

impl SourceKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Mcdx => "mcdx",
            Self::Mcrab => "mcrab",
        }
    }
}

/// Location of a statement for diagnostics and machine-readable output.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Location {
    Line { line: usize, input: String },
    Region { id: u64, x: f32, y: f32 },
}

/// A successfully evaluated statement.
#[derive(Debug, Clone)]
pub(crate) struct Success {
    pub(crate) location: Location,
    pub(crate) value: Value,
    /// Optional symbolic or preformatted display string overriding
    /// [`format_value`] for the result.
    pub(crate) display: Option<String>,
}

/// A failed parse or evaluation step.
#[derive(Debug, Clone)]
pub(crate) struct Failure {
    pub(crate) location: Location,
    pub(crate) message: String,
}

/// Collected outcome of evaluating a worksheet in reading order.
#[derive(Debug, Default)]
pub(crate) struct EvalReport {
    pub(crate) successes: Vec<Success>,
    pub(crate) failures: Vec<Failure>,
    pub(crate) checked: usize,
    pub(crate) options: FormatOptions,
}

impl EvalReport {
    pub(crate) fn is_ok(&self) -> bool {
        self.failures.is_empty()
    }

    pub(crate) fn format_result(&self, value: &Value) -> String {
        format_value(value, &self.options)
    }

    pub(crate) fn format_success(&self, success: &Success) -> String {
        success
            .display
            .clone()
            .unwrap_or_else(|| self.format_result(&success.value))
    }
}

/// Errors encountered while reading worksheet bytes, importing `.mcdx`, or
/// loading/validating native `.mcrab` worksheets.
#[derive(Debug)]
pub(crate) enum LoadError {
    Io(String),
    Import(String),
    Format(String),
}

impl LoadError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Io(message) | Self::Import(message) | Self::Format(message) => message,
        }
    }
}

/// Read a plain-text worksheet as UTF-8.
pub(crate) fn read_text_worksheet(path: &Path) -> Result<String, LoadError> {
    let bytes = std::fs::read(path)
        .map_err(|error| LoadError::Io(format!("cannot read {}: {error}", path.display())))?;
    let text = String::from_utf8(bytes).map_err(|error| {
        LoadError::Io(format!(
            "cannot read {}: file is not valid UTF-8 ({error})",
            path.display()
        ))
    })?;
    // Windows editors may start the file with a byte-order mark.
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

/// Read an `.mcdx` archive and map it into the worksheet document model along
/// with any structured non-fatal conversion warnings.
pub(crate) fn read_mcdx_worksheet_report(path: &Path) -> Result<ImportReport, LoadError> {
    let bytes = std::fs::read(path)
        .map_err(|error| LoadError::Io(format!("cannot read {}: {error}", path.display())))?;
    read_mcdx_bytes_with_report(&bytes)
        .map_err(|error| LoadError::Import(format!("cannot import {}: {error}", path.display())))
}

/// Read and validate a native `.mcrab` worksheet through the canonical reader.
///
/// Filesystem open/read failures map to [`LoadError::Io`]; malformed bytes,
/// unsupported versions/features, and schema validation errors map to
/// [`LoadError::Format`].
pub(crate) fn read_mcrab_worksheet(path: &Path) -> Result<Worksheet, LoadError> {
    read_mcrab_path(path).map_err(|error| match error {
        McrabError::Io(io) => LoadError::Io(format!("cannot read {}: {io}", path.display())),
        other => LoadError::Format(format!("cannot load {}: {other}", path.display())),
    })
}

/// Parse and execute one text line against an environment, optionally
/// producing a display override (used for symbolic evaluation results).
pub(crate) fn eval_statement_with_display(
    env: &mut Environment,
    line: &str,
) -> Result<(Value, Option<String>), String> {
    let statement = parse_statement(line).map_err(|error| error.to_string())?;
    match &statement {
        Statement::SymbolicEval { expr, keywords, .. } => {
            let result =
                evaluate_symbolic_statement(expr, keywords).map_err(|error| error.to_string())?;
            Ok((Value::String(result.clone()), Some(result)))
        }
        _ => env
            .exec(&statement)
            .map(|value| (value, None))
            .map_err(|error| error.to_string()),
    }
}

/// Parse and execute one text line against an environment.
#[cfg(test)]
pub(crate) fn eval_statement(env: &mut Environment, line: &str) -> Result<Value, String> {
    eval_statement_with_display(env, line).map(|(value, _)| value)
}

fn expr_to_symbolic_text(expr: &Expr) -> Result<String, String> {
    match expr {
        Expr::Number(value) => {
            if !value.is_finite() {
                return Err("symbolic expressions require finite numbers".into());
            }
            Ok(value.to_string())
        }
        Expr::Bool(flag) => Ok(if *flag { "true" } else { "false" }.into()),
        Expr::String(_) => Err("strings are not supported in symbolic evaluation".into()),
        Expr::AffineQuantity { .. } => {
            Err("affine temperatures are not supported in symbolic evaluation".into())
        }
        Expr::Ident(name) => Ok(match name.as_str() {
            "π" => "pi".into(),
            other => other.into(),
        }),
        Expr::Neg(inner) => Ok(format!("-({})", expr_to_symbolic_text(inner)?)),
        Expr::Not(_) => Err("logical not is not supported in symbolic evaluation".into()),
        Expr::Call { name, args } => {
            let mut rendered = Vec::with_capacity(args.len());
            for arg in args {
                rendered.push(expr_to_symbolic_text(arg)?);
            }
            let mapped = match name.as_str() {
                "conjugate" => "conj",
                "ln" => "ln",
                "log10" => "log10",
                other => other,
            };
            Ok(format!("{mapped}({})", rendered.join(", ")))
        }
        Expr::Binary { op, lhs, rhs } => {
            let symbol = match op {
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::Mul => "*",
                BinOp::Div => "/",
                BinOp::Pow => "^",
            };
            Ok(format!(
                "({} {symbol} {})",
                expr_to_symbolic_text(lhs)?,
                expr_to_symbolic_text(rhs)?
            ))
        }
        Expr::Compare {
            op: CompareOp::Eq,
            lhs,
            rhs,
        } => Ok(format!(
            "({} == {})",
            expr_to_symbolic_text(lhs)?,
            expr_to_symbolic_text(rhs)?
        )),
        Expr::Compare { .. } | Expr::Logical { .. } => {
            Err("comparisons other than equality are not supported in symbolic evaluation".into())
        }
        Expr::Vector(_)
        | Expr::Matrix { .. }
        | Expr::Range { .. }
        | Expr::Index { .. }
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => {
            Err("this expression form is not supported in symbolic evaluation".into())
        }
    }
}

fn expr_to_symbolic_argument(expr: &Expr) -> Result<String, String> {
    match expr {
        Expr::Compare { op, lhs, rhs } => {
            let symbol = match op {
                CompareOp::Eq => "=",
                CompareOp::Ne => "!=",
                CompareOp::Lt => "<",
                CompareOp::Le => "<=",
                CompareOp::Gt => ">",
                CompareOp::Ge => ">=",
            };
            Ok(format!(
                "{} {symbol} {}",
                expr_to_symbolic_text(lhs)?,
                expr_to_symbolic_text(rhs)?
            ))
        }
        other => expr_to_symbolic_text(other),
    }
}

fn evaluate_symbolic_statement(
    expr: &Expr,
    keywords: &[SymbolicKeyword],
) -> Result<String, String> {
    let mut current = expr_to_symbolic_text(expr)?;
    let commands: Vec<SymbolicKeyword> = if keywords.is_empty() {
        vec![SymbolicKeyword {
            name: "simplify".into(),
            arguments: Vec::new(),
        }]
    } else {
        keywords.to_vec()
    };
    let mut context = SymbolicContext::default();
    for keyword in &commands {
        let name = keyword.name.as_str();
        if name == "assume" {
            let predicate_text = keyword
                .arguments
                .iter()
                .map(expr_to_symbolic_argument)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            context
                .assume_str(&predicate_text)
                .map_err(|error| error.to_string())?;
            continue;
        }
        if matches!(name, "simplify_max") {
            let command_text = format!("simplify({current}, max)");
            let result = execute_symbolic_command(&mut context, &command_text)?;
            current = result;
            continue;
        }
        let mut args = vec![current.clone()];
        // `simplify, max` is parsed as simplify with modifier max.
        for argument in &keyword.arguments {
            args.push(expr_to_symbolic_argument(argument)?);
        }
        let command_text = format!("{name}({})", args.join(", "));
        current = execute_symbolic_command(&mut context, &command_text)?;
    }
    Ok(current)
}

fn execute_symbolic_command(
    context: &mut SymbolicContext,
    command_text: &str,
) -> Result<String, String> {
    let command: SymbolicCommand =
        parse_command(command_text).map_err(|error| error.to_string())?;
    let result = context
        .execute(&command, &NoCancel)
        .map_err(|error| error.to_string())?;
    match result {
        CommandResult::Coefficients(values) => Ok(format!(
            "[{}]",
            values
                .iter()
                .map(render_canonical)
                .collect::<Vec<_>>()
                .join(", ")
        )),
        CommandResult::Assumptions(_) => Ok("assumed".into()),
        other => other
            .as_expr()
            .map(render_canonical)
            .ok_or_else(|| "symbolic command produced no expression result".to_string()),
    }
}

/// Confine file functions such as `READCSV` to the worksheet's folder, like
/// the desktop app does.
pub(crate) fn worksheet_io_policy(path: &Path) -> IoPolicy {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    IoPolicy::new(folder)
}

/// Evaluate a line-based text worksheet in reading (line) order.
pub(crate) fn evaluate_text(src: &str, path: &Path) -> EvalReport {
    let mut env = Environment::new().with_io_policy(worksheet_io_policy(path));
    let mut report = EvalReport::default();
    for (index, line) in src.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let location = Location::Line {
            line: index + 1,
            input: line.to_string(),
        };
        report.checked += 1;
        match eval_statement_with_display(&mut env, line) {
            Ok((value, display)) => report.successes.push(Success {
                location,
                value,
                display,
            }),
            Err(message) => report.failures.push(Failure { location, message }),
        }
    }
    report
}

/// Evaluate the math regions and inline embedded math of a worksheet
/// (`.mcrab` or imported `.mcdx`) in full evaluation order.
///
/// This includes rich text inline embedded math at its exact paragraph/inline
/// position and math regions nested inside collapsible areas or solve blocks.
pub(crate) fn evaluate_worksheet(worksheet: &Worksheet, path: &Path) -> EvalReport {
    let mut env =
        environment_for_settings(&worksheet.calculation).with_io_policy(worksheet_io_policy(path));
    let mut report = EvalReport {
        options: worksheet_format_options(worksheet),
        ..EvalReport::default()
    };
    for item in worksheet.evaluation_order_math() {
        let region = item.region();
        let location = Location::Region {
            id: item.id(),
            x: region.pos.x,
            y: region.pos.y,
        };
        report.checked += 1;
        let outcome = match item.statement() {
            Statement::SymbolicEval { expr, keywords, .. } => {
                evaluate_symbolic_statement(expr, keywords)
                    .map(|result| (Value::String(result.clone()), Some(result)))
            }
            statement => env
                .exec(statement)
                .map(|value| (value, None))
                .map_err(|error| error.to_string()),
        };
        match outcome {
            Ok((value, display)) => report.successes.push(Success {
                location,
                value,
                display,
            }),
            Err(message) => report.failures.push(Failure { location, message }),
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_rendered(env: &mut Environment, line: &str) -> Result<String, String> {
        eval_statement(env, line).map(|value| format_value(&value, &FormatOptions::default()))
    }

    #[test]
    fn formats_real_complex_bool_string_and_temperature_values() {
        let mut env = Environment::new();
        assert_eq!(eval_rendered(&mut env, "1 / 4").unwrap(), "0.25");
        assert_eq!(eval_rendered(&mut env, "3 + 4i").unwrap(), "3 + 4i");
        assert_eq!(eval_rendered(&mut env, "3 > 2").unwrap(), "true");
        assert_eq!(
            eval_rendered(&mut env, "\"hello\" + \" world\"").unwrap(),
            "\"hello world\""
        );
        assert_eq!(eval_rendered(&mut env, "20 °C").unwrap(), "20 °C");
        assert_eq!(
            eval_rendered(&mut env, "to_unit(32 °F, \"°C\")").unwrap(),
            "0 °C"
        );
    }

    #[test]
    fn reports_new_error_variants() {
        let mut env = Environment::new();
        assert_eq!(
            eval_rendered(&mut env, "1 / 0").unwrap_err(),
            "division by zero"
        );
        assert_eq!(
            eval_rendered(&mut env, "20 °C * 2").unwrap_err(),
            "temperature points do not support this operation"
        );
        assert_eq!(
            eval_rendered(&mut env, "\"x\" + 1").unwrap_err(),
            "expected a number or quantity, found a string"
        );
    }

    #[test]
    fn formats_vectors_matrices_ranges_and_their_errors() {
        let mut env = Environment::new();
        assert_eq!(
            eval_rendered(&mut env, "v := [1, 2, 3]").unwrap(),
            "[1, 2, 3]"
        );
        assert_eq!(eval_rendered(&mut env, "v[1]").unwrap(), "2");
        assert_eq!(eval_rendered(&mut env, "v * 2").unwrap(), "[2, 4, 6]");
        assert_eq!(
            eval_rendered(&mut env, "A := [1, 2; 3, 4]").unwrap(),
            "[1, 2; 3, 4]"
        );
        assert_eq!(eval_rendered(&mut env, "A * [5, 6]").unwrap(), "[17, 39]");
        assert_eq!(eval_rendered(&mut env, "rows(A)").unwrap(), "2");
        assert_eq!(eval_rendered(&mut env, "cols(A)").unwrap(), "2");
        assert_eq!(
            eval_rendered(&mut env, "r := 0, 2 .. 10").unwrap(),
            "0, 2 .. 10"
        );
        assert_eq!(
            eval_rendered(&mut env, "values(r)").unwrap(),
            "[0, 2, 4, 6, 8, 10]"
        );
        assert_eq!(eval_rendered(&mut env, "length(r)").unwrap(), "6");
        assert_eq!(eval_rendered(&mut env, "sum(r)").unwrap(), "30");
        assert_eq!(
            eval_rendered(&mut env, "q := 0 cm, 1 cm .. 10 cm").unwrap(),
            "0, 1 .. 10 cm"
        );
        assert_eq!(eval_rendered(&mut env, "values(q)[2]").unwrap(), "2 cm");
        assert_eq!(
            eval_rendered(&mut env, "u := [1 m, 25 cm]").unwrap(),
            "[1 m, 25 cm]"
        );
        assert_eq!(eval_rendered(&mut env, "u[0]").unwrap(), "1 m");

        assert_eq!(
            eval_rendered(&mut env, "v[3]").unwrap_err(),
            "index 3 out of bounds for index (length 3)"
        );
        assert_eq!(
            eval_rendered(&mut env, "v[-1]").unwrap_err(),
            "negative index out of bounds for index (length 3)"
        );
        assert_eq!(
            eval_rendered(&mut env, "A[2, 0]").unwrap_err(),
            "index 2 out of bounds for row (length 2)"
        );
        assert_eq!(
            eval_rendered(&mut env, "A[0, 2]").unwrap_err(),
            "index 2 out of bounds for column (length 2)"
        );
        assert_eq!(
            eval_rendered(&mut env, "0, 0 .. 5").unwrap_err(),
            "invalid range: step must be non-zero"
        );
        assert_eq!(
            eval_rendered(&mut env, "0..2000000").unwrap_err(),
            "range exceeds maximum length of 1000000"
        );
        assert_eq!(
            eval_rendered(&mut env, "r[6]").unwrap_err(),
            "index 6 out of bounds for index (length 6)"
        );
        assert_eq!(eval_rendered(&mut env, "[1, 2] * [3, 4]").unwrap(), "11");
        assert_eq!(
            eval_rendered(&mut env, "[1, 2] * [3, 4, 5]").unwrap_err(),
            "invalid function argument: dot product requires equal vector lengths, got 2 and 3"
        );
        assert_eq!(
            eval_rendered(&mut env, "[1, 2; 3]").unwrap_err(),
            "parse error at 9: matrix rows must have the same number of columns"
        );
    }

    #[test]
    fn evaluates_user_functions_closures_recursion_and_reports_errors() {
        let mut env = Environment::new();
        assert_eq!(
            eval_rendered(&mut env, "f(x, y) := x^2 + y^2").unwrap(),
            "f(x, y)"
        );
        assert_eq!(eval_rendered(&mut env, "f(3, 4)").unwrap(), "25");
        assert_eq!(eval_rendered(&mut env, "f(3 m, 4 m)").unwrap(), "25 m^2");

        assert_eq!(eval_rendered(&mut env, "a := 2").unwrap(), "2");
        assert_eq!(eval_rendered(&mut env, "g(x) := a * x").unwrap(), "g(x)");
        assert_eq!(eval_rendered(&mut env, "a := 10").unwrap(), "10");
        assert_eq!(eval_rendered(&mut env, "g(3)").unwrap(), "6");

        assert_eq!(
            eval_rendered(&mut env, "fact(n) := if(n <= 1, 1, n * fact(n - 1))").unwrap(),
            "fact(n)"
        );
        assert_eq!(eval_rendered(&mut env, "fact(5)").unwrap(), "120");
        assert_eq!(
            eval_rendered(&mut env, "fact(100000)").unwrap_err(),
            "recursion limit of 256 exceeded while calling fact"
        );
        assert_eq!(
            eval_rendered(&mut env, "f(1)").unwrap_err(),
            "function f expects 2 argument(s), got 1"
        );
        assert_eq!(
            eval_rendered(&mut env, "f(1 m, 1 s)").unwrap_err(),
            "the units in this expression do not match"
        );
        assert_eq!(
            eval_rendered(&mut env, "missing(1)").unwrap_err(),
            "this function is undefined: missing"
        );
        assert_eq!(
            eval_rendered(&mut env, "f(1, 1, 1)").unwrap_err(),
            "function f expects 2 argument(s), got 3"
        );
        assert_eq!(
            eval_rendered(&mut env, "f(x, x) := x").unwrap_err(),
            "parse error at 5: duplicate parameter name: x"
        );
    }

    #[test]
    fn text_evaluation_skips_comments_and_collects_errors() {
        let report = evaluate_text(
            "# comment\nx := 2\nmissing =\nx =\n",
            Path::new("sheet.txt"),
        );
        assert_eq!(report.checked, 3);
        assert_eq!(report.successes.len(), 2);
        assert_eq!(report.failures.len(), 1);
        assert_eq!(
            report.failures[0].location,
            Location::Line {
                line: 3,
                input: "missing =".to_string()
            }
        );
    }
}
