//! Destructuring definitions across `.mcdx`, `.mcrab`, HTML and RTF.

use std::io::{Cursor, Write};

use mathcrab_core::{Environment, Expr, ProgramStep, Statement, Value, format_value};
use mathcrab_document::export::{worksheet_to_html, worksheet_to_rtf};
use mathcrab_document::mcdx::read_mcdx_bytes;
use mathcrab_document::{Position, RegionKind, Worksheet, from_mcrab_str, to_mcrab_string};
use mathcrab_parser::parse_statement;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn worksheet_xml(regions: &str) -> String {
    format!(
        r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
    xmlns:ml="http://schemas.mathsoft.com/math50"><regions>{regions}</regions></worksheet>"#
    )
}

fn import_regions(regions: &str) -> Worksheet {
    let xml = worksheet_xml(regions);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("[Content_Types].xml", "<Types/>"),
        ("mathcad/worksheet.xml", xml.as_str()),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    read_mcdx_bytes(&zip.finish().unwrap().into_inner()).unwrap()
}

fn evaluate_worksheet(worksheet: &Worksheet) -> Environment {
    let mut env = Environment::new();
    for region in worksheet.in_reading_order() {
        if let RegionKind::Math(statement) = &region.kind {
            env.exec(statement).unwrap();
        }
    }
    env
}

fn text(value: &Value) -> String {
    format_value(value, &Default::default())
}

#[test]
fn mcdx_imports_matrix_define_and_global_define_targets() {
    let worksheet = import_regions(
        r#"
        <region region-id="1" top="10" left="10"><math>
          <ml:define>
            <ml:matrix rows="2" cols="1"><ml:id>a</ml:id><ml:id>b</ml:id></ml:matrix>
            <ml:matrix rows="2" cols="1"><ml:real>1</ml:real><ml:real>2</ml:real></ml:matrix>
          </ml:define>
        </math></region>
        <region region-id="2" top="60" left="10"><math>
          <ml:globalDefine>
            <ml:matrix rows="1" cols="2"><ml:id>c</ml:id><ml:id>d</ml:id></ml:matrix>
            <ml:matrix rows="1" cols="2"><ml:real>3</ml:real><ml:real>4</ml:real></ml:matrix>
          </ml:globalDefine>
        </math></region>
        "#,
    );
    assert_eq!(
        worksheet.regions()[0].kind,
        RegionKind::Math(parse_statement("[a; b] := [1; 2]").unwrap())
    );
    assert_eq!(
        worksheet.regions()[1].kind,
        RegionKind::Math(parse_statement("[c, d;] ≡ [3, 4;]").unwrap())
    );
    let env = evaluate_worksheet(&worksheet);
    assert_eq!(text(&env.eval(&Expr::Ident("a".into())).unwrap()), "1");
    assert_eq!(text(&env.eval(&Expr::Ident("b".into())).unwrap()), "2");
    assert_eq!(text(&env.eval(&Expr::Ident("c".into())).unwrap()), "3");
    assert_eq!(text(&env.eval(&Expr::Ident("d".into())).unwrap()), "4");
}

#[test]
fn mcdx_imports_local_define_with_matrix_target_in_program() {
    let worksheet = import_regions(
        r#"
        <region region-id="1" top="10" left="10"><math>
          <ml:program>
            <ml:localDefine>
              <ml:matrix rows="2" cols="1"><ml:id>a</ml:id><ml:id>b</ml:id></ml:matrix>
              <ml:matrix rows="2" cols="1"><ml:real>3</ml:real><ml:real>4</ml:real></ml:matrix>
            </ml:localDefine>
            <ml:apply><ml:plus/><ml:id>a</ml:id><ml:id>b</ml:id></ml:apply>
          </ml:program>
        </math></region>
        "#,
    );
    let RegionKind::Math(statement) = &worksheet.regions()[0].kind else {
        panic!("expected math region");
    };
    let Statement::Evaluate(Expr::Program(steps)) = statement else {
        panic!("expected program region, got {statement:?}");
    };
    assert!(matches!(steps[0], ProgramStep::LocalDestructure { .. }));
    let mut env = Environment::new();
    let result = env.exec(statement).unwrap();
    assert_eq!(text(&result), "7");
}

