//! Expression-to-box layout engine.
//!
//! [`layout`] walks a [`mathcrab_core::Expr`] and produces a [`LayoutBox`]
//! tree. All spacing values in [`LayoutStyle`] are ratios of the configured
//! `font_size` (in em units), so changing the font size scales the entire
//! layout uniformly. No glyph data, fonts or GUI toolkit are used.

use std::fmt;

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranchKind, Expr, IterationBounds, LimitDirection, LogicalOp,
    ProgramStep, Statement, SymbolicKeyword,
};

use crate::geometry::{Baseline, Height, Metrics, Width};
use crate::shaper::{DeterministicShaper, TextShaper};
use crate::tree::{
    Accent, AccentKind, BigOperatorBox, DerivativeBox, Fraction, IntegralBox, LayoutBox, LimitBox,
    Matrix, PLACEHOLDER_GLYPH, ProgramBox, ProgramLine, Radical, Row, Subscript, Superscript,
    SymbolicBox, Text, TextRole, TextStyle,
};

/// Thin space (`U+2009`) used between numeric values and unit symbols.
const THIN_SPACE: &str = "\u{2009}";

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

/// Options for Mathcad-grade 2D typesetting via [`layout_with_options`] and
/// [`layout_statement_with_options`].
#[derive(Clone, Copy)]
pub struct LayoutOptions<'a> {
    /// Optional predicate identifying unit identifiers (for example `"kg"`,
    /// `"m"`, `"s"`).
    ///
    /// Identifiers matching this predicate render upright (`TextRole::Unit`)
    /// rather than italic, and multiplying a numeric literal by a unit
    /// expression renders with a thin space (`\u{2009}`) instead of `·`.
    pub is_unit: Option<&'a dyn Fn(&str) -> bool>,
    /// Enable full 2D typesetting for matrices, column vectors, subscript
    /// indexing, typographic comparisons and logical operators, ranges, affine
    /// quantities, `abs(x)` bars, and `nthroot(n, x)` indexed radicals.
    ///
    /// Defaults to `true` for [`LayoutOptions::default()`].
    pub rich_2d: bool,
}

impl Default for LayoutOptions<'_> {
    fn default() -> Self {
        Self {
            is_unit: None,
            rich_2d: true,
        }
    }
}

impl fmt::Debug for LayoutOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LayoutOptions")
            .field("is_unit", &self.is_unit.is_some())
            .field("rich_2d", &self.rich_2d)
            .finish()
    }
}

impl<'a> LayoutOptions<'a> {
    /// Create options with rich 2D layout enabled and no unit predicate.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create legacy options matching [`layout()`] / [`layout_with_shaper()`]
    /// where newer AST variants fall back to [`crate::to_text`].
    pub fn legacy() -> Self {
        Self {
            is_unit: None,
            rich_2d: false,
        }
    }

    /// Create options with rich 2D layout enabled and the given unit predicate.
    pub fn with_unit_predicate(is_unit: &'a dyn Fn(&str) -> bool) -> Self {
        Self {
            is_unit: Some(is_unit),
            rich_2d: true,
        }
    }

    fn is_unit_ident(&self, name: &str) -> bool {
        self.is_unit.is_some_and(|pred| pred(name))
    }
}

/// Lay out an expression using the deterministic metric model.
///
/// Uses [`DeterministicShaper`] defaults (0.6 em per character, 0.8 em ascent,
/// 0.2 em descent) so results are independent of installed fonts. Pass a
/// custom [`TextShaper`] to [`layout_with_shaper`] for font-backed metrics, or
/// use [`layout_with_options`] for full 2D typesetting with unit awareness.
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
///   [`crate::to_text`]; use [`layout_with_options`] for full 2D layout of
///   these variants, or [`layout_matrix`] to lay out a grid directly.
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
    let options = LayoutOptions::legacy();
    layout_expr(expr, &style, shaper, &options, 0)
}

/// Lay out an expression using a caller-supplied [`TextShaper`] and
/// [`LayoutOptions`].
///
/// With default options (`rich_2d: true`), this lays out:
/// - `Expr::Matrix` as a bracketed [`Matrix`] box;
/// - `Expr::Vector` as a bracketed column vector via [`Matrix`];
/// - `Expr::Index` as a [`Subscript`] with comma-separated script-scaled indices;
/// - `Expr::Compare` with typographic `=`, `≠`, `<`, `≤`, `>`, `≥`;
/// - `Expr::Logical` and `Expr::Not` with typographic `∧`, `∨`, `¬`;
/// - `Expr::Range` as `start .. end` or `start, next .. end`;
/// - `Expr::AffineQuantity` as number + thin space + upright unit symbol;
/// - `abs(x)` as `|x|` and `nthroot(n, x)` as an indexed [`Radical`];
/// - `Expr::Bool` and `Expr::String` as upright keyword / string runs;
/// - unit identifiers (matching `options.is_unit`) upright, with thin-space
///   multiplication for `number * unit`.
pub fn layout_with_options(
    expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: LayoutOptions<'_>,
) -> LayoutBox {
    let style = style.normalized();
    layout_expr(expr, &style, shaper, &options, 0)
}

/// Lay out a full [`Statement`] using the deterministic shaper and default
/// [`LayoutOptions`].
pub fn layout_statement(stmt: &Statement, style: &LayoutStyle) -> LayoutBox {
    layout_statement_with_options(
        stmt,
        style,
        &DeterministicShaper::default(),
        LayoutOptions::default(),
    )
}

