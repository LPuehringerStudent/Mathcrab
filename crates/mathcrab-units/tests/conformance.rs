//! Conformance test suite for `mathcrab-units` (TP-01 / `docs/specs/units.md`).
//!
//! Covers:
//! - `Dimension` constants, base order, `Display`, algebra, and `i8` overflow boundaries.
//! - All 22 SI prefixes (including `da` longest-first and `µ`/`μ`/`u` micro spellings),
//!   exact-symbol precedence, non-prefixable/bare/double/affine prefix rejection, and
//!   case sensitivity.
//! - Complete built-in unit catalogue presence, dimensional identities, and numeric factors.
//! - `UnitInfo` metadata consistency and `unit_symbols()` uniqueness.
//! - `Quantity::from_unit`/`to_unit`/`convert` round trips, error variants/payloads, and
//!   scale-only semantics for affine temperature symbols.
//! - `UnitScale` linear and affine formulas, round trips, and extreme/negative values.
//! - `UnitError` `Display` and `std::error::Error` contracts.
//! - Determinism/idempotence and no-panic handling on hostile/Unicode/empty/malformed inputs.

use std::collections::HashSet;
use std::error::Error;
use std::f64::consts::{PI, TAU};

use mathcrab_units::{
    Dimension, Quantity, UnitError, UnitScale, convert, lookup_unit, lookup_unit_info, unit_symbols,
};

const REL_TOL: f64 = 1e-12;

fn assert_rel_close(actual: f64, expected: f64, rel_tol: f64, context: &str) {
    assert!(
        actual.is_finite() && expected.is_finite(),
        "{context}: non-finite values (actual={actual}, expected={expected})"
    );
    let scale = actual.abs().max(expected.abs());
    let tol = if scale == 0.0 { 0.0 } else { rel_tol * scale };
    assert!(
        (actual - expected).abs() <= tol,
        "{context}: actual={actual:.17e}, expected={expected:.17e}, diff={:.3e}, tol={tol:.3e}",
        (actual - expected).abs()
    );
}

fn assert_abs_close(actual: f64, expected: f64, abs_tol: f64, context: &str) {
    assert!(
        actual.is_finite() && expected.is_finite(),
        "{context}: non-finite values (actual={actual}, expected={expected})"
    );
    assert!(
        (actual - expected).abs() <= abs_tol,
        "{context}: actual={actual:.17e}, expected={expected:.17e}, diff={:.3e}, abs_tol={abs_tol:.3e}",
        (actual - expected).abs()
    );
}

// ============================================================================
// 1. Dimension constants, base order, Display, algebra, and checked overflow
// ============================================================================

#[test]
fn dimension_constants_and_base_order() {
    assert_eq!(Dimension::DIMENSIONLESS, Dimension([0, 0, 0, 0, 0, 0, 0]));
    assert_eq!(Dimension::default(), Dimension::DIMENSIONLESS);

    let ordered = [
        (Dimension::LENGTH, 0, "m"),
        (Dimension::MASS, 1, "kg"),
        (Dimension::TIME, 2, "s"),
        (Dimension::CURRENT, 3, "A"),
        (Dimension::TEMPERATURE, 4, "K"),
        (Dimension::AMOUNT, 5, "mol"),
        (Dimension::LUMINOSITY, 6, "cd"),
    ];

    for (dim, idx, symbol) in ordered {
        let mut expected = [0i8; 7];
        expected[idx] = 1;
        assert_eq!(
            dim,
            Dimension(expected),
            "constant order mismatch for {symbol}"
        );
        assert!(
            !dim.is_dimensionless(),
            "{symbol} must not be dimensionless"
        );
        assert_eq!(
            dim.to_string(),
            symbol,
            "monomial Display mismatch for {symbol}"
        );
    }
}

#[test]
fn dimension_is_dimensionless_only_for_all_zero() {
    assert!(Dimension::DIMENSIONLESS.is_dimensionless());
    assert!(Dimension([0; 7]).is_dimensionless());

    for slot in 0..7 {
        for exp in [-128i8, -1, 1, 2, 127] {
            let mut arr = [0i8; 7];
            arr[slot] = exp;
            assert!(
                !Dimension(arr).is_dimensionless(),
                "slot {slot} exponent {exp} must not be dimensionless"
            );
        }
    }
}

#[test]
fn dimension_display_formatting() {
    assert_eq!(Dimension::DIMENSIONLESS.to_string(), "");

    // Single negative and higher-order exponents.
    assert_eq!(Dimension([0, 0, -1, 0, 0, 0, 0]).to_string(), "s^-1");
    assert_eq!(Dimension([2, 0, 0, 0, 0, 0, 0]).to_string(), "m^2");
    assert_eq!(Dimension([-3, 0, 0, 0, 0, 0, 0]).to_string(), "m^-3");
    assert_eq!(Dimension([i8::MAX, 0, 0, 0, 0, 0, 0]).to_string(), "m^127");
    assert_eq!(
        Dimension([0, i8::MIN, 0, 0, 0, 0, 0]).to_string(),
        "kg^-128"
    );

    // Multi-component derived dimensions in base order.
    assert_eq!(Dimension([1, 1, -2, 0, 0, 0, 0]).to_string(), "m·kg·s^-2");
    assert_eq!(
        Dimension([-1, 1, -2, 0, 0, 0, 0]).to_string(),
        "m^-1·kg·s^-2"
    );
    assert_eq!(
        Dimension([2, 1, -3, -1, 0, 0, 0]).to_string(),
        "m^2·kg·s^-3·A^-1"
    );
    assert_eq!(
        Dimension([-2, -1, 4, 2, 0, 0, 0]).to_string(),
        "m^-2·kg^-1·s^4·A^2"
    );

    // All 7 base dimensions active simultaneously, mixing 1, -1, positive, negative.
    assert_eq!(
        Dimension([1, -1, 2, -2, 3, -3, 1]).to_string(),
        "m·kg^-1·s^2·A^-2·K^3·mol^-3·cd"
    );
}

#[test]
fn dimension_safe_algebra_and_hash_eq() {
    let force = Dimension::MASS * Dimension::LENGTH / Dimension::TIME.powi(2);
    assert_eq!(force, Dimension([1, 1, -2, 0, 0, 0, 0]));
    assert_eq!(force / force, Dimension::DIMENSIONLESS);
    assert_eq!(force.powi(0), Dimension::DIMENSIONLESS);
    assert_eq!(force.powi(1), force);
    assert_eq!(force.powi(-1), Dimension::DIMENSIONLESS / force);
    assert_eq!(force.powi(2).powi(3), force.powi(6));

    // Commutativity of multiplication and invertibility of division.
    let energy = force * Dimension::LENGTH;
    assert_eq!(energy, Dimension::LENGTH * force);
    assert_eq!(energy / Dimension::LENGTH, force);

    // Hash / Eq consistency in HashSet.
    let mut set = HashSet::new();
    set.insert(Dimension::DIMENSIONLESS);
    set.insert(force);
    set.insert(energy);
    assert_eq!(set.len(), 3);
    assert!(set.contains(&Dimension([1, 1, -2, 0, 0, 0, 0])));
}

#[test]
fn dimension_checked_mul_success_and_overflow_boundaries() {
    for slot in 0..7 {
        let mut max_dim = [0i8; 7];
        max_dim[slot] = i8::MAX;
        let mut min_dim = [0i8; 7];
        min_dim[slot] = i8::MIN;
        let mut plus_one = [0i8; 7];
        plus_one[slot] = 1;
        let mut minus_one = [0i8; 7];
        minus_one[slot] = -1;

        // Exact boundary hits succeed.
        let mut max_minus_one = [0i8; 7];
        max_minus_one[slot] = i8::MAX - 1;
        assert_eq!(
            Dimension(max_minus_one).checked_mul(Dimension(plus_one)),
            Some(Dimension(max_dim))
        );

        let mut min_plus_one = [0i8; 7];
        min_plus_one[slot] = i8::MIN + 1;
        assert_eq!(
            Dimension(min_plus_one).checked_mul(Dimension(minus_one)),
            Some(Dimension(min_dim))
        );

        // Opposite extremes cancel without overflow: 127 + (-128) = -1.
        assert_eq!(
            Dimension(max_dim).checked_mul(Dimension(min_dim)),
            Some(Dimension(minus_one))
        );
        assert_eq!(
            Dimension(min_dim).checked_mul(Dimension(max_dim)),
            Some(Dimension(minus_one))
        );

        // Overflow at i8::MAX and i8::MIN returns None (never wraps or panics).
        assert_eq!(Dimension(max_dim).checked_mul(Dimension(plus_one)), None);
        assert_eq!(Dimension(plus_one).checked_mul(Dimension(max_dim)), None);
        assert_eq!(Dimension(max_dim).checked_mul(Dimension(max_dim)), None);
        assert_eq!(Dimension(min_dim).checked_mul(Dimension(minus_one)), None);
        assert_eq!(Dimension(minus_one).checked_mul(Dimension(min_dim)), None);
        assert_eq!(Dimension(min_dim).checked_mul(Dimension(min_dim)), None);
    }

    // Adding zero never overflows even when all slots are at limits.
    let all_max = Dimension([i8::MAX; 7]);
    let all_min = Dimension([i8::MIN; 7]);
    assert_eq!(all_max.checked_mul(Dimension::DIMENSIONLESS), Some(all_max));
    assert_eq!(all_min.checked_mul(Dimension::DIMENSIONLESS), Some(all_min));
}

