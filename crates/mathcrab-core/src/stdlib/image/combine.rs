//! Two images made into one.

use crate::error::ValueError;
use crate::stdlib::util::wrong_arity;
use crate::value::Value;

use super::{Image, index, invalid, two_images};

/// `and`, `or`, `mask` and `blend`.
pub(super) fn pixels(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let (first, second) = two_images(name, args)?;
    first.same_size(&second)?;
    let combine: fn(f64, f64) -> f64 = match name {
        "and" => f64::min,
        "or" => f64::max,
        "mask" => |pixel, mask| if mask == 0.0 { 0.0 } else { pixel },
        // The product of the distances from white.
        _ => |a, b| a + b - a * b / 255.0,
    };
    let data = first.data.iter().zip(&second.data);
    Image {
        data: data.map(|(&a, &b)| combine(a, b)).collect(),
        ..first
    }
    .value()
}

/// `putregion(M, N, row, col)`.
pub(super) fn put_region(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let [image, part, row, col] = args else {
        return Err(wrong_arity("putregion", "4", args.len()));
    };
    let (mut image, part) = (Image::new(image)?, Image::new(part)?);
    let place = |value: &Value, count: usize, size: usize| {
        let index = usize::try_from(index(value, origin)?).ok();
        index
            .filter(|index| index + size <= count)
            .ok_or_else(|| invalid("the second image must lie inside the first one"))
    };
    let top = place(row, image.rows, part.rows)?;
    let left = place(col, image.cols, part.cols)?;
    for row in 0..part.rows {
        let start = (top + row) * image.cols + left;
        let source = &part.data[row * part.cols..][..part.cols];
        image.data[start..][..part.cols].copy_from_slice(source);
    }
    image.value()
}
