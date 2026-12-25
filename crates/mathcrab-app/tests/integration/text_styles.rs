//! The menu with text styles and the dialog that changes them.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{
    InlineNode, NamedTextStyle, Paragraph, ParagraphStyle, Position, RegionKind, RichTextDocument,
    TextRunStyle, Worksheet, to_mcrab_string,
};

type Ui = Harness<'static, MathcrabApp>;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn open(ws: &Worksheet) -> (Ui, PathBuf) {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("mathcrab-text-styles-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sheet.mcrab");
    fs::write(&path, to_mcrab_string(ws).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 950.0))
        .with_max_steps(16)
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut MathcrabApp| {
                app.show(ui);
            },
            app,
        );
    harness.run();
    (harness, dir)
}

const HEADING: NamedTextStyle = NamedTextStyle::Heading1;

fn heading(text: &str) -> RegionKind {
    let styles = Worksheet::new("").text_styles;
    let look = styles.get(HEADING).format;
    let style = ParagraphStyle {
        style_name: HEADING,
        ..ParagraphStyle::default()
    };
    let paragraph = Paragraph::new(style, vec![InlineNode::run(text, look)]);
    RegionKind::RichText(RichTextDocument::new(vec![paragraph]))
}

/// Two headings, the first one selected, with the Text tab open.
fn headings() -> (Ui, PathBuf, [u64; 2]) {
    let mut ws = Worksheet::new("Styles");
    let ids = [0.0, 90.0].map(|y| ws.add(Position { x: 0.0, y }, heading("Beam")));
    let (mut ui, dir) = open(&ws);
    ui.state_mut().select_region(ids[0]);
    ui.run();
    click(&mut ui, "Text");
    (ui, dir, ids)
}

fn click(ui: &mut Ui, label: &str) {
    ui.get_by_label(label).click();
    ui.run();
}

fn open_menu(ui: &mut Ui) {
    ui.get_by_label_contains("Styles: ").click();
    ui.run();
}

fn sheet(ui: &Ui) -> &Worksheet {
    &ui.state().document().worksheet
}

/// Style and look of the only paragraph of a block.
fn look(ui: &Ui, id: u64) -> (NamedTextStyle, TextRunStyle) {
    let RegionKind::RichText(document) = &sheet(ui).region(id).unwrap().kind else {
        panic!("text");
    };
    let paragraph = &document.paragraphs[0];
    let InlineNode::Run { style, .. } = &paragraph.inlines[0] else {
        panic!("run");
    };
    (paragraph.style.style_name, style.clone())
}

#[test]
fn a_style_from_the_menu_is_used_for_the_selected_block() {
    let (mut ui, dir, [first, second]) = headings();
    open_menu(&mut ui);
    click(&mut ui, "Title");
    let title = sheet(&ui).text_styles.get(NamedTextStyle::Title);
    assert_eq!(look(&ui, first), (title.id, title.format));
    assert_eq!(look(&ui, second).0, HEADING);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn saving_a_style_changes_all_text_that_uses_it() {
    let (mut ui, dir, ids) = headings();
    let before = look(&ui, ids[1]);
    open_menu(&mut ui);
    click(&mut ui, "Edit Heading 1");
    // The Text tab behind the dialog has the same button.
    ui.get_all_by_label("I").last().unwrap().click();
    ui.run();
    // Nothing changes before the style is saved.
    assert_eq!(look(&ui, ids[1]), before);
    click(&mut ui, "Save");
    for id in ids {
        let (style, run) = look(&ui, id);
        assert_eq!(style, HEADING);
        assert!(run.italic && run.bold);
    }
    assert!(ui.state_mut().undo());
    ui.run();
    assert_eq!(look(&ui, ids[1]), before);
    assert!(!sheet(&ui).text_styles.is_changed(HEADING));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_new_style_is_named_used_and_deleted_again() {
    let (mut ui, dir, [first, second]) = headings();
    open_menu(&mut ui);
    click(&mut ui, "New style…");
    // The suggested name is selected, so typing replaces it.
    ui.event(egui::Event::Text("heading 2".into()));
    ui.run();
    click(&mut ui, "Create");
    ui.get_by_label("There is already a style with this name");
    ui.event(egui::Event::Text("Remark".into()));
    ui.run();
    ui.key_press(Key::Enter);
    ui.run();
    let id = NamedTextStyle::from_name("Remark");
    assert!(sheet(&ui).text_styles.contains(id));
    assert_eq!(look(&ui, first).0, id);
    assert_eq!(look(&ui, second).0, HEADING);

    open_menu(&mut ui);
    click(&mut ui, "Edit Remark");
    click(&mut ui, "Delete style");
    assert!(!sheet(&ui).text_styles.contains(id));
    let normal = (NamedTextStyle::Normal, TextRunStyle::default());
    assert_eq!(look(&ui, first), normal);
    ui.get_by_label_contains("1 paragraph is normal text now");
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    ui.run();
    assert_eq!(look(&ui, first).0, id);
    assert!(ui.query_by_label_contains("normal text now").is_none());
    let _ = fs::remove_dir_all(dir);
}
