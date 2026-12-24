//! The alignment grid of a worksheet page: whole squares, anchored at the
//! top-left corner of the content area.
//!
//! The paper decides the unit, as in Mathcad: US paper has 0.2 in squares with
//! a stronger line every inch, metric paper has 5 mm squares with a stronger
//! line every 2 cm. The fine grid halves the squares. Mathcad lets the last
//! row and column be cut off by the margin; Mathcrab only ever shows whole
//! squares, and the margins of new worksheets are chosen so that nothing is
//! left over (see [`Margins::fitted_to_grid`]).
//!
//! Everything here is pure geometry in page-local points.

use mathcrab_document::{GridSize, POINTS_PER_CM, Page, Position, is_us_paper};

use crate::page_setup::{MAX_MARGIN_PT, Margins};
use crate::render_bridge::Rect;

/// Side of a standard grid square on US paper: 0.2 in.
pub const US_GRID_CELL_PT: f32 = 14.4;
/// Side of a standard grid square on metric paper: 5 mm.
pub const METRIC_GRID_CELL_PT: f32 = 0.5 * POINTS_PER_CM;
/// Standard squares between two stronger lines on US paper (1 in).
const US_MAJOR_CELLS: i32 = 5;
/// Standard squares between two stronger lines on metric paper (2 cm).
const METRIC_MAJOR_CELLS: i32 = 4;
/// Part of a square that counts as rounding noise when squares are counted.
const CELL_TOLERANCE: f32 = 0.01;

/// Side of a standard grid square on `page`, in points.
pub fn standard_cell_pt(page: Page) -> f32 {
    if is_us_paper(page) {
        US_GRID_CELL_PT
    } else {
        METRIC_GRID_CELL_PT
    }
}

/// The grid of one page, in page-local points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageGrid {
    /// Top-left corner of the first square: the content area's corner.
    pub origin: Position,
    /// Side of a square.
    pub cell: f32,
    /// Squares between two stronger lines.
    pub major: i32,
    /// Whole squares across the content area.
    pub columns: i32,
    /// Whole squares down the content area.
    pub rows: i32,
    page: Page,
}

impl PageGrid {
    /// First height from `top` down, on the grid below blocks, where a block
    /// of the size of `own` covers none of `taken` and ends above `bottom`.
    pub fn free_row(&self, top: f32, bottom: f32, own: Rect, taken: &[Rect]) -> Option<f32> {
        // Less than a tenth of a square is a touch, not an overlap.
        let slack = self.cell * 0.1;
        let height = own.height.min(bottom - self.origin.y);
        let mut y = top;
        loop {
            if y + height > bottom + slack {
                return None;
            }
            let covered = taken.iter().filter(|other| {
                own.x + slack < other.x + other.width
                    && other.x + slack < own.x + own.width
                    && y + slack < other.y + other.height
                    && other.y + slack < y + height
            });
            let end = covered.map(|other| other.y + other.height).reduce(f32::max);
            let Some(end) = end.filter(|end| end.is_finite()) else {
                return Some(y);
            };
            // One free square between the blocks.
            let row = ((end - self.origin.y) / self.cell).ceil() + 1.0;
            y = (self.origin.y + row * self.cell).max(y + self.cell);
        }
    }

    /// Last height above `top`, on the grid of [`Self::free_row`], where the
    /// block covers none of `taken` and ends above `bottom`.
    pub fn free_row_above(&self, top: f32, bottom: f32, own: Rect, taken: &[Rect]) -> Option<f32> {
        let last = ((top.min(bottom - own.height) - self.origin.y) / self.cell).floor();
        (0..=last.max(-1.0) as i32)
            .rev()
            .map(|row| self.origin.y + row as f32 * self.cell)
            .find(|&y| self.free_row(y, bottom, own, taken) == Some(y))
    }

    /// Grid of a page with these margins.
    pub fn new(page: Page, margins: Margins, size: GridSize) -> Self {
        let margins = margins.sanitized_for(page.width, page.height);
        let standard = standard_cell_pt(page);
        let divisions: i32 = match size {
            GridSize::Standard => 1,
            GridSize::Fine => 2,
        };
        // Counted in standard squares, so the fine grid covers the same area.
        let count = |length: f32| (length / standard + CELL_TOLERANCE).floor().max(0.0) as i32;
        let major = if is_us_paper(page) {
            US_MAJOR_CELLS
        } else {
            METRIC_MAJOR_CELLS
        };
        Self {
            origin: Position {
                x: margins.left,
                y: margins.top,
            },
            cell: standard / divisions as f32,
            major: major * divisions,
            columns: count(page.width - margins.left - margins.right) * divisions,
            rows: count(page.height - margins.top - margins.bottom) * divisions,
            page,
        }
    }

