//! The keyword `decomp`: names for the long numbers and the repeated parts of
//! a result, so that its structure can be read.

use std::collections::BTreeMap;

use mathcrab_core::{Expr, is_valid_identifier};
use mathcrab_symbolic::{ExactRational, Symbol, SymbolicExpr};

use super::display::render_worksheet;
use super::steps::Step;
use super::{Item, Shape, SymbolicValue, text};

/// Digits from which a number gets a name, unless the keyword says otherwise.
const DEFAULT_DIGITS: usize = 3;

/// One kind of part that gets names.
struct Naming {
    prefix: String,
    /// Shortest number to replace.
    digits: usize,
    parts: Vec<(Symbol, SymbolicExpr)>,
}

impl Naming {
    fn new(letter: &str, step: &Step<'_>, modifier: &str) -> Result<Self, String> {
        let given = step.modifier(modifier);
        let letter = match step.setting(modifier) {
            _ if given.is_none_or(|given| given.setting.is_none()) => letter,
            Ok(Some(Expr::Ident(name))) if is_valid_identifier(name) => name,
            _ => return Err(format!("{modifier} needs a name: {modifier} = a")),
        };
        let digits = match given.and_then(|given| given.count) {
            None => DEFAULT_DIGITS,
            Some(count) if count.fract() == 0.0 && (1.0..=100.0).contains(&count) => count as usize,
            Some(_) => return Err(format!("{modifier} needs a number of digits from 1 to 100")),
        };
        Ok(Self {
            prefix: format!("_{letter}"),
            digits,
            parts: Vec::new(),
        })
    }

    /// Symbol for `part`, the same one for equal parts. The name is final
    /// after [`Self::number_by_position`].
    fn name(&mut self, part: SymbolicExpr) -> SymbolicExpr {
        let known = self.parts.iter().find(|(_, known)| *known == part);
        let symbol = match known {
            Some((symbol, _)) => symbol.clone(),
            None => {
                let symbol = Symbol::new(format!("__mc_{}_{}", self.prefix, self.parts.len()));
                self.parts.push((symbol.clone(), part));
                symbol
            }
        };
        SymbolicExpr::Symbol(symbol)
    }
}

/// Which parts of the result are shown.
#[derive(PartialEq)]
enum Shown {
    Everything,
    Definitions,
    Expression,
}

pub(super) fn decompose(current: SymbolicValue, step: &Step<'_>) -> Result<SymbolicValue, String> {
    let deep = match step.arguments.as_slice() {
        [] => false,
        [Expr::Ident(name)] if name == "max" => true,
        _ => {
            return Err(
                "decomp accepts the modifiers coeff, power, func, parts, expr and max".into(),
            );
        }
    };
    let shown = match (step.has("parts"), step.has("expr")) {
        (true, true) => return Err("decomp accepts only one of parts and expr".into()),
        (true, false) => Shown::Definitions,
        (false, true) => Shown::Expression,
        (false, false) => Shown::Everything,
    };
    let only = ["coeff", "power", "func"]
        .into_iter()
        .any(|name| step.has(name));
    let wanted = |name: &str| !only || step.has(name);
    let mut numbers = Naming::new("C", step, "coeff")?;
    let mut powers = Naming::new("P", step, "power")?;
    let mut functions = Naming::new("F", step, "func")?;

    let mut values: Vec<Item> = match current.0 {
        Shape::Single(item) => vec![item],
        Shape::List(items) => items,
        Shape::Table(rows) => rows.into_iter().flatten().collect(),
    };
    let mut each = |f: &mut dyn FnMut(&SymbolicExpr) -> SymbolicExpr| {
        for item in &mut values {
            item.lhs = f(&item.lhs);
            item.rhs = item.rhs.as_ref().map(&mut *f);
        }
    };
    if wanted("func") {
        let mut counts = BTreeMap::new();
        each(&mut |expr| {
            count_parts(expr, &mut counts);
            expr.clone()
        });
        counts.retain(|_, count| *count > 1);
        each(&mut |expr| name_repeated(expr, &counts, &mut functions));
    }
    if wanted("coeff") || wanted("power") {
        let mut coefficients = wanted("coeff").then_some(&mut numbers);
        let mut exponents = wanted("power").then_some(&mut powers);
        each(&mut |expr| name_numbers(expr, &mut coefficients, &mut exponents));
    }

    let mut definitions = Vec::new();
    for mut naming in [numbers, powers, functions] {
        let renamed = number_by_position(&mut naming, &mut values)?;
        for (index, (symbol, value)) in renamed.iter().enumerate() {
            // Smaller parts come first, so a definition can use them.
            let value = if deep {
                renamed[..index]
                    .iter()
                    .rev()
                    .fold(value.clone(), |value, (name, part)| {
                        replace(&value, part, &SymbolicExpr::Symbol(name.clone()))
                    })
            } else {
                value.clone()
            };
            definitions.push(Item {
                rhs: Some(value.normalized()?),
                ..Item::from(SymbolicExpr::Symbol(symbol.clone()))
            });
        }
    }
    let values = values
        .into_iter()
        .map(|item| item.try_map(|expr| expr.normalized()))
        .collect::<Result<Vec<_>, _>>()?;
    let items = match shown {
        Shown::Everything => {
            definitions.extend(values);
            definitions
        }
        Shown::Definitions if definitions.is_empty() => {
            return Err("decomp found nothing to replace".into());
        }
        Shown::Definitions => definitions,
        Shown::Expression => values,
    };
    Ok(SymbolicValue(match <[Item; 1]>::try_from(items) {
        Ok([item]) if shown != Shown::Definitions => Shape::Single(item),
        Ok(items) => Shape::List(items.into()),
        Err(items) => Shape::List(items),
    }))
}

