//! Deterministic layout and drawing primitives in document points.

use std::borrow::Cow;
use std::collections::HashSet;

use mathcrab_core::{Environment, lookup_unit_info};

use crate::error::PlotError;
use crate::eval::{
    EFFECT_OFFSET, EvaluatedPlot, EvaluatedTrace, ResolvedAxis, evaluate_plot_with_env,
};
use crate::geometry::{
    Point, PolygonPoints, Rect, TextMetrics, clip_polyline, clip_segment, measure_text,
    rects_overlap,
};
use crate::model::{
    AxisScale, AxisStyle, Color, LegendPosition, LineStyle, MarkerOrientation, Plot, PlotKind,
    PlotLimits, SymbolKind, TraceStyle,
};

/// Stroke description shared by lines, polylines, markers, and outlines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    /// Stroke color.
    pub color: Color,
    /// Stroke thickness in document points.
    pub thickness: f64,
    /// Dash style.
    pub line_style: LineStyle,
}

impl Stroke {
    /// Construct a stroke.
    pub const fn new(color: Color, thickness: f64, line_style: LineStyle) -> Self {
        Self {
            color,
            thickness,
            line_style,
        }
    }
}

/// Horizontal text anchor for [`PlotDrawOp::Text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextAnchor {
    /// Text starts at the anchor point.
    Start,
    /// Text is horizontally centered on the anchor point.
    #[default]
    Middle,
    /// Text ends at the anchor point.
    End,
}

/// Deterministic drawing operation emitted by the plot layout engine.
///
/// Coordinates are document points with the origin at the canvas top-left and
/// y growing downward, matching the rest of Mathcrab. Backends translate these
/// operations directly to screen or vector PDF drawing commands.
#[derive(Debug, Clone, PartialEq)]
pub enum PlotDrawOp {
    /// A clipped polyline with at least two points.
    Polyline {
        /// Points in document points, clipped to the plot area.
        points: Vec<Point>,
        /// Stroke style.
        stroke: Stroke,
    },
    /// A clipped point symbol centered inside the plot area.
    Point {
        /// Symbol center in document points.
        center: Point,
        /// Symbol shape.
        symbol: SymbolKind,
        /// Half-extent of the symbol in document points.
        size: f64,
        /// Symbol color.
        color: Color,
    },
    /// A clipped vertical bar.
    Bar {
        /// Bar rectangle intersected with the plot area.
        rect: Rect,
        /// Bar fill color.
        color: Color,
    },
    /// A clipped horizontal or vertical marker line.
    Marker {
        /// Clipped line start.
        from: Point,
        /// Clipped line end.
        to: Point,
        /// Stroke style.
        stroke: Stroke,
    },
    /// A straight line segment (axis, tick, gridline, or stem).
    Line {
        /// Start point.
        from: Point,
        /// End point.
        to: Point,
        /// Stroke style.
        stroke: Stroke,
    },
    /// A filled and/or stroked rectangle (background, frame, legend box).
    Rect {
        /// Rectangle geometry.
        rect: Rect,
        /// Optional fill color.
        fill: Option<Color>,
        /// Optional stroke.
        stroke: Option<Stroke>,
    },
    /// A filled and/or stroked polygon (contour band, 3D shaded triangle).
    Polygon {
        /// Polygon vertices in paint order.
        points: PolygonPoints,
        /// Interior fill color.
        fill: Color,
        /// Optional outline stroke.
        stroke: Option<Stroke>,
    },
    /// A text label anchored at its baseline.
    Text {
        /// Anchor point on the text baseline.
        position: Point,
        /// Text content.
        text: String,
        /// Text color.
        color: Color,
        /// Font size in document points.
        font_size: f64,
        /// Horizontal anchor.
        anchor: TextAnchor,
        /// Clockwise rotation in degrees around `position`.
        rotation_deg: f64,
    },
}

/// Canvas and metric options for deterministic plot layout.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotLayoutOptions {
    /// Canvas width in document points.
    pub width: f64,
    /// Canvas height in document points.
    pub height: f64,
    /// Outer margin in document points.
    pub outer_margin: f64,
    /// Additional left margin in document points reserved for external
    /// annotations such as axis expression labels.
    pub extra_left_margin: f64,
    /// Tick and axis label font size in document points.
    pub font_size: f64,
    /// Title font size in document points.
    pub title_font_size: f64,
    /// Tick mark length in document points.
    pub tick_length: f64,
    /// Gap between tick marks/labels and axis labels in document points.
    pub label_gap: f64,
    /// Axis and frame stroke width in document points.
    pub axis_line_width: f64,
    /// Bar width as a fraction of sample spacing.
    pub bar_width_ratio: f64,
}

impl Default for PlotLayoutOptions {
    fn default() -> Self {
        Self {
            width: 480.0,
            height: 320.0,
            outer_margin: 12.0,
            extra_left_margin: 0.0,
            font_size: 10.0,
            title_font_size: 14.0,
            tick_length: 4.0,
            label_gap: 4.0,
            axis_line_width: 1.0,
            bar_width_ratio: 0.8,
        }
    }
}

/// Result of laying out an evaluated plot.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotScene {
    /// Canvas width in document points.
    pub width: f64,
    /// Canvas height in document points.
    pub height: f64,
    /// Plot area rectangle in document points.
    pub plot_area: Rect,
    /// Deterministic drawing operations in paint order.
    pub ops: Vec<PlotDrawOp>,
}

impl PlotScene {
    /// Move the plot area and every drawing operation by `(dx, dy)` document
    /// points. The canvas size stays as it is.
    pub fn shift(&mut self, dx: f64, dy: f64) {
        let shift_rect =
            |rect: &mut Rect| *rect = Rect::new(rect.x + dx, rect.y + dy, rect.width, rect.height);
        shift_rect(&mut self.plot_area);
        let shift = |point: &mut Point| *point = Point::new(point.x + dx, point.y + dy);
        let mut corners = Vec::new();
        let mut ends = Vec::new();
        for op in &mut self.ops {
            match op {
                PlotDrawOp::Polyline { points, .. } => points.iter_mut().for_each(shift),
                PlotDrawOp::Polygon { points, .. } => {
                    corners.extend(points.iter().map(|p| Point::new(p.x + dx, p.y + dy)));
                    ends.push(corners.len());
                }
                PlotDrawOp::Point { center, .. } => shift(center),
                PlotDrawOp::Marker { from, to, .. } | PlotDrawOp::Line { from, to, .. } => {
                    shift(from);
                    shift(to);
                }
                PlotDrawOp::Bar { rect, .. } | PlotDrawOp::Rect { rect, .. } => shift_rect(rect),
                PlotDrawOp::Text { position, .. } => shift(position),
            }
        }
        let polygons = self.ops.iter_mut().filter_map(|op| match op {
            PlotDrawOp::Polygon { points, .. } => Some(points),
            _ => None,
        });
        for (points, shifted) in polygons.zip(PolygonPoints::split(corners, ends)) {
            *points = shifted;
        }
    }
}

/// Evaluate and lay out a plot with an empty environment.
pub fn render_plot_default(plot: &Plot) -> Result<PlotScene, PlotError> {
    let env = Environment::new();
    let limits = PlotLimits::default();
    let options = PlotLayoutOptions::default();
    render_plot(plot, &env, &options, &limits)
}

/// Evaluate a plot and lay it out into deterministic drawing operations.
pub fn render_plot(
    plot: &Plot,
    env: &Environment,
    options: &PlotLayoutOptions,
    limits: &PlotLimits,
) -> Result<PlotScene, PlotError> {
    let evaluated = evaluate_plot_with_env(plot, env, limits)?;
    layout_plot(&evaluated, options)
}

