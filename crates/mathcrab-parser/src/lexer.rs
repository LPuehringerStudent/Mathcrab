//! Tokenizer for Mathcrab linear source.

use mathcrab_core::{CompareOp, NameLabel, dotted_constant_name};

use crate::ParseError;

/// One token. Names and string literals borrow from the source text, so
/// producing and comparing tokens never allocates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Tok<'a> {
    Num(f64),
    Ident(&'a str),
    /// A valid literal with its quotes; see [`string_text`].
    Str(&'a str),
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

/// Character starting at byte offset `at`, if any.
#[inline]
fn char_at(src: &str, at: usize) -> Option<char> {
    match src.as_bytes().get(at) {
        Some(byte) if byte.is_ascii() => Some(char::from(*byte)),
        Some(_) => src[at..].chars().next(),
        None => None,
    }
}

/// Decode the string literal whose opening quote is at byte `start`, returning
/// its text and the offset after the closing quote.
fn lex_string(src: &str, start: usize) -> Result<(String, usize), ParseError> {
    let unterminated = || ParseError {
        pos: start,
        message: "unterminated string literal".into(),
    };
    let mut out = String::new();
    let mut i = start + 1;
    loop {
        // Copy the run up to the next quote or escape in one piece.
        let run = src[i..].find(['"', '\\']).ok_or_else(unterminated)?;
        out.push_str(&src[i..i + run]);
        i += run + 1;
        if src.as_bytes()[i - 1] == b'"' {
            return Ok((out, i));
        }
        let escape = char_at(src, i).ok_or_else(unterminated)?;
        let escape_pos = i;
        i += escape.len_utf8();
        match escape {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            'u' => {
                if src.as_bytes().get(i) != Some(&b'{') {
                    return Err(ParseError {
                        pos: i,
                        message: "expected '{' after \\u".into(),
                    });
                }
                let hex_start = i + 1;
                let len = src[hex_start..].find('}').ok_or_else(unterminated)?;
                let hex = &src[hex_start..hex_start + len];
                i = hex_start + len + 1;
                let code = u32::from_str_radix(hex, 16).map_err(|_| ParseError {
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
                    pos: escape_pos,
                    message: format!("unknown escape sequence \\{other}"),
                });
            }
        }
    }
}

/// Text of the string literal in a [`Tok::Str`].
pub(crate) fn string_text(literal: &str) -> Result<String, ParseError> {
    lex_string(literal, 0).map(|(text, _)| text)
}

/// Render an unexpected character for diagnostics: printable characters are
/// shown as typed, while control/zero-width format characters are escaped so
/// they stay visible and never corrupt terminal or UI output.
fn display_unexpected_char(c: char) -> String {
    if c.is_control()
        || matches!(
            c,
            '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
        )
    {
        c.escape_unicode().to_string()
    } else {
        c.to_string()
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic()
        || (c != 'ᵀ' && (c.is_alphabetic() || matches!(c, '_' | '°' | '℃' | '℉' | '∂' | '¤')))
}

/// Prime marks may follow, but not start, a name (`f'`, `y''`, `x′`).
fn is_ident_continue(c: char) -> bool {
    c.is_ascii_digit()
        || matches!(c, '\'' | '′')
        || is_ident_start(c)
        || (!c.is_ascii() && c.is_alphanumeric() && c != 'ᵀ')
}

/// Coarse role of an ASCII character at the start of a token.
#[derive(Clone, Copy, PartialEq)]
enum Class {
    /// Needs a look at what follows, or is not ASCII.
    Other,
    Space,
    /// Letter or underscore.
    Name,
    Digit,
    /// Always an operator of its own.
    Single,
}

const CLASSES: [Class; 256] = {
    let mut classes = [Class::Other; 256];
    let mut byte = 0;
    while byte < 128 {
        classes[byte] = match byte as u8 {
            // Backslash is the Mathcad equation line-break marker and does not
            // contribute an operand in linear source.
            b' ' | b'\\' | b'\t' | b'\n' | b'\r' => Class::Space,
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => Class::Name,
            b'0'..=b'9' => Class::Digit,
            b'+' | b'*' | b'/' | b'^' | b'(' | b')' | b',' | b'[' | b']' | b';' | b'{' | b'}'
            | b'%' => Class::Single,
            _ => Class::Other,
        };
        byte += 1;
    }
    classes
};

#[inline]
fn class_at(bytes: &[u8], at: usize) -> Class {
    bytes
        .get(at)
        .map_or(Class::Other, |&byte| CLASSES[usize::from(byte)])
}

/// Byte offset of the first position at or after `from` that is not a digit.
#[inline]
fn skip_digits(bytes: &[u8], mut from: usize) -> usize {
    while class_at(bytes, from) == Class::Digit {
        from += 1;
    }
    from
}

/// End of the name that continues at byte `end`.
#[inline]
fn skip_name(src: &str, mut end: usize) -> usize {
    let bytes = src.as_bytes();
    loop {
        while matches!(class_at(bytes, end), Class::Name | Class::Digit) {
            end += 1;
        }
        match char_at(src, end) {
            Some(next) if is_ident_continue(next) => end += next.len_utf8(),
            // Infinity is a name character only as a subscript (`R_∞`).
            Some('∞') if bytes[..end].ends_with(b"_") => end += '∞'.len_utf8(),
            // `J0.sc` is one name, `a..b` a range.
            Some('.') if char_at(src, end + 1).is_some_and(char::is_alphabetic) => end += 1,
            // A label ends the name it belongs to.
            Some(next) if NameLabel::from_mark(next).is_some() => return end + next.len_utf8(),
            _ => return end,
        }
    }
}

/// The name at `start..end` and where it ends, joining the dotted spelling of a
/// built-in constant (`N.A`). Any other dot after a name is left alone.
#[inline]
fn name_at(src: &str, start: usize, end: usize) -> (&str, usize) {
    if let Some(name) = dotted_constant_name(&src[start..end]) {
        return (name, end);
    }
    if src.as_bytes().get(end) == Some(&b'.')
        && let Some(subscript) = char_at(src, end + 1)
    {
        let dotted_end = end + 1 + subscript.len_utf8();
        if !char_at(src, dotted_end).is_some_and(is_ident_continue)
            && let Some(name) = dotted_constant_name(&src[start..dotted_end])
        {
            return (name, dotted_end);
        }
    }
    (&src[start..end], end)
}

/// Lex the number literal at byte `start`, returning its value and end offset.
fn lex_number(src: &str, start: usize) -> Result<(f64, usize), ParseError> {
    let bytes = src.as_bytes();
    let mut i = skip_digits(bytes, start);
    // A second dot makes this a range operator (`0..5`), not a fraction.
    if bytes.get(i) == Some(&b'.') && bytes.get(i + 1) != Some(&b'.') {
        i = skip_digits(bytes, i + 1);
    }
    // Every integer below 2^53 is exact, so the general decimal conversion is
    // only needed for fractions, exponents and longer digit runs.
    let mut plain_integer = i - start <= 15 && !bytes[start..i].contains(&b'.');
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        plain_integer = false;
        let digits = i + 1 + usize::from(matches!(bytes.get(i + 1), Some(b'+' | b'-')));
        i = skip_digits(bytes, digits);
        if i == digits {
            return Err(ParseError {
                pos: start,
                message: "incomplete exponent in number literal".into(),
            });
        }
    }
    if bytes.get(i) == Some(&b'.') && bytes.get(i + 1) != Some(&b'.') {
        return Err(ParseError {
            pos: i,
            message: "malformed number literal".into(),
        });
    }
    let text = &src[start..i];
    if plain_integer {
        let value = text
            .bytes()
            .fold(0_u64, |value, digit| value * 10 + u64::from(digit - b'0'));
        return Ok((value as f64, i));
    }
    let value: f64 = text.parse().map_err(|_| ParseError {
        pos: start,
        message: format!("bad number {text:?}"),
    })?;
    if !value.is_finite() {
        return Err(ParseError {
            pos: start,
            message: format!("number is not finite: {text}"),
        });
    }
    Ok((value, i))
}

/// Split `src` into tokens tagged with their byte offset. Error positions are
/// byte offsets too; the caller converts them to character offsets.
pub(crate) fn lex(src: &str) -> Result<Vec<(usize, Tok<'_>)>, ParseError> {
    let bytes = src.as_bytes();
    let mut out = Vec::with_capacity(src.len() / 2 + 1);
    let mut i = 0;
    while i < bytes.len() {
        match class_at(bytes, i) {
            Class::Space => {
                i += 1;
                continue;
            }
            Class::Name => {
                let (name, end) = name_at(src, i, skip_name(src, i + 1));
                let tok = match name {
                    "true" => Tok::Bool(true),
                    "false" => Tok::Bool(false),
                    name => Tok::Ident(name),
                };
                out.push((i, tok));
                i = end;
                continue;
            }
            Class::Digit => {
                let (value, end) = lex_number(src, i)?;
                out.push((i, Tok::Num(value)));
                i = end;
                continue;
            }
            Class::Single => {
                out.push((i, Tok::Op(char::from(bytes[i]))));
                i += 1;
                continue;
            }
            Class::Other => {}
        }
        let Some(c) = char_at(src, i) else {
            break;
        };
        let after = i + c.len_utf8();
        if c.is_whitespace() {
            i = after;
            continue;
        }
        if is_ident_start(c) {
            let (name, end) = name_at(src, i, skip_name(src, after));
            out.push((i, Tok::Ident(name)));
            i = end;
            continue;
        }
        let next = bytes.get(after).copied();
        if c == '.' && next.is_some_and(|n| n.is_ascii_digit()) {
            let (value, end) = lex_number(src, i)?;
            out.push((i, Tok::Num(value)));
            i = end;
            continue;
        }
        // `len` is the byte length of the whole operator.
        let one = c.len_utf8();
        let (tok, len) = match (c, next) {
            ('"', _) => {
                let (_, end) = lex_string(src, i)?;
                (Tok::Str(&src[i..end]), end - i)
            }
            (':', Some(b'=')) => (Tok::Define, 2),
            ('=', Some(b'=')) if bytes.get(after + 1) == Some(&b'=') => (Tok::GlobalDefine, 3),
            ('=', Some(b'=')) => (Tok::Compare(CompareOp::Eq), 2),
            ('=', _) if src[after..].starts_with('≡') => (Tok::GlobalDefine, 1 + '≡'.len_utf8()),
            ('!', Some(b'=')) => (Tok::Compare(CompareOp::Ne), 2),
            ('!', _) => (Tok::Not, 1),
            ('<', Some(b'-')) => (Tok::LocalAssign, 2),
            ('<', Some(b'=')) => (Tok::Compare(CompareOp::Le), 2),
            ('<', _) => (Tok::Compare(CompareOp::Lt), 1),
            ('>', Some(b'=')) => (Tok::Compare(CompareOp::Ge), 2),
            ('>', _) => (Tok::Compare(CompareOp::Gt), 1),
            ('-', Some(b'>')) => (Tok::SymbolicArrow, 2),
            ('&', Some(b'&')) => (Tok::And, 2),
            ('|', Some(b'|')) => (Tok::Or, 2),
            ('.', Some(b'.')) => (Tok::DotDot, 2),
            ('-' | '=' | '|' | '÷' | '⟨' | '⟩', _) => (Tok::Op(c), one),
            ('·' | '⋅', _) => (Tok::Op('*'), one),
            ('∞', _) => (Tok::Ident(&src[i..after]), one),
            ('ᵀ', _) => (Tok::Transpose, one),
            ('⁻', _) if src[after..].starts_with('¹') => (Tok::Inverse, one + '¹'.len_utf8()),
            ('≡', _) => (Tok::GlobalDefine, one),
            ('→', _) => (Tok::SymbolicArrow, one),
            ('←', _) => (Tok::LocalAssign, one),
            ('×' | '⨯', _) => (Tok::Cross, one),
            ('∠', _) => (Tok::Polar, one),
            ('⊕', _) => (Tok::Xor, one),
            ('∈', _) => (Tok::ElementOf, one),
            ('∫' | '∑' | '∏' | '∇', _) => (Tok::Symbol(c), one),
            ('≤', _) => (Tok::Compare(CompareOp::Le), one),
            ('≥', _) => (Tok::Compare(CompareOp::Ge), one),
            ('≠', _) => (Tok::Compare(CompareOp::Ne), one),
            ('\u{0304}' | '\u{0305}' | '‾' | '¯', _) => (Tok::Conjugate, one),
            _ => {
                return Err(ParseError {
                    pos: i,
                    message: format!("unexpected character: {}", display_unexpected_char(c)),
                });
            }
        };
        out.push((i, tok));
        i += len;
    }
    Ok(out)
}
