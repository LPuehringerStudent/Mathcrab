//! Comparison of a run against an earlier report.

use std::fmt;

use crate::report::{Report, format_ns};

/// Slowdowns above this percentage are flagged.
pub const REGRESSION_PERCENT: f64 = 5.0;

/// Median change of one benchmark.
#[derive(Debug, Clone, PartialEq)]
pub struct Delta {
    /// `suite/name` identifier.
    pub name: String,
    /// Baseline median in nanoseconds.
    pub baseline_ns: f64,
    /// Current median in nanoseconds.
    pub current_ns: f64,
}

impl Delta {
    /// Baseline time divided by current time; above 1 is faster.
    pub fn speedup(&self) -> f64 {
        self.baseline_ns / self.current_ns
    }

    /// Relative change of the median time; negative is faster.
    pub fn percent(&self) -> f64 {
        (self.current_ns - self.baseline_ns) / self.baseline_ns * 100.0
    }

    /// Whether the slowdown exceeds [`REGRESSION_PERCENT`].
    pub fn is_regression(&self) -> bool {
        self.percent() > REGRESSION_PERCENT
    }
}

/// All differences between two reports.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// Benchmarks present in both reports.
    pub deltas: Vec<Delta>,
    /// Benchmarks without a baseline.
    pub added: Vec<String>,
    /// Selected baseline benchmarks without a current result.
    pub missing: Vec<String>,
    /// Reasons the two runs may not be comparable.
    pub warnings: Vec<String>,
}

impl Comparison {
    /// Match benchmarks by name; `selected` hides baseline entries that the
    /// current run filtered out on purpose.
    pub fn new(baseline: &Report, current: &Report, selected: impl Fn(&str) -> bool) -> Self {
        let (mut deltas, mut added) = (Vec::new(), Vec::new());
        for result in &current.results {
            match baseline.results.iter().find(|old| old.name == result.name) {
                Some(old) => deltas.push(Delta {
                    name: result.name.clone(),
                    baseline_ns: old.stats.median_ns,
                    current_ns: result.stats.median_ns,
                }),
                None => added.push(result.name.clone()),
            }
        }
        let missing = baseline
            .results
            .iter()
            .map(|old| &old.name)
            .filter(|name| selected(name) && current.results.iter().all(|new| new.name != **name))
            .cloned()
            .collect();
        let (old, new) = (&baseline.metadata, &current.metadata);
        let warnings = [
            ("profile", &old.profile, &new.profile),
            ("CPU", &old.cpu, &new.cpu),
            ("rustc", &old.rustc, &new.rustc),
        ]
        .into_iter()
        .filter(|(_, old, new)| old != new)
        .map(|(what, old, new)| format!("{what} differs: baseline {old}, current {new}"))
        .collect();
        Self {
            deltas,
            added,
            missing,
            warnings,
        }
    }

    /// Geometric mean of all speedups.
    pub fn geometric_mean_speedup(&self) -> Option<f64> {
        let count = self.deltas.len();
        (count > 0).then(|| {
            let sum: f64 = self.deltas.iter().map(|delta| delta.speedup().ln()).sum();
            (sum / count as f64).exp()
        })
    }
}

fn describe_speedup(speedup: f64) -> String {
    if speedup >= 1.0 {
        format!("{speedup:.2}x faster")
    } else {
        format!("{:.2}x slower", 1.0 / speedup)
    }
}

impl fmt::Display for Comparison {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for warning in &self.warnings {
            writeln!(f, "warning: {warning}")?;
        }
        let names = self.deltas.iter().map(|delta| delta.name.len());
        let width = names.max().unwrap_or(0);
        writeln!(
            f,
            "{:width$} {:>11} {:>11} {:>9} {:>16}",
            "comparison (median)", "baseline", "current", "delta", "speedup"
        )?;
        for delta in &self.deltas {
            writeln!(
                f,
                "{:width$} {:>11} {:>11} {:>+8.1}% {:>16}{}",
                delta.name,
                format_ns(delta.baseline_ns),
                format_ns(delta.current_ns),
                delta.percent(),
                describe_speedup(delta.speedup()),
                if delta.is_regression() {
                    "  REGRESSION"
                } else {
                    ""
                }
            )?;
        }
        for name in &self.added {
            writeln!(f, "{name}: new, not in baseline")?;
        }
        for name in &self.missing {
            writeln!(f, "{name}: in baseline, not measured now")?;
        }
        if let Some(speedup) = self.geometric_mean_speedup() {
            let regressions = self.deltas.iter().filter(|delta| delta.is_regression());
            writeln!(
                f,
                "geometric mean: {}; regressions >{REGRESSION_PERCENT}%: {}",
                describe_speedup(speedup),
                regressions.count()
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::BenchResult;
    use crate::runner::RunConfig;
    use crate::stats::Stats;

    fn report(entries: &[(&str, f64)]) -> Report {
        let results = entries
            .iter()
            .map(|(name, ns)| BenchResult {
                name: (*name).into(),
                samples: 1,
                batch: 1,
                stats: Stats::from_samples(vec![*ns]).unwrap(),
                peak_rss_kib: None,
            })
            .collect();
        Report::new(
            crate::system::metadata(),
            RunConfig::quick(),
            results,
            Vec::new(),
        )
    }

    #[test]
    fn reports_speedups_regressions_and_unmatched_names() {
        let baseline = report(&[
            ("a/fast", 420.0),
            ("a/ok", 100.0),
            ("a/slow", 100.0),
            ("a/gone", 1.0),
            ("b/filtered", 1.0),
        ]);
        let mut current = report(&[
            ("a/fast", 100.0),
            ("a/ok", 105.0),
            ("a/slow", 200.0),
            ("a/new", 1.0),
        ]);
        current.metadata.cpu = "other".into();
        let comparison = Comparison::new(&baseline, &current, |name| name.starts_with("a/"));
        let flags: Vec<bool> = comparison.deltas.iter().map(Delta::is_regression).collect();
        assert_eq!(flags, [false, false, true]);
        assert_eq!(comparison.added, ["a/new"]);
        assert_eq!(comparison.missing, ["a/gone"]);
        assert_eq!(comparison.warnings.len(), 1);

        let text = comparison.to_string();
        assert!(text.contains("4.20x faster"), "{text}");
        assert!(text.contains("+100.0%"), "{text}");
        assert!(text.contains("2.00x slower  REGRESSION"), "{text}");
        assert!(text.contains("regressions >5%: 1"), "{text}");
    }

    #[test]
    fn geometric_mean_balances_reciprocal_changes() {
        let comparison = Comparison::new(
            &report(&[("a", 100.0), ("b", 100.0)]),
            &report(&[("a", 50.0), ("b", 200.0)]),
            |_| true,
        );
        assert!((comparison.geometric_mean_speedup().unwrap() - 1.0).abs() < 1.0e-12);
    }
}
