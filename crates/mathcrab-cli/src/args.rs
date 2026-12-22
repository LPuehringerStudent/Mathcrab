//! Command-line argument parsing for the Mathcrab CLI.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Compact usage line printed after argument errors.
pub(crate) const USAGE: &str = "usage: mathcrab <file> | mathcrab -e \"<expr>\" | \
mathcrab run|import|check [--format text|json] [--mcdx] <file> | \
mathcrab convert [--format text|json|html|rtf] [--force] <input.mcdx> <output.mcrab|.html|.rtf>";

/// Full help text printed by `--help` and subcommand `--help`.
pub(crate) const HELP: &str = "\
Mathcrab command-line worksheet evaluator

Usage:
  mathcrab <file>                          Evaluate a text or .mcrab worksheet
  mathcrab -e \"<expr>\"                     Evaluate one expression
  mathcrab run [OPTIONS] <file>            Evaluate a text, .mcdx, or .mcrab worksheet
  mathcrab import [OPTIONS] <file.mcdx>    Import and evaluate an .mcdx worksheet
  mathcrab check [OPTIONS] <file>          Parse and evaluate, reporting errors only
  mathcrab convert [OPTIONS] <input.mcdx> <output.mcrab>
                                           Convert an .mcdx worksheet to canonical .mcrab
  mathcrab convert [OPTIONS] <input.mcdx> <output.html|output.rtf>
                                           Export an .mcdx worksheet to HTML or RTF
  mathcrab --help                          Show this help
  mathcrab --version                       Show the program version

Worksheet input:
  run and check auto-detect the input format by extension: .mcrab is read
  through the native Mathcrab worksheet format, .mcdx is imported from a Mathcad
  archive, and any other extension is evaluated as a line-oriented text worksheet.
  import always treats its input as .mcdx. --mcdx forces .mcdx handling.

Options:
  --format text|json   Output results as text (default) or JSON
                       (convert also accepts html or rtf to choose the output format)
  --mcdx               Treat <file> as an .mcdx archive (also detected by extension)
  --force              In convert, overwrite an existing output file
  -h, --help           Show this help
  -V, --version        Show the program version

convert:
  Reads <input.mcdx> with the .mcdx importer and writes canonical .mcrab, a
  self-contained HTML document, or RTF depending on the output extension
  (.mcrab, .html/.htm, .rtf) or an explicit --format html|rtf. Existing output
  files are rejected unless --force is given; failed imports or writes leave no
  partial output. Text and math regions keep their positions, text, and AST.
  Non-fatal import warnings are reported on stderr.

JSON output:
  run/import: {\"ok\":bool,\"command\":...,\"source_kind\":\"text\"|\"mcdx\"|\"mcrab\",
               \"results\":[...],\"errors\":[...]}
  check:      {\"ok\":bool,\"command\":\"check\",\"source_kind\":...,\"checked\":N,
               \"errors\":[...]}
  convert:    {\"ok\":true,\"command\":\"convert\",\"source_kind\":\"mcdx\",
               \"target_kind\":\"mcrab\",\"input\":\"...\",\"output\":\"...\",
               \"regions\":N}
              {\"ok\":false,\"command\":\"convert\",\"source_kind\":\"mcdx\",
               \"target_kind\":\"mcrab\",\"errors\":[{\"message\":\"...\"}]}

Exit codes:
  0  success
  1  worksheet parse or evaluation error
  2  invalid command-line usage
  3  input/output error (including refusing to overwrite without --force)
  4  .mcdx import or .mcrab format error
";

/// Output format for `run`, `import` and `check`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputFormat {
    Text,
    Json,
}

/// Output format for `convert`: report format and/or export target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConvertFormat {
    Text,
    Json,
    Html,
    Rtf,
}

/// Document format written by `convert`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConvertTarget {
    Mcrab,
    Html,
    Rtf,
}

impl ConvertTarget {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Mcrab => "mcrab",
            Self::Html => "html",
            Self::Rtf => "rtf",
        }
    }
}

/// Worksheet subcommands that share path, format and import options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Subcommand {
    Run,
    Import,
    Check,
}

impl Subcommand {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Import => "import",
            Self::Check => "check",
        }
    }
}

/// Parsed command line invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Help,
    Version,
    Eval {
        expression: String,
    },
    LegacyFile {
        path: PathBuf,
    },
    Worksheet {
        subcommand: Subcommand,
        path: PathBuf,
        force_mcdx: bool,
        format: OutputFormat,
    },
    Convert {
        input: PathBuf,
        output: PathBuf,
        force: bool,
        format: ConvertFormat,
        target: ConvertTarget,
    },
}

