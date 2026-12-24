//! Selectable worksheet unit systems and canonical display-unit tables.
//!
//! The built-in tables mirror the Mathcad Prime 12 unit-system definitions in
//! `mcdstaticunitsystemsi`, `mcdstaticunitsystemus`, and
//! `mcdstaticunitsystemcgs` (base and derived display units) with symbols
//! normalized to the spellings used by this crate's unit catalogue (for
//! example `dyn`, `erg`, and `lbm`). `USCS` additionally maps energy to `BTU`
//! and temperature to `°F` as specified for Mathcad's US customary preset.
//!
//! `UnitSystem::None` is dimensionless mode: it never selects a display unit.
//! `UnitSystem::Custom` starts from a built-in base system and may override any
//! base or derived dimension's display unit.

use std::collections::BTreeMap;

use crate::Dimension;

const fn d(l: i8, m: i8, t: i8, i: i8, th: i8, n: i8, j: i8) -> Dimension {
    Dimension([l, m, t, i, th, n, j])
}

const FORCE: Dimension = d(1, 1, -2, 0, 0, 0, 0);
const ENERGY: Dimension = d(2, 1, -2, 0, 0, 0, 0);
const POWER: Dimension = d(2, 1, -3, 0, 0, 0, 0);
const PRESSURE: Dimension = d(-1, 1, -2, 0, 0, 0, 0);
const CHARGE: Dimension = d(0, 0, 1, 1, 0, 0, 0);
const POTENTIAL: Dimension = d(2, 1, -3, -1, 0, 0, 0);
const CAPACITANCE: Dimension = d(-2, -1, 4, 2, 0, 0, 0);
const RESISTANCE: Dimension = d(2, 1, -3, -2, 0, 0, 0);
const CONDUCTANCE: Dimension = d(-2, -1, 3, 2, 0, 0, 0);
const MAGNETIC_FLUX: Dimension = d(2, 1, -2, -1, 0, 0, 0);
const MAGNETIC_FLUX_DENSITY: Dimension = d(0, 1, -2, -1, 0, 0, 0);
const INDUCTANCE: Dimension = d(2, 1, -2, -2, 0, 0, 0);
const VOLUME: Dimension = d(3, 0, 0, 0, 0, 0, 0);
const ILLUMINANCE: Dimension = d(-2, 0, 0, 0, 0, 0, 1);
const DOSE: Dimension = d(2, 0, -2, 0, 0, 0, 0);
const CATALYTIC_ACTIVITY: Dimension = d(0, 0, -1, 0, 0, 1, 0);
const DYNAMIC_VISCOSITY: Dimension = d(-1, 1, -1, 0, 0, 0, 0);
const KINEMATIC_VISCOSITY: Dimension = d(2, 0, -1, 0, 0, 0, 0);

/// SI base and derived display units (Prime 12 `SystemSIBase`/`SystemSIDerived`).
const SI_UNITS: &[(Dimension, &str)] = &[
    (Dimension::LENGTH, "m"),
    (Dimension::MASS, "kg"),
    (Dimension::TIME, "s"),
    (Dimension::CURRENT, "A"),
    (Dimension::TEMPERATURE, "K"),
    (Dimension::AMOUNT, "mol"),
    (Dimension::LUMINOSITY, "cd"),
    (FORCE, "N"),
    (ENERGY, "J"),
    (POWER, "W"),
    (PRESSURE, "Pa"),
    (CHARGE, "C"),
    (POTENTIAL, "V"),
    (CAPACITANCE, "F"),
    (RESISTANCE, "Ω"),
    (CONDUCTANCE, "S"),
    (MAGNETIC_FLUX, "Wb"),
    (MAGNETIC_FLUX_DENSITY, "T"),
    (INDUCTANCE, "H"),
    (VOLUME, "L"),
    (ILLUMINANCE, "lx"),
];

