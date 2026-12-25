//! The unit chosen for a result: `.mcdx` import, storage and export.

use std::io::{Cursor, Write};

use mathcrab_core::unit_text;
use mathcrab_document::export::{worksheet_to_html, worksheet_to_rtf};
use mathcrab_document::mcdx::read_mcdx_bytes;
use mathcrab_document::{Worksheet, from_mcrab_str, to_mcrab_string};
use mathcrab_parser::parse_statement;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// `500 N · 3 m`.
const MOMENT: &str = r#"<ml:apply><ml:mult/>
    <ml:apply><ml:scale/><ml:real>500</ml:real><ml:id labels="UNIT">N</ml:id></ml:apply>
    <ml:apply><ml:scale/><ml:real>3</ml:real><ml:id labels="UNIT">m</ml:id></ml:apply>
  </ml:apply>"#;

/// The worksheet of one `500 N · 3 m =` with this unit element.
fn import(unit: &str) -> Worksheet {
    import_math(&format!("<ml:eval>{MOMENT}{unit}</ml:eval>"))
}

fn import_math(math: &str) -> Worksheet {
    let regions = format!(
        r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
    xmlns:ml="http://schemas.mathsoft.com/math50"><regions>
  <region region-id="1" top="10" left="10"><math>{math}</math></region>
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

const KN_M: &str = r#"<ml:unitOverride><ml:apply><ml:mult/>
    <ml:id labels="UNIT">kN</ml:id><ml:id labels="UNIT">m</ml:id>
  </ml:apply></ml:unitOverride>"#;

#[test]
fn prime_files_keep_the_unit_of_a_result() {
    let unit = |element| import(element).regions()[0].display_unit.clone();
    assert_eq!(unit(KN_M).as_deref(), Some("kN·m"));
    let single = r#"<ml:unitOverride><ml:id labels="UNIT">J</ml:id></ml:unitOverride>"#;
    assert_eq!(unit(single).as_deref(), Some("J"));
    let empty = "<ml:unitOverride><ml:placeholder/></ml:unitOverride>";
    assert_eq!(unit(empty), None);
    assert_eq!(unit(""), None);
}

#[test]
fn the_unit_is_saved_and_exported() {
    let worksheet = import(KN_M);
    let saved = to_mcrab_string(&worksheet).unwrap();
    assert_eq!(from_mcrab_str(&saved).unwrap(), worksheet);
    let html = worksheet_to_html(&worksheet);
    assert!(html.contains("= 1.5 kN·m"), "{html}");
    let rtf = worksheet_to_rtf(&worksheet);
    assert!(rtf.contains("= 1.5 kN"), "{rtf}");
}

#[test]
fn percent_unit_override_is_imported_as_percent() {
    let legacy = r#"<ml:unitOverride><ml:apply><ml:percent/><ml:real>1</ml:real></ml:apply></ml:unitOverride>"#;
    let ident = r#"<ml:unitOverride><ml:id>%</ml:id></ml:unitOverride>"#;
    for element in [legacy, ident] {
        let worksheet = import_math(&format!(
            "<ml:eval><ml:real>0.8310157</ml:real>{element}</ml:eval>"
        ));
        assert_eq!(worksheet.regions()[0].display_unit.as_deref(), Some("%"));
    }
}

#[test]
fn unit_expressions_as_text() {
    let text = |source: &str| unit_text(parse_statement(source).unwrap().expr());
    for (source, expected) in [
        ("km", "km"),
        ("kg * m^2 / s^3", "kg·m^2/s^3"),
        ("kg / (m * s^2)", "kg/(m·s^2)"),
        ("(m / s)^2", "(m/s)^2"),
        ("s^-1", "s^-1"),
        ("1 / s", "1/s"),
    ] {
        assert_eq!(text(source).as_deref(), Some(expected));
    }
    for source in ["m + s", "2 * m", "m^0.5", "m^x"] {
        assert_eq!(text(source), None, "{source}");
    }
}

#[test]
fn prime_files_keep_the_value_behind_a_definition() {
    use mathcrab_core::Statement;
    use mathcrab_document::RegionKind;

    let worksheet = import_math(&format!(
        r#"<ml:define><ml:id labels="VARIABLE">M</ml:id><ml:eval>{MOMENT}{KN_M}</ml:eval></ml:define>"#
    ));
    let RegionKind::Math(statement) = &worksheet.regions()[0].kind else {
        panic!("expected math");
    };
    assert!(matches!(statement, Statement::ShownDefinition { .. }));
    let unit = statement.chained_numeric().unwrap().unit_text();
    assert_eq!(unit.as_deref(), Some("kN·m"));
    let saved = to_mcrab_string(&worksheet).unwrap();
    assert_eq!(from_mcrab_str(&saved).unwrap(), worksheet);
    assert!(worksheet_to_html(&worksheet).contains("= 1.5 kN·m"));
}
