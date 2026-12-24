//! Brightness: histograms, thresholds, maps and noise.

use std::sync::atomic::AtomicU64;

use crate::error::ValueError;
use crate::stdlib::fitting::FunctionCall;
use crate::stdlib::prob::uniform;
use crate::stdlib::table::elements;
use crate::stdlib::util::{real_number, three_args, two_args, wrong_arity};
use crate::value::Value;

use super::{Image, MAX_CELLS, invalid, one_image, whole};

const WHITE: f64 = 255.0;

/// `addnoise(M, p, n)`: adds or subtracts `n`, each with probability `p/2`.
pub(super) fn add_noise(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let (image, share, noise) = three_args("addnoise", args)?;
    let image = Image::new(image)?;
    let (share, noise) = (real_number(share)?, real_number(noise)?);
    if !(0.0..=1.0).contains(&share) {
        return Err(invalid("the probability must be from 0 to 1"));
    }
    image
        .map(|pixel| {
            let draw = uniform(rng);
            let change = if draw < share / 2.0 {
                noise
            } else if draw < share {
                -noise
            } else {
                0.0
            };
            (pixel + change).clamp(0.0, WHITE)
        })
        .value()
}

/// The threshold that separates dark and bright pixels best, after N. Otsu,
/// "A threshold selection method from gray-level histograms" (1979).
/// Mathcad does not say how it chooses its own, which is lower.
fn best_threshold(image: &Image) -> f64 {
    let mut pixels = image.data.clone();
    pixels.sort_unstable_by(f64::total_cmp);
    let total: f64 = pixels.iter().sum();
    let (mut dark, mut best) = (0.0, (0.0, pixels[0]));
    for index in 1..pixels.len() {
        dark += pixels[index - 1];
        if pixels[index] == pixels[index - 1] {
            continue;
        }
        let (count, rest) = (index as f64, (pixels.len() - index) as f64);
        let spread = count * rest * (dark / count - (total - dark) / rest).powi(2);
        if spread > best.0 {
            best = (spread, pixels[index]);
        }
    }
    best.1
}

/// `binarize(M)`, `binarize(M, t)` or `binarize(M, low, high, in, out)`.
pub(super) fn binarize(args: &[Value]) -> Result<Value, ValueError> {
    let numbers = args.iter().skip(1).map(real_number);
    let numbers = numbers.collect::<Result<Vec<_>, _>>()?;
    let image = args.first().map(Image::new).transpose()?;
    let (image, (low, high, inside, outside)) = match (image, numbers.as_slice()) {
        (Some(image), []) => {
            let threshold = best_threshold(&image);
            (image, (threshold, f64::INFINITY, 1.0, 0.0))
        }
        (Some(image), &[threshold]) => (image, (threshold, f64::INFINITY, 1.0, 0.0)),
        (Some(image), &[low, high, inside, outside]) => (image, (low, high, inside, outside)),
        _ => return Err(wrong_arity("binarize", "1, 2 or 5", args.len())),
    };
    if low > high {
        return Err(invalid("low must not be greater than high"));
    }
    image
        .map(|pixel| {
            if (low..=high).contains(&pixel) {
                inside
            } else {
                outside
            }
        })
        .value()
}

/// An image and the ends of an interval.
fn with_interval(name: &str, args: &[Value]) -> Result<(Image, f64, f64), ValueError> {
    let (image, low, high) = three_args(name, args)?;
    let (low, high) = (real_number(low)?, real_number(high)?);
    if low >= high {
        return Err(invalid("low must be less than high"));
    }
    Ok((Image::new(image)?, low, high))
}

/// `clip(M, low, high)`.
pub(super) fn clip(args: &[Value]) -> Result<Value, ValueError> {
    let (image, low, high) = with_interval("clip", args)?;
    image.map(|pixel| pixel.clamp(low, high)).value()
}

/// `scale(M, low, high)`.
pub(super) fn scale(args: &[Value]) -> Result<Value, ValueError> {
    let (image, low, high) = with_interval("scale", args)?;
    let (smallest, largest) = (image.smallest(), image.largest());
    if smallest == largest {
        return Err(invalid("all values are equal, so they cannot be scaled"));
    }
    image
        .map(|pixel| low + (pixel - smallest) / (largest - smallest) * (high - low))
        .value()
}

/// `threshold(M, t)`: values below `t` become 0.
pub(super) fn threshold(args: &[Value]) -> Result<Value, ValueError> {
    let (image, threshold) = two_args("threshold", args)?;
    let threshold = real_number(threshold)?;
    Image::new(image)?
        .map(|pixel| if pixel >= threshold { pixel } else { 0.0 })
        .value()
}

