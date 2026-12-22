//! Toolkit-free interactive 2D plot region support for the Mathcrab app.
//!
//! This module bridges the persisted [`PlotRegion`] document payload to the
//! deterministic `mathcrab-plot` engine: it resolves inline axis-limit
//! expressions against the live worksheet environment, evaluates and lays out
//! the plot into content-local drawing operations, computes editable inline
//! placeholder boxes, performs field hit-testing, converts pointer positions
//! to axis-unit hover readouts, and applies inline placeholder edits.
//!
//! No egui/eframe types appear here so plot evaluation, inline placeholder
//! layout, live upstream recalculation, trace splitting and hover math are
//! fully unit-testable without a display.

use mathcrab_core::{Environment, Number, Value, is_valid_identifier, lookup_unit_info};
use mathcrab_document::{PlotRegion, RegionKind};
use mathcrab_plot::{
    AxisOverrideExpressions, AxisScale, AxisSpec, Color, EvaluatedPlot, Plot, PlotDrawOp, PlotKind,
    PlotLayoutOptions, PlotLimits, PlotScene, Rect as PlotRect, Stroke, TraceSpec,
    evaluate_plot_with_env, layout_plot, resolve_axis_expressions,
};

use crate::render_bridge::{Point, Rect};

/// Default XY plot content width in points (excluding region padding).
pub const DEFAULT_XY_WIDTH_PT: f32 = 300.0;
/// Default XY plot content height in points (excluding region padding).
pub const DEFAULT_XY_HEIGHT_PT: f32 = 230.0;
/// Default polar plot content width in points (excluding region padding).
pub const DEFAULT_POLAR_WIDTH_PT: f32 = 250.0;
/// Default polar plot content height in points (excluding region padding).
pub const DEFAULT_POLAR_HEIGHT_PT: f32 = 250.0;
/// Default contour plot content width in points (excluding region padding).
pub const DEFAULT_CONTOUR_WIDTH_PT: f32 = 320.0;
/// Default contour plot content height in points (excluding region padding).
pub const DEFAULT_CONTOUR_HEIGHT_PT: f32 = 260.0;
/// Default 3D plot content width in points (excluding region padding).
pub const DEFAULT_PLOT3D_WIDTH_PT: f32 = 320.0;
/// Default 3D plot content height in points (excluding region padding).
pub const DEFAULT_PLOT3D_HEIGHT_PT: f32 = 280.0;

/// Minimum plot content width accepted for interactive resizing.
pub const MIN_PLOT_WIDTH_PT: f32 = 180.0;
/// Minimum plot content height accepted for interactive resizing.
pub const MIN_PLOT_HEIGHT_PT: f32 = 140.0;

/// Inline placeholder height in document points.
const FIELD_HEIGHT: f32 = 13.0;
/// Minimum inline placeholder height used when many traces are packed in.
const MIN_FIELD_HEIGHT: f32 = 2.0;
/// Vertical gap between stacked inline placeholders.
const FIELD_GAP: f32 = 2.0;
/// Extra horizontal breathing room inside a field around its text.
const FIELD_TEXT_PAD: f32 = 12.0;
/// Width of the trace color swatch painted before a trace expression.
const TRACE_SWATCH_WIDTH: f32 = 8.0;
/// Padding above and below the trace expression strip.
const TRACE_STRIP_PAD: f32 = 2.0;
/// Distance below the X-axis tick labels reserved for the X limit row.
const X_LIMIT_OFFSET: f32 = 17.0;
/// Nominal font size used to estimate field text widths.
const FIELD_ESTIMATE_FONT_SIZE: f32 = 8.5;
/// Plot layout geometry shared with the deterministic plot engine.
const PLOT_OUTER_MARGIN: f32 = 6.0;
const PLOT_FONT_SIZE: f32 = 9.0;
const PLOT_TITLE_FONT_SIZE: f32 = 11.0;
const PLOT_TICK_LENGTH: f32 = 3.0;
const PLOT_LABEL_GAP: f32 = 3.0;
const PLOT_AXIS_LINE_WIDTH: f32 = 0.8;
const PLOT_BAR_WIDTH_RATIO: f32 = 0.8;
/// Gap reserved between external Y-limit labels and the chart's tick labels.
const Y_LIMIT_RESERVE_GAP: f32 = 5.0;

/// Identifies one editable inline placeholder on a plot region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlotFieldId {
    /// Shared X-axis (or polar θ-axis) expression.
    XExpression,
    /// Y expression for XY plots or radius expression for polar plots.
    TraceY(usize),
    /// Primary X (or angular) minimum expression.
    XMin,
    /// Primary X (or angular) second-tick step expression.
    XTickStep,
    /// Primary X (or angular) maximum expression.
    XMax,
    /// Primary Y (or radial) minimum expression.
    YMin,
    /// Primary Y (or radial) second-tick step expression.
    YTickStep,
    /// Primary Y (or radial) maximum expression.
    YMax,
}

impl PlotFieldId {
    /// True for axis limit fields (`min`, `tick`, `max`).
    pub fn is_limit(self) -> bool {
        matches!(
            self,
            Self::XMin | Self::XTickStep | Self::XMax | Self::YMin | Self::YTickStep | Self::YMax
        )
    }

    /// True for trace expression fields.
    pub fn is_trace(self) -> bool {
        matches!(self, Self::TraceY(_))
    }

    /// Human-readable category used in accessible names and tooltips.
    pub fn category(self, kind: PlotKind) -> &'static str {
        match self {
            Self::XExpression => {
                if kind == PlotKind::Polar {
                    "θ expression"
                } else {
                    "X expression"
                }
            }
            Self::TraceY(index) => match kind {
                PlotKind::Polar => {
                    if index == 0 {
                        "r expression"
                    } else {
                        "r expression (additional trace)"
                    }
                }
                PlotKind::Contour => {
                    if index == 0 {
                        "Z expression"
                    } else {
                        "Z expression (additional trace)"
                    }
                }
                PlotKind::Plot3D => {
                    if index == 0 {
                        "3D expression"
                    } else {
                        "3D expression (additional trace)"
                    }
                }
                PlotKind::Xy => {
                    if index == 0 {
                        "Y expression"
                    } else {
                        "Y expression (additional trace)"
                    }
                }
            },
            Self::XMin => {
                if kind == PlotKind::Polar {
                    "θ minimum expression"
                } else {
                    "X minimum expression"
                }
            }
            Self::XTickStep => {
                if kind == PlotKind::Polar {
                    "θ second-tick expression"
                } else {
                    "X second-tick expression"
                }
            }
            Self::XMax => {
                if kind == PlotKind::Polar {
                    "θ maximum expression"
                } else {
                    "X maximum expression"
                }
            }
            Self::YMin => {
                if kind == PlotKind::Polar {
                    "r minimum expression"
                } else {
                    "Y minimum expression"
                }
            }
            Self::YTickStep => {
                if kind == PlotKind::Polar {
                    "r second-tick expression"
                } else {
                    "Y second-tick expression"
                }
            }
            Self::YMax => {
                if kind == PlotKind::Polar {
                    "r maximum expression"
                } else {
                    "Y maximum expression"
                }
            }
        }
    }
}

/// One laid-out inline placeholder box in plot content-local points.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotFieldBox {
    /// Stable field identifier for editing and hit-testing.
    pub id: PlotFieldId,
    /// Accessible label (for example `"Y expression"`).
    pub label: String,
    /// Static prefix painted before the value (for example `"y = "`).
    pub prefix: String,
    /// Current persisted expression text, or empty when unset.
    pub value: String,
    /// Placeholder text painted when the field is empty.
    pub placeholder: String,
    /// Content-local bounding rectangle in document points.
    pub rect: Rect,
    /// Optional trace color swatch for trace-expression fields.
    pub swatch: Option<Color>,
}

/// Hover coordinate readout in axis units.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotHover {
    /// Pointer position in plot content-local points.
    pub content_point: Point,
    /// Formatted live coordinate readout.
    pub readout: String,
    /// Primary/major coordinate value (X for XY, radius for polar).
    pub x_value: f64,
    /// Secondary coordinate value (Y for XY, angle for polar).
    pub y_value: f64,
    /// Optional display unit for the first coordinate.
    pub x_unit: Option<String>,
    /// Optional display unit for the second coordinate.
    pub y_unit: Option<String>,
}

/// Result of evaluating and laying out one plot region.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotRenderData {
    /// Shifted drawing operations in plot content-local document points.
    pub scene: PlotScene,
    /// Evaluated plot model when evaluation succeeded.
    pub evaluated: Option<EvaluatedPlot>,
    /// Inline placeholder boxes in plot content-local points.
    pub fields: Vec<PlotFieldBox>,
    /// Evaluation/layout error message when rendering failed.
    pub error: Option<String>,
}

impl PlotRenderData {
    /// Plot area rectangle in plot content-local points.
    pub fn plot_area(&self) -> PlotRect {
        self.scene.plot_area
    }

    /// Whether evaluation/layout succeeded without errors.
    pub fn is_ok(&self) -> bool {
        self.error.is_none()
    }
}

/// Collect all non-empty trace and axis expressions of a plot region.
///
/// Used for dependency tracking and spec cache keys so edits to any plot
/// expression invalidate the region in the incremental engine graph.
pub fn plot_region_expressions(region: &PlotRegion) -> Vec<String> {
    let mut expressions = Vec::new();
    let mut push = |value: &Option<String>| {
        if let Some(value) = value
            && !value.trim().is_empty()
        {
            expressions.push(value.clone());
        }
    };
    push(&region.x_expression);
    push(&region.axis_expressions.x_min);
    push(&region.axis_expressions.x_max);
    push(&region.axis_expressions.x_tick_step);
    push(&region.axis_expressions.y_min);
    push(&region.axis_expressions.y_max);
    push(&region.axis_expressions.y_tick_step);
    for trace in &region.plot.traces {
        push(&trace.x_expr);
        push(&trace.y_expr);
        push(&trace.r_expr);
        push(&trace.theta_expr);
        push(&trace.data_expr);
    }
    expressions
}

/// Default content size for a new plot of `kind`.
pub fn default_plot_size(kind: PlotKind) -> (f32, f32) {
    match kind {
        PlotKind::Xy => (DEFAULT_XY_WIDTH_PT, DEFAULT_XY_HEIGHT_PT),
        PlotKind::Polar => (DEFAULT_POLAR_WIDTH_PT, DEFAULT_POLAR_HEIGHT_PT),
        PlotKind::Contour => (DEFAULT_CONTOUR_WIDTH_PT, DEFAULT_CONTOUR_HEIGHT_PT),
        PlotKind::Plot3D => (DEFAULT_PLOT3D_WIDTH_PT, DEFAULT_PLOT3D_HEIGHT_PT),
    }
}

/// Content-local geometry occupied by the rendered plot scene.
///
/// The plot scene itself spans the full content width (so the chart canvas
/// uses ~85-90% of the region width). When axis expressions are visible, a
/// compact strip above the scene holds the trace expressions and a small strip
/// below holds the X/θ expression. Returns a rectangle with the same origin
/// as the content when the plot is too small to reserve strips.
pub fn plot_scene_inner_rect(content_width: f32, content_height: f32) -> Rect {
    let width = finite_non_negative(content_width);
    let height = finite_non_negative(content_height);
    Rect::new(0.0, 0.0, width, height)
}

