//! Image processing: filters, edges, morphology, shapes, histograms, geometry
//! and colours of images in matrices.
//!
//! A grayscale image is a matrix of numbers, usually from 0 to 255. A colour
//! image is packed: the matrices of its three channels stand side by side.
//! The functions follow the documented behaviour of Mathcad Prime, and the
//! tests compare them with values calculated by it. Where the results differ
//! on purpose, the code says so.

use std::sync::atomic::AtomicU64;

use crate::error::ValueError;
use crate::value::Value;

use super::fitting::FunctionCall;
use super::table::number;
use super::util::{one_arg, real_integer, real_number, sentinel_arg, two_args};

mod color;
mod combine;
mod filters;
mod geometry;
mod intensity;
mod morphology;
mod shapes;

pub(crate) use color::{ColorSpace, from_rgb, to_rgb};

/// Most values a result of these functions may have.
const MAX_CELLS: usize = 4_000_000;

fn invalid(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Dispatch by lowercase name, with `call` for functions of the worksheet.
pub(crate) fn dispatch(
    name: &str,
    args: &[Value],
    origin: i64,
    rng: &AtomicU64,
    call: FunctionCall<'_>,
) -> Option<Result<Value, ValueError>> {
    let run: &dyn Fn() -> Result<Value, ValueError> = match name {
        "sobel" | "prewitt" | "freichen" | "roberts" | "kirsch" | "robinson3" | "robinson5"
        | "compgrad" | "rowgrad" | "colgrad" | "centsmooth" | "getnoise" => {
            &|| filters::simple(name, args)
        }
        "canny" => &|| filters::canny(args),
        "quantfilt" => &|| filters::quantile(args),
        "wiener2d" => &|| filters::wiener(args),
        "funconv" => &|| filters::by_function(args, false, call),
        "funcdeconv" => &|| filters::by_function(args, true, call),
        "matconv" => &|| filters::by_matrix(args, false),
        "matdeconv" => &|| filters::by_matrix(args, true),
        "erode" | "dilate" => &|| morphology::binary(name, args, origin),
        "open" | "close" => &|| morphology::binary_pair(name, args),
        "gray_erode" | "gray_dilate" => &|| morphology::gray(name, args, origin),
        "gray_open" | "gray_close" => &|| morphology::gray_pair(name, args),
        "thin" => &|| morphology::thin(args),
        "skeleton" => &|| morphology::skeleton(args),
        "concomp" => &|| shapes::components(args),
        "cnvxhull" => &|| shapes::convex_hull(args),
        "distform" => &|| shapes::distances(args),
        "moment_invariant" => &|| shapes::invariants(args),
        "shape_features" => &|| shapes::features(args),
        "reg_grow" => &|| shapes::grow_regions(args),
        "addnoise" => &|| intensity::add_noise(args, rng),
        "binarize" => &|| intensity::binarize(args),
        "clip" => &|| intensity::clip(args),
        "equalize" => &|| intensity::equalize(args),
        "funmap" => &|| intensity::map_function(args, call),
        "hist2d" => &|| intensity::histogram_of_two(args),
        "imhist" | "imhist2" => &|| intensity::histogram(name, args),
        "invertimage" => &|| intensity::invert(args),
        "levelmap" => &|| intensity::map_levels(args),
        "scale" => &|| intensity::scale(args),
        "threshold" => &|| intensity::threshold(args),
        "and" | "or" | "mask" | "blend" => &|| combine::pixels(name, args),
        "putregion" => &|| combine::put_region(args, origin),
        "horzflip" | "vertflip" | "center" => &|| geometry::rearrange(name, args),
        "rotate" => &|| geometry::rotate(args),
        "translate" => &|| geometry::translate(args),
        "zoom" => &|| geometry::zoom(args),
        "subcolor" => &|| color::part(args, origin),
        "extract" => &|| color::extract(args),
        "replace" => &|| color::replace(args),
        "gray_to_rgb" => &|| color::paint(args),
        "rgb_to_gray" => &|| color::gray(args),
        "rgb_to_hls" | "rgb_to_hsv" | "rgb_to_yiq" | "rgb_to_ycbcr" | "hls_to_rgb"
        | "hsv_to_rgb" | "yiq_to_rgb" | "ycbcr_to_rgb" => &|| color::convert(name, args),
        _ => return None,
    };
    Some(sentinel_arg(args).map_or_else(run, Ok))
}

/// A matrix of plain numbers, row by row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Image {
    rows: usize,
    cols: usize,
    data: Vec<f64>,
}

