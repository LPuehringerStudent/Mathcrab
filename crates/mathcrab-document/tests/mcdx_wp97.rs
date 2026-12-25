//! WP-97 `.mcdx` rich text and layout import fidelity tests.

use std::io::{Cursor, Write};

use mathcrab_core::Statement;
use mathcrab_document::mcdx::read_mcdx_bytes;
use mathcrab_document::mcrab::to_mcrab_string;
use mathcrab_document::{InlineNode, RegionKind, Worksheet};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn worksheet_xml(regions: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
           xmlns:ml="http://schemas.mathsoft.com/math50"
           xmlns:pw="clr-namespace:Ptc.Wpf;assembly=Ptc.Core"
           xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
  <regions>{regions}</regions>
</worksheet>"#
    )
}

fn mcdx_with_xml(xml: &str) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file("[Content_Types].xml", options).unwrap();
        writer
            .write_all(
                br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#,
            )
            .unwrap();
        writer.start_file("mathcad/worksheet.xml", options).unwrap();
        writer.write_all(xml.as_bytes()).unwrap();
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

fn parse_regions(regions: &str) -> Worksheet {
    read_mcdx_bytes(&mcdx_with_xml(&worksheet_xml(regions))).expect("worksheet should import")
}

#[test]
fn xaml_property_elements_do_not_leak_text_and_set_underline() {
    let ws = parse_regions(
        r#"
        <region region-id="1" top="0" left="0" width="300">
          <text>
            <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
                          xmlns:s="clr-namespace:System;assembly=mscorlib">
              <Paragraph>
                <Run FontSize="16"><Run.TextDecorations><TextDecorationCollection /></Run.TextDecorations><Run.FontFamily><FontFamily><FontFamily.FamilyNames><s:String x:Key="en-us">Arial</s:String></FontFamily.FamilyNames></FontFamily></Run.FontFamily>Then, in Mathcad, we would write the model equation as: </Run>
                <Run FontWeight="Bold" FontSize="14"><Run.TextDecorations><TextDecoration Location="Underline" /></Run.TextDecorations>INTRODUCTION</Run>
              </Paragraph>
            </FlowDocument>
          </text>
        </region>
        "#,
    );
    let RegionKind::RichText(document) = &ws.regions()[0].kind else {
        panic!("expected rich text");
    };
    let paragraph = &document.paragraphs[0];
    assert_eq!(
        paragraph.plain_text(),
        "Then, in Mathcad, we would write the model equation as: INTRODUCTION"
    );
    assert!(paragraph.inlines.iter().all(|inline| match inline {
        InlineNode::Run { text, .. } => !text.contains("Arial"),
        _ => true,
    }));
    let heading = paragraph.inlines.iter().find_map(|inline| match inline {
        InlineNode::Run { text, style } if text == "INTRODUCTION" => Some(style),
        _ => None,
    });
    assert!(heading.expect("heading run").underline);
}

#[test]
fn xaml_paragraph_margins_newlines_and_preserved_spaces_import() {
    let ws = parse_regions(
        r#"
        <region region-id="1" top="0" left="0" width="300">
          <text>
            <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <Paragraph Margin="48,0,0,0" TextIndent="0" TextAlignment="Left" xml:space="preserve"><Run>(2)  Compute the matrix </Run><Run FontWeight="Bold">Z</Run>&#10;<Run>(3)  Compute the difference vector </Run><Run FontWeight="Bold">D</Run>&#10;<Run>(4)  Compute the perturbation in the parameters </Run></Paragraph>
              <Paragraph Margin="8.0000014305115,0,0,0" xml:space="preserve"><Run> (1) Pick an initial guess</Run></Paragraph>
            </FlowDocument>
          </text>
        </region>
        "#,
    );
    let RegionKind::RichText(document) = &ws.regions()[0].kind else {
        panic!("expected rich text");
    };
    assert_eq!(document.paragraphs.len(), 2);
    let first = &document.paragraphs[0];
    assert!((first.style.left_indent_pt - 36.0).abs() < 0.01);
    assert_eq!(
        first.plain_text(),
        "(2)  Compute the matrix Z\n(3)  Compute the difference vector D\n(4)  Compute the perturbation in the parameters "
    );
    let second = &document.paragraphs[1];
    assert!((second.style.left_indent_pt - 6.0).abs() < 0.01);
    assert_eq!(second.plain_text(), " (1) Pick an initial guess");
    assert!(to_mcrab_string(&ws).unwrap().contains("\"left_indent_pt\""));
}

