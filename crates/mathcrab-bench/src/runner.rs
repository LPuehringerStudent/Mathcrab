//! Benchmark definition and the measurement loop.

use std::fmt::Display;
use std::hint::black_box;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::report::{BenchResult, Failure};
use crate::stats::Stats;
use crate::system;

/// Upper bound on operations per sample.
const MAX_BATCH: u32 = 1_000_000;

/// Runs the operation the given number of times and returns the timed total.
pub type Routine = Box<dyn FnMut(u32) -> Result<Duration, String>>;

type Setup = Box<dyn FnOnce() -> Result<Routine, String>>;

/// A named benchmark whose setup is deferred until it is selected.
pub struct Benchmark {
    /// Unique `suite/name` identifier.
    pub name: String,
    /// The work happens in a child process, so our own RSS says nothing.
    pub child_process: bool,
    setup: Setup,
}

impl std::fmt::Debug for Benchmark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Benchmark")
            .field("name", &self.name)
            .field("child_process", &self.child_process)
            .finish_non_exhaustive()
    }
}

impl Benchmark {
    /// An in-process benchmark.
    pub fn new(
        name: impl Into<String>,
        setup: impl FnOnce() -> Result<Routine, String> + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            child_process: false,
            setup: Box::new(setup),
        }
    }

    /// A benchmark that times a child process.
    pub fn child_process(
        name: impl Into<String>,
        setup: impl FnOnce() -> Result<Routine, String> + 'static,
    ) -> Self {
        Self {
            child_process: true,
            ..Self::new(name, setup)
        }
    }

    /// Set up and measure this benchmark.
    pub fn run(self, config: &RunConfig) -> Result<BenchResult, String> {
        let mut routine = (self.setup)()?;
        // Reset after setup so fixtures' temporary allocations do not count.
        let track_rss = !self.child_process && system::reset_peak_rss();

        let batch = calibrate(&mut routine, config)?;
        for _ in 0..config.warmup {
            routine(batch)?;
        }
        let mut samples = Vec::with_capacity(config.iters);
        for _ in 0..config.iters {
            samples.push(routine(batch)?.as_nanos() as f64 / f64::from(batch));
        }
        let peak_rss_kib = track_rss.then(system::peak_rss_kib).flatten();
        Ok(BenchResult {
            name: self.name,
            samples: config.iters,
            batch,
            stats: Stats::from_samples(samples).ok_or("no samples requested")?,
            peak_rss_kib,
        })
    }
}

/// Sampling configuration, stored in the report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunConfig {
    /// Timed samples per benchmark.
    pub iters: usize,
    /// Untimed samples before measuring.
    pub warmup: usize,
    /// Fast operations are repeated until one sample lasts at least this long.
    pub min_sample_ns: u64,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            iters: 30,
            warmup: 3,
            min_sample_ns: 1_000_000,
        }
    }
}

impl RunConfig {
    /// Smoke-test configuration; its timings are not meaningful.
    pub fn quick() -> Self {
        Self {
            iters: 2,
            warmup: 0,
            min_sample_ns: 0,
        }
    }
}

/// Grow the batch until one sample is long enough for the clock.
fn calibrate(routine: &mut Routine, config: &RunConfig) -> Result<u32, String> {
    let target = u128::from(config.min_sample_ns);
    let mut batch = 1;
    while target > 0 && batch < MAX_BATCH {
        let elapsed = routine(batch)?.as_nanos().max(1);
        if elapsed >= target {
            break;
        }
        // Limit growth: the first, cold sample misjudges the steady state.
        let wanted = u128::from(batch) * target * 11 / (elapsed * 10) + 1;
        batch = wanted.min(u128::from(batch) * 10) as u32;
        batch = batch.min(MAX_BATCH);
    }
    Ok(batch)
}

/// Time `operation`, including dropping its result.
pub fn timed<T, E: Display>(mut operation: impl FnMut() -> Result<T, E> + 'static) -> Routine {
    Box::new(move |batch| {
        let start = Instant::now();
        for _ in 0..batch {
            black_box(operation().map_err(|error| error.to_string())?);
        }
        Ok(start.elapsed())
    })
}

/// Time `operation` on a fresh input; preparing the input and dropping the
/// result are not timed.
pub fn timed_with<I, T>(
    mut prepare: impl FnMut() -> Result<I, String> + 'static,
    mut operation: impl FnMut(I) -> Result<T, String> + 'static,
) -> Routine {
    Box::new(move |batch| {
        let mut total = Duration::ZERO;
        for _ in 0..batch {
            let input = black_box(prepare()?);
            let start = Instant::now();
            let output = black_box(operation(input));
            total += start.elapsed();
            output?;
        }
        Ok(total)
    })
}

/// Run every benchmark, collecting failures instead of stopping.
pub fn run_all(
    benchmarks: Vec<Benchmark>,
    config: &RunConfig,
    mut progress: impl FnMut(&str),
) -> (Vec<BenchResult>, Vec<Failure>) {
    let (mut results, mut failures) = (Vec::new(), Vec::new());
    for benchmark in benchmarks {
        progress(&benchmark.name);
        let name = benchmark.name.clone();
        match benchmark.run(config) {
            Ok(result) => results.push(result),
            Err(error) => failures.push(Failure { name, error }),
        }
    }
    (results, failures)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn fast_operations_are_batched_and_slow_ones_are_not() {
        let config = RunConfig {
            iters: 3,
            warmup: 0,
            min_sample_ns: 100_000,
        };
        let fast = Benchmark::new("fast", || Ok(timed(|| Ok::<_, String>(black_box(1) + 1))));
        assert!(fast.run(&config).unwrap().batch > 100);
        let slow = Benchmark::new("slow", || {
            Ok(timed(|| {
                std::thread::sleep(Duration::from_millis(1));
                Ok::<_, String>(())
            }))
        });
        let slow = slow.run(&config).unwrap();
        assert_eq!(slow.batch, 1);
        assert!(slow.stats.min_ns >= 1.0e6);
    }

    #[test]
    fn preparation_is_not_timed_and_counts_are_exact() {
        let calls = Rc::new(Cell::new(0));
        let seen = Rc::clone(&calls);
        let benchmark = Benchmark::new("prepared", move || {
            Ok(timed_with(
                || {
                    std::thread::sleep(Duration::from_millis(20));
                    Ok(())
                },
                move |()| {
                    seen.set(seen.get() + 1);
                    Ok(())
                },
            ))
        });
        let config = RunConfig {
            iters: 3,
            warmup: 2,
            min_sample_ns: 0,
        };
        let result = benchmark.run(&config).unwrap();
        assert_eq!(calls.get(), 5);
        assert!(result.stats.min_ns < 20.0e6);
    }

    #[test]
    fn failures_do_not_stop_the_run() {
        let benchmarks = vec![
            Benchmark::new("bad", || Ok(timed(|| Err::<(), _>("boom")))),
            Benchmark::new("good", || Ok(timed(|| Ok::<_, String>(())))),
        ];
        let (results, failures) = run_all(benchmarks, &RunConfig::quick(), |_| {});
        assert_eq!(results[0].name, "good");
        assert_eq!(failures[0].error, "boom");
    }
}
