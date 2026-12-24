//! WP-42 acceptance tests: Functions Ribbon tab and searchable All Functions
//! browser, Input/Output Ribbon tab with `mathcrab-io` wiring, Include
//! Worksheet resolution/reload, and interactive input controls driving live
//! incremental recalculation.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::controls::{
    self, DataImportKind, checkbox_control, choice_control, slider_control, textbox_control,
};
use mathcrab_app::document_regions::DocumentRegionKind;
use mathcrab_app::domain::RegionDisplayKind;
use mathcrab_app::include_sheets::IncludeStatus;
use mathcrab_app::ribbon_model::RibbonTab;
use mathcrab_app::startup::StartupOptions;
use mathcrab_core::{Number, Value};
use mathcrab_document::{
    ChoiceStyle, IncludeWorksheet, Page, Position, RegionKind, Size, Worksheet, read_mcrab_path,
    to_mcrab_string,
};
use mathcrab_parser::parse_statement;
use mathcrab_plot::{AxisSpec, Color, TraceSpec};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("mathcrab-wp42-{}-{label}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn math(source: &str) -> RegionKind {
    RegionKind::Math(
        parse_statement(source)
            .unwrap_or_else(|error| panic!("failed to parse math fixture {source:?}: {error}")),
    )
}

fn write_worksheet(dir: &Path, name: &str, worksheet: &Worksheet) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, to_mcrab_string(worksheet).unwrap()).unwrap();
    path
}

