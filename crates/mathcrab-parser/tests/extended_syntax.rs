//! WP-31 parser tests for extended operators, calculus, programming blocks,
//! global definitions and symbolic keyword stacks.

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranchKind, Environment, Expr, FormatOptions, IntegralAlgorithm,
    IterationBounds, LimitDirection, LogicalOp, ProgramStep, Statement, SymbolicKeyword, Value,
    format_value,
};
use mathcrab_parser::parse_statement;

fn num(value: f64) -> Expr {
    Expr::Number(value)
}
fn id(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}
fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}
fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}
fn eval_expr(src: &str) -> Expr {
    match parse_statement(src).unwrap_or_else(|e| panic!("{src:?}: {e}")) {
        Statement::Evaluate(expr) => expr,
        other => panic!("expected Evaluate for {src:?}, got {other:?}"),
    }
}
fn run_lines(lines: &[&str]) -> Value {
    let mut env = Environment::new();
    let mut last = None;
    for line in lines {
        let stmt = parse_statement(line).unwrap_or_else(|e| panic!("{line:?}: {e}"));
        last = Some(env.exec(&stmt).unwrap_or_else(|e| panic!("{line:?}: {e}")));
    }
    last.expect("at least one line")
}
fn formatted(lines: &[&str]) -> String {
    format_value(&run_lines(lines), &FormatOptions::default())
}

fn value_close(value: &Value, expected: f64, tol: f64) {
    match value {
        Value::Number(mathcrab_core::Number::Real(actual)) => {
            assert!(
                (actual - expected).abs() <= tol,
                "expected {expected}, got {actual}"
            );
        }
        other => panic!("expected real number, got {other:?}"),
    }
}

#[test]
fn extended_operators_parse_to_core_ast_and_evaluate() {
    assert_eq!(eval_expr("5!"), Expr::factorial(num(5.0)));
    assert_eq!(eval_expr("x%"), Expr::percent(id("x")));
    assert_eq!(eval_expr("M^T"), Expr::matrix_transpose(id("M")));
    assert_eq!(eval_expr("Mᵀ"), Expr::matrix_transpose(id("M")));
    assert_eq!(eval_expr("x̄"), Expr::conjugate(id("x")));
    assert_eq!(eval_expr("M⁻¹"), Expr::matrix_inverse(id("M")));
    assert_eq!(eval_expr("u × v"), Expr::cross(id("u"), id("v")));
    assert_eq!(eval_expr("r ∠ θ"), Expr::polar(id("r"), id("θ")));
    assert_eq!(eval_expr("p ⊕ q"), Expr::xor(id("p"), id("q")));
    assert_eq!(eval_expr("p xor q"), Expr::xor(id("p"), id("q")));
    assert_eq!(
        eval_expr("x ∈ [1, 2, 3]"),
        Expr::element_of(id("x"), Expr::Vector(vec![num(1.0), num(2.0), num(3.0)]))
    );
    assert_eq!(eval_expr("M^<c>"), Expr::matrix_column(id("M"), id("c")));
    assert_eq!(eval_expr("M^⟨2⟩"), Expr::matrix_column(id("M"), num(2.0)));
    assert_eq!(eval_expr("M^<r>"), Expr::matrix_row(id("M"), id("r")));
    assert_eq!(eval_expr("|M|"), call("abs", vec![id("M")]));
    assert_eq!(eval_expr("6 ÷ 2"), bin(BinOp::Div, num(6.0), num(2.0)));
    assert_eq!(eval_expr("→x"), Expr::vectorize(id("x")));
    assert_eq!(eval_expr("∑v"), Expr::vector_sum(id("v")));

    assert_eq!(formatted(&["5! ="]), "120");
    assert_eq!(formatted(&["50% ="]), "0.5");
    assert_eq!(formatted(&["true ⊕ false ="]), "true");
    assert_eq!(formatted(&["[1, 2, 3] × [4, 5, 6] ="]), "[-3, 6, -3]");
    assert_eq!(formatted(&["A := [1, 2; 3, 4]", "A^T ="]), "[1, 3; 2, 4]");
    assert_eq!(formatted(&["A := [1, 2; 3, 4]", "A^<1> ="]), "[2, 4]");
    assert_eq!(formatted(&["A := [1, 2; 3, 4]", "|A| ="]), "-2");
    assert_eq!(formatted(&["3 + 4i ="]), "3 + 4i");
    assert_eq!(formatted(&["(3 + 4i)̄ ="]), "3 - 4i");
}

