//! TP-09 conformance test suite for `mathcrab-app` pure calculation engine:
//! `domain`, `dependency`, `recalc`, and `scheduler`.
//!
//! Audited existing coverage (`domain.rs`, `dependency.rs`, `recalc.rs`,
//! `scheduler.rs`, `tests/evaluation_m3.rs`, `tests/m3_headless.rs`) so these
//! tests fill remaining specification bullets, boundary conditions, error
//! paths, and invariants without duplicating existing tests.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mathcrab_app::dependency::{
    DependencyIndex, MAX_EXPR_NODES, SymbolDef, SymbolKind, SymbolRef, extract_statement_symbols,
    is_builtin_constant_or_unit, is_builtin_function,
};
use mathcrab_app::domain::{
    Document, EvalOutcome, MATH_FONT_SIZE, MathLayout, PAGE_GAP, REGION_PADDING, RESULT_FONT_SIZE,
    RESULT_GAP, RESULT_LINE_HEIGHT, RegionDisplay, RegionDisplayKind, ResultPlacement,
    SOURCE_LINE_HEIGHT, evaluate_worksheet, evaluate_worksheet_with_editor,
    evaluate_worksheet_with_engine, evaluate_worksheet_with_evaluations, load_document,
    math_line_layout, page_layouts, region_specs,
};
use mathcrab_app::recalc::{
    IncrementalEngine, RegionEvaluation, RegionSpec, RegionState, full_recompute, run_eval_job,
    spawn_eval_job,
};
use mathcrab_app::render_bridge::{Point, Rect};
use mathcrab_app::scheduler::{
    DEFAULT_DEBOUNCE_MS, DebouncedScheduler, MAX_PENDING_REGIONS, MAX_QUEUED_JOBS,
};
use mathcrab_app::session::EditorSession;
use mathcrab_core::{
    BinOp, CompareOp, EvalError, Expr, FormatOptions, FunctionValue, LogicalOp, Number, Statement,
    Value,
};
use mathcrab_document::{McrabError, Page, Position, RegionKind, Worksheet, to_mcrab_string};
use mathcrab_parser::parse_statement;
use mathcrab_render::{LayoutStyle, layout};

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mathcrab-tp09-{}-{label}-{id}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|err| panic!("failed to parse `{source}`: {err}"))
}

fn valid_spec(id: u64, source: &str) -> RegionSpec {
    RegionSpec::math(id, source, parse(source))
}

fn sig(eval: &RegionEvaluation) -> String {
    eval.outcome_signature(&FormatOptions::default())
}

fn assert_matches_full(engine: &IncrementalEngine, context: &str) {
    let specs = engine.specs();
    let full = full_recompute(&specs);
    let inc = engine.evaluations_snapshot();
    assert_eq!(
        inc.keys().copied().collect::<Vec<_>>(),
        full.keys().copied().collect::<Vec<_>>(),
        "{context}: tracked region keys diverged"
    );
    let opts = FormatOptions::default();
    for (id, evaluation) in &inc {
        let expected = &full[id];
        assert_eq!(
            evaluation.outcome_signature(&opts),
            expected.outcome_signature(&opts),
            "{context}: region {id} outcome_signature diverged"
        );
        assert_eq!(
            evaluation.state, expected.state,
            "{context}: region {id} state diverged"
        );
        assert_eq!(
            evaluation.parse_invalid, expected.parse_invalid,
            "{context}: region {id} parse_invalid diverged"
        );
        assert_eq!(
            evaluation.stale_dependency, expected.stale_dependency,
            "{context}: region {id} stale_dependency diverged"
        );
        assert_eq!(
            evaluation.uses, expected.uses,
            "{context}: region {id} uses diverged"
        );
        assert_eq!(
            evaluation.defines, expected.defines,
            "{context}: region {id} defines diverged"
        );
    }
}

// ============================================================================
// 1. Domain: Document metadata, display names, window titles, load_document
// ============================================================================

#[test]
fn document_new_blank_from_worksheet_and_dirty_title_rules() {
    let mut blank = Document::new_blank();
    assert!(blank.path.is_none());
    assert!(!blank.dirty);
    assert_eq!(blank.worksheet.title, "Untitled");
    assert_eq!(blank.worksheet.pages, vec![Page::default()]);
    assert_eq!(blank.display_name(), "Untitled");
    assert_eq!(blank.window_title(), "Untitled - Mathcrab");

    blank.mark_dirty();
    assert!(blank.dirty);
    assert_eq!(blank.window_title(), "Untitled * - Mathcrab");
    // Repeated mark_dirty stays idempotent.
    blank.mark_dirty();
    assert_eq!(blank.window_title(), "Untitled * - Mathcrab");

    // from_worksheet starts clean and unsaved; display_name trims title.
    let mut doc = Document::from_worksheet(Worksheet::new("  Beam Analysis \t"));
    assert!(doc.path.is_none());
    assert!(!doc.dirty);
    assert_eq!(doc.display_name(), "Beam Analysis");
    assert_eq!(doc.window_title(), "Beam Analysis - Mathcrab");

    // File name takes precedence over non-empty worksheet title.
    doc.path = Some(PathBuf::from("nested").join("dir").join("beam.mcrab"));
    assert_eq!(doc.display_name(), "beam.mcrab");
    assert_eq!(doc.window_title(), "beam.mcrab - Mathcrab");

    // Path without a file_name component falls back to trimmed title.
    doc.path = Some(PathBuf::from("/"));
    assert_eq!(doc.display_name(), "Beam Analysis");

    // Whitespace-only or empty titles fall back to "Untitled".
    let ws_blank_title = Document::from_worksheet(Worksheet::new("   \n\t  "));
    assert_eq!(ws_blank_title.display_name(), "Untitled");
    let ws_empty_title = Document::from_worksheet(Worksheet::new(""));
    assert_eq!(ws_empty_title.display_name(), "Untitled");
}

#[test]
fn load_document_success_and_failure_variants_preserve_path_and_source() {
    let dir = TempDirGuard::new("load-doc");

    let mut ws = Worksheet::new("Loaded Sheet");
    ws.add(
        Position { x: 40.0, y: 60.0 },
        RegionKind::Math(parse("a := 12")),
    );
    ws.add(
        Position { x: 40.0, y: 96.0 },
        RegionKind::Math(parse("a / 3")),
    );
    let valid_path = dir.path().join("valid.mcrab");
    fs::write(&valid_path, to_mcrab_string(&ws).expect("serialize mcrab"))
        .expect("write valid mcrab");

    let loaded = load_document(&valid_path).expect("load valid document");
    assert_eq!(loaded.path.as_deref(), Some(valid_path.as_path()));
    assert!(!loaded.dirty);
    assert_eq!(loaded.worksheet, ws);
    assert_eq!(loaded.display_name(), "valid.mcrab");

    // Missing file produces DocumentError with matching path and I/O source.
    let missing_path = dir.path().join("does-not-exist.mcrab");
    let missing_err = load_document(&missing_path).expect_err("missing file must error");
    assert_eq!(missing_err.path, missing_path);
    assert!(matches!(missing_err.source, McrabError::Io(_)));
    assert!(missing_err.source().is_some());
    assert!(
        missing_err
            .to_string()
            .contains(&missing_path.display().to_string())
    );

    // Passing a directory path fails cleanly without panicking.
    let dir_err = load_document(dir.path()).expect_err("directory path must error");
    assert_eq!(dir_err.path, dir.path());
    assert!(matches!(dir_err.source, McrabError::Io(_)));

    // Empty file, truncated JSON, and unsupported format version fail cleanly.
    for (name, bytes) in [
        ("empty.mcrab", b"".as_slice()),
        ("truncated.mcrab", b"{\"format\":\"mathcrab\""),
        (
            "bad-version.mcrab",
            b"{\"format\":\"mathcrab-worksheet\",\"version\":999,\"title\":\"\",\"pages\":[],\"regions\":[]}",
        ),
    ] {
        let bad_path = dir.path().join(name);
        fs::write(&bad_path, bytes).expect("write malformed fixture");
        let err = load_document(&bad_path).expect_err("malformed file must fail");
        assert_eq!(err.path, bad_path);
        assert!(err.source().is_some());
        assert!(err.to_string().contains(name));
    }
}

// ============================================================================
// 2. Domain: Evaluation consistency, reading order, formatting, and geometry
// ============================================================================

