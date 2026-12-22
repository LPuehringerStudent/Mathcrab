//! End-to-end smoke tests of the `mathcrab-bench` binary.

use std::path::PathBuf;
use std::process::{Command, Output};

use mathcrab_bench::report::{Report, SCHEMA_VERSION};
use mathcrab_bench::runner::{RunConfig, run_all};
use mathcrab_bench::suites;

fn bench(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mathcrab-bench"))
        .args(args)
        .output()
        .expect("run mathcrab-bench")
}

fn stdout(output: &Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Every in-process benchmark must set up and run without an error. The CLI
/// spawn benchmarks are left out because they start a nested `cargo build`.
#[test]
fn all_in_process_benchmarks_succeed() {
    let benchmarks: Vec<_> = suites::all()
        .into_iter()
        .filter(|benchmark| !benchmark.child_process)
        .collect();
    let count = benchmarks.len();
    let config = RunConfig {
        iters: 1,
        ..RunConfig::quick()
    };
    let (results, failures) = run_all(benchmarks, &config, |_| {});
    assert_eq!(failures, []);
    assert_eq!(results.len(), count);
}

#[test]
fn names_are_unique_and_cover_every_suite() {
    let mut names: Vec<_> = suites::all().into_iter().map(|bench| bench.name).collect();
    for suite in [
        "startup",
        "parser",
        "core_eval",
        "symbolic",
        "document_io",
        "render_plot",
        "worksheet_e2e",
    ] {
        assert!(
            names
                .iter()
                .any(|name| name.starts_with(&format!("{suite}/"))),
            "{suite}"
        );
    }
    let count = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), count);
}

#[test]
fn json_report_round_trips_through_compare() {
    let directory =
        std::env::temp_dir().join(format!("mathcrab-bench-test-{}", std::process::id()));
    let path: PathBuf = directory.join("nested/report.json");
    let path_text = path.to_str().unwrap();
    let filters = ["--quick", "--filter", "parser/"];

    let table = stdout(&bench(&[&filters[..], &["--json", path_text]].concat()));
    assert!(table.contains("parser/corpus"), "{table}");
    let report = Report::load(&path).unwrap();
    assert_eq!(report.schema_version, SCHEMA_VERSION);
    assert_eq!(report.config, RunConfig::quick());
    assert_eq!(report.results.len(), 1);
    assert!(report.results[0].stats.median_ns > 0.0);

    let table = stdout(&bench(&[&filters[..], &["--compare", path_text]].concat()));
    assert!(table.contains("geometric mean"), "{table}");

    let json = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        json.replace("\"schema_version\": 1", "\"schema_version\": 99"),
    )
    .unwrap();
    let rejected = bench(&[&filters[..], &["--compare", path_text]].concat());
    assert!(!rejected.status.success());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn bad_usage_fails() {
    assert_eq!(bench(&["--bogus"]).status.code(), Some(2));
    assert!(!bench(&["--filter", "no-such-benchmark"]).status.success());
}
