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
        Expr::Vector(items) => {
            let parts: Vec<String> = items.iter().map(to_text).collect();
            format!("[{}]", parts.join(", "))
        }
        Expr::Matrix { rows, cols, data } => {
            let rendered: Vec<String> = data.iter().map(to_text).collect();
            let expected = rows.checked_mul(*cols);
            if *rows == 0 || *cols == 0 || expected != Some(rendered.len()) {
                return format!("[{}]", rendered.join(", "));
            }
            let mut row_strings = Vec::with_capacity(*rows);
            for row in 0..*rows {
                let start = row * *cols;
                row_strings.push(rendered[start..start + *cols].join(", "));
            }
            format!("[{}]", row_strings.join("; "))
        }
        Expr::Range { start, next, end } => match next {
            Some(next) => format!("{}, {} .. {}", to_text(start), to_text(next), to_text(end)),
            None => format!("{}..{}", to_text(start), to_text(end)),
        },
        Expr::Index { target, indices } => {
            let parts: Vec<String> = indices.iter().map(to_text).collect();
            format!("{}[{}]", to_text(target), parts.join(", "))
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

    #[test]
    fn renders_arrays_ranges_and_indexing() {
        let vector = Expr::Vector(vec![
            Expr::Number(1.0),
            Expr::Number(2.0),
            Expr::Number(3.0),
        ]);
        assert_eq!(to_text(&vector), "[1, 2, 3]");

        let matrix = Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![
                Expr::Number(1.0),
                Expr::Number(2.0),
                Expr::Number(3.0),
                Expr::Number(4.0),
            ],
        };
        assert_eq!(to_text(&matrix), "[1, 2; 3, 4]");

        let range = Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: None,
            end: Box::new(Expr::Number(10.0)),
        };
        assert_eq!(to_text(&range), "0..10");
        let stepped = Expr::Range {
            start: Box::new(Expr::Number(0.0)),
            next: Some(Box::new(Expr::Number(2.0))),
            end: Box::new(Expr::Number(10.0)),
        };
        assert_eq!(to_text(&stepped), "0, 2 .. 10");

        let index = Expr::Index {
            target: Box::new(Expr::Ident("A".into())),
            indices: vec![Expr::Number(0.0), Expr::Number(1.0)],
        };
        assert_eq!(to_text(&index), "A[0, 1]");
        let range_index = Expr::Index {
            target: Box::new(Expr::Ident("r".into())),
            indices: vec![Expr::Number(3.0)],
        };
        assert_eq!(to_text(&range_index), "r[3]");

        // Malformed manual AST does not panic on matrix rendering.
        let malformed = Expr::Matrix {
            rows: 2,
            cols: 2,
            data: vec![Expr::Number(1.0)],
        };
        assert_eq!(to_text(&malformed), "[1]");
    }
}