fn finite_non_negative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn field_row_height(height: f32) -> f32 {
    (height * 0.065).clamp(7.0, FIELD_HEIGHT)
}

fn field_gap(height: f32) -> f32 {
    (height * 0.008).clamp(1.0, FIELD_GAP)
}

fn trace_slot_count(region: &PlotRegion) -> usize {
    region.plot.traces.len().max(1)
}

fn trace_strip_height(region: &PlotRegion, height: f32) -> f32 {
    if !region.show_axis_expressions {
        return 0.0;
    }
    let rows = trace_slot_count(region);
    let row_h = field_row_height(height);
    let gap = field_gap(height);
    let ideal = 2.0 * TRACE_STRIP_PAD + rows as f32 * row_h + rows.saturating_sub(1) as f32 * gap;
    let cap = (height * 0.38)
        .max(row_h + 2.0 * TRACE_STRIP_PAD)
        .min(height * 0.6);
    ideal.min(cap)
}

fn bottom_strip_height(region: &PlotRegion, height: f32) -> f32 {
    if !region.show_axis_expressions {
        return 0.0;
    }
    let row_h = field_row_height(height);
    (2.0 * row_h - 4.4 + 1.0)
        .max(10.0)
        .min((height * 0.25).max(4.0))
}

fn plot_scene_rect_for_region(region: &PlotRegion, width: f32, height: f32) -> Rect {
    let width = finite_non_negative(width);
    let height = finite_non_negative(height);
    if !region.show_axis_expressions {
        return Rect::new(0.0, 0.0, width, height);
    }
    let top = trace_strip_height(region, height);
    let bottom = bottom_strip_height(region, height);
    let scene_height = (height - top - bottom).max(0.0);
    Rect::new(0.0, top, width, scene_height)
}

/// Approximate plot area used for standalone field layout and error states.
fn estimated_plot_area(region: &PlotRegion, scene: Rect) -> PlotRect {
    let left = 30.0_f32.min(scene.width * 0.35);
    let right = 6.0_f32.min(scene.width * 0.1);
    let title = region.plot.title.trim();
    let top = 6.0 + if title.is_empty() { 0.0 } else { 15.0 };
    let bottom = 30.0_f32.min(scene.height * 0.35);
    let width = (scene.width - left - right).max(10.0);
    let height = (scene.height - top - bottom).max(10.0);
    PlotRect::new(
        f64::from(scene.x + left),
        f64::from(scene.y + top),
        f64::from(width),
        f64::from(height),
    )
}

fn fit_rows(available: f32, count: usize, ideal_height: f32, ideal_gap: f32) -> (f32, f32) {
    if count == 0 {
        return (ideal_height, ideal_gap);
    }
    let n = count as f32;
    if ideal_height * n + ideal_gap * (n - 1.0) <= available {
        return (ideal_height, ideal_gap);
    }
    let mut gap = ideal_gap;
    let mut height = (available - gap * (n - 1.0)) / n;
    if height < 3.0 {
        gap = 0.0;
        height = available / n;
    }
    (height.max(0.1), gap.max(0.0))
}

fn clamp_field_rect(rect: Rect, width: f32, height: f32) -> Rect {
    let x = rect.x.clamp(0.0, width.max(0.0));
    let y = rect.y.clamp(0.0, height.max(0.0));
    let w = rect.width.min((width - x).max(0.0)).max(0.1);
    let h = rect.height.min((height - y).max(0.0)).max(0.1);
    Rect::new(x, y, w, h)
}

fn estimated_text_width(text: &str) -> f32 {
    mathcrab_plot::measure_text(text, f64::from(FIELD_ESTIMATE_FONT_SIZE)).width as f32
}

fn y_limit_field_width(display: &str, content_width: f32) -> f32 {
    let max_width = (finite_non_negative(content_width) * 0.35).max(22.0);
    (estimated_text_width(display) + FIELD_TEXT_PAD).clamp(22.0, max_width)
}

/// Left margin width reserved for non-empty custom Y/r limit expressions.
///
/// Empty `min`/`tick`/`max` placeholders remain compact fields inside the chart
/// and are only shown while the plot is selected, so they reserve no space.
fn y_limit_reserve_width(region: &PlotRegion, content_width: f32) -> f32 {
    if !region.show_axis_expressions {
        return 0.0;
    }
    let mut widest = 0.0_f32;
    for value in [
        region.axis_expressions.y_min.as_deref(),
        region.axis_expressions.y_tick_step.as_deref(),
        region.axis_expressions.y_max.as_deref(),
    ] {
        let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
            continue;
        };
        widest = widest.max(y_limit_field_width(value, content_width));
    }
    if widest > 0.0 {
        widest + Y_LIMIT_RESERVE_GAP
    } else {
        0.0
    }
}

fn y_axis_has_visible_label(region: &PlotRegion) -> bool {
    let Some(mut axis) = region.plot.y_axes.first().cloned() else {
        return false;
    };
    let base = match region.plot.kind {
        PlotKind::Polar => "r",
        _ => "y",
    };
    ensure_unit_aware_label(&mut axis, base);
    axis.label
        .as_deref()
        .is_some_and(|label| !label.trim().is_empty())
}

/// Left edge of the external Y/r limit label band, placed just outside the
/// rotated axis label (when present) and to the left of the tick labels.
fn y_limit_label_left(region: &PlotRegion) -> f32 {
    if y_axis_has_visible_label(region) {
        PLOT_OUTER_MARGIN + PLOT_FONT_SIZE * 0.8 + PLOT_FONT_SIZE * 1.05 * 0.5 + 2.5
    } else {
        PLOT_OUTER_MARGIN + 2.5
    }
}

/// Compute editable inline placeholder boxes for `region` and content size.
pub fn layout_plot_fields(
    region: &PlotRegion,
    content_width: f32,
    content_height: f32,
) -> Vec<PlotFieldBox> {
    let width = finite_non_negative(content_width);
    let height = finite_non_negative(content_height);
    let scene = plot_scene_rect_for_region(region, width, height);
    let area = estimated_plot_area(region, scene);
    layout_plot_fields_for_area(region, width, height, area)
}

fn layout_plot_fields_for_area(
    region: &PlotRegion,
    width: f32,
    height: f32,
    area: PlotRect,
) -> Vec<PlotFieldBox> {
    if !region.show_axis_expressions {
        return Vec::new();
    }
    let kind = region.plot.kind;
    let x_label = match kind {
        PlotKind::Xy | PlotKind::Contour | PlotKind::Plot3D => "x",
        PlotKind::Polar => "θ",
    };
    let row_h = field_row_height(height);
    let gap = field_gap(height);
    let strip_h = trace_strip_height(region, height);
    let mut fields = Vec::new();

    // Compact trace expression strip above the chart canvas.
    let trace_count = trace_slot_count(region);
    let available_strip = (strip_h - 2.0 * TRACE_STRIP_PAD).max(1.0);
    let (trace_row_h, trace_gap) = fit_rows(available_strip, trace_count, row_h, gap);
    for index in 0..trace_count {
        let color = region
            .plot
            .traces
            .get(index)
            .map_or_else(|| Color::palette(index), |trace| trace.color);
        let value = region
            .plot
            .traces
            .get(index)
            .map(|trace| trace_value_text(kind, trace))
            .unwrap_or_default();
        let placeholder = match kind {
            PlotKind::Polar => "r(θ)".to_string(),
            PlotKind::Contour => "f(x,y) or M".to_string(),
            PlotKind::Plot3D => "f(x,y) or CreateMesh(...)".to_string(),
            PlotKind::Xy => "y(x)".to_string(),
        };
        let display = if value.trim().is_empty() {
            placeholder.as_str()
        } else {
            value.as_str()
        };
        let field_width = (estimated_text_width(display) + TRACE_SWATCH_WIDTH + FIELD_TEXT_PAD)
            .clamp(28.0, (width - 8.0).max(20.0));
        let y = TRACE_STRIP_PAD + trace_row_h * index as f32 + trace_gap * index as f32;
        let rect = clamp_field_rect(Rect::new(4.0, y, field_width, trace_row_h), width, height);
        fields.push(PlotFieldBox {
            id: PlotFieldId::TraceY(index),
            label: format!(
                "{} (trace {})",
                PlotFieldId::TraceY(index).category(kind),
                index + 1
            ),
            prefix: String::new(),
            value,
            placeholder,
            rect,
            swatch: Some(color),
        });
    }

    let plot_left = area.x as f32;
    let plot_top = area.y as f32;
    let plot_right = area.right() as f32;
    let plot_bottom = area.bottom() as f32;
    let plot_width = (plot_right - plot_left).max(1.0);
    let plot_height = (plot_bottom - plot_top).max(1.0);

    // Inline axis-limit edit fields sit just inside the axis ends.
    let limit_height = row_h
        .min(((plot_height - 6.0) / 3.0).max(MIN_FIELD_HEIGHT))
        .max(MIN_FIELD_HEIGHT);
    let limit_width = |display: &str| -> f32 {
        (estimated_text_width(display) + FIELD_TEXT_PAD)
            .clamp(22.0, (plot_width * 0.35).max(18.0))
            .min((width - plot_left - 4.0).max(18.0))
    };
    let y_limit_specs = [
        (
            PlotFieldId::YMax,
            region.axis_expressions.y_max.clone().unwrap_or_default(),
            "max",
            plot_top + 2.0,
        ),
        (
            PlotFieldId::YTickStep,
            region
                .axis_expressions
                .y_tick_step
                .clone()
                .unwrap_or_default(),
            "tick",
            plot_top + (plot_height - limit_height) * 0.5,
        ),
        (
            PlotFieldId::YMin,
            region.axis_expressions.y_min.clone().unwrap_or_default(),
            "min",
            plot_bottom - limit_height - 2.0,
        ),
    ];
    // Non-empty custom min/tick/max expressions sit outside the chart border
    // in the reserved left band so they never overlap plotted curves. Empty
    // placeholders stay compact fields just inside the axis ends and are only
    // visible while selected.
    let y_limit_left = y_limit_label_left(region);
    for (id, value, placeholder, y) in y_limit_specs {
        let has_value = !value.trim().is_empty();
        let display = if has_value {
            value.as_str()
        } else {
            placeholder
        };
        let (x, field_width) = if has_value {
            (y_limit_left, y_limit_field_width(display, width))
        } else {
            (plot_left + 3.0, limit_width(display))
        };
        let rect = clamp_field_rect(Rect::new(x, y, field_width, limit_height), width, height);
        fields.push(PlotFieldBox {
            id,
            label: id.category(kind).to_string(),
            prefix: String::new(),
            value,
            placeholder: placeholder.to_string(),
            rect,
            swatch: None,
        });
    }

    // X/θ limits sit right below the tick labels; the X/θ expression is
    // centered on the next row under the X-axis.
    let x_limits_y = (plot_bottom + X_LIMIT_OFFSET)
        .min((height - 4.0).max(0.0))
        .max(0.0);
    let available_bottom = (height - x_limits_y).max(2.0);
    let x_row_h = ((available_bottom - 2.0) / 2.0)
        .clamp(MIN_FIELD_HEIGHT, row_h)
        .min(row_h);
    let x_limit_specs = [
        (
            PlotFieldId::XMin,
            region.axis_expressions.x_min.clone().unwrap_or_default(),
            "min",
            0.0_f32, // left aligned
        ),
        (
            PlotFieldId::XTickStep,
            region
                .axis_expressions
                .x_tick_step
                .clone()
                .unwrap_or_default(),
            "tick",
            0.5_f32, // centered
        ),
        (
            PlotFieldId::XMax,
            region.axis_expressions.x_max.clone().unwrap_or_default(),
            "max",
            1.0_f32, // right aligned
        ),
    ];
    let x_limit_width = |display: &str| -> f32 {
        (estimated_text_width(display) + FIELD_TEXT_PAD)
            .clamp(22.0, (plot_width / 3.0 - 2.0).max(12.0))
    };
    for (id, value, placeholder, alignment) in x_limit_specs {
        let display = if value.trim().is_empty() {
            placeholder
        } else {
            value.as_str()
        };
        let field_width = x_limit_width(display);
        let x = if alignment <= 0.0 {
            plot_left
        } else if alignment >= 1.0 {
            plot_right - field_width
        } else {
            plot_left + (plot_width - field_width) * 0.5
        };
        let rect = clamp_field_rect(
            Rect::new(x, x_limits_y, field_width, x_row_h),
            width,
            height,
        );
        fields.push(PlotFieldBox {
            id,
            label: id.category(kind).to_string(),
            prefix: String::new(),
            value,
            placeholder: placeholder.to_string(),
            rect,
            swatch: None,
        });
    }

    let x_expr_value = region.x_expression.clone().unwrap_or_default();
    let x_expr_display = if x_expr_value.trim().is_empty() {
        x_label
    } else {
        x_expr_value.as_str()
    };
    let x_expr_width = (estimated_text_width(x_expr_display) + FIELD_TEXT_PAD)
        .clamp(28.0, (plot_width * 0.5).max(24.0));
    let x_expr_y = x_limits_y + x_row_h + 2.0;
    let x_expr_x = plot_left + (plot_width - x_expr_width) * 0.5;
    let rect = clamp_field_rect(
        Rect::new(x_expr_x, x_expr_y, x_expr_width, x_row_h),
        width,
        height,
    );
    fields.push(PlotFieldBox {
        id: PlotFieldId::XExpression,
        label: PlotFieldId::XExpression.category(kind).to_string(),
        prefix: String::new(),
        value: x_expr_value,
        placeholder: x_label.to_string(),
        rect,
        swatch: None,
    });

    fields
}