/// Lay out a full [`Statement`] (`Define`, `DefineFunction`, or `Evaluate`) as
/// a single baseline-aligned [`LayoutBox`].
///
/// Definitions render as a single [`Row`] containing the variable name (italic
/// when `style.italic_identifiers` is enabled) or function signature, the `:=`
/// operator, and the laid-out body expression aligned on the same baseline.
pub fn layout_statement_with_options(
    stmt: &Statement,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: LayoutOptions<'_>,
) -> LayoutBox {
    let style = style.normalized();
    let op_gap = Width(style.em(style.operator_gap));
    match stmt {
        Statement::Define { name, expr } | Statement::GlobalDefine { name, expr } => {
            let lhs = text_box(
                name.clone(),
                style.font_size,
                TextStyle::for_role(TextRole::Variable, style.italic_identifiers),
                shaper,
                None,
            );
            let assign_glyph = if matches!(stmt, Statement::GlobalDefine { .. }) {
                "≡"
            } else {
                ":="
            };
            let assign = text_box(
                assign_glyph,
                style.font_size,
                TextStyle::for_role(TextRole::Operator, style.italic_identifiers),
                shaper,
                None,
            );
            let rhs = layout_expr(expr, &style, shaper, &options, 0);
            row_box(vec![lhs, assign, rhs], op_gap)
        }
        Statement::DefineFunction { name, params, body } => {
            let mut head_children = Vec::with_capacity(params.len() * 2 + 3);
            head_children.push(text_box(
                name.clone(),
                style.font_size,
                TextStyle::for_role(TextRole::Function, style.italic_identifiers),
                shaper,
                None,
            ));
            head_children.push(text_box(
                "(",
                style.font_size,
                TextStyle::for_role(TextRole::Operator, style.italic_identifiers),
                shaper,
                None,
            ));
            for (index, param) in params.iter().enumerate() {
                if index > 0 {
                    head_children.push(text_box(
                        ", ",
                        style.font_size,
                        TextStyle::for_role(TextRole::Operator, style.italic_identifiers),
                        shaper,
                        None,
                    ));
                }
                head_children.push(text_box(
                    param.clone(),
                    style.font_size,
                    TextStyle::for_role(TextRole::Variable, style.italic_identifiers),
                    shaper,
                    None,
                ));
            }
            head_children.push(text_box(
                ")",
                style.font_size,
                TextStyle::for_role(TextRole::Operator, style.italic_identifiers),
                shaper,
                None,
            ));
            let lhs = row_box(head_children, Width::ZERO);
            let assign = text_box(
                ":=",
                style.font_size,
                TextStyle::for_role(TextRole::Operator, style.italic_identifiers),
                shaper,
                None,
            );
            let rhs = layout_expr(body, &style, shaper, &options, 0);
            row_box(vec![lhs, assign, rhs], op_gap)
        }
        Statement::SymbolicEval {
            expr,
            keywords,
            hide_lhs,
            hide_keywords,
        } => layout_symbolic_box(
            expr,
            keywords,
            None,
            *hide_lhs,
            *hide_keywords,
            &style,
            shaper,
            options,
            0,
        ),
        Statement::Evaluate(expr) => layout_expr(expr, &style, shaper, &options, 0),
    }
}

/// Build an interactive placeholder slot box (`0.7 em` width, `0.9 em` height,
/// `0.75 em` baseline).
///
/// The returned box is a [`LayoutBox::Text`] node carrying [`PLACEHOLDER_GLYPH`]
/// so existing backends that exhaustively match [`LayoutBox`] render it without
/// modification. When `slot_id` is `Some(id)`, [`Text::placeholder_slot_id`]
/// recovers `Some(id)`.
pub fn layout_placeholder(style: &LayoutStyle, slot_id: Option<usize>) -> LayoutBox {
    let style = style.normalized();
    let metrics = normalize_metrics(Metrics::new(
        Width(style.em(0.7)),
        Height(style.em(0.9)),
        Baseline(style.em(0.75)),
    ));
    LayoutBox::Text(Text {
        metrics,
        text: PLACEHOLDER_GLYPH.to_string(),
        font_size: style.font_size,
        style: TextStyle::for_role(TextRole::Placeholder, style.italic_identifiers),
        source: slot_id.map(|id| id..id),
    })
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
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    if depth > MAX_LAYOUT_DEPTH {
        return text_box("…", style.font_size, TextStyle::NORMAL, shaper, None);
    }

    match expr {
        Expr::Number(value) => text_box(
            crate::format_number(*value),
            style.font_size,
            TextStyle::for_role(TextRole::Number, style.italic_identifiers),
            shaper,
            None,
        ),
        Expr::Ident(name) => {
            let role = if options.is_unit_ident(name) {
                TextRole::Unit
            } else {
                TextRole::Variable
            };
            text_box(
                name.clone(),
                style.font_size,
                TextStyle::for_role(role, style.italic_identifiers),
                shaper,
                None,
            )
        }
        Expr::Neg(inner) => layout_neg(inner.as_ref(), style, shaper, options, depth + 1),
        Expr::Call { name, args } => layout_call(name, args, style, shaper, options, depth + 1),
        Expr::Binary { op, lhs, rhs } => layout_binary(
            *op,
            lhs.as_ref(),
            rhs.as_ref(),
            style,
            shaper,
            options,
            depth + 1,
        ),
        _ if !options.rich_2d => text_box(
            crate::to_text(expr),
            style.font_size,
            TextStyle::NORMAL,
            shaper,
            None,
        ),
        _ => layout_rich_expr(expr, style, shaper, options, depth + 1),
    }
}

#[inline(never)]
fn layout_neg(
    operand_expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let mut operand = layout_expr(operand_expr, style, shaper, options, depth);
    if needs_neg_parens(operand_expr) {
        operand = wrapped_parentheses(operand, style, shaper);
    }
    let minus = text_box("−", style.font_size, TextStyle::NORMAL, shaper, None);
    row_box(vec![minus, operand], Width::ZERO)
}

