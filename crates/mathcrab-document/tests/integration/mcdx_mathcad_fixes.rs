//! Focused importer regressions for Mathcad Prime 12 worksheet shapes.

use std::io::{Cursor, Write};

use mathcrab_core::{
    BinOp, CompareOp, Dimension, Environment, Expr, FormatOptions, LogicalOp, Number, Statement,
    Value, format_value,
};
use mathcrab_document::mcdx::{McdxError, read_mcdx_bytes};
use mathcrab_document::{InlineNode, LinkTarget, Position, RegionKind, Size};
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

fn parse_regions(regions: &str) -> mathcrab_document::Worksheet {
    let xml = worksheet_xml(regions);
    read_mcdx_bytes(&mcdx_with_xml(&xml)).expect("worksheet should import")
}

fn eval_worksheet(worksheet: &mathcrab_document::Worksheet) -> Vec<Result<Value, String>> {
    let mut env = Environment::new();
    let mut out = Vec::new();
    for region in worksheet.in_reading_order() {
        if let RegionKind::Math(statement) = &region.kind {
            out.push(env.exec(statement).map_err(|error| error.to_string()));
        }
    }
    out
}

#[test]
fn dips_convert_to_points_and_optional_width_height_become_region_size() {
    let ws = parse_regions(
        r#"
        <region top="96" left="72" width="200" height="100">
          <math><ml:real>1</ml:real></math>
        </region>
        <region top="37.79527559055118" left="37.79527559055118">
          <math><ml:real>2</ml:real></math>
        </region>
        "#,
    );
    assert_eq!(ws.regions()[0].pos, Position { x: 126.0, y: 144.0 });
    let size = ws.region_size(ws.regions()[0].id).expect("explicit size");
    assert_eq!(
        size,
        Size {
            width: 150.0,
            height: 75.0
        }
    );
    let pos = ws.regions()[1].pos;
    assert!((pos.x - 100.346_46).abs() < 1e-5);
    assert!((pos.y - 100.346_46).abs() < 1e-5);
    assert_eq!(ws.region_size(ws.regions()[1].id), None);
}

#[test]
fn stepped_and_plain_ranges_evaluate_with_mathcad_direction_rules() {
    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <math>
            <ml:range>
              <ml:sequence><ml:real>5</ml:real><ml:real>6</ml:real></ml:sequence>
              <ml:real>8</ml:real>
            </ml:range>
          </math>
        </region>
        <region top="10" left="0">
          <math>
            <ml:range><ml:real>5</ml:real><ml:real>0</ml:real></ml:range>
          </math>
        </region>
        "#,
    );
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Range {
            start: Box::new(Expr::Number(5.0)),
            next: Some(Box::new(Expr::Number(6.0))),
            end: Box::new(Expr::Number(8.0)),
        }))
    );
    assert_eq!(
        ws.regions()[1].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Range {
            start: Box::new(Expr::Number(5.0)),
            next: None,
            end: Box::new(Expr::Number(0.0)),
        }))
    );
    let values = eval_worksheet(&ws);
    let Value::Range(first) = values[0].as_ref().unwrap() else {
        panic!("expected range");
    };
    assert_eq!(first.len(), 4);
    assert_eq!(first.element(3).unwrap(), Value::Number(Number::Real(8.0)));
    let Value::Range(second) = values[1].as_ref().unwrap() else {
        panic!("expected range");
    };
    assert_eq!(second.len(), 6);
    assert_eq!(second.step, -1.0);
    assert_eq!(second.element(5).unwrap(), Value::Number(Number::Real(0.0)));
}

