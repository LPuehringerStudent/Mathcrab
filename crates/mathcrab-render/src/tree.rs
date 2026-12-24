//! Layout tree node types.
//!
//! A laid-out expression is a [`Box`] tree. Every node stores its own
//! [`Metrics`] (width, height and baseline) and the child boxes plus the
//! spacing parameters needed to paint or hit-test it. See `docs/typesetting.md`
//! for the coordinate conventions and the exact geometry formulas.

use std::fmt;
use std::ops::{Deref, Range};

use mathcrab_core::NameLabel;

use crate::geometry::{Baseline, Height, Metrics, Width};

/// A laid-out math box.
///
/// [`LayoutBox`] is an alias for this type; signatures in this crate use the
/// alias to avoid shadowing [`std::boxed::Box`]. The variants are the public
/// layout tree node types: [`Text`], [`Row`], [`Fraction`], [`Superscript`],
/// [`Subscript`], [`Radical`] and [`Matrix`].
#[derive(Debug, Clone, PartialEq)]
pub enum Box {
    /// A single-line text run: a number, identifier, operator, or delimiter.
    Text(Text),
    /// A horizontal sequence of boxes aligned on a shared baseline.
    Row(Row),
    /// A stacked fraction with a horizontal bar.
    Fraction(Fraction),
    /// A base with a raised script, used for powers.
    Superscript(Superscript),
    /// A base with a lowered script.
    Subscript(Subscript),
    /// A radical sign with an optional index and a radicand.
    Radical(Radical),
    /// A rectangular grid of boxes.
    ///
    /// Boxed because it is by far the largest and one of the rarest nodes.
    Matrix(std::boxed::Box<Matrix>),
    /// An expression with a conjugate overbar or vectorize arrow accent.
    Accent(Accent),
    /// A fraction-style derivative operator followed by its expression.
    Derivative(DerivativeBox),
    /// A tall integral sign with stacked limits and a differential.
    Integral(IntegralBox),
    /// A tall summation/product sign with stacked bounds and a body.
    BigOperator(BigOperatorBox),
    /// A limit operator with its approach condition underneath and body.
    Limit(LimitBox),
    /// A vertical-bar program block with indented steps.
    Program(ProgramBox),
    /// A symbolic evaluation arrow with stacked keywords and optional result.
    Symbolic(SymbolicBox),
}

/// Alias for the root layout tree node.
///
/// `LayoutBox` is the return type of [`crate::layout()`] and the recursive child
/// type inside composite nodes.
pub type LayoutBox = Box;

impl LayoutBox {
    /// Return the bounding metrics of this node.
    pub fn metrics(&self) -> Metrics {
        match self {
            Self::Text(node) => node.metrics,
            Self::Row(node) => node.metrics,
            Self::Fraction(node) => node.metrics,
            Self::Superscript(node) => node.metrics,
            Self::Subscript(node) => node.metrics,
            Self::Radical(node) => node.metrics,
            Self::Matrix(node) => node.metrics,
            Self::Accent(node) => node.metrics,
            Self::Derivative(node) => node.metrics,
            Self::Integral(node) => node.metrics,
            Self::BigOperator(node) => node.metrics,
            Self::Limit(node) => node.metrics,
            Self::Program(node) => node.metrics,
            Self::Symbolic(node) => node.metrics,
        }
    }

    /// Return the width of this node in points.
    pub fn width(&self) -> Width {
        self.metrics().width
    }

    /// Return the height of this node in points.
    pub fn height(&self) -> Height {
        self.metrics().height
    }

    /// Return the baseline position of this node in points from its top edge.
    pub fn baseline(&self) -> Baseline {
        self.metrics().baseline
    }

    /// Return `true` when this node represents an interactive placeholder slot.
    pub fn is_placeholder(&self) -> bool {
        matches!(self, Self::Text(text) if text.is_placeholder())
    }
}

