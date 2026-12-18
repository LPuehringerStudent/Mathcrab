//! Math typesetting: turns expressions into laid-out boxes (fractions,
//! superscripts, subscripts, radicals, matrices) for a GUI backend to draw.
//!
//! The crate defines a toolkit- and font-independent layout tree in document
//! points. [`layout()`] walks a [`mathcrab_core::Expr`] and returns a
//! [`LayoutBox`]; backends inspect the public node types in [`tree`] or query
//! each box's [`Metrics`]. [`to_text`] remains the linear plain-text fallback
//! used by the CLI.
//!
//! See `docs/typesetting.md` for the complete geometry and precedence
//! conventions.
//!
//! # Example
//!
//! ```
//! use mathcrab_core::{BinOp, Expr};
//! use mathcrab_render::{LayoutBox, LayoutStyle, layout};
//!
//! let expr = Expr::Binary {
//!     op: BinOp::Div,
//!     lhs: std::boxed::Box::new(Expr::Number(1.0)),
//!     rhs: std::boxed::Box::new(Expr::Number(2.0)),
//! };
//! let laid_out: LayoutBox = layout(&expr, &LayoutStyle::default());
//! assert!(matches!(laid_out, LayoutBox::Fraction(_)));
//! assert!(laid_out.width().0 > 0.0);
//! ```

pub mod geometry;
pub mod layout;
pub mod shaper;
pub mod tree;

pub use geometry::{Baseline, Height, Metrics, Width};
pub use layout::{
    LayoutStyle, MAX_LAYOUT_DEPTH, layout, layout_fraction, layout_matrix, layout_radical,
    layout_subscript, layout_superscript, layout_with_shaper,
};
pub use shaper::{DeterministicShaper, TextShaper};
pub use tree::{
    Box, Fraction, LayoutBox, Matrix, Radical, Row, Subscript, Superscript, Text, TextStyle,
};

use mathcrab_core::{BinOp, Expr};

/// Render an expression as linear text.
///
/// This preserves the original plain-text output shape used by the CLI:
/// binary expressions are always wrapped in parentheses, multiplication is
/// rendered as `·`, and unary negation is the ASCII `-`. It is independent of
/// the structured layout engine and does not consult [`LayoutStyle`].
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
