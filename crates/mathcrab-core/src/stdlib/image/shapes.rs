//! Objects in an image: labels, hulls, distances, moments and regions.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BinaryHeap, HashMap};

use crate::error::ValueError;
use crate::stdlib::util::{real_integer, real_number, three_args, two_args, wrong_arity};
use crate::value::Value;

use super::{Image, MAX_CELLS, invalid, one_image, whole};

/// `concomp(M, con, fg)`: numbers the connected objects of the value `fg`,
/// in reading order.
pub(super) fn components(args: &[Value]) -> Result<Value, ValueError> {
    let (image, connected, value) = three_args("concomp", args)?;
    let image = Image::new(image)?;
    let diagonal = match real_integer(connected) {
        Ok(4) => false,
        Ok(8) => true,
        _ => return Err(invalid("the connectivity must be 4 or 8")),
    };
    let value = real_number(value)?;
    let mut labels = Image::filled(image.rows, image.cols, 0.0);
    let (mut count, mut open) = (0.0, Vec::new());
    for start in 0..image.data.len() {
        if image.data[start] != value || labels.data[start] != 0.0 {
            continue;
        }
        count += 1.0;
        labels.data[start] = count;
        open.push(start);
        while let Some(index) = open.pop() {
            let (row, col) = (index / image.cols, index % image.cols);
            for r in row.saturating_sub(1)..(row + 2).min(image.rows) {
                for c in col.saturating_sub(1)..(col + 2).min(image.cols) {
                    let next = r * image.cols + c;
                    if (diagonal || r == row || c == col)
                        && image.data[next] == value
                        && labels.data[next] == 0.0
                    {
                        labels.data[next] = count;
                        open.push(next);
                    }
                }
            }
        }
    }
    labels.value()
}

/// `cnvxhull(M, fg)`: 1 inside the convex hull of all pixels with the value
/// `fg`, else 0. A pixel is a square, and is inside if its middle is.
pub(super) fn convex_hull(args: &[Value]) -> Result<Value, ValueError> {
    let (image, value) = two_args("cnvxhull", args)?;
    let (image, value) = (Image::new(image)?, real_number(value)?);
    // Only the first and last pixel of a row can have corners of the hull.
    // Distances are counted in half pixels, so all of this stays exact.
    let mut points: Vec<(i64, i64)> = Vec::new();
    for (row, pixels) in image.data.chunks(image.cols).enumerate() {
        let first = pixels.iter().position(|&pixel| pixel == value);
        let last = pixels.iter().rposition(|&pixel| pixel == value);
        if let (Some(first), Some(last)) = (first, last) {
            let (top, left, right) = (2 * row as i64, 2 * first as i64, 2 * last as i64);
            for corner in [top - 1, top + 1] {
                points.extend([(corner, left - 1), (corner, right + 1)]);
            }
        }
    }
    let turn = |a: (i64, i64), b: (i64, i64), c: (i64, i64)| {
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    };
    // The points are sorted by row, so each border is a chain down the rows.
    let chain = |side: i64| {
        let mut chain: Vec<(i64, i64)> = Vec::new();
        for &point in &points {
            if let Some(&last) = chain.last()
                && last.0 == point.0
            {
                if (point.1 - last.1) * side <= 0 {
                    continue;
                }
                chain.pop();
            }
            while let [.., a, b] = chain.as_slice()
                && turn(*a, *b, point) * side >= 0
            {
                chain.pop();
            }
            chain.push(point);
        }
        chain
    };
    let mut hull = Image::filled(image.rows, image.cols, 0.0);
    let (left, right) = (chain(-1), chain(1));
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return hull.value();
    };
    // Column of a border in a row, as a fraction.
    let border = |chain: &[(i64, i64)], row: i64| {
        let next = chain.partition_point(|point| point.0 < row);
        let end = chain[next];
        if end.0 == row {
            return (end.1, 1);
        }
        let start = chain[next - 1];
        let height = end.0 - start.0;
        (
            start.1 * height + (row - start.0) * (end.1 - start.1),
            height,
        )
    };
    for row in (first.0 + 1) / 2..=(last.0 - 1) / 2 {
        let (from, height) = border(&left, 2 * row);
        let from = from.div_euclid(2 * height) + 1;
        let (to, height) = border(&right, 2 * row);
        let to = (to - 1).div_euclid(2 * height);
        for col in from..=to {
            hull.data[row as usize * image.cols + col as usize] = 1.0;
        }
    }
    hull.value()
}

