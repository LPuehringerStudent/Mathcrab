//! WP-36 integration tests for interactive 2D XY & polar plot regions.
//!
//! Covers `.mcrab` persistence, dependency tracking and live recalculation
//! after upstream edits, the Plots Ribbon tab, inline placeholder editing,
//! comma-separated multi-trace entry, hover coordinates, drag-move/resize,
//! and vector PDF export paths.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use flate2::read::ZlibDecoder;
use mathcrab_app::app::{GRID_PT, MathcrabApp};
use mathcrab_app::domain::{
    REGION_PADDING, RegionDisplayKind, evaluate_worksheet, evaluate_worksheet_with_editor,
    load_document,
};
use mathcrab_app::export::{PageSelection, export_pdf_from_regions, export_worksheet_pdf};
use mathcrab_app::plot_ui::{
    MIN_PLOT_HEIGHT_PT, MIN_PLOT_WIDTH_PT, PlotFieldId, PlotHover, PlotRenderData,
};
use mathcrab_app::recalc::IncrementalEngine;
use mathcrab_app::render_bridge::Point;
use mathcrab_app::ribbon_model::RibbonAction;
use mathcrab_app::session::EditorSession;
use mathcrab_app::startup::StartupOptions;
use mathcrab_core::Statement;
use mathcrab_document::{
    Page, PlotRegion, Position, RegionKind, Size, Worksheet, from_mcrab_str, to_mcrab_string,
};
use mathcrab_parser::parse_statement;
use mathcrab_plot::{
    AxisScale, AxisSpec, AxisStyle, Color, LegendPosition, LineStyle, MarkerSpec, PlotKind,
    SymbolKind, TickFormat, TraceSpec, TraceStyle,
};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("mathcrab-wp36-{}-{label}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn math(source: &str) -> RegionKind {
    RegionKind::Math(parse_statement(source).expect("parse math fixture"))
}

fn live_plots_worksheet() -> Worksheet {
    let mut ws = Worksheet::new("Interactive plots");
    ws.pages = vec![Page {
        width: 792.0,
        height: 612.0,
    }];
    ws.add(Position { x: 72.0, y: 36.0 }, math("a := 2"));
    ws.add(Position { x: 72.0, y: 64.0 }, math("f(x) := a*sin(x)"));
    ws.add(
        Position { x: 72.0, y: 92.0 },
        math("g(x) := 0.6*a*cos(2*x)"),
    );

    let mut xy = PlotRegion::xy();
    xy.plot.title = "Live XY plot".into();
    xy.plot.x_axes = vec![
        AxisSpec::new()
            .with_range(-std::f64::consts::TAU, std::f64::consts::TAU)
            .with_label("x"),
    ];
    xy.plot.y_axes = vec![AxisSpec::new().with_unit("m").with_label("y")];
    xy.plot.traces = vec![
        TraceSpec::function("f(x) * 1 m")
            .with_name("f(x) m")
            .with_color(Color::BLUE)
            .with_thickness(2.0),
        TraceSpec::function("g(x) * 1 m")
            .with_name("g(x) m")
            .with_color(Color::ORANGE)
            .with_line_style(LineStyle::Dashed)
            .with_symbol(SymbolKind::Diamond),
    ];
    xy.x_expression = Some("x".into());
    xy.axis_expressions.x_max = Some("2*pi".into());
    xy.axis_expressions.y_tick_step = Some("1 m".into());
    xy.plot.gridlines.x = true;
    xy.plot.gridlines.y = true;
    xy.plot.legend.visible = true;
    xy.plot
        .markers
        .push(MarkerSpec::horizontal(100.0).with_unit("cm"));
    xy.plot.markers.push(MarkerSpec::vertical(1.0));
    let xy_id = ws.add(Position { x: 72.0, y: 140.0 }, RegionKind::Plot(xy));
    ws.set_region_size(
        xy_id,
        Some(Size {
            width: 336.0,
            height: 260.0,
        }),
    );

    let mut polar = PlotRegion::polar();
    polar.plot.title = "Polar rose".into();
    polar.plot.y_axes[0] = polar.plot.y_axes[0].clone().with_range(0.0, 2.5);
    polar.plot.traces = vec![
        TraceSpec::polar("2*cos(3*theta)")
            .with_name("2 cos(3θ)")
            .with_color(Color::GREEN)
            .with_thickness(1.5)
            .with_symbol(SymbolKind::Circle),
    ];
    polar.plot.legend.visible = false;
    let polar_id = ws.add(Position { x: 424.0, y: 140.0 }, RegionKind::Plot(polar));
    ws.set_region_size(
        polar_id,
        Some(Size {
            width: 288.0,
            height: 280.0,
        }),
    );
    ws
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 950.0))
        .with_pixels_per_point(2.0)
        .with_max_steps(16)
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut MathcrabApp| {
                app.show(ui);
            },
            app,
        );
    harness.run();
    harness
}

fn app_for_worksheet(dir: &Path, label: &str, worksheet: &Worksheet) -> (MathcrabApp, PathBuf) {
    let path = dir.join(format!("{label}.mcrab"));
    fs::write(&path, to_mcrab_string(worksheet).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(path.clone()),
        },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(
        app.status_error().is_none(),
        "load error: {:?}",
        app.status_error()
    );
    (app, path)
}

fn plot_display(app: &MathcrabApp, region_id: u64) -> (PlotRegion, PlotRenderData) {
    let region = app
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == region_id)
        .expect("plot region display");
    match &region.kind {
        RegionDisplayKind::Plot { plot, render } => (plot.clone(), render.clone()),
        other => panic!("expected plot display, got {other:?}"),
    }
}

fn click_at(harness: &mut Harness<'static, MathcrabApp>, pos: egui::Pos2) {
    harness.hover_at(pos);
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    harness.run();
}

fn drag_at(harness: &mut Harness<'static, MathcrabApp>, start: egui::Pos2, end: egui::Pos2) {
    harness.hover_at(start);
    harness.step();
    harness.drag_at(start);
    harness.step();
    harness.hover_at(end);
    harness.step();
    harness.drop_at(end);
    harness.step();
    harness.run();
}

fn find_bytes(haystack: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    if needle.is_empty() || start >= haystack.len() {
        return None;
    }
    haystack[start..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| offset + start)
}

fn decompress_pdf_streams(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(stream_pos) = find_bytes(raw, b"stream", cursor) {
        let mut start = stream_pos + b"stream".len();
        if raw.get(start) == Some(&b'\r') {
            start += 1;
        }
        if raw.get(start) == Some(&b'\n') {
            start += 1;
        }
        let Some(end_pos) = find_bytes(raw, b"endstream", start) else {
            break;
        };
        let mut compressed = &raw[start..end_pos];
        while compressed
            .last()
            .is_some_and(|byte| *byte == b'\r' || *byte == b'\n')
        {
            compressed = &compressed[..compressed.len() - 1];
        }
        let mut decoded = Vec::new();
        if ZlibDecoder::new(compressed)
            .read_to_end(&mut decoded)
            .is_ok()
        {
            out.extend_from_slice(&decoded);
            out.push(b'\n');
        }
        cursor = end_pos + b"endstream".len();
    }
    out
}

