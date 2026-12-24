//! Named text styles of a worksheet and the text that uses them.

use std::io::{Cursor, Write};

use mathcrab_document::mcdx::read_mcdx_bytes;
use mathcrab_document::{
    Area, InlineNode, NamedTextStyle, Paragraph, ParagraphStyle, Position, RegionKind,
    RichTextDocument, TextAlignment, TextRunStyle, TextStyle, Worksheet, from_mcrab_str,
    to_mcrab_string,
};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn run(size: Option<f32>, bold: bool, color: Option<&str>) -> TextRunStyle {
    TextRunStyle {
        font_size: size,
        bold,
        color: color.map(str::to_owned),
        ..TextRunStyle::default()
    }
}

fn paragraph(style_name: NamedTextStyle, runs: &[TextRunStyle]) -> Paragraph {
    let style = ParagraphStyle {
        style_name,
        ..ParagraphStyle::default()
    };
    let inlines = runs.iter().map(|run| InlineNode::run("word ", run.clone()));
    Paragraph::new(style, inlines.collect())
}

fn text(paragraphs: Vec<Paragraph>) -> RegionKind {
    RegionKind::RichText(RichTextDocument::new(paragraphs))
}

fn looks(kind: &RegionKind) -> Vec<(NamedTextStyle, Vec<TextRunStyle>)> {
    let RegionKind::RichText(document) = kind else {
        panic!("text");
    };
    let runs = |paragraph: &Paragraph| {
        let run = |inline: &InlineNode| match inline {
            InlineNode::Run { style, .. } => style.clone(),
            other => panic!("{other:?}"),
        };
        paragraph.inlines.iter().map(run).collect()
    };
    (document.paragraphs.iter())
        .map(|paragraph| (paragraph.style.style_name, runs(paragraph)))
        .collect()
}

fn note(ws: &Worksheet) -> TextStyle {
    let mut style = TextStyle::built_in(NamedTextStyle::Normal);
    style.id = ws.text_styles.new_id("Note");
    style.name = "Note".into();
    style.format = run(Some(10.0), false, Some("#0070c0"));
    style
}

const HEADING: NamedTextStyle = NamedTextStyle::Heading1;

#[test]
fn changing_a_style_updates_its_text_and_keeps_words_formatted_by_hand() {
    let mut ws = Worksheet::new("Styles");
    let at = Position { x: 0.0, y: 0.0 };
    let old = TextStyle::built_in(HEADING).format;
    let red = TextRunStyle {
        color: Some("#ff0000".into()),
        ..old.clone()
    };
    // The third run leaves its look to the style, as older files do.
    let plain = TextRunStyle::default();
    let own = ws.add(
        at,
        text(vec![
            paragraph(HEADING, &[old.clone(), red, plain]),
            paragraph(NamedTextStyle::Normal, std::slice::from_ref(&old)),
        ]),
    );
    let mut style = ws.text_styles.get(HEADING);
    style.format = run(Some(30.0), false, Some("#0070c0"));
    ws.set_text_style(style.clone());
    let new = style.format.clone();
    let kept = run(Some(30.0), false, Some("#ff0000"));
    assert_eq!(
        looks(&ws.region(own).unwrap().kind),
        [
            (HEADING, vec![new.clone(), kept, new.clone()]),
            (NamedTextStyle::Normal, vec![old.clone()]),
        ]
    );
    assert!(ws.text_styles.is_changed(HEADING));
    ws.remove_text_style(HEADING);
    assert_eq!(looks(&ws.region(own).unwrap().kind)[0].1[0], old);
    assert!(ws.text_styles.own().is_empty());
}

#[test]
fn text_inside_an_area_follows_and_a_deleted_style_becomes_normal() {
    let mut ws = Worksheet::new("Area");
    let style = note(&ws);
    ws.set_text_style(style.clone());
    let child = mathcrab_document::Region {
        kind: text(vec![paragraph(
            style.id,
            std::slice::from_ref(&style.format),
        )]),
        ..region_like(&mut ws)
    };
    let area = ws.add(
        Position { x: 0.0, y: 90.0 },
        RegionKind::Area(Area {
            children: vec![child],
            collapsed: false,
            show_border: true,
            height: 60.0,
            locked: false,
            protection_hash: None,
        }),
    );
    assert_eq!(ws.text_style_uses(style.id), 1);
    ws.remove_text_style(style.id);
    assert_eq!(ws.text_style_uses(style.id), 0);
    assert!(!ws.text_styles.contains(style.id));
    let RegionKind::Area(area) = &ws.region(area).unwrap().kind else {
        panic!("area");
    };
    let normal = (NamedTextStyle::Normal, vec![TextRunStyle::default()]);
    assert_eq!(looks(&area.children[0].kind), [normal]);
}

/// A region with an id of its own, to be put into an area.
fn region_like(ws: &mut Worksheet) -> mathcrab_document::Region {
    let id = ws.add(Position { x: 0.0, y: 0.0 }, RegionKind::Text(String::new()));
    ws.remove_region(id).unwrap()
}

#[test]
fn changing_normal_changes_new_text_too() {
    let mut ws = Worksheet::new("Normal");
    ws.text_defaults.style.color = Some("#ff0000".into());
    let mut normal = ws.text_styles.get(NamedTextStyle::Normal);
    normal.format.font_size = Some(14.0);
    normal.format.color = Some("#0070c0".into());
    ws.set_text_style(normal);
    let style = &ws.text_defaults.style;
    assert_eq!(style.font_size, Some(14.0));
    assert_eq!(style.color.as_deref(), Some("#ff0000"));
}

