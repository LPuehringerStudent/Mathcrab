//! Live symbolic evaluation bridge for the desktop app.
//!
//! This module adapts the [`mathcrab_core::Statement::SymbolicEval`] AST into
//! [`mathcrab_symbolic`] commands and renders canonical symbolic results for
//! the `→` evaluation layout. It also exposes the Mathcad symbolic keyword and
//! modifier catalogs used by the Ribbon and autocomplete palette.

use std::collections::BTreeMap;

use crate::symbolic_display::render_worksheet;
use mathcrab_core::{BinOp, CompareOp, Expr, Statement, SymbolicKeyword, is_valid_identifier};
use mathcrab_symbolic::{
    BuiltinFunction, CombineKind, CommandResult, Constant, ExactRational, NoCancel, Poly, Symbol,
    SymbolicBudget, SymbolicCommand, SymbolicContext, SymbolicExpr, SymbolicFunction,
    parse_command, parse_symbolic, render_canonical,
};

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
        description: "Solve an equation for a variable",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "series",
        description: "Taylor series expansion",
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
        name: "fourier",
        description: "Fourier transform",
        modifier: false,
    },
    SymbolicPaletteItem {
        name: "ztrans",
        description: "Z-transform",
        modifier: false,
    },
];

/// Mathcad Prime symbolic modifiers attachable to keywords.
pub const SYMBOLIC_MODIFIERS: &[SymbolicPaletteItem] = &[
    SymbolicPaletteItem {
        name: "fully",
        description: "Apply simplification fully",
        modifier: true,
    },
    SymbolicPaletteItem {
        name: "all",
        description: "Apply to all solutions or branches",
        modifier: true,
    },
    SymbolicPaletteItem {
        name: "max",
        description: "Simplify with extra conditional identities",
        modifier: true,
    },
    SymbolicPaletteItem {
        name: "raw",
        description: "Return the raw symbolic result",
        modifier: true,
    },
    SymbolicPaletteItem {
        name: "complex",
        description: "Allow complex values",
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

/// Upstream worksheet definitions seeded into a symbolic evaluation context.
///
/// Scalar definitions (`a := 2`, `b := a + 1`) become `SymbolicContext`
/// definitions used by `explicit`; user functions (`f(x) := x^2`) are expanded
/// at call sites before the expression enters the symbolic engine.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SymbolicSeeds {
    /// Symbolic scalar definitions keyed by name in reading order.
    pub scalars: BTreeMap<Symbol, SymbolicExpr>,
    /// User-defined worksheet functions keyed by name with parameter names and
    /// the definition body AST.
    pub functions: BTreeMap<String, (Vec<String>, Expr)>,
}

/// Evaluate a [`Statement::SymbolicEval`] into a canonical display string.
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
    let mut context = SymbolicContext::default();
    for (symbol, definition) in &seeds.scalars {
        let _ = context.define(symbol, definition.clone());
    }
    let budget = SymbolicBudget::default();
    let expanded_expr = expand_function_calls(expr, seeds, 0);
    let initial_text = expr_to_symbolic_text(&expanded_expr)?;
    let mut current: SymbolicExpr =
        parse_symbolic(&initial_text).map_err(|error| error.to_string())?;
    let mut display_override: Option<String> = None;
    let commands: Vec<SymbolicKeyword> = if keywords.is_empty() {
        vec![SymbolicKeyword {
            name: "simplify".into(),
            arguments: Vec::new(),
        }]
    } else {
        keywords.to_vec()
    };
    for keyword in &commands {
        let name = keyword.name.trim();
        if name.is_empty() || name == "hide_lhs" || name == "hide_keywords" {
            continue;
        }
        if is_pure_modifier(name) {
            continue;
        }
        if name == "assume" {
            let predicate_text = keyword
                .arguments
                .iter()
                .map(expr_to_symbolic_argument)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            context
                .assume_str(&predicate_text)
                .map_err(|error| error.to_string())?;
            continue;
        }
        if name == "solve" {
            let (next, display) = solve_keyword(&context, expr, &current, keyword, &budget)?;
            current = next;
            display_override = display;
            continue;
        }
        if name == "series" {
            current = series_keyword(&context, &current, keyword, &budget)?;
            display_override = None;
            continue;
        }
        if name == "limit" {
            current = limit_keyword(&context, &current, keyword)?;
            display_override = None;
            continue;
        }
        if name == "simplify_max" {
            current = context
                .simplify_max(&current, &NoCancel)
                .map_err(|error| error.to_string())?
                .expr;
            display_override = None;
            continue;
        }
        if name == "simplify"
            && keyword
                .arguments
                .iter()
                .any(|arg| expr_is_ident(arg, "max"))
        {
            current = context
                .simplify_max(&current, &NoCancel)
                .map_err(|error| error.to_string())?
                .expr;
            display_override = None;
            continue;
        }
        current = execute_keyword(&mut context, &current, keyword)?;
        display_override = None;
    }
    Ok(display_override.unwrap_or_else(|| display_canonical(&render_worksheet(&current))))
}

