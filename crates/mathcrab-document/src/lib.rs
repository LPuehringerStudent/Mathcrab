//! Worksheet model: a free-form page of positioned regions.
//!
//! Like Mathcad, regions are evaluated in reading order (top-to-bottom,
//! then left-to-right), independent of the order they were created in.
//!
//! Native `.mcrab` save/load is provided by [`mcrab`]; read-only `.mcdx`
//! import is provided by [`mcdx`].

use std::collections::{BTreeMap, BTreeSet};

use mathcrab_core::{BinOp, Expr, Statement, lookup_unit_info};
use mathcrab_plot::{AxisSpec, AxisStyle, Plot, PlotKind};

pub mod export;
mod json_value;
mod links;
mod math_format;
pub mod mcdx;
pub mod mcdx_save;
pub mod mcrab;
pub mod richtext;
pub mod settings;
pub mod solve_block;
mod spelling;
pub mod symbolic;
mod text_styles;

pub use export::{
    ExportContext, worksheet_to_html, worksheet_to_html_with_context, worksheet_to_rtf,
    worksheet_to_rtf_with_context,
};
pub use links::{LinkTarget, MAX_TAG_CHARS, TagError};
pub use math_format::MathFormat;
pub use mcdx::{
    ImportReport, McdxError, McdxWarning, McdxWarningKind, import_mcdx_bytes, import_mcdx_path,
    read_mcdx_bytes, read_mcdx_bytes_with_report, read_mcdx_path, read_mcdx_path_with_report,
    read_mcdx_reader, read_mcdx_reader_with_report,
};
pub use mcdx_save::{write_mcdx_path_preserving, write_mcdx_preserving_archive};
pub use mcrab::{
    FORMAT_NAME, FORMAT_VERSION, MAX_AST_DEPTH, MAX_CONTAINER_CHILDREN, MAX_CONTAINER_DEPTH,
    MAX_FILE_BYTES, MAX_HEADER_FOOTER_ITEMS, MAX_HEADER_FOOTER_TEXT_BYTES, MAX_IMAGE_BYTES,
    MAX_IMAGE_DISPLAY_PT, MAX_IMAGE_ENCODED_BYTES, MAX_INCLUDE_DEPTH, MAX_JSON_DEPTH,
    MAX_METADATA_BYTES, MAX_PAGE_DIMENSION_PT, MAX_PAGE_NUMBER, MAX_PLOT_AXES, MAX_PLOT_MARKERS,
    MAX_PLOT_STRING_BYTES, MAX_PLOT_TRACES, MAX_PROTECTION_HASH_LEN, MAX_REGIONS,
    MAX_RELATIVE_PATH_LEN, MAX_SUPPORTED_VERSION, MAX_TABLE_CELLS, MAX_TABLE_COLUMNS,
    MAX_TABLE_ROWS, MAX_TOTAL_PAGES_OFFSET, McrabError, ResolvedRegion, from_mcrab_bytes,
    from_mcrab_str, read_mcrab_path, read_mcrab_reader, resolve_includes, resolve_includes_path,
    to_mcrab_bytes, to_mcrab_string, write_mcrab_path,
};
pub use richtext::{
    EmbeddedMathRef, InlineNode, ListKind, MAX_FONT_FAMILY_BYTES, MAX_FONT_SIZE_PT,
    MAX_HYPERLINK_URL_BYTES, MAX_INDENT_LEVEL, MAX_RICH_TEXT_EMBEDDED_MATH,
    MAX_RICH_TEXT_HYPERLINK_RUNS, MAX_RICH_TEXT_INLINES_PER_PARAGRAPH, MAX_RICH_TEXT_PARAGRAPHS,
    MAX_RICH_TEXT_TEXT_BYTES, NamedTextStyle, Paragraph, ParagraphStyle, RichTextDocument,
    TextAlignment, TextDefaults, TextRun, TextRunStyle, TextScript,
};
pub use settings::{
    CalculationSettings, ComplexDisplay, DEFAULT_COMPLEX_THRESHOLD, DEFAULT_CTOL,
    DEFAULT_EXPONENTIAL_THRESHOLD, DEFAULT_ORIGIN, DEFAULT_PRECISION, DEFAULT_RANDOM_SEED,
    DEFAULT_TOL, DEFAULT_ZERO_THRESHOLD, MAX_EXPONENTIAL_THRESHOLD, MAX_PRECISION, MAX_THRESHOLD,
    MAX_TOLERANCE, MIN_EXPONENTIAL_THRESHOLD, MIN_PRECISION, MIN_THRESHOLD, MIN_TOLERANCE,
    MatrixFormat, MatrixFormatOverride, NumberStyle, Radix, ResultFormat, ResultFormatOverride,
    SettingsError, TableCoordinate, TableSize, UnitFormat, UnitFormatOverride, ZeroOverZeroPolicy,
    environment_for_settings,
};
pub use spelling::{
    MAX_IGNORED_WORD_BYTES, MAX_IGNORED_WORDS, MAX_LANGUAGE_TAG_BYTES, SpellingSettings,
};
pub use text_styles::{MAX_TEXT_STYLE_NAME_BYTES, MAX_TEXT_STYLES, TextStyle, TextStyles};

/// Default page width in points (US Letter).
pub const DEFAULT_PAGE_WIDTH_PT: f32 = 612.0;

/// Default page height in points (US Letter).
pub const DEFAULT_PAGE_HEIGHT_PT: f32 = 792.0;

/// Position of a region on the page, in points from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Position {
    /// Horizontal offset in points from the page's left edge.
    pub x: f32,
    /// Vertical offset in points from the page's top edge.
    pub y: f32,
}

/// Optional explicit region size in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    /// Region width in points; finite and positive.
    pub width: f32,
    /// Region height in points; finite and positive.
    pub height: f32,
}

/// Geometry of one worksheet page in points, measured from the top-left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Page {
    /// Page width in points; finite and positive.
    pub width: f32,
    /// Page height in points; finite and positive.
    pub height: f32,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            width: DEFAULT_PAGE_WIDTH_PT,
            height: DEFAULT_PAGE_HEIGHT_PT,
        }
    }
}

/// Points in one centimetre.
pub const POINTS_PER_CM: f32 = 72.0 / 2.54;

/// Whether `page` is one of Mathcad Prime's US paper sizes (Letter, Legal,
/// Ledger) in either orientation. Any other page counts as metric, as there.
pub fn is_us_paper(page: Page) -> bool {
    let (short, long) = if page.width <= page.height {
        (page.width, page.height)
    } else {
        (page.height, page.width)
    };
    [(612.0, 792.0), (612.0, 1008.0), (792.0, 1224.0)]
        .iter()
        .any(|(width, height): &(f32, f32)| {
            (short - width).abs() < 1.0 && (long - height).abs() < 1.0
        })
}

/// Preferred display unit system stored in legacy worksheet settings.
///
/// The full Mathcad unit-system model (SI, USCS, CGS, None, and custom
/// overrides) lives in `mathcrab_units::UnitSystem`; this v0 enum is kept
/// unchanged for `.mcrab` backwards compatibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnitSystem {
    /// SI units.
    #[default]
    Si,
    /// US customary units.
    Us,
    /// CGS units.
    Cgs,
}

/// Worksheet-wide presentation settings persisted in `.mcrab` files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Preferred display unit system.
    pub unit_system: UnitSystem,
    /// Whether displayed results include their units.
    pub show_units: bool,
    /// Number of significant digits used when displaying numeric results (`1..=15`).
    pub precision: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            unit_system: UnitSystem::Si,
            show_units: true,
            precision: 4,
        }
    }
}

/// Default starting page number for [`HeaderFooterSet`].
pub const DEFAULT_STARTING_PAGE_NUMBER: u32 = 1;

/// Dynamic field tokens supported in worksheet headers and footers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderFooterField {
    /// Current page number (`PageNumber`).
    PageNumber,
    /// Total number of pages, adjusted by
    /// [`HeaderFooterSet::total_pages_offset`] (`TotalPages`).
    TotalPages,
    /// File name of the saved worksheet (`FileName`).
    FileName,
    /// File path of the saved worksheet (`FilePath`).
    FilePath,
    /// Date the worksheet was saved (`SavedDate`).
    SavedDate,
}

impl HeaderFooterField {
    /// Canonical `.mcrab` token for this field.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PageNumber => "page_number",
            Self::TotalPages => "total_pages",
            Self::FileName => "file_name",
            Self::FilePath => "file_path",
            Self::SavedDate => "saved_date",
        }
    }

    /// Parse a canonical `.mcrab` field token.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "page_number" => Some(Self::PageNumber),
            "total_pages" => Some(Self::TotalPages),
            "file_name" => Some(Self::FileName),
            "file_path" => Some(Self::FilePath),
            "saved_date" => Some(Self::SavedDate),
            _ => None,
        }
    }
}

/// Inline content of one formatted header/footer paragraph.
#[derive(Debug, Clone, PartialEq)]
pub enum HeaderFooterRunContent {
    /// Styled literal text.
    Text(String),
    /// Dynamic field token expanded at display/save time.
    Field(HeaderFooterField),
    /// Inline math statement rendered from its linear source.
    Math(Statement),
}

/// One styled inline run inside a formatted header/footer paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterRun {
    /// Inline text, dynamic field or math statement.
    pub content: HeaderFooterRunContent,
    /// Character formatting applied to this run.
    pub style: crate::richtext::TextRunStyle,
}

impl HeaderFooterRun {
    /// Construct a run with explicit content and style.
    pub fn new(content: HeaderFooterRunContent, style: crate::richtext::TextRunStyle) -> Self {
        Self { content, style }
    }

    /// Construct a plain unformatted text run.
    pub fn plain_text(text: impl Into<String>) -> Self {
        Self {
            content: HeaderFooterRunContent::Text(text.into()),
            style: crate::richtext::TextRunStyle::default(),
        }
    }
}

/// Formatted header/footer paragraph with left, center or right alignment.
///
/// Unlike the legacy single-purpose [`HeaderFooterContent`] variants, runs keep
/// literal text, dynamic fields and inline math in one styled paragraph, so
/// fields can be placed inside a title or footer line rather than only as
/// separate list entries.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterRichText {
    /// Paragraph alignment inside the header/footer band.
    pub alignment: crate::richtext::TextAlignment,
    /// Ordered styled runs in reading order.
    pub runs: Vec<HeaderFooterRun>,
}

impl Default for HeaderFooterRichText {
    fn default() -> Self {
        Self {
            alignment: crate::richtext::TextAlignment::Left,
            runs: Vec::new(),
        }
    }
}

impl HeaderFooterRichText {
    /// Construct a formatted paragraph from explicit alignment and runs.
    pub fn new(alignment: crate::richtext::TextAlignment, runs: Vec<HeaderFooterRun>) -> Self {
        Self { alignment, runs }
    }
}