/// US customary display units (Prime 12 `SystemUSBase`/`SystemUSDerived`).
const USCS_UNITS: &[(Dimension, &str)] = &[
    (Dimension::LENGTH, "ft"),
    (Dimension::MASS, "lbm"),
    (Dimension::TIME, "s"),
    (Dimension::CURRENT, "A"),
    (Dimension::TEMPERATURE, "°F"),
    (Dimension::AMOUNT, "mol"),
    (Dimension::LUMINOSITY, "cd"),
    (FORCE, "lbf"),
    (ENERGY, "BTU"),
    (POWER, "W"),
    (PRESSURE, "psi"),
    (CHARGE, "C"),
    (POTENTIAL, "V"),
    (CAPACITANCE, "F"),
    (RESISTANCE, "Ω"),
    (CONDUCTANCE, "S"),
    (MAGNETIC_FLUX, "Wb"),
    (MAGNETIC_FLUX_DENSITY, "T"),
    (INDUCTANCE, "H"),
    (VOLUME, "gal"),
    (ILLUMINANCE, "lx"),
    (DOSE, "Sv"),
    (CATALYTIC_ACTIVITY, "kat"),
    (KINEMATIC_VISCOSITY, "St"),
];

/// CGS display units (Prime 12 `SystemCGSBase`/`SystemCGSDerived`).
const CGS_UNITS: &[(Dimension, &str)] = &[
    (Dimension::LENGTH, "cm"),
    (Dimension::MASS, "gm"),
    (Dimension::TIME, "s"),
    (Dimension::TEMPERATURE, "K"),
    (Dimension::AMOUNT, "mol"),
    (Dimension::LUMINOSITY, "cd"),
    (FORCE, "dyn"),
    (ENERGY, "erg"),
    (POWER, "W"),
    (PRESSURE, "Ba"),
    (VOLUME, "mL"),
    (ILLUMINANCE, "lx"),
    (DOSE, "Sv"),
    (CATALYTIC_ACTIVITY, "kat"),
    (DYNAMIC_VISCOSITY, "P"),
    (KINEMATIC_VISCOSITY, "St"),
];

/// Built-in base system used by a [`CustomUnitSystem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BaseUnitSystem {
    /// International System of Units (default).
    #[default]
    SI,
    /// US customary units.
    USCS,
    /// Centimetre-gram-second units.
    CGS,
    /// Dimensionless mode with no default units.
    None,
}

impl BaseUnitSystem {
    const fn table(self) -> Option<&'static [(Dimension, &'static str)]> {
        match self {
            Self::SI => Some(SI_UNITS),
            Self::USCS => Some(USCS_UNITS),
            Self::CGS => Some(CGS_UNITS),
            Self::None => None,
        }
    }
}

impl From<BaseUnitSystem> for UnitSystem {
    fn from(base: BaseUnitSystem) -> Self {
        match base {
            BaseUnitSystem::SI => Self::SI,
            BaseUnitSystem::USCS => Self::USCS,
            BaseUnitSystem::CGS => Self::CGS,
            BaseUnitSystem::None => Self::None,
        }
    }
}

/// Selectable unit system for a worksheet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UnitSystem {
    /// International System of Units (default).
    #[default]
    SI,
    /// US customary system (`ft`, `lbm`, `s`, `lbf`, `BTU`, `psi`, `°F`).
    USCS,
    /// Centimetre-gram-second system (`cm`, `g`, `s`, `dyn`, `erg`).
    CGS,
    /// Dimensionless mode: no canonical display unit is selected.
    None,
    /// User overrides for base/derived default display units.
    Custom(CustomUnitSystem),
}

impl From<CustomUnitSystem> for UnitSystem {
    fn from(custom: CustomUnitSystem) -> Self {
        Self::Custom(custom)
    }
}

impl UnitSystem {
    /// Construct a custom unit system.
    pub const fn custom(custom: CustomUnitSystem) -> Self {
        Self::Custom(custom)
    }

    /// Return the canonical display unit for `dim`, if this system has one.
    ///
    /// Equivalent to [`canonical_unit_for_dimension`].
    pub fn canonical_unit_for_dimension(&self, dim: Dimension) -> Option<&str> {
        canonical_unit_for_dimension(dim, self)
    }
}

