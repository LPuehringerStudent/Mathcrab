//! Edge finders, smoothing, and filters in the frequency domain.

use std::collections::HashMap;

use crate::error::ValueError;
use crate::stdlib::fitting::FunctionCall;
use crate::stdlib::signal::{C64, dft_2d};
use crate::stdlib::table::number;
use crate::stdlib::util::{real_integer, real_number, three_args, wrong_arity};
use crate::value::Value;

use super::{Image, check_work, invalid, one_image, two_images};

type Kernel = [[f64; 3]; 3];

/// Sum of the pixels around one, weighted with `kernel`. Outside is black.
fn around(image: &Image, row: usize, col: usize, kernel: &Kernel) -> f64 {
    let mut sum = 0.0;
    for (r, weights) in kernel.iter().enumerate() {
        for (c, weight) in weights.iter().enumerate() {
            let at = |index: usize, step: usize| (index + step) as isize - 1;
            sum += weight * image.get(at(row, r), at(col, c)).unwrap_or(0.0);
        }
    }
    sum
}

fn transposed(kernel: &Kernel) -> Kernel {
    std::array::from_fn(|row| std::array::from_fn(|col| kernel[col][row]))
}

/// The kernel with its outer weights moved on by one place clockwise.
fn turned(kernel: &Kernel) -> Kernel {
    const RING: [(usize, usize); 8] = [
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 2),
        (2, 2),
        (2, 1),
        (2, 0),
        (1, 0),
    ];
    let mut result = *kernel;
    for (index, &(row, col)) in RING.iter().enumerate() {
        let (to_row, to_col) = RING[(index + 1) % 8];
        result[to_row][to_col] = kernel[row][col];
    }
    result
}

/// Length of the gradient given by a kernel and the same one for columns.
fn gradient(image: &Image, side: f64) -> Image {
    let rows = [[1.0, side, 1.0], [0.0; 3], [-1.0, -side, -1.0]];
    let cols = transposed(&rows);
    Image::from_fn(image.rows, image.cols, |row, col| {
        around(image, row, col, &rows).hypot(around(image, row, col, &cols)) / (2.0 + side)
    })
}

/// The strongest answer to a kernel in its eight directions.
fn compass(image: &Image, kernel: Kernel, scale: f64) -> Image {
    let mut kernels = [kernel; 8];
    for index in 1..8 {
        kernels[index] = turned(&kernels[index - 1]);
    }
    Image::from_fn(image.rows, image.cols, |row, col| {
        let answers = kernels.iter().map(|k| around(image, row, col, k));
        answers.map(f64::abs).fold(0.0, f64::max) / scale
    })
}

/// The functions that only have an image as their argument.
pub(super) fn simple(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let image = one_image(name, args)?;
    let (rows, cols) = (image.rows, image.cols);
    let before = |row: usize, col: usize| {
        image
            .get(row as isize - 1, col as isize)
            .unwrap_or_default()
    };
    let result = match name {
        "sobel" => gradient(&image, 2.0),
        "prewitt" => gradient(&image, 1.0),
        "freichen" => gradient(&image, std::f64::consts::SQRT_2),
        "roberts" => Image::from_fn(rows, cols, |row, col| {
            let above = |col| image.get(row as isize - 1, col).unwrap_or(0.0);
            let (pixel, col) = (image.at(row, col), col as isize);
            (pixel - above(col - 1)).hypot(pixel - above(col + 1))
        }),
        "kirsch" => compass(
            &image,
            [[5.0, 5.0, 5.0], [-3.0, 0.0, -3.0], [-3.0, -3.0, -3.0]],
            15.0,
        ),
        "robinson3" => compass(&image, [[1.0; 3], [0.0; 3], [-1.0; 3]], 3.0),
        "robinson5" => compass(&image, [[1.0, 2.0, 1.0], [0.0; 3], [-1.0, -2.0, -1.0]], 4.0),
        "compgrad" => compass(&image, [[1.0; 3], [1.0, -2.0, 1.0], [-1.0; 3]], 5.0),
        "rowgrad" => Image::from_fn(rows, cols, |row, col| match row {
            0 => 0.0,
            _ => image.at(row, col) - before(row, col),
        }),
        "colgrad" => Image::from_fn(rows, cols, |row, col| match col {
            0 => 0.0,
            _ => image.at(row, col) - image.at(row, col - 1),
        }),
        "centsmooth" => {
            let kernel = [[1.0; 3], [1.0, 2.0, 1.0], [1.0; 3]];
            let ones = Image::filled(rows, cols, 1.0);
            Image::from_fn(rows, cols, |row, col| {
                around(&image, row, col, &kernel) / around(&ones, row, col, &kernel)
            })
        }
        _ => {
            let window: Vec<(isize, isize)> = (-1..=1)
                .flat_map(|row| (-1..=1).map(move |col| (row, col)))
                .collect();
            let median = quantile_around(&image, &window, 0.5);
            Image::from_fn(rows, cols, |row, col| {
                median.at(row, col) - image.at(row, col)
            })
        }
    };
    result.value()
}

