//! Right-click menus of blocks, their content and the empty page.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{Position, RegionKind, Worksheet, from_mcrab_str, to_mcrab_string};
use mathcrab_render::{DeterministicShaper, LayoutBox, LayoutStyle};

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
    /// The app with one math block per source, 60 points apart.
    fn with_math(sources: &[&str]) -> Self {
        let mut worksheet = Worksheet::new("Menus");
        for (index, source) in sources.iter().enumerate() {
            let pos = Position {
                x: 90.0,
                y: 90.0 + 60.0 * index as f32,
            };
            let statement = mathcrab_parser::parse_statement(source).unwrap();
            worksheet.add(pos, RegionKind::Math(statement));
        }
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-context-menus-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("menus.mcrab");
        fs::write(&path, to_mcrab_string(&worksheet).unwrap()).unwrap();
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

    fn click_at(&mut self, pos: egui::Pos2, button: egui::PointerButton) {
        self.harness.hover_at(pos);
        self.harness.step();
        for pressed in [true, false] {
            self.harness.event(egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            self.harness.step();
        }
        self.harness.run();
    }

    fn block(&self, index: usize) -> egui::Pos2 {
        let label = format!("Math region {index}:");
        self.harness.get_by_label_contains(&label).rect().center()
    }

    fn right_click_block(&mut self, index: usize) {
        self.click_at(self.block(index), egui::PointerButton::Secondary);
    }

    /// Empty page space below the blocks.
    fn right_click_page(&mut self) {
        self.click_at(egui::pos2(640.0, 760.0), egui::PointerButton::Secondary);
    }

    fn choose(&mut self, label: &str) {
        // The Ribbon has some of the same commands; the menu is drawn last.
        let entry = self.harness.query_all_by_label(label).last();
        entry.unwrap_or_else(|| panic!("no {label}")).click();
        self.harness.run();
    }

    fn offers(&self, label: &str) -> bool {
        self.harness.query_all_by_label(label).next().is_some()
    }

    /// Whether the expression and the keywords of a symbolic result are hidden.
    fn hidden_parts(&self, id: u64) -> (bool, bool) {
        let editor = self.harness.state().editor();
        let statement = editor.region_last_valid_statement(id).unwrap();
        let parts = statement.symbolic().unwrap();
        (parts.hide_lhs, parts.hide_keywords)
    }

    fn sheet(&self) -> &Worksheet {
        &self.harness.state().document().worksheet
    }
}

#[test]
fn right_click_selects_the_block_and_offers_what_applies() {
    let mut fixture = Fixture::with_math(&["x := 2", "y := 3"]);
    fixture.right_click_block(1);
    assert_eq!(
        fixture.harness.state().view_model().selected_region,
        Some(1)
    );
    assert_eq!(fixture.harness.state().editing_region(), None);
    for label in ["Copy", "Duplicate", "Skip in calculation", "Show border"] {
        assert!(fixture.offers(label), "missing {label}");
    }
    for label in ["Hide keywords", "Lock area", "Text block "] {
        assert!(!fixture.offers(label), "{label} does not apply");
    }
    fixture.choose("Skip in calculation");
    assert!(fixture.sheet().region(1).unwrap().disable_calc);
    assert!(!fixture.offers("Duplicate"), "the menu closes");

    // Straight from one block's menu to the next one's.
    fixture.right_click_block(1);
    assert!(fixture.offers("Calculate this block"));
    fixture.choose("Delete");
    assert!(fixture.sheet().region(1).is_none());
}

#[test]
fn hidden_parts_of_a_symbolic_result_survive_saving_and_show_while_editing() {
    let mut fixture = Fixture::with_math(&["(x+1)^2 -> expand"]);
    for label in ["Hide left side", "Hide keywords"] {
        fixture.right_click_block(0);
        fixture.choose(label);
    }
    assert_eq!(fixture.hidden_parts(0), (true, true));
    let save = egui::Modifiers::COMMAND;
    fixture.harness.key_press_modifiers(save, egui::Key::S);
    fixture.harness.run();
    let saved = fs::read_to_string(fixture.dir.join("menus.mcrab")).unwrap();
    let saved = from_mcrab_str(&saved).unwrap();
    let RegionKind::Math(statement) = &saved.region(0).unwrap().kind else {
        panic!("math expected");
    };
    let parts = statement.symbolic().unwrap();
    assert!(parts.hide_lhs && parts.hide_keywords, "saved");

    fixture.click_at(fixture.block(0), egui::PointerButton::Primary);
    let editor = fixture.harness.state().struct_editor().unwrap();
    let (layout, _) =
        editor.to_layout_box(&LayoutStyle::default(), &DeterministicShaper::default());
    let LayoutBox::Symbolic(layout) = layout else {
        panic!("symbolic layout expected");
    };
    assert!(layout.lhs.is_some(), "the expression can be edited");
    assert_eq!(layout.keywords.len(), 1, "the keyword can be edited");

    // One undo step brings each part back.
    fixture.harness.key_press(egui::Key::Escape);
    fixture.harness.run();
    fixture.right_click_block(0);
    fixture.choose("Show keywords");
    assert_eq!(fixture.hidden_parts(0), (true, false));
    fixture.harness.state_mut().undo();
    assert_eq!(fixture.hidden_parts(0), (true, true));
}

#[test]
fn page_menu_inserts_where_it_was_opened() {
    let mut fixture = Fixture::with_math(&["x := 2"]);
    fixture.right_click_page();
    assert!(fixture.offers("Paste"));
    assert!(!fixture.offers("Skip in calculation"));
    fixture.choose("Text box");
    let state = fixture.harness.state();
    assert!(state.editing_region().is_some(), "ready for typing");
    let pos = fixture.sheet().regions().last().unwrap().pos;
    assert!(pos.y > 300.0, "placed at the click, not at {pos:?}");
}

#[test]
fn content_menu_edits_the_matrix_under_the_cursor() {
    let mut fixture = Fixture::with_math(&["A := [1, 2; 3, 4]"]);
    let block = fixture.block(0);
    fixture.click_at(block, egui::PointerButton::Primary);
    assert_eq!(fixture.harness.state().editing_region(), Some(0));
    fixture.click_at(block, egui::PointerButton::Secondary);
    assert_eq!(fixture.harness.state().editing_region(), Some(0));
    fixture.choose("Insert row below");
    let editor = fixture.harness.state().struct_editor().unwrap();
    assert!(format!("{:?}", editor.stmt()).contains("rows: 3"));
}

#[test]
fn menu_key_and_shift_f10_open_the_menu() {
    for (modifiers, key) in [
        (egui::Modifiers::NONE, egui::Key::Menu),
        (egui::Modifiers::SHIFT, egui::Key::F10),
    ] {
        let mut fixture = Fixture::with_math(&["x := 2"]);
        fixture.harness.key_press_modifiers(modifiers, key);
        fixture.harness.run();
        assert!(fixture.offers("Hide grid"), "the page menu");
        fixture.harness.key_press(egui::Key::Escape);
        fixture.harness.run();
        assert!(!fixture.offers("Hide grid"), "Escape closes it");

        fixture.right_click_block(0);
        fixture.harness.key_press(egui::Key::Escape);
        fixture.harness.run();
        fixture.harness.key_press_modifiers(modifiers, key);
        fixture.harness.run();
        assert!(fixture.offers("Skip in calculation"), "the block menu");
    }
}

#[test]
fn area_menu_collapses_and_locks() {
    let mut fixture = Fixture::with_math(&["x := 2"]);
    fixture.right_click_page();
    fixture.choose("Area");
    let id = fixture.harness.state().selected_area_id().unwrap();
    fixture
        .harness
        .key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F10);
    fixture.harness.run();
    fixture.choose("Lock area");
    let RegionKind::Area(area) = &fixture.sheet().region(id).unwrap().kind else {
        panic!("area expected");
    };
    assert!(area.locked);
}

