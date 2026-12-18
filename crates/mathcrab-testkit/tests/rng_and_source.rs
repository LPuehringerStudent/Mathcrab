use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp, Statement};
use mathcrab_parser::parse_statement;
use mathcrab_testkit::harness::{
    assert_parser_roundtrip_expr, check_parser_roundtrip_expr, check_parser_roundtrip_statement,
    expect_valid,
};
use mathcrab_testkit::rng::{SplitMix64, derive_seed};
use mathcrab_testkit::source::{expr_to_source, quote_string_literal, statement_to_source};

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

#[test]
fn splitmix64_is_reproducible_and_seed_separated() {
    let sequence = |seed: u64| {
        let mut rng = SplitMix64::new(seed);
        (0..64).map(|_| rng.next_u64()).collect::<Vec<_>>()
    };
    let first = sequence(0);
    assert_eq!(first, sequence(0));
    assert_eq!(first[0], 0xE220_A839_7B1D_CDAF);
    assert_eq!(first[1], 0x6E78_9E6A_A1B9_65F4);
    assert_eq!(first[2], 0x06C4_5D18_8009_454F);

    let second = sequence(1);
    assert_ne!(first, second);
    assert!(first.iter().any(|value| !second.contains(value)));

    let mut state_probe = SplitMix64::new(9);
    let mut clone = state_probe.clone();
    state_probe.next_u64();
    clone.next_u64();
    assert_eq!(state_probe, clone);
    assert_eq!(derive_seed(9, 3), SplitMix64::derive_seed(9, 3));
    assert_ne!(derive_seed(9, 3), derive_seed(9, 4));
}

#[test]
fn bounded_rng_helpers_respect_their_bounds() {
    for seed in [0, 1, 7, 42, 99, u64::MAX] {
        let mut rng = SplitMix64::new(seed);
        for bound in [0, 1, 2, 3, 7, 1000, u64::MAX] {
            for _ in 0..64 {
                let value = rng.below(bound);
                if bound <= 1 {
                    assert_eq!(value, 0);
                } else {
                    assert!(value < bound, "seed={seed} bound={bound} value={value}");
                }
            }
        }
        for (min, max) in [(0u64, 0u64), (1, 3), (10, 2), (0, u64::MAX)] {
            let lo = min.min(max);
            let hi = min.max(max);
            for _ in 0..32 {
                let value = rng.range_inclusive(min, max);
                assert!(value >= lo && value <= hi, "{min}..={max} -> {value}");
            }
        }
        for (min, max) in [(0i64, 0), (-5, 5), (4, -4), (i64::MIN, i64::MAX)] {
            let lo = min.min(max);
            let hi = min.max(max);
            for _ in 0..32 {
                let value = rng.range_i64_inclusive(min, max);
                assert!(value >= lo && value <= hi, "{min}..={max} -> {value}");
            }
        }
        for _ in 0..64 {
            let unit = rng.unit_f64();
            assert!((0.0..1.0).contains(&unit));
            let bounded = rng.range_f64(-2.5, 3.5);
            assert!((-2.5..3.5).contains(&bounded));
        }
        assert_eq!(rng.range_f64(4.0, 4.0), 4.0);
        assert_eq!(rng.range_f64(f64::NAN, 4.0), 4.0);
        assert_eq!(rng.range_f64(4.0, f64::INFINITY), 4.0);
        assert_eq!(rng.pick::<u8>(&[]), None);
        assert_eq!(rng.pick(&[true]), Some(&true));
    }
}

#[test]
fn shuffle_is_deterministic_and_a_permutation() {
    for seed in [0, 3, 17, 42] {
        let mut first: Vec<u8> = (0..24).collect();
        let mut second = first.clone();
        let mut rng_a = SplitMix64::new(seed);
        let mut rng_b = SplitMix64::new(seed);
        rng_a.shuffle(&mut first);
        rng_b.shuffle(&mut second);
        assert_eq!(first, second);
        let mut sorted = first.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..24).collect::<Vec<_>>());
    }
}

