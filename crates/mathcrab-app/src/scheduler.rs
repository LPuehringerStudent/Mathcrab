//! Toolkit-free debounced evaluation scheduling and bounded job queue.
//!
//! Time is an explicit `now_ms: u64` supplied by the caller (the egui event
//! loop passes frame time; tests pass virtual timestamps), so debounce and
//! generation behaviour are deterministic with no sleeps or wall-clock
//! assertions. Document/editor state is mutated only on the UI thread; jobs
//! carry a generation tag that is checked before applying completions.

use std::collections::{BTreeSet, VecDeque};

use crate::dependency::RegionId;

/// Default typing debounce target from RFC 0003 (75 ms idle).
pub const DEFAULT_DEBOUNCE_MS: u64 = 75;

/// Hard bound on ready jobs retained before the oldest is dropped.
pub const MAX_QUEUED_JOBS: usize = 8;

/// Hard bound on distinct regions coalesced into one pending evaluation.
pub const MAX_PENDING_REGIONS: usize = 4096;

/// Generation-tagged evaluation request produced by the scheduler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalJobRequest {
    /// Document/edit generation when the request was created.
    pub generation: u64,
    /// Dirty regions coalesced for this request, in deterministic order.
    pub regions: Vec<RegionId>,
}

impl EvalJobRequest {
    /// True when this request may still publish into `current_generation`.
    pub fn is_current(&self, current_generation: u64) -> bool {
        self.generation == current_generation
    }
}

/// Debounces edit bursts into bounded generation-tagged evaluation jobs.
#[derive(Debug, Clone)]
pub struct DebouncedScheduler {
    debounce_ms: u64,
    now_ms: u64,
    due_ms: Option<u64>,
    pending: BTreeSet<RegionId>,
    generation: u64,
    ready: VecDeque<EvalJobRequest>,
}

impl Default for DebouncedScheduler {
    fn default() -> Self {
        Self::new(DEFAULT_DEBOUNCE_MS)
    }
}

impl DebouncedScheduler {
    /// Create a scheduler with an explicit debounce window in milliseconds.
    pub fn new(debounce_ms: u64) -> Self {
        Self {
            debounce_ms,
            now_ms: 0,
            due_ms: None,
            pending: BTreeSet::new(),
            generation: 0,
            ready: VecDeque::new(),
        }
    }

    /// Debounce window in milliseconds.
    pub fn debounce_ms(&self) -> u64 {
        self.debounce_ms
    }

