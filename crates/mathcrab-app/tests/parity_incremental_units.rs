//! WP-44 incremental-vs-full recalculation parity (programs, areas, embedded
//! math, plots, controls), worksheet ORIGIN 0/1 parity, and SI/USCS/CGS unit
//! system switching.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use mathcrab_app::app::MathcrabApp;
use mathcrab_app::calculation::UnitSystemSetting;
use mathcrab_app::controls::set_slider_value;
use mathcrab_app::document_regions::set_area_collapsed;
use mathcrab_app::domain::{
    EvalOutcome, RegionDisplayKind, evaluate_worksheet, evaluate_worksheet_with_engine,
    region_specs,
};
use mathcrab_app::recalc::{IncrementalEngine, RegionEvaluation, full_recompute_with_settings};
use mathcrab_app::session::EditorSession;
use mathcrab_app::startup::StartupOptions;
use mathcrab_core::{Dimension, FormatOptions, Statement, Value};
use mathcrab_document::{
    Area, CalculationSettings, ControlKind, ControlRegion, InlineNode, Page, Paragraph,
    ParagraphStyle, PlotRegion, Position, Region, RegionKind, RichTextDocument, Settings, Size,
    SliderOrientation, UnitSystem, Worksheet, from_mcrab_str, to_mcrab_string,
};
use mathcrab_parser::parse_statement;
use mathcrab_plot::{AxisSpec, TraceSpec};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-parity-incremental-{}-{label}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn parse(src: &str) -> Statement {
    parse_statement(src).unwrap_or_else(|error| panic!("parse {src:?}: {error}"))
}

fn math(src: &str) -> RegionKind {
    RegionKind::Math(parse(src))
}

fn child_region(worksheet: &mut Worksheet, pos: Position, kind: RegionKind) -> Region {
    let id = worksheet.allocate_region_id().expect("child id");
    Region {
        id,
        pos,
        kind,
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: mathcrab_document::MathFormat::default(),
        tag: None,
    }
}

struct EngineFixture {
    worksheet: Worksheet,
    x_id: u64,
    sum_fn_id: u64,
    control_id: u64,
    area_id: u64,
    math_child_id: u64,
    embedded_id: u64,
    plot_fn_id: u64,
    plot_id: u64,
}

fn fixture() -> EngineFixture {
    let mut ws = Worksheet::new("Incremental parity");
    ws.pages = vec![Page::default()];
    ws.settings = Settings::default();
    ws.calculation = CalculationSettings::default();

    let x_id = ws.add(Position { x: 36.0, y: 36.0 }, math("x := 2"));
    ws.add(Position { x: 260.0, y: 36.0 }, math("gain := 3"));
    let sum_fn_id = ws.add(
        Position { x: 36.0, y: 66.0 },
        math("sum_to(n) := { s <- 0; for k in 1..n { s <- s + k }; s }"),
    );
    ws.add(Position { x: 36.0, y: 96.0 }, math("prog := sum_to(4)"));
    ws.add(Position { x: 36.0, y: 126.0 }, math("prog_x := sum_to(x)"));
    let control_id = ws.add(
        Position { x: 36.0, y: 160.0 },
        RegionKind::Control(ControlRegion {
            variable: "gain".into(),
            label: "Gain".into(),
            hide_name: false,
            kind: ControlKind::Slider {
                min: 1.0,
                max: 10.0,
                step: 1.0,
                orientation: SliderOrientation::Horizontal,
                value: 3.0,
                unit: None,
            },
        }),
    );
    ws.set_region_size(
        control_id,
        Some(Size {
            width: 240.0,
            height: 50.0,
        }),
    );

    let embedded_id = ws.allocate_region_id().expect("embedded id");
    let math_child = child_region(&mut ws, Position { x: 12.0, y: 8.0 }, math("z := x * gain"));
    let math_child_id = math_child.id;
    let rich_child = child_region(
        &mut ws,
        Position { x: 12.0, y: 40.0 },
        RegionKind::RichText(RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::plain_run("inline z + x = "),
                InlineNode::embedded_math(embedded_id, parse("z + x")),
            ],
        )])),
    );
    let area_id = ws.add(
        Position { x: 36.0, y: 230.0 },
        RegionKind::Area(Area {
            collapsed: false,
            show_border: true,
            height: 80.0,
            locked: false,
            protection_hash: None,
            children: vec![rich_child, math_child],
        }),
    );
    ws.set_region_size(
        area_id,
        Some(Size {
            width: 360.0,
            height: 80.0,
        }),
    );

    let plot_fn_id = ws.add(
        Position { x: 36.0, y: 340.0 },
        math("plot_fn(t) := x * gain + t"),
    );
    ws.add(
        Position { x: 320.0, y: 340.0 },
        math("plot_val := plot_fn(1)"),
    );
    let mut plot = PlotRegion::xy();
    plot.plot.title = "Incremental plot".into();
    plot.plot.x_axes = vec![
        AxisSpec::new()
            .with_range(0.0, 2.0)
            .with_tick_step(1.0)
            .with_label("t"),
    ];
    plot.plot.y_axes = vec![AxisSpec::new().with_label("y")];
    plot.plot.traces = vec![
        TraceSpec::function("plot_fn(t)")
            .with_name("plot_fn")
            .with_thickness(1.5),
    ];
    plot.x_expression = Some("t".into());
    plot.plot.legend.visible = false;
    let plot_id = ws.add(Position { x: 36.0, y: 380.0 }, RegionKind::Plot(plot));
    ws.set_region_size(
        plot_id,
        Some(Size {
            width: 260.0,
            height: 200.0,
        }),
    );

    EngineFixture {
        worksheet: ws,
        x_id,
        sum_fn_id,
        control_id,
        area_id,
        math_child_id,
        embedded_id,
        plot_fn_id,
        plot_id,
    }
}

