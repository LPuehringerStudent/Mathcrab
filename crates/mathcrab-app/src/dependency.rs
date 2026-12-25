//! Toolkit-free static symbol and dependency extraction for worksheet regions.
//!
//! Reading order is the sole scope rule: each statement resolves references
//! against the most recent preceding binding, matching
//! `mathcrab_core::Environment::exec`. Function bodies capture that snapshot at
//! their definition region (excluding their own name, which resolves to an
//! implicit self-binding for bounded recursion). Forward references and
//! unknown names stay unresolved and are reported when the region evaluates.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use mathcrab_core::{
    Expr, NameLabel, Statement, function_doc, lookup_constant, lookup_unit_info,
    prime_derivative_bases,
};

/// Stable identifier for a worksheet region.
pub type RegionId = u64;

/// Defensive bound on the number of expression nodes visited for one region.
pub const MAX_EXPR_NODES: usize = 200_000;

/// Distinguishes variable bindings from callable names in symbol summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SymbolKind {
    /// A value reference or variable binding (`x`, `F := ...`).
    Variable,
    /// A function reference or function binding (`f(x) := ...`, `f(1)`).
    Function,
}

/// One symbol introduced by a statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolDef {
    /// Defined name.
    pub name: String,
    /// Variable or function binding kind.
    pub kind: SymbolKind,
    /// Parameter names in declaration order (empty for variables).
    pub params: Vec<String>,
}

/// One symbol reference found in a statement expression.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SymbolRef {
    /// Referenced name.
    pub name: String,
    /// Reference kind (identifier vs call target).
    pub kind: SymbolKind,
}

/// Symbol summary extracted from one statement.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatementSymbols {
    /// Bindings introduced by this statement (at most one for valid ASTs).
    pub defines: Vec<SymbolDef>,
    /// Every reference occurrence in deterministic source traversal order.
    pub references: Vec<SymbolRef>,
    /// Unique free references that resolve against outer bindings.
    ///
    /// For a function definition this excludes parameters and self references;
    /// for variable definitions and evaluations it is the unique reference
    /// set of the expression.
    pub free_references: Vec<SymbolRef>,
    /// External names captured by a function body, sorted and deduplicated.
    pub captured: Vec<SymbolRef>,
    /// Self references to the function's own name, sorted and deduplicated.
    pub self_references: Vec<SymbolRef>,
    /// Function parameter names (empty for non-function statements).
    pub params: Vec<String>,
    /// Duplicate parameter names detected in a malformed function AST.
    pub duplicate_params: Vec<String>,
    /// True when a function body references its own name.
    pub uses_self: bool,
    /// True when expression traversal hit [`MAX_EXPR_NODES`].
    pub truncated: bool,
}

/// One region of a graph: its statements and plot expressions.
pub(crate) type RegionInput<'a> = (RegionId, Cow<'a, [Statement]>, &'a [String]);

/// Static dependency graph over worksheet regions in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DependencyIndex {
    /// Regions in reading order (all regions, including text-only ones).
    pub order: Vec<RegionId>,
    /// Extracted symbol summaries keyed by region id (math regions only).
    pub statements: BTreeMap<RegionId, StatementSymbols>,
    /// Direct dependencies (region -> defining regions it references).
    pub dependencies: BTreeMap<RegionId, BTreeSet<RegionId>>,
    /// Reverse edges (defining region -> dependent regions).
    pub dependents: BTreeMap<RegionId, BTreeSet<RegionId>>,
    /// Final bindings after walking all regions in reading order.
    pub bindings: BTreeMap<String, RegionId>,
    /// Resolved reference name -> defining region per consuming region.
    pub resolved_bindings: BTreeMap<RegionId, BTreeMap<String, RegionId>>,
    /// Unresolved non-builtin references per region, sorted deterministically.
    pub unresolved: BTreeMap<RegionId, Vec<SymbolRef>>,
    /// Names redefined by a later reading-order region.
    pub redefinitions: BTreeMap<String, Vec<RegionId>>,
    /// Defensive cycle groups; reading-order graphs normally have none.
    pub cycles: Vec<Vec<RegionId>>,
}