#[test]
fn a_result_that_was_just_typed_can_hide_its_keywords() {
    let mut fixture = Fixture::with_math(&["x := 2"]);
    fixture.right_click_page();
    fixture.choose("Math");
    let id = fixture.harness.state().editing_region().unwrap();
    for ch in ["y", "+", "y"] {
        fixture.harness.event(egui::Event::Text(ch.to_owned()));
        fixture.harness.run();
    }
    fixture
        .harness
        .key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Period);
    fixture.harness.run();
    for ch in "expand".chars() {
        fixture.harness.event(egui::Event::Text(ch.to_string()));
        fixture.harness.run();
    }
    fixture.harness.key_press(egui::Key::Enter);
    fixture.harness.run();
    fixture.harness.key_press(egui::Key::Escape);
    fixture.harness.run();
    fixture.right_click_block(1);
    fixture.choose("Hide keywords");
    assert_eq!(fixture.hidden_parts(id), (false, true));
}

/// The keys of a shortcut as the menus write it, such as `Ctrl+Shift+T`.
fn keys(shortcut: &str) -> (egui::Modifiers, egui::Key) {
    let mut modifiers = egui::Modifiers::NONE;
    let mut key = None;
    for part in shortcut.split('+') {
        match part {
            "Ctrl" => modifiers |= egui::Modifiers::COMMAND,
            "Shift" => modifiers |= egui::Modifiers::SHIFT,
            "Alt" => modifiers |= egui::Modifiers::ALT,
            "Del" => key = Some(egui::Key::Delete),
            name => key = egui::Key::from_name(name),
        }
    }
    (modifiers, key.expect(shortcut))
}