#[test]
fn mcdx_imported_indexed_destructuring_iterates_over_ranges() {
    let worksheet = import_regions(
        r#"
        <region region-id="1" top="10" left="10"><math>
          <ml:define>
            <ml:apply><ml:indexer/><ml:id>x</ml:id><ml:real>0</ml:real></ml:apply>
            <ml:real>1</ml:real>
          </ml:define>
        </math></region>
        <region region-id="2" top="20" left="10"><math>
          <ml:define>
            <ml:apply><ml:indexer/><ml:id>y</ml:id><ml:real>0</ml:real></ml:apply>
            <ml:real>2</ml:real>
          </ml:define>
        </math></region>
        <region region-id="3" top="30" left="10"><math>
          <ml:define><ml:id>n</ml:id><ml:range><ml:real>0</ml:real><ml:real>2</ml:real></ml:range></ml:define>
        </math></region>
        <region region-id="4" top="40" left="10"><math>
          <ml:define>
            <ml:matrix rows="2" cols="1">
              <ml:apply><ml:indexer/><ml:id>x</ml:id><ml:apply><ml:plus/><ml:id>n</ml:id><ml:real>1</ml:real></ml:apply></ml:apply>
              <ml:apply><ml:indexer/><ml:id>y</ml:id><ml:apply><ml:plus/><ml:id>n</ml:id><ml:real>1</ml:real></ml:apply></ml:apply>
            </ml:matrix>
            <ml:matrix rows="2" cols="1">
              <ml:apply><ml:plus/><ml:apply><ml:indexer/><ml:id>x</ml:id><ml:id>n</ml:id></ml:apply><ml:real>1</ml:real></ml:apply>
              <ml:apply><ml:plus/><ml:apply><ml:indexer/><ml:id>y</ml:id><ml:id>n</ml:id></ml:apply><ml:real>2</ml:real></ml:apply>
            </ml:matrix>
          </ml:define>
        </math></region>
        "#,
    );
    let env = evaluate_worksheet(&worksheet);
    assert_eq!(
        text(&env.eval(&Expr::Ident("x".into())).unwrap()),
        "[1, 2, 3, 4]"
    );
    assert_eq!(
        text(&env.eval(&Expr::Ident("y".into())).unwrap()),
        "[2, 4, 6, 8]"
    );
}

#[test]
fn mcrab_round_trips_destructuring_statements_and_steps() {
    let mut worksheet = Worksheet::new("destructuring");
    let statements = [
        parse_statement("[a; b] := [1; 2]").unwrap(),
        parse_statement("[c, d] ≡ [3, 4]").unwrap(),
        parse_statement("{ [p; q] <- [b; a]; p + q }").unwrap(),
    ];
    for (index, statement) in statements.into_iter().enumerate() {
        worksheet.add(
            Position {
                x: 72.0,
                y: 72.0 + 40.0 * index as f32,
            },
            RegionKind::Math(statement),
        );
    }
    let saved = to_mcrab_string(&worksheet).unwrap();
    assert!(saved.contains("\"kind\": \"define_destructure\""));
    assert!(saved.contains("\"kind\": \"global_define_destructure\""));
    assert!(saved.contains("\"kind\": \"local_destructure\""));
    let loaded = from_mcrab_str(&saved).unwrap();
    assert_eq!(loaded, worksheet);
    assert_eq!(to_mcrab_string(&loaded).unwrap(), saved);

    let env = evaluate_worksheet(&loaded);
    assert_eq!(text(&env.eval(&Expr::Ident("a".into())).unwrap()), "1");
    assert_eq!(text(&env.eval(&Expr::Ident("b".into())).unwrap()), "2");
    assert_eq!(text(&env.eval(&Expr::Ident("c".into())).unwrap()), "3");
    assert_eq!(text(&env.eval(&Expr::Ident("d".into())).unwrap()), "4");
}

#[test]
fn mcrab_rejects_malformed_destructuring_targets() {
    let saved = r#"{
    "format": "mathcrab.worksheet",
    "version": 0,
    "title": "",
    "pages": [{"width": 612.0, "height": 792.0}],
    "regions": [
      {
        "id": 0,
        "page": 0,
        "position": {"x": 72.0, "y": 72.0},
        "kind": "math",
        "statement": {
          "kind": "define_destructure",
          "target": {"kind": "number", "value": 1.0},
          "expr": {"kind": "number", "value": 2.0}
        }
      }
    ],
    "settings": {"unit_system": "si", "show_units": true, "precision": 4}
  }"#;
    let error = from_mcrab_str(saved).unwrap_err();
    assert!(
        error.to_string().contains("destructuring target"),
        "unexpected error: {error}"
    );
}

#[test]
fn html_and_rtf_exports_render_destructuring_operators() {
    let mut worksheet = Worksheet::new("destructuring exports");
    let statements = [
        parse_statement("[a; b] := [1; 2]").unwrap(),
        parse_statement("[c, d] ≡ [3, 4]").unwrap(),
        parse_statement("{ [a; b] <- [b; a]; a + b }").unwrap(),
    ];
    for (index, statement) in statements.into_iter().enumerate() {
        worksheet.add(
            Position {
                x: 72.0,
                y: 72.0 + 40.0 * index as f32,
            },
            RegionKind::Math(statement),
        );
    }
    let html = worksheet_to_html(&worksheet);
    assert!(html.contains("<mo>:=</mo>"));
    assert!(html.contains("<mo>≡</mo>"));
    assert!(html.contains("<mo>←</mo>"));
    assert!(html.contains("<mtable"));
    let rtf = worksheet_to_rtf(&worksheet);
    assert!(rtf.contains(":="));
    // RTF escapes `≡` (U+2261) and `←` (U+2190) as decimal Unicode escapes.
    assert!(rtf.contains("\\u8801?"));
    assert!(rtf.contains("\\u8592?"));
}