#[test]
fn dimension_checked_div_success_and_overflow_boundaries() {
    for slot in 0..7 {
        let mut max_dim = [0i8; 7];
        max_dim[slot] = i8::MAX;
        let mut min_dim = [0i8; 7];
        min_dim[slot] = i8::MIN;
        let mut plus_one = [0i8; 7];
        plus_one[slot] = 1;
        let mut minus_one = [0i8; 7];
        minus_one[slot] = -1;

        // Self-division always succeeds and produces dimensionless.
        assert_eq!(
            Dimension(max_dim).checked_div(Dimension(max_dim)),
            Some(Dimension::DIMENSIONLESS)
        );
        assert_eq!(
            Dimension(min_dim).checked_div(Dimension(min_dim)),
            Some(Dimension::DIMENSIONLESS)
        );

        // 0 - 127 = -127 succeeds; 0 - (-128) = +128 overflows i8.
        let mut neg_max = [0i8; 7];
        neg_max[slot] = -i8::MAX;
        assert_eq!(
            Dimension::DIMENSIONLESS.checked_div(Dimension(max_dim)),
            Some(Dimension(neg_max))
        );
        assert_eq!(
            Dimension::DIMENSIONLESS.checked_div(Dimension(min_dim)),
            None
        );

        // Subtracting -1 from i8::MAX overflows; subtracting 1 from i8::MIN overflows.
        assert_eq!(Dimension(max_dim).checked_div(Dimension(minus_one)), None);
        assert_eq!(Dimension(min_dim).checked_div(Dimension(plus_one)), None);

        // Opposite-sign boundary hits succeed: -1 - 127 = -128.
        assert_eq!(
            Dimension(minus_one).checked_div(Dimension(max_dim)),
            Some(Dimension(min_dim))
        );
        // -1 - (-128) = +127 succeeds!
        assert_eq!(
            Dimension(minus_one).checked_div(Dimension(min_dim)),
            Some(Dimension(max_dim))
        );
    }

    let all_max = Dimension([i8::MAX; 7]);
    let all_min = Dimension([i8::MIN; 7]);
    assert_eq!(all_max.checked_div(Dimension::DIMENSIONLESS), Some(all_max));
    assert_eq!(all_min.checked_div(Dimension::DIMENSIONLESS), Some(all_min));
}

#[test]
fn dimension_checked_powi_success_and_overflow_boundaries() {
    // Dimensionless raised to any i8 (including i8::MIN and i8::MAX) stays dimensionless.
    for n in [i8::MIN, -1, 0, 1, i8::MAX] {
        assert_eq!(
            Dimension::DIMENSIONLESS.checked_powi(n),
            Some(Dimension::DIMENSIONLESS)
        );
    }

    // Any extreme dimension raised to 0 becomes dimensionless, raised to 1 is identity.
    let extreme = Dimension([i8::MIN, i8::MAX, -1, 1, 0, -64, 63]);
    assert_eq!(extreme.checked_powi(0), Some(Dimension::DIMENSIONLESS));
    assert_eq!(extreme.checked_powi(1), Some(extreme));

    for slot in 0..7 {
        let mut max_dim = [0i8; 7];
        max_dim[slot] = i8::MAX;
        let mut min_dim = [0i8; 7];
        min_dim[slot] = i8::MIN;
        let mut neg_max = [0i8; 7];
        neg_max[slot] = -i8::MAX;

        // 127 * -1 = -127 succeeds; -128 * -1 = +128 overflows.
        assert_eq!(
            Dimension(max_dim).checked_powi(-1),
            Some(Dimension(neg_max))
        );
        assert_eq!(Dimension(min_dim).checked_powi(-1), None);

        // Doubling limits overflows.
        assert_eq!(Dimension(max_dim).checked_powi(2), None);
        assert_eq!(Dimension(min_dim).checked_powi(2), None);
        assert_eq!(Dimension(max_dim).checked_powi(-2), None);
        assert_eq!(Dimension(min_dim).checked_powi(-2), None);
        assert_eq!(Dimension(max_dim).checked_powi(i8::MAX), None);
        assert_eq!(Dimension(min_dim).checked_powi(i8::MIN), None);

        // Exact boundary hits: 64 * -2 = -128 (ok), 64 * 2 = +128 (overflow),
        // -64 * 2 = -128 (ok), -64 * -2 = +128 (overflow), 16 * -8 = -128 (ok).
        let mut pos64 = [0i8; 7];
        pos64[slot] = 64;
        let mut neg64 = [0i8; 7];
        neg64[slot] = -64;
        let mut pos16 = [0i8; 7];
        pos16[slot] = 16;

        assert_eq!(Dimension(pos64).checked_powi(-2), Some(Dimension(min_dim)));
        assert_eq!(Dimension(pos64).checked_powi(2), None);
        assert_eq!(Dimension(neg64).checked_powi(2), Some(Dimension(min_dim)));
        assert_eq!(Dimension(neg64).checked_powi(-2), None);
        assert_eq!(Dimension(pos16).checked_powi(-8), Some(Dimension(min_dim)));
        assert_eq!(Dimension(pos16).checked_powi(8), None);
    }
}

// ============================================================================
// 2. Metric prefixes, exact precedence, rejections, case sensitivity, micro
// ============================================================================

const ALL_PREFIXES: &[(&str, &str, f64)] = &[
    ("da", "deca", 1e1),
    ("Y", "yotta", 1e24),
    ("Z", "zetta", 1e21),
    ("E", "exa", 1e18),
    ("P", "peta", 1e15),
    ("T", "tera", 1e12),
    ("G", "giga", 1e9),
    ("M", "mega", 1e6),
    ("k", "kilo", 1e3),
    ("h", "hecto", 1e2),
    ("d", "deci", 1e-1),
    ("c", "centi", 1e-2),
    ("m", "milli", 1e-3),
    ("\u{00B5}", "micro", 1e-6), // MICRO SIGN µ
    ("\u{03BC}", "micro", 1e-6), // GREEK SMALL LETTER MU μ
    ("u", "micro", 1e-6),
    ("n", "nano", 1e-9),
    ("p", "pico", 1e-12),
    ("f", "femto", 1e-15),
    ("a", "atto", 1e-18),
    ("z", "zepto", 1e-21),
    ("y", "yocto", 1e-24),
];

#[test]
fn all_metric_prefixes_resolve_across_prefixable_bases() {
    let bases = [
        ("m", "metre", 1.0, Dimension::LENGTH),
        ("s", "second", 1.0, Dimension::TIME),
        ("W", "watt", 1.0, Dimension([2, 1, -3, 0, 0, 0, 0])),
        ("g", "gram", 1e-3, Dimension::MASS),
        ("L", "litre", 1e-3, Dimension([3, 0, 0, 0, 0, 0, 0])),
    ];

    for &(prefix, prefix_name, p_factor) in ALL_PREFIXES {
        for &(base, base_name, b_factor, expected_dim) in &bases {
            let sym = format!("{prefix}{base}");
            let info = lookup_unit_info(&sym)
                .unwrap_or_else(|| panic!("expected prefixed unit `{sym}` to resolve"));
            assert_eq!(info.symbol, sym);
            assert_eq!(info.dimension, expected_dim, "dimension mismatch for {sym}");
            assert_eq!(info.dim, expected_dim, "dim alias mismatch for {sym}");
            assert!(!info.affine, "{sym} must not be affine");
            assert_rel_close(info.factor, p_factor * b_factor, REL_TOL, &sym);
            assert_eq!(info.scale, UnitScale::Linear(info.factor));

            // Exact `kg` wins over `k` + `g`; both have name "kilogram" and factor 1.0,
            // while `kg` itself is marked non-prefixable.
            assert_eq!(info.name, format!("{prefix_name}{base_name}"));
            if sym == "kg" {
                assert!(!info.prefixable, "exact `kg` must not be prefixable");
            }

            let q = lookup_unit(&sym).expect("lookup_unit must agree with lookup_unit_info");
            assert_eq!(q.dim, expected_dim);
            assert_rel_close(q.value, info.factor, 1e-15, &sym);
        }
    }
}

