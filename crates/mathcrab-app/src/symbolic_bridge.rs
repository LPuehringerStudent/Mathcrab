//! Symbolic keyword catalog and evaluation for the desktop app.
//!
//! The evaluator itself is [`mathcrab_document::symbolic`], shared with the
//! command line and document export. This module adds the keyword and modifier
//! catalogs used by the Ribbon and the autocomplete palette.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use mathcrab_core::{Expr, Statement, SymbolicKeyword};
use mathcrab_document::CalculationSettings;
use mathcrab_document::symbolic::{ResolvedStatement, evaluate_symbolic};
use mathcrab_symbolic::CombineKind;

pub use mathcrab_document::symbolic::{SymbolicSeeds, expr_to_symbolic_text};

/// A symbolic keyword or modifier offered in the `Symbolics ▾` menu and live
/// keyword stack autocomplete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SymbolicPaletteItem {
    /// Keyword or modifier name inserted on the `→` stack.
    pub name: &'static str,
    /// Short explanation shown in the tooltip.
    pub description: &'static str,
    /// True for modifiers that attach to another keyword.
    pub modifier: bool,
}

/// Mathcad Prime symbolic keywords.
pub const SYMBOLIC_KEYWORDS: &[SymbolicPaletteItem] = &[
    SymbolicPaletteItem {
        name: "simplify",
        description: "Simplify the expression",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "expand",
        description: "Expand products and powers",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "factor",
        description: "Factors of a polynomial; name a root such as √2, or real or complex, for more",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "collect",
        description: "Collect terms by powers of a variable",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "coeffs",
        description: "Polynomial coefficients in ascending powers",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "substitute",
        description: "Replace a name, for example x = 2",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "parfrac",
        description: "Partial fraction decomposition",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "combine",
        description: "Combine logs, exponentials or trig products",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "float",
        description: "Evaluate to a floating-point approximation",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "explicit",
        description: "Expand stored symbol definitions",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "assume",
        description: "Apply assumptions to the symbolic context",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "solve",
        description: "Solve an equation or a system for its unknowns",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "series",
        description: "Taylor or Laurent series with this many terms",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "limit",
        description: "Limit of an expression",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "rewrite",
        description: "Rewrite in terms of another function family",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "confrac",
        description: "Continued fraction as a vector or matrix; add fraction for the nested form",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "laplace",
        description: "Laplace transform",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "invlaplace",
        description: "Inverse Laplace transform",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "fourier",
        description: "Fourier transform",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "invfourier",
        description: "Inverse Fourier transform",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "ztrans",
        description: "Z-transform",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "cauchy",
        description: "Principal value of an integral over a pole",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "decomp",
        description: "Name the repeated parts of a long result",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "using",
        description: "Names for generated variables: _n = k",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "invztrans",
        description: "Inverse Z-transform",
        modifier: false,
    },
];

/// Mathcad Prime symbolic modifiers attachable to keywords.
pub const SYMBOLIC_MODIFIERS: &[SymbolicPaletteItem] = &[
    SymbolicPaletteItem {
        name: "fully",
        description: "Return complete solution families",
        modifier: true,
    },
    SymbolicPaletteItem {
        name: "all",
        description: "Return all solution branches",
        modifier: true,
    },
    SymbolicPaletteItem {
        name: "max",
        description: "Simplify with extra conditional identities",
        modifier: true,
    },
    SymbolicPaletteItem {
        name: "raw",
        description: "Skip the final shortening of the result",
        modifier: true,
    },
    SymbolicPaletteItem {
        name: "complex",
        description: "Complex solutions, or real and imaginary parts",
        modifier: true,
    },
    SymbolicPaletteItem {
        name: "real",
        description: "Restrict to real values",
        modifier: true,
    },
    SymbolicPaletteItem {
        name: "domain",
        description: "Attach the domain modifier",
        modifier: true,
    },
];

