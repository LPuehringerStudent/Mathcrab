//! Shared Ribbon components: picture menus and exact number fields.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::math_palette::{
    CALCULUS_TILES, MATRIX_TILES, MathTile, MathTileSection, OPERATOR_TILES,
};
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::struct_editor::{MathEditAction, MathEditNode, MathEditStmt, StructEditor};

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

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-ribbon-components-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let app = MathcrabApp::with_paths(
            StartupOptions { open: None },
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

    fn click(&mut self, label: &str) {
        self.harness.get_by_label(label).click();
        self.harness.run();
    }

    fn press(&mut self, key: egui::Key) {
        self.harness.key_press(key);
        self.harness.run();
    }

    fn type_text(&mut self, text: &str) {
        self.harness.event(egui::Event::Text(text.to_owned()));
        self.harness.run();
    }

    /// Replace the text of the number field `name`.
    fn fill(&mut self, name: &str, text: &str) {
        self.harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, name)
            .click();
        self.harness.run();
        self.type_text(text);
    }

    fn tol(&self) -> f64 {
        self.harness.state().document().worksheet.calculation.tol
    }

    fn edited_source(&self) -> String {
        self.harness
            .state()
            .struct_editor()
            .expect("a math region is being edited")
            .to_canonical_source()
    }
}

fn tiles(sections: &'static [MathTileSection]) -> impl Iterator<Item = &'static MathTile> {
    sections.iter().flat_map(|section| section.tiles)
}

#[test]
fn every_calculus_tile_inserts_what_its_icon_shows() {
    for tile in tiles(CALCULUS_TILES).filter(|tile| tile.setup.is_empty()) {
        let mut fixture = Fixture::new();
        fixture.click("Math");
        fixture.click("Calculus");
        fixture.click(tile.name);
        assert_eq!(
            fixture.edited_source(),
            tile.preview().to_canonical_source(),
            "{}",
            tile.name
        );
        assert!(
            fixture.harness.query_by_label("Derivatives").is_none(),
            "the menu closes after {}",
            tile.name
        );
    }
}

#[test]
fn operator_search_filters_and_enter_inserts_the_first_match() {
    let mut fixture = Fixture::new();
    fixture.click("Math");
    fixture.click("Operators");
    for tile in tiles(OPERATOR_TILES) {
        assert!(
            fixture.harness.query_by_label(tile.name).is_some(),
            "missing {}",
            tile.name
        );
    }
    // The search field has the keyboard as soon as the menu opens.
    fixture.type_text("fraction");
    assert!(fixture.harness.query_by_label("Division").is_some());
    assert!(fixture.harness.query_by_label("Factorial").is_none());
    fixture.press(egui::Key::Enter);
    let division = tiles(OPERATOR_TILES)
        .find(|tile| tile.name == "Division")
        .unwrap();
    assert_eq!(
        fixture.edited_source(),
        division.preview().to_canonical_source()
    );

    // It starts empty the next time.
    fixture.click("Operators");
    assert!(fixture.harness.query_by_label("Factorial").is_some());
}

#[test]
fn a_tile_acts_on_the_math_region_being_edited() {
    let mut fixture = Fixture::new();
    fixture.click("Math");
    fixture.click("Operators");
    fixture.click("Parentheses");
    fixture.type_text("5");
    fixture.click("Operators");
    fixture.click("Factorial");
    assert_eq!(fixture.edited_source(), "(5!)");
    assert_eq!(
        fixture.harness.state().document().worksheet.regions().len(),
        1
    );
}

#[test]
fn tolerance_field_stores_exactly_what_is_typed() {
    let mut fixture = Fixture::new();
    fixture.click("Calculate");
    let before = fixture.harness.get_by_label("Unit system group").rect();
    fixture.fill("TOL", "1e-5");
    assert_eq!(fixture.tol(), 0.001, "nothing changes while typing");
    fixture.press(egui::Key::Enter);
    assert_eq!(fixture.tol(), 1e-5);
    assert_eq!(
        fixture.harness.get_by_label("Unit system group").rect(),
        before,
        "neighbours stay in place"
    );

    fixture.click("Increase TOL");
    assert_eq!(fixture.tol(), 1e-4);
    fixture.click("Reset TOL");
    assert_eq!(fixture.tol(), 0.001);
    assert!(fixture.harness.query_by_label("Reset TOL").is_none());
}

#[test]
fn rejected_text_keeps_the_old_value_and_says_why() {
    let mut fixture = Fixture::new();
    fixture.click("Calculate");
    fixture.fill("TOL", "abc");
    fixture.press(egui::Key::Enter);
    assert_eq!(fixture.tol(), 0.001);
    assert!(
        fixture
            .harness
            .query_by_label("Enter a number from 0 to 1, for example 1e-5")
            .is_some()
    );
    // The field keeps the keyboard, so the text can be corrected at once.
    assert!(
        fixture
            .harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "TOL")
            .accesskit_node()
            .is_focused()
    );
    fixture.press(egui::Key::Escape);
    assert_eq!(fixture.tol(), 0.001);
}

