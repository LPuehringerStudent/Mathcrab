//! Software-rendered 3D surface, mesh, curve, and scatter plots.
//!
//! The module provides a pure-Rust 3D pipeline with no GPU or GUI-toolkit
//! dependency:
//!
//! - Expression/data evaluation ([`evaluate_plot3d`]) supports `z = f(x, y)`
//!   surfaces, parametric surfaces, `CreateMesh`/`CreateSpace` results, matrix
//!   heightfields, `M × 3` scatter matrices, 3D curves, and vectors of
//!   three coordinate vectors.
//! - [`Camera3D`] implements orthographic and perspective projection with
//!   yaw/pitch orbit and zoom.
//! - `layout_plot3d` projects all geometry, depth-sorts quads and traces
//!   back-to-front with the painter's algorithm, applies colormap shading and
//!   lighting, and emits deterministic [`PlotDrawOp`] primitives that render
//!   identically on egui and in vector PDF export.

use std::cmp::Reverse;

use mathcrab_core::{
    ConditionalBranch, Dimension, Environment, Expr, IterationBounds, Number, ProgramStep, Value,
    lookup_unit_info,
};

use crate::contour::{ColorMap, draw_continuous_colorbar, grid_coordinate, sample_grid};
use crate::error::PlotError;
use crate::eval::{
    EvaluatedPlot, ResolvedAxis, apply_named_function, parse_expression, resolve_axis,
};
use crate::geometry::{
    Point, PolygonPoints, Rect, clip_polygon_into, clip_polyline, clip_segment, measure_text,
    points_close, rects_overlap,
};
use crate::layout::{
    PlotDrawOp, PlotLayoutOptions, PlotScene, Stroke, TextAnchor, inflate_rect, rect_inside,
    text_label_rect,
};
use crate::model::{AxisScale, AxisSpec, Color, Plot, PlotLimits};
use crate::ranges::{RangeGrid, evaluate_over_ranges};
use crate::specialize::specialize;

/// Default 3D grid resolution per parameter axis (Mathcad `m_gridNDefault`).
pub const DEFAULT_PLOT3D_GRID_RESOLUTION: usize = 41;
/// Minimum accepted 3D grid resolution.
pub const MIN_PLOT3D_GRID_RESOLUTION: usize = 2;
/// Maximum accepted 3D grid resolution.
pub const MAX_PLOT3D_GRID_RESOLUTION: usize = 128;
/// Default camera yaw angle in degrees.
pub const DEFAULT_YAW_DEG: f64 = -35.0;
/// Default camera pitch angle in degrees.
pub const DEFAULT_PITCH_DEG: f64 = 25.0;
/// Minimum camera pitch angle in degrees.
pub const MIN_PITCH_DEG: f64 = -89.0;
/// Maximum camera pitch angle in degrees.
pub const MAX_PITCH_DEG: f64 = 89.0;
/// Default camera zoom factor.
pub const DEFAULT_ZOOM: f64 = 1.0;
/// Minimum camera zoom factor.
pub const MIN_ZOOM: f64 = 0.25;
/// Maximum camera zoom factor.
pub const MAX_ZOOM: f64 = 5.0;

/// 3D camera projection model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Projection {
    /// Perspective projection (objects closer to the camera appear larger).
    #[default]
    Perspective,
    /// Parallel orthographic projection.
    Orthographic,
}

impl Projection {
    /// All projections in display order.
    pub const ALL: &'static [Self] = &[Self::Perspective, Self::Orthographic];

    /// Human-readable projection name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Perspective => "Perspective",
            Self::Orthographic => "Orthographic",
        }
    }

    /// Stable lowercase serialization key.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Perspective => "perspective",
            Self::Orthographic => "orthographic",
        }
    }

    /// Parse a serialization key.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "perspective" => Some(Self::Perspective),
            "orthographic" => Some(Self::Orthographic),
            _ => None,
        }
    }
}

/// Options for a 3D surface/mesh/scatter plot.
#[derive(Debug, Clone, PartialEq)]
pub struct Plot3DSpec {
    /// Draw mesh/wireframe edges over surfaces.
    pub wireframe: bool,
    /// Fill surface quads with shaded color.
    pub surface_fill: bool,
    /// Color surfaces by the colormap (when false the trace color is used).
    pub use_colormap: bool,
    /// Surface colormap palette.
    pub colormap: ColorMap,
    /// Perspective or orthographic projection.
    pub projection: Projection,
    /// Camera yaw angle in degrees around the vertical Z axis.
    pub yaw_deg: f64,
    /// Camera pitch elevation angle in degrees.
    pub pitch_deg: f64,
    /// Zoom factor (`1.0` is the default fit).
    pub zoom: f64,
    /// Draw the 3D bounding box, ticks, and axis labels.
    pub show_axes: bool,
    /// Draw the Z color bar legend beside the plot.
    pub show_colorbar: bool,
    /// Sampling resolution per parameter axis for expression inputs.
    pub grid_resolution: usize,
    /// Z axis specification (limits, label, optional display unit).
    pub z_axis: AxisSpec,
}

impl Default for Plot3DSpec {
    fn default() -> Self {
        Self {
            wireframe: true,
            surface_fill: true,
            use_colormap: true,
            colormap: ColorMap::Rainbow,
            projection: Projection::Perspective,
            yaw_deg: DEFAULT_YAW_DEG,
            pitch_deg: DEFAULT_PITCH_DEG,
            zoom: DEFAULT_ZOOM,
            show_axes: true,
            show_colorbar: true,
            grid_resolution: DEFAULT_PLOT3D_GRID_RESOLUTION,
            z_axis: AxisSpec::new().with_label("z"),
        }
    }
}

impl Plot3DSpec {
    /// Validate 3D plot options.
    pub fn validate(&self) -> Result<(), PlotError> {
        if !(MIN_PLOT3D_GRID_RESOLUTION..=MAX_PLOT3D_GRID_RESOLUTION)
            .contains(&self.grid_resolution)
        {
            return Err(PlotError::InvalidConfiguration(format!(
                "3D grid resolution must be in {MIN_PLOT3D_GRID_RESOLUTION}..={MAX_PLOT3D_GRID_RESOLUTION}, got {}",
                self.grid_resolution
            )));
        }
        if !self.yaw_deg.is_finite() {
            return Err(PlotError::InvalidConfiguration(
                "3D camera yaw must be finite".to_string(),
            ));
        }
        if !self.pitch_deg.is_finite() || !(MIN_PITCH_DEG..=MAX_PITCH_DEG).contains(&self.pitch_deg)
        {
            return Err(PlotError::InvalidConfiguration(format!(
                "3D camera pitch must be in {MIN_PITCH_DEG}..={MAX_PITCH_DEG}, got {}",
                self.pitch_deg
            )));
        }
        if !self.zoom.is_finite() || !(MIN_ZOOM..=MAX_ZOOM).contains(&self.zoom) {
            return Err(PlotError::InvalidConfiguration(format!(
                "3D camera zoom must be in {MIN_ZOOM}..={MAX_ZOOM}, got {}",
                self.zoom
            )));
        }
        if self.z_axis.scale != AxisScale::Linear {
            return Err(PlotError::InvalidConfiguration(
                "3D Z axis only supports linear scale".to_string(),
            ));
        }
        if let Some(unit) = &self.z_axis.unit
            && lookup_unit_info(unit).is_none()
        {
            return Err(PlotError::UnknownUnit { unit: unit.clone() });
        }
        Ok(())
    }

    /// Orbit the camera by a yaw/pitch delta in degrees, clamping pitch.
    pub fn orbit(&mut self, delta_yaw_deg: f64, delta_pitch_deg: f64) {
        if delta_yaw_deg.is_finite() {
            self.yaw_deg = (self.yaw_deg + delta_yaw_deg).rem_euclid(360.0);
        }
        if delta_pitch_deg.is_finite() {
            self.pitch_deg = (self.pitch_deg + delta_pitch_deg).clamp(MIN_PITCH_DEG, MAX_PITCH_DEG);
        }
    }

    /// Zoom the camera by `factor`, clamping to the supported range.
    pub fn zoom_by(&mut self, factor: f64) {
        if factor.is_finite() && factor > 0.0 {
            self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        }
    }

    /// Restore the default camera yaw, pitch, and zoom.
    pub fn reset_view(&mut self) {
        self.yaw_deg = DEFAULT_YAW_DEG;
        self.pitch_deg = DEFAULT_PITCH_DEG;
        self.zoom = DEFAULT_ZOOM;
    }
}

/// A 3D point in data (axis display) coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point3 {
    /// X coordinate.
    pub x: f64,
    /// Y coordinate.
    pub y: f64,
    /// Z coordinate.
    pub z: f64,
}

impl Point3 {
    /// Construct a 3D point.
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    /// True when all coordinates are finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

/// Axis-aligned 3D bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds3 {
    /// Minimum corner.
    pub min: Point3,
    /// Maximum corner.
    pub max: Point3,
}

impl Bounds3 {
    /// Construct bounds from minimum and maximum corners.
    pub fn new(min: Point3, max: Point3) -> Self {
        Self { min, max }
    }

    /// Bounds from resolved axis ranges.
    pub fn from_axes(x: &ResolvedAxis, y: &ResolvedAxis, z: &ResolvedAxis) -> Self {
        Self {
            min: Point3::new(x.min, y.min, z.min),
            max: Point3::new(x.max, y.max, z.max),
        }
    }

    /// Normalize a point into the cube `[-1, 1]^3` using these bounds.
    pub fn normalize(&self, point: Point3) -> Point3 {
        let norm = |value: f64, lo: f64, hi: f64| -> f64 {
            let span = hi - lo;
            if !value.is_finite() || !span.is_finite() || span.abs() <= f64::EPSILON {
                0.0
            } else {
                (2.0 * (value - lo) / span - 1.0).clamp(-1.0, 1.0)
            }
        };
        Point3::new(
            norm(point.x, self.min.x, self.max.x),
            norm(point.y, self.min.y, self.max.y),
            norm(point.z, self.min.z, self.max.z),
        )
    }