/// `distform(M, fg)`: distance from each pixel to the nearest one with the
/// value `fg`. The distances are exact (P. Felzenszwalb and D. Huttenlocher,
/// "Distance Transforms of Sampled Functions", 2012); those of Mathcad are up
/// to 8 % too large.
pub(super) fn distances(args: &[Value]) -> Result<Value, ValueError> {
    let (image, value) = two_args("distform", args)?;
    let (mut image, value) = (Image::new(image)?, real_number(value)?);
    if !image.data.contains(&value) {
        return Err(invalid("no pixel has this foreground value"));
    }
    for pixel in &mut image.data {
        *pixel = if *pixel == value { 0.0 } else { f64::INFINITY };
    }
    let mut line = Vec::new();
    for col in 0..image.cols {
        line.clear();
        line.extend((0..image.rows).map(|row| image.at(row, col)));
        for (row, square) in nearest(&line).into_iter().enumerate() {
            image.data[row * image.cols + col] = square;
        }
    }
    for pixels in image.data.chunks_mut(image.cols) {
        let squares = nearest(pixels);
        pixels.copy_from_slice(&squares);
    }
    image.map(f64::sqrt).value()
}

/// Smallest `(x - i)² + squares[i]` for each position `x`.
fn nearest(squares: &[f64]) -> Vec<f64> {
    // Lowest parabolas, each with the place where it starts to be the lowest.
    let mut lowest: Vec<(usize, f64)> = Vec::new();
    for (index, &height) in squares.iter().enumerate() {
        if height.is_infinite() {
            continue;
        }
        let mut start = f64::NEG_INFINITY;
        while let Some(&(other, from)) = lowest.last() {
            let (x, y) = (index as f64, other as f64);
            start = (height + x * x - squares[other] - y * y) / (2.0 * (x - y));
            if start > from {
                break;
            }
            lowest.pop();
            start = f64::NEG_INFINITY;
        }
        lowest.push((index, start));
    }
    let mut current = 0;
    (0..squares.len())
        .map(|x| {
            if lowest.is_empty() {
                return f64::INFINITY;
            }
            while lowest
                .get(current + 1)
                .is_some_and(|next| next.1 < x as f64)
            {
                current += 1;
            }
            let index = lowest[current].0;
            (x as f64 - index as f64).powi(2) + squares[index]
        })
        .collect()
}

/// Orders of the moments up to the third: powers of the row and the column.
const ORDERS: [(i32, i32); 10] = [
    (0, 0),
    (0, 1),
    (1, 0),
    (1, 1),
    (0, 2),
    (2, 0),
    (1, 2),
    (2, 1),
    (0, 3),
    (3, 0),
];

/// Moments of pixels with a weight.
struct Moments {
    plain: [f64; 10],
    central: [f64; 10],
    normalized: [f64; 10],
}

impl Moments {
    fn new(pixels: &[(usize, usize, f64)]) -> Self {
        let around = |row: f64, col: f64| {
            let mut sums = [0.0; 10];
            for &(r, c, weight) in pixels {
                let (r, c) = (r as f64 - row, c as f64 - col);
                for (sum, (p, q)) in sums.iter_mut().zip(ORDERS) {
                    *sum += r.powi(p) * c.powi(q) * weight;
                }
            }
            sums
        };
        let plain = around(0.0, 0.0);
        let mass = plain[0];
        let mut central = around(plain[2] / mass, plain[1] / mass);
        // Zero by definition; only rounding is left.
        (central[1], central[2]) = (0.0, 0.0);
        let mut normalized = central;
        for (value, (p, q)) in normalized.iter_mut().zip(ORDERS) {
            *value /= mass.powf(1.0 + f64::from(p + q) / 2.0);
        }
        Self {
            plain,
            central,
            normalized,
        }
    }

    /// The seven invariants of M. K. Hu, "Visual pattern recognition by moment
    /// invariants" (1962).
    fn invariants(&self) -> [f64; 7] {
        let [_, _, _, n11, n02, n20, n12, n21, n03, n30] = self.normalized;
        let (a, b) = (n30 + n12, n21 + n03);
        let (c, d) = (n30 - 3.0 * n12, 3.0 * n21 - n03);
        let (e, f) = (a * a - 3.0 * b * b, 3.0 * a * a - b * b);
        [
            n20 + n02,
            (n20 - n02).powi(2) + 4.0 * n11 * n11,
            c * c + d * d,
            a * a + b * b,
            c * a * e + d * b * f,
            (n20 - n02) * (a * a - b * b) + 4.0 * n11 * a * b,
            d * a * e - c * b * f,
        ]
    }
}

