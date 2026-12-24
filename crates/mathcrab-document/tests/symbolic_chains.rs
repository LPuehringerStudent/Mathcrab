//! Symbolic evaluations on definitions, chained numeric evaluations and the
//! prime derivative, from source text to files and exports.

use std::io::{Cursor, Write};

use mathcrab_core::{Environment, FormatOptions, NumericEval, Statement, format_value};
use mathcrab_document::mcdx::read_mcdx_bytes;
use mathcrab_document::symbolic::SymbolicSeeds;
use mathcrab_document::{
    Position, RegionKind, Worksheet, from_mcrab_str, to_mcrab_string, worksheet_to_html,
    worksheet_to_rtf,
};
use mathcrab_parser::parse_statement;

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|error| panic!("{source}: {error}"))
}

/// Run a worksheet; the result of every line is its symbolic text and its
/// value, as far as it has them.
fn run(lines: &[&str]) -> Vec<(Option<String>, Option<String>)> {
    let mut seeds = SymbolicSeeds::default();
    let mut env = Environment::new();
    lines
        .iter()
        .map(|line| {
            let statement = parse(line);
            let resolved = seeds.resolve(&statement);
            seeds.define_resolved(&statement, &resolved);
            let value = env.exec(&resolved.statement).ok();
            (
                resolved.symbolic_text().map(|text| {
                    text.unwrap_or_else(|error| panic!("{line}: symbolic error {error}"))
                }),
                value.map(|value| format_value(&value, &FormatOptions::default())),
            )
        })
        .collect()
}

fn symbolic(lines: &[&str]) -> String {
    run(lines).pop().unwrap().0.expect("a symbolic result")
}

fn numeric(lines: &[&str]) -> String {
    run(lines).pop().unwrap().1.expect("a value")
}

#[test]
fn arrows_attach_to_every_kind_of_statement() {
    for (source, defined, keywords, chained) in [
        ("f(x) := x →", Some("f"), 0, false),
        ("f(x) := x^2 -> expand", Some("f"), 1, false),
        ("a := (x+1)^2 → expand", Some("a"), 1, false),
        ("x ≡ 2 + 3 →", Some("x"), 0, false),
        ("x^2 → =", None, 0, true),
        ("(x+1)^3 -> expand =", None, 1, true),
        ("a := (2+1)^2 → expand =", Some("a"), 1, true),
        ("f(x) := x^2 → simplify → factor =", Some("f"), 2, true),
    ] {
        let statement = parse(source);
        assert!(
            matches!(statement, Statement::SymbolicChain { .. }),
            "{source}: {statement:?}"
        );
        assert_eq!(statement.defined_name(), defined, "{source}");
        assert_eq!(
            statement.symbolic().unwrap().keywords.len(),
            keywords,
            "{source}"
        );
        assert_eq!(statement.chained_numeric().is_some(), chained, "{source}");
    }
    assert!(matches!(parse("x →"), Statement::SymbolicEval { .. }));
}

#[test]
fn a_chained_evaluation_keeps_its_unit() {
    let statement = parse("2500*m → = km");
    assert_eq!(
        statement
            .chained_numeric()
            .and_then(NumericEval::unit_text)
            .as_deref(),
        Some("km")
    );
    // The equals sign of a keyword argument is not a numeric evaluation.
    let statement = parse("a := x^2 → substitute, x = 3");
    assert_eq!(statement.chained_numeric(), None);
    assert_eq!(statement.symbolic().unwrap().keywords[0].arguments.len(), 1);
}

#[test]
fn definitions_bind_their_symbolic_result() {
    assert_eq!(symbolic(&["a := (x+1)^2 → expand"]), "x^2 + 2*x + 1");
    assert_eq!(symbolic(&["f(x) := x →"]), "x");
    assert_eq!(numeric(&["x ≡ 2 + 3 →", "x"]), "5");
    assert_eq!(
        numeric(&["f(x) := diff(x^3, x) →", "f(2)"]),
        "12",
        "the function is the derivative, not the entered operator"
    );
    // Later evaluations see the result, symbolically and numerically.
    assert_eq!(symbolic(&["a := (x+1)^2 → expand", "a - x^2 →"]), "2*x + 1");
    assert_eq!(
        symbolic(&["f(x) := (x+1)^2 → expand", "f(y) →"]),
        "y^2 + 2*y + 1"
    );
    assert_eq!(numeric(&["a := 1/3 + 1/6 →", "4*a"]), "2");
    // `solve, x` binds something the entered expression cannot.
    assert_eq!(numeric(&["r := 2*x + 6 → solve, x", "r^2"]), "9");
}

