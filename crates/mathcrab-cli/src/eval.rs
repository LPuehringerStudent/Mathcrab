//! Loading and evaluation of text, `.mcdx`, and native `.mcrab` worksheets.

use std::path::Path;

use mathcrab_core::{
    Environment, FormatOptions, Statement, Value, format_value, format_value_in_unit,
};
use mathcrab_document::solve_block::{SolveBlockEvaluation, bind_solution, evaluate_solve_block};
use mathcrab_document::symbolic::SymbolicSeeds;
use mathcrab_document::{
    ImportReport, McrabError, RegionKind, SolveBlock, SolveBlockRole, Worksheet,
    environment_for_settings, read_mcdx_bytes_with_report, read_mcrab_path,
};
use mathcrab_io::IoPolicy;
use mathcrab_parser::parse_statement;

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

/// Execution state shared by the statements of one worksheet.
pub(crate) struct Session {
    env: Environment,
    /// Definitions seen so far; `None` when nothing is evaluated symbolically.
    seeds: Option<SymbolicSeeds>,
}

impl Session {
    /// A session keeping definitions for symbolic statements if `symbolic`.
    pub(crate) fn new(env: Environment, symbolic: bool) -> Self {
        Self {
            env,
            seeds: symbolic.then(SymbolicSeeds::default),
        }
    }

    /// A session for line-based source text.
    pub(crate) fn for_text(env: Environment, source: &str) -> Self {
        Self::new(env, source.contains("->") || source.contains('→'))
    }

    /// Execute one statement. The second value is the display text of a
    /// symbolic result.
    fn exec(&mut self, statement: &Statement) -> Result<(Value, Option<String>), String> {
        if statement.symbolic().is_some() {
            return self.exec_symbolic(statement);
        }
        let value = self
            .env
            .exec(statement)
            .map_err(|error| error.to_string())?;
        if let Some(seeds) = &mut self.seeds {
            seeds.define(statement);
        }
        Ok((value, None))
    }

    /// Execute a statement with a symbolic evaluation, using its result for the
    /// definition and the chained numeric evaluation.
    fn exec_symbolic(&mut self, statement: &Statement) -> Result<(Value, Option<String>), String> {
        let seeds = self.seeds.get_or_insert_with(SymbolicSeeds::default);
        let resolved = seeds.resolve(statement);
        seeds.define_resolved(statement, &resolved);
        let symbolic = match &resolved.symbolic {
            Some(Ok(value)) => Ok(value.canonical_text()),
            Some(Err(error)) => Err(error.clone()),
            None => Ok(String::new()),
        };
        if matches!(statement, Statement::SymbolicEval { .. }) {
            let text = symbolic?;
            return Ok((Value::String(text.clone()), Some(text)));
        }
        let value = self.env.exec(&resolved.statement);
        let text = symbolic?;
        let Some(numeric) = statement.chained_numeric() else {
            // Without a value for its variables the definition stays symbolic.
            return Ok((value.unwrap_or(Value::Undefined), Some(text)));
        };
        let value = value.map_err(|error| error.to_string())?;
        let options = FormatOptions::default();
        let shown = match numeric.unit_text() {
            Some(unit) => {
                format_value_in_unit(&value, &unit, &options).map_err(|error| error.to_string())?
            }
            None if numeric.unit.is_some() => {
                return Err("the result unit must be made of units".to_string());
            }
            None => format_value(&value, &options),
        };
        Ok((value, Some(format!("{text} = {shown}"))))
    }

    /// Parse and execute one text line.
    pub(crate) fn eval_line(&mut self, line: &str) -> Result<(Value, Option<String>), String> {
        let statement = parse_statement(line).map_err(|error| error.to_string())?;
        self.exec(&statement)
    }

    /// Evaluate a solve-block container and bind its solution for later
    /// regions.
    pub(crate) fn eval_solve_block(
        &mut self,
        block: &SolveBlock,
        opts: &FormatOptions,
    ) -> Result<SolveBlockEvaluation, String> {
        let evaluation = evaluate_solve_block(block, &self.env, opts)?;
        bind_solution(&mut self.env, &evaluation);
        Ok(evaluation)
    }
}