    /// True when all coordinate spans are positive and finite.
    pub fn is_valid(&self) -> bool {
        self.min.is_finite()
            && self.max.is_finite()
            && self.max.x > self.min.x
            && self.max.y > self.min.y
            && self.max.z > self.min.z
    }
}

/// Orbit/perspective camera for software 3D projection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera3D {
    /// Yaw angle in degrees around the world Z axis.
    pub yaw_deg: f64,
    /// Pitch elevation angle in degrees.
    pub pitch_deg: f64,
    /// Zoom factor.
    pub zoom: f64,
    /// Projection model.
    pub projection: Projection,
}

impl Default for Camera3D {
    fn default() -> Self {
        Self::from_spec(&Plot3DSpec::default())
    }
}

/// Camera basis vectors: screen right, screen up, view forward, and the
/// direction from the origin toward the camera.
type CameraBasis = (Point3, Point3, Point3, Point3);

impl Camera3D {
    /// Construct a camera from explicit parameters.
    pub fn new(yaw_deg: f64, pitch_deg: f64, zoom: f64, projection: Projection) -> Self {
        Self {
            yaw_deg,
            pitch_deg,
            zoom,
            projection,
        }
    }

    /// Construct a camera from a 3D plot spec.
    pub fn from_spec(spec: &Plot3DSpec) -> Self {
        Self::new(spec.yaw_deg, spec.pitch_deg, spec.zoom, spec.projection)
    }

    fn basis(self) -> CameraBasis {
        let yaw = self.yaw_deg.to_radians();
        let pitch = self.pitch_deg.to_radians();
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let cam_dir = Point3::new(cp * sy, -cp * cy, sp);
        let forward = Point3::new(-cam_dir.x, -cam_dir.y, -cam_dir.z);
        let right_raw = cross(forward, Point3::new(0.0, 0.0, 1.0));
        let right = normalize3(right_raw).unwrap_or(Point3::new(1.0, 0.0, 0.0));
        let up = cross(right, forward);
        (right, up, forward, cam_dir)
    }

    /// Project a normalized `[-1, 1]^3` point into `viewport` document points.
    ///
    /// `depth` grows away from the camera, so larger depth values are farther
    /// away and are drawn first by the painter's algorithm. `visible` is false
    /// for points behind the perspective near plane.
    pub fn project_normalized(self, point: Point3, viewport: Rect) -> ProjectedPoint {
        self.project_with(self.basis(), point, viewport)
    }

    /// [`Self::project_normalized`] with the precomputed [`Self::basis`].
    fn project_with(self, basis: CameraBasis, point: Point3, viewport: Rect) -> ProjectedPoint {
        let (right, up, forward, _) = basis;
        let view_x = dot(point, right);
        let view_y = dot(point, up);
        let view_z = dot(point, forward);
        let center = Point::new(
            viewport.x + viewport.width * 0.5,
            viewport.y + viewport.height * 0.5,
        );
        let min_dim = viewport.width.min(viewport.height);
        match self.projection {
            Projection::Orthographic => {
                let base_scale = min_dim * 0.33 * self.zoom;
                let screen = Point::new(
                    center.x + view_x * base_scale,
                    center.y - view_y * base_scale,
                );
                ProjectedPoint {
                    point: screen,
                    view_x,
                    view_y,
                    view_z,
                    depth: view_z,
                    visible: screen.x.is_finite() && screen.y.is_finite(),
                }
            }
            Projection::Perspective => {
                const CAMERA_DISTANCE: f64 = 5.0;
                let base_scale = min_dim * 0.245 * self.zoom;
                let depth = view_z + CAMERA_DISTANCE;
                if !depth.is_finite() || depth <= 0.15 {
                    return ProjectedPoint {
                        point: center,
                        view_x,
                        view_y,
                        view_z,
                        depth,
                        visible: false,
                    };
                }
                let scale = base_scale * CAMERA_DISTANCE / depth;
                let screen = Point::new(center.x + view_x * scale, center.y - view_y * scale);
                ProjectedPoint {
                    point: screen,
                    view_x,
                    view_y,
                    view_z,
                    depth,
                    visible: screen.x.is_finite() && screen.y.is_finite(),
                }
            }
        }
    }
}

/// Result of projecting one 3D point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectedPoint {
    /// Projected 2D point in document points.
    pub point: Point,
    /// Horizontal component in orthonormal camera space.
    pub view_x: f64,
    /// Vertical component in orthonormal camera space.
    pub view_y: f64,
    /// Forward component in orthonormal camera space.
    pub view_z: f64,
    /// Depth along the view direction (larger = farther from camera).
    pub depth: f64,
    /// False when the point is behind the near plane or non-finite.
    pub visible: bool,
}

/// Return indices ordered back-to-front for painter's-algorithm rendering.
///
/// Larger depths (farther from the camera) come first. Ties keep original
/// input order for deterministic output.
pub fn depth_order_back_to_front(depths: &[f64]) -> Vec<usize> {
    // Integers ordered like `f64::total_cmp`, compared without indirection.
    let key = |depth: f64| {
        let bits = if depth.is_finite() { depth } else { 0.0 }.to_bits() as i64;
        Reverse(bits ^ (((bits >> 63) as u64) >> 1) as i64)
    };
    let mut order: Vec<_> = depths
        .iter()
        .enumerate()
        .map(|(index, &depth)| (key(depth), index))
        .collect();
    order.sort_unstable();
    order.into_iter().map(|(_, index)| index).collect()
}

fn dot(a: Point3, b: Point3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn cross(a: Point3, b: Point3) -> Point3 {
    Point3::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

fn normalize3(v: Point3) -> Option<Point3> {
    let length = dot(v, v).sqrt();
    if length.is_finite() && length > f64::EPSILON {
        Some(Point3::new(v.x / length, v.y / length, v.z / length))
    } else {
        None
    }
}

/// Kind of 3D geometry carried by one trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trace3DKind {
    /// Parametric grid surface.
    Surface,
    /// Polyline curve.
    Curve,
    /// Point cloud / scatter trace.
    Scatter,
}

/// Geometry of one evaluated 3D trace.
#[derive(Debug, Clone, PartialEq)]
pub enum Trace3DGeometry {
    /// Grid surface with `nx * ny` points indexed `iy * nx + ix`.
    Surface {
        /// Number of grid nodes along X (or parameter `u`).
        nx: usize,
        /// Number of grid nodes along Y (or parameter `v`).
        ny: usize,
        /// Row-major grid points in axis display coordinates.
        points: Vec<Point3>,
    },
    /// Connected 3D curve segments (gaps split segments).
    Curve {
        /// Polyline segments in axis display coordinates.
        segments: Vec<Vec<Point3>>,
    },
    /// 3D scatter points.
    Scatter {
        /// Points in axis display coordinates.
        points: Vec<Point3>,
    },
}

impl Trace3DGeometry {
    /// Kind discriminant.
    pub fn kind(&self) -> Trace3DKind {
        match self {
            Self::Surface { .. } => Trace3DKind::Surface,
            Self::Curve { .. } => Trace3DKind::Curve,
            Self::Scatter { .. } => Trace3DKind::Scatter,
        }
    }

    /// Number of finite geometric points in this trace.
    pub fn point_count(&self) -> usize {
        match self {
            Self::Surface { points, .. } => points.iter().filter(|p| p.is_finite()).count(),
            Self::Curve { segments } => segments
                .iter()
                .flat_map(|segment| segment.iter())
                .filter(|p| p.is_finite())
                .count(),
            Self::Scatter { points } => points.iter().filter(|p| p.is_finite()).count(),
        }
    }

    /// Extend `min`/`max` with all finite points in this trace.
    fn accumulate_bounds(&self, min: &mut Point3, max: &mut Point3) {
        let mut extend = |p: Point3| {
            if !p.is_finite() {
                return;
            }
            min.x = min.x.min(p.x);
            min.y = min.y.min(p.y);
            min.z = min.z.min(p.z);
            max.x = max.x.max(p.x);
            max.y = max.y.max(p.y);
            max.z = max.z.max(p.z);
        };
        match self {
            Self::Surface { points, .. } | Self::Scatter { points } => {
                for &point in points {
                    extend(point);
                }
            }
            Self::Curve { segments } => {
                for segment in segments {
                    for &point in segment {
                        extend(point);
                    }
                }
            }
        }
    }
}

/// One evaluated 3D trace.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedTrace3D {
    /// Optional trace name.
    pub name: Option<String>,
    /// Trace color (used for curves, scatter points, and non-colormap fills).
    pub color: Color,
    /// Curve/point stroke size in document points.
    pub thickness: f64,
    /// Evaluated geometry.
    pub geometry: Trace3DGeometry,
}

/// Fully evaluated 3D plot.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedPlot3D {
    /// Evaluated traces in input order.
    pub traces: Vec<EvaluatedTrace3D>,
    /// Resolved X axis.
    pub x_axis: ResolvedAxis,
    /// Resolved Y axis.
    pub y_axis: ResolvedAxis,
    /// Resolved Z axis.
    pub z_axis: ResolvedAxis,
    /// Resolved 3D bounds matching the axes.
    pub bounds: Bounds3,
    /// Effective 3D options.
    pub spec: Plot3DSpec,
}

