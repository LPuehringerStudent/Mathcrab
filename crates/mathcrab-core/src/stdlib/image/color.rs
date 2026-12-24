//! Colour systems and packed colour images.

use crate::error::ValueError;
use crate::stdlib::table::number;
use crate::stdlib::util::{real_integer, three_args, two_args, wrong_arity};
use crate::value::Value;

use super::{Image, MAX_CELLS, index, invalid};

/// A system other than red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorSpace {
    /// Hue in degrees, lightness and saturation from 0 to 255.
    Hls,
    /// Hue in degrees, saturation and value from 0 to 255.
    Hsv,
    /// American television, from 0 to 1.
    Yiq,
    /// Digital television, from 16 to 240.
    Ycbcr,
}

type Mix = [[f64; 3]; 3];

const TO_YIQ: Mix = [
    [0.2989, 0.5866, 0.1144],
    [0.5959, -0.2741, -0.3218],
    [0.2113, -0.5227, 0.3113],
];
const TO_YCBCR: Mix = [
    [65.481, 128.553, 24.966],
    [-37.797, -74.203, 112.0],
    [112.0, -93.786, -18.214],
];
const YCBCR_ZERO: [f64; 3] = [16.0, 128.0, 128.0];

fn mixed(mix: &Mix, color: [f64; 3]) -> [f64; 3] {
    mix.map(|row| row[0] * color[0] + row[1] * color[1] + row[2] * color[2])
}

/// The colour that `mix` turns into `color` (Cramer's rule).
fn unmixed(mix: &Mix, color: [f64; 3]) -> [f64; 3] {
    let determinant = |m: &Mix| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let whole = determinant(mix);
    std::array::from_fn(|col| {
        let mut part = *mix;
        for (row, value) in part.iter_mut().zip(color) {
            row[col] = value;
        }
        determinant(&part) / whole
    })
}

/// Convert red, green and blue from 0 to 255.
pub(crate) fn from_rgb(space: ColorSpace, color: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = color;
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let spread = high - low;
    let hue = if spread == 0.0 {
        0.0
    } else if high == r {
        (60.0 * (g - b) / spread).rem_euclid(360.0)
    } else if high == g {
        120.0 + 60.0 * (b - r) / spread
    } else {
        240.0 + 60.0 * (r - g) / spread
    };
    let share = |part: f64, whole: f64| {
        if part == 0.0 {
            0.0
        } else {
            255.0 * part / whole
        }
    };
    match space {
        ColorSpace::Hls => {
            let sum = high + low;
            [hue, sum / 2.0, share(spread, sum.min(510.0 - sum))]
        }
        ColorSpace::Hsv => [hue, share(spread, high), high],
        ColorSpace::Yiq => mixed(&TO_YIQ, color).map(|value| value / 255.0),
        ColorSpace::Ycbcr => {
            let values = mixed(&TO_YCBCR, color);
            std::array::from_fn(|index| YCBCR_ZERO[index] + values[index] / 255.0)
        }
    }
}

/// Convert to red, green and blue: whole numbers from 0 to 255.
pub(crate) fn to_rgb(space: ColorSpace, color: [f64; 3]) -> [f64; 3] {
    let hue_part = |hue: f64, low: f64, high: f64| {
        let hue = hue.rem_euclid(360.0);
        let share = if hue < 60.0 {
            hue / 60.0
        } else if hue < 180.0 {
            1.0
        } else if hue < 240.0 {
            (240.0 - hue) / 60.0
        } else {
            0.0
        };
        low + share * (high - low)
    };
    let from_hue = |hue: f64, low: f64, high: f64| {
        [hue + 120.0, hue, hue - 120.0].map(|hue| hue_part(hue, low, high))
    };
    let rgb = match space {
        ColorSpace::Hls => {
            let [hue, light, saturation] = color;
            let spread = saturation / 255.0 * light.min(255.0 - light);
            from_hue(hue, light - spread, light + spread)
        }
        ColorSpace::Hsv => {
            let [hue, saturation, value] = color;
            from_hue(hue, value * (1.0 - saturation / 255.0), value)
        }
        ColorSpace::Yiq => unmixed(&TO_YIQ, color).map(|value| value * 255.0),
        ColorSpace::Ycbcr => {
            let values = std::array::from_fn(|index| (color[index] - YCBCR_ZERO[index]) * 255.0);
            unmixed(&TO_YCBCR, values)
        }
    };
    rgb.map(|value| value.round().clamp(0.0, 255.0))
}

