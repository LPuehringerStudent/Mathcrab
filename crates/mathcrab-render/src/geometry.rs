//! Geometry primitives for the math layout tree.
//!
//! Every length in this crate is expressed in document points (`1 pt = 1/72 in`)
//! and stored as an `f32`. Layout is font-independent: callers that need real
//! glyph advances implement [`crate::TextShaper`] and pass it to
//! [`crate::layout_with_shaper`].

use std::fmt;

/// A horizontal distance in document points.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Width(pub f32);

impl Width {
    /// Zero width.
    pub const ZERO: Self = Self(0.0);

    /// Create a width from a value in points.
    pub const fn new(points: f32) -> Self {
        Self(points)
    }

    /// Return the value in points.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

/// A vertical distance in document points.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Height(pub f32);

impl Height {
    /// Zero height.
    pub const ZERO: Self = Self(0.0);

    /// Create a height from a value in points.
    pub const fn new(points: f32) -> Self {
        Self(points)
    }

    /// Return the value in points.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

/// A baseline position in document points.
///
/// The value is measured downward from the top edge of the box, so a box of
/// height `h` with baseline `b` has `b` points of ascent above the baseline
/// and `h - b` points of descent below it.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Baseline(pub f32);

impl Baseline {
    /// Baseline at the top edge of the box.
    pub const ZERO: Self = Self(0.0);

    /// Create a baseline position from a value in points.
    pub const fn new(points: f32) -> Self {
        Self(points)
    }

    /// Return the value in points.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

/// Bounding-box metrics shared by every node in the layout tree.
///
/// The origin of a box is its top-left corner. `height` is the full vertical
/// extent, `baseline` is the distance from the top edge to the text baseline,
/// and `width` is the full horizontal advance.
///
/// Invariants held by every box produced by this crate:
///
/// - `width`, `height` and `baseline` are finite and non-negative;
/// - `baseline <= height`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Metrics {
    /// Horizontal advance in points.
    pub width: Width,
    /// Full vertical extent in points.
    pub height: Height,
    /// Distance from the top edge to the baseline in points.
    pub baseline: Baseline,
}

impl Metrics {
    /// Empty metrics with zero width, height and baseline.
    pub const ZERO: Self = Self {
        width: Width::ZERO,
        height: Height::ZERO,
        baseline: Baseline::ZERO,
    };

    /// Construct metrics from explicit values.
    pub const fn new(width: Width, height: Height, baseline: Baseline) -> Self {
        Self {
            width,
            height,
            baseline,
        }
    }

    /// Distance from the top edge down to the baseline.
    pub fn ascent(self) -> f32 {
        self.baseline.0
    }

    /// Distance from the baseline down to the bottom edge.
    pub fn descent(self) -> f32 {
        (self.height.0 - self.baseline.0).max(0.0)
    }
}

impl fmt::Display for Width {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}pt", self.0)
    }
}

impl fmt::Display for Height {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}pt", self.0)
    }
}

impl fmt::Display for Baseline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}pt", self.0)
    }
}