fn evaluation_signatures(
    evaluations: &BTreeMap<u64, RegionEvaluation>,
    opts: &FormatOptions,
) -> BTreeMap<u64, String> {
    evaluations
        .iter()
        .map(|(id, evaluation)| (*id, evaluation.outcome_signature(opts)))
        .collect()
}

fn assert_incremental_matches_full(
    worksheet: &Worksheet,
    editor: &EditorSession,
    engine: &mut IncrementalEngine,
) -> Vec<mathcrab_app::domain::RegionDisplay> {
    let displays = evaluate_worksheet_with_engine(worksheet, editor, engine);
    let specs = region_specs(worksheet, Some(editor));
    let full = full_recompute_with_settings(&specs, worksheet.calculation);
    let incremental = engine.evaluations_snapshot();
    let opts = FormatOptions::default();
    assert_eq!(
        evaluation_signatures(&incremental, &opts),
        evaluation_signatures(&full, &opts),
        "incremental and full recalculation diverged"
    );
    for (id, evaluation) in &incremental {
        assert_eq!(
            evaluation.state, full[id].state,
            "state differs for region {id}"
        );
        assert!(!evaluation.state.is_error(), "region {id} error");
    }
    displays
}

fn numeric(engine: &IncrementalEngine, id: u64) -> f64 {
    let value = engine
        .evaluation(id)
        .and_then(|evaluation| evaluation.result.clone())
        .unwrap_or_else(|| panic!("missing evaluation for {id}"))
        .unwrap_or_else(|error| panic!("region {id} failed: {error}"));
    match value {
        Value::Number(number) => number.re(),
        other => panic!("expected real for {id}, got {other:?}"),
    }
}

fn plot_first_y(displays: &[mathcrab_app::domain::RegionDisplay], plot_id: u64) -> f64 {
    let display = displays
        .iter()
        .find(|display| display.id == plot_id)
        .expect("plot display");
    let RegionDisplayKind::Plot { render, .. } = &display.kind else {
        panic!("expected plot display");
    };
    assert!(render.is_ok(), "plot error: {:?}", render.error);
    let evaluated = render.evaluated.as_ref().expect("evaluated plot");
    evaluated.traces[0].segments[0][0].y
}

