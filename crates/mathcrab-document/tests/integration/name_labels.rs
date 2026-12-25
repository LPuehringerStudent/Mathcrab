//! Labels on names: `.mcrab` storage, `.mcdx` import, exports and symbolics.

use std::io::{Cursor, Write};

use mathcrab_core::{Expr, NameLabel, Statement};
use mathcrab_document::export::{worksheet_to_html, worksheet_to_rtf};
use mathcrab_document::mcdx::read_mcdx_bytes;
use mathcrab_document::symbolic::SymbolicSeeds;
use mathcrab_document::{Position, RegionKind, Worksheet, from_mcrab_str, to_mcrab_string};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const METRE: &str = "m\u{FE09}";

fn parse(source: &str) -> Statement {
    mathcrab_parser::parse_statement(source).unwrap()
}

fn worksheet(lines: &[&str]) -> Worksheet {
    let mut worksheet = Worksheet::new("Labels");
    for (index, line) in lines.iter().enumerate() {
        let position = Position {
            x: 72.0,
            y: 72.0 + 40.0 * index as f32,
        };
        worksheet.add(position, RegionKind::Math(parse(line)));
    }
    worksheet
}

#[test]
fn labels_survive_saving() {
    let worksheet = worksheet(&["m := 5", &format!("3 * {METRE} =")]);
    let saved = to_mcrab_string(&worksheet).unwrap();
    assert_eq!(from_mcrab_str(&saved).unwrap(), worksheet);
}

#[test]
fn exports_use_labels_without_showing_them() {
    let worksheet = worksheet(&["m := 5", &format!("3 * {METRE} =")]);
    let html = worksheet_to_html(&worksheet);
    let rtf = worksheet_to_rtf(&worksheet);
    let is_mark = |ch: char| NameLabel::from_mark(ch).is_some();
    assert!(!html.contains(is_mark));
    assert!(!rtf.contains(is_mark) && !rtf.contains("\\u-503") && !rtf.contains("\\u65033"));
}

#[test]
fn symbolic_results_keep_a_unit_apart_from_a_variable() {
    let mut seeds = SymbolicSeeds::default();
    seeds.define(&parse("m := 5"));
    let result = |source: String| {
        let resolved = seeds.resolve(&parse(&source));
        resolved.symbolic_text().unwrap().unwrap()
    };
    assert_eq!(
        result(format!("m * {METRE} → simplify")),
        format!("5*{METRE}")
    );
    let variable = NameLabel::Variable.apply("x");
    assert_eq!(result(format!("{variable} + x → simplify")), "2*x");
}

fn import(regions: &str) -> Vec<Statement> {
    let worksheet = format!(
        r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
    xmlns:ml="http://schemas.mathsoft.com/math50"><regions>{regions}</regions></worksheet>"#
    );
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("[Content_Types].xml", "<Types/>"),
        ("mathcad/worksheet.xml", worksheet.as_str()),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    let worksheet = read_mcdx_bytes(&zip.finish().unwrap().into_inner()).unwrap();
    let statement = |region: &mathcrab_document::Region| match &region.kind {
        RegionKind::Math(statement) => statement.clone(),
        other => panic!("not math: {other:?}"),
    };
    worksheet.regions().iter().map(statement).collect()
}

fn region(id: usize, math: &str) -> String {
    format!(
        r#"<region region-id="{id}" top="{}" left="10"><math>{math}</math></region>"#,
        id * 50
    )
}

#[test]
fn prime_files_keep_the_labels_that_matter() {
    let define = |attributes: &str| {
        region(
            1,
            &format!("<ml:define><ml:id {attributes}>m</ml:id><ml:real>5</ml:real></ml:define>"),
        )
    };
    let square = |attributes: &str| {
        region(
            2,
            &format!("<ml:define><ml:id>y</ml:id><ml:id {attributes}> m </ml:id></ml:define>"),
        )
    };
    let used = |regions: String| match import(&regions).pop().unwrap() {
        Statement::Define {
            expr: Expr::Ident(name),
            ..
        } => name,
        other => panic!("unexpected {other:?}"),
    };
    let variable = r#"labels="VARIABLE""#;
    let unit = r#"labels="UNIT""#;
    // `m` is also a variable here, so the unit has to say so.
    assert_eq!(used(define(variable) + &square(unit)), METRE);
    assert_eq!(used(define(variable) + &square(r#"label="Unit""#)), METRE);
    // Contextual labels still record Prime's resolved meaning, including at
    // ambiguous occurrences such as `V_i := ... V`.
    let contextual = r#"labels="UNIT" label-is-contextual="true""#;
    assert_eq!(used(define(variable) + &square(contextual)), METRE);
    // Nothing else is called `m`, or nothing but variables is.
    assert_eq!(used(square(unit)), "m");
    assert_eq!(used(define(variable) + &square(variable)), "m");
    // A constant of the worksheet is not the variable of the same name.
    let constant = r#"labels="CONSTANT""#;
    let imported = import(&(define(constant) + &square(variable)));
    assert_eq!(
        imported[0].defined_name(),
        Some(NameLabel::Constant.apply("m").as_str())
    );
    assert_eq!(
        used(define(constant) + &square(variable)),
        NameLabel::Variable.apply("m")
    );
}
