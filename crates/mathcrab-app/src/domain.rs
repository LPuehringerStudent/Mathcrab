//! Pure document model, `.mcrab` loading and reading-order evaluation.
//!
//! Nothing in this module depends on egui or any windowing system. A
//! [`Document`] wraps `mathcrab_document::Worksheet` and derived region
//! presentation data is rebuilt by [`evaluate_worksheet`].

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use mathcrab_core::{EvalError, Expr, FormatOptions, Statement, Value, format_value};
use mathcrab_document::{McrabError, Page, Position, RegionKind, Worksheet, read_mcrab_path};
use mathcrab_render::{LayoutBox, LayoutStyle, layout, to_text};

use crate::dependency::RegionId;
use crate::recalc::{IncrementalEngine, RegionEvaluation, RegionSpec, RegionState, full_recompute};
use crate::render_bridge::{Point, Rect, text_width_estimate};
use crate::session::{EditorSession, ParseDiagnostic, ParseState};

/// Base font size for laid-out math regions, in points.
pub const MATH_FONT_SIZE: f32 = 12.0;

/// Base font size for text regions, in points.
pub const TEXT_FONT_SIZE: f32 = 12.0;

/// Line height for wrapped text regions, in points.
pub const TEXT_LINE_HEIGHT: f32 = 16.0;

/// Font size used for inline evaluation results, in points.
pub const RESULT_FONT_SIZE: f32 = 10.0;

/// Line height reserved for an inline result or error, in points.
pub const RESULT_LINE_HEIGHT: f32 = 13.0;

/// Font size used for the active editor source line, in points.
pub const SOURCE_FONT_SIZE: f32 = 10.0;

/// Line height reserved for the active editor source line, in points.
pub const SOURCE_LINE_HEIGHT: f32 = 13.0;

/// Padding around a region's content, in points.
pub const REGION_PADDING: f32 = 4.0;

/// Default text-region wrap width when the document carries no explicit size.
pub const DEFAULT_TEXT_WIDTH: f32 = 360.0;

/// Default vertical gap between pages in worksheet coordinates, in points.
pub const PAGE_GAP: f32 = 24.0;

/// Error loading a `.mcrab` document, retaining the attempted path.
#[derive(Debug)]
pub struct DocumentError {
    /// Path that was opened.
    pub path: PathBuf,
    /// Underlying document format or I/O error.
    pub source: McrabError,
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.source)
    }
}

impl std::error::Error for DocumentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// An open worksheet document and its transient edit metadata.
#[derive(Debug, Clone)]
pub struct Document {
    /// Source path, or `None` for a new unsaved document.
    pub path: Option<PathBuf>,
    /// Persistent worksheet model.
    pub worksheet: Worksheet,
    /// Whether the document has unsaved changes.
    pub dirty: bool,
}

impl Document {
    /// Create a blank single-page worksheet.
    pub fn new_blank() -> Self {
        Self {
            path: None,
            worksheet: Worksheet::new("Untitled"),
            dirty: false,
        }
    }

    /// Wrap an existing worksheet as an unsaved clean document.
    pub fn from_worksheet(worksheet: Worksheet) -> Self {
        Self {
            path: None,
            worksheet,
            dirty: false,
        }
    }

    /// Display name for the document: file name, title, or `Untitled`.
    pub fn display_name(&self) -> String {
        if let Some(path) = &self.path
            && let Some(name) = path.file_name()
        {
            let name = name.to_string_lossy();
            if !name.is_empty() {
                return name.into_owned();
            }
        }
        let title = self.worksheet.title.trim();
        if title.is_empty() {
            "Untitled".to_string()
        } else {
            title.to_string()
        }
    }

    /// Window title including the unsaved-changes marker when dirty.
    pub fn window_title(&self) -> String {
        let marker = if self.dirty { " *" } else { "" };
        format!("{}{marker} - Mathcrab", self.display_name())
    }

    /// Mark the document dirty.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }
}

