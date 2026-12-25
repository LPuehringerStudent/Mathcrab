//! Naming blocks, making links to them and following those links.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::export::{PageSelection, export_worksheet_pdf};
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{
    Area, InlineNode, Paragraph, Position, Region, RegionKind, RichTextDocument, TextRun,
    Worksheet, to_mcrab_string,
};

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

fn at(y: f32) -> Position {
    Position { x: 90.0, y }
}

fn math(source: &str) -> RegionKind {
    RegionKind::Math(mathcrab_parser::parse_statement(source).unwrap())
}

fn link(url: &str, text: &str) -> RegionKind {
    let inline = InlineNode::Hyperlink {
        url: url.to_owned(),
        runs: vec![TextRun {
            text: text.to_owned(),
            ..TextRun::default()
        }],
    };
    RegionKind::RichText(RichTextDocument {
        paragraphs: vec![Paragraph {
            inlines: vec![inline],
            ..Paragraph::default()
        }],
        ..RichTextDocument::default()
    })
}

/// `x`, a link to the tag `Load`, and a collapsed area with `y` in it, which
/// has that tag.
fn sheet() -> Worksheet {
    let mut sheet = Worksheet::new("Links");
    sheet.add(at(90.0), math("x := 2"));
    sheet.add(at(150.0), link("#Load", "Go to the load"));
    let hidden = Region {
        id: 40,
        pos: at(10.0),
        kind: math("y := 3"),
        disable_calc: false,
        show_border: false,
        optimize: false,
        result_format: None,
        math_format: Default::default(),
        display_unit: None,
        tag: Some("Load".to_owned()),
    };
    let area = Area {
        collapsed: true,
        show_border: true,
        height: 80.0,
        locked: false,
        protection_hash: None,
        children: vec![hidden],
    };
    sheet.add(at(260.0), RegionKind::Area(area));
    sheet
}

impl Fixture {
    fn new(sheet: &Worksheet) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-links-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("links.mcrab");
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

    fn click(&mut self, label: &str, button: egui::PointerButton, modifiers: egui::Modifiers) {
        let rect = self.harness.get_by_label_contains(label).rect();
        // Near the left edge, because text blocks are wider than their text.
        let pos = egui::pos2(rect.left() + 24.0, rect.center().y);
        self.harness.hover_at(pos);
        self.harness.step();
        for pressed in [true, false] {
            self.harness.event(egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            });
            self.harness.step();
        }
        self.harness.run();
    }

    fn follow(&mut self) {
        let ctrl = egui::Modifiers::COMMAND | egui::Modifiers::CTRL;
        self.click("Text region 1:", egui::PointerButton::Primary, ctrl);
    }

    fn choose(&mut self, label: &str) {
        let entry = self.harness.query_all_by_label(label).last();
        entry.unwrap_or_else(|| panic!("no {label}")).click();
        self.harness.run();
    }

    fn menu(&mut self, block: &str, command: &str) {
        self.click(block, egui::PointerButton::Secondary, egui::Modifiers::NONE);
        self.choose(command);
    }

    fn type_and_enter(&mut self, text: &str) {
        self.harness.event(egui::Event::Text(text.to_owned()));
        self.harness.run();
        self.harness.key_press(egui::Key::Enter);
        self.harness.run();
    }

    fn sheet(&self) -> &Worksheet {
        &self.harness.state().document().worksheet
    }

    fn url(&self) -> &str {
        let RegionKind::RichText(document) = &self.sheet().region(1).unwrap().kind else {
            panic!("text");
        };
        match &document.paragraphs[0].inlines[0] {
            InlineNode::Hyperlink { url, .. } => url,
            other => panic!("{other:?}"),
        }
    }

    fn error(&self) -> &str {
        self.harness.state().status_error().unwrap_or_default()
    }
}

#[test]
fn a_link_opens_the_area_around_its_block() {
    let mut fixture = Fixture::new(&sheet());
    fixture.follow();
    assert_eq!(fixture.error(), "");
    let RegionKind::Area(area) = &fixture.sheet().region(2).unwrap().kind else {
        panic!("area");
    };
    assert!(!area.collapsed);
    assert_eq!(
        fixture.harness.state().view_model().selected_region,
        Some(40)
    );
}

