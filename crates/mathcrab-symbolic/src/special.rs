//! Special functions: what the engine knows about `Si`, `Jn`, `LambertW` and
//! the other functions without a [`BuiltinFunction`](crate::expr::BuiltinFunction).
//!
//! They are named calls. This table gives their derivatives and exact values;
//! numbers come from `mathcrab-core`, so a symbolic result and the numeric
//! function of the same name always agree.

use mathcrab_core::{Number, special_function_value};

use crate::error::{CancelFlag, SymbolicBudget, SymbolicError};
use crate::exact::{ExactRational, gcd_u128};
use crate::expr::{Constant, Symbol, SymbolicExpr, SymbolicFunction};
use crate::poly::RationalFunction;
use crate::sampling::Complex;
use crate::util;

/// A function, with the derivative by each argument. `$a`, `$b`, `$c` and `$d`
/// stand for the arguments; an empty formula has no closed form.
struct Special {
    name: &'static str,
    derivatives: &'static [&'static str],
    parity: Option<Parity>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Parity {
    Odd,
    Even,
}

const fn plain(name: &'static str, derivatives: &'static [&'static str]) -> Special {
    Special {
        name,
        derivatives,
        parity: None,
    }
}

const fn odd(name: &'static str, derivatives: &'static [&'static str]) -> Special {
    Special {
        name,
        derivatives,
        parity: Some(Parity::Odd),
    }
}

const fn even(name: &'static str, derivatives: &'static [&'static str]) -> Special {
    Special {
        name,
        derivatives,
        parity: Some(Parity::Even),
    }
}

const FUNCTIONS: &[Special] = &[
    odd("erf", &["2/sqrt(pi)*exp(-$a^2)"]),
    plain("erfc", &["-2/sqrt(pi)*exp(-$a^2)"]),
    plain("Γ", &["Γ($a)*Psi($a)"]),
    plain("factorial", &["factorial($a)*Psi($a + 1)"]),
    plain("lnΓ", &["Psi($a)"]),
    plain("Psi", &["Psi(1, $a)"]),
    plain("Psi", &["", "Psi($a + 1, $b)"]),
    plain(
        "beta",
        &[
            "beta($a, $b)*(Psi($a) - Psi($a + $b))",
            "beta($a, $b)*(Psi($b) - Psi($a + $b))",
        ],
    ),
    plain("fact2", &[""]),
    plain("IsPrime", &[""]),
    plain("Zeta", &[""]),
    plain("Ei", &["exp($a)/$a"]),
    plain("Ei", &["", "-Ei($a - 1, $b)"]),
    plain("li", &["1/ln($a)"]),
    plain("Li", &["1/ln($a)"]),
    odd("Si", &["sin($a)/$a"]),
    plain("Ci", &["cos($a)/$a"]),
    odd("Shi", &["sinh($a)/$a"]),
    plain("Chi", &["cosh($a)/$a"]),
    odd("FresnelC", &["cos(pi*$a^2/2)"]),
    odd("FresnelS", &["sin(pi*$a^2/2)"]),
    plain("dilog", &["ln($a)/(1 - $a)"]),
    plain("polylog", &["", "polylog($a - 1, $b)/$b"]),
    plain("LambertW", &["LambertW($a)/($a*(1 + LambertW($a)))"]),
    plain(
        "LambertW",
        &["", "LambertW($a, $b)/($b*(1 + LambertW($a, $b)))"],
    ),
    plain(
        "ellipticK",
        &["(ellipticE($a) - (1 - $a)*ellipticK($a))/(2*$a*(1 - $a))"],
    ),
    plain("ellipticE", &["(ellipticE($a) - ellipticK($a))/(2*$a)"]),
    plain(
        "ellipticE",
        &[
            "sqrt(1 - $b*$a^2)/sqrt(1 - $a^2)",
            "(ellipticE($a, $b) - ellipticF($a, $b))/(2*$b)",
        ],
    ),
    plain(
        "ellipticF",
        &[
            "1/(sqrt(1 - $a^2)*sqrt(1 - $b*$a^2))",
            "ellipticE($a, $b)/(2*$b*(1 - $b)) - ellipticF($a, $b)/(2*$b) \
             - $a*sqrt(1 - $a^2)/(2*(1 - $b)*sqrt(1 - $b*$a^2))",
        ],
    ),
    plain(
        "ellipticPi",
        &[
            "(ellipticE($b) + ($b - $a)*ellipticK($b)/$a \
             + ($a^2 - $b)*ellipticPi($a, $b)/$a)/(2*($b - $a)*($a - 1))",
            "(ellipticE($b)/($b - 1) + ellipticPi($a, $b))/(2*($a - $b))",
        ],
    ),
    plain(
        "ellipticPi",
        &["1/((1 - $b*$a^2)*sqrt(1 - $a^2)*sqrt(1 - $c*$a^2))", "", ""],
    ),
    even("J0", &["-J1($a)"]),
    odd("J1", &["J0($a) - J1($a)/$a"]),
    plain("Y0", &["-Y1($a)"]),
    plain("Y1", &["Y0($a) - Y1($a)/$a"]),
    even("I0", &["I1($a)"]),
    odd("I1", &["I0($a) - I1($a)/$a"]),
    plain("K0", &["-K1($a)"]),
    plain("K1", &["-K0($a) - K1($a)/$a"]),
    plain("Jn", &["", "$a/$b*Jn($a, $b) - Jn($a + 1, $b)"]),
    plain("Yn", &["", "$a/$b*Yn($a, $b) - Yn($a + 1, $b)"]),
    plain("In", &["", "$a/$b*In($a, $b) + In($a + 1, $b)"]),
    plain("Kn", &["", "$a/$b*Kn($a, $b) - Kn($a + 1, $b)"]),
    plain("H1", &["", "$a/$b*H1($a, $b) - H1($a + 1, $b)"]),
    plain("H2", &["", "$a/$b*H2($a, $b) - H2($a + 1, $b)"]),
    plain("js", &["", "$a/$b*js($a, $b) - js($a + 1, $b)"]),
    plain("ys", &["", "$a/$b*ys($a, $b) - ys($a + 1, $b)"]),
    plain("Ai", &["DAi($a)"]),
    plain("DAi", &["$a*Ai($a)"]),
    plain("Bi", &["DBi($a)"]),
    plain("DBi", &["$a*Bi($a)"]),
    plain(
        "fhyper",
        &["", "", "", "$a*$b/$c*fhyper($a + 1, $b + 1, $c + 1, $d)"],
    ),
    plain("mhyper", &["", "", "$a/$b*mhyper($a + 1, $b + 1, $c)"]),
];

/// Values at single points, as `(name, arguments, value)`. `$a` and `$b` stand
/// for any argument; the first match counts.
const VALUES: &[(&str, &[&str], &str)] = &[
    ("erf", &["0"], "0"),
    ("erf", &["infinity"], "1"),
    ("erfc", &["0"], "1"),
    ("erfc", &["infinity"], "0"),
    ("erfc", &["-infinity"], "2"),
    ("Γ", &["infinity"], "infinity"),
    ("factorial", &["infinity"], "infinity"),
    ("lnΓ", &["1"], "0"),
    ("lnΓ", &["2"], "0"),
    ("lnΓ", &["infinity"], "infinity"),
    ("Psi", &["infinity"], "infinity"),
    ("Psi", &["0", "$a"], "Psi($a)"),
    ("Zeta", &["0"], "-1/2"),
    ("Zeta", &["infinity"], "1"),
    ("Ei", &["0"], "-infinity"),
    ("Ei", &["infinity"], "infinity"),
    ("Ei", &["-infinity"], "0"),
    ("Ei", &["0", "$a"], "exp(-$a)/$a"),
    ("Ei", &["$a", "infinity"], "0"),
    ("li", &["0"], "0"),
    ("li", &["1"], "-infinity"),
    ("li", &["infinity"], "infinity"),
    ("Li", &["1"], "-infinity"),
    ("Li", &["2"], "0"),
    ("Li", &["infinity"], "infinity"),
    ("Si", &["0"], "0"),
    ("Si", &["infinity"], "pi/2"),
    ("Ci", &["0"], "-infinity"),
    ("Ci", &["infinity"], "0"),
    ("Shi", &["0"], "0"),
    ("Shi", &["infinity"], "infinity"),
    ("Chi", &["0"], "-infinity"),
    ("Chi", &["infinity"], "infinity"),
    ("FresnelC", &["0"], "0"),
    ("FresnelC", &["infinity"], "1/2"),
    ("FresnelS", &["0"], "0"),
    ("FresnelS", &["infinity"], "1/2"),
    ("dilog", &["0"], "pi^2/6"),
    ("dilog", &["1/2"], "pi^2/12 - ln(2)^2/2"),
    ("dilog", &["1"], "0"),
    ("dilog", &["2"], "-pi^2/12"),
    ("polylog", &["$a", "0"], "0"),
    ("polylog", &["1", "$a"], "-ln(1 - $a)"),
    ("polylog", &["0", "$a"], "$a/(1 - $a)"),
    ("polylog", &["-1", "$a"], "$a/(1 - $a)^2"),
    ("polylog", &["2", "1/2"], "pi^2/12 - ln(2)^2/2"),
    ("LambertW", &["0"], "0"),
    ("LambertW", &["e"], "1"),
    ("LambertW", &["-exp(-1)"], "-1"),
    ("LambertW", &["infinity"], "infinity"),
    ("ellipticK", &["0"], "pi/2"),
    ("ellipticK", &["1"], "infinity"),
    ("ellipticE", &["0"], "pi/2"),
    ("ellipticE", &["1"], "1"),
    ("ellipticE", &["0", "$a"], "0"),
    ("ellipticE", &["1", "$a"], "ellipticE($a)"),
    ("ellipticE", &["$a", "0"], "asin($a)"),
    ("ellipticE", &["$a", "1"], "$a"),
    ("ellipticF", &["0", "$a"], "0"),
    ("ellipticF", &["1", "$a"], "ellipticK($a)"),
    ("ellipticF", &["$a", "0"], "asin($a)"),
    ("ellipticPi", &["0", "$a"], "ellipticK($a)"),
    ("ellipticPi", &["0", "$a", "$b"], "0"),
    ("ellipticPi", &["$a", "0", "$b"], "ellipticF($a, $b)"),
    ("ellipticPi", &["1", "$a", "$b"], "ellipticPi($a, $b)"),
    ("J0", &["0"], "1"),
    ("J0", &["infinity"], "0"),
    ("J1", &["0"], "0"),
    ("J1", &["infinity"], "0"),
    ("Y0", &["0"], "-infinity"),
    ("Y0", &["infinity"], "0"),
    ("Y1", &["0"], "-infinity"),
    ("Y1", &["infinity"], "0"),
    ("I0", &["0"], "1"),
    ("I0", &["infinity"], "infinity"),
    ("I1", &["0"], "0"),
    ("I1", &["infinity"], "infinity"),
    ("K0", &["0"], "infinity"),
    ("K0", &["infinity"], "0"),
    ("K1", &["0"], "infinity"),
    ("K1", &["infinity"], "0"),
    ("Ai", &["0"], "3^(1/3)/(3*Γ(2/3))"),
    ("Ai", &["infinity"], "0"),
    ("Ai", &["-infinity"], "0"),
    ("DAi", &["0"], "-3^(2/3)/(3*Γ(1/3))"),
    ("DAi", &["infinity"], "0"),
    ("Bi", &["0"], "3^(5/6)/(3*Γ(2/3))"),
    ("Bi", &["infinity"], "infinity"),
    ("Bi", &["-infinity"], "0"),
    ("DBi", &["0"], "3^(1/6)/Γ(1/3)"),
    ("DBi", &["infinity"], "infinity"),
    ("fhyper", &["$a", "$b", "$c", "0"], "1"),
    ("mhyper", &["$a", "$b", "0"], "1"),
];

/// Bernoulli numbers `B2`, `B4` and so on, for the values of `Zeta`.
const BERNOULLI: [(i128, i128); 10] = [
    (1, 6),
    (-1, 30),
    (1, 42),
    (-1, 30),
    (5, 66),
    (-691, 2730),
    (7, 6),
    (-3617, 510),
    (43867, 798),
    (-174_611, 330),
];

/// Placeholders of the arguments in the formulas above.
pub(crate) const ARGUMENTS: [&str; 4] = ["a", "b", "c", "d"];

/// Limits and cancellation of one computation.
pub(crate) type Limits<'a> = (&'a SymbolicBudget, &'a dyn CancelFlag);

/// The spelling used in the tables.
fn table_name(name: &str) -> &str {
    match name {
        "gamma" => "Γ",
        "lngamma" => "lnΓ",
        "fact" => "factorial",
        other => other,
    }
}

fn find(name: &str, arity: usize) -> Option<&'static Special> {
    let name = table_name(name);
    FUNCTIONS
        .iter()
        .find(|special| special.name == name && special.derivatives.len() == arity)
}

/// Whether the engine can calculate with the function `name`. A call of any
/// other function stays as it is.
pub fn is_known_function(name: &str) -> bool {
    let name = table_name(name);
    matches!(name, "numer" | "denom" | "conj")
        || crate::expr::BuiltinFunction::from_name(name).is_some()
        || FUNCTIONS.iter().any(|special| special.name == name)
}

/// `(name, arguments)` when `expr` calls a function that is not builtin.
pub(crate) fn named_call(expr: &SymbolicExpr) -> Option<(&str, &[SymbolicExpr])> {
    match expr {
        SymbolicExpr::Call {
            function: SymbolicFunction::Named(name),
            args,
        } => Some((name.as_str(), args)),
        _ => None,
    }
}

/// Whether some part of `expr` calls a function that is not builtin.
pub(crate) fn mentions_named_call(expr: &SymbolicExpr) -> bool {
    match expr {
        SymbolicExpr::Call { function, args } => {
            matches!(function, SymbolicFunction::Named(_)) || args.iter().any(mentions_named_call)
        }
        SymbolicExpr::Add(children) | SymbolicExpr::Mul(children) => {
            children.iter().any(mentions_named_call)
        }
        SymbolicExpr::Pow { base, exponent } => {
            mentions_named_call(base) || mentions_named_call(exponent)
        }
        SymbolicExpr::Quantity { magnitude, .. } => mentions_named_call(magnitude),
        _ => false,
    }
}

/// `source` with `$a`, `$b` and so on replaced by `args`.
fn fill(
    source: &str,
    args: &[SymbolicExpr],
    (budget, cancel): Limits<'_>,
) -> Result<SymbolicExpr, SymbolicError> {
    let bindings: Vec<_> = ARGUMENTS.into_iter().zip(args).collect();
    util::formula(source, &bindings, budget, cancel)
}

/// Partial derivative of `name(args)` by the argument at `index`, or `None`
/// when it has no closed form or the function is unknown.
pub(crate) fn partial_derivative(
    name: &str,
    args: &[SymbolicExpr],
    index: usize,
    limits: Limits<'_>,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    match find(name, args.len()).map(|special| special.derivatives[index]) {
        None | Some("") => Ok(None),
        Some(source) => fill(source, args, limits).map(Some),
    }
}

/// Exact value of `name(args)`, where there is a simpler one. The arguments
/// are canonical.
pub(crate) fn exact_value(
    name: &str,
    args: &[SymbolicExpr],
    limits: Limits<'_>,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    let Some(special) = find(name, args.len()) else {
        return Ok(None);
    };
    for (_, patterns, value) in VALUES
        .iter()
        .filter(|(name, patterns, _)| *name == special.name && patterns.len() == args.len())
    {
        let mut bound = Vec::new();
        let mut fits = true;
        for (pattern, arg) in patterns.iter().zip(args) {
            if pattern.starts_with('$') {
                bound.push(arg.clone());
            } else if !is_point(arg, pattern, limits)? {
                fits = false;
                break;
            }
        }
        if fits {
            return match fill(value, &bound, limits) {
                // `polylog(1, 1)` has a pole there.
                Err(SymbolicError::Domain(_)) => Ok(None),
                value => value.map(Some),
            };
        }
    }
    if let (Some(parity), [arg]) = (special.parity, args)
        && let Some(positive) = crate::rewrite::split_negative_argument(arg, limits.0)?
    {
        let source = match parity {
            Parity::Odd => format!("-{name}($a)"),
            Parity::Even => format!("{name}($a)"),
        };
        return fill(&source, &[positive], limits).map(Some);
    }
    let numbers: Option<Vec<ExactRational>> = args
        .iter()
        .map(|arg| match arg {
            SymbolicExpr::Exact(value) => Some(*value),
            _ => None,
        })
        .collect();
    let Some(numbers) = numbers else {
        return Ok(None);
    };
    match number_value(special.name, &numbers, limits) {
        // Larger than exact numbers go: keep the call.
        Err(SymbolicError::Overflow { .. } | SymbolicError::LimitExceeded { .. }) => Ok(None),
        value => value,
    }
}

