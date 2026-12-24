//! Names that differ only in their label are different names.

use mathcrab_core::{Environment, FormatOptions, NameLabel, Value, format_value};
use mathcrab_parser::parse_statement;

/// Replace `{unit}`, `{variable}`, … by the marks they stand for.
fn labelled(source: &str) -> String {
    let named = [
        ("{variable}", NameLabel::Variable),
        ("{unit}", NameLabel::Unit),
        ("{constant}", NameLabel::Constant),
        ("{function}", NameLabel::Function),
        ("{system}", NameLabel::System),
        ("{keyword}", NameLabel::Keyword),
    ];
    named
        .iter()
        .fold(source.to_string(), |source, (text, label)| {
            source.replace(text, &label.mark().to_string())
        })
}

fn run(lines: &[&str]) -> Result<Value, String> {
    let mut env = Environment::new();
    let mut last = Err("nothing to run".to_string());
    for line in lines {
        let source = labelled(line);
        let statement = parse_statement(&source).map_err(|error| format!("{line}: {error}"))?;
        last = env.exec(&statement).map_err(|error| error.to_string());
    }
    last
}

fn show(lines: &[&str]) -> String {
    match run(lines) {
        Ok(value) => format_value(&value, &FormatOptions::default()),
        Err(error) => error,
    }
}

#[test]
fn a_unit_stays_a_unit_beside_a_variable_of_the_same_name() {
    let mass = "m := 5*kg";
    assert_eq!(
        run(&[mass, "m * 10 * m{unit}/s^2"]),
        run(&["50 * kg*m/s^2"])
    );
    assert_eq!(run(&[mass, "m{variable}"]), run(&["5*kg"]));
    assert_eq!(run(&[mass, "m{unit}"]), run(&["m"]));
    assert_eq!(run(&["m{unit}"]), run(&["m"]));
    assert_eq!(run(&["e := 3", "e{constant}"]), run(&["e"]));
    assert_eq!(run(&["TOL{system}"]), run(&["TOL"]));
}

#[test]
fn a_variable_label_never_finds_a_unit() {
    assert!(show(&["m{variable}"]).contains("undefined"));
    assert!(show(&["e{variable} + 1"]).contains("undefined"));
    assert!(show(&["foo{unit}"]).contains("undefined"));
    assert!(show(&["sin{variable}(1)"]).contains("undefined"));
    assert!(!show(&["m{variable}"]).contains('\u{FE08}'));
}

#[test]
fn definitions_with_different_labels_exist_side_by_side() {
    let both = ["x{constant} := 1", "x{variable} := 2"];
    assert_eq!(show(&[both[0], both[1], "x{constant}"]), "1");
    assert_eq!(show(&[both[0], both[1], "x{variable}"]), "2");
    // Without a label the latest definition is meant.
    assert_eq!(show(&[both[0], both[1], "x"]), "2");
    assert_eq!(show(&[both[1], both[0], "x"]), "1");
    // A definition without a label is one of a variable.
    assert_eq!(show(&["x := 3", both[0], "x{variable}"]), "3");
    assert_eq!(show(&[both[0], "x := 3", "x{variable}"]), "3");
    assert_eq!(show(&[both[0], "x := 3", "x{constant}"]), "1");
    assert!(show(&[both[0], "x{variable}"]).contains("undefined"));
}

#[test]
fn functions_see_labelled_names() {
    let f = "f(m) := m * 2*m{unit}";
    assert_eq!(run(&[f, "f(3)"]), run(&["6*m"]));
    assert_eq!(show(&["f(x{variable}) := x + 1", "f(3)"]), "4");
    assert_eq!(show(&["f(x) := x{variable} + 1", "f(3)"]), "4");
    assert_eq!(show(&["a := 2", "f(x) := x*a{variable}", "f(3)"]), "6");
    assert_eq!(
        show(&[
            "a := 2",
            "a{constant} := 7",
            "f(x) := x*a{variable}",
            "f(3)"
        ]),
        "6"
    );
    assert_eq!(show(&["f(x) := x + 1", "f{function}(3)"]), "4");
    assert_eq!(show(&["f{function}(x) := x + 1", "f(3)"]), "4");
    let factorial = "f{function}(n) := if(n < 2, 1, n*f(n - 1))";
    assert_eq!(show(&[factorial, "f(5)"]), "120");
    let factorial = "f(n) := if(n < 2, 1, n*f{function}(n - 1))";
    assert_eq!(show(&[factorial, "f(5)"]), "120");
    assert_eq!(show(&["max := 3", "max{function}(1, 2)"]), "2");
    assert_eq!(show(&["sqrt{function}(16)"]), "4");
}

#[test]
fn settings_can_be_defined_with_a_label() {
    let lines = ["ORIGIN{system} := 1", "v := [4, 5, 6]", "v[1]"];
    assert_eq!(show(&lines), "4");
}

#[test]
fn a_labelled_temperature_unit_still_belongs_to_its_number() {
    assert_eq!(run(&["20 °C{unit}"]), run(&["20 °C"]));
    assert_eq!(show(&["if{keyword}(1 < 2, 3, 4)"]), "3");
}
