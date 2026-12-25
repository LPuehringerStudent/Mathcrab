//! WP-87 `.mcdx` import parity: placeholder slots, stacked symbolic keyword
//! sequences, and display-only or disabled math regions.

use std::io::{Cursor, Write};

use mathcrab_core::{BinOp, CompareOp, Expr, IterationBounds, Statement, SymbolicKeyword};
use mathcrab_document::mcdx::{McdxError, read_mcdx_bytes};
use mathcrab_document::mcrab::{from_mcrab_str, to_mcrab_string};
use mathcrab_document::symbolic::{SymbolicSeeds, evaluate_symbolic};
use mathcrab_document::{RegionKind, Worksheet, worksheet_to_html, worksheet_to_rtf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn worksheet_xml(regions: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
           xmlns:ml="http://schemas.mathsoft.com/math50"
           xmlns:u="http://schemas.mathsoft.com/units10">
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

fn round_trip(worksheet: &Worksheet) -> Worksheet {
    let text = to_mcrab_string(worksheet).expect("serialize to mcrab");
    let restored = from_mcrab_str(&text).expect("reload mcrab");
    assert_eq!(to_mcrab_string(&restored).unwrap(), text);
    restored
}

fn math(worksheet: &Worksheet, index: usize) -> &Statement {
    match &worksheet.regions()[index].kind {
        RegionKind::Math(statement) => statement,
        other => panic!("region {index}: expected math, got {other:?}"),
    }
}

fn symbolic_keywords(statement: &Statement) -> &[SymbolicKeyword] {
    statement.symbolic().expect("symbolic statement").keywords
}

#[test]
fn empty_placeholders_import_as_placeholder_slots_without_aborting() {
    let ws = parse_regions(
        r#"
        <region region-id="0" top="0" left="0">
          <math><ml:placeholder/></math>
        </region>
        <region region-id="1" top="10" left="0">
          <math><ml:apply><ml:plus/><ml:placeholder/><ml:real>1</ml:real></ml:apply></math>
        </region>
        <region region-id="2" top="20" left="0">
          <math>
            <ml:define>
              <ml:id>x</ml:id>
              <ml:apply>
                <ml:summation/>
                <ml:lambda>
                  <ml:boundVars><ml:placeholder/></ml:boundVars>
                  <ml:id>k</ml:id>
                </ml:lambda>
                <ml:upperBound><ml:placeholder/></ml:upperBound>
              </ml:apply>
            </ml:define>
          </math>
        </region>
        <region region-id="3" top="30" left="0">
          <math>
            <ml:apply>
              <ml:matcol/>
              <ml:id>A</ml:id>
              <ml:placeholder/>
            </ml:apply>
          </math>
        </region>
        <region region-id="4" top="40" left="0">
          <math>
            <ml:eval>
              <ml:apply><ml:sqrt/><ml:real>9</ml:real></ml:apply>
              <ml:unitOverride><ml:placeholder/></ml:unitOverride>
            </ml:eval>
          </math>
        </region>
        "#,
    );

    assert_eq!(ws.regions().len(), 5);
    let placeholder = "__mathcrab_placeholder__";

    assert_eq!(
        math(&ws, 0),
        &Statement::Evaluate(Expr::Ident(placeholder.into()))
    );
    assert_eq!(
        math(&ws, 1),
        &Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident(placeholder.into())),
            rhs: Box::new(Expr::Number(1.0)),
        })
    );
    assert_eq!(
        math(&ws, 2),
        &Statement::Define {
            name: "x".into(),
            expr: Expr::Summation {
                var: placeholder.into(),
                bounds: IterationBounds::Range(Box::new(Expr::Ident(placeholder.into()))),
                body: Box::new(Expr::Ident("k".into())),
            },
        }
    );
    // A missing matrix column keeps its placeholder slot instead of failing.
    assert_eq!(
        math(&ws, 3),
        &Statement::Evaluate(Expr::Call {
            name: "matcol".into(),
            args: vec![Expr::Ident("A".into()), Expr::Ident(placeholder.into())],
        })
    );
    // An empty unit slot is not a placeholder expression and is still dropped.
    assert!(matches!(
        math(&ws, 4),
        Statement::Evaluate(Expr::Call { name, args })
            if name == "sqrt" && args == &vec![Expr::Number(9.0)]
    ));

    // Regions with placeholder slots do not calculate, while parsed slots
    // survive canonical `.mcrab` round-trips.
    for index in 0..4 {
        assert!(ws.regions()[index].disable_calc, "region {index}");
    }
    assert!(!ws.regions()[4].disable_calc);
    let restored = round_trip(&ws);
    assert_eq!(restored, ws);

    // Export still renders the expressions, including placeholder regions.
    let html = worksheet_to_html(&ws);
    let rtf = worksheet_to_rtf(&ws);
    assert!(html.contains("<math"));
    assert!(rtf.starts_with("{\\rtf1"));
}

