//! Worksheet presentation of symbolic results.
//!
//! [`mathcrab_symbolic::render_canonical`] is a stable machine format: it sorts
//! terms for comparison (`1 + 3*x + x^3`), writes reciprocals as negative
//! powers and tags floating-point leaves with `approx(…)`. Mathcad Prime shows
//! the same results as `x^3 + 3*x + 1`, with fraction bars, square roots and
//! plain decimals. This module produces that form as linear source accepted by
//! `mathcrab-parser`, so the worksheet can typeset it in two dimensions.
//!
//! Only presentation changes here; values and factorizations are untouched.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use mathcrab_symbolic::{ExactRational, SymbolicExpr, render_canonical};

/// Binding strength of an emitted fragment, used to parenthesize operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Strength {
    Sum,
    Product,
    Power,
    Atom,
}

/// Linear source together with its sign and binding strength.
struct Fragment {
    negative: bool,
    text: String,
    strength: Strength,
}

impl Fragment {
    fn atom(text: String) -> Self {
        Self {
            negative: false,
            text,
            strength: Strength::Atom,
        }
    }

    /// Text usable as an operand that must bind at least as tightly as `min`.
    fn operand(self, min: Strength) -> String {
        if self.negative {
            format!("(-{})", self.text)
        } else if self.strength < min {
            format!("({})", self.text)
        } else {
            self.text
        }
    }

    fn signed(self) -> String {
        if self.negative {
            format!("-{}", self.text)
        } else {
            self.text
        }
    }
}

/// Render `expr` the way Mathcad Prime displays a symbolic result.
pub fn render_worksheet(expr: &SymbolicExpr) -> String {
    fragment(expr).signed()
}

fn fragment(expr: &SymbolicExpr) -> Fragment {
    match expr {
        SymbolicExpr::Exact(value) => rational_fragment(*value),
        SymbolicExpr::Approx(value) => {
            let value = value.value();
            let text = format!("{:?}", value.abs());
            Fragment {
                negative: value < 0.0,
                text: text.strip_suffix(".0").unwrap_or(&text).to_string(),
                strength: Strength::Atom,
            }
        }
        SymbolicExpr::Add(terms) => sum_fragment(terms),
        SymbolicExpr::Mul(factors) => product_fragment(factors),
        SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
            SymbolicExpr::Exact(value) if value.is_negative() => {
                product_fragment(std::slice::from_ref(expr))
            }
            _ => power_fragment(base, exponent),
        },
        SymbolicExpr::Call { function, args } => {
            let args: Vec<String> = args.iter().map(render_worksheet).collect();
            Fragment::atom(format!("{}({})", function.name(), args.join(", ")))
        }
        SymbolicExpr::Symbol(_) | SymbolicExpr::Constant(_) | SymbolicExpr::Quantity { .. } => {
            Fragment {
                negative: false,
                text: render_canonical(expr),
                strength: if matches!(expr, SymbolicExpr::Quantity { .. }) {
                    Strength::Product
                } else {
                    Strength::Atom
                },
            }
        }
    }
}

fn rational_fragment(value: ExactRational) -> Fragment {
    let numerator = value.numerator_i128().unsigned_abs();
    let denominator = value.denominator_i128();
    Fragment {
        negative: value.is_negative(),
        text: if denominator == 1 {
            numerator.to_string()
        } else {
            format!("{numerator}/{denominator}")
        },
        strength: if denominator == 1 {
            Strength::Atom
        } else {
            Strength::Product
        },
    }
}

fn power_fragment(base: &SymbolicExpr, exponent: &SymbolicExpr) -> Fragment {
    if let SymbolicExpr::Exact(value) = exponent {
        if value.numerator_i128() == 1 && value.denominator_i128() == 2 {
            return Fragment::atom(format!("sqrt({})", render_worksheet(base)));
        }
        if value.numerator_i128() == 1 && value.denominator_i128() == 1 {
            return fragment(base);
        }
    }
    Fragment {
        negative: false,
        text: format!(
            "{}^{}",
            fragment(base).operand(Strength::Atom),
            fragment(exponent).operand(Strength::Atom)
        ),
        strength: Strength::Power,
    }
}

