//! Math typesetting: turns expressions into laid-out boxes (fractions,
//! superscripts, radicals, matrices) for a GUI backend to draw.
//!
//! For now this only provides a plain-text renderer used by the CLI.

use mathcrab_core::{BinOp, Expr};

/// Render an expression as linear text.
pub fn to_text(expr: &Expr) -> String {
    match expr {
        Expr::Number(n) => n.to_string(),
        Expr::Ident(s) => s.clone(),
        Expr::Neg(e) => format!("-{}", to_text(e)),
        Expr::Call { name, args } => {
            let args: Vec<String> = args.iter().map(to_text).collect();
            format!("{name}({})", args.join(", "))
        }
        Expr::Binary { op, lhs, rhs } => {
            let op = match op {
                BinOp::Add => " + ",
                BinOp::Sub => " - ",
                BinOp::Mul => "·",
                BinOp::Div => "/",
                BinOp::Pow => "^",
            };
            format!("({}{op}{})", to_text(lhs), to_text(rhs))
        }
    }
}
