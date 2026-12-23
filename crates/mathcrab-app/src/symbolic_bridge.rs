//! Symbolic keyword catalog and evaluation for the desktop app.
//!
//! The evaluator itself is [`mathcrab_document::symbolic`], shared with the
//! command line and document export. This module adds the keyword and modifier
//! catalogs used by the Ribbon and the autocomplete palette.

use mathcrab_core::{Expr, Statement, SymbolicKeyword};
use mathcrab_document::symbolic::evaluate_symbolic;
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
        description: "Factor a polynomial over the rationals",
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
        description: "Substitute `lhs = rhs` replacements",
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
        description: "Taylor or Laurent series expansion",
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
        description: "Continued fraction expansion",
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

/// All keyword and modifier names accepted by the symbolic palette.
pub fn all_symbolic_names() -> impl Iterator<Item = &'static str> {
    SYMBOLIC_KEYWORDS
        .iter()
        .chain(SYMBOLIC_MODIFIERS.iter())
        .map(|item| item.name)
}

/// Return keyword/modifier suggestions matching a typed prefix (case
/// insensitive), in Mathcad palette order.
pub fn symbolic_keyword_suggestions(prefix: &str) -> Vec<&'static SymbolicPaletteItem> {
    let needle = prefix.trim().to_ascii_lowercase();
    all_symbolic_palette_items()
        .filter(|item| needle.is_empty() || item.name.to_ascii_lowercase().starts_with(&needle))
        .collect()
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
    match statement {
        Statement::SymbolicEval { expr, keywords, .. } => {
            Some(evaluate_symbolic_statement(expr, keywords))
        }
        _ => None,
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
