//! Picking cells of an Excel file, and copies of included worksheets.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::startup::StartupOptions;
use mathcrab_core::{Environment, Expr, Statement};
use mathcrab_document::{
    IncludeWorksheet, Position, RegionKind, Worksheet, read_mcrab_path, to_mcrab_string,
};
use mathcrab_io::{CellValue, ExcelSheet, IoPolicy, Matrix, write_excel};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct Fixture {
    harness: Harness<'static, MathcrabApp>,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn definition(source: &str) -> RegionKind {
    RegionKind::Math(mathcrab_parser::parse_statement(source).unwrap())
}

fn one_definition(source: &str) -> String {
    let mut sheet = Worksheet::new("Included");
    sheet.add(Position::default(), definition(source));
    to_mcrab_string(&sheet).unwrap()
}

impl Fixture {
    /// The app with a worksheet in a folder with `book.xlsx` and
    /// `included.mcrab`.
    fn new(sheet: &Worksheet) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-excel-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let mut cells = Matrix::new(3, 2).unwrap();
        let numbers = [
            (0, 0, 1.0),
            (0, 1, 2.0),
            (1, 0, 3.0),
            (2, 0, 5.0),
            (2, 1, 6.0),
        ];
        for (row, column, number) in numbers {
            cells.set(row, column, CellValue::Number(number)).unwrap();
        }
        let sheets = [
            ExcelSheet::new("First", Matrix::new(1, 1).unwrap()),
            ExcelSheet::new("My data", cells),
        ];
        write_excel(&IoPolicy::new(&dir), "book.xlsx", &sheets).unwrap();
        fs::write(dir.join("included.mcrab"), one_definition("a := 2")).unwrap();
        let path = dir.join("sheet.mcrab");
        fs::write(&path, to_mcrab_string(sheet).unwrap()).unwrap();
        let app = MathcrabApp::with_paths(
            StartupOptions { open: Some(path) },
            Some(dir.join("preferences.conf")),
            Some(dir.join("recovery")),
        );
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 950.0))
            .with_max_steps(16)
            .allow_missing_glyphs()
            .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
        harness.run();
        Self { harness, dir }
    }

    fn choose(&mut self, label: &str) {
        let entry = self.harness.query_all_by_label(label).last();
        entry.unwrap_or_else(|| panic!("no {label}")).click();
        self.harness.run();
    }

    fn value(&self, id: u64) -> String {
        let regions = &self.harness.state().sheet().regions;
        let region = regions.iter().find(|region| region.id == id).unwrap();
        match &region.kind {
            RegionDisplayKind::Math {
                outcome: Some(EvalOutcome::Value(value)),
                ..
            } => value.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn drag(&mut self, from: egui::Pos2, to: egui::Pos2) {
        self.harness.hover_at(from);
        self.harness.step();
        for (pos, pressed) in [(from, true), (to, false)] {
            self.harness.hover_at(pos);
            self.harness.step();
            self.harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            self.harness.step();
        }
        self.harness.run();
    }
}

#[test]
fn the_selected_cells_are_what_the_definition_reads() {
    let mut fixture = Fixture::new(&Worksheet::new("Excel"));
    let book = fixture.dir.join("book.xlsx");
    assert!(fixture.harness.state_mut().open_excel_import(&book));
    fixture.harness.run();
    fixture.choose("First");
    fixture.choose("My data");
    let hint = "3 rows, 2 columns. Empty cells become NaN.";
    assert!(fixture.harness.query_by_label(hint).is_some());

    // From B1 to B3, which has an empty cell in the middle.
    let grid = fixture.harness.get_by_label("Cells of the sheet").rect();
    let cell =
        |row: f32, column: f32| grid.min + egui::vec2((column + 0.5) * 84.0, (row + 0.5) * 22.0);
    fixture.drag(cell(0.0, 1.0), cell(2.0, 1.0));
    let hint = "3 rows, 1 column. Empty cells become NaN.";
    assert!(fixture.harness.query_by_label(hint).is_some());
    fixture.choose("Insert");
    let sheet = &fixture.harness.state().document().worksheet;
    let [region] = sheet.regions() else {
        panic!("one block");
    };
    let RegionKind::Math(Statement::Define { name, expr }) = &region.kind else {
        panic!("{:?}", region.kind);
    };
    assert_eq!(name, "data");
    let Expr::Call { args, .. } = expr else {
        panic!("{expr:?}");
    };
    let text = |text: &str| Expr::String(text.to_owned());
    assert_eq!(args[..], [text("book.xlsx"), text("'My data'!B1:B3")]);
    // The empty cell counts as missing, not as 0.
    let mut calculation = Environment::new();
    calculation.set_io_policy(Some(IoPolicy::new(&fixture.dir)));
    let value = calculation
        .exec(&Statement::Evaluate(expr.clone()))
        .unwrap();
    assert_eq!(value.to_string(), "[2; NaN; 6]");
}

#[test]
fn a_file_outside_the_folder_is_refused() {
    let mut fixture = Fixture::new(&Worksheet::new("Excel"));
    let outside = Fixture::new(&Worksheet::new("Other"));
    let book = outside.dir.join("book.xlsx");
    assert!(!fixture.harness.state_mut().open_excel_import(&book));
    let error = fixture.harness.state().status_error().unwrap();
    assert!(
        error.contains("must be inside the worksheet folder"),
        "{error}"
    );
}

#[test]
fn a_copy_of_an_included_worksheet_stays_until_it_is_refreshed() {
    let mut sheet = Worksheet::new("Include");
    let include = sheet.add(
        Position { x: 90.0, y: 90.0 },
        RegionKind::Include(IncludeWorksheet {
            path: "included.mcrab".to_owned(),
            copy: None,
        }),
    );
    let result = sheet.add(Position { x: 90.0, y: 160.0 }, definition("10*a ="));
    let mut fixture = Fixture::new(&sheet);
    assert_eq!(fixture.value(result), "20");
    assert!(fixture.harness.state_mut().keep_include_copy(include, true));
    let file = fixture.dir.join("included.mcrab");
    fs::write(&file, one_definition("a := 7")).unwrap();
    fixture.harness.state_mut().force_recalculate();
    fixture.harness.run();
    assert_eq!(fixture.value(result), "20");
    let outdated = |fixture: &Fixture| {
        let label = "the file has changed. Refresh to update";
        fixture.harness.query_by_label_contains(label).is_some()
    };
    assert!(outdated(&fixture));

    assert!(fixture.harness.state_mut().refresh_include(include));
    fixture.harness.run();
    assert_eq!(fixture.value(result), "70");
    assert!(!outdated(&fixture));

    // The saved worksheet still calculates without the file.
    let path = fixture.dir.join("sheet.mcrab");
    assert!(fixture.harness.state_mut().save_to_path(&path));
    fs::remove_file(&file).unwrap();
    let saved = read_mcrab_path(&path).unwrap();
    assert_eq!(&saved, &fixture.harness.state().document().worksheet);
    assert!(fixture.harness.state_mut().open_path(&path));
    fixture.harness.run();
    assert_eq!(fixture.value(result), "70");
    // Refreshing must not throw away the only copy.
    assert!(!fixture.harness.state_mut().refresh_include(include));
    fixture.harness.run();
    assert_eq!(fixture.value(result), "70");
}
