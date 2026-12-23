//! `mathcrab` — command-line worksheet evaluator and runner.
//!
//! Legacy invocations are preserved:
//!
//! ```text
//! mathcrab <file>       evaluate each non-empty line of a text worksheet
//! mathcrab -e "<expr>"  evaluate a single expression
//! ```
//!
//! Worksheet subcommands add reading-order evaluation, `.mcdx` import, native
//! `.mcrab` support, validation, conversion and machine-readable output:
//!
//! ```text
//! mathcrab run [--format text|json] [--mcdx] <file>
//! mathcrab import [--format text|json] <file.mcdx>
//! mathcrab check [--format text|json] [--mcdx] <file>
//! mathcrab convert [--format text|json|html|rtf] [--force] <input.mcdx> <output.mcrab|.html|.rtf>
//! ```
//!
//! `run` and `check` auto-detect `.mcrab` and `.mcdx` by extension; `.mcdx` wins
//! when `--mcdx` is passed explicitly. Exit codes are deterministic: `0` success,
//! `1` worksheet parse/evaluation error, `2` invalid command-line usage, `3`
//! input/output error, `4` `.mcdx` import or `.mcrab` format error.

mod args;
mod eval;
mod render;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use mathcrab_core::{Environment, FormatOptions, format_value};
use mathcrab_document::{
    ExportContext, McdxWarning, McrabError, worksheet_to_html_with_context,
    worksheet_to_rtf_with_context, write_mcrab_path,
};

use args::{Command, ConvertFormat, ConvertTarget, OutputFormat, Subcommand, has_extension};
use eval::{
    EvalReport, LoadError, Session, SourceKind, evaluate_text, evaluate_worksheet,
    read_mcdx_worksheet_report, read_mcrab_worksheet, read_text_worksheet, worksheet_io_policy,
};
use render::{
    render_check_json, render_check_load_error_json, render_check_summary_text,
    render_convert_error_json, render_convert_success_json, render_convert_success_text,
    render_failures_text, render_run_json, render_run_load_error_json, render_successes_text,
};

const EXIT_OK: u8 = 0;
const EXIT_WORKSHEET: u8 = 1;
const EXIT_USAGE: u8 = 2;
const EXIT_IO: u8 = 3;
const EXIT_IMPORT: u8 = 4;

fn main() -> ExitCode {
    // Deep user-function recursion at the RFC limit needs a larger stack in
    // debug builds; the Windows main thread defaults to a small stack.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(run_cli)
        .expect("spawn CLI thread")
        .join()
        .unwrap_or(ExitCode::FAILURE)
}

fn run_cli() -> ExitCode {
    let raw_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match args::parse_args(&raw_args) {
        Ok(command) => ExitCode::from(run_command(command)),
        Err(message) => {
            let text = format!("error: {message}\n{}\n", args::USAGE);
            let _ = write_stderr(&text);
            ExitCode::from(EXIT_USAGE)
        }
    }
}

fn run_command(command: Command) -> u8 {
    match command {
        Command::Help => match write_stdout(args::HELP) {
            Ok(()) => EXIT_OK,
            Err(error) => output_error(error),
        },
        Command::Version => {
            let text = format!("mathcrab {}\n", env!("CARGO_PKG_VERSION"));
            match write_stdout(&text) {
                Ok(()) => EXIT_OK,
                Err(error) => output_error(error),
            }
        }
        Command::Eval { expression } => {
            if run_legacy_text(&expression, Environment::new()) {
                EXIT_OK
            } else {
                EXIT_WORKSHEET
            }
        }
        Command::LegacyFile { path } => {
            if has_extension(&path, "mcrab") {
                execute_worksheet(Subcommand::Run, &path, false, OutputFormat::Text)
            } else {
                match read_text_worksheet(&path) {
                    Ok(src) => {
                        if run_legacy_text(
                            &src,
                            Environment::new().with_io_policy(worksheet_io_policy(&path)),
                        ) {
                            EXIT_OK
                        } else {
                            EXIT_WORKSHEET
                        }
                    }
                    Err(error) => {
                        let _ = write_stderr(&format!("{}\n", error.message()));
                        load_error_code(&error)
                    }
                }
            }
        }
        Command::Worksheet {
            subcommand,
            path,
            force_mcdx,
            format,
        } => execute_worksheet(subcommand, &path, force_mcdx, format),
        Command::Convert {
            input,
            output,
            force,
            format,
            target,
        } => execute_convert(&input, &output, force, format, target),
    }
}