#[test]
fn evaluate_worksheet_variants_agree_across_multi_page_reading_order() {
    let mut ws = Worksheet::new("MultiPage");
    ws.add_page(Page::default()).expect("add second page");

    // Insert regions deliberately out of reading order:
    // 1. Page 1 region referencing `p0` defined on Page 0 at a larger `y`.
    let id_page1_use = ws.add(
        Position { x: 40.0, y: 20.0 },
        RegionKind::Math(parse("p0 + right_val")),
    );
    assert!(ws.set_region_page(id_page1_use, 1));

    // 2. Same-y right-hand region inserted before left-hand definition.
    let id_right = ws.add(
        Position { x: 240.0, y: 80.0 },
        RegionKind::Math(parse("right_val := left_val * 3")),
    );
    let id_left = ws.add(
        Position { x: 40.0, y: 80.0 },
        RegionKind::Math(parse("left_val := 4")),
    );

    // 3. Error region followed by an independent region that must still succeed.
    let id_err = ws.add(
        Position { x: 40.0, y: 140.0 },
        RegionKind::Math(parse("1 / 0")),
    );
    let id_after_err = ws.add(
        Position { x: 40.0, y: 180.0 },
        RegionKind::Math(parse("p0 := 10")),
    );

    // 4. Function definition + call + text region.
    let id_fn = ws.add(
        Position { x: 40.0, y: 220.0 },
        RegionKind::Math(parse("scale(t) := t + left_val")),
    );
    let id_call = ws.add(
        Position { x: 40.0, y: 260.0 },
        RegionKind::Math(parse("scale(5)")),
    );
    let id_text = ws.add(
        Position { x: 40.0, y: 300.0 },
        RegionKind::Text("Line 1\nLine 2".into()),
    );

    let editor = EditorSession::from_worksheet(&ws);
    let mut engine = IncrementalEngine::new();
    let specs_editor = region_specs(&ws, Some(&editor));
    let full_evals = full_recompute(&specs_editor);

    let via_ws = evaluate_worksheet(&ws);
    let via_ws_repeat = evaluate_worksheet(&ws);
    let via_editor = evaluate_worksheet_with_editor(&ws, &editor);
    let via_engine = evaluate_worksheet_with_engine(&ws, &editor, &mut engine);
    let via_evals = evaluate_worksheet_with_evaluations(&ws, Some(&editor), &full_evals);

    // Exact determinism and agreement across all editor-backed variants.
    assert_eq!(via_ws, via_ws_repeat);
    assert_eq!(via_editor, via_engine);
    assert_eq!(via_editor, via_evals);
    assert_eq!(via_ws.len(), via_editor.len());

    // `evaluate_worksheet` agrees with editor variants on id, page, pos,
    // eval_state, outcome, layout, and text content (only multiplication glyph
    // `·` vs `*` may differ in linear `source`).
    for (plain, ed) in via_ws.iter().zip(via_editor.iter()) {
        assert_eq!(plain.id, ed.id);
        assert_eq!(plain.page, ed.page);
        assert_eq!(plain.pos, ed.pos);
        assert_eq!(plain.eval_state(), ed.eval_state());
        match (&plain.kind, &ed.kind) {
            (
                RegionDisplayKind::Math {
                    outcome: o1,
                    layout: l1,
                    parse_error: p1,
                    eval_state: s1,
                    ..
                },
                RegionDisplayKind::Math {
                    outcome: o2,
                    layout: l2,
                    parse_error: p2,
                    eval_state: s2,
                    ..
                },
            ) => {
                assert_eq!(o1, o2, "outcome mismatch for region {}", plain.id);
                assert_eq!(l1, l2, "layout mismatch for region {}", plain.id);
                assert_eq!(p1, p2, "parse_error mismatch for region {}", plain.id);
                assert_eq!(s1, s2, "eval_state mismatch for region {}", plain.id);
            }
            (
                RegionDisplayKind::Text { text: t1, .. },
                RegionDisplayKind::Text { text: t2, .. },
            ) => {
                assert_eq!(t1, t2);
            }
            other => panic!("region kind mismatch: {other:?}"),
        }
    }

    let by_id: BTreeMap<u64, &RegionDisplay> = via_ws.iter().map(|r| (r.id, r)).collect();

    // Page 1 saw Page 0's `p0 = 10` and `right_val = 12` -> 22.
    assert_eq!(by_id[&id_page1_use].page, 1);
    assert_eq!(by_id[&id_page1_use].eval_state(), RegionState::Ok);
    match &by_id[&id_page1_use].kind {
        RegionDisplayKind::Math { outcome, .. } => {
            assert_eq!(outcome, &Some(EvalOutcome::Value("22".into())));
        }
        other => panic!("expected math region, got {other:?}"),
    }

    // Definitions show no inline outcome when successful.
    for def_id in [id_left, id_right, id_after_err, id_fn] {
        assert_eq!(by_id[&def_id].eval_state(), RegionState::Ok);
        match &by_id[&def_id].kind {
            RegionDisplayKind::Math { outcome, .. } => assert!(outcome.is_none()),
            other => panic!("expected math def, got {other:?}"),
        }
    }

    // Error region attaches error only to itself; later `scale(5)` succeeds.
    assert_eq!(by_id[&id_err].eval_state(), RegionState::Error);
    match &by_id[&id_err].kind {
        RegionDisplayKind::Math { outcome, .. } => {
            assert!(outcome.as_ref().is_some_and(EvalOutcome::is_error));
        }
        other => panic!("expected error math region, got {other:?}"),
    }
    match &by_id[&id_call].kind {
        RegionDisplayKind::Math { outcome, .. } => {
            assert_eq!(outcome, &Some(EvalOutcome::Value("9".into())));
        }
        other => panic!("expected evaluated call, got {other:?}"),
    }

    // Text region preserved verbatim and reports RegionState::Empty.
    assert_eq!(by_id[&id_text].eval_state(), RegionState::Empty);
    match &by_id[&id_text].kind {
        RegionDisplayKind::Text { text, editing } => {
            assert_eq!(text, "Line 1\nLine 2");
            assert!(!editing);
        }
        other => panic!("expected text region, got {other:?}"),
    }
}

#[test]
fn worksheet_settings_control_precision_clamping_and_unit_visibility() {
    let mut ws = Worksheet::new("Formatting");
    ws.add(
        Position { x: 40.0, y: 40.0 },
        RegionKind::Math(parse("1 / 3")),
    );
    ws.add(
        Position { x: 40.0, y: 80.0 },
        RegionKind::Math(parse("5 m")),
    );

    // ResultFormat precision 0 shows no decimal places; show_units = false omits unit.
    ws.result_format.precision = 0;
    ws.settings.show_units = false;
    let low = evaluate_worksheet(&ws);
    let RegionDisplayKind::Math {
        outcome: Some(EvalOutcome::Value(num_low)),
        ..
    } = &low[0].kind
    else {
        panic!("expected value outcome");
    };
    let RegionDisplayKind::Math {
        outcome: Some(EvalOutcome::Value(qty_no_unit)),
        ..
    } = &low[1].kind
    else {
        panic!("expected quantity outcome");
    };
    assert_eq!(num_low, "0");
    assert_eq!(qty_no_unit, "5");

    // Precision above 15 clamps to 15 decimal places; show_units = true includes unit.
    ws.result_format.precision = 25;
    ws.settings.show_units = true;
    let high = evaluate_worksheet(&ws);
    let RegionDisplayKind::Math {
        outcome: Some(EvalOutcome::Value(num_high)),
        ..
    } = &high[0].kind
    else {
        panic!("expected value outcome");
    };
    let RegionDisplayKind::Math {
        outcome: Some(EvalOutcome::Value(qty_with_unit)),
        ..
    } = &high[1].kind
    else {
        panic!("expected quantity outcome");
    };
    assert_eq!(num_high, "0.333333333333333");
    assert!(qty_with_unit.contains('m'));
}