/// Lay out an already evaluated plot into deterministic drawing operations.
///
/// Operations are emitted in a stable paint order: background, gridlines,
/// axes/ticks/labels, markers, traces in trace order, legend, and title.
pub fn layout_plot(
    plot: &EvaluatedPlot,
    options: &PlotLayoutOptions,
) -> Result<PlotScene, PlotError> {
    validate_layout_options(options)?;
    match plot.kind {
        PlotKind::Contour => return crate::contour::layout_contour(plot, options),
        PlotKind::Plot3D => return crate::plot3d::layout_plot3d(plot, options),
        PlotKind::Xy | PlotKind::Polar => {}
    }
    let layout = compute_layout(plot, options)?;
    let mut ops = Vec::new();
    draw_background(plot, options, &mut ops);
    match plot.kind {
        PlotKind::Xy => {
            draw_grid_xy(plot, &layout, &mut ops);
            draw_axes_xy(plot, &layout, options, &mut ops);
        }
        PlotKind::Polar => {
            draw_grid_polar(plot, &layout, options, &mut ops);
            draw_axes_polar(plot, &layout, options, &mut ops);
        }
        PlotKind::Contour | PlotKind::Plot3D => {}
    }
    draw_markers(plot, &layout, options, &mut ops);
    draw_traces(plot, &layout, options, &mut ops);
    if plot.kind == PlotKind::Polar {
        draw_axes_polar_labels(plot, &layout, options, &mut ops);
    }
    draw_legend(plot, &layout, options, &mut ops);
    draw_title(plot, &layout, options, &mut ops);
    Ok(PlotScene {
        width: options.width,
        height: options.height,
        plot_area: layout.plot_area,
        ops,
    })
}

/// Fill the canvas, unless the page shows through.
pub(crate) fn draw_background(
    plot: &EvaluatedPlot,
    options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    if let Some(color) = plot.background.color {
        ops.push(PlotDrawOp::Rect {
            rect: Rect::new(0.0, 0.0, options.width, options.height),
            fill: Some(color),
            stroke: None,
        });
    }
}

pub(crate) struct LayoutInfo {
    pub(crate) plot_area: Rect,
    pub(crate) title_metrics: Option<TextMetrics>,
    pub(crate) title_baseline: f64,
    /// True when the contour color bar width was reserved on the right.
    pub(crate) colorbar_reserved: bool,
    /// Dedicated legend box below the X axis and tick labels, when the legend
    /// is visible with [`LegendPosition::Below`].
    pub(crate) legend_below: Option<Rect>,
}

/// Geometry shared by legend margin reservation and legend drawing.
pub(crate) struct LegendGeometry {
    pub(crate) font_size: f64,
    pub(crate) metrics: TextMetrics,
    pub(crate) row_height: f64,
    pub(crate) sample_width: f64,
    pub(crate) padding: f64,
    pub(crate) box_width: f64,
    pub(crate) box_height: f64,
    pub(crate) count: usize,
}

impl LegendGeometry {
    pub(crate) fn new(plot: &EvaluatedPlot, options: &PlotLayoutOptions) -> Option<Self> {
        if !plot.legend.visible {
            return None;
        }
        let entries: Vec<&str> = plot
            .traces
            .iter()
            .filter_map(|trace| trace.name.as_deref())
            .filter(|name| !name.is_empty())
            .collect();
        if entries.is_empty() {
            return None;
        }
        let font_size = if plot.legend.font_size.is_finite() && plot.legend.font_size > 0.0 {
            plot.legend.font_size
        } else {
            options.font_size
        };
        let metrics = measure_text("Ag", font_size);
        let row_height = metrics.height + 4.0;
        let sample_width = 18.0;
        let padding = 6.0;
        let text_width = entries
            .iter()
            .map(|name| measure_text(name, font_size).width)
            .fold(0.0, f64::max);
        let box_width = padding * 2.0 + sample_width + 6.0 + text_width;
        let box_height = padding * 2.0 + row_height * entries.len() as f64;
        Some(Self {
            font_size,
            metrics,
            row_height,
            sample_width,
            padding,
            box_width,
            box_height,
            count: entries.len(),
        })
    }
}

fn validate_layout_options(options: &PlotLayoutOptions) -> Result<(), PlotError> {
    let values = [
        ("width", options.width, true),
        ("height", options.height, true),
        ("outer_margin", options.outer_margin, false),
        ("extra_left_margin", options.extra_left_margin, false),
        ("font_size", options.font_size, true),
        ("title_font_size", options.title_font_size, true),
        ("tick_length", options.tick_length, false),
        ("label_gap", options.label_gap, false),
        ("axis_line_width", options.axis_line_width, true),
        ("bar_width_ratio", options.bar_width_ratio, true),
    ];
    for (name, value, positive) in values {
        if !value.is_finite() || value < 0.0 || (positive && value == 0.0) {
            return Err(PlotError::InvalidLayout(format!(
                "layout option {name} has invalid value {value}"
            )));
        }
    }
    if options.bar_width_ratio > 1.0 {
        return Err(PlotError::InvalidLayout(format!(
            "bar_width_ratio must be at most 1.0, got {}",
            options.bar_width_ratio
        )));
    }
    Ok(())
}

pub(crate) fn compute_layout(
    plot: &EvaluatedPlot,
    options: &PlotLayoutOptions,
) -> Result<LayoutInfo, PlotError> {
    let base_metrics = measure_text("0", options.font_size);
    let mut left = options.outer_margin + options.tick_length + options.label_gap;
    let mut right = options.outer_margin;
    let mut colorbar_reserved = plot.kind == PlotKind::Contour
        && plot
            .contour
            .as_ref()
            .is_some_and(|contour| contour.spec.show_colorbar && !contour.levels.is_empty());
    if colorbar_reserved {
        right += crate::contour::CONTOUR_COLORBAR_WIDTH;
    }
    let mut top = options.outer_margin;
    let mut bottom = options.outer_margin + options.tick_length + options.label_gap;

    let primary_x = plot.x_axes.first();
    let primary_y = plot.y_axes.first();
    let secondary_x = plot.x_axes.get(1);
    let secondary_y = plot.y_axes.get(1);

    let x_tick_height = if primary_x.is_some_and(shows_tick_values) {
        base_metrics.height
    } else {
        0.0
    };
    let y_tick_width = primary_y.map_or(0.0, |axis| max_tick_width(axis, options.font_size));
    let y_label_height = primary_y
        .and_then(|axis| axis.spec.label.as_ref())
        .filter(|label| !label.is_empty())
        .map_or(0.0, |label| measure_text(label, options.font_size).height);

    left += y_tick_width + y_label_height;
    if primary_y
        .and_then(|axis| axis.spec.label.as_ref())
        .is_some_and(|label| !label.is_empty())
    {
        left += options.label_gap;
    }
    left += options.extra_left_margin;

    bottom += x_tick_height;
    let x_label_height = primary_x
        .and_then(|axis| axis.spec.label.as_ref())
        .filter(|label| !label.is_empty())
        .map_or(0.0, |label| measure_text(label, options.font_size).height);
    if x_label_height > 0.0 {
        bottom += options.label_gap + x_label_height;
    }
    // Reserve a dedicated band below the tick labels and X-axis title for a
    // visible `Below` legend.  This keeps the legend off the axis line and
    // tick labels even on short plots.
    let bottom_without_legend = bottom;
    let legend_geometry = LegendGeometry::new(plot, options);
    let legend_below_reserve = legend_geometry
        .as_ref()
        .filter(|_| plot.legend.position == LegendPosition::Below)
        .map_or(0.0, |legend| legend.box_height + options.label_gap);
    bottom += legend_below_reserve;

    if let Some(axis) = secondary_y {
        let tick_width = max_tick_width(axis, options.font_size);
        let label_height = axis
            .spec
            .label
            .as_ref()
            .filter(|label| !label.is_empty())
            .map_or(0.0, |label| measure_text(label, options.font_size).height);
        right += options.tick_length + options.label_gap + tick_width;
        if label_height > 0.0 {
            right += options.label_gap + label_height;
        }
    }

    if let Some(axis) = secondary_x {
        let tick_height = if shows_tick_values(axis) {
            base_metrics.height
        } else {
            0.0
        };
        let label_height = axis
            .spec
            .label
            .as_ref()
            .filter(|label| !label.is_empty())
            .map_or(0.0, |label| measure_text(label, options.font_size).height);
        if tick_height > 0.0 || label_height > 0.0 {
            top += options.tick_length + options.label_gap + tick_height;
            if label_height > 0.0 {
                top += options.label_gap + label_height;
            }
        }
    }

    let title_metrics = if plot.title.is_empty() {
        None
    } else {
        let metrics = measure_text(&plot.title, options.title_font_size);
        top += metrics.height + options.label_gap;
        Some(metrics)
    };
    let title_baseline = options.outer_margin + title_metrics.map_or(0.0, |m| m.ascent);

    // On a narrow canvas, omit the color bar rather than failing to lay out
    // the plot itself; the main plot area remains usable.
    if colorbar_reserved && left + right >= options.width {
        right -= crate::contour::CONTOUR_COLORBAR_WIDTH;
        colorbar_reserved = false;
    }
    if left + right >= options.width || top + bottom >= options.height {
        return Err(PlotError::InvalidLayout(format!(
            "canvas {}x{} is too small for plot margins",
            options.width, options.height
        )));
    }
    let raw_area = Rect::new(
        left,
        top,
        options.width - left - right,
        options.height - top - bottom,
    );
    let plot_area = if plot.kind == PlotKind::Polar {
        let side = raw_area.width.min(raw_area.height);
        if side <= 0.0 {
            return Err(PlotError::InvalidLayout(
                "polar plot area has non-positive size".to_string(),
            ));
        }
        Rect::new(
            raw_area.x + (raw_area.width - side) * 0.5,
            raw_area.y + (raw_area.height - side) * 0.5,
            side,
            side,
        )
    } else {
        raw_area
    };
    let legend_below = legend_geometry
        .filter(|_| plot.legend.position == LegendPosition::Below)
        .map(|legend| {
            let left = (plot_area.x + (plot_area.width - legend.box_width) * 0.5)
                .max(options.outer_margin)
                .min(
                    (options.width - options.outer_margin - legend.box_width)
                        .max(options.outer_margin),
                );
            let top = plot_area.bottom()
                + (bottom_without_legend - options.outer_margin)
                + options.label_gap;
            Rect::new(left, top, legend.box_width, legend.box_height)
        });
    Ok(LayoutInfo {
        plot_area,
        title_metrics,
        title_baseline,
        colorbar_reserved,
        legend_below,
    })
}

