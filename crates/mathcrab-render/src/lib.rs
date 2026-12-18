//! Math typesetting: turns expressions into laid-out boxes (fractions,
//! superscripts, radicals, matrices) for a GUI backend to draw.
//!
//! For now this only provides a plain-text renderer used by the CLI.

use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp};

/// Render an expression as linear text.
pub fn to_text(expr: &Expr) -> String {
    match expr {
        Expr::Number(n) => n.to_string(),
        Expr::Bool(flag) => if *flag { "true" } else { "false" }.to_string(),
        Expr::String(text) => format!("{text:?}"),
        Expr::AffineQuantity { value, unit } => format!("{value} {unit}"),
        Expr::Ident(s) => s.clone(),
        Expr::Neg(e) => format!("-{}", to_text(e)),
        Expr::Not(e) => format!("!{}", to_text(e)),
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
        Expr::Compare { op, lhs, rhs } => {
            let op = match op {
                CompareOp::Eq => " == ",
                CompareOp::Ne => " != ",
                CompareOp::Lt => " < ",
                CompareOp::Le => " <= ",
                CompareOp::Gt => " > ",
                CompareOp::Ge => " >= ",
            };
            format!("({}{op}{})", to_text(lhs), to_text(rhs))
        }
        Expr::Logical { op, lhs, rhs } => {
            let op = match op {
                LogicalOp::And => " && ",
                LogicalOp::Or => " || ",
            };
            format!("({}{op}{})", to_text(lhs), to_text(rhs))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_existing_arithmetic_shape() {
        let expr = Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Number(3.0)),
            rhs: Box::new(Expr::Ident("kg".into())),
        };
        assert_eq!(to_text(&expr), "(3·kg)");
    }

    #[test]
    fn renders_new_literal_and_operator_variants() {
        assert_eq!(to_text(&Expr::Bool(true)), "true");
        assert_eq!(
            to_text(&Expr::String("hi \"there\"".into())),
            "\"hi \\\"there\\\"\""
        );
        assert_eq!(
            to_text(&Expr::AffineQuantity {
                value: 20.0,
                unit: "°C".into()
            }),
            "20 °C"
        );
        let cmp = Expr::Compare {
            op: CompareOp::Ge,
            lhs: Box::new(Expr::Ident("x".into())),
            rhs: Box::new(Expr::Number(2.0)),
        };
        assert_eq!(to_text(&cmp), "(x >= 2)");
        let logical = Expr::Logical {
            op: LogicalOp::And,
            lhs: Box::new(Expr::Bool(true)),
            rhs: Box::new(Expr::Not(Box::new(Expr::Bool(false)))),
        };
        assert_eq!(to_text(&logical), "(true && !false)");
    }
}