/// Words that belong to certain keywords, with the heading of each group.
pub const SYMBOLIC_SETTINGS: &[(&str, &[SymbolicPaletteItem])] = &[
    (
        "With assume",
        &[
            SymbolicPaletteItem {
                name: "even",
                description: "Assume an even integer",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "integer",
                description: "Assume an integer",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "odd",
                description: "Assume an odd integer",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "RealRange",
                description: "Assume a real number between two bounds",
                modifier: true,
            },
        ],
    ),
    (
        "With coeffs",
        &[SymbolicPaletteItem {
            name: "degree",
            description: "Add the powers as a second column",
            modifier: true,
        }],
    ),
    (
        "With combine or rewrite",
        &[
            SymbolicPaletteItem {
                name: "atan",
                description: "Combine or use arctangents",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "exp",
                description: "Combine or use exponentials",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "ln",
                description: "Combine or use natural logarithms",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "log",
                description: "Combine or use logarithms to any base",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "sincos",
                description: "Combine or use sine and cosine",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "sinhcosh",
                description: "Combine or use hyperbolic sine and cosine",
                modifier: true,
            },
        ],
    ),
    (
        "With decomp",
        &[
            SymbolicPaletteItem {
                name: "coeff",
                description: "Name long coefficients",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "expr",
                description: "Show the shortened expression only",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "func",
                description: "Name function calls",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "parts",
                description: "Show the named parts only",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "power",
                description: "Name powers",
                modifier: true,
            },
        ],
    ),
    (
        "With fourier or invfourier",
        &[
            SymbolicPaletteItem {
                name: "nfact",
                description: "Factor in front of the integral",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "ofact",
                description: "Factor in the exponent",
                modifier: true,
            },
        ],
    ),
    (
        "With rewrite",
        &[
            SymbolicPaletteItem {
                name: "acos",
                description: "Rewrite with arccosine",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "acot",
                description: "Rewrite with arccotangent",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "arg",
                description: "Rewrite with the argument of a complex number",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "asin",
                description: "Rewrite with arcsine",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "atan2",
                description: "Rewrite with the angle of a point",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "cos",
                description: "Rewrite with cosine",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "cosh",
                description: "Rewrite with hyperbolic cosine",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "cot",
                description: "Rewrite with cotangent",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "coth",
                description: "Rewrite with hyperbolic cotangent",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "fact",
                description: "Rewrite with factorials",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "gamma",
                description: "Rewrite with the gamma function",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "sign",
                description: "Rewrite with the sign function",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "sin",
                description: "Rewrite with sine",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "sinh",
                description: "Rewrite with hyperbolic sine",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "tan",
                description: "Rewrite with tangent",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "tanh",
                description: "Rewrite with hyperbolic tangent",
                modifier: true,
            },
            SymbolicPaletteItem {
                name: "Φ",
                description: "Rewrite with the Heaviside step function",
                modifier: true,
            },
        ],
    ),
    (
        "With solve",
        &[SymbolicPaletteItem {
            name: "generated",
            description: "Value or range of the free variables",
            modifier: true,
        }],
    ),
];

/// Whether `name` is written behind a keyword instead of on a line of its own.
pub fn is_symbolic_modifier(name: &str) -> bool {
    SYMBOLIC_MODIFIERS
        .iter()
        .chain(SYMBOLIC_SETTINGS.iter().flat_map(|(_, items)| *items))
        .any(|item| item.name == name)
}

/// All keyword and modifier names accepted by the symbolic palette.
pub fn all_symbolic_names() -> impl Iterator<Item = &'static str> {
    SYMBOLIC_KEYWORDS
        .iter()
        .chain(SYMBOLIC_MODIFIERS.iter())
        .map(|item| item.name)
}

/// Return keyword/modifier suggestions matching a typed prefix (case
/// insensitive), in alphabetical order.
pub fn symbolic_keyword_suggestions(prefix: &str) -> Vec<&'static SymbolicPaletteItem> {
    let needle = prefix.trim().to_ascii_lowercase();
    let mut items: Vec<_> = all_symbolic_palette_items()
        .filter(|item| item.name.to_ascii_lowercase().starts_with(&needle))
        .collect();
    items.sort_by_key(|item| item.name.to_ascii_lowercase());
    items
}

fn all_symbolic_palette_items() -> impl Iterator<Item = &'static SymbolicPaletteItem> {
    SYMBOLIC_KEYWORDS.iter().chain(SYMBOLIC_MODIFIERS.iter())
}

/// True when `name` is a known symbolic keyword or modifier.
pub fn is_known_symbolic_name(name: &str) -> bool {
    all_symbolic_names().any(|candidate| candidate == name)
}

