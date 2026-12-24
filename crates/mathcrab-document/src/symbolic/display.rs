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

use mathcrab_symbolic::{Constant, ExactRational, SymbolicExpr, render_canonical};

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

/// Order of the terms of a sum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TermOrder {
    /// `x^2 + x + 1`, the form of ordinary results.
    #[default]
    Descending,
    /// `1 + x + x^2/2`, lowest powers first.
    Series,
    /// `1 + 1/(2 + x)`, the remaining fraction last.
    ContinuedFraction,
}

/// Render `expr` the way Mathcad Prime displays a symbolic result.
pub fn render_worksheet(expr: &SymbolicExpr) -> String {
    render_worksheet_ordered(expr, TermOrder::Descending)
}

/// Like [`render_worksheet`] with a chosen order of terms.
pub fn render_worksheet_ordered(expr: &SymbolicExpr, order: TermOrder) -> String {
    fragment(expr, order).signed()
}

fn fragment(expr: &SymbolicExpr, order: TermOrder) -> Fragment {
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
        SymbolicExpr::Add(terms) => sum_fragment(terms, order),
        SymbolicExpr::Mul(factors) => product_fragment(factors, order),
        SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
            SymbolicExpr::Exact(value) if value.is_negative() => {
                product_fragment(std::slice::from_ref(expr), order)
            }
            _ => power_fragment(base, exponent, order),
        },
        SymbolicExpr::Call { function, args } => {
            let mut args: Vec<String> = args
                .iter()
                .map(|arg| fragment(arg, order).signed())
                .collect();
            let name = function.name();
            let name = match name.as_str() {
                "log10" => "log",
                // The worksheet function starts with the abscissa.
                "atan2" => {
                    args.reverse();
                    "atan2"
                }
                name => name,
            };
            Fragment::atom(format!("{name}({})", args.join(", ")))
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

fn power_fragment(base: &SymbolicExpr, exponent: &SymbolicExpr, order: TermOrder) -> Fragment {
    if let SymbolicExpr::Exact(value) = exponent {
        if value.numerator_i128() == 1 && value.denominator_i128() == 2 {
            return Fragment::atom(format!("sqrt({})", fragment(base, order).signed()));
        }
        if value.numerator_i128() == 1 && value.denominator_i128() == 1 {
            return fragment(base, nested_order(base, order));
        }
    }
    Fragment {
        negative: false,
        text: format!(
            "{}^{}",
            fragment(base, nested_order(base, order)).operand(Strength::Atom),
            fragment(exponent, order).operand(Strength::Atom)
        ),
        strength: Strength::Power,
    }
}

/// Order inside an operand: a series around 1 is written in `x - 1`.
fn nested_order(expr: &SymbolicExpr, order: TermOrder) -> TermOrder {
    let SymbolicExpr::Add(terms) = expr else {
        return order;
    };
    let polynomial = terms
        .iter()
        .all(|term| is_number(term) || !monomial_powers(term).is_empty());
    if polynomial && !render_worksheet(expr).starts_with('-') {
        TermOrder::Descending
    } else {
        order
    }
}

/// Position of a term inside a sum: non-polynomial terms, then descending
/// powers, then numbers, then imaginary parts. Beside a multiple of a generated
/// number a constant comes first, as in `π/2 + π*_n`.
fn term_group(term: &SymbolicExpr, powers: &BTreeMap<String, i128>, generated: bool) -> u8 {
    if is_imaginary(term) {
        return 3;
    }
    let constant = is_number(term) || (!generated && term.symbols().is_empty());
    match (powers.is_empty(), constant) {
        (false, _) => 1,
        (true, true) => 2,
        (true, false) => 0,
    }
}

fn is_number(expr: &SymbolicExpr) -> bool {
    matches!(expr, SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_))
}

fn is_imaginary(term: &SymbolicExpr) -> bool {
    flat_factors(term)
        .iter()
        .any(|factor| matches!(factor, SymbolicExpr::Constant(Constant::ImaginaryUnit)))
}

