//! Headless UI, persistence and vector PDF tests for WP-39 rich text,
//! the Text Ribbon tab, hyperlinks, inline embedded math and
//! Find & Replace.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{EvalOutcome, REGION_PADDING, RegionDisplayKind};
use mathcrab_app::export::{PageSelection, export_worksheet_pdf};
use mathcrab_app::prefs::{Preferences, ThemePreference, save_preferences};
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::worksheet_authoring::RegionTool;
use mathcrab_core::Statement;
use mathcrab_document::{
    HeaderFooterItem, HeaderFooterSet, InlineNode, ListKind, NamedTextStyle, Paragraph,
    ParagraphStyle, PlotRegion, Position, RichTextDocument, TextAlignment, TextRunStyle,
    TextScript, Worksheet, read_mcrab_path, to_mcrab_string,
};
use mathcrab_parser::parse_statement;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-app-rich-text-{}-{label}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn app_with_paths(dir: &Path) -> MathcrabApp {
    MathcrabApp::with_paths(
        StartupOptions::default(),
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    )
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
        .with_pixels_per_point(2.0)
        .with_step_dt(0.05)
        .with_max_steps(20)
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

fn click_canvas_at(harness: &mut Harness<'static, MathcrabApp>, pos: egui::Pos2) {
    harness.hover_at(pos);
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    harness.run();
}

fn click_rich_text_point(
    harness: &mut Harness<'static, MathcrabApp>,
    region_id: u64,
    local_x: f32,
    double_click: bool,
) {
    let display = harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == region_id)
        .expect("region display");
    let page_origin = harness.state().sheet().page_origin(display.page);
    let doc_point = mathcrab_app::render_bridge::Point {
        x: page_origin.x + display.pos.x + REGION_PADDING + local_x,
        y: page_origin.y + display.pos.y + REGION_PADDING + 7.0,
    };
    let transformed = harness.state().view_model().view.doc_to_screen(doc_point);
    let canvas_min = harness.get_by_label("Worksheet canvas").rect().min;
    let pos = egui::pos2(canvas_min.x + transformed.x, canvas_min.y + transformed.y);
    if double_click {
        // Separate successive double-clicks past egui's multi-click window.
        for _ in 0..7 {
            harness.step();
        }
    }
    harness.hover_at(pos);
    harness.step();
    let clicks = if double_click { 2 } else { 1 };
    for _ in 0..clicks {
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.step();
        }
    }
    harness.run();
}

fn parse(source: &str) -> Statement {
    parse_statement(source).expect("valid source")
}

fn pdf_content_streams(bytes: &[u8]) -> Vec<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(pos) = bytes[cursor..]
        .windows(b"stream\n".len())
        .position(|window| window == b"stream\n")
    {
        let start = cursor + pos + b"stream\n".len();
        let Some(end_rel) = bytes[start..]
            .windows(b"endstream".len())
            .position(|window| window == b"endstream")
        else {
            break;
        };
        let mut raw = &bytes[start..start + end_rel];
        if raw.ends_with(b"\n") {
            raw = &raw[..raw.len() - 1];
        }
        let mut decoded = Vec::new();
        if flate2::read::ZlibDecoder::new(raw)
            .read_to_end(&mut decoded)
            .is_ok()
        {
            out.push(decoded);
        }
        cursor = start + end_rel + b"endstream".len();
    }
    out
}

fn rich_display(harness: &Harness<'static, MathcrabApp>, id: u64) -> RegionDisplayKind {
    harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == id)
        .expect("region display")
        .kind
        .clone()
}

