//! Units and physical constants added for issue #212.
//!
//! Expected values are written out as decimal literals (or as the defining
//! product of exact factors) instead of reusing the constants of the crate.

use std::collections::HashSet;

use mathcrab_units::{
    Dimension, UnitSystem, canonical_unit_for_dimension, convert, dotted_constant_name,
    lookup_constant, lookup_unit, lookup_unit_info, physical_constants, unit_symbols,
};

const LBF: f64 = 4.448_221_615_260_5;

/// `(symbol, SI value, exponents of m kg s A K mol cd, coherent SI unit)`.
///
/// The last field is a unit symbol to convert to, where one exists.
type Case = (&'static str, f64, [i8; 7], Option<&'static str>);

fn cases() -> Vec<Case> {
    let length = [1, 0, 0, 0, 0, 0, 0];
    let mass = [0, 1, 0, 0, 0, 0, 0];
    let time = [0, 0, 1, 0, 0, 0, 0];
    let none = [0; 7];
    let force = [1, 1, -2, 0, 0, 0, 0];
    let per_length = [0, 1, -2, 0, 0, 0, 0];
    let per_volume = [-2, 1, -2, 0, 0, 0, 0];
    let pressure = [-1, 1, -2, 0, 0, 0, 0];
    let energy = [2, 1, -2, 0, 0, 0, 0];
    let power = [2, 1, -3, 0, 0, 0, 0];
    let flow = [3, 0, -1, 0, 0, 0, 0];
    vec![
        ("in", 0.0254, length, Some("m")),
        ("Angstrom", 1e-10, length, Some("m")),
        ("a₀", 5.291_772_108e-11, length, Some("m")),
        ("cubit", 0.4572, length, Some("m")),
        ("furlong", 201.168, length, Some("m")),
        ("Smoot", 1.7018, length, Some("m")),
        ("FIF", 0.3048, length, Some("m")),
        ("barn", 1e-28, [2, 0, 0, 0, 0, 0, 0], None),
        ("gm", 0.001, mass, Some("kg")),
        ("fortnight", 1_209_600.0, time, Some("s")),
        ("hhmmss", 3600.0, time, Some("s")),
        (
            "Hza",
            std::f64::consts::TAU,
            [0, 0, -1, 0, 0, 0, 0],
            Some("Hz"),
        ),
        ("katal", 1.0, [0, 0, -1, 0, 0, 1, 0], Some("kat")),
        ("¤", 1.0, none, Some("rad")),
        ("DMS", std::f64::consts::PI / 180.0, none, Some("rad")),
        ("dyne", 1e-5, force, Some("N")),
        ("kgf", 9.806_65, force, Some("N")),
        ("tonnef", 9_806.65, force, Some("N")),
        ("kip", 4_448.221_615_260_5, force, Some("N")),
        ("ozf", 0.278_013_850_953_781_2, force, Some("N")),
        ("tonf", 8_896.443_230_521, force, Some("N")),
        ("plf", LBF / 0.3048, per_length, None),
        ("klf", 1000.0 * LBF / 0.3048, per_length, None),
        ("kpi", 1000.0 * LBF / 0.0254, per_length, None),
        ("pcf", LBF / 0.028_316_846_592, per_volume, None),
        ("pci", LBF / 1.638_706_4e-5, per_volume, None),
        ("ksf", 1000.0 * LBF / 0.092_903_04, pressure, Some("Pa")),
        ("in_Hg", 3386.38, pressure, Some("Pa")),
        ("Btu", 1_055.055_852_62, energy, Some("J")),
        ("BTU15", 1054.8, energy, Some("J")),
        ("CBTU", 1054.615, energy, Some("J")),
        ("IBTU", 1054.5, energy, Some("J")),
        ("mBTU", 1055.87, energy, Some("J")),
        ("tBTU", 1054.35, energy, Some("J")),
        ("cal15", 4.1858, energy, Some("J")),
        ("cal20", 4.1819, energy, Some("J")),
        ("dcal", 4185.5, energy, Some("J")),
        ("mcal", 4.190_02, energy, Some("J")),
        ("tcal", 4.184, energy, Some("J")),
        ("ft·kip", 1_355.817_948_331_400_4, energy, Some("J")),
        ("in·kip", 112.984_829_027_616_7, energy, Some("J")),
        ("in·lbf", 0.112_984_829_027_616_7, energy, Some("J")),
        ("in·ozf", 0.007_061_551_814_226_044, energy, Some("J")),
        ("bhp", 9809.5, power, Some("W")),
        ("ehp", 746.0, power, Some("W")),
        ("hhp", 746.043, power, Some("W")),
        ("hpUK", 745.7, power, Some("W")),
        ("mhp", 735.498_75, power, Some("W")),
        ("gpm", 0.003_785_411_784 / 60.0, flow, None),
        ("cfm", 0.028_316_846_592 / 60.0, flow, None),
        ("mgd", 3_785.411_784 / 86_400.0, flow, None),
        ("poise", 0.1, [-1, 1, -1, 0, 0, 0, 0], Some("P")),
        ("stokes", 1e-4, [2, 0, -1, 0, 0, 0, 0], Some("St")),
        ("G", 1e-4, [0, 1, -2, -1, 0, 0, 0], Some("T")),
        ("Oe", 79.577_471_545_947_67, [-1, 0, 0, 1, 0, 0, 0], None),
        ("c", 299_792_458.0, [1, 0, -1, 0, 0, 0, 0], None),
        ("μ₀", 1.256_637_061_27e-6, [1, 1, -2, -2, 0, 0, 0], None),
        ("ε₀", 8.854_187_818_8e-12, [-3, -1, 4, 2, 0, 0, 0], None),
    ]
}