/// Glyph used to represent an interactive placeholder slot in a [`Text`] node.
///
/// Using a dedicated Unicode white vertical rectangle (`U+25AF`) lets
/// [`LayoutBox::Text`] carry placeholder boxes while keeping the [`LayoutBox`]
/// enum 100% compatible with exhaustive downstream matches.
pub const PLACEHOLDER_GLYPH: &str = "▯";

/// Semantic role of a text run in a laid-out math expression.
///
/// Rendering backends can use this classification to apply semantic colors and
/// font faces (for example, upright units vs. italic variables).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextRole {
    /// A mathematical variable or identifier (typically italic).
    Variable,
    /// A numeric literal (upright).
    Number,
    /// A physical unit symbol such as `kg`, `m`, or `°C` (upright).
    Unit,
    /// An operator, delimiter, or punctuation mark (upright).
    #[default]
    Operator,
    /// A function name such as `sin` or `cos` (upright).
    Function,
    /// A language keyword such as `true` or `false` (upright).
    Keyword,
    /// A quoted string literal (upright).
    StringLiteral,
    /// An empty interactive placeholder slot (upright).
    Placeholder,
}

/// Metadata describing an interactive placeholder slot box.
///
/// [`crate::layout_placeholder`] emits a [`LayoutBox::Text`] node using
/// [`PLACEHOLDER_GLYPH`] with these exact dimensions so existing backends that
/// exhaustively match [`LayoutBox`] continue to compile and render cleanly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placeholder {
    /// Bounding metrics of the placeholder slot.
    pub metrics: Metrics,
    /// Optional editor slot identifier associated with this placeholder.
    pub slot_id: Option<usize>,
}

/// Style flags applied to a text run.
///
/// The deterministic shaper ignores these flags for metrics; they are carried
/// on [`Text`] nodes so a GUI adapter can select the matching font face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextStyle {
    /// Draw the run with an italic face.
    pub italic: bool,
    /// Draw the run with a bold face.
    pub bold: bool,
}

impl TextStyle {
    /// Upright, regular-weight text.
    pub const NORMAL: Self = Self {
        italic: false,
        bold: false,
    };

    /// Italic, regular-weight text.
    pub const ITALIC: Self = Self {
        italic: true,
        bold: false,
    };

    /// Upright, bold-weight text.
    pub const BOLD: Self = Self {
        italic: false,
        bold: true,
    };

    /// Italic, bold-weight text.
    pub const BOLD_ITALIC: Self = Self {
        italic: true,
        bold: true,
    };

    /// Select the font style flags for a semantic [`TextRole`].
    ///
    /// Mathcad Prime styles variables as italic, physical units as bold
    /// italic (drawn in dark navy by the painter), keywords as bold upright,
    /// and numbers, operators, functions, strings and placeholders as upright
    /// regular. See `FontConstants.GetDefaultIdLabelFormat` in the Mathcad
    /// Prime 12 reference sources.
    pub const fn for_role(role: TextRole, italic_identifiers: bool) -> Self {
        match role {
            TextRole::Variable => Self {
                italic: italic_identifiers,
                bold: false,
            },
            TextRole::Unit => Self::BOLD_ITALIC,
            TextRole::Keyword => Self::BOLD,
            TextRole::Number
            | TextRole::Operator
            | TextRole::Function
            | TextRole::StringLiteral
            | TextRole::Placeholder => Self::NORMAL,
        }
    }

    /// Style of a name with an explicit label, following Prime's defaults.
    pub const fn for_label(label: NameLabel, italic_identifiers: bool) -> Self {
        match label {
            NameLabel::Variable => Self::for_role(TextRole::Variable, italic_identifiers),
            NameLabel::Unit | NameLabel::Constant => Self::BOLD_ITALIC,
            NameLabel::Function => Self::NORMAL,
            NameLabel::System | NameLabel::Keyword => Self::BOLD,
        }
    }

