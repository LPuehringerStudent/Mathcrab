//! Plot document model: plot kinds, axes, traces, markers, and styling.

/// Kind of plot document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PlotKind {
    /// Cartesian X/Y plot.
    #[default]
    Xy,
    /// Polar plot converting `r(θ)` traces to Cartesian drawing coordinates.
    Polar,
    /// 2D filled/isoline contour plot of `z = f(x, y)` or a matrix.
    Contour,
    /// Interactive 3D surface, mesh, curve, and scatter plot.
    Plot3D,
}

/// Linear or base-10 logarithmic axis scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AxisScale {
    /// Linear mapping.
    #[default]
    Linear,
    /// Base-10 logarithmic mapping; all axis values must be positive.
    Log10,
}

/// Visual style of an axis system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AxisStyle {
    /// Full frame around the plot area with ticks on the outside.
    #[default]
    Boxed,
    /// Axes drawn through the data origin, clamped to the plot border when
    /// zero is outside the axis range.
    Crossed,
    /// Only zero lines are drawn when zero lies inside the axis range.
    ZeroAxes,
}

/// Notation of the numbers beside the tick marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TickFormat {
    /// Decimal, and scientific for very large and very small numbers.
    #[default]
    Automatic,
    /// Always decimal.
    Decimal,
    /// One digit before the decimal point and a power of ten.
    Scientific,
    /// Like scientific, with exponents that are multiples of three.
    Engineering,
}

impl TickFormat {
    /// Every tick format, in the order of the menus.
    pub const ALL: [Self; 4] = [
        Self::Automatic,
        Self::Decimal,
        Self::Scientific,
        Self::Engineering,
    ];

    /// Stable name used in files.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Decimal => "decimal",
            Self::Scientific => "scientific",
            Self::Engineering => "engineering",
        }
    }

    /// Find a tick format by its [`key`](Self::key).
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }
}

/// Specification of one axis.
///
/// `min`, `max`, and `tick_step` are expressed in the axis display unit when
/// `unit` is set, otherwise in SI base units (or raw dimensionless numbers).
/// `None` means automatic selection from trace data.
#[derive(Debug, Clone, PartialEq)]
pub struct AxisSpec {
    /// Explicit minimum, or `None` for auto-range.
    pub min: Option<f64>,
    /// Explicit maximum, or `None` for auto-range.
    pub max: Option<f64>,
    /// Explicit tick step, or `None` for nice-number automatic ticks.
    pub tick_step: Option<f64>,
    /// Linear or logarithmic mapping.
    pub scale: AxisScale,
    /// Optional display unit symbol (for example `"cm"`, `"kN"`, `"deg"`).
    pub unit: Option<String>,
    /// Optional axis label.
    pub label: Option<String>,
    /// Axis frame/origin style.
    pub axis_style: AxisStyle,
    /// Draw a mark at every tick.
    pub show_ticks: bool,
    /// Write the value beside every tick.
    pub show_tick_values: bool,
    /// Notation of the tick values.
    pub tick_format: TickFormat,
    /// Digits after the decimal point, or `None` for as many as needed.
    pub tick_decimals: Option<u8>,
}

impl Default for AxisSpec {
    fn default() -> Self {
        Self {
            min: None,
            max: None,
            tick_step: None,
            scale: AxisScale::Linear,
            unit: None,
            label: None,
            axis_style: AxisStyle::Boxed,
            show_ticks: true,
            show_tick_values: true,
            tick_format: TickFormat::Automatic,
            tick_decimals: None,
        }
    }
}

impl AxisSpec {
    /// Create an auto-ranged linear boxed axis.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set explicit axis bounds.
    pub fn with_range(mut self, min: f64, max: f64) -> Self {
        self.min = Some(min);
        self.max = Some(max);
        self
    }

    /// Set an explicit tick step.
    pub fn with_tick_step(mut self, step: f64) -> Self {
        self.tick_step = Some(step);
        self
    }

    /// Set the axis scale.
    pub fn with_scale(mut self, scale: AxisScale) -> Self {
        self.scale = scale;
        self
    }

    /// Set the display unit symbol.
    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    /// Set the axis label.
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Set the axis visual style.
    pub fn with_style(mut self, style: AxisStyle) -> Self {
        self.axis_style = style;
        self
    }
}