/// Parse and execute one text line against an environment.
#[cfg(test)]
pub(crate) fn eval_statement(env: &mut Environment, line: &str) -> Result<Value, String> {
    let statement = parse_statement(line).map_err(|error| error.to_string())?;
    env.exec(&statement).map_err(|error| error.to_string())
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
    let env = Environment::new().with_io_policy(worksheet_io_policy(path));
    let mut session = Session::for_text(env, src);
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
        match session.eval_line(line) {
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

fn solve_block_descendant_ids(worksheet: &Worksheet) -> std::collections::BTreeSet<u64> {
    let mut ids = std::collections::BTreeSet::new();
    for region in worksheet.evaluation_order() {
        if let RegionKind::SolveBlock(block) = &region.kind {
            for child in &block.children {
                ids.extend(child.region.ids());
            }
        }
    }
    ids
}

/// A solve block has something to evaluate only when it has an enabled solver
/// region.
fn has_enabled_solver(block: &SolveBlock) -> bool {
    block
        .children
        .iter()
        .any(|child| child.role == SolveBlockRole::Solver && !child.region.disable_calc)
}

/// Display value for a solve-block region result.
fn solve_block_success(
    evaluation: &SolveBlockEvaluation,
    opts: &FormatOptions,
) -> (Value, Option<String>) {
    let value = evaluation
        .solution
        .last()
        .map(|(_, value)| value.clone())
        .unwrap_or(Value::Undefined);
    let display = if !evaluation.result_text.is_empty() {
        evaluation.result_text.clone()
    } else if evaluation.solution.is_empty() {
        String::new()
    } else {
        evaluation
            .solution
            .iter()
            .map(|(name, value)| format!("{name} = {}", format_value(value, opts)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    (value, (!display.is_empty()).then_some(display))
}

/// Evaluate the math regions and inline embedded math of a worksheet
/// (`.mcrab` or imported `.mcdx`) in full evaluation order.
///
/// This includes rich text inline embedded math at its exact paragraph/inline
/// position and math regions nested inside collapsible areas. Solve-block
/// containers are evaluated as a unit, and their solved variables and
/// functions are bound for subsequent regions.
pub(crate) fn evaluate_worksheet(worksheet: &Worksheet, path: &Path) -> EvalReport {
    let env =
        environment_for_settings(&worksheet.calculation).with_io_policy(worksheet_io_policy(path));
    let disabled = worksheet.disabled_region_ids();
    let solve_children = solve_block_descendant_ids(worksheet);
    let math_items = worksheet.evaluation_order_math();
    let symbolic = math_items
        .iter()
        .any(|item| !disabled.contains(&item.region().id) && item.statement().symbolic().is_some());
    let mut session = Session::new(env, symbolic);
    let mut report = EvalReport {
        options: worksheet_format_options(worksheet),
        ..EvalReport::default()
    };
    let options = worksheet_format_options(worksheet);

    // Pre-collect table column statements by region id and hoist global
    // definitions (`≡`) ahead of regular regions, matching Mathcad Prime.
    let mut table_columns: std::collections::BTreeMap<u64, Vec<&Statement>> =
        std::collections::BTreeMap::new();
    let mut hoisted_globals = std::collections::BTreeSet::new();
    for item in &math_items {
        let region = item.region();
        if disabled.contains(&region.id) || solve_children.contains(&region.id) {
            continue;
        }
        if matches!(region.kind, RegionKind::Table(_)) {
            table_columns
                .entry(region.id)
                .or_default()
                .push(item.statement());
        }
        if matches!(
            item.statement().base(),
            Statement::GlobalDefine { .. } | Statement::GlobalDefineDestructure { .. }
        ) {
            hoisted_globals.insert(item.id());
            let location = Location::Region {
                id: item.id(),
                x: region.pos.x,
                y: region.pos.y,
            };
            report.checked += 1;
            match session.exec(item.statement()) {
                Ok((value, display)) => report.successes.push(Success {
                    location,
                    value,
                    display,
                }),
                Err(message) => report.failures.push(Failure { location, message }),
            }
        }
    }

    for region in worksheet.evaluation_order() {
        if disabled.contains(&region.id) || solve_children.contains(&region.id) {
            continue;
        }
        match &region.kind {
            RegionKind::Math(statement) => {
                if hoisted_globals.contains(&region.id) {
                    continue;
                }
                let location = Location::Region {
                    id: region.id,
                    x: region.pos.x,
                    y: region.pos.y,
                };
                report.checked += 1;
                match session.exec(statement) {
                    Ok((value, display)) => report.successes.push(Success {
                        location,
                        value,
                        display,
                    }),
                    Err(message) => report.failures.push(Failure { location, message }),
                }
            }
            RegionKind::RichText(document) => {
                for embedded in document.embedded_math() {
                    if embedded.display_only || hoisted_globals.contains(&embedded.id) {
                        continue;
                    }
                    let location = Location::Region {
                        id: embedded.id,
                        x: region.pos.x,
                        y: region.pos.y,
                    };
                    report.checked += 1;
                    match session.exec(embedded.statement) {
                        Ok((value, display)) => report.successes.push(Success {
                            location,
                            value,
                            display,
                        }),
                        Err(message) => report.failures.push(Failure { location, message }),
                    }
                }
            }
            RegionKind::Table(_) => {
                if let Some(statements) = table_columns.get(&region.id) {
                    for statement in statements {
                        let location = Location::Region {
                            id: region.id,
                            x: region.pos.x,
                            y: region.pos.y,
                        };
                        report.checked += 1;
                        match session.exec(statement) {
                            Ok((value, display)) => report.successes.push(Success {
                                location,
                                value,
                                display,
                            }),
                            Err(message) => report.failures.push(Failure { location, message }),
                        }
                    }
                }
            }
            RegionKind::SolveBlock(block) => {
                if !has_enabled_solver(block) {
                    continue;
                }
                let location = Location::Region {
                    id: region.id,
                    x: region.pos.x,
                    y: region.pos.y,
                };
                report.checked += 1;
                match session.eval_solve_block(block, &options) {
                    Ok(evaluation) => {
                        let (value, display) = solve_block_success(&evaluation, &options);
                        report.successes.push(Success {
                            location,
                            value,
                            display,
                        });
                    }
                    Err(message) => report.failures.push(Failure { location, message }),
                }
            }
            _ => {}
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