    /// Infer the semantic [`TextRole`] of a text run from its content and
    /// style flags.
    pub fn infer_role(text: &str, style: Self) -> TextRole {
        Self::infer_role_with(text, style, None)
    }

    /// Infer the semantic [`TextRole`] of a text run, optionally consulting a
    /// unit predicate to tell bold units from other bold runs.
    pub fn infer_role_with(
        text: &str,
        style: Self,
        is_unit: Option<&dyn Fn(&str) -> bool>,
    ) -> TextRole {
        if text == PLACEHOLDER_GLYPH {
            return TextRole::Placeholder;
        }
        if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
            return TextRole::StringLiteral;
        }
        if text == "true" || text == "false" {
            return TextRole::Keyword;
        }
        if is_number_token(text) {
            return TextRole::Number;
        }
        // Units are bold in Mathcad Prime, so a light run is a variable,
        // function or script label even when it is spelled like a unit: `min`
        // the function, or the `T` of a transpose.
        if (style.bold && is_unit.is_some_and(|pred| pred(text))) || text.starts_with('°') {
            return TextRole::Unit;
        }
        if style.italic {
            return TextRole::Variable;
        }
        if text.chars().all(|ch| !ch.is_alphanumeric() && ch != '_') {
            return TextRole::Operator;
        }
        TextRole::Function
    }
}

fn is_number_token(text: &str) -> bool {
    let trimmed = text.strip_prefix('-').unwrap_or(text);
    let Some(first) = trimmed.chars().next() else {
        return false;
    };
    first.is_ascii_digit()
}

/// Text of a run, stored in place when it is short.
///
/// Most runs are operators, digits and names of a few letters, so typesetting
/// rarely allocates for them. Dereferences to [`str`].
#[derive(Clone)]
pub struct Label(Repr);

#[derive(Clone)]
enum Repr {
    Inline { len: u8, bytes: [u8; Label::INLINE] },
    Heap(std::boxed::Box<str>),
}

impl Label {
    /// Longest text in bytes that is stored in place.
    const INLINE: usize = 22;

    /// The text as a string slice.
    pub fn as_str(&self) -> &str {
        match &self.0 {
            // The bytes were copied from a string, so they are valid.
            Repr::Inline { len, bytes } => {
                std::str::from_utf8(&bytes[..usize::from(*len)]).unwrap_or_default()
            }
            Repr::Heap(text) => text,
        }
    }
}

impl From<&str> for Label {
    fn from(text: &str) -> Self {
        if text.len() > Self::INLINE {
            return Self(Repr::Heap(text.into()));
        }
        let mut bytes = [0; Self::INLINE];
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        let len = text.len() as u8;
        Self(Repr::Inline { len, bytes })
    }
}

impl From<String> for Label {
    fn from(text: String) -> Self {
        if text.len() > Self::INLINE {
            Self(Repr::Heap(text.into()))
        } else {
            text.as_str().into()
        }
    }
}

impl From<Label> for String {
    fn from(label: Label) -> Self {
        match label.0 {
            Repr::Heap(text) => text.into(),
            Repr::Inline { .. } => label.as_str().to_string(),
        }
    }
}

impl Deref for Label {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Debug for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

impl PartialEq for Label {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Label {}

impl PartialEq<str> for Label {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Label {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

/// A single-line text run.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// Bounding metrics of the run.
    pub metrics: Metrics,
    /// The text content.
    pub text: Label,
    /// Font size in points used to shape the run.
    pub font_size: f32,
    /// Style flags for the run.
    pub style: TextStyle,
    /// Label the name was given explicitly, for painters that color by it.
    pub label: Option<NameLabel>,
    /// Render the run de-emphasized (60% opacity), as used by Mathcad
    /// Prime's matrix row/column index headings (`VisualMatrixNode`).
    pub muted: bool,
    /// Clockwise rotation of the run in degrees about its box center.
    ///
    /// Zero for normal horizontal math runs. Matrix column indices use
    /// `-90.0` to match Prime's rotated `ColumnHeading` stack.
    pub rotation_deg: f32,
    /// Optional source byte range when the AST carries spans.
    ///
    /// The current core AST has no spans, so the layout engine sets this to
    /// `None`; the field is present for source-mapped editing layers.
    pub source: Option<Range<usize>>,
}

impl Text {
    /// Return `true` when this text run represents an interactive placeholder
    /// slot created by [`crate::layout_placeholder`].
    pub fn is_placeholder(&self) -> bool {
        self.text == PLACEHOLDER_GLYPH
    }

