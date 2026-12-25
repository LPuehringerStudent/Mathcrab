//! Focused app-engine regressions for Mathcad Prime 12 source semantics.

use mathcrab_app::dependency::DependencyIndex;
use mathcrab_app::recalc::{IncrementalEngine, RegionSpec, full_recompute};
use mathcrab_core::{FormatOptions, Statement};
use mathcrab_parser::parse_statement;

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|error| panic!("parse `{source}`: {error}"))
}

fn spec(id: u64, source: &str) -> RegionSpec {
    RegionSpec::math(id, source, parse(source))
}

#[test]
fn dependency_index_recognizes_new_mathcad_temperature_units() {
    let index = DependencyIndex::build(&[
        (0, Some(parse("a := 10 Δ°C"))),
        (1, Some(parse("b := 9 R"))),
        (2, Some(parse("c := 20 ℃"))),
        (3, Some(parse("d := 68 ℉"))),
    ]);
    assert!(index.unresolved.is_empty(), "{:?}", index.unresolved);
    assert_eq!(index.bindings.len(), 4);
}

#[test]
fn incremental_matches_full_for_new_numeric_comparison_and_range_semantics() {
    let specs = vec![
        spec(0, "m := mod(-1, 3)"),
        spec(1, "exact := 0.1 + 0.2 == 0.3"),
        spec(2, "desc := 5..0"),
        spec(3, "last := desc[5]"),
        spec(4, "temp := 20 ℃ + 5 K"),
        spec(5, "str_order := \"a\" < \"b\""),
        spec(6, "imag_order := i < 2i"),
        spec(7, "root := (-4)^0.5"),
    ];
    let mut engine = IncrementalEngine::new();
    engine.sync(&specs);
    let full = full_recompute(&specs);
    let opts = FormatOptions::default();
    for (id, expected) in &full {
        let actual = engine.evaluation(*id).expect("evaluation");
        assert_eq!(
            actual.outcome_signature(&opts),
            expected.outcome_signature(&opts),
            "region {id}"
        );
    }
    assert_eq!(
        engine.evaluation(0).unwrap().outcome_signature(&opts),
        "ok|false|false|value:-1"
    );
    assert_eq!(
        engine.evaluation(1).unwrap().outcome_signature(&opts),
        "ok|false|false|value:false"
    );
    assert_eq!(
        engine.evaluation(3).unwrap().outcome_signature(&opts),
        "ok|false|false|value:0"
    );
    assert_eq!(
        engine.evaluation(4).unwrap().outcome_signature(&opts),
        "ok|false|false|value:25 ℃"
    );
    assert_eq!(
        engine.evaluation(5).unwrap().outcome_signature(&opts),
        "ok|false|false|value:true"
    );
    assert_eq!(
        engine.evaluation(6).unwrap().outcome_signature(&opts),
        "ok|false|false|value:true"
    );
    assert_eq!(
        engine.evaluation(7).unwrap().outcome_signature(&opts),
        "ok|false|false|value:2i"
    );
}
