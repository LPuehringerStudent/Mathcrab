//! Background of text blocks and the look of new ones: `.mcrab` storage and
//! `.mcdx` import.

use std::io::{Cursor, Write};

use mathcrab_document::mcdx::read_mcdx_bytes;
use mathcrab_document::{
    InlineNode, Position, RegionKind, RichTextDocument, TextDefaults, TextRunStyle, Worksheet,
    from_mcrab_str, to_mcrab_string,
};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn package(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn colored() -> Worksheet {
    let mut worksheet = Worksheet::new("Text");
    worksheet.text_defaults = TextDefaults {
        style: TextRunStyle {
            font_family: Some("Tahoma".into()),
            font_size: Some(14.0),
            bold: true,
            color: Some("#c00000".into()),
            ..TextRunStyle::default()
        },
        background: Some("#fff4cc".into()),
    };
    let document = worksheet.text_defaults.document("Note");
    worksheet.add(Position::default(), RegionKind::RichText(document));
    worksheet
}

#[test]
fn defaults_and_backgrounds_survive_saving() {
    let worksheet = colored();
    let saved = to_mcrab_string(&worksheet).unwrap();
    let opened = from_mcrab_str(&saved).unwrap();
    assert_eq!(opened, worksheet);
    assert_eq!(to_mcrab_string(&opened).unwrap(), saved);
}

#[test]
fn plain_worksheets_do_not_mention_them() {
    let mut worksheet = Worksheet::new("Text");
    let document = RichTextDocument::from_plain_text("Note");
    worksheet.add(Position::default(), RegionKind::RichText(document));
    let saved = to_mcrab_string(&worksheet).unwrap();
    assert!(!saved.contains("text_defaults") && !saved.contains("background"));
    assert!(from_mcrab_str(&saved).unwrap().text_defaults.is_default());
}

#[test]
fn invalid_colors_are_rejected() {
    let saved = to_mcrab_string(&colored()).unwrap();
    let error = from_mcrab_str(&saved.replace("#fff4cc", "yellowish")).unwrap_err();
    assert!(error.to_string().contains("background"), "{error}");

    let mut worksheet = colored();
    worksheet.text_defaults.background = Some("yellowish".into());
    assert!(to_mcrab_string(&worksheet).is_err());
}

#[test]
fn prime_files_keep_backgrounds_and_the_look_of_new_text() {
    let presentation =
        br##"<presentation xmlns="http://schemas.ptc.com/mathcad/settings/presentation10">
  <textRendering><textStyles>
    <textStyle name="headerLayoutStyle" font-family="Arial" font-size="8"/>
    <textStyle name="areaLayoutStyle" font-family="Verdana" font-size="14" font-weight="Bold"
        font-style="Italic" background="#FFFFFF00" foreground="#FF000000">
      <textDecorations underline="true" strikethrough="false"/>
    </textStyle>
  </textStyles></textRendering>
</presentation>"##;
    let content = package(&[(
        "Xaml/Document.xaml",
        br#"<Section xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Packaged</Run></Paragraph></Section>"#,
    )]);
    let regions = br##"<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"><regions>
  <region region-id="1" top="10" left="10"><text>
    <FlowDocument Background="#FFD9E8F6"><Paragraph><Run>Inline</Run></Paragraph></FlowDocument>
  </text></region>
  <region region-id="2" top="60" left="10"><text item-idref="rId1">
    <FlowDocument Background="#FFFFF4CC"/>
  </text></region>
  <region region-id="3" top="90" left="10"><text>
    <FlowDocument Background="#00FFFFFF"><Paragraph><Run>Plain</Run></Paragraph></FlowDocument>
  </text></region>
</regions></worksheet>"##;
    let relations = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/flowDocument" Target="/mathcad/xaml/FlowDocument2.XamlPackage" Id="rId1"/></Relationships>"#;
    let file = package(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("mathcad/worksheet.xml", regions),
        ("mathcad/_rels/worksheet.xml.rels", relations),
        ("mathcad/xaml/FlowDocument2.XamlPackage", &content),
        ("mathcad/settings/presentation.xml", presentation),
    ]);
    let worksheet = read_mcdx_bytes(&file).unwrap();

    assert_eq!(
        worksheet.text_defaults,
        TextDefaults {
            style: TextRunStyle {
                font_family: Some("Verdana".into()),
                font_size: Some(14.0),
                bold: true,
                italic: true,
                underline: true,
                ..TextRunStyle::default()
            },
            background: Some("#FFFFFF00".into()),
        }
    );
    for (index, text, background) in [(0, "Inline", "#FFD9E8F6"), (1, "Packaged", "#FFFFF4CC")] {
        let RegionKind::RichText(document) = &worksheet.regions()[index].kind else {
            panic!("{text} is not rich text");
        };
        assert_eq!(document.plain_text(), text);
        assert_eq!(document.background.as_deref(), Some(background));
        // The color belongs to the block, not to the letters.
        assert_eq!(
            document.paragraphs[0].inlines,
            [InlineNode::plain_run(text)]
        );
    }
    assert_eq!(
        worksheet.regions()[2].kind,
        RegionKind::Text("Plain".into())
    );
}
