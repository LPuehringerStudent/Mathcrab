//! Canonical parser for expressions, commands and symbolic keywords.

use mathcrab_units::UNIT_MARK;

use crate::assume::parse_assumption_predicates;
use crate::canonical::normalize_budgeted_cancel;
use crate::command::{CombineKind, LimitDirection, SymbolicCommand};
use crate::error::{CancelFlag, LimitKind, NoCancel, SymbolicBudget, SymbolicError, checkpoint};
use crate::exact::{ApproxF64, ExactRational};
use crate::expr::{BuiltinFunction, Constant, Equation, Symbol, SymbolicExpr, SymbolicFunction};
use crate::solve::SolveModifier;
use crate::transform::{RewriteTarget, TransformKind};
use crate::units_bridge::parse_unit_literal;

#[derive(Debug, Clone, PartialEq)]
enum TokenKind {
    Number(String),
    Ident(String),
    StringLit(String),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Equal,
    EqEq,
    NotEq,
    Gt,
    Gte,
    Lt,
    Lte,
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    pos: usize,
}

fn lex(
    input: &str,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<Vec<Token>, SymbolicError> {
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    let bytes = input.as_bytes();
    loop {
        checkpoint(cancel)?;
        while pos < bytes.len() {
            let ch = input[pos..].chars().next().unwrap_or('\0');
            if ch.is_whitespace() {
                pos += ch.len_utf8();
            } else {
                break;
            }
        }
        if pos >= bytes.len() {
            tokens.push(Token {
                kind: TokenKind::Eof,
                pos,
            });
            return Ok(tokens);
        }
        let start = pos;
        let ch = input[pos..].chars().next().unwrap_or('\0');
        if ch.is_ascii_digit()
            || (ch == '.' && pos + 1 < bytes.len() && bytes[pos + 1].is_ascii_digit())
        {
            let mut text = String::new();
            let mut seen_dot = false;
            while pos < bytes.len() {
                let current = input[pos..].chars().next().unwrap_or('\0');
                if current.is_ascii_digit() {
                    text.push(current);
                    pos += 1;
                } else if current == '.' && !seen_dot {
                    seen_dot = true;
                    text.push(current);
                    pos += 1;
                } else {
                    break;
                }
            }
            if pos < bytes.len() && (bytes[pos] == b'e' || bytes[pos] == b'E') {
                let mut probe = pos + 1;
                if probe < bytes.len() && (bytes[probe] == b'+' || bytes[probe] == b'-') {
                    probe += 1;
                }
                let exp_start = probe;
                while probe < bytes.len() && bytes[probe].is_ascii_digit() {
                    probe += 1;
                }
                if probe > exp_start {
                    text.push_str(&input[pos..probe]);
                    pos = probe;
                }
            }
            if text.is_empty() || text == "." {
                return Err(SymbolicError::parse(start + 1, "invalid numeric literal"));
            }
            tokens.push(Token {
                kind: TokenKind::Number(text),
                pos: start,
            });
            continue;
        }
        if ch.is_alphabetic() || matches!(ch, '_' | '¤') {
            let mut text = String::new();
            while pos < bytes.len() {
                let current = input[pos..].chars().next().unwrap_or('\0');
                let dotted = current == '.'
                    && (input[pos + 1..].chars().next()).is_some_and(char::is_alphabetic);
                if dotted
                    || current.is_alphanumeric()
                    || matches!(current, '_' | '\'' | '′' | '¤')
                    || (current == '∞' && text.ends_with('_'))
                {
                    text.push(current);
                    pos += current.len_utf8();
                } else if current == UNIT_MARK {
                    text.push(current);
                    pos += current.len_utf8();
                    break;
                } else {
                    break;
                }
            }
            tokens.push(Token {
                kind: TokenKind::Ident(text),
                pos: start,
            });
            continue;
        }
        if ch == '"' {
            pos += 1;
            let mut text = String::new();
            let mut closed = false;
            while pos < bytes.len() {
                let current = input[pos..].chars().next().unwrap_or('\0');
                if current == '"' {
                    pos += 1;
                    closed = true;
                    break;
                }
                if current == '\\' {
                    pos += 1;
                    if pos >= bytes.len() {
                        return Err(SymbolicError::parse(
                            start + 1,
                            "unterminated string literal",
                        ));
                    }
                    let escaped = input[pos..].chars().next().unwrap_or('\0');
                    text.push(escaped);
                    pos += escaped.len_utf8();
                } else {
                    text.push(current);
                    pos += current.len_utf8();
                }
            }
            if !closed {
                return Err(SymbolicError::parse(
                    start + 1,
                    "unterminated string literal",
                ));
            }
            tokens.push(Token {
                kind: TokenKind::StringLit(text),
                pos: start,
            });
            continue;
        }
        let two = input.get(pos..pos + 2);
        let (kind, len) = match two {
            Some("==") => (TokenKind::EqEq, 2),
            Some("!=") => (TokenKind::NotEq, 2),
            Some(">=") => (TokenKind::Gte, 2),
            Some("<=") => (TokenKind::Lte, 2),
            _ => match ch {
                '+' => (TokenKind::Plus, 1),
                '-' => (TokenKind::Minus, 1),
                '*' => (TokenKind::Star, 1),
                '/' => (TokenKind::Slash, 1),
                '^' => (TokenKind::Caret, 1),
                '(' => (TokenKind::LParen, 1),
                ')' => (TokenKind::RParen, 1),
                '[' => (TokenKind::LBracket, 1),
                ']' => (TokenKind::RBracket, 1),
                ',' => (TokenKind::Comma, 1),
                '=' => (TokenKind::Equal, 1),
                '>' => (TokenKind::Gt, 1),
                '<' => (TokenKind::Lt, 1),
                _ => {
                    let _ = budget;
                    return Err(SymbolicError::parse(
                        start + 1,
                        format!("unexpected character '{ch}'"),
                    ));
                }
            },
        };
        tokens.push(Token { kind, pos: start });
        pos += len;
    }
}

fn validate_token_nesting(tokens: &[Token], budget: &SymbolicBudget) -> Result<(), SymbolicError> {
    let mut parentheses = 0usize;
    let mut caret_chain = 0usize;
    let mut unary_run = 0usize;
    for token in tokens {
        match token.kind {
            TokenKind::LParen | TokenKind::LBracket => {
                parentheses = parentheses.saturating_add(1);
                caret_chain = 0;
                unary_run = 0;
                if parentheses > budget.max_depth {
                    return Err(SymbolicError::LimitExceeded {
                        kind: LimitKind::Depth,
                        observed: parentheses as u64,
                        allowed: budget.max_depth as u64,
                    });
                }
            }
            TokenKind::RParen | TokenKind::RBracket | TokenKind::Comma => {
                parentheses = parentheses.saturating_sub(1);
                caret_chain = 0;
                unary_run = 0;
            }
            TokenKind::Plus | TokenKind::Minus => {
                unary_run = unary_run.saturating_add(1);
                if unary_run > budget.max_depth {
                    return Err(SymbolicError::LimitExceeded {
                        kind: LimitKind::Depth,
                        observed: unary_run as u64,
                        allowed: budget.max_depth as u64,
                    });
                }
            }
            TokenKind::Star | TokenKind::Slash => {
                caret_chain = 0;
                unary_run = 0;
            }
            TokenKind::Caret => {
                caret_chain = caret_chain.saturating_add(1);
                if caret_chain > budget.max_depth {
                    return Err(SymbolicError::LimitExceeded {
                        kind: LimitKind::Depth,
                        observed: caret_chain as u64,
                        allowed: budget.max_depth as u64,
                    });
                }
                unary_run = 0;
            }
            _ => {
                unary_run = 0;
            }
        }
    }
    Ok(())
}

struct Parser<'a> {
    input: &'a str,
    tokens: Vec<Token>,
    index: usize,
    budget: &'a SymbolicBudget,
    cancel: &'a dyn CancelFlag,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn new(
        input: &'a str,
        budget: &'a SymbolicBudget,
        cancel: &'a dyn CancelFlag,
    ) -> Result<Self, SymbolicError> {
        if input.len() > budget.max_input_bytes {
            return Err(SymbolicError::limit(
                LimitKind::InputBytes,
                input.len(),
                budget.max_input_bytes,
            ));
        }
        let tokens = lex(input, budget, cancel)?;
        validate_token_nesting(&tokens, budget)?;
        Ok(Self {
            input,
            tokens,
            index: 0,
            budget,
            cancel,
            nodes: 0,
        })
    }

    fn peek(&self) -> Token {
        self.tokens.get(self.index).cloned().unwrap_or(Token {
            kind: TokenKind::Eof,
            pos: self.input.len(),
        })
    }

    fn advance(&mut self) -> Token {
        let token = self.peek();
        if self.index < self.tokens.len() {
            self.index += 1;
        }
        token
    }

    fn error<T>(&self, token: &Token, message: impl Into<String>) -> Result<T, SymbolicError> {
        Err(SymbolicError::parse(token.pos + 1, message))
    }

    fn expect_punct(&mut self, expected: TokenKind, label: &str) -> Result<Token, SymbolicError> {
        let token = self.peek();
        if token.kind == expected {
            Ok(self.advance())
        } else {
            self.error(&token, format!("expected {label}"))
        }
    }

    fn check_depth(&self, depth: usize) -> Result<(), SymbolicError> {
        if depth > self.budget.max_depth {
            Err(SymbolicError::LimitExceeded {
                kind: LimitKind::Depth,
                observed: depth as u64,
                allowed: self.budget.max_depth as u64,
            })
        } else {
            Ok(())
        }
    }

    fn count_node(&mut self) -> Result<(), SymbolicError> {
        checkpoint(self.cancel)?;
        self.nodes = self.nodes.saturating_add(1);
        if self.nodes > self.budget.max_nodes {
            Err(SymbolicError::limit(
                LimitKind::Nodes,
                self.nodes,
                self.budget.max_nodes,
            ))
        } else {
            Ok(())
        }
    }

    fn negative_one(&self) -> Result<ExactRational, SymbolicError> {
        ExactRational::new_with_budget(-1, 1, self.budget)
    }

    fn negate_raw(&self, expr: SymbolicExpr) -> SymbolicExpr {
        let one = self.negative_one().unwrap_or(ExactRational::zero());
        SymbolicExpr::Mul(vec![SymbolicExpr::Exact(one), expr])
    }

    fn parse_full_expr(&mut self) -> Result<SymbolicExpr, SymbolicError> {
        let expr = self.parse_expr(1)?;
        match &self.peek().kind {
            TokenKind::Eof => Ok(expr),
            _ => {
                let token = self.peek();
                self.error(&token, "unexpected trailing tokens")
            }
        }
    }

    fn parse_expr(&mut self, depth: usize) -> Result<SymbolicExpr, SymbolicError> {
        self.parse_prec(depth, 0)
    }

    fn parse_prec(&mut self, depth: usize, min_prec: u8) -> Result<SymbolicExpr, SymbolicError> {
        self.check_depth(depth)?;
        checkpoint(self.cancel)?;
        let mut negative = false;
        loop {
            match self.peek().kind {
                TokenKind::Plus => {
                    self.advance();
                }
                TokenKind::Minus => {
                    self.advance();
                    negative = !negative;
                }
                _ => break,
            }
        }
        let mut lhs = self.parse_atom(depth)?;
        if self.peek().kind == TokenKind::Caret {
            self.advance();
            let exponent = self.parse_prec(depth + 1, 3)?;
            self.count_node()?;
            lhs = SymbolicExpr::Pow {
                base: Box::new(lhs),
                exponent: Box::new(exponent),
            };
        }
        if negative {
            self.count_node()?;
            lhs = self.negate_raw(lhs);
        }
        loop {
            enum BinaryOp {
                Add,
                Sub,
                Mul,
                Div,
            }
            let (precedence, op) = match self.peek().kind {
                TokenKind::Plus => (1u8, BinaryOp::Add),
                TokenKind::Minus => (1u8, BinaryOp::Sub),
                TokenKind::Star => (2u8, BinaryOp::Mul),
                TokenKind::Slash => (2u8, BinaryOp::Div),
                _ => break,
            };
            if precedence < min_prec {
                break;
            }
            self.advance();
            let rhs = self.parse_prec(depth, precedence + 1)?;
            self.count_node()?;
            lhs = match op {
                BinaryOp::Add => SymbolicExpr::Add(vec![lhs, rhs]),
                BinaryOp::Sub => SymbolicExpr::Add(vec![lhs, self.negate_raw(rhs)]),
                BinaryOp::Mul => SymbolicExpr::Mul(vec![lhs, rhs]),
                BinaryOp::Div => {
                    let negative_one = ExactRational::new_with_budget(-1, 1, self.budget)?;
                    SymbolicExpr::Mul(vec![
                        lhs,
                        SymbolicExpr::Pow {
                            base: Box::new(rhs),
                            exponent: Box::new(SymbolicExpr::Exact(negative_one)),
                        },
                    ])
                }
            };
        }
        Ok(lhs)
    }

    fn parse_atom(&mut self, depth: usize) -> Result<SymbolicExpr, SymbolicError> {
        self.check_depth(depth)?;
        checkpoint(self.cancel)?;
        let token = self.peek();
        match token.kind.clone() {
            TokenKind::Number(text) => {
                self.advance();
                self.count_node()?;
                let value = match ExactRational::from_decimal_str(&text, self.budget) {
                    Ok(value) => value,
                    Err(SymbolicError::InvalidInput { message }) => {
                        return self.error(&token, message);
                    }
                    Err(other) => return Err(other),
                };
                Ok(SymbolicExpr::Exact(value))
            }
            TokenKind::Ident(name) => {
                self.advance();
                if self.peek().kind == TokenKind::LParen {
                    if name == "approx" {
                        return self.parse_approx_call(token);
                    }
                    if name == "unit" {
                        return self.parse_unit_call(token);
                    }
                    self.count_node()?;
                    return self.parse_function_call(name, token, depth);
                }
                self.count_node()?;
                Ok(match name.as_str() {
                    "pi" => SymbolicExpr::Constant(Constant::Pi),
                    "e" => SymbolicExpr::Constant(Constant::E),
                    "i" => SymbolicExpr::Constant(Constant::ImaginaryUnit),
                    _ => SymbolicExpr::Symbol(Symbol::new(name)),
                })
            }
            TokenKind::LParen => {
                self.advance();
                let expr = self.parse_prec(depth + 1, 0)?;
                let token = self.peek();
                if token.kind != TokenKind::RParen {
                    return self.error(&token, "expected ')'");
                }
                self.advance();
                Ok(expr)
            }
            _ => self.error(&token, "expected expression"),
        }
    }

    fn parse_approx_call(&mut self, name_token: Token) -> Result<SymbolicExpr, SymbolicError> {
        self.expect_punct(TokenKind::LParen, "'('")?;
        let mut negative = false;
        match self.peek().kind {
            TokenKind::Plus => {
                self.advance();
            }
            TokenKind::Minus => {
                self.advance();
                negative = true;
            }
            _ => {}
        }
        let number_token = self.peek();
        let TokenKind::Number(text) = number_token.kind.clone() else {
            return self.error(&number_token, "approx expects a numeric literal");
        };
        self.advance();
        let mut value = text.parse::<f64>().map_err(|_| {
            SymbolicError::parse(number_token.pos + 1, "invalid approximate literal")
        })?;
        if negative {
            value = -value;
        }
        if !value.is_finite() {
            return Err(SymbolicError::parse(
                number_token.pos + 1,
                "approximate literal must be finite",
            ));
        }
        let approx = ApproxF64::new(value)?;
        self.expect_punct(TokenKind::RParen, "')'")?;
        let _ = name_token;
        self.count_node()?;
        Ok(SymbolicExpr::Approx(approx))
    }

    fn parse_unit_call(&mut self, name_token: Token) -> Result<SymbolicExpr, SymbolicError> {
        self.expect_punct(TokenKind::LParen, "'('")?;
        let string_token = self.peek();
        let TokenKind::StringLit(text) = string_token.kind.clone() else {
            return self.error(&string_token, "unit expects a quoted unit string");
        };
        self.advance();
        self.expect_punct(TokenKind::RParen, "')'")?;
        self.count_node()?;
        let expression = match parse_unit_literal(&text, self.budget) {
            Ok(expression) => expression,
            Err(SymbolicError::InvalidInput { message }) => {
                return self.error(&name_token, message);
            }
            Err(other) => return Err(other),
        };
        Ok(expression)
    }

    fn parse_function_call(
        &mut self,
        name: String,
        name_token: Token,
        depth: usize,
    ) -> Result<SymbolicExpr, SymbolicError> {
        self.expect_punct(TokenKind::LParen, "'('")?;
        let mut args = Vec::new();
        if self.peek().kind != TokenKind::RParen {
            loop {
                let arg = self.parse_prec(depth + 1, 0)?;
                args.push(arg);
                if self.peek().kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect_punct(TokenKind::RParen, "')'")?;
        if let Some(builtin) = BuiltinFunction::from_name(&name) {
            if !builtin.accepts(args.len()) {
                return Err(SymbolicError::parse(
                    name_token.pos + 1,
                    format!(
                        "function '{builtin}' expects {} argument(s), found {}",
                        builtin.arity(),
                        args.len()
                    ),
                ));
            }
            Ok(SymbolicExpr::Call {
                function: SymbolicFunction::Builtin(builtin),
                args,
            })
        } else {
            Ok(SymbolicExpr::Call {
                function: SymbolicFunction::Named(Symbol::new(name)),
                args,
            })
        }
    }

    fn parse_command_ident(&mut self) -> Result<(String, Token), SymbolicError> {
        let token = self.peek();
        let TokenKind::Ident(name) = token.kind.clone() else {
            return self.error(&token, "expected command name");
        };
        self.advance();
        Ok((name, token))
    }

    fn parse_symbol_argument(&mut self) -> Result<Symbol, SymbolicError> {
        let token = self.peek();
        let TokenKind::Ident(name) = token.kind.clone() else {
            return self.error(&token, "expected symbol");
        };
        self.advance();
        Ok(Symbol::new(name))
    }

    fn parse_u32_argument(&mut self, what: &str) -> Result<u32, SymbolicError> {
        let token = self.peek();
        let TokenKind::Number(text) = token.kind.clone() else {
            return self.error(&token, format!("expected {what}"));
        };
        self.advance();
        text.parse::<u32>()
            .map_err(|_| SymbolicError::parse(token.pos + 1, format!("invalid {what}")))
    }

    fn parse_command(&mut self) -> Result<SymbolicCommand, SymbolicError> {
        let (name, name_token) = self.parse_command_ident()?;
        if name == "assume" {
            return self.parse_assume_command(name_token);
        }
        self.expect_punct(TokenKind::LParen, "'('")?;
        let command = match name.as_str() {
            "simplify" => {
                let expr = self.parse_expr(1)?;
                let expr = finish_expr(expr, self.budget, self.cancel)?;
                if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    let modifier_token = self.peek();
                    let TokenKind::Ident(modifier) = modifier_token.kind.clone() else {
                        return self.error(&modifier_token, "expected 'max' modifier");
                    };
                    if modifier != "max" {
                        return self.error(&modifier_token, "unknown simplify modifier");
                    }
                    self.advance();
                    SymbolicCommand::SimplifyMax(expr)
                } else {
                    SymbolicCommand::Simplify(expr)
                }
            }
            "expand" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                SymbolicCommand::Expand(expr)
            }
            "factor" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                SymbolicCommand::Factor(expr)
            }
            "collect" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                let variable = if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    Some(self.parse_symbol_argument()?)
                } else {
                    None
                };
                SymbolicCommand::Collect { expr, variable }
            }
            "coeffs" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                let variable = if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    Some(self.parse_symbol_argument()?)
                } else {
                    None
                };
                SymbolicCommand::Coeffs { expr, variable }
            }
            "substitute" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                let mut replacements = Vec::new();
                while self.peek().kind == TokenKind::Comma {
                    self.advance();
                    let lhs = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                    let eq = self.peek();
                    if eq.kind != TokenKind::Equal {
                        return self.error(&eq, "expected '=' in substitution");
                    }
                    self.advance();
                    let rhs = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                    replacements.push((lhs, rhs));
                }
                if replacements.is_empty() {
                    let token = self.peek();
                    return self.error(&token, "substitute requires at least one 'lhs = rhs'");
                }
                SymbolicCommand::Substitute { expr, replacements }
            }
            "parfrac" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                self.expect_punct(TokenKind::Comma, "','")?;
                let variable = self.parse_symbol_argument()?;
                SymbolicCommand::Parfrac { expr, variable }
            }
            "combine" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                let kind = if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    let token = self.peek();
                    let TokenKind::Ident(modifier) = token.kind.clone() else {
                        return self.error(
                            &token,
                            "expected combine modifier atan, exp, ln, log, sincos or sinhcosh",
                        );
                    };
                    self.advance();
                    CombineKind::from_name(&modifier).ok_or_else(|| {
                        SymbolicError::parse(
                            token.pos + 1,
                            "expected combine modifier atan, exp, ln, log, sincos or sinhcosh",
                        )
                    })?
                } else {
                    CombineKind::All
                };
                SymbolicCommand::Combine { expr, kind }
            }
            "float" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                let digits = if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    Some(self.parse_u32_argument("digit count")?)
                } else {
                    None
                };
                SymbolicCommand::Float { expr, digits }
            }
            "explicit" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                let mut variables = Vec::new();
                while self.peek().kind == TokenKind::Comma {
                    self.advance();
                    variables.push(self.parse_symbol_argument()?);
                }
                SymbolicCommand::Explicit { expr, variables }
            }
            "solve" => self.parse_solve_command()?,
            "diff" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                self.expect_punct(TokenKind::Comma, "','")?;
                let variable = self.parse_symbol_argument()?;
                let order = if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    self.parse_u32_argument("derivative order")?
                } else {
                    1
                };
                SymbolicCommand::Differentiate {
                    expr,
                    variable,
                    order,
                }
            }
            "integrate" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                self.expect_punct(TokenKind::Comma, "','")?;
                let variable = self.parse_symbol_argument()?;
                let (lower, upper) = if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    let lower = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                    self.expect_punct(TokenKind::Comma, "','")?;
                    let upper = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                    (Some(lower), Some(upper))
                } else {
                    (None, None)
                };
                SymbolicCommand::Integrate {
                    expr,
                    variable,
                    lower,
                    upper,
                }
            }
            "series" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                self.expect_punct(TokenKind::Comma, "','")?;
                let variable = self.parse_symbol_argument()?;
                let (point, order) = if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    let third = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                    if self.peek().kind == TokenKind::Comma {
                        self.advance();
                        let order = self.parse_u32_argument("series order")?;
                        (third, order)
                    } else if let SymbolicExpr::Exact(value) = third
                        && value.is_integer()
                        && !value.is_negative()
                    {
                        let order = value
                            .as_integer()
                            .and_then(|raw| u32::try_from(raw).ok())
                            .ok_or_else(|| {
                                SymbolicError::parse(
                                    self.peek().pos + 1,
                                    "series order is too large",
                                )
                            })?;
                        (SymbolicExpr::Exact(ExactRational::zero()), order)
                    } else {
                        (third, 6)
                    }
                } else {
                    (SymbolicExpr::Exact(ExactRational::zero()), 6)
                };
                SymbolicCommand::Series {
                    expr,
                    variable,
                    point,
                    order,
                }
            }
            "limit" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                self.expect_punct(TokenKind::Comma, "','")?;
                let variable = self.parse_symbol_argument()?;
                self.expect_punct(TokenKind::Comma, "','")?;
                let point = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                let direction = if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    let token = self.peek();
                    let TokenKind::Ident(name) = token.kind.clone() else {
                        return self.error(&token, "expected limit direction");
                    };
                    self.advance();
                    LimitDirection::from_name(&name).ok_or_else(|| {
                        SymbolicError::parse(token.pos + 1, "expected limit direction")
                    })?
                } else {
                    LimitDirection::Both
                };
                SymbolicCommand::Limit {
                    expr,
                    variable,
                    point,
                    direction,
                }
            }
            "rewrite" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                self.expect_punct(TokenKind::Comma, "','")?;
                let token = self.peek();
                let target_name = match token.kind.clone() {
                    TokenKind::Ident(name) | TokenKind::StringLit(name) => {
                        self.advance();
                        name
                    }
                    _ => return self.error(&token, "expected rewrite target"),
                };
                let target = RewriteTarget::from_name(&target_name).ok_or_else(|| {
                    SymbolicError::parse(
                        token.pos + 1,
                        format!("unknown rewrite target '{target_name}'"),
                    )
                })?;
                SymbolicCommand::Rewrite { expr, target }
            }
            "confrac" => {
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                let mut variable = None;
                let mut terms = None;
                if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    if matches!(self.peek().kind, TokenKind::Number(_)) {
                        terms = Some(self.parse_u32_argument("continued fraction terms")?);
                    } else {
                        variable = Some(self.parse_symbol_argument()?);
                        if self.peek().kind == TokenKind::Comma {
                            self.advance();
                            terms = Some(self.parse_u32_argument("continued fraction terms")?);
                        }
                    }
                }
                SymbolicCommand::ContinuedFraction {
                    expr,
                    variable,
                    terms,
                }
            }
            "laplace" | "invlaplace" | "fourier" | "invfourier" | "ztrans" | "invztrans" => {
                let kind = TransformKind::from_name(&name).ok_or_else(|| {
                    SymbolicError::parse(name_token.pos + 1, "unknown transform command")
                })?;
                let expr = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
                let mut source = Symbol::new(kind.default_source());
                let mut target = Symbol::new(kind.default_target());
                if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    source = self.parse_symbol_argument()?;
                    if self.peek().kind == TokenKind::Comma {
                        self.advance();
                        target = self.parse_symbol_argument()?;
                    }
                }
                SymbolicCommand::Transform {
                    kind,
                    expr,
                    source,
                    target,
                }
            }
            _ => {
                return self.error(&name_token, format!("unknown symbolic command '{name}'"));
            }
        };
        self.expect_punct(TokenKind::RParen, "')'")?;
        let token = self.peek();
        if token.kind != TokenKind::Eof {
            return self.error(&token, "unexpected trailing tokens");
        }
        Ok(command)
    }

    fn parse_solve_modifier(&mut self) -> Result<SolveModifier, SymbolicError> {
        if self.peek().kind != TokenKind::Comma {
            return Ok(SolveModifier::Default);
        }
        self.advance();
        let token = self.peek();
        let TokenKind::Ident(name) = token.kind.clone() else {
            return self.error(
                &token,
                "expected solve modifier real, complex, fully or all",
            );
        };
        self.advance();
        SolveModifier::from_name(&name).ok_or_else(|| {
            SymbolicError::parse(
                token.pos + 1,
                "expected solve modifier real, complex, fully or all",
            )
        })
    }

    fn parse_equation(&mut self) -> Result<Equation, SymbolicError> {
        let lhs = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
        if matches!(self.peek().kind, TokenKind::EqEq | TokenKind::Equal) {
            self.advance();
            let rhs = finish_expr(self.parse_expr(1)?, self.budget, self.cancel)?;
            Ok(Equation { lhs, rhs })
        } else {
            Ok(Equation {
                lhs,
                rhs: SymbolicExpr::Exact(ExactRational::zero()),
            })
        }
    }

    fn parse_solve_command(&mut self) -> Result<SymbolicCommand, SymbolicError> {
        if self.peek().kind == TokenKind::LBracket {
            self.advance();
            let mut equations = Vec::new();
            if self.peek().kind != TokenKind::RBracket {
                loop {
                    equations.push(self.parse_equation()?);
                    if self.peek().kind == TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
            }
            self.expect_punct(TokenKind::RBracket, "']'")?;
            self.expect_punct(TokenKind::Comma, "','")?;
            self.expect_punct(TokenKind::LBracket, "'['")?;
            let mut variables = Vec::new();
            if self.peek().kind != TokenKind::RBracket {
                loop {
                    variables.push(self.parse_symbol_argument()?);
                    if self.peek().kind == TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
            }
            self.expect_punct(TokenKind::RBracket, "']'")?;
            let modifier = self.parse_solve_modifier()?;
            if equations.is_empty() || variables.is_empty() {
                return Err(SymbolicError::parse(
                    self.peek().pos + 1,
                    "solve system requires non-empty equation and variable lists",
                ));
            }
            return Ok(SymbolicCommand::SolveSystem {
                equations,
                variables,
                modifier,
            });
        }
        let equation = self.parse_equation()?;
        self.expect_punct(TokenKind::Comma, "','")?;
        let variable = self.parse_symbol_argument()?;
        let modifier = self.parse_solve_modifier()?;
        if modifier == SolveModifier::Default {
            Ok(SymbolicCommand::Solve { equation, variable })
        } else {
            Ok(SymbolicCommand::SolveWithModifier {
                equation,
                variable,
                modifier,
            })
        }
    }

    fn parse_assume_command(
        &mut self,
        name_token: Token,
    ) -> Result<SymbolicCommand, SymbolicError> {
        let open = self.peek();
        if open.kind != TokenKind::LParen {
            return self.error(&open, "expected '(' after assume");
        }
        self.advance();
        let current = self.peek();
        if current.kind == TokenKind::RParen {
            return self.error(&current, "assume requires at least one predicate");
        }
        let content_start = current.pos;
        let mut index = self.index;
        let mut close_pos = None;
        while let Some(token) = self.tokens.get(index) {
            match token.kind {
                TokenKind::RParen => {
                    close_pos = Some(token.pos);
                    break;
                }
                TokenKind::LParen => {
                    return self.error(token, "nested parentheses are not supported in assume");
                }
                TokenKind::Eof => break,
                _ => index += 1,
            }
        }
        let Some(close_pos) = close_pos else {
            return self.error(&name_token, "unterminated assume command");
        };
        let text = self
            .input
            .get(content_start..close_pos)
            .unwrap_or("")
            .trim();
        let predicates = parse_assumption_predicates(text).map_err(|error| match error {
            SymbolicError::InvalidInput { message } => {
                SymbolicError::parse(content_start + 1, message)
            }
            other => other,
        })?;
        self.index = index + 1;
        let token = self.peek();
        if token.kind != TokenKind::Eof {
            return self.error(&token, "unexpected trailing tokens");
        }
        Ok(SymbolicCommand::Assume { predicates })
    }
}

fn finish_expr(
    expr: SymbolicExpr,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    normalize_budgeted_cancel(expr, budget, cancel)
}

/// Parse an expression with the default budget and no cancellation.
pub fn parse_symbolic(input: &str) -> Result<SymbolicExpr, SymbolicError> {
    parse_symbolic_with_budget(input, &SymbolicBudget::default(), &NoCancel)
}

/// Parse an expression under an explicit budget and cancellation flag.
pub fn parse_symbolic_with_budget(
    input: &str,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicExpr, SymbolicError> {
    let mut parser = Parser::new(input, budget, cancel)?;
    let expr = parser.parse_full_expr()?;
    finish_expr(expr, parser.budget, parser.cancel)
}

/// RFC 0004 alias for [`parse_symbolic`].
pub fn parse_canonical(input: &str) -> Result<SymbolicExpr, SymbolicError> {
    parse_symbolic(input)
}

/// Parse a symbolic command with the default budget and no cancellation.
pub fn parse_command(input: &str) -> Result<SymbolicCommand, SymbolicError> {
    parse_command_with_budget(input, &SymbolicBudget::default(), &NoCancel)
}

/// Parse a symbolic command under an explicit budget and cancellation flag.
pub fn parse_command_with_budget(
    input: &str,
    budget: &SymbolicBudget,
    cancel: &dyn CancelFlag,
) -> Result<SymbolicCommand, SymbolicError> {
    let mut parser = Parser::new(input, budget, cancel)?;
    parser.parse_command()
}