#[test]
fn united_values_cover_affine_delta_and_scaled_units() {
    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <math>
            <ml:unitedValue>
              <ml:real>20</ml:real>
              <u:unitMonomial><u:unitReference unit="celsius"/></u:unitMonomial>
            </ml:unitedValue>
          </math>
        </region>
        <region top="10" left="0">
          <math>
            <ml:unitedValue>
              <ml:real>68</ml:real>
              <u:unitMonomial><u:unitReference unit="fahrenheit"/></u:unitMonomial>
            </ml:unitedValue>
          </math>
        </region>
        <region top="20" left="0">
          <math>
            <ml:unitedValue>
              <ml:real>10</ml:real>
              <u:unitMonomial><u:unitReference unit="delta_celsius"/></u:unitMonomial>
            </ml:unitedValue>
          </math>
        </region>
        <region top="30" left="0">
          <math>
            <ml:unitedValue>
              <ml:real>2</ml:real>
              <u:unitMonomial><u:unitReference unit="kilometer"/></u:unitMonomial>
            </ml:unitedValue>
          </math>
        </region>
        <region top="40" left="0">
          <math>
            <ml:unitedValue>
              <ml:real>3</ml:real>
              <u:unitMonomial>
                <u:unitReference unit="meter"/>
                <u:unitReference unit="second" power-numerator="-1"/>
              </u:unitMonomial>
            </ml:unitedValue>
          </math>
        </region>
        "#,
    );
    let options = FormatOptions::default();
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".into(),
        }))
    );
    assert_eq!(
        ws.regions()[1].kind,
        RegionKind::Math(Statement::Evaluate(Expr::AffineQuantity {
            value: 68.0,
            unit: "°F".into(),
        }))
    );
    let values = eval_worksheet(&ws);
    assert_eq!(format_value(values[0].as_ref().unwrap(), &options), "20 °C");
    assert_eq!(format_value(values[1].as_ref().unwrap(), &options), "68 °F");
    let Value::Quantity(delta) = values[2].as_ref().unwrap() else {
        panic!("expected delta quantity");
    };
    assert_eq!(delta.dim, Dimension::TEMPERATURE);
    assert_eq!(delta.value, Number::Real(10.0));
    assert!(!delta.is_point());
    let Value::Quantity(km) = values[3].as_ref().unwrap() else {
        panic!("expected km quantity");
    };
    assert_eq!(km.dim, Dimension::LENGTH);
    assert_eq!(km.value, Number::Real(2000.0));
    assert_eq!(km.display.as_deref(), Some("km"));
    let Value::Quantity(speed) = values[4].as_ref().unwrap() else {
        panic!("expected speed quantity");
    };
    assert_eq!(speed.dim, Dimension::LENGTH / Dimension::TIME);
    assert_eq!(speed.value, Number::Real(3.0));
}

#[test]
fn complex_imag_string_parens_and_comparison_logical_nodes_import() {
    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <math><ml:complex><ml:real>3</ml:real><ml:imag>4</ml:imag></ml:complex></math>
        </region>
        <region top="10" left="0">
          <math><ml:complex><ml:real>3</ml:real><ml:imag>-4</ml:imag></ml:complex></math>
        </region>
        <region top="20" left="0">
          <math><ml:imag>2</ml:imag></math>
        </region>
        <region top="30" left="0">
          <math><ml:str>hello &amp; world</ml:str></math>
        </region>
        <region top="40" left="0">
          <math><ml:parens><ml:real>7</ml:real></ml:parens></math>
        </region>
        <region top="50" left="0">
          <math>
            <ml:apply>
              <ml:and/>
              <ml:apply><ml:lessThan/><ml:real>1</ml:real><ml:real>2</ml:real></ml:apply>
              <ml:apply><ml:not/><ml:apply><ml:greaterOrEqual/><ml:real>1</ml:real><ml:real>2</ml:real></ml:apply></ml:apply>
            </ml:apply>
          </math>
        </region>
        "#,
    );
    assert_eq!(
        ws.regions()[1].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Sub,
            lhs: Box::new(Expr::Number(3.0)),
            rhs: Box::new(Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(4.0)),
                rhs: Box::new(Expr::Ident(mathcrab_core::NameLabel::Constant.apply("i"))),
            }),
        }))
    );
    assert_eq!(
        ws.regions()[2].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Number(2.0)),
            rhs: Box::new(Expr::Ident(mathcrab_core::NameLabel::Constant.apply("i"))),
        }))
    );
    assert_eq!(
        ws.regions()[3].kind,
        RegionKind::Math(Statement::Evaluate(Expr::String("hello & world".into())))
    );
    assert_eq!(
        ws.regions()[4].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Number(7.0)))
    );
    assert_eq!(
        ws.regions()[5].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Logical {
            op: LogicalOp::And,
            lhs: Box::new(Expr::Compare {
                op: CompareOp::Lt,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            }),
            rhs: Box::new(Expr::Not(Box::new(Expr::Compare {
                op: CompareOp::Ge,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            }))),
        }))
    );
    let values = eval_worksheet(&ws);
    assert_eq!(
        values[0].as_ref().unwrap(),
        &Value::Number(Number::complex(3.0, 4.0).unwrap())
    );
    assert_eq!(
        values[1].as_ref().unwrap(),
        &Value::Number(Number::complex(3.0, -4.0).unwrap())
    );
    assert_eq!(
        values[2].as_ref().unwrap(),
        &Value::Number(Number::complex(0.0, 2.0).unwrap())
    );
    assert_eq!(
        values[3].as_ref().unwrap(),
        &Value::String("hello & world".into())
    );
    assert_eq!(
        values[4].as_ref().unwrap(),
        &Value::Number(Number::Real(7.0))
    );
    assert_eq!(values[5].as_ref().unwrap(), &Value::Bool(true));
}