/// Whether a term is divided by a sum.
fn has_reciprocal(term: &SymbolicExpr) -> bool {
    flat_factors(term).into_iter().any(|factor| {
        matches!(factor, SymbolicExpr::Pow { base, exponent }
            if matches!(base.as_ref(), SymbolicExpr::Add(_))
                && matches!(exponent.as_ref(), SymbolicExpr::Exact(value) if value.is_negative()))
    })
}

/// Degree of a term counting powers of symbols and of sums such as `x - 1`.
fn total_degree(term: &SymbolicExpr) -> f64 {
    flat_factors(term)
        .into_iter()
        .map(|factor| {
            let (base, exponent) = match factor {
                SymbolicExpr::Pow { base, exponent } => (base.as_ref(), Some(exponent.as_ref())),
                other => (other, None),
            };
            if !matches!(base, SymbolicExpr::Symbol(_) | SymbolicExpr::Add(_))
                || base.symbols().is_empty()
            {
                return 0.0;
            }
            match exponent {
                None => 1.0,
                Some(SymbolicExpr::Exact(value)) => value.to_f64().unwrap_or(0.0),
                Some(_) => 0.0,
            }
        })
        .sum()
}

/// Factors of a product with nested products opened up.
fn flat_factors(expr: &SymbolicExpr) -> Vec<&SymbolicExpr> {
    match expr {
        SymbolicExpr::Mul(factors) => factors.iter().flat_map(flat_factors).collect(),
        other => vec![other],
    }
}

/// Whether a factor is a name given by `decomp`, or its reciprocal.
fn is_named_number(factor: &SymbolicExpr) -> bool {
    match factor {
        SymbolicExpr::Symbol(symbol) => {
            let mut chars = symbol.as_str().chars();
            chars.next() == Some('_') && chars.next_back().is_some_and(|c| c.is_ascii_digit())
        }
        SymbolicExpr::Pow { base, exponent } => {
            matches!(exponent.as_ref(), SymbolicExpr::Exact(_)) && is_named_number(base)
        }
        _ => false,
    }
}