/// Type of a trace: how its values are turned into a picture.
///
/// The line and the symbols are chosen separately, with
/// [`TraceSpec::line_style`] and [`TraceSpec::symbol`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TraceStyle {
    /// Points connected by a line. Every column of a matrix is its own line.
    #[default]
    Lines,
    /// Step polyline holding each value until the next sample.
    Step,
    /// Vertical stem from the zero baseline to each point.
    Stem,
    /// Vertical columns from the zero baseline to each point.
    Column,
    /// Horizontal bars from the zero baseline to each point.
    Bar,
    /// Several sets of data as one trace, a line for each matrix column.
    Waterfall,
    /// Error bars between the two values in each row of a matrix.
    Error,
    /// Box plot. Each row of a matrix holds the first quartile, the median,
    /// the third quartile, both ends of the whiskers, and any outliers.
    Box,
    /// A short line between the two values in each row of a matrix, which
    /// shows the effect of changing a factor from low to high.
    Effects,
}

impl TraceStyle {
    /// Every row or column of the data has a width across the plot.
    pub const fn has_width(self) -> bool {
        matches!(self, Self::Column | Self::Bar | Self::Error | Self::Box)
    }

    /// Drawn from zero, so zero belongs to the visible range.
    pub const fn starts_at_zero(self) -> bool {
        matches!(self, Self::Column | Self::Bar | Self::Stem)
    }
}

/// Stroke dash style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineStyle {
    /// Continuous stroke.
    #[default]
    Solid,
    /// Evenly spaced dashes.
    Dashed,
    /// Short dots.
    Dotted,
    /// Alternating dash and dot.
    DashDot,
    /// A dash and two dots.
    DashDotDot,
    /// No line, only symbols.
    None,
}

impl LineStyle {
    /// Every line style, in the order of the menus.
    pub const ALL: [Self; 6] = [
        Self::Solid,
        Self::Dashed,
        Self::Dotted,
        Self::DashDot,
        Self::DashDotDot,
        Self::None,
    ];

    /// Stable name used in files.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Dashed => "dashed",
            Self::Dotted => "dotted",
            Self::DashDot => "dash_dot",
            Self::DashDotDot => "dash_dot_dot",
            Self::None => "none",
        }
    }

    /// Find a line style by its [`key`](Self::key).
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }

    /// Return a deterministic dash pattern in multiples of stroke thickness.
    ///
    /// Empty for [`LineStyle::Solid`] and [`LineStyle::None`]. Backends can multiply each entry by the
    /// stroke thickness to obtain document-point dash lengths.
    pub fn dash_pattern(self) -> &'static [f64] {
        match self {
            Self::Solid | Self::None => &[],
            Self::Dashed => &[6.0, 4.0],
            Self::Dotted => &[1.0, 2.0],
            Self::DashDot => &[6.0, 3.0, 1.0, 3.0],
            Self::DashDotDot => &[6.0, 3.0, 1.0, 3.0, 1.0, 3.0],
        }
    }
}

/// Point symbol shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SymbolKind {
    /// No symbol, only the line.
    #[default]
    None,
    /// Filled circle.
    Circle,
    /// Filled square.
    Square,
    /// Filled diamond.
    Diamond,
    /// Filled triangle that points upward.
    Triangle,
    /// Filled star.
    Star,
    /// Outline of a circle.
    HollowCircle,
    /// Outline of a square.
    HollowSquare,
    /// Outline of a diamond.
    HollowDiamond,
    /// Outline of a triangle.
    HollowTriangle,
    /// Outline of a star.
    HollowStar,
    /// Diagonal cross (`×`).
    Cross,
    /// Upright plus (`+`).
    Plus,
}

impl SymbolKind {
    /// Every symbol, in the order of the menus.
    pub const ALL: [Self; 13] = [
        Self::None,
        Self::Circle,
        Self::Square,
        Self::Diamond,
        Self::Triangle,
        Self::Star,
        Self::HollowCircle,
        Self::HollowSquare,
        Self::HollowDiamond,
        Self::HollowTriangle,
        Self::HollowStar,
        Self::Cross,
        Self::Plus,
    ];