/// Purely relative, so tiny values are compared as strictly as large ones.
fn assert_close(actual: f64, expected: f64, context: &str) {
    assert!(
        (actual - expected).abs() <= 1e-14 * expected.abs(),
        "{context}: {actual:e} != {expected:e}"
    );
}

#[test]
fn every_listed_unit_converts_to_si() {
    let cases = cases();
    assert_eq!(cases.len(), 58, "the issue lists 58 units");
    let listed: HashSet<&str> = unit_symbols().into_iter().collect();
    for (symbol, value, exponents, si) in cases {
        assert!(listed.contains(symbol), "{symbol} is not in the catalogue");
        let info = lookup_unit_info(symbol).unwrap();
        assert!(!info.affine, "{symbol}");
        assert_eq!(info.dimension, Dimension(exponents), "{symbol}");
        assert_close(info.scale.to_si(3.0), 3.0 * value, symbol);
        assert_close(info.scale.from_si(3.0 * value), 3.0, symbol);
        if let Some(si) = si {
            let factor = lookup_unit(si).unwrap().value;
            assert_close(
                convert(2.0, symbol, si).unwrap(),
                2.0 * value / factor,
                symbol,
            );
            assert_close(
                convert(2.0 * value / factor, si, symbol).unwrap(),
                2.0,
                symbol,
            );
        }
    }
}

#[test]
fn customary_units_keep_their_exact_ratios() {
    for (count, from, to, expected) in [
        (12.0, "in", "ft", 1.0),
        (1.0, "furlong", "yd", 220.0),
        (1.0, "furlong", "mi", 0.125),
        (1.0, "cubit", "in", 18.0),
        (1.0, "Smoot", "in", 67.0),
        (1.0, "fortnight", "day", 14.0),
        (16.0, "ozf", "lbf", 1.0),
        (1.0, "kip", "lbf", 1000.0),
        (1.0, "tonf", "kip", 2.0),
        (1.0, "tonnef", "kgf", 1000.0),
        (1.0, "kpi", "klf", 12.0),
        (1.0, "klf", "plf", 1000.0),
        (1.0, "pci", "pcf", 1728.0),
        (1.0, "ksi", "ksf", 144.0),
        (1.0, "ft·kip", "in·kip", 12.0),
        (1.0, "in·kip", "in·lbf", 1000.0),
        (1.0, "in·lbf", "in·ozf", 16.0),
        (1.0, "mgd", "gpm", 1e6 / 1440.0),
        (1.0, "cfm", "gpm", 1728.0 / 231.0),
        (1.0, "Btu", "BTU", 1.0),
        (1.0, "dyne", "dyn", 1.0),
        (1.0, "gm", "g", 1.0),
        (1.0, "a₀", "bohr", 1.0),
        (1.0, "Hza", "Hz", std::f64::consts::TAU),
    ] {
        assert_close(convert(count, from, to).unwrap(), expected, from);
    }
}