#[test]
fn eval_outcome_predicates_and_staged_evaluation_states() {
    let val = EvalOutcome::Value("42".into());
    assert_eq!(val.text(), "42");
    assert!(!val.is_error() && !val.is_stale() && !val.is_pending() && !val.stale_was_error());
    assert_eq!(val.display_text(), "= 42");
    assert_eq!(val.sheet_text(), "= 42");
    assert_eq!(val.placement(), ResultPlacement::Inline);

    let err = EvalOutcome::Error("error: boom".into());
    assert_eq!(err.text(), "error: boom");
    assert!(err.is_error() && !err.is_stale() && !err.is_pending() && !err.stale_was_error());
    assert_eq!(err.display_text(), "error: boom");
    assert_eq!(err.sheet_text(), "error: boom");
    assert_eq!(err.placement(), ResultPlacement::Below);

    let stale_val = EvalOutcome::Stale {
        text: "7".into(),
        was_error: false,
    };
    assert_eq!(stale_val.text(), "7");
    assert!(
        !stale_val.is_error()
            && stale_val.is_stale()
            && !stale_val.is_pending()
            && !stale_val.stale_was_error()
    );
    assert_eq!(stale_val.display_text(), "stale: 7");
    assert_eq!(stale_val.sheet_text(), "= 7");
    assert_eq!(stale_val.placement(), ResultPlacement::Inline);

    let stale_err = EvalOutcome::Stale {
        text: "error: div0".into(),
        was_error: true,
    };
    assert_eq!(stale_err.text(), "error: div0");
    assert!(
        !stale_err.is_error()
            && stale_err.is_stale()
            && !stale_err.is_pending()
            && stale_err.stale_was_error()
    );
    assert_eq!(stale_err.display_text(), "stale: error: div0");
    assert_eq!(stale_err.sheet_text(), "error: div0");
    assert_eq!(stale_err.placement(), ResultPlacement::Below);

    let pending = EvalOutcome::Pending;
    assert_eq!(pending.text(), "pending");
    assert!(
        !pending.is_error()
            && !pending.is_stale()
            && pending.is_pending()
            && !pending.stale_was_error()
    );
    assert_eq!(pending.display_text(), "pending");
    assert_eq!(pending.sheet_text(), "= …");
    assert_eq!(pending.placement(), ResultPlacement::Inline);

    // Stage precomputed evaluations through `evaluate_worksheet_with_evaluations`.
    let mut ws = Worksheet::new("Staged");
    let id_missing = ws.add(Position { x: 20.0, y: 20.0 }, RegionKind::Math(parse("1")));
    let id_stale_err = ws.add(Position { x: 20.0, y: 60.0 }, RegionKind::Math(parse("2")));
    let id_pending_cached = ws.add(Position { x: 20.0, y: 100.0 }, RegionKind::Math(parse("3")));
    let id_def_val_err = ws.add(
        Position { x: 20.0, y: 140.0 },
        RegionKind::Math(parse("d := 1")),
    );
    let id_undefined = ws.add(Position { x: 20.0, y: 180.0 }, RegionKind::Math(parse("4")));

    let evals = BTreeMap::from([
        (
            id_stale_err,
            RegionEvaluation {
                region_id: id_stale_err,
                state: RegionState::Stale,
                parse_invalid: false,
                stale_dependency: true,
                result: Some(Err(EvalError::DivisionByZero)),
                solution: None,
                source_revision: 1,
                uses: Vec::new(),
                defines: Vec::new(),
            },
        ),
        (
            id_pending_cached,
            RegionEvaluation {
                region_id: id_pending_cached,
                state: RegionState::Pending,
                parse_invalid: false,
                stale_dependency: false,
                result: Some(Ok(Value::Number(Number::Real(3.0)))),
                solution: None,
                source_revision: 1,
                uses: Vec::new(),
                defines: Vec::new(),
            },
        ),
        (
            id_def_val_err,
            RegionEvaluation {
                region_id: id_def_val_err,
                state: RegionState::Error,
                parse_invalid: false,
                stale_dependency: false,
                result: Some(Ok(Value::Error(Box::new(EvalError::DivisionByZero)))),
                solution: None,
                source_revision: 1,
                uses: Vec::new(),
                defines: vec!["d".into()],
            },
        ),
        (
            id_undefined,
            RegionEvaluation {
                region_id: id_undefined,
                state: RegionState::Ok,
                parse_invalid: false,
                stale_dependency: false,
                result: Some(Ok(Value::Undefined)),
                solution: None,
                source_revision: 1,
                uses: Vec::new(),
                defines: Vec::new(),
            },
        ),
    ]);

    let displays = evaluate_worksheet_with_evaluations(&ws, None, &evals);
    assert_eq!(displays.len(), 5);

    // Missing evaluation entry defaults to NotRun with no outcome.
    assert_eq!(displays[0].id, id_missing);
    assert_eq!(displays[0].eval_state(), RegionState::NotRun);
    assert!(matches!(
        displays[0].kind,
        RegionDisplayKind::Math { outcome: None, .. }
    ));

    // Stale error outcome retains was_error = true and Below placement.
    match &displays[1].kind {
        RegionDisplayKind::Math {
            outcome: Some(outcome),
            eval_state,
            ..
        } => {
            assert_eq!(*eval_state, RegionState::Stale);
            assert!(outcome.is_stale());
            assert!(outcome.stale_was_error());
            assert_eq!(outcome.placement(), ResultPlacement::Below);
        }
        other => panic!("expected stale error outcome, got {other:?}"),
    }

    // Pending with prior cached value degrades to Stale while keeping pending state.
    match &displays[2].kind {
        RegionDisplayKind::Math {
            outcome: Some(outcome),
            eval_state,
            ..
        } => {
            assert_eq!(*eval_state, RegionState::Pending);
            assert_eq!(
                outcome,
                &EvalOutcome::Stale {
                    text: "3".into(),
                    was_error: false,
                }
            );
            // Accessible label adds `(pending)` when eval_state is Pending but outcome is Stale.
            assert!(displays[2].accessible_label().contains("(pending)"));
        }
        other => panic!("expected stale cached outcome, got {other:?}"),
    }

    // Value::Error surfaces as Error outcome even on a definition.
    match &displays[3].kind {
        RegionDisplayKind::Math {
            outcome: Some(outcome),
            ..
        } => {
            assert!(outcome.is_error());
            assert!(outcome.text().contains("division by zero"));
        }
        other => panic!("expected error on Value::Error definition, got {other:?}"),
    }

    // Value::Undefined formats as "undefined".
    match &displays[4].kind {
        RegionDisplayKind::Math {
            outcome: Some(outcome),
            ..
        } => {
            assert_eq!(outcome, &EvalOutcome::Value("undefined".into()));
        }
        other => panic!("expected undefined outcome, got {other:?}"),
    }
}

#[test]
fn domain_page_layouts_math_lines_and_region_geometry_boundaries() {
    assert!(page_layouts(&[]).is_empty());

    let pages = [
        Page {
            width: 612.0,
            height: 792.0,
        },
        Page {
            width: 595.0,
            height: 842.0,
        },
        Page {
            width: f32::NAN,
            height: -50.0,
        },
    ];
    let stacked = page_layouts(&pages);
    assert_eq!(stacked.len(), 3);
    assert_eq!(stacked[0].origin, Point { x: 0.0, y: 0.0 });
    assert_eq!(stacked[0].rect(), Rect::new(0.0, 0.0, 612.0, 792.0));
    assert_eq!(
        stacked[1].origin,
        Point {
            x: 0.0,
            y: 792.0 + PAGE_GAP
        }
    );
    assert_eq!(
        stacked[2].origin,
        Point {
            x: 0.0,
            y: 792.0 + PAGE_GAP + 842.0 + PAGE_GAP
        }
    );
    assert_eq!(stacked[2].width, 0.0);
    assert_eq!(stacked[2].height, 0.0);

    // Zero baseline falls back to MATH_FONT_SIZE * 0.8 and extends total_height for descenders.
    let zero_base = math_line_layout(
        20.0,
        4.0,
        0.0,
        MATH_FONT_SIZE,
        false,
        false,
        Some(ResultPlacement::Inline),
    );
    let expected_baseline = MATH_FONT_SIZE * 0.8;
    assert_eq!(zero_base.result_baseline, Some(expected_baseline));
    assert_eq!(
        zero_base.result_origin,
        Some(Point {
            x: 20.0 + RESULT_GAP,
            y: 0.0
        })
    );
    assert_eq!(
        zero_base.total_height,
        expected_baseline + MATH_FONT_SIZE * 0.25
    );

    // Non-finite and negative dimensions sanitize cleanly without panic.
    let sanitized = math_line_layout(
        f32::NAN,
        f32::NEG_INFINITY,
        f32::INFINITY,
        MATH_FONT_SIZE,
        true,
        true,
        Some(ResultPlacement::Below),
    );
    assert!(sanitized.total_height.is_finite());
    assert_eq!(sanitized.source_y, Some(2.0));
    assert_eq!(sanitized.diagnostic_y, Some(2.0 + SOURCE_LINE_HEIGHT + 2.0));
    let below_origin = sanitized.result_origin.expect("below origin");
    assert_eq!(below_origin.x, 0.0);
    assert_eq!(
        below_origin.y,
        2.0 + SOURCE_LINE_HEIGHT + 2.0 + RESULT_LINE_HEIGHT + 2.0
    );
    assert_eq!(sanitized.result_font_size, RESULT_FONT_SIZE);

    // MathLayout metrics and RegionDisplay hit-testing/accessible labels.
    let style = LayoutStyle::new(MATH_FONT_SIZE);
    let ml = MathLayout {
        head: Some("f(x) := ".into()),
        body: layout(&Expr::Ident("x".into()), &style),
    };
    assert!(ml.content_width(&style) > ml.body.metrics().width.0);
    assert!(ml.content_height() > 0.0);
    assert!(ml.baseline() > 0.0);

    let mut ws = Worksheet::new("Labels");
    let id_empty_text = ws.add(
        Position { x: 10.0, y: 15.0 },
        RegionKind::Text("   ".into()),
    );
    let id_err_no_out = ws.add(Position { x: 10.0, y: 50.0 }, RegionKind::Math(parse("x")));
    let evals = BTreeMap::from([(
        id_err_no_out,
        RegionEvaluation {
            region_id: id_err_no_out,
            state: RegionState::Error,
            parse_invalid: false,
            stale_dependency: false,
            result: None,
            solution: None,
            source_revision: 1,
            uses: Vec::new(),
            defines: Vec::new(),
        },
    )]);
    let displays = evaluate_worksheet_with_evaluations(&ws, None, &evals);
    assert_eq!(displays[0].id, id_empty_text);
    assert!(displays[0].accessible_label().contains("empty text region"));
    assert!(displays[1].accessible_label().ends_with("(error)"));
    assert_eq!(
        displays[0].local_rect(),
        Rect::new(
            0.0,
            0.0,
            displays[0].bounds.width,
            displays[0].bounds.height
        )
    );
    assert!(displays[0].contains_page_point(Point {
        x: 10.0 + REGION_PADDING,
        y: 15.0 + REGION_PADDING,
    }));
    assert!(!displays[0].contains_page_point(Point { x: 9.0, y: 15.0 }));
    assert!(!displays[0].contains_page_point(Point {
        x: f32::NAN,
        y: 15.0,
    }));
}

