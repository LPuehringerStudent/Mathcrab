//! TP-12 testkit conformance tests.
//!
//! Complements `tests/rng_and_source.rs`, `tests/generators.rs`,
//! `tests/harness.rs` and the crate's inline unit tests with fresh-seed
//! property loops, exact boundary checks, full source/statement round-trips,
//! structured failure contracts and multi-page harness coverage.

use std::any::Any;
use std::collections::{BTreeSet, HashMap};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use mathcrab_core::{
    BinOp, CompareOp, Environment, Expr, FormatOptions, FunctionValue, LogicalOp, MAX_CALL_DEPTH,
    Statement, Value, ValueError, format_value,
};
use mathcrab_document::{
    Page, Position, RegionKind, Settings, Size, UnitSystem, Worksheet, to_mcrab_bytes,
};
use mathcrab_parser::parse_statement;
use mathcrab_testkit::generators::{
    GenConfig, Generator, MAX_GEN_DEPTH, MAX_GEN_ITEMS, MAX_GEN_PAGES, MAX_GEN_RANGE_LEN,
    MAX_GEN_REGIONS, MAX_GEN_SCRIPT_LINES, MAX_GEN_STRING_CHARS, expr_from_seed,
    expression_source_from_seed, is_generated_identifier, source_from_seed, statement_from_seed,
    string_literal, worksheet_from_seed,
};
use mathcrab_testkit::harness::{
    Failure, assert_invalid_mcrab, assert_invalid_source, assert_mcrab_roundtrip,
    assert_parser_roundtrip_expr, assert_source, assert_worksheet_eval, check_eval_error,
    check_invalid_mcrab, check_invalid_source, check_layout_expr, check_mcrab_bytes_roundtrip,
    check_mcrab_roundtrip, check_parser_roundtrip_expr, check_parser_roundtrip_statement,
    check_quantity_adapter, check_recursion_limit, check_source, check_value_format,
    check_worksheet_eval, expect_valid,
};
use mathcrab_testkit::rng::{SplitMix64, derive_seed};
use mathcrab_testkit::source::{expr_to_source, quote_string_literal, statement_to_source};
use mathcrab_units::{lookup_unit_info, unit_symbols};

