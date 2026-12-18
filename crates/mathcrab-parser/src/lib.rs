//! Parses linear text input (e.g. `F := 3 kg * 9.81 m/s^2`) into the core AST.
//!
//! Grammar (precedence low → high):
//! ```text
//! statement := ident ":=" expr | expr ["="]
//! expr      := term (("+" | "-") term)*
//! term      := unary (("*" | "/" | <implicit>) unary)*
//! unary     := "-" unary | power
//! power     := atom ["^" unary]
//! atom      := number | ident ["(" [expr ("," expr)*] ")"] | "(" expr ")"
//! ```
//! Juxtaposition (`3 kg`) is implicit multiplication, as in Mathcad.

use std::fmt;

use mathcrab_core::{BinOp, Expr, Statement};

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub pos: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "parse error at {}: {}", self.pos, self.message)
    }
}

impl std::error::Error for ParseError {}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(char),
    Define,
}

fn lex(src: &str) -> Result<Vec<(usize, Tok)>, ParseError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            let n = s.parse().map_err(|_| ParseError {
                pos: start,
                message: format!("bad number {s:?}"),
            })?;
            out.push((start, Tok::Num(n)));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push((start, Tok::Ident(chars[start..i].iter().collect())));
        } else if c == ':' && chars.get(i + 1) == Some(&'=') {
            out.push((i, Tok::Define));
            i += 2;
        } else if "+-*/^(),=".contains(c) {
            out.push((i, Tok::Op(c)));
            i += 1;
        } else {
            return Err(ParseError {
                pos: i,
                message: format!("unexpected character {c:?}"),
            });
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<(usize, Tok)>,
    i: usize,
    end: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|(_, t)| t)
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
    fn eat_op(&mut self, c: char) -> bool {
        if self.peek() == Some(&Tok::Op(c)) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.term()?;
        loop {
            let op = if self.eat_op('+') {
                BinOp::Add
            } else if self.eat_op('-') {
                BinOp::Sub
            } else {
                return Ok(lhs);
            };
            let rhs = self.term()?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
    }

    fn term(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.unary()?;
        loop {
            let op = if self.eat_op('*') {
                BinOp::Mul
            } else if self.eat_op('/') {
                BinOp::Div
            } else if matches!(
                self.peek(),
                Some(Tok::Num(_) | Tok::Ident(_) | Tok::Op('('))
            ) {
                BinOp::Mul // implicit multiplication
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
        if self.eat_op('-') {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        let base = self.atom()?;
        if self.eat_op('^') {
            let exp = self.unary()?;
            return Ok(Expr::Binary {
                op: BinOp::Pow,
                lhs: Box::new(base),
                rhs: Box::new(exp),
            });
        }
        Ok(base)
    }

    fn atom(&mut self) -> Result<Expr, ParseError> {
        match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(Expr::Number(n))
            }
            Some(Tok::Ident(s)) => {
                self.i += 1;
                if !self.eat_op('(') {
                    return Ok(Expr::Ident(s));
                }
                let mut args = Vec::new();
                if self.eat_op(')') {
                    return Ok(Expr::Call { name: s, args });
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
                Ok(Expr::Call { name: s, args })
            }
            Some(Tok::Op('(')) => {
                self.i += 1;
                let e = self.expr()?;
                if !self.eat_op(')') {
                    return self.err("expected ')'");
                }
                Ok(e)
            }
            _ => self.err("expected a number, name or '('"),
        }
    }
}

/// Parse one math region.
pub fn parse_statement(src: &str) -> Result<Statement, ParseError> {
    let toks = lex(src)?;
    let mut p = Parser {
        toks,
        i: 0,
        end: src.len(),
    };

    if let (Some(Tok::Ident(name)), Some(Tok::Define)) =
        (p.toks.first().map(|t| &t.1), p.toks.get(1).map(|t| &t.1))
    {
        let name = name.clone();
        p.i = 2;
        let expr = p.expr()?;
        if p.i != p.toks.len() {
            return p.err("unexpected input after expression");
        }
        return Ok(Statement::Define { name, expr });
    }

    let expr = p.expr()?;
    p.eat_op('=');
    if p.i != p.toks.len() {
        return p.err("unexpected input after expression");
    }
    Ok(Statement::Evaluate(expr))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::Environment;

    fn run(lines: &[&str]) -> f64 {
        let mut env = Environment::new();
        let mut last = None;
        for l in lines {
            last = Some(env.exec(&parse_statement(l).unwrap()).unwrap());
        }
        last.unwrap().value
    }

    #[test]
    fn precedence() {
        assert_eq!(run(&["1 + 2 * 3 ^ 2 ="]), 19.0);
    }

    #[test]
    fn definitions_and_units() {
        let v = run(&["m1 := 2 kg", "a := 3 m/s^2", "m1 * a ="]);
        assert_eq!(v, 6.0);
    }

    #[test]
    fn reports_errors() {
        assert!(parse_statement("1 + ").is_err());
        assert!(parse_statement("(1").is_err());
    }

    #[test]
    fn builtin_functions_and_constants() {
        assert!((run(&["sin(pi / 2) ="]) - 1.0).abs() < 1e-12);
        assert!((run(&["atan2(1, 1) ="]) - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        assert_eq!(run(&["sqrt(16) ="]), 4.0);
        assert!((run(&["ln(e) ="]) - 1.0).abs() < 1e-12);
        assert!((run(&["2 * cos(0) + max(1, 5, 3) ="]) - 7.0).abs() < 1e-12);
    }

    #[test]
    fn sqrt_halves_unit_dimensions() {
        let mut env = Environment::new();
        let area = env.exec(&parse_statement("A := 9 m^2").unwrap()).unwrap();
        assert_eq!(area.value, 9.0);
        let len = env.exec(&parse_statement("sqrt(A) =").unwrap()).unwrap();
        assert_eq!(len.value, 3.0);
        assert_eq!(len.dim.to_string(), "m");
        assert!(env.exec(&parse_statement("sqrt(1 m) =").unwrap()).is_err());
    }
}