/// Ordered inline fields for Tab / Shift+Tab traversal inside a plot.
///
/// Visits trace expressions in order, then the shared X/θ expression, then
/// X/θ limits and finally Y/r limits.
pub fn plot_field_order(region: &PlotRegion) -> Vec<PlotFieldId> {
    if !region.show_axis_expressions {
        return Vec::new();
    }
    let mut order: Vec<PlotFieldId> = (0..trace_slot_count(region))
        .map(PlotFieldId::TraceY)
        .collect();
    order.push(PlotFieldId::XExpression);
    order.extend([
        PlotFieldId::XMin,
        PlotFieldId::XTickStep,
        PlotFieldId::XMax,
        PlotFieldId::YMin,
        PlotFieldId::YTickStep,
        PlotFieldId::YMax,
    ]);
    order
}

fn trace_value_text(kind: PlotKind, trace: &TraceSpec) -> String {
    match kind {
        PlotKind::Xy => trace.y_expr.clone().unwrap_or_default(),
        PlotKind::Polar => trace.r_expr.clone().unwrap_or_default(),
        PlotKind::Contour | PlotKind::Plot3D => trace.data_expr.clone().unwrap_or_default(),
    }
}

/// Return the current inline expression text for `id`.
pub fn field_value(region: &PlotRegion, id: PlotFieldId) -> String {
    match id {
        PlotFieldId::XExpression => region.x_expression.clone().unwrap_or_default(),
        PlotFieldId::TraceY(index) => region
            .plot
            .traces
            .get(index)
            .map(|trace| trace_value_text(region.plot.kind, trace))
            .unwrap_or_default(),
        PlotFieldId::XMin => region.axis_expressions.x_min.clone().unwrap_or_default(),
        PlotFieldId::XTickStep => region
            .axis_expressions
            .x_tick_step
            .clone()
            .unwrap_or_default(),
        PlotFieldId::XMax => region.axis_expressions.x_max.clone().unwrap_or_default(),
        PlotFieldId::YMin => region.axis_expressions.y_min.clone().unwrap_or_default(),
        PlotFieldId::YTickStep => region
            .axis_expressions
            .y_tick_step
            .clone()
            .unwrap_or_default(),
        PlotFieldId::YMax => region.axis_expressions.y_max.clone().unwrap_or_default(),
    }
}

fn clean_expression(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Split a comma-separated expression list at top-level commas only.
///
/// Parentheses, brackets and braces protect nested commas (for example
/// `max(x, 1)` or `[1, 2, 3]`). Empty segments are discarded; an all-empty
/// input returns a single empty segment so one trace slot remains.
pub fn split_plot_expressions(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for ch in input.chars() {
        match ch {
            '(' | '[' | '{' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' => {
                depth = (depth - 1).max(0);
                current.push(ch);
            }
            ',' if depth == 0 => {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_string());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        parts.push(trimmed.to_string());
    }
    if parts.is_empty() {
        parts.push(String::new());
    }
    parts
}

/// Apply an inline placeholder edit to `region`.
///
/// Editing [`PlotFieldId::TraceY`] with top-level comma-separated expressions
/// splits the list into multiple traces (Mathcad comma convention), preserving
/// style and assigning deterministic palette colors. Editing other fields
/// stores the trimmed expression or clears it when empty.
pub fn set_field_value(region: &mut PlotRegion, id: PlotFieldId, value: &str) {
    match id {
        PlotFieldId::XExpression => region.x_expression = clean_expression(value),
        PlotFieldId::XMin => region.axis_expressions.x_min = clean_expression(value),
        PlotFieldId::XTickStep => region.axis_expressions.x_tick_step = clean_expression(value),
        PlotFieldId::XMax => region.axis_expressions.x_max = clean_expression(value),
        PlotFieldId::YMin => region.axis_expressions.y_min = clean_expression(value),
        PlotFieldId::YTickStep => region.axis_expressions.y_tick_step = clean_expression(value),
        PlotFieldId::YMax => region.axis_expressions.y_max = clean_expression(value),
        PlotFieldId::TraceY(index) => {
            let kind = region.plot.kind;
            while region.plot.traces.len() <= index {
                region.plot.traces.push(TraceSpec {
                    color: Color::palette(region.plot.traces.len()),
                    ..TraceSpec::default()
                });
            }
            if kind == PlotKind::Contour {
                set_trace_expression(&mut region.plot.traces[index], kind, value);
                return;
            }
            let template = region.plot.traces[index].clone();
            let expressions = split_plot_expressions(value);
            set_trace_expression(&mut region.plot.traces[index], kind, &expressions[0]);
            // A single expression edits only its own trace (never deletes other
            // traces). Top-level comma-separated expressions fill subsequent
            // trace slots or append new ones using the palette colors.
            for (offset, expression) in expressions.iter().enumerate().skip(1) {
                let mut trace = template.clone();
                trace.name = None;
                trace.color = Color::palette(index + offset);
                trace.x_expr = None;
                trace.r_expr = None;
                trace.theta_expr = None;
                trace.data_expr = None;
                trace.domain = mathcrab_plot::TraceDomain::Auto;
                set_trace_expression(&mut trace, kind, expression);
                if index + offset < region.plot.traces.len() {
                    region.plot.traces[index + offset] = trace;
                } else {
                    region.plot.traces.push(trace);
                }
            }
        }
    }
}

fn set_trace_expression(trace: &mut TraceSpec, kind: PlotKind, expression: &str) {
    let cleaned = clean_expression(expression);
    match kind {
        PlotKind::Xy => {
            trace.y_expr = cleaned;
            trace.name = None;
        }
        PlotKind::Polar => {
            trace.r_expr = cleaned;
            trace.name = None;
        }
        PlotKind::Contour | PlotKind::Plot3D => {
            trace.data_expr = cleaned;
            trace.name = None;
        }
    }
}

/// Append a fresh empty trace slot with the next palette color.
///
/// A newly created plot stores no traces yet but still shows one editable
/// inline trace row. Adding a trace to such a plot materialises that row as
/// trace 0 and appends the new trace 1 so the action always adds a visible
/// slot.
pub fn add_trace(region: &mut PlotRegion) {
    if region.plot.traces.is_empty() {
        region.plot.traces.push(TraceSpec {
            color: Color::palette(0),
            ..TraceSpec::default()
        });
    }
    let index = region.plot.traces.len();
    region.plot.traces.push(TraceSpec {
        color: Color::palette(index),
        ..TraceSpec::default()
    });
}

/// Remove one trace when more than one trace exists.
pub fn remove_trace(region: &mut PlotRegion, index: usize) -> bool {
    if index >= region.plot.traces.len() {
        return false;
    }
    if region.plot.traces.len() == 1 {
        // Keep one empty placeholder trace so the inline Y field stays usable.
        region.plot.traces[0] = TraceSpec {
            color: Color::palette(0),
            ..TraceSpec::default()
        };
        return true;
    }
    region.plot.traces.remove(index);
    true
}

/// Find the inline placeholder box containing `point` (content-local points).
pub fn pick_field(data: &PlotRenderData, point: Point) -> Option<PlotFieldId> {
    data.fields
        .iter()
        .rev()
        .find(|field| field.rect.contains(point))
        .map(|field| field.id)
}

/// Whether an inline field is drawn and interactive for the plot selection
/// state. Empty axis-limit placeholders stay hidden until the plot is selected.
pub fn field_is_visible(field: &PlotFieldBox, selected: bool) -> bool {
    !field.id.is_limit() || selected || !field.value.trim().is_empty()
}

/// Build a lookup environment from the worksheet's evaluated definitions.
///
/// Walking regions in reading order matches the worksheet evaluation scope:
/// definitions and function definitions are reconstructed from the cached
/// evaluation results (or live editor parse states) up to each plot region.
/// This is used by [`crate::domain`] so plot trace expressions and axis-limit
/// placeholders evaluate against the same upstream values as math regions.
pub fn environment_for_region(
    worksheet: &mathcrab_document::Worksheet,
    region_id: u64,
    evaluations: &std::collections::BTreeMap<u64, crate::recalc::RegionEvaluation>,
    editor: Option<&crate::session::EditorSession>,
) -> Environment {
    environment_for_region_with_base(worksheet, region_id, evaluations, editor, None)
}

/// Build a lookup environment up to `region_id`, also evaluating interactive
/// control bindings and worksheet-relative includes from `base_dir`.
pub fn environment_for_region_with_base(
    worksheet: &mathcrab_document::Worksheet,
    region_id: u64,
    evaluations: &std::collections::BTreeMap<u64, crate::recalc::RegionEvaluation>,
    editor: Option<&crate::session::EditorSession>,
    base_dir: Option<&std::path::Path>,
) -> Environment {
    let mut env = Environment::new();
    for region in worksheet.evaluation_order() {
        match &region.kind {
            RegionKind::Math(statement) => {
                let effective = if let Some(editor) = editor {
                    match editor.region_parse_state(region.id) {
                        Some(crate::session::ParseState::Valid(parsed)) => Some(parsed.clone()),
                        Some(crate::session::ParseState::Invalid(_)) => {
                            editor.region_last_valid_statement(region.id).cloned()
                        }
                        Some(crate::session::ParseState::Empty) => None,
                        None => Some(statement.clone()),
                    }
                } else {
                    Some(statement.clone())
                };
                if let Some(effective) = effective
                    && let Some(Ok(value)) = evaluations
                        .get(&region.id)
                        .and_then(|eval| eval.result.as_ref())
                {
                    match &effective {
                        mathcrab_core::Statement::Define { name, .. }
                        | mathcrab_core::Statement::GlobalDefine { name, .. }
                        | mathcrab_core::Statement::DefineFunction { name, .. } => {
                            env.define(name.clone(), value.clone());
                        }
                        mathcrab_core::Statement::Evaluate(_)
                        | mathcrab_core::Statement::SymbolicEval { .. } => {}
                    }
                }
            }
            RegionKind::Control(control) => {
                if let Ok((_, statement)) = crate::controls::control_definition(control) {
                    if let Some(Ok(value)) = evaluations
                        .get(&region.id)
                        .and_then(|eval| eval.result.as_ref())
                        && let mathcrab_core::Statement::Define { name, .. } = &statement
                    {
                        env.define(name.clone(), value.clone());
                    } else {
                        let _ = env.exec(&statement);
                    }
                }
            }
            RegionKind::Include(include) => {
                let resolution = crate::include_sheets::resolve_include(
                    base_dir,
                    &include.path,
                    region.disable_calc,
                );
                for (_, statement) in resolution.definitions {
                    let _ = env.exec(&statement);
                }
            }
            _ => {}
        }
        if region.id == region_id {
            break;
        }
    }
    env
}

fn ensure_unit_aware_label(axis: &mut AxisSpec, base: &str) {
    let explicit = axis
        .label
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty());
    let Some(unit) = axis
        .unit
        .as_deref()
        .map(str::trim)
        .filter(|unit| !unit.is_empty())
    else {
        // Bare default `x`/`y`/`θ`/`r` labels are rendered by the inline plot
        // expression fields instead; suppress the duplicate engine label.
        if explicit.is_none() || explicit == Some(base) {
            axis.label = None;
        } else {
            axis.label = explicit.map(str::to_string);
        }
        return;
    };
    let base_label = explicit.unwrap_or(base);
    if base == "θ" && base_label == "θ" && unit == "deg" {
        // The angular ticks already carry degree signs; a second `θ (deg)`
        // axis title collides with the polar plot title.
        axis.label = None;
        return;
    }
    let suffix = format!("({unit})");
    if base_label == unit || base_label.ends_with(&suffix) {
        axis.label = Some(base_label.to_string());
    } else {
        axis.label = Some(format!("{base_label} ({unit})"));
    }
}