#[test]
fn global_define_parses_and_executes() {
    assert_eq!(
        parse_statement("g ≡ 9.81").unwrap(),
        Statement::GlobalDefine {
            name: "g".into(),
            expr: num(9.81),
        }
    );
    assert_eq!(formatted(&["g ≡ 9.81", "g * 2 ="]), "19.62");
}

#[test]
fn calculus_prefix_and_call_syntax_produce_real_ast() {
    assert_eq!(
        parse_statement("d/dx x^2").unwrap(),
        Statement::Evaluate(Expr::Derivative {
            var: "x".into(),
            order: None,
            body: Box::new(bin(BinOp::Pow, id("x"), num(2.0))),
        })
    );
    assert_eq!(
        eval_expr("d^2/dx^2 x^3"),
        Expr::Derivative {
            var: "x".into(),
            order: Some(Box::new(num(2.0))),
            body: Box::new(bin(BinOp::Pow, id("x"), num(3.0))),
        }
    );
    assert_eq!(
        eval_expr("∂/∂x x*y"),
        Expr::PartialDerivative {
            var: "x".into(),
            order: None,
            body: Box::new(bin(BinOp::Mul, id("x"), id("y"))),
        }
    );
    assert_eq!(
        eval_expr("∂^2/∂x^2 x^2"),
        Expr::PartialDerivative {
            var: "x".into(),
            order: Some(Box::new(num(2.0))),
            body: Box::new(bin(BinOp::Pow, id("x"), num(2.0))),
        }
    );
    assert_eq!(
        eval_expr("diff(x^3, x)"),
        Expr::Derivative {
            var: "x".into(),
            order: None,
            body: Box::new(bin(BinOp::Pow, id("x"), num(3.0))),
        }
    );
    assert_eq!(
        eval_expr("diff(x^3, x, 2)"),
        Expr::Derivative {
            var: "x".into(),
            order: Some(Box::new(num(2.0))),
            body: Box::new(bin(BinOp::Pow, id("x"), num(3.0))),
        }
    );
    assert_eq!(
        eval_expr("pdiff(x*y, y)"),
        Expr::PartialDerivative {
            var: "y".into(),
            order: None,
            body: Box::new(bin(BinOp::Mul, id("x"), id("y"))),
        }
    );
    assert_eq!(
        eval_expr("int(x^2, x, 0, 1)"),
        Expr::Integral {
            var: "x".into(),
            lower: Box::new(num(0.0)),
            upper: Box::new(num(1.0)),
            body: Box::new(bin(BinOp::Pow, id("x"), num(2.0))),
            algorithm: IntegralAlgorithm::Auto,
        }
    );
    assert_eq!(eval_expr("∫(x^2, x, 0, 1)"), eval_expr("int(x^2, x, 0, 1)"));
    assert_eq!(
        eval_expr("sum(k^2, k, 1, 5)"),
        Expr::Summation {
            var: "k".into(),
            bounds: IterationBounds::Bounds {
                lower: Box::new(num(1.0)),
                upper: Box::new(num(5.0)),
            },
            body: Box::new(bin(BinOp::Pow, id("k"), num(2.0))),
        }
    );
    assert_eq!(
        eval_expr("sum(k^2, k in 1..5)"),
        Expr::Summation {
            var: "k".into(),
            bounds: IterationBounds::Range(Box::new(Expr::Range {
                start: Box::new(num(1.0)),
                next: None,
                end: Box::new(num(5.0)),
            })),
            body: Box::new(bin(BinOp::Pow, id("k"), num(2.0))),
        }
    );
    assert!(matches!(
        eval_expr("prod(k, k, 1, 5)"),
        Expr::Product {
            bounds: IterationBounds::Bounds { .. },
            ..
        }
    ));
    assert!(matches!(
        eval_expr("prod(k, k in 1..5)"),
        Expr::Product {
            bounds: IterationBounds::Range(_),
            ..
        }
    ));
    assert_eq!(
        eval_expr("lim(sin(x)/x, x, 0)"),
        Expr::Limit {
            var: "x".into(),
            target: Box::new(num(0.0)),
            direction: LimitDirection::TwoSided,
            body: Box::new(bin(BinOp::Div, call("sin", vec![id("x")]), id("x"))),
        }
    );
    assert!(matches!(
        eval_expr("lim(1/x, x, 0, right)"),
        Expr::Limit {
            direction: LimitDirection::Right,
            ..
        }
    ));
    assert!(matches!(
        eval_expr("lim(1/x, x, 0, left)"),
        Expr::Limit {
            direction: LimitDirection::Left,
            ..
        }
    ));
    assert_eq!(
        eval_expr("grad(x^2 + y^2, x, y)"),
        Expr::Gradient {
            vars: vec!["x".into(), "y".into()],
            body: Box::new(bin(
                BinOp::Add,
                bin(BinOp::Pow, id("x"), num(2.0)),
                bin(BinOp::Pow, id("y"), num(2.0)),
            )),
        }
    );

    // Existing callable forms and vector sum/range forms stay unchanged.
    assert_eq!(
        eval_expr("deriv(f, x)"),
        call("deriv", vec![id("f"), id("x")])
    );
    assert_eq!(
        eval_expr("integral(f, 0, 2)"),
        call("integral", vec![id("f"), num(0.0), num(2.0)])
    );
    assert_eq!(eval_expr("sum(r)"), call("sum", vec![id("r")]));
    assert_eq!(eval_expr("product(r)"), call("product", vec![id("r")]));
    assert!(matches!(
        eval_expr("sum(0, 2..10)"),
        Expr::Call { name, .. } if name == "sum"
    ));

    value_close(&run_lines(&["x := 2", "d/dx x^2 ="]), 4.0, 1e-6);
    value_close(&run_lines(&["int(sin(x), x, 0, pi) ="]), 2.0, 1e-3);
    assert_eq!(formatted(&["sum(k^2, k, 1, 5) ="]), "55");
    assert_eq!(formatted(&["prod(k, k, 1, 5) ="]), "120");
}