#[test]
fn region_specs_reflects_live_editor_text_and_parse_invalid_sources() {
    let mut ws = Worksheet::new("LiveEditor");
    let id_math = ws.add(
        Position { x: 20.0, y: 20.0 },
        RegionKind::Math(parse("a := 5")),
    );
    let id_text = ws.add(
        Position { x: 20.0, y: 60.0 },
        RegionKind::Text("original".into()),
    );
    let mut editor = EditorSession::from_worksheet(&ws);

    assert!(editor.open_text_region(&ws, id_text));
    assert!(editor.select_all());
    assert!(editor.insert_text("edited note"));

    assert!(editor.open_region(&ws, id_math));
    assert!(editor.select_all());
    assert!(editor.insert_text("a :="));

    let specs = region_specs(&ws, Some(&editor));
    assert_eq!(specs.len(), 2);
    assert_eq!(specs[0].id, id_math);
    assert!(specs[0].parse_invalid);
    assert_eq!(specs[0].source, "a :=");
    assert_eq!(specs[0].statement, Some(parse("a := 5")));
    assert_eq!(specs[1].id, id_text);
    assert!(specs[1].is_text);
    assert_eq!(specs[1].source, "edited note");
    assert!(specs[1].statement.is_none());
}

// ============================================================================
// 3. Dependency: Exhaustive AST traversal, builtins, redefinitions, cycles
// ============================================================================

#[test]
fn extract_statement_symbols_covers_every_expr_and_statement_variant() {
    // Exercise all 15 Expr variants inside one compound expression.
    let compound = Expr::Vector(vec![
        Expr::Number(1.0),
        Expr::Bool(true),
        Expr::String("hello".into()),
        Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".into(),
        },
        Expr::Ident("v_ident".into()),
        Expr::Neg(Box::new(Expr::Ident("v_neg".into()))),
        Expr::Not(Box::new(Expr::Ident("v_not".into()))),
        Expr::Call {
            name: "outer_fn".into(),
            args: vec![
                Expr::Call {
                    name: "inner_fn".into(),
                    args: vec![Expr::Ident("v_arg".into())],
                },
                Expr::Ident("v_ident".into()), // deliberate duplicate to check order vs dedup
            ],
        },
        Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("v_bin_l".into())),
            rhs: Box::new(Expr::Ident("v_bin_r".into())),
        },
        Expr::Compare {
            op: CompareOp::Lt,
            lhs: Box::new(Expr::Ident("v_cmp_l".into())),
            rhs: Box::new(Expr::Ident("v_cmp_r".into())),
        },
        Expr::Logical {
            op: LogicalOp::And,
            lhs: Box::new(Expr::Ident("v_log_l".into())),
            rhs: Box::new(Expr::Logical {
                op: LogicalOp::Or,
                lhs: Box::new(Expr::Ident("v_log_m".into())),
                rhs: Box::new(Expr::Ident("v_log_r".into())),
            }),
        },
        Expr::Matrix {
            rows: 1,
            cols: 2,
            data: vec![Expr::Ident("v_mat_0".into()), Expr::Ident("v_mat_1".into())],
        },
        Expr::Range {
            start: Box::new(Expr::Ident("v_rng_s".into())),
            next: Some(Box::new(Expr::Ident("v_rng_n".into()))),
            end: Box::new(Expr::Ident("v_rng_e".into())),
        },
        Expr::Index {
            target: Box::new(Expr::Ident("v_idx_t".into())),
            indices: vec![Expr::Ident("v_idx_0".into()), Expr::Ident("v_idx_1".into())],
        },
    ]);

    let eval_syms = extract_statement_symbols(1, &Statement::Evaluate(compound));
    assert!(eval_syms.defines.is_empty());
    assert!(eval_syms.captured.is_empty());
    assert!(eval_syms.self_references.is_empty());
    assert!(!eval_syms.uses_self);
    assert!(!eval_syms.truncated);

    // Source traversal order is left-to-right and preserves duplicates.
    let expected_order = vec![
        SymbolRef {
            name: "v_ident".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_neg".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_not".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "outer_fn".into(),
            kind: SymbolKind::Function,
        },
        SymbolRef {
            name: "inner_fn".into(),
            kind: SymbolKind::Function,
        },
        SymbolRef {
            name: "v_arg".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_ident".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_bin_l".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_bin_r".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_cmp_l".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_cmp_r".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_log_l".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_log_m".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_log_r".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_mat_0".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_mat_1".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_rng_s".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_rng_n".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_rng_e".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_idx_t".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_idx_0".into(),
            kind: SymbolKind::Variable,
        },
        SymbolRef {
            name: "v_idx_1".into(),
            kind: SymbolKind::Variable,
        },
    ];
    assert_eq!(eval_syms.references, expected_order);
    assert_eq!(eval_syms.free_references.len(), expected_order.len() - 1);

    // Variable self-reference (`x := x + 1`) keeps `x` as a free reference.
    let var_def = extract_statement_symbols(2, &parse("x := x + 1"));
    assert_eq!(
        var_def.defines,
        vec![SymbolDef {
            name: "x".into(),
            kind: SymbolKind::Variable,
            params: Vec::new(),
        }]
    );
    assert!(!var_def.uses_self);
    assert!(var_def.self_references.is_empty());
    assert!(var_def.captured.is_empty());
    assert_eq!(
        var_def.free_references,
        vec![SymbolRef {
            name: "x".into(),
            kind: SymbolKind::Variable,
        }]
    );

    // Function parameters shadow both variable and callable references; duplicate params sorted.
    let fn_def = extract_statement_symbols(
        3,
        &Statement::DefineFunction {
            name: "apply".into(),
            params: vec!["g".into(), "x".into(), "g".into(), "x".into()],
            body: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Call {
                    name: "g".into(),
                    args: vec![Expr::Ident("x".into())],
                }),
                rhs: Box::new(Expr::Ident("outer".into())),
            },
        },
    );
    assert_eq!(fn_def.duplicate_params, vec!["g".to_string(), "x".into()]);
    assert_eq!(
        fn_def.free_references,
        vec![SymbolRef {
            name: "outer".into(),
            kind: SymbolKind::Variable,
        }]
    );
    assert_eq!(fn_def.captured, fn_def.free_references);
}

#[test]
fn dependency_index_builtins_constants_units_and_shadowing() {
    for constant_or_unit in ["pi", "π", "e", "i", "j", "m", "kg", "s", "N", "deg", "°C"] {
        assert!(
            is_builtin_constant_or_unit(constant_or_unit),
            "expected builtin constant/unit: {constant_or_unit}"
        );
    }
    assert!(!is_builtin_constant_or_unit("not_a_unit_xyz"));

    // Case-insensitive builtin functions.
    for func in [
        "if",
        "SIN",
        "Cos",
        "atan2",
        "log10",
        "log2",
        "sqrt",
        "abs",
        "re",
        "im",
        "conj",
        "conjugate",
        "arg",
        "polar",
        "to_unit",
        "ceil",
        "floor",
        "round",
        "trunc",
        "sign",
        "signum",
        "mod",
        "min",
        "max",
        "rows",
        "cols",
        "length",
        "transpose",
        "dot",
        "cross",
        "values",
        "sum",
        "product",
    ] {
        assert!(is_builtin_function(func), "expected builtin fn: {func}");
    }
    assert!(!is_builtin_function("custom_helper"));

    // Shadowing constants/units/builtins binds to the defining region, and
    // duplicate region ids in input are ignored cleanly.
    let regions = vec![
        (10, Some(parse("x := x + 1"))),        // unresolved self-ref x
        (10, Some(parse("ignored := 999"))),    // duplicate RegionId ignored
        (20, Some(parse("x := x + 2"))),        // resolves x -> 10, redefines x
        (30, Some(parse("pi := 3"))),           // shadows builtin constant pi
        (40, Some(parse("pi * 2 + e + 5 km"))), // pi -> 30, e/km builtins
        (50, Some(parse("sin(t) := t + 1"))),   // shadows builtin fn sin
        (60, Some(parse("sin(4) + COS(0)"))),   // sin -> 50, COS builtin
        (70, Some(parse("g(t) := t + 1"))),     // function def
        (80, Some(parse("g(2)"))),              // depends on 70
        (90, Some(parse("g := 5"))),            // redefines g as variable
        (100, Some(parse("g + 1"))),            // depends on 90, not 70
    ];
    let index = DependencyIndex::build(&regions);
    assert_eq!(index.order, vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100]);
    assert!(index.unresolved.contains_key(&10));
    assert!(index.dependencies[&10].is_empty());
    assert_eq!(index.dependencies[&20], BTreeSet::from([10]));
    assert_eq!(index.redefinitions.get("x"), Some(&vec![20]));
    assert_eq!(index.dependencies[&40], BTreeSet::from([30]));
    assert!(!index.unresolved.contains_key(&40));
    assert_eq!(index.dependencies[&60], BTreeSet::from([50]));
    assert!(!index.unresolved.contains_key(&60));
    assert_eq!(index.dependencies[&80], BTreeSet::from([70]));
    assert_eq!(index.dependencies[&100], BTreeSet::from([90]));
    assert_eq!(index.redefinitions.get("g"), Some(&vec![90]));

    // transitive_dependents respects include_roots and ignores unknown roots.
    assert_eq!(
        index.transitive_dependents([10, 9999], false),
        BTreeSet::from([20])
    );
    assert_eq!(
        index.transitive_dependents([10, 9999], true),
        BTreeSet::from([10, 20])
    );
}

