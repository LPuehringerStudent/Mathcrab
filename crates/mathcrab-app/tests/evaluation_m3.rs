//! M3 evaluation-loop tests: dependency extraction, incremental equivalence,
//! stale transitions, generation cancellation, move/delete/reorder semantics
//! and a large synthetic worksheet smoke.

use std::collections::{BTreeMap, BTreeSet};

use mathcrab_app::dependency::{DependencyIndex, SymbolKind, extract_statement_symbols};
use mathcrab_app::domain::{
    EvalOutcome, RegionDisplayKind, evaluate_worksheet_with_evaluations, region_specs,
};
use mathcrab_app::editor::Selection;
use mathcrab_app::recalc::{
    IncrementalEngine, RegionSpec, RegionState, full_recompute, run_eval_job, spawn_eval_job,
};
use mathcrab_app::scheduler::{
    DEFAULT_DEBOUNCE_MS, DebouncedScheduler, MAX_PENDING_REGIONS, MAX_QUEUED_JOBS,
};
use mathcrab_app::session::EditorSession;
use mathcrab_core::{FormatOptions, Statement};
use mathcrab_document::{Position, RegionKind, Worksheet};
use mathcrab_parser::parse_statement;

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|error| panic!("parse `{source}`: {error}"))
}

fn valid_spec(id: u64, source: &str) -> RegionSpec {
    RegionSpec::math(id, source, parse(source))
}

fn value_text(evaluation: &mathcrab_app::recalc::RegionEvaluation) -> String {
    evaluation.outcome_signature(&FormatOptions::default())
}

