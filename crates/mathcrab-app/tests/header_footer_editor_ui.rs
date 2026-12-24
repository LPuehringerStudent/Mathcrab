//! Headless UI coverage for editing headers and footers in place on the page.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::export::worksheet_to_html;
use mathcrab_app::page_presentation::HeaderFooterBand;
use mathcrab_app::render_bridge::Point;
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{
    HeaderFooterContent, HeaderFooterField, HeaderFooterItem, HeaderFooterRichText,
    HeaderFooterRun, HeaderFooterRunContent, HeaderFooterSet, ImageContent, ImageFormat,
    ImageSource, Position, TextAlignment, TextRunStyle, from_mcrab_str, to_mcrab_string,
};

type Ui = Harness<'static, MathcrabApp>;

fn build_harness(app: MathcrabApp) -> Ui {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 950.0))
        .with_pixels_per_point(2.0)
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(16)
        .allow_missing_glyphs()
        .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
    harness.run();
    harness
}

fn blank_app() -> MathcrabApp {
    MathcrabApp::with_paths(StartupOptions { open: None }, None, None)
}

fn app_with_pages(pages: usize) -> MathcrabApp {
    let mut app = blank_app();
    for _ in 1..pages {
        app.add_page_current();
    }
    app.go_to_page(0);
    app
}

/// Screen position of a point on a page.
fn page_point(harness: &Ui, page: usize, x: f32, y: f32) -> egui::Pos2 {
    let app = harness.state();
    let origin = app.sheet().page_origin(page);
    let at = app.view_model().view.doc_to_screen(Point {
        x: origin.x + x,
        y: origin.y + y,
    });
    harness.get_by_label("Worksheet canvas").rect().min + egui::vec2(at.x, at.y)
}

fn button(harness: &mut Ui, pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) {
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    });
}

/// Click `clicks` times in quick succession.
fn click(harness: &mut Ui, pos: egui::Pos2, clicks: usize) {
    harness.event(egui::Event::PointerMoved(pos));
    for _ in 0..clicks {
        button(harness, pos, true, egui::Modifiers::NONE);
        button(harness, pos, false, egui::Modifiers::NONE);
    }
    harness.run();
}

fn click_page(harness: &mut Ui, page: usize, x: f32, y: f32) {
    // Leave the double-click window of the previous click.
    for _ in 0..40 {
        harness.step();
    }
    let pos = page_point(harness, page, x, y);
    click(harness, pos, 1);
}

fn double_click_page(harness: &mut Ui, page: usize, x: f32, y: f32) {
    for _ in 0..40 {
        harness.step();
    }
    let pos = page_point(harness, page, x, y);
    click(harness, pos, 2);
}

fn press_and_drag(harness: &mut Ui, from: egui::Pos2, by: egui::Vec2) -> egui::Pos2 {
    harness.event(egui::Event::PointerMoved(from));
    harness.step();
    button(harness, from, true, egui::Modifiers::NONE);
    harness.step();
    for step in 1..=5 {
        harness.event(egui::Event::PointerMoved(from + by * (step as f32 / 5.0)));
        harness.step();
    }
    from + by
}

fn drag(harness: &mut Ui, from: egui::Pos2, by: egui::Vec2) {
    let end = press_and_drag(harness, from, by);
    button(harness, end, false, egui::Modifiers::NONE);
    harness.run();
}

fn type_text(harness: &mut Ui, text: &str) {
    for ch in text.chars() {
        harness.event(egui::Event::Text(ch.to_string()));
        harness.step();
    }
    harness.run();
}

fn press(harness: &mut Ui, label: &str) {
    harness.get_by_label(label).click();
    harness.run();
}

fn set(harness: &Ui) -> &HeaderFooterSet {
    &harness.state().document().worksheet.header_footer
}

fn header(harness: &Ui) -> &[HeaderFooterItem] {
    &set(harness).header
}

fn position(item: &HeaderFooterItem) -> Position {
    item.position.expect("item has a position")
}

/// Screen point inside the move band of an item, just above its left end.
fn grip(harness: &Ui, item: usize) -> egui::Pos2 {
    let app = harness.state();
    let (_, rect) = app
        .header_footer_item_rects()
        .into_iter()
        .find(|(index, _)| *index == item)
        .expect("item is drawn");
    let at = app.view_model().view.doc_to_screen(Point {
        x: rect.x + rect.width * 0.5,
        y: rect.y,
    });
    harness.get_by_label("Worksheet canvas").rect().min + egui::vec2(at.x, at.y - 3.0)
}