/// Isolated spec-discrepancy reproducer:
/// `docs/specs/core-value-eval.md` (lines 121-125) and
/// `crates/mathcrab-core/src/eval.rs` (line 535, PR #61) define `cbrt` as a
/// core builtin function, and `crates/mathcrab-app/src/dependency.rs` (lines
/// 91, 247-298) documents `is_builtin_function` as covering builtin callables
/// so `DependencyIndex::unresolved` only contains non-builtin references.
/// Currently `is_builtin_function("cbrt")` returns `false` and `cbrt(8)` is
/// reported as unresolved.
#[test]
fn dependency_recognizes_core_builtin_cbrt() {
    assert!(
        is_builtin_function("cbrt"),
        "core builtin `cbrt` must be recognized by dependency::is_builtin_function"
    );
    assert!(
        is_builtin_function("CBRT"),
        "builtin lookup must be ASCII case-insensitive for `cbrt`"
    );
    let index = DependencyIndex::build(&[(0, Some(parse("cbrt(8)")))]);
    assert!(
        !index.unresolved.contains_key(&0),
        "`cbrt(8)` should not be flagged as unresolved: {:?}",
        index.unresolved.get(&0)
    );
}

#[test]
fn dependency_recognizes_solver_builtins_and_ctol() {
    assert!(is_builtin_constant_or_unit("CTOL"));
    for func in [
        "root",
        "ROOT",
        "polyroots",
        "polyroots_0",
        "polyroots_1",
        "polyroots_2",
        "rkfixed",
        "rkadapt",
        "Rkadapt",
        "adams",
        "Adams",
        "radau",
        "Radau",
        "stiffb",
        "Stiffb",
        "sbval",
        "odesolve",
        "Odesolve",
    ] {
        assert!(is_builtin_function(func), "expected solver builtin: {func}");
    }
    assert!(!is_builtin_function("not_a_solver_builtin"));

    let regions = vec![
        (0, Some(parse("D(x, y) := -y"))),
        (1, Some(parse("f(x) := x^2 - 2"))),
        (2, Some(parse("CTOL := 1e-6"))),
        (3, Some(parse("r := root(f, 1, 0, 2)"))),
        (4, Some(parse("p := polyroots([-6, 11, -6, 1])"))),
        (5, Some(parse("s := rkfixed(1, 0, 1, 10, D)"))),
        (6, Some(parse("a := Rkadapt(1, 0, 1, 10, D)"))),
        (7, Some(parse("i := Adams(1, 0, 1, 10, D)"))),
        (8, Some(parse("u := Radau(1, 0, 1, 10, D)"))),
        (9, Some(parse("b := Stiffb(1, 0, 1, 10, D, D)"))),
        (10, Some(parse("o := Odesolve(1, 0, 1, 10, D)"))),
    ];
    let index = DependencyIndex::build(&regions);
    for (region, unresolved) in &index.unresolved {
        assert!(
            unresolved.is_empty(),
            "solver region {region} has unresolved references: {unresolved:?}"
        );
    }
    assert_eq!(index.dependencies.get(&3), Some(&BTreeSet::from([1])));
    assert_eq!(index.dependencies.get(&5), Some(&BTreeSet::from([0])));
}

#[test]
fn dependency_index_from_edges_cycles_self_edges_and_deterministic_plan() {
    // Self edges are ignored and do not trigger cycle detection.
    let self_only = DependencyIndex::from_edges(
        [1, 1, 2],
        BTreeMap::from([(1, BTreeSet::from([1])), (2, BTreeSet::from([1, 2]))]),
    );
    assert!(!self_only.has_cycles());
    assert_eq!(self_only.order, vec![1, 2]);
    assert_eq!(self_only.plan(), vec![1, 2]);

    // Undeclared dependency nodes are added deterministically; diamond DAG tie-breaks by order.
    let diamond = DependencyIndex::from_edges(
        [10, 30, 20, 40],
        BTreeMap::from([
            (30, BTreeSet::from([10])),
            (20, BTreeSet::from([10])),
            (40, BTreeSet::from([20, 30, 5])),
        ]),
    );
    assert!(!diamond.has_cycles());
    assert!(diamond.order.contains(&5));
    let plan = diamond.plan();
    let pos = |id: u64| plan.iter().position(|x| *x == id).unwrap();
    assert!(pos(10) < pos(30));
    assert!(pos(10) < pos(20));
    assert!(
        pos(30) < pos(20),
        "reading-order tie-break preserves 30 before 20"
    );
    assert!(pos(20) < pos(40));
    assert!(pos(30) < pos(40));
    assert!(pos(5) < pos(40));

    // Multiple disjoint cycles plus downstream node produce deterministic components and finite plan.
    let cyclic = DependencyIndex::from_edges(
        [0, 1, 2, 3, 4, 5],
        BTreeMap::from([
            (0, BTreeSet::from([1])),
            (1, BTreeSet::from([0])),
            (2, BTreeSet::from([0])), // downstream of cycle {0, 1}
            (3, BTreeSet::from([4])),
            (4, BTreeSet::from([3])),
            (5, BTreeSet::new()),
        ]),
    );
    assert!(cyclic.has_cycles());
    assert_eq!(cyclic.cycles, vec![vec![0, 1, 2], vec![3, 4]]);
    let plan = cyclic.plan();
    assert_eq!(plan.len(), 6);
    assert_eq!(plan[0], 5, "acyclic node emitted first");
    assert_eq!(
        plan.iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([0, 1, 2, 3, 4, 5])
    );
}

#[test]
fn dependency_extraction_deep_nonrecursive_and_max_expr_nodes_truncation() {
    // Deep nesting (10,000 Unary Negs) must not stack-overflow or truncate.
    let mut deep = Expr::Ident("leaf".into());
    for _ in 0..10_000 {
        deep = Expr::Neg(Box::new(deep));
    }
    let syms = extract_statement_symbols(1, &Statement::Evaluate(deep));
    assert!(!syms.truncated);
    assert_eq!(
        syms.free_references,
        vec![SymbolRef {
            name: "leaf".into(),
            kind: SymbolKind::Variable,
        }]
    );

    // Exceeding MAX_EXPR_NODES stops cleanly with `truncated = true`.
    let elements = vec![Expr::Number(1.0); MAX_EXPR_NODES + 5];
    let huge = Expr::Vector(elements);
    let huge_syms = extract_statement_symbols(2, &Statement::Evaluate(huge));
    assert!(huge_syms.truncated);
}

// ============================================================================
// 4. Recalc: RegionState, RegionSpec, IncrementalEngine, and randomized checks
// ============================================================================

#[test]
fn region_state_labels_and_predicates_exhaustive() {
    let cases = [
        (RegionState::NotRun, "not run", false, false, false, false),
        (RegionState::Empty, "empty", false, false, false, false),
        (RegionState::Ok, "ok", true, false, false, false),
        (RegionState::Stale, "stale", false, true, false, false),
        (RegionState::Pending, "pending", false, true, true, false),
        (RegionState::Error, "error", false, false, false, true),
    ];
    for (state, label, is_ok, is_stale, is_pending, is_error) in cases {
        assert_eq!(state.as_str(), label);
        assert_eq!(state.is_ok(), is_ok, "{state:?}.is_ok()");
        assert_eq!(state.is_stale(), is_stale, "{state:?}.is_stale()");
        assert_eq!(state.is_pending(), is_pending, "{state:?}.is_pending()");
        assert_eq!(state.is_error(), is_error, "{state:?}.is_error()");
    }
}

