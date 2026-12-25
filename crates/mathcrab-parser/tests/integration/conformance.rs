use mathcrab_core::{Environment, FormatOptions, Number, Value, ValueError, format_value};
use mathcrab_parser::parse_statement;

fn run_lines(lines: &[&str]) -> Result<Value, ValueError> {
    let mut env = Environment::new();
    let mut last = None;
    for line in lines {
        let stmt = parse_statement(line).expect("parse");
        last = Some(env.exec(&stmt)?);
    }
    Ok(last.expect("at least one line"))
}

fn formatted(expr: &str) -> String {
    let value = run_lines(&[expr]).expect("evaluate");
    format_value(&value, &FormatOptions::default())
}

fn assert_approx(actual: &Value, expected: f64) {
    let Value::Number(number) = actual else {
        panic!("expected number, got {actual:?}");
    };
    assert!(
        (number.re() - expected).abs() < 1e-12,
        "expected {expected}, got {number:?}"
    );
    assert!(number.im().abs() < 1e-12);
}

#[test]
fn real_scalar_worked_examples() {
    assert_eq!(formatted("x := 3"), "3");
    assert_eq!(formatted("3^2 ="), "9");
    assert_eq!(formatted("1 / 3 ="), "0.333333333333");
    assert_eq!(formatted("1 m + 25 cm ="), "1.25 m");
    assert_eq!(formatted("sqrt(9 m^2) ="), "3 m");
    assert_eq!(run_lines(&["1 / 0 ="]), Err(ValueError::DivisionByZero));
    assert_eq!(
        run_lines(&["1e308 * 10 ="]),
        Err(ValueError::NonFiniteResult)
    );
}

#[test]
fn complex_worked_examples() {
    let value = run_lines(&["z := 3 + 4i", "z ="]).unwrap();
    assert_eq!(value, Value::Number(Number::complex(3.0, 4.0).unwrap()));
    assert_eq!(formatted("re(3 + 4i) ="), "3");
    assert_eq!(formatted("im(3 + 4i) ="), "4");
    assert_eq!(formatted("abs(3 + 4i) ="), "5");
    assert_eq!(formatted("conj(3 + 4i) ="), "3 - 4i");
    assert_eq!(
        formatted("conj(3 + 4i) ="),
        formatted("conjugate(3 + 4i) =")
    );
    assert_eq!(formatted("(3 + 4i)^2 ="), "-7 + 24i");
    assert_eq!(formatted("sqrt(-1) ="), "i");
    assert_eq!(formatted("ln(-1) ="), "3.14159265359i");

    let polar = run_lines(&["polar(5, pi / 2) ="]).unwrap();
    let Value::Number(Number::Complex(c)) = polar else {
        panic!("expected complex");
    };
    assert!(c.re.abs() < 1e-12);
    assert!((c.im - 5.0).abs() < 1e-12);
    let polar_deg = run_lines(&["polar(5, 90 deg) ="]).unwrap();
    let Value::Number(Number::Complex(deg)) = polar_deg else {
        panic!("expected complex");
    };
    assert!(deg.re.abs() < 1e-12);
    assert!((deg.im - 5.0).abs() < 1e-12);

    assert_eq!(formatted("(3 + 4i) Ω ="), "(3 + 4i) Ω");
    assert_eq!(formatted("abs((3 + 4i) Ω) ="), "5 Ω");
    assert_eq!(formatted("arg(i) ="), "1.57079632679");
    assert_eq!(formatted("i * i ="), "-1");
    assert_eq!(formatted("j ="), "i");
    assert_eq!(
        format_value(
            &run_lines(&["i := 5", "3 + 4i ="]).unwrap(),
            &FormatOptions::default()
        ),
        "23"
    );
    assert_eq!(
        format_value(
            &run_lines(&["j := 2", "j * 3 ="]).unwrap(),
            &FormatOptions::default()
        ),
        "6"
    );
}