/// Evaluate a 3D plot against `env`.
pub fn evaluate_plot3d(
    plot: &Plot,
    env: &Environment,
    limits: &PlotLimits,
) -> Result<EvaluatedPlot3D, PlotError> {
    let spec = plot.plot3d.clone().unwrap_or_default();
    spec.validate()?;
    let x_spec = plot.x_axes.first().cloned().unwrap_or_default();
    let y_spec = plot.y_axes.first().cloned().unwrap_or_default();
    let z_spec = spec.z_axis.clone();
    validate_linear_axis("x", &x_spec)?;
    validate_linear_axis("y", &y_spec)?;
    validate_linear_axis("z", &z_spec)?;

    let default_x = (x_spec.min.unwrap_or(-10.0), x_spec.max.unwrap_or(10.0));
    let default_y = (y_spec.min.unwrap_or(-10.0), y_spec.max.unwrap_or(10.0));
    if !default_x.0.is_finite() || !default_x.1.is_finite() || default_x.0 >= default_x.1 {
        return Err(PlotError::InvalidRange {
            axis: "x",
            min: default_x.0,
            max: default_x.1,
        });
    }
    if !default_y.0.is_finite() || !default_y.1.is_finite() || default_y.0 >= default_y.1 {
        return Err(PlotError::InvalidRange {
            axis: "y",
            min: default_y.0,
            max: default_y.1,
        });
    }
    if plot.traces.len() > limits.max_traces {
        return Err(PlotError::LimitExceeded {
            what: "traces",
            limit: limits.max_traces,
            requested: plot.traces.len(),
        });
    }

    let mut budget = Eval3DBudget {
        used: 0,
        max: limits.max_eval_calls,
    };
    let mut traces = Vec::new();
    for (index, trace) in plot.traces.iter().enumerate() {
        let source = trace
            .data_expr
            .as_deref()
            .map(str::trim)
            .filter(|source| !source.is_empty());
        let Some(source) = source else {
            continue;
        };
        if !trace.thickness.is_finite() || trace.thickness <= 0.0 {
            return Err(PlotError::InvalidConfiguration(format!(
                "3D trace {index} thickness must be finite and positive"
            )));
        }
        let geometry = evaluate_trace3d(
            trace,
            source,
            env,
            &x_spec,
            &y_spec,
            &z_spec,
            default_x,
            default_y,
            spec.grid_resolution,
            index,
            &mut budget,
        )?;
        if geometry.point_count() == 0 {
            return Err(PlotError::NoValidSamples { trace: index });
        }
        traces.push(EvaluatedTrace3D {
            name: trace.name.clone(),
            color: trace.color,
            thickness: trace.thickness,
            geometry,
        });
    }

    let mut x_axis;
    let mut y_axis;
    let mut z_axis;
    if traces.is_empty() {
        let x_vals = [default_x.0, default_x.1];
        let y_vals = [default_y.0, default_y.1];
        let z_vals = [-10.0, 10.0];
        x_axis = resolve_axis(
            "x",
            &x_spec,
            axis_dim(&x_spec)?,
            &x_vals,
            limits,
            None,
            crate::eval::AutoLimits::Padded,
        )?;
        y_axis = resolve_axis(
            "y",
            &y_spec,
            axis_dim(&y_spec)?,
            &y_vals,
            limits,
            None,
            crate::eval::AutoLimits::Padded,
        )?;
        z_axis = resolve_axis(
            "z",
            &z_spec,
            axis_dim(&z_spec)?,
            &z_vals,
            limits,
            None,
            crate::eval::AutoLimits::Padded,
        )?;
    } else {
        let mut data_min = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut data_max = Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for trace in &traces {
            trace
                .geometry
                .accumulate_bounds(&mut data_min, &mut data_max);
        }
        let x_vals = [data_min.x, data_max.x];
        let y_vals = [data_min.y, data_max.y];
        let z_vals = [data_min.z, data_max.z];
        x_axis = resolve_axis(
            "x",
            &x_spec,
            axis_dim(&x_spec)?,
            &x_vals,
            limits,
            None,
            crate::eval::AutoLimits::Padded,
        )?;
        y_axis = resolve_axis(
            "y",
            &y_spec,
            axis_dim(&y_spec)?,
            &y_vals,
            limits,
            None,
            crate::eval::AutoLimits::Padded,
        )?;
        z_axis = resolve_axis(
            "z",
            &z_spec,
            axis_dim(&z_spec)?,
            &z_vals,
            limits,
            None,
            crate::eval::AutoLimits::Padded,
        )?;
        // Match the 3D reference's 5 default major tick marks.
        tune_3d_ticks(&mut x_axis, 5, limits.max_ticks_per_axis);
        tune_3d_ticks(&mut y_axis, 5, limits.max_ticks_per_axis);
        tune_3d_ticks(&mut z_axis, 5, limits.max_ticks_per_axis);
    }
    if traces.is_empty() {
        tune_3d_ticks(&mut x_axis, 5, limits.max_ticks_per_axis);
        tune_3d_ticks(&mut y_axis, 5, limits.max_ticks_per_axis);
        tune_3d_ticks(&mut z_axis, 5, limits.max_ticks_per_axis);
    }
    let bounds = Bounds3::from_axes(&x_axis, &y_axis, &z_axis);
    Ok(EvaluatedPlot3D {
        traces,
        x_axis,
        y_axis,
        z_axis,
        bounds,
        spec,
    })
}

fn validate_linear_axis(name: &'static str, axis: &AxisSpec) -> Result<(), PlotError> {
    if axis.scale != AxisScale::Linear {
        return Err(PlotError::InvalidConfiguration(format!(
            "3D {name} axis only supports linear scale"
        )));
    }
    if let Some(unit) = &axis.unit
        && lookup_unit_info(unit).is_none()
    {
        return Err(PlotError::UnknownUnit { unit: unit.clone() });
    }
    Ok(())
}

fn axis_dim(axis: &AxisSpec) -> Result<Dimension, PlotError> {
    match &axis.unit {
        Some(symbol) => lookup_unit_info(symbol)
            .map(|info| info.dim)
            .ok_or_else(|| PlotError::UnknownUnit {
                unit: symbol.clone(),
            }),
        None => Ok(Dimension::DIMENSIONLESS),
    }
}

fn tune_3d_ticks(axis: &mut ResolvedAxis, target: usize, max_ticks: usize) {
    if axis.spec.tick_step.is_some() {
        return;
    }
    let min = axis.min;
    let max = axis.max;
    if !min.is_finite() || !max.is_finite() || min >= max {
        return;
    }
    let step = crate::ticks::nice_linear_step(max - min, target);
    if let Ok(values) = crate::ticks::linear_ticks_with_step(min, max, step, max_ticks)
        && values.len() >= 2
    {
        axis.ticks = values
            .into_iter()
            .map(|value| crate::eval::AxisTick {
                value,
                label: crate::ticks::format_tick_as(
                    value,
                    Some(step),
                    axis.spec.tick_format,
                    axis.spec.tick_decimals,
                ),
            })
            .collect();
    }
}

struct Eval3DBudget {
    used: usize,
    max: usize,
}

impl Eval3DBudget {
    fn tick(&mut self) -> Result<(), PlotError> {
        self.used = self.used.saturating_add(1);
        if self.used > self.max {
            return Err(PlotError::LimitExceeded {
                what: "evaluation calls",
                limit: self.max,
                requested: self.used,
            });
        }
        Ok(())
    }
}