#[test]
fn plot_regions_round_trip_mcrab_and_evaluate_against_worksheet_definitions() {
    let ws = live_plots_worksheet();
    let encoded = to_mcrab_string(&ws).expect("serialize plots worksheet");
    let decoded = from_mcrab_str(&encoded).expect("strict parse plots worksheet");
    assert_eq!(decoded, ws);
    // Canonical second pass is byte-identical.
    assert_eq!(to_mcrab_string(&decoded).unwrap(), encoded);

    let displays = evaluate_worksheet(&decoded);
    let plot_regions: Vec<_> = displays
        .iter()
        .filter(|region| matches!(region.kind, RegionDisplayKind::Plot { .. }))
        .collect();
    assert_eq!(plot_regions.len(), 2);
    let xy_id = plot_regions[0].id;
    assert!(matches!(
        &decoded.region(xy_id).unwrap().kind,
        RegionKind::Plot(plot) if plot.plot.traces.len() == 2
    ));
    let RegionDisplayKind::Plot { plot, render } = &plot_regions[0].kind else {
        unreachable!()
    };
    assert!(render.is_ok(), "XY render error: {:?}", render.error);
    assert_eq!(plot.x_expression.as_deref(), Some("x"));
    assert_eq!(plot.axis_expressions.x_max.as_deref(), Some("2*pi"));
    assert_eq!(plot.plot.traces[0].y_expr.as_deref(), Some("f(x) * 1 m"));
    let evaluated = render.evaluated.as_ref().unwrap();
    assert_eq!(evaluated.kind, mathcrab_plot::PlotKind::Xy);
    assert_eq!(evaluated.y_axes[0].spec.label.as_deref(), Some("y (m)"));
    assert_eq!(evaluated.traces.len(), 2);
    assert!(evaluated.traces[0].point_count > 32);
    assert_eq!(evaluated.markers.len(), 2);
    assert_eq!(evaluated.x_axes[0].spec.axis_style, AxisStyle::Boxed);

    let polar_region = &plot_regions[1];
    let RegionDisplayKind::Plot { render, .. } = &polar_region.kind else {
        unreachable!()
    };
    assert!(render.is_ok(), "polar render error: {:?}", render.error);
    let evaluated = render.evaluated.as_ref().unwrap();
    assert_eq!(evaluated.kind, mathcrab_plot::PlotKind::Polar);
    assert_eq!(evaluated.traces.len(), 1);
    assert!(evaluated.traces[0].point_count > 64);
    assert!(
        render
            .scene
            .ops
            .iter()
            .any(|op| matches!(op, mathcrab_plot::PlotDrawOp::Polyline { .. })),
        "polar trace emits vector polylines"
    );
    assert!(
        render.scene.ops.iter().any(|op| matches!(
            op,
            mathcrab_plot::PlotDrawOp::Text { text, .. } if text == "Polar rose"
        )),
        "plot title rendered"
    );
    assert!(
        render
            .fields
            .iter()
            .any(|field| field.id == PlotFieldId::TraceY(0) && field.value == "2*cos(3*theta)"),
        "polar inline r placeholder exists"
    );

    // Persistence through a real file and load_document matches exactly.
    let dir = temp_dir("roundtrip");
    let path = dir.join("plots.mcrab");
    fs::write(&path, &encoded).unwrap();
    let document = load_document(&path).unwrap();
    assert_eq!(document.worksheet, ws);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dependency_graph_tracks_plot_expressions_and_upstream_edits_update_plots_live() {
    let dir = temp_dir("live-update");
    let ws = live_plots_worksheet();
    let (mut app, _path) = app_for_worksheet(&dir, "live", &ws);
    let summary = app.accessible_summary();
    assert!(summary.contains("evaluation"), "{summary}");

    let plot_id = app
        .document()
        .worksheet
        .regions()
        .iter()
        .find_map(|region| match region.kind {
            RegionKind::Plot(_) => Some(region.id),
            _ => None,
        })
        .unwrap();
    let def_a = app
        .document()
        .worksheet
        .regions()
        .iter()
        .find_map(|region| match &region.kind {
            RegionKind::Math(Statement::Define { name, .. }) if name == "a" => Some(region.id),
            _ => None,
        })
        .unwrap();
    let def_f = app
        .document()
        .worksheet
        .regions()
        .iter()
        .find_map(|region| match &region.kind {
            RegionKind::Math(Statement::DefineFunction { name, .. }) if name == "f" => {
                Some(region.id)
            }
            _ => None,
        })
        .unwrap();

    // The incremental dependency graph records plot -> trace/axis expressions.
    {
        let graph = app.evaluator().graph();
        let deps = graph.dependencies.get(&plot_id).expect("plot deps");
        assert!(deps.contains(&def_f), "plot depends on f: {deps:?}");
        assert!(
            graph.transitive_dependents([def_a], false).contains(&def_f),
            "upstream a reach f"
        );
        assert!(
            graph
                .transitive_dependents([def_a], false)
                .contains(&plot_id),
            "upstream a transitively reaches plot"
        );
        let plot_spec = app
            .evaluator()
            .specs()
            .into_iter()
            .find(|spec| spec.id == plot_id)
            .unwrap();
        assert!(plot_spec.is_plot);
        assert!(
            plot_spec
                .plot_expressions
                .iter()
                .any(|expression| expression.contains("f(x)"))
        );
    }
    assert!(app.evaluator().last_report().dirty.contains(&plot_id));

    // Measure plotted amplitude before changing upstream `a`.
    let (_, render_before) = plot_display(&app, plot_id);
    let evaluated_before = render_before.evaluated.as_ref().unwrap();
    let max_y_before = evaluated_before.y_axes[0].max;
    assert!(
        (1.9..=2.6).contains(&max_y_before),
        "expected amplitude around 2 m, got axis max {max_y_before}"
    );

    // Edit upstream definition in the live editor: plot updates automatically.
    let ws_clone = app.document().worksheet.clone();
    assert!(app.editor_mut().open_region(&ws_clone, def_a));
    assert!(app.editor_mut().select_all());
    assert!(app.editor_mut().insert_text("a := 4"));
    app.refresh_sheet();
    let (_, render_after) = plot_display(&app, plot_id);
    let evaluated_after = render_after.evaluated.as_ref().unwrap();
    let max_y_after = evaluated_after.y_axes[0].max;
    assert!(
        max_y_after > max_y_before * 1.5,
        "upstream edit must live-update plot: {max_y_before} -> {max_y_after}"
    );
    let trace_points_before = evaluated_before.traces[0]
        .segments
        .iter()
        .flatten()
        .map(|point| point.y)
        .fold(0.0_f64, f64::max);
    let trace_points_after = evaluated_after.traces[0]
        .segments
        .iter()
        .flatten()
        .map(|point| point.y)
        .fold(0.0_f64, f64::max);
    assert!(trace_points_after > trace_points_before * 1.5);

    // Direct full recompute + editor evaluation agree on live values too.
    let editor = EditorSession::from_worksheet(&ws);
    let displays = evaluate_worksheet_with_editor(&ws, &editor);
    assert!(
        displays
            .iter()
            .any(|region| matches!(region.kind, RegionDisplayKind::Plot { .. }))
    );

    // Engine report marks the plot dirty when its own expression changes.
    let specs = app.evaluator().specs();
    let mut engine = IncrementalEngine::new();
    engine.sync(&specs);
    let mut changed_specs = specs.clone();
    let plot_spec = changed_specs
        .iter_mut()
        .find(|spec| spec.id == plot_id)
        .unwrap();
    plot_spec.plot_expressions.push("sin(x)".to_string());
    let report = engine.sync(&changed_specs);
    assert!(report.dirty.contains(&plot_id), "{report:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn plots_ribbon_tab_inserts_edits_styles_markers_and_undoes_headless() {
    let dir = temp_dir("ribbon");
    let ws = live_plots_worksheet();
    let (app, _path) = app_for_worksheet(&dir, "ribbon", &ws);
    let mut harness = build_harness(app);

    // Plots are inserted from the Insert tab. The Plot tab only appears while
    // a plot is selected.
    for label in ["XY plot", "Polar plot"] {
        assert!(harness.query_by_label(label).is_some(), "missing {label}");
    }
    assert!(harness.query_by_label("Plot").is_none());
    harness.get_by_label_contains("XY plot region").click();
    harness.run();
    harness.get_by_label("Plot").click();
    harness.run();
    for label in [
        "Add trace",
        "Remove trace",
        "Trace type",
        "Line style",
        "Thickness",
        "Symbol",
        "Color",
        "Legend",
        "Points",
        "Titles",
        "X axis",
        "Y axis",
        "Boxed",
        "Limits",
        "Grid color",
        "Background",
        "Markers",
        "Crosshair",
    ] {
        assert!(
            harness.query_by_label(label).is_some(),
            "missing Plot tab control: {label}"
        );
    }
    let rightmost = harness
        .get_by_label("Crosshair")
        .rect()
        .max
        .x
        .max(harness.get_by_label("Remove trace").rect().max.x);
    assert!(
        rightmost <= 1280.0,
        "Plot tab controls must fit the 1280px test window, rightmost={rightmost}"
    );

    // Select the XY plot via its accessible region node.
    harness.get_by_label_contains("XY plot region").click();
    harness.run();
    let xy_id = harness
        .state()
        .active_plot_region_id()
        .expect("active XY plot");
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.traces.len(), 2);
    let trace_count_before = plot.plot.traces.len();

    // Add Trace then edit the new trace placeholder inline via the expression
    // field editor API and Events, mirroring direct placeholder typing.
    harness.get_by_label("Add trace").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.traces.len(), trace_count_before + 1);
    assert_eq!(harness.state().active_plot_trace(), trace_count_before);
    // Remove the extra trace through the Remove Trace ribbon control.
    harness.get_by_label("Remove trace").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.traces.len(), trace_count_before);
    harness.state_mut().select_plot_trace(0);
    harness.run();

    // Trace type -> Column.
    harness.get_by_label("Trace type").click();
    harness.run();
    harness.get_by_label("Column").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.traces[0].style, TraceStyle::Column);
    // A stem gets a symbol, because its end is the value.
    harness
        .state_mut()
        .apply_plot_ribbon_action(RibbonAction::PlotSetTraceStyle(TraceStyle::Stem));
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.traces[0].symbol, SymbolKind::Circle);

    // Line Style -> Dashed.
    harness.get_by_label("Line style").click();
    harness.run();
    harness.get_by_label("Dashed").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.traces[0].line_style, LineStyle::Dashed);

    // Thickness -> 4 pt.
    harness.get_by_label("Thickness").click();
    harness.run();
    harness.get_by_label("4 pt").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert!((plot.plot.traces[0].thickness - 4.0).abs() < 1e-9);

    // Symbol -> Triangle, which keeps the type.
    harness.get_by_label("Symbol").click();
    harness.run();
    harness.get_by_label("Triangle").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.traces[0].symbol, SymbolKind::Triangle);
    assert_eq!(plot.plot.traces[0].style, TraceStyle::Stem);

    // Color -> Red.
    harness.get_by_label("Color").click();
    harness.run();
    harness.get_by_label("Red").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.traces[0].color, Color::RED);

    // Axes controls: log scale, crossed style, gridlines, markers, crosshair.
    harness.get_by_label("X axis").click();
    harness.run();
    for expected in [AxisScale::Log10, AxisScale::Linear] {
        // The menu stays open, so that several things can be changed.
        harness.get_by_label("Logarithmic scale").click();
        harness.run();
        let (plot, _) = plot_display(harness.state(), xy_id);
        assert_eq!(plot.plot.x_axes[0].scale, expected);
    }
    harness.get_by_label("Grid lines").click();
    harness.run();
    harness.get_by_label("Tick marks").click();
    harness.run();
    harness.get_by_label("Tick values").click();
    harness.run();
    harness.get_by_label("Scientific").click();
    harness.run();
    harness.get_by_label("X axis").click();
    harness.run();
    harness.get_by_label("2 decimal places").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    let axis = &plot.plot.x_axes[0];
    assert!(!plot.plot.gridlines.x && plot.plot.gridlines.y);
    assert!(!axis.show_ticks && !axis.show_tick_values);
    assert_eq!(axis.tick_format, TickFormat::Scientific);
    assert_eq!(axis.tick_decimals, Some(2));

    harness.get_by_label("Crossed").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.x_axes[0].axis_style, AxisStyle::Crossed);
    assert_eq!(plot.plot.y_axes[0].axis_style, AxisStyle::Crossed);
    harness.get_by_label("Boxed").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.x_axes[0].axis_style, AxisStyle::Boxed);

    let markers_before = plot_display(harness.state(), xy_id).0.plot.markers.len();
    harness.get_by_label("Markers").click();
    harness.run();
    harness.get_by_label("Vertical marker").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.markers.len(), markers_before + 1);
    harness.get_by_label("Markers").click();
    harness.run();
    harness.get_by_label("Horizontal marker").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), xy_id);
    assert_eq!(plot.plot.markers.len(), markers_before + 2);

    // Crosshair toggle.
    assert!(harness.state().plot_crosshair_enabled());
    harness.get_by_label("Crosshair").click();
    harness.run();
    assert!(!harness.state().plot_crosshair_enabled());
    harness.get_by_label("Crosshair").click();
    harness.run();
    assert!(harness.state().plot_crosshair_enabled());

    // Every Ribbon mutation is undoable through the unified document history.
    let before_undo = plot_display(harness.state(), xy_id).0;
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    let after_undo = plot_display(harness.state(), xy_id).0;
    assert_ne!(before_undo, after_undo);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Y);
    harness.run();
    assert_eq!(plot_display(harness.state(), xy_id).0, before_undo);

    // Keyboard shortcuts create plots at the insertion point on a blank page.
    let blank_dir = temp_dir("shortcuts");
    let blank = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(blank_dir.join("preferences.conf")),
        Some(blank_dir.join("recovery")),
    );
    let mut blank_harness = build_harness(blank);
    blank_harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
    blank_harness.run();
    assert_eq!(blank_harness.state().sheet().regions.len(), 1);
    assert!(matches!(
        blank_harness.state().sheet().regions[0].kind,
        RegionDisplayKind::Plot { ref plot, .. } if plot.plot.kind == mathcrab_plot::PlotKind::Xy
    ));
    // New plot focuses the first inline Y placeholder: type sin(x) and commit.
    assert_eq!(
        blank_harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(0)))
    );
    blank_harness.event(egui::Event::Text("sin(x)".into()));
    blank_harness.run();
    blank_harness.key_press(egui::Key::Enter);
    blank_harness.run();
    let (xy_plot, xy_render) = plot_display(blank_harness.state(), 0);
    assert_eq!(xy_plot.plot.traces[0].y_expr.as_deref(), Some("sin(x)"));
    assert!(xy_render.is_ok(), "{:?}", xy_render.error);
    assert!(xy_render.evaluated.unwrap().traces[0].point_count > 32);

    // Ctrl+4 creates a polar plot and accepts an r(theta) expression.
    blank_harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num4);
    blank_harness.run();
    assert_eq!(blank_harness.state().sheet().regions.len(), 2);
    let polar_id = 1;
    let (polar_plot, _) = plot_display(blank_harness.state(), polar_id);
    assert_eq!(polar_plot.plot.kind, mathcrab_plot::PlotKind::Polar);
    blank_harness.event(egui::Event::Text("1 + cos(theta)".into()));
    blank_harness.run();
    blank_harness.key_press(egui::Key::Enter);
    blank_harness.run();
    let (polar_plot, polar_render) = plot_display(blank_harness.state(), polar_id);
    assert_eq!(
        polar_plot.plot.traces[0].r_expr.as_deref(),
        Some("1 + cos(theta)")
    );
    assert!(polar_render.is_ok(), "{:?}", polar_render.error);
    assert!(polar_render.evaluated.unwrap().traces[0].point_count > 32);

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&blank_dir);
}