#[test]
fn region_spec_revisions_whitespace_cache_hit_and_duplicate_ids() {
    let mut engine = IncrementalEngine::new();
    let specs = vec![
        valid_spec(0, "x := 2"),
        valid_spec(0, "x := 999"), // duplicate id ignored by normalize_specs
        valid_spec(1, "x + 3"),
    ];
    engine.sync(&specs);
    assert_eq!(engine.specs().len(), 2);
    assert_eq!(engine.evaluation(0).unwrap().source_revision, 1);
    assert_eq!(engine.evaluation(0).unwrap().defines, vec!["x".to_string()]);
    assert_eq!(engine.evaluation(1).unwrap().uses, vec!["x".to_string()]);
    assert_eq!(
        sig(&engine.evaluation(1).unwrap()),
        "ok|false|false|value:5"
    );
    assert_eq!(engine.evaluation_count(0), 1);
    assert_eq!(engine.evaluation_count(1), 1);

    // Whitespace-only source change increments source_revision without re-evaluating AST.
    let ws_edited = vec![valid_spec(0, "x   :=   2"), valid_spec(1, "x + 3")];
    let report = engine.sync(&ws_edited);
    assert!(report.dirty.is_empty());
    assert!(report.evaluated.is_empty());
    assert_eq!(engine.evaluation(0).unwrap().source_revision, 2);
    assert_eq!(engine.evaluation(1).unwrap().source_revision, 1);
    assert_eq!(engine.evaluation_count(0), 1);
    assert_eq!(engine.evaluation_count(1), 1);
}

#[test]
fn region_evaluation_outcome_signature_covers_value_shapes_and_ignores_captures() {
    let opts = FormatOptions::default();

    // Two functions with different captured maps yield the same outcome_signature.
    let mut cap_a = std::collections::HashMap::new();
    cap_a.insert("a".to_string(), Value::Number(Number::Real(1.0)));
    let mut cap_b = std::collections::HashMap::new();
    cap_b.insert("b".to_string(), Value::Number(Number::Real(99.0)));

    let fn_a = FunctionValue::new(
        Some("f".into()),
        vec!["x".into(), "y".into()],
        Arc::new(Expr::Ident("x".into())),
        Arc::new(cap_a),
    );
    let fn_b = FunctionValue::new(
        Some("f".into()),
        vec!["x".into(), "y".into()],
        Arc::new(Expr::Ident("x".into())),
        Arc::new(cap_b),
    );
    let eval_fn_a = RegionEvaluation {
        region_id: 0,
        state: RegionState::Ok,
        parse_invalid: false,
        stale_dependency: false,
        result: Some(Ok(Value::Function(Arc::new(fn_a)))),
        solution: None,
        source_revision: 1,
        uses: Vec::new(),
        defines: vec!["f".into()],
    };
    let eval_fn_b = RegionEvaluation {
        result: Some(Ok(Value::Function(Arc::new(fn_b)))),
        ..eval_fn_a.clone()
    };
    assert_eq!(
        eval_fn_a.outcome_signature(&opts),
        "ok|false|false|fn:f(x,y)"
    );
    assert_eq!(
        eval_fn_a.outcome_signature(&opts),
        eval_fn_b.outcome_signature(&opts)
    );

    // Anonymous function value.
    let anon = FunctionValue::new(
        None,
        vec!["t".into()],
        Arc::new(Expr::Ident("t".into())),
        Arc::new(std::collections::HashMap::new()),
    );
    let eval_anon = RegionEvaluation {
        result: Some(Ok(Value::Function(Arc::new(anon)))),
        ..eval_fn_a.clone()
    };
    assert_eq!(eval_anon.outcome_signature(&opts), "ok|false|false|fn:(t)");

    // Value::Error, Err(EvalError), Value::Undefined, and None payload.
    let eval_val_err = RegionEvaluation {
        state: RegionState::Error,
        result: Some(Ok(Value::Error(Box::new(EvalError::DivisionByZero)))),
        ..eval_fn_a.clone()
    };
    let eval_err = RegionEvaluation {
        state: RegionState::Error,
        result: Some(Err(EvalError::DivisionByZero)),
        ..eval_fn_a.clone()
    };
    assert_eq!(
        eval_val_err.outcome_signature(&opts),
        eval_err.outcome_signature(&opts)
    );
    assert!(
        eval_err
            .outcome_signature(&opts)
            .starts_with("error|false|false|error:")
    );

    let eval_none = RegionEvaluation {
        state: RegionState::Empty,
        result: None,
        ..eval_fn_a
    };
    assert_eq!(eval_none.outcome_signature(&opts), "empty|false|false|none");
}

#[test]
fn incremental_engine_upsert_move_set_order_and_invalid_transitions() {
    let mut engine = IncrementalEngine::new();
    engine.upsert_region(valid_spec(0, "a := 2"));
    engine.upsert_region(valid_spec(1, "b := a + 1"));
    engine.upsert_region(valid_spec(2, "b * 2"));
    engine.upsert_region(valid_spec(3, "10 + 5"));
    assert_eq!(engine.evaluation_plan(), vec![0, 1, 2, 3]);
    assert_eq!(
        sig(&engine.evaluation(2).unwrap()),
        "ok|false|false|value:6"
    );

    // In-place upsert updates `a` and transitive dependents only.
    let report = engine.upsert_region(valid_spec(0, "a := 4"));
    assert_eq!(report.evaluated, vec![0, 1, 2]);
    assert_eq!(engine.evaluation_count(3), 1);

    // Transitive stale propagation across 3 hops (0 -> 1 -> 2), unrelated 3 stays Ok.
    let report = engine.upsert_region(RegionSpec::invalid_math(0, "a :=", Some(parse("a := 4"))));
    assert_eq!(report.stale, vec![0, 1, 2]);
    assert_eq!(engine.state(0), Some(RegionState::Stale));
    assert_eq!(engine.state(1), Some(RegionState::Stale));
    assert_eq!(engine.state(2), Some(RegionState::Stale));
    assert_eq!(engine.state(3), Some(RegionState::Ok));
    assert!(!engine.evaluation(0).unwrap().stale_dependency);
    assert!(engine.evaluation(1).unwrap().stale_dependency);
    assert!(engine.evaluation(2).unwrap().stale_dependency);
    assert!(!engine.evaluation(3).unwrap().stale_dependency);
    assert_matches_full(&engine, "transitive stale");

    // Transition to parse-invalid WITHOUT last_valid clears cached value and errors dependents.
    engine.upsert_region(RegionSpec::invalid_math(0, "???", None));
    assert_eq!(engine.state(0), Some(RegionState::Error));
    assert!(engine.raw_result(0).is_none());
    assert_eq!(engine.state(1), Some(RegionState::Error));
    assert_matches_full(&engine, "invalid without last_valid");

    // Transition invalid(None) -> empty_math -> text -> valid_math.
    engine.upsert_region(RegionSpec::empty_math(0, "  "));
    assert_eq!(engine.state(0), Some(RegionState::Empty));
    assert_matches_full(&engine, "empty_math");

    engine.upsert_region(RegionSpec::text(0, "comment"));
    assert_eq!(engine.state(0), Some(RegionState::Empty));
    assert_matches_full(&engine, "text");

    engine.upsert_region(valid_spec(0, "a := 7"));
    assert_eq!(engine.state(0), Some(RegionState::Ok));
    assert_eq!(
        sig(&engine.evaluation(2).unwrap()),
        "ok|false|false|value:16"
    );
    assert_matches_full(&engine, "recovered to valid");

    // Clamped move_region, missing move/remove, and malformed set_order are safe no-ops.
    let before = engine.last_report().clone();
    assert_eq!(engine.move_region(999, 0), before);
    assert_eq!(engine.set_order(&[0, 1, 2, 999]), before);
    assert_eq!(engine.set_order(&[0, 0, 1, 2]), before);
    assert_eq!(engine.set_order(&[0, 1]), before);

    engine.move_region(0, 999); // clamps to end
    assert_eq!(
        engine.specs().iter().map(|s| s.id).collect::<Vec<_>>(),
        vec![1, 2, 3, 0]
    );
    assert_matches_full(&engine, "clamped move");

    let remove_missing = engine.remove_region(999);
    assert!(remove_missing.removed.is_empty());
    assert_matches_full(&engine, "remove missing");
}