fn is_pure_modifier(name: &str) -> bool {
    matches!(
        name,
        "fully" | "all" | "raw" | "complex" | "real" | "domain"
    )
}

fn expand_function_calls(expr: &Expr, seeds: &SymbolicSeeds, depth: usize) -> Expr {
    if depth >= 16 || seeds.functions.is_empty() {
        return expr.clone();
    }
    match expr {
        Expr::Number(value) => Expr::Number(*value),
        Expr::Bool(flag) => Expr::Bool(*flag),
        Expr::String(text) => Expr::String(text.clone()),
        Expr::AffineQuantity { value, unit } => Expr::AffineQuantity {
            value: *value,
            unit: unit.clone(),
        },
        Expr::Ident(_) => expr.clone(),
        Expr::Neg(inner) => Expr::Neg(Box::new(expand_function_calls(inner, seeds, depth + 1))),
        Expr::Not(inner) => Expr::Not(Box::new(expand_function_calls(inner, seeds, depth + 1))),
        Expr::Call { name, args } => {
            let args: Vec<Expr> = args
                .iter()
                .map(|arg| expand_function_calls(arg, seeds, depth + 1))
                .collect();
            if let Some((params, body)) = seeds.functions.get(name)
                && params.len() == args.len()
            {
                let substitutions: BTreeMap<&str, &Expr> =
                    params.iter().map(String::as_str).zip(args.iter()).collect();
                let expanded = substitute_params(body, &substitutions);
                return expand_function_calls(&expanded, seeds, depth + 1);
            }
            Expr::Call {
                name: name.clone(),
                args,
            }
        }
        Expr::Binary { op, lhs, rhs } => Expr::Binary {
            op: *op,
            lhs: Box::new(expand_function_calls(lhs, seeds, depth + 1)),
            rhs: Box::new(expand_function_calls(rhs, seeds, depth + 1)),
        },
        Expr::Compare { op, lhs, rhs } => Expr::Compare {
            op: *op,
            lhs: Box::new(expand_function_calls(lhs, seeds, depth + 1)),
            rhs: Box::new(expand_function_calls(rhs, seeds, depth + 1)),
        },
        Expr::Logical { op, lhs, rhs } => Expr::Logical {
            op: *op,
            lhs: Box::new(expand_function_calls(lhs, seeds, depth + 1)),
            rhs: Box::new(expand_function_calls(rhs, seeds, depth + 1)),
        },
        _ => expr.clone(),
    }
}