/// How three channels were given, and how the result should look.
enum Shape {
    /// Three numbers.
    Single,
    /// Three matrices, as arguments or in a vector.
    Separate,
    /// Side by side in one matrix.
    Packed,
}

struct Channels {
    parts: [Image; 3],
    shape: Shape,
}

impl Channels {
    fn new(name: &str, args: &[Value]) -> Result<Self, ValueError> {
        let three = |items: &[Value]| -> Result<Self, ValueError> {
            let [first, second, third] = items else {
                return Err(invalid("a colour has three numbers"));
            };
            let is_number = |item: &Value| matches!(item, Value::Number(_));
            let shape = if items.iter().all(is_number) {
                Shape::Single
            } else {
                Shape::Separate
            };
            let parts = [Image::new(first)?, Image::new(second)?, Image::new(third)?];
            parts[0].same_size(&parts[1])?;
            parts[0].same_size(&parts[2])?;
            Ok(Self { parts, shape })
        };
        match args {
            [Value::Vector(items)] => three(items),
            [Value::Matrix(matrix)] if (matrix.rows, matrix.cols) == (3, 1) => three(&matrix.data),
            [value] => Ok(Self {
                parts: unpacked(&Image::new(value)?)?,
                shape: Shape::Packed,
            }),
            [_, _, _] => three(args),
            _ => Err(wrong_arity(name, "1 or 3", args.len())),
        }
    }

    fn color(&self, index: usize) -> [f64; 3] {
        std::array::from_fn(|channel| self.parts[channel].data[index])
    }

    /// Television colours far outside their range would only give white or
    /// black. A little room is left for rounding.
    fn check_range(&self, space: ColorSpace) -> Result<(), ValueError> {
        let (limits, message) = match space {
            ColorSpace::Yiq => (
                [(-0.01, 1.01), (-0.61, 0.61), (-0.54, 0.54)],
                "Y must be from 0 to 1, I from -0.6 to 0.6 and Q from -0.53 to 0.53",
            ),
            ColorSpace::Ycbcr => (
                [(15.0, 236.0), (15.0, 241.0), (15.0, 241.0)],
                "Y must be from 16 to 235, Cb and Cr from 16 to 240",
            ),
            _ => return Ok(()),
        };
        let is_outside = |(part, (low, high)): (&Image, (f64, f64))| {
            part.data.iter().any(|value| !(low..=high).contains(value))
        };
        if self.parts.iter().zip(limits).any(is_outside) {
            return Err(invalid(message));
        }
        Ok(())
    }

    /// The three channels must be red, green and blue.
    fn check_rgb(&self) -> Result<(), ValueError> {
        let mut pixels = self.parts.iter().flat_map(|part| &part.data);
        if pixels.any(|pixel| !(0.0..=255.0).contains(pixel)) {
            return Err(invalid("red, green and blue must be from 0 to 255"));
        }
        Ok(())
    }

    fn map(mut self, convert: impl Fn([f64; 3]) -> [f64; 3]) -> Self {
        for index in 0..self.parts[0].data.len() {
            let color = convert(self.color(index));
            for (part, value) in self.parts.iter_mut().zip(color) {
                part.data[index] = value;
            }
        }
        self
    }

    fn value(self) -> Result<Value, ValueError> {
        match self.shape {
            Shape::Single => {
                let numbers = self.parts.iter().map(|part| number(part.data[0]));
                Value::vector(numbers.collect::<Result<_, _>>()?)
            }
            Shape::Separate => {
                let parts = self.parts.into_iter().map(Image::value);
                Value::vector(parts.collect::<Result<_, _>>()?)
            }
            Shape::Packed => packed(&self.parts).matrix(),
        }
    }
}

/// The three matrices of a packed image.
fn unpacked(image: &Image) -> Result<[Image; 3], ValueError> {
    if !image.cols.is_multiple_of(3) {
        return Err(invalid(
            "a packed colour image has red, green and blue side by side, so its number of columns is a multiple of 3",
        ));
    }
    let width = image.cols / 3;
    Ok(std::array::from_fn(|channel| {
        Image::from_fn(image.rows, width, |row, col| {
            image.at(row, channel * width + col)
        })
    }))
}

fn packed(parts: &[Image; 3]) -> Image {
    let width = parts[0].cols;
    Image::from_fn(parts[0].rows, 3 * width, |row, col| {
        parts[col / width].at(row, col % width)
    })
}

