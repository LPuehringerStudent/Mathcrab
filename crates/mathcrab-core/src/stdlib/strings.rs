//! String manipulation and conversion built-ins.

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::{Value, ValueKind};

use super::util::{one_arg, real_f64, real_integer, string_ref, three_args, wrong_arity};

#[inline(never)]
pub(crate) fn dispatch(
    name: &str,
    args: &[Value],
    origin: i64,
) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "strlen" => builtin_strlen(args),
        "substr" => builtin_substr(args, origin),
        "concat" => builtin_concat(args),
        "search" => builtin_search(args, origin),
        "num2str" => builtin_num2str(args),
        "str2num" => builtin_str2num(args),
        "str2vec" => builtin_str2vec(args),
        "vec2str" => builtin_vec2str(args),
        "format" => super::format::builtin_format(&super::columns_as_vectors(args)),
        "time" => builtin_time(args),
        "error" => builtin_error(args),
        _ => return None,
    })
}

/// Seconds since the start of 1970. The argument has no effect on it.
fn builtin_time(args: &[Value]) -> Result<Value, ValueError> {
    one_arg("time", args)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    real_f64(now.map_or(0.0, |elapsed| elapsed.as_millis() as f64 / 1000.0))
}

fn builtin_strlen(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("strlen", args)?;
    let text = string_ref(value)?;
    real_f64(text.chars().count() as f64)
}

fn builtin_substr(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let (s_arg, pos_arg, n_arg) = three_args("substr", args)?;
    let text = string_ref(s_arg)?;
    let pos = real_integer(pos_arg)?;
    let n = real_integer(n_arg)?;
    if n < 0 {
        return Err(ValueError::InvalidArgument("must be non-negative".into()));
    }
    let chars: Vec<char> = text.chars().collect();
    let start = pos - origin;
    if start < 0 || start as usize > chars.len() {
        return Err(ValueError::InvalidArgument("index out of bounds".into()));
    }
    let start = start as usize;
    let remaining = chars.len() - start;
    let take = usize::try_from(n).unwrap_or(usize::MAX).min(remaining);
    let result: String = chars[start..start + take].iter().collect();
    Ok(Value::String(result))
}

fn builtin_concat(args: &[Value]) -> Result<Value, ValueError> {
    if args.is_empty() {
        return Err(wrong_arity("concat", "at least 1", 0));
    }
    let mut result = String::new();
    for arg in args {
        result.push_str(string_ref(arg)?);
    }
    Ok(Value::String(result))
}

fn builtin_search(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let (s_arg, sub_arg, start_arg) = three_args("search", args)?;
    let text = string_ref(s_arg)?;
    let sub = string_ref(sub_arg)?;
    let start = real_integer(start_arg)?;
    let chars: Vec<char> = text.chars().collect();
    let sub_chars: Vec<char> = sub.chars().collect();
    let start_index = start - origin;
    if start_index < 0 || start_index as usize > chars.len() {
        return Err(ValueError::InvalidArgument("index out of bounds".into()));
    }
    let start_index = start_index as usize;
    let found = if sub_chars.is_empty() {
        Some(start_index)
    } else if sub_chars.len() > chars.len() - start_index {
        None
    } else {
        (start_index..=chars.len() - sub_chars.len())
            .find(|&idx| chars[idx..idx + sub_chars.len()] == sub_chars[..])
    };
    let result = match found {
        Some(index) => origin + index as i64,
        None => origin.saturating_sub(1),
    };
    real_f64(result as f64)
}

fn builtin_num2str(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("num2str", args)?;
    let number = match value {
        Value::Number(number) => *number,
        Value::Quantity(q) => q.value,
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a scalar",
                found: other.kind(),
            });
        }
    };
    Ok(Value::String(format_g15_number(number)))
}

