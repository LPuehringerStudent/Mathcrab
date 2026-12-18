//! Loading and evaluation of text and `.mcdx` worksheets.

use std::path::Path;

use mathcrab_core::{Environment, FormatOptions, Value, format_value};
use mathcrab_document::{RegionKind, Worksheet, read_mcdx_bytes};
use mathcrab_parser::parse_statement;

/// Format an evaluated value for human-readable output.
pub(crate) fn format_result(value: &Value) -> String {
    format_value(value, &FormatOptions::default())
}

/// Which input format produced an evaluation report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceKind {
    Text,
    Mcdx,
}

impl SourceKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Mcdx => "mcdx",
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
}

impl EvalReport {
    pub(crate) fn is_ok(&self) -> bool {
        self.failures.is_empty()
    }
}

/// Errors encountered while reading worksheet bytes from disk or importing `.mcdx`.
#[derive(Debug)]
pub(crate) enum LoadError {
    Io(String),
    Import(String),
}

impl LoadError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Io(message) | Self::Import(message) => message,
        }
    }
}

/// Read a plain-text worksheet as UTF-8.
pub(crate) fn read_text_worksheet(path: &Path) -> Result<String, LoadError> {
    let bytes = std::fs::read(path)
        .map_err(|error| LoadError::Io(format!("cannot read {}: {error}", path.display())))?;
    String::from_utf8(bytes).map_err(|error| {
        LoadError::Io(format!(
            "cannot read {}: file is not valid UTF-8 ({error})",
            path.display()
        ))
    })
}

/// Read an `.mcdx` archive and map it into the worksheet document model.
pub(crate) fn read_mcdx_worksheet(path: &Path) -> Result<Worksheet, LoadError> {
    let bytes = std::fs::read(path)
        .map_err(|error| LoadError::Io(format!("cannot read {}: {error}", path.display())))?;
    read_mcdx_bytes(&bytes)
        .map_err(|error| LoadError::Import(format!("cannot import {}: {error}", path.display())))
}

/// Parse and execute one text line against an environment.
pub(crate) fn eval_statement(env: &mut Environment, line: &str) -> Result<Value, String> {
    let statement = parse_statement(line).map_err(|error| error.to_string())?;
    env.exec(&statement).map_err(|error| error.to_string())
}

/// Evaluate a line-based text worksheet in reading (line) order.
pub(crate) fn evaluate_text(src: &str) -> EvalReport {
    let mut env = Environment::new();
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
        match eval_statement(&mut env, line) {
            Ok(value) => report.successes.push(Success { location, value }),
            Err(message) => report.failures.push(Failure { location, message }),
        }
    }
    report
}

/// Evaluate the math regions of an imported worksheet in reading order.
pub(crate) fn evaluate_mcdx(worksheet: &Worksheet) -> EvalReport {
    let mut env = Environment::new();
    let mut report = EvalReport::default();
    for region in worksheet.in_reading_order() {
        let RegionKind::Math(statement) = &region.kind else {
            continue;
        };
        let location = Location::Region {
            id: region.id,
            x: region.pos.x,
            y: region.pos.y,
        };
        report.checked += 1;
        match env.exec(statement) {
            Ok(value) => report.successes.push(Success { location, value }),
            Err(error) => report.failures.push(Failure {
                location,
                message: error.to_string(),
            }),
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_rendered(env: &mut Environment, line: &str) -> Result<String, String> {
        eval_statement(env, line).map(|value| format_result(&value))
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
    fn text_evaluation_skips_comments_and_collects_errors() {
        let report = evaluate_text("# comment\nx := 2\nmissing =\nx =\n");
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
