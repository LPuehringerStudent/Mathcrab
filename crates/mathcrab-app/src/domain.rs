//! Pure document model, `.mcrab` loading and reading-order evaluation.
//!
//! Nothing in this module depends on egui or any windowing system. A
//! [`Document`] wraps `mathcrab_document::Worksheet` and derived region
//! presentation data is rebuilt by [`evaluate_worksheet`].

use std::fmt;
use std::path::{Path, PathBuf};

use mathcrab_core::{Environment, FormatOptions, Statement, Value, format_value};
use mathcrab_document::{McrabError, Page, Position, RegionKind, Worksheet, read_mcrab_path};
use mathcrab_render::{LayoutBox, LayoutStyle, layout, to_text};

use crate::render_bridge::{Point, Rect, text_width_estimate};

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
}

impl EvalOutcome {
    /// Text rendered beside the region.
    pub fn text(&self) -> &str {
        match self {
            Self::Value(text) | Self::Error(text) => text,
        }
    }

    /// True when the outcome is an error.
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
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
pub enum RegionDisplayKind {
    /// A math region with linear source, structured layout and optional result.
    Math {
        /// Linear source text for labels and fallback display.
        source: String,
        /// Structured layout data.
        layout: MathLayout,
        /// Evaluation result or error; absent for successful definitions.
        outcome: Option<EvalOutcome>,
    },
    /// A plain text region.
    Text {
        /// Exact text content including newlines.
        text: String,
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
                source, outcome, ..
            } => match outcome {
                Some(outcome) => {
                    format!("Math region {}: {} = {}", self.id, source, outcome.text())
                }
                None => format!("Math region {}: {}", self.id, source),
            },
            RegionDisplayKind::Text { text } => {
                format!("Text region {}: {}", self.id, text)
            }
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

fn evaluate_math_statement(
    env: &mut Environment,
    statement: &Statement,
    opts: &FormatOptions,
) -> Option<EvalOutcome> {
    let shows_result = matches!(statement, Statement::Evaluate(_));
    match env.exec(statement) {
        Ok(value) => match &value {
            Value::Error(error) => Some(EvalOutcome::Error(format!("error: {error}"))),
            Value::Undefined => Some(EvalOutcome::Value("undefined".to_string())),
            _ if shows_result => Some(EvalOutcome::Value(format_value(&value, opts))),
            _ => None,
        },
        Err(error) => Some(EvalOutcome::Error(format!("error: {error}"))),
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
    let usable_width = (finite_positive(width) - 2.0 * REGION_PADDING).max(1.0);
    let char_width = (finite_positive(font_size) * 0.55).max(0.5);
    let chars_per_line = (usable_width / char_width).floor().max(1.0) as usize;
    let mut lines = 0usize;
    for raw in text.split('\n') {
        let chars = raw.chars().count();
        lines += if chars == 0 {
            1
        } else {
            chars.div_ceil(chars_per_line)
        };
    }
    lines.max(1)
}

fn math_region_size(
    layout: &MathLayout,
    outcome: Option<&EvalOutcome>,
    style: &LayoutStyle,
) -> Size {
    let mut width = layout.content_width(style);
    let mut height = layout.content_height();
    if let Some(outcome) = outcome {
        width = width.max(text_width_estimate(outcome.text(), RESULT_FONT_SIZE));
        height += RESULT_LINE_HEIGHT;
    }
    Size {
        width: (width + 2.0 * REGION_PADDING).max(24.0),
        height: (height + 2.0 * REGION_PADDING).max(20.0),
    }
}

/// Evaluate all regions of a worksheet in reading order and build display data.
///
/// Definitions and evaluated expressions share one `mathcrab_core::Environment`
/// in reading order (top-to-bottom, then left-to-right), preserving existing
/// worksheet semantics. Parse/evaluation failures attach to the affected
/// region only and never abort the pass.
pub fn evaluate_worksheet(worksheet: &Worksheet) -> Vec<RegionDisplay> {
    let style = layout_style();
    let opts = format_options(worksheet);
    let mut env = Environment::new();
    let mut outcomes: std::collections::HashMap<u64, Option<EvalOutcome>> =
        std::collections::HashMap::new();

    for region in worksheet.in_reading_order() {
        if let RegionKind::Math(statement) = &region.kind {
            outcomes.insert(
                region.id,
                evaluate_math_statement(&mut env, statement, &opts),
            );
        }
    }

    let mut displays = Vec::with_capacity(worksheet.regions().len());
    for region in worksheet.regions() {
        let page = worksheet.region_page(region.id).unwrap_or(0);
        match &region.kind {
            RegionKind::Math(statement) => {
                let source = to_text(statement);
                let layout = math_layout(statement);
                let outcome = outcomes.remove(&region.id).flatten();
                let bounds = math_region_size(&layout, outcome.as_ref(), &style);
                displays.push(RegionDisplay {
                    id: region.id,
                    page,
                    pos: region.pos,
                    bounds,
                    kind: RegionDisplayKind::Math {
                        source,
                        layout,
                        outcome,
                    },
                });
            }
            RegionKind::Text(text) => {
                let width = text_region_width(worksheet, region.id, page, region.pos);
                let explicit = worksheet.region_size(region.id);
                let content_width = explicit.map_or(width, |size| finite_positive(size.width));
                let lines = wrapped_line_count(text, content_width, TEXT_FONT_SIZE);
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
                    kind: RegionDisplayKind::Text { text: text.clone() },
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
}