/// Content of one [`HeaderFooterItem`].
#[derive(Debug, Clone, PartialEq)]
pub enum HeaderFooterContent {
    /// Plain text preserved verbatim.
    Text(String),
    /// A math statement rendered in the header or footer.
    Math(Statement),
    /// Embedded or path-referenced image.
    Image(ImageContent),
    /// Dynamic field token expanded at display/save time.
    Field(HeaderFooterField),
    /// Formatted paragraph with alignment and styled inline fields/math.
    RichText(HeaderFooterRichText),
}

/// One item of a worksheet header or footer.
///
/// # Placement
///
/// [`position`](Self::position) is the item's top-left corner in points,
/// measured from the top-left corner of its **band**. A band spans the full
/// page width: the header band starts at the top page edge and is as tall as
/// the top margin, the footer band starts where the bottom margin begins and
/// ends at the bottom page edge. Header positions are therefore page
/// coordinates, like [`Region::pos`]; footer positions keep their distance to
/// the page body when the page height changes.
///
/// Items without a position flow: they share rows from the left margin in
/// reading order, as in files written before positions existed.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterItem {
    /// What the item shows.
    pub content: HeaderFooterContent,
    /// Top-left corner in band-local points, or `None` to flow.
    pub position: Option<Position>,
    /// Explicit box in points: the wrapping width of text and the drawn size
    /// of images. `None` uses the natural size.
    pub size: Option<Size>,
}

impl From<HeaderFooterContent> for HeaderFooterItem {
    fn from(content: HeaderFooterContent) -> Self {
        Self {
            content,
            position: None,
            size: None,
        }
    }
}

impl HeaderFooterItem {
    /// Flowing plain text.
    pub fn text(text: impl Into<String>) -> Self {
        HeaderFooterContent::Text(text.into()).into()
    }

    /// Flowing math statement.
    pub fn math(statement: Statement) -> Self {
        HeaderFooterContent::Math(statement).into()
    }

    /// Flowing image.
    pub fn image(image: ImageContent) -> Self {
        HeaderFooterContent::Image(image).into()
    }

    /// Flowing dynamic field.
    pub fn field(field: HeaderFooterField) -> Self {
        HeaderFooterContent::Field(field).into()
    }

    /// Flowing formatted paragraph.
    pub fn rich_text(rich: HeaderFooterRichText) -> Self {
        HeaderFooterContent::RichText(rich).into()
    }

    /// The same item with its top-left corner at band-local `(x, y)` points.
    #[must_use]
    pub fn at(mut self, x: f32, y: f32) -> Self {
        self.position = Some(Position { x, y });
        self
    }

    /// The same item with an explicit box.
    #[must_use]
    pub fn sized(mut self, width: f32, height: f32) -> Self {
        self.size = Some(Size { width, height });
        self
    }
}

/// Header/footer collections and pagination options.
///
/// Empty collections with `different_first_page == false`,
/// `starting_page_number == 1`, and `total_pages_offset == 0` are the
/// backwards-compatible default and are omitted from canonical `.mcrab`
/// output.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterSet {
    /// Regions shown in the regular page header, in reading order.
    pub header: Vec<HeaderFooterItem>,
    /// Regions shown in the regular page footer, in reading order.
    pub footer: Vec<HeaderFooterItem>,
    /// Regions shown in the first-page header when
    /// [`different_first_page`](Self::different_first_page) is `true`.
    pub first_page_header: Vec<HeaderFooterItem>,
    /// Regions shown in the first-page footer when
    /// [`different_first_page`](Self::different_first_page) is `true`.
    pub first_page_footer: Vec<HeaderFooterItem>,
    /// Whether the first page uses the dedicated header/footer collections.
    pub different_first_page: bool,
    /// Page number assigned to the first worksheet page, default `1`.
    pub starting_page_number: u32,
    /// Signed adjustment added to the total page count, default `0`.
    pub total_pages_offset: i32,
}

impl Default for HeaderFooterSet {
    fn default() -> Self {
        Self {
            header: Vec::new(),
            footer: Vec::new(),
            first_page_header: Vec::new(),
            first_page_footer: Vec::new(),
            different_first_page: false,
            starting_page_number: DEFAULT_STARTING_PAGE_NUMBER,
            total_pages_offset: 0,
        }
    }
}

/// Page rendering mode stored with worksheet presentation flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageViewMode {
    /// Paginated page view (default).
    #[default]
    Page,
    /// Continuous draft view.
    Draft,
}

impl PageViewMode {
    /// Canonical `.mcrab` token for this view mode.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Draft => "draft",
        }
    }

    /// Parse a canonical `.mcrab` view-mode token.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "page" => Some(Self::Page),
            "draft" => Some(Self::Draft),
            _ => None,
        }
    }
}

/// Worksheet grid spacing selection stored with page presentation flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridSize {
    /// Standard grid spacing (default).
    #[default]
    Standard,
    /// Fine grid spacing.
    Fine,
}

impl GridSize {
    /// Canonical `.mcrab` token for this grid size.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Fine => "fine",
        }
    }

    /// Parse a canonical `.mcrab` grid-size token.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "standard" => Some(Self::Standard),
            "fine" => Some(Self::Fine),
            _ => None,
        }
    }
}

/// Page presentation flags persisted under worksheet settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PagePresentation {
    /// Page or draft view mode, default [`PageViewMode::Page`].
    pub view_mode: PageViewMode,
    /// Grid size, default [`GridSize::Standard`].
    pub grid_size: GridSize,
    /// Whether page boundary frames are drawn, default `false`.
    pub show_page_frame: bool,
    /// Whether the header/footer layout grid is drawn, default `false`.
    pub show_hf_grid: bool,
    /// Whether every few lines of the grid are drawn darker, default `true`.
    pub show_major_grid: bool,
    /// Color of the paper as red, green and blue. `None` is the plain page,
    /// which follows the theme of the application.
    pub background: Option<[u8; 3]>,
}

impl Default for PagePresentation {
    fn default() -> Self {
        Self {
            view_mode: PageViewMode::default(),
            grid_size: GridSize::default(),
            show_page_frame: false,
            show_hf_grid: false,
            show_major_grid: true,
            background: None,
        }
    }
}

impl PagePresentation {
    /// The paper color as `#rrggbb`.
    pub fn background_html(&self) -> Option<String> {
        self.background
            .map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"))
    }

    /// Read a paper color from `#rrggbb` or `#aarrggbb`. A color that is not
    /// fully opaque is mixed with white, like on paper.
    pub fn parse_background(value: &str) -> Option<[u8; 3]> {
        let hex = value.trim().strip_prefix('#')?;
        if !hex.is_ascii() {
            return None;
        }
        let (alpha, hex) = match hex.len() {
            6 => ("ff", hex),
            8 => hex.split_at(2),
            _ => return None,
        };
        let alpha = u32::from(u8::from_str_radix(alpha, 16).ok()?);
        let mut color = [0; 3];
        for (index, channel) in color.iter_mut().enumerate() {
            let value = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
            let mixed = (u32::from(value) * alpha + 255 * (255 - alpha)) / 255;
            *channel = u8::try_from(mixed).unwrap_or(255);
        }
        Some(color)
    }
}

/// Page margins stored with a worksheet, in points.
///
/// Mathcad Prime keeps the margin type with the document
/// (`presentation10` `pageModel/@margin-type`), so worksheets carry their own
/// margins instead of relying on per-user preferences.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageMargins {
    /// Left margin in points.
    pub left: f32,
    /// Top margin in points.
    pub top: f32,
    /// Right margin in points.
    pub right: f32,
    /// Bottom margin in points.
    pub bottom: f32,
}

impl PageMargins {
    /// The same margin on all four sides.
    pub const fn uniform(margin: f32) -> Self {
        Self {
            left: margin,
            top: margin,
            right: margin,
            bottom: margin,
        }
    }

    /// Whether every margin is finite, non-negative, and within the maximum
    /// page dimension accepted by `.mcrab`.
    pub fn is_valid(&self) -> bool {
        [self.left, self.top, self.right, self.bottom]
            .iter()
            .all(|value| value.is_finite() && (0.0..=MAX_PAGE_DIMENSION_PT).contains(value))
    }
}

/// Supported embedded image encodings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    /// PNG image payload.
    Png,
    /// JPEG image payload.
    Jpeg,
}

impl ImageFormat {
    /// Canonical `.mcrab` token for this image format.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
        }
    }

    /// Parse a canonical `.mcrab` image-format token.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "png" => Some(Self::Png),
            "jpeg" | "jpg" => Some(Self::Jpeg),
            _ => None,
        }
    }
}

/// Source of an image region or header/footer image.
#[derive(Debug, Clone, PartialEq)]
pub enum ImageSource {
    /// Inline base64-encoded PNG or JPEG bytes.
    Embedded {
        /// Format of the decoded payload; must match the decoded magic bytes.
        format: ImageFormat,
        /// Strict standard base64 data (no whitespace or data URL prefix).
        base64: String,
    },
    /// Relative path reference to an image file next to the worksheet.
    ///
    /// The path must be relative, must not contain `.`/`..` traversal
    /// components or absolute prefixes, and is resolved from the worksheet's
    /// directory by consumers.
    Path(String),
}

/// Image region payload.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageContent {
    /// Embedded bytes or relative path reference.
    pub source: ImageSource,
    /// Displayed width in points; finite and positive.
    pub display_width: f32,
    /// Displayed height in points; finite and positive.
    pub display_height: f32,
    /// Whether layout preserves the source aspect ratio.
    pub preserve_aspect_ratio: bool,
}

/// Full-width collapsible area container.
///
/// Child regions are evaluated in reading order (by `y`, then `x`) even while
/// the area is collapsed. The area's own border flag is mirrored on
/// [`Region::show_border`]; both fields carry the same persisted
/// `show_border` value for area regions.
#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    /// Whether the area is visually collapsed.
    pub collapsed: bool,
    /// Whether the area border is shown.
    pub show_border: bool,
    /// Area height in points; finite, non-negative, and bounded.
    pub height: f32,
    /// Portable read-only/locked flag metadata.
    pub locked: bool,
    /// Optional portable protection hash or descriptor.
    pub protection_hash: Option<String>,
    /// Child regions in insertion order; evaluation uses their geometry.
    pub children: Vec<Region>,
}

/// Column definition for a [`TableData`] input table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableColumn {
    /// Named variable defined by this column; must be a valid identifier.
    pub name: String,
    /// Optional display unit symbol for the column.
    pub unit: Option<String>,
}

