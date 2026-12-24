//! Morphology with a structuring element, thinning and skeletons.

use crate::error::ValueError;
use crate::stdlib::util::{real_number, three_args, two_args, wrong_arity};
use crate::value::Value;

use super::{Image, check_work, index, invalid, two_images};

/// Where a structuring element looks, from its origin, and its value there.
type Element = Vec<(isize, isize, f64)>;

fn element(image: &Image, origin: (isize, isize), all: bool) -> Result<Element, ValueError> {
    let mut places = Vec::new();
    for row in 0..image.rows {
        for col in 0..image.cols {
            let value = image.at(row, col);
            if all || value != 0.0 {
                places.push((row as isize - origin.0, col as isize - origin.1, value));
            }
        }
    }
    if places.is_empty() {
        return Err(invalid("the structuring element has only zeros"));
    }
    Ok(places)
}

fn check(image: &Image, element: &Image) -> Result<(), ValueError> {
    check_work(image.data.len(), element.data.len())
}

/// 1 where the pixel reaches the threshold, else 0.
fn foreground(image: &Image, threshold: f64) -> Image {
    image.map(|pixel| f64::from(u8::from(pixel >= threshold)))
}

fn erode(image: &Image, element: &Element) -> Image {
    Image::from_fn(image.rows, image.cols, |row, col| {
        let inside = |&(r, c, _): &(isize, isize, f64)| {
            image.get(row as isize + r, col as isize + c) == Some(1.0)
        };
        f64::from(u8::from(element.iter().all(inside)))
    })
}

fn dilate(image: &Image, element: &Element) -> Image {
    Image::from_fn(image.rows, image.cols, |row, col| {
        let touches = |&(r, c, _): &(isize, isize, f64)| {
            image.get(row as isize - r, col as isize - c) == Some(1.0)
        };
        f64::from(u8::from(element.iter().any(touches)))
    })
}

fn gray_erode(image: &Image, element: &Element) -> Image {
    Image::from_fn(image.rows, image.cols, |row, col| {
        let values = element.iter().map(|&(r, c, height)| {
            let pixel = image.get(row as isize + r, col as isize + c);
            pixel.unwrap_or(0.0) - height
        });
        values.fold(f64::INFINITY, f64::min)
    })
}

fn gray_dilate(image: &Image, element: &Element) -> Image {
    Image::from_fn(image.rows, image.cols, |row, col| {
        let values = element.iter().map(|&(r, c, height)| {
            let pixel = image.get(row as isize - r, col as isize - c);
            pixel.unwrap_or(0.0) + height
        });
        values.fold(f64::NEG_INFINITY, f64::max)
    })
}

/// `erode` and `dilate`: `(M, Melem, row, col, b)`.
pub(super) fn binary(name: &str, args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let [image, shape, row, col, threshold] = args else {
        return Err(wrong_arity(name, "5", args.len()));
    };
    let (image, shape) = (Image::new(image)?, Image::new(shape)?);
    let origin = (index(row, origin)?, index(col, origin)?);
    let image = foreground(&image, real_number(threshold)?);
    check(&image, &shape)?;
    let shape = element(&shape, origin, false)?;
    match name {
        "erode" => erode(&image, &shape),
        _ => dilate(&image, &shape),
    }
    .value()
}

/// `gray_erode` and `gray_dilate`: `(M, Melem, row, col)`.
pub(super) fn gray(name: &str, args: &[Value], origin: i64) -> Result<Value, ValueError> {
    let [image, shape, row, col] = args else {
        return Err(wrong_arity(name, "4", args.len()));
    };
    let (image, shape) = (Image::new(image)?, Image::new(shape)?);
    let origin = (index(row, origin)?, index(col, origin)?);
    check(&image, &shape)?;
    let shape = element(&shape, origin, true)?;
    match name {
        "gray_erode" => gray_erode(&image, &shape),
        _ => gray_dilate(&image, &shape),
    }
    .value()
}

/// Run `steps` on the image with a black margin as wide as the element.
/// Without it, the first step loses what the second one needs at the edges,
/// as it does in Mathcad.
fn with_margin(image: &Image, shape: &Image, steps: impl Fn(&Image) -> Image) -> Image {
    let (down, across) = (shape.rows, shape.cols);
    let wide = Image::from_fn(
        image.rows + 2 * down,
        image.cols + 2 * across,
        |row, col| {
            let place = (row as isize - down as isize, col as isize - across as isize);
            image.get(place.0, place.1).unwrap_or(0.0)
        },
    );
    let result = steps(&wide);
    Image::from_fn(image.rows, image.cols, |row, col| {
        result.at(row + down, col + across)
    })
}

/// `open` and `close`: `(M, Melem, b)`.
pub(super) fn binary_pair(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let (image, shape, threshold) = three_args(name, args)?;
    let shape = Image::new(shape)?;
    let threshold = real_number(threshold)?;
    let image = foreground(&Image::new(image)?, threshold);
    check(&image, &shape)?;
    let places = element(&shape, (0, 0), false)?;
    with_margin(&image, &shape, |image| match name {
        "open" => dilate(&erode(image, &places), &places),
        _ => erode(&dilate(image, &places), &places),
    })
    .value()
}

