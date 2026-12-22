//! Text and JSON rendering for evaluation reports.

use std::fmt::Write as _;
use std::path::Path;

use crate::eval::{EvalReport, Failure, Location, SourceKind, Success};
use mathcrab_core::{Number, Value};

/// Render successful statement results in the legacy text format.
pub(crate) fn render_successes_text(report: &EvalReport) -> String {
    let mut out = String::new();
    for success in &report.successes {
        match &success.location {
            Location::Line { input, .. } => {
                let _ = writeln!(out, "{input:<40} → {}", report.format_success(success));
            }
            Location::Region { id, x, y } => {
                let _ = writeln!(
                    out,
                    "region {id} ({x}, {y}) → {}",
                    report.format_success(success)
                );
            }
        }
    }
    out
}

/// Render failure diagnostics as one line per failure.
pub(crate) fn render_failures_text(report: &EvalReport) -> String {
    let mut out = String::new();
    for failure in &report.failures {
        let label = match &failure.location {
            Location::Line { line, .. } => format!("line {line}"),
            Location::Region { id, x, y } => format!("region {id} ({x}, {y})"),
        };
        let _ = writeln!(out, "{label}: {}", failure.message);
    }
    out
}

/// Render the `check` success summary.
pub(crate) fn render_check_summary_text(report: &EvalReport, source: SourceKind) -> String {
    let noun = match source {
        SourceKind::Text => {
            if report.checked == 1 {
                "statement"
            } else {
                "statements"
            }
        }
        SourceKind::Mcdx | SourceKind::Mcrab => {
            if report.checked == 1 {
                "region"
            } else {
                "regions"
            }
        }
    };
    format!("ok: {} {noun}\n", report.checked)
}

/// Render a `run`/`import` report as compact JSON.
pub(crate) fn render_run_json(report: &EvalReport, command: &str, source: SourceKind) -> String {
    let mut out = String::new();
    out.push_str("{\"ok\":");
    out.push_str(bool_str(report.is_ok()));
    out.push_str(",\"command\":");
    push_json_string(&mut out, command);
    out.push_str(",\"source_kind\":");
    push_json_string(&mut out, source.as_str());
    out.push_str(",\"results\":[");
    for (index, success) in report.successes.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_success_json(&mut out, success, &report.options);
    }
    out.push_str("],\"errors\":[");
    for (index, failure) in report.failures.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_failure_json(&mut out, failure);
    }
    out.push_str("]}");
    out
}

/// Render a `check` report as compact JSON.
pub(crate) fn render_check_json(report: &EvalReport, source: SourceKind) -> String {
    let mut out = String::new();
    out.push_str("{\"ok\":");
    out.push_str(bool_str(report.is_ok()));
    out.push_str(",\"command\":\"check\",\"source_kind\":");
    push_json_string(&mut out, source.as_str());
    let _ = write!(out, ",\"checked\":{},\"errors\":[", report.checked);
    for (index, failure) in report.failures.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_failure_json(&mut out, failure);
    }
    out.push_str("]}");
    out
}

/// Render a load failure for `run`/`import` as compact JSON.
pub(crate) fn render_run_load_error_json(
    command: &str,
    source: SourceKind,
    message: &str,
) -> String {
    let mut out = String::new();
    out.push_str("{\"ok\":false,\"command\":");
    push_json_string(&mut out, command);
    out.push_str(",\"source_kind\":");
    push_json_string(&mut out, source.as_str());
    out.push_str(",\"results\":[],\"errors\":[");
    push_message_json(&mut out, message);
    out.push_str("]}");
    out
}

/// Render a load failure for `check` as compact JSON.
pub(crate) fn render_check_load_error_json(source: SourceKind, message: &str) -> String {
    let mut out = String::new();
    out.push_str("{\"ok\":false,\"command\":\"check\",\"source_kind\":");
    push_json_string(&mut out, source.as_str());
    out.push_str(",\"checked\":0,\"errors\":[");
    push_message_json(&mut out, message);
    out.push_str("]}");
    out
}

/// Render a successful `convert` summary as text.
pub(crate) fn render_convert_success_text(input: &Path, output: &Path, regions: usize) -> String {
    let noun = if regions == 1 { "region" } else { "regions" };
    format!(
        "converted {} -> {} ({regions} {noun})\n",
        input.display(),
        output.display()
    )
}

