//! Parses linear text input (e.g. `F := 3 kg * 9.81 m/s^2`) into the core AST.
//!
//! Grammar (precedence low → high):
//! ```text
//! statement  := ident ":=" expr
//!             | ident "(" [param ("," param)*] ")" ":=" expr
//!             | expr ["="]
//! expr       := logical_or
//! logical_or := logical_and ("||" logical_and)*
//! logical_and := comparison ("&&" comparison)*
//! comparison := range (("==" | "!=" | "<" | "<=" | ">" | ">=") range)*
//! range      := additive [".." additive]
//!             | additive "," additive ".." additive
//! additive   := term (("+" | "-") term)*
//! term       := unary (("*" | "/" | <implicit>) unary)*
//! unary      := "-" unary | "!" unary | postfix ["^" unary]
//! postfix    := atom ("[" expr ("," expr)* "]")*
//! atom       := number [affine-unit] | string | bool
//!             | ident ["(" [expr ("," expr)*] ")"]
//!             | "[" [expr ("," expr)* (";" expr ("," expr)*)*] "]"
//!             | "(" expr ")"
//! ```
//! Array literals use `[a, b, c]` for vectors and `[a, b; c, d]` for
//! matrices (row-major, `;` between rows). The `a, b .. c` range form uses
//! backtracking so comma-separated call arguments stay unambiguous:
//! `sum(0, 2..10)` is one range argument while `f(1, 2, 3)` has three
//! arguments.
//! Juxtaposition (`3 kg`, `4i`) is implicit multiplication, as in Mathcad.
//! `i`/`j` are ordinary identifiers resolved as complex constants by core;
//! affine literals such as `20 °C` are recognised at atom level when the unit
//! symbol resolves to an affine temperature scale. Unit symbols may contain
//! Unicode characters (for example `°C` or `Ω`).
//!
//! Function definitions use `f(x, y) := expr`. Parameters must be unique
//! identifiers and cannot be reserved language names; the parameter list may
//! be empty (`f() := expr`). Definition bodies are single expressions (local
//! `:=` blocks and lambdas are deferred, see RFC 0001).

use std::collections::HashSet;
use std::fmt;

use mathcrab_core::{
    BinOp, CompareOp, Expr, LogicalOp, Statement, is_affine_unit, is_reserved_name,
};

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

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Str(String),
    Bool(bool),
    Op(char),
    Define,
    Compare(CompareOp),
    And,
    Or,
    Not,
    DotDot,
}

fn lex_string(chars: &[char], start: usize) -> Result<(String, usize), ParseError> {
    let mut out = String::new();
    let mut i = start + 1;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if c == '"' {
            return Ok((out, i));
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        if i >= chars.len() {
            break;
        }
        let escape = chars[i];
        i += 1;
        match escape {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            'u' => {
                if chars.get(i) != Some(&'{') {
                    return Err(ParseError {
                        pos: i,
                        message: "expected '{' after \\u".into(),
                    });
                }
                i += 1;
                let hex_start = i;
                while i < chars.len() && chars[i] != '}' {
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(ParseError {
                        pos: start,
                        message: "unterminated string literal".into(),
                    });
                }
                let hex: String = chars[hex_start..i].iter().collect();
                i += 1;
                let code = u32::from_str_radix(&hex, 16).map_err(|_| ParseError {
                    pos: hex_start,
                    message: format!("bad unicode escape {hex:?}"),
                })?;
                let decoded = char::from_u32(code).ok_or_else(|| ParseError {
                    pos: hex_start,
                    message: format!("invalid unicode scalar U+{code:04X}"),
                })?;
                out.push(decoded);
            }
            other => {
                return Err(ParseError {
                    pos: i - 1,
                    message: format!("unknown escape sequence \\{other}"),
                });
            }
        }
    }
    Err(ParseError {
        pos: start,
        message: "unterminated string literal".into(),
    })
}