/// `rgb_to_hls` and its relatives.
pub(super) fn convert(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let channels = Channels::new(name, args)?;
    let to = name.strip_prefix("rgb_to_");
    let space = match to.or_else(|| name.strip_suffix("_to_rgb")) {
        Some("hls") => ColorSpace::Hls,
        Some("hsv") => ColorSpace::Hsv,
        Some("yiq") => ColorSpace::Yiq,
        _ => ColorSpace::Ycbcr,
    };
    if to.is_some() {
        channels.check_rgb()?;
        channels.map(|color| from_rgb(space, color)).value()
    } else {
        channels.check_range(space)?;
        channels.map(|color| to_rgb(space, color)).value()
    }
}

/// `rgb_to_gray(RGB)`.
pub(super) fn gray(args: &[Value]) -> Result<Value, ValueError> {
    let channels = Channels::new("rgb_to_gray", args)?;
    channels.check_rgb()?;
    let [red, green, blue] = &channels.parts;
    let image = Image::from_fn(red.rows, red.cols, |row, col| {
        0.299 * red.at(row, col) + 0.587 * green.at(row, col) + 0.114 * blue.at(row, col)
    });
    match channels.shape {
        Shape::Single => number(image.data[0]),
        _ => image.value(),
    }
}

/// `gray_to_rgb(M, colormap)`: levels without a row in the map stay gray.
pub(super) fn paint(args: &[Value]) -> Result<Value, ValueError> {
    let (image, map) = two_args("gray_to_rgb", args)?;
    let (image, map) = (Image::new(image)?, Image::new(map)?);
    if map.cols != 4 {
        return Err(invalid(
            "the colour map has four columns: the gray level, red, green and blue",
        ));
    }
    if map.data.iter().any(|value| !(0.0..=255.0).contains(value)) {
        return Err(invalid(
            "the values of the colour map must be from 0 to 255",
        ));
    }
    if image.data.len() * 3 > MAX_CELLS {
        return Err(invalid("the image is too large"));
    }
    let mut rows: Vec<&[f64]> = map.data.chunks(4).collect();
    rows.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let part = |channel: usize| {
        image.map(
            |gray| match rows.binary_search_by(|row| row[0].total_cmp(&gray)) {
                Ok(found) => rows[found][channel],
                Err(_) => gray,
            },
        )
    };
    packed(&[part(1), part(2), part(3)]).matrix()
}

/// `subcolor(M, r1, r2, c1, c2)`: a part of all three channels.
pub(super) fn part(args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let [image, top, bottom, left, right] = args else {
        return Err(wrong_arity("subcolor", "5", args.len()));
    };
    let parts = unpacked(&Image::new(image)?)?;
    let span = |first: &Value, last: &Value, count: usize| {
        let first = usize::try_from(index(first, origin)?);
        let last = usize::try_from(index(last, origin)?);
        match (first, last) {
            (Ok(first), Ok(last)) if first <= last && last < count => Ok((first, last)),
            _ => Err(invalid("the rows and columns must lie inside the image")),
        }
    };
    let (top, bottom) = span(top, bottom, parts[0].rows)?;
    let (left, right) = span(left, right, parts[0].cols)?;
    let cut = parts.map(|part| {
        Image::from_fn(bottom - top + 1, right - left + 1, |row, col| {
            part.at(top + row, left + col)
        })
    });
    packed(&cut).matrix()
}

/// Channel 1, 2 or 3, whatever `ORIGIN` is.
fn channel(value: &Value) -> Result<usize, ValueError> {
    match real_integer(value) {
        Ok(number @ 1..=3) => Ok(number as usize - 1),
        _ => Err(invalid("the channel must be 1, 2 or 3")),
    }
}

/// `extract(M, [n])`: one channel, or a vector of all three.
pub(super) fn extract(args: &[Value]) -> Result<Value, ValueError> {
    let (image, wanted) = match args {
        [image] => (image, None),
        [image, wanted] => (image, Some(channel(wanted)?)),
        _ => return Err(wrong_arity("extract", "1 or 2", args.len())),
    };
    let parts = unpacked(&Image::new(image)?)?.map(Image::value);
    let mut parts = parts.into_iter();
    match wanted {
        Some(wanted) => parts.nth(wanted).unwrap_or(Ok(Value::Undefined)),
        None => Value::vector(parts.collect::<Result<_, _>>()?),
    }
}

/// `replace(M, N, n)`: another matrix for one channel.
pub(super) fn replace(args: &[Value]) -> Result<Value, ValueError> {
    let (image, part, wanted) = three_args("replace", args)?;
    let mut parts = unpacked(&Image::new(image)?)?;
    let (part, wanted) = (Image::new(part)?, channel(wanted)?);
    part.same_size(&parts[0])?;
    parts[wanted] = part;
    packed(&parts).matrix()
}