/// Whether `arg` is the point `pattern` of [`VALUES`].
fn is_point(
    arg: &SymbolicExpr,
    pattern: &str,
    (budget, cancel): Limits<'_>,
) -> Result<bool, SymbolicError> {
    let whole = |expected: i128| matches!(arg, SymbolicExpr::Exact(value) if value.as_integer() == Some(expected));
    Ok(match pattern {
        "infinity" => util::infinity_symbol(arg) == Some(1),
        "-infinity" => util::infinity_symbol(arg) == Some(-1),
        "e" => {
            *arg == SymbolicExpr::Constant(Constant::E)
                || *arg == util::formula("exp(1)", &[], budget, cancel)?
        }
        "1/2" => matches!(arg, SymbolicExpr::Exact(value) if *value == ExactRational::new(1, 2)?),
        "-exp(-1)" => {
            *arg == util::formula(pattern, &[], budget, cancel)?
                || *arg == util::formula("-1/e", &[], budget, cancel)?
        }
        number => number.parse().is_ok_and(whole),
    })
}

/// Values for families of exact numbers.
fn number_value(
    name: &str,
    args: &[ExactRational],
    limits: Limits<'_>,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    let (budget, cancel) = limits;
    let whole = |value: ExactRational| value.as_integer().filter(|value| value.abs() <= 1000);
    let numbers = |source: &str, values: &[(&str, i128)]| {
        let values: Vec<_> = values
            .iter()
            .map(|(name, value)| Ok((*name, util::integer(*value, budget)?)))
            .collect::<Result<_, SymbolicError>>()?;
        let values: Vec<_> = values.iter().map(|(name, value)| (*name, value)).collect();
        util::formula(source, &values, budget, cancel)
    };
    Ok(match (name, args) {
        ("Γ", [x]) => gamma(*x, limits)?,
        ("factorial", [x]) => gamma(x.add(ExactRational::one(), budget)?, limits)?,
        ("beta", [a, b]) => {
            let sum = a.add(*b, budget)?;
            let (Some(first), Some(second)) = (gamma(*a, limits)?, gamma(*b, limits)?) else {
                return Ok(None);
            };
            let Some(sum) = gamma(sum, limits)? else {
                return Ok(None);
            };
            let bindings = [("a", &first), ("b", &second), ("c", &sum)];
            Some(util::formula("$a*$b/$c", &bindings, budget, cancel)?)
        }
        ("fact2", [n]) => match whole(*n) {
            Some(n) if n >= -1 => Some(product((1..=n).rev().step_by(2), budget)?),
            _ => None,
        },
        ("IsPrime", [n]) if n.is_integer() => {
            let Ok(number) = Number::real(n.to_f64()?) else {
                return Ok(None);
            };
            special_function_value("IsPrime", &[number])
                .map(|answer| util::integer(i128::from(answer.re() != 0.0), budget))
                .transpose()?
        }
        ("Zeta", [n]) => match whole(*n) {
            Some(n) if n < 0 && n % 2 == 0 => Some(util::zero()),
            Some(n) if n != 0 && (n % 2 == 0 || n < 0) => {
                // ζ(2k) = |B2k|·(2π)^2k / (2·(2k)!), ζ(1 − 2k) = −B2k / 2k
                let k = if n > 0 { n / 2 } else { (1 - n) / 2 };
                let index = usize::try_from(k - 1).unwrap_or(usize::MAX);
                let Some((p, q)) = BERNOULLI.get(index).copied() else {
                    return Ok(None);
                };
                Some(if n < 0 {
                    util::rational(-p, q * 2 * k, budget)?
                } else {
                    let factorial = product(1..=n, budget)?;
                    let ratio = util::rational(p.abs(), 2 * q, budget)?;
                    let power = util::integer(n, budget)?;
                    let bindings = [("r", &ratio), ("f", &factorial), ("n", &power)];
                    util::formula("$r*2^$n/$f*pi^$n", &bindings, budget, cancel)?
                })
            }
            _ => None,
        },
        ("Psi", [k, x]) if *x == ExactRational::one() => match whole(*k) {
            Some(k) if (1..=20).contains(&k) => {
                let factorial = product(1..=k, budget)?;
                let sign = util::integer(if k % 2 == 0 { -1 } else { 1 }, budget)?;
                let order = util::integer(k + 1, budget)?;
                let bindings = [("s", &sign), ("f", &factorial), ("n", &order)];
                Some(util::formula("$s*$f*Zeta($n)", &bindings, budget, cancel)?)
            }
            _ => None,
        },
        ("polylog", [n, x]) => match (whole(*n), x.as_integer()) {
            (Some(n), Some(1)) if n >= 2 => Some(numbers("Zeta($n)", &[("n", n)])?),
            (Some(n), Some(-1)) if n >= 2 => {
                Some(numbers("(2^(1 - $n) - 1)*Zeta($n)", &[("n", n)])?)
            }
            _ => None,
        },
        ("Jn" | "In" | "js", [n, x]) if x.is_zero() => match whole(*n) {
            Some(0) => Some(util::one()),
            Some(n) if n > 0 || name != "js" => Some(util::zero()),
            _ => None,
        },
        _ => None,
    })
}

