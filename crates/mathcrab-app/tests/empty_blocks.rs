//! Headless tests for removing blocks that are already empty: `Backspace` and
//! `Delete`, leaving a block, the crosshair left behind, and undo.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::page_presentation::HeaderFooterBand;
use mathcrab_app::render_bridge::Point;
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::worksheet_authoring::RegionTool;
use mathcrab_document::{
    HeaderFooterContent, HeaderFooterItem, Position, RegionKind, SolveBlock, SolveBlockRole,
};

type Ui = Harness<'static, MathcrabApp>;

const AT: Position = Position { x: 147.0, y: 151.0 };
const TOOLS: [RegionTool; 3] = [RegionTool::Math, RegionTool::Text, RegionTool::RichText];
const KEYS: [Key; 2] = [Key::Backspace, Key::Delete];

fn open() -> Ui {
    let app = MathcrabApp::with_paths(StartupOptions { open: None }, None, None);
    let mut ui = Harness::builder()
        .with_size(egui::vec2(1280.0, 950.0))
        .with_max_steps(16)
        .allow_missing_glyphs()
        .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
    ui.run();
    ui
}

fn press(ui: &mut Ui, key: Key) {
    ui.key_press(key);
    ui.run();
}

/// Hold a key down for `count` key events, all but the first of them repeats.
fn hold(ui: &mut Ui, key: Key, count: usize) {
    for pressed in std::iter::repeat_n(true, count).chain([false]) {
        ui.event(egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        ui.step();
    }
    ui.run();
}

fn type_text(ui: &mut Ui, text: &str) {
    for ch in text.chars() {
        ui.event(egui::Event::Text(ch.to_string()));
        ui.step();
    }
    ui.run();
}

fn undo(ui: &mut Ui) {
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    ui.run();
}

fn click_page(ui: &mut Ui, x: f32, y: f32) {
    let app = ui.state();
    let origin = app.sheet().page_origin(0);
    let at = app.view_model().view.doc_to_screen(Point {
        x: origin.x + x,
        y: origin.y + y,
    });
    let pos = ui.get_by_label("Worksheet canvas").rect().min + egui::vec2(at.x, at.y);
    ui.hover_at(pos);
    ui.step();
    for pressed in [true, false] {
        ui.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        ui.step();
    }
    ui.run();
}

fn create(ui: &mut Ui, tool: RegionTool) -> u64 {
    let id = ui.state_mut().create_region(tool, 0, AT).unwrap();
    ui.run();
    id
}

fn count(ui: &Ui) -> usize {
    ui.state().document().worksheet.regions().len()
}

fn crosshair(ui: &Ui) -> Position {
    ui.state().insertion_point().expect("crosshair").pos
}

#[test]
fn one_more_press_removes_a_cleared_block_and_one_undo_restores_it() {
    for tool in TOOLS {
        for key in KEYS {
            let mut ui = open();
            let id = create(&mut ui, tool);
            type_text(&mut ui, "a");
            if key == Key::Delete {
                press(&mut ui, Key::Home);
            }
            press(&mut ui, key);
            assert_eq!(count(&ui), 1, "{tool:?} {key:?}: only the text is deleted");
            assert_eq!(ui.state().editing_region(), Some(id));

            press(&mut ui, key);
            assert_eq!(count(&ui), 0, "{tool:?} {key:?}");
            assert_eq!(crosshair(&ui), AT);

            undo(&mut ui);
            let region = ui.state().document().worksheet.region(id).expect("undone");
            assert_eq!(region.pos, AT);
            assert_eq!(ui.state().editing_region(), Some(id));
            type_text(&mut ui, "b");
            assert_eq!(count(&ui), 1, "{tool:?} {key:?}: the block takes text");
        }
    }
}

#[test]
fn holding_the_key_clears_the_block_but_keeps_it() {
    for tool in TOOLS {
        let mut ui = open();
        create(&mut ui, tool);
        type_text(&mut ui, "abc");
        hold(&mut ui, Key::Backspace, 8);
        assert_eq!(count(&ui), 1, "{tool:?}");
        assert!(ui.state().editing_region().is_some());
        press(&mut ui, Key::Backspace);
        assert_eq!(count(&ui), 0, "{tool:?}");
    }
}

#[test]
fn typing_straight_afterwards_starts_a_block_in_the_same_place() {
    for tool in TOOLS {
        let mut ui = open();
        create(&mut ui, tool);
        // Both events arrive in one frame.
        ui.key_press(Key::Backspace);
        ui.event(egui::Event::Text("x".into()));
        ui.run();
        assert_eq!(count(&ui), 1, "{tool:?}");
        let region = &ui.state().document().worksheet.regions()[0];
        assert_eq!(region.pos, AT, "{tool:?}");
        assert_eq!(ui.state().editor().region_source(region.id), Some("x"));
    }
}

#[test]
fn blank_lines_are_deleted_before_the_text_block() {
    let mut ui = open();
    create(&mut ui, RegionTool::RichText);
    press(&mut ui, Key::Enter);
    press(&mut ui, Key::Backspace);
    assert_eq!(count(&ui), 1);
    press(&mut ui, Key::Backspace);
    assert_eq!(count(&ui), 0);
}

#[test]
fn leaving_an_empty_block_removes_it() {
    for tool in TOOLS {
        let mut ui = open();
        let id = create(&mut ui, tool);
        press(&mut ui, Key::Escape);
        assert_eq!(count(&ui), 0, "{tool:?}");
        assert_eq!(crosshair(&ui), AT);
        undo(&mut ui);
        assert!(ui.state().document().worksheet.region(id).is_some());

        // A click elsewhere moves the crosshair there.
        click_page(&mut ui, 360.0, 500.0);
        assert_eq!(count(&ui), 0, "{tool:?}");
        assert!(crosshair(&ui).y > 400.0);
    }
    let mut ui = open();
    create(&mut ui, RegionTool::Math);
    press(&mut ui, Key::Enter);
    assert_eq!(count(&ui), 0);
    assert_eq!(crosshair(&ui), AT);
}

#[test]
fn leaving_a_cleared_block_removes_it_but_filled_blocks_stay() {
    for tool in TOOLS {
        let mut ui = open();
        create(&mut ui, tool);
        type_text(&mut ui, "a");
        press(&mut ui, Key::Escape);
        assert_eq!(count(&ui), 1, "{tool:?}");
        press(&mut ui, Key::Enter);
        press(&mut ui, Key::Backspace);
        assert_eq!(count(&ui), 1, "{tool:?}");
        press(&mut ui, Key::Escape);
        assert_eq!(count(&ui), 0, "{tool:?}");
    }
}

#[test]
fn deleting_a_selected_block_leaves_no_crosshair() {
    for key in KEYS {
        let mut ui = open();
        create(&mut ui, RegionTool::Math);
        type_text(&mut ui, "a");
        press(&mut ui, Key::Escape);
        press(&mut ui, key);
        assert_eq!(count(&ui), 0, "{key:?}");
        assert_eq!(ui.state().insertion_point(), None);
        undo(&mut ui);
        assert_eq!(count(&ui), 1, "{key:?}");
    }
}

#[test]
fn commands_on_an_empty_block_act_on_it_instead_of_removing_it() {
    let mut ui = open();
    let id = create(&mut ui, RegionTool::RichText);
    assert!(ui.state_mut().toggle_show_border_selected());
    assert!(ui.state().document().worksheet.region(id).is_some());
    assert!(ui.state_mut().delete_selected_region());
    assert_eq!(count(&ui), 0);
    assert!(ui.state_mut().undo(), "one step for the delete");
    assert_eq!(count(&ui), 1);
}

#[test]
fn unfinished_math_is_not_an_empty_block() {
    for text in ["/", "+", "("] {
        let mut ui = open();
        let id = create(&mut ui, RegionTool::Math);
        type_text(&mut ui, text);
        press(&mut ui, Key::Escape);
        press(&mut ui, Key::Escape);
        assert!(
            ui.state().document().worksheet.region(id).is_some(),
            "{text}"
        );
    }
}

#[test]
fn deleting_in_a_ribbon_field_keeps_the_empty_block() {
    let mut ui = open();
    let id = create(&mut ui, RegionTool::Math);
    ui.get_by_label("Math").click();
    ui.run();
    ui.get_by_label("Operators").click();
    ui.run();
    type_text(&mut ui, "a");
    for key in [Key::Backspace, Key::Backspace, Key::Delete] {
        press(&mut ui, key);
        assert_eq!(ui.state().editing_region(), Some(id), "{key:?}");
    }
    type_text(&mut ui, "square root");
    press(&mut ui, Key::Enter);
    assert_eq!(count(&ui), 1);
    assert_eq!(ui.state().editing_region(), Some(id));
    assert_ne!(ui.state().editor().region_source(id), Some(""));
}

fn solve_block(ui: &Ui, id: u64) -> &SolveBlock {
    match &ui.state().document().worksheet.region(id).unwrap().kind {
        RegionKind::SolveBlock(block) => block,
        other => panic!("solve block expected: {other:?}"),
    }
}

/// Equation ids of the guess band from top to bottom.
fn guesses(ui: &Ui, id: u64) -> Vec<u64> {
    let mut children: Vec<_> = solve_block(ui, id)
        .children
        .iter()
        .filter(|child| child.role == SolveBlockRole::Guess)
        .collect();
    children.sort_by(|a, b| a.region.pos.y.total_cmp(&b.region.pos.y));
    children.iter().map(|child| child.region.id).collect()
}

#[test]
fn an_empty_solve_block_goes_only_when_nothing_is_inside() {
    for key in KEYS {
        let mut ui = open();
        let id = ui.state_mut().insert_solve_block().unwrap();
        ui.run();
        let place = ui.state().document().worksheet.region(id).unwrap().pos;
        type_text(&mut ui, "a");
        press(&mut ui, Key::Backspace);
        press(&mut ui, key);
        assert!(solve_block(&ui, id).children.is_empty(), "{key:?}");
        let band = ui.state().insertion_point().unwrap().parent_band;
        assert_eq!(band, Some((id, SolveBlockRole::Guess)));

        press(&mut ui, key);
        assert_eq!(count(&ui), 0, "{key:?}");
        assert_eq!(crosshair(&ui), place);
        undo(&mut ui);
        assert_eq!(count(&ui), 1, "{key:?}");
    }
}

#[test]
fn a_solve_block_with_equations_stays_and_a_removed_equation_is_replaced_in_place() {
    let mut ui = open();
    let id = ui.state_mut().insert_solve_block().unwrap();
    ui.run();
    for name in ["a", "b", "c"] {
        type_text(&mut ui, name);
        press(&mut ui, Key::Enter);
    }
    let [first, middle, last] = guesses(&ui, id)[..] else {
        panic!("three equations expected");
    };
    assert!(ui.state_mut().select_region(middle));
    assert!(ui.state_mut().edit_selected());
    ui.run();
    press(&mut ui, Key::Backspace);
    press(&mut ui, Key::Backspace);
    assert_eq!(guesses(&ui, id), [first, last]);
    press(&mut ui, Key::Backspace);
    assert_eq!(guesses(&ui, id), [first, last], "the block is not empty");

    type_text(&mut ui, "z");
    let new = ui.state().editing_region().unwrap();
    assert_eq!(guesses(&ui, id), [first, new, last]);
}

#[test]
fn a_block_in_an_area_is_replaced_inside_the_area() {
    let mut ui = open();
    let area = ui.state_mut().insert_collapsible_area().unwrap();
    ui.run();
    let visual = ui.state().sheet().layout.area(area).unwrap().pos;
    click_page(&mut ui, visual.x + 60.0, visual.y + 40.0);
    assert_eq!(
        ui.state().insertion_point().unwrap().parent_area,
        Some(area)
    );
    let place = |ui: &Ui| match &ui.state().document().worksheet.region(area).unwrap().kind {
        RegionKind::Area(area) => area.children.iter().map(|c| c.pos).collect::<Vec<_>>(),
        other => panic!("area expected: {other:?}"),
    };
    type_text(&mut ui, "a");
    let before = place(&ui);
    assert_eq!(before.len(), 1);
    press(&mut ui, Key::Backspace);
    press(&mut ui, Key::Backspace);
    assert!(place(&ui).is_empty());
    type_text(&mut ui, "b");
    let after = place(&ui);
    assert_eq!(after.len(), 1);
    assert!((after[0].x - before[0].x).abs() < 0.01 && (after[0].y - before[0].y).abs() < 0.01);
}

fn header(ui: &Ui) -> &[HeaderFooterItem] {
    &ui.state().document().worksheet.header_footer.header
}

fn header_crosshair(ui: &Ui) -> Position {
    let mode = ui.state().header_footer_editor().expect("header mode");
    assert!(mode.edit.is_none(), "no item is open");
    mode.crosshair.expect("header crosshair")
}

fn begin_header(ui: &mut Ui) {
    assert!(
        ui.state_mut()
            .begin_header_footer_edit(HeaderFooterBand::Header)
    );
    ui.run();
}

#[test]
fn empty_header_text_closes_and_typing_starts_again_in_place() {
    for key in KEYS {
        let mut ui = open();
        begin_header(&mut ui);
        type_text(&mut ui, "a");
        let place = header(&ui)[0].position.unwrap();
        if key == Key::Delete {
            press(&mut ui, Key::Home);
        }
        hold(&mut ui, key, 4);
        assert!(header(&ui).is_empty());
        let mode = ui.state().header_footer_editor().unwrap();
        assert!(mode.edit.is_some(), "{key:?}: a held key keeps the item");
        press(&mut ui, key);
        assert_eq!(header_crosshair(&ui), place);
        type_text(&mut ui, "b");
        assert_eq!(
            header(&ui),
            [HeaderFooterItem::text("b").at(place.x, place.y)]
        );
    }
}

#[test]
fn one_undo_restores_a_removed_header_item() {
    let mut ui = open();
    begin_header(&mut ui);
    type_text(&mut ui, "a");
    let text = header(&ui).to_vec();
    press(&mut ui, Key::Backspace);
    press(&mut ui, Key::Backspace);
    undo(&mut ui);
    assert_eq!(header(&ui), text);
}

#[test]
fn header_math_is_removed_by_the_key_or_by_leaving_it_empty() {
    for leave in [Key::Backspace, Key::Delete, Key::Escape, Key::Enter] {
        let mut ui = open();
        begin_header(&mut ui);
        ui.get_by_label("Insert math").click();
        ui.run();
        type_text(&mut ui, "a");
        let math = header(&ui).to_vec();
        assert!(matches!(math[0].content, HeaderFooterContent::Math(_)));
        press(&mut ui, Key::Backspace);
        assert!(ui.state().header_footer_editor().unwrap().edit.is_some());
        press(&mut ui, leave);
        assert!(header(&ui).is_empty(), "{leave:?}");
        assert_eq!(Some(header_crosshair(&ui)), math[0].position);
        undo(&mut ui);
        assert_eq!(header(&ui), math, "{leave:?}");
    }
}

#[test]
fn a_flowing_header_item_leaves_the_crosshair_where_it_was() {
    let mut ui = open();
    begin_header(&mut ui);
    assert!(ui.state_mut().insert_header_footer_text("a"));
    let mut worksheet = ui.state().document().worksheet.clone();
    worksheet.header_footer.header[0].position = None;
    let dir = std::env::temp_dir().join(format!("mathcrab-empty-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("flowing.mcrab");
    std::fs::write(
        &path,
        mathcrab_document::to_mcrab_string(&worksheet).unwrap(),
    )
    .unwrap();
    assert!(ui.state_mut().open_path(&path));
    ui.run();
    begin_header(&mut ui);
    let (_, rect) = ui.state().header_footer_item_rects()[0];
    click_page(
        &mut ui,
        rect.x + rect.width - 1.0,
        rect.y + rect.height * 0.5,
    );
    press(&mut ui, Key::End);
    press(&mut ui, Key::Backspace);
    press(&mut ui, Key::Backspace);
    let at = header_crosshair(&ui);
    let origin = ui.state().sheet().page_origin(0);
    assert!((at.x - (rect.x - origin.x)).abs() < 0.1, "{at:?} {rect:?}");
    let _ = std::fs::remove_dir_all(dir);
}