#[test]
fn programming_blocks_parse_nested_control_flow_and_execute() {
    let src = "{ x <- 1; if x > 0 { return x } else if x == 0 { return 0 } else { return -1 } }";
    let Expr::Program(steps) = eval_expr(src) else {
        panic!("expected program");
    };
    assert_eq!(steps.len(), 2);
    assert!(matches!(
        &steps[0],
        ProgramStep::LocalAssign {
            target: Expr::Ident(name),
            expr: Expr::Number(v),
        } if name == "x" && *v == 1.0
    ));
    match &steps[1] {
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            assert_eq!(
                condition,
                &Expr::Compare {
                    op: CompareOp::Gt,
                    lhs: Box::new(id("x")),
                    rhs: Box::new(num(0.0)),
                }
            );
            assert_eq!(then_body.len(), 1);
            assert!(matches!(then_body[0], ProgramStep::Return(Expr::Ident(_))));
            assert_eq!(branches.len(), 1);
            assert_eq!(branches[0].kind, ConditionalBranchKind::ElseIf);
            assert!(else_body.is_some());
        }
        other => panic!("expected If step, got {other:?}"),
    }

    let also_src = "{ if x > 0 { x <- x + 1 } also if y > 0 { x <- x + 1 } else { x <- 0 } }";
    let Expr::Program(also_steps) = eval_expr(also_src) else {
        panic!("expected program");
    };
    let ProgramStep::If { branches, .. } = &also_steps[0] else {
        panic!("expected if");
    };
    assert_eq!(branches[0].kind, ConditionalBranchKind::AlsoIf);

    let for_src = "{ s <- 0; for k in 1..n { s <- s + k }; s }";
    let Expr::Program(for_steps) = eval_expr(for_src) else {
        panic!("expected program");
    };
    assert!(matches!(
        &for_steps[1],
        ProgramStep::For {
            var,
            iterable: Expr::Range { .. },
            body,
        } if var == "k" && body.len() == 1
    ));

    assert!(matches!(
        &eval_expr("{ while x > 0 { x <- x - 1; break } }") as &Expr,
        Expr::Program(steps) if matches!(&steps[0], ProgramStep::While { body, .. } if body.len() == 2)
    ));
    assert!(matches!(
        eval_expr("{ try { return 1 } on error { return 0 } }"),
        Expr::Program(ref steps) if matches!(&steps[0], ProgramStep::Try { .. })
    ));
    assert!(matches!(
        eval_expr("{ continue }"),
        Expr::Program(ref steps) if matches!(&steps[0], ProgramStep::Continue)
    ));

    let fn_src = "f(n) := { s <- 0; for k in 1..n { s <- s + k }; s }";
    assert!(matches!(
        parse_statement(fn_src).unwrap(),
        Statement::DefineFunction { ref name, ref params, body: Expr::Program(_) }
            if name == "f" && params == &vec!["n".to_string()]
    ));
    assert_eq!(formatted(&[fn_src, "f(10) ="]), "55");
    assert!(formatted(&["g ≡ \"x\""]).contains("x"));
}