#[inline(never)]
fn layout_call(
    name: &str,
    args: &[Expr],
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    if name == "sqrt" && args.len() == 1 {
        let radicand = layout_expr(&args[0], style, shaper, options, depth);
        return radical_box(radicand, None, style);
    }
    if options.rich_2d && name == "abs" && args.len() == 1 {
        let inner = layout_expr(&args[0], style, shaper, options, depth);
        let open = text_box("|", style.font_size, TextStyle::NORMAL, shaper, None);
        let close = text_box("|", style.font_size, TextStyle::NORMAL, shaper, None);
        return row_box(vec![open, inner, close], Width::ZERO);
    }
    if options.rich_2d && name == "nthroot" && args.len() == 2 {
        let script_style = style.script_style();
        let index = layout_expr(&args[0], &script_style, shaper, options, depth);
        let radicand = layout_expr(&args[1], style, shaper, options, depth);
        return radical_box(radicand, Some(index), style);
    }
    if options.rich_2d
        && let Some(layout) = layout_operator_call(name, args, style, shaper, options, depth)
    {
        return layout;
    }

    let mut children = Vec::with_capacity(args.len() * 2 + 3);
    children.push(text_box(
        name.to_string(),
        style.font_size,
        TextStyle::for_role(TextRole::Function, style.italic_identifiers),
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
        children.push(layout_expr(arg, style, shaper, options, depth));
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

#[inline(never)]
fn layout_rich_expr(
    expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    match expr {
        Expr::Bool(flag) => text_box(
            if *flag { "true" } else { "false" },
            style.font_size,
            TextStyle::for_role(TextRole::Keyword, style.italic_identifiers),
            shaper,
            None,
        ),
        Expr::String(text) => text_box(
            format!("{text:?}"),
            style.font_size,
            TextStyle::for_role(TextRole::StringLiteral, style.italic_identifiers),
            shaper,
            None,
        ),
        Expr::AffineQuantity { value, unit } => {
            let num_box = text_box(
                crate::format_number(*value),
                style.font_size,
                TextStyle::for_role(TextRole::Number, style.italic_identifiers),
                shaper,
                None,
            );
            let space_box = text_box(THIN_SPACE, style.font_size, TextStyle::NORMAL, shaper, None);
            let unit_box = text_box(
                unit.clone(),
                style.font_size,
                TextStyle::for_role(TextRole::Unit, style.italic_identifiers),
                shaper,
                None,
            );
            row_box(vec![num_box, space_box, unit_box], Width::ZERO)
        }
        Expr::Not(inner) => {
            let operand_expr = inner.as_ref();
            let mut operand = layout_expr(operand_expr, style, shaper, options, depth);
            if rich_precedence(operand_expr) < 6 {
                operand = wrapped_parentheses(operand, style, shaper);
            }
            let not_op = text_box("¬", style.font_size, TextStyle::NORMAL, shaper, None);
            row_box(vec![not_op, operand], Width::ZERO)
        }
        Expr::Compare { op, lhs, rhs } => {
            let mut left = layout_expr(lhs, style, shaper, options, depth);
            if rich_precedence(lhs) <= 2 {
                left = wrapped_parentheses(left, style, shaper);
            }
            let mut right = layout_expr(rhs, style, shaper, options, depth);
            if rich_precedence(rhs) <= 2 {
                right = wrapped_parentheses(right, style, shaper);
            }
            let glyph = match op {
                CompareOp::Eq => "=",
                CompareOp::Ne => "≠",
                CompareOp::Lt => "<",
                CompareOp::Le => "≤",
                CompareOp::Gt => ">",
                CompareOp::Ge => "≥",
            };
            let op_style = if matches!(op, CompareOp::Eq) {
                TextStyle::BOLD
            } else {
                TextStyle::NORMAL
            };
            let operator = text_box(glyph, style.font_size, op_style, shaper, None);
            let gap = Width(style.em(style.operator_gap));
            row_box(vec![left, operator, right], gap)
        }
        Expr::Logical { op, lhs, rhs } => {
            let mut left = layout_expr(lhs, style, shaper, options, depth);
            if matches!(op, LogicalOp::And) && rich_precedence(lhs) < 1 {
                left = wrapped_parentheses(left, style, shaper);
            }
            let mut right = layout_expr(rhs, style, shaper, options, depth);
            if matches!(op, LogicalOp::And) && rich_precedence(rhs) < 1 {
                right = wrapped_parentheses(right, style, shaper);
            }
            let glyph = match op {
                LogicalOp::And => "∧",
                LogicalOp::Or => "∨",
            };
            let operator = text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None);
            let gap = Width(style.em(style.operator_gap));
            row_box(vec![left, operator, right], gap)
        }
        Expr::Range { start, next, end } => {
            let start_box = layout_expr(start, style, shaper, options, depth);
            let dots_box = text_box("..", style.font_size, TextStyle::NORMAL, shaper, None);
            let end_box = layout_expr(end, style, shaper, options, depth);
            let gap = Width(style.em(style.operator_gap));
            match next {
                Some(next_expr) => {
                    let comma = text_box(", ", style.font_size, TextStyle::NORMAL, shaper, None);
                    let next_box = layout_expr(next_expr, style, shaper, options, depth);
                    let lhs = row_box(vec![start_box, comma, next_box], Width::ZERO);
                    row_box(vec![lhs, dots_box, end_box], gap)
                }
                None => row_box(vec![start_box, dots_box, end_box], gap),
            }
        }
        Expr::Vector(items) => {
            let rows: Vec<Vec<LayoutBox>> = items
                .iter()
                .map(|item| vec![layout_expr(item, style, shaper, options, depth)])
                .collect();
            bracketed_matrix(&rows, style, shaper)
        }
        Expr::Matrix { rows, cols, data } => {
            let grid_rows = if *rows > 0 && *cols > 0 && rows.checked_mul(*cols) == Some(data.len())
            {
                (0..*rows)
                    .map(|row| {
                        let start = row * *cols;
                        data[start..start + *cols]
                            .iter()
                            .map(|cell| layout_expr(cell, style, shaper, options, depth))
                            .collect()
                    })
                    .collect()
            } else if data.is_empty() {
                Vec::new()
            } else {
                vec![
                    data.iter()
                        .map(|cell| layout_expr(cell, style, shaper, options, depth))
                        .collect(),
                ]
            };
            bracketed_matrix(&grid_rows, style, shaper)
        }
        Expr::Index { target, indices } => {
            let mut base = layout_expr(target, style, shaper, options, depth);
            if rich_precedence(target) < 8 {
                base = wrapped_parentheses(base, style, shaper);
            }
            let script_style = style.script_style();
            let script = if indices.is_empty() {
                text_box("", script_style.font_size, TextStyle::NORMAL, shaper, None)
            } else if indices.len() == 1 {
                layout_expr(&indices[0], &script_style, shaper, options, depth)
            } else {
                let mut children = Vec::with_capacity(indices.len() * 2 - 1);
                for (index, item) in indices.iter().enumerate() {
                    if index > 0 {
                        children.push(text_box(
                            ", ",
                            script_style.font_size,
                            TextStyle::NORMAL,
                            shaper,
                            None,
                        ));
                    }
                    children.push(layout_expr(item, &script_style, shaper, options, depth));
                }
                row_box(children, Width::ZERO)
            };
            subscript_box(base, script, style)
        }
        Expr::Derivative { var, order, body } => layout_derivative(
            false,
            var,
            order.as_deref(),
            body,
            style,
            shaper,
            options,
            depth,
        ),
        Expr::PartialDerivative { var, order, body } => layout_derivative(
            true,
            var,
            order.as_deref(),
            body,
            style,
            shaper,
            options,
            depth,
        ),
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            ..
        } => layout_integral(var, lower, upper, body, style, shaper, options, depth),
        Expr::Summation { var, bounds, body } => {
            layout_iteration(false, var, bounds, body, style, shaper, options, depth)
        }
        Expr::Product { var, bounds, body } => {
            layout_iteration(true, var, bounds, body, style, shaper, options, depth)
        }
        Expr::Gradient { vars, body } => layout_gradient(vars, body, style, shaper, options, depth),
        Expr::Limit {
            var,
            target,
            direction,
            body,
        } => layout_limit_expr(var, target, *direction, body, style, shaper, options, depth),
        Expr::Program(steps) => layout_program(steps, style, shaper, options, depth),
        Expr::Number(_)
        | Expr::Ident(_)
        | Expr::Neg(_)
        | Expr::Call { .. }
        | Expr::Binary { .. } => unreachable!("handled by layout_expr"),
    }
}

/// Lay out a symbolic evaluation `expr → keyword ...` with an optional result.
///
/// Keyword commands are stacked vertically above the right arrow; `hide_lhs`
/// omits the left-hand expression and `hide_keywords` omits the stack. When
/// `result` is supplied it is typeset to the right of the arrow on the shared
/// baseline.
#[allow(clippy::too_many_arguments)]
pub fn layout_symbolic_eval(
    expr: &Expr,
    keywords: &[SymbolicKeyword],
    result: Option<&Expr>,
    hide_lhs: bool,
    hide_keywords: bool,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: LayoutOptions<'_>,
) -> LayoutBox {
    let style = style.normalized();
    layout_symbolic_box(
        expr,
        keywords,
        result,
        hide_lhs,
        hide_keywords,
        &style,
        shaper,
        options,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn layout_symbolic_box(
    expr: &Expr,
    keywords: &[SymbolicKeyword],
    result: Option<&Expr>,
    hide_lhs: bool,
    hide_keywords: bool,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let arrow = text_box(
        "→",
        style.font_size,
        TextStyle::for_role(TextRole::Operator, style.italic_identifiers),
        shaper,
        None,
    );
    let script_style = style.script_style();
    let mut keyword_boxes = Vec::new();
    if !hide_keywords {
        for keyword in keywords {
            if keyword.arguments.is_empty() {
                keyword_boxes.push(text_box(
                    keyword.name.clone(),
                    script_style.font_size,
                    TextStyle::for_role(TextRole::Keyword, style.italic_identifiers),
                    shaper,
                    None,
                ));
            } else {
                let mut children = Vec::with_capacity(keyword.arguments.len() * 2 + 3);
                children.push(text_box(
                    keyword.name.clone(),
                    script_style.font_size,
                    TextStyle::for_role(TextRole::Keyword, style.italic_identifiers),
                    shaper,
                    None,
                ));
                children.push(text_box(
                    "(",
                    script_style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                ));
                for (index, arg) in keyword.arguments.iter().enumerate() {
                    if index > 0 {
                        children.push(text_box(
                            ", ",
                            script_style.font_size,
                            TextStyle::NORMAL,
                            shaper,
                            None,
                        ));
                    }
                    children.push(layout_expr(arg, &script_style, shaper, &options, depth + 1));
                }
                children.push(text_box(
                    ")",
                    script_style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                ));
                keyword_boxes.push(row_box(children, Width::ZERO));
            }
        }
    }
    let lhs_box = if hide_lhs {
        None
    } else {
        Some(std::boxed::Box::new(layout_expr(
            expr,
            style,
            shaper,
            &options,
            depth + 1,
        )))
    };
    let result_box = result.map(|result| {
        std::boxed::Box::new(layout_expr(result, style, shaper, &options, depth + 1))
    });

    let keyword_gap = Height(style.em(0.08));
    let gap = Width(style.em(style.operator_gap));
    let arrow_metrics = arrow.metrics();
    let mut stack_width = 0.0_f32;
    let mut stack_height = 0.0_f32;
    for (index, keyword) in keyword_boxes.iter().enumerate() {
        let metrics = keyword.metrics();
        stack_width = stack_width.max(metrics.width.0);
        if index > 0 {
            stack_height += keyword_gap.0;
        }
        stack_height += metrics.height.0;
    }
    let has_keywords = !keyword_boxes.is_empty();
    let column_width = stack_width.max(arrow_metrics.width.0);
    let column_height = if has_keywords {
        stack_height + keyword_gap.0 + arrow_metrics.height.0
    } else {
        arrow_metrics.height.0
    };
    let column_baseline = if has_keywords {
        stack_height + keyword_gap.0 + arrow_metrics.baseline.0
    } else {
        arrow_metrics.baseline.0
    };

    let mut width = column_width;
    let mut ascent = column_baseline;
    let mut descent = column_height - column_baseline;
    if let Some(lhs) = &lhs_box {
        let metrics = lhs.metrics();
        width += metrics.width.0 + gap.0;
        ascent = ascent.max(metrics.baseline.0);
        descent = descent.max(metrics.height.0 - metrics.baseline.0);
    }
    if let Some(result) = &result_box {
        let metrics = result.metrics();
        width += gap.0 + metrics.width.0;
        ascent = ascent.max(metrics.baseline.0);
        descent = descent.max(metrics.height.0 - metrics.baseline.0);
    }
    let height = ascent + descent;
    LayoutBox::Symbolic(SymbolicBox {
        metrics: normalize_metrics(Metrics::new(Width(width), Height(height), Baseline(ascent))),
        lhs: lhs_box,
        keywords: keyword_boxes,
        arrow: std::boxed::Box::new(arrow),
        result: result_box,
        keyword_gap,
        gap,
        hide_lhs,
        hide_keywords,
    })
}

fn ident_box(name: &str, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    text_box(
        name.to_string(),
        style.font_size,
        TextStyle::for_role(TextRole::Variable, style.italic_identifiers),
        shaper,
        None,
    )
}

fn keyword_box(keyword: &str, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    text_box(keyword, style.font_size, TextStyle::BOLD, shaper, None)
}

fn delimiter_box(
    glyph: &str,
    height: Height,
    baseline: Baseline,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let base = text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None);
    let base_metrics = base.metrics();
    let final_height = base_metrics.height.0.max(height.0);
    let final_baseline = if final_height > 0.0 {
        if height.0 > base_metrics.height.0 {
            baseline.0.clamp(0.0, final_height)
        } else {
            base_metrics.baseline.0.clamp(0.0, final_height)
        }
    } else {
        0.0
    };
    LayoutBox::Text(Text {
        metrics: normalize_metrics(Metrics::new(
            base_metrics.width,
            Height(final_height),
            Baseline(final_baseline),
        )),
        text: glyph.to_string(),
        font_size: style.font_size,
        style: TextStyle::NORMAL,
        source: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn layout_operator_call(
    name: &str,
    args: &[Expr],
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> Option<LayoutBox> {
    match (name, args) {
        ("factorial", [arg]) | ("op_factorial", [arg]) | ("!", [arg]) => {
            let mut operand = layout_expr(arg, style, shaper, options, depth);
            if rich_precedence(arg) < 8 {
                operand = wrapped_parentheses(operand, style, shaper);
            }
            let bang = text_box("!", style.font_size, TextStyle::NORMAL, shaper, None);
            Some(row_box(vec![operand, bang], Width(style.em(0.03))))
        }
        ("percent", [arg]) | ("op_percent", [arg]) | ("%", [arg]) => {
            let mut operand = layout_expr(arg, style, shaper, options, depth);
            if rich_precedence(arg) < 8 {
                operand = wrapped_parentheses(operand, style, shaper);
            }
            let pct = text_box("%", style.font_size, TextStyle::NORMAL, shaper, None);
            Some(row_box(vec![operand, pct], Width(style.em(0.03))))
        }
        ("conjugate", [arg]) | ("op_conjugate", [arg]) => Some(layout_accent(
            arg,
            AccentKind::Conjugate,
            style,
            shaper,
            options,
            depth,
        )),
        ("vectorize", [arg]) | ("op_vectorize", [arg]) | ("→", [arg]) => Some(layout_accent(
            arg,
            AccentKind::Vectorize,
            style,
            shaper,
            options,
            depth,
        )),
        ("transpose", [arg]) | ("matrix_transpose", [arg]) | ("op_transpose", [arg]) => {
            let mut base = layout_expr(arg, style, shaper, options, depth);
            if rich_precedence(arg) < 8 {
                base = wrapped_parentheses(base, style, shaper);
            }
            let script_style = style.script_style();
            let script = text_box("T", script_style.font_size, TextStyle::NORMAL, shaper, None);
            Some(superscript_box(base, script, style))
        }
        ("inverse", [arg]) | ("matrix_inverse", [arg]) | ("inv", [arg]) => {
            let mut base = layout_expr(arg, style, shaper, options, depth);
            if rich_precedence(arg) < 8 {
                base = wrapped_parentheses(base, style, shaper);
            }
            let script_style = style.script_style();
            let script = text_box(
                "−1",
                script_style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
            );
            Some(superscript_box(base, script, style))
        }
        ("abs", [arg]) | ("det", [arg]) | ("determinant", [arg]) => {
            Some(layout_bars(arg, style, shaper, options, depth))
        }
        ("matrow", [matrix, index]) | ("matrix_row", [matrix, index]) => Some(
            layout_matrix_selector(matrix, index, true, style, shaper, options, depth),
        ),
        ("matcol", [matrix, index])
        | ("matrix_column", [matrix, index])
        | ("matrixcol", [matrix, index]) => Some(layout_matrix_selector(
            matrix, index, false, style, shaper, options, depth,
        )),
        ("vector_sum", [arg]) | ("vectorsum", [arg]) => {
            let body = layout_expr(arg, style, shaper, options, depth + 1);
            Some(big_operator_box("∑", None, None, body, style, shaper))
        }
        ("polar", [lhs, rhs]) | ("∠", [lhs, rhs]) => Some(layout_infix_call(
            lhs, "∠", rhs, style, shaper, options, depth,
        )),
        ("cross", [lhs, rhs]) | ("cross_product", [lhs, rhs]) | ("×", [lhs, rhs]) => Some(
            layout_infix_call(lhs, "×", rhs, style, shaper, options, depth),
        ),
        ("xor", [lhs, rhs]) | ("⊕", [lhs, rhs]) => Some(layout_infix_call(
            lhs, "⊕", rhs, style, shaper, options, depth,
        )),
        ("element_of", [lhs, rhs]) | ("elementof", [lhs, rhs]) | ("∈", [lhs, rhs]) => Some(
            layout_infix_call(lhs, "∈", rhs, style, shaper, options, depth),
        ),
        _ => None,
    }
}

fn layout_infix_call(
    lhs: &Expr,
    glyph: &str,
    rhs: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let mut left = layout_expr(lhs, style, shaper, options, depth);
    if rich_precedence(lhs) < 5 {
        left = wrapped_parentheses(left, style, shaper);
    }
    let mut right = layout_expr(rhs, style, shaper, options, depth);
    if rich_precedence(rhs) < 5 {
        right = wrapped_parentheses(right, style, shaper);
    }
    let operator = text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None);
    row_box(
        vec![left, operator, right],
        Width(style.em(style.operator_gap)),
    )
}

fn layout_accent(
    expr: &Expr,
    kind: AccentKind,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let child = layout_expr(expr, style, shaper, options, depth);
    let metrics = child.metrics();
    let clearance = Height(style.em(0.08));
    let rule_thickness = Height(style.em(0.06));
    let accent_height = clearance.0 + rule_thickness.0;
    let height = accent_height + metrics.height.0;
    let baseline = accent_height + metrics.baseline.0;
    LayoutBox::Accent(Accent {
        metrics: normalize_metrics(Metrics::new(
            metrics.width,
            Height(height),
            Baseline(baseline),
        )),
        child: std::boxed::Box::new(child),
        kind,
        clearance,
        rule_thickness,
    })
}

fn layout_bars(
    expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let inner = layout_expr(expr, style, shaper, options, depth);
    let metrics = inner.metrics();
    let open = delimiter_box("|", metrics.height, metrics.baseline, style, shaper);
    let close = delimiter_box("|", metrics.height, metrics.baseline, style, shaper);
    row_box(vec![open, inner, close], Width::ZERO)
}

fn layout_matrix_selector(
    matrix: &Expr,
    index: &Expr,
    _is_row: bool,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let mut base = layout_expr(matrix, style, shaper, options, depth);
    if rich_precedence(matrix) < 8 {
        base = wrapped_parentheses(base, style, shaper);
    }
    let script_style = style.script_style();
    let index_box = layout_expr(index, &script_style, shaper, options, depth + 1);
    let open = delimiter_box(
        "⟨",
        index_box.metrics().height,
        index_box.metrics().baseline,
        &script_style,
        shaper,
    );
    let close = delimiter_box(
        "⟩",
        index_box.metrics().height,
        index_box.metrics().baseline,
        &script_style,
        shaper,
    );
    let script = row_box(vec![open, index_box, close], Width::ZERO);
    superscript_box(base, script, style)
}

#[allow(clippy::too_many_arguments)]
fn layout_derivative(
    partial: bool,
    var: &str,
    order: Option<&Expr>,
    body_expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let script_style = style.script_style();
    let glyph = if partial { "∂" } else { "d" };
    let order_box =
        order.map(|order| layout_expr(order, &script_style, shaper, options, depth + 1));
    let numerator = match &order_box {
        Some(order_box) => {
            let base = text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None);
            superscript_box(base, order_box.clone(), style)
        }
        None => text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None),
    };
    let var_box = ident_box(var, style, shaper);
    let denom_base = row_box(
        vec![
            text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None),
            var_box,
        ],
        Width::ZERO,
    );
    let denominator = match &order_box {
        Some(order_box) => superscript_box(denom_base, order_box.clone(), style),
        None => denom_base,
    };
    let body = layout_expr(body_expr, style, shaper, options, depth + 1);
    let num_metrics = numerator.metrics();
    let den_metrics = denominator.metrics();
    let body_metrics = body.metrics();
    let gap = Height(style.em(style.fraction_gap));
    let rule_thickness = Height(style.em(style.fraction_rule_thickness));
    let padding = Width(style.em(style.fraction_padding));
    let body_gap = Width(style.em(style.operator_gap));
    let content_width = num_metrics.width.0.max(den_metrics.width.0);
    let operator_width = content_width + 2.0 * padding.0;
    let operator_height =
        num_metrics.height.0 + gap.0 + rule_thickness.0 + gap.0 + den_metrics.height.0;
    let width = operator_width + body_gap.0 + body_metrics.width.0;
    let height = operator_height.max(body_metrics.height.0);
    let body_top = (height - body_metrics.height.0) / 2.0;
    let baseline = body_top + body_metrics.baseline.0;
    LayoutBox::Derivative(DerivativeBox {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(height),
            Baseline(baseline),
        )),
        numerator: std::boxed::Box::new(numerator),
        denominator: std::boxed::Box::new(denominator),
        body: std::boxed::Box::new(body),
        gap,
        rule_thickness,
        padding,
        body_gap,
    })
}

