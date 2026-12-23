//! Deterministic document-point geometry, text metrics, and rectangle clipping.

use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

/// A point in document points with the origin at the top-left corner of the
/// canvas (x grows right, y grows down).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    /// Horizontal coordinate in document points.
    pub x: f64,
    /// Vertical coordinate in document points.
    pub y: f64,
}

impl Point {
    /// Construct a point.
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// Corners of one polygon, stored in a buffer that many polygons share.
///
/// Contour and surface plots consist of thousands of tiny polygons; one shared
/// buffer spares an allocation for each. Dereferences to a slice of points.
#[derive(Clone)]
pub struct PolygonPoints {
    buffer: Arc<Vec<Point>>,
    start: usize,
    end: usize,
}

impl PolygonPoints {
    /// Split `buffer` into consecutive polygons that stop at the given `ends`.
    pub(crate) fn split(
        buffer: Vec<Point>,
        ends: impl IntoIterator<Item = usize>,
    ) -> impl Iterator<Item = Self> {
        let buffer = Arc::new(buffer);
        let mut start = 0;
        ends.into_iter().map(move |end| {
            let polygon = Self {
                buffer: Arc::clone(&buffer),
                start,
                end,
            };
            start = end;
            polygon
        })
    }
}

impl Deref for PolygonPoints {
    type Target = [Point];

    fn deref(&self) -> &[Point] {
        &self.buffer[self.start..self.end]
    }
}

impl<'a> IntoIterator for &'a PolygonPoints {
    type Item = &'a Point;
    type IntoIter = std::slice::Iter<'a, Point>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl From<Vec<Point>> for PolygonPoints {
    fn from(points: Vec<Point>) -> Self {
        Self {
            start: 0,
            end: points.len(),
            buffer: Arc::new(points),
        }
    }
}

impl FromIterator<Point> for PolygonPoints {
    fn from_iter<I: IntoIterator<Item = Point>>(points: I) -> Self {
        points.into_iter().collect::<Vec<_>>().into()
    }
}

impl PartialEq for PolygonPoints {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl fmt::Debug for PolygonPoints {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&**self, f)
    }
}

/// An axis-aligned rectangle in document points.
///
/// `x` and `y` are the top-left corner; `width` and `height` are non-negative.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl Rect {
    /// Construct a rectangle from its top-left corner and size.
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Construct a rectangle from left, top, right, and bottom edges.
    pub fn from_ltrb(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        Self {
            x: left,
            y: top,
            width: (right - left).max(0.0),
            height: (bottom - top).max(0.0),
        }
    }

    /// Left edge.
    pub fn left(self) -> f64 {
        self.x
    }

    /// Top edge.
    pub fn top(self) -> f64 {
        self.y
    }

    /// Right edge.
    pub fn right(self) -> f64 {
        self.x + self.width
    }

    /// Bottom edge.
    pub fn bottom(self) -> f64 {
        self.y + self.height
    }

    /// True when all coordinates are finite and both dimensions are positive.
    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }

    /// [`Self::contains`] for a rectangle already known to be valid.
    #[inline]
    pub(crate) fn surrounds(self, point: Point) -> bool {
        point.x >= self.left()
            && point.x <= self.right()
            && point.y >= self.top()
            && point.y <= self.bottom()
    }

    /// True when the point lies inside or on the boundary of the rectangle.
    pub fn contains(self, point: Point) -> bool {
        self.is_valid() && self.surrounds(point)
    }

    /// Intersection of two rectangles, or `None` when they do not overlap with
    /// positive area.
    pub fn intersect(self, other: Self) -> Option<Self> {
        if !self.is_valid() || !other.is_valid() {
            return None;
        }
        let left = self.left().max(other.left());
        let top = self.top().max(other.top());
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= left || bottom <= top {
            None
        } else {
            Some(Self::from_ltrb(left, top, right, bottom))
        }
    }

    /// Inset the rectangle by `margin` on every side.
    pub fn inset(self, margin: f64) -> Option<Self> {
        if !self.is_valid() || !margin.is_finite() {
            return None;
        }
        let width = self.width - 2.0 * margin;
        let height = self.height - 2.0 * margin;
        if width <= 0.0 || height <= 0.0 {
            None
        } else {
            Some(Self::new(self.x + margin, self.y + margin, width, height))
        }
    }
}