#[test]
fn rich_text_toolbar_shortcuts_ribbon_formatting_and_live_embedded_math() {
    let dir = temp_dir("formatting");
    let app = app_with_paths(&dir);
    let mut harness = build_harness(app);

    // Create an upstream math definition x := 10 at the current page.
    let math_id = harness
        .state_mut()
        .create_region(RegionTool::Math, 0, Position { x: 72.0, y: 72.0 })
        .expect("math region");
    harness.run();
    harness.event(egui::Event::Text("x := 10".into()));
    harness.run();
    assert_eq!(
        harness.state().editor().active_source(),
        Some("x := 10"),
        "math definition entered"
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(math_id, 0);

    // Toolbar Text box places a rich text region focused for editing.
    harness.get_by_label("Text box").click();
    harness.run();
    assert_eq!(harness.state().placement_tool(), Some(RegionTool::RichText));
    click_canvas_at(&mut harness, egui::pos2(360.0, 480.0));
    let rich_id = harness
        .state()
        .view_model()
        .selected_region
        .expect("rich region selected");
    assert_eq!(harness.state().editing_region(), Some(rich_id));
    assert!(matches!(
        harness
            .state()
            .document()
            .worksheet
            .region(rich_id)
            .unwrap()
            .kind,
        mathcrab_document::RegionKind::RichText(_)
    ));
    assert!(matches!(
        rich_display(&harness, rich_id),
        RegionDisplayKind::RichText { .. }
    ));

    // Type text and apply keyboard formatting shortcuts.
    harness.event(egui::Event::Text("Hello world".into()));
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    let bold_mods = egui::Modifiers {
        ctrl: true,
        ..egui::Modifiers::NONE
    };
    harness.key_press_modifiers(bold_mods, egui::Key::B);
    harness.run();
    harness.key_press_modifiers(bold_mods, egui::Key::I);
    harness.run();
    harness.key_press_modifiers(bold_mods, egui::Key::U);
    harness.run();
    let document = match rich_display(&harness, rich_id) {
        RegionDisplayKind::RichText { document, .. } => document,
        _ => panic!("rich text display"),
    };
    let InlineNode::Run { style, .. } = &document.paragraphs[0].inlines[0] else {
        panic!("run expected");
    };
    assert!(style.bold && style.italic && style.underline);

    // Text Ribbon tab exposes styling, paragraph and style controls
    // and every required control fits the 1280px window.
    harness.get_by_label("Text").click();
    harness.run();
    let ribbon_labels = [
        "Styles: Normal",
        "Clear formatting",
        "B",
        "I",
        "U",
        "S",
        "x₂",
        "x²",
        "Text color",
        "Highlight",
        "Left",
        "Center",
        "Right",
        "Justify",
        "• List",
        "1. List",
        "Indent +",
        "Indent −",
        "Link…",
        "Embedded math",
    ];
    let mut rightmost = 0.0_f32;
    for label in ribbon_labels {
        let rect = harness
            .query_by_label(label)
            .unwrap_or_else(|| panic!("missing Text ribbon control: {label}"))
            .rect();
        rightmost = rightmost.max(rect.max.x);
        assert!(
            rect.max.x <= 1280.0,
            "Text control {label} clips: {}",
            rect.max.x
        );
    }
    assert!(rightmost > 0.0);
    harness.get_by_label("Styles: Normal").click();
    harness.run();
    harness.get_by_label("Heading 1").click();
    harness.run();
    let document = match rich_display(&harness, rich_id) {
        RegionDisplayKind::RichText { document, .. } => document,
        _ => panic!("rich text display"),
    };
    assert_eq!(
        document.paragraphs[0].style.style_name,
        NamedTextStyle::Heading1
    );
    let InlineNode::Run { style, .. } = &document.paragraphs[0].inlines[0] else {
        panic!("run expected");
    };
    assert!(style.bold);
    assert_eq!(style.font_size, Some(20.0));

    harness.get_by_label("1. List").click();
    harness.run();
    harness.get_by_label("Center").click();
    harness.run();
    harness.get_by_label("Indent +").click();
    harness.run();
    let document = match rich_display(&harness, rich_id) {
        RegionDisplayKind::RichText { document, .. } => document,
        _ => panic!("rich text display"),
    };
    assert_eq!(document.paragraphs[0].style.list_kind, ListKind::Numbered);
    assert_eq!(
        document.paragraphs[0].style.alignment,
        TextAlignment::Center
    );
    assert_eq!(document.paragraphs[0].style.indent_level, 1);

    harness.get_by_label("Text color").click();
    harness.run();
    harness.get_by_label("Dark Red").click();
    harness.run();
    harness.get_by_label("Highlight").click();
    harness.run();
    harness.get_by_label("Yellow").click();
    harness.run();
    let document = match rich_display(&harness, rich_id) {
        RegionDisplayKind::RichText { document, .. } => document,
        _ => panic!("rich text display"),
    };
    let InlineNode::Run { style, .. } = &document.paragraphs[0].inlines[0] else {
        panic!("run expected");
    };
    assert_eq!(style.color.as_deref(), Some("#c00000"));
    assert_eq!(style.highlight.as_deref(), Some("#ffff00"));

    // Clear formatting then undo restores the formatting transaction.
    harness.get_by_label("Clear formatting").click();
    harness.run();
    let document = match rich_display(&harness, rich_id) {
        RegionDisplayKind::RichText { document, .. } => document,
        _ => panic!("rich text display"),
    };
    assert!(document.paragraphs[0].style.is_default());
    let InlineNode::Run { style, .. } = &document.paragraphs[0].inlines[0] else {
        panic!("run expected");
    };
    assert!(style.is_default());
    harness.key_press_modifiers(bold_mods, egui::Key::Z);
    harness.run();
    let document = match rich_display(&harness, rich_id) {
        RegionDisplayKind::RichText { document, .. } => document,
        _ => panic!("rich text display"),
    };
    assert_eq!(
        document.paragraphs[0].style.style_name,
        NamedTextStyle::Heading1
    );

    // Move caret to document end and insert live embedded math via Ctrl+Shift+M.
    harness.key_press_modifiers(bold_mods, egui::Key::End);
    harness.run();
    let insert_math_mods = egui::Modifiers {
        ctrl: true,
        shift: true,
        ..egui::Modifiers::NONE
    };
    harness.key_press_modifiers(insert_math_mods, egui::Key::M);
    harness.run();
    harness.event(egui::Event::Text("x * 2".into()));
    harness.run();
    let document = match rich_display(&harness, rich_id) {
        RegionDisplayKind::RichText { document, .. } => document,
        _ => panic!("rich text display"),
    };
    let embedded = document
        .embedded_math()
        .next()
        .expect("embedded math inserted");
    assert_eq!(embedded.statement, &parse("x * 2"));
    let embedded_id = embedded.id;
    harness.key_press(egui::Key::Enter);
    harness.run();
    let display = rich_display(&harness, rich_id);
    let RegionDisplayKind::RichText {
        document, outcomes, ..
    } = &display
    else {
        panic!("rich text display");
    };
    assert_eq!(document.paragraphs.len(), 1);
    assert_eq!(
        outcomes.get(&embedded_id),
        Some(&Some(EvalOutcome::Value("20".into())))
    );
    let label = harness
        .get_by_label_contains("Text region")
        .accesskit_node()
        .label()
        .unwrap_or_default()
        .to_string();
    assert!(label.contains("= 20"), "label was {label}");

    // Arrow left before embedded box, Enter re-enters embedded math editing.
    harness.key_press(egui::Key::ArrowLeft);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.event(egui::Event::Text("x * 3".into()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    let RegionDisplayKind::RichText { outcomes, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(
        outcomes.get(&embedded_id),
        Some(&Some(EvalOutcome::Value("30".into())))
    );

    // Save materialises the live rich text document (styles, lists, math).
    let path = dir.join("rich.mcrab");
    assert!(harness.state_mut().save_to_path(&path));
    let saved = read_mcrab_path(&path).expect("saved mcrab parses");
    let region = saved.region(rich_id).expect("rich region persisted");
    let mathcrab_document::RegionKind::RichText(saved_doc) = &region.kind else {
        panic!("expected rich text persisted");
    };
    assert_eq!(saved_doc.embedded_math().count(), 1);
    assert_eq!(
        saved_doc.embedded_math().next().unwrap().statement,
        &parse("x * 3")
    );
    assert_eq!(
        saved_doc.paragraphs[0].style.style_name,
        NamedTextStyle::Heading1
    );

    // Reopen loads the rich text region with live embedded evaluation.
    let reopened = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences2.conf")),
        Some(dir.join("recovery2")),
    );
    assert!(reopened.status_error().is_none());
    let mut reopened_harness = build_harness(reopened);
    let RegionDisplayKind::RichText { outcomes, .. } = rich_display(&reopened_harness, rich_id)
    else {
        panic!("reopened rich text display");
    };
    assert_eq!(
        outcomes.get(&embedded_id),
        Some(&Some(EvalOutcome::Value("30".into())))
    );

    // Export vector PDF includes styled text, embedded math, fonts and links.
    let pdf_path = dir.join("rich.pdf");
    assert!(
        reopened_harness
            .state_mut()
            .export_pdf_to_path(&pdf_path, PageSelection::AllPages)
    );
    let bytes = fs::read(&pdf_path).expect("pdf file");
    assert!(bytes.starts_with(b"%PDF-"));
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("LiberationSans-Bold"));
    assert!(text.contains("/FontFile2"));
    assert!(
        pdf_content_streams(&bytes)
            .iter()
            .any(|stream| String::from_utf8_lossy(stream).contains("BT")),
        "exported rich text page must contain text drawing operations"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hyperlink_dialog_find_replace_panel_and_replace_all_undo() {
    let dir = temp_dir("find-replace");
    let mut worksheet = Worksheet::new("Find & Replace fixture");
    let _define_id = worksheet.add(
        Position { x: 72.0, y: 28.0 },
        mathcrab_document::RegionKind::Math(parse("alpha := 5")),
    );
    let math_id = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        mathcrab_document::RegionKind::Math(parse("alpha * 2")),
    );
    let text_id = worksheet.add(
        Position { x: 72.0, y: 130.0 },
        mathcrab_document::RegionKind::Text("alpha beta alpha".into()),
    );
    let rich_document = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle {
            alignment: TextAlignment::Left,
            list_kind: ListKind::None,
            indent_level: 0,
            style_name: NamedTextStyle::Heading1,
            left_indent_pt: 0.0,
            text_indent_pt: 0.0,
        },
        vec![
            InlineNode::run(
                "al",
                TextRunStyle {
                    bold: true,
                    ..TextRunStyle::default()
                },
            ),
            InlineNode::plain_run("pha "),
            InlineNode::hyperlink(
                "https://example.com/docs",
                vec![mathcrab_document::TextRun::new(
                    "docs",
                    TextRunStyle {
                        underline: true,
                        color: Some("#0563c1".into()),
                        ..TextRunStyle::default()
                    },
                )],
            ),
            InlineNode::plain_run(" and "),
            InlineNode::embedded_math(900, parse("alpha + 1")),
        ],
    )]);
    let rich_id = worksheet.add(
        Position { x: 72.0, y: 190.0 },
        mathcrab_document::RegionKind::RichText(rich_document.clone()),
    );
    let path = dir.join("find.mcrab");
    fs::write(&path, to_mcrab_string(&worksheet).unwrap()).unwrap();

    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none());
    let mut harness = build_harness(app);
    assert_eq!(harness.state().sheet().regions.len(), 4);

    // Rich text region renders hyperlink and embedded math live.
    let RegionDisplayKind::RichText {
        document, outcomes, ..
    } = rich_display(&harness, rich_id)
    else {
        panic!("rich text display");
    };
    assert_eq!(document, rich_document);
    assert_eq!(
        outcomes.get(&900),
        Some(&Some(EvalOutcome::Value("6".into())))
    );

    // Ctrl+F opens the Find & Replace panel focused on Find.
    let command_mods = egui::Modifiers {
        ctrl: true,
        ..egui::Modifiers::NONE
    };
    harness.key_press_modifiers(command_mods, egui::Key::F);
    harness.run();
    harness.event(egui::Event::Text("alpha".into()));
    harness.run();
    harness.get_by_label_contains("6 match(es)");

    // Enter in the Find field steps through the matches and keeps the focus.
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.get_by_label_contains("1 of 6");
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.get_by_label_contains("2 of 6");
    harness.get_by_label("Previous").click();
    harness.run();
    harness.get_by_label("Previous").click();
    harness.run();
    harness.get_by_label_contains("6 of 6");
    harness.get_by_label("Next").click();
    harness.run();
    harness.get_by_label_contains("1 of 6");
    harness.get_by_label("Next").click();
    harness.run();
    harness.get_by_label_contains("2 of 6");
    harness.get_by_label("Previous").click();
    harness.run();
    harness.get_by_label_contains("1 of 6");

    // Ctrl+H opens replace mode; type replacement into the second text field.
    harness.key_press_modifiers(command_mods, egui::Key::H);
    harness.run();
    let text_inputs = harness.get_all_by_role(egui::accesskit::Role::TextInput);
    let inputs: Vec<_> = text_inputs.collect();
    assert!(inputs.len() >= 2, "find and replace text inputs");
    inputs[1].click();
    harness.run();
    harness.event(egui::Event::Text("omega".into()));
    harness.run();

    // Replace All rewrites math, plain text, rich runs and embedded math.
    harness.get_by_label("Replace All").click();
    harness.run();
    harness.get_by_label_contains("Replaced 6 occurrence(s)");
    assert_eq!(
        harness.state().editor().region_source(math_id),
        Some("(omega*2)")
    );
    assert_eq!(
        harness.state().editor().region_text_source(text_id),
        Some("omega beta omega")
    );
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(document.paragraphs[0].plain_text(), "omega docs and ");
    assert_eq!(
        document.embedded_math().next().unwrap().statement,
        &parse("omega + 1")
    );
    // Split bold "al" run keeps its bold style on replacement.
    let InlineNode::Run { text, style } = &document.paragraphs[0].inlines[0] else {
        panic!("run expected");
    };
    assert_eq!(text, "omega");
    assert!(style.bold);

    // Undo replace-all restores all sources in one transaction.
    harness.key_press_modifiers(command_mods, egui::Key::Z);
    harness.run();
    assert_eq!(
        harness.state().editor().region_source(math_id),
        Some("(alpha*2)")
    );
    assert_eq!(
        harness.state().editor().region_text_source(text_id),
        Some("alpha beta alpha")
    );
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(document.paragraphs[0].plain_text(), "alpha docs and ");
    assert_eq!(
        document.embedded_math().next().unwrap().statement,
        &parse("alpha + 1")
    );

    // Close Find panel and exercise Ctrl+K hyperlink dialog in rich editing.
    harness.get_by_label("Close").click();
    harness.run();
    harness
        .get_by_label_contains(&format!("Text region {rich_id}:"))
        .click();
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(rich_id));
    // Select the first 5 characters ("alpha") with keyboard.
    harness.key_press_modifiers(command_mods, egui::Key::Home);
    harness.run();
    for _ in 0..5 {
        harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
        harness.run();
    }
    harness.key_press_modifiers(command_mods, egui::Key::K);
    harness.run();
    {
        let dialog_inputs: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .collect();
        assert_eq!(dialog_inputs.len(), 2, "hyperlink address and text fields");
        dialog_inputs[0].click();
    }
    harness.run();
    {
        let dialog_inputs: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .collect();
        dialog_inputs[0].type_text("https://mathcrab.example/start");
    }
    harness.run();
    // Enter in the address field submits the Hyperlink dialog.
    harness.key_press(egui::Key::Enter);
    harness.run();
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(document.paragraphs[0].plain_text(), "alpha docs and ");
    let InlineNode::Hyperlink { url, runs } = &document.paragraphs[0].inlines[0] else {
        panic!("hyperlink expected: {:?}", document.paragraphs[0].inlines);
    };
    assert_eq!(url, "https://mathcrab.example/start");
    assert_eq!(
        runs.iter().map(|run| run.text.as_str()).collect::<String>(),
        "alpha"
    );

    // Ctrl+K with the caret at the link edge edits the existing link in place
    // instead of inserting a duplicate hyperlink.
    harness.key_press_modifiers(command_mods, egui::Key::K);
    harness.run();
    {
        let dialog_inputs: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .collect();
        assert_eq!(dialog_inputs.len(), 2, "hyperlink address and text fields");
        dialog_inputs[0].click();
    }
    harness.run();
    {
        let dialog_inputs: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .collect();
        dialog_inputs[0].type_text("/cancelled");
    }
    harness.run();
    // Escape cancels the dialog and leaves the existing link untouched.
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.query_by_label("Insert link").is_none());
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    let InlineNode::Hyperlink { url, runs } = &document.paragraphs[0].inlines[0] else {
        panic!("hyperlink expected: {:?}", document.paragraphs[0].inlines);
    };
    assert_eq!(url, "https://mathcrab.example/start");
    assert_eq!(
        runs.iter().map(|run| run.text.as_str()).collect::<String>(),
        "alpha"
    );

    // Ctrl+K again edits in place; Update keeps the link.
    harness.key_press_modifiers(command_mods, egui::Key::K);
    harness.run();
    harness.get_by_label("Update").click();
    harness.run();
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(document.paragraphs[0].plain_text(), "alpha docs and ");
    let InlineNode::Hyperlink { url, runs } = &document.paragraphs[0].inlines[0] else {
        panic!("hyperlink expected: {:?}", document.paragraphs[0].inlines);
    };
    assert_eq!(url, "https://mathcrab.example/start");
    assert_eq!(
        runs.iter().map(|run| run.text.as_str()).collect::<String>(),
        "alpha"
    );

    // PDF export includes clickable link annotations.
    let pdf_path = dir.join("links.pdf");
    assert!(
        harness
            .state_mut()
            .export_pdf_to_path(&pdf_path, PageSelection::AllPages)
    );
    let bytes = fs::read(&pdf_path).expect("pdf");
    assert!(bytes.starts_with(b"%PDF-"));
    let raw = String::from_utf8_lossy(&bytes);
    assert!(raw.contains("/Subtype/Link") || raw.contains("/Subtype /Link"));
    assert!(raw.contains("/URI"));
    assert!(raw.contains("https://mathcrab.example/start"));
    assert!(raw.contains("https://example.com/docs"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn incomplete_inline_math_preserves_placeholders_on_escape_and_reopen() {
    let dir = temp_dir("inline-placeholder");
    let mut harness = build_harness(app_with_paths(&dir));
    let rich_id = harness
        .state_mut()
        .create_region(RegionTool::RichText, 0, Position { x: 72.0, y: 72.0 })
        .expect("rich text region");
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(rich_id));
    harness.event(egui::Event::Text("Value ".into()));
    harness.run();

    // Insert live inline math and leave an unfinished binary expression.
    harness.key_press_modifiers(
        egui::Modifiers {
            ctrl: true,
            shift: true,
            ..egui::Modifiers::NONE
        },
        egui::Key::M,
    );
    harness.run();
    harness.event(egui::Event::Text("1+".into()));
    harness.run();
    let editor = harness
        .state()
        .editor()
        .region_rich_text_editor(rich_id)
        .expect("live rich editor");
    let embedded_id = editor
        .active_embedded_math_id()
        .expect("inline math active");
    let source_before = editor.embedded_edit().expect("inline edit").source();
    assert!(source_before.contains('▯'), "{source_before}");

    // Escape commits the incomplete tree instead of collapsing to the stale
    // last-valid fallback.
    harness.key_press(egui::Key::Escape);
    harness.run();
    let editor = harness
        .state()
        .editor()
        .region_rich_text_editor(rich_id)
        .expect("live rich editor");
    assert!(editor.embedded_edit().is_none());
    let document = editor.document().clone();
    let embedded = document
        .embedded_math()
        .find(|item| item.id == embedded_id)
        .expect("embedded math");
    assert!(
        mathcrab_app::struct_editor::statement_has_placeholders(embedded.statement),
        "incomplete inline math lost its placeholder tree: {:?}",
        embedded.statement
    );
    assert_eq!(
        editor.incomplete_embedded_source(embedded_id),
        Some(source_before.as_str())
    );
    let RegionDisplayKind::RichText { outcomes, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert!(
        outcomes
            .get(&embedded_id)
            .is_none_or(|outcome| outcome.is_none()),
        "incomplete inline math must not show a stale result: {:?}",
        outcomes.get(&embedded_id)
    );

    // Enter at the caret after the box re-enters the exact structural tree.
    harness.key_press(egui::Key::Enter);
    harness.run();
    let editor = harness
        .state()
        .editor()
        .region_rich_text_editor(rich_id)
        .expect("live rich editor");
    let reopened = editor.embedded_edit().expect("re-entered inline math");
    assert!(reopened.editor.has_placeholders());
    assert_eq!(reopened.source(), source_before);

    // Clicking away finishes editing state-only and keeps the placeholder tree.
    click_canvas_at(&mut harness, egui::pos2(1100.0, 820.0));
    assert_eq!(harness.state().editing_region(), None);
    let editor = harness
        .state()
        .editor()
        .region_rich_text_editor(rich_id)
        .expect("live rich editor");
    assert!(editor.embedded_edit().is_none());
    let document = editor.document().clone();
    let embedded = document
        .embedded_math()
        .find(|item| item.id == embedded_id)
        .expect("embedded math after click away");
    assert!(mathcrab_app::struct_editor::statement_has_placeholders(
        embedded.statement
    ));
    assert_eq!(
        editor.incomplete_embedded_source(embedded_id),
        Some(source_before.as_str())
    );

    // Saving and reopening keeps the placeholder statement parse-clean and
    // does not surface an unknown-identifier evaluation error.
    let path = dir.join("inline-incomplete.mcrab");
    assert!(harness.state_mut().save_to_path(&path));
    assert!(harness.state().status_error().is_none());
    let reopened_app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences-reopen.conf")),
        Some(dir.join("recovery-reopen")),
    );
    assert!(reopened_app.status_error().is_none());
    let sheet = reopened_app.sheet();
    let region = sheet
        .regions
        .iter()
        .find(|region| region.id == rich_id)
        .expect("reopened rich region");
    let RegionDisplayKind::RichText {
        document, outcomes, ..
    } = &region.kind
    else {
        panic!("reopened rich text display");
    };
    let embedded = document
        .embedded_math()
        .find(|item| item.id == embedded_id)
        .expect("reopened embedded math");
    assert!(
        mathcrab_app::struct_editor::statement_has_placeholders(embedded.statement),
        "reopened inline math lost placeholders: {:?}",
        embedded.statement
    );
    assert!(
        outcomes
            .get(&embedded_id)
            .is_none_or(|outcome| outcome.is_none()),
        "reopened incomplete inline math must not error: {:?}",
        outcomes.get(&embedded_id)
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn hyperlink_dialog_enter_in_display_field_and_escape_cancel() {
    let dir = temp_dir("hyperlink-enter");
    let mut harness = build_harness(app_with_paths(&dir));
    let rich_id = harness
        .state_mut()
        .create_region(RegionTool::RichText, 0, Position { x: 72.0, y: 72.0 })
        .expect("rich text region");
    harness.run();
    harness.event(egui::Event::Text("visit site".into()));
    harness.run();
    for _ in 0..4 {
        harness.key_press_modifiers(
            egui::Modifiers {
                shift: true,
                ..egui::Modifiers::NONE
            },
            egui::Key::ArrowLeft,
        );
        harness.run();
    }
    assert_eq!(
        harness
            .state()
            .editor()
            .active_rich_text_editor()
            .expect("rich text editor")
            .selected_text(),
        "site"
    );

    let command_mods = egui::Modifiers {
        ctrl: true,
        ..egui::Modifiers::NONE
    };
    harness.key_press_modifiers(command_mods, egui::Key::K);
    harness.run();
    {
        let inputs: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .collect();
        assert_eq!(inputs.len(), 2, "hyperlink dialog inputs");
        inputs[0].click();
    }
    harness.run();
    {
        let inputs: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .collect();
        inputs[0].type_text("https://mathcrab.example/enter");
    }
    harness.run();
    // Focus the display-text field and submit with Enter.
    {
        let inputs: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .collect();
        inputs[1].click();
    }
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert!(harness.query_by_label("Insert link").is_none());

    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(document.paragraphs[0].plain_text(), "visit site");
    let link = document.paragraphs[0]
        .inlines
        .iter()
        .find_map(|inline| match inline {
            InlineNode::Hyperlink { url, runs } => Some((url.clone(), runs.clone())),
            _ => None,
        })
        .expect("hyperlink inserted via display-field Enter");
    assert_eq!(link.0, "https://mathcrab.example/enter");
    assert_eq!(
        link.1
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>(),
        "site"
    );

    // Escape cancels an in-progress edit without changing the link.
    harness.key_press_modifiers(command_mods, egui::Key::K);
    harness.run();
    {
        let inputs: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .collect();
        assert_eq!(inputs.len(), 2, "edit hyperlink dialog inputs");
        inputs[0].click();
    }
    harness.run();
    {
        let inputs: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .collect();
        inputs[0].type_text("/cancelled");
    }
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.query_by_label("Insert link").is_none());
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    let url = document.paragraphs[0]
        .inlines
        .iter()
        .find_map(|inline| match inline {
            InlineNode::Hyperlink { url, .. } => Some(url.as_str()),
            _ => None,
        });
    assert_eq!(url, Some("https://mathcrab.example/enter"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn color_swatch_grids_work_in_dark_and_light_themes() {
    for theme in [ThemePreference::Dark, ThemePreference::Light] {
        let dir = temp_dir(&format!("swatches-{}", theme));
        save_preferences(
            &dir.join("preferences.conf"),
            &Preferences {
                theme,
                ..Preferences::default()
            },
        )
        .unwrap();
        let mut harness = build_harness(app_with_paths(&dir));
        let expected_theme = match theme {
            ThemePreference::Dark => egui::Theme::Dark,
            ThemePreference::Light => egui::Theme::Light,
            ThemePreference::System => unreachable!(),
        };
        assert_eq!(harness.ctx.theme(), expected_theme);
        let rich_id = harness
            .state_mut()
            .create_region(RegionTool::RichText, 0, Position { x: 72.0, y: 72.0 })
            .expect("rich text region");
        harness.run();
        harness.event(egui::Event::Text("Theme swatch".into()));
        harness.run();
        harness.key_press_modifiers(
            egui::Modifiers {
                ctrl: true,
                ..egui::Modifiers::NONE
            },
            egui::Key::A,
        );
        harness.run();
        harness.get_by_label("Text").click();
        harness.run();

        harness.get_by_label("Text color").click();
        harness.run();
        assert!(harness.query_by_label("Automatic").is_some());
        let color_name = match theme {
            ThemePreference::Dark => "White",
            ThemePreference::Light => "Dark Red",
            ThemePreference::System => unreachable!(),
        };
        harness.get_by_label(color_name).click();
        harness.run();
        let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
            panic!("rich text display");
        };
        let InlineNode::Run { style, .. } = &document.paragraphs[0].inlines[0] else {
            panic!("run expected");
        };
        assert!(
            style.color.is_some(),
            "color was not applied in {theme}: style={style:?} status={:?} doc={document:?}",
            harness.state().status_error()
        );

        harness.get_by_label("Background").click();
        harness.run();
        harness.get_by_label("Light Blue").click();
        harness.run();
        let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
            panic!("rich text display");
        };
        assert_eq!(document.background.as_deref(), Some("#d9e8f6"));

        harness.get_by_label("Highlight").click();
        harness.run();
        assert!(harness.query_by_label("No highlight").is_some());
        harness.get_by_label("Yellow").click();
        harness.run();
        let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
            panic!("rich text display");
        };
        let InlineNode::Run { style, .. } = &document.paragraphs[0].inlines[0] else {
            panic!("run expected");
        };
        assert_eq!(style.highlight.as_deref(), Some("#ffff00"));

        harness.get_by_label("Highlight").click();
        harness.run();
        harness.get_by_label("No highlight").click();
        harness.run();
        let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
            panic!("rich text display");
        };
        let InlineNode::Run { style, .. } = &document.paragraphs[0].inlines[0] else {
            panic!("run expected");
        };
        assert!(style.highlight.is_none());
        let _ = fs::remove_dir_all(dir);
    }
}

#[test]
fn double_click_caret_word_selection_and_undo_cleanliness() {
    let dir = temp_dir("double-click");
    let mut worksheet = Worksheet::new("Double Click");
    let rich_id = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        mathcrab_document::RegionKind::RichText(RichTextDocument::from_plain_text("alpha beta")),
    );
    let text_id = worksheet.add(
        Position { x: 72.0, y: 130.0 },
        mathcrab_document::RegionKind::Text("gamma delta".into()),
    );
    let path = dir.join("double.mcrab");
    fs::write(&path, to_mcrab_string(&worksheet).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    assert!(app.status_error().is_none());
    let mut harness = build_harness(app);
    assert_eq!(harness.state().editing_region(), None);
    assert!(!harness.state().can_undo());

    // Double-clicking a non-editing rich text region enters editing and puts
    // the caret at the clicked character, not at the region start.
    click_rich_text_point(&mut harness, rich_id, 8.0, true);
    assert_eq!(harness.state().editing_region(), Some(rich_id));
    let selection = harness
        .state()
        .editor()
        .active_rich_text_editor()
        .expect("rich text editor")
        .selection();
    assert!(selection.focus.offset > 0, "{selection:?}");
    assert!(
        !harness.state().can_undo(),
        "entering edit must not push undo"
    );

    // Double-clicking inside the already-editing region selects the word.
    click_rich_text_point(&mut harness, rich_id, 8.0, true);
    let selected = harness
        .state()
        .editor()
        .active_rich_text_editor()
        .expect("rich text editor")
        .selected_text();
    assert_eq!(selected, "alpha");
    assert!(
        !harness.state().can_undo(),
        "word selection must not push undo"
    );

    // Typing replaces the selected word as one undo transaction; undo
    // restores the original text and leaves no transient history entries.
    harness.event(egui::Event::Text("Z".into()));
    harness.run();
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(document.paragraphs[0].plain_text(), "Z beta");
    assert!(harness.state().can_undo());
    let undo_mods = egui::Modifiers {
        ctrl: true,
        ..egui::Modifiers::NONE
    };
    harness.key_press_modifiers(undo_mods, egui::Key::Z);
    harness.run();
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(document.paragraphs[0].plain_text(), "alpha beta");
    assert!(!harness.state().can_undo());

    // Plain text regions use the same double-click caret and word selection.
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    click_rich_text_point(&mut harness, text_id, 8.0, true);
    assert_eq!(harness.state().editing_region(), Some(text_id));
    let caret = harness
        .state()
        .editor()
        .active_selection()
        .expect("text selection");
    assert!(caret.focus > 0, "{caret:?}");
    assert!(
        !harness.state().can_undo(),
        "entering text edit must not push undo"
    );
    click_rich_text_point(&mut harness, text_id, 8.0, true);
    assert_eq!(
        harness.state().editor().active_source(),
        Some("gamma delta")
    );
    let selection = harness
        .state()
        .editor()
        .active_selection()
        .expect("word selection");
    assert!(!selection.is_empty(), "{selection:?}");
    assert_eq!(&"gamma delta"[selection.start()..selection.end()], "gamma");
    assert!(
        !harness.state().can_undo(),
        "word selection must not push undo"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn rich_text_layout_uses_proportional_metrics_without_caret_drift() {
    // Pure regression guard exercised through the public layout API.
    use mathcrab_app::rich_text_editor::{
        RichTextLayoutOptions, RichTextMeasurer, RichTextPosition, RichTextSegmentKind, RunFont,
        layout_rich_text,
    };
    struct WidthMeasurer;
    impl RichTextMeasurer for WidthMeasurer {
        fn measure_text(&self, text: &str, font: &RunFont<'_>) -> f32 {
            let weight = if font.bold { 1.1 } else { 1.0 };
            let em: f32 = text
                .chars()
                .map(|ch| match ch {
                    'i' | 'l' | ' ' | '.' | ',' | ':' | '1' => 0.25,
                    'm' | 'w' | 'M' | 'W' => 0.95,
                    _ => 0.55,
                })
                .sum();
            em * font.size_pt * weight
        }
    }
    let document = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![
            InlineNode::plain_run("Wi"),
            InlineNode::run(
                "Mm",
                TextRunStyle {
                    bold: true,
                    font_size: Some(18.0),
                    ..TextRunStyle::default()
                },
            ),
            InlineNode::run(
                "il",
                TextRunStyle {
                    italic: true,
                    ..TextRunStyle::default()
                },
            ),
            InlineNode::run(
                "2",
                TextRunStyle {
                    script: TextScript::Superscript,
                    ..TextRunStyle::default()
                },
            ),
            InlineNode::run(
                "i",
                TextRunStyle {
                    script: TextScript::Subscript,
                    ..TextRunStyle::default()
                },
            ),
        ],
    )]);
    let measurer = WidthMeasurer;
    let layout = layout_rich_text(
        &document,
        1000.0,
        12.0,
        &measurer,
        &RichTextLayoutOptions::default(),
    );
    let line = &layout.lines[0];
    assert_eq!(line.segments.len(), 5);
    assert!(matches!(
        line.segments[4].kind,
        RichTextSegmentKind::Text { .. }
    ));
    assert!(line.segments[3].baseline < line.baseline);
    assert!(line.segments[4].baseline > line.baseline);
    // Caret at the end of the mixed run equals the exact measured sum.
    let expected = measurer.measure_text(
        "Wi",
        &RunFont {
            family: None,
            size_pt: 12.0,
            bold: false,
            italic: false,
        },
    ) + measurer.measure_text(
        "Mm",
        &RunFont {
            family: None,
            size_pt: 18.0,
            bold: true,
            italic: false,
        },
    ) + measurer.measure_text(
        "il",
        &RunFont {
            family: None,
            size_pt: 12.0,
            bold: false,
            italic: true,
        },
    ) + measurer.measure_text(
        "2",
        &RunFont {
            family: None,
            size_pt: 12.0 * 0.66,
            bold: false,
            italic: false,
        },
    ) + measurer.measure_text(
        "i",
        &RunFont {
            family: None,
            size_pt: 12.0 * 0.66,
            bold: false,
            italic: false,
        },
    );
    let caret = layout.caret_rect(
        &document,
        RichTextPosition::new(0, document.paragraphs[0].plain_text().len()),
        12.0,
    );
    assert!((caret.x - (line.text_x + expected)).abs() < 1e-3);
}