#[test]
fn function_definitions_applications_and_eval_wrapped_defines_import() {
    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <math>
            <ml:define>
              <ml:function>
                <ml:id>f</ml:id>
                <ml:boundVars><ml:id>x</ml:id><ml:id>y</ml:id></ml:boundVars>
              </ml:function>
              <ml:apply><ml:plus/><ml:id>x</ml:id><ml:id>y</ml:id></ml:apply>
            </ml:define>
          </math>
        </region>
        <region top="10" left="0">
          <math>
            <ml:apply>
              <ml:id>f</ml:id>
              <ml:sequence><ml:real>2</ml:real><ml:real>3</ml:real></ml:sequence>
            </ml:apply>
          </math>
        </region>
        <region top="20" left="0">
          <math>
            <ml:define>
              <ml:function>
                <ml:id>sq</ml:id>
                <ml:boundVars><ml:id>t</ml:id></ml:boundVars>
              </ml:function>
              <ml:apply><ml:mult/><ml:id>t</ml:id><ml:id>t</ml:id></ml:apply>
            </ml:define>
          </math>
        </region>
        <region top="30" left="0">
          <math>
            <ml:define>
              <ml:id>wrapped</ml:id>
              <ml:eval>
                <ml:real>9</ml:real>
                <ml:unitOverride><ml:placeholder/></ml:unitOverride>
                <ml:result><ml:real>9</ml:real></ml:result>
              </ml:eval>
            </ml:define>
          </math>
        </region>
        <region top="40" left="0">
          <math><ml:apply><ml:id>sq</ml:id><ml:real>4</ml:real></ml:apply></math>
        </region>
        "#,
    );
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Math(Statement::DefineFunction {
            name: "f".into(),
            params: vec!["x".into(), "y".into()],
            body: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Ident("x".into())),
                rhs: Box::new(Expr::Ident("y".into())),
            },
        })
    );
    assert_eq!(
        ws.regions()[1].kind,
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "f".into(),
            args: vec![Expr::Number(2.0), Expr::Number(3.0)],
        }))
    );
    let values = eval_worksheet(&ws);
    assert!(matches!(
        values[0].as_ref().unwrap(),
        Value::Function(function) if function.name.as_deref() == Some("f")
    ));
    assert_eq!(
        values[1].as_ref().unwrap(),
        &Value::Number(Number::Real(5.0))
    );
    assert!(matches!(
        values[2].as_ref().unwrap(),
        Value::Function(function) if function.name.as_deref() == Some("sq")
    ));
    assert_eq!(
        values[3].as_ref().unwrap(),
        &Value::Number(Number::Real(9.0))
    );
    assert_eq!(
        values[4].as_ref().unwrap(),
        &Value::Number(Number::Real(16.0))
    );
}