/// Input table defining column vectors in reading order.
#[derive(Debug, Clone, PartialEq)]
pub struct TableData {
    /// Column names and optional unit headers; at least one column.
    pub columns: Vec<TableColumn>,
    /// Numeric rows; every row has exactly `columns.len()` finite values.
    pub rows: Vec<Vec<f64>>,
}

impl TableData {
    /// Return the values of one zero-based column as a vector, or `None` when
    /// the column index is out of range.
    pub fn column_values(&self, column: usize) -> Option<Vec<f64>> {
        if column >= self.columns.len() {
            return None;
        }
        let mut values = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            values.push(*row.get(column)?);
        }
        Some(values)
    }
}

/// Role of a region inside a [`SolveBlock`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolveBlockRole {
    /// Guess value definition.
    Guess,
    /// Constraint equation or inequality.
    Constraint,
    /// Solver call region.
    Solver,
}

impl SolveBlockRole {
    /// Canonical `.mcrab` token for this role.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Guess => "guess",
            Self::Constraint => "constraint",
            Self::Solver => "solver",
        }
    }

    /// Parse a canonical `.mcrab` solve-block role token.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "guess" => Some(Self::Guess),
            "constraint" => Some(Self::Constraint),
            "solver" => Some(Self::Solver),
            _ => None,
        }
    }
}

/// Child entry of a [`SolveBlock`].
#[derive(Debug, Clone, PartialEq)]
pub struct SolveBlockChild {
    /// Role of the child within the solve block.
    pub role: SolveBlockRole,
    /// Nested region carrying the guess, constraint, or solver call.
    pub region: Region,
}

/// Solve block container holding guess, constraint, and solver regions.
#[derive(Debug, Clone, PartialEq)]
pub struct SolveBlock {
    /// Child regions in insertion order; evaluation uses their geometry.
    pub children: Vec<SolveBlockChild>,
}

/// Include reference to another `.mcrab` worksheet.
///
/// Definitions in the included worksheet are imported at this region's point
/// in reading order. Evaluation uses [`Region::disable_calc`] to skip a
/// disabled include.
#[derive(Debug, Clone, PartialEq)]
pub struct IncludeWorksheet {
    /// Safe relative path to the included `.mcrab` file.
    pub path: String,
    /// Definitions kept in this worksheet, used instead of the file.
    pub copy: Option<IncludeCopy>,
}

/// What an included worksheet defined when its copy was made.
#[derive(Debug, Clone, PartialEq)]
pub struct IncludeCopy {
    /// The definitions in calculation order.
    pub definitions: Vec<Statement>,
    /// The file and all files that it includes.
    pub files: Vec<IncludedFile>,
}

/// A file that a copy was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludedFile {
    /// Path relative to the folder of the worksheet, with `/` between parts.
    pub path: String,
    /// Fingerprint of the content, to notice changes.
    pub hash: u64,
}

impl IncludedFile {
    /// Remember a file with this content.
    pub fn new(path: String, content: &[u8]) -> Self {
        // FNV-1a; it has to stay the same because worksheets store it.
        let hash = content
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
            });
        Self { path, hash }
    }
}

/// Maximum number of rows a control offers to choose.
pub const MAX_CONTROL_ROWS: usize = 512;

/// Maximum number of value columns of a control with choices.
pub const MAX_CONTROL_COLUMNS: usize = 32;

/// Maximum UTF-8 byte length of a control variable label.
pub const MAX_CONTROL_LABEL_LEN: usize = 256;

/// Maximum UTF-8 byte length of a TextBox value string.
pub const MAX_CONTROL_TEXT_LEN: usize = 1024;

/// Orientation of a Slider control region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SliderOrientation {
    /// Horizontal slider (default).
    #[default]
    Horizontal,
    /// Vertical slider.
    Vertical,
}

impl SliderOrientation {
    /// Canonical `.mcrab` token.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
        }
    }

    /// Parse a canonical orientation token.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "horizontal" => Some(Self::Horizontal),
            "vertical" => Some(Self::Vertical),
            _ => None,
        }
    }
}

/// How a control offers its choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChoiceStyle {
    /// Only the chosen row is visible; a click opens the others.
    DropDown,
    /// Several rows are visible in a box that scrolls.
    List,
    /// All rows are visible with a round button each.
    Radio,
}

/// One value column of a control with choices.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChoiceColumn {
    /// Heading of the column, or empty.
    pub title: String,
    /// Optional engineering unit of every value in the column.
    pub unit: Option<String>,
}

/// One row a control offers to choose.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceRow {
    /// Text shown for the row.
    pub label: String,
    /// One value for each column; `None` where nothing was entered.
    pub values: Vec<Option<f64>>,
}

/// Interactive input-control payload bound to a worksheet variable.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum ControlKind {
    /// Numeric slider with bounds, step, orientation, and optional unit.
    Slider {
        /// Minimum bound.
        min: f64,
        /// Maximum bound.
        max: f64,
        /// Snap/step increment (greater than zero).
        step: f64,
        /// Horizontal or vertical presentation.
        orientation: SliderOrientation,
        /// Current value.
        value: f64,
        /// Optional engineering unit symbol.
        unit: Option<String>,
    },
    /// Check box that gives one of two values.
    CheckBox {
        /// Current checked state.
        checked: bool,
        /// Give the numbers `on` and `off` instead of `true` and `false`.
        as_number: bool,
        /// Number while the box is checked.
        on: f64,
        /// Number while the box is not checked.
        off: f64,
        /// Optional engineering unit symbol of both numbers.
        unit: Option<String>,
    },
    /// Drop-down, list box or radio buttons: a table to choose one row of.
    Choice {
        /// Presentation of the rows.
        style: ChoiceStyle,
        /// Value columns, at least one.
        columns: Vec<ChoiceColumn>,
        /// Rows, at least one.
        rows: Vec<ChoiceRow>,
        /// Currently selected row index.
        selected: usize,
    },
    /// Push button. Every press switches its value between 0 and 1, so that
    /// everything that depends on it is calculated again.
    Button {
        /// The value is 1.
        pressed: bool,
    },
    /// Field to type a value into.
    TextBox {
        /// Text currently shown in the input field.
        text: String,
        /// Give the text itself instead of the number it spells.
        as_text: bool,
        /// Optional engineering unit symbol.
        unit: Option<String>,
    },
}

/// Interactive worksheet input control bound to a worksheet variable.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlRegion {
    /// Worksheet variable defined by this control: a valid identifier, or
    /// empty while the control has no name and defines nothing.
    pub variable: String,
    /// Text beside the control, or empty.
    pub label: String,
    /// The `name :=` in front of the control is not shown.
    pub hide_name: bool,
    /// Control presentation and current value.
    pub kind: ControlKind,
}

impl ControlKind {
    /// Choices with one value each, all in the same unit.
    pub fn choice(
        style: ChoiceStyle,
        unit: Option<&str>,
        rows: &[(&str, f64)],
        selected: usize,
    ) -> Self {
        Self::Choice {
            style,
            columns: vec![ChoiceColumn {
                title: String::new(),
                unit: unit.map(str::to_string),
            }],
            rows: (rows.iter())
                .map(|(label, value)| ChoiceRow {
                    label: (*label).to_string(),
                    values: vec![Some(*value)],
                })
                .collect(),
            selected,
        }
    }
}

impl ControlRegion {
    /// Unit shown behind the value of a slider or an input field.
    pub fn shown_unit(&self) -> Option<&str> {
        match &self.kind {
            ControlKind::Slider { unit, .. }
            | ControlKind::TextBox {
                unit,
                as_text: false,
                ..
            } => unit
                .as_deref()
                .map(str::trim)
                .filter(|unit| !unit.is_empty()),
            _ => None,
        }
    }

    /// Canonical control kind token (`slider`, `checkbox`, `combobox`,
    /// `listbox`, `radiobutton`, `button` or `textbox`).
    pub fn control_kind_name(&self) -> &'static str {
        match self.kind {
            ControlKind::Slider { .. } => "slider",
            ControlKind::CheckBox { .. } => "checkbox",
            ControlKind::Choice { style, .. } => match style {
                ChoiceStyle::DropDown => "combobox",
                ChoiceStyle::List => "listbox",
                ChoiceStyle::Radio => "radiobutton",
            },
            ControlKind::Button { .. } => "button",
            ControlKind::TextBox { .. } => "textbox",
        }
    }

    /// Short readout of the currently selected label/value for display.
    pub fn value_readout(&self) -> String {
        match &self.kind {
            ControlKind::Slider {
                value,
                min,
                max,
                unit,
                ..
            } => {
                let clamped = value.clamp(*min, *max);
                format_with_unit(clamped, unit.as_deref())
            }
            ControlKind::CheckBox {
                checked,
                as_number,
                on,
                off,
                unit,
            } => {
                if *as_number {
                    format_with_unit(if *checked { *on } else { *off }, unit.as_deref())
                } else if *checked {
                    "true".to_string()
                } else {
                    "false".to_string()
                }
            }
            ControlKind::Button { pressed } => if *pressed { "1" } else { "0" }.to_string(),
            ControlKind::Choice { rows, selected, .. } => rows
                .get(*selected)
                .map_or_else(|| "(none)".to_string(), |row| row.label.clone()),
            ControlKind::TextBox {
                text,
                unit,
                as_text,
            } => match unit.as_deref().filter(|_| !as_text) {
                Some(unit) => format!("{text} {unit}"),
                None => text.clone(),
            },
        }
    }

    /// Build the worksheet definition source and AST that binds this control's
    /// variable when evaluated in reading order.
    ///
    /// Returns a diagnostic when the control has no name or carries an invalid
    /// unit, a non-finite value, an out-of-range selection, or unparseable TextBox
    /// text.
    pub fn definition_statement(&self) -> Result<(String, Statement), String> {
        if self.variable.is_empty() {
            return Err("the control has no name".into());
        }
        let (expr, value_text) = match &self.kind {
            ControlKind::Slider {
                min,
                max,
                value,
                unit,
                ..
            } => {
                if !min.is_finite() || !max.is_finite() || min >= max {
                    return Err("slider bounds must be finite with min < max".into());
                }
                if !value.is_finite() {
                    return Err("slider value must be finite".into());
                }
                numeric_expr(value.clamp(*min, *max), unit.as_deref())?
            }
            ControlKind::CheckBox {
                checked,
                as_number,
                on,
                off,
                unit,
            } => {
                if *as_number {
                    numeric_expr(if *checked { *on } else { *off }, unit.as_deref())?
                } else {
                    (
                        Expr::Bool(*checked),
                        if *checked { "true" } else { "false" }.to_string(),
                    )
                }
            }
            ControlKind::Button { pressed } => {
                numeric_expr(if *pressed { 1.0 } else { 0.0 }, None)?
            }
            ControlKind::Choice {
                columns,
                rows,
                selected,
                ..
            } => {
                let row = rows
                    .get(*selected)
                    .ok_or_else(|| "no row is chosen".to_string())?;
                choice_expr(columns, row)?
            }
            ControlKind::TextBox {
                text,
                as_text: true,
                ..
            } => text_expr(text),
            ControlKind::TextBox { text, unit, .. } => {
                let trimmed = text.trim();
                let value: f64 = trimmed
                    .parse()
                    .map_err(|_| format!("text box value {trimmed:?} is not a number"))?;
                if !value.is_finite() {
                    return Err("text box value must be finite".into());
                }
                numeric_expr(value, unit.as_deref())?
            }
        };
        let source = format!("{} := {value_text}", self.variable);
        Ok((
            source,
            Statement::Define {
                name: self.variable.clone(),
                expr,
            },
        ))
    }
}