/// True when `path` ends with `expected` extension, ASCII case-insensitively.
pub(crate) fn has_extension(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(expected))
}

/// Parse program arguments (without the executable name).
pub(crate) fn parse_args(args: &[OsString]) -> Result<Command, String> {
    let Some(first) = args.first() else {
        return Err("missing worksheet or command".to_string());
    };

    match first.to_str() {
        Some("-h" | "--help") => {
            if args.len() == 1 {
                Ok(Command::Help)
            } else {
                Err(format!(
                    "unexpected argument '{}'",
                    args[1].to_string_lossy()
                ))
            }
        }
        Some("-V" | "--version") => {
            if args.len() == 1 {
                Ok(Command::Version)
            } else {
                Err(format!(
                    "unexpected argument '{}'",
                    args[1].to_string_lossy()
                ))
            }
        }
        Some("-e") => match args {
            [_, expression] => match expression.to_str() {
                Some(expression) => Ok(Command::Eval {
                    expression: expression.to_string(),
                }),
                None => Err("expression after -e is not valid UTF-8".to_string()),
            },
            _ => Err("-e expects exactly one expression argument".to_string()),
        },
        Some("run") => parse_worksheet(Subcommand::Run, &args[1..]),
        Some("import") => parse_worksheet(Subcommand::Import, &args[1..]),
        Some("check") => parse_worksheet(Subcommand::Check, &args[1..]),
        Some("convert") => parse_convert(&args[1..]),
        Some(option) if option.starts_with('-') => Err(format!("unknown option '{option}'")),
        _ => {
            if args.len() == 1 {
                Ok(Command::LegacyFile {
                    path: PathBuf::from(first.clone()),
                })
            } else {
                Err(format!(
                    "unexpected argument '{}'",
                    args[1].to_string_lossy()
                ))
            }
        }
    }
}

fn parse_worksheet(subcommand: Subcommand, args: &[OsString]) -> Result<Command, String> {
    let mut format = OutputFormat::Text;
    let mut force_mcdx = subcommand == Subcommand::Import;
    let mut path: Option<PathBuf> = None;
    let mut positional_only = false;
    let mut index = 0;

    while index < args.len() {
        let arg = &args[index];
        if !positional_only {
            match arg.to_str() {
                Some("--") => {
                    positional_only = true;
                    index += 1;
                    continue;
                }
                Some("-h" | "--help") => return Ok(Command::Help),
                Some("--mcdx") => {
                    force_mcdx = true;
                    index += 1;
                    continue;
                }
                Some("--format") => {
                    let Some(value) = args.get(index + 1) else {
                        return Err("--format requires a value: text or json".to_string());
                    };
                    format = parse_format(value)?;
                    index += 2;
                    continue;
                }
                Some(option) if option.starts_with("--format=") => {
                    let value = &option["--format=".len()..];
                    format = parse_format_value(value)?;
                    index += 1;
                    continue;
                }
                Some(option) if option.starts_with('-') && option != "-" => {
                    return Err(format!("unknown option '{option}'"));
                }
                _ => {}
            }
        }

        if let Some(existing) = &path {
            return Err(format!(
                "unexpected extra argument '{}' after '{}'",
                arg.to_string_lossy(),
                existing.display()
            ));
        }
        path = Some(PathBuf::from(arg.clone()));
        index += 1;
    }

    let Some(path) = path else {
        return Err(format!(
            "missing worksheet path for '{}'",
            subcommand.name()
        ));
    };
    Ok(Command::Worksheet {
        subcommand,
        path,
        force_mcdx,
        format,
    })
}