/// Load and validate a `.mcrab` file into a clean [`Document`].
///
/// Missing, unreadable and malformed files return a [`DocumentError`] with no
/// partially populated document.
pub fn load_document(path: impl AsRef<Path>) -> Result<Document, DocumentError> {
    let path = path.as_ref();
    match read_mcrab_path(path) {
        Ok(worksheet) => Ok(Document {
            path: Some(path.to_path_buf()),
            worksheet,
            dirty: false,
        }),
        Err(source) => Err(DocumentError {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Result of evaluating one math region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalOutcome {
    /// A successfully formatted value.
    Value(String),
    /// An evaluation error diagnostic.
    Error(String),
    /// A previous result retained while current source has a parse error or
    /// while recalculation is pending/stale.
    Stale {
        /// Last formatted value or error text.
        text: String,
        /// Whether the retained text was an error.
        was_error: bool,
    },
    /// Recalculation is queued/in flight and no previous result exists.
    Pending,
}

impl EvalOutcome {
    /// Text rendered beside the region.
    pub fn text(&self) -> &str {
        match self {
            Self::Value(text) | Self::Error(text) | Self::Stale { text, .. } => text,
            Self::Pending => "pending",
        }
    }

    /// True when the outcome is an active evaluation error.
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    /// True when the outcome is a stale previous result.
    pub fn is_stale(&self) -> bool {
        matches!(self, Self::Stale { .. })
    }

    /// True when recalculation is pending with no prior result.
    pub fn is_pending(&self) -> bool {
        matches!(self, Self::Pending)
    }

    /// Whether the retained stale text originally came from an error.
    pub fn stale_was_error(&self) -> bool {
        matches!(
            self,
            Self::Stale {
                was_error: true,
                ..
            }
        )
    }

    /// Inline display text including a leading `=` for current values or a
    /// `stale:` marker for retained results.
    pub fn display_text(&self) -> String {
        match self {
            Self::Value(text) => format!("= {text}"),
            Self::Error(text) => text.clone(),
            Self::Stale { text, .. } => format!("stale: {text}"),
            Self::Pending => "pending".to_string(),
        }
    }

    fn into_stale(self) -> Self {
        match self {
            Self::Value(text) => Self::Stale {
                text,
                was_error: false,
            },
            Self::Error(text) => Self::Stale {
                text,
                was_error: true,
            },
            stale @ Self::Stale { .. } => stale,
            Self::Pending => Self::Pending,
        }
    }
}

/// Vertical positions of optional lines below a math layout, in points
/// relative to the region's content origin.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MathLineLayout {
    /// Y offset of the active linear source line, when editing.
    pub source_y: Option<f32>,
    /// Y offset of the inline parse diagnostic, when invalid.
    pub diagnostic_y: Option<f32>,
    /// Y offset of the evaluation result/error line, when present.
    pub result_y: Option<f32>,
    /// Combined height of layout plus optional lines.
    pub total_height: f32,
}

/// Compute vertical positions for a math region's optional lines.
///
/// When not editing and with no diagnostic the result line stays at the M1
/// position (`layout_height + 2.0`).
pub fn math_line_layout(
    layout_height: f32,
    editing: bool,
    has_parse_error: bool,
    has_outcome: bool,
) -> MathLineLayout {
    let mut y = finite_non_negative(layout_height);
    let source_y = if editing {
        let at = y + 2.0;
        y = at + SOURCE_LINE_HEIGHT;
        Some(at)
    } else {
        None
    };
    let diagnostic_y = if has_parse_error {
        let at = y + 2.0;
        y = at + RESULT_LINE_HEIGHT;
        Some(at)
    } else {
        None
    };
    let result_y = if has_outcome {
        let at = y + 2.0;
        y = at + RESULT_LINE_HEIGHT;
        Some(at)
    } else {
        None
    };
    MathLineLayout {
        source_y,
        diagnostic_y,
        result_y,
        total_height: y,
    }
}

/// Definition head and laid-out expression body for a math region.
#[derive(Debug, Clone, PartialEq)]
pub struct MathLayout {
    /// Optional linear prefix such as `F := ` or `f(x) := `.
    pub head: Option<String>,
    /// Structured layout tree for the definition body or evaluated expression.
    pub body: LayoutBox,
}

impl MathLayout {
    /// Width of the head plus body in points.
    pub fn content_width(&self, style: &LayoutStyle) -> f32 {
        let head_width = self
            .head
            .as_deref()
            .map_or(0.0, |head| text_width_estimate(head, style.font_size));
        head_width + finite_non_negative(self.body.metrics().width.0)
    }

    /// Height of the body box in points.
    pub fn content_height(&self) -> f32 {
        finite_non_negative(self.body.metrics().height.0)
    }
}

/// Region kind as prepared for display.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum RegionDisplayKind {
    /// A math region with linear source, structured layout and optional result.
    Math {
        /// Linear source text for labels and fallback display.
        source: String,
        /// Structured layout data.
        layout: MathLayout,
        /// Evaluation result, error, stale or pending state; absent for
        /// successful definitions and empty regions.
        outcome: Option<EvalOutcome>,
        /// Inline parser diagnostic when source is currently invalid.
        parse_error: Option<ParseDiagnostic>,
        /// Whether this math region is currently in edit mode.
        editing: bool,
        /// M3 evaluation lifecycle state attached to the region.
        eval_state: RegionState,
    },
    /// A plain text region (plain multiline text; no inline math yet).
    Text {
        /// Exact text content including newlines.
        text: String,
        /// Whether this text region is currently in edit mode.
        editing: bool,
    },
}

/// One positioned region prepared for the page canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionDisplay {
    /// Stable document region id.
    pub id: u64,
    /// Zero-based page index.
    pub page: usize,
    /// Position within the page, in points from the page's top-left.
    pub pos: Position,
    /// Computed bounding size of the region (including padding) in points.
    pub bounds: Size,
    /// Displayable content.
    pub kind: RegionDisplayKind,
}

/// Width and height of a region's bounding box, in points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    /// Bounding width in points.
    pub width: f32,
    /// Bounding height in points.
    pub height: f32,
}