#[allow(clippy::too_many_arguments)]
fn layout_integral(
    var: &str,
    lower: &Expr,
    upper: &Expr,
    body_expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let script_style = style.script_style();
    let symbol = text_box("∫", style.font_size * 2.4, TextStyle::NORMAL, shaper, None);
    let upper_box = layout_expr(upper, &script_style, shaper, options, depth + 1);
    let lower_box = layout_expr(lower, &script_style, shaper, options, depth + 1);
    let integrand = layout_expr(body_expr, style, shaper, options, depth + 1);
    let differential = row_box(
        vec![
            text_box("d", style.font_size, TextStyle::NORMAL, shaper, None),
            ident_box(var, style, shaper),
        ],
        Width::ZERO,
    );
    let limit_gap = Height(style.em(0.07));
    let gap = Width(style.em(0.18));
    let differential_gap = Width(style.em(0.12));
    let symbol_metrics = symbol.metrics();
    let upper_metrics = upper_box.metrics();
    let lower_metrics = lower_box.metrics();
    let stack_width = symbol_metrics
        .width
        .0
        .max(upper_metrics.width.0)
        .max(lower_metrics.width.0);
    let stack_height = upper_metrics.height.0
        + limit_gap.0
        + symbol_metrics.height.0
        + limit_gap.0
        + lower_metrics.height.0;
    let body_row = row_box(vec![integrand, differential], differential_gap);
    let body_metrics = body_row.metrics();
    let height = stack_height.max(body_metrics.height.0);
    let width = stack_width + gap.0 + body_metrics.width.0;
    let body_top = (height - body_metrics.height.0) / 2.0;
    let baseline = body_top + body_metrics.baseline.0;
    LayoutBox::Integral(IntegralBox {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(height),
            Baseline(baseline),
        )),
        symbol: std::boxed::Box::new(symbol),
        upper: Some(std::boxed::Box::new(upper_box)),
        lower: Some(std::boxed::Box::new(lower_box)),
        integrand: std::boxed::Box::new(row_box_child(&body_row, 0)),
        differential: std::boxed::Box::new(row_box_child(&body_row, 1)),
        limit_gap,
        gap,
        differential_gap,
    })
}

