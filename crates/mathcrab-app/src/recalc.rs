//! Incremental evaluation engine with region caches and stale markers.
//!
//! The engine owns the dependency graph, per-region cached outcomes and the
//! generation counter used to publish background results safely. Document and
//! editor state stay outside this module; callers publish an ordered snapshot
//! of [`RegionSpec`] values (reading order) and the engine evaluates only the
//! changed regions plus their transitive dependents. Unchanged independent
//! regions keep their cached [`Value`]/error results.
//!
//! Evaluation reuses `mathcrab_core::Environment` so name resolution, unit
//! arithmetic, lexical function capture, sentinels and recursion limits match
//! a full reading-order pass. Clean regions reconstruct their cached bindings
//! into the environment before later dirty regions are evaluated.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use mathcrab_core::{EvalError, FormatOptions, Statement, Value};
use mathcrab_document::{CalculationSettings, SolveBlock, TableData};
use mathcrab_io::IoPolicy;

use crate::calculation::environment_for_settings;
use crate::dependency::{DependencyIndex, RegionId, RegionInput};
use crate::display_cache::DisplayCache;
use crate::document_regions::table_column_statements;
use crate::solve_block_ui::{self, SolveBlockEvaluation};

/// Lifecycle state of one region's evaluation result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegionState {
    /// No evaluation has been scheduled or cached yet.
    NotRun,
    /// Region is text or an empty math placeholder with no evaluation work.
    Empty,
    /// Region evaluated successfully and no stale dependency remains.
    Ok,
    /// Cached result is retained but stale (pending recalculation, parse error
    /// in the region, or a parse-invalid upstream dependency).
    Stale,
    /// Recalculation is queued or in flight and no result is published yet.
    Pending,
    /// Parse/evaluation failed and is attached to this region.
    Error,
}

impl RegionState {
    /// Stable lowercase label used in diagnostics and accessibility text.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotRun => "not run",
            Self::Empty => "empty",
            Self::Ok => "ok",
            Self::Stale => "stale",
            Self::Pending => "pending",
            Self::Error => "error",
        }
    }

    /// True for the successful fresh state.
    pub fn is_ok(self) -> bool {
        matches!(self, Self::Ok)
    }

    /// True for stale or pending results.
    pub fn is_stale(self) -> bool {
        matches!(self, Self::Stale | Self::Pending)
    }

    /// True when a job is pending/in flight.
    pub fn is_pending(self) -> bool {
        matches!(self, Self::Pending)
    }

    /// True when the region carries an evaluation/parse error state.
    pub fn is_error(self) -> bool {
        matches!(self, Self::Error)
    }
}

/// Snapshot of one worksheet region fed into the incremental engine.
///
/// `statement` is the effective AST for evaluation: the parsed statement when
/// valid, or the last valid statement while source is parse-invalid. Text and
/// empty math regions use `None`. `source` is the content cache key; changing
/// whitespace/source without changing the effective AST does not re-evaluate.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionSpec {
    /// Stable worksheet region id.
    pub id: RegionId,
    /// Linear source text or text-region content, used as cache content key.
    pub source: String,
    /// Effective statement AST to evaluate, if any.
    pub statement: Option<Statement>,
    /// True while the current source is parse-invalid but the last valid AST
    /// is retained for stale display/evaluation.
    pub parse_invalid: bool,
    /// True for plain text regions (never evaluated).
    pub is_text: bool,
    /// Input-table data defining column vectors when present.
    pub table: Option<TableData>,
    /// True for plot regions tracked for dependency invalidation only.
    pub is_plot: bool,
    /// Plot trace and axis expression sources used for dependency edges and
    /// plot content-change detection. Empty for non-plot regions.
    pub plot_expressions: Vec<String>,
    /// Solve block to evaluate as a whole when present.
    pub solve_block: Option<Arc<SolveBlock>>,
}

impl RegionSpec {
    /// Valid math region spec.
    pub fn math(id: RegionId, source: impl Into<String>, statement: Statement) -> Self {
        Self {
            id,
            source: source.into(),
            statement: Some(statement),
            parse_invalid: false,
            is_text: false,
            table: None,
            is_plot: false,
            plot_expressions: Vec::new(),
            solve_block: None,
        }
    }

    /// Inline embedded math statement inside a rich text region.
    ///
    /// The embedded math's stable id shares the worksheet region id space so
    /// dependency resolution and incremental recalculation track it exactly
    /// like a top-level math region at its paragraph/inline reading position.
    pub fn embedded_math(id: RegionId, source: impl Into<String>, statement: Statement) -> Self {
        Self::math(id, source, statement)
    }

    /// Parse-invalid math region retaining an optional last valid statement.
    pub fn invalid_math(
        id: RegionId,
        source: impl Into<String>,
        last_valid: Option<Statement>,
    ) -> Self {
        Self {
            id,
            source: source.into(),
            statement: last_valid,
            parse_invalid: true,
            is_text: false,
            table: None,
            is_plot: false,
            plot_expressions: Vec::new(),
            solve_block: None,
        }
    }

    /// Empty (or whitespace-only) math placeholder.
    pub fn empty_math(id: RegionId, source: impl Into<String>) -> Self {
        Self {
            id,
            source: source.into(),
            statement: None,
            parse_invalid: false,
            is_text: false,
            table: None,
            is_plot: false,
            plot_expressions: Vec::new(),
            solve_block: None,
        }
    }

    /// Plain text region; participates in ordering but not evaluation.
    pub fn text(id: RegionId, source: impl Into<String>) -> Self {
        Self {
            id,
            source: source.into(),
            statement: None,
            parse_invalid: false,
            is_text: true,
            table: None,
            is_plot: false,
            plot_expressions: Vec::new(),
            solve_block: None,
        }
    }

