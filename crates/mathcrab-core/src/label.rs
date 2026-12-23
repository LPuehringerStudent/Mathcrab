//! Labels that tell apart names spelled the same way.
//!
//! `m` can be a mass and the metre in one worksheet. A label on a name says
//! which one is meant: `m` labelled as a unit is always the metre, no matter
//! what the worksheet defines.
//!
//! The label is part of the name. It is one trailing variation selector, an
//! invisible character no identifier contains otherwise, so labels survive
//! wherever names do: in the tree, in source text, in files and on the
//! clipboard. Code that shows a name to a person uses [`NameLabel::base`].

/// What kind of thing a name stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NameLabel {
    /// A variable of the worksheet.
    Variable,
    /// A unit of measurement.
    Unit,
    /// A built-in constant.
    Constant,
    /// A function.
    Function,
    /// A worksheet setting such as `TOL`.
    System,
    /// A word of the language.
    Keyword,
}

/// Bytes a label adds to a name.
pub(crate) const MARK_LEN: usize = 3;

/// First two bytes of every mark in UTF-8.
const MARK_LEAD: [u8; 2] = [0xef, 0xb8];

impl NameLabel {
    /// Every label.
    pub const ALL: [Self; 6] = [
        Self::Variable,
        Self::Unit,
        Self::Constant,
        Self::Function,
        Self::System,
        Self::Keyword,
    ];

    /// Character that carries this label at the end of a name.
    pub const fn mark(self) -> char {
        match self {
            Self::Variable => '\u{FE08}',
            Self::Unit => mathcrab_units::UNIT_MARK,
            Self::Constant => '\u{FE0A}',
            Self::Function => '\u{FE0B}',
            Self::System => '\u{FE0C}',
            Self::Keyword => '\u{FE0D}',
        }
    }

    /// Label carried by a character, if it is a mark.
    pub const fn from_mark(ch: char) -> Option<Self> {
        Some(match ch {
            '\u{FE08}' => Self::Variable,
            mathcrab_units::UNIT_MARK => Self::Unit,
            '\u{FE0A}' => Self::Constant,
            '\u{FE0B}' => Self::Function,
            '\u{FE0C}' => Self::System,
            '\u{FE0D}' => Self::Keyword,
            _ => return None,
        })
    }

    /// Split a name into its visible part and its label.
    #[inline]
    pub fn split(name: &str) -> (&str, Option<Self>) {
        let bytes = name.as_bytes();
        // Marks are the only names ending in these bytes, and most names are
        // told apart by the first comparison.
        if bytes
            .last()
            .is_none_or(|last| !(0x88..=0x8d).contains(last))
        {
            return (name, None);
        }
        let Some(start) = bytes.len().checked_sub(MARK_LEN) else {
            return (name, None);
        };
        if bytes[start..start + 2] != MARK_LEAD {
            return (name, None);
        }
        let label = name[start..].chars().next().and_then(Self::from_mark);
        match label {
            Some(label) => (&name[..start], Some(label)),
            None => (name, None),
        }
    }

    /// Visible part of a name.
    #[inline]
    pub fn base(name: &str) -> &str {
        Self::split(name).0
    }

    /// Label of a name.
    #[inline]
    pub fn of(name: &str) -> Option<Self> {
        Self::split(name).1
    }

    /// `name` with this label in place of any other.
    pub fn apply(self, name: &str) -> String {
        let mut labelled = Self::base(name).to_string();
        labelled.push(self.mark());
        labelled
    }

    /// Text without any label, for showing source or messages to a person.
    pub fn strip_all(text: &str) -> std::borrow::Cow<'_, str> {
        let is_mark = |ch: char| Self::from_mark(ch).is_some();
        if text.contains(is_mark) {
            text.replace(is_mark, "").into()
        } else {
            text.into()
        }
    }

    /// Whether this label asks for something defined in the worksheet, or for
    /// a built-in function.
    pub const fn names_definition(self) -> bool {
        matches!(self, Self::Variable | Self::Function)
    }
}

/// Whether a local name (a parameter, a loop variable, a program variable) is
/// what `used` refers to, given that one of them has a label.
#[cold]
pub(crate) fn binds_labelled(binder: &str, used: &str) -> bool {
    let (binder, binder_label) = NameLabel::split(binder);
    let (used, used_label) = NameLabel::split(used);
    binder == used
        && match (binder_label, used_label) {
            (_, None) => true,
            (None, Some(label)) => label.names_definition(),
            (Some(a), Some(b)) => a == b,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_part_of_the_name() {
        for label in NameLabel::ALL {
            let name = label.apply("F_max");
            assert_eq!(name.len(), "F_max".len() + MARK_LEN);
            assert_eq!(NameLabel::split(&name), ("F_max", Some(label)));
            assert_eq!(NameLabel::Unit.apply(&name), NameLabel::Unit.apply("F_max"));
            assert_eq!(NameLabel::strip_all(&format!("{name}+1")), "F_max+1");
        }
        for name in ["", "m", "Ω", "°", "ψ", "ℍ", "\u{FE07}", "x\u{FE0F}", "f′"] {
            assert_eq!(NameLabel::split(name), (name, None));
        }
    }
}
