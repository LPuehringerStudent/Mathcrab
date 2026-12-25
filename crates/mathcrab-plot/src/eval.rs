//! Trace evaluation, adaptive sampling, unit-aware axis resolution, and
//! deterministic tick generation.

use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Instant;

use mathcrab_core::{
    Dimension, Environment, Expr, Number, RangeValue, Statement, UnitInfo, Value, ValueError,
    lookup_unit_info,
};
use mathcrab_parser::parse_statement;

use crate::bindings::{Bindings, draws_random};
use crate::error::PlotError;
use crate::model::{
    AxisScale, AxisSpec, BackgroundSpec, GridSpec, LegendSpec, MarkerOrientation, MarkerSpec, Plot,
    PlotKind, PlotLimits, SamplingConfig, TraceDomain, TraceSpec, TraceStyle,
};
use crate::parallel;
use crate::poles;
use crate::specialize::specialize;
use crate::ticks::{
    auto_range_for_axis, format_tick_as, linear_ticks_with_step, log10_ticks, nice_linear_step,
};

/// One resolved tick on an axis.
#[derive(Debug, Clone, PartialEq)]
pub struct AxisTick {
    /// Tick value in the axis display unit.
    pub value: f64,
    /// Deterministic formatted label.
    pub label: String,
}

/// Axis after dimensional resolution, auto-ranging, and tick generation.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedAxis {
    /// Original axis specification.
    pub spec: AxisSpec,
    /// Physical dimension shared by all data on this axis.
    pub dimension: Dimension,
    /// Optional display unit symbol.
    pub unit: Option<String>,
    /// Resolved minimum in the display unit.
    pub min: f64,
    /// Resolved maximum in the display unit.
    pub max: f64,
    /// Resolved ticks in the display unit.
    pub ticks: Vec<AxisTick>,
    /// Texts plotted along this axis instead of numbers, at 0, 1, 2 and so on.
    pub categories: Vec<String>,
}

/// A plotted point in axis display coordinates.
///
/// For XY plots `(x, y)` are in the respective axis display units. For polar
/// plots points are already converted to Cartesian coordinates in the radial
/// axis display unit (`x = r cos θ`, `y = r sin θ`, with `θ` in radians).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlotPoint {
    /// Horizontal coordinate in axis display units.
    pub x: f64,
    /// Vertical coordinate in axis display units.
    pub y: f64,
}

/// Evaluated trace with gap-split segments.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedTrace {
    /// Optional trace name.
    pub name: Option<String>,
    /// Trace rendering style.
    pub style: TraceStyle,
    /// Stroke dash style.
    pub line_style: crate::model::LineStyle,
    /// Stroke thickness in document points.
    pub thickness: f64,
    /// Point symbol kind.
    pub symbol: crate::model::SymbolKind,
    /// Point symbol half-extent in document points.
    pub symbol_size: f64,
    /// Trace color.
    pub color: crate::model::Color,
    /// X axis index.
    pub x_axis: usize,
    /// Y axis index.
    pub y_axis: usize,
    /// Contiguous valid segments; gaps split segments.
    pub segments: Vec<Vec<PlotPoint>>,
    /// Total number of valid points across all segments.
    pub point_count: usize,
}

/// Evaluated marker line in axis display coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedMarker {
    /// Horizontal or vertical orientation.
    pub orientation: MarkerOrientation,
    /// Resolved value in the target axis display unit (or Cartesian radial
    /// display unit for polar plots).
    pub value: f64,
    /// Axis index used for range checks.
    pub axis: usize,
    /// Optional label.
    pub label: Option<String>,
    /// Line color.
    pub color: crate::model::Color,
    /// Line dash style.
    pub line_style: crate::model::LineStyle,
    /// Line thickness in document points.
    pub thickness: f64,
}

/// Fully evaluated plot ready for deterministic layout.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedPlot {
    /// Plot kind.
    pub kind: PlotKind,
    /// Plot title.
    pub title: String,
    /// Resolved X axes (primary, optional secondary).
    pub x_axes: Vec<ResolvedAxis>,
    /// Resolved Y axes (primary, optional secondary).
    pub y_axes: Vec<ResolvedAxis>,
    /// Evaluated traces in original order.
    pub traces: Vec<EvaluatedTrace>,
    /// Evaluated markers in original order.
    pub markers: Vec<EvaluatedMarker>,
    /// Gridline settings.
    pub gridlines: GridSpec,
    /// Background settings.
    pub background: BackgroundSpec,
    /// Legend settings.
    pub legend: LegendSpec,
    /// Evaluated contour data when [`PlotKind::Contour`].
    pub contour: Option<crate::contour::EvaluatedContour>,
    /// Evaluated 3D scene when [`PlotKind::Plot3D`].
    pub plot3d: Option<crate::plot3d::EvaluatedPlot3D>,
}

/// Optional expression overrides for an axis range or tick step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AxisOverrideExpressions<'a> {
    /// Expression producing the axis minimum.
    pub min: Option<&'a str>,
    /// Expression producing the axis maximum.
    pub max: Option<&'a str>,
    /// Expression producing the tick step.
    pub tick_step: Option<&'a str>,
}

/// Expand a bare function name typed into a 3D or contour plot.
///
/// Prime plots a function of two arguments as a surface over `x` and `y`, and
/// a function of one argument as a curve over `x`; `f` therefore means
/// `f(x, y)` or `f(x)` there. Every other expression is returned unchanged.
pub(crate) fn apply_named_function(expr: Expr, env: &Environment) -> Expr {
    let Expr::Ident(name) = &expr else {
        return expr;
    };
    let Some(Value::Function(function)) = env.get(name) else {
        return expr;
    };
    let axes = match function.params.len() {
        1 => &["x"][..],
        2 => &["x", "y"][..],
        _ => return expr,
    };
    Expr::operator_call(
        name.clone(),
        axes.iter()
            .map(|axis| Expr::Ident((*axis).to_string()))
            .collect(),
    )
}

/// Parse a single plot expression.
///
/// Definitions are rejected; only expressions are accepted.
pub fn parse_expression(source: &str) -> Result<Expr, PlotError> {
    let statement = parse_statement(source).map_err(|err| PlotError::Parse {
        expression: source.to_string(),
        message: err.to_string(),
    })?;
    match statement {
        Statement::Evaluate(expr) => Ok(expr),
        Statement::Define { .. }
        | Statement::GlobalDefine { .. }
        | Statement::DefineElements { .. }
        | Statement::DefineDestructure { .. }
        | Statement::GlobalDefineDestructure { .. }
        | Statement::DefineFunction { .. }
        | Statement::SymbolicEval { .. }
        | Statement::SymbolicChain { .. }
        | Statement::ShownDefinition { .. } => Err(PlotError::Parse {
            expression: source.to_string(),
            message: "expected an expression, found a definition".to_string(),
        }),
    }
}

/// Resolve user-expression overrides for an axis specification.
///
/// Expressions are evaluated against `env`. If the axis declares a display
/// unit, expression values must have the same dimension and are converted to
/// that display unit; otherwise SI/dimensionless values are used directly.
pub fn resolve_axis_expressions(
    env: &Environment,
    spec: &AxisSpec,
    overrides: AxisOverrideExpressions<'_>,
) -> Result<AxisSpec, PlotError> {
    let mut out = spec.clone();
    let unit = axis_unit_info(spec)?;
    if let Some(expr) = overrides.min {
        out.min = Some(eval_axis_override(env, expr, unit.as_ref())?);
    }
    if let Some(expr) = overrides.max {
        out.max = Some(eval_axis_override(env, expr, unit.as_ref())?);
    }
    if let Some(expr) = overrides.tick_step {
        let step = eval_axis_override(env, expr, unit.as_ref())?;
        if !step.is_finite() || step <= 0.0 {
            return Err(PlotError::InvalidConfiguration(format!(
                "tick step override must be finite and positive, got {step}"
            )));
        }
        out.tick_step = Some(step);
    }
    Ok(out)
}

fn eval_axis_override(
    env: &Environment,
    source: &str,
    unit: Option<&UnitInfo>,
) -> Result<f64, PlotError> {
    let expr = parse_expression(source)?;
    let value = env.eval(&expr).map_err(|err| PlotError::Evaluation {
        context: format!("axis override {source:?}"),
        message: err.to_string(),
    })?;
    let scalar = match value_to_scalar_opt(&value, usize::MAX, "axis override")? {
        Some(scalar) => scalar,
        None => {
            return Err(PlotError::NonReal {
                trace: usize::MAX,
                context: "axis override",
            });
        }
    };
    let result = if let Some(info) = unit {
        if scalar.dim != info.dim {
            return Err(PlotError::DimensionMismatch {
                trace: usize::MAX,
                axis: "axis",
                axis_index: 0,
                expected: info.dim,
                found: scalar.dim,
            });
        }
        info.scale.from_si(scalar.value)
    } else {
        scalar.value
    };
    if !result.is_finite() {
        return Err(PlotError::InvalidConfiguration(format!(
            "axis override {source:?} evaluated to a non-finite value"
        )));
    }
    Ok(result)
}

/// Convert polar coordinates to Cartesian coordinates.
pub fn polar_to_cartesian(radius: f64, theta_radians: f64) -> (f64, f64) {
    (radius * theta_radians.cos(), radius * theta_radians.sin())
}

/// Evaluate a plot with an empty environment and default limits.
pub fn evaluate_plot_default(plot: &Plot) -> Result<EvaluatedPlot, PlotError> {
    let env = Environment::new();
    let limits = PlotLimits::default();
    evaluate_plot_with_env(plot, &env, &limits)
}

/// Evaluate a plot with an empty environment and explicit limits.
pub fn evaluate_plot(plot: &Plot, limits: &PlotLimits) -> Result<EvaluatedPlot, PlotError> {
    let env = Environment::new();
    evaluate_plot_with_env(plot, &env, limits)
}

/// Evaluate a plot against an environment and explicit limits.
///
/// The function is deterministic: the same inputs always produce identical
/// traces, ranges, ticks, and errors.
pub fn evaluate_plot_with_env(
    plot: &Plot,
    env: &Environment,
    limits: &PlotLimits,
) -> Result<EvaluatedPlot, PlotError> {
    evaluate(plot, env, limits, None)
}

/// Evaluate a plot, reusing the samples of every trace whose inputs did not
/// change since the previous call with the same `cache`.
///
/// The result always equals [`evaluate_plot_with_env`].
pub fn evaluate_plot_cached(
    plot: &Plot,
    env: &Environment,
    limits: &PlotLimits,
    cache: &mut TraceCache,
) -> Result<EvaluatedPlot, PlotError> {
    evaluate(plot, env, limits, Some(cache))
}