fn filtered_trace(region: &PlotRegion, trace: &TraceSpec) -> bool {
    match region.plot.kind {
        PlotKind::Xy => trace
            .y_expr
            .as_deref()
            .is_some_and(|expression| !expression.trim().is_empty()),
        PlotKind::Polar => trace
            .r_expr
            .as_deref()
            .is_some_and(|expression| !expression.trim().is_empty()),
        PlotKind::Contour | PlotKind::Plot3D => trace
            .data_expr
            .as_deref()
            .is_some_and(|expression| !expression.trim().is_empty()),
    }
}

/// True when the source text mentions a known unit symbol as a standalone
/// identifier (for example `m`, `deg`, `rad`, or `°`).
fn source_has_unit_identifier(source: &str) -> bool {
    let chars: Vec<char> = source.chars().collect();
    let mut identifier = String::new();
    let mut index = 0usize;
    loop {
        let ch = chars.get(index).copied();
        if let Some(ch) = ch
            && (ch.is_alphabetic() || ch == '_' || ch == '°' || ch == 'µ' || ch == 'Ω')
        {
            identifier.push(ch);
            index += 1;
            continue;
        }
        if !identifier.is_empty() {
            let next_non_ws = chars[index..]
                .iter()
                .copied()
                .find(|candidate| !candidate.is_whitespace());
            let is_call = next_non_ws == Some('(');
            if !is_call && lookup_unit_info(&identifier).is_some() {
                return true;
            }
            identifier.clear();
        }
        if ch.is_none() {
            break;
        }
        index += 1;
    }
    false
}

/// Rewrite a bare dimensionless override expression (for example `360` on a
/// degree axis or `2` on a metre axis) so it is evaluated in the axis display
/// unit rather than SI. Explicitly unit-tagged expressions keep their units.
fn display_unit_override(env: &Environment, source: &str, unit: Option<&str>) -> Option<String> {
    let unit = unit?.trim();
    if unit.is_empty() {
        return None;
    }
    let info = lookup_unit_info(unit)?;
    if info.scale.is_affine() || source_has_unit_identifier(source) {
        return None;
    }
    let expr = mathcrab_plot::parse_expression(source).ok()?;
    match env.eval(&expr) {
        Ok(Value::Number(Number::Real(value))) if value.is_finite() => {
            Some(format!("({source}) {unit}"))
        }
        _ => None,
    }
}

fn resolve_axis_overrides_for_axis(
    env: &Environment,
    axis: &mut AxisSpec,
    overrides: AxisOverrideExpressions<'_>,
) -> Result<(), String> {
    let unit = axis.unit.as_deref();
    let min_override = overrides
        .min
        .and_then(|source| display_unit_override(env, source, unit));
    let max_override = overrides
        .max
        .and_then(|source| display_unit_override(env, source, unit));
    let tick_override = overrides
        .tick_step
        .and_then(|source| display_unit_override(env, source, unit));
    let prepared = AxisOverrideExpressions {
        min: min_override.as_deref().or(overrides.min),
        max: max_override.as_deref().or(overrides.max),
        tick_step: tick_override.as_deref().or(overrides.tick_step),
    };
    match resolve_axis_expressions(env, axis, prepared) {
        Ok(resolved) => {
            *axis = resolved;
            Ok(())
        }
        Err(error) => Err(error.to_string()),
    }
}

fn resolve_axis_overrides(
    env: &Environment,
    region: &PlotRegion,
    plot: &mut Plot,
) -> Result<(), String> {
    let expressions = &region.axis_expressions;
    let x_overrides = AxisOverrideExpressions {
        min: expressions.x_min.as_deref(),
        max: expressions.x_max.as_deref(),
        tick_step: expressions.x_tick_step.as_deref(),
    };
    if let Some(axis) = plot.x_axes.first_mut() {
        resolve_axis_overrides_for_axis(env, axis, x_overrides)?;
    }
    let y_overrides = AxisOverrideExpressions {
        min: expressions.y_min.as_deref(),
        max: expressions.y_max.as_deref(),
        tick_step: expressions.y_tick_step.as_deref(),
    };
    if let Some(axis) = plot.y_axes.first_mut() {
        resolve_axis_overrides_for_axis(env, axis, y_overrides)?;
    }
    Ok(())
}

/// Evaluate and lay out `region` against `env` at the given content size.
///
/// Inline empty trace slots and axis placeholders are retained in the returned
/// field geometry; traces without a value expression are skipped during plot
/// evaluation so a freshly inserted plot still renders axes and placeholders.
pub fn evaluate_plot_region(
    region: &PlotRegion,
    env: &Environment,
    content_width: f32,
    content_height: f32,
) -> PlotRenderData {
    let width = finite_non_negative(content_width);
    let height = finite_non_negative(content_height);
    let scene_rect = plot_scene_rect_for_region(region, width, height);

    let mut eval_plot = region.plot.clone();
    let (x_base, y_base) = match eval_plot.kind {
        PlotKind::Xy | PlotKind::Contour | PlotKind::Plot3D => ("x", "y"),
        PlotKind::Polar => ("θ", "r"),
    };
    for axis in &mut eval_plot.x_axes {
        ensure_unit_aware_label(axis, x_base);
    }
    for axis in &mut eval_plot.y_axes {
        ensure_unit_aware_label(axis, y_base);
    }

    let active_hint = region
        .x_expression
        .as_deref()
        .map(str::trim)
        .filter(|hint| !hint.is_empty() && is_valid_identifier(hint));
    let default_parameter = match eval_plot.kind {
        PlotKind::Xy | PlotKind::Contour | PlotKind::Plot3D => "x",
        PlotKind::Polar => "theta",
    };
    if let Some(hint) = active_hint
        && hint != default_parameter
        && hint != "θ"
    {
        for trace in &mut eval_plot.traces {
            if trace.parameter.is_none() {
                trace.parameter = Some(hint.to_string());
            }
        }
    }
    eval_plot
        .traces
        .retain(|trace| filtered_trace(region, trace));

    region.bind_defined_abscissa(env, &mut eval_plot);

    if let Err(error) = resolve_axis_overrides(env, region, &mut eval_plot) {
        return plot_error_render(region, width, height, scene_rect, error);
    }

    if scene_rect.width < 20.0 || scene_rect.height < 20.0 {
        return plot_error_render(
            region,
            width,
            height,
            scene_rect,
            "plot region is too small for axes and labels".to_string(),
        );
    }
    let y_limit_reserve = y_limit_reserve_width(region, width);
    let options = PlotLayoutOptions {
        width: f64::from(scene_rect.width),
        height: f64::from(scene_rect.height),
        outer_margin: f64::from(PLOT_OUTER_MARGIN),
        extra_left_margin: f64::from(y_limit_reserve),
        font_size: f64::from(PLOT_FONT_SIZE),
        title_font_size: f64::from(PLOT_TITLE_FONT_SIZE),
        tick_length: f64::from(PLOT_TICK_LENGTH),
        label_gap: f64::from(PLOT_LABEL_GAP),
        axis_line_width: f64::from(PLOT_AXIS_LINE_WIDTH),
        bar_width_ratio: f64::from(PLOT_BAR_WIDTH_RATIO),
    };
    let evaluated = match evaluate_plot_with_env(&eval_plot, env, &PlotLimits::default()) {
        Ok(evaluated) => evaluated,
        Err(error) => {
            return plot_error_render(region, width, height, scene_rect, error.to_string());
        }
    };
    let scene = match layout_plot(&evaluated, &options) {
        Ok(scene) => scene,
        Err(error) => {
            return plot_error_render(region, width, height, scene_rect, error.to_string());
        }
    };
    let scene = shift_scene(scene, scene_rect.x, scene_rect.y, width, height);
    let fields = layout_plot_fields_for_area(region, width, height, scene.plot_area);
    PlotRenderData {
        scene,
        evaluated: Some(evaluated),
        fields,
        error: None,
    }
}