/// Evaluate a line-based source exactly like the original CLI.
fn run_legacy_text(src: &str, env: Environment) -> bool {
    let mut session = Session::for_text(env, src);
    let mut ok = true;
    for (n, line) in src.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match session.eval_line(line) {
            Ok((v, display)) => println!(
                "{line:<40} → {}",
                display.unwrap_or_else(|| format_value(&v, &FormatOptions::default()))
            ),
            Err(e) => {
                eprintln!("line {}: {e}", n + 1);
                ok = false;
            }
        }
    }
    ok
}

fn execute_worksheet(
    subcommand: Subcommand,
    path: &Path,
    force_mcdx: bool,
    format: OutputFormat,
) -> u8 {
    let source = if force_mcdx || has_extension(path, "mcdx") {
        SourceKind::Mcdx
    } else if has_extension(path, "mcrab") {
        SourceKind::Mcrab
    } else {
        SourceKind::Text
    };
    let command = subcommand.name();
    let checked_only = subcommand == Subcommand::Check;

    let report = match source {
        SourceKind::Mcdx => match read_mcdx_worksheet_report(path) {
            Ok(import) => {
                emit_mcdx_warnings(&import.warnings);
                evaluate_worksheet(&import.worksheet, path)
            }
            Err(error) => {
                return report_load_error(&error, command, source, format, checked_only);
            }
        },
        SourceKind::Mcrab => match read_mcrab_worksheet(path) {
            Ok(worksheet) => evaluate_worksheet(&worksheet, path),
            Err(error) => {
                return report_load_error(&error, command, source, format, checked_only);
            }
        },
        SourceKind::Text => match read_text_worksheet(path) {
            Ok(src) => evaluate_text(&src, path),
            Err(error) => {
                return report_load_error(&error, command, source, format, checked_only);
            }
        },
    };

    emit_report(&report, command, source, format, checked_only)
}

fn execute_convert(
    input: &Path,
    output: &Path,
    force: bool,
    format: ConvertFormat,
    target: ConvertTarget,
) -> u8 {
    let import = match read_mcdx_worksheet_report(input) {
        Ok(import) => import,
        Err(error) => {
            return report_convert_error(error.message(), load_error_code(&error), format, target);
        }
    };
    emit_mcdx_warnings(&import.warnings);
    let worksheet = &import.worksheet;

    if !force {
        match std::fs::symlink_metadata(output) {
            Ok(_) => {
                let message = format!(
                    "cannot write {}: output file already exists (use --force to overwrite)",
                    output.display()
                );
                return report_convert_error(&message, EXIT_IO, format, target);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                let message = format!("cannot write {}: {error}", output.display());
                return report_convert_error(&message, EXIT_IO, format, target);
            }
        }
    }

    let write_result = match target {
        ConvertTarget::Mcrab => write_mcrab_path(output, worksheet).map_err(|error| {
            let load_error = match error {
                McrabError::Io(io) => {
                    LoadError::Io(format!("cannot write {}: {io}", output.display()))
                }
                other => LoadError::Format(format!("cannot write {}: {other}", output.display())),
            };
            (
                load_error.message().to_string(),
                load_error_code(&load_error),
            )
        }),
        ConvertTarget::Html => {
            let context = ExportContext::for_path(worksheet, Some(input));
            write_export_atomic(
                output,
                worksheet_to_html_with_context(worksheet, &context).as_bytes(),
            )
        }
        ConvertTarget::Rtf => {
            let context = ExportContext::for_path(worksheet, Some(input));
            write_export_atomic(
                output,
                worksheet_to_rtf_with_context(worksheet, &context).as_bytes(),
            )
        }
    };
    if let Err((message, code)) = write_result {
        return report_convert_error(&message, code, format, target);
    }

    let regions = worksheet.regions().len();
    let text = match format {
        ConvertFormat::Json => format!(
            "{}\n",
            render_convert_success_json(
                &input.to_string_lossy(),
                &output.to_string_lossy(),
                regions,
                target.as_str(),
                &import.warnings
            )
        ),
        ConvertFormat::Text | ConvertFormat::Html | ConvertFormat::Rtf => {
            render_convert_success_text(input, output, regions)
        }
    };
    if let Err(error) = write_stdout(&text) {
        return output_error(error);
    }
    EXIT_OK
}