/// Validate a control unit specification such as `kN`, `MPa`, `cm^2`, or
/// `N/mm^2`.
///
/// Every base symbol must resolve through [`lookup_unit_info`]; integer
/// exponents use `^` and products/quotients use `*`/`·` and `/`. Returns the
/// unchanged trimmed specification on success.
pub fn validate_control_unit_symbol(spec: &str) -> Result<String, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("unit symbol must not be empty".into());
    }
    if trimmed.len() > 64 || trimmed.chars().any(char::is_whitespace) {
        return Err(format!("invalid unit symbol {spec:?}"));
    }
    let _ = unit_spec_expr(trimmed)?;
    Ok(trimmed.to_string())
}

/// `value` given in the unit `from`, expressed in the unit `to`.
fn convert_control_value(value: f64, from: Option<&str>, to: Option<&str>) -> Result<f64, String> {
    let ratio = Expr::Binary {
        op: BinOp::Div,
        lhs: Box::new(numeric_expr(value, from)?.0),
        rhs: Box::new(numeric_expr(1.0, to)?.0),
    };
    match mathcrab_core::Environment::new().eval(&ratio) {
        Ok(mathcrab_core::Value::Number(number)) if number.re().is_finite() => {
            // Without the noise of the conversion.
            let value = number.re();
            Ok(format!("{value:.12e}").parse().unwrap_or(value))
        }
        _ => Err("the values of a column need units of the same kind".into()),
    }
}

/// Expression for a control unit specification, for typesetting it.
pub fn control_unit_expr(spec: &str) -> Option<Expr> {
    unit_spec_expr(spec.trim()).ok()
}

fn unit_spec_expr(spec: &str) -> Result<Expr, String> {
    let mut numerator: Vec<Expr> = Vec::new();
    let mut denominator: Vec<Expr> = Vec::new();
    let mut in_denominator = false;
    for (index, part) in spec.split('/').enumerate() {
        if index > 0 {
            if in_denominator {
                return Err(format!("invalid unit symbol {spec:?}: repeated '/'"));
            }
            in_denominator = true;
        }
        if part.is_empty() {
            return Err(format!("invalid unit symbol {spec:?}"));
        }
        for factor in part.split(['*', '·']) {
            let expr = unit_factor_expr(factor, spec)?;
            if in_denominator {
                denominator.push(expr);
            } else {
                numerator.push(expr);
            }
        }
    }
    let mut terms = numerator.into_iter();
    let mut expr = terms
        .next()
        .ok_or_else(|| format!("invalid unit symbol {spec:?}"))?;
    for term in terms {
        expr = Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(expr),
            rhs: Box::new(term),
        };
    }
    for term in denominator {
        expr = Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(expr),
            rhs: Box::new(term),
        };
    }
    Ok(expr)
}

fn unit_factor_expr(factor: &str, spec: &str) -> Result<Expr, String> {
    if factor.is_empty() {
        return Err(format!("invalid unit symbol {spec:?}"));
    }
    let (symbol, exponent) = match factor.split_once('^') {
        Some((symbol, raw)) => {
            let exponent: i32 = raw
                .parse()
                .map_err(|_| format!("invalid unit exponent in {spec:?}"))?;
            if exponent == 0 || !(-6..=6).contains(&exponent) {
                return Err(format!("unit exponent out of range in {spec:?}"));
            }
            (symbol, Some(exponent))
        }
        None => (factor, None),
    };
    if lookup_unit_info(symbol).is_none() {
        return Err(format!("unknown unit symbol {symbol:?}"));
    }
    let base = Expr::Ident(symbol.to_string());
    match exponent {
        Some(exponent) => Ok(Expr::Binary {
            op: BinOp::Pow,
            lhs: Box::new(base),
            rhs: Box::new(Expr::Number(f64::from(exponent))),
        }),
        None => Ok(base),
    }
}

fn text_expr(text: &str) -> (Expr, String) {
    let quoted = text.replace('\\', "\\\\").replace('"', "\\\"");
    (Expr::String(text.to_string()), format!("\"{quoted}\""))
}

/// Value of a chosen row: its number, a vector if there are several columns,
/// or its text if there is one column and it is empty.
fn choice_expr(columns: &[ChoiceColumn], row: &ChoiceRow) -> Result<(Expr, String), String> {
    if let ([_], [None]) = (columns, row.values.as_slice()) {
        return Ok(text_expr(&row.label));
    }
    let mut cells = Vec::with_capacity(columns.len());
    let mut texts = Vec::with_capacity(columns.len());
    for (column, value) in columns.iter().zip(&row.values) {
        let value = value.ok_or_else(|| format!("“{}” has an empty value", row.label))?;
        let (cell, text) = numeric_expr(value, column.unit.as_deref())?;
        cells.push(cell);
        texts.push(text);
    }
    match (cells.pop(), cells.is_empty()) {
        (Some(cell), true) => Ok((cell, texts.concat())),
        (Some(cell), false) => {
            cells.push(cell);
            Ok((Expr::Vector(cells), format!("[{}]", texts.join("; "))))
        }
        (None, _) => Err("the control has no value column".into()),
    }
}

fn numeric_expr(value: f64, unit: Option<&str>) -> Result<(Expr, String), String> {
    if !value.is_finite() {
        return Err("numeric value must be finite".into());
    }
    let value = if value == 0.0 { 0.0 } else { value };
    let number = Expr::Number(value);
    match unit.map(str::trim).filter(|unit| !unit.is_empty()) {
        Some(symbol) => {
            let unit_expr = unit_spec_expr(symbol)?;
            let expr = Expr::Binary {
                op: BinOp::Mul,
                lhs: Box::new(number),
                rhs: Box::new(unit_expr),
            };
            Ok((expr, format_with_unit(value, Some(symbol))))
        }
        None => Ok((number, format_with_unit(value, None))),
    }
}

fn format_with_unit(value: f64, unit: Option<&str>) -> String {
    let normalized = if value == 0.0 { 0.0 } else { value };
    let number = if (normalized - normalized.round()).abs() < 1e-12 {
        format!("{}", normalized.round() as i64)
    } else {
        format!("{normalized}")
    };
    match unit.map(str::trim).filter(|unit| !unit.is_empty()) {
        Some(symbol) => format!("{number} {symbol}"),
        None => number,
    }
}

/// Free-form provenance/annotation map preserved by `.mcrab` save/load.
///
/// Values are any valid JSON value; keys are sorted in canonical output.
pub type Metadata = serde_json::Map<String, serde_json::Value>;

/// Default X/Y axis span for a newly inserted XY plot, matching Mathcad
/// Prime's linear axis defaults (`-10..10`).
pub const DEFAULT_XY_AXIS_RANGE: (f64, f64) = (-10.0, 10.0);

/// Default angular span for a newly inserted polar plot, in degrees.
pub const DEFAULT_POLAR_ANGLE_RANGE: (f64, f64) = (0.0, 360.0);

/// Inline axis limit expressions displayed as editable placeholders on a plot
/// region. Each field stores an expression (not a number); the plot bridge
/// resolves it against the worksheet environment at evaluation time.
///
/// For XY plots `x_*` addresses the primary X axis and `y_*` the primary Y
/// axis. For polar plots `x_*` addresses the angular axis and `y_*` the radial
/// axis, mirroring the plot engine's primary axis layout.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlotAxisExpressions {
    /// Expression overriding the primary X (or angular) minimum.
    pub x_min: Option<String>,
    /// Expression overriding the primary X (or angular) maximum.
    pub x_max: Option<String>,
    /// Expression overriding the primary X (or angular) second-tick step.
    pub x_tick_step: Option<String>,
    /// Expression overriding the primary Y (or radial) minimum.
    pub y_min: Option<String>,
    /// Expression overriding the primary Y (or radial) maximum.
    pub y_max: Option<String>,
    /// Expression overriding the primary Y (or radial) second-tick step.
    pub y_tick_step: Option<String>,
}

impl PlotAxisExpressions {
    /// True when no axis limit expression override is set.
    pub fn is_empty(&self) -> bool {
        self.x_min.is_none()
            && self.x_max.is_none()
            && self.x_tick_step.is_none()
            && self.y_min.is_none()
            && self.y_max.is_none()
            && self.y_tick_step.is_none()
    }
}

/// Persisted 2D XY or polar plot region payload.
///
/// The embedded [`Plot`] owns the plot kind, title, axes, traces, markers,
/// gridline, background and legend settings from `mathcrab-plot`. The
/// surrounding fields carry Mathcad plot-region presentation state and the
/// inline axis placeholders edited directly on the worksheet canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotRegion {
    /// Plot model evaluated by `mathcrab-plot`.
    pub plot: Plot,
    /// Shared inline X-axis (or polar θ-axis) expression placeholder.
    ///
    /// Empty or `None` means the default independent variable (`x` for XY,
    /// `theta` for polar). Simple identifiers become the sampling parameter
    /// for function traces.
    pub x_expression: Option<String>,
    /// Whether inline axis-expression placeholders are shown on the canvas
    /// (Mathcad `show-axis-expressions`), default `true`.
    pub show_axis_expressions: bool,
    /// Whether the XY plot uses equal axis scales (Mathcad `equal-scale`),
    /// default `false`.
    pub equal_scale: bool,
    /// Inline axis min/max/second-tick expression placeholders.
    pub axis_expressions: PlotAxisExpressions,
}