fn shows_tick_values(axis: &ResolvedAxis) -> bool {
    axis.spec.show_tick_values && !axis.ticks.is_empty()
}

/// Whether the signs for low and high fit beside every name. Names are `room`
/// apart, and the signs stand a quarter of that beside them.
fn signs_fit(axis: &ResolvedAxis, font_size: f64, room: f64) -> bool {
    let sign = measure_text("(+)", font_size).width;
    let widths = axis.categories.iter();
    let widest = widths
        .map(|name| measure_text(name, font_size).width)
        .fold(0.0, f64::max);
    (widest + sign) * 0.5 + 1.0 <= room * EFFECT_OFFSET
}

/// Shorten `text` until it fits into `width`.
fn fit_label(text: &str, font_size: f64, width: f64) -> String {
    if measure_text(text, font_size).width <= width {
        return text.to_string();
    }
    let mut kept: String = text.to_string();
    while kept.pop().is_some() {
        let short = format!("{}…", kept.trim_end());
        if measure_text(&short, font_size).width <= width {
            return short;
        }
    }
    String::new()
}

fn max_tick_width(axis: &ResolvedAxis, font_size: f64) -> f64 {
    if !axis.spec.show_tick_values {
        return 0.0;
    }
    axis.ticks
        .iter()
        .map(|tick| measure_text(&tick.label, font_size).width)
        .fold(0.0, f64::max)
}

pub(crate) fn draw_title(
    plot: &EvaluatedPlot,
    layout: &LayoutInfo,
    options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    if plot.title.is_empty() {
        return;
    }
    let _ = layout.title_metrics;
    ops.push(PlotDrawOp::Text {
        position: Point::new(options.width * 0.5, layout.title_baseline),
        text: plot.title.clone(),
        color: Color::BLACK,
        font_size: options.title_font_size,
        anchor: TextAnchor::Middle,
        rotation_deg: 0.0,
    });
}

pub(crate) fn draw_grid_xy(plot: &EvaluatedPlot, layout: &LayoutInfo, ops: &mut Vec<PlotDrawOp>) {
    let area = layout.plot_area;
    let stroke = Stroke::new(
        plot.gridlines.color,
        plot.gridlines.thickness,
        plot.gridlines.line_style,
    );
    if plot.gridlines.x
        && let Some(x_axis) = plot.x_axes.first()
    {
        for tick in &x_axis.ticks {
            let Some(px) = map_axis_value(tick.value, x_axis, area.left(), area.right()) else {
                continue;
            };
            let from = Point::new(px, area.top());
            let to = Point::new(px, area.bottom());
            if let Some((from, to)) = clip_segment(from, to, area) {
                ops.push(PlotDrawOp::Line { from, to, stroke });
            }
        }
    }
    if plot.gridlines.y
        && let Some(y_axis) = plot.y_axes.first()
    {
        for tick in &y_axis.ticks {
            let Some(py) = map_axis_value(tick.value, y_axis, area.bottom(), area.top()) else {
                continue;
            };
            let from = Point::new(area.left(), py);
            let to = Point::new(area.right(), py);
            if let Some((from, to)) = clip_segment(from, to, area) {
                ops.push(PlotDrawOp::Line { from, to, stroke });
            }
        }
    }
}

fn draw_grid_polar(
    plot: &EvaluatedPlot,
    layout: &LayoutInfo,
    _options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    let area = layout.plot_area;
    let center = Point::new(area.x + area.width * 0.5, area.y + area.height * 0.5);
    let half = area.width.min(area.height) * 0.5;
    let stroke = Stroke::new(
        plot.gridlines.color,
        plot.gridlines.thickness,
        plot.gridlines.line_style,
    );
    if plot.gridlines.y
        && let Some(radial) = plot.y_axes.first()
    {
        let extent = polar_radius_extent(radial);
        for tick in &radial.ticks {
            if tick.value <= 0.0 {
                continue;
            }
            let radius = tick.value / extent * half;
            if radius <= 0.0 || !radius.is_finite() {
                continue;
            }
            let points = circle_points(center, radius, 96);
            for clipped in clip_polyline(&points, area) {
                ops.push(PlotDrawOp::Polyline {
                    points: clipped,
                    stroke,
                });
            }
        }
    }
    if plot.gridlines.x
        && let Some(angular) = plot.x_axes.first()
    {
        for tick in &angular.ticks {
            let Some(theta) = angular_tick_radians(angular, tick.value) else {
                continue;
            };
            let from = center;
            let to = Point::new(center.x + theta.cos() * half, center.y - theta.sin() * half);
            if let Some((from, to)) = clip_segment(from, to, area) {
                ops.push(PlotDrawOp::Line { from, to, stroke });
            }
        }
    }
}