fn row_box_child(row: &LayoutBox, index: usize) -> LayoutBox {
    if let LayoutBox::Row(row) = row
        && let Some(child) = row.children.get(index)
    {
        return child.clone();
    }
    LayoutBox::Text(Text {
        metrics: Metrics::ZERO,
        text: String::new(),
        font_size: 0.0,
        style: TextStyle::NORMAL,
        source: None,
    })
}

fn big_operator_box(
    glyph: &str,
    upper: Option<LayoutBox>,
    lower: Option<LayoutBox>,
    body: LayoutBox,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let symbol = text_box(
        glyph,
        style.font_size * 1.9,
        TextStyle::NORMAL,
        shaper,
        None,
    );
    let limit_gap = Height(style.em(0.06));
    let gap = Width(style.em(0.16));
    let symbol_metrics = symbol.metrics();
    let upper_metrics = upper.as_ref().map(LayoutBox::metrics);
    let lower_metrics = lower.as_ref().map(LayoutBox::metrics);
    let stack_width = symbol_metrics
        .width
        .0
        .max(upper_metrics.map_or(0.0, |m| m.width.0))
        .max(lower_metrics.map_or(0.0, |m| m.width.0));
    let mut stack_height = symbol_metrics.height.0;
    if let Some(metrics) = upper_metrics {
        stack_height += limit_gap.0 + metrics.height.0;
    }
    if let Some(metrics) = lower_metrics {
        stack_height += limit_gap.0 + metrics.height.0;
    }
    let body_metrics = body.metrics();
    let height = stack_height.max(body_metrics.height.0);
    let width = stack_width + gap.0 + body_metrics.width.0;
    let body_top = (height - body_metrics.height.0) / 2.0;
    let baseline = body_top + body_metrics.baseline.0;
    LayoutBox::BigOperator(BigOperatorBox {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(height),
            Baseline(baseline),
        )),
        symbol: std::boxed::Box::new(symbol),
        upper: upper.map(std::boxed::Box::new),
        lower: lower.map(std::boxed::Box::new),
        body: std::boxed::Box::new(body),
        limit_gap,
        gap,
    })
}