fn product(
    factors: impl Iterator<Item = i128>,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, SymbolicError> {
    let mut result = ExactRational::one();
    for factor in factors {
        result = result.mul(ExactRational::integer_with_budget(factor, budget)?, budget)?;
    }
    Ok(SymbolicExpr::Exact(result))
}

/// `Γ(x)` of an integer or half an odd integer.
fn gamma(
    x: ExactRational,
    (budget, cancel): Limits<'_>,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    if let Some(n) = x.as_integer() {
        return if (1..=1000).contains(&n) {
            product(1..n, budget).map(Some)
        } else {
            Ok(None)
        };
    }
    if x.denominator_i128() != 2 || x.numerator_i128().abs() > 1000 {
        return Ok(None);
    }
    // Γ(x) = (x − 1)·Γ(x − 1), from or towards Γ(1/2) = √π.
    let half = ExactRational::new(1, 2)?;
    let (mut above, mut below) = (ExactRational::one(), ExactRational::one());
    let mut at = x;
    while at != half {
        if at.is_positive() {
            at = at.sub(ExactRational::one(), budget)?;
            above = above.mul(at, budget)?;
        } else {
            below = below.mul(at, budget)?;
            at = at.add(ExactRational::one(), budget)?;
        }
    }
    let factor = SymbolicExpr::Exact(above.div(below, budget)?);
    util::formula("$f*sqrt(pi)", &[("f", &factor)], budget, cancel).map(Some)
}