pub(crate) fn draw_axes_xy(
    plot: &EvaluatedPlot,
    layout: &LayoutInfo,
    options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    let area = layout.plot_area;
    let axis_stroke = Stroke::new(Color::BLACK, options.axis_line_width, LineStyle::Solid);
    let primary_x_style = plot
        .x_axes
        .first()
        .map_or(AxisStyle::Boxed, |axis| axis.spec.axis_style);
    let primary_y_style = plot
        .y_axes
        .first()
        .map_or(AxisStyle::Boxed, |axis| axis.spec.axis_style);

    if primary_x_style == AxisStyle::Boxed || primary_y_style == AxisStyle::Boxed {
        ops.push(PlotDrawOp::Rect {
            rect: area,
            fill: None,
            stroke: Some(axis_stroke),
        });
    }

    let axes = AxisLines::new(plot, area);
    let line = Stroke::new(
        Color::BLACK,
        options.axis_line_width * AXIS_LINE_BOLD,
        LineStyle::Solid,
    );
    // The arrowheads reach into the margin, where nothing is plotted.
    let head = ARROW_LENGTH * line.thickness;
    if let Some(y) = axes.x_line {
        let room = if plot.x_axes.len() > 1 || plot.y_axes.len() > 1 {
            0.0
        } else {
            options.width - area.right()
        };
        let tip = Point::new(area.right() + room.min(head), y);
        push_arrow(Point::new(area.left(), y), tip, line, ops);
    }
    if let Some(x) = axes.y_line {
        let room = if plot.x_axes.len() > 1 || plot.y_axes.len() > 1 {
            0.0
        } else if plot.title.is_empty() {
            area.top()
        } else {
            options.label_gap
        };
        let tip = Point::new(x, area.top() - room.min(head));
        push_arrow(Point::new(x, area.bottom()), tip, line, ops);
    }

    for (index, axis) in plot.x_axes.iter().enumerate() {
        let is_secondary = index == 1;
        let tick_y = if is_secondary {
            area.top() - options.tick_length
        } else {
            area.bottom() + options.tick_length
        };
        for tick in &axis.ticks {
            let Some(px) = map_axis_value(tick.value, axis, area.left(), area.right()) else {
                continue;
            };
            let (from, to) = if is_secondary {
                (
                    Point::new(px, area.top()),
                    Point::new(px, area.top() - options.tick_length),
                )
            } else if let Some(y) = axes.x_line {
                (
                    Point::new(px, y - options.tick_length * 0.5),
                    Point::new(px, y + options.tick_length * 0.5),
                )
            } else {
                (
                    Point::new(px, area.bottom()),
                    Point::new(px, area.bottom() + options.tick_length),
                )
            };
            if axis.spec.show_ticks {
                ops.push(PlotDrawOp::Line {
                    from,
                    to,
                    stroke: axis_stroke,
                });
            }
            if !axis.spec.show_tick_values {
                continue;
            }
            let text = if axis.categories.is_empty() {
                tick.label.clone()
            } else {
                let room = area.width / (axis.max - axis.min).max(1.0);
                let is_name = |label| axis.categories.contains(label);
                if is_name(&tick.label) {
                    fit_label(&tick.label, options.font_size, room * 0.95)
                } else if signs_fit(axis, options.font_size, room) {
                    tick.label.clone()
                } else {
                    continue;
                }
            };
            let metrics = measure_text(&tick.label, options.font_size);
            let baseline = if is_secondary {
                tick_y - options.label_gap - metrics.descent
            } else {
                tick_y + options.label_gap + metrics.ascent
            };
            ops.push(PlotDrawOp::Text {
                position: Point::new(px, baseline),
                text,
                color: Color::BLACK,
                font_size: options.font_size,
                anchor: TextAnchor::Middle,
                rotation_deg: 0.0,
            });
        }
        if let Some(label) = axis.spec.label.as_ref().filter(|label| !label.is_empty()) {
            let metrics = measure_text(label, options.font_size);
            let baseline = if is_secondary {
                area.top()
                    - options.tick_length
                    - options.label_gap
                    - max_tick_height(axis, options.font_size)
                    - options.label_gap
                    - metrics.descent
            } else {
                area.bottom()
                    + options.tick_length
                    + options.label_gap
                    + max_tick_height(axis, options.font_size)
                    + options.label_gap
                    + metrics.ascent
            };
            ops.push(PlotDrawOp::Text {
                position: Point::new(area.x + area.width * 0.5, baseline),
                text: label.clone(),
                color: Color::BLACK,
                font_size: options.font_size,
                anchor: TextAnchor::Middle,
                rotation_deg: 0.0,
            });
        }
    }

    for (index, axis) in plot.y_axes.iter().enumerate() {
        let is_secondary = index == 1;
        let tick_x = if is_secondary {
            area.right() + options.tick_length
        } else {
            area.left() - options.tick_length
        };
        for tick in &axis.ticks {
            let Some(py) = map_axis_value(tick.value, axis, area.bottom(), area.top()) else {
                continue;
            };
            let (from, to) = if is_secondary {
                (
                    Point::new(area.right(), py),
                    Point::new(area.right() + options.tick_length, py),
                )
            } else if let Some(x) = axes.y_line {
                (
                    Point::new(x - options.tick_length * 0.5, py),
                    Point::new(x + options.tick_length * 0.5, py),
                )
            } else {
                (
                    Point::new(area.left(), py),
                    Point::new(area.left() - options.tick_length, py),
                )
            };
            if axis.spec.show_ticks {
                ops.push(PlotDrawOp::Line {
                    from,
                    to,
                    stroke: axis_stroke,
                });
            }
            if !axis.spec.show_tick_values {
                continue;
            }
            let metrics = measure_text(&tick.label, options.font_size);
            let baseline = py + (metrics.ascent - metrics.descent) * 0.5;
            let (x, anchor) = if is_secondary {
                (tick_x + options.label_gap, TextAnchor::Start)
            } else {
                (tick_x - options.label_gap, TextAnchor::End)
            };
            ops.push(PlotDrawOp::Text {
                position: Point::new(x, baseline),
                text: tick.label.clone(),
                color: Color::BLACK,
                font_size: options.font_size,
                anchor,
                rotation_deg: 0.0,
            });
        }
        if let Some(label) = axis.spec.label.as_ref().filter(|label| !label.is_empty()) {
            let metrics = measure_text(label, options.font_size);
            let center_y = area.y + area.height * 0.5;
            let x = if is_secondary {
                options.width - options.outer_margin - metrics.ascent
            } else {
                options.outer_margin + metrics.ascent
            };
            ops.push(PlotDrawOp::Text {
                position: Point::new(x, center_y),
                text: label.clone(),
                color: Color::BLACK,
                font_size: options.font_size,
                anchor: TextAnchor::Middle,
                rotation_deg: -90.0,
            });
        }
    }
}

/// How much bolder the lines at zero are than ticks and frames.
const AXIS_LINE_BOLD: f64 = 1.75;
/// Length and half width of an arrowhead in line widths.
const ARROW_LENGTH: f64 = 5.0;
const ARROW_HALF_WIDTH: f64 = 2.0;

/// Where the axis lines are drawn inside the plot; `None` for a frame, or for
/// [`AxisStyle::ZeroAxes`] when zero is out of range.
struct AxisLines {
    /// Height of the x axis.
    x_line: Option<f64>,
    /// Position of the y axis from left to right.
    y_line: Option<f64>,
}

impl AxisLines {
    fn new(plot: &EvaluatedPlot, area: Rect) -> Self {
        let (x_axis, y_axis) = (plot.x_axes.first(), plot.y_axes.first());
        // `across` is the other axis, whose zero the line goes through.
        let line = |axis: Option<&ResolvedAxis>, across: Option<&ResolvedAxis>, low, high| {
            let has_zero = across.is_some_and(|axis| axis.min <= 0.0 && axis.max >= 0.0);
            match axis?.spec.axis_style {
                AxisStyle::Boxed => None,
                AxisStyle::ZeroAxes if !has_zero => None,
                AxisStyle::ZeroAxes | AxisStyle::Crossed => zero_line_position(across, low, high),
            }
        };
        Self {
            x_line: line(x_axis, y_axis, area.bottom(), area.top()),
            y_line: line(y_axis, x_axis, area.left(), area.right()),
        }
    }
}

/// Draw a line that ends in a filled arrowhead at `tip`.
fn push_arrow(from: Point, tip: Point, stroke: Stroke, ops: &mut Vec<PlotDrawOp>) {
    let length = (tip.x - from.x).hypot(tip.y - from.y);
    let head = ARROW_LENGTH * stroke.thickness;
    if length.is_nan() || length <= head {
        return;
    }
    let along = ((tip.x - from.x) / length, (tip.y - from.y) / length);
    let base = Point::new(tip.x - along.0 * head, tip.y - along.1 * head);
    let half = ARROW_HALF_WIDTH * stroke.thickness;
    ops.push(PlotDrawOp::Line {
        from,
        to: base,
        stroke,
    });
    ops.push(PlotDrawOp::Polygon {
        points: vec![
            tip,
            Point::new(base.x - along.1 * half, base.y + along.0 * half),
            Point::new(base.x + along.1 * half, base.y - along.0 * half),
        ]
        .into(),
        fill: stroke.color,
        stroke: None,
    });
}