/// User-customized unit-system overrides.
///
/// `base` selects the built-in table used for dimensions without an override;
/// `base_units` and `derived_units` map dimensions to display-unit symbols.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CustomUnitSystem {
    /// Built-in unit system supplying defaults for non-overridden dimensions.
    pub base: BaseUnitSystem,
    /// Overrides for base-dimension display units.
    pub base_units: BTreeMap<Dimension, String>,
    /// Overrides for derived-dimension display units.
    pub derived_units: BTreeMap<Dimension, String>,
}

impl CustomUnitSystem {
    /// Create a custom system inheriting from SI with no overrides.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a custom system inheriting from `base` with no overrides.
    pub fn with_base(base: BaseUnitSystem) -> Self {
        Self {
            base,
            ..Self::default()
        }
    }

    /// Insert a base-dimension display-unit override, returning the previous
    /// symbol if one was present.
    pub fn set_base_unit(&mut self, dim: Dimension, symbol: impl Into<String>) -> Option<String> {
        self.base_units.insert(dim, symbol.into())
    }

    /// Insert a derived-dimension display-unit override, returning the
    /// previous symbol if one was present.
    pub fn set_derived_unit(
        &mut self,
        dim: Dimension,
        symbol: impl Into<String>,
    ) -> Option<String> {
        self.derived_units.insert(dim, symbol.into())
    }

    /// Builder form of [`Self::set_base_unit`].
    pub fn with_base_unit(mut self, dim: Dimension, symbol: impl Into<String>) -> Self {
        self.set_base_unit(dim, symbol);
        self
    }

    /// Builder form of [`Self::set_derived_unit`].
    pub fn with_derived_unit(mut self, dim: Dimension, symbol: impl Into<String>) -> Self {
        self.set_derived_unit(dim, symbol);
        self
    }

    /// Return the canonical display unit for `dim`, applying overrides first.
    pub fn canonical_unit_for_dimension(&self, dim: Dimension) -> Option<&str> {
        if dim.is_dimensionless() {
            return None;
        }
        if let Some(symbol) = self
            .derived_units
            .get(&dim)
            .or_else(|| self.base_units.get(&dim))
        {
            let symbol = symbol.as_str();
            return if symbol.trim().is_empty() {
                None
            } else {
                Some(symbol)
            };
        }
        self.base.table().and_then(|table| lookup(table, dim))
    }

    /// Validate that all override symbols are non-empty.
    pub fn validate(&self) -> Result<(), String> {
        for (dim, symbol) in self.base_units.iter().chain(self.derived_units.iter()) {
            if symbol.trim().is_empty() {
                return Err(format!("empty unit symbol override for dimension {dim}"));
            }
        }
        Ok(())
    }
}

/// Return the canonical display unit symbol for a physical dimension in the
/// given unit system.
///
/// Returns `None` for dimensionless quantities, for [`UnitSystem::None`], and
/// for derived dimensions that have no canonical entry in the selected table.
/// For [`UnitSystem::Custom`], overrides are checked before the base system
/// table, so the returned `&str` may borrow from the custom system.
pub fn canonical_unit_for_dimension(dim: Dimension, system: &UnitSystem) -> Option<&str> {
    if dim.is_dimensionless() {
        return None;
    }
    match system {
        UnitSystem::SI => lookup(SI_UNITS, dim),
        UnitSystem::USCS => lookup(USCS_UNITS, dim),
        UnitSystem::CGS => lookup(CGS_UNITS, dim),
        UnitSystem::None => None,
        UnitSystem::Custom(custom) => custom.canonical_unit_for_dimension(dim),
    }
}

fn lookup(table: &'static [(Dimension, &'static str)], dim: Dimension) -> Option<&'static str> {
    table
        .iter()
        .find_map(|(candidate, symbol)| (*candidate == dim).then_some(*symbol))
}