fn parse_convert(args: &[OsString]) -> Result<Command, String> {
    let mut format = ConvertFormat::Text;
    let mut force = false;
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut positional_only = false;
    let mut index = 0;

    while index < args.len() {
        let arg = &args[index];
        if !positional_only {
            match arg.to_str() {
                Some("--") => {
                    positional_only = true;
                    index += 1;
                    continue;
                }
                Some("-h" | "--help") => return Ok(Command::Help),
                Some("--force") => {
                    force = true;
                    index += 1;
                    continue;
                }
                Some("--format") => {
                    let Some(value) = args.get(index + 1) else {
                        return Err(
                            "--format requires a value: text, json, html, or rtf".to_string()
                        );
                    };
                    format = parse_convert_format(value)?;
                    index += 2;
                    continue;
                }
                Some(option) if option.starts_with("--format=") => {
                    let value = &option["--format=".len()..];
                    format = parse_convert_format_value(value)?;
                    index += 1;
                    continue;
                }
                Some(option) if option.starts_with('-') && option != "-" => {
                    return Err(format!("unknown option '{option}'"));
                }
                _ => {}
            }
        }

        paths.push(PathBuf::from(arg.clone()));
        index += 1;
    }

    let mut paths = paths.into_iter();
    let Some(input) = paths.next() else {
        return Err("missing input path for 'convert'".to_string());
    };
    let Some(output) = paths.next() else {
        return Err("missing output path for 'convert'".to_string());
    };
    if let Some(extra) = paths.next() {
        return Err(format!(
            "unexpected extra argument '{}' after '{}'",
            extra.to_string_lossy(),
            output.display()
        ));
    }
    let target = match format {
        ConvertFormat::Html => {
            if !(has_extension(&output, "html") || has_extension(&output, "htm")) {
                return Err(format!(
                    "output path '{}' must have a .html or .htm extension with --format html",
                    output.display()
                ));
            }
            ConvertTarget::Html
        }
        ConvertFormat::Rtf => {
            if !has_extension(&output, "rtf") {
                return Err(format!(
                    "output path '{}' must have a .rtf extension with --format rtf",
                    output.display()
                ));
            }
            ConvertTarget::Rtf
        }
        ConvertFormat::Text | ConvertFormat::Json => {
            if has_extension(&output, "mcrab") {
                ConvertTarget::Mcrab
            } else if has_extension(&output, "html") || has_extension(&output, "htm") {
                ConvertTarget::Html
            } else if has_extension(&output, "rtf") {
                ConvertTarget::Rtf
            } else {
                return Err(format!(
                    "output path '{}' must have a .mcrab extension (or .html, .htm, or .rtf)",
                    output.display()
                ));
            }
        }
    };
    Ok(Command::Convert {
        input,
        output,
        force,
        format,
        target,
    })
}

fn parse_convert_format(value: &OsString) -> Result<ConvertFormat, String> {
    match value.to_str() {
        Some(value) => parse_convert_format_value(value),
        None => Err(
            "invalid --format value: not valid UTF-8 (expected 'text', 'json', 'html', or 'rtf')"
                .to_string(),
        ),
    }
}

fn parse_convert_format_value(value: &str) -> Result<ConvertFormat, String> {
    match value {
        "text" => Ok(ConvertFormat::Text),
        "json" => Ok(ConvertFormat::Json),
        "html" => Ok(ConvertFormat::Html),
        "rtf" => Ok(ConvertFormat::Rtf),
        other => Err(format!(
            "invalid --format value '{other}' (expected 'text', 'json', 'html', or 'rtf')"
        )),
    }
}

fn parse_format(value: &OsString) -> Result<OutputFormat, String> {
    match value.to_str() {
        Some(value) => parse_format_value(value),
        None => {
            Err("invalid --format value: not valid UTF-8 (expected 'text' or 'json')".to_string())
        }
    }
}