#[test]
fn symbolic_statements_parse_keyword_stacks_args_modifiers_and_flags() {
    assert_eq!(
        parse_statement("(x+1)^3 -> expand").unwrap(),
        Statement::SymbolicEval {
            expr: bin(BinOp::Pow, bin(BinOp::Add, id("x"), num(1.0)), num(3.0),),
            keywords: vec![SymbolicKeyword {
                name: "expand".into(),
                arguments: vec![],
            }],
            hide_lhs: false,
            hide_keywords: false,
        }
    );
    assert_eq!(
        parse_statement("x^2 - 1 → factor").unwrap(),
        Statement::SymbolicEval {
            expr: bin(BinOp::Sub, bin(BinOp::Pow, id("x"), num(2.0)), num(1.0)),
            keywords: vec![SymbolicKeyword {
                name: "factor".into(),
                arguments: vec![],
            }],
            hide_lhs: false,
            hide_keywords: false,
        }
    );
    let Statement::SymbolicEval { keywords, .. } =
        parse_statement("(x+1)^3 -> expand -> factor").unwrap()
    else {
        panic!("expected symbolic eval");
    };
    assert_eq!(
        keywords.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(),
        vec!["expand", "factor"]
    );

    let Statement::SymbolicEval { expr, keywords, .. } =
        parse_statement("expand((x+1)^3) ->").unwrap()
    else {
        panic!("expected symbolic eval");
    };
    assert_eq!(
        expr,
        bin(BinOp::Pow, bin(BinOp::Add, id("x"), num(1.0)), num(3.0))
    );
    assert_eq!(keywords[0].name, "expand");

    let Statement::SymbolicEval {
        keywords,
        hide_lhs,
        hide_keywords,
        ..
    } = parse_statement("(x+1)^3 -> simplify, max -> factor hide_lhs").unwrap()
    else {
        panic!("expected symbolic eval");
    };
    assert_eq!(keywords[0].name, "simplify");
    assert_eq!(keywords[0].arguments, vec![id("max")]);
    assert_eq!(keywords[1].name, "factor");
    assert!(hide_lhs);
    assert!(!hide_keywords);

    let Statement::SymbolicEval {
        hide_lhs,
        hide_keywords,
        ..
    } = parse_statement("x^2 -> factor [hide_lhs, hide_keywords]").unwrap()
    else {
        panic!("expected symbolic eval");
    };
    assert!(hide_lhs && hide_keywords);

    assert!(matches!(
        parse_statement("x -> collect(x)").unwrap(),
        Statement::SymbolicEval { ref keywords, .. }
            if keywords[0].name == "collect" && keywords[0].arguments == vec![id("x")]
    ));
    assert!(matches!(
        parse_statement("((x + 1)^3) -> expand =").unwrap(),
        Statement::SymbolicChain { ref symbolic, numeric: Some(_), .. }
            if symbolic.keywords[0].name == "expand"
    ));
}

#[test]
fn parser_program_unary_and_symbolic_roundtrip_metadata_works() {
    assert_eq!(formatted(&["!(1 == 2) ="]), "true");
    assert_eq!(formatted(&["true || false ="]), "true");
    assert!(matches!(
        parse_statement("x := 1").unwrap(),
        Statement::Define { .. }
    ));
    let _ = LogicalOp::And;
}