#[test]
fn styles_are_saved_with_the_worksheet() {
    let mut ws = Worksheet::new("Saved");
    assert!(!to_mcrab_string(&ws).unwrap().contains("text_styles"));
    let mut style = note(&ws);
    style.alignment = TextAlignment::Right;
    style.indent_level = 2;
    ws.set_text_style(style.clone());
    let mut title = ws.text_styles.get(NamedTextStyle::Title);
    title.format.italic = true;
    ws.set_text_style(title);
    let kind = text(vec![paragraph(style.id, &[style.format])]);
    ws.add(Position { x: 0.0, y: 0.0 }, kind);
    let saved = to_mcrab_string(&ws).unwrap();
    let again = from_mcrab_str(&saved).unwrap();
    assert_eq!(again, ws);
    assert_eq!(to_mcrab_string(&again).unwrap(), saved);
    // Two styles must not share a name.
    let twice = saved.replace("\"name\": \"Title\"", "\"name\": \"note\"");
    assert!(from_mcrab_str(&twice).is_err());
}

#[test]
fn names_are_unique_and_give_the_same_id_everywhere() {
    let mut ws = Worksheet::new("Names");
    let style = note(&ws);
    assert_eq!(style.id, NamedTextStyle::from_name(" note "));
    ws.set_text_style(style.clone());
    assert!(ws.text_styles.is_name_taken("NOTE", None));
    assert!(!ws.text_styles.is_name_taken("Note", Some(style.id)));
    assert!(ws.text_styles.is_name_taken("heading 1", None));
    assert_eq!(ws.text_styles.free_name("Note"), "Note 2");
    assert_ne!(ws.text_styles.new_id("Note"), style.id);
    let names: Vec<String> = ws.text_styles.all().into_iter().map(|s| s.name).collect();
    let expected = [
        "Normal",
        "Title",
        "Subtitle",
        "Heading 1",
        "Heading 2",
        "Heading 3",
        "Note",
    ];
    assert_eq!(names, expected);
}

#[test]
fn applying_a_style_replaces_the_look_of_the_whole_paragraph_only() {
    let styles = Worksheet::new("Apply").text_styles;
    let normal = styles.get(NamedTextStyle::Normal);
    let heading = styles.get(HEADING);
    let red = run(None, false, Some("#ff0000"));
    let mut whole = paragraph(NamedTextStyle::Normal, std::slice::from_ref(&red));
    heading.apply(&mut whole, &normal);
    let mut word = paragraph(NamedTextStyle::Normal, &[TextRunStyle::default(), red]);
    heading.apply(&mut word, &normal);
    let looks = looks(&text(vec![whole, word]));
    let red_heading = run(Some(20.0), true, Some("#ff0000"));
    assert_eq!(looks[0], (HEADING, vec![heading.format.clone()]));
    assert_eq!(looks[1].1, [heading.format, red_heading]);
}

#[test]
fn prime_files_bring_their_styles_along() {
    let presentation =
        br##"<presentation xmlns="http://schemas.ptc.com/mathcad/settings/presentation10">
  <textRendering><textStyles>
    <textStyle name="areaLayoutStyle" font-family="Arial" font-size="11"/>
    <textStyle name="Normal" font-family="Arial" font-size="11"/>
    <textStyle name="Heading 1" based-on-key="Normal" font-size="16" font-weight="Bold" foreground="#FF7030A0"/>
    <textStyle name="Remark" based-on-key="Heading 1" font-weight="Normal" font-style="Italic" text-align="Center"/>
    <textStyle name="Loop" based-on-key="Loop" font-size="9"/>
  </textStyles></textRendering>
</presentation>"##;
    let regions = br##"<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"><regions>
  <region region-id="1" top="10" left="10"><text>
    <FlowDocument><Paragraph Tag="Remark"><Run>Seen</Run></Paragraph></FlowDocument>
  </text></region>
</regions></worksheet>"##;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let parts: [(&str, &[u8]); 3] = [
        ("[Content_Types].xml", b"<Types/>"),
        ("mathcad/worksheet.xml", regions),
        ("mathcad/settings/presentation.xml", presentation),
    ];
    for (name, data) in parts {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    let file = zip.finish().unwrap().into_inner();
    let ws = read_mcdx_bytes(&file).unwrap();

    let heading = ws.text_styles.get(HEADING);
    assert_eq!(heading.format.font_family.as_deref(), Some("Arial"));
    assert_eq!(heading.format.font_size, Some(16.0));
    assert!(heading.format.bold);
    // What a style leaves open comes from the style it is based on.
    let remark = ws.text_styles.get(NamedTextStyle::from_name("Remark"));
    assert_eq!(remark.name, "Remark");
    assert_eq!(remark.format.font_size, Some(16.0));
    assert_eq!(remark.format.color, heading.format.color);
    assert!(remark.format.italic && !remark.format.bold);
    assert_eq!(remark.alignment, TextAlignment::Center);
    let own = NamedTextStyle::from_name("Loop");
    assert_eq!(ws.text_styles.get(own).format.font_size, Some(9.0));
    let saved = to_mcrab_string(&ws).unwrap();
    assert_eq!(from_mcrab_str(&saved).unwrap(), ws);
}
