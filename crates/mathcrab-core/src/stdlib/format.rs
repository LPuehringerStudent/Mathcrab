//! `format`: values written into a text.

use crate::error::ValueError;
use crate::value::{Matrix, QuantityValue, Value};

use super::strings::format_g15_number;
use super::util::wrong_arity;

/// `format("x is {0}", x)`. One value without a text is written on its own.
pub(super) fn builtin_format(args: &[Value]) -> Result<Value, ValueError> {
    let (template, values) = match args {
        [Value::String(template), values @ ..] => (template.as_str(), values),
        [value] => ("{0}", std::slice::from_ref(value)),
        [] => return Err(wrong_arity("format", "1 or more", 0)),
        [other, ..] => {
            return Err(ValueError::TypeMismatch {
                expected: "a string",
                found: other.kind(),
            });
        }
    };
    let values = values
        .iter()
        .map(|value| write_value(value, false))
        .collect::<Result<Vec<_>, _>>()?;
    fill(template, &values).map(Value::String)
}

/// Replaces `{0}`, `{1}`, … in `template`. `{{` and `}}` are single braces.
/// A width as in `{0,8}` or `{0,-8}` pads on the left or right.
fn fill(template: &str, values: &[String]) -> Result<String, ValueError> {
    let malformed = || ValueError::InvalidArgument("the text has an unmatched brace".into());
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' if chars.peek() == Some(&c) => {
                chars.next();
                out.push(c);
            }
            '}' => return Err(malformed()),
            '{' => {
                let mut place = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some('{') | None => return Err(malformed()),
                        Some(c) => place.push(c),
                    }
                }
                // What follows a colon formats numbers, and the values are
                // text by now.
                let place = place.split(':').next().unwrap_or_default();
                let (index, width) = place.split_once(',').unwrap_or((place, "0"));
                let index: usize = index.trim().parse().map_err(|_| malformed())?;
                let width: i16 = width.trim().parse().map_err(|_| malformed())?;
                let text = values.get(index).ok_or_else(|| {
                    ValueError::InvalidArgument(format!("there is no value for {{{index}}}"))
                })?;
                let padding =
                    usize::from(width.unsigned_abs()).saturating_sub(text.chars().count());
                let padding = " ".repeat(padding);
                if width > 0 {
                    out.push_str(&padding);
                }
                out.push_str(text);
                if width < 0 {
                    out.push_str(&padding);
                }
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

/// Text of a value. `nested` ones are elements of an array, where another
/// array only shows its size.
fn write_value(value: &Value, nested: bool) -> Result<String, ValueError> {
    Ok(match value {
        Value::Number(number) => format_g15_number(*number),
        Value::Quantity(quantity) => write_quantity(quantity),
        Value::Bool(value) => u8::from(*value).to_string(),
        Value::String(text) => format!("\"{text}\""),
        Value::Vector(items) if nested => format!("{{{}}}", items.len()),
        Value::Vector(items) => {
            let list = shortened(items.len(), |index| write_value(&items[index], true))?;
            format!("vector{{{}}} {list}", items.len())
        }
        Value::Matrix(matrix) if nested => format!("{{{},{}}}", matrix.rows, matrix.cols),
        Value::Matrix(matrix) => {
            let list = write_rows(matrix)?;
            format!("matrix{{{},{}}} {list}", matrix.rows, matrix.cols)
        }
        Value::Range(range) => {
            let element = |index| write_value(&range.element(index)?, true);
            let last = element(range.len().saturating_sub(1))?;
            if range.len() < 2 || (range.dim.is_dimensionless() && range.step == 1.0) {
                format!("{}..{last}", element(0)?)
            } else {
                format!("{},{}..{last}", element(0)?, element(1)?)
            }
        }
        Value::Function(function) => function.name.clone().unwrap_or_else(|| "function".into()),
        Value::Error(error) => return Err((**error).clone()),
        Value::Undefined => {
            return Err(ValueError::TypeMismatch {
                expected: "a value",
                found: value.kind(),
            });
        }
    })
}

/// The magnitude in SI units directly followed by their name.
fn write_quantity(quantity: &QuantityValue) -> String {
    let unit = mathcrab_units::canonical_si_unit_for_dimension(quantity.dim)
        .map_or_else(|| quantity.dim.to_string(), str::to_owned);
    format!("{}{unit}", format_g15_number(quantity.value))
}

fn write_rows(matrix: &Matrix) -> Result<String, ValueError> {
    let row = |row: usize| {
        shortened(matrix.cols, |col| {
            write_value(&matrix.data[row * matrix.cols + col], true)
        })
    };
    if matrix.rows > 2 {
        return Ok(format!("[{}, ..., {}]", row(0)?, row(matrix.rows - 1)?));
    }
    shortened(matrix.rows, row)
}

/// Up to three items in full, otherwise the first two and the last one.
fn shortened(
    len: usize,
    item: impl Fn(usize) -> Result<String, ValueError>,
) -> Result<String, ValueError> {
    let items = if len <= 3 {
        (0..len).map(&item).collect::<Result<Vec<_>, _>>()?
    } else {
        vec![item(0)?, item(1)?, "...".into(), item(len - 1)?]
    };
    Ok(format!("[{}]", items.join(", ")))
}
