//! WP-37 integration tests for contour plots and interactive 3D plots.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use flate2::read::ZlibDecoder;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{REGION_PADDING, RegionDisplayKind, evaluate_worksheet, load_document};
use mathcrab_app::export::{PageSelection, export_pdf_from_regions, export_worksheet_pdf};
use mathcrab_app::plot_ui::PlotFieldId;
use mathcrab_app::ribbon_model::RibbonAction;
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{
    Page, PlotRegion, Position, RegionKind, Size, Worksheet, from_mcrab_str, to_mcrab_string,
};
use mathcrab_parser::parse_statement;
use mathcrab_plot::{AxisSpec, Color, ColorMap, ContourSpec, Plot3DSpec, Projection, TraceSpec};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("mathcrab-wp37-{}-{label}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn math(source: &str) -> RegionKind {
    RegionKind::Math(parse_statement(source).expect("parse math fixture"))
}

fn plots_worksheet() -> Worksheet {
    let mut ws = Worksheet::new("Contour and 3D plots");
    ws.pages = vec![Page {
        width: 792.0,
        height: 612.0,
    }];
    ws.add(
        Position { x: 72.0, y: 32.0 },
        math("f(x, y) := sin(sqrt(x^2 + y^2))"),
    );

    let mut contour = PlotRegion::contour();
    contour.plot.title = "Sombrero contour".into();
    contour.plot.x_axes = vec![AxisSpec::new().with_range(-7.5, 7.5).with_label("x")];
    contour.plot.y_axes = vec![AxisSpec::new().with_range(-7.5, 7.5).with_label("y")];
    contour.plot.traces = vec![TraceSpec::data("f(x, y)").with_name("f")];
    contour.plot.contour = Some(ContourSpec {
        show_labels: true,
        ..ContourSpec::default()
    });
    let contour_id = ws.add(Position { x: 72.0, y: 84.0 }, RegionKind::Plot(contour));
    ws.set_region_size(
        contour_id,
        Some(Size {
            width: 330.0,
            height: 280.0,
        }),
    );

    let mut plot3d = PlotRegion::plot3d();
    plot3d.plot.title = "Sombrero 3D".into();
    plot3d.plot.x_axes = vec![AxisSpec::new().with_range(-7.5, 7.5).with_label("x")];
    plot3d.plot.y_axes = vec![AxisSpec::new().with_range(-7.5, 7.5).with_label("y")];
    plot3d.plot.traces = vec![TraceSpec::data("f(x, y)").with_name("surface")];
    plot3d.plot.plot3d = Some(Plot3DSpec {
        grid_resolution: 25,
        ..Plot3DSpec::default()
    });
    let plot3d_id = ws.add(Position { x: 420.0, y: 84.0 }, RegionKind::Plot(plot3d));
    ws.set_region_size(
        plot3d_id,
        Some(Size {
            width: 330.0,
            height: 290.0,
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

fn plot_display(
    app: &MathcrabApp,
    region_id: u64,
) -> (PlotRegion, mathcrab_app::plot_ui::PlotRenderData) {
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
fn contour_and_3d_regions_evaluate_render_and_export_vector_pdf() {
    let dir = temp_dir("roundtrip");
    let ws = plots_worksheet();
    let encoded = to_mcrab_string(&ws).unwrap();
    assert!(encoded.contains("\"plot_kind\": \"contour\""));
    assert!(encoded.contains("\"plot_kind\": \"plot3d\""));
    let decoded = from_mcrab_str(&encoded).unwrap();
    assert_eq!(decoded, ws);

    let path = dir.join("plots.mcrab");
    fs::write(&path, &encoded).unwrap();
    assert_eq!(load_document(&path).unwrap().worksheet, ws);

    let displays = evaluate_worksheet(&ws);
    let plot_regions: Vec<_> = displays
        .iter()
        .filter(|region| matches!(region.kind, RegionDisplayKind::Plot { .. }))
        .collect();
    assert_eq!(plot_regions.len(), 2);
    let contour_region = plot_regions
        .iter()
        .find(|region| matches!(&region.kind, RegionDisplayKind::Plot { plot, .. } if plot.plot.kind == mathcrab_plot::PlotKind::Contour))
        .unwrap();
    let plot3d_region = plot_regions
        .iter()
        .find(|region| matches!(&region.kind, RegionDisplayKind::Plot { plot, .. } if plot.plot.kind == mathcrab_plot::PlotKind::Plot3D))
        .unwrap();

    let RegionDisplayKind::Plot { plot, render } = &contour_region.kind else {
        unreachable!()
    };
    assert!(render.is_ok(), "contour error: {:?}", render.error);
    assert_eq!(plot.plot.kind, mathcrab_plot::PlotKind::Contour);
    let evaluated = render.evaluated.as_ref().unwrap();
    let contour = evaluated.contour.as_ref().expect("contour data");
    assert!(contour.grid.is_some());
    assert!(!contour.bands().is_empty());
    assert!(!contour.isolines.is_empty());
    let polygon_count = render
        .scene
        .ops
        .iter()
        .filter(|op| matches!(op, mathcrab_plot::PlotDrawOp::Polygon { .. }))
        .count();
    assert!(polygon_count > 100);
    assert!(
        render
            .scene
            .ops
            .iter()
            .any(|op| matches!(op, mathcrab_plot::PlotDrawOp::Polyline { .. }))
    );
    assert!(
        render
            .fields
            .iter()
            .any(|field| { field.id == PlotFieldId::TraceY(0) && field.value == "f(x, y)" })
    );

    let RegionDisplayKind::Plot { plot, render } = &plot3d_region.kind else {
        unreachable!()
    };
    assert!(render.is_ok(), "3D error: {:?}", render.error);
    assert_eq!(plot.plot.kind, mathcrab_plot::PlotKind::Plot3D);
    let evaluated = render.evaluated.as_ref().unwrap();
    let plot3d = evaluated.plot3d.as_ref().expect("3D data");
    assert_eq!(plot3d.traces.len(), 1);
    assert!(plot3d.traces[0].geometry.point_count() > 100);
    let polygon_count = render
        .scene
        .ops
        .iter()
        .filter(|op| matches!(op, mathcrab_plot::PlotDrawOp::Polygon { .. }))
        .count();
    assert!(polygon_count > 400);
    let text_ops: Vec<&str> = render
        .scene
        .ops
        .iter()
        .filter_map(|op| match op {
            mathcrab_plot::PlotDrawOp::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(text_ops.contains(&"Sombrero 3D"));
    assert!(text_ops.contains(&"x") && text_ops.contains(&"y") && text_ops.contains(&"z"));

    // Direct vector PDF export contains polygons/lines and no error banner.
    let bytes = export_pdf_from_regions(&ws.title, &ws.pages, &displays, PageSelection::AllPages)
        .expect("PDF export from regions");
    assert!(bytes.starts_with(b"%PDF-"));
    assert!(bytes.len() > 5000);
    let content = decompress_pdf_streams(&bytes);
    let content_text = String::from_utf8_lossy(&content);
    let tokens: Vec<&str> = content_text.split_whitespace().collect();
    let move_ops = tokens.iter().filter(|token| **token == "m").count();
    let line_ops = tokens.iter().filter(|token| **token == "l").count();
    let fill_ops = tokens
        .iter()
        .filter(|token| matches!(**token, "f" | "f*" | "B"))
        .count();
    assert!(
        move_ops > 500 && line_ops > 500,
        "expected many vector path ops, got m={move_ops} l={line_ops}"
    );
    assert!(
        fill_ops > 100,
        "expected vector polygon fills, got {fill_ops}"
    );
    assert!(!content_text.contains("Plot error"));

    let exported = export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap();
    assert!(exported.starts_with(b"%PDF-"));
    assert!(exported.len() > 5000);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ribbon_insert_toggles_and_shortcuts_create_contour_and_3d_plots() {
    let dir = temp_dir("ribbon");
    let app = MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);

    // Ctrl+5 inserts a contour plot and focuses the Z placeholder.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num5);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 1);
    let (contour, render) = plot_display(harness.state(), 0);
    assert_eq!(contour.plot.kind, mathcrab_plot::PlotKind::Contour);
    assert!(render.is_ok(), "{:?}", render.error);
    assert_eq!(
        harness.state().plot_field_editing(),
        Some((0, PlotFieldId::TraceY(0)))
    );
    harness.event(egui::Event::Text("sin(x)*cos(y)".into()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    let (contour, render) = plot_display(harness.state(), 0);
    assert_eq!(
        contour.plot.traces[0].data_expr.as_deref(),
        Some("sin(x) * cos(y)")
    );
    assert!(render.is_ok(), "{:?}", render.error);
    assert!(render.evaluated.unwrap().contour.unwrap().grid.is_some());

    // Ctrl+3 inserts a 3D plot and focuses its expression placeholder.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num3);
    harness.run();
    assert_eq!(harness.state().sheet().regions.len(), 2);
    let (plot3d, render) = plot_display(harness.state(), 1);
    assert_eq!(plot3d.plot.kind, mathcrab_plot::PlotKind::Plot3D);
    assert!(render.is_ok(), "{:?}", render.error);
    harness.event(egui::Event::Paste("sin(sqrt(x^2 + y^2))".into()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    let (plot3d, render) = plot_display(harness.state(), 1);
    assert_eq!(
        plot3d.plot.traces[0].data_expr.as_deref(),
        Some("sin(sqrt(x^2 + y^2))")
    );
    assert!(render.is_ok(), "{:?}", render.error);

    // Ribbon action toggles 3D properties and records undoable history.
    assert!(
        harness
            .state_mut()
            .apply_plot_ribbon_action(RibbonAction::PlotToggle3DWireframe)
    );
    assert!(
        harness
            .state_mut()
            .apply_plot_ribbon_action(RibbonAction::PlotToggle3DSurfaceFill)
    );
    assert!(
        harness
            .state_mut()
            .apply_plot_ribbon_action(RibbonAction::PlotToggle3DColormap)
    );
    assert!(
        harness
            .state_mut()
            .apply_plot_ribbon_action(RibbonAction::PlotSet3DColormap(ColorMap::Topographical))
    );
    assert!(
        harness
            .state_mut()
            .apply_plot_ribbon_action(RibbonAction::PlotToggle3DProjection)
    );
    harness.run();
    let (plot3d, _) = plot_display(harness.state(), 1);
    let spec = plot3d.plot.plot3d.unwrap();
    assert!(!spec.wireframe);
    assert!(!spec.surface_fill);
    assert!(spec.use_colormap); // selecting a palette re-enables colormap
    assert_eq!(spec.colormap, ColorMap::Topographical);
    assert_eq!(spec.projection, Projection::Orthographic);

    // Insert tab offers the plots, the Plot tab the 3D controls.
    harness.get_by_label("Insert").click();
    harness.run();
    assert!(harness.query_by_label("Contour").is_some());
    assert!(harness.query_by_label("3D plot").is_some());
    assert!(harness.state_mut().select_region(1));
    harness.run();
    harness.get_by_label("Plot").click();
    harness.run();
    assert!(harness.query_by_label("Wireframe").is_some());
    assert!(harness.query_by_label("Surface fill").is_some());
    assert!(harness.query_by_label("Colormap").is_some());
    assert!(harness.query_by_label("Palette").is_some());
    harness.get_by_label("Wireframe").click();
    harness.run();
    let (plot3d, _) = plot_display(harness.state(), 1);
    assert!(plot3d.plot.plot3d.unwrap().wireframe);

    // Undo restores the previous 3D spec.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    let (plot3d, _) = plot_display(harness.state(), 1);
    let spec = plot3d.plot.plot3d.unwrap();
    assert!(!spec.wireframe);
    assert_eq!(spec.projection, Projection::Orthographic);

    // Contour ribbon toggles.
    assert!(harness.state_mut().select_region(0));
    harness.run();
    let contour_id = 0;
    assert!(
        harness
            .state_mut()
            .apply_plot_ribbon_action(RibbonAction::PlotToggleContourFill)
    );
    let (contour, _) = plot_display(harness.state(), contour_id);
    assert!(!contour.plot.contour.unwrap().filled);
    assert!(
        harness
            .state_mut()
            .apply_plot_ribbon_action(RibbonAction::PlotToggleContourColorbar)
    );
    let (contour, _) = plot_display(harness.state(), contour_id);
    assert!(!contour.plot.contour.unwrap().show_colorbar);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mouse_drag_orbits_3d_camera_and_scroll_zooms() {
    let dir = temp_dir("orbit");
    let ws = plots_worksheet();
    let (app, _path) = app_for_worksheet(&dir, "orbit", &ws);
    let mut harness = build_harness(app);
    let plot3d_id = 2;

    let region_rect = harness.get_by_label_contains("3D plot region").rect();
    let zoom = harness.state().view_model().view.zoom();
    let (_, render) = plot_display(harness.state(), plot3d_id);
    let area = render.scene.plot_area;
    let center = egui::pos2(
        region_rect.min.x + (REGION_PADDING + area.x as f32 + area.width as f32 * 0.5) * zoom,
        region_rect.min.y + (REGION_PADDING + area.y as f32 + area.height as f32 * 0.5) * zoom,
    );
    let spec_before = plot_display(harness.state(), plot3d_id)
        .0
        .plot
        .plot3d
        .unwrap();
    let render_before = render.clone();

    drag_at(&mut harness, center, center + egui::vec2(48.0, 16.0));

    let (plot_after_drag, render_after_drag) = plot_display(harness.state(), plot3d_id);
    let spec_after = plot_after_drag.plot.plot3d.unwrap();
    assert!(
        (spec_after.yaw_deg - spec_before.yaw_deg).abs() > 5.0,
        "yaw must change: before={} after={}",
        spec_before.yaw_deg,
        spec_after.yaw_deg
    );
    assert!(
        (spec_after.pitch_deg - spec_before.pitch_deg).abs() > 1.0,
        "pitch must change"
    );
    assert!(render_after_drag.is_ok());
    assert_ne!(render_after_drag.scene.ops, render_before.scene.ops);
    assert!(render_after_drag.scene.ops.iter().any(|op| matches!(
        op,
        mathcrab_plot::PlotDrawOp::Polygon { points, .. }
            if points.first() != render_before.scene.ops.iter().find_map(|op| match op {
                mathcrab_plot::PlotDrawOp::Polygon { points, .. } => points.first(),
                _ => None,
            })
    )));

    // Scroll over the 3D plot scene zooms the 3D camera, not the worksheet.
    let zoom_before = plot_display(harness.state(), plot3d_id)
        .0
        .plot
        .plot3d
        .unwrap()
        .zoom;
    let worksheet_zoom_before = harness.state().view_model().view.zoom();
    harness.hover_at(center);
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 40.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run();
    let zoom_after = plot_display(harness.state(), plot3d_id)
        .0
        .plot
        .plot3d
        .unwrap()
        .zoom;
    assert!(
        (zoom_after - zoom_before).abs() > 1.0e-3,
        "3D zoom must change: before={zoom_before} after={zoom_after}"
    );
    assert!(
        (harness.state().view_model().view.zoom() - worksheet_zoom_before).abs() < 1.0e-6,
        "worksheet zoom must not change when scrolling over a 3D plot"
    );

    // One undo takes back the whole zoom, the next one the rotation.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    let spec = plot_display(harness.state(), plot3d_id)
        .0
        .plot
        .plot3d
        .unwrap();
    assert!((spec.zoom - zoom_before).abs() < 1e-9);
    assert!((spec.yaw_deg - spec_after.yaw_deg).abs() < 1e-9);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    let spec = plot_display(harness.state(), plot3d_id)
        .0
        .plot
        .plot3d
        .unwrap();
    assert!((spec.yaw_deg - spec_before.yaw_deg).abs() < 1e-9);

    // Over a plot that is not selected the wheel scrolls the page.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.state_mut().select_regions([]);
    harness.run();
    let pan_before = harness.state().view_model().view.pan();
    harness.hover_at(center);
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -40.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run();
    let zoom = plot_display(harness.state(), plot3d_id)
        .0
        .plot
        .plot3d
        .unwrap()
        .zoom;
    assert!((zoom - zoom_before).abs() < 1e-9);
    assert!(harness.state().view_model().view.pan().y < pan_before.y);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn minimum_size_contour_and_3d_regions_render() {
    let mut ws = plots_worksheet();
    let ids: Vec<u64> = ws
        .regions()
        .iter()
        .filter(|region| matches!(region.kind, RegionKind::Plot(_)))
        .map(|region| region.id)
        .collect();
    for id in ids {
        ws.set_region_size(
            id,
            Some(Size {
                width: mathcrab_app::plot_ui::MIN_PLOT_WIDTH_PT,
                height: mathcrab_app::plot_ui::MIN_PLOT_HEIGHT_PT,
            }),
        );
    }
    let displays = evaluate_worksheet(&ws);
    let plot_count = displays
        .iter()
        .filter(|region| matches!(region.kind, RegionDisplayKind::Plot { .. }))
        .count();
    assert_eq!(plot_count, 2);
    for region in &displays {
        if let RegionDisplayKind::Plot { plot, render } = &region.kind {
            assert!(
                render.is_ok(),
                "{:?} at minimum size: {:?}",
                plot.plot.kind,
                render.error
            );
        }
    }
}

#[test]
fn plot3d_supports_create_mesh_and_matrix_traces_through_app() {
    let dir = temp_dir("mesh");
    let mut ws = Worksheet::new("CreateMesh app");
    ws.pages = vec![Page {
        width: 792.0,
        height: 612.0,
    }];
    ws.add(
        Position { x: 40.0, y: 24.0 },
        math("saddle(u, v) := [u, v, u^2 - v^2]"),
    );
    let mut plot3d = PlotRegion::plot3d();
    plot3d.plot.traces = vec![
        TraceSpec::data("CreateMesh(saddle, 0, 1, 0, 1, 17, 17)")
            .with_name("mesh")
            .with_color(Color::GREEN),
    ];
    plot3d.plot.plot3d = Some(Plot3DSpec {
        grid_resolution: 17,
        colormap: ColorMap::Grayscale,
        ..Plot3DSpec::default()
    });
    let id = ws.add(Position { x: 40.0, y: 72.0 }, RegionKind::Plot(plot3d));
    ws.set_region_size(
        id,
        Some(Size {
            width: 340.0,
            height: 300.0,
        }),
    );
    let (app, _path) = app_for_worksheet(&dir, "mesh", &ws);
    let (_, render) = plot_display(&app, id);
    assert!(render.is_ok(), "{:?}", render.error);
    let evaluated = render.evaluated.as_ref().unwrap();
    let plot3d = evaluated.plot3d.as_ref().unwrap();
    assert_eq!(plot3d.traces.len(), 1);
    assert!(
        render
            .scene
            .ops
            .iter()
            .any(|op| matches!(op, mathcrab_plot::PlotDrawOp::Polygon { .. }))
    );

    let _ = fs::remove_dir_all(&dir);
}