fn begin(harness: &mut Ui, band: HeaderFooterBand) {
    assert!(harness.state_mut().begin_header_footer_edit(band));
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

fn aligned(alignment: TextAlignment, text: &str) -> HeaderFooterItem {
    HeaderFooterItem::rich_text(HeaderFooterRichText::new(
        alignment,
        vec![HeaderFooterRun::plain_text(text)],
    ))
}

/// Whether any painted text contains `text`.
fn paints(harness: &Ui, text: &str) -> bool {
    harness.output().shapes.iter().any(|clipped| {
        matches!(&clipped.shape, egui::Shape::Text(shape) if shape.galley.text().contains(text))
    })
}

#[test]
fn double_clicking_a_margin_edits_it_in_place_and_the_body_leaves() {
    let mut harness = build_harness(app_with_pages(2));
    double_click_page(&mut harness, 0, 200.0, 30.0);
    let editor = harness.state().header_footer_editor().expect("header mode");
    assert_eq!(editor.label(), "Header");
    assert_eq!(editor.page, 0);
    // The band stays on the page: a tab names it and the toolbar is docked.
    assert!(paints(&harness, "Header"));
    let toolbar = harness.get_by_label("Close header and footer").rect();
    let canvas = harness.get_by_label("Worksheet canvas").rect();
    assert!(toolbar.bottom() <= canvas.top() + 1.0, "{toolbar} {canvas}");

    // The body ignores a single click but leaves on a double click.
    let regions = harness.state().sheet().regions.len();
    click_page(&mut harness, 0, 200.0, 300.0);
    assert!(harness.state().header_footer_editor_open());
    type_text(&mut harness, " ");
    assert_eq!(harness.state().sheet().regions.len(), regions);
    double_click_page(&mut harness, 0, 200.0, 300.0);
    assert!(!harness.state().header_footer_editor_open());
    let insertion = harness.state().insertion_point().expect("insertion point");
    assert!((insertion.pos.y - 300.0).abs() <= 8.0);
}

#[test]
fn escape_finishes_the_item_first_and_then_the_mode() {
    let mut harness = build_harness(blank_app());
    double_click_page(&mut harness, 0, 120.0, 30.0);
    type_text(&mut harness, "Beam");
    assert!(
        harness
            .state()
            .header_footer_editor()
            .unwrap()
            .edit
            .is_some()
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    let editor = harness.state().header_footer_editor().expect("still open");
    assert!(editor.edit.is_none());
    assert_eq!(editor.selected, Some(0));
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(!harness.state().header_footer_editor_open());
    assert_eq!(header(&harness).len(), 1);
}

#[test]
fn clicking_and_typing_places_text_at_the_pointer() {
    let mut harness = build_harness(blank_app());
    begin(&mut harness, HeaderFooterBand::Header);
    click_page(&mut harness, 0, 203.0, 40.0);
    type_text(&mut harness, "Beam report");
    let [item] = header(&harness) else {
        panic!("one item expected: {:?}", header(&harness));
    };
    assert_eq!(
        item.content,
        HeaderFooterContent::Text("Beam report".into())
    );
    let at = position(item);
    assert!(
        (at.x - 203.0).abs() <= 3.7 && (at.y - 40.0).abs() <= 3.7,
        "{at:?}"
    );
    // It is drawn where it is stored.
    let (_, rect) = harness.state().header_footer_item_rects()[0];
    assert!((rect.x - at.x).abs() < 0.01 && (rect.y - at.y).abs() < 0.01);

    // Editing goes on after clicking into the text.
    harness.key_press(egui::Key::Escape);
    harness.run();
    click_page(&mut harness, 0, at.x + 18.0, at.y + 6.0);
    harness.key_press(egui::Key::Home);
    harness.run();
    type_text(&mut harness, "A ");
    assert_eq!(
        header(&harness)[0].content,
        HeaderFooterContent::Text("A Beam report".into())
    );
}

#[test]
fn fields_go_inline_at_the_caret_and_show_live_values_on_every_page() {
    let mut harness = build_harness(app_with_pages(3));
    begin(&mut harness, HeaderFooterBand::Header);
    type_text(&mut harness, "Page ");
    press(&mut harness, "Page number");
    type_text(&mut harness, " of ");
    press(&mut harness, "Page count");
    let [item] = header(&harness) else {
        panic!("fields stay inside the text");
    };
    let HeaderFooterContent::RichText(rich) = &item.content else {
        panic!("rich text expected");
    };
    let content: Vec<_> = rich.runs.iter().map(|run| run.content.clone()).collect();
    assert_eq!(
        content,
        [
            HeaderFooterRunContent::Text("Page ".into()),
            HeaderFooterRunContent::Field(HeaderFooterField::PageNumber),
            HeaderFooterRunContent::Text(" of ".into()),
            HeaderFooterRunContent::Field(HeaderFooterField::TotalPages),
        ]
    );
    // While typing, the page being edited shows the values too.
    // The status bar shows the same words.
    let shown = |harness: &Ui| painted_text(harness, "Page 1 of 3").len();
    assert_eq!(shown(&harness), 2);
    // Backspace removes a field as one character.
    harness.key_press(egui::Key::Backspace);
    harness.run();
    assert_eq!(shown(&harness), 1);
    press(&mut harness, "Page count");
    press(&mut harness, "Close header and footer");
    harness.state_mut().go_to_page(1);
    harness.run();
    assert!(
        !painted_text(&harness, "2").is_empty(),
        "page 2 shows its number"
    );
}

#[test]
fn standalone_fields_are_placed_side_by_side_at_the_crosshair() {
    let mut harness = build_harness(app_with_pages(3));
    begin(&mut harness, HeaderFooterBand::Footer);
    press(&mut harness, "Page X of Y");
    press(&mut harness, "Date saved");
    let footer = &set(&harness).footer;
    assert_eq!(footer.len(), 2);
    assert_eq!(
        footer[1].content,
        HeaderFooterContent::Field(HeaderFooterField::SavedDate)
    );
    let rects = harness.state().header_footer_item_rects();
    assert!(rects[0].1.right() < rects[1].1.x, "{rects:?}");
}

#[test]
fn math_is_typeset_in_the_band_and_incomplete_math_is_never_dropped_silently() {
    let mut harness = build_harness(blank_app());
    begin(&mut harness, HeaderFooterBand::Header);
    press(&mut harness, "Insert math");
    type_text(&mut harness, "a/b");
    assert!(matches!(
        header(&harness)[0].content,
        HeaderFooterContent::Math(_)
    ));
    let one_line = 9.0 * 1.4;
    let (_, rect) = harness.state().header_footer_item_rects()[0];
    assert!(
        rect.height > one_line,
        "a fraction is typeset in 2D: {rect:?}"
    );

    // An unfinished operator keeps the item open and says why.
    type_text(&mut harness, "+");
    harness.key_press(egui::Key::Escape);
    harness.run();
    let editor = harness.state().header_footer_editor().unwrap();
    assert!(editor.edit.is_some());
    assert!(
        editor
            .notice
            .as_deref()
            .is_some_and(|text| text.contains("not complete"))
    );
    assert!(paints(&harness, "not complete"));
    press(&mut harness, "Close header and footer");
    assert!(harness.state().header_footer_editor_open());
    type_text(&mut harness, "1");
    assert!(
        harness
            .state()
            .header_footer_editor()
            .unwrap()
            .notice
            .is_none()
    );
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert!(
        harness
            .state()
            .header_footer_editor()
            .unwrap()
            .edit
            .is_none()
    );
    let saved = to_mcrab_string(&harness.state().document().worksheet).unwrap();
    assert!(from_mcrab_str(&saved).is_ok());
    assert_eq!(header(&harness).len(), 1);
}

#[test]
fn inline_math_joins_a_text_item() {
    let mut harness = build_harness(blank_app());
    begin(&mut harness, HeaderFooterBand::Header);
    type_text(&mut harness, "Load ");
    harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::M);
    harness.run();
    type_text(&mut harness, "q");
    harness.key_press(egui::Key::Enter);
    harness.run();
    type_text(&mut harness, " max");
    let HeaderFooterContent::RichText(rich) = &header(&harness)[0].content else {
        panic!("rich text expected");
    };
    assert_eq!(rich.runs.len(), 3);
    assert!(matches!(
        rich.runs[1].content,
        HeaderFooterRunContent::Math(_)
    ));
}

#[test]
fn dragging_moves_an_item_and_the_new_place_is_saved_and_exported() {
    let mut harness = build_harness(blank_app());
    begin(&mut harness, HeaderFooterBand::Header);
    click_page(&mut harness, 0, 100.0, 20.0);
    type_text(&mut harness, "Title");
    harness.key_press(egui::Key::Escape);
    harness.run();
    let from = position(&header(&harness)[0]);
    let zoom = harness.state().view_model().view.zoom();
    let start = grip(&harness, 0);
    drag(&mut harness, start, egui::vec2(144.0, 14.4) * zoom);
    let to = position(&header(&harness)[0]);
    assert!((to.x - from.x - 144.0).abs() < 0.1, "{from:?} {to:?}");
    assert!((to.y - from.y - 14.4).abs() < 0.1, "{from:?} {to:?}");

    let worksheet = &harness.state().document().worksheet;
    let saved = from_mcrab_str(&to_mcrab_string(worksheet).unwrap()).unwrap();
    assert_eq!(saved.header_footer, worksheet.header_footer);
    let html = worksheet_to_html(worksheet);
    assert!(
        html.contains(&format!("left:{:.2}pt;top:{:.2}pt", to.x, to.y)),
        "{html}"
    );
    // One undo step puts it back, one redo step moves it again.
    harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Z);
    harness.run();
    assert_eq!(position(&header(&harness)[0]), from);
    harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Y);
    harness.run();
    assert_eq!(position(&header(&harness)[0]), to);
}