    /// Current scheduler generation tag.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Current virtual clock in milliseconds.
    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }

    /// Record an edit at `now_ms`, bumping generation and extending the
    /// debounce deadline.
    ///
    /// Bounded: at most [`MAX_PENDING_REGIONS`] distinct dirty regions are
    /// retained; excess ids are ignored deterministically.
    pub fn note_edit(&mut self, regions: impl IntoIterator<Item = RegionId>, now_ms: u64) -> u64 {
        self.now_ms = now_ms;
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
        for region in regions {
            if self.pending.len() < MAX_PENDING_REGIONS {
                self.pending.insert(region);
            }
        }
        self.due_ms = if self.pending.is_empty() {
            None
        } else {
            Some(now_ms.saturating_add(self.debounce_ms))
        };
        self.generation
    }

    /// Update the virtual clock and enqueue a job when the debounce expires.
    ///
    /// Does not pop the ready job; call [`Self::poll_ready`] for that.
    pub fn advance_to(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
        if self.due_ms.is_some_and(|due| now_ms >= due) && !self.pending.is_empty() {
            self.enqueue_pending();
        }
    }

    /// Advance the clock, expire debounce if due, and pop one ready job.
    pub fn poll_ready(&mut self, now_ms: u64) -> Option<EvalJobRequest> {
        self.advance_to(now_ms);
        self.ready.pop_front()
    }

    /// Flush pending edits immediately (Enter/Calculate/blur), bypassing
    /// debounce, and return the next ready job in FIFO order.
    pub fn flush_now(&mut self, now_ms: u64) -> Option<EvalJobRequest> {
        self.now_ms = now_ms;
        if !self.pending.is_empty() {
            self.enqueue_pending();
        }
        self.ready.pop_front()
    }

    /// Nearest future deadline when a queued debounce will become ready.
    pub fn next_deadline_ms(&self) -> Option<u64> {
        self.due_ms
    }

    /// True when regions are waiting for the debounce deadline.
    pub fn is_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Number of distinct regions waiting in the current debounce window.
    pub fn pending_region_count(&self) -> usize {
        self.pending.len()
    }

    /// Number of ready jobs waiting to be popped.
    pub fn queued_job_count(&self) -> usize {
        self.ready.len()
    }

    /// True when `generation` is still the newest edit generation.
    pub fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }

    /// Cancel pending edits and drop all ready jobs (closes/document switch).
    ///
    /// Bumps generation so in-flight completions carrying older generations
    /// fail their generation check and are discarded.
    pub fn cancel(&mut self) -> u64 {
        self.pending.clear();
        self.due_ms = None;
        self.ready.clear();
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
        self.generation
    }

    fn enqueue_pending(&mut self) {
        let regions: Vec<RegionId> = self.pending.iter().copied().collect();
        self.pending.clear();
        self.due_ms = None;
        if regions.is_empty() {
            return;
        }
        while self.ready.len() >= MAX_QUEUED_JOBS {
            self.ready.pop_front();
        }
        self.ready.push_back(EvalJobRequest {
            generation: self.generation,
            regions,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounce_coalesces_edits_and_uses_virtual_time() {
        let mut scheduler = DebouncedScheduler::new(75);
        let first = scheduler.note_edit([1, 2], 1000);
        assert_eq!(scheduler.next_deadline_ms(), Some(1075));
        scheduler.advance_to(1074);
        assert_eq!(scheduler.queued_job_count(), 0);
        let second = scheduler.note_edit([3], 1050);
        assert!(second > first);
        assert_eq!(scheduler.next_deadline_ms(), Some(1125));
        scheduler.advance_to(1124);
        assert!(scheduler.poll_ready(1124).is_none());
        let job = scheduler.poll_ready(1125).expect("deadline job");
        assert_eq!(job.generation, second);
        assert_eq!(job.regions, vec![1, 2, 3]);
        assert!(!scheduler.is_pending());
        assert!(!job.is_current(first));
        assert!(job.is_current(second));
    }

    #[test]
    fn flush_bypasses_debounce_and_queue_is_bounded() {
        let mut scheduler = DebouncedScheduler::new(75);
        assert!(scheduler.flush_now(10).is_none());

        // Accumulate ready jobs without polling; oldest are dropped at the cap.
        for index in 0..(MAX_QUEUED_JOBS + 4) {
            scheduler.note_edit([index as u64], 100 + index as u64);
            scheduler.advance_to(1000 + index as u64);
        }
        assert_eq!(scheduler.queued_job_count(), MAX_QUEUED_JOBS);
        let oldest = scheduler.poll_ready(2000).expect("bounded queue job");
        assert_eq!(oldest.regions, vec![4]);
        assert_eq!(scheduler.queued_job_count(), MAX_QUEUED_JOBS - 1);
        while scheduler.poll_ready(2000).is_some() {}

        // Flush ignores the debounce deadline and yields pending regions.
        let generation = scheduler.note_edit([99], 3000);
        assert_eq!(scheduler.next_deadline_ms(), Some(3075));
        let job = scheduler.flush_now(3001).expect("immediate flush");
        assert_eq!(job.generation, generation);
        assert_eq!(job.regions, vec![99]);
        assert_eq!(scheduler.next_deadline_ms(), None);
        assert!(!scheduler.is_pending());
    }

    #[test]
    fn cancel_discards_pending_jobs_and_advances_generation() {
        let mut scheduler = DebouncedScheduler::new(75);
        let generation = scheduler.note_edit([5], 0);
        scheduler.advance_to(75);
        assert_eq!(scheduler.queued_job_count(), 1);
        let cancelled = scheduler.cancel();
        assert!(cancelled > generation);
        assert_eq!(scheduler.queued_job_count(), 0);
        assert!(!scheduler.is_current(generation));
        assert!(scheduler.poll_ready(1000).is_none());
    }
}