/// `numer(x)` or `denom(x)` of a fraction.
pub(crate) fn fraction_part(
    name: &str,
    arg: &SymbolicExpr,
    (budget, cancel): Limits<'_>,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    let wants_numerator = name == "numer";
    if let Some(fraction) = RationalFunction::from_expr(arg, budget, cancel)? {
        let (reduced, _) = fraction.reduce(budget, cancel)?;
        // The numbers in both parts become whole, without a common factor.
        let (mut above, mut below) = (0_u128, 1_u128);
        for (_, number) in reduced.numerator.terms().chain(reduced.denominator.terms()) {
            let bottom = number.denominator_i128().unsigned_abs();
            above = gcd_u128(above, number.numerator_i128().unsigned_abs());
            below = below / gcd_u128(below, bottom) * bottom;
        }
        let whole = |value: u128| {
            i128::try_from(value).map_err(|_| SymbolicError::Overflow { what: "fraction" })
        };
        let scale = ExactRational::new_with_budget(whole(below)?, whole(above.max(1))?, budget)?;
        let part = if wants_numerator {
            &reduced.numerator
        } else {
            &reduced.denominator
        };
        return part
            .scale(scale, budget, cancel)?
            .to_expr(budget, cancel)
            .map(Some);
    }
    if matches!(arg, SymbolicExpr::Add(_)) {
        return Ok(None);
    }
    // A product with functions: sort its factors by the sign of the power.
    let (mut above, mut below) = (Vec::new(), Vec::new());
    for factor in util::flat_factors(arg) {
        match factor {
            SymbolicExpr::Exact(value) => {
                above.push(util::integer(value.numerator_i128(), budget)?);
                below.push(util::integer(value.denominator_i128(), budget)?);
            }
            SymbolicExpr::Pow { exponent, .. }
                if crate::rewrite::split_negative_argument(exponent, budget)?.is_some() =>
            {
                below.push(util::formula("1/$x", &[("x", factor)], budget, cancel)?);
            }
            other => above.push(other.clone()),
        }
    }
    util::mul(if wants_numerator { above } else { below }, budget, cancel).map(Some)
}

