//! JSON report and summary table.

use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::runner::RunConfig;
use crate::stats::Stats;

/// Version of the JSON layout; bumped on incompatible changes.
pub const SCHEMA_VERSION: u32 = 1;

/// Complete result of one benchmark run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// [`SCHEMA_VERSION`] at the time of writing.
    pub schema_version: u32,
    /// Where and when the run happened.
    pub metadata: Metadata,
    /// How samples were taken.
    pub config: RunConfig,
    /// Successful measurements in execution order.
    pub results: Vec<BenchResult>,
    /// Benchmarks that returned an error.
    pub failures: Vec<Failure>,
}

/// Build and machine information needed to judge comparability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    /// Checked-out commit, or `unknown`.
    pub git_sha: String,
    /// Whether tracked files had uncommitted changes.
    pub git_dirty: bool,
    /// Compiler that built this binary.
    pub rustc: String,
    /// `release` or `debug`.
    pub profile: String,
    /// Operating system and architecture.
    pub target: String,
    /// CPU model name, or `unknown`.
    pub cpu: String,
    /// CPUs available to the process.
    pub logical_cpus: usize,
    /// Linux frequency governor.
    pub cpu_governor: Option<String>,
    /// One-minute load average when the run started; high values mean noise.
    pub load_average_1m: Option<f64>,
    /// Start of the run in seconds since the Unix epoch.
    pub timestamp_unix: u64,
}

/// Measurement of one benchmark.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchResult {
    /// `suite/name` identifier.
    pub name: String,
    /// Number of timed samples.
    pub samples: usize,
    /// Operations averaged within each sample.
    pub batch: u32,
    /// Per-operation times.
    #[serde(flatten)]
    pub stats: Stats,
    /// Peak resident set of this process during the benchmark, where the
    /// platform can report it.
    pub peak_rss_kib: Option<u64>,
}

/// A benchmark that could not be measured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// `suite/name` identifier.
    pub name: String,
    /// Error returned by the measured code.
    pub error: String,
}

impl Report {
    /// Assemble a report in the current schema.
    pub fn new(
        metadata: Metadata,
        config: RunConfig,
        results: Vec<BenchResult>,
        failures: Vec<Failure>,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            metadata,
            config,
            results,
            failures,
        }
    }

    /// Read a report, rejecting other schema versions.
    pub fn load(path: &Path) -> Result<Self, String> {
        let describe = |error: String| format!("cannot read report {}: {error}", path.display());
        let bytes = std::fs::read(path).map_err(|error| describe(error.to_string()))?;
        let report: Self =
            serde_json::from_slice(&bytes).map_err(|error| describe(error.to_string()))?;
        if report.schema_version != SCHEMA_VERSION {
            return Err(describe(format!(
                "schema version {} is not {SCHEMA_VERSION}",
                report.schema_version
            )));
        }
        Ok(report)
    }

    /// Write the report, creating parent directories.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let write = || -> std::io::Result<()> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut json = serde_json::to_string_pretty(self)?;
            json.push('\n');
            std::fs::write(path, json)
        };
        write().map_err(|error| format!("cannot write report {}: {error}", path.display()))
    }
}

/// Render the human-readable summary.
pub fn format_table(report: &Report) -> String {
    let meta = &report.metadata;
    let mut out = String::new();
    let dirty = if meta.git_dirty { " (dirty)" } else { "" };
    let _ = writeln!(
        out,
        "{}{dirty} · {} · {} · {} · {} × {}",
        meta.git_sha, meta.profile, meta.rustc, meta.target, meta.logical_cpus, meta.cpu
    );
    let width = report
        .results
        .iter()
        .map(|result| result.name.len())
        .max()
        .unwrap_or(0);
    let _ = writeln!(
        out,
        "{:width$} {:>11} {:>11} {:>11} {:>11} {:>11} {:>12} {:>9}",
        "benchmark", "median", "mean", "min", "p95", "p99", "ops/sec", "peak RSS"
    );
    for result in &report.results {
        let stats = &result.stats;
        let rss = result.peak_rss_kib.map_or_else(
            || "-".into(),
            |kib| format!("{:.1} MiB", kib as f64 / 1024.0),
        );
        let _ = writeln!(
            out,
            "{:width$} {:>11} {:>11} {:>11} {:>11} {:>11} {:>12.1} {rss:>9}",
            result.name,
            format_ns(stats.median_ns),
            format_ns(stats.mean_ns),
            format_ns(stats.min_ns),
            format_ns(stats.p95_ns),
            format_ns(stats.p99_ns),
            stats.ops_per_sec,
        );
    }
    out
}

/// Format nanoseconds as µs or ms.
pub fn format_ns(ns: f64) -> String {
    if ns < 1.0e6 {
        format!("{:.3} µs", ns / 1.0e3)
    } else {
        format!("{:.3} ms", ns / 1.0e6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_switch_at_one_millisecond() {
        assert_eq!(format_ns(1_234.0), "1.234 µs");
        assert_eq!(format_ns(1_234_000.0), "1.234 ms");
    }
}