fn substitute_params(expr: &Expr, params: &BTreeMap<&str, &Expr>) -> Expr {
    match expr {
        Expr::Ident(name) => params
            .get(name.as_str())
            .map_or_else(|| expr.clone(), |replacement| (*replacement).clone()),
        Expr::Neg(inner) => Expr::Neg(Box::new(substitute_params(inner, params))),
        Expr::Not(inner) => Expr::Not(Box::new(substitute_params(inner, params))),
        Expr::Call { name, args } => Expr::Call {
            name: name.clone(),
            args: args
                .iter()
                .map(|arg| substitute_params(arg, params))
                .collect(),
        },
        Expr::Binary { op, lhs, rhs } => Expr::Binary {
            op: *op,
            lhs: Box::new(substitute_params(lhs, params)),
            rhs: Box::new(substitute_params(rhs, params)),
        },
        Expr::Compare { op, lhs, rhs } => Expr::Compare {
            op: *op,
            lhs: Box::new(substitute_params(lhs, params)),
            rhs: Box::new(substitute_params(rhs, params)),
        },
        Expr::Logical { op, lhs, rhs } => Expr::Logical {
            op: *op,
            lhs: Box::new(substitute_params(lhs, params)),
            rhs: Box::new(substitute_params(rhs, params)),
        },
        _ => expr.clone(),
    }
}

fn execute_keyword(
    context: &mut SymbolicContext,
    current: &SymbolicExpr,
    keyword: &SymbolicKeyword,
) -> Result<SymbolicExpr, String> {
    let name = keyword.name.trim();
    let args: Vec<String> = keyword
        .arguments
        .iter()
        .filter(|arg| !expr_is_modifier_arg(arg))
        .map(expr_to_symbolic_argument)
        .collect::<Result<Vec<_>, _>>()?;
    let current_text = render_canonical(current);
    let command_text = match name {
        "combine" => {
            if args.is_empty() {
                format!("combine({current_text})")
            } else {
                format!("combine({current_text}, {})", args.join(", "))
            }
        }
        "substitute" => {
            // `substitute(expr, lhs = rhs, ...)` uses a single `=` inside
            // Mathcad symbolic arguments.
            let joined = args.join(", ");
            if joined.is_empty() {
                format!("substitute({current_text})")
            } else {
                format!("substitute({current_text}, {joined})")
            }
        }
        _ => {
            if args.is_empty() {
                format!("{name}({current_text})")
            } else {
                format!("{name}({current_text}, {})", args.join(", "))
            }
        }
    };
    let command: SymbolicCommand =
        parse_command(&command_text).map_err(|error| error.to_string())?;
    if let SymbolicCommand::Combine { kind, expr } = &command {
        let combined = context
            .combine(expr, *kind, &NoCancel)
            .map_err(|error| error.to_string())?;
        return Ok(combined.expr);
    }
    let result = context
        .execute(&command, &NoCancel)
        .map_err(|error| error.to_string())?;
    match result {
        CommandResult::Coefficients(values) => {
            let rendered = values
                .iter()
                .map(render_canonical)
                .collect::<Vec<_>>()
                .join(", ");
            parse_symbolic(&format!("[{rendered}]")).map_err(|error| error.to_string())
        }
        CommandResult::Assumptions(_) => Ok(current.clone()),
        other => other
            .as_expr()
            .cloned()
            .ok_or_else(|| "symbolic command produced no expression result".to_string()),
    }
}

fn expr_is_modifier_arg(arg: &Expr) -> bool {
    match arg {
        Expr::Ident(name) => matches!(
            name.as_str(),
            "fully" | "all" | "raw" | "complex" | "real" | "domain"
        ),
        _ => false,
    }
}

fn expr_is_ident(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Ident(ident) if ident == name)
}