#[test]
fn dependency_index_resolves_reading_order_redefinitions_and_captures() {
    let regions = vec![
        (0, Some(parse("a := 2"))),
        (1, Some(parse("g(x) := a * x + q"))),
        (2, Some(parse("a := 10"))),
        (3, Some(parse("g(3) + a"))),
        (4, None),
        (5, Some(parse("sqrt(9 m^2) + pi"))),
    ];
    let index = DependencyIndex::build(&regions);
    assert_eq!(index.order, vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(index.plan(), vec![0, 1, 2, 3, 4, 5]);
    assert!(!index.has_cycles());

    assert_eq!(index.bindings.get("a"), Some(&2));
    assert_eq!(index.bindings.get("g"), Some(&1));
    assert_eq!(index.redefinitions.get("a"), Some(&vec![2]));

    // Function body captures `a` from region 0 at definition time, not the
    // later redefinition at region 2.
    assert_eq!(
        index.resolved_bindings.get(&1).and_then(|map| map.get("a")),
        Some(&0)
    );
    assert_eq!(
        index.dependencies.get(&1),
        Some(&BTreeSet::from([0])),
        "g depends only on captured a"
    );
    assert!(index.dependents.get(&0).is_some_and(|set| set.contains(&1)));
    assert!(
        index
            .unresolved
            .get(&1)
            .is_some_and(|refs| refs.iter().any(|item| item.name == "q"))
    );

    // Region 3 uses the redefined `a` and the function `g`.
    assert_eq!(
        index.resolved_bindings.get(&3),
        Some(&BTreeMap::from([
            ("a".to_string(), 2),
            ("g".to_string(), 1)
        ]))
    );
    assert_eq!(index.dependencies.get(&3), Some(&BTreeSet::from([1, 2])));
    assert!(index.dependents.get(&2).is_some_and(|set| set.contains(&3)));

    // Builtins, constants and units are not unresolved dependencies.
    assert!(!index.unresolved.contains_key(&5));
    assert!(index.dependencies.get(&5).is_none_or(BTreeSet::is_empty));

    let transitive = index.transitive_dependents([0], true);
    assert_eq!(transitive, BTreeSet::from([0, 1, 3]));
}

#[test]
fn extraction_handles_all_expression_variants_and_self_references() {
    let source = "f(x) := if(x <= 1, 1, x * f(x - 1)) + v[i] + sum([a, b])";
    let statement = parse(source);
    let symbols = extract_statement_symbols(9, &statement);
    assert_eq!(symbols.defines.len(), 1);
    assert_eq!(symbols.defines[0].name, "f");
    assert_eq!(symbols.defines[0].kind, SymbolKind::Function);
    assert_eq!(symbols.params, vec!["x".to_string()]);
    assert!(symbols.uses_self);
    assert_eq!(symbols.self_references.len(), 1);
    assert_eq!(symbols.self_references[0].name, "f");
    let free: Vec<&str> = symbols
        .free_references
        .iter()
        .map(|reference| reference.name.as_str())
        .collect();
    assert_eq!(free, vec!["a", "b", "i", "if", "sum", "v"]);
    assert!(!free.contains(&"x"), "parameters are local");
    assert!(!symbols.truncated);
}

#[test]
fn defensive_cycle_detector_reports_cycles_without_looping() {
    let dependencies = BTreeMap::from([
        (0, BTreeSet::from([1])),
        (1, BTreeSet::from([0])),
        (2, BTreeSet::new()),
    ]);
    let index = DependencyIndex::from_edges([0, 1, 2], dependencies);
    assert!(index.has_cycles());
    assert_eq!(index.cycles.len(), 1);
    assert_eq!(index.cycles[0], vec![0, 1]);
    let plan = index.plan();
    assert_eq!(plan.len(), 3);
    assert_eq!(
        plan.iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([0, 1, 2])
    );
}

#[test]
fn incremental_recomputes_exactly_dependents_and_preserves_unrelated_caches() {
    let specs = vec![
        valid_spec(0, "x := 2"),
        valid_spec(1, "y := x + 1"),
        valid_spec(2, "y * 2"),
        valid_spec(3, "7 + 1"),
        RegionSpec::text(4, "notes"),
    ];
    let mut engine = IncrementalEngine::new();
    let first = engine.sync(&specs);
    assert_eq!(first.dirty, vec![0, 1, 2, 3]);
    assert_eq!(first.evaluated, vec![0, 1, 2, 3]);
    for id in 0..4 {
        assert_eq!(engine.evaluation_count(id), 1);
        assert_eq!(engine.state(id), Some(RegionState::Ok));
    }
    assert_eq!(engine.evaluation_count(4), 0);
    assert_eq!(engine.state(4), Some(RegionState::Empty));
    assert_eq!(
        engine.raw_result(2).cloned(),
        Some(Ok(mathcrab_core::Value::Number(
            mathcrab_core::Number::Real(6.0)
        )))
    );
    assert_eq!(
        engine.raw_result(3).cloned().map(|result| result.unwrap()),
        Some(mathcrab_core::Value::Number(mathcrab_core::Number::Real(
            8.0
        )))
    );

    // Editing x affects x -> y -> y*2, not the independent `7 + 1` or text.
    let mut edited = specs.clone();
    edited[0] = valid_spec(0, "x := 5");
    let report = engine.sync(&edited);
    assert_eq!(report.dirty, vec![0, 1, 2]);
    assert_eq!(report.evaluated, vec![0, 1, 2]);
    assert_eq!(report.stale, Vec::<u64>::new());
    assert!(!report.removed.contains(&3));
    assert_eq!(engine.evaluation_count(0), 2);
    assert_eq!(engine.evaluation_count(1), 2);
    assert_eq!(engine.evaluation_count(2), 2);
    assert_eq!(engine.evaluation_count(3), 1, "unrelated cache preserved");
    assert_eq!(engine.evaluation_count(4), 0);
    let result_two = engine.evaluation(2).unwrap();
    assert_eq!(
        result_two.outcome_signature(&FormatOptions::default()),
        "ok|false|false|value:12"
    );

    // Compare against full recompute on every update so far.
    let full = full_recompute(&edited);
    let incremental = engine.evaluations_snapshot();
    for (id, evaluation) in &incremental {
        assert_eq!(
            evaluation.outcome_signature(&FormatOptions::default()),
            full[id].outcome_signature(&FormatOptions::default()),
            "region {id}"
        );
    }

    // Editing an unrelated expression evaluates only that expression.
    let mut edited_again = edited.clone();
    edited_again[3] = valid_spec(3, "7 + 2");
    let report = engine.sync(&edited_again);
    assert_eq!(report.evaluated, vec![3]);
    assert_eq!(engine.evaluation_count(3), 2);
    assert_eq!(engine.evaluation_count(2), 2);
}

#[test]
fn stale_markers_pending_jobs_and_parse_recovery_match_full_recompute() {
    let specs = vec![
        valid_spec(0, "x := 2"),
        valid_spec(1, "x + 1"),
        valid_spec(2, "10 * 3"),
    ];
    let mut engine = IncrementalEngine::new();
    engine.sync(&specs);
    assert_eq!(engine.evaluation_count(2), 1);

    // Staging an edit marks the region and its dependent stale while pending.
    let mut edited = specs.clone();
    edited[0] = valid_spec(0, "x := 5");
    let report = engine.prepare_snapshot(&edited);
    assert_eq!(report.dirty, vec![0, 1]);
    assert_eq!(engine.state(0), Some(RegionState::Stale));
    assert_eq!(engine.state(1), Some(RegionState::Stale));
    assert_eq!(engine.state(2), Some(RegionState::Ok));
    assert!(engine.has_pending());
    assert_eq!(engine.evaluation_count(0), 1, "not evaluated during stage");

    // Staged stale state renders as a stale outcome in the domain view.
    let mut worksheet = Worksheet::new("stale");
    let id0 = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(parse("x := 2")),
    );
    let id1 = worksheet.add(
        Position { x: 72.0, y: 110.0 },
        RegionKind::Math(parse("x + 1")),
    );
    assert_eq!((id0, id1), (0, 1));
    let editor = EditorSession::from_worksheet(&worksheet);
    let staged = evaluate_worksheet_with_evaluations(
        &worksheet,
        Some(&editor),
        &engine.evaluations_snapshot(),
    );
    assert_eq!(staged[0].eval_state(), RegionState::Stale);
    assert!(staged[0].accessible_label().contains("(stale)"));
    assert!(staged[1].accessible_label().contains("stale: 3"));

    // Publishing pending results marks stale -> fresh.
    assert_eq!(engine.evaluate_pending(), vec![0, 1]);
    assert!(!engine.has_pending());
    assert_eq!(engine.state(0), Some(RegionState::Ok));
    assert_eq!(engine.state(1), Some(RegionState::Ok));
    assert_eq!(engine.evaluation_count(2), 1);
    assert_eq!(
        engine
            .evaluation(1)
            .unwrap()
            .outcome_signature(&FormatOptions::default()),
        "ok|false|false|value:6"
    );

    // Parse-invalid source keeps the last valid AST, marks self + dependents
    // stale, and does not re-evaluate the unchanged dependent cache.
    let mut invalid = edited.clone();
    invalid[0] = RegionSpec::invalid_math(0, "x :=", Some(parse("x := 5")));
    let report = engine.sync(&invalid);
    assert_eq!(report.stale, vec![0, 1]);
    assert_eq!(engine.state(0), Some(RegionState::Stale));
    assert_eq!(engine.state(1), Some(RegionState::Stale));
    assert!(engine.evaluation(1).unwrap().stale_dependency);
    assert_eq!(engine.evaluation_count(1), 2, "dependent cache retained");
    assert_eq!(
        engine
            .evaluation(1)
            .unwrap()
            .outcome_signature(&FormatOptions::default()),
        "stale|false|true|value:6"
    );
    let full = full_recompute(&invalid);
    for (id, evaluation) in engine.evaluations_snapshot() {
        assert_eq!(
            evaluation.outcome_signature(&FormatOptions::default()),
            full[&id].outcome_signature(&FormatOptions::default()),
            "parse-invalid region {id}"
        );
    }

    // Recovery to the same effective AST clears stale markers without
    // recomputing the unchanged dependent expression.
    let recovered = valid_spec(0, "x := 5");
    let mut recovered_specs = edited.clone();
    recovered_specs[0] = recovered;
    let report = engine.sync(&recovered_specs);
    assert!(report.stale.is_empty());
    assert_eq!(engine.state(0), Some(RegionState::Ok));
    assert_eq!(engine.state(1), Some(RegionState::Ok));
    assert_eq!(engine.evaluation_count(1), 2);

    // Pending region without prior cache renders the Pending outcome.
    let mut pending_engine = IncrementalEngine::new();
    let pending_specs = vec![valid_spec(0, "2 + 2")];
    pending_engine.prepare_snapshot(&pending_specs);
    let worksheet_pending = Worksheet::new("pending");
    let _ = worksheet_pending;
    let mut pending_ws = Worksheet::new("pending");
    pending_ws.add(Position::default(), RegionKind::Math(parse("2 + 2")));
    let pending_editor = EditorSession::from_worksheet(&pending_ws);
    let displays = evaluate_worksheet_with_evaluations(
        &pending_ws,
        Some(&pending_editor),
        &pending_engine.evaluations_snapshot(),
    );
    let RegionDisplayKind::Math {
        outcome,
        eval_state,
        ..
    } = &displays[0].kind
    else {
        panic!("expected math display");
    };
    assert_eq!(*eval_state, RegionState::Pending);
    assert_eq!(outcome, &Some(EvalOutcome::Pending));
    assert!(displays[0].accessible_label().contains("(pending)"));
    assert_eq!(pending_editor.revision(), 0);
}