pub(crate) fn is_domain_error(err: &mathcrab_core::ValueError) -> bool {
    use mathcrab_core::ValueError;
    matches!(
        err,
        ValueError::DivisionByZero | ValueError::NonFiniteResult | ValueError::InvalidArgument(_)
    )
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Scalar3 {
    value: f64,
    dim: Dimension,
}

pub(crate) fn scalar_parts(value: &Value) -> Result<Option<Scalar3>, PlotError> {
    match value {
        Value::Number(Number::Real(x)) => Ok(x.is_finite().then_some(Scalar3 {
            value: *x,
            dim: Dimension::DIMENSIONLESS,
        })),
        Value::Number(Number::Complex(_)) => Ok(None),
        Value::Quantity(quantity) => match quantity.value {
            Number::Real(x) if x.is_finite() => Ok(Some(Scalar3 {
                value: x,
                dim: quantity.dim,
            })),
            _ => Ok(None),
        },
        Value::Error(error) => Err(PlotError::Evaluation {
            context: "3D trace".to_string(),
            message: error.to_string(),
        }),
        _ => Ok(None),
    }
}

pub(crate) fn coord_to_display(
    scalar: Scalar3,
    axis: &AxisSpec,
    axis_name: &'static str,
    trace: usize,
) -> Result<f64, PlotError> {
    match axis.unit.as_deref().and_then(lookup_unit_info) {
        Some(info) => {
            if scalar.dim == info.dim {
                Ok(info.scale.from_si(scalar.value))
            } else if scalar.dim.is_dimensionless() {
                Ok(scalar.value)
            } else {
                Err(PlotError::DimensionMismatch {
                    trace,
                    axis: axis_name,
                    axis_index: 0,
                    expected: info.dim,
                    found: scalar.dim,
                })
            }
        }
        None => Ok(scalar.value),
    }
}

fn bind_scalar(env: &mut Environment, name: &str, value: f64, dim: Dimension) {
    let bound = if dim.is_dimensionless() {
        Value::Number(Number::Real(value))
    } else {
        Value::quantity(Number::Real(value), dim, None).unwrap_or(Value::Undefined)
    };
    env.define(name.to_string(), bound);
}

#[allow(clippy::too_many_arguments)]
fn evaluate_trace3d(
    trace: &crate::model::TraceSpec,
    source: &str,
    env: &Environment,
    x_spec: &AxisSpec,
    y_spec: &AxisSpec,
    z_spec: &AxisSpec,
    x_range: (f64, f64),
    y_range: (f64, f64),
    resolution: usize,
    trace_index: usize,
    budget: &mut Eval3DBudget,
) -> Result<Trace3DGeometry, PlotError> {
    let expr = apply_named_function(parse_expression(source)?, env);
    if let Some(grid) = evaluate_over_ranges(&expr, env, &mut budget.used, budget.max)? {
        return range_geometry(&grid, [x_spec, y_spec, z_spec], trace_index);
    }
    let x_unit = x_spec.unit.as_deref().and_then(lookup_unit_info);
    let y_unit = y_spec.unit.as_deref().and_then(lookup_unit_info);
    let x_dim = x_unit
        .as_ref()
        .map_or(Dimension::DIMENSIONLESS, |info| info.dim);
    let y_dim = y_unit
        .as_ref()
        .map_or(Dimension::DIMENSIONLESS, |info| info.dim);
    let x_probe = match &x_unit {
        Some(info) => info.scale.to_si(x_range.0 + (x_range.1 - x_range.0) * 0.37),
        None => x_range.0 + (x_range.1 - x_range.0) * 0.37,
    };
    let y_probe = match &y_unit {
        Some(info) => info.scale.to_si(y_range.0 + (y_range.1 - y_range.0) * 0.43),
        None => y_range.0 + (y_range.1 - y_range.0) * 0.43,
    };

    let mut probe_env = env.clone();
    bind_scalar(&mut probe_env, "x", x_probe, x_dim);
    bind_scalar(&mut probe_env, "y", y_probe, y_dim);
    budget.tick()?;
    match probe_env.eval(&expr) {
        Ok(value) => classify_probe_value(
            value,
            &expr,
            env,
            trace,
            x_spec,
            y_spec,
            z_spec,
            x_range,
            y_range,
            resolution,
            trace_index,
            budget,
            "x",
            "y",
            x_dim,
            y_dim,
            env.origin(),
        ),
        Err(mathcrab_core::ValueError::UndefinedVariable(first)) => {
            // Try one parameter (3D curve), then two parameters (parametric surface).
            let probe_t = (x_range.0 + (x_range.1 - x_range.0) * 0.37).max(x_range.0);
            let mut one_env = env.clone();
            one_env.define(first.clone(), Value::Number(Number::Real(probe_t)));
            budget.tick()?;
            match one_env.eval(&expr) {
                Ok(value) => {
                    if vector3_scalars(&value).is_some() {
                        return evaluate_curve3d(
                            &expr,
                            env,
                            &first,
                            trace,
                            x_spec,
                            y_spec,
                            z_spec,
                            x_range,
                            resolution,
                            trace_index,
                            budget,
                        );
                    }
                    Err(PlotError::Evaluation {
                        context: format!("3D trace {source:?}"),
                        message: "a 3D parametric curve expression must return a 3-element vector"
                            .to_string(),
                    })
                }
                Err(mathcrab_core::ValueError::UndefinedVariable(second)) if second != first => {
                    let mut two_env = env.clone();
                    two_env.define(first.clone(), Value::Number(Number::Real(probe_t)));
                    let probe_s = y_range.0 + (y_range.1 - y_range.0) * 0.61;
                    two_env.define(second.clone(), Value::Number(Number::Real(probe_s)));
                    budget.tick()?;
                    match two_env.eval(&expr) {
                        Ok(value) => {
                            if vector3_scalars(&value).is_some() {
                                return evaluate_parametric_surface3d(
                                    &expr,
                                    env,
                                    &first,
                                    &second,
                                    trace,
                                    x_spec,
                                    y_spec,
                                    z_spec,
                                    x_range,
                                    y_range,
                                    resolution,
                                    trace_index,
                                    budget,
                                );
                            }
                            if scalar_parts(&value)?.is_some() {
                                return evaluate_surface_xy3d(
                                    &expr,
                                    env,
                                    &first,
                                    &second,
                                    trace,
                                    x_spec,
                                    y_spec,
                                    z_spec,
                                    x_range,
                                    y_range,
                                    resolution,
                                    trace_index,
                                    budget,
                                    x_dim,
                                    y_dim,
                                );
                            }
                            Err(PlotError::Evaluation {
                                context: format!("3D trace {source:?}"),
                                message:
                                    "a 3D parametric expression must return a scalar or 3-element vector"
                                        .to_string(),
                            })
                        }
                        Err(mathcrab_core::ValueError::UndefinedVariable(third)) => {
                            let _ = third;
                            Err(PlotError::Evaluation {
                                context: format!("3D trace {source:?}"),
                                message: "a 3D expression may use at most two free parameters"
                                    .to_string(),
                            })
                        }
                        Err(err) => Err(PlotError::Evaluation {
                            context: format!("3D trace {source:?}"),
                            message: err.to_string(),
                        }),
                    }
                }
                Err(err) => Err(PlotError::Evaluation {
                    context: format!("3D trace {source:?}"),
                    message: err.to_string(),
                }),
            }
        }
        Err(err) if is_domain_error(&err) => {
            // Likely a singular surface; evaluate over the grid and let gaps form.
            evaluate_surface_xy3d(
                &expr,
                env,
                "x",
                "y",
                trace,
                x_spec,
                y_spec,
                z_spec,
                x_range,
                y_range,
                resolution,
                trace_index,
                budget,
                x_dim,
                y_dim,
            )
        }
        Err(err) => Err(PlotError::Evaluation {
            context: format!("3D trace {source:?}"),
            message: err.to_string(),
        }),
    }
}

/// Surface or curve of an expression over its range variables.
fn range_geometry(
    grid: &RangeGrid,
    axes: [&AxisSpec; 3],
    trace_index: usize,
) -> Result<Trace3DGeometry, PlotError> {
    const NAMES: [&str; 3] = ["x", "y", "z"];
    let gap = Point3::new(f64::NAN, f64::NAN, f64::NAN);
    let display = |index: usize, scalar: Scalar3| {
        coord_to_display(scalar, axes[index], NAMES[index], trace_index)
    };
    let coordinate = |index: usize, value: &Value| -> Result<f64, PlotError> {
        scalar_parts(value)?.map_or(Ok(f64::NAN), |scalar| display(index, scalar))
    };
    let mut points = Vec::with_capacity(grid.values.len());
    let mut is_height = false;
    for (index, value) in grid.values.iter().enumerate() {
        let Some(value) = value else {
            points.push(gap);
            continue;
        };
        if let Some([x, y, z]) = vector3_scalars(value) {
            points.push(Point3::new(display(0, x)?, display(1, y)?, display(2, z)?));
            continue;
        }
        if !matches!(value, Value::Number(_) | Value::Quantity(_)) {
            return Err(PlotError::NonScalar {
                trace: trace_index,
                context: "3D trace",
            });
        }
        is_height = true;
        if grid.is_surface {
            points.push(Point3::new(
                coordinate(0, &grid.xs[index % grid.xs.len()])?,
                coordinate(1, &grid.ys[index / grid.xs.len()])?,
                coordinate(2, value)?,
            ));
        }
    }
    if grid.is_surface {
        let (nx, ny) = (grid.xs.len(), grid.ys.len());
        if nx < 2 || ny < 2 {
            return Err(PlotError::InvalidConfiguration(
                "a surface needs ranges with at least two values".to_string(),
            ));
        }
        return Ok(Trace3DGeometry::Surface { nx, ny, points });
    }
    if is_height {
        return Err(PlotError::InvalidConfiguration(
            "a surface needs two range variables; a curve over one range needs a vector \
             with x, y and z"
                .to_string(),
        ));
    }
    let segments = points
        .split(|point| !point.is_finite())
        .filter(|segment| !segment.is_empty())
        .map(<[Point3]>::to_vec)
        .collect();
    Ok(Trace3DGeometry::Curve { segments })
}

fn expr_mentions_ident(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Number(_) | Expr::Bool(_) | Expr::String(_) | Expr::AffineQuantity { .. } => false,
        Expr::Ident(ident) => ident == name,
        Expr::Neg(inner) | Expr::Not(inner) => expr_mentions_ident(inner, name),
        Expr::Call { args, .. } => args.iter().any(|arg| expr_mentions_ident(arg, name)),
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => {
            expr_mentions_ident(lhs, name) || expr_mentions_ident(rhs, name)
        }
        Expr::Vector(items) => items.iter().any(|item| expr_mentions_ident(item, name)),
        Expr::Matrix { data, .. } => data.iter().any(|item| expr_mentions_ident(item, name)),
        Expr::Range { start, next, end } => {
            expr_mentions_ident(start, name)
                || next
                    .as_deref()
                    .is_some_and(|next| expr_mentions_ident(next, name))
                || expr_mentions_ident(end, name)
        }
        Expr::Index { target, indices } => {
            expr_mentions_ident(target, name)
                || indices.iter().any(|index| expr_mentions_ident(index, name))
        }
        Expr::Derivative { var, order, body } | Expr::PartialDerivative { var, order, body } => {
            var == name
                || order
                    .as_deref()
                    .is_some_and(|order| expr_mentions_ident(order, name))
                || expr_mentions_ident(body, name)
        }
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            ..
        } => {
            var == name
                || expr_mentions_ident(lower, name)
                || expr_mentions_ident(upper, name)
                || expr_mentions_ident(body, name)
        }
        Expr::Summation { var, bounds, body } | Expr::Product { var, bounds, body } => {
            var == name || iteration_mentions_ident(bounds, name) || expr_mentions_ident(body, name)
        }
        Expr::Gradient { vars, body } => {
            vars.iter().any(|var| var == name) || expr_mentions_ident(body, name)
        }
        Expr::Limit {
            var, target, body, ..
        } => var == name || expr_mentions_ident(target, name) || expr_mentions_ident(body, name),
        Expr::Program(steps) => steps
            .iter()
            .any(|step| program_step_mentions_ident(step, name)),
    }
}

fn iteration_mentions_ident(bounds: &IterationBounds, name: &str) -> bool {
    match bounds {
        IterationBounds::Bounds { lower, upper } => {
            expr_mentions_ident(lower, name) || expr_mentions_ident(upper, name)
        }
        IterationBounds::Range(range) => expr_mentions_ident(range, name),
    }
}

fn conditional_branch_mentions_ident(branch: &ConditionalBranch, name: &str) -> bool {
    expr_mentions_ident(&branch.condition, name)
        || branch
            .body
            .iter()
            .any(|step| program_step_mentions_ident(step, name))
}

fn program_step_mentions_ident(step: &ProgramStep, name: &str) -> bool {
    match step {
        ProgramStep::LocalAssign { target, expr }
        | ProgramStep::LocalDestructure { target, expr } => {
            expr_mentions_ident(target, name) || expr_mentions_ident(expr, name)
        }
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            expr_mentions_ident(condition, name)
                || then_body
                    .iter()
                    .any(|step| program_step_mentions_ident(step, name))
                || branches
                    .iter()
                    .any(|branch| conditional_branch_mentions_ident(branch, name))
                || else_body.as_ref().is_some_and(|body| {
                    body.iter()
                        .any(|step| program_step_mentions_ident(step, name))
                })
        }
        ProgramStep::For {
            var,
            iterable,
            body,
        } => {
            var == name
                || expr_mentions_ident(iterable, name)
                || body
                    .iter()
                    .any(|step| program_step_mentions_ident(step, name))
        }
        ProgramStep::While { condition, body } => {
            expr_mentions_ident(condition, name)
                || body
                    .iter()
                    .any(|step| program_step_mentions_ident(step, name))
        }
        ProgramStep::Try { body, on_error } => body
            .iter()
            .chain(on_error.iter())
            .any(|step| program_step_mentions_ident(step, name)),
        ProgramStep::Break | ProgramStep::Continue => false,
        ProgramStep::Return(expr) | ProgramStep::Expr(expr) => expr_mentions_ident(expr, name),
    }
}

