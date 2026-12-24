//! The calculation options of the worksheet: each one changes a shown result.

use std::fs;
use std::path::PathBuf;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::calculation::CalculationOption;
use mathcrab_app::domain::RegionDisplayKind;
use mathcrab_app::prefs::load_preferences;
use mathcrab_app::redefinition::Redefinition;
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::view_model::WorksheetView;
use mathcrab_document::{
    CalculationSettings, Position, RegionKind, Worksheet, from_mcrab_str, to_mcrab_string,
};

fn worksheet(lines: &[&str]) -> Worksheet {
    let mut worksheet = Worksheet::new("options");
    for (index, line) in lines.iter().enumerate() {
        let statement = mathcrab_parser::parse_statement(line).expect(line);
        let y = 72.0 + 48.0 * index as f32;
        worksheet.add(Position { x: 72.0, y }, RegionKind::Math(statement));
    }
    worksheet
}

/// What is shown for `line`, with and without `option`.
fn results(line: &str, option: CalculationOption, origin: i32) -> [String; 2] {
    [false, true].map(|on| {
        let mut worksheet = worksheet(&[line]);
        worksheet.calculation.origin = origin;
        option.set(&mut worksheet.calculation, on);
        assert_eq!(option.get(&worksheet.calculation), on);
        // The option is kept in the file.
        let saved = to_mcrab_string(&worksheet).unwrap();
        let opened = from_mcrab_str(&saved).unwrap();
        assert_eq!(opened.calculation, worksheet.calculation);
        let view = WorksheetView::from_worksheet(&opened);
        let RegionDisplayKind::Math { outcome, .. } = &view.regions[0].kind else {
            panic!("not math");
        };
        outcome
            .as_ref()
            .map(|o| o.display_text())
            .unwrap_or_default()
    })
}

#[test]
fn every_option_changes_a_shown_result() {
    use CalculationOption::{ApproximateEquality, StrictSingularity, TextFromOrigin};
    let [exact, approximate] = results("0.1 + 0.2 == 0.3 =", ApproximateEquality, 0);
    assert_eq!(
        (exact.as_str(), approximate.as_str()),
        ("= false", "= true")
    );
    let [exact, approximate] = results("floor(0.29 * 100) =", ApproximateEquality, 0);
    assert_eq!((exact.as_str(), approximate.as_str()), ("= 28", "= 29"));

    let [from_zero, from_origin] = results("search(\"crab\", \"r\", 1) =", TextFromOrigin, 1);
    assert_eq!((from_zero.as_str(), from_origin.as_str()), ("= 1", "= 2"));

    let nearly = "[1, 1; 1, 1.0000000000001]^(-1) =";
    let [loose, strict] = results(nearly, StrictSingularity, 0);
    assert!(!loose.contains("singular"), "{loose}");
    assert!(strict.contains("nearly singular"), "{strict}");
}

#[test]
fn a_new_worksheet_has_the_defaults_of_mathcad() {
    let settings = CalculationSettings::default();
    for option in [
        CalculationOption::ApproximateEquality,
        CalculationOption::StrictSingularity,
        CalculationOption::TextFromOrigin,
        CalculationOption::SymbolicUnits,
    ] {
        assert!(!option.get(&settings), "{option:?}");
    }
}

#[test]
fn results_can_be_written_in_base_units() {
    use mathcrab_app::calculation::UnitSystemSetting;
    let shown = |line: &str, system: UnitSystemSetting, base: bool| {
        let mut worksheet = worksheet(&[line]);
        system.apply_to_worksheet(&mut worksheet);
        worksheet.result_format.unit.simplify_units = !base;
        let view = WorksheetView::from_worksheet(&worksheet);
        let RegionDisplayKind::Math { outcome, .. } = &view.regions[0].kind else {
            panic!("not math");
        };
        outcome.as_ref().unwrap().display_text()
    };
    use UnitSystemSetting::{Cgs, Si, Us};
    for (line, system, usual, base) in [
        ("5 N =", Si, "= 5 N", "= 5 m·kg·s⁻²"),
        ("0.5 km =", Si, "= 0.5 km", "= 500 m"),
        ("0.001 N =", Cgs, "= 100 dyn", "= 100 cm·gm·s⁻²"),
        ("5 lbf =", Us, "= 5 lbf", "= 160.87 ft·lbm·s⁻²"),
        ("2 ft =", Us, "= 2 ft", "= 2 ft"),
        (
            "[1 N, 2 N] =",
            Si,
            "= [1 N; 2 N]",
            "= [1 m·kg·s⁻²; 2 m·kg·s⁻²]",
        ),
        (
            "[30 cm, 60 cm] =",
            Us,
            "= [0.984 ft; 1.969 ft]",
            "= [0.984 ft; 1.969 ft]",
        ),
    ] {
        assert_eq!(shown(line, system, false), usual, "{line}");
        assert_eq!(shown(line, system, true), base, "{line} in base units");
    }
}