#[test]
fn incremental_and_full_recalculation_parity_with_programs_areas_embedded_math_plots_controls() {
    let mut fixture = fixture();
    let mut editor = EditorSession::from_worksheet(&fixture.worksheet);
    let mut engine = IncrementalEngine::new();
    let initial = assert_incremental_matches_full(&fixture.worksheet, &editor, &mut engine);
    assert_eq!(numeric(&engine, fixture.x_id), 2.0);
    assert_eq!(numeric(&engine, fixture.math_child_id), 6.0);
    assert_eq!(numeric(&engine, fixture.embedded_id), 8.0);
    assert_eq!(plot_first_y(&initial, fixture.plot_id), 6.0);
    let initial_plot = plot_first_y(&initial, fixture.plot_id);

    // Edit the upstream math region x := 2 -> x := 4 through the live editor.
    assert!(editor.open_region(&fixture.worksheet, fixture.x_id));
    assert!(editor.select_all());
    assert!(editor.insert_text("x := 4"));
    let sum_count_before = engine.evaluation_count(fixture.sum_fn_id);
    let after_edit = assert_incremental_matches_full(&fixture.worksheet, &editor, &mut engine);
    assert_eq!(
        engine.evaluation_count(fixture.sum_fn_id),
        sum_count_before,
        "independent program function should not be recomputed"
    );
    assert_eq!(numeric(&engine, fixture.math_child_id), 12.0);
    assert_eq!(numeric(&engine, fixture.embedded_id), 16.0);
    assert_eq!(
        numeric(&engine, engine_id(&fixture.worksheet, "prog_x")),
        10.0
    );
    assert_eq!(plot_first_y(&after_edit, fixture.plot_id), 12.0);
    assert_ne!(plot_first_y(&after_edit, fixture.plot_id), initial_plot);

    // Move the slider control gain 3 -> 5; dependents must update incrementally.
    assert!(set_slider_value(
        &mut fixture.worksheet,
        fixture.control_id,
        5.0
    ));
    let after_control = assert_incremental_matches_full(&fixture.worksheet, &editor, &mut engine);
    assert_eq!(numeric(&engine, fixture.math_child_id), 20.0);
    assert_eq!(numeric(&engine, fixture.embedded_id), 24.0);
    assert_eq!(
        numeric(&engine, engine_id(&fixture.worksheet, "plot_val")),
        21.0
    );
    assert_eq!(plot_first_y(&after_control, fixture.plot_id), 20.0);

    // Collapsing the area keeps its children evaluated and parity intact.
    assert!(set_area_collapsed(
        &mut fixture.worksheet,
        fixture.area_id,
        true
    ));
    let collapsed = assert_incremental_matches_full(&fixture.worksheet, &editor, &mut engine);
    assert_eq!(numeric(&engine, fixture.math_child_id), 20.0);
    assert_eq!(numeric(&engine, fixture.embedded_id), 24.0);
    assert_eq!(plot_first_y(&collapsed, fixture.plot_id), 20.0);
    assert!(fixture.worksheet.region(fixture.area_id).is_some());
    let _ = fixture.plot_fn_id;
}