#[test]
fn background_job_generations_discard_stale_completions_and_cancel() {
    let specs = vec![valid_spec(0, "x := 2"), valid_spec(1, "x * 3")];
    let mut engine = IncrementalEngine::new();
    engine.sync(&specs);

    let mut edit_one = specs.clone();
    edit_one[0] = valid_spec(0, "x := 4");
    engine.prepare_snapshot(&edit_one);
    let job_one = engine.take_job().expect("pending job");
    let stale_generation = job_one.generation;
    let completion_one = run_eval_job(job_one);

    // A newer edit supersedes the first job before it is applied.
    let mut edit_two = edit_one.clone();
    edit_two[0] = valid_spec(0, "x := 7");
    engine.prepare_snapshot(&edit_two);
    assert!(!engine.apply_completion(completion_one));
    assert!(engine.has_pending());
    assert_eq!(
        engine
            .evaluation(1)
            .unwrap()
            .outcome_signature(&FormatOptions::default()),
        "stale|false|false|value:6"
    );

    let job_two = engine.take_job().expect("newer pending job");
    assert!(job_two.generation > stale_generation);
    let spawned = spawn_eval_job(job_two);
    let completion_two = spawned.join().expect("worker join");
    assert!(engine.apply_completion(completion_two));
    assert!(!engine.has_pending());
    assert_eq!(
        engine
            .evaluation(1)
            .unwrap()
            .outcome_signature(&FormatOptions::default()),
        "ok|false|false|value:21"
    );

    // Cancellation on close/switch invalidates an in-flight job and clears
    // pending state; reset also invalidates old completions.
    let mut edit_three = edit_two.clone();
    edit_three[0] = valid_spec(0, "x := 9");
    engine.prepare_snapshot(&edit_three);
    let job_three = engine.take_job().expect("pending job");
    let completion_three = run_eval_job(job_three);
    engine.cancel_pending();
    assert!(!engine.apply_completion(completion_three));
    assert_eq!(engine.state(0), Some(RegionState::Stale));

    let mut edit_four = edit_three.clone();
    edit_four[0] = valid_spec(0, "x := 11");
    engine.prepare_snapshot(&edit_four);
    let job_four = engine.take_job().expect("pending job");
    let completion_four = run_eval_job(job_four);
    engine.reset();
    assert!(!engine.apply_completion(completion_four));
    assert!(engine.evaluation(0).is_none());
    engine.sync(&edit_four);
    assert_eq!(
        engine
            .evaluation(1)
            .unwrap()
            .outcome_signature(&FormatOptions::default()),
        "ok|false|false|value:33"
    );
}

