//! Keywords grouped with their arguments and modifiers.

use mathcrab_core::{CompareOp, Expr, SymbolicKeyword};

/// Modifiers that belong to certain keywords. The others are accepted by every
/// keyword, or are read by the keyword as an argument of its own.
const BELONGS_TO: &[(&str, &[&str])] = &[
    ("coeff", &["decomp"]),
    ("degree", &["coeffs"]),
    ("expr", &["decomp"]),
    ("func", &["decomp"]),
    ("generated", &["solve"]),
    ("nfact", &["fourier", "invfourier"]),
    ("ofact", &["fourier", "invfourier"]),
    ("parts", &["decomp"]),
    ("power", &["decomp"]),
];

/// Keywords that may follow others on one line: `solve, x, assume, x > 0`.
///
/// Mathcad's `.mcdx` command stack encodes comma-separated keywords as a
/// single flat `<sequence>`, e.g. `explicit, solve, t` or `explicit, simplify`.
/// All symbolic keywords therefore split at a keyword token when they appear
/// where an argument could start.
const INLINE: &[&str] = &[
    "assume",
    "coeffs",
    "collect",
    "combine",
    "confrac",
    "decomp",
    "diff",
    "differentiate",
    "explicit",
    "expand",
    "factor",
    "float",
    "fourier",
    "int",
    "integrate",
    "invfourier",
    "invlaplace",
    "invztrans",
    "laplace",
    "limit",
    "parfrac",
    "rewrite",
    "series",
    "simplify",
    "solve",
    "substitute",
    "using",
    "ztrans",
];

/// A word that changes what a keyword does: `fully`, `nfact = 1/2` or
/// `coeff = c, 6`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Modifier<'a> {
    pub name: &'a str,
    /// Comparison behind the word.
    pub setting: Option<(CompareOp, &'a Expr)>,
    /// Number behind it, separated by a comma.
    pub count: Option<f64>,
}

/// A keyword with its arguments and the modifiers attached to it.
#[derive(Debug)]
pub(super) struct Step<'a> {
    pub name: &'a str,
    pub arguments: Vec<&'a Expr>,
    pub modifiers: Vec<Modifier<'a>>,
}

impl<'a> Step<'a> {
    fn new(name: &'a str) -> Self {
        Self {
            name: match name {
                "differentiate" => "diff",
                "int" => "integrate",
                other => other,
            },
            arguments: Vec::new(),
            modifiers: Vec::new(),
        }
    }

    pub fn has(&self, modifier: &str) -> bool {
        self.modifier(modifier).is_some()
    }

    pub fn modifier(&self, name: &str) -> Option<&Modifier<'a>> {
        self.modifiers.iter().find(|modifier| modifier.name == name)
    }

    /// Value of a modifier written as `name = value`.
    pub fn setting(&self, name: &str) -> Result<Option<&'a Expr>, String> {
        match self.modifier(name).map(|modifier| modifier.setting) {
            None => Ok(None),
            Some(Some((CompareOp::Eq, value))) => Ok(Some(value)),
            Some(_) => Err(format!("{name} needs a value: {name} = 1")),
        }
    }

    /// Whether the result is a computed value rather than a requested form.
    pub fn presents_result(&self) -> bool {
        matches!(
            self.name,
            "solve"
                | "limit"
                | "diff"
                | "integrate"
                | "laplace"
                | "invlaplace"
                | "fourier"
                | "invfourier"
                | "combine"
                | "ztrans"
                | "invztrans"
        )
    }

    fn attach(&mut self, modifier: Modifier<'a>) -> Result<(), String> {
        let owners = BELONGS_TO.iter().find(|(name, _)| *name == modifier.name);
        if let Some((name, owners)) = owners
            && !owners.contains(&self.name)
        {
            return Err(format!(
                "{name} belongs to {}, not to {}",
                owners.join(" and "),
                self.name
            ));
        }
        self.modifiers.push(modifier);
        Ok(())
    }

    /// Take the arguments behind a keyword. A keyword among them starts the
    /// next step, which is returned with what is left.
    fn take(&mut self, arguments: &'a [Expr]) -> Result<Option<(&'a str, &'a [Expr])>, String> {
        let mut rest = arguments;
        while let [argument, behind @ ..] = rest {
            rest = behind;
            let word = match argument {
                Expr::Ident(name) => Some((name.as_str(), None)),
                Expr::Compare { op, lhs, rhs } => match &**lhs {
                    Expr::Ident(name) => Some((name.as_str(), Some((*op, &**rhs)))),
                    _ => None,
                },
                _ => None,
            };
            let Some((name, setting)) = word else {
                self.arguments.push(argument);
                continue;
            };
            // `solve, x` and `substitute, v` name a variable first, whatever
            // that is called.
            let is_name = matches!(self.name, "solve" | "substitute") && self.arguments.is_empty();
            let is_owned = BELONGS_TO.iter().any(|(modifier, _)| *modifier == name);
            if is_name && setting.is_none() && is_owned {
                self.arguments.push(argument);
                continue;
            }
            if setting.is_none() && INLINE.contains(&name) {
                return Ok(Some((name, behind)));
            }
            match (name, setting) {
                ("domain", Some((CompareOp::Eq, Expr::Ident(domain))))
                    if matches!(domain.as_str(), "real" | "complex") =>
                {
                    self.attach(Modifier {
                        name: domain,
                        setting: None,
                        count: None,
                    })?;
                }
                _ if is_modifier(name) && (setting.is_none() || takes_value(name)) => {
                    let mut count = None;
                    if matches!(name, "coeff" | "power")
                        && let [Expr::Number(number), after @ ..] = rest
                    {
                        count = Some(*number);
                        rest = after;
                    }
                    self.attach(Modifier {
                        name,
                        setting,
                        count,
                    })?;
                }
                _ => self.arguments.push(argument),
            }
        }
        Ok(None)
    }
}