#[allow(clippy::too_many_arguments)]
fn layout_iteration(
    is_product: bool,
    var: &str,
    bounds: &IterationBounds,
    body_expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let script_style = style.script_style();
    let small_gap = Width(style.em(0.1));
    let var_box = ident_box(var, &script_style, shaper);
    let (lower_box, upper_box) = match bounds {
        IterationBounds::Bounds { lower, upper } => {
            let lower_val = layout_expr(lower, &script_style, shaper, options, depth + 1);
            let equals = text_box("=", script_style.font_size, TextStyle::NORMAL, shaper, None);
            let lower_row = row_box(vec![var_box, equals, lower_val], small_gap);
            let upper_val = layout_expr(upper, &script_style, shaper, options, depth + 1);
            (Some(lower_row), Some(upper_val))
        }
        IterationBounds::Range(range) => {
            let range_box = layout_expr(range, &script_style, shaper, options, depth + 1);
            let belongs = text_box("∈", script_style.font_size, TextStyle::NORMAL, shaper, None);
            let lower_row = row_box(vec![var_box, belongs, range_box], small_gap);
            (Some(lower_row), None)
        }
    };
    let body = layout_expr(body_expr, style, shaper, options, depth + 1);
    big_operator_box(
        if is_product { "∏" } else { "∑" },
        upper_box,
        lower_box,
        body,
        style,
        shaper,
    )
}

#[allow(clippy::too_many_arguments)]
fn layout_gradient(
    vars: &[String],
    body_expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let nabla = text_box("∇", style.font_size * 1.5, TextStyle::NORMAL, shaper, None);
    let script_style = style.script_style();
    let mut var_children = Vec::with_capacity(vars.len().saturating_mul(2).saturating_sub(1));
    for (index, var) in vars.iter().enumerate() {
        if index > 0 {
            var_children.push(text_box(
                ", ",
                script_style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
            ));
        }
        var_children.push(ident_box(var, &script_style, shaper));
    }
    let vars_box = row_box(var_children, Width::ZERO);
    let operator = subscript_box(nabla, vars_box, style);
    let body = layout_expr(body_expr, style, shaper, options, depth + 1);
    row_box(vec![operator, body], Width(style.em(style.operator_gap)))
}