    /// Plot region spec; participates in dependency invalidation but is not
    /// evaluated by the math engine.
    pub fn plot(id: RegionId, source: impl Into<String>, plot_expressions: Vec<String>) -> Self {
        Self {
            id,
            source: source.into(),
            statement: None,
            parse_invalid: false,
            is_text: false,
            table: None,
            is_plot: true,
            plot_expressions,
            solve_block: None,
        }
    }

    /// Input-table region defining one vector per column in reading order.
    pub fn table(id: RegionId, source: impl Into<String>, table: TableData) -> Self {
        Self {
            id,
            source: source.into(),
            statement: None,
            parse_invalid: false,
            is_text: false,
            table: Some(table),
            is_plot: false,
            plot_expressions: Vec::new(),
            solve_block: None,
        }
    }

    /// Solve block whose solutions are defined for everything after it.
    pub fn solve_block(id: RegionId, block: SolveBlock) -> Self {
        Self {
            solve_block: Some(Arc::new(block)),
            ..Self::empty_math(id, String::new())
        }
    }

    /// True when this spec carries evaluable content (a math statement, a
    /// table or a solve block).
    pub fn has_content(&self) -> bool {
        !self.is_text
            && (self.statement.is_some() || self.table.is_some() || self.solve_block.is_some())
    }
}

/// Published view of one region's evaluation cache and dependencies.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionEvaluation {
    /// Region identifier.
    pub region_id: RegionId,
    /// Current lifecycle state.
    pub state: RegionState,
    /// True when source is parse-invalid (last valid AST retained).
    pub parse_invalid: bool,
    /// True when a parse-invalid upstream region marks this result stale.
    pub stale_dependency: bool,
    /// Cached raw evaluation result for the effective statement.
    pub result: Option<Result<Value, EvalError>>,
    /// Solutions of a solve block that was solved.
    pub solution: Option<Arc<SolveBlockEvaluation>>,
    /// Per-region content revision incremented on any source/spec change.
    pub source_revision: u64,
    /// Unique free references used by this region.
    pub uses: Vec<String>,
    /// Names defined by this region.
    pub defines: Vec<String>,
}

impl RegionEvaluation {
    /// Formatted cache outcome used for deterministic incremental-vs-full
    /// comparisons (ignores unobservable captured-map internals of function
    /// values while preserving all displayed values and errors).
    pub fn outcome_signature(&self, opts: &mathcrab_core::FormatOptions) -> String {
        let payload = match &self.result {
            Some(Ok(value)) => match value {
                Value::Function(function) => {
                    let params = function.params.join(",");
                    match &function.name {
                        Some(name) => format!("fn:{name}({params})"),
                        None => format!("fn:({params})"),
                    }
                }
                Value::Error(error) => format!("error:{error}"),
                other => format!("value:{}", mathcrab_core::format_value(other, opts)),
            },
            Some(Err(error)) => format!("error:{error}"),
            None => "none".to_string(),
        };
        format!(
            "{}|{}|{}|{}",
            self.state.as_str(),
            self.parse_invalid,
            self.stale_dependency,
            payload
        )
    }
}

/// Summary returned by [`IncrementalEngine::sync`] and
/// [`IncrementalEngine::prepare_snapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncReport {
    /// Document generation this report belongs to.
    pub generation: u64,
    /// Regions invalidated/recomputed by this sync in reading order.
    pub dirty: Vec<RegionId>,
    /// Regions actually evaluated (synchronously) by this sync.
    pub evaluated: Vec<RegionId>,
    /// Removed region ids, sorted.
    pub removed: Vec<RegionId>,
    /// Regions currently stale due to parse-invalid self/upstream source.
    pub stale: Vec<RegionId>,
    /// True when defensive cycle detection saw a cyclic graph.
    pub had_cycles: bool,
}

#[derive(Debug, Clone)]
struct RegionEntry {
    spec: RegionSpec,
    result: Option<Result<Value, EvalError>>,
    solution: Option<Arc<SolveBlockEvaluation>>,
    state: RegionState,
    stale_dependency: bool,
    source_revision: u64,
    uses: Vec<String>,
    defines: Vec<String>,
}

/// Generation-tagged snapshot that can be evaluated on a background thread.
#[derive(Debug, Clone)]
pub struct EvalJob {
    /// Generation captured when the job was prepared.
    pub generation: u64,
    /// Dirty regions that need evaluation, in deterministic order.
    pub regions: Vec<RegionId>,
    work: IncrementalEngine,
    /// Ends the calculation early; its results are then worthless.
    stop: Arc<AtomicBool>,
}

impl EvalJob {
    /// Execute the job synchronously and return its publishable completion.
    pub fn run(mut self) -> EvalCompletion {
        let evaluated = self.work.evaluate_until(Some(&self.stop), &mut |_| {});
        let mut evaluations = BTreeMap::new();
        for id in self.work.evaluation_order_for(evaluated.iter().copied()) {
            if let Some(evaluation) = self.work.evaluation(id) {
                evaluations.insert(id, evaluation);
            }
        }
        EvalCompletion {
            generation: self.generation,
            evaluations,
        }
    }
}

/// Result set returned by a background/queued evaluation job.
#[derive(Debug, Clone, PartialEq)]
pub struct EvalCompletion {
    /// Generation that produced this completion.
    pub generation: u64,
    /// Fresh evaluations for regions that were dirty in that generation.
    pub evaluations: BTreeMap<RegionId, RegionEvaluation>,
}

impl EvalCompletion {
    /// True when this completion is still allowed to publish.
    pub fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}

/// Run a prepared evaluation job on a separate worker thread.
///
/// The UI thread remains the only owner of the document and engine; it must
/// call [`IncrementalEngine::apply_completion`] on the calling thread and
/// discard stale generations.
pub fn spawn_eval_job(job: EvalJob) -> std::thread::JoinHandle<EvalCompletion> {
    std::thread::spawn(move || job.run())
}