fn vector3_scalars(value: &Value) -> Option<[Scalar3; 3]> {
    let items: &[Value] = match value {
        Value::Vector(items) if items.len() == 3 => items.as_slice(),
        Value::Matrix(matrix)
            if (matrix.rows == 3 && matrix.cols == 1) || (matrix.rows == 1 && matrix.cols == 3) =>
        {
            matrix.data.as_slice()
        }
        _ => return None,
    };
    let mut out = [Scalar3 {
        value: f64::NAN,
        dim: Dimension::DIMENSIONLESS,
    }; 3];
    for (index, item) in items.iter().enumerate() {
        match scalar_parts(item) {
            Ok(Some(scalar)) => out[index] = scalar,
            _ => return None,
        }
    }
    Some(out)
}

#[allow(clippy::too_many_arguments)]
fn classify_probe_value(
    value: Value,
    expr: &Expr,
    env: &Environment,
    trace: &crate::model::TraceSpec,
    x_spec: &AxisSpec,
    y_spec: &AxisSpec,
    z_spec: &AxisSpec,
    x_range: (f64, f64),
    y_range: (f64, f64),
    resolution: usize,
    trace_index: usize,
    budget: &mut Eval3DBudget,
    param_x: &str,
    param_y: &str,
    x_dim: Dimension,
    y_dim: Dimension,
    origin: i64,
) -> Result<Trace3DGeometry, PlotError> {
    match value {
        Value::Number(_) | Value::Quantity(_) => evaluate_surface_xy3d(
            expr,
            env,
            param_x,
            param_y,
            trace,
            x_spec,
            y_spec,
            z_spec,
            x_range,
            y_range,
            resolution,
            trace_index,
            budget,
            x_dim,
            y_dim,
        ),
        Value::Vector(_) | Value::Matrix(_) => {
            if vector3_scalars(&value).is_some() {
                let uses_x = expr_mentions_ident(expr, param_x);
                let uses_y = expr_mentions_ident(expr, param_y);
                match (uses_x, uses_y) {
                    (false, false) => classify_data_value(
                        &value,
                        trace,
                        x_spec,
                        y_spec,
                        z_spec,
                        trace_index,
                        origin,
                    ),
                    (true, false) => evaluate_curve3d(
                        expr,
                        env,
                        param_x,
                        trace,
                        x_spec,
                        y_spec,
                        z_spec,
                        x_range,
                        resolution,
                        trace_index,
                        budget,
                    ),
                    (false, true) => evaluate_curve3d(
                        expr,
                        env,
                        param_y,
                        trace,
                        x_spec,
                        y_spec,
                        z_spec,
                        y_range,
                        resolution,
                        trace_index,
                        budget,
                    ),
                    (true, true) => evaluate_parametric_surface3d(
                        expr,
                        env,
                        param_x,
                        param_y,
                        trace,
                        x_spec,
                        y_spec,
                        z_spec,
                        x_range,
                        y_range,
                        resolution,
                        trace_index,
                        budget,
                    ),
                }
            } else {
                classify_data_value(&value, trace, x_spec, y_spec, z_spec, trace_index, origin)
            }
        }
        Value::Function(_) => Err(PlotError::Evaluation {
            context: "3D trace".to_string(),
            message: "enter an expression in x and y, a vector/matrix, or CreateMesh/CreateSpace"
                .to_string(),
        }),
        other => Err(PlotError::NonScalar {
            trace: trace_index,
            context: match other {
                Value::Range(_) => "range",
                _ => "3D trace",
            },
        }),
    }
}

fn classify_data_value(
    value: &Value,
    trace: &crate::model::TraceSpec,
    x_spec: &AxisSpec,
    y_spec: &AxisSpec,
    z_spec: &AxisSpec,
    trace_index: usize,
    origin: i64,
) -> Result<Trace3DGeometry, PlotError> {
    match value {
        Value::Matrix(matrix) => {
            matrix_to_geometry(matrix, x_spec, y_spec, z_spec, trace_index, origin)
        }
        Value::Vector(items) => {
            if let Some(geometry) =
                vector_data_to_geometry(items, x_spec, y_spec, z_spec, trace_index)?
            {
                return Ok(geometry);
            }
            let _ = trace;
            Err(PlotError::Evaluation {
                context: "3D trace".to_string(),
                message:
                    "unsupported 3D vector data: expected CreateMesh/CreateSpace results or [x, y, z]"
                        .to_string(),
            })
        }
        _ => Err(PlotError::Evaluation {
            context: "3D trace".to_string(),
            message: "expected a matrix, vector, or CreateMesh/CreateSpace result".to_string(),
        }),
    }
}

fn matrix_element_scalar(value: &Value) -> Result<Option<Scalar3>, PlotError> {
    scalar_parts(value)
}

fn matrix_element_display(
    value: &Value,
    axis: &AxisSpec,
    axis_name: &'static str,
    trace_index: usize,
) -> Result<f64, PlotError> {
    match matrix_element_scalar(value)? {
        Some(scalar) => {
            if scalar.dim.is_dimensionless() {
                // Preserve the raw numeric grid coordinate without unit conversion.
                return Ok(scalar.value);
            }
            coord_to_display(scalar, axis, axis_name, trace_index)
        }
        None => Ok(f64::NAN),
    }
}

fn matrix_value_display(
    value: &Value,
    axis: &AxisSpec,
    axis_name: &'static str,
    trace_index: usize,
) -> Result<f64, PlotError> {
    match matrix_element_scalar(value)? {
        Some(scalar) => {
            if scalar.dim.is_dimensionless() {
                match axis.unit.as_deref().and_then(lookup_unit_info) {
                    Some(_) => Ok(scalar.value),
                    None => Ok(scalar.value),
                }
            } else {
                coord_to_display(scalar, axis, axis_name, trace_index)
            }
        }
        None => Ok(f64::NAN),
    }
}

fn matrix_to_geometry(
    matrix: &mathcrab_core::Matrix,
    x_spec: &AxisSpec,
    y_spec: &AxisSpec,
    z_spec: &AxisSpec,
    trace_index: usize,
    origin: i64,
) -> Result<Trace3DGeometry, PlotError> {
    // Mathcad `testMatrixData`: M×3 is scattered data (even for a single
    // row), M×N is a heightfield whose row index is X and column index is Y.
    if matrix.cols == 3 {
        let mut points = Vec::with_capacity(matrix.rows);
        for row in 0..matrix.rows {
            let base = row * matrix.cols;
            let x = matrix_element_display(&matrix.data[base], x_spec, "x", trace_index)?;
            let y = matrix_element_display(&matrix.data[base + 1], y_spec, "y", trace_index)?;
            let z = matrix_value_display(&matrix.data[base + 2], z_spec, "z", trace_index)?;
            points.push(Point3::new(x, y, z));
        }
        return Ok(Trace3DGeometry::Scatter { points });
    }
    if matrix.rows == 1 || matrix.cols == 1 {
        let count = matrix.rows.max(matrix.cols);
        let mut points = Vec::with_capacity(count);
        let base_coord = origin as f64;
        for index in 0..count {
            let (x_idx, y_idx) = if matrix.rows == 1 {
                (base_coord, base_coord + index as f64)
            } else {
                (base_coord + index as f64, base_coord)
            };
            let value = &matrix.data[index];
            let z = matrix_value_display(value, z_spec, "z", trace_index)?;
            points.push(Point3::new(x_idx, y_idx, z));
        }
        if points.len() == 1 {
            return Ok(Trace3DGeometry::Scatter { points });
        }
        return Ok(Trace3DGeometry::Curve {
            segments: vec![points],
        });
    }
    let nx = matrix.rows;
    let ny = matrix.cols;
    let mut points = vec![Point3::default(); nx * ny];
    let base_coord = origin as f64;
    for row in 0..nx {
        for col in 0..ny {
            let value = &matrix.data[row * ny + col];
            let z = matrix_value_display(value, z_spec, "z", trace_index)?;
            let x = base_coord + row as f64;
            let y = base_coord + col as f64;
            points[col * nx + row] = Point3::new(x, y, z);
        }
    }
    Ok(Trace3DGeometry::Surface { nx, ny, points })
}

