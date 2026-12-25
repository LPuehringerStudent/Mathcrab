//! End-to-end parser regressions for Mathcad Prime 12 source behavior.

use mathcrab_core::{Environment, FormatOptions, Value, ValueError, format_value};
use mathcrab_parser::{ParseError, parse_statement};

fn run_lines(lines: &[&str]) -> Result<String, ValueError> {
    let mut env = Environment::new();
    let mut last = None;
    for line in lines {
        last = Some(env.exec(&parse_statement(line).expect("parse statement"))?);
    }
    Ok(format_value(&last.unwrap(), &FormatOptions::default()))
}

fn parse_error(lines: &[&str]) -> Result<String, String> {
    let mut env = Environment::new();
    let mut last = None;
    for line in lines {
        let statement = parse_statement(line)
            .map_err(|ParseError { pos, message }| format!("parse error at {pos}: {message}"))?;
        let value = env.exec(&statement).map_err(|error| error.to_string())?;
        last = Some(value);
    }
    Ok(format_value(&last.unwrap(), &FormatOptions::default()))
}

#[test]
fn delta_temperature_unicode_aliases_and_rankine_parse_and_evaluate() {
    assert_eq!(run_lines(&["10 Δ°C ="]).unwrap(), "10 Δ°C");
    assert_eq!(run_lines(&["18 Δ°F ="]).unwrap(), "18 Δ°F");
    assert_eq!(run_lines(&["10 Δ℃ ="]).unwrap(), "10 Δ℃");
    assert_eq!(run_lines(&["18 Δ℉ ="]).unwrap(), "18 Δ℉");
    assert_eq!(run_lines(&["20 ℃ ="]).unwrap(), "20 ℃");
    assert_eq!(run_lines(&["68 ℉ ="]).unwrap(), "68 ℉");
    assert_eq!(run_lines(&["9 R ="]).unwrap(), "9 R");
    assert_eq!(run_lines(&["(20 ℃) + 5 K ="]).unwrap(), "25 ℃");
    // Delta units remain linear intervals, not affine points.
    let mut env = Environment::new();
    let value = env.exec(&parse_statement("10 Δ°C =").unwrap()).unwrap();
    let Value::Quantity(quantity) = value else {
        panic!("expected quantity");
    };
    assert!(!quantity.is_point());
    assert_eq!(quantity.value.re(), 10.0);
}

#[test]
fn mathcad_mod_comparisons_ranges_and_powers_work_through_parser() {
    assert_eq!(run_lines(&["mod(-1, 3) ="]).unwrap(), "-1");
    assert_eq!(run_lines(&["mod(7, -3) ="]).unwrap(), "1");
    assert_eq!(run_lines(&["mod(0.3, 0.1) ="]).unwrap(), "0");
    assert_eq!(run_lines(&["0.1 + 0.2 == 0.3 ="]).unwrap(), "false");
    assert_eq!(run_lines(&["1 == 1 + 1e-10 ="]).unwrap(), "false");
    assert_eq!(run_lines(&["\"a\" < \"b\" ="]).unwrap(), "true");
    assert_eq!(run_lines(&["i < 2i ="]).unwrap(), "true");
    assert_eq!(
        run_lines(&["values(5..0) ="]).unwrap(),
        "[5, 4, 3, 2, 1, 0]"
    );
    assert_eq!(run_lines(&["(-4)^0.5 ="]).unwrap(), "2i");
    assert_eq!(
        parse_error(&["atan2(0, 0) ="]),
        Err("invalid function argument: atan2(0, 0) is undefined".to_string())
    );
    assert_eq!(
        parse_error(&["10^308 ="]),
        Err("result is not finite".to_string())
    );
    assert_eq!(parse_error(&["10^307 ="]).unwrap(), "1e307");
}