#[test]
fn a_failing_symbolic_evaluation_keeps_the_entered_expression() {
    let mut env = Environment::new();
    let resolved = SymbolicSeeds::default().resolve(&parse("a := 2 + 3 → nonsense"));
    assert!(matches!(resolved.symbolic_text(), Some(Err(_))));
    env.exec(&resolved.statement).unwrap();
    assert_eq!(
        format_value(&env.exec(&parse("2*a")).unwrap(), &FormatOptions::default()),
        "10"
    );
}

#[test]
fn a_parameter_hides_an_outer_definition() {
    assert_eq!(
        symbolic(&["x := 3 →", "f(x) := x^2 + x →"]),
        "x^2 + x",
        "the outer x is another variable"
    );
}

#[test]
fn prime_is_the_derivative_of_a_defined_function() {
    let prime = "′";
    let first = format!("f{prime}(2)");
    let second = format!("f{prime}{prime}(2)");
    assert_eq!(numeric(&["f(x) := x^3", &first]), "12");
    assert_eq!(numeric(&["f(x) := x^3", &second]), "12");
    assert_eq!(numeric(&["f(x) := x^4", &second]), "48");
    let first = format!("f{prime}(x) →");
    let second = format!("f{prime}{prime}(x) →");
    assert_eq!(symbolic(&["f(x) := x^3", &first]), "3*x^2");
    assert_eq!(symbolic(&["f(x) := x^3", &second]), "6*x");
    let argument = format!("f{prime}(2*y) →");
    assert_eq!(symbolic(&["f(x) := x^3", &argument]), "12*y^2");
    let definition = format!("g(t) := f{prime}(t) + 1 →");
    assert_eq!(symbolic(&["f(x) := x^3", &definition]), "3*t^2 + 1");
    // Inside other expressions, programs and element by element.
    let inner = format!("2*f{prime}(1) + 1");
    assert_eq!(numeric(&["f(x) := x^3", &inner]), "7");
    let user = format!("g(t) := f{prime}(t)");
    assert_eq!(numeric(&["f(x) := x^3", &user, "g(2)"]), "12");
    let sum = format!("sum(f{prime}(k), k, 1, 3)");
    assert_eq!(numeric(&["f(x) := x^3", &sum]), "42");
    let vectorized = format!("vectorize(f{prime}([1, 2, 3]))");
    assert_eq!(numeric(&["f(x) := x^3", &vectorized]), "[3, 12, 27]");
    let area = format!("int(f{prime}(x), x, 0, 2)");
    assert_eq!(numeric(&["f(x) := x^3", &area]), "8");
    let program = format!("{{y <- f{prime}(2); y + 1}}");
    assert_eq!(numeric(&["f(x) := x^3", &program]), "13");
    let builtin = format!("sin{prime}(0)");
    assert_eq!(numeric(&[&builtin]), "1");
}

#[test]
fn defined_primed_names_keep_their_meaning() {
    assert_eq!(numeric(&["f(x) := x^3", "f' := 5", "f'"]), "5");
    assert_eq!(numeric(&["f(x) := x^3", "f'(x) := x^2", "f'(3)"]), "9");
    assert_eq!(symbolic(&["f(x) := x^3", "f'(x) := x^2", "f'(x) →"]), "x^2");
    // The operator still differentiates `f`.
    assert_eq!(numeric(&["f(x) := x^3", "f' := 5", "f′(2)"]), "12");
    // `x'` and `y''` are ordinary variables.
    assert_eq!(numeric(&["x' := 4", "y'' := x' + 1", "y''"]), "5");
}

#[test]
fn a_typed_apostrophe_never_differentiates() {
    let mut env = Environment::new();
    env.exec(&parse("f(x) := x^3")).unwrap();
    for source in ["f'", "f'(2)", "f''(2)", "sin'(0)", "vectorize(f'([1, 2]))"] {
        assert!(env.exec(&parse(source)).is_err(), "{source}");
    }
    let mut seeds = SymbolicSeeds::default();
    seeds.define(&parse("f(x) := x^3"));
    let shown = seeds.resolve(&parse("f'(x) →")).symbolic_text().unwrap();
    assert!(!shown.is_ok_and(|text| text.contains("x^2")));
    // Any meaning can be given to the name, and the operator applies to it too.
    assert_eq!(
        numeric(&["f(x) := x^3", "f'(a, b) := a + b", "f'(1, 2)"]),
        "3"
    );
    assert_eq!(numeric(&["f'(x) := x^2", "f'′(3)"]), "6");
}

#[test]
fn prime_needs_a_function_of_one_argument() {
    let mut env = Environment::new();
    env.exec(&parse("g(x, y) := x*y")).unwrap();
    assert!(env.exec(&parse("g′(1)")).is_err());
    assert!(env.exec(&parse("g′(1, 2)")).is_err());
    assert!(env.exec(&parse("h′(1)")).is_err());
    assert!(env.exec(&parse("h′")).is_err());
}

