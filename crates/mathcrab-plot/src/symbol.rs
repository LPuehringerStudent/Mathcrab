//! Shapes of point symbols, shared by everything that draws a plot.

use crate::geometry::Point;
use crate::model::SymbolKind;

/// Outline of one point symbol in document points.
#[derive(Debug, Clone, PartialEq)]
pub enum SymbolShape {
    /// Circle.
    Circle {
        /// Center.
        center: Point,
        /// Radius.
        radius: f64,
        /// Filled, or only its outline.
        filled: bool,
    },
    /// Closed polygon. Every corner is visible from the center, but a star is
    /// not convex.
    Polygon {
        /// Corners in order.
        points: Vec<Point>,
        /// Filled, or only its outline.
        filled: bool,
    },
    /// Separate straight strokes.
    Strokes(Vec<[Point; 2]>),
}

/// Line width of an outlined symbol with half-extent `size`.
pub fn symbol_line_width(size: f64) -> f64 {
    (size * 0.35).max(0.5)
}

/// Shape of a symbol around `center`, or `None` for [`SymbolKind::None`].
pub fn symbol_shape(symbol: SymbolKind, center: Point, size: f64) -> Option<SymbolShape> {
    let at = |x: f64, y: f64| Point::new(center.x + x * size, center.y + y * size);
    let polygon = |corners: &[(f64, f64)], filled| {
        Some(SymbolShape::Polygon {
            points: corners.iter().map(|(x, y)| at(*x, *y)).collect(),
            filled,
        })
    };
    let filled = symbol.is_filled();
    match symbol {
        SymbolKind::None => None,
        SymbolKind::Circle | SymbolKind::HollowCircle => Some(SymbolShape::Circle {
            center,
            radius: size,
            filled,
        }),
        SymbolKind::Square | SymbolKind::HollowSquare => polygon(
            &[(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)],
            filled,
        ),
        SymbolKind::Diamond | SymbolKind::HollowDiamond => {
            polygon(&[(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)], filled)
        }
        SymbolKind::Triangle | SymbolKind::HollowTriangle => {
            polygon(&[(0.0, -1.0), (1.0, 1.0), (-1.0, 1.0)], filled)
        }
        SymbolKind::Star | SymbolKind::HollowStar => {
            let corners: Vec<(f64, f64)> = (0..10)
                .map(|index| {
                    let radius = if index % 2 == 0 { 1.25 } else { 0.5 };
                    let angle = std::f64::consts::PI * f64::from(index) / 5.0;
                    (radius * angle.sin(), -radius * angle.cos())
                })
                .collect();
            polygon(&corners, filled)
        }
        SymbolKind::Cross => Some(SymbolShape::Strokes(vec![
            [at(-1.0, -1.0), at(1.0, 1.0)],
            [at(-1.0, 1.0), at(1.0, -1.0)],
        ])),
        SymbolKind::Plus => Some(SymbolShape::Strokes(vec![
            [at(-1.0, 0.0), at(1.0, 0.0)],
            [at(0.0, -1.0), at(0.0, 1.0)],
        ])),
    }
}
