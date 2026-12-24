//! Mathcrab's UI icon set: toolkit-free line geometry on a 16×16 grid.
//!
//! Every [`Icon`] is a short list of [`Mark`]s (strokes, outlines and dots) that
//! `app/chrome.rs` paints with the current theme's ink. Marks flagged as accents
//! use the brand coral. Straight strokes sit on half-pixel coordinates so they
//! stay crisp at 100 % scale. Style rules for new icons are in `docs/assets.md`.

/// Edge length of the design grid; all coordinates are inside `0.0..=GRID`.
pub const GRID: f32 = 16.0;

/// Stroke width on the design grid.
pub const STROKE: f32 = 1.25;

/// A point on the 16×16 design grid (`y` grows downwards).
pub type GridPoint = (f32, f32);

/// One geometric primitive of an icon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// Open polyline.
    Line(&'static [GridPoint]),
    /// Closed outline.
    Loop(&'static [GridPoint]),
    /// Filled convex polygon.
    Fill(&'static [GridPoint]),
    /// Outlined rectangle: left, top, right, bottom, corner radius.
    Rect(f32, f32, f32, f32, f32),
    /// Outlined circle: centre x, centre y, radius.
    Circle(f32, f32, f32),
    /// Filled circle: centre x, centre y, radius.
    Dot(f32, f32, f32),
    /// Circular arc: centre x, centre y, radius, start and end angle in degrees
    /// (0° points right, angles grow clockwise on screen).
    Arc(f32, f32, f32, f32, f32),
}

impl Shape {
    /// The points tracing this shape, with arcs and circles flattened.
    /// [`Shape::Rect`] corners are returned unrounded.
    #[must_use]
    pub fn outline(&self) -> Vec<GridPoint> {
        match *self {
            Self::Line(points) | Self::Loop(points) | Self::Fill(points) => points.to_vec(),
            Self::Rect(x0, y0, x1, y1, _) => vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)],
            Self::Circle(x, y, r) | Self::Dot(x, y, r) => arc_points(x, y, r, 0.0, 360.0),
            Self::Arc(x, y, r, from, to) => arc_points(x, y, r, from, to),
        }
    }
}

fn arc_points(x: f32, y: f32, r: f32, from: f32, to: f32) -> Vec<GridPoint> {
    let steps = ((to - from).abs() / 15.0).ceil().max(2.0) as usize;
    (0..=steps)
        .map(|step| {
            let angle = (from + (to - from) * step as f32 / steps as f32).to_radians();
            (x + r * angle.cos(), y + r * angle.sin())
        })
        .collect()
}

/// A [`Shape`] together with its colour role.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    /// Geometry to draw.
    pub shape: Shape,
    /// Whether the mark uses the brand accent instead of the text ink.
    pub accent: bool,
}

/// Mark in the text ink.
const fn i(shape: Shape) -> Mark {
    Mark {
        shape,
        accent: false,
    }
}

/// Mark in the brand accent.
const fn a(shape: Shape) -> Mark {
    Mark {
        shape,
        accent: true,
    }
}

use Shape::{Arc, Circle, Dot, Fill, Line, Loop, Rect};

macro_rules! icons {
    ($($(#[$doc:meta])* $variant:ident => [$($mark:expr),+ $(,)?]),+ $(,)?) => {
        /// One icon of Mathcrab's set.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($(#[$doc])* $variant,)+
        }

        impl Icon {
            /// Every icon, in declaration order.
            pub const ALL: &'static [Icon] = &[$(Icon::$variant),+];

            /// The marks making up this icon, in paint order.
            #[must_use]
            pub const fn marks(self) -> &'static [Mark] {
                match self {
                    $(Icon::$variant => { const MARKS: &[Mark] = &[$($mark),+]; MARKS })+
                }
            }
        }
    };
}

/// Page outline with a folded top-right corner.
const PAGE: Mark = i(Loop(&[
    (3.5, 1.5),
    (9.5, 1.5),
    (12.5, 4.5),
    (12.5, 14.5),
    (3.5, 14.5),
]));
/// Page outline shortened at the bottom right to leave room for a badge.
const PAGE_CUT: Mark = i(Line(&[
    (7.5, 14.5),
    (3.5, 14.5),
    (3.5, 1.5),
    (9.5, 1.5),
    (12.5, 4.5),
    (12.5, 7.5),
]));
/// L-shaped plot axes.
const AXES: Mark = i(Line(&[(2.5, 1.5), (2.5, 13.5), (14.5, 13.5)]));

