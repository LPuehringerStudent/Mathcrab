//! Warnings for definitions that give a name a new meaning.
//!
//! `m := 5` is allowed, but `m` no longer stands for the meter below it. The
//! worksheet marks such definitions, and the user picks which kinds count.

use mathcrab_core::NameLabel;

/// What a name meant before it was defined again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Redefinition {
    /// A constant such as `π` or `e`.
    BuiltInConstant,
    /// A function of the library such as `sin`.
    BuiltInFunction,
    /// A unit such as `m`.
    BuiltInUnit,
    /// A setting of the worksheet such as `ORIGIN`.
    BuiltInVariable,
    /// A function defined further up.
    UserFunction,
    /// A variable defined further up.
    UserVariable,
}

impl Redefinition {
    /// The kinds that are built in, in the order of menus.
    pub const BUILT_IN: [Self; 4] = [
        Self::BuiltInConstant,
        Self::BuiltInFunction,
        Self::BuiltInUnit,
        Self::BuiltInVariable,
    ];

    /// The kinds that come from the worksheet, in the order of menus.
    pub const USER: [Self; 2] = [Self::UserFunction, Self::UserVariable];

    /// Name of the kind in menus, below a heading that says where it is from.
    pub fn label(self) -> &'static str {
        match self {
            Self::BuiltInConstant => "Constants",
            Self::BuiltInFunction | Self::UserFunction => "Functions",
            Self::BuiltInUnit => "Units",
            Self::BuiltInVariable => "Settings such as ORIGIN",
            Self::UserVariable => "Variables",
        }
    }

    /// The built-in meaning of `name`, if it has one.
    pub fn of_built_in(name: &str) -> Option<Self> {
        match name {
            "ORIGIN" | "TOL" | "CTOL" => Some(Self::BuiltInVariable),
            "π" | "pi" | "e" | "γ" | "Catalan" | "NaN" | "undefined" | "∞" | "infinity" => {
                Some(Self::BuiltInConstant)
            }
            _ if mathcrab_render::is_builtin_function(name) => Some(Self::BuiltInFunction),
            _ if mathcrab_core::lookup_unit(name).is_some() => Some(Self::BuiltInUnit),
            _ => None,
        }
    }

    /// One sentence for the person who defined `name`.
    pub fn message(self, name: &str) -> String {
        let name = NameLabel::base(name);
        match self {
            Self::BuiltInConstant => {
                format!("“{name}” replaces the built-in constant from here on")
            }
            Self::BuiltInFunction => {
                format!("“{name}” replaces the built-in function from here on")
            }
            Self::BuiltInUnit => {
                let unit = mathcrab_core::lookup_unit_info(name).map(|unit| unit.name);
                match unit {
                    Some(unit) => {
                        format!("“{name}” replaces the built-in unit {unit} from here on")
                    }
                    None => format!("“{name}” replaces the built-in unit from here on"),
                }
            }
            Self::BuiltInVariable => format!("“{name}” changes a setting of the worksheet"),
            Self::UserFunction => format!("“{name}” replaces the function defined further up"),
            Self::UserVariable => format!("“{name}” replaces the value defined further up"),
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }

    /// Name of the kind in the preferences file.
    fn key(self) -> &'static str {
        match self {
            Self::BuiltInConstant => "constants",
            Self::BuiltInFunction => "functions",
            Self::BuiltInUnit => "units",
            Self::BuiltInVariable => "settings",
            Self::UserFunction => "own_functions",
            Self::UserVariable => "own_variables",
        }
    }
}

/// The kinds of [`Redefinition`] that are marked in the worksheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RedefinitionWarnings(u8);

impl Default for RedefinitionWarnings {
    /// Everything but the settings: `ORIGIN := 1` is always meant.
    fn default() -> Self {
        let mut warnings = Self::ALL;
        warnings.set(Redefinition::BuiltInVariable, false);
        warnings
    }
}

impl RedefinitionWarnings {
    /// Every kind.
    pub const ALL: Self = Self(0b11_1111);
    /// No kind.
    pub const NONE: Self = Self(0);

    /// Whether `kind` is marked.
    pub fn shows(self, kind: Redefinition) -> bool {
        self.0 & kind.bit() != 0
    }

    /// Mark `kind`, or stop marking it.
    pub fn set(&mut self, kind: Redefinition, shown: bool) {
        if shown {
            self.0 |= kind.bit();
        } else {
            self.0 &= !kind.bit();
        }
    }

    fn kinds() -> impl Iterator<Item = Redefinition> {
        Redefinition::BUILT_IN.into_iter().chain(Redefinition::USER)
    }

    /// Text for the preferences file.
    pub fn to_text(self) -> String {
        let shown: Vec<&str> = Self::kinds()
            .filter(|&kind| self.shows(kind))
            .map(Redefinition::key)
            .collect();
        shown.join(",")
    }

    /// Read what [`to_text`](Self::to_text) wrote; unknown words are skipped.
    pub fn from_text(text: &str) -> Self {
        let mut warnings = Self::NONE;
        for word in text.split(',').map(str::trim) {
            if let Some(kind) = Self::kinds().find(|kind| kind.key() == word) {
                warnings.set(kind, true);
            }
        }
        warnings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_names_are_told_apart() {
        for (name, kind) in [
            ("π", Some(Redefinition::BuiltInConstant)),
            ("e", Some(Redefinition::BuiltInConstant)),
            ("sin", Some(Redefinition::BuiltInFunction)),
            ("m", Some(Redefinition::BuiltInUnit)),
            ("kN", Some(Redefinition::BuiltInUnit)),
            ("ORIGIN", Some(Redefinition::BuiltInVariable)),
            ("load", None),
            // The usual index of a range is no warning.
            ("i", None),
        ] {
            assert_eq!(Redefinition::of_built_in(name), kind, "{name}");
        }
        assert!(
            Redefinition::BuiltInUnit
                .message("kN")
                .contains("kilonewton")
        );
    }

    #[test]
    fn the_choice_survives_the_preferences_file() {
        let standard = RedefinitionWarnings::default();
        assert!(standard.shows(Redefinition::BuiltInUnit));
        assert!(!standard.shows(Redefinition::BuiltInVariable));
        let mut some = RedefinitionWarnings::NONE;
        some.set(Redefinition::UserFunction, true);
        for warnings in [
            standard,
            some,
            RedefinitionWarnings::ALL,
            RedefinitionWarnings::NONE,
        ] {
            assert_eq!(
                RedefinitionWarnings::from_text(&warnings.to_text()),
                warnings
            );
        }
        some.set(Redefinition::UserFunction, false);
        assert_eq!(some, RedefinitionWarnings::NONE);
    }
}