fn evaluate(
    plot: &Plot,
    env: &Environment,
    limits: &PlotLimits,
    mut cache: Option<&mut TraceCache>,
) -> Result<EvaluatedPlot, PlotError> {
    validate_plot_config(plot, limits)?;
    match plot.kind {
        PlotKind::Contour => {
            let (contour, x_axis, y_axis) =
                crate::contour::evaluate_contour_plot(plot, env, limits)?;
            return Ok(EvaluatedPlot {
                kind: plot.kind,
                title: plot.title.clone(),
                x_axes: vec![x_axis],
                y_axes: vec![y_axis],
                traces: Vec::new(),
                markers: Vec::new(),
                gridlines: plot.gridlines.clone(),
                background: plot.background.clone(),
                legend: plot.legend.clone(),
                contour: Some(contour),
                plot3d: None,
            });
        }
        PlotKind::Plot3D => {
            let evaluated = crate::plot3d::evaluate_plot3d(plot, env, limits)?;
            let x_axis = evaluated.x_axis.clone();
            let y_axis = evaluated.y_axis.clone();
            return Ok(EvaluatedPlot {
                kind: plot.kind,
                title: plot.title.clone(),
                x_axes: vec![x_axis],
                y_axes: vec![y_axis],
                traces: Vec::new(),
                markers: Vec::new(),
                gridlines: plot.gridlines.clone(),
                background: plot.background.clone(),
                legend: plot.legend.clone(),
                contour: None,
                plot3d: Some(evaluated),
            });
        }
        PlotKind::Xy | PlotKind::Polar => {}
    }
    let mut budget = EvalBudget::new(limits.max_eval_calls);

    let mut x_units = Vec::with_capacity(plot.x_axes.len());
    for spec in &plot.x_axes {
        x_units.push(axis_unit_info(spec)?);
    }
    let mut y_units = Vec::with_capacity(plot.y_axes.len());
    for spec in &plot.y_axes {
        y_units.push(axis_unit_info(spec)?);
    }

    if plot.kind == PlotKind::Polar {
        for (index, unit) in x_units.iter().enumerate() {
            if let Some(info) = unit
                && !info.dim.is_dimensionless()
            {
                return Err(PlotError::DimensionMismatch {
                    trace: usize::MAX,
                    axis: "x",
                    axis_index: index,
                    expected: Dimension::DIMENSIONLESS,
                    found: info.dim,
                });
            }
        }
    }

    let mut raw_traces = Vec::with_capacity(plot.traces.len());
    let mut total_points = 0usize;
    for (index, trace) in plot.traces.iter().enumerate() {
        if trace.x_axis >= plot.x_axes.len() {
            return Err(PlotError::AxisOutOfBounds {
                trace: index,
                axis: "x",
                index: trace.x_axis,
                count: plot.x_axes.len(),
            });
        }
        if trace.y_axis >= plot.y_axes.len() {
            return Err(PlotError::AxisOutOfBounds {
                trace: index,
                axis: "y",
                index: trace.y_axis,
                count: plot.y_axes.len(),
            });
        }
        if plot.kind == PlotKind::Polar && (trace.x_axis != 0 || trace.y_axis != 0) {
            return Err(PlotError::InvalidConfiguration(format!(
                "polar trace {index} must use primary axes (0, 0)"
            )));
        }
        let raw = match cache.as_deref_mut() {
            Some(cache) => cache.segments(plot, index, trace, env, limits, &mut budget)?,
            None => Arc::new(evaluate_trace_raw(
                plot,
                index,
                trace,
                env,
                limits,
                &mut budget,
            )?),
        };
        let count: usize = raw.segments.iter().map(Vec::len).sum();
        if count == 0 {
            return Err(PlotError::NoValidSamples { trace: index });
        }
        total_points = total_points.saturating_add(count);
        if total_points > limits.max_total_points {
            return Err(PlotError::LimitExceeded {
                what: "total points",
                limit: limits.max_total_points,
                requested: total_points,
            });
        }
        raw_traces.push(raw);
    }
    if let Some(cache) = cache {
        cache.traces.truncate(plot.traces.len());
    }

    let mut x_dims: Vec<Option<Dimension>> = x_units
        .iter()
        .map(|unit| unit.as_ref().map(|info| info.dim))
        .collect();
    let mut y_dims: Vec<Option<Dimension>> = y_units
        .iter()
        .map(|unit| unit.as_ref().map(|info| info.dim))
        .collect();

    if plot.kind == PlotKind::Polar {
        for dim in &mut x_dims {
            if dim.is_none() {
                *dim = Some(Dimension::DIMENSIONLESS);
            }
        }
    }

    for (index, trace) in plot.traces.iter().enumerate() {
        let segments = &raw_traces[index].segments;
        match plot.kind {
            PlotKind::Xy => {
                check_coordinate_dimensions(segments, index, "x", trace.x_axis, &mut x_dims, 0)?;
                check_coordinate_dimensions(segments, index, "y", trace.y_axis, &mut y_dims, 1)?;
            }
            PlotKind::Polar => {
                for segment in segments.iter() {
                    for point in segment {
                        if point.1.dim != Dimension::DIMENSIONLESS {
                            return Err(PlotError::DimensionMismatch {
                                trace: index,
                                axis: "theta",
                                axis_index: trace.x_axis,
                                expected: Dimension::DIMENSIONLESS,
                                found: point.1.dim,
                            });
                        }
                    }
                }
                check_coordinate_dimensions(segments, index, "r", trace.y_axis, &mut y_dims, 0)?;
            }
            PlotKind::Contour | PlotKind::Plot3D => {
                return Err(PlotError::InvalidConfiguration(
                    "contour and 3D plots do not evaluate 2D traces".to_string(),
                ));
            }
        }
    }

    let mut x_categories = vec![Categories::default(); plot.x_axes.len()];
    let mut y_categories = vec![Categories::default(); plot.y_axes.len()];
    let mut x_values: Vec<Vec<f64>> = vec![Vec::new(); plot.x_axes.len()];
    let mut y_values: Vec<Vec<f64>> = vec![Vec::new(); plot.y_axes.len()];
    let mut evaluated_traces = Vec::with_capacity(plot.traces.len());

    for (index, trace) in plot.traces.iter().enumerate() {
        let segments = &raw_traces[index].segments;
        let evaluated = match plot.kind {
            PlotKind::Xy => {
                let x_unit = x_units[trace.x_axis].as_ref();
                let y_unit = y_units[trace.y_axis].as_ref();
                let x_log = plot.x_axes[trace.x_axis].scale == AxisScale::Log10;
                let y_log = plot.y_axes[trace.y_axis].scale == AxisScale::Log10;
                let raw = &raw_traces[index];
                let x_places = x_categories[trace.x_axis].add(&raw.x_labels);
                let y_places = y_categories[trace.y_axis].add(&raw.y_labels);
                let place = |places: &[f64], value: Option<f64>| match places {
                    [] => value,
                    places => places.get(value? as usize).copied(),
                };
                let mut out_segments = Vec::new();
                for segment in segments.iter() {
                    let mut current = Vec::with_capacity(segment.len());
                    for (at, (x_raw, y_raw)) in segment.iter().enumerate() {
                        let x_disp = to_display(*x_raw, x_unit, index, "x", trace.x_axis)?;
                        let y_disp = to_display(*y_raw, y_unit, index, "y", trace.y_axis)?;
                        let mut x_disp = place(&x_places, x_disp);
                        let y_disp = place(&y_places, y_disp);
                        if trace.style == TraceStyle::Effects {
                            let side = if at == 0 {
                                -EFFECT_OFFSET
                            } else {
                                EFFECT_OFFSET
                            };
                            x_disp = x_disp.map(|x| x + side);
                        }
                        let valid = match (x_disp, y_disp) {
                            (Some(x), Some(y)) => (!x_log || x > 0.0) && (!y_log || y > 0.0),
                            _ => false,
                        };
                        if valid {
                            let (x, y) = (x_disp.unwrap_or(0.0), y_disp.unwrap_or(0.0));
                            current.push(PlotPoint { x, y });
                        } else if !current.is_empty() {
                            out_segments.push(std::mem::take(&mut current));
                        }
                    }
                    if !current.is_empty() {
                        out_segments.push(current);
                    }
                }
                let point_count: usize = out_segments.iter().map(Vec::len).sum();
                if point_count == 0 {
                    return Err(PlotError::NoValidSamples { trace: index });
                }
                x_values[trace.x_axis].extend(out_segments.iter().flatten().map(|point| point.x));
                let heights = &mut y_values[trace.y_axis];
                let is_curve = matches!(trace.style, TraceStyle::Lines | TraceStyle::Step);
                let steady = if y_log || !is_curve {
                    vec![]
                } else {
                    poles::away_from_poles(&out_segments)
                };
                if steady.iter().all(|points| points.is_empty()) {
                    heights.extend(out_segments.iter().flatten().map(|point| point.y));
                } else {
                    heights.extend(steady.into_iter().flatten().map(|point| point.y));
                }
                let across = if trace.style == TraceStyle::Bar {
                    (&mut y_values[trace.y_axis], &out_segments, false, y_log)
                } else {
                    (&mut x_values[trace.x_axis], &out_segments, true, x_log)
                };
                add_room_for_width(trace.style, across.0, across.1, across.2, across.3);
                if trace.style.starts_at_zero() {
                    let (values, log) = if trace.style == TraceStyle::Bar {
                        (&mut x_values[trace.x_axis], x_log)
                    } else {
                        (&mut y_values[trace.y_axis], y_log)
                    };
                    if !log {
                        values.push(0.0);
                    }
                }
                EvaluatedTrace {
                    name: trace_legend_label(plot.kind, trace),
                    style: trace.style,
                    line_style: trace.line_style,
                    thickness: trace.thickness,
                    symbol: trace.symbol,
                    symbol_size: trace.symbol_size,
                    color: trace.color,
                    x_axis: trace.x_axis,
                    y_axis: trace.y_axis,
                    segments: out_segments,
                    point_count,
                }
            }
            PlotKind::Contour | PlotKind::Plot3D => {
                return Err(PlotError::InvalidConfiguration(
                    "contour and 3D plots do not evaluate 2D traces".to_string(),
                ));
            }
            PlotKind::Polar => {
                let r_unit = y_units[trace.y_axis].as_ref();
                let r_log = plot.y_axes[trace.y_axis].scale == AxisScale::Log10;
                let mut out_segments = Vec::new();
                for segment in segments.iter() {
                    let mut current = Vec::with_capacity(segment.len());
                    for (r_raw, theta_raw) in segment {
                        let r_disp = to_display(*r_raw, r_unit, index, "r", trace.y_axis)?;
                        let Some(r) = r_disp else {
                            if !current.is_empty() {
                                out_segments.push(std::mem::take(&mut current));
                            }
                            continue;
                        };
                        if !theta_raw.value.is_finite() || (r_log && r <= 0.0) {
                            if !current.is_empty() {
                                out_segments.push(std::mem::take(&mut current));
                            }
                            continue;
                        }
                        let (x, y) = polar_to_cartesian(r, theta_raw.value);
                        if x.is_finite() && y.is_finite() {
                            current.push(PlotPoint { x, y });
                            y_values[trace.y_axis].push(r.abs());
                        } else if !current.is_empty() {
                            out_segments.push(std::mem::take(&mut current));
                        }
                    }
                    if !current.is_empty() {
                        out_segments.push(current);
                    }
                }
                let point_count: usize = out_segments.iter().map(Vec::len).sum();
                if point_count == 0 {
                    return Err(PlotError::NoValidSamples { trace: index });
                }
                EvaluatedTrace {
                    name: trace_legend_label(plot.kind, trace),
                    style: trace.style,
                    line_style: trace.line_style,
                    thickness: trace.thickness,
                    symbol: trace.symbol,
                    symbol_size: trace.symbol_size,
                    color: trace.color,
                    x_axis: trace.x_axis,
                    y_axis: trace.y_axis,
                    segments: out_segments,
                    point_count,
                }
            }
        };
        evaluated_traces.push(evaluated);
    }

    let has_effects = |axis: usize| {
        (plot.traces.iter()).any(|trace| trace.style == TraceStyle::Effects && trace.x_axis == axis)
    };
    let mut evaluated_markers = Vec::with_capacity(plot.markers.len());
    for (index, marker) in plot.markers.iter().enumerate() {
        if !marker.value.is_finite() {
            return Err(PlotError::InvalidMarker {
                index,
                message: "marker value must be finite".to_string(),
            });
        }
        let (axis_spec, axis_dim, axis_unit) = match plot.kind {
            PlotKind::Xy => match marker.orientation {
                MarkerOrientation::Horizontal => {
                    if marker.axis >= plot.y_axes.len() {
                        return Err(PlotError::InvalidMarker {
                            index,
                            message: format!(
                                "marker references y axis {}, but only {} exist",
                                marker.axis,
                                plot.y_axes.len()
                            ),
                        });
                    }
                    let dim = y_dims[marker.axis].unwrap_or(Dimension::DIMENSIONLESS);
                    (
                        &plot.y_axes[marker.axis],
                        dim,
                        y_units[marker.axis].as_ref(),
                    )
                }
                MarkerOrientation::Vertical => {
                    if marker.axis >= plot.x_axes.len() {
                        return Err(PlotError::InvalidMarker {
                            index,
                            message: format!(
                                "marker references x axis {}, but only {} exist",
                                marker.axis,
                                plot.x_axes.len()
                            ),
                        });
                    }
                    let dim = x_dims[marker.axis].unwrap_or(Dimension::DIMENSIONLESS);
                    (
                        &plot.x_axes[marker.axis],
                        dim,
                        x_units[marker.axis].as_ref(),
                    )
                }
            },
            PlotKind::Polar => {
                if marker.axis != 0 {
                    return Err(PlotError::InvalidMarker {
                        index,
                        message: "polar markers must use the primary axis".to_string(),
                    });
                }
                let dim = y_dims[0].unwrap_or(Dimension::DIMENSIONLESS);
                (&plot.y_axes[0], dim, y_units[0].as_ref())
            }
            PlotKind::Contour | PlotKind::Plot3D => {
                return Err(PlotError::InvalidConfiguration(
                    "markers are not supported on contour/3D plots".to_string(),
                ));
            }
        };
        let value = resolve_marker_value(index, marker, axis_spec, axis_dim, axis_unit)?;
        if axis_spec.scale == AxisScale::Log10 && value <= 0.0 {
            return Err(PlotError::InvalidMarker {
                index,
                message: "marker must be positive on a logarithmic axis".to_string(),
            });
        }
        if plot.kind == PlotKind::Polar {
            y_values[0].push(value.abs());
        } else {
            match marker.orientation {
                MarkerOrientation::Horizontal => y_values[marker.axis].push(value),
                MarkerOrientation::Vertical => x_values[marker.axis].push(value),
            }
        }
        evaluated_markers.push(EvaluatedMarker {
            orientation: marker.orientation,
            value,
            axis: marker.axis,
            label: marker.label.clone(),
            color: marker.color,
            line_style: marker.line_style,
            thickness: marker.thickness,
        });
    }

    let mut resolved_x = Vec::with_capacity(plot.x_axes.len());
    let mut resolved_y = Vec::with_capacity(plot.y_axes.len());
    match plot.kind {
        PlotKind::Xy => {
            for (index, spec) in plot.x_axes.iter().enumerate() {
                let categories = &x_categories[index].0;
                if !categories.is_empty() {
                    resolved_x.push(category_axis("x", spec, categories, has_effects(index))?);
                    continue;
                }
                let dim = x_dims[index].unwrap_or(Dimension::DIMENSIONLESS);
                resolved_x.push(resolve_axis(
                    "x",
                    spec,
                    dim,
                    &x_values[index],
                    limits,
                    None,
                    AutoLimits::Rounded,
                )?);
            }
            for (index, spec) in plot.y_axes.iter().enumerate() {
                let categories = &y_categories[index].0;
                if !categories.is_empty() {
                    resolved_y.push(category_axis("y", spec, categories, false)?);
                    continue;
                }
                let dim = y_dims[index].unwrap_or(Dimension::DIMENSIONLESS);
                resolved_y.push(resolve_axis(
                    "y",
                    spec,
                    dim,
                    &y_values[index],
                    limits,
                    None,
                    AutoLimits::Rounded,
                )?);
            }
        }
        PlotKind::Polar => {
            for (index, spec) in plot.x_axes.iter().enumerate() {
                let angular_suffix = match spec.unit.as_deref().map(str::trim) {
                    Some("deg" | "°") => Some("°"),
                    _ => None,
                };
                let full_turn = polar_full_turn(spec);
                let dim = x_dims[index].unwrap_or(Dimension::DIMENSIONLESS);
                let mut axis = resolve_axis(
                    "x",
                    spec,
                    dim,
                    &x_values[index],
                    limits,
                    Some((0.0, full_turn)),
                    AutoLimits::Padded,
                )?;
                if spec.tick_step.is_none() && spec.scale == AxisScale::Linear {
                    let step = polar_angular_step(axis.max - axis.min, full_turn);
                    let values = linear_ticks_with_step(
                        axis.min,
                        axis.max,
                        step,
                        limits.max_ticks_per_axis,
                    )?;
                    axis.ticks = values
                        .into_iter()
                        .map(|value| {
                            let mut label = format_tick_as(
                                value,
                                Some(step),
                                spec.tick_format,
                                spec.tick_decimals,
                            );
                            if let Some(suffix) = angular_suffix
                                && !label.ends_with(suffix)
                            {
                                label.push_str(suffix);
                            }
                            AxisTick { value, label }
                        })
                        .collect();
                } else if let Some(suffix) = angular_suffix {
                    for tick in &mut axis.ticks {
                        if !tick.label.ends_with(suffix) {
                            tick.label.push_str(suffix);
                        }
                    }
                }
                resolved_x.push(axis);
            }
            // Mathcad's radial axis uses 5 default ticks (4 intervals), unlike
            // the 11-tick (10-interval) Cartesian linear axes.
            let radial_limits = PlotLimits {
                target_ticks: limits.target_ticks.min(5),
                ..limits.clone()
            };
            for (index, spec) in plot.y_axes.iter().enumerate() {
                let dim = y_dims[index].unwrap_or(Dimension::DIMENSIONLESS);
                resolved_y.push(resolve_axis(
                    "r",
                    spec,
                    dim,
                    &y_values[index],
                    &radial_limits,
                    Some((0.0, 1.0)),
                    AutoLimits::FromZero,
                )?);
            }
        }
        PlotKind::Contour | PlotKind::Plot3D => {
            return Err(PlotError::InvalidConfiguration(
                "contour and 3D plots are dispatched before 2D axis resolution".to_string(),
            ));
        }
    }

    Ok(EvaluatedPlot {
        kind: plot.kind,
        title: plot.title.clone(),
        x_axes: resolved_x,
        y_axes: resolved_y,
        traces: evaluated_traces,
        markers: evaluated_markers,
        gridlines: plot.gridlines.clone(),
        background: plot.background.clone(),
        legend: plot.legend.clone(),
        contour: None,
        plot3d: None,
    })
}