fn app_for_path(dir: &Path, path: &Path) -> MathcrabApp {
    let app = MathcrabApp::with_paths(
        StartupOptions {
            open: Some(path.to_path_buf()),
        },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(
        app.status_error().is_none(),
        "worksheet should load cleanly: {:?}",
        app.status_error()
    );
    app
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

fn evaluated_value(app: &MathcrabApp, id: u64) -> Value {
    let evaluation = app
        .evaluator()
        .evaluation(id)
        .unwrap_or_else(|| panic!("missing evaluation for region {id}"));
    evaluation
        .result
        .clone()
        .unwrap_or_else(|| panic!("region {id} has no result"))
        .unwrap_or_else(|error| panic!("region {id} failed: {error}"))
}

fn real_number(app: &MathcrabApp, id: u64) -> f64 {
    match evaluated_value(app, id) {
        Value::Number(Number::Real(value)) => value,
        other => panic!("expected real number for region {id}, got {other:?}"),
    }
}

const PROFILES: [(&str, f64); 3] = [("IPE 100", 10.3), ("IPE 160", 20.1), ("IPE 200", 28.5)];
const MATERIALS: [(&str, f64); 2] = [("Steel S235", 235.0), ("Aluminium 6061", 276.0)];

#[test]
fn functions_ribbon_tab_searchable_browser_and_template_insert_headless() {
    let dir = temp_dir("functions-browser");
    let ws = Worksheet::new("Functions browser");
    let path = write_worksheet(&dir, "functions.mcrab", &ws);
    let mut harness = build_harness(app_for_path(&dir, &path));

    harness.get_by_label("Math").click();
    harness.run();
    assert_eq!(harness.state().ribbon_tab(), RibbonTab::Math);

    // Toggle the side panel open via the Ribbon button.
    harness.get_by_label("All functions").click();
    harness.run();
    assert!(harness.state().functions_browser_open());
    assert!(harness.query_by_label("Search functions").is_some());

    // Live search filters results instantly; Bessel functions appear in their
    // category and the query shows signature/description.
    let search =
        harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Search functions");
    search.set_text_value_accesskit("bessel");
    harness.run();
    assert_eq!(harness.state().functions_browser().query(), "bessel");
    assert!(
        harness.query_all_by_label("J0").next().is_some(),
        "bessel search should show J0"
    );

    // Narrow to atan2, verify the signature/description and Insert it.
    let search =
        harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Search functions");
    search.set_text_value_accesskit("atan2");
    harness.run();
    let hint = harness.get_by_label("atan2").accesskit_node().description();
    assert!(
        hint.is_some_and(|hint| hint.contains("atan2(x, y)")),
        "browser should show the atan2 signature"
    );
    harness.get_by_label("atan2").click();
    harness.run();

    let editing = harness
        .state()
        .editing_region()
        .expect("inserting a function opens a math region");
    let source = harness
        .state()
        .editor()
        .region_source(editing)
        .unwrap_or_default()
        .to_string();
    assert!(
        source.starts_with("atan2(") && source.matches('▯').count() == 2,
        "expected atan2(▯, ▯) template, got {source:?}"
    );

    // Fill both placeholders using Tab navigation between argument slots.
    harness.event(egui::Event::Text("3".into()));
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    harness.event(egui::Event::Text("4".into()));
    harness.run();
    let filled = harness
        .state()
        .editor()
        .region_source(editing)
        .unwrap_or_default()
        .to_string();
    assert!(
        filled.contains("atan2(3, 4)"),
        "Tab should navigate from the first to the second function argument, got {filled:?}"
    );
    harness.key_press(egui::Key::Escape);
    harness.run();

    // Category filter combines with search and the browser toggles closed.
    harness.state_mut().functions_browser_mut().set_group(Some(
        mathcrab_app::functions_browser::FunctionBrowserGroup::Probability,
    ));
    harness.run();
    assert!(harness.query_by_label("atan2").is_none());
    harness.get_by_label("Close").click();
    harness.run();
    assert!(!harness.state().functions_browser_open());

    // Direct API keeps unknown names rejected and builds placeholders for
    // multi-argument functions.
    assert!(
        !harness
            .state_mut()
            .insert_function_from_browser("not_a_real_fn")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn input_output_ribbon_reads_csv_include_reload_and_cycle_status() {
    let dir = temp_dir("io-include");
    // Included library defines a variable consumed downstream.
    let mut library = Worksheet::new("Library");
    library.add(Position { x: 72.0, y: 72.0 }, math("lib_value := 4"));
    write_worksheet(&dir, "lib.mcrab", &library);

    // Root worksheet includes the library and evaluates a dependent formula.
    let mut root = Worksheet::new("Root");
    root.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Include(IncludeWorksheet {
            path: "lib.mcrab".into(),
            copy: None,
        }),
    );
    let result_id = root.add(
        Position { x: 72.0, y: 140.0 },
        math("result := lib_value * 3"),
    );
    let root_path = write_worksheet(&dir, "root.mcrab", &root);
    fs::write(dir.join("beam.csv"), "1,2\n3,4\n").unwrap();

    let mut harness = build_harness(app_for_path(&dir, &root_path));
    // Included definitions evaluate at the include's reading-order position.
    assert_eq!(real_number(harness.state(), result_id), 12.0);
    let include_status = harness
        .state()
        .sheet()
        .document_regions
        .iter()
        .find_map(|region| match &region.kind {
            DocumentRegionKind::Include { status, path } if path == "lib.mcrab" => {
                Some(status.clone())
            }
            _ => None,
        })
        .expect("include region display");
    assert!(include_status.is_loaded(), "{include_status:?}");
    assert_eq!(include_status.definitions(), 1);

    harness.get_by_label("Insert").click();
    harness.run();
    assert_eq!(harness.state().ribbon_tab(), RibbonTab::Insert);
    for label in [
        "CSV data…",
        "Excel data…",
        "Worksheet…",
        "Slider",
        "Check box",
        "Drop-down",
        "Input field",
        "Radio buttons",
    ] {
        let node = harness
            .query_by_label(label)
            .unwrap_or_else(|| panic!("Insert tab missing {label}"));
        assert!(
            node.rect().max.x <= 1280.0,
            "Insert tab control {label} overflowed 1280px: {:?}",
            node.rect()
        );
    }

    // Quick Data Import helper generates a READCSV definition evaluated
    // through the sandboxed mathcrab-io policy.
    let data_id = harness
        .state_mut()
        .insert_data_import_from_path(DataImportKind::Csv, &dir.join("beam.csv"))
        .expect("insert data import");
    harness.run();
    assert!(harness.state().status_error().is_none());
    let RegionKind::Math(statement) = &harness
        .state()
        .document()
        .worksheet
        .region(data_id)
        .unwrap()
        .kind
    else {
        panic!("data import region should be math");
    };
    assert_eq!(
        mathcrab_app::session::linear_source_for_statement(statement),
        "data := READCSV(\"beam.csv\")"
    );
    let Value::Matrix(matrix) = evaluated_value(harness.state(), data_id) else {
        panic!("READCSV should evaluate to a matrix");
    };
    assert_eq!((matrix.rows, matrix.cols), (2, 2));
    assert_eq!(matrix.data[0], Value::Number(Number::Real(1.0)));
    assert_eq!(matrix.data[3], Value::Number(Number::Real(4.0)));
    assert_eq!(harness.state().sheet().state_summary().errors, 0);

    // Updating the included worksheet on disk and reloading definitions
    // recalculates downstream regions cleanly.
    let mut library = Worksheet::new("Library updated");
    library.add(Position { x: 72.0, y: 72.0 }, math("lib_value := 10"));
    write_worksheet(&dir, "lib.mcrab", &library);
    harness.state_mut().reload_includes();
    harness.run();
    assert_eq!(real_number(harness.state(), result_id), 30.0);
    assert!(harness.state().status_notice().is_some());

    // Recursive includes report a visible cycle status instead of hanging.
    let mut cycle_a = Worksheet::new("Cycle A");
    cycle_a.add(
        Position::default(),
        RegionKind::Include(IncludeWorksheet {
            path: "cycle_b.mcrab".into(),
            copy: None,
        }),
    );
    write_worksheet(&dir, "cycle_a.mcrab", &cycle_a);
    let mut cycle_b = Worksheet::new("Cycle B");
    cycle_b.add(
        Position::default(),
        RegionKind::Include(IncludeWorksheet {
            path: "cycle_a.mcrab".into(),
            copy: None,
        }),
    );
    write_worksheet(&dir, "cycle_b.mcrab", &cycle_b);
    let mut cycle_root = Worksheet::new("Cycle root");
    let cycle_id = cycle_root.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Include(IncludeWorksheet {
            path: "cycle_a.mcrab".into(),
            copy: None,
        }),
    );
    let cycle_path = write_worksheet(&dir, "cycle_root.mcrab", &cycle_root);
    let cycle_app = app_for_path(&dir, &cycle_path);
    let cycle_display = cycle_app
        .sheet()
        .document_region(cycle_id)
        .expect("cycle include display");
    assert!(
        cycle_display
            .accessible_label()
            .contains("files include each other")
    );
    assert!(matches!(
        cycle_display.kind,
        DocumentRegionKind::Include {
            status: IncludeStatus::Cycle { .. },
            ..
        }
    ));
    let _ = fs::remove_dir_all(&dir);
}

fn controls_worksheet() -> (
    Worksheet,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
) {
    let mut ws = Worksheet::new("Interactive controls");
    ws.pages = vec![Page {
        width: 792.0,
        height: 612.0,
    }];
    let slider_id = ws.add(
        Position { x: 48.0, y: 40.0 },
        RegionKind::Control(slider_control(
            "load",
            "Load",
            0.0,
            100.0,
            5.0,
            25.0,
            Some("kN"),
        )),
    );
    let checkbox_id = ws.add(
        Position { x: 370.0, y: 48.0 },
        RegionKind::Control(checkbox_control("enabled", "Enabled", true, false)),
    );
    let combo_id = ws.add(
        Position { x: 48.0, y: 106.0 },
        RegionKind::Control(choice_control(
            "profile",
            "Beam profile",
            ChoiceStyle::DropDown,
            Some("cm^2"),
            &PROFILES,
            2,
        )),
    );
    let textbox_id = ws.add(
        Position { x: 370.0, y: 106.0 },
        RegionKind::Control(textbox_control("factor", "Factor", "2", None)),
    );
    let radio_id = ws.add(
        Position { x: 48.0, y: 180.0 },
        RegionKind::Control(choice_control(
            "material",
            "Material",
            ChoiceStyle::Radio,
            Some("MPa"),
            &MATERIALS,
            0,
        )),
    );

    let load_n_id = ws.add(Position { x: 420.0, y: 300.0 }, math("load / (1 kN) ="));
    let total_id = ws.add(
        Position { x: 420.0, y: 336.0 },
        math("load * factor / (1 kN) ="),
    );
    let flag_id = ws.add(Position { x: 420.0, y: 372.0 }, math("if(enabled, 1, 0) ="));
    let profile_n_id = ws.add(
        Position { x: 420.0, y: 408.0 },
        math("profile / (1 cm^2) ="),
    );
    let material_n_id = ws.add(
        Position { x: 420.0, y: 444.0 },
        math("material / (1 MPa) ="),
    );

    let mut plot = mathcrab_document::PlotRegion::xy();
    plot.plot.title = "Load response".into();
    plot.plot.x_axes = vec![AxisSpec::new().with_range(0.0, 10.0).with_label("x")];
    plot.plot.traces = vec![
        TraceSpec::function("load / (1 kN) * x + profile / (1 cm^2)")
            .with_name("y(x)")
            .with_color(Color::BLUE)
            .with_thickness(2.5),
    ];
    plot.x_expression = Some("x".into());
    plot.show_axis_expressions = false;
    plot.plot.legend.visible = true;
    let plot_id = ws.add(Position { x: 48.0, y: 292.0 }, RegionKind::Plot(plot));
    ws.set_region_size(
        plot_id,
        Some(Size {
            width: 340.0,
            height: 260.0,
        }),
    );
    (
        ws,
        slider_id,
        checkbox_id,
        combo_id,
        textbox_id,
        radio_id,
        load_n_id,
        total_id,
        flag_id,
        profile_n_id,
        material_n_id,
        plot_id,
    )
}

#[test]
fn interactive_controls_render_and_drive_live_downstream_recalculation() {
    let dir = temp_dir("controls-live");
    let (
        ws,
        slider_id,
        checkbox_id,
        combo_id,
        textbox_id,
        radio_id,
        load_n_id,
        total_id,
        flag_id,
        profile_n_id,
        material_n_id,
        plot_id,
    ) = controls_worksheet();
    let path = write_worksheet(&dir, "controls.mcrab", &ws);
    // Persist and reload through .mcrab preserves all controls canonically.
    let reloaded = read_mcrab_path(&path).unwrap();
    assert_eq!(reloaded, ws);

    let mut harness = build_harness(app_for_path(&dir, &path));
    assert_eq!(real_number(harness.state(), load_n_id), 25.0);
    assert_eq!(real_number(harness.state(), total_id), 50.0);
    assert_eq!(real_number(harness.state(), flag_id), 1.0);
    let profile_now = real_number(harness.state(), profile_n_id);
    assert!(
        (profile_now - 28.5).abs() < 1e-9,
        "profile_n = {profile_now}"
    );
    let material_now = real_number(harness.state(), material_n_id);
    assert!(
        (material_now - 235.0).abs() < 1e-9,
        "material_n = {material_now}"
    );
    let plot_ok = harness.state().sheet().regions.iter().any(|region| {
        region.id == plot_id
            && matches!(&region.kind, RegionDisplayKind::Plot { render, .. } if render.is_ok())
    });
    assert!(plot_ok, "plot region should evaluate cleanly");
    assert_eq!(harness.state().sheet().state_summary().errors, 0);

    // Slider SetValue drives downstream formula and plot incrementally.
    harness
        .get_by_role_and_label(egui::accesskit::Role::Slider, "Load (load)")
        .set_value_accesskit(60.0);
    harness.run();
    let RegionKind::Control(slider) = &harness
        .state()
        .document()
        .worksheet
        .region(slider_id)
        .unwrap()
        .kind
    else {
        panic!("slider control region");
    };
    match &slider.kind {
        mathcrab_document::ControlKind::Slider { value, .. } => {
            assert!((*value - 60.0).abs() < 1e-9, "slider value {value}");
        }
        other => panic!("expected slider, got {other:?}"),
    }
    assert_eq!(real_number(harness.state(), load_n_id), 60.0);
    assert_eq!(real_number(harness.state(), total_id), 120.0);
    let plot_ok = harness.state().sheet().regions.iter().any(|region| {
        region.id == plot_id
            && matches!(&region.kind, RegionDisplayKind::Plot { render, .. } if render.is_ok())
    });
    assert!(plot_ok, "plot should remain valid after slider change");

    // Interactive control edits participate in document undo/redo.
    assert!(harness.state_mut().undo());
    harness.run();
    let RegionKind::Control(slider) = &harness
        .state()
        .document()
        .worksheet
        .region(slider_id)
        .unwrap()
        .kind
    else {
        panic!("slider control region after undo");
    };
    assert!(matches!(
        slider.kind,
        mathcrab_document::ControlKind::Slider { value, .. } if (value - 25.0).abs() < 1e-9
    ));
    assert_eq!(real_number(harness.state(), load_n_id), 25.0);
    assert_eq!(real_number(harness.state(), total_id), 50.0);
    assert!(harness.state_mut().redo());
    harness.run();
    let RegionKind::Control(slider) = &harness
        .state()
        .document()
        .worksheet
        .region(slider_id)
        .unwrap()
        .kind
    else {
        panic!("slider control region after redo");
    };
    assert!(matches!(
        slider.kind,
        mathcrab_document::ControlKind::Slider { value, .. } if (value - 60.0).abs() < 1e-9
    ));
    assert_eq!(real_number(harness.state(), load_n_id), 60.0);
    assert_eq!(real_number(harness.state(), total_id), 120.0);

    // CheckBox toggles boolean state and downstream conditional math.
    harness
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Enabled (enabled)")
        .click();
    harness.run();
    let RegionKind::Control(checkbox) = &harness
        .state()
        .document()
        .worksheet
        .region(checkbox_id)
        .unwrap()
        .kind
    else {
        panic!("checkbox control region");
    };
    assert!(matches!(
        checkbox.kind,
        mathcrab_document::ControlKind::CheckBox { checked: false, .. }
    ));
    assert_eq!(real_number(harness.state(), flag_id), 0.0);

    // ComboBox selection updates the profile area and downstream formulas.
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "Beam profile (profile)")
        .click();
    harness.run();
    harness.get_by_label("IPE 100").click();
    harness.run();
    let RegionKind::Control(combo) = &harness
        .state()
        .document()
        .worksheet
        .region(combo_id)
        .unwrap()
        .kind
    else {
        panic!("combobox control region");
    };
    assert!(matches!(
        combo.kind,
        mathcrab_document::ControlKind::Choice { selected: 0, .. }
    ));
    let profile_after = real_number(harness.state(), profile_n_id);
    assert!(
        (profile_after - 10.3).abs() < 1e-9,
        "profile_n = {profile_after}"
    );

    // TextBox edits rebind the numeric factor variable live.
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "Factor (factor)")
        .set_text_value_accesskit("3.5");
    harness.run();
    let RegionKind::Control(textbox) = &harness
        .state()
        .document()
        .worksheet
        .region(textbox_id)
        .unwrap()
        .kind
    else {
        panic!("textbox control region");
    };
    assert!(matches!(
        &textbox.kind,
        mathcrab_document::ControlKind::TextBox { text, .. } if text == "3.5"
    ));
    assert_eq!(real_number(harness.state(), total_id), 210.0);

    // RadioButton selection updates the material yield strength.
    harness
        .get_by_role_and_label(egui::accesskit::Role::RadioButton, "Aluminium 6061")
        .click();
    harness.run();
    let RegionKind::Control(radio) = &harness
        .state()
        .document()
        .worksheet
        .region(radio_id)
        .unwrap()
        .kind
    else {
        panic!("radio control region");
    };
    assert!(matches!(
        radio.kind,
        mathcrab_document::ControlKind::Choice { selected: 1, .. }
    ));
    let material_after = real_number(harness.state(), material_n_id);
    assert!(
        (material_after - 276.0).abs() < 1e-9,
        "material_n = {material_after}"
    );

    // Input controls can also be inserted from the Input/Output Ribbon band.
    harness.get_by_label("Insert").click();
    harness.run();
    let inserted = harness
        .state_mut()
        .insert_input_control(mathcrab_app::ribbon_model::InputControlTool::Slider)
        .expect("insert slider control");
    harness.run();
    assert!(matches!(
        harness
            .state()
            .document()
            .worksheet
            .region(inserted)
            .unwrap()
            .kind,
        RegionKind::Control(_)
    ));
    // A new control has no name yet, so it cannot replace the existing `load`.
    let RegionKind::Control(inserted_control) = &harness
        .state()
        .document()
        .worksheet
        .region(inserted)
        .unwrap()
        .kind
    else {
        panic!("inserted control");
    };
    assert_eq!(inserted_control.variable, "");

    // Vertical slider keeps its bounds/orientation when authored directly.
    let vertical =
        controls::vertical_slider_control("height", "Height", 0.0, 10.0, 1.0, 4.0, Some("m"));
    let (source, stmt) = controls::control_definition(&vertical).unwrap();
    assert_eq!(source, "height := 4 m");
    let mut env = mathcrab_core::Environment::new();
    env.exec(&stmt).unwrap();
    let Value::Quantity(height) = env.get("height").unwrap() else {
        panic!("expected vertical slider quantity");
    };
    assert!((height.value.re() - 4.0).abs() < 1e-12);
    assert_eq!(height.dim.to_string(), "m");
    assert!(matches!(
        vertical.kind,
        mathcrab_document::ControlKind::Slider {
            orientation: mathcrab_document::SliderOrientation::Vertical,
            ..
        }
    ));
    let _ = fs::remove_dir_all(&dir);
}