fn draw_axes_polar(
    plot: &EvaluatedPlot,
    layout: &LayoutInfo,
    options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    let area = layout.plot_area;
    let center = Point::new(area.x + area.width * 0.5, area.y + area.height * 0.5);
    let half = area.width.min(area.height) * 0.5;
    let axis_stroke = Stroke::new(Color::BLACK, options.axis_line_width, LineStyle::Solid);
    let style = plot
        .x_axes
        .first()
        .map_or(AxisStyle::Boxed, |axis| axis.spec.axis_style);
    match style {
        AxisStyle::Boxed => {
            let circle = circle_points(center, half, 128);
            for clipped in clip_polyline(&circle, area) {
                ops.push(PlotDrawOp::Polyline {
                    points: clipped,
                    stroke: axis_stroke,
                });
            }
        }
        AxisStyle::Crossed | AxisStyle::ZeroAxes => {
            ops.push(PlotDrawOp::Line {
                from: Point::new(area.left(), center.y),
                to: Point::new(area.right(), center.y),
                stroke: axis_stroke,
            });
            ops.push(PlotDrawOp::Line {
                from: Point::new(center.x, area.top()),
                to: Point::new(center.x, area.bottom()),
                stroke: axis_stroke,
            });
        }
    }
    if let Some(angular) = plot.x_axes.first().filter(|axis| axis.spec.show_ticks) {
        for tick in &angular.ticks {
            let Some(theta) = angular_tick_radians(angular, tick.value) else {
                continue;
            };
            let outer = Point::new(center.x + theta.cos() * half, center.y - theta.sin() * half);
            let inner_radius = (half - options.tick_length).max(0.0);
            let inner = Point::new(
                center.x + theta.cos() * inner_radius,
                center.y - theta.sin() * inner_radius,
            );
            ops.push(PlotDrawOp::Line {
                from: inner,
                to: outer,
                stroke: axis_stroke,
            });
        }
    }
}

/// Draw polar tick labels and axis titles after traces so curve data never
/// paints over the labels.
fn draw_axes_polar_labels(
    plot: &EvaluatedPlot,
    layout: &LayoutInfo,
    options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    let area = layout.plot_area;
    let center = Point::new(area.x + area.width * 0.5, area.y + area.height * 0.5);
    let half = area.width.min(area.height) * 0.5;
    let mut placed_labels: Vec<Rect> = Vec::new();
    if let Some(angular) = plot.x_axes.first().filter(|axis| shows_tick_values(axis)) {
        for tick in &angular.ticks {
            let Some(theta) = angular_tick_radians(angular, tick.value) else {
                continue;
            };
            let metrics = measure_text(&tick.label, options.font_size);
            let label_radius =
                (half - options.tick_length - options.label_gap - metrics.height).max(0.0);
            let position = Point::new(
                center.x + theta.cos() * label_radius,
                center.y - theta.sin() * label_radius + metrics.ascent * 0.5,
            );
            push_polar_label(
                &mut placed_labels,
                position,
                &tick.label,
                options.font_size,
                ops,
            );
        }
    }
    if let Some(radial) = plot.y_axes.first() {
        let extent = polar_radius_extent(radial);
        for tick in &radial.ticks {
            if tick.value <= 0.0 || !radial.spec.show_tick_values {
                continue;
            }
            let radius = tick.value / extent * half;
            let metrics = measure_text(&tick.label, options.font_size);
            let mut position = Point::new(
                center.x + radius,
                center.y - options.label_gap - metrics.descent,
            );
            // Nudge an outermost radial label upward when it sits too close
            // to an angular label (for example the 2.5 tick beside 0°).
            let rect =
                text_label_rect(position, &tick.label, options.font_size, TextAnchor::Middle);
            if placed_labels
                .iter()
                .any(|placed| rects_overlap(inflate_rect(rect, 4.0), *placed))
            {
                position.y -= 4.0;
            }
            push_polar_label(
                &mut placed_labels,
                position,
                &tick.label,
                options.font_size,
                ops,
            );
        }
        if let Some(label) = radial.spec.label.as_ref().filter(|label| !label.is_empty()) {
            push_polar_label(
                &mut placed_labels,
                Point::new(
                    area.x + area.width * 0.5,
                    area.bottom() + options.label_gap + options.font_size,
                ),
                label,
                options.font_size,
                ops,
            );
        }
    }
    if let Some(label) = plot
        .x_axes
        .first()
        .and_then(|axis| axis.spec.label.as_ref())
        .filter(|label| !label.is_empty())
    {
        push_polar_label(
            &mut placed_labels,
            Point::new(
                area.x + area.width * 0.5,
                area.top() - options.label_gap - options.tick_length,
            ),
            label,
            options.font_size,
            ops,
        );
    }
}

fn push_polar_label(
    placed_labels: &mut Vec<Rect>,
    position: Point,
    text: &str,
    font_size: f64,
    ops: &mut Vec<PlotDrawOp>,
) {
    let rect = text_label_rect(position, text, font_size, TextAnchor::Middle);
    let inflated = inflate_rect(rect, 1.5);
    if placed_labels
        .iter()
        .any(|placed| rects_overlap(inflated, *placed))
    {
        return;
    }
    placed_labels.push(inflated);
    ops.push(PlotDrawOp::Text {
        position,
        text: text.to_string(),
        color: Color::BLACK,
        font_size,
        anchor: TextAnchor::Middle,
        rotation_deg: 0.0,
    });
}

/// Axis-aligned bounding rectangle of a single-line text label anchored at
/// `position` on its baseline, matching the backends' text placement.
pub(crate) fn text_label_rect(
    position: Point,
    text: &str,
    font_size: f64,
    anchor: TextAnchor,
) -> Rect {
    let metrics = measure_text(text, font_size);
    let left = match anchor {
        TextAnchor::Start => position.x,
        TextAnchor::Middle => position.x - metrics.width * 0.5,
        TextAnchor::End => position.x - metrics.width,
    };
    Rect::new(
        left,
        position.y - metrics.ascent,
        metrics.width,
        metrics.height,
    )
}

/// Expand a rectangle on every side by `padding`.
pub(crate) fn inflate_rect(rect: Rect, padding: f64) -> Rect {
    Rect::new(
        rect.x - padding,
        rect.y - padding,
        rect.width + 2.0 * padding,
        rect.height + 2.0 * padding,
    )
}

/// True when `rect` lies inside `area` up to a small floating-point epsilon.
pub(crate) fn rect_inside(rect: Rect, area: Rect) -> bool {
    rect.is_valid()
        && area.is_valid()
        && rect.left() >= area.left() - 1.0e-6
        && rect.top() >= area.top() - 1.0e-6
        && rect.right() <= area.right() + 1.0e-6
        && rect.bottom() <= area.bottom() + 1.0e-6
}

fn max_tick_height(axis: &ResolvedAxis, font_size: f64) -> f64 {
    if shows_tick_values(axis) {
        measure_text("0", font_size).height
    } else {
        0.0
    }
}

fn zero_line_position(axis: Option<&ResolvedAxis>, low_edge: f64, high_edge: f64) -> Option<f64> {
    let axis = axis?;
    if axis.min <= 0.0 && axis.max >= 0.0 {
        return map_axis_value(0.0, axis, low_edge, high_edge);
    }
    if axis.min > 0.0 {
        Some(low_edge)
    } else {
        Some(high_edge)
    }
}

