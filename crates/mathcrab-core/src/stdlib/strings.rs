//! UTF-8-safe string conversion, slicing, searching, and error functions.

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{FormatOptions, Value, ValueKind, format_value};

use super::helpers::{non_negative_index, one_arg, real_result, string_arg, wrong_arity};

fn string_length(args: &[Value]) -> Result<Value, ValueError> {
    let text = string_arg(one_arg("strlen", args)?)?;
    real_result(text.chars().count() as f64)
}

fn substring(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 3 {
        return Err(wrong_arity("substr", "3", args.len()));
    }
    let text = string_arg(&args[0])?;
    let position = non_negative_index(&args[1], "position")? as i64;
    let count = non_negative_index(&args[2], "length")?;
    let start = position - origin;
    let chars: Vec<char> = text.chars().collect();
    if start < 0 || start as usize > chars.len() {
        return Err(ValueError::InvalidArgument("index out of bounds".into()));
    }
    let start = start as usize;
    let end = start.saturating_add(count).min(chars.len());
    Ok(Value::String(chars[start..end].iter().collect()))
}

fn concatenate(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity("concat", "at least 1", 0));
    }
    let mut result = String::new();
    for value in args {
        result.push_str(string_arg(value)?);
    }
    Ok(Value::String(result))
}

fn search_string(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    if args.len() != 3 {
        return Err(wrong_arity("search", "3", args.len()));
    }
    let haystack = string_arg(&args[0])?;
    let needle = string_arg(&args[1])?;
    let start_abs = non_negative_index(&args[2], "position")? as i64;
    let start = start_abs - origin;
    let haystack_chars: Vec<char> = haystack.chars().collect();
    let needle_chars: Vec<char> = needle.chars().collect();
    if start < 0 || start as usize > haystack_chars.len() {
        return Err(ValueError::InvalidArgument("index out of bounds".into()));
    }
    let start = start as usize;
    let found = if needle_chars.is_empty() {
        Some(start)
    } else if needle_chars.len() > haystack_chars.len() - start {
        None
    } else {
        (start..=haystack_chars.len() - needle_chars.len())
            .find(|&idx| haystack_chars[idx..idx + needle_chars.len()] == needle_chars[..])
    };
    let index = match found {
        Some(idx) => idx as i64 + origin,
        None => origin - 1,
    };
    real_result(index as f64)
}

fn number_to_string(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("num2str", args)?;
    match value {
        Value::Number(_) | Value::Quantity(_) => Ok(Value::String(format_value(
            value,
            &FormatOptions::default(),
        ))),
        other => Err(ValueError::TypeMismatch {
            expected: "a scalar number",
            found: other.kind(),
        }),
    }
}

fn parse_finite(text: &str) -> Result<f64, ValueError> {
    let parsed: f64 = text
        .parse()
        .map_err(|_| ValueError::InvalidArgument("invalid argument".into()))?;
    if !parsed.is_finite() {
        return Err(ValueError::InvalidArgument("invalid argument".into()));
    }
    Ok(parsed)
}

fn split_complex_body(body: &str) -> (Option<&str>, Option<&str>) {
    let mut split_at: Option<usize> = None;
    let mut previous = '\0';
    for (idx, ch) in body.char_indices() {
        if idx > 0 && (ch == '+' || ch == '-') && previous != 'e' && previous != 'E' {
            split_at = Some(idx);
        }
        previous = ch;
    }
    match split_at {
        Some(idx) => (Some(&body[..idx]), Some(&body[idx..])),
        None => (None, Some(body)),
    }
}

fn parse_imaginary(part: &str) -> Result<f64, ValueError> {
    match part.trim() {
        "" | "+" => Ok(1.0),
        "-" => Ok(-1.0),
        other => parse_finite(other),
    }
}