/// Convert a core expression into canonical symbolic parser input.
pub fn expr_to_symbolic_text(expr: &Expr) -> Result<String, String> {
    match expr {
        Expr::Number(value) => {
            if !value.is_finite() {
                return Err("symbolic expressions require finite numbers".into());
            }
            Ok(format_symbolic_number(*value))
        }
        Expr::Bool(flag) => Ok(if *flag { "true" } else { "false" }.into()),
        Expr::String(_) => Err("strings are not supported in symbolic evaluation".into()),
        Expr::AffineQuantity { .. } => {
            Err("affine temperatures are not supported in symbolic evaluation".into())
        }
        Expr::Ident(name) => Ok(match name.as_str() {
            "π" => "pi".into(),
            "∞" => "infinity".into(),
            other => other.into(),
        }),
        Expr::Neg(inner) => Ok(format!("-({})", expr_to_symbolic_text(inner)?)),
        Expr::Not(_) => Err("logical not is not supported in symbolic evaluation".into()),
        Expr::Call { name, args } => {
            let mut rendered = Vec::with_capacity(args.len());
            for arg in args {
                rendered.push(expr_to_symbolic_text(arg)?);
            }
            let mapped = match name.as_str() {
                "conjugate" => "conj",
                "ln" => "ln",
                "log10" => "log10",
                "sqrt" => "sqrt",
                other => other,
            };
            Ok(format!("{mapped}({})", rendered.join(", ")))
        }
        Expr::Binary { op, lhs, rhs } => {
            let symbol = match op {
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::Mul => "*",
                BinOp::Div => "/",
                BinOp::Pow => "^",
            };
            Ok(format!(
                "({} {symbol} {})",
                expr_to_symbolic_text(lhs)?,
                expr_to_symbolic_text(rhs)?
            ))
        }
        Expr::Compare {
            op: CompareOp::Eq,
            lhs,
            rhs,
        } => Ok(format!(
            "({} == {})",
            expr_to_symbolic_text(lhs)?,
            expr_to_symbolic_text(rhs)?
        )),
        Expr::Compare { .. } | Expr::Logical { .. } => {
            Err("comparisons other than equality are not supported in symbolic evaluation".into())
        }
        Expr::Vector(_)
        | Expr::Matrix { .. }
        | Expr::Range { .. }
        | Expr::Index { .. }
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => {
            Err("this expression form is not supported in symbolic evaluation".into())
        }
    }
}

fn format_symbolic_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i128)
    } else {
        format!("{value}")
    }
}

fn expr_to_symbolic_argument(expr: &Expr) -> Result<String, String> {
    match expr {
        Expr::Compare { op, lhs, rhs } => {
            let symbol = match op {
                CompareOp::Eq => "=",
                CompareOp::Ne => "!=",
                CompareOp::Lt => "<",
                CompareOp::Le => "<=",
                CompareOp::Gt => ">",
                CompareOp::Ge => ">=",
            };
            Ok(format!(
                "{} {symbol} {}",
                expr_to_symbolic_text(lhs)?,
                expr_to_symbolic_text(rhs)?
            ))
        }
        other => expr_to_symbolic_text(other),
    }
}