#[test]
fn combined_presentation_pdf_exports_headers_plots_and_rich_text() {
    let mut worksheet = Worksheet::new("Combined PDF");
    worksheet.header_footer = HeaderFooterSet {
        header: vec![HeaderFooterItem::text("WP39 Header")],
        footer: vec![HeaderFooterItem::text("WP39 Footer")],
        ..HeaderFooterSet::default()
    };
    worksheet.add(
        Position { x: 72.0, y: 60.0 },
        mathcrab_document::RegionKind::Plot(PlotRegion::xy()),
    );
    let rich = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle {
            alignment: TextAlignment::Left,
            list_kind: ListKind::Bullet,
            indent_level: 0,
            style_name: NamedTextStyle::Heading1,
            left_indent_pt: 0.0,
            text_indent_pt: 0.0,
        },
        vec![
            InlineNode::run(
                "Bold heading",
                TextRunStyle {
                    bold: true,
                    font_size: Some(18.0),
                    ..TextRunStyle::default()
                },
            ),
            InlineNode::plain_run(" with "),
            InlineNode::hyperlink(
                "https://example.com/combined",
                vec![mathcrab_document::TextRun::new(
                    "link",
                    TextRunStyle {
                        underline: true,
                        color: Some("#0563c1".into()),
                        ..TextRunStyle::default()
                    },
                )],
            ),
            InlineNode::plain_run(" and "),
            InlineNode::embedded_math(7, parse("2 + 3")),
        ],
    )]);
    worksheet.add(
        Position { x: 72.0, y: 360.0 },
        mathcrab_document::RegionKind::RichText(rich),
    );
    let bytes = export_worksheet_pdf(&worksheet, PageSelection::AllPages).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    let raw = String::from_utf8_lossy(&bytes);
    assert!(raw.contains("/URI"));
    assert!(raw.contains("https://example.com/combined"));
    let streams = pdf_content_streams(&bytes);
    assert!(
        streams
            .iter()
            .any(|stream| String::from_utf8_lossy(stream).contains("BT")),
        "combined PDF must contain text drawing operations"
    );
    assert!(
        streams
            .iter()
            .any(|stream| String::from_utf8_lossy(stream).contains("m")
                && String::from_utf8_lossy(stream).contains("l")),
        "combined PDF must contain vector path operations for plots and rules"
    );
    let mut without_header = worksheet.clone();
    without_header.header_footer = HeaderFooterSet::default();
    let plain = export_worksheet_pdf(&without_header, PageSelection::AllPages).unwrap();
    assert_ne!(bytes, plain, "headers/footers must affect the exported PDF");
}

