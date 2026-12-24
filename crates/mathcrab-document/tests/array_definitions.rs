//! Definitions of array elements: `.mcdx` import, storage and export.

use std::io::{Cursor, Write};

use mathcrab_document::export::{worksheet_to_html, worksheet_to_rtf};
use mathcrab_document::mcdx::read_mcdx_bytes;
use mathcrab_document::{Position, RegionKind, Worksheet, from_mcrab_str, to_mcrab_string};
use mathcrab_parser::parse_statement;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn import(target: &str) -> Worksheet {
    let regions = format!(
        r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
    xmlns:ml="http://schemas.mathsoft.com/math50"><regions>
  <region region-id="1" top="10" left="10"><math><ml:define>
    <ml:apply>{target}</ml:apply><ml:id>a</ml:id>
  </ml:define></math></region>
</regions></worksheet>"#
    );
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("[Content_Types].xml", "<Types/>"),
        ("mathcad/worksheet.xml", &regions),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    read_mcdx_bytes(&zip.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn prime_files_define_elements_and_columns() {
    for (target, source) in [
        ("<ml:indexer/><ml:id>v</ml:id><ml:id>k</ml:id>", "v[k] := a"),
        (
            "<ml:indexer/><ml:id>M</ml:id><ml:sequence><ml:id>i</ml:id><ml:id>k</ml:id></ml:sequence>",
            "M[i, k] := a",
        ),
        (
            "<ml:matcol/><ml:id>M</ml:id><ml:id>k</ml:id>",
            "matcol(M, k) := a",
        ),
    ] {
        let worksheet = import(target);
        let expected = RegionKind::Math(parse_statement(source).unwrap());
        assert_eq!(worksheet.regions()[0].kind, expected, "{source}");
    }
}

#[test]
fn elements_are_saved_and_exported() {
    let mut worksheet = Worksheet::new("elements");
    for (index, line) in ["v[k] := k^2", "M[i, k] := 1", "matcol(M, k) := v ="]
        .into_iter()
        .enumerate()
    {
        let position = Position {
            x: 72.0,
            y: 72.0 + 40.0 * index as f32,
        };
        worksheet.add(position, RegionKind::Math(parse_statement(line).unwrap()));
    }
    let saved = to_mcrab_string(&worksheet).unwrap();
    assert!(saved.contains(r#""kind": "define_elements""#));
    assert_eq!(from_mcrab_str(&saved).unwrap(), worksheet);
    // Only elements of a named array can be defined.
    let broken = saved.replacen(r#""name": "matcol""#, r#""name": "sin""#, 1);
    assert_ne!(broken, saved);
    assert!(from_mcrab_str(&broken).is_err());

    assert!(worksheet_to_html(&worksheet).contains("<mo>:=</mo>"));
    assert!(worksheet_to_rtf(&worksheet).contains(":="));
}