    /// Stable name used in files.
    pub const fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Circle => "circle",
            Self::Square => "square",
            Self::Diamond => "diamond",
            Self::Triangle => "triangle",
            Self::Star => "star",
            Self::HollowCircle => "hollow_circle",
            Self::HollowSquare => "hollow_square",
            Self::HollowDiamond => "hollow_diamond",
            Self::HollowTriangle => "hollow_triangle",
            Self::HollowStar => "hollow_star",
            Self::Cross => "cross",
            Self::Plus => "plus",
        }
    }

    /// Find a symbol by its [`key`](Self::key).
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }

    /// The inside of the symbol is filled.
    pub const fn is_filled(self) -> bool {
        matches!(
            self,
            Self::Circle | Self::Square | Self::Diamond | Self::Triangle | Self::Star
        )
    }
}

/// RGBA color with 8-bit channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel (255 opaque).
    pub a: u8,
}

impl Color {
    /// Fully opaque black.
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    /// Fully opaque white.
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    /// Light gray suitable for gridlines.
    pub const LIGHT_GRAY: Self = Self::rgb(208, 208, 208);
    /// Mathcad Prime's default plot gridline colour (`#A1A3A6`).
    pub const MATHCAD_GRID: Self = Self::rgb(161, 163, 166);
    /// Medium gray.
    pub const GRAY: Self = Self::rgb(128, 128, 128);
    /// Dark gray.
    pub const DARK_GRAY: Self = Self::rgb(64, 64, 64);
    /// Default blue trace color.
    pub const BLUE: Self = Self::rgb(31, 119, 180);
    /// Default orange trace color.
    pub const ORANGE: Self = Self::rgb(255, 127, 14);
    /// Default green trace color.
    pub const GREEN: Self = Self::rgb(44, 160, 44);
    /// Default red trace color.
    pub const RED: Self = Self::rgb(214, 39, 40);
    /// Default purple trace color.
    pub const PURPLE: Self = Self::rgb(148, 103, 189);
    /// Default teal trace color.
    pub const TEAL: Self = Self::rgb(23, 190, 207);

    /// Construct an opaque RGB color.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Construct an RGBA color.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Deterministic default trace palette indexed by trace number.
    pub const fn palette(index: usize) -> Self {
        match index % 6 {
            0 => Self::BLUE,
            1 => Self::ORANGE,
            2 => Self::GREEN,
            3 => Self::RED,
            4 => Self::PURPLE,
            _ => Self::TEAL,
        }
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::BLACK
    }
}

/// Sampling domain override for a trace.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum TraceDomain {
    /// Automatic selection:
    ///
    /// - function-of-x traces use explicit primary X bounds when both are set;
    /// - parametric traces and polar `r(θ)` traces default to `[0, 2π]`;
    /// - vector/range traces evaluate their expressions directly.
    #[default]
    Auto,
    /// Explicit range.
    ///
    /// For function-of-x traces the endpoints are in the X axis display unit.
    /// For parametric and polar traces the endpoints are raw parameter values
    /// (radians for polar angle).
    Range {
        /// Start of the domain.
        min: f64,
        /// End of the domain.
        max: f64,
    },
    /// Explicit parameter name and range.
    ///
    /// For function-of-x traces the endpoints are in the X axis display unit;
    /// for parametric and polar traces they are raw parameter values.
    Parameter {
        /// Parameter variable bound while sampling.
        name: String,
        /// Start of the parameter domain.
        min: f64,
        /// End of the parameter domain.
        max: f64,
    },
}

