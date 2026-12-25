//! Pure document model, `.mcrab` loading and reading-order evaluation.
//!
//! Nothing in this module depends on egui or any windowing system. A
//! [`Document`] wraps `mathcrab_document::Worksheet` and derived region
//! presentation data is rebuilt by [`evaluate_worksheet`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use mathcrab_core::{
    EvalError, Expr, FormatOptions, NameLabel, NumericEval, Statement, SymbolicKeyword, Value,
};
use mathcrab_document::{
    McdxError, McdxWarning, McrabError, Page, PageViewMode, PlotRegion, Position, Region,
    RegionKind, ResultFormat, RichTextDocument, Size as DocSize, SolveBlock, SolveBlockRole,
    TextAlignment, Worksheet, read_mcdx_path_with_report, read_mcrab_path, to_mcrab_bytes,
    write_mcdx_path_preserving,
};
use mathcrab_plot::PlotKind;
use mathcrab_render::{
    LayoutBox, LayoutOptions, LayoutStyle, TextShaper, layout, layout_statement_with_options,
    layout_symbolic_eval, layout_with_options, to_text,
};

use crate::calculation::UnitSystemSetting;
use crate::controls::{control_definition, io_policy_for_base_dir};
use crate::dependency::RegionId;
use crate::display_cache::{DisplayCache, MathInputs};
use crate::document_regions::{
    DocumentLayout, DocumentRegionDisplay, build_document_region_displays_with_statuses,
    compute_layout, disabled_region_ids, solve_block_child_ids, solve_block_role_of, stored_layout,
};
use crate::export::MathFontShaper;
use crate::formatting::{
    FormattedMatrix, combine_with_result, effective_result_format, format_quantity_with_unit_text,
    format_value_in_unit_with_result_format, format_value_with_result_format,
    formatted_result_layout, layout_equals_result, plain_exponents, symbolic_result_expr,
};
use crate::include_sheets::{self, IncludeStatus};
use crate::math_look::MathLook;
use crate::page_setup::{DEFAULT_MARGIN_PT, Margins};
use crate::plot_ui::{
    PlotRenderData, default_plot_size, plot_region_expressions, walk_plot_scopes,
};
use crate::recalc::{
    IncrementalEngine, RegionEvaluation, RegionSpec, RegionState, full_recompute_with_settings,
};
use crate::redefinition::Redefinition;
use crate::render_bridge::{Point, Rect, text_width_estimate};
use crate::session::{EditorSession, ParseDiagnostic, ParseState};
use crate::solve_block_ui::SolveBlockEvaluation;
use crate::struct_editor::{SlotMap, StructEditor};
use crate::symbolic_bridge::{SymbolicPass, SymbolicSeeds};
use crate::writing_area::{self, Room};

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

/// Smallest content width of a text region without an explicit size.
pub const MIN_AUTO_TEXT_WIDTH: f32 = 48.0;

/// Default vertical gap between pages in worksheet coordinates, in points.
///
/// Mathcad separates stacked page displays by one US Standard grid-cell height
/// (0.2 in = 14.4 pt).
pub const PAGE_GAP: f32 = 14.4;

/// Error loading a `.mcrab` or `.mcdx` document, retaining the attempted path.
#[derive(Debug)]
pub struct DocumentError {
    /// Path that was opened.
    pub path: PathBuf,
    /// Underlying `.mcrab` format or I/O error.
    pub source: McrabError,
    /// Underlying `.mcdx` import error when the opened file was an `.mcdx`.
    pub import: Option<Box<McdxError>>,
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(import) = &self.import {
            write!(f, "{}: mcdx import failed: {import}", self.path.display())
        } else {
            write!(f, "{}: {}", self.path.display(), self.source)
        }
    }
}

impl std::error::Error for DocumentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Some(import) = &self.import {
            Some(import)
        } else {
            Some(&self.source)
        }
    }
}

/// Native file format a [`Document`] is being edited in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DocumentFormat {
    /// Mathcrab's native JSON worksheet (`.mcrab`).
    #[default]
    Mcrab,
    /// Mathcad Prime Open Packaging Conventions worksheet (`.mcdx`).
    Mcdx,
}

/// Error saving a document to disk.
#[derive(Debug)]
pub enum SaveDocumentError {
    /// Canonical `.mcrab` serialization failed.
    Mcrab(McrabError),
    /// `.mcdx` archive generation failed.
    Mcdx(McdxError),
    /// Filesystem operation failed.
    Io(std::io::Error),
}

impl fmt::Display for SaveDocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mcrab(error) => write!(f, "invalid worksheet: {error}"),
            Self::Mcdx(error) => write!(f, "could not write .mcdx: {error}"),
            Self::Io(error) => write!(f, "I/O error: {error}"),
        }
    }
}

impl std::error::Error for SaveDocumentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Mcrab(error) => Some(error),
            Self::Mcdx(error) => Some(error),
            Self::Io(error) => Some(error),
        }
    }
}

impl From<McrabError> for SaveDocumentError {
    fn from(error: McrabError) -> Self {
        Self::Mcrab(error)
    }
}

impl From<McdxError> for SaveDocumentError {
    fn from(error: McdxError) -> Self {
        Self::Mcdx(error)
    }
}

impl From<std::io::Error> for SaveDocumentError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// An open worksheet document and its transient edit metadata.
#[derive(Debug, Clone)]
pub struct Document {
    /// Source path, or `None` for a new unsaved document or a template.
    pub path: Option<PathBuf>,
    /// Persistent worksheet model.
    pub worksheet: Worksheet,
    /// Whether the document has unsaved changes.
    pub dirty: bool,
    /// Non-fatal conversion warnings produced while importing `.mcdx`.
    pub warnings: Vec<McdxWarning>,
    /// The `.mcdx` or template file the worksheet was imported from.
    pub imported_from: Option<PathBuf>,
    /// Native format this document was opened or last saved as.
    pub format: DocumentFormat,
    /// Original `.mcdx` archive bytes kept to preserve untouched package parts.
    pub original_mcdx_bytes: Option<Vec<u8>>,
    /// Whether the user already confirmed saving back to `.mcdx` despite
    /// conversion warnings or Mathcrab-only content.
    pub mcdx_save_confirmed: bool,
}

impl Document {
    /// Create a blank single-page worksheet.
    pub fn new_blank() -> Self {
        Self {
            path: None,
            worksheet: Worksheet::new("Untitled"),
            dirty: false,
            warnings: Vec::new(),
            imported_from: None,
            format: DocumentFormat::Mcrab,
            original_mcdx_bytes: None,
            mcdx_save_confirmed: false,
        }
    }

    /// Wrap an existing worksheet as an unsaved clean document.
    pub fn from_worksheet(worksheet: Worksheet) -> Self {
        Self {
            path: None,
            worksheet,
            dirty: false,
            warnings: Vec::new(),
            imported_from: None,
            format: DocumentFormat::Mcrab,
            original_mcdx_bytes: None,
            mcdx_save_confirmed: false,
        }
    }

    /// The file the worksheet was saved to or imported from.
    pub fn source(&self) -> Option<&Path> {
        self.path.as_deref().or(self.imported_from.as_deref())
    }

    /// Non-fatal conversion warnings from the source `.mcdx`, if any.
    pub fn warnings(&self) -> &[McdxWarning] {
        &self.warnings
    }

    /// Whether this document is currently a native `.mcdx` document.
    pub fn is_mcdx(&self) -> bool {
        self.format == DocumentFormat::Mcdx
    }