pub(super) fn is_modifier(name: &str) -> bool {
    matches!(
        name,
        "fully" | "all" | "raw" | "complex" | "real" | "domain" | "cauchy"
    ) || BELONGS_TO.iter().any(|(modifier, _)| *modifier == name)
}

/// Modifiers that can be compared with a value.
fn takes_value(name: &str) -> bool {
    matches!(
        name,
        "coeff" | "func" | "generated" | "nfact" | "ofact" | "power"
    )
}

/// Group the keyword stack into steps. A modifier on its own belongs to the
/// keyword before it: `solve, x, fully` and `solve, x → fully` are the same.
pub(super) fn stack(keywords: &[SymbolicKeyword]) -> Result<Vec<Step<'_>>, String> {
    let mut steps: Vec<Step<'_>> = Vec::new();
    for keyword in keywords {
        let name = keyword.name.trim();
        if matches!(name, "" | "hide_lhs" | "hide_keywords") {
            continue;
        }
        let mut next = Some((name, keyword.arguments.as_slice()));
        while let Some((name, arguments)) = next.take() {
            if name != "cauchy" && is_modifier(name) {
                let step = match steps.last_mut() {
                    Some(step) => step,
                    None => {
                        steps.push(alone(name)?);
                        &mut steps[0]
                    }
                };
                // `nfact, 1/2` on a line of its own is `nfact = 1/2`.
                if let ("generated" | "nfact" | "ofact", [value]) = (name, arguments)
                    && !matches!(value, Expr::Compare { .. })
                {
                    step.attach(Modifier {
                        name,
                        setting: Some((CompareOp::Eq, value)),
                        count: None,
                    })?;
                    continue;
                }
                let count = match arguments {
                    [Expr::Number(count)] if matches!(name, "coeff" | "power") => Some(*count),
                    _ => None,
                };
                step.attach(Modifier {
                    name,
                    setting: None,
                    count,
                })?;
                if count.is_none() {
                    next = step.take(arguments)?;
                }
                continue;
            }
            let mut step = Step::new(name);
            next = step.take(arguments)?;
            steps.push(step);
        }
    }
    Ok(steps)
}

/// The step that a modifier without a keyword stands for.
fn alone(name: &str) -> Result<Step<'static>, String> {
    match BELONGS_TO.iter().find(|(modifier, _)| *modifier == name) {
        Some((modifier, owners)) => Err(format!(
            "{modifier} belongs to {} and needs it in front",
            owners.join(" or ")
        )),
        // `→ complex` alone splits into real and imaginary parts.
        None => Ok(Step::new(if name == "complex" {
            "rectangular"
        } else {
            "simplify"
        })),
    }
}
