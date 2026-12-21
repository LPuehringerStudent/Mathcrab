//! Regression tests for reference-source audit corrections (WP-45 Engine A).
//!
//! References:
//! - `Mathcrab-decompile/managed/mcdunitsystemsi/McdUnitSystemSI/values.cs`
//!   (`mc_Δ_00B0C`, `mc_Δ_00B0F`, unit fields)
//! - `Mathcrab-decompile/managed/mcdstaticunitsystem/McdStaticUnitSystem/values.cs`
//!   (reference unit definitions)
//! - Mathcad Prime 12 Help: `about_units.html`,
//!   `example_working_with_temperatures.html`

use mathcrab_units::{Dimension, UnitScale, convert, lookup_unit, lookup_unit_info};

fn assert_rel(actual: f64, expected: f64, rel: f64, context: &str) {
    let tol = rel * actual.abs().max(expected.abs()).max(1.0);
    assert!(
        (actual - expected).abs() <= tol,
        "{context}: actual={actual}, expected={expected}"
    );
}

#[test]
fn delta_temperature_units_are_linear_intervals() {
    for (symbol, factor) in [("Δ°C", 1.0), ("Δ°F", 5.0 / 9.0)] {
        let info = lookup_unit_info(symbol).unwrap_or_else(|| panic!("missing {symbol}"));
        assert_eq!(info.dimension, Dimension::TEMPERATURE, "{symbol}");
        assert!(!info.affine, "{symbol} must be linear interval unit");
        assert_eq!(info.scale, UnitScale::Linear(factor), "{symbol}");
        assert_rel(info.factor, factor, 1e-15, symbol);
    }
    let c = lookup_unit("Δ°C").unwrap();
    assert_eq!(c.dim, Dimension::TEMPERATURE);
    assert_rel(c.value, 1.0, 1e-15, "Δ°C");
    let f = lookup_unit("Δ°F").unwrap();
    assert_eq!(f.dim, Dimension::TEMPERATURE);
    assert_rel(f.value, 5.0 / 9.0, 1e-15, "Δ°F");
    assert_rel(convert(6.0, "Δ°C", "K").unwrap(), 6.0, 1e-15, "6 Δ°C -> K");
    assert_rel(convert(9.0, "Δ°F", "K").unwrap(), 5.0, 1e-15, "9 Δ°F -> K");
    // Delta units are linear, unlike affine point symbols.
    assert!(lookup_unit_info("°C").unwrap().affine);
    assert!(!lookup_unit_info("Δ°C").unwrap().affine);
}

#[test]
fn additional_reference_catalogue_units_have_reference_factors() {
    let cases: &[(&str, f64, Dimension)] = &[
        ("day", 86_400.0, Dimension::TIME),
        ("yr", 31_556_925.974_7, Dimension::TIME),
        (
            "atm",
            101_325.0,
            Dimension::MASS / Dimension::LENGTH / Dimension::TIME.powi(2),
        ),
        (
            "torr",
            101_325.0 / 760.0,
            Dimension::MASS / Dimension::LENGTH / Dimension::TIME.powi(2),
        ),
        ("knot", 1852.0 / 3600.0, Dimension::LENGTH / Dimension::TIME),
        (
            "mph",
            1609.344 / 3600.0,
            Dimension::LENGTH / Dimension::TIME,
        ),
        ("kph", 1000.0 / 3600.0, Dimension::LENGTH / Dimension::TIME),
        ("acre", 4_046.856_422_4, Dimension::LENGTH.powi(2)),
        ("hectare", 10_000.0, Dimension::LENGTH.powi(2)),
        (
            "cal",
            4.1868,
            Dimension::MASS * Dimension::LENGTH.powi(2) / Dimension::TIME.powi(2),
        ),
        (
            "kcal",
            4_186.8,
            Dimension::MASS * Dimension::LENGTH.powi(2) / Dimension::TIME.powi(2),
        ),
        ("mil", 0.001 * 0.0254, Dimension::LENGTH),
        ("micron", 1e-6, Dimension::LENGTH),
        ("bohr", 5.291_772_108e-11, Dimension::LENGTH),
        (
            "rpm",
            std::f64::consts::TAU / 60.0,
            Dimension::TIME.powi(-1),
        ),
        (
            "ksi",
            1000.0 * 4.448_221_615_260_5 / (0.0254 * 0.0254),
            Dimension::MASS / Dimension::LENGTH / Dimension::TIME.powi(2),
        ),
        ("galUK", 4.546_09e-3, Dimension::LENGTH.powi(3)),
        ("dpi", 1.0 / 0.0254, Dimension::LENGTH.powi(-1)),
    ];
    for (symbol, factor, dim) in cases {
        let q = lookup_unit(symbol).unwrap_or_else(|| panic!("missing {symbol}"));
        assert_eq!(q.dim, *dim, "dimension mismatch for {symbol}");
        assert_rel(q.value, *factor, 1e-15, symbol);
    }
}

#[test]
fn corrected_reference_factors_are_finite_and_exact_to_tolerance() {
    assert_rel(
        lookup_unit("slug").unwrap().value,
        14.593_902_937_206_4,
        1e-15,
        "slug",
    );
    let pound_force = 9.80665 * 0.453_592_37;
    assert_rel(lookup_unit("lbf").unwrap().value, pound_force, 1e-15, "lbf");
    assert_rel(
        lookup_unit("psi").unwrap().value,
        pound_force / (0.0254 * 0.0254),
        1e-15,
        "psi",
    );
    assert_rel(
        lookup_unit("hp").unwrap().value,
        550.0 * 0.3048 * pound_force,
        1e-15,
        "hp",
    );
}