#[test]
fn placeholder_lambda_function_parameters_import_cleanly() {
    let ws = parse_regions(
        r#"
        <region region-id="0" top="0" left="0">
          <math>
            <ml:define>
              <ml:function>
                <ml:id>f</ml:id>
                <ml:boundVars><ml:placeholder/></ml:boundVars>
              </ml:function>
              <ml:real>1</ml:real>
            </ml:define>
          </math>
        </region>
        "#,
    );
    assert_eq!(
        math(&ws, 0),
        &Statement::DefineFunction {
            name: "f".into(),
            params: vec!["__mathcrab_placeholder__".into()],
            body: Expr::Number(1.0),
        }
    );
    assert!(ws.regions()[0].disable_calc);
}

#[test]
fn stacked_symbolic_keyword_sequences_import_and_evaluate_in_order() {
    let ws = parse_regions(
        r#"
        <region region-id="0" top="0" left="0">
          <math>
            <ml:symEval>
              <ml:apply><ml:plus/><ml:id>x</ml:id><ml:id>x</ml:id></ml:apply>
              <ml:command><ml:sequence>
                <ml:id>explicit</ml:id><ml:id>simplify</ml:id>
              </ml:sequence></ml:command>
              <ml:symResult><ml:id>2*x</ml:id></ml:symResult>
            </ml:symEval>
          </math>
        </region>
        <region region-id="1" top="10" left="0">
          <math>
            <ml:symEval>
              <ml:apply>
                <ml:equal/>
                <ml:apply><ml:mult/><ml:id>a</ml:id><ml:id>t</ml:id></ml:apply>
                <ml:id>b</ml:id>
              </ml:apply>
              <ml:command><ml:sequence>
                <ml:sequence><ml:id>explicit</ml:id><ml:id>solve</ml:id></ml:sequence>
                <ml:id>t</ml:id>
              </ml:sequence></ml:command>
            </ml:symEval>
          </math>
        </region>
        <region region-id="2" top="20" left="0">
          <math>
            <ml:symEval>
              <ml:apply>
                <ml:plus/>
                <ml:apply><ml:plus/><ml:id>x</ml:id><ml:id>y</ml:id></ml:apply>
                <ml:id>z</ml:id>
              </ml:apply>
              <ml:command><ml:sequence>
                <ml:sequence>
                  <ml:id>substitute</ml:id>
                  <ml:apply><ml:equal/><ml:id>x</ml:id><ml:real>1</ml:real></ml:apply>
                </ml:sequence>
                <ml:apply><ml:equal/><ml:id>y</ml:id><ml:real>2</ml:real></ml:apply>
              </ml:sequence></ml:command>
            </ml:symEval>
          </math>
        </region>
        <region region-id="3" top="30" left="0">
          <math>
            <ml:symEval>
              <ml:apply><ml:plus/><ml:id>a</ml:id><ml:id>b</ml:id></ml:apply>
              <ml:command><ml:sequence>
                <ml:sequence>
                  <ml:sequence><ml:id>explicit</ml:id><ml:id>a</ml:id></ml:sequence>
                  <ml:id>b</ml:id>
                </ml:sequence>
                <ml:id>d</ml:id>
              </ml:sequence></ml:command>
            </ml:symEval>
          </math>
        </region>
        <region region-id="4" top="40" left="0">
          <math>
            <ml:symEval>
              <ml:apply><ml:pow/><ml:id>x</ml:id><ml:real>2</ml:real></ml:apply>
              <ml:command><ml:id>expand</ml:id></ml:command>
              <ml:command><ml:sequence><ml:id>float</ml:id><ml:real>4</ml:real></ml:sequence></ml:command>
              <ml:command><ml:placeholder/></ml:command>
            </ml:symEval>
          </math>
        </region>
        "#,
    );

    assert_eq!(
        symbolic_keywords(math(&ws, 0)),
        &[SymbolicKeyword {
            name: "explicit".into(),
            arguments: vec![Expr::Ident("simplify".into())],
        }]
    );
    let result = evaluate_symbolic(
        math(&ws, 0).expr(),
        symbolic_keywords(math(&ws, 0)),
        &SymbolicSeeds::default(),
    )
    .expect("simplify after explicit");
    assert_eq!(result.worksheet_text(), "2*x");

    assert_eq!(
        symbolic_keywords(math(&ws, 1)),
        &[SymbolicKeyword {
            name: "explicit".into(),
            arguments: vec![Expr::Ident("solve".into()), Expr::Ident("t".into())],
        }]
    );
    let result = evaluate_symbolic(
        math(&ws, 1).expr(),
        symbolic_keywords(math(&ws, 1)),
        &SymbolicSeeds::default(),
    )
    .expect("solve after explicit");
    assert_eq!(result.worksheet_text(), "b/a");

    assert_eq!(
        symbolic_keywords(math(&ws, 2)),
        &[SymbolicKeyword {
            name: "substitute".into(),
            arguments: vec![
                Expr::Compare {
                    op: CompareOp::Eq,
                    lhs: Box::new(Expr::Ident("x".into())),
                    rhs: Box::new(Expr::Number(1.0)),
                },
                Expr::Compare {
                    op: CompareOp::Eq,
                    lhs: Box::new(Expr::Ident("y".into())),
                    rhs: Box::new(Expr::Number(2.0)),
                },
            ],
        }]
    );
    let result = evaluate_symbolic(
        math(&ws, 2).expr(),
        symbolic_keywords(math(&ws, 2)),
        &SymbolicSeeds::default(),
    )
    .expect("multi-argument substitute");
    assert_eq!(result.worksheet_text(), "z + 3");

    assert_eq!(
        symbolic_keywords(math(&ws, 3)),
        &[SymbolicKeyword {
            name: "explicit".into(),
            arguments: vec![
                Expr::Ident("a".into()),
                Expr::Ident("b".into()),
                Expr::Ident("d".into()),
            ],
        }]
    );

    assert_eq!(
        symbolic_keywords(math(&ws, 4)),
        &[
            SymbolicKeyword {
                name: "expand".into(),
                arguments: Vec::new(),
            },
            SymbolicKeyword {
                name: "float".into(),
                arguments: vec![Expr::Number(4.0)],
            },
        ]
    );

    // Imported keyword stacks survive canonical `.mcrab` serialization and
    // still evaluate after reload.
    let restored = round_trip(&ws);
    assert_eq!(restored, ws);
    let result = evaluate_symbolic(
        math(&restored, 0).expr(),
        symbolic_keywords(math(&restored, 0)),
        &SymbolicSeeds::default(),
    )
    .expect("reloaded keywords evaluate");
    assert_eq!(result.worksheet_text(), "2*x");
}