#[allow(clippy::too_many_arguments)]
fn layout_limit_expr(
    var: &str,
    target: &Expr,
    direction: LimitDirection,
    body_expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let label = text_box(
        "lim",
        style.font_size,
        TextStyle::for_role(TextRole::Function, style.italic_identifiers),
        shaper,
        None,
    );
    let script_style = style.script_style();
    let small_gap = Width(style.em(0.12));
    let var_box = ident_box(var, &script_style, shaper);
    let arrow = text_box("→", script_style.font_size, TextStyle::NORMAL, shaper, None);
    let target_box = layout_expr(target, &script_style, shaper, options, depth + 1);
    let mut cond_children = vec![var_box, arrow, target_box];
    match direction {
        LimitDirection::TwoSided => {}
        LimitDirection::Left => cond_children.push(text_box(
            "⁻",
            script_style.font_size,
            TextStyle::NORMAL,
            shaper,
            None,
        )),
        LimitDirection::Right => cond_children.push(text_box(
            "⁺",
            script_style.font_size,
            TextStyle::NORMAL,
            shaper,
            None,
        )),
    }
    let condition = row_box(cond_children, small_gap);
    let body = layout_expr(body_expr, style, shaper, options, depth + 1);
    let under_gap = Height(style.em(0.06));
    let gap = Width(style.em(0.16));
    let label_metrics = label.metrics();
    let cond_metrics = condition.metrics();
    let body_metrics = body.metrics();
    let stack_width = label_metrics.width.0.max(cond_metrics.width.0);
    let stack_height = label_metrics.height.0 + under_gap.0 + cond_metrics.height.0;
    let height = stack_height.max(body_metrics.height.0);
    let width = stack_width + gap.0 + body_metrics.width.0;
    let body_top = (height - body_metrics.height.0) / 2.0;
    let baseline = body_top + body_metrics.baseline.0;
    LayoutBox::Limit(LimitBox {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(height),
            Baseline(baseline),
        )),
        label: std::boxed::Box::new(label),
        condition: std::boxed::Box::new(condition),
        body: std::boxed::Box::new(body),
        under_gap,
        gap,
    })
}

fn layout_program(
    steps: &[ProgramStep],
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let mut lines = Vec::new();
    layout_program_steps(steps, 0, &mut lines, style, shaper, options, depth);
    let line_gap = Height(style.em(0.18));
    let indent_width = Width(style.em(1.1));
    let bar_width = Width(style.em(0.11));
    let bar_gap = Width(style.em(0.32));
    let padding = Height(style.em(0.1));
    let mut content_width = 0.0_f32;
    let mut content_height = 0.0_f32;
    for (index, line) in lines.iter().enumerate() {
        let metrics = line.content.metrics();
        let width = line.indent as f32 * indent_width.0 + metrics.width.0;
        content_width = content_width.max(width);
        if index > 0 {
            content_height += line_gap.0;
        }
        content_height += metrics.height.0;
    }
    let width = bar_width.0 + bar_gap.0 + content_width;
    let height = 2.0 * padding.0 + content_height;
    let baseline = lines.first().map_or(padding.0, |line| {
        padding.0 + line.content.metrics().baseline.0
    });
    LayoutBox::Program(ProgramBox {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(height),
            Baseline(baseline),
        )),
        lines,
        line_gap,
        indent_width,
        bar_width,
        bar_gap,
        padding,
    })
}

#[allow(clippy::too_many_arguments)]
fn layout_program_steps(
    steps: &[ProgramStep],
    indent: usize,
    lines: &mut Vec<ProgramLine>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) {
    let gap = Width(style.em(style.operator_gap));
    let line_of = |content: LayoutBox| ProgramLine {
        indent,
        content: std::boxed::Box::new(content),
    };
    for step in steps {
        match step {
            ProgramStep::LocalAssign { target, expr } => {
                let target_box = layout_expr(target, style, shaper, options, depth + 1);
                let arrow = text_box("←", style.font_size, TextStyle::NORMAL, shaper, None);
                let rhs = layout_expr(expr, style, shaper, options, depth + 1);
                let content = row_box(vec![target_box, arrow, rhs], gap);
                lines.push(line_of(content));
            }
            ProgramStep::If {
                condition,
                then_body,
                branches,
                else_body,
            } => {
                let cond = layout_expr(condition, style, shaper, options, depth + 1);
                let head = row_box(vec![keyword_box("if", style, shaper), cond], gap);
                lines.push(line_of(head));
                layout_program_steps(then_body, indent + 1, lines, style, shaper, options, depth);
                for branch in branches {
                    let keyword = match branch.kind {
                        ConditionalBranchKind::ElseIf => "else if",
                        ConditionalBranchKind::AlsoIf => "also if",
                    };
                    let cond = layout_expr(&branch.condition, style, shaper, options, depth + 1);
                    let head = row_box(vec![keyword_box(keyword, style, shaper), cond], gap);
                    lines.push(line_of(head));
                    layout_program_steps(
                        &branch.body,
                        indent + 1,
                        lines,
                        style,
                        shaper,
                        options,
                        depth,
                    );
                }
                if let Some(else_body) = else_body {
                    lines.push(line_of(keyword_box("else", style, shaper)));
                    layout_program_steps(
                        else_body,
                        indent + 1,
                        lines,
                        style,
                        shaper,
                        options,
                        depth,
                    );
                }
            }
            ProgramStep::For {
                var,
                iterable,
                body,
            } => {
                let var_box = ident_box(var, style, shaper);
                let in_box = text_box("in", style.font_size, TextStyle::NORMAL, shaper, None);
                let iterable_box = layout_expr(iterable, style, shaper, options, depth + 1);
                let head = row_box(
                    vec![
                        keyword_box("for", style, shaper),
                        var_box,
                        in_box,
                        iterable_box,
                    ],
                    gap,
                );
                lines.push(line_of(head));
                layout_program_steps(body, indent + 1, lines, style, shaper, options, depth);
            }
            ProgramStep::While { condition, body } => {
                let cond = layout_expr(condition, style, shaper, options, depth + 1);
                let head = row_box(vec![keyword_box("while", style, shaper), cond], gap);
                lines.push(line_of(head));
                layout_program_steps(body, indent + 1, lines, style, shaper, options, depth);
            }
            ProgramStep::Try { body, on_error } => {
                lines.push(line_of(keyword_box("try", style, shaper)));
                layout_program_steps(body, indent + 1, lines, style, shaper, options, depth);
                lines.push(line_of(keyword_box("on error", style, shaper)));
                layout_program_steps(on_error, indent + 1, lines, style, shaper, options, depth);
            }
            ProgramStep::Break => {
                lines.push(line_of(keyword_box("break", style, shaper)));
            }
            ProgramStep::Continue => {
                lines.push(line_of(keyword_box("continue", style, shaper)));
            }
            ProgramStep::Return(expr) => {
                let rhs = layout_expr(expr, style, shaper, options, depth + 1);
                let head = row_box(vec![keyword_box("return", style, shaper), rhs], gap);
                lines.push(line_of(head));
            }
            ProgramStep::Expr(expr) => {
                let content = layout_expr(expr, style, shaper, options, depth + 1);
                lines.push(line_of(content));
            }
        }
    }
}