#[test]
fn replace_without_navigation_replaces_first_match_and_undoes() {
    let dir = temp_dir("replace-first");
    let mut worksheet = Worksheet::new("Replace first");
    let text_id = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        mathcrab_document::RegionKind::Text("foo foo".into()),
    );
    let path = dir.join("replace.mcrab");
    fs::write(&path, to_mcrab_string(&worksheet).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);
    let command_mods = egui::Modifiers {
        ctrl: true,
        ..egui::Modifiers::NONE
    };
    harness.key_press_modifiers(command_mods, egui::Key::F);
    harness.run();
    harness.event(egui::Event::Text("foo".into()));
    harness.run();
    let inputs: Vec<_> = harness
        .get_all_by_role(egui::accesskit::Role::TextInput)
        .collect();
    assert!(inputs.len() >= 2);
    inputs[1].click();
    harness.run();
    harness.event(egui::Event::Text("bar".into()));
    harness.run();
    // No Next/Previous was clicked: current is None, Replace picks the first match.
    harness.get_by_label("Replace").click();
    harness.run();
    assert_eq!(
        harness.state().editor().region_text_source(text_id),
        Some("bar foo")
    );
    harness.key_press_modifiers(command_mods, egui::Key::Z);
    harness.run();
    assert_eq!(
        harness.state().editor().region_text_source(text_id),
        Some("foo foo")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn duplicate_rich_text_remaps_embedded_math_ids() {
    let dir = temp_dir("duplicate-rich");
    let mut worksheet = Worksheet::new("Duplicate rich text");
    let document = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![
            InlineNode::plain_run("value "),
            InlineNode::embedded_math(5, parse("2 + 3")),
        ],
    )]);
    let rich_id = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        mathcrab_document::RegionKind::RichText(document),
    );
    let path = dir.join("duplicate.mcrab");
    fs::write(&path, to_mcrab_string(&worksheet).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);
    harness.state_mut().select_region(rich_id);
    let new_id = harness
        .state_mut()
        .duplicate_selected_region()
        .expect("duplicated region");
    harness.run();
    let original = harness
        .state()
        .editor()
        .region_rich_text_document(rich_id)
        .expect("original live rich document");
    let copy = harness
        .state()
        .editor()
        .region_rich_text_document(new_id)
        .expect("duplicate live rich document");
    let original_embedded = original.embedded_math().next().unwrap().id;
    let copy_embedded = copy.embedded_math().next().unwrap().id;
    assert_ne!(original_embedded, copy_embedded);
    assert_eq!(original.embedded_math().count(), 1);
    assert_eq!(copy.embedded_math().count(), 1);
    // Both regions evaluate their own embedded math live.
    for (region_id, embedded_id) in [(rich_id, original_embedded), (new_id, copy_embedded)] {
        let RegionDisplayKind::RichText {
            document, outcomes, ..
        } = rich_display(&harness, region_id)
        else {
            panic!("rich text display");
        };
        assert!(document.embedded_math().any(|item| item.id == embedded_id));
        assert_eq!(
            outcomes.get(&embedded_id),
            Some(&Some(EvalOutcome::Value("5".into())))
        );
    }
    // Adding another region after duplicate must allocate an id that does not
    // collide with either region's inline embedded math id on save.
    let extra = harness
        .state_mut()
        .create_region(RegionTool::Math, 0, Position { x: 72.0, y: 200.0 })
        .expect("extra region");
    assert_ne!(extra, original_embedded);
    assert_ne!(extra, copy_embedded);
    assert!(harness.state_mut().save_to_path(dir.join("saved.mcrab")));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rich_text_typing_undo_and_redo_round_trip() {
    let dir = temp_dir("typing-undo");
    let app = app_with_paths(&dir);
    let mut harness = build_harness(app);
    let rich_id = harness
        .state_mut()
        .create_region(RegionTool::RichText, 0, Position { x: 72.0, y: 72.0 })
        .expect("rich text region");
    harness.run();
    harness.event(egui::Event::Text("abc".into()));
    harness.run();
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(document.plain_text(), "abc");
    let command_mods = egui::Modifiers {
        ctrl: true,
        ..egui::Modifiers::NONE
    };
    harness.key_press_modifiers(command_mods, egui::Key::Z);
    harness.run();
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(document.plain_text(), "");
    harness.key_press_modifiers(command_mods, egui::Key::Y);
    harness.run();
    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, rich_id) else {
        panic!("rich text display");
    };
    assert_eq!(document.plain_text(), "abc");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ribbon_tabs_keep_their_order_and_fit_1280px() {
    let dir = temp_dir("ribbon-tabs-order");
    let app = app_with_paths(&dir);
    let harness = build_harness(app);

    let order = ["Insert", "Math", "Text", "Results", "Calculate", "Page"];
    let mut previous_right = 0.0_f32;
    for label in order {
        let rect = harness.get_by_label(label).rect();
        assert!(
            rect.min.x >= previous_right - 2.0,
            "tab {label} overlaps previous tab: min={} previous_right={previous_right}",
            rect.min.x
        );
        assert!(rect.max.x <= 1280.0, "tab {label} clips: {}", rect.max.x);
        previous_right = rect.max.x;
    }

    // Undo/Redo sit to the left of the tabs and remain fully inside 1280px.
    let undo = harness.get_by_label("Undo").rect();
    let redo = harness.get_by_label("Redo").rect();
    let first_tab = harness.get_by_label("Insert").rect();
    assert!(undo.min.x >= 0.0 && undo.max.x <= first_tab.min.x);
    assert!(redo.min.x >= undo.max.x - 1.0 && redo.max.x <= first_tab.min.x);

    // Right-aligned F5 Calculate and F1 Shortcuts must not overlap the tabs.
    let f5 = harness.get_by_label("F5 Calculate").rect();
    let shortcuts = harness.get_by_label_contains("Shortcuts").rect();
    assert!(
        previous_right <= f5.min.x,
        "ribbon tabs overlap F5 Calculate: tabs end {previous_right}, F5 starts {}",
        f5.min.x
    );
    assert!(
        f5.max.x <= shortcuts.min.x,
        "F5 Calculate overlaps Shortcuts: F5 ends {}, Shortcuts start {}",
        f5.max.x,
        shortcuts.min.x
    );
    assert!(
        shortcuts.max.x <= 1280.0,
        "Shortcuts clips outside 1280px: {}",
        shortcuts.max.x
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn font_picker_lists_real_fonts_searches_and_restyles_the_selection() {
    let dir = temp_dir("font-picker");
    let mut harness = build_harness(app_with_paths(&dir));
    harness.get_by_label("Text box").click();
    harness.run();
    click_canvas_at(&mut harness, egui::pos2(360.0, 480.0));
    let id = harness
        .state()
        .editing_region()
        .expect("editing a text box");
    harness.event(egui::Event::Text("Hello".into()));
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.get_by_label("Text").click();
    harness.run();

    let picker = |harness: &Harness<'static, MathcrabApp>| {
        harness
            .get_all_by_role(egui::accesskit::Role::ComboBox)
            .find(|node| node.value().as_deref() == Some("Liberation Sans"))
            .expect("font picker")
            .rect()
            .center()
    };
    let pos = picker(&harness);
    click_canvas_at(&mut harness, pos);
    // Typing goes to the search field, not to the worksheet behind it.
    harness.event(egui::Event::Text("liberation ser".into()));
    harness.run();
    assert!(harness.query_by_label("Liberation Sans").is_none());
    harness.get_by_label("Liberation Serif").click();
    harness.run();

    let RegionDisplayKind::RichText { document, .. } = rich_display(&harness, id) else {
        panic!("rich text display");
    };
    let InlineNode::Run { text, style } = &document.paragraphs[0].inlines[0] else {
        panic!("run expected");
    };
    assert_eq!(text, "Hello");
    assert_eq!(style.font_family.as_deref(), Some("Liberation Serif"));
    assert!(
        harness.query_by_label("Search fonts").is_none(),
        "list closes"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_font_that_is_not_installed_keeps_its_name() {
    let missing = "Mathcrab Missing Font";
    let mut worksheet = Worksheet::new("Missing font");
    let mut document = RichTextDocument::from_plain_text("still readable");
    let InlineNode::Run { style, .. } = &mut document.paragraphs[0].inlines[0] else {
        panic!("run expected");
    };
    style.font_family = Some(missing.to_string());
    worksheet.add(
        Position { x: 72.0, y: 72.0 },
        mathcrab_document::RegionKind::RichText(document),
    );
    let dir = temp_dir("missing-font");
    let path = dir.join("missing.mcrab");
    fs::write(&path, to_mcrab_string(&worksheet).unwrap()).unwrap();

    let harness = build_harness(MathcrabApp::with_paths(
        StartupOptions {
            open: Some(path.clone()),
        },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    ));
    assert!(harness.state().status_error().is_none());
    let saved = to_mcrab_string(&harness.state().document().worksheet).unwrap();
    assert!(saved.contains(missing));
    let pdf = export_worksheet_pdf(&worksheet, PageSelection::AllPages).unwrap();
    assert!(String::from_utf8_lossy(&pdf).contains("LiberationSans"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn find_scrolls_to_a_match_outside_the_view() {
    let dir = temp_dir("find-scroll");
    let mut worksheet = Worksheet::new("scroll");
    for (y, text) in [(80.0, "needle one"), (720.0, "needle two")] {
        worksheet.add(
            Position { x: 72.0, y },
            mathcrab_document::RegionKind::Text(text.into()),
        );
    }
    let path = dir.join("scroll.mcrab");
    fs::write(&path, to_mcrab_string(&worksheet).unwrap()).unwrap();
    let app = MathcrabApp::with_paths(
        StartupOptions { open: Some(path) },
        Some(dir.join("preferences.conf")),
        Some(dir.join("recovery")),
    );
    let mut harness = build_harness(app);
    let start = harness.state().view_model().view.pan();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    harness.run();
    harness.event(egui::Event::Text("needle".into()));
    harness.run();

    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.get_by_label_contains("1 of 2");
    assert_eq!(harness.state().view_model().view.pan(), start);

    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.get_by_label_contains("2 of 2");
    let view = &harness.state().view_model().view;
    let match_y = view.pan().y + 720.0 * view.zoom();
    assert!((0.0..400.0).contains(&match_y), "match at {match_y}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn leaving_text_and_rich_text_edit_collapses_selection_before_apostrophe() {
    let dir = temp_dir("selection-apostrophe");
    let mut harness = build_harness(app_with_paths(&dir));

    // Plain text region: Ctrl+A -> Escape -> reopen -> apostrophe must append.
    let text_id = harness
        .state_mut()
        .create_region(RegionTool::Text, 0, Position { x: 72.0, y: 72.0 })
        .expect("text region");
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(text_id));
    harness.event(egui::Event::Text("owned paragraph".into()));
    harness.run();
    assert_eq!(
        harness.state().editor().active_source(),
        Some("owned paragraph")
    );
    harness.key_press(egui::Key::Escape);
    harness.run();

    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(text_id));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    assert_eq!(
        harness.state().editor().region_selection(text_id),
        Some(mathcrab_app::editor::Selection::range(
            0,
            "owned paragraph".len()
        ))
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().editing_region(), None);
    let collapsed = harness
        .state()
        .editor()
        .region_selection(text_id)
        .expect("text selection");
    assert!(collapsed.is_empty(), "{collapsed:?}");
    assert_eq!(collapsed.caret_offset(), "owned paragraph".len());

    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(text_id));
    harness.event(egui::Event::Text("'".into()));
    harness.run();
    assert_eq!(
        harness.state().editor().active_source(),
        Some("owned paragraph'")
    );
    harness.event(egui::Event::Text("'".into()));
    harness.run();
    assert_eq!(
        harness.state().editor().active_source(),
        Some("owned paragraph''")
    );
    harness.key_press(egui::Key::Escape);
    harness.run();

    // Rich text region: the same lifecycle must not keep a hidden select-all.
    let rich_id = harness
        .state_mut()
        .create_region(RegionTool::RichText, 0, Position { x: 72.0, y: 160.0 })
        .expect("rich text region");
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(rich_id));
    harness.event(egui::Event::Text("alpha beta".into()));
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();

    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(rich_id));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    assert!(
        !harness
            .state()
            .editor()
            .region_rich_text_editor(rich_id)
            .expect("rich editor")
            .selection()
            .is_empty()
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    let collapsed = harness
        .state()
        .editor()
        .region_rich_text_editor(rich_id)
        .expect("rich editor")
        .selection();
    assert!(collapsed.is_empty(), "{collapsed:?}");
    assert_eq!(collapsed.focus.offset, "alpha beta".len());

    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state().editing_region(), Some(rich_id));
    harness.event(egui::Event::Text("'".into()));
    harness.run();
    harness.event(egui::Event::Text("s".into()));
    harness.run();
    let editor = harness
        .state()
        .editor()
        .region_rich_text_editor(rich_id)
        .expect("rich editor");
    assert_eq!(editor.plain_text(), "alpha beta's");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn pdf_pages_have_the_paper_color() {
    let page = |background| {
        let mut worksheet = Worksheet::new("Paper");
        worksheet.page_presentation.background = background;
        let bytes = mathcrab_app::export::export_worksheet_pdf(
            &worksheet,
            mathcrab_app::export::PageSelection::AllPages,
        )
        .unwrap();
        let streams = pdf_content_streams(&bytes);
        let texts = streams.iter().map(|text| String::from_utf8_lossy(text));
        texts.collect::<String>()
    };
    let paper = "0.99215686 0.972549 0.9254902 rg 0 0 m 612 0 l";
    assert!(page(Some([0xfd, 0xf8, 0xec])).contains(paper));
    // Black print is not readable on a dark page, which stays blank paper.
    assert_eq!(page(Some([0x20; 3])), page(None));
}