fn format_g15_real(x: f64) -> String {
    if !x.is_finite() {
        return if x.is_nan() {
            "NaN".to_string()
        } else if x > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    let x = if x == 0.0 { 0.0 } else { x };
    if x == 0.0 {
        return "0".to_string();
    }
    let exp = x.abs().log10().floor() as i32;
    if (-4..15).contains(&exp) {
        let frac = (14 - exp).max(0) as usize;
        let raw = format!("{x:.frac$}");
        let mut trimmed = if raw.contains('.') {
            raw.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            raw
        };
        if trimmed == "-0" {
            trimmed = "0".to_string();
        }
        trimmed
    } else {
        let raw = format!("{x:.14e}");
        let Some((mantissa, exponent)) = raw.split_once('e') else {
            return raw;
        };
        let mantissa = if mantissa.contains('.') {
            mantissa.trim_end_matches('0').trim_end_matches('.')
        } else {
            mantissa
        };
        let exponent_value = exponent.parse::<i32>().unwrap_or(0);
        format!("{mantissa}E{exponent_value:+03}")
    }
}

pub(super) fn format_g15_number(number: Number) -> String {
    match number {
        Number::Real(x) => format_g15_real(x),
        Number::Complex(c) => {
            if c.re == 0.0 {
                format!("{}i", format_g15_real(c.im))
            } else if c.im < 0.0 {
                format!("{} - {}i", format_g15_real(c.re), format_g15_real(-c.im))
            } else {
                format!("{} + {}i", format_g15_real(c.re), format_g15_real(c.im))
            }
        }
    }
}

fn parse_real_literal(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let last = trimmed.chars().last()?;
    let base = match last {
        'b' | 'B' => Some(2),
        'o' | 'O' => Some(8),
        'h' | 'H' => Some(16),
        _ => None,
    };
    if let Some(base) = base {
        let body = &trimmed[..trimmed.len() - 1];
        let (negative, digits) = match body.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, body.strip_prefix('+').unwrap_or(body)),
        };
        if digits.is_empty() || digits.contains('.') {
            return None;
        }
        let value = u128::from_str_radix(digits, base).ok()? as f64;
        let signed = if negative { -value } else { value };
        return signed.is_finite().then_some(signed);
    }
    let value = trimmed.parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

fn parse_number_literal(text: &str) -> Option<Number> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with('i') || lower.ends_with('j') {
        let body = trimmed[..trimmed.len() - 1].trim();
        if body.is_empty() || body == "+" {
            return Number::complex(0.0, 1.0).ok();
        }
        if body == "-" {
            return Number::complex(0.0, -1.0).ok();
        }
        let chars: Vec<(usize, char)> = body.char_indices().collect();
        let mut split = None;
        for index in 1..chars.len() {
            let (byte_index, ch) = chars[index];
            if (ch == '+' || ch == '-') && !matches!(chars[index - 1].1, 'e' | 'E') {
                split = Some(byte_index);
            }
        }
        if let Some(byte_index) = split {
            let left = &body[..byte_index];
            let sign_char = body[byte_index..].chars().next()?;
            let right = body[byte_index + sign_char.len_utf8()..].trim_start();
            let re = parse_real_literal(left)?;
            let signed_right = format!("{sign_char}{right}");
            let im = parse_real_literal(&signed_right)?;
            return Number::complex(re, im).ok();
        }
        let im = parse_real_literal(body)?;
        return Number::complex(0.0, im).ok();
    }
    let re = parse_real_literal(trimmed)?;
    Number::real(re).ok()
}

fn builtin_str2num(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("str2num", args)?;
    let text = string_ref(value)?;
    parse_number_literal(text)
        .map(Value::Number)
        .ok_or_else(|| ValueError::InvalidArgument("invalid argument".into()))
}

fn builtin_str2vec(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("str2vec", args)?;
    let text = string_ref(value)?;
    if text.is_empty() {
        return real_f64(0.0);
    }
    let mut data = Vec::with_capacity(text.chars().count());
    for ch in text.chars() {
        data.push(Value::Number(Number::Real(ch as u32 as f64)));
    }
    Value::vector(data)
}

fn builtin_vec2str(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("vec2str", args)?;
    if let Value::Number(Number::Real(x)) = value
        && *x == 0.0
    {
        return Ok(Value::String(String::new()));
    }
    let items = match value {
        Value::Vector(items) => items,
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a real vector",
                found: other.kind(),
            });
        }
    };
    let mut output = String::with_capacity(items.len());
    for item in items {
        let x = match item {
            Value::Number(Number::Real(x)) => *x,
            Value::Number(Number::Complex(_)) => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real vector",
                    found: ValueKind::Number,
                });
            }
            other => {
                return Err(ValueError::TypeMismatch {
                    expected: "a real vector",
                    found: other.kind(),
                });
            }
        };
        // Reference `Efi.Core::vec2str` accepts the same UTF-16-compatible
        // code ranges and converts each accepted entry to a char.
        let allowed = x == 9.0
            || x == 10.0
            || x == 13.0
            || (32.0..=55295.0).contains(&x)
            || (57344.0..=65533.0).contains(&x);
        if !allowed {
            return Err(ValueError::InvalidArgument("bad string character".into()));
        }
        let code = x.trunc() as u32;
        let Some(ch) = char::from_u32(code) else {
            return Err(ValueError::InvalidArgument("bad string character".into()));
        };
        output.push(ch);
    }
    Ok(Value::String(output))
}

fn builtin_error(args: &[Value]) -> Result<Value, ValueError> {
    let value = one_arg("error", args)?;
    let text = string_ref(value)?;
    Err(ValueError::InvalidArgument(text.to_string()))
}