/// Backwards-friendly alias for the dependency graph.
pub type DependencyGraph = DependencyIndex;

/// Extract definitions and references from a statement without recursion.
///
/// All [`Expr`] variants are traversed, including calls, vectors, matrices,
/// ranges and indexing. Function parameters and self references are separated
/// from captured free references so callers can distinguish lexical capture
/// from local or recursive use.
pub fn extract_statement_symbols(region: RegionId, statement: &Statement) -> StatementSymbols {
    let _ = region;
    let statement = statement.base();
    let mut symbols = StatementSymbols::default();
    if !statement.symbolically_cleared_names().is_empty() {
        // The values stay as they are.
        return symbols;
    }
    let cleared = statement.cleared_names();
    if !cleared.is_empty() {
        // What follows depends on it as on a definition.
        symbols.defines = cleared
            .into_iter()
            .map(|name| SymbolDef {
                name: name.to_string(),
                kind: SymbolKind::Variable,
                params: Vec::new(),
            })
            .collect();
        return symbols;
    }
    let body = match statement {
        Statement::Define { name, expr } | Statement::GlobalDefine { name, expr } => {
            symbols.defines.push(SymbolDef {
                name: name.clone(),
                kind: SymbolKind::Variable,
                params: Vec::new(),
            });
            Some(expr)
        }
        Statement::DefineFunction {
            name,
            params,
            body: expr,
        } => {
            symbols.defines.push(SymbolDef {
                name: name.clone(),
                kind: SymbolKind::Function,
                params: params.clone(),
            });
            symbols.params = params.clone();
            let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
            for param in params {
                *counts.entry(param.as_str()).or_insert(0) += 1;
            }
            for (name, count) in counts {
                if count > 1 {
                    symbols.duplicate_params.push(name.to_string());
                }
            }
            Some(expr)
        }
        Statement::DefineElements { target, expr } => {
            symbols
                .defines
                .extend(target.element_target().map(|(name, _)| SymbolDef {
                    name: name.to_string(),
                    kind: SymbolKind::Variable,
                    params: Vec::new(),
                }));
            // The indices, and the array as it was before.
            symbols.references = collect_references(target, &mut symbols.truncated);
            Some(expr)
        }
        Statement::DefineDestructure { target, expr }
        | Statement::GlobalDefineDestructure { target, expr } => {
            if let Some(entries) = target.destructure_entries() {
                for entry in entries {
                    let name = match entry {
                        Expr::Ident(name) => Some(name.as_str()),
                        Expr::Index { target, .. } => match target.as_ref() {
                            Expr::Ident(name) => Some(name.as_str()),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(name) = name
                        && !symbols.defines.iter().any(|define| define.name == name)
                    {
                        symbols.defines.push(SymbolDef {
                            name: name.to_string(),
                            kind: SymbolKind::Variable,
                            params: Vec::new(),
                        });
                    }
                    // Indexed targets read the array as it was before and
                    // evaluate their index expressions.
                    if matches!(entry, Expr::Index { .. }) {
                        symbols
                            .references
                            .extend(collect_references(entry, &mut symbols.truncated));
                    }
                }
            }
            Some(expr)
        }
        other => Some(other.expr()),
    };

    if let Some(expr) = body {
        let references = collect_references(expr, &mut symbols.truncated);
        symbols.references.extend(references);
    }

    let defines_function = matches!(statement, Statement::DefineFunction { .. });
    let own_name = match statement {
        Statement::DefineFunction { name, .. } => Some(name.as_str()),
        _ => None,
    };
    let own_name = own_name.map(NameLabel::base);
    let params: BTreeSet<&str> = symbols
        .params
        .iter()
        .map(|param| NameLabel::base(param))
        .collect();

    let mut free: BTreeSet<SymbolRef> = BTreeSet::new();
    let mut captured: BTreeSet<SymbolRef> = BTreeSet::new();
    let mut self_refs: BTreeSet<SymbolRef> = BTreeSet::new();
    for reference in &symbols.references {
        let (name, label) = NameLabel::split(&reference.name);
        // `m` labelled as a unit is not the parameter `m`.
        if defines_function && label.is_none_or(NameLabel::names_definition) {
            if params.contains(name) {
                continue;
            }
            if own_name == Some(name) {
                self_refs.insert(reference.clone());
                continue;
            }
        }
        if defines_function {
            captured.insert(reference.clone());
        }
        free.insert(reference.clone());
    }
    symbols.free_references = free.into_iter().collect();
    symbols.captured = captured.into_iter().collect();
    symbols.self_references = self_refs.into_iter().collect();
    symbols.uses_self = !symbols.self_references.is_empty();
    symbols
}

fn collect_references(expr: &Expr, truncated: &mut bool) -> Vec<SymbolRef> {
    let mut references = Vec::new();
    let mut stack: Vec<&Expr> = vec![expr];
    let mut visited = 0usize;
    while let Some(current) = stack.pop() {
        visited += 1;
        if visited > MAX_EXPR_NODES {
            *truncated = true;
            break;
        }
        match current {
            Expr::Number(_) | Expr::Bool(_) | Expr::String(_) | Expr::AffineQuantity { .. } => {}
            Expr::Ident(name) => references.push(SymbolRef {
                name: name.clone(),
                kind: SymbolKind::Variable,
            }),
            Expr::Neg(inner) | Expr::Not(inner) => stack.push(inner),
            Expr::Call { name, args } => {
                references.push(SymbolRef {
                    name: name.clone(),
                    kind: SymbolKind::Function,
                });
                for arg in args.iter().rev() {
                    stack.push(arg);
                }
            }
            Expr::Binary { lhs, rhs, .. }
            | Expr::Compare { lhs, rhs, .. }
            | Expr::Logical { lhs, rhs, .. } => {
                stack.push(rhs);
                stack.push(lhs);
            }
            Expr::Vector(elements) => {
                for element in elements.iter().rev() {
                    stack.push(element);
                }
            }
            Expr::Matrix { data, .. } => {
                for element in data.iter().rev() {
                    stack.push(element);
                }
            }
            Expr::Range { start, next, end } => {
                stack.push(end);
                if let Some(next) = next {
                    stack.push(next);
                }
                stack.push(start);
            }
            Expr::Index { target, indices } => {
                for index in indices.iter().rev() {
                    stack.push(index);
                }
                stack.push(target);
            }
            Expr::Derivative { var, order, body }
            | Expr::PartialDerivative { var, order, body } => {
                references.push(SymbolRef {
                    name: var.clone(),
                    kind: SymbolKind::Variable,
                });
                if let Some(ord) = order {
                    stack.push(ord);
                }
                stack.push(body);
            }
            Expr::Integral {
                lower, upper, body, ..
            } => {
                stack.push(body);
                stack.push(upper);
                stack.push(lower);
            }
            Expr::Summation { bounds, body, .. } | Expr::Product { bounds, body, .. } => {
                stack.push(body);
                match bounds {
                    mathcrab_core::IterationBounds::Bounds { lower, upper } => {
                        stack.push(upper);
                        stack.push(lower);
                    }
                    mathcrab_core::IterationBounds::Range(range) => {
                        stack.push(range);
                    }
                }
            }
            Expr::Gradient { vars, body } => {
                for var in vars {
                    references.push(SymbolRef {
                        name: var.clone(),
                        kind: SymbolKind::Variable,
                    });
                }
                stack.push(body);
            }
            Expr::Limit { target, body, .. } => {
                stack.push(body);
                stack.push(target);
            }
            Expr::Program(_) => {}
        }
    }
    references
}

/// Every name that occurs in `expressions`.
pub(crate) fn expression_names(expressions: &[Expr]) -> BTreeSet<String> {
    let mut truncated = false;
    expressions
        .iter()
        .flat_map(|expr| collect_references(expr, &mut truncated))
        .map(|reference| reference.name)
        .collect()
}

/// Merge symbol summaries from multiple statements attached to one region.
fn merge_statement_symbols(region: RegionId, statements: &[Statement]) -> StatementSymbols {
    let mut merged = StatementSymbols::default();
    let mut free: BTreeSet<SymbolRef> = BTreeSet::new();
    let mut captured: BTreeSet<SymbolRef> = BTreeSet::new();
    let mut self_refs: BTreeSet<SymbolRef> = BTreeSet::new();
    for statement in statements {
        let symbols = extract_statement_symbols(region, statement);
        merged.defines.extend(symbols.defines);
        merged.references.extend(symbols.references);
        if merged.params.is_empty() {
            merged.params = symbols.params;
        }
        merged.duplicate_params.extend(symbols.duplicate_params);
        merged.truncated |= symbols.truncated;
        merged.uses_self |= symbols.uses_self;
        free.extend(symbols.free_references);
        captured.extend(symbols.captured);
        self_refs.extend(symbols.self_references);
    }
    merged.free_references = free.into_iter().collect();
    merged.captured = captured.into_iter().collect();
    merged.self_references = self_refs.into_iter().collect();
    merged
}

/// True for names treated as constants or units when unbound.
pub fn is_builtin_constant_or_unit(name: &str) -> bool {
    matches!(
        name,
        "pi" | "π"
            | "e"
            | "i"
            | "j"
            | "γ"
            | "Catalan"
            | "NaN"
            | "undefined"
            | "∞"
            | "infinity"
            | "ORIGIN"
            | "TOL"
            | "CTOL"
            | "ℤ"
            | "ℝ"
            | "ℚ"
            | "ℂ"
    ) || lookup_constant(name).is_some()
        || lookup_unit_info(name).is_some()
}

/// True for builtin callable names when not shadowed by a user binding.
pub fn is_builtin_function(name: &str) -> bool {
    if function_doc(name).is_some() {
        return true;
    }
    let lowered = name.to_ascii_lowercase();
    matches!(
        lowered.as_str(),
        "if" | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "deriv"
            | "pderiv"
            | "derivative"
            | "integral"
            | "integrate"
            | "romberg"
            | "limit"
            | "limitleft"
            | "limitright"
            | "gradient"
            | "grad"
            | "asinh"
            | "acosh"
            | "atanh"
            | "exp"
            | "ln"
            | "log"
            | "log10"
            | "log2"
            | "sqrt"
            | "cbrt"
            | "abs"
            | "re"
            | "im"
            | "conj"
            | "conjugate"
            | "arg"
            | "polar"
            | "to_unit"
            | "ceil"
            | "floor"
            | "round"
            | "trunc"
            | "sign"
            | "signum"
            | "atan2"
            | "mod"
            | "min"
            | "max"
            | "rows"
            | "cols"
            | "length"
            | "transpose"
            | "dot"
            | "cross"
            | "values"
            | "sum"
            | "product"
            | "root"
            | "polyroots"
            | "polyroots_0"
            | "polyroots_1"
            | "polyroots_2"
            | "rkfixed"
            | "rkadapt"
            | "adams"
            | "radau"
            | "stiffb"
            | "sbval"
            | "odesolve"
            | "pdesolve"
            | "bulstoer"
            | "bdf"
            | "adamsbdf"
            | "stiffr"
            | "statespace"
            | "bvalfit"
            | "jacob"
            | "multigrid"
            | "relax"
            | "numol"
    )
}

/// `v[i] := …` needs no earlier `v`.
fn starts_an_array(statements: &[Statement], name: &str) -> bool {
    statements.iter().any(|statement| match statement.base() {
        Statement::DefineElements { .. } => statement.defined_name() == Some(name),
        Statement::DefineDestructure { target, .. }
        | Statement::GlobalDefineDestructure { target, .. } => {
            target.destructure_entries().is_some_and(|entries| {
                entries.iter().any(|entry| {
                    matches!(
                        entry,
                        Expr::Index { target, .. }
                            if matches!(target.as_ref(), Expr::Ident(base) if base == name)
                    )
                })
            })
        }
        _ => false,
    })
}

fn is_resolved_builtin(reference: &SymbolRef) -> bool {
    let name = match NameLabel::split(&reference.name) {
        // Only the worksheet can define what is labelled as a variable.
        (name, Some(NameLabel::Variable)) => {
            return matches!(name, "ORIGIN" | "TOL" | "CTOL");
        }
        (name, _) => name,
    };
    match reference.kind {
        SymbolKind::Variable => is_builtin_constant_or_unit(name),
        SymbolKind::Function => {
            is_builtin_function(name)
                || is_builtin_constant_or_unit(name)
                || prime_derivative_bases(name).any(|(base, _)| is_builtin_function(base))
        }
    }
}

/// Extract dependency symbols from plot trace and axis expression sources.
///
/// Plot expressions are parsed with `mathcrab-parser`; parse-invalid
/// expressions contribute no dependency edges so they still render an inline
/// error without breaking the worksheet graph. Plot-local sampling variables
/// (`x`, `t`, `theta`, `θ`) are treated as bound parameters so they do not
/// resolve to unrelated worksheet definitions.
pub fn extract_plot_symbols(region: RegionId, expressions: &[String]) -> StatementSymbols {
    let _ = region;
    let mut references = Vec::new();
    let mut free: BTreeSet<SymbolRef> = BTreeSet::new();
    let mut truncated = false;
    for source in expressions {
        if source.trim().is_empty() || truncated {
            continue;
        }
        let Ok(statement) = mathcrab_parser::parse_statement(source) else {
            continue;
        };
        let collected = collect_references(statement.expr(), &mut truncated);
        for reference in collected {
            if matches!(reference.name.as_str(), "x" | "t" | "theta" | "θ") {
                continue;
            }
            free.insert(reference.clone());
            references.push(reference);
        }
    }
    StatementSymbols {
        references,
        free_references: free.into_iter().collect(),
        truncated,
        ..StatementSymbols::default()
    }
}

impl DependencyIndex {
    /// Build the static dependency index from regions in reading order.
    ///
    /// Each item is `(region_id, statement)`. Inline embedded math from rich
    /// text regions participates using its stable embedded id at its exact
    /// paragraph/inline position (see
    /// [`crate::recalc::RegionSpec::embedded_math`]). Use `None` for text or
    /// empty math regions; those still appear in [`Self::order`] so callers
    /// can keep deterministic plans and reading-order positions.
    pub fn build(regions: &[(RegionId, Option<Statement>)]) -> Self {
        let inputs: Vec<RegionInput<'_>> = regions
            .iter()
            .map(|(id, statement)| (*id, Cow::Borrowed(statement.as_slice()), &[][..]))
            .collect();
        Self::build_combined(&inputs)
    }

    /// Build the dependency index when one region (such as an input table)
    /// contributes multiple synthetic definition statements.
    pub fn build_multi(regions: &[(RegionId, Vec<Statement>)]) -> Self {
        let inputs: Vec<RegionInput<'_>> = regions
            .iter()
            .map(|(id, statements)| (*id, Cow::Borrowed(&statements[..]), &[][..]))
            .collect();
        Self::build_combined(&inputs)
    }

    /// Build the static dependency index including plot region expressions.
    ///
    /// Each item is `(region_id, statement, plot_expressions)`. Math regions
    /// supply a statement; plot regions supply trace/axis expression sources
    /// used only for dependency edges, so editing an upstream definition marks
    /// dependent plots dirty alongside math regions.
    pub fn build_with_plots(regions: &[(RegionId, Option<Statement>, Vec<String>)]) -> Self {
        let inputs: Vec<RegionInput<'_>> = regions
            .iter()
            .map(|(id, statement, plot_expressions)| {
                (
                    *id,
                    Cow::Borrowed(statement.as_slice()),
                    &plot_expressions[..],
                )
            })
            .collect();
        Self::build_combined(&inputs)
    }

    /// Build the dependency index from zero or more synthetic statements per
    /// region plus optional plot trace/axis expressions.
    pub(crate) fn build_combined(regions: &[RegionInput<'_>]) -> Self {
        let mut index = Self::default();
        let mut current: BTreeMap<String, RegionId> = BTreeMap::new();
        // The same definitions by name and label.
        let mut labelled: BTreeMap<String, RegionId> = BTreeMap::new();

        for (region_id, statements, plot_expressions) in regions {
            if index.dependencies.contains_key(region_id) {
                continue;
            }
            index.order.push(*region_id);
            index.dependencies.entry(*region_id).or_default();
            index.dependents.entry(*region_id).or_default();
            let symbols = if !statements.is_empty() {
                merge_statement_symbols(*region_id, statements)
            } else if !plot_expressions.is_empty() {
                extract_plot_symbols(*region_id, plot_expressions)
            } else {
                continue;
            };
            let mut resolved_for_region: BTreeMap<String, RegionId> = BTreeMap::new();
            let mut unresolved_for_region: BTreeSet<SymbolRef> = BTreeSet::new();

            for reference in &symbols.free_references {
                // An undefined `f′` is the derivative of `f`.
                let name = match NameLabel::split(&reference.name) {
                    (base, Some(NameLabel::Function)) => base,
                    _ => reference.name.as_str(),
                };
                let defining_region = current
                    .get(&reference.name)
                    .or_else(|| labelled.get(&reference.name))
                    .or_else(|| current.get(name))
                    .or_else(|| {
                        prime_derivative_bases(name).find_map(|(base, _)| current.get(base))
                    });
                if let Some(defining_region) = defining_region.copied() {
                    resolved_for_region.insert(reference.name.clone(), defining_region);
                    if defining_region != *region_id {
                        index
                            .dependencies
                            .entry(*region_id)
                            .or_default()
                            .insert(defining_region);
                        index
                            .dependents
                            .entry(defining_region)
                            .or_default()
                            .insert(*region_id);
                    }
                } else if !is_resolved_builtin(reference)
                    && !starts_an_array(statements, &reference.name)
                {
                    unresolved_for_region.insert(reference.clone());
                }
            }

            for definition in &symbols.defines {
                if current.contains_key(&definition.name) {
                    index
                        .redefinitions
                        .entry(definition.name.clone())
                        .or_default()
                        .push(*region_id);
                }
                // The engine finds a definition by its name alone and, unless
                // it has another label, as a variable or function.
                let (base, label) = NameLabel::split(&definition.name);
                current.insert(base.to_string(), *region_id);
                let label = label.unwrap_or(match definition.kind {
                    SymbolKind::Variable => NameLabel::Variable,
                    SymbolKind::Function => NameLabel::Function,
                });
                labelled.insert(label.apply(base), *region_id);
            }
            if !resolved_for_region.is_empty() {
                index
                    .resolved_bindings
                    .insert(*region_id, resolved_for_region);
            }
            if !unresolved_for_region.is_empty() {
                index
                    .unresolved
                    .insert(*region_id, unresolved_for_region.into_iter().collect());
            }
            index.statements.insert(*region_id, symbols);
        }
        index.bindings = current;
        index.cycles = detect_cycles(&index.order, &index.dependencies);
        index
    }

    /// Build a defensive graph from externally supplied edges.
    ///
    /// This is mainly useful for validating malformed loaded/external graphs
    /// and ensuring cycle detection never loops. Edges point from a region to
    /// its defining dependencies; self edges are ignored because bounded
    /// self-recursion is handled by the evaluator.
    pub fn from_edges(
        order: impl IntoIterator<Item = RegionId>,
        dependencies: BTreeMap<RegionId, BTreeSet<RegionId>>,
    ) -> Self {
        let mut index = Self::default();
        for id in order {
            if index.order.contains(&id) {
                continue;
            }
            index.order.push(id);
            index.dependencies.entry(id).or_default();
            index.dependents.entry(id).or_default();
        }
        for (region_id, deps) in dependencies {
            if !index.order.contains(&region_id) {
                index.order.push(region_id);
                index.dependencies.entry(region_id).or_default();
                index.dependents.entry(region_id).or_default();
            }
            for dep in deps {
                if dep == region_id {
                    continue;
                }
                if !index.order.contains(&dep) {
                    index.order.push(dep);
                    index.dependencies.entry(dep).or_default();
                    index.dependents.entry(dep).or_default();
                }
                index.dependencies.entry(region_id).or_default().insert(dep);
                index.dependents.entry(dep).or_default().insert(region_id);
            }
        }
        index.cycles = detect_cycles(&index.order, &index.dependencies);
        index
    }

    /// Deterministic topological evaluation plan in reading order.
    ///
    /// Regions with no ordering constraints retain reading-order tie breaking.
    /// If a defensive cycle exists, remaining regions are appended in reading
    /// order so callers still receive a finite plan and can report the cycle.
    pub fn plan(&self) -> Vec<RegionId> {
        let mut indegree: BTreeMap<RegionId, usize> = BTreeMap::new();
        let position: BTreeMap<RegionId, usize> = self
            .order
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, index))
            .collect();
        for id in &self.order {
            let count = self
                .dependencies
                .get(id)
                .map_or(0, |deps| deps.iter().filter(|dep| *dep != id).count());
            indegree.insert(*id, count);
        }
        let mut ready: BTreeSet<(usize, RegionId)> = BTreeSet::new();
        for id in &self.order {
            if indegree.get(id).copied().unwrap_or(0) == 0 {
                ready.insert((position.get(id).copied().unwrap_or(0), *id));
            }
        }
        let mut plan = Vec::with_capacity(self.order.len());
        let mut emitted: BTreeSet<RegionId> = BTreeSet::new();
        while let Some((_, id)) = ready.pop_first() {
            if !emitted.insert(id) {
                continue;
            }
            plan.push(id);
            if let Some(dependents) = self.dependents.get(&id) {
                for dependent in dependents {
                    if let Some(count) = indegree.get_mut(dependent) {
                        *count = count.saturating_sub(1);
                        if *count == 0 {
                            ready.insert((
                                position.get(dependent).copied().unwrap_or(0),
                                *dependent,
                            ));
                        }
                    }
                }
            }
        }
        for id in &self.order {
            if emitted.insert(*id) {
                plan.push(*id);
            }
        }
        plan
    }

    /// All transitive dependents of `roots`, including roots that exist in the
    /// graph when `include_roots` is true.
    pub fn transitive_dependents(
        &self,
        roots: impl IntoIterator<Item = RegionId>,
        include_roots: bool,
    ) -> BTreeSet<RegionId> {
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::new();
        let known: BTreeSet<RegionId> = self.order.iter().copied().collect();
        for root in roots {
            if include_roots && known.contains(&root) {
                visited.insert(root);
            }
            queue.push_back(root);
        }
        while let Some(current) = queue.pop_front() {
            let Some(dependents) = self.dependents.get(&current) else {
                continue;
            };
            for dependent in dependents {
                if visited.insert(*dependent) {
                    queue.push_back(*dependent);
                }
            }
        }
        visited
    }

    /// True when defensive cycle detection found at least one cycle.
    pub fn has_cycles(&self) -> bool {
        !self.cycles.is_empty()
    }
}

fn detect_cycles(
    order: &[RegionId],
    dependencies: &BTreeMap<RegionId, BTreeSet<RegionId>>,
) -> Vec<Vec<RegionId>> {
    // Kahn's algorithm identifies every node participating in or downstream of
    // a cycle without recursion. Remaining weakly connected components are
    // reported deterministically as cyclic groups.
    let mut indegree: BTreeMap<RegionId, usize> = BTreeMap::new();
    let mut dependents: BTreeMap<RegionId, BTreeSet<RegionId>> = BTreeMap::new();
    for id in order {
        indegree.insert(*id, 0);
        dependents.entry(*id).or_default();
    }
    for (region_id, deps) in dependencies {
        for dep in deps {
            if dep == region_id {
                continue;
            }
            if indegree.contains_key(region_id) && indegree.contains_key(dep) {
                *indegree.entry(*region_id).or_insert(0) += 1;
                dependents.entry(*dep).or_default().insert(*region_id);
            }
        }
    }
    let mut queue: VecDeque<RegionId> = order
        .iter()
        .copied()
        .filter(|id| indegree.get(id).copied().unwrap_or(0) == 0)
        .collect();
    while let Some(id) = queue.pop_front() {
        if let Some(children) = dependents.get(&id) {
            for child in children {
                if let Some(count) = indegree.get_mut(child) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        queue.push_back(*child);
                    }
                }
            }
        }
    }
    let remaining: BTreeSet<RegionId> = order
        .iter()
        .copied()
        .filter(|id| indegree.get(id).copied().unwrap_or(0) > 0)
        .collect();
    let mut seen = BTreeSet::new();
    let mut cycles = Vec::new();
    for start in order.iter().copied() {
        if !remaining.contains(&start) || !seen.insert(start) {
            continue;
        }
        let mut component = BTreeSet::new();
        let mut stack = vec![start];
        while let Some(current) = stack.pop() {
            component.insert(current);
            if let Some(deps) = dependencies.get(&current) {
                for dep in deps {
                    if dep != &current && remaining.contains(dep) && seen.insert(*dep) {
                        stack.push(*dep);
                    }
                }
            }
            if let Some(children) = dependents.get(&current) {
                for child in children {
                    if remaining.contains(child) && seen.insert(*child) {
                        stack.push(*child);
                    }
                }
            }
        }
        cycles.push(component.into_iter().collect());
    }
    cycles
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_names(symbols: &StatementSymbols) -> Vec<String> {
        symbols
            .free_references
            .iter()
            .map(|reference| reference.name.clone())
            .collect()
    }

    #[test]
    fn extracts_all_expression_variants_and_function_captures() {
        let statement = Statement::DefineFunction {
            name: "f".into(),
            params: vec!["x".into()],
            body: Expr::Binary {
                op: mathcrab_core::BinOp::Add,
                lhs: Box::new(Expr::Call {
                    name: "sin".into(),
                    args: vec![Expr::Ident("x".into())],
                }),
                rhs: Box::new(Expr::Index {
                    target: Box::new(Expr::Vector(vec![
                        Expr::Ident("a".into()),
                        Expr::Range {
                            start: Box::new(Expr::Number(1.0)),
                            next: None,
                            end: Box::new(Expr::Call {
                                name: "f".into(),
                                args: vec![Expr::Ident("x".into())],
                            }),
                        },
                    ])),
                    indices: vec![Expr::Ident("i".into())],
                }),
            },
        };
        let symbols = extract_statement_symbols(7, &statement);
        assert_eq!(symbols.defines.len(), 1);
        assert_eq!(symbols.defines[0].name, "f");
        assert_eq!(symbols.params, vec!["x".to_string()]);
        assert!(symbols.uses_self);
        assert_eq!(
            symbols
                .self_references
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>(),
            vec!["f"]
        );
        let captured_names: Vec<&str> = symbols.captured.iter().map(|r| r.name.as_str()).collect();
        assert!(captured_names.contains(&"sin"));
        assert!(captured_names.contains(&"a"));
        assert!(captured_names.contains(&"i"));
        assert!(!captured_names.contains(&"x"));
        assert_eq!(
            reference_names(&symbols),
            vec!["a", "i", "sin"],
            "free references exclude params and self references"
        );
        assert!(!symbols.truncated);
    }

    #[test]
    fn extracts_matrix_evaluate_and_duplicate_params() {
        let matrix = Expr::Matrix {
            rows: 1,
            cols: 2,
            data: vec![Expr::Ident("m1".into()), Expr::Ident("m2".into())],
        };
        let symbols = extract_statement_symbols(1, &Statement::Evaluate(matrix));
        assert_eq!(reference_names(&symbols), vec!["m1", "m2"]);

        let malformed = Statement::DefineFunction {
            name: "bad".into(),
            params: vec!["x".into(), "x".into()],
            body: Expr::Ident("x".into()),
        };
        let symbols = extract_statement_symbols(2, &malformed);
        assert_eq!(symbols.duplicate_params, vec!["x".to_string()]);
        assert!(symbols.free_references.is_empty());
    }
}