#[test]
fn bare_and_disabled_math_regions_are_display_only() {
    let ws = parse_regions(
        r#"
        <region region-id="0" top="0" left="0">
          <math><ml:define><ml:id>x</ml:id><ml:real>2</ml:real></ml:define></math>
        </region>
        <region region-id="1" top="10" left="0">
          <math><ml:eval><ml:apply><ml:plus/><ml:id>x</ml:id><ml:real>3</ml:real></ml:apply></ml:eval></math>
        </region>
        <region region-id="2" top="20" left="0">
          <math><ml:id>M</ml:id></math>
        </region>
        <region region-id="3" top="30" left="0">
          <math>
            <ml:apply>
              <ml:equal/>
              <ml:id>W</ml:id>
              <ml:apply><ml:mult/><ml:id>M</ml:id><ml:id>g</ml:id></ml:apply>
            </ml:apply>
          </math>
        </region>
        <region region-id="4" top="40" left="0">
          <math><ml:apply><ml:mult/><ml:id>x</ml:id><ml:real>3</ml:real></ml:apply></math>
        </region>
        <region region-id="5" top="50" left="0" disable-calculation="true">
          <math><ml:eval><ml:apply><ml:plus/><ml:id>missing</ml:id><ml:real>1</ml:real></ml:apply></ml:eval></math>
        </region>
        <region region-id="6" top="60" left="0" disable-calc="true">
          <math><ml:define><ml:id>y</ml:id><ml:real>4</ml:real></ml:define></math>
        </region>
        "#,
    );

    assert!(!ws.regions()[0].disable_calc);
    assert!(!ws.regions()[1].disable_calc);
    for index in [2, 3, 4, 5, 6] {
        assert!(ws.regions()[index].disable_calc, "region {index}");
    }

    // The AST is still preserved for rendering/editing.
    assert!(matches!(
        math(&ws, 2),
        Statement::Evaluate(Expr::Ident(name)) if name == "M"
    ));
    assert!(matches!(
        math(&ws, 3),
        Statement::Evaluate(Expr::Compare {
            op: CompareOp::Eq,
            ..
        })
    ));
    assert!(matches!(
        math(&ws, 6),
        Statement::Define { name, .. } if name == "y"
    ));

    // Disabled regions still export their formula, without an evaluation error.
    let html = worksheet_to_html(&ws);
    let rtf = worksheet_to_rtf(&ws);
    assert!(html.contains("<mi>M</mi>"));
    assert!(html.contains("<mi>W</mi>"));
    assert!(!html.contains("undefined"));
    assert!(!rtf.contains("undefined"));

    let restored = round_trip(&ws);
    assert_eq!(restored, ws);

    // Disabled state propagates to area children.
    let nested = parse_regions(
        r#"
        <region region-id="0" top="0" left="0" disable-calc="true">
          <Area IsBorderVisible="true">
            <regions>
              <region region-id="1" top="10" left="0">
                <math><ml:eval><ml:id>missing</ml:id></ml:eval></math>
              </region>
            </regions>
          </Area>
        </region>
        "#,
    );
    let ids = nested.disabled_region_ids();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&nested.regions()[0].id));
    let RegionKind::Area(area) = &nested.regions()[0].kind else {
        panic!("expected area, got {:?}", nested.regions()[0].kind);
    };
    assert!(ids.contains(&area.children[0].id));
}