/// Numeric value of `name(args)`.
pub(crate) fn value(name: &str, args: &[Complex]) -> Option<Complex> {
    let args = args
        .iter()
        .map(|arg| Number::complex(arg.re, arg.im).ok())
        .collect::<Option<Vec<_>>>()?;
    let name = match table_name(name) {
        "factorial" => {
            let next = Number::complex(args.first()?.re() + 1.0, args.first()?.im()).ok()?;
            return special_function_value("Γ", &[next]).map(|z| Complex::new(z.re(), z.im()));
        }
        name => name,
    };
    special_function_value(name, &args).map(|value| Complex::new(value.re(), value.im()))
}

/// Coefficient of `x^k` in the expansion of `name(args)` around zero in its
/// last argument, for functions whose derivative formula is singular there.
pub(crate) fn maclaurin(
    name: &str,
    fixed: &[SymbolicExpr],
    k: i128,
    (budget, cancel): Limits<'_>,
) -> Result<Option<SymbolicExpr>, SymbolicError> {
    let (name, order) = match (table_name(name), fixed) {
        ("J0", []) => ("Jn", 0),
        ("J1", []) => ("Jn", 1),
        ("I0", []) => ("In", 0),
        ("I1", []) => ("In", 1),
        (name @ ("Jn" | "In" | "js"), [SymbolicExpr::Exact(order)]) => match order.as_integer() {
            Some(order) if (0..=100).contains(&order) => (name, order),
            _ => return Ok(None),
        },
        (name @ ("LambertW" | "ellipticK" | "ellipticE"), []) => (name, 0),
        ("polylog", [order]) => {
            if k == 0 {
                return Ok(Some(util::zero()));
            }
            let index = util::integer(k, budget)?;
            let bindings = [("k", &index), ("n", order)];
            return util::formula("$k^(-$n)", &bindings, budget, cancel).map(Some);
        }
        _ => return Ok(None),
    };
    let integer = |value: i128| ExactRational::integer_with_budget(value, budget);
    let factorial = |n: i128| {
        (1..=n).try_fold(ExactRational::one(), |product, factor| {
            product.mul(integer(factor)?, budget)
        })
    };
    let coefficient = match name {
        "LambertW" => {
            if k == 0 {
                return Ok(Some(util::zero()));
            }
            let power = i32::try_from(k - 1).unwrap_or(i32::MAX);
            integer(-k)?
                .pow_i32(power, budget)?
                .div(factorial(k)?, budget)?
        }
        "ellipticK" | "ellipticE" => {
            // (1·3·5…/(2·4·6…))², over 1 − 2k for E.
            let mut root = ExactRational::one();
            for j in 1..=k {
                root = root.mul(
                    ExactRational::new_with_budget(2 * j - 1, 2 * j, budget)?,
                    budget,
                )?;
            }
            let mut value = root.mul(root, budget)?;
            if name == "ellipticE" {
                value = value.div(integer(1 - 2 * k)?, budget)?;
            }
            let value = SymbolicExpr::Exact(value);
            return util::formula("$v*pi/2", &[("v", &value)], budget, cancel).map(Some);
        }
        _ if k < order || (k - order) % 2 != 0 => return Ok(Some(util::zero())),
        _ => {
            let j = (k - order) / 2;
            let mut below = factorial(j)?;
            if name == "js" {
                for odd in 0..=order + j {
                    below = below.mul(integer(2 * odd + 1)?, budget)?;
                }
                below = below.mul(integer(2)?.pow_i32(j as i32, budget)?, budget)?;
            } else {
                below = below.mul(factorial(order + j)?, budget)?;
                below = below.mul(integer(2)?.pow_i32(k as i32, budget)?, budget)?;
            }
            let sign = if name == "In" || j % 2 == 0 { 1 } else { -1 };
            integer(sign)?.div(below, budget)?
        }
    };
    Ok(Some(SymbolicExpr::Exact(coefficient)))
}