/// Number the parts of one kind in reading order, small functions before the
/// ones that contain them.
fn number_by_position(
    naming: &mut Naming,
    values: &mut [Item],
) -> Result<Vec<(Symbol, SymbolicExpr)>, String> {
    let mut shown = String::new();
    for item in values.iter() {
        for expr in std::iter::once(&item.lhs).chain(item.rhs.as_ref()) {
            shown.push_str(&render_worksheet(&expr.clone().normalized()?));
            shown.push(' ');
        }
    }
    // The trailing character keeps `…_1` apart from `…_10`.
    let position = |symbol: &Symbol| {
        let name = symbol.as_str();
        shown
            .match_indices(name)
            .find(|(at, _)| {
                !shown[at + name.len()..].starts_with(|next: char| next.is_ascii_digit())
            })
            .map_or(usize::MAX, |(at, _)| at)
    };
    let mut parts = std::mem::take(&mut naming.parts);
    parts.retain(|(symbol, _)| position(symbol) != usize::MAX);
    parts.sort_by_cached_key(|(symbol, part)| {
        let size = if matches!(part, SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_)) {
            0
        } else {
            part.node_count()
        };
        (size, position(symbol))
    });
    let mut renamed = Vec::with_capacity(parts.len());
    for (index, (symbol, part)) in parts.into_iter().enumerate() {
        let name = Symbol::new(format!("{}{}", naming.prefix, index + 1));
        let (from, to) = (
            SymbolicExpr::Symbol(symbol),
            SymbolicExpr::Symbol(name.clone()),
        );
        for item in values.iter_mut() {
            item.lhs = replace(&item.lhs, &from, &to);
            item.rhs = item.rhs.as_ref().map(|rhs| replace(rhs, &from, &to));
        }
        renamed.push((name, part));
    }
    Ok(renamed)
}

trait Normalized {
    fn normalized(self) -> Result<SymbolicExpr, String>;
}

impl Normalized for SymbolicExpr {
    fn normalized(self) -> Result<SymbolicExpr, String> {
        mathcrab_symbolic::normalize(&self).map_err(text)
    }
}

/// Copy of `expr` with every child passed through `f`.
fn map_children(
    expr: &SymbolicExpr,
    f: &mut dyn FnMut(&SymbolicExpr) -> SymbolicExpr,
) -> SymbolicExpr {
    match expr {
        SymbolicExpr::Add(terms) => SymbolicExpr::Add(terms.iter().map(f).collect()),
        SymbolicExpr::Mul(factors) => SymbolicExpr::Mul(factors.iter().map(f).collect()),
        SymbolicExpr::Pow { base, exponent } => SymbolicExpr::Pow {
            base: Box::new(f(base)),
            exponent: Box::new(f(exponent)),
        },
        SymbolicExpr::Call { function, args } => SymbolicExpr::Call {
            function: function.clone(),
            args: args.iter().map(f).collect(),
        },
        SymbolicExpr::Quantity {
            magnitude,
            dimension,
        } => SymbolicExpr::Quantity {
            magnitude: Box::new(f(magnitude)),
            dimension: *dimension,
        },
        SymbolicExpr::Exact(_)
        | SymbolicExpr::Approx(_)
        | SymbolicExpr::Symbol(_)
        | SymbolicExpr::Constant(_) => expr.clone(),
    }
}

