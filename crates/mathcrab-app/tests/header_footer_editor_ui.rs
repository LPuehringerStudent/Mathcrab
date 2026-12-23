//! Headless UI coverage for the richer header/footer editor dialog.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::page_presentation::HeaderFooterBand;
use mathcrab_app::startup::StartupOptions;
use mathcrab_core::{Expr, Statement};
use mathcrab_document::{
    HeaderFooterField, HeaderFooterItem, ImageContent, ImageFormat, ImageSource, TextAlignment,
};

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

fn blank_app() -> MathcrabApp {
    MathcrabApp::with_paths(StartupOptions { open: None }, None, None)
}

fn click_at(harness: &mut Harness<'static, MathcrabApp>, pos: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    harness.run();
}

fn tiny_png_image() -> ImageContent {
    ImageContent {
        source: ImageSource::Embedded {
            format: ImageFormat::Png,
            base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".into(),
        },
        display_width: 24.0,
        display_height: 24.0,
        preserve_aspect_ratio: true,
    }
}

#[test]
fn ribbon_header_footer_buttons_open_regular_and_first_page_slots() {
    let mut harness = build_harness(blank_app());
    harness.get_by_label("Document").click();
    harness.run();
    assert!(harness.query_by_label("First Page Header").is_some());
    assert!(harness.query_by_label("First Page Footer").is_some());

    harness.get_by_label("First Page Header").click();
    harness.run();
    assert!(harness.query_by_label("Edit first-page header").is_some());
    assert!(
        harness
            .state()
            .header_footer_editor()
            .is_some_and(|editor| editor.first_page && editor.working.different_first_page)
    );
    harness.get_by_label("Cancel").click();
    harness.run();

    harness.get_by_label("First Page Footer").click();
    harness.run();
    assert!(harness.query_by_label("Edit first-page footer").is_some());
    harness.get_by_label("Cancel").click();
    harness.run();
}

#[test]
fn header_footer_dialog_closes_on_escape_and_backdrop() {
    let mut harness = build_harness(blank_app());
    assert!(
        harness
            .state_mut()
            .begin_header_footer_edit(HeaderFooterBand::Header)
    );
    harness.run();
    assert!(harness.query_by_label("Edit regular header").is_some());

    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(!harness.state().header_footer_editor_open());

    assert!(
        harness
            .state_mut()
            .begin_header_footer_edit(HeaderFooterBand::Header)
    );
    harness.run();
    assert!(harness.state().header_footer_editor_open());
    click_at(&mut harness, egui::pos2(8.0, 8.0));
    assert!(!harness.state().header_footer_editor_open());
}

#[test]
fn header_footer_dialog_slots_and_pagination_controls_work() {
    let mut harness = build_harness(blank_app());
    assert!(
        harness
            .state_mut()
            .begin_header_footer_edit(HeaderFooterBand::Header)
    );
    harness.run();
    assert!(harness.query_by_label("Edit regular header").is_some());

    harness.get_by_label("First-page header").click();
    harness.run();
    assert!(harness.query_by_label("Edit first-page header").is_some());
    let editor = harness.state().header_footer_editor().unwrap();
    assert!(editor.first_page);
    assert!(editor.working.different_first_page);

    harness
        .get_by_label("Starting page number")
        .set_value_accesskit(5.0);
    harness.run();
    harness
        .get_by_label("Total pages offset")
        .set_value_accesskit(-2.0);
    harness.run();
    let editor = harness.state().header_footer_editor().unwrap();
    assert_eq!(editor.working.starting_page_number, 5);
    assert_eq!(editor.working.total_pages_offset, -2);

    harness.get_by_label("First-page footer").click();
    harness.run();
    assert!(harness.query_by_label("Edit first-page footer").is_some());
    harness.get_by_label("Done").click();
    harness.run();
    assert!(!harness.state().header_footer_editor_open());
    let set = &harness.state().document().worksheet.header_footer;
    assert!(set.different_first_page);
    assert_eq!(set.starting_page_number, 5);
    assert_eq!(set.total_pages_offset, -2);
}

#[test]
fn header_footer_item_ids_stay_stable_when_removing_and_adding() {
    let mut app = blank_app();
    assert!(app.set_header_footer_items(
        HeaderFooterBand::Header,
        vec![
            HeaderFooterItem::Text("first".into()),
            HeaderFooterItem::Text("second".into()),
        ]
    ));
    let mut harness = build_harness(app);
    assert!(
        harness
            .state_mut()
            .begin_header_footer_edit(HeaderFooterBand::Header)
    );
    harness.run();
    assert_eq!(
        harness.state().header_footer_editor().unwrap().ids(),
        &[1, 2]
    );

    harness
        .query_all_by_label("Remove")
        .next()
        .expect("remove button")
        .click();
    harness.run();
    let editor = harness.state().header_footer_editor().unwrap();
    assert_eq!(editor.ids(), &[2]);
    assert_eq!(editor.items(), &[HeaderFooterItem::Text("second".into())]);

    harness.get_by_label("Add text").click();
    harness.run();
    let editor = harness.state().header_footer_editor().unwrap();
    assert_eq!(editor.ids(), &[2, 3]);
    assert_eq!(editor.items().len(), 2);
    harness.get_by_label("Cancel").click();
    harness.run();
}

