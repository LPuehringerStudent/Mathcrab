//! Rational powers and fractional dimension exponents (Mathcad's 1/60000 grid).

use mathcrab_units::{Dimension, lookup_unit_info};

#[test]
fn rational_powers_keep_integer_and_fractional_exponents() {
    let area = Dimension::LENGTH.powi(2);
    assert_eq!(area.checked_powf(0.5), Some(Dimension::LENGTH));
    assert_eq!(area.checked_pow_ratio(1, 2), Some(Dimension::LENGTH));

    let volume = Dimension::LENGTH.powi(3);
    assert_eq!(volume.checked_pow_ratio(1, 3), Some(Dimension::LENGTH));
    assert_eq!(
        volume.checked_pow_ratio(2, 3),
        Some(Dimension::LENGTH.powi(2))
    );

    let force = lookup_unit_info("N").unwrap().dim;
    let root_force = force.checked_powf(0.5).unwrap();
    assert_eq!(root_force.to_string(), "m^0.5·kg^0.5·s^-1");
    assert_eq!(root_force.checked_powi(2), Some(force));

    let root_length = Dimension::LENGTH.checked_powf(0.5).unwrap();
    assert_eq!(root_length.to_string(), "m^0.5");
    assert!(!root_length.is_integral());
    assert!(!root_length.is_dimensionless());
    assert_eq!(
        Dimension::from_bits(Dimension::LENGTH.to_bits()),
        Dimension::LENGTH
    );
}

#[test]
fn rational_power_overflow_and_invalid_values_are_rejected() {
    let length = Dimension::LENGTH;
    assert_eq!(length.checked_powf(f64::NAN), None);
    assert_eq!(length.checked_powf(f64::INFINITY), None);
    assert_eq!(length.checked_powf(128.0), None);
    assert_eq!(length.checked_pow_ratio(1, 0), None);
    assert_eq!(
        Dimension::DIMENSIONLESS.checked_pow_ratio(1, 2),
        Some(Dimension::DIMENSIONLESS)
    );
}
