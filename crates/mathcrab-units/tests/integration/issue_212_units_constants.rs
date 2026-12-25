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
        (1.0, "gm", "mg", 1000.0),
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
        ("g", 9.806_65, [1, 0, -2, 0, 0, 0, 0]),
        ("h", 6.626_070_15e-34, [2, 1, -1, 0, 0, 0, 0]),
        ("k", 1.380_649e-23, [2, 1, -2, 0, -1, 0, 0]),
        ("R_gas", 8.314_462_618, [2, 1, -2, 0, -1, -1, 0]),
        ("α", 0.007_297_352_564_3, [0; 7]),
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
        ("R.gas", "R_gas"),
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
    // Flat rich-text spellings of subscripted constants (Glossary.mcdx).
    assert_eq!(lookup_constant("NA"), lookup_constant("N_A"));
    assert_eq!(lookup_constant("ec"), lookup_constant("e_c"));
    assert_eq!(lookup_constant("R_"), lookup_constant("R_∞"));
    assert_eq!(lookup_constant("R∞"), lookup_constant("R_∞"));
    for unknown in ["", ".", "x.1", "N.B", "N.", "in", "kN_A"] {
        assert_eq!(dotted_constant_name(unknown), None, "{unknown}");
        assert_eq!(lookup_constant(unknown), None, "{unknown}");
    }
}