/// Deterministic text metrics in document points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextMetrics {
    /// Horizontal advance.
    pub width: f64,
    /// Full line height.
    pub height: f64,
    /// Distance from the top of the line to the baseline.
    pub ascent: f64,
    /// Distance from the baseline to the bottom of the line.
    pub descent: f64,
}

/// Deterministically estimate text metrics for a font size in document points.
///
/// The plot crate is font-independent. This metric uses fixed per-character
/// advance factors so layout and tests are identical on every platform and
/// backend; GUI and PDF backends only need to honour the returned anchors.
pub fn measure_text(text: &str, font_size: f64) -> TextMetrics {
    if !font_size.is_finite() || font_size <= 0.0 {
        return TextMetrics::default();
    }
    let width: f64 = text.chars().map(char_advance_factor).sum::<f64>() * font_size;
    let ascent = font_size * 0.8;
    let descent = font_size * 0.25;
    TextMetrics {
        width,
        height: ascent + descent,
        ascent,
        descent,
    }
}

fn char_advance_factor(ch: char) -> f64 {
    match ch {
        ' ' => 0.32,
        'i' | 'l' | 'I' | '.' | ',' | ':' | ';' | '|' | '!' | '\'' => 0.28,
        'm' | 'w' | 'M' | 'W' => 0.86,
        '0'..='9' => 0.56,
        'A'..='Z' => 0.68,
        '-' | '+' | '=' | '(' | ')' | '[' | ']' => 0.44,
        _ => 0.56,
    }
}

/// Clip a line segment to a rectangle using Liang-Barsky clipping.
///
/// Returns `None` when the segment does not intersect the rectangle. Endpoints
/// of a fully inside segment are returned unchanged.
pub fn clip_segment(a: Point, b: Point, rect: Rect) -> Option<(Point, Point)> {
    if !rect.is_valid()
        || !a.x.is_finite()
        || !a.y.is_finite()
        || !b.x.is_finite()
        || !b.y.is_finite()
    {
        return None;
    }
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let p = [-dx, dx, -dy, dy];
    let q = [
        a.x - rect.left(),
        rect.right() - a.x,
        a.y - rect.top(),
        rect.bottom() - a.y,
    ];
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;
    for (&p_i, &q_i) in p.iter().zip(q.iter()) {
        if p_i.abs() <= 1.0e-15 {
            if q_i < 0.0 {
                return None;
            }
            continue;
        }
        let r = q_i / p_i;
        if p_i < 0.0 {
            if r > t1 {
                return None;
            }
            if r > t0 {
                t0 = r;
            }
        } else {
            if r < t0 {
                return None;
            }
            if r < t1 {
                t1 = r;
            }
        }
    }
    let start = if t0 == 0.0 {
        a
    } else {
        Point::new(a.x + dx * t0, a.y + dy * t0)
    };
    let end = if t1 == 1.0 {
        b
    } else {
        Point::new(a.x + dx * t1, a.y + dy * t1)
    };
    if start.x.is_finite() && start.y.is_finite() && end.x.is_finite() && end.y.is_finite() {
        Some((start, end))
    } else {
        None
    }
}