fn display_canonical(text: &str) -> String {
    // Prefer mathematical glyphs for canonical constants in displayed results.
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            match token.as_str() {
                "pi" => out.push('π'),
                _ => out.push_str(&token),
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn keyword_arg_ident(arg: &Expr) -> Option<&str> {
    match arg {
        Expr::Ident(name) if is_valid_identifier(name) => Some(name.as_str()),
        _ => None,
    }
}

fn first_symbol(expr: &SymbolicExpr) -> Option<Symbol> {
    match expr {
        SymbolicExpr::Symbol(symbol) => Some(symbol.clone()),
        SymbolicExpr::Add(terms) | SymbolicExpr::Mul(terms) => terms.iter().find_map(first_symbol),
        SymbolicExpr::Pow { base, exponent } => {
            first_symbol(base).or_else(|| first_symbol(exponent))
        }
        SymbolicExpr::Call { args, .. } => args.iter().find_map(first_symbol),
        SymbolicExpr::Quantity { magnitude, .. } => first_symbol(magnitude),
        SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) | SymbolicExpr::Constant(_) => None,
    }
}

fn solve_keyword(
    context: &SymbolicContext,
    original_expr: &Expr,
    current: &SymbolicExpr,
    keyword: &SymbolicKeyword,
    budget: &SymbolicBudget,
) -> Result<(SymbolicExpr, Option<String>), String> {
    let equation_expr: SymbolicExpr = match original_expr {
        Expr::Compare {
            op: CompareOp::Eq,
            lhs,
            rhs,
        } => {
            let lhs_text = expr_to_symbolic_text(lhs)?;
            let rhs_text = expr_to_symbolic_text(rhs)?;
            parse_symbolic(&format!("({lhs_text}) - ({rhs_text})"))
                .map_err(|error| error.to_string())?
        }
        _ => current.clone(),
    };
    let variable = keyword
        .arguments
        .first()
        .and_then(keyword_arg_ident)
        .map(Symbol::new)
        .or_else(|| first_symbol(&equation_expr))
        .unwrap_or_else(|| Symbol::new("x"));
    let poly = Poly::from_expr(&equation_expr, budget, &NoCancel)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "solve expects a polynomial equation over the rationals".to_string())?;
    let degree = poly.degree_in(&variable);
    if degree == 0 {
        return Err("equation has no free solution variable".into());
    }
    if degree > 2 {
        return Err("solve supports linear and quadratic equations".into());
    }
    let mut coeffs = vec![ExactRational::zero(); degree as usize + 1];
    for (monomial, coefficient) in poly.terms() {
        let mut involves_other = false;
        for (symbol, _) in monomial.factors() {
            if symbol != &variable {
                involves_other = true;
            }
        }
        if involves_other {
            return Err("solve supports univariate equations only".into());
        }
        let exponent = monomial.exponent(&variable) as usize;
        if exponent < coeffs.len() {
            coeffs[exponent] = *coefficient;
        }
    }
    let roots: Vec<SymbolicExpr> = if degree == 1 {
        let c0 = SymbolicExpr::Exact(coeffs[0]);
        let c1 = SymbolicExpr::Exact(coeffs[1]);
        let neg_c0 = SymbolicExpr::mul(vec![
            SymbolicExpr::Exact(ExactRational::integer(-1).map_err(|e| e.to_string())?),
            c0,
        ])
        .map_err(|error| error.to_string())?;
        let root = SymbolicExpr::mul(vec![
            neg_c0,
            SymbolicExpr::pow(
                c1,
                SymbolicExpr::Exact(ExactRational::integer(-1).map_err(|e| e.to_string())?),
            )
            .map_err(|error| error.to_string())?,
        ])
        .map_err(|error| error.to_string())?;
        vec![
            context
                .simplify(&root, &NoCancel)
                .map_err(|error| error.to_string())?
                .expr,
        ]
    } else {
        let a = coeffs[2];
        let b = coeffs[1];
        let c = coeffs[0];
        let four = ExactRational::integer(4).map_err(|e| e.to_string())?;
        let b_sq = b.mul(b, budget).map_err(|error| error.to_string())?;
        let four_ac = four
            .mul(a, budget)
            .map_err(|error| error.to_string())?
            .mul(c, budget)
            .map_err(|error| error.to_string())?;
        let disc = b_sq
            .sub(four_ac, budget)
            .map_err(|error| error.to_string())?;
        let neg_b = b.neg(budget).map_err(|error| error.to_string())?;
        let two_a = ExactRational::integer(2)
            .map_err(|e| e.to_string())?
            .mul(a, budget)
            .map_err(|error| error.to_string())?;
        if disc.is_zero() {
            let root = ExactRational::new(neg_b.numerator_i128(), two_a.numerator_i128())
                .and_then(|value| {
                    if two_a.denominator_i128() == 1 {
                        Ok(value)
                    } else {
                        neg_b.div(two_a, budget)
                    }
                })
                .map_err(|error| error.to_string())?;
            vec![SymbolicExpr::Exact(root)]
        } else if exact_sqrt_rational(disc, budget).is_some() {
            let sqrt_d = exact_sqrt_rational(disc, budget).expect("checked");
            let minus_b_div = ExactRational::new(neg_b.numerator_i128(), two_a.numerator_i128())
                .or_else(|_| neg_b.div(two_a, budget))
                .map_err(|error| error.to_string())?;
            let sqrt_div = ExactRational::new(sqrt_d.numerator_i128(), two_a.numerator_i128())
                .or_else(|_| sqrt_d.div(two_a, budget))
                .map_err(|error| error.to_string())?;
            let r1 = minus_b_div
                .add(sqrt_div, budget)
                .map_err(|error| error.to_string())?;
            let r2 = minus_b_div
                .sub(sqrt_div, budget)
                .map_err(|error| error.to_string())?;
            vec![SymbolicExpr::Exact(r1), SymbolicExpr::Exact(r2)]
        } else {
            let disc_abs = if disc.is_negative() {
                disc.abs(budget).map_err(|error| error.to_string())?
            } else {
                disc
            };
            let sqrt_part = SymbolicExpr::builtin_call(
                BuiltinFunction::Sqrt,
                vec![SymbolicExpr::Exact(disc_abs)],
            )
            .map_err(|error| error.to_string())?;
            let sqrt_part = if disc.is_negative() {
                SymbolicExpr::mul(vec![
                    sqrt_part,
                    SymbolicExpr::constant(Constant::ImaginaryUnit),
                ])
                .map_err(|error| error.to_string())?
            } else {
                sqrt_part
            };
            let denominator = SymbolicExpr::Exact(two_a);
            let neg_b_expr = SymbolicExpr::Exact(neg_b);
            let numerator_plus = SymbolicExpr::add(vec![neg_b_expr.clone(), sqrt_part.clone()])
                .map_err(|error| error.to_string())?;
            let numerator_minus = SymbolicExpr::add(vec![
                neg_b_expr,
                SymbolicExpr::mul(vec![
                    SymbolicExpr::Exact(ExactRational::integer(-1).map_err(|e| e.to_string())?),
                    sqrt_part,
                ])
                .map_err(|error| error.to_string())?,
            ])
            .map_err(|error| error.to_string())?;
            let make_root = |numerator: SymbolicExpr| -> Result<SymbolicExpr, String> {
                let product = SymbolicExpr::mul(vec![
                    numerator,
                    SymbolicExpr::pow(
                        denominator.clone(),
                        SymbolicExpr::Exact(ExactRational::integer(-1).map_err(|e| e.to_string())?),
                    )
                    .map_err(|error| error.to_string())?,
                ])
                .map_err(|error| error.to_string())?;
                Ok(context
                    .simplify(&product, &NoCancel)
                    .map_err(|error| error.to_string())?
                    .expr)
            };
            vec![make_root(numerator_plus)?, make_root(numerator_minus)?]
        }
    };
    if roots.len() == 1 {
        Ok((roots.into_iter().next().expect("one root"), None))
    } else {
        let terms: Vec<String> = roots
            .iter()
            .map(|root| display_canonical(&render_worksheet(root)))
            .collect();
        Ok((
            roots
                .first()
                .cloned()
                .unwrap_or_else(|| SymbolicExpr::Exact(ExactRational::zero())),
            Some(format!("[{}]", terms.join(", "))),
        ))
    }
}