/// Specification of one plot trace.
///
/// For XY plots provide `y_expr` alone for a function of `x`, both `x_expr`
/// and `y_expr` for vector-vs-vector or parametric traces, or `x_expr` as a
/// range/vector plus `y_expr` as an expression in the range variable.
///
/// For polar plots provide `r_expr` alone (function of `theta`), both `r_expr`
/// and `theta_expr` for vector-vs-vector or parametric traces, or `theta_expr`
/// as a range/vector plus `r_expr` as an expression in `theta`.
#[derive(Debug, Clone, PartialEq)]
pub struct TraceSpec {
    /// Optional trace name used in the legend.
    pub name: Option<String>,
    /// X expression for XY plots, or parameter expression for parametric XY.
    pub x_expr: Option<String>,
    /// Y expression for XY plots.
    pub y_expr: Option<String>,
    /// Radius expression for polar plots.
    pub r_expr: Option<String>,
    /// Angle expression for polar plots.
    pub theta_expr: Option<String>,
    /// Type of the trace.
    pub style: TraceStyle,
    /// Stroke dash style.
    pub line_style: LineStyle,
    /// Stroke thickness in document points.
    pub thickness: f64,
    /// Point symbol kind.
    pub symbol: SymbolKind,
    /// Point symbol half-extent in document points.
    pub symbol_size: f64,
    /// Trace color.
    pub color: Color,
    /// X axis index (0 primary, 1 secondary).
    pub x_axis: usize,
    /// Y axis index (0 primary, 1 secondary).
    pub y_axis: usize,
    /// Optional explicit sampling parameter name.
    pub parameter: Option<String>,
    /// Sampling domain override.
    pub domain: TraceDomain,
    /// Number of evenly spaced points at which a function is calculated, or
    /// `None` to choose them where the curve needs them.
    pub points: Option<usize>,
    /// Data expression for contour and 3D traces.
    ///
    /// For contour plots this is `z = f(x, y)` or an `M × N` matrix/expression.
    /// For 3D plots this may be `f(x, y)`, a matrix heightfield, an `M × 3`
    /// scatter matrix, `CreateMesh(...)`/`CreateSpace(...)`, or a parametric
    /// vector/curve expression. Unused by XY and polar traces.
    pub data_expr: Option<String>,
}

impl Default for TraceSpec {
    fn default() -> Self {
        Self {
            name: None,
            x_expr: None,
            y_expr: None,
            r_expr: None,
            theta_expr: None,
            style: TraceStyle::Lines,
            line_style: LineStyle::Solid,
            thickness: 1.0,
            symbol: SymbolKind::None,
            symbol_size: 3.0,
            color: Color::BLUE,
            x_axis: 0,
            y_axis: 0,
            parameter: None,
            domain: TraceDomain::Auto,
            points: None,
            data_expr: None,
        }
    }
}

impl TraceSpec {
    /// Build an XY function-of-x trace `y(x)`.
    pub fn function(y_expr: impl Into<String>) -> Self {
        Self {
            y_expr: Some(y_expr.into()),
            ..Self::default()
        }
    }

    /// Build an XY trace from x and y expressions (vectors, ranges, or
    /// parametric expressions).
    pub fn xy(x_expr: impl Into<String>, y_expr: impl Into<String>) -> Self {
        Self {
            x_expr: Some(x_expr.into()),
            y_expr: Some(y_expr.into()),
            ..Self::default()
        }
    }

    /// Build a polar trace `r(theta)`.
    pub fn polar(r_expr: impl Into<String>) -> Self {
        Self {
            r_expr: Some(r_expr.into()),
            ..Self::default()
        }
    }

    /// Build a polar trace from radius and angle expressions.
    pub fn polar_xy(r_expr: impl Into<String>, theta_expr: impl Into<String>) -> Self {
        Self {
            r_expr: Some(r_expr.into()),
            theta_expr: Some(theta_expr.into()),
            ..Self::default()
        }
    }

    /// Set the trace name.
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Set the trace rendering style.
    pub fn with_style(mut self, style: TraceStyle) -> Self {
        self.style = style;
        self
    }

    /// Set the stroke dash style.
    pub fn with_line_style(mut self, line_style: LineStyle) -> Self {
        self.line_style = line_style;
        self
    }

    /// Set the stroke thickness in document points.
    pub fn with_thickness(mut self, thickness: f64) -> Self {
        self.thickness = thickness;
        self
    }

    /// Set the point symbol shape.
    pub fn with_symbol(mut self, symbol: SymbolKind) -> Self {
        self.symbol = symbol;
        self
    }

    /// Set the point symbol half-extent in document points.
    pub fn with_symbol_size(mut self, symbol_size: f64) -> Self {
        self.symbol_size = symbol_size;
        self
    }

    /// Set the trace color.
    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Assign the trace to primary/secondary axes.
    pub fn with_axes(mut self, x_axis: usize, y_axis: usize) -> Self {
        self.x_axis = x_axis;
        self.y_axis = y_axis;
        self
    }