/// `gray_open` and `gray_close`: `(M, Melem)`.
pub(super) fn gray_pair(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let (image, shape) = two_images(name, args)?;
    check(&image, &shape)?;
    let places = element(&shape, (0, 0), true)?;
    with_margin(&image, &shape, |image| match name {
        "gray_open" => gray_dilate(&gray_erode(image, &places), &places),
        _ => gray_erode(&gray_dilate(image, &places), &places),
    })
    .value()
}

/// Whether the eight pixels around one are set, clockwise from the top.
fn neighbors(image: &Image, row: usize, col: usize) -> [bool; 8] {
    const RING: [(isize, isize); 8] = [
        (-1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
        (1, 0),
        (1, -1),
        (0, -1),
        (-1, -1),
    ];
    RING.map(|(r, c)| image.get(row as isize + r, col as isize + c) == Some(1.0))
}

/// How many separate pieces the pixels around one belong to, if diagonal
/// neighbours are connected.
fn pieces(near: &[bool; 8]) -> usize {
    let starts = |side: &usize| !near[*side] && (near[side + 1] || near[(side + 2) % 8]);
    [0, 2, 4, 6].iter().filter(|side| starts(side)).count()
}

/// Lines through the middle of the objects, one pixel wide, after Z. Guo and
/// R. W. Hall, "Parallel thinning with two-subiteration algorithms" (1989).
/// Connected objects stay connected, which Mathcad does not guarantee.
pub(super) fn thin(args: &[Value]) -> Result<Value, ValueError> {
    let (image, threshold) = two_args("thin", args)?;
    let mut image = foreground(&Image::new(image)?, real_number(threshold)?);
    let removable = |near: &[bool; 8], second: bool| {
        let [n, ne, e, se, s, sw, w, nw] = *near;
        let count = |pairs: [(bool, bool); 4]| pairs.iter().filter(|(a, b)| *a || *b).count();
        let ends = count([(nw, n), (ne, e), (se, s), (sw, w)]).min(count([
            (n, ne),
            (e, se),
            (s, sw),
            (w, nw),
        ]));
        let side = if second {
            (s || sw || !nw) && w
        } else {
            (n || ne || !se) && e
        };
        pieces(near) == 1 && (2..=3).contains(&ends) && !side
    };
    // Only pixels next to a removed one can become removable.
    let mut open: Vec<usize> = (0..image.data.len())
        .filter(|&index| image.data[index] == 1.0)
        .collect();
    loop {
        let before = open.len();
        for second in [false, true] {
            let (removed, kept): (Vec<usize>, Vec<usize>) = open.iter().partition(|&&index| {
                let near = neighbors(&image, index / image.cols, index % image.cols);
                removable(&near, second)
            });
            for index in removed {
                image.data[index] = 0.0;
            }
            open = kept;
        }
        if open.len() == before {
            return image.value();
        }
    }
}

/// The medial axis: pixels that are at least as far from the background as
/// their neighbours, and those needed to keep the objects connected.
pub(super) fn skeleton(args: &[Value]) -> Result<Value, ValueError> {
    let (image, threshold) = two_args("skeleton", args)?;
    let mut image = foreground(&Image::new(image)?, real_number(threshold)?);
    let (rows, cols) = (image.rows, image.cols);
    // Steps to the background, diagonal ones included, in two sweeps.
    let mut depth = image.clone();
    let near = |depth: &Image, row: usize, col: usize, places: [(isize, isize); 4]| {
        let values = places.map(|(r, c)| {
            let place = (row as isize + r, col as isize + c);
            depth.get(place.0, place.1).unwrap_or(0.0)
        });
        values.into_iter().fold(f64::INFINITY, f64::min) + 1.0
    };
    for index in 0..rows * cols {
        if depth.data[index] > 0.0 {
            let places = [(-1, -1), (-1, 0), (-1, 1), (0, -1)];
            depth.data[index] = near(&depth, index / cols, index % cols, places);
        }
    }
    for index in (0..rows * cols).rev() {
        if depth.data[index] > 0.0 {
            let places = [(1, 1), (1, 0), (1, -1), (0, 1)];
            let below = near(&depth, index / cols, index % cols, places);
            depth.data[index] = depth.data[index].min(below);
        }
    }
    let is_ridge = |index: usize| {
        let (row, col) = ((index / cols) as isize, (index % cols) as isize);
        let sides = [(-1, 0), (1, 0), (0, -1), (0, 1)];
        sides
            .iter()
            .all(|(r, c)| depth.get(row + r, col + c).unwrap_or(0.0) <= depth.data[index])
    };
    let mut open: Vec<usize> = (0..rows * cols)
        .filter(|&index| image.data[index] == 1.0 && !is_ridge(index))
        .collect();
    open.sort_by(|&a, &b| depth.data[a].total_cmp(&depth.data[b]));
    loop {
        let before = open.len();
        open.retain(|&index| {
            let near = neighbors(&image, index / cols, index % cols);
            let removable = pieces(&near) == 1;
            if removable {
                image.data[index] = 0.0;
            }
            !removable
        });
        if open.len() == before {
            return image.value();
        }
    }
}