fn emit_mcdx_warnings(warnings: &[McdxWarning]) {
    if warnings.is_empty() {
        return;
    }
    let mut text = String::new();
    for warning in warnings {
        text.push_str("warning: ");
        text.push_str(&warning.to_string());
        text.push('\n');
    }
    let _ = write_stderr(&text);
}

fn write_export_atomic(output: &Path, bytes: &[u8]) -> Result<(), (String, u8)> {
    let parent = output.parent().filter(|path| !path.as_os_str().is_empty());
    let directory = parent.unwrap_or_else(|| Path::new("."));
    let file_name = output
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            (
                format!("cannot write {}: invalid output path", output.display()),
                EXIT_IO,
            )
        })?;
    let temp_path = directory.join(format!(".{file_name}.{}.tmp", std::process::id()));
    if let Err(error) = std::fs::write(&temp_path, bytes) {
        let _ = std::fs::remove_file(&temp_path);
        return Err((
            format!("cannot write {}: {error}", output.display()),
            EXIT_IO,
        ));
    }
    if let Err(error) = std::fs::rename(&temp_path, output) {
        let _ = std::fs::remove_file(&temp_path);
        return Err((
            format!("cannot write {}: {error}", output.display()),
            EXIT_IO,
        ));
    }
    Ok(())
}

fn report_convert_error(
    message: &str,
    code: u8,
    format: ConvertFormat,
    target: ConvertTarget,
) -> u8 {
    let _ = write_stderr(&format!("{message}\n"));
    if format == ConvertFormat::Json {
        let stdout_text = format!("{}\n", render_convert_error_json(message, target.as_str()));
        if let Err(error) = write_stdout(&stdout_text) {
            return output_error(error);
        }
    }
    code
}

fn load_error_code(error: &LoadError) -> u8 {
    match error {
        LoadError::Io(_) => EXIT_IO,
        LoadError::Import(_) | LoadError::Format(_) => EXIT_IMPORT,
    }
}

fn report_load_error(
    error: &LoadError,
    command: &str,
    source: SourceKind,
    format: OutputFormat,
    checked_only: bool,
) -> u8 {
    let message = error.message();
    let stderr_text = format!("{message}\n");
    let _ = write_stderr(&stderr_text);
    if format == OutputFormat::Json {
        let json = if checked_only {
            render_check_load_error_json(source, message)
        } else {
            render_run_load_error_json(command, source, message)
        };
        let stdout_text = format!("{json}\n");
        if let Err(write_error) = write_stdout(&stdout_text) {
            return output_error(write_error);
        }
    }
    load_error_code(error)
}

fn emit_report(
    report: &EvalReport,
    command: &str,
    source: SourceKind,
    format: OutputFormat,
    checked_only: bool,
) -> u8 {
    let errors = render_failures_text(report);
    if !errors.is_empty()
        && let Err(error) = write_stderr(&errors)
    {
        return output_error(error);
    }

    let output = if checked_only {
        match format {
            OutputFormat::Text => {
                if report.is_ok() {
                    render_check_summary_text(report, source)
                } else {
                    String::new()
                }
            }
            OutputFormat::Json => format!("{}\n", render_check_json(report, source)),
        }
    } else {
        match format {
            OutputFormat::Text => render_successes_text(report),
            OutputFormat::Json => format!("{}\n", render_run_json(report, command, source)),
        }
    };

    if !output.is_empty()
        && let Err(error) = write_stdout(&output)
    {
        return output_error(error);
    }

    if report.is_ok() {
        EXIT_OK
    } else {
        EXIT_WORKSHEET
    }
}

fn write_stdout(text: &str) -> Result<(), io::Error> {
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.flush()
}

fn write_stderr(text: &str) -> Result<(), io::Error> {
    let mut err = io::stderr().lock();
    err.write_all(text.as_bytes())?;
    err.flush()
}

fn output_error(error: io::Error) -> u8 {
    let text = format!("cannot write output: {error}\n");
    let _ = write_stderr(&text);
    EXIT_IO
}