#[test]
fn move_delete_and_reorder_re_resolve_reading_order_and_caches() {
    let specs = vec![
        valid_spec(0, "x := 2"),
        valid_spec(1, "y := x + 1"),
        valid_spec(2, "y"),
        valid_spec(3, "x"),
    ];
    let mut engine = IncrementalEngine::new();
    engine.sync(&specs);
    assert_eq!(
        engine.graph().dependencies.get(&1),
        Some(&BTreeSet::from([0]))
    );
    assert_eq!(
        engine.graph().dependencies.get(&2),
        Some(&BTreeSet::from([1]))
    );
    assert_eq!(
        engine.graph().dependencies.get(&3),
        Some(&BTreeSet::from([0]))
    );

    // Move x after y, y's evaluation and the `x` use: resolution becomes
    // unresolved and only affected regions recompute.
    engine.move_region(0, 3);
    assert_eq!(
        engine
            .specs()
            .iter()
            .map(|spec| spec.id)
            .collect::<Vec<_>>(),
        vec![1, 2, 3, 0]
    );
    assert_eq!(engine.state(1), Some(RegionState::Error));
    let y_error = engine.evaluation(1).unwrap();
    assert!(
        y_error
            .outcome_signature(&FormatOptions::default())
            .contains("undefined")
    );
    assert_eq!(engine.state(3), Some(RegionState::Error));
    assert!(
        engine
            .evaluation(3)
            .unwrap()
            .outcome_signature(&FormatOptions::default())
            .contains("undefined")
    );
    assert_eq!(
        engine.evaluation_count(3),
        2,
        "x's use re-resolves after move"
    );

    // Move x back: everything resolves and matches a fresh recompute.
    engine.move_region(0, 0);
    let moved_back = engine.specs();
    let full = full_recompute(&moved_back);
    for (id, evaluation) in engine.evaluations_snapshot() {
        assert_eq!(
            value_text(&evaluation),
            value_text(&full[&id]),
            "after move back region {id}"
        );
    }
    assert_eq!(
        engine
            .evaluation(2)
            .unwrap()
            .outcome_signature(&FormatOptions::default()),
        "ok|false|false|value:3"
    );

    // Reordering two definitions of the same name changes later resolution.
    let mut redefs = vec![
        valid_spec(10, "z := 1"),
        valid_spec(11, "z := 5"),
        valid_spec(12, "z * 2"),
    ];
    let mut engine = IncrementalEngine::new();
    engine.sync(&redefs);
    assert_eq!(
        engine
            .evaluation(12)
            .unwrap()
            .outcome_signature(&FormatOptions::default()),
        "ok|false|false|value:10"
    );
    engine.move_region(10, 1); // order: z := 5, z := 1, z * 2
    assert_eq!(
        engine
            .evaluation(12)
            .unwrap()
            .outcome_signature(&FormatOptions::default()),
        "ok|false|false|value:2"
    );
    assert_eq!(engine.evaluation_count(12), 2);
    assert_eq!(
        engine.evaluation_count(11),
        1,
        "definitions themselves unchanged"
    );
    assert_eq!(
        engine
            .specs()
            .iter()
            .map(|spec| spec.id)
            .collect::<Vec<_>>(),
        vec![11, 10, 12]
    );
    redefs.clear();

    // set_order applies a complete permutation and rejects malformed orders.
    let before = engine.last_report().clone();
    let rejected = engine.set_order(&[11, 10]);
    assert_eq!(rejected, before);
    let report = engine.set_order(&[11, 10, 12]);
    assert_eq!(report.generation, engine.generation());

    // Delete the latest definition: the dependent resolves to the earlier one.
    engine.move_region(10, 1); // restore [11, 10, 12] (z := 5 then z := 1)
    let report = engine.remove_region(10);
    assert_eq!(report.removed, vec![10]);
    assert_eq!(
        engine
            .specs()
            .iter()
            .map(|spec| spec.id)
            .collect::<Vec<_>>(),
        vec![11, 12]
    );
    assert_eq!(
        engine
            .evaluation(12)
            .unwrap()
            .outcome_signature(&FormatOptions::default()),
        "ok|false|false|value:10"
    );

    // Deleting the last definition leaves the dependent unresolved with an
    // error attached; full recompute agrees.
    let report = engine.remove_region(11);
    assert_eq!(report.removed, vec![11]);
    assert_eq!(engine.state(12), Some(RegionState::Error));
    let after_delete = engine.specs();
    let full_after = full_recompute(&after_delete);
    for (id, evaluation) in engine.evaluations_snapshot() {
        assert_eq!(value_text(&evaluation), value_text(&full_after[&id]));
    }
}

