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

use std::collections::{BTreeMap, BTreeSet};

use mathcrab_core::{EvalError, Statement, Value};
use mathcrab_document::{CalculationSettings, TableData};
use mathcrab_io::IoPolicy;

use crate::calculation::environment_for_settings;
use crate::dependency::{DependencyIndex, RegionId};
use crate::display_cache::DisplayCache;
use crate::document_regions::table_column_statements;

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
        }
    }

    /// True when this spec carries evaluable content (math statement or table).
    pub fn has_content(&self) -> bool {
        !self.is_text && (self.statement.is_some() || self.table.is_some())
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
}

impl EvalJob {
    /// Execute the job synchronously and return its publishable completion.
    pub fn run(mut self) -> EvalCompletion {
        let evaluated = self.work.evaluate_pending();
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

/// Incremental dependency-aware evaluation engine.
#[derive(Debug, Clone, Default)]
pub struct IncrementalEngine {
    entries: BTreeMap<RegionId, RegionEntry>,
    order: Vec<RegionId>,
    graph: DependencyIndex,
    pending_dirty: BTreeSet<RegionId>,
    outdated: BTreeSet<RegionId>,
    generation: u64,
    eval_counts: BTreeMap<RegionId, u64>,
    last_report: SyncReport,
    calculation: CalculationSettings,
    io_policy: Option<IoPolicy>,
    /// Display results matching the cached evaluations.
    pub(crate) display: DisplayCache,
}

impl IncrementalEngine {
    /// Create an empty engine.
    pub fn new() -> Self {
        Self::default()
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
        let ids: Vec<RegionId> = self.order.clone();
        for id in ids {
            let has_content = self
                .entries
                .get(&id)
                .is_some_and(|entry| entry.spec.has_content());
            if !has_content {
                continue;
            }
            if let Some(entry) = self.entries.get_mut(&id) {
                entry.state = if entry.result.is_some() {
                    RegionState::Stale
                } else {
                    RegionState::Pending
                };
            }
            self.pending_dirty.insert(id);
        }
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
        self.refresh_stale_states();
        true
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
        let ids: Vec<RegionId> = self.order.clone();
        for id in ids {
            let has_content = self
                .entries
                .get(&id)
                .is_some_and(|entry| entry.spec.has_content());
            if !has_content {
                continue;
            }
            if let Some(entry) = self.entries.get_mut(&id) {
                entry.state = if entry.result.is_some() {
                    RegionState::Stale
                } else {
                    RegionState::Pending
                };
            }
            self.pending_dirty.insert(id);
        }
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
        self.refresh_stale_states();
        true
    }

    /// Sync an ordered reading-order snapshot and evaluate dirty regions now.
    ///
    /// This is the synchronous path used by the live editor and tests. It
    /// returns a report naming dirty/evaluated/stale/removed regions.
    pub fn sync(&mut self, specs: &[RegionSpec]) -> SyncReport {
        let mut report = self.prepare_snapshot(specs);
        let evaluated = self.evaluate_pending();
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
        let old_graph = self.graph.clone();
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
            match self.entries.get_mut(&spec.id) {
                Some(entry) => {
                    let old_spec = &entry.spec;
                    let changed = old_spec != &spec;
                    if changed {
                        let effective = old_spec.statement != spec.statement
                            || old_spec.table != spec.table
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
                        RegionEntry {
                            spec,
                            result: None,
                            state: RegionState::Pending,
                            stale_dependency: false,
                            source_revision: 1,
                            uses: Vec::new(),
                            defines: Vec::new(),
                        },
                    );
                }
            }
        }
        self.order = new_order;

        let graph_inputs: Vec<(RegionId, Vec<Statement>, Vec<String>)> = self
            .order
            .iter()
            .filter_map(|id| {
                let entry = self.entries.get(id)?;
                if entry.spec.is_text {
                    Some((*id, Vec::new(), Vec::new()))
                } else if let Some(table) = &entry.spec.table {
                    Some((*id, table_column_statements(table), Vec::new()))
                } else if entry.spec.is_plot {
                    Some((*id, Vec::new(), entry.spec.plot_expressions.clone()))
                } else {
                    Some((
                        *id,
                        entry
                            .spec
                            .statement
                            .iter()
                            .cloned()
                            .collect::<Vec<Statement>>(),
                        entry.spec.plot_expressions.clone(),
                    ))
                }
            })
            .collect();
        let new_graph = DependencyIndex::build_combined(&graph_inputs);

        for id in &self.order {
            let Some(entry) = self.entries.get_mut(id) else {
                continue;
            };
            if let Some(symbols) = new_graph.statements.get(id) {
                entry.uses = symbols
                    .free_references
                    .iter()
                    .map(|reference| reference.name.clone())
                    .collect();
                entry.defines = symbols
                    .defines
                    .iter()
                    .map(|definition| definition.name.clone())
                    .collect();
            } else {
                entry.uses.clear();
                entry.defines.clear();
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
            {
                dirty_roots.insert(*id);
            }
        }

        // A consumer whose latest defining region is failing (or about to be
        // re-evaluated) may fall back to an earlier definition of the same name
        // if the latest redefinition errors. Include those earlier definitions
        // in dirty propagation without changing the public latest-binding graph.
        let propagation_graph = {
            let mut graph = new_graph.clone();
            let mut definitions_by_name: BTreeMap<String, Vec<RegionId>> = BTreeMap::new();
            for id in &new_graph.order {
                if let Some(symbols) = new_graph.statements.get(id) {
                    for definition in &symbols.defines {
                        definitions_by_name
                            .entry(definition.name.clone())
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
                    let Some(definitions) = definitions_by_name.get(name) else {
                        continue;
                    };
                    for &fallback in definitions.iter().take_while(|&&id| id != latest) {
                        if fallback == consumer {
                            continue;
                        }
                        graph
                            .dependencies
                            .entry(consumer)
                            .or_default()
                            .insert(fallback);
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
        let affected = propagation_graph.transitive_dependents(dirty_roots.iter().copied(), true);
        let mut pending_dirty = BTreeSet::new();
        for id in &affected {
            let Some(entry) = self.entries.get(id) else {
                continue;
            };
            if entry.spec.has_content() {
                pending_dirty.insert(*id);
                if entry.result.is_some() {
                    if let Some(entry) = self.entries.get_mut(id) {
                        entry.state = RegionState::Stale;
                    }
                } else if let Some(entry) = self.entries.get_mut(id) {
                    entry.state = RegionState::Pending;
                }
            } else if let Some(entry) = self.entries.get_mut(id) {
                if entry.spec.is_text
                    || (entry.spec.statement.is_none() && entry.spec.table.is_none())
                {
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

        self.graph = new_graph;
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
        if self.pending_dirty.is_empty() {
            self.refresh_stale_states();
            return Vec::new();
        }
        let pending = std::mem::take(&mut self.pending_dirty);
        let cycle_ids: BTreeSet<RegionId> = self.graph.cycles.iter().flatten().copied().collect();
        let order = self.order.clone();
        let mut env = environment_for_settings(&self.calculation);
        env.set_io_policy(self.io_policy.clone());
        let mut evaluated = Vec::new();

        for id in order {
            let Some(entry) = self.entries.get(&id) else {
                continue;
            };
            if entry.spec.is_text {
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
                    if let Some(entry) = self.entries.get_mut(&id) {
                        entry.result = Some(result);
                    }
                    let count = self.eval_counts.entry(id).or_insert(0);
                    *count = count.saturating_add(1);
                    evaluated.push(id);
                } else if let Some(entry) = self.entries.get_mut(&id) {
                    entry.result = Some(Ok(Value::Undefined));
                }
                continue;
            }
            let Some(statement) = entry.spec.statement.clone() else {
                continue;
            };
            if pending.contains(&id) {
                let result = if cycle_ids.contains(&id) {
                    Err(EvalError::InvalidArgument(format!(
                        "dependency cycle involving region {id}"
                    )))
                } else {
                    env.exec(&statement)
                };
                if let Some(entry) = self.entries.get_mut(&id) {
                    entry.result = Some(result);
                }
                let count = self.eval_counts.entry(id).or_insert(0);
                *count = count.saturating_add(1);
                evaluated.push(id);
            } else if let Some(Ok(value)) = &entry.result {
                match &statement {
                    Statement::Define { name, .. }
                    | Statement::GlobalDefine { name, .. }
                    | Statement::DefineFunction { name, .. } => {
                        env.define(name.clone(), value.clone());
                    }
                    Statement::Evaluate(_) | Statement::SymbolicEval { .. } => {}
                }
            }
        }
        self.pending_dirty.clear();
        self.outdated.clear();
        self.refresh_stale_states();
        evaluated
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
            if let Some(entry) = self.entries.get_mut(&id) {
                entry.result = evaluation.result;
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
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
        self.refresh_stale_states();
    }

    /// Clear all cached state and invalidate older job generations.
    pub fn reset(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.graph = DependencyIndex::default();
        self.pending_dirty.clear();
        self.outdated.clear();
        self.eval_counts.clear();
        self.last_report = SyncReport::default();
        self.display = DisplayCache::default();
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
                (entry.spec.parse_invalid || entry.stale_dependency || self.outdated.contains(id))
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

        for id in self.order.clone() {
            let pending = self.pending_dirty.contains(&id) || self.outdated.contains(&id);
            let Some(entry) = self.entries.get_mut(&id) else {
                continue;
            };
            entry.stale_dependency = stale_dependents.contains(&id);
            if pending {
                entry.state = if entry.result.is_some() {
                    RegionState::Stale
                } else {
                    RegionState::Pending
                };
                continue;
            }
            if entry.spec.is_text {
                entry.state = RegionState::Empty;
                continue;
            }
            if entry.spec.parse_invalid {
                entry.state = if entry.result.is_some() || entry.spec.statement.is_some() {
                    RegionState::Stale
                } else {
                    RegionState::Error
                };
                continue;
            }
            if entry.stale_dependency {
                entry.state = if entry.result.is_some() {
                    RegionState::Stale
                } else {
                    RegionState::Pending
                };
                continue;
            }
            if entry.spec.statement.is_none() && entry.spec.table.is_none() {
                entry.state = RegionState::Empty;
                continue;
            }
            entry.state = match &entry.result {
                None => RegionState::NotRun,
                Some(Err(_)) | Some(Ok(Value::Error(_))) => RegionState::Error,
                Some(Ok(_)) => RegionState::Ok,
            };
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