#[test]
fn escape_during_a_drag_puts_the_item_back() {
    let mut app = blank_app();
    let items = vec![HeaderFooterItem::text("Title").at(100.8, 23.4)];
    assert!(app.set_header_footer_items(HeaderFooterBand::Header, items.clone()));
    let mut harness = build_harness(app);
    begin(&mut harness, HeaderFooterBand::Header);
    let start = grip(&harness, 0);
    let end = press_and_drag(&mut harness, start, egui::vec2(120.0, 20.0));
    assert_ne!(header(&harness), items);
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(header(&harness), items);
    button(&mut harness, end, false, egui::Modifiers::NONE);
    harness.run();
    assert_eq!(header(&harness), items);
    assert!(harness.state().header_footer_editor_open());
}

#[test]
fn moving_a_flowing_item_keeps_the_others_in_place() {
    let mut app = blank_app();
    assert!(app.set_header_footer_items(
        HeaderFooterBand::Header,
        vec![
            aligned(TextAlignment::Left, "Left"),
            aligned(TextAlignment::Center, "Middle"),
            aligned(TextAlignment::Right, "Right"),
        ],
    ));
    let mut harness = build_harness(app);
    begin(&mut harness, HeaderFooterBand::Header);
    let before = harness.state().header_footer_item_rects();
    // A plain click changes nothing.
    let start = grip(&harness, 1);
    click(&mut harness, start, 1);
    assert!(header(&harness).iter().all(|item| item.position.is_none()));
    drag(&mut harness, start, egui::vec2(0.0, 30.0));
    let after = harness.state().header_footer_item_rects();
    assert!(header(&harness).iter().all(|item| item.position.is_some()));
    for index in [0, 2] {
        assert!((before[index].1.x - after[index].1.x).abs() < 0.2);
        assert!((before[index].1.y - after[index].1.y).abs() < 0.2);
    }
    assert!(after[1].1.y > before[1].1.y + 10.0);
}

