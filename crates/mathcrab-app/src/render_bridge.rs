//! Pure layout-to-draw-op bridge for painting laid-out math boxes.
//!
//! This module has no GUI toolkit dependency. It flattens a
//! [`mathcrab_render::LayoutBox`] tree into a back-to-front list of primitive
//! [`DrawOp`]s in document points. Colours and screen transforms are applied by
//! the backend painter.

use std::ops::Range;

use mathcrab_core::NameLabel;
use mathcrab_render::{LayoutBox, LayoutStyle};

use crate::domain::MathLayout;

/// Maximum layout depth visited by the draw-op converter.
///
/// Layout trees produced by `mathcrab-render` are already depth-bounded; this
/// defensive cap keeps manually constructed or corrupted trees safe.
pub const MAX_DRAW_DEPTH: usize = 512;

/// Maximum number of draw operations emitted for one layout tree.
pub const MAX_DRAW_OPS: usize = 200_000;

/// Maximum rows or columns expanded for a matrix box.
pub const MAX_MATRIX_DIM: usize = 4096;

/// A point in document points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    /// Horizontal coordinate.
    pub x: f32,
    /// Vertical coordinate.
    pub y: f32,
}

/// An axis-aligned rectangle in document points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width (non-negative).
    pub width: f32,
    /// Height (non-negative).
    pub height: f32,
}

impl Rect {
    /// Construct a rectangle, clamping non-finite or negative extents to zero.
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x: finite_or_zero(x),
            y: finite_or_zero(y),
            width: finite_or_zero(width).max(0.0),
            height: finite_or_zero(height).max(0.0),
        }
    }

    /// True when `point` lies inside or on the boundary of this rectangle.
    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.x
            && point.y >= self.y
            && point.x <= self.x + self.width
            && point.y <= self.y + self.height
    }

    /// Right edge.
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// Bottom edge.
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

/// Pure drawing primitive produced from a layout tree.
#[derive(Debug, Clone, PartialEq)]
pub enum DrawOp {
    /// A single-line text run.
    TextRun {
        /// Top-left corner of the run box in document points. For rotated
        /// runs (`rotation_deg != 0`) this is the run's box center instead.
        origin: Point,
        /// Document-space y coordinate of the text baseline (center y for
        /// rotated runs).
        baseline: f32,
        /// Text content.
        text: String,
        /// Font size in points.
        font_size: f32,
        /// Whether the run uses an italic face.
        italic: bool,
        /// Whether the run uses a bold face.
        bold: bool,
        /// Explicit label of the name, which decides its color.
        label: Option<NameLabel>,
        /// Draw with 60% opacity (Mathcad Prime matrix index headings).
        muted: bool,
        /// Clockwise rotation in degrees around the box center.
        rotation_deg: f32,
        /// Optional source byte range for span-mapped editing.
        source: Option<Range<usize>>,
    },
    /// A filled rectangle, used for fraction bars, radical overbars and rules.
    Rule {
        /// Rectangle geometry.
        rect: Rect,
    },
    /// A straight stroked line segment.
    Line {
        /// Start point.
        from: Point,
        /// End point.
        to: Point,
        /// Stroke width in points.
        width: f32,
    },
    /// A stroked polyline, used for structured radical signs.
    Polyline {
        /// Vertices in order.
        points: Vec<Point>,
        /// Whether the path closes back to the first vertex.
        closed: bool,
        /// Stroke width in points.
        width: f32,
    },
}