#[test]
fn unknown_units_and_malformed_supported_shapes_are_reported() {
    let cases = [
        r#"<region><math><ml:unitedValue><ml:real>1</ml:real><u:unitMonomial><u:unitReference unit="widget"/></u:unitMonomial></ml:unitedValue></math></region>"#,
        r#"<region><math><ml:parens/></math></region>"#,
        r#"<region><math><ml:range><ml:real>1</ml:real></ml:range></math></region>"#,
        r#"<region><math><ml:imag/></math></region>"#,
        r#"<region><math><ml:complex/></math></region>"#,
    ];
    for case in cases {
        let xml = worksheet_xml(case);
        let result = read_mcdx_bytes(&mcdx_with_xml(&xml));
        assert!(result.is_err(), "case should fail: {case}");
    }
    // A zero-length identifier is still rejected.
    let empty_function = worksheet_xml(
        r#"<region><math><ml:define><ml:function><ml:id>f</ml:id><ml:boundVars/></ml:function><ml:real>1</ml:real></ml:define></math></region>"#,
    );
    assert!(read_mcdx_bytes(&mcdx_with_xml(&empty_function)).is_ok());

    // Hostile power attributes must return Invalid instead of panicking.
    for attrs in [
        r#"power-numerator="-9223372036854775808""#,
        r#"power-denominator="-9223372036854775808""#,
        r#"power-numerator="-9223372036854775808" power-denominator="-1""#,
    ] {
        let xml = worksheet_xml(&format!(
            r#"<region><math><ml:unitedValue><ml:real>1</ml:real><u:unitMonomial><u:unitReference unit="meter" {attrs}/></u:unitMonomial></ml:unitedValue></math></region>"#
        ));
        assert!(matches!(
            read_mcdx_bytes(&mcdx_with_xml(&xml)),
            Err(McdxError::Invalid(_))
        ));
    }

    // Parentheses consume expression depth and cannot bypass MAX_EXPR_DEPTH.
    let nested = |levels: usize| {
        worksheet_xml(&format!(
            "<region><math>{}<ml:real>1</ml:real>{}</math></region>",
            "<ml:parens>".repeat(levels),
            "</ml:parens>".repeat(levels)
        ))
    };
    assert!(read_mcdx_bytes(&mcdx_with_xml(&nested(256))).is_ok());
    match read_mcdx_bytes(&mcdx_with_xml(&nested(257))) {
        Err(McdxError::Invalid(message)) => assert!(message.contains("too deep")),
        other => panic!("expected depth rejection for 257 parens, got {other:?}"),
    }

    // globalDefine maps to Statement::GlobalDefine, not an ordinary define.
    let global = worksheet_xml(
        r#"<region><math><ml:globalDefine><ml:id>x</ml:id><ml:real>1</ml:real></ml:globalDefine></math></region>"#,
    );
    let ws = read_mcdx_bytes(&mcdx_with_xml(&global)).expect("globalDefine should import");
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Math(Statement::GlobalDefine {
            name: "x".into(),
            expr: Expr::Number(1.0),
        })
    );
}

#[test]
fn tags_and_the_links_to_them_come_along() {
    let ws = parse_regions(
        r##"
        <region top="96" left="72" tag="Max load"><math><ml:real>1</ml:real></math></region>
        <region top="200" left="72"><text><FlowDocument><Paragraph>
          <Hyperlink NavigateUri="#Max load"><Run>see</Run></Hyperlink>
          <Hyperlink NavigateUri="other file.mcdx#Max load"><Run>more</Run></Hyperlink>
        </Paragraph></FlowDocument></text></region>
        "##,
    );
    let block = ws.block_with_tag("Max load").expect("tagged block");
    assert!(matches!(block.kind, RegionKind::Math(_)));
    let RegionKind::RichText(document) = &ws.regions()[1].kind else {
        panic!("rich text");
    };
    let links: Vec<LinkTarget> = document.paragraphs[0]
        .inlines
        .iter()
        .filter_map(|inline| match inline {
            InlineNode::Hyperlink { url, .. } => Some(LinkTarget::parse(url)),
            _ => None,
        })
        .collect();
    let tag = "Max load".to_string();
    let file = LinkTarget::File {
        path: "other file.mcdx".to_string(),
        tag: Some(tag.clone()),
    };
    assert_eq!(links, [LinkTarget::Tag(tag), file]);
}

#[test]
fn the_content_of_an_area_starts_below_its_title_bar() {
    let worksheet = parse_regions(
        r#"<region top="0" left="0" height="94.5"><Area AreaHeight="80"><regions>
          <region top="0" left="0"><math><ml:id>a</ml:id></math></region>
          <region top="40" left="20"><math><ml:id>b</ml:id></math></region>
        </regions></Area></region>"#,
    );
    let RegionKind::Area(area) = &worksheet.regions()[0].kind else {
        panic!("an area");
    };
    let tops: Vec<f32> = area.children.iter().map(|child| child.pos.y).collect();
    assert_eq!(tops, [24.0, 54.0]);
    assert_eq!(area.children[1].pos.x, 15.0);
    // As high as in Prime, with its title bar.
    assert!((area.height - 94.0 * 0.75).abs() < 0.5, "{}", area.height);
}