    /// The area covered by whole squares.
    pub fn rect(&self) -> Rect {
        Rect::new(
            self.origin.x,
            self.origin.y,
            self.columns as f32 * self.cell,
            self.rows as f32 * self.cell,
        )
    }

    /// Which lines to draw at `zoom`: every line, only the stronger ones, or
    /// none when even those would be closer than `min_screen_spacing_px`.
    pub fn line_step(&self, zoom: f32, min_screen_spacing_px: f32) -> Option<i32> {
        let spacing_px = self.cell * zoom;
        if spacing_px >= min_screen_spacing_px {
            Some(1)
        } else if spacing_px * self.major as f32 >= min_screen_spacing_px {
            Some(self.major)
        } else {
            None
        }
    }

    /// Nearest grid point at which a `size` box still fits on the page. The
    /// grid continues into the margins for this, as blocks may be put there.
    pub fn snap(&self, position: Position, size: (f32, f32)) -> Position {
        let axis = |value: f32, origin: f32, length: f32, page: f32| {
            let value = if value.is_finite() { value } else { 0.0 };
            let first = (-origin / self.cell - CELL_TOLERANCE).ceil();
            let last = ((page - length - origin) / self.cell + CELL_TOLERANCE).floor();
            let index = ((value - origin) / self.cell).round().min(last).max(first);
            (origin + index * self.cell).max(0.0)
        };
        Position {
            x: axis(position.x, self.origin.x, size.0, self.page.width),
            y: axis(position.y, self.origin.y, size.1, self.page.height),
        }
    }

    /// Distance from `position` to the nearest grid point.
    pub fn correction(&self, position: Position) -> Position {
        let axis = |value: f32, origin: f32| {
            origin + ((value - origin) / self.cell).round() * self.cell - value
        };
        Position {
            x: axis(position.x, self.origin.x),
            y: axis(position.y, self.origin.y),
        }
    }

    /// The first grid line at or below `y`. Half a point of slack keeps a
    /// block that ends on a line from skipping a row through rounding noise.
    pub fn row_at_or_below(&self, y: f32) -> f32 {
        self.origin.y + ((y - 0.5 - self.origin.y) / self.cell).ceil() * self.cell
    }
}