fn bracketed_matrix(
    rows: &[Vec<LayoutBox>],
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let grid = matrix_box(rows, style);
    let grid_metrics = grid.metrics();
    let gap = Width(style.em(0.08));
    let open = delimiter_box(
        "[",
        grid_metrics.height,
        grid_metrics.baseline,
        style,
        shaper,
    );
    let close = delimiter_box(
        "]",
        grid_metrics.height,
        grid_metrics.baseline,
        style,
        shaper,
    );
    row_box(vec![open, grid, close], gap)
}

fn is_numeric_lhs(expr: &Expr) -> bool {
    match expr {
        Expr::Number(_) => true,
        Expr::Neg(inner) => matches!(inner.as_ref(), Expr::Number(_)),
        _ => false,
    }
}

fn is_unit_expr(expr: &Expr, options: &LayoutOptions<'_>) -> bool {
    match expr {
        Expr::Ident(name) => options.is_unit_ident(name),
        Expr::Binary {
            op: BinOp::Pow,
            lhs,
            ..
        } => is_unit_expr(lhs, options),
        Expr::Binary {
            op: BinOp::Mul | BinOp::Div,
            lhs,
            rhs,
        } => is_unit_expr(lhs, options) && is_unit_expr(rhs, options),
        _ => false,
    }
}

#[inline(never)]
fn layout_binary(
    op: BinOp,
    lhs: &Expr,
    rhs: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    match op {
        BinOp::Div => {
            let numerator = layout_expr(lhs, style, shaper, options, depth);
            let denominator = layout_expr(rhs, style, shaper, options, depth);
            fraction_box(numerator, denominator, style)
        }
        BinOp::Pow => {
            let mut base = layout_expr(lhs, style, shaper, options, depth);
            if needs_parens(lhs, op, Side::Left, options.rich_2d) {
                base = wrapped_parentheses(base, style, shaper);
            }
            let script_style = style.script_style();
            let script = layout_expr(rhs, &script_style, shaper, options, depth);
            superscript_box(base, script, style)
        }
        BinOp::Add | BinOp::Sub | BinOp::Mul => {
            let mut left = layout_expr(lhs, style, shaper, options, depth);
            if needs_parens(lhs, op, Side::Left, options.rich_2d) {
                left = wrapped_parentheses(left, style, shaper);
            }
            let mut right = layout_expr(rhs, style, shaper, options, depth);
            if needs_parens(rhs, op, Side::Right, options.rich_2d) {
                right = wrapped_parentheses(right, style, shaper);
            }
            if op == BinOp::Mul
                && options.is_unit.is_some()
                && is_numeric_lhs(lhs)
                && is_unit_expr(rhs, options)
            {
                let thin_space =
                    text_box(THIN_SPACE, style.font_size, TextStyle::NORMAL, shaper, None);
                return row_box(vec![left, thin_space, right], Width::ZERO);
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

fn legacy_precedence(expr: &Expr) -> u8 {
    match expr {
        Expr::Number(_)
        | Expr::Ident(_)
        | Expr::Call { .. }
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Vector(_)
        | Expr::Matrix { .. }
        | Expr::Index { .. }
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => 5,
        Expr::Binary { op: BinOp::Pow, .. } => 4,
        // `!x^2` parses as `!(x^2)`; `Not` binds below `Pow` for this edge.
        Expr::Neg(_) | Expr::Not(_) => 3,
        Expr::Binary {
            op: BinOp::Mul | BinOp::Div,
            ..
        } => 2,
        Expr::Binary {
            op: BinOp::Add | BinOp::Sub,
            ..
        }
        | Expr::Compare { .. }
        | Expr::Logical { .. } => 1,
        // Ranges bind looser than additive operators in the parser grammar,
        // so a range operand of `+`/`-`/`*` must be parenthesized to preserve
        // the AST meaning when typeset.
        Expr::Range { .. } => 0,
    }
}

fn rich_precedence(expr: &Expr) -> u8 {
    match expr {
        Expr::Number(_)
        | Expr::Ident(_)
        | Expr::Call { .. }
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Vector(_)
        | Expr::Matrix { .. }
        | Expr::Index { .. }
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => 8,
        Expr::Binary { op: BinOp::Pow, .. } => 7,
        Expr::Neg(_) | Expr::Not(_) => 6,
        Expr::Binary {
            op: BinOp::Mul | BinOp::Div,
            ..
        } => 5,
        Expr::Binary {
            op: BinOp::Add | BinOp::Sub,
            ..
        } => 4,
        Expr::Range { .. } => 3,
        Expr::Compare { .. } => 2,
        Expr::Logical {
            op: LogicalOp::And, ..
        } => 1,
        Expr::Logical {
            op: LogicalOp::Or, ..
        } => 0,
    }
}

fn needs_parens(child: &Expr, parent: BinOp, side: Side, rich_2d: bool) -> bool {
    let (prec, atom_level, mul_level, add_level) = if rich_2d {
        (rich_precedence(child), 8, 5, 4)
    } else {
        (legacy_precedence(child), 5, 2, 1)
    };
    match parent {
        // A power's base must be an atom-level box; nested powers and
        // negations need parentheses, e.g. `(-x)^2` and `(a^b)^c`. The
        // exponent is structurally grouped by the raised script box.
        BinOp::Pow => side == Side::Left && prec < atom_level,
        // Fraction bars group numerator and denominator structurally; no
        // literal parentheses are inserted around fraction components.
        BinOp::Div => false,
        BinOp::Mul => {
            if matches!(child, Expr::Neg(_)) {
                side == Side::Right
            } else {
                prec < mul_level
            }
        }
        BinOp::Add | BinOp::Sub => {
            if matches!(child, Expr::Neg(_)) && side == Side::Right {
                return true;
            }
            if side == Side::Right && matches!(parent, BinOp::Sub) && prec == add_level {
                return true;
            }
            prec < add_level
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
        | Expr::Index { .. }
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => false,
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

    // Mathcad places an nth-root index to the left of the radical sign,
    // so the reserved left space is the index width plus the sign width.
    let sign_width = match index_metrics {
        Some(metrics) => non_negative(nominal_sign_width + metrics.width.0),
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