fn vector_data_to_geometry(
    items: &[Value],
    x_spec: &AxisSpec,
    y_spec: &AxisSpec,
    z_spec: &AxisSpec,
    trace_index: usize,
) -> Result<Option<Trace3DGeometry>, PlotError> {
    if items.len() != 3 {
        return Ok(None);
    }
    // CreateMesh: [X, Y, Z] matrices with identical shape.
    if let (Value::Matrix(xm), Value::Matrix(ym), Value::Matrix(zm)) =
        (&items[0], &items[1], &items[2])
    {
        if xm.rows != ym.rows || xm.cols != ym.cols || xm.rows != zm.rows || xm.cols != zm.cols {
            return Err(PlotError::InvalidConfiguration(
                "CreateMesh matrices must have identical dimensions".to_string(),
            ));
        }
        if xm.rows < 2 || xm.cols < 2 {
            return Err(PlotError::InvalidConfiguration(
                "CreateMesh requires a grid of at least 2x2".to_string(),
            ));
        }
        let nx = xm.rows;
        let ny = xm.cols;
        let mut points = vec![Point3::default(); nx * ny];
        for row in 0..nx {
            for col in 0..ny {
                let index = row * ny + col;
                let x = matrix_element_display(&xm.data[index], x_spec, "x", trace_index)?;
                let y = matrix_element_display(&ym.data[index], y_spec, "y", trace_index)?;
                let z = matrix_value_display(&zm.data[index], z_spec, "z", trace_index)?;
                points[col * nx + row] = Point3::new(x, y, z);
            }
        }
        return Ok(Some(Trace3DGeometry::Surface { nx, ny, points }));
    }
    // CreateSpace or vector-of-vectors curve: [x(t), y(t), z(t)].
    let coordinate_series = |value: &Value| -> Option<Vec<Value>> {
        match value {
            Value::Vector(items) => Some(items.clone()),
            Value::Matrix(matrix) if matrix.cols == 1 => Some(matrix.data.clone()),
            Value::Matrix(matrix) if matrix.rows == 1 => Some(matrix.data.clone()),
            _ => None,
        }
    };
    if let (Some(xs), Some(ys), Some(zs)) = (
        coordinate_series(&items[0]),
        coordinate_series(&items[1]),
        coordinate_series(&items[2]),
    ) {
        if xs.len() != ys.len() || xs.len() != zs.len() {
            return Err(PlotError::ShapeMismatch {
                trace: trace_index,
                x_len: xs.len(),
                y_len: ys.len(),
            });
        }
        let mut segment = Vec::with_capacity(xs.len());
        let mut segments = Vec::new();
        for index in 0..xs.len() {
            let x = matrix_element_display(&xs[index], x_spec, "x", trace_index)?;
            let y = matrix_element_display(&ys[index], y_spec, "y", trace_index)?;
            let z = matrix_value_display(&zs[index], z_spec, "z", trace_index)?;
            let point = Point3::new(x, y, z);
            if point.is_finite() {
                segment.push(point);
            } else if !segment.is_empty() {
                segments.push(std::mem::take(&mut segment));
            }
        }
        if !segment.is_empty() {
            segments.push(segment);
        }
        if segments.is_empty() {
            return Ok(Some(Trace3DGeometry::Scatter { points: Vec::new() }));
        }
        if segments.len() == 1 && segments[0].len() == 1 {
            return Ok(Some(Trace3DGeometry::Scatter {
                points: segments.into_iter().next().unwrap_or_default(),
            }));
        }
        return Ok(Some(Trace3DGeometry::Curve { segments }));
    }
    // Plain 3-element vector: a single point.
    if let Some(scalars) = vector3_scalars(&Value::Vector(items.to_vec())) {
        let point = Point3::new(
            coord_to_display(scalars[0], x_spec, "x", trace_index)?,
            coord_to_display(scalars[1], y_spec, "y", trace_index)?,
            coord_to_display(scalars[2], z_spec, "z", trace_index)?,
        );
        return Ok(Some(Trace3DGeometry::Scatter {
            points: vec![point],
        }));
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_surface_xy3d(
    expr: &Expr,
    env: &Environment,
    param_x: &str,
    param_y: &str,
    _trace: &crate::model::TraceSpec,
    x_spec: &AxisSpec,
    y_spec: &AxisSpec,
    z_spec: &AxisSpec,
    x_range: (f64, f64),
    y_range: (f64, f64),
    resolution: usize,
    trace_index: usize,
    budget: &mut Eval3DBudget,
    x_dim: Dimension,
    y_dim: Dimension,
) -> Result<Trace3DGeometry, PlotError> {
    let x_unit = x_spec.unit.as_deref().and_then(lookup_unit_info);
    let y_unit = y_spec.unit.as_deref().and_then(lookup_unit_info);
    let nx = resolution;
    let ny = resolution;
    let (env, [expr]) = specialize([expr], env, &[param_x, param_y]);
    let expr = &expr;
    let points = sample_grid(
        nx,
        ny,
        expr,
        &env,
        &mut budget.used,
        budget.max,
        |local, ix, iy| {
            let x = grid_coordinate(x_range, ix, nx);
            let y = grid_coordinate(y_range, iy, ny);
            // Bind y last: when both parameters share a name, y wins.
            let x_param = x_unit.as_ref().map_or(x, |info| info.scale.to_si(x));
            bind_scalar(local, param_x, x_param, x_dim);
            if ix == 0 || param_x == param_y {
                let y_param = y_unit.as_ref().map_or(y, |info| info.scale.to_si(y));
                bind_scalar(local, param_y, y_param, y_dim);
            }
            let z = match local.eval(expr) {
                Ok(value) => match scalar_parts(&value)? {
                    Some(scalar) => {
                        coord_to_display(scalar, z_spec, "z", trace_index).unwrap_or(f64::NAN)
                    }
                    None => f64::NAN,
                },
                Err(err) if is_domain_error(&err) => f64::NAN,
                Err(err) => {
                    return Err(PlotError::Evaluation {
                        context: "3D surface sample".to_string(),
                        message: err.to_string(),
                    });
                }
            };
            Ok(Point3::new(x, y, z))
        },
    )?;
    Ok(Trace3DGeometry::Surface { nx, ny, points })
}

#[allow(clippy::too_many_arguments)]
fn evaluate_parametric_surface3d(
    expr: &Expr,
    env: &Environment,
    param_x: &str,
    param_y: &str,
    _trace: &crate::model::TraceSpec,
    x_spec: &AxisSpec,
    y_spec: &AxisSpec,
    z_spec: &AxisSpec,
    x_range: (f64, f64),
    y_range: (f64, f64),
    resolution: usize,
    trace_index: usize,
    budget: &mut Eval3DBudget,
) -> Result<Trace3DGeometry, PlotError> {
    let nx = resolution;
    let ny = resolution;
    let (env, [expr]) = specialize([expr], env, &[param_x, param_y]);
    let expr = &expr;
    let points = sample_grid(
        nx,
        ny,
        expr,
        &env,
        &mut budget.used,
        budget.max,
        |local, ix, iy| {
            let u = grid_coordinate(x_range, ix, nx);
            let v = grid_coordinate(y_range, iy, ny);
            bind_scalar(local, param_x, u, Dimension::DIMENSIONLESS);
            if ix == 0 || param_x == param_y {
                bind_scalar(local, param_y, v, Dimension::DIMENSIONLESS);
            }
            match local.eval(expr) {
                Ok(value) => match vector3_scalars(&value) {
                    Some(scalars) => Ok(Point3::new(
                        coord_to_display(scalars[0], x_spec, "x", trace_index)?,
                        coord_to_display(scalars[1], y_spec, "y", trace_index)?,
                        coord_to_display(scalars[2], z_spec, "z", trace_index)?,
                    )),
                    None => Ok(Point3::new(f64::NAN, f64::NAN, f64::NAN)),
                },
                Err(err) if is_domain_error(&err) => Ok(Point3::new(f64::NAN, f64::NAN, f64::NAN)),
                Err(err) => Err(PlotError::Evaluation {
                    context: "3D parametric sample".to_string(),
                    message: err.to_string(),
                }),
            }
        },
    )?;
    Ok(Trace3DGeometry::Surface { nx, ny, points })
}

#[allow(clippy::too_many_arguments)]
fn evaluate_curve3d(
    expr: &Expr,
    env: &Environment,
    param_name: &str,
    trace: &crate::model::TraceSpec,
    x_spec: &AxisSpec,
    y_spec: &AxisSpec,
    z_spec: &AxisSpec,
    x_range: (f64, f64),
    resolution: usize,
    trace_index: usize,
    budget: &mut Eval3DBudget,
) -> Result<Trace3DGeometry, PlotError> {
    let (min, max) = match &trace.domain {
        crate::model::TraceDomain::Range { min, max } => (*min, *max),
        crate::model::TraceDomain::Parameter { min, max, .. } => (*min, *max),
        crate::model::TraceDomain::Auto => x_range,
    };
    if !min.is_finite() || !max.is_finite() || min >= max {
        return Err(PlotError::InvalidDomain {
            trace: trace_index,
            min,
            max,
        });
    }
    let samples = (resolution.max(2) * 4).clamp(16, 401);
    let mut local = env.clone();
    let mut segment = Vec::with_capacity(samples);
    let mut segments = Vec::new();
    for index in 0..samples {
        let t = min + (max - min) * index as f64 / (samples - 1) as f64;
        local.define(param_name.to_string(), Value::Number(Number::Real(t)));
        budget.tick()?;
        let point = match local.eval(expr) {
            Ok(value) => match vector3_scalars(&value) {
                Some(scalars) => Point3::new(
                    coord_to_display(scalars[0], x_spec, "x", trace_index)?,
                    coord_to_display(scalars[1], y_spec, "y", trace_index)?,
                    coord_to_display(scalars[2], z_spec, "z", trace_index)?,
                ),
                None => Point3::new(f64::NAN, f64::NAN, f64::NAN),
            },
            Err(err) if is_domain_error(&err) => Point3::new(f64::NAN, f64::NAN, f64::NAN),
            Err(err) => {
                return Err(PlotError::Evaluation {
                    context: "3D curve sample".to_string(),
                    message: err.to_string(),
                });
            }
        };
        if point.is_finite() {
            segment.push(point);
        } else if !segment.is_empty() {
            segments.push(std::mem::take(&mut segment));
        }
    }
    if !segment.is_empty() {
        segments.push(segment);
    }
    Ok(Trace3DGeometry::Curve { segments })
}

// ---------------------------------------------------------------------------
// Layout and software rendering
// ---------------------------------------------------------------------------

/// Something to paint once everything farther away is on the canvas.
enum Primitive<'a> {
    Op(PlotDrawOp),
    /// Cell of a surface, painted from its projected corners.
    Cell {
        surface: &'a Surface<'a>,
        ix: u32,
        iy: u32,
    },
}

/// Primitives and their distances from the camera.
#[derive(Default)]
struct Primitives<'a> {
    items: Vec<Primitive<'a>>,
    depths: Vec<f64>,
}

impl<'a> Primitives<'a> {
    fn push(&mut self, depth: f64, item: Primitive<'a>) {
        self.items.push(item);
        self.depths.push(depth);
    }