/// What a command left behind: pages, blocks with their places, and whether
/// one of them is being edited.
fn outcome(fixture: &Fixture) -> (usize, Vec<String>, bool) {
    let sheet = fixture.sheet();
    let blocks = (sheet.regions().iter())
        .map(|region| {
            let page = sheet.region_page(region.id);
            format!("{:?} {page:?} {:?}", region.pos, region.kind)
        })
        .collect();
    let editing = fixture.harness.state().editing_region().is_some();
    (sheet.pages.len(), blocks, editing)
}

#[test]
fn every_shortcut_in_the_menus_does_what_its_row_does() {
    use mathcrab_app::context_menu::{ContextInfo, ContextTarget, context_entries};
    for target in [ContextTarget::Page, ContextTarget::Blocks] {
        let info = ContextInfo {
            target,
            selected: 1,
            calculates: true,
            disabled: false,
            show_border: false,
            area: None,
            symbolic: None,
            control: None,
            include: Some(false),
            plot: true,
            tagged: Some(false),
            misspelled: false,
            link: false,
            linkable: false,
            in_matrix: false,
            grid: true,
            empty_line: false,
        };
        let mut checked = 0;
        for entry in context_entries(&info).into_iter().flatten() {
            // Copying and pasting arrive as events of their own.
            if entry.shortcut.is_empty() || matches!(entry.label, "Cut" | "Copy" | "Paste") {
                continue;
            }
            let results = [true, false].map(|by_menu| {
                let mut fixture = Fixture::with_math(&["x := 2"]);
                let before = outcome(&fixture);
                match target {
                    ContextTarget::Page => fixture.right_click_page(),
                    _ => fixture.right_click_block(0),
                }
                if by_menu {
                    fixture.choose(entry.label);
                } else {
                    let (modifiers, key) = keys(entry.shortcut);
                    fixture.harness.key_press(egui::Key::Escape);
                    fixture.harness.run();
                    fixture.harness.key_press_modifiers(modifiers, key);
                    fixture.harness.run();
                }
                let after = outcome(&fixture);
                assert_ne!(after, before, "{} does nothing", entry.label);
                after
            });
            assert_eq!(results[0], results[1], "{}", entry.shortcut);
            checked += 1;
        }
        assert!(checked >= 2, "{target:?}");
    }
}
