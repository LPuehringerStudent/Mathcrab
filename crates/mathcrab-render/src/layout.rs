//! Expression-to-box layout engine.
//!
//! [`layout`] walks a [`mathcrab_core::Expr`] and produces a [`LayoutBox`]
//! tree. All spacing values in [`LayoutStyle`] are ratios of the configured
//! `font_size` (in em units), so changing the font size scales the entire
//! layout uniformly. No glyph data, fonts or GUI toolkit are used.

use mathcrab_core::{BinOp, Expr};

use crate::geometry::{Baseline, Height, Metrics, Width};
use crate::shaper::{DeterministicShaper, TextShaper};
use crate::tree::{
    Fraction, LayoutBox, Matrix, Radical, Row, Subscript, Superscript, Text, TextStyle,
};

/// Maximum recursion depth honoured by [`layout`].
///
/// Expressions nested deeper than this are replaced by an ellipsis text box
/// rather than risking a stack overflow on hostile input.
pub const MAX_LAYOUT_DEPTH: usize = 256;

/// Layout configuration, in document points and em-relative ratios.
///
/// `font_size` is the base font size in points. Every other length field is a
/// multiplier of `font_size` (except `italic_identifiers`, which is a flag).
/// Invalid (negative, infinite or NaN) values are treated as zero by the
/// layout engine; `script_scale` is additionally applied when laying out
/// script boxes.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutStyle {
    /// Base font size in points (default `12.0`).
    pub font_size: f32,
    /// Font size multiplier for superscripts and subscripts (default `0.7`).
    pub script_scale: f32,
    /// Horizontal gap around binary row operators, in em (default `0.25`).
    pub operator_gap: f32,
    /// Clearance on each side of a fraction bar, in em (default `0.15`).
    pub fraction_gap: f32,
    /// Horizontal padding on each side of a fraction, in em (default `0.1`).
    pub fraction_padding: f32,
    /// Fraction bar thickness, in em (default `0.06`).
    pub fraction_rule_thickness: f32,
    /// Upward baseline shift of a superscript, in em (default `0.4`).
    pub script_shift: f32,
    /// Downward baseline shift of a subscript, in em (default `0.2`).
    pub subscript_shift: f32,
    /// Horizontal gap between a radical sign and its radicand, in em (default `0.15`).
    pub radical_gap: f32,
    /// Vertical clearance between a radical's overbar and radicand, in em (default `0.15`).
    pub radical_clearance: f32,
    /// Nominal horizontal width of a radical sign, in em (default `0.7`).
    pub radical_sign_width: f32,
    /// Radical overbar thickness, in em (default `0.06`).
    pub radical_rule_thickness: f32,
    /// Horizontal gap between matrix columns, in em (default `0.8`).
    pub matrix_column_gap: f32,
    /// Vertical gap between matrix rows, in em (default `0.4`).
    pub matrix_row_gap: f32,
    /// Draw identifiers in italic (default `true`).
    pub italic_identifiers: bool,
}

impl Default for LayoutStyle {
    fn default() -> Self {
        Self {
            font_size: 12.0,
            script_scale: 0.7,
            operator_gap: 0.25,
            fraction_gap: 0.15,
            fraction_padding: 0.1,
            fraction_rule_thickness: 0.06,
            script_shift: 0.4,
            subscript_shift: 0.2,
            radical_gap: 0.15,
            radical_clearance: 0.15,
            radical_sign_width: 0.7,
            radical_rule_thickness: 0.06,
            matrix_column_gap: 0.8,
            matrix_row_gap: 0.4,
            italic_identifiers: true,
        }
    }
}

impl LayoutStyle {
    /// Create a style with the given base font size and all other defaults.
    pub fn new(font_size: f32) -> Self {
        Self {
            font_size,
            ..Self::default()
        }
    }

