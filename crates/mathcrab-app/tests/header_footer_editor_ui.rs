//! Headless UI coverage for the richer header/footer editor dialog.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::page_presentation::HeaderFooterBand;
use mathcrab_app::startup::StartupOptions;
use mathcrab_core::{Expr, Statement};
use mathcrab_document::{
    HeaderFooterField, HeaderFooterItem, HeaderFooterRichText, HeaderFooterRun,
    HeaderFooterRunContent, ImageContent, ImageFormat, ImageSource, TextAlignment, TextRunStyle,
};

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    build_harness_sized(app, egui::vec2(1280.0, 950.0))
}

fn build_harness_sized(app: MathcrabApp, size: egui::Vec2) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(size)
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
            .is_some_and(|editor| editor.first_page && !editor.working.different_first_page)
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
    assert!(
        !editor.working.different_first_page,
        "viewing a slot must not change the option"
    );
    harness.get_by_label("Different first page").click();
    harness.run();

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

/// Harness with `items` committed to the regular header and its editor open.
fn edit_header(items: Vec<HeaderFooterItem>, size: egui::Vec2) -> Harness<'static, MathcrabApp> {
    let mut app = blank_app();
    if !items.is_empty() {
        assert!(app.set_header_footer_items(HeaderFooterBand::Header, items));
    }
    assert!(app.begin_header_footer_edit(HeaderFooterBand::Header));
    build_harness_sized(app, size)
}

const WINDOW: egui::Vec2 = egui::vec2(1280.0, 950.0);

fn aligned(alignment: TextAlignment, text: &str) -> HeaderFooterItem {
    HeaderFooterItem::RichText(HeaderFooterRichText::new(
        alignment,
        vec![HeaderFooterRun::plain_text(text)],
    ))
}

/// Screen rectangles of every painted text equal to `text`.
fn painted_text(harness: &Harness<'static, MathcrabApp>, text: &str) -> Vec<egui::Rect> {
    harness
        .output()
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(shape) if shape.galley.text() == text => {
                Some(shape.visual_bounding_rect())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn font_family_with_spaces_can_be_typed() {
    let mut harness = edit_header(vec![HeaderFooterItem::Text("Report".into())], WINDOW);
    harness.get_by_label("Font family").focus();
    harness.run();
    for ch in "Times New Roman ".chars() {
        harness.event(egui::Event::Text(ch.to_string()));
        harness.run();
    }
    harness.get_by_label("Done").click();
    harness.run();
    let HeaderFooterItem::RichText(rich) =
        &harness.state().document().worksheet.header_footer.header[0]
    else {
        panic!("formatted header expected");
    };
    assert_eq!(
        rich.runs[0].style.font_family.as_deref(),
        Some("Times New Roman")
    );
}

#[test]
fn done_keeps_the_dialog_open_while_math_is_invalid() {
    let mut harness = edit_header(Vec::new(), WINDOW);
    assert!(harness.state_mut().insert_header_footer_math("x + 1"));
    harness.run();
    harness
        .get_by_label("Item 1 math")
        .set_text_value_accesskit("x + (");
    harness.run();
    harness.get_by_label("Done").click();
    harness.run();
    assert!(harness.state().header_footer_editor_open());
    assert!(
        harness
            .query_by_label_contains("Item 1 is not valid math")
            .is_some()
    );
    assert!(
        harness
            .state()
            .document()
            .worksheet
            .header_footer
            .header
            .is_empty()
    );

    harness
        .get_by_label("Item 1 math")
        .set_text_value_accesskit("x + 2");
    harness.run();
    harness.get_by_label("Done").click();
    harness.run();
    assert!(!harness.state().header_footer_editor_open());
    let header = &harness.state().document().worksheet.header_footer.header;
    assert!(matches!(header[..], [HeaderFooterItem::Math(_)]));
}

#[test]
fn escape_and_backdrop_ask_before_discarding_changes() {
    let mut harness = edit_header(Vec::new(), WINDOW);
    harness.get_by_label("PageNumber").click();
    harness.run();

    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.state().header_footer_editor_open());
    assert!(harness.query_by_label("Discard unsaved changes?").is_some());
    // A second Esc goes back to editing instead of discarding.
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.state().header_footer_editor_open());
    assert!(harness.query_by_label("Discard unsaved changes?").is_none());

    click_at(&mut harness, egui::pos2(8.0, 8.0));
    click_at(&mut harness, egui::pos2(8.0, 8.0));
    assert!(harness.state().header_footer_editor_open());
    assert_eq!(
        harness
            .state()
            .header_footer_editor()
            .unwrap()
            .items()
            .len(),
        1
    );
    harness.get_by_label("Discard changes").click();
    harness.run();
    assert!(!harness.state().header_footer_editor_open());
    let set = &harness.state().document().worksheet.header_footer;
    assert!(set.header.is_empty());
}