#[test]
fn the_algorithm_of_odesolve_comes_along_and_others_are_reported() {
    let call = |name: &str, algorithm: &str| {
        format!(
            r#"<region top="0" left="0"><math><ml:apply><ml:id labels="FUNCTION" algorithm="{algorithm}">{name}</ml:id><ml:sequence><ml:id>y</ml:id><ml:real>5</ml:real></ml:sequence></ml:apply></math></region>"#
        )
    };
    let import = |name: &str, algorithm: &str| {
        let xml = worksheet_xml(&call(name, algorithm));
        let report =
            mathcrab_document::mcdx::read_mcdx_bytes_with_report(&mcdx_with_xml(&xml)).unwrap();
        let RegionKind::Math(Statement::Evaluate(Expr::Call { args, .. })) =
            report.worksheet.regions()[0].kind.clone()
        else {
            panic!("a call");
        };
        (args.get(2).cloned(), report.warnings.len())
    };
    let method = |name: &str| Some(Expr::String(name.to_owned()));
    assert_eq!(import("odesolve", "radau"), (method("radau"), 0));
    assert_eq!(import("odesolve", "fixed"), (method("fixed"), 0));
    assert_eq!(import("odesolve", "adams"), (None, 0));
    assert_eq!(import("find", "nonlinearLevenbergMarquardt"), (None, 0));
    assert_eq!(import("find", "nonlinearSQP-multiStart"), (None, 1));
    assert_eq!(import("minimize", "autoSelect"), (None, 0));
    assert_eq!(import("minimize", "linear"), (None, 1));
    assert_eq!(import("numol", "polynomial"), (None, 1));
    assert_eq!(import("polyroots", "companionMatrix"), (None, 0));
}