/// Exponent of every symbol in a monomial; empty for anything else.
fn monomial_powers(term: &SymbolicExpr) -> BTreeMap<String, i128> {
    let factors = flat_factors(term);
    let mut powers = BTreeMap::new();
    for factor in factors {
        match factor {
            // `_C1*x^2` is ordered like `3*x^2`.
            _ if is_named_number(factor) => {}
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
            // Numbers, and roots of numbers such as `sqrt(2)`.
            _ if factor.symbols().is_empty() => {}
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

/// Sort key of a term in descending order. Among terms that are no monomials
/// the positive ones lead: `x*exp(x) - exp(x)`.
#[derive(PartialEq, Eq)]
struct DescendingKey {
    group: u8,
    powers: BTreeMap<String, i128>,
    negative: bool,
}

impl Ord for DescendingKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.group
            .cmp(&other.group)
            .then_with(|| compare_powers(&self.powers, &other.powers))
            .then_with(|| self.negative.cmp(&other.negative))
    }
}

impl PartialOrd for DescendingKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn sum_fragment(terms: &[SymbolicExpr], order: TermOrder) -> Fragment {
    let mut ordered: Vec<&SymbolicExpr> = terms.iter().collect();
    match order {
        TermOrder::Series | TermOrder::ContinuedFraction => ordered.sort_by(|a, b| {
            let tail = |term| order == TermOrder::ContinuedFraction && has_reciprocal(term);
            tail(a)
                .cmp(&tail(b))
                .then_with(|| total_degree(a).total_cmp(&total_degree(b)))
                .then_with(|| is_number(b).cmp(&is_number(a)))
        }),
        // Plain numbers: `1 - sqrt(2)`, `-1/2 + sqrt(3)*i/2`.
        TermOrder::Descending if terms.iter().all(|term| term.symbols().is_empty()) => {
            ordered.sort_by_cached_key(|term| {
                (
                    is_imaginary(term),
                    fragment(term, order).negative,
                    !is_number(term),
                )
            });
        }
        TermOrder::Descending => {
            let generated = terms.iter().flat_map(flat_factors).any(|factor| {
                matches!(factor, SymbolicExpr::Symbol(symbol) if symbol.as_str().starts_with('_'))
            });
            ordered.sort_by_cached_key(|term| {
                let powers = monomial_powers(term);
                DescendingKey {
                    group: term_group(term, &powers, generated),
                    powers,
                    negative: fragment(term, order).negative,
                }
            });
        }
    }
    let mut text = String::new();
    for (index, term) in ordered.into_iter().enumerate() {
        let part = fragment(term, order);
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
        SymbolicExpr::Constant(Constant::ImaginaryUnit) => 7,
        SymbolicExpr::Constant(_) => 1,
        SymbolicExpr::Add(_) => 2,
        SymbolicExpr::Pow { base, .. } => factor_group(base),
        SymbolicExpr::Symbol(_) => 3,
        SymbolicExpr::Mul(_) => 4,
        SymbolicExpr::Call { function, .. } if function.name() == "exp" => 6,
        SymbolicExpr::Call { .. } => 5,
        SymbolicExpr::Quantity { .. } => 8,
    }
}

/// Whether a factor is a root of a whole number, such as `sqrt(2)`.
fn is_root(factor: &SymbolicExpr) -> bool {
    matches!(factor, SymbolicExpr::Call { function, args }
        if function.name() == "sqrt"
            && matches!(args.as_slice(), [SymbolicExpr::Exact(value)] if value.is_integer()))
}

/// Name of a symbol or of the symbol raised to a power, empty otherwise.
fn symbol_name(factor: &SymbolicExpr) -> &str {
    match factor {
        SymbolicExpr::Symbol(symbol) => symbol.as_str(),
        SymbolicExpr::Pow { base, .. } => symbol_name(base),
        _ => "",
    }
}

fn product_fragment(factors: &[SymbolicExpr], order: TermOrder) -> Fragment {
    let mut ordered: Vec<&SymbolicExpr> = factors.iter().flat_map(flat_factors).collect();
    let numeric = ordered.iter().all(|factor| factor.symbols().is_empty());
    ordered.sort_by_key(|factor| {
        let group = match factor {
            // `i*sin(x)`, but `sqrt(3)*i/2`.
            SymbolicExpr::Constant(Constant::ImaginaryUnit) if !numeric => 1,
            // `sqrt(2)*y` like `2*y`.
            other if !numeric && is_root(other) => 1,
            other => factor_group(other),
        };
        (group, symbol_name(factor))
    });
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
                            below.push(power_fragment(base, &SymbolicExpr::Exact(positive), order));
                        }
                        Err(_) => above.push(power_fragment(base, exponent, order)),
                    }
                }
                _ => above.push(power_fragment(base, exponent, order)),
            },
            other => {
                let mut part = fragment(other, nested_order(other, order));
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
    fn products_and_complex_numbers_read_naturally() {
        assert_eq!(shown("2*y*x^3"), "2*x^3*y");
        assert_eq!(shown("exp(i*pi/4)*sqrt(2)"), "sqrt(2)*exp(pi*i/4)");
        assert_eq!(shown("2*i/5 - 1/5"), "-1/5 + 2*i/5");
        assert_eq!(shown("sin(x)*i"), "i*sin(x)");
        assert_eq!(shown("-sqrt(2) + 1"), "1 - sqrt(2)");
        assert_eq!(shown("x*exp(x) - exp(x)"), "x*exp(x) - exp(x)");
    }

    #[test]
    fn series_and_continued_fractions_ascend() {
        let ordered =
            |source, order| render_worksheet_ordered(&parse_symbolic(source).unwrap(), order);
        let ascending = |source| ordered(source, TermOrder::Series);
        assert_eq!(ascending("1 + x + x^2/2"), "1 + x + x^2/2");
        assert_eq!(ascending("x^3 + x/6 + 1/x"), "1/x + x/6 + x^3");
        assert_eq!(ascending("(x-1)^2/2 + 1"), "1 + (x - 1)^2/2");
        assert_eq!(ascending("x + 1/(x+1)"), "1/(x + 1) + x");
        for source in ["1 + 1/(2 + 1/(x + 3))", "x + 1/(x + 1)", "1 + x/(1 - x/2)"] {
            assert_eq!(ordered(source, TermOrder::ContinuedFraction), source);
        }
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