/// Run a prepared job synchronously (deterministic alternative to threads).
pub fn run_eval_job(job: EvalJob) -> EvalCompletion {
    job.run()
}

/// Stack of the thread that calculates in the background.
const WORKER_STACK: usize = 32 * 1024 * 1024;

/// Incremental dependency-aware evaluation engine.
#[derive(Debug, Clone, Default)]
pub struct IncrementalEngine {
    /// Shared with the copy that a background calculation works on.
    entries: BTreeMap<RegionId, Arc<RegionEntry>>,
    order: Vec<RegionId>,
    graph: Arc<DependencyIndex>,
    pending_dirty: BTreeSet<RegionId>,
    outdated: BTreeSet<RegionId>,
    /// Regions whose calculation was stopped. They wait until they change or
    /// a calculation is asked for.
    stopped: BTreeSet<RegionId>,
    generation: u64,
    eval_counts: BTreeMap<RegionId, u64>,
    last_report: SyncReport,
    calculation: CalculationSettings,
    io_policy: Option<IoPolicy>,
    /// Display results matching the cached evaluations.
    pub(crate) display: DisplayCache,
    /// How long to wait for a calculation before it goes on in the background;
    /// `None` waits for all of them.
    patience: Option<Duration>,
    /// Counts changes to what has to be calculated.
    work_revision: u64,
    running: RunningSlot,
}

/// The calculation in the background, if any. A copied engine has none.
#[derive(Debug, Default)]
struct RunningSlot(Option<Running>);

impl Clone for RunningSlot {
    fn clone(&self) -> Self {
        Self(None)
    }
}

/// A calculation on another thread.
#[derive(Debug)]
struct Running {
    /// [`IncrementalEngine::work_revision`] it was started for.
    revision: u64,
    stop: Arc<AtomicBool>,
    results: Receiver<Message>,
}

/// What the calculation in the background reports.
enum Message {
    Finished(Box<Finished>),
    /// All regions are calculated.
    Done,
}

/// New result of one region.
struct Finished {
    id: RegionId,
    result: Option<Result<Value, EvalError>>,
    solution: Option<Arc<SolveBlockEvaluation>>,
}

impl Drop for Running {
    /// Nobody waits for the results any more.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl IncrementalEngine {
    /// Create an empty engine.
    pub fn new() -> Self {
        Self::default()
    }

    fn entry_mut(&mut self, id: &RegionId) -> Option<&mut RegionEntry> {
        self.entries.get_mut(id).map(Arc::make_mut)
    }

    /// Let calculations that take longer than `patience` go on in the
    /// background. [`Self::poll`] collects their results.
    pub fn set_patience(&mut self, patience: Option<Duration>) {
        self.patience = patience;
    }

    /// True while a calculation goes on in the background.
    pub fn is_running(&self) -> bool {
        self.running.0.is_some()
    }

    /// Take over the results that the background calculation has so far.
    /// Returns `true` when there are new ones.
    pub fn poll(&mut self) -> bool {
        !self.collect(Some(Duration::ZERO)).is_empty()
    }

    /// Wait for the calculation in the background. Returns `true` when there
    /// are new results.
    pub fn finish(&mut self) -> bool {
        !self.collect(None).is_empty()
    }

    /// Take over results of the background calculation for as long as
    /// `patience` allows, or all of them. Returns the changed regions.
    fn collect(&mut self, patience: Option<Duration>) -> Vec<RegionId> {
        let Some(running) = self.running.0.take() else {
            return Vec::new();
        };
        if running.revision != self.work_revision {
            return Vec::new();
        }
        let deadline = patience.map(|patience| Instant::now() + patience);
        let mut changed = Vec::new();
        loop {
            let message = match deadline {
                Some(deadline) => running
                    .results
                    .recv_timeout(deadline.saturating_duration_since(Instant::now())),
                None => running
                    .results
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(Message::Finished(finished)) => {
                    let Finished {
                        id,
                        result,
                        solution,
                    } = *finished;
                    if let Some(entry) = self.entry_mut(&id) {
                        entry.result = result;
                        entry.solution = solution;
                        self.pending_dirty.remove(&id);
                        self.outdated.remove(&id);
                        changed.push(id);
                    }
                }
                Ok(Message::Done) => {
                    self.pending_dirty.clear();
                    self.outdated.clear();
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.running.0 = Some(running);
                    break;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    // The thread broke down; do not try the rest again.
                    changed.extend(self.pending_dirty.iter().copied());
                    self.stop();
                    break;
                }
            }
        }
        if !changed.is_empty() {
            self.refresh_stale_states();
            self.last_report.stale = self.stale_ids();
            self.last_report.evaluated = self.evaluation_order_for(changed.iter().copied());
        }
        changed
    }

    /// Calculate what is pending in the background and wait for it as long as
    /// the patience allows.
    fn start_pending(&mut self, patience: Duration) -> Vec<RegionId> {
        if self
            .running
            .0
            .as_ref()
            .is_some_and(|running| running.revision == self.work_revision)
        {
            return Vec::new();
        }
        self.running.0 = None;
        let Some(mut job) = self.take_job() else {
            return self.evaluate_pending();
        };
        let (sender, results) = channel();
        let running = Running {
            revision: self.work_revision,
            stop: Arc::clone(&job.stop),
            results,
        };
        // Deep function calls need more than the default stack.
        let worker = std::thread::Builder::new()
            .name("calculation".to_string())
            .stack_size(WORKER_STACK)
            .spawn(move || {
                // Nobody listens any more once the calculation is replaced.
                job.work.evaluate_until(Some(&job.stop), &mut |finished| {
                    let _ = sender.send(Message::Finished(Box::new(finished)));
                });
                let _ = sender.send(Message::Done);
            });
        if worker.is_err() {
            return self.evaluate_pending();
        }
        self.running.0 = Some(running);
        let changed = self.collect(Some(patience));
        self.evaluation_order_for(changed)
    }