impl PlotRegion {
    /// Plot over the values the worksheet already gives the X-axis expression.
    ///
    /// Prime traces `y(x)` against exactly the points of a range variable or
    /// vector named on the X axis, and only falls back to a `-10..10` QuickPlot
    /// when that name is undefined. The default limits then give way to the data.
    /// `plot` is the working copy of [`Self::plot`] about to be evaluated.
    pub fn bind_defined_abscissa(&self, env: &mathcrab_core::Environment, plot: &mut Plot) {
        if plot.kind != PlotKind::Xy {
            return;
        }
        let source = self
            .x_expression
            .as_deref()
            .map(str::trim)
            .filter(|source| !source.is_empty())
            .unwrap_or("x");
        let Ok(expr) = mathcrab_plot::parse_expression(source) else {
            return;
        };
        if !matches!(
            env.eval(&expr),
            Ok(mathcrab_core::Value::Range(_) | mathcrab_core::Value::Vector(_))
        ) {
            return;
        }
        let mut bound = false;
        for trace in &mut plot.traces {
            if trace.x_expr.is_none() && trace.domain == mathcrab_plot::TraceDomain::Auto {
                trace.x_expr = Some(source.to_string());
                bound = true;
            }
        }
        if !bound {
            return;
        }
        let (min, max) = DEFAULT_XY_AXIS_RANGE;
        for axis in &mut plot.x_axes {
            if (axis.min, axis.max) == (Some(min), Some(max)) {
                axis.min = None;
                axis.max = None;
            }
        }
    }

    /// Wrap a plot model as a worksheet plot region with default presentation.
    pub fn new(plot: Plot) -> Self {
        Self {
            plot,
            x_expression: None,
            show_axis_expressions: true,
            equal_scale: false,
            axis_expressions: PlotAxisExpressions::default(),
        }
    }

    /// Create an empty XY plot with Mathcad Prime defaults: linear X range
    /// `-10..10`, auto-ranged Y, a single empty trace slot, axis labels and axes through
    /// zero.
    pub fn xy() -> Self {
        let mut plot = Plot::xy();
        plot.x_axes = vec![
            AxisSpec::new()
                .with_range(DEFAULT_XY_AXIS_RANGE.0, DEFAULT_XY_AXIS_RANGE.1)
                .with_label("x")
                .with_style(AxisStyle::Crossed),
        ];
        plot.y_axes = vec![
            AxisSpec::new()
                .with_label("y")
                .with_style(AxisStyle::Crossed),
        ];
        Self::new(plot)
    }

    /// Create an empty polar plot with Mathcad Prime defaults: angular range
    /// `0..360 deg`, auto-ranged radial axis, and axis labels.
    pub fn polar() -> Self {
        let mut plot = Plot::polar();
        plot.x_axes = vec![
            AxisSpec::new()
                .with_range(DEFAULT_POLAR_ANGLE_RANGE.0, DEFAULT_POLAR_ANGLE_RANGE.1)
                .with_scale(mathcrab_plot::AxisScale::Linear)
                .with_unit("deg")
                .with_label("θ"),
        ];
        plot.y_axes = vec![AxisSpec::new().with_label("r")];
        Self::new(plot)
    }

    /// Create an empty contour plot with Mathcad Prime defaults: linear
    /// ranges `-10..10` on X and Y, labels, and default contour options.
    pub fn contour() -> Self {
        let mut plot = Plot::contour();
        plot.x_axes = vec![
            AxisSpec::new()
                .with_range(DEFAULT_XY_AXIS_RANGE.0, DEFAULT_XY_AXIS_RANGE.1)
                .with_label("x"),
        ];
        plot.y_axes = vec![
            AxisSpec::new()
                .with_range(DEFAULT_XY_AXIS_RANGE.0, DEFAULT_XY_AXIS_RANGE.1)
                .with_label("y"),
        ];
        Self::new(plot)
    }

    /// Create an empty 3D plot with auto-ranged X/Y axes, a default Z axis,
    /// and default camera/surface options.
    pub fn plot3d() -> Self {
        let mut plot = Plot::plot3d();
        plot.x_axes = vec![AxisSpec::new().with_label("x")];
        plot.y_axes = vec![AxisSpec::new().with_label("y")];
        Self::new(plot)
    }

    /// Plot kind (`Xy`, `Polar`, `Contour`, or `Plot3D`).
    pub fn kind(&self) -> PlotKind {
        self.plot.kind
    }

    /// Mutable access to the primary X (or angular) axis specification.
    pub fn primary_x_axis_mut(&mut self) -> Option<&mut AxisSpec> {
        self.plot.x_axes.first_mut()
    }

    /// Mutable access to the primary Y (or radial) axis specification.
    pub fn primary_y_axis_mut(&mut self) -> Option<&mut AxisSpec> {
        self.plot.y_axes.first_mut()
    }
}

/// Content of a worksheet region.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum RegionKind {
    /// A math statement evaluated in reading order.
    Math(Statement),
    /// Free-form text preserved verbatim.
    Text(String),
    /// Styled rich text with optional inline embedded math.
    RichText(RichTextDocument),
    /// Full-width collapsible area containing child regions.
    Area(Area),
    /// Embedded or path-referenced image.
    Image(ImageContent),
    /// Input table defining column vectors in reading order.
    Table(TableData),
    /// Solve block container for guesses, constraints, and solver calls.
    SolveBlock(SolveBlock),
    /// Include another `.mcrab` worksheet at this point in reading order.
    Include(IncludeWorksheet),
    /// Interactive input control (slider, checkbox, combo box, text box,
    /// radio group) binding a worksheet variable.
    Control(ControlRegion),
    /// Interactive 2D XY or polar plot region.
    Plot(PlotRegion),
}

/// A positioned worksheet region with a stable unique identifier.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    /// Unique, stable region identifier assigned by the worksheet.
    pub id: u64,
    /// Position on the region's page in points.
    pub pos: Position,
    /// Math or text content of the region.
    pub kind: RegionKind,
    /// Disable evaluation of this region (Mathcad `disable-calc`), default `false`.
    pub disable_calc: bool,
    /// Draw a border around this region (Mathcad `show-border`), default `false`.
    pub show_border: bool,
    /// Enable symbolic optimization for this region (Mathcad `optimize`),
    /// default `false`.
    pub optimize: bool,
    /// Optional per-region display unit symbol.
    pub display_unit: Option<String>,
    /// Optional per-region result-format override.
    pub result_format: Option<ResultFormatOverride>,
    /// Formatting of this region's math where it differs from
    /// [`Worksheet::math_format`].
    pub math_format: MathFormat,
    /// Name that links lead to (Mathcad `tag`), see [`Worksheet::set_tag`].
    pub tag: Option<String>,
}

/// One math-bearing item in worksheet reading or evaluation order.
///
/// A worksheet's [`Worksheet::reading_order_math`] and
/// [`Worksheet::evaluation_order_math`] streams flatten top-level math regions
/// and inline [`RegionKind::RichText`] embedded math into the single order in
/// which worksheet evaluation and dependency tracking must process them.
/// Embedded math is yielded at its exact paragraph and inline position inside
/// its enclosing text region.
#[derive(Debug, Clone, PartialEq)]
pub enum ReadingOrderItem<'a> {
    /// A math region's statement.
    MathRegion {
        /// Enclosing worksheet region; [`Region::kind`] is [`RegionKind::Math`].
        region: &'a Region,
        /// Statement AST to evaluate.
        statement: &'a Statement,
    },
    /// An inline embedded math statement inside a rich text region.
    EmbeddedMath {
        /// Enclosing rich text region whose kind is [`RegionKind::RichText`].
        region: &'a Region,
        /// Zero-based paragraph index containing the embedded math.
        paragraph: usize,
        /// Zero-based inline index within the paragraph.
        inline: usize,
        /// Stable embedded math identifier from the inline node.
        id: u64,
        /// Statement AST to evaluate.
        statement: &'a Statement,
    },
    /// One input-table column imported as a synthetic vector definition.
    TableColumn {
        /// Enclosing input table region; [`Region::kind`] is [`RegionKind::Table`].
        region: &'a Region,
        /// Zero-based column index in the table.
        column: usize,
        /// Synthetic `name := [values...]` definition for the column.
        statement: Statement,
    },
}

impl<'a> ReadingOrderItem<'a> {
    /// Stable identifier for this item: the region id for a math region or
    /// table column, or the embedded math id for an inline statement.
    pub fn id(&self) -> u64 {
        match self {
            Self::MathRegion { region, .. } | Self::TableColumn { region, .. } => region.id,
            Self::EmbeddedMath { id, .. } => *id,
        }
    }

    /// Enclosing worksheet region.
    pub fn region(&self) -> &'a Region {
        match self {
            Self::MathRegion { region, .. }
            | Self::EmbeddedMath { region, .. }
            | Self::TableColumn { region, .. } => region,
        }
    }

    /// Statement AST to evaluate.
    pub fn statement(&self) -> &Statement {
        match self {
            Self::MathRegion { statement, .. } | Self::EmbeddedMath { statement, .. } => statement,
            Self::TableColumn { statement, .. } => statement,
        }
    }

    /// Embedded math id when this item is inline math, `None` for a math
    /// region or table column.
    pub fn embedded_math_id(&self) -> Option<u64> {
        match self {
            Self::EmbeddedMath { id, .. } => Some(*id),
            Self::MathRegion { .. } | Self::TableColumn { .. } => None,
        }
    }

    /// Zero-based paragraph index for embedded math items.
    pub fn paragraph(&self) -> Option<usize> {
        match self {
            Self::EmbeddedMath { paragraph, .. } => Some(*paragraph),
            Self::MathRegion { .. } | Self::TableColumn { .. } => None,
        }
    }

    /// Zero-based inline index for embedded math items.
    pub fn inline(&self) -> Option<usize> {
        match self {
            Self::EmbeddedMath { inline, .. } => Some(*inline),
            Self::MathRegion { .. } | Self::TableColumn { .. } => None,
        }
    }

    /// True when this item is an inline embedded math statement.
    pub fn is_embedded_math(&self) -> bool {
        matches!(self, Self::EmbeddedMath { .. })
    }
}

fn collect_reading_order_math<'a>(region: &'a Region, out: &mut Vec<ReadingOrderItem<'a>>) {
    match &region.kind {
        RegionKind::Math(statement) => out.push(ReadingOrderItem::MathRegion { region, statement }),
        RegionKind::RichText(document) => {
            for embedded in document.embedded_math() {
                if embedded.display_only {
                    continue;
                }
                out.push(ReadingOrderItem::EmbeddedMath {
                    region,
                    paragraph: embedded.paragraph,
                    inline: embedded.inline,
                    id: embedded.id,
                    statement: embedded.statement,
                });
            }
        }
        RegionKind::Table(table) => {
            for (column, definition) in table.columns.iter().enumerate() {
                let elements: Vec<Expr> = table
                    .rows
                    .iter()
                    .map(|row| {
                        let value = row.get(column).copied().unwrap_or(0.0);
                        let number = Expr::Number(if value.is_finite() { value } else { 0.0 });
                        if let Some(unit) = definition
                            .unit
                            .as_deref()
                            .map(str::trim)
                            .filter(|unit| !unit.is_empty())
                            && lookup_unit_info(unit).is_some()
                        {
                            Expr::Binary {
                                op: BinOp::Mul,
                                lhs: Box::new(number),
                                rhs: Box::new(Expr::Ident(unit.to_string())),
                            }
                        } else {
                            number
                        }
                    })
                    .collect();
                out.push(ReadingOrderItem::TableColumn {
                    region,
                    column,
                    statement: Statement::Define {
                        name: definition.name.clone(),
                        expr: Expr::Vector(elements),
                    },
                });
            }
        }
        _ => {}
    }
}