    /// Return a copy of this style with a different base font size.
    pub fn with_font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size;
        self
    }

    fn normalized(&self) -> Self {
        Self {
            font_size: non_negative(self.font_size),
            script_scale: non_negative(self.script_scale),
            operator_gap: non_negative(self.operator_gap),
            fraction_gap: non_negative(self.fraction_gap),
            fraction_padding: non_negative(self.fraction_padding),
            fraction_rule_thickness: non_negative(self.fraction_rule_thickness),
            script_shift: non_negative(self.script_shift),
            subscript_shift: non_negative(self.subscript_shift),
            radical_gap: non_negative(self.radical_gap),
            radical_clearance: non_negative(self.radical_clearance),
            radical_sign_width: non_negative(self.radical_sign_width),
            radical_rule_thickness: non_negative(self.radical_rule_thickness),
            matrix_column_gap: non_negative(self.matrix_column_gap),
            matrix_row_gap: non_negative(self.matrix_row_gap),
            italic_identifiers: self.italic_identifiers,
        }
    }

    fn script_style(&self) -> Self {
        let mut style = self.clone();
        style.font_size = non_negative(self.font_size * self.script_scale);
        style
    }

    fn em(&self, ratio: f32) -> f32 {
        non_negative(self.font_size * ratio)
    }
}

/// Lay out an expression using the deterministic metric model.
///
/// Uses [`DeterministicShaper`] defaults (0.6 em per character, 0.8 em ascent,
/// 0.2 em descent) so results are independent of installed fonts. Pass a
/// custom [`TextShaper`] to [`layout_with_shaper`] for font-backed metrics.
///
/// # Mapping
///
/// - numbers and identifiers become [`Text`] nodes (identifiers italic by
///   default);
/// - unary minus becomes a [`Row`] of `−` (`U+2212`) and its operand, with
///   parentheses when the operand is a non-power binary expression or another
///   negation;
/// - `+`, `-`, `*` become a [`Row`] of left operand, operator glyph (`+`, `−`,
///   `·`) and right operand, parenthesized according to precedence;
/// - `/` becomes a [`Fraction`];
/// - `^` becomes a [`Superscript`] whose exponent is laid out with the script
///   style scaled by `script_scale`;
/// - `sqrt(x)` becomes a [`Radical`] without an index; all other calls,
///   including nested calls, become a [`Row`] of name, parentheses and
///   comma-separated arguments;
/// - newer literal/operator/array AST variants (booleans, strings, affine
///   quantities, comparisons, logical operators, vectors, matrices, ranges and
///   indexing) fall back to a single [`Text`] box produced by
///   [`crate::to_text`]; use [`layout_matrix`] to lay out a grid directly.
pub fn layout(expr: &Expr, style: &LayoutStyle) -> LayoutBox {
    layout_with_shaper(expr, style, &DeterministicShaper::default())
}

/// Lay out an expression using a caller-supplied [`TextShaper`].
///
/// The shaper is queried for every text run at the effective font size
/// (including script-scaled runs). Non-finite or negative metrics returned by
/// the shaper are clamped so every emitted box satisfies the [`Metrics`]
/// invariants.
pub fn layout_with_shaper(expr: &Expr, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    let style = style.normalized();
    layout_expr(expr, &style, shaper, 0)
}

/// Build a [`Fraction`] box from already laid-out numerator and denominator.
///
/// The numerator and denominator are not re-laid-out; pass boxes from
/// [`layout`] or another public helper. The baseline lies at the center of the
/// fraction bar.
pub fn layout_fraction(
    numerator: LayoutBox,
    denominator: LayoutBox,
    style: &LayoutStyle,
) -> LayoutBox {
    fraction_box(numerator, denominator, &style.normalized())
}

/// Build a [`Superscript`] box from already laid-out base and script boxes.
///
/// The script baseline is raised by `script_shift * style.font_size`; the
/// script box's own font size is the caller's responsibility (the AST engine
/// scales it by `script_scale`).
pub fn layout_superscript(base: LayoutBox, script: LayoutBox, style: &LayoutStyle) -> LayoutBox {
    superscript_box(base, script, &style.normalized())
}