#[test]
fn inline_placeholders_click_edit_comma_split_axis_limits_hover_and_resize_headless() {
    let dir = temp_dir("inline");
    let ws = live_plots_worksheet();
    let (app, path) = app_for_worksheet(&dir, "inline", &ws);
    let mut harness = build_harness(app);
    let plot_id = 3;

    let region_rect = harness.get_by_label_contains("XY plot region").rect();
    let zoom = harness.state().view_model().view.zoom();
    let (plot, render) = plot_display(harness.state(), plot_id);

    // Click the first inline Y expression placeholder directly on the canvas.
    let field = render
        .fields
        .iter()
        .find(|field| field.id == PlotFieldId::TraceY(0))
        .unwrap();
    let field_point = egui::pos2(
        region_rect.min.x + (REGION_PADDING + field.rect.x + field.rect.width * 0.5) * zoom,
        region_rect.min.y + (REGION_PADDING + field.rect.y + field.rect.height * 0.5) * zoom,
    );
    click_at(&mut harness, field_point);
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((plot_id, PlotFieldId::TraceY(0)))
    );
    assert_eq!(harness.state().active_plot_trace(), 0);
    // Select all, replace with a comma-separated pair: the second expression
    // gets a trace of its own in front of the one that was already there.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Text("f(x) * 1 m, g(x) * 1 m".into()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().plot_field_editing(), None);
    let (saved_plot, saved_render) = plot_display(harness.state(), plot_id);
    assert_eq!(saved_plot.plot.traces.len(), 3);
    assert_eq!(
        saved_plot.plot.traces[0].y_expr.as_deref(),
        Some("f(x) * 1 m")
    );
    assert_eq!(
        saved_plot.plot.traces[1].y_expr.as_deref(),
        Some("g(x) * 1 * m")
    );
    assert!(saved_render.is_ok(), "{:?}", saved_render.error);
    assert_eq!(saved_render.evaluated.as_ref().unwrap().traces.len(), 3);
    assert_eq!(
        saved_plot.plot.traces[1].color,
        Color::palette(2),
        "a new trace gets the first color no other trace has"
    );
    let _ = plot;

    // Click the X max axis-limit placeholder and set an expression.
    let region_rect = harness.get_by_label_contains("XY plot region").rect();
    let x_max_field = saved_render
        .fields
        .iter()
        .find(|field| field.id == PlotFieldId::XMax)
        .unwrap()
        .clone();
    let x_max_point = egui::pos2(
        region_rect.min.x
            + (REGION_PADDING + x_max_field.rect.x + x_max_field.rect.width * 0.5) * zoom,
        region_rect.min.y
            + (REGION_PADDING + x_max_field.rect.y + x_max_field.rect.height * 0.5) * zoom,
    );
    click_at(&mut harness, x_max_point);
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((plot_id, PlotFieldId::XMax))
    );
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Text("3*pi".into()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    let (saved_plot, saved_render) = plot_display(harness.state(), plot_id);
    assert_eq!(saved_plot.axis_expressions.x_max.as_deref(), Some("3 * pi"));
    let x_max = saved_render.evaluated.as_ref().unwrap().x_axes[0].max;
    assert!((x_max - 3.0 * std::f64::consts::PI).abs() < 1e-4, "{x_max}");

    // Inline placeholder edits participate in undo/redo as one transaction.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(
        plot_display(harness.state(), plot_id)
            .0
            .axis_expressions
            .x_max
            .as_deref(),
        Some("2*pi")
    );
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Y);
    harness.run();
    assert_eq!(
        plot_display(harness.state(), plot_id)
            .0
            .axis_expressions
            .x_max
            .as_deref(),
        Some("3 * pi")
    );

    harness.state_mut().select_plot_trace(2);
    let delete = RibbonAction::PlotDeleteTrace;
    assert!(harness.state_mut().apply_plot_ribbon_action(delete));

    // Edit X expression placeholder to change the sampling parameter name.
    harness
        .state_mut()
        .set_plot_field_value(plot_id, PlotFieldId::XExpression, "t");
    harness
        .state_mut()
        .set_plot_field_value(plot_id, PlotFieldId::TraceY(0), "f(t) * 1 m");
    harness
        .state_mut()
        .set_plot_field_value(plot_id, PlotFieldId::TraceY(1), "g(t) * 1 m");
    harness.run();
    let (saved_plot, saved_render) = plot_display(harness.state(), plot_id);
    assert_eq!(saved_plot.x_expression.as_deref(), Some("t"));
    assert_eq!(
        saved_plot.plot.traces[0].y_expr.as_deref(),
        Some("f(t) * 1 m")
    );
    assert!(saved_render.is_ok(), "{:?}", saved_render.error);
    // Restore default x parameter for hover coordinate checks.
    harness
        .state_mut()
        .set_plot_field_value(plot_id, PlotFieldId::XExpression, "x");
    harness
        .state_mut()
        .set_plot_field_value(plot_id, PlotFieldId::TraceY(0), "f(x) * 1 m");
    harness
        .state_mut()
        .set_plot_field_value(plot_id, PlotFieldId::TraceY(1), "g(x) * 1 m");
    harness.run();

    // Hover over the plot area: crosshair readout snaps to the nearest
    // actual trace sample (showing the curve value, not the raw pointer).
    let region_rect = harness.get_by_label_contains("XY plot region").rect();
    let (_, render) = plot_display(harness.state(), plot_id);
    let area = render.scene.plot_area;
    let pointer_local = Point {
        x: area.x as f32 + area.width as f32 * 0.5,
        y: area.y as f32 + area.height as f32 * 0.5,
    };
    let pointer = egui::pos2(
        region_rect.min.x + (REGION_PADDING + pointer_local.x) * zoom,
        region_rect.min.y + (REGION_PADDING + pointer_local.y) * zoom,
    );
    harness.hover_at(pointer);
    harness.step();
    harness.run();
    let (hover_id, hover) = harness
        .state()
        .plot_hover()
        .expect("hover coordinate readout over plot area");
    assert_eq!(hover_id, plot_id);
    let readout = hover.readout.clone();
    let x_value = hover.x_value;
    let y_value = hover.y_value;
    assert!(readout.contains("x ="), "{readout}");
    assert!(readout.contains("y ="), "{readout}");
    assert!(readout.contains(" m"), "y axis unit appears: {readout}");
    let (_, render_at_hover) = plot_display(harness.state(), plot_id);
    let evaluated_hover = render_at_hover.evaluated.as_ref().unwrap();
    let x_axis = &evaluated_hover.x_axes[0];
    let y_axis = &evaluated_hover.y_axes[0];
    let mut nearest_dist2 = f64::INFINITY;
    let mut matched_sample = false;
    let max_tie_tolerance = 1.0e-2;
    for trace in &evaluated_hover.traces {
        for segment in &trace.segments {
            for sample in segment {
                let px = area.x + (sample.x - x_axis.min) / (x_axis.max - x_axis.min) * area.width;
                let py = area.y + (y_axis.max - sample.y) / (y_axis.max - y_axis.min) * area.height;
                let dist2 = (px - f64::from(pointer_local.x)).powi(2)
                    + (py - f64::from(pointer_local.y)).powi(2);
                if dist2 < nearest_dist2 {
                    nearest_dist2 = dist2;
                }
                if (sample.x - x_value).abs() < 1.0e-6 && (sample.y - y_value).abs() < 1.0e-6 {
                    matched_sample = true;
                    assert!(
                        (f64::from(hover.content_point.x) - px).abs() < 1.0e-3
                            && (f64::from(hover.content_point.y) - py).abs() < 1.0e-3,
                        "hover dot must match its snapped sample position: {hover:?} vs ({px}, {py})"
                    );
                }
            }
        }
    }
    assert!(
        matched_sample,
        "hover readout ({x_value}, {y_value}) must be an actual trace sample"
    );
    let snapped_dist2 = (f64::from(hover.content_point.x) - f64::from(pointer_local.x)).powi(2)
        + (f64::from(hover.content_point.y) - f64::from(pointer_local.y)).powi(2);
    assert!(
        snapped_dist2 <= nearest_dist2 + max_tie_tolerance,
        "hover dot must snap to the nearest trace sample: snapped_dist2={snapped_dist2} nearest={nearest_dist2}"
    );
    // The snapped curve value differs from the raw pointer midpoint value.
    let raw_y = y_axis.min + (y_axis.max - y_axis.min) * 0.5;
    assert!(
        (y_value - raw_y).abs() > 1.0e-3
            || (x_value - (x_axis.min + x_axis.max) * 0.5).abs() > 1.0e-3,
        "hover readout must show a curve sample, not the pointer midpoint"
    );
    assert!(matches!(
        harness.state().plot_hover(),
        Some((_, PlotHover { .. }))
    ));

    // Toggle crosshair off -> no hover readout.
    harness.get_by_label("Plot").click();
    harness.run();
    harness.get_by_label("Crosshair").click();
    harness.run();
    harness.hover_at(pointer);
    harness.step();
    harness.run();
    assert!(harness.state().plot_hover().is_none());
    harness.get_by_label("Crosshair").click();
    harness.run();

    // Drag the plot body to move the plot box, then drag resize handle.
    harness.key_press(egui::Key::Escape);
    harness.run();
    let region_rect = harness.get_by_label_contains("XY plot region").rect();
    // Use the right side of the plot region away from inline fields.
    let body_start = egui::pos2(
        region_rect.min.x + region_rect.width() * 0.65,
        region_rect.min.y + region_rect.height() * 0.35,
    );
    let pos_before = harness
        .state()
        .document()
        .worksheet
        .region(plot_id)
        .unwrap()
        .pos;
    drag_at(
        &mut harness,
        body_start,
        body_start + egui::vec2(40.0, 24.0),
    );
    let pos_after = harness
        .state()
        .document()
        .worksheet
        .region(plot_id)
        .unwrap()
        .pos;
    assert!(
        (pos_after.x - pos_before.x) > 15.0 && (pos_after.y - pos_before.y) > 8.0,
        "drag moves plot box: {pos_before:?} -> {pos_after:?}"
    );
    assert_eq!(harness.state().view_model().selected_region, Some(plot_id));

    let region_rect = harness.get_by_label_contains("XY plot region").rect();
    let width_before = harness
        .state()
        .document()
        .worksheet
        .region_size(plot_id)
        .unwrap()
        .width;
    let height_before = harness
        .state()
        .document()
        .worksheet
        .region_size(plot_id)
        .unwrap()
        .height;
    let handle = egui::pos2(region_rect.max.x + 4.0, region_rect.max.y + 4.0);
    drag_at(&mut harness, handle, handle + egui::vec2(48.0, 32.0));
    let resized = harness
        .state()
        .document()
        .worksheet
        .region_size(plot_id)
        .unwrap();
    assert!(
        resized.width > width_before + 20.0 && resized.height > height_before + 12.0,
        "resize handle grows plot: {width_before}x{height_before} -> {}x{}",
        resized.width,
        resized.height
    );
    // Shrinking below the plot minimum clamps to the documented floor.
    let region_rect = harness.get_by_label_contains("XY plot region").rect();
    let handle = egui::pos2(region_rect.max.x + 4.0, region_rect.max.y + 4.0);
    drag_at(&mut harness, handle, handle - egui::vec2(600.0, 500.0));
    let floored = harness
        .state()
        .document()
        .worksheet
        .region_size(plot_id)
        .unwrap();
    assert!(
        floored.width >= MIN_PLOT_WIDTH_PT - 1e-3 && floored.height >= MIN_PLOT_HEIGHT_PT - 1e-3,
        "plot resize floor: {}x{}",
        floored.width,
        floored.height
    );
    let (_, floored_render) = plot_display(harness.state(), plot_id);
    assert!(
        floored_render.is_ok(),
        "minimum-size plot still renders: {:?}",
        floored_render.error
    );

    // Save -> reload preserves live plot region and inline values.
    assert!(harness.state_mut().save_to_path(&path));
    harness.run();
    let reloaded = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(path.clone()),
        },
        Some(dir.join("preferences2.conf")),
        Some(dir.join("recovery2")),
    );
    assert!(reloaded.status_error().is_none());
    let (reloaded_plot, reloaded_render) = plot_display(&reloaded, plot_id);
    assert_eq!(
        reloaded_plot.axis_expressions.x_max.as_deref(),
        Some("3 * pi")
    );
    assert_eq!(
        reloaded_plot.plot.traces[1].y_expr.as_deref(),
        Some("g(x) * 1 m")
    );
    assert!(reloaded_render.is_ok(), "{:?}", reloaded_render.error);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn vector_pdf_export_contains_plot_paths_and_text_for_xy_and_polar() {
    let ws = live_plots_worksheet();
    let displays = evaluate_worksheet(&ws);
    let bytes = export_pdf_from_regions(&ws.title, &ws.pages, &displays, PageSelection::AllPages)
        .expect("export plots PDF");
    assert!(bytes.starts_with(b"%PDF-"), "PDF header missing");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/FontFile2"), "embedded font expected");
    assert!(text.contains("%%EOF"));

    if let Ok(evidence_path) = std::env::var("MATHCRAB_PDF_EVIDENCE") {
        let path = PathBuf::from(evidence_path);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(path, &bytes).expect("write PDF evidence proof");
    }
    let content = decompress_pdf_streams(&bytes);
    let content_text = String::from_utf8_lossy(&content);
    let move_ops = content_text.matches(" m ").count();
    let line_ops = content_text.matches(" l ").count();
    assert!(
        move_ops > 30 && line_ops > 30,
        "expected many vector path move/line operators for plot traces and axes, got m={move_ops} l={line_ops}"
    );
    assert!(
        content_text.lines().any(|line| line.trim() == "S")
            || content_text.lines().any(|line| line.trim() == "s")
            || content_text.lines().any(|line| line.trim() == "B"),
        "vector stroke operators expected"
    );
    assert!(
        content_text.lines().any(|line| line.trim() == "f")
            || content_text.lines().any(|line| line.trim() == "f*")
            || content_text.lines().any(|line| line.trim() == "B"),
        "vector fill operators expected"
    );
    assert!(
        content_text.contains(" d"),
        "dashed vector stroke operator expected for styled trace/marker"
    );
    assert!(
        content_text.contains("Tj") || content_text.contains("TJ"),
        "tick/unit labels exported as PDF text"
    );

    // Deterministic export and no plot error placeholder text leaks.
    let second = export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap();
    assert!(second.starts_with(b"%PDF-"));
    assert!(second.len() > 1000);
    assert!(
        !displays.iter().any(|region| match &region.kind {
            RegionDisplayKind::Plot { render, .. } => render.error.is_some(),
            _ => false,
        }),
        "fixture plots render without errors"
    );
}