impl DrawOp {
    /// Infer the semantic [`mathcrab_render::TextRole`] for a [`DrawOp::TextRun`],
    /// returning `None` for non-text draw operations.
    pub fn text_role(
        &self,
        is_unit: Option<&dyn Fn(&str) -> bool>,
    ) -> Option<mathcrab_render::TextRole> {
        match self {
            Self::TextRun {
                text, italic, bold, ..
            } => Some(mathcrab_render::TextStyle::infer_role_with(
                text,
                mathcrab_render::TextStyle {
                    italic: *italic,
                    bold: *bold,
                },
                is_unit,
            )),
            _ => None,
        }
    }
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

fn non_negative(value: f32) -> f32 {
    finite_or_zero(value).max(0.0)
}

/// Estimate the layout width of a plain text run using the deterministic
/// shaper's 0.6 em per-character advance.
pub fn text_width_estimate(text: &str, font_size: f32) -> f32 {
    non_negative(font_size) * 0.6 * text.chars().count() as f32
}

/// Flatten a laid-out math tree into draw operations.
///
/// `origin` is the top-left corner of the root box in document points.
/// The emitted operations are ordered back-to-front: rules and radicals are
/// emitted in tree order around their child text runs. Output is capped at
/// [`MAX_DRAW_OPS`] operations and [`MAX_DRAW_DEPTH`] tree depth.
pub fn layout_to_draw_ops(root: &LayoutBox, origin: Point) -> Vec<DrawOp> {
    let mut ops = Vec::new();
    emit_layout(root, origin, 0, &mut ops);
    ops
}

/// Flatten a full math region layout (optional definition head plus body).
///
/// The head text shares the body's baseline so definitions such as
/// `F := 3/4` keep their structured fraction on the right.
pub fn math_layout_to_draw_ops(
    layout: &MathLayout,
    style: &LayoutStyle,
    origin: Point,
) -> Vec<DrawOp> {
    let origin = Point {
        x: finite_or_zero(origin.x),
        y: finite_or_zero(origin.y),
    };
    let font_size = non_negative(style.font_size);
    let body_metrics = layout.body.metrics();
    let baseline = origin.y + non_negative(body_metrics.baseline.0);
    let head_width = layout
        .head
        .as_deref()
        .map_or(0.0, |head| text_width_estimate(head, font_size));
    let mut ops = Vec::new();
    if let Some(head) = &layout.head
        && !head.is_empty()
    {
        ops.push(DrawOp::TextRun {
            origin: Point {
                x: origin.x,
                y: baseline - font_size * 0.8,
            },
            baseline,
            text: head.clone(),
            font_size,
            italic: false,
            bold: false,
            label: None,
            muted: false,
            rotation_deg: 0.0,
            source: None,
        });
    }
    let body_origin = Point {
        x: origin.x + head_width,
        y: origin.y,
    };
    let mut body_ops = Vec::new();
    emit_layout(&layout.body, body_origin, 0, &mut body_ops);
    ops.extend(body_ops);
    ops
}

fn emit_layout(node: &LayoutBox, origin: Point, depth: usize, out: &mut Vec<DrawOp>) {
    if depth > MAX_DRAW_DEPTH || out.len() >= MAX_DRAW_OPS {
        return;
    }
    let ox = finite_or_zero(origin.x);
    let oy = finite_or_zero(origin.y);
    let origin = Point { x: ox, y: oy };
    match node {
        LayoutBox::Text(text) => {
            if text.text.is_empty() {
                return;
            }
            let metrics = text.metrics;
            let height = non_negative(metrics.height.0);
            let font_size = non_negative(text.font_size);
            if is_stretched_delimiter(&text.text, height, font_size) {
                emit_stretched_delimiter(&text.text, origin, metrics, out);
                return;
            }
            let baseline = oy + non_negative(metrics.baseline.0);
            let (run_origin, run_baseline) = if text.rotation_deg.abs() > 1.0e-6 {
                let center = Point {
                    x: ox + non_negative(metrics.width.0) / 2.0,
                    y: oy + non_negative(metrics.height.0) / 2.0,
                };
                (center, center.y)
            } else {
                (origin, baseline)
            };
            out.push(DrawOp::TextRun {
                origin: run_origin,
                baseline: run_baseline,
                text: text.text.to_string(),
                font_size,
                italic: text.style.italic,
                bold: text.style.bold,
                label: text.label,
                muted: text.muted,
                rotation_deg: text.rotation_deg,
                source: text.source.clone(),
            });
        }
        LayoutBox::Row(row) => {
            let row_baseline_y = oy + non_negative(row.metrics.baseline.0);
            let gap = non_negative(row.gap.0);
            let mut x = ox;
            for child in &row.children {
                if out.len() >= MAX_DRAW_OPS {
                    break;
                }
                let child_metrics = child.metrics();
                let child_y = row_baseline_y - non_negative(child_metrics.baseline.0);
                emit_layout(child, Point { x, y: child_y }, depth + 1, out);
                x += non_negative(child_metrics.width.0) + gap;
            }
        }
        LayoutBox::Fraction(fraction) => {
            let width = non_negative(fraction.metrics.width.0);
            let padding = non_negative(fraction.padding.0);
            let content_width = (width - 2.0 * padding).max(0.0);
            let gap = non_negative(fraction.gap.0);
            let thickness = non_negative(fraction.rule_thickness.0);

            let numerator_metrics = fraction.numerator.metrics();
            let numerator_width = non_negative(numerator_metrics.width.0);
            let numerator_x = ox + padding + (content_width - numerator_width).max(0.0) / 2.0;
            emit_layout(
                &fraction.numerator,
                Point {
                    x: numerator_x,
                    y: oy,
                },
                depth + 1,
                out,
            );

            let rule_y = oy + non_negative(numerator_metrics.height.0) + gap;
            out.push(DrawOp::Rule {
                rect: Rect::new(ox + padding, rule_y, content_width, thickness),
            });

            let denominator_metrics = fraction.denominator.metrics();
            let denominator_width = non_negative(denominator_metrics.width.0);
            let denominator_x = ox + padding + (content_width - denominator_width).max(0.0) / 2.0;
            let denominator_y = rule_y + thickness + gap;
            emit_layout(
                &fraction.denominator,
                Point {
                    x: denominator_x,
                    y: denominator_y,
                },
                depth + 1,
                out,
            );
        }
        LayoutBox::Superscript(script) => {
            let base_metrics = script.base.metrics();
            let script_metrics = script.script.metrics();
            let composite_baseline = oy + non_negative(script.metrics.baseline.0);
            let base_y = composite_baseline - non_negative(base_metrics.baseline.0);
            emit_layout(&script.base, Point { x: ox, y: base_y }, depth + 1, out);
            let shift = non_negative(script.shift.0);
            let script_baseline = composite_baseline - shift;
            let script_y = script_baseline - non_negative(script_metrics.baseline.0);
            let script_x = ox + non_negative(base_metrics.width.0) + non_negative(script.gap.0);
            emit_layout(
                &script.script,
                Point {
                    x: script_x,
                    y: script_y,
                },
                depth + 1,
                out,
            );
        }
        LayoutBox::Subscript(script) => {
            let base_metrics = script.base.metrics();
            let script_metrics = script.script.metrics();
            let composite_baseline = oy + non_negative(script.metrics.baseline.0);
            let base_y = composite_baseline - non_negative(base_metrics.baseline.0);
            emit_layout(&script.base, Point { x: ox, y: base_y }, depth + 1, out);
            let shift = non_negative(script.shift.0);
            let script_baseline = composite_baseline + shift;
            let script_y = script_baseline - non_negative(script_metrics.baseline.0);
            let script_x = ox + non_negative(base_metrics.width.0) + non_negative(script.gap.0);
            emit_layout(
                &script.script,
                Point {
                    x: script_x,
                    y: script_y,
                },
                depth + 1,
                out,
            );
        }
        LayoutBox::Radical(radical) => {
            let radicand_metrics = radical.radicand.metrics();
            let rule_thickness = non_negative(radical.rule_thickness.0);
            let clearance = non_negative(radical.clearance.0);
            let gap = non_negative(radical.gap.0);
            let sign_width = non_negative(radical.sign_width.0);
            let radicand_top = rule_thickness + clearance;
            let radicand_height = non_negative(radicand_metrics.height.0);
            let radicand_baseline = non_negative(radicand_metrics.baseline.0);

            let index_metrics = radical.index.as_ref().map(|index| index.metrics());
            let index_width = index_metrics.map_or(0.0, |metrics| non_negative(metrics.width.0));
            let top_extra = index_metrics.map_or(0.0, |metrics| {
                (non_negative(metrics.height.0) - radicand_top).max(0.0)
            });
            let top = oy + top_extra;

            if let Some(index) = &radical.index {
                emit_layout(index, Point { x: ox, y: oy }, depth + 1, out);
            }

            let radicand_x = ox + sign_width + gap;
            let radicand_y = top + radicand_top;
            emit_layout(
                &radical.radicand,
                Point {
                    x: radicand_x,
                    y: radicand_y,
                },
                depth + 1,
                out,
            );

            let bar_width = gap + non_negative(radicand_metrics.width.0);
            out.push(DrawOp::Rule {
                rect: Rect::new(ox + sign_width, top, bar_width, rule_thickness),
            });

            let sign_x = ox + index_width;
            let glyph_width = (sign_width - index_width).max(0.0);
            let mid_y = radicand_y + radicand_baseline * 0.6;
            let low_y = radicand_y + radicand_height.max(radicand_baseline);
            let sign_stroke = rule_thickness.max(0.5).min(glyph_width.max(0.5));
            let points = vec![
                Point {
                    x: sign_x,
                    y: mid_y,
                },
                Point {
                    x: sign_x + glyph_width * 0.22,
                    y: mid_y - radicand_baseline * 0.08,
                },
                Point {
                    x: sign_x + glyph_width * 0.48,
                    y: low_y,
                },
                Point {
                    x: sign_x + glyph_width,
                    y: top + rule_thickness * 0.5,
                },
            ];
            out.push(DrawOp::Polyline {
                points,
                closed: false,
                width: sign_stroke,
            });
        }
        LayoutBox::Matrix(matrix) => {
            let row_count = matrix.rows.len().min(MAX_MATRIX_DIM);
            let column_count = matrix
                .rows
                .iter()
                .take(row_count)
                .map(Vec::len)
                .max()
                .unwrap_or(0)
                .min(MAX_MATRIX_DIM);
            if row_count == 0 || column_count == 0 {
                return;
            }

            let column_gap = non_negative(matrix.column_gap.0);
            let row_gap = non_negative(matrix.row_gap.0);
            let mut column_x = Vec::with_capacity(column_count);
            let mut x = ox;
            for column in 0..column_count {
                column_x.push(x);
                let width = matrix
                    .column_widths
                    .get(column)
                    .map_or(0.0, |width| non_negative(width.0));
                x += width + column_gap;
            }

            let mut row_y = oy;
            for (row_index, row) in matrix.rows.iter().take(row_count).enumerate() {
                if out.len() >= MAX_DRAW_OPS {
                    break;
                }
                let row_height = matrix
                    .row_heights
                    .get(row_index)
                    .map_or(0.0, |height| non_negative(height.0));
                let row_baseline = matrix
                    .row_baselines
                    .get(row_index)
                    .map_or(0.0, |baseline| non_negative(baseline.0));
                for (column_index, cell) in row.iter().take(column_count).enumerate() {
                    if out.len() >= MAX_DRAW_OPS {
                        break;
                    }
                    let cell_x = column_x.get(column_index).copied().unwrap_or(ox);
                    let cell_metrics = cell.metrics();
                    let cell_y = row_y + row_baseline - non_negative(cell_metrics.baseline.0);
                    emit_layout(
                        cell,
                        Point {
                            x: cell_x,
                            y: cell_y,
                        },
                        depth + 1,
                        out,
                    );
                }
                row_y += row_height + row_gap;
            }
        }
        LayoutBox::Accent(accent) => emit_accent(accent, origin, depth, out),
        LayoutBox::Derivative(derivative) => emit_derivative(derivative, origin, depth, out),
        LayoutBox::Integral(integral) => emit_integral(integral, origin, depth, out),
        LayoutBox::BigOperator(operator) => emit_big_operator(operator, origin, depth, out),
        LayoutBox::Limit(limit) => emit_limit(limit, origin, depth, out),
        LayoutBox::Program(program) => emit_program(program, origin, depth, out),
        LayoutBox::Symbolic(symbolic) => emit_symbolic(symbolic, origin, depth, out),
    }
}

fn emit_accent(
    accent: &mathcrab_render::Accent,
    origin: Point,
    depth: usize,
    out: &mut Vec<DrawOp>,
) {
    let ox = finite_or_zero(origin.x);
    let oy = finite_or_zero(origin.y);
    let clearance = non_negative(accent.clearance.0);
    let thickness = non_negative(accent.rule_thickness.0);
    let child_metrics = accent.child.metrics();
    let accent_height = clearance + thickness;
    emit_layout(
        &accent.child,
        Point {
            x: ox,
            y: oy + accent_height,
        },
        depth + 1,
        out,
    );
    let width = non_negative(child_metrics.width.0).max(non_negative(accent.metrics.width.0));
    let accent_y = oy + clearance + thickness * 0.5;
    match accent.kind {
        mathcrab_render::AccentKind::Conjugate => {
            out.push(DrawOp::Rule {
                rect: Rect::new(ox, accent_y - thickness * 0.5, width, thickness.max(0.6)),
            });
        }
        mathcrab_render::AccentKind::Vectorize => {
            let start_x = ox + width * 0.04;
            let end_x = ox + width * 0.96;
            out.push(DrawOp::Line {
                from: Point {
                    x: start_x,
                    y: accent_y,
                },
                to: Point {
                    x: end_x,
                    y: accent_y,
                },
                width: thickness.max(0.7),
            });
            let head = (end_x - start_x).abs().max(4.0) * 0.22;
            out.push(DrawOp::Polyline {
                points: vec![
                    Point {
                        x: end_x - head,
                        y: accent_y - head * 0.75,
                    },
                    Point {
                        x: end_x,
                        y: accent_y,
                    },
                    Point {
                        x: end_x - head,
                        y: accent_y + head * 0.75,
                    },
                ],
                closed: false,
                width: thickness.max(0.7),
            });
        }
    }
}

fn emit_derivative(
    derivative: &mathcrab_render::DerivativeBox,
    origin: Point,
    depth: usize,
    out: &mut Vec<DrawOp>,
) {
    let ox = finite_or_zero(origin.x);
    let oy = finite_or_zero(origin.y);
    let padding = non_negative(derivative.padding.0);
    let gap = non_negative(derivative.gap.0);
    let thickness = non_negative(derivative.rule_thickness.0);
    let body_gap = non_negative(derivative.body_gap.0);
    let num_m = derivative.numerator.metrics();
    let den_m = derivative.denominator.metrics();
    let body_m = derivative.body.metrics();
    let content_width = non_negative(num_m.width.0).max(non_negative(den_m.width.0));
    let operator_width = content_width + 2.0 * padding;
    let operator_height =
        non_negative(num_m.height.0) + gap + thickness + gap + non_negative(den_m.height.0);
    let total_height = non_negative(derivative.metrics.height.0);
    let operator_top = oy + (total_height - operator_height).max(0.0) / 2.0;
    let num_x = ox + padding + (content_width - non_negative(num_m.width.0)).max(0.0) / 2.0;
    emit_layout(
        &derivative.numerator,
        Point {
            x: num_x,
            y: operator_top,
        },
        depth + 1,
        out,
    );
    let rule_y = operator_top + non_negative(num_m.height.0) + gap;
    out.push(DrawOp::Rule {
        rect: Rect::new(ox + padding, rule_y, content_width, thickness),
    });
    let den_y = rule_y + thickness + gap;
    let den_x = ox + padding + (content_width - non_negative(den_m.width.0)).max(0.0) / 2.0;
    emit_layout(
        &derivative.denominator,
        Point { x: den_x, y: den_y },
        depth + 1,
        out,
    );
    let body_y = oy + (total_height - non_negative(body_m.height.0)).max(0.0) / 2.0;
    emit_layout(
        &derivative.body,
        Point {
            x: ox + operator_width + body_gap,
            y: body_y,
        },
        depth + 1,
        out,
    );
}

fn emit_integral(
    integral: &mathcrab_render::IntegralBox,
    origin: Point,
    depth: usize,
    out: &mut Vec<DrawOp>,
) {
    let ox = finite_or_zero(origin.x);
    let oy = finite_or_zero(origin.y);
    let gap = non_negative(integral.gap.0);
    let diff_gap = non_negative(integral.differential_gap.0);
    let limit_gap = non_negative(integral.limit_gap.0);
    let sym_m = integral.symbol.metrics();
    let upper_m = integral.upper.as_ref().map(|boxed| boxed.metrics());
    let lower_m = integral.lower.as_ref().map(|boxed| boxed.metrics());
    let integrand_m = integral.integrand.metrics();
    let diff_m = integral.differential.metrics();
    let stack_width = non_negative(sym_m.width.0)
        .max(upper_m.map_or(0.0, |m| non_negative(m.width.0)))
        .max(lower_m.map_or(0.0, |m| non_negative(m.width.0)));
    let mut stack_height = non_negative(sym_m.height.0);
    if let Some(m) = upper_m {
        stack_height += limit_gap + non_negative(m.height.0);
    }
    if let Some(m) = lower_m {
        stack_height += limit_gap + non_negative(m.height.0);
    }
    let total_height = non_negative(integral.metrics.height.0);
    let mut stack_y = oy + (total_height - stack_height).max(0.0) / 2.0;
    if let Some(upper) = &integral.upper {
        let m = upper.metrics();
        let x = ox + (stack_width - non_negative(m.width.0)).max(0.0) / 2.0;
        emit_layout(upper, Point { x, y: stack_y }, depth + 1, out);
        stack_y += non_negative(m.height.0) + limit_gap;
    }
    let sym_x = ox + (stack_width - non_negative(sym_m.width.0)).max(0.0) / 2.0;
    emit_layout(
        &integral.symbol,
        Point {
            x: sym_x,
            y: stack_y,
        },
        depth + 1,
        out,
    );
    stack_y += non_negative(sym_m.height.0);
    if let Some(lower) = &integral.lower {
        stack_y += limit_gap;
        let m = lower.metrics();
        let x = ox + (stack_width - non_negative(m.width.0)).max(0.0) / 2.0;
        emit_layout(lower, Point { x, y: stack_y }, depth + 1, out);
    }
    let body_height = non_negative(integrand_m.height.0).max(non_negative(diff_m.height.0));
    let body_top = oy + (total_height - body_height).max(0.0) / 2.0;
    let body_baseline = non_negative(integrand_m.baseline.0).max(non_negative(diff_m.baseline.0));
    let body_x = ox + stack_width + gap;
    emit_layout(
        &integral.integrand,
        Point {
            x: body_x,
            y: body_top + body_baseline - non_negative(integrand_m.baseline.0),
        },
        depth + 1,
        out,
    );
    emit_layout(
        &integral.differential,
        Point {
            x: body_x + non_negative(integrand_m.width.0) + diff_gap,
            y: body_top + body_baseline - non_negative(diff_m.baseline.0),
        },
        depth + 1,
        out,
    );
}

fn emit_big_operator(
    operator: &mathcrab_render::BigOperatorBox,
    origin: Point,
    depth: usize,
    out: &mut Vec<DrawOp>,
) {
    let ox = finite_or_zero(origin.x);
    let oy = finite_or_zero(origin.y);
    let gap = non_negative(operator.gap.0);
    let limit_gap = non_negative(operator.limit_gap.0);
    let sym_m = operator.symbol.metrics();
    let upper_m = operator.upper.as_ref().map(|boxed| boxed.metrics());
    let lower_m = operator.lower.as_ref().map(|boxed| boxed.metrics());
    let body_m = operator.body.metrics();
    let stack_width = non_negative(sym_m.width.0)
        .max(upper_m.map_or(0.0, |m| non_negative(m.width.0)))
        .max(lower_m.map_or(0.0, |m| non_negative(m.width.0)));
    let mut stack_height = non_negative(sym_m.height.0);
    if let Some(m) = upper_m {
        stack_height += limit_gap + non_negative(m.height.0);
    }
    if let Some(m) = lower_m {
        stack_height += limit_gap + non_negative(m.height.0);
    }
    let total_height = non_negative(operator.metrics.height.0);
    let mut stack_y = oy + (total_height - stack_height).max(0.0) / 2.0;
    if let Some(upper) = &operator.upper {
        let m = upper.metrics();
        let x = ox + (stack_width - non_negative(m.width.0)).max(0.0) / 2.0;
        emit_layout(upper, Point { x, y: stack_y }, depth + 1, out);
        stack_y += non_negative(m.height.0) + limit_gap;
    }
    let sym_x = ox + (stack_width - non_negative(sym_m.width.0)).max(0.0) / 2.0;
    emit_layout(
        &operator.symbol,
        Point {
            x: sym_x,
            y: stack_y,
        },
        depth + 1,
        out,
    );
    stack_y += non_negative(sym_m.height.0);
    if let Some(lower) = &operator.lower {
        stack_y += limit_gap;
        let m = lower.metrics();
        let x = ox + (stack_width - non_negative(m.width.0)).max(0.0) / 2.0;
        emit_layout(lower, Point { x, y: stack_y }, depth + 1, out);
    }
    let body_y = oy + (total_height - non_negative(body_m.height.0)).max(0.0) / 2.0;
    emit_layout(
        &operator.body,
        Point {
            x: ox + stack_width + gap,
            y: body_y,
        },
        depth + 1,
        out,
    );
}

fn emit_limit(
    limit: &mathcrab_render::LimitBox,
    origin: Point,
    depth: usize,
    out: &mut Vec<DrawOp>,
) {
    let ox = finite_or_zero(origin.x);
    let oy = finite_or_zero(origin.y);
    let gap = non_negative(limit.gap.0);
    let under_gap = non_negative(limit.under_gap.0);
    let label_m = limit.label.metrics();
    let cond_m = limit.condition.metrics();
    let body_m = limit.body.metrics();
    let stack_width = non_negative(label_m.width.0).max(non_negative(cond_m.width.0));
    let stack_height = non_negative(label_m.height.0) + under_gap + non_negative(cond_m.height.0);
    let total_height = non_negative(limit.metrics.height.0);
    let stack_top = oy + (total_height - stack_height).max(0.0) / 2.0;
    let label_x = ox + (stack_width - non_negative(label_m.width.0)).max(0.0) / 2.0;
    emit_layout(
        &limit.label,
        Point {
            x: label_x,
            y: stack_top,
        },
        depth + 1,
        out,
    );
    let cond_y = stack_top + non_negative(label_m.height.0) + under_gap;
    let cond_x = ox + (stack_width - non_negative(cond_m.width.0)).max(0.0) / 2.0;
    emit_layout(
        &limit.condition,
        Point {
            x: cond_x,
            y: cond_y,
        },
        depth + 1,
        out,
    );
    let body_y = oy + (total_height - non_negative(body_m.height.0)).max(0.0) / 2.0;
    emit_layout(
        &limit.body,
        Point {
            x: ox + stack_width + gap,
            y: body_y,
        },
        depth + 1,
        out,
    );
}

fn emit_program(
    program: &mathcrab_render::ProgramBox,
    origin: Point,
    depth: usize,
    out: &mut Vec<DrawOp>,
) {
    let ox = finite_or_zero(origin.x);
    let oy = finite_or_zero(origin.y);
    let padding = non_negative(program.padding.0);
    let line_gap = non_negative(program.line_gap.0);
    let indent_width = non_negative(program.indent_width.0);
    let bar_width = non_negative(program.bar_width.0);
    let bar_gap = non_negative(program.bar_gap.0);
    let height = non_negative(program.metrics.height.0);
    let top = oy + padding;
    let bottom = (oy + height - padding).max(top);
    // Mathcad Prime 12 draws program blocks with a double outer vertical bar
    // (`||`) plus a nested double bar around every indented control body.
    let first_bar_x = ox + bar_width * 0.5;
    let second_bar_x = first_bar_x + (bar_width * 1.7).max(1.7);
    let stroke = bar_width.max(1.0);
    for bar_x in [first_bar_x, second_bar_x] {
        if out.len() >= MAX_DRAW_OPS {
            break;
        }
        out.push(DrawOp::Line {
            from: Point { x: bar_x, y: top },
            to: Point {
                x: bar_x,
                y: bottom,
            },
            width: stroke,
        });
    }
    let mut lines: Vec<(f32, f32, usize)> = Vec::with_capacity(program.lines.len());
    let mut y = top;
    for line in &program.lines {
        let line_height = non_negative(line.content.metrics().height.0).max(1.0);
        lines.push((y, y + line_height, line.indent));
        y += line_height + line_gap;
    }
    let max_indent = lines
        .iter()
        .map(|(_, _, indent)| *indent)
        .max()
        .unwrap_or(0);
    let base_x = ox + bar_width + bar_gap;
    for level in 1..=max_indent {
        let mut run_start: Option<f32> = None;
        let mut run_end = 0.0_f32;
        let flush = |start: &mut Option<f32>, end: f32, out: &mut Vec<DrawOp>| {
            let Some(run_top) = start.take() else {
                return;
            };
            let x = base_x + (level as f32 - 1.0) * indent_width + indent_width * 0.42;
            let nested_stroke = (bar_width * 0.72).max(0.8);
            let separation = (bar_width * 1.15).max(1.25);
            for offset in [0.0_f32, separation] {
                if out.len() >= MAX_DRAW_OPS {
                    break;
                }
                out.push(DrawOp::Line {
                    from: Point {
                        x: x + offset,
                        y: run_top,
                    },
                    to: Point {
                        x: x + offset,
                        y: end,
                    },
                    width: nested_stroke,
                });
            }
        };
        for &(line_top, line_bottom, indent) in &lines {
            if indent >= level {
                if run_start.is_none() {
                    run_start = Some(line_top);
                }
                run_end = line_bottom;
            } else if run_start.is_some() {
                flush(&mut run_start, run_end, out);
            }
        }
        if run_start.is_some() {
            flush(&mut run_start, run_end, out);
        }
    }
    let mut y = top;
    for line in &program.lines {
        if out.len() >= MAX_DRAW_OPS {
            break;
        }
        let m = line.content.metrics();
        let x = ox + bar_width + bar_gap + line.indent as f32 * indent_width;
        emit_layout(&line.content, Point { x, y }, depth + 1, out);
        y += non_negative(m.height.0) + line_gap;
    }
}

/// Gap between the tip of a stretched arrow and the end of its column, in em.
const ARROW_TIP_INSET_EM: f32 = 0.08;
/// Height of a stretched arrow's shaft above the baseline, in em.
const ARROW_AXIS_EM: f32 = 0.21;
/// Stroke thickness of a stretched arrow, in em.
const ARROW_STROKE_EM: f32 = 0.055;
/// Length and half-height of a stretched arrow's head, in em.
const ARROW_HEAD_EM: (f32, f32) = (0.24, 0.13);

fn emit_symbolic(
    symbolic: &mathcrab_render::SymbolicBox,
    origin: Point,
    depth: usize,
    out: &mut Vec<DrawOp>,
) {
    let ox = finite_or_zero(origin.x);
    let oy = finite_or_zero(origin.y);
    let gap = non_negative(symbolic.gap.0);
    let keyword_gap = non_negative(symbolic.keyword_gap.0);
    let arrow_m = symbolic.arrow.metrics();
    let mut stack_width = 0.0_f32;
    let mut stack_height = 0.0_f32;
    for (index, keyword) in symbolic.keywords.iter().enumerate() {
        let m = keyword.metrics();
        stack_width = stack_width.max(non_negative(m.width.0));
        if index > 0 {
            stack_height += keyword_gap;
        }
        stack_height += non_negative(m.height.0);
    }
    let has_keywords = !symbolic.keywords.is_empty();
    let column_width = stack_width.max(non_negative(arrow_m.width.0));
    let column_baseline = if has_keywords {
        stack_height + keyword_gap + non_negative(arrow_m.baseline.0)
    } else {
        non_negative(arrow_m.baseline.0)
    };
    let baseline_y = oy + non_negative(symbolic.metrics.baseline.0);
    let column_top = baseline_y - column_baseline;
    let mut x = ox;
    if let Some(lhs) = &symbolic.lhs {
        let m = lhs.metrics();
        emit_layout(
            lhs,
            Point {
                x,
                y: baseline_y - non_negative(m.baseline.0),
            },
            depth + 1,
            out,
        );
        x += non_negative(m.width.0) + gap;
    }
    let column_x = x;
    let mut keyword_y = column_top;
    for keyword in &symbolic.keywords {
        let m = keyword.metrics();
        let kw_x = column_x + (column_width - non_negative(m.width.0)).max(0.0) / 2.0;
        emit_layout(
            keyword,
            Point {
                x: kw_x,
                y: keyword_y,
            },
            depth + 1,
            out,
        );
        keyword_y += non_negative(m.height.0) + keyword_gap;
    }
    let arrow_y = if has_keywords {
        column_top + stack_height + keyword_gap
    } else {
        column_top
    };
    if has_keywords && let LayoutBox::Text(glyph) = symbolic.arrow.as_ref() {
        // Like Prime, the arrow stretches under the whole keyword stack; draw
        // it as strokes so shaft and head join cleanly at every scale.
        let em = non_negative(glyph.font_size);
        let y = arrow_y + non_negative(arrow_m.baseline.0) - em * ARROW_AXIS_EM;
        let tip = column_x + column_width - em * ARROW_TIP_INSET_EM;
        let stroke = em * ARROW_STROKE_EM;
        let (head_length, head_half) = (em * ARROW_HEAD_EM.0, em * ARROW_HEAD_EM.1);
        out.push(DrawOp::Rule {
            rect: Rect::new(
                column_x,
                y - stroke / 2.0,
                (tip - stroke / 2.0 - column_x).max(0.0),
                stroke,
            ),
        });
        out.push(DrawOp::Polyline {
            points: vec![
                Point {
                    x: tip - head_length,
                    y: y - head_half,
                },
                Point { x: tip, y },
                Point {
                    x: tip - head_length,
                    y: y + head_half,
                },
            ],
            closed: false,
            width: stroke,
        });
    } else {
        emit_layout(
            &symbolic.arrow,
            Point {
                x: column_x + (column_width - non_negative(arrow_m.width.0)).max(0.0) / 2.0,
                y: arrow_y,
            },
            depth + 1,
            out,
        );
    }
    if let Some(result) = &symbolic.result {
        let m = result.metrics();
        emit_layout(
            result,
            Point {
                x: column_x + column_width + gap,
                y: baseline_y - non_negative(m.baseline.0),
            },
            depth + 1,
            out,
        );
    }
}

fn is_stretched_delimiter(text: &str, height: f32, font_size: f32) -> bool {
    matches!(text, "[" | "]" | "(" | ")" | "{" | "}" | "|" | "⟨" | "⟩")
        && font_size > 0.0
        && height > font_size * 1.6
}

fn emit_stretched_delimiter(
    glyph: &str,
    origin: Point,
    metrics: mathcrab_render::Metrics,
    out: &mut Vec<DrawOp>,
) {
    let x = finite_or_zero(origin.x);
    let y = finite_or_zero(origin.y);
    let width = non_negative(metrics.width.0);
    let height = non_negative(metrics.height.0);
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let stroke = (width * 0.14).clamp(0.75, 1.35);
    let left = x + stroke * 0.5;
    let right = x + width - stroke * 0.5;
    let mid = (left + right) * 0.5;
    let top = y + (stroke * 0.35).min(height * 0.02);
    let bottom = y + height - (stroke * 0.35).min(height * 0.02);
    match glyph {
        "[" => {
            out.push(DrawOp::Polyline {
                points: vec![
                    Point { x: right, y: top },
                    Point { x: left, y: top },
                    Point { x: left, y: bottom },
                    Point {
                        x: right,
                        y: bottom,
                    },
                ],
                closed: false,
                width: stroke,
            });
        }
        "]" => {
            out.push(DrawOp::Polyline {
                points: vec![
                    Point { x: left, y: top },
                    Point { x: right, y: top },
                    Point {
                        x: right,
                        y: bottom,
                    },
                    Point { x: left, y: bottom },
                ],
                closed: false,
                width: stroke,
            });
        }
        "|" => {
            out.push(DrawOp::Line {
                from: Point { x: mid, y: top },
                to: Point { x: mid, y: bottom },
                width: stroke,
            });
        }
        "(" | ")" => {
            // Smooth cubic-bezier parenthesis that grows vertically without
            // getting fat horizontally, matching Mathcad Prime's vector
            // delimiters around fractions, radicals and matrices.
            let sign = if glyph == "(" { 1.0 } else { -1.0 };
            let tip_x = mid + sign * (width - stroke) * 0.42;
            let belly_x = mid - sign * (width - stroke) * 0.42;
            let handle_y = height * 0.18;
            let p0 = (tip_x, top);
            let p1 = (belly_x, top + handle_y);
            let p2 = (belly_x, bottom - handle_y);
            let p3 = (tip_x, bottom);
            let mut points = Vec::with_capacity(19);
            for step in 0..=18 {
                let t = step as f32 / 18.0;
                let u = 1.0 - t;
                let bx = u * u * u * p0.0
                    + 3.0 * u * u * t * p1.0
                    + 3.0 * u * t * t * p2.0
                    + t * t * t * p3.0;
                let by = u * u * u * p0.1
                    + 3.0 * u * u * t * p1.1
                    + 3.0 * u * t * t * p2.1
                    + t * t * t * p3.1;
                points.push(Point { x: bx, y: by });
            }
            out.push(DrawOp::Polyline {
                points,
                closed: false,
                width: stroke,
            });
        }
        "{" | "}" => {
            let outward = if glyph == "{" { left } else { right };
            let inward = if glyph == "{" { right } else { left };
            let points = vec![
                Point { x: inward, y: top },
                Point {
                    x: mid,
                    y: top + height * 0.12,
                },
                Point {
                    x: mid,
                    y: y + height * 0.5 - height * 0.05,
                },
                Point {
                    x: outward,
                    y: y + height * 0.5,
                },
                Point {
                    x: mid,
                    y: y + height * 0.5 + height * 0.05,
                },
                Point {
                    x: mid,
                    y: bottom - height * 0.12,
                },
                Point {
                    x: inward,
                    y: bottom,
                },
            ];
            out.push(DrawOp::Polyline {
                points,
                closed: false,
                width: stroke,
            });
        }
        "⟨" | "⟩" => {
            let apex = if glyph == "⟨" { left } else { right };
            let base = if glyph == "⟨" { right } else { left };
            out.push(DrawOp::Polyline {
                points: vec![
                    Point { x: base, y: top },
                    Point {
                        x: apex,
                        y: y + height * 0.5,
                    },
                    Point { x: base, y: bottom },
                ],
                closed: false,
                width: stroke,
            });
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::Expr;
    use mathcrab_render::{
        Baseline, Height, Matrix, Metrics, Width, layout, layout_matrix, layout_radical,
    };

    fn sample_number(value: f64) -> LayoutBox {
        layout(&Expr::Number(value), &LayoutStyle::default())
    }

    #[test]
    fn fraction_emits_rule_and_centered_runs() {
        let expr = Expr::Binary {
            op: mathcrab_core::BinOp::Div,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(Expr::Number(222.0)),
        };
        let laid_out = layout(&expr, &LayoutStyle::default());
        let ops = layout_to_draw_ops(&laid_out, Point { x: 10.0, y: 20.0 });
        let rule = ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Rule { rect } => Some(*rect),
                _ => None,
            })
            .expect("fraction bar rule");
        let texts: Vec<(Point, f32, String)> = ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::TextRun {
                    origin,
                    baseline,
                    text,
                    ..
                } => Some((*origin, *baseline, text.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0].2, "1");
        assert_eq!(texts[1].2, "222");
        assert!(texts[0].1 < rule.y);
        assert!(texts[1].1 > rule.y + rule.height);
        assert!(rule.x >= 10.0);
        assert!(rule.width > 0.0);
        // Denominator is wider, numerator centered inside the same content width.
        assert!(texts[0].0.x > 10.0);
        assert!(texts[1].0.x >= 10.0);
    }

    #[test]
    fn superscript_lifts_script_baseline() {
        let expr = Expr::Binary {
            op: mathcrab_core::BinOp::Pow,
            lhs: Box::new(Expr::Ident("x".into())),
            rhs: Box::new(Expr::Number(2.0)),
        };
        let ops = layout_to_draw_ops(&layout(&expr, &LayoutStyle::default()), Point::default());
        let runs: Vec<(String, f32)> = ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::TextRun { text, baseline, .. } => Some((text.clone(), *baseline)),
                _ => None,
            })
            .collect();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].0, "x");
        assert_eq!(runs[1].0, "2");
        assert!(
            runs[1].1 < runs[0].1,
            "superscript baseline should be raised"
        );
    }

    #[test]
    fn subscript_lowers_script_baseline() {
        let style = LayoutStyle::default();
        let base = sample_number(1.0);
        let script = sample_number(2.0);
        let boxed = mathcrab_render::layout_subscript(base, script, &style);
        let ops = layout_to_draw_ops(&boxed, Point::default());
        let runs: Vec<(String, f32)> = ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::TextRun { text, baseline, .. } => Some((text.clone(), *baseline)),
                _ => None,
            })
            .collect();
        assert_eq!(runs.len(), 2);
        assert!(
            runs[1].1 > runs[0].1,
            "subscript baseline should be lowered"
        );
    }

    #[test]
    fn radical_emits_polyline_sign_and_overbar_rule() {
        let expr = Expr::Call {
            name: "sqrt".into(),
            args: vec![Expr::Ident("x".into())],
        };
        let ops = layout_to_draw_ops(&layout(&expr, &LayoutStyle::default()), Point::default());
        assert!(ops.iter().any(|op| matches!(op, DrawOp::Rule { .. })));
        assert!(ops.iter().any(|op| match op {
            DrawOp::Polyline { points, closed, .. } => points.len() >= 3 && !closed,
            _ => false,
        }));
        assert!(
            ops.iter()
                .any(|op| matches!(op, DrawOp::TextRun { text, .. } if text == "x"))
        );
    }

    #[test]
    fn indexed_radical_emits_index_and_does_not_panic() {
        let style = LayoutStyle::default();
        let radicand = sample_number(8.0);
        let index = sample_number(3.0);
        let boxed = layout_radical(radicand, Some(index), &style);
        let ops = layout_to_draw_ops(&boxed, Point::default());
        assert!(
            ops.iter()
                .any(|op| matches!(op, DrawOp::TextRun { text, .. } if text == "3"))
        );
        assert!(
            ops.iter()
                .any(|op| matches!(op, DrawOp::TextRun { text, .. } if text == "8"))
        );
        assert!(ops.iter().any(|op| matches!(op, DrawOp::Polyline { .. })));
    }

    #[test]
    fn indexed_radical_places_sign_right_of_index() {
        let style = LayoutStyle::default();
        let radicand = sample_number(8.0);
        let index = sample_number(3.0);
        let index_width = index.width().0;
        let boxed = layout_radical(radicand, Some(index), &style);
        let ops = layout_to_draw_ops(&boxed, Point::default());
        let index_x = ops
            .iter()
            .find_map(|op| match op {
                DrawOp::TextRun { origin, text, .. } if text == "3" => Some(origin.x),
                _ => None,
            })
            .expect("index run");
        let sign_x = ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Polyline { points, .. } => points.first().map(|point| point.x),
                _ => None,
            })
            .expect("radical sign polyline");
        assert!((index_x - 0.0).abs() < 1e-4);
        assert!(
            (sign_x - index_width).abs() < 1e-4,
            "radical sign starts after the index: {sign_x} vs {index_width}"
        );
    }

    #[test]
    fn matrix_expands_cells_and_tolerates_jagged_metadata() {
        let style = LayoutStyle::default();
        let rows = vec![
            vec![sample_number(1.0), sample_number(2.0)],
            vec![sample_number(3.0), sample_number(4.0)],
        ];
        let matrix = layout_matrix(&rows, &style);
        let ops = layout_to_draw_ops(&matrix, Point { x: 5.0, y: 6.0 });
        let texts: Vec<String> = ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::TextRun { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["1", "2", "3", "4"]);

        // Hand-built malformed matrix: missing widths, heights, baselines, extra empty row.
        let cell = sample_number(9.0);
        let malformed = LayoutBox::Matrix(Box::new(Matrix {
            metrics: Metrics::new(Width(0.0), Height(0.0), Baseline(0.0)),
            rows: vec![vec![cell.clone()], vec![cell]],
            column_widths: vec![],
            row_heights: vec![],
            row_baselines: vec![],
            column_gap: Width(f32::NAN),
            row_gap: Height(-1.0),
        }));
        let ops = layout_to_draw_ops(&malformed, Point::default());
        assert!(!ops.is_empty());
    }

    #[test]
    fn math_layout_prepends_head_on_body_baseline() {
        let style = LayoutStyle::default();
        let body = layout(
            &Expr::Binary {
                op: mathcrab_core::BinOp::Div,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            },
            &style,
        );
        let layout = MathLayout {
            head: Some("F := ".into()),
            body,
        };
        let expected_baseline = 20.0 + layout.body.metrics().baseline.0;
        let ops = math_layout_to_draw_ops(&layout, &style, Point { x: 10.0, y: 20.0 });
        let head = match &ops[0] {
            DrawOp::TextRun { baseline, text, .. } => {
                assert_eq!(text, "F := ");
                *baseline
            }
            other => panic!("expected head text run, got {other:?}"),
        };
        assert!((head - expected_baseline).abs() < 1e-4);
        assert!(
            ops.iter()
                .any(|op| matches!(op, DrawOp::TextRun { text, .. } if text == "1"))
        );
        assert!(
            ops.iter()
                .any(|op| matches!(op, DrawOp::Rule { rect } if rect.x > 10.0))
        );
    }
}