impl Margins {
    /// These margins changed as little as possible so that whole standard
    /// squares fill the content area of a `page`. What is left over is split
    /// evenly between the two opposite margins.
    pub fn fitted_to_grid(self, page: Page) -> Self {
        let margins = self.sanitized_for(page.width, page.height);
        let cell = standard_cell_pt(page);
        let (left, right) = fit_axis(page.width, margins.left, margins.right, cell);
        let (top, bottom) = fit_axis(page.height, margins.top, margins.bottom, cell);
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

/// Fit one direction: the changed `(start, end)` margins.
fn fit_axis(length: f32, start: f32, end: f32, cell: f32) -> (f32, f32) {
    let split = |cells: f32| {
        let change = (length - cells * cell - start - end) / 2.0;
        let (new_start, new_end) = (start + change, end + change);
        // A margin that is already (almost) gone cannot shrink any further.
        if new_start < 0.0 {
            (0.0, new_end + new_start)
        } else if new_end < 0.0 {
            (new_start + new_end, 0.0)
        } else {
            (new_start, new_end)
        }
    };
    let exact = (length - start - end) / cell;
    // Exactly half a square over goes to the margins.
    let nearest = (exact - 0.5 - CELL_TOLERANCE).ceil().max(1.0);
    let most = (length / cell + CELL_TOLERANCE).floor();
    let cells = nearest.min(most);
    let fitted = split(cells);
    if fitted.0.max(fitted.1) > MAX_MARGIN_PT && cells < most {
        return split(cells + 1.0);
    }
    (fitted.0.max(0.0), fitted.1.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page_setup::{DEFAULT_MARGIN_PT, PageOrientation, PageSetup, PageSize};

    const MM: f32 = POINTS_PER_CM / 10.0;

    /// Every paper size of Mathcad Prime in millimetres or points, portrait.
    fn papers() -> Vec<(&'static str, Page)> {
        let metric = |width: f32, height: f32| Page {
            width: width * MM,
            height: height * MM,
        };
        let us = |width: f32, height: f32| Page {
            width: width * 72.0,
            height: height * 72.0,
        };
        vec![
            ("A1", metric(594.0, 841.0)),
            ("A2", metric(420.0, 594.0)),
            ("A3", metric(297.0, 420.0)),
            ("A4", metric(210.0, 297.0)),
            ("A5", metric(148.0, 210.0)),
            ("Letter", us(8.5, 11.0)),
            ("Legal", us(8.5, 14.0)),
            ("Ledger", us(11.0, 17.0)),
        ]
    }

    fn whole(value: f32) -> bool {
        (value - value.round()).abs() < 2e-3
    }

    #[test]
    fn default_paper_gets_the_agreed_squares_and_margins() {
        let setup = |size, orientation| PageSetup {
            size,
            orientation,
            ..PageSetup::default()
        };
        let cases = [
            (
                PageSize::A4,
                PageOrientation::Portrait,
                32,
                49,
                25.0 * MM,
                26.0 * MM,
            ),
            (
                PageSize::A4,
                PageOrientation::Landscape,
                49,
                32,
                26.0 * MM,
                25.0 * MM,
            ),
            (
                PageSize::Letter,
                PageOrientation::Portrait,
                32,
                45,
                75.6,
                72.0,
            ),
            (
                PageSize::Letter,
                PageOrientation::Landscape,
                45,
                32,
                72.0,
                75.6,
            ),
        ];
        for (size, orientation, columns, rows, side, top) in cases {
            let setup = setup(size, orientation);
            let margins = setup.margins.fitted_to_grid(setup.page());
            for (value, expected) in [
                (margins.left, side),
                (margins.right, side),
                (margins.top, top),
                (margins.bottom, top),
            ] {
                assert!((value - expected).abs() < 0.01, "{setup}: {margins:?}");
            }
            let grid = PageGrid::new(setup.page(), margins, GridSize::Standard);
            assert_eq!((grid.columns, grid.rows), (columns, rows), "{setup}");
        }
    }

    #[test]
    fn every_paper_orientation_and_margin_gets_whole_squares() {
        let margins = [
            Margins::uniform(DEFAULT_MARGIN_PT),
            Margins::uniform(0.0),
            Margins::uniform(36.0),
            Margins::uniform(MAX_MARGIN_PT),
            Margins {
                top: 0.0,
                right: 101.0,
                bottom: 53.3,
                left: 17.0,
            },
        ];
        for (name, portrait) in papers() {
            let landscape = Page {
                width: portrait.height,
                height: portrait.width,
            };
            for page in [portrait, landscape] {
                for margins in margins {
                    let fitted = margins.fitted_to_grid(page);
                    let label = format!("{name} {page:?} {margins:?} -> {fitted:?}");
                    // Loading a file sanitizes its margins; that must not
                    // undo the fit.
                    assert_eq!(
                        fitted,
                        fitted.sanitized_for(page.width, page.height),
                        "{label}"
                    );
                    let cell = standard_cell_pt(page);
                    let columns = (page.width - fitted.left - fitted.right) / cell;
                    let rows = (page.height - fitted.top - fitted.bottom) / cell;
                    assert!(whole(columns) && whole(rows), "{label}: {columns} x {rows}");
                    for (before, after) in [
                        (margins.left + margins.right, fitted.left + fitted.right),
                        (margins.top + margins.bottom, fitted.top + fitted.bottom),
                    ] {
                        assert!((before - after).abs() <= cell * 1.02, "{label}");
                    }
                    for (size, divisions) in [(GridSize::Standard, 1), (GridSize::Fine, 2)] {
                        let grid = PageGrid::new(page, fitted, size);
                        assert_eq!(grid.columns, columns.round() as i32 * divisions, "{label}");
                        assert_eq!(grid.rows, rows.round() as i32 * divisions, "{label}");
                        let rect = grid.rect();
                        assert!((rect.right() - (page.width - fitted.right)).abs() < 0.05);
                        assert!((rect.bottom() - (page.height - fitted.bottom)).abs() < 0.05);
                    }
                }
            }
        }
    }

    #[test]
    fn stored_margins_keep_the_corner_and_drop_the_cut_squares() {
        // An imported Letter page with Mathcad's one-inch margins: 32.5
        // squares fit, 32 are shown, and the corner stays where the blocks
        // of the file are aligned.
        let grid = PageGrid::new(Page::default(), Margins::uniform(72.0), GridSize::Standard);
        assert_eq!((grid.columns, grid.rows), (32, 45));
        assert_eq!((grid.origin.x, grid.origin.y), (72.0, 72.0));
        assert!((grid.rect().right() - 532.8).abs() < 1e-3);
    }

    #[test]
    fn snapping_uses_the_drawn_squares_and_stays_on_the_page() {
        let page = Page::default();
        let margins = Margins::uniform(72.0).fitted_to_grid(page);
        let grid = PageGrid::new(page, margins, GridSize::Standard);
        let at = grid.snap(Position { x: 104.0, y: 90.0 }, (14.4, 14.4));
        assert!((at.x - (75.6 + 2.0 * 14.4)).abs() < 1e-3);
        assert!((at.y - (72.0 + 14.4)).abs() < 1e-3);
        for value in [-50.0, 0.0, 5000.0, f32::MAX, f32::NAN] {
            let at = grid.snap(Position { x: value, y: value }, (14.4, 14.4));
            assert!(at.x >= 0.0 && at.x + 14.4 <= page.width + 0.01, "{at:?}");
            assert!(at.y >= 0.0 && at.y + 14.4 <= page.height + 0.01, "{at:?}");
            assert!(whole((at.x - grid.origin.x) / grid.cell), "{at:?}");
            assert!(whole((at.y - grid.origin.y) / grid.cell), "{at:?}");
        }
        let start = Position { x: 100.0, y: 100.0 };
        let correction = grid.correction(start);
        assert!((start.x + correction.x - 104.4).abs() < 1e-3);
        assert!((start.y + correction.y - 100.8).abs() < 1e-3);
        assert!((grid.row_at_or_below(86.6) - 86.4).abs() < 1e-3);
        assert!((grid.row_at_or_below(87.5) - 100.8).abs() < 1e-3);
    }

    #[test]
    fn lines_thin_out_when_zoomed_out() {
        let us = PageGrid::new(Page::default(), Margins::uniform(72.0), GridSize::Standard);
        assert_eq!(us.line_step(1.0, 5.0), Some(1));
        assert_eq!(us.line_step(0.25, 5.0), Some(5));
        assert_eq!(us.line_step(0.05, 5.0), None);
        let fine = PageGrid::new(Page::default(), Margins::uniform(72.0), GridSize::Fine);
        assert_eq!(fine.line_step(0.75, 5.0), Some(1));
        assert_eq!(fine.line_step(0.25, 5.0), Some(10));
        let metric = PageGrid::new(
            PageSetup {
                size: PageSize::A4,
                ..PageSetup::default()
            }
            .page(),
            Margins::uniform(72.0),
            GridSize::Standard,
        );
        assert_eq!(metric.line_step(0.25, 5.0), Some(4));
    }

    #[test]
    fn free_row_goes_below_what_is_covered() {
        let grid = PageGrid::new(
            papers()[3].1,
            Margins::uniform(DEFAULT_MARGIN_PT),
            GridSize::Standard,
        );
        let at = |row: f32| grid.origin.y + row * grid.cell;
        let block = |row: f32, rows: f32| Rect::new(100.0, at(row), 50.0, rows * grid.cell);
        let own = block(2.0, 4.0);
        let free = |bottom: f32, taken: &[Rect]| grid.free_row(own.y, at(bottom), own, taken);
        assert_eq!(free(40.0, &[]), Some(own.y));
        // Beside, above and right below: nothing to do.
        let beside = Rect::new(150.0, own.y, 50.0, 90.0);
        assert_eq!(
            free(40.0, &[beside, block(0.0, 2.0), block(6.0, 1.0)]),
            Some(own.y)
        );
        // Below the first block it would cover the second one.
        let row = free(40.0, &[block(3.0, 1.0), block(8.0, 2.0)]).unwrap();
        assert!((row - at(11.0)).abs() < 0.01, "{row}");
        // No room left on the page.
        assert_eq!(free(12.0, &[block(3.0, 6.0)]), None);
    }
}