const FRESH_SEEDS: &[u64] = &[
    33,
    37,
    55,
    64,
    101,
    202,
    512,
    1001,
    31_337,
    0xCAFE_BABE,
    u64::MAX - 1,
    0x0123_4567_89AB_CDEF,
];

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn number(value: f64) -> Expr {
    Expr::Number(value)
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn compare(op: CompareOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Compare {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn logical(op: LogicalOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Logical {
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

fn parse_expr(source: &str) -> Expr {
    match parse_statement(source)
        .unwrap_or_else(|error| panic!("parse failed for {source:?}: {error}"))
    {
        Statement::Evaluate(expr) => expr,
        other => panic!("expected evaluation for {source:?}, got {other:?}"),
    }
}

fn eval_expr(source: &str) -> Value {
    Environment::new()
        .eval(&parse_expr(source))
        .unwrap_or_else(|error| panic!("eval failed for {source:?}: {error}"))
}

fn walk_expr(expr: &Expr, depth: usize, visit: &mut impl FnMut(&Expr, usize)) {
    visit(expr, depth);
    match expr {
        Expr::Neg(inner) | Expr::Not(inner) => walk_expr(inner, depth + 1, visit),
        Expr::Call { args, .. } => {
            for arg in args {
                walk_expr(arg, depth + 1, visit);
            }
        }
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => {
            walk_expr(lhs, depth + 1, visit);
            walk_expr(rhs, depth + 1, visit);
        }
        Expr::Vector(items) => {
            for item in items {
                walk_expr(item, depth + 1, visit);
            }
        }
        Expr::Matrix { data, .. } => {
            for item in data {
                walk_expr(item, depth + 1, visit);
            }
        }
        Expr::Range { start, next, end } => {
            walk_expr(start, depth + 1, visit);
            if let Some(next) = next {
                walk_expr(next, depth + 1, visit);
            }
            walk_expr(end, depth + 1, visit);
        }
        Expr::Index { target, indices } => {
            walk_expr(target, depth + 1, visit);
            for index in indices {
                walk_expr(index, depth + 1, visit);
            }
        }
        Expr::Number(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Ident(_)
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => {}
    }
}

fn expr_depth(expr: &Expr) -> usize {
    let mut max_depth = 0;
    walk_expr(expr, 1, &mut |_, depth| {
        max_depth = max_depth.max(depth);
    });
    max_depth
}

fn expr_uses_ident(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Ident(ident_name) => ident_name == name,
        Expr::Neg(inner) | Expr::Not(inner) => expr_uses_ident(inner, name),
        Expr::Call {
            name: call_name,
            args,
        } => call_name == name || args.iter().any(|arg| expr_uses_ident(arg, name)),
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => {
            expr_uses_ident(lhs, name) || expr_uses_ident(rhs, name)
        }
        Expr::Vector(items) => items.iter().any(|item| expr_uses_ident(item, name)),
        Expr::Matrix { data, .. } => data.iter().any(|item| expr_uses_ident(item, name)),
        Expr::Range { start, next, end } => {
            expr_uses_ident(start, name)
                || next
                    .as_deref()
                    .is_some_and(|next| expr_uses_ident(next, name))
                || expr_uses_ident(end, name)
        }
        Expr::Index { target, indices } => {
            expr_uses_ident(target, name)
                || indices.iter().any(|index| expr_uses_ident(index, name))
        }
        Expr::Number(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => false,
    }
}

fn contains_affine(expr: &Expr) -> bool {
    match expr {
        Expr::AffineQuantity { .. } => true,
        Expr::Neg(inner) | Expr::Not(inner) => contains_affine(inner),
        Expr::Call { args, .. } => args.iter().any(contains_affine),
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => contains_affine(lhs) || contains_affine(rhs),
        Expr::Vector(items) => items.iter().any(contains_affine),
        Expr::Matrix { data, .. } => data.iter().any(contains_affine),
        Expr::Range { start, next, end } => {
            contains_affine(start)
                || next.as_deref().is_some_and(contains_affine)
                || contains_affine(end)
        }
        Expr::Index { target, indices } => {
            contains_affine(target) || indices.iter().any(contains_affine)
        }
        Expr::Number(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::Ident(_)
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => false,
    }
}

fn panic_text(payload: Box<dyn Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

fn catch_panic(body: impl FnOnce()) -> String {
    match std::panic::catch_unwind(AssertUnwindSafe(body)) {
        Ok(()) => panic!("expected panic, but closure returned normally"),
        Err(payload) => panic_text(payload),
    }
}

fn verify_failure(failure: &Failure, seed: u64, context: &str, expect_source: bool) {
    assert_eq!(failure.seed, seed, "failure seed mismatch: {failure:?}");
    assert_eq!(
        failure.context, context,
        "failure context mismatch: {failure:?}"
    );
    assert_eq!(
        failure.source.is_some(),
        expect_source,
        "failure source presence mismatch: {failure:?}"
    );
    assert!(!failure.detail.is_empty(), "empty failure detail");
    let display = failure.to_string();
    assert!(display.contains(&format!("seed={seed}")), "{display}");
    assert!(display.contains(&format!("context={context}")), "{display}");
    assert!(display.contains(&failure.detail), "{display}");
    if let Some(source) = &failure.source {
        assert!(display.contains("source: "), "{display}");
        assert!(display.contains(source), "{display}");
    } else {
        assert!(!display.contains("\nsource: "), "{display}");
    }
    let _: &dyn std::error::Error = failure;
    assert!(std::error::Error::source(failure).is_none());
}

fn expect_failure_pair<T: std::fmt::Debug>(
    first: Result<T, Failure>,
    second: Result<T, Failure>,
    seed: u64,
    expected_context: &str,
    expect_source: bool,
) -> Failure {
    let failure = match first {
        Ok(value) => panic!("expected failure, got Ok({value:?})"),
        Err(failure) => failure,
    };
    let second_failure = match second {
        Ok(value) => panic!("expected failure, got Ok({value:?})"),
        Err(failure) => failure,
    };
    assert_eq!(failure, second_failure, "failure is not deterministic");
    verify_failure(&failure, seed, expected_context, expect_source);
    failure
}

fn evaluable_multipage_worksheet() -> Worksheet {
    let mut worksheet = Worksheet::new("Harness multi-page café");
    worksheet.pages = vec![
        Page {
            width: 612.0,
            height: 792.0,
        },
        Page {
            width: 595.5,
            height: 842.0,
        },
    ];
    worksheet.settings = Settings {
        unit_system: UnitSystem::Us,
        show_units: false,
        precision: 12,
    };
    let id0 = worksheet.add(
        Position { x: 36.0, y: 500.0 },
        RegionKind::Math(Statement::Define {
            name: "x".to_string(),
            expr: number(2.0),
        }),
    );
    assert_eq!(id0, 0);
    assert!(worksheet.set_region_size(
        id0,
        Some(Size {
            width: 120.0,
            height: 24.0,
        })
    ));
    worksheet.add(
        Position { x: 36.0, y: 600.0 },
        RegionKind::Text("text between math regions".to_string()),
    );
    let id2 = worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(Statement::Evaluate(bin(
            BinOp::Add,
            ident("x"),
            number(1.0),
        ))),
    );
    assert_eq!(id2, 2);
    assert!(worksheet.set_region_page(id2, 1));
    worksheet
}

fn collect_string_violations_inner(
    root: &Expr,
    expr: &Expr,
    max_string_chars: usize,
    label: &str,
    violations: &mut Vec<String>,
) {
    match expr {
        Expr::String(text) if text.chars().count() > max_string_chars => {
            violations.push(format!(
                "{label}: string {text:?} has {} chars > max_string_chars {max_string_chars}; expr={root:?}",
                text.chars().count()
            ));
        }
        Expr::Neg(inner) | Expr::Not(inner) => {
            collect_string_violations_inner(root, inner, max_string_chars, label, violations);
        }
        Expr::Call { name, args } => {
            for (index, arg) in args.iter().enumerate() {
                if name == "to_unit" && args.len() == 2 && index == 1 {
                    continue;
                }
                collect_string_violations_inner(root, arg, max_string_chars, label, violations);
            }
        }
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => {
            collect_string_violations_inner(root, lhs, max_string_chars, label, violations);
            collect_string_violations_inner(root, rhs, max_string_chars, label, violations);
        }
        Expr::Vector(items) => {
            for item in items {
                collect_string_violations_inner(root, item, max_string_chars, label, violations);
            }
        }
        Expr::Matrix { data, .. } => {
            for item in data {
                collect_string_violations_inner(root, item, max_string_chars, label, violations);
            }
        }
        Expr::Range { start, next, end } => {
            collect_string_violations_inner(root, start, max_string_chars, label, violations);
            if let Some(next) = next {
                collect_string_violations_inner(root, next, max_string_chars, label, violations);
            }
            collect_string_violations_inner(root, end, max_string_chars, label, violations);
        }
        Expr::Index { target, indices } => {
            collect_string_violations_inner(root, target, max_string_chars, label, violations);
            for index in indices {
                collect_string_violations_inner(root, index, max_string_chars, label, violations);
            }
        }
        Expr::Number(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Ident(_)
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => {}
    }
}

fn collect_string_violations(
    expr: &Expr,
    max_string_chars: usize,
    label: &str,
    violations: &mut Vec<String>,
) {
    collect_string_violations_inner(expr, expr, max_string_chars, label, violations);
}

fn collect_item_violations(
    expr: &Expr,
    config: &GenConfig,
    label: &str,
    violations: &mut Vec<String>,
) {
    walk_expr(expr, 1, &mut |current, _| match current {
        Expr::Vector(items) if items.len() > config.max_items => {
            violations.push(format!(
                "{label}: vector has {} items > max_items {}; expr={expr:?}",
                items.len(),
                config.max_items
            ));
        }
        Expr::Matrix { rows, cols, data } if data.len() > config.max_items.max(2) => {
            violations.push(format!(
                "{label}: matrix {rows}x{cols} has {} items > {}.max(2); expr={expr:?}",
                data.len(),
                config.max_items
            ));
        }
        _ => {}
    });
}

fn check_usize_field(
    name: &str,
    default: usize,
    cap: usize,
    get: fn(&GenConfig) -> usize,
    set: fn(&mut GenConfig, usize),
) {
    let below_default = default.saturating_sub(1).max(1);
    for raw in [0, 1, below_default, default, cap, cap + 1, usize::MAX] {
        let mut config = GenConfig::default();
        set(&mut config, raw);
        let normalized = config.normalized();
        let expected = raw.clamp(1, cap);
        assert_eq!(
            get(&normalized),
            expected,
            "{name} raw={raw} expected={expected}"
        );
        let mut expected_config = GenConfig::default();
        set(&mut expected_config, expected);
        assert_eq!(normalized, expected_config, "{name} raw={raw}");
    }
}

fn check_u64_field(
    name: &str,
    default: u64,
    cap: u64,
    get: fn(&GenConfig) -> u64,
    set: fn(&mut GenConfig, u64),
) {
    let below_default = default.saturating_sub(1).max(1);
    for raw in [0, 1, below_default, default, cap, cap + 1, u64::MAX] {
        let mut config = GenConfig::default();
        set(&mut config, raw);
        let normalized = config.normalized();
        let expected = raw.clamp(1, cap);
        assert_eq!(
            get(&normalized),
            expected,
            "{name} raw={raw} expected={expected}"
        );
        let mut expected_config = GenConfig::default();
        set(&mut expected_config, expected);
        assert_eq!(normalized, expected_config, "{name} raw={raw}");
    }
}

// ---------------------------------------------------------------------------
// RNG
// ---------------------------------------------------------------------------

#[test]
fn rng_state_progression_reference_and_bit_helpers() {
    assert_eq!(SplitMix64::new(0).state(), 0);
    let mut rng = SplitMix64::new(0);
    let reference = [
        0xE220_A839_7B1D_CDAF_u64,
        0x6E78_9E6A_A1B9_65F4,
        0x06C4_5D18_8009_454F,
        0xF88B_B8A8_724C_81EC,
    ];
    let mut expected_state = 0_u64;
    for expected in reference {
        expected_state = expected_state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        assert_eq!(rng.next_u64(), expected);
        assert_eq!(rng.state(), expected_state);
    }

    for seed in [1_u64, 42, 0xDEAD_BEEF, u64::MAX] {
        let mut stream = SplitMix64::new(seed);
        assert_eq!(stream.state(), seed);
        let mut state = seed;
        for _ in 0..16 {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            stream.next_u64();
            assert_eq!(stream.state(), state, "seed={seed}");
        }
    }

    for seed in [0_u64, 1, 42, u64::MAX] {
        let mut raw = SplitMix64::new(seed);
        let mut high = SplitMix64::new(seed);
        for _ in 0..32 {
            let value = raw.next_u64();
            assert_eq!(high.next_u32(), (value >> 32) as u32, "seed={seed}");
        }
        assert_eq!(high.state(), raw.state());

        let mut raw = SplitMix64::new(seed);
        let mut low = SplitMix64::new(seed);
        for _ in 0..32 {
            let value = raw.next_u64();
            assert_eq!(low.next_bool(), (value & 1) == 1, "seed={seed}");
        }
        assert_eq!(low.state(), raw.state());
    }

    let mut original = SplitMix64::new(0xABCD_1234);
    for _ in 0..5 {
        original.next_u64();
    }
    let saved_state = original.state();
    let mut clone = original.clone();
    assert_eq!(clone.state(), saved_state);
    for _ in 0..64 {
        assert_eq!(original.next_u64(), clone.next_u64());
    }
    assert_eq!(original, clone);

    let mut resumed = SplitMix64::new(saved_state);
    let mut continued = SplitMix64::new(saved_state);
    assert_eq!(resumed.next_u64(), continued.next_u64());
}

#[test]
fn derive_seed_determinism_independence_and_edge_inputs() {
    const CONST_DERIVED: u64 = derive_seed(1, 2);
    assert_eq!(CONST_DERIVED, SplitMix64::derive_seed(1, 2));

    for seed in [0_u64, 1, 2, 42, 0xDEAD_BEEF, u64::MAX] {
        for stream in [0_u64, 1, 2, 3, 42, u64::MAX] {
            let derived = derive_seed(seed, stream);
            assert_eq!(derived, SplitMix64::derive_seed(seed, stream));
            assert_eq!(derived, derive_seed(seed, stream));
        }
        let streams: BTreeSet<u64> = (0..8).map(|stream| derive_seed(seed, stream)).collect();
        assert_eq!(streams.len(), 8, "seed={seed} stream collision");
    }

    let edge_grid: BTreeSet<u64> = [0_u64, 1, u64::MAX]
        .into_iter()
        .flat_map(|seed| {
            [0_u64, 1, u64::MAX]
                .into_iter()
                .map(move |stream| derive_seed(seed, stream))
        })
        .collect();
    assert_eq!(
        edge_grid.len(),
        9,
        "edge seed/stream collision: {edge_grid:?}"
    );

    let derived_streams: Vec<u64> = (0..12)
        .map(|stream| derive_seed(0x5EED_1234, stream))
        .collect();
    let first_draws: BTreeSet<u64> = derived_streams
        .iter()
        .map(|&seed| SplitMix64::new(seed).next_u64())
        .collect();
    assert_eq!(
        first_draws.len(),
        derived_streams.len(),
        "derived streams shared first draws"
    );
}

#[test]
fn rng_bounded_helpers_cover_degenerate_and_extreme_ranges() {
    let seeds = [0_u64, 1, 7, 42, 99, 0xDEAD_BEEF, u64::MAX];

    for seed in seeds {
        let mut rng = SplitMix64::new(seed);
        assert_eq!(rng.below(0), 0);
        assert_eq!(rng.below(1), 0);
        for _ in 0..64 {
            let value = rng.below(2);
            assert!(value < 2, "seed={seed} value={value}");
            let value = rng.below(u64::MAX);
            assert!(value < u64::MAX, "seed={seed} value={value}");
            let value = rng.below(1000);
            assert!(value < 1000, "seed={seed} value={value}");
        }

        for equal in [0_u64, 1, 5, 42, u64::MAX] {
            let before = rng.state();
            assert_eq!(rng.range_inclusive(equal, equal), equal);
            assert_eq!(rng.state(), before, "equal u64 range consumed a draw");
        }
        for equal in [i64::MIN, -5, 0, 5, i64::MAX] {
            let before = rng.state();
            assert_eq!(rng.range_i64_inclusive(equal, equal), equal);
            assert_eq!(rng.state(), before, "equal i64 range consumed a draw");
        }

        for _ in 0..64 {
            let value = rng.range_inclusive(0, u64::MAX);
            let _ = value;
            let value = rng.range_inclusive(u64::MAX, 0);
            let _ = value;
            let value = rng.range_inclusive(10, 2);
            assert!((2..=10).contains(&value), "seed={seed} value={value}");
            let value = rng.range_inclusive(2, 10);
            assert!((2..=10).contains(&value), "seed={seed} value={value}");

            let _ = rng.range_i64_inclusive(i64::MIN, i64::MAX);
            let _ = rng.range_i64_inclusive(i64::MAX, i64::MIN);
            let value = rng.range_i64_inclusive(-100, -50);
            assert!((-100..=-50).contains(&value), "seed={seed} value={value}");
            let value = rng.range_i64_inclusive(-50, -100);
            assert!((-100..=-50).contains(&value), "seed={seed} value={value}");

            let unit = rng.unit_f64();
            assert!(unit.is_finite());
            assert!((0.0..1.0).contains(&unit), "seed={seed} unit={unit}");
            assert_eq!(
                (unit * 9_007_199_254_740_992.0).fract(),
                0.0,
                "unit_f64 lost 53-bit precision"
            );

            let value = rng.range_f64(-2.5, 3.5);
            assert!(value.is_finite());
            assert!((-2.5..3.5).contains(&value), "seed={seed} value={value}");
            let value = rng.range_f64(1.0, 2.0);
            assert!(value.is_finite());
            assert!((1.0..2.0).contains(&value), "seed={seed} value={value}");
            let value = rng.range_f64(-f64::MAX, f64::MAX);
            assert!(value.is_finite(), "overflowing span produced {value}");
            assert!((-f64::MAX..=f64::MAX).contains(&value));
            let value = rng.range_f64(-1.0e308, 1.0e308);
            assert!(value.is_finite(), "overflowing span produced {value}");
        }

        assert_eq!(rng.range_f64(4.0, 4.0), 4.0);
        let reversed = rng.range_f64(5.0, -5.0);
        assert!(reversed.is_finite());
        assert_eq!(rng.range_f64(f64::NAN, 4.0), 4.0);
        assert_eq!(rng.range_f64(4.0, f64::NAN), 4.0);
        assert_eq!(rng.range_f64(f64::NAN, f64::NAN), 0.0);
        assert_eq!(rng.range_f64(f64::NAN, f64::INFINITY), 0.0);
        assert_eq!(rng.range_f64(f64::NEG_INFINITY, f64::NAN), 0.0);
        assert_eq!(rng.range_f64(f64::NEG_INFINITY, 5.0), 5.0);
        assert_eq!(rng.range_f64(5.0, f64::NEG_INFINITY), 5.0);
        assert_eq!(rng.range_f64(f64::INFINITY, f64::NEG_INFINITY), 0.0);
    }
}

#[test]
fn rng_pick_and_shuffle_are_deterministic_and_exact_permutations() {
    let seeds = [0_u64, 1, 2, 3, 7, 42, 99, 0xCAFE_BABE, u64::MAX];
    let items = [10_i32, 20, 30, 40, 50];

    for seed in seeds {
        let mut rng = SplitMix64::new(seed);
        assert_eq!(rng.pick::<u8>(&[]), None);
        let singleton = [42_u8];
        assert_eq!(rng.pick(&singleton), Some(&42));
        let mut seen = BTreeSet::new();
        for _ in 0..1_000 {
            let picked = *rng.pick(&items).expect("non-empty slice returns Some");
            assert!(items.contains(&picked));
            seen.insert(picked);
        }
        assert_eq!(
            seen.len(),
            items.len(),
            "seed={seed} pick did not reach every element: {seen:?}"
        );

        let mut empty: Vec<u8> = Vec::new();
        rng.shuffle(&mut empty);
        assert!(empty.is_empty());
        let mut single = [7_u8];
        rng.shuffle(&mut single);
        assert_eq!(single, [7]);

        let mut pair_a = [1_u8, 2];
        let mut pair_b = pair_a;
        let mut pair_rng_a = SplitMix64::new(seed);
        let mut pair_rng_b = SplitMix64::new(seed);
        pair_rng_a.shuffle(&mut pair_a);
        pair_rng_b.shuffle(&mut pair_b);
        assert_eq!(pair_a, pair_b);
        let mut sorted_pair = pair_a;
        sorted_pair.sort_unstable();
        assert_eq!(sorted_pair, [1, 2]);

        let mut large_a: Vec<u8> = (0..24).collect();
        let mut large_b = large_a.clone();
        let mut rng_a = SplitMix64::new(seed);
        let mut rng_b = SplitMix64::new(seed);
        rng_a.shuffle(&mut large_a);
        rng_b.shuffle(&mut large_b);
        assert_eq!(large_a, large_b);
        let mut sorted_large = large_a.clone();
        sorted_large.sort_unstable();
        assert_eq!(sorted_large, (0..24).collect::<Vec<_>>());

        let mut duplicates = vec![1_u8, 1, 2, 2, 3, 3];
        rng.shuffle(&mut duplicates);
        let mut sorted_duplicates = duplicates.clone();
        sorted_duplicates.sort_unstable();
        assert_eq!(sorted_duplicates, vec![1, 1, 2, 2, 3, 3]);
    }

    let permutations: BTreeSet<Vec<u8>> = seeds
        .iter()
        .map(|&seed| {
            let mut values: Vec<u8> = (0..12).collect();
            SplitMix64::new(seed).shuffle(&mut values);
            values
        })
        .collect();
    assert!(
        permutations.len() > 1,
        "different seeds should produce different shuffles"
    );
}

// ---------------------------------------------------------------------------
// GenConfig and generator determinism
// ---------------------------------------------------------------------------

#[test]
fn gen_config_defaults_caps_and_every_field_normalization_boundary() {
    assert_eq!(MAX_GEN_DEPTH, 6);
    assert_eq!(MAX_GEN_ITEMS, 8);
    assert_eq!(MAX_GEN_SCRIPT_LINES, 32);
    assert_eq!(MAX_GEN_REGIONS, 24);
    assert_eq!(MAX_GEN_PAGES, 4);
    assert_eq!(MAX_GEN_RANGE_LEN, 32);
    assert_eq!(MAX_GEN_STRING_CHARS, 64);

    let default = GenConfig::default();
    assert_eq!(
        default,
        GenConfig {
            max_depth: 3,
            max_items: 4,
            max_script_lines: 16,
            max_regions: 10,
            max_pages: 3,
            max_range_len: 8,
            max_string_chars: 24,
        }
    );
    assert_eq!(default.normalized(), default);

    check_usize_field(
        "max_depth",
        3,
        MAX_GEN_DEPTH,
        |config| config.max_depth,
        |config, value| config.max_depth = value,
    );
    check_usize_field(
        "max_items",
        4,
        MAX_GEN_ITEMS,
        |config| config.max_items,
        |config, value| config.max_items = value,
    );
    check_usize_field(
        "max_script_lines",
        16,
        MAX_GEN_SCRIPT_LINES,
        |config| config.max_script_lines,
        |config, value| config.max_script_lines = value,
    );
    check_usize_field(
        "max_regions",
        10,
        MAX_GEN_REGIONS,
        |config| config.max_regions,
        |config, value| config.max_regions = value,
    );
    check_usize_field(
        "max_pages",
        3,
        MAX_GEN_PAGES,
        |config| config.max_pages,
        |config, value| config.max_pages = value,
    );
    check_u64_field(
        "max_range_len",
        8,
        MAX_GEN_RANGE_LEN,
        |config| config.max_range_len,
        |config, value| config.max_range_len = value,
    );
    check_usize_field(
        "max_string_chars",
        24,
        MAX_GEN_STRING_CHARS,
        |config| config.max_string_chars,
        |config, value| config.max_string_chars = value,
    );

    let zero = GenConfig {
        max_depth: 0,
        max_items: 0,
        max_script_lines: 0,
        max_regions: 0,
        max_pages: 0,
        max_range_len: 0,
        max_string_chars: 0,
    };
    assert_eq!(
        zero.normalized(),
        GenConfig {
            max_depth: 1,
            max_items: 1,
            max_script_lines: 1,
            max_regions: 1,
            max_pages: 1,
            max_range_len: 1,
            max_string_chars: 1,
        }
    );

    let oversized = GenConfig {
        max_depth: usize::MAX,
        max_items: usize::MAX,
        max_script_lines: usize::MAX,
        max_regions: usize::MAX,
        max_pages: usize::MAX,
        max_range_len: u64::MAX,
        max_string_chars: usize::MAX,
    };
    assert_eq!(
        oversized.normalized(),
        GenConfig {
            max_depth: MAX_GEN_DEPTH,
            max_items: MAX_GEN_ITEMS,
            max_script_lines: MAX_GEN_SCRIPT_LINES,
            max_regions: MAX_GEN_REGIONS,
            max_pages: MAX_GEN_PAGES,
            max_range_len: MAX_GEN_RANGE_LEN,
            max_string_chars: MAX_GEN_STRING_CHARS,
        }
    );
}

#[test]
fn gen_config_normalized_streams_and_from_seed_helpers() {
    let raw = GenConfig {
        max_depth: 0,
        max_items: usize::MAX,
        max_script_lines: 0,
        max_regions: usize::MAX,
        max_pages: 0,
        max_range_len: u64::MAX,
        max_string_chars: usize::MAX,
    };
    let normalized = raw.normalized();

    for &seed in &[33_u64, 55, 101, 0xCAFE_BABE, u64::MAX - 1] {
        let mut raw_generator = Generator::new(seed, raw);
        let mut normalized_generator = Generator::new(seed, normalized);
        assert_eq!(raw_generator.seed(), seed);
        assert_eq!(raw_generator.config(), normalized);
        assert_eq!(normalized_generator.seed(), seed);
        assert_eq!(normalized_generator.config(), normalized);
        assert_eq!(Generator::from_seed(seed).config(), GenConfig::default());
        assert_eq!(
            Generator::new(seed, raw).config(),
            Generator::new(seed, raw).config().normalized()
        );

        for _ in 0..4 {
            assert_eq!(raw_generator.expr(), normalized_generator.expr());
        }
        assert_eq!(raw_generator.statement(), normalized_generator.statement());
        assert_eq!(
            raw_generator.source_expression(),
            normalized_generator.source_expression()
        );
        assert_eq!(
            raw_generator.literal_source(),
            normalized_generator.literal_source()
        );
        assert_eq!(raw_generator.source(), normalized_generator.source());
        assert_eq!(raw_generator.worksheet(), normalized_generator.worksheet());

        for config in [GenConfig::default(), normalized] {
            assert_eq!(
                expr_from_seed(seed, &config),
                Generator::new(seed, config).expr()
            );
            assert_eq!(
                statement_from_seed(seed, &config),
                Generator::new(seed, config).statement()
            );
            assert_eq!(
                source_from_seed(seed, &config),
                Generator::new(seed, config).source()
            );
            assert_eq!(
                worksheet_from_seed(seed, &config),
                Generator::new(seed, config).worksheet()
            );
            assert_eq!(
                expression_source_from_seed(seed, &config),
                Generator::new(seed, config).source_expression()
            );
        }
        assert_eq!(
            Generator::from_seed(seed).expr(),
            expr_from_seed(seed, &GenConfig::default())
        );
    }

    assert_eq!(
        string_literal("a\"b\\c\n"),
        quote_string_literal("a\"b\\c\n")
    );
    assert!(is_generated_identifier("var0"));
    assert!(is_generated_identifier("_x1"));
    assert!(!is_generated_identifier(""));
    assert!(!is_generated_identifier("1bad"));
    assert!(!is_generated_identifier("if"));
    assert!(!is_generated_identifier("true"));
    assert!(!is_generated_identifier("bad name"));

    let default = GenConfig::default();
    let sources: BTreeSet<String> = FRESH_SEEDS
        .iter()
        .map(|&seed| source_from_seed(seed, &default))
        .collect();
    assert!(
        sources.len() > 1,
        "different seeds produced identical scripts"
    );
    assert!(
        FRESH_SEEDS
            .windows(2)
            .any(|pair| worksheet_from_seed(pair[0], &default)
                != worksheet_from_seed(pair[1], &default)),
        "different seeds produced identical worksheets"
    );
    assert!(
        FRESH_SEEDS.iter().any(|&seed| {
            source_from_seed(seed, &default) != source_from_seed(seed, &normalized)
                || expr_from_seed(seed, &default) != expr_from_seed(seed, &normalized)
        }),
        "changing config did not change any generated stream"
    );
}

// ---------------------------------------------------------------------------
// Generators
// ---------------------------------------------------------------------------

#[test]
fn fresh_seed_typed_generators_parse_evaluate_and_round_trip() {
    for &seed in FRESH_SEEDS {
        let mut first = Generator::from_seed(seed);
        let mut second = Generator::from_seed(seed);
        let exprs_first = [
            first.number_expr(),
            first.quantity_expr(),
            first.temperature_expr(),
            first.bool_expr(),
            first.string_expr(),
            first.vector_expr(),
            first.matrix_expr(),
            first.range_expr(),
            first.index_expr(),
            first.array_builtin_expr(),
            first.expr(),
            first.expr(),
        ];
        let exprs_second = [
            second.number_expr(),
            second.quantity_expr(),
            second.temperature_expr(),
            second.bool_expr(),
            second.string_expr(),
            second.vector_expr(),
            second.matrix_expr(),
            second.range_expr(),
            second.index_expr(),
            second.array_builtin_expr(),
            second.expr(),
            second.expr(),
        ];
        assert_eq!(exprs_first, exprs_second, "seed={seed} stream drifted");
        for (index, expr) in exprs_first.iter().enumerate() {
            Environment::new().eval(expr).unwrap_or_else(|error| {
                panic!("seed={seed} typed expr {index} failed: {error}; {expr:?}")
            });
            expect_valid(check_parser_roundtrip_expr(
                seed,
                &format!("fresh typed expr {index}"),
                expr,
            ));
            expect_valid(check_layout_expr(
                seed,
                &format!("fresh layout expr {index}"),
                expr,
            ));
            expect_valid(check_quantity_adapter(
                seed,
                &format!("fresh quantity adapter {index}"),
                expr,
            ));
        }

        let statement = Generator::from_seed(seed).statement();
        assert_eq!(statement, Generator::from_seed(seed).statement());
        Environment::new().exec(&statement).unwrap_or_else(|error| {
            panic!("seed={seed} generated statement failed: {error}; {statement:?}")
        });
        expect_valid(check_parser_roundtrip_statement(
            seed,
            "fresh statement",
            &statement,
        ));

        let expression_source = Generator::from_seed(seed).source_expression();
        assert!(matches!(
            parse_statement(&expression_source),
            Ok(Statement::Evaluate(_))
        ));
        expect_valid(check_source(
            seed,
            "fresh expression source",
            &expression_source,
        ));

        let literal = Generator::from_seed(seed).literal_source();
        expect_valid(check_source(seed, "fresh literal source", &literal));

        let source = Generator::from_seed(seed).source();
        assert_eq!(source, Generator::from_seed(seed).source());
        let values = expect_valid(check_source(seed, "fresh script", &source));
        assert_eq!(
            values.len(),
            source
                .lines()
                .filter(|line| !line.trim().is_empty())
                .count()
        );
        assert!(
            source.lines().count() <= GenConfig::default().max_script_lines,
            "seed={seed} script exceeded default line cap"
        );

        let worksheet = Generator::from_seed(seed).worksheet();
        assert_eq!(worksheet, Generator::from_seed(seed).worksheet());
        let bytes = expect_valid(check_mcrab_roundtrip(seed, "fresh worksheet", &worksheet));
        let loaded = expect_valid(check_mcrab_bytes_roundtrip(
            seed,
            "fresh worksheet bytes",
            &bytes,
        ));
        assert_eq!(loaded, worksheet);
        expect_valid(check_worksheet_eval(
            seed,
            "fresh worksheet eval",
            &worksheet,
        ));

        let config = GenConfig::default();
        assert!(worksheet.pages.len() <= config.max_pages);
        assert!(worksheet.regions().len() <= config.max_regions);
        assert!(worksheet.title.chars().count() <= config.max_string_chars);
        let mut ids = BTreeSet::new();
        for region in worksheet.regions() {
            assert!(ids.insert(region.id));
            assert!(region.pos.x.is_finite() && region.pos.y.is_finite());
            if let RegionKind::Text(text) = &region.kind {
                assert!(text.chars().count() <= config.max_string_chars);
            }
            if let Some(size) = worksheet.region_size(region.id) {
                assert!(size.width.is_finite() && size.width > 0.0);
                assert!(size.height.is_finite() && size.height > 0.0);
            }
        }
        let order = worksheet.in_reading_order();
        for pair in order.windows(2) {
            let page_a = worksheet.region_page(pair[0].id).unwrap_or(0);
            let page_b = worksheet.region_page(pair[1].id).unwrap_or(0);
            assert!(
                page_a < page_b
                    || (page_a == page_b
                        && (pair[0].pos.y < pair[1].pos.y
                            || (pair[0].pos.y == pair[1].pos.y && pair[0].pos.x <= pair[1].pos.x)))
            );
        }
    }
}

#[derive(Default, Debug)]
struct FreshFeatureStats {
    has_zero: bool,
    has_fractional: bool,
    has_negative: bool,
    has_pi: bool,
    has_e: bool,
    has_i: bool,
    has_j: bool,
    affine_units: BTreeSet<String>,
    units: BTreeSet<String>,
    has_prefixed_unit: bool,
    bin_ops: BTreeSet<&'static str>,
    compare_ops: BTreeSet<&'static str>,
    logical_ops: BTreeSet<&'static str>,
    has_neg: bool,
    has_not: bool,
    has_bool: bool,
    strings: Vec<String>,
    vector_empty: bool,
    vector_nonempty: bool,
    matrices: usize,
    ranges_plain: usize,
    ranges_stepped: usize,
    index_single: usize,
    index_double: usize,
    call_names: BTreeSet<String>,
    has_to_unit: bool,
    has_if: bool,
    has_temp_interval_op: bool,
    has_temp_point_diff: bool,
    statement_kinds: BTreeSet<&'static str>,
    recursive_functions: BTreeSet<String>,
    captures: usize,
    defined_vars: BTreeSet<String>,
    saw_multi_page: bool,
    saw_text: bool,
    saw_math: bool,
    saw_size: bool,
    saw_no_size: bool,
    saw_nonzero_page: bool,
    saw_custom_page: bool,
    unit_systems: BTreeSet<String>,
    show_units_values: BTreeSet<bool>,
    precisions: BTreeSet<u8>,
    metadata_nonempty: usize,
    metadata_types: BTreeSet<&'static str>,
}

impl FreshFeatureStats {
    fn observe_expr(&mut self, expr: &Expr) {
        let mut visit = |current: &Expr, _depth: usize| match current {
            Expr::Number(value) => {
                if *value == 0.0 {
                    self.has_zero = true;
                }
                if value.fract() != 0.0 {
                    self.has_fractional = true;
                }
                if *value < 0.0 {
                    self.has_negative = true;
                }
            }
            Expr::Bool(_) => self.has_bool = true,
            Expr::String(text) => {
                if self.strings.len() < 4096 {
                    self.strings.push(text.clone());
                }
            }
            Expr::AffineQuantity { value, unit } => {
                self.affine_units.insert(unit.clone());
                if *value < 0.0 {
                    self.has_negative = true;
                }
            }
            Expr::Ident(name) => {
                match name.as_str() {
                    "pi" => self.has_pi = true,
                    "e" => self.has_e = true,
                    "i" => self.has_i = true,
                    "j" => self.has_j = true,
                    _ => {}
                }
                if let Some(info) = lookup_unit_info(name) {
                    self.units.insert(name.clone());
                    if !unit_symbols().contains(&name.as_str()) {
                        self.has_prefixed_unit = true;
                    }
                    let _ = info;
                }
            }
            Expr::Neg(_) => {
                self.has_negative = true;
                self.has_neg = true;
            }
            Expr::Not(_) => self.has_not = true,
            Expr::Call { name, .. } => {
                self.call_names.insert(name.clone());
                if name == "to_unit" {
                    self.has_to_unit = true;
                }
                if name == "if" {
                    self.has_if = true;
                }
            }
            Expr::Binary { op, lhs, rhs } => {
                self.bin_ops.insert(match op {
                    BinOp::Add => "add",
                    BinOp::Sub => "sub",
                    BinOp::Mul => "mul",
                    BinOp::Div => "div",
                    BinOp::Pow => "pow",
                });
                if matches!(op, BinOp::Add | BinOp::Sub)
                    && (contains_affine(lhs) || contains_affine(rhs))
                {
                    if matches!(lhs.as_ref(), Expr::AffineQuantity { .. })
                        && matches!(rhs.as_ref(), Expr::AffineQuantity { .. })
                    {
                        self.has_temp_point_diff = true;
                    } else {
                        self.has_temp_interval_op = true;
                    }
                }
            }
            Expr::Compare { op, .. } => {
                self.compare_ops.insert(match op {
                    CompareOp::Eq => "eq",
                    CompareOp::Ne => "ne",
                    CompareOp::Lt => "lt",
                    CompareOp::Le => "le",
                    CompareOp::Gt => "gt",
                    CompareOp::Ge => "ge",
                });
            }
            Expr::Logical { op, .. } => {
                self.logical_ops.insert(match op {
                    LogicalOp::And => "and",
                    LogicalOp::Or => "or",
                });
            }
            Expr::Vector(items) => {
                if items.is_empty() {
                    self.vector_empty = true;
                } else {
                    self.vector_nonempty = true;
                }
            }
            Expr::Matrix { rows, cols, data } => {
                self.matrices += 1;
                assert_eq!(data.len(), rows * cols, "matrix shape invariant");
            }
            Expr::Range { next, .. } => {
                if next.is_some() {
                    self.ranges_stepped += 1;
                } else {
                    self.ranges_plain += 1;
                }
            }
            Expr::Index { indices, .. } => {
                if indices.len() == 1 {
                    self.index_single += 1;
                } else if indices.len() == 2 {
                    self.index_double += 1;
                }
            }
            Expr::Derivative { .. }
            | Expr::PartialDerivative { .. }
            | Expr::Integral { .. }
            | Expr::Summation { .. }
            | Expr::Product { .. }
            | Expr::Gradient { .. }
            | Expr::Limit { .. }
            | Expr::Program(_) => {}
        };
        walk_expr(expr, 1, &mut visit);
    }

    fn observe_statement(&mut self, statement: &Statement) {
        match statement {
            Statement::Define { name, expr } => {
                self.statement_kinds.insert("define");
                self.observe_expr(expr);
                self.defined_vars.insert(name.clone());
            }
            Statement::DefineFunction { name, params, body } => {
                self.statement_kinds.insert("define_function");
                self.observe_expr(body);
                if expr_uses_ident(body, name) {
                    self.recursive_functions.insert(name.clone());
                }
                for var in &self.defined_vars {
                    if !params.contains(var) && expr_uses_ident(body, var) {
                        self.captures += 1;
                        break;
                    }
                }
            }
            Statement::Evaluate(expr) => {
                self.statement_kinds.insert("evaluate");
                self.observe_expr(expr);
            }
            Statement::GlobalDefine { .. } | Statement::SymbolicEval { .. } => {}
        }
    }

    fn observe_worksheet(&mut self, worksheet: &Worksheet) {
        assert!(!worksheet.pages.is_empty());
        assert!(worksheet.pages.len() <= GenConfig::default().max_pages);
        assert!(!worksheet.regions().is_empty());
        assert!(worksheet.regions().len() <= GenConfig::default().max_regions);
        assert!(worksheet.title.chars().count() <= GenConfig::default().max_string_chars);
        if worksheet.pages.len() > 1 {
            self.saw_multi_page = true;
        }
        if worksheet
            .pages
            .iter()
            .any(|page| (page.width - 612.0).abs() > 0.1 || (page.height - 792.0).abs() > 0.1)
        {
            self.saw_custom_page = true;
        }
        for page in &worksheet.pages {
            assert!(page.width.is_finite() && page.width > 0.0 && page.width <= 1_000_000.0);
            assert!(page.height.is_finite() && page.height > 0.0 && page.height <= 1_000_000.0);
        }
        self.unit_systems
            .insert(format!("{:?}", worksheet.settings.unit_system));
        self.show_units_values.insert(worksheet.settings.show_units);
        self.precisions.insert(worksheet.settings.precision);
        assert!((1..=15).contains(&worksheet.settings.precision));
        if !worksheet.metadata.is_empty() {
            self.metadata_nonempty += 1;
        }
        for value in worksheet.metadata.values() {
            if value.is_null() {
                self.metadata_types.insert("null");
            }
            if value.is_boolean() {
                self.metadata_types.insert("bool");
            }
            if value.is_number() {
                self.metadata_types.insert("number");
            }
            if value.is_string() {
                self.metadata_types.insert("string");
            }
            if value.is_array() {
                self.metadata_types.insert("array");
            }
            if value.is_object() {
                self.metadata_types.insert("object");
            }
        }
        let mut ids = BTreeSet::new();
        for (index, region) in worksheet.regions().iter().enumerate() {
            assert_eq!(region.id, index as u64);
            assert!(ids.insert(region.id));
            assert!(region.pos.x.is_finite() && region.pos.y.is_finite());
            match &region.kind {
                RegionKind::Math(_) => self.saw_math = true,
                RegionKind::Text(text) => {
                    self.saw_text = true;
                    assert!(text.chars().count() <= GenConfig::default().max_string_chars);
                }
                _ => {}
            }
            if let Some(size) = worksheet.region_size(region.id) {
                self.saw_size = true;
                assert!(size.width.is_finite() && size.width > 0.0);
                assert!(size.height.is_finite() && size.height > 0.0);
            } else {
                self.saw_no_size = true;
            }
            if worksheet.region_page(region.id).unwrap_or(0) != 0 {
                self.saw_nonzero_page = true;
            }
        }
        for pair in worksheet.in_reading_order().windows(2) {
            let page_a = worksheet.region_page(pair[0].id).unwrap_or(0);
            let page_b = worksheet.region_page(pair[1].id).unwrap_or(0);
            assert!(
                page_a < page_b
                    || (page_a == page_b
                        && (pair[0].pos.y < pair[1].pos.y
                            || (pair[0].pos.y == pair[1].pos.y && pair[0].pos.x <= pair[1].pos.x)))
            );
        }
    }
}

#[test]
fn fresh_seed_generators_cover_all_feature_categories() {
    let mut stats = FreshFeatureStats::default();
    for seed in 33_u64..=96 {
        if seed == 42 {
            continue;
        }
        let mut generator = Generator::from_seed(seed);
        let exprs = [
            generator.number_expr(),
            generator.number_expr(),
            generator.quantity_expr(),
            generator.quantity_expr(),
            generator.temperature_expr(),
            generator.temperature_expr(),
            generator.bool_expr(),
            generator.bool_expr(),
            generator.string_expr(),
            generator.string_expr(),
            generator.vector_expr(),
            generator.vector_expr(),
            generator.matrix_expr(),
            generator.range_expr(),
            generator.range_expr(),
            generator.index_expr(),
            generator.index_expr(),
            generator.array_builtin_expr(),
            generator.expr(),
            generator.expr(),
            generator.expr(),
        ];
        for expr in &exprs {
            stats.observe_expr(expr);
        }

        let script = Generator::from_seed(seed).source();
        for line in script.lines().filter(|line| !line.trim().is_empty()) {
            let statement = parse_statement(line)
                .unwrap_or_else(|error| panic!("seed={seed} line={line:?}: {error}"));
            stats.observe_statement(&statement);
        }
        stats.observe_worksheet(&Generator::from_seed(seed).worksheet());
    }

    assert!(stats.has_zero && stats.has_fractional && stats.has_negative);
    assert!(stats.has_pi && stats.has_e && stats.has_i && stats.has_j);
    for unit in ["°C", "degC", "°F", "degF"] {
        assert!(
            stats.affine_units.contains(unit),
            "missing affine unit {unit}; saw {:?}",
            stats.affine_units
        );
    }
    assert!(stats.has_temp_interval_op && stats.has_temp_point_diff);
    assert!(stats.has_prefixed_unit && !stats.units.is_empty());
    assert_eq!(stats.bin_ops.len(), 5, "bin ops: {:?}", stats.bin_ops);
    assert_eq!(
        stats.compare_ops.len(),
        6,
        "compare ops: {:?}",
        stats.compare_ops
    );
    assert_eq!(
        stats.logical_ops.len(),
        2,
        "logical ops: {:?}",
        stats.logical_ops
    );
    assert!(stats.has_neg && stats.has_not && stats.has_bool);
    assert!(stats.vector_empty && stats.vector_nonempty);
    assert!(stats.matrices > 0);
    assert!(stats.ranges_plain > 0 && stats.ranges_stepped > 0);
    assert!(stats.index_single > 0 && stats.index_double > 0);
    assert!(stats.has_to_unit && stats.has_if);
    for builtin in [
        "sin",
        "sqrt",
        "to_unit",
        "sum",
        "values",
        "rows",
        "cols",
        "length",
        "transpose",
        "dot",
        "cross",
        "min",
        "max",
        "if",
        "abs",
        "conj",
        "atan2",
        "mod",
        "re",
        "im",
        "arg",
    ] {
        assert!(
            stats.call_names.contains(builtin),
            "missing builtin {builtin}; saw {:?}",
            stats.call_names
        );
    }
    assert!(stats.strings.iter().any(String::is_empty));
    assert!(
        stats
            .strings
            .iter()
            .any(|text| text.chars().any(char::is_control))
    );
    assert!(stats.strings.iter().any(|text| !text.is_ascii()));
    assert_eq!(
        stats.statement_kinds,
        BTreeSet::from(["define", "define_function", "evaluate"])
    );
    assert!(
        stats
            .recursive_functions
            .iter()
            .any(|name| name.starts_with("fact")),
        "missing fact recursion; saw {:?}",
        stats.recursive_functions
    );
    assert!(
        stats
            .recursive_functions
            .iter()
            .any(|name| name.starts_with("fib")),
        "missing fib recursion; saw {:?}",
        stats.recursive_functions
    );
    assert!(stats.captures > 0, "missing lexical capture definitions");
    assert!(stats.saw_multi_page && stats.saw_text && stats.saw_math);
    assert!(stats.saw_size && stats.saw_no_size && stats.saw_nonzero_page);
    assert!(stats.saw_custom_page);
    assert_eq!(stats.unit_systems.len(), 3);
    assert_eq!(stats.show_units_values.len(), 2);
    assert!(stats.precisions.len() >= 3);
    assert!(stats.metadata_nonempty >= 4);
    for expected in ["null", "bool", "number", "string", "array", "object"] {
        assert!(
            stats.metadata_types.contains(expected),
            "metadata type {expected} missing; saw {:?}",
            stats.metadata_types
        );
    }
}

#[test]
fn fresh_seed_invalid_generators_fail_closed() {
    let configs = [
        GenConfig::default(),
        GenConfig {
            max_depth: 1,
            max_items: 1,
            max_script_lines: 2,
            max_regions: 1,
            max_pages: 1,
            max_range_len: 1,
            max_string_chars: 1,
        },
    ];
    for &seed in FRESH_SEEDS {
        for config in configs {
            let mut source_generator = Generator::new(seed, config);
            for index in 0..5 {
                let invalid = source_generator.invalid_source();
                assert!(!invalid.is_empty());
                expect_valid(check_invalid_source(
                    seed,
                    &format!("fresh invalid source {index}"),
                    &invalid,
                ));
            }
            let mut mcrab_generator = Generator::new(seed, config);
            for index in 0..4 {
                let bytes = mcrab_generator.invalid_mcrab_bytes();
                assert!(!bytes.is_empty());
                expect_valid(check_invalid_mcrab(
                    seed,
                    &format!("fresh invalid mcrab {index}"),
                    &bytes,
                ));
            }
        }
    }
}

#[test]
fn tight_default_and_capped_configs_enforce_generator_bounds() {
    let zero = GenConfig {
        max_depth: 0,
        max_items: 0,
        max_script_lines: 0,
        max_regions: 0,
        max_pages: 0,
        max_range_len: 0,
        max_string_chars: 0,
    };
    let ones = GenConfig {
        max_depth: 1,
        max_items: 1,
        max_script_lines: 1,
        max_regions: 1,
        max_pages: 1,
        max_range_len: 1,
        max_string_chars: 1,
    };
    let capped = GenConfig {
        max_depth: usize::MAX,
        max_items: usize::MAX,
        max_script_lines: usize::MAX,
        max_regions: usize::MAX,
        max_pages: usize::MAX,
        max_range_len: u64::MAX,
        max_string_chars: usize::MAX,
    };
    let configs = [zero, ones, GenConfig::default(), capped];
    let seeds = [33_u64, 55, 101, 202, 512, 1001];

    for raw_config in configs {
        let normalized = raw_config.normalized();
        for &seed in &seeds {
            let mut generator = Generator::new(seed, raw_config);
            let config = generator.config();
            assert_eq!(config, normalized, "seed={seed}");

            let exprs = [
                generator.number_expr(),
                generator.quantity_expr(),
                generator.temperature_expr(),
                generator.bool_expr(),
                generator.string_expr(),
                generator.vector_expr(),
                generator.matrix_expr(),
                generator.range_expr(),
                generator.index_expr(),
                generator.array_builtin_expr(),
                generator.expr(),
                generator.expr(),
            ];
            for (index, expr) in exprs.iter().enumerate() {
                let depth = expr_depth(expr);
                assert!(
                    depth <= config.max_depth + 5,
                    "seed={seed} expr={index} depth={depth} > {}+5; {expr:?}",
                    config.max_depth
                );
                let mut ranges = Vec::new();
                walk_expr(expr, 1, &mut |current, _| {
                    if let Expr::Range { .. } = current {
                        ranges.push(current.clone());
                    }
                });
                for range in ranges {
                    let value = Environment::new().eval(&range).unwrap_or_else(|error| {
                        panic!("seed={seed} range eval failed: {error}; {range:?}")
                    });
                    let Value::Range(range_value) = value else {
                        panic!("range expression did not evaluate to range: {range:?}");
                    };
                    assert!(
                        range_value.len() <= config.max_range_len as usize,
                        "seed={seed} range len {} > {}",
                        range_value.len(),
                        config.max_range_len
                    );
                }
                Environment::new().eval(expr).unwrap_or_else(|error| {
                    panic!("seed={seed} expr={index} failed: {error}; {expr:?}")
                });
            }

            let string_value = Environment::new()
                .eval(&exprs[4])
                .expect("string_expr evaluates");
            let Value::String(string_value) = string_value else {
                panic!("string_expr did not evaluate to string");
            };
            assert!(
                string_value.chars().count() <= config.max_string_chars,
                "seed={seed} string_expr length {} > {}",
                string_value.chars().count(),
                config.max_string_chars
            );
            match &exprs[5] {
                Expr::Vector(items) => assert!(
                    items.len() <= config.max_items,
                    "seed={seed} vector len {} > {}",
                    items.len(),
                    config.max_items
                ),
                other => panic!("vector_expr returned {other:?}"),
            }
            match &exprs[6] {
                Expr::Matrix { rows, cols, data } => {
                    assert!(*rows >= 2);
                    assert_eq!(data.len(), rows * cols);
                    assert!(
                        data.len() <= config.max_items.max(2),
                        "seed={seed} matrix len {} > {}",
                        data.len(),
                        config.max_items.max(2)
                    );
                }
                other => panic!("matrix_expr returned {other:?}"),
            }
            match &exprs[7] {
                Expr::Range { .. } => {
                    let value = Environment::new().eval(&exprs[7]).unwrap();
                    let Value::Range(range) = value else {
                        panic!("range_expr did not evaluate to range");
                    };
                    assert!(
                        range.len() <= config.max_range_len as usize,
                        "seed={seed} range_expr len {} > {}",
                        range.len(),
                        config.max_range_len
                    );
                }
                other => panic!("range_expr returned {other:?}"),
            }

            let source = generator.source();
            assert!(
                source.lines().count() <= config.max_script_lines,
                "seed={seed} script lines {} > {}",
                source.lines().count(),
                config.max_script_lines
            );
            expect_valid(check_source(
                seed,
                &format!("bounded script raw={raw_config:?}"),
                &source,
            ));

            let worksheet = generator.worksheet();
            assert!(worksheet.pages.len() <= config.max_pages);
            assert!(worksheet.regions().len() <= config.max_regions);
            assert!(worksheet.title.chars().count() <= config.max_string_chars);
            for region in worksheet.regions() {
                if let RegionKind::Text(text) = &region.kind {
                    assert!(text.chars().count() <= config.max_string_chars);
                }
                if let RegionKind::Math(statement) = &region.kind {
                    let body = match statement {
                        Statement::Define { expr, .. }
                        | Statement::GlobalDefine { expr, .. }
                        | Statement::Evaluate(expr) => expr,
                        Statement::DefineFunction { body, .. } => body,
                        Statement::SymbolicEval { expr, .. } => expr,
                    };
                    assert!(
                        expr_depth(body) <= config.max_depth + 5,
                        "seed={seed} worksheet statement depth {} > {}+5",
                        expr_depth(body),
                        config.max_depth
                    );
                }
            }
            expect_valid(check_mcrab_roundtrip(
                seed,
                &format!("bounded worksheet raw={raw_config:?}"),
                &worksheet,
            ));
        }
    }
}

#[test]
fn tight_config_string_cap_applies_to_generated_strings_excluding_unit_symbols() {
    let raw_config = GenConfig {
        max_depth: 0,
        max_items: 0,
        max_script_lines: 0,
        max_regions: 0,
        max_pages: 0,
        max_range_len: 0,
        max_string_chars: 0,
    };
    let config = raw_config.normalized();
    assert_eq!(config.max_string_chars, 1);

    let mut violations = Vec::new();
    for seed in 33_u64..=44 {
        let mut generator = Generator::new(seed, raw_config);
        let exprs = [
            ("number_expr", generator.number_expr()),
            ("quantity_expr", generator.quantity_expr()),
            ("temperature_expr", generator.temperature_expr()),
            ("bool_expr", generator.bool_expr()),
            ("string_expr", generator.string_expr()),
            ("vector_expr", generator.vector_expr()),
            ("matrix_expr", generator.matrix_expr()),
            ("index_expr", generator.index_expr()),
            ("array_builtin_expr", generator.array_builtin_expr()),
        ];
        for (label, expr) in &exprs {
            collect_string_violations(
                expr,
                config.max_string_chars,
                &format!("seed={seed} {label}"),
                &mut violations,
            );
        }

        let source = Generator::new(seed, raw_config).source();
        for (line_index, line) in source
            .lines()
            .filter(|line| !line.trim().is_empty())
            .enumerate()
        {
            let statement = parse_statement(line).unwrap();
            let expr = match &statement {
                Statement::Define { expr, .. }
                | Statement::GlobalDefine { expr, .. }
                | Statement::Evaluate(expr) => expr,
                Statement::DefineFunction { body, .. } => body,
                Statement::SymbolicEval { expr, .. } => expr,
            };
            collect_string_violations(
                expr,
                config.max_string_chars,
                &format!("seed={seed} source line {}", line_index + 1),
                &mut violations,
            );
        }

        let worksheet = Generator::new(seed, raw_config).worksheet();
        if worksheet.title.chars().count() > config.max_string_chars {
            violations.push(format!(
                "seed={seed} worksheet.title {:?} has {} chars > max_string_chars {}",
                worksheet.title,
                worksheet.title.chars().count(),
                config.max_string_chars
            ));
        }
        for region in worksheet.regions() {
            match &region.kind {
                RegionKind::Text(text) => {
                    if text.chars().count() > config.max_string_chars {
                        violations.push(format!(
                            "seed={seed} region {} text {:?} has {} chars > max_string_chars {}",
                            region.id,
                            text,
                            text.chars().count(),
                            config.max_string_chars
                        ));
                    }
                }
                RegionKind::Math(statement) => {
                    let expr = match statement {
                        Statement::Define { expr, .. }
                        | Statement::GlobalDefine { expr, .. }
                        | Statement::Evaluate(expr) => expr,
                        Statement::DefineFunction { body, .. } => body,
                        Statement::SymbolicEval { expr, .. } => expr,
                    };
                    collect_string_violations(
                        expr,
                        config.max_string_chars,
                        &format!("seed={seed} region {}", region.id),
                        &mut violations,
                    );
                }
                _ => {}
            }
        }
    }
    if let Some(first) = violations.first() {
        panic!(
            "expected generated non-unit strings to respect max_string_chars={}; {} violation(s), first: {first}",
            config.max_string_chars,
            violations.len()
        );
    }
}

#[test]
fn index_expr_matrix_respects_default_max_items() {
    let config = GenConfig::default();
    let mut generator = Generator::new(40, config);
    let _ = generator.number_expr();
    let _ = generator.quantity_expr();
    let _ = generator.temperature_expr();
    let _ = generator.bool_expr();
    let _ = generator.string_expr();
    let _ = generator.vector_expr();
    let _ = generator.matrix_expr();
    let _ = generator.range_expr();
    let index = generator.index_expr();
    let mut violations = Vec::new();
    collect_item_violations(&index, &config, "index_expr", &mut violations);
    if let Some(first) = violations.first() {
        panic!(
            "expected index_expr matrix targets to respect max_items={}; {} violation(s), first: {first}",
            config.max_items,
            violations.len()
        );
    }
}

#[test]
fn tight_array_builtin_cross_vectors_respect_max_items() {
    let raw_config = GenConfig {
        max_depth: 0,
        max_items: 0,
        max_script_lines: 0,
        max_regions: 0,
        max_pages: 0,
        max_range_len: 0,
        max_string_chars: 0,
    };
    let config = raw_config.normalized();
    assert_eq!(config.max_items, 1);

    let mut generator = Generator::new(34, raw_config);
    let _ = generator.number_expr();
    let _ = generator.quantity_expr();
    let _ = generator.temperature_expr();
    let _ = generator.bool_expr();
    let _ = generator.string_expr();
    let _ = generator.vector_expr();
    let _ = generator.matrix_expr();
    let _ = generator.range_expr();
    let _ = generator.index_expr();
    let builtin = generator.array_builtin_expr();
    let mut violations = Vec::new();
    collect_item_violations(&builtin, &config, "array_builtin_expr", &mut violations);
    if let Some(first) = violations.first() {
        panic!(
            "expected array_builtin_expr nested vectors to respect max_items={}; {} violation(s), first: {first}",
            config.max_items,
            violations.len()
        );
    }
}

#[test]
fn tight_script_template_vectors_and_matrices_respect_max_items() {
    let raw_config = GenConfig {
        max_items: 0,
        ..GenConfig::default()
    };
    let config = raw_config.normalized();
    assert_eq!(config.max_items, 1);

    let script = Generator::new(37, raw_config).source();
    let mut violations = Vec::new();
    for (index, line) in script
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        let statement = parse_statement(line).unwrap();
        let expr = match &statement {
            Statement::Define { expr, .. }
            | Statement::GlobalDefine { expr, .. }
            | Statement::Evaluate(expr) => expr,
            Statement::DefineFunction { body, .. } => body,
            Statement::SymbolicEval { expr, .. } => expr,
        };
        collect_item_violations(
            expr,
            &config,
            &format!("script line {}", index + 1),
            &mut violations,
        );
    }
    if let Some(first) = violations.first() {
        panic!(
            "expected script template vectors/matrices to respect max_items={}; {} violation(s), first: {first}",
            config.max_items,
            violations.len()
        );
    }
}

// ---------------------------------------------------------------------------
// Source writer
// ---------------------------------------------------------------------------

#[test]
fn source_writer_round_trips_all_expr_and_statement_variants() {
    let mut expressions: Vec<(String, Expr)> = vec![
        ("number zero".to_string(), number(0.0)),
        ("number frac".to_string(), number(1.25)),
        ("bool true".to_string(), Expr::Bool(true)),
        ("bool false".to_string(), Expr::Bool(false)),
        (
            "string escaped".to_string(),
            Expr::String("line\n\"quote\" \\ \0 é 😀".to_string()),
        ),
        (
            "affine pos".to_string(),
            Expr::AffineQuantity {
                value: 20.0,
                unit: "°C".to_string(),
            },
        ),
        (
            "affine neg".to_string(),
            Expr::AffineQuantity {
                value: -40.0,
                unit: "degF".to_string(),
            },
        ),
        (
            "affine zero".to_string(),
            Expr::AffineQuantity {
                value: 0.0,
                unit: "degC".to_string(),
            },
        ),
        ("ident".to_string(), ident("x")),
        ("ident pi".to_string(), ident("pi")),
        ("ident i".to_string(), ident("i")),
        ("ident j".to_string(), ident("j")),
        ("neg".to_string(), Expr::Neg(Box::new(ident("x")))),
        ("not".to_string(), Expr::Not(Box::new(Expr::Bool(false)))),
        ("call 0".to_string(), call("zero", vec![])),
        ("call 1".to_string(), call("sqrt", vec![number(9.0)])),
        (
            "call N".to_string(),
            call(
                "max",
                vec![number(1.0), number(2.0), number(3.0), number(4.0)],
            ),
        ),
        ("vector empty".to_string(), Expr::Vector(vec![])),
        (
            "vector".to_string(),
            Expr::Vector(vec![
                number(1.0),
                Expr::Bool(true),
                Expr::String("x".to_string()),
            ]),
        ),
        (
            "matrix 2x2".to_string(),
            Expr::Matrix {
                rows: 2,
                cols: 2,
                data: vec![number(1.0), number(2.0), number(3.0), number(4.0)],
            },
        ),
        (
            "matrix 2x3".to_string(),
            Expr::Matrix {
                rows: 2,
                cols: 3,
                data: vec![
                    number(1.0),
                    number(2.0),
                    number(3.0),
                    number(4.0),
                    number(5.0),
                    number(6.0),
                ],
            },
        ),
        (
            "range plain".to_string(),
            Expr::Range {
                start: Box::new(number(0.0)),
                next: None,
                end: Box::new(number(4.0)),
            },
        ),
        (
            "range stepped".to_string(),
            Expr::Range {
                start: Box::new(number(0.0)),
                next: Some(Box::new(number(2.0))),
                end: Box::new(number(10.0)),
            },
        ),
        (
            "index 1d".to_string(),
            Expr::Index {
                target: Box::new(ident("v")),
                indices: vec![number(0.0)],
            },
        ),
        (
            "index 2d".to_string(),
            Expr::Index {
                target: Box::new(ident("A")),
                indices: vec![number(0.0), number(1.0)],
            },
        ),
    ];
    for (label, op) in [
        ("add", BinOp::Add),
        ("sub", BinOp::Sub),
        ("mul", BinOp::Mul),
        ("div", BinOp::Div),
        ("pow", BinOp::Pow),
    ] {
        expressions.push((format!("binary {label}"), bin(op, ident("a"), ident("b"))));
    }
    for (label, op) in [
        ("eq", CompareOp::Eq),
        ("ne", CompareOp::Ne),
        ("lt", CompareOp::Lt),
        ("le", CompareOp::Le),
        ("gt", CompareOp::Gt),
        ("ge", CompareOp::Ge),
    ] {
        expressions.push((
            format!("compare {label}"),
            compare(op, ident("a"), ident("b")),
        ));
    }
    for (label, op) in [("and", LogicalOp::And), ("or", LogicalOp::Or)] {
        expressions.push((
            format!("logical {label}"),
            logical(op, Expr::Bool(true), Expr::Bool(false)),
        ));
    }

    for (index, (label, expr)) in expressions.iter().enumerate() {
        let source = expr_to_source(expr);
        assert!(
            !source.contains('·'),
            "{label} source used typographic multiplication: {source}"
        );
        assert!(!source.contains('\n') && !source.contains('\r'), "{label}");
        assert_eq!(
            parse_statement(&source).unwrap(),
            Statement::Evaluate(expr.clone()),
            "roundtrip mismatch for {label}: {source}"
        );
        expect_valid(check_parser_roundtrip_expr(index as u64, label, expr));
    }

    for bad_matrix in [
        Expr::Matrix {
            rows: 0,
            cols: 2,
            data: vec![number(1.0), number(2.0)],
        },
        Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![number(1.0)],
        },
        Expr::Matrix {
            rows: usize::MAX,
            cols: 2,
            data: vec![],
        },
    ] {
        let source = expr_to_source(&bad_matrix);
        assert!(source.starts_with('[') && source.ends_with(']'));
        assert!(
            matches!(
                parse_statement(&source),
                Ok(Statement::Evaluate(Expr::Vector(_)))
            ),
            "malformed matrix fallback should degrade to parseable vector: {source}"
        );
    }

    let statements = [
        Statement::Define {
            name: "x".to_string(),
            expr: number(1.0),
        },
        Statement::Define {
            name: "L".to_string(),
            expr: bin(BinOp::Mul, number(2.0), ident("m")),
        },
        Statement::DefineFunction {
            name: "zero".to_string(),
            params: vec![],
            body: number(42.0),
        },
        Statement::DefineFunction {
            name: "one".to_string(),
            params: vec!["x".to_string()],
            body: ident("x"),
        },
        Statement::DefineFunction {
            name: "three".to_string(),
            params: vec!["x".to_string(), "y".to_string(), "z".to_string()],
            body: bin(
                BinOp::Add,
                bin(BinOp::Add, ident("x"), ident("y")),
                ident("z"),
            ),
        },
        Statement::Evaluate(bin(
            BinOp::Pow,
            bin(BinOp::Add, number(1.0), number(2.0)),
            number(2.0),
        )),
    ];
    for (index, statement) in statements.iter().enumerate() {
        let source = statement_to_source(statement);
        assert!(!source.contains('·'));
        assert!(!source.contains('\n') && !source.contains('\r'));
        assert_eq!(
            parse_statement(&source).unwrap(),
            *statement,
            "statement source roundtrip mismatch: {source}"
        );
        expect_valid(check_parser_roundtrip_statement(
            index as u64,
            &format!("statement variant {index}"),
            statement,
        ));
    }
}

#[test]
fn source_writer_preserves_non_associative_precedence_and_never_uses_typographic_mul() {
    let a = ident("a");
    let b = ident("b");
    let c = ident("c");

    let left_sub = bin(BinOp::Sub, bin(BinOp::Sub, a.clone(), b.clone()), c.clone());
    let right_sub = bin(BinOp::Sub, a.clone(), bin(BinOp::Sub, b.clone(), c.clone()));
    let left_pow = bin(BinOp::Pow, bin(BinOp::Pow, a.clone(), b.clone()), c.clone());
    let right_pow = bin(BinOp::Pow, a.clone(), bin(BinOp::Pow, b.clone(), c.clone()));

    assert_ne!(expr_to_source(&left_sub), expr_to_source(&right_sub));
    assert_ne!(expr_to_source(&left_pow), expr_to_source(&right_pow));
    for (index, expr) in [&left_sub, &right_sub, &left_pow, &right_pow]
        .into_iter()
        .enumerate()
    {
        let source = expr_to_source(expr);
        assert!(!source.contains('·'));
        assert_eq!(
            parse_statement(&source).unwrap(),
            Statement::Evaluate(expr.clone()),
            "precedence roundtrip mismatch for case {index}: {source}"
        );
        expect_valid(check_parser_roundtrip_expr(
            index as u64,
            "precedence",
            expr,
        ));
    }

    let multiplication = expr_to_source(&bin(BinOp::Mul, a, b));
    assert_eq!(multiplication, "((a) * (b))");
    assert!(multiplication.contains('*'));
    assert!(!multiplication.contains('·'));
}

#[test]
fn source_quoting_escapes_c0_c1_controls_and_preserves_unicode() {
    let mut all_controls = String::new();
    for code in 0_u32..=0x9F {
        if let Some(character) = char::from_u32(code) {
            all_controls.push(character);
        }
    }
    all_controls.push_str("\"\\ café Ω µ °C 日本語 😀");

    let quoted = quote_string_literal(&all_controls);
    assert!(quoted.starts_with('"') && quoted.ends_with('"'));
    assert!(
        !quoted.chars().any(char::is_control),
        "quoted literal contains a raw control character"
    );
    assert_eq!(quoted, string_literal(&all_controls));
    assert_eq!(
        parse_statement(&quoted).unwrap(),
        Statement::Evaluate(Expr::String(all_controls.clone()))
    );
    expect_valid(check_parser_roundtrip_expr(
        7,
        "all controls string",
        &Expr::String(all_controls),
    ));

    assert_eq!(quote_string_literal("\0"), "\"\\0\"");
    assert_eq!(quote_string_literal("\n\r\t"), "\"\\n\\r\\t\"");
    assert_eq!(quote_string_literal("\""), "\"\\\"\"");
    assert_eq!(quote_string_literal("\\"), "\"\\\\\"");
    assert_eq!(quote_string_literal("\u{1}"), "\"\\u{1}\"");
    assert_eq!(quote_string_literal("\u{7f}"), "\"\\u{7f}\"");
    assert_eq!(quote_string_literal("\u{80}"), "\"\\u{80}\"");
    assert_eq!(quote_string_literal("\u{85}"), "\"\\u{85}\"");
    assert_eq!(quote_string_literal("\u{9f}"), "\"\\u{9f}\"");

    let unicode = quote_string_literal("café Ω µ °C 日本語 😀");
    assert!(unicode.contains("café"));
    assert!(unicode.contains("😀"));
    assert!(!unicode.contains("\\u{e9}"));
    assert!(!unicode.chars().any(char::is_control));
}

#[test]
fn generated_scripts_statements_round_trip_to_equivalent_ast_and_semantics() {
    for &seed in FRESH_SEEDS.iter().take(8) {
        let script = Generator::from_seed(seed).source();
        let lines: Vec<&str> = script
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        let mut rendered_lines = Vec::with_capacity(lines.len());
        for line in &lines {
            let statement = parse_statement(line).unwrap_or_else(|error| {
                panic!("seed={seed} line={line:?} failed to parse: {error}")
            });
            let rendered = statement_to_source(&statement);
            assert_eq!(
                parse_statement(&rendered).unwrap(),
                statement,
                "seed={seed} rendered statement mismatch: {rendered}"
            );
            rendered_lines.push(rendered);
        }
        let rendered_script = rendered_lines.join("\n");
        assert_eq!(
            rendered_script,
            script.trim_end_matches('\n'),
            "seed={seed} rendered script differs only by trailing newline"
        );

        let evaluate = |source: &str| -> Vec<Result<Value, ValueError>> {
            let mut env = Environment::new();
            source
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| {
                    let statement = parse_statement(line)
                        .unwrap_or_else(|error| panic!("seed={seed} line={line:?}: {error}"));
                    env.exec(&statement)
                })
                .collect()
        };
        let original = evaluate(&script);
        let replayed = evaluate(&rendered_script);
        assert_eq!(original, replayed, "seed={seed} semantics diverged");
        assert!(
            original.iter().all(Result::is_ok),
            "seed={seed} generated script had evaluation errors: {original:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

#[test]
fn harness_valid_fixtures_return_ok_across_all_checks_and_are_repeatable() {
    let seed = 0x5EED_1234;
    let context = "valid fixture";

    for source in ["1", "3 + 4i", "1 m", "20 °C", "true", "\"line\\n\""] {
        let value = eval_expr(source);
        let first = expect_valid(check_value_format(seed, context, &value));
        let second = expect_valid(check_value_format(seed, context, &value));
        assert_eq!(first, second);
        assert_eq!(first, format_value(&value, &FormatOptions::default()));
        assert!(!first.is_empty());
        assert!(!first.chars().any(char::is_control));
    }

    for source in ["1 + 2 * 3 ^ 2", "1 m + 25 cm", "(3 + 4i)^2"] {
        let expr = parse_expr(source);
        expect_valid(check_parser_roundtrip_expr(seed, context, &expr));
        expect_valid(check_parser_roundtrip_expr(seed, context, &expr));
        let layout_a = expect_valid(check_layout_expr(seed, context, &expr));
        let layout_b = expect_valid(check_layout_expr(seed, context, &expr));
        assert_eq!(layout_a, layout_b);
        let metrics = layout_a.metrics();
        assert!(metrics.width.0.is_finite() && metrics.width.0 >= 0.0);
        assert!(metrics.height.0.is_finite() && metrics.height.0 >= 0.0);
        assert!(metrics.baseline.0.is_finite() && metrics.baseline.0 >= 0.0);
        assert!(metrics.baseline.0 <= metrics.height.0 + 1e-4);
    }

    let statement = parse_statement("f(x) := x^2 + 1").unwrap();
    expect_valid(check_parser_roundtrip_statement(seed, context, &statement));
    expect_valid(check_parser_roundtrip_statement(seed, context, &statement));

    let script = "a := 2\nb := a * 3\nb + 1 =";
    let values_a = expect_valid(check_source(seed, context, script));
    let values_b = expect_valid(check_source(seed, context, script));
    assert_eq!(values_a, values_b);
    assert_eq!(values_a.len(), 3);

    let worksheet = evaluable_multipage_worksheet();
    let eval_a = expect_valid(check_worksheet_eval(seed, context, &worksheet));
    let eval_b = expect_valid(check_worksheet_eval(seed, context, &worksheet));
    assert_eq!(eval_a, eval_b);
    assert_eq!(eval_a.len(), 2);
    assert_eq!(format_value(&eval_a[0], &FormatOptions::default()), "2");
    assert_eq!(format_value(&eval_a[1], &FormatOptions::default()), "3");

    let bytes_a = expect_valid(check_mcrab_roundtrip(seed, context, &worksheet));
    let bytes_b = expect_valid(check_mcrab_roundtrip(seed, context, &worksheet));
    assert_eq!(bytes_a, bytes_b);
    assert!(bytes_a.starts_with(b"{\n"));
    assert!(bytes_a.ends_with(b"}\n"));
    assert!(!bytes_a.contains(&b'\r'));
    let loaded_a = expect_valid(check_mcrab_bytes_roundtrip(seed, context, &bytes_a));
    let loaded_b = expect_valid(check_mcrab_bytes_roundtrip(seed, context, &bytes_a));
    assert_eq!(loaded_a, worksheet);
    assert_eq!(loaded_a, loaded_b);

    expect_valid(check_invalid_source(seed, context, "1 +"));
    expect_valid(check_invalid_source(seed, context, "1 +"));
    expect_valid(check_invalid_mcrab(seed, context, b"{}"));
    expect_valid(check_invalid_mcrab(seed, context, b"{}"));

    let error_a = expect_valid(check_eval_error(seed, context, "1 / 0"));
    let error_b = expect_valid(check_eval_error(seed, context, "1 / 0"));
    assert_eq!(error_a, error_b);
    assert!(matches!(error_a, ValueError::DivisionByZero));

    let recursion = "loop(n) := if(n == 0, 0, loop(n - 1))\nloop(1000)";
    expect_valid(check_recursion_limit(seed, context, recursion));
    expect_valid(check_recursion_limit(seed, context, recursion));

    let expr = parse_expr("1 m + 25 cm");
    expect_valid(check_quantity_adapter(seed, context, &expr));
    expect_valid(check_quantity_adapter(seed, context, &expr));
}

#[test]
fn harness_failure_contract_for_every_check_family() {
    let seed = 0xD15C_0EED;

    let function = FunctionValue::new(
        Some("f".to_string()),
        vec!["bad\u{85}param".to_string()],
        Arc::new(Expr::Number(1.0)),
        Arc::new(HashMap::new()),
    );
    let bad_value = Value::Function(Arc::new(function));
    let failure = expect_failure_pair(
        check_value_format(seed, "value format", &bad_value),
        check_value_format(seed, "value format", &bad_value),
        seed,
        "value format",
        true,
    );
    assert!(failure.detail.contains("control character"), "{failure:?}");

    let bad_ident = ident("bad\nname");
    let failure = expect_failure_pair(
        check_layout_expr(seed, "layout control", &bad_ident),
        check_layout_expr(seed, "layout control", &bad_ident),
        seed,
        "layout control",
        true,
    );
    assert!(failure.detail.contains("control character"), "{failure:?}");

    let invalid_expr = ident("@");
    let failure = expect_failure_pair(
        check_parser_roundtrip_expr(seed, "expr parse failure", &invalid_expr),
        check_parser_roundtrip_expr(seed, "expr parse failure", &invalid_expr),
        seed,
        "expr parse failure",
        true,
    );
    assert!(failure.detail.contains("failed to parse"), "{failure:?}");
    assert_eq!(failure.source.as_deref(), Some("@"));

    let mismatch_expr = Expr::Matrix {
        rows: 1,
        cols: 2,
        data: vec![number(1.0), number(2.0)],
    };
    let failure = expect_failure_pair(
        check_parser_roundtrip_expr(seed, "expr mismatch", &mismatch_expr),
        check_parser_roundtrip_expr(seed, "expr mismatch", &mismatch_expr),
        seed,
        "expr mismatch",
        true,
    );
    assert!(failure.detail.contains("roundtrip mismatch"), "{failure:?}");
    assert_eq!(failure.source.as_deref(), Some("[(1), (2)]"));

    let bad_statement = Statement::Define {
        name: "bad name".to_string(),
        expr: number(1.0),
    };
    let statement_source = statement_to_source(&bad_statement);
    let failure = expect_failure_pair(
        check_parser_roundtrip_statement(seed, "statement source", &bad_statement),
        check_parser_roundtrip_statement(seed, "statement source", &bad_statement),
        seed,
        "statement source",
        true,
    );
    assert!(
        failure.detail.contains("statement source failed to parse"),
        "{failure:?}"
    );
    assert_eq!(failure.source.as_deref(), Some(statement_source.as_str()));

    let bad_source = "a := 1\nb := missing + a";
    let failure = expect_failure_pair(
        check_source(seed, "line two failure", bad_source),
        check_source(seed, "line two failure", bad_source),
        seed,
        "line two failure",
        true,
    );
    assert!(
        failure.detail.contains("line 2 failed to evaluate"),
        "{failure:?}"
    );
    assert_eq!(failure.source.as_deref(), Some(bad_source));

    let mut bad_worksheet = Worksheet::new("bad statement worksheet");
    bad_worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::Define {
            name: "bad name".to_string(),
            expr: number(1.0),
        }),
    );
    let failure = expect_failure_pair(
        check_worksheet_eval(seed, "worksheet roundtrip", &bad_worksheet),
        check_worksheet_eval(seed, "worksheet roundtrip", &bad_worksheet),
        seed,
        "worksheet roundtrip/region-0",
        true,
    );
    assert!(
        failure.detail.contains("statement source failed to parse"),
        "{failure:?}"
    );

    let mut missing_worksheet = Worksheet::new("missing variable worksheet");
    missing_worksheet.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(ident("missing"))),
    );
    let failure = expect_failure_pair(
        check_worksheet_eval(seed, "worksheet eval", &missing_worksheet),
        check_worksheet_eval(seed, "worksheet eval", &missing_worksheet),
        seed,
        "worksheet eval",
        true,
    );
    assert!(
        failure
            .detail
            .contains("failed to evaluate in reading order"),
        "{failure:?}"
    );
    assert!(failure.detail.contains("region 0"), "{failure:?}");

    let mut invalid_model = Worksheet::new("invalid model");
    invalid_model.add(
        Position::default(),
        RegionKind::Math(Statement::Define {
            name: "bad name".to_string(),
            expr: number(1.0),
        }),
    );
    let failure = expect_failure_pair(
        check_mcrab_roundtrip(seed, "mcrab model", &invalid_model),
        check_mcrab_roundtrip(seed, "mcrab model", &invalid_model),
        seed,
        "mcrab model",
        false,
    );
    assert!(
        failure.detail.contains("to_mcrab_string failed"),
        "{failure:?}"
    );

    let invalid_mcrab = b"{".as_slice();
    let failure = expect_failure_pair(
        check_mcrab_bytes_roundtrip(seed, "mcrab bytes", invalid_mcrab),
        check_mcrab_bytes_roundtrip(seed, "mcrab bytes", invalid_mcrab),
        seed,
        "mcrab bytes",
        true,
    );
    assert!(
        failure.detail.contains("input mcrab failed to load"),
        "{failure:?}"
    );
    assert_eq!(failure.source.as_deref(), Some("{"));

    let valid_source = "true";
    let failure = expect_failure_pair(
        check_invalid_source(seed, "invalid source", valid_source),
        check_invalid_source(seed, "invalid source", valid_source),
        seed,
        "invalid source",
        true,
    );
    assert!(
        failure.detail.contains("expected parse error"),
        "{failure:?}"
    );
    assert_eq!(failure.source.as_deref(), Some(valid_source));

    let valid_worksheet = evaluable_multipage_worksheet();
    let valid_bytes = to_mcrab_bytes(&valid_worksheet).unwrap();
    let valid_text = String::from_utf8_lossy(&valid_bytes).into_owned();
    let failure = expect_failure_pair(
        check_invalid_mcrab(seed, "invalid mcrab", &valid_bytes),
        check_invalid_mcrab(seed, "invalid mcrab", &valid_bytes),
        seed,
        "invalid mcrab",
        true,
    );
    assert!(
        failure.detail.contains("expected mcrab rejection"),
        "{failure:?}"
    );
    assert_eq!(failure.source.as_deref(), Some(valid_text.as_str()));

    let no_error_source = "x := 1";
    let failure = expect_failure_pair(
        check_eval_error(seed, "eval error", no_error_source),
        check_eval_error(seed, "eval error", no_error_source),
        seed,
        "eval error",
        true,
    );
    assert!(
        failure
            .detail
            .contains("expected an evaluation error but every statement succeeded"),
        "{failure:?}"
    );
    assert_eq!(failure.source.as_deref(), Some(no_error_source));

    let non_recursive_error = "1 / 0";
    let failure = expect_failure_pair(
        check_recursion_limit(seed, "recursion wrong error", non_recursive_error),
        check_recursion_limit(seed, "recursion wrong error", non_recursive_error),
        seed,
        "recursion wrong error",
        true,
    );
    assert!(
        failure
            .detail
            .contains("expected RecursionLimitExceeded, got DivisionByZero"),
        "{failure:?}"
    );
    assert_eq!(failure.source.as_deref(), Some(non_recursive_error));

    let succeeding_source = "1 + 1";
    let failure = expect_failure_pair(
        check_recursion_limit(seed, "recursion success", succeeding_source),
        check_recursion_limit(seed, "recursion success", succeeding_source),
        seed,
        "recursion success",
        true,
    );
    assert!(
        failure
            .detail
            .contains("expected an evaluation error but every statement succeeded"),
        "{failure:?}"
    );
    assert_eq!(failure.source.as_deref(), Some(succeeding_source));
}

#[test]
fn harness_value_format_layout_and_control_sanitization() {
    let controls: String = (0_u32..=0x9F).filter_map(char::from_u32).collect();
    let control_string = format!("{controls} printable \"quote\" \\ slash é 😀");
    let value = Value::String(control_string);
    let display = expect_valid(check_value_format(77, "all controls", &value));
    assert!(!display.is_empty());
    assert!(
        !display.chars().any(char::is_control),
        "display leaked raw controls: {display:?}"
    );
    assert_eq!(display, format_value(&value, &FormatOptions::default()));
    assert_eq!(
        display,
        expect_valid(check_value_format(77, "all controls", &value))
    );

    let values = [
        eval_expr("1 / 3"),
        eval_expr("3 + 4i"),
        eval_expr("1 m"),
        eval_expr("20 °C"),
        eval_expr("true"),
        eval_expr("[1, 2; 3, 4]"),
        eval_expr("0, 2 .. 10"),
        Value::Error(Box::new(ValueError::DivisionByZero)),
        Value::Undefined,
        value,
    ];
    for (index, value) in values.iter().enumerate() {
        let first = expect_valid(check_value_format(index as u64, "format matrix", value));
        let second = expect_valid(check_value_format(index as u64, "format matrix", value));
        assert_eq!(first, second);
        assert!(!first.chars().any(char::is_control), "{first:?}");
    }

    let expr = parse_expr("(1 + 2) * (3 - 4) / (5 ^ 2)");
    let layout_a = expect_valid(check_layout_expr(88, "layout", &expr));
    let layout_b = expect_valid(check_layout_expr(88, "layout", &expr));
    assert_eq!(layout_a, layout_b);
    let metrics = layout_a.metrics();
    assert!(metrics.width.0.is_finite() && metrics.width.0 >= 0.0);
    assert!(metrics.height.0.is_finite() && metrics.height.0 >= 0.0);
    assert!(metrics.baseline.0.is_finite() && metrics.baseline.0 >= 0.0);
    assert!(metrics.baseline.0 <= metrics.height.0 + 1e-4);
}

#[test]
fn harness_mcrab_round_trip_idempotence_and_invalid_bytes() {
    let worksheet = evaluable_multipage_worksheet();
    let bytes_a = expect_valid(check_mcrab_roundtrip(91, "idempotence", &worksheet));
    let bytes_b = expect_valid(check_mcrab_roundtrip(91, "idempotence", &worksheet));
    assert_eq!(bytes_a, bytes_b);
    assert!(bytes_a.starts_with(b"{\n"));
    assert!(bytes_a.ends_with(b"}\n"));
    assert!(!bytes_a.contains(&b'\r'));
    assert!(!bytes_a.ends_with(b"\n\n"));
    assert!(!bytes_a.starts_with(&[0xEF, 0xBB, 0xBF]));

    let loaded = expect_valid(check_mcrab_bytes_roundtrip(91, "canonical", &bytes_a));
    assert_eq!(loaded, worksheet);
    let bytes_c = expect_valid(check_mcrab_bytes_roundtrip(91, "canonical", &bytes_a));
    assert_eq!(bytes_c, loaded);

    let text = std::str::from_utf8(&bytes_a).unwrap();
    let crlf = text.replace('\n', "\r\n");
    let padded = format!(" \r\n\t{crlf}\r\n ");
    let loaded_crlf = expect_valid(check_mcrab_bytes_roundtrip(91, "crlf", padded.as_bytes()));
    assert_eq!(loaded_crlf, worksheet);
    assert_eq!(
        to_mcrab_bytes(&loaded_crlf).unwrap(),
        bytes_a,
        "non-canonical CRLF bytes must canonicalize to identical bytes"
    );

    let invalid_inputs: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"{}".to_vec(),
        b"\xEF\xBB\xBF{}".to_vec(),
        b"{\"format\":\"mathcrab.worksheet\"}".to_vec(),
        vec![0xFF, 0x00, 0x7B],
        b"{\"format\":\"mathcrab.worksheet\",\"version\":99}".to_vec(),
    ];
    for (index, input) in invalid_inputs.iter().enumerate() {
        expect_valid(check_invalid_mcrab(
            92,
            &format!("invalid bytes {index}"),
            input,
        ));
        let failure =
            check_mcrab_bytes_roundtrip(92, &format!("reject invalid bytes {index}"), input)
                .expect_err("invalid bytes should not round-trip");
        assert_eq!(failure.seed, 92);
        assert!(failure.source.is_some());
        assert!(!failure.detail.is_empty());
    }
}

#[test]
fn harness_worksheet_eval_multi_page_reading_order_and_failures() {
    let worksheet = evaluable_multipage_worksheet();
    assert_eq!(worksheet.pages.len(), 2);
    assert_eq!(worksheet.region_page(0), Some(0));
    assert_eq!(worksheet.region_page(2), Some(1));
    let values_a = expect_valid(check_worksheet_eval(99, "multi-page", &worksheet));
    let values_b = expect_valid(check_worksheet_eval(99, "multi-page", &worksheet));
    assert_eq!(values_a, values_b);
    assert_eq!(values_a.len(), 2);
    assert_eq!(format_value(&values_a[0], &FormatOptions::default()), "2");
    assert_eq!(format_value(&values_a[1], &FormatOptions::default()), "3");

    let mut broken = evaluable_multipage_worksheet();
    let id = broken.add(
        Position { x: 0.0, y: 100.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(number(1.0)),
            rhs: Box::new(number(0.0)),
        })),
    );
    assert_eq!(id, 3);
    assert!(broken.set_region_page(id, 1));
    let failure = check_worksheet_eval(99, "broken", &broken).unwrap_err();
    assert_eq!(failure.seed, 99);
    assert_eq!(failure.context, "broken");
    assert!(failure.source.is_some());
    assert!(
        failure
            .detail
            .contains("failed to evaluate in reading order"),
        "{failure:?}"
    );
    assert!(failure.detail.contains("region 3"), "{failure:?}");
}

#[test]
fn harness_recursion_limit_worker_and_no_leaked_state() {
    let recursive_sources = [
        "loop(n) := if(n == 0, 0, loop(n - 1))\nloop(1000)",
        "fact(n) := if(n <= 1, 1, n * fact(n - 1))\nfact(1000)",
        "fib(n) := if(n <= 1, n, fib(n - 1) + fib(n - 2))\nfib(1000)",
    ];
    for (index, source) in recursive_sources.iter().enumerate() {
        let seed = 120 + index as u64;
        expect_valid(check_recursion_limit(seed, "recursion limit", source));
        expect_valid(check_recursion_limit(seed, "recursion limit", source));
        let error = expect_valid(check_eval_error(seed, "recursion direct", source));
        match error {
            ValueError::RecursionLimitExceeded { name, limit } => {
                assert_eq!(limit, MAX_CALL_DEPTH);
                assert!(!name.is_empty());
            }
            other => panic!("expected RecursionLimitExceeded, got {other:?}"),
        }
    }

    // A normal recursive script must still evaluate after repeated worker
    // checks; no environment or depth state may leak across calls.
    let normal = "fact(n) := if(n <= 1, 1, n * fact(n - 1))\nfact(5)";
    let values = expect_valid(check_source(131, "after recursion", normal));
    assert_eq!(values.len(), 2);
    assert_eq!(
        format_value(values.last().unwrap(), &FormatOptions::default()),
        "120"
    );
    let second = expect_valid(check_source(131, "after recursion", normal));
    assert_eq!(values, second);
}

#[test]
fn harness_quantity_adapter_convertible_nonconvertible_and_erroring() {
    let convertible = [
        "1 + 2 * 3",
        "1 m + 25 cm",
        "sqrt(9 m^2)",
        "0.5 kg * 2",
        "-3.5",
    ];
    for source in convertible {
        let expr = parse_expr(source);
        expect_valid(check_quantity_adapter(141, "convertible", &expr));
        expect_valid(check_quantity_adapter(141, "convertible", &expr));
        assert!(
            Environment::new().eval_quantity(&expr).is_ok(),
            "{source} should convert"
        );
    }

    let non_convertible = [
        "3 + 4i",
        "true",
        "\"text\"",
        "[1, 2, 3]",
        "[1, 2; 3, 4]",
        "0, 2 .. 10",
        "20 °C",
    ];
    for source in non_convertible {
        let expr = parse_expr(source);
        expect_valid(check_quantity_adapter(142, "non-convertible", &expr));
        expect_valid(check_quantity_adapter(142, "non-convertible", &expr));
        assert!(
            Environment::new().eval_quantity(&expr).is_err(),
            "{source} should not convert"
        );
    }

    let erroring = [
        "1 / 0",
        "missing + 1",
        "1 m + 1 s",
        "[1, 2, 3][9]",
        "-300 °C",
    ];
    for source in erroring {
        let expr = parse_expr(source);
        expect_valid(check_quantity_adapter(143, "erroring", &expr));
        expect_valid(check_quantity_adapter(143, "erroring", &expr));
        let eval_error = Environment::new().eval(&expr).unwrap_err();
        let adapter_error = Environment::new().eval_quantity(&expr).unwrap_err();
        assert_eq!(eval_error, adapter_error, "{source}");
    }
}

#[test]
fn harness_expect_valid_and_assert_wrappers_pass_and_panic_diagnostics() {
    assert_eq!(expect_valid(Ok::<u32, Failure>(42)), 42);
    let message = catch_panic(|| {
        expect_valid::<()>(Err(Failure::with_source(
            7,
            "expect context",
            "offending source",
            "detail message",
        )));
    });
    for needle in [
        "testkit invariant failed",
        "seed=7",
        "context=expect context",
        "offending source",
        "detail message",
    ] {
        assert!(message.contains(needle), "missing {needle:?} in {message}");
    }

    let message = catch_panic(|| {
        assert_parser_roundtrip_expr(11, "bad expr", &Expr::Number(-2.0));
    });
    assert!(message.contains("seed=11"), "{message}");
    assert!(message.contains("context=bad expr"), "{message}");
    assert!(message.contains("source: -2"), "{message}");
    assert!(message.contains("roundtrip mismatch"), "{message}");

    let message = catch_panic(|| {
        assert_source(12, "bad source", "1 +");
    });
    assert!(message.contains("seed=12"), "{message}");
    assert!(message.contains("failed to parse"), "{message}");

    let message = catch_panic(|| {
        let mut invalid = Worksheet::new("bad pages");
        invalid.pages.clear();
        assert_mcrab_roundtrip(13, "bad mcrab", &invalid);
    });
    assert!(message.contains("seed=13"), "{message}");
    assert!(message.contains("to_mcrab_string failed"), "{message}");

    let message = catch_panic(|| {
        let mut broken = Worksheet::new("bad eval");
        broken.add(
            Position::default(),
            RegionKind::Math(Statement::Evaluate(ident("missing"))),
        );
        assert_worksheet_eval(14, "bad eval", &broken);
    });
    assert!(message.contains("seed=14"), "{message}");
    assert!(
        message.contains("failed to evaluate in reading order"),
        "{message}"
    );

    let message = catch_panic(|| {
        assert_invalid_source(15, "valid source", "1 + 1");
    });
    assert!(message.contains("seed=15"), "{message}");
    assert!(message.contains("expected parse error"), "{message}");

    let valid_worksheet = evaluable_multipage_worksheet();
    let valid_bytes = to_mcrab_bytes(&valid_worksheet).unwrap();
    let message = catch_panic(|| {
        assert_invalid_mcrab(16, "valid mcrab", &valid_bytes);
    });
    assert!(message.contains("seed=16"), "{message}");
    assert!(message.contains("expected mcrab rejection"), "{message}");

    // Passing wrappers.
    assert_parser_roundtrip_expr(21, "ok expr", &parse_expr("1 + 2"));
    assert_eq!(assert_source(22, "ok source", "1 + 2").len(), 1);
    let bytes = assert_mcrab_roundtrip(23, "ok mcrab", &evaluable_multipage_worksheet());
    assert!(bytes.starts_with(b"{\n"));
    assert_eq!(
        assert_worksheet_eval(24, "ok eval", &evaluable_multipage_worksheet()).len(),
        2
    );
    assert_invalid_source(25, "ok invalid source", "1 +");
    assert_invalid_mcrab(26, "ok invalid mcrab", b"{}");
}

#[test]
fn fast_multi_seed_tight_property_loop_end_to_end() {
    let raw_config = GenConfig {
        max_depth: 0,
        max_items: 0,
        max_script_lines: 0,
        max_regions: 0,
        max_pages: 0,
        max_range_len: 0,
        max_string_chars: 0,
    };

    for index in 0..12_u64 {
        let seed = derive_seed(0x000A_11CE_5EED, index);
        let mut generator = Generator::new(seed, raw_config);
        let config = generator.config();
        assert_eq!(config.max_depth, 1);
        assert_eq!(config.max_items, 1);
        assert_eq!(config.max_script_lines, 1);
        assert_eq!(config.max_regions, 1);
        assert_eq!(config.max_pages, 1);
        assert_eq!(config.max_range_len, 1);
        assert_eq!(config.max_string_chars, 1);

        let exprs = [
            generator.number_expr(),
            generator.quantity_expr(),
            generator.temperature_expr(),
            generator.bool_expr(),
            generator.string_expr(),
            generator.vector_expr(),
            generator.matrix_expr(),
            generator.range_expr(),
            generator.index_expr(),
            generator.array_builtin_expr(),
            generator.expr(),
            generator.expr(),
        ];
        for (expr_index, expr) in exprs.iter().enumerate() {
            let value = Environment::new().eval(expr).unwrap_or_else(|error| {
                panic!("seed={seed} expr={expr_index} failed: {error}; {expr:?}")
            });
            expect_valid(check_parser_roundtrip_expr(
                seed,
                &format!("property expr {expr_index}"),
                expr,
            ));
            expect_valid(check_layout_expr(
                seed,
                &format!("property layout {expr_index}"),
                expr,
            ));
            expect_valid(check_value_format(
                seed,
                &format!("property display {expr_index}"),
                &value,
            ));
            expect_valid(check_quantity_adapter(
                seed,
                &format!("property adapter {expr_index}"),
                expr,
            ));
        }

        let statement = generator.statement();
        Environment::new().exec(&statement).unwrap();
        expect_valid(check_parser_roundtrip_statement(
            seed,
            "property statement",
            &statement,
        ));

        let expression_source = Generator::new(seed, raw_config).source_expression();
        expect_valid(check_source(
            seed,
            "property expression source",
            &expression_source,
        ));
        let literal = Generator::new(seed, raw_config).literal_source();
        expect_valid(check_source(seed, "property literal", &literal));

        let script = Generator::new(seed, raw_config).source();
        assert_eq!(script.lines().count(), 1);
        let values = expect_valid(check_source(seed, "property script", &script));
        assert_eq!(values.len(), 1);
        assert_eq!(Generator::new(seed, raw_config).source(), script);

        let worksheet = Generator::new(seed, raw_config).worksheet();
        assert_eq!(worksheet.pages.len(), 1);
        assert_eq!(worksheet.regions().len(), 1);
        assert_eq!(Generator::new(seed, raw_config).worksheet(), worksheet);
        let bytes = expect_valid(check_mcrab_roundtrip(
            seed,
            "property worksheet",
            &worksheet,
        ));
        let loaded = expect_valid(check_mcrab_bytes_roundtrip(
            seed,
            "property worksheet bytes",
            &bytes,
        ));
        assert_eq!(loaded, worksheet);
        expect_valid(check_worksheet_eval(
            seed,
            "property worksheet eval",
            &worksheet,
        ));

        let mut invalid_source_generator = Generator::new(seed, raw_config);
        for invalid_index in 0..2 {
            let invalid = invalid_source_generator.invalid_source();
            expect_valid(check_invalid_source(
                seed,
                &format!("property invalid source {invalid_index}"),
                &invalid,
            ));
        }
        let mut invalid_mcrab_generator = Generator::new(seed, raw_config);
        for invalid_index in 0..2 {
            let invalid = invalid_mcrab_generator.invalid_mcrab_bytes();
            expect_valid(check_invalid_mcrab(
                seed,
                &format!("property invalid mcrab {invalid_index}"),
                &invalid,
            ));
        }
    }
}