    /// Worksheet calculation settings currently applied by the evaluator.
    pub fn calculation_settings(&self) -> &CalculationSettings {
        &self.calculation
    }

    /// Worksheet-relative file-access policy applied to I/O builtins.
    pub fn io_policy(&self) -> Option<&IoPolicy> {
        self.io_policy.as_ref()
    }

    /// Install or replace the sandboxed file-access policy.
    ///
    /// When the policy changes, every evaluable region is marked pending so
    /// `READCSV`, `READEXCEL`, and other file-access results recompute against
    /// the new worksheet folder or sandbox settings.
    pub fn set_io_policy(&mut self, policy: Option<IoPolicy>) -> bool {
        if self.io_policy == policy {
            return false;
        }
        self.io_policy = policy;
        self.mark_all_pending();
        true
    }

    /// Have every region calculated again by the next pass.
    pub fn mark_all_pending(&mut self) {
        let ids: Vec<RegionId> = self.order.clone();
        for id in ids {
            let has_content = self
                .entries
                .get(&id)
                .is_some_and(|entry| entry.spec.has_content());
            if !has_content {
                continue;
            }
            if let Some(entry) = self.entry_mut(&id) {
                entry.state = if entry.result.is_some() {
                    RegionState::Stale
                } else {
                    RegionState::Pending
                };
            }
            self.pending_dirty.insert(id);
        }
        self.work_revision = self.work_revision.wrapping_add(1);
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
        self.refresh_stale_states();
    }

    /// Configure `ORIGIN`, `TOL`, `CTOL`, and related calculation settings.
    ///
    /// Returns `true` when the settings changed; all tracked evaluable regions
    /// are then marked pending so the next snapshot pass recomputes them.
    pub fn set_calculation_settings(&mut self, settings: CalculationSettings) -> bool {
        let settings = settings.clamped();
        if self.calculation == settings {
            return false;
        }
        let evaluation_changed =
            !crate::calculation::same_evaluation_settings(&self.calculation, &settings);
        self.calculation = settings;
        if !evaluation_changed {
            return true;
        }
        self.mark_all_pending();
        true
    }

    /// Sync an ordered reading-order snapshot and evaluate dirty regions now.
    ///
    /// This is the synchronous path used by the live editor and tests. It
    /// returns a report naming dirty/evaluated/stale/removed regions.
    pub fn sync(&mut self, specs: &[RegionSpec]) -> SyncReport {
        let mut report = self.prepare_snapshot(specs);
        let evaluated = match self.patience {
            Some(patience) => self.start_pending(patience),
            None => self.evaluate_pending(),
        };
        report.evaluated = evaluated;
        report.stale = self.stale_ids();
        self.last_report = report.clone();
        report
    }