#[test]
fn malformed_duplicate_and_cyclic_definitions_attach_errors_without_hanging() {
    let mut engine = IncrementalEngine::new();
    let specs = vec![
        RegionSpec::math(
            0,
            "bad(x, x) := x",
            Statement::DefineFunction {
                name: "bad".into(),
                params: vec!["x".into(), "x".into()],
                body: mathcrab_core::Expr::Ident("x".into()),
            },
        ),
        valid_spec(1, "a := b"),
        valid_spec(2, "b := a"),
        valid_spec(3, "a"),
        valid_spec(4, "f(x) := f(x)"),
        valid_spec(5, "f(1)"),
        valid_spec(6, "fact(n) := if(n <= 1, 1, n * fact(n - 1))"),
        valid_spec(7, "fact(5)"),
    ];
    let report = engine.sync(&specs);
    assert!(!report.had_cycles, "reading-order edges cannot form cycles");
    assert_eq!(engine.state(0), Some(RegionState::Error));
    assert!(
        engine
            .evaluation(0)
            .unwrap()
            .outcome_signature(&FormatOptions::default())
            .contains("duplicate parameter")
    );
    assert_eq!(engine.state(1), Some(RegionState::Error));
    assert_eq!(engine.state(2), Some(RegionState::Error));
    assert_eq!(engine.state(3), Some(RegionState::Error));
    assert_eq!(engine.state(5), Some(RegionState::Error));
    assert!(
        engine
            .evaluation(5)
            .unwrap()
            .outcome_signature(&FormatOptions::default())
            .contains("recursion limit")
    );
    assert_eq!(engine.state(7), Some(RegionState::Ok));
    assert_eq!(
        engine
            .evaluation(7)
            .unwrap()
            .outcome_signature(&FormatOptions::default()),
        "ok|false|false|value:120"
    );
    let full = full_recompute(&specs);
    for (id, evaluation) in engine.evaluations_snapshot() {
        assert_eq!(value_text(&evaluation), value_text(&full[&id]));
    }
}