fn parse_format_value(value: &str) -> Result<OutputFormat, String> {
    match value {
        "text" => Ok(OutputFormat::Text),
        "json" => Ok(OutputFormat::Json),
        other => Err(format!(
            "invalid --format value '{other}' (expected 'text' or 'json')"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_legacy_invocations() {
        assert_eq!(
            parse_args(&args(&["-e", "1 + 2"])),
            Ok(Command::Eval {
                expression: "1 + 2".to_string()
            })
        );
        assert_eq!(
            parse_args(&args(&["sheet.mcrab"])),
            Ok(Command::LegacyFile {
                path: PathBuf::from("sheet.mcrab")
            })
        );
    }

    #[test]
    fn parses_subcommand_options_in_any_order() {
        assert_eq!(
            parse_args(&args(&["run", "sheet.mcrab", "--format=json", "--mcdx"])),
            Ok(Command::Worksheet {
                subcommand: Subcommand::Run,
                path: PathBuf::from("sheet.mcrab"),
                force_mcdx: true,
                format: OutputFormat::Json,
            })
        );
        assert_eq!(
            parse_args(&args(&["import", "--format", "text", "sheet.mcdx"])),
            Ok(Command::Worksheet {
                subcommand: Subcommand::Import,
                path: PathBuf::from("sheet.mcdx"),
                force_mcdx: true,
                format: OutputFormat::Text,
            })
        );
    }

    #[test]
    fn rejects_bad_usage() {
        assert!(parse_args(&[]).is_err());
        assert!(parse_args(&args(&["--bogus"])).is_err());
        assert!(parse_args(&args(&["-e"])).is_err());
        assert!(parse_args(&args(&["-e", "1", "2"])).is_err());
        assert!(parse_args(&args(&["run"])).is_err());
        assert!(parse_args(&args(&["run", "--format"])).is_err());
        assert!(parse_args(&args(&["run", "--format", "xml", "a.mcrab"])).is_err());
        assert!(parse_args(&args(&["run", "--bogus", "a.mcrab"])).is_err());
        assert!(parse_args(&args(&["run", "a.mcrab", "b.mcrab"])).is_err());
    }

    #[test]
    fn parses_convert_options_and_paths() {
        assert_eq!(
            parse_args(&args(&["convert", "in.mcdx", "out.mcrab"])),
            Ok(Command::Convert {
                input: PathBuf::from("in.mcdx"),
                output: PathBuf::from("out.mcrab"),
                force: false,
                format: ConvertFormat::Text,
                target: ConvertTarget::Mcrab,
            })
        );
        assert_eq!(
            parse_args(&args(&[
                "convert",
                "--force",
                "--format=json",
                "in.mcdx",
                "out.mcrab"
            ])),
            Ok(Command::Convert {
                input: PathBuf::from("in.mcdx"),
                output: PathBuf::from("out.mcrab"),
                force: true,
                format: ConvertFormat::Json,
                target: ConvertTarget::Mcrab,
            })
        );
        assert_eq!(
            parse_args(&args(&["convert", "--", "-in.mcdx", "out.MCRAB"])),
            Ok(Command::Convert {
                input: PathBuf::from("-in.mcdx"),
                output: PathBuf::from("out.MCRAB"),
                force: false,
                format: ConvertFormat::Text,
                target: ConvertTarget::Mcrab,
            })
        );
        assert_eq!(
            parse_args(&args(&["convert", "in.mcdx", "out.html"])),
            Ok(Command::Convert {
                input: PathBuf::from("in.mcdx"),
                output: PathBuf::from("out.html"),
                force: false,
                format: ConvertFormat::Text,
                target: ConvertTarget::Html,
            })
        );
        assert_eq!(
            parse_args(&args(&["convert", "in.mcdx", "out.rtf"])),
            Ok(Command::Convert {
                input: PathBuf::from("in.mcdx"),
                output: PathBuf::from("out.rtf"),
                force: false,
                format: ConvertFormat::Text,
                target: ConvertTarget::Rtf,
            })
        );
        assert_eq!(
            parse_args(&args(&[
                "convert",
                "--format",
                "html",
                "in.mcdx",
                "out.htm"
            ])),
            Ok(Command::Convert {
                input: PathBuf::from("in.mcdx"),
                output: PathBuf::from("out.htm"),
                force: false,
                format: ConvertFormat::Html,
                target: ConvertTarget::Html,
            })
        );
        assert_eq!(
            parse_args(&args(&["convert", "--format=rtf", "in.mcdx", "out.rtf"])),
            Ok(Command::Convert {
                input: PathBuf::from("in.mcdx"),
                output: PathBuf::from("out.rtf"),
                force: false,
                format: ConvertFormat::Rtf,
                target: ConvertTarget::Rtf,
            })
        );
    }

    #[test]
    fn rejects_bad_convert_usage() {
        assert!(parse_args(&args(&["convert"])).is_err());
        assert!(parse_args(&args(&["convert", "in.mcdx"])).is_err());
        assert!(parse_args(&args(&["convert", "in.mcdx", "out.mcrab", "extra"])).is_err());
        assert!(parse_args(&args(&["convert", "in.mcdx", "out.txt"])).is_err());
        assert!(parse_args(&args(&["convert", "--format"])).is_err());
        assert!(
            parse_args(&args(&[
                "convert",
                "--format",
                "xml",
                "in.mcdx",
                "out.mcrab"
            ]))
            .is_err()
        );
        assert!(parse_args(&args(&["convert", "--mcdx", "in.mcdx", "out.mcrab"])).is_err());
        assert!(parse_args(&args(&["convert", "--bogus", "in.mcdx", "out.mcrab"])).is_err());
    }

    #[test]
    fn supports_end_of_options_marker() {
        assert_eq!(
            parse_args(&args(&["run", "--", "-dash.mcrab"])),
            Ok(Command::Worksheet {
                subcommand: Subcommand::Run,
                path: PathBuf::from("-dash.mcrab"),
                force_mcdx: false,
                format: OutputFormat::Text,
            })
        );
    }
}
