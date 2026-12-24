//! Two-dimensional contour plots: grid evaluation, marching-squares isoline
//! extraction, filled color bands, value labels, and color bar legend.
//!
//! The module is completely toolkit-independent. Grid evaluation accepts either
//! an expression `z = f(x, y)` sampled over the X/Y axis ranges or an `M × N`
//! matrix (row index maps to X, column index to Y, matching Mathcad Prime's
//! `MappedMatrixData` convention). Contour geometry is produced in data
//! coordinates and then mapped to deterministic [`PlotDrawOp`] primitives for
//! both the egui painter and vector PDF export.

use std::time::Instant;

use mathcrab_core::{Dimension, Environment, Expr, Number, Value, lookup_unit_info};

use crate::bindings::draws_random;
use crate::error::PlotError;
use crate::eval::{EvaluatedPlot, apply_named_function, parse_expression};
use crate::geometry::{Point, PolygonPoints, Rect, TextMetrics, clip_polyline, measure_text};
use crate::layout::{
    AxisMap, LayoutInfo, PlotDrawOp, PlotLayoutOptions, PlotScene, Stroke, TextAnchor,
    compute_layout, draw_axes_xy, draw_background, draw_grid_xy, draw_title,
};
use crate::model::{Color, LineStyle, Plot, PlotLimits};
use crate::parallel;
use crate::ranges::{RangeGrid, evaluate_over_ranges};
use crate::specialize::specialize;

/// Default contour sampling resolution per axis.
pub const DEFAULT_CONTOUR_GRID_RESOLUTION: usize = 61;
/// Minimum accepted contour grid resolution per axis.
pub const MIN_CONTOUR_GRID_RESOLUTION: usize = 2;
/// Maximum accepted contour grid resolution per axis.
pub const MAX_CONTOUR_GRID_RESOLUTION: usize = 256;
/// Maximum number of explicit/automatic contour levels.
pub const MAX_CONTOUR_LEVELS: usize = 128;
/// Width in document points reserved to the right of a contour plot for the
/// color bar legend and its labels.
pub(crate) const CONTOUR_COLORBAR_WIDTH: f64 = 60.0;

/// Color palette used for contour bands, 3D surface shading, and legends.
///
/// Variants mirror Mathcad Prime's `ColorScheme` enum (`none`, `rainbow`,
/// `grayscale`, `gamma`, `topographical`, `blue`, `red`, `green`) with the
/// default `Rainbow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ColorMap {
    /// Rainbow / jet gradient (blue → cyan → green → yellow → red).
    #[default]
    Rainbow,
    /// Linear black-to-white grayscale.
    Grayscale,
    /// Gamma-corrected HSV spectrum (`value^2.2`), matching Mathcad's
    /// `GammaColorMap`.
    Gamma,
    /// Topographical palette (deep blue → green → brown → white).
    Topographical,
    /// Monochrome blue ramp.
    Blue,
    /// Monochrome red ramp.
    Red,
    /// Monochrome green ramp.
    Green,
    /// No color mapping (contour bands are omitted / trace colors are used).
    None,
}

impl ColorMap {
    /// All palettes in display order.
    pub const ALL: &'static [Self] = &[
        Self::Rainbow,
        Self::Grayscale,
        Self::Gamma,
        Self::Topographical,
        Self::Blue,
        Self::Red,
        Self::Green,
        Self::None,
    ];

    /// Human-readable palette name for menus and serialization diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rainbow => "Rainbow",
            Self::Grayscale => "Grayscale",
            Self::Gamma => "Gamma",
            Self::Topographical => "Topographical",
            Self::Blue => "Blue",
            Self::Red => "Red",
            Self::Green => "Green",
            Self::None => "None",
        }
    }

    /// Stable lowercase serialization key.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Rainbow => "rainbow",
            Self::Grayscale => "grayscale",
            Self::Gamma => "gamma",
            Self::Topographical => "topographical",
            Self::Blue => "blue",
            Self::Red => "red",
            Self::Green => "green",
            Self::None => "none",
        }
    }

    /// Parse a serialization key.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "none" => Some(Self::None),
            "rainbow" => Some(Self::Rainbow),
            "grayscale" => Some(Self::Grayscale),
            "gamma" => Some(Self::Gamma),
            "topographical" => Some(Self::Topographical),
            "blue" => Some(Self::Blue),
            "red" => Some(Self::Red),
            "green" => Some(Self::Green),
            _ => None,
        }
    }

    /// Sample the palette at normalized position `t` clamped to `[0, 1]`.
    pub fn sample(self, t: f64) -> Color {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match self {
            Self::Rainbow => gradient(
                t,
                &[
                    (0.0, Color::rgb(0, 0, 140)),
                    (0.2, Color::rgb(0, 90, 255)),
                    (0.4, Color::rgb(0, 190, 220)),
                    (0.55, Color::rgb(40, 200, 70)),
                    (0.72, Color::rgb(255, 220, 0)),
                    (0.88, Color::rgb(255, 110, 0)),
                    (1.0, Color::rgb(200, 0, 0)),
                ],
            ),
            Self::Grayscale => {
                let v = (t * 255.0).round() as u8;
                Color::rgb(v, v, v)
            }
            Self::Gamma => {
                // Mathcad GammaColorMap: HSV with Value = t^2.2 sweeping hue.
                let value = t.powf(2.2);
                let hue = t * 360.0;
                hsv_to_rgb(hue, 1.0, value)
            }
            Self::Topographical => gradient(
                t,
                &[
                    (0.0, Color::rgb(20, 60, 130)),
                    (0.25, Color::rgb(30, 140, 170)),
                    (0.45, Color::rgb(70, 165, 80)),
                    (0.65, Color::rgb(150, 160, 70)),
                    (0.82, Color::rgb(150, 105, 65)),
                    (1.0, Color::rgb(245, 245, 240)),
                ],
            ),
            Self::Blue => gradient(
                t,
                &[
                    (0.0, Color::rgb(10, 30, 100)),
                    (0.5, Color::rgb(40, 120, 210)),
                    (1.0, Color::rgb(225, 242, 255)),
                ],
            ),
            Self::Red => gradient(
                t,
                &[
                    (0.0, Color::rgb(110, 0, 10)),
                    (0.5, Color::rgb(220, 60, 40)),
                    (1.0, Color::rgb(255, 235, 200)),
                ],
            ),
            Self::Green => gradient(
                t,
                &[
                    (0.0, Color::rgb(0, 80, 30)),
                    (0.5, Color::rgb(50, 165, 80)),
                    (1.0, Color::rgb(230, 255, 215)),
                ],
            ),
            Self::None => Color::WHITE,
        }
    }
}