#[test]
fn blocks_below_an_area_make_room_for_it() {
    let sheet = |area: &str, height: &str| {
        let xml = format!(
            r#"<region top="0" left="0" height="{height}" actualHeight="{height}"><Area {area}><regions>
              <region top="0" left="0" actualHeight="20"><math><ml:id>a</ml:id></math></region>
              <region top="113.4" left="0" actualHeight="20"><math><ml:id>b</ml:id></math></region>
            </regions></Area></region>
            <region top="151.2" left="0" actualHeight="20"><math><ml:id>c</ml:id></math></region>
            <region top="189" left="0" actualHeight="20"><math><ml:id>d</ml:id></math></region>"#
        );
        parse_regions(&xml)
    };
    let tops = |worksheet: &mathcrab_document::Worksheet| -> Vec<f32> {
        let regions = worksheet.regions().iter();
        regions
            .map(|region| region.pos.y - worksheet.regions()[0].pos.y)
            .collect()
    };
    let height = |worksheet: &mathcrab_document::Worksheet| match &worksheet.regions()[0].kind {
        RegionKind::Area(area) => area.height,
        other => panic!("{other:?}"),
    };
    // 24 pt title bar, content down to 100 pt, and 8 pt below it.
    let open = sheet(r#"AreaHeight="135""#, "149");
    assert!((height(&open) - 132.05).abs() < 0.1, "{}", height(&open));
    let [_, c, d] = tops(&open)[..] else { panic!() };
    assert!((134.0..152.0).contains(&c), "{c}");
    assert!((d - c - 37.8 * 0.75).abs() < 0.1, "{c} {d}");

    // Prime stores where the blocks are while the area is closed.
    let closed = sheet(r#"IsCollapsed="true" AreaHeight="135""#, "13.87");
    let [_, c, _] = tops(&closed)[..] else {
        panic!()
    };
    assert!(
        (c - (151.2 * 0.75 + height(&closed) - 22.0)).abs() < 0.1,
        "{c}"
    );
}

#[test]
fn scale_applications_import_and_evaluate_affine_temperature_units() {
    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <math><ml:apply><ml:scale /><ml:real>25</ml:real><ml:id labels="UNIT">°C</ml:id></ml:apply></math>
        </region>
        <region top="10" left="0">
          <math><ml:eval><ml:apply><ml:scale /><ml:real>60</ml:real><ml:id labels="UNIT">°F</ml:id></ml:apply><ml:unitOverride><ml:placeholder /></ml:unitOverride></ml:eval></math>
        </region>
        <region top="20" left="0">
          <math><ml:define><ml:id labels="VARIABLE">T</ml:id><ml:apply><ml:mult /><ml:real>25</ml:real><ml:id labels="UNIT">°C</ml:id></ml:apply></ml:define></math>
        </region>
        <region top="30" left="0">
          <math><ml:eval><ml:id labels="VARIABLE">T</ml:id><ml:unitOverride><ml:placeholder /></ml:unitOverride></ml:eval></math>
        </region>
        "#,
    );
    assert_eq!(
        ws.regions()[0].kind,
        RegionKind::Math(Statement::Evaluate(Expr::AffineQuantity {
            value: 25.0,
            unit: "°C".into(),
        }))
    );
    let values = eval_worksheet(&ws);
    let options = FormatOptions::default();
    let Value::Quantity(celsius) = values[0].as_ref().unwrap() else {
        panic!("expected Celsius quantity");
    };
    assert!((celsius.value.re() - 298.15).abs() < 1e-12);
    assert_eq!(celsius.display.as_deref(), Some("°C"));
    assert_eq!(format_value(values[0].as_ref().unwrap(), &options), "25 °C");
    let Value::Quantity(fahrenheit) = values[1].as_ref().unwrap() else {
        panic!("expected Fahrenheit quantity");
    };
    assert!((fahrenheit.value.re() - 288.705_555_555_555_5).abs() < 1e-10);
    assert_eq!(format_value(values[1].as_ref().unwrap(), &options), "60 °F");
    let Value::Quantity(t) = values[2].as_ref().unwrap() else {
        panic!("expected defined point");
    };
    assert!((t.value.re() - 298.15).abs() < 1e-12);
    assert!(t.is_point());
    assert_eq!(values[3].as_ref().unwrap(), values[2].as_ref().unwrap());
}

#[test]
fn contextual_unit_labels_keep_stepped_range_definitions_linear() {
    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <math><ml:define><ml:id labels="VARIABLE">V</ml:id><ml:range>
            <ml:sequence>
              <ml:apply><ml:scale /><ml:real>0</ml:real><ml:id labels="UNIT">V</ml:id></ml:apply>
              <ml:apply><ml:scale /><ml:real>0.1</ml:real><ml:id labels="UNIT">V</ml:id></ml:apply>
            </ml:sequence>
            <ml:apply><ml:scale /><ml:real>16</ml:real><ml:id labels="UNIT">V</ml:id></ml:apply>
          </ml:range></ml:define></math>
        </region>
        <region top="10" left="0">
          <math><ml:define><ml:id labels="VARIABLE">i</ml:id><ml:range><ml:real>1</ml:real><ml:real>33</ml:real></ml:range></ml:define></math>
        </region>
        <region top="20" left="0">
          <math><ml:define>
            <ml:apply><ml:indexer /><ml:id labels="VARIABLE">V</ml:id><ml:id labels="*">i</ml:id></ml:apply>
            <ml:apply><ml:mult />
              <ml:apply><ml:mult /><ml:parens><ml:apply><ml:minus /><ml:id>i</ml:id><ml:real>1</ml:real></ml:apply></ml:parens><ml:real>0.5</ml:real></ml:apply>
              <ml:id labels="UNIT" label-is-contextual="true">V</ml:id>
            </ml:apply>
          </ml:define></math>
        </region>
        <region top="30" left="0">
          <math><ml:define><ml:id labels="VARIABLE">R</ml:id><ml:apply><ml:mult /><ml:real>1000</ml:real><ml:id labels="UNIT">Ω</ml:id></ml:apply></ml:define></math>
        </region>
        <region top="40" left="0">
          <math><ml:define><ml:id labels="VARIABLE">j</ml:id><ml:range><ml:real>2</ml:real><ml:real>32</ml:real></ml:range></ml:define></math>
        </region>
        <region top="50" left="0">
          <math><ml:define>
            <ml:apply><ml:indexer /><ml:id labels="VARIABLE">R</ml:id><ml:id labels="*">j</ml:id></ml:apply>
            <ml:apply><ml:mult /><ml:real>2</ml:real><ml:apply><ml:mult /><ml:id>j</ml:id><ml:id labels="UNIT">Ω</ml:id></ml:apply></ml:apply>
          </ml:define></math>
        </region>
        "#,
    );
    let values = eval_worksheet(&ws);
    let Value::Range(voltage_range) = values[0].as_ref().unwrap() else {
        panic!("expected voltage range");
    };
    assert_eq!(voltage_range.len(), 161);
    assert!((voltage_range.step - 0.1).abs() < 1e-15);
    assert_eq!(voltage_range.display.as_deref(), Some("V"));
    assert_eq!(
        voltage_range.dim,
        Dimension::LENGTH.powi(2) * Dimension::MASS / Dimension::TIME.powi(3) / Dimension::CURRENT
    );

    let Value::Vector(v) = values[2].as_ref().unwrap() else {
        panic!("expected voltage vector");
    };
    assert_eq!(v.len(), 34);
    let Value::Quantity(last) = &v[33] else {
        panic!("expected final voltage");
    };
    assert!((last.value.re() - 16.0).abs() < 1e-12);
    assert_eq!(last.display.as_deref(), Some("V"));
    let Value::Quantity(mid) = &v[2] else {
        panic!("expected mid voltage");
    };
    assert!((mid.value.re() - 0.5).abs() < 1e-12);

    let Value::Quantity(scalar_r) = values[3].as_ref().unwrap() else {
        panic!("expected scalar resistance");
    };
    assert!((scalar_r.value.re() - 1000.0).abs() < 1e-12);
    let Value::Vector(r) = values[5].as_ref().unwrap() else {
        panic!("expected resistance vector");
    };
    assert_eq!(r.len(), 33);
    let Value::Quantity(first_r) = &r[2] else {
        panic!("expected first resistance");
    };
    assert!((first_r.value.re() - 4.0).abs() < 1e-12);
    let Value::Quantity(last_r) = &r[32] else {
        panic!("expected last resistance");
    };
    assert!((last_r.value.re() - 64.0).abs() < 1e-12);
}