#[test]
fn arrows_nudge_and_delete_removes_the_selected_item() {
    let mut app = blank_app();
    assert!(app.set_header_footer_items(
        HeaderFooterBand::Header,
        vec![HeaderFooterItem::text("Title").at(100.8, 23.4)],
    ));
    let mut harness = build_harness(app);
    begin(&mut harness, HeaderFooterBand::Header);
    let at = grip(&harness, 0);
    click(&mut harness, at, 1);
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    harness.key_press(egui::Key::ArrowDown);
    harness.run();
    let moved = position(&header(&harness)[0]);
    assert!(
        (moved.x - 108.0).abs() < 0.01 && (moved.y - 30.6).abs() < 0.01,
        "{moved:?}"
    );
    harness.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowLeft);
    harness.run();
    assert!((position(&header(&harness)[0]).x - 107.0).abs() < 0.01);
    harness.key_press(egui::Key::Delete);
    harness.run();
    assert!(header(&harness).is_empty());
    harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Z);
    harness.run();
    assert_eq!(header(&harness).len(), 1);
}

#[test]
fn undo_steps_back_through_typing_while_the_item_stays_open() {
    let mut harness = build_harness(blank_app());
    begin(&mut harness, HeaderFooterBand::Header);
    type_text(&mut harness, "ab");
    harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Z);
    harness.run();
    assert_eq!(
        header(&harness)[0].content,
        HeaderFooterContent::Text("a".into())
    );
    type_text(&mut harness, "c");
    assert_eq!(
        header(&harness)[0].content,
        HeaderFooterContent::Text("ac".into())
    );
    for _ in 0..2 {
        harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Z);
        harness.run();
    }
    assert!(header(&harness).is_empty());
    assert!(harness.state().header_footer_editor_open());
}

