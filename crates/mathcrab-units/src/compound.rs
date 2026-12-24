//! Units written as products, quotients and powers of other units, such as
//! `kN·m`, `km/hr` or `kg*m^2/s^3`.

use crate::{Dimension, UnitScale, lookup_unit_scale};

/// Deepest nesting of parentheses.
const MAX_DEPTH: usize = 16;

/// The factor to SI units and the dimension of a unit expression.
pub(crate) fn parse(text: &str) -> Option<(UnitScale, Dimension)> {
    let mut parser = Parser {
        rest: text,
        depth: 0,
    };
    let (factor, dim) = parser.product()?;
    let is_whole = parser.rest.trim_start().is_empty();
    (is_whole && factor.is_finite() && factor > 0.0).then_some((UnitScale::Linear(factor), dim))
}

struct Parser<'a> {
    rest: &'a str,
    depth: usize,
}

type Scaled = (f64, Dimension);

impl Parser<'_> {
    fn eat(&mut self, options: &[char]) -> Option<char> {
        let rest = self.rest.trim_start();
        let c = rest.chars().next().filter(|c| options.contains(c))?;
        self.rest = &rest[c.len_utf8()..];
        Some(c)
    }

    fn product(&mut self) -> Option<Scaled> {
        let (mut factor, mut dim) = self.power()?;
        while let Some(operator) = self.eat(&['*', '·', '⋅', '/']) {
            let (next, next_dim) = self.power()?;
            if operator == '/' {
                factor /= next;
                dim = dim.checked_div(next_dim)?;
            } else {
                factor *= next;
                dim = dim.checked_mul(next_dim)?;
            }
        }
        Some((factor, dim))
    }

    fn power(&mut self) -> Option<Scaled> {
        let (factor, dim) = self.atom()?;
        let exponent = if self.eat(&['^']).is_some() {
            let in_parentheses = self.eat(&['(']).is_some();
            let exponent = self.integer()?;
            if in_parentheses {
                self.eat(&[')'])?;
            }
            exponent
        } else {
            self.superscript()?
        };
        Some((factor.powi(exponent.into()), dim.checked_powi(exponent)?))
    }

    fn atom(&mut self) -> Option<Scaled> {
        if self.eat(&['(']).is_some() {
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return None;
            }
            let inner = self.product()?;
            self.depth -= 1;
            self.eat(&[')'])?;
            return Some(inner);
        }
        let rest = self.rest.trim_start();
        let is_end = |c: char| "*·⋅/^() ".contains(c) || is_superscript(c);
        let (symbol, rest) = rest.split_at(rest.find(is_end).unwrap_or(rest.len()));
        self.rest = rest;
        if symbol == "1" {
            return Some((1.0, Dimension::DIMENSIONLESS));
        }
        match lookup_unit_scale(symbol)? {
            (UnitScale::Linear(factor), dim) => Some((factor, dim)),
            // An absolute temperature has no products.
            (UnitScale::Affine { .. }, _) => None,
        }
    }

    fn integer(&mut self) -> Option<i8> {
        let sign = if self.eat(&['-', '−']).is_some() {
            "-"
        } else {
            ""
        };
        let rest = self.rest.trim_start();
        let end = rest.find(|c: char| !c.is_ascii_digit());
        let (digits, rest) = rest.split_at(end.unwrap_or(rest.len()));
        self.rest = rest;
        format!("{sign}{digits}").parse().ok()
    }

    /// The exponent in small raised digits, or 1 without one.
    fn superscript(&mut self) -> Option<i8> {
        let end = self.rest.find(|c| !is_superscript(c));
        let (raised, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        if raised.is_empty() {
            return Some(1);
        }
        self.rest = rest;
        let digits: String = raised.chars().filter_map(plain_digit).collect();
        digits.parse().ok()
    }
}

const SUPERSCRIPTS: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹⁻";

fn is_superscript(c: char) -> bool {
    SUPERSCRIPTS.contains(c)
}

fn plain_digit(c: char) -> Option<char> {
    let index = SUPERSCRIPTS.chars().position(|raised| raised == c)?;
    "0123456789-".chars().nth(index)
}

#[cfg(test)]
mod tests {
    use crate::{UnitScale, lookup_unit_text};

    #[test]
    fn products_quotients_and_powers() {
        let factor = |text: &str| match lookup_unit_text(text) {
            Some((UnitScale::Linear(factor), dim)) => (factor, dim.to_string()),
            other => panic!("{text}: {other:?}"),
        };
        assert_eq!(factor("kN*m"), (1000.0, "m^2·kg·s^-2".into()));
        assert_eq!(factor("kN·m"), factor("kN*m"));
        assert_eq!(factor("N*m/s"), factor("W"));
        assert_eq!(factor("kg * m^2 / (s^3)"), factor("W"));
        assert_eq!(factor("kg·m²·s⁻³"), factor("W"));
        assert_eq!(factor("s^-1"), factor("1/s"));
        assert_eq!(factor("s^(-1)"), factor("1/s"));
        assert_eq!(factor("m/s/s"), factor("m/s^2"));
        assert!((factor("km/hr").0 - 1.0 / 3.6).abs() < 1e-15);
        for text in [
            "kN*", "*m", "m^x", "m^", "(m", "m)", "kN m^2", "degC/m", "xyz*m", "m^999",
        ] {
            assert_eq!(lookup_unit_text(text), None, "{text}");
        }
    }
}