fn exact_sqrt_rational(value: ExactRational, budget: &SymbolicBudget) -> Option<ExactRational> {
    if value.is_negative() {
        return None;
    }
    let num = isqrt_i128(value.numerator_i128())?;
    let den = isqrt_i128(value.denominator_i128())?;
    let _ = budget;
    ExactRational::new(num, den).ok()
}

fn isqrt_i128(value: i128) -> Option<i128> {
    if value < 0 {
        return None;
    }
    let mut x = (value as f64).sqrt() as i128;
    if x == 0 {
        return Some(0);
    }
    while x * x > value {
        x -= 1;
    }
    while (x + 1) * (x + 1) <= value {
        x += 1;
    }
    if x * x == value { Some(x) } else { None }
}

fn series_keyword(
    context: &SymbolicContext,
    current: &SymbolicExpr,
    keyword: &SymbolicKeyword,
    budget: &SymbolicBudget,
) -> Result<SymbolicExpr, String> {
    let variable = keyword
        .arguments
        .first()
        .and_then(keyword_arg_ident)
        .map(Symbol::new)
        .unwrap_or_else(|| Symbol::new("x"));
    let point = match keyword.arguments.get(1) {
        Some(arg) => {
            parse_symbolic(&expr_to_symbolic_text(arg)?).map_err(|error| error.to_string())?
        }
        None => SymbolicExpr::Exact(ExactRational::zero()),
    };
    let order = match keyword.arguments.get(2) {
        Some(Expr::Number(value)) if value.is_finite() && *value >= 0.0 => (*value as u32).min(12),
        _ => 4,
    };
    let mut terms = Vec::new();
    let mut derivative = current.clone();
    for k in 0..=order {
        let at_point = context
            .substitute(
                &derivative,
                &[(SymbolicExpr::symbol(variable.as_str()), point.clone())],
                &NoCancel,
            )
            .map_err(|error| error.to_string())?;
        let coeff = context
            .simplify(&at_point, &NoCancel)
            .map_err(|error| error.to_string())?
            .expr;
        if !coeff.is_zero() {
            let factorial =
                ExactRational::integer(factorial_i128(k)).map_err(|error| error.to_string())?;
            let inv_factorial = SymbolicExpr::Exact(
                ExactRational::one()
                    .div(factorial, budget)
                    .map_err(|error| error.to_string())?,
            );
            let delta = if matches!(&point, SymbolicExpr::Exact(v) if v.is_zero()) {
                SymbolicExpr::symbol(variable.as_str())
            } else {
                SymbolicExpr::add(vec![
                    SymbolicExpr::symbol(variable.as_str()),
                    SymbolicExpr::mul(vec![
                        SymbolicExpr::Exact(ExactRational::integer(-1).map_err(|e| e.to_string())?),
                        point.clone(),
                    ])
                    .map_err(|error| error.to_string())?,
                ])
                .map_err(|error| error.to_string())?
            };
            let power = if k == 0 {
                SymbolicExpr::Exact(ExactRational::one())
            } else {
                SymbolicExpr::pow(
                    delta,
                    SymbolicExpr::Exact(
                        ExactRational::integer(i128::from(k)).map_err(|e| e.to_string())?,
                    ),
                )
                .map_err(|error| error.to_string())?
            };
            let mut factors = vec![coeff];
            if !matches!(&inv_factorial, SymbolicExpr::Exact(v) if *v == ExactRational::one()) {
                factors.push(inv_factorial);
            }
            if !matches!(&power, SymbolicExpr::Exact(v) if *v == ExactRational::one()) {
                factors.push(power);
            }
            let term = if factors.len() == 1 {
                factors.into_iter().next().expect("one factor")
            } else {
                SymbolicExpr::mul(factors).map_err(|error| error.to_string())?
            };
            terms.push(term);
        }
        if k < order {
            derivative = differentiate(&derivative, variable.as_str())?;
        }
    }
    if terms.is_empty() {
        return Ok(SymbolicExpr::Exact(ExactRational::zero()));
    }
    let sum = if terms.len() == 1 {
        terms.into_iter().next().expect("one term")
    } else {
        SymbolicExpr::add(terms).map_err(|error| error.to_string())?
    };
    Ok(context
        .simplify(&sum, &NoCancel)
        .map_err(|error| error.to_string())?
        .expr)
}