/// Evaluate a [`Statement::SymbolicEval`] into worksheet display text.
pub fn evaluate_symbolic_statement(
    expr: &Expr,
    keywords: &[SymbolicKeyword],
) -> Result<String, String> {
    evaluate_symbolic_statement_with_seeds(expr, keywords, &SymbolicSeeds::default())
}

/// Evaluate a [`Statement::SymbolicEval`] using upstream worksheet definitions.
pub fn evaluate_symbolic_statement_with_seeds(
    expr: &Expr,
    keywords: &[SymbolicKeyword],
    seeds: &SymbolicSeeds,
) -> Result<String, String> {
    evaluate_symbolic(expr, keywords, seeds).map(|value| value.worksheet_text())
}

/// Convert a symbolic evaluation statement to display/failure text.
pub fn evaluate_symbolic_statement_from_ast(
    statement: &Statement,
) -> Option<Result<String, String>> {
    let parts = statement.symbolic()?;
    Some(evaluate_symbolic_statement(parts.expr, parts.keywords))
}

/// Chained symbolic evaluations remembered by [`resolve_statement`].
const RESOLVED_CAPACITY: usize = 256;

type ResolvedEntry = (Statement, SymbolicSeeds, Rc<ResolvedStatement>);

thread_local! {
    static RESOLVED: RefCell<VecDeque<ResolvedEntry>> = const { RefCell::new(VecDeque::new()) };
}

/// [`SymbolicSeeds::resolve`], remembering recent results.
///
/// The worksheet is walked on every keystroke, both to bind definitions and
/// to display them, while the symbolic evaluations in it rarely change.
pub fn resolve_statement(seeds: &SymbolicSeeds, statement: &Statement) -> Rc<ResolvedStatement> {
    if statement.symbolic().is_none() {
        return Rc::new(seeds.resolve(statement));
    }
    let known = RESOLVED.with_borrow(|entries| {
        entries
            .iter()
            .find(|entry| entry.0 == *statement && entry.1 == *seeds)
            .map(|entry| Rc::clone(&entry.2))
    });
    if let Some(resolved) = known {
        return resolved;
    }
    let resolved = Rc::new(seeds.resolve(statement));
    RESOLVED.with_borrow_mut(|entries| {
        if entries.len() >= RESOLVED_CAPACITY {
            entries.pop_front();
        }
        entries.push_back((statement.clone(), seeds.clone(), Rc::clone(&resolved)));
    });
    resolved
}

/// Carries out the symbolic evaluations of a worksheet in reading order, so
/// that the statements after a definition use its symbolic result.
#[derive(Debug, Default)]
pub struct SymbolicPass {
    seeds: SymbolicSeeds,
    active: bool,
}

impl SymbolicPass {
    /// Start a pass. An inactive one leaves every statement as it is, which
    /// spares worksheets without symbolic evaluations the bookkeeping.
    pub fn new(active: bool, settings: &CalculationSettings) -> Self {
        Self {
            seeds: SymbolicSeeds::for_settings(settings),
            active,
        }
    }

    /// Record a name that the worksheet defines without an equation.
    pub fn hide(&mut self, name: &str) {
        self.seeds.hide(name);
    }

    /// The numeric statement to execute for `statement`, which is recorded for
    /// the statements after it.
    pub fn resolve(&mut self, statement: &Statement) -> Statement {
        if !self.active {
            return statement.clone();
        }
        if matches!(statement, Statement::SymbolicEval { .. }) {
            // Defines nothing, and its result is only displayed.
            return statement.clone();
        }
        let resolved = resolve_statement(&self.seeds, statement);
        self.seeds.define_resolved(statement, &resolved);
        resolved.statement.clone()
    }

    /// Definitions recorded so far.
    pub fn seeds(&self) -> &SymbolicSeeds {
        &self.seeds
    }
}

/// Built-in symbolic keyword name list for testing and autocomplete.
pub fn keyword_names() -> Vec<&'static str> {
    SYMBOLIC_KEYWORDS.iter().map(|item| item.name).collect()
}

/// Combine kind name mapping for UI tests.
pub fn combine_kind_name(kind: CombineKind) -> &'static str {
    kind.modifier_name().unwrap_or("all")
}

