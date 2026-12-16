//! Abstract syntax tree for math regions.

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Number(f64),
    Ident(String),
    Neg(Box<Expr>),
    Call {
        name: String,
        args: Vec<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

/// A single math region: either a definition (`x := ...`) or an evaluation (`x =`).
#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    Define { name: String, expr: Expr },
    Evaluate(Expr),
}
