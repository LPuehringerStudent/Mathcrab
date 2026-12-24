//! Choosing the unit of a result: typing, undo, saving and layout.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{Position, RegionKind, Worksheet, read_mcrab_path, to_mcrab_string};
use mathcrab_parser::parse_statement;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct Ui {
    harness: Harness<'static, MathcrabApp>,
    dir: PathBuf,
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Ui {
    fn open(line: &str, unit: Option<&str>) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("mathcrab-units-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut worksheet = Worksheet::new("units");
        let id = worksheet.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::Math(parse_statement(line).unwrap()),
        );
        worksheet.region_mut(id).unwrap().display_unit = unit.map(str::to_string);
        let path = dir.join("worksheet.mcrab");
        fs::write(&path, to_mcrab_string(&worksheet).unwrap()).unwrap();
        let app = MathcrabApp::with_paths(
            StartupOptions { open: Some(path) },
            Some(dir.join("preferences.conf")),
            Some(dir.join("recovery")),
        );
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 950.0))
            .with_step_dt(0.05)
            .with_max_steps(20)
            .allow_missing_glyphs()
            .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
        harness.run();
        Self { harness, dir }
    }

    fn edit(&mut self) {
        self.harness.get_by_label_contains("Math region 0:").click();
        self.harness.run();
        assert_eq!(self.harness.state().editing_region(), Some(0));
    }

    fn press(&mut self, key: egui::Key) {
        self.harness.key_press(key);
        self.harness.run();
    }

    fn text(&mut self, text: &str) {
        for ch in text.chars() {
            self.harness.event(egui::Event::Text(ch.to_string()));
            self.harness.run();
        }
    }

    fn unit(&self) -> Option<&str> {
        let worksheet = &self.harness.state().document().worksheet;
        worksheet.regions()[0].display_unit.as_deref()
    }

    fn shown(&self) -> String {
        match &self.harness.state().sheet().regions[0].kind {
            RegionDisplayKind::Math {
                outcome: Some(EvalOutcome::Value(text)),
                ..
            } => text.clone(),
            other => panic!("no value: {other:?}"),
        }
    }
}

#[test]
fn end_leads_to_the_unit_and_the_choice_can_be_undone_and_saved() {
    let mut ui = Ui::open("90 * km / hr", None);
    assert_eq!(ui.shown(), "25 m·s⁻¹");
    ui.edit();
    ui.press(egui::Key::End);
    ui.text("km/hr");
    let unit = ui.unit().unwrap().to_string();
    assert!(ui.shown().starts_with("90 "), "{}", ui.shown());

    let app = ui.harness.state_mut();
    assert!(app.undo());
    ui.harness.run();
    assert_eq!(ui.unit(), None, "one step takes the whole unit back");
    assert_eq!(ui.shown(), "25 m·s⁻¹");
    assert!(ui.harness.state_mut().redo());
    ui.harness.run();
    assert_eq!(ui.unit(), Some(&*unit));

    let path = ui.dir.join("saved.mcrab");
    assert!(ui.harness.state_mut().save_to_path(&path));
    let saved = read_mcrab_path(&path).unwrap();
    assert_eq!(saved.regions()[0].display_unit.as_deref(), Some(&*unit));
}

#[test]
fn opening_a_result_keeps_its_unit() {
    for unit in ["kN·m", "kN*m", "J", "N·m^2/m"] {
        let mut ui = Ui::open("500 * N * 3 * m", Some(unit));
        let shown = ui.shown();
        ui.edit();
        ui.press(egui::Key::Escape);
        assert_eq!(
            ui.shown().split(' ').next(),
            shown.split(' ').next(),
            "{unit}"
        );
        assert_eq!(ui.unit(), Some(unit));
        assert!(
            !ui.harness.state().can_undo(),
            "{unit}: nothing was changed"
        );
        assert!(!ui.harness.state().document().dirty, "{unit}");
    }
}

#[test]
fn clearing_the_unit_returns_to_the_usual_one() {
    let mut ui = Ui::open("2 * m", Some("ft"));
    assert_eq!(ui.shown(), "6.562 ft");
    ui.edit();
    ui.press(egui::Key::End);
    ui.press(egui::Key::Backspace);
    ui.press(egui::Key::Backspace);
    assert_eq!(ui.unit(), None);
    assert_eq!(ui.shown(), "2 m");
}

#[test]
fn a_click_on_the_result_opens_its_unit() {
    let mut ui = Ui::open("90 * km / hr", None);
    ui.edit();
    let block = ui.harness.get_by_label_contains("Math region 0:").rect();
    let on_result = block.right_center() - egui::vec2(block.width() * 0.3, 0.0);
    for pressed in [true, false] {
        ui.harness.event(egui::Event::PointerMoved(on_result));
        ui.harness.event(egui::Event::PointerButton {
            pos: on_result,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        ui.harness.run();
    }
    ui.text("mph");
    assert_eq!(ui.unit(), Some("mph"));
    assert!(ui.shown().ends_with(" mph"), "{}", ui.shown());
}

#[test]
fn an_operator_behind_the_result_continues_the_expression() {
    for (typed, expected) in [("+1", "8"), ("-1", "6"), ("*2", "12"), ("^2", "27")] {
        let mut ui = Ui::open("2 + 5", None);
        ui.edit();
        ui.press(egui::Key::End);
        ui.text(typed);
        assert_eq!(ui.unit(), None);
        assert_eq!(ui.shown(), expected);
    }
}