    /// Return the editor slot identifier encoded on a placeholder node, if any.
    pub fn placeholder_slot_id(&self) -> Option<usize> {
        if self.is_placeholder() {
            self.source.as_ref().map(|range| range.start)
        } else {
            None
        }
    }

    /// Infer the semantic [`TextRole`] for this run without a unit predicate.
    pub fn role(&self) -> TextRole {
        TextStyle::infer_role(&self.text, self.style)
    }

    /// Infer the semantic [`TextRole`] for this run using an optional unit
    /// predicate.
    pub fn role_with(&self, is_unit: Option<&dyn Fn(&str) -> bool>) -> TextRole {
        TextStyle::infer_role_with(&self.text, self.style, is_unit)
    }
}

/// A horizontal row of boxes aligned on a common baseline.
///
/// `gap` is inserted between each pair of adjacent children. The row's ascent
/// is the maximum child ascent, its descent is the maximum child descent, and
/// its baseline sits at the ascent.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Bounding metrics of the row.
    pub metrics: Metrics,
    /// Child boxes in left-to-right order.
    pub children: Vec<LayoutBox>,
    /// Horizontal spacing inserted between adjacent children.
    pub gap: Width,
}

/// A stacked fraction with a horizontal bar.
///
/// The numerator and denominator are centered horizontally over each other and
/// the baseline sits at the center of the fraction bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Fraction {
    /// Bounding metrics of the fraction.
    pub metrics: Metrics,
    /// Box above the bar.
    pub numerator: std::boxed::Box<LayoutBox>,
    /// Box below the bar.
    pub denominator: std::boxed::Box<LayoutBox>,
    /// Clearance between each box and the bar.
    pub gap: Height,
    /// Thickness of the fraction bar.
    pub rule_thickness: Height,
    /// Horizontal padding on each side of the widest component.
    pub padding: Width,
}

/// A base box with a raised script, used for powers.
///
/// `shift` is the distance the script baseline is raised above the base
/// baseline.
#[derive(Debug, Clone, PartialEq)]
pub struct Superscript {
    /// Bounding metrics of the base-plus-script box.
    pub metrics: Metrics,
    /// Base box.
    pub base: std::boxed::Box<LayoutBox>,
    /// Raised script box.
    pub script: std::boxed::Box<LayoutBox>,
    /// Upward baseline offset of the script in points.
    pub shift: Height,
    /// Horizontal gap between the base and the raised script, in points.
    pub gap: Width,
}

/// A base box with a lowered script.
///
/// `shift` is the distance the script baseline is lowered below the base
/// baseline. The current AST has no subscript operator, but the node is part
/// of the public layout tree and can be built with
/// [`crate::layout_subscript`].
#[derive(Debug, Clone, PartialEq)]
pub struct Subscript {
    /// Bounding metrics of the base-plus-script box.
    pub metrics: Metrics,
    /// Base box.
    pub base: std::boxed::Box<LayoutBox>,
    /// Lowered script box.
    pub script: std::boxed::Box<LayoutBox>,
    /// Downward baseline offset of the script in points.
    pub shift: Height,
    /// Horizontal gap between the base and the lowered script, in points.
    pub gap: Width,
}

/// A radical sign with a radicand and an optional degree index.
///
/// The overbar and its clearance sit above the radicand. `sign_width` reserves
/// the horizontal space for the radical sign and (when present) the index.
#[derive(Debug, Clone, PartialEq)]
pub struct Radical {
    /// Bounding metrics of the radical.
    pub metrics: Metrics,
    /// Box under the radical bar.
    pub radicand: std::boxed::Box<LayoutBox>,
    /// Optional degree index to the upper left of the radical sign.
    pub index: Option<std::boxed::Box<LayoutBox>>,
    /// Thickness of the top bar.
    pub rule_thickness: Height,
    /// Vertical clearance between the top bar and the radicand.
    pub clearance: Height,
    /// Horizontal space reserved for the sign and any index.
    pub sign_width: Width,
    /// Horizontal gap between the sign and the radicand.
    pub gap: Width,
}

/// A rectangular grid of boxes.
///
/// The current AST has no matrix expression, but the layout tree node is public
/// so future matrix support and callers can lay out grids with
/// [`crate::layout_matrix`].
#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    /// Bounding metrics of the grid.
    pub metrics: Metrics,
    /// Cell boxes in row-major order; rows may be jagged.
    pub rows: Vec<Vec<LayoutBox>>,
    /// Width of each column (the maximum cell width in that column).
    pub column_widths: Vec<Width>,
    /// Height of each row (maximum cell ascent plus maximum cell descent).
    pub row_heights: Vec<Height>,
    /// Baseline offset of each row from the row's top edge.
    pub row_baselines: Vec<Baseline>,
    /// Horizontal spacing between adjacent columns.
    pub column_gap: Width,
    /// Vertical spacing between adjacent rows.
    pub row_gap: Height,
}

