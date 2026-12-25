//! Read-only importer for Mathcad `.mcdx` worksheets.
//!
//! An `.mcdx` file is an Open Packaging Conventions (OPC) ZIP archive. The
//! worksheet itself lives in `mathcad/worksheet.xml`; this module locates that
//! part, parses the XML with [`roxmltree`] using namespace-tolerant local names,
//! flattens `<regions>/<region>` elements, and maps them into the document
//! model.
//!
//! # Supported content
//!
//! - Math regions containing the `math50` expression set: literals (`real`
//!   including hex/octal/binary bases, `imag`, `complex`, `str`, `matrix`,
//!   `mixed`), `parens`, unified values (`unitedValue` with
//!   `u:unitMonomial`/`u:unitReference`), ranges, definitions (`define`,
//!   `globalDefine`, `localDefine`), function definitions, applications and
//!   operators, calculus (`integral` with algorithm selection, `derivative`,
//!   `partDerivative` with degree, `summation`, `product`, `limit` with
//!   direction, `gradient`), programming constructs (`program`, `if`/`elseif`/
//!   `alsoif`/`else`, `for`, `while`, `tryCatch`, `return`, `break`,
//!   `continue`), extended operators (`factorial`, `percent`, `conjugate`,
//!   `transpose`, `determinant`, `crossProduct`, `matrow`, `matcol`,
//!   `vectorize`, `vectorSum`, `polar`, `xor`, `elementOf`), symbolic
//!   evaluation (`symEval` plus `command` keyword stacks, including
//!   `<sequence>`-encoded stacked and multi-argument keywords), empty
//!   `<placeholder/>` slots, and solver calls (`Find`, `Minimize`, `Maximize`,
//!   `Minerr`, `Odesolve`, `polyroots`). Bare math expressions, regions marked
//!   `disable-calc`, and incomplete placeholder regions import as display-only
//!   and are not calculated.
//! - Text regions: inline XAML `FlowDocument`/`Section`/`Paragraph`/`Run`
//!   trees or external `*.XamlPackage` parts (via `item-idref`) are mapped to
//!   styled [`crate::RichTextDocument`]s with paragraphs, runs, hyperlinks,
//!   lists, and inline embedded `<math>` regions (`text-caret-position`).
//!   Plain documents without formatting or embedded math continue to map to
//!   [`crate::RegionKind::Text`] for v0 backwards compatibility.
//! - Worksheet regions: math, text, XY/polar/contour/3D `<plot>` definitions,
//!   collapsible `<Area>`, `<pageBreak>`, `<picture>` images (PNG/JPEG),
//!   `<spec-table>` input tables, `<solveblock>` containers, `<reference>`
//!   includes, and `<header>`/`<footer>` regions with dynamic `<fieldText>`
//!   fields.
//! - Package settings: `mathcad/settings/calculation.xml` (`ORIGIN`, `TOL`,
//!   `CTOL`, calculation flags, unit system) and
//!   `mathcad/settings/presentation.xml` (page size, orientation, grid,
//!   page margins, result format, header/footer pagination flags).
//! - Output definitions inside `<excelComponent>` blocks become constant
//!   definitions from their cached `result.xml` results, or from the embedded
//!   Excel workbook range (BIFF8 in its OLE compound file) when no cached
//!   result was saved. They import with an approximated warning because Excel
//!   itself is not evaluated.
//! - Unsupported proprietary controls (`chartComponent`, `oleObject`, Excel
//!   components without readable outputs, scriptable input controls, legacy
//!   `oldAnimation`, `ProtectedItem`) produce structured per-region
//!   [`McdxWarning`] entries in an [`ImportReport`] instead of aborting the
//!   whole file.
//!
//! Mathcad stores region geometry in WPF device-independent pixels (96 per
//! inch); `left`, `top`, `width`, and `height` are converted to document
//! points (72 per inch) with the same `72/96` factor as
//! `Ptc.Wpf.WpfUtils.DipsToPoints`. `left`/`top` are relative to the page body
//! inside the margins and `top` continues across page bodies (Prime's
//! `WorksheetPageManager` derives the page from `top / PageBodyHeight`), so
//! imported top-level regions are paginated and shifted into page-local
//! coordinates using the worksheet margins. Missing coordinates default to
//! `0`; when explicit `width`/`height` are absent for text, plot, and picture
//! regions their rendered `actualWidth`/`actualHeight` values fill the
//! optional [`crate::Size`].
//!
//! # Example
//!
//! ```no_run
//! use mathcrab_document::mcdx::read_mcdx_path;
//!
//! # fn main() -> Result<(), mathcrab_document::McdxError> {
//! let worksheet = read_mcdx_path("worksheet.mcdx")?;
//! println!("{} regions", worksheet.regions().len());
//! # Ok(())
//! # }
//! ```

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranch, ConditionalBranchKind, Expr, IntegralAlgorithm,
    IterationBounds, LimitDirection, LogicalOp, NameLabel, NumericEval, PRIME_OPERATOR,
    ProgramStep, Statement, SymbolicKeyword, SymbolicSpec, lookup_unit_info, unit_text,
};
use mathcrab_plot::{
    AxisScale, AxisSpec, Color as PlotColor, GridSpec, LegendPosition, LegendSpec,
    LineStyle as PlotLineStyle, MAX_TICK_DECIMALS, MarkerOrientation, MarkerSpec, PlotKind,
    SymbolKind, TickFormat, TraceSpec, TraceStyle,
};
use roxmltree::{Document, Node};
use zip::ZipArchive;

use crate::MathFormat;
use crate::richtext::{
    InlineNode, ListKind, MAX_FONT_SIZE_PT, MAX_INDENT_LEVEL, MAX_RICH_TEXT_INLINES_PER_PARAGRAPH,
    MAX_RICH_TEXT_PARAGRAPHS, NamedTextStyle, Paragraph, ParagraphStyle, RichTextDocument,
    TextAlignment, TextDefaults, TextRun, TextRunStyle, TextScript,
};
use crate::settings::{
    ComplexDisplay, MatrixFormatOverride, NumberStyle, Radix, ResultFormat, ResultFormatOverride,
    TableCoordinate, TableSize, UnitFormatOverride, ZeroOverZeroPolicy,
};
use crate::text_styles::{MAX_TEXT_STYLE_NAME_BYTES, MAX_TEXT_STYLES, TextStyle};
use crate::{
    Area, GridSize, HeaderFooterContent, HeaderFooterField, HeaderFooterItem, HeaderFooterRichText,
    HeaderFooterRun, HeaderFooterRunContent, ImageContent, ImageFormat, ImageSource,
    IncludeWorksheet, LinkTarget, POINTS_PER_CM, Page, PageMargins, PlotAxisExpressions,
    PlotRegion, Position, Region, RegionKind, Size, SolveBlock, SolveBlockChild, SolveBlockRole,
    TableColumn, TableData, UnitSystem, Worksheet, is_us_paper,
};

use serde_json::{Map as JsonMap, Value as JsonValue};

/// OPC part holding the worksheet XML inside an `.mcdx` package.
const WORKSHEET_PART: &str = "mathcad/worksheet.xml";
/// OPC part holding cached calculation results referenced by `resultRef`.
const RESULT_PART: &str = "mathcad/result.xml";
/// OPC part holding calculation settings.
const CALCULATION_PART: &str = "mathcad/settings/calculation.xml";
/// OPC part holding presentation settings.
const PRESENTATION_PART: &str = "mathcad/settings/presentation.xml";
/// OPC part holding the regular/only header regions.
const HEADER_PART: &str = "mathcad/header.xml";
/// OPC part holding the regular/only footer regions.
const FOOTER_PART: &str = "mathcad/footer.xml";
/// OPC part holding multi-section headers.
const HEADERS_PART: &str = "mathcad/headers.xml";
/// OPC part holding multi-section footers.
const FOOTERS_PART: &str = "mathcad/footers.xml";

/// Size of normal text in Mathcad Prime in points.
const PRIME_TEXT_SIZE: f32 = 11.0;

/// Paper color of a new worksheet in Mathcad Prime.
const PRIME_PAPER: [u8; 3] = [0xf6, 0xfa, 0xf6];

/// Upper bound on decompressed worksheet XML accepted from an archive.
const MAX_WORKSHEET_XML_BYTES: u64 = 64 * 1024 * 1024;
/// Upper bound on a decompressed `*.XamlPackage` part.
const MAX_FLOW_DOCUMENT_BYTES: u64 = 64 * 1024 * 1024;
/// Upper bound on decompressed `Xaml/Document.xaml` inside a XAML package.
const MAX_FLOW_DOCUMENT_XAML_BYTES: u64 = 64 * 1024 * 1024;
/// Upper bound on settings/header/footer XML parts.
const MAX_SETTINGS_XML_BYTES: u64 = 8 * 1024 * 1024;
/// Upper bound on relationship parts and media payloads.
const MAX_RELATIONSHIPS_BYTES: u64 = 4 * 1024 * 1024;
/// Upper bound on a decompressed picture part accepted into the worksheet model.
const MAX_PICTURE_BYTES: u64 = 8 * 1024 * 1024;
/// Upper bound on the cached result XML part.
const MAX_RESULT_XML_BYTES: u64 = 64 * 1024 * 1024;
/// Upper bound on an embedded Excel workbook accepted from an `.mcdx` part.
const MAX_EXCEL_PART_BYTES: u64 = 32 * 1024 * 1024;
/// Upper bound on cells parsed from one embedded Excel workbook.
const MAX_EXCEL_CELLS: usize = 2_000_000;

/// Mathcad page geometry is stored in WPF device-independent pixels
/// (96 per inch); worksheet positions use document points (72 per inch).
/// Reference: `Ptc.Wpf.WpfUtils.DipsToPoints` (`dips / 96 * 72`).
const POINTS_PER_DIP: f32 = 72.0 / 96.0;
/// Prime's standard margin on US paper (1 in).
const US_STANDARD_MARGIN_PT: f32 = 72.0;

/// Maximum nesting depth of `<regions>` containers.
const MAX_REGION_DEPTH: usize = 64;

/// Maximum nesting depth of math expressions.
const MAX_EXPR_DEPTH: usize = 256;

/// Canonical identifier used for an empty `<ml:placeholder/>` slot.
///
/// The app's structural editor and renderer recognize this token and draw a
/// placeholder box, mirroring the `MathEditNode::Placeholder` convention.
const PLACEHOLDER_TOKEN: &str = "__mathcrab_placeholder__";

/// Errors produced while reading or parsing an `.mcdx` worksheet.
#[derive(Debug)]
pub enum McdxError {
    /// A filesystem or stream I/O error occurred while reading the archive.
    Io(std::io::Error),
    /// The input is not a valid ZIP archive or an entry could not be read.
    Zip(zip::result::ZipError),
    /// The worksheet XML is not well-formed.
    Xml(roxmltree::Error),
    /// The archive does not contain the required `mathcad/worksheet.xml` part.
    MissingPart(String),
    /// The worksheet contains a math element outside the supported subset.
    Unsupported {
        /// Local name of the unsupported XML element.
        element: String,
    },
    /// The worksheet or archive is structurally invalid.
    Invalid(String),
}

impl fmt::Display for McdxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "i/o error while reading mcdx: {error}"),
            Self::Zip(error) => write!(f, "zip error while reading mcdx: {error}"),
            Self::Xml(error) => write!(f, "worksheet XML error: {error}"),
            Self::MissingPart(part) => write!(f, "mcdx archive is missing part: {part}"),
            Self::Unsupported { element } => {
                write!(f, "unsupported math element: {element}")
            }
            Self::Invalid(message) => write!(f, "invalid mcdx worksheet: {message}"),
        }
    }
}

impl std::error::Error for McdxError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Zip(error) => Some(error),
            Self::Xml(error) => Some(error),
            Self::MissingPart(_) | Self::Unsupported { .. } | Self::Invalid(_) => None,
        }
    }
}

impl From<std::io::Error> for McdxError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<zip::result::ZipError> for McdxError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Zip(error)
    }
}

impl From<roxmltree::Error> for McdxError {
    fn from(error: roxmltree::Error) -> Self {
        Self::Xml(error)
    }
}

/// Classification of a non-fatal `.mcdx` conversion warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McdxWarningKind {
    /// A proprietary or unsupported region kind was skipped.
    UnsupportedRegion,
    /// A proprietary OLE/Excel/chart/scriptable control was skipped.
    UnsupportedControl,
    /// A picture, include, table, or other region resource could not be mapped.
    UnsupportedResource,
    /// A calculation or presentation setting could not be represented exactly.
    UnsupportedSetting,
    /// A math expression uses an element outside the supported `math50` set.
    UnsupportedMath,
    /// A region is structurally invalid and was skipped.
    InvalidRegion,
    /// Content was imported with a documented approximation.
    Approximated,
}

impl McdxWarningKind {
    /// Stable machine-readable token for this warning kind.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnsupportedRegion => "unsupported_region",
            Self::UnsupportedControl => "unsupported_control",
            Self::UnsupportedResource => "unsupported_resource",
            Self::UnsupportedSetting => "unsupported_setting",
            Self::UnsupportedMath => "unsupported_math",
            Self::InvalidRegion => "invalid_region",
            Self::Approximated => "approximated",
        }
    }
}

/// Structured per-region conversion warning emitted during `.mcdx` import.
///
/// Warnings never abort a file import; the affected region or item is skipped
/// while all supported regions are still imported.
#[derive(Debug, Clone, PartialEq)]
pub struct McdxWarning {
    /// Mathcad `region-id` attribute, when the source region carried one.
    pub region_id: Option<String>,
    /// Broad classification of the warning.
    pub kind: McdxWarningKind,
    /// Local XML element name that triggered the warning.
    pub element: String,
    /// Human-readable description of the skipped or approximated content.
    pub message: String,
}

impl fmt::Display for McdxWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(region_id) = &self.region_id {
            write!(
                f,
                "region {region_id} ({}, <{}>): {}",
                self.kind.as_str(),
                self.element,
                self.message
            )
        } else {
            write!(
                f,
                "{} (<{}>): {}",
                self.kind.as_str(),
                self.element,
                self.message
            )
        }
    }
}

/// Result of importing an `.mcdx` worksheet: the mapped worksheet plus every
/// non-fatal conversion warning collected while mapping regions and settings.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportReport {
    /// Imported worksheet model.
    pub worksheet: Worksheet,
    /// Non-fatal per-region / per-setting conversion warnings.
    pub warnings: Vec<McdxWarning>,
}

impl ImportReport {
    /// Consume the report and return only the worksheet.
    pub fn into_worksheet(self) -> Worksheet {
        self.worksheet
    }

    /// Return a summary label suitable for a status banner.
    pub fn warning_summary(&self) -> String {
        let count = self.warnings.len();
        if count == 0 {
            "no conversion warnings".to_string()
        } else if count == 1 {
            format!("1 conversion warning: {}", self.warnings[0])
        } else {
            format!("{count} conversion warnings: {}; …", self.warnings[0])
        }
    }
}

/// Read a `.mcdx` worksheet from an in-memory byte slice.
///
/// Unsupported math remains an explicit error; use
/// [`read_mcdx_bytes_with_report`] to collect conversion warnings for
/// proprietary controls, skipped resources, and approximated content.
pub fn read_mcdx_bytes(bytes: &[u8]) -> Result<Worksheet, McdxError> {
    read_mcdx_reader(Cursor::new(bytes))
}

/// Read a `.mcdx` worksheet from a file path (strict, see
/// [`read_mcdx_bytes`]).
pub fn read_mcdx_path(path: impl AsRef<Path>) -> Result<Worksheet, McdxError> {
    let file = File::open(path).map_err(McdxError::Io)?;
    read_mcdx_reader(file)
}

/// Read a `.mcdx` worksheet from any seekable reader (strict, see
/// [`read_mcdx_bytes`]).
pub fn read_mcdx_reader<R: Read + Seek>(reader: R) -> Result<Worksheet, McdxError> {
    read_mcdx_impl(reader, false).map(ImportReport::into_worksheet)
}

/// Read a `.mcdx` worksheet and its conversion warnings from bytes.
pub fn read_mcdx_bytes_with_report(bytes: &[u8]) -> Result<ImportReport, McdxError> {
    read_mcdx_reader_with_report(Cursor::new(bytes))
}

/// Read a `.mcdx` worksheet and its conversion warnings from a file path.
pub fn read_mcdx_path_with_report(path: impl AsRef<Path>) -> Result<ImportReport, McdxError> {
    let file = File::open(path).map_err(McdxError::Io)?;
    read_mcdx_reader_with_report(file)
}

/// Read a `.mcdx` worksheet and its conversion warnings from a seekable reader.
///
/// Proprietary controls, unsupported resources, approximated content, and
/// imported regions that `.mcrab` cannot represent produce structured
/// [`McdxWarning`] entries. Package-level problems and unsupported math
/// elements remain errors.
pub fn read_mcdx_reader_with_report<R: Read + Seek>(reader: R) -> Result<ImportReport, McdxError> {
    read_mcdx_impl(reader, true)
}

fn read_mcdx_impl<R: Read + Seek>(reader: R, lenient: bool) -> Result<ImportReport, McdxError> {
    let mut archive = ZipArchive::new(reader).map_err(McdxError::Zip)?;
    let part_name = find_worksheet_part(&archive)?;
    let xml = read_worksheet_xml(&mut archive, &part_name)?;
    let xml = mark_labels(xml)?;
    let mut parts = McdxParts::new(&mut archive)?;
    let document = Document::parse(&xml).map_err(McdxError::Xml)?;
    let root = document.root_element();
    if local_name(root) != "worksheet" {
        return Err(McdxError::Invalid(format!(
            "expected <worksheet> root element, found <{}>",
            local_name(root)
        )));
    }
    let mut worksheet = Worksheet::new("");
    worksheet.result_format = ResultFormat::default();
    let mut warnings = Vec::new();
    let mut regions_found = false;
    let mut heights = HashMap::new();
    for child in root.children() {
        if child.is_element() && local_name(child) == "regions" {
            regions_found = true;
            flatten_regions(
                child,
                &mut worksheet,
                &mut parts,
                &mut warnings,
                0,
                None,
                &mut heights,
            )?;
        }
    }
    if !regions_found {
        return Err(McdxError::Invalid(
            "worksheet has no <regions> element".to_string(),
        ));
    }
    drop(document);

    import_calculation_settings(&mut worksheet, &mut parts, &mut warnings)?;
    import_presentation_settings(&mut worksheet, &mut parts, &mut warnings)?;
    worksheet.settle_imported_text_styles();
    import_header_footer_parts(&mut worksheet, &mut parts, &mut warnings)?;
    make_room_for_areas(&mut worksheet, &heights);
    paginate_imported_regions(&mut worksheet, &mut warnings);
    move_below_closed_areas(&mut worksheet);
    if lenient {
        drop_unsavable_content(&mut worksheet, &mut warnings);
    }

    Ok(ImportReport {
        worksheet,
        warnings,
    })
}

/// Write the labels that matter into the names of a worksheet part.
///
/// Prime tells names apart by their label, and stores one with every name. The
/// names where that makes a difference get a [`NameLabel`]: units and constants
/// spelled like something else in the worksheet, and everything defined as
/// neither variable nor function. Labels Prime worked out itself
/// (`label-is-contextual`) follow from the worksheet again.
fn mark_labels(xml: String) -> Result<String, McdxError> {
    let document = Document::parse(&xml).map_err(McdxError::Xml)?;
    let mut names = Vec::new();
    // Names used as a variable or function, and those defined as something else.
    let mut ordinary = HashSet::new();
    let mut special = HashSet::new();
    let mut variables = HashSet::new();
    let mut functions = HashSet::new();
    for node in document.descendants() {
        if !node.is_element() || local_name(node) != "id" {
            continue;
        }
        let Some(text) = node.first_child().filter(Node::is_text) else {
            continue;
        };
        let name = text.text().unwrap_or_default().trim();
        if name.is_empty() {
            continue;
        }
        let label = explicit_label(node);
        match label {
            Some(NameLabel::Variable) => {
                variables.insert(name.to_string());
            }
            Some(NameLabel::Function) => {
                functions.insert(name.to_string());
            }
            _ => {}
        }
        if label.is_none_or(NameLabel::names_definition) {
            ordinary.insert(name);
        } else if is_definition_target(node) {
            special.insert(name);
        }
        if let Some(label) = label {
            names.push((name, label, text.range(), is_display_only_math_id(node)));
        }
    }
    let mut marks = Vec::new();
    for (name, label, range, display_only) in names {
        let matters = if display_only {
            // Display-only formulas carry no calculation context; only a
            // Prime UNIT or CONSTANT label makes a name a unit there.
            matches!(label, NameLabel::Unit | NameLabel::Constant)
        } else {
            match label {
                NameLabel::Variable | NameLabel::Function => {
                    special.contains(name) || variables.contains(name) && functions.contains(name)
                }
                _ => {
                    special.contains(name)
                        || ordinary.contains(name)
                            && matches!(label, NameLabel::Unit | NameLabel::Constant)
                }
            }
        };
        if matters && mathcrab_core::is_valid_identifier(name) {
            // In front of white space around the name, if there is any.
            let end = range.start + xml[range.clone()].trim_end().len();
            marks.push((end, label.mark()));
        }
    }
    drop(document);
    if marks.is_empty() {
        return Ok(xml);
    }
    let mut marked = String::with_capacity(xml.len() + marks.len() * 3);
    let mut copied = 0;
    for (end, mark) in marks {
        marked.push_str(&xml[copied..end]);
        marked.push(mark);
        copied = end;
    }
    marked.push_str(&xml[copied..]);
    Ok(marked)
}

/// Whether this `<ml:id>` belongs to a bare expression region (Prime displays
/// it without calculating it).
fn is_display_only_math_id(node: Node<'_, '_>) -> bool {
    let Some(math) = node
        .ancestors()
        .skip(1)
        .find(|ancestor| ancestor.is_element() && local_name(*ancestor) == "math")
    else {
        return false;
    };
    let expression = math
        .children()
        .filter(Node::is_element)
        .find(|child| !matches!(local_name(*child), "resultFormat" | "formattingOverride"));
    matches!(
        expression,
        Some(expression)
            if !matches!(
                local_name(expression),
                "define" | "globalDefine" | "eval" | "symEval"
            )
    )
}

/// Label stored with a name.
///
/// Prime marks labels it resolved from context with `label-is-contextual`, but
/// they are still the labels its evaluator used: a unit such as `V` can share
/// its spelling with an array being defined (`V_i := ... V`), so dropping the
/// contextual label would change the expression's meaning.
fn explicit_label(node: Node<'_, '_>) -> Option<NameLabel> {
    let label = attr_local(node, "labels").or_else(|| attr_local(node, "label"))?;
    // Several labels mean that any of them will do.
    Some(match label.trim().to_ascii_uppercase().as_str() {
        "VARIABLE" => NameLabel::Variable,
        "UNIT" => NameLabel::Unit,
        "CONSTANT" => NameLabel::Constant,
        "FUNCTION" => NameLabel::Function,
        "SYSTEM" => NameLabel::System,
        _ => return None,
    })
}

/// Whether a name is what a definition defines.
fn is_definition_target(id: Node<'_, '_>) -> bool {
    let is_first = |node: Node<'_, '_>| {
        node.prev_siblings()
            .skip(1)
            .all(|sibling| !sibling.is_element())
    };
    let mut node = id;
    while let Some(parent) = node.parent().filter(|_| is_first(node)) {
        match local_name(parent) {
            "define" | "globalDefine" => return true,
            "function" | "apply" => node = parent,
            _ => return false,
        }
    }
    false
}

/// Upper bound on pages created while splitting continuous coordinates.
const MAX_IMPORTED_PAGES: usize = 10_000;

/// Height of the body of the pages, between the margins.
fn imported_body_height(worksheet: &Worksheet) -> f32 {
    let page = worksheet.pages.first().copied().unwrap_or_default();
    let margins = (worksheet.page_margins).unwrap_or(PageMargins::uniform(US_STANDARD_MARGIN_PT));
    page.height - margins.top - margins.bottom
}

/// Conservative fallback height in points when a legacy `.mcdx` region omits
/// `actualHeight` and `height`. Keeps expanded areas and cross-page reflows
/// from treating tall equations or multi-line paragraphs as zero-height.
fn estimate_region_height(region: &Region, size: Option<Size>) -> f32 {
    match &region.kind {
        RegionKind::Math(statement) => estimate_statement_height(statement),
        RegionKind::RichText(document) => {
            let width = size
                .map(|s| s.width)
                .filter(|w| w.is_finite() && *w > 24.0)
                .unwrap_or(468.0);
            let mut total = 0.0_f32;
            for (idx, paragraph) in document.paragraphs.iter().enumerate() {
                let mut font_size = 11.0_f32;
                let mut text = String::new();
                for inline in &paragraph.inlines {
                    match inline {
                        InlineNode::Run {
                            text: run_text,
                            style,
                        } => {
                            if let Some(size) = style.font_size
                                && size.is_finite()
                                && size > 0.0
                            {
                                font_size = font_size.max(size);
                            }
                            text.push_str(run_text);
                        }
                        InlineNode::Hyperlink { runs, .. } => {
                            for run in runs {
                                if let Some(size) = run.style.font_size
                                    && size.is_finite()
                                    && size > 0.0
                                {
                                    font_size = font_size.max(size);
                                }
                                text.push_str(&run.text);
                            }
                        }
                        InlineNode::EmbeddedMath { .. } => text.push_str("xxxx"),
                    }
                }
                let indent = paragraph.style.left_indent_pt.max(0.0);
                let usable = (width - indent).max(48.0);
                let chars_per_line = (usable / (font_size * 0.58)).max(10.0);
                let lines: f32 = text
                    .split('\n')
                    .map(|segment| {
                        let count = segment.chars().count() as f32;
                        (count / chars_per_line).ceil().max(1.0)
                    })
                    .sum();
                total += lines * (font_size * 1.42);
                if idx + 1 < document.paragraphs.len() {
                    total += font_size * 0.45;
                }
            }
            total.max(16.0)
        }
        RegionKind::Text(text) => {
            let lines = text.lines().count().max(1) as f32;
            lines * 15.0
        }
        RegionKind::Area(area) => {
            if area.collapsed {
                CLOSED_AREA_PT
            } else {
                area.height
            }
        }
        RegionKind::Image(image) => image.display_height.max(0.0),
        RegionKind::Plot(_) => 220.0,
        _ => 18.0,
    }
}

fn estimate_statement_height(statement: &Statement) -> f32 {
    let base_height = estimate_expr_height(statement.expr());
    if matches!(
        statement.base(),
        Statement::DefineDestructure { .. } | Statement::GlobalDefineDestructure { .. }
    ) {
        base_height.max(34.0)
    } else {
        base_height
    }
}

/// Returns a fallback height only when an expression contains multi-line
/// constructs (fractions, roots, matrices, vectors, programs). Simple single-
/// line expressions return `0.0` so Prime's explicit `AreaHeight` stays exact.
fn estimate_expr_height(expr: &Expr) -> f32 {
    match expr {
        Expr::Binary {
            op: BinOp::Div,
            lhs,
            rhs,
        } => estimate_expr_height(lhs).max(18.0) + estimate_expr_height(rhs).max(18.0) + 6.0,
        Expr::Binary { lhs, rhs, .. } | Expr::Compare { lhs, rhs, .. } => {
            estimate_expr_height(lhs).max(estimate_expr_height(rhs))
        }
        Expr::Neg(inner) | Expr::Not(inner) => estimate_expr_height(inner),
        Expr::Call { name, args } => {
            let inner = args
                .iter()
                .map(estimate_expr_height)
                .fold(0.0_f32, f32::max);
            if matches!(name.as_str(), "sqrt" | "nthroot") {
                inner.max(18.0) + 8.0
            } else {
                inner
            }
        }
        Expr::Matrix { rows, .. } if *rows > 1 => (*rows as f32) * 16.0 + 6.0,
        Expr::Vector(items) if items.len() > 1 => (items.len() as f32) * 16.0 + 6.0,
        Expr::Program(steps) if steps.len() > 1 => (steps.len() as f32) * 18.0,
        _ => 0.0,
    }
}

/// Move what follows an area down where the area needs more room than in Prime.
///
/// Our title bar is higher. Prime itself moves the blocks below by whole grid
/// lines when an area grows. What Prime showed at the top of a later page stays
/// there if there is room. `heights` are the heights Prime showed.
fn make_room_for_areas(worksheet: &mut Worksheet, heights: &HashMap<u64, f32>) {
    /// Least distance between an area and the block below it.
    const GAP_PT: f32 = 2.0;
    let body = imported_body_height(worksheet);
    let is_area = |region: &Region| matches!(region.kind, RegionKind::Area(_));
    if body <= 0.0 || !worksheet.regions.iter().any(is_area) {
        return;
    }
    let page = worksheet.pages.first().copied().unwrap_or_default();
    // Five lines per inch, or one every 5 mm.
    let line = if crate::is_us_paper(page) {
        72.0 / 5.0
    } else {
        72.0 / 25.4 * 5.0
    };
    let whole_lines = |distance: f32| (distance.max(0.0) / line - 0.01).ceil() * line;
    let page_of = |y: f32| ((y + 0.05) / body).floor().max(0.0);

    let mut order: Vec<usize> = (0..worksheet.regions.len()).collect();
    order.sort_by(|a, b| {
        let place = |index: &usize| worksheet.regions[*index].pos;
        (place(a).y.total_cmp(&place(b).y)).then(place(a).x.total_cmp(&place(b).x))
    });
    let mut shift = 0.0_f32;
    let mut last_page = 0.0_f32;
    // Lower edge of everything so far, and of the last area with its old one.
    let mut bottom = 0.0_f32;
    let mut area = None;
    for index in order {
        let region = &mut worksheet.regions[index];
        let top = region.pos.y;
        let was = heights.get(&region.id).copied().unwrap_or(0.0);
        let height = match &region.kind {
            RegionKind::Area(content) if content.collapsed => CLOSED_AREA_PT,
            // Prime leaves an old height beside `AreaHeight` in some files.
            RegionKind::Area(content) => content.height,
            _ => was,
        };
        if page_of(top) > last_page {
            last_page = page_of(top);
            shift = shift.min(whole_lines(bottom + GAP_PT - top));
        }
        if let Some((old, new)) = area
            && top >= old
        {
            shift += whole_lines(new + GAP_PT - (top + shift));
        }
        let mut moved = top + shift;
        let next_page = (page_of(moved) + 1.0) * body;
        if shift > 0.0 && height <= body && moved + height > next_page + 0.05 {
            shift += next_page - moved;
            moved = next_page;
        }
        region.pos.y = moved;
        bottom = bottom.max(moved + height);
        if is_area(region) {
            area = Some((top + was.min(height) - 0.05, moved + height));
        }
    }
}

/// Put what follows a closed area where it is while the area is open.
///
/// Prime stores the positions as shown, and Mathcrab those with every area open.
fn move_below_closed_areas(worksheet: &mut Worksheet) {
    let closed: Vec<(usize, u64, f32, f32)> = (worksheet.regions.iter())
        .filter_map(|region| match &region.kind {
            RegionKind::Area(area) if area.collapsed => Some((
                worksheet.region_page(region.id).unwrap_or(0),
                region.id,
                region.pos.y,
                (area.height - CLOSED_AREA_PT).max(0.0),
            )),
            _ => None,
        })
        .collect();
    if closed.is_empty() {
        return;
    }
    let pages: Vec<usize> = (worksheet.regions.iter())
        .map(|region| worksheet.region_page(region.id).unwrap_or(0))
        .collect();
    for (region, page) in worksheet.regions.iter_mut().zip(pages) {
        let hidden: f32 = (closed.iter())
            .filter(|(at, id, top, _)| *at == page && *id != region.id && *top < region.pos.y)
            .map(|(.., height)| height)
            .sum();
        region.pos.y += hidden;
    }
}

/// Convert body-relative continuous coordinates to page-local positions.
///
/// `worksheet50` stores `left`/`top` relative to the page *body* (inside the
/// margins), and `top` keeps counting across pages: Prime's
/// `WorksheetPageManager` derives the page as `top / PageBodyHeight`.
/// [`Position`] is relative to the top-left page corner, so top-level regions
/// are assigned to a page and shifted by the margins. Area and solve block
/// children stay relative to their container.
fn paginate_imported_regions(worksheet: &mut Worksheet, warnings: &mut Vec<McdxWarning>) {
    // Prime rounds the page break to the last grid line; tolerate the DIP
    // round-off of serialized coordinates.
    const EPSILON_PT: f32 = 0.05;
    let page = worksheet.pages.first().copied().unwrap_or_default();
    let margins = worksheet
        .page_margins
        .unwrap_or(PageMargins::uniform(US_STANDARD_MARGIN_PT));
    worksheet.page_margins = Some(margins);
    let body = page.height - margins.top - margins.bottom;
    let mut clamped = false;
    for region in &mut worksheet.regions {
        let mut index = 0usize;
        if body > 0.0 && region.pos.y > 0.0 {
            let raw = ((region.pos.y + EPSILON_PT) / body).floor();
            index = if raw >= MAX_IMPORTED_PAGES as f32 {
                clamped = true;
                MAX_IMPORTED_PAGES - 1
            } else {
                raw as usize
            };
        }
        if index > 0 {
            region.pos.y = (region.pos.y - index as f32 * body).max(0.0);
            worksheet.region_pages.insert(region.id, index);
            while worksheet.pages.len() <= index {
                worksheet.pages.push(page);
            }
        }
        region.pos.x += margins.left;
        region.pos.y += margins.top;
    }
    if clamped {
        push_warning(
            warnings,
            None,
            McdxWarningKind::Approximated,
            "region",
            format!("regions beyond page {MAX_IMPORTED_PAGES} were moved to the last page"),
        );
    }
}

/// Where Prime's header/footer body starts inside its band.
///
/// `WorksheetPageLayout.USHeaderMargin` is 0.25 in × 0.125 in and
/// `MetricHeaderMargin` 0.5 cm × 0.25 cm; footers use the same margins.
fn header_footer_body_origin(page: Page) -> Position {
    if is_us_paper(page) {
        Position { x: 18.0, y: 9.0 }
    } else {
        Position {
            x: 0.5 * POINTS_PER_CM,
            y: 0.25 * POINTS_PER_CM,
        }
    }
}

/// Resolve `pageModel/@margin-type` and `@page-margin` to point margins.
///
/// `Standard` is 1 in (US paper) or 2.5 cm (metric paper), `Narrow` is half
/// and `Wide` twice the standard margin, `Legacy` is 1.2 in, and `Custom`
/// reads the WPF `Thickness` in `page-margin` (DIPs).
fn resolve_page_margins(page: Page, kind: &str, custom: Option<&str>) -> Option<PageMargins> {
    let standard = if is_us_paper(page) {
        US_STANDARD_MARGIN_PT
    } else {
        2.5 * POINTS_PER_CM
    };
    let margins = match kind.trim().to_ascii_lowercase().as_str() {
        "" | "standard" | "default" => PageMargins::uniform(standard),
        "narrow" => PageMargins::uniform(standard / 2.0),
        "wide" => PageMargins::uniform(standard * 2.0),
        "legacy" => PageMargins::uniform(1.2 * 72.0),
        "custom" => parse_thickness(custom?)?,
        _ => return None,
    };
    let fits = margins.is_valid()
        && margins.left + margins.right < page.width
        && margins.top + margins.bottom < page.height;
    fits.then_some(margins)
}

/// Parse a WPF `Thickness` (`all`, `horizontal,vertical`, or `l,t,r,b`) in
/// DIPs.
fn parse_thickness(raw: &str) -> Option<PageMargins> {
    let values: Vec<f32> = raw
        .split([',', ' '])
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<f32>().map(|value| value * POINTS_PER_DIP))
        .collect::<Result<_, _>>()
        .ok()?;
    match values[..] {
        [all] => Some(PageMargins::uniform(all)),
        [x, y] => Some(PageMargins {
            left: x,
            top: y,
            right: x,
            bottom: y,
        }),
        [left, top, right, bottom] => Some(PageMargins {
            left,
            top,
            right,
            bottom,
        }),
        _ => None,
    }
}

/// Drop regions and header/footer items the `.mcrab` writer would reject, so
/// `Save As` never fails for an imported worksheet.
fn drop_unsavable_content(worksheet: &mut Worksheet, warnings: &mut Vec<McdxWarning>) {
    let Err(error) = crate::to_mcrab_string(worksheet) else {
        return;
    };
    let before = warnings.len();
    let regions = std::mem::take(&mut worksheet.regions);
    for region in regions {
        let mut probe = Worksheet::new("");
        probe.regions.push(region);
        let outcome = crate::to_mcrab_string(&probe);
        let region = probe.regions.pop().expect("probe region");
        match outcome {
            Ok(_) => worksheet.regions.push(region),
            Err(error) => {
                worksheet.region_sizes.remove(&region.id);
                worksheet.region_pages.remove(&region.id);
                push_warning(
                    warnings,
                    None,
                    McdxWarningKind::InvalidRegion,
                    "region",
                    format!(
                        "region {} cannot be represented and was skipped: {error}",
                        region.id
                    ),
                );
            }
        }
    }
    let set = &mut worksheet.header_footer;
    for items in [
        &mut set.header,
        &mut set.footer,
        &mut set.first_page_header,
        &mut set.first_page_footer,
    ] {
        items.retain(|item| {
            let mut probe = Worksheet::new("");
            probe.header_footer.header = vec![item.clone()];
            match crate::to_mcrab_string(&probe) {
                Ok(_) => true,
                Err(error) => {
                    push_warning(
                        warnings,
                        None,
                        McdxWarningKind::InvalidRegion,
                        "header",
                        format!("header/footer item was skipped: {error}"),
                    );
                    false
                }
            }
        });
    }
    if warnings.len() == before {
        push_warning(
            warnings,
            None,
            McdxWarningKind::Approximated,
            "worksheet",
            format!("the imported worksheet may not be savable: {error}"),
        );
    }
}

/// Alias for [`read_mcdx_path_with_report`] emphasizing report-based import.
pub fn import_mcdx_path(path: impl AsRef<Path>) -> Result<ImportReport, McdxError> {
    read_mcdx_path_with_report(path)
}

/// Alias for [`read_mcdx_bytes_with_report`] emphasizing report-based import.
pub fn import_mcdx_bytes(bytes: &[u8]) -> Result<ImportReport, McdxError> {
    read_mcdx_bytes_with_report(bytes)
}

fn find_worksheet_part<R: Read + Seek>(archive: &ZipArchive<R>) -> Result<String, McdxError> {
    let mut found = None;
    for name in archive.file_names().flatten() {
        if normalize_part_name(&name) == WORKSHEET_PART {
            found = Some(name.into_owned());
            break;
        }
    }
    found.ok_or_else(|| McdxError::MissingPart(WORKSHEET_PART.to_string()))
}

fn read_worksheet_xml<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    part_name: &str,
) -> Result<String, McdxError> {
    let bytes = read_bounded_entry(archive, part_name, MAX_WORKSHEET_XML_BYTES, WORKSHEET_PART)?
        .ok_or_else(|| McdxError::MissingPart(WORKSHEET_PART.to_string()))?;
    decode_utf8_xml(bytes, WORKSHEET_PART)
}

fn decode_utf8_xml(bytes: Vec<u8>, label: &str) -> Result<String, McdxError> {
    let text = String::from_utf8(bytes)
        .map_err(|error| McdxError::Invalid(format!("{label} is not valid UTF-8: {error}")))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

fn normalize_part_name(name: &str) -> String {
    name.replace('\\', "/").trim_start_matches('/').to_string()
}

fn relationship_part_name(part: &str) -> String {
    let normalized = normalize_part_name(part);
    match normalized.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{normalized}.rels"),
    }
}

fn read_bounded_entry<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    actual_name: &str,
    limit: u64,
    label: &str,
) -> Result<Option<Vec<u8>>, McdxError> {
    let file = archive.by_name(actual_name).map_err(McdxError::Zip)?;
    if file.size() > limit {
        return Err(McdxError::Invalid(format!("{label} exceeds {limit} bytes")));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(McdxError::Io)?;
    if bytes.len() as u64 > limit {
        return Err(McdxError::Invalid(format!("{label} exceeds {limit} bytes")));
    }
    Ok(Some(bytes))
}

/// Archive access needed while flattening regions (relationships, XAML
/// packages, media parts).
struct McdxParts<'a, R: Read + Seek> {
    archive: &'a mut ZipArchive<R>,
    entries: HashMap<String, String>,
    relationships: HashMap<String, HashMap<String, String>>,
    cached_results: HashMap<String, Expr>,
}

impl<'a, R: Read + Seek> McdxParts<'a, R> {
    fn new(archive: &'a mut ZipArchive<R>) -> Result<Self, McdxError> {
        let mut entries = HashMap::new();
        for name in archive.file_names().flatten() {
            entries
                .entry(normalize_part_name(&name))
                .or_insert_with(|| name.into_owned());
        }
        let mut parts = Self {
            archive,
            entries,
            relationships: HashMap::new(),
            cached_results: HashMap::new(),
        };
        // Preload worksheet relationships so malformed relationship XML fails
        // deterministically during import setup.
        parts.relationships_for(WORKSHEET_PART)?;
        if let Ok(Some(xml)) = parts.read_text_part(RESULT_PART, MAX_RESULT_XML_BYTES)
            && let Ok(results) = parse_cached_results_xml(&xml)
        {
            parts.cached_results = results;
        }
        Ok(parts)
    }

    fn read_part(&mut self, normalized: &str, limit: u64) -> Result<Option<Vec<u8>>, McdxError> {
        let normalized = normalize_part_name(normalized);
        let Some(actual) = self.entries.get(&normalized).cloned() else {
            return Ok(None);
        };
        read_bounded_entry(self.archive, &actual, limit, &normalized)
    }

    fn read_text_part(&mut self, part: &str, limit: u64) -> Result<Option<String>, McdxError> {
        let Some(bytes) = self.read_part(part, limit)? else {
            return Ok(None);
        };
        decode_utf8_xml(bytes, part).map(Some)
    }

    fn relationships_for(&mut self, part: &str) -> Result<HashMap<String, String>, McdxError> {
        let key = normalize_part_name(part);
        if let Some(cached) = self.relationships.get(&key) {
            return Ok(cached.clone());
        }
        let rels_name = relationship_part_name(&key);
        let map = match self.read_part(&rels_name, MAX_RELATIONSHIPS_BYTES)? {
            Some(bytes) => parse_relationships(&bytes, &rels_name)?,
            None => HashMap::new(),
        };
        self.relationships.insert(key, map.clone());
        Ok(map)
    }

    fn resolve_related_target(
        &mut self,
        part: &str,
        id: &str,
    ) -> Result<Option<String>, McdxError> {
        let rels = self.relationships_for(part)?;
        Ok(rels.get(id).cloned())
    }

    fn related_part_bytes(
        &mut self,
        part: &str,
        id: &str,
        limit: u64,
        _label: &str,
    ) -> Result<Option<Vec<u8>>, McdxError> {
        let Some(target) = self.resolve_related_target(part, id)? else {
            return Ok(None);
        };
        self.read_part(&target, limit)
    }

    fn flow_document_rich(
        &mut self,
        part: &str,
        item_idref: &str,
    ) -> Result<Option<ParsedText>, McdxError> {
        let Some(target) = self.resolve_related_target(part, item_idref)? else {
            return Ok(None);
        };
        let bytes = self
            .read_part(&target, MAX_FLOW_DOCUMENT_BYTES)?
            .ok_or_else(|| {
                McdxError::Invalid(format!(
                    "flowDocument relationship '{item_idref}' targets missing part '{target}'"
                ))
            })?;
        extract_xaml_package_rich(&bytes, &target).map(Some)
    }

    fn picture_related_bytes(
        &mut self,
        part: &str,
        item_idref: &str,
    ) -> Result<Option<Vec<u8>>, McdxError> {
        self.related_part_bytes(part, item_idref, MAX_PICTURE_BYTES, "picture part")
    }
}

fn parse_relationships(bytes: &[u8], label: &str) -> Result<HashMap<String, String>, McdxError> {
    let text = decode_utf8_xml(bytes.to_vec(), label)?;
    let document = Document::parse(&text).map_err(McdxError::Xml)?;
    let root = document.root_element();
    if local_name(root) != "Relationships" {
        return Err(McdxError::Invalid(format!(
            "expected <Relationships> in {label}, found <{}>",
            local_name(root)
        )));
    }
    let mut relationships = HashMap::new();
    for child in root.children().filter(Node::is_element) {
        if local_name(child) != "Relationship" {
            continue;
        }
        if attr_local(child, "TargetMode").is_some_and(|mode| mode.eq_ignore_ascii_case("external"))
        {
            continue;
        }
        let (Some(id), Some(target)) = (attr_local(child, "Id"), attr_local(child, "Target"))
        else {
            continue;
        };
        if let Some(resolved) = resolve_relationship_target(target) {
            relationships.insert(id.to_string(), resolved);
        }
    }
    Ok(relationships)
}

/// Resolve a relationship target relative to the `mathcad/` package folder
/// used by worksheet/header/footer/main parts.
fn resolve_relationship_target(target: &str) -> Option<String> {
    let normalized = target.replace('\\', "/");
    let raw = if let Some(rest) = normalized.strip_prefix('/') {
        rest.to_string()
    } else {
        format!("mathcad/{normalized}")
    };
    let mut segments: Vec<&str> = Vec::new();
    for segment in raw.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            other => segments.push(other),
        }
    }
    if segments.is_empty() {
        None
    } else {
        Some(segments.join("/"))
    }
}

fn local_name<'a, 'input>(node: Node<'a, 'input>) -> &'a str {
    node.tag_name().name()
}

fn attr_local<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}

fn attr_ci<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name().eq_ignore_ascii_case(name))
        .map(|attribute| attribute.value())
}

fn parse_bool_attr(node: Node<'_, '_>, name: &str) -> Option<bool> {
    let raw = attr_local(node, name)?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn parse_bool_ci(node: Node<'_, '_>, name: &str) -> Option<bool> {
    let raw = attr_ci(node, name)?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// Mathcad spells the calculation-disable flag `disable-calc`; accept the
/// descriptive `disable-calculation` alias seen in hand-written fixtures too.
fn parse_calc_disabled_attr(node: Node<'_, '_>) -> Option<bool> {
    parse_bool_attr(node, "disable-calc").or_else(|| parse_bool_attr(node, "disable-calculation"))
}

fn push_warning(
    warnings: &mut Vec<McdxWarning>,
    region_id: Option<&str>,
    kind: McdxWarningKind,
    element: &str,
    message: impl Into<String>,
) {
    warnings.push(McdxWarning {
        region_id: region_id.map(str::to_string),
        kind,
        element: element.to_string(),
        message: message.into(),
    });
}

fn record_source_metadata(worksheet: &mut Worksheet, key: &str, value: JsonValue) {
    let entry = worksheet
        .metadata
        .entry("source_mcdx".to_string())
        .or_insert_with(|| JsonValue::Object(JsonMap::new()));
    if let JsonValue::Object(map) = entry {
        map.insert(key.to_string(), value);
    }
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let (chunks, rem) = bytes.as_chunks::<3>();
    for chunk in chunks {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk[1]);
        let b2 = u32::from(chunk[2]);
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(triple & 0x3f) as usize] as char);
    }
    match rem.len() {
        1 => {
            let triple = u32::from(rem[0]) << 16;
            out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
            out.push('=');
            out.push('=');
        }
        2 => {
            let triple = (u32::from(rem[0]) << 16) | (u32::from(rem[1]) << 8);
            out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

// ---------------------------------------------------------------------------
// Rich text / FlowDocument XAML parsing
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct XamlContext {
    style: TextRunStyle,
    alignment: TextAlignment,
    list_kind: ListKind,
    indent_level: u8,
    preserve_space: bool,
}

impl Default for XamlContext {
    fn default() -> Self {
        Self {
            style: TextRunStyle::default(),
            alignment: TextAlignment::Left,
            list_kind: ListKind::None,
            indent_level: 0,
            preserve_space: false,
        }
    }
}

/// One placeholder `<Run> </Run>` standing in for inline embedded math.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct XamlPlaceholder {
    /// Paragraph index in the parsed document.
    paragraph: usize,
    /// Character offset inside the paragraph's plain text.
    char_offset: usize,
    /// WPF `TextPointer` symbol offset before the placeholder `<Run>`.
    pointer_offset: usize,
}

#[derive(Default)]
struct XamlCollector {
    /// `Background` of the outermost `FlowDocument`/`Section`.
    background: Option<String>,
    paragraphs: Vec<Paragraph>,
    current: Option<Paragraph>,
    /// Paragraph/character positions of one-space `Run` placeholders that
    /// Prime serializes in place of inline embedded math objects.
    placeholders: Vec<XamlPlaceholder>,
    /// Current WPF `TextPointer` symbol offset while traversing the XAML tree.
    pointer_offset: usize,
}

/// Parsed rich text plus the positions of inline embedded-math placeholders.
struct ParsedText {
    document: RichTextDocument,
    placeholders: Vec<XamlPlaceholder>,
}

impl XamlCollector {
    fn ensure_current(&mut self, ctx: &XamlContext) -> Option<&mut Paragraph> {
        if self.current.is_none() {
            if self.paragraphs.len() >= MAX_RICH_TEXT_PARAGRAPHS {
                return None;
            }
            let style = ParagraphStyle {
                alignment: ctx.alignment,
                list_kind: ctx.list_kind,
                indent_level: ctx.indent_level.min(MAX_INDENT_LEVEL),
                style_name: NamedTextStyle::Normal,
                left_indent_pt: 0.0,
                text_indent_pt: 0.0,
            };
            self.current = Some(Paragraph::new(style, Vec::new()));
        }
        self.current.as_mut()
    }

    fn start_paragraph(&mut self, style: ParagraphStyle) {
        self.flush();
        if self.paragraphs.len() < MAX_RICH_TEXT_PARAGRAPHS {
            self.current = Some(Paragraph::new(style, Vec::new()));
        }
    }

    fn flush(&mut self) {
        if let Some(paragraph) = self.current.take()
            && !paragraph.inlines.is_empty()
        {
            let mut paragraph = paragraph;
            trim_trailing_space_in_paragraph(&mut paragraph);
            if !paragraph.inlines.is_empty() {
                self.paragraphs.push(paragraph);
            }
        }
    }

    fn finish(mut self) -> ParsedText {
        self.flush();
        let mut document = RichTextDocument::new(self.paragraphs);
        document.background = self.background;
        ParsedText {
            document,
            placeholders: self.placeholders,
        }
    }

    fn current_paragraph_chars(&self) -> usize {
        self.current
            .as_ref()
            .map_or(0, |paragraph| paragraph.plain_text().chars().count())
    }

    fn enter_element(&mut self) {
        self.pointer_offset = self.pointer_offset.saturating_add(1);
    }

    fn leave_element(&mut self) {
        self.pointer_offset = self.pointer_offset.saturating_add(1);
    }

    fn count_pointer_text(&mut self, text: &str) {
        self.pointer_offset = self
            .pointer_offset
            .saturating_add(text.encode_utf16().count());
    }

    fn mark_placeholder(&mut self, pointer_offset: usize) -> XamlPlaceholder {
        let placeholder = XamlPlaceholder {
            paragraph: self.paragraphs.len(),
            char_offset: self.current_paragraph_chars(),
            pointer_offset,
        };
        self.placeholders.push(placeholder);
        placeholder
    }

    fn push_run(&mut self, text: &str, style: &TextRunStyle, ctx: &XamlContext) {
        if text.is_empty() {
            return;
        }
        let Some(paragraph) = self.ensure_current(ctx) else {
            return;
        };
        push_run_into_paragraph(paragraph, text, style);
    }

    fn push_hyperlink(&mut self, url: String, runs: Vec<TextRun>, ctx: &XamlContext) {
        if runs.is_empty() {
            return;
        }
        let Some(paragraph) = self.ensure_current(ctx) else {
            return;
        };
        if paragraph.inlines.len() >= MAX_RICH_TEXT_INLINES_PER_PARAGRAPH {
            return;
        }
        paragraph.inlines.push(InlineNode::Hyperlink { url, runs });
    }
}

fn trim_trailing_space_in_paragraph(_paragraph: &mut Paragraph) {}

fn push_run_into_paragraph(paragraph: &mut Paragraph, text: &str, style: &TextRunStyle) {
    if text.is_empty() {
        return;
    }
    if let Some(InlineNode::Run {
        text: existing,
        style: existing_style,
    }) = paragraph.inlines.last_mut()
        && *existing_style == *style
    {
        existing.push_str(text);
        return;
    }
    if paragraph.inlines.len() >= MAX_RICH_TEXT_INLINES_PER_PARAGRAPH {
        return;
    }
    paragraph.inlines.push(InlineNode::Run {
        text: text.to_string(),
        style: style.clone(),
    });
}

fn parse_xaml_rich_document(root: Node<'_, '_>, label: &str) -> Result<ParsedText, McdxError> {
    let mut collector = XamlCollector::default();
    let mut ctx = XamlContext::default();
    if local_name(root) == "FlowDocument"
        && let Some(alignment) = attr_ci(root, "TextAlignment").and_then(parse_text_alignment)
        && alignment != TextAlignment::Left
    {
        ctx.alignment = alignment;
    }
    if local_name(root) == "Run" {
        parse_xaml_inline_element(root, &mut collector, &ctx, 0, label)?;
        collector.flush();
    } else {
        parse_xaml_block(root, &mut collector, &ctx, 0, label)?;
        collector.flush();
    }
    Ok(collector.finish())
}

fn parse_text_alignment(raw: &str) -> Option<TextAlignment> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "left" => Some(TextAlignment::Left),
        "center" => Some(TextAlignment::Center),
        "right" => Some(TextAlignment::Right),
        "justify" => Some(TextAlignment::Justify),
        _ => None,
    }
}

fn parse_named_text_style(raw: &str) -> Option<NamedTextStyle> {
    let normalized: String = raw
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-' && *ch != '_')
        .flat_map(char::to_lowercase)
        .collect();
    match normalized.as_str() {
        "title" => Some(NamedTextStyle::Title),
        "heading1" => Some(NamedTextStyle::Heading1),
        "heading2" => Some(NamedTextStyle::Heading2),
        "heading3" => Some(NamedTextStyle::Heading3),
        "subtitle" => Some(NamedTextStyle::Subtitle),
        "normal" | "body" => Some(NamedTextStyle::Normal),
        "" => None,
        // Styles added by the worksheet are named by their key.
        _ => Some(NamedTextStyle::from_name(raw)),
    }
}

/// WPF property elements such as `<Run.FontFamily>` or
/// `<Run.TextDecorations>` set a property of their parent; they are not text
/// content and must never contribute characters to the document.
fn is_xaml_property_element(name: &str) -> bool {
    name.contains('.')
}

/// Whether `xml:space="preserve"` is in effect on `node`, inheriting
/// `inherited` when the element does not set it.
fn xaml_space_preserve(node: Node<'_, '_>, inherited: bool) -> bool {
    node.attributes()
        .find(|attribute| {
            attribute.name() == "space"
                && attribute.namespace() == Some("http://www.w3.org/XML/1998/namespace")
        })
        .map(|attribute| attribute.value().trim().eq_ignore_ascii_case("preserve"))
        .unwrap_or(inherited)
}

/// Left `Margin` (first component of a WPF `Thickness`) in points.
fn xaml_paragraph_left_indent(node: Node<'_, '_>) -> f32 {
    attr_ci(node, "Margin")
        .and_then(parse_thickness)
        .map_or(0.0, |margins| margins.left.max(0.0))
}

/// `TextIndent` in points.
fn xaml_paragraph_text_indent(node: Node<'_, '_>) -> f32 {
    attr_ci(node, "TextIndent")
        .and_then(|raw| raw.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite())
        .map_or(0.0, |value| value * POINTS_PER_DIP)
}

fn parse_xaml_block(
    node: Node<'_, '_>,
    collector: &mut XamlCollector,
    ctx: &XamlContext,
    depth: usize,
    label: &str,
) -> Result<(), McdxError> {
    if depth > MAX_EXPR_DEPTH {
        return Err(McdxError::Invalid(format!(
            "{label} XAML nesting is too deep"
        )));
    }
    let name = local_name(node);
    if is_xaml_property_element(name) {
        return Ok(());
    }
    let element_ctx = XamlContext {
        preserve_space: xaml_space_preserve(node, ctx.preserve_space),
        ..ctx.clone()
    };
    let ctx = &element_ctx;
    let counts_edges = depth > 0;
    if counts_edges {
        collector.enter_element();
    }
    match name {
        "Paragraph" => {
            let mut paragraph_ctx = ctx.clone();
            if let Some(raw) =
                attr_ci(node, "TextAlignment").or_else(|| attr_ci(node, "text-align"))
                && let Some(alignment) = parse_text_alignment(raw)
            {
                paragraph_ctx.alignment = alignment;
            }
            if let Some(raw) = attr_ci(node, "style").or_else(|| attr_ci(node, "Style")) {
                let style_name = if raw.trim().eq_ignore_ascii_case("normal") {
                    NamedTextStyle::Normal
                } else {
                    parse_named_text_style(raw).unwrap_or(NamedTextStyle::Normal)
                };
                let mut style = ParagraphStyle {
                    alignment: paragraph_ctx.alignment,
                    list_kind: paragraph_ctx.list_kind,
                    indent_level: paragraph_ctx.indent_level.min(MAX_INDENT_LEVEL),
                    style_name,
                    left_indent_pt: xaml_paragraph_left_indent(node),
                    text_indent_pt: xaml_paragraph_text_indent(node),
                };
                if let Some(alignment) =
                    attr_ci(node, "TextAlignment").and_then(parse_text_alignment)
                {
                    style.alignment = alignment;
                }
                collector.start_paragraph(style);
            } else {
                let style = ParagraphStyle {
                    alignment: paragraph_ctx.alignment,
                    list_kind: paragraph_ctx.list_kind,
                    indent_level: paragraph_ctx.indent_level.min(MAX_INDENT_LEVEL),
                    style_name: NamedTextStyle::Normal,
                    left_indent_pt: xaml_paragraph_left_indent(node),
                    text_indent_pt: xaml_paragraph_text_indent(node),
                };
                collector.start_paragraph(style);
            }
            let mut style_ctx = paragraph_ctx;
            apply_xaml_style_attrs(node, &mut style_ctx.style);
            parse_xaml_inline_children(node, collector, &style_ctx, depth + 1, label)?;
            collector.flush();
        }
        "FlowDocument" | "Section" => {
            collector.flush();
            let mut block_ctx = ctx.clone();
            apply_xaml_style_attrs(node, &mut block_ctx.style);
            if depth == 0 {
                // The color of the block itself, not of its letters.
                collector.background = block_ctx.style.highlight.take();
            }
            if let Some(raw) = attr_ci(node, "TextAlignment")
                && let Some(alignment) = parse_text_alignment(raw)
                && alignment != TextAlignment::Left
            {
                block_ctx.alignment = alignment;
            }
            for child in node.children() {
                if child.is_text() {
                    if let Some(chunk) = child.text() {
                        push_xaml_text(chunk, collector, &block_ctx.style, &block_ctx);
                    }
                } else if child.is_element() {
                    let name = local_name(child);
                    if is_xaml_block_element(name) {
                        parse_xaml_block(child, collector, &block_ctx, depth + 1, label)?;
                    } else {
                        parse_xaml_inline_element(child, collector, &block_ctx, depth + 1, label)?;
                    }
                }
            }
            collector.flush();
        }
        "List" => {
            collector.flush();
            let marker = attr_ci(node, "MarkerStyle")
                .or_else(|| attr_ci(node, "marker-style"))
                .unwrap_or("");
            let list_kind = if marker.to_ascii_lowercase().contains("decimal")
                || marker.to_ascii_lowercase().contains("number")
                || marker.eq_ignore_ascii_case("Ordered")
            {
                ListKind::Numbered
            } else {
                ListKind::Bullet
            };
            let mut list_ctx = ctx.clone();
            list_ctx.list_kind = list_kind;
            list_ctx.indent_level = list_ctx
                .indent_level
                .saturating_add(1)
                .min(MAX_INDENT_LEVEL);
            for child in node.children() {
                if child.is_element() {
                    if local_name(child) == "ListItem" || is_xaml_block_element(local_name(child)) {
                        parse_xaml_block(child, collector, &list_ctx, depth + 1, label)?;
                    } else {
                        let mut inline_ctx = list_ctx.clone();
                        apply_xaml_style_attrs(child, &mut inline_ctx.style);
                        parse_xaml_inline_element(child, collector, &inline_ctx, depth + 1, label)?;
                    }
                }
            }
            collector.flush();
        }
        "ListItem" => {
            collector.flush();
            let has_block_child = node
                .children()
                .filter(Node::is_element)
                .any(|child| is_xaml_block_element(local_name(child)));
            if has_block_child {
                for child in node.children() {
                    if child.is_element() && is_xaml_block_element(local_name(child)) {
                        parse_xaml_block(child, collector, ctx, depth + 1, label)?;
                    } else if child.is_element() {
                        parse_xaml_inline_element(child, collector, ctx, depth + 1, label)?;
                    } else if child.is_text()
                        && let Some(chunk) = child.text()
                    {
                        push_xaml_text(chunk, collector, &ctx.style, ctx);
                    }
                }
                collector.flush();
            } else {
                let style = ParagraphStyle {
                    alignment: ctx.alignment,
                    list_kind: if ctx.list_kind == ListKind::None {
                        ListKind::Bullet
                    } else {
                        ctx.list_kind
                    },
                    indent_level: ctx.indent_level.min(MAX_INDENT_LEVEL),
                    style_name: NamedTextStyle::Normal,
                    left_indent_pt: 0.0,
                    text_indent_pt: 0.0,
                };
                collector.start_paragraph(style);
                parse_xaml_inline_children(node, collector, ctx, depth + 1, label)?;
                collector.flush();
            }
        }
        "Table" | "TableRowGroup" | "TableRow" => {
            collector.flush();
            for child in node.children() {
                if child.is_element() {
                    if local_name(child) == "TableCell" || is_xaml_block_element(local_name(child))
                    {
                        parse_xaml_block(child, collector, ctx, depth + 1, label)?;
                    } else {
                        parse_xaml_inline_element(child, collector, ctx, depth + 1, label)?;
                    }
                }
            }
            collector.flush();
        }
        "TableCell" | "BlockUIContainer" | "Figure" | "Floater" => {
            collector.flush();
            for child in node.children() {
                if child.is_text() {
                    if let Some(chunk) = child.text() {
                        push_xaml_text(chunk, collector, &ctx.style, ctx);
                    }
                } else if child.is_element() {
                    if is_xaml_block_element(local_name(child)) {
                        parse_xaml_block(child, collector, ctx, depth + 1, label)?;
                    } else {
                        parse_xaml_inline_element(child, collector, ctx, depth + 1, label)?;
                    }
                }
            }
            collector.flush();
        }
        _ => {
            parse_xaml_inline_element(node, collector, ctx, depth + 1, label)?;
        }
    }
    if counts_edges {
        collector.leave_element();
    }
    Ok(())
}

fn is_xaml_block_element(name: &str) -> bool {
    matches!(
        name,
        "FlowDocument"
            | "Section"
            | "Paragraph"
            | "List"
            | "ListItem"
            | "Table"
            | "TableRowGroup"
            | "TableRow"
            | "TableCell"
            | "BlockUIContainer"
            | "Figure"
            | "Floater"
    )
}

fn parse_xaml_inline_children(
    node: Node<'_, '_>,
    collector: &mut XamlCollector,
    ctx: &XamlContext,
    depth: usize,
    label: &str,
) -> Result<(), McdxError> {
    for child in node.children() {
        if child.is_text() {
            if let Some(chunk) = child.text() {
                push_xaml_text(chunk, collector, &ctx.style, ctx);
            }
        } else if child.is_element() {
            parse_xaml_inline_element(child, collector, ctx, depth + 1, label)?;
        }
    }
    Ok(())
}

fn parse_xaml_inline_element(
    node: Node<'_, '_>,
    collector: &mut XamlCollector,
    ctx: &XamlContext,
    depth: usize,
    label: &str,
) -> Result<(), McdxError> {
    if depth > MAX_EXPR_DEPTH {
        return Err(McdxError::Invalid(format!(
            "{label} XAML nesting is too deep"
        )));
    }
    let name = local_name(node);
    if is_xaml_property_element(name) {
        return Ok(());
    }
    if is_xaml_block_element(name) {
        return parse_xaml_block(node, collector, ctx, depth, label);
    }
    let element_ctx = XamlContext {
        preserve_space: xaml_space_preserve(node, ctx.preserve_space),
        ..ctx.clone()
    };
    let ctx = &element_ctx;
    let mut style = ctx.style.clone();
    apply_xaml_style_attrs(node, &mut style);
    let mut child_ctx = ctx.clone();
    let counts_edges = depth > 0;
    let before_enter = collector.pointer_offset;
    if counts_edges {
        collector.enter_element();
    }
    let result = match name {
        "Bold" => {
            style.bold = true;
            child_ctx.style = style;
            parse_xaml_inline_children(node, collector, &child_ctx, depth, label)
        }
        "Italic" => {
            style.italic = true;
            child_ctx.style = style;
            parse_xaml_inline_children(node, collector, &child_ctx, depth, label)
        }
        "Underline" => {
            style.underline = true;
            child_ctx.style = style;
            parse_xaml_inline_children(node, collector, &child_ctx, depth, label)
        }
        "LineBreak" => {
            push_xaml_linebreak(collector, &style, &child_ctx);
            Ok(())
        }
        "Tab" => {
            collector.push_run("\t", &style, &child_ctx);
            Ok(())
        }
        "Run" => {
            child_ctx.style = style;
            if is_placeholder_space_run(node) {
                // Preserve the placeholder space verbatim: it is replaced by
                // the embedded math object located by `text-caret-position`.
                collector.mark_placeholder(before_enter);
                collector.count_pointer_text(" ");
                collector.push_run(" ", &child_ctx.style, &child_ctx);
                Ok(())
            } else {
                parse_xaml_inline_children(node, collector, &child_ctx, depth, label)
            }
        }
        "Span" | "SpanWithStyle" => {
            child_ctx.style = style;
            parse_xaml_inline_children(node, collector, &child_ctx, depth, label)
        }
        "SubscriptRun" | "Subscript" | "pw:Subscript" => {
            style.script = TextScript::Subscript;
            child_ctx.style = style;
            parse_xaml_inline_children(node, collector, &child_ctx, depth, label)
        }
        "SuperscriptRun" | "Superscript" => {
            style.script = TextScript::Superscript;
            child_ctx.style = style;
            parse_xaml_inline_children(node, collector, &child_ctx, depth, label)
        }
        "Hyperlink" => {
            let url = attr_ci(node, "NavigateUri")
                .or_else(|| attr_ci(node, "navigate-uri"))
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| match value.chars().any(char::is_whitespace) {
                    true => LinkTarget::parse(value).to_address(),
                    false => value.to_string(),
                });
            let mut runs = Vec::new();
            collect_xaml_hyperlink_runs(
                node,
                &style,
                ctx.preserve_space,
                collector,
                depth + 1,
                label,
                &mut runs,
            )?;
            if let Some(url) = url.filter(|url| is_safe_hyperlink_url(url)) {
                collector.push_hyperlink(url, runs, &child_ctx);
            } else {
                for run in runs {
                    collector.push_run(&run.text, &run.style, &child_ctx);
                }
            }
            Ok(())
        }
        "InlineUIContainer" | "Image" => Ok(()),
        _ => {
            child_ctx.style = style;
            parse_xaml_inline_children(node, collector, &child_ctx, depth, label)
        }
    };
    if counts_edges && result.is_ok() {
        collector.leave_element();
    }
    result
}

fn is_safe_hyperlink_url(url: &str) -> bool {
    if url.is_empty() || url.len() > 8192 {
        return false;
    }
    if url.chars().any(char::is_control) || url.chars().any(char::is_whitespace) {
        return false;
    }
    if url.starts_with('#') {
        return url.len() > 1;
    }
    if url.starts_with(':') {
        return false;
    }
    true
}

/// True for a standalone `<Run> </Run>` placeholder that Prime writes in
/// place of an inline embedded math object.
fn is_placeholder_space_run(node: Node<'_, '_>) -> bool {
    if node.children().any(|child| child.is_element()) {
        return false;
    }
    // Prime's math placeholders are bare `<Run> </Run>` elements. A styled
    // run holding one space (`<Run FontWeight="Bold"> </Run>`) is ordinary
    // text, not a math placeholder.
    if node.attributes().any(|attribute| {
        !(attribute.name() == "space"
            && attribute.namespace() == Some("http://www.w3.org/XML/1998/namespace"))
    }) {
        return false;
    }
    let mut text = String::new();
    for child in node.children() {
        if child.is_text()
            && let Some(chunk) = child.text()
        {
            text.push_str(chunk);
        }
    }
    text == " "
}

fn collect_xaml_hyperlink_runs(
    node: Node<'_, '_>,
    base_style: &TextRunStyle,
    inherited_preserve: bool,
    collector: &mut XamlCollector,
    depth: usize,
    label: &str,
    out: &mut Vec<TextRun>,
) -> Result<(), McdxError> {
    if depth > MAX_EXPR_DEPTH {
        return Err(McdxError::Invalid(format!(
            "{label} XAML nesting is too deep"
        )));
    }
    let parent_preserve = xaml_space_preserve(node, inherited_preserve);
    for child in node.children() {
        if child.is_text() {
            if let Some(chunk) = child.text() {
                if !parent_preserve && chunk.contains(['\n', '\r']) {
                    continue;
                }
                if chunk.chars().all(char::is_whitespace) {
                    if (chunk == " " || parent_preserve) && !out.is_empty() {
                        collector.count_pointer_text(chunk);
                        push_hyperlink_run(out, chunk, base_style);
                    }
                } else {
                    collector.count_pointer_text(chunk);
                    push_hyperlink_run(out, chunk, base_style);
                }
            }
        } else if child.is_element() {
            let name = local_name(child);
            if is_xaml_property_element(name) {
                continue;
            }
            let preserve = xaml_space_preserve(child, parent_preserve);
            collector.enter_element();
            let mut style = base_style.clone();
            apply_xaml_style_attrs(child, &mut style);
            let mut child_style = style.clone();
            if name == "Bold" {
                child_style.bold = true;
            } else if name == "Italic" {
                child_style.italic = true;
            } else if name == "Underline" {
                child_style.underline = true;
            } else if name == "LineBreak" {
                push_hyperlink_run(out, "\n", &style);
                collector.leave_element();
                continue;
            } else if name == "Tab" {
                push_hyperlink_run(out, "\t", &style);
                collector.leave_element();
                continue;
            }
            collect_xaml_hyperlink_runs(
                child,
                &child_style,
                preserve,
                collector,
                depth + 1,
                label,
                out,
            )?;
            collector.leave_element();
        }
    }
    Ok(())
}
fn push_hyperlink_run(out: &mut Vec<TextRun>, text: &str, style: &TextRunStyle) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.style == *style
    {
        last.text.push_str(text);
    } else if out.len() < 1000 {
        out.push(TextRun::new(text, style.clone()));
    }
}

fn push_xaml_linebreak(collector: &mut XamlCollector, style: &TextRunStyle, ctx: &XamlContext) {
    let ends_with_newline = match collector
        .current
        .as_ref()
        .and_then(|paragraph| paragraph.inlines.last())
    {
        Some(InlineNode::Run { text, .. }) => text.ends_with('\n'),
        _ => false,
    };
    if !ends_with_newline {
        collector.push_run("\n", style, ctx);
    }
}

fn push_xaml_text(
    chunk: &str,
    collector: &mut XamlCollector,
    style: &TextRunStyle,
    ctx: &XamlContext,
) {
    if chunk.is_empty() {
        return;
    }
    if ctx.preserve_space {
        collector.count_pointer_text(chunk);
        collector.push_run(chunk, style, ctx);
        return;
    }
    if chunk.contains(['\n', '\r']) {
        // Pretty-printed XAML indentation is not document content.
        let trimmed =
            chunk.trim_matches(|ch: char| ch == '\n' || ch == '\r' || ch == '\t' || ch == ' ');
        if trimmed.is_empty() {
            return;
        }
        collector.count_pointer_text(trimmed);
        collector.push_run(trimmed, style, ctx);
        return;
    }
    if chunk.chars().all(char::is_whitespace) {
        let Some(paragraph) = collector.current.as_ref() else {
            return;
        };
        if paragraph.inlines.is_empty() {
            return;
        }
        let already_space = match paragraph.inlines.last() {
            Some(InlineNode::Run { text, .. }) => {
                text.chars().last().is_some_and(char::is_whitespace)
            }
            Some(InlineNode::Hyperlink { runs, .. }) => runs
                .last()
                .is_some_and(|run| run.text.chars().last().is_some_and(char::is_whitespace)),
            Some(InlineNode::EmbeddedMath { .. }) | None => false,
        };
        if !already_space {
            collector.count_pointer_text(" ");
            collector.push_run(" ", style, ctx);
        }
        return;
    }
    collector.count_pointer_text(chunk);
    collector.push_run(chunk, style, ctx);
}

fn apply_xaml_style_attrs(node: Node<'_, '_>, style: &mut TextRunStyle) {
    if let Some(raw) = attr_ci(node, "FontFamily") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("inherit") {
            let family = trimmed.rsplit('#').next().unwrap_or(trimmed).trim();
            let family: String = family
                .chars()
                .filter(|ch| !ch.is_control())
                .take(MAX_FONT_FAMILY_BYTES_CAP)
                .collect();
            if !family.is_empty() {
                style.font_family = Some(family);
            }
        }
    }
    if let Some(raw) = attr_ci(node, "FontSize")
        && let Ok(value) = raw.trim().parse::<f32>()
        && value.is_finite()
        && value > 0.0
    {
        // WPF XAML `FontSize` is expressed in device-independent pixels
        // (1/96 in); Mathcrab run styles store points (1/72 in).
        let points = value * POINTS_PER_DIP;
        if points.is_finite() && points > 0.0 && points <= MAX_FONT_SIZE_PT {
            style.font_size = Some(points);
        }
    }
    if let Some(raw) = attr_ci(node, "FontWeight") {
        let lower = raw.trim().to_ascii_lowercase();
        if lower == "normal" || lower == "regular" || lower == "light" || lower == "thin" {
            style.bold = false;
        } else if lower.contains("bold") || lower.contains("heavy") || lower.contains("black") {
            style.bold = true;
        }
    }
    if let Some(raw) = attr_ci(node, "FontStyle") {
        let lower = raw.trim().to_ascii_lowercase();
        if lower == "italic" || lower == "oblique" {
            style.italic = true;
        } else if lower == "normal" {
            style.italic = false;
        }
    }
    if let Some(raw) = attr_ci(node, "TextDecorations") {
        let lower = raw.to_ascii_lowercase();
        if lower.contains("underline") {
            style.underline = true;
        }
        if lower.contains("strikethrough") || lower.contains("strike") {
            style.strikethrough = true;
        }
        if lower.trim().is_empty() || lower.trim() == "none" {
            style.underline = false;
            style.strikethrough = false;
        }
    }
    // WPF also stores decorations as a property element:
    // `<Run.TextDecorations><TextDecoration Location="Underline" /></Run.TextDecorations>`.
    for child in node.children().filter(Node::is_element) {
        let name = local_name(child);
        if name != "TextDecorations" && !name.ends_with(".TextDecorations") {
            continue;
        }
        let mut decorated = false;
        for decoration in child
            .descendants()
            .filter(|node| node.is_element() && local_name(*node) == "TextDecoration")
        {
            let location = attr_ci(decoration, "Location")
                .unwrap_or_default()
                .to_ascii_lowercase();
            if location.contains("underline") {
                style.underline = true;
                decorated = true;
            }
            if location.contains("strikethrough") || location.contains("strike") {
                style.strikethrough = true;
                decorated = true;
            }
        }
        if !decorated {
            style.underline = false;
            style.strikethrough = false;
        }
    }
    if let Some(raw) = attr_ci(node, "Foreground")
        && let Some(color) = normalize_color(raw)
    {
        style.color = Some(color);
    }
    if let Some(raw) = attr_ci(node, "Background")
        && let Some(color) = normalize_color(raw)
    {
        style.highlight = Some(color);
    }
    if let Some(raw) = attr_ci(node, "Typography.Variants").or_else(|| attr_ci(node, "variant")) {
        match raw.trim().to_ascii_lowercase().as_str() {
            "subscript" => style.script = TextScript::Subscript,
            "superscript" => style.script = TextScript::Superscript,
            "normal" => style.script = TextScript::Normal,
            _ => {}
        }
    }
    if let Some(raw) = attr_ci(node, "Typography") {
        match raw.trim().to_ascii_lowercase().as_str() {
            "subscript" => style.script = TextScript::Subscript,
            "superscript" => style.script = TextScript::Superscript,
            _ => {}
        }
    }
}

const MAX_FONT_FAMILY_BYTES_CAP: usize = 64;

fn normalize_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex) = trimmed.strip_prefix('#') {
        if !matches!(hex.len(), 3 | 6 | 8) || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return None;
        }
        if hex.len() == 8 && hex[..2].eq_ignore_ascii_case("00") {
            return None;
        }
        return Some(trimmed.to_string());
    }
    let named = match trimmed.to_ascii_lowercase().as_str() {
        "black" => Some("#000000"),
        "white" => Some("#ffffff"),
        "red" => Some("#ff0000"),
        "green" => Some("#008000"),
        "blue" => Some("#0000ff"),
        "yellow" => Some("#ffff00"),
        "gray" | "grey" => Some("#808080"),
        "transparent" => None,
        _ => None,
    };
    named.map(str::to_string)
}

fn extract_xaml_package_rich(package: &[u8], target: &str) -> Result<ParsedText, McdxError> {
    let mut inner = ZipArchive::new(Cursor::new(package)).map_err(|error| {
        McdxError::Invalid(format!(
            "XamlPackage '{target}' is not a valid zip package: {error}"
        ))
    })?;
    let xaml_name = {
        let mut found = None;
        for name in inner.file_names().flatten() {
            if normalize_part_name(&name).eq_ignore_ascii_case("Xaml/Document.xaml") {
                found = Some(name.into_owned());
                break;
            }
        }
        found.ok_or_else(|| {
            McdxError::Invalid(format!(
                "XamlPackage '{target}' is missing Xaml/Document.xaml"
            ))
        })?
    };
    let bytes = read_bounded_entry(
        &mut inner,
        &xaml_name,
        MAX_FLOW_DOCUMENT_XAML_BYTES,
        &format!("{target}!{xaml_name}"),
    )?
    .unwrap_or_default();
    let xaml = decode_utf8_xml(bytes, &format!("{target}!{xaml_name}"))?;
    let document = Document::parse(&xaml).map_err(|error| {
        McdxError::Invalid(format!(
            "XamlPackage '{target}' Xaml/Document.xaml is not well-formed XML: {error}"
        ))
    })?;
    parse_xaml_rich_document(document.root_element(), &format!("{target}!{xaml_name}"))
}

/// Determine whether a parsed rich text document has no styling, hyperlinks,
/// or embedded math and can therefore be represented losslessly as plain
/// [`RegionKind::Text`] for backwards-compatible v0 output.
fn rich_document_is_plain(document: &RichTextDocument) -> bool {
    if document.background.is_some() || !document.has_no_embedded_math() {
        return false;
    }
    document.paragraphs.iter().all(|paragraph| {
        paragraph.style.is_default()
            && paragraph.inlines.iter().all(|inline| match inline {
                InlineNode::Run { style, .. } => style.is_default(),
                InlineNode::Hyperlink { .. } | InlineNode::EmbeddedMath { .. } => false,
            })
    })
}

fn insert_embedded_math(
    document: &mut RichTextDocument,
    offset_chars: Option<usize>,
    id: u64,
    statement: Statement,
    display_only: bool,
) {
    if document.paragraphs.is_empty() {
        document.paragraphs.push(Paragraph {
            style: ParagraphStyle::default(),
            inlines: vec![inline_from_parts(id, statement, display_only)],
        });
        return;
    }
    let Some(offset) = offset_chars else {
        if let Some(paragraph) = document.paragraphs.last_mut()
            && paragraph.inlines.len() < MAX_RICH_TEXT_INLINES_PER_PARAGRAPH
        {
            paragraph
                .inlines
                .push(inline_from_parts(id, statement, display_only));
        }
        return;
    };
    let mut remaining = offset;
    let paragraph_count = document.paragraphs.len();
    let mut target_index = None;
    for (paragraph_index, paragraph) in document.paragraphs.iter().enumerate() {
        let paragraph_len = paragraph.plain_text().chars().count();
        if remaining > paragraph_len && paragraph_index + 1 < paragraph_count {
            remaining = remaining.saturating_sub(paragraph_len + 1);
            continue;
        }
        target_index = Some(paragraph_index);
        break;
    }
    if let Some(paragraph_index) = target_index {
        insert_embedded_math_in_paragraph(
            &mut document.paragraphs[paragraph_index],
            remaining,
            id,
            statement,
            display_only,
        );
        return;
    }
    if let Some(paragraph) = document.paragraphs.last_mut()
        && paragraph.inlines.len() < MAX_RICH_TEXT_INLINES_PER_PARAGRAPH
    {
        paragraph
            .inlines
            .push(inline_from_parts(id, statement, display_only));
    }
}

fn inline_from_parts(id: u64, statement: Statement, display_only: bool) -> InlineNode {
    if display_only {
        InlineNode::embedded_display_math(id, statement)
    } else {
        InlineNode::embedded_math(id, statement)
    }
}

fn insert_embedded_math_in_paragraph(
    paragraph: &mut Paragraph,
    offset_chars: usize,
    id: u64,
    statement: Statement,
    display_only: bool,
) {
    if paragraph.inlines.len() >= MAX_RICH_TEXT_INLINES_PER_PARAGRAPH {
        return;
    }
    let mut remaining = offset_chars;
    let mut insert_at = None;
    for (index, inline) in paragraph.inlines.iter_mut().enumerate() {
        if remaining == 0 {
            insert_at = Some(index);
            break;
        }
        match inline {
            InlineNode::Run { text, style } => {
                let len = text.chars().count();
                if remaining < len {
                    let byte_index = text
                        .char_indices()
                        .nth(remaining)
                        .map(|(idx, _)| idx)
                        .unwrap_or(text.len());
                    let after = text.split_off(byte_index);
                    let style_after = style.clone();
                    paragraph.inlines.insert(
                        index + 1,
                        InlineNode::Run {
                            text: after,
                            style: style_after.clone(),
                        },
                    );
                    insert_at = Some(index + 1);
                    break;
                }
                if remaining == len {
                    insert_at = Some(index + 1);
                    break;
                }
                remaining = remaining.saturating_sub(len);
            }
            InlineNode::Hyperlink { runs, .. } => {
                let len: usize = runs.iter().map(|run| run.text.chars().count()).sum();
                if remaining <= len {
                    insert_at = Some(index + 1);
                    break;
                }
                remaining = remaining.saturating_sub(len);
            }
            InlineNode::EmbeddedMath { .. } => {}
        }
    }
    let index = insert_at.unwrap_or(paragraph.inlines.len());
    paragraph
        .inlines
        .insert(index, inline_from_parts(id, statement, display_only));
}

/// Remove the one-space placeholder at `offset_chars` and insert `statement`
/// at the same position.
fn insert_embedded_math_replacing_placeholder(
    document: &mut RichTextDocument,
    paragraph_index: usize,
    offset_chars: usize,
    id: u64,
    statement: Statement,
    display_only: bool,
) {
    let Some(paragraph) = document.paragraphs.get_mut(paragraph_index) else {
        return;
    };
    remove_placeholder_space_at(paragraph, offset_chars);
    insert_embedded_math_in_paragraph(paragraph, offset_chars, id, statement, display_only);
}

/// Remove a single placeholder space character at `offset_chars`.
fn remove_placeholder_space_at(paragraph: &mut Paragraph, offset_chars: usize) -> bool {
    let mut remaining = offset_chars;
    for inline_index in 0..paragraph.inlines.len() {
        let mut remove_inline = false;
        let mut remove_hyperlink = false;
        let matched = match &mut paragraph.inlines[inline_index] {
            InlineNode::Run { text, .. } => {
                let len = text.chars().count();
                if remaining < len {
                    let Some((byte_index, ch)) = text.char_indices().nth(remaining) else {
                        return false;
                    };
                    if ch != ' ' {
                        return false;
                    }
                    text.remove(byte_index);
                    remove_inline = text.is_empty();
                    true
                } else {
                    remaining -= len;
                    false
                }
            }
            InlineNode::Hyperlink { runs, .. } => {
                let len: usize = runs.iter().map(|run| run.text.chars().count()).sum();
                if remaining < len {
                    let mut rem = remaining;
                    let mut removed = false;
                    for run in runs.iter_mut() {
                        let run_len = run.text.chars().count();
                        if rem < run_len {
                            let Some((byte_index, ch)) = run.text.char_indices().nth(rem) else {
                                return false;
                            };
                            if ch != ' ' {
                                return false;
                            }
                            run.text.remove(byte_index);
                            removed = true;
                            break;
                        }
                        rem -= run_len;
                    }
                    if removed {
                        runs.retain(|run| !run.text.is_empty());
                        remove_hyperlink = runs.is_empty();
                    }
                    removed
                } else {
                    remaining -= len;
                    false
                }
            }
            InlineNode::EmbeddedMath { .. } => false,
        };
        if matched {
            if remove_inline || remove_hyperlink {
                paragraph.inlines.remove(inline_index);
            }
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// math50 expression and statement parsing
// ---------------------------------------------------------------------------

struct MathRegionMeta {
    optimize: bool,
    disable_calc: Option<bool>,
    /// True when the region's top-level math element is a bare expression
    /// rather than a definition or evaluation. Mathcad Prime displays such
    /// regions without calculating them.
    display_only: bool,
    display_unit: Option<String>,
    result_format: Option<ResultFormatOverride>,
    math_format: MathFormat,
}

fn parse_math_region(node: Node<'_, '_>) -> Result<(Statement, MathRegionMeta), McdxError> {
    let mut expression_node = None;
    let mut result_format = None;
    let mut math_format = MathFormat::default();
    let mut display_unit = None;
    for child in node.children() {
        if !child.is_element() {
            continue;
        }
        match local_name(child) {
            "resultFormat" => {
                result_format = Some(parse_result_format_override_node(child));
            }
            "formattingOverride" => math_format = parse_math_format(child),
            name => {
                if expression_node.replace(child).is_some() {
                    return Err(McdxError::Invalid(format!(
                        "unexpected extra <{name}> in math region"
                    )));
                }
            }
        }
    }

    let expression_node = expression_node
        .ok_or_else(|| McdxError::Invalid("math region has no expression".to_string()))?;
    let display_only = !matches!(
        local_name(expression_node),
        "define" | "globalDefine" | "eval" | "symEval"
    );
    let statement = match local_name(expression_node) {
        "define" | "localDefine" => parse_define(expression_node, 0)?,
        "globalDefine" => parse_global_define(expression_node, 0)?,
        "symEval" | "eval" => {
            let (expr, tail) = parse_evaluation(expression_node, 0)?;
            if tail.symbolic.is_none() {
                display_unit = tail.numeric.as_ref().and_then(NumericEval::unit_text);
            }
            with_tail(Statement::Evaluate(expr), tail)
        }
        _ => Statement::Evaluate(parse_expr(expression_node, 0)?),
    };
    let meta = MathRegionMeta {
        optimize: parse_bool_attr(node, "optimize").unwrap_or(false),
        disable_calc: parse_calc_disabled_attr(node),
        display_only,
        display_unit,
        result_format,
        math_format,
    };
    Ok((statement, meta))
}

fn statement_contains_placeholder(statement: &Statement) -> bool {
    let symbolic_contains = |keywords: &[SymbolicKeyword]| {
        keywords.iter().any(|keyword| {
            keyword.name == PLACEHOLDER_TOKEN
                || keyword.arguments.iter().any(expr_contains_placeholder)
        })
    };
    let numeric_contains = |numeric: Option<&NumericEval>| {
        numeric
            .and_then(|numeric| numeric.unit.as_ref())
            .is_some_and(expr_contains_placeholder)
    };
    match statement {
        Statement::Evaluate(expr) => expr_contains_placeholder(expr),
        Statement::Define { name, expr } | Statement::GlobalDefine { name, expr } => {
            name == PLACEHOLDER_TOKEN || expr_contains_placeholder(expr)
        }
        Statement::DefineElements { target, expr }
        | Statement::DefineDestructure { target, expr }
        | Statement::GlobalDefineDestructure { target, expr } => {
            expr_contains_placeholder(target) || expr_contains_placeholder(expr)
        }
        Statement::DefineFunction { name, params, body } => {
            name == PLACEHOLDER_TOKEN
                || params.iter().any(|param| param == PLACEHOLDER_TOKEN)
                || expr_contains_placeholder(body)
        }
        Statement::SymbolicEval { expr, keywords, .. } => {
            expr_contains_placeholder(expr) || symbolic_contains(keywords)
        }
        Statement::SymbolicChain {
            base,
            symbolic,
            numeric,
        } => {
            statement_contains_placeholder(base)
                || symbolic_contains(&symbolic.keywords)
                || numeric_contains(numeric.as_ref())
        }
        Statement::ShownDefinition { base, numeric } => {
            statement_contains_placeholder(base) || numeric_contains(Some(numeric))
        }
    }
}

fn bounds_contains_placeholder(bounds: &IterationBounds) -> bool {
    match bounds {
        IterationBounds::Bounds { lower, upper } => {
            expr_contains_placeholder(lower) || expr_contains_placeholder(upper)
        }
        IterationBounds::Range(range) => expr_contains_placeholder(range),
    }
}

fn steps_contain_placeholder(steps: &[ProgramStep]) -> bool {
    steps.iter().any(|step| match step {
        ProgramStep::LocalAssign { target, expr }
        | ProgramStep::LocalDestructure { target, expr } => {
            expr_contains_placeholder(target) || expr_contains_placeholder(expr)
        }
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            expr_contains_placeholder(condition)
                || steps_contain_placeholder(then_body)
                || branches.iter().any(|branch| {
                    expr_contains_placeholder(&branch.condition)
                        || steps_contain_placeholder(&branch.body)
                })
                || else_body.as_deref().is_some_and(steps_contain_placeholder)
        }
        ProgramStep::For {
            var,
            iterable,
            body,
        } => {
            var == PLACEHOLDER_TOKEN
                || expr_contains_placeholder(iterable)
                || steps_contain_placeholder(body)
        }
        ProgramStep::While { condition, body } => {
            expr_contains_placeholder(condition) || steps_contain_placeholder(body)
        }
        ProgramStep::Try { body, on_error } => {
            steps_contain_placeholder(body) || steps_contain_placeholder(on_error)
        }
        ProgramStep::Break | ProgramStep::Continue => false,
        ProgramStep::Return(expr) | ProgramStep::Expr(expr) => expr_contains_placeholder(expr),
    })
}

fn expr_contains_placeholder(expr: &Expr) -> bool {
    match expr {
        Expr::Number(_) | Expr::Bool(_) | Expr::String(_) | Expr::AffineQuantity { .. } => false,
        Expr::Ident(name) => name == PLACEHOLDER_TOKEN,
        Expr::Neg(inner) | Expr::Not(inner) => expr_contains_placeholder(inner),
        Expr::Call { name, args } => {
            name == PLACEHOLDER_TOKEN || args.iter().any(expr_contains_placeholder)
        }
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => {
            expr_contains_placeholder(lhs) || expr_contains_placeholder(rhs)
        }
        Expr::Vector(items) | Expr::Matrix { data: items, .. } => {
            items.iter().any(expr_contains_placeholder)
        }
        Expr::Range { start, next, end } => {
            expr_contains_placeholder(start)
                || next.as_deref().is_some_and(expr_contains_placeholder)
                || expr_contains_placeholder(end)
        }
        Expr::Index { target, indices } => {
            expr_contains_placeholder(target) || indices.iter().any(expr_contains_placeholder)
        }
        Expr::Derivative { var, order, body } | Expr::PartialDerivative { var, order, body } => {
            var == PLACEHOLDER_TOKEN
                || order.as_deref().is_some_and(expr_contains_placeholder)
                || expr_contains_placeholder(body)
        }
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            ..
        } => {
            var == PLACEHOLDER_TOKEN
                || expr_contains_placeholder(lower)
                || expr_contains_placeholder(upper)
                || expr_contains_placeholder(body)
        }
        Expr::Summation { var, bounds, body } | Expr::Product { var, bounds, body } => {
            var == PLACEHOLDER_TOKEN
                || bounds_contains_placeholder(bounds)
                || expr_contains_placeholder(body)
        }
        Expr::Gradient { vars, body } => {
            vars.iter().any(|var| var == PLACEHOLDER_TOKEN) || expr_contains_placeholder(body)
        }
        Expr::Limit {
            var, target, body, ..
        } => {
            var == PLACEHOLDER_TOKEN
                || expr_contains_placeholder(target)
                || expr_contains_placeholder(body)
        }
        Expr::Program(steps) => steps_contain_placeholder(steps),
    }
}

fn parse_eval(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let mut expression_node = None;
    for child in node.children() {
        if !child.is_element() {
            continue;
        }
        match local_name(child) {
            "unitOverride" | "result" => {}
            name => {
                if expression_node.replace(child).is_some() {
                    return Err(McdxError::Invalid(format!(
                        "unexpected extra <{name}> in eval"
                    )));
                }
            }
        }
    }
    let expression_node =
        expression_node.ok_or_else(|| McdxError::Invalid("eval has no expression".to_string()))?;
    parse_expr(expression_node, depth + 1)
}

fn parse_define(node: Node<'_, '_>, depth: usize) -> Result<Statement, McdxError> {
    let children: Vec<Node<'_, '_>> = node.children().filter(Node::is_element).collect();
    if children.len() < 2 {
        return Err(McdxError::Invalid(if children.is_empty() {
            "define has no target".to_string()
        } else {
            "define has no expression".to_string()
        }));
    }
    if children.len() > 2 {
        return Err(McdxError::Invalid(format!(
            "unexpected extra <{}> in define",
            local_name(children[2])
        )));
    }
    let target = children[0];
    let value = children[1];
    match local_name(target) {
        "id" => {
            let name = definition_name(&parse_id(target)?);
            let (expr, tail) = parse_evaluation(value, depth + 1)?;
            Ok(with_tail(Statement::Define { name, expr }, tail))
        }
        "matrix" | "parens" => {
            let elements = parse_expr(target, depth + 1)?;
            if elements.destructure_entries().is_none() {
                return Err(McdxError::Unsupported {
                    element: local_name(target).to_string(),
                });
            }
            let (expr, tail) = parse_evaluation(value, depth + 1)?;
            Ok(with_tail(
                Statement::DefineDestructure {
                    target: elements,
                    expr,
                },
                tail,
            ))
        }
        "apply" => {
            let mut parts = target.children().filter(Node::is_element);
            let callee = parts.next().ok_or_else(|| {
                McdxError::Invalid("define target apply has no callee".to_string())
            })?;
            if local_name(callee) != "id" {
                // Elements or a column of an array.
                let elements = parse_expr(target, depth + 1)?;
                if elements.element_target().is_none() {
                    return Err(McdxError::Unsupported {
                        element: local_name(callee).to_string(),
                    });
                }
                let (expr, tail) = parse_evaluation(value, depth + 1)?;
                let statement = Statement::DefineElements {
                    target: elements,
                    expr,
                };
                return Ok(with_tail(statement, tail));
            }
            let name = definition_name(&parse_id(callee)?);
            let mut params = Vec::new();
            for param in parts {
                if local_name(param) != "id" {
                    return Err(McdxError::Unsupported {
                        element: local_name(param).to_string(),
                    });
                }
                let param_name = definition_name(&parse_id(param)?);
                if params
                    .iter()
                    .any(|existing: &String| existing == &param_name)
                {
                    return Err(McdxError::Invalid(format!(
                        "duplicate function parameter '{param_name}' in define"
                    )));
                }
                params.push(param_name);
            }
            let (body, tail) = parse_evaluation(value, depth + 1)?;
            Ok(with_tail(
                Statement::DefineFunction { name, params, body },
                tail,
            ))
        }
        "function" => parse_function_define(target, value, depth),
        other => Err(McdxError::Unsupported {
            element: other.to_string(),
        }),
    }
}

fn parse_global_define(node: Node<'_, '_>, depth: usize) -> Result<Statement, McdxError> {
    let children: Vec<Node<'_, '_>> = node.children().filter(Node::is_element).collect();
    if children.len() != 2 {
        return Err(McdxError::Invalid(format!(
            "globalDefine expects 2 children, got {}",
            children.len()
        )));
    }
    let target = children[0];
    match local_name(target) {
        "id" => {
            let name = definition_name(&parse_id(target)?);
            let (expr, tail) = parse_evaluation(children[1], depth + 1)?;
            Ok(with_tail(Statement::GlobalDefine { name, expr }, tail))
        }
        "matrix" | "parens" => {
            let elements = parse_expr(target, depth + 1)?;
            if elements.destructure_entries().is_none() {
                return Err(McdxError::Unsupported {
                    element: local_name(target).to_string(),
                });
            }
            let (expr, tail) = parse_evaluation(children[1], depth + 1)?;
            Ok(with_tail(
                Statement::GlobalDefineDestructure {
                    target: elements,
                    expr,
                },
                tail,
            ))
        }
        other => Err(McdxError::Unsupported {
            element: other.to_string(),
        }),
    }
}

fn parse_function_define(
    function: Node<'_, '_>,
    value: Node<'_, '_>,
    depth: usize,
) -> Result<Statement, McdxError> {
    let mut children = function.children().filter(Node::is_element);
    let name_node = children
        .next()
        .ok_or_else(|| McdxError::Invalid("function definition has no name".to_string()))?;
    let bound_vars = children.next().ok_or_else(|| {
        McdxError::Invalid("function definition has no bound variables".to_string())
    })?;
    if let Some(extra) = children.next() {
        return Err(McdxError::Invalid(format!(
            "unexpected extra <{}> in function definition",
            local_name(extra)
        )));
    }
    if local_name(name_node) != "id" {
        return Err(McdxError::Unsupported {
            element: local_name(name_node).to_string(),
        });
    }
    if local_name(bound_vars) != "boundVars" {
        return Err(McdxError::Invalid(format!(
            "expected <boundVars> in function definition, found <{}>",
            local_name(bound_vars)
        )));
    }
    let name = definition_name(&parse_id(name_node)?);
    let mut params = Vec::new();
    for param_node in bound_vars.children().filter(Node::is_element) {
        let param_node = unwrap_parens(param_node)?;
        let param_name = match local_name(param_node) {
            "id" => definition_name(&parse_id(param_node)?),
            "placeholder" => PLACEHOLDER_TOKEN.to_string(),
            other => {
                return Err(McdxError::Invalid(format!(
                    "function parameter must be an <id>, found <{other}>"
                )));
            }
        };
        if params.iter().any(|existing| existing == &param_name) {
            return Err(McdxError::Invalid(format!(
                "duplicate function parameter '{param_name}' in define"
            )));
        }
        params.push(param_name);
    }
    let (body, tail) = parse_evaluation(value, depth + 1)?;
    Ok(with_tail(
        Statement::DefineFunction { name, params, body },
        tail,
    ))
}

/// The symbolic evaluation behind an expression and the numeric one after it.
#[derive(Default)]
struct EvaluationTail {
    symbolic: Option<SymbolicSpec>,
    numeric: Option<NumericEval>,
}

fn with_tail(base: Statement, tail: EvaluationTail) -> Statement {
    match (tail.symbolic, tail.numeric) {
        (Some(symbolic), numeric) => base.with_symbolic(symbolic, numeric),
        (None, Some(numeric)) => base.with_shown_value(numeric),
        (None, None) => base,
    }
}

/// Parse the expression of a definition or evaluation together with the
/// `symEval` and `eval` elements wrapped around it.
fn parse_evaluation(node: Node<'_, '_>, depth: usize) -> Result<(Expr, EvaluationTail), McdxError> {
    match local_name(node) {
        "symEval" => {
            let (expr, symbolic) = parse_sym_eval(node, depth)?;
            let tail = EvaluationTail {
                symbolic: Some(symbolic),
                numeric: None,
            };
            Ok((expr, tail))
        }
        "eval" => {
            let mut children = node.children().filter(Node::is_element);
            let unit = parse_unit_override(node, depth)?;
            let numeric = Some(NumericEval { unit });
            let Some(inner) = children.find(|child| local_name(*child) == "symEval") else {
                let tail = EvaluationTail {
                    symbolic: None,
                    numeric,
                };
                return Ok((parse_eval(node, depth)?, tail));
            };
            let (expr, symbolic) = parse_sym_eval(inner, depth + 1)?;
            let tail = EvaluationTail {
                symbolic: Some(symbolic),
                numeric,
            };
            Ok((expr, tail))
        }
        _ => Ok((parse_expr(node, depth)?, EvaluationTail::default())),
    }
}

/// The unit chosen for the result of an `eval` element, if any.
fn parse_unit_override(node: Node<'_, '_>, depth: usize) -> Result<Option<Expr>, McdxError> {
    let unit = node
        .children()
        .filter(Node::is_element)
        .find(|child| local_name(*child) == "unitOverride")
        .and_then(|unit| unit.children().find(Node::is_element))
        .filter(|unit| local_name(*unit) != "placeholder")
        .map(|unit| parse_expr(unit, depth + 1))
        .transpose()?;
    Ok(unit.filter(|unit| unit_text(unit).is_some()))
}

fn parse_sym_eval(node: Node<'_, '_>, depth: usize) -> Result<(Expr, SymbolicSpec), McdxError> {
    if depth > MAX_EXPR_DEPTH {
        return Err(McdxError::Invalid(
            "symEval is nested too deeply".to_string(),
        ));
    }
    let mut expression_node = None;
    let mut keywords = Vec::new();
    for child in node.children().filter(Node::is_element) {
        match local_name(child) {
            "command" => {
                if let Some(keyword) = parse_command_keyword(child)? {
                    keywords.push(keyword);
                }
            }
            "symResult" => {}
            _ => {
                if expression_node.replace(child).is_some() {
                    return Err(McdxError::Invalid(
                        "symEval has more than one expression".to_string(),
                    ));
                }
            }
        }
    }
    let expression_node = expression_node
        .ok_or_else(|| McdxError::Invalid("symEval has no expression".to_string()))?;
    // `expr → a → b` applies the keywords one after the other, like a stack.
    let expr = if local_name(expression_node) == "symEval" {
        let (expr, inner) = parse_sym_eval(expression_node, depth + 1)?;
        keywords.splice(0..0, inner.keywords);
        expr
    } else {
        parse_expr(expression_node, depth + 1)?
    };
    let symbolic = SymbolicSpec {
        keywords,
        hide_lhs: parse_bool_attr(node, "hide-lhs").unwrap_or(false),
        hide_keywords: parse_bool_attr(node, "hide-keywords").unwrap_or(false),
    };
    Ok((expr, symbolic))
}

/// Flatten Prime's left-nested `<sequence>` argument-separator tree into its
/// comma-separated items, preserving source order.
fn collect_command_items<'a, 'input>(node: Node<'a, 'input>, out: &mut Vec<Node<'a, 'input>>) {
    for child in node.children().filter(Node::is_element) {
        if local_name(child) == "sequence" {
            collect_command_items(child, out);
        } else if local_name(child) != "placeholder" {
            out.push(child);
        }
    }
}

fn parse_command_keyword(node: Node<'_, '_>) -> Result<Option<SymbolicKeyword>, McdxError> {
    let mut children = Vec::new();
    for child in node.children().filter(Node::is_element) {
        if local_name(child) == "sequence" {
            collect_command_items(child, &mut children);
        } else if local_name(child) != "placeholder" {
            children.push(child);
        }
    }
    if children.is_empty() {
        return Ok(None);
    }
    let first = children[0];
    let mut name = None;
    let mut arguments = Vec::new();
    match local_name(first) {
        "id" => {
            let text = parse_id(first)?;
            if text == "%" || text.is_empty() {
                return Ok(None);
            }
            name = Some(text);
        }
        "str" => {
            let text = element_text(first).trim().to_string();
            if !text.is_empty() {
                name = Some(text);
            }
        }
        "apply" => {
            let expr = parse_expr(first, 2)?;
            match expr {
                Expr::Call {
                    name: call_name,
                    args,
                } => {
                    name = Some(call_name);
                    arguments.extend(args);
                }
                Expr::Ident(text) => name = Some(text),
                _ => {
                    return Err(McdxError::Invalid(
                        "unsupported symbolic command expression".to_string(),
                    ));
                }
            }
        }
        _ => {
            let expr = parse_expr(first, 2)?;
            match expr {
                Expr::Ident(text) => name = Some(text),
                _ => {
                    return Err(McdxError::Invalid(
                        "symbolic command must be an identifier".to_string(),
                    ));
                }
            }
        }
    }
    for child in &children[1..] {
        arguments.push(parse_expr(*child, 2)?);
    }
    let Some(name) = name else {
        return Ok(None);
    };
    let name = name.trim().replace(' ', "_");
    if name.is_empty() {
        return Ok(None);
    }
    Ok(Some(SymbolicKeyword { name, arguments }))
}

fn unwrap_parens<'a, 'input>(mut node: Node<'a, 'input>) -> Result<Node<'a, 'input>, McdxError> {
    let mut levels = 0usize;
    while local_name(node) == "parens" {
        levels += 1;
        if levels > MAX_EXPR_DEPTH {
            return Err(McdxError::Invalid(
                "math expression nesting is too deep".to_string(),
            ));
        }
        let mut children = node.children().filter(Node::is_element);
        let Some(inner) = children.next() else {
            return Err(McdxError::Invalid(
                "parens has no inner expression".to_string(),
            ));
        };
        if children.next().is_some() {
            return Err(McdxError::Invalid(
                "parens expects exactly one expression".to_string(),
            ));
        }
        node = inner;
    }
    Ok(node)
}

fn parse_expr(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    if depth > MAX_EXPR_DEPTH {
        return expr_too_deep_err();
    }
    match local_name(node) {
        "real" => parse_real(node),
        "imag" => parse_imag(node),
        "complex" => parse_complex(node, depth),
        "str" => parse_str_expr(node),
        "parens" => parse_parens(node, depth),
        "range" => parse_range(node, depth),
        "unitedValue" => parse_united_value(node, depth),
        "eval" => parse_eval(node, depth),
        "provenance" => parse_provenance(node, depth),
        "id" => parse_id_expr(node),
        "placeholder" => Ok(Expr::Ident(PLACEHOLDER_TOKEN.to_string())),
        "apply" => parse_apply(node, depth),
        "matrix" => parse_matrix(node, depth),
        "mixed" => parse_mixed(node, depth),
        "program" => parse_program_expr(node, depth),
        "if" => parse_single_if_expr(node, depth),
        "for" | "while" | "tryCatch" | "return" | "break" | "continue" | "localDefine" => {
            parse_single_program_step_expr(node, depth)
        }
        "Find" | "Minimize" | "Maximize" | "Minerr" | "Odesolve" | "Pdesolve" | "polyroots" => {
            parse_solver_expr(node, depth)
        }
        other => unsupported_element_err(other),
    }
}

#[inline(never)]
fn expr_too_deep_err() -> Result<Expr, McdxError> {
    Err(McdxError::Invalid(
        "math expression nesting is too deep".to_string(),
    ))
}

#[inline(never)]
fn parse_str_expr(node: Node<'_, '_>) -> Result<Expr, McdxError> {
    Ok(Expr::String(element_text(node)))
}

#[inline(never)]
fn parse_id_expr(node: Node<'_, '_>) -> Result<Expr, McdxError> {
    Ok(ident_expr(&parse_id(node)?))
}

#[inline(never)]
fn parse_single_if_expr(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    Ok(Expr::Program(vec![parse_if_step(node, depth)?]))
}

#[inline(never)]
fn parse_single_program_step_expr(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    Ok(Expr::Program(vec![parse_program_step(node, depth)?]))
}

#[inline(never)]
fn parse_solver_expr(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    parse_solver_call(node, &collect_element_children(node), depth)
}

fn collect_element_children<'a, 'input>(node: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    node.children().filter(Node::is_element).collect()
}

fn parse_matrix(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let mut cells = Vec::new();
    for child in node.children().filter(Node::is_element) {
        if local_name(child) == "display" {
            continue;
        }
        cells.push(parse_expr(child, depth + 1)?);
    }
    let rows = attr_local(node, "rows").and_then(|raw| raw.trim().parse::<usize>().ok());
    let cols = attr_local(node, "cols").and_then(|raw| raw.trim().parse::<usize>().ok());
    let (rows, cols) = match (rows, cols) {
        (Some(rows), Some(cols)) => (rows, cols),
        (None, None) if cells.len() == 1 => (1, 1),
        _ => {
            return Err(McdxError::Invalid(
                "matrix requires positive rows and cols attributes".to_string(),
            ));
        }
    };
    if rows == 0 || cols == 0 {
        return Err(McdxError::Invalid(
            "matrix dimensions must be non-zero".to_string(),
        ));
    }
    let expected = rows
        .checked_mul(cols)
        .ok_or_else(|| McdxError::Invalid("matrix dimensions overflow".to_string()))?;
    if cells.len() != expected {
        return Err(McdxError::Invalid(format!(
            "matrix has {} element(s), expected {rows}x{cols}={expected}",
            cells.len()
        )));
    }
    // math50 serializes matrix elements column-major; the AST stores them
    // row-major.
    let mut data = Vec::with_capacity(expected);
    for row in 0..rows {
        for col in 0..cols {
            data.push(cells[col * rows + row].clone());
        }
    }
    Ok(Expr::Matrix { rows, cols, data })
}

fn parse_mixed(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let mut whole = None;
    let mut numerator = None;
    let mut denominator = None;
    for child in node.children().filter(Node::is_element) {
        let inner = child.children().find(Node::is_element).ok_or_else(|| {
            McdxError::Invalid(format!("<{}> has no expression", local_name(child)))
        })?;
        match local_name(child) {
            "whole" => whole = Some(parse_expr(inner, depth + 1)?),
            "numerator" => numerator = Some(parse_expr(inner, depth + 1)?),
            "denominator" => denominator = Some(parse_expr(inner, depth + 1)?),
            other => {
                return Err(McdxError::Invalid(format!(
                    "unexpected <{other}> in mixed number"
                )));
            }
        }
    }
    let (Some(whole), Some(numerator), Some(denominator)) = (whole, numerator, denominator) else {
        return Err(McdxError::Invalid(
            "mixed number requires whole, numerator, and denominator".to_string(),
        ));
    };
    let fraction = Expr::Binary {
        op: BinOp::Div,
        lhs: Box::new(numerator),
        rhs: Box::new(denominator),
    };
    Ok(Expr::Binary {
        op: BinOp::Add,
        lhs: Box::new(whole),
        rhs: Box::new(fraction),
    })
}

fn parse_program_expr(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let steps = parse_program_steps_children(node, depth)?;
    if steps.is_empty() {
        return Err(McdxError::Invalid("program has no steps".to_string()));
    }
    Ok(Expr::Program(steps))
}

fn parse_program_steps_children(
    program_node: Node<'_, '_>,
    depth: usize,
) -> Result<Vec<ProgramStep>, McdxError> {
    let mut steps = Vec::new();
    for child in program_node.children().filter(Node::is_element) {
        steps.push(parse_program_step(child, depth + 1)?);
    }
    Ok(steps)
}

fn parse_program_container(
    node: Node<'_, '_>,
    depth: usize,
) -> Result<Vec<ProgramStep>, McdxError> {
    if local_name(node) == "program" {
        return parse_program_steps_children(node, depth);
    }
    if let Some(program_child) = node
        .children()
        .filter(Node::is_element)
        .find(|child| local_name(*child) == "program")
    {
        return parse_program_steps_children(program_child, depth);
    }
    if let Some(first) = node.children().find(Node::is_element) {
        return Ok(vec![parse_program_step(first, depth + 1)?]);
    }
    Ok(Vec::new())
}

fn parse_program_step(node: Node<'_, '_>, depth: usize) -> Result<ProgramStep, McdxError> {
    if depth > MAX_EXPR_DEPTH {
        return Err(McdxError::Invalid(
            "math expression nesting is too deep".to_string(),
        ));
    }
    match local_name(node) {
        "localDefine" => {
            let children = collect_element_children(node);
            if children.len() != 2 {
                return Err(McdxError::Invalid(format!(
                    "localDefine expects 2 children, got {}",
                    children.len()
                )));
            }
            let target = parse_expr(children[0], depth + 1)?;
            let expr = parse_expr(children[1], depth + 1)?;
            if target.destructure_entries().is_some() {
                return Ok(ProgramStep::LocalDestructure { target, expr });
            }
            if !matches!(target, Expr::Ident(_) | Expr::Index { .. })
                && target.element_target().is_none()
            {
                return Err(McdxError::Invalid(
                    "localDefine target must be an identifier, indexed element, matrix of targets, or matrix column"
                        .to_string(),
                ));
            }
            Ok(ProgramStep::LocalAssign { target, expr })
        }
        "if" => parse_if_step(node, depth),
        "for" => {
            let children = collect_element_children(node);
            if children.len() != 3 {
                return Err(McdxError::Invalid(format!(
                    "for expects 3 children, got {}",
                    children.len()
                )));
            }
            let var_node = unwrap_parens(children[0])?;
            let var = if local_name(var_node) == "id" {
                parse_id(var_node)?
            } else if local_name(var_node) == "boundVars" {
                let first = var_node
                    .children()
                    .find(Node::is_element)
                    .ok_or_else(|| McdxError::Invalid("for boundVars is empty".to_string()))?;
                let first = unwrap_parens(first)?;
                if local_name(first) != "id" {
                    return Err(McdxError::Invalid(
                        "for loop variable must be an identifier".to_string(),
                    ));
                }
                parse_id(first)?
            } else {
                return Err(McdxError::Invalid(
                    "for loop variable must be an identifier".to_string(),
                ));
            };
            let iterable = parse_expr(children[1], depth + 1)?;
            let body = parse_program_container(children[2], depth + 1)?;
            Ok(ProgramStep::For {
                var,
                iterable,
                body,
            })
        }
        "while" => {
            let children = collect_element_children(node);
            if children.len() != 2 {
                return Err(McdxError::Invalid(format!(
                    "while expects 2 children, got {}",
                    children.len()
                )));
            }
            let condition = parse_expr(children[0], depth + 1)?;
            let body = parse_program_container(children[1], depth + 1)?;
            Ok(ProgramStep::While { condition, body })
        }
        "tryCatch" => {
            let children = collect_element_children(node);
            if children.len() != 2 {
                return Err(McdxError::Invalid(format!(
                    "tryCatch expects 2 children, got {}",
                    children.len()
                )));
            }
            let body = parse_program_container(children[0], depth + 1)?;
            let on_error = parse_program_container(children[1], depth + 1)?;
            Ok(ProgramStep::Try { body, on_error })
        }
        "return" => {
            let inner = node
                .children()
                .find(Node::is_element)
                .ok_or_else(|| McdxError::Invalid("return has no expression".to_string()))?;
            Ok(ProgramStep::Return(parse_expr(inner, depth + 1)?))
        }
        "break" => Ok(ProgramStep::Break),
        "continue" => Ok(ProgramStep::Continue),
        "program" => Ok(ProgramStep::Expr(parse_program_expr(node, depth)?)),
        "otherwise" => Err(McdxError::Unsupported {
            element: "otherwise".to_string(),
        }),
        _ => Ok(ProgramStep::Expr(parse_expr(node, depth + 1)?)),
    }
}

fn parse_test_then_pair(
    node: Node<'_, '_>,
    depth: usize,
) -> Result<(Expr, Vec<ProgramStep>), McdxError> {
    let mut test = None;
    let mut then = None;
    for child in node.children().filter(Node::is_element) {
        match local_name(child) {
            "test" => {
                let inner = child
                    .children()
                    .find(Node::is_element)
                    .ok_or_else(|| McdxError::Invalid("if test has no expression".to_string()))?;
                test = Some(parse_expr(inner, depth + 1)?);
            }
            "then" => {
                then = Some(parse_program_container(child, depth + 1)?);
            }
            other => {
                return Err(McdxError::Invalid(format!(
                    "unexpected <{other}> in conditional branch"
                )));
            }
        }
    }
    let test = test.ok_or_else(|| McdxError::Invalid("if branch has no test".to_string()))?;
    let then = then.ok_or_else(|| McdxError::Invalid("if branch has no then".to_string()))?;
    Ok((test, then))
}

fn parse_if_step(node: Node<'_, '_>, depth: usize) -> Result<ProgramStep, McdxError> {
    let children = collect_element_children(node);
    let mut index;
    if children.len() < 2 {
        return Err(McdxError::Invalid(
            "if requires test and then children".to_string(),
        ));
    }
    let (condition, then_body) = {
        let first = children[0];
        let second = children[1];
        if local_name(first) == "test" || local_name(first) == "then" {
            let mut test = None;
            let mut then = None;
            for child in [first, second] {
                match local_name(child) {
                    "test" => {
                        let inner = child.children().find(Node::is_element).ok_or_else(|| {
                            McdxError::Invalid("if test has no expression".to_string())
                        })?;
                        test = Some(parse_expr(inner, depth + 1)?);
                    }
                    "then" => then = Some(parse_program_container(child, depth + 1)?),
                    other => {
                        return Err(McdxError::Invalid(format!(
                            "expected <test>/<then>, found <{other}>"
                        )));
                    }
                }
            }
            let test = test.ok_or_else(|| McdxError::Invalid("if has no test".to_string()))?;
            let then = then.ok_or_else(|| McdxError::Invalid("if has no then".to_string()))?;
            index = 2usize;
            (test, then)
        } else {
            // Tolerate legacy flat `if(test, then, ...)` declarations.
            let condition = parse_expr(first, depth + 1)?;
            let then_body = parse_program_container(second, depth + 1)?;
            index = 2usize;
            (condition, then_body)
        }
    };
    let mut branches = Vec::new();
    let mut else_body = None;
    while index < children.len() {
        let child = children[index];
        match local_name(child) {
            "elseif" => {
                let (condition, body) = parse_test_then_pair(child, depth)?;
                branches.push(ConditionalBranch {
                    kind: ConditionalBranchKind::ElseIf,
                    condition,
                    body,
                });
            }
            "alsoif" => {
                let (condition, body) = parse_test_then_pair(child, depth)?;
                branches.push(ConditionalBranch {
                    kind: ConditionalBranchKind::AlsoIf,
                    condition,
                    body,
                });
            }
            "else" => {
                else_body = Some(parse_program_container(child, depth + 1)?);
            }
            other => {
                return Err(McdxError::Invalid(format!(
                    "unexpected <{other}> in if step"
                )));
            }
        }
        index += 1;
    }
    Ok(ProgramStep::If {
        condition,
        then_body,
        branches,
        else_body,
    })
}

fn parse_solver_call(
    callee_node: Node<'_, '_>,
    operands: &[Node<'_, '_>],
    depth: usize,
) -> Result<Expr, McdxError> {
    let name = normalize_solver_name(local_name(callee_node));
    let mut args = Vec::new();
    for operand in operands {
        if local_name(*operand) == "sequence" {
            let mut saw_child = false;
            for child in operand.children().filter(Node::is_element) {
                saw_child = true;
                args.push(parse_expr(child, depth + 1)?);
            }
            if !saw_child {
                return Err(McdxError::Invalid("sequence has no arguments".to_string()));
            }
        } else {
            args.push(parse_expr(*operand, depth + 1)?);
        }
    }
    args.extend(ode_method(callee_node, &name));
    Ok(Expr::Call { name, args })
}

/// The method chosen in the menu of `Odesolve`, as its last argument.
fn ode_method(callee: Node<'_, '_>, name: &str) -> Option<Expr> {
    let method = attr_local(callee, "algorithm").filter(|_| name == "odesolve")?;
    matches!(method, "fixed" | "adaptive" | "radau").then(|| Expr::String(method.to_owned()))
}

/// Algorithms chosen in the menus of solving functions that Mathcrab does not
/// offer, with the name of the function.
///
/// The ones of `polyroots` and `genfit` lead to the same solution.
fn replaced_algorithms<'a>(math: Node<'a, '_>) -> Vec<(String, &'a str)> {
    let mut found = Vec::new();
    for node in math.descendants().filter(Node::is_element) {
        let Some(algorithm) = attr_local(node, "algorithm") else {
            continue;
        };
        let name = match local_name(node) {
            "id" => element_text(node).trim().to_owned(),
            element => element.to_owned(),
        };
        let used_here = match name.to_ascii_lowercase().as_str() {
            "find" | "minerr" => ["", "autoSelect", "nonlinearLevenbergMarquardt"],
            "minimize" | "maximize" => ["", "autoSelect", "autoSelect"],
            "pdesolve" | "numol" => ["", "autoSelect", "recursive5PointDifferences"],
            _ => continue,
        };
        if !used_here.contains(&algorithm) {
            found.push((name, algorithm));
        }
    }
    found
}

fn normalize_solver_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "find" | "minimize" | "maximize" | "minerr" | "odesolve" | "pdesolve" | "polyroots" => {
            lower
        }
        _ => name.to_string(),
    }
}

fn normalize_call_name(name: &str) -> String {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "odesolve" | "pdesolve" | "polyroots" => lower,
        _ => trimmed.to_string(),
    }
}

fn is_scriptable_control(element: &str) -> bool {
    matches!(
        element,
        "ComboBoxControl"
            | "ListBoxScriptableControl"
            | "CheckBoxScriptableControl"
            | "TextBoxScriptableControl"
            | "RadioButtonScriptableControl"
            | "ButtonScriptableControl"
            | "SliderScriptableControl"
    )
}

fn parse_apply(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let mut children = node.children().filter(Node::is_element);
    let operator_node = children
        .next()
        .ok_or_else(|| McdxError::Invalid("apply has no operator".to_string()))?;
    let operator = local_name(operator_node);
    let operands: Vec<Node<'_, '_>> = children.collect();
    match operator {
        "plus" | "minus" | "mult" | "div" | "pow" | "equal" | "notEqual" | "lessThan"
        | "lessOrEqual" | "greaterThan" | "greaterOrEqual" | "and" | "or" => {
            parse_binary_apply(operator, &operands, depth)
        }
        "neg" | "sqrt" | "absval" | "not" | "factorial" | "percent" | "conjugate" | "transpose"
        | "determinant" | "vectorize" | "vectorSum" | "degree_op" => {
            parse_unary_apply(operator, &operands, depth)
        }
        "scale" => parse_scale_apply(&operands, depth),
        "nthRoot" => parse_nth_root_apply(&operands, depth),
        "log" => parse_log_apply(&operands, depth),
        "indexer" => parse_indexer_apply(&operands, depth),
        "matrow" | "matcol" | "crossProduct" | "polar" | "elementOf" | "xor" => {
            parse_named_binary_apply(operator, &operands, depth)
        }
        "integral" => parse_integral_op(operator_node, &operands, depth),
        "derivative" | "partDerivative" => parse_derivative_op(operator, &operands, depth),
        "summation" | "product" => parse_iteration_op(operator, &operands, depth),
        "limit" => parse_limit_op(operator_node, &operands, depth),
        "gradient" => parse_gradient_op(&operands, depth),
        "id" => parse_id_apply(operator_node, &operands, depth),
        "functionDerivative" => parse_function_derivative_apply(operator_node, operator),
        "apply" => parse_nested_apply(operator_node, operator, &operands, depth),
        "Find" | "Minimize" | "Maximize" | "Minerr" | "Odesolve" | "Pdesolve" | "polyroots" => {
            parse_solver_call(operator_node, &operands, depth)
        }
        other => unsupported_element_err(other),
    }
}

#[inline(never)]
fn unsupported_element_err(element: &str) -> Result<Expr, McdxError> {
    Err(McdxError::Unsupported {
        element: element.to_string(),
    })
}

#[inline(never)]
fn parse_log_apply(operands: &[Node<'_, '_>], depth: usize) -> Result<Expr, McdxError> {
    let args = operands
        .iter()
        .filter(|operand| local_name(**operand) != "placeholder")
        .map(|operand| parse_expr(*operand, depth + 1))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Expr::Call {
        name: "log".to_string(),
        args,
    })
}

#[inline(never)]
fn parse_function_derivative_apply(
    operator_node: Node<'_, '_>,
    operator: &str,
) -> Result<Expr, McdxError> {
    match prime_function_name(operator_node.parent_element()) {
        Some(name) => Ok(Expr::Ident(name)),
        None => unsupported_element_err(operator),
    }
}

#[inline(never)]
fn parse_nested_apply(
    operator_node: Node<'_, '_>,
    operator: &str,
    operands: &[Node<'_, '_>],
    depth: usize,
) -> Result<Expr, McdxError> {
    let Some(name) = prime_function_name(Some(operator_node)) else {
        return unsupported_element_err(operator);
    };
    let args = operands
        .iter()
        .map(|operand| parse_expr(*operand, depth + 1))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Expr::Call { name, args })
}

/// Name `f′` of a prime operator applied to a function name, possibly several
/// times: `<apply><functionDerivative/><id>f</id></apply>`.
fn prime_function_name(node: Option<Node<'_, '_>>) -> Option<String> {
    let mut node = node?;
    let mut order = 0;
    while local_name(node) == "apply" {
        let mut children = node.children().filter(Node::is_element);
        if local_name(children.next()?) != "functionDerivative" {
            return None;
        }
        node = children.next()?;
        order += 1;
    }
    if order == 0 || local_name(node) != "id" {
        return None;
    }
    let mut name = parse_id(node).ok()?;
    name.extend(std::iter::repeat_n(PRIME_OPERATOR, order));
    Some(name)
}

#[inline(never)]
fn parse_binary_apply(
    operator: &str,
    operands: &[Node<'_, '_>],
    depth: usize,
) -> Result<Expr, McdxError> {
    if operands.len() != 2 {
        return Err(McdxError::Invalid(format!(
            "binary operator <{operator}> expects 2 operands, got {}",
            operands.len()
        )));
    }
    if operator == "mult" {
        if local_name(operands[0]) == "id" && element_text(operands[0]).trim() == "%" {
            return Ok(Expr::percent(parse_expr(operands[1], depth + 1)?));
        }
        if local_name(operands[1]) == "id" && element_text(operands[1]).trim() == "%" {
            return Ok(Expr::percent(parse_expr(operands[0], depth + 1)?));
        }
    }
    let lhs = parse_expr(operands[0], depth + 1)?;
    let rhs = parse_expr(operands[1], depth + 1)?;
    if operator == "mult"
        && let Some(affine) = affine_quantity_operands(&lhs, &rhs)
    {
        return Ok(affine);
    }
    Ok(match operator {
        "plus" | "minus" | "mult" | "div" | "pow" => Expr::Binary {
            op: match operator {
                "plus" => BinOp::Add,
                "minus" => BinOp::Sub,
                "mult" => BinOp::Mul,
                "div" => BinOp::Div,
                _ => BinOp::Pow,
            },
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        },
        "and" | "or" => Expr::Logical {
            op: if operator == "and" {
                LogicalOp::And
            } else {
                LogicalOp::Or
            },
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        },
        _ => Expr::Compare {
            op: match operator {
                "equal" => CompareOp::Eq,
                "notEqual" => CompareOp::Ne,
                "lessThan" => CompareOp::Lt,
                "lessOrEqual" => CompareOp::Le,
                "greaterThan" => CompareOp::Gt,
                _ => CompareOp::Ge,
            },
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        },
    })
}

#[inline(never)]
fn parse_unary_apply(
    operator: &str,
    operands: &[Node<'_, '_>],
    depth: usize,
) -> Result<Expr, McdxError> {
    if operands.len() != 1 {
        return unary_arity_err(operator, operands.len());
    }
    let argument = parse_expr(operands[0], depth + 1)?;
    wrap_unary_expr(operator, argument)
}

#[inline(never)]
fn unary_arity_err(operator: &str, got: usize) -> Result<Expr, McdxError> {
    Err(McdxError::Invalid(format!(
        "unary operator <{operator}> expects 1 operand, got {got}"
    )))
}

#[inline(never)]
fn wrap_unary_expr(operator: &str, argument: Expr) -> Result<Expr, McdxError> {
    Ok(match operator {
        "neg" => Expr::Neg(Box::new(argument)),
        "not" => Expr::Not(Box::new(argument)),
        "sqrt" => Expr::Call {
            name: "sqrt".to_string(),
            args: vec![argument],
        },
        "absval" => Expr::Call {
            name: "abs".to_string(),
            args: vec![argument],
        },
        "factorial" => Expr::factorial(argument),
        "percent" => Expr::percent(argument),
        "conjugate" => Expr::conjugate(argument),
        "transpose" => Expr::matrix_transpose(argument),
        "determinant" => Expr::determinant(argument),
        "vectorize" => Expr::vectorize(argument),
        "vectorSum" => Expr::vector_sum(argument),
        "degree_op" => Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(argument),
            rhs: Box::new(Expr::Ident("deg".to_string())),
        },
        _ => {
            return Err(McdxError::Unsupported {
                element: operator.into(),
            });
        }
    })
}

/// `<nthRoot/>` takes the degree first (a placeholder for a plain square root)
/// and the radicand second. Like the structured editor, the degree form maps
/// to a fractional power.
#[inline(never)]
fn parse_nth_root_apply(operands: &[Node<'_, '_>], depth: usize) -> Result<Expr, McdxError> {
    let (degree, radicand) = match operands {
        [radicand] => (None, *radicand),
        [degree, radicand] => (
            (local_name(*degree) != "placeholder").then_some(*degree),
            *radicand,
        ),
        _ => {
            return Err(McdxError::Invalid(format!(
                "nthRoot expects 2 operands, got {}",
                operands.len()
            )));
        }
    };
    let radicand = parse_expr(radicand, depth + 1)?;
    let Some(degree) = degree else {
        return Ok(Expr::Call {
            name: "sqrt".to_string(),
            args: vec![radicand],
        });
    };
    Ok(Expr::Binary {
        op: BinOp::Pow,
        lhs: Box::new(radicand),
        rhs: Box::new(Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(parse_expr(degree, depth + 1)?),
        }),
    })
}

#[inline(never)]
fn parse_scale_apply(operands: &[Node<'_, '_>], depth: usize) -> Result<Expr, McdxError> {
    if operands.len() != 2 {
        return Err(McdxError::Invalid(format!(
            "binary operator <scale> expects 2 operands, got {}",
            operands.len()
        )));
    }
    let lhs = if local_name(operands[0]) == "placeholder" {
        None
    } else {
        Some(parse_expr(operands[0], depth + 1)?)
    };
    let rhs = if local_name(operands[1]) == "placeholder" {
        None
    } else {
        Some(parse_expr(operands[1], depth + 1)?)
    };
    match (lhs, rhs) {
        (Some(lhs), Some(rhs)) => {
            Ok(
                affine_quantity_operands(&lhs, &rhs).unwrap_or_else(|| Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                }),
            )
        }
        (Some(value), None) | (None, Some(value)) => Ok(value),
        (None, None) => Err(McdxError::Invalid(
            "scale operator has no operands".to_string(),
        )),
    }
}

#[inline(never)]
fn parse_indexer_apply(operands: &[Node<'_, '_>], depth: usize) -> Result<Expr, McdxError> {
    if operands.len() != 2 {
        return Err(McdxError::Invalid(format!(
            "indexer expects 2 operands, got {}",
            operands.len()
        )));
    }
    let target = parse_expr(operands[0], depth + 1)?;
    let mut indices = Vec::new();
    let index_node = unwrap_apply_index_sequence(operands[1]);
    if local_name(index_node) == "sequence" {
        for item in index_node.children().filter(Node::is_element) {
            indices.push(parse_expr(item, depth + 1)?);
        }
    } else {
        indices.push(parse_expr(index_node, depth + 1)?);
    }
    if indices.is_empty() {
        return Err(McdxError::Invalid(
            "indexer has no index expression".to_string(),
        ));
    }
    Ok(Expr::Index {
        target: Box::new(target),
        indices,
    })
}

#[inline(never)]
fn parse_named_binary_apply(
    operator: &str,
    operands: &[Node<'_, '_>],
    depth: usize,
) -> Result<Expr, McdxError> {
    if operands.len() != 2 {
        return Err(McdxError::Invalid(format!(
            "binary operator <{operator}> expects 2 operands, got {}",
            operands.len()
        )));
    }
    let lhs = parse_expr(operands[0], depth + 1)?;
    let rhs = parse_expr(operands[1], depth + 1)?;
    match operator {
        "matrow" => Ok(Expr::matrix_row(lhs, rhs)),
        "matcol" => Ok(Expr::matrix_column(lhs, rhs)),
        "crossProduct" => Ok(Expr::cross(lhs, rhs)),
        "polar" => Ok(Expr::polar(lhs, rhs)),
        "elementOf" => Ok(Expr::element_of(lhs, rhs)),
        "xor" => Ok(Expr::xor(lhs, rhs)),
        _ => Err(McdxError::Unsupported {
            element: operator.into(),
        }),
    }
}

#[inline(never)]
fn parse_id_apply(
    operator_node: Node<'_, '_>,
    operands: &[Node<'_, '_>],
    depth: usize,
) -> Result<Expr, McdxError> {
    let name = parse_id(operator_node)?;
    if name == "%" && operands.len() == 1 {
        return Ok(Expr::percent(parse_expr(operands[0], depth + 1)?));
    }
    if name == "∈" && operands.len() == 2 {
        let lhs = parse_expr(operands[0], depth + 1)?;
        let rhs = parse_expr(operands[1], depth + 1)?;
        return Ok(Expr::element_of(lhs, rhs));
    }
    let name = normalize_call_name(&name);
    let mut args = Vec::new();
    for operand in operands {
        if local_name(*operand) == "sequence" {
            let mut saw_child = false;
            for child in operand.children().filter(Node::is_element) {
                saw_child = true;
                args.push(parse_expr(child, depth + 1)?);
            }
            if !saw_child {
                return Err(McdxError::Invalid("sequence has no arguments".to_string()));
            }
        } else {
            args.push(parse_expr(*operand, depth + 1)?);
        }
    }
    args.extend(ode_method(operator_node, &name));
    Ok(Expr::Call { name, args })
}

fn unwrap_apply_index_sequence<'a, 'input>(node: Node<'a, 'input>) -> Node<'a, 'input> {
    if local_name(node) == "parens"
        && let Some(inner) = node.children().find(Node::is_element)
        && local_name(inner) == "sequence"
    {
        return inner;
    }
    node
}

fn find_child_local<'a, 'input>(parent: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    parent
        .children()
        .filter(Node::is_element)
        .find(|child| local_name(*child) == name)
}

fn parse_lambda(node: Node<'_, '_>, depth: usize) -> Result<(String, Expr), McdxError> {
    let children = collect_element_children(node);
    if children.len() < 2 {
        return Err(McdxError::Invalid(
            "lambda requires boundVars and a body".to_string(),
        ));
    }
    let bound_vars = children[0];
    if local_name(bound_vars) != "boundVars" {
        return Err(McdxError::Invalid(format!(
            "lambda expects boundVars, found <{}>",
            local_name(bound_vars)
        )));
    }
    let var_node = bound_vars
        .children()
        .find(Node::is_element)
        .ok_or_else(|| McdxError::Invalid("lambda boundVars is empty".to_string()))?;
    let var_node = unwrap_parens(var_node)?;
    let var = match local_name(var_node) {
        "id" => definition_name(&parse_id(var_node)?),
        "placeholder" => PLACEHOLDER_TOKEN.to_string(),
        other => {
            return Err(McdxError::Invalid(format!(
                "lambda bound variable must be an <id>, found <{other}>"
            )));
        }
    };
    let body = parse_expr(children[1], depth + 1)?;
    Ok((var, body))
}

fn parse_bound_wrapper(wrapper: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let inner = wrapper.children().find(Node::is_element).ok_or_else(|| {
        McdxError::Invalid(format!("<{}> has no expression", local_name(wrapper)))
    })?;
    parse_expr(inner, depth + 1)
}

fn parse_derivative_op(
    operator: &str,
    operands: &[Node<'_, '_>],
    depth: usize,
) -> Result<Expr, McdxError> {
    let lambda = operands
        .iter()
        .find(|node| local_name(**node) == "lambda")
        .ok_or_else(|| McdxError::Invalid(format!("{operator} requires a lambda operand")))?;
    let (var, body) = parse_lambda(*lambda, depth)?;
    let mut order = None;
    if let Some(degree) = operands.iter().find(|node| local_name(**node) == "degree")
        && let Some(inner) = degree.children().find(Node::is_element)
        && local_name(inner) != "placeholder"
    {
        order = Some(Box::new(parse_expr(inner, depth + 1)?));
    }
    if operator == "partDerivative" {
        Ok(Expr::PartialDerivative {
            var,
            order,
            body: Box::new(body),
        })
    } else {
        Ok(Expr::Derivative {
            var,
            order,
            body: Box::new(body),
        })
    }
}

fn parse_integral_op(
    marker: Node<'_, '_>,
    operands: &[Node<'_, '_>],
    depth: usize,
) -> Result<Expr, McdxError> {
    let lambda = operands
        .iter()
        .find(|node| local_name(**node) == "lambda")
        .ok_or_else(|| McdxError::Invalid("integral requires a lambda operand".to_string()))?;
    let (var, body) = parse_lambda(*lambda, depth)?;
    let mut lower = operands
        .iter()
        .find(|node| local_name(**node) == "lowerBound")
        .map(|node| parse_bound_wrapper(*node, depth))
        .transpose()?;
    let mut upper = operands
        .iter()
        .find(|node| local_name(**node) == "upperBound")
        .map(|node| parse_bound_wrapper(*node, depth))
        .transpose()?;
    if lower.is_none() || upper.is_none() {
        let extras: Vec<Node<'_, '_>> = operands
            .iter()
            .copied()
            .filter(|node| {
                !matches!(
                    local_name(*node),
                    "lambda" | "lowerBound" | "upperBound" | "algorithm"
                )
            })
            .collect();
        if lower.is_none() && !extras.is_empty() {
            lower = Some(parse_expr(extras[0], depth + 1)?);
        }
        if upper.is_none() && extras.len() > 1 {
            upper = Some(parse_expr(extras[1], depth + 1)?);
        }
    }
    let lower =
        lower.ok_or_else(|| McdxError::Invalid("integral has no lower bound".to_string()))?;
    let upper =
        upper.ok_or_else(|| McdxError::Invalid("integral has no upper bound".to_string()))?;
    let algorithm = parse_integral_algorithm(marker, operands);
    Ok(Expr::Integral {
        var,
        lower: Box::new(lower),
        upper: Box::new(upper),
        body: Box::new(body),
        algorithm,
    })
}

fn parse_integral_algorithm(marker: Node<'_, '_>, operands: &[Node<'_, '_>]) -> IntegralAlgorithm {
    if let Some(algorithm_node) = operands
        .iter()
        .find(|node| local_name(**node) == "algorithm")
    {
        let text = element_text(*algorithm_node).trim().to_string();
        if !text.is_empty() {
            return map_integral_algorithm_token(&text);
        }
    }
    let auto_algorithm = parse_bool_attr(marker, "auto-algorithm").unwrap_or(true);
    if auto_algorithm {
        return IntegralAlgorithm::Auto;
    }
    match attr_local(marker, "algorithm") {
        Some(token) => map_integral_algorithm_token(token),
        None => IntegralAlgorithm::Auto,
    }
}

fn map_integral_algorithm_token(token: &str) -> IntegralAlgorithm {
    let lower = token.trim().to_ascii_lowercase();
    if lower.contains("romberg") {
        IntegralAlgorithm::Romberg
    } else if lower.contains("infinite") {
        IntegralAlgorithm::Infinite
    } else if lower.contains("adaptive")
        || lower.contains("equal-interval")
        || lower.contains("oscillating")
        || lower.contains("limit-end-points")
        || lower.contains("singular")
    {
        IntegralAlgorithm::Adaptive
    } else {
        IntegralAlgorithm::Auto
    }
}

fn parse_iteration_op(
    operator: &str,
    operands: &[Node<'_, '_>],
    depth: usize,
) -> Result<Expr, McdxError> {
    let lambda = operands
        .iter()
        .find(|node| local_name(**node) == "lambda")
        .ok_or_else(|| McdxError::Invalid(format!("{operator} requires a lambda operand")))?;
    let (var, body) = parse_lambda(*lambda, depth)?;
    let lower = operands
        .iter()
        .find(|node| local_name(**node) == "lowerBound")
        .map(|node| parse_bound_wrapper(*node, depth))
        .transpose()?;
    let upper_bound_node = operands
        .iter()
        .find(|node| local_name(**node) == "upperBound")
        .copied();
    let mut upper = upper_bound_node
        .map(|node| parse_bound_wrapper(node, depth))
        .transpose()?;
    let upper_is_placeholder = upper.as_ref().is_some_and(is_placeholder_expr);
    // Mathcad writes `∑_i body` over a range variable `i` with no lower bound
    // and an empty upper-bound placeholder. A summation with neither an index
    // nor bounds is the vector sum `∑v` (`op_sigmasum`/`op_sigmaproduct`).
    if upper_is_placeholder && (lower.is_none() || lower.as_ref().is_some_and(is_placeholder_expr))
    {
        if var == PLACEHOLDER_TOKEN {
            return Ok(if operator == "product" {
                Expr::Call {
                    name: "vector_product".to_string(),
                    args: vec![body],
                }
            } else {
                vector_sum_with_boolean_count(body)
            });
        }
        let bounds = IterationBounds::Range(Box::new(Expr::Ident(var.clone())));
        return Ok(if operator == "product" {
            Expr::Product {
                var,
                bounds,
                body: Box::new(body),
            }
        } else {
            Expr::Summation {
                var,
                bounds,
                body: Box::new(body),
            }
        });
    }
    if upper.is_none() {
        let extras: Vec<Node<'_, '_>> = operands
            .iter()
            .copied()
            .filter(|node| !matches!(local_name(*node), "lambda" | "lowerBound" | "upperBound"))
            .collect();
        if lower.is_none() && extras.len() >= 2 {
            let lower_expr = parse_expr(extras[0], depth + 1)?;
            let upper_expr = parse_expr(extras[1], depth + 1)?;
            return Ok(if operator == "product" {
                Expr::Product {
                    var,
                    bounds: IterationBounds::Bounds {
                        lower: Box::new(lower_expr),
                        upper: Box::new(upper_expr),
                    },
                    body: Box::new(body),
                }
            } else {
                Expr::Summation {
                    var,
                    bounds: IterationBounds::Bounds {
                        lower: Box::new(lower_expr),
                        upper: Box::new(upper_expr),
                    },
                    body: Box::new(body),
                }
            });
        }
        if let Some(extra) = extras.first() {
            upper = Some(parse_expr(*extra, depth + 1)?);
        }
    }
    let upper =
        upper.ok_or_else(|| McdxError::Invalid(format!("{operator} has no upper bound")))?;
    let bounds = match lower {
        Some(lower) => IterationBounds::Bounds {
            lower: Box::new(lower),
            upper: Box::new(upper),
        },
        None => IterationBounds::Range(Box::new(upper)),
    };
    Ok(if operator == "product" {
        Expr::Product {
            var,
            bounds,
            body: Box::new(body),
        }
    } else {
        Expr::Summation {
            var,
            bounds,
            body: Box::new(body),
        }
    })
}

fn is_placeholder_expr(expr: &Expr) -> bool {
    matches!(expr, Expr::Ident(name) if name == PLACEHOLDER_TOKEN)
}

/// Sum a vector while allowing boolean entries to count as 1 and 0.
///
/// Core's numeric `vector_sum` rejects booleans, but Mathcad lets `∑` count a
/// boolean vector such as `f(W)` with `f(x) := x > 0`. The fallback loop only
/// runs when the direct numeric sum reports a type mismatch.
fn vector_sum_with_boolean_count(body: Expr) -> Expr {
    let direct = Expr::vector_sum(body.clone());
    let acc = "__mathcrab_sum_acc";
    let item = "__mathcrab_sum_item";
    let loop_body = vec![
        ProgramStep::LocalAssign {
            target: Expr::Ident(acc.to_string()),
            expr: Expr::Number(0.0),
        },
        ProgramStep::For {
            var: item.to_string(),
            iterable: body,
            body: vec![ProgramStep::If {
                condition: Expr::Ident(item.to_string()),
                then_body: vec![ProgramStep::LocalAssign {
                    target: Expr::Ident(acc.to_string()),
                    expr: Expr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(Expr::Ident(acc.to_string())),
                        rhs: Box::new(Expr::Number(1.0)),
                    },
                }],
                branches: Vec::new(),
                else_body: None,
            }],
        },
        ProgramStep::Return(Expr::Ident(acc.to_string())),
    ];
    Expr::Program(vec![ProgramStep::Try {
        body: vec![ProgramStep::Return(direct)],
        on_error: loop_body,
    }])
}

fn parse_limit_op(
    marker: Node<'_, '_>,
    operands: &[Node<'_, '_>],
    depth: usize,
) -> Result<Expr, McdxError> {
    let lambda = operands
        .iter()
        .find(|node| local_name(**node) == "lambda")
        .ok_or_else(|| McdxError::Invalid("limit requires a lambda operand".to_string()))?;
    let (var, body) = parse_lambda(*lambda, depth)?;
    let target_node = operands
        .iter()
        .find(|node| local_name(**node) != "lambda")
        .ok_or_else(|| McdxError::Invalid("limit has no target expression".to_string()))?;
    let target = parse_expr(*target_node, depth + 1)?;
    let direction = match attr_local(marker, "direction").map(str::trim) {
        Some("left") => LimitDirection::Left,
        Some("right") => LimitDirection::Right,
        None | Some("") => LimitDirection::TwoSided,
        Some(other) => {
            return Err(McdxError::Invalid(format!(
                "unknown limit direction '{other}'"
            )));
        }
    };
    Ok(Expr::Limit {
        var,
        target: Box::new(target),
        direction,
        body: Box::new(body),
    })
}

fn gradient_vars_from_node(node: Node<'_, '_>, depth: usize) -> Result<Vec<String>, McdxError> {
    let node = unwrap_parens(node)?;
    match local_name(node) {
        "id" => Ok(vec![parse_id(node)?]),
        "sequence" => {
            let mut vars = Vec::new();
            for child in node.children().filter(Node::is_element) {
                if local_name(child) == "id" {
                    vars.push(parse_id(child)?);
                } else {
                    vars.extend(gradient_vars_from_node(child, depth + 1)?);
                }
            }
            Ok(vars)
        }
        "matrix" => {
            let mut vars = Vec::new();
            for child in node.children().filter(Node::is_element) {
                if local_name(child) == "display" {
                    continue;
                }
                vars.extend(gradient_vars_from_node(child, depth + 1)?);
            }
            Ok(vars)
        }
        "placeholder" => Ok(Vec::new()),
        _ => {
            let expr = parse_expr(node, depth + 1)?;
            Ok(collect_identifiers_from_expr(&expr))
        }
    }
}

fn collect_identifiers_from_expr(expr: &Expr) -> Vec<String> {
    fn walk(expr: &Expr, out: &mut Vec<String>) {
        match expr {
            Expr::Ident(name) => {
                if !matches!(
                    name.as_str(),
                    "pi" | "π" | "e" | "i" | "j" | "∞" | "infinity"
                ) && !out.iter().any(|existing| existing == name)
                {
                    out.push(name.clone());
                }
            }
            Expr::Number(_) | Expr::Bool(_) | Expr::String(_) | Expr::AffineQuantity { .. } => {}
            Expr::Neg(inner) | Expr::Not(inner) | Expr::Gradient { body: inner, .. } => {
                walk(inner, out)
            }
            Expr::Call { args, .. } => {
                for arg in args {
                    walk(arg, out);
                }
            }
            Expr::Binary { lhs, rhs, .. }
            | Expr::Compare { lhs, rhs, .. }
            | Expr::Logical { lhs, rhs, .. } => {
                walk(lhs, out);
                walk(rhs, out);
            }
            Expr::Vector(items) | Expr::Matrix { data: items, .. } => {
                for item in items {
                    walk(item, out);
                }
            }
            Expr::Range { start, next, end } => {
                walk(start, out);
                if let Some(next) = next {
                    walk(next, out);
                }
                walk(end, out);
            }
            Expr::Index { target, indices } => {
                walk(target, out);
                for index in indices {
                    walk(index, out);
                }
            }
            Expr::Derivative { body, .. }
            | Expr::PartialDerivative { body, .. }
            | Expr::Integral { body, .. }
            | Expr::Summation { body, .. }
            | Expr::Product { body, .. }
            | Expr::Limit { body, .. } => walk(body, out),
            Expr::Program(_) => {}
        }
    }
    let mut out = Vec::new();
    walk(expr, &mut out);
    out
}

fn parse_gradient_op(operands: &[Node<'_, '_>], depth: usize) -> Result<Expr, McdxError> {
    if operands.len() == 2 {
        let body = parse_expr(operands[1], depth + 1)?;
        let mut vars = gradient_vars_from_node(operands[0], depth)?;
        if vars.is_empty() {
            vars = collect_identifiers_from_expr(&body);
        }
        if vars.is_empty() {
            return Err(McdxError::Invalid(
                "gradient requires at least one variable".to_string(),
            ));
        }
        return Ok(Expr::Gradient {
            vars,
            body: Box::new(body),
        });
    }
    if operands.len() == 1 {
        let body = parse_expr(operands[0], depth + 1)?;
        let vars = collect_identifiers_from_expr(&body);
        if vars.is_empty() {
            return Err(McdxError::Invalid(
                "gradient requires at least one variable".to_string(),
            ));
        }
        return Ok(Expr::Gradient {
            vars,
            body: Box::new(body),
        });
    }
    Err(McdxError::Invalid(format!(
        "gradient expects 2 operands, got {}",
        operands.len()
    )))
}

fn parse_parens(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let mut children = node.children().filter(Node::is_element);
    let inner = children
        .next()
        .ok_or_else(|| McdxError::Invalid("parens has no expression".to_string()))?;
    if let Some(extra) = children.next() {
        return Err(McdxError::Invalid(format!(
            "unexpected extra <{}> in parens",
            local_name(extra)
        )));
    }
    parse_expr(inner, depth + 1)
}

fn parse_provenance(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let last = node
        .children()
        .rfind(Node::is_element)
        .ok_or_else(|| McdxError::Invalid("provenance has no expression".to_string()))?;
    parse_expr(last, depth + 1)
}

fn parse_range(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let children: Vec<Node<'_, '_>> = node.children().filter(Node::is_element).collect();
    if children.len() != 2 {
        return Err(McdxError::Invalid(format!(
            "range expects 2 children, got {}",
            children.len()
        )));
    }
    if local_name(children[0]) == "sequence" {
        let seq: Vec<Node<'_, '_>> = children[0].children().filter(Node::is_element).collect();
        if seq.len() != 2 {
            return Err(McdxError::Invalid(format!(
                "stepped range sequence expects 2 expressions, got {}",
                seq.len()
            )));
        }
        let start = parse_expr(seq[0], depth + 1)?;
        let next = parse_expr(seq[1], depth + 1)?;
        let end = parse_expr(children[1], depth + 1)?;
        Ok(Expr::Range {
            start: Box::new(start),
            next: Some(Box::new(next)),
            end: Box::new(end),
        })
    } else {
        let start = parse_expr(children[0], depth + 1)?;
        let end = parse_expr(children[1], depth + 1)?;
        Ok(Expr::Range {
            start: Box::new(start),
            next: None,
            end: Box::new(end),
        })
    }
}

fn parse_united_value(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let children: Vec<Node<'_, '_>> = node.children().filter(Node::is_element).collect();
    if children.len() != 2 {
        return Err(McdxError::Invalid(format!(
            "unitedValue expects a base value and unitMonomial, got {} children",
            children.len()
        )));
    }
    if local_name(children[1]) != "unitMonomial" {
        return Err(McdxError::Invalid(format!(
            "unitedValue expects unitMonomial after base value, found <{}>",
            local_name(children[1])
        )));
    }
    let base = parse_expr(children[0], depth + 1)?;
    let monomial = parse_unit_monomial(children[1])?;
    if let Some(unit) = monomial.single_affine
        && let Some(value) = signed_real_literal(&base)
    {
        return Ok(Expr::AffineQuantity { value, unit });
    }
    Ok(Expr::Binary {
        op: BinOp::Mul,
        lhs: Box::new(base),
        rhs: Box::new(monomial.expr),
    })
}

fn signed_real_literal(expr: &Expr) -> Option<f64> {
    match expr {
        Expr::Number(value) => Some(*value),
        Expr::Neg(inner) => signed_real_literal(inner).map(|value| -value),
        _ => None,
    }
}

/// `20 °C` arrives from Prime as an application of `scale` (or `mult`) to a
/// real literal and an affine unit identifier. Map that directly to an
/// [`Expr::AffineQuantity`] so it keeps the offset conversion to Kelvin.
fn affine_quantity_operands(lhs: &Expr, rhs: &Expr) -> Option<Expr> {
    let (value, unit) = match (lhs, rhs) {
        (value, Expr::Ident(unit)) => (signed_real_literal(value)?, unit),
        (Expr::Ident(unit), value) => (signed_real_literal(value)?, unit),
        _ => return None,
    };
    let unit = NameLabel::base(unit);
    lookup_unit_info(unit)
        .filter(|info| info.scale.is_affine())
        .map(|_| Expr::AffineQuantity {
            value,
            unit: unit.to_string(),
        })
}

struct ParsedUnitMonomial {
    expr: Expr,
    single_affine: Option<String>,
}

fn parse_unit_monomial(node: Node<'_, '_>) -> Result<ParsedUnitMonomial, McdxError> {
    let references: Vec<Node<'_, '_>> = node.children().filter(Node::is_element).collect();
    if references.is_empty() {
        return Err(McdxError::Invalid(
            "unitMonomial has no unitReference".to_string(),
        ));
    }
    let mut numerator: Option<Expr> = None;
    let mut denominator: Option<Expr> = None;
    let mut single_affine = None;
    let single_reference = references.len() == 1;
    for reference in references {
        if local_name(reference) != "unitReference" {
            return Err(McdxError::Invalid(format!(
                "expected <unitReference> inside unitMonomial, found <{}>",
                local_name(reference)
            )));
        }
        let canonical = attr_local(reference, "unit")
            .ok_or_else(|| McdxError::Invalid("unitReference has no unit attribute".to_string()))?;
        let symbol = canonical_unit_symbol(canonical).ok_or_else(|| {
            McdxError::Invalid(format!("unknown Mathcad unit reference '{canonical}'"))
        })?;
        let mut numerator_power = parse_power_attribute(reference, "power-numerator")?;
        let mut denominator_power = parse_power_attribute(reference, "power-denominator")?;
        if denominator_power == 0 {
            return Err(McdxError::Invalid(
                "unitReference power-denominator must be non-zero".to_string(),
            ));
        }
        if denominator_power < 0 {
            numerator_power = numerator_power.checked_neg().ok_or_else(|| {
                McdxError::Invalid("unitReference power-numerator overflows".to_string())
            })?;
            denominator_power = denominator_power.checked_neg().ok_or_else(|| {
                McdxError::Invalid("unitReference power-denominator overflows".to_string())
            })?;
        }
        if single_reference
            && numerator_power == 1
            && denominator_power == 1
            && lookup_unit_info(&symbol).is_some_and(|info| info.scale.is_affine())
        {
            single_affine = Some(symbol.clone());
        }
        let numerator_magnitude = numerator_power.checked_abs().ok_or_else(|| {
            McdxError::Invalid("unitReference power-numerator overflows".to_string())
        })?;
        let power = unit_power_expr(&symbol, numerator_magnitude, denominator_power)?;
        if numerator_power < 0 {
            denominator = Some(match denominator {
                Some(existing) => multiply_expr(existing, power),
                None => power,
            });
        } else {
            numerator = Some(match numerator {
                Some(existing) => multiply_expr(existing, power),
                None => power,
            });
        }
    }
    let numerator = numerator.unwrap_or(Expr::Number(1.0));
    let expr = match denominator {
        Some(denominator) => Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(numerator),
            rhs: Box::new(denominator),
        },
        None => numerator,
    };
    Ok(ParsedUnitMonomial {
        expr,
        single_affine,
    })
}

fn parse_power_attribute(node: Node<'_, '_>, name: &str) -> Result<i64, McdxError> {
    let Some(raw) = attr_local(node, name) else {
        return Ok(1);
    };
    raw.trim()
        .parse::<i64>()
        .map_err(|_| McdxError::Invalid(format!("invalid {name} value '{raw}' on unitReference")))
}

fn multiply_expr(lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op: BinOp::Mul,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn unit_power_expr(symbol: &str, numerator: i64, denominator: i64) -> Result<Expr, McdxError> {
    let base = Expr::Ident(symbol.to_string());
    if numerator == 1 && denominator == 1 {
        return Ok(base);
    }
    let exponent = if denominator == 1 {
        Expr::Number(numerator as f64)
    } else {
        Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(Expr::Number(numerator as f64)),
            rhs: Box::new(Expr::Number(denominator as f64)),
        }
    };
    Ok(Expr::Binary {
        op: BinOp::Pow,
        lhs: Box::new(base),
        rhs: Box::new(exponent),
    })
}

/// Symbol of a unit written out as a lowercase word (`newton`, `poise`).
fn spelled_out_unit_symbol(lower: &str) -> Option<&'static str> {
    match lower {
        "meter" | "metre" => Some("m"),
        "kilogram" => Some("kg"),
        "gram" => Some("gm"),
        "second" | "sec" => Some("s"),
        "ampere" | "amp" => Some("A"),
        "kelvin" => Some("K"),
        "mole" | "mol" => Some("mol"),
        "candela" => Some("cd"),
        "hertz" => Some("Hz"),
        "newton" => Some("N"),
        "pascal" => Some("Pa"),
        "joule" => Some("J"),
        "watt" => Some("W"),
        "coulomb" => Some("C"),
        "volt" => Some("V"),
        "farad" => Some("F"),
        "ohm" => Some("Ω"),
        "siemens" => Some("S"),
        "weber" => Some("Wb"),
        "tesla" => Some("T"),
        "henry" => Some("H"),
        "lumen" => Some("lm"),
        "lux" => Some("lx"),
        "becquerel" => Some("Bq"),
        "gray" => Some("Gy"),
        "sievert" => Some("Sv"),
        "angstrom" => Some("Angstrom"),
        "gauss" => Some("G"),
        "oersted" => Some("Oe"),
        "smoot" => Some("Smoot"),
        "kilogram_force" => Some("kgf"),
        "ounce_force" => Some("ozf"),
        "tonne_force" => Some("tonnef"),
        "inches_mercury" => Some("in_Hg"),
        "katal" => Some("kat"),
        "liter" | "litre" => Some("L"),
        "bar" => Some("bar"),
        "minute" => Some("min"),
        "hour" => Some("hr"),
        "radian" => Some("rad"),
        "steradian" => Some("sr"),
        "degree" => Some("deg"),
        "gradian" | "grad" => Some("grad"),
        "revolution" => Some("rev"),
        "inch" => Some("in"),
        "foot" | "feet" => Some("ft"),
        "yard" => Some("yd"),
        "mile" => Some("mi"),
        "nautical_mile" | "nauticalmile" => Some("nmi"),
        "pound" | "pound_mass" | "poundmass" => Some("lb"),
        "ounce" => Some("oz"),
        "slug" => Some("slug"),
        "ton" | "short_ton" => Some("ton"),
        "tonne" | "metric_ton" => Some("tonne"),
        "pound_force" | "poundforce" => Some("lbf"),
        "psi" => Some("psi"),
        "psf" => Some("psf"),
        "btu" => Some("BTU"),
        "horsepower" => Some("hp"),
        "gallon" => Some("gal"),
        "fluid_ounce" | "fluidounce" => Some("fl_oz"),
        "dyne" => Some("dyn"),
        "erg" => Some("erg"),
        "galileo" => Some("Gal"),
        "barye" => Some("Ba"),
        "poise" => Some("P"),
        "stokes" => Some("St"),
        "celsius" | "degree_celsius" | "degreecelsius" => Some("°C"),
        "fahrenheit" | "degree_fahrenheit" | "degreefahrenheit" => Some("°F"),
        "rankine" | "degree_rankine" | "degreerankine" => Some("°R"),
        "delta_celsius" | "deltacelsius" | "celsius_delta" => Some("Δ°C"),
        "delta_fahrenheit" | "deltafahrenheit" | "fahrenheit_delta" => Some("Δ°F"),
        _ => None,
    }
}

/// Resolve Mathcad's unit canonical names to Mathcrab unit symbols.
fn canonical_unit_symbol(canonical: &str) -> Option<String> {
    let name = canonical.trim();
    if name.is_empty() {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    let spelled = spelled_out_unit_symbol(&lower);
    // Written-out names (`gauss`) become the usual symbol. Poise keeps its word,
    // because `P` is easily read as a variable.
    if (spelled.is_none() || name == "poise") && lookup_unit_info(name).is_some() {
        return Some(name.to_string());
    }
    if let Some(symbol) = spelled {
        return Some(symbol.to_string());
    }
    const PREFIX_NAMES: &[(&str, &str)] = &[
        ("yotta", "Y"),
        ("zetta", "Z"),
        ("exa", "E"),
        ("peta", "P"),
        ("tera", "T"),
        ("giga", "G"),
        ("mega", "M"),
        ("kilo", "k"),
        ("hecto", "h"),
        ("deka", "da"),
        ("deca", "da"),
        ("deci", "d"),
        ("centi", "c"),
        ("milli", "m"),
        ("micro", "µ"),
        ("nano", "n"),
        ("pico", "p"),
        ("femto", "f"),
        ("atto", "a"),
        ("zepto", "z"),
        ("yocto", "y"),
    ];
    for (prefix_name, prefix_symbol) in PREFIX_NAMES {
        let Some(rest) = lower.strip_prefix(prefix_name) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        if rest == "gram" {
            return Some(format!("{prefix_symbol}g"));
        }
        // Prefer the prefixable symbol: `centipoise` is `cP`, not `cpoise`.
        let base_symbol = spelled_out_unit_symbol(rest).map(str::to_string);
        let Some(base_symbol) = base_symbol.or_else(|| canonical_unit_symbol(rest)) else {
            continue;
        };
        let Some(base_info) = lookup_unit_info(&base_symbol) else {
            continue;
        };
        if !base_info.prefixable || base_info.scale.is_affine() {
            continue;
        }
        let candidate = format!("{prefix_symbol}{base_symbol}");
        if lookup_unit_info(&candidate).is_some() {
            return Some(candidate);
        }
    }
    None
}

fn parse_complex(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let children: Vec<Node<'_, '_>> = node.children().filter(Node::is_element).collect();
    match children.len() {
        0 => Err(McdxError::Invalid("complex has no components".to_string())),
        1 => parse_expr(children[0], depth + 1),
        _ => {
            if children.len() != 2 {
                return Err(McdxError::Invalid(format!(
                    "complex expects at most 2 components, got {}",
                    children.len()
                )));
            }
            let real_part = parse_expr(children[0], depth + 1)?;
            if local_name(children[1]) == "imag" {
                let (negative, magnitude, symbol) = parse_imag_parts(children[1])?;
                let imag = imag_literal(magnitude, &symbol);
                if negative {
                    Ok(Expr::Binary {
                        op: BinOp::Sub,
                        lhs: Box::new(real_part),
                        rhs: Box::new(imag),
                    })
                } else {
                    Ok(Expr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(real_part),
                        rhs: Box::new(imag),
                    })
                }
            } else {
                let second = parse_expr(children[1], depth + 1)?;
                Ok(Expr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(real_part),
                    rhs: Box::new(second),
                })
            }
        }
    }
}

fn parse_imag(node: Node<'_, '_>) -> Result<Expr, McdxError> {
    let (negative, magnitude, symbol) = parse_imag_parts(node)?;
    let literal = imag_literal(magnitude, &symbol);
    if negative {
        Ok(Expr::Neg(Box::new(literal)))
    } else {
        Ok(literal)
    }
}

fn parse_imag_parts(node: Node<'_, '_>) -> Result<(bool, f64, String), McdxError> {
    let (value, raw_negative) = parse_numeric_node(node, "imag")?;
    let symbol = attr_local(node, "symbol").unwrap_or("i");
    if symbol != "i" && symbol != "j" {
        return Err(McdxError::Invalid(format!(
            "unsupported imaginary symbol '{symbol}'"
        )));
    }
    let negative = raw_negative || value < 0.0;
    Ok((negative, value.abs(), symbol.to_string()))
}

fn imag_literal(magnitude: f64, symbol: &str) -> Expr {
    // `<ml:imag>` is an imaginary literal even if the worksheet defines a
    // variable with the same spelling, so mark its constant label.
    let imaginary = Expr::Ident(NameLabel::Constant.apply(symbol));
    Expr::Binary {
        op: BinOp::Mul,
        lhs: Box::new(Expr::Number(magnitude)),
        rhs: Box::new(imaginary),
    }
}

fn parse_real(node: Node<'_, '_>) -> Result<Expr, McdxError> {
    parse_numeric_node(node, "real").map(|(value, _)| Expr::Number(value))
}

fn parse_numeric_node(node: Node<'_, '_>, kind: &str) -> Result<(f64, bool), McdxError> {
    let text = element_text(node);
    let text = text.trim();
    if text.is_empty() {
        return Err(McdxError::Invalid(format!("empty <{kind}> value")));
    }

    let base = attr_local(node, "base").unwrap_or("10").trim();
    let value = match base {
        "" | "10" => text
            .parse::<f64>()
            .map_err(|_| McdxError::Invalid(format!("invalid <{kind}> value '{text}'")))?,
        "2" | "8" | "16" => parse_radix_real(text, base, kind)?,
        other => {
            return Err(McdxError::Invalid(format!(
                "unsupported <{kind}> base '{other}'"
            )));
        }
    };
    if !value.is_finite() {
        return Err(McdxError::Invalid(format!(
            "non-finite <{kind}> value '{text}'"
        )));
    }
    Ok((value, text.starts_with('-')))
}

fn parse_radix_real(text: &str, base: &str, kind: &str) -> Result<f64, McdxError> {
    let radix: u32 = base
        .parse()
        .map_err(|_| McdxError::Invalid(format!("invalid <{kind}> base '{base}'")))?;
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let magnitude = u128::from_str_radix(digits, radix).map_err(|_| {
        McdxError::Invalid(format!("invalid <{kind}> value '{text}' for base {base}"))
    })?;
    let value = magnitude as f64;
    Ok(if negative { -value } else { value })
}

fn parse_id(node: Node<'_, '_>) -> Result<String, McdxError> {
    let text = identifier_text(node);
    let name = text.trim();
    if name.is_empty() {
        return Err(McdxError::Invalid("empty <id>".to_string()));
    }
    let name = encode_literal_underscores(node, name);
    Ok(with_literal_subscript(&name))
}

/// Prime 12 wraps formatted identifiers in `xml:space="preserve"`. Plain
/// underscores in those identifiers (for example `trace_thickness`) are
/// literal characters, not `<pw:Subscript>` subscripts. Escape those that the
/// renderer would otherwise read as a subscript; an underscore before an
/// uppercase letter is already kept literal by
/// [`mathcrab_core::literal_subscript`], preserving the AST spelling of names
/// such as `Experimental_Data`.
fn encode_literal_underscores(node: Node<'_, '_>, name: &str) -> String {
    if !name.contains('_') {
        return name.to_string();
    }
    let preserved = node.ancestors().any(|ancestor| {
        ancestor.attributes().any(|attribute| {
            attribute.name() == "space"
                && attribute.namespace() == Some("http://www.w3.org/XML/1998/namespace")
                && attribute.value().trim().eq_ignore_ascii_case("preserve")
        })
    });
    if !preserved {
        return name.to_string();
    }
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '_' && !chars.peek().copied().is_some_and(char::is_uppercase) {
            out.push_str("__");
        } else {
            out.push(ch);
        }
    }
    out
}

/// Text of an `<ml:id>` with XAML subscript runs marked between `₊`.
///
/// Prime 12 stores a formatted identifier such as `I_f` as a XAML `Span`
/// containing a `pw:Subscript` child; older writers store the same subscript
/// as literal `₊...₊` markers in the text itself.
fn identifier_text(node: Node<'_, '_>) -> String {
    fn collect_subscript(node: Node<'_, '_>, out: &mut String) {
        for child in node.children() {
            if child.is_text() {
                if let Some(text) = child.text() {
                    out.push_str(text);
                }
            } else if child.is_element() {
                collect_subscript(child, out);
            }
        }
    }
    fn collect(node: Node<'_, '_>, out: &mut String) {
        for child in node.children() {
            if child.is_text() {
                if let Some(text) = child.text() {
                    out.push_str(text);
                }
            } else if child.is_element() {
                if local_name(child) == "Subscript" {
                    out.push('₊');
                    collect_subscript(child, out);
                    out.push('₊');
                } else {
                    collect(child, out);
                }
            }
        }
    }
    let mut out = String::new();
    collect(node, &mut out);
    out
}

/// Prime writes a literal subscript between two `₊`: `F₊max₊`.
fn with_literal_subscript(name: &str) -> String {
    if !name.contains('₊') {
        return name.to_string();
    }
    let parts: Vec<&str> = name.split('₊').collect();
    if let [base, subscript, ""] = parts[..] {
        let dotted = format!("{base}.{subscript}");
        if mathcrab_core::function_doc(&dotted).is_some_and(|doc| doc.name == dotted) {
            return dotted;
        }
        return format!("{base}_{subscript}");
    }
    let mut result = String::with_capacity(name.len());
    let mut in_subscript = false;
    for ch in name.chars() {
        if ch == '₊' {
            if in_subscript {
                in_subscript = false;
            } else {
                result.push('_');
                in_subscript = true;
            }
        } else {
            result.push(ch);
        }
    }
    result
}

/// Characters Prime accepts inside a compound unit name such as `km/h`.
const UNIT_PRODUCT_CHARS: [char; 4] = ['·', '⋅', '*', '×'];

/// Map a Prime identifier to a valid Mathcrab name.
///
/// Prime names may contain characters Mathcrab reserves for operators, e.g.
/// the unit definitions `km/h` and `ft·lbf`.
fn definition_name(raw: &str) -> String {
    if mathcrab_core::is_valid_identifier(raw) {
        return raw.to_string();
    }
    if let Some(name) = mathcrab_core::dotted_constant_name(raw) {
        return name.to_string();
    }
    let mut name = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '/' => name.push_str("_per_"),
            _ if ch.is_alphanumeric() || matches!(ch, '_' | '°' | '℃' | '℉' | '\'' | '′') => {
                name.push(ch);
            }
            _ => name.push('_'),
        }
    }
    if !mathcrab_core::is_valid_identifier(&name) {
        name.insert(0, '_');
    }
    name
}

/// Expression for an identifier reference.
///
/// Compound unit names expand to their product/quotient (`km/h` → `km / h`);
/// other names outside Mathcrab's identifier set are renamed consistently with
/// [`definition_name`].
fn ident_expr(raw: &str) -> Expr {
    if mathcrab_core::is_valid_identifier(raw) || !raw.chars().any(char::is_alphabetic) {
        return Expr::Ident(raw.to_string());
    }
    let is_factor = |factor: &str| {
        mathcrab_core::is_valid_identifier(factor) && lookup_unit_info(factor).is_some()
    };
    let is_compound = raw.contains('/') || raw.contains(UNIT_PRODUCT_CHARS);
    if is_compound
        && raw
            .split('/')
            .flat_map(|part| part.split(UNIT_PRODUCT_CHARS))
            .all(is_factor)
    {
        let product = |part: &str| {
            part.split(UNIT_PRODUCT_CHARS)
                .map(|factor| Expr::Ident(factor.to_string()))
                .reduce(|lhs, rhs| Expr::Binary {
                    op: BinOp::Mul,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                })
        };
        if let Some(expr) = raw
            .split('/')
            .filter_map(product)
            .reduce(|lhs, rhs| Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            })
        {
            return expr;
        }
    }
    Expr::Ident(definition_name(raw))
}

/// Original definition target name when [`definition_name`] had to change it.
fn renamed_definition(math: Node<'_, '_>) -> Option<(String, String)> {
    let define = math.children().find(|child| {
        matches!(
            local_name(*child),
            "define" | "globalDefine" | "localDefine"
        )
    })?;
    let mut target = define.children().find(Node::is_element)?;
    while matches!(local_name(target), "function" | "apply") {
        target = target.children().find(Node::is_element)?;
    }
    if local_name(target) != "id" {
        return None;
    }
    let raw = parse_id(target).ok()?;
    let name = definition_name(&raw);
    (raw != name).then_some((raw, name))
}

fn element_text(node: Node<'_, '_>) -> String {
    let mut text = String::new();
    for descendant in node.descendants() {
        if descendant.is_text()
            && let Some(chunk) = descendant.text()
        {
            text.push_str(chunk);
        }
    }
    text
}

// ---------------------------------------------------------------------------
// Settings parts: calculation.xml / presentation.xml
// ---------------------------------------------------------------------------

fn parse_i32_attr(node: Node<'_, '_>, name: &str) -> Option<i32> {
    attr_local(node, name)?.trim().parse::<i32>().ok()
}

fn parse_u64_attr(node: Node<'_, '_>, name: &str) -> Option<u64> {
    attr_local(node, name)?.trim().parse::<u64>().ok()
}

fn parse_f64_attr(node: Node<'_, '_>, name: &str) -> Option<f64> {
    let value = attr_local(node, name)?.trim().parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

fn import_calculation_settings<R: Read + Seek>(
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
) -> Result<(), McdxError> {
    let Some(xml) = parts.read_text_part(CALCULATION_PART, MAX_SETTINGS_XML_BYTES)? else {
        return Ok(());
    };
    let document = match Document::parse(&xml) {
        Ok(document) => document,
        Err(error) => {
            push_warning(
                warnings,
                None,
                McdxWarningKind::UnsupportedSetting,
                "calculation",
                format!("calculation.xml is not well-formed XML: {error}"),
            );
            return Ok(());
        }
    };
    let root = document.root_element();
    if local_name(root) != "calculation" {
        push_warning(
            warnings,
            None,
            McdxWarningKind::UnsupportedSetting,
            local_name(root),
            "unexpected root element in calculation.xml; settings were skipped",
        );
        return Ok(());
    }
    if let Some(cache_worksheet) = parse_bool_attr(root, "cache-worksheet") {
        record_source_metadata(
            worksheet,
            "cache_worksheet",
            JsonValue::Bool(cache_worksheet),
        );
    }

    for child in root.children().filter(Node::is_element) {
        match local_name(child) {
            "builtInVariables" => {
                let mut calc = worksheet.calculation;
                if let Some(origin) = parse_i32_attr(child, "array-origin") {
                    calc.origin = origin;
                }
                if let Some(tol) = parse_f64_attr(child, "convergence-tolerance") {
                    calc.tol = tol.clamp(0.0, 1.0);
                }
                if let Some(ctol) = parse_f64_attr(child, "constraint-tolerance") {
                    calc.ctol = ctol.clamp(0.0, 1.0);
                }
                if let Some(seed) = parse_u64_attr(child, "random-seed") {
                    calc.random_seed = seed;
                }
                worksheet.calculation = calc;
                if let Some(value) = attr_local(child, "prn-precision")
                    && let Ok(parsed) = value.trim().parse::<i64>()
                {
                    record_source_metadata(worksheet, "prn_precision", JsonValue::from(parsed));
                }
                if let Some(value) = attr_local(child, "prn-col-width")
                    && let Ok(parsed) = value.trim().parse::<i64>()
                {
                    record_source_metadata(worksheet, "prn_col_width", JsonValue::from(parsed));
                }
            }
            "calculationBehavior" => {
                let mut calc = worksheet.calculation;
                if let Some(value) = parse_bool_attr(child, "automatic-recalculation") {
                    calc.auto_recalculate = value;
                }
                if let Some(value) = parse_bool_attr(child, "matrix-strict-singularity-check") {
                    calc.strict_singularity_check = value;
                }
                // Without the attribute Mathcad compares with a tolerance, unlike
                // in a new worksheet, which has it set.
                calc.exact_boolean = parse_bool_attr(child, "exact-boolean").unwrap_or(false);
                if let Some(value) = parse_bool_attr(child, "strings-use-origin") {
                    calc.strings_use_origin = value;
                }
                if let Some(value) = parse_bool_attr(child, "units-in-symbolics") {
                    calc.units_in_symbolics = value;
                }
                if let Some(value) = parse_bool_attr(child, "constants-in-symbolics") {
                    calc.constants_in_symbolics = value;
                }
                if let Some(value) = attr_local(child, "zero-over-zero") {
                    calc.zero_over_zero = match value.trim() {
                        "0" | "zero" => ZeroOverZeroPolicy::Zero,
                        _ => ZeroOverZeroPolicy::Error,
                    };
                }
                worksheet.calculation = calc;
                for (attr, key) in [
                    ("bin-oct-hex-mode", "bin_oct_hex_mode"),
                    ("optimize-expressions", "optimize_expressions"),
                ] {
                    if let Some(value) = parse_bool_attr(child, attr) {
                        record_source_metadata(worksheet, key, JsonValue::Bool(value));
                    }
                }
                if let Some(engine) = attr_local(child, "symbolic-engine") {
                    record_source_metadata(
                        worksheet,
                        "symbolic_engine",
                        JsonValue::String(engine.to_string()),
                    );
                }
            }
            "units" => {
                let mut raw_name = None;
                if let Some(current) = find_child_local(child, "currentUnitSystem")
                    && let Some(name) = attr_local(current, "name")
                {
                    raw_name = Some(name.trim().to_ascii_lowercase());
                }
                if let Some(custom) = find_child_local(child, "customUnitSystem") {
                    if raw_name.is_none()
                        && let Some(base) = attr_local(custom, "base-unit-system")
                    {
                        raw_name = Some(base.trim().to_ascii_lowercase());
                    }
                    if let Some(base) = attr_local(custom, "base-unit-system") {
                        record_source_metadata(
                            worksheet,
                            "custom_unit_base_system",
                            JsonValue::String(base.to_string()),
                        );
                    }
                    let mut base_units = Vec::new();
                    let mut derived_units = Vec::new();
                    for list in custom.children().filter(Node::is_element) {
                        let target = match local_name(list) {
                            "baseUnits" => &mut base_units,
                            "derivedUnits" => &mut derived_units,
                            _ => continue,
                        };
                        for unit in list.children().filter(Node::is_element) {
                            if local_name(unit) != "unit" {
                                continue;
                            }
                            let unit_name = attr_local(unit, "unit-name").unwrap_or("");
                            let quantity = attr_local(unit, "quantity-name").unwrap_or("");
                            if !unit_name.is_empty() || !quantity.is_empty() {
                                target.push(JsonValue::String(format!("{quantity}:{unit_name}")));
                            }
                        }
                    }
                    if !base_units.is_empty() {
                        record_source_metadata(
                            worksheet,
                            "custom_base_units",
                            JsonValue::Array(base_units),
                        );
                    }
                    if !derived_units.is_empty() {
                        record_source_metadata(
                            worksheet,
                            "custom_derived_units",
                            JsonValue::Array(derived_units),
                        );
                    }
                }
                if let Some(name) = raw_name {
                    match name.as_str() {
                        "si" | "mks" => worksheet.settings.unit_system = UnitSystem::Si,
                        "us" => worksheet.settings.unit_system = UnitSystem::Us,
                        "cgs" => worksheet.settings.unit_system = UnitSystem::Cgs,
                        "none" => {
                            worksheet.settings.unit_system = UnitSystem::Si;
                            push_warning(
                                warnings,
                                None,
                                McdxWarningKind::UnsupportedSetting,
                                "currentUnitSystem",
                                "unit system 'none' has no direct worksheet equivalent; using SI display units",
                            );
                        }
                        "custom" => {
                            push_warning(
                                warnings,
                                None,
                                McdxWarningKind::UnsupportedSetting,
                                "currentUnitSystem",
                                "custom unit system mapped to its base system (custom simplifications stored in metadata)",
                            );
                        }
                        _ => {}
                    }
                    record_source_metadata(worksheet, "unit_system", JsonValue::String(name));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Name of the style Prime keeps the look of new text blocks in.
const CONTENT_TEXT_STYLE: &str = "areaLayoutStyle";

/// Math font Prime ships and uses unless another one is chosen.
const PRIME_MATH_FAMILY: &str = "Mathcad UniMath Prime";

/// Family name without the path Prime puts before the fonts it ships.
fn font_family_name(raw: &str) -> Option<String> {
    let family = raw.rsplit('#').next().unwrap_or(raw).trim();
    (!family.is_empty()
        && !family.eq_ignore_ascii_case("inherit")
        && family.len() <= MAX_FONT_FAMILY_BYTES_CAP
        && !family.chars().any(char::is_control))
    .then(|| family.to_string())
}

fn font_size_in_points(raw: &str) -> Option<f32> {
    let size = raw.trim().parse::<f32>().ok()?;
    (size.is_finite() && size > 0.0 && size <= MAX_FONT_SIZE_PT).then_some(size)
}

/// Prime stores its automatic color as opaque black.
fn chosen_ink(raw: &str) -> Option<String> {
    normalize_color(raw)
        .filter(|color| !matches!(color.to_ascii_lowercase().as_str(), "#ff000000" | "#000000"))
}

/// Read the attributes of a `formatting` or `formattingOverride` element.
fn parse_math_format(node: Node<'_, '_>) -> MathFormat {
    MathFormat {
        font_family: attr_local(node, "FontFamily").and_then(font_family_name),
        font_size: attr_local(node, "FontSize").and_then(font_size_in_points),
        bold: parse_bool_attr(node, "Bold"),
        italic: parse_bool_attr(node, "Italic"),
        underline: parse_bool_attr(node, "Underline"),
        color: attr_local(node, "ForegroundColor").and_then(normalize_color),
        highlight: attr_local(node, "BackgroundColor").and_then(normalize_color),
    }
}

/// The worksheet's format without what Prime writes for its own defaults.
fn worksheet_math_format(mut format: MathFormat) -> MathFormat {
    format.font_family = format
        .font_family
        .filter(|family| family != PRIME_MATH_FAMILY);
    for flag in [&mut format.bold, &mut format.italic, &mut format.underline] {
        *flag = flag.filter(|on| *on);
    }
    format.color = format.color.as_deref().and_then(chosen_ink);
    format
}

/// Read the look of new text blocks from its `textStyle` element, whose font
/// size is in points.
fn parse_text_defaults(node: Node<'_, '_>) -> TextDefaults {
    let is = |name: &str, value: &str| {
        attr_local(node, name).is_some_and(|raw| raw.trim().eq_ignore_ascii_case(value))
    };
    let decorated = |name: &str| {
        node.descendants()
            .any(|part| parse_bool_attr(part, name) == Some(true))
    };
    let color = attr_local(node, "foreground").and_then(chosen_ink);
    let font_family = attr_local(node, "font-family").and_then(font_family_name);
    let weight = attr_local(node, "font-weight")
        .unwrap_or_default()
        .to_ascii_lowercase();
    TextDefaults {
        style: TextRunStyle {
            font_family,
            font_size: attr_local(node, "font-size").and_then(font_size_in_points),
            bold: ["bold", "heavy", "black"]
                .iter()
                .any(|name| weight.contains(name)),
            italic: is("font-style", "Italic") || is("font-style", "Oblique"),
            underline: decorated("underline"),
            strikethrough: decorated("strikethrough"),
            script: TextScript::Normal,
            color,
            highlight: None,
        },
        background: attr_local(node, "background").and_then(normalize_color),
    }
}

/// Text styles that only describe how blocks without a style look.
const LAYOUT_TEXT_STYLES: [&str; 3] =
    [CONTENT_TEXT_STYLE, "headerLayoutStyle", "footerLayoutStyle"];

fn text_style_key<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    attr_local(node, "style-key").or_else(|| attr_local(node, "name"))
}

/// Read the named styles below the `textRendering` element.
fn import_text_styles(worksheet: &mut Worksheet, rendering: Node<'_, '_>) {
    let nodes: Vec<Node<'_, '_>> = rendering
        .descendants()
        .filter(|node| local_name(*node) == "textStyle")
        .filter(|node| text_style_key(*node).is_some_and(|key| !LAYOUT_TEXT_STYLES.contains(&key)))
        .take(MAX_TEXT_STYLES)
        .collect();
    for node in &nodes {
        let Some(id) = text_style_key(*node).and_then(parse_named_text_style) else {
            continue;
        };
        let mut style = TextStyle::built_in(NamedTextStyle::Normal);
        style.id = id;
        // The styles this one is based on, starting with the most general.
        let mut chain = vec![*node];
        while let Some(base) = attr_local(chain[chain.len() - 1], "based-on-key")
            .and_then(|key| {
                nodes
                    .iter()
                    .find(|node| text_style_key(**node) == Some(key))
            })
            .filter(|base| !chain.contains(base))
        {
            chain.push(*base);
        }
        for node in chain.into_iter().rev() {
            apply_text_style_attrs(node, &mut style);
        }
        style.format.font_size.get_or_insert(PRIME_TEXT_SIZE);
        style.name = match id.custom_id() {
            Some(_) => attr_local(*node, "name")
                .unwrap_or_default()
                .trim()
                .to_owned(),
            None => TextStyle::built_in(id).name,
        };
        if style.name.is_empty()
            || style.name.len() > MAX_TEXT_STYLE_NAME_BYTES
            || worksheet.text_styles.is_name_taken(&style.name, Some(id))
        {
            style.name = worksheet.text_styles.free_name("Style");
        }
        worksheet.text_styles.insert(style);
    }
}

/// Take over what a `textStyle` element says about a style.
fn apply_text_style_attrs(node: Node<'_, '_>, style: &mut TextStyle) {
    let look = parse_text_defaults(node);
    let has = |name: &str| attr_local(node, name).is_some();
    let format = &mut style.format;
    if look.style.font_family.is_some() {
        format.font_family = look.style.font_family;
    }
    if look.style.font_size.is_some() {
        format.font_size = look.style.font_size;
    }
    if has("font-weight") {
        format.bold = look.style.bold;
    }
    if has("font-style") {
        format.italic = look.style.italic;
    }
    if (node.descendants()).any(|part| local_name(part).eq_ignore_ascii_case("textDecorations")) {
        format.underline = look.style.underline;
        format.strikethrough = look.style.strikethrough;
    }
    if has("foreground") {
        format.color = look.style.color;
    }
    if has("background") {
        format.highlight = look.background;
    }
    if let Some(alignment) = attr_local(node, "text-align").and_then(parse_text_alignment) {
        style.alignment = alignment;
    }
    if let Some(marker) = attr_local(node, "marker-style") {
        style.list_kind = match marker.trim().to_ascii_lowercase().as_str() {
            "none" | "" => ListKind::None,
            "decimal" | "lowerlatin" | "upperlatin" | "lowerroman" | "upperroman" => {
                ListKind::Numbered
            }
            _ => ListKind::Bullet,
        };
    }
}

fn import_presentation_settings<R: Read + Seek>(
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
) -> Result<(), McdxError> {
    let Some(xml) = parts.read_text_part(PRESENTATION_PART, MAX_SETTINGS_XML_BYTES)? else {
        return Ok(());
    };
    let document = match Document::parse(&xml) {
        Ok(document) => document,
        Err(error) => {
            push_warning(
                warnings,
                None,
                McdxWarningKind::UnsupportedSetting,
                "presentation",
                format!("presentation.xml is not well-formed XML: {error}"),
            );
            return Ok(());
        }
    };
    let root = document.root_element();
    if local_name(root) != "presentation" {
        push_warning(
            warnings,
            None,
            McdxWarningKind::UnsupportedSetting,
            local_name(root),
            "unexpected root element in presentation.xml; settings were skipped",
        );
        return Ok(());
    }

    for child in root.children().filter(Node::is_element) {
        match local_name(child) {
            "pageModel" => {
                if let Some(enabled) = parse_bool_attr(child, "spell-check-enabled") {
                    worksheet.spelling.enabled = enabled;
                }
                let paper = attr_local(child, "paper-code").unwrap_or("Letter");
                let orientation = attr_local(child, "orientation").unwrap_or("Portrait");
                let width_attr = parse_f64_attr(child, "page-width").filter(|value| *value > 0.0);
                let height_attr = parse_f64_attr(child, "page-height").filter(|value| *value > 0.0);
                let (mut width, mut height) = match (width_attr, height_attr) {
                    (Some(width), Some(height)) => (width, height),
                    _ => paper_dimensions(paper),
                };
                if orientation.eq_ignore_ascii_case("Landscape") && width < height {
                    std::mem::swap(&mut width, &mut height);
                }
                if width.is_finite()
                    && height.is_finite()
                    && width > 0.0
                    && height > 0.0
                    && width <= f64::from(crate::MAX_PAGE_DIMENSION_PT)
                    && height <= f64::from(crate::MAX_PAGE_DIMENSION_PT)
                {
                    worksheet.pages = vec![Page {
                        width: width as f32,
                        height: height as f32,
                    }];
                } else {
                    push_warning(
                        warnings,
                        None,
                        McdxWarningKind::UnsupportedSetting,
                        "pageModel",
                        "page dimensions in presentation.xml are invalid; kept default page size",
                    );
                }

                let page = worksheet.pages.first().copied().unwrap_or_default();
                let margin_type = attr_local(child, "margin-type").unwrap_or("Standard");
                worksheet.page_margins =
                    resolve_page_margins(page, margin_type, attr_local(child, "page-margin"));
                if worksheet.page_margins.is_none() {
                    push_warning(
                        warnings,
                        None,
                        McdxWarningKind::UnsupportedSetting,
                        "pageModel",
                        format!("page margins '{margin_type}' are invalid; using standard margins"),
                    );
                    worksheet.page_margins = resolve_page_margins(page, "Standard", None);
                }

                let mut presentation = worksheet.page_presentation;
                if let Some(grid) = attr_local(child, "grid-size") {
                    presentation.grid_size = if grid.trim().eq_ignore_ascii_case("Fine") {
                        GridSize::Fine
                    } else {
                        GridSize::Standard
                    };
                }
                if let Some(value) = parse_bool_attr(child, "show-page-frame") {
                    presentation.show_page_frame = value;
                }
                if let Some(value) = parse_bool_attr(child, "show-hf-grid") {
                    presentation.show_hf_grid = value;
                }
                presentation.show_major_grid =
                    parse_bool_attr(child, "useMajorGridLines").unwrap_or(false);
                if let Some(color) = attr_local(child, "page-background-color")
                    .and_then(crate::PagePresentation::parse_background)
                {
                    // Prime writes its standard paper into every file. It is
                    // the plain page, which also follows the theme here.
                    presentation.background = Some(color).filter(|color| *color != PRIME_PAPER);
                }
                worksheet.page_presentation = presentation;

                if let Some(value) = attr_local(child, "starting-page-number")
                    .and_then(|raw| raw.trim().parse::<u32>().ok())
                {
                    worksheet.header_footer.starting_page_number =
                        value.min(crate::mcrab::MAX_PAGE_NUMBER);
                }
                if let Some(value) = attr_local(child, "total-pages-offset")
                    .and_then(|raw| raw.trim().parse::<i32>().ok())
                {
                    worksheet.header_footer.total_pages_offset = value.clamp(
                        -crate::mcrab::MAX_TOTAL_PAGES_OFFSET,
                        crate::mcrab::MAX_TOTAL_PAGES_OFFSET,
                    );
                }
                if let Some(value) = parse_bool_attr(child, "is-first-page-header-footer-different")
                {
                    worksheet.header_footer.different_first_page = value;
                }

                for (attr, key) in [
                    ("paper-code", "paper_code"),
                    ("orientation", "orientation"),
                    ("margin-type", "margin_type"),
                    ("page-margin", "page_margin"),
                ] {
                    if let Some(value) = attr_local(child, attr) {
                        record_source_metadata(
                            worksheet,
                            key,
                            JsonValue::String(value.to_string()),
                        );
                    }
                }
            }
            "textRendering" => {
                worksheet.spelling.language = attr_local(child, "ProofingLanguage")
                    .filter(|tag| crate::SpellingSettings::is_language_tag(tag))
                    .map(str::to_owned);
                if let Some(style) = child.descendants().find(|node| {
                    local_name(*node) == "textStyle"
                        && attr_local(*node, "style-key").or_else(|| attr_local(*node, "name"))
                            == Some(CONTENT_TEXT_STYLE)
                }) {
                    worksheet.text_defaults = parse_text_defaults(style);
                }
                import_text_styles(worksheet, child);
            }
            "mathRendering" => {
                if let Some(formatting) = child
                    .children()
                    .find(|grandchild| local_name(*grandchild) == "formatting")
                {
                    worksheet.math_format = worksheet_math_format(parse_math_format(formatting));
                }
                if let Some(results) = child
                    .children()
                    .filter(Node::is_element)
                    .find(|grandchild| local_name(*grandchild) == "results")
                {
                    let mut format = worksheet.result_format;
                    apply_result_format_node(results, &mut format);
                    worksheet.result_format = format;
                    worksheet.settings.precision = format.precision.clamp(1, 15);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn paper_dimensions(paper: &str) -> (f64, f64) {
    match paper.trim() {
        "A1" => (1683.78, 2383.94),
        "A2" => (1190.55, 1683.78),
        "A3" => (841.89, 1190.55),
        "A4" => (595.276, 841.89),
        "A5" => (419.53, 595.28),
        "Legal" => (612.0, 1008.0),
        "Ledger" => (792.0, 1224.0),
        _ => (612.0, 792.0),
    }
}

fn parse_number_style_token(token: &str) -> Option<NumberStyle> {
    match token.trim().to_ascii_lowercase().as_str() {
        "general" => Some(NumberStyle::General),
        "decimal" => Some(NumberStyle::Decimal),
        "scientific" => Some(NumberStyle::Scientific),
        "engineering" => Some(NumberStyle::Engineering),
        "fraction" => Some(NumberStyle::Fraction),
        "percent" => Some(NumberStyle::Percent),
        _ => None,
    }
}

fn apply_result_format_attrs(node: Node<'_, '_>, format: &mut ResultFormat) {
    if let Some(raw) = attr_local(node, "precision")
        && let Ok(parsed) = raw.trim().parse::<u8>()
    {
        format.precision = parsed.min(crate::MAX_PRECISION);
    }
    if let Some(value) = parse_bool_attr(node, "show-trailing-zeros") {
        format.show_trailing_zeros = value;
    }
    if let Some(value) = parse_bool_attr(node, "use-e-notation") {
        format.use_e_notation = value;
    }
    if let Some(value) = parse_bool_attr(node, "use-mixed-numbers") {
        format.use_mixed_numbers = value;
    }
    if let Some(radix) = attr_local(node, "radix").and_then(|token| Radix::from_str(token).ok()) {
        format.radix = radix;
    }
    if let Some(display) =
        attr_local(node, "imaginary-value").and_then(|token| ComplexDisplay::from_str(token).ok())
    {
        format.complex_display = display;
    }
    if let Some(raw) = attr_local(node, "exponential-threshold")
        && let Ok(parsed) = raw.trim().parse::<u8>()
    {
        format.exponential_threshold = parsed.clamp(
            crate::MIN_EXPONENTIAL_THRESHOLD,
            crate::MAX_EXPONENTIAL_THRESHOLD,
        );
    }
    if let Some(raw) = attr_local(node, "zero-threshold")
        && let Ok(parsed) = raw.trim().parse::<u16>()
    {
        format.zero_threshold = parsed.clamp(crate::MIN_THRESHOLD, crate::MAX_THRESHOLD);
    }
    if let Some(raw) = attr_local(node, "complex-threshold")
        && let Ok(parsed) = raw.trim().parse::<u16>()
    {
        format.complex_threshold = parsed.clamp(crate::MIN_THRESHOLD, crate::MAX_THRESHOLD);
    }
}

use std::str::FromStr;

fn apply_result_format_node(node: Node<'_, '_>, format: &mut ResultFormat) {
    for child in node.children().filter(Node::is_element) {
        match local_name(child) {
            "general" | "decimal" | "scientific" | "engineering" | "fraction" | "percent" => {
                if let Some(style) = parse_number_style_token(local_name(child)) {
                    format.number_style = style;
                }
                apply_result_format_attrs(child, format);
            }
            "matrix" => {
                if let Some(value) = parse_bool_attr(child, "expand-nested-arrays") {
                    format.matrix.expand_nested_arrays = value;
                }
                if let Some(value) = parse_bool_attr(child, "show-indices") {
                    format.matrix.show_indices = value;
                }
                if let Some(raw) = attr_local(child, "offset")
                    && let Some((row, column)) = parse_pair_usize(raw)
                {
                    format.matrix.offset = TableCoordinate::new(row, column);
                }
                if let Some(raw) = attr_local(child, "size")
                    && let Some((rows, columns)) = parse_pair_usize(raw)
                    && rows >= 1
                    && columns >= 1
                {
                    format.matrix.size = TableSize::new(rows, columns);
                }
            }
            "unit" => {
                if let Some(value) = parse_bool_attr(child, "format-units") {
                    format.unit.format_units = value;
                }
                if let Some(value) = parse_bool_attr(child, "simplify-units") {
                    format.unit.simplify_units = value;
                }
                if let Some(value) = parse_bool_attr(child, "fractional-unit-exponent") {
                    format.unit.fractional_unit_exponent = value;
                }
            }
            _ => {}
        }
    }
    // Some older files put number attributes directly on the result format node.
    if !node.children().any(|child| child.is_element()) {
        apply_result_format_attrs(node, format);
    }
}

fn parse_pair_usize(raw: &str) -> Option<(usize, usize)> {
    let (left, right) = raw.trim().split_once(',')?;
    Some((
        left.trim().parse::<usize>().ok()?,
        right.trim().parse::<usize>().ok()?,
    ))
}

fn parse_result_format_override_node(node: Node<'_, '_>) -> ResultFormatOverride {
    let mut override_format = ResultFormatOverride::default();
    let apply_attrs = |style_node: Node<'_, '_>, target: &mut ResultFormatOverride| {
        if let Some(raw) = attr_local(style_node, "precision")
            && let Ok(parsed) = raw.trim().parse::<u8>()
        {
            target.precision = Some(parsed.min(crate::MAX_PRECISION));
        }
        if let Some(value) = parse_bool_attr(style_node, "show-trailing-zeros") {
            target.show_trailing_zeros = Some(value);
        }
        if let Some(value) = parse_bool_attr(style_node, "use-e-notation") {
            target.use_e_notation = Some(value);
        }
        if let Some(value) = parse_bool_attr(style_node, "use-mixed-numbers") {
            target.use_mixed_numbers = Some(value);
        }
        if let Some(radix) =
            attr_local(style_node, "radix").and_then(|token| Radix::from_str(token).ok())
        {
            target.radix = Some(radix);
        }
        if let Some(display) = attr_local(style_node, "imaginary-value")
            .and_then(|token| ComplexDisplay::from_str(token).ok())
        {
            target.complex_display = Some(display);
        }
        if let Some(raw) = attr_local(style_node, "exponential-threshold")
            && let Ok(parsed) = raw.trim().parse::<u8>()
        {
            target.exponential_threshold = Some(parsed.clamp(
                crate::MIN_EXPONENTIAL_THRESHOLD,
                crate::MAX_EXPONENTIAL_THRESHOLD,
            ));
        }
        if let Some(raw) = attr_local(style_node, "zero-threshold")
            && let Ok(parsed) = raw.trim().parse::<u16>()
        {
            target.zero_threshold = Some(parsed.clamp(crate::MIN_THRESHOLD, crate::MAX_THRESHOLD));
        }
        if let Some(raw) = attr_local(style_node, "complex-threshold")
            && let Ok(parsed) = raw.trim().parse::<u16>()
        {
            target.complex_threshold =
                Some(parsed.clamp(crate::MIN_THRESHOLD, crate::MAX_THRESHOLD));
        }
    };
    for child in node.children().filter(Node::is_element) {
        match local_name(child) {
            "general" | "decimal" | "scientific" | "engineering" | "fraction" | "percent" => {
                if let Some(style) = parse_number_style_token(local_name(child)) {
                    override_format.number_style = Some(style);
                }
                apply_attrs(child, &mut override_format);
            }
            "matrix" => {
                let mut matrix = MatrixFormatOverride::default();
                if let Some(value) = parse_bool_attr(child, "expand-nested-arrays") {
                    matrix.expand_nested_arrays = Some(value);
                }
                if let Some(value) = parse_bool_attr(child, "show-indices") {
                    matrix.show_indices = Some(value);
                }
                if let Some(raw) = attr_local(child, "offset")
                    && let Some((row, column)) = parse_pair_usize(raw)
                {
                    matrix.offset = Some(TableCoordinate::new(row, column));
                }
                if let Some(raw) = attr_local(child, "size")
                    && let Some((rows, columns)) = parse_pair_usize(raw)
                    && rows >= 1
                    && columns >= 1
                {
                    matrix.size = Some(TableSize::new(rows, columns));
                }
                if !matrix.is_empty() {
                    override_format.matrix = Some(matrix);
                }
            }
            "unit" => {
                let mut unit = UnitFormatOverride::default();
                if let Some(value) = parse_bool_attr(child, "format-units") {
                    unit.format_units = Some(value);
                }
                if let Some(value) = parse_bool_attr(child, "simplify-units") {
                    unit.simplify_units = Some(value);
                }
                if let Some(value) = parse_bool_attr(child, "fractional-unit-exponent") {
                    unit.fractional_unit_exponent = Some(value);
                }
                if !unit.is_empty() {
                    override_format.unit = Some(unit);
                }
            }
            _ => {}
        }
    }
    if override_format.number_style.is_none()
        && override_format.precision.is_none()
        && override_format.show_trailing_zeros.is_none()
        && override_format.use_e_notation.is_none()
        && override_format.use_mixed_numbers.is_none()
        && override_format.radix.is_none()
        && override_format.complex_display.is_none()
        && override_format.exponential_threshold.is_none()
        && override_format.zero_threshold.is_none()
        && override_format.complex_threshold.is_none()
    {
        apply_attrs(node, &mut override_format);
    }
    override_format
}

// ---------------------------------------------------------------------------
// Header/footer parts
// ---------------------------------------------------------------------------

fn import_header_footer_parts<R: Read + Seek>(
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
) -> Result<(), McdxError> {
    let origin = header_footer_body_origin(worksheet.pages.first().copied().unwrap_or_default());
    if let Some(xml) = parts.read_text_part(HEADER_PART, MAX_SETTINGS_XML_BYTES)? {
        let doc = Document::parse(&xml).map_err(McdxError::Xml)?;
        let root = doc.root_element();
        if local_name(root) == "header" {
            let items = parse_header_footer_root(root, HEADER_PART, parts, warnings, origin)?;
            worksheet.header_footer.header = items;
        }
    }
    if let Some(xml) = parts.read_text_part(FOOTER_PART, MAX_SETTINGS_XML_BYTES)? {
        let doc = Document::parse(&xml).map_err(McdxError::Xml)?;
        let root = doc.root_element();
        if local_name(root) == "footer" {
            let items = parse_header_footer_root(root, FOOTER_PART, parts, warnings, origin)?;
            worksheet.header_footer.footer = items;
        }
    }
    if let Some(xml) = parts.read_text_part(HEADERS_PART, MAX_SETTINGS_XML_BYTES)? {
        let doc = Document::parse(&xml).map_err(McdxError::Xml)?;
        let root = doc.root_element();
        if local_name(root) == "headers" {
            let mut has_first_page = false;
            for child in root.children().filter(Node::is_element) {
                match local_name(child) {
                    "header" => {
                        let items =
                            parse_header_footer_root(child, HEADERS_PART, parts, warnings, origin)?;
                        worksheet.header_footer.header = items;
                    }
                    "first-page-header" => {
                        has_first_page = true;
                        let items =
                            parse_header_footer_root(child, HEADERS_PART, parts, warnings, origin)?;
                        worksheet.header_footer.first_page_header = items;
                    }
                    _ => {}
                }
            }
            if has_first_page {
                worksheet.header_footer.different_first_page = true;
            }
        }
    }
    if let Some(xml) = parts.read_text_part(FOOTERS_PART, MAX_SETTINGS_XML_BYTES)? {
        let doc = Document::parse(&xml).map_err(McdxError::Xml)?;
        let root = doc.root_element();
        if local_name(root) == "footers" {
            let mut has_first_page = false;
            for child in root.children().filter(Node::is_element) {
                match local_name(child) {
                    "footer" => {
                        let items =
                            parse_header_footer_root(child, FOOTERS_PART, parts, warnings, origin)?;
                        worksheet.header_footer.footer = items;
                    }
                    "first-page-footer" => {
                        has_first_page = true;
                        let items =
                            parse_header_footer_root(child, FOOTERS_PART, parts, warnings, origin)?;
                        worksheet.header_footer.first_page_footer = items;
                    }
                    _ => {}
                }
            }
            if has_first_page {
                worksheet.header_footer.different_first_page = true;
            }
        }
    }
    Ok(())
}

/// Convert a worksheet50 `<fieldText>` to Mathcrab header/footer items.
///
/// Prime stores the rendered field cache in `<text>` and the field format in
/// the field element's `template` attribute (for example
/// `Page_@PageNo_of_@PagesTotal`). A cached text ending in whitespace is a
/// prefix written by older/synthetic fixtures; a complete rendered value is
/// ignored and the field template is decomposed instead.
fn parse_field_text<R: Read + Seek>(
    content: Node<'_, '_>,
    part: &str,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    region_id: Option<&str>,
) -> Result<Vec<HeaderFooterContent>, McdxError> {
    let mut cached = String::new();
    let mut field_name: Option<String> = None;
    let mut template: Option<String> = None;
    for child in content.children().filter(Node::is_element) {
        match local_name(child) {
            "text" => {
                let doc =
                    parse_text_document_from_node(child, part, parts, warnings, region_id, 0)?;
                cached = doc.document.plain_text();
            }
            name @ ("pageNumber" | "dateSaved" | "fileName" | "filePath") => {
                field_name = Some(name.to_string());
                template = attr_local(child, "template")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
            }
            _ => {}
        }
    }
    let Some(field_name) = field_name else {
        return Ok(if cached.is_empty() {
            Vec::new()
        } else {
            vec![HeaderFooterContent::Text(cached)]
        });
    };
    let field = match field_name.as_str() {
        "pageNumber" => HeaderFooterField::PageNumber,
        "dateSaved" => HeaderFooterField::SavedDate,
        "fileName" => HeaderFooterField::FileName,
        _ => HeaderFooterField::FilePath,
    };
    let prefix_cached =
        !cached.is_empty() && cached.chars().last().is_some_and(char::is_whitespace);
    if prefix_cached {
        let mut out = vec![HeaderFooterContent::Text(cached)];
        out.push(HeaderFooterContent::Field(field));
        return Ok(out);
    }
    if field == HeaderFooterField::PageNumber
        && let Some(template) = template
    {
        let mut out = Vec::new();
        let normalized = template.replace('_', " ");
        let mut rest = normalized.as_str();
        while !rest.is_empty() {
            let next = [
                ("@PagesTotal", Some(HeaderFooterField::TotalPages)),
                ("@PageNo", Some(HeaderFooterField::PageNumber)),
                ("#", Some(HeaderFooterField::PageNumber)),
            ]
            .into_iter()
            .filter_map(|(token, field)| rest.find(token).map(|index| (index, token, field)))
            .min_by_key(|(index, _, _)| *index);
            match next {
                Some((0, token, field)) => {
                    out.push(HeaderFooterContent::Field(
                        field.expect("page number token"),
                    ));
                    rest = &rest[token.len()..];
                }
                Some((index, _, _)) => {
                    out.push(HeaderFooterContent::Text(rest[..index].to_string()));
                    rest = &rest[index..];
                }
                None => {
                    out.push(HeaderFooterContent::Text(rest.to_string()));
                    break;
                }
            }
        }
        if out.is_empty() {
            out.push(HeaderFooterContent::Field(field));
        }
        return Ok(out);
    }
    Ok(vec![HeaderFooterContent::Field(field)])
}

/// Convert one imported XAML text payload into header/footer items.
///
/// Plain default-formatted text keeps the legacy [`HeaderFooterContent::Text`]
/// representation so existing `.mcdx` round-trips stay unchanged. Formatted or
/// multi-paragraph text becomes one aligned [`HeaderFooterContent::RichText`] per
/// paragraph, preserving run fonts, sizes, emphasis, colors and inline math.
fn header_footer_contents_from_text_document(
    document: &RichTextDocument,
) -> Vec<HeaderFooterContent> {
    // Header and footer items have no background of their own.
    let mut document = document.clone();
    if let Some(background) = document.background.take() {
        for inline in document.paragraphs.iter_mut().flat_map(|p| &mut p.inlines) {
            if let InlineNode::Run { style, .. } = inline {
                style.highlight.get_or_insert_with(|| background.clone());
            }
        }
    }
    let paragraph_formatted = |paragraph: &Paragraph| -> bool {
        if paragraph.style.alignment != TextAlignment::Left
            || paragraph.style.list_kind != ListKind::None
            || paragraph.style.style_name != NamedTextStyle::Normal
            || paragraph.style.indent_level != 0
        {
            return true;
        }
        paragraph.inlines.iter().any(|inline| match inline {
            InlineNode::Run { style, .. } => !style.is_default(),
            InlineNode::Hyperlink { runs, .. } => runs.iter().any(|run| !run.style.is_default()),
            InlineNode::EmbeddedMath { .. } => true,
        })
    };
    let formatted =
        document.paragraphs.len() > 1 || document.paragraphs.iter().any(paragraph_formatted);
    if !formatted {
        let text = document.plain_text();
        return if text.is_empty() {
            Vec::new()
        } else {
            vec![HeaderFooterContent::Text(text)]
        };
    }
    let mut items = Vec::with_capacity(document.paragraphs.len());
    for paragraph in &document.paragraphs {
        let mut runs = Vec::new();
        for inline in &paragraph.inlines {
            match inline {
                InlineNode::Run { text, style } => {
                    runs.push(HeaderFooterRun::new(
                        HeaderFooterRunContent::Text(text.clone()),
                        style.clone(),
                    ));
                }
                InlineNode::Hyperlink { runs: linked, .. } => {
                    for run in linked {
                        runs.push(HeaderFooterRun::new(
                            HeaderFooterRunContent::Text(run.text.clone()),
                            run.style.clone(),
                        ));
                    }
                }
                InlineNode::EmbeddedMath { statement, .. } => {
                    runs.push(HeaderFooterRun::new(
                        HeaderFooterRunContent::Math(statement.clone()),
                        TextRunStyle::default(),
                    ));
                }
            }
        }
        if runs.is_empty() && paragraph.plain_text().is_empty() {
            continue;
        }
        items.push(HeaderFooterContent::RichText(HeaderFooterRichText {
            alignment: paragraph.style.alignment,
            runs,
        }));
    }
    items
}

/// Band-local position of a header/footer region, when it stores one.
///
/// Prime measures `left`/`top` from the header/footer body, which starts at
/// `origin` inside the band. A missing coordinate defaults to zero.
fn placed_position(region: Node<'_, '_>, origin: Position) -> Result<Option<Position>, McdxError> {
    let left = parse_coordinate(region, "left")?;
    let top = parse_coordinate(region, "top")?;
    Ok((left.is_some() || top.is_some()).then(|| Position {
        x: origin.x + left.unwrap_or(0.0),
        y: origin.y + top.unwrap_or(0.0),
    }))
}

/// Append the contents of one header/footer region as items.
///
/// A placed region is one box, so its parts are joined into one paragraph;
/// flowing parts stay separate items.
fn place_region_contents(
    contents: Vec<HeaderFooterContent>,
    position: Option<Position>,
    size: Option<Size>,
    items: &mut Vec<HeaderFooterItem>,
) {
    if position.is_none() {
        items.extend(contents.into_iter().map(HeaderFooterItem::from));
        return;
    }
    let mut parts = contents.into_iter();
    let Some(mut content) = parts.next() else {
        return;
    };
    for part in parts {
        content = join_contents(content, part);
    }
    // An image keeps its box as its display size.
    let size = size.filter(|_| !matches!(content, HeaderFooterContent::Image(_)));
    items.push(HeaderFooterItem {
        content,
        position,
        size,
    });
}

/// Join two parts of one text region. Formatted paragraphs start a new line;
/// the text and fields of one rendered field continue it.
fn join_contents(first: HeaderFooterContent, next: HeaderFooterContent) -> HeaderFooterContent {
    let new_line = matches!(next, HeaderFooterContent::RichText(_));
    let runs = |content| match content {
        HeaderFooterContent::RichText(rich) => (rich.alignment, rich.runs),
        HeaderFooterContent::Text(text) => {
            (TextAlignment::Left, vec![HeaderFooterRun::plain_text(text)])
        }
        HeaderFooterContent::Field(field) => {
            let content = HeaderFooterRunContent::Field(field);
            (
                TextAlignment::Left,
                vec![HeaderFooterRun::new(content, TextRunStyle::default())],
            )
        }
        HeaderFooterContent::Math(statement) => {
            let content = HeaderFooterRunContent::Math(statement);
            (
                TextAlignment::Left,
                vec![HeaderFooterRun::new(content, TextRunStyle::default())],
            )
        }
        HeaderFooterContent::Image(_) => (TextAlignment::Left, Vec::new()),
    };
    let (alignment, mut joined) = runs(first);
    if new_line {
        joined.push(HeaderFooterRun::plain_text("\n"));
    }
    joined.extend(runs(next).1);
    HeaderFooterContent::RichText(HeaderFooterRichText {
        alignment,
        runs: joined,
    })
}

fn parse_header_footer_root<R: Read + Seek>(
    root: Node<'_, '_>,
    part: &str,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    origin: Position,
) -> Result<Vec<HeaderFooterItem>, McdxError> {
    let mut items = Vec::new();
    let Some(regions) = root
        .children()
        .find(|child| child.is_element() && local_name(*child) == "regions")
    else {
        return Ok(items);
    };
    for region in regions.children().filter(Node::is_element) {
        if local_name(region) != "region" {
            continue;
        }
        let region_id = attr_local(region, "region-id");
        let position = placed_position(region, origin)?;
        let size = parse_region_size(region)?;
        let mut contents = Vec::new();
        for content in region.children().filter(Node::is_element) {
            match local_name(content) {
                "fieldText" => {
                    let field_items = parse_field_text(content, part, parts, warnings, region_id)?;
                    contents.extend(field_items);
                }
                "text" => {
                    let doc = parse_text_document_from_node(
                        content, part, parts, warnings, region_id, 0,
                    )?;
                    contents.extend(header_footer_contents_from_text_document(&doc.document));
                }
                "math" => match parse_math_region(content) {
                    Ok((statement, _)) => contents.push(HeaderFooterContent::Math(statement)),
                    Err(McdxError::Unsupported { element }) if is_scriptable_control(&element) => {
                        push_warning(
                            warnings,
                            region_id,
                            McdxWarningKind::UnsupportedControl,
                            &element,
                            format!("scriptable control <{element}> in header/footer was skipped"),
                        );
                    }
                    Err(error) => return Err(error),
                },
                "picture" => match parse_picture_content(content, part, parts, size)? {
                    Ok(image) => contents.push(HeaderFooterContent::Image(image)),
                    Err(reason) => push_warning(
                        warnings,
                        region_id,
                        McdxWarningKind::UnsupportedResource,
                        "picture",
                        reason,
                    ),
                },
                "excelComponent" | "chartComponent" | "oleObject" => {
                    let element = local_name(content);
                    push_warning(
                        warnings,
                        region_id,
                        McdxWarningKind::UnsupportedControl,
                        element,
                        format!(
                            "unsupported proprietary control <{element}> in header/footer was skipped"
                        ),
                    );
                }
                other => {
                    push_warning(
                        warnings,
                        region_id,
                        McdxWarningKind::UnsupportedRegion,
                        other,
                        format!("unsupported header/footer region <{other}> was skipped"),
                    );
                }
            }
        }
        place_region_contents(contents, position, size, &mut items);
        if items.len() >= crate::mcrab::MAX_HEADER_FOOTER_ITEMS {
            break;
        }
    }
    Ok(items)
}

// ---------------------------------------------------------------------------
// worksheet50 regions
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct RegionFlags {
    disable_calc: bool,
    show_border: bool,
    optimize: bool,
    display_unit: Option<String>,
    result_format: Option<ResultFormatOverride>,
    math_format: MathFormat,
    tag: Option<String>,
}

struct ParsedRegion {
    region: Region,
    size: Option<Size>,
    /// Height at which Prime showed the region.
    shown_height: f32,
}

fn flatten_regions<R: Read + Seek>(
    regions: Node<'_, '_>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
    parent_position: Option<Position>,
    heights: &mut HashMap<u64, f32>,
) -> Result<(), McdxError> {
    if depth > MAX_REGION_DEPTH {
        return Err(McdxError::Invalid("region nesting is too deep".to_string()));
    }
    for child in regions.children() {
        if !child.is_element() {
            continue;
        }
        if local_name(child) != "region" {
            return Err(McdxError::Invalid(format!(
                "unexpected <{}> inside <regions>",
                local_name(child)
            )));
        }
        let items = parse_region_node(child, worksheet, parts, warnings, depth, parent_position)?;
        heights.extend(items.iter().map(|item| (item.region.id, item.shown_height)));
        commit_parsed_regions(worksheet, items)?;
    }
    Ok(())
}

fn commit_parsed_regions(
    worksheet: &mut Worksheet,
    items: Vec<ParsedRegion>,
) -> Result<(), McdxError> {
    if worksheet.regions.len().saturating_add(items.len()) > crate::mcrab::MAX_REGIONS {
        return Err(McdxError::Invalid(format!(
            "region count exceeds maximum {}",
            crate::mcrab::MAX_REGIONS
        )));
    }
    for item in items {
        let id = item.region.id;
        worksheet.regions.push(item.region);
        if let Some(size) = item.size {
            worksheet.region_sizes.insert(id, size);
        }
    }
    Ok(())
}

fn build_parsed_region(
    worksheet: &mut Worksheet,
    flags: &RegionFlags,
    pos: Position,
    size: Option<Size>,
    kind: RegionKind,
) -> Result<ParsedRegion, McdxError> {
    let id = worksheet
        .allocate_region_id()
        .ok_or_else(|| McdxError::Invalid("too many regions in worksheet".to_string()))?;
    let region = Region {
        id,
        pos,
        kind,
        disable_calc: flags.disable_calc,
        show_border: flags.show_border,
        optimize: flags.optimize,
        display_unit: flags.display_unit.clone(),
        result_format: flags.result_format.clone(),
        math_format: flags.math_format.clone(),
        tag: flags.tag.clone(),
    };
    Ok(ParsedRegion {
        region,
        size,
        shown_height: 0.0,
    })
}

fn parse_region_node<R: Read + Seek>(
    region: Node<'_, '_>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
    parent_position: Option<Position>,
) -> Result<Vec<ParsedRegion>, McdxError> {
    if depth > MAX_REGION_DEPTH {
        return Err(McdxError::Invalid("region nesting is too deep".to_string()));
    }
    let position = parse_position(region, parent_position)?;
    let size = parse_region_size(region)?;
    let region_id = attr_local(region, "region-id");
    let mut saw_content = false;
    let mut items = Vec::new();
    let mut size = size;
    if size.is_none()
        && region
            .children()
            .any(|child| matches!(local_name(child), "text" | "plot" | "picture"))
    {
        size = parse_rendered_region_size(region);
    }
    for child in region.children() {
        if !child.is_element() {
            continue;
        }
        let element = local_name(child);
        if matches!(
            element,
            "mc14-conversion-loss-annotations" | "metadata" | "indexes" | "rendering"
        ) {
            continue;
        }
        saw_content = true;
        let mut produced = dispatch_region_content(
            element, child, region, position, size, region_id, worksheet, parts, warnings, depth,
        )?;
        items.append(&mut produced);
    }
    let shown_height = ["actualHeight", "height"]
        .into_iter()
        .find_map(|name| attr_local(region, name)?.trim().parse::<f32>().ok())
        .filter(|height| height.is_finite() && *height > 0.0)
        .map_or(0.0, |height| height * POINTS_PER_DIP);
    for item in &mut items {
        if item.shown_height == 0.0 {
            item.shown_height = if shown_height > 0.0 {
                shown_height
            } else {
                estimate_region_height(&item.region, item.size)
            };
        }
    }
    if !saw_content {
        return Err(McdxError::Invalid(
            "region has no supported content".to_string(),
        ));
    }
    Ok(items)
}

fn base_region_flags(region: Node<'_, '_>) -> RegionFlags {
    RegionFlags {
        disable_calc: parse_calc_disabled_attr(region).unwrap_or(false),
        show_border: parse_bool_attr(region, "show-border").unwrap_or(false),
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: MathFormat::default(),
        tag: attr_local(region, "tag").and_then(imported_tag),
    }
}

/// Tag of a block as Prime saved it, shortened to what a tag can be.
fn imported_tag(tag: &str) -> Option<String> {
    let shown = tag.trim().chars().filter(|ch| !ch.is_control());
    let tag: String = shown.take(crate::links::MAX_TAG_CHARS).collect();
    Some(tag).filter(|tag| !tag.is_empty())
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn dispatch_region_content<R: Read + Seek>(
    element: &str,
    child: Node<'_, '_>,
    region: Node<'_, '_>,
    position: Position,
    size: Option<Size>,
    region_id: Option<&str>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
) -> Result<Vec<ParsedRegion>, McdxError> {
    match element {
        "math" => handle_region_math(
            child, region, position, size, region_id, worksheet, warnings,
        ),
        "text" => handle_region_text(
            child, region, position, size, region_id, worksheet, parts, warnings, depth,
        ),
        "plot" => handle_region_plot(
            child, region, position, size, region_id, worksheet, parts, warnings,
        ),
        "Area" => handle_region_area(
            child, region, position, size, region_id, worksheet, parts, warnings, depth,
        ),
        "solveblock" => handle_region_solveblock(
            child, region, position, size, region_id, worksheet, parts, warnings, depth,
        ),
        "spec-table" => handle_region_spec_table(
            child, region, position, size, region_id, worksheet, warnings, depth,
        ),
        // The stored positions already include the space a break makes, so the
        // content after it lands on the right page without it.
        "pageBreak" => Ok(Vec::new()),
        "picture" => handle_region_picture(
            child, region, position, size, region_id, worksheet, parts, warnings,
        ),
        "reference" => handle_region_reference(
            child, region, position, size, region_id, worksheet, warnings,
        ),
        "regions" => handle_region_regions(child, position, worksheet, parts, warnings, depth),
        "excelComponent" => handle_region_excel_component(
            child, region, position, region_id, worksheet, parts, warnings,
        ),
        "chartComponent" | "oleObject" => {
            push_warning(
                warnings,
                region_id,
                McdxWarningKind::UnsupportedControl,
                element,
                format!("proprietary control <{element}> is not supported and was skipped"),
            );
            Ok(Vec::new())
        }
        "oldAnimation" | "ProtectedItem" => {
            push_warning(
                warnings,
                region_id,
                McdxWarningKind::UnsupportedRegion,
                element,
                format!("unsupported region <{element}> was skipped"),
            );
            Ok(Vec::new())
        }
        other => {
            push_warning(
                warnings,
                region_id,
                McdxWarningKind::UnsupportedRegion,
                other,
                format!("unsupported region content <{other}> was skipped"),
            );
            Ok(Vec::new())
        }
    }
}

#[inline(never)]
fn handle_region_math(
    child: Node<'_, '_>,
    region: Node<'_, '_>,
    position: Position,
    size: Option<Size>,
    region_id: Option<&str>,
    worksheet: &mut Worksheet,
    warnings: &mut Vec<McdxWarning>,
) -> Result<Vec<ParsedRegion>, McdxError> {
    match parse_math_region(child) {
        Ok((statement, meta)) => {
            let mut flags = base_region_flags(region);
            flags.optimize = meta.optimize;
            flags.result_format = meta.result_format;
            flags.math_format = meta.math_format;
            flags.display_unit = meta.display_unit;
            if let Some(disable) = meta.disable_calc {
                flags.disable_calc |= disable;
            }
            if meta.display_only || statement_contains_placeholder(&statement) {
                flags.disable_calc = true;
            }
            if let Some((raw, name)) = renamed_definition(child) {
                push_warning(
                    warnings,
                    region_id,
                    McdxWarningKind::Approximated,
                    "id",
                    format!("name '{raw}' is not a valid identifier; imported as '{name}'"),
                );
            }
            for (name, algorithm) in replaced_algorithms(child) {
                push_warning(
                    warnings,
                    region_id,
                    McdxWarningKind::Approximated,
                    "id",
                    format!(
                        "{name} was set to the algorithm '{algorithm}'; Mathcrab uses its own, \
                         so the result can differ"
                    ),
                );
            }
            Ok(vec![build_parsed_region(
                worksheet,
                &flags,
                position,
                size,
                RegionKind::Math(statement),
            )?])
        }
        Err(McdxError::Unsupported { element }) if is_scriptable_control(&element) => {
            push_warning(
                warnings,
                region_id,
                McdxWarningKind::UnsupportedControl,
                &element,
                format!("scriptable control <{element}> in math region was skipped"),
            );
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn handle_region_text<R: Read + Seek>(
    child: Node<'_, '_>,
    region: Node<'_, '_>,
    position: Position,
    size: Option<Size>,
    region_id: Option<&str>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
) -> Result<Vec<ParsedRegion>, McdxError> {
    let mut flags = base_region_flags(region);
    if let Some(disable) = parse_calc_disabled_attr(child) {
        flags.disable_calc = disable;
    }
    parse_text_content(
        child, worksheet, parts, warnings, depth, position, size, region_id, &flags,
    )
}

#[allow(clippy::too_many_arguments)]
fn parse_cached_results_xml(xml: &str) -> Result<HashMap<String, Expr>, McdxError> {
    let document = Document::parse(xml).map_err(McdxError::Xml)?;
    let mut results = HashMap::new();
    for result_data in document.root_element().children().filter(Node::is_element) {
        if local_name(result_data) != "resultData" {
            continue;
        }
        let Some(id) = attr_local(result_data, "result-id") else {
            continue;
        };
        let Some(result_node) = result_data.children().find(|child| {
            child.is_element() && matches!(local_name(*child), "result" | "symResult")
        }) else {
            continue;
        };
        let Some(value_node) = result_node.children().find(Node::is_element) else {
            continue;
        };
        if let Ok(expr) = parse_expr(value_node, 0) {
            results.insert(id.to_string(), expr);
        }
    }
    Ok(results)
}

fn excel_output_range(expr: &Expr) -> Option<&str> {
    let Expr::Index { target, indices } = expr else {
        return None;
    };
    let [Expr::String(range)] = indices.as_slice() else {
        return None;
    };
    let Expr::Ident(name) = target.as_ref() else {
        return None;
    };
    if !name.eq_ignore_ascii_case("excel") {
        return None;
    }
    Some(range.trim())
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn handle_region_excel_component<R: Read + Seek>(
    child: Node<'_, '_>,
    region: Node<'_, '_>,
    position: Position,
    region_id: Option<&str>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
) -> Result<Vec<ParsedRegion>, McdxError> {
    let item_idref = child
        .descendants()
        .find(|node| node.is_element() && local_name(*node) == "excelTable")
        .and_then(|node| attr_local(node, "item-idref"))
        .map(str::to_string);
    let workbook_target = match item_idref.as_deref() {
        Some(id) => parts.resolve_related_target(WORKSHEET_PART, id)?,
        None => None,
    };
    struct PendingOutput {
        name: String,
        range: String,
        result_ref: Option<String>,
        position: Position,
        size: Option<Size>,
        meta: MathRegionMeta,
        child_region_id: Option<String>,
    }
    let mut pending = Vec::new();
    if let Some(regions) = find_child_local(child, "regions") {
        for child_region in regions.children().filter(Node::is_element) {
            if local_name(child_region) != "region" {
                continue;
            }
            let Some(math_node) = child_region
                .children()
                .find(|node| node.is_element() && local_name(*node) == "math")
            else {
                continue;
            };
            let Ok((statement, meta)) = parse_math_region(math_node) else {
                continue;
            };
            let Statement::Define { name, expr } = statement else {
                continue;
            };
            let Some(range) = excel_output_range(&expr) else {
                continue;
            };
            let local_x = parse_coordinate(child_region, "left")?.unwrap_or(0.0);
            let local_y = parse_coordinate(child_region, "top")?.unwrap_or(0.0);
            pending.push(PendingOutput {
                name,
                range: range.to_string(),
                result_ref: attr_local(math_node, "resultRef").map(str::to_string),
                position: Position {
                    x: position.x + local_x,
                    y: position.y + local_y,
                },
                size: parse_region_size(child_region)?,
                meta,
                child_region_id: attr_local(child_region, "region-id").map(str::to_string),
            });
        }
    }
    if pending.is_empty() {
        push_warning(
            warnings,
            region_id,
            McdxWarningKind::UnsupportedControl,
            "excelComponent",
            "proprietary control <excelComponent> is not supported and was skipped".to_string(),
        );
        return Ok(Vec::new());
    }
    let mut workbook: Option<ExcelWorkbook> = None;
    let mut workbook_loaded = false;
    let mut items = Vec::new();
    for output in pending {
        let cached = output
            .result_ref
            .as_ref()
            .and_then(|id| parts.cached_results.get(id))
            .cloned();
        let value = match cached {
            Some(expr) => Some(expr),
            None => {
                if !workbook_loaded {
                    workbook_loaded = true;
                    workbook = workbook_target.as_deref().and_then(|target| {
                        let bytes = parts
                            .read_part(target, MAX_EXCEL_PART_BYTES)
                            .ok()
                            .flatten()?;
                        parse_excel_workbook(&bytes).ok()
                    });
                }
                workbook
                    .as_ref()
                    .and_then(|book| book.range_expr(&output.range))
            }
        };
        let Some(expr) = value else {
            continue;
        };
        let mut flags = base_region_flags(region);
        if let Some(disable) = output.meta.disable_calc {
            flags.disable_calc |= disable;
        }
        if output.meta.display_only {
            flags.disable_calc = true;
        }
        flags.optimize = output.meta.optimize;
        flags.result_format = output.meta.result_format;
        flags.math_format = output.meta.math_format;
        flags.display_unit = output.meta.display_unit;
        let statement = Statement::Define {
            name: output.name.clone(),
            expr,
        };
        push_warning(
            warnings,
            output.child_region_id.as_deref().or(region_id),
            McdxWarningKind::Approximated,
            "excelComponent",
            format!(
                "cached Excel output '{}' was imported as a constant definition",
                output.name
            ),
        );
        items.push(build_parsed_region(
            worksheet,
            &flags,
            output.position,
            output.size,
            RegionKind::Math(statement),
        )?);
    }
    if items.is_empty() {
        push_warning(
            warnings,
            region_id,
            McdxWarningKind::UnsupportedControl,
            "excelComponent",
            "proprietary control <excelComponent> has no readable cached outputs and was skipped"
                .to_string(),
        );
    }
    Ok(items)
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn handle_region_plot<R: Read + Seek>(
    child: Node<'_, '_>,
    region: Node<'_, '_>,
    position: Position,
    size: Option<Size>,
    region_id: Option<&str>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
) -> Result<Vec<ParsedRegion>, McdxError> {
    let mut flags = base_region_flags(region);
    if let Some(disable) = parse_calc_disabled_attr(child) {
        flags.disable_calc = disable;
    }
    let plot_size = size.or_else(|| parse_plot_dimensions(child));
    match parse_plot_content(child, worksheet, parts, warnings, region_id, size, 0) {
        Ok(Some(plot)) => Ok(vec![build_parsed_region(
            worksheet,
            &flags,
            position,
            plot_size,
            RegionKind::Plot(plot),
        )?]),
        Ok(None) => Ok(Vec::new()),
        Err(McdxError::Unsupported { element }) if is_scriptable_control(&element) => {
            push_warning(
                warnings,
                region_id,
                McdxWarningKind::UnsupportedControl,
                &element,
                format!("scriptable control <{element}> in plot was skipped"),
            );
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn handle_region_area<R: Read + Seek>(
    child: Node<'_, '_>,
    region: Node<'_, '_>,
    position: Position,
    size: Option<Size>,
    region_id: Option<&str>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
) -> Result<Vec<ParsedRegion>, McdxError> {
    // Old Prime files collapse the wrapper region to a single DIP while
    // leaving `IsCollapsed="true"` on an area whose `AreaHeight` still holds
    // the expanded body. Prime shows those files expanded; keep them open.
    let legacy_open_minimized_area = parse_bool_ci(child, "IsCollapsed").unwrap_or(false)
        && ["height", "actualHeight"].into_iter().any(|attribute| {
            attr_local(region, attribute)
                .and_then(|raw| raw.trim().parse::<f32>().ok())
                .is_some_and(|height| height.is_finite() && height > 0.0 && height <= 1.01)
        })
        && attr_ci(child, "AreaHeight")
            .and_then(|raw| raw.trim().parse::<f32>().ok())
            .is_some_and(|height| height.is_finite() && height > 1.0);
    let area = parse_area_content(
        child,
        worksheet,
        parts,
        warnings,
        depth + 1,
        position,
        region_id,
        legacy_open_minimized_area,
    )?;
    let mut flags = base_region_flags(region);
    flags.show_border = parse_bool_ci(child, "IsBorderVisible").unwrap_or(true);
    Ok(vec![build_parsed_region(
        worksheet,
        &flags,
        position,
        size,
        RegionKind::Area(area),
    )?])
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn handle_region_solveblock<R: Read + Seek>(
    child: Node<'_, '_>,
    region: Node<'_, '_>,
    position: Position,
    size: Option<Size>,
    region_id: Option<&str>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
) -> Result<Vec<ParsedRegion>, McdxError> {
    let block = parse_solveblock_content(
        child,
        worksheet,
        parts,
        warnings,
        depth + 1,
        position,
        region_id,
    )?;
    let mut flags = base_region_flags(region);
    if let Some(disable) = parse_calc_disabled_attr(child) {
        flags.disable_calc = disable;
    }
    Ok(vec![build_parsed_region(
        worksheet,
        &flags,
        position,
        size,
        RegionKind::SolveBlock(block),
    )?])
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn handle_region_spec_table(
    child: Node<'_, '_>,
    region: Node<'_, '_>,
    position: Position,
    size: Option<Size>,
    region_id: Option<&str>,
    worksheet: &mut Worksheet,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
) -> Result<Vec<ParsedRegion>, McdxError> {
    let mut flags = base_region_flags(region);
    if let Some(disable) = parse_calc_disabled_attr(child) {
        flags.disable_calc = disable;
    }
    match parse_spec_table_content(child, depth) {
        Ok(Ok(table)) => Ok(vec![build_parsed_region(
            worksheet,
            &flags,
            position,
            size,
            RegionKind::Table(table),
        )?]),
        Ok(Err(reason)) => {
            push_warning(
                warnings,
                region_id,
                McdxWarningKind::UnsupportedResource,
                "spec-table",
                reason,
            );
            Ok(Vec::new())
        }
        Err(McdxError::Unsupported { element }) if is_scriptable_control(&element) => {
            push_warning(
                warnings,
                region_id,
                McdxWarningKind::UnsupportedControl,
                &element,
                format!("scriptable control <{element}> in spec-table was skipped"),
            );
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn handle_region_picture<R: Read + Seek>(
    child: Node<'_, '_>,
    region: Node<'_, '_>,
    position: Position,
    size: Option<Size>,
    region_id: Option<&str>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
) -> Result<Vec<ParsedRegion>, McdxError> {
    let mut flags = base_region_flags(region);
    if let Some(disable) = parse_calc_disabled_attr(child) {
        flags.disable_calc = disable;
    }
    match parse_picture_content(child, WORKSHEET_PART, parts, size)? {
        Ok(image) => Ok(vec![build_parsed_region(
            worksheet,
            &flags,
            position,
            size,
            RegionKind::Image(image),
        )?]),
        Err(reason) => {
            push_warning(
                warnings,
                region_id,
                McdxWarningKind::UnsupportedResource,
                "picture",
                reason,
            );
            Ok(Vec::new())
        }
    }
}

#[inline(never)]
fn handle_region_reference(
    child: Node<'_, '_>,
    region: Node<'_, '_>,
    position: Position,
    size: Option<Size>,
    region_id: Option<&str>,
    worksheet: &mut Worksheet,
    warnings: &mut Vec<McdxWarning>,
) -> Result<Vec<ParsedRegion>, McdxError> {
    let mut flags = base_region_flags(region);
    if let Some(disable) = parse_calc_disabled_attr(child) {
        flags.disable_calc = disable;
    }
    match parse_reference_content(child) {
        Ok(Ok(include)) => Ok(vec![build_parsed_region(
            worksheet,
            &flags,
            position,
            size,
            RegionKind::Include(include),
        )?]),
        Ok(Err(reason)) => {
            push_warning(
                warnings,
                region_id,
                McdxWarningKind::UnsupportedResource,
                "reference",
                reason,
            );
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

#[inline(never)]
fn handle_region_regions<R: Read + Seek>(
    child: Node<'_, '_>,
    position: Position,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
) -> Result<Vec<ParsedRegion>, McdxError> {
    let mut items = Vec::new();
    for nested in child.children().filter(Node::is_element) {
        if local_name(nested) != "region" {
            return Err(McdxError::Invalid(format!(
                "unexpected <{}> inside <regions>",
                local_name(nested)
            )));
        }
        let mut nested_items = parse_region_node(
            nested,
            worksheet,
            parts,
            warnings,
            depth + 1,
            Some(position),
        )?;
        items.append(&mut nested_items);
    }
    Ok(items)
}

fn parse_position(
    region: Node<'_, '_>,
    parent_position: Option<Position>,
) -> Result<Position, McdxError> {
    let fallback = parent_position.unwrap_or(Position { x: 0.0, y: 0.0 });
    let y = parse_coordinate(region, "top")?.unwrap_or(fallback.y);
    let x = parse_coordinate(region, "left")?.unwrap_or(fallback.x);
    Ok(Position { x, y })
}

fn parse_region_size(region: Node<'_, '_>) -> Result<Option<Size>, McdxError> {
    let width = parse_coordinate(region, "width")?;
    let height = parse_coordinate(region, "height")?;
    let (Some(width), Some(height)) = (width, height) else {
        return Ok(None);
    };
    if width <= 0.0 || height <= 0.0 {
        return Err(McdxError::Invalid(format!(
            "non-positive region size {width}x{height}"
        )));
    }
    Ok(Some(Size { width, height }))
}

/// Size of a text, plot, or picture region that lacks an explicit
/// `width`/`height` pair.
///
/// Prime writes `width` only for user-resized text and always records the
/// rendered `actualWidth`/`actualHeight`, so those fill the missing extent.
fn parse_rendered_region_size(region: Node<'_, '_>) -> Option<Size> {
    let extent = |explicit: &str, rendered: &str| {
        [explicit, rendered].into_iter().find_map(|name| {
            let value = attr_local(region, name)?.trim().parse::<f32>().ok()?;
            let points = value * POINTS_PER_DIP;
            (points.is_finite() && points > 0.0).then_some(points)
        })
    };
    let width = extent("width", "actualWidth")?;
    // Text grows with its content, so one line is a safe minimum height.
    let height = extent("height", "actualHeight").unwrap_or(16.0);
    Some(Size { width, height })
}

/// Parse a page geometry attribute expressed in Mathcad DIPs and return it in
/// document points. Missing attributes return `Ok(None)`.
fn parse_coordinate(node: Node<'_, '_>, attribute: &str) -> Result<Option<f32>, McdxError> {
    let Some(raw) = attr_local(node, attribute) else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(McdxError::Invalid(format!(
            "empty {attribute} coordinate on region"
        )));
    }
    let value: f32 = trimmed.parse().map_err(|_| {
        McdxError::Invalid(format!("invalid {attribute} coordinate '{raw}' on region"))
    })?;
    if !value.is_finite() {
        return Err(McdxError::Invalid(format!(
            "non-finite {attribute} coordinate '{raw}' on region"
        )));
    }
    let points = value * POINTS_PER_DIP;
    if !points.is_finite() {
        return Err(McdxError::Invalid(format!(
            "converted {attribute} coordinate '{raw}' on region is not finite"
        )));
    }
    Ok(Some(points))
}

#[allow(clippy::too_many_arguments)]
fn parse_text_content<R: Read + Seek>(
    text_node: Node<'_, '_>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
    position: Position,
    size: Option<Size>,
    region_id: Option<&str>,
    flags: &RegionFlags,
) -> Result<Vec<ParsedRegion>, McdxError> {
    let ParsedText {
        mut document,
        placeholders,
    } = parse_text_document_from_node(
        text_node,
        WORKSHEET_PART,
        parts,
        warnings,
        region_id,
        depth,
    )?;
    let mut nested_regions = Vec::new();
    for regions_child in text_node
        .children()
        .filter(|child| child.is_element() && local_name(*child) == "regions")
    {
        for nested in regions_child.children().filter(Node::is_element) {
            if local_name(nested) == "region" {
                nested_regions.push(nested);
            }
        }
    }
    let plain = rich_document_is_plain(&document);
    let has_inline_math = nested_regions
        .iter()
        .any(|region| direct_math_child(*region).is_some());
    let has_caret_math = nested_regions.iter().any(|region| {
        direct_math_child(*region).is_some() && attr_local(*region, "text-caret-position").is_some()
    });
    let embed_inline = has_inline_math && (!plain || has_caret_math);

    let mut items = Vec::new();
    let mut extra_regions = Vec::new();
    if !plain || embed_inline {
        struct InlineMath {
            offset: Option<usize>,
            id: u64,
            statement: Statement,
            display_only: bool,
            consumed: bool,
        }
        let mut embedded: Vec<InlineMath> = Vec::new();
        for nested in &nested_regions {
            if embed_inline && let Some(math_node) = direct_math_child(*nested) {
                let offset = attr_local(*nested, "text-caret-position")
                    .and_then(|raw| raw.trim().parse::<usize>().ok());
                match parse_math_region(math_node) {
                    Ok((statement, meta)) => {
                        let display_only =
                            meta.display_only || statement_contains_placeholder(&statement);
                        let id = worksheet.allocate_region_id().ok_or_else(|| {
                            McdxError::Invalid("too many regions in worksheet".to_string())
                        })?;
                        embedded.push(InlineMath {
                            offset,
                            id,
                            statement,
                            display_only,
                            consumed: false,
                        });
                    }
                    Err(McdxError::Unsupported { element }) if is_scriptable_control(&element) => {
                        push_warning(
                            warnings,
                            region_id,
                            McdxWarningKind::UnsupportedControl,
                            &element,
                            format!("scriptable control <{element}> in inline math was skipped"),
                        );
                    }
                    Err(error) => return Err(error),
                }
            } else {
                let mut nested_items = parse_region_node(
                    *nested,
                    worksheet,
                    parts,
                    warnings,
                    depth + 1,
                    Some(position),
                )?;
                extra_regions.append(&mut nested_items);
            }
        }
        let careted_count = embedded.iter().filter(|item| item.offset.is_some()).count();
        // Prime stores WPF `TextPointer` symbol offsets in `text-caret-position`
        // and leaves bare `<Run> </Run>` placeholders in the FlowDocument.
        // Match each caret to the placeholder with the same WPF pointer offset
        // so styled single-space runs elsewhere in the text cannot shift it.
        let mut used_placeholder = vec![false; placeholders.len()];
        let mut inserts: Vec<(usize, usize, u64, Statement, bool)> = Vec::new();
        let mut exact_matches = 0usize;
        for item in &mut embedded {
            let Some(offset) = item.offset else {
                continue;
            };
            let Some(placeholder_index) =
                placeholders
                    .iter()
                    .enumerate()
                    .position(|(placeholder_index, placeholder)| {
                        !used_placeholder[placeholder_index] && placeholder.pointer_offset == offset
                    })
            else {
                continue;
            };
            used_placeholder[placeholder_index] = true;
            exact_matches += 1;
            item.consumed = true;
            let placeholder = placeholders[placeholder_index];
            inserts.push((
                placeholder.paragraph,
                placeholder.char_offset,
                item.id,
                item.statement.clone(),
                item.display_only,
            ));
        }
        // Older fixtures sometimes record a plain character index rather than
        // a WPF symbol offset; when every caret and placeholder is accounted
        // for, pair them in document order as a fallback.
        if exact_matches == 0
            && careted_count > 0
            && careted_count == embedded.len()
            && placeholders.len() == careted_count
        {
            let mut carets: Vec<(usize, usize)> = embedded
                .iter()
                .enumerate()
                .filter_map(|(index, item)| item.offset.map(|offset| (offset, index)))
                .collect();
            carets.sort_by_key(|(offset, _)| *offset);
            let mut ordered: Vec<XamlPlaceholder> = placeholders.to_vec();
            ordered.sort_by_key(|placeholder| (placeholder.paragraph, placeholder.char_offset));
            for ((_, index), placeholder) in carets.into_iter().zip(ordered) {
                let item = &mut embedded[index];
                item.consumed = true;
                inserts.push((
                    placeholder.paragraph,
                    placeholder.char_offset,
                    item.id,
                    item.statement.clone(),
                    item.display_only,
                ));
            }
        }
        inserts.sort_by(|left, right| right.0.cmp(&left.0).then(right.1.cmp(&left.1)));
        for (paragraph, char_offset, id, statement, display_only) in inserts {
            insert_embedded_math_replacing_placeholder(
                &mut document,
                paragraph,
                char_offset,
                id,
                statement,
                display_only,
            );
        }
        for item in embedded {
            if !item.consumed {
                insert_embedded_math(
                    &mut document,
                    item.offset,
                    item.id,
                    item.statement,
                    item.display_only,
                );
            }
        }
        items.push(build_parsed_region(
            worksheet,
            flags,
            position,
            size,
            RegionKind::RichText(document),
        )?);
        items.extend(extra_regions);
    } else {
        items.push(build_parsed_region(
            worksheet,
            flags,
            position,
            size,
            RegionKind::Text(document.plain_text()),
        )?);
        for nested in nested_regions {
            let mut nested_items = parse_region_node(
                nested,
                worksheet,
                parts,
                warnings,
                depth + 1,
                Some(position),
            )?;
            items.append(&mut nested_items);
        }
    }
    Ok(items)
}

fn direct_math_child<'a, 'input>(region: Node<'a, 'input>) -> Option<Node<'a, 'input>> {
    region
        .children()
        .filter(Node::is_element)
        .find(|child| local_name(*child) == "math")
}

fn parse_text_document_from_node<R: Read + Seek>(
    text_node: Node<'_, '_>,
    part: &str,
    parts: &mut McdxParts<'_, R>,
    _warnings: &mut Vec<McdxWarning>,
    _region_id: Option<&str>,
    _depth: usize,
) -> Result<ParsedText, McdxError> {
    if let Some(item_idref) = attr_local(text_node, "item-idref")
        && !item_idref.trim().is_empty()
        && let Some(mut parsed) = parts.flow_document_rich(part, item_idref.trim())?
    {
        // Prime writes the look of the whole block to an empty `FlowDocument`
        // beside the packaged content, which cannot hold a background.
        if let Some(background) = text_node
            .children()
            .find(|child| child.is_element() && local_name(*child) == "FlowDocument")
            .and_then(|flow| attr_ci(flow, "Background"))
            .and_then(normalize_color)
        {
            parsed.document.background = Some(background);
        }
        return Ok(parsed);
    }
    let mut collector = XamlCollector::default();
    let ctx = XamlContext::default();
    for child in text_node.children() {
        if !child.is_element() {
            continue;
        }
        match local_name(child) {
            "regions" => {}
            name if is_xaml_block_element(name) => {
                parse_xaml_block(child, &mut collector, &ctx, 0, "text region")?;
            }
            _ => {
                parse_xaml_inline_element(child, &mut collector, &ctx, 0, "text region")?;
            }
        }
    }
    collector.flush();
    Ok(collector.finish())
}

fn parse_picture_content<R: Read + Seek>(
    picture_node: Node<'_, '_>,
    part: &str,
    parts: &mut McdxParts<'_, R>,
    region_size: Option<Size>,
) -> Result<Result<ImageContent, String>, McdxError> {
    let Some(format_node) = picture_node.children().find(Node::is_element) else {
        return Ok(Err("picture region has no image payload".to_string()));
    };
    let format_name = local_name(format_node);
    let format = match format_name.to_ascii_lowercase().as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        other => {
            return Ok(Err(format!(
                "unsupported picture format <{other}> was skipped"
            )));
        }
    };
    let Some(item_idref) = attr_local(format_node, "item-idref") else {
        return Ok(Err("picture payload is missing item-idref".to_string()));
    };
    let Some(bytes) = parts.picture_related_bytes(part, item_idref.trim())? else {
        return Ok(Err(format!(
            "picture relationship '{item_idref}' does not resolve to a package part"
        )));
    };
    if bytes.len() > crate::mcrab::MAX_IMAGE_BYTES {
        return Ok(Err(
            "picture payload exceeds the maximum embedded image size".to_string(),
        ));
    }
    let magic_ok = match format {
        ImageFormat::Png => bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        ImageFormat::Jpeg => bytes.starts_with(&[0xFF, 0xD8]),
    };
    if !magic_ok {
        return Ok(Err(
            "picture payload does not match its declared PNG/JPEG format".to_string(),
        ));
    }
    let display_width = attr_ci(format_node, "display-width")
        .and_then(|raw| raw.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| value * POINTS_PER_DIP)
        .or_else(|| region_size.map(|size| size.width))
        .unwrap_or_else(|| image_natural_dimensions(&bytes, format).0);
    let display_height = attr_ci(format_node, "display-height")
        .and_then(|raw| raw.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| value * POINTS_PER_DIP)
        .or_else(|| region_size.map(|size| size.height))
        .unwrap_or_else(|| image_natural_dimensions(&bytes, format).1);
    let display_width = display_width.clamp(1.0, crate::mcrab::MAX_IMAGE_DISPLAY_PT);
    let display_height = display_height.clamp(1.0, crate::mcrab::MAX_IMAGE_DISPLAY_PT);
    Ok(Ok(ImageContent {
        source: ImageSource::Embedded {
            format,
            base64: base64_encode(&bytes),
        },
        display_width,
        display_height,
        preserve_aspect_ratio: true,
    }))
}

fn image_natural_dimensions(bytes: &[u8], format: ImageFormat) -> (f32, f32) {
    if format == ImageFormat::Png
        && bytes.len() >= 24
        && let Some(width) = bytes
            .get(16..20)
            .map(|chunk| u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        && let Some(height) = bytes
            .get(20..24)
            .map(|chunk| u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        && width > 0
        && height > 0
    {
        return (
            (width as f32 * 0.75).max(1.0),
            (height as f32 * 0.75).max(1.0),
        );
    }
    (100.0, 100.0)
}

fn parse_reference_content(
    reference_node: Node<'_, '_>,
) -> Result<Result<IncludeWorksheet, String>, McdxError> {
    let Some(href) = attr_local(reference_node, "href") else {
        return Ok(Err("reference region has no href attribute".to_string()));
    };
    let trimmed = href.trim().replace('\\', "/");
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || (trimmed.len() >= 2
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':')
        || trimmed.chars().any(char::is_control)
        || trimmed.len() > crate::mcrab::MAX_RELATIVE_PATH_LEN
    {
        return Ok(Err(format!(
            "include reference '{href}' is not a safe relative path"
        )));
    }
    let mut segments: Vec<String> = Vec::new();
    for segment in trimmed.split('/') {
        match segment {
            "" | "." => continue,
            ".." => {
                return Ok(Err(format!(
                    "include reference '{href}' contains a traversal component"
                )));
            }
            other => segments.push(other.to_string()),
        }
    }
    if segments.is_empty() {
        return Ok(Err("include reference path is empty".to_string()));
    }
    let last = segments.last_mut().expect("non-empty path");
    let lower = last.to_ascii_lowercase();
    if !lower.ends_with(".mcrab") {
        if let Some(dot) = last.rfind('.') {
            last.truncate(dot);
        }
        last.push_str(".mcrab");
    }
    let path = segments.join("/");
    Ok(Ok(IncludeWorksheet { path, copy: None }))
}

fn parse_spec_table_content(
    node: Node<'_, '_>,
    depth: usize,
) -> Result<Result<TableData, String>, McdxError> {
    let math_nodes: Vec<Node<'_, '_>> = node
        .children()
        .filter(|child| child.is_element() && local_name(*child) == "math")
        .collect();
    if math_nodes.is_empty() {
        return Ok(Err("spec-table has no column math regions".to_string()));
    }
    let mut names = Vec::new();
    let mut units: Vec<Option<String>> = Vec::new();
    let mut columns_values: Vec<Vec<f64>> = Vec::new();
    for math_node in math_nodes {
        let (statement, _) = match parse_math_region(math_node) {
            Ok(parsed) => parsed,
            Err(McdxError::Unsupported { element }) if is_scriptable_control(&element) => {
                return Ok(Err(format!(
                    "scriptable control <{element}> in spec-table column"
                )));
            }
            Err(error) => return Err(error),
        };
        let Statement::Define { name, expr } = statement else {
            return Ok(Err("spec-table column is not a definition".to_string()));
        };
        if !mathcrab_core::is_valid_identifier(&name) {
            return Ok(Err(format!(
                "spec-table column name '{name}' is not a valid identifier"
            )));
        }
        if names.iter().any(|existing: &String| existing == &name) {
            return Ok(Err(format!("duplicate spec-table column name '{name}'")));
        }
        let Some((matrix, scale)) = split_scaled_table_column(&expr) else {
            return Ok(Err(format!(
                "spec-table column '{name}' does not contain a numeric column vector"
            )));
        };
        let mut values = match evaluate_numeric_column(matrix) {
            Some(values) => values,
            None => {
                return Ok(Err(format!(
                    "spec-table column '{name}' has non-numeric cells"
                )));
            }
        };
        let column_unit = apply_table_column_scale(scale, &mut values);
        if values.len() > crate::mcrab::MAX_TABLE_ROWS {
            return Ok(Err(format!(
                "spec-table column '{name}' exceeds the maximum row count"
            )));
        }
        names.push(name);
        units.push(column_unit);
        columns_values.push(values);
    }
    if names.len() > crate::mcrab::MAX_TABLE_COLUMNS {
        return Ok(Err("spec-table exceeds maximum column count".to_string()));
    }
    let row_count = columns_values.first().map_or(0, Vec::len);
    if columns_values
        .iter()
        .any(|values| values.len() != row_count)
    {
        return Ok(Err(
            "spec-table columns have differing row counts".to_string()
        ));
    }
    if row_count.saturating_mul(names.len()) > crate::mcrab::MAX_TABLE_CELLS {
        return Ok(Err("spec-table exceeds maximum cell count".to_string()));
    }
    let columns = names
        .into_iter()
        .zip(units)
        .map(|(name, unit)| TableColumn { name, unit })
        .collect();
    let mut rows = Vec::with_capacity(row_count);
    for row_index in 0..row_count {
        let mut row = Vec::with_capacity(columns_values.len());
        for values in &columns_values {
            row.push(values[row_index]);
        }
        rows.push(row);
    }
    let _ = depth;
    Ok(Ok(TableData { columns, rows }))
}

/// Split a spec-table column value into its column matrix and optional scale.
///
/// Prime serializes each column as `scale(matrix, unit)` (or just the matrix
/// when the unit slot is an empty placeholder).
fn split_scaled_table_column(expr: &Expr) -> Option<(&Expr, Option<&Expr>)> {
    match expr {
        Expr::Matrix { .. } | Expr::Vector(_) => Some((expr, None)),
        Expr::Binary {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => match (lhs.as_ref(), rhs.as_ref()) {
            (matrix @ (Expr::Matrix { .. } | Expr::Vector(_)), scale) => {
                Some((matrix, Some(scale)))
            }
            (scale, matrix @ (Expr::Matrix { .. } | Expr::Vector(_))) => {
                Some((matrix, Some(scale)))
            }
            _ => {
                let matrix = find_matrix_expression(expr)?;
                Some((matrix, None))
            }
        },
        Expr::Neg(inner) => split_scaled_table_column(inner),
        _ => {
            let matrix = find_matrix_expression(expr)?;
            Some((matrix, None))
        }
    }
}

fn apply_table_column_scale(scale: Option<&Expr>, values: &mut [f64]) -> Option<String> {
    let scale = scale?;
    if let Expr::Ident(unit) = scale {
        let unit = NameLabel::base(unit);
        if lookup_unit_info(unit).is_some() {
            return Some(unit.to_string());
        }
    }
    let env = mathcrab_core::Environment::new();
    match env.eval(scale) {
        Ok(mathcrab_core::Value::Number(mathcrab_core::Number::Real(factor)))
            if factor.is_finite() =>
        {
            for value in values {
                *value *= factor;
            }
            None
        }
        Ok(mathcrab_core::Value::Quantity(quantity)) => {
            let factor = quantity.value.re();
            if factor.is_finite() && quantity.value.im() == 0.0 {
                for value in values {
                    *value *= factor;
                }
            }
            None
        }
        _ => None,
    }
}

fn find_matrix_expression(expr: &Expr) -> Option<&Expr> {
    match expr {
        Expr::Matrix { .. } | Expr::Vector(_) => Some(expr),
        Expr::Binary {
            op: BinOp::Mul,
            lhs,
            rhs,
        } => find_matrix_expression(lhs).or_else(|| find_matrix_expression(rhs)),
        Expr::Neg(inner) => find_matrix_expression(inner),
        _ => None,
    }
}

fn evaluate_numeric_column(expr: &Expr) -> Option<Vec<f64>> {
    let env = mathcrab_core::Environment::new();
    let value = env.eval(expr).ok()?;
    let items = match value {
        mathcrab_core::Value::Vector(items) => items,
        mathcrab_core::Value::Matrix(matrix) => {
            if matrix.cols != 1 && matrix.rows != 1 {
                return None;
            }
            matrix.data
        }
        _ => return None,
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let number = match item {
            mathcrab_core::Value::Number(mathcrab_core::Number::Real(value)) => value,
            mathcrab_core::Value::Number(_) => return None,
            mathcrab_core::Value::Quantity(quantity) => {
                if quantity.value.im() != 0.0 {
                    return None;
                }
                quantity.value.re()
            }
            _ => return None,
        };
        if !number.is_finite() {
            return None;
        }
        out.push(number);
    }
    Some(out)
}

/// Height of the title bar of an area in Prime.
const PRIME_AREA_HEADER_PT: f32 = 13.87 * POINTS_PER_DIP;

/// Where the content of an area starts in Mathcrab, below its title bar.
const AREA_BODY_TOP_PT: f32 = 24.0;

/// Room below the content of an area in Mathcrab.
const AREA_BOTTOM_PADDING_PT: f32 = 8.0;

/// Height of a closed area in Mathcrab: its title bar.
const CLOSED_AREA_PT: f32 = 22.0;

#[allow(clippy::too_many_arguments)]
fn parse_area_content<R: Read + Seek>(
    area_node: Node<'_, '_>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
    parent_position: Position,
    _region_id: Option<&str>,
    legacy_open_minimized_area: bool,
) -> Result<Area, McdxError> {
    if depth > MAX_REGION_DEPTH {
        return Err(McdxError::Invalid("region nesting is too deep".to_string()));
    }
    let collapsed =
        !legacy_open_minimized_area && parse_bool_ci(area_node, "IsCollapsed").unwrap_or(false);
    let show_border = parse_bool_ci(area_node, "IsBorderVisible").unwrap_or(true);
    let height = attr_ci(area_node, "AreaHeight")
        .and_then(|raw| raw.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map_or(0.0, |value| value * POINTS_PER_DIP + PRIME_AREA_HEADER_PT);
    let mut locked = false;
    let mut protection_hash = None;
    if let Some(protection) = find_child_local(area_node, "ProtectionData") {
        if let Some(password) = attr_ci(protection, "Password")
            && !password.trim().is_empty()
        {
            locked = true;
            if password.len() <= crate::mcrab::MAX_PROTECTION_HASH_LEN
                && !password.chars().any(char::is_control)
            {
                protection_hash = Some(password.to_string());
            }
        }
        if let Some(level) = attr_ci(protection, "ProtectionLevel")
            && !level.trim().eq_ignore_ascii_case("None")
            && !level.trim().is_empty()
        {
            locked = true;
        }
    }

    let mut content_bottom = 0.0_f32;
    let mut children = Vec::new();
    if let Some(regions) = find_child_local(area_node, "regions") {
        for child in regions.children().filter(Node::is_element) {
            if local_name(child) != "region" {
                continue;
            }
            let mut parsed = parse_region_node(
                child,
                worksheet,
                parts,
                warnings,
                depth + 1,
                Some(parent_position),
            )?;
            for item in &parsed {
                content_bottom = content_bottom.max(item.region.pos.y + item.shown_height);
            }
            children.extend(parsed.drain(..).map(|item| item.region));
            if children.len() > crate::mcrab::MAX_CONTAINER_CHILDREN {
                return Err(McdxError::Invalid(format!(
                    "area child count exceeds maximum {}",
                    crate::mcrab::MAX_CONTAINER_CHILDREN
                )));
            }
        }
    }
    // Prime measures from below the title bar of the area.
    for child in &mut children {
        child.pos.y += AREA_BODY_TOP_PT;
    }
    let height = height.max(AREA_BODY_TOP_PT + content_bottom + AREA_BOTTOM_PADDING_PT);
    Ok(Area {
        collapsed,
        show_border,
        height,
        locked,
        protection_hash,
        children,
    })
}

fn parse_solveblock_content<R: Read + Seek>(
    solveblock_node: Node<'_, '_>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    depth: usize,
    parent_position: Position,
    region_id: Option<&str>,
) -> Result<SolveBlock, McdxError> {
    if depth > MAX_REGION_DEPTH {
        return Err(McdxError::Invalid("region nesting is too deep".to_string()));
    }
    let mut children = Vec::new();
    if let Some(regions) = find_child_local(solveblock_node, "regions") {
        for child in regions.children().filter(Node::is_element) {
            if local_name(child) != "region" {
                continue;
            }
            let role_attr = attr_local(child, "solve-block-category").map(str::trim);
            let explicit_role = match role_attr {
                Some("guess-value") => Some(SolveBlockRole::Guess),
                Some("constraint") => Some(SolveBlockRole::Constraint),
                Some("solver") => Some(SolveBlockRole::Solver),
                _ => None,
            };
            let explicitly_disabled = parse_calc_disabled_attr(child).is_some()
                || child
                    .children()
                    .filter(Node::is_element)
                    .any(|content| parse_calc_disabled_attr(content).is_some());
            let mut parsed = parse_region_node(
                child,
                worksheet,
                parts,
                warnings,
                depth + 1,
                Some(parent_position),
            )?;
            for mut item in parsed.drain(..) {
                let role = explicit_role.unwrap_or_else(|| match &item.region.kind {
                    RegionKind::Math(Statement::Evaluate(Expr::Call { name, .. })) => {
                        match NameLabel::base(name).to_ascii_lowercase().as_str() {
                            "find" | "minimize" | "maximize" | "minerr" | "odesolve"
                            | "pdesolve" => SolveBlockRole::Solver,
                            _ => SolveBlockRole::Constraint,
                        }
                    }
                    RegionKind::Math(Statement::Define {
                        expr: Expr::Call { name, .. },
                        ..
                    })
                    | RegionKind::Math(Statement::GlobalDefine {
                        expr: Expr::Call { name, .. },
                        ..
                    }) if matches!(
                        NameLabel::base(name).to_ascii_lowercase().as_str(),
                        "find" | "minimize" | "maximize" | "minerr" | "odesolve" | "pdesolve"
                    ) =>
                    {
                        SolveBlockRole::Solver
                    }
                    RegionKind::Math(
                        Statement::DefineDestructure {
                            expr: Expr::Call { name, .. },
                            ..
                        }
                        | Statement::GlobalDefineDestructure {
                            expr: Expr::Call { name, .. },
                            ..
                        },
                    ) if matches!(
                        NameLabel::base(name).to_ascii_lowercase().as_str(),
                        "find" | "minimize" | "maximize" | "minerr" | "odesolve" | "pdesolve"
                    ) =>
                    {
                        SolveBlockRole::Solver
                    }
                    RegionKind::Math(Statement::DefineFunction {
                        body: Expr::Call { name, .. },
                        ..
                    }) if matches!(
                        NameLabel::base(name).to_ascii_lowercase().as_str(),
                        "find" | "minimize" | "maximize" | "minerr" | "odesolve" | "pdesolve"
                    ) =>
                    {
                        SolveBlockRole::Solver
                    }
                    RegionKind::Math(
                        Statement::Define { .. }
                        | Statement::GlobalDefine { .. }
                        | Statement::DefineElements { .. }
                        | Statement::DefineDestructure { .. }
                        | Statement::GlobalDefineDestructure { .. }
                        | Statement::DefineFunction { .. },
                    ) => SolveBlockRole::Guess,
                    _ => SolveBlockRole::Constraint,
                });
                // Bare constraint equations and bare solver calls inside a solve
                // block are represented as math-region expressions without
                // `<ml:eval>`, which the generic importer flags display-only.
                // They participate in solving unless calc was explicitly disabled.
                if !explicitly_disabled
                    && let RegionKind::Math(statement) = &item.region.kind
                    && !statement_contains_placeholder(statement)
                {
                    item.region.disable_calc = false;
                }
                children.push(SolveBlockChild {
                    role,
                    region: item.region,
                });
                if children.len() > crate::mcrab::MAX_CONTAINER_CHILDREN {
                    return Err(McdxError::Invalid(format!(
                        "solve block child count exceeds maximum {}",
                        crate::mcrab::MAX_CONTAINER_CHILDREN
                    )));
                }
            }
        }
    }
    let _ = region_id;
    Ok(SolveBlock { children })
}

// ---------------------------------------------------------------------------
// worksheet50 plot regions
// ---------------------------------------------------------------------------

fn parse_plot_dimensions(plot_node: Node<'_, '_>) -> Option<Size> {
    let convert = |node: Node<'_, '_>, attr: &str| -> Option<f32> {
        let raw = attr_ci(node, attr)?.trim().parse::<f32>().ok()?;
        if raw.is_finite() && raw > 0.0 {
            let points = raw * POINTS_PER_DIP;
            (points.is_finite() && points > 0.0).then_some(points)
        } else {
            None
        }
    };
    if let (Some(width), Some(height)) = (convert(plot_node, "width"), convert(plot_node, "height"))
    {
        return Some(Size { width, height });
    }
    if let Some(kind_node) = plot_node.children().find(|child| {
        child.is_element()
            && matches!(
                local_name(*child),
                "xyPlot" | "polarPlot" | "contourPlot" | "plot3D"
            )
    }) && let Some(graph_size) = find_child_local(kind_node, "graph-size")
        && let (Some(width), Some(height)) =
            (convert(graph_size, "width"), convert(graph_size, "height"))
    {
        return Some(Size { width, height });
    }
    None
}

struct ParsedPlotAxis {
    spec: AxisSpec,
    equations: Vec<Option<String>>,
    grid_lines: Option<bool>,
    grid_color: Option<PlotColor>,
    markers: Vec<MarkerSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DomainAxisRole {
    X,
    Y,
}

fn parse_plot_content<R: Read + Seek>(
    plot_node: Node<'_, '_>,
    _worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    region_id: Option<&str>,
    _region_size: Option<Size>,
    depth: usize,
) -> Result<Option<PlotRegion>, McdxError> {
    let kind_node = plot_node.children().find(|child| {
        child.is_element()
            && matches!(
                local_name(*child),
                "xyPlot" | "polarPlot" | "contourPlot" | "plot3D"
            )
    });
    let Some(kind_node) = kind_node else {
        return Err(McdxError::Invalid(
            "plot region has no xyPlot/polarPlot/contourPlot/plot3D content".to_string(),
        ));
    };
    let show_axis_expressions = parse_bool_attr(plot_node, "show-axis-expressions").unwrap_or(true);
    let title = parse_plot_title(kind_node, parts, warnings, region_id, depth)?;
    let legend = parse_plot_legend(kind_node);

    match local_name(kind_node) {
        "xyPlot" => {
            let mut region = PlotRegion::xy();
            region.show_axis_expressions = show_axis_expressions;
            region.equal_scale = parse_bool_attr(kind_node, "equal-scale").unwrap_or(false);
            region.plot.title = title.unwrap_or_default();
            let mut axis_expressions = PlotAxisExpressions::default();
            let x_axes = parse_xy_axes(kind_node, "xAxis", depth)?;
            let y_axes = parse_xy_axes(kind_node, "yAxis", depth)?;
            if !x_axes.is_empty() {
                region.plot.x_axes = x_axes.iter().map(|axis| axis.spec.clone()).collect();
            }
            if !y_axes.is_empty() {
                region.plot.y_axes = y_axes.iter().map(|axis| axis.spec.clone()).collect();
            }
            let primary_x = x_axes.first();
            let primary_y = y_axes.first();
            if let Some(axis) = primary_x {
                apply_axis_expression_overrides(
                    &mut axis_expressions,
                    DomainAxisRole::X,
                    &axis.equations,
                );
                // Equations on an axis are trace arguments, not axis-domain
                // overrides; domain expressions are handled below.
            }
            apply_domain_expression_overrides(
                &mut axis_expressions,
                DomainAxisRole::X,
                kind_node,
                "xAxis",
            )?;
            apply_domain_expression_overrides(
                &mut axis_expressions,
                DomainAxisRole::Y,
                kind_node,
                "yAxis",
            )?;
            region.axis_expressions = axis_expressions;
            let styles = parse_plot_trace_styles(kind_node, PlotKind::Xy)?;
            let x_equations = primary_x
                .map(|axis| axis.equations.as_slice())
                .unwrap_or(&[]);
            let y_equations = primary_y
                .map(|axis| axis.equations.as_slice())
                .unwrap_or(&[]);
            let trace_count = styles.len().max(x_equations.len()).max(y_equations.len());
            for index in 0..trace_count {
                let style = styles
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| TraceStyleInfo::default_for(index));
                let y_expr = y_equations.get(index).cloned().flatten();
                let x_source = x_equations.get(index).cloned().flatten();
                let x_expr = x_source.filter(|source| {
                    let trimmed = source.trim();
                    !trimmed.is_empty() && trimmed != "x"
                });
                if y_expr.is_none() && x_expr.is_none() {
                    continue;
                }
                region.plot.traces.push(TraceSpec {
                    name: style.name.clone(),
                    x_expr,
                    y_expr,
                    r_expr: None,
                    theta_expr: None,
                    style: style.style,
                    line_style: style.line_style,
                    thickness: style.thickness,
                    symbol: style.symbol,
                    points: style.points,
                    symbol_size: style.symbol_size,
                    color: style.color.unwrap_or_else(|| PlotColor::palette(index)),
                    x_axis: 0,
                    y_axis: 0,
                    parameter: None,
                    domain: Default::default(),
                    data_expr: None,
                });
            }
            region.plot.gridlines = build_grid_spec(primary_x, primary_y);
            region.plot.markers = combine_markers(primary_x, primary_y);
            region.plot.legend = legend;
            Ok(Some(region))
        }
        "polarPlot" => {
            let mut region = PlotRegion::polar();
            region.show_axis_expressions = show_axis_expressions;
            region.plot.title = title.unwrap_or_default();
            let mut axis_expressions = PlotAxisExpressions::default();
            let angular_axes = parse_xy_axes(kind_node, "angularAxis", depth)?;
            let radial_axes = parse_xy_axes(kind_node, "radialAxis", depth)?;
            if !angular_axes.is_empty() {
                region.plot.x_axes = angular_axes.iter().map(|axis| axis.spec.clone()).collect();
            }
            if !radial_axes.is_empty() {
                region.plot.y_axes = radial_axes.iter().map(|axis| axis.spec.clone()).collect();
            }
            let primary_angular = angular_axes.first();
            let primary_radial = radial_axes.first();
            apply_domain_expression_overrides(
                &mut axis_expressions,
                DomainAxisRole::X,
                kind_node,
                "angularAxis",
            )?;
            apply_domain_expression_overrides(
                &mut axis_expressions,
                DomainAxisRole::Y,
                kind_node,
                "radialAxis",
            )?;
            region.axis_expressions = axis_expressions;
            let styles = parse_plot_trace_styles(kind_node, PlotKind::Polar)?;
            let r_equations = primary_radial
                .map(|axis| axis.equations.as_slice())
                .unwrap_or(&[]);
            let theta_equations = primary_angular
                .map(|axis| axis.equations.as_slice())
                .unwrap_or(&[]);
            let trace_count = styles
                .len()
                .max(r_equations.len())
                .max(theta_equations.len());
            for index in 0..trace_count {
                let style = styles
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| TraceStyleInfo::default_for(index));
                let r_expr = r_equations.get(index).cloned().flatten();
                let theta_source = theta_equations.get(index).cloned().flatten();
                let theta_expr = theta_source.filter(|source| {
                    let trimmed = source.trim();
                    !trimmed.is_empty() && trimmed != "theta" && trimmed != "θ"
                });
                if r_expr.is_none() && theta_expr.is_none() {
                    continue;
                }
                region.plot.traces.push(TraceSpec {
                    name: style.name.clone(),
                    x_expr: None,
                    y_expr: None,
                    r_expr,
                    theta_expr,
                    style: style.style,
                    line_style: style.line_style,
                    thickness: style.thickness,
                    symbol: style.symbol,
                    points: style.points,
                    symbol_size: style.symbol_size,
                    color: style.color.unwrap_or_else(|| PlotColor::palette(index)),
                    x_axis: 0,
                    y_axis: 0,
                    parameter: None,
                    domain: Default::default(),
                    data_expr: None,
                });
            }
            region.plot.gridlines = build_grid_spec(primary_angular, primary_radial);
            region.plot.markers = combine_markers(primary_angular, primary_radial);
            region.plot.legend = legend;
            Ok(Some(region))
        }
        "contourPlot" | "plot3D" => {
            let is_contour = local_name(kind_node) == "contourPlot";
            let mut region = if is_contour {
                PlotRegion::contour()
            } else {
                PlotRegion::plot3d()
            };
            region.show_axis_expressions = show_axis_expressions;
            region.equal_scale = parse_bool_attr(kind_node, "equal-scale").unwrap_or(false);
            region.plot.title = title.unwrap_or_default();
            let mut axis_expressions = PlotAxisExpressions::default();
            let x_axes = parse_xy_axes(kind_node, "xAxis", depth)?;
            let y_axes = parse_xy_axes(kind_node, "yAxis", depth)?;
            if !x_axes.is_empty() {
                region.plot.x_axes = x_axes.iter().map(|axis| axis.spec.clone()).collect();
            }
            if !y_axes.is_empty() {
                region.plot.y_axes = y_axes.iter().map(|axis| axis.spec.clone()).collect();
            }
            apply_domain_expression_overrides(
                &mut axis_expressions,
                DomainAxisRole::X,
                kind_node,
                "xAxis",
            )?;
            apply_domain_expression_overrides(
                &mut axis_expressions,
                DomainAxisRole::Y,
                kind_node,
                "yAxis",
            )?;
            region.axis_expressions = axis_expressions;
            let styles = parse_plot_trace_styles(
                kind_node,
                if is_contour {
                    PlotKind::Contour
                } else {
                    PlotKind::Plot3D
                },
            )?;
            let mut equations = Vec::new();
            if let Some(plot_equations) = find_child_local(kind_node, "plotEquations") {
                for equation in plot_equations
                    .children()
                    .filter(|child| child.is_element() && local_name(*child) == "plotEquation")
                {
                    if let Some(math_node) = equation
                        .children()
                        .find(|child| child.is_element() && local_name(*child) == "math")
                    {
                        equations.push(parse_plot_math_source(math_node, depth)?);
                    }
                }
            }
            if is_contour {
                if let Some(equation) = find_child_local(kind_node, "plotEquation")
                    && let Some(math_node) = equation
                        .children()
                        .find(|child| child.is_element() && local_name(*child) == "math")
                {
                    equations.push(parse_plot_math_source(math_node, depth)?);
                }
                if let Some(contour_node) = find_child_local(kind_node, "contour")
                    && let Some(contour) = region.plot.contour.as_mut()
                {
                    if let Some(label_attr) = attr_local(contour_node, "show-lables")
                        .or_else(|| attr_local(contour_node, "show-labels"))
                    {
                        contour.show_labels = label_attr.eq_ignore_ascii_case("true");
                    }
                    if let Some(scheme) = attr_local(contour_node, "color-scheme") {
                        contour.colormap = parse_plot_colormap_name(scheme);
                    }
                }
            } else if let Some(camera) = find_child_local(kind_node, "CameraType") {
                let camera = element_text(camera);
                if camera.trim().eq_ignore_ascii_case("orthographic")
                    && let Some(plot3d) = region.plot.plot3d.as_mut()
                {
                    plot3d.projection = mathcrab_plot::Projection::Orthographic;
                }
            }
            let count = styles.len().max(equations.len());
            for index in 0..count {
                let style = styles
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| TraceStyleInfo::default_for(index));
                let Some(Some(expression)) = equations.get(index).cloned() else {
                    continue;
                };
                region.plot.traces.push(TraceSpec {
                    name: style.name.clone(),
                    x_expr: None,
                    y_expr: None,
                    r_expr: None,
                    theta_expr: None,
                    style: style.style,
                    line_style: style.line_style,
                    thickness: style.thickness,
                    symbol: style.symbol,
                    points: style.points,
                    symbol_size: style.symbol_size,
                    color: style.color.unwrap_or_else(|| PlotColor::palette(index)),
                    x_axis: 0,
                    y_axis: 0,
                    parameter: None,
                    domain: Default::default(),
                    data_expr: Some(expression),
                });
            }
            region.plot.gridlines = build_grid_spec(x_axes.first(), y_axes.first());
            region.plot.markers = combine_markers(x_axes.first(), y_axes.first());
            region.plot.legend = legend;
            Ok(Some(region))
        }
        _ => Ok(None),
    }
}

fn apply_axis_expression_overrides(
    _axis_expressions: &mut PlotAxisExpressions,
    _role: DomainAxisRole,
    _equations: &[Option<String>],
) {
}

fn apply_domain_expression_overrides(
    axis_expressions: &mut PlotAxisExpressions,
    role: DomainAxisRole,
    plot_kind_node: Node<'_, '_>,
    axis_name: &str,
) -> Result<(), McdxError> {
    let Some(axes_node) = find_child_local(plot_kind_node, "axes") else {
        return Ok(());
    };
    let Some(axis_node) = axes_node
        .children()
        .find(|child| child.is_element() && local_name(*child) == axis_name)
    else {
        return Ok(());
    };
    let Some(domain_node) = axis_node.children().find(|child| {
        child.is_element()
            && matches!(
                local_name(*child),
                "xyDomain" | "angularDomain" | "radialDomain" | "zDomain"
            )
    }) else {
        return Ok(());
    };
    for (child_name, target) in match role {
        DomainAxisRole::X => [
            ("startValue", &mut axis_expressions.x_min),
            ("endValue", &mut axis_expressions.x_max),
            ("secondTickValue", &mut axis_expressions.x_tick_step),
        ],
        DomainAxisRole::Y => [
            ("startValue", &mut axis_expressions.y_min),
            ("endValue", &mut axis_expressions.y_max),
            ("secondTickValue", &mut axis_expressions.y_tick_step),
        ],
    } {
        let Some(value_node) = find_child_local(domain_node, child_name) else {
            continue;
        };
        if let Some(source) = parse_plot_value_source(value_node, 1)?
            && !is_numeric_literal_source(&source)
        {
            *target = Some(source);
        }
    }
    Ok(())
}

fn parse_plot_value_source(
    value_node: Node<'_, '_>,
    depth: usize,
) -> Result<Option<String>, McdxError> {
    let Some(inner) = value_node.children().find(Node::is_element) else {
        return Ok(None);
    };
    if local_name(inner) == "placeholder" {
        return Ok(None);
    }
    let expr = parse_expr(inner, depth + 1)?;
    Ok(Some(expr_to_source(&expr)))
}

fn is_numeric_literal_source(source: &str) -> bool {
    source.trim().parse::<f64>().is_ok()
}

fn parse_xy_axes(
    plot_kind_node: Node<'_, '_>,
    axis_name: &str,
    depth: usize,
) -> Result<Vec<ParsedPlotAxis>, McdxError> {
    let Some(axes_node) = find_child_local(plot_kind_node, "axes") else {
        return Ok(Vec::new());
    };
    let mut axis_nodes: Vec<Node<'_, '_>> = axes_node
        .children()
        .filter(|child| child.is_element() && local_name(*child) == axis_name)
        .collect();
    axis_nodes.sort_by_key(|node| {
        attr_local(*node, "rank")
            .and_then(|raw| raw.trim().parse::<u32>().ok())
            .unwrap_or(1)
    });
    let mut axes = Vec::new();
    for node in axis_nodes {
        axes.push(parse_plot_axis(node, depth)?);
        if axes.len() >= crate::mcrab::MAX_PLOT_AXES {
            break;
        }
    }
    Ok(axes)
}

fn parse_plot_axis(node: Node<'_, '_>, depth: usize) -> Result<ParsedPlotAxis, McdxError> {
    let mut spec = AxisSpec::new();
    if let Some(axis_line) = find_child_local(node, "axisLine")
        && let Some(position) = attr_local(axis_line, "position")
    {
        spec.axis_style = if position.trim().eq_ignore_ascii_case("origin") {
            mathcrab_plot::AxisStyle::Crossed
        } else {
            mathcrab_plot::AxisStyle::Boxed
        };
    }
    if let Some(axis_label) = find_child_local(node, "axisLabel") {
        if let Some(title_node) = find_child_local(axis_label, "title") {
            if let Some(text) = plot_title_text(title_node)? {
                let text = text.trim();
                if !text.is_empty() {
                    spec.label = Some(text.to_string());
                }
            }
        } else {
            let text = element_text(axis_label);
            let text = text.trim();
            if !text.is_empty() {
                spec.label = Some(text.to_string());
            }
        }
    }
    if let Some(domain_node) = node.children().find(|child| {
        child.is_element()
            && matches!(
                local_name(*child),
                "xyDomain" | "angularDomain" | "radialDomain" | "zDomain"
            )
    }) {
        if let Some(scale) = attr_local(domain_node, "scale-type") {
            spec.scale = if scale.trim().eq_ignore_ascii_case("logarithmic") {
                AxisScale::Log10
            } else {
                AxisScale::Linear
            };
        }
        for (child_name, slot) in [
            ("startValue", 0u8),
            ("endValue", 1u8),
            ("secondTickValue", 2u8),
        ] {
            let Some(value_node) = find_child_local(domain_node, child_name) else {
                continue;
            };
            if let Some(number) = parse_plot_numeric_value(value_node, depth)? {
                match slot {
                    0 => spec.min = Some(number),
                    1 => spec.max = Some(number),
                    _ => {
                        if number > 0.0 {
                            spec.tick_step = Some(number);
                        }
                    }
                }
            }
        }
    }
    if spec.min.is_none()
        && let Some(value) = parse_f64_attr(node, "start")
    {
        spec.min = Some(value);
    }
    if spec.max.is_none()
        && let Some(value) = parse_f64_attr(node, "end")
    {
        spec.max = Some(value);
    }
    if spec.scale == AxisScale::Log10
        && let Some(min) = spec.min
        && min <= 0.0
    {
        spec.min = None;
    }

    let equations = parse_plot_equations(node, depth)?;
    let mut grid_lines = None;
    let mut grid_color = None;
    if let Some(axis_grid) = find_child_local(node, "axisGrid") {
        // Mathcad leaves the attribute out for everything that is hidden.
        let shown = |name| {
            find_child_local(axis_grid, name)
                .map(|child| parse_bool_attr(child, "display").unwrap_or(false))
        };
        grid_lines = shown("gridLines");
        grid_color = find_child_local(axis_grid, "gridLines")
            .and_then(|lines| attr_local(lines, "color"))
            .and_then(parse_plot_color);
        spec.show_ticks = shown("tickMarks").unwrap_or(true);
        spec.show_tick_values = shown("gridLabels").unwrap_or(true);
    }
    if let Some(number_format) = find_child_local(node, "numberFormat") {
        let mut format = ResultFormat::default();
        apply_result_format_node(number_format, &mut format);
        spec.tick_format = match format.number_style {
            NumberStyle::Decimal => TickFormat::Decimal,
            NumberStyle::Scientific => TickFormat::Scientific,
            NumberStyle::Engineering => TickFormat::Engineering,
            _ => TickFormat::Automatic,
        };
        if spec.tick_format != TickFormat::Automatic && format.show_trailing_zeros {
            spec.tick_decimals = Some(format.precision.min(MAX_TICK_DECIMALS));
        }
    }
    let mut markers = Vec::new();
    if let Some(markers_node) = find_child_local(node, "markers") {
        for marker_node in markers_node
            .children()
            .filter(|child| child.is_element() && local_name(*child) == "marker")
        {
            if parse_bool_attr(marker_node, "display") == Some(false) {
                continue;
            }
            let value = parse_f64_attr(marker_node, "value").or_else(|| {
                find_child_local(marker_node, "real")
                    .and_then(|real| element_text(real).trim().parse::<f64>().ok())
            });
            let Some(value) = value.filter(|value| value.is_finite()) else {
                continue;
            };
            let orientation = if local_name(node) == "xAxis" || local_name(node) == "angularAxis" {
                MarkerOrientation::Vertical
            } else {
                MarkerOrientation::Horizontal
            };
            let color = attr_local(marker_node, "color")
                .and_then(parse_plot_color)
                .unwrap_or(PlotColor::DARK_GRAY);
            let line_style = attr_local(marker_node, "line-style")
                .map(parse_plot_line_style)
                .unwrap_or(PlotLineStyle::Dashed);
            let thickness = parse_f64_attr(marker_node, "line-weight")
                .filter(|value| *value >= 0.25)
                .unwrap_or(1.0);
            let mut marker = if orientation == MarkerOrientation::Vertical {
                MarkerSpec::vertical(value)
            } else {
                MarkerSpec::horizontal(value)
            };
            marker.color = color;
            marker.line_style = line_style;
            marker.thickness = thickness;
            markers.push(marker);
            if markers.len() >= crate::mcrab::MAX_PLOT_MARKERS {
                break;
            }
        }
    }
    Ok(ParsedPlotAxis {
        spec,
        equations,
        grid_lines,
        grid_color,
        markers,
    })
}

fn parse_plot_numeric_value(
    value_node: Node<'_, '_>,
    depth: usize,
) -> Result<Option<f64>, McdxError> {
    let Some(inner) = value_node.children().find(Node::is_element) else {
        return Ok(None);
    };
    if local_name(inner) == "placeholder" {
        return Ok(None);
    }
    let expr = parse_expr(inner, depth + 1)?;
    match expr {
        Expr::Number(value) => Ok(Some(value)),
        Expr::Neg(inner) => match *inner {
            Expr::Number(value) => Ok(Some(-value)),
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

fn parse_plot_equations(
    axis_node: Node<'_, '_>,
    depth: usize,
) -> Result<Vec<Option<String>>, McdxError> {
    let mut equations = Vec::new();
    let Some(plot_equations) = find_child_local(axis_node, "plotEquations") else {
        return Ok(equations);
    };
    for equation in plot_equations
        .children()
        .filter(|child| child.is_element() && local_name(*child) == "plotEquation")
    {
        let math_node = equation
            .children()
            .filter(Node::is_element)
            .find(|child| local_name(*child) == "math");
        match math_node {
            Some(math_node) => equations.push(parse_plot_math_source(math_node, depth)?),
            None => equations.push(None),
        }
    }
    Ok(equations)
}

fn parse_plot_math_source(
    math_node: Node<'_, '_>,
    depth: usize,
) -> Result<Option<String>, McdxError> {
    let expression_node = math_node.children().filter(Node::is_element).find(|child| {
        !matches!(
            local_name(*child),
            "resultFormat" | "formattingOverride" | "unitOverride" | "result"
        )
    });
    let Some(expression_node) = expression_node else {
        return Ok(None);
    };
    if local_name(expression_node) == "placeholder" {
        return Ok(None);
    }
    let (statement, _) = parse_math_region(math_node)?;
    let _ = depth;
    Ok(statement_to_source(&statement))
}

fn statement_to_source(statement: &Statement) -> Option<String> {
    match statement {
        Statement::Evaluate(expr) => Some(expr_to_source(expr)),
        Statement::Define { name, expr } => Some(format!("{name} := {}", expr_to_source(expr))),
        Statement::DefineElements { target, expr } => Some(format!(
            "{} := {}",
            expr_to_source(target),
            expr_to_source(expr)
        )),
        Statement::DefineDestructure { target, expr } => Some(format!(
            "{} := {}",
            expr_to_source(target),
            expr_to_source(expr)
        )),
        Statement::GlobalDefine { name, expr } => {
            Some(format!("{name} ≡ {}", expr_to_source(expr)))
        }
        Statement::GlobalDefineDestructure { target, expr } => Some(format!(
            "{} ≡ {}",
            expr_to_source(target),
            expr_to_source(expr)
        )),
        Statement::DefineFunction { name, params, body } => Some(format!(
            "{name}({}) := {}",
            params.join(", "),
            expr_to_source(body)
        )),
        Statement::SymbolicEval { expr, .. } => Some(expr_to_source(expr)),
        Statement::SymbolicChain { base, .. } | Statement::ShownDefinition { base, .. } => {
            statement_to_source(base)
        }
    }
}

fn expr_to_source(expr: &Expr) -> String {
    fn wrapped(expr: &Expr) -> String {
        format!("({})", expr_to_source(expr))
    }
    match expr {
        Expr::Number(value) => {
            if value.fract() == 0.0 && value.abs() < 1e15 {
                format!("{}", *value as i64)
            } else {
                format!("{value}")
            }
        }
        Expr::Bool(flag) => if *flag { "true" } else { "false" }.to_string(),
        Expr::String(text) => format!("{text:?}"),
        Expr::AffineQuantity { value, unit } => format!("{value} {unit}"),
        Expr::Ident(name) => name.clone(),
        Expr::Neg(inner) => format!("-{}", wrapped(inner)),
        Expr::Not(inner) => format!("!{}", wrapped(inner)),
        Expr::Call { name, args } => match name.as_str() {
            "factorial" if args.len() == 1 => format!("{}(factorial)", wrapped(&args[0])),
            "percent" if args.len() == 1 => format!("{}%", wrapped(&args[0])),
            "conjugate" if args.len() == 1 => format!("conj{}", wrapped(&args[0])),
            "transpose" if args.len() == 1 => format!("transpose{}", wrapped(&args[0])),
            "det" if args.len() == 1 => format!("det{}", wrapped(&args[0])),
            "vector_sum" if args.len() == 1 => format!("sum{}", wrapped(&args[0])),
            "vectorize" if args.len() == 1 => format!("vectorize{}", wrapped(&args[0])),
            "polar" if args.len() == 2 => {
                format!(
                    "({} ∠ {})",
                    expr_to_source(&args[0]),
                    expr_to_source(&args[1])
                )
            }
            "cross" if args.len() == 2 => {
                format!(
                    "({} × {})",
                    expr_to_source(&args[0]),
                    expr_to_source(&args[1])
                )
            }
            "inverse" if args.len() == 1 => format!("{}^-1", wrapped(&args[0])),
            "matrow" | "matcol" | "xor" | "element_of" if args.len() == 2 => {
                let op = match name.as_str() {
                    "xor" => "⊕",
                    "element_of" => "∈",
                    _ => ",",
                };
                if op == "," {
                    format!(
                        "{}({}, {})",
                        name,
                        expr_to_source(&args[0]),
                        expr_to_source(&args[1])
                    )
                } else {
                    format!(
                        "({} {op} {})",
                        expr_to_source(&args[0]),
                        expr_to_source(&args[1])
                    )
                }
            }
            _ => format!(
                "{}({})",
                name,
                args.iter()
                    .map(expr_to_source)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        Expr::Binary { op, lhs, rhs } => {
            let symbol = match op {
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::Mul => "*",
                BinOp::Div => "/",
                BinOp::Pow => "^",
            };
            format!("({} {symbol} {})", expr_to_source(lhs), expr_to_source(rhs))
        }
        Expr::Compare { op, lhs, rhs } => {
            let symbol = match op {
                CompareOp::Eq => "==",
                CompareOp::Ne => "!=",
                CompareOp::Lt => "<",
                CompareOp::Le => "<=",
                CompareOp::Gt => ">",
                CompareOp::Ge => ">=",
            };
            format!("({} {symbol} {})", expr_to_source(lhs), expr_to_source(rhs))
        }
        Expr::Logical { op, lhs, rhs } => {
            let symbol = match op {
                LogicalOp::And => "&&",
                LogicalOp::Or => "||",
            };
            format!("({} {symbol} {})", expr_to_source(lhs), expr_to_source(rhs))
        }
        Expr::Vector(items) => format!(
            "[{}]",
            items
                .iter()
                .map(expr_to_source)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::Matrix { rows, cols, data } => {
            let mut out = String::from("[");
            for row in 0..*rows {
                if row > 0 {
                    out.push_str("; ");
                }
                for col in 0..*cols {
                    if col > 0 {
                        out.push_str(", ");
                    }
                    if let Some(cell) = data.get(row * *cols + col) {
                        out.push_str(&expr_to_source(cell));
                    }
                }
            }
            if *rows == 1 && *cols > 1 {
                out.push(';');
            }
            out.push(']');
            out
        }
        Expr::Range { start, next, end } => match next {
            Some(next) => format!(
                "{}, {} .. {}",
                expr_to_source(start),
                expr_to_source(next),
                expr_to_source(end)
            ),
            None => format!("{} .. {}", expr_to_source(start), expr_to_source(end)),
        },
        Expr::Index { target, indices } => format!(
            "{}[{}]",
            expr_to_source(target),
            indices
                .iter()
                .map(expr_to_source)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::Derivative { var, order, body } => match order {
            Some(order) => format!(
                "diff({}, {var}, {})",
                expr_to_source(body),
                expr_to_source(order)
            ),
            None => format!("diff({}, {var})", expr_to_source(body)),
        },
        Expr::PartialDerivative { var, order, body } => match order {
            Some(order) => format!(
                "pdiff({}, {var}, {})",
                expr_to_source(body),
                expr_to_source(order)
            ),
            None => format!("pdiff({}, {var})", expr_to_source(body)),
        },
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            algorithm,
        } => {
            let name = match algorithm {
                IntegralAlgorithm::Romberg => "romberg",
                _ => "int",
            };
            format!(
                "{name}({}, {var}, {}, {})",
                expr_to_source(body),
                expr_to_source(lower),
                expr_to_source(upper)
            )
        }
        Expr::Summation { var, bounds, body } => match bounds {
            IterationBounds::Bounds { lower, upper } => format!(
                "sum({}, {var}, {}, {})",
                expr_to_source(body),
                expr_to_source(lower),
                expr_to_source(upper)
            ),
            IterationBounds::Range(range) => format!(
                "sum({}, {var} in {})",
                expr_to_source(body),
                expr_to_source(range)
            ),
        },
        Expr::Product { var, bounds, body } => match bounds {
            IterationBounds::Bounds { lower, upper } => format!(
                "prod({}, {var}, {}, {})",
                expr_to_source(body),
                expr_to_source(lower),
                expr_to_source(upper)
            ),
            IterationBounds::Range(range) => format!(
                "prod({}, {var} in {})",
                expr_to_source(body),
                expr_to_source(range)
            ),
        },
        Expr::Gradient { vars, body } => {
            format!("grad({}, {})", expr_to_source(body), vars.join(", "))
        }
        Expr::Limit {
            var,
            target,
            direction,
            body,
        } => {
            let direction = match direction {
                LimitDirection::TwoSided => "",
                LimitDirection::Left => ", left",
                LimitDirection::Right => ", right",
            };
            format!(
                "lim({}, {var}, {}{direction})",
                expr_to_source(body),
                expr_to_source(target)
            )
        }
        Expr::Program(_) => "0".to_string(),
    }
}

fn parse_plot_title<R: Read + Seek>(
    kind_node: Node<'_, '_>,
    parts: &mut McdxParts<'_, R>,
    warnings: &mut Vec<McdxWarning>,
    region_id: Option<&str>,
    depth: usize,
) -> Result<Option<String>, McdxError> {
    if let Some(plot_title) = find_child_local(kind_node, "plotTitle") {
        if let Some(title_node) = find_child_local(plot_title, "title") {
            let document = parse_text_document_from_node(
                title_node,
                WORKSHEET_PART,
                parts,
                warnings,
                region_id,
                depth,
            )?;
            let text = document.document.plain_text();
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Ok(Some(trimmed.to_string()));
            }
        }
        return Ok(None);
    }
    if let Some(title_node) = find_child_local(kind_node, "title")
        && let Some(text) = plot_title_text(title_node)?
    {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    Ok(None)
}

fn plot_title_text(title_node: Node<'_, '_>) -> Result<Option<String>, McdxError> {
    let mut collector = XamlCollector::default();
    let ctx = XamlContext::default();
    let mut any = false;
    for child in title_node.children() {
        if !child.is_element() {
            continue;
        }
        any = true;
        let name = local_name(child);
        if is_xaml_block_element(name) {
            parse_xaml_block(child, &mut collector, &ctx, 0, "plot title")?;
        } else if name == "FlowDocument" || name == "Run" {
            parse_xaml_inline_element(child, &mut collector, &ctx, 0, "plot title")?;
        }
    }
    if !any {
        let text = element_text(title_node);
        if text.trim().is_empty() {
            return Ok(None);
        }
        return Ok(Some(text));
    }
    collector.flush();
    let document = collector.finish();
    let text = document.document.plain_text();
    if text.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(text))
    }
}

#[derive(Clone)]
struct TraceStyleInfo {
    name: Option<String>,
    style: TraceStyle,
    line_style: PlotLineStyle,
    thickness: f64,
    symbol: SymbolKind,
    symbol_size: f64,
    color: Option<PlotColor>,
    points: Option<usize>,
}

impl TraceStyleInfo {
    fn default_for(index: usize) -> Self {
        Self {
            name: None,
            style: TraceStyle::Lines,
            line_style: PlotLineStyle::Solid,
            thickness: 1.0,
            symbol: SymbolKind::None,
            symbol_size: 3.0,
            color: Some(PlotColor::palette(index)),
            points: None,
        }
    }
}

fn parse_plot_trace_styles(
    kind_node: Node<'_, '_>,
    kind: PlotKind,
) -> Result<Vec<TraceStyleInfo>, McdxError> {
    let mut styles = Vec::new();
    let Some(traces_node) = find_child_local(kind_node, "traces") else {
        return Ok(styles);
    };
    for trace in traces_node
        .children()
        .filter(|child| child.is_element() && matches!(local_name(*child), "trace" | "trace3D"))
    {
        let mut info = TraceStyleInfo::default_for(styles.len());
        if let Some(style_node) = find_child_local(trace, "traceStyle") {
            let style_text = element_text(style_node).trim().to_ascii_lowercase();
            info.style = match style_text.as_str() {
                "columns" => TraceStyle::Column,
                "bars" => TraceStyle::Bar,
                "boxes" => TraceStyle::Box,
                "errors" => TraceStyle::Error,
                "stems" => TraceStyle::Stem,
                "effects" => TraceStyle::Effects,
                "waterfall" => TraceStyle::Waterfall,
                _ => TraceStyle::Lines,
            };
            info.symbol = attr_local(style_node, "symbol")
                .map(parse_plot_symbol)
                .unwrap_or_default();
            if let Some(weight) = parse_f64_attr(style_node, "symbol-weight")
                && info.symbol != SymbolKind::None
                && weight.is_finite()
                && weight > 0.0
            {
                info.symbol_size = weight.clamp(0.5, 9.0) * 2.0;
            }
            info.line_style = attr_local(style_node, "line-style")
                .map(parse_plot_line_style)
                .unwrap_or(PlotLineStyle::Solid);
            info.thickness = parse_f64_attr(style_node, "line-weight")
                .filter(|value| (0.25..=9.0).contains(value))
                .unwrap_or(1.0);
            info.color = attr_local(style_node, "color").and_then(parse_plot_color);
            if let Some(text) = attr_local(style_node, "SurfaceFill").and_then(parse_plot_color) {
                info.color.get_or_insert(text);
            }
        }
        // The usual numbers of points are left out, so that Mathcrab chooses
        // the points where the curve needs them.
        let usual = if kind == PlotKind::Xy || kind == PlotKind::Polar {
            500
        } else {
            41
        };
        info.points = attr_local(trace, "num-of-points")
            .and_then(|raw| raw.trim().parse::<usize>().ok())
            .filter(|points| *points >= 2 && *points != usual);
        if let Some(label) = find_child_local(trace, "traceLabel") {
            let text = element_text(label).trim().to_string();
            if !text.is_empty() {
                info.name = Some(text);
            }
        }
        styles.push(info);
        if styles.len() >= crate::mcrab::MAX_PLOT_TRACES {
            break;
        }
    }
    Ok(styles)
}

fn parse_plot_colormap_name(raw: &str) -> mathcrab_plot::ColorMap {
    use mathcrab_plot::ColorMap;
    match raw.trim().to_ascii_lowercase().as_str() {
        "grayscale" | "greyscale" | "gray" | "grey" => ColorMap::Grayscale,
        "gamma" | "gammacolormap" => ColorMap::Gamma,
        "topographical" | "topographic" => ColorMap::Topographical,
        "blue" | "blues" => ColorMap::Blue,
        "red" => ColorMap::Red,
        "green" => ColorMap::Green,
        "none" => ColorMap::None,
        _ => ColorMap::Rainbow,
    }
}

fn parse_plot_color(raw: &str) -> Option<PlotColor> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#')?;
    let parse_pair = |text: &str| u8::from_str_radix(text, 16).ok();
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some(PlotColor::rgb(r, g, b))
        }
        6 => Some(PlotColor::rgb(
            parse_pair(&hex[0..2])?,
            parse_pair(&hex[2..4])?,
            parse_pair(&hex[4..6])?,
        )),
        8 => Some(PlotColor::rgba(
            parse_pair(&hex[2..4])?,
            parse_pair(&hex[4..6])?,
            parse_pair(&hex[6..8])?,
            parse_pair(&hex[0..2])?,
        )),
        _ => None,
    }
}

fn parse_plot_line_style(raw: &str) -> PlotLineStyle {
    let normalized: String = raw
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-' && *ch != '_')
        .flat_map(char::to_lowercase)
        .collect();
    if normalized == "none" {
        PlotLineStyle::None
    } else if normalized.contains("dashdotdot") {
        PlotLineStyle::DashDotDot
    } else if normalized.contains("dashdot") {
        PlotLineStyle::DashDot
    } else if normalized.contains("dash") {
        PlotLineStyle::Dashed
    } else if normalized.contains("dot") || normalized.contains("dotted") {
        PlotLineStyle::Dotted
    } else {
        PlotLineStyle::Solid
    }
}

fn parse_plot_symbol(raw: &str) -> SymbolKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "x" => SymbolKind::Cross,
        "plus" => SymbolKind::Plus,
        "point" | "filledcircle" => SymbolKind::Circle,
        "filledrectangle" | "box" => SymbolKind::Square,
        "filledrhombus" => SymbolKind::Diamond,
        "filledtriangle" => SymbolKind::Triangle,
        "filledstar" => SymbolKind::Star,
        "circle" => SymbolKind::HollowCircle,
        "rectangle" => SymbolKind::HollowSquare,
        "rhombus" => SymbolKind::HollowDiamond,
        "triangle" => SymbolKind::HollowTriangle,
        "star" => SymbolKind::HollowStar,
        _ => SymbolKind::None,
    }
}

fn build_grid_spec(x_axis: Option<&ParsedPlotAxis>, y_axis: Option<&ParsedPlotAxis>) -> GridSpec {
    let defaults = GridSpec::default();
    let color = x_axis
        .and_then(|axis| axis.grid_color)
        .or_else(|| y_axis.and_then(|axis| axis.grid_color))
        .unwrap_or(defaults.color);
    GridSpec {
        x: x_axis.and_then(|axis| axis.grid_lines).unwrap_or(true),
        y: y_axis.and_then(|axis| axis.grid_lines).unwrap_or(true),
        color,
        ..defaults
    }
}

fn combine_markers(
    x_axis: Option<&ParsedPlotAxis>,
    y_axis: Option<&ParsedPlotAxis>,
) -> Vec<MarkerSpec> {
    let mut markers = Vec::new();
    if let Some(axis) = x_axis {
        markers.extend(axis.markers.iter().cloned());
    }
    if let Some(axis) = y_axis {
        markers.extend(axis.markers.iter().cloned());
    }
    markers.truncate(crate::mcrab::MAX_PLOT_MARKERS);
    markers
}

fn parse_plot_legend(kind_node: Node<'_, '_>) -> LegendSpec {
    let mut legend = LegendSpec::default();
    let Some(legend_node) = find_child_local(kind_node, "legend") else {
        return legend;
    };
    legend.visible = parse_bool_attr(legend_node, "display").unwrap_or(false);
    if let Some(position) = attr_local(legend_node, "position") {
        legend.position = match position.trim().to_ascii_lowercase().as_str() {
            "top-left" => LegendPosition::TopLeft,
            "top-right" => LegendPosition::TopRight,
            "bottom-left" | "below" => LegendPosition::BottomLeft,
            "bottom-right" => LegendPosition::BottomRight,
            _ => LegendPosition::TopRight,
        };
    }
    legend
}

// ---------------------------------------------------------------------------
// Embedded Excel workbooks (OLE compound files containing BIFF8 streams)
// ---------------------------------------------------------------------------

struct ExcelWorkbook {
    sheets: Vec<ExcelSheet>,
}

struct ExcelSheet {
    name: String,
    cells: HashMap<(u32, u32), ExcelCell>,
}

enum ExcelCell {
    Number(f64),
    Other,
}

impl ExcelWorkbook {
    fn range_expr(&self, range: &str) -> Option<Expr> {
        let (sheet_name, cells_part) = match range.rsplit_once('!') {
            Some((sheet, cells)) => (Some(unquote_sheet_name(sheet)), cells),
            None => (None, range),
        };
        let sheet = match sheet_name {
            Some(name) if !name.is_empty() => self
                .sheets
                .iter()
                .find(|sheet| sheet.name.eq_ignore_ascii_case(&name))?,
            _ => self.sheets.first()?,
        };
        let (first, last) = match cells_part.split_once(':') {
            Some((a, b)) => (parse_a1_cell(a)?, parse_a1_cell(b)?),
            None => {
                let cell = parse_a1_cell(cells_part.trim())?;
                (cell, cell)
            }
        };
        let row_start = first.0.min(last.0);
        let row_end = first.0.max(last.0);
        let col_start = first.1.min(last.1);
        let col_end = first.1.max(last.1);
        let rows = row_end.checked_sub(row_start)?.checked_add(1)? as usize;
        let cols = col_end.checked_sub(col_start)?.checked_add(1)? as usize;
        let count = rows.checked_mul(cols)?;
        if count == 0 || count > MAX_EXCEL_CELLS {
            return None;
        }
        let mut data = Vec::with_capacity(count);
        for row in row_start..=row_end {
            for col in col_start..=col_end {
                let value = match sheet.cells.get(&(row, col)) {
                    None => 0.0,
                    Some(ExcelCell::Number(value)) => *value,
                    Some(ExcelCell::Other) => return None,
                };
                if !value.is_finite() {
                    return None;
                }
                data.push(Expr::Number(value));
            }
        }
        if rows == 1 && cols == 1 {
            return data.pop();
        }
        Some(Expr::Matrix { rows, cols, data })
    }
}

fn unquote_sheet_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        trimmed[1..trimmed.len() - 1].replace("''", "'")
    } else {
        trimmed.to_string()
    }
}

fn parse_a1_cell(raw: &str) -> Option<(u32, u32)> {
    let raw = raw.trim();
    let mut letters = 0usize;
    let mut col: u32 = 0;
    let bytes = raw.as_bytes();
    while letters < bytes.len() {
        let byte = bytes[letters];
        if byte == b'$' {
            letters += 1;
            continue;
        }
        if !byte.is_ascii_alphabetic() {
            break;
        }
        let digit = (byte.to_ascii_uppercase() - b'A' + 1) as u32;
        col = col.checked_mul(26)?.checked_add(digit)?;
        letters += 1;
    }
    if col == 0 || letters == 0 {
        return None;
    }
    while letters < bytes.len() && bytes[letters] == b'$' {
        letters += 1;
    }
    let row_text = raw.get(letters..)?;
    if row_text.is_empty() || !row_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let row: u32 = row_text.parse().ok()?;
    if row == 0 {
        return None;
    }
    Some((row - 1, col - 1))
}

fn parse_excel_workbook(bytes: &[u8]) -> Result<ExcelWorkbook, String> {
    let streams = cfb_streams(bytes).ok_or_else(|| "invalid OLE compound file".to_string())?;
    let workbook = streams
        .iter()
        .find(|(name, _)| {
            name.eq_ignore_ascii_case("Workbook") || name.eq_ignore_ascii_case("Book")
        })
        .map(|(_, bytes)| bytes.as_slice())
        .ok_or_else(|| "Excel workbook stream is missing".to_string())?;
    let mut sheets: Vec<(String, u32)> = Vec::new();
    let mut shared_strings: Vec<String> = Vec::new();
    let mut pos = 0usize;
    while pos + 4 <= workbook.len() {
        let rid = u16_at(workbook, pos).ok_or_else(|| "truncated BIFF record".to_string())?;
        let len =
            u16_at(workbook, pos + 2).ok_or_else(|| "truncated BIFF record".to_string())? as usize;
        let data = workbook
            .get(pos + 4..pos + 4 + len)
            .ok_or_else(|| "truncated BIFF record payload".to_string())?;
        pos += 4 + len;
        match rid {
            0x00FC => {
                let mut chunks = vec![data];
                loop {
                    if pos + 4 > workbook.len() {
                        break;
                    }
                    let next_id = u16_at(workbook, pos).unwrap_or(0);
                    let next_len = u16_at(workbook, pos + 2).unwrap_or(0) as usize;
                    if next_id != 0x003C {
                        break;
                    }
                    let next = workbook
                        .get(pos + 4..pos + 4 + next_len)
                        .ok_or_else(|| "truncated SST continuation".to_string())?;
                    chunks.push(next);
                    pos += 4 + next_len;
                }
                shared_strings =
                    parse_biff_sst(&chunks).ok_or_else(|| "invalid SST record".to_string())?;
            }
            0x0085 if data.len() >= 8 => {
                let offset = u32_at(data, 0).ok_or_else(|| "invalid BOUNDSHEET".to_string())?;
                let cch = data[6] as usize;
                let flags = data[7];
                let raw = &data[8..];
                let name = if flags & 1 != 0 {
                    decode_utf16le(raw, cch).ok_or_else(|| "invalid sheet name".to_string())?
                } else {
                    raw.get(..cch)
                        .ok_or_else(|| "invalid sheet name".to_string())?
                        .iter()
                        .map(|byte| char::from(*byte))
                        .collect()
                };
                sheets.push((name, offset));
            }
            0x000A => break,
            _ => {}
        }
    }
    if sheets.is_empty() {
        return Err("Excel workbook has no worksheets".to_string());
    }
    let mut parsed = Vec::with_capacity(sheets.len());
    for (name, offset) in sheets {
        let cells = parse_biff_sheet(workbook, offset, &shared_strings)
            .ok_or_else(|| format!("invalid worksheet '{name}'"))?;
        parsed.push(ExcelSheet { name, cells });
    }
    Ok(ExcelWorkbook { sheets: parsed })
}

fn parse_biff_sheet(
    workbook: &[u8],
    offset: u32,
    shared_strings: &[String],
) -> Option<HashMap<(u32, u32), ExcelCell>> {
    let mut cells = HashMap::new();
    let mut pos = offset as usize;
    let mut last_formula_cell = None;
    while pos + 4 <= workbook.len() {
        let rid = u16_at(workbook, pos)?;
        let len = u16_at(workbook, pos + 2)? as usize;
        let data = workbook.get(pos + 4..pos + 4 + len)?;
        pos += 4 + len;
        match rid {
            0x0203 if data.len() >= 14 => {
                let row = u16_at(data, 0)? as u32;
                let col = u16_at(data, 2)? as u32;
                let value = f64_at(data, 6)?;
                insert_excel_cell(&mut cells, row, col, ExcelCell::Number(value))?;
            }
            0x027E if data.len() >= 10 => {
                let row = u16_at(data, 0)? as u32;
                let col = u16_at(data, 2)? as u32;
                let rk = u32_at(data, 6)?;
                insert_excel_cell(&mut cells, row, col, ExcelCell::Number(rk_value(rk)))?;
            }
            0x00BD if data.len() >= 6 => {
                let row = u16_at(data, 0)? as u32;
                let first_col = u16_at(data, 2)? as u32;
                let count = (len - 6) / 6;
                for index in 0..count {
                    let rk_offset = 4 + index * 6 + 2;
                    let rk = u32_at(data, rk_offset)?;
                    insert_excel_cell(
                        &mut cells,
                        row,
                        first_col + index as u32,
                        ExcelCell::Number(rk_value(rk)),
                    )?;
                }
            }
            0x00FD if data.len() >= 10 => {
                let row = u16_at(data, 0)? as u32;
                let col = u16_at(data, 2)? as u32;
                let index = u32_at(data, 6)? as usize;
                shared_strings.get(index)?;
                insert_excel_cell(&mut cells, row, col, ExcelCell::Other)?;
            }
            0x0204 if data.len() >= 9 => {
                let row = u16_at(data, 0)? as u32;
                let col = u16_at(data, 2)? as u32;
                let cch = u16_at(data, 6)? as usize;
                let flags = data[8];
                let raw = &data[9..];
                if flags & 1 != 0 {
                    decode_utf16le(raw, cch)?;
                } else {
                    raw.get(..cch)?;
                }
                insert_excel_cell(&mut cells, row, col, ExcelCell::Other)?;
            }
            0x0006 if data.len() >= 20 => {
                let row = u16_at(data, 0)? as u32;
                let col = u16_at(data, 2)? as u32;
                if data[6] == 0xFF && data[7] == 0xFF {
                    last_formula_cell = Some((row, col));
                } else {
                    let value = f64_at(data, 6)?;
                    insert_excel_cell(&mut cells, row, col, ExcelCell::Number(value))?;
                    last_formula_cell = None;
                }
            }
            0x0207 if !data.is_empty() => {
                if let Some((row, col)) = last_formula_cell.take() {
                    let cch = u16_at(data, 0)? as usize;
                    let flags = *data.get(2)?;
                    let raw = data.get(3..)?;
                    if flags & 1 != 0 {
                        decode_utf16le(raw, cch)?;
                    } else {
                        raw.get(..cch)?;
                    }
                    insert_excel_cell(&mut cells, row, col, ExcelCell::Other)?;
                }
            }
            0x000A => break,
            _ => {}
        }
    }
    Some(cells)
}

fn insert_excel_cell(
    cells: &mut HashMap<(u32, u32), ExcelCell>,
    row: u32,
    col: u32,
    cell: ExcelCell,
) -> Option<()> {
    if cells.len() >= MAX_EXCEL_CELLS && !cells.contains_key(&(row, col)) {
        return None;
    }
    cells.insert((row, col), cell);
    Some(())
}

fn rk_value(rk: u32) -> f64 {
    let mut value = if rk & 0x2 != 0 {
        ((rk as i32) >> 2) as f64
    } else {
        f64::from_bits(((rk & 0xFFFF_FFFC) as u64) << 32)
    };
    if rk & 0x1 != 0 {
        value /= 100.0;
    }
    value
}

fn decode_utf16le(bytes: &[u8], chars: usize) -> Option<String> {
    let needed = chars.checked_mul(2)?;
    let raw = bytes.get(..needed)?;
    let units = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect::<Vec<_>>();
    Some(
        char::decode_utf16(units)
            .map(|unit| unit.unwrap_or('\u{fffd}'))
            .collect(),
    )
}

struct BiffChunks<'a> {
    chunks: &'a [&'a [u8]],
    chunk: usize,
    pos: usize,
}

impl<'a> BiffChunks<'a> {
    fn new(chunks: &'a [&'a [u8]]) -> Self {
        Self {
            chunks,
            chunk: 0,
            pos: 0,
        }
    }

    fn normalize(&mut self) {
        while let Some(chunk) = self.chunks.get(self.chunk) {
            if self.pos < chunk.len() {
                break;
            }
            self.chunk += 1;
            self.pos = 0;
        }
    }

    fn read_exact<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut out = [0u8; N];
        let mut filled = 0usize;
        while filled < N {
            self.normalize();
            let chunk = self.chunks.get(self.chunk)?;
            let available = chunk.len().saturating_sub(self.pos);
            let take = available.min(N - filled);
            out[filled..filled + take].copy_from_slice(&chunk[self.pos..self.pos + take]);
            self.pos += take;
            filled += take;
        }
        Some(out)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        let mut remaining = count;
        while remaining > 0 {
            self.normalize();
            let chunk = self.chunks.get(self.chunk)?;
            let available = chunk.len().saturating_sub(self.pos);
            if available == 0 {
                return None;
            }
            let take = available.min(remaining);
            self.pos += take;
            remaining -= take;
        }
        Some(())
    }
}

fn parse_biff_sst(chunks: &[&[u8]]) -> Option<Vec<String>> {
    let mut reader = BiffChunks::new(chunks);
    let header = reader.read_exact::<8>()?;
    let total = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let unique = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    let _ = total;
    if unique > 1_000_000 {
        return None;
    }
    let mut strings = Vec::with_capacity(unique.min(4096) as usize);
    for _ in 0..unique {
        let string_header = reader.read_exact::<3>()?;
        let cch = u16::from_le_bytes([string_header[0], string_header[1]]) as usize;
        let flags = string_header[2];
        let mut compressed = flags & 1 == 0;
        let rich = flags & 8 != 0;
        let far = flags & 4 != 0;
        let rich_runs = if rich {
            let bytes = reader.read_exact::<2>()?;
            u16::from_le_bytes(bytes) as usize
        } else {
            0
        };
        let ext_size = if far {
            let bytes = reader.read_exact::<4>()?;
            u32::from_le_bytes(bytes) as usize
        } else {
            0
        };
        let mut remaining = cch;
        let mut text = String::with_capacity(cch.min(4096));
        while remaining > 0 {
            if reader.chunk >= reader.chunks.len() {
                return None;
            }
            let current_len = reader.chunks[reader.chunk].len();
            if reader.pos >= current_len {
                reader.chunk += 1;
                reader.pos = 0;
                let chunk = reader.chunks.get(reader.chunk)?;
                let flag = *chunk.first()?;
                reader.pos = 1;
                compressed = flag & 1 == 0;
                continue;
            }
            let chunk = reader.chunks[reader.chunk];
            let available = chunk.len() - reader.pos;
            if compressed {
                let take = remaining.min(available);
                let slice = &chunk[reader.pos..reader.pos + take];
                text.extend(slice.iter().map(|byte| char::from(*byte)));
                reader.pos += take;
                remaining -= take;
            } else {
                let take = remaining.min(available / 2);
                if take == 0 {
                    return None;
                }
                let slice = &chunk[reader.pos..reader.pos + take * 2];
                let units = slice
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_le_bytes(*pair));
                text.extend(char::decode_utf16(units).map(|unit| unit.unwrap_or('\u{fffd}')));
                reader.pos += take * 2;
                remaining -= take;
            }
        }
        if rich_runs > 0 {
            reader.skip(rich_runs.checked_mul(4)?)?;
        }
        if ext_size > 0 {
            reader.skip(ext_size)?;
        }
        strings.push(text);
    }
    Some(strings)
}

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn u64_at(data: &[u8], offset: usize) -> Option<u64> {
    let bytes = data.get(offset..offset + 8)?;
    Some(u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]))
}

fn f64_at(data: &[u8], offset: usize) -> Option<f64> {
    let bytes = data.get(offset..offset + 8)?;
    Some(f64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]))
}

fn cfb_streams(data: &[u8]) -> Option<HashMap<String, Vec<u8>>> {
    const MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    if data.len() < 512 || data.get(..8)? != MAGIC {
        return None;
    }
    let version = u16_at(data, 26)?;
    let sector_shift = u16_at(data, 30)?;
    let mini_shift = u16_at(data, 32)?;
    if !(7..=16).contains(&sector_shift) || !(3..=16).contains(&mini_shift) {
        return None;
    }
    let sector_size = 1usize.checked_shl(sector_shift as u32)?;
    let mini_size = 1usize.checked_shl(mini_shift as u32)?;
    let dir_start = u32_at(data, 48)?;
    let mini_cutoff = u32_at(data, 56)? as usize;
    let mini_fat_start = u32_at(data, 60)?;
    let num_mini_fat = u32_at(data, 64)?;
    let difat_start = u32_at(data, 68)?;
    let num_difat = u32_at(data, 72)?;
    let max_sectors = data.len() / sector_size;
    let sector = |index: u32| -> Option<&[u8]> {
        let offset = (index as usize).checked_add(1)?.checked_mul(sector_size)?;
        data.get(offset..offset.checked_add(sector_size)?)
    };
    let mut fat_sectors = Vec::new();
    for index in 0..109u32 {
        let value = u32_at(data, 76 + index as usize * 4)?;
        if value != 0xFFFF_FFFF {
            fat_sectors.push(value);
        }
    }
    let mut difat_sector = difat_start;
    for _ in 0..num_difat {
        if difat_sector >= 0xFFFF_FFFA {
            break;
        }
        let block = sector(difat_sector)?;
        let entries = sector_size / 4;
        for index in 0..entries.saturating_sub(1) {
            let value = u32_at(block, index * 4)?;
            if value != 0xFFFF_FFFF {
                fat_sectors.push(value);
            }
        }
        difat_sector = u32_at(block, (entries - 1) * 4)?;
    }
    let mut fat = Vec::new();
    for fat_sector in fat_sectors {
        let block = sector(fat_sector)?;
        for index in 0..sector_size / 4 {
            fat.push(u32_at(block, index * 4)?);
        }
    }
    let chain = |start: u32| -> Option<Vec<u32>> {
        let mut out = Vec::new();
        let mut current = start;
        while current < 0xFFFF_FFFA {
            if out.len() >= max_sectors {
                return None;
            }
            out.push(current);
            current = *fat.get(current as usize)?;
        }
        Some(out)
    };
    let read_chain = |start: u32, size: Option<usize>| -> Option<Vec<u8>> {
        let mut out = Vec::new();
        for index in chain(start)? {
            let block = sector(index)?;
            out.extend_from_slice(block);
            if let Some(size) = size
                && out.len() >= size
            {
                break;
            }
        }
        if let Some(size) = size {
            if out.len() < size {
                return None;
            }
            out.truncate(size);
        }
        Some(out)
    };
    let directory = read_chain(dir_start, None)?;
    struct DirEntry {
        name: String,
        kind: u8,
        start: u32,
        size: usize,
    }
    let mut entries = Vec::new();
    for chunk in directory.as_chunks::<128>().0 {
        let name_len = u16_at(chunk, 64)? as usize;
        let name = if (2..=64).contains(&name_len) {
            decode_utf16le(chunk, (name_len - 2) / 2).unwrap_or_default()
        } else {
            String::new()
        };
        let kind = chunk[66];
        let start = u32_at(chunk, 116)?;
        let size = if version >= 4 {
            u64_at(chunk, 120)? as usize
        } else {
            u32_at(chunk, 120)? as usize
        };
        entries.push(DirEntry {
            name,
            kind,
            start,
            size,
        });
    }
    let root = entries.iter().find(|entry| entry.kind == 5)?;
    let mini_stream = if root.size > 0 {
        read_chain(root.start, Some(root.size))?
    } else {
        Vec::new()
    };
    let mut mini_fat = Vec::new();
    if num_mini_fat > 0 && mini_fat_start < 0xFFFF_FFFA {
        let bytes = read_chain(mini_fat_start, None)?;
        for index in 0..bytes.len() / 4 {
            mini_fat.push(u32_at(&bytes, index * 4)?);
        }
    }
    let read_mini_chain = |start: u32, size: usize| -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut current = start;
        let max_mini = mini_stream.len() / mini_size + 1;
        while current < 0xFFFF_FFFA {
            if out.len() > max_mini * mini_size {
                return None;
            }
            let offset = (current as usize).checked_mul(mini_size)?;
            let block = mini_stream.get(offset..offset.checked_add(mini_size)?)?;
            out.extend_from_slice(block);
            if out.len() >= size {
                break;
            }
            current = *mini_fat.get(current as usize)?;
        }
        if out.len() < size {
            return None;
        }
        out.truncate(size);
        Some(out)
    };
    let mut streams = HashMap::new();
    for entry in entries {
        if entry.kind != 2 || entry.size == 0 {
            continue;
        }
        let bytes = if entry.size < mini_cutoff {
            read_mini_chain(entry.start, entry.size)?
        } else {
            read_chain(entry.start, Some(entry.size))?
        };
        streams.insert(entry.name, bytes);
    }
    Some(streams)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_names_of_issue_212_resolve_without_changing_prefixed_names() {
        for (canonical, symbol) in [
            ("poise", "poise"),
            ("centipoise", "cP"),
            ("centistokes", "cSt"),
            ("millikatal", "mkat"),
            ("gauss", "G"),
            ("oersted", "Oe"),
            ("inches_mercury", "in_Hg"),
            ("kilogram_force", "kgf"),
            ("inch", "in"),
        ] {
            assert_eq!(canonical_unit_symbol(canonical).as_deref(), Some(symbol));
        }
        assert_eq!(definition_name("N.A"), "N_A");
        assert_eq!(definition_name("R.∞"), "R_∞");
        assert_eq!(definition_name("R.x"), "R_x");
    }

    #[test]
    fn literal_subscripts_of_functions_and_variables() {
        assert_eq!(with_literal_subscript("J0₊sc₊"), "J0.sc");
        assert_eq!(with_literal_subscript("clear₊sym₊"), "clear.sym");
        assert_eq!(with_literal_subscript("F₊max₊"), "F_max");
        assert_eq!(with_literal_subscript("F"), "F");
    }
}