    /// Update content/order and mark affected regions stale/pending without
    /// evaluating them yet.
    ///
    /// A subsequent [`Self::evaluate_pending`] (or [`Self::take_job`]) publishes
    /// the fresh results. A newer snapshot or [`Self::reset`] bumps the
    /// generation so old completions are discarded.
    pub fn prepare_snapshot(&mut self, specs: &[RegionSpec]) -> SyncReport {
        let normalized = normalize_specs(specs);
        self.order.clear();
        let old_graph = std::mem::take(&mut self.graph);
        let old_pending = std::mem::take(&mut self.pending_dirty);
        let old_outdated = std::mem::take(&mut self.outdated);
        let old_ids: BTreeSet<RegionId> = self.entries.keys().copied().collect();
        let new_ids: BTreeSet<RegionId> = normalized.iter().map(|spec| spec.id).collect();

        let removed: Vec<RegionId> = old_ids
            .difference(&new_ids)
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        for id in &removed {
            self.entries.remove(id);
            self.eval_counts.remove(id);
        }

        let mut new_order = Vec::with_capacity(normalized.len());
        let mut added = BTreeSet::new();
        let mut effective_changed = BTreeSet::new();
        let mut parse_changed = BTreeSet::new();
        for spec in normalized {
            new_order.push(spec.id);
            match self.entry_mut(&spec.id) {
                Some(entry) => {
                    let old_spec = &entry.spec;
                    let changed = old_spec != &spec;
                    if changed {
                        let effective = old_spec.statement != spec.statement
                            || old_spec.table != spec.table
                            || old_spec.solve_block != spec.solve_block
                            || old_spec.is_text != spec.is_text
                            || old_spec.is_plot != spec.is_plot
                            || old_spec.plot_expressions != spec.plot_expressions;
                        let parse = old_spec.parse_invalid != spec.parse_invalid;
                        if effective {
                            effective_changed.insert(spec.id);
                        }
                        if parse {
                            parse_changed.insert(spec.id);
                        }
                        entry.source_revision = entry.source_revision.saturating_add(1);
                        entry.spec = spec;
                    }
                }
                None => {
                    added.insert(spec.id);
                    self.entries.insert(
                        spec.id,
                        Arc::new(RegionEntry {
                            spec,
                            result: None,
                            solution: None,
                            state: RegionState::Pending,
                            stale_dependency: false,
                            source_revision: 1,
                            uses: Vec::new(),
                            defines: Vec::new(),
                        }),
                    );
                }
            }
        }
        self.order = new_order;

        let graph_inputs: Vec<RegionInput<'_>> = self
            .order
            .iter()
            .filter_map(|id| {
                let entry = self.entries.get(id)?;
                let spec = &entry.spec;
                let statements = if spec.is_text || spec.is_plot {
                    Cow::default()
                } else if let Some(table) = &spec.table {
                    Cow::Owned(table_column_statements(table))
                } else if let Some(block) = &spec.solve_block {
                    Cow::Owned(solve_block_ui::dependency_statements(block))
                } else {
                    Cow::Borrowed(spec.statement.as_slice())
                };
                let plot_expressions = if spec.is_text || spec.table.is_some() {
                    &[][..]
                } else {
                    &spec.plot_expressions[..]
                };
                Some((*id, statements, plot_expressions))
            })
            .collect();
        let new_graph = DependencyIndex::build_combined(&graph_inputs);

        for id in &self.order {
            let Some(entry) = self.entries.get_mut(id) else {
                continue;
            };
            let (uses, defines): (Vec<String>, Vec<String>) = match new_graph.statements.get(id) {
                Some(symbols) => (
                    symbols
                        .free_references
                        .iter()
                        .map(|reference| reference.name.clone())
                        .collect(),
                    symbols
                        .defines
                        .iter()
                        .map(|definition| definition.name.clone())
                        .collect(),
                ),
                None => Default::default(),
            };
            if entry.uses != uses || entry.defines != defines {
                let entry = Arc::make_mut(entry);
                entry.uses = uses;
                entry.defines = defines;
            }
        }

        let mut dirty_roots = BTreeSet::new();
        dirty_roots.extend(added.iter().copied());
        dirty_roots.extend(effective_changed.iter().copied());
        let mut resolution_changed = BTreeSet::new();
        for id in &self.order {
            if added.contains(id) {
                continue;
            }
            let old_resolved = old_graph.resolved_bindings.get(id);
            let new_resolved = new_graph.resolved_bindings.get(id);
            if old_resolved != new_resolved {
                resolution_changed.insert(*id);
            }
        }
        dirty_roots.extend(resolution_changed);
        if !dirty_roots.is_empty() || !parse_changed.is_empty() || !removed.is_empty() {
            self.work_revision = self.work_revision.wrapping_add(1);
        }
        for id in old_pending.into_iter().chain(old_outdated) {
            if new_ids.contains(&id) {
                dirty_roots.insert(id);
            }
        }
        // Defensive: any region with an effective statement but no cached result
        // must be scheduled even if content equality looked unchanged.
        for id in &self.order {
            if let Some(entry) = self.entries.get(id)
                && entry.spec.has_content()
                && entry.result.is_none()
                && !self.stopped.contains(id)
            {
                dirty_roots.insert(*id);
            }
        }

        // A consumer whose latest defining region is failing (or about to be
        // re-evaluated) may fall back to an earlier definition of the same name
        // if the latest redefinition errors. Include those earlier definitions
        // in dirty propagation without changing the public latest-binding graph.
        let propagation_graph = {
            let mut graph = DependencyIndex {
                order: new_graph.order.clone(),
                dependents: new_graph.dependents.clone(),
                ..DependencyIndex::default()
            };
            let mut definitions_by_name: BTreeMap<&str, Vec<RegionId>> = BTreeMap::new();
            for id in &new_graph.order {
                if let Some(symbols) = new_graph.statements.get(id) {
                    for definition in &symbols.defines {
                        definitions_by_name
                            .entry(definition.name.as_str())
                            .or_default()
                            .push(*id);
                    }
                }
            }
            for (&consumer, resolved) in &new_graph.resolved_bindings {
                for (name, &latest) in resolved {
                    let latest_failing = matches!(
                        self.entries
                            .get(&latest)
                            .and_then(|entry| entry.result.as_ref()),
                        Some(Err(_))
                    );
                    if !latest_failing && !dirty_roots.contains(&latest) {
                        continue;
                    }
                    let Some(definitions) = definitions_by_name.get(name.as_str()) else {
                        continue;
                    };
                    for &fallback in definitions.iter().take_while(|&&id| id != latest) {
                        if fallback == consumer {
                            continue;
                        }
                        graph
                            .dependents
                            .entry(fallback)
                            .or_default()
                            .insert(consumer);
                    }
                }
            }
            graph
        };
        // What was stopped goes on when a changed region needs it.
        let mut stopped = std::mem::take(&mut self.stopped);
        stopped.retain(|id| new_ids.contains(id));
        let affected = loop {
            let affected =
                propagation_graph.transitive_dependents(dirty_roots.iter().copied(), true);
            stopped.retain(|id| !affected.contains(id));
            let needed: Vec<RegionId> = affected
                .iter()
                .filter_map(|id| new_graph.resolved_bindings.get(id))
                .flat_map(|resolved| resolved.values().copied())
                .filter(|id| stopped.contains(id))
                .collect();
            if needed.is_empty() {
                break affected;
            }
            dirty_roots.extend(needed);
        };
        self.stopped = stopped;
        let mut pending_dirty = BTreeSet::new();
        for id in &affected {
            let Some(entry) = self.entries.get(id) else {
                continue;
            };
            if entry.spec.has_content() {
                pending_dirty.insert(*id);
                if entry.result.is_some() {
                    if let Some(entry) = self.entry_mut(id) {
                        entry.state = RegionState::Stale;
                    }
                } else if let Some(entry) = self.entry_mut(id) {
                    entry.state = RegionState::Pending;
                }
            } else if let Some(entry) = self.entry_mut(id) {
                if !entry.spec.has_content() {
                    // Text and empty/parse-invalid-without-last-valid regions
                    // cannot retain an older expression's raw value.
                    entry.result = None;
                    entry.state = if entry.spec.is_text {
                        RegionState::Empty
                    } else if entry.spec.parse_invalid {
                        RegionState::Error
                    } else {
                        RegionState::Empty
                    };
                } else if parse_changed.contains(id) {
                    entry.state = if entry.spec.parse_invalid {
                        if entry.result.is_some() {
                            RegionState::Stale
                        } else {
                            RegionState::Error
                        }
                    } else {
                        RegionState::Empty
                    };
                }
            }
        }

        self.graph = Arc::new(new_graph);
        self.pending_dirty = pending_dirty;
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
        self.refresh_stale_states();

        let plot_dirty: BTreeSet<RegionId> = affected
            .iter()
            .copied()
            .filter(|id| self.entries.get(id).is_some_and(|entry| entry.spec.is_plot))
            .collect();
        let dirty: Vec<RegionId> = self.evaluation_order_for(
            self.pending_dirty
                .iter()
                .copied()
                .chain(plot_dirty.iter().copied()),
        );
        let report = SyncReport {
            generation: self.generation,
            dirty,
            evaluated: Vec::new(),
            removed,
            stale: self.stale_ids(),
            had_cycles: self.graph.has_cycles(),
        };
        self.last_report = report.clone();
        report
    }