fn trace_legend_label(kind: PlotKind, trace: &TraceSpec) -> Option<String> {
    if let Some(name) = trace
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        return Some(name.to_string());
    }
    let expression = match kind {
        PlotKind::Xy => trace.y_expr.as_deref().or(trace.x_expr.as_deref()),
        PlotKind::Polar => trace.r_expr.as_deref().or(trace.theta_expr.as_deref()),
        PlotKind::Contour | PlotKind::Plot3D => trace.data_expr.as_deref(),
    }?;
    let expression = expression.trim();
    (!expression.is_empty()).then(|| expression.to_string())
}

/// Standard Mathcad Prime angular tick interval: twelve 30-degree sectors
/// across a full turn, subdivided for partial angular ranges.
fn polar_angular_step(span: f64, full_turn: f64) -> f64 {
    let full_turn = if full_turn.is_finite() && full_turn > 0.0 {
        full_turn
    } else {
        TAU
    };
    let mut step = full_turn / 12.0;
    if span.is_finite() && span > 0.0 {
        while span / step > 12.0 + 1.0e-9 && step > full_turn / 3600.0 {
            step /= 2.0;
        }
        while span / step < 2.0 - 1.0e-9 && step > full_turn / 3600.0 {
            step /= 2.0;
        }
    }
    step
}

fn polar_full_turn(spec: &AxisSpec) -> f64 {
    match spec.unit.as_deref().and_then(lookup_unit_info) {
        Some(info) => {
            let factor = info.scale.scale_factor();
            if factor.is_finite() && factor > 0.0 {
                TAU / factor
            } else {
                TAU
            }
        }
        None => TAU,
    }
}

fn resolve_marker_value(
    index: usize,
    marker: &MarkerSpec,
    axis_spec: &AxisSpec,
    axis_dim: Dimension,
    axis_unit: Option<&UnitInfo>,
) -> Result<f64, PlotError> {
    let value = if let Some(symbol) = &marker.unit {
        let info = lookup_unit_info(symbol).ok_or_else(|| PlotError::UnknownUnit {
            unit: symbol.clone(),
        })?;
        if info.dim != axis_dim {
            return Err(PlotError::IncompatibleUnit {
                unit: symbol.clone(),
                expected: axis_dim,
                found: info.dim,
            });
        }
        let si = info.scale.to_si(marker.value);
        if !si.is_finite() {
            return Err(PlotError::InvalidMarker {
                index,
                message: "marker unit conversion produced a non-finite value".to_string(),
            });
        }
        match axis_unit {
            Some(unit) => unit.scale.from_si(si),
            None => si,
        }
    } else {
        let _ = axis_spec;
        marker.value
    };
    if !value.is_finite() {
        return Err(PlotError::InvalidMarker {
            index,
            message: "marker value is not finite after conversion".to_string(),
        });
    }
    Ok(value)
}

fn check_coordinate_dimensions(
    segments: &[Vec<(Scalar, Scalar)>],
    trace: usize,
    axis: &'static str,
    axis_index: usize,
    dims: &mut [Option<Dimension>],
    component: usize,
) -> Result<(), PlotError> {
    for segment in segments {
        for point in segment {
            let scalar = if component == 0 { point.0 } else { point.1 };
            match dims[axis_index] {
                Some(expected) => {
                    if scalar.dim != expected {
                        return Err(PlotError::DimensionMismatch {
                            trace,
                            axis,
                            axis_index,
                            expected,
                            found: scalar.dim,
                        });
                    }
                }
                None => dims[axis_index] = Some(scalar.dim),
            }
        }
    }
    Ok(())
}

fn to_display(
    scalar: Scalar,
    unit: Option<&UnitInfo>,
    trace: usize,
    axis: &'static str,
    axis_index: usize,
) -> Result<Option<f64>, PlotError> {
    if !scalar.value.is_finite() {
        return Ok(None);
    }
    match unit {
        Some(info) => {
            if scalar.dim != info.dim {
                return Err(PlotError::DimensionMismatch {
                    trace,
                    axis,
                    axis_index,
                    expected: info.dim,
                    found: scalar.dim,
                });
            }
            let value = info.scale.from_si(scalar.value);
            if value.is_finite() {
                Ok(Some(value))
            } else {
                Ok(None)
            }
        }
        None => Ok(Some(scalar.value)),
    }
}

/// How limits that are not set follow from the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoLimits {
    /// A little space around the data.
    Padded,
    /// From zero to a little above the data, for radii.
    FromZero,
    /// Outwards to the next tick.
    Rounded,
}

/// Automatic limits of a linear axis on the ticks around `min..max`.
fn rounded_range(
    axis: &'static str,
    spec: &AxisSpec,
    min: f64,
    max: f64,
    limits: &PlotLimits,
) -> Result<(f64, f64), PlotError> {
    // Values that differ only by rounding errors are one value.
    let flat = (max - min) <= 1.0e-12 * min.abs().max(max.abs());
    let (min, max) = if flat {
        let middle = min + (max - min) * 0.5;
        auto_range_for_axis(axis, middle, middle, 0.0, AxisScale::Linear)?
    } else {
        (min, max)
    };
    let (from, to) = (spec.min.unwrap_or(min), spec.max.unwrap_or(max));
    if !(from.is_finite() && to.is_finite()) || from >= to {
        return Ok((min, max));
    }
    let step = spec
        .tick_step
        .filter(|step| step.is_finite() && *step > 0.0)
        .unwrap_or_else(|| nice_linear_step(to - from, limits.target_ticks));
    // Sampling can miss a peak by a hair; that is no reason for another step.
    let slack = 1.0e-3;
    let low = ((min / step) + slack).floor() * step;
    let high = ((max / step) - slack).ceil() * step;
    if low.is_finite() && high.is_finite() && low < high {
        Ok((low, high))
    } else {
        Ok((min, max))
    }
}

pub(crate) fn resolve_axis(
    axis: &'static str,
    spec: &AxisSpec,
    dimension: Dimension,
    values: &[f64],
    limits: &PlotLimits,
    default_range: Option<(f64, f64)>,
    auto_limits: AutoLimits,
) -> Result<ResolvedAxis, PlotError> {
    let unit = axis_unit_info(spec)?;
    let scale = spec.scale;
    let mut data: Vec<f64> = values
        .iter()
        .copied()
        .filter(|value| value.is_finite())
        .collect();
    if scale == AxisScale::Log10 {
        data.retain(|value| *value > 0.0);
    }
    let zero_floor = auto_limits == AutoLimits::FromZero;
    let data_min = data.iter().copied().reduce(f64::min);
    let data_max = data.iter().copied().reduce(f64::max);

    let (auto_min, auto_max) = match (data_min, data_max) {
        (Some(_), Some(max)) if zero_floor && scale == AxisScale::Linear => {
            let (_, hi) = auto_range_for_axis(axis, 0.0, max, limits.auto_range_padding, scale)?;
            (0.0, hi)
        }
        (Some(min), Some(max))
            if auto_limits == AutoLimits::Rounded && scale == AxisScale::Linear =>
        {
            rounded_range(axis, spec, min, max, limits)?
        }
        (Some(min), Some(max)) => {
            auto_range_for_axis(axis, min, max, limits.auto_range_padding, scale)?
        }
        _ => default_range.unwrap_or(match scale {
            AxisScale::Linear => (0.0, 1.0),
            AxisScale::Log10 => (1.0, 10.0),
        }),
    };

    let mut min = spec.min.unwrap_or(auto_min);
    let max = spec.max.unwrap_or(auto_max);
    if !min.is_finite() || !max.is_finite() {
        return Err(PlotError::InvalidRange { axis, min, max });
    }
    if zero_floor && spec.min.is_none() && scale == AxisScale::Linear {
        min = min.max(0.0);
    }
    if scale == AxisScale::Log10 && (min <= 0.0 || max <= 0.0) {
        return Err(PlotError::InvalidLogRange { axis, min, max });
    }
    if min >= max {
        return Err(PlotError::InvalidRange { axis, min, max });
    }
    if let Some(value) = spec.min
        && !value.is_finite()
    {
        return Err(PlotError::InvalidRange { axis, min, max });
    }
    if let Some(value) = spec.max
        && !value.is_finite()
    {
        return Err(PlotError::InvalidRange { axis, min, max });
    }

    let ticks = if let Some(step) = spec.tick_step {
        let ticks = linear_ticks_with_step(min, max, step, limits.max_ticks_per_axis)?;
        ticks
            .into_iter()
            .map(|value| AxisTick {
                value,
                label: format_tick_as(value, Some(step), spec.tick_format, spec.tick_decimals),
            })
            .collect()
    } else {
        match scale {
            AxisScale::Linear => {
                let step = nice_linear_step(max - min, limits.target_ticks);
                let ticks = linear_ticks_with_step(min, max, step, limits.max_ticks_per_axis)?;
                ticks
                    .into_iter()
                    .map(|value| AxisTick {
                        value,
                        label: format_tick_as(
                            value,
                            Some(step),
                            spec.tick_format,
                            spec.tick_decimals,
                        ),
                    })
                    .collect()
            }
            AxisScale::Log10 => {
                let ticks = log10_ticks(min, max);
                if ticks.len() > limits.max_ticks_per_axis {
                    return Err(PlotError::LimitExceeded {
                        what: "ticks per axis",
                        limit: limits.max_ticks_per_axis,
                        requested: ticks.len(),
                    });
                }
                ticks
                    .into_iter()
                    .map(|value| AxisTick {
                        value,
                        label: format_tick_as(value, None, spec.tick_format, spec.tick_decimals),
                    })
                    .collect()
            }
        }
    };

    Ok(ResolvedAxis {
        spec: spec.clone(),
        dimension,
        unit: unit.map(|info| info.symbol),
        min,
        max,
        ticks,
        categories: Vec::new(),
    })
}