#[test]
fn deca_longest_prefix_and_three_micro_spellings() {
    // `da` (2 chars) must resolve as deca (10), not fail by matching `d` + `a...`.
    for (sym, expected_factor, expected_dim) in [
        ("dam", 10.0, Dimension::LENGTH),
        ("daN", 10.0, Dimension([1, 1, -2, 0, 0, 0, 0])),
        ("dag", 1e-2, Dimension::MASS),
        ("daL", 1e-2, Dimension([3, 0, 0, 0, 0, 0, 0])),
        ("daPa", 10.0, Dimension([-1, 1, -2, 0, 0, 0, 0])),
        ("daA", 10.0, Dimension::CURRENT),
    ] {
        let info = lookup_unit_info(sym).unwrap_or_else(|| panic!("missing {sym}"));
        assert_rel_close(info.factor, expected_factor, REL_TOL, sym);
        assert_eq!(info.dimension, expected_dim, "dim mismatch for {sym}");
        assert!(
            info.name.starts_with("deca"),
            "expected deca name for {sym}, got {}",
            info.name
        );
    }

    // All three micro spellings: U+00B5 (µ), U+03BC (μ), ASCII u.
    assert_ne!(
        "\u{00B5}", "\u{03BC}",
        "sanity check: two distinct Unicode code points"
    );
    for base in ["s", "m", "g", "L", "F", "Ω", "ohm", "K", "W", "bar"] {
        // On its own, `g` is standard gravity and the gram is `gm`.
        let alone = if base == "g" { "gm" } else { base };
        let base_info = lookup_unit_info(alone).unwrap();
        let u_b5 = lookup_unit_info(&format!("\u{00B5}{base}")).unwrap();
        let u_3bc = lookup_unit_info(&format!("\u{03BC}{base}")).unwrap();
        let u_ascii = lookup_unit_info(&format!("u{base}")).unwrap();

        for info in [&u_b5, &u_3bc, &u_ascii] {
            assert_eq!(info.dimension, base_info.dimension);
            assert_rel_close(info.factor, 1e-6 * base_info.factor, REL_TOL, &info.symbol);
            assert_eq!(info.name, format!("micro{}", base_info.name));
        }
        assert_rel_close(u_b5.factor, u_3bc.factor, 1e-15, base);
        assert_rel_close(u_b5.factor, u_ascii.factor, 1e-15, base);
    }

    // Specific prefixed symbols named in the spec.
    for (sym, expected_factor) in [
        ("µs", 1e-6),
        ("μs", 1e-6),
        ("us", 1e-6),
        ("mg", 1e-6),
        ("µg", 1e-9),
        ("μg", 1e-9),
        ("ug", 1e-9),
        ("Mg", 1e3),
        ("km", 1e3),
        ("mm", 1e-3),
        ("kPa", 1e3),
        ("MHz", 1e6),
        ("daN", 10.0),
        ("mL", 1e-6),
        ("ml", 1e-6),
        ("cP", 1e-3),
        ("cSt", 1e-6),
        ("kΩ", 1e3),
        ("kohm", 1e3),
        ("mK", 1e-3),
        ("mrad", 1e-3),
        ("msr", 1e-3),
    ] {
        let q = lookup_unit(sym).unwrap_or_else(|| panic!("missing prefixed symbol {sym}"));
        assert_rel_close(q.value, expected_factor, REL_TOL, sym);
    }
}

#[test]
fn exact_symbol_precedence_over_prefix_splitting() {
    // `m` is metre (1 m), not bare milli prefix.
    let m = lookup_unit_info("m").unwrap();
    assert_eq!(m.name, "metre");
    assert_eq!(m.dimension, Dimension::LENGTH);
    assert_eq!(m.factor, 1.0);

    // `min` is minute (60 s), not milli-inch.
    let min = lookup_unit_info("min").unwrap();
    assert_eq!(min.name, "minute");
    assert_eq!(min.dimension, Dimension::TIME);
    assert_eq!(min.factor, 60.0);

    // `Pa` is pascal, not peta-a.
    let pa = lookup_unit_info("Pa").unwrap();
    assert_eq!(pa.name, "pascal");
    assert_eq!(pa.dimension, Dimension([-1, 1, -2, 0, 0, 0, 0]));
    assert_eq!(pa.factor, 1.0);

    // `T` is tesla, not bare tera prefix.
    let t = lookup_unit_info("T").unwrap();
    assert_eq!(t.name, "tesla");
    assert_eq!(t.dimension, Dimension([0, 1, -2, -1, 0, 0, 0]));
    assert_eq!(t.factor, 1.0);

    // `P` is poise (0.1 Pa·s), not bare peta prefix.
    let p = lookup_unit_info("P").unwrap();
    assert_eq!(p.name, "poise");
    assert_eq!(p.dimension, Dimension([-1, 1, -1, 0, 0, 0, 0]));
    assert_rel_close(p.factor, 0.1, REL_TOL, "P");

    // `cd` is candela, not centi-d.
    let cd = lookup_unit_info("cd").unwrap();
    assert_eq!(cd.name, "candela");
    assert_eq!(cd.dimension, Dimension::LUMINOSITY);
    assert_eq!(cd.factor, 1.0);

    // `kg` is exact kilogram (non-prefixable), not kilo + gram split.
    let kg = lookup_unit_info("kg").unwrap();
    assert_eq!(kg.name, "kilogram");
    assert_eq!(kg.dimension, Dimension::MASS);
    assert_eq!(kg.factor, 1.0);
    assert!(
        !kg.prefixable,
        "exact `kg` must not inherit `g`'s prefixable flag"
    );
}

#[test]
fn bare_double_non_prefixable_and_affine_prefixes_rejected() {
    let canonical: HashSet<&str> = unit_symbols().into_iter().collect();

    // Every bare prefix that is not itself a canonical unit must be rejected.
    for &(prefix, _, _) in ALL_PREFIXES {
        if !canonical.contains(prefix) {
            assert!(
                lookup_unit_info(prefix).is_none(),
                "bare prefix `{prefix}` must return None"
            );
            assert!(lookup_unit(prefix).is_none());
        }
    }

    // Double prefixes are never accepted.
    for sym in [
        "kkm", "mkm", "µmg", "μmg", "umg", "dadag", "dadam", "MMHz", "kkg", "mkg", "Gkg", "kcP",
        "mmL",
    ] {
        assert!(
            lookup_unit_info(sym).is_none(),
            "double-prefixed symbol `{sym}` must be rejected"
        );
    }

    // Every non-prefixable canonical unit rejects prefixing (including affine units).
    for sym in unit_symbols() {
        let info = lookup_unit_info(sym).unwrap();
        // `g` is standard gravity, but `mg` is a milligram.
        if !info.prefixable && sym != "g" {
            for prefix in ["k", "M", "µ", "μ", "u", "da", "n"] {
                let candidate = format!("{prefix}{sym}");
                if !canonical.contains(candidate.as_str()) {
                    assert!(
                        lookup_unit_info(&candidate).is_none(),
                        "non-prefixable unit `{sym}` must reject `{candidate}`"
                    );
                }
            }
        }
    }

    // Explicit checks for spec-cited rejections and affine temperature prefix rejections.
    for rejected in [
        "M", "kkg", "kmin", "mhr", "khr", "kin", "kft", "klb", "kpsi", "kBTU", "khp", "kdyn",
        "kerg", "mGal", "kBa", "mdeg", "m°", "mgrad", "mrev", "mdegR", "m°R", "m°C", "k°C", "µ°C",
        "μ°C", "u°C", "da°C", "mdegC", "kdegC", "m°F", "k°F", "µ°F", "mdegF", "kdegF",
    ] {
        assert!(
            lookup_unit_info(rejected).is_none(),
            "symbol `{rejected}` must be rejected"
        );
        assert!(lookup_unit(rejected).is_none());
    }
}

