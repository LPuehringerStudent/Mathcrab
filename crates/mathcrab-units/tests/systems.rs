//! Unit-system table and custom-override tests for `mathcrab-units`.

use mathcrab_units::{
    BaseUnitSystem, CustomUnitSystem, Dimension, Quantity, UnitSystem,
    canonical_unit_for_dimension, lookup_unit_info,
};

fn assert_rel_close(actual: f64, expected: f64, context: &str) {
    assert!(
        actual.is_finite() && expected.is_finite(),
        "{context}: non-finite value (actual={actual}, expected={expected})"
    );
    let scale = actual.abs().max(expected.abs()).max(1.0);
    assert!(
        (actual - expected).abs() <= 1e-12 * scale,
        "{context}: actual={actual}, expected={expected}"
    );
}

fn force_dim() -> Dimension {
    Dimension::MASS * Dimension::LENGTH / Dimension::TIME.powi(2)
}

#[test]
fn defaults_select_si_and_prime12_base_units() {
    assert_eq!(UnitSystem::default(), UnitSystem::SI);
    assert_eq!(BaseUnitSystem::default(), BaseUnitSystem::SI);

    let si = [
        (Dimension::LENGTH, "m"),
        (Dimension::MASS, "kg"),
        (Dimension::TIME, "s"),
        (Dimension::CURRENT, "A"),
        (Dimension::TEMPERATURE, "K"),
        (Dimension::AMOUNT, "mol"),
        (Dimension::LUMINOSITY, "cd"),
    ];
    let uscs = [
        (Dimension::LENGTH, "ft"),
        (Dimension::MASS, "lbm"),
        (Dimension::TIME, "s"),
        (Dimension::CURRENT, "A"),
        (Dimension::TEMPERATURE, "°F"),
        (Dimension::AMOUNT, "mol"),
        (Dimension::LUMINOSITY, "cd"),
    ];
    let cgs = [
        (Dimension::LENGTH, "cm"),
        (Dimension::MASS, "gm"),
        (Dimension::TIME, "s"),
        (Dimension::TEMPERATURE, "K"),
        (Dimension::AMOUNT, "mol"),
        (Dimension::LUMINOSITY, "cd"),
    ];

    for (dim, expected) in si {
        assert_eq!(
            canonical_unit_for_dimension(dim, &UnitSystem::SI),
            Some(expected),
            "SI base unit for {dim}"
        );
        assert_eq!(
            UnitSystem::SI.canonical_unit_for_dimension(dim),
            Some(expected)
        );
    }
    for (dim, expected) in uscs {
        assert_eq!(
            canonical_unit_for_dimension(dim, &UnitSystem::USCS),
            Some(expected),
            "USCS base unit for {dim}"
        );
    }
    for (dim, expected) in cgs {
        assert_eq!(
            canonical_unit_for_dimension(dim, &UnitSystem::CGS),
            Some(expected),
            "CGS base unit for {dim}"
        );
    }
}