#[test]
fn incremental_engine_cancel_recovers_on_next_sync_and_double_apply_is_noop() {
    let mut engine = IncrementalEngine::new();
    let initial = vec![valid_spec(0, "x := 2"), valid_spec(1, "x + 5")];
    engine.sync(&initial);

    // Stage an edit + a brand-new region, then cancel before applying.
    let staged = vec![
        valid_spec(0, "x := 9"),
        valid_spec(1, "x + 5"),
        valid_spec(2, "x * 2"),
    ];
    engine.prepare_snapshot(&staged);
    assert!(engine.has_pending());
    let job = engine.take_job().expect("pending job");
    let completion = run_eval_job(job);
    assert!(completion.is_current(engine.generation()));

    let gen_before_cancel = engine.generation();
    engine.cancel_pending();
    assert!(engine.generation() > gen_before_cancel);
    assert!(!engine.has_pending());
    assert!(engine.take_job().is_none());
    assert!(!completion.is_current(engine.generation()));
    assert!(!engine.apply_completion(completion));
    // Cached regions stay Stale; brand-new region without prior cache stays Pending.
    assert_eq!(engine.state(0), Some(RegionState::Stale));
    assert_eq!(engine.state(1), Some(RegionState::Stale));
    assert_eq!(engine.state(2), Some(RegionState::Pending));

    // Re-syncing the exact same specs recovers all cancelled (`outdated`) regions!
    let recovered = engine.sync(&staged);
    assert_eq!(recovered.evaluated, vec![0, 1, 2]);
    assert_eq!(
        sig(&engine.evaluation(1).unwrap()),
        "ok|false|false|value:14"
    );
    assert_eq!(
        sig(&engine.evaluation(2).unwrap()),
        "ok|false|false|value:18"
    );
    assert_matches_full(&engine, "recovered after cancel");

    // Applying the same current completion twice succeeds once and returns false the second time.
    let edited = vec![
        valid_spec(0, "x := 3"),
        valid_spec(1, "x + 5"),
        valid_spec(2, "x * 2"),
    ];
    engine.prepare_snapshot(&edited);
    let job = engine.take_job().expect("job for double apply");
    let completion = run_eval_job(job);
    assert!(engine.apply_completion(completion.clone()));
    assert!(!engine.apply_completion(completion));
    assert_eq!(engine.evaluations(), engine.evaluations_snapshot());
    assert_matches_full(&engine, "after apply_completion");

    // Reset clears entries/counts and advances generation.
    let gen_before_reset = engine.generation();
    engine.reset();
    assert!(engine.generation() > gen_before_reset);
    assert_eq!(engine.total_evaluation_count(), 0);
    assert!(engine.specs().is_empty());
}

#[test]
fn randomized_multi_seed_incremental_and_async_jobs_match_full_recompute() {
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

    // Templates exercise variables, lexical function captures, vectors, matrices,
    // ranges, units, and redefinitions across valid/invalid/empty/text transitions.
    // Note: failing redefinitions (`x := 1 / 0` over an earlier `x`) are isolated
    // in `incremental_recomputes_dependent_after_failed_redefinition_matches_full`.
    let templates = [
        "a := {n}",
        "b := a + {n}",
        "c := b * 2 - a",
        "f(x) := x * a + {n}",
        "f({n})",
        "v := [a, b, {n}]",
        "v[1] + {n}",
        "r := 1..{n}",
        "sum(r)",
        "M := [a, {n}; 1, 2]",
        "M[0, 1] + a",
        "{n} m + 2 m",
        "a + b + c",
    ];

    for seed in [
        0x1111_2222_3333u64,
        0xdead_beef_9001u64,
        0xc0ff_ee00_0042u64,
    ] {
        let mut rng = Rng(seed);
        let mut engine = IncrementalEngine::new();
        let mut last_valid: BTreeMap<u64, Statement> = BTreeMap::new();
        let mut next_id = 0u64;

        let mut initial = Vec::new();
        for src in [
            "a := 2",
            "b := a + 1",
            "f(x) := x + a",
            "f(3)",
            "v := [a, b]",
            "v[0] + v[1]",
        ] {
            let stmt = parse(src);
            last_valid.insert(next_id, stmt.clone());
            initial.push(RegionSpec::math(next_id, src, stmt));
            next_id += 1;
        }
        initial.push(RegionSpec::text(next_id, "header"));
        next_id += 1;
        engine.sync(&initial);
        assert_matches_full(&engine, &format!("seed {seed:#x} initial"));

        for step in 0..80 {
            let current = engine.specs();
            match rng.pick(8) {
                0..=2 => {
                    // Edit an existing region (text edits stay text; math edits cover
                    // valid / invalid-with-last / invalid-none / empty). Direct
                    // math->text transitions are isolated in
                    // `math_to_text_transition_clears_cached_result_matching_full_recompute`.
                    let target = &current[rng.pick(current.len())];
                    let id = target.id;
                    let new_spec = if target.is_text {
                        RegionSpec::text(id, format!("note {step}"))
                    } else {
                        match rng.pick(10) {
                            0 => RegionSpec::empty_math(id, " "),
                            1 => RegionSpec::invalid_math(id, "1 +", last_valid.get(&id).cloned()),
                            2 => RegionSpec::invalid_math(id, "bad :=", None),
                            _ => {
                                let n = rng.pick(6) + 1;
                                let src = templates[rng.pick(templates.len())]
                                    .replace("{n}", &n.to_string());
                                let stmt = parse(&src);
                                last_valid.insert(id, stmt.clone());
                                RegionSpec::math(id, src, stmt)
                            }
                        }
                    };
                    if rng.pick(2) == 0 {
                        engine.upsert_region(new_spec);
                    } else {
                        let mut next = current.clone();
                        let idx = next.iter().position(|s| s.id == id).unwrap();
                        next[idx] = new_spec;
                        engine.prepare_snapshot(&next);
                        if let Some(job) = engine.take_job() {
                            let completion = run_eval_job(job);
                            assert!(engine.apply_completion(completion));
                        }
                    }
                }
                3 => {
                    // Move region to random index.
                    if current.len() > 1 {
                        let id = current[rng.pick(current.len())].id;
                        let to = rng.pick(current.len());
                        engine.move_region(id, to);
                    }
                }
                4 => {
                    // Permute full order with set_order.
                    if current.len() > 2 {
                        let mut ids: Vec<u64> = current.iter().map(|s| s.id).collect();
                        let i = rng.pick(ids.len());
                        let j = rng.pick(ids.len());
                        ids.swap(i, j);
                        engine.set_order(&ids);
                    }
                }
                5 => {
                    // Delete a region while keeping at least 3.
                    if current.len() > 3 {
                        let id = current[rng.pick(current.len())].id;
                        engine.remove_region(id);
                        last_valid.remove(&id);
                    }
                }
                6 => {
                    // Stage + cancel + recover on next sync.
                    let n = rng.pick(6) + 1;
                    let src = templates[rng.pick(templates.len())].replace("{n}", &n.to_string());
                    let stmt = parse(&src);
                    let id = next_id;
                    next_id += 1;
                    last_valid.insert(id, stmt.clone());
                    let mut next = current.clone();
                    next.push(RegionSpec::math(id, src, stmt));
                    engine.prepare_snapshot(&next);
                    engine.cancel_pending();
                    engine.sync(&next);
                }
                _ => {
                    // Append new region up to 24 regions.
                    if current.len() < 24 {
                        let n = rng.pick(6) + 1;
                        let src =
                            templates[rng.pick(templates.len())].replace("{n}", &n.to_string());
                        let stmt = parse(&src);
                        let id = next_id;
                        next_id += 1;
                        last_valid.insert(id, stmt.clone());
                        engine.upsert_region(RegionSpec::math(id, src, stmt));
                    }
                }
            }
            assert_matches_full(&engine, &format!("seed {seed:#x} step {step}"));
        }
    }
}

/// Isolated spec-discrepancy reproducer:
/// `docs/specs/app.md` (lines 54-59) requires `IncrementalEngine` outcome
/// signatures/states to match `full_recompute` across edits, with errors
/// attaching without stopping unrelated regions.
///
/// When region 0 defines `x := 2`, region 1 attempts a failing redefinition
/// `x := 1 / 0` (`Err(DivisionByZero)` leaves `x = 2` in `Environment`), and
/// region 2 computes `x + 1` (= 3), editing region 0 to `x := 10` leaves
/// region 2 cached at `3` in `IncrementalEngine` because `DependencyIndex`
/// statically links region 2 only to region 1, whereas `full_recompute`
/// produces `11`.
#[test]
fn incremental_recomputes_dependent_after_failed_redefinition_matches_full() {
    let initial = vec![
        valid_spec(0, "x := 2"),
        valid_spec(1, "x := 1 / 0"),
        valid_spec(2, "x + 1"),
    ];
    let mut engine = IncrementalEngine::new();
    engine.sync(&initial);
    assert_eq!(
        sig(&engine.evaluation(2).unwrap()),
        "ok|false|false|value:3"
    );

    let edited = vec![
        valid_spec(0, "x := 10"),
        valid_spec(1, "x := 1 / 0"),
        valid_spec(2, "x + 1"),
    ];
    engine.sync(&edited);

    let full = full_recompute(&edited);
    assert_eq!(sig(&full[&2]), "ok|false|false|value:11");
    assert_eq!(
        sig(&engine.evaluation(2).unwrap()),
        sig(&full[&2]),
        "incremental result for region 2 must match full_recompute after editing earlier binding behind a failing redefinition"
    );
}

