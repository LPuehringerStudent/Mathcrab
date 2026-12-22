//! `mathcrab-bench` command-line entry point.

use std::process::ExitCode;

use mathcrab_bench::args::{Args, Command, USAGE};
use mathcrab_bench::compare::Comparison;
use mathcrab_bench::report::{Report, format_table};
use mathcrab_bench::{runner, suites, system};

/// Deeply recursive worksheets need the same generous stack the CLI uses.
const STACK_BYTES: usize = 64 * 1024 * 1024;

fn main() -> ExitCode {
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(Command::Run(args)) => args,
        Ok(Command::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("error: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let worker = std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(move || run(&args));
    match worker.map(std::thread::JoinHandle::join) {
        Ok(Ok(Ok(code))) => code,
        Ok(Ok(Err(message))) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
        _ => ExitCode::FAILURE,
    }
}

fn run(args: &Args) -> Result<ExitCode, String> {
    let benchmarks: Vec<_> = suites::all()
        .into_iter()
        .filter(|benchmark| args.matches(&benchmark.name))
        .collect();
    if args.list {
        for benchmark in &benchmarks {
            println!("{}", benchmark.name);
        }
        return Ok(ExitCode::SUCCESS);
    }
    if benchmarks.is_empty() {
        return Err("no benchmark matches the filter".into());
    }
    // Read the baseline first: a bad path must not waste a full run.
    let baseline = args.compare.as_deref().map(Report::load).transpose()?;

    let metadata = system::metadata();
    if metadata.profile != "release" {
        eprintln!("warning: unoptimized build; use `cargo run --release -p mathcrab-bench`");
    }
    let (results, failures) = runner::run_all(benchmarks, &args.config, |name| {
        eprintln!("running {name}");
    });
    let report = Report::new(metadata, args.config.clone(), results, failures);

    print!("{}", format_table(&report));
    if let Some(path) = &args.json {
        report.save(path)?;
        println!("\nJSON report: {}", path.display());
    }
    if let Some(baseline) = &baseline {
        print!(
            "\n{}",
            Comparison::new(baseline, &report, |name| args.matches(name))
        );
    }
    for failure in &report.failures {
        eprintln!("FAILED {}: {}", failure.name, failure.error);
    }
    Ok(if report.failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