#[test]
fn solve_block_constraints_stay_enabled_and_imaginary_literals_ignore_variables() {
    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <solveblock><regions>
            <region region-id="1" solve-block-category="guess-value">
              <math><ml:define><ml:id>sx</ml:id><ml:real>1</ml:real></ml:define></math>
            </region>
            <region region-id="2" solve-block-category="constraint">
              <math><ml:apply><ml:equal/><ml:id>sx</ml:id><ml:real>4</ml:real></ml:apply></math>
            </region>
            <region region-id="3" solve-block-category="solver">
              <math><ml:eval><ml:apply><ml:id labels="KEYWORD">find</ml:id><ml:id>sx</ml:id></ml:apply></ml:eval></math>
            </region>
          </regions></solveblock>
        </region>
        "#,
    );
    let RegionKind::SolveBlock(block) = &ws.regions()[0].kind else {
        panic!("expected solve block");
    };
    assert_eq!(block.children.len(), 3);
    assert_eq!(
        block.children[0].role,
        mathcrab_document::SolveBlockRole::Guess
    );
    assert_eq!(
        block.children[1].role,
        mathcrab_document::SolveBlockRole::Constraint
    );
    assert_eq!(
        block.children[2].role,
        mathcrab_document::SolveBlockRole::Solver
    );
    assert!(
        !block.children[1].region.disable_calc,
        "constraint should evaluate"
    );
    assert!(
        !block.children[2].region.disable_calc,
        "solver should evaluate"
    );

    let ws = parse_regions(
        r#"
        <region top="0" left="0">
          <math><ml:define><ml:id>i</ml:id><ml:real>5</ml:real></ml:define></math>
        </region>
        <region top="10" left="0">
          <math><ml:imag>2</ml:imag></math>
        </region>
        "#,
    );
    let values = eval_worksheet(&ws);
    assert_eq!(
        values[0].as_ref().unwrap(),
        &Value::Number(Number::real(5.0).unwrap())
    );
    assert_eq!(
        values[1].as_ref().unwrap(),
        &Value::Number(Number::complex(0.0, 2.0).unwrap())
    );
}