    /// Append the drawing operations to `out`, farthest primitives first.
    fn paint(mut self, area: Rect, out: &mut Vec<PlotDrawOp>) {
        let order = depth_order_back_to_front(&self.depths);
        // Clip every filled triangle first: their corners share one buffer.
        let mut corners = Vec::with_capacity(order.len() * 6);
        let mut ends = Vec::with_capacity(order.len() * 2);
        for &index in &order {
            if let Primitive::Cell { surface, ix, iy } = self.items[index]
                && surface.spec.surface_fill
            {
                for triangle in surface.triangles(ix as usize, iy as usize) {
                    clip_polygon_into(&triangle, area, &mut corners);
                    ends.push(corners.len());
                }
            }
        }
        let mut triangles = PolygonPoints::split(corners, ends);
        out.reserve(order.len() * 4);
        for index in order {
            match &mut self.items[index] {
                Primitive::Op(op) => out.push(take_op(op)),
                Primitive::Cell { surface, ix, iy } => {
                    let (ix, iy) = (*ix as usize, *iy as usize);
                    if surface.spec.surface_fill {
                        let fill = surface.color(ix, iy);
                        let visible = triangles.by_ref().take(2).filter(|part| !part.is_empty());
                        out.extend(visible.map(|points| PlotDrawOp::Polygon {
                            points,
                            fill,
                            stroke: None,
                        }));
                    }
                    if surface.spec.wireframe {
                        surface.paint_wires(ix, iy, area, out);
                    }
                }
            }
        }
    }
}

/// Move `op` out, leaving an operation that owns nothing.
fn take_op(op: &mut PlotDrawOp) -> PlotDrawOp {
    let nothing = PlotDrawOp::Rect {
        rect: Rect::default(),
        fill: None,
        stroke: None,
    };
    std::mem::replace(op, nothing)
}

/// Lay out an evaluated 3D plot into deterministic drawing operations.
pub(crate) fn layout_plot3d(
    plot: &EvaluatedPlot,
    options: &PlotLayoutOptions,
) -> Result<PlotScene, PlotError> {
    let Some(evaluated) = &plot.plot3d else {
        return Err(PlotError::InvalidConfiguration(
            "3D plot is missing evaluated data".to_string(),
        ));
    };
    let spec = &evaluated.spec;
    let has_surface = evaluated
        .traces
        .iter()
        .any(|trace| matches!(trace.geometry, Trace3DGeometry::Surface { .. }));
    let wants_colorbar =
        spec.show_colorbar && has_surface && spec.use_colormap && spec.colormap != ColorMap::None;
    let title_metrics = if plot.title.is_empty() {
        None
    } else {
        Some(measure_text(&plot.title, options.title_font_size))
    };
    let margin = options.outer_margin.max(10.0) + 4.0;
    let top = margin + title_metrics.map_or(0.0, |m| m.height + options.label_gap);
    // Omit the color bar on cramped canvases so the 3D scene stays usable.
    let reserve_colorbar = wants_colorbar
        && options.width > margin + margin + 60.0 + 20.0
        && options.height > top + margin + 20.0;
    let right = margin + if reserve_colorbar { 60.0 } else { 0.0 };
    if options.width <= margin + right + 20.0 || options.height <= top + margin + 20.0 {
        return Err(PlotError::InvalidLayout(format!(
            "canvas {}x{} is too small for a 3D plot",
            options.width, options.height
        )));
    }
    let area = Rect::new(
        margin,
        top,
        options.width - margin - right,
        options.height - top - margin,
    );
    let camera = Camera3D::from_spec(spec);
    let bounds = evaluated.bounds;
    if !bounds.is_valid() {
        return Err(PlotError::InvalidLayout(
            "3D plot bounds are degenerate".to_string(),
        ));
    }
    let mut ops = Vec::new();
    crate::layout::draw_background(plot, options, &mut ops);
    let label_bounds = Rect::new(
        0.0,
        0.0,
        if reserve_colorbar {
            area.right() + 4.0
        } else {
            options.width
        },
        options.height,
    );
    if spec.show_axes {
        draw_box_and_axes(evaluated, camera, area, label_bounds, options, &mut ops);
    }
    let surfaces: Vec<Surface> = evaluated
        .traces
        .iter()
        .filter_map(|trace| Surface::project(trace, evaluated, camera, area))
        .collect();
    let mut remaining_surfaces = surfaces.iter();
    let mut primitives = Primitives::default();
    for trace in &evaluated.traces {
        match &trace.geometry {
            Trace3DGeometry::Surface { .. } => {
                // Traces without a paintable grid have no surface.
                let next = remaining_surfaces.as_slice().first();
                if next.is_some_and(|surface| std::ptr::eq(surface.trace, trace)) {
                    remaining_surfaces
                        .next()
                        .into_iter()
                        .for_each(|surface| surface.collect_cells(&mut primitives));
                }
            }
            Trace3DGeometry::Curve { segments } => {
                for segment in segments {
                    let mut projected: Vec<(Point, f64)> = Vec::new();
                    for &point in segment {
                        let p = camera.project_normalized(bounds.normalize(point), area);
                        if p.visible {
                            projected.push((p.point, p.depth));
                        } else if !projected.is_empty() {
                            push_curve_segment(trace, &projected, area, &mut primitives);
                            projected.clear();
                        }
                    }
                    if !projected.is_empty() {
                        push_curve_segment(trace, &projected, area, &mut primitives);
                    }
                }
            }
            Trace3DGeometry::Scatter { points } => {
                for &point in points {
                    if !point.is_finite() {
                        continue;
                    }
                    let p = camera.project_normalized(bounds.normalize(point), area);
                    if !p.visible || !area.contains(p.point) {
                        continue;
                    }
                    let t = normalize_z(point.z, &evaluated.z_axis);
                    let color = if spec.use_colormap && spec.colormap != ColorMap::None {
                        spec.colormap.sample(t)
                    } else {
                        trace.color
                    };
                    primitives.push(
                        p.depth,
                        Primitive::Op(PlotDrawOp::Point {
                            center: p.point,
                            symbol: crate::model::SymbolKind::Circle,
                            size: (trace.thickness * 1.6).max(2.2),
                            color,
                        }),
                    );
                }
            }
        }
    }
    primitives.paint(area, &mut ops);
    if reserve_colorbar {
        let ticks: Vec<(String, f64)> = evaluated
            .z_axis
            .ticks
            .iter()
            .map(|tick| (tick.label.clone(), tick.value))
            .collect();
        let tick_refs: Vec<(&str, f64)> = ticks
            .iter()
            .map(|(label, value)| (label.as_str(), *value))
            .collect();
        draw_continuous_colorbar(
            &mut ops,
            area,
            evaluated.z_axis.min,
            evaluated.z_axis.max,
            &tick_refs,
            spec.colormap,
            options.font_size,
        );
    }
    if let Some(metrics) = title_metrics {
        ops.push(PlotDrawOp::Text {
            position: Point::new(options.width * 0.5, options.outer_margin + metrics.ascent),
            text: plot.title.clone(),
            color: Color::BLACK,
            font_size: options.title_font_size,
            anchor: TextAnchor::Middle,
            rotation_deg: 0.0,
        });
    }
    Ok(PlotScene {
        width: options.width,
        height: options.height,
        plot_area: area,
        ops,
    })
}

fn normalize_z(z: f64, z_axis: &ResolvedAxis) -> f64 {
    let span = z_axis.max - z_axis.min;
    if !z.is_finite() || !span.is_finite() || span.abs() <= f64::EPSILON {
        0.5
    } else {
        ((z - z_axis.min) / span).clamp(0.0, 1.0)
    }
}

fn push_curve_segment(
    trace: &EvaluatedTrace3D,
    projected: &[(Point, f64)],
    area: Rect,
    primitives: &mut Primitives<'_>,
) {
    if projected.len() < 2 {
        if projected.len() == 1 {
            let (point, depth) = projected[0];
            if !area.contains(point) {
                return;
            }
            primitives.push(
                depth,
                Primitive::Op(PlotDrawOp::Point {
                    center: point,
                    symbol: crate::model::SymbolKind::Circle,
                    size: (trace.thickness * 1.6).max(2.0),
                    color: trace.color,
                }),
            );
        }
        return;
    }
    let depth = projected.iter().map(|(_, d)| *d).sum::<f64>() / projected.len() as f64;
    let points: Vec<Point> = projected.iter().map(|(p, _)| *p).collect();
    let stroke = Stroke::new(trace.color, trace.thickness, crate::model::LineStyle::Solid);
    for clipped in clip_polyline(&points, area) {
        primitives.push(
            depth,
            Primitive::Op(PlotDrawOp::Polyline {
                points: clipped,
                stroke,
            }),
        );
    }
}

/// Grid point of a [`Surface`].
#[derive(Clone, Copy)]
struct SurfacePoint {
    /// Position in the normalized scene cube.
    normalized: Point3,
    screen: Point,
    depth: f64,
    visible: bool,
}

/// A surface trace projected onto the canvas.
struct Surface<'a> {
    trace: &'a EvaluatedTrace3D,
    spec: &'a Plot3DSpec,
    z_axis: &'a ResolvedAxis,
    basis: CameraBasis,
    nx: usize,
    ny: usize,
    /// Row-major samples in axis units.
    samples: &'a [Point3],
    points: Vec<SurfacePoint>,
}

impl<'a> Surface<'a> {
    /// `None` when the trace is no surface or has no complete cell.
    fn project(
        trace: &'a EvaluatedTrace3D,
        plot: &'a EvaluatedPlot3D,
        camera: Camera3D,
        area: Rect,
    ) -> Option<Self> {
        let Trace3DGeometry::Surface { nx, ny, points } = &trace.geometry else {
            return None;
        };
        let (nx, ny) = (*nx, *ny);
        if nx < 2 || ny < 2 {
            return None;
        }
        let samples = points.get(..nx * ny)?;
        let basis = camera.basis();
        let project = |&sample: &Point3| {
            let normalized = plot.bounds.normalize(sample);
            let projected = camera.project_with(basis, normalized, area);
            SurfacePoint {
                normalized,
                screen: projected.point,
                depth: projected.depth,
                visible: projected.visible && sample.is_finite(),
            }
        };
        Some(Self {
            trace,
            spec: &plot.spec,
            z_axis: &plot.z_axis,
            basis,
            nx,
            ny,
            samples,
            points: samples.iter().map(project).collect(),
        })
    }