    /// One-time save warning for `.mcdx` documents, if saving directly back
    /// could drop or approximate content.
    ///
    /// Returns `None` for non-`.mcdx` documents, once the user confirmed the
    /// warning, or when the import produced no warnings and the model has no
    /// Mathcrab-only state that `.mcdx` cannot store. Otherwise returns the
    /// reason to show in the confirmation dialog.
    pub fn needs_mcdx_save_warning(&self) -> Option<String> {
        if self.format != DocumentFormat::Mcdx || self.mcdx_save_confirmed {
            return None;
        }
        let mut reasons = Vec::new();
        if !self.warnings.is_empty() {
            let summary = if self.warnings.len() == 1 {
                format!("1 conversion warning: {}", self.warnings[0])
            } else {
                format!(
                    "{} conversion warnings: {}; …",
                    self.warnings.len(),
                    self.warnings[0]
                )
            };
            reasons.push(summary);
        }
        if let Some(lossy) = mathcrab_only_mcdx_loss(&self.worksheet) {
            reasons.push(lossy);
        }
        if reasons.is_empty() {
            None
        } else {
            Some(reasons.join(" Also, "))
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

/// Whether the file is a Mathcad worksheet or template, going by its extension.
pub fn is_mathcad_file(path: &Path) -> bool {
    has_extension(path, &["mcdx", "mctx"])
}

/// Whether the file is a worksheet or template, ours or Mathcad's.
pub fn is_worksheet_file(path: &Path) -> bool {
    has_extension(path, &crate::templates::TEMPLATE_SOURCES)
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension().is_some_and(|extension| {
        let mut known = extensions.iter();
        known.any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// Load and validate a `.mcrab` or `.mcdx` file into a clean [`Document`].
///
/// `.mcdx` worksheets keep their path and format so saving edits writes back
/// directly to the same package; `.mctx` templates still open as unsaved
/// documents (`path = None`) so templates are never overwritten. Missing,
/// unreadable and malformed files return a [`DocumentError`] with no
/// partially populated document.
pub fn load_document(path: impl AsRef<Path>) -> Result<Document, DocumentError> {
    let path = path.as_ref();
    if is_mathcad_file(path) {
        return match read_mcdx_path_with_report(path) {
            Ok(report) => {
                let mut worksheet = report.worksheet;
                if worksheet.title.trim().is_empty()
                    && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
                    && !stem.is_empty()
                {
                    worksheet.title = stem.to_string();
                }
                let is_mcdx = has_extension(path, &["mcdx"]);
                let original_mcdx_bytes = if is_mcdx {
                    match std::fs::read(path) {
                        Ok(bytes) => Some(bytes),
                        Err(error) => {
                            return Err(DocumentError {
                                path: path.to_path_buf(),
                                source: McrabError::InvalidJson(format!(
                                    "could not read .mcdx source: {error}"
                                )),
                                import: None,
                            });
                        }
                    }
                } else {
                    None
                };
                Ok(Document {
                    path: if is_mcdx {
                        Some(path.to_path_buf())
                    } else {
                        None
                    },
                    worksheet,
                    dirty: false,
                    warnings: report.warnings,
                    imported_from: if is_mcdx {
                        None
                    } else {
                        Some(path.to_path_buf())
                    },
                    format: if is_mcdx {
                        DocumentFormat::Mcdx
                    } else {
                        DocumentFormat::Mcrab
                    },
                    original_mcdx_bytes,
                    mcdx_save_confirmed: false,
                })
            }
            Err(error) => Err(DocumentError {
                path: path.to_path_buf(),
                source: McrabError::InvalidJson(format!("mcdx import failed: {error}")),
                import: Some(Box::new(error)),
            }),
        };
    }
    match read_mcrab_path(path) {
        Ok(worksheet) => Ok(Document {
            path: Some(path.to_path_buf()),
            worksheet,
            dirty: false,
            warnings: Vec::new(),
            imported_from: None,
            format: DocumentFormat::Mcrab,
            original_mcdx_bytes: None,
            mcdx_save_confirmed: false,
        }),
        Err(source) => Err(DocumentError {
            path: path.to_path_buf(),
            source,
            import: None,
        }),
    }
}

/// Whether `path` is a Mathcad worksheet or template, going by its extension.
pub fn is_mcdx_path(path: &Path) -> bool {
    has_extension(path, &["mcdx"])
}

/// Save a document's materialized worksheet to `path`.
///
/// Saving a `.mcdx` document back to its `.mcdx` path writes directly to the
/// same archive, preserving untouched package entries from the original bytes.
/// Saving as `.mcrab` switches the document to the native format. The document
/// path, format and retained `.mcdx` bytes are updated only after the write
/// succeeds.
pub fn save_document_to_path(
    document: &mut Document,
    path: impl AsRef<Path>,
    worksheet: &Worksheet,
) -> Result<(), SaveDocumentError> {
    let path = path.as_ref();
    if is_mcdx_path(path) {
        let original = if document.format == DocumentFormat::Mcdx {
            document.original_mcdx_bytes.as_deref()
        } else {
            None
        };
        let bytes = write_mcdx_path_preserving(path, worksheet, original)?;
        document.path = Some(path.to_path_buf());
        document.format = DocumentFormat::Mcdx;
        document.original_mcdx_bytes = Some(bytes);
        document.imported_from = None;
        Ok(())
    } else {
        let bytes = to_mcrab_bytes(worksheet)?;
        crate::document_io::write_bytes_atomic(path, &bytes)?;
        document.path = Some(path.to_path_buf());
        document.format = DocumentFormat::Mcrab;
        document.original_mcdx_bytes = None;
        document.mcdx_save_confirmed = false;
        document.imported_from = None;
        Ok(())
    }
}

/// Mathcrab-only model state `.mcdx` cannot represent, described for the
/// save confirmation dialog.
fn mathcrab_only_mcdx_loss(worksheet: &Worksheet) -> Option<String> {
    fn region_loss(region: &Region) -> Option<String> {
        match &region.kind {
            RegionKind::Control(_) => {
                Some("the worksheet has an interactive input control, which .mcdx cannot store".to_string())
            }
            RegionKind::Image(image)
                if matches!(image.source, mathcrab_document::ImageSource::Path(_)) =>
            {
                Some("the worksheet references an image by path, which .mcdx cannot store directly".to_string())
            }
            RegionKind::Include(include) if include.copy.is_some() => {
                Some("the worksheet includes a saved copy of another worksheet, which .mcdx cannot store".to_string())
            }
            RegionKind::Area(area) => area.children.iter().find_map(region_loss),
            RegionKind::SolveBlock(block) => {
                block.children.iter().find_map(|child| region_loss(&child.region))
            }
            _ => None,
        }
    }
    for region in worksheet.regions() {
        if let Some(reason) = region_loss(region) {
            return Some(reason);
        }
    }
    if worksheet.metadata.keys().any(|key| key != "source_mcdx") {
        return Some(
            "the worksheet has Mathcrab-only metadata that saving to .mcdx will not keep"
                .to_string(),
        );
    }
    None
}

/// Marker drawn after an equation in running text that failed to evaluate.
pub const EMBEDDED_ERROR_TEXT: &str = "= ?";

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

    /// Text drawn on the worksheet: values read `= 9` whether they are
    /// current, stale or pending (`= …`); colour tells the states apart.
    pub fn sheet_text(&self) -> String {
        match self {
            Self::Value(text)
            | Self::Stale {
                text,
                was_error: false,
            } => format!("= {text}"),
            Self::Error(text)
            | Self::Stale {
                text,
                was_error: true,
            } => text.clone(),
            Self::Pending => "= …".to_string(),
        }
    }

    /// Text drawn after an equation embedded in a paragraph. An error becomes
    /// the compact [`EMBEDDED_ERROR_TEXT`] marker so that its message does not
    /// push the surrounding sentence apart.
    pub fn embedded_text(&self) -> String {
        match self {
            Self::Error(_)
            | Self::Stale {
                was_error: true, ..
            } => EMBEDDED_ERROR_TEXT.to_string(),
            _ => self.sheet_text(),
        }
    }

    /// Whether this outcome sits inline after the expression or below it.
    pub fn placement(&self) -> ResultPlacement {
        match self {
            Self::Error(_)
            | Self::Stale {
                was_error: true, ..
            } => ResultPlacement::Below,
            _ => ResultPlacement::Inline,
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

/// Gap between an expression and its inline result, in points.
///
/// Matches `MATH_FONT_SIZE * LayoutStyle::operator_gap` (0.25 em) so the
/// spacing around `=` is identical while editing and after commit.
pub const RESULT_GAP: f32 = MATH_FONT_SIZE * RESULT_GAP_EM;

/// [`RESULT_GAP`] relative to the font size of the block.
pub const RESULT_GAP_EM: f32 = 0.25;

/// Where a math region's evaluation outcome is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultPlacement {
    /// On the expression's baseline, to the right of it (`x² = 9`).
    Inline,
    /// On its own smaller line below the expression (error messages).
    Below,
}

/// Positions of the optional lines around a math layout, in points relative
/// to the region's content origin.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MathLineLayout {
    /// Y offset of the active linear source line, when editing.
    pub source_y: Option<f32>,
    /// Y offset of the inline parse diagnostic, when invalid.
    pub diagnostic_y: Option<f32>,
    /// Top-left corner of the evaluation result or error text, when present.
    pub result_origin: Option<Point>,
    /// Baseline of the result text, when present.
    pub result_baseline: Option<f32>,
    /// Font size of the result text in points.
    pub result_font_size: f32,
    /// Combined height of layout plus optional lines.
    pub total_height: f32,
}

/// Compute positions for a math region's result and optional editor lines.
///
/// `layout_width`, `layout_height` and `layout_baseline` describe the laid-out
/// expression (head included). Values sit inline to the right of the
/// expression on its baseline, at the math font size; errors go on a smaller
/// line below the expression and any editor lines.
pub fn math_line_layout(
    layout_width: f32,
    layout_height: f32,
    layout_baseline: f32,
    font_size: f32,
    editing: bool,
    has_parse_error: bool,
    result: Option<ResultPlacement>,
) -> MathLineLayout {
    let layout_height = finite_non_negative(layout_height);
    let mut y = layout_height;
    let mut result_origin = None;
    let mut result_baseline = None;
    let mut result_font_size = RESULT_FONT_SIZE;
    if result == Some(ResultPlacement::Inline) {
        let baseline = finite_non_negative(layout_baseline).min(layout_height.max(0.0));
        let baseline = if baseline > 0.0 {
            baseline
        } else {
            font_size * 0.8
        };
        result_font_size = font_size;
        result_baseline = Some(baseline);
        result_origin = Some(Point {
            x: finite_non_negative(layout_width) + font_size * RESULT_GAP_EM,
            y: baseline - font_size * 0.8,
        });
        // Descenders of the result text must stay inside the region.
        y = y.max(baseline + font_size * 0.25);
    }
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
    if result == Some(ResultPlacement::Below) {
        let at = y + 2.0;
        y = at + RESULT_LINE_HEIGHT;
        result_origin = Some(Point { x: 0.0, y: at });
        result_baseline = Some(at + RESULT_FONT_SIZE * 0.8);
    }
    MathLineLayout {
        source_y,
        diagnostic_y,
        result_origin,
        result_baseline,
        result_font_size,
        total_height: y,
    }
}

/// [`math_line_layout`] for a prepared [`MathLayout`] and outcome.
pub fn math_lines_for(
    layout: &MathLayout,
    font_size: f32,
    editing: bool,
    has_parse_error: bool,
    outcome: Option<&EvalOutcome>,
) -> MathLineLayout {
    math_line_layout(
        layout.content_width(&LayoutStyle::new(font_size)),
        layout.content_height(),
        layout.baseline(),
        font_size,
        editing,
        has_parse_error,
        outcome.map(EvalOutcome::placement),
    )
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

    /// Distance from the top of the body box to its baseline in points.
    pub fn baseline(&self) -> f32 {
        finite_non_negative(self.body.metrics().baseline.0)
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
        /// Structured 2D matrix/vector result grid, when the result is an array.
        result_matrix: Option<FormattedMatrix>,
        /// True when the evaluation result is already embedded in `layout`
        /// (a symbolic result box or a 2D matrix grid).
        result_embedded: bool,
        /// Result text of the region's symbolic evaluation, if it has one.
        symbolic_result: Option<String>,
        /// True when the region is an explicit evaluation (`expr =`).
        evaluating: bool,
        /// Font, size and colors of the block.
        look: MathLook,
    },
    /// A plain text region (plain multiline text; no inline math yet).
    Text {
        /// Exact text content including newlines.
        text: String,
        /// Whether this text region is currently in edit mode.
        editing: bool,
    },
    /// A styled rich text region with optional inline embedded math.
    RichText {
        /// Live rich text document (paragraph styles, runs, hyperlinks and
        /// embedded math statements).
        document: RichTextDocument,
        /// Live evaluation outcomes keyed by embedded math id.
        outcomes: BTreeMap<u64, Option<EvalOutcome>>,
        /// Whether this rich text region is currently in edit mode.
        editing: bool,
    },
    /// A live 2D XY or polar plot region with evaluated layout data.
    Plot {
        /// Persisted plot model and inline expression placeholders.
        plot: PlotRegion,
        /// Evaluated scene, inline placeholder boxes, and error state.
        render: PlotRenderData,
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

impl Size {
    /// This size, but no larger than `room` in either direction.
    #[must_use]
    pub fn limited_to(self, room: Self) -> Self {
        Self {
            width: self.width.min(room.width),
            height: self.height.min(room.height),
        }
    }
}

impl RegionDisplay {
    /// Look of this block's math; other blocks have the built-in one.
    pub fn math_look(&self) -> MathLook {
        match &self.kind {
            RegionDisplayKind::Math { look, .. } => look.clone(),
            _ => MathLook::default(),
        }
    }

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
            RegionDisplayKind::RichText {
                document, outcomes, ..
            } => {
                let text = document.plain_text();
                let mut label = if text.trim().is_empty() && document.has_no_embedded_math() {
                    format!("Text region {}: (empty text region)", self.id)
                } else {
                    format!("Text region {}: {}", self.id, text)
                };
                for embedded in document.embedded_math() {
                    if let Some(Some(outcome)) = outcomes.get(&embedded.id) {
                        label.push_str(&format!(" = {}", outcome.text()));
                    }
                }
                label
            }
            RegionDisplayKind::Plot { plot, render } => {
                let kind_name = match plot.plot.kind {
                    PlotKind::Xy => "XY plot",
                    PlotKind::Polar => "Polar plot",
                    PlotKind::Contour => "Contour plot",
                    PlotKind::Plot3D => "3D plot",
                };
                if let Some(error) = &render.error {
                    format!("{kind_name} region {}: error: {error}", self.id)
                } else {
                    let expressions: Vec<&str> = plot
                        .plot
                        .traces
                        .iter()
                        .filter_map(|trace| match plot.plot.kind {
                            PlotKind::Xy => trace
                                .y_expr
                                .as_deref()
                                .filter(|expression| !expression.trim().is_empty()),
                            PlotKind::Polar => trace
                                .r_expr
                                .as_deref()
                                .filter(|expression| !expression.trim().is_empty()),
                            PlotKind::Contour | PlotKind::Plot3D => trace
                                .data_expr
                                .as_deref()
                                .filter(|expression| !expression.trim().is_empty()),
                        })
                        .collect();
                    if expressions.is_empty() {
                        format!("{kind_name} region {}: (empty plot)", self.id)
                    } else {
                        format!("{kind_name} region {}: {}", self.id, expressions.join(", "))
                    }
                }
            }
        }
    }

    /// M3 evaluation lifecycle state for math regions.
    pub fn eval_state(&self) -> RegionState {
        match &self.kind {
            RegionDisplayKind::Math { eval_state, .. } => *eval_state,
            RegionDisplayKind::Text { .. } | RegionDisplayKind::RichText { .. } => {
                RegionState::Empty
            }
            RegionDisplayKind::Plot { plot, render } => {
                if render.error.is_some() {
                    RegionState::Error
                } else if plot.plot.traces.iter().any(|trace| match plot.plot.kind {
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
                }) {
                    RegionState::Ok
                } else {
                    RegionState::Empty
                }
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

fn math_layout(
    look: &MathLook,
    statement: &Statement,
    source: Option<&str>,
    symbolic_result: Option<&str>,
    matrix_result: Option<&FormattedMatrix>,
    chained_outcome: Option<&EvalOutcome>,
    is_unit: &dyn Fn(&str) -> bool,
) -> MathLayout {
    let style = look.layout_style();
    let shaper = look.shaper(&MathFontShaper);
    let options = LayoutOptions::with_unit_predicate(is_unit);
    let body = match statement {
        Statement::SymbolicEval {
            expr,
            keywords,
            hide_lhs,
            hide_keywords,
        } => {
            let result_expr = symbolic_result.and_then(symbolic_result_expr);
            layout_symbolic_eval(
                expr,
                keywords,
                result_expr.as_ref(),
                *hide_lhs,
                *hide_keywords,
                &style,
                &shaper,
                options,
            )
        }
        Statement::SymbolicChain { .. } | Statement::ShownDefinition { .. } => {
            let editor = source
                .and_then(|source| StructEditor::from_source(source).ok())
                .unwrap_or_else(|| StructEditor::from_statement(statement));
            symbolic_chain_layout(
                &editor,
                symbolic_result,
                chained_outcome,
                matrix_result,
                &style,
                &shaper,
                is_unit,
            )
            .0
        }
        Statement::Evaluate(expr) => {
            let expr_layout = source
                .map(|source| {
                    let trimmed = source.trim_end();
                    let body = trimmed.strip_suffix('=').unwrap_or(trimmed).trim_end();
                    StructEditor::from_source(body)
                        .map(|editor| {
                            editor
                                .to_layout_box_with_eval_and_units(
                                    &style,
                                    &shaper,
                                    None,
                                    Some(is_unit),
                                )
                                .0
                        })
                        .unwrap_or_else(|_| layout_with_options(expr, &style, &shaper, options))
                })
                .unwrap_or_else(|| layout_with_options(expr, &style, &shaper, options));
            if let Some(grid) = matrix_result {
                let grid_layout = grid.to_layout(&style, &shaper);
                combine_with_result(expr_layout, grid_layout, &style, &shaper)
            } else {
                expr_layout
            }
        }
        _ => source
            .and_then(|source| StructEditor::from_source(source).ok())
            .map(|editor| {
                editor
                    .to_layout_box_with_eval_and_units(&style, &shaper, None, Some(is_unit))
                    .0
            })
            .unwrap_or_else(|| layout_statement_with_options(statement, &style, &shaper, options)),
    };
    MathLayout { head: None, body }
}

/// The value of a result text that ends in `unit`.
pub(crate) fn without_unit(text: &str, unit: &str) -> Option<String> {
    let unit = plain_exponents(unit.trim());
    text.match_indices(' ')
        .find(|(at, _)| plain_exponents(text[*at..].trim_start()) == unit)
        .map(|(at, _)| text[..at].trim_end().to_string())
}

/// Layout of an inline numeric result, without the unit already shown in
/// `unit_slot`.
pub(crate) fn display_result_layout(
    outcome: &EvalOutcome,
    result_matrix: Option<&FormattedMatrix>,
    unit_slot: Option<&str>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> Option<LayoutBox> {
    if outcome.placement() != ResultPlacement::Inline {
        return None;
    }
    if let Some(grid) = result_matrix {
        return Some(grid.to_layout(style, shaper));
    }
    let raw = outcome.sheet_text();
    let mut text = raw.strip_prefix("= ").unwrap_or(&raw).trim().to_string();
    if let Some(unit) = unit_slot.map(str::trim).filter(|unit| !unit.is_empty())
        && let Some(value) = without_unit(&text, unit)
    {
        text = value;
    }
    Some(formatted_result_layout(&text, style, shaper))
}

/// Layout of a chained symbolic evaluation with both of its results.
pub(crate) fn symbolic_chain_layout(
    editor: &StructEditor,
    symbolic_result: Option<&str>,
    outcome: Option<&EvalOutcome>,
    result_matrix: Option<&FormattedMatrix>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
    is_unit: &dyn Fn(&str) -> bool,
) -> (LayoutBox, SlotMap) {
    let numeric = outcome
        .filter(|_| editor.stmt().shows_value())
        .and_then(|outcome| {
            let unit = editor.unit_slot_source();
            display_result_layout(outcome, result_matrix, unit.as_deref(), style, shaper)
        });
    editor.to_layout_box_with_eval_layout_and_units(
        style,
        shaper,
        numeric.as_ref(),
        symbolic_result,
        Some(is_unit),
    )
}

/// Facts gathered in one reading-order pass and shared by all region displays.
struct ReadingOrder<'a> {
    /// Reading position of each region.
    positions: HashMap<u64, usize>,
    /// Position of the first region defining each name. Worksheet names shadow
    /// unit symbols from there on.
    definitions: HashMap<&'a str, usize>,
    /// Definitions visible to each symbolic evaluation.
    seeds: HashMap<u64, SymbolicSeeds>,
    /// Definitions visible after the last region.
    final_seeds: SymbolicSeeds,
    /// Definitions of names that already had a meaning.
    redefinitions: BTreeMap<u64, Redefinition>,
}

/// True when `statement` extends elements of the existing array `name`
/// rather than defining the name itself.
fn extends_array_elements(statement: &Statement, name: &str) -> bool {
    match statement.base() {
        Statement::DefineElements { target, .. } => target
            .element_target()
            .is_some_and(|(base, _)| base == name),
        Statement::DefineDestructure { target, .. }
        | Statement::GlobalDefineDestructure { target, .. } => {
            target.destructure_entries().is_some_and(|entries| {
                entries.iter().any(|entry| {
                    matches!(
                        entry,
                        Expr::Index { target, .. }
                            if matches!(target.as_ref(), Expr::Ident(base) if base == name)
                    )
                })
            })
        }
        _ => false,
    }
}

impl<'a> ReadingOrder<'a> {
    fn new(worksheet: &'a Worksheet, editor: Option<&'a EditorSession>) -> Self {
        let order = worksheet.evaluation_order();
        let evaluates = has_statement(&order, editor, |statement| statement.symbolic().is_some());
        let mut symbolic = SymbolicPass::new(evaluates, &worksheet.calculation);
        let mut unbound = disabled_region_ids(worksheet);
        unbound.extend(solve_block_child_ids(worksheet));
        let mut positions = HashMap::with_capacity(order.len());
        let mut definitions = HashMap::new();
        let mut seeds = HashMap::new();
        let mut redefinitions = BTreeMap::new();
        // Whether each name of the worksheet is a function so far.
        let mut functions: HashMap<&str, bool> = HashMap::new();
        for (position, region) in order.into_iter().enumerate() {
            positions.entry(region.id).or_insert(position);
            let mut define = |name: &'a str| {
                definitions.entry(NameLabel::base(name)).or_insert(position);
            };
            match &region.kind {
                RegionKind::Control(control) => {
                    define(&control.variable);
                    functions.insert(&control.variable, false);
                    symbolic.hide(&control.variable);
                }
                RegionKind::Table(table) => {
                    for column in &table.columns {
                        define(&column.name);
                        functions.insert(&column.name, false);
                        symbolic.hide(&column.name);
                    }
                }
                RegionKind::RichText(document) if !unbound.contains(&region.id) => {
                    for statement in embedded_statements(region.id, document, editor) {
                        symbolic.resolve(statement);
                    }
                }
                _ => {}
            }
            let Some(statement) = region_statement(region, editor) else {
                continue;
            };
            for name in statement.defined_names() {
                define(name);
                // Names inside a solve block or switched off mean nothing below.
                if !unbound.contains(&region.id) {
                    let is_function = matches!(statement.base(), Statement::DefineFunction { .. });
                    let before = match functions.insert(name, is_function) {
                        Some(true) => Some(Redefinition::UserFunction),
                        Some(false) => Some(Redefinition::UserVariable),
                        None => Redefinition::of_built_in(name),
                    };
                    // More elements of an array are no new definition of it.
                    let extends = extends_array_elements(statement, name)
                        && before == Some(Redefinition::UserVariable);
                    if let Some(before) = before
                        && !extends
                    {
                        redefinitions.insert(region.id, before);
                    }
                }
            }
            for name in statement.cleared_names() {
                functions.remove(name);
            }
            if statement.symbolic().is_some() {
                seeds
                    .entry(region.id)
                    .or_insert_with(|| symbolic.seeds().clone());
            }
            if !unbound.contains(&region.id)
                && let Some(statement) = effective_statement(region, editor)
            {
                symbolic.resolve(&statement);
            }
        }
        Self {
            positions,
            definitions,
            seeds,
            final_seeds: symbolic.seeds().clone(),
            redefinitions,
        }
    }

    /// Names defined up to and including `region_id`, plus the names local to
    /// its own `statement`.
    fn names_at(&self, region_id: u64, statement: Option<&Statement>) -> DefinedNames<'_> {
        let mut local = HashSet::new();
        if let Some(statement) = statement {
            collect_statement_local_names(statement, &mut local);
        }
        let local = local
            .into_iter()
            .map(|name| NameLabel::base(&name).to_string())
            .collect();
        DefinedNames {
            definitions: &self.definitions,
            // A region outside the reading order sees every definition.
            position: self
                .positions
                .get(&region_id)
                .copied()
                .unwrap_or(usize::MAX),
            local,
        }
    }
}

/// Worksheet names visible at one region.
struct DefinedNames<'a> {
    definitions: &'a HashMap<&'a str, usize>,
    position: usize,
    local: HashSet<String>,
}

impl DefinedNames<'_> {
    fn contains(&self, name: &str) -> bool {
        self.local.contains(name)
            || self
                .definitions
                .get(name)
                .is_some_and(|position| *position <= self.position)
    }
}

/// Statement whose names count as defined: live, last valid, or persisted.
fn region_statement<'a>(
    region: &'a Region,
    editor: Option<&'a EditorSession>,
) -> Option<&'a Statement> {
    let RegionKind::Math(persisted) = &region.kind else {
        return None;
    };
    let live = editor.and_then(|editor| match editor.region_parse_state(region.id) {
        Some(ParseState::Valid(parsed)) => Some(parsed),
        Some(ParseState::Invalid(_)) => editor.region_last_valid_statement(region.id),
        Some(ParseState::Empty) | None => None,
    });
    Some(live.unwrap_or(persisted))
}

/// Whether any math of the worksheet satisfies `test`, inline math included.
fn has_statement(
    order: &[&Region],
    editor: Option<&EditorSession>,
    test: impl Fn(&Statement) -> bool,
) -> bool {
    order.iter().any(|region| match &region.kind {
        RegionKind::RichText(document) => {
            embedded_statements(region.id, document, editor).any(&test)
        }
        _ => region_statement(region, editor).is_some_and(&test),
    })
}

/// Complete inline math of a rich text region, live where it is edited.
fn embedded_statements<'a>(
    region_id: u64,
    document: &'a RichTextDocument,
    editor: Option<&'a EditorSession>,
) -> impl Iterator<Item = &'a Statement> {
    editor
        .and_then(|editor| editor.region_rich_text_document(region_id))
        .unwrap_or(document)
        .embedded_math()
        .filter(|embedded| !embedded.display_only)
        .map(|embedded| embedded.statement)
        .filter(|statement| !crate::struct_editor::statement_has_placeholders(statement))
}

/// Pass that binds chained definitions to their symbolic results.
fn binding_pass(
    worksheet: &Worksheet,
    order: &[&Region],
    editor: Option<&EditorSession>,
) -> SymbolicPass {
    let binds = has_statement(order, editor, |statement| {
        matches!(statement, Statement::SymbolicChain { .. })
    });
    SymbolicPass::new(binds, &worksheet.calculation)
}

fn collect_statement_local_names(stmt: &Statement, out: &mut HashSet<String>) {
    match stmt {
        Statement::SymbolicChain { base, .. } => {
            collect_statement_local_names(base, out);
            if let Some(parts) = stmt.symbolic() {
                collect_keyword_names(parts.keywords, out);
            }
        }
        Statement::ShownDefinition { base, .. } => collect_statement_local_names(base, out),
        Statement::Define { expr, .. } | Statement::GlobalDefine { expr, .. } => {
            collect_expr_local_names(expr, out);
        }
        Statement::DefineElements { target, expr }
        | Statement::DefineDestructure { target, expr }
        | Statement::GlobalDefineDestructure { target, expr } => {
            collect_expr_local_names(target, out);
            collect_expr_local_names(expr, out);
        }
        Statement::DefineFunction { params, body, .. } => {
            for param in params {
                out.insert(param.clone());
            }
            collect_expr_local_names(body, out);
        }
        Statement::Evaluate(expr) => collect_expr_local_names(expr, out),
        Statement::SymbolicEval { expr, keywords, .. } => {
            collect_expr_local_names(expr, out);
            collect_keyword_names(keywords, out);
        }
    }
}

/// Names introduced by symbolic keyword arguments.
fn collect_keyword_names(keywords: &[SymbolicKeyword], out: &mut HashSet<String>) {
    for keyword in keywords {
        for arg in &keyword.arguments {
            // `laplace, t, s` makes `s` a variable, not seconds.
            match arg {
                Expr::Ident(name) => {
                    out.insert(name.clone());
                }
                Expr::Compare { lhs, .. } => {
                    if let Expr::Ident(name) = lhs.as_ref() {
                        out.insert(name.clone());
                    }
                }
                _ => {}
            }
            collect_expr_local_names(arg, out);
        }
    }
}

fn collect_expr_local_names(expr: &Expr, out: &mut HashSet<String>) {
    match expr {
        Expr::Program(steps) => {
            for step in steps {
                collect_step_local_names(step, out);
            }
        }
        Expr::Neg(inner) | Expr::Not(inner) => collect_expr_local_names(inner, out),
        Expr::Call { args, .. } | Expr::Vector(args) => {
            for arg in args {
                collect_expr_local_names(arg, out);
            }
        }
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => {
            collect_expr_local_names(lhs, out);
            collect_expr_local_names(rhs, out);
        }
        Expr::Matrix { data, .. } => {
            for item in data {
                collect_expr_local_names(item, out);
            }
        }
        Expr::Range { start, next, end } => {
            collect_expr_local_names(start, out);
            if let Some(next) = next {
                collect_expr_local_names(next, out);
            }
            collect_expr_local_names(end, out);
        }
        Expr::Index { target, indices } => {
            collect_expr_local_names(target, out);
            for index in indices {
                collect_expr_local_names(index, out);
            }
        }
        Expr::Derivative { order, body, .. } | Expr::PartialDerivative { order, body, .. } => {
            if let Some(order) = order {
                collect_expr_local_names(order, out);
            }
            collect_expr_local_names(body, out);
        }
        Expr::Integral {
            lower, upper, body, ..
        } => {
            collect_expr_local_names(lower, out);
            collect_expr_local_names(upper, out);
            collect_expr_local_names(body, out);
        }
        Expr::Summation { bounds, body, .. } | Expr::Product { bounds, body, .. } => {
            match bounds {
                mathcrab_core::IterationBounds::Bounds { lower, upper } => {
                    collect_expr_local_names(lower, out);
                    collect_expr_local_names(upper, out);
                }
                mathcrab_core::IterationBounds::Range(range) => {
                    collect_expr_local_names(range, out);
                }
            }
            collect_expr_local_names(body, out);
        }
        Expr::Limit { target, body, .. } => {
            collect_expr_local_names(target, out);
            collect_expr_local_names(body, out);
        }
        Expr::Gradient { body, .. } => collect_expr_local_names(body, out),
        Expr::Number(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Ident(_) => {}
    }
}

fn collect_step_local_names(step: &mathcrab_core::ProgramStep, out: &mut HashSet<String>) {
    use mathcrab_core::ProgramStep;
    match step {
        ProgramStep::LocalAssign { target, expr } => {
            if let Expr::Ident(name) = target {
                out.insert(name.clone());
            }
            collect_expr_local_names(expr, out);
        }
        ProgramStep::LocalDestructure { target, expr } => {
            if let Some(entries) = target.destructure_entries() {
                for entry in entries {
                    if let Expr::Ident(name) = entry {
                        out.insert(name.clone());
                    }
                }
            }
            collect_expr_local_names(expr, out);
        }
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            collect_expr_local_names(condition, out);
            for step in then_body {
                collect_step_local_names(step, out);
            }
            for branch in branches {
                collect_expr_local_names(&branch.condition, out);
                for step in &branch.body {
                    collect_step_local_names(step, out);
                }
            }
            if let Some(body) = else_body {
                for step in body {
                    collect_step_local_names(step, out);
                }
            }
        }
        ProgramStep::For {
            var,
            iterable,
            body,
        } => {
            out.insert(var.clone());
            collect_expr_local_names(iterable, out);
            for step in body {
                collect_step_local_names(step, out);
            }
        }
        ProgramStep::While { condition, body } => {
            collect_expr_local_names(condition, out);
            for step in body {
                collect_step_local_names(step, out);
            }
        }
        ProgramStep::Try { body, on_error } => {
            for step in body.iter().chain(on_error.iter()) {
                collect_step_local_names(step, out);
            }
        }
        ProgramStep::Return(expr) | ProgramStep::Expr(expr) => {
            collect_expr_local_names(expr, out);
        }
        ProgramStep::Break | ProgramStep::Continue => {}
    }
}

/// Default formatting options derived from worksheet settings.
pub fn default_format_options(worksheet: &Worksheet) -> FormatOptions {
    FormatOptions {
        significant_digits: worksheet.settings.precision.clamp(1, 15),
        show_units: worksheet.settings.show_units,
        simplify_units: true,
        unicode_exponents: true,
        ..FormatOptions::default()
    }
}

/// Resolve the ResultFormat used to display `region_id`, honoring the
/// worksheet-level unit visibility and simplification toggles.
fn effective_region_result_format(
    worksheet: &Worksheet,
    region_id: u64,
    opts: &FormatOptions,
) -> ResultFormat {
    let mut format = effective_result_format(worksheet, Some(region_id));
    format.unit.format_units &= opts.show_units && worksheet.settings.show_units;
    format.unit.simplify_units &= opts.simplify_units;
    format
}

fn format_region_value(
    value: &Value,
    display_unit: Option<&str>,
    unit_system: UnitSystemSetting,
    format: &ResultFormat,
) -> Result<(String, Option<FormattedMatrix>), String> {
    let display_unit = display_unit.map(str::trim).filter(|unit| !unit.is_empty());
    if let Some(unit) = display_unit
        && let Some(split) = mathcrab_core::split_mixed_unit(value, unit)
    {
        return match split.map_err(|error| error.to_string())? {
            Value::String(text) => Ok((text, None)),
            parts => format_region_value(&parts, None, unit_system, format),
        };
    }
    let base_only =
        display_unit.is_none() && format.unit.format_units && !format.unit.simplify_units;
    let bare;
    let value = if base_only {
        // The unit that was typed counts no more.
        bare = without_display_units(value);
        &bare
    } else {
        value
    };
    let system_unit = common_dimension(value)
        .filter(|dimension| {
            let exponents = dimension
                .scaled_exponents()
                .into_iter()
                .filter(|&exponent| exponent != 0);
            !base_only || exponents.eq([60_000])
        })
        .and_then(|dimension| unit_system.canonical_unit(dimension));
    if matches!(value, Value::Vector(_) | Value::Matrix(_))
        && let Some(grid) =
            FormattedMatrix::from_value_with_unit(value, format, display_unit.or(system_unit))
    {
        let text = grid.flat_text();
        return Ok((text, Some(grid)));
    }
    if let Some(unit) = display_unit {
        return format_value_in_unit_with_result_format(value, unit, format)
            .map(|text| (text, None));
    }
    if let Some(unit) = system_unit
        && let Ok(text) = format_value_in_unit_with_result_format(value, unit, format)
    {
        return Ok((text, None));
    }
    if base_only
        && let Value::Quantity(quantity) = value
        && let Some((factor, unit)) = unit_system.base_units(quantity.dim)
    {
        let text = format_quantity_with_unit_text(quantity, factor, &unit, format);
        return Ok((text, None));
    }
    Ok((format_value_with_result_format(value, format), None))
}

/// The dimension that `value` or all of its elements have.
fn common_dimension(value: &Value) -> Option<mathcrab_core::Dimension> {
    let elements = match value {
        Value::Quantity(quantity) => return Some(quantity.dim),
        Value::Vector(items) => items,
        Value::Matrix(matrix) => &matrix.data,
        _ => return None,
    };
    let mut dimensions = elements.iter().map(|element| match element {
        Value::Quantity(quantity) => Some(quantity.dim),
        _ => None,
    });
    let first = dimensions.next()??;
    dimensions
        .all(|dimension| dimension == Some(first))
        .then_some(first)
}

/// `value` with every quantity in coherent SI units.
fn without_display_units(value: &Value) -> Value {
    let mut value = value.clone();
    fn strip(value: &mut Value) {
        match value {
            Value::Quantity(quantity) => quantity.display = None,
            Value::Vector(items) => items.iter_mut().for_each(strip),
            Value::Matrix(matrix) => matrix.data.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut value);
    value
}

fn base_outcome_with_format(
    shows_result: bool,
    result: &Result<Value, EvalError>,
    display_unit: Option<&str>,
    unit_system: UnitSystemSetting,
    format: &ResultFormat,
) -> (Option<EvalOutcome>, Option<FormattedMatrix>) {
    match result {
        Ok(value) => match value {
            Value::Error(error) => (Some(EvalOutcome::Error(format!("error: {error}"))), None),
            Value::Undefined => (Some(EvalOutcome::Value("NaN".to_string())), None),
            _ if shows_result => {
                match format_region_value(value, display_unit, unit_system, format) {
                    Ok((text, grid)) => (Some(EvalOutcome::Value(text)), grid),
                    Err(error) => (Some(EvalOutcome::Error(format!("error: {error}"))), None),
                }
            }
            _ => (None, None),
        },
        Err(error) => (Some(EvalOutcome::Error(format!("error: {error}"))), None),
    }
}

fn outcome_from_evaluation_with_format(
    shows_result: bool,
    evaluation: Option<&RegionEvaluation>,
    display_unit: Option<&str>,
    unit_system: UnitSystemSetting,
    format: &ResultFormat,
) -> (Option<EvalOutcome>, Option<FormattedMatrix>) {
    let Some(evaluation) = evaluation else {
        return (None, None);
    };
    match evaluation.state {
        RegionState::Empty | RegionState::NotRun => (None, None),
        RegionState::Pending => match &evaluation.result {
            Some(result) => {
                let (outcome, grid) = base_outcome_with_format(
                    shows_result,
                    result,
                    display_unit,
                    unit_system,
                    format,
                );
                (outcome.map(EvalOutcome::into_stale), grid)
            }
            None => (shows_result.then_some(EvalOutcome::Pending), None),
        },
        RegionState::Stale => {
            let Some(result) = &evaluation.result else {
                return (None, None);
            };
            let (outcome, grid) =
                base_outcome_with_format(shows_result, result, display_unit, unit_system, format);
            (outcome.map(EvalOutcome::into_stale), grid)
        }
        RegionState::Ok | RegionState::Error => match &evaluation.result {
            Some(result) => {
                base_outcome_with_format(shows_result, result, display_unit, unit_system, format)
            }
            None => (None, None),
        },
    }
}

/// Author-set content width of a text region, if any.
fn explicit_text_width(worksheet: &Worksheet, region_id: u64) -> Option<f32> {
    worksheet
        .region_size(region_id)
        .map(|size| finite_positive(size.width))
        .filter(|width| *width > 0.0)
}

/// Content width of an auto-width text region whose longest wrapped line is
/// `line_width` points.
///
/// Every line still fits the result, so wrapping the text again to this width
/// yields the same lines as wrapping to [`DEFAULT_TEXT_WIDTH`]. The extra point
/// absorbs rounding when the region padding is added and removed again.
fn auto_text_width(line_width: f32) -> f32 {
    (finite_positive(line_width).ceil() + 1.0).clamp(MIN_AUTO_TEXT_WIDTH, DEFAULT_TEXT_WIDTH)
}

/// Width covered by the longest line of a rich text layout, including its
/// indent and list marker.
///
/// Centered, right-aligned and justified paragraphs are placed against the
/// wrap width, so they need all of `wrap_width`.
fn rich_text_line_width(
    document: &RichTextDocument,
    layout: &crate::rich_text_editor::RichTextLayout,
    wrap_width: f32,
) -> f32 {
    if document
        .paragraphs
        .iter()
        .any(|paragraph| paragraph.style.alignment != TextAlignment::Left)
    {
        return wrap_width;
    }
    layout.lines.iter().fold(0.0_f32, |widest, line| {
        let marker = line
            .marker
            .as_ref()
            .map_or(0.0, |marker| marker.x + marker.width);
        widest.max(line.text_x + line.width).max(marker)
    })
}

fn placeholder_math_layout() -> MathLayout {
    let style = layout_style();
    let body = layout(&Expr::Ident("type math…".into()), &style);
    MathLayout { head: None, body }
}

/// Put an inline result in the layout of its expression, so that both share a
/// baseline and the block is tall enough for a unit written as a fraction.
fn embed_result(
    layout: &mut MathLayout,
    outcome: Option<&EvalOutcome>,
    result_embedded: &mut bool,
    look: &MathLook,
) {
    let Some(outcome) = outcome.filter(|outcome| {
        !*result_embedded
            && outcome.placement() == ResultPlacement::Inline
            && !outcome.is_error()
            && !outcome.stale_was_error()
    }) else {
        return;
    };
    let style = look.layout_style();
    let shaper = look.shaper(&MathFontShaper);
    let Some(result) = display_result_layout(outcome, None, None, &style, &shaper) else {
        return;
    };
    layout.body = combine_with_result(layout.body.clone(), result, &style, &shaper);
    *result_embedded = true;
}

#[allow(clippy::too_many_arguments)]
fn math_region_size(
    layout: &MathLayout,
    outcome: Option<&EvalOutcome>,
    parse_error: Option<&ParseDiagnostic>,
    editing: bool,
    look: &MathLook,
    explicit_size: Option<DocSize>,
    result_embedded: bool,
) -> Size {
    let style = &look.layout_style();
    let mut width = layout.content_width(style);
    let error_outcome =
        outcome.is_some_and(|outcome| outcome.is_error() || outcome.stale_was_error());
    let display_outcome = if error_outcome { None } else { outcome };
    let lines = math_lines_for(layout, style.font_size, editing, false, display_outcome);
    if let Some(outcome) = display_outcome
        && !result_embedded
        && let Some(origin) = lines.result_origin
    {
        let text = outcome.sheet_text();
        let result_width = if outcome.placement() == ResultPlacement::Inline {
            let shaper = look.shaper(&MathFontShaper);
            let value = text.strip_prefix("= ").unwrap_or(&text);
            let value = formatted_result_layout(value, style, &shaper);
            layout_equals_result(value, style, &shaper).width().0
        } else {
            text_width_estimate(&text, lines.result_font_size)
        };
        width = width.max(origin.x + result_width);
    }
    // Errors get one compact, region-clipped line with the full explanation
    // on hover/focus instead of widening the region across its neighbours.
    let has_error = parse_error.is_some() || error_outcome;
    let total_height = if has_error {
        lines.total_height + 2.0 + RESULT_LINE_HEIGHT
    } else {
        lines.total_height
    };
    let explicit_width = explicit_size.map_or(0.0, |size| finite_positive(size.width));
    let explicit_height = explicit_size.map_or(0.0, |size| finite_positive(size.height));
    Size {
        width: (width.max(explicit_width) + 2.0 * REGION_PADDING).max(24.0),
        height: (total_height.max(explicit_height) + 2.0 * REGION_PADDING).max(20.0),
    }
}

/// Effective statement for a math region, preferring live editor content.
fn effective_statement(region: &Region, editor: Option<&EditorSession>) -> Option<Statement> {
    let RegionKind::Math(statement) = &region.kind else {
        return None;
    };
    if let Some(editor) = editor
        && let Some(parse_state) = editor.region_parse_state(region.id)
    {
        return match parse_state {
            ParseState::Empty => None,
            ParseState::Valid(parsed) => Some(parsed.clone()),
            ParseState::Invalid(_) => {
                let source = editor.region_source(region.id).unwrap_or_default();
                if StructEditor::from_incomplete_source(source).is_some() {
                    None
                } else {
                    editor.region_last_valid_statement(region.id).cloned()
                }
            }
        };
    }
    Some(statement.clone())
}

/// Build normalized engine specs from a worksheet in evaluation order.
///
/// When an [`EditorSession`] is supplied, its live linear sources and parse
/// states take precedence over the persisted worksheet AST. Parse-invalid
/// sources retain the session's last valid statement as effective AST while
/// marking the spec stale; empty math sources produce no statement.
///
/// Includes nested math/text regions of collapsible areas (even when
/// collapsed), input tables as vector definitions, and each inline
/// [`RegionKind::RichText`] embedded math statement with its stable embedded id
/// at its exact paragraph/inline position. Skips disabled regions/subtrees and
/// solve-block children (evaluated separately by [`crate::solve_block_ui`]).
pub fn region_specs(worksheet: &Worksheet, editor: Option<&EditorSession>) -> Vec<RegionSpec> {
    region_specs_with_base(worksheet, editor, None)
}

/// Build normalized engine specs from a worksheet in evaluation order with an
/// explicit worksheet folder for include resolution.
///
/// Enabled Include Worksheet regions expand into synthetic definition specs at
/// the include's point in reading order (recursively, with cycle detection),
/// and interactive input controls emit their variable-binding definitions.
pub fn region_specs_with_base(
    worksheet: &Worksheet,
    editor: Option<&EditorSession>,
    base_dir: Option<&Path>,
) -> Vec<RegionSpec> {
    let disabled = disabled_region_ids(worksheet);
    let solve_children = solve_block_child_ids(worksheet);
    let evaluation_order = worksheet.evaluation_order();
    let mut max_id = 0u64;
    for region in &evaluation_order {
        max_id = max_id.max(region.id);
        if let RegionKind::RichText(document) = &region.kind {
            for embedded in document.embedded_math() {
                max_id = max_id.max(embedded.id);
            }
        }
    }
    let mut symbolic = binding_pass(worksheet, &evaluation_order, editor);
    let mut next_synthetic = max_id.saturating_add(1);
    let mut used_ids = BTreeSet::new();
    let mut specs = Vec::with_capacity(worksheet.regions().len());
    for region in evaluation_order {
        if disabled.contains(&region.id) || solve_children.contains(&region.id) {
            continue;
        }
        match &region.kind {
            RegionKind::Math(statement) => {
                let spec = if let Some(editor) = editor
                    && let Some(parse_state) = editor.region_parse_state(region.id)
                {
                    let source = editor.region_source(region.id).unwrap_or_default();
                    match parse_state {
                        ParseState::Empty => RegionSpec::empty_math(region.id, source),
                        ParseState::Valid(parsed) => {
                            if matches!(parsed, Statement::Evaluate(_))
                                && editor.region_has_explicit_eval(region.id) == Some(false)
                            {
                                // Bare expressions without `=` render their
                                // expression only (Mathcad Prime behaviour).
                                RegionSpec::empty_math(region.id, source)
                            } else {
                                RegionSpec::math(region.id, source, symbolic.resolve(parsed))
                            }
                        }
                        ParseState::Invalid(_) => {
                            if StructEditor::from_incomplete_source(source).is_some() {
                                RegionSpec::empty_math(region.id, source)
                            } else {
                                RegionSpec::invalid_math(
                                    region.id,
                                    source,
                                    editor
                                        .region_last_valid_statement(region.id)
                                        .map(|statement| symbolic.resolve(statement)),
                                )
                            }
                        }
                    }
                } else {
                    RegionSpec::math(region.id, to_text(statement), symbolic.resolve(statement))
                };
                used_ids.insert(region.id);
                specs.push(spec);
            }
            RegionKind::Text(text) => {
                let source = editor
                    .and_then(|editor| editor.region_text_source(region.id))
                    .unwrap_or(text)
                    .to_string();
                used_ids.insert(region.id);
                specs.push(RegionSpec::text(region.id, source));
            }
            RegionKind::Plot(plot) => {
                let expressions = plot_region_expressions(plot);
                let source = expressions.join("\n");
                specs.push(RegionSpec::plot(region.id, source, expressions));
            }
            RegionKind::RichText(document) => {
                let live_document = editor
                    .and_then(|editor| editor.region_rich_text_document(region.id))
                    .unwrap_or(document);
                let text_id = if used_ids.insert(region.id) {
                    region.id
                } else {
                    unique_spec_id(&mut used_ids, &mut next_synthetic)
                };
                specs.push(RegionSpec::text(text_id, live_document.plain_text()));
                for embedded in live_document.embedded_math() {
                    if embedded.display_only
                        || crate::struct_editor::statement_has_placeholders(embedded.statement)
                    {
                        continue;
                    }
                    let embedded_id = if used_ids.insert(embedded.id) {
                        embedded.id
                    } else {
                        unique_spec_id(&mut used_ids, &mut next_synthetic)
                    };
                    specs.push(RegionSpec::embedded_math(
                        embedded_id,
                        to_text(embedded.statement),
                        symbolic.resolve(embedded.statement),
                    ));
                }
            }
            RegionKind::Table(table) => {
                used_ids.insert(region.id);
                specs.push(RegionSpec::table(
                    region.id,
                    format!("{table:?}"),
                    table.clone(),
                ));
            }
            // Without a name there is nothing to define.
            RegionKind::Control(control) if control.variable.is_empty() => {}
            RegionKind::Control(control) => {
                used_ids.insert(region.id);
                match control_definition(control) {
                    Ok((source, statement)) => {
                        specs.push(RegionSpec::math(region.id, source, statement));
                    }
                    Err(error) => {
                        specs.push(RegionSpec::invalid_math(
                            region.id,
                            format!("{} := <invalid: {error}>", control.variable),
                            None,
                        ));
                    }
                }
            }
            RegionKind::Include(include) => {
                let resolution = include_sheets::resolve_include(
                    base_dir,
                    include,
                    disabled.contains(&region.id),
                );
                for (source, statement) in resolution.definitions {
                    let synthetic_id = unique_spec_id(&mut used_ids, &mut next_synthetic);
                    specs.push(RegionSpec::math(synthetic_id, source, statement));
                }
            }
            RegionKind::SolveBlock(block) => {
                let (live, incomplete) = solve_block_with_live_children(block, editor);
                // An empty or half-written block has no result yet and must
                // not show an error.
                if !incomplete && solve_block_has_solver(&live) {
                    used_ids.insert(region.id);
                    specs.push(RegionSpec::solve_block(region.id, live));
                }
            }
            _ => {}
        }
    }
    specs
}

/// Complete display data built for one worksheet.
#[derive(Debug, Clone, PartialEq)]
pub struct WorksheetDisplays {
    /// Math and text region displays in visible drawing order.
    pub regions: Vec<RegionDisplay>,
    /// Non-math/text document region displays.
    pub document_regions: Vec<DocumentRegionDisplay>,
    /// Disabled region ids (including disabled subtree descendants).
    pub disabled: BTreeSet<u64>,
    /// Pure document layout placements and area metadata.
    pub layout: DocumentLayout,
    /// Definitions of names that already had a meaning, by region.
    pub redefinitions: BTreeMap<u64, Redefinition>,
}

/// Collect math and text regions recursively in insertion order with inherited
/// page indices (area children inherit their container's page).
fn collect_math_text_regions(worksheet: &Worksheet) -> Vec<(&Region, usize)> {
    fn visit<'a>(regions: &'a [Region], page: usize, out: &mut Vec<(&'a Region, usize)>) {
        for region in regions {
            match &region.kind {
                RegionKind::Math(_)
                | RegionKind::Text(_)
                | RegionKind::RichText(_)
                | RegionKind::Plot(_) => {
                    out.push((region, page));
                }
                RegionKind::Area(area) => visit(&area.children, page, out),
                RegionKind::SolveBlock(block) => {
                    for child in &block.children {
                        visit(std::slice::from_ref(&child.region), page, out);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for region in worksheet.regions() {
        let page = worksheet.region_page(region.id).unwrap_or(0);
        match &region.kind {
            RegionKind::Math(_)
            | RegionKind::Text(_)
            | RegionKind::RichText(_)
            | RegionKind::Plot(_) => {
                out.push((region, page));
            }
            RegionKind::Area(area) => visit(&area.children, page, &mut out),
            RegionKind::SolveBlock(block) => {
                for child in &block.children {
                    visit(std::slice::from_ref(&child.region), page, &mut out);
                }
            }
            _ => {}
        }
    }
    out
}

fn solve_block_with_live_children(
    block: &SolveBlock,
    editor: Option<&EditorSession>,
) -> (SolveBlock, bool) {
    let mut live = block.clone();
    let Some(editor) = editor else {
        return (live, false);
    };
    let mut incomplete = false;
    live.children.retain_mut(|child| {
        if !matches!(child.region.kind, RegionKind::Math(_)) {
            return true;
        }
        match editor.region_parse_state(child.region.id) {
            Some(ParseState::Empty) => {
                incomplete = true;
                false
            }
            Some(ParseState::Valid(parsed)) => {
                child.region.kind = RegionKind::Math(parsed.clone());
                true
            }
            Some(ParseState::Invalid(_)) => {
                incomplete = true;
                false
            }
            None => true,
        }
    });
    (live, incomplete)
}

fn solve_block_has_solver(block: &SolveBlock) -> bool {
    block.children.iter().any(|child| {
        if child.role != SolveBlockRole::Solver {
            return false;
        }
        match &child.region.kind {
            RegionKind::Math(Statement::Evaluate(_)) => true,
            RegionKind::Math(Statement::Define { expr, .. }) => {
                matches!(expr, Expr::Call { .. })
            }
            _ => false,
        }
    })
}

/// Size of a plot's block around content of this size.
fn plot_bounds(content_width: f32, content_height: f32) -> Size {
    Size {
        width: (content_width + 2.0 * REGION_PADDING).max(24.0),
        height: (content_height + 2.0 * REGION_PADDING).max(20.0),
    }
}

/// Render a solve block's result inline beside its solver
/// (`Find(x) = 3`), matching the ordinary evaluated-region look.
fn add_solver_result(
    worksheet: &Worksheet,
    evaluations: &BTreeMap<RegionId, RegionEvaluation>,
    solve_results: &BTreeMap<u64, Result<SolveBlockEvaluation, String>>,
    room: &Room,
    display: &mut RegionDisplay,
) {
    let Some((block_id, SolveBlockRole::Solver)) = solve_block_role_of(worksheet, display.id)
    else {
        return;
    };
    let Some(result) = solve_results.get(&block_id) else {
        return;
    };
    let calculated = evaluations.get(&block_id).map(|block| block.state);
    if let RegionDisplayKind::Math {
        layout,
        outcome,
        parse_error,
        editing,
        eval_state,
        result_embedded,
        look,
        ..
    } = &mut display.kind
    {
        match result {
            Ok(evaluation) => {
                *outcome = (!evaluation.result_text.is_empty())
                    .then(|| EvalOutcome::Value(evaluation.result_text.clone()));
                *eval_state = calculated.unwrap_or(RegionState::Ok);
            }
            Err(error) => {
                *outcome = Some(EvalOutcome::Error(format!("error: {error}")));
                *eval_state = RegionState::Error;
            }
        }
        embed_result(layout, outcome.as_ref(), result_embedded, look);
        // The result needs room, too.
        display.bounds = math_region_size(
            layout,
            outcome.as_ref(),
            parse_error.as_ref(),
            *editing,
            look,
            limited_size(worksheet, display.id, room),
            *result_embedded,
        );
    }
}

/// Size a block was given by hand, as far as there is room for it.
fn limited_size(worksheet: &Worksheet, id: u64, room: &Room) -> Option<DocSize> {
    worksheet.region_size(id).map(|size| DocSize {
        width: room.limit_width(size.width),
        height: room.limit_height(size.height),
    })
}

/// Size of a plot region's content, falling back to the default of its kind.
fn plot_content_size(worksheet: &Worksheet, region_id: u64, plot: &PlotRegion) -> (f32, f32) {
    let (default_width, default_height) = default_plot_size(plot.plot.kind);
    let explicit = worksheet.region_size(region_id);
    let content_width = explicit.map_or(default_width, |size| {
        let width = finite_positive(size.width);
        if width > 0.0 { width } else { default_width }
    });
    let content_height = explicit.map_or(default_height, |size| {
        let height = finite_positive(size.height);
        if height > 0.0 { height } else { default_height }
    });
    (content_width, content_height)
}

/// Outcomes of the solve blocks as the engine calculated them, with the results
/// in the current number format.
fn solve_block_results(
    evaluations: &BTreeMap<RegionId, RegionEvaluation>,
    worksheet: &Worksheet,
    opts: &FormatOptions,
) -> BTreeMap<u64, Result<SolveBlockEvaluation, String>> {
    let order = worksheet.evaluation_order();
    let blocks = order
        .iter()
        .filter(|region| matches!(region.kind, RegionKind::SolveBlock(_)));
    blocks
        .filter_map(|region| {
            let evaluation = evaluations.get(&region.id)?;
            let result = match (&evaluation.solution, evaluation.result.as_ref()?) {
                (Some(solution), Ok(_)) => {
                    let mut solution = SolveBlockEvaluation::clone(solution);
                    solution.result_text = solution.shown.text(opts);
                    Ok(solution)
                }
                (_, Err(EvalError::InvalidArgument(error))) => Err(error.clone()),
                (_, Err(error)) => Err(error.to_string()),
                (None, Ok(_)) => return None,
            };
            Some((region.id, result))
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn build_region_display(
    worksheet: &Worksheet,
    region: &Region,
    page: usize,
    editor: Option<&EditorSession>,
    evaluations: &BTreeMap<RegionId, RegionEvaluation>,
    opts: &FormatOptions,
    unit_system: UnitSystemSetting,
    disabled: &BTreeSet<u64>,
    order: &ReadingOrder<'_>,
    plots: &mut HashMap<u64, PlotRenderData>,
    room: &Room,
    cache: &mut DisplayCache,
) -> Option<(RegionDisplay, Size)> {
    let is_disabled = disabled.contains(&region.id);
    match &region.kind {
        RegionKind::Math(statement) => {
            let look = MathLook::new(&worksheet.math_format, &region.math_format);
            let look = if room.scale < 1.0 {
                look.scaled(room.scale)
            } else {
                look
            };
            let evaluation = evaluations.get(&region.id);
            let mut eval_state = if is_disabled {
                RegionState::Empty
            } else {
                evaluation.map_or(RegionState::NotRun, |item| item.state)
            };
            let (
                source,
                mut effective_statement,
                parse_error,
                editing,
                empty_source,
                incomplete_editor,
            ) = if let Some(editor) = editor {
                let source = editor
                    .region_source(region.id)
                    .map(str::to_string)
                    .unwrap_or_else(|| to_text(statement));
                let parse_state = editor.region_parse_state(region.id);
                let editing = editor.active_region() == Some(region.id);
                match parse_state {
                    Some(ParseState::Empty) => (source, None, None, editing, true, None),
                    Some(ParseState::Valid(parsed)) => {
                        (source, Some(parsed.clone()), None, editing, false, None)
                    }
                    Some(ParseState::Invalid(diagnostic)) => {
                        if let Some(incomplete) = StructEditor::from_incomplete_source(&source) {
                            (source, None, None, editing, false, Some(incomplete))
                        } else {
                            let last = editor
                                .region_last_valid_statement(region.id)
                                .cloned()
                                .unwrap_or_else(|| statement.clone());
                            (
                                source,
                                Some(last),
                                Some(diagnostic.clone()),
                                editing,
                                false,
                                None,
                            )
                        }
                    }
                    None => (source, Some(statement.clone()), None, editing, false, None),
                }
            } else {
                (
                    to_text(statement),
                    Some(statement.clone()),
                    None,
                    false,
                    false,
                    None,
                )
            };
            if incomplete_editor.is_some() {
                eval_state = RegionState::Empty;
            }
            let evaluating = effective_statement
                .as_ref()
                .is_some_and(Statement::shows_value);
            let display_unit = region.display_unit.as_deref();
            let active_format = effective_region_result_format(worksheet, region.id, opts);
            let explicit_eval = editor
                .and_then(|editor| editor.region_has_explicit_eval(region.id))
                .unwrap_or(true)
                && evaluating;
            let mut outcome = None;
            let mut result_matrix = None;
            let mut result_embedded = false;
            let mut symbolic_result = None;
            if !is_disabled {
                match &effective_statement {
                    Some(statement @ Statement::SymbolicChain { .. }) => {
                        let seeds = order.seeds.get(&region.id).unwrap_or(&order.final_seeds);
                        match cache.symbolic(region.id, statement, seeds) {
                            Ok(text) => {
                                symbolic_result = Some(text.clone());
                                if let Some(numeric) = statement.chained_numeric() {
                                    (outcome, result_matrix) = outcome_from_evaluation_with_format(
                                        true,
                                        evaluation,
                                        numeric.unit_text().as_deref(),
                                        unit_system,
                                        &active_format,
                                    );
                                } else if evaluation.is_none_or(|evaluation| {
                                    matches!(
                                        evaluation.result,
                                        None | Some(
                                            Ok(_)
                                                | Err(EvalError::UndefinedVariable(_)
                                                    | EvalError::UnknownFunction(_))
                                        )
                                    )
                                }) {
                                    // `a := (x + 1)^2 → expand` is complete
                                    // without a number for `x`.
                                    outcome = Some(EvalOutcome::Value(text));
                                    if eval_state == RegionState::Error {
                                        eval_state = RegionState::Ok;
                                    }
                                } else {
                                    (outcome, _) = outcome_from_evaluation_with_format(
                                        false,
                                        evaluation,
                                        None,
                                        unit_system,
                                        &active_format,
                                    );
                                }
                                result_embedded = !outcome.as_ref().is_some_and(|outcome| {
                                    outcome.is_error() || outcome.stale_was_error()
                                });
                            }
                            Err(message) => {
                                outcome = Some(EvalOutcome::Error(format!("error: {message}")));
                                eval_state = RegionState::Error;
                            }
                        }
                    }
                    Some(statement @ Statement::SymbolicEval { .. }) => {
                        let seeds = order.seeds.get(&region.id).unwrap_or(&order.final_seeds);
                        match cache.symbolic(region.id, statement, seeds) {
                            Ok(text) => {
                                let parseable = symbolic_result_expr(&text).is_some();
                                symbolic_result = Some(text.clone());
                                outcome = Some(EvalOutcome::Value(text));
                                result_embedded = parseable;
                                eval_state = RegionState::Ok;
                            }
                            Err(message) => {
                                outcome = Some(EvalOutcome::Error(format!("error: {message}")));
                                eval_state = RegionState::Error;
                            }
                        }
                    }
                    Some(Statement::ShownDefinition { numeric, .. }) => {
                        (outcome, result_matrix) = outcome_from_evaluation_with_format(
                            true,
                            evaluation,
                            numeric.unit_text().as_deref(),
                            unit_system,
                            &active_format,
                        );
                        result_embedded = !outcome
                            .as_ref()
                            .is_some_and(|outcome| outcome.is_error() || outcome.stale_was_error());
                    }
                    Some(Statement::Evaluate(_)) if explicit_eval => {
                        let (computed, grid) = outcome_from_evaluation_with_format(
                            true,
                            evaluation,
                            display_unit,
                            unit_system,
                            &active_format,
                        );
                        outcome = computed;
                        result_matrix = grid;
                        result_embedded = result_matrix.is_some();
                    }
                    Some(Statement::Evaluate(_)) => {}
                    Some(_) => {
                        let (computed, _) = outcome_from_evaluation_with_format(
                            false,
                            evaluation,
                            display_unit,
                            unit_system,
                            &active_format,
                        );
                        outcome = computed;
                    }
                    None => {}
                }
            }
            let mut layout = if let Some(incomplete) = &incomplete_editor {
                let shaper = look.shaper(&MathFontShaper);
                let (layout_box, _) = incomplete.to_layout_box_with_eval_and_units(
                    &look.layout_style(),
                    &shaper,
                    None,
                    None,
                );
                MathLayout {
                    head: None,
                    body: layout_box,
                }
            } else if empty_source || effective_statement.is_none() {
                placeholder_math_layout()
            } else {
                let display_only = region.disable_calc;
                let defined = order.names_at(region.id, region_statement(region, editor));
                let statement = effective_statement
                    .take()
                    .unwrap_or_else(|| statement.clone());
                let chained = statement.chained_numeric().is_some();
                let inputs = MathInputs {
                    look: look.clone(),
                    statement,
                    source: editor
                        .filter(|editor| {
                            editor.region_source_is_synthetic(region.id) == Some(false)
                        })
                        .map(|_| source.clone()),
                    symbolic_result: symbolic_result.clone(),
                    matrix_result: result_matrix.clone(),
                    chained_outcome: outcome.clone().filter(|_| chained),
                };
                let is_unit = |name: &str| {
                    !display_only
                        && mathcrab_core::lookup_unit_info(name).is_some()
                        && !defined.contains(name)
                };
                cache.math(region.id, inputs, &is_unit, |inputs, is_unit| {
                    math_layout(
                        &inputs.look,
                        &inputs.statement,
                        inputs.source.as_deref(),
                        inputs.symbolic_result.as_deref(),
                        inputs.matrix_result.as_ref(),
                        inputs.chained_outcome.as_ref(),
                        is_unit,
                    )
                })
            };
            embed_result(&mut layout, outcome.as_ref(), &mut result_embedded, &look);
            let bounds = math_region_size(
                &layout,
                outcome.as_ref(),
                parse_error.as_ref(),
                editing,
                &look,
                limited_size(worksheet, region.id, room),
                result_embedded,
            );
            Some((
                RegionDisplay {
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
                        result_matrix,
                        result_embedded,
                        symbolic_result,
                        evaluating,
                        look,
                    },
                },
                bounds,
            ))
        }
        RegionKind::Text(text) => {
            let display_text = editor
                .and_then(|editor| editor.region_text_source(region.id))
                .unwrap_or(text)
                .to_string();
            let editing = editor.is_some_and(|editor| editor.active_region() == Some(region.id));
            let explicit = worksheet.region_size(region.id);
            let explicit_width =
                explicit_text_width(worksheet, region.id).map(|width| room.limit_width(width));
            let wrap_width = room.limit_width(explicit_width.unwrap_or(DEFAULT_TEXT_WIDTH));
            let lines = crate::text_layout::wrap_text_with_measurer(
                &display_text,
                wrap_width,
                TEXT_FONT_SIZE,
                &crate::system_fonts::SystemTextMeasurer,
            );
            let width = explicit_width.unwrap_or_else(|| {
                auto_text_width(lines.iter().map(|line| line.width).fold(0.0, f32::max))
                    .min(wrap_width)
            });
            let content_height = lines.len().max(1) as f32 * TEXT_LINE_HEIGHT;
            let explicit_height =
                explicit.map_or(0.0, |size| room.limit_height(finite_positive(size.height)));
            let bounds = Size {
                width: (width + 2.0 * REGION_PADDING).max(24.0),
                height: (content_height.max(explicit_height) + 2.0 * REGION_PADDING).max(20.0),
            };
            Some((
                RegionDisplay {
                    id: region.id,
                    page,
                    pos: region.pos,
                    bounds,
                    kind: RegionDisplayKind::Text {
                        text: display_text,
                        editing,
                    },
                },
                bounds,
            ))
        }
        RegionKind::Plot(plot) => {
            let (content_width, content_height) = plot_content_size(worksheet, region.id, plot);
            let content_width = room.limit_width(content_width);
            let content_height = room.limit_height(content_height);
            let render = plots.remove(&region.id)?;
            let bounds = plot_bounds(content_width, content_height);
            Some((
                RegionDisplay {
                    id: region.id,
                    page,
                    pos: region.pos,
                    bounds,
                    kind: RegionDisplayKind::Plot {
                        plot: plot.clone(),
                        render,
                    },
                },
                bounds,
            ))
        }
        RegionKind::RichText(document) => {
            let live_document = editor
                .and_then(|editor| editor.region_rich_text_document(region.id))
                .unwrap_or(document)
                .clone();
            let editing = editor.is_some_and(|editor| editor.active_region() == Some(region.id));
            let explicit = worksheet.region_size(region.id);
            let explicit_width =
                explicit_text_width(worksheet, region.id).map(|width| room.limit_width(width));
            let wrap_width = room.limit_width(explicit_width.unwrap_or(DEFAULT_TEXT_WIDTH));
            let mut outcomes = BTreeMap::new();
            let mut embedded_results = BTreeMap::new();
            let active_format = effective_region_result_format(worksheet, region.id, opts);
            for embedded in live_document.embedded_math() {
                let shows_result = embedded.statement.shows_value();
                let unit = embedded
                    .statement
                    .chained_numeric()
                    .and_then(NumericEval::unit_text);
                let outcome = if is_disabled
                    || embedded.display_only
                    || crate::struct_editor::statement_has_placeholders(embedded.statement)
                {
                    None
                } else {
                    outcome_from_evaluation_with_format(
                        shows_result,
                        evaluations.get(&embedded.id),
                        unit.as_deref(),
                        unit_system,
                        &active_format,
                    )
                    .0
                };
                if let Some(outcome) = &outcome {
                    embedded_results.insert(embedded.id, outcome.embedded_text());
                }
                outcomes.insert(embedded.id, outcome);
            }
            let content = cache.text_size(
                region.id,
                &live_document,
                wrap_width,
                embedded_results,
                |embedded_results| {
                    let layout = crate::rich_text_editor::layout_rich_text(
                        &live_document,
                        wrap_width,
                        TEXT_FONT_SIZE,
                        &crate::system_fonts::CatalogTextMeasurer,
                        &crate::rich_text_editor::RichTextLayoutOptions {
                            embedded_results,
                            active_embedded: None,
                            skip_caret_stops: true,
                        },
                    );
                    Size {
                        width: rich_text_line_width(&live_document, &layout, wrap_width),
                        height: layout.height,
                    }
                },
            );
            // Inline math being edited is laid out live and may outgrow the
            // committed content, so its region keeps the full wrap width.
            let editing_inline_math = editing
                && editor
                    .and_then(EditorSession::active_rich_text_editor)
                    .is_some_and(|editor| editor.embedded_edit().is_some());
            let width = explicit_width.unwrap_or_else(|| {
                if editing_inline_math {
                    wrap_width
                } else {
                    auto_text_width(content.width).min(wrap_width)
                }
            });
            let content_height = content.height.max(TEXT_LINE_HEIGHT);
            let explicit_height =
                explicit.map_or(0.0, |size| room.limit_height(finite_positive(size.height)));
            let bounds = Size {
                width: (width + 2.0 * REGION_PADDING).max(24.0),
                height: (content_height.max(explicit_height) + 2.0 * REGION_PADDING).max(20.0),
            };
            Some((
                RegionDisplay {
                    id: region.id,
                    page,
                    pos: region.pos,
                    bounds,
                    kind: RegionDisplayKind::RichText {
                        document: live_document,
                        outcomes,
                        editing,
                    },
                },
                bounds,
            ))
        }
        _ => None,
    }
}

/// Build complete display models with explicit page margins.
pub fn build_worksheet_displays_with_margins(
    worksheet: &Worksheet,
    editor: Option<&EditorSession>,
    evaluations: &BTreeMap<RegionId, RegionEvaluation>,
    opts: &FormatOptions,
    margins: Margins,
) -> WorksheetDisplays {
    build_worksheet_displays_with_margins_and_base(
        worksheet,
        editor,
        evaluations,
        opts,
        margins,
        None,
    )
}

/// Build complete display models with explicit page margins and a worksheet
/// folder for include status resolution.
#[allow(clippy::too_many_arguments)]
pub fn build_worksheet_displays_with_margins_and_base(
    worksheet: &Worksheet,
    editor: Option<&EditorSession>,
    evaluations: &BTreeMap<RegionId, RegionEvaluation>,
    opts: &FormatOptions,
    margins: Margins,
    base_dir: Option<&Path>,
) -> WorksheetDisplays {
    build_worksheet_displays_cached(
        worksheet,
        editor,
        evaluations,
        opts,
        margins,
        base_dir,
        &mut DisplayCache::default(),
    )
}

/// Build complete display models, reusing the results `cache` holds for
/// regions whose inputs did not change.
#[allow(clippy::too_many_arguments)]
fn build_worksheet_displays_cached(
    worksheet: &Worksheet,
    editor: Option<&EditorSession>,
    evaluations: &BTreeMap<RegionId, RegionEvaluation>,
    opts: &FormatOptions,
    margins: Margins,
    base_dir: Option<&Path>,
    cache: &mut DisplayCache,
) -> WorksheetDisplays {
    let disabled = disabled_region_ids(worksheet);
    let unit_system = UnitSystemSetting::from_worksheet(worksheet);
    let order = ReadingOrder::new(worksheet, editor);
    let solve_results = solve_block_results(evaluations, worksheet, opts);
    let regions = collect_math_text_regions(worksheet);
    let shown: HashSet<u64> = regions.iter().map(|(region, _)| region.id).collect();
    cache.retain(|id| shown.contains(&id));
    let mut plots = HashMap::new();
    let build = |region: &Region,
                 page: usize,
                 plots: &mut HashMap<u64, PlotRenderData>,
                 room: &Room,
                 cache: &mut DisplayCache| {
        let (mut display, _) = build_region_display(
            worksheet,
            region,
            page,
            editor,
            evaluations,
            opts,
            unit_system,
            &disabled,
            &order,
            plots,
            room,
            cache,
        )?;
        add_solver_result(worksheet, evaluations, &solve_results, room, &mut display);
        Some(display)
    };

    // Plots have the size they were given. Everything else is as large as its
    // content, so it is built before anyone knows how much room there is.
    let mut measured = BTreeMap::new();
    let mut built = HashMap::new();
    for &(region, page) in &regions {
        if let RegionKind::Plot(plot) = &region.kind {
            let (width, height) = plot_content_size(worksheet, region.id, plot);
            measured.insert(region.id, plot_bounds(width, height));
        } else if let Some(display) = build(region, page, &mut plots, &Room::UNLIMITED, cache) {
            measured.insert(region.id, display.bounds);
            built.insert(region.id, display);
        }
    }
    let margins = Margins::of_worksheet(worksheet, margins);
    let wanted = stored_layout(worksheet, &measured, margins, false);
    let margins = if worksheet.margins_fitted {
        margins
    } else {
        writing_area::fitted_margins(worksheet, &wanted, margins)
    };
    let mut rooms = writing_area::rooms(worksheet, &wanted, margins);
    if regions
        .iter()
        .any(|(region, _)| matches!(region.kind, RegionKind::Plot(_)))
    {
        walk_plot_scopes(worksheet, evaluations, editor, base_dir, |id, plot, env| {
            let (width, height) = plot_content_size(worksheet, id, plot);
            let room = rooms.get(&id).copied().unwrap_or(Room::UNLIMITED);
            let size = (room.limit_width(width), room.limit_height(height));
            plots.insert(id, cache.plot(id, plot, env, size));
        });
    }
    let mut base_displays = Vec::with_capacity(regions.len());
    for &(region, page) in &regions {
        let room = rooms.entry(region.id).or_insert(Room::UNLIMITED);
        let mut display = match built.remove(&region.id) {
            Some(display) => display,
            None => match build(region, page, &mut plots, room, cache) {
                Some(display) => display,
                None => continue,
            },
        };
        // Scripts do not shrink evenly, so math may need another look.
        for _ in 0..3 {
            if !room.is_exceeded_by(display.bounds) {
                break;
            }
            let is_math = matches!(region.kind, RegionKind::Math(_));
            if is_math {
                *room = room.shrunk_for(display.bounds);
            }
            if let Some(smaller) = build(region, page, &mut plots, room, cache.fitted()) {
                display = smaller;
            }
            if !is_math {
                break;
            }
        }
        measured.insert(region.id, display.bounds);
        base_displays.push(display);
    }
    let layout = compute_layout(worksheet, &measured, margins);
    let mut error_ids: BTreeSet<u64> = BTreeSet::new();
    for display in &base_displays {
        let has_error = match &display.kind {
            RegionDisplayKind::Math {
                outcome,
                parse_error,
                eval_state,
                ..
            } => {
                parse_error.is_some()
                    || *eval_state == RegionState::Error
                    || outcome.as_ref().is_some_and(EvalOutcome::is_error)
                    || outcome.as_ref().is_some_and(EvalOutcome::stale_was_error)
            }
            RegionDisplayKind::Plot { render, .. } => render.error.is_some(),
            RegionDisplayKind::RichText { outcomes, .. } => outcomes
                .values()
                .any(|outcome| outcome.as_ref().is_some_and(EvalOutcome::is_error)),
            RegionDisplayKind::Text { .. } => false,
        };
        if has_error {
            error_ids.insert(display.id);
        }
    }
    for (id, result) in &solve_results {
        if result.is_err() {
            error_ids.insert(*id);
        }
    }
    let include_statuses: BTreeMap<u64, IncludeStatus> =
        include_sheets::include_statuses(worksheet, base_dir);
    let mut regions = Vec::with_capacity(base_displays.len());
    for mut display in base_displays {
        if let Some(placement) = layout.placement(display.id) {
            if placement.hidden {
                continue;
            }
            display.pos = placement.pos;
            display.bounds = placement.bounds;
        }
        regions.push(display);
    }
    let document_regions = build_document_region_displays_with_statuses(
        worksheet,
        &layout,
        &solve_results,
        &error_ids,
        &include_statuses,
    );
    WorksheetDisplays {
        regions,
        document_regions,
        disabled: layout.disabled.clone(),
        layout,
        redefinitions: order.redefinitions,
    }
}

/// Build complete display models with the default one-inch page margins.
pub fn build_worksheet_displays(
    worksheet: &Worksheet,
    editor: Option<&EditorSession>,
    evaluations: &BTreeMap<RegionId, RegionEvaluation>,
    opts: &FormatOptions,
) -> WorksheetDisplays {
    build_worksheet_displays_with_margins(
        worksheet,
        editor,
        evaluations,
        opts,
        Margins::uniform(DEFAULT_MARGIN_PT),
    )
}

/// Sync live solve-block child math sources into `worksheet` before saving.
///
/// `materialize_worksheet_for_save` handles top-level and area-nested math
/// regions; solve-block children need the same live editor treatment. Empty
/// placeholder children are dropped from the saved copy and their ids are
/// returned so callers can clean their editor entries after a successful save.
pub fn materialize_solve_block_sources(
    worksheet: &mut Worksheet,
    editor: &EditorSession,
) -> Vec<u64> {
    fn visit_region(region: &mut Region, editor: &EditorSession, removed: &mut Vec<u64>) {
        match &mut region.kind {
            RegionKind::Area(area) => {
                for child in &mut area.children {
                    visit_region(child, editor, removed);
                }
            }
            RegionKind::SolveBlock(block) => {
                block.children.retain_mut(|child| {
                    visit_region(&mut child.region, editor, removed);
                    if let RegionKind::Math(statement) = &mut child.region.kind {
                        match editor.region_parse_state(child.region.id) {
                            Some(ParseState::Empty) => {
                                removed.push(child.region.id);
                                return false;
                            }
                            Some(ParseState::Valid(parsed)) => {
                                *statement = parsed.clone();
                            }
                            Some(ParseState::Invalid(_)) | None => {}
                        }
                    }
                    true
                });
            }
            _ => {}
        }
    }
    let top_ids: Vec<u64> = worksheet.regions().iter().map(|region| region.id).collect();
    let mut removed = Vec::new();
    for id in top_ids {
        if let Some(region) = worksheet.region_mut(id) {
            visit_region(region, editor, &mut removed);
        }
    }
    removed
}

fn unique_spec_id(used_ids: &mut BTreeSet<u64>, next_synthetic: &mut u64) -> u64 {
    let mut candidate = *next_synthetic;
    loop {
        if used_ids.insert(candidate) {
            *next_synthetic = candidate.checked_add(1).unwrap_or(1);
            return candidate;
        }
        candidate = candidate.checked_add(1).unwrap_or(1);
    }
}

/// Evaluate all regions of a worksheet in reading order and build display data.
///
/// Definitions and evaluated expressions share one `mathcrab_core::Environment`
/// in reading order (top-to-bottom, then left-to-right), preserving existing
/// worksheet semantics. Parse/evaluation failures attach to the affected
/// region only and never abort the pass.
pub fn evaluate_worksheet(worksheet: &Worksheet) -> Vec<RegionDisplay> {
    let specs = region_specs(worksheet, None);
    let evaluations = full_recompute_with_settings(&specs, worksheet.calculation);
    let opts = default_format_options(worksheet);
    build_worksheet_displays(worksheet, None, &evaluations, &opts).regions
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
    let evaluations = full_recompute_with_settings(&specs, worksheet.calculation);
    let opts = default_format_options(worksheet);
    build_worksheet_displays(worksheet, Some(editor), &evaluations, &opts).regions
}

/// Build full worksheet displays using a persistent incremental engine and
/// explicit margins/settings, optionally deferring evaluation for Auto
/// Calculation off.
pub fn evaluate_worksheet_with_engine_config(
    worksheet: &Worksheet,
    editor: &EditorSession,
    engine: &mut IncrementalEngine,
    opts: &FormatOptions,
    margins: Margins,
    evaluate: bool,
) -> WorksheetDisplays {
    evaluate_worksheet_with_engine_config_and_base(
        worksheet, editor, engine, opts, margins, evaluate, None,
    )
}

/// Build full worksheet displays using a persistent incremental engine, an
/// explicit worksheet folder for includes/IO, and optional deferred evaluation.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_worksheet_with_engine_config_and_base(
    worksheet: &Worksheet,
    editor: &EditorSession,
    engine: &mut IncrementalEngine,
    opts: &FormatOptions,
    margins: Margins,
    evaluate: bool,
    base_dir: Option<&Path>,
) -> WorksheetDisplays {
    engine.set_calculation_settings(worksheet.calculation);
    engine.set_io_policy(io_policy_for_base_dir(base_dir));
    let specs = region_specs_with_base(worksheet, Some(editor), base_dir);
    if evaluate {
        engine.sync(&specs);
    } else {
        engine.prepare_snapshot(&specs);
    }
    let evaluations = engine.evaluations_snapshot();
    build_worksheet_displays_cached(
        worksheet,
        Some(editor),
        &evaluations,
        opts,
        margins,
        base_dir,
        &mut engine.display,
    )
}

/// Sync a persistent [`IncrementalEngine`] against the worksheet/editor and
/// build display data from its cached evaluations.
pub fn evaluate_worksheet_with_engine(
    worksheet: &Worksheet,
    editor: &EditorSession,
    engine: &mut IncrementalEngine,
) -> Vec<RegionDisplay> {
    let opts = default_format_options(worksheet);
    evaluate_worksheet_with_engine_config(
        worksheet,
        editor,
        engine,
        &opts,
        Margins::uniform(DEFAULT_MARGIN_PT),
        true,
    )
    .regions
}

/// Sync a persistent [`IncrementalEngine`] against the worksheet/editor and
/// build display data from its cached evaluations using explicit formatting
/// options and per-region display-unit overrides.
pub fn evaluate_worksheet_with_engine_and_options(
    worksheet: &Worksheet,
    editor: &EditorSession,
    engine: &mut IncrementalEngine,
    opts: &FormatOptions,
) -> Vec<RegionDisplay> {
    evaluate_worksheet_with_engine_config(
        worksheet,
        editor,
        engine,
        opts,
        Margins::uniform(DEFAULT_MARGIN_PT),
        true,
    )
    .regions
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
    let opts = default_format_options(worksheet);
    build_worksheet_displays(worksheet, editor, evaluations, &opts).regions
}

/// Build display data from precomputed engine evaluations with explicit
/// [`FormatOptions`] and per-region display-unit overrides.
pub fn evaluate_worksheet_with_options(
    worksheet: &Worksheet,
    editor: Option<&EditorSession>,
    evaluations: &BTreeMap<RegionId, RegionEvaluation>,
    opts: &FormatOptions,
) -> Vec<RegionDisplay> {
    build_worksheet_displays(worksheet, editor, evaluations, opts).regions
}

/// Build complete display models for a worksheet without live editor state.
pub fn worksheet_displays(worksheet: &Worksheet, margins: Margins) -> WorksheetDisplays {
    let specs = region_specs(worksheet, None);
    let evaluations = full_recompute_with_settings(&specs, worksheet.calculation);
    let opts = default_format_options(worksheet);
    build_worksheet_displays_with_margins(worksheet, None, &evaluations, &opts, margins)
}

/// Build complete display models for a worksheet with an editor session.
pub fn worksheet_displays_with_editor(
    worksheet: &Worksheet,
    editor: &EditorSession,
    margins: Margins,
) -> WorksheetDisplays {
    let specs = region_specs(worksheet, Some(editor));
    let evaluations = full_recompute_with_settings(&specs, worksheet.calculation);
    let opts = default_format_options(worksheet);
    build_worksheet_displays_with_margins(worksheet, Some(editor), &evaluations, &opts, margins)
}

/// Build complete display models from a persistent engine, honoring automatic
/// calculation on/off.
pub fn worksheet_displays_with_engine_config(
    worksheet: &Worksheet,
    editor: &EditorSession,
    engine: &mut IncrementalEngine,
    opts: &FormatOptions,
    margins: Margins,
    evaluate: bool,
) -> WorksheetDisplays {
    worksheet_displays_with_engine_config_and_base(
        worksheet, editor, engine, opts, margins, evaluate, None,
    )
}

/// Build complete display models from a persistent engine with an explicit
/// worksheet folder for include resolution and sandboxed file I/O.
#[allow(clippy::too_many_arguments)]
pub fn worksheet_displays_with_engine_config_and_base(
    worksheet: &Worksheet,
    editor: &EditorSession,
    engine: &mut IncrementalEngine,
    opts: &FormatOptions,
    margins: Margins,
    evaluate: bool,
    base_dir: Option<&Path>,
) -> WorksheetDisplays {
    evaluate_worksheet_with_engine_config_and_base(
        worksheet, editor, engine, opts, margins, evaluate, base_dir,
    )
}

/// Page layout helper honoring the worksheet's page/draft view mode.
///
/// Both modes keep page-local region coordinates unchanged; draft mode removes
/// the inter-page gap so pages read as a continuous sheet.
pub fn page_layouts_for_mode(pages: &[Page], mode: PageViewMode) -> Vec<PageLayout> {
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
        y += height
            + match mode {
                PageViewMode::Page => PAGE_GAP,
                PageViewMode::Draft => 0.0,
            };
    }
    layouts
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_document::{Position, RegionKind, Worksheet};
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn values_sit_inline_on_the_expression_baseline() {
        let lines = math_line_layout(
            40.0,
            30.0,
            18.0,
            MATH_FONT_SIZE,
            false,
            false,
            Some(ResultPlacement::Inline),
        );
        let origin = lines.result_origin.expect("inline result");
        assert_eq!(origin.x, 40.0 + RESULT_GAP);
        assert_eq!(lines.result_baseline, Some(18.0));
        assert_eq!(lines.result_font_size, MATH_FONT_SIZE);
        // No extra line below the expression.
        assert_eq!(lines.total_height, 30.0);

        let editing = math_line_layout(
            40.0,
            30.0,
            18.0,
            MATH_FONT_SIZE,
            true,
            false,
            Some(ResultPlacement::Inline),
        );
        assert_eq!(editing.result_baseline, Some(18.0));
        assert!(editing.source_y.unwrap() >= 30.0, "source line goes below");
    }

    #[test]
    fn errors_go_on_a_small_line_below() {
        let lines = math_line_layout(
            40.0,
            30.0,
            18.0,
            MATH_FONT_SIZE,
            false,
            true,
            Some(ResultPlacement::Below),
        );
        let origin = lines.result_origin.expect("error line");
        assert_eq!(origin.x, 0.0);
        assert!(origin.y > lines.diagnostic_y.unwrap());
        assert_eq!(lines.result_font_size, RESULT_FONT_SIZE);
        assert!(lines.total_height > 30.0 + 2.0 * RESULT_LINE_HEIGHT);
    }

    #[test]
    fn sheet_text_and_placement_per_outcome() {
        let value = EvalOutcome::Value("9".into());
        assert_eq!(value.sheet_text(), "= 9");
        assert_eq!(value.placement(), ResultPlacement::Inline);
        let stale = value.clone().into_stale();
        assert_eq!(stale.sheet_text(), "= 9");
        assert_eq!(
            stale.display_text(),
            "stale: 9",
            "screen readers keep the marker"
        );
        assert_eq!(stale.placement(), ResultPlacement::Inline);
        assert_eq!(EvalOutcome::Pending.sheet_text(), "= …");
        let error = EvalOutcome::Error("undefined".into());
        assert_eq!(error.placement(), ResultPlacement::Below);
        assert_eq!(error.embedded_text(), EMBEDDED_ERROR_TEXT);
        assert_eq!(error.into_stale().placement(), ResultPlacement::Below);
    }

    #[test]
    fn inline_result_widens_the_region_instead_of_adding_a_line() {
        let ws = sample_worksheet();
        let regions = evaluate_worksheet(&ws);
        let region = regions.iter().find(|region| region.id == 1).unwrap();
        let RegionDisplayKind::Math {
            layout, outcome, ..
        } = &region.kind
        else {
            panic!("math region expected");
        };
        assert_eq!(outcome.as_ref().unwrap().sheet_text(), "= 2");
        let LayoutBox::Row(row) = &layout.body else {
            panic!("the result follows the expression: {:?}", layout.body);
        };
        assert_eq!(row.children.len(), 3, "expression, equals sign and result");
        let width = layout.content_width(&LayoutStyle::new(MATH_FONT_SIZE));
        assert!(region.bounds.width >= width + 2.0 * REGION_PADDING - 0.01);
        assert!(
            (region.bounds.height - (layout.content_height() + 2.0 * REGION_PADDING)).abs() < 4.0,
            "height stays close to the expression: {:?}",
            region.bounds
        );
    }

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
    fn zero_explicit_text_width_falls_back_to_default_wrap_width() {
        let mut ws = Worksheet::new("Zero width");
        let id = ws.add(
            Position { x: 20.0, y: 20.0 },
            RegionKind::Text("wrapped text stays on the default width".into()),
        );
        let baseline = evaluate_worksheet(&ws)[0].bounds;
        assert!(ws.set_region_size(
            id,
            Some(mathcrab_document::Size {
                width: 0.0,
                height: 0.0,
            })
        ));
        let zero_sized = evaluate_worksheet(&ws)[0].bounds;
        assert_eq!(zero_sized, baseline);
    }

    #[test]
    fn text_keeps_its_lines_until_it_reaches_the_margin() {
        let text = "Dragging and arrow-moving a text region must keep the same \
                    wrap width and height instead of reflowing on every horizontal step.";
        for rich in [false, true] {
            let mut ws = Worksheet::new("Stable wrap width");
            ws.pages = vec![Page {
                width: 612.0,
                height: 792.0,
            }];
            let kind = if rich {
                RegionKind::RichText(RichTextDocument::from_plain_text(text))
            } else {
                RegionKind::Text(text.to_string())
            };
            let id = ws.add(Position { x: 72.0, y: 72.0 }, kind);
            let mut bounds_at = |x: f32| {
                assert!(ws.set_region_position(id, Position { x, y: 72.0 }));
                evaluate_worksheet(&ws)[0].bounds
            };
            let at_margin = bounds_at(72.0);
            assert_eq!(at_margin, bounds_at(150.0), "rich={rich}");
            assert!(
                at_margin.height > 2.0 * TEXT_LINE_HEIGHT
                    && at_margin.width > DEFAULT_TEXT_WIDTH * 0.5
                    && at_margin.width <= DEFAULT_TEXT_WIDTH + 2.0 * REGION_PADDING,
                "rich={rich} wraps at the default width: {at_margin:?}"
            );
            // Further to the right the lines end at the margin.
            let near_margin = bounds_at(300.0);
            // (half a square of the one-inch margins is split between both).
            assert!(300.0 + near_margin.width <= 612.0 - 68.3, "rich={rich}");
            assert!(near_margin.height > at_margin.height, "rich={rich}");
        }
    }

    #[test]
    fn short_text_moves_to_the_right_side_without_rewrapping() {
        for rich in [false, true] {
            let mut ws = Worksheet::new("Short label");
            let kind = if rich {
                RegionKind::RichText(RichTextDocument::from_plain_text("hi"))
            } else {
                RegionKind::Text("hi".to_string())
            };
            let id = ws.add(Position { x: 72.0, y: 72.0 }, kind);
            let before = evaluate_worksheet(&ws)[0].bounds;
            assert_eq!(before.width, MIN_AUTO_TEXT_WIDTH + 2.0 * REGION_PADDING);

            assert!(crate::worksheet_authoring::move_region_to_doc_point(
                &mut ws,
                id,
                Point { x: 456.0, y: 72.0 },
                before,
            ));
            assert_eq!(
                ws.region(id).unwrap().pos,
                Position { x: 456.0, y: 72.0 },
                "rich={rich}"
            );
            let after = evaluate_worksheet(&ws)[0].bounds;
            assert_eq!(before, after, "rich={rich} keeps its size");
            assert!(456.0 + after.width <= ws.pages[0].width, "rich={rich} fits");
        }
    }

    #[test]
    fn auto_width_text_wraps_identically_inside_its_shrunk_box() {
        let samples = [
            "hi".to_string(),
            String::new(),
            "one\n\ntwo words here\n".to_string(),
            "W".repeat(200),
            "The quick brown fox jumps over the lazy dog, again and again. ".repeat(6),
            format!("start {} end of the paragraph", "iW".repeat(90)),
            "wide      gaps      ".repeat(12),
        ];
        for text in samples {
            let mut ws = Worksheet::new("Shrunk box");
            ws.add(Position::default(), RegionKind::Text(text.clone()));
            let mut rich = RichTextDocument::from_plain_text(&text);
            rich.paragraphs[0].style.indent_level = 1;
            rich.paragraphs[0].style.list_kind = mathcrab_document::ListKind::Bullet;
            ws.add(
                Position { x: 0.0, y: 400.0 },
                RegionKind::RichText(rich.clone()),
            );
            let displays = evaluate_worksheet(&ws);
            let inner = |index: usize| displays[index].bounds.width - 2.0 * REGION_PADDING;

            let plain = |width: f32| {
                crate::text_layout::wrap_text_with_measurer(
                    &text,
                    width,
                    TEXT_FONT_SIZE,
                    &crate::system_fonts::SystemTextMeasurer,
                )
            };
            assert_eq!(plain(DEFAULT_TEXT_WIDTH), plain(inner(0)), "{text:?}");

            let rich_lines = |width: f32| -> Vec<(usize, usize, usize)> {
                crate::rich_text_editor::layout_rich_text(
                    &rich,
                    width,
                    TEXT_FONT_SIZE,
                    &crate::system_fonts::CatalogTextMeasurer,
                    &crate::rich_text_editor::RichTextLayoutOptions::default(),
                )
                .lines
                .iter()
                .map(|line| (line.paragraph, line.flat_start, line.flat_end))
                .collect()
            };
            assert_eq!(
                rich_lines(DEFAULT_TEXT_WIDTH),
                rich_lines(inner(1)),
                "{text:?}"
            );
        }
    }

    #[test]
    fn aligned_rich_text_keeps_the_full_wrap_width() {
        let mut document = RichTextDocument::from_plain_text("hi");
        document.paragraphs[0].style.alignment = TextAlignment::Center;
        let mut ws = Worksheet::new("Centered");
        ws.add(Position::default(), RegionKind::RichText(document));
        assert_eq!(
            evaluate_worksheet(&ws)[0].bounds.width,
            DEFAULT_TEXT_WIDTH + 2.0 * REGION_PADDING
        );
    }

    #[test]
    fn plain_text_bounds_use_real_default_font_metrics() {
        let text = "W".repeat(200);
        let base_lines =
            crate::text_layout::wrap_text(&text, DEFAULT_TEXT_WIDTH, TEXT_FONT_SIZE).len();
        let real_lines = crate::text_layout::wrap_text_with_measurer(
            &text,
            DEFAULT_TEXT_WIDTH,
            TEXT_FONT_SIZE,
            &crate::system_fonts::SystemTextMeasurer,
        )
        .len();
        assert!(
            real_lines > base_lines,
            "wide glyphs need more real-font lines: {real_lines} vs {base_lines}"
        );

        let mut ws = Worksheet::new("Real plain metrics");
        ws.pages = vec![Page {
            width: 612.0,
            height: 792.0,
        }];
        ws.add(Position { x: 72.0, y: 72.0 }, RegionKind::Text(text));
        let bounds = evaluate_worksheet(&ws)[0].bounds;
        let expected_height = real_lines as f32 * TEXT_LINE_HEIGHT + 2.0 * REGION_PADDING;
        assert!(
            (bounds.height - expected_height).abs() < 0.01,
            "bounds height {} should cover {real_lines} real wrapped lines ({expected_height})",
            bounds.height
        );
    }

    #[test]
    fn rich_text_bounds_use_real_default_font_metrics() {
        let document = RichTextDocument::from_plain_text(&"W".repeat(200));
        let options = crate::rich_text_editor::RichTextLayoutOptions {
            skip_caret_stops: true,
            ..Default::default()
        };
        let deterministic = crate::rich_text_editor::layout_rich_text(
            &document,
            DEFAULT_TEXT_WIDTH,
            TEXT_FONT_SIZE,
            &crate::rich_text_editor::DeterministicRichTextMeasurer,
            &options,
        )
        .height;
        let real = crate::rich_text_editor::layout_rich_text(
            &document,
            DEFAULT_TEXT_WIDTH,
            TEXT_FONT_SIZE,
            &crate::system_fonts::CatalogTextMeasurer,
            &options,
        )
        .height;
        assert!(
            real > deterministic,
            "real rich text metrics should be taller for wide glyphs: {real} vs {deterministic}"
        );

        let mut ws = Worksheet::new("Real rich metrics");
        ws.pages = vec![Page {
            width: 612.0,
            height: 792.0,
        }];
        ws.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::RichText(document),
        );
        let bounds = evaluate_worksheet(&ws)[0].bounds;
        let expected_height = real.max(TEXT_LINE_HEIGHT) + 2.0 * REGION_PADDING;
        assert!(
            (bounds.height - expected_height).abs() < 0.01,
            "bounds height {} should cover real rich text height {real}",
            bounds.height
        );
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
        // A bare expression without `=` renders without a phantom result.
        assert!(editor.select_all());
        assert!(editor.insert_text("3 * 3"));
        let regions = evaluate_worksheet_with_editor(&ws, &editor);
        let RegionDisplayKind::Math { outcome, .. } = &regions[0].kind else {
            panic!("expected math region");
        };
        assert_eq!(outcome, &None, "bare expression must not auto-evaluate");

        // Restore a valid explicit evaluation after malformed attempts.
        assert!(editor.select_all());
        assert!(editor.insert_text("3 * 3 ="));
        assert_eq!(
            editor.active_selection(),
            Some(Selection::caret("3 * 3 =".len()))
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

    #[test]
    fn display_unit_override_converts_and_reports_incompatible_units_cleanly() {
        use mathcrab_core::{BinOp, Expr, Statement};
        let mut ws = Worksheet::new("Unit convert");
        let id = ws.add(
            Position { x: 36.0, y: 36.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(Expr::Number(25.0)),
                rhs: Box::new(Expr::Ident("m".into())),
            })),
        );
        let specs = region_specs(&ws, None);
        let evals = crate::recalc::full_recompute(&specs);
        let opts = default_format_options(&ws);

        ws.region_mut(id).unwrap().display_unit = Some("cm".into());
        let displays = evaluate_worksheet_with_options(&ws, None, &evals, &opts);
        let RegionDisplayKind::Math {
            outcome: Some(outcome),
            ..
        } = &displays[0].kind
        else {
            panic!("expected math outcome");
        };
        assert_eq!(outcome, &EvalOutcome::Value("(2.5 · 10³) cm".into()));

        // Incompatible unit yields a clean error outcome instead of panicking.
        ws.region_mut(id).unwrap().display_unit = Some("s".into());
        let displays = evaluate_worksheet_with_options(&ws, None, &evals, &opts);
        let RegionDisplayKind::Math {
            outcome: Some(outcome),
            ..
        } = &displays[0].kind
        else {
            panic!("expected error outcome");
        };
        assert!(outcome.is_error());
    }
}