/// The `quantile` of the pixels at `offsets` around each pixel. Only pixels
/// inside the image count.
fn quantile_around(image: &Image, offsets: &[(isize, isize)], quantile: f64) -> Image {
    let mut near = Vec::with_capacity(offsets.len());
    let mut data = Vec::with_capacity(image.data.len());
    for row in 0..image.rows as isize {
        for col in 0..image.cols as isize {
            near.clear();
            near.extend((offsets.iter()).filter_map(|(r, c)| image.get(row + r, col + c)));
            near.sort_unstable_by(f64::total_cmp);
            data.push(if near.is_empty() {
                0.0
            } else {
                let place = quantile * (near.len() - 1) as f64;
                let (low, high) = (near[place as usize], near[place.ceil() as usize]);
                low + place.fract() * (high - low)
            });
        }
    }
    Image { data, ..*image }
}

/// `quantfilt(M, elem, quantile)`.
pub(super) fn quantile(args: &[Value]) -> Result<Value, ValueError> {
    let (image, element, quantile) = three_args("quantfilt", args)?;
    let (image, element) = (Image::new(image)?, Image::new(element)?);
    let quantile = real_number(quantile)?;
    if !(0.0..=1.0).contains(&quantile) {
        return Err(invalid("the quantile must be from 0 to 1"));
    }
    let center = ((element.rows / 2) as isize, (element.cols / 2) as isize);
    let mut offsets = Vec::new();
    for row in 0..element.rows {
        for col in 0..element.cols {
            if element.at(row, col) > 0.0 {
                offsets.push((row as isize - center.0, col as isize - center.1));
            }
        }
    }
    if offsets.is_empty() {
        return Err(invalid("the neighborhood needs a positive element"));
    }
    check_work(image.data.len(), offsets.len())?;
    quantile_around(&image, &offsets, quantile).value()
}

/// Adaptive Wiener filter for white noise (J. S. Lim, "Two-Dimensional Signal
/// and Image Processing", 1990). The noise is the mean of all local variances.
pub(super) fn wiener(args: &[Value]) -> Result<Value, ValueError> {
    let (image, height, width) = three_args("wiener2d", args)?;
    let image = Image::new(image)?;
    let odd = |value: &Value| match real_integer(value) {
        Ok(size) if size > 0 && size % 2 == 1 => Ok(size as usize),
        _ => Err(invalid("the size of the window must be odd")),
    };
    let (height, width) = (odd(height)?, odd(width)?);
    if height > image.rows || width > image.cols {
        return Err(invalid("the window is larger than the image"));
    }
    // Sums of all pixels above and left make each window four look-ups.
    let table = |value: &dyn Fn(f64) -> f64| {
        let mut sums = Image::filled(image.rows + 1, image.cols + 1, 0.0);
        for row in 0..image.rows {
            let mut line = 0.0;
            for col in 0..image.cols {
                line += value(image.at(row, col));
                let above = sums.at(row, col + 1);
                sums.data[(row + 1) * (image.cols + 1) + col + 1] = above + line;
            }
        }
        sums
    };
    let count = (height * width) as f64;
    let window = |sums: &Image, row: usize, col: usize| {
        let top = row.saturating_sub(height / 2);
        let left = col.saturating_sub(width / 2);
        let bottom = (row + height / 2 + 1).min(image.rows);
        let right = (col + width / 2 + 1).min(image.cols);
        (sums.at(bottom, right) - sums.at(top, right) - sums.at(bottom, left) + sums.at(top, left))
            / count
    };
    let (sums, squares) = (table(&|x| x), table(&|x| x * x));
    let mean = Image::from_fn(image.rows, image.cols, |row, col| window(&sums, row, col));
    let variance = Image::from_fn(image.rows, image.cols, |row, col| {
        (window(&squares, row, col) - mean.at(row, col).powi(2)).max(0.0)
    });
    let noise = variance.data.iter().sum::<f64>() / variance.data.len() as f64;
    Image::from_fn(image.rows, image.cols, |row, col| {
        let (mean, variance) = (mean.at(row, col), variance.at(row, col));
        if variance == 0.0 {
            return mean;
        }
        mean + variance / (variance + noise) * (image.at(row, col) - mean)
    })
    .value()
}