pub(crate) fn draw_markers(
    plot: &EvaluatedPlot,
    layout: &LayoutInfo,
    options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    let area = layout.plot_area;
    match plot.kind {
        PlotKind::Xy => {
            for marker in &plot.markers {
                let stroke = Stroke::new(marker.color, marker.thickness, marker.line_style);
                let (from, to) = match marker.orientation {
                    MarkerOrientation::Horizontal => {
                        let Some(axis) = plot.y_axes.get(marker.axis) else {
                            continue;
                        };
                        let Some(py) =
                            map_axis_value(marker.value, axis, area.bottom(), area.top())
                        else {
                            continue;
                        };
                        (Point::new(area.left(), py), Point::new(area.right(), py))
                    }
                    MarkerOrientation::Vertical => {
                        let Some(axis) = plot.x_axes.get(marker.axis) else {
                            continue;
                        };
                        let Some(px) =
                            map_axis_value(marker.value, axis, area.left(), area.right())
                        else {
                            continue;
                        };
                        (Point::new(px, area.top()), Point::new(px, area.bottom()))
                    }
                };
                let Some((from, to)) = clip_segment(from, to, area) else {
                    continue;
                };
                ops.push(PlotDrawOp::Marker { from, to, stroke });
                if let Some(label) = marker.label.as_ref().filter(|label| !label.is_empty()) {
                    let metrics = measure_text(label, options.font_size * 0.9);
                    let position = match marker.orientation {
                        MarkerOrientation::Horizontal => Point::new(
                            from.x + options.label_gap,
                            from.y - options.label_gap - metrics.descent,
                        ),
                        MarkerOrientation::Vertical => Point::new(
                            from.x + options.label_gap,
                            from.y + options.label_gap + metrics.ascent,
                        ),
                    };
                    ops.push(PlotDrawOp::Text {
                        position,
                        text: label.clone(),
                        color: marker.color,
                        font_size: options.font_size * 0.9,
                        anchor: TextAnchor::Start,
                        rotation_deg: 0.0,
                    });
                }
            }
        }
        PlotKind::Contour | PlotKind::Plot3D => {}
        PlotKind::Polar => {
            let center = Point::new(area.x + area.width * 0.5, area.y + area.height * 0.5);
            let half = area.width.min(area.height) * 0.5;
            let extent = plot.y_axes.first().map_or(1.0, polar_radius_extent);
            let scale = half / extent;
            for marker in &plot.markers {
                let stroke = Stroke::new(marker.color, marker.thickness, marker.line_style);
                let (from, to) = match marker.orientation {
                    MarkerOrientation::Horizontal => {
                        let py = center.y - marker.value * scale;
                        (Point::new(area.left(), py), Point::new(area.right(), py))
                    }
                    MarkerOrientation::Vertical => {
                        let px = center.x + marker.value * scale;
                        (Point::new(px, area.top()), Point::new(px, area.bottom()))
                    }
                };
                let Some((from, to)) = clip_segment(from, to, area) else {
                    continue;
                };
                ops.push(PlotDrawOp::Marker { from, to, stroke });
                if let Some(label) = marker.label.as_ref().filter(|label| !label.is_empty()) {
                    let metrics = measure_text(label, options.font_size * 0.9);
                    ops.push(PlotDrawOp::Text {
                        position: Point::new(
                            from.x + options.label_gap,
                            from.y - options.label_gap - metrics.descent,
                        ),
                        text: label.clone(),
                        color: marker.color,
                        font_size: options.font_size * 0.9,
                        anchor: TextAnchor::Start,
                        rotation_deg: 0.0,
                    });
                }
            }
        }
    }
}