#[test]
fn unit_names_stay_distinct() {
    // One entry per name, and no new name takes over a prefixed unit.
    let symbols = unit_symbols();
    let unique: HashSet<&str> = symbols.iter().copied().collect();
    assert_eq!(symbols.len(), unique.len());
    let prefixes = [
        "da", "Y", "Z", "E", "P", "T", "G", "M", "k", "h", "d", "c", "m", "µ", "μ", "u", "n", "p",
        "f", "a", "z", "y",
    ];
    for (symbol, ..) in cases() {
        for prefix in prefixes {
            let Some(rest) = symbol.strip_prefix(prefix) else {
                continue;
            };
            // A prefix goes on a catalogue unit only, so `fm` is no base for `cfm`.
            assert!(
                !(unique.contains(rest) && lookup_unit_info(rest).unwrap().prefixable),
                "{symbol} hides {prefix} + {rest}"
            );
        }
        assert!(!lookup_unit_info(symbol).unwrap().prefixable, "{symbol}");
    }

    // Within a unit system every dimension has its own display unit.
    for system in [UnitSystem::SI, UnitSystem::USCS, UnitSystem::CGS] {
        let mut shown = HashSet::new();
        let dimensions: HashSet<Dimension> = symbols
            .iter()
            .map(|symbol| lookup_unit(symbol).unwrap().dim)
            .collect();
        for dimension in dimensions {
            if let Some(symbol) = canonical_unit_for_dimension(dimension, &system) {
                assert!(shown.insert(symbol), "{symbol} is used twice in {system:?}");
                assert_eq!(lookup_unit(symbol).unwrap().dim, dimension, "{symbol}");
            }
        }
    }

    // Similar spellings are different units.
    for (left, right) in [
        ("G", "g"),
        ("Gal", "gal"),
        ("mcal", "cal"),
        ("tonf", "tonnef"),
        ("pci", "pcf"),
        ("mBTU", "BTU"),
        ("c", "C"),
    ] {
        assert_ne!(lookup_unit(left), lookup_unit(right), "{left} / {right}");
    }
}

#[test]
fn physical_constants_have_reference_values() {
    let cases: &[(&str, f64, [i8; 7])] = &[
        ("c", 299_792_458.0, [1, 0, -1, 0, 0, 0, 0]),
        ("ℏ", 1.054_571_817e-34, [2, 1, -1, 0, 0, 0, 0]),
        ("e_c", 1.602_176_634e-19, [0, 0, 1, 1, 0, 0, 0]),
        ("μ_0", 1.256_637_061_27e-6, [1, 1, -2, -2, 0, 0, 0]),
        ("ε_0", 8.854_187_818_8e-12, [-3, -1, 4, 2, 0, 0, 0]),
        ("m_u", 1.660_539_068_92e-27, [0, 1, 0, 0, 0, 0, 0]),
        ("N_A", 6.022_140_76e23, [0, 0, 0, 0, 0, -1, 0]),
        ("σ", 5.670_374_419e-8, [0, 1, -3, 0, -4, 0, 0]),
        ("R_∞", 10_973_731.568_157, [-1, 0, 0, 0, 0, 0, 0]),
        ("Φ_0", 2.067_833_848e-15, [2, 1, -2, -1, 0, 0, 0]),
    ];
    assert_eq!(physical_constants().len(), cases.len());
    for &(symbol, value, exponents) in cases {
        let constant = lookup_constant(symbol).unwrap_or_else(|| panic!("missing {symbol}"));
        assert_eq!(constant.symbol, symbol);
        assert_eq!(constant.value, value, "{symbol}");
        assert_eq!(constant.dim, Dimension(exponents), "{symbol}");
    }
    let value = |symbol: &str| lookup_constant(symbol).unwrap().value;
    // Independent relations between the constants: c² μ₀ ε₀ = 1, Φ₀ = πℏ/e.
    let unity = value("c").powi(2) * value("μ_0") * value("ε_0");
    assert!((unity - 1.0).abs() < 1e-10, "{unity}");
    let flux = std::f64::consts::PI * value("ℏ") / value("e_c");
    assert!((flux / value("Φ_0") - 1.0).abs() < 1e-9, "{flux}");
}

#[test]
fn constant_and_unit_aliases_agree() {
    for (dotted, name) in [
        ("N.A", "N_A"),
        ("e.c", "e_c"),
        ("m.u", "m_u"),
        ("μ.0", "μ_0"),
        ("\u{b5}.0", "μ_0"),
        ("ε.0", "ε_0"),
        ("Φ.0", "Φ_0"),
        ("R.∞", "R_∞"),
    ] {
        assert_eq!(dotted_constant_name(dotted), Some(name));
        assert!(lookup_constant(name).is_some(), "{name}");
    }
    assert_eq!(dotted_constant_name("a.0"), Some("a_0"));
    assert_eq!(lookup_unit("a_0"), lookup_unit("a₀"));
    for alias in ["μ₀", "\u{b5}₀", "\u{b5}_0"] {
        assert_eq!(lookup_constant(alias), lookup_constant("μ_0"), "{alias}");
        assert_eq!(lookup_unit(alias), lookup_unit("μ₀"), "{alias}");
        assert!(lookup_unit(alias).is_some(), "{alias}");
    }
    assert_eq!(lookup_constant("ε₀"), lookup_constant("ε_0"));
    assert_eq!(lookup_constant("Φ₀"), lookup_constant("Φ_0"));
    for unknown in ["", ".", "x.1", "N.B", "N.", "in", "kN_A"] {
        assert_eq!(dotted_constant_name(unknown), None, "{unknown}");
        assert_eq!(lookup_constant(unknown), None, "{unknown}");
    }
}