#[test]
fn prime12_derived_tables_cover_all_supported_dimensions() {
    let w = Dimension::DIMENSIONLESS;
    let energy = Dimension::MASS * Dimension::LENGTH.powi(2) / Dimension::TIME.powi(2);
    let power = energy / Dimension::TIME;
    let pressure = Dimension::MASS / (Dimension::LENGTH * Dimension::TIME.powi(2));
    let charge = Dimension::CURRENT * Dimension::TIME;
    let potential = power / Dimension::CURRENT;
    let capacitance = charge / potential;
    let resistance = potential / Dimension::CURRENT;
    let conductance = w / resistance;
    let magnetic_flux = potential * Dimension::TIME;
    let magnetic_flux_density = magnetic_flux / Dimension::LENGTH.powi(2);
    let inductance = magnetic_flux / Dimension::CURRENT;
    let volume = Dimension::LENGTH.powi(3);
    let illuminance = Dimension::LUMINOSITY / Dimension::LENGTH.powi(2);
    let dose = energy / Dimension::MASS;
    let catalytic = Dimension::AMOUNT / Dimension::TIME;
    let dynamic_viscosity = pressure * Dimension::TIME;
    let kinematic_viscosity = Dimension::LENGTH.powi(2) / Dimension::TIME;

    let si_expected = [
        (force_dim(), "N"),
        (energy, "J"),
        (power, "W"),
        (pressure, "Pa"),
        (charge, "C"),
        (potential, "V"),
        (capacitance, "F"),
        (resistance, "Ω"),
        (conductance, "S"),
        (magnetic_flux, "Wb"),
        (magnetic_flux_density, "T"),
        (inductance, "H"),
        (volume, "L"),
        (illuminance, "lx"),
    ];
    for (dim, expected) in si_expected {
        assert_eq!(
            canonical_unit_for_dimension(dim, &UnitSystem::SI),
            Some(expected),
            "SI derived {dim}"
        );
    }

    let uscs_expected = [
        (force_dim(), "lbf"),
        (energy, "BTU"),
        (power, "W"),
        (pressure, "psi"),
        (charge, "C"),
        (potential, "V"),
        (capacitance, "F"),
        (resistance, "Ω"),
        (conductance, "S"),
        (magnetic_flux, "Wb"),
        (magnetic_flux_density, "T"),
        (inductance, "H"),
        (volume, "gal"),
        (illuminance, "lx"),
        (dose, "Sv"),
        (catalytic, "kat"),
        (kinematic_viscosity, "St"),
    ];
    for (dim, expected) in uscs_expected {
        assert_eq!(
            canonical_unit_for_dimension(dim, &UnitSystem::USCS),
            Some(expected),
            "USCS derived {dim}"
        );
    }

    let cgs_expected = [
        (force_dim(), "dyn"),
        (energy, "erg"),
        (power, "W"),
        (pressure, "Ba"),
        (volume, "mL"),
        (illuminance, "lx"),
        (dose, "Sv"),
        (catalytic, "kat"),
        (dynamic_viscosity, "P"),
        (kinematic_viscosity, "St"),
    ];
    for (dim, expected) in cgs_expected {
        assert_eq!(
            canonical_unit_for_dimension(dim, &UnitSystem::CGS),
            Some(expected),
            "CGS derived {dim}"
        );
    }

    for (dim, symbol) in si_expected
        .into_iter()
        .chain(uscs_expected)
        .chain(cgs_expected)
    {
        let info = lookup_unit_info(symbol)
            .unwrap_or_else(|| panic!("canonical symbol {symbol:?} missing"));
        assert_eq!(info.dimension, dim, "symbol {symbol:?} dimension mismatch");
    }
}

#[test]
fn canonical_symbols_resolve_to_matching_dimensions_in_catalogue() {
    let dimensions = [
        Dimension::LENGTH,
        Dimension::MASS,
        Dimension::TIME,
        Dimension::CURRENT,
        Dimension::TEMPERATURE,
        Dimension::AMOUNT,
        Dimension::LUMINOSITY,
        force_dim(),
        Dimension::MASS * Dimension::LENGTH.powi(2) / Dimension::TIME.powi(2),
        Dimension::MASS * Dimension::LENGTH.powi(2) / Dimension::TIME.powi(3),
        Dimension::MASS / (Dimension::LENGTH * Dimension::TIME.powi(2)),
        Dimension::CURRENT * Dimension::TIME,
        Dimension::CURRENT * Dimension::TIME * Dimension::TIME,
        Dimension::MASS * Dimension::LENGTH / Dimension::TIME.powi(2) / Dimension::CURRENT,
        Dimension::LENGTH.powi(3),
        Dimension::LUMINOSITY / Dimension::LENGTH.powi(2),
        Dimension::AMOUNT / Dimension::TIME,
    ];
    for system in [UnitSystem::SI, UnitSystem::USCS, UnitSystem::CGS] {
        for dim in dimensions {
            let Some(symbol) = canonical_unit_for_dimension(dim, &system) else {
                continue;
            };
            let info = lookup_unit_info(symbol)
                .unwrap_or_else(|| panic!("canonical symbol {symbol:?} for {system:?}"));
            assert_eq!(
                info.dimension, dim,
                "canonical symbol {symbol:?} has wrong dimension for {system:?}"
            );
        }
    }
}