fn engine_id(worksheet: &Worksheet, name: &str) -> u64 {
    worksheet
        .regions()
        .iter()
        .find_map(|region| match &region.kind {
            RegionKind::Math(Statement::Define { name: defined, .. }) if defined == name => {
                Some(region.id)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing definition {name}"))
}

#[test]
fn worksheet_origin_zero_and_one_parity() {
    let build = |origin: i32| {
        let mut ws = Worksheet::new("ORIGIN parity");
        ws.calculation = CalculationSettings {
            origin,
            ..CalculationSettings::default()
        };
        ws.add(Position { x: 36.0, y: 36.0 }, math("v := [10, 20, 30]"));
        ws.add(Position { x: 36.0, y: 66.0 }, math("A := [1, 2; 3, 4]"));
        ws.add(Position { x: 36.0, y: 96.0 }, math("first := v[ORIGIN]"));
        ws.add(
            Position { x: 36.0, y: 126.0 },
            math("second := v[ORIGIN + 1]"),
        );
        ws.add(
            Position { x: 36.0, y: 156.0 },
            math("diag := A[ORIGIN + 1, ORIGIN + 1]"),
        );
        ws.add(
            Position { x: 36.0, y: 186.0 },
            math("last_val := v[last(v)]"),
        );
        ws.add(
            Position { x: 36.0, y: 216.0 },
            math("sum_vec(vec) := { s <- 0; for k in ORIGIN..ORIGIN+1 { s <- s + vec[k] }; s }"),
        );
        ws.add(
            Position { x: 36.0, y: 246.0 },
            math("sum_two := sum_vec(v)"),
        );
        ws.add(Position { x: 36.0, y: 276.0 }, math("idx := match(20, v)"));
        let ids: Vec<u64> = ws.regions().iter().map(|region| region.id).collect();
        (ws, ids)
    };
    let (ws0, ids0) = build(0);
    let (ws1, ids1) = build(1);
    assert_eq!(ids0, ids1);
    let d0 = evaluate_worksheet(&ws0);
    let _d1 = evaluate_worksheet(&ws1);
    let outcome =
        |displays: &[mathcrab_app::domain::RegionDisplay], id: u64| -> Option<EvalOutcome> {
            displays
                .iter()
                .find(|display| display.id == id)
                .and_then(|display| match &display.kind {
                    RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
                    _ => None,
                })
        };
    // Definitions have no displayed outcome; evaluate the pure values through
    // the incremental engine snapshots and compare raw SI values as well.
    let opts = FormatOptions::default();
    let evals0 = full_recompute_with_settings(&region_specs(&ws0, None), ws0.calculation);
    let evals1 = full_recompute_with_settings(&region_specs(&ws1, None), ws1.calculation);
    for (index, id) in ids0.iter().enumerate() {
        let e0 = evals0[id].outcome_signature(&opts);
        let e1 = evals1[id].outcome_signature(&opts);
        // `idx` (match) is deliberately origin-indexed; its display differs by 1.
        if index == 8 {
            assert_ne!(e0, e1, "match index should reflect ORIGIN");
        } else {
            assert_eq!(e0, e1, "ORIGIN 0 vs 1 parity for region index {index}");
        }
    }
    // Round-trip preserves the ORIGIN calculation setting.
    let encoded = to_mcrab_string(&ws1).unwrap();
    let decoded = from_mcrab_str(&encoded).unwrap();
    assert_eq!(decoded.calculation.origin, 1);
    assert_eq!(decoded, ws1);
    // Explicitly verify expected origin-aware values.
    let display = |ws: &Worksheet, id: u64| {
        let evals = full_recompute_with_settings(&region_specs(ws, None), ws.calculation);
        let value = evals[&id].result.clone().unwrap().unwrap();
        format!("{value:?}")
    };
    assert!(display(&ws0, ids0[2]).contains("10"));
    assert!(display(&ws1, ids1[2]).contains("10"));
    assert!(display(&ws0, ids0[6]).contains("30"));
    assert!(display(&ws1, ids1[6]).contains("30"));
    assert!(outcome(&d0, ids0[8]).is_none());
}

fn app_outcome(app: &MathcrabApp, id: u64) -> Option<EvalOutcome> {
    app.sheet().regions.iter().find_map(|region| {
        if region.id != id {
            return None;
        }
        match &region.kind {
            RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
            _ => None,
        }
    })
}

fn first_number(text: &str) -> f64 {
    text.split_whitespace()
        .next()
        .unwrap()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .unwrap_or_else(|_| panic!("no leading number in {text:?}"))
}

#[test]
fn unit_system_switching_si_uscs_cgs_updates_display_and_persists() {
    let dir = temp_dir("units");
    let mut ws = Worksheet::new("Unit systems");
    ws.settings = Settings {
        unit_system: UnitSystem::Si,
        show_units: true,
        precision: 4,
    };
    ws.add(Position { x: 72.0, y: 72.0 }, math("L := 6 m"));
    ws.add(Position { x: 72.0, y: 104.0 }, math("F := 12 kN"));
    let length_id = ws.add(Position { x: 72.0, y: 148.0 }, RegionKind::Math(parse("L")));
    let force_id = ws.add(Position { x: 72.0, y: 180.0 }, RegionKind::Math(parse("F")));
    let source_path = dir.join("units.mcrab");
    fs::write(&source_path, to_mcrab_string(&ws).unwrap()).unwrap();

    let mut app = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(source_path.clone()),
        },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none(), "{:?}", app.status_error());
    assert_eq!(app.unit_system(), UnitSystemSetting::Si);
    let si_length = app_outcome(&app, length_id).unwrap();
    assert_eq!(si_length, EvalOutcome::Value("6 m".to_string()));
    let si_force = app_outcome(&app, force_id).unwrap();
    assert!(
        si_force.text().contains("N"),
        "SI force outcome: {si_force:?}"
    );
    let si_len_value = app
        .evaluator()
        .evaluation(length_id)
        .and_then(|eval| eval.result.clone())
        .unwrap()
        .unwrap();

    assert!(app.set_unit_system(UnitSystemSetting::Us));
    app.refresh_sheet();
    let us_length = app_outcome(&app, length_id).unwrap();
    assert!(us_length.text().ends_with("ft"), "US length: {us_length:?}");
    assert!((first_number(us_length.text()) - 19.685).abs() < 0.01);
    let us_force = app_outcome(&app, force_id).unwrap();
    assert!(us_force.text().ends_with("lbf"), "US force: {us_force:?}");
    assert!(
        us_force.text().ends_with("lbf")
            && us_force.text().starts_with("(2.698")
            && us_force.text().contains("10³"),
        "US force text: {:?}",
        us_force.text()
    );
    // Underlying stored value remains the same SI quantity.
    let us_len_value = app
        .evaluator()
        .evaluation(length_id)
        .and_then(|eval| eval.result.clone())
        .unwrap()
        .unwrap();
    assert_eq!(si_len_value, us_len_value);

    assert!(app.set_unit_system(UnitSystemSetting::Cgs));
    app.refresh_sheet();
    let cgs_length = app_outcome(&app, length_id).unwrap();
    assert!(
        cgs_length.text().ends_with("cm"),
        "CGS length: {cgs_length:?}"
    );
    assert!((first_number(cgs_length.text()) - 600.0).abs() < 0.01);
    let cgs_force = app_outcome(&app, force_id).unwrap();
    assert!(cgs_force.text().contains("dyn"), "CGS force: {cgs_force:?}");

    // Persist USCS selection through save/reload.
    assert!(app.set_unit_system(UnitSystemSetting::Us));
    app.refresh_sheet();
    let saved_path = dir.join("saved-uscs.mcrab");
    assert!(app.save_to_path(&saved_path));
    let reopened = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(saved_path),
        },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert_eq!(reopened.unit_system(), UnitSystemSetting::Us);
    let reopened_length = app_outcome(&reopened, length_id).unwrap();
    assert!(
        reopened_length.text().ends_with("ft"),
        "{reopened_length:?}"
    );

    // Pure display evaluator agrees across all three unit systems.
    let opts = FormatOptions {
        significant_digits: 4,
        ..FormatOptions::default()
    };
    let length_value = mathcrab_core::Value::quantity(
        mathcrab_core::Number::real(1.0).unwrap(),
        Dimension::LENGTH,
        Some("m".into()),
    )
    .unwrap();
    assert_eq!(
        mathcrab_app::calculation::format_result_for_unit_system(
            &length_value,
            &opts,
            None,
            UnitSystemSetting::Si
        )
        .unwrap(),
        "1 m"
    );
    let us = mathcrab_app::calculation::format_result_for_unit_system(
        &length_value,
        &opts,
        None,
        UnitSystemSetting::Us,
    )
    .unwrap();
    assert!(us.ends_with("ft"), "{us}");
    let cgs = mathcrab_app::calculation::format_result_for_unit_system(
        &length_value,
        &opts,
        None,
        UnitSystemSetting::Cgs,
    )
    .unwrap();
    assert!(cgs.ends_with("cm"), "{cgs}");
    let _ = fs::remove_dir_all(&dir);
}