#[test]
fn header_footer_formatting_alignment_and_inline_fields_edit_by_ui() {
    let mut app = blank_app();
    assert!(app.set_header_footer_items(
        HeaderFooterBand::Header,
        vec![HeaderFooterItem::Text("Report".into())]
    ));
    let mut harness = build_harness(app);
    assert!(
        harness
            .state_mut()
            .begin_header_footer_edit(HeaderFooterBand::Header)
    );
    harness.run();

    harness
        .get_by_label("Item 1 text")
        .set_text_value_accesskit("Beam report");
    harness.run();
    harness.get_by_label("Center").click();
    harness.run();
    harness.get_by_label("Bold").click();
    harness.run();
    harness.get_by_label("Italic").click();
    harness.run();
    harness.get_by_label("Underline").click();
    harness.run();
    harness.get_by_label("Font size").set_value_accesskit(14.0);
    harness.run();

    let editor = harness.state().header_footer_editor().unwrap();
    let HeaderFooterItem::RichText(rich) = &editor.items()[0] else {
        panic!("text item should convert to formatted paragraph");
    };
    assert_eq!(rich.alignment, TextAlignment::Center);
    assert_eq!(rich.runs[0].style.font_size, Some(14.0));
    assert!(rich.runs[0].style.bold);
    assert!(rich.runs[0].style.italic);
    assert!(rich.runs[0].style.underline);
    assert!(
        harness
            .state_mut()
            .header_footer_editor_mut()
            .unwrap()
            .insert_inline_field(0, HeaderFooterField::PageNumber)
    );

    harness.get_by_label("Done").click();
    harness.run();
    let HeaderFooterItem::RichText(rich) =
        &harness.state().document().worksheet.header_footer.header[0]
    else {
        panic!("formatted header persisted");
    };
    assert_eq!(rich.runs.len(), 2);
    assert_eq!(
        rich.runs[0].content,
        mathcrab_document::HeaderFooterRunContent::Text("Beam report".into())
    );
    assert_eq!(
        rich.runs[1].content,
        mathcrab_document::HeaderFooterRunContent::Field(HeaderFooterField::PageNumber)
    );
}

#[test]
fn header_footer_dynamic_field_combo_and_math_image_rows_edit() {
    let mut harness = build_harness(blank_app());
    assert!(
        harness
            .state_mut()
            .begin_header_footer_edit(HeaderFooterBand::Header)
    );
    harness.run();

    harness.get_by_label("PageNumber").click();
    harness.run();
    harness
        .state_mut()
        .header_footer_editor_mut()
        .unwrap()
        .set_field(0, HeaderFooterField::TotalPages);
    harness.run();
    assert!(harness.query_by_label("Item 1 field").is_some());

    assert!(harness.state_mut().insert_header_footer_math("x + 1"));
    harness.run();
    harness
        .get_by_label("Item 2 math")
        .set_text_value_accesskit("2 + 2");
    harness.run();
    let editor = harness.state().header_footer_editor().unwrap();
    let HeaderFooterItem::Math(statement) = &editor.items()[1] else {
        panic!("math item expected");
    };
    assert_eq!(
        statement,
        &Statement::Evaluate(Expr::Binary {
            op: mathcrab_core::BinOp::Add,
            lhs: Box::new(Expr::Number(2.0)),
            rhs: Box::new(Expr::Number(2.0)),
        })
    );

    assert!(
        harness
            .state_mut()
            .insert_header_footer_image(tiny_png_image())
    );
    harness.run();
    assert!(harness.query_by_label_contains("Embedded PNG").is_some());
    harness
        .get_by_label("Item 3 image width")
        .set_value_accesskit(48.0);
    harness.run();
    let editor = harness.state().header_footer_editor().unwrap();
    let HeaderFooterItem::Image(image) = &editor.items()[2] else {
        panic!("image item expected");
    };
    assert!((image.display_width - 48.0).abs() < 1e-3);
    assert!(harness.query_by_label_contains("Replace image").is_some());

    harness.get_by_label("Done").click();
    harness.run();
    let set = &harness.state().document().worksheet.header_footer;
    assert_eq!(
        set.header[0],
        HeaderFooterItem::Field(HeaderFooterField::TotalPages)
    );
    assert!(matches!(set.header[1], HeaderFooterItem::Math(_)));
    assert!(matches!(set.header[2], HeaderFooterItem::Image(_)));
}

#[test]
fn header_footer_long_item_list_scrolls_without_overflow_or_id_shift() {
    let mut app = blank_app();
    let items: Vec<HeaderFooterItem> = (0..64)
        .map(|index| HeaderFooterItem::Text(format!("Header line {index}")))
        .collect();
    assert!(app.set_header_footer_items(HeaderFooterBand::Header, items));
    let mut harness = build_harness(app);
    assert!(
        harness
            .state_mut()
            .begin_header_footer_edit(HeaderFooterBand::Header)
    );
    harness.run();
    assert!(harness.query_by_label("Items (64)").is_some());
    let before = harness
        .state()
        .header_footer_editor()
        .unwrap()
        .ids()
        .to_vec();
    assert_eq!(before.len(), 64);

    // The first visible row can still be removed; stable ids of later rows
    // remain unchanged instead of shifting widget state.
    harness
        .query_all_by_label("Remove")
        .next()
        .expect("first visible remove")
        .click_accesskit();
    harness.run();
    let after = harness
        .state()
        .header_footer_editor()
        .unwrap()
        .ids()
        .to_vec();
    assert_eq!(after.len(), 63);
    assert_eq!(before[1..], after[..]);
    harness.get_by_label("Cancel").click();
    harness.run();
    assert!(!harness.state().header_footer_editor_open());
}
