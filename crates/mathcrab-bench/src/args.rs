//! Command-line arguments.

use std::path::PathBuf;

use crate::runner::RunConfig;

/// Help text.
pub const USAGE: &str = "\
Usage: cargo run --release -p mathcrab-bench -- [options]

  --iters N          timed samples per benchmark (default 30)
  --warmup W         untimed samples before measuring (default 3)
  --filter SUBSTR    run only benchmarks whose name contains SUBSTR; separate
                     alternatives with | or repeat the option
  --json PATH        write a JSON report
  --compare PATH     compare against an earlier JSON report
  --quick            smoke run: 2 unbatched samples, 0 warmup
  --list             print benchmark names and exit
  -h, --help         show this help";

/// Parsed command line.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Print [`USAGE`].
    Help,
    /// Run (or list) benchmarks.
    Run(Args),
}

/// Options of a benchmark run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Args {
    /// Sampling configuration.
    pub config: RunConfig,
    /// Substring filters; a benchmark runs when any of them matches.
    pub filters: Vec<String>,
    /// JSON report destination.
    pub json: Option<PathBuf>,
    /// Baseline JSON report.
    pub compare: Option<PathBuf>,
    /// Only list benchmark names.
    pub list: bool,
}

impl Args {
    /// Parse arguments, excluding the program name.
    ///
    /// Explicit `--iters`/`--warmup` override `--quick` in any order.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
        let mut parsed = Self::default();
        let (mut iters, mut warmup, mut quick) = (None, None, false);
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
            match flag.as_str() {
                "--iters" => iters = Some(parse_count(&flag, &value()?)?),
                "--warmup" => warmup = Some(parse_count(&flag, &value()?)?),
                "--filter" => parsed.filters.extend(value()?.split('|').map(String::from)),
                "--json" => parsed.json = Some(value()?.into()),
                "--compare" => parsed.compare = Some(value()?.into()),
                "--quick" => quick = true,
                "--list" => parsed.list = true,
                "-h" | "--help" => return Ok(Command::Help),
                other => return Err(format!("unknown option {other:?}")),
            }
        }
        if quick {
            parsed.config = RunConfig::quick();
        }
        if let Some(iters) = iters {
            if iters == 0 {
                return Err("--iters must be at least 1".into());
            }
            parsed.config.iters = iters;
        }
        parsed.config.warmup = warmup.unwrap_or(parsed.config.warmup);
        Ok(Command::Run(parsed))
    }

    /// Whether the filters select `name`.
    pub fn matches(&self, name: &str) -> bool {
        self.filters.is_empty() || self.filters.iter().any(|filter| name.contains(filter))
    }
}

fn parse_count(flag: &str, value: &str) -> Result<usize, String> {
    value
        .parse()
        .map_err(|_| format!("{flag} needs a non-negative integer, got {value:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Command, String> {
        Args::parse(line.split_whitespace().map(String::from))
    }

    #[test]
    fn explicit_counts_override_quick() {
        let Ok(Command::Run(args)) = parse("--iters 7 --quick --filter a --filter b --json o")
        else {
            panic!("expected a run");
        };
        assert_eq!(args.config.iters, 7);
        assert_eq!(args.config.warmup, RunConfig::quick().warmup);
        assert_eq!(args.config.min_sample_ns, 0);
        assert!(args.matches("xbx") && !args.matches("xyz"));
        assert_eq!(args.json, Some("o".into()));
        let Ok(Command::Run(args)) = parse("--filter a|b") else {
            panic!("expected a run");
        };
        assert!(args.matches("xax") && args.matches("xbx") && !args.matches("xyz"));
    }

    #[test]
    fn rejects_bad_input() {
        for line in ["--iters", "--iters x", "--iters 0", "--warmup -1", "--nope"] {
            assert!(parse(line).is_err(), "{line}");
        }
        assert_eq!(parse("--help"), Ok(Command::Help));
    }
}
