//! Worker threads for sampling expensive expressions.
//!
//! Samples are independent of each other unless they draw random numbers, so
//! spreading them over threads never changes a plot. Callers time a few
//! samples first; cheap expressions stay on the calling thread.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use mathcrab_core::Environment;

/// Remaining work above which threads pay off for a grid, whose rows are
/// independent and take equally long.
pub(crate) const GRID_WORK: Duration = Duration::from_micros(750);

/// Remaining work above which threads pay off for a trace, which is sampled in
/// two passes and refined unevenly.
pub(crate) const TRACE_WORK: Duration = Duration::from_millis(3);

/// More workers bring little: refinement is rarely spread that evenly.
const MAX_WORKERS: usize = 8;

/// Address space for each worker, matching a typical main thread because
/// expressions recurse on it.
const STACK_BYTES: usize = 8 * 1024 * 1024;

fn workers() -> usize {
    static WORKERS: OnceLock<usize> = OnceLock::new();
    *WORKERS.get_or_init(|| {
        thread::available_parallelism().map_or(1, |count| count.get().min(MAX_WORKERS))
    })
}

/// True when `remaining` more items like the `done` ones, which took
/// `elapsed`, exceed the `least` work that justifies worker threads.
pub(crate) fn is_worthwhile(
    least: Duration,
    elapsed: Duration,
    done: usize,
    remaining: usize,
) -> bool {
    workers() > 1
        && remaining > 1
        && elapsed.saturating_mul(remaining as u32) > least.saturating_mul(done.max(1) as u32)
}

/// Compute `task(environment, index)` for every index in `0..count`.
///
/// Each worker owns a copy of `env`. Results come back in index order.
pub(crate) fn map<T: Send>(
    count: usize,
    env: &Environment,
    task: impl Fn(&mut Environment, usize) -> T + Sync,
) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut local = env.clone();
        let mut results = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= count {
                return results;
            }
            results.push((index, task(&mut local, index)));
        }
    };
    let mut results = thread::scope(|scope| {
        let helpers: Vec<_> = (1..workers().min(count))
            .filter_map(|_| {
                // The calling thread does all the work if none can start.
                thread::Builder::new()
                    .stack_size(STACK_BYTES)
                    .spawn_scoped(scope, work)
                    .ok()
            })
            .collect();
        let mut results = work();
        for helper in helpers {
            match helper.join() {
                Ok(part) => results.extend(part),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        results
    });
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, value)| value).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_keep_index_order() {
        let env = Environment::new();
        let squares = map(1000, &env, |_, index| index * index);
        assert!(
            squares
                .iter()
                .enumerate()
                .all(|(index, value)| *value == index * index)
        );
        assert!(map(0, &env, |_, index| index).is_empty());
    }

    #[test]
    fn cheap_work_stays_on_one_thread() {
        assert!(!is_worthwhile(
            GRID_WORK,
            Duration::from_nanos(100),
            1,
            1000
        ));
        assert!(!is_worthwhile(GRID_WORK, Duration::from_secs(1), 1, 0));
    }
}