/// Isolated spec-discrepancy reproducer:
/// `docs/specs/app.md` (lines 51-59) specifies that text regions perform no
/// evaluation and `IncrementalEngine` outcome signatures match `full_recompute`.
///
/// When an already-evaluated math region (`result = Some(Ok(4))`) is replaced
/// directly with `RegionSpec::text(id, ...)`, `recalc.rs` (line 465) gates
/// `entry.result = None` behind `if !entry.spec.is_text && entry.spec.statement.is_none()`,
/// leaving the stale math `result` cached on the text region (`"empty|false|false|value:4"`)
/// whereas `full_recompute` yields `None` (`"empty|false|false|none"`).
#[test]
fn math_to_text_transition_clears_cached_result_matching_full_recompute() {
    let mut engine = IncrementalEngine::new();
    engine.sync(&[valid_spec(0, "2 + 2")]);
    assert_eq!(
        sig(&engine.evaluation(0).unwrap()),
        "ok|false|false|value:4"
    );

    let text_specs = vec![RegionSpec::text(0, "converted to note")];
    engine.sync(&text_specs);
    let full = full_recompute(&text_specs);
    assert_eq!(sig(&full[&0]), "empty|false|false|none");
    assert_eq!(
        sig(&engine.evaluation(0).unwrap()),
        sig(&full[&0]),
        "direct math -> text transition must clear cached math result"
    );
}

// ============================================================================
// 5. Scheduler: Virtual time, debounce boundaries, caps, FIFO flush, threads
// ============================================================================

#[test]
fn scheduler_constants_default_zero_debounce_and_edge_timestamps() {
    assert_eq!(DEFAULT_DEBOUNCE_MS, 75);
    assert_eq!(MAX_QUEUED_JOBS, 8);
    assert_eq!(MAX_PENDING_REGIONS, 4096);

    let mut scheduler = DebouncedScheduler::default();
    assert_eq!(scheduler.debounce_ms(), DEFAULT_DEBOUNCE_MS);
    assert_eq!(scheduler.generation(), 0);
    assert_eq!(scheduler.now_ms(), 0);
    assert!(!scheduler.is_pending());
    assert_eq!(scheduler.pending_region_count(), 0);
    assert_eq!(scheduler.queued_job_count(), 0);
    assert_eq!(scheduler.next_deadline_ms(), None);
    assert!(scheduler.is_current(0));

    // Empty edit iterator on idle scheduler bumps generation without scheduling work.
    let g1 = scheduler.note_edit(std::iter::empty(), 100);
    assert_eq!(g1, 1);
    assert_eq!(scheduler.now_ms(), 100);
    assert!(!scheduler.is_pending());
    assert_eq!(scheduler.next_deadline_ms(), None);

    // Duplicate region ids deduplicate and sort deterministically.
    let g2 = scheduler.note_edit([9, 2, 9, 5, 2], 200);
    assert_eq!(g2, 2);
    assert_eq!(scheduler.pending_region_count(), 3);
    assert_eq!(scheduler.next_deadline_ms(), Some(275));

    // Empty edit while already pending bumps generation and extends deadline.
    let g3 = scheduler.note_edit(std::iter::empty(), 250);
    assert_eq!(g3, 3);
    assert_eq!(scheduler.next_deadline_ms(), Some(325));

    // Non-monotonic timestamp does not trigger early or panic.
    scheduler.advance_to(100);
    assert_eq!(scheduler.queued_job_count(), 0);

    let job = scheduler.poll_ready(325).expect("job at extended deadline");
    assert_eq!(job.generation, g3);
    assert_eq!(job.regions, vec![2, 5, 9]);
    assert!(job.is_current(g3));
    assert!(!job.is_current(g2));

    // Zero debounce fires immediately at the same timestamp.
    let mut zero = DebouncedScheduler::new(0);
    let g0 = zero.note_edit([7], 500);
    assert_eq!(zero.next_deadline_ms(), Some(500));
    let job = zero.poll_ready(500).expect("immediate zero-debounce job");
    assert_eq!(job.generation, g0);
    assert_eq!(job.regions, vec![7]);

    // u64::MAX timestamp saturates cleanly without overflow.
    let mut max_ts = DebouncedScheduler::new(75);
    max_ts.note_edit([1], u64::MAX - 10);
    assert_eq!(max_ts.next_deadline_ms(), Some(u64::MAX));
    let job = max_ts.poll_ready(u64::MAX).expect("saturated deadline job");
    assert_eq!(job.regions, vec![1]);
}

#[test]
fn scheduler_flush_fifo_ordering_caps_and_idle_cancel() {
    let mut scheduler = DebouncedScheduler::new(50);

    // Enqueue one ready job via advance_to, then queue a pending edit and flush_now:
    // flush_now pushes pending to the back and pops the oldest ready job (FIFO).
    let g1 = scheduler.note_edit([1], 0);
    scheduler.advance_to(50);
    let g2 = scheduler.note_edit([2], 60);
    assert_eq!(scheduler.queued_job_count(), 1);
    assert!(scheduler.is_pending());

    let first = scheduler.flush_now(65).expect("oldest ready job first");
    assert_eq!(first.generation, g1);
    assert_eq!(first.regions, vec![1]);
    assert!(!scheduler.is_pending());
    assert_eq!(scheduler.queued_job_count(), 1);

    let second = scheduler.poll_ready(65).expect("flushed job second");
    assert_eq!(second.generation, g2);
    assert_eq!(second.regions, vec![2]);
    assert_eq!(scheduler.queued_job_count(), 0);

    // Cancel when idle still bumps generation so previous job is no longer current.
    let cancelled = scheduler.cancel();
    assert!(cancelled > g2);
    assert!(!scheduler.is_current(g2));
    assert!(!second.is_current(cancelled));

    // Pending region cap ignores excess ids deterministically even across multiple edits.
    let mut capped = DebouncedScheduler::new(10);
    capped.note_edit(0..(MAX_PENDING_REGIONS as u64), 0);
    assert_eq!(capped.pending_region_count(), MAX_PENDING_REGIONS);
    capped.note_edit([999_999, 1_000_000], 5);
    assert_eq!(capped.pending_region_count(), MAX_PENDING_REGIONS);
    let job = capped.flush_now(6).expect("capped flush");
    assert_eq!(job.regions.len(), MAX_PENDING_REGIONS);
    assert!(!job.regions.contains(&999_999));
}

#[test]
fn scheduler_and_background_eval_job_pipeline_discards_stale_and_publishes_current() {
    let mut scheduler = DebouncedScheduler::new(DEFAULT_DEBOUNCE_MS);
    let mut engine = IncrementalEngine::new();
    let initial = vec![
        valid_spec(0, "x := 2"),
        valid_spec(1, "y := x * 10"),
        valid_spec(2, "100 + 1"),
    ];
    engine.sync(&initial);

    // Edit 1 arrives at t=100; debounce expires at t=175 -> spawn worker thread.
    let edit1 = vec![
        valid_spec(0, "x := 4"),
        valid_spec(1, "y := x * 10"),
        valid_spec(2, "100 + 1"),
    ];
    let rep1 = engine.prepare_snapshot(&edit1);
    let sgen1 = scheduler.note_edit(rep1.dirty.iter().copied(), 100);
    let req1 = scheduler.poll_ready(175).expect("first debounced request");
    assert_eq!(req1.generation, sgen1);
    assert_eq!(req1.regions, vec![0, 1]);
    let handle1 = spawn_eval_job(engine.take_job().expect("first engine job"));

    // Before edit 1's completion is applied, edit 2 arrives at t=180 and flushes.
    let edit2 = vec![
        valid_spec(0, "x := 8"),
        valid_spec(1, "y := x * 10"),
        valid_spec(2, "100 + 1"),
    ];
    let rep2 = engine.prepare_snapshot(&edit2);
    let sgen2 = scheduler.note_edit(rep2.dirty.iter().copied(), 180);
    let req2 = scheduler.flush_now(181).expect("flushed second request");
    assert!(req2.is_current(sgen2));
    assert!(!req1.is_current(sgen2));
    let handle2 = spawn_eval_job(engine.take_job().expect("second engine job"));

    let completion1 = handle1.join().expect("worker 1 join");
    let completion2 = handle2.join().expect("worker 2 join");

    // Stale completion from worker 1 is discarded; current completion from worker 2 publishes.
    assert!(!engine.apply_completion(completion1));
    assert!(engine.has_pending());
    assert!(engine.apply_completion(completion2));
    assert!(!engine.has_pending());
    assert_eq!(
        sig(&engine.evaluation(1).unwrap()),
        "ok|false|false|value:80"
    );
    assert_eq!(
        engine.evaluation_count(2),
        1,
        "unrelated region never re-evaluated"
    );
    assert_matches_full(&engine, "background pipeline final");
}