impl RegionDisplay {
    /// Accessible label containing the region kind, linear content and result.
    pub fn accessible_label(&self) -> String {
        match &self.kind {
            RegionDisplayKind::Math {
                source,
                outcome,
                parse_error,
                eval_state,
                ..
            } => {
                let mut label = if source.trim().is_empty() {
                    format!("Math region {}: (empty math region)", self.id)
                } else {
                    format!("Math region {}: {}", self.id, source)
                };
                if let Some(diagnostic) = parse_error {
                    label.push_str(&format!(" [{diagnostic}]"));
                }
                if let Some(outcome) = outcome {
                    match outcome {
                        EvalOutcome::Stale { text, .. } => {
                            label.push_str(&format!(" (stale: {text})"));
                        }
                        EvalOutcome::Pending => {
                            label.push_str(" (pending)");
                        }
                        EvalOutcome::Value(_) | EvalOutcome::Error(_) => {
                            label.push_str(&format!(" = {}", outcome.text()));
                        }
                    }
                }
                if *eval_state == RegionState::Stale
                    && !outcome.as_ref().is_some_and(EvalOutcome::is_stale)
                {
                    label.push_str(" (stale)");
                } else if *eval_state == RegionState::Pending
                    && !outcome.as_ref().is_some_and(EvalOutcome::is_pending)
                {
                    label.push_str(" (pending)");
                } else if *eval_state == RegionState::Error
                    && parse_error.is_none()
                    && !outcome.as_ref().is_some_and(EvalOutcome::is_error)
                {
                    label.push_str(" (error)");
                }
                label
            }
            RegionDisplayKind::Text { text, .. } => {
                if text.trim().is_empty() {
                    format!("Text region {}: (empty text region)", self.id)
                } else {
                    format!("Text region {}: {}", self.id, text)
                }
            }
        }
    }

    /// M3 evaluation lifecycle state for math regions.
    pub fn eval_state(&self) -> RegionState {
        match &self.kind {
            RegionDisplayKind::Math { eval_state, .. } => *eval_state,
            RegionDisplayKind::Text { .. } => RegionState::Empty,
        }
    }