    /// Set an explicit sampling parameter name.
    pub fn with_parameter(mut self, parameter: impl Into<String>) -> Self {
        self.parameter = Some(parameter.into());
        self
    }

    /// Set the sampling domain.
    pub fn with_domain(mut self, domain: TraceDomain) -> Self {
        self.domain = domain;
        self
    }

    /// Draw symbols without a line between them.
    pub fn scatter(mut self, symbol: SymbolKind) -> Self {
        self.line_style = LineStyle::None;
        self.symbol = symbol;
        self
    }

    /// Set the number of evenly spaced points of a function.
    pub fn with_points(mut self, points: usize) -> Self {
        self.points = Some(points);
        self
    }

    /// Build a contour or 3D data trace from a single expression.
    pub fn data(expression: impl Into<String>) -> Self {
        Self {
            data_expr: Some(expression.into()),
            ..Self::default()
        }
    }

    /// Set the contour/3D data expression.
    pub fn with_data_expr(mut self, expression: impl Into<String>) -> Self {
        self.data_expr = Some(expression.into());
        self
    }

    /// Set an explicit numeric sampling range.
    pub fn with_range(mut self, min: f64, max: f64) -> Self {
        self.domain = TraceDomain::Range { min, max };
        self
    }
}

/// Orientation of a plot marker line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkerOrientation {
    /// Horizontal line at a constant Y value.
    Horizontal,
    /// Vertical line at a constant X value.
    Vertical,
}

/// Specification of a horizontal or vertical marker line.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkerSpec {
    /// Horizontal or vertical orientation.
    pub orientation: MarkerOrientation,
    /// Marker position.
    ///
    /// When `unit` is set, this value is expressed in `unit` and converted to
    /// the target axis display unit. Otherwise it is already in the target
    /// axis display unit (or SI when the axis has no display unit).
    pub value: f64,
    /// Axis index used for conversion and range checks.
    pub axis: usize,
    /// Optional unit symbol for `value`.
    pub unit: Option<String>,
    /// Optional marker label.
    pub label: Option<String>,
    /// Marker line color.
    pub color: Color,
    /// Marker line dash style.
    pub line_style: LineStyle,
    /// Marker line thickness in document points.
    pub thickness: f64,
}

impl MarkerSpec {
    /// Create a horizontal marker at a Y value on the primary Y axis.
    pub fn horizontal(value: f64) -> Self {
        Self {
            orientation: MarkerOrientation::Horizontal,
            value,
            axis: 0,
            unit: None,
            label: None,
            color: Color::DARK_GRAY,
            line_style: LineStyle::Dashed,
            thickness: 1.0,
        }
    }

    /// Create a vertical marker at an X value on the primary X axis.
    pub fn vertical(value: f64) -> Self {
        Self {
            orientation: MarkerOrientation::Vertical,
            value,
            axis: 0,
            unit: None,
            label: None,
            color: Color::DARK_GRAY,
            line_style: LineStyle::Dashed,
            thickness: 1.0,
        }
    }

    /// Set the marker axis index.
    pub fn with_axis(mut self, axis: usize) -> Self {
        self.axis = axis;
        self
    }

    /// Set the unit symbol of `value`.
    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    /// Set the marker label.
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Set the marker color.
    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Set the marker line dash style.
    pub fn with_line_style(mut self, line_style: LineStyle) -> Self {
        self.line_style = line_style;
        self
    }

    /// Set the marker thickness in document points.
    pub fn with_thickness(mut self, thickness: f64) -> Self {
        self.thickness = thickness;
        self
    }
}

/// Gridline appearance.
#[derive(Debug, Clone, PartialEq)]
pub struct GridSpec {
    /// Draw gridlines for X ticks.
    pub x: bool,
    /// Draw gridlines for Y ticks.
    pub y: bool,
    /// Gridline color.
    pub color: Color,
    /// Gridline thickness in document points.
    pub thickness: f64,
    /// Gridline dash style.
    pub line_style: LineStyle,
}

impl Default for GridSpec {
    fn default() -> Self {
        Self {
            x: true,
            y: true,
            // PlotCommonConstants.GridlinesDefaultColorHex = #FFA1A3A6,
            // drawn with a 0.5 pt pen in PlotGraphControl.DrawXYGridlines.
            color: Color::MATHCAD_GRID,
            thickness: 0.5,
            line_style: LineStyle::Solid,
        }
    }
}