/// Build a [`Subscript`] box from already laid-out base and script boxes.
///
/// The script baseline is lowered by `subscript_shift * style.font_size`.
pub fn layout_subscript(base: LayoutBox, script: LayoutBox, style: &LayoutStyle) -> LayoutBox {
    subscript_box(base, script, &style.normalized())
}

/// Build a [`Radical`] box from an already laid-out radicand and optional index.
pub fn layout_radical(
    radicand: LayoutBox,
    index: Option<LayoutBox>,
    style: &LayoutStyle,
) -> LayoutBox {
    radical_box(radicand, index, &style.normalized())
}

/// Build a [`Matrix`] box from already laid-out cell boxes.
///
/// Rows may be jagged; missing cells count as zero-sized. An empty matrix or a
/// matrix with only empty rows produces zero metrics, no column widths and no
/// row heights. The matrix baseline is half of its total height.
pub fn layout_matrix(rows: &[Vec<LayoutBox>], style: &LayoutStyle) -> LayoutBox {
    matrix_box(rows, &style.normalized())
}

fn layout_expr(
    expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    depth: usize,
) -> LayoutBox {
    if depth > MAX_LAYOUT_DEPTH {
        return text_box("…", style.font_size, TextStyle::NORMAL, shaper, None);
    }

    match expr {
        Expr::Number(value) => text_box(
            value.to_string(),
            style.font_size,
            TextStyle::NORMAL,
            shaper,
            None,
        ),
        Expr::Ident(name) => text_box(
            name.clone(),
            style.font_size,
            TextStyle {
                italic: style.italic_identifiers,
                bold: false,
            },
            shaper,
            None,
        ),
        Expr::Neg(inner) => {
            let operand_expr = inner.as_ref();
            let mut operand = layout_expr(operand_expr, style, shaper, depth + 1);
            if needs_neg_parens(operand_expr) {
                operand = wrapped_parentheses(operand, style, shaper);
            }
            let minus = text_box("−", style.font_size, TextStyle::NORMAL, shaper, None);
            row_box(vec![minus, operand], Width::ZERO)
        }
        Expr::Call { name, args } => {
            if name == "sqrt" && args.len() == 1 {
                let radicand = layout_expr(&args[0], style, shaper, depth + 1);
                return radical_box(radicand, None, style);
            }

            let mut children = Vec::with_capacity(args.len() * 2 + 3);
            children.push(text_box(
                name.clone(),
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
            ));
            children.push(text_box(
                "(",
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
            ));
            for (index, arg) in args.iter().enumerate() {
                if index > 0 {
                    children.push(text_box(
                        ", ",
                        style.font_size,
                        TextStyle::NORMAL,
                        shaper,
                        None,
                    ));
                }
                children.push(layout_expr(arg, style, shaper, depth + 1));
            }
            children.push(text_box(
                ")",
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
            ));
            row_box(children, Width::ZERO)
        }
        Expr::Binary { op, lhs, rhs } => {
            layout_binary(*op, lhs.as_ref(), rhs.as_ref(), style, shaper, depth + 1)
        }
        Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Not(_)
        | Expr::Compare { .. }
        | Expr::Logical { .. }
        | Expr::Vector(_)
        | Expr::Matrix { .. }
        | Expr::Range { .. }
        | Expr::Index { .. } => text_box(
            crate::to_text(expr),
            style.font_size,
            TextStyle::NORMAL,
            shaper,
            None,
        ),
    }
}