/// `moment_invariant(M)`.
pub(super) fn invariants(args: &[Value]) -> Result<Value, ValueError> {
    let image = one_image("moment_invariant", args)?;
    let pixels: Vec<_> = (image.data.iter().enumerate())
        .map(|(index, &pixel)| (index / image.cols, index % image.cols, pixel))
        .collect();
    if image.data.iter().sum::<f64>() <= 0.0 {
        return Err(invalid("the sum of the pixels must be positive"));
    }
    Image {
        rows: 7,
        cols: 1,
        data: Moments::new(&pixels).invariants().to_vec(),
    }
    .value()
}

const FEATURES: usize = 51;

/// `shape_features(M)`: a row of 51 features for each value in the image.
pub(super) fn features(args: &[Value]) -> Result<Value, ValueError> {
    let image = one_image("shape_features", args)?;
    let mut labels: HashMap<u64, Vec<(usize, usize, f64)>> = HashMap::new();
    for (index, &pixel) in image.data.iter().enumerate() {
        // `-0` is the same label as `0`.
        let pixels = labels.entry((pixel + 0.0).to_bits()).or_default();
        pixels.push((index / image.cols, index % image.cols, 1.0));
        if labels.len() * FEATURES > MAX_CELLS {
            return Err(invalid("the image has too many different values"));
        }
    }
    let mut labels: Vec<_> = labels.into_iter().collect();
    labels.sort_by(|a, b| f64::from_bits(a.0).total_cmp(&f64::from_bits(b.0)));
    let mut data = Vec::with_capacity(labels.len() * FEATURES);
    for (_, pixels) in &labels {
        let moments = Moments::new(pixels);
        let [area, x, y, ..] = moments.plain;
        let [_, _, _, xy, xx, yy, ..] = moments.central.map(|moment| moment / area);
        // Variances along the main axes: eigenvalues of the covariance matrix.
        let (middle, half) = ((xx + yy) / 2.0, ((xx - yy) / 2.0).hypot(xy));
        let (major, minor) = (middle + half, (middle - half).max(0.0));
        let minor = if minor < major * 1e-12 { 0.0 } else { minor };
        let eccentricity = match (major > 0.0, minor > 0.0) {
            (true, true) => (major / minor).sqrt(),
            // The value Mathcad has for a straight line.
            (true, false) => -1.0,
            _ => 1.0,
        };
        // Rows count downwards, angles are counterclockwise.
        let angle = if half > 0.0 {
            0.5 * (-2.0 * xy).atan2(xx - yy)
        } else {
            0.0
        };
        let cols = || pixels.iter().map(|pixel| pixel.1);
        let (left, right) = (cols().min(), cols().max());
        let (top, bottom) = (pixels.first(), pixels.last());
        data.extend([x / area, y / area, xx.sqrt(), yy.sqrt()]);
        data.extend([major.sqrt(), minor.sqrt(), area]);
        data.extend([area / image.data.len() as f64, angle, eccentricity]);
        let ends = [left, right, top.map(|p| p.0), bottom.map(|p| p.0)];
        data.extend(ends.map(|end| end.unwrap_or(0) as f64));
        data.extend(moments.plain);
        data.extend(moments.central);
        data.extend(moments.normalized);
        data.extend(moments.invariants());
    }
    Image {
        rows: labels.len(),
        cols: FEATURES,
        data,
    }
    .matrix()
}

/// The best neighbour for a region to merge with.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Merge {
    cost: f64,
    region: usize,
    other: usize,
}

impl Eq for Merge {}