impl Image {
    /// The numbers of a matrix, a vector or a single number.
    pub(crate) fn new(value: &Value) -> Result<Self, ValueError> {
        let numbers = |items: &[Value]| -> Result<Vec<f64>, ValueError> {
            items.iter().map(real_number).collect()
        };
        match value {
            Value::Matrix(matrix) => Ok(Self {
                rows: matrix.rows,
                cols: matrix.cols,
                data: numbers(&matrix.data)?,
            }),
            Value::Vector(items) if !items.is_empty() => Ok(Self {
                rows: items.len(),
                cols: 1,
                data: numbers(items)?,
            }),
            Value::Number(_) | Value::Bool(_) => Ok(Self {
                rows: 1,
                cols: 1,
                data: vec![real_number(value)?],
            }),
            Value::Range(range) => {
                let items = (0..range.len()).map(|index| range.element(index));
                Self::new(&Value::Vector(items.collect::<Result<_, _>>()?))
            }
            other => Err(ValueError::TypeMismatch {
                expected: "a matrix of numbers",
                found: other.kind(),
            }),
        }
    }

    /// An image from its pixels, row by row.
    pub(crate) fn from_pixels(rows: usize, cols: usize, data: Vec<f64>) -> Self {
        debug_assert_eq!(data.len(), rows * cols);
        Self { rows, cols, data }
    }

    /// The pixels row by row.
    pub(crate) fn pixels(&self) -> &[f64] {
        &self.data
    }

    /// Numbers of rows and columns.
    pub(crate) fn size(&self) -> (usize, usize) {
        (self.rows, self.cols)
    }

    fn filled(rows: usize, cols: usize, value: f64) -> Self {
        Self {
            rows,
            cols,
            data: vec![value; rows * cols],
        }
    }

    fn from_fn(rows: usize, cols: usize, value: impl Fn(usize, usize) -> f64) -> Self {
        let mut data = Vec::with_capacity(rows * cols);
        for row in 0..rows {
            data.extend((0..cols).map(|col| value(row, col)));
        }
        Self { rows, cols, data }
    }

    fn map(&self, value: impl Fn(f64) -> f64) -> Self {
        Self {
            rows: self.rows,
            cols: self.cols,
            data: self.data.iter().map(|&x| value(x)).collect(),
        }
    }

    fn at(&self, row: usize, col: usize) -> f64 {
        self.data[row * self.cols + col]
    }

    /// The pixel, or `None` outside the image.
    fn get(&self, row: isize, col: isize) -> Option<f64> {
        let row = usize::try_from(row).ok().filter(|&row| row < self.rows)?;
        let col = usize::try_from(col).ok().filter(|&col| col < self.cols)?;
        Some(self.at(row, col))
    }

    fn same_size(&self, other: &Self) -> Result<(), ValueError> {
        if (self.rows, self.cols) != (other.rows, other.cols) {
            return Err(invalid("the images must have the same size"));
        }
        Ok(())
    }

    fn smallest(&self) -> f64 {
        self.data.iter().copied().fold(f64::INFINITY, f64::min)
    }

    fn largest(&self) -> f64 {
        self.data.iter().copied().fold(f64::NEG_INFINITY, f64::max)
    }

    /// The same data as a matrix.
    pub(crate) fn matrix(self) -> Result<Value, ValueError> {
        let data = self.data.into_iter().map(number);
        Value::matrix(self.rows, self.cols, data.collect::<Result<_, _>>()?)
    }

    /// The same data as a matrix, or as a vector if there is only one column.
    fn value(self) -> Result<Value, ValueError> {
        if self.cols > 1 {
            return self.matrix();
        }
        let data = self.data.into_iter().map(number);
        Value::vector(data.collect::<Result<_, _>>()?)
    }
}

/// The result of a function with one image as its argument.
fn one_image(name: &str, args: &[Value]) -> Result<Image, ValueError> {
    Image::new(one_arg(name, args)?)
}

fn two_images(name: &str, args: &[Value]) -> Result<(Image, Image), ValueError> {
    let (first, second) = two_args(name, args)?;
    Ok((Image::new(first)?, Image::new(second)?))
}

/// A whole number of at least `least`.
fn whole(value: &Value, least: i64, what: &str) -> Result<usize, ValueError> {
    let number = real_integer(value).ok().filter(|&number| number >= least);
    number
        .and_then(|number| usize::try_from(number).ok())
        .ok_or_else(|| invalid(format!("{what} must be a whole number of at least {least}")))
}

/// A position in an array, counted from `ORIGIN`.
fn index(value: &Value, origin: i64) -> Result<isize, ValueError> {
    let index = real_integer(value)?.checked_sub(origin);
    index
        .and_then(|index| isize::try_from(index).ok())
        // Far enough from the ends that sums of positions cannot overflow.
        .filter(|index| index.unsigned_abs() < 1 << 30)
        .ok_or_else(|| invalid("the position is too large"))
}

/// Refuse images and windows that would take minutes.
fn check_work(pixels: usize, window: usize) -> Result<(), ValueError> {
    if pixels.saturating_mul(window) > 500_000_000 {
        return Err(invalid("the window is too large for this image"));
    }
    Ok(())
}
