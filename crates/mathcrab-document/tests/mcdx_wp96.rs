//! WP-96 `.mcdx` import parity: XAML subscripts, placeholder summations,
//! input tables in the evaluation stream, cached Excel outputs, and global
//! definition ordering.

use std::io::{Cursor, Write};

use mathcrab_core::{Environment, Expr, FormatOptions, Number, Statement, Value, format_value};
use mathcrab_document::mcdx::{McdxWarningKind, read_mcdx_bytes_with_report};
use mathcrab_document::{Position, ReadingOrderItem, RegionKind, TableColumn, Worksheet};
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

fn mcdx_with_files(files: &[(&str, &[u8])]) -> Vec<u8> {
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
        for (name, bytes) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

fn parse_regions(regions: &str) -> Worksheet {
    let xml = worksheet_xml(regions);
    read_mcdx_bytes_with_report(&mcdx_with_files(&[(
        "mathcad/worksheet.xml",
        xml.as_bytes(),
    )]))
    .expect("worksheet should import")
    .worksheet
}

fn eval_ordered(worksheet: &Worksheet) -> Environment {
    let mut env = Environment::new();
    for item in worksheet.evaluation_order_math() {
        env.exec(item.statement()).expect("evaluation item");
    }
    env
}

#[test]
fn xaml_subscripts_keep_if_out_of_function_names() {
    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <math>
            <ml:define>
              <ml:function>
                <ml:id><x:Span>I<pw:Subscript>f</pw:Subscript></x:Span></ml:id>
                <ml:boundVars><ml:id>n</ml:id></ml:boundVars>
              </ml:function>
              <ml:apply><ml:plus/><ml:id>n</ml:id><ml:real>1</ml:real></ml:apply>
            </ml:define>
          </math>
        </region>
        <region top="10" left="0">
          <math>
            <ml:eval>
              <ml:apply>
                <ml:id><x:Span>I<pw:Subscript>f</pw:Subscript></x:Span></ml:id>
                <ml:real>2</ml:real>
              </ml:apply>
            </ml:eval>
          </math>
        </region>
        "#,
    );
    let RegionKind::Math(Statement::DefineFunction { name, .. }) = &ws.regions()[0].kind else {
        panic!("expected function definition");
    };
    assert_eq!(name, "I_f");
    let env = eval_ordered(&ws);
    let value = env.eval(&Expr::Call {
        name: "I_f".into(),
        args: vec![Expr::Number(2.0)],
    });
    assert_eq!(
        format_value(&value.unwrap(), &FormatOptions::default()),
        "3"
    );
}

#[test]
fn placeholder_summations_import_as_range_and_vector_sums() {
    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <math><ml:define><ml:id>i</ml:id><ml:range><ml:real>1</ml:real><ml:real>3</ml:real></ml:range></ml:define></math>
        </region>
        <region top="10" left="0">
          <math><ml:define><ml:id>v</ml:id><ml:matrix rows="3" cols="1"><ml:real>2</ml:real><ml:real>4</ml:real><ml:real>6</ml:real></ml:matrix></ml:define></math>
        </region>
        <region top="20" left="0">
          <math>
            <ml:define><ml:id>range_sum</ml:id>
              <ml:apply><ml:summation/>
                <ml:lambda><ml:boundVars><ml:id>i</ml:id></ml:boundVars><ml:id>i</ml:id></ml:lambda>
                <ml:upperBound><ml:placeholder/></ml:upperBound>
              </ml:apply>
            </ml:define>
          </math>
        </region>
        <region top="30" left="0">
          <math>
            <ml:define><ml:id>vector_sum</ml:id>
              <ml:apply><ml:summation/>
                <ml:lambda><ml:boundVars><ml:placeholder/></ml:boundVars><ml:id>v</ml:id></ml:lambda>
                <ml:upperBound><ml:placeholder/></ml:upperBound>
              </ml:apply>
            </ml:define>
          </math>
        </region>
        "#,
    );
    assert!(!ws.regions()[2].disable_calc);
    assert!(!ws.regions()[3].disable_calc);
    let env = eval_ordered(&ws);
    assert_eq!(
        format_value(env.get("range_sum").unwrap(), &FormatOptions::default()),
        "6"
    );
    assert_eq!(
        format_value(env.get("vector_sum").unwrap(), &FormatOptions::default()),
        "12"
    );
}