/// How far apart both ends of an effect are drawn from their x value.
pub(crate) const EFFECT_OFFSET: f64 = 0.25;

/// Widen the values of an axis by half a column on both sides, so that the
/// first and the last column are not cut off.
fn add_room_for_width(
    style: TraceStyle,
    values: &mut Vec<f64>,
    segments: &[Vec<PlotPoint>],
    along_x: bool,
    log: bool,
) {
    if !matches!(
        style,
        TraceStyle::Column | TraceStyle::Bar | TraceStyle::Box | TraceStyle::Stem
    ) || log
    {
        return;
    }
    let mut places: Vec<f64> = segments
        .iter()
        .flatten()
        .map(|point| if along_x { point.x } else { point.y })
        .collect();
    places.sort_by(f64::total_cmp);
    let gap = places
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|gap| *gap > 0.0)
        .reduce(f64::min);
    if let (Some(gap), Some(first), Some(last)) = (gap, places.first(), places.last()) {
        values.push(first - gap * 0.5);
        values.push(last + gap * 0.5);
    }
}

/// Axis with a text at each of its values.
fn category_axis(
    axis: &'static str,
    spec: &AxisSpec,
    categories: &[String],
    has_effects: bool,
) -> Result<ResolvedAxis, PlotError> {
    let min = spec.min.unwrap_or(-0.5);
    let max = spec.max.unwrap_or(categories.len() as f64 - 0.5);
    if !min.is_finite() || !max.is_finite() || min >= max {
        return Err(PlotError::InvalidRange { axis, min, max });
    }
    let mut ticks = Vec::with_capacity(categories.len());
    for (index, label) in categories.iter().enumerate() {
        let mut push = |value: f64, label: &str| {
            if (min..=max).contains(&value) {
                let label = label.to_string();
                ticks.push(AxisTick { value, label });
            }
        };
        let at = index as f64;
        if has_effects {
            push(at - EFFECT_OFFSET, "(−)");
        }
        push(at, label);
        if has_effects {
            push(at + EFFECT_OFFSET, "(+)");
        }
    }
    Ok(ResolvedAxis {
        spec: AxisSpec {
            scale: AxisScale::Linear,
            ..spec.clone()
        },
        dimension: Dimension::DIMENSIONLESS,
        unit: None,
        min,
        max,
        ticks,
        categories: categories.to_vec(),
    })
}

fn axis_unit_info(spec: &AxisSpec) -> Result<Option<UnitInfo>, PlotError> {
    match &spec.unit {
        Some(symbol) => lookup_unit_info(symbol)
            .map(Some)
            .ok_or_else(|| PlotError::UnknownUnit {
                unit: symbol.clone(),
            }),
        None => Ok(None),
    }
}

fn validate_plot_config(plot: &Plot, limits: &PlotLimits) -> Result<(), PlotError> {
    if plot.x_axes.is_empty() || plot.x_axes.len() > 2 {
        return Err(PlotError::InvalidConfiguration(format!(
            "plot must have one or two x axes, got {}",
            plot.x_axes.len()
        )));
    }
    if plot.y_axes.is_empty() || plot.y_axes.len() > 2 {
        return Err(PlotError::InvalidConfiguration(format!(
            "plot must have one or two y axes, got {}",
            plot.y_axes.len()
        )));
    }
    if plot.traces.len() > limits.max_traces {
        return Err(PlotError::LimitExceeded {
            what: "traces",
            limit: limits.max_traces,
            requested: plot.traces.len(),
        });
    }
    let sampling = &limits.sampling;
    if sampling.initial_intervals == 0 {
        return Err(PlotError::InvalidConfiguration(
            "sampling.initial_intervals must be at least 1".to_string(),
        ));
    }
    if sampling.max_points == 0 {
        return Err(PlotError::InvalidConfiguration(
            "sampling.max_points must be at least 1".to_string(),
        ));
    }
    if !sampling.tolerance.is_finite() || sampling.tolerance <= 0.0 {
        return Err(PlotError::InvalidConfiguration(
            "sampling.tolerance must be finite and positive".to_string(),
        ));
    }
    if !sampling.discontinuity_factor.is_finite() || sampling.discontinuity_factor <= 0.0 {
        return Err(PlotError::InvalidConfiguration(
            "sampling.discontinuity_factor must be finite and positive".to_string(),
        ));
    }
    if sampling.max_depth > limits.max_refinement_depth {
        return Err(PlotError::LimitExceeded {
            what: "refinement depth",
            limit: limits.max_refinement_depth,
            requested: sampling.max_depth,
        });
    }
    if sampling.max_points > limits.max_points_per_trace {
        return Err(PlotError::LimitExceeded {
            what: "points per trace",
            limit: limits.max_points_per_trace,
            requested: sampling.max_points,
        });
    }
    let initial_points = sampling.initial_intervals.saturating_add(1);
    if initial_points > sampling.max_points {
        return Err(PlotError::LimitExceeded {
            what: "initial sample points",
            limit: sampling.max_points,
            requested: initial_points,
        });
    }
    if limits.max_eval_calls == 0 {
        return Err(PlotError::InvalidConfiguration(
            "max_eval_calls must be at least 1".to_string(),
        ));
    }
    if limits.target_ticks < 2 {
        return Err(PlotError::InvalidConfiguration(
            "target_ticks must be at least 2".to_string(),
        ));
    }
    if limits.max_ticks_per_axis == 0 {
        return Err(PlotError::InvalidConfiguration(
            "max_ticks_per_axis must be at least 1".to_string(),
        ));
    }
    if !limits.auto_range_padding.is_finite() || limits.auto_range_padding < 0.0 {
        return Err(PlotError::InvalidConfiguration(
            "auto_range_padding must be finite and non-negative".to_string(),
        ));
    }
    for (index, trace) in plot.traces.iter().enumerate() {
        if !trace.thickness.is_finite() || trace.thickness <= 0.0 {
            return Err(PlotError::InvalidConfiguration(format!(
                "trace {} thickness must be finite and positive",
                index + 1
            )));
        }
        if !trace.symbol_size.is_finite() || trace.symbol_size <= 0.0 {
            return Err(PlotError::InvalidConfiguration(format!(
                "trace {} symbol_size must be finite and positive",
                index + 1
            )));
        }
    }
    for (index, marker) in plot.markers.iter().enumerate() {
        if !marker.thickness.is_finite() || marker.thickness <= 0.0 {
            return Err(PlotError::InvalidConfiguration(format!(
                "marker {index} thickness must be finite and positive"
            )));
        }
    }
    Ok(())
}

/// Raw samples split at gaps.
type RawSegments = Vec<Vec<(Scalar, Scalar)>>;

/// Raw samples of one trace.
#[derive(Debug, Clone)]
struct RawTrace {
    segments: RawSegments,
    /// Texts plotted along x or y. The samples hold their numbers, from 0.
    x_labels: Vec<String>,
    y_labels: Vec<String>,
}

/// These types read several values for each point from a matrix.
fn reads_columns(style: TraceStyle) -> bool {
    matches!(
        style,
        TraceStyle::Error | TraceStyle::Box | TraceStyle::Effects
    )
}

/// Texts along one axis, collected from all its traces.
#[derive(Debug, Clone, Default)]
struct Categories(Vec<String>);

impl Categories {
    /// Add the texts of one trace. Returns the position of each on the axis.
    fn add(&mut self, labels: &[String]) -> Vec<f64> {
        let mut used = vec![false; self.0.len()];
        let mut positions = Vec::with_capacity(labels.len());
        for label in labels {
            // A text that occurs twice in one trace has two places.
            let known =
                (self.0.iter().zip(&used)).position(|(known, used)| known == label && !used);
            let at = known.unwrap_or_else(|| {
                self.0.push(label.clone());
                used.push(false);
                self.0.len() - 1
            });
            used[at] = true;
            positions.push(at as f64);
        }
        positions
    }
}

/// Samples of each trace of one plot, kept between evaluations.
///
/// Holds the latest samples only, so its size is bounded by the plot itself.
#[derive(Debug, Clone, Default)]
pub struct TraceCache {
    traces: Vec<Option<CachedTrace>>,
}

#[derive(Debug, Clone)]
struct CachedTrace {
    kind: PlotKind,
    /// Sampled trace; only its expressions, parameter, and domain matter.
    trace: TraceSpec,
    x_axis: AxisSpec,
    sampling: SamplingConfig,
    bindings: Bindings,
    /// Evaluation calls the samples cost, still charged to the plot budget.
    cost: usize,
    raw: Arc<RawTrace>,
}

impl CachedTrace {
    fn samples_same(&self, plot: &Plot, trace: &TraceSpec, limits: &PlotLimits) -> bool {
        let old = &self.trace;
        self.kind == plot.kind
            && old.x_expr == trace.x_expr
            && old.y_expr == trace.y_expr
            && old.r_expr == trace.r_expr
            && old.theta_expr == trace.theta_expr
            && old.parameter == trace.parameter
            && old.domain == trace.domain
            && old.points == trace.points
            && (old.style == trace.style
                || !reads_columns(old.style) && !reads_columns(trace.style))
            && self.x_axis == plot.x_axes[trace.x_axis]
            && self.sampling == limits.sampling
    }
}

impl TraceCache {
    fn segments(
        &mut self,
        plot: &Plot,
        index: usize,
        trace: &TraceSpec,
        env: &Environment,
        limits: &PlotLimits,
        budget: &mut EvalBudget,
    ) -> Result<Arc<RawTrace>, PlotError> {
        if self.traces.len() <= index {
            self.traces.resize(index + 1, None);
        }
        let slot = &mut self.traces[index];
        let sources = [
            &trace.x_expr,
            &trace.y_expr,
            &trace.r_expr,
            &trace.theta_expr,
        ];
        let bindings = Bindings::of_sources(sources.into_iter().flatten().map(String::as_str), env);
        if let (Some(cached), Some(bindings)) = (&*slot, &bindings)
            && cached.bindings == *bindings
            && cached.samples_same(plot, trace, limits)
            && budget.used.saturating_add(cached.cost) <= budget.max
        {
            budget.used += cached.cost;
            return Ok(Arc::clone(&cached.raw));
        }
        *slot = None;
        let used = budget.used;
        let raw = Arc::new(evaluate_trace_raw(plot, index, trace, env, limits, budget)?);
        *slot = bindings.map(|bindings| CachedTrace {
            kind: plot.kind,
            trace: trace.clone(),
            x_axis: plot.x_axes[trace.x_axis].clone(),
            sampling: limits.sampling.clone(),
            bindings,
            cost: budget.used - used,
            raw: Arc::clone(&raw),
        });
        Ok(raw)
    }
}

#[derive(Debug, Clone, Copy)]
struct Scalar {
    value: f64,
    dim: Dimension,
}

struct EvalBudget {
    used: usize,
    max: usize,
}