#[test]
fn force_expression_displays_in_si_uscs_and_cgs() {
    // F = 75 kg * 9.81 m/s^2 = 735.75 N
    let force_value = 75.0 * 9.81;
    let force_dim = force_dim();
    let quantity = Quantity::new(force_value, force_dim);

    let cases = [
        (&UnitSystem::SI, "N", force_value),
        (&UnitSystem::USCS, "lbf", force_value / 4.448_221_615_260_5),
        (&UnitSystem::CGS, "dyn", force_value / 1e-5),
    ];
    for (system, expected_symbol, expected_value) in cases {
        let symbol = canonical_unit_for_dimension(force_dim, system)
            .unwrap_or_else(|| panic!("no force unit for {system:?}"));
        assert_eq!(symbol, expected_symbol);
        let converted = quantity
            .to_unit(symbol)
            .unwrap_or_else(|error| panic!("cannot convert force to {symbol}: {error}"));
        assert_rel_close(converted, expected_value, symbol);
    }
    assert_eq!(
        format!(
            "{:.2} {}",
            quantity.to_unit("N").unwrap(),
            canonical_unit_for_dimension(force_dim, &UnitSystem::SI).unwrap()
        ),
        "735.75 N"
    );
    assert_eq!(
        canonical_unit_for_dimension(force_dim, &UnitSystem::USCS),
        Some("lbf")
    );
    assert_eq!(
        canonical_unit_for_dimension(force_dim, &UnitSystem::CGS),
        Some("dyn")
    );
}

#[test]
fn none_mode_and_dimensionless_have_no_canonical_unit() {
    let dimensions = [
        Dimension::LENGTH,
        Dimension::MASS,
        Dimension::TIME,
        Dimension::CURRENT,
        Dimension::TEMPERATURE,
        Dimension::AMOUNT,
        Dimension::LUMINOSITY,
        force_dim(),
        Dimension::DIMENSIONLESS,
    ];
    for dim in dimensions {
        assert_eq!(
            canonical_unit_for_dimension(dim, &UnitSystem::None),
            None,
            "None mode must be dimensionless for {dim}"
        );
    }
    for system in [UnitSystem::SI, UnitSystem::USCS, UnitSystem::CGS] {
        assert_eq!(
            canonical_unit_for_dimension(Dimension::DIMENSIONLESS, &system),
            None
        );
    }
    // Unknown derived dimension has no canonical table entry.
    let unknown = Dimension([5, 3, -1, 0, 0, 0, 0]);
    for system in [UnitSystem::SI, UnitSystem::USCS, UnitSystem::CGS] {
        assert_eq!(canonical_unit_for_dimension(unknown, &system), None);
    }
}

#[test]
fn custom_unit_system_overrides_base_and_derived_units() {
    let mut custom = CustomUnitSystem::new();
    assert_eq!(custom.base, BaseUnitSystem::SI);
    assert!(custom.base_units.is_empty());
    assert!(custom.derived_units.is_empty());
    assert_eq!(
        custom.canonical_unit_for_dimension(Dimension::LENGTH),
        Some("m")
    );
    assert_eq!(custom.canonical_unit_for_dimension(force_dim()), Some("N"));

    assert_eq!(custom.set_base_unit(Dimension::LENGTH, "mm"), None);
    assert_eq!(custom.set_derived_unit(force_dim(), "kN"), None);
    assert_eq!(
        custom.set_base_unit(Dimension::LENGTH, "cm"),
        Some("mm".to_string())
    );
    let custom = custom
        .with_base_unit(Dimension::MASS, "gm")
        .with_derived_unit(
            Dimension::MASS * Dimension::LENGTH.powi(2) / Dimension::TIME.powi(2),
            "kJ",
        );

    let system = UnitSystem::Custom(custom.clone());
    assert_eq!(system, UnitSystem::custom(custom.clone()));
    assert_eq!(system, UnitSystem::from(custom.clone()));

    assert_eq!(
        canonical_unit_for_dimension(Dimension::LENGTH, &system),
        Some("cm")
    );
    assert_eq!(
        canonical_unit_for_dimension(Dimension::MASS, &system),
        Some("gm")
    );
    assert_eq!(
        canonical_unit_for_dimension(force_dim(), &system),
        Some("kN")
    );
    let energy = Dimension::MASS * Dimension::LENGTH.powi(2) / Dimension::TIME.powi(2);
    assert_eq!(canonical_unit_for_dimension(energy, &system), Some("kJ"));
    // Non-overridden dimensions inherit the SI base table.
    assert_eq!(
        canonical_unit_for_dimension(Dimension::TIME, &system),
        Some("s")
    );
    let pressure = Dimension::MASS / (Dimension::LENGTH * Dimension::TIME.powi(2));
    assert_eq!(canonical_unit_for_dimension(pressure, &system), Some("Pa"));
    assert_eq!(
        canonical_unit_for_dimension(Dimension::DIMENSIONLESS, &system),
        None
    );
}