fn plot_error_render(
    region: &PlotRegion,
    width: f32,
    height: f32,
    scene_rect: Rect,
    error: String,
) -> PlotRenderData {
    let area = estimated_plot_area(region, scene_rect);
    let fields = layout_plot_fields_for_area(region, width, height, area);
    let scene = PlotScene {
        width: f64::from(width),
        height: f64::from(height),
        plot_area: area,
        ops: Vec::new(),
    };
    PlotRenderData {
        scene,
        evaluated: None,
        fields,
        error: Some(error),
    }
}

fn shift_point(point: mathcrab_plot::Point, dx: f64, dy: f64) -> mathcrab_plot::Point {
    mathcrab_plot::Point::new(point.x + dx, point.y + dy)
}

fn shift_rect(rect: PlotRect, dx: f64, dy: f64) -> PlotRect {
    PlotRect::new(rect.x + dx, rect.y + dy, rect.width, rect.height)
}

fn shift_stroke(stroke: Stroke) -> Stroke {
    stroke
}

fn shift_scene(scene: PlotScene, dx: f32, dy: f32, width: f32, height: f32) -> PlotScene {
    let dx = f64::from(dx);
    let dy = f64::from(dy);
    let mut ops = Vec::with_capacity(scene.ops.len());
    for op in scene.ops {
        let shifted = match op {
            PlotDrawOp::Polyline { points, stroke } => PlotDrawOp::Polyline {
                points: points.into_iter().map(|p| shift_point(p, dx, dy)).collect(),
                stroke: shift_stroke(stroke),
            },
            PlotDrawOp::Point {
                center,
                symbol,
                size,
                color,
            } => PlotDrawOp::Point {
                center: shift_point(center, dx, dy),
                symbol,
                size,
                color,
            },
            PlotDrawOp::Bar { rect, color } => PlotDrawOp::Bar {
                rect: shift_rect(rect, dx, dy),
                color,
            },
            PlotDrawOp::Marker { from, to, stroke } => PlotDrawOp::Marker {
                from: shift_point(from, dx, dy),
                to: shift_point(to, dx, dy),
                stroke: shift_stroke(stroke),
            },
            PlotDrawOp::Line { from, to, stroke } => PlotDrawOp::Line {
                from: shift_point(from, dx, dy),
                to: shift_point(to, dx, dy),
                stroke: shift_stroke(stroke),
            },
            PlotDrawOp::Rect { rect, fill, stroke } => PlotDrawOp::Rect {
                rect: shift_rect(rect, dx, dy),
                fill,
                stroke: stroke.map(shift_stroke),
            },
            PlotDrawOp::Polygon {
                points,
                fill,
                stroke,
            } => PlotDrawOp::Polygon {
                points: points.into_iter().map(|p| shift_point(p, dx, dy)).collect(),
                fill,
                stroke: stroke.map(shift_stroke),
            },
            PlotDrawOp::Text {
                position,
                text,
                color,
                font_size,
                anchor,
                rotation_deg,
            } => PlotDrawOp::Text {
                position: shift_point(position, dx, dy),
                text,
                color,
                font_size,
                anchor,
                rotation_deg,
            },
        };
        ops.push(shifted);
    }
    PlotScene {
        width: f64::from(width),
        height: f64::from(height),
        plot_area: shift_rect(scene.plot_area, dx, dy),
        ops,
    }
}

fn axis_value_at(axis: &mathcrab_plot::ResolvedAxis, t: f64) -> Option<f64> {
    if !t.is_finite() || !axis.min.is_finite() || !axis.max.is_finite() || axis.min >= axis.max {
        return None;
    }
    let t = t.clamp(0.0, 1.0);
    match axis.spec.scale {
        AxisScale::Linear => Some(axis.min + (axis.max - axis.min) * t),
        AxisScale::Log10 => {
            if axis.min <= 0.0 || axis.max <= 0.0 {
                None
            } else {
                Some(axis.min * (axis.max / axis.min).powf(t))
            }
        }
    }
}