fn draw_traces(
    plot: &EvaluatedPlot,
    layout: &LayoutInfo,
    options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    let area = layout.plot_area;
    for (index, trace) in plot.traces.iter().enumerate() {
        let screen_segments = match plot.kind {
            PlotKind::Xy => {
                let Some(x_axis) = plot.x_axes.get(trace.x_axis) else {
                    continue;
                };
                let Some(y_axis) = plot.y_axes.get(trace.y_axis) else {
                    continue;
                };
                map_trace_xy(trace, x_axis, y_axis, area)
            }
            PlotKind::Contour | PlotKind::Plot3D => Vec::new(),
            PlotKind::Polar => {
                let center = Point::new(area.x + area.width * 0.5, area.y + area.height * 0.5);
                let half = area.width.min(area.height) * 0.5;
                let extent = plot.y_axes.first().map_or(1.0, polar_radius_extent);
                let scale = half / extent;
                trace
                    .segments
                    .iter()
                    .map(|segment| {
                        segment
                            .iter()
                            .map(|point| {
                                Point::new(center.x + point.x * scale, center.y - point.y * scale)
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            }
        };
        let drawing = TraceDrawing {
            plot,
            trace,
            index,
            area,
            layout,
            options,
        };
        drawing.draw(&screen_segments, ops);
    }
}

/// Widest box and widest cap of an error bar in document points.
const WIDEST_BOX: f64 = 30.0;
const WIDEST_CAP: f64 = 7.5;

/// One trace while it is drawn.
struct TraceDrawing<'a> {
    plot: &'a EvaluatedPlot,
    trace: &'a EvaluatedTrace,
    index: usize,
    area: Rect,
    layout: &'a LayoutInfo,
    options: &'a PlotLayoutOptions,
}

impl TraceDrawing<'_> {
    fn draw(&self, segments: &[Vec<Point>], ops: &mut Vec<PlotDrawOp>) {
        let trace = self.trace;
        let stroke = Stroke::new(trace.color, trace.thickness, trace.line_style);
        if self.plot.kind == PlotKind::Polar {
            emit_polylines(segments, self.area, stroke, ops);
            self.symbols(segments, trace.symbol, ops);
            return;
        }
        match trace.style {
            TraceStyle::Lines | TraceStyle::Waterfall | TraceStyle::Effects => {
                emit_polylines(segments, self.area, stroke, ops);
                // A single point has no line that would show it.
                let symbol = match trace.symbol {
                    SymbolKind::None if trace.point_count == 1 => SymbolKind::Cross,
                    symbol => symbol,
                };
                self.symbols(segments, symbol, ops);
            }
            TraceStyle::Step => {
                let stepped: Vec<Vec<Point>> = segments
                    .iter()
                    .map(|segment| step_points(segment))
                    .collect();
                emit_polylines(&stepped, self.area, stroke, ops);
                self.symbols(segments, trace.symbol, ops);
            }
            TraceStyle::Stem => {
                let zero = baseline_y(self.plot, self.layout, trace);
                for point in segments.iter().flatten() {
                    self.line(Point::new(point.x, zero), *point, stroke, ops);
                }
                self.symbols(segments, trace.symbol, ops);
            }
            TraceStyle::Column => {
                let zero = baseline_y(self.plot, self.layout, trace);
                let (offset, width) = self.slot(segments);
                for point in segments.iter().flatten() {
                    let left = point.x + offset - width * 0.5;
                    let (top, bottom) = (point.y.min(zero), point.y.max(zero));
                    self.bar(Rect::from_ltrb(left, top, left + width, bottom), ops);
                }
            }
            TraceStyle::Bar => {
                let zero = baseline_x(self.plot, self.layout, trace);
                let (offset, width) = self.slot(segments);
                for point in segments.iter().flatten() {
                    let top = point.y - offset - width * 0.5;
                    let (left, right) = (point.x.min(zero), point.x.max(zero));
                    self.bar(Rect::from_ltrb(left, top, right, top + width), ops);
                }
            }
            TraceStyle::Error => self.errors(segments, stroke, ops),
            TraceStyle::Box => self.boxes(segments, stroke, ops),
        }
    }

    fn line(&self, from: Point, to: Point, stroke: Stroke, ops: &mut Vec<PlotDrawOp>) {
        if stroke.line_style == LineStyle::None {
            return;
        }
        if let Some((from, to)) = clip_segment(from, to, self.area) {
            ops.push(PlotDrawOp::Line { from, to, stroke });
        }
    }

    fn bar(&self, rect: Rect, ops: &mut Vec<PlotDrawOp>) {
        if let Some(rect) = rect.intersect(self.area) {
            let color = self.trace.color;
            ops.push(PlotDrawOp::Bar { rect, color });
        }
    }

    fn symbols(&self, segments: &[Vec<Point>], symbol: SymbolKind, ops: &mut Vec<PlotDrawOp>) {
        if symbol == SymbolKind::None {
            return;
        }
        // Rounding must not remove a point on the edge.
        const EDGE: f64 = 1.0e-6;
        let area = self.area;
        // Equal symbols on top of each other look like one.
        const MANY: usize = 4096;
        const STEP: f64 = 0.25;
        let many = segments.iter().map(Vec::len).sum::<usize>() > MANY;
        let mut drawn = HashSet::new();
        for point in segments.iter().flatten() {
            let place = ((point.x / STEP) as i64, (point.y / STEP) as i64);
            if many && !drawn.insert(place) {
                continue;
            }
            let nearest = Point::new(
                point.x.clamp(area.left(), area.right()),
                point.y.clamp(area.top(), area.bottom()),
            );
            if (nearest.x - point.x).abs() < EDGE && (nearest.y - point.y).abs() < EDGE {
                ops.push(PlotDrawOp::Point {
                    center: nearest,
                    symbol,
                    size: self.trace.symbol_size,
                    color: self.trace.color,
                });
            }
        }
    }

    /// Where the columns of this trace are beside their x values, and how wide
    /// they are. Traces of the same type share the room between two values.
    fn slot(&self, own: &[Vec<Point>]) -> (f64, f64) {
        let trace = self.trace;
        let along_y = trace.style == TraceStyle::Bar;
        let same = |style: TraceStyle| {
            let traces = self.plot.traces.iter().enumerate();
            traces.filter(move |(_, other)| {
                other.style == style && (other.x_axis, other.y_axis) == (trace.x_axis, trace.y_axis)
            })
        };
        let place = |style| {
            same(style)
                .take_while(|(index, _)| *index < self.index)
                .count()
        };
        let mut count = same(trace.style).count().max(1);
        let own_place = place(trace.style);
        let axes = if along_y {
            &self.plot.y_axes
        } else {
            &self.plot.x_axes
        };
        let axis = axes.get(if along_y { trace.y_axis } else { trace.x_axis });
        let has_texts = axis.is_some_and(|axis| !axis.categories.is_empty());
        // Error bars belong on the columns they were measured for, or else
        // exactly on their x value.
        let columns = same(TraceStyle::Column).count();
        if trace.style == TraceStyle::Error && columns != count && !has_texts {
            count = 1;
        }
        let room = self.room(own, along_y) * self.options.bar_width_ratio;
        let width = room / count as f64;
        let offset = if count == 1 {
            0.0
        } else {
            (own_place as f64 - (count as f64 - 1.0) * 0.5) * width
        };
        let gap = if count > 1 { 0.92 } else { 1.0 };
        (offset, (width * gap).max(1.0))
    }

    /// Smallest distance between two values of this trace.
    fn room(&self, own: &[Vec<Point>], along_y: bool) -> f64 {
        let mut places: Vec<f64> = own
            .iter()
            .filter_map(|segment| match self.trace.style {
                // All values of a box or an error bar are at one place.
                TraceStyle::Box | TraceStyle::Error => segment.first().map(|p| vec![p.x]),
                _ => Some(
                    segment
                        .iter()
                        .map(|p| if along_y { p.y } else { p.x })
                        .collect(),
                ),
            })
            .flatten()
            .filter(|place: &f64| place.is_finite())
            .collect();
        places.sort_by(f64::total_cmp);
        let gap = places
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .filter(|gap| *gap > 1.0e-9)
            .reduce(f64::min);
        let extent = if along_y {
            self.area.height
        } else {
            self.area.width
        };
        gap.unwrap_or(extent * 0.1)
    }

    fn errors(&self, segments: &[Vec<Point>], stroke: Stroke, ops: &mut Vec<PlotDrawOp>) {
        let (offset, width) = self.slot(segments);
        let half = width.min(WIDEST_CAP) * 0.5;
        let cap = Stroke {
            line_style: match stroke.line_style {
                LineStyle::None => LineStyle::None,
                _ => LineStyle::Solid,
            },
            ..stroke
        };
        let shifted: Vec<Vec<Point>> = segments
            .iter()
            .map(|segment| {
                segment
                    .iter()
                    .map(|p| Point::new(p.x + offset, p.y))
                    .collect()
            })
            .collect();
        for segment in &shifted {
            let [low, high] = segment.as_slice() else {
                continue;
            };
            self.line(*low, *high, stroke, ops);
            for end in [low, high] {
                let (from, to) = (
                    Point::new(end.x - half, end.y),
                    Point::new(end.x + half, end.y),
                );
                self.line(from, to, cap, ops);
            }
        }
        self.symbols(&shifted, self.trace.symbol, ops);
    }

    fn boxes(&self, segments: &[Vec<Point>], stroke: Stroke, ops: &mut Vec<PlotDrawOp>) {
        let trace = self.trace;
        let (offset, width) = self.slot(segments);
        let half = width.min(WIDEST_BOX) * 0.5;
        let solid = Stroke {
            line_style: LineStyle::Solid,
            ..stroke
        };
        let whisker = match stroke.line_style {
            LineStyle::None => solid,
            _ => stroke,
        };
        for segment in segments {
            let [first, median, third, low, high, outliers @ ..] = segment.as_slice() else {
                continue;
            };
            let x = first.x + offset;
            let across = |y: f64, half: f64| (Point::new(x - half, y), Point::new(x + half, y));
            // Heights on the screen grow downward.
            let (top, bottom) = (first.y.min(third.y), first.y.max(third.y));
            for (end, side) in [(low.y, first.y), (high.y, third.y)] {
                // A whisker that ends inside the box is not drawn.
                if (top..=bottom).contains(&end) {
                    continue;
                }
                self.line(Point::new(x, side), Point::new(x, end), whisker, ops);
                let (from, to) = across(end, half * 0.6);
                self.line(from, to, solid, ops);
            }
            if let Some(rect) =
                Rect::from_ltrb(x - half, top, x + half, bottom).intersect(self.area)
            {
                let faint = Color {
                    a: trace.color.a / 5,
                    ..trace.color
                };
                ops.push(PlotDrawOp::Rect {
                    rect,
                    fill: Some(faint),
                    stroke: Some(solid),
                });
            }
            let (from, to) = across(median.y, half);
            let bold = Stroke {
                thickness: solid.thickness * 2.0,
                ..solid
            };
            self.line(from, to, bold, ops);
            let symbol = match trace.symbol {
                SymbolKind::None => SymbolKind::HollowCircle,
                symbol => symbol,
            };
            // Equal outliers are drawn beside each other.
            for (at, outlier) in outliers.iter().enumerate() {
                let equal = |other: &&Point| other.y == outlier.y;
                let count = outliers.iter().filter(equal).count();
                let before = outliers[..at].iter().filter(equal).count();
                let step = 2.0 * half / (count + 1) as f64;
                let center = Point::new(x - half + step * (before + 1) as f64, outlier.y);
                self.symbols(&[vec![center]], symbol, ops);
            }
        }
    }
}

fn map_trace_xy(
    trace: &EvaluatedTrace,
    x_axis: &ResolvedAxis,
    y_axis: &ResolvedAxis,
    area: Rect,
) -> Vec<Vec<Point>> {
    let (Some(x_map), Some(y_map)) = (
        AxisMap::new(x_axis, area.left(), area.right()),
        AxisMap::new(y_axis, area.bottom(), area.top()),
    ) else {
        return vec![Vec::new(); trace.segments.len()];
    };
    trace
        .segments
        .iter()
        .map(|segment| {
            let mut out = Vec::with_capacity(segment.len());
            out.extend(
                segment
                    .iter()
                    .filter_map(|point| Some(Point::new(x_map.map(point.x)?, y_map.map(point.y)?))),
            );
            out
        })
        .collect()
}

fn emit_polylines(segments: &[Vec<Point>], area: Rect, stroke: Stroke, ops: &mut Vec<PlotDrawOp>) {
    if stroke.line_style == LineStyle::None {
        return;
    }
    for segment in segments {
        for clipped in clip_polyline(&thinned(segment), area) {
            ops.push(PlotDrawOp::Polyline {
                points: clipped,
                stroke,
            });
        }
    }
}

/// Points of a line that covers the same places with fewer points. As long as
/// a line stays within a fraction of a point across, only its ends and its
/// lowest and highest place are visible.
fn thinned(segment: &[Point]) -> Cow<'_, [Point]> {
    const MANY: usize = 4096;
    const WIDTH: f64 = 0.25;
    if segment.len() <= MANY {
        return Cow::Borrowed(segment);
    }
    let column = |point: &Point| (point.x / WIDTH).floor();
    let mut out = Vec::new();
    for run in segment.chunk_by(|a, b| column(a) == column(b)) {
        let extreme = |sign: f64| {
            let height = |index: &usize| sign * run[*index].y;
            (0..run.len()).max_by(|a, b| height(a).total_cmp(&height(b)))
        };
        let mut kept = [Some(0), extreme(1.0), extreme(-1.0), Some(run.len() - 1)];
        kept.sort_unstable();
        let mut last = None;
        for index in kept.into_iter().flatten() {
            if last != Some(index) {
                out.push(run[index]);
                last = Some(index);
            }
        }
    }
    Cow::Owned(out)
}

fn step_points(segment: &[Point]) -> Vec<Point> {
    if segment.len() < 2 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(segment.len() * 2 - 1);
    out.push(segment[0]);
    for pair in segment.windows(2) {
        let prev = pair[0];
        let curr = pair[1];
        out.push(Point::new(curr.x, prev.y));
        out.push(curr);
    }
    out
}

fn baseline_y(plot: &EvaluatedPlot, layout: &LayoutInfo, trace: &EvaluatedTrace) -> f64 {
    let area = layout.plot_area;
    match plot.kind {
        PlotKind::Xy => {
            let Some(axis) = plot.y_axes.get(trace.y_axis) else {
                return area.bottom();
            };
            if axis.spec.scale == AxisScale::Log10 || axis.min > 0.0 {
                return area.bottom();
            }
            if axis.max < 0.0 {
                return area.top();
            }
            map_axis_value(0.0, axis, area.bottom(), area.top()).unwrap_or(area.bottom())
        }
        PlotKind::Polar => area.y + area.height * 0.5,
        PlotKind::Contour | PlotKind::Plot3D => area.bottom(),
    }
}

/// Position of zero from left to right, where horizontal bars start.
fn baseline_x(plot: &EvaluatedPlot, layout: &LayoutInfo, trace: &EvaluatedTrace) -> f64 {
    let area = layout.plot_area;
    let Some(axis) = plot.x_axes.get(trace.x_axis) else {
        return area.left();
    };
    if axis.spec.scale == AxisScale::Log10 {
        return area.left();
    }
    zero_line_position(Some(axis), area.left(), area.right()).unwrap_or(area.left())
}

fn draw_legend(
    plot: &EvaluatedPlot,
    layout: &LayoutInfo,
    options: &PlotLayoutOptions,
    ops: &mut Vec<PlotDrawOp>,
) {
    let Some(legend) = LegendGeometry::new(plot, options) else {
        return;
    };
    let entries: Vec<&EvaluatedTrace> = plot
        .traces
        .iter()
        .filter(|trace| trace.name.as_ref().is_some_and(|name| !name.is_empty()))
        .collect();
    let margin = 6.0;
    let area = layout.plot_area;
    let rect = if plot.legend.position == LegendPosition::Below {
        layout.legend_below.unwrap_or_else(|| {
            Rect::new(
                area.x,
                area.bottom() + options.label_gap,
                legend.box_width,
                legend.box_height,
            )
        })
    } else {
        let x = match plot.legend.position {
            LegendPosition::Below | LegendPosition::TopRight | LegendPosition::BottomRight => {
                area.right() - margin - legend.box_width
            }
            LegendPosition::TopLeft | LegendPosition::BottomLeft => area.left() + margin,
        };
        let y = match plot.legend.position {
            LegendPosition::Below | LegendPosition::TopRight | LegendPosition::TopLeft => {
                area.top() + margin
            }
            LegendPosition::BottomRight | LegendPosition::BottomLeft => {
                area.bottom() - margin - legend.box_height
            }
        };
        Rect::new(x, y, legend.box_width, legend.box_height)
    };
    ops.push(PlotDrawOp::Rect {
        rect,
        fill: plot.legend.background,
        stroke: Some(Stroke::new(plot.legend.border_color, 0.5, LineStyle::Solid)),
    });
    let font_size = legend.font_size;
    let row_height = legend.row_height;
    let padding = legend.padding;
    let sample_width = legend.sample_width;
    for (index, trace) in entries.iter().take(legend.count).enumerate() {
        let row_top = rect.y + padding + row_height * index as f64;
        let center_y = row_top + row_height * 0.5;
        let sample_start = Point::new(rect.x + padding, center_y);
        let sample_end = Point::new(rect.x + padding + sample_width, center_y);
        let stroke = Stroke::new(trace.color, trace.thickness, trace.line_style);
        let middle = Point::new((sample_start.x + sample_end.x) * 0.5, center_y);
        if matches!(
            trace.style,
            TraceStyle::Column | TraceStyle::Bar | TraceStyle::Box
        ) && plot.kind == PlotKind::Xy
        {
            let size = legend.metrics.height * 0.7;
            let swatch = Rect::new(middle.x - size * 0.5, middle.y - size * 0.5, size, size);
            let color = trace.color;
            ops.push(PlotDrawOp::Bar {
                rect: swatch,
                color,
            });
        } else {
            if trace.line_style != LineStyle::None {
                ops.push(PlotDrawOp::Line {
                    from: sample_start,
                    to: sample_end,
                    stroke,
                });
            }
            if trace.symbol != SymbolKind::None {
                ops.push(PlotDrawOp::Point {
                    center: middle,
                    symbol: trace.symbol,
                    size: trace.symbol_size.min(4.0),
                    color: trace.color,
                });
            }
        }
        if let Some(name) = trace.name.as_deref() {
            ops.push(PlotDrawOp::Text {
                position: Point::new(sample_end.x + 6.0, center_y + font_size * 0.35),
                text: name.to_string(),
                color: plot.legend.text_color,
                font_size,
                anchor: TextAnchor::Start,
                rotation_deg: 0.0,
            });
        }
    }
}

pub(crate) fn map_axis_value(value: f64, axis: &ResolvedAxis, start: f64, end: f64) -> Option<f64> {
    AxisMap::new(axis, start, end)?.map(value)
}

/// Mapping of an axis range onto document points, for mapping many values.
pub(crate) struct AxisMap {
    is_log: bool,
    /// Lower axis limit and span, as logarithms on a logarithmic axis.
    min: f64,
    span: f64,
    start: f64,
    length: f64,
}

impl AxisMap {
    /// `None` when the axis range cannot be mapped at all.
    pub(crate) fn new(axis: &ResolvedAxis, start: f64, end: f64) -> Option<Self> {
        if !axis.min.is_finite() || !axis.max.is_finite() || axis.min >= axis.max {
            return None;
        }
        let is_log = axis.spec.scale == AxisScale::Log10;
        let (min, max) = if is_log {
            if axis.min <= 0.0 {
                return None;
            }
            (axis.min.log10(), axis.max.log10())
        } else {
            (axis.min, axis.max)
        };
        (max != min).then_some(Self {
            is_log,
            min,
            span: max - min,
            start,
            length: end - start,
        })
    }

    /// Position of `value`, or `None` when the axis cannot show it.
    pub(crate) fn map(&self, value: f64) -> Option<f64> {
        let value = if self.is_log {
            if value <= 0.0 {
                return None;
            }
            value.log10()
        } else {
            value
        };
        // Non-finite values stay non-finite or become NaN.
        let mapped = self.start + self.length * ((value - self.min) / self.span);
        mapped.is_finite().then_some(mapped)
    }
}

fn polar_radius_extent(axis: &ResolvedAxis) -> f64 {
    let extent = axis.min.abs().max(axis.max.abs());
    if extent.is_finite() && extent > 0.0 {
        extent
    } else {
        1.0
    }
}

fn angular_tick_radians(axis: &ResolvedAxis, value: f64) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    match axis.unit.as_deref().and_then(lookup_unit_info) {
        Some(info) => {
            let radians = info.scale.to_si(value);
            if radians.is_finite() {
                Some(radians)
            } else {
                None
            }
        }
        None => Some(value),
    }
}

fn circle_points(center: Point, radius: f64, segments: usize) -> Vec<Point> {
    let count = segments.max(3);
    let mut points = Vec::with_capacity(count + 1);
    for index in 0..=count {
        let theta = std::f64::consts::TAU * index as f64 / count as f64;
        points.push(Point::new(
            center.x + radius * theta.cos(),
            center.y - radius * theta.sin(),
        ));
    }
    points
}
