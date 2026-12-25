//! Expression-to-box layout engine.
//!
//! [`layout`] walks a [`mathcrab_core::Expr`] and produces a [`LayoutBox`]
//! tree. All spacing values in [`LayoutStyle`] are ratios of the configured
//! `font_size` (in em units), so changing the font size scales the entire
//! layout uniformly. No glyph data, fonts or GUI toolkit are used.

use std::collections::HashSet;
use std::fmt;
use std::sync::OnceLock;

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranch, ConditionalBranchKind, Expr, IterationBounds,
    LimitDirection, LogicalOp, NameLabel, NumericEval, ProgramStep, Statement, SymbolicKeyword,
    literal_identifier_text, literal_subscript,
};

use crate::geometry::{Baseline, Height, Metrics, Width};
use crate::shaper::{DeterministicShaper, TextShaper};
use crate::tree::{
    Accent, AccentKind, BigOperatorBox, DerivativeBox, Fraction, IntegralBox, Label, LayoutBox,
    LimitBox, Matrix, PLACEHOLDER_GLYPH, ProgramBox, ProgramLine, Radical, Row, Subscript,
    Superscript, SymbolicBox, Text, TextRole, TextStyle,
};

/// Thin space (`U+2009`) used between numeric values and unit symbols.
const THIN_SPACE: &str = "\u{2009}";

/// Canonical identifier marker used to round-trip empty structural
/// placeholder slots through the linear parser and `.mcrab` ASTs.
const PLACEHOLDER_TOKEN: &str = "__mathcrab_placeholder__";

/// Maximum recursion depth honoured by [`layout`].
///
/// Expressions nested deeper than this are replaced by an ellipsis text box
/// rather than risking a stack overflow on hostile input.
pub const MAX_LAYOUT_DEPTH: usize = 256;