#[test]
fn inline_bare_math_in_text_is_display_only_while_inline_eval_calculates() {
    let ws = parse_regions(
        r#"
        <region region-id="0" top="0" left="0">
          <text>
            <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <Paragraph><Run FontWeight="Bold">Symbols: </Run><Run>W = M g and</Run></Paragraph>
            </FlowDocument>
            <regions>
              <region region-id="1">
                <math><ml:id>M</ml:id></math>
              </region>
              <region region-id="2">
                <math><ml:eval><ml:apply><ml:plus/><ml:real>1</ml:real><ml:real>2</ml:real></ml:apply></ml:eval></math>
              </region>
            </regions>
          </text>
        </region>
        "#,
    );
    let RegionKind::RichText(document) = &ws.regions()[0].kind else {
        panic!("expected rich text, got {:?}", ws.regions()[0].kind);
    };
    let embedded: Vec<_> = document.embedded_math().collect();
    assert_eq!(embedded.len(), 2);
    assert!(embedded[0].display_only);
    assert!(!embedded[1].display_only);

    // Only the explicit evaluation is part of the evaluation stream.
    let items = ws.evaluation_order_math();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id(), embedded[1].id);

    let restored = round_trip(&ws);
    assert_eq!(restored, ws);

    let html = worksheet_to_html(&ws);
    let rtf = worksheet_to_rtf(&ws);
    assert!(html.contains("<mi>M</mi>"));
    assert!(html.contains("<span class=\"result\"> = 3</span>"));
    assert!(rtf.starts_with("{\\rtf1"));
}

#[test]
fn expression_placeholder_only_math_region_is_not_an_import_error() {
    let error = read_mcdx_bytes(&mcdx_with_xml(&worksheet_xml(
        "<region><math><ml:placeholder/></math></region>",
    )));
    assert!(!matches!(error, Err(McdxError::Unsupported { .. })));
    assert!(error.is_ok());
}