impl GridSpec {
    /// Disable all gridlines.
    pub fn hidden() -> Self {
        Self {
            x: false,
            y: false,
            ..Self::default()
        }
    }
}

/// Plot background appearance.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BackgroundSpec {
    /// Canvas background color; `None` lets the page show through.
    pub color: Option<Color>,
}

/// Where the plot legend is placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LegendPosition {
    /// In a dedicated margin below the X axis and its tick labels, matching
    /// Mathcad Prime's default `PlotLegendPosition.Below`.
    #[default]
    Below,
    /// Inside the plot area at the top right.
    TopRight,
    /// Inside the plot area at the top left.
    TopLeft,
    /// Inside the plot area at the bottom right.
    BottomRight,
    /// Inside the plot area at the bottom left.
    BottomLeft,
}

/// Legend appearance and placement.
#[derive(Debug, Clone, PartialEq)]
pub struct LegendSpec {
    /// Whether to emit legend operations for trace expressions or names.
    pub visible: bool,
    /// Legend corner position.
    pub position: LegendPosition,
    /// Legend text color.
    pub text_color: Color,
    /// Legend box fill color; `None` leaves the background transparent.
    pub background: Option<Color>,
    /// Legend box border color.
    pub border_color: Color,
    /// Legend font size in document points.
    pub font_size: f64,
}

impl Default for LegendSpec {
    fn default() -> Self {
        Self {
            // Mathcad Prime leaves the plot legend hidden on new plots until
            // the user toggles Legend on, and places it below the plot when on.
            visible: false,
            position: LegendPosition::Below,
            text_color: Color::BLACK,
            background: Some(Color::WHITE),
            border_color: Color::GRAY,
            font_size: 9.0,
        }
    }
}

/// Sampling configuration for adaptive trace evaluation.
#[derive(Debug, Clone, PartialEq)]
pub struct SamplingConfig {
    /// Number of uniform intervals in the initial sampling grid.
    pub initial_intervals: usize,
    /// Maximum number of emitted valid points per trace of a function. Data
    /// is drawn as it is, up to [`PlotLimits::max_points_per_trace`].
    pub max_points: usize,
    /// Maximum adaptive refinement depth below the initial grid.
    pub max_depth: usize,
    /// Relative midpoint tolerance for adaptive refinement.
    pub tolerance: f64,
    /// Normalized jump threshold used to detect discontinuities.
    pub discontinuity_factor: f64,
}

impl Default for SamplingConfig {
    fn default() -> Self {
        Self {
            initial_intervals: 64,
            max_points: 4096,
            max_depth: 10,
            tolerance: 1.0e-3,
            discontinuity_factor: 0.25,
        }
    }
}

/// Hard evaluation and layout limits.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotLimits {
    /// Maximum number of traces in one plot.
    pub max_traces: usize,
    /// Hard cap on emitted points per trace.
    pub max_points_per_trace: usize,
    /// Hard cap on emitted points across all traces.
    pub max_total_points: usize,
    /// Maximum expression evaluation calls across the whole plot.
    pub max_eval_calls: usize,
    /// Maximum adaptive refinement depth permitted by `sampling`.
    pub max_refinement_depth: usize,
    /// Maximum ticks generated per axis.
    pub max_ticks_per_axis: usize,
    /// Target number of nice ticks for automatic axes.
    pub target_ticks: usize,
    /// Fractional padding added on each side of an auto-ranged axis.
    pub auto_range_padding: f64,
    /// Adaptive sampling configuration.
    pub sampling: SamplingConfig,
}

impl Default for PlotLimits {
    fn default() -> Self {
        Self {
            max_traces: 128,
            max_points_per_trace: 262_144,
            max_total_points: 1_048_576,
            max_eval_calls: 4_000_000,
            max_refinement_depth: 16,
            max_ticks_per_axis: 256,
            // Mathcad Prime's linear axes default to 11 major ticks (10 intervals).
            target_ticks: 10,
            auto_range_padding: 0.05,
            sampling: SamplingConfig::default(),
        }
    }
}