#[test]
fn invalid_plot_expression_surfaces_inline_error_and_recovers_when_fixed() {
    let dir = temp_dir("errors");
    let ws = live_plots_worksheet();
    let (mut app, _path) = app_for_worksheet(&dir, "errors", &ws);
    let plot_id = 3;
    assert!(app.set_plot_field_value(plot_id, PlotFieldId::TraceY(0), "missing_symbol(x)"));
    let (_, render) = plot_display(&app, plot_id);
    assert!(!render.is_ok());
    assert!(render.error.is_some());
    let error_text = render.error.as_deref().unwrap().to_string();
    assert!(
        error_text.contains("missing_symbol") || error_text.contains("undefined"),
        "unexpected error text: {error_text}"
    );
    assert!(
        !render.fields.is_empty(),
        "inline placeholders stay editable"
    );
    let summary = app.accessible_summary();
    assert!(summary.contains("1 error"), "{summary}");
    assert!(app.set_plot_field_value(plot_id, PlotFieldId::TraceY(0), "f(x) * 1 m"));
    let (_, render) = plot_display(&app, plot_id);
    assert!(render.is_ok(), "{:?}", render.error);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fresh_plot_add_and_remove_trace_controls_preserve_remaining_traces() {
    let dir = temp_dir("fresh-traces");
    let mut app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    let id = app
        .create_plot_on_current_page(mathcrab_plot::PlotKind::Xy)
        .expect("create blank XY plot");
    app.finish_plot_field_edit();
    let (initial, _) = plot_display(&app, id);
    assert_eq!(initial.plot.traces.len(), 1);
    assert!(initial.plot.traces[0].y_expr.is_none());

    // Add Trace appends a second editable slot to the placeholder row.
    assert!(app.apply_plot_ribbon_action(RibbonAction::PlotAddTrace));
    let (plot, render) = plot_display(&app, id);
    assert_eq!(plot.plot.traces.len(), 2);
    assert_eq!(app.active_plot_trace(), 1);
    assert_eq!(
        render
            .fields
            .iter()
            .filter(|field| matches!(field.id, PlotFieldId::TraceY(_)))
            .count(),
        2
    );

    app.set_plot_field_value(id, PlotFieldId::TraceY(0), "sin(x)");
    app.select_plot_trace(0);
    assert!(app.apply_plot_ribbon_action(RibbonAction::PlotSetColor(Color::RED)));
    assert_eq!(plot_display(&app, id).0.plot.traces[0].color, Color::RED);

    app.select_plot_trace(1);
    assert!(app.apply_plot_ribbon_action(RibbonAction::PlotDeleteTrace));
    let (plot, render) = plot_display(&app, id);
    assert_eq!(plot.plot.traces.len(), 1);
    assert_eq!(
        plot.plot.traces[0].y_expr.as_deref(),
        Some("sin(x)"),
        "deleting another trace keeps the remaining expression"
    );
    assert_eq!(
        plot.plot.traces[0].color,
        Color::RED,
        "deleting a trace preserves remaining custom colors"
    );
    assert!(render.is_ok(), "{:?}", render.error);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn plot_tab_cycle_ctrl_g_addtrace_focus_and_legend_toggle_headless() {
    let dir = temp_dir("interactions");
    let app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);

    // Ctrl+2 inserts an XY plot and focuses its first trace expression.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
    harness.run();
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(0)))
    );

    // Ctrl+G converts the Latin letter before the caret to Greek in a plot
    // expression field.
    harness.event(egui::Event::Text("sin(q".into()));
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::G);
    harness.run();
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(0)))
    );
    harness.key_press(egui::Key::Enter);
    harness.run();
    let (plot, _) = plot_display(harness.state(), 0);
    assert_eq!(plot.plot.traces[0].y_expr.as_deref(), Some("sin(θ)"));

    harness
        .state_mut()
        .set_plot_field_value(0, PlotFieldId::TraceY(0), "sin(x)");
    harness.run();

    // Tab / Shift+Tab cycle through the plot's own fields instead of leaving
    // the plot for app chrome.
    harness.key_press(egui::Key::Tab);
    harness.run();
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(0)))
    );
    let expected_order = [
        PlotFieldId::XExpression,
        PlotFieldId::XMin,
        PlotFieldId::XTickStep,
        PlotFieldId::XMax,
        PlotFieldId::YMin,
        PlotFieldId::YTickStep,
        PlotFieldId::YMax,
        PlotFieldId::TraceY(0),
    ];
    for expected in expected_order {
        harness.key_press(egui::Key::Tab);
        harness.run();
        assert_eq!(
            harness.state().plot_field_editing(),
            Some((0, expected)),
            "Tab must stay inside plot fields"
        );
    }
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    harness.run();
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::YMax))
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().plot_field_editing(), None);

    // Escaping editing leaves the plot selected; Shift+Tab starts at the last
    // field so keyboard traversal can enter from either direction.
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    harness.run();
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::YMax))
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().plot_field_editing(), None);

    // Clicking Add Trace focuses the newly added trace expression.
    harness.get_by_label("Plot").click();
    harness.run();
    harness.get_by_label("Add trace").click();
    harness.run();
    let (plot, _) = plot_display(harness.state(), 0);
    let new_trace = plot.plot.traces.len() - 1;
    assert_eq!(new_trace, 1);
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(new_trace)))
    );
    // Tab from the second trace advances to X, and Shift+Tab returns.
    harness.key_press(egui::Key::Tab);
    harness.run();
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::XExpression))
    );
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    harness.run();
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(new_trace)))
    );
    harness.event(egui::Event::Text("cos(x)".into()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    let (plot, _) = plot_display(harness.state(), 0);
    assert_eq!(
        plot.plot.traces[new_trace].y_expr.as_deref(),
        Some("cos(x)")
    );

    // Toggling Legend ON renders a visible legend with trace expressions;
    // toggling it OFF removes the legend again.
    harness.get_by_label("Legend").click();
    harness.run();
    harness.get_by_label("Top left").click();
    harness.run();
    let (plot, render) = plot_display(harness.state(), 0);
    assert!(plot.plot.legend.visible);
    for label in ["sin(x)", "cos(x)"] {
        assert!(
            render.scene.ops.iter().any(|op| matches!(
                op,
                mathcrab_plot::PlotDrawOp::Text { text, .. } if text == label
            )),
            "legend must render trace expression {label}"
        );
    }
    harness.get_by_label("Legend").click();
    harness.run();
    harness.get_by_label("No legend").click();
    harness.run();
    let (plot, render) = plot_display(harness.state(), 0);
    assert!(!plot.plot.legend.visible);
    assert!(!render.scene.ops.iter().any(|op| matches!(
        op,
        mathcrab_plot::PlotDrawOp::Text { text, .. } if text == "sin(x)"
    )));

    // Ctrl+G works for polar plots too: 1+cos(q) becomes 1+cos(θ), which
    // evaluates live and uses standard 30° angular ticks.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num4);
    harness.run();
    let polar_id = 1;
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((polar_id, PlotFieldId::TraceY(0)))
    );
    harness.event(egui::Event::Text("1+cos(q".into()));
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::G);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    let (polar, polar_render) = plot_display(harness.state(), polar_id);
    assert_eq!(polar.plot.traces[0].r_expr.as_deref(), Some("1 + cos(θ)"));
    assert!(polar_render.is_ok(), "{:?}", polar_render.error);
    let evaluated = polar_render.evaluated.as_ref().unwrap();
    assert!(evaluated.traces[0].point_count > 32);
    let tick_values: Vec<f64> = evaluated.x_axes[0]
        .ticks
        .iter()
        .map(|tick| tick.value)
        .collect();
    assert_eq!(&tick_values[..3], &[0.0, 30.0, 60.0]);
    assert!(
        evaluated.x_axes[0]
            .ticks
            .iter()
            .any(|tick| tick.label == "90°")
    );

    // The Legend toggle renders a polar legend with the r(θ) expression too.
    assert!(
        harness
            .state_mut()
            .apply_plot_ribbon_action(RibbonAction::PlotSetLegend(Some(LegendPosition::TopLeft)))
    );
    harness.run();
    let (polar, polar_render) = plot_display(harness.state(), polar_id);
    assert!(polar.plot.legend.visible);
    assert!(polar_render.scene.ops.iter().any(|op| matches!(
        op,
        mathcrab_plot::PlotDrawOp::Text { text, .. } if text == "1 + cos(θ)"
    )));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn committed_plots_fixture_is_canonical_and_renders_without_errors() {
    let fixture = include_str!("../fixtures/plots.mcrab");
    let worksheet = from_mcrab_str(fixture).expect("fixture parses strictly");
    assert_eq!(
        to_mcrab_string(&worksheet).expect("re-serialize fixture"),
        fixture,
        "committed plots fixture must stay canonical"
    );
    let displays = evaluate_worksheet(&worksheet);
    let plots: Vec<_> = displays
        .iter()
        .filter(|region| matches!(region.kind, RegionDisplayKind::Plot { .. }))
        .collect();
    assert_eq!(plots.len(), 2);
    for region in plots {
        let RegionDisplayKind::Plot { render, .. } = &region.kind else {
            unreachable!()
        };
        assert!(render.is_ok(), "fixture plot error: {:?}", render.error);
    }
}