#[test]
fn seeded_random_edit_move_delete_sequences_match_full_recompute() {
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) & 0x7fff_ffff
        }
        fn pick(&mut self, bound: usize) -> usize {
            (self.next() as usize) % bound
        }
    }

    let initial_sources = [
        "a := 2",
        "b := a + 3",
        "b * 2",
        "f(x) := x * a + b",
        "f(4)",
        "a := 7",
        "a + b",
        "6 * 7",
        "c := b + a",
        "c / 2",
        "h(x) := if(x <= 1, 1, x * h(x - 1))",
        "h(5)",
        "sqrt(a^2 + b^2)",
        "d := [a, b]",
        "d[0] + d[1]",
        "sum([1, 2, 3])",
        "a + b + c",
        "missing + 1",
    ];
    let mut specs: Vec<RegionSpec> = initial_sources
        .iter()
        .enumerate()
        .map(|(index, source)| valid_spec(index as u64, source))
        .collect();
    specs.push(RegionSpec::text(18, "text note"));
    let mut last_valid: BTreeMap<u64, Statement> = specs
        .iter()
        .filter_map(|spec| spec.statement.clone().map(|statement| (spec.id, statement)))
        .collect();
    let mut next_id = 19u64;

    let mut engine = IncrementalEngine::new();
    engine.sync(&specs);
    assert_eq!(engine.specs().len(), specs.len());

    let templates = [
        "a := {n}",
        "b := a + {n}",
        "c := b * 2 + a",
        "{n} + a * b",
        "{n} * c",
        "missing_{n} + 1",
        "f({n})",
        "sqrt({n}^2 + a^2)",
    ];

    let mut rng = Rng(0x5eed_cafe_1234);
    for step in 0..120 {
        let current = engine.specs();
        match rng.pick(6) {
            0..=2 => {
                // Edit an existing non-text region, occasionally producing
                // invalid or empty source (last valid AST retained).
                let candidates: Vec<&RegionSpec> =
                    current.iter().filter(|spec| !spec.is_text).collect();
                let target = candidates[rng.pick(candidates.len())].clone();
                let choice = rng.pick(10);
                let new_spec = if choice == 0 {
                    RegionSpec::empty_math(target.id, "   ")
                } else if choice == 1 {
                    RegionSpec::invalid_math(
                        target.id,
                        "broken +",
                        last_valid.get(&target.id).cloned(),
                    )
                } else {
                    let template = templates[rng.pick(templates.len())];
                    let source = template.replace("{n}", &(rng.pick(9) + 1).to_string());
                    match parse_statement(&source) {
                        Ok(statement) => {
                            last_valid.insert(target.id, statement.clone());
                            RegionSpec::math(target.id, source, statement)
                        }
                        Err(_) => RegionSpec::invalid_math(
                            target.id,
                            source,
                            last_valid.get(&target.id).cloned(),
                        ),
                    }
                };
                let mut next_specs = current;
                let index = next_specs
                    .iter()
                    .position(|spec| spec.id == target.id)
                    .unwrap();
                next_specs[index] = new_spec;
                engine.sync(&next_specs);
            }
            3 => {
                if current.len() > 2 {
                    let target = &current[rng.pick(current.len())];
                    let to = rng.pick(current.len());
                    engine.move_region(target.id, to);
                }
            }
            4 => {
                let non_text: Vec<u64> = current
                    .iter()
                    .filter(|spec| !spec.is_text)
                    .map(|spec| spec.id)
                    .collect();
                if non_text.len() > 3 {
                    let id = non_text[rng.pick(non_text.len())];
                    engine.remove_region(id);
                    last_valid.remove(&id);
                }
            }
            _ => {
                if current.len() < 40 {
                    let id = next_id;
                    next_id += 1;
                    let template = templates[rng.pick(templates.len())];
                    let source = template.replace("{n}", &(rng.pick(9) + 1).to_string());
                    let spec = match parse_statement(&source) {
                        Ok(statement) => {
                            last_valid.insert(id, statement.clone());
                            RegionSpec::math(id, source, statement)
                        }
                        Err(_) => RegionSpec::invalid_math(id, source, None),
                    };
                    let mut next_specs = current;
                    next_specs.push(spec);
                    engine.sync(&next_specs);
                }
            }
        }

        let current_specs = engine.specs();
        let full = full_recompute(&current_specs);
        let incremental = engine.evaluations_snapshot();
        assert_eq!(
            incremental.keys().copied().collect::<Vec<_>>(),
            full.keys().copied().collect::<Vec<_>>(),
            "step {step} key mismatch"
        );
        for (id, evaluation) in &incremental {
            assert_eq!(
                evaluation.outcome_signature(&FormatOptions::default()),
                full[id].outcome_signature(&FormatOptions::default()),
                "step {step} region {id} divergence"
            );
            assert_eq!(evaluation.state, full[id].state);
            assert_eq!(evaluation.stale_dependency, full[id].stale_dependency);
        }
    }
}