fn layout_binary(
    op: BinOp,
    lhs: &Expr,
    rhs: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    depth: usize,
) -> LayoutBox {
    match op {
        BinOp::Div => {
            let numerator = layout_expr(lhs, style, shaper, depth);
            let denominator = layout_expr(rhs, style, shaper, depth);
            fraction_box(numerator, denominator, style)
        }
        BinOp::Pow => {
            let mut base = layout_expr(lhs, style, shaper, depth);
            if needs_parens(lhs, op, Side::Left) {
                base = wrapped_parentheses(base, style, shaper);
            }
            let script_style = style.script_style();
            let script = layout_expr(rhs, &script_style, shaper, depth);
            superscript_box(base, script, style)
        }
        BinOp::Add | BinOp::Sub | BinOp::Mul => {
            let mut left = layout_expr(lhs, style, shaper, depth);
            if needs_parens(lhs, op, Side::Left) {
                left = wrapped_parentheses(left, style, shaper);
            }
            let mut right = layout_expr(rhs, style, shaper, depth);
            if needs_parens(rhs, op, Side::Right) {
                right = wrapped_parentheses(right, style, shaper);
            }
            let glyph = match op {
                BinOp::Add => "+",
                BinOp::Sub => "−",
                BinOp::Mul => "·",
                BinOp::Div | BinOp::Pow => unreachable!("handled above"),
            };
            let operator = text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None);
            let gap = Width(style.em(style.operator_gap));
            row_box(vec![left, operator, right], gap)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

fn precedence(expr: &Expr) -> u8 {
    match expr {
        Expr::Number(_)
        | Expr::Ident(_)
        | Expr::Call { .. }
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Not(_)
        | Expr::Vector(_)
        | Expr::Matrix { .. }
        | Expr::Index { .. } => 5,
        Expr::Binary { op: BinOp::Pow, .. } => 4,
        Expr::Neg(_) => 3,
        Expr::Binary {
            op: BinOp::Mul | BinOp::Div,
            ..
        } => 2,
        Expr::Binary {
            op: BinOp::Add | BinOp::Sub,
            ..
        }
        | Expr::Compare { .. }
        | Expr::Logical { .. }
        | Expr::Range { .. } => 1,
    }
}

fn needs_parens(child: &Expr, parent: BinOp, side: Side) -> bool {
    match parent {
        // A power's base must be an atom-level box; nested powers and
        // negations need parentheses, e.g. `(-x)^2` and `(a^b)^c`. The
        // exponent is structurally grouped by the raised script box.
        BinOp::Pow => side == Side::Left && precedence(child) < 5,
        // Fraction bars group numerator and denominator structurally; no
        // literal parentheses are inserted around fraction components.
        BinOp::Div => false,
        BinOp::Mul => {
            if matches!(child, Expr::Neg(_)) {
                side == Side::Right
            } else {
                precedence(child) < 2
            }
        }
        BinOp::Add | BinOp::Sub => {
            if matches!(child, Expr::Neg(_)) && side == Side::Right {
                return true;
            }
            if side == Side::Right && matches!(parent, BinOp::Sub) && precedence(child) == 1 {
                return true;
            }
            precedence(child) < 1
        }
    }
}

fn needs_neg_parens(child: &Expr) -> bool {
    match child {
        Expr::Binary { op: BinOp::Pow, .. } => false,
        Expr::Binary { .. }
        | Expr::Neg(_)
        | Expr::Compare { .. }
        | Expr::Logical { .. }
        | Expr::Range { .. } => true,
        Expr::Number(_)
        | Expr::Ident(_)
        | Expr::Call { .. }
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Not(_)
        | Expr::Vector(_)
        | Expr::Matrix { .. }
        | Expr::Index { .. } => false,
    }
}

fn wrapped_parentheses(
    child: LayoutBox,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let open = text_box("(", style.font_size, TextStyle::NORMAL, shaper, None);
    let close = text_box(")", style.font_size, TextStyle::NORMAL, shaper, None);
    row_box(vec![open, child, close], Width::ZERO)
}

fn text_box(
    text: impl Into<String>,
    font_size: f32,
    style: TextStyle,
    shaper: &dyn TextShaper,
    source: Option<std::ops::Range<usize>>,
) -> LayoutBox {
    let text = text.into();
    let font_size = non_negative(font_size);
    let metrics = normalize_metrics(shaper.measure(&text, font_size, style));
    LayoutBox::Text(Text {
        metrics,
        text,
        font_size,
        style,
        source,
    })
}

fn row_box(children: Vec<LayoutBox>, gap: Width) -> LayoutBox {
    let gap = Width(non_negative(gap.0));
    let metrics = row_metrics(&children, gap.0);
    LayoutBox::Row(Row {
        metrics,
        children,
        gap,
    })
}

fn row_metrics(children: &[LayoutBox], gap: f32) -> Metrics {
    if children.is_empty() {
        return Metrics::ZERO;
    }
    let gap = non_negative(gap);
    let mut width = gap * (children.len().saturating_sub(1)) as f32;
    let mut ascent = 0.0_f32;
    let mut descent = 0.0_f32;
    for child in children {
        let metrics = child.metrics();
        width += metrics.width.0;
        ascent = ascent.max(metrics.baseline.0);
        descent = descent.max(metrics.height.0 - metrics.baseline.0);
    }
    normalize_metrics(Metrics::new(
        Width(width),
        Height(ascent + descent),
        Baseline(ascent),
    ))
}

fn fraction_box(numerator: LayoutBox, denominator: LayoutBox, style: &LayoutStyle) -> LayoutBox {
    let numerator_metrics = numerator.metrics();
    let denominator_metrics = denominator.metrics();
    let gap = Height(style.em(style.fraction_gap));
    let rule_thickness = Height(style.em(style.fraction_rule_thickness));
    let padding = Width(style.em(style.fraction_padding));

    let content_width = numerator_metrics.width.0.max(denominator_metrics.width.0);
    let width = content_width + 2.0 * padding.0;
    let baseline = numerator_metrics.height.0 + gap.0 + rule_thickness.0 / 2.0;
    let height = numerator_metrics.height.0
        + gap.0
        + rule_thickness.0
        + gap.0
        + denominator_metrics.height.0;

    LayoutBox::Fraction(Fraction {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(height),
            Baseline(baseline),
        )),
        numerator: std::boxed::Box::new(numerator),
        denominator: std::boxed::Box::new(denominator),
        gap,
        rule_thickness,
        padding,
    })
}