/// The three result thresholds take any whole number in their range at once.
#[test]
fn thresholds_store_exactly_what_is_typed() {
    let mut fixture = Fixture::new();
    fixture.click("Results");
    for (name, text) in [("Scientific", "7"), ("Zero", "123"), ("Complex", "45")] {
        fixture.fill(name, text);
        fixture.press(egui::Key::Enter);
    }
    let format = &fixture.harness.state().document().worksheet.result_format;
    assert_eq!(format.exponential_threshold, 7);
    assert_eq!(format.zero_threshold, 123);
    assert_eq!(format.complex_threshold, 45);
}

#[test]
fn matrix_picker_inserts_the_pointed_or_typed_size() {
    let mut fixture = Fixture::new();
    fixture.click("Math");
    fixture.click("Matrices");
    let grid = fixture.harness.get_by_label("Matrix size").rect();
    // Second row, fourth column of the 6 × 9 squares.
    let cell = grid.min + grid.size() * egui::vec2(3.5 / 9.0, 1.5 / 6.0);
    fixture.harness.hover_at(cell);
    fixture.harness.run();
    assert!(
        fixture
            .harness
            .query_by_label("2 rows × 4 columns")
            .is_some()
    );
    let field = |fixture: &Fixture, name| {
        let field = fixture
            .harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, name);
        field.accesskit_node().value()
    };
    assert_eq!(field(&fixture, "Rows").as_deref(), Some("2"));
    assert_eq!(field(&fixture, "Columns").as_deref(), Some("4"));
    for pressed in [true, false] {
        fixture.harness.event(egui::Event::PointerButton {
            pos: cell,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        fixture.harness.run();
    }
    let source = fixture.edited_source();
    assert_eq!(matrix_size(&fixture), (2, 4), "{source}");
    assert!(
        fixture.harness.query_by_label("Matrix size").is_none(),
        "one click inserts the matrix and closes the picker"
    );

    let mut fixture = Fixture::new();
    fixture.click("Math");
    fixture.click("Matrices");
    fixture.fill("Rows", "12");
    fixture.press(egui::Key::Tab);
    fixture.fill("Columns", "0");
    fixture.press(egui::Key::Enter);
    assert!(
        fixture.harness.query_by_label("Matrix size").is_some(),
        "a size that is refused inserts nothing"
    );
    fixture.fill("Columns", "9");
    fixture.press(egui::Key::Enter);
    assert_eq!(matrix_size(&fixture), (12, 9));
}

/// Size of the matrix that is the whole edited expression.
fn matrix_size(fixture: &Fixture) -> (usize, usize) {
    let editor = fixture.harness.state().struct_editor().unwrap();
    match editor.stmt() {
        MathEditStmt::Bare(MathEditNode::Matrix { rows, cols, .. }) => (*rows, *cols),
        other => panic!("not a matrix: {other:?}"),
    }
}

/// The Matrix tab is only there while the cursor is in a matrix; leaving it
/// returns to the tab that was open before.
#[test]
fn contextual_tab_disappears_with_its_selection() {
    let mut fixture = Fixture::new();
    assert!(fixture.harness.query_by_label("Matrix").is_none());
    fixture.click("Math");
    fixture.click("Matrices");
    fixture.click("Insert matrix");
    fixture.click("Matrix");
    assert!(fixture.harness.query_by_label("Insert above").is_some());
    fixture.press(egui::Key::Escape);
    assert!(fixture.harness.query_by_label("Matrix").is_none());
    assert!(fixture.harness.query_by_label("Calculus").is_some());
}

#[test]
fn edit_menu_select_all_selects_the_whole_expression() {
    let mut fixture = Fixture::new();
    fixture.click("Math region");
    fixture.press(egui::Key::Enter);
    for ch in ["1", "+", "2"] {
        fixture.type_text(ch);
    }
    fixture.click("Edit");
    fixture.click("Select all");
    fixture.click("Math");
    fixture.click("Operators");
    fixture.click("Parentheses");
    assert_eq!(fixture.edited_source(), "(1 + 2)");
}

#[test]
fn functions_panel_searches_and_inserts_on_click() {
    let mut fixture = Fixture::new();
    fixture.click("Math");
    fixture.click("All functions");
    fixture.harness.run();
    fixture.type_text("cosh");
    assert!(fixture.harness.query_by_label("cosh").is_some());
    assert!(fixture.harness.query_by_label("tan").is_none());
    fixture.click("cosh");
    let source = fixture.edited_source();
    assert!(source.starts_with("cosh("), "{source}");
}

/// Press `shortcut` as printed on a tile: `Ctrl+Shift+D`, or characters to type.
fn press_shortcut(fixture: &mut Fixture, shortcut: &str) {
    let Some(rest) = shortcut.strip_prefix("Ctrl+") else {
        for ch in shortcut.chars() {
            fixture.type_text(&ch.to_string());
        }
        return;
    };
    let (shift, key) = rest
        .strip_prefix("Shift+")
        .map_or((false, rest), |key| (true, key));
    let key = match key {
        "~" => egui::Key::Backtick,
        "'" => egui::Key::Quote,
        name => egui::Key::from_name(name).unwrap_or_else(|| panic!("unknown key {name}")),
    };
    let modifiers = egui::Modifiers {
        shift,
        ..egui::Modifiers::COMMAND | egui::Modifiers::CTRL
    };
    fixture.harness.key_press_modifiers(modifiers, key);
    fixture.harness.run();
}

#[test]
fn every_shortcut_shown_on_a_tile_inserts_that_operator() {
    let mut wrong = Vec::new();
    for tile in tiles(CALCULUS_TILES)
        .chain(tiles(MATRIX_TILES))
        .chain(tiles(OPERATOR_TILES))
    {
        if tile.shortcut.is_empty() {
            continue;
        }
        let mut fixture = Fixture::new();
        fixture.click("Math region");
        fixture.press(egui::Key::Enter);
        // With an operand to act on, as in normal use. `Equation break` needs
        // an operator as well.
        let operand = if tile.name == "Equation break" {
            "x+"
        } else {
            "x"
        };
        let mut expected = StructEditor::new_empty();
        for ch in operand.chars() {
            fixture.type_text(&ch.to_string());
            expected.apply(MathEditAction::InsertChar(ch));
        }
        press_shortcut(&mut fixture, tile.shortcut);
        expected.apply(tile.action);
        let (got, expected) = (fixture.edited_source(), expected.to_canonical_source());
        if got != expected {
            wrong.push(format!(
                "{} ({}): {got:?} != {expected:?}",
                tile.name, tile.shortcut
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