    /// Evaluate all regions currently marked pending in reading order.
    ///
    /// Returns evaluated region ids in deterministic evaluation order.
    pub fn evaluate_pending(&mut self) -> Vec<RegionId> {
        self.evaluate_until(None, &mut |_| {})
    }

    /// Evaluate what is pending until `stop` is set, passing on each result as
    /// soon as it is there.
    fn evaluate_until(
        &mut self,
        stop: Option<&Arc<AtomicBool>>,
        publish: &mut dyn FnMut(Finished),
    ) -> Vec<RegionId> {
        if self.pending_dirty.is_empty() {
            self.refresh_stale_states();
            return Vec::new();
        }
        let pending = std::mem::take(&mut self.pending_dirty);
        let cycle_ids: BTreeSet<RegionId> = self.graph.cycles.iter().flatten().copied().collect();
        let order = self.order.clone();
        let mut env = environment_for_settings(&self.calculation);
        env.set_io_policy(self.io_policy.clone());
        env.set_stop_flag(stop.cloned());
        let mut evaluated = Vec::new();

        for id in order {
            if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                break;
            }
            let Some(entry) = self.entries.get(&id) else {
                continue;
            };
            if entry.spec.is_text {
                continue;
            }
            if let Some(block) = entry.spec.solve_block.clone() {
                if pending.contains(&id) {
                    let solved = solve_block_ui::evaluate_solve_block(
                        &block,
                        &env,
                        &FormatOptions::default(),
                    );
                    let (result, solution) = match solved {
                        Ok(solution) => (Ok(Value::Undefined), Some(Arc::new(solution))),
                        Err(error) => (Err(EvalError::InvalidArgument(error)), None),
                    };
                    if let Some(entry) = self.entry_mut(&id) {
                        entry.result = Some(result);
                        entry.solution = solution;
                    }
                    let count = self.eval_counts.entry(id).or_insert(0);
                    *count = count.saturating_add(1);
                    evaluated.push(id);
                    self.publish(id, publish);
                }
                if let Some(solution) = self.entries.get(&id).and_then(|e| e.solution.as_ref()) {
                    solve_block_ui::bind_solution(&mut env, solution);
                }
                continue;
            }
            if let Some(table) = entry.spec.table.clone() {
                let mut table_error: Option<EvalError> = None;
                for statement in table_column_statements(&table) {
                    if let Err(error) = env.exec(&statement)
                        && table_error.is_none()
                    {
                        table_error = Some(error);
                    }
                }
                if pending.contains(&id) {
                    let result = if cycle_ids.contains(&id) {
                        Err(EvalError::InvalidArgument(format!(
                            "dependency cycle involving region {id}"
                        )))
                    } else if let Some(error) = table_error {
                        Err(error)
                    } else {
                        Ok(Value::Undefined)
                    };
                    if let Some(entry) = self.entry_mut(&id) {
                        entry.result = Some(result);
                    }
                    let count = self.eval_counts.entry(id).or_insert(0);
                    *count = count.saturating_add(1);
                    evaluated.push(id);
                    self.publish(id, publish);
                } else if let Some(entry) = self.entry_mut(&id) {
                    entry.result = Some(Ok(Value::Undefined));
                }
                continue;
            }
            let Some(statement) = &entry.spec.statement else {
                continue;
            };
            if pending.contains(&id) {
                let result = if cycle_ids.contains(&id) {
                    Err(EvalError::InvalidArgument(format!(
                        "dependency cycle involving region {id}"
                    )))
                } else {
                    env.exec(statement)
                };
                if let Some(entry) = self.entry_mut(&id) {
                    entry.result = Some(result);
                }
                let count = self.eval_counts.entry(id).or_insert(0);
                *count = count.saturating_add(1);
                evaluated.push(id);
                self.publish(id, publish);
            } else if let Some(Ok(value)) = &entry.result {
                let single_value = matches!(
                    statement.base(),
                    Statement::Define { .. }
                        | Statement::GlobalDefine { .. }
                        | Statement::DefineElements { .. }
                        | Statement::DefineFunction { .. }
                );
                if single_value {
                    if let Some(name) = statement.defined_name() {
                        env.define(name, value.clone());
                    }
                } else if !statement.defined_names().is_empty() {
                    // Destructuring stores one right-hand side value, not each
                    // target binding; replay it to populate every target.
                    let _ = env.exec(statement);
                }
            } else if !statement.cleared_names().is_empty() {
                // It has no value, but an effect on what follows.
                let _ = env.exec(statement);
            }
        }
        self.pending_dirty.clear();
        self.outdated.clear();
        self.refresh_stale_states();
        evaluated
    }

    fn publish(&self, id: RegionId, publish: &mut dyn FnMut(Finished)) {
        if let Some(entry) = self.entries.get(&id) {
            publish(Finished {
                id,
                result: entry.result.clone(),
                solution: entry.solution.clone(),
            });
        }
    }

    /// Prepare a background/queued job for pending dirty regions.
    ///
    /// Returns `None` when no regions need evaluation. The job owns a snapshot
    /// and never mutates this engine; apply its completion on the UI thread.
    pub fn take_job(&mut self) -> Option<EvalJob> {
        if self.pending_dirty.is_empty() {
            return None;
        }
        let generation = self.generation;
        let regions = self.evaluation_order_for(self.pending_dirty.iter().copied());
        Some(EvalJob {
            generation,
            regions,
            work: self.clone(),
            stop: Arc::default(),
        })
    }

    /// Apply a job completion if and only if its generation is still current.
    ///
    /// Returns `true` when results were accepted. Stale completions (from an
    /// older document/edit generation, reset, or cancellation) are discarded
    /// without mutating caches.
    pub fn apply_completion(&mut self, completion: EvalCompletion) -> bool {
        if completion.generation != self.generation {
            return false;
        }
        let mut applied_ids = Vec::new();
        for (id, evaluation) in completion.evaluations {
            if !self.pending_dirty.contains(&id) {
                continue;
            }
            if let Some(entry) = self.entry_mut(&id) {
                entry.result = evaluation.result;
                entry.solution = evaluation.solution;
                entry.state = evaluation.state;
                self.pending_dirty.remove(&id);
                applied_ids.push(id);
            }
        }
        self.refresh_stale_states();
        self.last_report.stale = self.stale_ids();
        self.last_report.evaluated = self.evaluation_order_for(applied_ids.iter().copied());
        !applied_ids.is_empty()
    }

    /// Cancel pending work on document close/switch and invalidate any
    /// in-flight job generation.
    ///
    /// Cancelled regions stay stale/pending until a later snapshot recomputes
    /// them; stale completions carrying the previous generation are discarded.
    pub fn cancel_pending(&mut self) {
        self.outdated.extend(self.pending_dirty.iter().copied());
        self.pending_dirty.clear();
        self.running.0 = None;
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
        self.refresh_stale_states();
    }

    /// End the calculation and leave what it has not reached as it is until it
    /// changes, something that needs it changes, or [`Self::resume`].
    pub fn stop(&mut self) {
        let waiting = std::mem::take(&mut self.pending_dirty);
        self.stopped.extend(waiting);
        self.cancel_pending();
    }

    /// Calculate again what was stopped, with the next snapshot.
    pub fn resume(&mut self) {
        let stopped = std::mem::take(&mut self.stopped);
        self.pending_dirty.extend(stopped);
    }

    /// Whether the result of a region is not up to date.
    fn is_waiting(&self, id: &RegionId) -> bool {
        self.outdated.contains(id) || self.stopped.contains(id)
    }

    /// Clear all cached state and invalidate older job generations.
    pub fn reset(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.graph = Arc::default();
        self.pending_dirty.clear();
        self.outdated.clear();
        self.stopped.clear();
        self.eval_counts.clear();
        self.last_report = SyncReport::default();
        self.display = DisplayCache::default();
        self.running.0 = None;
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
    }

    /// Replace one region spec in place (or append a new region).
    pub fn upsert_region(&mut self, spec: RegionSpec) -> SyncReport {
        let mut specs = self.specs();
        if let Some(existing) = specs.iter_mut().find(|existing| existing.id == spec.id) {
            *existing = spec;
        } else {
            specs.push(spec);
        }
        self.sync(&specs)
    }

    /// Remove a region and re-resolve reading order.
    pub fn remove_region(&mut self, id: RegionId) -> SyncReport {
        let specs: Vec<RegionSpec> = self
            .specs()
            .into_iter()
            .filter(|spec| spec.id != id)
            .collect();
        self.sync(&specs)
    }

    /// Move an existing region to a new zero-based reading-order index.
    pub fn move_region(&mut self, id: RegionId, to_index: usize) -> SyncReport {
        let mut specs = self.specs();
        let Some(from_index) = specs.iter().position(|spec| spec.id == id) else {
            return self.last_report.clone();
        };
        let spec = specs.remove(from_index);
        let target = to_index.min(specs.len());
        specs.insert(target, spec);
        self.sync(&specs)
    }

    /// Replace reading order with a permutation of existing region ids.
    ///
    /// Malformed orders (missing/unknown/duplicate ids) leave state unchanged
    /// and return the previous report without panicking.
    pub fn set_order(&mut self, order: &[RegionId]) -> SyncReport {
        let mut specs = self.specs();
        if order.len() != specs.len() {
            return self.last_report.clone();
        }
        let mut by_id: BTreeMap<RegionId, RegionSpec> =
            specs.drain(..).map(|spec| (spec.id, spec)).collect();
        let mut ordered = Vec::with_capacity(order.len());
        for id in order {
            let Some(spec) = by_id.remove(id) else {
                return self.last_report.clone();
            };
            ordered.push(spec);
        }
        if !by_id.is_empty() {
            return self.last_report.clone();
        }
        self.sync(&ordered)
    }

    /// Current deterministic topological evaluation plan.
    pub fn evaluation_plan(&self) -> Vec<RegionId> {
        self.graph.plan()
    }

    /// Current static dependency graph.
    pub fn graph(&self) -> &DependencyIndex {
        &self.graph
    }

    /// Current document generation used to tag jobs.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Last sync report.
    pub fn last_report(&self) -> &SyncReport {
        &self.last_report
    }

    /// Whether a manual calculation would bring results up to date.
    pub fn needs_calculation(&self) -> bool {
        !self.pending_dirty.is_empty() || !self.outdated.is_empty() || !self.stopped.is_empty()
    }

    /// True when dirty regions are waiting for evaluation.
    pub fn has_pending(&self) -> bool {
        !self.pending_dirty.is_empty()
    }

    /// Current region state, if tracked.
    pub fn state(&self, id: RegionId) -> Option<RegionState> {
        self.entries.get(&id).map(|entry| entry.state)
    }

    /// Cached raw result for a region, if evaluated.
    pub fn raw_result(&self, id: RegionId) -> Option<&Result<Value, EvalError>> {
        self.entries
            .get(&id)
            .and_then(|entry| entry.result.as_ref())
    }

    /// Published evaluation view for one region.
    pub fn evaluation(&self, id: RegionId) -> Option<RegionEvaluation> {
        let entry = self.entries.get(&id)?;
        Some(RegionEvaluation {
            region_id: id,
            state: entry.state,
            parse_invalid: entry.spec.parse_invalid,
            stale_dependency: entry.stale_dependency,
            result: entry.result.clone(),
            solution: entry.solution.clone(),
            source_revision: entry.source_revision,
            uses: entry.uses.clone(),
            defines: entry.defines.clone(),
        })
    }

    /// All tracked evaluations updated with current states.
    pub fn evaluations(&mut self) -> BTreeMap<RegionId, RegionEvaluation> {
        self.refresh_stale_states();
        self.order
            .iter()
            .filter_map(|id| self.evaluation(*id))
            .map(|evaluation| (evaluation.region_id, evaluation))
            .collect()
    }

    /// Read-only evaluation map without refreshing state.
    pub fn evaluations_snapshot(&self) -> BTreeMap<RegionId, RegionEvaluation> {
        self.order
            .iter()
            .filter_map(|id| self.evaluation(*id))
            .map(|evaluation| (evaluation.region_id, evaluation))
            .collect()
    }

    /// Number of times a region's AST has actually been evaluated.
    pub fn evaluation_count(&self, id: RegionId) -> u64 {
        self.eval_counts.get(&id).copied().unwrap_or(0)
    }

    /// Total number of region evaluations performed since reset.
    pub fn total_evaluation_count(&self) -> u64 {
        self.eval_counts.values().copied().sum()
    }

    /// Current specs in reading order.
    pub fn specs(&self) -> Vec<RegionSpec> {
        self.order
            .iter()
            .filter_map(|id| self.entries.get(id).map(|entry| entry.spec.clone()))
            .collect()
    }

    fn evaluation_order_for(&self, ids: impl IntoIterator<Item = RegionId>) -> Vec<RegionId> {
        let set: BTreeSet<RegionId> = ids.into_iter().collect();
        self.order
            .iter()
            .copied()
            .filter(|id| set.contains(id))
            .collect()
    }

    fn stale_ids(&self) -> Vec<RegionId> {
        self.order
            .iter()
            .filter_map(|id| {
                let entry = self.entries.get(id)?;
                (entry.spec.parse_invalid || entry.stale_dependency || self.is_waiting(id))
                    .then_some(*id)
            })
            .collect()
    }

    fn refresh_stale_states(&mut self) {
        let parse_invalid_roots: Vec<RegionId> = self
            .order
            .iter()
            .filter_map(|id| {
                let entry = self.entries.get(id)?;
                entry.spec.parse_invalid.then_some(*id)
            })
            .collect();
        let stale_dependents = self
            .graph
            .transitive_dependents(parse_invalid_roots.iter().copied(), false);

        for id in &self.order {
            let Some(entry) = self.entries.get_mut(id) else {
                continue;
            };
            let stale_dependency = stale_dependents.contains(id);
            let has_result = entry.result.is_some();
            let waiting = if has_result {
                RegionState::Stale
            } else {
                RegionState::Pending
            };
            let state = if self.pending_dirty.contains(id)
                || self.outdated.contains(id)
                || self.stopped.contains(id)
            {
                waiting
            } else if entry.spec.is_text {
                RegionState::Empty
            } else if entry.spec.parse_invalid {
                if has_result || entry.spec.statement.is_some() {
                    RegionState::Stale
                } else {
                    RegionState::Error
                }
            } else if stale_dependency {
                waiting
            } else if !entry.spec.has_content() {
                RegionState::Empty
            } else {
                match &entry.result {
                    None => RegionState::NotRun,
                    Some(Err(_)) | Some(Ok(Value::Error(_))) => RegionState::Error,
                    Some(Ok(_)) => RegionState::Ok,
                }
            };
            if entry.stale_dependency != stale_dependency || entry.state != state {
                let entry = Arc::make_mut(entry);
                entry.stale_dependency = stale_dependency;
                entry.state = state;
            }
        }
    }
}