fn control_of(app: &MathcrabApp, id: u64) -> &mathcrab_document::ControlRegion {
    match &app.document().worksheet.region(id).unwrap().kind {
        RegionKind::Control(control) => control,
        other => panic!("expected a control, got {other:?}"),
    }
}

fn slider_of(app: &MathcrabApp, id: u64) -> (f64, f64, f64) {
    match control_of(app, id).kind {
        mathcrab_document::ControlKind::Slider {
            min, max, value, ..
        } => (min, max, value),
        ref other => panic!("expected a slider, got {other:?}"),
    }
}

#[test]
fn a_new_slider_is_set_up_in_its_panel_and_drives_math_while_it_is_dragged() {
    use egui::accesskit::Role;
    use mathcrab_app::ribbon_model::InputControlTool;

    let dir = temp_dir("slider-panel");
    let path = dir.join("sheet.mcrab");
    let mut ws = Worksheet::new("Slider panel");
    let slider = mathcrab_app::controls::new_control(InputControlTool::Slider);
    let id = ws.add(Position { x: 72.0, y: 72.0 }, RegionKind::Control(slider));
    let double = ws.add(Position { x: 72.0, y: 400.0 }, math("F*2="));
    fs::write(&path, to_mcrab_string(&ws).unwrap()).unwrap();
    let mut harness = build_harness(app_for_path(&dir, &path));
    // Neutral, and no error although it has no name.
    assert_eq!(harness.state().sheet().state_summary().errors, 0);
    harness.state_mut().select_region(id);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    let control = control_of(harness.state(), id);
    assert_eq!(
        (control.variable.as_str(), control.label.as_str()),
        ("", "")
    );
    assert_eq!(slider_of(harness.state(), id), (0.0, 100.0, 0.0));

    // The keyboard starts in the name.
    let set = |harness: &mut egui_kittest::Harness<'_, MathcrabApp>, field: &str, text: &str| {
        let node = harness.get_by_role_and_label(Role::TextInput, field);
        node.focus();
        harness.run();
        let node = harness.get_by_role_and_label(Role::TextInput, field);
        node.set_text_value_accesskit(text);
        harness.run();
    };
    set(&mut harness, "Name", "F");
    set(&mut harness, "Unit", "kN");
    // The largest value may not be below the smallest.
    set(&mut harness, "Maximum", "-5");
    set(&mut harness, "Label", "");
    assert_eq!(slider_of(harness.state(), id), (0.0, 100.0, 0.0));
    assert!(
        harness
            .query_by_label_contains("The maximum has to be larger")
            .is_some()
    );
    set(&mut harness, "Maximum", "50");
    harness.get_by_label("Done").click();
    harness.run();
    assert!(harness.query_by_label("Done").is_none());
    assert_eq!(control_of(harness.state(), id).variable, "F");
    assert_eq!(slider_of(harness.state(), id), (0.0, 50.0, 0.0));

    // The result follows while the button is still down.
    let track = harness.get_by_role_and_label(Role::Slider, "F").rect();
    harness.drag_at(track.left_center());
    harness.run();
    harness.hover_at(track.center());
    harness.run();
    assert_eq!(slider_of(harness.state(), id).2, 25.0);
    let Value::Quantity(force) = evaluated_value(harness.state(), double) else {
        panic!("a force expected");
    };
    assert!((force.value.re() - 50_000.0).abs() < 1e-6);
    harness.drop_at(track.center());
    harness.run();

    // Dragging and the settings are one step each for undo.
    assert!(harness.state_mut().undo());
    assert_eq!(slider_of(harness.state(), id), (0.0, 50.0, 0.0));
    assert!(harness.state_mut().undo());
    assert_eq!(control_of(harness.state(), id).variable, "");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn the_name_in_front_of_a_control_can_be_hidden() {
    let dir = temp_dir("hide-control-name");
    let path = dir.join("sheet.mcrab");
    let mut ws = Worksheet::new("Hidden name");
    let id = ws.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Control(checkbox_control("wind", "Include wind", true, true)),
    );
    let used = ws.add(Position { x: 72.0, y: 200.0 }, math("wind*3="));
    fs::write(&path, to_mcrab_string(&ws).unwrap()).unwrap();
    let mut harness = build_harness(app_for_path(&dir, &path));
    let name = "Name of Include wind (wind)";
    assert!(harness.query_by_label(name).is_some());
    harness.state_mut().select_region(id);
    assert!(harness.state_mut().toggle_selected_control_name());
    harness.run();
    assert!(harness.query_by_label(name).is_none());
    assert!(control_of(harness.state(), id).hide_name);
    assert_eq!(real_number(harness.state(), used), 3.0);
    let _ = fs::remove_dir_all(dir);
}