/// Clip a polyline to a rectangle, returning zero or more contiguous clipped
/// polylines in their original order.
///
/// Segments leaving the rectangle split the polyline. Polylines with fewer
/// than two points return an empty vector.
pub fn clip_polyline(points: &[Point], rect: Rect) -> Vec<Vec<Point>> {
    if points.len() < 2 || !rect.is_valid() {
        return Vec::new();
    }
    let mut out: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::with_capacity(points.len());
    for pair in points.windows(2) {
        let a = pair[0];
        let b = pair[1];
        // Segments inside the rectangle come back unchanged.
        let clipped = if rect.surrounds(a) && rect.surrounds(b) {
            Some((a, b))
        } else {
            clip_segment(a, b, rect)
        };
        let Some((ca, cb)) = clipped else {
            if current.len() >= 2 {
                out.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            continue;
        };
        let continues = current.last().is_some_and(|last| points_close(*last, ca));
        if continues {
            if !points_close(*current.last().unwrap_or(&ca), cb) {
                current.push(cb);
            }
        } else {
            if current.len() >= 2 {
                out.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            current.push(ca);
            if !points_close(ca, cb) {
                current.push(cb);
            }
        }
    }
    if current.len() >= 2 {
        out.push(current);
    }
    out
}

pub(crate) fn points_close(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= 1.0e-9 && (a.y - b.y).abs() <= 1.0e-9
}

/// True when two valid rectangles overlap with positive area.
pub(crate) fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.is_valid()
        && b.is_valid()
        && a.x < b.right()
        && b.x < a.right()
        && a.y < b.bottom()
        && b.y < a.bottom()
}

/// Clip a convex polygon to a rectangle using Sutherland–Hodgman clipping.
///
/// Returns an empty vector when the polygon has fewer than three vertices,
/// the rectangle is invalid, any vertex is non-finite, or no area remains
/// after clipping.
pub fn clip_polygon(points: &[Point], rect: Rect) -> Vec<Point> {
    let mut out = Vec::with_capacity(points.len());
    clip_polygon_into(points, rect, &mut out);
    out
}

/// Append the result of [`clip_polygon`] to `out`.
pub(crate) fn clip_polygon_into(points: &[Point], rect: Rect, out: &mut Vec<Point>) {
    if points.len() < 3
        || !rect.is_valid()
        || points
            .iter()
            .any(|point| !point.x.is_finite() || !point.y.is_finite())
    {
        return;
    }
    // Polygons are rarely cut at all; those come back unchanged.
    let mut previous = points[points.len() - 1];
    let untouched = points.iter().all(|&point| {
        let distinct = !points_close(previous, point);
        previous = point;
        distinct && rect.surrounds(point)
    });
    if untouched {
        out.extend_from_slice(points);
        return;
    }
    let mut polygon: Vec<Point> = points.to_vec();
    // Half-plane tests and intersections for each rectangle edge.
    let edges: [fn(Point, Rect) -> bool; 4] = [
        |point, rect| point.x >= rect.left(),
        |point, rect| point.x <= rect.right(),
        |point, rect| point.y >= rect.top(),
        |point, rect| point.y <= rect.bottom(),
    ];
    let intersect = |a: Point, b: Point, edge_index: usize| -> Point {
        match edge_index {
            0 => {
                let x = rect.left();
                let t = if (b.x - a.x).abs() <= 1.0e-12 {
                    0.0
                } else {
                    (x - a.x) / (b.x - a.x)
                };
                Point::new(x, a.y + (b.y - a.y) * t)
            }
            1 => {
                let x = rect.right();
                let t = if (b.x - a.x).abs() <= 1.0e-12 {
                    0.0
                } else {
                    (x - a.x) / (b.x - a.x)
                };
                Point::new(x, a.y + (b.y - a.y) * t)
            }
            2 => {
                let y = rect.top();
                let t = if (b.y - a.y).abs() <= 1.0e-12 {
                    0.0
                } else {
                    (y - a.y) / (b.y - a.y)
                };
                Point::new(a.x + (b.x - a.x) * t, y)
            }
            _ => {
                let y = rect.bottom();
                let t = if (b.y - a.y).abs() <= 1.0e-12 {
                    0.0
                } else {
                    (y - a.y) / (b.y - a.y)
                };
                Point::new(a.x + (b.x - a.x) * t, y)
            }
        }
    };
    for (edge_index, inside) in edges.iter().enumerate() {
        if polygon.is_empty() {
            return;
        }
        let input = std::mem::take(&mut polygon);
        let mut output = Vec::with_capacity(input.len() + 2);
        let mut previous = *input.last().expect("non-empty polygon");
        let mut previous_inside = inside(previous, rect);
        for current in input {
            let current_inside = inside(current, rect);
            if current_inside {
                if !previous_inside {
                    output.push(intersect(previous, current, edge_index));
                }
                output.push(current);
            } else if previous_inside {
                output.push(intersect(previous, current, edge_index));
            }
            previous = current;
            previous_inside = current_inside;
        }
        // Remove consecutive duplicates created by clipping on a boundary.
        let mut cleaned: Vec<Point> = Vec::with_capacity(output.len());
        for point in output {
            if !cleaned
                .last()
                .is_some_and(|last| points_close(*last, point))
            {
                cleaned.push(point);
            }
        }
        if cleaned.len() >= 2
            && let (Some(first), Some(last)) = (cleaned.first(), cleaned.last())
            && points_close(*first, *last)
        {
            cleaned.pop();
        }
        polygon = cleaned;
    }
    if polygon.len() < 3
        || polygon
            .iter()
            .any(|point| !point.x.is_finite() || !point.y.is_finite())
    {
        return;
    }
    out.append(&mut polygon);
}