impl PartialOrd for Merge {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Merge {
    fn cmp(&self, other: &Self) -> Ordering {
        let pair = |merge: &Self| {
            let (a, b) = (merge.region, merge.other);
            (a.min(b), a.max(b), a)
        };
        (self.cost.total_cmp(&other.cost)).then_with(|| pair(self).cmp(&pair(other)))
    }
}

struct Region {
    area: f64,
    sum: f64,
    /// Length of the border to each neighbour.
    borders: BTreeMap<usize, f64>,
}

/// `reg_grow(M, x_gridsize, y_gridsize, num_regions)`: starts with a grid and
/// merges the two regions whose merging changes the image least for the length
/// of border it removes (G. Koepfler, C. Lopez and J.-M. Morel, "A multiscale
/// algorithm for image segmentation by variational method", 1994).
pub(super) fn grow_regions(args: &[Value]) -> Result<Value, ValueError> {
    let [image, across, down, wanted] = args else {
        return Err(wrong_arity("reg_grow", "4", args.len()));
    };
    let image = Image::new(image)?;
    let (across, down) = (
        whole(across, 2, "the grid size")?,
        whole(down, 2, "the grid size")?,
    );
    let wanted = whole(wanted, 2, "the number of regions")?;
    if image.cols % across != 0 || image.rows % down != 0 {
        return Err(invalid(format!(
            "the grid sizes must divide the {} columns and the {} rows of the image",
            image.cols, image.rows
        )));
    }
    let (grid_rows, grid_cols) = (image.rows / down, image.cols / across);
    let mut regions: Vec<Region> = (0..grid_rows * grid_cols)
        .map(|index| {
            let (row, col) = (index / grid_cols, index % grid_cols);
            let rows = (row * down..(row + 1) * down)
                .map(|r| &image.data[r * image.cols + col * across..][..across]);
            let mut borders = BTreeMap::new();
            if row > 0 {
                borders.insert(index - grid_cols, across as f64);
            }
            if col > 0 {
                borders.insert(index - 1, down as f64);
            }
            if col + 1 < grid_cols {
                borders.insert(index + 1, down as f64);
            }
            if row + 1 < grid_rows {
                borders.insert(index + grid_cols, across as f64);
            }
            Region {
                area: (across * down) as f64,
                sum: rows.flatten().sum(),
                borders,
            }
        })
        .collect();
    let merge = |regions: &[Region], region: usize, other: usize, border: f64| {
        let (a, b) = (&regions[region], &regions[other]);
        let step = a.sum / a.area - b.sum / b.area;
        Merge {
            cost: a.area * b.area / (a.area + b.area) * step * step / border,
            region,
            other,
        }
    };
    let best_of = |regions: &[Region], region: usize| {
        let around = regions[region].borders.iter();
        around
            .map(|(&other, &border)| merge(regions, region, other, border))
            .min()
    };
    let mut best: Vec<Option<Merge>> = (0..regions.len())
        .map(|region| best_of(&regions, region))
        .collect();
    let mut open: BinaryHeap<_> = best.iter().flatten().copied().map(Reverse).collect();
    let mut owner: Vec<usize> = (0..regions.len()).collect();
    let mut left = regions.len();
    while left > wanted
        && let Some(Reverse(next)) = open.pop()
    {
        if best[next.region] != Some(next) {
            continue;
        }
        let (a, b) = (next.region, next.other);
        let (keep, gone) = if regions[a].borders.len() >= regions[b].borders.len() {
            (a, b)
        } else {
            (b, a)
        };
        owner[gone] = keep;
        left -= 1;
        let borders = std::mem::take(&mut regions[gone].borders);
        let (area, sum) = (regions[gone].area, regions[gone].sum);
        regions[keep].area += area;
        regions[keep].sum += sum;
        regions[keep].borders.remove(&gone);
        for (other, border) in borders {
            if other == keep {
                continue;
            }
            *regions[keep].borders.entry(other).or_default() += border;
            let back = &mut regions[other].borders;
            back.remove(&gone);
            *back.entry(keep).or_default() += border;
        }
        // Only the neighbours of the new region see a change.
        best[gone] = None;
        best[keep] = best_of(&regions, keep);
        open.extend(best[keep].map(Reverse));
        for (&other, &border) in &regions[keep].borders {
            let new = merge(&regions, other, keep, border);
            let changed = match best[other] {
                Some(old) if old.other != keep && old.other != gone => (new < old).then_some(new),
                _ => best_of(&regions, other),
            };
            if changed.is_some() {
                best[other] = changed;
                open.extend(changed.map(Reverse));
            }
        }
    }
    // Numbers in reading order.
    let mut names = HashMap::new();
    let cells: Vec<f64> = (0..owner.len())
        .map(|index| {
            let mut root = index;
            while owner[root] != root {
                root = owner[root];
            }
            owner[index] = root;
            let next = names.len() + 1;
            *names.entry(root).or_insert(next) as f64
        })
        .collect();
    Image::from_fn(image.rows, image.cols, |row, col| {
        cells[row / down * grid_cols + col / across]
    })
    .value()
}