#[test]
#[ignore = "fixture generator; run with --ignored to refresh tests/fixtures/plots.mcrab"]
fn generate_plots_fixture() {
    let ws = live_plots_worksheet();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("plots.mcrab");
    fs::write(&path, to_mcrab_string(&ws).unwrap()).unwrap();
}

#[test]
fn dragging_from_a_plot_field_moves_the_plot_and_clicking_edits_it() {
    let dir = temp_dir("field-drag");
    let mut ws = Worksheet::new("Field drag");
    let mut plot = PlotRegion::xy();
    plot.plot.traces = vec![TraceSpec::function("sin(x)")];
    plot.x_expression = Some("x".into());
    let id = ws.add(Position { x: 100.0, y: 100.0 }, RegionKind::Plot(plot));
    // Settled margins, with the grid lines at multiples of a square.
    ws.margins_fitted = true;
    ws.page_margins = Some(mathcrab_document::PageMargins {
        right: 79.2,
        ..mathcrab_document::PageMargins::uniform(72.0)
    });
    let (app, _) = app_for_worksheet(&dir, "field-drag", &ws);
    let mut harness = build_harness(app);
    let canvas_min = harness.get_by_label("Worksheet canvas").rect().min;

    // An empty axis limit is clickable only once the plot is selected; a trace
    // expression is always on screen.
    for field in [PlotFieldId::YMax, PlotFieldId::XMin, PlotFieldId::TraceY(0)] {
        assert!(harness.state_mut().select_region(id));
        harness.run();
        let field_pos = |app: &MathcrabApp| {
            let (_, render) = plot_display(app, id);
            let rect = render.fields.iter().find(|f| f.id == field).unwrap().rect;
            let region = app.sheet().regions.iter().find(|r| r.id == id).unwrap();
            let page = app.sheet().page_origin(region.page);
            let screen = app.view_model().view.doc_to_screen(Point {
                x: page.x + region.pos.x + REGION_PADDING + rect.x + rect.width * 0.5,
                y: page.y + region.pos.y + REGION_PADDING + rect.y + rect.height * 0.5,
            });
            egui::pos2(canvas_min.x + screen.x, canvas_min.y + screen.y)
        };
        // Hovering paints the slot hint without changing any state.
        let start = field_pos(harness.state());
        harness.hover_at(start);
        harness.run();
        assert_eq!(harness.state().plot_field_editing(), None);

        let before = harness.state().document().worksheet.region(id).unwrap().pos;
        let zoom = harness.state().view_model().view.zoom();
        // Dropped regions land on the nearest grid point.
        let snap = |value: f32| (value / GRID_PT).round() * GRID_PT;
        drag_at(&mut harness, start, start + egui::vec2(30.0, 24.0));
        let after = harness.state().document().worksheet.region(id).unwrap().pos;
        assert!(
            (after.x - snap(before.x + 30.0 / zoom)).abs() < 0.01
                && (after.y - snap(before.y + 24.0 / zoom)).abs() < 0.01,
            "{field:?} drag moves the plot: {before:?} -> {after:?}"
        );
        assert_eq!(harness.state().plot_field_editing(), None, "{field:?}");
        assert_eq!(
            harness.state().view_model().selected_region,
            Some(id),
            "{field:?}"
        );

        let target = field_pos(harness.state());
        click_at(&mut harness, target);
        assert_eq!(
            harness.state().plot_field_editing(),
            Some((id, field)),
            "click edits {field:?}"
        );
        assert_eq!(
            harness.state().document().worksheet.region(id).unwrap().pos,
            after,
            "a click leaves the plot in place"
        );

        // Inside the field being edited a drag marks math, as in any other
        // math, and the plot stays where it is.
        drag_at(&mut harness, target, target + egui::vec2(-8.0, 0.0));
        assert_eq!(
            harness.state().plot_field_editing(),
            Some((id, field)),
            "{field:?}"
        );
        let unmoved = harness.state().document().worksheet.region(id).unwrap().pos;
        assert_eq!(unmoved, after);
        harness.key_press(egui::Key::Escape);
        harness.run();
        harness.key_press(egui::Key::Escape);
        harness.run();
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn new_plots_never_cover_other_blocks() {
    let dir = temp_dir("no-overlap");
    let mut worksheet = Worksheet::new("Free places");
    let spot = Position { x: 72.0, y: 80.0 };
    worksheet.add(spot, math("a := 2"));
    let (mut app, _) = app_for_worksheet(&dir, "free", &worksheet);
    let pages = app.document().worksheet.pages.len();
    let mut plots = Vec::new();
    for _ in 0..4 {
        plots.push(app.create_plot(PlotKind::Xy, 0, spot).unwrap());
    }
    let sheet = &app.document().worksheet;
    assert!(sheet.pages.len() > pages, "the last plot needs a new page");
    let mut boxes: Vec<(usize, f32, f32)> = plots
        .iter()
        .map(|&id| {
            let top = sheet.region(id).unwrap().pos.y;
            let height = sheet.region_size(id).unwrap().height;
            (sheet.region_page(id).unwrap(), top, top + height)
        })
        .collect();
    boxes.insert(0, (0, spot.y, spot.y + 14.0));
    for pair in boxes.windows(2) {
        let ((page, _, end), (next_page, start, _)) = (pair[0], pair[1]);
        assert!(next_page > page || start >= end, "{boxes:?}");
    }
    // The new page belongs to the same undo step as the plot.
    while app.document().worksheet.pages.len() > pages {
        assert!(app.undo());
    }
    assert!(app.document().worksheet.region(plots[3]).is_none());
    let _ = fs::remove_dir_all(dir);
}

/// Fields, plot area and evaluated curve while an expression is being typed.
#[test]
fn a_plot_expression_is_edited_like_any_other_math() {
    let dir = temp_dir("math-fields");
    let app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
    harness.run();
    let type_text = |harness: &mut Harness<'_, MathcrabApp>, text: &str| {
        for ch in text.chars() {
            harness.event(egui::Event::Text(ch.to_string()));
            harness.run();
        }
    };
    let field = |app: &MathcrabApp, id| {
        let fields = plot_display(app, 0).1.fields;
        fields.into_iter().find(|field| field.id == id).unwrap()
    };
    let samples = |app: &MathcrabApp| {
        let evaluated = plot_display(app, 0).1.evaluated.unwrap();
        evaluated.traces.first().map(|trace| trace.segments.clone())
    };

    type_text(&mut harness, "sin(x)");
    let one_line = field(harness.state(), PlotFieldId::TraceY(0));
    let area = plot_display(harness.state(), 0).1.plot_area();
    let sine = samples(harness.state());
    assert!(sine.is_some());

    // An unfinished fraction is drawn as one and the curve stays.
    type_text(&mut harness, "/");
    let fraction = field(harness.state(), PlotFieldId::TraceY(0));
    assert!(matches!(
        fraction.math.as_ref().unwrap().layout,
        mathcrab_render::LayoutBox::Fraction(_)
    ));
    assert!(plot_display(harness.state(), 0).1.is_ok());
    assert_eq!(samples(harness.state()), sine);
    assert_eq!(
        plot_display(harness.state(), 0).0.plot.traces[0]
            .y_expr
            .as_deref(),
        Some("sin(x)"),
        "the worksheet keeps the last complete expression"
    );

    // Its row is taller and the plot makes room for it.
    type_text(&mut harness, "x");
    let fraction = field(harness.state(), PlotFieldId::TraceY(0));
    assert!(fraction.rect.height > one_line.rect.height + 5.0);
    let math = fraction.math.as_ref().unwrap();
    assert_eq!(math.font_size, one_line.font_size);
    assert!(math.layout.height().0 <= fraction.rect.height);
    let smaller = plot_display(harness.state(), 0).1.plot_area();
    assert!(smaller.y > area.y && smaller.height < area.height);
    assert_ne!(samples(harness.state()), sine, "the plot follows");

    // A name that does not exist yet keeps the curve too, until it is left.
    let good = samples(harness.state());
    type_text(&mut harness, "yy");
    assert_eq!(samples(harness.state()), good);
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();

    // `:`, `=` and `→` have no meaning here.
    type_text(&mut harness, ":=");
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Period);
    harness.run();
    assert_eq!(
        field(harness.state(), PlotFieldId::TraceY(0)).value,
        "sin(x) / x"
    );

    // Arrow keys walk from one expression into the next.
    type_text(&mut harness, ",cos(x)");
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(1)))
    );
    harness.key_press(egui::Key::ArrowUp);
    harness.run();
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(0)))
    );
    // The first press leaves the denominator.
    for _ in 0..2 {
        harness.key_press(egui::Key::ArrowRight);
        harness.run();
    }
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(1)))
    );

    // Clearing an expression and pressing Backspace once more removes it.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    assert_eq!(plot_display(harness.state(), 0).0.plot.traces.len(), 2);
    harness.key_press(egui::Key::Backspace);
    harness.run();
    assert_eq!(plot_display(harness.state(), 0).0.plot.traces.len(), 1);
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(0)))
    );

    // Tab stops at empty boxes before it leaves for the next field.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.event(egui::Event::Paste("▯ + ▯".into()));
    harness.run();
    harness.key_press(egui::Key::Home);
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(0)))
    );
    harness.key_press(egui::Key::Tab);
    harness.run();
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::XExpression))
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().plot_field_editing(), None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opening_a_plot_expression_does_not_change_the_worksheet() {
    let dir = temp_dir("untouched-field");
    let mut ws = Worksheet::new("Untouched");
    let mut plot = PlotRegion::xy();
    plot.plot.traces = vec![TraceSpec::function("2*sin(x)+1")];
    let id = ws.add(Position { x: 100.0, y: 100.0 }, RegionKind::Plot(plot));
    let (mut app, _) = app_for_worksheet(&dir, "untouched", &ws);
    assert!(app.begin_plot_field_edit(id, PlotFieldId::TraceY(0)));
    assert!(!app.finish_plot_field_edit());
    assert!(!app.document().dirty);
    let trace = &plot_display(&app, id).0.plot.traces[0];
    assert_eq!(trace.y_expr.as_deref(), Some("2*sin(x)+1"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn titles_and_names_are_typed_in_one_window() {
    let dir = temp_dir("titles");
    let mut ws = Worksheet::new("Titles");
    let mut plot = PlotRegion::xy();
    plot.plot.traces = vec![TraceSpec::function("sin(x)")];
    let id = ws.add(Position { x: 100.0, y: 100.0 }, RegionKind::Plot(plot));
    let (app, _) = app_for_worksheet(&dir, "titles", &ws);
    let mut harness = build_harness(app);
    assert!(harness.state_mut().select_region(id));
    harness.state_mut().open_plot_titles();
    harness.run();
    harness.run();
    // The first field has the keyboard, Tab goes to the next one.
    for text in ["Load", "Time", "Force", "Beam"] {
        harness.event(egui::Event::Text(text.into()));
        harness.run();
        harness.key_press(egui::Key::Tab);
        harness.run();
    }
    harness.key_press(egui::Key::Enter);
    harness.run();
    let (plot, render) = plot_display(harness.state(), id);
    assert_eq!(plot.plot.title, "Load");
    assert_eq!(plot.plot.x_axes[0].label.as_deref(), Some("Time"));
    assert_eq!(plot.plot.y_axes[0].label.as_deref(), Some("Force"));
    assert_eq!(plot.plot.traces[0].name.as_deref(), Some("Beam"));
    for label in ["Load", "Time", "Force", "Beam"] {
        assert!(render.scene.ops.iter().any(|op| matches!(
            op,
            mathcrab_plot::PlotDrawOp::Text { text, .. } if text == label
        )));
    }
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(plot_display(harness.state(), id).0.plot.title, "");
    let _ = fs::remove_dir_all(&dir);
}