#[test]
fn images_are_drawn_dragged_and_resized_by_their_corner() {
    let mut harness = build_harness(blank_app());
    begin(&mut harness, HeaderFooterBand::Header);
    click_page(&mut harness, 0, 90.0, 20.0);
    assert!(
        harness
            .state_mut()
            .insert_header_footer_image(tiny_png_image())
    );
    harness.run();
    let (_, rect) = harness.state().header_footer_item_rects()[0];
    assert_eq!((rect.width, rect.height), (24.0, 24.0));
    let zoom = harness.state().view_model().view.zoom();
    let corner = page_point(&harness, 0, rect.right(), rect.bottom()) + egui::vec2(3.0, 3.0);
    drag(&mut harness, corner, egui::vec2(12.0, 12.0) * zoom);
    let HeaderFooterContent::Image(image) = &header(&harness)[0].content else {
        panic!("image expected");
    };
    assert!((image.display_width - 36.0).abs() < 0.5, "{image:?}");
    assert!((image.display_width - image.display_height).abs() < 0.01);
    // The whole picture is a handle.
    let middle = page_point(&harness, 0, rect.x + 15.0, rect.y + 15.0);
    let from = position(&header(&harness)[0]);
    drag(&mut harness, middle, egui::vec2(72.0, 0.0) * zoom);
    assert!((position(&header(&harness)[0]).x - from.x - 72.0).abs() < 4.0);
}

#[test]
fn formatting_applies_to_the_selected_item_and_alignment_follows_the_margins() {
    let mut app = blank_app();
    assert!(app.set_header_footer_items(
        HeaderFooterBand::Header,
        vec![HeaderFooterItem::text("Report").at(100.8, 23.4)],
    ));
    let mut harness = build_harness(app);
    begin(&mut harness, HeaderFooterBand::Header);
    let at = grip(&harness, 0);
    click(&mut harness, at, 1);
    press(&mut harness, "B");
    press(&mut harness, "U");
    press(&mut harness, "Right");
    let item = &header(&harness)[0];
    let HeaderFooterContent::RichText(rich) = &item.content else {
        panic!("formatted text expected");
    };
    assert_eq!(rich.alignment, TextAlignment::Right);
    assert!(rich.runs[0].style.bold && rich.runs[0].style.underline);
    let (_, rect) = harness.state().header_footer_item_rects()[0];
    assert!((rect.right() - (612.0 - 75.6)).abs() < 0.5, "{rect:?}");
}

#[test]
fn first_page_slots_change_the_option_only_when_content_is_added() {
    let mut harness = build_harness(app_with_pages(2));
    harness
        .state_mut()
        .begin_header_footer_edit_for_slot(HeaderFooterBand::Header, true);
    harness.run();
    let editor = harness.state().header_footer_editor().unwrap();
    assert!(editor.first_page && editor.label() == "First page header");
    assert!(!set(&harness).different_first_page);
    press(&mut harness, "Footer");
    assert!(!set(&harness).different_first_page);
    type_text(&mut harness, "Cover");
    assert!(set(&harness).different_first_page);
    assert_eq!(set(&harness).first_page_footer.len(), 1);

    // The other pages keep their own header, reached by double-clicking there.
    press(&mut harness, "Close header and footer");
    harness.state_mut().go_to_page(1);
    harness.run();
    double_click_page(&mut harness, 1, 200.0, 30.0);
    let editor = harness.state().header_footer_editor().unwrap();
    assert!(!editor.first_page && editor.page == 1);
}