#[test]
fn links_without_a_target_say_so() {
    for (url, message) in [
        ("#Gone", "No block has the tag “Gone”"),
        ("gone.mcrab#Load", "There is no file"),
        (
            "tool.sh",
            "“tool.sh” is a program, and links do not start programs",
        ),
    ] {
        let mut sheet = Worksheet::new("Links");
        sheet.add(at(90.0), math("x := 2"));
        sheet.add(at(150.0), link(url, "Go to nowhere"));
        let mut fixture = Fixture::new(&sheet);
        fs::write(fixture.dir.join("tool.sh"), "exit 1").unwrap();
        fixture.follow();
        assert!(fixture.error().starts_with(message), "{}", fixture.error());
    }
}

#[test]
fn a_link_opens_a_block_of_another_worksheet_once() {
    let mut start = Worksheet::new("Start");
    start.add(at(90.0), math("x := 2"));
    start.add(at(150.0), link("other%20one.mcrab#Load", "Go to the load"));
    let mut fixture = Fixture::new(&start);
    let other = fixture.dir.join("other one.mcrab");
    fs::write(&other, to_mcrab_string(&sheet()).unwrap()).unwrap();
    for _ in 0..2 {
        fixture.follow();
        assert_eq!(fixture.error(), "");
        let app = fixture.harness.state();
        assert_eq!(app.document().path.as_deref(), Some(other.as_path()));
        assert_eq!(app.view_model().selected_region, Some(40));
        assert_eq!(app.tab_count(), 2);
        assert!(fixture.harness.state_mut().switch_to_tab(0));
        fixture.harness.run();
    }
}

#[test]
fn tags_are_added_renamed_and_removed_from_the_menu() {
    let mut fixture = Fixture::new(&sheet());
    fixture.menu("Math region 0:", "Add tag…");
    fixture.type_and_enter("Load");
    let message = "Another block already has the tag “Load”";
    assert!(fixture.harness.query_by_label(message).is_some());
    assert_eq!(fixture.sheet().region(0).unwrap().tag, None);
    fixture.harness.key_press(egui::Key::Escape);
    fixture.harness.run();

    // Follow the link, which also selects its block, and rename that.
    fixture.follow();
    fixture.menu("Math region 40:", "Edit tag…");
    fixture.type_and_enter("Max load");
    assert_eq!(fixture.url(), "#Max%20load");
    fixture.follow();
    assert_eq!(fixture.error(), "");

    fixture.menu("Math region 40:", "Edit tag…");
    fixture.choose("Remove tag");
    assert!(fixture.sheet().tagged_blocks().is_empty());
    assert_eq!(fixture.url(), "#Max%20load");

    // One step back for each change.
    let command = egui::Modifiers::COMMAND;
    fixture.harness.key_press_modifiers(command, egui::Key::Z);
    fixture.harness.run();
    assert!(fixture.sheet().block_with_tag("Max load").is_some());
    fixture.harness.key_press_modifiers(command, egui::Key::Z);
    fixture.harness.run();
    assert!(fixture.sheet().block_with_tag("Load").is_some());
    assert_eq!(fixture.url(), "#Load");
}

#[test]
fn pdf_links_lead_to_the_exported_page_of_the_block() {
    let mut worksheet = Worksheet::new("Links");
    worksheet.add(at(90.0), link("#There", "over there"));
    let target = worksheet.add(at(120.0), math("x := 2"));
    worksheet.set_tag(target, "There").unwrap();
    let page = worksheet.pages[0];
    worksheet.pages.push(page);
    let has_place = |worksheet: &Worksheet, pages| {
        let pdf = export_worksheet_pdf(worksheet, pages).unwrap();
        pdf.windows(4).any(|part| part == b"/XYZ")
    };
    assert!(has_place(&worksheet, PageSelection::AllPages));
    assert!(has_place(&worksheet, PageSelection::SinglePage(0)));
    // The block is not in this file, so there is nothing to lead to.
    worksheet.set_region_page(target, 1);
    assert!(has_place(&worksheet, PageSelection::AllPages));
    assert!(!has_place(&worksheet, PageSelection::SinglePage(0)));
}