/// Edges after J. Canny: derivatives of a smoothed image, the ridges of their
/// length, and hysteresis with two thresholds.
pub(super) fn canny(args: &[Value]) -> Result<Value, ValueError> {
    let [image, sigma, low, high] = args else {
        return Err(wrong_arity("canny", "4", args.len()));
    };
    let image = Image::new(image)?;
    let (sigma, low, high) = (real_number(sigma)?, real_number(low)?, real_number(high)?);
    if sigma <= 0.0 {
        return Err(invalid("sigma must be positive"));
    }
    if low >= high {
        return Err(invalid("low must be less than high"));
    }
    let (rows, cols) = (image.rows, image.cols);
    if rows < 3 || cols < 3 {
        return Image::filled(rows, cols, 0.0).value();
    }
    let radius = (4.0 * sigma).ceil();
    if radius > 1000.0 {
        return Err(invalid("sigma is too large"));
    }
    let radius = radius as isize;
    check_work(image.data.len(), 4 * radius as usize)?;
    let bell: Vec<f64> = (-radius..=radius)
        .map(|x| (-(x as f64 / sigma).powi(2) / 2.0).exp())
        .collect();
    let total: f64 = bell.iter().sum();
    let bell: Vec<f64> = bell.iter().map(|weight| weight / total).collect();
    // Outside, the image goes on with the slope it has at the border, so that
    // the border is no edge itself.
    let smooth = |image: &Image, down: bool| {
        let count = if down { rows } else { cols };
        Image::from_fn(rows, cols, |row, col| {
            let at = |index: isize| {
                let index = index.clamp(0, count as isize - 1) as usize;
                if down {
                    image.at(index, col)
                } else {
                    image.at(row, index)
                }
            };
            let place = if down { row } else { col } as isize;
            let last = count as isize - 1;
            let pixels = (place - radius..=place + radius).map(|index| {
                if index < 0 {
                    2.0 * at(0) - at(-index)
                } else if index > last {
                    2.0 * at(last) - at(2 * last - index)
                } else {
                    at(index)
                }
            });
            pixels
                .zip(&bell)
                .map(|(pixel, weight)| pixel * weight)
                .sum()
        })
    };
    let smooth = smooth(&smooth(&image, true), false);
    // Slopes between the pixels and those before them. An edge between two
    // pixels then has one ridge instead of two equal ones.
    let step = |down: bool| {
        Image::from_fn(rows, cols, |row, col| {
            // The first row and column have none, so they get the next one's.
            let (row, col) = (row.max(1), col.max(1));
            let (above, before) = (row - 1, col - 1);
            let ahead = smooth.at(row, col) - smooth.at(above, before);
            let aside = smooth.at(row, before) - smooth.at(above, col);
            (if down { ahead + aside } else { ahead - aside }) / 2.0
        })
    };
    let (dx, dy) = (step(false), step(true));
    let length = Image::from_fn(rows, cols, |row, col| {
        dx.at(row, col).hypot(dy.at(row, col))
    });
    let ridge = |row: usize, col: usize| {
        if row == 0 || col == 0 || row + 1 == rows || col + 1 == cols {
            return false;
        }
        let here = length.at(row, col);
        let (x, y) = (dx.at(row, col), dy.at(row, col));
        if here == 0.0 {
            return false;
        }
        // The nearest of the eight directions; the slope of 22.5° is √2 - 1.
        let limit = std::f64::consts::SQRT_2 - 1.0;
        let across = if x.abs() > limit * y.abs() {
            x.signum()
        } else {
            0.0
        };
        let down = if y.abs() > limit * x.abs() {
            y.signum()
        } else {
            0.0
        };
        let beside = |sign: isize| {
            let place = (
                row as isize + sign * down as isize,
                col as isize + sign * across as isize,
            );
            length.get(place.0, place.1).unwrap_or(0.0)
        };
        // An even slope has no ridge, and rounding must not make one.
        let gain = here * 1e-9;
        here > beside(-1) + gain && here >= beside(1) - gain
    };
    let mut edges = Image::filled(rows, cols, 0.0);
    let mut open = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            if edges.at(row, col) > 0.0 || length.at(row, col) < high || !ridge(row, col) {
                continue;
            }
            edges.data[row * cols + col] = 1.0;
            open.push((row, col));
            while let Some((row, col)) = open.pop() {
                for r in row.saturating_sub(1)..(row + 2).min(rows) {
                    for c in col.saturating_sub(1)..(col + 2).min(cols) {
                        if edges.at(r, c) == 0.0 && length.at(r, c) >= low && ridge(r, c) {
                            edges.data[r * cols + c] = 1.0;
                            open.push((r, c));
                        }
                    }
                }
            }
        }
    }
    edges.value()
}