#[test]
fn definitions_of_used_names_are_found() {
    let mut worksheet = worksheet(&[
        "m := 5",
        "load := 3",
        "load := 4",
        "f(x) := x",
        "f := 2",
        "sin(x) := x",
        "π := 3",
        "ORIGIN := 1",
        "other := m",
    ]);
    let kinds = |worksheet: &Worksheet| -> Vec<Redefinition> {
        let view = WorksheetView::from_worksheet(worksheet);
        view.redefinitions.values().copied().collect()
    };
    use Redefinition::*;
    let all = [
        BuiltInUnit,
        UserVariable,
        UserFunction,
        BuiltInFunction,
        BuiltInConstant,
        BuiltInVariable,
    ];
    assert_eq!(kinds(&worksheet), all);

    // The warning goes when the first definition does.
    let first_load = 2;
    worksheet.remove_region(first_load);
    assert!(!kinds(&worksheet).contains(&UserVariable));
}

type Ui = Harness<'static, MathcrabApp>;

fn open(worksheet: &Worksheet, name: &str) -> (Ui, PathBuf) {
    let dir = std::env::temp_dir().join(format!("mathcrab-options-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sheet.mcrab");
    fs::write(&path, to_mcrab_string(worksheet).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    let mut ui = Harness::builder()
        .with_size(egui::vec2(1600.0, 950.0))
        .with_max_steps(16)
        .allow_missing_glyphs()
        .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
    ui.run();
    (ui, dir)
}

/// Whether some block of the worksheet tells about a redefined unit.
fn warns(ui: &Ui) -> bool {
    ui.query_all_by(|node| {
        node.value()
            .is_some_and(|value| value.contains("replaces the built-in unit metre"))
    })
    .next()
    .is_some()
}

#[test]
fn the_kinds_of_warnings_can_be_chosen() {
    let (mut ui, dir) = open(&worksheet(&["m := 5"]), "warnings");
    assert!(warns(&ui));
    ui.get_by_label("Calculate").click();
    ui.run();
    ui.get_by_label("Redefinition warnings").click();
    ui.run();
    ui.get_by_label("Units").click();
    ui.run();
    assert!(!warns(&ui));
    // The menu stays open for the next choice.
    ui.get_by_label("Constants").click();
    ui.run();
    let saved = load_preferences(&dir.join("preferences.conf")).redefinition_warnings;
    assert!(!saved.shows(Redefinition::BuiltInUnit));
    assert!(!saved.shows(Redefinition::BuiltInConstant));
    assert!(saved.shows(Redefinition::UserVariable));
    ui.get_by_label("Units").click();
    ui.run();
    assert!(warns(&ui));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn everything_can_be_calculated_again() {
    // A file that changed on disk is only read again when asked for it.
    let (ui, dir) = open(&Worksheet::new("empty"), "again");
    drop(ui);
    let data = dir.join("data.csv");
    fs::write(&data, "1\n").unwrap();
    let (mut ui, _) = {
        fs::write(
            dir.join("again.mcrab"),
            to_mcrab_string(&worksheet(&["READCSV(\"data.csv\") ="])).unwrap(),
        )
        .unwrap();
        let app = MathcrabApp::with_paths(
            StartupOptions {
                open: Some(dir.join("again.mcrab")),
            },
            None,
            None,
        );
        let mut ui = Harness::builder()
            .with_size(egui::vec2(1600.0, 950.0))
            .with_max_steps(16)
            .allow_missing_glyphs()
            .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
        ui.run();
        (ui, ())
    };
    let shown = |ui: &Ui, text: &str| {
        ui.query_all_by(|node| node.value().is_some_and(|value| value.contains(text)))
            .next()
            .is_some()
    };
    fs::write(&data, "777\n").unwrap();
    ui.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F5);
    ui.run();
    assert!(shown(&ui, "777"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_block_is_tall_enough_for_a_unit_written_as_a_fraction() {
    // Opened from a file, not typed: the result only exists after calculating.
    let view = WorksheetView::from_worksheet(&worksheet(&["R_gas =", "[1; 2] =", "5 N ="]));
    let [fraction, _, plain] = &view.regions[..] else {
        panic!("three blocks");
    };
    let RegionDisplayKind::Math { layout, .. } = &fraction.kind else {
        panic!("not math");
    };
    assert!(
        fraction.bounds.height >= layout.content_height(),
        "{:?}",
        fraction.bounds
    );
    assert!(
        fraction.bounds.height > 1.4 * plain.bounds.height,
        "{:?} and {:?}",
        fraction.bounds,
        plain.bounds
    );
}