fn worksheet(lines: &[&str]) -> Worksheet {
    let mut worksheet = Worksheet::new("chains");
    for (index, line) in lines.iter().enumerate() {
        worksheet.add(
            Position {
                x: 72.0,
                y: 72.0 + 40.0 * index as f32,
            },
            RegionKind::Math(parse(line)),
        );
    }
    worksheet
}

const LINES: [&str; 8] = [
    "f(x) := x →",
    "a := (x+1)^2 → expand",
    "z ≡ 2 + 3 →",
    "(1/2 + 1/3) → =",
    "b := 1/2 + 1/4 → =",
    "2500*m → = km",
    "g(x) := x^3",
    "g′(x) →",
];

#[test]
fn mcrab_round_trips_chains() {
    let mut worksheet = worksheet(&LINES);
    let hidden = parse("c := y^2 →");
    let Statement::SymbolicChain {
        base,
        mut symbolic,
        numeric,
    } = hidden
    else {
        panic!("a chain");
    };
    symbolic.hide_lhs = true;
    symbolic.hide_keywords = true;
    worksheet.add(
        Position { x: 72.0, y: 600.0 },
        RegionKind::Math(base.with_symbolic(symbolic, numeric)),
    );
    let text = to_mcrab_string(&worksheet).unwrap();
    let read = from_mcrab_str(&text).unwrap();
    assert_eq!(read.regions(), worksheet.regions());
    assert_eq!(to_mcrab_string(&read).unwrap(), text);
}

#[test]
fn html_and_rtf_show_both_results() {
    let worksheet = worksheet(&LINES);
    let html = worksheet_to_html(&worksheet);
    let rtf = worksheet_to_rtf(&worksheet);
    assert!(html.contains("→"), "{html}");
    // 1/2 + 1/3 → 5/6 = 0.833…; 2500 m → = 2.5 km.
    for value in ["0.833", "0.75", "2.5"] {
        assert!(html.contains(value), "html lacks {value}: {html}");
        assert!(rtf.contains(value), "rtf lacks {value}: {rtf}");
    }
    assert!(!html.contains("result error"), "{html}");
    assert!(!rtf.contains("error"), "{rtf}");
}

fn import(regions: &str) -> Vec<Statement> {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
           xmlns:ml="http://schemas.mathsoft.com/math50"><regions>{regions}</regions></worksheet>"#
    );
    let mut cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(&mut cursor);
    let options = SimpleFileOptions::default();
    writer.start_file("[Content_Types].xml", options).unwrap();
    writer
        .write_all(
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#,
        )
        .unwrap();
    writer.start_file("mathcad/worksheet.xml", options).unwrap();
    writer.write_all(xml.as_bytes()).unwrap();
    writer.finish().unwrap();
    read_mcdx_bytes(&cursor.into_inner())
        .expect("import")
        .regions()
        .iter()
        .filter_map(|region| match &region.kind {
            RegionKind::Math(statement) => Some(statement.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn mcdx_imports_symbolic_definitions() {
    let square = "<ml:apply><ml:pow/><ml:id>x</ml:id><ml:real>2</ml:real></ml:apply>";
    let expand = "<ml:command><ml:id>expand</ml:id></ml:command>";
    let result = "<ml:symResult><ml:id>x</ml:id></ml:symResult>";
    let regions = format!(
        r#"
<region top="0" left="0"><math><ml:define><ml:id>a</ml:id>
  <ml:symEval>{square}{expand}{result}</ml:symEval></ml:define></math></region>
<region top="20" left="0"><math><ml:define>
  <ml:function><ml:id>f</ml:id><ml:boundVars><ml:id>x</ml:id></ml:boundVars></ml:function>
  <ml:symEval>{square}{result}</ml:symEval></ml:define></math></region>
<region top="40" left="0"><math><ml:eval>
  <ml:symEval>{square}{expand}{result}</ml:symEval></ml:eval></math></region>
<region top="60" left="0"><math><ml:define><ml:id>b</ml:id>
  <ml:eval><ml:symEval>{square}{result}</ml:symEval></ml:eval></ml:define></math></region>
"#
    );
    let imported = import(&regions);
    let expected = [
        "a := x^2 → expand",
        "f(x) := x^2 →",
        "x^2 → expand =",
        "b := x^2 → =",
    ];
    assert_eq!(imported.len(), expected.len(), "{imported:?}");
    for (statement, expected) in imported.iter().zip(expected) {
        assert_eq!(*statement, parse(expected), "{expected}");
    }
}