/// Height of the math axis (the middle of `=` and `+`) above the baseline.
const MATH_AXIS_HEIGHT_EM: f32 = 0.25;
/// Distance from the top of a tall base down to its superscript's baseline.
const SCRIPT_TOP_DROP_EM: f32 = 0.5;
/// Distance from the bottom of a tall base up to its subscript's baseline.
const SCRIPT_BOTTOM_RISE_EM: f32 = 0.1;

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
    /// Vertical gap between matrix rows, in em (default `0.0625`, Mathcad
    /// Prime's one-DIP matrix row spacing at the 12 pt math size).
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
            matrix_row_gap: 0.0625,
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
        // A label settles the question; the worksheet decides otherwise.
        match NameLabel::of(name) {
            Some(label) => label == NameLabel::Unit,
            None => self.is_unit.is_some_and(|pred| pred(name)),
        }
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
    let push_numeric_tail = |items: &mut Vec<LayoutBox>, numeric: &NumericEval| {
        items.push(text_box(
            "=",
            style.font_size,
            TextStyle::for_role(TextRole::Operator, style.italic_identifiers),
            shaper,
            None,
        ));
        if let Some(unit) = &numeric.unit {
            items.push(layout_expr(unit, &style, shaper, &options, 0));
        }
    };
    match stmt {
        Statement::Define { name, expr } | Statement::GlobalDefine { name, expr } => {
            // A defined name is never a unit, even when it shadows one.
            let lhs = layout_identifier(name, &style, shaper, &LayoutOptions::default());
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
        Statement::DefineElements { target, expr }
        | Statement::DefineDestructure { target, expr }
        | Statement::GlobalDefineDestructure { target, expr } => {
            let lhs = layout_expr(target, &style, shaper, &options, 0);
            let assign_glyph = if matches!(stmt, Statement::GlobalDefineDestructure { .. }) {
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
            head_children.push(layout_function_name(name, &style, shaper));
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
                    param.as_str(),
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
        Statement::SymbolicChain {
            base,
            symbolic,
            numeric,
        } => {
            let arrow = layout_symbolic_box(
                base.expr(),
                &symbolic.keywords,
                None,
                symbolic.hide_lhs,
                symbolic.hide_keywords,
                &style,
                shaper,
                options,
                0,
            );
            // The arrow and its expression take the place of the plain
            // expression at the end of the definition.
            let mut items = match layout_statement_with_options(base, &style, shaper, options) {
                LayoutBox::Row(row) if !base.defined_names().is_empty() => row.children,
                _ => vec![arrow.clone()],
            };
            if let Some(last) = items.last_mut() {
                *last = arrow;
            }
            if let Some(numeric) = numeric {
                push_numeric_tail(&mut items, numeric);
            }
            if items.len() == 1 {
                items.remove(0)
            } else {
                row_box(items, op_gap)
            }
        }
        Statement::ShownDefinition { base, numeric } => {
            let mut items = match layout_statement_with_options(base, &style, shaper, options) {
                LayoutBox::Row(row) => row.children,
                other => vec![other],
            };
            push_numeric_tail(&mut items, numeric);
            row_box(items, op_gap)
        }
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
        label: None,
        metrics,
        text: PLACEHOLDER_GLYPH.into(),
        font_size: style.font_size,
        style: TextStyle::for_role(TextRole::Placeholder, style.italic_identifiers),
        muted: false,
        rotation_deg: 0.0,
        source: slot_id.map(|id| id..id),
    })
}

/// Build a [`Fraction`] box from already laid-out numerator and denominator.
///
/// The numerator and denominator are not re-laid-out; pass boxes from
/// [`layout`] or another public helper. The baseline lies a quarter em below the
/// fraction bar, so the bar sits on the math axis like `=` and `+`.
pub fn layout_fraction(
    numerator: LayoutBox,
    denominator: LayoutBox,
    style: &LayoutStyle,
) -> LayoutBox {
    fraction_box(
        std::boxed::Box::new(numerator),
        std::boxed::Box::new(denominator),
        &style.normalized(),
    )
}

/// Build a [`Superscript`] box from already laid-out base and script boxes.
///
/// The script baseline is raised by `script_shift * style.font_size`, or far
/// enough to stay at the top corner of a taller base; the
/// script box's own font size is the caller's responsibility (the AST engine
/// scales it by `script_scale`).
pub fn layout_superscript(base: LayoutBox, script: LayoutBox, style: &LayoutStyle) -> LayoutBox {
    superscript_box(
        std::boxed::Box::new(base),
        std::boxed::Box::new(script),
        &style.normalized(),
    )
}

/// Build a [`Subscript`] box from already laid-out base and script boxes.
///
/// The script baseline is lowered by `subscript_shift * style.font_size`, or
/// far enough to stay at the bottom corner of a taller base.
pub fn layout_subscript(base: LayoutBox, script: LayoutBox, style: &LayoutStyle) -> LayoutBox {
    subscript_box(
        std::boxed::Box::new(base),
        std::boxed::Box::new(script),
        &style.normalized(),
    )
}

/// Build a [`Radical`] box from an already laid-out radicand and optional index.
pub fn layout_radical(
    radicand: LayoutBox,
    index: Option<LayoutBox>,
    style: &LayoutStyle,
) -> LayoutBox {
    radical_box(
        std::boxed::Box::new(radicand),
        index.map(std::boxed::Box::new),
        &style.normalized(),
    )
}

/// Build a [`Matrix`] box from already laid-out cell boxes.
///
/// Rows may be jagged; missing cells count as zero-sized. An empty matrix or a
/// matrix with only empty rows produces zero metrics, no column widths and no
/// row heights. The matrix is centred on the math axis, so a
/// single row shares the baseline of the text beside it.
pub fn layout_matrix(rows: &[Vec<LayoutBox>], style: &LayoutStyle) -> LayoutBox {
    matrix_box(rows.to_vec(), &style.normalized())
}

#[inline(never)]
fn layout_expr(
    expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    if depth > MAX_LAYOUT_DEPTH {
        return layout_ellipsis(style, shaper);
    }

    match expr {
        Expr::Number(value) => layout_number(*value, style, shaper),
        Expr::Ident(name) => layout_identifier(name, style, shaper, options),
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
        _ if !options.rich_2d => layout_fallback_text(expr, style, shaper),
        _ => layout_rich_expr(expr, style, shaper, options, depth + 1),
    }
}

#[inline(never)]
fn layout_expr_boxed(
    expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> std::boxed::Box<LayoutBox> {
    std::boxed::Box::new(layout_expr(expr, style, shaper, options, depth))
}

#[inline(never)]
fn layout_ellipsis(style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    text_box("…", style.font_size, TextStyle::NORMAL, shaper, None)
}

#[inline(never)]
fn layout_number(value: f64, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    text_box(
        crate::format_number(value),
        style.font_size,
        TextStyle::for_role(TextRole::Number, style.italic_identifiers),
        shaper,
        None,
    )
}

#[inline(never)]
fn layout_identifier(
    name: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
) -> LayoutBox {
    if name == PLACEHOLDER_TOKEN {
        return layout_placeholder(style, None);
    }
    let (name, label) = NameLabel::split(name);
    let text_style = match label {
        Some(label) => TextStyle::for_label(label, style.italic_identifiers),
        None if options.is_unit_ident(name) => {
            TextStyle::for_role(TextRole::Unit, style.italic_identifiers)
        }
        None => TextStyle::for_role(TextRole::Variable, style.italic_identifiers),
    };
    let part = |text: &str, font_size: f32| {
        let visible = literal_identifier_text(text).into_owned();
        let mut run = text_run(visible.into(), font_size, text_style, shaper, None);
        run.label = label;
        LayoutBox::Text(run)
    };
    if let Some((base, suffix)) = literal_subscript(name) {
        return subscript_box(
            std::boxed::Box::new(part(base, style.font_size)),
            std::boxed::Box::new(part(suffix, style.font_size * style.script_scale)),
            style,
        );
    }
    part(name, style.font_size)
}

/// Lay out a function name: built-ins upright, user functions in italics like
/// any other variable (Prime's `Function` and `Variable` labels).
#[inline(never)]
fn layout_function_name(name: &str, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    if NameLabel::of(name).is_none() && is_builtin_function(name) {
        let text_style = TextStyle::for_role(TextRole::Function, style.italic_identifiers);
        let part = |text: &str, font_size: f32| text_box(text, font_size, text_style, shaper, None);
        return match name.split_once('.') {
            Some((base, suffix)) => subscript_box(
                std::boxed::Box::new(part(base, style.font_size)),
                std::boxed::Box::new(part(suffix, style.font_size * style.script_scale)),
                style,
            ),
            None => part(name, style.font_size),
        };
    }
    layout_identifier(name, style, shaper, &LayoutOptions::default())
}

/// True when `name` is spelled exactly like a function of the built-in library.
pub fn is_builtin_function(name: &str) -> bool {
    static NAMES: OnceLock<HashSet<&'static str>> = OnceLock::new();
    let scaled = mathcrab_core::scaled_name(name);
    NAMES
        .get_or_init(|| {
            mathcrab_core::all_function_docs()
                .iter()
                .map(|doc| doc.name)
                .collect()
        })
        .contains(scaled.as_ref())
}

#[inline(never)]
fn layout_fallback_text(expr: &Expr, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    text_box(
        crate::to_text(expr),
        style.font_size,
        TextStyle::NORMAL,
        shaper,
        None,
    )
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
    let children = vec![minus, operand];
    row_box(children, Width::ZERO)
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
        return layout_sqrt_call(&args[0], style, shaper, options, depth);
    }
    if options.rich_2d && name == "abs" && args.len() == 1 {
        return layout_abs_call(&args[0], style, shaper, options, depth);
    }
    if options.rich_2d && name == "nthroot" && args.len() == 2 {
        return layout_nthroot_call(&args[0], &args[1], style, shaper, options, depth);
    }
    if options.rich_2d
        && let Some(layout) = layout_operator_call(name, args, style, shaper, options, depth)
    {
        return *layout;
    }
    layout_generic_call(name, args, style, shaper, options, depth)
}

#[inline(never)]
fn layout_sqrt_call(
    radicand_expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let radicand = layout_expr_boxed(radicand_expr, style, shaper, options, depth);
    radical_box(radicand, None, style)
}

#[inline(never)]
fn layout_abs_call(
    inner_expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let inner = layout_expr(inner_expr, style, shaper, options, depth);
    delimited_box(inner, "|", "|", style, shaper)
}

#[inline(never)]
fn layout_nthroot_call(
    index_expr: &Expr,
    radicand_expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let script_style = style.script_style();
    let index = layout_expr_boxed(index_expr, &script_style, shaper, options, depth);
    let radicand = layout_expr_boxed(radicand_expr, style, shaper, options, depth);
    radical_box(radicand, Some(index), style)
}

#[inline(never)]
fn layout_generic_call(
    name: &str,
    args: &[Expr],
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let name_box = layout_function_name(name, style, shaper);
    let mut arg_children = Vec::with_capacity(args.len() * 2);
    for (index, arg) in args.iter().enumerate() {
        if index > 0 {
            arg_children.push(text_box(
                ", ",
                style.font_size,
                TextStyle::NORMAL,
                shaper,
                None,
            ));
        }
        arg_children.push(layout_expr(arg, style, shaper, options, depth));
    }
    let args_box = row_box(arg_children, Width::ZERO);
    let delimited = delimited_box(args_box, "(", ")", style, shaper);
    row_box(vec![name_box, delimited], Width::ZERO)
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
        Expr::Bool(flag) => layout_bool_literal(*flag, style, shaper),
        Expr::String(text) => layout_string_literal(text, style, shaper),
        Expr::AffineQuantity { value, unit } => layout_affine_quantity(*value, unit, style, shaper),
        Expr::Not(inner) => layout_not(inner, style, shaper, options, depth),
        Expr::Compare { op, lhs, rhs } => {
            layout_compare(*op, lhs, rhs, style, shaper, options, depth)
        }
        Expr::Logical { op, lhs, rhs } => {
            layout_logical(*op, lhs, rhs, style, shaper, options, depth)
        }
        Expr::Range { start, next, end } => {
            layout_range(start, next.as_deref(), end, style, shaper, options, depth)
        }
        Expr::Vector(items) => layout_vector(items, style, shaper, options, depth),
        Expr::Matrix { rows, cols, data } => {
            layout_matrix_expr(*rows, *cols, data, style, shaper, options, depth)
        }
        Expr::Index { target, indices } => {
            layout_index(target, indices, style, shaper, options, depth)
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

#[inline(never)]
fn layout_bool_literal(flag: bool, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    text_box(
        if flag { "true" } else { "false" },
        style.font_size,
        TextStyle::for_role(TextRole::Keyword, style.italic_identifiers),
        shaper,
        None,
    )
}

#[inline(never)]
fn layout_string_literal(text: &str, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    text_box(
        format!("{text:?}"),
        style.font_size,
        TextStyle::for_role(TextRole::StringLiteral, style.italic_identifiers),
        shaper,
        None,
    )
}

#[inline(never)]
fn layout_affine_quantity(
    value: f64,
    unit: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let num_box = text_box(
        crate::format_number(value),
        style.font_size,
        TextStyle::for_role(TextRole::Number, style.italic_identifiers),
        shaper,
        None,
    );
    let space_box = text_box(THIN_SPACE, style.font_size, TextStyle::NORMAL, shaper, None);
    let unit_box = text_box(
        unit,
        style.font_size,
        TextStyle::for_role(TextRole::Unit, style.italic_identifiers),
        shaper,
        None,
    );
    row_box(vec![num_box, space_box, unit_box], Width::ZERO)
}

#[inline(never)]
fn layout_not(
    inner: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let operand_expr = inner;
    let mut operand = layout_expr(operand_expr, style, shaper, options, depth);
    if rich_precedence(operand_expr) < 6 {
        operand = wrapped_parentheses(operand, style, shaper);
    }
    let not_op = text_box("¬", style.font_size, TextStyle::NORMAL, shaper, None);
    let children = vec![not_op, operand];
    row_box(children, Width::ZERO)
}

#[inline(never)]
fn layout_compare(
    op: CompareOp,
    lhs: &Expr,
    rhs: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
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
    let children = vec![left, operator, right];
    row_box(children, gap)
}

#[inline(never)]
fn layout_logical(
    op: LogicalOp,
    lhs: &Expr,
    rhs: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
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
    let children = vec![left, operator, right];
    row_box(children, gap)
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn layout_range(
    start: &Expr,
    next: Option<&Expr>,
    end: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let start_box = layout_expr(start, style, shaper, options, depth);
    let dots_box = text_box("..", style.font_size, TextStyle::NORMAL, shaper, None);
    let end_box = layout_expr(end, style, shaper, options, depth);
    let gap = Width(style.em(style.operator_gap));
    match next {
        Some(next_expr) => {
            let comma = text_box(", ", style.font_size, TextStyle::NORMAL, shaper, None);
            let next_box = layout_expr(next_expr, style, shaper, options, depth);
            let head = vec![start_box, comma, next_box];
            let lhs = row_box(head, Width::ZERO);
            row_box(vec![lhs, dots_box, end_box], gap)
        }
        None => row_box(vec![start_box, dots_box, end_box], gap),
    }
}

#[inline(never)]
fn layout_vector(
    items: &[Expr],
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let mut rows = Vec::with_capacity(items.len());
    for item in items {
        rows.push(vec![layout_expr(item, style, shaper, options, depth)]);
    }
    bracketed_matrix(rows, style, shaper)
}

#[inline(never)]
fn layout_matrix_expr(
    rows: usize,
    cols: usize,
    data: &[Expr],
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let grid_rows = if rows > 0 && cols > 0 && rows.checked_mul(cols) == Some(data.len()) {
        let mut grid = Vec::with_capacity(rows);
        for row in 0..rows {
            let start = row * cols;
            let mut cells = Vec::with_capacity(cols);
            for cell in &data[start..start + cols] {
                cells.push(layout_expr(cell, style, shaper, options, depth));
            }
            grid.push(cells);
        }
        grid
    } else if data.is_empty() {
        Vec::new()
    } else {
        let mut cells = Vec::with_capacity(data.len());
        for cell in data {
            cells.push(layout_expr(cell, style, shaper, options, depth));
        }
        vec![cells]
    };
    bracketed_matrix(grid_rows, style, shaper)
}

#[inline(never)]
fn layout_index(
    target: &Expr,
    indices: &[Expr],
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let mut base = layout_expr_boxed(target, style, shaper, options, depth);
    if rich_precedence(target) < 8 {
        *base = wrapped_parentheses(*base, style, shaper);
    }
    let script_style = style.script_style();
    let script = if indices.is_empty() {
        std::boxed::Box::new(text_box(
            "",
            script_style.font_size,
            TextStyle::NORMAL,
            shaper,
            None,
        ))
    } else if indices.len() == 1 {
        layout_expr_boxed(&indices[0], &script_style, shaper, options, depth)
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
        std::boxed::Box::new(row_box(children, Width::ZERO))
    };
    subscript_box(base, script, style)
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
#[inline(never)]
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
    // Prime writes `keyword, argument` at full size above the arrow.
    let keyword_text = |text: &str| {
        text_box(
            text,
            style.font_size,
            TextStyle::for_role(TextRole::Variable, style.italic_identifiers),
            shaper,
            None,
        )
    };
    let mut keyword_boxes = Vec::new();
    if !hide_keywords {
        for keyword in keywords {
            let mut children = vec![keyword_text(&keyword.name)];
            for arg in &keyword.arguments {
                children.push(text_box(
                    ", ",
                    style.font_size,
                    TextStyle::NORMAL,
                    shaper,
                    None,
                ));
                children.push(layout_expr(arg, style, shaper, &options, depth + 1));
            }
            keyword_boxes.push(if children.len() == 1 {
                children.remove(0)
            } else {
                row_box(children, Width::ZERO)
            });
        }
    }
    let arrow = if keyword_boxes.is_empty() {
        arrow
    } else {
        compact_symbolic_arrow(arrow, style.font_size)
    };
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

/// Trim the empty space above and below a `→` run so keywords sit directly on
/// the symbolic arrow.
pub fn compact_symbolic_arrow(arrow: LayoutBox, font_size: f32) -> LayoutBox {
    match arrow {
        LayoutBox::Text(mut text) => {
            let font_size = non_negative(font_size);
            text.metrics = Metrics::new(
                text.metrics.width,
                Height(font_size * 0.55),
                Baseline(font_size * 0.36),
            );
            LayoutBox::Text(text)
        }
        other => other,
    }
}

#[inline(never)]
fn ident_box(name: &str, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    text_box(
        name,
        style.font_size,
        TextStyle::for_role(TextRole::Variable, style.italic_identifiers),
        shaper,
        None,
    )
}

#[inline(never)]
fn keyword_box(keyword: &str, style: &LayoutStyle, shaper: &dyn TextShaper) -> LayoutBox {
    text_box(keyword, style.font_size, TextStyle::NORMAL, shaper, None)
}

#[inline(never)]
fn delimiter_box(
    glyph: &str,
    height: Height,
    baseline: Baseline,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let base = text_run(
        glyph.into(),
        style.font_size,
        TextStyle::NORMAL,
        shaper,
        None,
    );
    let base_metrics = base.metrics;
    let final_height = base_metrics.height.0.max(height.0);
    let final_baseline = if final_height > 0.0 {
        // Centre the delimiter on its content; a one-row matrix sits on the
        // math axis, so its bracket must not hang from the text baseline.
        if height.0 > 0.0 {
            let slack = (final_height - height.0) * 0.5;
            (baseline.0 + slack).clamp(0.0, final_height)
        } else {
            base_metrics.baseline.0.clamp(0.0, final_height)
        }
    } else {
        0.0
    };
    LayoutBox::Text(Text {
        label: None,
        metrics: normalize_metrics(Metrics::new(
            base_metrics.width,
            Height(final_height),
            Baseline(final_baseline),
        )),
        ..base
    })
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn layout_operator_call(
    name: &str,
    args: &[Expr],
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> Option<std::boxed::Box<LayoutBox>> {
    match (name, args) {
        ("factorial", [arg]) | ("op_factorial", [arg]) | ("!", [arg]) => Some(
            layout_postfix_operator_call(arg, "!", style, shaper, options, depth),
        ),
        ("percent", [arg]) | ("op_percent", [arg]) | ("%", [arg]) => Some(
            layout_postfix_operator_call(arg, "%", style, shaper, options, depth),
        ),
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
        ("transpose", [arg]) | ("matrix_transpose", [arg]) | ("op_transpose", [arg]) => Some(
            layout_script_operator_call(arg, "T", style, shaper, options, depth),
        ),
        ("inverse", [arg]) | ("matrix_inverse", [arg]) | ("inv", [arg]) => Some(
            layout_script_operator_call(arg, "−1", style, shaper, options, depth),
        ),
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
            Some(layout_vector_sum_call(arg, style, shaper, options, depth))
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

#[inline(never)]
fn layout_postfix_operator_call(
    arg: &Expr,
    glyph: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> std::boxed::Box<LayoutBox> {
    let mut operand = layout_expr(arg, style, shaper, options, depth);
    if rich_precedence(arg) < 8 {
        operand = wrapped_parentheses(operand, style, shaper);
    }
    let op = text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None);
    let children = vec![operand, op];
    std::boxed::Box::new(row_box(children, Width(style.em(0.03))))
}

#[inline(never)]
fn layout_script_operator_call(
    arg: &Expr,
    script: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> std::boxed::Box<LayoutBox> {
    let mut base = layout_expr_boxed(arg, style, shaper, options, depth);
    if rich_precedence(arg) < 8 {
        *base = wrapped_parentheses(*base, style, shaper);
    }
    let script_style = style.script_style();
    let script_box = text_box(
        script.to_string(),
        script_style.font_size,
        TextStyle::NORMAL,
        shaper,
        None,
    );
    std::boxed::Box::new(superscript_box(
        base,
        std::boxed::Box::new(script_box),
        style,
    ))
}

#[inline(never)]
fn layout_vector_sum_call(
    arg: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> std::boxed::Box<LayoutBox> {
    let body = layout_expr_boxed(arg, style, shaper, options, depth + 1);
    std::boxed::Box::new(big_operator_box("∑", None, None, body, style, shaper))
}

#[inline(never)]
fn layout_infix_call(
    lhs: &Expr,
    glyph: &str,
    rhs: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> std::boxed::Box<LayoutBox> {
    let mut left = layout_expr(lhs, style, shaper, options, depth);
    if rich_precedence(lhs) < 5 {
        left = wrapped_parentheses(left, style, shaper);
    }
    let mut right = layout_expr(rhs, style, shaper, options, depth);
    if rich_precedence(rhs) < 5 {
        right = wrapped_parentheses(right, style, shaper);
    }
    let operator = text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None);
    let children = vec![left, operator, right];
    std::boxed::Box::new(row_box(children, Width(style.em(style.operator_gap))))
}

#[inline(never)]
fn layout_accent(
    expr: &Expr,
    kind: AccentKind,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> std::boxed::Box<LayoutBox> {
    let child = layout_expr_boxed(expr, style, shaper, options, depth);
    let metrics = child.metrics();
    let clearance = Height(style.em(0.08));
    let rule_thickness = Height(style.em(0.06));
    let accent_height = clearance.0 + rule_thickness.0;
    let height = accent_height + metrics.height.0;
    let baseline = accent_height + metrics.baseline.0;
    std::boxed::Box::new(LayoutBox::Accent(Accent {
        metrics: normalize_metrics(Metrics::new(
            metrics.width,
            Height(height),
            Baseline(baseline),
        )),
        child,
        kind,
        clearance,
        rule_thickness,
    }))
}

#[inline(never)]
fn layout_bars(
    expr: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> std::boxed::Box<LayoutBox> {
    let inner = layout_expr(expr, style, shaper, options, depth);
    std::boxed::Box::new(delimited_box(inner, "|", "|", style, shaper))
}

#[inline(never)]
fn layout_matrix_selector(
    matrix: &Expr,
    index: &Expr,
    _is_row: bool,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> std::boxed::Box<LayoutBox> {
    let mut base = layout_expr_boxed(matrix, style, shaper, options, depth);
    if rich_precedence(matrix) < 8 {
        *base = wrapped_parentheses(*base, style, shaper);
    }
    let script_style = style.script_style();
    let index_box = layout_expr_boxed(index, &script_style, shaper, options, depth + 1);
    let index_metrics = index_box.metrics();
    let open = delimiter_box(
        "⟨",
        index_metrics.height,
        index_metrics.baseline,
        &script_style,
        shaper,
    );
    let close = delimiter_box(
        "⟩",
        index_metrics.height,
        index_metrics.baseline,
        &script_style,
        shaper,
    );
    let script_children = vec![open, *index_box, close];
    let script = row_box(script_children, Width::ZERO);
    std::boxed::Box::new(superscript_box(base, std::boxed::Box::new(script), style))
}

#[inline(never)]
fn layout_derivative_part(
    numerator: bool,
    glyph: &str,
    var: &str,
    order: Option<&LayoutBox>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> std::boxed::Box<LayoutBox> {
    let base = if numerator {
        text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None)
    } else {
        let glyph_box = text_box(glyph, style.font_size, TextStyle::NORMAL, shaper, None);
        let var_box = ident_box(var, style, shaper);
        row_box(vec![glyph_box, var_box], Width::ZERO)
    };
    let result = match order {
        Some(order_box) => superscript_box(
            std::boxed::Box::new(base),
            std::boxed::Box::new(order_box.clone()),
            style,
        ),
        None => base,
    };
    std::boxed::Box::new(result)
}

#[inline(never)]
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
        order.map(|order| layout_expr_boxed(order, &script_style, shaper, options, depth + 1));
    let numerator = layout_derivative_part(true, glyph, var, order_box.as_deref(), style, shaper);
    let denominator =
        layout_derivative_part(false, glyph, var, order_box.as_deref(), style, shaper);
    let body = layout_expr_boxed(body_expr, style, shaper, options, depth + 1);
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
        numerator,
        denominator,
        body,
        gap,
        rule_thickness,
        padding,
        body_gap,
    })
}

#[inline(never)]
fn layout_differential(
    var: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> std::boxed::Box<LayoutBox> {
    let d = text_box("d", style.font_size, TextStyle::NORMAL, shaper, None);
    let var_box = ident_box(var, style, shaper);
    std::boxed::Box::new(row_box(vec![d, var_box], Width::ZERO))
}

#[inline(never)]
fn pair_row_metrics(a: &Metrics, b: &Metrics, gap: f32) -> Metrics {
    let width = a.width.0 + gap + b.width.0;
    let ascent = a.baseline.0.max(b.baseline.0);
    let descent = (a.height.0 - a.baseline.0).max(b.height.0 - b.baseline.0);
    normalize_metrics(Metrics::new(
        Width(width),
        Height(ascent + descent),
        Baseline(ascent),
    ))
}

#[inline(never)]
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
    let upper_box = layout_expr_boxed(upper, &script_style, shaper, options, depth + 1);
    let lower_box = layout_expr_boxed(lower, &script_style, shaper, options, depth + 1);
    let integrand = layout_expr_boxed(body_expr, style, shaper, options, depth + 1);
    let differential = layout_differential(var, style, shaper);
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
    let body_metrics = pair_row_metrics(
        &integrand.metrics(),
        &differential.metrics(),
        differential_gap.0,
    );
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
        upper: Some(upper_box),
        lower: Some(lower_box),
        integrand,
        differential,
        limit_gap,
        gap,
        differential_gap,
    })
}

#[inline(never)]
fn big_operator_box(
    glyph: &str,
    upper: Option<std::boxed::Box<LayoutBox>>,
    lower: Option<std::boxed::Box<LayoutBox>>,
    body: std::boxed::Box<LayoutBox>,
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
    let upper_metrics = upper.as_ref().map(|boxed| boxed.metrics());
    let lower_metrics = lower.as_ref().map(|boxed| boxed.metrics());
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
        upper,
        lower,
        body,
        limit_gap,
        gap,
    })
}

#[inline(never)]
fn layout_iteration_bounds(
    var: &str,
    bounds: &IterationBounds,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> (
    Option<std::boxed::Box<LayoutBox>>,
    Option<std::boxed::Box<LayoutBox>>,
) {
    let script_style = style.script_style();
    let small_gap = Width(style.em(0.1));
    let var_box = ident_box(var, &script_style, shaper);
    match bounds {
        IterationBounds::Bounds { lower, upper } => {
            let lower_val = layout_expr(lower, &script_style, shaper, options, depth + 1);
            let equals = text_box("=", script_style.font_size, TextStyle::NORMAL, shaper, None);
            let lower_children = vec![var_box, equals, lower_val];
            let lower_row = row_box(lower_children, small_gap);
            let upper_val = layout_expr_boxed(upper, &script_style, shaper, options, depth + 1);
            (Some(std::boxed::Box::new(lower_row)), Some(upper_val))
        }
        IterationBounds::Range(range) => {
            let range_box = layout_expr(range, &script_style, shaper, options, depth + 1);
            let belongs = text_box("∈", script_style.font_size, TextStyle::NORMAL, shaper, None);
            let lower_children = vec![var_box, belongs, range_box];
            let lower_row = row_box(lower_children, small_gap);
            (Some(std::boxed::Box::new(lower_row)), None)
        }
    }
}

#[inline(never)]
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
    let (lower_box, upper_box) =
        layout_iteration_bounds(var, bounds, style, shaper, options, depth);
    let body = layout_expr_boxed(body_expr, style, shaper, options, depth + 1);
    big_operator_box(
        if is_product { "∏" } else { "∑" },
        upper_box,
        lower_box,
        body,
        style,
        shaper,
    )
}

#[inline(never)]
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
    let operator = subscript_box(
        std::boxed::Box::new(nabla),
        std::boxed::Box::new(vars_box),
        style,
    );
    let body = layout_expr(body_expr, style, shaper, options, depth + 1);
    let children = vec![operator, body];
    row_box(children, Width(style.em(style.operator_gap)))
}

#[inline(never)]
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
    let body = layout_expr_boxed(body_expr, style, shaper, options, depth + 1);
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
        body,
        under_gap,
        gap,
    })
}

#[inline(never)]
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

#[inline(never)]
fn push_program_line(lines: &mut Vec<ProgramLine>, indent: usize, content: LayoutBox) {
    lines.push(ProgramLine {
        indent,
        content: std::boxed::Box::new(content),
    });
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn layout_program_steps(
    steps: &[ProgramStep],
    indent: usize,
    lines: &mut Vec<ProgramLine>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) {
    if depth > MAX_LAYOUT_DEPTH {
        push_program_line(
            lines,
            indent,
            text_box("…", style.font_size, TextStyle::NORMAL, shaper, None),
        );
        return;
    }
    for step in steps {
        match step {
            ProgramStep::LocalAssign { target, expr }
            | ProgramStep::LocalDestructure { target, expr } => layout_program_local_assign(
                target, expr, indent, lines, style, shaper, options, depth,
            ),
            ProgramStep::If {
                condition,
                then_body,
                branches,
                else_body,
            } => layout_program_if(
                condition,
                then_body,
                branches,
                else_body.as_deref(),
                indent,
                lines,
                style,
                shaper,
                options,
                depth,
            ),
            ProgramStep::For {
                var,
                iterable,
                body,
            } => layout_program_for(
                var, iterable, body, indent, lines, style, shaper, options, depth,
            ),
            ProgramStep::While { condition, body } => layout_program_while(
                condition, body, indent, lines, style, shaper, options, depth,
            ),
            ProgramStep::Try { body, on_error } => {
                layout_program_try(body, on_error, indent, lines, style, shaper, options, depth)
            }
            ProgramStep::Break => lines.push(ProgramLine {
                indent,
                content: std::boxed::Box::new(keyword_box("break", style, shaper)),
            }),
            ProgramStep::Continue => lines.push(ProgramLine {
                indent,
                content: std::boxed::Box::new(keyword_box("continue", style, shaper)),
            }),
            ProgramStep::Return(expr) => {
                layout_program_return(expr, indent, lines, style, shaper, options, depth)
            }
            ProgramStep::Expr(expr) => {
                layout_program_expr_step(expr, indent, lines, style, shaper, options, depth)
            }
        }
    }
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn layout_program_local_assign(
    target: &Expr,
    expr: &Expr,
    indent: usize,
    lines: &mut Vec<ProgramLine>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) {
    let gap = Width(style.em(style.operator_gap));
    let target_box = layout_expr(target, style, shaper, options, depth + 1);
    let arrow = text_box("←", style.font_size, TextStyle::NORMAL, shaper, None);
    let rhs = layout_expr(expr, style, shaper, options, depth + 1);
    let content = row_box(vec![target_box, arrow, rhs], gap);
    push_program_line(lines, indent, content);
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn layout_program_if(
    condition: &Expr,
    then_body: &[ProgramStep],
    branches: &[ConditionalBranch],
    else_body: Option<&[ProgramStep]>,
    indent: usize,
    lines: &mut Vec<ProgramLine>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) {
    let gap = Width(style.em(style.operator_gap));
    let cond = layout_expr(condition, style, shaper, options, depth + 1);
    let head = row_box(vec![keyword_box("if", style, shaper), cond], gap);
    push_program_line(lines, indent, head);
    layout_program_steps(
        then_body,
        indent + 1,
        lines,
        style,
        shaper,
        options,
        depth + 1,
    );
    for branch in branches {
        let keyword = match branch.kind {
            ConditionalBranchKind::ElseIf => "else if",
            ConditionalBranchKind::AlsoIf => "also if",
        };
        let cond = layout_expr(&branch.condition, style, shaper, options, depth + 1);
        let head = row_box(vec![keyword_box(keyword, style, shaper), cond], gap);
        push_program_line(lines, indent, head);
        layout_program_steps(
            &branch.body,
            indent + 1,
            lines,
            style,
            shaper,
            options,
            depth + 1,
        );
    }
    if let Some(else_body) = else_body {
        push_program_line(lines, indent, keyword_box("else", style, shaper));
        layout_program_steps(
            else_body,
            indent + 1,
            lines,
            style,
            shaper,
            options,
            depth + 1,
        );
    }
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn layout_program_for(
    var: &str,
    iterable: &Expr,
    body: &[ProgramStep],
    indent: usize,
    lines: &mut Vec<ProgramLine>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) {
    let gap = Width(style.em(style.operator_gap));
    let var_box = ident_box(var, style, shaper);
    let in_box = text_box("∈", style.font_size, TextStyle::NORMAL, shaper, None);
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
    push_program_line(lines, indent, head);
    layout_program_steps(body, indent + 1, lines, style, shaper, options, depth + 1);
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn layout_program_while(
    condition: &Expr,
    body: &[ProgramStep],
    indent: usize,
    lines: &mut Vec<ProgramLine>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) {
    let gap = Width(style.em(style.operator_gap));
    let cond = layout_expr(condition, style, shaper, options, depth + 1);
    let head = row_box(vec![keyword_box("while", style, shaper), cond], gap);
    push_program_line(lines, indent, head);
    layout_program_steps(body, indent + 1, lines, style, shaper, options, depth + 1);
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn layout_program_try(
    body: &[ProgramStep],
    on_error: &[ProgramStep],
    indent: usize,
    lines: &mut Vec<ProgramLine>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) {
    push_program_line(lines, indent, keyword_box("try", style, shaper));
    layout_program_steps(body, indent + 1, lines, style, shaper, options, depth + 1);
    push_program_line(lines, indent, keyword_box("on error", style, shaper));
    layout_program_steps(
        on_error,
        indent + 1,
        lines,
        style,
        shaper,
        options,
        depth + 1,
    );
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn layout_program_return(
    expr: &Expr,
    indent: usize,
    lines: &mut Vec<ProgramLine>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) {
    let gap = Width(style.em(style.operator_gap));
    let rhs = layout_expr(expr, style, shaper, options, depth + 1);
    let head = row_box(vec![keyword_box("return", style, shaper), rhs], gap);
    push_program_line(lines, indent, head);
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn layout_program_expr_step(
    expr: &Expr,
    indent: usize,
    lines: &mut Vec<ProgramLine>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) {
    let content = layout_expr(expr, style, shaper, options, depth + 1);
    push_program_line(lines, indent, content);
}

#[inline(never)]
fn bracketed_matrix(
    rows: Vec<Vec<LayoutBox>>,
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

#[inline(never)]
fn is_numeric_lhs(expr: &Expr) -> bool {
    match expr {
        Expr::Number(_) => true,
        Expr::Neg(inner) => matches!(inner.as_ref(), Expr::Number(_)),
        _ => false,
    }
}

#[inline(never)]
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
        BinOp::Div => layout_binary_div(lhs, rhs, style, shaper, options, depth),
        BinOp::Pow => layout_binary_pow(op, lhs, rhs, style, shaper, options, depth),
        BinOp::Add | BinOp::Sub | BinOp::Mul => {
            layout_binary_add_sub_mul(op, lhs, rhs, style, shaper, options, depth)
        }
    }
}

#[inline(never)]
fn layout_binary_div(
    lhs: &Expr,
    rhs: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let numerator = layout_expr_boxed(lhs, style, shaper, options, depth);
    let denominator = layout_expr_boxed(rhs, style, shaper, options, depth);
    fraction_box(numerator, denominator, style)
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn layout_binary_pow(
    op: BinOp,
    lhs: &Expr,
    rhs: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
    let mut base = layout_expr_boxed(lhs, style, shaper, options, depth);
    if needs_parens(lhs, op, Side::Left, options.rich_2d) {
        *base = wrapped_parentheses(*base, style, shaper);
    }
    let script_style = style.script_style();
    let script = layout_expr_boxed(rhs, &script_style, shaper, options, depth);
    superscript_box(base, script, style)
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn layout_binary_add_sub_mul(
    op: BinOp,
    lhs: &Expr,
    rhs: &Expr,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    options: &LayoutOptions<'_>,
    depth: usize,
) -> LayoutBox {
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
        let thin_space = text_box(THIN_SPACE, style.font_size, TextStyle::NORMAL, shaper, None);
        let children = vec![left, thin_space, right];
        return row_box(children, Width::ZERO);
    }
    let glyph = match op {
        BinOp::Add => "+",
        BinOp::Sub => "−",
        BinOp::Mul => "·",
        BinOp::Div | BinOp::Pow => unreachable!("handled above"),
    };
    // Prime draws a heavy multiplication dot; the bold face provides it.
    let weight = if op == BinOp::Mul {
        TextStyle::BOLD
    } else {
        TextStyle::NORMAL
    };
    let operator = text_box(glyph, style.font_size, weight, shaper, None);
    let gap = Width(style.em(style.operator_gap));
    let children = vec![left, operator, right];
    row_box(children, gap)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

#[inline(never)]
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

#[inline(never)]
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

#[inline(never)]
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

#[inline(never)]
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

#[inline(never)]
fn wrapped_parentheses(
    child: LayoutBox,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    delimited_box(child, "(", ")", style, shaper)
}

/// Wrap an already laid-out box in vector-stretchable delimiters that grow to
/// the full height of the enclosed content while preserving its baseline.
#[inline(never)]
fn delimited_box(
    inner: LayoutBox,
    open_glyph: &str,
    close_glyph: &str,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> LayoutBox {
    let metrics = inner.metrics();
    let open = delimiter_box(open_glyph, metrics.height, metrics.baseline, style, shaper);
    let close = delimiter_box(close_glyph, metrics.height, metrics.baseline, style, shaper);
    row_box(vec![open, inner, close], Width::ZERO)
}

#[inline(never)]
fn text_box(
    text: impl Into<Label>,
    font_size: f32,
    style: TextStyle,
    shaper: &dyn TextShaper,
    source: Option<std::ops::Range<usize>>,
) -> LayoutBox {
    LayoutBox::Text(text_run(text.into(), font_size, style, shaper, source))
}

#[inline(never)]
fn text_run(
    text: Label,
    font_size: f32,
    style: TextStyle,
    shaper: &dyn TextShaper,
    source: Option<std::ops::Range<usize>>,
) -> Text {
    let font_size = non_negative(font_size);
    // Labels say what a name means and are never drawn.
    let (visible, label) = NameLabel::split(&text);
    let text = if label.is_some() {
        visible.into()
    } else {
        text
    };
    Text {
        label,
        metrics: normalize_metrics(shaper.measure(&text, font_size, style)),
        text,
        font_size,
        style,
        muted: false,
        rotation_deg: 0.0,
        source,
    }
}

#[inline(never)]
fn row_box(children: Vec<LayoutBox>, gap: Width) -> LayoutBox {
    let gap = Width(non_negative(gap.0));
    let metrics = row_metrics(&children, gap.0);
    LayoutBox::Row(Row {
        metrics,
        children,
        gap,
    })
}

#[inline(never)]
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

#[inline(never)]
fn fraction_box(
    numerator: std::boxed::Box<LayoutBox>,
    denominator: std::boxed::Box<LayoutBox>,
    style: &LayoutStyle,
) -> LayoutBox {
    let numerator_metrics = numerator.metrics();
    let denominator_metrics = denominator.metrics();
    let gap = Height(style.em(style.fraction_gap));
    let rule_thickness = Height(style.em(style.fraction_rule_thickness));
    let padding = Width(style.em(style.fraction_padding));

    let content_width = numerator_metrics.width.0.max(denominator_metrics.width.0);
    let width = content_width + 2.0 * padding.0;
    // The bar sits on the math axis, level with `=` and `+` beside it.
    let baseline =
        numerator_metrics.height.0 + gap.0 + rule_thickness.0 / 2.0 + style.em(MATH_AXIS_HEIGHT_EM);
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
        numerator,
        denominator,
        gap,
        rule_thickness,
        padding,
    })
}

#[inline(never)]
fn superscript_box(
    base: std::boxed::Box<LayoutBox>,
    script: std::boxed::Box<LayoutBox>,
    style: &LayoutStyle,
) -> LayoutBox {
    let base_metrics = base.metrics();
    let script_metrics = script.metrics();
    // Keep the script at the top corner of a tall base such as `(a/b)²`.
    let shift = Height(
        style
            .em(style.script_shift)
            .max(base_metrics.baseline.0 - style.em(SCRIPT_TOP_DROP_EM)),
    );
    // A small horizontal gap keeps the superscript minus in `M⁻¹` and other
    // italic overhangs from colliding with the base glyph.
    let gap = Width(style.em(0.06));

    let ascent = base_metrics
        .baseline
        .0
        .max(shift.0 + script_metrics.baseline.0);
    let script_descent_below = (script_metrics.height.0 - script_metrics.baseline.0) - shift.0;
    let descent = (base_metrics.height.0 - base_metrics.baseline.0)
        .max(script_descent_below)
        .max(0.0);
    let width = base_metrics.width.0 + gap.0 + script_metrics.width.0;

    LayoutBox::Superscript(Superscript {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(ascent + descent),
            Baseline(ascent),
        )),
        base,
        script,
        shift,
        gap,
    })
}

#[inline(never)]
fn subscript_box(
    base: std::boxed::Box<LayoutBox>,
    script: std::boxed::Box<LayoutBox>,
    style: &LayoutStyle,
) -> LayoutBox {
    let base_metrics = base.metrics();
    let script_metrics = script.metrics();
    // Keep the script at the bottom corner of a tall base.
    let shift =
        Height(style.em(style.subscript_shift).max(
            base_metrics.height.0 - base_metrics.baseline.0 - style.em(SCRIPT_BOTTOM_RISE_EM),
        ));
    let gap = Width(style.em(0.04));

    let ascent = base_metrics
        .baseline
        .0
        .max(script_metrics.baseline.0 - shift.0)
        .max(0.0);
    let descent = (base_metrics.height.0 - base_metrics.baseline.0)
        .max(shift.0 + (script_metrics.height.0 - script_metrics.baseline.0))
        .max(0.0);
    let width = base_metrics.width.0 + gap.0 + script_metrics.width.0;

    LayoutBox::Subscript(Subscript {
        metrics: normalize_metrics(Metrics::new(
            Width(width),
            Height(ascent + descent),
            Baseline(ascent),
        )),
        base,
        script,
        shift,
        gap,
    })
}

#[inline(never)]
fn radical_box(
    radicand: std::boxed::Box<LayoutBox>,
    index: Option<std::boxed::Box<LayoutBox>>,
    style: &LayoutStyle,
) -> LayoutBox {
    let radicand_metrics = radicand.metrics();
    let index_metrics = index.as_ref().map(|index| index.metrics());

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
        radicand,
        index,
        rule_thickness,
        clearance,
        sign_width: Width(sign_width),
        gap,
    })
}

#[inline(never)]
fn matrix_box(rows: Vec<Vec<LayoutBox>>, style: &LayoutStyle) -> LayoutBox {
    let column_gap = Width(style.em(style.matrix_column_gap));
    let row_gap = Height(style.em(style.matrix_row_gap));
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);

    if rows.is_empty() || columns == 0 {
        return LayoutBox::Matrix(std::boxed::Box::new(Matrix {
            metrics: Metrics::ZERO,
            rows,
            column_widths: Vec::new(),
            row_heights: Vec::new(),
            row_baselines: Vec::new(),
            column_gap,
            row_gap,
        }));
    }

    let mut column_widths = vec![0.0_f32; columns];
    let mut row_heights = Vec::with_capacity(rows.len());
    let mut row_baselines = Vec::with_capacity(rows.len());

    for row in &rows {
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
    // Lower the text baseline below the grid centre by as much as a typical
    // row's own baseline sits below that row's centre, so the middle of the
    // matrix lines up with the text beside it.
    let axis_drop = row_heights
        .iter()
        .zip(&row_baselines)
        .map(|(height, baseline)| baseline.0 - height.0 / 2.0)
        .sum::<f32>()
        / rows.len() as f32;
    let baseline = total_height / 2.0 + axis_drop.max(0.0);

    LayoutBox::Matrix(std::boxed::Box::new(Matrix {
        metrics: normalize_metrics(Metrics::new(
            Width(total_width),
            Height(total_height),
            Baseline(baseline),
        )),
        rows,
        column_widths: column_widths.into_iter().map(Width).collect(),
        row_heights,
        row_baselines,
        column_gap,
        row_gap,
    }))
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