#[test]
fn symbol_lookup_is_case_sensitive() {
    // Distinct case pairs with different meanings or validity.
    assert_eq!(lookup_unit("m").unwrap().dim, Dimension::LENGTH);
    assert!(lookup_unit("M").is_none());

    assert_eq!(lookup_unit("s").unwrap().dim, Dimension::TIME);
    assert_eq!(
        lookup_unit("S").unwrap().dim,
        Dimension([-2, -1, 3, 2, 0, 0, 0])
    );

    assert_eq!(
        lookup_unit("gal").unwrap().dim,
        Dimension([3, 0, 0, 0, 0, 0, 0])
    );
    assert_eq!(
        lookup_unit("Gal").unwrap().dim,
        Dimension([1, 0, -2, 0, 0, 0, 0])
    );

    // Prefix case sensitivity changes magnitude by many orders.
    assert_rel_close(lookup_unit("mW").unwrap().value, 1e-3, REL_TOL, "mW");
    assert_rel_close(lookup_unit("MW").unwrap().value, 1e6, REL_TOL, "MW");
    assert_rel_close(lookup_unit("mg").unwrap().value, 1e-6, REL_TOL, "mg");
    assert_rel_close(lookup_unit("Mg").unwrap().value, 1e3, REL_TOL, "Mg");
    assert_rel_close(lookup_unit("pm").unwrap().value, 1e-12, REL_TOL, "pm");
    assert_rel_close(lookup_unit("Pm").unwrap().value, 1e15, REL_TOL, "Pm");
    assert_rel_close(lookup_unit("zm").unwrap().value, 1e-21, REL_TOL, "zm");
    assert_rel_close(lookup_unit("Zm").unwrap().value, 1e21, REL_TOL, "Zm");
    assert_rel_close(lookup_unit("ym").unwrap().value, 1e-24, REL_TOL, "ym");
    assert_rel_close(lookup_unit("Ym").unwrap().value, 1e24, REL_TOL, "Ym");

    // `ms`/`Ms` (time) vs `mS`/`MS` (conductance).
    assert_eq!(lookup_unit("ms").unwrap().dim, Dimension::TIME);
    assert_eq!(lookup_unit("Ms").unwrap().dim, Dimension::TIME);
    assert_eq!(
        lookup_unit("mS").unwrap().dim,
        Dimension([-2, -1, 3, 2, 0, 0, 0])
    );
    assert_eq!(
        lookup_unit("MS").unwrap().dim,
        Dimension([-2, -1, 3, 2, 0, 0, 0])
    );

    // `Pa` (pascal) vs `PA` (petaampere) vs `pA` (picoampere) vs `pa` (invalid).
    assert_eq!(
        lookup_unit("Pa").unwrap().dim,
        Dimension([-1, 1, -2, 0, 0, 0, 0])
    );
    let peta_amp = lookup_unit("PA").unwrap();
    assert_eq!(peta_amp.dim, Dimension::CURRENT);
    assert_rel_close(peta_amp.value, 1e15, REL_TOL, "PA = petaampere");
    let pico_amp = lookup_unit("pA").unwrap();
    assert_eq!(pico_amp.dim, Dimension::CURRENT);
    assert_rel_close(pico_amp.value, 1e-12, REL_TOL, "pA = picoampere");
    assert!(lookup_unit("pa").is_none());

    // Wrong-case canonical and prefixed spellings must be rejected.
    for wrong_case in [
        "KM", "Km", "kM", "pa", "hz", "HZ", "btu", "bTU", "KG", "Kg", "MIN", "Min", "HR", "Hr",
        "DEGC", "degc", "DEGF", "degf", "DEGR", "degr", "OHM", "Ohm", "RAD", "DEG", "PSI", "LBF",
        "NMI", "GAL", "DYN", "ERG", "ST", "BA", "DAm", "Dam", "dAm", "kPA", "mhz", "mHZ", "°c",
        "°f", "°r", "k", "p", "t", "a", "f", "h",
    ] {
        assert!(
            lookup_unit_info(wrong_case).is_none(),
            "wrong-case symbol `{wrong_case}` must be rejected"
        );
    }
}

// ============================================================================
// 3. Built-in catalogue presence, numeric factors, and dimensional identities
// ============================================================================

#[test]
fn catalogue_contains_all_required_units_with_dimensions_and_factors() {
    let expected_units: &[(&str, f64, [i8; 7])] = &[
        // SI base
        ("m", 1.0, [1, 0, 0, 0, 0, 0, 0]),
        ("kg", 1.0, [0, 1, 0, 0, 0, 0, 0]),
        ("gm", 1e-3, [0, 1, 0, 0, 0, 0, 0]),
        ("g", 9.806_65, [1, 0, -2, 0, 0, 0, 0]),
        ("s", 1.0, [0, 0, 1, 0, 0, 0, 0]),
        ("A", 1.0, [0, 0, 0, 1, 0, 0, 0]),
        ("K", 1.0, [0, 0, 0, 0, 1, 0, 0]),
        ("mol", 1.0, [0, 0, 0, 0, 0, 1, 0]),
        ("cd", 1.0, [0, 0, 0, 0, 0, 0, 1]),
        // SI derived
        ("Hz", 1.0, [0, 0, -1, 0, 0, 0, 0]),
        ("N", 1.0, [1, 1, -2, 0, 0, 0, 0]),
        ("Pa", 1.0, [-1, 1, -2, 0, 0, 0, 0]),
        ("J", 1.0, [2, 1, -2, 0, 0, 0, 0]),
        ("W", 1.0, [2, 1, -3, 0, 0, 0, 0]),
        ("C", 1.0, [0, 0, 1, 1, 0, 0, 0]),
        ("V", 1.0, [2, 1, -3, -1, 0, 0, 0]),
        ("F", 1.0, [-2, -1, 4, 2, 0, 0, 0]),
        ("Ω", 1.0, [2, 1, -3, -2, 0, 0, 0]),
        ("ohm", 1.0, [2, 1, -3, -2, 0, 0, 0]),
        ("S", 1.0, [-2, -1, 3, 2, 0, 0, 0]),
        ("Wb", 1.0, [2, 1, -2, -1, 0, 0, 0]),
        ("T", 1.0, [0, 1, -2, -1, 0, 0, 0]),
        ("H", 1.0, [2, 1, -2, -2, 0, 0, 0]),
        ("lm", 1.0, [0, 0, 0, 0, 0, 0, 1]),
        ("lx", 1.0, [-2, 0, 0, 0, 0, 0, 1]),
        ("Bq", 1.0, [0, 0, -1, 0, 0, 0, 0]),
        ("Gy", 1.0, [2, 0, -2, 0, 0, 0, 0]),
        ("Sv", 1.0, [2, 0, -2, 0, 0, 0, 0]),
        ("kat", 1.0, [0, 0, -1, 0, 0, 1, 0]),
        // Accepted metric
        ("L", 1e-3, [3, 0, 0, 0, 0, 0, 0]),
        ("l", 1e-3, [3, 0, 0, 0, 0, 0, 0]),
        ("bar", 1e5, [-1, 1, -2, 0, 0, 0, 0]),
        ("min", 60.0, [0, 0, 1, 0, 0, 0, 0]),
        ("hr", 3600.0, [0, 0, 1, 0, 0, 0, 0]),
        // Angles
        ("rad", 1.0, [0, 0, 0, 0, 0, 0, 0]),
        ("sr", 1.0, [0, 0, 0, 0, 0, 0, 0]),
        ("deg", PI / 180.0, [0, 0, 0, 0, 0, 0, 0]),
        ("°", PI / 180.0, [0, 0, 0, 0, 0, 0, 0]),
        ("grad", PI / 200.0, [0, 0, 0, 0, 0, 0, 0]),
        ("rev", TAU, [0, 0, 0, 0, 0, 0, 0]),
        // Imperial / US customary
        ("in", 0.0254, [1, 0, 0, 0, 0, 0, 0]),
        ("ft", 0.3048, [1, 0, 0, 0, 0, 0, 0]),
        ("yd", 0.9144, [1, 0, 0, 0, 0, 0, 0]),
        ("mi", 1609.344, [1, 0, 0, 0, 0, 0, 0]),
        ("nmi", 1852.0, [1, 0, 0, 0, 0, 0, 0]),
        ("lb", 0.45359237, [0, 1, 0, 0, 0, 0, 0]),
        ("lbm", 0.45359237, [0, 1, 0, 0, 0, 0, 0]),
        ("oz", 0.45359237 / 16.0, [0, 1, 0, 0, 0, 0, 0]),
        ("slug", 14.593_902_937_206_4, [0, 1, 0, 0, 0, 0, 0]),
        ("ton", 907.18474, [0, 1, 0, 0, 0, 0, 0]),
        ("tonne", 1000.0, [0, 1, 0, 0, 0, 0, 0]),
        ("lbf", 4.448_221_615_260_5, [1, 1, -2, 0, 0, 0, 0]),
        ("psi", 6_894.757_293_168_361, [-1, 1, -2, 0, 0, 0, 0]),
        ("psf", 47.880_258_980_335_84, [-1, 1, -2, 0, 0, 0, 0]),
        ("BTU", 1_055.055_852_62, [2, 1, -2, 0, 0, 0, 0]),
        ("hp", 745.699_871_582_270_2, [2, 1, -3, 0, 0, 0, 0]),
        ("gal", 0.003_785_411_784, [3, 0, 0, 0, 0, 0, 0]),
        ("fl_oz", 0.003_785_411_784 / 128.0, [3, 0, 0, 0, 0, 0, 0]),
        // CGS
        ("dyn", 1e-5, [1, 1, -2, 0, 0, 0, 0]),
        ("erg", 1e-7, [2, 1, -2, 0, 0, 0, 0]),
        ("Gal", 0.01, [1, 0, -2, 0, 0, 0, 0]),
        ("Ba", 0.1, [-1, 1, -2, 0, 0, 0, 0]),
        ("P", 0.1, [-1, 1, -1, 0, 0, 0, 0]),
        ("St", 1e-4, [2, 0, -1, 0, 0, 0, 0]),
        // Temperature
        ("degR", 5.0 / 9.0, [0, 0, 0, 0, 1, 0, 0]),
        ("°R", 5.0 / 9.0, [0, 0, 0, 0, 1, 0, 0]),
        ("degC", 1.0, [0, 0, 0, 0, 1, 0, 0]),
        ("°C", 1.0, [0, 0, 0, 0, 1, 0, 0]),
        ("degF", 5.0 / 9.0, [0, 0, 0, 0, 1, 0, 0]),
        ("°F", 5.0 / 9.0, [0, 0, 0, 0, 1, 0, 0]),
        ("℃", 1.0, [0, 0, 0, 0, 1, 0, 0]),
        ("℉", 5.0 / 9.0, [0, 0, 0, 0, 1, 0, 0]),
        ("Δ°C", 1.0, [0, 0, 0, 0, 1, 0, 0]),
        ("Δ℃", 1.0, [0, 0, 0, 0, 1, 0, 0]),
        ("Δ°F", 5.0 / 9.0, [0, 0, 0, 0, 1, 0, 0]),
        ("Δ℉", 5.0 / 9.0, [0, 0, 0, 0, 1, 0, 0]),
        ("R", 5.0 / 9.0, [0, 0, 0, 0, 1, 0, 0]),
    ];

    let listed: HashSet<&str> = unit_symbols().into_iter().collect();

    for &(sym, expected_factor, expected_dim) in expected_units {
        assert!(
            listed.contains(sym),
            "canonical symbol `{sym}` missing from unit_symbols()"
        );
        let q = lookup_unit(sym).unwrap_or_else(|| panic!("lookup_unit(`{sym}`) failed"));
        assert_eq!(q.dim, Dimension(expected_dim), "dim mismatch for `{sym}`");
        assert_rel_close(q.value, expected_factor, REL_TOL, sym);
    }
}