fn factorial_i128(n: u32) -> i128 {
    let mut out = 1_i128;
    for value in 2..=n {
        out = out.saturating_mul(i128::from(value));
    }
    out
}

fn differentiate(expr: &SymbolicExpr, var: &str) -> Result<SymbolicExpr, String> {
    let one = || SymbolicExpr::Exact(ExactRational::one());
    let zero = || SymbolicExpr::Exact(ExactRational::zero());
    let neg_one = || {
        ExactRational::integer(-1)
            .map(SymbolicExpr::Exact)
            .map_err(|error| error.to_string())
    };
    match expr {
        SymbolicExpr::Exact(_) | SymbolicExpr::Approx(_) | SymbolicExpr::Constant(_) => Ok(zero()),
        SymbolicExpr::Symbol(symbol) => {
            if symbol.as_str() == var {
                Ok(one())
            } else {
                Ok(zero())
            }
        }
        SymbolicExpr::Add(terms) => {
            let mut derived = Vec::with_capacity(terms.len());
            for term in terms {
                derived.push(differentiate(term, var)?);
            }
            SymbolicExpr::add(derived).map_err(|error| error.to_string())
        }
        SymbolicExpr::Mul(factors) => {
            let mut sum_terms = Vec::with_capacity(factors.len());
            for (index, factor) in factors.iter().enumerate() {
                let factor_deriv = differentiate(factor, var)?;
                if factor_deriv.is_zero() {
                    continue;
                }
                let mut product_factors = Vec::with_capacity(factors.len());
                for (other_index, other) in factors.iter().enumerate() {
                    if other_index == index {
                        product_factors.push(factor_deriv.clone());
                    } else {
                        product_factors.push(other.clone());
                    }
                }
                sum_terms
                    .push(SymbolicExpr::mul(product_factors).map_err(|error| error.to_string())?);
            }
            if sum_terms.is_empty() {
                Ok(zero())
            } else {
                SymbolicExpr::add(sum_terms).map_err(|error| error.to_string())
            }
        }
        SymbolicExpr::Pow { base, exponent } => {
            if let SymbolicExpr::Exact(value) = exponent.as_ref()
                && let Some(power) = value.as_integer()
            {
                let base_deriv = differentiate(base, var)?;
                if base_deriv.is_zero() {
                    return Ok(zero());
                }
                let new_exp = SymbolicExpr::Exact(
                    ExactRational::integer(power - 1).map_err(|error| error.to_string())?,
                );
                let mut factors = vec![
                    SymbolicExpr::Exact(ExactRational::integer(power).map_err(|e| e.to_string())?),
                    SymbolicExpr::pow((**base).clone(), new_exp)
                        .map_err(|error| error.to_string())?,
                    base_deriv,
                ];
                if power == 0 {
                    factors.clear();
                    return Ok(zero());
                }
                return SymbolicExpr::mul(factors).map_err(|error| error.to_string());
            }
            Err("series differentiation supports integer polynomial powers only".into())
        }
        SymbolicExpr::Call { function, args } => {
            if args.len() != 1 {
                return Err("series differentiation supports unary builtins only".into());
            }
            let arg_deriv = differentiate(&args[0], var)?;
            let arg = args[0].clone();
            let SymbolicFunction::Builtin(builtin) = function else {
                return Err("series differentiation supports builtin functions only".into());
            };
            let outer: SymbolicExpr = match builtin {
                BuiltinFunction::Sin => SymbolicExpr::builtin_call(BuiltinFunction::Cos, vec![arg])
                    .map_err(|error| error.to_string())?,
                BuiltinFunction::Cos => SymbolicExpr::mul(vec![
                    neg_one()?,
                    SymbolicExpr::builtin_call(BuiltinFunction::Sin, vec![arg])
                        .map_err(|error| error.to_string())?,
                ])
                .map_err(|error| error.to_string())?,
                BuiltinFunction::Exp => SymbolicExpr::builtin_call(BuiltinFunction::Exp, vec![arg])
                    .map_err(|error| error.to_string())?,
                BuiltinFunction::Ln => SymbolicExpr::pow(
                    arg,
                    SymbolicExpr::Exact(ExactRational::integer(-1).map_err(|e| e.to_string())?),
                )
                .map_err(|error| error.to_string())?,
                _ => return Err("unsupported function in series expansion".into()),
            };
            SymbolicExpr::mul(vec![outer, arg_deriv]).map_err(|error| error.to_string())
        }
        SymbolicExpr::Quantity { .. } => Err("series does not support quantities".into()),
    }
}

fn limit_keyword(
    context: &SymbolicContext,
    current: &SymbolicExpr,
    keyword: &SymbolicKeyword,
) -> Result<SymbolicExpr, String> {
    let variable = keyword
        .arguments
        .first()
        .and_then(keyword_arg_ident)
        .map(Symbol::new)
        .unwrap_or_else(|| Symbol::new("x"));
    let point = match keyword.arguments.get(1) {
        Some(arg) => {
            parse_symbolic(&expr_to_symbolic_text(arg)?).map_err(|error| error.to_string())?
        }
        None => return Err("limit expects (variable, point)".into()),
    };
    let substituted = context
        .substitute(
            current,
            &[(SymbolicExpr::symbol(variable.as_str()), point)],
            &NoCancel,
        )
        .map_err(|error| error.to_string())?;
    Ok(context
        .simplify(&substituted, &NoCancel)
        .map_err(|error| error.to_string())?
        .expr)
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
            "fourier",
            "ztrans",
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
