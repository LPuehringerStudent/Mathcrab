//! Summary statistics over timing samples.

use serde::{Deserialize, Serialize};

/// Summary of per-operation times in nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    /// Middle sample (mean of the middle two for even counts).
    pub median_ns: f64,
    /// Arithmetic mean.
    pub mean_ns: f64,
    /// Fastest sample.
    pub min_ns: f64,
    /// 95th percentile (nearest rank).
    pub p95_ns: f64,
    /// 99th percentile (nearest rank); the maximum below 100 samples.
    pub p99_ns: f64,
    /// Operations per second at the median time.
    pub ops_per_sec: f64,
}

impl Stats {
    /// Summarize `samples`; `None` when empty.
    pub fn from_samples(mut samples: Vec<f64>) -> Option<Self> {
        samples.sort_by(f64::total_cmp);
        let (&min_ns, len) = (samples.first()?, samples.len());
        let median_ns = (samples[(len - 1) / 2] + samples[len / 2]) / 2.0;
        Some(Self {
            median_ns,
            mean_ns: samples.iter().sum::<f64>() / len as f64,
            min_ns,
            p95_ns: nearest_rank(&samples, 95),
            p99_ns: nearest_rank(&samples, 99),
            // Clock granularity can produce a zero-length unbatched sample.
            ops_per_sec: 1.0e9 / median_ns.max(1.0e-3),
        })
    }
}

fn nearest_rank(sorted: &[f64], percent: usize) -> f64 {
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted[rank - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_nearest_rank_on_unsorted_input() {
        let stats = Stats::from_samples((1..=100).rev().map(f64::from).collect()).unwrap();
        assert_eq!(stats.median_ns, 50.5);
        assert_eq!(stats.mean_ns, 50.5);
        assert_eq!(stats.min_ns, 1.0);
        assert_eq!(stats.p95_ns, 95.0);
        assert_eq!(stats.p99_ns, 99.0);
        assert!((stats.ops_per_sec - 1.0e9 / 50.5).abs() < 1.0e-3);
    }

    #[test]
    fn small_sample_counts() {
        assert!(Stats::from_samples(Vec::new()).is_none());
        let one = Stats::from_samples(vec![4.0]).unwrap();
        assert_eq!((one.median_ns, one.p95_ns, one.p99_ns), (4.0, 4.0, 4.0));
        let odd = Stats::from_samples(vec![9.0, 1.0, 2.0]).unwrap();
        assert_eq!((odd.median_ns, odd.p99_ns), (2.0, 9.0));
    }
}