fn chosen_row(app: &MathcrabApp, id: u64) -> usize {
    match control_of(app, id).kind {
        mathcrab_document::ControlKind::Choice { selected, .. } => selected,
        ref other => panic!("expected choices, got {other:?}"),
    }
}

#[test]
fn a_table_pasted_from_a_spreadsheet_gives_the_chosen_row_to_the_math() {
    use egui::accesskit::Role;
    use mathcrab_app::ribbon_model::InputControlTool;

    let dir = temp_dir("choice-table");
    let path = dir.join("sheet.mcrab");
    let mut ws = Worksheet::new("Beams");
    let mut control = mathcrab_app::controls::new_control(InputControlTool::ListBox);
    control.variable = "beam".into();
    let id = ws.add(Position { x: 72.0, y: 72.0 }, RegionKind::Control(control));
    let area = ws.add(Position { x: 72.0, y: 500.0 }, math("beam[0]/(1cm^2)="));
    let inertia = ws.add(Position { x: 72.0, y: 540.0 }, math("beam[1]/(1cm^4)="));
    fs::write(&path, to_mcrab_string(&ws).unwrap()).unwrap();
    let mut harness = build_harness(app_for_path(&dir, &path));
    harness.state_mut().select_region(id);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness
        .get_by_role_and_label(Role::TextInput, "Choice 1")
        .focus();
    harness.run();
    let table = "Profile\tA [cm^2]\tI [cm^4]\r\nIPE 100\t10,3\t171\r\nIPE 160\t20,1\t869\r\nIPE 200\t28,5\t1943\r\n";
    harness.event(egui::Event::Paste(table.into()));
    harness.run();
    // It counts at once, before the field is left.
    assert_eq!(real_number(harness.state(), area).round(), 10.0);
    harness.get_by_label("Done").click();
    harness.run();

    let list = harness.get_by_role_and_label(Role::ListBox, "beam").rect();
    let third = egui::pos2(list.center().x, list.bottom() - 6.0);
    harness.drag_at(third);
    harness.run();
    harness.drop_at(third);
    harness.run();
    assert_eq!(chosen_row(harness.state(), id), 2);
    assert!((real_number(harness.state(), area) - 28.5).abs() < 1e-9);
    assert!((real_number(harness.state(), inertia) - 1943.0).abs() < 1e-6);
    // The arrow keys choose too, and stop at the ends.
    for (key, row) in [
        (egui::Key::ArrowUp, 1),
        (egui::Key::Home, 0),
        (egui::Key::ArrowUp, 0),
        (egui::Key::End, 2),
        (egui::Key::ArrowDown, 2),
    ] {
        harness.key_press(key);
        harness.run();
        assert_eq!(chosen_row(harness.state(), id), row, "{key:?}");
    }

    let saved = to_mcrab_string(&harness.state().document().worksheet).unwrap();
    fs::write(&path, saved).unwrap();
    let reopened = read_mcrab_path(&path).unwrap();
    assert_eq!(reopened, harness.state().document().worksheet);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_button_calculates_even_when_that_is_done_by_hand() {
    use egui::accesskit::Role;
    use mathcrab_app::ribbon_model::InputControlTool;

    let dir = temp_dir("push-button");
    let path = dir.join("sheet.mcrab");
    let mut ws = Worksheet::new("Button");
    let mut button = mathcrab_app::controls::new_control(InputControlTool::Button);
    button.variable = "go".into();
    button.label = "Start".into();
    ws.add(Position { x: 72.0, y: 72.0 }, RegionKind::Control(button));
    let used = ws.add(Position { x: 72.0, y: 200.0 }, math("go+10="));
    fs::write(&path, to_mcrab_string(&ws).unwrap()).unwrap();
    let mut harness = build_harness(app_for_path(&dir, &path));
    assert_eq!(real_number(harness.state(), used), 10.0);
    harness.state_mut().set_auto_calculation(false);
    harness.run();
    for expected in [11.0, 10.0] {
        harness.get_by_role_and_label(Role::Button, "Start").click();
        harness.run();
        assert_eq!(real_number(harness.state(), used), expected);
    }
    let _ = fs::remove_dir_all(dir);
}