#[test]
fn complex_trig_and_hyperbolic_cover_complex_arguments() {
    for expr in [
        "sin(1 + 2i) =",
        "cos(1 + 2i) =",
        "tan(1 + 2i) =",
        "sinh(1 + 2i) =",
        "cosh(1 + 2i) =",
        "tanh(1 + 2i) =",
        "exp(1 + 2i) =",
        "ln(1 + 2i) =",
        "sqrt(1 + 2i) =",
        "asin(2) =",
        "acos(2) =",
        "atan(1 + 1i) =",
        "asinh(2i) =",
        "acosh(2i) =",
        "atanh(2) =",
        "log10(-10) =",
        "log2(-2) =",
    ] {
        let value = run_lines(&[expr]).unwrap_or_else(|e| panic!("{expr}: {e}"));
        assert!(matches!(value, Value::Number(_)), "{expr} -> {value:?}");
    }
    assert_approx(&run_lines(&["sin(90 deg) ="]).unwrap(), 1.0);
    assert_approx(&run_lines(&["sinh(0) ="]).unwrap(), 0.0);
    assert_approx(
        &run_lines(&["atan(1) ="]).unwrap(),
        std::f64::consts::FRAC_PI_4,
    );
}

#[test]
fn boolean_and_string_worked_examples() {
    assert_eq!(formatted("3 > 2 ="), "true");
    assert_eq!(formatted("1 m == 100 cm ="), "true");
    assert_eq!(
        run_lines(&["1 m < 1 s ="]),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(formatted("true && !false ="), "true");
    assert_eq!(formatted("false || true ="), "true");
    assert_eq!(formatted("false && (1 / 0 == 0) ="), "false");
    assert_eq!(formatted("true || (1 / 0 == 0) ="), "true");
    assert_eq!(
        format_value(
            &run_lines(&["s := \"hello\"", "s + \" world\" ="]).unwrap(),
            &FormatOptions::default()
        ),
        "\"hello world\""
    );
    assert_eq!(formatted("2 == 2 + 0i ="), "true");
    assert_eq!(formatted("1 m != 100 cm ="), "false");
    assert_eq!(
        run_lines(&["(1 + i) < (2 + i) ="]),
        Err(ValueError::TypeMismatch {
            expected: "a real number",
            found: mathcrab_core::ValueKind::Number,
        })
    );
    assert_eq!(formatted("if(1 < 2, 10, 1 / 0) ="), "10");
    assert_eq!(formatted("if(2 < 1, 1 / 0, 20) ="), "20");
    assert!(run_lines(&["if(1, 2, 3) ="]).is_err());
    assert_eq!(formatted("true == true ="), "true");
    assert_eq!(formatted("\"a\" == \"a\" ="), "true");
    assert_eq!(formatted("2 != 3 ="), "true");
    assert_eq!(formatted("-2 ^ 2 ="), "-4");
    assert_eq!(formatted("2 ^ -1 ="), "0.5");
    assert_eq!(formatted("false ="), "false");
}

#[test]
fn unitful_quantity_and_temperature_worked_examples() {
    assert_eq!(
        format_value(
            &run_lines(&["F := 75 kg * 9.81 m/s^2", "F ="]).unwrap(),
            &FormatOptions::default()
        ),
        "735.75 m·kg·s^-2"
    );
    assert_eq!(
        formatted("to_unit(75 kg * 9.81 m/s^2, \"N\") ="),
        "735.75 N"
    );
    assert_eq!(formatted("20 °C ="), "20 °C");
    assert_eq!(formatted("20 °C + 5 K ="), "25 °C");
    assert_eq!(formatted("5 K + 20 °C ="), "25 °C");
    assert_eq!(formatted("20 °C - 10 °C ="), "10 K");
    assert_eq!(formatted("20 °C - 5 K ="), "15 °C");
    assert_eq!(formatted("to_unit(32 °F, \"°C\") ="), "0 °C");
    assert_eq!(formatted("to_unit(20 °C, \"°F\") ="), "68 °F");
    assert_eq!(formatted("to_unit(0 K, \"°C\") ="), "-273.15 °C");
    assert_eq!(
        run_lines(&["to_unit(-500 K, \"°C\") ="]),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );
    assert_eq!(
        run_lines(&["20 °C * 2 ="]),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        run_lines(&["20 °C / 2 ="]),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        run_lines(&["20 °C ^ 2 ="]),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        run_lines(&["20 °C + 10 °C ="]),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        run_lines(&["5 K - 20 °C ="]),
        Err(ValueError::InvalidTemperatureOperation)
    );
    assert_eq!(
        run_lines(&["-300 °C ="]),
        Err(ValueError::TemperatureBelowAbsoluteZero)
    );
    assert_eq!(formatted("-20 °C ="), "-20 °C");
    assert_eq!(formatted("-20 degC ="), "-20 degC");
    assert_eq!(
        run_lines(&["°C ="]),
        Err(ValueError::InvalidArgument(
            "affine unit requires a temperature value".into()
        ))
    );
    assert_eq!(
        run_lines(&["degF ="]),
        Err(ValueError::InvalidArgument(
            "affine unit requires a temperature value".into()
        ))
    );
    assert_eq!(formatted("sqrt(-1 m^2) ="), "i m");
    assert_eq!(formatted("sqrt(1 m) ="), "1 m^0.5");
    assert_eq!(formatted("(100 m^2)^(1/2) ="), "10 m");
    assert_eq!(formatted("(8 m^3)^(1/3) ="), "2 m");
    assert_eq!(formatted("(1 m)^2 ="), "1 m^2");
    assert_eq!(formatted("(1 m)^0 ="), "1");
    assert_eq!(
        run_lines(&["(1 m^100)^2 ="]),
        Err(ValueError::DimensionOverflow)
    );
    assert_eq!(
        run_lines(&["(1 m)^200 ="]),
        Err(ValueError::NonScalarExponent)
    );
}

#[test]
fn errors_and_edge_cases() {
    assert_eq!(
        run_lines(&["missing ="]),
        Err(ValueError::UndefinedVariable("missing".into()))
    );
    assert_eq!(
        run_lines(&["nope(1) ="]),
        Err(ValueError::UnknownFunction("nope".into()))
    );
    assert_eq!(
        run_lines(&["sin() ="]),
        Err(ValueError::WrongArity {
            name: "sin".into(),
            expected: "1",
            got: 0
        })
    );
    assert_eq!(
        run_lines(&["sin(1 m) ="]),
        Err(ValueError::DimensionMismatch)
    );
    assert_eq!(run_lines(&["mod(1, 0) ="]), Err(ValueError::DivisionByZero));
    assert_eq!(formatted("mod(7, 3) ="), "1");
    assert_eq!(formatted("round(2.6) ="), "3");
    assert_eq!(formatted("floor(2.6) ="), "2");
    assert_eq!(formatted("ceil(2.1) ="), "3");
    assert_eq!(formatted("trunc(-2.9) ="), "-2");
    assert_eq!(formatted("sign(-3) ="), "-1");
    assert_eq!(formatted("max(1, 5, 3) ="), "5");
    assert_eq!(formatted("min(3 kg, 2 kg) ="), "2 kg");
    assert_eq!(formatted("atan2(1, 1) ="), "0.785398163397");
    assert_eq!(formatted("log10(100) ="), "2");
    assert_eq!(formatted("log2(8) ="), "3");
    assert!(run_lines(&["ln(0) ="]).is_err());
    assert!(parse_statement("1e999 =").is_err());
}

#[test]
fn parser_syntax_and_affine_literals() {
    let ast = parse_statement("20 °C").unwrap();
    assert_eq!(
        ast,
        mathcrab_core::Statement::Evaluate(mathcrab_core::Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".into()
        })
    );
    let ast = parse_statement("2 * 20 °C").unwrap();
    let mathcrab_core::Statement::Evaluate(mathcrab_core::Expr::Binary { op, lhs, rhs }) = ast
    else {
        panic!("expected binary");
    };
    assert_eq!(op, mathcrab_core::BinOp::Mul);
    assert_eq!(*lhs, mathcrab_core::Expr::Number(2.0));
    assert_eq!(
        *rhs,
        mathcrab_core::Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".into()
        }
    );
    assert!(parse_statement("= 1").is_err());
    assert!(parse_statement("1 == =").is_err());
    assert!(parse_statement("1 & 2 =").is_err());
    assert!(parse_statement("\"bad \\q\" =").is_err());
    let ast = parse_statement("\"a\\u{41}\\n\"").unwrap();
    let mathcrab_core::Statement::Evaluate(mathcrab_core::Expr::String(s)) = ast else {
        panic!("expected string");
    };
    assert_eq!(s, "aA\n");
    assert_eq!(formatted("0.5 ="), "0.5");
    assert_eq!(formatted(".5 ="), "0.5");
    assert_eq!(formatted("2e3 ="), "2000");
    assert_eq!(formatted("3i m ="), "3i m");
    assert_eq!(formatted("(3i) m ="), "3i m");
}