#[test]
fn scheduler_debounce_bounds_and_region_specs_editor_bridge() {
    let mut scheduler = DebouncedScheduler::new(DEFAULT_DEBOUNCE_MS);
    let generation = scheduler.note_edit([1, 2], 500);
    assert_eq!(scheduler.next_deadline_ms(), Some(575));
    assert!(scheduler.poll_ready(574).is_none());
    let job = scheduler.poll_ready(575).expect("debounced job");
    assert_eq!(job.generation, generation);
    assert_eq!(job.regions, vec![1, 2]);

    // Pending region cap is bounded and deterministic.
    let mut capped = DebouncedScheduler::new(10);
    capped.note_edit(0..(MAX_PENDING_REGIONS as u64 + 50), 0);
    assert_eq!(capped.pending_region_count(), MAX_PENDING_REGIONS);
    let job = capped.poll_ready(10).expect("capped job");
    assert_eq!(job.regions.first().copied(), Some(0));
    assert_eq!(
        job.regions.last().copied(),
        Some(MAX_PENDING_REGIONS as u64 - 1)
    );

    // Flush bypasses debounce; queue remains bounded.
    let mut scheduler = DebouncedScheduler::new(75);
    for index in 0..(MAX_QUEUED_JOBS + 3) {
        scheduler.note_edit([index as u64], index as u64);
        scheduler.advance_to(1000 + index as u64);
    }
    assert_eq!(scheduler.queued_job_count(), MAX_QUEUED_JOBS);
    let cancelled_generation = scheduler.cancel();
    assert_eq!(scheduler.queued_job_count(), 0);
    assert!(!scheduler.is_current(cancelled_generation - 1));
    let generation = scheduler.note_edit([42], 2000);
    let flushed = scheduler.flush_now(2001).expect("flush job");
    assert_eq!(flushed.generation, generation);
    assert_eq!(flushed.regions, vec![42]);

    // Domain bridge: editor live source updates effective specs and outcomes.
    let mut ws = Worksheet::new("bridge");
    let id = ws.add(Position::default(), RegionKind::Math(parse("x := 4")));
    let mut editor = EditorSession::from_worksheet(&ws);
    assert!(editor.open_region(&ws, id));
    assert!(editor.select_all());
    assert!(editor.insert_text("x := 9"));
    let specs = region_specs(&ws, Some(&editor));
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].statement, Some(parse("x := 9")));
    assert!(!specs[0].parse_invalid);

    let mut engine = IncrementalEngine::new();
    let displays = mathcrab_app::domain::evaluate_worksheet_with_engine(&ws, &editor, &mut engine);
    assert_eq!(displays[0].eval_state(), RegionState::Ok);
    assert_eq!(editor.active_selection(), Some(Selection::caret(6)));
}