    /// Region-local bounding rectangle.
    pub fn local_rect(&self) -> Rect {
        Rect::new(0.0, 0.0, self.bounds.width, self.bounds.height)
    }

    /// Whether a page-local point lies in this region's bounds.
    pub fn contains_page_point(&self, point: Point) -> bool {
        let bounds = self.local_rect();
        let local = Point {
            x: point.x - self.pos.x,
            y: point.y - self.pos.y,
        };
        bounds.contains(local)
    }
}

/// Geometry of one page within the vertically stacked worksheet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageLayout {
    /// Zero-based page index.
    pub index: usize,
    /// Page origin in stacked worksheet coordinates, in points.
    pub origin: Point,
    /// Page width in points.
    pub width: f32,
    /// Page height in points.
    pub height: f32,
}

impl PageLayout {
    /// Page rectangle in stacked worksheet coordinates.
    pub fn rect(&self) -> Rect {
        Rect::new(self.origin.x, self.origin.y, self.width, self.height)
    }
}

/// Compute stacked page origins in document order.
pub fn page_layouts(pages: &[Page]) -> Vec<PageLayout> {
    let mut layouts = Vec::with_capacity(pages.len());
    let mut y = 0.0_f32;
    for (index, page) in pages.iter().enumerate() {
        let width = finite_positive(page.width);
        let height = finite_positive(page.height);
        layouts.push(PageLayout {
            index,
            origin: Point { x: 0.0, y },
            width,
            height,
        });
        y += height + PAGE_GAP;
    }
    layouts
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

fn finite_non_negative(value: f32) -> f32 {
    finite_or_zero(value).max(0.0)
}

fn finite_positive(value: f32) -> f32 {
    let value = finite_or_zero(value);
    if value > 0.0 { value } else { 0.0 }
}

fn layout_style() -> LayoutStyle {
    LayoutStyle::new(MATH_FONT_SIZE)
}

fn math_layout(statement: &Statement) -> MathLayout {
    let style = layout_style();
    let (head, body) = match statement {
        Statement::Define { name, expr } => (Some(format!("{name} := ")), layout(expr, &style)),
        Statement::DefineFunction { name, params, body } => (
            Some(format!("{name}({}) := ", params.join(", "))),
            layout(body, &style),
        ),
        Statement::Evaluate(expr) => (None, layout(expr, &style)),
    };
    MathLayout { head, body }
}

fn format_options(worksheet: &Worksheet) -> FormatOptions {
    FormatOptions {
        significant_digits: worksheet.settings.precision.clamp(1, 15),
        show_units: worksheet.settings.show_units,
        ..FormatOptions::default()
    }
}

fn base_outcome(
    shows_result: bool,
    result: &Result<Value, EvalError>,
    opts: &FormatOptions,
) -> Option<EvalOutcome> {
    match result {
        Ok(value) => match value {
            Value::Error(error) => Some(EvalOutcome::Error(format!("error: {error}"))),
            Value::Undefined => Some(EvalOutcome::Value("undefined".to_string())),
            _ if shows_result => Some(EvalOutcome::Value(format_value(value, opts))),
            _ => None,
        },
        Err(error) => Some(EvalOutcome::Error(format!("error: {error}"))),
    }
}

fn outcome_from_evaluation(
    shows_result: bool,
    evaluation: Option<&RegionEvaluation>,
    opts: &FormatOptions,
) -> Option<EvalOutcome> {
    let evaluation = evaluation?;
    match evaluation.state {
        RegionState::Empty | RegionState::NotRun => None,
        RegionState::Pending => match &evaluation.result {
            Some(result) => base_outcome(shows_result, result, opts).map(EvalOutcome::into_stale),
            None => Some(EvalOutcome::Pending),
        },
        RegionState::Stale => evaluation
            .result
            .as_ref()
            .and_then(|result| base_outcome(shows_result, result, opts))
            .map(EvalOutcome::into_stale),
        RegionState::Ok => evaluation
            .result
            .as_ref()
            .and_then(|result| base_outcome(shows_result, result, opts)),
        RegionState::Error => evaluation
            .result
            .as_ref()
            .and_then(|result| base_outcome(shows_result, result, opts)),
    }
}

fn text_region_width(
    worksheet: &Worksheet,
    region_id: u64,
    region_page: usize,
    pos: Position,
) -> f32 {
    if let Some(size) = worksheet.region_size(region_id) {
        let width = finite_positive(size.width);
        if width > 0.0 {
            return width;
        }
    }
    let page_width = worksheet
        .pages
        .get(region_page)
        .map_or(612.0, |page| finite_positive(page.width));
    (page_width - finite_non_negative(pos.x) - 72.0).clamp(120.0, DEFAULT_TEXT_WIDTH)
}

fn wrapped_line_count(text: &str, width: f32, font_size: f32) -> usize {
    crate::text_layout::wrap_text(text, finite_positive(width).max(1.0), font_size)
        .len()
        .max(1)
}

fn placeholder_math_layout() -> MathLayout {
    let style = layout_style();
    let body = layout(&Expr::Ident("type math…".into()), &style);
    MathLayout { head: None, body }
}

fn math_region_size(
    layout: &MathLayout,
    source: &str,
    outcome: Option<&EvalOutcome>,
    parse_error: Option<&ParseDiagnostic>,
    editing: bool,
    style: &LayoutStyle,
    explicit_size: Option<mathcrab_document::Size>,
) -> Size {
    let mut width = layout.content_width(style);
    if editing {
        width = width.max(text_width_estimate(source, SOURCE_FONT_SIZE));
    }
    if let Some(diagnostic) = parse_error {
        width = width.max(text_width_estimate(
            &diagnostic.to_string(),
            RESULT_FONT_SIZE,
        ));
    }
    if let Some(outcome) = outcome {
        width = width.max(text_width_estimate(
            &outcome.display_text(),
            RESULT_FONT_SIZE,
        ));
    }
    let lines = math_line_layout(
        layout.content_height(),
        editing,
        parse_error.is_some(),
        outcome.is_some(),
    );
    let explicit_width = explicit_size.map_or(0.0, |size| finite_positive(size.width));
    let explicit_height = explicit_size.map_or(0.0, |size| finite_positive(size.height));
    Size {
        width: (width.max(explicit_width) + 2.0 * REGION_PADDING).max(24.0),
        height: (lines.total_height.max(explicit_height) + 2.0 * REGION_PADDING).max(20.0),
    }
}

/// Build normalized engine specs from a worksheet in reading order.
///
/// When an [`EditorSession`] is supplied, its live linear sources and parse
/// states take precedence over the persisted worksheet AST. Parse-invalid
/// sources retain the session's last valid statement as effective AST while
/// marking the spec stale; empty math sources produce no statement.
pub fn region_specs(worksheet: &Worksheet, editor: Option<&EditorSession>) -> Vec<RegionSpec> {
    let mut specs = Vec::with_capacity(worksheet.regions().len());
    for region in worksheet.in_reading_order() {
        match &region.kind {
            RegionKind::Math(statement) => {
                let spec = if let Some(editor) = editor
                    && let Some(parse_state) = editor.region_parse_state(region.id)
                {
                    let source = editor.region_source(region.id).unwrap_or_default();
                    match parse_state {
                        ParseState::Empty => RegionSpec::empty_math(region.id, source),
                        ParseState::Valid(parsed) => {
                            RegionSpec::math(region.id, source, parsed.clone())
                        }
                        ParseState::Invalid(_) => RegionSpec::invalid_math(
                            region.id,
                            source,
                            editor.region_last_valid_statement(region.id).cloned(),
                        ),
                    }
                } else {
                    RegionSpec::math(region.id, to_text(statement), statement.clone())
                };
                specs.push(spec);
            }
            RegionKind::Text(text) => {
                let source = editor
                    .and_then(|editor| editor.region_text_source(region.id))
                    .unwrap_or(text)
                    .to_string();
                specs.push(RegionSpec::text(region.id, source));
            }
        }
    }
    specs
}

/// Evaluate all regions of a worksheet in reading order and build display data.
///
/// Definitions and evaluated expressions share one `mathcrab_core::Environment`
/// in reading order (top-to-bottom, then left-to-right), preserving existing
/// worksheet semantics. Parse/evaluation failures attach to the affected
/// region only and never abort the pass.
pub fn evaluate_worksheet(worksheet: &Worksheet) -> Vec<RegionDisplay> {
    let specs = region_specs(worksheet, None);
    let evaluations = full_recompute(&specs);
    evaluate_worksheet_with_evaluations(worksheet, None, &evaluations)
}

/// Evaluate a worksheet using an [`EditorSession`]'s live math sources.
///
/// Valid edited source replaces the worksheet AST for that region. Invalid
/// source attaches an inline diagnostic, keeps the last valid layout, and
/// marks the previous evaluation result stale instead of presenting it as
/// current. Empty math source is a valid placeholder and evaluates nothing.
pub fn evaluate_worksheet_with_editor(
    worksheet: &Worksheet,
    editor: &EditorSession,
) -> Vec<RegionDisplay> {
    let specs = region_specs(worksheet, Some(editor));
    let evaluations = full_recompute(&specs);
    evaluate_worksheet_with_evaluations(worksheet, Some(editor), &evaluations)
}

/// Sync a persistent [`IncrementalEngine`] against the worksheet/editor and
/// build display data from its cached evaluations.
pub fn evaluate_worksheet_with_engine(
    worksheet: &Worksheet,
    editor: &EditorSession,
    engine: &mut IncrementalEngine,
) -> Vec<RegionDisplay> {
    let specs = region_specs(worksheet, Some(editor));
    engine.sync(&specs);
    let evaluations = engine.evaluations_snapshot();
    evaluate_worksheet_with_evaluations(worksheet, Some(editor), &evaluations)
}

/// Build display data from precomputed engine evaluations.
///
/// Missing region evaluations are treated as `NotRun`; no evaluation is
/// performed here, so callers can render staged pending/stale states.
pub fn evaluate_worksheet_with_evaluations(
    worksheet: &Worksheet,
    editor: Option<&EditorSession>,
    evaluations: &BTreeMap<RegionId, RegionEvaluation>,
) -> Vec<RegionDisplay> {
    let style = layout_style();
    let opts = format_options(worksheet);

    let mut displays = Vec::with_capacity(worksheet.regions().len());
    for region in worksheet.regions() {
        let page = worksheet.region_page(region.id).unwrap_or(0);
        match &region.kind {
            RegionKind::Math(statement) => {
                let evaluation = evaluations.get(&region.id);
                let eval_state = evaluation.map_or(RegionState::NotRun, |item| item.state);
                let (source, layout, parse_error, editing, shows_result) =
                    if let Some(editor) = editor {
                        let source = editor
                            .region_source(region.id)
                            .map(str::to_string)
                            .unwrap_or_else(|| to_text(statement));
                        let parse_state = editor.region_parse_state(region.id);
                        let parse_error = parse_state.and_then(ParseState::diagnostic).cloned();
                        let editing = editor.active_region() == Some(region.id);
                        let shows_result = match parse_state {
                            Some(ParseState::Empty) => false,
                            Some(ParseState::Valid(parsed)) => {
                                matches!(parsed, Statement::Evaluate(_))
                            }
                            Some(ParseState::Invalid(_)) => matches!(
                                editor.region_last_valid_statement(region.id),
                                Some(Statement::Evaluate(_))
                            ),
                            None => matches!(statement, Statement::Evaluate(_)),
                        };
                        let layout = match parse_state {
                            Some(ParseState::Empty) => placeholder_math_layout(),
                            Some(ParseState::Valid(parsed)) => math_layout(parsed),
                            Some(ParseState::Invalid(_)) => {
                                let last = editor
                                    .region_last_valid_statement(region.id)
                                    .unwrap_or(statement);
                                math_layout(last)
                            }
                            None => math_layout(statement),
                        };
                        (source, layout, parse_error, editing, shows_result)
                    } else {
                        let source = to_text(statement);
                        let layout = math_layout(statement);
                        (
                            source,
                            layout,
                            None,
                            false,
                            matches!(statement, Statement::Evaluate(_)),
                        )
                    };
                let outcome = outcome_from_evaluation(shows_result, evaluation, &opts);
                let bounds = math_region_size(
                    &layout,
                    &source,
                    outcome.as_ref(),
                    parse_error.as_ref(),
                    editing,
                    &style,
                    worksheet.region_size(region.id),
                );
                displays.push(RegionDisplay {
                    id: region.id,
                    page,
                    pos: region.pos,
                    bounds,
                    kind: RegionDisplayKind::Math {
                        source,
                        layout,
                        outcome,
                        parse_error,
                        editing,
                        eval_state,
                    },
                });
            }
            RegionKind::Text(text) => {
                let display_text = editor
                    .and_then(|editor| editor.region_text_source(region.id))
                    .unwrap_or(text)
                    .to_string();
                let editing =
                    editor.is_some_and(|editor| editor.active_region() == Some(region.id));
                let width = text_region_width(worksheet, region.id, page, region.pos);
                let explicit = worksheet.region_size(region.id);
                let content_width = explicit.map_or(width, |size| finite_positive(size.width));
                let lines = wrapped_line_count(&display_text, content_width, TEXT_FONT_SIZE);
                let content_height = lines as f32 * TEXT_LINE_HEIGHT;
                let explicit_height = explicit.map_or(0.0, |size| finite_positive(size.height));
                let bounds = Size {
                    width: (width + 2.0 * REGION_PADDING).max(24.0),
                    height: (content_height.max(explicit_height) + 2.0 * REGION_PADDING).max(20.0),
                };
                displays.push(RegionDisplay {
                    id: region.id,
                    page,
                    pos: region.pos,
                    bounds,
                    kind: RegionDisplayKind::Text {
                        text: display_text,
                        editing,
                    },
                });
            }
        }
    }
    displays
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_document::{Position, RegionKind, Worksheet};
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

    fn temp_path(label: &str) -> PathBuf {
        let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "mathcrab-app-domain-{}-{label}-{id}.mcrab",
            std::process::id()
        ))
    }

    fn sample_worksheet() -> Worksheet {
        use mathcrab_core::{BinOp, Expr, Statement};
        let mut ws = Worksheet::new("Sample");
        ws.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::Math(Statement::Define {
                name: "L".into(),
                expr: Expr::Number(4.0),
            }),
        );
        ws.add(
            Position { x: 72.0, y: 116.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Ident("L".into())),
                rhs: Box::new(Expr::Number(2.0)),
            })),
        );
        ws.add(
            Position { x: 72.0, y: 180.0 },
            RegionKind::Text("Hello\nworksheet".into()),
        );
        ws
    }

    #[test]
    fn evaluates_in_reading_order_and_formats_fraction_result() {
        let ws = sample_worksheet();
        let regions = evaluate_worksheet(&ws);
        // Display order follows insertion order.
        assert_eq!(regions.len(), 3);
        let RegionDisplayKind::Math {
            source,
            outcome: Some(outcome),
            ..
        } = &regions[1].kind
        else {
            panic!("expected evaluated math region");
        };
        assert!(source.contains('/'));
        assert_eq!(outcome, &EvalOutcome::Value("2".to_string()));
        assert!(!outcome.is_error());
        assert!(regions[1].accessible_label().contains("2"));
        // Definition has no result shown.
        let RegionDisplayKind::Math { outcome, .. } = &regions[0].kind else {
            panic!("expected math region");
        };
        assert!(outcome.is_none());
        assert!(regions[2].accessible_label().contains("Hello"));
    }

    #[test]
    fn missing_variable_is_a_region_error_not_a_panic() {
        use mathcrab_core::{Expr, Statement};
        let mut ws = Worksheet::new("Bad");
        ws.add(
            Position::default(),
            RegionKind::Math(Statement::Evaluate(Expr::Ident("nope".into()))),
        );
        let regions = evaluate_worksheet(&ws);
        let RegionDisplayKind::Math {
            outcome: Some(outcome),
            ..
        } = &regions[0].kind
        else {
            panic!("expected error outcome");
        };
        assert!(outcome.is_error());
        assert!(outcome.text().contains("error"));
    }

    #[test]
    fn malformed_file_and_missing_file_return_errors() {
        let path = temp_path("bad");
        fs::write(&path, b"{\"format\":\"wrong\"}").unwrap();
        let err = load_document(&path).unwrap_err();
        assert!(err.to_string().contains("unsupported .mcrab format"));
        fs::remove_file(&path).unwrap();

        let missing = temp_path("missing");
        let err = load_document(&missing).unwrap_err();
        assert!(!err.to_string().is_empty());
    }

    #[test]
    fn loads_valid_mcrab_document_and_title_updates() {
        use mathcrab_document::to_mcrab_string;
        let ws = sample_worksheet();
        let path = temp_path("good");
        fs::write(&path, to_mcrab_string(&ws).unwrap()).unwrap();
        let mut doc = load_document(&path).unwrap();
        assert!(!doc.dirty);
        assert!(doc.window_title().contains("good"));
        assert!(doc.window_title().ends_with("- Mathcrab"));
        doc.mark_dirty();
        assert!(doc.window_title().contains(" *"));
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn text_region_bounds_grow_with_lines() {
        let mut ws = Worksheet::new("Text");
        ws.add(
            Position { x: 20.0, y: 20.0 },
            RegionKind::Text("a\nb\nc".into()),
        );
        let regions = evaluate_worksheet(&ws);
        assert!(regions[0].bounds.height > 3.0 * TEXT_LINE_HEIGHT);
        assert!(regions[0].contains_page_point(Point { x: 25.0, y: 25.0 }));
    }

    #[test]
    fn editor_evaluation_handles_empty_invalid_and_malformed_sources() {
        use crate::editor::Selection;
        use crate::session::EditorSession;

        let mut ws = Worksheet::new("Editor");
        let id = ws.add(
            Position { x: 20.0, y: 20.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Number(7.0))),
        );
        let mut editor = EditorSession::from_worksheet(&ws);
        assert!(editor.open_region(&ws, id));

        // Empty source is a valid focused placeholder with no error.
        assert!(editor.select_all());
        assert!(editor.backspace());
        let regions = evaluate_worksheet_with_editor(&ws, &editor);
        let RegionDisplayKind::Math {
            source,
            parse_error,
            outcome,
            editing,
            ..
        } = &regions[0].kind
        else {
            panic!("expected math region");
        };
        assert_eq!(source, "");
        assert!(*editing);
        assert!(parse_error.is_none());
        assert!(outcome.is_none());
        assert!(regions[0].accessible_label().contains("empty math region"));

        let malformed = [
            " ",
            "(",
            ")",
            "1 +",
            "1 +* /",
            "\"unterminated",
            "f(x) :=",
            "x := @",
            "α + 🙂",
            &"(".repeat(64),
            &format!("{}{}", "1 + ".repeat(128), "("),
        ];
        for source in malformed {
            let _ = editor.select_all();
            assert!(editor.insert_text(source));
            assert!(matches!(
                editor.active_parse_state(),
                Some(crate::session::ParseState::Empty)
                    | Some(crate::session::ParseState::Invalid(_))
            ));
            let regions = evaluate_worksheet_with_editor(&ws, &editor);
            assert_eq!(regions.len(), 1);
            assert!(matches!(regions[0].kind, RegionDisplayKind::Math { .. }));
            let _ = regions[0].accessible_label();
            let _ = editor.set_caret(source.len() / 2);
            let _ = editor.active_selection();
            let _ = editor.insert_text("x");
        }
        // Restore a valid expression after malformed attempts.
        assert!(editor.select_all());
        assert!(editor.insert_text("3 * 3"));
        assert_eq!(
            editor.active_selection(),
            Some(Selection::caret("3 * 3".len()))
        );
        let regions = evaluate_worksheet_with_editor(&ws, &editor);
        let RegionDisplayKind::Math {
            outcome: Some(outcome),
            parse_error,
            ..
        } = &regions[0].kind
        else {
            panic!("expected evaluated math region");
        };
        assert!(parse_error.is_none());
        assert_eq!(outcome, &EvalOutcome::Value("9".into()));
    }
}