#[test]
fn wpf_pointer_offsets_place_inline_math_around_styled_space_runs() {
    let ws = parse_regions(
        r#"
        <region region-id="1" top="0" left="0" width="600">
          <text>
            <Section xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xml:space="preserve"><Paragraph><Run>Now we need to solve for</Run><Run FontWeight="Bold"> </Run><Run> </Run><Run>.  We could get the symbolic processor to do the job, but we know how to solve a quadratic, especially a simple one like this.</Run><Run>  </Run><Run>Notice that the mass of the payload, </Run><Run> </Run><Run>, cancels out, so our answer is going to be independent of the mass!</Run></Paragraph></Section>
            <regions>
              <region region-id="2" text-caret-position="30">
                <math><ml:id>v</ml:id></math>
              </region>
              <region region-id="3" text-caret-position="204">
                <math><ml:id>m</ml:id></math>
              </region>
            </regions>
          </text>
        </region>
        "#,
    );
    let RegionKind::RichText(document) = &ws.regions()[0].kind else {
        panic!("expected rich text");
    };
    let inlines = &document.paragraphs[0].inlines;
    let kinds: Vec<()> = inlines
        .iter()
        .map(|inline| match inline {
            InlineNode::Run { .. } => (),
            InlineNode::EmbeddedMath { .. } => (),
            InlineNode::Hyperlink { .. } => (),
        })
        .collect();
    assert_eq!(kinds.len(), 6, "{inlines:?}");
    assert!(
        matches!(&inlines[0], InlineNode::Run { text, .. } if text == "Now we need to solve for")
    );
    assert!(matches!(&inlines[1], InlineNode::Run { text, .. } if text == " "));
    assert!(matches!(&inlines[2], InlineNode::EmbeddedMath { .. }));
    assert!(matches!(&inlines[3], InlineNode::Run { text, .. } if text.starts_with(".  We could")));
    assert!(matches!(&inlines[4], InlineNode::EmbeddedMath { .. }));
    assert!(
        matches!(&inlines[5], InlineNode::Run { text, .. } if text.starts_with(", cancels out")),
        "{inlines:?}"
    );
    let text = document.paragraphs[0].plain_text();
    assert!(text.starts_with("Now we need to solve for .  We could"));
    assert!(text.contains("the payload, , cancels out"));
}

#[test]
fn legacy_expanded_area_stays_open_and_pushes_the_title_down() {
    let ws = parse_regions(
        r#"
        <region region-id="0" top="0" left="0" width="624">
          <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Converted</Run></Paragraph></FlowDocument></text>
        </region>
        <region region-id="1" top="48" left="0" height="1" width="624">
          <Area AreaHeight="214.5498666666663" IsCollapsed="true">
            <regions>
              <region region-id="2" top="19.200000000000003" left="19.200000000000003" width="233.14">
                <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>THE GOODNESS OF FIT</Run></Paragraph></FlowDocument></text>
              </region>
            </regions>
          </Area>
        </region>
        <region region-id="3" top="76.8" left="0" width="624">
          <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph TextAlignment="Center"><Run>GAUSS–NEWTON NONLINEAR REGRESSION</Run></Paragraph></FlowDocument></text>
        </region>
        "#,
    );
    let area_region = ws
        .regions()
        .iter()
        .find(|r| matches!(r.kind, RegionKind::Area(_)))
        .unwrap();
    let RegionKind::Area(area) = &area_region.kind else {
        panic!("expected area");
    };
    assert!(
        !area.collapsed,
        "legacy minimized wrapper should stay expanded"
    );
    let title = ws.regions().iter().find(|r| {
        matches!(&r.kind, RegionKind::RichText(doc) if doc.plain_text() == "GAUSS–NEWTON NONLINEAR REGRESSION")
    }).unwrap();
    assert!(
        title.pos.y >= area_region.pos.y + area.height,
        "title {} overlaps area bottom {}",
        title.pos.y,
        area_region.pos.y + area.height
    );
}

#[test]
fn literal_underscores_and_variable_labels_are_preserved_on_display() {
    let ws = parse_regions(
        r#"
        <region region-id="1" top="0" left="0">
          <math><ml:define><ml:id labels="VARIABLE" xml:space="preserve">Experimental_Data</ml:id><ml:matrix rows="1" cols="2"><ml:real>1</ml:real><ml:real>2</ml:real></ml:matrix></ml:define></math>
        </region>
        <region region-id="2" top="20" left="0">
          <math><ml:apply><ml:equal/><ml:id xml:space="preserve">A</ml:id><ml:apply><ml:plus/><ml:id xml:space="preserve">A</ml:id><ml:id xml:space="preserve">ΔA</ml:id></ml:apply></ml:apply></math>
        </region>
        <region region-id="3" top="40" left="0">
          <math><ml:define><ml:id labels="VARIABLE" xml:space="preserve">A</ml:id><ml:real>2</ml:real></ml:define></math>
        </region>
        "#,
    );
    let RegionKind::Math(Statement::Define { name, .. }) = &ws.regions()[0].kind else {
        panic!("expected define");
    };
    assert_eq!(name, "Experimental_Data");
    let html = mathcrab_document::worksheet_to_html(&ws);
    assert!(html.contains("Experimental_Data"), "{html}");
    assert!(!html.contains("Experimental__Data"), "{html}");
    assert!(matches!(
        &ws.regions()[1].kind,
        RegionKind::Math(Statement::Evaluate(_))
    ));
    assert!(ws.regions()[1].disable_calc);
}