/// Solutions of an equation `A·x·E + B·E + C = 0` or `A·E + P·x + Q = 0` in
/// `x`, where `E` is the exponential `exp(k·x + d)`.
pub(crate) fn solve_with_lambert(
    replaced: &SymbolicExpr,
    exponential: &Symbol,
    variable: &Symbol,
    (k, d): (&SymbolicExpr, &SymbolicExpr),
    (budget, cancel): Limits<'_>,
) -> Result<Option<Vec<SymbolicExpr>>, SymbolicError> {
    let Some(powers) = util::polynomial_coeffs(replaced, exponential, 1, budget, cancel)? else {
        return Ok(None);
    };
    let (Some(factor), Some(rest)) = (powers.get(&1), powers.get(&0)) else {
        return Ok(None);
    };
    let linear = |expr: &SymbolicExpr| util::split_linear(expr, variable, budget, cancel);
    let (Some((a, b)), Some((p, q))) = (linear(factor)?, linear(rest)?) else {
        return Ok(None);
    };
    let bindings = [
        ("a", &a),
        ("b", &b),
        ("p", &p),
        ("q", &q),
        ("k", k),
        ("d", d),
    ];
    let (argument, solution) = match (a.is_zero(), p.is_zero()) {
        (false, true) => ("-$q*$k*exp($k*$b/$a - $d)/$a", "$w/$k - $b/$a"),
        (true, false) => ("$k*$b*exp($d - $k*$q/$p)/$p", "-$q/$p - $w/$k"),
        _ => return Ok(None),
    };
    let argument = util::formula(argument, &bindings, budget, cancel)?;
    let argument = util::tidy(&argument, budget, cancel)?;
    // Between −1/e and 0 there is a second real solution.
    let two = crate::sampling::constant_real(&argument)
        .is_some_and(|value| value < 0.0 && value > -(-1.0_f64).exp());
    let branches: &[&str] = if two {
        &["LambertW($z)", "LambertW(-1, $z)"]
    } else {
        &["LambertW($z)"]
    };
    let mut solutions = Vec::with_capacity(branches.len());
    for branch in branches {
        let w = util::formula(branch, &[("z", &argument)], budget, cancel)?;
        let mut bindings = bindings.to_vec();
        bindings.push(("w", &w));
        solutions.push(util::formula(solution, &bindings, budget, cancel)?);
    }
    Ok(Some(solutions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::NoCancel;
    use crate::sampling::{constant_value, sample};

    fn budget() -> SymbolicBudget {
        SymbolicBudget::default()
    }

    /// Arguments inside the domain of every function with a formula.
    fn arguments(special: &Special) -> Vec<f64> {
        match (special.name, special.derivatives.len()) {
            ("ellipticPi", 2) => vec![0.3, 0.45],
            ("ellipticPi", _) => vec![0.4, 0.3, 0.45],
            ("ellipticF" | "ellipticE", 2) => vec![0.4, 0.35],
            ("LambertW", 2) => vec![-1.0, -0.2],
            ("fhyper", _) => vec![0.7, 1.2, 2.3, 0.4],
            ("beta", _) => vec![1.4, 2.6],
            ("mhyper", _) => vec![0.7, 1.9, 0.6],
            (_, 2) => vec![2.0, 0.6],
            _ => vec![0.6],
        }
    }

    #[test]
    fn every_derivative_agrees_with_the_function() {
        let budget = budget();
        for special in FUNCTIONS {
            let at = arguments(special);
            for (index, source) in special.derivatives.iter().enumerate() {
                if source.is_empty() {
                    continue;
                }
                let step = 1.0e-3;
                let moved = |by: f64| {
                    let mut args: Vec<_> = at.iter().copied().map(Complex::real).collect();
                    args[index].re += by * step;
                    value(special.name, &args).unwrap_or_else(|| panic!("{}{at:?}", special.name))
                };
                let slope = (8.0 * (moved(1.0).re - moved(-1.0).re)
                    - (moved(2.0).re - moved(-2.0).re))
                    / (12.0 * step);
                let args: Vec<_> = at
                    .iter()
                    .map(|value| {
                        SymbolicExpr::Approx(crate::exact::ApproxF64::new(*value).unwrap())
                    })
                    .map(|expr| crate::util::normalize(&expr, &budget, &NoCancel).unwrap())
                    .collect();
                // Orders have to stay whole numbers.
                let args: Vec<_> = args
                    .into_iter()
                    .zip(&at)
                    .map(|(expr, value)| {
                        if value.fract() == 0.0 {
                            util::integer(*value as i128, &budget).unwrap()
                        } else {
                            expr
                        }
                    })
                    .collect();
                let formula = fill(source, &args, (&budget, &NoCancel)).unwrap();
                let found =
                    constant_value(&formula).unwrap_or_else(|| panic!("{formula:?} has no value"));
                assert!(
                    (found.re - slope).abs() < 1.0e-8 * slope.abs().max(1.0),
                    "{} by argument {index}: {} instead of {slope}",
                    special.name,
                    found.re
                );
            }
        }
    }

    #[test]
    fn exact_values_agree_with_the_function() {
        let budget = budget();
        let sample_of = |expr: &SymbolicExpr| {
            let expr = [("a", 0.35), ("b", 0.2), ("c", 1.7)].into_iter().fold(
                expr.clone(),
                |expr, (name, value)| {
                    let value = SymbolicExpr::approx(value).unwrap();
                    util::substitute_var(&expr, &Symbol::new(name), &value, &budget, &NoCancel)
                        .unwrap()
                },
            );
            sample(&expr, &Symbol::new("unused"), Complex::real(0.0))
        };
        let mut checked = 0;
        for (name, patterns, expected) in VALUES {
            let args: Vec<_> = patterns
                .iter()
                .map(|pattern| util::formula(&pattern.replace('$', ""), &[], &budget, &NoCancel))
                .collect::<Result<_, _>>()
                .unwrap();
            let numbers: Option<Vec<_>> = args.iter().map(sample_of).collect();
            let (Some(numbers), Some(expected)) = (
                numbers,
                sample_of(
                    &util::formula(&expected.replace('$', ""), &[], &budget, &NoCancel).unwrap(),
                ),
            ) else {
                continue;
            };
            let Some(found) = value(name, &numbers) else {
                continue;
            };
            checked += 1;
            // Beside a branch point the numbers themselves lose digits.
            assert!(
                found.sub(expected).abs() < 1.0e-7,
                "{name}{patterns:?}: {found:?} instead of {expected:?}"
            );
        }
        assert!(checked > 45, "only {checked} values were compared");
    }

    #[test]
    fn expansions_agree_with_the_function() {
        let budget = budget();
        let order = |value| util::integer(value, &budget).unwrap();
        let cases: [(&str, Vec<SymbolicExpr>); 9] = [
            ("J0", vec![]),
            ("J1", vec![]),
            ("I1", vec![]),
            ("Jn", vec![order(3)]),
            ("js", vec![order(2)]),
            ("LambertW", vec![]),
            ("polylog", vec![order(3)]),
            ("ellipticK", vec![]),
            ("ellipticE", vec![]),
        ];
        for (name, fixed) in cases {
            let x = 0.05_f64;
            let mut sum = 0.0;
            for k in 0..10 {
                let term = maclaurin(name, &fixed, k, (&budget, &NoCancel));
                sum += constant_value(&term.unwrap().unwrap()).unwrap().re * x.powi(k as i32);
            }
            let mut args: Vec<_> = fixed
                .iter()
                .map(|arg| constant_value(arg).unwrap())
                .collect();
            args.push(Complex::real(x));
            let found = value(name, &args).unwrap().re;
            assert!((sum - found).abs() < 1.0e-8, "{name}: {sum} and {found}");
        }
    }
}