/// Every unit and constant name of Mathcad Prime and its size in SI units.
const MATHCAD_NAMES: &[(&str, f64)] = &[
    ("mole", 1.0),
    ("lx", 1.0),
    ("Ω", 1.0),
    ("Wb", 1.0),
    ("W", 1.0),
    ("V", 1.0),
    ("T", 1.0),
    ("S", 1.0),
    ("Pa", 1.0),
    ("N", 1.0),
    ("L", 0.001),
    ("J", 1.0),
    ("H", 1.0),
    ("F", 1.0),
    ("C", 1.0),
    ("¤", 1.0),
    ("σ", 5.670374419e-08),
    ("Φ_0", 2.067833848e-15),
    ("α", 0.0072973525643),
    ("R_∞", 10973731.568157),
    ("R_gas", 8.314462618),
    ("N_A", 6.02214076e+23),
    ("m_u", 1.66053906892e-27),
    ("k", 1.380649e-23),
    ("ℏ", 1.054571817e-34),
    ("h", 6.62607015e-34),
    ("e_c", 1.602176634e-19),
    ("dpi", 39.37007874015748),
    ("yr", 31556925.9747),
    ("yd", 0.9144000000000001),
    ("weber", 1.0),
    ("watt", 1.0),
    ("volt", 1.0),
    ("torr", 133.32236842105263),
    ("tonne", 1000.0),
    ("tonf", 8896.443230521),
    ("ton", 907.18474),
    ("tesla", 1.0),
    ("tcal", 4.184),
    ("tBTU", 1054.35),
    ("Smoot", 1.7018),
    ("stokes", 0.0001),
    ("sr", 1.0),
    ("slug", 14.5939029372064),
    ("siemens", 1.0),
    ("sec", 1.0),
    ("rpm", 0.10471975511965977),
    ("rev", std::f64::consts::TAU),
    ("rad", 1.0),
    ("psf", 47.88025898033584),
    ("psi", 6894.757293168361),
    ("poise", 0.1),
    ("pci", 271447.1375263134),
    ("pcf", 157.08746384624618),
    ("pF", 1e-12),
    ("ozf", 0.2780138509537812),
    ("oz", 0.028349523125),
    ("ohm", 1.0),
    ("oersted", 79.57747154594767),
    ("nmi", 1852.0),
    ("nm", 1e-09),
    ("nF", 1e-09),
    ("newton", 1.0),
    ("ms", 0.001),
    ("mph", 0.4470400000000001),
    ("mol", 1.0),
    ("mm", 0.001),
    ("min", 60.0),
    ("mile", 1609.3440000000003),
    ("mil", 2.54e-05),
    ("mi", 1609.3440000000003),
    ("micron", 1e-06),
    ("mhp", 735.49875),
    ("mho", 1.0),
    ("mg", 1e-06),
    ("mcal", 4.19002),
    ("pW", 1e-12),
    ("nW", 1e-09),
    ("μW", 1e-06),
    ("mW", 0.001),
    ("pV", 1e-12),
    ("nV", 1e-09),
    ("μV", 1e-06),
    ("mV", 0.001),
    ("mL", 1e-06),
    ("mH", 0.001),
    ("mBTU", 1055.8700000000001),
    ("mA", 0.001),
    ("lm", 1.0),
    ("l", 0.001),
    ("liter", 0.001),
    ("lbf", 4.4482216152605),
    ("lbm", 0.45359237),
    ("lb", 0.45359237),
    ("ksi", 6894757.293168361),
    ("ksf", 47880.258980335835),
    ("kph", 0.2777777777777778),
    ("kPa", 1000.0),
    ("knot", 0.5144444444444445),
    ("km", 1000.0),
    ("plf", 14.593902937206362),
    ("kpi", 175126.83524647637),
    ("klf", 14593.902937206363),
    ("kip", 4448.2216152605),
    ("kgf", 9.80665),
    ("kcal", 4186.8),
    ("katal", 1.0),
    ("kΩ", 1000.0),
    ("kW", 1000.0),
    ("kV", 1000.0),
    ("tonnef", 9806.65),
    ("TN", 1000000000000.0),
    ("GN", 1000000000.0),
    ("MN", 1000000.0),
    ("kN", 1000.0),
    ("kHz", 1000.0),
    ("kA", 1000.0),
    ("joule", 1.0),
    ("in_Hg", 3386.38),
    ("in", 0.0254),
    ("hr", 3600.0),
    ("hpUK", 745.7),
    ("hp", 745.6998715822702),
    ("hhp", 746.043),
    ("henry", 1.0),
    ("hectare", 10000.0),
    ("gm", 0.001),
    ("gauss", 0.0001),
    ("mgd", 0.04381263638888889),
    ("cfm", 0.0004719474432000001),
    ("gpm", 6.309019639999999e-05),
    ("galUK", 0.004546090000000001),
    ("gal", 0.0037854117839999997),
    ("g", 9.80665),
    ("furlong", 201.16800000000003),
    ("ft", 0.3048),
    ("fortnight", 1209600.0),
    ("fl_oz", 2.9573529562499998e-05),
    ("farad", 1.0),
    ("erg", 1.0000000000000001e-07),
    ("ehp", 746.0),
    ("dyne", 1e-05),
    ("°", 0.017453292519943295),
    ("deg", 0.017453292519943295),
    ("dcal", 4185.5),
    ("day", 86400.0),
    ("cubit", 0.4572),
    ("pC", 1e-12),
    ("nC", 1e-09),
    ("μC", 1e-06),
    ("mC", 0.001),
    ("coul", 1.0),
    ("cm", 0.01),
    ("cal20", 4.1819),
    ("cal15", 4.1858),
    ("cal", 4.1868),
    ("c", 299792458.0),
    ("a_0", 5.291772108e-11),
    ("bohr", 5.291772108e-11),
    ("bhp", 9809.5),
    ("barn", 1.0000000000000001e-28),
    ("bar", 100000.0),
    ("atm", 101325.0),
    ("arcmin", 0.0002908882086657216),
    ("arcsec", 4.84813681109536e-06),
    ("amp", 1.0),
    ("acre", 4046.856422400001),
    ("ps", 1e-12),
    ("ns", 1e-09),
    ("μs", 1e-06),
    ("μm", 1e-06),
    ("μH", 1e-06),
    ("μF", 1e-06),
    ("pA", 1e-12),
    ("nA", 1e-09),
    ("μA", 1e-06),
    ("Sv", 1.0),
    ("°R", 0.5555555555555556),
    ("R", 0.5555555555555556),
    ("MPa", 1000000.0),
    ("Oe", 79.57747154594767),
    ("MW", 1000000.0),
    ("MΩ", 1000000.0),
    ("MHz", 1000000.0),
    ("KΩ", 1000.0),
    ("KV", 1000.0),
    ("KHz", 1000.0),
    ("KA", 1000.0),
    ("IBTU", 1054.5),
    ("Hza", std::f64::consts::TAU),
    ("Hz", 1.0),
    ("Gy", 1.0),
    ("GPa", 1000000000.0),
    ("GHz", 1000000000.0),
    ("G", 0.0001),
    ("Δ℉", 0.5555555555555556),
    ("Δ℃", 1.0),
    ("Δ°F", 0.5555555555555556),
    ("Δ°C", 1.0),
    ("CBTU", 1054.615),
    ("Bq", 1.0),
    ("BTU15", 1054.8),
    ("Btu", 1055.05585262),
    ("BTU", 1055.05585262),
    ("Angstrom", 1.0000000000000002e-10),
    ("ε_0", 8.8541878188e-12),
    ("μ_0", 1.25663706127e-06),
];

#[test]
fn every_mathcad_name_has_its_mathcad_size() {
    for &(name, size) in MATHCAD_NAMES {
        let ours = lookup_constant(name)
            .map(|constant| constant.value)
            .or_else(|| lookup_unit_info(name).map(|unit| unit.factor))
            .unwrap_or_else(|| panic!("{name} is missing"));
        assert!(
            (ours - size).abs() <= 1e-9 * size,
            "{name}: {ours}, Mathcad {size}"
        );
    }
}

#[test]
fn g_is_standard_gravity_and_the_gram_is_gm() {
    let gravity = lookup_unit("g").unwrap();
    assert_eq!(gravity.value, 9.806_65);
    assert_eq!(gravity.dim, Dimension([1, 0, -2, 0, 0, 0, 0]));
    for (name, kilograms) in [("gm", 1e-3), ("mg", 1e-6), ("kg", 1.0), ("Mg", 1e3)] {
        let mass = lookup_unit(name).unwrap();
        assert!(
            (mass.value - kilograms).abs() <= 1e-15 * kilograms.max(1.0),
            "{name}"
        );
        assert_eq!(mass.dim, Dimension::MASS, "{name}");
    }
}