#[test]
fn mutually_consistent_dimensional_and_numeric_identities() {
    let dim_of = |s: &str| lookup_unit(s).unwrap().dim;
    let val_of = |s: &str| lookup_unit(s).unwrap().value;

    // SI mechanical, electrical, magnetic, photometric, radiological, catalytic identities.
    assert_eq!(
        dim_of("N"),
        dim_of("kg") * dim_of("m") / dim_of("s").powi(2)
    );
    assert_eq!(dim_of("Pa"), dim_of("N") / dim_of("m").powi(2));
    assert_eq!(dim_of("J"), dim_of("N") * dim_of("m"));
    assert_eq!(dim_of("W"), dim_of("J") / dim_of("s"));
    assert_eq!(dim_of("C"), dim_of("A") * dim_of("s"));
    assert_eq!(dim_of("V"), dim_of("W") / dim_of("A"));
    assert_eq!(dim_of("V"), dim_of("J") / dim_of("C"));
    assert_eq!(dim_of("Ω"), dim_of("V") / dim_of("A"));
    assert_eq!(dim_of("ohm"), dim_of("Ω"));
    assert_eq!(dim_of("S"), Dimension::DIMENSIONLESS / dim_of("Ω"));
    assert_eq!(dim_of("S"), dim_of("A") / dim_of("V"));
    assert_eq!(dim_of("F"), dim_of("C") / dim_of("V"));
    assert_eq!(dim_of("Wb"), dim_of("V") * dim_of("s"));
    assert_eq!(dim_of("T"), dim_of("Wb") / dim_of("m").powi(2));
    assert_eq!(dim_of("H"), dim_of("Wb") / dim_of("A"));
    assert_eq!(dim_of("Hz"), Dimension::DIMENSIONLESS / dim_of("s"));
    assert_eq!(dim_of("Bq"), dim_of("Hz"));
    assert_eq!(dim_of("lm"), dim_of("cd") * dim_of("sr"));
    assert_eq!(dim_of("lx"), dim_of("lm") / dim_of("m").powi(2));
    assert_eq!(dim_of("Gy"), dim_of("J") / dim_of("kg"));
    assert_eq!(dim_of("Sv"), dim_of("Gy"));
    assert_eq!(dim_of("kat"), dim_of("mol") / dim_of("s"));

    // Accepted metric & angle numeric identities.
    assert_eq!(dim_of("L"), dim_of("m").powi(3));
    assert_eq!(lookup_unit("L"), lookup_unit("l"));
    assert_rel_close(val_of("L"), 1e-3, REL_TOL, "L = 1e-3 m^3");
    assert_rel_close(val_of("mL"), 1e-6, REL_TOL, "mL = 1e-6 m^3");
    assert_rel_close(val_of("bar"), 1e5 * val_of("Pa"), REL_TOL, "bar = 1e5 Pa");
    assert_rel_close(val_of("hr"), 60.0 * val_of("min"), REL_TOL, "hr = 60 min");
    assert_rel_close(val_of("hr"), 3600.0 * val_of("s"), REL_TOL, "hr = 3600 s");
    assert_rel_close(val_of("deg"), PI / 180.0, REL_TOL, "deg = pi/180");
    assert_rel_close(val_of("grad"), PI / 200.0, REL_TOL, "grad = pi/200");
    assert_rel_close(
        val_of("rev"),
        360.0 * val_of("deg"),
        REL_TOL,
        "rev = 360 deg",
    );
    assert_rel_close(
        val_of("rev"),
        400.0 * val_of("grad"),
        REL_TOL,
        "rev = 400 grad",
    );

    // Imperial & US customary consistency.
    assert_rel_close(
        val_of("ft") + 12.0 * val_of("in"),
        0.6096,
        REL_TOL,
        "ft + 12 in",
    );
    assert_rel_close(val_of("ft"), 12.0 * val_of("in"), REL_TOL, "ft = 12 in");
    assert_rel_close(val_of("yd"), 3.0 * val_of("ft"), REL_TOL, "yd = 3 ft");
    assert_rel_close(val_of("mi"), 5280.0 * val_of("ft"), REL_TOL, "mi = 5280 ft");
    assert_eq!(lookup_unit("lb"), lookup_unit("lbm"));
    assert_rel_close(val_of("lb"), 16.0 * val_of("oz"), REL_TOL, "lb = 16 oz");
    assert_rel_close(
        val_of("ton"),
        2000.0 * val_of("lb"),
        REL_TOL,
        "ton = 2000 lb",
    );
    assert_rel_close(
        val_of("tonne"),
        1000.0 * val_of("kg"),
        REL_TOL,
        "tonne = 1000 kg",
    );
    assert_rel_close(val_of("tonne"), val_of("Mg"), REL_TOL, "tonne = Mg");

    let g0 = 9.80665;
    assert_rel_close(val_of("lbf"), val_of("lb") * g0, REL_TOL, "lbf = lb * g0");
    assert_rel_close(
        val_of("slug"),
        val_of("lbf") / val_of("ft"),
        REL_TOL,
        "slug = lbf / (ft/s^2)",
    );
    assert_rel_close(
        val_of("psi"),
        val_of("lbf") / val_of("in").powi(2),
        REL_TOL,
        "psi = lbf / in^2",
    );
    assert_rel_close(
        val_of("psf"),
        val_of("lbf") / val_of("ft").powi(2),
        REL_TOL,
        "psf = lbf / ft^2",
    );
    assert_rel_close(
        val_of("psi"),
        144.0 * val_of("psf"),
        REL_TOL,
        "psi = 144 psf",
    );
    assert_rel_close(
        val_of("hp"),
        550.0 * val_of("ft") * val_of("lbf"),
        REL_TOL,
        "hp = 550 ft*lbf/s",
    );
    assert_rel_close(
        val_of("gal"),
        231.0 * val_of("in").powi(3),
        REL_TOL,
        "gal = 231 in^3",
    );
    assert_rel_close(
        val_of("gal"),
        128.0 * val_of("fl_oz"),
        REL_TOL,
        "gal = 128 fl_oz",
    );

    // CGS identities.
    assert_eq!(dim_of("dyn"), dim_of("N"));
    assert_rel_close(
        val_of("dyn"),
        val_of("gm") * val_of("cm"),
        REL_TOL,
        "dyn = gm*cm/s^2",
    );
    assert_eq!(dim_of("erg"), dim_of("J"));
    assert_rel_close(
        val_of("erg"),
        val_of("dyn") * val_of("cm"),
        REL_TOL,
        "erg = dyn*cm",
    );
    assert_eq!(dim_of("Gal"), dim_of("m") / dim_of("s").powi(2));
    assert_rel_close(val_of("Gal"), val_of("cm"), REL_TOL, "Gal = cm/s^2");
    assert_eq!(dim_of("Ba"), dim_of("Pa"));
    assert_rel_close(
        val_of("Ba"),
        val_of("dyn") / val_of("cm").powi(2),
        REL_TOL,
        "Ba = dyn/cm^2",
    );
    assert_eq!(dim_of("P"), dim_of("Pa") * dim_of("s"));
    assert_rel_close(val_of("P"), 0.1, REL_TOL, "P = 0.1 Pa*s");
    assert_eq!(dim_of("St"), dim_of("m").powi(2) / dim_of("s"));
    assert_rel_close(val_of("St"), val_of("cm").powi(2), REL_TOL, "St = cm^2/s");

    // Linear Rankine temperature identity.
    assert_eq!(dim_of("degR"), Dimension::TEMPERATURE);
    assert_eq!(lookup_unit("degR"), lookup_unit("°R"));
    assert_rel_close(val_of("degR"), 5.0 / 9.0, REL_TOL, "degR = 5/9 K");
}