#[test]
fn large_synthetic_worksheet_smoke_recomputes_only_affected_regions() {
    let mut specs = Vec::new();
    specs.push(valid_spec(0, "x0 := 1"));
    for index in 1..=130u64 {
        let source = format!("x{index} := x{} + 1", index - 1);
        specs.push(valid_spec(index, &source));
    }
    // Independent block of 40 regions that should stay cached.
    for index in 0..40u64 {
        let id = 1000 + index;
        let source = format!("{} * 3 + {}", index + 1, index);
        specs.push(valid_spec(id, &source));
    }
    let mut engine = IncrementalEngine::new();
    engine.sync(&specs);
    assert_eq!(engine.evaluations_snapshot().len(), 171);
    let total_before = engine.total_evaluation_count();
    let independent_before: u64 = (1000..1040).map(|id| engine.evaluation_count(id)).sum();

    // Edit the chain root: chain dependents recompute, independent block does not.
    let mut edited = engine.specs();
    edited[0] = valid_spec(0, "x0 := 5");
    let report = engine.sync(&edited);
    assert_eq!(report.evaluated.len(), 131);
    assert!(!report.evaluated.iter().any(|id| *id >= 1000));
    let independent_after: u64 = (1000..1040).map(|id| engine.evaluation_count(id)).sum();
    assert_eq!(independent_before, independent_after);
    assert!(engine.total_evaluation_count() > total_before);
    let full = full_recompute(&engine.specs());
    let incremental = engine.evaluations_snapshot();
    for (id, evaluation) in &incremental {
        assert_eq!(
            evaluation.outcome_signature(&FormatOptions::default()),
            full[id].outcome_signature(&FormatOptions::default()),
            "large worksheet region {id}"
        );
    }

    // Edit an independent region: only that one recomputes.
    let mut edited_again = engine.specs();
    let independent_index = edited_again
        .iter()
        .position(|spec| spec.id == 1005)
        .unwrap();
    edited_again[independent_index] = valid_spec(1005, "99 * 3 + 5");
    let report = engine.sync(&edited_again);
    assert_eq!(report.evaluated, vec![1005]);
}