/// Position of a term inside a sum: non-polynomial terms, then descending
/// powers, then plain numbers.
fn term_group(term: &SymbolicExpr, powers: &BTreeMap<String, i128>) -> u8 {
    match (powers.is_empty(), is_number(term)) {
        (false, _) => 1,
        (true, true) => 2,
        (true, false) => 0,
    }
}

fn is_number(expr: &SymbolicExpr) -> bool {
    matches!(expr, SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_))
}

/// Factors of a product with nested products opened up.
fn flat_factors(expr: &SymbolicExpr) -> Vec<&SymbolicExpr> {
    match expr {
        SymbolicExpr::Mul(factors) => factors.iter().flat_map(flat_factors).collect(),
        other => vec![other],
    }
}

/// Exponent of every symbol in a monomial; empty for anything else.
fn monomial_powers(term: &SymbolicExpr) -> BTreeMap<String, i128> {
    let factors = flat_factors(term);
    let mut powers = BTreeMap::new();
    for factor in factors {
        match factor {
            SymbolicExpr::Symbol(symbol) => {
                *powers.entry(symbol.as_str().to_string()).or_insert(0) += 1;
            }
            SymbolicExpr::Pow { base, exponent } => match (base.as_ref(), exponent.as_ref()) {
                (SymbolicExpr::Symbol(symbol), SymbolicExpr::Exact(value))
                    if value.is_integer() && !value.is_negative() =>
                {
                    *powers.entry(symbol.as_str().to_string()).or_insert(0) +=
                        value.numerator_i128();
                }
                _ => return BTreeMap::new(),
            },
            SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) | SymbolicExpr::Constant(_) => {}
            _ => return BTreeMap::new(),
        }
    }
    powers
}

/// Descending comparison with the alphabetically last symbol as main variable,
/// matching Prime's `b^2 + 2*a*b + a^2`.
fn compare_powers(left: &BTreeMap<String, i128>, right: &BTreeMap<String, i128>) -> Ordering {
    let mut symbols: Vec<&String> = left.keys().chain(right.keys()).collect();
    symbols.sort_unstable();
    symbols.dedup();
    for symbol in symbols.into_iter().rev() {
        let ordering = right
            .get(symbol)
            .unwrap_or(&0)
            .cmp(left.get(symbol).unwrap_or(&0));
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

fn sum_fragment(terms: &[SymbolicExpr]) -> Fragment {
    let mut keyed: Vec<_> = terms
        .iter()
        .map(|term| {
            let powers = monomial_powers(term);
            (term_group(term, &powers), powers, term)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| compare_powers(&a.1, &b.1)));
    let mut text = String::new();
    for (index, (_, _, term)) in keyed.into_iter().enumerate() {
        let part = fragment(term);
        match (index, part.negative) {
            (0, true) => text.push('-'),
            (0, false) => {}
            (_, true) => text.push_str(" - "),
            (_, false) => text.push_str(" + "),
        }
        if part.strength == Strength::Sum {
            text.push_str(&format!("({})", part.text));
        } else {
            text.push_str(&part.text);
        }
    }
    if text.is_empty() {
        text.push('0');
    }
    Fragment {
        negative: false,
        text,
        strength: Strength::Sum,
    }
}

/// Order of a factor inside a product: `2·π·(x-1)·x·sin(x)`.
fn factor_group(factor: &SymbolicExpr) -> u8 {
    match factor {
        SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) => 0,
        SymbolicExpr::Constant(_) => 1,
        SymbolicExpr::Add(_) => 2,
        SymbolicExpr::Pow { base, .. } => factor_group(base),
        SymbolicExpr::Symbol(_) => 3,
        SymbolicExpr::Mul(_) => 4,
        SymbolicExpr::Call { .. } => 5,
        SymbolicExpr::Quantity { .. } => 6,
    }
}

fn product_fragment(factors: &[SymbolicExpr]) -> Fragment {
    let mut ordered: Vec<&SymbolicExpr> = factors.iter().flat_map(flat_factors).collect();
    ordered.sort_by_key(|factor| factor_group(factor));
    let mut negative = false;
    let mut above: Vec<Fragment> = Vec::new();
    let mut below: Vec<Fragment> = Vec::new();
    for factor in ordered {
        match factor {
            SymbolicExpr::Exact(value) => {
                negative ^= value.is_negative();
                let numerator = value.numerator_i128().unsigned_abs();
                if numerator != 1 {
                    above.push(Fragment::atom(numerator.to_string()));
                }
                if value.denominator_i128() != 1 {
                    below.push(Fragment::atom(value.denominator_i128().to_string()));
                }
            }
            SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
                SymbolicExpr::Exact(value) if value.is_negative() => {
                    let positive =
                        ExactRational::new(-value.numerator_i128(), value.denominator_i128());
                    match positive {
                        Ok(positive) => {
                            below.push(power_fragment(base, &SymbolicExpr::Exact(positive)));
                        }
                        Err(_) => above.push(power_fragment(base, exponent)),
                    }
                }
                _ => above.push(power_fragment(base, exponent)),
            },
            other => {
                let mut part = fragment(other);
                negative ^= part.negative;
                part.negative = false;
                above.push(part);
            }
        }
    }
    let above = join_factors(above);
    let (text, strength) = if below.is_empty() {
        (above.text, above.strength)
    } else {
        (
            format!(
                "{}/{}",
                above.operand(Strength::Product),
                join_factors(below).operand(Strength::Power)
            ),
            Strength::Product,
        )
    };
    Fragment {
        negative,
        text,
        strength,
    }
}