fn superscript_box(base: LayoutBox, script: LayoutBox, style: &LayoutStyle) -> LayoutBox {
    let base_metrics = base.metrics();
    let script_metrics = script.metrics();
    let shift = Height(style.em(style.script_shift));

    let ascent = base_metrics
        .baseline
        .0
        .max(shift.0 + script_metrics.baseline.0);
    let script_descent_below = (script_metrics.height.0 - script_metrics.baseline.0) - shift.0;
    let descent = (base_metrics.height.0 - base_metrics.baseline.0)
        .max(script_descent_below)
        .max(0.0);
    let width = base_metrics.width.0 + script_metrics.width.0;

    LayoutBox::Superscript(Superscript {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(ascent + descent),
            Baseline(ascent),
        )),
        base: std::boxed::Box::new(base),
        script: std::boxed::Box::new(script),
        shift,
    })
}

fn subscript_box(base: LayoutBox, script: LayoutBox, style: &LayoutStyle) -> LayoutBox {
    let base_metrics = base.metrics();
    let script_metrics = script.metrics();
    let shift = Height(style.em(style.subscript_shift));

    let ascent = base_metrics
        .baseline
        .0
        .max(script_metrics.baseline.0 - shift.0)
        .max(0.0);
    let descent = (base_metrics.height.0 - base_metrics.baseline.0)
        .max(shift.0 + (script_metrics.height.0 - script_metrics.baseline.0))
        .max(0.0);
    let width = base_metrics.width.0 + script_metrics.width.0;

    LayoutBox::Subscript(Subscript {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(ascent + descent),
            Baseline(ascent),
        )),
        base: std::boxed::Box::new(base),
        script: std::boxed::Box::new(script),
        shift,
    })
}