// ============================================================================
// 4. UnitInfo metadata consistency, unit_symbols uniqueness, affine metadata
// ============================================================================

#[test]
fn unit_symbols_are_unique_and_metadata_is_consistent() {
    let symbols = unit_symbols();
    assert!(!symbols.is_empty(), "unit_symbols() must not be empty");

    let mut seen = HashSet::with_capacity(symbols.len());
    for sym in &symbols {
        assert!(
            seen.insert(*sym),
            "duplicate canonical symbol `{sym}` in unit_symbols()"
        );

        let info = lookup_unit_info(sym)
            .unwrap_or_else(|| panic!("unit_symbols() entry `{sym}` failed lookup_unit_info"));
        assert_eq!(info.symbol, *sym);
        assert!(!info.name.is_empty(), "unit `{sym}` has empty name");
        assert_eq!(
            info.dim, info.dimension,
            "unit `{sym}` has mismatched dim and dimension fields"
        );
        assert!(
            info.factor.is_finite() && info.factor > 0.0,
            "unit `{sym}` factor must be finite and positive, got {}",
            info.factor
        );
        assert_eq!(
            info.affine,
            info.scale.is_affine(),
            "unit `{sym}` affine flag disagrees with scale.is_affine()"
        );
        assert_eq!(
            info.factor,
            info.scale.scale_factor(),
            "unit `{sym}` factor disagrees with scale.scale_factor()"
        );

        if info.affine {
            assert_eq!(
                info.dimension,
                Dimension::TEMPERATURE,
                "affine unit `{sym}` must have TEMPERATURE dimension"
            );
            assert!(
                !info.prefixable,
                "affine unit `{sym}` must not be prefixable"
            );
            assert!(
                matches!(*sym, "°C" | "degC" | "℃" | "°F" | "degF" | "℉"),
                "unexpected affine unit `{sym}`"
            );
        }

        let qty = lookup_unit(sym)
            .unwrap_or_else(|| panic!("unit_symbols() entry `{sym}` failed lookup_unit"));
        assert_eq!(qty, Quantity::new(info.factor, info.dimension));

        if info.prefixable {
            for (prefix, p_factor) in [("k", 1e3), ("\u{00B5}", 1e-6), ("da", 1e1)] {
                let prefixed_sym = format!("{prefix}{sym}");
                let prefixed = lookup_unit_info(&prefixed_sym).unwrap_or_else(|| {
                    panic!("prefixable unit `{sym}` failed to resolve `{prefixed_sym}`")
                });
                assert_eq!(prefixed.symbol, prefixed_sym);
                assert_eq!(prefixed.dimension, info.dimension);
                assert_eq!(prefixed.dim, info.dimension);
                assert!(!prefixed.affine);
                assert_rel_close(
                    prefixed.factor,
                    p_factor * info.factor,
                    REL_TOL,
                    &prefixed_sym,
                );
                assert_eq!(prefixed.scale, UnitScale::Linear(prefixed.factor));
            }
        }
    }

    assert_eq!(seen.len(), symbols.len());
}

#[test]
fn affine_and_linear_temperature_metadata() {
    // Celsius (°C, degC, and the Mathcad ℃ alias)
    for sym in ["°C", "degC", "℃"] {
        let info = lookup_unit_info(sym).unwrap();
        assert_eq!(info.symbol, sym);
        assert_eq!(info.dimension, Dimension::TEMPERATURE);
        assert_eq!(info.dim, Dimension::TEMPERATURE);
        assert!(info.affine);
        assert!(!info.prefixable);
        assert_eq!(info.factor, 1.0);
        assert_eq!(
            info.scale,
            UnitScale::Affine {
                scale: 1.0,
                offset: 273.15,
            }
        );
        assert!(info.scale.is_affine());
        assert_eq!(info.scale.scale_factor(), 1.0);
    }

    // Fahrenheit (°F, degF, and the Mathcad ℉ alias)
    let expected_f_scale = 5.0 / 9.0;
    let expected_f_offset = 273.15 - 32.0 * 5.0 / 9.0;
    for sym in ["°F", "degF", "℉"] {
        let info = lookup_unit_info(sym).unwrap();
        assert_eq!(info.symbol, sym);
        assert_eq!(info.dimension, Dimension::TEMPERATURE);
        assert_eq!(info.dim, Dimension::TEMPERATURE);
        assert!(info.affine);
        assert!(!info.prefixable);
        assert_rel_close(info.factor, expected_f_scale, 1e-15, sym);
        assert!(info.scale.is_affine());
        assert_rel_close(info.scale.scale_factor(), expected_f_scale, 1e-15, sym);
        match info.scale {
            UnitScale::Affine { scale, offset } => {
                assert_rel_close(scale, expected_f_scale, 1e-15, sym);
                assert_rel_close(offset, expected_f_offset, 1e-15, sym);
            }
            UnitScale::Linear(_) => panic!("{sym} must have UnitScale::Affine"),
        }
    }

    // Kelvin and Rankine are linear.
    let k = lookup_unit_info("K").unwrap();
    assert!(!k.affine);
    assert!(k.prefixable);
    assert_eq!(k.scale, UnitScale::Linear(1.0));

    for sym in ["degR", "°R", "R"] {
        let r = lookup_unit_info(sym).unwrap();
        assert!(!r.affine);
        assert!(!r.prefixable);
        assert_eq!(r.dimension, Dimension::TEMPERATURE);
        assert_eq!(r.scale, UnitScale::Linear(5.0 / 9.0));
    }
}

// ============================================================================
// 5. Quantity constructors, conversions, round trips, errors, affine scale-only
// ============================================================================

#[test]
fn quantity_constructors_and_round_trips() {
    let s = Quantity::scalar(42.5);
    assert_eq!(s.value, 42.5);
    assert_eq!(s.dim, Dimension::DIMENSIONLESS);
    assert!(s.dim.is_dimensionless());

    let q = Quantity::new(9.81, Dimension([1, 0, -2, 0, 0, 0, 0]));
    assert_eq!(q.value, 9.81);
    assert_eq!(q.dim, Dimension::LENGTH / Dimension::TIME.powi(2));

    // Round trips across length, mass, time, pressure, energy, power, force, volume, angle, electrical, CGS.
    let pairs: &[(&str, &str)] = &[
        ("m", "km"),
        ("ft", "in"),
        ("mi", "nmi"),
        ("yd", "mm"),
        ("kg", "lb"),
        ("oz", "gm"),
        ("slug", "tonne"),
        ("ton", "Mg"),
        ("s", "hr"),
        ("min", "µs"),
        ("Pa", "psi"),
        ("bar", "psf"),
        ("kPa", "Ba"),
        ("J", "BTU"),
        ("kJ", "erg"),
        ("W", "hp"),
        ("N", "lbf"),
        ("daN", "dyn"),
        ("L", "gal"),
        ("mL", "fl_oz"),
        ("rad", "deg"),
        ("°", "grad"),
        ("rev", "mrad"),
        ("Ω", "kohm"),
        ("F", "µF"),
        ("P", "cP"),
        ("St", "cSt"),
    ];

    let sample_values = [0.0, 1.0, -42.5, 1e-9, 1e9];
    for &(from, to) in pairs {
        for &x in &sample_values {
            let via_qty = Quantity::from_unit(x, from).unwrap().to_unit(to).unwrap();
            let via_fn = convert(x, from, to).unwrap();
            assert_eq!(
                via_qty.to_bits(),
                via_fn.to_bits(),
                "convert must match Quantity::from_unit + to_unit for {x} {from}->{to}"
            );

            let back = convert(via_fn, to, from).unwrap();
            if x == 0.0 {
                assert_eq!(back, 0.0);
            } else {
                assert_rel_close(
                    back,
                    x,
                    REL_TOL,
                    &format!("round trip {x} {from}->{to}->{from}"),
                );
            }
        }
    }
}