#[test]
fn spec_table_columns_import_units_and_evaluate_as_definitions() {
    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <spec-table>
            <math><ml:define><ml:id>a</ml:id><ml:apply><ml:scale/><ml:matrix rows="2" cols="1"><ml:real>1</ml:real><ml:real>2</ml:real></ml:matrix><ml:id labels="UNIT">m</ml:id></ml:apply></ml:define></math>
            <math><ml:define><ml:id>b</ml:id><ml:apply><ml:scale/><ml:matrix rows="2" cols="1"><ml:real>3</ml:real><ml:real>4</ml:real></ml:matrix><ml:placeholder/></ml:apply></ml:define></math>
          </spec-table>
        </region>
        <region top="10" left="0">
          <math><ml:eval><ml:id>b</ml:id></ml:eval></math>
        </region>
        "#,
    );
    let RegionKind::Table(table) = &ws.regions()[0].kind else {
        panic!("expected table");
    };
    assert_eq!(
        table.columns,
        vec![
            TableColumn {
                name: "a".into(),
                unit: Some("m".into()),
            },
            TableColumn {
                name: "b".into(),
                unit: None,
            },
        ]
    );
    assert_eq!(table.rows, vec![vec![1.0, 3.0], vec![2.0, 4.0]]);

    let items = ws.evaluation_order_math();
    assert!(matches!(
        items[0],
        ReadingOrderItem::TableColumn { column: 0, .. }
    ));
    assert!(matches!(
        items[1],
        ReadingOrderItem::TableColumn { column: 1, .. }
    ));
    let mut env = Environment::new();
    for item in &items {
        env.exec(item.statement()).expect("table definition");
    }
    let Value::Vector(values) = env.get("a").unwrap() else {
        panic!("expected vector column");
    };
    assert_eq!(values.len(), 2);
    assert_eq!(
        format_value(env.get("b").unwrap(), &FormatOptions::default()),
        "[3, 4]"
    );
}

#[test]
fn excel_component_cached_outputs_become_constant_definitions() {
    let xml = worksheet_xml(
        r#"
        <region top="0" left="0">
          <excelComponent resultRef="1">
            <regions>
              <region region-id="2" top="10" left="5">
                <math resultRef="0">
                  <ml:define>
                    <ml:id>output1</ml:id>
                    <ml:apply>
                      <ml:indexer/>
                      <ml:id>excel</ml:id>
                      <ml:str>A2:A4</ml:str>
                    </ml:apply>
                  </ml:define>
                </math>
              </region>
            </regions>
          </excelComponent>
        </region>
        <region top="20" left="0">
          <math><ml:eval><ml:apply><ml:indexer/><ml:id>output1</ml:id><ml:real>1</ml:real></ml:apply></ml:eval></math>
        </region>
        "#,
    );
    let result_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<resultsList xmlns="http://schemas.mathsoft.com/result10"
             xmlns:ml="http://schemas.mathsoft.com/math50">
  <resultData result-id="0"><ml:result><ml:matrix rows="3" cols="1"><ml:real>10</ml:real><ml:real>20</ml:real><ml:real>30</ml:real></ml:matrix></ml:result></resultData>
</resultsList>"#;
    let report = read_mcdx_bytes_with_report(&mcdx_with_files(&[
        ("mathcad/worksheet.xml", xml.as_bytes()),
        ("mathcad/result.xml", result_xml.as_bytes()),
    ]))
    .expect("import cached Excel output");
    assert_eq!(report.worksheet.regions().len(), 2);
    assert!(report.warnings.iter().any(|warning| {
        warning.kind == McdxWarningKind::Approximated
            && warning.element == "excelComponent"
            && warning.message.contains("output1")
    }));
    let RegionKind::Math(Statement::Define { name, expr }) = &report.worksheet.regions()[0].kind
    else {
        panic!("expected synthetic constant definition");
    };
    assert_eq!(name, "output1");
    assert_eq!(
        expr,
        &Expr::Matrix {
            rows: 3,
            cols: 1,
            data: vec![Expr::Number(10.0), Expr::Number(20.0), Expr::Number(30.0)],
        }
    );
    let items = report.worksheet.evaluation_order_math();
    let mut env = Environment::new();
    for item in &items {
        env.exec(item.statement())
            .expect("cached output evaluation");
    }
    let value = env.eval(&Expr::Index {
        target: Box::new(Expr::Ident("output1".into())),
        indices: vec![Expr::Number(1.0)],
    });
    assert_eq!(
        format_value(&value.unwrap(), &FormatOptions::default()),
        "20"
    );
}

#[test]
fn global_definitions_are_evaluated_before_earlier_regions() {
    let mut ws = Worksheet::new("global order");
    ws.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Ident("g".into()))),
    );
    ws.add(
        Position { x: 0.0, y: 100.0 },
        RegionKind::Math(Statement::GlobalDefine {
            name: "g".into(),
            expr: Expr::Number(7.0),
        }),
    );
    let items = ws.evaluation_order_math();
    assert!(matches!(
        items[0].statement(),
        Statement::GlobalDefine { .. }
    ));
    let mut env = Environment::new();
    let mut values = Vec::new();
    for item in &items {
        values.push(env.exec(item.statement()).unwrap());
    }
    assert_eq!(values.len(), 2);
    assert!(matches!(
        values[0],
        Value::Number(Number::Real(value)) if (value - 7.0).abs() < 1e-12
    ));
}