fn radical_box(radicand: LayoutBox, index: Option<LayoutBox>, style: &LayoutStyle) -> LayoutBox {
    let radicand_metrics = radicand.metrics();
    let index_metrics = index.as_ref().map(LayoutBox::metrics);

    let rule_thickness = Height(style.em(style.radical_rule_thickness));
    let clearance = Height(style.em(style.radical_clearance));
    let gap = Width(style.em(style.radical_gap));
    let nominal_sign_width = style.em(style.radical_sign_width);

    let sign_width = match index_metrics {
        Some(metrics) => nominal_sign_width.max(metrics.width.0 + style.em(0.05)),
        None => nominal_sign_width,
    };
    let radicand_top = rule_thickness.0 + clearance.0;
    let base_height = radicand_top + radicand_metrics.height.0;
    let base_baseline = radicand_top + radicand_metrics.baseline.0;
    // An index may be taller than the overbar clearance; shift the whole
    // radicand down just enough that the index never exceeds the top edge.
    let top_extra = match index_metrics {
        Some(metrics) => (metrics.height.0 - radicand_top).max(0.0),
        None => 0.0,
    };
    let width = sign_width + gap.0 + radicand_metrics.width.0;
    let height = base_height + top_extra;
    let baseline = base_baseline + top_extra;

    LayoutBox::Radical(Radical {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(height),
            Baseline(baseline),
        )),
        radicand: std::boxed::Box::new(radicand),
        index: index.map(std::boxed::Box::new),
        rule_thickness,
        clearance,
        sign_width: Width(sign_width),
        gap,
    })
}

fn matrix_box(rows: &[Vec<LayoutBox>], style: &LayoutStyle) -> LayoutBox {
    let column_gap = Width(style.em(style.matrix_column_gap));
    let row_gap = Height(style.em(style.matrix_row_gap));
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);

    if rows.is_empty() || columns == 0 {
        return LayoutBox::Matrix(Matrix {
            metrics: Metrics::ZERO,
            rows: rows.to_vec(),
            column_widths: Vec::new(),
            row_heights: Vec::new(),
            row_baselines: Vec::new(),
            column_gap,
            row_gap,
        });
    }

    let mut column_widths = vec![0.0_f32; columns];
    let mut row_heights = Vec::with_capacity(rows.len());
    let mut row_baselines = Vec::with_capacity(rows.len());

    for row in rows {
        let mut ascent = 0.0_f32;
        let mut descent = 0.0_f32;
        for (column, cell) in row.iter().enumerate() {
            let metrics = cell.metrics();
            column_widths[column] = column_widths[column].max(metrics.width.0);
            ascent = ascent.max(metrics.baseline.0);
            descent = descent.max(metrics.height.0 - metrics.baseline.0);
        }
        row_heights.push(Height(non_negative(ascent + descent)));
        row_baselines.push(Baseline(non_negative(ascent)));
    }

    let total_width =
        column_widths.iter().sum::<f32>() + column_gap.0 * columns.saturating_sub(1) as f32;
    let total_height = row_heights.iter().map(|height| height.0).sum::<f32>()
        + row_gap.0 * rows.len().saturating_sub(1) as f32;
    let baseline = total_height / 2.0;

    LayoutBox::Matrix(Matrix {
        metrics: normalize_metrics(Metrics::new(
            Width(total_width),
            Height(total_height),
            Baseline(baseline),
        )),
        rows: rows.to_vec(),
        column_widths: column_widths.into_iter().map(Width).collect(),
        row_heights,
        row_baselines,
        column_gap,
        row_gap,
    })
}

fn non_negative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn normalize_metrics(metrics: Metrics) -> Metrics {
    let width = non_negative(metrics.width.0);
    let height = non_negative(metrics.height.0);
    let baseline = if metrics.baseline.0.is_finite() {
        metrics.baseline.0.clamp(0.0, height)
    } else {
        0.0
    };
    Metrics::new(Width(width), Height(height), Baseline(baseline))
}