fn parse_number_literal(input: &str) -> Result<Number, ValueError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(ValueError::InvalidArgument("invalid argument".into()));
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut compact = String::with_capacity(trimmed.len());
    for (index, &ch) in chars.iter().enumerate() {
        if ch.is_whitespace() {
            let previous = chars[..index]
                .iter()
                .rev()
                .find(|c| !c.is_whitespace())
                .copied();
            let next = chars[index + 1..]
                .iter()
                .find(|c| !c.is_whitespace())
                .copied();
            let sign_adjacent =
                matches!(previous, Some('+' | '-')) || matches!(next, Some('+' | '-'));
            if previous.is_some() && next.is_some() && !sign_adjacent {
                return Err(ValueError::InvalidArgument("invalid argument".into()));
            }
        } else {
            compact.push(ch);
        }
    }
    if compact.is_empty() {
        return Err(ValueError::InvalidArgument("invalid argument".into()));
    }
    let last = compact.chars().last().unwrap_or('\0');
    if last == 'i' || last == 'j' {
        let body = &compact[..compact.len() - last.len_utf8()];
        if body.is_empty() {
            return Number::complex(0.0, 1.0);
        }
        let (real_part, imag_part) = split_complex_body(body);
        let real = match real_part {
            Some(part) => parse_finite(part)?,
            None => 0.0,
        };
        let imag = parse_imaginary(imag_part.unwrap_or(""))?;
        Number::complex(real, imag)
    } else {
        parse_finite(&compact).and_then(Number::real)
    }
}

fn string_to_number(args: &[Value]) -> Result<Value, ValueError> {
    let text = string_arg(one_arg("str2num", args)?)?;
    parse_number_literal(text).map(Value::Number)
}

fn string_to_vector(args: &[Value]) -> Result<Value, ValueError> {
    let text = string_arg(one_arg("str2vec", args)?)?;
    if text.is_empty() {
        return real_result(0.0);
    }
    let items = text
        .chars()
        .map(|ch| Value::Number(Number::Real(ch as u32 as f64)))
        .collect();
    Value::vector(items)
}

fn vector_to_string(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("vec2str", args)?;
    match value {
        Value::Number(Number::Real(x)) if *x == 0.0 => Ok(Value::String(String::new())),
        Value::Vector(items) => {
            let mut out = String::with_capacity(items.len());
            for item in items {
                match item {
                    Value::Number(Number::Real(x)) => {
                        if !x.is_finite() || x.fract() != 0.0 || *x < 0.0 || *x > 0x10_FFFF as f64 {
                            return Err(ValueError::InvalidArgument(
                                "invalid Unicode code point".into(),
                            ));
                        }
                        let code = *x as u32;
                        let ch = char::from_u32(code).ok_or_else(|| {
                            ValueError::InvalidArgument("invalid Unicode code point".into())
                        })?;
                        out.push(ch);
                    }
                    Value::Number(Number::Complex(_)) => {
                        return Err(ValueError::TypeMismatch {
                            expected: "an integer vector",
                            found: ValueKind::Number,
                        });
                    }
                    Value::Quantity(_) => return Err(ValueError::DimensionMismatch),
                    other => {
                        return Err(ValueError::TypeMismatch {
                            expected: "an integer vector",
                            found: other.kind(),
                        });
                    }
                }
            }
            Ok(Value::String(out))
        }
        Value::Number(Number::Real(_)) | Value::Number(Number::Complex(_)) => {
            Err(ValueError::TypeMismatch {
                expected: "a vector",
                found: ValueKind::Number,
            })
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector",
            found: other.kind(),
        }),
    }
}

fn raise_error(args: &[Value]) -> Result<Value, ValueError> {
    let message = string_arg(one_arg("error", args)?)?;
    Err(ValueError::InvalidArgument(message.to_string()))
}

/// Dispatch string functions; `origin` follows the worksheet `ORIGIN` for indices.
pub(crate) fn dispatch(
    name: &str,
    args: &[Value],
    origin: i64,
) -> Option<Result<Value, ValueError>> {
    let result = match name {
        "strlen" => string_length(args),
        "substr" => substring(args, origin),
        "concat" => concatenate(args),
        "search" => search_string(args, origin),
        "num2str" => number_to_string(args),
        "str2num" => string_to_number(args),
        "str2vec" => string_to_vector(args),
        "vec2str" => vector_to_string(args),
        "error" => raise_error(args),
        _ => return None,
    };
    Some(result)
}