impl EvalBudget {
    fn new(max: usize) -> Self {
        Self { used: 0, max }
    }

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

enum InputEval {
    Scalar(Scalar),
    Gap,
    Series(Vec<Option<Scalar>>),
    /// Texts, plotted at 0, 1, 2 and so on.
    Labels(Vec<String>),
    /// Rows of a matrix with several columns.
    Table(Vec<Vec<Option<Scalar>>>),
    Undefined(String),
}

fn value_to_scalar_opt(
    value: &Value,
    trace: usize,
    context: &'static str,
) -> Result<Option<Scalar>, PlotError> {
    match value {
        Value::Number(Number::Real(x)) => {
            if x.is_finite() {
                Ok(Some(Scalar {
                    value: *x,
                    dim: Dimension::DIMENSIONLESS,
                }))
            } else {
                Ok(None)
            }
        }
        Value::Number(Number::Complex(_)) => Ok(None),
        Value::Quantity(quantity) => match quantity.value {
            Number::Real(x) if x.is_finite() => Ok(Some(Scalar {
                value: x,
                dim: quantity.dim,
            })),
            _ => Ok(None),
        },
        Value::Bool(_) | Value::String(_) => Err(PlotError::NonScalar { trace, context }),
        Value::Vector(_) | Value::Matrix(_) | Value::Range(_) | Value::Function(_) => {
            Err(PlotError::NonScalar { trace, context })
        }
        Value::Error(err) => Err(PlotError::Evaluation {
            context: format!("trace {} {context}", trace.saturating_add(1)),
            message: err.to_string(),
        }),
        // Missing data leaves a gap.
        Value::Undefined => Ok(None),
    }
}

fn input_from_value(
    value: &Value,
    trace: usize,
    context: &'static str,
    max_points: usize,
    budget: &mut EvalBudget,
) -> Result<InputEval, PlotError> {
    match value {
        Value::Vector(items)
            if items.iter().all(|item| matches!(item, Value::String(_)))
                && items.len() <= max_points =>
        {
            // An empty text keeps no place on the axis.
            let texts = items.iter().filter_map(|item| match item {
                Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            });
            Ok(InputEval::Labels(texts.collect()))
        }
        // One column is a vector.
        Value::Matrix(matrix) if matrix.cols == 1 => {
            let column = Value::Vector(matrix.data.clone());
            input_from_value(&column, trace, context, max_points, budget)
        }
        Value::Matrix(matrix) if matrix.data.len() <= max_points => {
            let mut rows = Vec::with_capacity(matrix.rows);
            for row in matrix.data.chunks(matrix.cols) {
                let mut cells = Vec::with_capacity(matrix.cols);
                for cell in row {
                    budget.tick()?;
                    cells.push(value_to_scalar_opt(cell, trace, context)?);
                }
                rows.push(cells);
            }
            Ok(InputEval::Table(rows))
        }
        Value::Matrix(matrix) => Err(PlotError::LimitExceeded {
            what: "points per trace",
            limit: max_points,
            requested: matrix.data.len(),
        }),
        Value::Vector(items) => {
            if items.len() > max_points {
                return Err(PlotError::LimitExceeded {
                    what: "points per trace",
                    limit: max_points,
                    requested: items.len(),
                });
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                budget.tick()?;
                out.push(value_to_scalar_opt(item, trace, context)?);
            }
            Ok(InputEval::Series(out))
        }
        Value::Range(range) => {
            let len = range.len();
            if len > max_points {
                return Err(PlotError::LimitExceeded {
                    what: "points per trace",
                    limit: max_points,
                    requested: len,
                });
            }
            let mut out = Vec::with_capacity(len);
            for index in 0..len {
                budget.tick()?;
                let item = range.element(index).map_err(|err| PlotError::Evaluation {
                    context: format!("trace {} {context}", trace.saturating_add(1)),
                    message: err.to_string(),
                })?;
                out.push(value_to_scalar_opt(&item, trace, context)?);
            }
            Ok(InputEval::Series(out))
        }
        _ => match value_to_scalar_opt(value, trace, context)? {
            Some(scalar) => Ok(InputEval::Scalar(scalar)),
            None => Ok(InputEval::Gap),
        },
    }
}

fn eval_input(
    env: &Environment,
    expr: &Expr,
    trace: usize,
    context: &'static str,
    max_points: usize,
    budget: &mut EvalBudget,
) -> Result<InputEval, PlotError> {
    budget.tick()?;
    match env.eval(expr) {
        Ok(value) => input_from_value(&value, trace, context, max_points, budget),
        Err(ValueError::UndefinedVariable(name)) => Ok(InputEval::Undefined(name)),
        Err(err) if is_domain_error(&err) => Ok(InputEval::Gap),
        Err(err) => Err(PlotError::Evaluation {
            context: format!("trace {} {context}", trace.saturating_add(1)),
            message: err.to_string(),
        }),
    }
}

fn is_domain_error(err: &ValueError) -> bool {
    matches!(
        err,
        ValueError::DivisionByZero | ValueError::NonFiniteResult | ValueError::InvalidArgument(_)
    )
}

fn scalar_to_value(
    scalar: Scalar,
    trace: usize,
    context: &'static str,
) -> Result<Value, PlotError> {
    let number = Number::real(scalar.value).map_err(|err| PlotError::Evaluation {
        context: format!("trace {} {context}", trace.saturating_add(1)),
        message: err.to_string(),
    })?;
    Value::quantity(number, scalar.dim, None).map_err(|err| PlotError::Evaluation {
        context: format!("trace {} {context}", trace.saturating_add(1)),
        message: err.to_string(),
    })
}

fn eval_scalar_expr(
    env: &Environment,
    expr: &Expr,
    trace: usize,
    context: &'static str,
    budget: &mut EvalBudget,
) -> Result<Option<Scalar>, PlotError> {
    budget.tick()?;
    match env.eval(expr) {
        Ok(value) => value_to_scalar_opt(&value, trace, context),
        Err(err) if is_domain_error(&err) => Ok(None),
        Err(err) => Err(PlotError::Evaluation {
            context: format!("trace {} {context}", trace.saturating_add(1)),
            message: err.to_string(),
        }),
    }
}

fn eval_against_series(
    env: &Environment,
    expr: &Expr,
    series: &[Option<Scalar>],
    parameter: &str,
    trace: usize,
    context: &'static str,
    budget: &mut EvalBudget,
) -> Result<Vec<Option<Scalar>>, PlotError> {
    let mut local = env.clone();
    let mut out = Vec::with_capacity(series.len());
    for item in series {
        let Some(scalar) = item else {
            out.push(None);
            continue;
        };
        let bound = scalar_to_value(*scalar, trace, context)?;
        local.define(parameter.to_string(), bound);
        out.push(eval_scalar_expr(&local, expr, trace, context, budget)?);
    }
    Ok(out)
}

/// A coordinate for each point, or `None` where one has no value.
type PointList = Vec<(Option<Scalar>, Option<Scalar>)>;

/// One point for each value of the range variables in two expressions, in one
/// list for each value of the outer ranges. `None` without a range variable.
fn points_over_ranges(
    env: &Environment,
    exprs: [&Expr; 2],
    trace: usize,
    contexts: [&'static str; 2],
    max_points: usize,
    budget: &mut EvalBudget,
) -> Result<Option<Vec<PointList>>, PlotError> {
    let mut ranges: Vec<(&str, &RangeValue)> = Vec::new();
    // The ranges of the first expression run fastest.
    for expr in [exprs[1], exprs[0]] {
        for name in expr.mentioned_names() {
            if let Some(Value::Range(range)) = env.get(name) {
                ranges.retain(|(known, _)| *known != name);
                ranges.push((name, range));
            }
        }
    }
    let Some((_, inner)) = ranges.last() else {
        return Ok(None);
    };
    let inner = inner.len();
    let total = ranges.iter().fold(1_usize, |total, (_, range)| {
        total.saturating_mul(range.len())
    });
    if total > max_points {
        return Err(PlotError::LimitExceeded {
            what: "points per trace",
            limit: max_points,
            requested: total,
        });
    }
    let mut local = env.clone();
    let mut lists = vec![PointList::new(); total / inner.max(1)];
    for point in 0..total {
        let mut rest = point;
        for (name, range) in ranges.iter().rev() {
            let value = range
                .element(rest % range.len())
                .map_err(|err| PlotError::Evaluation {
                    context: format!("trace {} {name}", trace.saturating_add(1)),
                    message: err.to_string(),
                })?;
            rest /= range.len();
            local.define((*name).to_string(), value);
        }
        let first = eval_scalar_expr(&local, exprs[0], trace, contexts[0], budget)?;
        let second = eval_scalar_expr(&local, exprs[1], trace, contexts[1], budget)?;
        lists[point / inner].push((first, second));
    }
    Ok(Some(lists))
}

/// Points for an expression without an `x`: over its range variable, or over
/// the indices of a vector. `None` for anything else.
fn without_x(
    env: &Environment,
    y_expr: &Expr,
    trace: usize,
    max_points: usize,
    budget: &mut EvalBudget,
) -> Result<Option<RawSegments>, PlotError> {
    let is_range = |name: &&str| matches!(env.get(name), Some(Value::Range(_)));
    if let Some(name) = y_expr.mentioned_names().into_iter().find(is_range) {
        let x_expr = Expr::Ident(name.to_string());
        let exprs = [&x_expr, y_expr];
        let lists = points_over_ranges(env, exprs, trace, ["x", "y"], max_points, budget)?;
        return lists.map(|lists| segments_of(lists, trace)).transpose();
    }
    if y_expr
        .mentioned_names()
        .into_iter()
        .any(|name| env.get(name).is_none())
    {
        return Ok(None);
    }
    let Ok(InputEval::Series(ys)) = eval_input(env, y_expr, trace, "y", max_points, budget) else {
        return Ok(None);
    };
    let index = |at: usize| {
        Some(Scalar {
            value: env.origin() as f64 + at as f64,
            dim: Dimension::DIMENSIONLESS,
        })
    };
    let xs: Vec<_> = (0..ys.len()).map(index).collect();
    pair_series(&xs, &ys, trace).map(Some)
}

/// The variable of an expression next to data: the one of the trace, or the
/// usual name. Another name without a value is a mistake.
fn free_variable(
    trace: &TraceSpec,
    index: usize,
    undefined: String,
    usual: &[&str],
) -> Result<String, PlotError> {
    match &trace.parameter {
        Some(parameter) => Ok(parameter.clone()),
        None if undefined.is_empty() => Ok(usual[0].to_string()),
        None if usual.contains(&undefined.as_str()) => Ok(undefined),
        None => Err(PlotError::Evaluation {
            context: format!("trace {}", index.saturating_add(1)),
            message: ValueError::UndefinedVariable(undefined).to_string(),
        }),
    }
}

/// Segments of points, with a gap where a coordinate has no value.
fn segments_of(lists: Vec<PointList>, trace: usize) -> Result<RawSegments, PlotError> {
    let mut segments = Vec::new();
    for list in lists {
        let (xs, ys): (Vec<_>, Vec<_>) = list.into_iter().unzip();
        match pair_series(&xs, &ys, trace) {
            Ok(found) => segments.extend(found),
            Err(PlotError::NoValidSamples { .. }) => {}
            Err(error) => return Err(error),
        }
    }
    if segments.is_empty() {
        return Err(PlotError::NoValidSamples { trace });
    }
    Ok(segments)
}

fn pair_series(
    xs: &[Option<Scalar>],
    ys: &[Option<Scalar>],
    trace: usize,
) -> Result<Vec<Vec<(Scalar, Scalar)>>, PlotError> {
    if xs.len() != ys.len() {
        return Err(PlotError::ShapeMismatch {
            trace,
            x_len: xs.len(),
            y_len: ys.len(),
        });
    }
    let mut segments = Vec::new();
    let mut current = Vec::new();
    for (x, y) in xs.iter().zip(ys.iter()) {
        match (x, y) {
            (Some(x), Some(y)) => current.push((*x, *y)),
            _ => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    if segments.is_empty() {
        return Err(PlotError::NoValidSamples { trace });
    }
    Ok(segments)
}

fn broadcast_pair(
    scalar: Option<Scalar>,
    series: &[Option<Scalar>],
    scalar_is_first: bool,
    trace: usize,
) -> Result<Vec<Vec<(Scalar, Scalar)>>, PlotError> {
    let Some(scalar) = scalar else {
        return Err(PlotError::NoValidSamples { trace });
    };
    let mut segments = Vec::new();
    let mut current = Vec::new();
    for item in series {
        match item {
            Some(other) => {
                if scalar_is_first {
                    current.push((scalar, *other));
                } else {
                    current.push((*other, scalar));
                }
            }
            None => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    if segments.is_empty() {
        return Err(PlotError::NoValidSamples { trace });
    }
    Ok(segments)
}

fn single_point(
    x: Option<Scalar>,
    y: Option<Scalar>,
    trace: usize,
) -> Result<Vec<Vec<(Scalar, Scalar)>>, PlotError> {
    match (x, y) {
        (Some(x), Some(y)) => Ok(vec![vec![(x, y)]]),
        _ => Err(PlotError::NoValidSamples { trace }),
    }
}

fn domain_bounds(
    domain: &TraceDomain,
    trace: usize,
) -> Result<Option<(String, f64, f64)>, PlotError> {
    match domain {
        TraceDomain::Auto => Ok(None),
        TraceDomain::Range { min, max } => {
            if !min.is_finite() || !max.is_finite() || min >= max {
                return Err(PlotError::InvalidDomain {
                    trace,
                    min: *min,
                    max: *max,
                });
            }
            Ok(Some((String::new(), *min, *max)))
        }
        TraceDomain::Parameter { name, min, max } => {
            if !min.is_finite() || !max.is_finite() || min >= max {
                return Err(PlotError::InvalidDomain {
                    trace,
                    min: *min,
                    max: *max,
                });
            }
            Ok(Some((name.clone(), *min, *max)))
        }
    }
}

/// Number the texts of an input, so that they can be plotted like numbers.
fn take_labels(input: InputEval) -> (InputEval, Vec<String>) {
    match input {
        InputEval::Labels(labels) => {
            let places = (0..labels.len()).map(|index| {
                Some(Scalar {
                    value: index as f64,
                    dim: Dimension::DIMENSIONLESS,
                })
            });
            (InputEval::Series(places.collect()), labels)
        }
        other => (other, Vec::new()),
    }
}

/// Columns of plain or tabular data; `None` for a function.
fn data_columns(input: &InputEval) -> Option<Vec<Vec<Option<Scalar>>>> {
    match input {
        InputEval::Scalar(scalar) => Some(vec![vec![Some(*scalar)]]),
        InputEval::Series(series) => Some(vec![series.clone()]),
        InputEval::Table(rows) => {
            let columns = rows.first().map_or(0, Vec::len);
            Some(
                (0..columns)
                    .map(|column| rows.iter().map(|row| row[column]).collect())
                    .collect(),
            )
        }
        InputEval::Gap | InputEval::Labels(_) | InputEval::Undefined(_) => None,
    }
}

/// Segments of a trace whose data is a matrix or whose type reads several
/// values for each point. `None` leaves the data to the ordinary traces.
fn table_segments(
    style: TraceStyle,
    x: &InputEval,
    y: &InputEval,
    trace: usize,
) -> Result<Option<RawSegments>, PlotError> {
    let is_table = |input: &InputEval| matches!(input, InputEval::Table(_));
    if !(is_table(x) || is_table(y) || reads_columns(style)) {
        return Ok(None);
    }
    let (Some(xs), Some(ys)) = (data_columns(x), data_columns(y)) else {
        return if reads_columns(style) {
            Err(PlotError::TooFewValues { trace, style })
        } else {
            Err(PlotError::NonScalar {
                trace,
                context: if is_table(x) { "x" } else { "y" },
            })
        };
    };
    let same_length = |x: &[Option<Scalar>], y_len: usize| {
        if x.len() == y_len {
            Ok(())
        } else {
            Err(PlotError::ShapeMismatch {
                trace,
                x_len: x.len(),
                y_len,
            })
        }
    };
    if !reads_columns(style) {
        // One line for each column; the last column of the shorter side is
        // used again.
        let mut segments = Vec::new();
        for index in 0..xs.len().max(ys.len()) {
            let (x, y) = (&xs[index.min(xs.len() - 1)], &ys[index.min(ys.len() - 1)]);
            same_length(x, y.len())?;
            if x.iter().zip(y).any(|(x, y)| x.is_some() && y.is_some()) {
                segments.extend(pair_series(x, y, trace)?);
            }
        }
        return Ok(Some(segments));
    }
    let x = &xs[0];
    let too_few = || PlotError::TooFewValues { trace, style };
    // The values that belong to one x.
    let groups: Vec<Vec<Option<Scalar>>> = match (style, y) {
        // A single box may also be written as a vector.
        (TraceStyle::Box, InputEval::Series(values)) if x.len() == 1 => vec![values.clone()],
        (TraceStyle::Box, _) => (0..ys[0].len())
            .map(|row| ys.iter().map(|column| column[row]).collect())
            .collect(),
        _ => match ys.as_slice() {
            [first, second] => first
                .iter()
                .zip(second)
                .map(|(a, b)| vec![*a, *b])
                .collect(),
            _ => return Err(too_few()),
        },
    };
    same_length(x, groups.len())?;
    let least = if style == TraceStyle::Box { 5 } else { 2 };
    let segments: RawSegments = (x.iter().zip(groups))
        .filter_map(|(x, values)| {
            let x = (*x)?;
            let segment: Vec<_> = values.into_iter().flatten().map(|y| (x, y)).collect();
            (segment.len() >= least).then_some(segment)
        })
        .collect();
    if segments.is_empty() {
        return Err(too_few());
    }
    Ok(Some(segments))
}

fn evaluate_trace_raw(
    plot: &Plot,
    index: usize,
    trace: &TraceSpec,
    env: &Environment,
    limits: &PlotLimits,
    budget: &mut EvalBudget,
) -> Result<RawTrace, PlotError> {
    let mut labels = (Vec::new(), Vec::new());
    let segments = match plot.kind {
        PlotKind::Xy => evaluate_xy_trace_raw(plot, index, trace, env, limits, budget, &mut labels),
        PlotKind::Polar => evaluate_polar_trace_raw(plot, index, trace, env, limits, budget),
        PlotKind::Contour | PlotKind::Plot3D => Err(PlotError::InvalidConfiguration(
            "contour and 3D plots do not evaluate 2D traces".to_string(),
        )),
    }?;
    Ok(RawTrace {
        segments,
        x_labels: labels.0,
        y_labels: labels.1,
    })
}

fn evaluate_xy_trace_raw(
    plot: &Plot,
    index: usize,
    trace: &TraceSpec,
    env: &Environment,
    limits: &PlotLimits,
    budget: &mut EvalBudget,
    labels: &mut (Vec<String>, Vec<String>),
) -> Result<Vec<Vec<(Scalar, Scalar)>>, PlotError> {
    let max_points = limits.max_points_per_trace;
    match (&trace.x_expr, &trace.y_expr) {
        (None, None) => Err(PlotError::MissingExpression {
            trace: index,
            expected: "y_expr",
        }),
        (None, Some(y_source)) => {
            let y_expr = parse_expression(y_source)?;
            if let Some(segments) = without_x(env, &y_expr, index, max_points, budget)? {
                return Ok(segments);
            }
            let axis = &plot.x_axes[trace.x_axis];
            let (param_name, min, max) = function_domain(axis, trace, index)?;
            let unit = axis_unit_info(axis)?;
            let x_dim = unit
                .as_ref()
                .map_or(Dimension::DIMENSIONLESS, |info| info.dim);
            let start = min;
            let end = max;
            if axis.scale == AxisScale::Log10 && (start <= 0.0 || end <= 0.0) {
                return Err(PlotError::InvalidLogRange {
                    axis: "x",
                    min: start,
                    max: end,
                });
            }
            let eval_params = AdaptiveParams::new(limits, trace)?;
            let (env, [y_expr]) = specialize([&y_expr], env, &[&param_name]);
            let exprs = [&y_expr];
            adaptive_sample(
                start,
                end,
                &eval_params,
                &env,
                &exprs,
                budget,
                |local, budget, t_display| {
                    let x_si = match &unit {
                        Some(info) => info.scale.to_si(t_display),
                        None => t_display,
                    };
                    if !x_si.is_finite() {
                        return Ok(None);
                    }
                    let x_scalar = Scalar {
                        value: x_si,
                        dim: x_dim,
                    };
                    let bound = scalar_to_value(x_scalar, index, "x parameter")?;
                    local.define(param_name.clone(), bound);
                    let y = eval_scalar_expr(local, &y_expr, index, "y", budget)?;
                    Ok(y.map(|y| (x_scalar, y)))
                },
            )
        }
        (Some(x_source), None) => {
            let _ = x_source;
            Err(PlotError::MissingExpression {
                trace: index,
                expected: "y_expr",
            })
        }
        (Some(x_source), Some(y_source)) => {
            let x_expr = parse_expression(x_source)?;
            let y_expr = parse_expression(y_source)?;
            let x_result = eval_input(env, &x_expr, index, "x", max_points, budget);
            let y_result = eval_input(env, &y_expr, index, "y", max_points, budget);
            // Data that fits together goes first; anything else with a range
            // variable has one point for each of its values.
            let is_data = |input: &Result<InputEval, PlotError>| matches!(input, Ok(input) if !matches!(input, InputEval::Undefined(_)));
            if !(is_data(&x_result) && is_data(&y_result)) {
                let exprs = [&x_expr, &y_expr];
                let lists = points_over_ranges(env, exprs, index, ["x", "y"], max_points, budget)?;
                if let Some(lists) = lists {
                    return segments_of(lists, index);
                }
            }
            match (x_result, y_result) {
                (Ok(x_input), Ok(y_input)) => {
                    let (x_input, x_labels) = take_labels(x_input);
                    let (y_input, y_labels) = take_labels(y_input);
                    *labels = (x_labels, y_labels);
                    if let Some(segments) = table_segments(trace.style, &x_input, &y_input, index)?
                    {
                        return Ok(segments);
                    }
                    match (x_input, y_input) {
                        (InputEval::Series(xs), InputEval::Series(ys)) => {
                            pair_series(&xs, &ys, index)
                        }
                        (InputEval::Series(xs), InputEval::Scalar(y)) => {
                            broadcast_pair(Some(y), &xs, false, index)
                        }
                        (InputEval::Series(_), InputEval::Gap) => {
                            Err(PlotError::NoValidSamples { trace: index })
                        }
                        (InputEval::Scalar(x), InputEval::Series(ys)) => {
                            broadcast_pair(Some(x), &ys, true, index)
                        }
                        (InputEval::Gap, InputEval::Series(_)) => {
                            Err(PlotError::NoValidSamples { trace: index })
                        }
                        (InputEval::Scalar(x), InputEval::Scalar(y)) => {
                            single_point(Some(x), Some(y), index)
                        }
                        (InputEval::Scalar(_), InputEval::Gap)
                        | (InputEval::Gap, InputEval::Scalar(_))
                        | (InputEval::Gap, InputEval::Gap) => {
                            Err(PlotError::NoValidSamples { trace: index })
                        }
                        (InputEval::Series(xs), InputEval::Undefined(undefined)) => {
                            let parameter = free_variable(trace, index, undefined, &["x"])?;
                            let ys = eval_against_series(
                                env, &y_expr, &xs, &parameter, index, "y", budget,
                            )?;
                            pair_series(&xs, &ys, index)
                        }
                        (InputEval::Undefined(undefined), InputEval::Series(ys)) => {
                            let parameter = free_variable(trace, index, undefined, &["x"])?;
                            let xs = eval_against_series(
                                env, &x_expr, &ys, &parameter, index, "x", budget,
                            )?;
                            pair_series(&xs, &ys, index)
                        }
                        (InputEval::Undefined(x_undef), InputEval::Undefined(y_undef)) => {
                            let parameter = trace.parameter.clone().unwrap_or_else(|| {
                                if !x_undef.is_empty() {
                                    x_undef
                                } else if !y_undef.is_empty() {
                                    y_undef
                                } else {
                                    "t".to_string()
                                }
                            });
                            parametric_sample(
                                env, &x_expr, &y_expr, &parameter, trace, index, limits, budget,
                            )
                        }
                        (InputEval::Scalar(_), InputEval::Undefined(undefined))
                        | (InputEval::Undefined(undefined), InputEval::Scalar(_))
                        | (InputEval::Gap, InputEval::Undefined(undefined))
                        | (InputEval::Undefined(undefined), InputEval::Gap) => {
                            let parameter = trace.parameter.clone().unwrap_or_else(|| {
                                if undefined.is_empty() {
                                    "t".to_string()
                                } else {
                                    undefined
                                }
                            });
                            parametric_sample(
                                env, &x_expr, &y_expr, &parameter, trace, index, limits, budget,
                            )
                        }
                        // Texts and tables were handled above.
                        (InputEval::Labels(_) | InputEval::Table(_), _)
                        | (_, InputEval::Labels(_) | InputEval::Table(_)) => {
                            Err(PlotError::NoValidSamples { trace: index })
                        }
                    }
                }
                (Ok(InputEval::Series(xs)), Err(y_err)) => {
                    let parameter = trace.parameter.clone().unwrap_or_else(|| "x".to_string());
                    match eval_against_series(env, &y_expr, &xs, &parameter, index, "y", budget) {
                        Ok(ys) => pair_series(&xs, &ys, index),
                        Err(_) => Err(y_err),
                    }
                }
                (Err(x_err), Ok(InputEval::Series(ys))) => {
                    let parameter = trace.parameter.clone().unwrap_or_else(|| "x".to_string());
                    match eval_against_series(env, &x_expr, &ys, &parameter, index, "x", budget) {
                        Ok(xs) => pair_series(&xs, &ys, index),
                        Err(_) => Err(x_err),
                    }
                }
                (Err(err), _) | (_, Err(err)) => Err(err),
            }
        }
    }
}

fn function_domain(
    axis: &AxisSpec,
    trace: &TraceSpec,
    trace_index: usize,
) -> Result<(String, f64, f64), PlotError> {
    if let Some((name, min, max)) = domain_bounds(&trace.domain, trace_index)? {
        let parameter = trace.parameter.clone().unwrap_or_else(|| {
            if name.is_empty() {
                "x".to_string()
            } else {
                name
            }
        });
        return Ok((parameter, min, max));
    }
    match (axis.min, axis.max) {
        (Some(min), Some(max)) => {
            if !min.is_finite() || !max.is_finite() || min >= max {
                return Err(PlotError::InvalidDomain {
                    trace: trace_index,
                    min,
                    max,
                });
            }
            let parameter = trace.parameter.clone().unwrap_or_else(|| "x".to_string());
            Ok((parameter, min, max))
        }
        _ => Err(PlotError::MissingDomain { trace: trace_index }),
    }
}

fn parametric_domain(
    trace: &TraceSpec,
    trace_index: usize,
    default_parameter: &str,
) -> Result<(String, f64, f64), PlotError> {
    match domain_bounds(&trace.domain, trace_index)? {
        Some((name, min, max)) => {
            let parameter = if !name.is_empty() {
                name
            } else {
                trace
                    .parameter
                    .clone()
                    .unwrap_or_else(|| default_parameter.to_string())
            };
            Ok((parameter, min, max))
        }
        None => {
            let parameter = trace
                .parameter
                .clone()
                .unwrap_or_else(|| default_parameter.to_string());
            Ok((parameter, 0.0, TAU))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn parametric_sample(
    env: &Environment,
    x_expr: &Expr,
    y_expr: &Expr,
    parameter: &str,
    trace: &TraceSpec,
    trace_index: usize,
    limits: &PlotLimits,
    budget: &mut EvalBudget,
) -> Result<Vec<Vec<(Scalar, Scalar)>>, PlotError> {
    let (domain_parameter, min, max) = parametric_domain(trace, trace_index, parameter)?;
    let param_name = trace
        .parameter
        .clone()
        .or({
            if domain_parameter.is_empty() {
                None
            } else {
                Some(domain_parameter)
            }
        })
        .unwrap_or_else(|| parameter.to_string());
    let eval_params = AdaptiveParams::new(limits, trace)?;
    let (env, [x_expr, y_expr]) = specialize([x_expr, y_expr], env, &[&param_name]);
    let (x_expr, y_expr) = (&x_expr, &y_expr);
    let exprs = [x_expr, y_expr];
    adaptive_sample(
        min,
        max,
        &eval_params,
        &env,
        &exprs,
        budget,
        |local, budget, t| {
            let bound = scalar_to_value(
                Scalar {
                    value: t,
                    dim: Dimension::DIMENSIONLESS,
                },
                trace_index,
                "parameter",
            )?;
            local.define(param_name.clone(), bound);
            let x = eval_scalar_expr(local, x_expr, trace_index, "x", budget)?;
            let y = eval_scalar_expr(local, y_expr, trace_index, "y", budget)?;
            match (x, y) {
                (Some(x), Some(y)) => Ok(Some((x, y))),
                _ => Ok(None),
            }
        },
    )
}

fn evaluate_polar_trace_raw(
    plot: &Plot,
    index: usize,
    trace: &TraceSpec,
    env: &Environment,
    limits: &PlotLimits,
    budget: &mut EvalBudget,
) -> Result<Vec<Vec<(Scalar, Scalar)>>, PlotError> {
    let max_points = limits.max_points_per_trace;
    match (&trace.r_expr, &trace.theta_expr) {
        (None, _) => Err(PlotError::MissingExpression {
            trace: index,
            expected: "r_expr",
        }),
        (Some(r_source), None) => {
            let r_expr = parse_expression(r_source)?;
            let axis = &plot.x_axes[trace.x_axis];
            let (param_name, start, end) = polar_theta_domain(axis, trace, index)?;
            let eval_params = AdaptiveParams::new(limits, trace)?;
            let (env, [r_expr]) = specialize([&r_expr], env, &[&param_name, "theta", "θ"]);
            let exprs = [&r_expr];
            adaptive_sample(
                start,
                end,
                &eval_params,
                &env,
                &exprs,
                budget,
                |local, budget, theta| {
                    let theta_scalar = Scalar {
                        value: theta,
                        dim: Dimension::DIMENSIONLESS,
                    };
                    let bound = scalar_to_value(theta_scalar, index, "theta")?;
                    bind_polar_theta_alias(local, &param_name, &bound);
                    let r = eval_scalar_expr(local, &r_expr, index, "r", budget)?;
                    Ok(r.map(|r| (r, theta_scalar)))
                },
            )
        }
        (Some(r_source), Some(theta_source)) => {
            let r_expr = parse_expression(r_source)?;
            let theta_expr = parse_expression(theta_source)?;
            let r_result = eval_input(env, &r_expr, index, "r", max_points, budget);
            let theta_result = eval_input(env, &theta_expr, index, "theta", max_points, budget);
            if r_result.is_err() || theta_result.is_err() {
                let exprs = [&r_expr, &theta_expr];
                let lists =
                    points_over_ranges(env, exprs, index, ["r", "theta"], max_points, budget)?;
                if let Some(lists) = lists {
                    return segments_of(lists, index);
                }
            }
            match (r_result, theta_result) {
                (Ok(r_input), Ok(theta_input)) => match (r_input, theta_input) {
                    (InputEval::Labels(_) | InputEval::Table(_), _) => Err(PlotError::NonScalar {
                        trace: index,
                        context: "r",
                    }),
                    (_, InputEval::Labels(_) | InputEval::Table(_)) => Err(PlotError::NonScalar {
                        trace: index,
                        context: "theta",
                    }),
                    (InputEval::Series(rs), InputEval::Series(ts)) => pair_series(&rs, &ts, index),
                    (InputEval::Series(rs), InputEval::Scalar(t)) => {
                        broadcast_pair(Some(t), &rs, false, index)
                    }
                    (InputEval::Series(_), InputEval::Gap)
                    | (InputEval::Gap, InputEval::Series(_)) => {
                        Err(PlotError::NoValidSamples { trace: index })
                    }
                    (InputEval::Scalar(r), InputEval::Series(ts)) => {
                        broadcast_pair(Some(r), &ts, true, index)
                    }
                    (InputEval::Scalar(r), InputEval::Scalar(t)) => {
                        single_point(Some(r), Some(t), index)
                    }
                    (InputEval::Scalar(_), InputEval::Gap)
                    | (InputEval::Gap, InputEval::Scalar(_))
                    | (InputEval::Gap, InputEval::Gap) => {
                        Err(PlotError::NoValidSamples { trace: index })
                    }
                    (InputEval::Undefined(undefined), InputEval::Series(ts)) => {
                        let parameter = free_variable(trace, index, undefined, &["theta", "θ"])?;
                        let rs =
                            eval_against_series(env, &r_expr, &ts, &parameter, index, "r", budget)?;
                        pair_series(&rs, &ts, index)
                    }
                    (InputEval::Series(rs), InputEval::Undefined(undefined)) => {
                        let parameter = free_variable(trace, index, undefined, &["theta", "θ"])?;
                        let ts = eval_against_series(
                            env,
                            &theta_expr,
                            &rs,
                            &parameter,
                            index,
                            "theta",
                            budget,
                        )?;
                        pair_series(&rs, &ts, index)
                    }
                    (InputEval::Undefined(r_undef), InputEval::Undefined(t_undef)) => {
                        let parameter = trace.parameter.clone().unwrap_or_else(|| {
                            if !r_undef.is_empty() {
                                r_undef
                            } else if !t_undef.is_empty() {
                                t_undef
                            } else {
                                "theta".to_string()
                            }
                        });
                        parametric_polar_sample(
                            env,
                            &r_expr,
                            &theta_expr,
                            &parameter,
                            trace,
                            index,
                            limits,
                            budget,
                        )
                    }
                    (InputEval::Scalar(_), InputEval::Undefined(undefined))
                    | (InputEval::Undefined(undefined), InputEval::Scalar(_))
                    | (InputEval::Gap, InputEval::Undefined(undefined))
                    | (InputEval::Undefined(undefined), InputEval::Gap) => {
                        let parameter = trace.parameter.clone().unwrap_or_else(|| {
                            if undefined.is_empty() {
                                "theta".to_string()
                            } else {
                                undefined
                            }
                        });
                        parametric_polar_sample(
                            env,
                            &r_expr,
                            &theta_expr,
                            &parameter,
                            trace,
                            index,
                            limits,
                            budget,
                        )
                    }
                },
                (Err(r_err), Ok(InputEval::Series(ts))) => {
                    let parameter = trace
                        .parameter
                        .clone()
                        .unwrap_or_else(|| "theta".to_string());
                    match eval_against_series(env, &r_expr, &ts, &parameter, index, "r", budget) {
                        Ok(rs) => pair_series(&rs, &ts, index),
                        Err(_) => Err(r_err),
                    }
                }
                (Ok(InputEval::Series(rs)), Err(theta_err)) => {
                    let parameter = trace
                        .parameter
                        .clone()
                        .unwrap_or_else(|| "theta".to_string());
                    match eval_against_series(
                        env,
                        &theta_expr,
                        &rs,
                        &parameter,
                        index,
                        "theta",
                        budget,
                    ) {
                        Ok(ts) => pair_series(&rs, &ts, index),
                        Err(_) => Err(theta_err),
                    }
                }
                (Err(err), _) | (_, Err(err)) => Err(err),
            }
        }
    }
}

/// Bind a polar trace's angle parameter under both the ASCII keyword
/// `theta` and the Mathcad-style Greek letter `θ` so either spelling works
/// in polar expressions.
fn bind_polar_theta_alias(local: &mut Environment, param_name: &str, bound: &Value) {
    local.define(param_name.to_string(), bound.clone());
    match param_name {
        "theta" => {
            if param_name != "θ" {
                local.define("θ".to_string(), bound.clone());
            }
        }
        "θ" => {
            local.define("theta".to_string(), bound.clone());
        }
        _ => {}
    }
}

fn polar_theta_domain(
    axis: &AxisSpec,
    trace: &TraceSpec,
    trace_index: usize,
) -> Result<(String, f64, f64), PlotError> {
    if let Some((name, min, max)) = domain_bounds(&trace.domain, trace_index)? {
        let parameter = trace.parameter.clone().unwrap_or_else(|| {
            if name.is_empty() {
                "theta".to_string()
            } else {
                name
            }
        });
        return Ok((parameter, min, max));
    }
    let parameter = trace
        .parameter
        .clone()
        .unwrap_or_else(|| "theta".to_string());
    if let (Some(min), Some(max)) = (axis.min, axis.max) {
        if !min.is_finite() || !max.is_finite() || min >= max {
            return Err(PlotError::InvalidDomain {
                trace: trace_index,
                min,
                max,
            });
        }
        let unit = axis_unit_info(axis)?;
        let (start, end) = match unit {
            Some(info) => (info.scale.to_si(min), info.scale.to_si(max)),
            None => (min, max),
        };
        return Ok((parameter, start, end));
    }
    Ok((parameter, 0.0, TAU))
}

#[allow(clippy::too_many_arguments)]
fn parametric_polar_sample(
    env: &Environment,
    r_expr: &Expr,
    theta_expr: &Expr,
    parameter: &str,
    trace: &TraceSpec,
    trace_index: usize,
    limits: &PlotLimits,
    budget: &mut EvalBudget,
) -> Result<Vec<Vec<(Scalar, Scalar)>>, PlotError> {
    let (domain_parameter, min, max) = parametric_domain(trace, trace_index, parameter)?;
    let param_name = trace
        .parameter
        .clone()
        .or({
            if domain_parameter.is_empty() {
                None
            } else {
                Some(domain_parameter)
            }
        })
        .unwrap_or_else(|| parameter.to_string());
    let eval_params = AdaptiveParams::new(limits, trace)?;
    let parameters = [&param_name, "theta", "θ"];
    let (env, [r_expr, theta_expr]) = specialize([r_expr, theta_expr], env, &parameters);
    let (r_expr, theta_expr) = (&r_expr, &theta_expr);
    let exprs = [r_expr, theta_expr];
    adaptive_sample(
        min,
        max,
        &eval_params,
        &env,
        &exprs,
        budget,
        |local, budget, t| {
            let bound = scalar_to_value(
                Scalar {
                    value: t,
                    dim: Dimension::DIMENSIONLESS,
                },
                trace_index,
                "parameter",
            )?;
            bind_polar_theta_alias(local, &param_name, &bound);
            let r = eval_scalar_expr(local, r_expr, trace_index, "r", budget)?;
            let theta = eval_scalar_expr(local, theta_expr, trace_index, "theta", budget)?;
            match (r, theta) {
                (Some(r), Some(theta)) => Ok(Some((r, theta))),
                _ => Ok(None),
            }
        },
    )
}

struct AdaptiveParams {
    initial_intervals: usize,
    max_points: usize,
    max_depth: usize,
    tolerance: f64,
    discontinuity_factor: f64,
}

impl AdaptiveParams {
    fn new(limits: &PlotLimits, trace: &TraceSpec) -> Result<Self, PlotError> {
        let sampling: &SamplingConfig = &limits.sampling;
        if let Some(points) = trace.points {
            // Exactly these points, evenly spaced.
            return Ok(Self {
                initial_intervals: points.clamp(2, sampling.max_points.max(2)) - 1,
                max_points: sampling.max_points,
                max_depth: 0,
                tolerance: sampling.tolerance,
                discontinuity_factor: sampling.discontinuity_factor,
            });
        }
        Ok(Self {
            initial_intervals: sampling.initial_intervals,
            max_points: sampling.max_points,
            max_depth: sampling.max_depth,
            tolerance: sampling.tolerance,
            discontinuity_factor: sampling.discontinuity_factor,
        })
    }
}

/// One plotted sample; `None` where the expression has no real value.
type Sample = Option<(Scalar, Scalar)>;

/// A refined point, or `None` for a gap.
type Event = Option<(Scalar, Scalar)>;

/// Recursive bisection of the intervals between initial samples.
struct Refiner<'a, F> {
    params: &'a AdaptiveParams,
    scale_x: f64,
    scale_y: f64,
    /// Points emitted so far, including the initial samples.
    emitted: usize,
    events: Vec<Event>,
    eval: F,
}

/// Positive finite spans scale errors; anything else leaves them absolute.
fn span_scale(min: f64, max: f64) -> f64 {
    let span = max - min;
    if min.is_finite() && max.is_finite() && span > 0.0 && span.is_finite() {
        span
    } else {
        1.0
    }
}

impl<F> Refiner<'_, F>
where
    F: FnMut(f64) -> Result<Sample, PlotError>,
{
    fn error_norm(&self, m: (Scalar, Scalar), a: (Scalar, Scalar), b: (Scalar, Scalar)) -> f64 {
        let mid_x = a.0.value + (b.0.value - a.0.value) * 0.5;
        let mid_y = a.1.value + (b.1.value - a.1.value) * 0.5;
        let dx = (m.0.value - mid_x).abs() / self.scale_x;
        let dy = (m.1.value - mid_y).abs() / self.scale_y;
        dx.max(dy)
    }

    fn jump_norm(&self, a: (Scalar, Scalar), b: (Scalar, Scalar)) -> f64 {
        let dx = (b.0.value - a.0.value).abs() / self.scale_x;
        let dy = (b.1.value - a.1.value).abs() / self.scale_y;
        dx.max(dy)
    }

    /// Whether the curve jumps between two neighbours: a jump stays when the
    /// interval gets smaller, while a steep but continuous piece levels out.
    fn is_jump(
        &mut self,
        mut a: (f64, (Scalar, Scalar)),
        mut b: (f64, (Scalar, Scalar)),
    ) -> Result<bool, PlotError> {
        let height = self.jump_norm(a.1, b.1);
        if height <= 2.0 * self.params.tolerance {
            return Ok(false);
        }
        for _ in 0..JUMP_BISECTIONS {
            let middle = a.0 + (b.0 - a.0) * 0.5;
            if middle <= a.0 || middle >= b.0 {
                break;
            }
            let Some(point) = (self.eval)(middle)? else {
                return Ok(true);
            };
            if self.jump_norm(a.1, point) > self.jump_norm(point, b.1) {
                b = (middle, point);
            } else {
                a = (middle, point);
            }
        }
        Ok(self.jump_norm(a.1, b.1) > 0.5 * height)
    }

    /// Append the points strictly between two samples to `events`.
    fn refine(
        &mut self,
        (t0, p0): (f64, Sample),
        (t1, p1): (f64, Sample),
        depth: usize,
    ) -> Result<(), PlotError> {
        if (p0.is_none() && p1.is_none()) || self.emitted >= self.params.max_points {
            return Ok(());
        }
        if depth >= self.params.max_depth {
            if let (Some(a), Some(b)) = (p0, p1)
                && self.is_jump((t0, a), (t1, b))?
            {
                self.events.push(None);
            }
            return Ok(());
        }
        let tm = t0 + (t1 - t0) * 0.5;
        let pm = (self.eval)(tm)?;
        let Some(m) = pm else {
            // Search for the edge of the gap on each valid side.
            if p0.is_some() {
                self.refine((t0, p0), (tm, None), depth + 1)?;
            }
            if p0.is_some() && p1.is_some() {
                self.events.push(None);
            }
            if p1.is_some() {
                self.refine((tm, None), (t1, p1), depth + 1)?;
            }
            return Ok(());
        };
        if let (Some(a), Some(b)) = (p0, p1) {
            let needed = self.error_norm(m, a, b) > self.params.tolerance
                || self.jump_norm(a, b) > self.params.discontinuity_factor;
            if !needed {
                return Ok(());
            }
        }
        self.refine((t0, p0), (tm, pm), depth + 1)?;
        if self.emitted < self.params.max_points {
            self.emitted += 1;
            self.events.push(pm);
        }
        self.refine((tm, pm), (t1, p1), depth + 1)
    }
}

/// Halvings that tell a jump from a steep piece of a continuous curve.
const JUMP_BISECTIONS: usize = 12;

/// Samples timed on the calling thread before considering worker threads.
const PROBE_SAMPLES: usize = 8;

/// Sample `start..=end` on a uniform grid and refine between grid points.
///
/// `sample` receives a scratch copy of `env`; `exprs` are the expressions it
/// evaluates.
fn adaptive_sample(
    start: f64,
    end: f64,
    params: &AdaptiveParams,
    env: &Environment,
    exprs: &[&Expr],
    budget: &mut EvalBudget,
    sample: impl Fn(&mut Environment, &mut EvalBudget, f64) -> Result<Sample, PlotError> + Sync,
) -> Result<RawSegments, PlotError> {
    if !start.is_finite() || !end.is_finite() || start >= end {
        return Err(PlotError::InvalidDomain {
            trace: 0,
            min: start,
            max: end,
        });
    }
    let intervals = params.initial_intervals;
    let initial_points = intervals.saturating_add(1);
    if intervals == 0 || initial_points > params.max_points {
        return Err(PlotError::LimitExceeded {
            what: "initial sample points",
            limit: params.max_points,
            requested: initial_points,
        });
    }
    let position = |index: usize| {
        if index == intervals {
            end
        } else {
            start + (end - start) * (index as f64) / (intervals as f64)
        }
    };
    let mut local = env.clone();
    let mut samples = Vec::with_capacity(initial_points);
    let probe = PROBE_SAMPLES.min(initial_points);
    let clock = Instant::now();
    for index in 0..probe {
        samples.push(sample(&mut local, budget, position(index))?);
    }
    // Refinement evaluates at least once per interval as well.
    let remaining = initial_points - probe + intervals;
    if parallel::is_worthwhile(parallel::TRACE_WORK, clock.elapsed(), probe, remaining)
        && !draws_random(exprs, env)
        && let Some(segments) =
            sample_in_parallel(&samples, &position, params, env, budget, &sample)
    {
        return Ok(segments);
    }
    for index in probe..initial_points {
        samples.push(sample(&mut local, budget, position(index))?);
    }
    let Some(spans) = SampleSpans::of(&samples) else {
        return Ok(Vec::new());
    };
    let mut refiner = Refiner {
        params,
        scale_x: spans.x,
        scale_y: spans.y,
        emitted: spans.valid,
        events: Vec::with_capacity(initial_points * 2),
        eval: |t| sample(&mut local, budget, t),
    };
    refiner.events.push(samples[0]);
    for index in 0..intervals {
        refiner.refine(
            (position(index), samples[index]),
            (position(index + 1), samples[index + 1]),
            0,
        )?;
        refiner.events.push(samples[index + 1]);
    }
    Ok(split_at_gaps(refiner.events))
}

/// Coordinate scales and number of valid initial samples.
struct SampleSpans {
    x: f64,
    y: f64,
    valid: usize,
}

/// Height scale of a curve without a few extreme samples: values beside a pole
/// would otherwise make the visible rest too coarse.
fn usual_scale(samples: &[Sample], whole: f64) -> f64 {
    let mut heights: Vec<f64> = (samples.iter().flatten()).map(|(_, y)| y.value).collect();
    heights.sort_by(f64::total_cmp);
    let skipped = heights.len() / 10;
    let usual = heights[heights.len() - 1 - skipped] - heights[skipped];
    // A narrow peak on a flat curve has hardly any usual height.
    (4.0 * usual).clamp(whole / 64.0, whole)
}

impl SampleSpans {
    /// `None` when no sample is valid.
    fn of(samples: &[Sample]) -> Option<Self> {
        let mut min = (f64::INFINITY, f64::INFINITY);
        let mut max = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut valid = 0;
        for (x, y) in samples.iter().flatten() {
            valid += 1;
            min = (min.0.min(x.value), min.1.min(y.value));
            max = (max.0.max(x.value), max.1.max(y.value));
        }
        (valid > 0).then(|| Self {
            x: span_scale(min.0, max.0),
            y: usual_scale(samples, span_scale(min.1, max.1)),
            valid,
        })
    }
}

/// Continue after the `probed` samples on worker threads.
///
/// Returns `None`, leaving `budget` untouched, when any sample fails or a
/// limit is reached: the sequential pass then reports exactly which one.
fn sample_in_parallel(
    probed: &[Sample],
    position: &(impl Fn(usize) -> f64 + Sync),
    params: &AdaptiveParams,
    env: &Environment,
    budget: &mut EvalBudget,
    sample: &(impl Fn(&mut Environment, &mut EvalBudget, f64) -> Result<Sample, PlotError> + Sync),
) -> Option<RawSegments> {
    let intervals = params.initial_intervals;
    let allowance = budget.max.saturating_sub(budget.used);
    let first = probed.len();
    let rest = parallel::map(intervals + 1 - first, env, |local, offset| {
        let mut budget = EvalBudget::new(allowance);
        let value = sample(local, &mut budget, position(first + offset))?;
        Ok::<_, PlotError>((value, budget.used))
    });
    let mut samples = probed.to_vec();
    let mut used = 0usize;
    for result in rest {
        let (value, calls) = result.ok()?;
        samples.push(value);
        used = used.saturating_add(calls);
    }
    let spans = SampleSpans::of(&samples)?;
    let refined = parallel::map(intervals, env, |local, index| {
        let mut budget = EvalBudget::new(allowance);
        let mut refiner = Refiner {
            params,
            scale_x: spans.x,
            scale_y: spans.y,
            emitted: spans.valid,
            events: Vec::new(),
            eval: |t| sample(local, &mut budget, t),
        };
        refiner.refine(
            (position(index), samples[index]),
            (position(index + 1), samples[index + 1]),
            0,
        )?;
        let (events, emitted) = (refiner.events, refiner.emitted - spans.valid);
        Ok::<_, PlotError>((events, emitted, budget.used))
    });
    let mut emitted = spans.valid;
    let mut events = Vec::with_capacity(samples.len() * 2);
    events.push(samples[0]);
    for (index, result) in refined.into_iter().enumerate() {
        let (interior, points, calls) = result.ok()?;
        emitted += points;
        used = used.saturating_add(calls);
        events.extend(interior);
        events.push(samples[index + 1]);
    }
    if emitted >= params.max_points || used > allowance {
        return None;
    }
    budget.used += used;
    Some(split_at_gaps(events))
}

fn split_at_gaps(events: Vec<Event>) -> RawSegments {
    let mut segments = Vec::new();
    let mut current = Vec::with_capacity(events.len());
    for event in events {
        match event {
            Some(point) => current.push(point),
            None => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}