fn join_factors(mut factors: Vec<Fragment>) -> Fragment {
    match factors.len() {
        0 => Fragment::atom("1".to_string()),
        1 => factors.remove(0),
        _ => Fragment {
            negative: false,
            text: factors
                .into_iter()
                .map(|factor| {
                    // A nested quotient would swallow the factors after it.
                    let min = if factor.text.contains('/') {
                        Strength::Power
                    } else {
                        Strength::Product
                    };
                    factor.operand(min)
                })
                .collect::<Vec<_>>()
                .join("*"),
            strength: Strength::Product,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_symbolic::{NoCancel, SymbolicContext, parse_symbolic};

    fn shown(source: &str) -> String {
        render_worksheet(&parse_symbolic(source).expect("symbolic source"))
    }

    #[test]
    fn sums_follow_primes_descending_order() {
        assert_eq!(shown("1 + 3*x + 3*x^2 + x^3"), "x^3 + 3*x^2 + 3*x + 1");
        assert_eq!(shown("1 - x"), "-x + 1");
        assert_eq!(shown("3*x - x^2 - 1"), "-x^2 + 3*x - 1");
        assert_eq!(shown("a^2 + 2*a*b + b^2"), "b^2 + 2*a*b + a^2");
        assert_eq!(shown("x^(1/2) + x*y + y^2"), "sqrt(x) + y^2 + x*y");
    }

    #[test]
    fn reciprocals_become_fractions() {
        assert_eq!(shown("x*sin(x)/2"), "x*sin(x)/2");
        assert_eq!(shown("1/3"), "1/3");
        assert_eq!(shown("-1/(2*(x+1))"), "-1/(2*(x + 1))");
        assert_eq!(shown("x^(-2)"), "1/x^2");
        assert_eq!(shown("2^(1/2)/2"), "sqrt(2)/2");
        assert_eq!(shown("(1+x)^(-1/2)*3/7"), "3/(7*sqrt(x + 1))");
    }

    #[test]
    fn approximate_leaves_are_plain_decimals() {
        assert_eq!(shown("approx(0.333333)"), "0.333333");
        assert_eq!(shown("approx(-2.0)*x"), "-2*x");
    }

    #[test]
    fn displayed_text_keeps_the_value() {
        for source in [
            "1 + 3*x + x^3",
            "(x-2)*(x-1)*x",
            "-1/(2*(x+1)) + 1/(2*(x-1))",
            "(a+b)^2/(c*d^3)",
            "-(x+1)^2*sin(x)",
            "x^(y+1)",
            "(-2)^x",
        ] {
            let original = parse_symbolic(source).unwrap();
            let text = render_worksheet(&original);
            let reparsed = parse_symbolic(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
            let context = SymbolicContext::default();
            let settled = |expr: &SymbolicExpr| {
                let expanded = context.expand(expr, &NoCancel).unwrap();
                render_canonical(&context.simplify(&expanded, &NoCancel).unwrap().expr)
            };
            assert_eq!(
                settled(&reparsed),
                settled(&original),
                "{source} displayed as {text}"
            );
            assert!(
                mathcrab_parser::parse_statement(&text).is_ok(),
                "worksheet parser rejects {text}"
            );
        }
    }
}