fn format_hover_value(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_string();
    }
    let value = if value.abs() < 5.0e-5 { 0.0 } else { value };
    let abs = value.abs();
    if abs != 0.0 && (abs >= 1.0e6 || abs < 1.0e-4) {
        format!("{value:.3e}")
    } else {
        let formatted = format!("{value:.4}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        if trimmed.is_empty() || trimmed == "-0" {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

fn with_unit(value: f64, unit: Option<&str>) -> String {
    let formatted = format_hover_value(value);
    match unit.map(str::trim).filter(|unit| !unit.is_empty()) {
        Some(unit) => format!("{formatted} {unit}"),
        None => formatted,
    }
}

fn wrap_angle_to_axis(mut angle: f64, axis: &mathcrab_plot::ResolvedAxis) -> f64 {
    let full_turn = match axis.unit.as_deref().and_then(lookup_unit_info) {
        Some(info) => info.scale.from_si(std::f64::consts::TAU),
        None => std::f64::consts::TAU,
    };
    let span = axis.max - axis.min;
    if full_turn.is_finite()
        && full_turn > 0.0
        && span.is_finite()
        && span > 0.0
        && (span - full_turn).abs() <= full_turn * 1.0e-6
    {
        let wrapped = axis.min + (angle - axis.min).rem_euclid(span);
        let boundary_epsilon = span.abs() * 1.0e-6;
        angle = if wrapped >= axis.max - boundary_epsilon {
            axis.min
        } else {
            wrapped
        };
    }
    angle
}

fn axis_value_to_position(
    axis: &mathcrab_plot::ResolvedAxis,
    value: f64,
    start: f64,
    end: f64,
) -> Option<f64> {
    if !value.is_finite() || !axis.min.is_finite() || !axis.max.is_finite() || axis.min >= axis.max
    {
        return None;
    }
    let t = match axis.spec.scale {
        AxisScale::Linear => (value - axis.min) / (axis.max - axis.min),
        AxisScale::Log10 => {
            if value <= 0.0 || axis.min <= 0.0 || axis.max <= 0.0 {
                return None;
            }
            let (lv, lmin, lmax) = (value.log10(), axis.min.log10(), axis.max.log10());
            if (lmax - lmin).abs() <= f64::EPSILON {
                return None;
            }
            (lv - lmin) / (lmax - lmin)
        }
    };
    if !t.is_finite() {
        return None;
    }
    Some(start + (end - start) * t)
}

/// Convert a content-local pointer point to a live axis-unit coordinate readout.
///
/// When the evaluated plot contains trace samples, the readout and marker snap
/// to the nearest actual sample point on a curve; otherwise the pointer's own
/// axis coordinates are reported. Returns `None` when the plot has no valid
/// evaluation or the pointer lies outside the rendered plot area.
pub fn hover_plot(data: &PlotRenderData, content_point: Point) -> Option<PlotHover> {
    let evaluated = data.evaluated.as_ref()?;
    let area = data.scene.plot_area;
    if !area.is_valid() {
        return None;
    }
    let pointer = mathcrab_plot::Point::new(f64::from(content_point.x), f64::from(content_point.y));
    if !area.contains(pointer) {
        return None;
    }
    let x_axis = evaluated.x_axes.first()?;
    let y_axis = evaluated.y_axes.first()?;
    let x_unit = x_axis.unit.clone();
    let y_unit = y_axis.unit.clone();
    match evaluated.kind {
        PlotKind::Xy => {
            let mut best: Option<(f64, f64, f64, f64, f64)> = None;
            for trace in &evaluated.traces {
                for segment in &trace.segments {
                    for sample in segment {
                        if !sample.x.is_finite() || !sample.y.is_finite() {
                            continue;
                        }
                        let Some(px) =
                            axis_value_to_position(x_axis, sample.x, area.left(), area.right())
                        else {
                            continue;
                        };
                        let Some(py) =
                            axis_value_to_position(y_axis, sample.y, area.bottom(), area.top())
                        else {
                            continue;
                        };
                        if px < area.left() - 1.0e-6
                            || px > area.right() + 1.0e-6
                            || py < area.top() - 1.0e-6
                            || py > area.bottom() + 1.0e-6
                        {
                            continue;
                        }
                        let dist2 = (px - pointer.x).powi(2) + (py - pointer.y).powi(2);
                        if best.is_none_or(|(best_dist, ..)| dist2 < best_dist) {
                            best = Some((dist2, px, py, sample.x, sample.y));
                        }
                    }
                }
            }
            let (snapped_point, x, y) = if let Some((_, px, py, sx, sy)) = best {
                (
                    Point {
                        x: px as f32,
                        y: py as f32,
                    },
                    sx,
                    sy,
                )
            } else {
                let tx = ((pointer.x - area.left()) / area.width).clamp(0.0, 1.0);
                let ty = ((area.bottom() - pointer.y) / area.height).clamp(0.0, 1.0);
                (
                    content_point,
                    axis_value_at(x_axis, tx)?,
                    axis_value_at(y_axis, ty)?,
                )
            };
            let readout = format!(
                "x = {}, y = {}",
                with_unit(x, x_unit.as_deref()),
                with_unit(y, y_unit.as_deref())
            );
            Some(PlotHover {
                content_point: snapped_point,
                readout,
                x_value: x,
                y_value: y,
                x_unit,
                y_unit,
            })
        }
        PlotKind::Contour | PlotKind::Plot3D => None,
        PlotKind::Polar => {
            let center =
                mathcrab_plot::Point::new(area.x + area.width * 0.5, area.y + area.height * 0.5);
            let half = area.width.min(area.height) * 0.5;
            if half <= 0.0 {
                return None;
            }
            let extent = y_axis.min.abs().max(y_axis.max.abs());
            let extent = if extent.is_finite() && extent > 0.0 {
                extent
            } else {
                1.0
            };
            let scale = half / extent;
            let mut best: Option<(f64, f64, f64, f64, f64)> = None;
            for trace in &evaluated.traces {
                for segment in &trace.segments {
                    for sample in segment {
                        if !sample.x.is_finite() || !sample.y.is_finite() {
                            continue;
                        }
                        let px = center.x + sample.x * scale;
                        let py = center.y - sample.y * scale;
                        if !area.contains(mathcrab_plot::Point::new(px, py)) {
                            continue;
                        }
                        let dist2 = (px - pointer.x).powi(2) + (py - pointer.y).powi(2);
                        if best.is_none_or(|(best_dist, ..)| dist2 < best_dist) {
                            best = Some((dist2, px, py, sample.x, sample.y));
                        }
                    }
                }
            }
            let (snapped_point, radius, theta_rad) = if let Some((_, px, py, sx, sy)) = best {
                (
                    Point {
                        x: px as f32,
                        y: py as f32,
                    },
                    sx.hypot(sy),
                    sy.atan2(sx),
                )
            } else {
                let dx = pointer.x - center.x;
                let dy = center.y - pointer.y;
                let radius_px = dx.hypot(dy);
                let radius = radius_px / half * extent;
                let theta_rad = dy.atan2(dx);
                (content_point, radius, theta_rad)
            };
            let theta_display = match x_axis
                .unit
                .as_deref()
                .and_then(mathcrab_core::lookup_unit_info)
            {
                Some(info) => info.scale.from_si(theta_rad),
                None => theta_rad,
            };
            let theta_display = wrap_angle_to_axis(theta_display, x_axis);
            let readout = format!(
                "r = {}, θ = {}",
                with_unit(radius, y_unit.as_deref()),
                with_unit(theta_display, x_unit.as_deref())
            );
            Some(PlotHover {
                content_point: snapped_point,
                readout,
                x_value: radius,
                y_value: theta_display,
                x_unit: y_unit,
                y_unit: x_unit,
            })
        }
    }
}

/// True when `content_point` lies inside the rendered plot scene area.
///
/// Used by the app for 3D orbit/zoom gestures and plot area interactions.
pub fn plot_scene_contains(data: &PlotRenderData, content_point: Point) -> bool {
    let area = data.scene.plot_area;
    if !area.is_valid() {
        return false;
    }
    area.contains(mathcrab_plot::Point::new(
        f64::from(content_point.x),
        f64::from(content_point.y),
    ))
}

/// Convert a `PlotDrawOp` stroke color into a CSS-style hex string for tests.
pub fn color_hex(color: Color) -> String {
    if color.a == 255 {
        format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
    } else {
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            color.r, color.g, color.b, color.a
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_document::mcrab::{from_mcrab_str, to_mcrab_string};
    use mathcrab_document::{PlotAxisExpressions, Position, RegionKind, Worksheet};
    use mathcrab_parser::parse_statement;
    use mathcrab_plot::{SymbolKind, TraceStyle};

    fn expect_plot(data: PlotRenderData) -> PlotRenderData {
        assert!(data.error.is_none(), "plot error: {:?}", data.error);
        data
    }

    fn env_with(statements: &[&str]) -> Environment {
        let mut env = Environment::new();
        for source in statements {
            env.exec(&parse_statement(source).expect("parse statement"))
                .expect("exec statement");
        }
        env
    }

    fn xy_region_with(expressions: &[&str]) -> PlotRegion {
        let mut region = PlotRegion::xy();
        region.plot.x_axes[0] = AxisSpec::new()
            .with_range(-std::f64::consts::TAU, std::f64::consts::TAU)
            .with_label("x");
        region.plot.y_axes[0] = AxisSpec::new().with_label("y");
        for (index, expression) in expressions.iter().enumerate() {
            let mut trace = TraceSpec::function(*expression);
            trace.color = Color::palette(index);
            region.plot.traces.push(trace);
        }
        region
    }

    #[test]
    fn default_xy_and_polar_regions_round_trip_through_fields_and_layout() {
        assert!(PlotRegion::xy().show_axis_expressions);
        assert!(PlotRegion::polar().show_axis_expressions);
        assert_eq!(PlotRegion::xy().kind(), PlotKind::Xy);
        assert_eq!(PlotRegion::polar().kind(), PlotKind::Polar);
        assert_eq!(PlotRegion::xy().plot.x_axes[0].unit.as_deref(), None);
        assert_eq!(
            PlotRegion::polar().plot.x_axes[0].unit.as_deref(),
            Some("deg")
        );
        assert_eq!(PlotRegion::polar().plot.x_axes[0].max, Some(360.0));
    }

    #[test]
    fn y_limit_expressions_render_outside_chart_border_without_overlapping_curves() {
        let mut region = xy_region_with(&["sin(x)", "cos(x)"]);
        region.axis_expressions.y_min = Some("-2".into());
        region.axis_expressions.y_tick_step = Some("1 m".into());
        region.axis_expressions.y_max = Some("2".into());
        let data = expect_plot(evaluate_plot_region(&region, &env_with(&[]), 360.0, 260.0));
        let area = data.plot_area();
        let outside_limit = area.left() as f32 - PLOT_TICK_LENGTH - PLOT_LABEL_GAP;
        for id in [PlotFieldId::YMin, PlotFieldId::YTickStep, PlotFieldId::YMax] {
            let field = data
                .fields
                .iter()
                .find(|field| field.id == id)
                .unwrap_or_else(|| panic!("missing field {id:?}"));
            assert!(
                field.rect.right() <= outside_limit,
                "custom Y limit {id:?} must sit outside the chart border: {:?} vs area {:?}",
                field.rect,
                area
            );
            for trace in &data.evaluated.as_ref().unwrap().traces {
                for segment in &trace.segments {
                    for sample in segment {
                        let Some(px) = axis_value_to_position(
                            &data.evaluated.as_ref().unwrap().x_axes[0],
                            sample.x,
                            area.left(),
                            area.right(),
                        ) else {
                            continue;
                        };
                        let Some(py) = axis_value_to_position(
                            &data.evaluated.as_ref().unwrap().y_axes[0],
                            sample.y,
                            area.bottom(),
                            area.top(),
                        ) else {
                            continue;
                        };
                        assert!(
                            !field.rect.contains(Point {
                                x: px as f32,
                                y: py as f32,
                            }),
                            "custom Y limit {id:?} overlaps a plotted curve sample"
                        );
                    }
                }
            }
        }
        // Empty placeholders stay inside the chart for compact selected editing.
        let mut empty_region = xy_region_with(&["sin(x)"]);
        empty_region.axis_expressions.y_tick_step = None;
        let data = expect_plot(evaluate_plot_region(
            &empty_region,
            &env_with(&[]),
            360.0,
            260.0,
        ));
        let empty_tick = data
            .fields
            .iter()
            .find(|field| field.id == PlotFieldId::YTickStep)
            .unwrap();
        assert!(empty_tick.rect.x >= data.plot_area().left() as f32);
    }

    #[test]
    fn inline_fields_cover_edges_without_overlap_and_hit_test() {
        let mut region = xy_region_with(&["sin(x)", "cos(x)"]);
        let env = env_with(&[]);
        let data = evaluate_plot_region(&region, &env, 360.0, 260.0);
        assert!(data.is_ok(), "error: {:?}", data.error);
        assert!(data.fields.len() >= 8);
        for (index, field) in data.fields.iter().enumerate() {
            assert!(field.rect.width > 0.0 && field.rect.height > 0.0);
            for other in data.fields.iter().skip(index + 1) {
                let overlap = field.rect.x < other.rect.right()
                    && other.rect.x < field.rect.right()
                    && field.rect.y < other.rect.bottom()
                    && other.rect.y < field.rect.bottom();
                assert!(!overlap, "fields {:?} and {:?} overlap", field.id, other.id);
            }
        }
        let trace0 = data
            .fields
            .iter()
            .find(|field| field.id == PlotFieldId::TraceY(0))
            .unwrap();
        let hit = Point {
            x: trace0.rect.x + trace0.rect.width * 0.5,
            y: trace0.rect.y + trace0.rect.height * 0.5,
        };
        assert_eq!(pick_field(&data, hit), Some(PlotFieldId::TraceY(0)));

        let mut polar = PlotRegion::polar();
        polar.plot.traces.push(TraceSpec::polar("2*cos(3*theta)"));
        let data = evaluate_plot_region(&polar, &env, 280.0, 280.0);
        assert!(data.is_ok(), "error: {:?}", data.error);
        assert!(data.fields.iter().any(|f| f.label.contains("θ expression")));
        assert!(data.fields.iter().any(|f| f.label.contains("r expression")));
        assert!(
            data.fields
                .iter()
                .any(|f| f.id == PlotFieldId::TraceY(0) && f.value == "2*cos(3*theta)")
        );
        region.x_expression = Some("t".into());
        assert_eq!(field_value(&region, PlotFieldId::XExpression), "t");
    }

    #[test]
    fn add_trace_on_empty_plot_materialises_placeholder_and_remove_preserves_styles() {
        let mut region = PlotRegion::xy();
        assert!(region.plot.traces.is_empty());
        add_trace(&mut region);
        assert_eq!(region.plot.traces.len(), 2);
        assert_eq!(region.plot.traces[0].color, Color::palette(0));
        assert_eq!(region.plot.traces[1].color, Color::palette(1));

        region.plot.traces[0].y_expr = Some("sin(x)".into());
        region.plot.traces[0].color = Color::RED;
        region.plot.traces[0].thickness = 4.0;
        region.plot.traces[0].line_style = mathcrab_plot::LineStyle::Dashed;
        region.plot.traces[1].y_expr = Some("cos(x)".into());
        region.plot.traces[1].color = Color::GREEN;
        region.plot.traces[1].style = TraceStyle::Points;
        assert!(remove_trace(&mut region, 1));
        assert_eq!(region.plot.traces.len(), 1);
        assert_eq!(region.plot.traces[0].y_expr.as_deref(), Some("sin(x)"));
        assert_eq!(region.plot.traces[0].color, Color::RED);
        assert_eq!(region.plot.traces[0].thickness, 4.0);
        assert_eq!(
            region.plot.traces[0].line_style,
            mathcrab_plot::LineStyle::Dashed
        );
    }

    #[test]
    fn plot_fields_never_overlap_and_stay_inside_content_at_small_sizes() {
        let mut region = xy_region_with(&["sin(x)", "cos(x)", "tan(x)"]);
        for (width, height) in [
            (MIN_PLOT_WIDTH_PT, MIN_PLOT_HEIGHT_PT),
            (120.0, 100.0),
            (300.0, 230.0),
        ] {
            let fields = layout_plot_fields(&region, width, height);
            assert!(!fields.is_empty());
            for (index, field) in fields.iter().enumerate() {
                assert!(
                    field.rect.x >= 0.0
                        && field.rect.y >= 0.0
                        && field.rect.right() <= width + 1e-4
                        && field.rect.bottom() <= height + 1e-4,
                    "field {:?} out of bounds at {width}x{height}: {:?}",
                    field.id,
                    field.rect
                );
                for other in fields.iter().skip(index + 1) {
                    let overlap = field.rect.x < other.rect.right() - 1e-4
                        && other.rect.x < field.rect.right() - 1e-4
                        && field.rect.y < other.rect.bottom() - 1e-4
                        && other.rect.y < field.rect.bottom() - 1e-4;
                    assert!(
                        !overlap,
                        "fields {:?} and {:?} overlap at {width}x{height}",
                        field.id, other.id
                    );
                }
            }
        }
        let mut polar = PlotRegion::polar();
        polar.plot.traces.push(TraceSpec::polar("1 + cos(theta)"));
        let data = evaluate_plot_region(
            &polar,
            &env_with(&[]),
            MIN_PLOT_WIDTH_PT,
            MIN_PLOT_HEIGHT_PT,
        );
        assert!(data.is_ok(), "polar min-size render: {:?}", data.error);

        region.plot.traces.clear();
        for count in [0usize, 1, 12, 40] {
            if count > region.plot.traces.len() {
                while region.plot.traces.len() < count {
                    add_trace(&mut region);
                    if region.plot.traces.len() == 1 && count > 0 {
                        // add_trace on an empty plot adds two slots; keep the
                        // requested count below.
                    }
                }
            }
            let fields = layout_plot_fields(&region, 300.0, 230.0);
            for (index, field) in fields.iter().enumerate() {
                for other in fields.iter().skip(index + 1) {
                    let overlap = field.rect.y < other.rect.bottom() - 1e-4
                        && other.rect.y < field.rect.bottom() - 1e-4
                        && field.rect.x < other.rect.right() - 1e-4
                        && other.rect.x < field.rect.right() - 1e-4;
                    assert!(!overlap, "trace fields overlap for count {count}");
                }
            }
        }
    }

    #[test]
    fn upward_environment_definitions_and_axis_expressions_evaluate_live() {
        let mut region = xy_region_with(&["a*sin(x)"]);
        region.plot.x_axes[0] = AxisSpec::new().with_label("x");
        region.axis_expressions = PlotAxisExpressions {
            x_min: Some("-a".into()),
            x_max: Some("2*a".into()),
            x_tick_step: Some("a/2".into()),
            ..PlotAxisExpressions::default()
        };
        let env = env_with(&["a := 2"]);
        let data = evaluate_plot_region(&region, &env, 360.0, 260.0);
        assert!(data.is_ok(), "error: {:?}", data.error);
        let evaluated = data.evaluated.as_ref().unwrap();
        assert_eq!(evaluated.x_axes[0].min, -2.0);
        assert_eq!(evaluated.x_axes[0].max, 4.0);
        assert_eq!(evaluated.x_axes[0].spec.tick_step, Some(1.0));
        assert!(evaluated.traces[0].point_count > 10);

        // Changing the upstream definition changes the next render live.
        let env_changed = env_with(&["a := 3"]);
        let data_changed = expect_plot(evaluate_plot_region(&region, &env_changed, 360.0, 260.0));
        let evaluated_changed = data_changed.evaluated.as_ref().unwrap();
        assert_eq!(evaluated_changed.x_axes[0].min, -3.0);
        assert_eq!(evaluated_changed.x_axes[0].max, 6.0);
    }

    #[test]
    fn comma_expression_split_creates_multiple_traces_and_preserves_top_level_commas() {
        let mut region = xy_region_with(&["sin(x)"]);
        let parts = split_plot_expressions("max(x, 1), cos(x)");
        assert_eq!(parts, vec!["max(x, 1)", "cos(x)"]);
        set_field_value(&mut region, PlotFieldId::TraceY(0), "sin(x), cos(x)");
        assert_eq!(region.plot.traces.len(), 2);
        assert_eq!(region.plot.traces[0].y_expr.as_deref(), Some("sin(x)"));
        assert_eq!(region.plot.traces[1].y_expr.as_deref(), Some("cos(x)"));
        assert_eq!(region.plot.traces[1].color, Color::palette(1));
        assert_eq!(field_value(&region, PlotFieldId::TraceY(1)), "cos(x)");

        add_trace(&mut region);
        assert_eq!(region.plot.traces.len(), 3);
        assert_eq!(region.plot.traces[2].y_expr, None);
        assert!(remove_trace(&mut region, 2));
        assert_eq!(region.plot.traces.len(), 2);
        set_field_value(&mut region, PlotFieldId::TraceY(0), "");
        assert_eq!(region.plot.traces.len(), 2);
        assert_eq!(region.plot.traces[0].y_expr, None);
        assert_eq!(region.plot.traces[1].y_expr.as_deref(), Some("cos(x)"));
        remove_trace(&mut region, 1);
        set_field_value(&mut region, PlotFieldId::TraceY(0), "");
        assert_eq!(region.plot.traces.len(), 1);
        assert_eq!(region.plot.traces[0].y_expr, None);
    }

    #[test]
    fn unit_aware_labels_log_axes_gridlines_markers_and_styles_render() {
        let mut region = xy_region_with(&["x * 1 m"]);
        region.plot.x_axes[0] = AxisSpec::new()
            .with_range(1.0, 100.0)
            .with_scale(AxisScale::Log10)
            .with_label("x");
        region.plot.y_axes[0] = AxisSpec::new()
            .with_range(1.0, 100.0)
            .with_scale(AxisScale::Log10)
            .with_unit("cm")
            .with_label("y");
        region.plot.traces[0].x_expr = Some("[1, 10, 100]".into());
        region.plot.traces[0].y_expr = Some("[0.01 m, 0.1 m, 1 m]".into());
        region.plot.traces[0].style = TraceStyle::LinesAndPoints;
        region.plot.traces[0].line_style = mathcrab_plot::LineStyle::Dashed;
        region.plot.traces[0].thickness = 2.0;
        region.plot.traces[0].symbol = mathcrab_plot::SymbolKind::Diamond;
        region
            .plot
            .markers
            .push(mathcrab_plot::MarkerSpec::horizontal(50.0).with_unit("cm"));
        region
            .plot
            .markers
            .push(mathcrab_plot::MarkerSpec::vertical(10.0));
        let env = env_with(&[]);
        let data = evaluate_plot_region(&region, &env, 400.0, 280.0);
        assert!(data.is_ok(), "error: {:?}", data.error);
        let evaluated = data.evaluated.as_ref().unwrap();
        assert_eq!(evaluated.y_axes[0].spec.label.as_deref(), Some("y (cm)"));
        let mut label_axis = AxisSpec::new().with_unit("s").with_label("time");
        ensure_unit_aware_label(&mut label_axis, "x");
        assert_eq!(label_axis.label.as_deref(), Some("time (s)"));
        let mut prefixed_axis = AxisSpec::new().with_unit("cm").with_label("y (cm)");
        ensure_unit_aware_label(&mut prefixed_axis, "y");
        assert_eq!(prefixed_axis.label.as_deref(), Some("y (cm)"));
        assert!(
            data.scene.ops.iter().any(|op| matches!(
                op,
                PlotDrawOp::Text { text, .. } if text == "y (cm)"
            )),
            "unit-aware axis label must be rendered"
        );
        assert!(data.scene.ops.iter().any(|op| matches!(
            op,
            PlotDrawOp::Point {
                symbol: SymbolKind::Diamond,
                ..
            }
        )));
        assert!(
            data.scene
                .ops
                .iter()
                .any(|op| matches!(op, PlotDrawOp::Marker { .. }))
        );
        let polyline = data.scene.ops.iter().find_map(|op| match op {
            PlotDrawOp::Polyline { stroke, .. } => Some(*stroke),
            _ => None,
        });
        assert_eq!(polyline.unwrap().thickness, 2.0);
    }

    #[test]
    fn polar_axis_overrides_use_display_degrees_for_bare_values() {
        let mut polar = PlotRegion::polar();
        polar.plot.traces.push(TraceSpec::polar("1 + cos(theta)"));
        polar.axis_expressions.x_min = Some("0".into());
        polar.axis_expressions.x_max = Some("360".into());
        polar.axis_expressions.x_tick_step = Some("90".into());
        polar.axis_expressions.y_max = Some("2".into());
        let env = env_with(&[]);
        let data = expect_plot(evaluate_plot_region(&polar, &env, 320.0, 300.0));
        let evaluated = data.evaluated.as_ref().unwrap();
        assert_eq!(evaluated.x_axes[0].min, 0.0);
        assert!((evaluated.x_axes[0].max - 360.0).abs() < 1e-6);
        assert_eq!(evaluated.x_axes[0].spec.tick_step, Some(90.0));
        assert_eq!(evaluated.y_axes[0].max, 2.0);

        // Explicit unit expressions keep their SI meaning (2*pi rad = 360 deg).
        polar.axis_expressions.x_max = Some("2*pi rad".into());
        polar.axis_expressions.x_tick_step = None;
        let data = expect_plot(evaluate_plot_region(&polar, &env, 320.0, 300.0));
        let evaluated = data.evaluated.as_ref().unwrap();
        assert!((evaluated.x_axes[0].max - 360.0).abs() < 1e-6);

        // Dimensioned XY axis placeholders accept bare display-unit numbers.
        let mut xy = xy_region_with(&["x * 1 m"]);
        xy.plot.y_axes[0] = AxisSpec::new().with_unit("cm").with_label("y");
        xy.plot.traces[0].x_expr = Some("[0, 1]".into());
        xy.plot.traces[0].y_expr = Some("[0 m, 1 m]".into());
        xy.axis_expressions.y_min = Some("-2".into());
        xy.axis_expressions.y_max = Some("200".into());
        let data = expect_plot(evaluate_plot_region(&xy, &env, 360.0, 260.0));
        let evaluated = data.evaluated.as_ref().unwrap();
        assert_eq!(evaluated.y_axes[0].min, -2.0);
        assert_eq!(evaluated.y_axes[0].max, 200.0);

        // A wrong explicit unit is reported instead of silently retried.
        xy.axis_expressions.y_max = Some("2 s".into());
        let data = evaluate_plot_region(&xy, &env, 360.0, 260.0);
        assert!(!data.is_ok());
    }

    #[test]
    fn hover_snaps_to_nearest_trace_sample_and_reports_axis_units() {
        let mut region = xy_region_with(&["x * 1 m"]);
        region.plot.x_axes[0] = AxisSpec::new().with_range(0.0, 10.0).with_label("x");
        region.plot.y_axes[0] = AxisSpec::new()
            .with_range(0.0, 2000.0)
            .with_unit("cm")
            .with_label("y");
        region.plot.traces[0].x_expr = Some("x".into());
        region.plot.traces[0].y_expr = Some("x * 1 m".into());
        let env = env_with(&[]);
        let data = expect_plot(evaluate_plot_region(&region, &env, 360.0, 260.0));
        let evaluated = data.evaluated.as_ref().unwrap();
        let area = data.plot_area();
        let pointer = Point {
            x: (area.left() + area.width * 0.43) as f32,
            y: (area.top() + area.height * 0.37) as f32,
        };
        let x_axis = &evaluated.x_axes[0];
        let y_axis = &evaluated.y_axes[0];
        let mut expected: Option<(f64, f64, f64, f64, f64)> = None;
        for trace in &evaluated.traces {
            for segment in &trace.segments {
                for sample in segment {
                    let Some(px) =
                        axis_value_to_position(x_axis, sample.x, area.left(), area.right())
                    else {
                        continue;
                    };
                    let Some(py) =
                        axis_value_to_position(y_axis, sample.y, area.bottom(), area.top())
                    else {
                        continue;
                    };
                    let dist2 =
                        (px - f64::from(pointer.x)).powi(2) + (py - f64::from(pointer.y)).powi(2);
                    if expected.is_none_or(|(best, ..)| dist2 < best) {
                        expected = Some((dist2, px, py, sample.x, sample.y));
                    }
                }
            }
        }
        let (_, expected_px, expected_py, expected_x, expected_y) =
            expected.expect("XY trace samples");
        let hover = hover_plot(&data, pointer).expect("inside plot area");
        assert!(
            (f64::from(hover.content_point.x) - expected_px).abs() < 1.0e-3
                && (f64::from(hover.content_point.y) - expected_py).abs() < 1.0e-3,
            "hover dot must snap to the nearest trace sample: {hover:?} vs ({expected_px}, {expected_py})"
        );
        assert!((hover.x_value - expected_x).abs() < 1.0e-9, "{hover:?}");
        assert!((hover.y_value - expected_y).abs() < 1.0e-9, "{hover:?}");
        let raw_y =
            axis_value_at(y_axis, (area.bottom() - f64::from(pointer.y)) / area.height).unwrap();
        assert!(
            (hover.y_value - raw_y).abs() > 1.0,
            "hover must report the curve value, not the raw pointer: {hover:?}"
        );
        assert_eq!(hover.y_unit.as_deref(), Some("cm"));
        assert!(
            hover
                .readout
                .contains(&format!("x = {}", format_hover_value(expected_x))),
            "{hover:?}"
        );
        assert!(
            hover
                .readout
                .contains(&format!("y = {} cm", format_hover_value(expected_y))),
            "{hover:?}"
        );
        assert!(hover_plot(&data, Point { x: 0.0, y: 0.0 }).is_none());

        let mut polar = PlotRegion::polar();
        polar.plot.traces.push(TraceSpec::polar("2*cos(3*theta)"));
        let data = expect_plot(evaluate_plot_region(&polar, &env, 280.0, 280.0));
        let evaluated = data.evaluated.as_ref().unwrap();
        let area = data.plot_area();
        let center = Point {
            x: (area.x + area.width * 0.5) as f32,
            y: (area.y + area.height * 0.5) as f32,
        };
        let right = Point {
            x: (area.x + area.width * 0.75) as f32,
            y: center.y,
        };
        let half = area.width.min(area.height) * 0.5;
        let y_axis = &evaluated.y_axes[0];
        let extent = y_axis.min.abs().max(y_axis.max.abs());
        let scale = half / extent;
        let mut nearest: Option<(f64, f64, f64, f64, f64)> = None;
        for trace in &evaluated.traces {
            for segment in &trace.segments {
                for sample in segment {
                    let px = area.x + area.width * 0.5 + sample.x * scale;
                    let py = area.y + area.height * 0.5 - sample.y * scale;
                    let dist2 =
                        (px - f64::from(right.x)).powi(2) + (py - f64::from(right.y)).powi(2);
                    if nearest.is_none_or(|(best, ..)| dist2 < best) {
                        nearest = Some((dist2, px, py, sample.x, sample.y));
                    }
                }
            }
        }
        let (_, expected_px, expected_py, sample_x, sample_y) =
            nearest.expect("polar trace samples");
        let hover = hover_plot(&data, right).expect("inside polar area");
        assert!(
            (f64::from(hover.content_point.x) - expected_px).abs() < 1.0e-3
                && (f64::from(hover.content_point.y) - expected_py).abs() < 1.0e-3,
            "polar hover dot must snap to sample: {hover:?}"
        );
        let expected_radius = sample_x.hypot(sample_y);
        assert!(
            (hover.x_value - expected_radius).abs() < 1.0e-9,
            "{hover:?}"
        );
        let expected_theta = sample_y.atan2(sample_x).to_degrees().rem_euclid(360.0);
        let theta_delta = (hover.y_value - expected_theta).abs();
        assert!(
            theta_delta < 1.0e-6 || (theta_delta - 360.0).abs() < 1.0e-6,
            "{hover:?} vs theta {expected_theta}"
        );
        assert!(hover.readout.contains("r = "), "{hover:?}");
        assert!(hover.readout.contains("θ = "), "{hover:?}");
        assert!(hover.readout.contains("deg"), "{hover:?}");
        assert!(hover_plot(&data, center).is_some());
        assert!(hover_plot(&data, Point { x: 0.0, y: 0.0 }).is_none());

        // Log-scaled axes also snap in screen space to the nearest sample.
        let mut log_xy = xy_region_with(&["x"]);
        log_xy.plot.x_axes[0] = AxisSpec::new()
            .with_range(1.0, 100.0)
            .with_scale(AxisScale::Log10)
            .with_label("x");
        log_xy.plot.y_axes[0] = AxisSpec::new().with_range(0.0, 10.0).with_label("y");
        let data = expect_plot(evaluate_plot_region(&log_xy, &env, 360.0, 260.0));
        let evaluated = data.evaluated.as_ref().unwrap();
        let area = data.plot_area();
        let pointer = Point {
            x: (area.left() + area.width * 0.56) as f32,
            y: (area.top() + area.height * 0.41) as f32,
        };
        let x_axis = &evaluated.x_axes[0];
        let y_axis = &evaluated.y_axes[0];
        let mut nearest: Option<(f64, f64, f64, f64, f64)> = None;
        for trace in &evaluated.traces {
            for segment in &trace.segments {
                for sample in segment {
                    let Some(px) =
                        axis_value_to_position(x_axis, sample.x, area.left(), area.right())
                    else {
                        continue;
                    };
                    let Some(py) =
                        axis_value_to_position(y_axis, sample.y, area.bottom(), area.top())
                    else {
                        continue;
                    };
                    let dist2 =
                        (px - f64::from(pointer.x)).powi(2) + (py - f64::from(pointer.y)).powi(2);
                    if nearest.is_none_or(|(best, ..)| dist2 < best) {
                        nearest = Some((dist2, px, py, sample.x, sample.y));
                    }
                }
            }
        }
        let (_, px, py, sample_x, sample_y) = nearest.expect("log XY trace samples");
        let hover = hover_plot(&data, pointer).expect("inside log plot area");
        assert!(
            (f64::from(hover.content_point.x) - px).abs() < 1.0e-3
                && (f64::from(hover.content_point.y) - py).abs() < 1.0e-3,
            "log-axis hover must snap to the nearest sample: {hover:?} vs ({px}, {py})"
        );
        assert!((hover.x_value - sample_x).abs() < 1.0e-6, "{hover:?}");
        assert!((hover.y_value - sample_y).abs() < 1.0e-6, "{hover:?}");
    }

    #[test]
    fn polar_default_ticks_use_30_degree_steps_and_legend_falls_back_to_expressions() {
        let env = env_with(&[]);
        let mut polar = PlotRegion::polar();
        polar.plot.traces.push(TraceSpec::polar("1 + cos(theta)"));
        let data = expect_plot(evaluate_plot_region(&polar, &env, 320.0, 320.0));
        let evaluated = data.evaluated.as_ref().unwrap();
        let ticks: Vec<f64> = evaluated.x_axes[0]
            .ticks
            .iter()
            .map(|tick| tick.value)
            .collect();
        assert_eq!(
            ticks,
            vec![
                0.0, 30.0, 60.0, 90.0, 120.0, 150.0, 180.0, 210.0, 240.0, 270.0, 300.0, 330.0,
                360.0
            ]
        );
        let labels: Vec<&str> = evaluated.x_axes[0]
            .ticks
            .iter()
            .map(|tick| tick.label.as_str())
            .collect();
        assert_eq!(labels[0], "0°");
        assert_eq!(labels[1], "30°");
        assert_eq!(labels[12], "360°");

        let mut xy = xy_region_with(&["sin(x)"]);
        xy.plot.legend.visible = true;
        let data = expect_plot(evaluate_plot_region(&xy, &env, 360.0, 260.0));
        assert!(
            data.scene.ops.iter().any(|op| matches!(
                op,
                mathcrab_plot::PlotDrawOp::Text { text, .. } if text == "sin(x)"
            )),
            "legend must fall back to the trace expression when unnamed"
        );
        assert!(
            data.scene
                .ops
                .iter()
                .any(|op| matches!(op, mathcrab_plot::PlotDrawOp::Rect { .. }))
        );
        xy.plot.legend.visible = false;
        let data = expect_plot(evaluate_plot_region(&xy, &env, 360.0, 260.0));
        assert!(
            !data.scene.ops.iter().any(|op| matches!(
                op,
                mathcrab_plot::PlotDrawOp::Text { text, .. } if text == "sin(x)"
            )),
            "hidden legend must not emit legend text"
        );
    }

    #[test]
    fn quickplot_uses_the_points_of_a_defined_range_or_vector() {
        let mut region = xy_region_with(&["y(x)"]);
        let (min, max) = mathcrab_document::DEFAULT_XY_AXIS_RANGE;
        region.plot.x_axes[0] = AxisSpec::new().with_range(min, max).with_label("x");
        region.x_expression = Some("x".into());
        let points = |region: &PlotRegion, sources: &[&str]| -> Vec<(f64, f64)> {
            let data = evaluate_plot_region(region, &env_with(sources), 360.0, 260.0);
            assert_eq!(data.error, None);
            data.evaluated.unwrap().traces[0]
                .segments
                .iter()
                .flatten()
                .map(|point| (point.x, point.y))
                .collect()
        };

        let ranged = points(&region, &["x := -5, -4 .. 5", "y(x) := x^2"]);
        assert_eq!(ranged.len(), 11);
        assert_eq!(ranged[0], (-5.0, 25.0));
        assert_eq!(ranged[10], (5.0, 25.0));

        // An undefined name still gets the default QuickPlot interval.
        let quick = points(&region, &["y(x) := x^2"]);
        assert_eq!(quick[0].0, min);
        assert_eq!(quick[quick.len() - 1].0, max);

        // Vector against vector.
        region.x_expression = Some("X".into());
        region.plot.traces[0].y_expr = Some("Y".into());
        let data = points(&region, &["X := [1, 2, 4]", "Y := [3, 5, 9]"]);
        assert_eq!(data, vec![(1.0, 3.0), (2.0, 5.0), (4.0, 9.0)]);
    }

    #[test]
    fn errors_render_as_messages_and_bad_axis_override_is_reported() {
        let mut region = xy_region_with(&["sin(x)"]);
        region.axis_expressions.x_max = Some("nope".into());
        let env = env_with(&[]);
        let data = evaluate_plot_region(&region, &env, 360.0, 260.0);
        assert!(!data.is_ok());
        assert!(data.error.as_deref().unwrap().contains("nope"));
        assert!(data.fields.len() >= 8, "fields stay editable on errors");

        let mut invalid = xy_region_with(&["sin(x)"]);
        invalid.plot.x_axes[0] = AxisSpec::new()
            .with_range(-10.0, 10.0)
            .with_scale(AxisScale::Log10);
        let data = evaluate_plot_region(&invalid, &env, 360.0, 260.0);
        assert!(!data.is_ok());
    }

    #[test]
    fn plot_region_mcrab_round_trip_and_environment_bridge() {
        let mut ws = Worksheet::new("plots");
        ws.add(
            Position { x: 40.0, y: 40.0 },
            RegionKind::Math(parse_statement("a := 2").unwrap()),
        );
        let mut region = xy_region_with(&["a*sin(x)", "cos(x)"]);
        region.x_expression = Some("x".into());
        region.equal_scale = true;
        region.axis_expressions.x_min = Some("-a".into());
        region.plot.title = "Live plot".into();
        region
            .plot
            .markers
            .push(mathcrab_plot::MarkerSpec::vertical(1.0));
        let id = ws.add(
            Position { x: 40.0, y: 90.0 },
            RegionKind::Plot(region.clone()),
        );
        ws.set_region_size(
            id,
            Some(mathcrab_document::Size {
                width: 360.0,
                height: 260.0,
            }),
        );
        let encoded = to_mcrab_string(&ws).unwrap();
        let decoded = from_mcrab_str(&encoded).unwrap();
        assert_eq!(decoded, ws);
        let RegionKind::Plot(decoded_plot) = &decoded.region(id).unwrap().kind else {
            panic!("plot expected");
        };
        assert_eq!(decoded_plot, &region);

        let evaluations =
            crate::recalc::full_recompute(&crate::domain::region_specs(&decoded, None));
        let env = environment_for_region(&decoded, id, &evaluations, None);
        let value = env
            .eval(&mathcrab_plot::parse_expression("a*3").unwrap())
            .unwrap();
        assert!(matches!(value, mathcrab_core::Value::Number(_)));
    }
}
