//! Parses linear text input (e.g. `F := 3 kg * 9.81 m/s^2`) into the core AST.
//!
//! Grammar (precedence low → high):
//! ```text
//! statement  := ident ":=" expr
//!             | ident "≡" expr
//!             | ident "(" [param ("," param)*] ")" ":=" expr
//!             | "[" target-list "]" (":=" | "≡") expr
//!             | expr ["="]
//!             | statement ("->" | "→") [keyword_stack] ["=" [unit-expr]]
//! target-list := target ("," target)* (";" target ("," target)*)*
//! target     := ident | ident "[" expr ("," expr)* "]"
//! expr       := logical_or
//! logical_or := logical_xor ("||" logical_xor)*
//! logical_xor := logical_and (("⊕" | "xor") logical_and)*
//! logical_and := comparison ("&&" comparison)*
//! comparison := element_of (compare element_of)*
//! element_of := range ("∈" range)*
//! range      := additive [".." additive]
//!             | additive "," additive ".." additive
//! additive   := polar_cross (("+" | "-") polar_cross)*
//! polar_cross := term (("×" | "∠") term)*
//! term       := unary (("*" | "/" | "÷" | <implicit>) unary)*
//! unary      := "-" unary | "!" unary | "→" unary
//!             | calculus_prefix unary
//!             | postfix ["^" (unary | "T" | selector)]
//! postfix    := atom ("[" expr ("," expr)* "]"
//!                   | "!" | "%" | "ᵀ" | "⁻¹" | overline)*
//! atom       := number [affine-unit] | string | bool
//!             | ident ["(" [expr ("," expr)*] ")"]
//!             | "[" [expr ("," expr)* (";" expr ("," expr)*)*] "]"
//!             | "(" expr ")" | "|" expr "|" | program-block
//!             | calculus-call | "∫" "(" ... ")" | "∑" unary ...
//! calculus-prefix := ("d" ["^" order] "/" "dx" ["^" order])
//!                  | ("∂" ["^" order] "/" "∂x" ["^" order])
//! ```
//! Array literals use `[a, b, c]` for vectors and `[a, b; c, d]` for
//! matrices (row-major, `;` between rows). The `a, b .. c` range form uses
//! backtracking so comma-separated call arguments stay unambiguous:
//! `sum(0, 2..10)` is one range argument while `f(1, 2, 3)` has three
//! arguments. Juxtaposition (`3 kg`, `4i`) is implicit multiplication, as in
//! Mathcad. `i`/`j` are ordinary identifiers resolved as complex constants by
//! core; affine literals such as `20 °C` are recognised at atom level when the
//! unit symbol resolves to an affine temperature scale. Unit symbols may
//! contain Unicode characters (for example `°C` or `Ω`).
//!
//! Extended Mathcad syntax adds postfix factorial/percent/transpose/conjugate/
//! inverse, cross/polar/xor/element-of operators, `m^<c>`/`m^⟨c⟩` matrix
//! selectors, calculus calls (`diff`, `pdiff`, `int`/`∫`, `sum`, `prod`,
//! `lim`, `grad`) and prefix `d/dx`, `d^n/dx^n`, `∂/∂x` notation, program
//! blocks (`{ ... }` with `←`/`<-` local assignment, `if`/`else if`/`also if`/
//! `else`, `for`, `while`, `try ... on error`, `break`, `continue`, `return`),
//! symbolic evaluation (`expr -> keyword ...` / `expr → keyword ...`), and
//! global definitions (`≡`).
//!
//! Function definitions use `f(x, y) := expr`. Parameters must be unique
//! identifiers and cannot be reserved language names; the parameter list may
//! be empty (`f() := expr`).

mod lexer;

use std::fmt;
use std::vec::IntoIter;

use mathcrab_core::ast::operator_names;
use mathcrab_core::program::{ConditionalBranch, ProgramStep};
use mathcrab_core::{
    BinOp, CompareOp, Expr, IntegralAlgorithm, IterationBounds, LimitDirection, LogicalOp,
    NameLabel, NumericEval, Statement, SymbolicKeyword, SymbolicSpec, is_affine_unit,
    is_reserved_name, is_valid_identifier, unit_text,
};

use lexer::{Tok, lex, string_text};

/// Parse failure with character position and human-readable message.
#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    /// Character offset where the error was detected.
    pub pos: usize,
    /// Diagnostic message.
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "parse error at {}: {}", self.pos, self.message)
    }
}

impl std::error::Error for ParseError {}

struct Parser<'a> {
    toks: Vec<(usize, Tok<'a>)>,
    i: usize,
    end: usize,
    stop_at_gt: bool,
    /// Whether the source contains `..` at all; without one, a comma can never
    /// introduce the second element of a range.
    has_range: bool,
}

impl<'a> Parser<'a> {
    fn new(toks: Vec<(usize, Tok<'a>)>, end: usize) -> Self {
        Self {
            has_range: toks.iter().any(|(_, tok)| matches!(tok, Tok::DotDot)),
            toks,
            i: 0,
            end,
            stop_at_gt: false,
        }
    }

    #[inline]
    fn peek(&self) -> Option<&Tok<'a>> {
        self.toks.get(self.i).map(|(_, t)| t)
    }

