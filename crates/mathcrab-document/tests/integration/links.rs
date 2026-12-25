//! Tags of blocks and the links that lead to them.

use mathcrab_document::export::{worksheet_to_html, worksheet_to_rtf};
use mathcrab_document::{
    Area, InlineNode, LinkTarget, Paragraph, Position, RegionKind, RichTextDocument, TagError,
    TextRun, Worksheet, from_mcrab_str, to_mcrab_string,
};

fn at(y: f32) -> Position {
    Position { x: 72.0, y }
}

fn link(url: &str) -> RegionKind {
    let inline = InlineNode::Hyperlink {
        url: url.to_owned(),
        runs: vec![TextRun {
            text: "see".to_owned(),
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

fn url(kind: &RegionKind) -> &str {
    let RegionKind::RichText(document) = kind else {
        panic!("not text: {kind:?}");
    };
    match &document.paragraphs[0].inlines[0] {
        InlineNode::Hyperlink { url, .. } => url,
        other => panic!("not a link: {other:?}"),
    }
}

/// Two blocks, a link to the first one and the same link inside an area.
fn sheet() -> (Worksheet, [u64; 4]) {
    let mut sheet = Worksheet::new("Links");
    let first = sheet.add(at(72.0), RegionKind::Text("first".to_owned()));
    let second = sheet.add(at(100.0), RegionKind::Text("second".to_owned()));
    sheet.set_tag(first, "Old name").unwrap();
    let text = sheet.add(at(130.0), link("#Old%20name"));
    let inner = 50;
    let mut child = sheet.region(text).unwrap().clone();
    child.id = inner;
    child.pos = at(10.0);
    let area = Area {
        collapsed: false,
        show_border: true,
        height: 100.0,
        locked: false,
        protection_hash: None,
        children: vec![child],
    };
    sheet.add(at(200.0), RegionKind::Area(area));
    (sheet, [first, second, text, inner])
}

#[test]
fn a_tag_belongs_to_one_block() {
    let (mut sheet, [first, second, _, inner]) = sheet();
    let taken = TagError::Taken("Old name".to_owned());
    assert_eq!(sheet.set_tag(second, " #Old name "), Err(taken.clone()));
    assert_eq!(sheet.set_tag(inner, "Old name"), Err(taken));
    assert_eq!(sheet.set_tag(first, "Old name"), Ok(false));
    assert_eq!(sheet.set_tag(second, "old name"), Ok(true));
    assert_eq!(
        sheet.set_tag(second, "a\nb"),
        Err(TagError::ControlCharacter)
    );
    assert_eq!(
        sheet.set_tag(second, &"x".repeat(101)),
        Err(TagError::TooLong)
    );
    assert_eq!(sheet.set_tag(9_999, "new"), Err(TagError::NoBlock));
    assert_eq!(sheet.block_with_tag("Old name").unwrap().id, first);
}

#[test]
fn links_follow_a_renamed_tag() {
    let (mut sheet, [first, second, text, inner]) = sheet();
    assert_eq!(sheet.set_tag(first, "Größe 1"), Ok(true));
    let address = LinkTarget::Tag("Größe 1".to_owned()).to_address();
    assert_eq!(url(&sheet.region(text).unwrap().kind), address);
    let RegionKind::Area(area) = &sheet.regions().last().unwrap().kind else {
        panic!("area");
    };
    assert_eq!(area.children[0].id, inner);
    assert_eq!(url(&area.children[0].kind), address);

    // Without the tag the link stays, and another block can take the name.
    sheet.set_tag(first, "").unwrap();
    assert_eq!(url(&sheet.region(text).unwrap().kind), address);
    assert_eq!(sheet.set_tag(second, "Größe 1"), Ok(true));
}

#[test]
fn addresses_say_what_they_lead_to_and_can_be_written_back() {
    let file = |path: &str, tag: Option<&str>| LinkTarget::File {
        path: path.to_owned(),
        tag: tag.map(str::to_owned),
    };
    for (address, target) in [
        (
            "https://example.com/#part",
            LinkTarget::Address("https://example.com/#part".to_owned()),
        ),
        ("#Old%20name", LinkTarget::Tag("Old name".to_owned())),
        ("beam.mcrab", file("beam.mcrab", None)),
        ("sub/beam.mcrab#Load", file("sub/beam.mcrab", Some("Load"))),
        ("100%25.csv", file("100%.csv", None)),
    ] {
        assert_eq!(LinkTarget::parse(address), target, "{address}");
        assert_eq!(target.to_address(), address);
    }
    let drive = file(r"C:\work\beam.mcdx", Some("Load"));
    assert_eq!(LinkTarget::parse(&drive.to_address()), drive);
    assert_eq!(LinkTarget::parse(r"C:\work\beam.mcdx#Load"), drive);
}

#[test]
fn tags_are_saved_and_exported() {
    let (sheet, [first, second, ..]) = sheet();
    let reopened = from_mcrab_str(&to_mcrab_string(&sheet).unwrap()).unwrap();
    assert_eq!(reopened, sheet);
    let tag = reopened.region(first).unwrap().tag.as_deref();
    assert_eq!(tag, Some("Old name"));
    assert_eq!(reopened.region(second).unwrap().tag, None);

    let html = worksheet_to_html(&sheet);
    assert!(html.contains("id=\"Old name\""), "{html}");
    assert!(html.contains("href=\"#Old%20name\""), "{html}");

    let rtf = worksheet_to_rtf(&sheet);
    let (_, rest) = rtf.split_once("bkmkstart ").expect("bookmark");
    let (name, _) = rest.split_once('}').unwrap();
    assert!(name.len() <= 40 && !name.contains(' '), "{name}");
    assert!(
        rtf.contains(&format!("HYPERLINK \\\\l \"{name}\"")),
        "{rtf}"
    );
}

#[test]
fn copies_have_no_tag() {
    let (mut sheet, [first, ..]) = sheet();
    let copy = sheet.duplicate_region(first).unwrap();
    assert_eq!(sheet.region(copy).unwrap().tag, None);
}
