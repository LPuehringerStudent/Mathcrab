//! Font, size and colors of math: `.mcrab` storage and `.mcdx` import.

use std::io::{Cursor, Write};

use mathcrab_document::mcdx::read_mcdx_bytes;
use mathcrab_document::{
    MathFormat, Position, RegionKind, Worksheet, from_mcrab_str, to_mcrab_string,
};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn worksheet() -> Worksheet {
    let mut worksheet = Worksheet::new("Math");
    let statement = mathcrab_parser::parse_statement("x := 1 / 2").unwrap();
    worksheet.add(Position::default(), RegionKind::Math(statement));
    worksheet
}

fn formatted() -> Worksheet {
    let mut worksheet = worksheet();
    worksheet.math_format = MathFormat {
        font_family: Some("Cambria".into()),
        font_size: Some(14.0),
        bold: Some(true),
        ..MathFormat::default()
    };
    worksheet.region_mut(0).unwrap().math_format = MathFormat {
        bold: Some(false),
        italic: Some(true),
        underline: Some(true),
        color: Some("#c00000".into()),
        highlight: Some("#fff4cc".into()),
        ..MathFormat::default()
    };
    worksheet
}

#[test]
fn formats_survive_saving() {
    let worksheet = formatted();
    let saved = to_mcrab_string(&worksheet).unwrap();
    let opened = from_mcrab_str(&saved).unwrap();
    assert_eq!(opened, worksheet);
    assert_eq!(to_mcrab_string(&opened).unwrap(), saved);
}

#[test]
fn plain_math_is_not_mentioned() {
    let saved = to_mcrab_string(&worksheet()).unwrap();
    assert!(!saved.contains("math_format"));
}

#[test]
fn invalid_formats_are_rejected() {
    let saved = to_mcrab_string(&formatted()).unwrap();
    for (from, to) in [
        ("#c00000", "reddish"),
        ("14", "-3"),
        ("underline", "outline"),
    ] {
        let error = from_mcrab_str(&saved.replace(from, to)).unwrap_err();
        assert!(error.to_string().contains("math_format"), "{error}");
    }
}

fn import(formatting: &str) -> Worksheet {
    let presentation = format!(
        r##"<presentation xmlns="http://schemas.ptc.com/mathcad/settings/presentation10">
  <mathRendering>{formatting}</mathRendering></presentation>"##
    );
    let regions = br##"<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
    xmlns:ml="http://schemas.mathsoft.com/math50"><regions>
  <region region-id="1" top="10" left="10"><math>
    <ml:define><ml:id>x</ml:id><ml:real>1</ml:real></ml:define>
    <formattingOverride FontSize="20" Bold="false" ForegroundColor="#FFC00000"
        BackgroundColor="#FFFFF4CC"/></math></region>
  <region region-id="2" top="60" left="10"><math>
    <ml:define><ml:id>y</ml:id><ml:real>1</ml:real></ml:define></math></region>
</regions></worksheet>"##;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("[Content_Types].xml", &b"<Types/>"[..]),
        ("mathcad/worksheet.xml", regions),
        ("mathcad/settings/presentation.xml", presentation.as_bytes()),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    read_mcdx_bytes(&zip.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn prime_files_keep_the_format_of_math() {
    let worksheet = import(
        r##"<formatting FontFamily="Arial" FontSize="16" Bold="true" Italic="false"
            Underline="false" ForegroundColor="#FF1F4E79" BackgroundColor="#00FFFFFF"/>"##,
    );
    assert_eq!(
        worksheet.math_format,
        MathFormat {
            font_family: Some("Arial".into()),
            font_size: Some(16.0),
            bold: Some(true),
            color: Some("#FF1F4E79".into()),
            ..MathFormat::default()
        }
    );
    assert_eq!(
        worksheet.regions()[0].math_format,
        MathFormat {
            font_size: Some(20.0),
            bold: Some(false),
            color: Some("#FFC00000".into()),
            highlight: Some("#FFFFF4CC".into()),
            ..MathFormat::default()
        }
    );
    assert!(worksheet.regions()[1].math_format.is_default());
}

#[test]
fn the_built_in_look_of_prime_only_sets_the_size() {
    let worksheet = import(
        r##"<formatting FontFamily="Mathcad UniMath Prime" FontSize="11" Bold="false"
            Italic="false" Underline="false" ForegroundColor="#FF000000"
            BackgroundColor="#00FFFFFF"/>"##,
    );
    let size = MathFormat {
        font_size: Some(11.0),
        ..MathFormat::default()
    };
    assert_eq!(worksheet.math_format, size);
}