#[test]
fn quantity_and_convert_errors_report_exact_variants_and_dimensions() {
    // Unknown unit on from_unit.
    assert_eq!(
        Quantity::from_unit(1.0, "not_a_unit"),
        Err(UnitError::UnknownUnit("not_a_unit".to_string()))
    );

    // Unknown unit on to_unit.
    let length = Quantity::from_unit(5.0, "m").unwrap();
    assert_eq!(
        length.to_unit("not_a_unit"),
        Err(UnitError::UnknownUnit("not_a_unit".to_string()))
    );

    // IncompatibleDimensions reports expected = source dim, found = target dim.
    assert_eq!(
        length.to_unit("s"),
        Err(UnitError::IncompatibleDimensions {
            expected: Dimension::LENGTH,
            found: Dimension::TIME,
        })
    );
    assert_eq!(
        Quantity::scalar(1.0).to_unit("m"),
        Err(UnitError::IncompatibleDimensions {
            expected: Dimension::DIMENSIONLESS,
            found: Dimension::LENGTH,
        })
    );
    assert_eq!(
        length.to_unit("rad"),
        Err(UnitError::IncompatibleDimensions {
            expected: Dimension::LENGTH,
            found: Dimension::DIMENSIONLESS,
        })
    );

    // `convert` checks `from` before `to`.
    assert_eq!(
        convert(1.0, "bad_from", "bad_to"),
        Err(UnitError::UnknownUnit("bad_from".to_string()))
    );
    assert_eq!(
        convert(1.0, "m", "bad_to"),
        Err(UnitError::UnknownUnit("bad_to".to_string()))
    );
    assert_eq!(
        convert(1.0, "N", "J"),
        Err(UnitError::IncompatibleDimensions {
            expected: Dimension([1, 1, -2, 0, 0, 0, 0]),
            found: Dimension([2, 1, -2, 0, 0, 0, 0]),
        })
    );
    assert_eq!(
        convert(1.0, "kg", "K"),
        Err(UnitError::IncompatibleDimensions {
            expected: Dimension::MASS,
            found: Dimension::TEMPERATURE,
        })
    );
}

#[test]
fn quantity_and_convert_are_scale_only_for_affine_temperature_symbols() {
    // `Quantity::from_unit` multiplies by `factor` (scale-only), NOT affine offset.
    let c0 = Quantity::from_unit(0.0, "°C").unwrap();
    assert_eq!(c0.dim, Dimension::TEMPERATURE);
    assert_eq!(
        c0.value, 0.0,
        "from_unit(0, °C) must be scale-only (0 K, not 273.15 K)"
    );

    let c100 = Quantity::from_unit(100.0, "degC").unwrap();
    assert_eq!(c100.dim, Dimension::TEMPERATURE);
    assert_rel_close(c100.value, 100.0, 1e-15, "from_unit(100, degC)");

    let f0 = Quantity::from_unit(0.0, "°F").unwrap();
    assert_eq!(f0.dim, Dimension::TEMPERATURE);
    assert_eq!(f0.value, 0.0, "from_unit(0, °F) must be scale-only (0 K)");

    let f18 = Quantity::from_unit(18.0, "degF").unwrap();
    assert_eq!(f18.dim, Dimension::TEMPERATURE);
    assert_rel_close(f18.value, 10.0, REL_TOL, "from_unit(18, degF) = 10 K delta");

    // `convert` and `to_unit` are likewise scale-only (temperature intervals, not points).
    assert_rel_close(
        convert(10.0, "°C", "K").unwrap(),
        10.0,
        REL_TOL,
        "10 d°C -> K",
    );
    assert_rel_close(
        convert(10.0, "°C", "°F").unwrap(),
        18.0,
        REL_TOL,
        "10 d°C -> d°F",
    );
    assert_rel_close(
        convert(18.0, "degF", "degC").unwrap(),
        10.0,
        REL_TOL,
        "18 d°F -> d°C",
    );
    assert_rel_close(
        convert(18.0, "°F", "°R").unwrap(),
        18.0,
        REL_TOL,
        "18 d°F -> °R",
    );
    assert_rel_close(
        convert(9.0, "degR", "K").unwrap(),
        5.0,
        REL_TOL,
        "9 °R -> K",
    );
    assert_rel_close(c100.to_unit("°F").unwrap(), 180.0, REL_TOL, "100 K -> d°F");

    // Cross-dimension conversion involving affine temperature symbols still errors properly.
    assert_eq!(
        convert(20.0, "°C", "m"),
        Err(UnitError::IncompatibleDimensions {
            expected: Dimension::TEMPERATURE,
            found: Dimension::LENGTH,
        })
    );
}

// ============================================================================
// 6. UnitScale linear/affine formulas, round trips, extreme & negative values
// ============================================================================

#[test]
fn unit_scale_linear_formulas_and_round_trips() {
    for factor in [1.0, 1e-24, 1e24, 0.3048, 5.0 / 9.0, -2.5] {
        let scale = UnitScale::Linear(factor);
        assert!(!scale.is_affine());
        assert_eq!(scale.scale_factor(), factor);

        for x in [
            0.0, 1.0, -1.0, 123.456, -987.654, 1e-100, -1e-100, 1e100, -1e100,
        ] {
            let si = scale.to_si(x);
            assert_eq!(si, x * factor);
            let back = scale.from_si(si);
            if x == 0.0 {
                assert_eq!(back, 0.0);
            } else {
                assert_rel_close(
                    back,
                    x,
                    REL_TOL,
                    &format!("linear round trip f={factor} x={x}"),
                );
            }
        }
    }

    // Extreme IEEE-754 finite magnitudes with unit-scale linear mapping.
    let unit_linear = UnitScale::Linear(1.0);
    for extreme in [
        f64::MIN_POSITIVE,
        -f64::MIN_POSITIVE,
        1e300,
        -1e300,
        f64::MAX,
        f64::MIN,
    ] {
        assert_eq!(unit_linear.to_si(extreme), extreme);
        assert_eq!(unit_linear.from_si(extreme), extreme);
    }
}

#[test]
fn unit_scale_affine_celsius_and_fahrenheit_points_and_round_trips() {
    let celsius = lookup_unit_info("°C").unwrap().scale;
    let fahrenheit = lookup_unit_info("°F").unwrap().scale;

    assert!(celsius.is_affine());
    assert!(fahrenheit.is_affine());

    // Spec-required zero points: to_si(0) and from_si(0).
    assert_rel_close(celsius.to_si(0.0), 273.15, 1e-15, "°C to_si(0)");
    assert_rel_close(celsius.from_si(0.0), -273.15, 1e-15, "°C from_si(0)");
    assert_rel_close(
        fahrenheit.to_si(0.0),
        273.15 - 32.0 * 5.0 / 9.0,
        1e-15,
        "°F to_si(0)",
    );
    assert_rel_close(fahrenheit.from_si(0.0), -459.67, REL_TOL, "°F from_si(0)");

    // Standard physical fixed points.
    assert_abs_close(celsius.to_si(-273.15), 0.0, 1e-12, "-273.15 °C -> 0 K");
    assert_rel_close(celsius.to_si(20.0), 293.15, 1e-15, "20 °C -> 293.15 K");
    assert_rel_close(celsius.to_si(100.0), 373.15, 1e-15, "100 °C -> 373.15 K");
    assert_rel_close(celsius.from_si(293.15), 20.0, REL_TOL, "293.15 K -> 20 °C");
    assert_rel_close(
        celsius.from_si(373.15),
        100.0,
        REL_TOL,
        "373.15 K -> 100 °C",
    );

    assert_abs_close(fahrenheit.to_si(-459.67), 0.0, 1e-12, "-459.67 °F -> 0 K");
    assert_rel_close(fahrenheit.to_si(32.0), 273.15, REL_TOL, "32 °F -> 273.15 K");
    assert_rel_close(fahrenheit.to_si(68.0), 293.15, REL_TOL, "68 °F -> 293.15 K");
    assert_rel_close(
        fahrenheit.to_si(212.0),
        373.15,
        REL_TOL,
        "212 °F -> 373.15 K",
    );
    assert_rel_close(
        fahrenheit.from_si(273.15),
        32.0,
        REL_TOL,
        "273.15 K -> 32 °F",
    );
    assert_rel_close(
        fahrenheit.from_si(293.15),
        68.0,
        REL_TOL,
        "293.15 K -> 68 °F",
    );
    assert_rel_close(
        fahrenheit.from_si(373.15),
        212.0,
        REL_TOL,
        "373.15 K -> 212 °F",
    );

    // -40 °C == -40 °F == 233.15 K crossover.
    assert_rel_close(celsius.to_si(-40.0), 233.15, REL_TOL, "-40 °C");
    assert_rel_close(fahrenheit.to_si(-40.0), 233.15, REL_TOL, "-40 °F");
    assert_rel_close(
        celsius.from_si(fahrenheit.to_si(-40.0)),
        -40.0,
        REL_TOL,
        "-40 °F -> °C",
    );
    assert_rel_close(
        fahrenheit.from_si(celsius.to_si(-40.0)),
        -40.0,
        REL_TOL,
        "-40 °C -> °F",
    );

    // Round trips across negative, normal, and finite extreme values.
    let extreme_values = [-1e150, -1e12, -500.0, -40.0, 0.0, 20.0, 1e12, 1e150];
    for scale in [celsius, fahrenheit] {
        for x in extreme_values {
            let si = scale.to_si(x);
            assert!(si.is_finite(), "to_si({x}) must stay finite");
            let back = scale.from_si(si);
            assert!(back.is_finite(), "from_si(to_si({x})) must stay finite");
            if x == 0.0 {
                assert_abs_close(back, 0.0, 1e-12, "affine round trip at 0");
            } else {
                assert_rel_close(back, x, REL_TOL, &format!("affine round trip x={x}"));
            }
        }
    }

    // Custom affine formula verification (including negative scale & offset).
    let custom = UnitScale::Affine {
        scale: -0.25,
        offset: -100.0,
    };
    assert!(custom.is_affine());
    assert_eq!(custom.scale_factor(), -0.25);
    assert_eq!(custom.to_si(40.0), -110.0);
    assert_eq!(custom.from_si(-110.0), 40.0);
}