#[test]
fn page_numbering_settings_are_one_undo_step_each() {
    let mut harness = build_harness(blank_app());
    begin(&mut harness, HeaderFooterBand::Header);
    press(&mut harness, "Different first page");
    assert!(set(&harness).different_first_page);
    assert!(harness.state().header_footer_editor().unwrap().first_page);
    assert!(harness.state_mut().undo());
    harness.run();
    assert!(!set(&harness).different_first_page);

    // Numbers typed into the toolbar do not end up in the band.
    press(&mut harness, "Close header and footer");
    begin(&mut harness, HeaderFooterBand::Header);
    for (name, digits) in [("Start at", "15"), ("Add to count", "3")] {
        let field = harness.get_by_role_and_label(egui::accesskit::Role::TextInput, name);
        let center = field.rect().center();
        for _ in 0..40 {
            harness.step();
        }
        click(&mut harness, center, 1);
        harness.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::A);
        harness.run();
        type_text(&mut harness, digits);
        harness.key_press(egui::Key::Enter);
        harness.run();
    }
    assert_eq!(set(&harness).starting_page_number, 15);
    assert_eq!(set(&harness).total_pages_offset, 3);
    assert!(header(&harness).is_empty());
    assert!(harness.state_mut().undo());
    assert!(harness.state_mut().undo());
    assert_eq!(set(&harness).starting_page_number, 1);
    assert_eq!(set(&harness).total_pages_offset, 0);
}

#[test]
fn a_click_in_the_other_band_switches_to_it() {
    let mut harness = build_harness(blank_app());
    begin(&mut harness, HeaderFooterBand::Header);
    type_text(&mut harness, "Title");
    harness
        .state_mut()
        .begin_header_footer_edit(HeaderFooterBand::Footer);
    harness.run();
    assert_eq!(
        harness.state().header_footer_editor().unwrap().label(),
        "Footer"
    );
    type_text(&mut harness, "Foot");
    assert_eq!(set(&harness).footer.len(), 1);
    assert_eq!(header(&harness).len(), 1);
    press(&mut harness, "Header");
    assert_eq!(
        harness.state().header_footer_editor().unwrap().label(),
        "Header"
    );
}