fn replace(expr: &SymbolicExpr, from: &SymbolicExpr, to: &SymbolicExpr) -> SymbolicExpr {
    if expr == from {
        return to.clone();
    }
    map_children(expr, &mut |child| replace(child, from, to))
}

/// Whether a name for `expr` makes the result shorter: a function, a root, a
/// power or a sum, but no reciprocal and no single number.
fn is_part(expr: &SymbolicExpr) -> bool {
    match expr {
        SymbolicExpr::Add(_) | SymbolicExpr::Call { .. } => true,
        SymbolicExpr::Pow { base, exponent } => match exponent.as_ref() {
            // `x^2` reads better than a name for it.
            SymbolicExpr::Exact(power) if power.is_integer() => {
                !power.is_negative() && !matches!(base.as_ref(), SymbolicExpr::Symbol(_))
            }
            _ => true,
        },
        _ => false,
    }
}

fn count_parts(expr: &SymbolicExpr, counts: &mut BTreeMap<SymbolicExpr, usize>) {
    if is_part(expr) {
        let count = counts.entry(expr.clone()).or_default();
        *count += 1;
        if *count > 1 {
            // What is inside goes with the name of the whole.
            return;
        }
    }
    map_children(expr, &mut |child| {
        count_parts(child, counts);
        child.clone()
    });
}

fn name_repeated(
    expr: &SymbolicExpr,
    counts: &BTreeMap<SymbolicExpr, usize>,
    naming: &mut Naming,
) -> SymbolicExpr {
    if counts.contains_key(expr) {
        return naming.name(expr.clone());
    }
    map_children(expr, &mut |child| name_repeated(child, counts, naming))
}

fn integer_digits(value: i128) -> usize {
    value.unsigned_abs().to_string().len()
}

fn name_numbers(
    expr: &SymbolicExpr,
    numbers: &mut Option<&mut Naming>,
    powers: &mut Option<&mut Naming>,
) -> SymbolicExpr {
    match expr {
        SymbolicExpr::Exact(value) => match numbers {
            Some(naming) => name_rational(*value, naming).unwrap_or_else(|| expr.clone()),
            None => expr.clone(),
        },
        SymbolicExpr::Approx(value) => match numbers {
            Some(naming) if significant_digits(value.value()) >= naming.digits => {
                naming.name(expr.clone())
            }
            _ => expr.clone(),
        },
        SymbolicExpr::Pow { base, exponent } => {
            let base = name_numbers(base, numbers, powers);
            let exponent = match (exponent.as_ref(), powers.as_mut()) {
                (SymbolicExpr::Exact(power), Some(naming))
                    if power.is_integer()
                        && !power.is_negative()
                        && integer_digits(power.numerator_i128()) >= naming.digits =>
                {
                    naming.name((**exponent).clone())
                }
                // A number in the exponent is not a coefficient.
                (SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_), _) => (**exponent).clone(),
                (other, _) => name_numbers(other, numbers, powers),
            };
            SymbolicExpr::Pow {
                base: Box::new(base),
                exponent: Box::new(exponent),
            }
        }
        _ => map_children(expr, &mut |child| name_numbers(child, numbers, powers)),
    }
}

/// Numerator and denominator are named on their own: `_C1*x/40320`.
fn name_rational(value: ExactRational, naming: &mut Naming) -> Option<SymbolicExpr> {
    let mut part = |number: i128| {
        let exact = SymbolicExpr::Exact(ExactRational::integer(number).ok()?);
        Some(if integer_digits(number) >= naming.digits {
            naming.name(exact)
        } else {
            exact
        })
    };
    let numerator = part(value.numerator_i128())?;
    if value.is_integer() {
        return Some(numerator);
    }
    let denominator = part(value.denominator_i128())?;
    let minus_one = SymbolicExpr::Exact(ExactRational::integer(-1).ok()?);
    Some(SymbolicExpr::Mul(vec![
        numerator,
        SymbolicExpr::Pow {
            base: Box::new(denominator),
            exponent: Box::new(minus_one),
        },
    ]))
}

/// Digits of the shortest text of `value`, without leading and trailing zeros.
fn significant_digits(value: f64) -> usize {
    let text = format!("{:e}", value.abs());
    let mantissa = text.split('e').next().unwrap_or_default();
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    digits.trim_matches('0').len()
}