#[test]
fn adding_first_page_content_turns_the_option_on() {
    let mut harness = build_harness(blank_app());
    assert!(
        harness
            .state_mut()
            .begin_header_footer_edit_for_slot(HeaderFooterBand::Header, true)
    );
    harness.run();
    harness.get_by_label("FileName").click();
    harness.run();
    harness.get_by_label("Done").click();
    harness.run();
    let set = &harness.state().document().worksheet.header_footer;
    assert!(set.different_first_page);
    assert_eq!(set.first_page_header.len(), 1);
}

#[test]
fn plain_text_takes_an_inline_field_and_preview_matches_one_page() {
    let mut harness = edit_header(vec![HeaderFooterItem::Text("Page ".into())], WINDOW);
    harness.get_by_label("Insert inline field").click();
    harness.run();
    // The menu opens above the "PageNumber" button of the "Add item" row.
    harness
        .query_all_by_label("PageNumber")
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("inline field entry")
        .click();
    harness.run();
    let editor = harness.state().header_footer_editor().unwrap();
    let [HeaderFooterItem::RichText(rich)] = editor.items() else {
        panic!("one formatted item expected: {:?}", editor.items());
    };
    assert_eq!(rich.runs.len(), 2);
    // The worksheet has one page, so the sample page is page 1.
    assert!(
        harness
            .query_by_label_contains("preview: Page  1")
            .is_some()
    );
}

#[test]
fn preview_keeps_run_order_for_every_alignment() {
    for alignment in [
        TextAlignment::Left,
        TextAlignment::Center,
        TextAlignment::Right,
    ] {
        let bold = TextRunStyle {
            bold: true,
            ..TextRunStyle::default()
        };
        let item = HeaderFooterItem::RichText(HeaderFooterRichText::new(
            alignment,
            vec![
                HeaderFooterRun::new(HeaderFooterRunContent::Text("Alpha".into()), bold),
                HeaderFooterRun::plain_text("Omega"),
            ],
        ));
        let harness = edit_header(vec![item], WINDOW);
        let strip = harness
            .get_by_label_contains("Header/footer preview")
            .rect();
        let find = |text| {
            painted_text(&harness, text)
                .into_iter()
                .find(|rect| strip.contains_rect(*rect))
                .unwrap_or_else(|| panic!("{text} missing from the preview"))
        };
        let (first, last) = (find("Alpha"), find("Omega"));
        assert!(first.right() <= last.left() + 2.0, "{alignment:?}");
        let middle = (first.left() + last.right()) / 2.0 - strip.center().x;
        match alignment {
            TextAlignment::Left => assert!(middle < -100.0, "{middle}"),
            TextAlignment::Right => assert!(middle > 100.0, "{middle}"),
            _ => assert!(middle.abs() < 4.0, "{middle}"),
        }
    }
}

#[test]
fn dialog_buttons_stay_on_screen_with_a_long_header() {
    let items: Vec<HeaderFooterItem> = (0..40)
        .map(|index| aligned(TextAlignment::Left, &format!("Line {index}")))
        .collect();
    for height in [950.0, 720.0, 600.0] {
        let size = egui::vec2(1280.0, height);
        let mut harness = edit_header(items.clone(), size);
        // Include the discard prompt, the tallest state of the dialog.
        harness.get_by_label("PageNumber").click();
        harness.run();
        harness.key_press(egui::Key::Escape);
        harness.run();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        for label in ["Edit regular header", "Keep editing", "Done", "Cancel"] {
            let rect = harness.get_by_label(label).rect();
            assert!(screen.contains_rect(rect), "{label} at {rect} in {height}");
        }
    }
}

#[test]
fn canvas_draws_title_and_page_number_on_one_line() {
    let mut app = blank_app();
    assert!(app.set_header_footer_items(
        HeaderFooterBand::Header,
        vec![
            aligned(TextAlignment::Left, "BeamTitle"),
            aligned(TextAlignment::Right, "PageOne"),
        ],
    ));
    let harness = build_harness(app);
    let title = painted_text(&harness, "BeamTitle");
    let number = painted_text(&harness, "PageOne");
    assert_eq!((title.len(), number.len()), (1, 1));
    assert!(
        title[0].top() < number[0].bottom() && number[0].top() < title[0].bottom(),
        "{title:?} {number:?}"
    );
    assert!(title[0].right() < number[0].left());
}
