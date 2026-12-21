//! Regression tests for TP-09 app pure-engine discrepancies.

use mathcrab_app::dependency::{DependencyIndex, is_builtin_function};
use mathcrab_app::recalc::{IncrementalEngine, RegionSpec, full_recompute};
use mathcrab_core::{FormatOptions, Statement};
use mathcrab_parser::parse_statement;

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|err| panic!("failed to parse `{source}`: {err}"))
}

fn valid_spec(id: u64, source: &str) -> RegionSpec {
    RegionSpec::math(id, source, parse(source))
}

#[test]
fn dependency_recognizes_cbrt_builtin() {
    assert!(is_builtin_function("cbrt"));
    assert!(is_builtin_function("CBRT"));
    let index = DependencyIndex::build(&[(0, Some(parse("cbrt(8)")))]);
    assert!(!index.unresolved.contains_key(&0));
}

#[test]
fn incremental_matches_full_after_earlier_binding_changes_behind_failed_redefinition() {
    let initial = vec![
        valid_spec(0, "x := 2"),
        valid_spec(1, "x := 1 / 0"),
        valid_spec(2, "x + 1"),
    ];
    let mut engine = IncrementalEngine::new();
    engine.sync(&initial);

    let edited = vec![
        valid_spec(0, "x := 10"),
        valid_spec(1, "x := 1 / 0"),
        valid_spec(2, "x + 1"),
    ];
    engine.sync(&edited);

    let opts = FormatOptions::default();
    let full = full_recompute(&edited);
    assert_eq!(
        engine.evaluation(2).unwrap().outcome_signature(&opts),
        "ok|false|false|value:11"
    );
    assert_eq!(
        engine.evaluation(2).unwrap().outcome_signature(&opts),
        full[&2].outcome_signature(&opts)
    );
}

#[test]
fn math_to_text_transition_clears_cached_result() {
    let mut engine = IncrementalEngine::new();
    engine.sync(&[valid_spec(0, "2 + 2")]);
    let text = vec![RegionSpec::text(0, "converted to note")];
    engine.sync(&text);

    let opts = FormatOptions::default();
    let full = full_recompute(&text);
    assert_eq!(
        engine.evaluation(0).unwrap().outcome_signature(&opts),
        "empty|false|false|none"
    );
    assert_eq!(
        engine.evaluation(0).unwrap().outcome_signature(&opts),
        full[&0].outcome_signature(&opts)
    );
}

#[test]
fn dependency_recognizes_wp26_stdlib_builtins() {
    let builtins = [
        "cot",
        "sec",
        "csc",
        "acot",
        "asec",
        "acsc",
        "coth",
        "sech",
        "csch",
        "acoth",
        "asech",
        "acsch",
        "sinc",
        "angle",
        "csgn",
        "Ceil",
        "Floor",
        "Trunc",
        "Round",
        "log",
        "Φ",
        "Heaviside",
        "δ",
        "IsNaN",
        "IsScalar",
        "IsArray",
        "IsString",
        "IsFunction",
        "erf",
        "erfc",
        "Γ",
        "Gamma",
        "lnGamma",
        "ibeta",
        "igamma",
        "Psi",
        "J0",
        "J1",
        "Jn",
        "Y0",
        "Y1",
        "Yn",
        "I0",
        "I1",
        "In",
        "K0",
        "K1",
        "Kn",
        "js",
        "ys",
        "Ai",
        "Bi",
        "dAi",
        "dBi",
        "Leg",
        "Tcheb",
        "Ucheb",
        "Her",
        "Lag",
        "Jac",
        "strlen",
        "substr",
        "concat",
        "search",
        "num2str",
        "str2num",
        "str2vec",
        "vec2str",
        "error",
        "fv",
        "pv",
        "pmt",
        "ipmt",
        "ppmt",
        "rate",
        "nper",
        "npv",
        "irr",
        "mirr",
        "eff",
        "nom",
        "cumint",
        "cumprn",
        "deriv",
        "integral",
        "limit",
        "gradient",
    ];
    for name in builtins {
        assert!(
            is_builtin_function(name),
            "dependency::is_builtin_function must recognize {name}"
        );
    }
    assert!(is_builtin_function("J0"));
    assert!(is_builtin_function("j0"));
    let index = DependencyIndex::build(&[
        (0, Some(parse("x := J0(1)"))),
        (1, Some(parse("y := pmt(0.05/12, 360, 200000)"))),
        (2, Some(parse("z := substr(\"Mathcrab\", 0, 4)"))),
    ]);
    assert!(
        index.unresolved.is_empty(),
        "unresolved: {:?}",
        index.unresolved
    );
}