/// Validate a symbolic keyword argument representation for autocomplete tests.
pub fn normalize_keyword_name(input: &str) -> Option<&'static str> {
    let lowered = input.trim().to_ascii_lowercase();
    all_symbolic_names().find(|name| *name == lowered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::Statement;
    use mathcrab_parser::parse_statement;

    fn symbolic(source: &str) -> Statement {
        parse_statement(source).unwrap_or_else(|error| panic!("parse {source}: {error}"))
    }

    #[test]
    fn palette_covers_required_keywords_and_modifiers() {
        for keyword in [
            "simplify",
            "expand",
            "factor",
            "collect",
            "coeffs",
            "substitute",
            "parfrac",
            "combine",
            "float",
            "explicit",
            "assume",
            "solve",
            "series",
            "limit",
            "rewrite",
            "confrac",
            "laplace",
            "invlaplace",
            "fourier",
            "invfourier",
            "ztrans",
            "invztrans",
        ] {
            assert!(keyword_names().contains(&keyword), "missing {keyword}");
        }
        for modifier in ["fully", "all", "max", "raw", "complex", "real"] {
            assert!(all_symbolic_names().any(|name| name == modifier));
        }
        assert!(
            symbolic_keyword_suggestions("ex")
                .iter()
                .any(|item| item.name == "expand")
        );
        assert!(symbolic_keyword_suggestions("").len() >= 25);
    }

    #[test]
    fn expand_and_factor_live_symbolic_results() {
        let Statement::SymbolicEval { expr, keywords, .. } = symbolic("(x+1)^3 -> expand") else {
            panic!("expected symbolic eval");
        };
        let result = evaluate_symbolic_statement(&expr, &keywords).unwrap();
        assert!(
            result.contains("x^3") && result.contains("3*x^2"),
            "{result}"
        );
        assert_eq!(result, "x^3 + 3*x^2 + 3*x + 1");

        let Statement::SymbolicEval { expr, keywords, .. } = symbolic("x^2 - 1 -> factor") else {
            panic!("expected symbolic eval");
        };
        let result = evaluate_symbolic_statement(&expr, &keywords).unwrap();
        assert!(result.contains("x") && result.contains("x + 1"), "{result}");
    }

    #[test]
    fn solve_linear_and_quadratic() {
        let Statement::SymbolicEval { expr, keywords, .. } = symbolic("x^2 - 1 -> solve x") else {
            panic!("expected symbolic eval");
        };
        let result = evaluate_symbolic_statement(&expr, &keywords).unwrap();
        assert!(result.contains('1') && result.contains("-1"), "{result}");

        let Statement::SymbolicEval { expr, keywords, .. } = symbolic("2*x + 6 -> solve x") else {
            panic!("expected symbolic eval");
        };
        let result = evaluate_symbolic_statement(&expr, &keywords).unwrap();
        assert_eq!(result, "-3");
    }

    #[test]
    fn series_expansion_of_exp() {
        let Statement::SymbolicEval { expr, keywords, .. } = symbolic("exp(x) -> series(x, 0, 3)")
        else {
            panic!("expected symbolic eval");
        };
        let result = evaluate_symbolic_statement(&expr, &keywords).unwrap();
        assert!(result.contains("x^2") && result.contains("x^3"), "{result}");
    }

    #[test]
    fn chained_keywords_and_assume_work() {
        let Statement::SymbolicEval { expr, keywords, .. } =
            symbolic("(x+1)^2 -> expand -> factor")
        else {
            panic!("expected symbolic eval");
        };
        let result = evaluate_symbolic_statement(&expr, &keywords).unwrap();
        assert!(result.contains("x + 1"), "{result}");
    }

    #[test]
    fn substitute_and_combine() {
        let Statement::SymbolicEval { expr, keywords, .. } = symbolic("x + 1 -> substitute x = 2")
        else {
            panic!("expected symbolic eval");
        };
        let result = evaluate_symbolic_statement(&expr, &keywords).unwrap();
        assert_eq!(result, "3");

        let Statement::SymbolicEval { expr, keywords, .. } =
            symbolic("ln(x) + ln(y) -> combine ln")
        else {
            panic!("expected symbolic eval");
        };
        let result = evaluate_symbolic_statement(&expr, &keywords).unwrap();
        assert!(result.contains("ln"), "{result}");
    }
}