fn normalize_specs(specs: &[RegionSpec]) -> Vec<RegionSpec> {
    let mut seen = BTreeSet::new();
    let mut normalized = Vec::with_capacity(specs.len());
    for spec in specs {
        if seen.insert(spec.id) {
            normalized.push(spec.clone());
        }
    }
    normalized
}

/// Evaluate a complete snapshot with a fresh engine using explicit worksheet
/// calculation settings (`ORIGIN`, `TOL`, `CTOL`, seed).
pub fn full_recompute_with_settings(
    specs: &[RegionSpec],
    settings: CalculationSettings,
) -> BTreeMap<RegionId, RegionEvaluation> {
    full_recompute_with_settings_and_io(specs, settings, None)
}

/// Evaluate a complete snapshot with explicit calculation settings and a
/// sandboxed file-access policy.
pub fn full_recompute_with_settings_and_io(
    specs: &[RegionSpec],
    settings: CalculationSettings,
    io_policy: Option<IoPolicy>,
) -> BTreeMap<RegionId, RegionEvaluation> {
    let mut engine = IncrementalEngine::new();
    engine.set_calculation_settings(settings);
    engine.set_io_policy(io_policy);
    engine.sync(specs);
    engine.evaluations_snapshot()
}

/// Evaluate a complete snapshot with a fresh engine.
///
/// Used by tests and as the correctness fallback for incremental results.
pub fn full_recompute(specs: &[RegionSpec]) -> BTreeMap<RegionId, RegionEvaluation> {
    full_recompute_with_settings(specs, CalculationSettings::default())
}