fn gradient(t: f64, stops: &[(f64, Color)]) -> Color {
    if stops.is_empty() {
        return Color::WHITE;
    }
    if t <= stops[0].0 {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if t <= t1 {
            let span = t1 - t0;
            let u = if span.abs() <= f64::EPSILON {
                0.0
            } else {
                ((t - t0) / span).clamp(0.0, 1.0)
            };
            let mix = |a: u8, b: u8| -> u8 {
                (f64::from(a) + (f64::from(b) - f64::from(a)) * u)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            return Color::rgb(mix(c0.r, c1.r), mix(c0.g, c1.g), mix(c0.b, c1.b));
        }
    }
    stops[stops.len() - 1].1
}

fn hsv_to_rgb(hue: f64, saturation: f64, value: f64) -> Color {
    let hue = hue.rem_euclid(360.0);
    let chroma = value * saturation;
    let h_prime = hue / 60.0;
    let x = chroma * (1.0 - ((h_prime % 2.0) - 1.0).abs());
    let (r, g, b) = if h_prime < 1.0 {
        (chroma, x, 0.0)
    } else if h_prime < 2.0 {
        (x, chroma, 0.0)
    } else if h_prime < 3.0 {
        (0.0, chroma, x)
    } else if h_prime < 4.0 {
        (0.0, x, chroma)
    } else if h_prime < 5.0 {
        (x, 0.0, chroma)
    } else {
        (chroma, 0.0, x)
    };
    let m = value - chroma;
    let ch = |c: f64| ((c + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::rgb(ch(r), ch(g), ch(b))
}

/// Automatic or explicit contour levels.
#[derive(Debug, Clone, PartialEq)]
pub enum ContourLevels {
    /// Evenly spaced levels between the minimum and maximum sampled value;
    /// `count + 1` levels form `count` bands.
    Auto {
        /// Number of filled bands (levels = count + 1).
        count: usize,
    },
    /// Explicit contour levels in display units.
    Explicit(Vec<f64>),
}

impl Default for ContourLevels {
    fn default() -> Self {
        Self::Auto { count: 10 }
    }
}

impl ContourLevels {
    /// Validate the level configuration.
    pub fn validate(&self) -> Result<(), PlotError> {
        match self {
            Self::Auto { count } => {
                if *count == 0 || *count >= MAX_CONTOUR_LEVELS {
                    return Err(PlotError::InvalidConfiguration(format!(
                        "automatic contour band count must be in 1..={}, got {count}",
                        MAX_CONTOUR_LEVELS - 1
                    )));
                }
                Ok(())
            }
            Self::Explicit(levels) => {
                if levels.len() < 2 || levels.len() > MAX_CONTOUR_LEVELS {
                    return Err(PlotError::InvalidConfiguration(format!(
                        "explicit contour levels must contain 2..={MAX_CONTOUR_LEVELS} values, got {}",
                        levels.len()
                    )));
                }
                if levels.iter().any(|level| !level.is_finite()) {
                    return Err(PlotError::InvalidConfiguration(
                        "explicit contour levels must be finite".to_string(),
                    ));
                }
                Ok(())
            }
        }
    }

    /// Resolve sorted, deduplicated, finite level values for the data range.
    pub fn resolve(&self, z_min: f64, z_max: f64) -> Vec<f64> {
        let (lo, hi) = if z_min.is_finite() && z_max.is_finite() && z_min <= z_max {
            if (z_max - z_min).abs() <= f64::EPSILON * z_min.abs().max(1.0) {
                let delta = if z_min == 0.0 {
                    0.5
                } else {
                    (z_min.abs() * 0.1).max(0.5)
                };
                (z_min - delta, z_max + delta)
            } else {
                (z_min, z_max)
            }
        } else {
            (0.0, 1.0)
        };
        match self {
            Self::Auto { count } => {
                let bands = (*count).clamp(1, MAX_CONTOUR_LEVELS - 1);
                let step = crate::ticks::nice_linear_step(hi - lo, bands);
                if step.is_finite() && step > 0.0 {
                    let nice_lo = (lo / step).floor() * step;
                    let nice_hi = (hi / step).ceil() * step;
                    let count_levels = ((nice_hi - nice_lo) / step).round() as usize + 1;
                    if (2..=MAX_CONTOUR_LEVELS).contains(&count_levels) {
                        let mut levels: Vec<f64> = (0..count_levels)
                            .map(|index| {
                                let value = nice_lo + step * index as f64;
                                if value.abs() <= step * 1.0e-9 {
                                    0.0
                                } else {
                                    value
                                }
                            })
                            .collect();
                        levels.sort_by(f64::total_cmp);
                        levels.dedup_by(|a, b| (*a - *b).abs() <= step * 1.0e-9);
                        if levels.len() >= 2 {
                            return levels;
                        }
                    }
                }
                (0..=bands)
                    .map(|index| lo + (hi - lo) * (index as f64) / (bands as f64))
                    .collect()
            }
            Self::Explicit(levels) => {
                let mut out: Vec<f64> = levels.iter().copied().filter(|l| l.is_finite()).collect();
                out.sort_by(f64::total_cmp);
                out.dedup_by(|a, b| (*a - *b).abs() <= f64::EPSILON * a.abs().max(1.0));
                out
            }
        }
    }
}

/// Options for a 2D contour plot.
#[derive(Debug, Clone, PartialEq)]
pub struct ContourSpec {
    /// Fill color bands between contour levels.
    pub filled: bool,
    /// Draw numeric labels on contour isolines.
    pub show_labels: bool,
    /// Draw the color bar legend beside the plot.
    pub show_colorbar: bool,
    /// Color palette for filled bands and the color bar.
    pub colormap: ColorMap,
    /// Isoline color.
    pub line_color: Color,
    /// Isoline dash style.
    pub line_style: LineStyle,
    /// Isoline thickness in document points.
    pub line_thickness: f64,
    /// Sampling grid resolution per axis for expression inputs.
    pub grid_resolution: usize,
    /// Automatic or explicit contour levels.
    pub levels: ContourLevels,
}

impl Default for ContourSpec {
    fn default() -> Self {
        Self {
            filled: true,
            show_labels: false,
            show_colorbar: true,
            colormap: ColorMap::Rainbow,
            line_color: Color::BLACK,
            line_style: LineStyle::Solid,
            line_thickness: 1.0,
            grid_resolution: DEFAULT_CONTOUR_GRID_RESOLUTION,
            levels: ContourLevels::default(),
        }
    }
}

impl ContourSpec {
    /// Validate contour options.
    pub fn validate(&self) -> Result<(), PlotError> {
        if !(MIN_CONTOUR_GRID_RESOLUTION..=MAX_CONTOUR_GRID_RESOLUTION)
            .contains(&self.grid_resolution)
        {
            return Err(PlotError::InvalidConfiguration(format!(
                "contour grid resolution must be in {MIN_CONTOUR_GRID_RESOLUTION}..={MAX_CONTOUR_GRID_RESOLUTION}, got {}",
                self.grid_resolution
            )));
        }
        if !self.line_thickness.is_finite() || self.line_thickness <= 0.0 {
            return Err(PlotError::InvalidConfiguration(format!(
                "contour line thickness must be finite and positive, got {}",
                self.line_thickness
            )));
        }
        self.levels.validate()
    }
}

/// One contour grid node in axis display coordinates with its `z` value.
///
/// A non-finite `z` marks a missing sample gap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContourNode {
    /// X coordinate in axis display units.
    pub x: f64,
    /// Y coordinate in axis display units.
    pub y: f64,
    /// Sampled `z` value; non-finite values are treated as missing.
    pub z: f64,
}

/// Regular-topology contour sampling grid.
///
/// Nodes are stored row-major with `ix` varying fastest along X (`nx` columns)
/// and `iy` along Y (`ny` rows). Coordinates may be arbitrary (for example a
/// `CreateMesh` parametric grid); marching squares interpolates positions
/// linearly along cell edges.
#[derive(Debug, Clone, PartialEq)]
pub struct ContourGrid {
    /// Number of nodes along X.
    pub nx: usize,
    /// Number of nodes along Y.
    pub ny: usize,
    /// Row-major nodes (`ny * nx` entries).
    pub nodes: Vec<ContourNode>,
}

impl ContourGrid {
    /// Fetch a valid node, or `None` when out of bounds or missing.
    pub fn node(&self, ix: usize, iy: usize) -> Option<ContourNode> {
        if ix >= self.nx || iy >= self.ny {
            return None;
        }
        let node = self.nodes[iy * self.nx + ix];
        (node.x.is_finite() && node.y.is_finite() && node.z.is_finite()).then_some(node)
    }

    /// Minimum and maximum finite `z` values, or `None` when no sample is valid.
    pub fn z_range(&self) -> Option<(f64, f64)> {
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        let mut any = false;
        for node in &self.nodes {
            if node.z.is_finite() && node.x.is_finite() && node.y.is_finite() {
                any = true;
                min = min.min(node.z);
                max = max.max(node.z);
            }
        }
        any.then_some((min, max))
    }
}

/// Connected isoline at a single contour level, in data coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct ContourIsoline {
    /// Contour level value.
    pub level: f64,
    /// Stitched open or closed polylines in grid data coordinates.
    pub paths: Vec<Vec<Point>>,
}

/// Filled band polygon clipped to one contour interval, in data coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct ContourBandPolygon {
    /// Band index into the sorted contour levels (`0..levels.len() - 1`).
    pub band: usize,
    /// Convex polygon vertices in grid data coordinates.
    pub points: PolygonPoints,
}