/// Render a successful `convert` summary as compact JSON.
pub(crate) fn render_convert_success_json(
    input: &str,
    output: &str,
    regions: usize,
    target_kind: &str,
    warnings: &[mathcrab_document::McdxWarning],
) -> String {
    let mut out = String::new();
    out.push_str("{\"ok\":true,\"command\":\"convert\",\"source_kind\":\"mcdx\"");
    out.push_str(",\"target_kind\":");
    push_json_string(&mut out, target_kind);
    out.push_str(",\"input\":");
    push_json_string(&mut out, input);
    out.push_str(",\"output\":");
    push_json_string(&mut out, output);
    let _ = write!(out, ",\"regions\":{regions}");
    if !warnings.is_empty() {
        out.push_str(",\"warnings\":[");
        for (index, warning) in warnings.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            push_json_string(&mut out, &warning.to_string());
        }
        out.push(']');
    }
    out.push('}');
    out
}

/// Render a failed `convert` result as compact JSON.
pub(crate) fn render_convert_error_json(message: &str, target_kind: &str) -> String {
    let mut out = String::new();
    out.push_str("{\"ok\":false,\"command\":\"convert\",\"source_kind\":\"mcdx\"");
    out.push_str(",\"target_kind\":");
    push_json_string(&mut out, target_kind);
    out.push_str(",\"errors\":[");
    push_message_json(&mut out, message);
    out.push_str("]}");
    out
}

fn bool_str(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn push_success_json(out: &mut String, success: &Success, options: &mathcrab_core::FormatOptions) {
    out.push('{');
    push_location_fields(out, &success.location);
    let (numeric, dimension) = match &success.value {
        Value::Number(Number::Real(x)) => (Some(*x), String::new()),
        Value::Quantity(q) => match q.value {
            Number::Real(x) => (Some(x), q.dim.to_string()),
            Number::Complex(_) => (None, q.dim.to_string()),
        },
        _ => (None, String::new()),
    };
    out.push_str(",\"value\":");
    match numeric {
        Some(value) => push_json_f64(out, value),
        None => out.push_str("null"),
    }
    out.push_str(",\"dimension\":");
    push_json_string(out, &dimension);
    out.push_str(",\"display\":");
    let display = success
        .display
        .clone()
        .unwrap_or_else(|| mathcrab_core::format_value(&success.value, options));
    push_json_string(out, &display);
    out.push('}');
}

fn push_failure_json(out: &mut String, failure: &Failure) {
    out.push('{');
    push_location_fields(out, &failure.location);
    out.push_str(",\"message\":");
    push_json_string(out, &failure.message);
    out.push('}');
}

fn push_location_fields(out: &mut String, location: &Location) {
    match location {
        Location::Line { line, input } => {
            let _ = write!(out, "\"line\":{line},\"input\":");
            push_json_string(out, input);
        }
        Location::Region { id, x, y } => {
            let _ = write!(out, "\"region_id\":{id},\"x\":");
            push_json_f32(out, *x);
            out.push_str(",\"y\":");
            push_json_f32(out, *y);
        }
    }
}

fn push_message_json(out: &mut String, message: &str) {
    out.push_str("{\"message\":");
    push_json_string(out, message);
    out.push('}');
}

fn push_json_f64(out: &mut String, value: f64) {
    if value.is_finite() {
        let _ = write!(out, "{value}");
    } else {
        out.push_str("null");
    }
}

fn push_json_f32(out: &mut String, value: f32) {
    if value.is_finite() {
        let _ = write!(out, "{value}");
    } else {
        out.push_str("null");
    }
}

fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_string_escapes_quotes_controls_and_backslashes() {
        let mut out = String::new();
        push_json_string(&mut out, "a\"b\\c\n\t\u{01}");
        assert_eq!(out, "\"a\\\"b\\\\c\\n\\t\\u0001\"");
    }

    #[test]
    fn non_finite_values_serialize_as_null() {
        let mut out = String::new();
        push_json_f64(&mut out, f64::INFINITY);
        push_json_f64(&mut out, f64::NAN);
        push_json_f64(&mut out, 1.5);
        out.push(' ');
        push_json_f32(&mut out, f32::NEG_INFINITY);
        out.push(' ');
        push_json_f32(&mut out, 2.25);
        assert_eq!(out, "nullnull1.5 null 2.25");
    }
}