    #[inline]
    fn peek_at(&self, offset: usize) -> Option<&Tok<'a>> {
        self.toks.get(self.i + offset).map(|(_, t)| t)
    }

    fn pos(&self) -> usize {
        self.toks.get(self.i).map_or(self.end, |(p, _)| *p)
    }

    fn err<T>(&self, msg: impl Into<String>) -> Result<T, ParseError> {
        Err(ParseError {
            pos: self.pos(),
            message: msg.into(),
        })
    }

    #[inline]
    fn eat_op(&mut self, c: char) -> bool {
        if matches!(self.peek(), Some(Tok::Op(op)) if *op == c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn eat_tok(&mut self, tok: &Tok) -> bool {
        if self.peek() == Some(tok) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn eat_ident(&mut self, name: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Ident(s)) if *s == name) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<String, ParseError> {
        match self.peek() {
            Some(Tok::Ident(name)) => {
                let name = (*name).to_string();
                self.i += 1;
                Ok(name)
            }
            _ => self.err(format!("expected {what}")),
        }
    }

    /// Parse a whole expression.
    ///
    /// Each `*_rest` step continues an already parsed left operand at one
    /// precedence level, so an operand followed by nothing of interest does
    /// not descend through all levels first.
    fn expr(&mut self) -> Result<Expr, ParseError> {
        let operand = self.unary()?;
        let ends = match self.peek() {
            None | Some(Tok::Op(')' | ']' | '}' | ';' | '=')) => true,
            Some(Tok::Op(',')) => !self.has_range,
            _ => false,
        };
        if ends {
            return Ok(operand);
        }
        self.expr_rest(operand)
    }

    fn expr_rest(&mut self, operand: Expr) -> Result<Expr, ParseError> {
        let lhs = self.term_rest(operand)?;
        let lhs = self.additive_rest(lhs)?;
        let lhs = self.range_rest(lhs)?;
        let lhs = self.comparison_rest(lhs)?;
        let has_more = matches!(
            self.peek(),
            Some(Tok::And | Tok::Xor | Tok::Or | Tok::Ident("xor"))
        );
        if has_more {
            self.logical_or_tail(lhs)
        } else {
            Ok(lhs)
        }
    }

    fn logical_or_tail(&mut self, first: Expr) -> Result<Expr, ParseError> {
        // Single-frame precedence climbing for || (0), ⊕/xor (1), && (2).
        fn apply(op: LogicalKind, lhs: Expr, rhs: Expr) -> Expr {
            match op {
                LogicalKind::And => Expr::Logical {
                    op: LogicalOp::And,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                LogicalKind::Or => Expr::Logical {
                    op: LogicalOp::Or,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                LogicalKind::Xor => Expr::xor(lhs, rhs),
            }
        }
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum LogicalKind {
            Or,
            Xor,
            And,
        }
        let mut values = vec![first];
        let mut ops: Vec<(LogicalKind, u8)> = Vec::new();
        loop {
            let (op, prec) = if self.eat_tok(&Tok::And) {
                (LogicalKind::And, 2)
            } else if self.eat_tok(&Tok::Xor) || self.eat_ident("xor") {
                (LogicalKind::Xor, 1)
            } else if self.eat_tok(&Tok::Or) {
                (LogicalKind::Or, 0)
            } else {
                break;
            };
            while let Some(&(_, last_prec)) = ops.last()
                && last_prec >= prec
            {
                let (last_op, _) = ops.pop().unwrap();
                let rhs = values.pop().unwrap();
                let lhs = values.pop().unwrap();
                values.push(apply(last_op, lhs, rhs));
            }
            ops.push((op, prec));
            values.push(self.comparison()?);
        }
        while let Some((op, _)) = ops.pop() {
            let rhs = values.pop().unwrap();
            let lhs = values.pop().unwrap();
            values.push(apply(op, lhs, rhs));
        }
        Ok(values.pop().unwrap())
    }

    fn comparison(&mut self) -> Result<Expr, ParseError> {
        let lhs = self.range()?;
        self.comparison_rest(lhs)
    }

    #[inline]
    fn comparison_rest(&mut self, lhs: Expr) -> Result<Expr, ParseError> {
        match self.peek() {
            Some(Tok::ElementOf) => self.comparison_tail(lhs),
            Some(Tok::Compare(op)) if !(self.stop_at_gt && *op == CompareOp::Gt) => {
                self.comparison_tail(lhs)
            }
            _ => Ok(lhs),
        }
    }

    fn comparison_tail(&mut self, mut lhs: Expr) -> Result<Expr, ParseError> {
        while self.eat_tok(&Tok::ElementOf) {
            let rhs = self.range()?;
            lhs = Expr::element_of(lhs, rhs);
        }
        loop {
            let op = match self.peek() {
                Some(Tok::Compare(op)) => *op,
                _ => return Ok(lhs),
            };
            if self.stop_at_gt && op == CompareOp::Gt {
                return Ok(lhs);
            }
            self.i += 1;
            let rhs = self.range()?;
            lhs = Expr::Compare {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
    }

    fn range(&mut self) -> Result<Expr, ParseError> {
        let start = self.additive()?;
        self.range_rest(start)
    }

    #[inline]
    fn range_rest(&mut self, start: Expr) -> Result<Expr, ParseError> {
        if matches!(self.peek(), Some(Tok::Op(',') | Tok::DotDot)) {
            self.range_tail(start)
        } else {
            Ok(start)
        }
    }

    fn range_tail(&mut self, start: Expr) -> Result<Expr, ParseError> {
        if self.comma_may_start_range() {
            let saved = self.i;
            self.i += 1;
            match self.additive() {
                Ok(next) if self.peek() == Some(&Tok::DotDot) => {
                    self.i += 1;
                    let end = self.additive()?;
                    return Ok(Expr::Range {
                        start: Box::new(start),
                        next: Some(Box::new(next)),
                        end: Box::new(end),
                    });
                }
                _ => self.i = saved,
            }
        }
        if self.eat_tok(&Tok::DotDot) {
            let end = self.additive()?;
            return Ok(Expr::Range {
                start: Box::new(start),
                next: None,
                end: Box::new(end),
            });
        }
        Ok(start)
    }

    /// Whether the comma at the cursor could introduce the second element of
    /// `a, b .. c`. Scans the next comma-separated piece for a `..` of its own,
    /// so ordinary argument lists are parsed once instead of speculatively
    /// parsed, discarded and parsed again at every nesting level.
    fn comma_may_start_range(&self) -> bool {
        if !self.has_range || !matches!(self.peek(), Some(Tok::Op(','))) {
            return false;
        }
        // `sum(k^2, k in 1..5)` names the values of `k`; in `a, b in .. c` the
        // `in` is the inch.
        if let (Some(Tok::Ident(_)), Some(Tok::Ident("in"))) = (self.peek_at(1), self.peek_at(2))
            && !matches!(self.peek_at(3), Some(Tok::DotDot))
        {
            return false;
        }
        let mut depth = 0_usize;
        // `|a, b .. c|` and `<...>` delimiters do not nest visibly in the token
        // stream, so commas after one are not treated as terminators.
        let mut ambiguous = false;
        for (_, tok) in &self.toks[self.i + 1..] {
            match tok {
                Tok::DotDot if depth == 0 => return true,
                Tok::Op('(' | '[' | '{') => depth += 1,
                Tok::Op(')' | ']' | '}') => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                }
                Tok::Op('|' | '⟨') | Tok::Compare(CompareOp::Lt) => ambiguous = true,
                Tok::Op(',' | ';') if depth == 0 && !ambiguous => return false,
                _ => {}
            }
        }
        false
    }

    fn additive(&mut self) -> Result<Expr, ParseError> {
        let lhs = self.term()?;
        self.additive_rest(lhs)
    }

    #[inline]
    fn additive_rest(&mut self, lhs: Expr) -> Result<Expr, ParseError> {
        if matches!(
            self.peek(),
            Some(Tok::Op('+' | '-') | Tok::Cross | Tok::Polar)
        ) {
            self.additive_tail(lhs)
        } else {
            Ok(lhs)
        }
    }

    fn additive_tail(&mut self, first: Expr) -> Result<Expr, ParseError> {
        // Single-frame precedence climbing: `×`/`∠` bind tighter than `+`/`-`,
        // so at most one additive operation is ever pending.
        let mut pending: Option<(BinOp, Box<Expr>)> = None;
        let mut current = first;
        loop {
            let op = match self.peek() {
                Some(Tok::Op('+')) => BinOp::Add,
                Some(Tok::Op('-')) => BinOp::Sub,
                Some(Tok::Cross) => {
                    self.i += 1;
                    current = Expr::cross(current, self.term()?);
                    continue;
                }
                Some(Tok::Polar) => {
                    self.i += 1;
                    current = Expr::polar(current, self.term()?);
                    continue;
                }
                _ => break,
            };
            self.i += 1;
            if let Some((op, lhs)) = pending.take() {
                current = Expr::Binary {
                    op,
                    lhs,
                    rhs: Box::new(current),
                };
            }
            pending = Some((op, Box::new(current)));
            current = self.term()?;
        }
        Ok(match pending {
            Some((op, lhs)) => Expr::Binary {
                op,
                lhs,
                rhs: Box::new(current),
            },
            None => current,
        })
    }

    fn is_implicit_mul_start(&self) -> bool {
        match self.peek() {
            Some(Tok::Num(_) | Tok::Op('(')) => true,
            // `in` is the inch here: the `in` of `for i in …` and `sum(…, i in …)`
            // is consumed right after its variable, never after an operand.
            Some(Tok::Ident(name)) => *name != "xor",
            _ => false,
        }
    }

    fn term(&mut self) -> Result<Expr, ParseError> {
        let lhs = self.unary()?;
        self.term_rest(lhs)
    }

    #[inline]
    fn term_rest(&mut self, lhs: Expr) -> Result<Expr, ParseError> {
        if matches!(self.peek(), Some(Tok::Op('*' | '/' | '÷'))) || self.is_implicit_mul_start() {
            self.term_tail(lhs)
        } else {
            Ok(lhs)
        }
    }

    fn term_tail(&mut self, mut lhs: Expr) -> Result<Expr, ParseError> {
        loop {
            let op = if self.eat_op('*') {
                BinOp::Mul
            } else if self.eat_op('/') || self.eat_op('÷') {
                BinOp::Div
            } else if self.is_implicit_mul_start() {
                BinOp::Mul
            } else {
                return Ok(lhs);
            };
            let rhs = self.unary()?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
    }

    fn unary(&mut self) -> Result<Expr, ParseError> {
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.i += 1;
                return self.unary_neg();
            }
            Some(Tok::Not) => {
                self.i += 1;
                return Ok(Expr::Not(Box::new(self.unary()?)));
            }
            Some(Tok::SymbolicArrow) => {
                // Prefix `→` is the Mathcad vectorize operator; infix `→` is
                // handled at statement level as symbolic evaluation.
                self.i += 1;
                return Ok(Expr::vectorize(self.unary()?));
            }
            Some(Tok::Ident("d" | "∂")) => {
                if let Some(expr) = self.try_derivative_prefix()? {
                    return Ok(expr);
                }
            }
            _ => {}
        }
        let base = self.postfix()?;
        if matches!(self.peek(), Some(Tok::Op('^'))) {
            self.i += 1;
            return self.power_tail(base);
        }
        Ok(base)
    }

    fn unary_neg(&mut self) -> Result<Expr, ParseError> {
        let inner = self.unary()?;
        match inner {
            Expr::AffineQuantity { value, unit } => Ok(Expr::AffineQuantity {
                value: -value,
                unit,
            }),
            other => Ok(Expr::Neg(Box::new(other))),
        }
    }

    fn power_tail(&mut self, base: Expr) -> Result<Expr, ParseError> {
        if matches!(
            self.peek(),
            Some(Tok::Compare(CompareOp::Lt) | Tok::Op('⟨'))
        ) {
            return self.matrix_selector(base);
        }
        if matches!(self.peek(), Some(Tok::Ident("T"))) {
            self.i += 1;
            return Ok(Expr::matrix_transpose(base));
        }
        if self.eat_tok(&Tok::Transpose) {
            return Ok(Expr::matrix_transpose(base));
        }
        if self.eat_tok(&Tok::Inverse) {
            return Ok(Expr::matrix_inverse(base));
        }
        let exp = self.unary()?;
        Ok(Expr::Binary {
            op: BinOp::Pow,
            lhs: Box::new(base),
            rhs: Box::new(exp),
        })
    }

    fn matrix_selector(&mut self, base: Expr) -> Result<Expr, ParseError> {
        let (open, close) = if self.eat_op('⟨') {
            (false, '⟩')
        } else if matches!(self.peek(), Some(Tok::Compare(CompareOp::Lt))) {
            self.i += 1;
            (true, '>')
        } else {
            return self.err("expected selector");
        };
        let prior_stop = self.stop_at_gt;
        self.stop_at_gt = open;
        let index = self.expr();
        self.stop_at_gt = prior_stop;
        let index = index?;
        let closed = if open {
            matches!(self.peek(), Some(Tok::Compare(CompareOp::Gt))) && {
                self.i += 1;
                true
            }
        } else {
            self.eat_op(close)
        };
        if !closed {
            return self.err("expected '>' to close matrix selector");
        }
        let is_row = matches!(&index, Expr::Ident(name) if name == "r" || name == "row");
        if is_row {
            Ok(Expr::matrix_row(base, index))
        } else {
            Ok(Expr::matrix_column(base, index))
        }
    }

    fn is_body_start(&self) -> bool {
        matches!(
            self.peek(),
            Some(
                Tok::Num(_)
                    | Tok::Ident(_)
                    | Tok::Bool(_)
                    | Tok::Str(_)
                    | Tok::Op('(')
                    | Tok::Op('[')
                    | Tok::Op('{')
                    | Tok::Op('|')
                    | Tok::Not
                    | Tok::Symbol(_)
                    | Tok::SymbolicArrow
            )
        )
    }

    fn try_derivative_prefix(&mut self) -> Result<Option<Expr>, ParseError> {
        let is_partial = match self.peek() {
            Some(Tok::Ident("d")) => false,
            Some(Tok::Ident("∂")) => true,
            _ => return Ok(None),
        };
        if !matches!(self.peek_at(1), Some(Tok::Op('/') | Tok::Op('^'))) {
            return Ok(None);
        }
        let start = self.i;
        let attempt = (|| -> Result<Option<Expr>, ParseError> {
            self.i += 1;
            let order = if self.eat_op('^') {
                Some(Box::new(self.postfix()?))
            } else {
                None
            };
            if !self.eat_op('/') {
                return Ok(None);
            }
            let Some(Tok::Ident(den)) = self.peek() else {
                return Ok(None);
            };
            let wanted = if is_partial { '∂' } else { 'd' };
            let Some(var) = den.strip_prefix(wanted).filter(|var| !var.is_empty()) else {
                return Ok(None);
            };
            let var = var.to_string();
            self.i += 1;
            if self.eat_op('^') {
                let _ = self.postfix()?;
            }
            if !self.is_body_start() {
                return Ok(None);
            }
            let body = self.derivative_body()?;
            Ok(Some(if is_partial {
                Expr::PartialDerivative {
                    var,
                    order,
                    body: Box::new(body),
                }
            } else {
                Expr::Derivative {
                    var,
                    order,
                    body: Box::new(body),
                }
            }))
        })();
        match attempt {
            Ok(Some(expr)) => Ok(Some(expr)),
            Ok(None) | Err(_) => {
                self.i = start;
                Ok(None)
            }
        }
    }

    fn derivative_body(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.term()?;
        loop {
            if self.eat_tok(&Tok::Cross) {
                let rhs = self.term()?;
                lhs = Expr::cross(lhs, rhs);
            } else if self.eat_tok(&Tok::Polar) {
                let rhs = self.term()?;
                lhs = Expr::polar(lhs, rhs);
            } else {
                return Ok(lhs);
            }
        }
    }

    fn postfix(&mut self) -> Result<Expr, ParseError> {
        let mut target = self.atom()?;
        loop {
            match self.peek() {
                Some(Tok::Op('[')) => {
                    self.i += 1;
                    target = self.postfix_index(target)?;
                }
                Some(Tok::Not) => {
                    self.i += 1;
                    target = Expr::factorial(target);
                }
                Some(Tok::Op('%')) => {
                    self.i += 1;
                    target = Expr::percent(target);
                }
                Some(Tok::Transpose) => {
                    self.i += 1;
                    target = Expr::matrix_transpose(target);
                }
                Some(Tok::Inverse) => {
                    self.i += 1;
                    target = Expr::matrix_inverse(target);
                }
                Some(Tok::Conjugate) => {
                    self.i += 1;
                    target = Expr::conjugate(target);
                }
                _ => return Ok(target),
            }
        }
    }

    fn postfix_index(&mut self, target: Expr) -> Result<Expr, ParseError> {
        if self.eat_op(']') {
            return self.err("empty index list");
        }
        let mut indices = Vec::new();
        loop {
            indices.push(self.expr()?);
            if self.eat_op(',') {
                continue;
            }
            if self.eat_op(']') {
                break;
            }
            return self.err("expected ',' or ']' in index expression");
        }
        Ok(Expr::Index {
            target: Box::new(target),
            indices,
        })
    }

    fn array_literal(&mut self) -> Result<Expr, ParseError> {
        if self.eat_op(']') {
            return Ok(Expr::Vector(Vec::new()));
        }
        let first = self.expr()?;
        if self.eat_op(']') {
            return Ok(Expr::Vector(vec![first]));
        }
        self.array_literal_tail(first)
    }

    fn array_literal_tail(&mut self, first: Expr) -> Result<Expr, ParseError> {
        let mut rows: Vec<Vec<Expr>> = vec![vec![first]];
        loop {
            if self.eat_op(',') {
                let element = self.expr()?;
                if let Some(row) = rows.last_mut() {
                    row.push(element);
                }
            } else if self.eat_op(';') {
                // A trailing `;` marks a one-row matrix: `[a, b;]`.
                if rows.len() == 1 && rows[0].len() > 1 && self.eat_op(']') {
                    let data = rows.remove(0);
                    return Ok(Expr::Matrix {
                        rows: 1,
                        cols: data.len(),
                        data,
                    });
                }
                rows.push(Vec::new());
                let element = self.expr()?;
                if let Some(row) = rows.last_mut() {
                    row.push(element);
                }
            } else if self.eat_op(']') {
                break;
            } else {
                return self.err("expected ',', ';' or ']' in array literal");
            }
        }
        if rows.len() == 1 {
            let row = rows.into_iter().next().unwrap_or_default();
            return Ok(Expr::Vector(row));
        }
        let cols = rows.first().map_or(0, Vec::len);
        if cols == 0 || rows.iter().any(|row| row.len() != cols) {
            return self.err("matrix rows must have the same number of columns");
        }
        let row_count = rows.len();
        let data: Vec<Expr> = rows.into_iter().flatten().collect();
        Ok(Expr::Matrix {
            rows: row_count,
            cols,
            data,
        })
    }

    fn parse_call_args(&mut self) -> Result<Vec<Expr>, ParseError> {
        let mut args = Vec::new();
        if self.eat_op(')') {
            return Ok(args);
        }
        loop {
            args.push(self.expr()?);
            if self.eat_op(',') {
                continue;
            }
            if self.eat_op(')') {
                break;
            }
            return self.err("expected ',' or ')'");
        }
        Ok(args)
    }

    /// Take the next call argument as a bare variable name.
    fn var_arg(&self, args: &mut IntoIter<Expr>, context: &str) -> Result<String, ParseError> {
        match args.next() {
            Some(Expr::Ident(name)) if !name.is_empty() => Ok(name),
            _ => self.err(format!("expected a variable identifier for {context}")),
        }
    }

    /// Take the next call argument as a boxed operand. Callers check the
    /// argument count first.
    fn boxed_arg(&self, args: &mut IntoIter<Expr>) -> Result<Box<Expr>, ParseError> {
        match args.next() {
            Some(expr) => Ok(Box::new(expr)),
            None => self.err("missing argument"),
        }
    }

    fn parse_special_call(&mut self, name: &str) -> Result<Option<Expr>, ParseError> {
        match name {
            "sum" | "prod" | "product" => Ok(Some(self.parse_iteration_call(name)?)),
            "diff" | "pdiff" => {
                let args = self.parse_call_args()?;
                if !(2..=3).contains(&args.len()) {
                    return self.err(format!("{name} expects 2 or 3 arguments"));
                }
                let mut args = args.into_iter();
                let body = self.boxed_arg(&mut args)?;
                let var = self.var_arg(&mut args, name)?;
                let order = args.next().map(Box::new);
                Ok(Some(if name == "diff" {
                    Expr::Derivative { var, order, body }
                } else {
                    Expr::PartialDerivative { var, order, body }
                }))
            }
            "int" | "∫" | "integral" | "romberg" => {
                let args = self.parse_call_args()?;
                if args.len() == 4 {
                    let mut args = args.into_iter();
                    let body = self.boxed_arg(&mut args)?;
                    let var = self.var_arg(&mut args, name)?;
                    let lower = self.boxed_arg(&mut args)?;
                    let upper = self.boxed_arg(&mut args)?;
                    let algorithm = if name == "romberg" {
                        IntegralAlgorithm::Romberg
                    } else {
                        IntegralAlgorithm::Auto
                    };
                    return Ok(Some(Expr::Integral {
                        var,
                        lower,
                        upper,
                        body,
                        algorithm,
                    }));
                }
                if name == "int" || name == "∫" {
                    return self.err(format!(
                        "{name} expects 4 arguments: (expr, variable, lower, upper)"
                    ));
                }
                Ok(Some(Expr::Call {
                    name: name.to_string(),
                    args,
                }))
            }
            "lim" => {
                let args = self.parse_call_args()?;
                if !(3..=4).contains(&args.len()) {
                    return self.err("lim expects 3 or 4 arguments");
                }
                let mut args = args.into_iter();
                let body = self.boxed_arg(&mut args)?;
                let var = self.var_arg(&mut args, "lim")?;
                let target = self.boxed_arg(&mut args)?;
                let direction = if args.len() > 0 {
                    match self.var_arg(&mut args, "lim direction")?.as_str() {
                        "left" => LimitDirection::Left,
                        "right" => LimitDirection::Right,
                        other => {
                            return self.err(format!(
                                "unknown limit direction {other:?} (expected left or right)"
                            ));
                        }
                    }
                } else {
                    LimitDirection::TwoSided
                };
                Ok(Some(Expr::Limit {
                    var,
                    target,
                    direction,
                    body,
                }))
            }
            "grad" => {
                let args = self.parse_call_args()?;
                if args.len() < 2 {
                    return self.err("grad expects an expression and at least one variable");
                }
                let mut args = args.into_iter();
                let body = self.boxed_arg(&mut args)?;
                let mut vars = Vec::with_capacity(args.len());
                while args.len() > 0 {
                    vars.push(self.var_arg(&mut args, "grad")?);
                }
                Ok(Some(Expr::Gradient { vars, body }))
            }
            _ => Ok(None),
        }
    }

    fn parse_iteration_call(&mut self, name: &str) -> Result<Expr, ParseError> {
        if self.eat_op(')') {
            return Ok(Expr::Call {
                name: name.to_string(),
                args: Vec::new(),
            });
        }
        let first = self.expr()?;
        let mut args = vec![first];
        if self.eat_op(',') {
            if let (Some(Tok::Ident(var)), Some(Tok::Ident("in"))) = (self.peek(), self.peek_at(1))
                && is_valid_identifier(var)
                && !is_reserved_name(var)
            {
                let var = (*var).to_string();
                self.i += 2;
                let iterable = self.expr()?;
                if !self.eat_op(')') {
                    return self.err("expected ')'");
                }
                let body = Box::new(args.remove(0));
                let bounds = IterationBounds::Range(Box::new(iterable));
                return Ok(if name == "sum" {
                    Expr::Summation { var, bounds, body }
                } else {
                    Expr::Product { var, bounds, body }
                });
            }
            loop {
                let arg = self.expr()?;
                args.push(arg);
                if self.eat_op(',') {
                    continue;
                }
                if self.eat_op(')') {
                    break;
                }
                return self.err("expected ',' or ')'");
            }
        } else if !self.eat_op(')') {
            return self.err("expected ',' or ')'");
        }
        if args.len() == 4 && matches!(args[1], Expr::Ident(_)) {
            let mut args = args.into_iter();
            let body = self.boxed_arg(&mut args)?;
            let var = self.var_arg(&mut args, name)?;
            let bounds = IterationBounds::Bounds {
                lower: self.boxed_arg(&mut args)?,
                upper: self.boxed_arg(&mut args)?,
            };
            return Ok(if name == "sum" {
                Expr::Summation { var, bounds, body }
            } else {
                Expr::Product { var, bounds, body }
            });
        }
        Ok(Expr::Call {
            name: name.to_string(),
            args,
        })
    }

    fn parse_program_block(&mut self) -> Result<Expr, ParseError> {
        let steps = self.parse_steps_block()?;
        Ok(Expr::Program(steps))
    }

    fn parse_steps_block(&mut self) -> Result<Vec<ProgramStep>, ParseError> {
        if !self.eat_op('{') {
            return self.err("expected '{' to start block");
        }
        let mut steps = Vec::new();
        loop {
            while self.eat_op(';') {}
            if matches!(self.peek(), Some(Tok::Op('}'))) {
                break;
            }
            if self.peek().is_none() {
                return self.err("unterminated program block");
            }
            steps.push(self.parse_program_step()?);
        }
        if !self.eat_op('}') {
            return self.err("expected '}' to close block");
        }
        Ok(steps)
    }

    fn parse_program_step(&mut self) -> Result<ProgramStep, ParseError> {
        if let Some(Tok::Ident(kw)) = self.peek() {
            match *kw {
                "if" if self.peek_at(1) != Some(&Tok::Op('(')) => {
                    return self.parse_if_step();
                }
                "for" => {
                    self.i += 1;
                    let var = self.expect_ident("loop variable after 'for'")?;
                    if !self.eat_ident("in") {
                        return self.err("expected 'in' after for loop variable");
                    }
                    let iterable = self.expr()?;
                    let body = self.parse_steps_block()?;
                    return Ok(ProgramStep::For {
                        var,
                        iterable,
                        body,
                    });
                }
                "while" => {
                    self.i += 1;
                    let condition = self.expr()?;
                    let body = self.parse_steps_block()?;
                    return Ok(ProgramStep::While { condition, body });
                }
                "try" => {
                    self.i += 1;
                    let body = self.parse_steps_block()?;
                    if !self.eat_ident("on") || !self.eat_ident("error") {
                        return self.err("expected 'on error' after try block");
                    }
                    let on_error = self.parse_steps_block()?;
                    return Ok(ProgramStep::Try { body, on_error });
                }
                "return" => {
                    self.i += 1;
                    let expr = self.expr()?;
                    return Ok(ProgramStep::Return(expr));
                }
                "break" => {
                    self.i += 1;
                    return Ok(ProgramStep::Break);
                }
                "continue" => {
                    self.i += 1;
                    return Ok(ProgramStep::Continue);
                }
                _ => {}
            }
        }
        if self.step_may_assign() {
            let save = self.i;
            if let Ok(target) = self.postfix()
                && (matches!(
                    target,
                    Expr::Ident(_) | Expr::Index { .. } | Expr::Matrix { .. } | Expr::Vector(_)
                ) || target.element_target().is_some())
                && self.eat_tok(&Tok::LocalAssign)
            {
                let expr = self.expr()?;
                let step = if valid_destructure_target(&target) {
                    ProgramStep::LocalDestructure { target, expr }
                } else {
                    ProgramStep::LocalAssign { target, expr }
                };
                return Ok(step);
            }
            self.i = save;
        }
        let expr = self.expr()?;
        Ok(ProgramStep::Expr(expr))
    }

    /// Whether a `←` follows at this nesting level before the step can end, so
    /// plain expression steps are not parsed once as a target and then again.
    fn step_may_assign(&self) -> bool {
        let mut depth = 0_usize;
        for (_, tok) in &self.toks[self.i..] {
            match tok {
                Tok::LocalAssign if depth == 0 => return true,
                Tok::Op('(' | '[' | '{') => depth += 1,
                Tok::Op(')' | ']' | '}') => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                }
                Tok::Op(';') if depth == 0 => return false,
                _ => {}
            }
        }
        false
    }

    fn parse_if_step(&mut self) -> Result<ProgramStep, ParseError> {
        self.i += 1; // if
        let condition = self.expr()?;
        let then_body = self.parse_steps_block()?;
        let mut branches = Vec::new();
        let mut else_body = None;
        while let Some(&Tok::Ident(kw)) = self.peek() {
            if kw == "else" && matches!(self.peek_at(1), Some(Tok::Ident("if"))) {
                self.i += 2;
                let cond = self.expr()?;
                let body = self.parse_steps_block()?;
                branches.push(ConditionalBranch::else_if(cond, body));
            } else if kw == "also" && matches!(self.peek_at(1), Some(Tok::Ident("if"))) {
                self.i += 2;
                let cond = self.expr()?;
                let body = self.parse_steps_block()?;
                branches.push(ConditionalBranch::also_if(cond, body));
            } else if kw == "elseif" {
                self.i += 1;
                let cond = self.expr()?;
                let body = self.parse_steps_block()?;
                branches.push(ConditionalBranch::else_if(cond, body));
            } else if kw == "alsoif" {
                self.i += 1;
                let cond = self.expr()?;
                let body = self.parse_steps_block()?;
                branches.push(ConditionalBranch::also_if(cond, body));
            } else if kw == "else" {
                self.i += 1;
                let body = self.parse_steps_block()?;
                else_body = Some(body);
                break;
            } else {
                break;
            }
        }
        Ok(ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        })
    }

    fn parse_symbolic_arg(&mut self) -> Result<Expr, ParseError> {
        let lhs = self.expr()?;
        // A `=` ending the line evaluates the result numerically.
        if self.peek_at(1).is_some() && self.eat_op('=') {
            let rhs = self.expr()?;
            return Ok(Expr::Compare {
                op: CompareOp::Eq,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            });
        }
        Ok(lhs)
    }

    fn is_flag_ident(&self, name: &str) -> bool {
        matches!(
            name,
            "hide_lhs" | "hide-lhs" | "hide_keywords" | "hide-keywords"
        )
    }

    fn try_parse_symbolic_flag(
        &mut self,
        hide_lhs: &mut bool,
        hide_keywords: &mut bool,
    ) -> Result<bool, ParseError> {
        // Bracketed comma/space-separated flag list: `[hide_lhs, hide_keywords]`.
        if matches!(self.peek(), Some(Tok::Op('['))) {
            let save = self.i;
            self.i += 1;
            let mut saw = false;
            loop {
                while self.eat_op(',') {}
                if self.eat_op(']') {
                    if saw {
                        return Ok(true);
                    }
                    break;
                }
                if let Some(&Tok::Ident(name)) = self.peek() {
                    if name == "hide" {
                        self.i += 1;
                        if self.eat_op('-')
                            && let Some(Tok::Ident(part)) = self.peek()
                        {
                            match *part {
                                "lhs" => {
                                    self.i += 1;
                                    *hide_lhs = true;
                                    saw = true;
                                    continue;
                                }
                                "keywords" => {
                                    self.i += 1;
                                    *hide_keywords = true;
                                    saw = true;
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        break;
                    }
                    match name {
                        "hide_lhs" | "hide-lhs" => {
                            self.i += 1;
                            *hide_lhs = true;
                            saw = true;
                            continue;
                        }
                        "hide_keywords" | "hide-keywords" => {
                            self.i += 1;
                            *hide_keywords = true;
                            saw = true;
                            continue;
                        }
                        _ => break,
                    }
                }
                break;
            }
            if saw {
                if !self.eat_op(']') {
                    self.i = save;
                    return Ok(false);
                }
                return Ok(true);
            }
            self.i = save;
        }
        if let Some(&Tok::Ident(name)) = self.peek() {
            if name == "hide" {
                if matches!(self.peek_at(1), Some(Tok::Op('-')))
                    && let Some(Tok::Ident(part)) = self.peek_at(2)
                {
                    match *part {
                        "lhs" => {
                            self.i += 3;
                            *hide_lhs = true;
                            return Ok(true);
                        }
                        "keywords" => {
                            self.i += 3;
                            *hide_keywords = true;
                            return Ok(true);
                        }
                        _ => {}
                    }
                }
                return Ok(false);
            }
            match name {
                "hide_lhs" => {
                    self.i += 1;
                    *hide_lhs = true;
                    return Ok(true);
                }
                "hide_keywords" => {
                    self.i += 1;
                    *hide_keywords = true;
                    return Ok(true);
                }
                _ => {}
            }
        }
        Ok(false)
    }

    fn next_is_symbolic_flag(&self) -> bool {
        match self.peek() {
            Some(Tok::Ident(name)) if self.is_flag_ident(name) => true,
            Some(Tok::Ident("hide")) => {
                matches!(self.peek_at(1), Some(Tok::Op('-')))
            }
            Some(Tok::Op('[')) => true,
            _ => false,
        }
    }

    fn parse_symbolic_tail(&mut self) -> Result<(Vec<SymbolicKeyword>, bool, bool), ParseError> {
        let mut keywords = Vec::new();
        let mut hide_lhs = false;
        let mut hide_keywords = false;
        loop {
            while self.eat_op(',') || self.eat_op(';') {}
            if self.peek().is_none() || matches!(self.peek(), Some(Tok::Op('='))) {
                break;
            }
            if self.try_parse_symbolic_flag(&mut hide_lhs, &mut hide_keywords)? {
                continue;
            }
            let name = self.expect_ident("symbolic keyword")?;
            // `coeff = c` on a line of its own sets a modifier of the keyword
            // before it.
            if is_symbolic_setting(&name)
                && matches!(self.peek(), Some(Tok::Op('=' | '<' | '>')))
                && let Some(keyword) = keywords.last_mut()
            {
                self.i -= 1;
                let mut settings = vec![self.parse_symbolic_arg()?];
                while self.eat_op(',') {
                    settings.push(self.parse_symbolic_arg()?);
                }
                let keyword: &mut SymbolicKeyword = keyword;
                keyword.arguments.append(&mut settings);
                if self.eat_tok(&Tok::SymbolicArrow) || self.eat_op(';') {
                    continue;
                }
                break;
            }
            let mut arguments = Vec::new();
            if self.eat_op('(') {
                if !self.eat_op(')') {
                    loop {
                        if self.try_parse_symbolic_flag(&mut hide_lhs, &mut hide_keywords)? {
                            if self.eat_op(')') {
                                break;
                            }
                            continue;
                        }
                        arguments.push(self.parse_symbolic_arg()?);
                        if self.eat_op(',') {
                            continue;
                        }
                        if self.eat_op(')') {
                            break;
                        }
                        return self.err("expected ',' or ')' in symbolic keyword arguments");
                    }
                }
            } else if self.eat_op(',') {
                loop {
                    if self.next_is_symbolic_flag()
                        && self.try_parse_symbolic_flag(&mut hide_lhs, &mut hide_keywords)?
                    {
                        break;
                    }
                    if matches!(self.peek(), Some(Tok::SymbolicArrow | Tok::Op(';'))) {
                        break;
                    }
                    arguments.push(self.parse_symbolic_arg()?);
                    if self.eat_op(',') {
                        continue;
                    }
                    break;
                }
            } else if self.peek().is_some()
                && !matches!(
                    self.peek(),
                    Some(Tok::SymbolicArrow | Tok::Op(';') | Tok::Op('='))
                )
                && !self.next_is_symbolic_flag()
            {
                arguments.push(self.parse_symbolic_arg()?);
            }
            keywords.push(SymbolicKeyword { name, arguments });
            if self.eat_tok(&Tok::SymbolicArrow) || self.eat_op(';') {
                continue;
            }
            if self.next_is_symbolic_flag() {
                continue;
            }
            // A comma at top level begins modifiers/arguments for this keyword
            // or the next stacked keyword; loop only if it can be consumed.
            if matches!(self.peek(), Some(Tok::Op(','))) {
                continue;
            }
            break;
        }
        Ok((keywords, hide_lhs, hide_keywords))
    }

    fn atom(&mut self) -> Result<Expr, ParseError> {
        match self.peek() {
            Some(Tok::Num(_)) => self.atom_number(),
            Some(Tok::Bool(flag)) => {
                let flag = *flag;
                self.i += 1;
                Ok(Expr::Bool(flag))
            }
            Some(&Tok::Str(literal)) => {
                self.i += 1;
                string_text(literal).map(Expr::String)
            }
            Some(&Tok::Ident(name)) => {
                self.i += 1;
                self.atom_ident(name)
            }
            Some(Tok::Symbol(sym)) => {
                let sym = *sym;
                self.i += 1;
                self.atom_symbol(sym)
            }
            Some(Tok::Op('|')) => {
                self.i += 1;
                let inner = self.expr()?;
                if !self.eat_op('|') {
                    return self.err("expected closing '|'");
                }
                // `abs` accepts scalars (absolute value) and square matrices
                // (determinant), matching Mathcad's `|x|` / `|M|` outfix bars.
                Ok(Expr::Call {
                    name: "abs".into(),
                    args: vec![inner],
                })
            }
            Some(Tok::Op('[')) => {
                self.i += 1;
                self.array_literal()
            }
            Some(Tok::Op('(')) => {
                self.i += 1;
                self.parse_paren()
            }
            Some(Tok::Op('{')) => self.parse_program_block(),
            _ => self.err("expected a number, literal, name, '[' or '('"),
        }
    }

    fn atom_number(&mut self) -> Result<Expr, ParseError> {
        let Some(Tok::Num(n)) = self.peek() else {
            return self.err("expected a number");
        };
        let n = *n;
        self.i += 1;
        if let Some(Tok::Ident(unit)) = self.peek()
            && let (unit, None | Some(NameLabel::Unit)) = NameLabel::split(unit)
            && is_affine_unit(unit)
        {
            let unit = unit.to_string();
            self.i += 1;
            return Ok(Expr::AffineQuantity { value: n, unit });
        }
        Ok(Expr::Number(n))
    }

    fn atom_ident(&mut self, name: &str) -> Result<Expr, ParseError> {
        if !self.eat_op('(') {
            return Ok(Expr::Ident(name.to_string()));
        }
        let builtin = match NameLabel::split(name) {
            (base, Some(NameLabel::Function | NameLabel::Keyword)) => base,
            _ => name,
        };
        if let Some(expr) = self.parse_special_call(builtin)? {
            return Ok(expr);
        }
        let args = self.parse_call_args()?;
        // A word of the language, such as `if`, is never a definition.
        let name = if NameLabel::of(name) == Some(NameLabel::Keyword) {
            builtin
        } else {
            name
        };
        Ok(Expr::Call {
            name: name.to_string(),
            args,
        })
    }

    fn atom_symbol(&mut self, sym: char) -> Result<Expr, ParseError> {
        match sym {
            '∫' | '∏' | '∇' => {
                if !self.eat_op('(') {
                    return self.err(format!("expected '(' after {sym:?} calculus operator"));
                }
                let special_name = match sym {
                    '∫' => "∫",
                    '∏' => "prod",
                    '∇' => "grad",
                    _ => unreachable!(),
                };
                match self.parse_special_call(special_name)? {
                    Some(expr) => Ok(expr),
                    None => self.err(format!("unsupported calculus operator {sym:?}")),
                }
            }
            '∑' => {
                if self.eat_op('(') {
                    match self.parse_special_call("sum")? {
                        Some(expr) => Ok(expr),
                        None => self.err("unsupported summation operator"),
                    }
                } else {
                    Ok(Expr::vector_sum(self.unary()?))
                }
            }
            _ => self.err("unexpected symbol"),
        }
    }

    fn parse_paren(&mut self) -> Result<Expr, ParseError> {
        let e = self.expr()?;
        if !self.eat_op(')') {
            return self.err("expected ')'");
        }
        Ok(e)
    }
}

fn matching_paren(toks: &[(usize, Tok<'_>)]) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, (_, tok)) in toks.iter().enumerate().skip(1) {
        match tok {
            Tok::Op('(') => depth += 1,
            Tok::Op(')') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

/// Detect a function-definition header `name '(' params ')' ':='`.
///
/// Returns `(name, params, index_after_define)` when the token stream starts
/// with a well-formed header. If the leading tokens look like a call followed
/// by something other than `:=` (for example `f(x) =`), returns `None` so the
/// regular expression parser handles it. Malformed headers that do end in
/// `:=` produce a `ParseError` instead of a confusing expression error.
fn try_function_header(
    toks: &[(usize, Tok<'_>)],
) -> Result<Option<(String, Vec<String>, usize)>, ParseError> {
    let Some((_, Tok::Ident(name))) = toks.first() else {
        return Ok(None);
    };
    // `matcol(M, j) := …` defines a column of `M`.
    if *name == operator_names::MATRIX_COL || !matches!(toks.get(1), Some((_, Tok::Op('(')))) {
        return Ok(None);
    }
    let Some(close) = matching_paren(toks) else {
        return Ok(None);
    };
    if !matches!(toks.get(close + 1), Some((_, Tok::Define))) {
        return Ok(None);
    }
    let name_pos = toks[0].0;
    if is_reserved_name(name) {
        return Err(ParseError {
            pos: name_pos,
            message: format!("reserved name cannot be used as a function name: {name}"),
        });
    }
    let inner = &toks[2..close];
    let mut params: Vec<String> = Vec::new();
    let mut idx = 0;
    while idx < inner.len() {
        let (pos, tok) = &inner[idx];
        let Tok::Ident(param) = tok else {
            return Err(ParseError {
                pos: *pos,
                message: "function parameters must be identifiers".into(),
            });
        };
        if is_reserved_name(param) {
            return Err(ParseError {
                pos: *pos,
                message: format!("reserved name cannot be used as a parameter: {param}"),
            });
        }
        if params.iter().any(|seen| seen == param) {
            return Err(ParseError {
                pos: *pos,
                message: format!("duplicate parameter name: {param}"),
            });
        }
        params.push((*param).to_string());
        idx += 1;
        if idx == inner.len() {
            break;
        }
        match &inner[idx].1 {
            Tok::Op(',') => {
                idx += 1;
                if idx == inner.len() {
                    return Err(ParseError {
                        pos: inner[idx - 1].0,
                        message: "expected a parameter after ','".into(),
                    });
                }
            }
            _ => {
                return Err(ParseError {
                    pos: inner[idx].0,
                    message: "expected ',' between function parameters".into(),
                });
            }
        }
    }
    Ok(Some((name.to_string(), params, close + 2)))
}

/// Modifiers of symbolic keywords that are set to a value.
fn is_symbolic_setting(name: &str) -> bool {
    matches!(
        name,
        "coeff" | "domain" | "func" | "generated" | "nfact" | "ofact" | "power"
    )
}

fn is_symbolic_function_keyword(name: &str) -> bool {
    matches!(
        name,
        "simplify"
            | "expand"
            | "factor"
            | "collect"
            | "coeffs"
            | "substitute"
            | "parfrac"
            | "combine"
            | "float"
            | "explicit"
            | "assume"
            | "solve"
            | "diff"
            | "differentiate"
            | "integrate"
            | "int"
            | "series"
            | "limit"
            | "rewrite"
            | "confrac"
            | "laplace"
            | "invlaplace"
            | "fourier"
            | "invfourier"
            | "ztrans"
            | "invztrans"
    )
}

/// Parse one math region.
pub fn parse_statement(src: &str) -> Result<Statement, ParseError> {
    parse_tokens(src).map_err(|error| ParseError {
        // Tokens carry byte offsets; callers are given character offsets.
        pos: src[..error.pos].chars().count(),
        message: error.message,
    })
}

fn parse_tokens(src: &str) -> Result<Statement, ParseError> {
    let toks = lex(src)?;
    let end = src.len();
    if let Some((name, params, after_define)) = try_function_header(&toks)? {
        let mut p = Parser::new(toks, end);
        p.i = after_define;
        let body = p.expr()?;
        return p.finish_statement(Statement::DefineFunction { name, params, body });
    }
    let mut p = Parser::new(toks, end);

    if let (Some(Tok::Ident(name)), Some(define @ (Tok::Define | Tok::GlobalDefine))) =
        (p.toks.first().map(|t| &t.1), p.toks.get(1).map(|t| &t.1))
    {
        let name = (*name).to_string();
        let global = *define == Tok::GlobalDefine;
        p.i = 2;
        let expr = p.expr()?;
        return p.finish_statement(if global {
            Statement::GlobalDefine { name, expr }
        } else {
            Statement::Define { name, expr }
        });
    }

    let expr = p.expr()?;
    if valid_destructure_target(&expr)
        && let Some(define @ (Tok::Define | Tok::GlobalDefine)) = p.peek().copied()
    {
        p.i += 1;
        let target = expr;
        let expr = p.expr()?;
        let statement = if define == Tok::GlobalDefine {
            Statement::GlobalDefineDestructure { target, expr }
        } else {
            Statement::DefineDestructure { target, expr }
        };
        return p.finish_statement(statement);
    }
    if expr.element_target().is_some() && p.eat_tok(&Tok::Define) {
        let (target, expr) = (expr, p.expr()?);
        return p.finish_statement(Statement::DefineElements { target, expr });
    }
    if p.peek() != Some(&Tok::SymbolicArrow) {
        p.eat_op('=');
    }
    p.finish_statement(Statement::Evaluate(expr))
}

/// Whether `expr` is a matrix or vector of valid destructuring targets.
fn valid_destructure_target(expr: &Expr) -> bool {
    expr.destructure_entries().is_some_and(|entries| {
        entries.iter().all(|entry| match entry {
            Expr::Ident(name) => is_valid_identifier(name) && !is_reserved_name(name),
            Expr::Index { target, indices } => {
                matches!(target.as_ref(), Expr::Ident(name)
                    if is_valid_identifier(name) && !is_reserved_name(name))
                    && matches!(indices.len(), 1 | 2)
            }
            _ => false,
        })
    })
}

impl Parser<'_> {
    /// Parse the optional `→ keywords [= [unit]]` behind a statement, or the
    /// `= [unit]` behind a definition.
    fn finish_statement(&mut self, mut base: Statement) -> Result<Statement, ParseError> {
        let mut chain = None;
        if self.eat_tok(&Tok::SymbolicArrow) {
            let (mut keywords, hide_lhs, hide_keywords) = self.parse_symbolic_tail()?;
            // `expand(x) →` names its keyword in function form.
            if keywords.is_empty()
                && let Expr::Call { name, args } = base.expr()
                && is_symbolic_function_keyword(name)
                && let Some((first, rest)) = args.split_first()
            {
                keywords.push(SymbolicKeyword {
                    name: name.clone(),
                    arguments: rest.to_vec(),
                });
                base = base.base_with_expr(first.clone());
            }
            let numeric = if self.eat_op('=') {
                let unit = self.peek().is_some().then(|| self.expr()).transpose()?;
                Some(NumericEval { unit })
            } else {
                None
            };
            let symbolic = SymbolicSpec {
                keywords,
                hide_lhs,
                hide_keywords,
            };
            chain = Some((symbolic, numeric));
        }
        // `a := 2 + 3 = mm` shows the value it defines.
        let shows_value = chain.is_none()
            && matches!(
                base,
                Statement::Define { .. }
                    | Statement::GlobalDefine { .. }
                    | Statement::DefineElements { .. }
                    | Statement::DefineDestructure { .. }
                    | Statement::GlobalDefineDestructure { .. }
            )
            && self.eat_op('=');
        if shows_value {
            let unit = self.peek().is_some().then(|| self.expr()).transpose()?;
            if unit.as_ref().is_some_and(|unit| unit_text(unit).is_none()) {
                return self.err("expected a unit behind the equals sign");
            }
            base = base.with_shown_value(NumericEval { unit });
        }
        if self.i != self.toks.len() {
            return self.err("unexpected input after expression");
        }
        Ok(match chain {
            Some((symbolic, numeric)) => base.with_symbolic(symbolic, numeric),
            None => base,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{Environment, FormatOptions, Number, Value, format_value};

    fn run_quantity(lines: &[&str]) -> f64 {
        let mut env = Environment::new();
        let mut last = None;
        for l in lines {
            last = Some(
                env.exec_quantity(&parse_statement(l).unwrap())
                    .unwrap()
                    .value,
            );
        }
        last.unwrap()
    }

    fn run_value(lines: &[&str]) -> Value {
        let mut env = Environment::new();
        let mut last = None;
        for l in lines {
            last = Some(env.exec(&parse_statement(l).unwrap()).unwrap());
        }
        last.unwrap()
    }

    fn formatted(line: &str) -> String {
        format_value(&run_value(&[line]), &FormatOptions::default())
    }

    #[test]
    fn precedence() {
        assert_eq!(run_quantity(&["1 + 2 * 3 ^ 2 ="]), 19.0);
        assert_eq!(formatted("2 ^ 3 ^ 2 ="), "512");
    }

    #[test]
    fn definitions_and_units() {
        let v = run_quantity(&["m1 := 2 kg", "a := 3 m/s^2", "m1 * a ="]);
        assert_eq!(v, 6.0);
    }

    #[test]
    fn reports_errors() {
        assert!(parse_statement("1 + ").is_err());
        assert!(parse_statement("(1").is_err());
        assert!(parse_statement("1e999").is_err());
        assert!(parse_statement("\"unterminated").is_err());
    }

    #[test]
    fn builtin_functions_and_constants() {
        assert!((run_quantity(&["sin(pi / 2) ="]) - 1.0).abs() < 1e-12);
        assert!((run_quantity(&["atan2(1, 1) ="]) - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        assert_eq!(run_quantity(&["sqrt(16) ="]), 4.0);
        assert!((run_quantity(&["ln(e) ="]) - 1.0).abs() < 1e-12);
        assert!((run_quantity(&["2 * cos(0) + max(1, 5, 3) ="]) - 7.0).abs() < 1e-12);
    }

    #[test]
    fn sqrt_halves_unit_dimensions() {
        let mut env = Environment::new();
        let area = env.exec(&parse_statement("A := 9 m^2").unwrap()).unwrap();
        let Value::Quantity(area) = area else {
            panic!("expected quantity");
        };
        assert_eq!(area.value, Number::Real(9.0));
        let len = env
            .eval_quantity(&match parse_statement("sqrt(A)").unwrap() {
                Statement::Evaluate(expr) => expr,
                _ => panic!("expected evaluation"),
            })
            .unwrap();
        assert_eq!(len.value, 3.0);
        assert_eq!(len.dim.to_string(), "m");
        let fractional = env
            .eval(&match parse_statement("sqrt(1 m)").unwrap() {
                Statement::Evaluate(expr) => expr,
                _ => panic!("expected evaluation"),
            })
            .unwrap();
        let Value::Quantity(fractional) = fractional else {
            panic!("expected fractional quantity");
        };
        assert_eq!(fractional.dim.to_string(), "m^0.5");
    }

    #[test]
    fn complex_literals_and_builtins() {
        assert_eq!(formatted("3 + 4i ="), "3 + 4i");
        assert_eq!(formatted("2i ="), "2i");
        assert_eq!(formatted("-j ="), "-i");
        assert_eq!(formatted("(3 + 4i)^2 ="), "-7 + 24i");
        assert_eq!(formatted("re(3 + 4i) ="), "3");
        assert_eq!(formatted("im(3 + 4i) ="), "4");
        assert_eq!(formatted("abs(3 + 4i) ="), "5");
        assert_eq!(formatted("conj(3 + 4i) ="), "3 - 4i");
        assert_eq!(formatted("conjugate(3 + 4i) ="), "3 - 4i");
        assert_eq!(formatted("sqrt(-1) ="), "i");
        assert_eq!(formatted("ln(-1) ="), "3.14159265359i");
        let polar = run_value(&["polar(5, pi / 2) ="]);
        let Value::Number(Number::Complex(c)) = polar else {
            panic!("expected complex");
        };
        assert!(c.re.abs() < 1e-12);
        assert!((c.im - 5.0).abs() < 1e-12);
        let ohm = run_value(&["(3 + 4i) Ω ="]);
        assert_eq!(format_value(&ohm, &FormatOptions::default()), "(3 + 4i) Ω");
        assert_eq!(formatted("abs((3 + 4i) Ω) ="), "5 Ω");
    }

    #[test]
    fn bool_string_comparison_and_lazy_if() {
        assert_eq!(formatted("3 > 2 ="), "true");
        assert_eq!(formatted("1 m == 100 cm ="), "true");
        assert_eq!(formatted("true && !false ="), "true");
        assert_eq!(formatted("false || true ="), "true");
        assert_eq!(
            format_value(
                &run_value(&["s := \"hello\"", "s + \" world\" ="]),
                &FormatOptions::default()
            ),
            "\"hello world\""
        );
        assert_eq!(formatted("if(1 < 2, 10, 1 / 0) ="), "10");
        assert_eq!(formatted("if(2 < 1, 1 / 0, 20) ="), "20");
        let mut env = Environment::new();
        assert!(env.exec(&parse_statement("1 m < 1 s =").unwrap()).is_err());
    }

    #[test]
    fn affine_temperature_syntax_and_units() {
        assert_eq!(formatted("20 °C ="), "20 °C");
        assert_eq!(formatted("68 °F ="), "68 °F");
        assert_eq!(formatted("20 degC ="), "20 degC");
        assert_eq!(formatted("68 degF ="), "68 degF");
        assert_eq!(formatted("to_unit(293.15 K, \"°C\") ="), "20 °C");
        assert_eq!(formatted("to_unit(32 °F, \"°C\") ="), "0 °C");
        assert_eq!(formatted("to_unit(0 K, \"°C\") ="), "-273.15 °C");
        assert_eq!(formatted("20 °C + 5 K ="), "25 °C");
        assert_eq!(formatted("20 °C - 10 °C ="), "10 K");
        assert_eq!(formatted("-20 °C ="), "-20 °C");
        let mut env = Environment::new();
        assert!(env.exec(&parse_statement("20 °C * 2 =").unwrap()).is_err());
        assert!(
            env.exec(&parse_statement("to_unit(-500 K, \"°C\") =").unwrap())
                .is_err()
        );
        assert!(env.exec(&parse_statement("°C =").unwrap()).is_err());
    }

    #[test]
    fn scientific_literals_and_degrees() {
        let mut env = Environment::new();
        assert!(env.exec(&parse_statement("1e308 * 10 =").unwrap()).is_err());
        assert_eq!(formatted("2e3 ="), "2000");
        assert!((run_quantity(&["sin(90 deg) ="]) - 1.0).abs() < 1e-12);
    }
}