/// `invertimage(M)`: black becomes white, or the darkest value the brightest
/// one if some are not from 0 to 255.
pub(super) fn invert(args: &[Value]) -> Result<Value, ValueError> {
    let image = one_image("invertimage", args)?;
    let (smallest, largest) = (image.smallest(), image.largest());
    let sum = if smallest >= 0.0 && largest <= WHITE {
        WHITE
    } else {
        smallest + largest
    };
    image.map(|pixel| sum - pixel).value()
}

/// `equalize(M)`: about the same number of pixels for every brightness.
pub(super) fn equalize(args: &[Value]) -> Result<Value, ValueError> {
    let image = one_image("equalize", args)?;
    if image.smallest() < 0.0 || image.largest() > WHITE {
        return Err(invalid("the values must be from 0 to 255"));
    }
    let mut counts = [0_usize; 256];
    for pixel in &image.data {
        counts[*pixel as usize] += 1;
    }
    let mut sum = 0;
    let levels = counts.map(|count| {
        sum += count;
        (WHITE * sum as f64 / image.data.len() as f64).floor()
    });
    image.map(|pixel| levels[pixel as usize]).value()
}

/// `funmap(M, f)`.
pub(super) fn map_function(args: &[Value], call: FunctionCall<'_>) -> Result<Value, ValueError> {
    let (image, function) = two_args("funmap", args)?;
    let (rows, cols, items) = elements(image)?;
    let results = items
        .into_iter()
        .map(|item| call(function, vec![item]))
        .collect::<Result<Vec<_>, _>>()?;
    match image {
        Value::Matrix(_) => Value::matrix(rows, cols, results),
        _ => Value::vector(results),
    }
}

/// `levelmap(M, v)`: each pixel is the position of its new value in `v`,
/// counted from 0 whatever `ORIGIN` is.
pub(super) fn map_levels(args: &[Value]) -> Result<Value, ValueError> {
    let (image, levels) = two_args("levelmap", args)?;
    let (image, levels) = (Image::new(image)?, Image::new(levels)?.data);
    let level = |pixel: f64| {
        let is_index = pixel >= 0.0 && pixel.fract() == 0.0;
        levels.get(pixel as usize).copied().filter(|_| is_index)
    };
    let data = image.data.iter().map(|&pixel| {
        level(pixel).ok_or_else(|| {
            invalid(format!(
                "the vector has {} values, so the image may only have whole numbers from 0 to {}",
                levels.len(),
                levels.len() - 1
            ))
        })
    });
    Image {
        data: data.collect::<Result<_, _>>()?,
        ..image
    }
    .value()
}

/// `imhist(M, n)` from 0 to 255, or `imhist2(M, n)` over the values of `M`.
pub(super) fn histogram(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let (image, bins) = two_args(name, args)?;
    let image = Image::new(image)?;
    let bins = bin_count(bins, 1)?;
    let mut counts = vec![0.0; bins];
    let (low, width) = match name {
        "imhist" => (0.0, 256.0 / bins as f64),
        _ => {
            let low = image.smallest();
            (low, (image.largest() - low) / bins as f64)
        }
    };
    let limited = name == "imhist";
    for pixel in image.data {
        if limited && !(0.0..=WHITE).contains(&pixel) {
            continue;
        }
        let bin = if width > 0.0 {
            (pixel - low) / width
        } else {
            0.0
        };
        counts[(bin as usize).min(bins - 1)] += 1.0;
    }
    Image {
        rows: bins,
        cols: 1,
        data: counts,
    }
    .value()
}

fn bin_count(value: &Value, power: u32) -> Result<usize, ValueError> {
    let bins = whole(value, 1, "the number of bins")?;
    if bins
        .checked_pow(power)
        .is_none_or(|cells| cells > MAX_CELLS)
    {
        return Err(invalid("there are too many bins"));
    }
    Ok(bins)
}

/// `hist2d(M, N, n)`: how many places have a brightness in bin i of `N` and in
/// bin j of `M`. The help of Mathcad has it the other way round, but this is
/// what it calculates.
pub(super) fn histogram_of_two(args: &[Value]) -> Result<Value, ValueError> {
    let (first, second, bins) = three_args("hist2d", args)?;
    let (first, second) = (Image::new(first)?, Image::new(second)?);
    first.same_size(&second)?;
    let bins = bin_count(bins, 2)?;
    let bin = |pixel: f64| {
        let inside = (0.0..=WHITE).contains(&pixel);
        inside.then_some(((pixel * bins as f64 / 256.0) as usize).min(bins - 1))
    };
    let mut counts = Image::filled(bins, bins, 0.0);
    for (&a, &b) in first.data.iter().zip(&second.data) {
        if let (Some(row), Some(col)) = (bin(b), bin(a)) {
            counts.data[row * bins + col] += 1.0;
        }
    }
    counts.matrix()
}