/// Accent kind drawn over an expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccentKind {
    /// Complex conjugate overbar (`x̄`).
    Conjugate,
    /// Element-wise vectorize arrow (`→`).
    Vectorize,
}

/// An accent (overbar or arrow) drawn above a child expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Accent {
    /// Bounding metrics of the accented expression.
    pub metrics: Metrics,
    /// Expression under the accent.
    pub child: std::boxed::Box<LayoutBox>,
    /// Accent kind (overbar or vectorize arrow).
    pub kind: AccentKind,
    /// Vertical clearance between the child top and the accent.
    pub clearance: Height,
    /// Stroke thickness of the accent.
    pub rule_thickness: Height,
}

/// A fraction-style derivative or partial derivative operator followed by its
/// body expression.
#[derive(Debug, Clone, PartialEq)]
pub struct DerivativeBox {
    /// Bounding metrics of the operator-plus-body box.
    pub metrics: Metrics,
    /// Derivative numerator (`d` / `d^n` / `∂` / `∂^n`).
    pub numerator: std::boxed::Box<LayoutBox>,
    /// Derivative denominator (`dx` / `dx^n` / `∂x` / `∂x^n`).
    pub denominator: std::boxed::Box<LayoutBox>,
    /// Differentiated expression to the right of the operator.
    pub body: std::boxed::Box<LayoutBox>,
    /// Clearance on each side of the fraction bar.
    pub gap: Height,
    /// Thickness of the fraction bar.
    pub rule_thickness: Height,
    /// Horizontal padding around the numerator/denominator.
    pub padding: Width,
    /// Horizontal gap between the derivative operator and its body.
    pub body_gap: Width,
}

/// A tall integral sign with upper/lower limits, integrand and differential.
#[derive(Debug, Clone, PartialEq)]
pub struct IntegralBox {
    /// Bounding metrics of the integral expression.
    pub metrics: Metrics,
    /// Tall integral glyph.
    pub symbol: std::boxed::Box<LayoutBox>,
    /// Upper integration limit stacked above the integral sign.
    pub upper: Option<std::boxed::Box<LayoutBox>>,
    /// Lower integration limit stacked below the integral sign.
    pub lower: Option<std::boxed::Box<LayoutBox>>,
    /// Integrand expression to the right of the integral sign.
    pub integrand: std::boxed::Box<LayoutBox>,
    /// Differential suffix (`dx`).
    pub differential: std::boxed::Box<LayoutBox>,
    /// Vertical gap between a limit and the integral sign.
    pub limit_gap: Height,
    /// Horizontal gap between the limit column and the integrand.
    pub gap: Width,
    /// Horizontal gap between the integrand and the differential.
    pub differential_gap: Width,
}

