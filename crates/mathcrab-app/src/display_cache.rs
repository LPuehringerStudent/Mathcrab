//! Per-region display results kept between worksheet refreshes.
//!
//! Every entry stores the inputs that produced it and is used only while they
//! compare equal, so a refresh with a cache always builds the same displays as
//! one without. Only the latest result of each region is kept.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use mathcrab_core::{Environment, Statement};
use mathcrab_document::{PlotRegion, RichTextDocument};
use mathcrab_plot::{Bindings, TraceCache};

use crate::domain::{EvalOutcome, MathLayout, Size};
use crate::formatting::FormattedMatrix;
use crate::math_look::MathLook;
use crate::plot_ui::{PlotRenderData, evaluate_plot_region_cached, plot_region_expressions};
use crate::symbolic_bridge::{SymbolicSeeds, resolve_statement};

/// Display results of one worksheet's regions.
#[derive(Debug, Default)]
pub struct DisplayCache {
    math: HashMap<u64, MathEntry>,
    symbolic: HashMap<u64, SymbolicEntry>,
    text: HashMap<u64, TextEntry>,
    plots: HashMap<u64, PlotEntry>,
    /// Results of blocks that were made smaller to fit on the page.
    fitted: Option<Box<DisplayCache>>,
}

/// A copied engine starts with an empty cache: background jobs and tab
/// snapshots never paint, and copying would cost more than it saves.
impl Clone for DisplayCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Inputs of a math region's typesetting.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MathInputs {
    pub(crate) look: MathLook,
    pub(crate) statement: Statement,
    pub(crate) source: Option<String>,
    pub(crate) symbolic_result: Option<String>,
    pub(crate) matrix_result: Option<FormattedMatrix>,
    /// Numeric outcome chained behind a symbolic evaluation.
    pub(crate) chained_outcome: Option<EvalOutcome>,
}

#[derive(Debug)]
struct MathEntry {
    inputs: MathInputs,
    /// Every name the typesetter asked about, and whether it was a unit.
    units: Vec<(String, bool)>,
    layout: MathLayout,
}

#[derive(Debug)]
struct SymbolicEntry {
    statement: Statement,
    seeds: SymbolicSeeds,
    result: Result<String, String>,
}

#[derive(Debug)]
struct TextEntry {
    document: RichTextDocument,
    width: f32,
    results: BTreeMap<u64, String>,
    size: Size,
}

#[derive(Debug, Default)]
struct PlotEntry {
    traces: TraceCache,
    render: Option<PlotRenderEntry>,
}

#[derive(Debug)]
struct PlotRenderEntry {
    plot: PlotRegion,
    size: (f32, f32),
    bindings: Bindings,
    render: PlotRenderData,
}

impl DisplayCache {
    /// Forget regions for which `keep` is false.
    pub(crate) fn retain(&mut self, keep: impl Fn(u64) -> bool) {
        self.math.retain(|id, _| keep(*id));
        self.symbolic.retain(|id, _| keep(*id));
        self.text.retain(|id, _| keep(*id));
        self.plots.retain(|id, _| keep(*id));
        if let Some(fitted) = &mut self.fitted {
            fitted.retain(keep);
        }
    }

    /// Cache for blocks that are typeset a second time in a smaller size. The
    /// results for their full size stay here.
    pub(crate) fn fitted(&mut self) -> &mut Self {
        self.fitted.get_or_insert_default()
    }

    /// Typeset layout of a math region; `typeset` receives the unit predicate.
    pub(crate) fn math(
        &mut self,
        id: u64,
        inputs: MathInputs,
        is_unit: &dyn Fn(&str) -> bool,
        typeset: impl FnOnce(&MathInputs, &dyn Fn(&str) -> bool) -> MathLayout,
    ) -> MathLayout {
        if let Some(entry) = self.math.get(&id)
            && entry.inputs == inputs
            && entry
                .units
                .iter()
                .all(|(name, unit)| is_unit(name) == *unit)
        {
            return entry.layout.clone();
        }
        let asked: RefCell<Vec<(String, bool)>> = RefCell::default();
        let layout = typeset(&inputs, &|name| {
            let unit = is_unit(name);
            let mut asked = asked.borrow_mut();
            if !asked.iter().any(|(known, _)| known == name) {
                asked.push((name.to_string(), unit));
            }
            unit
        });
        let entry = MathEntry {
            inputs,
            units: asked.into_inner(),
            layout: layout.clone(),
        };
        self.math.insert(id, entry);
        layout
    }

    /// Result text of a symbolic evaluation.
    pub(crate) fn symbolic(
        &mut self,
        id: u64,
        statement: &Statement,
        seeds: &SymbolicSeeds,
    ) -> Result<String, String> {
        if let Some(entry) = self.symbolic.get(&id)
            && entry.statement == *statement
            && entry.seeds == *seeds
        {
            return entry.result.clone();
        }
        let result = resolve_statement(seeds, statement)
            .symbolic_text()
            .unwrap_or_else(|| Err("no symbolic evaluation".to_string()));
        let entry = SymbolicEntry {
            statement: statement.clone(),
            seeds: seeds.clone(),
            result: result.clone(),
        };
        self.symbolic.insert(id, entry);
        result
    }

    /// Laid-out content size of a rich text region.
    pub(crate) fn text_size(
        &mut self,
        id: u64,
        document: &RichTextDocument,
        width: f32,
        results: BTreeMap<u64, String>,
        measure: impl FnOnce(BTreeMap<u64, String>) -> Size,
    ) -> Size {
        if let Some(entry) = self.text.get(&id)
            && entry.width == width
            && entry.results == results
            && entry.document == *document
        {
            return entry.size;
        }
        let size = measure(results.clone());
        let entry = TextEntry {
            document: document.clone(),
            width,
            results,
            size,
        };
        self.text.insert(id, entry);
        size
    }

    /// Evaluated and laid-out plot region.
    pub(crate) fn plot(
        &mut self,
        id: u64,
        plot: &PlotRegion,
        env: &Environment,
        size: (f32, f32),
    ) -> PlotRenderData {
        let entry = self.plots.entry(id).or_default();
        let expressions = plot_region_expressions(plot);
        // The abscissa defaults to `x`, which a worksheet variable may define.
        let sources = expressions
            .iter()
            .map(String::as_str)
            .chain(std::iter::once("x"));
        let bindings = Bindings::of_sources(sources, env);
        if let (Some(cached), Some(bindings)) = (&entry.render, &bindings)
            && cached.size == size
            && cached.bindings == *bindings
            && cached.plot == *plot
        {
            return cached.render.clone();
        }
        // Random draws advance the environment; keep that from leaking into
        // the plots that follow.
        let isolated = bindings.is_none().then(|| env.clone());
        let env = isolated.as_ref().unwrap_or(env);
        let render =
            evaluate_plot_region_cached(plot, env, size.0, size.1, Some(&mut entry.traces));
        entry.render = bindings.map(|bindings| PlotRenderEntry {
            plot: plot.clone(),
            size,
            bindings,
            render: render.clone(),
        });
        render
    }
}