// ============================================================================
// 7. UnitError Display and std::error::Error behavior
// ============================================================================

#[test]
fn unit_error_display_and_error_trait() {
    let unknown = UnitError::UnknownUnit("furlong".to_string());
    assert_eq!(unknown.to_string(), "unknown unit: furlong");
    let err_obj: &dyn Error = &unknown;
    assert!(err_obj.source().is_none());
    assert_eq!(unknown.clone(), unknown);
    assert!(!format!("{unknown:?}").is_empty());

    let unknown_unicode = UnitError::UnknownUnit("µ🦀".to_string());
    assert_eq!(unknown_unicode.to_string(), "unknown unit: µ🦀");

    let unknown_empty = UnitError::UnknownUnit(String::new());
    assert_eq!(unknown_empty.to_string(), "unknown unit: ");

    let incompat = UnitError::IncompatibleDimensions {
        expected: Dimension([1, 1, -2, 0, 0, 0, 0]),
        found: Dimension([2, 1, -2, 0, 0, 0, 0]),
    };
    assert_eq!(
        incompat.to_string(),
        "incompatible units: cannot convert m·kg·s^-2 to m^2·kg·s^-2"
    );
    let err_obj2: &dyn Error = &incompat;
    assert!(err_obj2.source().is_none());
    assert_eq!(incompat.clone(), incompat);

    // Dimensionless side does not panic when formatted.
    let incompat_dimless = UnitError::IncompatibleDimensions {
        expected: Dimension::DIMENSIONLESS,
        found: Dimension::LENGTH,
    };
    assert_eq!(
        incompat_dimless.to_string(),
        "incompatible units: cannot convert  to m"
    );
}

// ============================================================================
// 8. Determinism, idempotence, and hostile/Unicode/malformed no-panic checks
// ============================================================================

#[test]
fn lookups_and_conversions_are_deterministic_and_idempotent() {
    let first_symbols = unit_symbols();
    for _ in 0..5 {
        assert_eq!(unit_symbols(), first_symbols);
    }

    let probe_symbols = [
        "m",
        "kg",
        "km",
        "µs",
        "μs",
        "us",
        "daN",
        "°C",
        "degF",
        "psi",
        "Ω",
        "unknown_sym",
    ];
    for sym in probe_symbols {
        let first_info = lookup_unit_info(sym);
        let first_qty = lookup_unit(sym);
        for _ in 0..5 {
            assert_eq!(lookup_unit_info(sym), first_info);
            assert_eq!(lookup_unit(sym), first_qty);
        }
    }

    let baseline = convert(123.456, "psi", "bar").unwrap();
    for _ in 0..10 {
        assert_eq!(
            convert(123.456, "psi", "bar").unwrap().to_bits(),
            baseline.to_bits()
        );
    }
}

#[test]
fn hostile_unicode_empty_and_malformed_symbols_never_panic() {
    let long_k = "k".repeat(10_000);
    let long_km = format!("{long_k}m");
    let long_da = format!("da{}", "a".repeat(10_000));
    let long_mu = "\u{00B5}".repeat(4096);

    let hostile_inputs: Vec<&str> = vec![
        "",
        " ",
        "\t",
        "\n",
        "\r\n",
        " m",
        "m ",
        " km ",
        "k m",
        "\0",
        "m\0",
        "\0m",
        "k\0m",
        "\x1b[31mm",
        "° ",
        " °C",
        "°C ",
        "µ",
        "μ",
        "µ ",
        "μ ",
        "m\u{0301}",
        "k\u{00B5}",
        "μ\u{200B}s",
        "\u{FEFF}m",
        "\u{202E}km",
        "К",        // Cyrillic Ka (U+041A)
        "М",        // Cyrillic Em (U+041C)
        "м",        // Cyrillic em (U+043C)
        "с",        // Cyrillic es (U+0441)
        "\u{2126}", // OHM SIGN (distinct from U+03A9 Ω)
        "🦀",
        "k🦀",
        "da🦀",
        "µ🦀",
        "μ🦀",
        "🦀m",
        "°m",
        "Ωm",
        "1",
        "0",
        "-1",
        "1m",
        "+m",
        "-m",
        "m/s",
        "m^2",
        "kg*m/s^2",
        "N·m",
        "m s",
        "/",
        ".",
        "-",
        "..",
        &long_k,
        &long_km,
        &long_da,
        &long_mu,
    ];

    let base_len = Quantity::from_unit(1.0, "m").unwrap();

    for sym in hostile_inputs {
        assert!(
            lookup_unit_info(sym).is_none(),
            "malformed symbol `{sym:?}` unexpectedly resolved"
        );
        assert!(lookup_unit(sym).is_none());
        assert_eq!(
            Quantity::from_unit(1.0, sym),
            Err(UnitError::UnknownUnit(sym.to_string()))
        );
        assert_eq!(
            base_len.to_unit(sym),
            Err(UnitError::UnknownUnit(sym.to_string()))
        );
        assert_eq!(
            convert(1.0, sym, "m"),
            Err(UnitError::UnknownUnit(sym.to_string()))
        );
        assert_eq!(
            convert(1.0, "m", sym),
            Err(UnitError::UnknownUnit(sym.to_string()))
        );
    }
}

#[test]
fn mathcad_delta_temperature_units_and_rankine_alias() {
    for sym in ["Δ°C", "Δ℃"] {
        let info = lookup_unit_info(sym).unwrap();
        assert!(!info.affine, "{sym} must be a linear temperature interval");
        assert_eq!(info.dimension, Dimension::TEMPERATURE);
        assert_eq!(info.factor, 1.0);
        assert_eq!(info.scale, UnitScale::Linear(1.0));
        assert_rel_close(convert(10.0, sym, "K").unwrap(), 10.0, 1e-15, sym);
    }
    for sym in ["Δ°F", "Δ℉"] {
        let info = lookup_unit_info(sym).unwrap();
        assert!(!info.affine, "{sym} must be a linear temperature interval");
        assert_eq!(info.dimension, Dimension::TEMPERATURE);
        assert_rel_close(info.factor, 5.0 / 9.0, 1e-15, sym);
        assert_rel_close(convert(18.0, sym, "K").unwrap(), 10.0, 1e-15, sym);
    }
    assert_rel_close(convert(9.0, "R", "K").unwrap(), 5.0, 1e-15, "R to K");
    assert_eq!(lookup_unit("R"), lookup_unit("°R"));
    // Delta symbols are intervals, not affine points.
    assert!(!is_affine("Δ°C"));
    assert!(!is_affine("Δ°F"));
    assert!(is_affine("℃"));
    assert!(is_affine("℉"));
}

fn is_affine(sym: &str) -> bool {
    lookup_unit_info(sym).unwrap().scale.is_affine()
}

#[test]
fn exact_mathcad_customary_factors_match_reference_definitions() {
    // Values computed by the reference definitions in McdStaticUnitSystem.Update().
    let g0 = 9.80665;
    let lb = 0.45359237;
    let lbf = g0 * lb;
    let ft = 0.3048;
    let inch = 0.0254;
    assert_rel_close(
        lookup_unit("lbf").unwrap().value,
        lbf,
        1e-15,
        "lbf = g0 * lb",
    );
    assert_rel_close(
        lookup_unit("psi").unwrap().value,
        lbf / (inch * inch),
        1e-15,
        "psi = lbf / in^2",
    );
    assert_rel_close(
        lookup_unit("psf").unwrap().value,
        lbf / (ft * ft),
        1e-15,
        "psf = lbf / ft^2",
    );
    assert_rel_close(
        lookup_unit("hp").unwrap().value,
        550.0 * ft * lbf,
        1e-15,
        "hp = 550 ft lbf/s",
    );
    assert_eq!(lookup_unit("slug").unwrap().value, 14.593_902_937_206_4);
}

#[test]
fn infallible_dimension_operators_saturate_instead_of_panicking() {
    let max = Dimension([i8::MAX; 7]);
    let min = Dimension([i8::MIN; 7]);
    assert_eq!(max * Dimension::LENGTH, max);
    assert_eq!(min / Dimension::LENGTH, min);
    assert_eq!(Dimension::LENGTH.powi(2), Dimension([2, 0, 0, 0, 0, 0, 0]));
    assert_eq!(max.powi(2), max);
    assert_eq!(min.powi(2), min);
    // Division no longer negates rhs exponents, so i8::MIN cannot overflow.
    assert_eq!(Dimension::DIMENSIONLESS / min, Dimension([i8::MAX; 7]),);
}