#[test]
fn source_writer_round_trips_every_expression_variant() {
    let expr = bin(
        BinOp::Add,
        bin(BinOp::Mul, Expr::Number(3.5), ident("x")),
        bin(
            BinOp::Div,
            call(
                "max",
                vec![Expr::Number(0.0), ident("pi"), Expr::Number(42.0)],
            ),
            Expr::Number(2.0),
        ),
    );
    assert_eq!(
        expr_to_source(&expr),
        "((((3.5) * (x))) + (((max((0), (pi), (42))) / (2))))"
    );
    assert_parser_roundtrip_expr(42, "manual arithmetic", &expr);

    let expressions = vec![
        Expr::Number(0.0),
        Expr::Number(1.25),
        Expr::Neg(Box::new(Expr::Number(7.0))),
        Expr::Bool(true),
        Expr::Bool(false),
        Expr::String("empty controls \0 \n \t \" \\ \u{0001}".to_string()),
        Expr::String("café Ω µ 😀".to_string()),
        Expr::AffineQuantity {
            value: 20.0,
            unit: "°C".to_string(),
        },
        Expr::AffineQuantity {
            value: -40.0,
            unit: "degF".to_string(),
        },
        ident("i"),
        ident("j"),
        Expr::Not(Box::new(Expr::Bool(true))),
        call("sqrt", vec![Expr::Number(9.0)]),
        call("f", vec![]),
        Expr::Compare {
            op: CompareOp::Ge,
            lhs: Box::new(ident("x")),
            rhs: Box::new(Expr::Number(2.0)),
        },
        Expr::Logical {
            op: LogicalOp::And,
            lhs: Box::new(Expr::Bool(true)),
            rhs: Box::new(Expr::Not(Box::new(Expr::Bool(false)))),
        },
        Expr::Vector(vec![]),
        Expr::Vector(vec![
            Expr::Number(1.0),
            Expr::Number(2.0),
            Expr::Bool(true),
            Expr::String("x".to_string()),
        ]),
        Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![
                Expr::Number(1.0),
                Expr::Number(2.0),
                Expr::Number(3.0),
                Expr::Number(4.0),
            ],
        },
        Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: None,
            end: Box::new(Expr::Number(4.0)),
        },
        Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: Some(Box::new(Expr::Number(2.0))),
            end: Box::new(Expr::Number(10.0)),
        },
        Expr::Index {
            target: Box::new(ident("A")),
            indices: vec![Expr::Number(0.0), Expr::Number(1.0)],
        },
        Expr::Index {
            target: Box::new(Expr::Vector(vec![Expr::Number(1.0), Expr::Number(2.0)])),
            indices: vec![Expr::Number(1.0)],
        },
        bin(
            BinOp::Pow,
            Expr::AffineQuantity {
                value: -20.0,
                unit: "°C".to_string(),
            },
            Expr::Number(2.0),
        ),
    ];
    for (index, item) in expressions.iter().enumerate() {
        expect_valid(check_parser_roundtrip_expr(
            index as u64,
            &format!("manual variant {index}"),
            item,
        ));
    }
}

#[test]
fn source_writer_round_trips_statements() {
    let statements = [
        Statement::Evaluate(bin(BinOp::Mul, Expr::Number(2.0), ident("kg"))),
        Statement::Define {
            name: "L".to_string(),
            expr: Expr::Number(4.0),
        },
        Statement::DefineFunction {
            name: "f".to_string(),
            params: vec!["x".to_string(), "y".to_string()],
            body: bin(BinOp::Add, ident("x"), ident("y")),
        },
        Statement::DefineFunction {
            name: "answer".to_string(),
            params: vec![],
            body: Expr::Number(42.0),
        },
    ];
    for (index, statement) in statements.iter().enumerate() {
        expect_valid(check_parser_roundtrip_statement(
            index as u64,
            &format!("manual statement {index}"),
            statement,
        ));
        let source = statement_to_source(statement);
        assert_eq!(
            parse_statement(&source).unwrap(),
            *statement,
            "source={source:?}"
        );
    }
}

#[test]
fn quoting_produces_parseable_sanitized_source() {
    for text in [
        "",
        "plain",
        "a\"b\\c\n\r\t\0\u{0001}\u{007f}",
        "café Ω µ °C 日本語 😀",
    ] {
        let literal = quote_string_literal(text);
        assert!(!literal.chars().any(|ch| ch.is_control()));
        let parsed = parse_statement(&literal).unwrap();
        assert_eq!(parsed, Statement::Evaluate(Expr::String(text.to_string())));
        expect_valid(check_parser_roundtrip_expr(
            0,
            "quoted string",
            &Expr::String(text.to_string()),
        ));
    }
}