#[test]
fn custom_unit_system_can_inherit_from_any_base_system() {
    let uscs = UnitSystem::Custom(CustomUnitSystem::with_base(BaseUnitSystem::USCS));
    assert_eq!(
        canonical_unit_for_dimension(Dimension::LENGTH, &uscs),
        Some("ft")
    );
    assert_eq!(
        canonical_unit_for_dimension(force_dim(), &uscs),
        Some("lbf")
    );
    assert_eq!(
        canonical_unit_for_dimension(Dimension::TEMPERATURE, &uscs),
        Some("°F")
    );

    let overridden = UnitSystem::custom(
        CustomUnitSystem::with_base(BaseUnitSystem::USCS).with_derived_unit(force_dim(), "N"),
    );
    assert_eq!(
        canonical_unit_for_dimension(force_dim(), &overridden),
        Some("N")
    );
    assert_eq!(
        canonical_unit_for_dimension(Dimension::MASS, &overridden),
        Some("lbm")
    );

    let none_base = UnitSystem::custom(CustomUnitSystem::with_base(BaseUnitSystem::None));
    assert_eq!(
        canonical_unit_for_dimension(Dimension::LENGTH, &none_base),
        None
    );
    let override_only = UnitSystem::custom(
        CustomUnitSystem::with_base(BaseUnitSystem::None).with_base_unit(Dimension::LENGTH, "in"),
    );
    assert_eq!(
        canonical_unit_for_dimension(Dimension::LENGTH, &override_only),
        Some("in")
    );
    assert_eq!(
        canonical_unit_for_dimension(Dimension::MASS, &override_only),
        None
    );
}

#[test]
fn custom_override_validation_and_empty_symbols_are_handled() {
    let mut custom = CustomUnitSystem::new();
    custom.set_derived_unit(force_dim(), "N");
    assert!(custom.validate().is_ok());
    custom.set_base_unit(Dimension::LENGTH, "  ");
    let error = custom.validate().unwrap_err();
    assert!(error.contains("empty unit symbol override"), "{error}");
    assert_eq!(custom.canonical_unit_for_dimension(Dimension::LENGTH), None);
    assert_eq!(custom.canonical_unit_for_dimension(force_dim()), Some("N"));

    let empty = UnitSystem::custom(CustomUnitSystem::with_base(BaseUnitSystem::None));
    for dim in [Dimension::LENGTH, force_dim(), Dimension::CURRENT] {
        assert_eq!(canonical_unit_for_dimension(dim, &empty), None);
    }
}

#[test]
fn unit_system_tables_are_deterministic_and_do_not_panic_on_hostile_dimensions() {
    let dimensions = [
        Dimension([i8::MAX, 0, 0, 0, 0, 0, 0]),
        Dimension([-128, 0, 0, 0, 0, 0, 0]),
        Dimension([127, -128, 127, -128, 127, -128, 127]),
        Dimension::DIMENSIONLESS,
    ];
    for dim in dimensions {
        for system in [
            UnitSystem::SI,
            UnitSystem::USCS,
            UnitSystem::CGS,
            UnitSystem::None,
            UnitSystem::Custom(CustomUnitSystem::default()),
        ] {
            let first = canonical_unit_for_dimension(dim, &system);
            let second = canonical_unit_for_dimension(dim, &system);
            assert_eq!(first, second);
        }
    }
    // The result borrows from a custom system and remains valid after moves of
    // the borrow target (not the system).
    let custom = CustomUnitSystem::new().with_derived_unit(force_dim(), "kN");
    let system = UnitSystem::custom(custom);
    let symbol = canonical_unit_for_dimension(force_dim(), &system).unwrap();
    assert_eq!(symbol, "kN");
    assert_eq!(system.canonical_unit_for_dimension(force_dim()), Some("kN"));
}