fn is_valid_position(pos: Position) -> bool {
    pos.x.is_finite() && pos.y.is_finite()
}

fn is_valid_page(page: Page) -> bool {
    page.width.is_finite()
        && page.height.is_finite()
        && page.width > 0.0
        && page.height > 0.0
        && page.width <= mcrab::MAX_PAGE_DIMENSION_PT
        && page.height <= mcrab::MAX_PAGE_DIMENSION_PT
}

impl Region {
    /// Regions directly inside this one.
    fn nested(&self) -> Vec<&Region> {
        match &self.kind {
            RegionKind::Area(area) => area.children.iter().collect(),
            RegionKind::SolveBlock(block) => block.children.iter().map(|c| &c.region).collect(),
            _ => Vec::new(),
        }
    }

    /// Whether `id` is this region or one at any depth inside it.
    pub fn contains(&self, id: u64) -> bool {
        self.id == id || self.nested().into_iter().any(|region| region.contains(id))
    }

    /// Ids of this region and of all regions inside it.
    pub fn ids(&self) -> Vec<u64> {
        let nested = self.nested().into_iter().flat_map(Region::ids);
        std::iter::once(self.id).chain(nested).collect()
    }
}

fn assign_nested_region_ids(kind: &mut RegionKind, next_id: &mut u64) -> Option<()> {
    match kind {
        RegionKind::RichText(document) => {
            for paragraph in &mut document.paragraphs {
                for inline in &mut paragraph.inlines {
                    if let InlineNode::EmbeddedMath { id, .. } = inline {
                        *id = *next_id;
                        *next_id = next_id.checked_add(1)?;
                    }
                }
            }
        }
        RegionKind::Area(area) => {
            for child in &mut area.children {
                child.id = *next_id;
                child.tag = None;
                *next_id = next_id.checked_add(1)?;
                assign_nested_region_ids(&mut child.kind, next_id)?;
            }
        }
        RegionKind::SolveBlock(block) => {
            for child in &mut block.children {
                child.region.id = *next_id;
                child.region.tag = None;
                *next_id = next_id.checked_add(1)?;
                assign_nested_region_ids(&mut child.region.kind, next_id)?;
            }
        }
        _ => {}
    }
    Some(())
}

/// A worksheet document.
///
/// The model always has at least one [`Page`] when created through
/// [`Worksheet::new`]/[`Worksheet::default`]. Region order is insertion order;
/// reading order is derived from geometry and never persisted.
///
/// Equality compares all document content and region metadata but ignores the
/// internal monotonic id allocator, which is not persisted in `.mcrab` and is
/// recomputed from the largest region id on load.
#[derive(Debug, Clone)]
pub struct Worksheet {
    /// Worksheet title; may be empty and is never trimmed.
    pub title: String,
    /// Page geometry; the index is the page number used by regions.
    pub pages: Vec<Page>,
    /// Worksheet-wide legacy v0 presentation settings.
    pub settings: Settings,
    /// Worksheet calculation options (`ORIGIN`, `TOL`, `CTOL`, behavior flags).
    pub calculation: CalculationSettings,
    /// Worksheet-wide default result-formatting schema.
    pub result_format: ResultFormat,
    /// Header/footer content and pagination options; omitted from canonical
    /// output when equal to [`HeaderFooterSet::default`].
    pub header_footer: HeaderFooterSet,
    /// Page presentation flags; omitted from canonical output when default.
    pub page_presentation: PagePresentation,
    /// Margins stored with the document; `None` (omitted from canonical
    /// output) means the consumer's page setup applies.
    pub page_margins: Option<PageMargins>,
    /// Whether the blocks have already been checked against the margins. A
    /// file without this mark may have blocks in its margins; its margins are
    /// made smaller when it is opened instead of moving them.
    pub margins_fitted: bool,
    /// Look of new text blocks; omitted from canonical output when default.
    pub text_defaults: TextDefaults,
    /// Named looks of paragraphs that the worksheet changes or adds. Use
    /// [`Worksheet::set_text_style`] to change the text along with a style.
    pub text_styles: TextStyles,
    /// Look of all math; omitted from canonical output when default.
    pub math_format: MathFormat,
    /// Spell check of the text; omitted from canonical output when default.
    pub spelling: SpellingSettings,
    /// Free-form provenance/annotation map; omitted from canonical output when empty.
    pub metadata: Metadata,
    pub(crate) region_sizes: BTreeMap<u64, Size>,
    pub(crate) region_pages: BTreeMap<u64, usize>,
    pub(crate) regions: Vec<Region>,
    pub(crate) next_id: u64,
}

impl Default for Worksheet {
    fn default() -> Self {
        Self {
            title: String::new(),
            pages: vec![Page::default()],
            settings: Settings::default(),
            calculation: CalculationSettings::default(),
            result_format: ResultFormat::for_new_worksheets(),
            header_footer: HeaderFooterSet::default(),
            page_presentation: PagePresentation::default(),
            page_margins: None,
            margins_fitted: false,
            text_defaults: TextDefaults::default(),
            spelling: SpellingSettings::default(),
            text_styles: TextStyles::default(),
            math_format: MathFormat::default(),
            metadata: Metadata::new(),
            region_sizes: BTreeMap::new(),
            region_pages: BTreeMap::new(),
            regions: Vec::new(),
            next_id: 0,
        }
    }
}

impl PartialEq for Worksheet {
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title
            && self.pages == other.pages
            && self.settings == other.settings
            && self.calculation == other.calculation
            && self.result_format == other.result_format
            && self.header_footer == other.header_footer
            && self.page_presentation == other.page_presentation
            && self.page_margins == other.page_margins
            && self.text_defaults == other.text_defaults
            && self.text_styles == other.text_styles
            && self.math_format == other.math_format
            && self.spelling == other.spelling
            && self.metadata == other.metadata
            && self.region_sizes == other.region_sizes
            && self.region_pages == other.region_pages
            && self.regions == other.regions
    }
}