/// Multiply the spectrum by `gain`, or divide by it. The arguments of `gain`
/// are the distances from frequency zero in both directions.
fn filter(
    image: &Image,
    divide: Option<f64>,
    mut gain: impl FnMut(usize, usize) -> Result<f64, ValueError>,
) -> Result<Value, ValueError> {
    let (rows, cols) = (image.rows, image.cols);
    let mut data: Vec<C64> = image.data.iter().map(|&re| C64 { re, im: 0.0 }).collect();
    dft_2d(&mut data, rows, cols, -1.0)?;
    for row in 0..rows {
        for col in 0..cols {
            let mut gain = gain(row.min(rows - row), col.min(cols - col))?;
            if let Some(instead) = divide {
                gain = if gain == 0.0 { instead } else { gain }.recip();
                if !gain.is_finite() {
                    return Err(invalid(
                        "the filter is zero at some frequencies; give a third argument above zero",
                    ));
                }
            }
            let value = &mut data[row * cols + col];
            *value = value.scale(gain);
        }
    }
    dft_2d(&mut data, rows, cols, 1.0)?;
    let scale = 1.0 / data.len() as f64;
    Image {
        data: data.iter().map(|value| value.re * scale).collect(),
        ..*image
    }
    .value()
}

/// What to divide by at frequencies that a filter removes.
fn floor(args: &[Value]) -> Result<f64, ValueError> {
    let floor = args.first().map_or(Ok(1e-5), real_number)?;
    if floor < 0.0 {
        return Err(invalid("the third argument must not be negative"));
    }
    Ok(floor)
}

/// `funconv(M, f)` and `funcdeconv(M, f, [w])`. The argument of `f` is the
/// frequency: 0 for the mean, 1 for the highest one in both directions.
pub(super) fn by_function(
    args: &[Value],
    divide: bool,
    call: FunctionCall<'_>,
) -> Result<Value, ValueError> {
    let (image, function, rest) = match args {
        [image, function] => (image, function, &[][..]),
        [image, function, _] if divide => (image, function, &args[2..]),
        _ if divide => return Err(wrong_arity("funcdeconv", "2 or 3", args.len())),
        _ => return Err(wrong_arity("funconv", "2", args.len())),
    };
    let image = Image::new(image)?;
    if image.rows < 3 || image.cols < 3 {
        return Err(invalid("the image must have at least 3 rows and 3 columns"));
    }
    let highest = (image.rows / 2).pow(2) + (image.cols / 2).pow(2);
    let mut known = HashMap::new();
    let divide = if divide { Some(floor(rest)?) } else { None };
    filter(&image, divide, |row, col| {
        let square = row * row + col * col;
        if let Some(&gain) = known.get(&square) {
            return Ok(gain);
        }
        let frequency = (square as f64 / highest as f64).sqrt();
        let gain = real_number(&call(function, vec![number(frequency)?])?)?;
        known.insert(square, gain);
        Ok(gain)
    })
}

/// `matconv(M, N)` and `matdeconv(M, N, [w])`. `N` has the gain from frequency
/// zero in its first element to the highest one in its last.
pub(super) fn by_matrix(args: &[Value], divide: bool) -> Result<Value, ValueError> {
    let name = if divide { "matdeconv" } else { "matconv" };
    let ((image, gains), rest) = match args {
        [_, _] => (two_images(name, args)?, &[][..]),
        [_, _, _] if divide => (two_images(name, &args[..2])?, &args[2..]),
        _ => {
            let expected = if divide { "2 or 3" } else { "2" };
            return Err(wrong_arity(name, expected, args.len()));
        }
    };
    let size = (image.rows / 2 + 1, image.cols / 2 + 1);
    if (gains.rows, gains.cols) != size {
        return Err(invalid(format!(
            "the filter for this image must have {} rows and {} columns",
            size.0, size.1
        )));
    }
    let divide = if divide { Some(floor(rest)?) } else { None };
    filter(&image, divide, |row, col| Ok(gains.at(row, col)))
}