/// Complete plot document specification.
#[derive(Debug, Clone, PartialEq)]
pub struct Plot {
    /// XY or polar plot kind.
    pub kind: PlotKind,
    /// Plot title; empty means no title is drawn.
    pub title: String,
    /// X axes: index 0 is primary, optional index 1 is secondary.
    pub x_axes: Vec<AxisSpec>,
    /// Y axes: index 0 is primary, optional index 1 is secondary.
    pub y_axes: Vec<AxisSpec>,
    /// Traces to evaluate and draw.
    pub traces: Vec<TraceSpec>,
    /// Horizontal and vertical marker lines.
    pub markers: Vec<MarkerSpec>,
    /// Gridline settings.
    pub gridlines: GridSpec,
    /// Background settings.
    pub background: BackgroundSpec,
    /// Legend settings.
    pub legend: LegendSpec,
    /// Contour plot options when `kind` is [`PlotKind::Contour`].
    pub contour: Option<crate::contour::ContourSpec>,
    /// 3D plot options when `kind` is [`PlotKind::Plot3D`].
    pub plot3d: Option<crate::plot3d::Plot3DSpec>,
}

impl Plot {
    /// Create an empty plot of the given kind with one X and one Y axis.
    pub fn new(kind: PlotKind) -> Self {
        Self {
            kind,
            title: String::new(),
            x_axes: vec![AxisSpec::default()],
            y_axes: vec![AxisSpec::default()],
            traces: Vec::new(),
            markers: Vec::new(),
            gridlines: GridSpec::default(),
            background: BackgroundSpec::default(),
            legend: LegendSpec::default(),
            contour: None,
            plot3d: None,
        }
    }

    /// Create an empty XY plot.
    pub fn xy() -> Self {
        Self::new(PlotKind::Xy)
    }

    /// Create an empty polar plot.
    pub fn polar() -> Self {
        Self::new(PlotKind::Polar)
    }

    /// Create an empty contour plot with default contour options.
    pub fn contour() -> Self {
        let mut plot = Self::new(PlotKind::Contour);
        plot.contour = Some(crate::contour::ContourSpec::default());
        plot
    }

    /// Create an empty 3D plot with default surface, camera, and axis options.
    pub fn plot3d() -> Self {
        let mut plot = Self::new(PlotKind::Plot3D);
        plot.plot3d = Some(crate::plot3d::Plot3DSpec::default());
        plot
    }

    /// Set the plot title.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Replace the primary X axis.
    pub fn with_x_axis(mut self, axis: AxisSpec) -> Self {
        self.x_axes = vec![axis];
        self
    }

    /// Replace the primary Y axis.
    pub fn with_y_axis(mut self, axis: AxisSpec) -> Self {
        self.y_axes = vec![axis];
        self
    }

    /// Add a secondary X axis at index 1.
    pub fn with_secondary_x_axis(mut self, axis: AxisSpec) -> Self {
        if self.x_axes.is_empty() {
            self.x_axes.push(AxisSpec::default());
        }
        if self.x_axes.len() == 1 {
            self.x_axes.push(axis);
        } else {
            self.x_axes[1] = axis;
        }
        self
    }

    /// Add a secondary Y axis at index 1.
    pub fn with_secondary_y_axis(mut self, axis: AxisSpec) -> Self {
        if self.y_axes.is_empty() {
            self.y_axes.push(AxisSpec::default());
        }
        if self.y_axes.len() == 1 {
            self.y_axes.push(axis);
        } else {
            self.y_axes[1] = axis;
        }
        self
    }

    /// Append a trace.
    pub fn add_trace(&mut self, trace: TraceSpec) -> &mut Self {
        self.traces.push(trace);
        self
    }

    /// Append a marker.
    pub fn add_marker(&mut self, marker: MarkerSpec) -> &mut Self {
        self.markers.push(marker);
        self
    }

    /// Set gridline settings.
    pub fn with_gridlines(mut self, gridlines: GridSpec) -> Self {
        self.gridlines = gridlines;
        self
    }

    /// Set background settings.
    pub fn with_background(mut self, background: BackgroundSpec) -> Self {
        self.background = background;
        self
    }

    /// Set legend settings.
    pub fn with_legend(mut self, legend: LegendSpec) -> Self {
        self.legend = legend;
        self
    }
}

impl Default for Plot {
    fn default() -> Self {
        Self::xy()
    }
}