icons! {
    /// New document.
    FileNew => [PAGE, a(Line(&[(8.0, 6.5), (8.0, 11.5)])), a(Line(&[(5.5, 9.0), (10.5, 9.0)]))],
    /// Open folder.
    FileOpen => [
        i(Line(&[(1.5, 12.5), (1.5, 3.5), (6.0, 3.5), (7.5, 5.5), (12.5, 5.5), (12.5, 7.5)])),
        a(Loop(&[(1.5, 13.0), (4.0, 7.5), (14.5, 7.5), (12.0, 13.0)])),
    ],
    /// Floppy disk.
    Save => [
        i(Loop(&[(2.5, 2.5), (11.0, 2.5), (13.5, 5.0), (13.5, 13.5), (2.5, 13.5)])),
        i(Line(&[(5.5, 2.5), (5.5, 5.5), (10.0, 5.5), (10.0, 2.5)])),
        a(Line(&[(5.0, 13.5), (5.0, 9.5), (11.0, 9.5), (11.0, 13.5)])),
    ],
    /// Floppy disk with a pencil.
    SaveAs => [
        i(Line(&[(6.5, 13.5), (2.5, 13.5), (2.5, 2.5), (11.0, 2.5), (13.5, 5.0), (13.5, 6.5)])),
        i(Line(&[(5.5, 2.5), (5.5, 5.5), (10.0, 5.5), (10.0, 2.5)])),
        a(Loop(&[(8.5, 14.5), (9.0, 12.0), (12.5, 8.5), (14.5, 10.5), (11.0, 14.0)])),
    ],
    /// Page with an outgoing arrow.
    Export => [
        PAGE_CUT,
        a(Line(&[(7.5, 11.5), (14.5, 11.5)])),
        a(Line(&[(12.0, 9.0), (14.5, 11.5), (12.0, 14.0)])),
    ],
    /// Printer.
    Print => [
        i(Line(&[(4.5, 6.5), (4.5, 1.5), (11.5, 1.5), (11.5, 6.5)])),
        i(Line(&[(4.5, 11.5), (2.0, 11.5), (2.0, 6.5), (14.0, 6.5), (14.0, 11.5), (11.5, 11.5)])),
        a(Rect(4.5, 9.5, 11.5, 14.5, 0.0)),
    ],
    /// Clock with a counter-clockwise arrow.
    History => [
        i(Arc(8.5, 8.0, 6.0, -160.0, 150.0)),
        i(Line(&[(2.0, 2.5), (2.5, 6.0), (6.0, 5.5)])),
        a(Line(&[(8.5, 4.5), (8.5, 8.5), (11.0, 10.0)])),
    ],
    /// Letter "i" in a circle.
    About => [i(Circle(8.0, 8.0, 6.25)), a(Dot(8.0, 5.0, 0.9)), a(Line(&[(8.0, 7.5), (8.0, 11.5)]))],
    /// Curved arrow to the left.
    Undo => [
        i(Line(&[(5.5, 2.5), (2.5, 5.5), (5.5, 8.5)])),
        i(Line(&[(2.5, 5.5), (9.5, 5.5)])),
        i(Arc(9.5, 9.5, 4.0, -90.0, 90.0)),
        i(Line(&[(9.5, 13.5), (5.5, 13.5)])),
    ],
    /// Curved arrow to the right.
    Redo => [
        i(Line(&[(10.5, 2.5), (13.5, 5.5), (10.5, 8.5)])),
        i(Line(&[(13.5, 5.5), (6.5, 5.5)])),
        i(Arc(6.5, 9.5, 4.0, 90.0, 270.0)),
        i(Line(&[(6.5, 13.5), (10.5, 13.5)])),
    ],
    /// Solid play triangle.
    Calculate => [i(Fill(&[(4.5, 2.5), (13.0, 8.0), (4.5, 13.5)]))],
    /// Keyboard.
    Keyboard => [
        i(Rect(1.5, 3.5, 14.5, 12.5, 1.5)),
        i(Dot(4.5, 6.5, 0.7)), i(Dot(6.85, 6.5, 0.7)), i(Dot(9.15, 6.5, 0.7)), i(Dot(11.5, 6.5, 0.7)),
        a(Line(&[(5.0, 9.5), (11.0, 9.5)])),
    ],
    /// Small cross.
    Close => [i(Line(&[(4.5, 4.5), (11.5, 11.5)])), i(Line(&[(11.5, 4.5), (4.5, 11.5)]))],
    /// Plus sign.
    Plus => [i(Line(&[(8.0, 3.5), (8.0, 12.5)])), i(Line(&[(3.5, 8.0), (12.5, 8.0)]))],
    /// Minus sign.
    Minus => [i(Line(&[(3.5, 8.0), (12.5, 8.0)]))],
    /// Magnifier with a plus.
    ZoomIn => [
        i(Circle(7.0, 7.0, 4.75)), i(Line(&[(10.5, 10.5), (14.0, 14.0)])),
        a(Line(&[(7.0, 5.0), (7.0, 9.0)])), a(Line(&[(5.0, 7.0), (9.0, 7.0)])),
    ],
    /// Magnifier with a minus.
    ZoomOut => [
        i(Circle(7.0, 7.0, 4.75)), i(Line(&[(10.5, 10.5), (14.0, 14.0)])),
        a(Line(&[(5.0, 7.0), (9.0, 7.0)])),
    ],
    /// Radical sign over a slot.
    MathRegion => [
        i(Line(&[(1.5, 8.5), (3.5, 8.5), (5.5, 13.5), (8.0, 2.5), (14.5, 2.5)])),
        a(Line(&[(9.0, 6.5), (13.0, 11.5)])), a(Line(&[(13.0, 6.5), (9.0, 11.5)])),
    ],
    /// Capital T in a frame.
    TextBox => [
        i(Rect(1.5, 2.5, 14.5, 13.5, 1.5)),
        a(Line(&[(5.0, 5.5), (11.0, 5.5)])), a(Line(&[(8.0, 5.5), (8.0, 11.0)])),
    ],
    /// Capital T above full-width lines.
    TextBlock => [
        a(Line(&[(1.5, 2.5), (7.5, 2.5)])), a(Line(&[(4.5, 2.5), (4.5, 8.0)])),
        i(Line(&[(9.5, 4.5), (14.5, 4.5)])), i(Line(&[(9.5, 7.5), (14.5, 7.5)])),
        i(Line(&[(1.5, 10.5), (14.5, 10.5)])), i(Line(&[(1.5, 13.5), (10.5, 13.5)])),
    ],
    /// Scissors.
    Cut => [
        i(Line(&[(4.0, 1.5), (9.9, 10.6)])), i(Line(&[(12.0, 1.5), (6.1, 10.6)])),
        a(Circle(4.75, 12.25, 2.1)), a(Circle(11.25, 12.25, 2.1)),
    ],
    /// Two overlapping pages.
    Copy => [
        i(Rect(1.5, 1.5, 9.5, 11.0, 1.0)),
        a(Line(&[(11.5, 5.0), (14.0, 5.0), (14.0, 14.5), (6.0, 14.5), (6.0, 13.0)])),
    ],
    /// Clipboard.
    Paste => [
        i(Rect(2.5, 2.5, 13.5, 14.5, 1.0)), i(Rect(5.5, 1.0, 10.5, 4.0, 0.5)),
        a(Line(&[(5.5, 8.0), (10.5, 8.0)])), a(Line(&[(5.5, 11.0), (9.0, 11.0)])),
    ],
    /// Dashed selection frame with a filled block.
    SelectAll => [
        i(Line(&[(1.5, 4.5), (1.5, 1.5), (4.5, 1.5)])), i(Line(&[(11.5, 1.5), (14.5, 1.5), (14.5, 4.5)])),
        i(Line(&[(14.5, 11.5), (14.5, 14.5), (11.5, 14.5)])), i(Line(&[(4.5, 14.5), (1.5, 14.5), (1.5, 11.5)])),
        a(Rect(4.5, 4.5, 11.5, 11.5, 0.5)),
    ],
    /// Two stacked sheets.
    Duplicate => [
        i(Line(&[(3.5, 10.5), (1.5, 10.5), (1.5, 1.5), (10.5, 1.5), (10.5, 3.5)])),
        a(Rect(5.5, 5.5, 14.5, 14.5, 1.5)),
    ],
    /// Waste bin.
    Delete => [
        i(Line(&[(2.0, 4.5), (14.0, 4.5)])),
        i(Line(&[(5.5, 4.5), (5.5, 2.0), (10.5, 2.0), (10.5, 4.5)])),
        i(Line(&[(3.5, 4.5), (4.5, 14.0), (11.5, 14.0), (12.5, 4.5)])),
        a(Line(&[(6.5, 7.5), (6.5, 11.0)])), a(Line(&[(9.5, 7.5), (9.5, 11.0)])),
    ],
    /// Plus, minus, times and equals.
    Operators => [
        i(Line(&[(4.5, 2.0), (4.5, 7.0)])), i(Line(&[(2.0, 4.5), (7.0, 4.5)])),
        i(Line(&[(9.5, 4.5), (14.0, 4.5)])),
        i(Line(&[(2.5, 10.0), (6.5, 14.0)])), i(Line(&[(6.5, 10.0), (2.5, 14.0)])),
        a(Line(&[(9.5, 10.5), (14.0, 10.5)])), a(Line(&[(9.5, 13.5), (14.0, 13.5)])),
    ],
    /// Greek capital omega.
    Symbols => [
        i(Arc(8.0, 7.0, 5.0, 125.0, 415.0)),
        i(Line(&[(2.0, 13.5), (5.1, 13.5), (5.1, 11.1)])),
        i(Line(&[(14.0, 13.5), (10.9, 13.5), (10.9, 11.1)])),
    ],
    /// Integral sign.
    Calculus => [
        i(Arc(9.5, 3.75, 2.0, 180.0, 340.0)), i(Line(&[(7.5, 3.75), (6.5, 12.25)])),
        i(Arc(4.5, 12.25, 2.0, 0.0, 160.0)),
        a(Line(&[(10.0, 7.5), (13.5, 11.5)])), a(Line(&[(13.5, 7.5), (10.0, 11.5)])),
    ],
    /// Program bar with indented lines.
    Programming => [
        i(Line(&[(3.0, 1.5), (3.0, 14.5)])), i(Line(&[(6.0, 3.5), (13.5, 3.5)])),
        a(Line(&[(8.5, 8.0), (14.5, 8.0)])), i(Line(&[(6.0, 12.5), (11.5, 12.5)])),
    ],
    /// Symbolic evaluation arrow.
    Symbolics => [
        i(Line(&[(1.5, 5.0), (5.5, 11.0)])), i(Line(&[(5.5, 5.0), (1.5, 11.0)])),
        a(Line(&[(8.0, 8.0), (14.5, 8.0)])), a(Line(&[(12.0, 5.5), (14.5, 8.0), (12.0, 10.5)])),
    ],
    /// Greek small pi.
    Constants => [
        i(Line(&[(2.0, 5.5), (3.5, 4.0), (14.0, 4.0)])),
        i(Line(&[(6.0, 4.0), (5.5, 9.5), (4.0, 13.0)])),
        i(Line(&[(10.5, 4.0), (10.5, 11.5), (11.5, 13.0), (13.0, 12.5)])),
    ],
    /// Tag.
    Label => [
        i(Loop(&[(1.5, 7.5), (1.5, 2.0), (7.5, 2.0), (14.0, 8.5), (8.5, 14.0)])),
        a(Dot(5.0, 5.4, 1.1)),
    ],
    /// Wave under a letter.
    Spelling => [
        i(Line(&[(3.5, 9.5), (8.0, 1.5), (12.5, 9.5)])), i(Line(&[(5.2, 6.5), (10.8, 6.5)])),
        a(Line(&[(1.5, 14.0), (3.7, 12.0), (5.9, 14.0), (8.0, 12.0), (10.1, 14.0), (12.3, 12.0), (14.5, 14.0)])),
    ],
    /// Ruler.
    Units => [
        i(Rect(1.5, 5.0, 14.5, 11.5, 1.0)),
        a(Line(&[(4.5, 5.0), (4.5, 8.0)])), a(Line(&[(8.0, 5.0), (8.0, 9.0)])),
        a(Line(&[(11.5, 5.0), (11.5, 8.0)])),
    ],
    /// Bracketed 2×2 matrix.
    Matrix => [
        i(Line(&[(4.5, 1.5), (1.5, 1.5), (1.5, 14.5), (4.5, 14.5)])),
        i(Line(&[(11.5, 1.5), (14.5, 1.5), (14.5, 14.5), (11.5, 14.5)])),
        i(Dot(5.75, 5.5, 1.1)), i(Dot(10.25, 5.5, 1.1)), i(Dot(5.75, 10.5, 1.1)), a(Dot(10.25, 10.5, 1.1)),
    ],
    /// New row above a table.
    RowAbove => [
        i(Rect(1.5, 8.5, 14.5, 14.5, 1.0)), i(Line(&[(8.0, 8.5), (8.0, 14.5)])),
        a(Line(&[(8.0, 1.0), (8.0, 6.0)])), a(Line(&[(5.5, 3.5), (10.5, 3.5)])),
    ],
    /// New row below a table.
    RowBelow => [
        i(Rect(1.5, 1.5, 14.5, 7.5, 1.0)), i(Line(&[(8.0, 1.5), (8.0, 7.5)])),
        a(Line(&[(8.0, 10.0), (8.0, 15.0)])), a(Line(&[(5.5, 12.5), (10.5, 12.5)])),
    ],
    /// New column left of a table.
    ColumnLeft => [
        i(Rect(8.5, 1.5, 14.5, 14.5, 1.0)), i(Line(&[(8.5, 8.0), (14.5, 8.0)])),
        a(Line(&[(1.0, 8.0), (6.0, 8.0)])), a(Line(&[(3.5, 5.5), (3.5, 10.5)])),
    ],
    /// New column right of a table.
    ColumnRight => [
        i(Rect(1.5, 1.5, 7.5, 14.5, 1.0)), i(Line(&[(1.5, 8.0), (7.5, 8.0)])),
        a(Line(&[(10.0, 8.0), (15.0, 8.0)])), a(Line(&[(12.5, 5.5), (12.5, 10.5)])),
    ],
    /// Table row with a cross.
    RowDelete => [
        i(Rect(1.5, 1.5, 14.5, 7.5, 1.0)), i(Line(&[(8.0, 1.5), (8.0, 7.5)])),
        a(Line(&[(6.0, 10.5), (10.0, 14.5)])), a(Line(&[(10.0, 10.5), (6.0, 14.5)])),
    ],
    /// Table column with a cross.
    ColumnDelete => [
        i(Rect(1.5, 1.5, 7.5, 14.5, 1.0)), i(Line(&[(1.5, 8.0), (7.5, 8.0)])),
        a(Line(&[(10.5, 6.0), (14.5, 10.0)])), a(Line(&[(14.5, 6.0), (10.5, 10.0)])),
    ],
    /// Curve in L-shaped axes.
    PlotXy => [AXES, a(Line(&[(4.5, 11.0), (7.0, 6.5), (9.5, 8.5), (13.5, 3.0)]))],
    /// Circle with spokes and a curve.
    PlotPolar => [
        i(Circle(8.0, 8.0, 6.25)), i(Line(&[(1.75, 8.0), (14.25, 8.0)])), i(Line(&[(8.0, 1.75), (8.0, 14.25)])),
        a(Circle(8.0, 5.5, 2.5)),
    ],
    /// Nested contour rings.
    PlotContour => [i(Rect(1.5, 2.5, 14.5, 13.5, 5.5)), i(Rect(4.0, 5.0, 12.0, 11.0, 3.0)), a(Dot(8.0, 8.0, 1.4))],
    /// Isometric cube.
    Plot3d => [
        i(Loop(&[(8.0, 1.5), (13.75, 4.75), (13.75, 11.25), (8.0, 14.5), (2.25, 11.25), (2.25, 4.75)])),
        a(Line(&[(2.25, 4.75), (8.0, 8.0), (13.75, 4.75)])), a(Line(&[(8.0, 8.0), (8.0, 14.5)])),
    ],
    /// Curve with a plus.
    TraceAdd => [
        i(Line(&[(1.5, 13.0), (5.0, 7.0), (8.0, 10.0), (14.0, 9.0)])),
        a(Line(&[(11.5, 1.5), (11.5, 6.5)])), a(Line(&[(9.0, 4.0), (14.0, 4.0)])),
    ],
    /// Curve with a minus.
    TraceRemove => [
        i(Line(&[(1.5, 13.0), (5.0, 7.0), (8.0, 10.0), (14.0, 9.0)])),
        a(Line(&[(9.0, 4.0), (14.0, 4.0)])),
    ],
    /// Bars of different heights.
    TraceType => [
        i(Line(&[(1.5, 14.0), (14.5, 14.0)])), i(Rect(2.5, 8.5, 5.0, 14.0, 0.0)),
        a(Rect(6.75, 2.5, 9.25, 14.0, 0.0)), i(Rect(11.0, 6.0, 13.5, 14.0, 0.0)),
    ],
    /// Horizontal bars of different lengths.
    TraceBar => [
        i(Line(&[(2.0, 1.5), (2.0, 14.5)])), i(Rect(2.0, 2.5, 7.5, 5.0, 0.0)),
        a(Rect(2.0, 6.75, 13.5, 9.25, 0.0)), i(Rect(2.0, 11.0, 10.0, 13.5, 0.0)),
    ],
    /// Points on thin stems.
    TraceStem => [
        i(Line(&[(1.5, 14.0), (14.5, 14.0)])), i(Line(&[(3.5, 14.0), (3.5, 8.5)])), a(Dot(3.5, 7.5, 1.7)),
        i(Line(&[(8.0, 14.0), (8.0, 4.0)])), a(Dot(8.0, 3.2, 1.7)),
        i(Line(&[(12.5, 14.0), (12.5, 7.0)])), a(Dot(12.5, 6.0, 1.7)),
    ],
    /// Stairs.
    TraceStep => [AXES, a(Line(&[(4.5, 11.0), (7.5, 11.0), (7.5, 7.0), (10.5, 7.0), (10.5, 3.5), (13.5, 3.5)]))],
    /// Several curves above each other.
    TraceWaterfall => [
        i(Line(&[(1.5, 5.0), (5.0, 1.8), (8.5, 4.6), (14.5, 2.6)])),
        a(Line(&[(1.5, 9.5), (5.0, 6.3), (8.5, 9.1), (14.5, 7.1)])),
        i(Line(&[(1.5, 14.0), (5.0, 10.8), (8.5, 13.6), (14.5, 11.6)])),
    ],
    /// Capped lines through points.
    TraceError => [
        i(Line(&[(4.5, 6.0), (4.5, 13.5)])), i(Line(&[(2.5, 6.0), (6.5, 6.0)])), i(Line(&[(2.5, 13.5), (6.5, 13.5)])),
        a(Line(&[(11.5, 2.0), (11.5, 10.5)])), a(Line(&[(9.5, 2.0), (13.5, 2.0)])), a(Line(&[(9.5, 10.5), (13.5, 10.5)])),
    ],
    /// Box with a median and whiskers.
    TraceBox => [
        i(Line(&[(8.0, 1.5), (8.0, 4.5)])), i(Line(&[(5.5, 1.5), (10.5, 1.5)])),
        i(Rect(3.5, 4.5, 12.5, 11.0, 0.0)), a(Line(&[(3.5, 8.0), (12.5, 8.0)])),
        i(Line(&[(8.0, 11.0), (8.0, 14.5)])), i(Line(&[(5.5, 14.5), (10.5, 14.5)])),
    ],
    /// Two separate slopes.
    TraceEffects => [
        i(Line(&[(2.6, 11.0), (6.0, 4.5)])), i(Dot(2.6, 11.0, 1.4)), i(Dot(6.0, 4.5, 1.4)),
        a(Line(&[(10.0, 6.0), (13.4, 10.0)])), a(Dot(10.0, 6.0, 1.4)), a(Dot(13.4, 10.0, 1.4)),
    ],
    /// Marked horizontal axis.
    AxisX => [
        i(Line(&[(2.5, 1.5), (2.5, 11.5)])), a(Line(&[(2.5, 11.5), (14.5, 11.5)])),
        a(Line(&[(6.0, 11.5), (6.0, 14.5)])), a(Line(&[(9.5, 11.5), (9.5, 14.5)])), a(Line(&[(13.0, 11.5), (13.0, 14.5)])),
    ],
    /// Marked vertical axis.
    AxisY => [
        i(Line(&[(4.5, 13.5), (14.5, 13.5)])), a(Line(&[(4.5, 1.5), (4.5, 13.5)])),
        a(Line(&[(1.5, 3.0), (4.5, 3.0)])), a(Line(&[(1.5, 6.5), (4.5, 6.5)])), a(Line(&[(1.5, 10.0), (4.5, 10.0)])),
    ],
    /// Marked height axis behind a base.
    AxisZ => [
        a(Line(&[(8.0, 1.5), (8.0, 10.0)])), a(Line(&[(5.5, 3.0), (8.0, 3.0)])), a(Line(&[(5.5, 6.5), (8.0, 6.5)])),
        i(Line(&[(1.5, 13.5), (8.0, 10.0), (14.5, 13.5)])),
    ],
    /// Plot with a title above it.
    Titles => [
        a(Line(&[(4.5, 2.5), (11.5, 2.5)])), i(Rect(2.0, 5.5, 14.0, 14.0, 0.0)),
        i(Line(&[(4.5, 11.5), (7.0, 8.5), (9.0, 10.5), (12.0, 7.5)])),
    ],
    /// Solid, dashed and dotted lines.
    LineStyle => [
        i(Line(&[(1.5, 3.5), (14.5, 3.5)])),
        a(Line(&[(1.5, 8.0), (4.5, 8.0)])), a(Line(&[(6.5, 8.0), (9.5, 8.0)])), a(Line(&[(11.5, 8.0), (14.5, 8.0)])),
        i(Dot(2.2, 12.5, 0.8)), i(Dot(5.0, 12.5, 0.8)), i(Dot(8.0, 12.5, 0.8)), i(Dot(11.0, 12.5, 0.8)), i(Dot(13.8, 12.5, 0.8)),
    ],
    /// Lines of growing weight.
    Thickness => [
        i(Line(&[(1.5, 3.5), (14.5, 3.5)])),
        i(Fill(&[(1.0, 6.5), (15.0, 6.5), (15.0, 8.5), (1.0, 8.5)])),
        a(Fill(&[(1.0, 11.0), (15.0, 11.0), (15.0, 14.0), (1.0, 14.0)])),
    ],
    /// Marker shapes.
    Symbol => [
        i(Circle(4.5, 4.5, 2.75)), i(Rect(9.5, 2.0, 14.0, 6.5, 0.0)),
        a(Loop(&[(8.0, 8.5), (11.5, 14.0), (4.5, 14.0)])),
    ],
    /// Ink drop.
    Color => [
        i(Line(&[(4.2, 7.3), (8.0, 1.5), (11.8, 7.3)])), i(Arc(8.0, 9.75, 4.5, -33.0, 213.0)),
        a(Arc(8.0, 9.75, 2.2, 30.0, 110.0)),
    ],
    /// Legend rows.
    Legend => [
        a(Line(&[(1.5, 4.5), (5.0, 4.5)])), i(Line(&[(7.5, 4.5), (14.5, 4.5)])),
        i(Dot(3.25, 11.0, 1.2)), i(Line(&[(7.5, 11.0), (14.5, 11.0)])),
    ],
    /// Axes with logarithmic ticks along x.
    LogX => [
        AXES,
        a(Line(&[(5.5, 13.5), (5.5, 7.5)])), a(Line(&[(9.0, 13.5), (9.0, 7.5)])),
        a(Line(&[(11.5, 13.5), (11.5, 7.5)])), a(Line(&[(13.5, 13.5), (13.5, 7.5)])),
    ],
    /// Axes with logarithmic ticks along y.
    LogY => [
        AXES,
        a(Line(&[(2.5, 10.5), (8.5, 10.5)])), a(Line(&[(2.5, 7.0), (8.5, 7.0)])),
        a(Line(&[(2.5, 4.5), (8.5, 4.5)])), a(Line(&[(2.5, 2.5), (8.5, 2.5)])),
    ],
    /// Boxed axes.
    AxesBoxed => [i(Rect(2.0, 2.0, 14.0, 14.0, 0.0)), a(Line(&[(4.5, 11.0), (8.0, 6.0), (11.5, 8.5)]))],
    /// Axes crossing at the origin.
    AxesCrossed => [i(Line(&[(8.0, 1.5), (8.0, 14.5)])), i(Line(&[(1.5, 8.0), (14.5, 8.0)])), a(Dot(8.0, 8.0, 1.6))],
    /// Grid.
    Grid => [
        i(Rect(1.5, 1.5, 14.5, 14.5, 1.0)),
        a(Line(&[(5.5, 1.5), (5.5, 14.5)])), a(Line(&[(10.5, 1.5), (10.5, 14.5)])),
        a(Line(&[(1.5, 5.5), (14.5, 5.5)])), a(Line(&[(1.5, 10.5), (14.5, 10.5)])),
    ],
    /// Axes with a marker line.
    Marker => [AXES, a(Line(&[(9.5, 1.5), (9.5, 13.5)])), a(Dot(9.5, 5.5, 1.7))],
    /// Crosshair.
    Crosshair => [
        i(Circle(8.0, 8.0, 4.75)),
        a(Line(&[(8.0, 1.0), (8.0, 5.5)])), a(Line(&[(8.0, 10.5), (8.0, 15.0)])),
        a(Line(&[(1.0, 8.0), (5.5, 8.0)])), a(Line(&[(10.5, 8.0), (15.0, 8.0)])),
    ],
    /// Axes with expression slots.
    AxisExpression => [
        i(Line(&[(5.5, 1.5), (5.5, 10.5), (14.5, 10.5)])),
        a(Rect(1.5, 4.0, 3.5, 7.0, 0.0)), a(Rect(8.5, 12.5, 11.5, 14.5, 0.0)),
    ],
    /// Wire mesh.
    Wireframe => [
        i(Loop(&[(1.0, 10.5), (5.5, 4.0), (15.0, 4.0), (10.5, 10.5)])),
        a(Line(&[(3.25, 7.25), (12.75, 7.25)])), a(Line(&[(5.75, 10.5), (10.25, 4.0)])),
    ],
    /// Filled surface.
    Surface => [
        a(Fill(&[(1.5, 11.5), (6.0, 5.0), (14.5, 5.0), (10.0, 11.5)])),
        i(Loop(&[(1.5, 11.5), (6.0, 5.0), (14.5, 5.0), (10.0, 11.5)])),
    ],
    /// Vertical colour scale.
    Colorbar => [
        i(Rect(3.5, 1.5, 8.5, 14.5, 1.0)), a(Fill(&[(4.0, 8.0), (8.0, 8.0), (8.0, 14.0), (4.0, 14.0)])),
        i(Line(&[(10.5, 3.5), (12.5, 3.5)])), i(Line(&[(10.5, 8.0), (12.5, 8.0)])), i(Line(&[(10.5, 12.5), (12.5, 12.5)])),
    ],
    /// Converging projection lines.
    Projection => [
        i(Rect(1.5, 1.5, 14.5, 14.5, 0.0)), a(Rect(5.5, 5.5, 10.5, 10.5, 0.0)),
        i(Line(&[(1.5, 1.5), (5.5, 5.5)])), i(Line(&[(14.5, 1.5), (10.5, 5.5)])),
        i(Line(&[(1.5, 14.5), (5.5, 10.5)])), i(Line(&[(14.5, 14.5), (10.5, 10.5)])),
    ],
    /// Hash sign.
    Number => [
        i(Line(&[(6.5, 2.0), (5.0, 14.0)])), i(Line(&[(11.0, 2.0), (9.5, 14.0)])),
        a(Line(&[(2.5, 5.5), (14.0, 5.5)])), a(Line(&[(2.0, 10.5), (13.5, 10.5)])),
    ],
    /// Zero and one.
    Radix => [i(Rect(2.0, 3.0, 7.0, 13.0, 2.5)), a(Line(&[(9.5, 5.0), (12.0, 3.0), (12.0, 13.0)])), a(Line(&[(9.5, 13.0), (14.5, 13.0)]))],
    /// Vector in the complex plane.
    Complex => [AXES, a(Line(&[(2.5, 13.5), (11.5, 4.5)])), a(Line(&[(7.5, 4.0), (12.0, 4.0), (12.0, 8.5)]))],
    /// Gauge crossing a dashed limit.
    Threshold => [
        i(Line(&[(1.5, 13.0), (5.0, 11.5), (8.5, 7.0), (14.5, 2.5)])),
        a(Line(&[(1.5, 6.5), (4.0, 6.5)])), a(Line(&[(6.0, 6.5), (8.5, 6.5)])), a(Line(&[(10.5, 6.5), (14.5, 6.5)])),
    ],
    /// Eraser.
    Clear => [
        i(Loop(&[(1.5, 10.0), (8.5, 3.0), (13.5, 8.0), (7.5, 14.0), (5.5, 14.0)])),
        a(Line(&[(5.0, 6.5), (10.0, 11.5)])), i(Line(&[(7.5, 14.0), (14.5, 14.0)])),
    ],
    /// Chevron left.
    PagePrev => [i(Line(&[(10.0, 3.5), (5.5, 8.0), (10.0, 12.5)]))],
    /// Chevron right.
    PageNext => [i(Line(&[(6.0, 3.5), (10.5, 8.0), (6.0, 12.5)]))],
    /// Chevron up.
    MoveUp => [i(Line(&[(4.0, 10.0), (8.0, 6.0), (12.0, 10.0)]))],
    /// Chevron down.
    MoveDown => [i(Line(&[(4.0, 6.0), (8.0, 10.0), (12.0, 6.0)]))],
    /// Page with a plus badge.
    PageAdd => [PAGE_CUT, a(Line(&[(12.0, 9.5), (12.0, 14.5)])), a(Line(&[(9.5, 12.0), (14.5, 12.0)]))],
    /// Page with a minus badge.
    PageRemove => [PAGE_CUT, a(Line(&[(9.5, 12.0), (14.5, 12.0)]))],
    /// Lines moved apart by a new one.
    LineAdd => [
        i(Line(&[(2.0, 2.5), (14.0, 2.5)])), i(Line(&[(2.0, 13.5), (14.0, 13.5)])),
        a(Line(&[(8.0, 5.0), (8.0, 11.0)])), a(Line(&[(5.0, 8.0), (11.0, 8.0)])),
    ],
    /// Lines with one taken out between them.
    LineRemove => [
        i(Line(&[(2.0, 2.5), (14.0, 2.5)])), i(Line(&[(2.0, 13.5), (14.0, 13.5)])),
        a(Line(&[(5.0, 8.0), (11.0, 8.0)])),
    ],
    /// Lines pulled together.
    CloseGap => [
        i(Line(&[(2.0, 1.5), (14.0, 1.5)])), i(Line(&[(2.0, 14.5), (14.0, 14.5)])),
        a(Line(&[(5.5, 4.0), (8.0, 6.5), (10.5, 4.0)])), a(Line(&[(5.5, 12.0), (8.0, 9.5), (10.5, 12.0)])),
    ],
    /// Sheet with a filled corner.
    PageColor => [
        i(Rect(2.5, 1.5, 13.5, 14.5, 1.0)), a(Line(&[(5.0, 11.5), (11.0, 11.5)])), a(Line(&[(5.0, 9.0), (11.0, 9.0)])),
    ],
    /// Page with margins.
    PageSetup => [
        i(Rect(2.5, 1.5, 13.5, 14.5, 1.0)), a(Rect(5.0, 4.5, 11.0, 11.5, 0.0)),
    ],
    /// Page with a header band.
    Header => [i(Rect(2.5, 1.5, 13.5, 14.5, 1.0)), a(Line(&[(5.0, 4.5), (11.0, 4.5)])), i(Line(&[(2.5, 7.0), (13.5, 7.0)]))],
    /// Page with a footer band.
    Footer => [i(Rect(2.5, 1.5, 13.5, 14.5, 1.0)), a(Line(&[(5.0, 11.5), (11.0, 11.5)])), i(Line(&[(2.5, 9.0), (13.5, 9.0)]))],
    /// Crescent moon.
    Theme => [
        i(Arc(8.0, 8.0, 6.0, 20.0, 285.0)), i(Arc(12.2, 4.3, 5.2, 72.0, 213.0)),
    ],
    /// Sliders.
    Preferences => [
        i(Line(&[(1.5, 4.5), (8.5, 4.5)])), i(Line(&[(12.5, 4.5), (14.5, 4.5)])), a(Circle(10.5, 4.5, 1.9)),
        i(Line(&[(1.5, 11.5), (3.5, 11.5)])), i(Line(&[(7.5, 11.5), (14.5, 11.5)])), a(Circle(5.5, 11.5, 1.9)),
    ],
    /// Collapsible band.
    Area => [
        i(Rect(1.5, 2.5, 14.5, 13.5, 1.0)), i(Line(&[(1.5, 6.5), (14.5, 6.5)])),
        a(Line(&[(6.0, 9.0), (8.0, 11.0), (10.0, 9.0)])),
    ],
    /// Landscape picture.
    Image => [
        i(Rect(1.5, 2.5, 14.5, 13.5, 1.0)), a(Dot(5.0, 5.8, 1.3)),
        i(Line(&[(1.5, 12.0), (5.5, 8.5), (8.0, 11.0), (11.0, 7.0), (14.5, 10.5)])),
    ],
    /// Table with a header row.
    Table => [
        i(Rect(1.5, 2.5, 14.5, 13.5, 1.0)), a(Line(&[(1.5, 6.0), (14.5, 6.0)])),
        i(Line(&[(1.5, 9.75), (14.5, 9.75)])), i(Line(&[(8.0, 6.0), (8.0, 13.5)])),
    ],
    /// Brace grouping equations.
    SolveBlock => [
        i(Line(&[(5.5, 1.5), (4.0, 2.5), (4.0, 6.5), (2.0, 8.0), (4.0, 9.5), (4.0, 13.5), (5.5, 14.5)])),
        i(Line(&[(8.0, 4.0), (14.0, 4.0)])), i(Line(&[(8.0, 8.0), (14.0, 8.0)])), a(Line(&[(8.0, 12.0), (12.0, 12.0)])),
    ],
    /// Arrows pointing at a fold.
    Collapse => [
        i(Line(&[(1.5, 8.0), (14.5, 8.0)])),
        a(Line(&[(5.5, 2.5), (8.0, 5.0), (10.5, 2.5)])), a(Line(&[(5.5, 13.5), (8.0, 11.0), (10.5, 13.5)])),
    ],
    /// Arrows pointing away from a fold.
    Expand => [
        i(Line(&[(1.5, 8.0), (14.5, 8.0)])),
        a(Line(&[(5.5, 5.0), (8.0, 2.5), (10.5, 5.0)])), a(Line(&[(5.5, 11.0), (8.0, 13.5), (10.5, 11.0)])),
    ],
    /// Emphasised frame.
    Border => [a(Rect(1.5, 1.5, 14.5, 14.5, 1.5)), i(Line(&[(5.0, 6.5), (11.0, 6.5)])), i(Line(&[(5.0, 9.5), (9.0, 9.5)]))],
    /// Closed padlock.
    Lock => [
        i(Rect(3.0, 7.0, 13.0, 14.5, 1.0)), i(Line(&[(5.0, 7.0), (5.0, 4.75)])), i(Line(&[(11.0, 7.0), (11.0, 4.75)])),
        i(Arc(8.0, 4.75, 3.0, 180.0, 360.0)), a(Dot(8.0, 10.75, 1.3)),
    ],
    /// Open padlock.
    Unlock => [
        i(Rect(3.0, 7.0, 13.0, 14.5, 1.0)), i(Line(&[(5.0, 7.0), (5.0, 4.75)])),
        i(Arc(8.0, 4.75, 3.0, 180.0, 340.0)), a(Dot(8.0, 10.75, 1.3)),
    ],
    /// Blocks against a left guide.
    AlignLeft => [a(Line(&[(1.5, 1.5), (1.5, 14.5)])), i(Rect(4.0, 3.0, 13.5, 6.5, 0.5)), i(Rect(4.0, 9.5, 9.5, 13.0, 0.5))],
    /// Blocks against a right guide.
    AlignRight => [a(Line(&[(14.5, 1.5), (14.5, 14.5)])), i(Rect(2.5, 3.0, 12.0, 6.5, 0.5)), i(Rect(6.5, 9.5, 12.0, 13.0, 0.5))],
    /// Blocks against a top guide.
    AlignTop => [a(Line(&[(1.5, 1.5), (14.5, 1.5)])), i(Rect(3.0, 4.0, 6.5, 13.5, 0.5)), i(Rect(9.5, 4.0, 13.0, 9.5, 0.5))],
    /// Blocks against a bottom guide.
    AlignBottom => [a(Line(&[(1.5, 14.5), (14.5, 14.5)])), i(Rect(3.0, 2.5, 6.5, 12.0, 0.5)), i(Rect(9.5, 6.5, 13.0, 12.0, 0.5))],
    /// Blocks pushed apart sideways.
    SeparateHorizontal => [
        i(Rect(1.5, 3.0, 4.5, 13.0, 0.5)), i(Rect(11.5, 3.0, 14.5, 13.0, 0.5)), a(Line(&[(8.0, 1.5), (8.0, 14.5)])),
    ],
    /// Blocks pushed apart up and down.
    SeparateVertical => [
        i(Rect(3.0, 1.5, 13.0, 4.5, 0.5)), i(Rect(3.0, 11.5, 13.0, 14.5, 0.5)), a(Line(&[(1.5, 8.0), (14.5, 8.0)])),
    ],
    /// Stop square in a circle.
    Stop => [i(Circle(8.0, 8.0, 6.25)), a(Fill(&[(5.75, 5.75), (10.25, 5.75), (10.25, 10.25), (5.75, 10.25)]))],
    /// Play triangle inside a circular arrow.
    AutoCalculate => [
        i(Arc(8.0, 8.0, 6.25, -60.0, 235.0)), i(Line(&[(1.6, 2.6), (4.4, 2.9), (4.6, 5.6)])),
        a(Fill(&[(6.25, 5.0), (11.0, 8.0), (6.25, 11.0)])),
    ],
    /// Circle with a slash.
    Disable => [i(Circle(8.0, 8.0, 6.25)), a(Line(&[(3.6, 12.4), (12.4, 3.6)]))],
    /// Jump to the first item.
    First => [a(Line(&[(3.5, 3.5), (3.5, 12.5)])), i(Line(&[(11.5, 3.5), (7.0, 8.0), (11.5, 12.5)]))],
    /// Jump to the last item.
    Last => [a(Line(&[(12.5, 3.5), (12.5, 12.5)])), i(Line(&[(4.5, 3.5), (9.0, 8.0), (4.5, 12.5)]))],
    /// Italic f with parentheses.
    Functions => [
        i(Arc(8.0, 4.0, 2.0, 190.0, 340.0)), i(Line(&[(6.0, 4.0), (4.5, 12.5), (3.0, 14.0), (1.5, 13.5)])),
        i(Line(&[(3.5, 7.5), (8.5, 7.5)])),
        a(Line(&[(10.0, 8.5), (14.0, 13.5)])), a(Line(&[(14.0, 8.5), (10.0, 13.5)])),
    ],
    /// Page with an incoming arrow.
    Import => [
        PAGE_CUT,
        a(Line(&[(14.5, 11.5), (7.5, 11.5)])), a(Line(&[(10.0, 9.0), (7.5, 11.5), (10.0, 14.0)])),
    ],
    /// Page linked into another page.
    Include => [
        i(Rect(1.5, 1.5, 10.5, 11.5, 1.0)), a(Line(&[(5.0, 6.5), (14.5, 6.5), (14.5, 14.5), (5.5, 14.5), (5.5, 14.0)])),
        a(Line(&[(7.5, 4.0), (5.0, 6.5), (7.5, 9.0)])),
    ],
    /// Circular arrow.
    Reload => [i(Arc(8.0, 8.0, 5.75, -20.0, 270.0)), a(Line(&[(5.75, 0.75), (8.25, 2.25), (6.5, 4.75)]))],
    /// Slider control.
    Slider => [i(Line(&[(1.5, 8.0), (6.5, 8.0)])), a(Circle(9.0, 8.0, 2.5)), i(Line(&[(11.5, 8.0), (14.5, 8.0)]))],
    /// Checked box.
    CheckBox => [i(Rect(2.5, 2.5, 13.5, 13.5, 2.0)), a(Line(&[(5.0, 8.0), (7.25, 10.5), (11.0, 5.5)]))],
    /// Drop-down control.
    ComboBox => [i(Rect(1.5, 4.0, 14.5, 12.0, 1.5)), a(Line(&[(8.5, 7.0), (10.5, 9.0), (12.5, 7.0)])), i(Line(&[(4.0, 8.0), (6.0, 8.0)]))],
    /// List with one chosen row.
    ListBox => [
        i(Rect(1.5, 2.5, 14.5, 13.5, 1.5)), i(Line(&[(4.0, 5.5), (12.0, 5.5)])),
        a(Line(&[(4.0, 8.0), (12.0, 8.0)])), i(Line(&[(4.0, 10.5), (12.0, 10.5)])),
    ],
    /// Push button under a pointer.
    Button => [
        i(Line(&[(6.0, 11.0), (3.0, 11.0), (1.5, 9.5), (1.5, 5.0), (3.0, 3.5), (13.0, 3.5), (14.5, 5.0), (14.5, 7.0)])),
        a(Loop(&[(8.0, 7.5), (8.0, 14.0), (9.9, 12.4), (12.6, 12.2)])),
    ],
    /// Text field with a caret.
    TextField => [i(Rect(1.5, 4.0, 14.5, 12.0, 1.5)), a(Line(&[(4.5, 6.0), (4.5, 10.0)]))],
    /// Radio button.
    Radio => [i(Circle(8.0, 8.0, 5.75)), a(Dot(8.0, 8.0, 2.4))],
    /// Bold B.
    Bold => [
        i(Line(&[(4.5, 2.5), (4.5, 13.5)])), i(Line(&[(5.4, 2.5), (5.4, 13.5)])),
        i(Line(&[(4.5, 2.5), (8.5, 2.5)])), i(Arc(8.5, 5.1, 2.6, -90.0, 90.0)), i(Line(&[(4.5, 7.7), (9.0, 7.7)])),
        i(Arc(9.0, 10.6, 2.9, -90.0, 90.0)), i(Line(&[(4.5, 13.5), (9.0, 13.5)])),
        i(Arc(8.0, 5.1, 2.6, -80.0, 80.0)), i(Arc(8.4, 10.6, 2.9, -80.0, 80.0)),
    ],
    /// Italic I.
    Italic => [i(Line(&[(6.5, 2.5), (12.0, 2.5)])), i(Line(&[(9.5, 2.5), (6.5, 13.5)])), i(Line(&[(4.0, 13.5), (9.5, 13.5)]))],
    /// Underlined U.
    Underline => [
        i(Line(&[(4.5, 2.0), (4.5, 7.5)])), i(Arc(8.0, 7.5, 3.5, 0.0, 180.0)), i(Line(&[(11.5, 7.5), (11.5, 2.0)])),
        a(Line(&[(3.5, 14.0), (12.5, 14.0)])),
    ],
    /// Struck-through S.
    Strikethrough => [
        i(Line(&[(11.5, 4.5), (10.0, 2.75), (8.0, 2.25), (6.0, 2.75), (4.75, 4.5), (5.25, 6.25), (6.5, 7.2)])),
        i(Line(&[(10.0, 9.0), (11.25, 10.25), (11.25, 12.0), (10.0, 13.25), (8.0, 13.75), (6.0, 13.25), (4.5, 11.5)])),
        a(Line(&[(2.0, 8.0), (14.0, 8.0)])),
    ],
    /// x with a lowered 2.
    Subscript => [
        i(Line(&[(2.0, 3.5), (8.5, 11.5)])), i(Line(&[(8.5, 3.5), (2.0, 11.5)])),
        a(Line(&[(11.0, 10.5), (12.0, 9.5), (13.5, 9.75), (13.75, 11.0), (11.0, 14.0), (14.25, 14.0)])),
    ],
    /// x with a raised 2.
    Superscript => [
        i(Line(&[(2.0, 5.5), (8.5, 13.5)])), i(Line(&[(8.5, 5.5), (2.0, 13.5)])),
        a(Line(&[(11.0, 2.5), (12.0, 1.5), (13.5, 1.75), (13.75, 3.0), (11.0, 6.0), (14.25, 6.0)])),
    ],
    /// Letter A over a colour bar.
    TextColor => [
        i(Line(&[(4.0, 10.5), (8.0, 1.5), (12.0, 10.5)])), i(Line(&[(5.5, 7.5), (10.5, 7.5)])),
        a(Fill(&[(2.5, 12.5), (13.5, 12.5), (13.5, 15.0), (2.5, 15.0)])),
    ],
    /// Marker pen over a colour bar.
    Highlight => [
        i(Loop(&[(5.0, 7.5), (10.0, 1.5), (13.5, 4.5), (8.5, 10.5), (5.0, 10.5)])),
        a(Fill(&[(2.5, 12.5), (13.5, 12.5), (13.5, 15.0), (2.5, 15.0)])),
    ],
    /// Paint bucket over a colour bar.
    TextBackground => [
        i(Loop(&[(2.0, 6.5), (7.0, 1.5), (12.0, 6.5), (7.0, 11.0)])),
        i(Line(&[(2.5, 6.5), (11.5, 6.5)])), i(Dot(14.0, 9.0, 1.1)),
        a(Fill(&[(2.5, 12.5), (13.5, 12.5), (13.5, 15.0), (2.5, 15.0)])),
    ],
    /// Left-aligned lines.
    TextLeft => [
        i(Line(&[(2.0, 3.5), (14.0, 3.5)])), i(Line(&[(2.0, 6.5), (9.5, 6.5)])),
        i(Line(&[(2.0, 9.5), (14.0, 9.5)])), i(Line(&[(2.0, 12.5), (9.5, 12.5)])),
    ],
    /// Centred lines.
    TextCenter => [
        i(Line(&[(2.0, 3.5), (14.0, 3.5)])), i(Line(&[(4.5, 6.5), (11.5, 6.5)])),
        i(Line(&[(2.0, 9.5), (14.0, 9.5)])), i(Line(&[(4.5, 12.5), (11.5, 12.5)])),
    ],
    /// Right-aligned lines.
    TextRight => [
        i(Line(&[(2.0, 3.5), (14.0, 3.5)])), i(Line(&[(6.5, 6.5), (14.0, 6.5)])),
        i(Line(&[(2.0, 9.5), (14.0, 9.5)])), i(Line(&[(6.5, 12.5), (14.0, 12.5)])),
    ],
    /// Justified lines.
    TextJustify => [
        i(Line(&[(2.0, 3.5), (14.0, 3.5)])), i(Line(&[(2.0, 6.5), (14.0, 6.5)])),
        i(Line(&[(2.0, 9.5), (14.0, 9.5)])), i(Line(&[(2.0, 12.5), (14.0, 12.5)])),
    ],
    /// Bulleted list.
    ListBullet => [
        a(Dot(2.75, 3.5, 1.1)), a(Dot(2.75, 8.0, 1.1)), a(Dot(2.75, 12.5, 1.1)),
        i(Line(&[(6.0, 3.5), (14.5, 3.5)])), i(Line(&[(6.0, 8.0), (14.5, 8.0)])), i(Line(&[(6.0, 12.5), (14.5, 12.5)])),
    ],
    /// Numbered list.
    ListNumbered => [
        a(Line(&[(1.75, 2.75), (3.0, 2.0), (3.0, 6.0)])),
        a(Line(&[(1.5, 10.25), (2.5, 9.5), (3.75, 10.25), (3.5, 11.5), (1.5, 14.0), (4.0, 14.0)])),
        i(Line(&[(6.5, 4.5), (14.5, 4.5)])), i(Line(&[(6.5, 11.5), (14.5, 11.5)])),
    ],
    /// Lines shifted right.
    IndentMore => [
        i(Line(&[(1.5, 3.0), (14.5, 3.0)])), i(Line(&[(8.0, 6.5), (14.5, 6.5)])),
        i(Line(&[(8.0, 9.5), (14.5, 9.5)])), i(Line(&[(1.5, 13.0), (14.5, 13.0)])),
        a(Line(&[(2.5, 5.75), (4.75, 8.0), (2.5, 10.25)])),
    ],
    /// Lines shifted left.
    IndentLess => [
        i(Line(&[(1.5, 3.0), (14.5, 3.0)])), i(Line(&[(8.0, 6.5), (14.5, 6.5)])),
        i(Line(&[(8.0, 9.5), (14.5, 9.5)])), i(Line(&[(1.5, 13.0), (14.5, 13.0)])),
        a(Line(&[(4.75, 5.75), (2.5, 8.0), (4.75, 10.25)])),
    ],
    /// Pencil.
    Pencil => [
        i(Line(&[(3.0, 13.0), (3.9, 9.6), (11.0, 2.5), (13.5, 5.0), (6.4, 12.1), (3.0, 13.0)])),
        a(Line(&[(9.2, 4.3), (11.7, 6.8)])),
    ],
    /// Pilcrow.
    Paragraph => [
        i(Line(&[(13.0, 2.0), (6.5, 2.0)])), i(Arc(6.5, 5.25, 3.25, 90.0, 270.0)), i(Line(&[(6.5, 8.5), (8.5, 8.5)])),
        i(Line(&[(8.5, 2.0), (8.5, 14.5)])), a(Line(&[(11.5, 2.0), (11.5, 14.5)])),
    ],
    /// Chain links.
    Link => [
        i(Line(&[(6.5, 4.5), (4.5, 4.5)])), i(Arc(4.5, 8.0, 3.5, 90.0, 270.0)), i(Line(&[(4.5, 11.5), (6.5, 11.5)])),
        i(Line(&[(9.5, 4.5), (11.5, 4.5)])), i(Arc(11.5, 8.0, 3.5, -90.0, 90.0)), i(Line(&[(11.5, 11.5), (9.5, 11.5)])),
        a(Line(&[(5.5, 8.0), (10.5, 8.0)])),
    ],
    /// Text line with an inline formula.
    InlineMath => [
        i(Line(&[(1.5, 2.5), (14.5, 2.5)])), i(Line(&[(1.5, 13.5), (14.5, 13.5)])),
        i(Line(&[(1.5, 8.0), (4.0, 8.0)])),
        a(Line(&[(5.5, 8.5), (6.5, 8.5), (8.0, 11.0), (9.5, 5.5), (14.0, 5.5)])),
    ],
    /// Magnifier.
    Find => [i(Circle(7.0, 7.0, 4.75)), a(Line(&[(10.5, 10.5), (14.0, 14.0)]))],
    /// Two opposing arrows.
    Replace => [
        i(Line(&[(2.0, 5.5), (13.5, 5.5)])), i(Line(&[(10.5, 2.5), (13.5, 5.5), (10.5, 8.5)])),
        a(Line(&[(14.0, 11.5), (2.5, 11.5)])), a(Line(&[(5.0, 9.0), (2.5, 11.5), (5.0, 14.0)])),
    ],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_stays_inside_the_grid_and_has_ink() {
        for &icon in Icon::ALL {
            assert!(!icon.marks().is_empty(), "{icon:?} is empty");
            for mark in icon.marks() {
                let points = mark.shape.outline();
                assert!(points.len() >= 2, "{icon:?} has a degenerate mark");
                for (x, y) in points {
                    assert!(
                        (0.5..=GRID - 0.5).contains(&x) && (0.5..=GRID - 0.5).contains(&y),
                        "{icon:?} leaves the grid at ({x}, {y})"
                    );
                }
            }
        }
    }

    #[test]
    fn icons_are_visually_distinct() {
        for (index, &left) in Icon::ALL.iter().enumerate() {
            for &right in &Icon::ALL[index + 1..] {
                assert_ne!(left.marks(), right.marks(), "{left:?} equals {right:?}");
            }
        }
    }

    #[test]
    fn arcs_start_and_end_at_their_angles() {
        let points = Shape::Arc(8.0, 8.0, 4.0, 0.0, 90.0).outline();
        let (first, last) = (points[0], points[points.len() - 1]);
        assert!((first.0 - 12.0).abs() < 1e-4 && (first.1 - 8.0).abs() < 1e-4);
        assert!((last.0 - 8.0).abs() < 1e-4 && (last.1 - 12.0).abs() < 1e-4);
    }
}