#[test]
fn runs_keep_their_order_for_every_alignment() {
    for alignment in [
        TextAlignment::Left,
        TextAlignment::Center,
        TextAlignment::Right,
    ] {
        let bold = TextRunStyle {
            bold: true,
            ..TextRunStyle::default()
        };
        let mut app = blank_app();
        app.set_header_footer_items(
            HeaderFooterBand::Header,
            vec![HeaderFooterItem::rich_text(HeaderFooterRichText::new(
                alignment,
                vec![
                    HeaderFooterRun::new(HeaderFooterRunContent::Text("Alpha".into()), bold),
                    HeaderFooterRun::plain_text("Omega"),
                ],
            ))],
        );
        let harness = build_harness(app);
        let find = |text| painted_text(&harness, text)[0];
        let (first, last) = (find("Alpha"), find("Omega"));
        assert!(first.right() <= last.left() + 2.0, "{alignment:?}");
        let middle = (first.left() + last.right()) / 2.0 - page_point(&harness, 0, 306.0, 30.0).x;
        match alignment {
            TextAlignment::Left => assert!(middle < -100.0, "{middle}"),
            TextAlignment::Right => assert!(middle > 100.0, "{middle}"),
            _ => assert!(middle.abs() < 4.0, "{middle}"),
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

#[test]
fn entering_populated_band_from_ribbon_places_crosshair_clear_of_existing_content() {
    let mut harness = build_harness(blank_app());
    begin(&mut harness, HeaderFooterBand::Footer);
    type_text(&mut harness, "First");
    assert!(harness.state_mut().close_header_footer_edit());
    harness.run();

    // Re-entering from the ribbon must not drop the crosshair on top of "First".
    begin(&mut harness, HeaderFooterBand::Footer);
    type_text(&mut harness, "Second");
    let rects = harness.state().header_footer_item_rects();
    assert_eq!(rects.len(), 2, "{rects:?}");
    assert!(
        rects[0].1.right() <= rects[1].1.x,
        "new text should not overlap existing item at default crosshair: {rects:?}"
    );
}

fn corner(harness: &Ui, item: usize) -> egui::Pos2 {
    let (_, rect) = item_rect(harness, item);
    page_point(harness, 0, rect.right(), rect.bottom()) + egui::vec2(3.0, 3.0)
}

fn item_rect(harness: &Ui, item: usize) -> (usize, mathcrab_app::render_bridge::Rect) {
    let rects = harness.state().header_footer_item_rects();
    let found = rects.into_iter().find(|(index, _)| *index == item);
    found.expect("item is drawn")
}

#[test]
fn a_text_box_is_as_wide_as_it_was_dragged() {
    let mut app = blank_app();
    let text = "A longer title that takes two lines";
    let items = vec![HeaderFooterItem::text(text).at(90.0, 9.0)];
    assert!(app.set_header_footer_items(HeaderFooterBand::Header, items));
    let mut harness = build_harness(app);
    begin(&mut harness, HeaderFooterBand::Header);
    let zoom = harness.state().view_model().view.zoom();
    let (_, natural) = item_rect(&harness, 0);
    // The corner of a selected item resizes it.
    let at = grip(&harness, 0);
    click(&mut harness, at, 1);
    let from = corner(&harness, 0);

    // Wider than the text: the box stays where the pointer left it.
    drag(&mut harness, from, egui::vec2(100.0, 0.0) * zoom);
    let (_, wide) = item_rect(&harness, 0);
    assert!((wide.width - natural.width - 100.0).abs() < 4.0, "{wide:?}");
    assert_eq!(wide.height, natural.height);
    let grid = (wide.right() - 18.0) / 7.2;
    assert!((grid - grid.round()).abs() < 0.01, "on the grid: {wide:?}");

    // Moving keeps the width.
    let start = grip(&harness, 0);
    drag(&mut harness, start, egui::vec2(36.0, 0.0) * zoom);
    let (_, moved) = item_rect(&harness, 0);
    assert_eq!(moved.width, wide.width);
    assert!((moved.x - wide.x - 36.0).abs() < 0.1);

    // Narrower: the text wraps and the box grows down.
    let from = corner(&harness, 0);
    let less = egui::vec2(60.0 - moved.width * 0.5 - 100.0, 0.0);
    drag(&mut harness, from, less * zoom);
    let (_, narrow) = item_rect(&harness, 0);
    assert!(narrow.width < natural.width);
    assert!(narrow.height > natural.height * 1.5, "{narrow:?}");

    // However far it is dragged, everything stays inside the band.
    let from = corner(&harness, 0);
    drag(&mut harness, from, egui::vec2(-400.0, 0.0) * zoom);
    let (_, least) = item_rect(&harness, 0);
    let band = harness.state().header_footer_band_rect().unwrap();
    assert!(least.bottom() <= band.bottom() + 0.1, "{least:?}");

    // Saved and exported with the same box.
    let worksheet = &harness.state().document().worksheet;
    let saved = from_mcrab_str(&to_mcrab_string(worksheet).unwrap()).unwrap();
    assert_eq!(saved.header_footer, worksheet.header_footer);
    let width = header(&harness)[0].size.unwrap().width;
    let html = worksheet_to_html(worksheet);
    assert!(html.contains(&format!("width:{width:.2}pt")), "{html}");
}

#[test]
fn shift_and_arrows_change_the_width_of_an_item() {
    let mut app = blank_app();
    let items = vec![HeaderFooterItem::text("Title").at(90.0, 9.0)];
    assert!(app.set_header_footer_items(HeaderFooterBand::Header, items));
    let mut harness = build_harness(app);
    begin(&mut harness, HeaderFooterBand::Header);
    let at = grip(&harness, 0);
    click(&mut harness, at, 1);
    let width = |harness: &Ui| item_rect(harness, 0).1.width;
    let natural = width(&harness);
    for _ in 0..3 {
        harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
        harness.run();
    }
    let wide = width(&harness);
    assert!((wide - natural - 21.6).abs() < 4.0, "{natural} {wide}");
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowLeft);
    harness.run();
    assert!((wide - width(&harness) - 7.2).abs() < 0.1);
}

#[test]
fn the_band_grid_is_half_a_square_of_the_page() {
    let mut worksheet = mathcrab_document::Worksheet::new("Metric");
    worksheet.pages[0] = mathcrab_document::Page {
        width: 595.28,
        height: 841.89,
    };
    use mathcrab_app::header_footer_editor::BandGrid;
    let metric = BandGrid::new(worksheet.pages[0]);
    assert!((metric.step - 2.5 * 72.0 / 25.4).abs() < 0.001);
    let us = BandGrid::new(mathcrab_document::Page::default());
    assert!((us.step - 7.2).abs() < 0.001);
}
