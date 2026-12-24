//! Toolkit-independent 2D XY, polar, contour, and software-rendered 3D plot
//! engine for Mathcrab.
//!
//! The crate owns three deterministic stages:
//!
//! 1. **Model** ([`model`]): plot documents, axes, traces, markers, styling.
//! 2. **Evaluation** ([`eval`]): expression evaluation, unit-aware axis
//!    resolution, adaptive sampling, gap splitting, and tick generation.
//! 3. **Layout** ([`layout`]): clipped [`PlotDrawOp`] primitives in document
//!    points ready for both a screen backend and vector PDF export.
//!
//! No GUI toolkit, font shaper, or platform API is involved. Layout uses fixed
//! [`measure_text`] metrics and `f64` geometry, so repeated evaluations and
//! layouts produce identical operations.
//!
//! # Example
//!
//! ```
//! use mathcrab_plot::{AxisSpec, Plot, TraceSpec, render_plot_default};
//!
//! let plot = Plot::xy()
//!     .with_title("Parabola")
//!     .with_x_axis(AxisSpec::new().with_range(-2.0, 2.0).with_label("x"))
//!     .with_y_axis(AxisSpec::new().with_label("y"));
//! let mut plot = plot;
//! plot.add_trace(TraceSpec::function("x^2").with_name("x^2"));
//! let scene = render_plot_default(&plot).expect("valid plot");
//! assert!(!scene.ops.is_empty());
//! ```
//!
//! # Units and sampling
//!
//! Expressions are parsed with `mathcrab-parser` and evaluated in a
//! `mathcrab-core::Environment`, so worksheet definitions and unit arithmetic
//! work unchanged. Axis display units convert SI quantities into the requested
//! unit (for example metres to centimetres or radians to degrees). Traces
//! sharing an axis must agree on physical dimension; mismatches fail closed
//! with [`PlotError::DimensionMismatch`].
//!
//! Function traces are sampled on a deterministic uniform grid and refined
//! adaptively near high curvature and discontinuities. Invalid samples
//! (division by zero, non-finite results, complex results, or non-positive
//! values on a log axis) split the trace into separate segments so gaps are
//! never bridged by a line.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod bindings;
pub mod contour;
pub mod error;
pub mod eval;
pub mod geometry;
pub mod layout;
pub mod model;
mod parallel;
pub mod plot3d;
mod poles;
mod ranges;
mod specialize;
pub mod symbol;
pub mod ticks;

pub use bindings::Bindings;
pub use contour::{
    ColorMap, ContourBandPolygon, ContourGrid, ContourIsoline, ContourLevels, ContourNode,
    ContourSpec, DEFAULT_CONTOUR_GRID_RESOLUTION, EvaluatedContour, MAX_CONTOUR_GRID_RESOLUTION,
    MAX_CONTOUR_LEVELS, MIN_CONTOUR_GRID_RESOLUTION, evaluate_contour_plot, extract_filled_bands,
    extract_isolines,
};
pub use error::PlotError;
pub use eval::{
    AxisOverrideExpressions, AxisTick, EvaluatedMarker, EvaluatedPlot, EvaluatedTrace, PlotPoint,
    ResolvedAxis, TraceCache, evaluate_plot, evaluate_plot_cached, evaluate_plot_default,
    evaluate_plot_with_env, parse_expression, polar_to_cartesian, resolve_axis_expressions,
};
pub use geometry::{
    Point, PolygonPoints, Rect, TextMetrics, clip_polygon, clip_polyline, clip_segment,
    measure_text,
};
pub use layout::{
    PlotDrawOp, PlotLayoutOptions, PlotScene, Stroke, TextAnchor, layout_plot, render_plot,
    render_plot_default,
};
pub use model::{
    AxisScale, AxisSpec, AxisStyle, BackgroundSpec, Color, GridSpec, LegendPosition, LegendSpec,
    LineStyle, MarkerOrientation, MarkerSpec, Plot, PlotKind, PlotLimits, SamplingConfig,
    SymbolKind, TickFormat, TraceDomain, TraceSpec, TraceStyle,
};
pub use plot3d::{
    Bounds3, Camera3D, DEFAULT_PITCH_DEG, DEFAULT_PLOT3D_GRID_RESOLUTION, DEFAULT_YAW_DEG,
    DEFAULT_ZOOM, EvaluatedPlot3D, EvaluatedTrace3D, MAX_PITCH_DEG, MAX_PLOT3D_GRID_RESOLUTION,
    MAX_ZOOM, MIN_PITCH_DEG, MIN_PLOT3D_GRID_RESOLUTION, MIN_ZOOM, Plot3DSpec, Point3,
    ProjectedPoint, Projection, Trace3DGeometry, Trace3DKind, depth_order_back_to_front,
    evaluate_plot3d,
};
pub use symbol::{SymbolShape, symbol_line_width, symbol_shape};
pub use ticks::{
    MAX_TICK_DECIMALS, auto_range, format_tick, format_tick_as, format_tick_with_step,
    linear_ticks_with_step, log10_ticks, nice_linear_step, nice_linear_ticks,
};