impl Worksheet {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    /// Append a region at `pos` and return its freshly assigned unique id.
    ///
    /// Ids are allocated monotonically and are never reused after removal.
    /// Coordinates are validated during `.mcrab` serialization. For
    /// [`RegionKind::Area`] regions, the area's `show_border` flag initializes
    /// the region's common `show_border` field.
    pub fn add(&mut self, pos: Position, kind: RegionKind) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let show_border = match &kind {
            RegionKind::Area(area) => area.show_border,
            _ => false,
        };
        self.regions.push(Region {
            id,
            pos,
            kind,
            disable_calc: false,
            show_border,
            optimize: false,
            display_unit: None,
            result_format: None,
            math_format: MathFormat::default(),
            tag: None,
        });
        id
    }

    /// Allocate the next fresh region id without creating a region.
    ///
    /// Useful when constructing nested child regions for [`Area`] or
    /// [`SolveBlock`] containers; ids remain unique across the whole
    /// worksheet and are never reused after removal.
    pub fn allocate_region_id(&mut self) -> Option<u64> {
        let id = self.next_id;
        self.next_id = id.checked_add(1)?;
        Some(id)
    }

    /// Ensure future [`Self::add`]/[`Self::allocate_region_id`] ids are
    /// greater than `id`.
    ///
    /// Inline embedded math inside rich text regions shares the worksheet id
    /// space; callers assigning such ids outside the worksheet allocator use
    /// this so later region allocations cannot collide with them.
    pub fn reserve_id_through(&mut self, id: u64) {
        if let Some(next) = id.checked_add(1)
            && self.next_id < next
        {
            self.next_id = next;
        }
    }

    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// Look up a region by its stable id.
    pub fn region(&self, id: u64) -> Option<&Region> {
        self.regions.iter().find(|region| region.id == id)
    }

    /// Mutably look up a region by its stable id, e.g. to edit per-region
    /// flags, display unit, or result-format overrides.
    pub fn region_mut(&mut self, id: u64) -> Option<&mut Region> {
        self.regions.iter_mut().find(|region| region.id == id)
    }

    /// Replace the content kind of the region with `id`, returning the old kind.
    ///
    /// Position, size, page, and id are preserved. Returns `None` when no
    /// region with `id` exists.
    pub fn replace_region_kind(&mut self, id: u64, kind: RegionKind) -> Option<RegionKind> {
        let region = self.regions.iter_mut().find(|region| region.id == id)?;
        Some(std::mem::replace(&mut region.kind, kind))
    }

    /// Set the position of the region with `id` in points from the top-left.
    ///
    /// Returns `false` when no region with `id` exists or either coordinate is
    /// non-finite (`NaN` or infinity); in both cases the worksheet is unchanged.
    pub fn set_region_position(&mut self, id: u64, pos: Position) -> bool {
        if !is_valid_position(pos) {
            return false;
        }
        let Some(region) = self.regions.iter_mut().find(|region| region.id == id) else {
            return false;
        };
        region.pos = pos;
        true
    }

    /// Translate the region with `id` by `(dx, dy)` points.
    ///
    /// Returns `false` without modifying the worksheet when no region with
    /// `id` exists, an offset is non-finite, or the resulting coordinate would
    /// be non-finite.
    pub fn move_region(&mut self, id: u64, dx: f32, dy: f32) -> bool {
        if !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        let Some(region) = self.regions.iter_mut().find(|region| region.id == id) else {
            return false;
        };
        let x = region.pos.x + dx;
        let y = region.pos.y + dy;
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        region.pos = Position { x, y };
        true
    }

    /// Remove the region with `id`, returning it if it existed.
    ///
    /// Any explicit size and page assignment for that id are removed with the
    /// region. The monotonic `next_id` counter is not decremented, so future
    /// ids never collide with previously handed-out ids.
    pub fn remove_region(&mut self, id: u64) -> Option<Region> {
        let index = self.regions.iter().position(|region| region.id == id)?;
        let region = self.regions.remove(index);
        self.region_pages.remove(&id);
        for id in region.ids() {
            self.region_sizes.remove(&id);
        }
        Some(region)
    }

    /// Duplicate the region with `id` and return the new region's id.
    ///
    /// The copy preserves content kind, position, explicit size, and page,
    /// and receives a fresh monotonically allocated id. Nested area/
    /// solve-block children and inline embedded math nodes are assigned fresh
    /// ids from the same monotonically allocated id space. Tags stay with the
    /// original. Returns `None` if
    /// no region with `id` exists or the id counter cannot allocate another id.
    pub fn duplicate_region(&mut self, id: u64) -> Option<u64> {
        let index = self.regions.iter().position(|region| region.id == id)?;
        let new_id = self.next_id;
        let mut next_id = new_id.checked_add(1)?;
        let source = self.regions[index].clone();
        let mut kind = source.kind.clone();
        assign_nested_region_ids(&mut kind, &mut next_id)?;
        let old_ids = source.ids();
        let page = self.region_pages.get(&id).copied().unwrap_or(0);
        self.regions.push(Region {
            id: new_id,
            pos: source.pos,
            kind,
            disable_calc: source.disable_calc,
            show_border: source.show_border,
            optimize: source.optimize,
            display_unit: source.display_unit,
            result_format: source.result_format,
            math_format: source.math_format,
            tag: None,
        });
        let new_ids = self.regions.last().map(Region::ids).unwrap_or_default();
        for (old, new) in old_ids.into_iter().zip(new_ids) {
            if let Some(size) = self.region_sizes.get(&old).copied() {
                self.region_sizes.insert(new, size);
            }
        }
        if page != 0 {
            self.region_pages.insert(new_id, page);
        }
        self.next_id = next_id;
        Some(new_id)
    }

    /// Regions in evaluation order: page index first, then geometry.
    pub fn in_reading_order(&self) -> Vec<&Region> {
        let mut v: Vec<&Region> = self.regions.iter().collect();
        v.sort_by(|a, b| {
            self.region_page(a.id)
                .cmp(&self.region_page(b.id))
                .then(a.pos.y.total_cmp(&b.pos.y))
                .then(a.pos.x.total_cmp(&b.pos.x))
        });
        v
    }

    /// All regions in full evaluation order, including children of
    /// [`RegionKind::Area`] and [`RegionKind::SolveBlock`] containers.
    ///
    /// Top-level and nested regions are ordered by page first, then `y`, then
    /// `x` with stable ties. Container children are visited in their own
    /// reading order immediately after their container regardless of an
    /// area's `collapsed` state, so collapsed regions are still evaluated.
    pub fn evaluation_order(&self) -> Vec<&Region> {
        fn sort_regions(mut regions: Vec<&Region>) -> Vec<&Region> {
            regions.sort_by(|a, b| {
                a.pos
                    .y
                    .total_cmp(&b.pos.y)
                    .then(a.pos.x.total_cmp(&b.pos.x))
            });
            regions
        }

        fn push_region<'a>(region: &'a Region, out: &mut Vec<&'a Region>) {
            out.push(region);
            match &region.kind {
                RegionKind::Area(area) => {
                    for child in sort_regions(area.children.iter().collect()) {
                        push_region(child, out);
                    }
                }
                RegionKind::SolveBlock(block) => {
                    let mut children: Vec<&Region> =
                        block.children.iter().map(|child| &child.region).collect();
                    children.sort_by(|a, b| {
                        a.pos
                            .y
                            .total_cmp(&b.pos.y)
                            .then(a.pos.x.total_cmp(&b.pos.x))
                    });
                    for child in children {
                        push_region(child, out);
                    }
                }
                _ => {}
            }
        }

        let mut out = Vec::new();
        for region in self.in_reading_order() {
            push_region(region, &mut out);
        }
        out
    }

    /// Math statements in reading order, expanding inline embedded math at
    /// its exact document position and input-table columns as definitions.
    ///
    /// Regions are ordered like [`Self::in_reading_order`] (page, then `y`,
    /// then `x`). Each [`RegionKind::Math`] yields a
    /// [`ReadingOrderItem::MathRegion`], each [`RegionKind::RichText`]
    /// yields one [`ReadingOrderItem::EmbeddedMath`] per embedded math inline
    /// in paragraph and inline order before the next region is visited, and
    /// each [`RegionKind::Table`] yields one [`ReadingOrderItem::TableColumn`]
    /// per column. Non-math regions are omitted.
    pub fn reading_order_math(&self) -> Vec<ReadingOrderItem<'_>> {
        let mut out = Vec::new();
        for region in self.in_reading_order() {
            collect_reading_order_math(region, &mut out);
        }
        out
    }

    /// Math statements in full evaluation order, expanding inline embedded
    /// math at its exact document position and input-table columns as
    /// definitions.
    ///
    /// Like [`Self::evaluation_order`], container children are visited in
    /// their own geometry order immediately after their container and inline
    /// embedded math inside rich text regions is expanded in paragraph/inline
    /// order at the rich text region's position. Global definitions are
    /// placed before every other item because Mathcad makes them visible
    /// across the entire worksheet.
    pub fn evaluation_order_math(&self) -> Vec<ReadingOrderItem<'_>> {
        let mut out = Vec::new();
        for region in self.evaluation_order() {
            collect_reading_order_math(region, &mut out);
        }
        // Global definitions (`≡`) are visible everywhere in a Mathcad
        // worksheet, including above the region that defines them.
        let mut global = Vec::new();
        let mut local = Vec::with_capacity(out.len());
        for item in out {
            if matches!(
                item.statement().base(),
                Statement::GlobalDefine { .. } | Statement::GlobalDefineDestructure { .. }
            ) {
                global.push(item);
            } else {
                local.push(item);
            }
        }
        global.extend(local);
        global
    }

    /// Region ids disabled from calculation, including descendants of disabled
    /// [`RegionKind::Area`] and [`RegionKind::SolveBlock`] containers.
    pub fn disabled_region_ids(&self) -> BTreeSet<u64> {
        fn collect(regions: &[Region], parent_disabled: bool, out: &mut BTreeSet<u64>) {
            for region in regions {
                let disabled = parent_disabled || region.disable_calc;
                if disabled {
                    out.insert(region.id);
                }
                match &region.kind {
                    RegionKind::Area(area) => collect(&area.children, disabled, out),
                    RegionKind::SolveBlock(block) => {
                        for child in &block.children {
                            collect(std::slice::from_ref(&child.region), disabled, out);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut out = BTreeSet::new();
        collect(&self.regions, false, &mut out);
        out
    }

    /// Append a page with the given geometry and return its zero-based index.
    ///
    /// Returns `None` without modifying the worksheet when `page` has a
    /// non-finite, non-positive, or oversized dimension (above
    /// [`mcrab::MAX_PAGE_DIMENSION_PT`]).
    pub fn add_page(&mut self, page: Page) -> Option<usize> {
        if !is_valid_page(page) {
            return None;
        }
        let index = self.pages.len();
        self.pages.push(page);
        Some(index)
    }

    /// Insert a page at zero-based `index`, moving it and all later pages with
    /// their regions one page on.
    ///
    /// Returns `None` without modifying the worksheet for an invalid page or an
    /// index past the end.
    pub fn insert_page(&mut self, index: usize, page: Page) -> Option<usize> {
        if !is_valid_page(page) || index > self.pages.len() {
            return None;
        }
        if index == 0 {
            // Regions of the first page have no entry.
            for region in &self.regions {
                self.region_pages.entry(region.id).or_insert(0);
            }
        }
        for at in self.region_pages.values_mut() {
            if *at >= index {
                *at += 1;
            }
        }
        self.pages.insert(index, page);
        Some(index)
    }

    /// Remove the page at zero-based `index`.
    ///
    /// Returns `false` without modifying the worksheet when `index` is out of
    /// range or it refers to the only remaining page; a worksheet always keeps
    /// at least one page.
    ///
    /// Regions are never dropped: regions on the removed page are relocated to
    /// the previous page (or page `0` when removing page `0`), and regions on
    /// pages after `index` shift down by one to follow their page.
    pub fn remove_page(&mut self, index: usize) -> bool {
        if index >= self.pages.len() || self.pages.len() <= 1 {
            return false;
        }
        self.region_pages.retain(|_, page| {
            if *page == index {
                let target = index.saturating_sub(1);
                if target == 0 {
                    return false;
                }
                *page = target;
                true
            } else if *page > index {
                *page -= 1;
                *page != 0
            } else {
                true
            }
        });
        self.pages.remove(index);
        true
    }

    /// Optional explicit size attached to the region with `id`, if any.
    pub fn region_size(&self, id: u64) -> Option<Size> {
        self.region_sizes.get(&id).copied()
    }

    /// Explicit sizes of a region and of everything inside it. They are
    /// forgotten with [`Self::remove_region`], so take them along when a
    /// region is only moved to another place in the worksheet.
    pub fn sizes_within(&self, region: &Region) -> Vec<(u64, Size)> {
        let sized = |id| Some((id, self.region_size(id)?));
        region.ids().into_iter().filter_map(sized).collect()
    }

    /// Set or clear the optional explicit size of an existing region, which
    /// may be inside an area.
    ///
    /// Returns `false` if no region with `id` exists. Values are stored as
    /// given for source compatibility; `.mcrab` serialization validates that
    /// explicit sizes are finite and strictly positive.
    pub fn set_region_size(&mut self, id: u64, size: Option<Size>) -> bool {
        if !self.regions.iter().any(|region| region.contains(id)) {
            return false;
        }
        match size {
            Some(size) => {
                self.region_sizes.insert(id, size);
            }
            None => {
                self.region_sizes.remove(&id);
            }
        }
        true
    }

    /// Zero-based page index of the region with `id`, if it exists.
    pub fn region_page(&self, id: u64) -> Option<usize> {
        self.regions
            .iter()
            .find(|region| region.id == id)
            .map(|_| self.region_pages.get(&id).copied().unwrap_or(0))
    }

    /// Move an existing region to a zero-based page index.
    ///
    /// Returns `false` if no region with `id` exists. The index is stored as
    /// given for source compatibility; `.mcrab` serialization validates that
    /// it lies within [`Worksheet::pages`].
    pub fn set_region_page(&mut self, id: u64, page: usize) -> bool {
        if !self.regions.iter().any(|region| region.id == id) {
            return false;
        }
        if page == 0 {
            self.region_pages.remove(&id);
        } else {
            self.region_pages.insert(id, page);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_order_is_top_down_then_left_right() {
        let mut ws = Worksheet::new("t");
        let c = ws.add(Position { x: 0.0, y: 50.0 }, RegionKind::Text("c".into()));
        let b = ws.add(Position { x: 100.0, y: 0.0 }, RegionKind::Text("b".into()));
        let a = ws.add(Position { x: 0.0, y: 0.0 }, RegionKind::Text("a".into()));
        let order: Vec<u64> = ws.in_reading_order().iter().map(|r| r.id).collect();
        assert_eq!(order, vec![a, b, c]);
    }

    #[test]
    fn region_metadata_helpers_track_existing_ids() {
        let mut ws = Worksheet::new("t");
        let id = ws.add(Position::default(), RegionKind::Text("x".into()));
        assert_eq!(ws.region_page(id), Some(0));
        assert!(ws.set_region_page(id, 2));
        assert_eq!(ws.region_page(id), Some(2));
        assert!(!ws.set_region_page(99, 1));
        let size = Size {
            width: 10.0,
            height: 20.0,
        };
        assert!(ws.set_region_size(id, Some(size)));
        assert_eq!(ws.region_size(id), Some(size));
        assert!(ws.set_region_size(id, None));
        assert_eq!(ws.region_size(id), None);
        assert!(!ws.set_region_size(99, Some(size)));
    }

    #[test]
    fn region_lookup_and_replace_kind_preserve_metadata() {
        let mut ws = Worksheet::new("t");
        let id = ws.add(Position { x: 1.0, y: 2.0 }, RegionKind::Text("one".into()));
        assert_eq!(ws.region(id).map(|r| r.id), Some(id));
        assert_eq!(ws.region(77), None);
        let size = Size {
            width: 30.0,
            height: 40.0,
        };
        assert!(ws.set_region_size(id, Some(size)));
        assert!(ws.set_region_page(id, 1));

        let replacement = RegionKind::Math(Statement::Evaluate(mathcrab_core::Expr::Bool(true)));
        let old = ws.replace_region_kind(id, replacement.clone());
        assert_eq!(old, Some(RegionKind::Text("one".into())));
        assert_eq!(ws.region(id).unwrap().kind, replacement);
        assert_eq!(ws.region(id).unwrap().pos, Position { x: 1.0, y: 2.0 });
        assert_eq!(ws.region_size(id), Some(size));
        assert_eq!(ws.region_page(id), Some(1));
        assert_eq!(
            ws.replace_region_kind(404, RegionKind::Text("x".into())),
            None
        );
        assert_eq!(ws.region_size(id), Some(size));
    }

    #[test]
    fn position_mutations_reject_non_finite_values_and_recompute_order() {
        let mut ws = Worksheet::new("t");
        let first = ws.add(Position { x: 0.0, y: 10.0 }, RegionKind::Text("a".into()));
        let second = ws.add(Position { x: 0.0, y: 0.0 }, RegionKind::Text("b".into()));
        assert_eq!(
            ws.in_reading_order()
                .iter()
                .map(|r| r.id)
                .collect::<Vec<_>>(),
            vec![second, first]
        );

        assert!(ws.set_region_position(first, Position { x: 5.0, y: -10.0 }));
        assert_eq!(ws.region(first).unwrap().pos, Position { x: 5.0, y: -10.0 });
        assert_eq!(
            ws.in_reading_order()
                .iter()
                .map(|r| r.id)
                .collect::<Vec<_>>(),
            vec![first, second]
        );

        for bad in [
            Position {
                x: f32::NAN,
                y: 0.0,
            },
            Position {
                x: 0.0,
                y: f32::INFINITY,
            },
            Position {
                x: f32::NEG_INFINITY,
                y: 0.0,
            },
        ] {
            assert!(!ws.set_region_position(first, bad));
            assert_eq!(ws.region(first).unwrap().pos, Position { x: 5.0, y: -10.0 });
        }
        assert!(!ws.set_region_position(999, Position::default()));

        assert!(ws.move_region(first, 2.5, 3.5));
        assert_eq!(ws.region(first).unwrap().pos, Position { x: 7.5, y: -6.5 });
        assert_eq!(
            ws.in_reading_order()
                .iter()
                .map(|r| r.id)
                .collect::<Vec<_>>(),
            vec![first, second]
        );
        for (dx, dy) in [
            (f32::NAN, 0.0),
            (0.0, f32::INFINITY),
            (f32::NEG_INFINITY, 0.0),
            (f32::INFINITY, 0.0),
        ] {
            assert!(!ws.move_region(first, dx, dy));
            assert_eq!(ws.region(first).unwrap().pos, Position { x: 7.5, y: -6.5 });
        }
        // An overflow to infinity is rejected as well.
        assert!(ws.set_region_position(
            first,
            Position {
                x: f32::MAX,
                y: 0.0
            }
        ));
        assert!(!ws.move_region(first, f32::MAX, 0.0));
        assert_eq!(
            ws.region(first).unwrap().pos,
            Position {
                x: f32::MAX,
                y: 0.0
            }
        );
        assert!(!ws.move_region(999, 1.0, 1.0));
    }

    #[test]
    fn remove_region_cleans_maps_and_ids_stay_monotonic() {
        let mut ws = Worksheet::new("t");
        let first = ws.add(Position::default(), RegionKind::Text("first".into()));
        let second = ws.add(Position::default(), RegionKind::Text("second".into()));
        let size = Size {
            width: 12.0,
            height: 34.0,
        };
        assert!(ws.set_region_size(first, Some(size)));
        assert!(ws.set_region_page(first, 1));

        let removed = ws.remove_region(first).unwrap();
        assert_eq!(removed.id, first);
        assert_eq!(removed.kind, RegionKind::Text("first".into()));
        assert_eq!(ws.region(first), None);
        assert_eq!(ws.region_size(first), None);
        assert_eq!(ws.region_page(first), None);
        assert_eq!(
            ws.region(second),
            Some(&Region {
                id: second,
                pos: Position::default(),
                kind: RegionKind::Text("second".into()),
                disable_calc: false,
                show_border: false,
                optimize: false,
                display_unit: None,
                result_format: None,
                math_format: MathFormat::default(),
                tag: None,
            })
        );
        assert_eq!(ws.remove_region(first), None);
        assert_eq!(ws.remove_region(999), None);

        let third = ws.add(Position::default(), RegionKind::Text("third".into()));
        assert_eq!(third, second + 1);
        assert_ne!(third, first);
        let ids: std::collections::BTreeSet<u64> = ws.regions().iter().map(|r| r.id).collect();
        assert_eq!(ids.len(), ws.regions().len());
    }

    #[test]
    fn duplicate_region_copies_metadata_with_fresh_ids() {
        let mut ws = Worksheet::new("t");
        assert_eq!(
            ws.add_page(Page {
                width: 300.0,
                height: 400.0,
            }),
            Some(1)
        );
        let source = ws.add(
            Position { x: 9.0, y: 18.0 },
            RegionKind::Math(Statement::Evaluate(mathcrab_core::Expr::Number(7.0))),
        );
        let size = Size {
            width: 50.0,
            height: 25.0,
        };
        assert!(ws.set_region_size(source, Some(size)));
        assert!(ws.set_region_page(source, 1));

        let copy = ws.duplicate_region(source).unwrap();
        assert_eq!(copy, source + 1);
        let copied = ws.region(copy).unwrap().clone();
        assert_eq!(copied.id, copy);
        assert_eq!(copied.pos, Position { x: 9.0, y: 18.0 });
        assert_eq!(copied.kind, ws.region(source).unwrap().kind);
        assert_eq!(ws.region_size(copy), Some(size));
        assert_eq!(ws.region_page(copy), Some(1));

        let next = ws.add(Position::default(), RegionKind::Text("next".into()));
        assert_eq!(next, copy + 1);
        assert_eq!(ws.duplicate_region(999), None);

        // Replacing the copy's kind does not affect the original.
        let original_kind = ws.region(source).unwrap().kind.clone();
        assert!(
            ws.replace_region_kind(copy, RegionKind::Text("changed".into()))
                .is_some()
        );
        assert_eq!(ws.region(source).unwrap().kind, original_kind);

        // Remove then duplicate: ids remain unique and monotonic.
        assert!(ws.remove_region(source).is_some());
        let second_copy = ws.duplicate_region(copy).unwrap();
        assert!(second_copy > next);
        let ids: std::collections::BTreeSet<u64> = ws.regions().iter().map(|r| r.id).collect();
        assert_eq!(ids.len(), ws.regions().len());
    }

    #[test]
    fn page_management_validates_geometry_and_never_drops_regions() {
        let mut ws = Worksheet::new("t");
        assert!(!ws.remove_page(0));
        assert_eq!(ws.pages.len(), 1);

        for bad in [
            Page {
                width: 0.0,
                height: 100.0,
            },
            Page {
                width: -1.0,
                height: 100.0,
            },
            Page {
                width: f32::NAN,
                height: 100.0,
            },
            Page {
                width: 100.0,
                height: f32::INFINITY,
            },
            Page {
                width: mcrab::MAX_PAGE_DIMENSION_PT + 1.0,
                height: 100.0,
            },
        ] {
            assert_eq!(ws.add_page(bad), None);
        }
        assert_eq!(ws.pages.len(), 1);

        let narrow = Page {
            width: 300.0,
            height: 500.0,
        };
        let landscape = Page {
            width: 800.0,
            height: 600.0,
        };
        assert_eq!(ws.add_page(narrow), Some(1));
        assert_eq!(ws.add_page(landscape), Some(2));
        assert_eq!(ws.pages, vec![Page::default(), narrow, landscape]);

        let on_zero = ws.add(Position::default(), RegionKind::Text("zero".into()));
        let on_one = ws.add(Position::default(), RegionKind::Text("one".into()));
        let on_two = ws.add(Position::default(), RegionKind::Text("two".into()));
        assert!(ws.set_region_page(on_one, 1));
        assert!(ws.set_region_page(on_two, 2));

        assert!(!ws.remove_page(3));
        assert!(!ws.remove_page(usize::MAX));
        assert!(ws.remove_page(1));

        // Removing page 1 relocates its regions to page 0 and shifts page 2 down.
        assert_eq!(ws.pages.len(), 2);
        assert_eq!(ws.pages[1], landscape);
        assert_eq!(ws.region_page(on_zero), Some(0));
        assert_eq!(ws.region_page(on_one), Some(0));
        assert_eq!(ws.region_page(on_two), Some(1));
        assert_eq!(ws.regions().len(), 3);
        assert_eq!(
            ws.region(on_two).unwrap().kind,
            RegionKind::Text("two".into())
        );

        // Removing page 0 relocates its regions to page 0 and shifts later pages.
        assert!(ws.remove_page(0));
        assert_eq!(ws.pages, vec![landscape]);
        assert_eq!(ws.region_page(on_zero), Some(0));
        assert_eq!(ws.region_page(on_one), Some(0));
        assert_eq!(ws.region_page(on_two), Some(0));
        assert_eq!(ws.regions().len(), 3);
        assert!(!ws.remove_page(0));
        assert_eq!(ws.pages.len(), 1);

        // Region sizes survive page removal untouched.
        assert!(ws.set_region_size(
            on_two,
            Some(Size {
                width: 10.0,
                height: 20.0,
            })
        ));
        assert_eq!(ws.add_page(narrow), Some(1));
        assert!(ws.set_region_page(on_two, 1));
        assert!(ws.remove_page(1));
        assert_eq!(ws.region_page(on_two), Some(0));
        assert_eq!(
            ws.region_size(on_two),
            Some(Size {
                width: 10.0,
                height: 20.0,
            })
        );
    }
}