/// Fully evaluated contour data and generated geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedContour {
    /// Sampled grid, absent when no data expression has been entered yet.
    pub grid: Option<ContourGrid>,
    /// Minimum finite `z` value.
    pub z_min: f64,
    /// Maximum finite `z` value.
    pub z_max: f64,
    /// Resolved sorted contour levels.
    pub levels: Vec<f64>,
    /// Extracted isolines in data coordinates.
    pub isolines: Vec<ContourIsoline>,
    /// Effective contour options used for evaluation/layout.
    pub spec: ContourSpec,
}

impl EvaluatedContour {
    /// Filled band polygons in data coordinates.
    pub fn bands(&self) -> Vec<ContourBandPolygon> {
        self.grid
            .as_ref()
            .map_or_else(Vec::new, |grid| extract_filled_bands(grid, &self.levels))
    }
}

/// Dense index of a grid edge: horizontal edges first, then vertical ones,
/// each ordered by column and then row.
type Edge = usize;

/// Marks an unused adjacency slot.
const NO_SEGMENT: u32 = u32::MAX;

/// Position where the contour crosses `edge`.
fn edge_point(grid: &ContourGrid, edge: Edge, level: f64) -> Point {
    let edges = grid.nx * grid.ny;
    let (ix, iy) = ((edge % edges) / grid.ny, edge % grid.ny);
    let a = grid.nodes[iy * grid.nx + ix];
    let b = if edge < edges {
        grid.nodes[iy * grid.nx + ix + 1]
    } else {
        grid.nodes[(iy + 1) * grid.nx + ix]
    };
    let denom = b.z - a.z;
    let t = if denom.abs() <= f64::EPSILON * a.z.abs().max(b.z.abs()).max(1.0) {
        0.5
    } else {
        ((level - a.z) / denom).clamp(0.0, 1.0)
    };
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

/// Corner nodes of the cell at `(ix, iy)`, counter-clockwise from the lowest
/// indices, or `None` when a sample is missing.
fn cell_corners(grid: &ContourGrid, ix: usize, iy: usize) -> Option<[ContourNode; 4]> {
    Some([
        grid.node(ix, iy)?,
        grid.node(ix + 1, iy)?,
        grid.node(ix + 1, iy + 1)?,
        grid.node(ix, iy + 1)?,
    ])
}

/// Extract isolines from `grid` for every level using marching squares.
///
/// Degenerate missing cells are skipped; ambiguous saddle cases use the cell
/// center average. Segments are stitched into open paths and closed loops.
pub fn extract_isolines(grid: &ContourGrid, levels: &[f64]) -> Vec<ContourIsoline> {
    let mut segments: Vec<Vec<(Edge, Edge)>> = vec![Vec::new(); levels.len()];
    if grid.nx >= 2 && grid.ny >= 2 {
        let vertical = grid.nx * grid.ny;
        for iy in 0..grid.ny - 1 {
            for ix in 0..grid.nx - 1 {
                let Some(corners) = cell_corners(grid, ix, iy) else {
                    continue;
                };
                let z = corners.map(|corner| corner.z);
                let (low, high) = z_extent(&corners);
                let center = (z[0] + z[1] + z[2] + z[3]) * 0.25;
                let e0 = ix * grid.ny + iy;
                let e1 = vertical + (ix + 1) * grid.ny + iy;
                let e2 = ix * grid.ny + iy + 1;
                let e3 = vertical + ix * grid.ny + iy;
                for (level, segments) in levels.iter().zip(&mut segments) {
                    // Only levels in `(low, high]` separate the corners.
                    if !(low < *level && high >= *level) {
                        continue;
                    }
                    let mask = z
                        .iter()
                        .enumerate()
                        .fold(0u8, |mask, (bit, z)| mask | (u8::from(z >= level) << bit));
                    match (mask, center >= *level) {
                        (1 | 14, _) => segments.push((e3, e0)),
                        (2 | 13, _) => segments.push((e0, e1)),
                        (3 | 12, _) => segments.push((e3, e1)),
                        (4 | 11, _) => segments.push((e1, e2)),
                        (6 | 9, _) => segments.push((e0, e2)),
                        (7 | 8, _) => segments.push((e2, e3)),
                        (5, true) | (10, false) => segments.extend([(e0, e1), (e2, e3)]),
                        (5, false) | (10, true) => segments.extend([(e3, e0), (e1, e2)]),
                        _ => {}
                    }
                }
            }
        }
    }
    let mut adjacency = vec![[NO_SEGMENT; 2]; grid.nx * grid.ny * 2];
    levels
        .iter()
        .zip(&segments)
        .map(|(&level, segments)| ContourIsoline {
            level,
            paths: stitch_segments(grid, level, segments, &mut adjacency),
        })
        .collect()
}

/// Join segments sharing an edge into paths: open ones first, then loops.
///
/// An edge borders at most two cells and carries at most one segment in each,
/// so two `adjacency` slots per edge suffice. All slots are unused on entry
/// and on return.
fn stitch_segments(
    grid: &ContourGrid,
    level: f64,
    segments: &[(Edge, Edge)],
    adjacency: &mut [[u32; 2]],
) -> Vec<Vec<Point>> {
    let mut crossed: Vec<Edge> = Vec::with_capacity(segments.len() + 1);
    for (index, &(a, b)) in segments.iter().enumerate() {
        for edge in [a, b] {
            let slots = &mut adjacency[edge];
            if slots[0] == NO_SEGMENT {
                slots[0] = index as u32;
                crossed.push(edge);
            } else {
                slots[1] = index as u32;
            }
        }
    }
    crossed.sort_unstable();
    let mut visited = vec![false; segments.len()];
    let mut paths = Vec::new();
    let open_ends = crossed
        .iter()
        .filter(|&&edge| adjacency[edge][1] == NO_SEGMENT);
    for &start in open_ends.chain(&crossed) {
        for first in adjacency[start] {
            if first == NO_SEGMENT || visited[first as usize] {
                continue;
            }
            let mut path = vec![edge_point(grid, start, level)];
            let mut edge = start;
            let mut next = Some(first);
            while let Some(segment) = next {
                visited[segment as usize] = true;
                let (a, b) = segments[segment as usize];
                edge = if a == edge { b } else { a };
                path.push(edge_point(grid, edge, level));
                if edge == start {
                    // Closed loop completed.
                    break;
                }
                next = adjacency[edge]
                    .into_iter()
                    .find(|&segment| segment != NO_SEGMENT && !visited[segment as usize]);
            }
            paths.push(path);
        }
    }
    for edge in crossed {
        adjacency[edge] = [NO_SEGMENT; 2];
    }
    paths
}

/// Extract filled contour band polygons for every interval between levels.
///
/// Each grid cell is clipped to the band `z ∈ [level[b], level[b + 1]]` with
/// Sutherland-Hodgman clipping; the first and last bands also cover values
/// below/above the outermost levels so the entire plot area is filled.
pub fn extract_filled_bands(grid: &ContourGrid, levels: &[f64]) -> Vec<ContourBandPolygon> {
    let BandPolygons { corners, polygons } = BandPolygons::extract(grid, levels, Some);
    let ends = polygons.iter().map(|&(_, end)| end as usize);
    PolygonPoints::split(corners, ends)
        .zip(&polygons)
        .map(|(points, &(band, _))| ContourBandPolygon {
            band: band as usize,
            points,
        })
        .collect()
}

/// Filled band polygons sharing one corner buffer.
#[derive(Default)]
struct BandPolygons {
    corners: Vec<Point>,
    /// Band and end of each polygon in `corners`.
    polygons: Vec<(u32, u32)>,
}

impl BandPolygons {
    /// Cut every cell of `grid` into bands and place the corners with `map`.
    ///
    /// Polygons with a corner that `map` cannot place are left out.
    fn extract(grid: &ContourGrid, levels: &[f64], map: impl Fn(Point) -> Option<Point>) -> Self {
        if grid.nx < 2 || grid.ny < 2 || levels.len() < 2 {
            return Self::default();
        }
        let band_count = levels.len() - 1;
        let cells = (grid.nx - 1) * (grid.ny - 1);
        let mut out = Self {
            corners: Vec::with_capacity(cells * 6),
            polygons: Vec::with_capacity(cells * 3 / 2),
        };
        let (mut above, mut below) = (ClippedCell::default(), ClippedCell::default());
        for iy in 0..grid.ny - 1 {
            for ix in 0..grid.nx - 1 {
                let Some(corners) = cell_corners(grid, ix, iy) else {
                    continue;
                };
                let cell = corners.map(|corner| (Point::new(corner.x, corner.y), corner.z));
                let (low, high) = z_extent(&corners);
                for (band, limits) in levels.windows(2).enumerate() {
                    let (lo, hi) = (limits[0], limits[1]);
                    if high < lo || low > hi {
                        continue;
                    }
                    let mut polygon: &[(Point, f64)] = &cell;
                    if band > 0 && low < lo {
                        polygon = above.clip(polygon, lo, |z| z >= lo);
                    }
                    if band + 1 < band_count && high > hi {
                        polygon = below.clip(polygon, hi, |z| z <= hi);
                    }
                    if polygon.len() < 3 || polygon_area(polygon).abs() <= 1.0e-12 {
                        continue;
                    }
                    let start = out.corners.len();
                    out.corners
                        .extend(polygon.iter().map_while(|(point, _)| map(*point)));
                    if out.corners.len() - start < polygon.len() {
                        out.corners.truncate(start);
                        continue;
                    }
                    out.polygons.push((band as u32, out.corners.len() as u32));
                }
            }
        }
        out
    }
}

/// Scratch space for a grid cell cut by at most two levels. Its corners form a
/// cycle of `z` values, so a cut adds at most two corners.
#[derive(Default)]
struct ClippedCell {
    corners: [(Point, f64); 8],
}

impl ClippedCell {
    /// Keep the part of `polygon` that is `inside` the cut at `threshold`.
    fn clip(
        &mut self,
        polygon: &[(Point, f64)],
        threshold: f64,
        inside: impl Fn(f64) -> bool,
    ) -> &[(Point, f64)] {
        let mut len = 0;
        let mut push = |corner| {
            self.corners[len] = corner;
            len += 1;
        };
        let mut previous = polygon[polygon.len() - 1];
        let mut previous_inside = inside(previous.1);
        for &corner in polygon {
            let corner_inside = inside(corner.1);
            if corner_inside != previous_inside {
                let dz = corner.1 - previous.1;
                let t = if dz.abs() <= f64::EPSILON {
                    0.5
                } else {
                    ((threshold - previous.1) / dz).clamp(0.0, 1.0)
                };
                let point = Point::new(
                    previous.0.x + (corner.0.x - previous.0.x) * t,
                    previous.0.y + (corner.0.y - previous.0.y) * t,
                );
                push((point, threshold));
            }
            if corner_inside {
                push(corner);
            }
            previous = corner;
            previous_inside = corner_inside;
        }
        &self.corners[..len]
    }
}

/// Lowest and highest corner value.
fn z_extent(corners: &[ContourNode; 4]) -> (f64, f64) {
    let [a, b, c, d] = corners.map(|corner| corner.z);
    (a.min(b).min(c.min(d)), a.max(b).max(c.max(d)))
}

fn polygon_area(corners: &[(Point, f64)]) -> f64 {
    let mut sum = 0.0;
    for index in 0..corners.len() {
        let a = corners[index].0;
        let b = corners[(index + 1) % corners.len()].0;
        sum += a.x * b.y - b.x * a.y;
    }
    sum * 0.5
}

fn is_domain_error(err: &mathcrab_core::ValueError) -> bool {
    use mathcrab_core::ValueError;
    matches!(
        err,
        ValueError::DivisionByZero | ValueError::NonFiniteResult | ValueError::InvalidArgument(_)
    )
}

struct ContourBudget {
    used: usize,
    max: usize,
}

fn scalar_parts(value: &Value) -> Result<Option<(f64, Dimension)>, PlotError> {
    match value {
        Value::Number(Number::Real(x)) => {
            Ok(x.is_finite().then_some((*x, Dimension::DIMENSIONLESS)))
        }
        Value::Number(Number::Complex(_)) => Ok(None),
        Value::Quantity(quantity) => match quantity.value {
            Number::Real(x) if x.is_finite() => Ok(Some((x, quantity.dim))),
            _ => Ok(None),
        },
        Value::Error(error) => Err(PlotError::Evaluation {
            context: "contour expression".to_string(),
            message: error.to_string(),
        }),
        Value::Undefined => Ok(None),
        other => Err(PlotError::NonScalar {
            trace: 0,
            context: match other.kind() {
                mathcrab_core::ValueKind::Vector | mathcrab_core::ValueKind::Matrix => {
                    "contour data"
                }
                _ => "contour sample",
            },
        }),
    }
}

fn matrix_bound_axis(
    axis_name: &'static str,
    spec: &crate::model::AxisSpec,
    data_min: f64,
    data_max: f64,
    limits: &PlotLimits,
) -> Result<crate::eval::ResolvedAxis, PlotError> {
    let unit = match &spec.unit {
        Some(symbol) => Some(
            lookup_unit_info(symbol).ok_or_else(|| PlotError::UnknownUnit {
                unit: symbol.clone(),
            })?,
        ),
        None => None,
    };
    let dim = unit
        .as_ref()
        .map_or(Dimension::DIMENSIONLESS, |info| info.dim);
    let mut effective = spec.clone();
    effective.min = Some(data_min);
    effective.max = Some(data_max);
    let values = [data_min, data_max];
    let default = Some((data_min, data_max));
    crate::eval::resolve_axis(
        axis_name,
        &effective,
        dim,
        &values,
        limits,
        default,
        crate::eval::AutoLimits::Padded,
    )
}

/// Evaluate a contour plot against `env`.
///
/// Returns the evaluated contour payload and resolved X/Y axes. A plot whose
/// traces have no data expression evaluates to an empty contour (axes only).
pub fn evaluate_contour_plot(
    plot: &Plot,
    env: &Environment,
    limits: &PlotLimits,
) -> Result<
    (
        EvaluatedContour,
        crate::eval::ResolvedAxis,
        crate::eval::ResolvedAxis,
    ),
    PlotError,
> {
    let spec = plot.contour.clone().unwrap_or_default();
    spec.validate()?;
    let x_spec = plot
        .x_axes
        .first()
        .cloned()
        .unwrap_or_else(Default::default);
    let y_spec = plot
        .y_axes
        .first()
        .cloned()
        .unwrap_or_else(Default::default);

    let x_display = (x_spec.min.unwrap_or(-10.0), x_spec.max.unwrap_or(10.0));
    let y_display = (y_spec.min.unwrap_or(-10.0), y_spec.max.unwrap_or(10.0));
    if !x_display.0.is_finite() || !x_display.1.is_finite() || x_display.0 >= x_display.1 {
        return Err(PlotError::InvalidRange {
            axis: "x",
            min: x_display.0,
            max: x_display.1,
        });
    }
    if !y_display.0.is_finite() || !y_display.1.is_finite() || y_display.0 >= y_display.1 {
        return Err(PlotError::InvalidRange {
            axis: "y",
            min: y_display.0,
            max: y_display.1,
        });
    }

    let source = plot
        .traces
        .iter()
        .find_map(|trace| trace.data_expr.as_deref().map(str::trim))
        .filter(|source| !source.is_empty());

    let Some(source) = source else {
        let x_axis = matrix_bound_axis("x", &x_spec, x_display.0, x_display.1, limits)?;
        let y_axis = matrix_bound_axis("y", &y_spec, y_display.0, y_display.1, limits)?;
        return Ok((
            EvaluatedContour {
                grid: None,
                z_min: 0.0,
                z_max: 0.0,
                levels: Vec::new(),
                isolines: Vec::new(),
                spec,
            },
            x_axis,
            y_axis,
        ));
    };

    let expr = apply_named_function(parse_expression(source)?, env);
    let mut budget = ContourBudget {
        used: 0,
        max: limits.max_eval_calls,
    };

    let over_ranges = evaluate_over_ranges(&expr, env, &mut budget.used, budget.max)?;
    let (grid, x_data, y_data) = match env.eval(&expr) {
        _ if over_ranges.is_some() => contour_grid_from_ranges(over_ranges, &x_spec, &y_spec)?,
        Ok(value) => match value {
            Value::Matrix(matrix) => {
                let (grid, x_bounds, y_bounds) = contour_grid_from_matrix(&matrix, env.origin())?;
                (grid, x_bounds, y_bounds)
            }
            Value::Vector(items) if items.len() == 3 => {
                if let (Value::Matrix(xm), Value::Matrix(ym), Value::Matrix(zm)) =
                    (&items[0], &items[1], &items[2])
                {
                    let (grid, x_bounds, y_bounds) = contour_grid_from_mesh(xm, ym, zm, source)?;
                    (grid, x_bounds, y_bounds)
                } else {
                    return Err(PlotError::Evaluation {
                        context: format!("contour {source:?}"),
                        message: "a 3-element contour mesh must contain three matrices".to_string(),
                    });
                }
            }
            Value::Number(_) | Value::Quantity(_) => {
                let (grid, x_bounds, y_bounds) = contour_grid_from_function(
                    &expr,
                    env,
                    x_display,
                    y_display,
                    &x_spec,
                    &y_spec,
                    spec.grid_resolution,
                    &mut budget,
                )?;
                (grid, x_bounds, y_bounds)
            }
            Value::Function(_) => {
                return Err(PlotError::Evaluation {
                    context: format!("contour {source:?}"),
                    message: "enter an expression in x and y, for example f(x,y) or a matrix"
                        .to_string(),
                });
            }
            other => {
                return Err(PlotError::NonScalar {
                    trace: 0,
                    context: match other {
                        Value::Range(_) => "range",
                        _ => "contour data",
                    },
                });
            }
        },
        Err(mathcrab_core::ValueError::UndefinedVariable(_)) => {
            let (grid, x_bounds, y_bounds) = contour_grid_from_function(
                &expr,
                env,
                x_display,
                y_display,
                &x_spec,
                &y_spec,
                spec.grid_resolution,
                &mut budget,
            )?;
            (grid, x_bounds, y_bounds)
        }
        Err(err) if is_domain_error(&err) => {
            let (grid, x_bounds, y_bounds) = contour_grid_from_function(
                &expr,
                env,
                x_display,
                y_display,
                &x_spec,
                &y_spec,
                spec.grid_resolution,
                &mut budget,
            )?;
            (grid, x_bounds, y_bounds)
        }
        Err(err) => {
            return Err(PlotError::Evaluation {
                context: format!("contour {source:?}"),
                message: err.to_string(),
            });
        }
    };

    let x_axis = matrix_bound_axis("x", &x_spec, x_data.0, x_data.1, limits)?;
    let y_axis = matrix_bound_axis("y", &y_spec, y_data.0, y_data.1, limits)?;
    let Some((z_min, z_max)) = grid.z_range() else {
        return Err(PlotError::NoValidSamples { trace: 0 });
    };
    let levels = spec.levels.resolve(z_min, z_max);
    if levels.len() < 2 {
        return Err(PlotError::InvalidConfiguration(
            "contour levels collapsed to fewer than two distinct values".to_string(),
        ));
    }
    let isolines = extract_isolines(&grid, &levels);
    Ok((
        EvaluatedContour {
            grid: Some(grid),
            z_min,
            z_max,
            levels,
            isolines,
            spec,
        },
        x_axis,
        y_axis,
    ))
}

type ContourGridResult = Result<(ContourGrid, (f64, f64), (f64, f64)), PlotError>;

fn contour_grid_from_matrix(matrix: &mathcrab_core::Matrix, origin: i64) -> ContourGridResult {
    if matrix.rows < 2 || matrix.cols < 2 {
        return Err(PlotError::InvalidConfiguration(format!(
            "a contour matrix must be at least 2x2, got {}x{}",
            matrix.rows, matrix.cols
        )));
    }
    let nx = matrix.rows;
    let ny = matrix.cols;
    let mut nodes = vec![
        ContourNode {
            x: 0.0,
            y: 0.0,
            z: f64::NAN,
        };
        nx * ny
    ];
    let mut first_error = None;
    for row in 0..nx {
        for col in 0..ny {
            let value = &matrix.data[row * ny + col];
            let z = match scalar_parts(value) {
                Ok(Some((z, _))) => z,
                Ok(None) => f64::NAN,
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                    continue;
                }
            };
            let ix = row;
            let iy = col;
            nodes[iy * nx + ix] = ContourNode {
                x: origin as f64 + row as f64,
                y: origin as f64 + col as f64,
                z,
            };
        }
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    Ok((
        ContourGrid { nx, ny, nodes },
        (origin as f64, origin as f64 + (matrix.rows - 1) as f64),
        (origin as f64, origin as f64 + (matrix.cols - 1) as f64),
    ))
}

fn real_matrix_value(value: &Value, context: &str) -> Result<f64, PlotError> {
    match value {
        Value::Number(Number::Real(x)) if x.is_finite() => Ok(*x),
        Value::Quantity(quantity) => match quantity.value {
            Number::Real(x) if x.is_finite() => Ok(x),
            _ => Ok(f64::NAN),
        },
        Value::Number(Number::Complex(_)) => Ok(f64::NAN),
        Value::Error(error) => Err(PlotError::Evaluation {
            context: context.to_string(),
            message: error.to_string(),
        }),
        Value::Undefined => Ok(f64::NAN),
        other => Err(PlotError::NonScalar {
            trace: 0,
            context: match other.kind() {
                mathcrab_core::ValueKind::Vector | mathcrab_core::ValueKind::Matrix => {
                    "contour mesh"
                }
                _ => "contour mesh element",
            },
        }),
    }
}

fn contour_grid_from_mesh(
    xm: &mathcrab_core::Matrix,
    ym: &mathcrab_core::Matrix,
    zm: &mathcrab_core::Matrix,
    source: &str,
) -> ContourGridResult {
    if xm.rows != ym.rows || xm.cols != ym.cols || xm.rows != zm.rows || xm.cols != zm.cols {
        return Err(PlotError::InvalidConfiguration(format!(
            "contour mesh {source:?} has inconsistent matrix shapes"
        )));
    }
    if xm.rows < 2 || xm.cols < 2 {
        return Err(PlotError::InvalidConfiguration(format!(
            "contour mesh {source:?} must be at least 2x2"
        )));
    }
    let nx = xm.rows;
    let ny = xm.cols;
    let mut nodes = vec![
        ContourNode {
            x: 0.0,
            y: 0.0,
            z: f64::NAN,
        };
        nx * ny
    ];
    let mut x_min = f64::INFINITY;
    let mut x_max = f64::NEG_INFINITY;
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    for row in 0..nx {
        for col in 0..ny {
            let index = row * ny + col;
            let x = real_matrix_value(&xm.data[index], "contour mesh x")?;
            let y = real_matrix_value(&ym.data[index], "contour mesh y")?;
            let z = real_matrix_value(&zm.data[index], "contour mesh z")?;
            if x.is_finite() {
                x_min = x_min.min(x);
                x_max = x_max.max(x);
            }
            if y.is_finite() {
                y_min = y_min.min(y);
                y_max = y_max.max(y);
            }
            nodes[col * nx + row] = ContourNode { x, y, z };
        }
    }
    if !x_min.is_finite() || !y_min.is_finite() {
        return Err(PlotError::NoValidSamples { trace: 0 });
    }
    Ok((
        ContourGrid { nx, ny, nodes },
        (x_min, x_max),
        (y_min, y_max),
    ))
}

#[allow(clippy::too_many_arguments)]
fn contour_grid_from_function(
    expr: &Expr,
    env: &Environment,
    x_display: (f64, f64),
    y_display: (f64, f64),
    x_spec: &crate::model::AxisSpec,
    y_spec: &crate::model::AxisSpec,
    resolution: usize,
    budget: &mut ContourBudget,
) -> ContourGridResult {
    let x_unit = match &x_spec.unit {
        Some(symbol) => Some(
            lookup_unit_info(symbol).ok_or_else(|| PlotError::UnknownUnit {
                unit: symbol.clone(),
            })?,
        ),
        None => None,
    };
    let y_unit = match &y_spec.unit {
        Some(symbol) => Some(
            lookup_unit_info(symbol).ok_or_else(|| PlotError::UnknownUnit {
                unit: symbol.clone(),
            })?,
        ),
        None => None,
    };
    let x_dim = x_unit
        .as_ref()
        .map_or(Dimension::DIMENSIONLESS, |info| info.dim);
    let y_dim = y_unit
        .as_ref()
        .map_or(Dimension::DIMENSIONLESS, |info| info.dim);
    let bind = |local: &mut Environment, name: &str, value: f64, dim: Dimension| {
        let value = if dim.is_dimensionless() {
            Value::Number(Number::Real(value))
        } else {
            Value::quantity(Number::Real(value), dim, None).unwrap_or(Value::Undefined)
        };
        local.define(name, value);
    };
    let nx = resolution;
    let ny = resolution;
    let (env, [expr]) = specialize([expr], env, &["x", "y"]);
    let expr = &expr;
    let nodes = sample_grid(
        nx,
        ny,
        expr,
        &env,
        &mut budget.used,
        budget.max,
        |local, ix, iy| {
            let x = grid_coordinate(x_display, ix, nx);
            let y = grid_coordinate(y_display, iy, ny);
            if ix == 0 {
                let y_si = y_unit.as_ref().map_or(y, |info| info.scale.to_si(y));
                bind(local, "y", y_si, y_dim);
            }
            let x_si = x_unit.as_ref().map_or(x, |info| info.scale.to_si(x));
            bind(local, "x", x_si, x_dim);
            let z = match local.eval(expr) {
                Ok(value) => scalar_parts(&value)?.map_or(f64::NAN, |(z, _)| z),
                Err(err) if is_domain_error(&err) => f64::NAN,
                Err(err) => {
                    return Err(PlotError::Evaluation {
                        context: "contour sample".to_string(),
                        message: err.to_string(),
                    });
                }
            };
            Ok(ContourNode { x, y, z })
        },
    )?;
    Ok((ContourGrid { nx, ny, nodes }, x_display, y_display))
}

/// Grid of an expression over two range variables.
fn contour_grid_from_ranges(
    grid: Option<RangeGrid>,
    x_spec: &crate::model::AxisSpec,
    y_spec: &crate::model::AxisSpec,
) -> ContourGridResult {
    let Some(grid) = grid.filter(|grid| grid.is_surface && grid.xs.len() > 1 && grid.ys.len() > 1)
    else {
        return Err(PlotError::InvalidConfiguration(
            "a contour plot needs two range variables with at least two values each".to_string(),
        ));
    };
    let line = |values: &[Value], axis, name| {
        let display = |value| {
            crate::plot3d::scalar_parts(value)?.map_or(Ok(f64::NAN), |scalar| {
                crate::plot3d::coord_to_display(scalar, axis, name, 0)
            })
        };
        let line = values
            .iter()
            .map(display)
            .collect::<Result<Vec<f64>, PlotError>>()?;
        let low = line.iter().copied().fold(f64::INFINITY, f64::min);
        let high = line.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        Ok::<_, PlotError>((line, (low, high)))
    };
    let (xs, x_bounds) = line(&grid.xs, x_spec, "x")?;
    let (ys, y_bounds) = line(&grid.ys, y_spec, "y")?;
    let mut nodes = Vec::with_capacity(grid.values.len());
    for (index, value) in grid.values.iter().enumerate() {
        let z = match value {
            Some(value) => scalar_parts(value)?.map_or(f64::NAN, |(z, _)| z),
            None => f64::NAN,
        };
        nodes.push(ContourNode {
            x: xs[index % xs.len()],
            y: ys[index / xs.len()],
            z,
        });
    }
    let (nx, ny) = (xs.len(), ys.len());
    Ok((ContourGrid { nx, ny, nodes }, x_bounds, y_bounds))
}

/// Coordinate of grid line `index` out of `count` spread over `range`.
pub(crate) fn grid_coordinate(range: (f64, f64), index: usize, count: usize) -> f64 {
    let t = if count == 1 {
        0.0
    } else {
        index as f64 / (count - 1) as f64
    };
    range.0 + (range.1 - range.0) * t
}

/// Evaluate `sample(environment, column, row)` over a grid, row by row.
///
/// `sample` receives a scratch copy of `env` and visits every row from column
/// zero, so it needs to bind the row coordinate only there. It must evaluate
/// `expr` once per call; `used` counts those calls against `max`. Returns the
/// samples in row-major order, or the first error in that order.
pub(crate) fn sample_grid<T: Send>(
    columns: usize,
    rows: usize,
    expr: &Expr,
    env: &Environment,
    used: &mut usize,
    max: usize,
    sample: impl Fn(&mut Environment, usize, usize) -> Result<T, PlotError> + Sync,
) -> Result<Vec<T>, PlotError> {
    let mut points = Vec::with_capacity(columns * rows);
    let mut local = env.clone();
    let clock = Instant::now();
    for row in 0..rows {
        let affordable = max.saturating_sub(*used) >= columns * (rows - row);
        if row == 1
            && affordable
            && parallel::is_worthwhile(parallel::GRID_WORK, clock.elapsed(), row, rows - row)
            && !draws_random(&[expr], env)
        {
            let rest = parallel::map(rows - row, env, |local, offset| {
                (0..columns)
                    .map(|column| sample(local, column, row + offset))
                    .collect::<Result<Vec<T>, PlotError>>()
            });
            for samples in rest {
                points.extend(samples?);
            }
            *used += columns * (rows - row);
            return Ok(points);
        }
        for column in 0..columns {
            *used = used.saturating_add(1);
            if *used > max {
                return Err(PlotError::LimitExceeded {
                    what: "evaluation calls",
                    limit: max,
                    requested: *used,
                });
            }
            points.push(sample(&mut local, column, row)?);
        }
    }
    Ok(points)
}

fn band_color(band: usize, levels: &[f64], colormap: ColorMap) -> Color {
    let count = levels.len().saturating_sub(1);
    if count == 0 {
        return colormap.sample(0.5);
    }
    let lo = levels[0];
    let hi = levels[levels.len() - 1];
    let band_mid = if band < count {
        (levels[band] + levels[band + 1]) * 0.5
    } else {
        hi
    };
    let t = if (hi - lo).abs() <= f64::EPSILON {
        if count <= 1 {
            0.5
        } else {
            band as f64 / (count - 1) as f64
        }
    } else {
        (band_mid - lo) / (hi - lo)
    };
    colormap.sample(t)
}

/// Lay out an evaluated contour plot into deterministic drawing operations.
pub(crate) fn layout_contour(
    plot: &EvaluatedPlot,
    options: &PlotLayoutOptions,
) -> Result<PlotScene, PlotError> {
    let layout = compute_layout(plot, options)?;
    let area = layout.plot_area;
    let mut ops = Vec::new();
    draw_background(plot, options, &mut ops);
    draw_grid_xy(plot, &layout, &mut ops);
    let Some(contour) = &plot.contour else {
        draw_axes_xy(plot, &layout, options, &mut ops);
        draw_title(plot, &layout, options, &mut ops);
        return Ok(PlotScene {
            width: options.width,
            height: options.height,
            plot_area: area,
            ops,
        });
    };
    let x_axis = plot.x_axes.first();
    let y_axis = plot.y_axes.first();
    if let (Some(x_axis), Some(y_axis)) = (x_axis, y_axis) {
        let maps = AxisMap::new(x_axis, area.left(), area.right()).zip(AxisMap::new(
            y_axis,
            area.bottom(),
            area.top(),
        ));
        let map_point = |point: Point| -> Option<Point> {
            let (x_map, y_map) = maps.as_ref()?;
            Some(Point::new(x_map.map(point.x)?, y_map.map(point.y)?))
        };
        if contour.spec.filled && contour.spec.colormap != ColorMap::None {
            let fills: Vec<Color> = (0..contour.levels.len())
                .map(|band| band_color(band, &contour.levels, contour.spec.colormap))
                .collect();
            let BandPolygons { corners, polygons } = match &contour.grid {
                Some(grid) => BandPolygons::extract(grid, &contour.levels, map_point),
                None => BandPolygons::default(),
            };
            let ends = polygons.iter().map(|&(_, end)| end as usize);
            ops.extend(PolygonPoints::split(corners, ends).zip(&polygons).map(
                |(points, &(band, _))| PlotDrawOp::Polygon {
                    points,
                    fill: fills[band as usize],
                    stroke: None,
                },
            ));
        }
        let stroke = Stroke::new(
            contour.spec.line_color,
            contour.spec.line_thickness,
            contour.spec.line_style,
        );
        let mut labeled = Vec::new();
        for (isoline_index, isoline) in contour.isolines.iter().enumerate() {
            let mut longest: Option<(f64, Vec<Point>)> = None;
            for path in &isoline.paths {
                let screen: Vec<Point> = path.iter().filter_map(|&p| map_point(p)).collect();
                if screen.len() < 2 {
                    continue;
                }
                for clipped in clip_polyline(&screen, area) {
                    if clipped.len() < 2 {
                        continue;
                    }
                    if contour.spec.show_labels {
                        let length = polyline_length(&clipped);
                        if length >= 36.0 && longest.as_ref().is_none_or(|(best, _)| length > *best)
                        {
                            longest = Some((length, clipped.clone()));
                        }
                    }
                    ops.push(PlotDrawOp::Polyline {
                        points: clipped,
                        stroke,
                    });
                }
            }
            if let Some((_, path)) = longest
                && let Some(point) = radial_label_position(&path, area, isoline_index as f64)
            {
                labeled.push((isoline.level, point));
            }
        }
        if contour.spec.show_labels {
            let label_size = options.font_size * 0.85;
            let level_step = level_spacing(&contour.levels);
            for (level, point) in labeled {
                let text = crate::ticks::format_tick_with_step(level, level_step);
                let metrics = measure_text(&text, label_size);
                if area.contains(point) {
                    ops.push(PlotDrawOp::Rect {
                        rect: Rect::new(
                            point.x - metrics.width * 0.5 - 1.5,
                            point.y - metrics.height * 0.5 - 0.5,
                            metrics.width + 3.0,
                            metrics.height + 1.0,
                        ),
                        fill: Some(Color::rgba(255, 255, 255, 232)),
                        stroke: None,
                    });
                }
                ops.push(PlotDrawOp::Text {
                    position: Point::new(
                        point.x,
                        point.y + (metrics.ascent - metrics.descent) * 0.5,
                    ),
                    text,
                    color: contour.spec.line_color,
                    font_size: label_size,
                    anchor: TextAnchor::Middle,
                    rotation_deg: 0.0,
                });
            }
        }
    }
    draw_axes_xy(plot, &layout, options, &mut ops);
    if contour.spec.show_colorbar && layout.colorbar_reserved && !contour.levels.is_empty() {
        draw_contour_colorbar(contour, &layout, options, &mut ops);
    }
    draw_title(plot, &layout, options, &mut ops);
    Ok(PlotScene {
        width: options.width,
        height: options.height,
        plot_area: area,
        ops,
    })
}

fn polyline_length(points: &[Point]) -> f64 {
    points
        .windows(2)
        .map(|pair| (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y))
        .sum()
}

fn radial_label_position(points: &[Point], area: Rect, index: f64) -> Option<Point> {
    if points.len() < 2 {
        return None;
    }
    let center = Point::new(area.x + area.width * 0.5, area.y + area.height * 0.5);
    let angle = -0.55 - 0.73 * index;
    let dir_x = angle.cos();
    let dir_y = angle.sin();
    let mut best: Option<(f64, Point)> = None;
    for &point in points {
        let score = (point.x - center.x) * dir_x + (point.y - center.y) * dir_y;
        if best
            .as_ref()
            .is_none_or(|(best_score, _)| score > *best_score)
        {
            best = Some((score, point));
        }
    }
    best.map(|(_, point)| point)
}

fn level_spacing(levels: &[f64]) -> f64 {
    levels
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .filter(|step| step.is_finite() && *step > 0.0)
        .fold(f64::INFINITY, f64::min)
        .min(1.0)
}

fn draw_contour_colorbar(
    contour: &EvaluatedContour,
    layout: &LayoutInfo,
    options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    let levels = &contour.levels;
    if levels.len() < 2 {
        return;
    }
    let area = layout.plot_area;
    let bar_x = area.right() + 12.0;
    let bar_width = 14.0;
    let bar_height = (area.height * 0.86).max(20.0);
    let bar_top = area.top() + (area.height - bar_height) * 0.5;
    let lo = levels[0];
    let hi = levels[levels.len() - 1];
    let span = hi - lo;
    if !(span.is_finite() && span > 0.0) {
        return;
    }
    let map_level = |value: f64| -> f64 {
        let t = ((value - lo) / span).clamp(0.0, 1.0);
        bar_top + bar_height * (1.0 - t)
    };
    let level_step = level_spacing(levels);
    if contour.spec.colormap != ColorMap::None {
        for band in 0..levels.len() - 1 {
            let band_lo = levels[band];
            let band_hi = levels[band + 1];
            let y_hi = map_level(band_hi);
            let y_lo = map_level(band_lo);
            if y_lo - y_hi <= 0.0 {
                continue;
            }
            let fill = band_color(band, levels, contour.spec.colormap);
            ops.push(PlotDrawOp::Rect {
                rect: Rect::new(bar_x, y_hi, bar_width, y_lo - y_hi),
                fill: Some(fill),
                stroke: None,
            });
        }
    }
    let border = Stroke::new(Color::DARK_GRAY, 0.75, LineStyle::Solid);
    ops.push(PlotDrawOp::Rect {
        rect: Rect::new(bar_x, bar_top, bar_width, bar_height),
        fill: None,
        stroke: Some(border),
    });
    let font_size = (options.font_size * 0.85).max(5.0);
    let metrics: TextMetrics = measure_text("0", font_size);
    let max_labels = ((bar_height / (metrics.height * 2.1)).floor() as usize).max(2);
    let step = (levels.len().saturating_sub(1) / max_labels.max(1)).max(1);
    for (index, &level) in levels.iter().enumerate() {
        if index != 0 && index != levels.len() - 1 && index % step != 0 {
            continue;
        }
        let y = map_level(level);
        ops.push(PlotDrawOp::Line {
            from: Point::new(bar_x + bar_width, y),
            to: Point::new(bar_x + bar_width + 3.0, y),
            stroke: border,
        });
        ops.push(PlotDrawOp::Text {
            position: Point::new(bar_x + bar_width + 5.0, y + metrics.ascent * 0.35),
            text: crate::ticks::format_tick_with_step(level, level_step),
            color: Color::BLACK,
            font_size,
            anchor: TextAnchor::Start,
            rotation_deg: 0.0,
        });
    }
}

/// Draw a continuous color bar legend for a 3D surface colormap.
pub(crate) fn draw_continuous_colorbar(
    ops: &mut Vec<PlotDrawOp>,
    area: Rect,
    z_min: f64,
    z_max: f64,
    ticks: &[(&str, f64)],
    colormap: ColorMap,
    font_size: f64,
) {
    let lo = z_min;
    let hi = z_max;
    let span = hi - lo;
    if !(span.is_finite() && span > 0.0) {
        return;
    }
    let bar_x = area.right() + 12.0;
    let bar_width = 14.0;
    let bar_height = (area.height * 0.86).max(20.0);
    let bar_top = area.top() + (area.height - bar_height) * 0.5;
    let map_value = |value: f64| -> f64 {
        let t = ((value - lo) / span).clamp(0.0, 1.0);
        bar_top + bar_height * (1.0 - t)
    };
    let steps = 40usize;
    for index in 0..steps {
        let t0 = index as f64 / steps as f64;
        let t1 = (index + 1) as f64 / steps as f64;
        let y1 = bar_top + bar_height * (1.0 - t1);
        let y0 = bar_top + bar_height * (1.0 - t0);
        let fill = colormap.sample((t0 + t1) * 0.5);
        ops.push(PlotDrawOp::Rect {
            rect: Rect::new(bar_x, y1, bar_width, (y0 - y1).max(0.25)),
            fill: Some(fill),
            stroke: None,
        });
    }
    let border = Stroke::new(Color::DARK_GRAY, 0.75, LineStyle::Solid);
    ops.push(PlotDrawOp::Rect {
        rect: Rect::new(bar_x, bar_top, bar_width, bar_height),
        fill: None,
        stroke: Some(border),
    });
    let label_size = (font_size * 0.85).max(5.0);
    let metrics: TextMetrics = measure_text("0", label_size);
    for &(label, value) in ticks {
        let y = map_value(value);
        if !(bar_top - 1.0..=bar_top + bar_height + 1.0).contains(&y) {
            continue;
        }
        ops.push(PlotDrawOp::Line {
            from: Point::new(bar_x + bar_width, y),
            to: Point::new(bar_x + bar_width + 3.0, y),
            stroke: border,
        });
        ops.push(PlotDrawOp::Text {
            position: Point::new(bar_x + bar_width + 5.0, y + metrics.ascent * 0.35),
            text: label.to_string(),
            color: Color::BLACK,
            font_size: label_size,
            anchor: TextAnchor::Start,
            rotation_deg: 0.0,
        });
    }
}

// Re-export ResolvedAxis alias not needed by callers.
