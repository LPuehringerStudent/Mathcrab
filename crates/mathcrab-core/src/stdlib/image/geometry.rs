//! Flipping, moving, turning and resizing.

use crate::error::ValueError;
use crate::stdlib::util::{real_integer, real_number, three_args, two_args, wrong_arity};
use crate::value::Value;

use super::{Image, MAX_CELLS, invalid, one_image};

/// `horzflip`, `vertflip` and `center`.
pub(super) fn rearrange(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let image = one_image(name, args)?;
    let (rows, cols) = (image.rows, image.cols);
    Image::from_fn(rows, cols, |row, col| match name {
        "horzflip" => image.at(row, cols - 1 - col),
        "vertflip" => image.at(rows - 1 - row, col),
        // Frequency zero of a spectrum goes from the corner to the middle.
        _ => image.at(
            (row + rows.div_ceil(2)) % rows,
            (col + cols.div_ceil(2)) % cols,
        ),
    })
    .value()
}

/// `translate(M, down, right, fill)`.
pub(super) fn translate(args: &[Value]) -> Result<Value, ValueError> {
    let [image, down, right, fill] = args else {
        return Err(wrong_arity("translate", "4", args.len()));
    };
    let image = Image::new(image)?;
    let limit = MAX_CELLS as i64;
    let steps = |value| real_integer(value).map(|steps| steps.clamp(-limit, limit) as isize);
    let (down, right, fill) = (steps(down)?, steps(right)?, real_number(fill)?);
    Image::from_fn(image.rows, image.cols, |row, col| {
        let from = image.get(row as isize - down, col as isize - right);
        from.unwrap_or(fill)
    })
    .value()
}

/// Weight of each source index in the mean that makes one new pixel.
fn shares(from: f64, to: f64, count: usize) -> Vec<(usize, f64)> {
    let first = (from.floor() as usize).min(count - 1);
    let last = (to.ceil() as usize).clamp(first + 1, count);
    let part = |index: usize| (to.min(index as f64 + 1.0) - from.max(index as f64)).max(0.0);
    let total: f64 = (first..last).map(part).sum();
    if total <= 0.0 {
        return vec![(first, 1.0)];
    }
    (first..last)
        .map(|index| (index, part(index) / total))
        .collect()
}

/// `zoom(M, rows, cols)`: every new pixel is the mean of the area it covers.
pub(super) fn zoom(args: &[Value]) -> Result<Value, ValueError> {
    let (image, down, across) = three_args("zoom", args)?;
    let image = Image::new(image)?;
    let axis = |factor: &Value, count: usize| -> Result<Vec<Vec<(usize, f64)>>, ValueError> {
        let factor = real_number(factor)?;
        if factor <= 0.0 {
            return Err(invalid("the factors must be positive"));
        }
        let size = (count as f64 * factor).round().max(1.0);
        if size > MAX_CELLS as f64 {
            return Err(invalid("the image would be too large"));
        }
        let place = |index: usize| (index as f64 / factor).min(count as f64);
        Ok((0..size as usize)
            .map(|index| shares(place(index), place(index + 1), count))
            .collect())
    };
    let (rows, cols) = (axis(down, image.rows)?, axis(across, image.cols)?);
    if rows.len().saturating_mul(cols.len()) > MAX_CELLS {
        return Err(invalid("the image would be too large"));
    }
    Image::from_fn(rows.len(), cols.len(), |row, col| {
        let mut sum = 0.0;
        for (r, down) in &rows[row] {
            for (c, across) in &cols[col] {
                sum += down * across * image.at(*r, *c);
            }
        }
        sum
    })
    .value()
}

/// `rotate(M, angle)`: counterclockwise in degrees around the middle, with
/// room for the whole image. What is outside of it counts as black.
pub(super) fn rotate(args: &[Value]) -> Result<Value, ValueError> {
    let (image, angle) = two_args("rotate", args)?;
    let image = Image::new(image)?;
    let angle = real_number(angle)?.rem_euclid(360.0);
    let (rows, cols) = (image.rows, image.cols);
    // No interpolation for quarter turns.
    if angle % 90.0 == 0.0 {
        let result = match (angle / 90.0) as u8 {
            0 => return image.value(),
            1 => Image::from_fn(cols, rows, |row, col| image.at(col, cols - 1 - row)),
            2 => Image::from_fn(rows, cols, |row, col| {
                image.at(rows - 1 - row, cols - 1 - col)
            }),
            _ => Image::from_fn(cols, rows, |row, col| image.at(rows - 1 - col, row)),
        };
        return result.value();
    }
    let (sin, cos) = angle.to_radians().sin_cos();
    let (height, width) = (rows as f64, cols as f64);
    let new_rows = (height * cos.abs() + width * sin.abs()).round().max(1.0);
    let new_cols = (height * sin.abs() + width * cos.abs()).round().max(1.0);
    if new_rows * new_cols > MAX_CELLS as f64 {
        return Err(invalid("the image would be too large"));
    }
    let middle = |count: f64| (count - 1.0) / 2.0;
    Image::from_fn(new_rows as usize, new_cols as usize, |row, col| {
        let y = row as f64 - middle(new_rows);
        let x = col as f64 - middle(new_cols);
        let from_row = middle(height) + x * sin + y * cos;
        let from_col = middle(width) + x * cos - y * sin;
        let (top, left) = (from_row.floor(), from_col.floor());
        let (down, across) = (from_row - top, from_col - left);
        let pixel = |r: isize, c: isize| {
            let place = (top as isize + r, left as isize + c);
            image.get(place.0, place.1).unwrap_or(0.0)
        };
        (1.0 - down) * ((1.0 - across) * pixel(0, 0) + across * pixel(0, 1))
            + down * ((1.0 - across) * pixel(1, 0) + across * pixel(1, 1))
    })
    .value()
}