    /// Indices of the corners of a cell, going around it.
    fn corners(&self, ix: usize, iy: usize) -> [usize; 4] {
        let a = iy * self.nx + ix;
        let d = a + self.nx;
        [a, a + 1, d + 1, d]
    }

    fn collect_cells(&'a self, primitives: &mut Primitives<'a>) {
        let cells = (self.nx - 1) * (self.ny - 1);
        primitives.items.reserve(cells);
        primitives.depths.reserve(cells);
        for iy in 0..self.ny - 1 {
            for ix in 0..self.nx - 1 {
                let [a, b, c, d] = self.corners(ix, iy).map(|index| &self.points[index]);
                if a.visible && b.visible && c.visible && d.visible {
                    let depth = (a.depth + b.depth + c.depth + d.depth) * 0.25;
                    let (ix, iy) = (ix as u32, iy as u32);
                    let surface = self;
                    primitives.push(depth, Primitive::Cell { surface, ix, iy });
                }
            }
        }
    }

    fn triangles(&self, ix: usize, iy: usize) -> [[Point; 3]; 2] {
        let [a, b, c, d] = self.corners(ix, iy).map(|index| self.points[index].screen);
        [[a, b, c], [a, c, d]]
    }

    /// Shaded fill color of a cell.
    fn color(&self, ix: usize, iy: usize) -> Color {
        let corners = self.corners(ix, iy);
        let base = if self.spec.use_colormap && self.spec.colormap != ColorMap::None {
            let [a, b, c, d] = corners.map(|index| self.samples[index].z);
            let z_avg = (a + b + c + d) * 0.25;
            self.spec.colormap.sample(normalize_z(z_avg, self.z_axis))
        } else {
            self.trace.color
        };
        let [a, b, _, d] = corners.map(|index| self.points[index].normalized);
        let edge1 = Point3::new(b.x - a.x, b.y - a.y, b.z - a.z);
        let edge2 = Point3::new(d.x - a.x, d.y - a.y, d.z - a.z);
        let normal = normalize3(cross(edge1, edge2)).unwrap_or(Point3::new(0.0, 0.0, 1.0));
        let (right, up, forward, _) = self.basis;
        let n_view = Point3::new(dot(normal, right), dot(normal, up), dot(normal, forward));
        let light =
            normalize3(Point3::new(-0.35, 0.55, -0.76)).unwrap_or(Point3::new(0.0, 0.0, -1.0));
        let diffuse = dot(n_view, light).abs().clamp(0.0, 1.0);
        shade_color(base, 0.32 + 0.68 * diffuse)
    }

    /// Paint the grid lines a cell starts, and those closing the last cells.
    fn paint_wires(&self, ix: usize, iy: usize, area: Rect, out: &mut Vec<PlotDrawOp>) {
        let stroke = Stroke::new(
            Color::rgba(35, 35, 35, 200),
            0.55,
            crate::model::LineStyle::Solid,
        );
        let [a, b, c, d] = self.corners(ix, iy).map(|index| self.points[index].screen);
        push_clipped_line(out, a, b, stroke, area);
        push_clipped_line(out, a, d, stroke, area);
        if ix == self.nx - 2 {
            push_clipped_line(out, b, c, stroke, area);
        }
        if iy == self.ny - 2 {
            push_clipped_line(out, d, c, stroke, area);
        }
    }
}

fn push_clipped_line(
    ops: &mut Vec<PlotDrawOp>,
    from: Point,
    to: Point,
    stroke: Stroke,
    area: Rect,
) {
    // Segments inside the rectangle come back unchanged.
    let clipped = if area.surrounds(from) && area.surrounds(to) {
        Some((from, to))
    } else {
        clip_segment(from, to, area)
    };
    if let Some((from, to)) = clipped
        && !points_close(from, to)
    {
        ops.push(PlotDrawOp::Line { from, to, stroke });
    }
}

fn shade_color(color: Color, shade: f64) -> Color {
    let channel = |value: u8| -> u8 { (f64::from(value) * shade).round().clamp(0.0, 255.0) as u8 };
    Color::rgb(channel(color.r), channel(color.g), channel(color.b))
}

fn draw_box_and_axes(
    evaluated: &EvaluatedPlot3D,
    camera: Camera3D,
    area: Rect,
    label_bounds: Rect,
    options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    let bounds = evaluated.bounds;
    let project = |n: Point3| camera.project_normalized(n, area);
    let box_stroke = Stroke::new(
        Color::rgb(120, 120, 120),
        0.75,
        crate::model::LineStyle::Solid,
    );
    let corners = [
        Point3::new(-1.0, -1.0, -1.0),
        Point3::new(1.0, -1.0, -1.0),
        Point3::new(1.0, 1.0, -1.0),
        Point3::new(-1.0, 1.0, -1.0),
        Point3::new(-1.0, -1.0, 1.0),
        Point3::new(1.0, -1.0, 1.0),
        Point3::new(1.0, 1.0, 1.0),
        Point3::new(-1.0, 1.0, 1.0),
    ];
    let edges = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let projected_corners: Vec<ProjectedPoint> =
        corners.iter().map(|&corner| project(corner)).collect();
    for (a, b) in edges {
        let pa = projected_corners[a];
        let pb = projected_corners[b];
        if pa.visible && pb.visible {
            push_clipped_line(ops, pa.point, pb.point, box_stroke, area);
        }
    }
    let (_, _, _, cam_dir) = camera.basis();
    let front_x = if cam_dir.x >= 0.0 { 1.0 } else { -1.0 };
    let front_y = if cam_dir.y >= 0.0 { 1.0 } else { -1.0 };
    let tick_stroke = Stroke::new(Color::BLACK, 0.75, crate::model::LineStyle::Solid);
    let font_size = (options.font_size * 0.9).max(5.0);
    let mut placed_labels: Vec<Rect> = Vec::new();

    let mut draw_ticks = |axis: &ResolvedAxis,
                          axis_name: &str,
                          point_for: &dyn Fn(f64) -> Point3,
                          outward: Point3,
                          ops: &mut Vec<PlotDrawOp>| {
        let screen_dir = |p: Point3| -> (f64, f64) {
            let base = project(p);
            let tip = project(Point3::new(
                p.x + outward.x * 0.15,
                p.y + outward.y * 0.15,
                p.z + outward.z * 0.15,
            ));
            let mut dx = tip.point.x - base.point.x;
            let mut dy = tip.point.y - base.point.y;
            let len = dx.hypot(dy);
            if len > 1.0e-9 {
                dx /= len;
                dy /= len;
            } else {
                dx = 0.0;
                dy = 1.0;
            }
            (dx, dy)
        };
        let try_push_label = |ops: &mut Vec<PlotDrawOp>,
                              placed: &mut Vec<Rect>,
                              text: &str,
                              position: Point,
                              size: f64,
                              anchor: TextAnchor| {
            let rect = text_label_rect(position, text, size, anchor);
            let inflated = inflate_rect(rect, 1.0);
            if !rect_inside(rect, label_bounds)
                || placed
                    .iter()
                    .any(|existing| rects_overlap(inflated, *existing))
            {
                return;
            }
            placed.push(inflated);
            ops.push(PlotDrawOp::Text {
                position,
                text: text.to_string(),
                color: Color::BLACK,
                font_size: size,
                anchor,
                rotation_deg: 0.0,
            });
        };
        for tick in &axis.ticks {
            let t = if (axis.max - axis.min).abs() <= f64::EPSILON {
                0.0
            } else {
                2.0 * (tick.value - axis.min) / (axis.max - axis.min) - 1.0
            };
            let world = point_for(t);
            let p = project(world);
            if !p.visible || !area.contains(p.point) {
                continue;
            }
            let (dir_x, dir_y) = screen_dir(world);
            let tick_end = Point::new(p.point.x + dir_x * 4.5, p.point.y + dir_y * 4.5);
            if axis.spec.show_ticks
                && let Some((from, to)) = clip_segment(p.point, tick_end, area)
                && ((from.x - to.x).abs() > 1.0e-9 || (from.y - to.y).abs() > 1.0e-9)
            {
                ops.push(PlotDrawOp::Line {
                    from,
                    to,
                    stroke: tick_stroke,
                });
            }
            if !axis.spec.show_tick_values {
                continue;
            }
            let metrics = measure_text(&tick.label, font_size);
            let anchor = if dir_x > 0.35 {
                TextAnchor::Start
            } else if dir_x < -0.35 {
                TextAnchor::End
            } else {
                TextAnchor::Middle
            };
            let position = Point::new(
                p.point.x + dir_x * 8.5,
                p.point.y + dir_y * 8.5 + metrics.ascent * 0.35,
            );
            try_push_label(
                ops,
                &mut placed_labels,
                &tick.label,
                position,
                font_size,
                anchor,
            );
        }
        let label = axis
            .spec
            .label
            .clone()
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| axis_name.to_string());
        let world_mid = point_for(0.0);
        let mid = project(world_mid);
        if mid.visible && area.contains(mid.point) {
            let (dir_x, dir_y) = screen_dir(world_mid);
            let metrics = measure_text(&label, font_size * 1.05);
            let anchor = if dir_x > 0.35 {
                TextAnchor::Start
            } else if dir_x < -0.35 {
                TextAnchor::End
            } else {
                TextAnchor::Middle
            };
            let position = Point::new(
                mid.point.x + dir_x * 21.0,
                mid.point.y + dir_y * 21.0 + metrics.ascent * 0.35,
            );
            try_push_label(
                ops,
                &mut placed_labels,
                &label,
                position,
                font_size * 1.05,
                anchor,
            );
        }
    };

    draw_ticks(
        &evaluated.x_axis,
        "x",
        &|t| Point3::new(t, front_y, -1.0),
        Point3::new(0.0, front_y, -0.75),
        ops,
    );
    draw_ticks(
        &evaluated.y_axis,
        "y",
        &|t| Point3::new(front_x, t, -1.0),
        Point3::new(front_x, 0.0, -0.75),
        ops,
    );
    draw_ticks(
        &evaluated.z_axis,
        "z",
        &|t| Point3::new(front_x, front_y, t),
        Point3::new(front_x * 0.8, front_y * 0.8, 0.0),
        ops,
    );
    let _ = bounds;
}