/// A tall summation or product sign with stacked bounds above/below and body.
#[derive(Debug, Clone, PartialEq)]
pub struct BigOperatorBox {
    /// Bounding metrics of the big-operator expression.
    pub metrics: Metrics,
    /// Large operator glyph (`∑` or `∏`).
    pub symbol: std::boxed::Box<LayoutBox>,
    /// Upper bound stacked above the symbol.
    pub upper: Option<std::boxed::Box<LayoutBox>>,
    /// Lower bound stacked below the symbol.
    pub lower: Option<std::boxed::Box<LayoutBox>>,
    /// Summand/product body to the right of the symbol column.
    pub body: std::boxed::Box<LayoutBox>,
    /// Vertical gap between a bound and the symbol.
    pub limit_gap: Height,
    /// Horizontal gap between the symbol column and the body.
    pub gap: Width,
}

/// A limit operator with its approach condition underneath and body to right.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitBox {
    /// Bounding metrics of the limit expression.
    pub metrics: Metrics,
    /// `lim` label.
    pub label: std::boxed::Box<LayoutBox>,
    /// Approach condition (`x → a` / `x → a⁺`) below the label.
    pub condition: std::boxed::Box<LayoutBox>,
    /// Expression whose limit is taken, to the right.
    pub body: std::boxed::Box<LayoutBox>,
    /// Vertical gap between label and condition.
    pub under_gap: Height,
    /// Horizontal gap between the limit operator and body.
    pub gap: Width,
}

/// One indented line inside a program block.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramLine {
    /// Indentation level (0 for top-level steps, 1+ inside control bodies).
    pub indent: usize,
    /// Laid-out content of the line (keywords, assignment, or expression).
    pub content: std::boxed::Box<LayoutBox>,
}

/// A vertical-bar program block with indented steps.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramBox {
    /// Bounding metrics of the program block.
    pub metrics: Metrics,
    /// Program lines in source order.
    pub lines: Vec<ProgramLine>,
    /// Vertical gap between consecutive lines.
    pub line_gap: Height,
    /// Horizontal indentation per nesting level.
    pub indent_width: Width,
    /// Width of the vertical left bar.
    pub bar_width: Width,
    /// Horizontal gap between the vertical bar and line content.
    pub bar_gap: Width,
    /// Vertical padding above the first and below the last line.
    pub padding: Height,
}

/// A symbolic evaluation box: optional left expression, keyword stack above
/// the arrow, arrow glyph, and optional result.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolicBox {
    /// Bounding metrics of the symbolic evaluation.
    pub metrics: Metrics,
    /// Left-hand expression (omitted when `hide_lhs` is set).
    pub lhs: Option<std::boxed::Box<LayoutBox>>,
    /// Stacked keyword/modifier boxes above the arrow.
    pub keywords: Vec<LayoutBox>,
    /// Right-arrow glyph box.
    pub arrow: std::boxed::Box<LayoutBox>,
    /// Optional symbolic result to the right of the arrow.
    pub result: Option<std::boxed::Box<LayoutBox>>,
    /// Vertical gap between stacked keywords and between stack and arrow.
    pub keyword_gap: Height,
    /// Horizontal gap around the arrow column.
    pub gap: Width,
    /// Whether the left-hand expression is hidden.
    pub hide_lhs: bool,
    /// Whether the keyword stack is hidden.
    pub hide_keywords: bool,
}
