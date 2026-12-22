//! Tokenizer for Mathcrab linear source.

use mathcrab_core::CompareOp;

use crate::ParseError;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok {
    Num(f64),
    Ident(String),
    Str(String),
    Bool(bool),
    Op(char),
    Define,
    GlobalDefine,
    LocalAssign,
    Compare(CompareOp),
    And,
    Or,
    Xor,
    Not,
    Cross,
    Polar,
    ElementOf,
    SymbolicArrow,
    Transpose,
    Inverse,
    Conjugate,
    Symbol(char),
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

fn is_ident_start(c: char) -> bool {
    c != 'ᵀ' && (c.is_alphabetic() || matches!(c, '_' | '°' | '℃' | '℉' | '∂'))
}

fn is_ident_continue(c: char) -> bool {
    c != 'ᵀ' && (c.is_alphanumeric() || matches!(c, '_' | '°' | '℃' | '℉' | '∂'))
}

pub(crate) fn lex(src: &str) -> Result<Vec<(usize, Tok)>, ParseError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() || c == '\\' {
            // Backslash is the Mathcad equation line-break marker and does not
            // contribute an operand in linear source.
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
                let mut has_digits = false;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                    has_digits = true;
                }
                if !has_digits {
                    return Err(ParseError {
                        pos: start,
                        message: "incomplete exponent in number literal".into(),
                    });
                }
                i = j;
            }
            if chars.get(i) == Some(&'.') && chars.get(i + 1) != Some(&'.') {
                return Err(ParseError {
                    pos: i,
                    message: "malformed number literal".into(),
                });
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
        } else if is_ident_start(c) {
            if c == '∂' && chars.get(i + 1).is_some_and(|n| !is_ident_continue(*n)) {
                out.push((i, Tok::Ident("∂".into())));
                i += 1;
                continue;
            }
            let start = i;
            while i < chars.len() && is_ident_continue(chars[i]) {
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
        } else if c == '∞' {
            out.push((i, Tok::Ident("∞".into())));
            i += 1;
        } else if c == 'ᵀ' {
            out.push((i, Tok::Transpose));
            i += 1;
        } else if c == '⁻' && chars.get(i + 1) == Some(&'¹') {
            out.push((i, Tok::Inverse));
            i += 2;
        } else if c == '≡' {
            out.push((i, Tok::GlobalDefine));
            i += 1;
        } else if c == '=' && chars.get(i + 1) == Some(&'=') && chars.get(i + 2) == Some(&'=') {
            out.push((i, Tok::GlobalDefine));
            i += 3;
        } else if c == ':' && chars.get(i + 1) == Some(&'=') {
            out.push((i, Tok::Define));
            i += 2;
        } else if c == '=' {
            if chars.get(i + 1) == Some(&'=') {
                out.push((i, Tok::Compare(CompareOp::Eq)));
                i += 2;
            } else if chars.get(i + 1) == Some(&'≡') {
                out.push((i, Tok::GlobalDefine));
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
            if chars.get(i + 1) == Some(&'-') {
                out.push((i, Tok::LocalAssign));
                i += 2;
            } else if chars.get(i + 1) == Some(&'=') {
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
        } else if c == '-' && chars.get(i + 1) == Some(&'>') {
            out.push((i, Tok::SymbolicArrow));
            i += 2;
        } else if c == '→' {
            out.push((i, Tok::SymbolicArrow));
            i += 1;
        } else if c == '←' {
            out.push((i, Tok::LocalAssign));
            i += 1;
        } else if c == '×' || c == '⨯' {
            out.push((i, Tok::Cross));
            i += 1;
        } else if c == '∠' {
            out.push((i, Tok::Polar));
            i += 1;
        } else if c == '⊕' {
            out.push((i, Tok::Xor));
            i += 1;
        } else if c == '∈' {
            out.push((i, Tok::ElementOf));
            i += 1;
        } else if matches!(c, '∫' | '∑' | '∏' | '∇') {
            out.push((i, Tok::Symbol(c)));
            i += 1;
        } else if c == '≤' {
            out.push((i, Tok::Compare(CompareOp::Le)));
            i += 1;
        } else if c == '≥' {
            out.push((i, Tok::Compare(CompareOp::Ge)));
            i += 1;
        } else if c == '≠' {
            out.push((i, Tok::Compare(CompareOp::Ne)));
            i += 1;
        } else if c == '&' && chars.get(i + 1) == Some(&'&') {
            out.push((i, Tok::And));
            i += 2;
        } else if c == '|' {
            if chars.get(i + 1) == Some(&'|') {
                out.push((i, Tok::Or));
                i += 2;
            } else {
                out.push((i, Tok::Op('|')));
                i += 1;
            }
        } else if c == '.' && chars.get(i + 1) == Some(&'.') {
            out.push((i, Tok::DotDot));
            i += 2;
        } else if c == '\u{0304}' || c == '\u{0305}' || c == '‾' || c == '¯' {
            out.push((i, Tok::Conjugate));
            i += 1;
        } else if c == '÷' {
            out.push((i, Tok::Op('÷')));
            i += 1;
        } else if c == '·' || c == '⋅' {
            out.push((i, Tok::Op('*')));
            i += 1;
        } else if "+-*/^(),[];{}%=⟨⟩".contains(c) {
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