fn lex(src: &str) -> Result<Vec<(usize, Tok)>, ParseError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit()
            || (c == '.' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()))
        {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i < chars.len() && chars[i] == '.' && !(i + 1 < chars.len() && chars[i + 1] == '.') {
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let mut j = i + 1;
                if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                    j += 1;
                }
                let digits_start = j;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if j == digits_start {
                    return Err(ParseError {
                        pos: start,
                        message: "incomplete exponent in number literal".into(),
                    });
                }
                i = j;
            }
            let s: String = chars[start..i].iter().collect();
            let n: f64 = s.parse().map_err(|_| ParseError {
                pos: start,
                message: format!("bad number {s:?}"),
            })?;
            if !n.is_finite() {
                return Err(ParseError {
                    pos: start,
                    message: format!("number is not finite: {s}"),
                });
            }
            out.push((start, Tok::Num(n)));
        } else if c.is_alphabetic() || c == '_' || c == '°' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '°')
            {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            let tok = match s.as_str() {
                "true" => Tok::Bool(true),
                "false" => Tok::Bool(false),
                _ => Tok::Ident(s),
            };
            out.push((start, tok));
        } else if c == '"' {
            let (value, next) = lex_string(&chars, i)?;
            out.push((i, Tok::Str(value)));
            i = next;
        } else if c == ':' && chars.get(i + 1) == Some(&'=') {
            out.push((i, Tok::Define));
            i += 2;
        } else if c == '=' {
            if chars.get(i + 1) == Some(&'=') {
                out.push((i, Tok::Compare(CompareOp::Eq)));
                i += 2;
            } else {
                out.push((i, Tok::Op('=')));
                i += 1;
            }
        } else if c == '!' {
            if chars.get(i + 1) == Some(&'=') {
                out.push((i, Tok::Compare(CompareOp::Ne)));
                i += 2;
            } else {
                out.push((i, Tok::Not));
                i += 1;
            }
        } else if c == '<' {
            if chars.get(i + 1) == Some(&'=') {
                out.push((i, Tok::Compare(CompareOp::Le)));
                i += 2;
            } else {
                out.push((i, Tok::Compare(CompareOp::Lt)));
                i += 1;
            }
        } else if c == '>' {
            if chars.get(i + 1) == Some(&'=') {
                out.push((i, Tok::Compare(CompareOp::Ge)));
                i += 2;
            } else {
                out.push((i, Tok::Compare(CompareOp::Gt)));
                i += 1;
            }
        } else if c == '&' && chars.get(i + 1) == Some(&'&') {
            out.push((i, Tok::And));
            i += 2;
        } else if c == '|' && chars.get(i + 1) == Some(&'|') {
            out.push((i, Tok::Or));
            i += 2;
        } else if c == '.' && chars.get(i + 1) == Some(&'.') {
            out.push((i, Tok::DotDot));
            i += 2;
        } else if "+-*/^(),[];".contains(c) {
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

    fn eat_tok(&mut self, tok: &Tok) -> bool {
        if self.peek() == Some(tok) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self) -> Result<Expr, ParseError> {
        self.logical_or()
    }

    fn logical_or(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.logical_and()?;
        while self.eat_tok(&Tok::Or) {
            let rhs = self.logical_and()?;
            lhs = Expr::Logical {
                op: LogicalOp::Or,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn logical_and(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.comparison()?;
        while self.eat_tok(&Tok::And) {
            let rhs = self.comparison()?;
            lhs = Expr::Logical {
                op: LogicalOp::And,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn comparison(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.range()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Compare(op)) => *op,
                _ => return Ok(lhs),
            };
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
        if self.peek() == Some(&Tok::Op(',')) {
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

    fn additive(&mut self) -> Result<Expr, ParseError> {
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
        if self.eat_op('-') {
            let inner = self.unary()?;
            return match inner {
                Expr::AffineQuantity { value, unit } => Ok(Expr::AffineQuantity {
                    value: -value,
                    unit,
                }),
                other => Ok(Expr::Neg(Box::new(other))),
            };
        }
        if self.eat_tok(&Tok::Not) {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        let base = self.postfix()?;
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

    fn postfix(&mut self) -> Result<Expr, ParseError> {
        let mut target = self.atom()?;
        while self.eat_op('[') {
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
            target = Expr::Index {
                target: Box::new(target),
                indices,
            };
        }
        Ok(target)
    }

    fn array_literal(&mut self) -> Result<Expr, ParseError> {
        if self.eat_op(']') {
            return Ok(Expr::Vector(Vec::new()));
        }
        let mut rows: Vec<Vec<Expr>> = vec![Vec::new()];
        loop {
            let element = self.expr()?;
            if let Some(row) = rows.last_mut() {
                row.push(element);
            }
            if self.eat_op(',') {
                continue;
            }
            if self.eat_op(';') {
                rows.push(Vec::new());
                continue;
            }
            if self.eat_op(']') {
                break;
            }
            return self.err("expected ',', ';' or ']' in array literal");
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

    fn atom(&mut self) -> Result<Expr, ParseError> {
        match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.i += 1;
                if let Some(Tok::Ident(unit)) = self.peek().cloned()
                    && is_affine_unit(&unit)
                {
                    self.i += 1;
                    return Ok(Expr::AffineQuantity { value: n, unit });
                }
                Ok(Expr::Number(n))
            }
            Some(Tok::Bool(flag)) => {
                self.i += 1;
                Ok(Expr::Bool(flag))
            }
            Some(Tok::Str(text)) => {
                self.i += 1;
                Ok(Expr::String(text))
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
            Some(Tok::Op('[')) => {
                self.i += 1;
                self.array_literal()
            }
            Some(Tok::Op('(')) => {
                self.i += 1;
                let e = self.expr()?;
                if !self.eat_op(')') {
                    return self.err("expected ')'");
                }
                Ok(e)
            }
            _ => self.err("expected a number, literal, name, '[' or '('"),
        }
    }
}

fn matching_paren(toks: &[(usize, Tok)]) -> Option<usize> {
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
    toks: &[(usize, Tok)],
) -> Result<Option<(String, Vec<String>, usize)>, ParseError> {
    let Some((_, Tok::Ident(name))) = toks.first() else {
        return Ok(None);
    };
    if !matches!(toks.get(1), Some((_, Tok::Op('(')))) {
        return Ok(None);
    }
    let Some(close) = matching_paren(toks) else {
        return Ok(None);
    };
    if !matches!(toks.get(close + 1), Some((_, Tok::Define))) {
        return Ok(None);
    }
    let name = name.clone();
    let name_pos = toks[0].0;
    if is_reserved_name(&name) {
        return Err(ParseError {
            pos: name_pos,
            message: format!("reserved name cannot be used as a function name: {name}"),
        });
    }
    let inner = &toks[2..close];
    let mut params = Vec::new();
    let mut seen = HashSet::new();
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
        if !seen.insert(param.clone()) {
            return Err(ParseError {
                pos: *pos,
                message: format!("duplicate parameter name: {param}"),
            });
        }
        params.push(param.clone());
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
    Ok(Some((name, params, close + 2)))
}

/// Parse one math region.
pub fn parse_statement(src: &str) -> Result<Statement, ParseError> {
    let toks = lex(src)?;
    let end = src.chars().count();
    if let Some((name, params, after_define)) = try_function_header(&toks)? {
        let mut p = Parser {
            toks,
            i: after_define,
            end,
        };
        let body = p.expr()?;
        if p.i != p.toks.len() {
            return p.err("unexpected input after expression");
        }
        return Ok(Statement::DefineFunction { name, params, body });
    }
    let mut p = Parser { toks, i: 0, end };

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
        assert!(env.exec(&parse_statement("sqrt(1 m) =").unwrap()).is_err());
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

    #[test]
    fn incomplete_exponents_are_rejected() {
        for src in ["1e", "1E", "1.5e", "2e+", "2e-", "1efoo"] {
            let err = parse_statement(src).unwrap_err();
            assert!(
                err.message.contains("incomplete exponent"),
                "{src:?}: {err}"
            );
        }
        assert_eq!(
            parse_statement("2e3").unwrap(),
            Statement::Evaluate(Expr::Number(2000.0))
        );
        assert!(parse_statement("2 e").is_ok());
        assert!(parse_statement("2 E").is_ok());
    }

    #[test]
    fn unicode_end_positions_use_char_offsets() {
        let err = parse_statement("α +").unwrap_err();
        assert_eq!(err.pos, 3, "{err}");
        let err = parse_statement("(α").unwrap_err();
        assert_eq!(err.pos, 2, "{err}");
        let err = parse_statement("α + @").unwrap_err();
        assert_eq!(err.pos, 4, "{err}");
    }
}
