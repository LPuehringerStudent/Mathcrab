//! Native `.mcrab` worksheet save/load per RFC 0002.
//!
//! `.mcrab` is a single plain-text JSON document, UTF-8 encoded, with no BOM
//! and LF-only canonical output. The document carries its own header:
//!
//! ```json
//! {
//!   "format": "mathcrab.worksheet",
//!   "version": 0
//! }
//! ```
//!
//! # Mapping
//!
//! - Top-level fields, in canonical order: `format`, `version`, `title`,
//!   `pages`, `regions`, `settings`, optional `header_footer`, and optional
//!   `metadata` (omitted when empty). Region fields: `id`, `page`, `position`,
//!   optional `size`, optional per-region flags/formatting (`disable_calc`,
//!   `show_border`, `optimize`, `display_unit`, `result_format`,
//!   `math_format`, `tag`; each omitted
//!   when at its default/absent), `kind`, then the kind payload (`statement`
//!   for math, `text` for plain text, `rich_text` for styled rich text
//!   (`{"background":...?,"paragraphs":[...]}` with paragraph styles, runs, hyperlinks, and
//!   embedded math statements, with optional `"display_only": true` for
//!   display-only imported inline formulas), `collapsed`/`height`/`locked`/`children` for
//!   areas, `source`/`display_*` for images, `columns`/`rows` for tables,
//!   `children` for solve blocks, `path` for includes (with an optional `copy` of the definitions), and the full plot model
//!   (`plot_kind`, `title`, `x_expression`, axis styles/limits, traces,
//!   markers, gridlines, background, legend and inline axis expressions) for
//!   `plot`; page breaks have no payload).
//! - `settings` always emits the legacy v0 `unit_system`, `show_units`, and
//!   `precision` fields. Optional `calculation`, `result_format`, and
//!   `page_presentation` objects carry [`CalculationSettings`],
//!   [`crate::ResultFormat`], and [`crate::PagePresentation`]; they are
//!   omitted when equal to their defaults so existing v0 files keep
//!   byte-identical canonical output, and so is `text_defaults`
//!   ([`crate::TextDefaults`], with `style` and `background`) and
//!   `math_format` ([`crate::MathFormat`]) and `spelling`
//!   ([`crate::SpellingSettings`]). When present, missing subfields default
//!   to those same values.
//! - `header_footer` is omitted when equal to [`crate::HeaderFooterSet`]'s
//!   default; when present it stores the four item collections, pagination
//!   metadata, and text/math/image/dynamic-field items. Placed items add an
//!   optional band-local `position` and `size` (see
//!   [`crate::HeaderFooterItem`]), omitted when unset. Embedded images are
//!   strict base64 PNG/JPEG capped at [`MAX_IMAGE_BYTES`]; image and include
//!   paths must be safe relative paths. Nested area/solve-block children carry
//!   fully validated region objects without `page` or `size` fields.
//! - Regions are written sorted by ascending `id`; IDs are unique and stable.
//!   `Worksheet::next_id` is not stored and is recomputed as `max(id) + 1`
//!   (or `0` for an empty worksheet) when loading.
//! - `Statement::Define` is `{"kind":"define","name":...,"expr":...}`,
//!   `Statement::GlobalDefine` is
//!   `{"kind":"global_define","name":...,"expr":...}`,
//!   `Statement::DefineElements` is
//!   `{"kind":"define_elements","target":...,"expr":...}` with an `index` of a
//!   name or a call of `matcol` as `target`,
//!   `Statement::DefineDestructure` is
//!   `{"kind":"define_destructure","target":...,"expr":...}` with a matrix or
//!   vector of target identifiers or indexed elements as `target`,
//!   `Statement::GlobalDefineDestructure` is
//!   `{"kind":"global_define_destructure","target":...,"expr":...}`,
//!   `Statement::DefineFunction` is
//!   `{"kind":"define_function","name":...,"params":[...],"body":...}`,
//!   `Statement::SymbolicEval` is
//!   `{"kind":"symbolic_eval","expr":...,"keywords":[{"name":...,"arguments":[...]}],"hide_lhs":true?,"hide_keywords":true?}`
//!   (the hide flags are omitted when false), `Statement::SymbolicChain` is
//!   `{"kind":"symbolic_chain","base":...,"keywords":[...],"hide_lhs":true?,"hide_keywords":true?,"numeric":true?,"unit":...?}`
//!   with a definition or evaluation as `base`, `Statement::ShownDefinition` is
//!   `{"kind":"shown_definition","base":...,"unit":...?}` with a definition of
//!   a variable as `base`, and `Statement::Evaluate` is
//!   `{"kind":"evaluate","expr":...}`.
//! - Expressions are tagged with `kind`: `number`, `bool`, `string`,
//!   `affine_quantity`, `ident`, `neg`, `not`, `binary` (`op` one of `add`,
//!   `sub`, `mul`, `div`, `pow`), `compare` (`op` one of `eq`, `ne`, `lt`,
//!   `le`, `gt`, `ge`), `logical` (`op` one of `and`, `or`), `vector`
//!   (`items`), `matrix` (`rows`, `cols`, `data`), `range` (`start`, optional
//!   `next`, `end`), `index` (`target`, `indices`), `derivative` /
//!   `partial_derivative` (`var`, optional `order`, `body`), `integral`
//!   (`var`, `lower`, `upper`, `body`, `algorithm` one of `auto`, `adaptive`,
//!   `romberg`, `infinite`), `summation` / `product` (`var`, `bounds` with
//!   `kind` `bounds`/`range`, `body`), `gradient` (`vars`, `body`), `limit`
//!   (`var`, `target`, `direction` one of `two_sided`, `left`, `right`,
//!   `body`), `program` (`steps` array of program step objects), and `call`:
//!   `{"kind":"call","name":...,"args":[...]}`.
//! - Program steps are tagged with `kind`: `local_assign` (`target`, `expr`),
//!   `local_destructure` (`target`, `expr`),
//!   `if` (`condition`, `then_body`, `branches` of `else_if`/`also_if` objects
//!   with `condition` and `body`, optional `else_body`), `for` (`var`,
//!   `iterable`, `body`), `while` (`condition`, `body`), `try` (`body`,
//!   `on_error`), `break`, `continue`, `return` (`expr`), and `expr` (`expr`).
//! - Text regions preserve the exact UTF-8 string, including newlines,
//!   quotes, backslashes and non-ASCII characters. No trimming is performed.
//!   Plain `kind: "text"` regions remain byte-identical to earlier v0 output;
//!   rich text uses `kind: "rich_text"` with a `rich_text.paragraphs` array.
//!   Default paragraph/run style fields are omitted in canonical output.
//!   Hyperlink URLs, font families/sizes, HTML colors, embedded math ids, and
//!   embedded statement ASTs are strictly validated.
//! - `metadata` keys are sorted recursively in canonical output. No volatile
//!   fields are synthesized on save.
//!
//! # Strict validation and fail-closed behavior
//!
//! Invalid UTF-8, a UTF-8 BOM, malformed or non-strict JSON (including
//! duplicate object keys and trailing bytes after the root value), unknown
//! fields, unknown or reserved future region/AST tags, invalid identifiers,
//! non-finite/out-of-range numbers, duplicate region IDs, out-of-range pages,
//! and size/depth limits all return an [`McrabError`] without producing a
//! partial [`Worksheet`]. JSON is parsed and validated completely before a
//! worksheet is returned.
//!
//! Current limits: [`MAX_FILE_BYTES`], [`MAX_REGIONS`], [`MAX_JSON_DEPTH`],
//! [`MAX_AST_DEPTH`], [`MAX_METADATA_BYTES`], page dimensions up to
//! [`MAX_PAGE_DIMENSION_PT`], legacy settings precision `1..=15`, calculation
//! tolerances `0..=1`, result-format precision/exponential threshold `0..=15`,
//! zero/complex thresholds `0..=307`, and matrix viewport dimensions at least
//! `1`.
//!
//! # Example
//!
//! ```
//! use mathcrab_document::mcrab::{from_mcrab_str, to_mcrab_string};
//! use mathcrab_document::{RegionKind, Worksheet};
//!
//! # fn main() -> Result<(), mathcrab_document::McrabError> {
//! let mut worksheet = Worksheet::new("Example");
//! worksheet.add(
//!     mathcrab_document::Position { x: 72.0, y: 72.0 },
//!     RegionKind::Text("Hello, café\nsecond line".to_string()),
//! );
//!
//! let text = to_mcrab_string(&worksheet)?;
//! assert!(text.ends_with('\n'));
//! let loaded = from_mcrab_str(&text)?;
//! assert_eq!(loaded, worksheet);
//! # Ok(())
//! # }
//! ```

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use bumpalo::Bump;
use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranch, ConditionalBranchKind, Expr, IntegralAlgorithm,
    IterationBounds, LimitDirection, LogicalOp, NumericEval, ProgramStep, Statement,
    SymbolicKeyword, SymbolicSpec, is_valid_identifier,
};
use mathcrab_plot::{
    AxisScale, AxisSpec, AxisStyle, BackgroundSpec, Color, ColorMap, ContourLevels, ContourSpec,
    GridSpec, LegendPosition, LegendSpec, LineStyle, MAX_CONTOUR_GRID_RESOLUTION,
    MAX_CONTOUR_LEVELS, MAX_PITCH_DEG, MAX_PLOT3D_GRID_RESOLUTION, MAX_TICK_DECIMALS, MAX_ZOOM,
    MIN_CONTOUR_GRID_RESOLUTION, MIN_PITCH_DEG, MIN_PLOT3D_GRID_RESOLUTION, MIN_ZOOM,
    MarkerOrientation, MarkerSpec, Plot, Plot3DSpec, PlotKind, Projection, SymbolKind, TickFormat,
    TraceDomain, TraceSpec, TraceStyle,
};
use serde_json::{Number, Value};

use crate::MathFormat;
use crate::json_value::{self, JsonObject, JsonValue};
use crate::richtext::{
    InlineNode, ListKind, MAX_FONT_FAMILY_BYTES, MAX_FONT_SIZE_PT, MAX_HYPERLINK_URL_BYTES,
    MAX_INDENT_LEVEL, MAX_RICH_TEXT_EMBEDDED_MATH, MAX_RICH_TEXT_HYPERLINK_RUNS,
    MAX_RICH_TEXT_INLINES_PER_PARAGRAPH, MAX_RICH_TEXT_PARAGRAPHS, MAX_RICH_TEXT_TEXT_BYTES,
    NamedTextStyle, Paragraph, ParagraphStyle, RichTextDocument, TextAlignment, TextDefaults,
    TextRun, TextRunStyle, TextScript,
};
use crate::settings::{
    CalculationSettings, ComplexDisplay, MatrixFormat, MatrixFormatOverride, NumberStyle, Radix,
    ResultFormat, ResultFormatOverride, SettingsError, TableCoordinate, TableSize, UnitFormat,
    UnitFormatOverride, ZeroOverZeroPolicy,
};
use crate::text_styles::{MAX_TEXT_STYLE_NAME_BYTES, MAX_TEXT_STYLES, TextStyle, TextStyles};
use crate::{
    Area, ChoiceColumn, ChoiceRow, ChoiceStyle, ControlKind, ControlRegion, GridSize,
    HeaderFooterContent, HeaderFooterField, HeaderFooterItem, HeaderFooterRichText,
    HeaderFooterRun, HeaderFooterRunContent, HeaderFooterSet, ImageContent, ImageFormat,
    ImageSource, IncludeCopy, IncludeWorksheet, IncludedFile, MAX_CONTROL_COLUMNS,
    MAX_CONTROL_LABEL_LEN, MAX_CONTROL_ROWS, MAX_CONTROL_TEXT_LEN, MAX_IGNORED_WORDS, Metadata,
    Page, PageMargins, PagePresentation, PageViewMode, PlotAxisExpressions, PlotRegion, Position,
    Region, RegionKind, Settings, Size, SliderOrientation, SolveBlock, SolveBlockChild,
    SolveBlockRole, SpellingSettings, TableColumn, TableData, UnitSystem, Worksheet,
};

/// Literal value of the top-level `format` field.
pub const FORMAT_NAME: &str = "mathcrab.worksheet";

/// Schema version written by this implementation.
pub const FORMAT_VERSION: u32 = 0;

/// Highest schema version accepted by this implementation.
pub const MAX_SUPPORTED_VERSION: u32 = FORMAT_VERSION;

/// Maximum accepted `.mcrab` file size in bytes (32 MiB).
pub const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;

/// Maximum number of regions in one worksheet.
pub const MAX_REGIONS: usize = 100_000;

/// Maximum JSON container nesting depth accepted on load (root counts as 1).
pub const MAX_JSON_DEPTH: usize = 128;

/// Maximum math AST nesting depth accepted on load and emitted on save.
pub const MAX_AST_DEPTH: usize = 1024;

/// Maximum serialized metadata size in bytes (1 MiB compact JSON).
pub const MAX_METADATA_BYTES: usize = 1024 * 1024;

/// Maximum page width or height in points.
pub const MAX_PAGE_DIMENSION_PT: f32 = 1_000_000.0;

/// Maximum decoded size of one embedded image in bytes (8 MiB).
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

/// Maximum accepted base64 encoded length for one embedded image.
pub const MAX_IMAGE_ENCODED_BYTES: usize = MAX_IMAGE_BYTES.div_ceil(3) * 4;

/// Maximum display width or height of an image region in points.
pub const MAX_IMAGE_DISPLAY_PT: f32 = MAX_PAGE_DIMENSION_PT;

/// Maximum nested container depth for areas and solve blocks.
pub const MAX_CONTAINER_DEPTH: usize = 64;

/// Maximum include nesting depth accepted during include resolution.
pub const MAX_INCLUDE_DEPTH: usize = 64;

/// Maximum relative path length for image and include references, in bytes.
pub const MAX_RELATIVE_PATH_LEN: usize = 4096;

/// Maximum number of columns in an input table.
pub const MAX_TABLE_COLUMNS: usize = 1024;

/// Maximum number of rows in an input table.
pub const MAX_TABLE_ROWS: usize = 100_000;

/// Maximum total number of numeric cells in one input table.
pub const MAX_TABLE_CELLS: usize = 1_000_000;

/// Maximum number of items in each header/footer collection.
pub const MAX_HEADER_FOOTER_ITEMS: usize = 1024;

/// Maximum UTF-8 byte length of one header/footer text item.
pub const MAX_HEADER_FOOTER_TEXT_BYTES: usize = 1024 * 1024;

/// Maximum number of traces stored in one plot region.
pub const MAX_PLOT_TRACES: usize = 128;

/// Maximum number of marker lines stored in one plot region.
pub const MAX_PLOT_MARKERS: usize = 256;

/// Maximum number of axes in each plot axis family (primary + secondary).
pub const MAX_PLOT_AXES: usize = 2;

/// Maximum UTF-8 byte length of one plot string (title, expression, label, unit).
pub const MAX_PLOT_STRING_BYTES: usize = 64 * 1024;

/// Maximum supported starting page number.
pub const MAX_PAGE_NUMBER: u32 = 1_000_000;

/// Maximum absolute value of `total_pages_offset`.
pub const MAX_TOTAL_PAGES_OFFSET: i32 = 1_000_000;

/// Maximum length of a portable area protection hash/descriptor.
pub const MAX_PROTECTION_HASH_LEN: usize = 256;

/// Maximum number of child regions in one area or solve block container.
pub const MAX_CONTAINER_CHILDREN: usize = 10_000;

/// Errors produced while reading, validating, or writing `.mcrab` documents.
#[derive(Debug)]
pub enum McrabError {
    /// A filesystem or stream I/O error occurred.
    Io(std::io::Error),
    /// The input bytes are not valid UTF-8.
    InvalidUtf8(std::str::Utf8Error),
    /// The input begins with a UTF-8 byte-order mark, which is forbidden.
    BomRejected,
    /// The input is not strict JSON, has duplicate object keys, or is malformed.
    InvalidJson(String),
    /// The top-level `format` field is missing, not a string, or not `mathcrab.worksheet`.
    UnsupportedFormat(String),
    /// The top-level `version` is missing, malformed, negative, or newer than supported.
    UnsupportedVersion {
        /// The found version value rendered for diagnostics (`missing` if absent).
        found: String,
        /// The highest version supported by this reader.
        max_supported: u32,
    },
    /// A schema or model validation rule failed at a path-qualified location.
    Validation {
        /// JSON path to the invalid value (for example `regions[2].position.x`).
        path: String,
        /// Human-readable explanation of the violation.
        message: String,
    },
    /// A reserved or unknown region/statement/expression kind was encountered.
    UnsupportedFeature {
        /// JSON path to the unsupported tag.
        path: String,
        /// The unsupported feature/tag value.
        feature: String,
    },
    /// Include worksheet resolution encountered a circular reference.
    IncludeCycle {
        /// Canonical include chain from the entry point back to the cycle,
        /// rendered for diagnostics.
        chain: Vec<String>,
    },
}

impl fmt::Display for McrabError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "i/o error while accessing .mcrab: {error}"),
            Self::InvalidUtf8(error) => write!(f, "invalid UTF-8 in .mcrab input: {error}"),
            Self::BomRejected => f.write_str("UTF-8 BOM is not allowed in .mcrab files"),
            Self::InvalidJson(message) => write!(f, "invalid JSON in .mcrab input: {message}"),
            Self::UnsupportedFormat(found) => write!(
                f,
                "unsupported .mcrab format {found} (expected {FORMAT_NAME:?})"
            ),
            Self::UnsupportedVersion {
                found,
                max_supported,
            } => write!(
                f,
                "unsupported .mcrab version {found} (maximum supported is {max_supported})"
            ),
            Self::Validation { path, message } => {
                write!(f, "invalid .mcrab value at {path}: {message}")
            }
            Self::UnsupportedFeature { path, feature } => {
                write!(f, "unsupported .mcrab feature at {path}: {feature}")
            }
            Self::IncludeCycle { chain } => {
                write!(
                    f,
                    "circular .mcrab include detected: {}",
                    chain.join(" -> ")
                )
            }
        }
    }
}

impl std::error::Error for McrabError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::InvalidUtf8(error) => Some(error),
            Self::BomRejected
            | Self::InvalidJson(_)
            | Self::UnsupportedFormat(_)
            | Self::UnsupportedVersion { .. }
            | Self::Validation { .. }
            | Self::UnsupportedFeature { .. }
            | Self::IncludeCycle { .. } => None,
        }
    }
}

impl From<std::io::Error> for McrabError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

fn validation(path: impl Into<String>, message: impl Into<String>) -> McrabError {
    McrabError::Validation {
        path: path.into(),
        message: message.into(),
    }
}

fn unsupported_feature(path: impl Into<String>, feature: impl Into<String>) -> McrabError {
    McrabError::UnsupportedFeature {
        path: path.into(),
        feature: feature.into(),
    }
}

/// Location inside the document, for error messages.
///
/// Borrowing the parent keeps valid documents free of path strings: the text
/// is only assembled when an error is reported.
#[derive(Debug, Clone, Copy)]
enum JsonPath<'a> {
    Root(&'a str),
    Key(&'a JsonPath<'a>, &'a str),
    Index(&'a JsonPath<'a>, usize),
}

impl JsonPath<'_> {
    /// The document object itself.
    const DOCUMENT: Self = JsonPath::Root("");
}

impl fmt::Display for JsonPath<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Collected first because recursion could exhaust a small stack.
        let mut segments = vec![self];
        while let Some(JsonPath::Key(parent, _) | JsonPath::Index(parent, _)) = segments.last() {
            segments.push(parent);
        }
        let mut empty = true;
        for segment in segments.into_iter().rev() {
            match segment {
                JsonPath::Root(name) => {
                    f.write_str(name)?;
                    empty = name.is_empty();
                }
                JsonPath::Key(_, key) => {
                    if !empty {
                        f.write_str(".")?;
                    }
                    f.write_str(key)?;
                    empty = false;
                }
                JsonPath::Index(_, index) => {
                    write!(f, "[{index}]")?;
                    empty = false;
                }
            }
        }
        Ok(())
    }
}

impl From<JsonPath<'_>> for String {
    fn from(path: JsonPath<'_>) -> Self {
        path.to_string()
    }
}

impl From<&JsonPath<'_>> for String {
    fn from(path: &JsonPath<'_>) -> Self {
        path.to_string()
    }
}

fn child_path<'a>(parent: &'a JsonPath<'a>, key: &'a str) -> JsonPath<'a> {
    JsonPath::Key(parent, key)
}

fn index_path<'a>(parent: &'a JsonPath<'a>, index: usize) -> JsonPath<'a> {
    JsonPath::Index(parent, index)
}

fn validate_identifier(name: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
    // `∞`, `infinity`, and `∂` are lexed as identifier tokens for calculus
    // bounds/operators even though they are symbol characters outside
    // `is_valid_identifier`.
    if is_valid_identifier(name) || matches!(name, "∞" | "infinity" | "∂") {
        Ok(())
    } else {
        Err(validation(
            path,
            format!("identifier {name:?} is not a valid Mathcrab identifier"),
        ))
    }
}

fn check_json_depth(depth: usize, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if depth > MAX_JSON_DEPTH {
        Err(validation(
            path,
            format!("JSON nesting exceeds maximum depth {MAX_JSON_DEPTH}"),
        ))
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Serialize a [`Worksheet`] to canonical `.mcrab` JSON text.
///
/// Output uses two-space indentation, LF line endings, one trailing newline,
/// fixed key order, region IDs sorted ascending, and sorted metadata keys.
/// Invalid model values (non-finite coordinates/numbers, invalid identifiers,
/// duplicate region IDs, out-of-range pages/settings, metadata over limits)
/// are rejected rather than silently coerced.
pub fn to_mcrab_string(worksheet: &Worksheet) -> Result<String, McrabError> {
    validate_worksheet(worksheet)?;
    let mut writer = CanonicalWriter {
        out: String::new(),
        sizes: worksheet.region_sizes.clone(),
    };
    writer.write_worksheet(worksheet)?;
    writer.out.push('\n');
    Ok(writer.out)
}

/// Serialize a [`Worksheet`] to canonical `.mcrab` UTF-8 bytes.
pub fn to_mcrab_bytes(worksheet: &Worksheet) -> Result<Vec<u8>, McrabError> {
    Ok(to_mcrab_string(worksheet)?.into_bytes())
}

/// Parse and validate a `.mcrab` document from a string.
///
/// A leading U+FEFF BOM is rejected just like the byte-level BOM check.
pub fn from_mcrab_str(input: &str) -> Result<Worksheet, McrabError> {
    from_mcrab_bytes(input.as_bytes())
}

/// Parse and validate a `.mcrab` document from bytes.
///
/// Validation runs to completion before a [`Worksheet`] is returned, so a
/// failed load never exposes a partial document.
pub fn from_mcrab_bytes(bytes: &[u8]) -> Result<Worksheet, McrabError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(validation(
            "$",
            format!(
                "file size {} bytes exceeds maximum {MAX_FILE_BYTES} bytes",
                bytes.len()
            ),
        ));
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err(McrabError::BomRejected);
    }
    let text = std::str::from_utf8(bytes).map_err(McrabError::InvalidUtf8)?;
    let arena = Bump::with_capacity(text.len());
    let value = parse_strict_json(text, &arena)?;
    let object = expect_object(&value, &JsonPath::Root("$"))?;
    parse_worksheet(object)
}

/// Read a `.mcrab` document from any reader, capped at [`MAX_FILE_BYTES`].
pub fn read_mcrab_reader<R: Read>(reader: R) -> Result<Worksheet, McrabError> {
    let mut bytes = Vec::new();
    let mut limited = reader.take(MAX_FILE_BYTES as u64 + 1);
    limited.read_to_end(&mut bytes).map_err(McrabError::Io)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(validation(
            "$",
            format!("file size exceeds maximum {MAX_FILE_BYTES} bytes"),
        ));
    }
    from_mcrab_bytes(&bytes)
}

/// Read and validate a `.mcrab` file from a path.
pub fn read_mcrab_path(path: impl AsRef<Path>) -> Result<Worksheet, McrabError> {
    let file = File::open(path).map_err(McrabError::Io)?;
    read_mcrab_reader(file)
}

/// Write a worksheet to a `.mcrab` file as canonical bytes.
///
/// Serialization and validation complete before any filesystem entry is
/// created. The bytes are written to a unique temporary file in the target
/// directory and then renamed over the target, so a failed write or rename
/// leaves the previous target unchanged and removes the temporary file.
pub fn write_mcrab_path(path: impl AsRef<Path>, worksheet: &Worksheet) -> Result<(), McrabError> {
    let path = path.as_ref();
    let bytes = to_mcrab_bytes(worksheet)?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path.file_name().ok_or_else(|| {
        McrabError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "write path has no file name",
        ))
    })?;

    let mut last_error = None;
    for _ in 0..32 {
        let serial = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut temp_name = file_name.to_os_string();
        temp_name.push(format!(".{}.{}.tmp", std::process::id(), serial));
        let temp_path = parent.join(temp_name);
        match write_temp_file(&temp_path, &bytes) {
            Ok(()) => match std::fs::rename(&temp_path, path) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    let _ = std::fs::remove_file(&temp_path);
                    return Err(McrabError::Io(error));
                }
            },
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                last_error = Some(error);
            }
            Err(error) => {
                let _ = std::fs::remove_file(&temp_path);
                return Err(McrabError::Io(error));
            }
        }
    }
    Err(McrabError::Io(last_error.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate a unique temporary file",
        )
    })))
}

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn write_temp_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(error) = file.write_all(bytes) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    if let Err(error) = file.flush() {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

/// One region produced by resolving [`RegionKind::Include`] references.
///
/// Container shells (areas and solve blocks) are flattened so every returned
/// region is a leaf in evaluation order.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedRegion {
    /// Canonical path of the included `.mcrab` file this region came from, or
    /// `None` for regions belonging to the root worksheet.
    pub source_path: Option<PathBuf>,
    /// Region imported at this point in reading order.
    pub region: Region,
}

/// Resolve include regions in `worksheet` relative to `base_dir`.
///
/// Returns leaf regions in evaluation order with each enabled
/// [`RegionKind::Include`] replaced at its point in reading order by the
/// included worksheet's regions, recursively. Include regions with
/// [`Region::disable_calc`] set are skipped. Direct and indirect include
/// cycles fail with [`McrabError::IncludeCycle`]; missing files map to
/// [`McrabError::Io`]; include depth is capped at [`MAX_INCLUDE_DEPTH`].
pub fn resolve_includes(
    worksheet: &Worksheet,
    base_dir: impl AsRef<Path>,
) -> Result<Vec<ResolvedRegion>, McrabError> {
    let mut out = Vec::new();
    let mut chain = Vec::new();
    resolve_worksheet_includes(worksheet, base_dir.as_ref(), &mut chain, 0, None, &mut out)?;
    Ok(out)
}

/// Load the `.mcrab` file at `path` and resolve all of its include regions.
///
/// The root file's canonical path seeds cycle detection so a worksheet that
/// directly or indirectly includes itself fails immediately with
/// [`McrabError::IncludeCycle`].
pub fn resolve_includes_path(path: impl AsRef<Path>) -> Result<Vec<ResolvedRegion>, McrabError> {
    let canonical = std::fs::canonicalize(path.as_ref()).map_err(McrabError::Io)?;
    let worksheet = read_mcrab_path(&canonical)?;
    let base_dir = canonical
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let mut out = Vec::new();
    let mut chain = vec![canonical];
    resolve_worksheet_includes(&worksheet, &base_dir, &mut chain, 0, None, &mut out)?;
    Ok(out)
}

fn resolve_worksheet_includes(
    worksheet: &Worksheet,
    base_dir: &Path,
    chain: &mut Vec<PathBuf>,
    depth: usize,
    source_path: Option<&Path>,
    out: &mut Vec<ResolvedRegion>,
) -> Result<(), McrabError> {
    for region in worksheet.evaluation_order() {
        match &region.kind {
            RegionKind::Area(_) | RegionKind::SolveBlock(_) => continue,
            RegionKind::Include(include) => {
                if region.disable_calc {
                    continue;
                }
                validate_relative_path(
                    &include.path,
                    &JsonPath::Root("include.path"),
                    Some("mcrab"),
                )?;
                let target = base_dir.join(&include.path);
                let canonical = match (std::fs::canonicalize(&target), &include.copy) {
                    (Ok(canonical), None) => canonical,
                    (Err(error), None) => return Err(McrabError::Io(error)),
                    (_, Some(copy)) => {
                        let definitions = copy.definitions.iter().cloned();
                        out.extend(definitions.map(|statement| ResolvedRegion {
                            source_path: Some(target.clone()),
                            region: Region {
                                kind: RegionKind::Math(statement),
                                ..region.clone()
                            },
                        }));
                        continue;
                    }
                };
                if chain.iter().any(|entry| entry == &canonical) {
                    let mut cycle: Vec<String> = chain
                        .iter()
                        .map(|entry| entry.display().to_string())
                        .collect();
                    cycle.push(canonical.display().to_string());
                    return Err(McrabError::IncludeCycle { chain: cycle });
                }
                if depth + 1 > MAX_INCLUDE_DEPTH {
                    return Err(validation(
                        "include.path",
                        format!("include nesting exceeds maximum depth {MAX_INCLUDE_DEPTH}"),
                    ));
                }
                let included = read_mcrab_path(&canonical)?;
                let included_dir = canonical
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                chain.push(canonical.clone());
                let result = resolve_worksheet_includes(
                    &included,
                    included_dir,
                    chain,
                    depth + 1,
                    Some(&canonical),
                    out,
                );
                chain.pop();
                result?;
            }
            _ => {
                if out.len() >= MAX_REGIONS {
                    return Err(validation(
                        "includes",
                        format!("resolved region count exceeds maximum {MAX_REGIONS}"),
                    ));
                }
                out.push(ResolvedRegion {
                    source_path: source_path.map(Path::to_path_buf),
                    region: region.clone(),
                });
            }
        }
    }
    Ok(())
}

fn validate_relative_path(
    path: &str,
    path_label: &JsonPath<'_>,
    required_extension: Option<&str>,
) -> Result<(), McrabError> {
    if path.is_empty() {
        return Err(validation(path_label, "expected a non-empty relative path"));
    }
    if path.len() > MAX_RELATIVE_PATH_LEN {
        return Err(validation(
            path_label,
            format!("path length exceeds maximum {MAX_RELATIVE_PATH_LEN} bytes"),
        ));
    }
    if path.chars().any(char::is_control) {
        return Err(validation(
            path_label,
            "path must not contain control characters",
        ));
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(validation(path_label, "path must be relative"));
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(validation(
            path_label,
            "path must not contain a drive prefix",
        ));
    }
    for component in path.split(['/', '\\']) {
        if component == "." {
            continue;
        }
        if component.is_empty() || component == ".." {
            return Err(validation(
                path_label,
                "path contains an empty or traversal component",
            ));
        }
    }
    if let Some(extension) = required_extension {
        let suffix = format!(".{}", extension.to_ascii_lowercase());
        if !path.to_ascii_lowercase().ends_with(&suffix) {
            return Err(validation(
                path_label,
                format!("path must end with {suffix:?}"),
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Strict JSON parsing
// ---------------------------------------------------------------------------

fn parse_strict_json<'a>(text: &'a str, arena: &'a Bump) -> Result<JsonValue<'a>, McrabError> {
    json_value::parse_strict(text, MAX_JSON_DEPTH, arena).map_err(map_json_error)
}

fn map_json_error(error: serde_json::Error) -> McrabError {
    let message = error.to_string();
    if message.contains("JSON nesting exceeds maximum depth") {
        validation("$", message)
    } else {
        McrabError::InvalidJson(message)
    }
}

// ---------------------------------------------------------------------------
// Validation / loading
// ---------------------------------------------------------------------------

fn expect_object<'a>(
    value: &'a JsonValue<'a>,
    path: &JsonPath<'_>,
) -> Result<&'a JsonObject<'a>, McrabError> {
    value
        .as_object()
        .ok_or_else(|| validation(path, "expected a JSON object"))
}

fn check_unknown_fields(
    object: &JsonObject,
    allowed: &[&str],
    path: &JsonPath<'_>,
) -> Result<(), McrabError> {
    // Report the same field no matter how the keys are ordered.
    let unknown = object.keys().filter(|key| !allowed.contains(key)).min();
    match unknown {
        Some(key) => Err(validation(
            child_path(path, key),
            format!("unknown field {key:?}"),
        )),
        None => Ok(()),
    }
}

fn require_field<'a>(
    object: &'a JsonObject<'a>,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<&'a JsonValue<'a>, McrabError> {
    object
        .get(key)
        .ok_or_else(|| validation(child_path(path, key), "missing required field"))
}

fn require_string<'a>(
    object: &'a JsonObject<'a>,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<&'a str, McrabError> {
    let field_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    value
        .as_str()
        .ok_or_else(|| validation(field_path, "expected a string"))
}

fn require_bool(object: &JsonObject, key: &str, path: &JsonPath<'_>) -> Result<bool, McrabError> {
    let field_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    value
        .as_bool()
        .ok_or_else(|| validation(field_path, "expected a boolean"))
}

fn require_u64(object: &JsonObject, key: &str, path: &JsonPath<'_>) -> Result<u64, McrabError> {
    let field_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    value.as_u64().ok_or_else(|| {
        validation(
            field_path,
            "expected a non-negative integer representable as u64",
        )
    })
}

fn require_f64(object: &JsonObject, key: &str, path: &JsonPath<'_>) -> Result<f64, McrabError> {
    let field_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    let number = value
        .as_f64()
        .ok_or_else(|| validation(field_path, "expected a JSON number"))?;
    if !number.is_finite() {
        return Err(validation(field_path, "expected a finite number"));
    }
    Ok(number)
}

fn number_to_f32(number: f64, path: &JsonPath<'_>) -> Result<f32, McrabError> {
    if !number.is_finite() {
        return Err(validation(path, "expected a finite number"));
    }
    let value = number as f32;
    if !value.is_finite() {
        return Err(validation(
            path,
            "number overflows the f32 range required by the model",
        ));
    }
    Ok(value)
}

fn parse_positive_f32(
    number: f64,
    path: &JsonPath<'_>,
    max: Option<f32>,
) -> Result<f32, McrabError> {
    if !number.is_finite() || number <= 0.0 {
        return Err(validation(path, "expected a finite positive number"));
    }
    if let Some(limit) = max
        && number > f64::from(limit)
    {
        return Err(validation(path, format!("value exceeds maximum {limit}")));
    }
    let value = number as f32;
    if !value.is_finite() || value <= 0.0 {
        return Err(validation(path, "value must be a finite positive f32"));
    }
    if let Some(limit) = max
        && value > limit
    {
        return Err(validation(path, format!("value exceeds maximum {limit}")));
    }
    Ok(value)
}

fn decode_strict_base64(data: &str, path: &JsonPath<'_>) -> Result<Vec<u8>, McrabError> {
    if data.is_empty() {
        return Err(validation(path, "expected non-empty base64 image data"));
    }
    if data.len() > MAX_IMAGE_ENCODED_BYTES {
        return Err(validation(
            path,
            format!(
                "embedded image base64 length {} exceeds maximum {MAX_IMAGE_ENCODED_BYTES} bytes",
                data.len()
            ),
        ));
    }
    let bytes = data.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err(validation(
            path,
            "base64 data length must be a multiple of four",
        ));
    }
    let (chunks, _) = bytes.as_chunks::<4>();
    let chunk_count = chunks.len();
    let mut out = Vec::with_capacity(chunk_count.saturating_mul(3));
    for (chunk_index, chunk) in chunks.iter().enumerate() {
        let is_last = chunk_index + 1 == chunk_count;
        let mut values = [0u8; 4];
        let mut padding = 0usize;
        for (position, &byte) in chunk.iter().enumerate() {
            if byte == b'=' {
                if !is_last || position < 2 {
                    return Err(validation(path, "invalid base64 padding"));
                }
                if padding == 0 && position == 2 && chunk[3] != b'=' {
                    return Err(validation(path, "invalid base64 padding"));
                }
                if padding > 0 && position != 3 {
                    return Err(validation(path, "invalid base64 padding"));
                }
                padding += 1;
                continue;
            }
            if padding > 0 {
                return Err(validation(
                    path,
                    "base64 padding may only appear at the end",
                ));
            }
            values[position] = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => {
                    return Err(validation(
                        path,
                        format!("invalid base64 character {:?}", char::from(byte)),
                    ));
                }
            };
        }
        if padding == 2 && (values[1] & 0x0f) != 0 {
            return Err(validation(path, "non-canonical base64 padding bits"));
        }
        if padding == 1 && (values[2] & 0x03) != 0 {
            return Err(validation(path, "non-canonical base64 padding bits"));
        }
        let triple = (u32::from(values[0]) << 18)
            | (u32::from(values[1]) << 12)
            | (u32::from(values[2]) << 6)
            | u32::from(values[3]);
        out.push((triple >> 16) as u8);
        if padding < 2 {
            out.push((triple >> 8) as u8);
        }
        if padding == 0 {
            out.push(triple as u8);
        }
        if out.len() > MAX_IMAGE_BYTES {
            return Err(validation(
                path,
                format!("decoded embedded image exceeds maximum {MAX_IMAGE_BYTES} bytes"),
            ));
        }
    }
    Ok(out)
}

fn validate_embedded_image(
    format: ImageFormat,
    data: &str,
    path: &JsonPath<'_>,
) -> Result<(), McrabError> {
    let decoded = decode_strict_base64(data, path)?;
    let matches_format = match format {
        ImageFormat::Png => decoded.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        ImageFormat::Jpeg => decoded.starts_with(&[0xFF, 0xD8, 0xFF]),
    };
    if !matches_format {
        return Err(validation(
            path,
            format!(
                "embedded image bytes do not match declared {} signature",
                format.as_str()
            ),
        ));
    }
    Ok(())
}

fn validate_image_content(image: &ImageContent, path: &JsonPath<'_>) -> Result<(), McrabError> {
    validate_positive_f32(
        image.display_width,
        &child_path(path, "display_width"),
        Some(MAX_IMAGE_DISPLAY_PT),
    )?;
    validate_positive_f32(
        image.display_height,
        &child_path(path, "display_height"),
        Some(MAX_IMAGE_DISPLAY_PT),
    )?;
    let source_path = child_path(path, "source");
    match &image.source {
        ImageSource::Embedded { format, base64 } => {
            validate_embedded_image(*format, base64, &child_path(&source_path, "data"))?;
        }
        ImageSource::Path(reference) => {
            validate_relative_path(reference, &child_path(&source_path, "path"), None)?;
        }
    }
    Ok(())
}

fn validate_table_data(table: &TableData, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if table.columns.is_empty() {
        return Err(validation(
            child_path(path, "columns"),
            "input table requires at least one column",
        ));
    }
    if table.columns.len() > MAX_TABLE_COLUMNS {
        return Err(validation(
            child_path(path, "columns"),
            format!(
                "column count {} exceeds maximum {MAX_TABLE_COLUMNS}",
                table.columns.len()
            ),
        ));
    }
    let columns_path = child_path(path, "columns");
    for (index, column) in table.columns.iter().enumerate() {
        let column_path = index_path(&columns_path, index);
        validate_identifier(&column.name, &child_path(&column_path, "name"))?;
        if table.columns[..index]
            .iter()
            .any(|existing| existing.name == column.name)
        {
            return Err(validation(
                child_path(&column_path, "name"),
                format!("duplicate table column name {:?}", column.name),
            ));
        }
        if let Some(unit) = &column.unit {
            if unit.trim().is_empty() {
                return Err(validation(
                    child_path(&column_path, "unit"),
                    "expected a non-empty unit symbol",
                ));
            }
            if unit.chars().any(char::is_control) || unit.len() > 256 {
                return Err(validation(
                    child_path(&column_path, "unit"),
                    "invalid unit symbol",
                ));
            }
        }
    }
    let rows_path = child_path(path, "rows");
    if table.rows.len() > MAX_TABLE_ROWS {
        return Err(validation(
            rows_path,
            format!(
                "row count {} exceeds maximum {MAX_TABLE_ROWS}",
                table.rows.len()
            ),
        ));
    }
    let width = table.columns.len();
    let mut cells = 0usize;
    for (row_index, row) in table.rows.iter().enumerate() {
        let row_path = index_path(&rows_path, row_index);
        if row.len() != width {
            return Err(validation(
                row_path,
                format!("table row has {} value(s), expected {width}", row.len()),
            ));
        }
        cells = cells
            .checked_add(row.len())
            .ok_or_else(|| validation(rows_path, "table cell count overflow"))?;
        if cells > MAX_TABLE_CELLS {
            return Err(validation(
                rows_path,
                format!("table cell count exceeds maximum {MAX_TABLE_CELLS}"),
            ));
        }
        for (column_index, value) in row.iter().enumerate() {
            if !value.is_finite() {
                return Err(validation(
                    index_path(&row_path, column_index),
                    "expected a finite number",
                ));
            }
        }
    }
    Ok(())
}

fn validate_area_data(area: &Area, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if !area.height.is_finite() || area.height < 0.0 || area.height > MAX_PAGE_DIMENSION_PT {
        return Err(validation(
            child_path(path, "height"),
            "expected a finite non-negative height within page limits",
        ));
    }
    if area.children.len() > MAX_CONTAINER_CHILDREN {
        return Err(validation(
            child_path(path, "children"),
            format!(
                "area child count {} exceeds maximum {MAX_CONTAINER_CHILDREN}",
                area.children.len()
            ),
        ));
    }
    if let Some(hash) = &area.protection_hash
        && (hash.is_empty()
            || hash.len() > MAX_PROTECTION_HASH_LEN
            || hash.chars().any(char::is_control))
    {
        return Err(validation(
            child_path(path, "protection_hash"),
            format!(
                "protection hash must be non-empty, at most {MAX_PROTECTION_HASH_LEN} bytes, and contain no control characters"
            ),
        ));
    }
    Ok(())
}

fn validate_solve_block_data(block: &SolveBlock, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if block.children.len() > MAX_CONTAINER_CHILDREN {
        return Err(validation(
            child_path(path, "children"),
            format!(
                "solve block child count {} exceeds maximum {MAX_CONTAINER_CHILDREN}",
                block.children.len()
            ),
        ));
    }
    Ok(())
}

fn validate_include_data(path_value: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
    validate_relative_path(path_value, path, Some("mcrab"))
}

fn parse_control_optional_unit(
    object: &JsonObject,
    path: &JsonPath<'_>,
) -> Result<Option<String>, McrabError> {
    match object.get("unit") {
        None => Ok(None),
        Some(JsonValue::String(unit)) => {
            if unit.trim().is_empty() {
                return Err(validation(
                    child_path(path, "unit"),
                    "expected a non-empty unit symbol",
                ));
            }
            Ok(Some(unit.to_string()))
        }
        Some(_) => Err(validation(child_path(path, "unit"), "expected a string")),
    }
}

fn parse_control_index(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<usize, McrabError> {
    let field_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    let raw = value
        .as_u64()
        .ok_or_else(|| validation(field_path, "expected a non-negative integer"))?;
    usize::try_from(raw).map_err(|_| validation(field_path, "index is too large for this platform"))
}

/// Read the rows of a control with choices, stored under `key`.
///
/// With `columns` every row has a list of values. Without, there is one column
/// and every row has its own value and unit; the values are converted to the
/// unit of the first row, because a column has one unit.
fn parse_choices(
    object: &JsonObject,
    style: ChoiceStyle,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<ControlKind, McrabError> {
    check_unknown_fields(
        object,
        &[
            "variable",
            "label",
            "hide_name",
            "kind",
            "selected",
            "columns",
            key,
        ],
        path,
    )?;
    let selected = parse_control_index(object, "selected", path)?;
    let list_path = child_path(path, key);
    let array = require_field(object, key, path)?
        .as_array()
        .ok_or_else(|| validation(list_path, "expected an array of named rows"))?;
    check_choice_count(array.len(), MAX_CONTROL_ROWS, &list_path)?;
    let mut columns = Vec::new();
    if let Some(value) = object.get("columns") {
        let columns_path = child_path(path, "columns");
        let array = value
            .as_array()
            .ok_or_else(|| validation(columns_path, "expected an array of columns"))?;
        check_choice_count(array.len(), MAX_CONTROL_COLUMNS, &columns_path)?;
        for (index, entry) in array.iter().enumerate() {
            let column_path = index_path(&columns_path, index);
            let column = expect_object(entry, &column_path)?;
            check_unknown_fields(column, &["title", "unit"], &column_path)?;
            columns.push(ChoiceColumn {
                title: require_string(column, "title", &column_path)?.to_string(),
                unit: parse_control_optional_unit(column, &column_path)?,
            });
        }
    }
    let plain = columns.is_empty();
    let mut rows = Vec::with_capacity(array.len());
    for (index, entry) in array.iter().enumerate() {
        let row_path = index_path(&list_path, index);
        let row = expect_object(entry, &row_path)?;
        let label = require_string(row, "label", &row_path)?.to_string();
        let values = if plain {
            check_unknown_fields(row, &["label", "value", "unit"], &row_path)?;
            let mut value = require_f64(row, "value", &row_path)?;
            let unit = parse_control_optional_unit(row, &row_path)?;
            match columns.first() {
                None => columns.push(ChoiceColumn {
                    title: String::new(),
                    unit,
                }),
                Some(column) if column.unit != unit => {
                    value = crate::convert_control_value(
                        value,
                        unit.as_deref(),
                        column.unit.as_deref(),
                    )
                    .map_err(|message| validation(child_path(&row_path, "unit"), message))?;
                }
                Some(_) => {}
            }
            vec![Some(value)]
        } else {
            check_unknown_fields(row, &["label", "values"], &row_path)?;
            let values_path = child_path(&row_path, "values");
            require_field(row, "values", &row_path)?
                .as_array()
                .ok_or_else(|| validation(values_path, "expected an array of values"))?
                .iter()
                .map(|value| match value {
                    JsonValue::Null => Ok(None),
                    value => (value.as_f64().map(Some))
                        .ok_or_else(|| validation(values_path, "expected numbers or null")),
                })
                .collect::<Result<_, _>>()?
        };
        rows.push(ChoiceRow { label, values });
    }
    Ok(ControlKind::Choice {
        style,
        columns,
        rows,
        selected,
    })
}

fn check_choice_count(count: usize, max: usize, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if (1..=max).contains(&count) {
        Ok(())
    } else {
        Err(validation(
            path,
            format!("expected 1 to {max} entries, found {count}"),
        ))
    }
}

fn parse_control_region(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<ControlRegion, McrabError> {
    let object = expect_object(value, path)?;
    let variable = require_string(object, "variable", path)?.to_string();
    let label = require_string(object, "label", path)?.to_string();
    let kind = require_string(object, "kind", path)?;
    let hide_name = optional_bool(object, "hide_name", path)?.unwrap_or(false);
    match kind {
        "slider" => {
            check_unknown_fields(
                object,
                &[
                    "variable",
                    "label",
                    "hide_name",
                    "kind",
                    "min",
                    "max",
                    "step",
                    "orientation",
                    "value",
                    "unit",
                ],
                path,
            )?;
            let min = require_f64(object, "min", path)?;
            let max = require_f64(object, "max", path)?;
            let step = require_f64(object, "step", path)?;
            let value = require_f64(object, "value", path)?;
            let orientation_token = require_string(object, "orientation", path)?;
            let orientation = SliderOrientation::parse(orientation_token).ok_or_else(|| {
                validation(
                    child_path(path, "orientation"),
                    format!("unknown slider orientation {orientation_token:?}"),
                )
            })?;
            let unit = parse_control_optional_unit(object, path)?;
            Ok(ControlRegion {
                variable,
                label,
                hide_name,
                kind: ControlKind::Slider {
                    min,
                    max,
                    step,
                    orientation,
                    value,
                    unit,
                },
            })
        }
        "checkbox" => {
            check_unknown_fields(
                object,
                &[
                    "variable",
                    "label",
                    "hide_name",
                    "kind",
                    "checked",
                    "as_number",
                    "on",
                    "off",
                    "unit",
                ],
                path,
            )?;
            let checked = require_bool(object, "checked", path)?;
            let as_number = optional_bool(object, "as_number", path)?.unwrap_or(false);
            let on = optional_f64(object, "on", path)?.unwrap_or(1.0);
            let off = optional_f64(object, "off", path)?.unwrap_or(0.0);
            let unit = parse_control_optional_unit(object, path)?;
            Ok(ControlRegion {
                variable,
                label,
                hide_name,
                kind: ControlKind::CheckBox {
                    checked,
                    as_number,
                    on,
                    off,
                    unit,
                },
            })
        }
        "combobox" | "listbox" | "radiobutton" => {
            let (style, key) = match kind {
                "combobox" => (ChoiceStyle::DropDown, "rows"),
                "listbox" => (ChoiceStyle::List, "rows"),
                _ => (ChoiceStyle::Radio, "options"),
            };
            Ok(ControlRegion {
                variable,
                label,
                hide_name,
                kind: parse_choices(object, style, key, path)?,
            })
        }
        "button" => {
            check_unknown_fields(
                object,
                &["variable", "label", "hide_name", "kind", "pressed"],
                path,
            )?;
            Ok(ControlRegion {
                variable,
                label,
                hide_name,
                kind: ControlKind::Button {
                    pressed: optional_bool(object, "pressed", path)?.unwrap_or(false),
                },
            })
        }
        "textbox" => {
            check_unknown_fields(
                object,
                &[
                    "variable",
                    "label",
                    "hide_name",
                    "kind",
                    "text",
                    "as_text",
                    "unit",
                ],
                path,
            )?;
            let text = require_string(object, "text", path)?.to_string();
            let as_text = optional_bool(object, "as_text", path)?.unwrap_or(false);
            let unit = parse_control_optional_unit(object, path)?;
            Ok(ControlRegion {
                variable,
                label,
                hide_name,
                kind: ControlKind::TextBox {
                    text,
                    as_text,
                    unit,
                },
            })
        }
        other => Err(validation(
            child_path(path, "kind"),
            format!("unknown control kind {other:?}"),
        )),
    }
}

fn validate_control_label(label: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if label.trim().is_empty() {
        return Err(validation(path, "expected a non-empty label"));
    }
    if label.len() > MAX_CONTROL_LABEL_LEN {
        return Err(validation(
            path,
            format!("label exceeds maximum {MAX_CONTROL_LABEL_LEN} bytes"),
        ));
    }
    if label.chars().any(char::is_control) {
        return Err(validation(
            path,
            "label must not contain control characters",
        ));
    }
    Ok(())
}

fn validate_control_unit(unit: &Option<String>, path: &JsonPath<'_>) -> Result<(), McrabError> {
    let Some(symbol) = unit else {
        return Ok(());
    };
    let trimmed = symbol.trim();
    if trimmed.is_empty() {
        return Err(validation(path, "expected a non-empty unit symbol"));
    }
    if let Err(message) = crate::validate_control_unit_symbol(trimmed) {
        return Err(validation(path, message));
    }
    Ok(())
}

fn validate_control_region(control: &ControlRegion, path: &JsonPath<'_>) -> Result<(), McrabError> {
    // A control without a name defines nothing, and the label is optional.
    if !control.variable.is_empty() {
        validate_identifier(&control.variable, &child_path(path, "variable"))?;
    }
    if !control.label.is_empty() {
        validate_control_label(&control.label, &child_path(path, "label"))?;
    }
    match &control.kind {
        ControlKind::Slider {
            min,
            max,
            step,
            value,
            unit,
            ..
        } => {
            if !min.is_finite() || !max.is_finite() || *min >= *max {
                return Err(validation(
                    path,
                    "slider bounds must be finite with min < max",
                ));
            }
            if !step.is_finite() || *step <= 0.0 {
                return Err(validation(path, "slider step must be finite and positive"));
            }
            if !value.is_finite() || *value < *min || *value > *max {
                return Err(validation(path, "slider value must lie within [min, max]"));
            }
            validate_control_unit(unit, &child_path(path, "unit"))?;
        }
        ControlKind::CheckBox { on, off, unit, .. } => {
            for (key, value) in [("on", on), ("off", off)] {
                if !value.is_finite() {
                    return Err(validation(
                        child_path(path, key),
                        "expected a finite number",
                    ));
                }
            }
            validate_control_unit(unit, &child_path(path, "unit"))?;
        }
        ControlKind::Button { .. } => {}
        ControlKind::Choice {
            columns,
            rows,
            selected,
            ..
        } => {
            let columns_path = child_path(path, "columns");
            check_choice_count(columns.len(), MAX_CONTROL_COLUMNS, &columns_path)?;
            for (index, column) in columns.iter().enumerate() {
                let column_path = index_path(&columns_path, index);
                if !column.title.is_empty() {
                    validate_control_label(&column.title, &child_path(&column_path, "title"))?;
                }
                validate_control_unit(&column.unit, &child_path(&column_path, "unit"))?;
            }
            let rows_path = child_path(path, "rows");
            check_choice_count(rows.len(), MAX_CONTROL_ROWS, &rows_path)?;
            if *selected >= rows.len() {
                return Err(validation(
                    child_path(path, "selected"),
                    "selected row index is out of range",
                ));
            }
            for (index, row) in rows.iter().enumerate() {
                let row_path = index_path(&rows_path, index);
                validate_control_label(&row.label, &child_path(&row_path, "label"))?;
                if row.values.len() != columns.len() {
                    return Err(validation(
                        child_path(&row_path, "values"),
                        format!("expected {} values", columns.len()),
                    ));
                }
                if row.values.iter().flatten().any(|value| !value.is_finite()) {
                    return Err(validation(
                        child_path(&row_path, "values"),
                        "expected finite numbers",
                    ));
                }
            }
        }
        ControlKind::TextBox {
            text,
            as_text,
            unit,
        } => {
            if text.len() > MAX_CONTROL_TEXT_LEN {
                return Err(validation(
                    child_path(path, "text"),
                    format!("text exceeds maximum {MAX_CONTROL_TEXT_LEN} bytes"),
                ));
            }
            let number = text.trim().parse::<f64>().ok();
            if !as_text && !number.is_some_and(f64::is_finite) {
                return Err(validation(
                    child_path(path, "text"),
                    "expected a finite numeric value",
                ));
            }
            validate_control_unit(unit, &child_path(path, "unit"))?;
        }
    }
    Ok(())
}

fn validate_header_footer_item(
    item: &HeaderFooterItem,
    path: &JsonPath<'_>,
    json_depth: usize,
) -> Result<(), McrabError> {
    check_json_depth(json_depth, path)?;
    if let Some(position) = item.position {
        let position_path = child_path(path, "position");
        for (name, value) in [("x", position.x), ("y", position.y)] {
            if !value.is_finite() {
                return Err(validation(
                    child_path(&position_path, name),
                    "expected a finite number",
                ));
            }
        }
    }
    if let Some(size) = item.size {
        let size_path = child_path(path, "size");
        validate_positive_f32(size.width, &child_path(&size_path, "width"), None)?;
        validate_positive_f32(size.height, &child_path(&size_path, "height"), None)?;
    }
    match &item.content {
        HeaderFooterContent::Text(text) => {
            if text.len() > MAX_HEADER_FOOTER_TEXT_BYTES {
                return Err(validation(
                    child_path(path, "text"),
                    format!(
                        "header/footer text is {} bytes, exceeding maximum {MAX_HEADER_FOOTER_TEXT_BYTES} bytes",
                        text.len()
                    ),
                ));
            }
        }
        HeaderFooterContent::Math(_) => {}
        HeaderFooterContent::Image(image) => {
            validate_image_content(image, path)?;
        }
        HeaderFooterContent::Field(_) => {}
        HeaderFooterContent::RichText(rich) => {
            validate_header_footer_rich_text(rich, path)?;
        }
    }
    Ok(())
}

fn validate_header_footer_rich_text(
    rich: &HeaderFooterRichText,
    path: &JsonPath<'_>,
) -> Result<(), McrabError> {
    let runs_path = child_path(path, "runs");
    if rich.runs.len() > MAX_HEADER_FOOTER_ITEMS {
        return Err(validation(
            runs_path,
            format!(
                "run count {} exceeds maximum {MAX_HEADER_FOOTER_ITEMS}",
                rich.runs.len()
            ),
        ));
    }
    for (index, run) in rich.runs.iter().enumerate() {
        let run_path = index_path(&runs_path, index);
        validate_text_run_style(&run.style, &child_path(&run_path, "style"))?;
        if let HeaderFooterRunContent::Text(text) = &run.content
            && text.len() > MAX_HEADER_FOOTER_TEXT_BYTES
        {
            return Err(validation(
                child_path(&run_path, "text"),
                format!(
                    "header/footer text is {} bytes, exceeding maximum {MAX_HEADER_FOOTER_TEXT_BYTES} bytes",
                    text.len()
                ),
            ));
        }
    }
    Ok(())
}

fn validate_header_footer(set: &HeaderFooterSet) -> Result<(), McrabError> {
    if set.starting_page_number > MAX_PAGE_NUMBER {
        return Err(validation(
            "header_footer.starting_page_number",
            format!(
                "starting page number {} exceeds maximum {MAX_PAGE_NUMBER}",
                set.starting_page_number
            ),
        ));
    }
    if set.total_pages_offset.abs() > MAX_TOTAL_PAGES_OFFSET {
        return Err(validation(
            "header_footer.total_pages_offset",
            format!(
                "total pages offset {} exceeds maximum {MAX_TOTAL_PAGES_OFFSET}",
                set.total_pages_offset
            ),
        ));
    }
    let collections: [(&str, &[HeaderFooterItem]); 4] = [
        ("header", &set.header),
        ("footer", &set.footer),
        ("first_page_header", &set.first_page_header),
        ("first_page_footer", &set.first_page_footer),
    ];
    for (name, items) in collections {
        if items.len() > MAX_HEADER_FOOTER_ITEMS {
            return Err(validation(
                child_path(&JsonPath::Root("header_footer"), name),
                format!(
                    "item count {} exceeds maximum {MAX_HEADER_FOOTER_ITEMS}",
                    items.len()
                ),
            ));
        }
        for (index, item) in items.iter().enumerate() {
            let zone_path = child_path(&JsonPath::Root("header_footer"), name);
            let item_path = index_path(&zone_path, index);
            validate_header_footer_item(item, &item_path, 4)?;
        }
    }
    Ok(())
}

fn parse_worksheet(object: &JsonObject) -> Result<Worksheet, McrabError> {
    let found_format = match object.get("format") {
        None => "missing".to_string(),
        Some(JsonValue::String(value)) => format!("{value:?}"),
        Some(_) => "<non-string>".to_string(),
    };
    if object.get("format").and_then(JsonValue::as_str) != Some(FORMAT_NAME) {
        return Err(McrabError::UnsupportedFormat(found_format));
    }

    let found_version = match object.get("version") {
        None => "missing".to_string(),
        Some(JsonValue::Number(number)) => number.to_string(),
        Some(JsonValue::String(value)) => format!("{value:?}"),
        Some(other) => other.to_serde().to_string(),
    };
    match object.get("version") {
        Some(JsonValue::Number(number)) => match number.as_u64() {
            Some(version) if version <= u64::from(MAX_SUPPORTED_VERSION) => {}
            _ => {
                return Err(McrabError::UnsupportedVersion {
                    found: found_version,
                    max_supported: MAX_SUPPORTED_VERSION,
                });
            }
        },
        _ => {
            return Err(McrabError::UnsupportedVersion {
                found: found_version,
                max_supported: MAX_SUPPORTED_VERSION,
            });
        }
    }

    check_unknown_fields(
        object,
        &[
            "format",
            "version",
            "title",
            "pages",
            "regions",
            "settings",
            "header_footer",
            "metadata",
        ],
        &JsonPath::DOCUMENT,
    )?;

    let title = require_string(object, "title", &JsonPath::DOCUMENT)?.to_string();
    let pages = parse_pages(require_field(object, "pages", &JsonPath::DOCUMENT)?)?;
    let (regions, region_sizes) = parse_regions(
        require_field(object, "regions", &JsonPath::DOCUMENT)?,
        pages.len(),
    )?;
    let WorksheetSettings {
        settings,
        calculation,
        result_format,
        page_presentation,
        page_margins,
        margins_fitted,
        text_defaults,
        text_styles,
        math_format,
        spelling,
    } = parse_worksheet_settings(require_field(object, "settings", &JsonPath::DOCUMENT)?)?;
    let header_footer = match object.get("header_footer") {
        Some(value) => parse_header_footer(value)?,
        None => HeaderFooterSet::default(),
    };
    validate_header_footer(&header_footer)?;
    let metadata = match object.get("metadata") {
        Some(value) => parse_metadata(value)?,
        None => Metadata::new(),
    };

    let mut next_id = 0u64;
    let mut region_pages = std::collections::BTreeMap::new();
    for (index, parsed) in regions.iter().enumerate() {
        let max_next = parsed.id.checked_add(1).ok_or_else(|| {
            validation(
                child_path(&index_path(&JsonPath::Root("regions"), index), "id"),
                "region id u64::MAX leaves no representable next id",
            )
        })?;
        if max_next > next_id {
            next_id = max_next;
        }
        let nested_max = max_nested_region_id(&parsed.region.kind);
        if let Some(nested_id) = nested_max.and_then(|id| id.checked_add(1)) {
            if nested_id > next_id {
                next_id = nested_id;
            }
        } else if nested_max == Some(u64::MAX) {
            return Err(validation(
                index_path(&JsonPath::Root("regions"), index),
                "nested region id u64::MAX leaves no representable next id",
            ));
        }
        if parsed.page != 0 {
            region_pages.insert(parsed.id, parsed.page);
        }
    }

    Ok(Worksheet {
        title,
        pages,
        settings,
        calculation,
        result_format,
        header_footer,
        page_presentation,
        page_margins,
        margins_fitted,
        text_defaults,
        text_styles,
        math_format,
        spelling,
        metadata,
        region_sizes,
        region_pages,
        regions: regions.into_iter().map(|parsed| parsed.region).collect(),
        next_id,
    })
}

fn max_rich_text_embedded_id(document: &RichTextDocument) -> Option<u64> {
    document.embedded_math().map(|embedded| embedded.id).max()
}

fn max_nested_region_id(kind: &RegionKind) -> Option<u64> {
    fn record(max_id: &mut Option<u64>, candidate: u64) {
        if max_id.is_none_or(|current| candidate > current) {
            *max_id = Some(candidate);
        }
    }
    fn walk(region: &Region, max_id: &mut Option<u64>) {
        match &region.kind {
            RegionKind::Area(area) => {
                for child in &area.children {
                    record(max_id, child.id);
                    walk(child, max_id);
                }
            }
            RegionKind::SolveBlock(block) => {
                for child in &block.children {
                    record(max_id, child.region.id);
                    walk(&child.region, max_id);
                }
            }
            RegionKind::RichText(document) => {
                if let Some(id) = max_rich_text_embedded_id(document) {
                    record(max_id, id);
                }
            }
            _ => {}
        }
    }
    let mut max_id = None;
    match kind {
        RegionKind::Area(area) => {
            for child in &area.children {
                record(&mut max_id, child.id);
                walk(child, &mut max_id);
            }
        }
        RegionKind::SolveBlock(block) => {
            for child in &block.children {
                record(&mut max_id, child.region.id);
                walk(&child.region, &mut max_id);
            }
        }
        RegionKind::RichText(document) => {
            if let Some(id) = max_rich_text_embedded_id(document) {
                record(&mut max_id, id);
            }
        }
        _ => {}
    }
    max_id
}

struct ParsedRegion {
    id: u64,
    page: usize,
    region: Region,
}

/// What the regions read so far have in common.
#[derive(Default)]
struct SeenRegions {
    ids: HashSet<u64>,
    sizes: BTreeMap<u64, Size>,
}

fn parse_pages(value: &JsonValue) -> Result<Vec<Page>, McrabError> {
    let array = value
        .as_array()
        .ok_or_else(|| validation("pages", "expected an array of pages"))?;
    if array.is_empty() {
        return Err(validation("pages", "must contain at least one page"));
    }
    let mut pages = Vec::with_capacity(array.len());
    for (index, value) in array.iter().enumerate() {
        let path = index_path(&JsonPath::Root("pages"), index);
        let object = expect_object(value, &path)?;
        check_unknown_fields(object, &["width", "height"], &path)?;
        let width_path = child_path(&path, "width");
        let height_path = child_path(&path, "height");
        let width = parse_positive_f32(
            require_f64(object, "width", &path)?,
            &width_path,
            Some(MAX_PAGE_DIMENSION_PT),
        )?;
        let height = parse_positive_f32(
            require_f64(object, "height", &path)?,
            &height_path,
            Some(MAX_PAGE_DIMENSION_PT),
        )?;
        pages.push(Page { width, height });
    }
    Ok(pages)
}

/// Everything stored in the `settings` object.
struct WorksheetSettings {
    settings: Settings,
    calculation: CalculationSettings,
    result_format: ResultFormat,
    page_presentation: PagePresentation,
    page_margins: Option<PageMargins>,
    margins_fitted: bool,
    text_defaults: TextDefaults,
    text_styles: TextStyles,
    math_format: MathFormat,
    spelling: SpellingSettings,
}

fn parse_worksheet_settings(value: &JsonValue) -> Result<WorksheetSettings, McrabError> {
    let object = expect_object(value, &JsonPath::Root("settings"))?;
    check_unknown_fields(
        object,
        &[
            "unit_system",
            "show_units",
            "precision",
            "calculation",
            "result_format",
            "page_presentation",
            "page_margins",
            "text_defaults",
            "text_styles",
            "math_format",
            "spelling",
        ],
        &JsonPath::Root("settings"),
    )?;
    let unit_system = match require_string(object, "unit_system", &JsonPath::Root("settings"))? {
        "si" => UnitSystem::Si,
        "us" => UnitSystem::Us,
        "cgs" => UnitSystem::Cgs,
        other => {
            return Err(validation(
                "settings.unit_system",
                format!("unknown unit system {other:?}"),
            ));
        }
    };
    let show_units = require_bool(object, "show_units", &JsonPath::Root("settings"))?;
    let precision_value = require_u64(object, "precision", &JsonPath::Root("settings"))?;
    if !(1..=15).contains(&precision_value) {
        return Err(validation(
            "settings.precision",
            format!("precision {precision_value} is outside 1..=15"),
        ));
    }
    let calculation = match object.get("calculation") {
        Some(value) => parse_calculation_settings(value, &JsonPath::Root("settings.calculation"))?,
        None => CalculationSettings::default(),
    };
    let result_format = match object.get("result_format") {
        Some(value) => parse_result_format(value, &JsonPath::Root("settings.result_format"))?,
        None => ResultFormat::for_new_worksheets(),
    };
    let page_presentation = match object.get("page_presentation") {
        Some(value) => {
            parse_page_presentation(value, &JsonPath::Root("settings.page_presentation"))?
        }
        None => PagePresentation::default(),
    };
    let page_margins = object
        .get("page_margins")
        .map(|value| parse_page_margins(value, &JsonPath::Root("settings.page_margins")))
        .transpose()?;
    let (page_margins, margins_fitted) = match page_margins {
        Some((margins, fitted)) => (Some(margins), fitted),
        None => (None, false),
    };
    let text_defaults = match object.get("text_defaults") {
        Some(value) => parse_text_defaults(value, &JsonPath::Root("settings.text_defaults"))?,
        None => TextDefaults::default(),
    };
    let text_styles = match object.get("text_styles") {
        Some(value) => parse_text_styles(value, &JsonPath::Root("settings.text_styles"))?,
        None => TextStyles::default(),
    };
    let math_format = optional_math_format(object, &JsonPath::Root("settings"))?;
    let spelling = match object.get("spelling") {
        Some(value) => parse_spelling(value, &JsonPath::Root("settings.spelling"))?,
        None => SpellingSettings::default(),
    };
    Ok(WorksheetSettings {
        settings: Settings {
            unit_system,
            show_units,
            precision: precision_value as u8,
        },
        calculation,
        result_format,
        page_presentation,
        page_margins,
        margins_fitted,
        text_defaults,
        text_styles,
        math_format,
        spelling,
    })
}

fn parse_text_styles(value: &JsonValue, path: &JsonPath<'_>) -> Result<TextStyles, McrabError> {
    let array = value
        .as_array()
        .ok_or_else(|| validation(path, "expected an array of text styles"))?;
    if array.len() > MAX_TEXT_STYLES {
        return Err(validation(
            path,
            format!("more than {MAX_TEXT_STYLES} text styles"),
        ));
    }
    let mut styles = TextStyles::default();
    for (index, value) in array.iter().enumerate() {
        let path = &index_path(path, index);
        let object = expect_object(value, path)?;
        check_unknown_fields(object, &["name", "paragraph", "format"], path)?;
        let name = require_string(object, "name", path)?.to_owned();
        let paragraph = match object.get("paragraph") {
            Some(value) => parse_paragraph_style(value, &child_path(path, "paragraph"))?,
            None => ParagraphStyle::default(),
        };
        let format = match object.get("format") {
            Some(value) => parse_text_run_style(value, &child_path(path, "format"))?,
            None => TextRunStyle::default(),
        };
        let style = TextStyle {
            id: paragraph.style_name,
            name,
            format,
            alignment: paragraph.alignment,
            list_kind: paragraph.list_kind,
            indent_level: paragraph.indent_level,
        };
        validate_text_style(&style, &styles, path)?;
        styles.insert(style);
    }
    Ok(styles)
}

/// Check that `style` can stand beside the `other` styles of a worksheet.
fn validate_text_style(
    style: &TextStyle,
    others: &TextStyles,
    path: &JsonPath<'_>,
) -> Result<(), McrabError> {
    let name = child_path(path, "name");
    if style.name.trim().is_empty() || style.name.len() > MAX_TEXT_STYLE_NAME_BYTES {
        return Err(validation(name, "the name is empty or too long"));
    }
    if others.is_changed(style.id) {
        return Err(validation(path, "the text style is there twice"));
    }
    if others.is_name_taken(&style.name, Some(style.id)) {
        return Err(validation(
            name,
            format!("two text styles are called {:?}", style.name),
        ));
    }
    if style.format.script != TextScript::Normal {
        return Err(validation(
            child_path(path, "format"),
            "a text style cannot be a subscript or superscript",
        ));
    }
    Ok(())
}

/// Read the `math_format` of a worksheet or region, if there is one.
fn optional_math_format(
    object: &JsonObject,
    path: &JsonPath<'_>,
) -> Result<MathFormat, McrabError> {
    let Some(value) = object.get("math_format") else {
        return Ok(MathFormat::default());
    };
    let path = &child_path(path, "math_format");
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "font_family",
            "font_size",
            "bold",
            "italic",
            "underline",
            "color",
            "highlight",
        ],
        path,
    )?;
    let (font_family, font_size) = parse_font(object, path)?;
    Ok(MathFormat {
        font_family,
        font_size,
        bold: optional_bool(object, "bold", path)?,
        italic: optional_bool(object, "italic", path)?,
        underline: optional_bool(object, "underline", path)?,
        color: optional_hex_color(object, "color", path)?,
        highlight: optional_hex_color(object, "highlight", path)?,
    })
}

fn parse_text_defaults(value: &JsonValue, path: &JsonPath<'_>) -> Result<TextDefaults, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["style", "background"], path)?;
    let style = match object.get("style") {
        Some(value) => parse_text_run_style(value, &child_path(path, "style"))?,
        None => TextRunStyle::default(),
    };
    Ok(TextDefaults {
        style,
        background: optional_hex_color(object, "background", path)?,
    })
}

fn parse_spelling(value: &JsonValue, path: &JsonPath<'_>) -> Result<SpellingSettings, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["enabled", "language", "ignored"], path)?;
    let language = match object.get("language") {
        Some(_) => Some(require_string(object, "language", path)?.to_owned()),
        None => None,
    };
    let ignored_path = child_path(path, "ignored");
    let not_words = || validation(ignored_path, "expected a list of words");
    let ignored = match object.get("ignored") {
        Some(value) => (value.as_array().ok_or_else(not_words)?.iter())
            .map(|word| word.as_str().map(str::to_owned).ok_or_else(not_words))
            .collect::<Result<_, _>>()?,
        None => Default::default(),
    };
    let settings = SpellingSettings {
        enabled: optional_bool(object, "enabled", path)?.unwrap_or(true),
        language,
        ignored,
    };
    validate_spelling(&settings, path)?;
    Ok(settings)
}

fn validate_spelling(settings: &SpellingSettings, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if let Some(tag) = &settings.language
        && !SpellingSettings::is_language_tag(tag)
    {
        return Err(validation(
            child_path(path, "language"),
            "not a language tag",
        ));
    }
    let words = &settings.ignored;
    if words.len() > MAX_IGNORED_WORDS || !words.iter().all(|w| SpellingSettings::is_ignorable(w)) {
        return Err(validation(
            child_path(path, "ignored"),
            "too many words, or not a word",
        ));
    }
    Ok(())
}

/// The margins, and whether the blocks were already fitted into them.
fn parse_page_margins(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<(PageMargins, bool), McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["left", "top", "right", "bottom", "fitted"], path)?;
    let fitted = object.get("fitted").is_some() && require_bool(object, "fitted", path)?;
    let margins = PageMargins {
        left: number_to_f32(
            require_f64(object, "left", path)?,
            &child_path(path, "left"),
        )?,
        top: number_to_f32(require_f64(object, "top", path)?, &child_path(path, "top"))?,
        right: number_to_f32(
            require_f64(object, "right", path)?,
            &child_path(path, "right"),
        )?,
        bottom: number_to_f32(
            require_f64(object, "bottom", path)?,
            &child_path(path, "bottom"),
        )?,
    };
    validate_page_margins(&margins, path)?;
    Ok((margins, fitted))
}

fn validate_page_margins(margins: &PageMargins, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if margins.is_valid() {
        Ok(())
    } else {
        Err(validation(
            path,
            format!("margins must be finite and between 0 and {MAX_PAGE_DIMENSION_PT} points"),
        ))
    }
}

fn parse_page_presentation(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<PagePresentation, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "view_mode",
            "grid_size",
            "show_page_frame",
            "show_hf_grid",
            "show_major_grid",
            "background",
        ],
        path,
    )?;
    let defaults = PagePresentation::default();
    let view_mode = match object.get("view_mode") {
        None => defaults.view_mode,
        Some(JsonValue::String(token)) => PageViewMode::parse(token).ok_or_else(|| {
            validation(
                child_path(path, "view_mode"),
                format!("unknown page view mode {token:?}"),
            )
        })?,
        Some(_) => {
            return Err(validation(
                child_path(path, "view_mode"),
                "expected a string",
            ));
        }
    };
    let grid_size = match object.get("grid_size") {
        None => defaults.grid_size,
        Some(JsonValue::String(token)) => GridSize::parse(token).ok_or_else(|| {
            validation(
                child_path(path, "grid_size"),
                format!("unknown grid size {token:?}"),
            )
        })?,
        Some(_) => {
            return Err(validation(
                child_path(path, "grid_size"),
                "expected a string",
            ));
        }
    };
    let background = match object.get("background") {
        None => defaults.background,
        Some(JsonValue::String(color)) => {
            Some(PagePresentation::parse_background(color).ok_or_else(|| {
                validation(
                    child_path(path, "background"),
                    format!("invalid color {color:?}"),
                )
            })?)
        }
        Some(_) => {
            return Err(validation(
                child_path(path, "background"),
                "expected a string",
            ));
        }
    };
    Ok(PagePresentation {
        view_mode,
        grid_size,
        show_page_frame: optional_bool(object, "show_page_frame", path)?
            .unwrap_or(defaults.show_page_frame),
        show_hf_grid: optional_bool(object, "show_hf_grid", path)?.unwrap_or(defaults.show_hf_grid),
        show_major_grid: optional_bool(object, "show_major_grid", path)?
            .unwrap_or(defaults.show_major_grid),
        background,
    })
}

fn parse_header_footer(value: &JsonValue) -> Result<HeaderFooterSet, McrabError> {
    let path = &JsonPath::Root("header_footer");
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "header",
            "footer",
            "first_page_header",
            "first_page_footer",
            "different_first_page",
            "starting_page_number",
            "total_pages_offset",
        ],
        path,
    )?;
    let defaults = HeaderFooterSet::default();
    let parse_items = |key: &str| -> Result<Vec<HeaderFooterItem>, McrabError> {
        let item_path = child_path(path, key);
        match object.get(key) {
            None => Ok(Vec::new()),
            Some(value) => {
                let array = value.as_array().ok_or_else(|| {
                    validation(item_path, "expected an array of header/footer items")
                })?;
                if array.len() > MAX_HEADER_FOOTER_ITEMS {
                    return Err(validation(
                        item_path,
                        format!(
                            "item count {} exceeds maximum {MAX_HEADER_FOOTER_ITEMS}",
                            array.len()
                        ),
                    ));
                }
                let mut items = Vec::with_capacity(array.len());
                for (index, value) in array.iter().enumerate() {
                    items.push(parse_header_footer_item(
                        value,
                        &index_path(&item_path, index),
                    )?);
                }
                Ok(items)
            }
        }
    };
    let header = parse_items("header")?;
    let footer = parse_items("footer")?;
    let first_page_header = parse_items("first_page_header")?;
    let first_page_footer = parse_items("first_page_footer")?;
    let different_first_page = optional_bool(object, "different_first_page", path)?
        .unwrap_or(defaults.different_first_page);
    let starting_page_number = match optional_u64(object, "starting_page_number", path)? {
        None => defaults.starting_page_number,
        Some(value) => u32::try_from(value).map_err(|_| {
            validation(
                child_path(path, "starting_page_number"),
                "starting page number is outside the u32 range",
            )
        })?,
    };
    if starting_page_number > MAX_PAGE_NUMBER {
        return Err(validation(
            child_path(path, "starting_page_number"),
            format!("starting page number exceeds maximum {MAX_PAGE_NUMBER}"),
        ));
    }
    let total_pages_offset = match optional_i32(object, "total_pages_offset", path)? {
        None => defaults.total_pages_offset,
        Some(value) => value,
    };
    if total_pages_offset.abs() > MAX_TOTAL_PAGES_OFFSET {
        return Err(validation(
            child_path(path, "total_pages_offset"),
            format!("total pages offset exceeds maximum {MAX_TOTAL_PAGES_OFFSET}"),
        ));
    }
    Ok(HeaderFooterSet {
        header,
        footer,
        first_page_header,
        first_page_footer,
        different_first_page,
        starting_page_number,
        total_pages_offset,
    })
}

fn parse_header_footer_item(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<HeaderFooterItem, McrabError> {
    let object = expect_object(value, path)?;
    let kind_path = child_path(path, "kind");
    let kind = require_field(object, "kind", path)?
        .as_str()
        .ok_or_else(|| validation(kind_path, "expected a string"))?;
    let position = object
        .get("position")
        .map(|value| parse_position(value, &child_path(path, "position")))
        .transpose()?;
    let size = object
        .get("size")
        .map(|value| parse_size(value, &child_path(path, "size")))
        .transpose()?;
    let content = match kind {
        "text" => {
            check_unknown_fields(object, &["kind", "position", "size", "text"], path)?;
            let text = require_string(object, "text", path)?;
            if text.len() > MAX_HEADER_FOOTER_TEXT_BYTES {
                return Err(validation(
                    child_path(path, "text"),
                    format!(
                        "header/footer text is {} bytes, exceeding maximum {MAX_HEADER_FOOTER_TEXT_BYTES} bytes",
                        text.len()
                    ),
                ));
            }
            HeaderFooterContent::Text(text.to_string())
        }
        "math" => {
            check_unknown_fields(object, &["kind", "position", "size", "statement"], path)?;
            let statement = parse_statement(
                require_field(object, "statement", path)?,
                &child_path(path, "statement"),
            )?;
            HeaderFooterContent::Math(statement)
        }
        "image" => {
            check_unknown_fields(
                object,
                &[
                    "kind",
                    "position",
                    "size",
                    "source",
                    "display_width",
                    "display_height",
                    "preserve_aspect_ratio",
                ],
                path,
            )?;
            let image = parse_image_content_fields(object, path)?;
            HeaderFooterContent::Image(image)
        }
        "field" => {
            check_unknown_fields(object, &["kind", "position", "size", "field"], path)?;
            let field_path = child_path(path, "field");
            let token = require_string(object, "field", path)?;
            let field = HeaderFooterField::parse(token).ok_or_else(|| {
                validation(field_path, format!("unknown header/footer field {token:?}"))
            })?;
            HeaderFooterContent::Field(field)
        }
        "rich_text" => {
            check_unknown_fields(
                object,
                &["kind", "position", "size", "alignment", "runs"],
                path,
            )?;
            let alignment = match object.get("alignment") {
                None => TextAlignment::Left,
                Some(JsonValue::String(token)) => TextAlignment::parse(token).ok_or_else(|| {
                    validation(
                        child_path(path, "alignment"),
                        format!("unknown header/footer alignment {token:?}"),
                    )
                })?,
                Some(_) => {
                    return Err(validation(
                        child_path(path, "alignment"),
                        "expected a string",
                    ));
                }
            };
            let runs_path = child_path(path, "runs");
            let runs_value = require_field(object, "runs", path)?;
            let runs = runs_value
                .as_array()
                .ok_or_else(|| validation(runs_path, "expected an array of header/footer runs"))?;
            if runs.len() > MAX_HEADER_FOOTER_ITEMS {
                return Err(validation(
                    runs_path,
                    format!(
                        "run count {} exceeds maximum {MAX_HEADER_FOOTER_ITEMS}",
                        runs.len()
                    ),
                ));
            }
            let mut parsed = Vec::with_capacity(runs.len());
            for (index, run) in runs.iter().enumerate() {
                parsed.push(parse_header_footer_run(
                    run,
                    &index_path(&runs_path, index),
                )?);
            }
            HeaderFooterContent::RichText(HeaderFooterRichText {
                alignment,
                runs: parsed,
            })
        }
        other => {
            return Err(unsupported_feature(
                kind_path,
                format!("unknown or reserved header/footer item kind {other:?}"),
            ));
        }
    };
    Ok(HeaderFooterItem {
        content,
        position,
        size,
    })
}

fn parse_header_footer_run(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<HeaderFooterRun, McrabError> {
    let object = expect_object(value, path)?;
    let kind_path = child_path(path, "kind");
    let kind = require_field(object, "kind", path)?
        .as_str()
        .ok_or_else(|| validation(kind_path, "expected a string"))?;
    let style = match object.get("style") {
        None => TextRunStyle::default(),
        Some(value) => parse_text_run_style(value, &child_path(path, "style"))?,
    };
    let content = match kind {
        "text" => {
            check_unknown_fields(object, &["kind", "text", "style"], path)?;
            let text = require_string(object, "text", path)?;
            if text.len() > MAX_HEADER_FOOTER_TEXT_BYTES {
                return Err(validation(
                    child_path(path, "text"),
                    format!(
                        "header/footer text is {} bytes, exceeding maximum {MAX_HEADER_FOOTER_TEXT_BYTES} bytes",
                        text.len()
                    ),
                ));
            }
            HeaderFooterRunContent::Text(text.to_string())
        }
        "field" => {
            check_unknown_fields(object, &["kind", "field", "style"], path)?;
            let field_path = child_path(path, "field");
            let token = require_string(object, "field", path)?;
            let field = HeaderFooterField::parse(token).ok_or_else(|| {
                validation(field_path, format!("unknown header/footer field {token:?}"))
            })?;
            HeaderFooterRunContent::Field(field)
        }
        "math" => {
            check_unknown_fields(object, &["kind", "statement", "style"], path)?;
            let statement = parse_statement(
                require_field(object, "statement", path)?,
                &child_path(path, "statement"),
            )?;
            HeaderFooterRunContent::Math(statement)
        }
        other => {
            return Err(unsupported_feature(
                kind_path,
                format!("unknown or reserved header/footer run kind {other:?}"),
            ));
        }
    };
    Ok(HeaderFooterRun { content, style })
}

fn parse_image_source(value: &JsonValue, path: &JsonPath<'_>) -> Result<ImageSource, McrabError> {
    let object = expect_object(value, path)?;
    let kind_path = child_path(path, "kind");
    let kind = require_field(object, "kind", path)?
        .as_str()
        .ok_or_else(|| validation(kind_path, "expected a string"))?;
    match kind {
        "embedded" => {
            check_unknown_fields(object, &["kind", "format", "data"], path)?;
            let format_path = child_path(path, "format");
            let format_token = require_string(object, "format", path)?;
            let format = ImageFormat::parse(format_token).ok_or_else(|| {
                validation(
                    format_path,
                    format!("unknown image format {format_token:?}"),
                )
            })?;
            let data_path = child_path(path, "data");
            let data = require_string(object, "data", path)?;
            validate_embedded_image(format, data, &data_path)?;
            Ok(ImageSource::Embedded {
                format,
                base64: data.to_string(),
            })
        }
        "path" => {
            check_unknown_fields(object, &["kind", "path"], path)?;
            let reference_path = child_path(path, "path");
            let reference = require_string(object, "path", path)?;
            validate_relative_path(reference, &reference_path, None)?;
            Ok(ImageSource::Path(reference.to_string()))
        }
        other => Err(unsupported_feature(
            kind_path,
            format!("unknown or reserved image source kind {other:?}"),
        )),
    }
}

fn parse_image_content_fields(
    object: &JsonObject,
    path: &JsonPath<'_>,
) -> Result<ImageContent, McrabError> {
    let source = parse_image_source(
        require_field(object, "source", path)?,
        &child_path(path, "source"),
    )?;
    let width_path = child_path(path, "display_width");
    let width = parse_positive_f32(
        require_f64(object, "display_width", path)?,
        &width_path,
        Some(MAX_IMAGE_DISPLAY_PT),
    )?;
    let height_path = child_path(path, "display_height");
    let height = parse_positive_f32(
        require_f64(object, "display_height", path)?,
        &height_path,
        Some(MAX_IMAGE_DISPLAY_PT),
    )?;
    Ok(ImageContent {
        source,
        display_width: width,
        display_height: height,
        preserve_aspect_ratio: require_bool(object, "preserve_aspect_ratio", path)?,
    })
}

fn optional_bool(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<bool>, McrabError> {
    match object.get(key) {
        None => Ok(None),
        Some(JsonValue::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(validation(child_path(path, key), "expected a boolean")),
    }
}

fn optional_u64(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<u64>, McrabError> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => value.as_u64().map(Some).ok_or_else(|| {
            validation(
                child_path(path, key),
                "expected a non-negative integer representable as u64",
            )
        }),
    }
}

fn optional_i32(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<i32>, McrabError> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => {
            let Some(integer) = value.as_i64() else {
                return Err(validation(
                    child_path(path, key),
                    "expected a signed 32-bit integer",
                ));
            };
            i32::try_from(integer).map(Some).map_err(|_| {
                validation(
                    child_path(path, key),
                    format!("integer {integer} is outside the i32 range"),
                )
            })
        }
    }
}

fn optional_u8(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<u8>, McrabError> {
    match optional_u64(object, key, path)? {
        None => Ok(None),
        Some(value) => u8::try_from(value).map(Some).map_err(|_| {
            validation(
                child_path(path, key),
                format!("integer {value} is outside the u8 range"),
            )
        }),
    }
}

fn optional_u16(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<u16>, McrabError> {
    match optional_u64(object, key, path)? {
        None => Ok(None),
        Some(value) => u16::try_from(value).map(Some).map_err(|_| {
            validation(
                child_path(path, key),
                format!("integer {value} is outside the u16 range"),
            )
        }),
    }
}

fn optional_f64(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<f64>, McrabError> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => {
            let number = value
                .as_f64()
                .ok_or_else(|| validation(child_path(path, key), "expected a JSON number"))?;
            if !number.is_finite() {
                return Err(validation(
                    child_path(path, key),
                    "expected a finite number",
                ));
            }
            Ok(Some(number))
        }
    }
}

fn optional_token<T>(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<T>, McrabError>
where
    T: std::str::FromStr<Err = SettingsError>,
{
    match object.get(key) {
        None => Ok(None),
        Some(JsonValue::String(token)) => token
            .parse::<T>()
            .map(Some)
            .map_err(|error| validation(child_path(path, key), error.message)),
        Some(_) => Err(validation(child_path(path, key), "expected a string")),
    }
}

fn validate_parsed_settings<T>(
    result: &T,
    path: &JsonPath<'_>,
    validate: impl FnOnce(&T) -> Result<(), SettingsError>,
) -> Result<(), McrabError> {
    validate(result).map_err(|error| validation(child_path(path, &error.field), error.message))
}

fn parse_calculation_settings(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<CalculationSettings, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "origin",
            "tol",
            "ctol",
            "random_seed",
            "auto_recalculate",
            "strict_singularity_check",
            "exact_boolean",
            "strings_use_origin",
            "units_in_symbolics",
            "constants_in_symbolics",
            "zero_over_zero",
        ],
        path,
    )?;
    let defaults = CalculationSettings::default();
    let result = CalculationSettings {
        origin: optional_i32(object, "origin", path)?.unwrap_or(defaults.origin),
        tol: optional_f64(object, "tol", path)?.unwrap_or(defaults.tol),
        ctol: optional_f64(object, "ctol", path)?.unwrap_or(defaults.ctol),
        random_seed: optional_u64(object, "random_seed", path)?.unwrap_or(defaults.random_seed),
        auto_recalculate: optional_bool(object, "auto_recalculate", path)?
            .unwrap_or(defaults.auto_recalculate),
        strict_singularity_check: optional_bool(object, "strict_singularity_check", path)?
            .unwrap_or(defaults.strict_singularity_check),
        exact_boolean: optional_bool(object, "exact_boolean", path)?
            .unwrap_or(defaults.exact_boolean),
        strings_use_origin: optional_bool(object, "strings_use_origin", path)?
            .unwrap_or(defaults.strings_use_origin),
        units_in_symbolics: optional_bool(object, "units_in_symbolics", path)?
            .unwrap_or(defaults.units_in_symbolics),
        constants_in_symbolics: optional_bool(object, "constants_in_symbolics", path)?
            .unwrap_or(defaults.constants_in_symbolics),
        zero_over_zero: optional_token::<ZeroOverZeroPolicy>(object, "zero_over_zero", path)?
            .unwrap_or(defaults.zero_over_zero),
    };
    validate_parsed_settings(&result, path, CalculationSettings::validate)?;
    Ok(result)
}

fn parse_number_style(object: &JsonObject, path: &JsonPath<'_>) -> Result<NumberStyle, McrabError> {
    Ok(
        optional_token::<NumberStyle>(object, "number_style", path)?
            .unwrap_or(NumberStyle::General),
    )
}

fn parse_radix(object: &JsonObject, path: &JsonPath<'_>) -> Result<Radix, McrabError> {
    Ok(optional_token::<Radix>(object, "radix", path)?.unwrap_or(Radix::Decimal))
}

fn parse_complex_display(
    object: &JsonObject,
    path: &JsonPath<'_>,
) -> Result<ComplexDisplay, McrabError> {
    Ok(
        optional_token::<ComplexDisplay>(object, "complex_display", path)?
            .unwrap_or(ComplexDisplay::CartesianI),
    )
}

fn parse_result_format(value: &JsonValue, path: &JsonPath<'_>) -> Result<ResultFormat, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "number_style",
            "precision",
            "show_trailing_zeros",
            "use_e_notation",
            "use_mixed_numbers",
            "radix",
            "complex_display",
            "exponential_threshold",
            "zero_threshold",
            "complex_threshold",
            "matrix",
            "unit",
        ],
        path,
    )?;
    let defaults = ResultFormat::default();
    let matrix = match object.get("matrix") {
        Some(value) => parse_matrix_format(value, &child_path(path, "matrix"))?,
        None => defaults.matrix,
    };
    let unit = match object.get("unit") {
        Some(value) => parse_unit_format(value, &child_path(path, "unit"))?,
        None => defaults.unit,
    };
    let result = ResultFormat {
        number_style: parse_number_style(object, path)?,
        precision: optional_u8(object, "precision", path)?.unwrap_or(defaults.precision),
        show_trailing_zeros: optional_bool(object, "show_trailing_zeros", path)?
            .unwrap_or(defaults.show_trailing_zeros),
        use_e_notation: optional_bool(object, "use_e_notation", path)?
            .unwrap_or(defaults.use_e_notation),
        use_mixed_numbers: optional_bool(object, "use_mixed_numbers", path)?
            .unwrap_or(defaults.use_mixed_numbers),
        radix: parse_radix(object, path)?,
        complex_display: parse_complex_display(object, path)?,
        exponential_threshold: optional_u8(object, "exponential_threshold", path)?
            .unwrap_or(defaults.exponential_threshold),
        zero_threshold: optional_u16(object, "zero_threshold", path)?
            .unwrap_or(defaults.zero_threshold),
        complex_threshold: optional_u16(object, "complex_threshold", path)?
            .unwrap_or(defaults.complex_threshold),
        matrix,
        unit,
    };
    validate_parsed_settings(&result, path, ResultFormat::validate)?;
    Ok(result)
}

fn parse_matrix_format(value: &JsonValue, path: &JsonPath<'_>) -> Result<MatrixFormat, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &["expand_nested_arrays", "show_indices", "offset", "size"],
        path,
    )?;
    let defaults = MatrixFormat::default();
    let offset = match object.get("offset") {
        Some(value) => parse_table_coordinate(value, &child_path(path, "offset"))?,
        None => defaults.offset,
    };
    let size = match object.get("size") {
        Some(value) => parse_table_size(value, &child_path(path, "size"))?,
        None => defaults.size,
    };
    let result = MatrixFormat {
        expand_nested_arrays: optional_bool(object, "expand_nested_arrays", path)?
            .unwrap_or(defaults.expand_nested_arrays),
        show_indices: optional_bool(object, "show_indices", path)?.unwrap_or(defaults.show_indices),
        offset,
        size,
    };
    validate_parsed_settings(&result, path, MatrixFormat::validate)?;
    Ok(result)
}

fn parse_unit_format(value: &JsonValue, path: &JsonPath<'_>) -> Result<UnitFormat, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &["format_units", "simplify_units", "fractional_unit_exponent"],
        path,
    )?;
    let defaults = UnitFormat::default();
    Ok(UnitFormat {
        format_units: optional_bool(object, "format_units", path)?.unwrap_or(defaults.format_units),
        simplify_units: optional_bool(object, "simplify_units", path)?
            .unwrap_or(defaults.simplify_units),
        fractional_unit_exponent: optional_bool(object, "fractional_unit_exponent", path)?
            .unwrap_or(defaults.fractional_unit_exponent),
    })
}

fn parse_table_coordinate(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<TableCoordinate, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["row", "column"], path)?;
    let row = usize::try_from(require_u64(object, "row", path)?)
        .map_err(|_| validation(child_path(path, "row"), "row index does not fit in usize"))?;
    let column = usize::try_from(require_u64(object, "column", path)?).map_err(|_| {
        validation(
            child_path(path, "column"),
            "column index does not fit in usize",
        )
    })?;
    Ok(TableCoordinate { row, column })
}

fn parse_table_size(value: &JsonValue, path: &JsonPath<'_>) -> Result<TableSize, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["rows", "columns"], path)?;
    let rows = usize::try_from(require_u64(object, "rows", path)?)
        .map_err(|_| validation(child_path(path, "rows"), "row count does not fit in usize"))?;
    let columns = usize::try_from(require_u64(object, "columns", path)?).map_err(|_| {
        validation(
            child_path(path, "columns"),
            "column count does not fit in usize",
        )
    })?;
    Ok(TableSize { rows, columns })
}

fn parse_result_format_override(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<ResultFormatOverride, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "number_style",
            "precision",
            "show_trailing_zeros",
            "use_e_notation",
            "use_mixed_numbers",
            "radix",
            "complex_display",
            "exponential_threshold",
            "zero_threshold",
            "complex_threshold",
            "matrix",
            "unit",
        ],
        path,
    )?;
    let matrix = match object.get("matrix") {
        Some(value) => Some(parse_matrix_format_override(
            value,
            &child_path(path, "matrix"),
        )?),
        None => None,
    };
    let unit = match object.get("unit") {
        Some(value) => Some(parse_unit_format_override(
            value,
            &child_path(path, "unit"),
        )?),
        None => None,
    };
    let result = ResultFormatOverride {
        number_style: optional_token::<NumberStyle>(object, "number_style", path)?,
        precision: optional_u8(object, "precision", path)?,
        show_trailing_zeros: optional_bool(object, "show_trailing_zeros", path)?,
        use_e_notation: optional_bool(object, "use_e_notation", path)?,
        use_mixed_numbers: optional_bool(object, "use_mixed_numbers", path)?,
        radix: optional_token::<Radix>(object, "radix", path)?,
        complex_display: optional_token::<ComplexDisplay>(object, "complex_display", path)?,
        exponential_threshold: optional_u8(object, "exponential_threshold", path)?,
        zero_threshold: optional_u16(object, "zero_threshold", path)?,
        complex_threshold: optional_u16(object, "complex_threshold", path)?,
        matrix,
        unit,
    };
    validate_parsed_settings(&result, path, ResultFormatOverride::validate)?;
    Ok(result)
}

fn parse_matrix_format_override(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<MatrixFormatOverride, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &["expand_nested_arrays", "show_indices", "offset", "size"],
        path,
    )?;
    let offset = match object.get("offset") {
        Some(value) => Some(parse_table_coordinate(value, &child_path(path, "offset"))?),
        None => None,
    };
    let size = match object.get("size") {
        Some(value) => Some(parse_table_size(value, &child_path(path, "size"))?),
        None => None,
    };
    let result = MatrixFormatOverride {
        expand_nested_arrays: optional_bool(object, "expand_nested_arrays", path)?,
        show_indices: optional_bool(object, "show_indices", path)?,
        offset,
        size,
    };
    validate_parsed_settings(&result, path, MatrixFormatOverride::validate)?;
    Ok(result)
}

fn parse_unit_format_override(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<UnitFormatOverride, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &["format_units", "simplify_units", "fractional_unit_exponent"],
        path,
    )?;
    Ok(UnitFormatOverride {
        format_units: optional_bool(object, "format_units", path)?,
        simplify_units: optional_bool(object, "simplify_units", path)?,
        fractional_unit_exponent: optional_bool(object, "fractional_unit_exponent", path)?,
    })
}

fn parse_optional_display_unit(
    object: &JsonObject,
    path: &JsonPath<'_>,
) -> Result<Option<String>, McrabError> {
    match object.get("display_unit") {
        None => Ok(None),
        Some(JsonValue::String(unit)) => {
            if unit.trim().is_empty() {
                return Err(validation(
                    child_path(path, "display_unit"),
                    "expected a non-empty unit symbol",
                ));
            }
            Ok(Some(unit.to_string()))
        }
        Some(_) => Err(validation(
            child_path(path, "display_unit"),
            "expected a string",
        )),
    }
}

fn parse_metadata(value: &JsonValue) -> Result<Metadata, McrabError> {
    let object = expect_object(value, &JsonPath::Root("metadata"))?;
    let metadata = object.to_serde();
    let len = serde_json::to_vec(&metadata)
        .map_err(|error| validation("metadata", format!("cannot encode metadata: {error}")))?
        .len();
    if len > MAX_METADATA_BYTES {
        return Err(validation(
            "metadata",
            format!("metadata is {len} bytes, exceeding maximum {MAX_METADATA_BYTES} bytes"),
        ));
    }
    Ok(metadata)
}

fn check_region_fields(
    object: &JsonObject,
    nested: bool,
    extra: &[&str],
    path: &JsonPath<'_>,
) -> Result<(), McrabError> {
    const COMMON_TOP: &[&str] = &[
        "id",
        "page",
        "position",
        "size",
        "kind",
        "disable_calc",
        "show_border",
        "optimize",
        "display_unit",
        "result_format",
        "math_format",
        "tag",
    ];
    const COMMON_NESTED: &[&str] = &[
        "id",
        "position",
        "size",
        "kind",
        "disable_calc",
        "show_border",
        "optimize",
        "display_unit",
        "result_format",
        "math_format",
        "tag",
    ];
    let common = if nested { COMMON_NESTED } else { COMMON_TOP };
    let unknown = object
        .keys()
        .filter(|key| !common.contains(key) && !extra.contains(key))
        .min();
    match unknown {
        Some(key) => Err(validation(
            child_path(path, key),
            format!("unknown field {key:?}"),
        )),
        None => Ok(()),
    }
}

/// Regions of the file, and explicit sizes by region id.
type ParsedRegions = (Vec<ParsedRegion>, BTreeMap<u64, Size>);

fn parse_regions(value: &JsonValue, page_count: usize) -> Result<ParsedRegions, McrabError> {
    let array = value
        .as_array()
        .ok_or_else(|| validation("regions", "expected an array of regions"))?;
    if array.len() > MAX_REGIONS {
        return Err(validation(
            "regions",
            format!("region count {} exceeds maximum {MAX_REGIONS}", array.len()),
        ));
    }
    let mut seen = SeenRegions::default();
    let mut total = 0usize;
    let mut regions = Vec::with_capacity(array.len());
    for (index, value) in array.iter().enumerate() {
        if is_page_break(value) {
            continue;
        }
        let path = index_path(&JsonPath::Root("regions"), index);
        let (region, page) =
            parse_region_object(value, &path, Some(page_count), &mut seen, &mut total, 1)?;
        regions.push(ParsedRegion {
            id: region.id,
            page: page.unwrap_or(0),
            region,
        });
    }
    Ok((regions, seen.sizes))
}

/// Page break markers were removed: a new page takes their place. Files that
/// still have them open without them.
fn is_page_break(region: &JsonValue) -> bool {
    matches!(region, JsonValue::Object(object)
        if matches!(object.get("kind"), Some(JsonValue::String("page_break"))))
}

fn parse_region_object(
    value: &JsonValue,
    path: &JsonPath<'_>,
    page_count: Option<usize>,
    seen: &mut SeenRegions,
    total: &mut usize,
    depth: usize,
) -> Result<(Region, Option<usize>), McrabError> {
    if depth > MAX_CONTAINER_DEPTH {
        return Err(validation(
            path,
            format!("container nesting exceeds maximum depth {MAX_CONTAINER_DEPTH}"),
        ));
    }
    let nested = page_count.is_none();
    let object = expect_object(value, path)?;
    let id_path = child_path(path, "id");
    let id = require_u64(object, "id", path)?;
    if id == u64::MAX {
        return Err(validation(
            id_path,
            "region id u64::MAX leaves no representable next id",
        ));
    }
    if !seen.ids.insert(id) {
        return Err(validation(id_path, format!("duplicate region id {id}")));
    }
    *total = total
        .checked_add(1)
        .ok_or_else(|| validation("regions", "region count overflow"))?;
    if *total > MAX_REGIONS {
        return Err(validation(
            "regions",
            format!("region count exceeds maximum {MAX_REGIONS}"),
        ));
    }
    let mut page_out = None;
    if let Some(page_count) = page_count {
        let page_path = child_path(path, "page");
        let page_u64 = require_u64(object, "page", path)?;
        let page = usize::try_from(page_u64).map_err(|_| {
            validation(
                page_path,
                format!("page index {page_u64} does not fit in usize"),
            )
        })?;
        if page >= page_count {
            return Err(validation(
                page_path,
                format!("page index {page} out of range for {page_count} page(s)"),
            ));
        }
        page_out = Some(page);
    }
    if let Some(value) = object.get("size") {
        let size = parse_size(value, &child_path(path, "size"))?;
        seen.sizes.insert(id, size);
    }
    let region = parse_region_body(object, path, id, nested, seen, total, depth)?;
    Ok((region, page_out))
}

fn parse_region_body(
    object: &JsonObject,
    path: &JsonPath<'_>,
    id: u64,
    nested: bool,
    seen: &mut SeenRegions,
    total: &mut usize,
    depth: usize,
) -> Result<Region, McrabError> {
    let position = parse_position(
        require_field(object, "position", path)?,
        &child_path(path, "position"),
    )?;
    let disable_calc = optional_bool(object, "disable_calc", path)?.unwrap_or(false);
    let show_border = optional_bool(object, "show_border", path)?.unwrap_or(false);
    let optimize = optional_bool(object, "optimize", path)?.unwrap_or(false);
    let display_unit = parse_optional_display_unit(object, path)?;
    let result_format = match object.get("result_format") {
        Some(value) => Some(parse_result_format_override(
            value,
            &child_path(path, "result_format"),
        )?),
        None => None,
    };
    let math_format = optional_math_format(object, path)?;
    let tag = match object.get("tag") {
        Some(_) => {
            let tag = require_string(object, "tag", path)?;
            validate_tag(tag, &child_path(path, "tag"))?;
            Some(tag.to_string())
        }
        None => None,
    };
    let kind_path = child_path(path, "kind");
    let kind = require_field(object, "kind", path)?
        .as_str()
        .ok_or_else(|| validation(kind_path, "expected a string"))?;
    let (extra, region_kind) = match kind {
        "math" => {
            let statement = parse_statement(
                require_field(object, "statement", path)?,
                &child_path(path, "statement"),
            )?;
            (&["statement"][..], RegionKind::Math(statement))
        }
        "text" => {
            let text = require_string(object, "text", path)?.to_string();
            (&["text"][..], RegionKind::Text(text))
        }
        "rich_text" => {
            let rich_text_path = child_path(path, "rich_text");
            let document = parse_rich_text_document(
                require_field(object, "rich_text", path)?,
                &rich_text_path,
            )?;
            validate_rich_text_document(&document, &rich_text_path)?;
            // Embedded math ids share the worksheet id space with region ids so
            // reading/evaluation order items have unique stable identifiers.
            for embedded in document.embedded_math() {
                if !seen.ids.insert(embedded.id) {
                    let paragraphs_path = child_path(&rich_text_path, "paragraphs");
                    let paragraph_path = index_path(&paragraphs_path, embedded.paragraph);
                    let inlines_path = child_path(&paragraph_path, "inlines");
                    let inline_path = index_path(&inlines_path, embedded.inline);
                    return Err(validation(
                        child_path(&inline_path, "id"),
                        format!("duplicate embedded math id {}", embedded.id),
                    ));
                }
            }
            (&["rich_text"][..], RegionKind::RichText(document))
        }
        "area" => {
            let collapsed = optional_bool(object, "collapsed", path)?.unwrap_or(false);
            let locked = optional_bool(object, "locked", path)?.unwrap_or(false);
            let protection_hash = match object.get("protection_hash") {
                None => None,
                Some(JsonValue::String(value)) => Some(value.to_string()),
                Some(_) => {
                    return Err(validation(
                        child_path(path, "protection_hash"),
                        "expected a string",
                    ));
                }
            };
            let height_path = child_path(path, "height");
            let height_f64 = require_f64(object, "height", path)?;
            if height_f64 < 0.0 || height_f64 > f64::from(MAX_PAGE_DIMENSION_PT) {
                return Err(validation(
                    height_path,
                    "expected a finite non-negative height within page limits",
                ));
            }
            let height = number_to_f32(height_f64, &height_path)?;
            let children_path = child_path(path, "children");
            let children_value = require_field(object, "children", path)?;
            let children_array = children_value
                .as_array()
                .ok_or_else(|| validation(children_path, "expected an array of regions"))?;
            if children_array.len() > MAX_CONTAINER_CHILDREN {
                return Err(validation(
                    children_path,
                    format!(
                        "area child count {} exceeds maximum {MAX_CONTAINER_CHILDREN}",
                        children_array.len()
                    ),
                ));
            }
            let mut children = Vec::with_capacity(children_array.len());
            for (index, child_value) in children_array.iter().enumerate() {
                if is_page_break(child_value) {
                    continue;
                }
                let child_path_value = index_path(&children_path, index);
                let (child, _) = parse_region_object(
                    child_value,
                    &child_path_value,
                    None,
                    seen,
                    total,
                    depth + 1,
                )?;
                children.push(child);
            }
            let area = Area {
                collapsed,
                show_border,
                height,
                locked,
                protection_hash,
                children,
            };
            validate_area_data(&area, path)?;
            (
                &[
                    "collapsed",
                    "height",
                    "locked",
                    "protection_hash",
                    "children",
                ][..],
                RegionKind::Area(area),
            )
        }
        "image" => {
            let image = parse_image_content_fields(object, path)?;
            validate_image_content(&image, path)?;
            (
                &[
                    "source",
                    "display_width",
                    "display_height",
                    "preserve_aspect_ratio",
                ][..],
                RegionKind::Image(image),
            )
        }
        "table" => {
            let columns_path = child_path(path, "columns");
            let columns_value = require_field(object, "columns", path)?;
            let columns_array = columns_value
                .as_array()
                .ok_or_else(|| validation(columns_path, "expected an array of table columns"))?;
            if columns_array.len() > MAX_TABLE_COLUMNS {
                return Err(validation(
                    columns_path,
                    format!(
                        "column count {} exceeds maximum {MAX_TABLE_COLUMNS}",
                        columns_array.len()
                    ),
                ));
            }
            let mut columns = Vec::with_capacity(columns_array.len());
            for (index, column_value) in columns_array.iter().enumerate() {
                let column_path = index_path(&columns_path, index);
                let column_object = expect_object(column_value, &column_path)?;
                check_unknown_fields(column_object, &["name", "unit"], &column_path)?;
                let name = require_string(column_object, "name", &column_path)?;
                validate_identifier(name, &child_path(&column_path, "name"))?;
                let unit = match column_object.get("unit") {
                    None => None,
                    Some(JsonValue::String(unit)) => Some(unit.to_string()),
                    Some(_) => {
                        return Err(validation(
                            child_path(&column_path, "unit"),
                            "expected a string",
                        ));
                    }
                };
                columns.push(TableColumn {
                    name: name.to_string(),
                    unit,
                });
            }
            let rows_path = child_path(path, "rows");
            let rows_value = require_field(object, "rows", path)?;
            let rows_array = rows_value
                .as_array()
                .ok_or_else(|| validation(rows_path, "expected an array of table rows"))?;
            if rows_array.len() > MAX_TABLE_ROWS {
                return Err(validation(
                    rows_path,
                    format!(
                        "row count {} exceeds maximum {MAX_TABLE_ROWS}",
                        rows_array.len()
                    ),
                ));
            }
            let mut rows = Vec::with_capacity(rows_array.len());
            for (row_index, row_value) in rows_array.iter().enumerate() {
                let row_path = index_path(&rows_path, row_index);
                let row_array = row_value
                    .as_array()
                    .ok_or_else(|| validation(row_path, "expected an array of numbers"))?;
                if row_array.len() != columns.len() {
                    return Err(validation(
                        row_path,
                        format!(
                            "table row has {} value(s), expected {}",
                            row_array.len(),
                            columns.len()
                        ),
                    ));
                }
                let mut row = Vec::with_capacity(row_array.len());
                for (column_index, value) in row_array.iter().enumerate() {
                    let number = value.as_f64().ok_or_else(|| {
                        validation(
                            index_path(&row_path, column_index),
                            "expected a JSON number",
                        )
                    })?;
                    if !number.is_finite() {
                        return Err(validation(
                            index_path(&row_path, column_index),
                            "expected a finite number",
                        ));
                    }
                    row.push(number);
                }
                rows.push(row);
            }
            let table = TableData { columns, rows };
            validate_table_data(&table, path)?;
            (&["columns", "rows"][..], RegionKind::Table(table))
        }
        "solve_block" => {
            let children_path = child_path(path, "children");
            let children_value = require_field(object, "children", path)?;
            let children_array = children_value.as_array().ok_or_else(|| {
                validation(children_path, "expected an array of solve block children")
            })?;
            if children_array.len() > MAX_CONTAINER_CHILDREN {
                return Err(validation(
                    children_path,
                    format!(
                        "solve block child count {} exceeds maximum {MAX_CONTAINER_CHILDREN}",
                        children_array.len()
                    ),
                ));
            }
            let mut children = Vec::with_capacity(children_array.len());
            for (index, child_value) in children_array.iter().enumerate() {
                let child_path_value = index_path(&children_path, index);
                let child_object = expect_object(child_value, &child_path_value)?;
                check_unknown_fields(child_object, &["role", "region"], &child_path_value)?;
                let role_path = child_path(&child_path_value, "role");
                let role_token = require_string(child_object, "role", &child_path_value)?;
                let role = SolveBlockRole::parse(role_token).ok_or_else(|| {
                    validation(
                        role_path,
                        format!("unknown solve block role {role_token:?}"),
                    )
                })?;
                let region_path = child_path(&child_path_value, "region");
                let (region, _) = parse_region_object(
                    require_field(child_object, "region", &child_path_value)?,
                    &region_path,
                    None,
                    seen,
                    total,
                    depth + 1,
                )?;
                children.push(SolveBlockChild { role, region });
            }
            let block = SolveBlock { children };
            validate_solve_block_data(&block, path)?;
            (&["children"][..], RegionKind::SolveBlock(block))
        }
        "include" => {
            let include_path = child_path(path, "path");
            let reference = require_string(object, "path", path)?.to_string();
            validate_include_data(&reference, &include_path)?;
            let copy = object
                .get("copy")
                .map(|copy| parse_include_copy(copy, &child_path(path, "copy")))
                .transpose()?;
            (
                &["path", "copy"][..],
                RegionKind::Include(IncludeWorksheet {
                    path: reference,
                    copy,
                }),
            )
        }
        "control" => {
            let control_path = child_path(path, "control");
            let control =
                parse_control_region(require_field(object, "control", path)?, &control_path)?;
            validate_control_region(&control, &control_path)?;
            (&["control"][..], RegionKind::Control(control))
        }
        "plot" => {
            let plot = parse_plot_region(object, path)?;
            validate_plot_region(&plot, path)?;
            (
                &[
                    "plot_kind",
                    "title",
                    "x_expression",
                    "show_axis_expressions",
                    "equal_scale",
                    "axis_expressions",
                    "x_axes",
                    "y_axes",
                    "traces",
                    "markers",
                    "gridlines",
                    "background",
                    "legend",
                    "contour",
                    "plot3d",
                ][..],
                RegionKind::Plot(plot),
            )
        }
        other => {
            return Err(unsupported_feature(
                kind_path,
                format!("unknown or reserved region kind {other:?}"),
            ));
        }
    };
    check_region_fields(object, nested, extra, path)?;
    Ok(Region {
        id,
        pos: position,
        kind: region_kind,
        disable_calc,
        show_border,
        optimize,
        display_unit,
        result_format,
        math_format,
        tag,
    })
}

fn validate_tag(tag: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if tag.trim().is_empty() {
        return Err(validation(path, "expected a tag"));
    }
    crate::links::check_tag(tag).map_err(|error| validation(path, error.to_string()))
}

fn parse_plot_region(object: &JsonObject, path: &JsonPath<'_>) -> Result<PlotRegion, McrabError> {
    let plot_kind = match require_string(object, "plot_kind", path)? {
        "xy" => PlotKind::Xy,
        "polar" => PlotKind::Polar,
        "contour" => PlotKind::Contour,
        "plot3d" => PlotKind::Plot3D,
        other => {
            return Err(validation(
                child_path(path, "plot_kind"),
                format!("unknown plot kind {other:?}"),
            ));
        }
    };
    let title = parse_plot_optional_string(object, "title", path)?.unwrap_or_default();
    let x_expression = parse_plot_optional_string(object, "x_expression", path)?;
    let show_axis_expressions =
        optional_bool(object, "show_axis_expressions", path)?.unwrap_or(true);
    let equal_scale = optional_bool(object, "equal_scale", path)?.unwrap_or(false);
    let axis_expressions = match object.get("axis_expressions") {
        Some(value) => parse_plot_axis_expressions(value, &child_path(path, "axis_expressions"))?,
        None => PlotAxisExpressions::default(),
    };
    let x_axes = parse_plot_axes(
        require_field(object, "x_axes", path)?,
        &child_path(path, "x_axes"),
    )?;
    let y_axes = parse_plot_axes(
        require_field(object, "y_axes", path)?,
        &child_path(path, "y_axes"),
    )?;
    let traces = parse_plot_traces(
        require_field(object, "traces", path)?,
        &child_path(path, "traces"),
    )?;
    let markers = match object.get("markers") {
        Some(value) => parse_plot_markers(value, &child_path(path, "markers"))?,
        None => Vec::new(),
    };
    let gridlines = match object.get("gridlines") {
        Some(value) => parse_plot_gridlines(value, &child_path(path, "gridlines"))?,
        None => GridSpec::default(),
    };
    let background = match object.get("background") {
        Some(value) => parse_plot_background(value, &child_path(path, "background"))?,
        None => BackgroundSpec::default(),
    };
    let legend = match object.get("legend") {
        Some(value) => parse_plot_legend(value, &child_path(path, "legend"))?,
        None => LegendSpec::default(),
    };
    let contour = match object.get("contour") {
        Some(value) => Some(parse_contour_spec(value, &child_path(path, "contour"))?),
        None if plot_kind == PlotKind::Contour => Some(ContourSpec::default()),
        None => None,
    };
    let plot3d = match object.get("plot3d") {
        Some(value) => Some(parse_plot3d_spec(value, &child_path(path, "plot3d"))?),
        None if plot_kind == PlotKind::Plot3D => Some(Plot3DSpec::default()),
        None => None,
    };
    Ok(PlotRegion {
        plot: Plot {
            kind: plot_kind,
            title,
            x_axes,
            y_axes,
            traces,
            markers,
            gridlines,
            background,
            legend,
            contour,
            plot3d,
        },
        x_expression,
        show_axis_expressions,
        equal_scale,
        axis_expressions,
    })
}

fn parse_plot_bool_field(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
    default: bool,
) -> Result<bool, McrabError> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(default),
        Some(JsonValue::Bool(flag)) => Ok(*flag),
        Some(_) => Err(validation(child_path(path, key), "expected a boolean")),
    }
}

fn parse_colormap_field(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
    default: ColorMap,
) -> Result<ColorMap, McrabError> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(default),
        Some(JsonValue::String(token)) => ColorMap::from_key(token).ok_or_else(|| {
            validation(child_path(path, key), format!("unknown colormap {token:?}"))
        }),
        Some(_) => Err(validation(child_path(path, key), "expected a string")),
    }
}

fn parse_contour_spec(value: &JsonValue, path: &JsonPath<'_>) -> Result<ContourSpec, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "filled",
            "show_labels",
            "show_colorbar",
            "colormap",
            "line_color",
            "line_style",
            "line_thickness",
            "grid_resolution",
            "levels",
        ],
        path,
    )?;
    let default = ContourSpec::default();
    let levels = match object.get("levels") {
        None | Some(JsonValue::Null) => ContourLevels::default(),
        Some(JsonValue::String(token)) if *token == "auto" => ContourLevels::default(),
        Some(JsonValue::Object(levels)) => {
            let levels_path = child_path(path, "levels");
            let mode = require_string(levels, "mode", &levels_path)?;
            match mode {
                "auto" => {
                    check_unknown_fields(levels, &["mode", "count"], &levels_path)?;
                    let count =
                        parse_plot_optional_usize(levels, "count", &levels_path)?.unwrap_or(10);
                    ContourLevels::Auto { count }
                }
                "explicit" => {
                    check_unknown_fields(levels, &["mode", "values"], &levels_path)?;
                    let values = require_field(levels, "values", &levels_path)?
                        .as_array()
                        .ok_or_else(|| {
                            validation(child_path(&levels_path, "values"), "expected an array")
                        })?;
                    if values.len() > MAX_CONTOUR_LEVELS {
                        return Err(validation(
                            child_path(&levels_path, "values"),
                            format!("level count exceeds maximum {MAX_CONTOUR_LEVELS}"),
                        ));
                    }
                    let mut parsed = Vec::with_capacity(values.len());
                    for (index, item) in values.iter().enumerate() {
                        let number = item.as_f64().ok_or_else(|| {
                            validation(
                                index_path(&child_path(&levels_path, "values"), index),
                                "expected a number",
                            )
                        })?;
                        parsed.push(number);
                    }
                    ContourLevels::Explicit(parsed)
                }
                other => {
                    return Err(validation(
                        child_path(&levels_path, "mode"),
                        format!("unknown contour level mode {other:?}"),
                    ));
                }
            }
        }
        Some(_) => {
            return Err(validation(
                child_path(path, "levels"),
                "expected \"auto\" or a contour levels object",
            ));
        }
    };
    let line_color = match object.get("line_color") {
        None | Some(JsonValue::Null) => default.line_color,
        Some(value) => parse_plot_color(value, &child_path(path, "line_color"))?,
    };
    Ok(ContourSpec {
        filled: parse_plot_bool_field(object, "filled", path, default.filled)?,
        show_labels: parse_plot_bool_field(object, "show_labels", path, default.show_labels)?,
        show_colorbar: parse_plot_bool_field(object, "show_colorbar", path, default.show_colorbar)?,
        colormap: parse_colormap_field(object, "colormap", path, default.colormap)?,
        line_color,
        line_style: parse_plot_line_style(object, "line_style", path, default.line_style)?,
        line_thickness: parse_plot_optional_f64(object, "line_thickness", path)?
            .unwrap_or(default.line_thickness),
        grid_resolution: parse_plot_optional_usize(object, "grid_resolution", path)?
            .unwrap_or(default.grid_resolution),
        levels,
    })
}

fn parse_plot3d_spec(value: &JsonValue, path: &JsonPath<'_>) -> Result<Plot3DSpec, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "wireframe",
            "surface_fill",
            "use_colormap",
            "colormap",
            "projection",
            "yaw_deg",
            "pitch_deg",
            "zoom",
            "show_axes",
            "show_colorbar",
            "grid_resolution",
            "z_axis",
        ],
        path,
    )?;
    let default = Plot3DSpec::default();
    let projection = match object.get("projection") {
        None | Some(JsonValue::Null) => default.projection,
        Some(JsonValue::String(token)) => Projection::from_key(token).ok_or_else(|| {
            validation(
                child_path(path, "projection"),
                format!("unknown 3D projection {token:?}"),
            )
        })?,
        Some(_) => {
            return Err(validation(
                child_path(path, "projection"),
                "expected a string",
            ));
        }
    };
    let z_axis = match object.get("z_axis") {
        Some(value) => parse_plot_axis(value, &child_path(path, "z_axis"))?,
        None => default.z_axis,
    };
    Ok(Plot3DSpec {
        wireframe: parse_plot_bool_field(object, "wireframe", path, default.wireframe)?,
        surface_fill: parse_plot_bool_field(object, "surface_fill", path, default.surface_fill)?,
        use_colormap: parse_plot_bool_field(object, "use_colormap", path, default.use_colormap)?,
        colormap: parse_colormap_field(object, "colormap", path, default.colormap)?,
        projection,
        yaw_deg: parse_plot_optional_f64(object, "yaw_deg", path)?.unwrap_or(default.yaw_deg),
        pitch_deg: parse_plot_optional_f64(object, "pitch_deg", path)?.unwrap_or(default.pitch_deg),
        zoom: parse_plot_optional_f64(object, "zoom", path)?.unwrap_or(default.zoom),
        show_axes: parse_plot_bool_field(object, "show_axes", path, default.show_axes)?,
        show_colorbar: parse_plot_bool_field(object, "show_colorbar", path, default.show_colorbar)?,
        grid_resolution: parse_plot_optional_usize(object, "grid_resolution", path)?
            .unwrap_or(default.grid_resolution),
        z_axis,
    })
}

fn parse_plot_optional_string(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<String>, McrabError> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(value)) => Ok(Some(value.to_string())),
        Some(_) => Err(validation(
            child_path(path, key),
            "expected a string or null",
        )),
    }
}

fn parse_plot_optional_f64(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<f64>, McrabError> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(value) => {
            let field_path = child_path(path, key);
            let number = value
                .as_f64()
                .ok_or_else(|| validation(field_path, "expected a JSON number or null"))?;
            if !number.is_finite() {
                return Err(validation(field_path, "expected a finite number"));
            }
            Ok(Some(number))
        }
    }
}

fn parse_plot_axis_expressions(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<PlotAxisExpressions, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "x_min",
            "x_max",
            "x_tick_step",
            "y_min",
            "y_max",
            "y_tick_step",
        ],
        path,
    )?;
    Ok(PlotAxisExpressions {
        x_min: parse_plot_optional_string(object, "x_min", path)?,
        x_max: parse_plot_optional_string(object, "x_max", path)?,
        x_tick_step: parse_plot_optional_string(object, "x_tick_step", path)?,
        y_min: parse_plot_optional_string(object, "y_min", path)?,
        y_max: parse_plot_optional_string(object, "y_max", path)?,
        y_tick_step: parse_plot_optional_string(object, "y_tick_step", path)?,
    })
}

fn parse_plot_axes(value: &JsonValue, path: &JsonPath<'_>) -> Result<Vec<AxisSpec>, McrabError> {
    let array = value
        .as_array()
        .ok_or_else(|| validation(path, "expected an array of axes"))?;
    if array.len() > MAX_PLOT_AXES {
        return Err(validation(
            path,
            format!("axis count {} exceeds maximum {MAX_PLOT_AXES}", array.len()),
        ));
    }
    let mut axes = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        axes.push(parse_plot_axis(item, &index_path(path, index))?);
    }
    Ok(axes)
}

fn parse_plot_axis(value: &JsonValue, path: &JsonPath<'_>) -> Result<AxisSpec, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "min",
            "max",
            "tick_step",
            "scale",
            "unit",
            "label",
            "axis_style",
            "show_ticks",
            "show_tick_values",
            "tick_format",
            "tick_decimals",
        ],
        path,
    )?;
    let scale = match object.get("scale") {
        None | Some(JsonValue::Null) => AxisScale::Linear,
        Some(JsonValue::String(token)) => match *token {
            "linear" => AxisScale::Linear,
            "log10" => AxisScale::Log10,
            other => {
                return Err(validation(
                    child_path(path, "scale"),
                    format!("unknown axis scale {other:?}"),
                ));
            }
        },
        Some(_) => {
            return Err(validation(child_path(path, "scale"), "expected a string"));
        }
    };
    let axis_style = match object.get("axis_style") {
        None | Some(JsonValue::Null) => AxisStyle::Boxed,
        Some(JsonValue::String(token)) => match *token {
            "boxed" => AxisStyle::Boxed,
            "crossed" => AxisStyle::Crossed,
            "zero_axes" => AxisStyle::ZeroAxes,
            other => {
                return Err(validation(
                    child_path(path, "axis_style"),
                    format!("unknown axis style {other:?}"),
                ));
            }
        },
        Some(_) => {
            return Err(validation(
                child_path(path, "axis_style"),
                "expected a string",
            ));
        }
    };
    let tick_format = match object.get("tick_format") {
        None | Some(JsonValue::Null) => TickFormat::Automatic,
        Some(JsonValue::String(token)) => TickFormat::from_key(token).ok_or_else(|| {
            validation(
                child_path(path, "tick_format"),
                format!("unknown tick format {token:?}"),
            )
        })?,
        Some(_) => {
            return Err(validation(
                child_path(path, "tick_format"),
                "expected a string",
            ));
        }
    };
    let tick_decimals = parse_plot_optional_usize(object, "tick_decimals", path)?
        .map(|decimals| decimals.min(usize::from(MAX_TICK_DECIMALS)) as u8);
    Ok(AxisSpec {
        show_ticks: parse_plot_bool_field(object, "show_ticks", path, true)?,
        show_tick_values: parse_plot_bool_field(object, "show_tick_values", path, true)?,
        tick_format,
        tick_decimals,
        min: parse_plot_optional_f64(object, "min", path)?,
        max: parse_plot_optional_f64(object, "max", path)?,
        tick_step: parse_plot_optional_f64(object, "tick_step", path)?,
        scale,
        unit: parse_plot_optional_string(object, "unit", path)?,
        label: parse_plot_optional_string(object, "label", path)?,
        axis_style,
    })
}

fn parse_plot_color(value: &JsonValue, path: &JsonPath<'_>) -> Result<Color, McrabError> {
    let array = value
        .as_array()
        .ok_or_else(|| validation(path, "expected an RGBA array of four integers"))?;
    if array.len() != 4 {
        return Err(validation(path, "expected an RGBA array of four integers"));
    }
    let mut channels = [0u8; 4];
    for (index, item) in array.iter().enumerate() {
        let channel = item.as_u64().ok_or_else(|| {
            validation(
                index_path(path, index),
                "expected an integer between 0 and 255",
            )
        })?;
        if channel > 255 {
            return Err(validation(
                index_path(path, index),
                "expected an integer between 0 and 255",
            ));
        }
        channels[index] = channel as u8;
    }
    Ok(Color::rgba(
        channels[0],
        channels[1],
        channels[2],
        channels[3],
    ))
}

fn parse_plot_line_style(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
    default: LineStyle,
) -> Result<LineStyle, McrabError> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(default),
        Some(JsonValue::String(token)) => LineStyle::from_key(token).ok_or_else(|| {
            validation(
                child_path(path, key),
                format!("unknown line style {token:?}"),
            )
        }),
        Some(_) => Err(validation(child_path(path, key), "expected a string")),
    }
}

fn parse_plot_traces(value: &JsonValue, path: &JsonPath<'_>) -> Result<Vec<TraceSpec>, McrabError> {
    let array = value
        .as_array()
        .ok_or_else(|| validation(path, "expected an array of traces"))?;
    if array.len() > MAX_PLOT_TRACES {
        return Err(validation(
            path,
            format!(
                "trace count {} exceeds maximum {MAX_PLOT_TRACES}",
                array.len()
            ),
        ));
    }
    let mut traces = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        traces.push(parse_plot_trace(item, &index_path(path, index))?);
    }
    Ok(traces)
}

/// Trace style with this name in a file, and whether its symbol is shown.
///
/// The names say if there are symbols, because older files name a symbol for
/// every trace, also when none is drawn.
fn trace_style_from_key(key: &str) -> Option<(TraceStyle, bool)> {
    Some(match key {
        "lines" => (TraceStyle::Lines, false),
        "points" | "lines_and_points" => (TraceStyle::Lines, true),
        "step" => (TraceStyle::Step, false),
        "step_and_points" => (TraceStyle::Step, true),
        "stem" => (TraceStyle::Stem, true),
        // Called "bar" before there were horizontal bars.
        "bar" => (TraceStyle::Column, false),
        "column" => (TraceStyle::Column, true),
        "horizontal_bar" => (TraceStyle::Bar, true),
        "waterfall" => (TraceStyle::Waterfall, true),
        "error" => (TraceStyle::Error, true),
        "box" => (TraceStyle::Box, true),
        "effects" => (TraceStyle::Effects, true),
        _ => return None,
    })
}

/// Name of the style of a trace in a file.
fn trace_style_key(trace: &TraceSpec) -> &'static str {
    let plain = trace.symbol == SymbolKind::None;
    match trace.style {
        TraceStyle::Lines if plain => "lines",
        TraceStyle::Lines if trace.line_style == LineStyle::None => "points",
        TraceStyle::Lines => "lines_and_points",
        TraceStyle::Step if plain => "step",
        TraceStyle::Step => "step_and_points",
        TraceStyle::Stem => "stem",
        TraceStyle::Column => "column",
        TraceStyle::Bar => "horizontal_bar",
        TraceStyle::Waterfall => "waterfall",
        TraceStyle::Error => "error",
        TraceStyle::Box => "box",
        TraceStyle::Effects => "effects",
    }
}

fn parse_plot_trace(value: &JsonValue, path: &JsonPath<'_>) -> Result<TraceSpec, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "name",
            "x_expr",
            "y_expr",
            "r_expr",
            "theta_expr",
            "data_expr",
            "style",
            "line_style",
            "thickness",
            "symbol",
            "symbol_size",
            "color",
            "x_axis",
            "y_axis",
            "parameter",
            "domain",
            "points",
        ],
        path,
    )?;
    let style_token = match object.get("style") {
        None | Some(JsonValue::Null) => "lines",
        Some(JsonValue::String(token)) => token,
        Some(_) => {
            return Err(validation(child_path(path, "style"), "expected a string"));
        }
    };
    let Some((style, shows_symbol)) = trace_style_from_key(style_token) else {
        return Err(validation(
            child_path(path, "style"),
            format!("unknown trace style {style_token:?}"),
        ));
    };
    let symbol = match object.get("symbol") {
        None | Some(JsonValue::Null) => SymbolKind::Circle,
        Some(JsonValue::String(token)) => SymbolKind::from_key(token).ok_or_else(|| {
            validation(
                child_path(path, "symbol"),
                format!("unknown trace symbol {token:?}"),
            )
        })?,
        Some(_) => {
            return Err(validation(child_path(path, "symbol"), "expected a string"));
        }
    };
    let symbol = if shows_symbol {
        symbol
    } else {
        SymbolKind::None
    };
    let line_style = if style_token == "points" {
        LineStyle::None
    } else {
        parse_plot_line_style(object, "line_style", path, LineStyle::Solid)?
    };
    let color = match object.get("color") {
        None | Some(JsonValue::Null) => Color::BLUE,
        Some(value) => parse_plot_color(value, &child_path(path, "color"))?,
    };
    let x_axis = parse_plot_optional_usize(object, "x_axis", path)?.unwrap_or(0);
    let y_axis = parse_plot_optional_usize(object, "y_axis", path)?.unwrap_or(0);
    let domain = match object.get("domain") {
        None | Some(JsonValue::Null) => TraceDomain::Auto,
        Some(value) => parse_plot_domain(value, &child_path(path, "domain"))?,
    };
    Ok(TraceSpec {
        name: parse_plot_optional_string(object, "name", path)?,
        x_expr: parse_plot_optional_string(object, "x_expr", path)?,
        y_expr: parse_plot_optional_string(object, "y_expr", path)?,
        r_expr: parse_plot_optional_string(object, "r_expr", path)?,
        theta_expr: parse_plot_optional_string(object, "theta_expr", path)?,
        style,
        line_style,
        thickness: parse_plot_optional_f64(object, "thickness", path)?.unwrap_or(1.0),
        symbol,
        symbol_size: parse_plot_optional_f64(object, "symbol_size", path)?.unwrap_or(3.0),
        color,
        x_axis,
        y_axis,
        parameter: parse_plot_optional_string(object, "parameter", path)?,
        domain,
        data_expr: parse_plot_optional_string(object, "data_expr", path)?,
        points: parse_plot_optional_usize(object, "points", path)?,
    })
}

fn parse_plot_optional_usize(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<usize>, McrabError> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(value) => {
            let field_path = child_path(path, key);
            let number = value
                .as_u64()
                .ok_or_else(|| validation(field_path, "expected a non-negative integer"))?;
            let value = usize::try_from(number)
                .map_err(|_| validation(field_path, "integer does not fit in usize"))?;
            Ok(Some(value))
        }
    }
}

fn parse_plot_domain(value: &JsonValue, path: &JsonPath<'_>) -> Result<TraceDomain, McrabError> {
    match value {
        JsonValue::Null => Ok(TraceDomain::Auto),
        JsonValue::String(token) if *token == "auto" => Ok(TraceDomain::Auto),
        JsonValue::Object(object) => {
            let kind = require_string(object, "kind", path)?;
            match kind {
                "range" => {
                    check_unknown_fields(object, &["kind", "min", "max"], path)?;
                    Ok(TraceDomain::Range {
                        min: require_f64(object, "min", path)?,
                        max: require_f64(object, "max", path)?,
                    })
                }
                "parameter" => {
                    check_unknown_fields(object, &["kind", "name", "min", "max"], path)?;
                    Ok(TraceDomain::Parameter {
                        name: require_string(object, "name", path)?.to_string(),
                        min: require_f64(object, "min", path)?,
                        max: require_f64(object, "max", path)?,
                    })
                }
                other => Err(validation(
                    child_path(path, "kind"),
                    format!("unknown trace domain kind {other:?}"),
                )),
            }
        }
        _ => Err(validation(
            path,
            "expected \"auto\" or a trace domain object",
        )),
    }
}

fn parse_plot_markers(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<Vec<MarkerSpec>, McrabError> {
    let array = value
        .as_array()
        .ok_or_else(|| validation(path, "expected an array of markers"))?;
    if array.len() > MAX_PLOT_MARKERS {
        return Err(validation(
            path,
            format!(
                "marker count {} exceeds maximum {MAX_PLOT_MARKERS}",
                array.len()
            ),
        ));
    }
    let mut markers = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        markers.push(parse_plot_marker(item, &index_path(path, index))?);
    }
    Ok(markers)
}

fn parse_plot_marker(value: &JsonValue, path: &JsonPath<'_>) -> Result<MarkerSpec, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "orientation",
            "value",
            "axis",
            "unit",
            "label",
            "color",
            "line_style",
            "thickness",
        ],
        path,
    )?;
    let orientation = match require_string(object, "orientation", path)? {
        "horizontal" => MarkerOrientation::Horizontal,
        "vertical" => MarkerOrientation::Vertical,
        other => {
            return Err(validation(
                child_path(path, "orientation"),
                format!("unknown marker orientation {other:?}"),
            ));
        }
    };
    let color = match object.get("color") {
        None | Some(JsonValue::Null) => Color::DARK_GRAY,
        Some(value) => parse_plot_color(value, &child_path(path, "color"))?,
    };
    Ok(MarkerSpec {
        orientation,
        value: require_f64(object, "value", path)?,
        axis: parse_plot_optional_usize(object, "axis", path)?.unwrap_or(0),
        unit: parse_plot_optional_string(object, "unit", path)?,
        label: parse_plot_optional_string(object, "label", path)?,
        color,
        line_style: parse_plot_line_style(object, "line_style", path, LineStyle::Dashed)?,
        thickness: parse_plot_optional_f64(object, "thickness", path)?.unwrap_or(1.0),
    })
}

fn parse_plot_gridlines(value: &JsonValue, path: &JsonPath<'_>) -> Result<GridSpec, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &["x", "y", "color", "thickness", "line_style"],
        path,
    )?;
    let defaults = GridSpec::default();
    Ok(GridSpec {
        x: optional_bool(object, "x", path)?.unwrap_or(defaults.x),
        y: optional_bool(object, "y", path)?.unwrap_or(defaults.y),
        color: match object.get("color") {
            None | Some(JsonValue::Null) => defaults.color,
            Some(value) => parse_plot_color(value, &child_path(path, "color"))?,
        },
        thickness: parse_plot_optional_f64(object, "thickness", path)?
            .unwrap_or(defaults.thickness),
        line_style: parse_plot_line_style(object, "line_style", path, defaults.line_style)?,
    })
}

fn parse_plot_background(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<BackgroundSpec, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["color"], path)?;
    let color = match object.get("color") {
        None | Some(JsonValue::Null) => None,
        // White was the only background before plots took the color of the page.
        Some(value) => Some(parse_plot_color(value, &child_path(path, "color"))?)
            .filter(|color| *color != Color::WHITE),
    };
    Ok(BackgroundSpec { color })
}

fn parse_plot_legend(value: &JsonValue, path: &JsonPath<'_>) -> Result<LegendSpec, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "visible",
            "position",
            "text_color",
            "background",
            "border_color",
            "font_size",
        ],
        path,
    )?;
    let defaults = LegendSpec::default();
    let position = match object.get("position") {
        None | Some(JsonValue::Null) => defaults.position,
        Some(JsonValue::String(token)) => match *token {
            "below" => LegendPosition::Below,
            "top_right" => LegendPosition::TopRight,
            "top_left" => LegendPosition::TopLeft,
            "bottom_right" => LegendPosition::BottomRight,
            "bottom_left" => LegendPosition::BottomLeft,
            other => {
                return Err(validation(
                    child_path(path, "position"),
                    format!("unknown legend position {other:?}"),
                ));
            }
        },
        Some(_) => {
            return Err(validation(
                child_path(path, "position"),
                "expected a string",
            ));
        }
    };
    let text_color = match object.get("text_color") {
        None | Some(JsonValue::Null) => defaults.text_color,
        Some(value) => parse_plot_color(value, &child_path(path, "text_color"))?,
    };
    let background = match object.get("background") {
        None => defaults.background,
        Some(JsonValue::Null) => None,
        Some(value) => Some(parse_plot_color(value, &child_path(path, "background"))?),
    };
    let border_color = match object.get("border_color") {
        None | Some(JsonValue::Null) => defaults.border_color,
        Some(value) => parse_plot_color(value, &child_path(path, "border_color"))?,
    };
    Ok(LegendSpec {
        visible: optional_bool(object, "visible", path)?.unwrap_or(defaults.visible),
        position,
        text_color,
        background,
        border_color,
        font_size: parse_plot_optional_f64(object, "font_size", path)?
            .unwrap_or(defaults.font_size),
    })
}

fn validate_plot_string(value: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if value.len() > MAX_PLOT_STRING_BYTES {
        return Err(validation(
            path,
            format!("plot string length exceeds maximum {MAX_PLOT_STRING_BYTES} bytes"),
        ));
    }
    Ok(())
}

fn validate_plot_region(region: &PlotRegion, path: &JsonPath<'_>) -> Result<(), McrabError> {
    validate_plot_string(&region.plot.title, &child_path(path, "title"))?;
    if let Some(expression) = &region.x_expression {
        validate_plot_string(expression, &child_path(path, "x_expression"))?;
    }
    let axis_expressions_path = child_path(path, "axis_expressions");
    for (key, value) in [
        ("x_min", &region.axis_expressions.x_min),
        ("x_max", &region.axis_expressions.x_max),
        ("x_tick_step", &region.axis_expressions.x_tick_step),
        ("y_min", &region.axis_expressions.y_min),
        ("y_max", &region.axis_expressions.y_max),
        ("y_tick_step", &region.axis_expressions.y_tick_step),
    ] {
        if let Some(value) = value {
            validate_plot_string(value, &child_path(&axis_expressions_path, key))?;
        }
    }

    if !(1..=MAX_PLOT_AXES).contains(&region.plot.x_axes.len()) {
        return Err(validation(
            child_path(path, "x_axes"),
            format!(
                "plot must have between 1 and {MAX_PLOT_AXES} x axes, got {}",
                region.plot.x_axes.len()
            ),
        ));
    }
    if !(1..=MAX_PLOT_AXES).contains(&region.plot.y_axes.len()) {
        return Err(validation(
            child_path(path, "y_axes"),
            format!(
                "plot must have between 1 and {MAX_PLOT_AXES} y axes, got {}",
                region.plot.y_axes.len()
            ),
        ));
    }
    for (family, axes) in [
        ("x_axes", &region.plot.x_axes),
        ("y_axes", &region.plot.y_axes),
    ] {
        let family_path = child_path(path, family);
        for (index, axis) in axes.iter().enumerate() {
            validate_plot_axis(axis, &index_path(&family_path, index))?;
        }
    }

    if region.plot.traces.len() > MAX_PLOT_TRACES {
        return Err(validation(
            child_path(path, "traces"),
            format!(
                "trace count {} exceeds maximum {MAX_PLOT_TRACES}",
                region.plot.traces.len()
            ),
        ));
    }
    let traces_path = child_path(path, "traces");
    for (index, trace) in region.plot.traces.iter().enumerate() {
        let trace_path = index_path(&traces_path, index);
        for (key, value) in [
            ("name", &trace.name),
            ("x_expr", &trace.x_expr),
            ("y_expr", &trace.y_expr),
            ("r_expr", &trace.r_expr),
            ("theta_expr", &trace.theta_expr),
            ("data_expr", &trace.data_expr),
            ("parameter", &trace.parameter),
        ] {
            if let Some(value) = value {
                validate_plot_string(value, &child_path(&trace_path, key))?;
            }
        }
        if !trace.thickness.is_finite() || trace.thickness <= 0.0 {
            return Err(validation(
                child_path(&trace_path, "thickness"),
                "expected a finite positive number",
            ));
        }
        if !trace.symbol_size.is_finite() || trace.symbol_size <= 0.0 {
            return Err(validation(
                child_path(&trace_path, "symbol_size"),
                "expected a finite positive number",
            ));
        }
        if trace.x_axis >= region.plot.x_axes.len() {
            return Err(validation(
                child_path(&trace_path, "x_axis"),
                format!(
                    "x axis index {} out of range for {} x axes",
                    trace.x_axis,
                    region.plot.x_axes.len()
                ),
            ));
        }
        if trace.y_axis >= region.plot.y_axes.len() {
            return Err(validation(
                child_path(&trace_path, "y_axis"),
                format!(
                    "y axis index {} out of range for {} y axes",
                    trace.y_axis,
                    region.plot.y_axes.len()
                ),
            ));
        }
        if region.plot.kind == PlotKind::Polar && (trace.x_axis != 0 || trace.y_axis != 0) {
            return Err(validation(
                trace_path,
                "polar traces must use primary axes (0, 0)",
            ));
        }
        match &trace.domain {
            TraceDomain::Auto => {}
            TraceDomain::Range { min, max } => {
                if !min.is_finite() || !max.is_finite() {
                    return Err(validation(
                        child_path(&trace_path, "domain"),
                        "expected finite domain bounds",
                    ));
                }
            }
            TraceDomain::Parameter { name, min, max } => {
                validate_plot_string(
                    name,
                    &child_path(&child_path(&trace_path, "domain"), "name"),
                )?;
                if name.trim().is_empty() {
                    return Err(validation(
                        child_path(&child_path(&trace_path, "domain"), "name"),
                        "parameter name must not be empty",
                    ));
                }
                if !min.is_finite() || !max.is_finite() {
                    return Err(validation(
                        child_path(&trace_path, "domain"),
                        "expected finite domain bounds",
                    ));
                }
            }
        }
    }

    if region.plot.markers.len() > MAX_PLOT_MARKERS {
        return Err(validation(
            child_path(path, "markers"),
            format!(
                "marker count {} exceeds maximum {MAX_PLOT_MARKERS}",
                region.plot.markers.len()
            ),
        ));
    }
    let markers_path = child_path(path, "markers");
    for (index, marker) in region.plot.markers.iter().enumerate() {
        let marker_path = index_path(&markers_path, index);
        if !marker.value.is_finite() {
            return Err(validation(
                child_path(&marker_path, "value"),
                "expected a finite number",
            ));
        }
        if !marker.thickness.is_finite() || marker.thickness <= 0.0 {
            return Err(validation(
                child_path(&marker_path, "thickness"),
                "expected a finite positive number",
            ));
        }
        if let Some(unit) = &marker.unit {
            validate_plot_string(unit, &child_path(&marker_path, "unit"))?;
        }
        if let Some(label) = &marker.label {
            validate_plot_string(label, &child_path(&marker_path, "label"))?;
        }
        if region.plot.kind == PlotKind::Polar {
            if marker.axis != 0 {
                return Err(validation(
                    child_path(&marker_path, "axis"),
                    "polar markers must use the primary axis",
                ));
            }
        } else {
            let limit = match marker.orientation {
                MarkerOrientation::Horizontal => region.plot.y_axes.len(),
                MarkerOrientation::Vertical => region.plot.x_axes.len(),
            };
            if marker.axis >= limit {
                return Err(validation(
                    child_path(&marker_path, "axis"),
                    format!("marker axis index {} out of range", marker.axis),
                ));
            }
        }
    }

    if !region.plot.gridlines.thickness.is_finite() || region.plot.gridlines.thickness <= 0.0 {
        return Err(validation(
            child_path(&child_path(path, "gridlines"), "thickness"),
            "expected a finite positive number",
        ));
    }
    if !region.plot.legend.font_size.is_finite() || region.plot.legend.font_size <= 0.0 {
        return Err(validation(
            child_path(&child_path(path, "legend"), "font_size"),
            "expected a finite positive number",
        ));
    }
    if let Some(contour) = &region.plot.contour {
        let contour_path = child_path(path, "contour");
        if !(MIN_CONTOUR_GRID_RESOLUTION..=MAX_CONTOUR_GRID_RESOLUTION)
            .contains(&contour.grid_resolution)
        {
            return Err(validation(
                child_path(&contour_path, "grid_resolution"),
                format!(
                    "contour grid resolution must be in {MIN_CONTOUR_GRID_RESOLUTION}..={MAX_CONTOUR_GRID_RESOLUTION}"
                ),
            ));
        }
        if !contour.line_thickness.is_finite() || contour.line_thickness <= 0.0 {
            return Err(validation(
                child_path(&contour_path, "line_thickness"),
                "expected a finite positive number",
            ));
        }
        match &contour.levels {
            ContourLevels::Auto { count } => {
                if *count == 0 || *count >= MAX_CONTOUR_LEVELS {
                    return Err(validation(
                        child_path(&contour_path, "levels"),
                        format!(
                            "contour level count must be in 1..={}",
                            MAX_CONTOUR_LEVELS - 1
                        ),
                    ));
                }
            }
            ContourLevels::Explicit(levels) => {
                if levels.len() < 2 || levels.len() > MAX_CONTOUR_LEVELS {
                    return Err(validation(
                        child_path(&contour_path, "levels"),
                        format!(
                            "explicit contour levels must contain 2..={MAX_CONTOUR_LEVELS} values"
                        ),
                    ));
                }
                if levels.iter().any(|level| !level.is_finite()) {
                    return Err(validation(
                        child_path(&contour_path, "levels"),
                        "contour levels must be finite",
                    ));
                }
            }
        }
    }
    if let Some(plot3d) = &region.plot.plot3d {
        let plot3d_path = child_path(path, "plot3d");
        if !(MIN_PLOT3D_GRID_RESOLUTION..=MAX_PLOT3D_GRID_RESOLUTION)
            .contains(&plot3d.grid_resolution)
        {
            return Err(validation(
                child_path(&plot3d_path, "grid_resolution"),
                format!(
                    "3D grid resolution must be in {MIN_PLOT3D_GRID_RESOLUTION}..={MAX_PLOT3D_GRID_RESOLUTION}"
                ),
            ));
        }
        if !plot3d.yaw_deg.is_finite() {
            return Err(validation(
                child_path(&plot3d_path, "yaw_deg"),
                "expected a finite number",
            ));
        }
        if !plot3d.pitch_deg.is_finite()
            || !(MIN_PITCH_DEG..=MAX_PITCH_DEG).contains(&plot3d.pitch_deg)
        {
            return Err(validation(
                child_path(&plot3d_path, "pitch_deg"),
                format!("expected a number in {MIN_PITCH_DEG}..={MAX_PITCH_DEG}"),
            ));
        }
        if !plot3d.zoom.is_finite() || !(MIN_ZOOM..=MAX_ZOOM).contains(&plot3d.zoom) {
            return Err(validation(
                child_path(&plot3d_path, "zoom"),
                format!("expected a number in {MIN_ZOOM}..={MAX_ZOOM}"),
            ));
        }
        validate_plot_axis(&plot3d.z_axis, &child_path(&plot3d_path, "z_axis"))?;
    }
    Ok(())
}

fn validate_plot_axis(axis: &AxisSpec, path: &JsonPath<'_>) -> Result<(), McrabError> {
    for (key, value) in [("min", axis.min), ("max", axis.max)] {
        if let Some(value) = value
            && !value.is_finite()
        {
            return Err(validation(
                child_path(path, key),
                "expected a finite number",
            ));
        }
    }
    if let Some(value) = axis.min
        && axis.scale == AxisScale::Log10
        && value <= 0.0
    {
        return Err(validation(
            child_path(path, "min"),
            "logarithmic axis minimum must be positive",
        ));
    }
    if let Some(value) = axis.max
        && axis.scale == AxisScale::Log10
        && value <= 0.0
    {
        return Err(validation(
            child_path(path, "max"),
            "logarithmic axis maximum must be positive",
        ));
    }
    if let Some(step) = axis.tick_step
        && (!step.is_finite() || step <= 0.0)
    {
        return Err(validation(
            child_path(path, "tick_step"),
            "expected a finite positive number",
        ));
    }
    if let Some(unit) = &axis.unit {
        validate_plot_string(unit, &child_path(path, "unit"))?;
        if unit.trim().is_empty() {
            return Err(validation(
                child_path(path, "unit"),
                "expected a non-empty unit symbol",
            ));
        }
    }
    if let Some(label) = &axis.label {
        validate_plot_string(label, &child_path(path, "label"))?;
    }
    Ok(())
}

fn parse_position(value: &JsonValue, path: &JsonPath<'_>) -> Result<Position, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["x", "y"], path)?;
    let x_path = child_path(path, "x");
    let y_path = child_path(path, "y");
    let x = number_to_f32(require_f64(object, "x", path)?, &x_path)?;
    let y = number_to_f32(require_f64(object, "y", path)?, &y_path)?;
    Ok(Position { x, y })
}

fn parse_size(value: &JsonValue, path: &JsonPath<'_>) -> Result<Size, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["width", "height"], path)?;
    let width = parse_positive_f32(
        require_f64(object, "width", path)?,
        &child_path(path, "width"),
        None,
    )?;
    let height = parse_positive_f32(
        require_f64(object, "height", path)?,
        &child_path(path, "height"),
        None,
    )?;
    Ok(Size { width, height })
}

const SUPPORTED_HYPERLINK_SCHEMES: &[&str] = &[
    "about", "blob", "callto", "ed2k", "file", "ftp", "git", "http", "https", "mailto", "ms-help",
    "news", "nntp", "res", "sftp", "sip", "sips", "skype", "snmp", "spotify", "ssh", "svn", "tag",
    "tel", "telnet", "tftp", "urn",
];

fn validate_rich_text_text(text: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if text.len() > MAX_RICH_TEXT_TEXT_BYTES {
        return Err(validation(
            path,
            format!(
                "rich text run length {} bytes exceeds maximum {MAX_RICH_TEXT_TEXT_BYTES} bytes",
                text.len()
            ),
        ));
    }
    Ok(())
}

fn validate_font_family(family: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if family.trim().is_empty() {
        return Err(validation(path, "font family must not be empty"));
    }
    if family.len() > MAX_FONT_FAMILY_BYTES {
        return Err(validation(
            path,
            format!(
                "font family length {} bytes exceeds maximum {MAX_FONT_FAMILY_BYTES} bytes",
                family.len()
            ),
        ));
    }
    if family.chars().any(char::is_control) {
        return Err(validation(
            path,
            "font family must not contain control characters",
        ));
    }
    Ok(())
}

fn validate_hex_color(color: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
    let bytes = color.as_bytes();
    let valid = bytes.first() == Some(&b'#')
        && matches!(bytes.len(), 4 | 7 | 9)
        && bytes[1..].iter().all(|byte| byte.is_ascii_hexdigit());
    if valid {
        Ok(())
    } else {
        Err(validation(
            path,
            "expected an HTML color in #rgb, #rrggbb, or #aarrggbb form",
        ))
    }
}

/// Read the color stored under `key`, if there is one.
fn optional_hex_color(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
) -> Result<Option<String>, McrabError> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    let path = child_path(path, key);
    let color = value
        .as_str()
        .ok_or_else(|| validation(path, "expected a string"))?;
    validate_hex_color(color, &path)?;
    Ok(Some(color.to_string()))
}

fn validate_percent_escapes(url: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
    let bytes = url.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len()
                || !bytes[index + 1].is_ascii_hexdigit()
                || !bytes[index + 2].is_ascii_hexdigit()
            {
                return Err(validation(
                    path,
                    "hyperlink URL contains a malformed percent escape",
                ));
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    Ok(())
}

fn validate_hyperlink_url(url: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if url.is_empty() {
        return Err(validation(path, "expected a non-empty hyperlink URL"));
    }
    if url.len() > MAX_HYPERLINK_URL_BYTES {
        return Err(validation(
            path,
            format!(
                "hyperlink URL length {} bytes exceeds maximum {MAX_HYPERLINK_URL_BYTES} bytes",
                url.len()
            ),
        ));
    }
    if url.chars().any(char::is_control) {
        return Err(validation(
            path,
            "hyperlink URL must not contain control characters",
        ));
    }
    if url.chars().any(|character| character.is_ascii_whitespace()) {
        return Err(validation(
            path,
            "hyperlink URL must not contain whitespace",
        ));
    }
    if url.starts_with('#') {
        if url.len() == 1 {
            return Err(validation(
                path,
                "internal hyperlink anchor must not be empty",
            ));
        }
        validate_percent_escapes(url, path)?;
        return Ok(());
    }
    if url.starts_with(':') {
        return Err(validation(path, "hyperlink URL is missing a scheme"));
    }
    if let Some(colon) = url.find(':') {
        let prefix = &url[..colon];
        let scheme_like = !prefix.is_empty()
            && prefix.as_bytes()[0].is_ascii_alphabetic()
            && prefix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'));
        if scheme_like {
            let rest = &url[colon + 1..];
            let is_windows_drive_path =
                prefix.len() == 1 && (rest.starts_with('/') || rest.starts_with('\\'));
            if !is_windows_drive_path {
                let lowered = prefix.to_ascii_lowercase();
                if !SUPPORTED_HYPERLINK_SCHEMES.contains(&lowered.as_str()) {
                    return Err(validation(
                        path,
                        format!("unsupported hyperlink URL scheme {prefix:?}"),
                    ));
                }
                if rest.is_empty() {
                    return Err(validation(
                        path,
                        "hyperlink URL is missing a destination after the scheme",
                    ));
                }
                if matches!(lowered.as_str(), "http" | "https" | "ftp") {
                    let Some(authority_and_path) = rest.strip_prefix("//") else {
                        return Err(validation(
                            path,
                            format!("{lowered} hyperlink URL must start with // after the scheme"),
                        ));
                    };
                    let authority = authority_and_path
                        .split(['/', '?', '#'])
                        .next()
                        .unwrap_or("");
                    if authority.is_empty() {
                        return Err(validation(path, "hyperlink URL is missing a host"));
                    }
                }
                validate_percent_escapes(url, path)?;
                return Ok(());
            }
        }
    }
    validate_percent_escapes(url, path)?;
    Ok(())
}

fn validate_text_run_style(style: &TextRunStyle, path: &JsonPath<'_>) -> Result<(), McrabError> {
    if let Some(family) = &style.font_family {
        validate_font_family(family, &child_path(path, "font_family"))?;
    }
    if let Some(size) = style.font_size {
        validate_positive_f32(size, &child_path(path, "font_size"), Some(MAX_FONT_SIZE_PT))?;
    }
    if let Some(color) = &style.color {
        validate_hex_color(color, &child_path(path, "color"))?;
    }
    if let Some(highlight) = &style.highlight {
        validate_hex_color(highlight, &child_path(path, "highlight"))?;
    }
    Ok(())
}

fn validate_text_run(run: &TextRun, path: &JsonPath<'_>) -> Result<(), McrabError> {
    validate_rich_text_text(&run.text, &child_path(path, "text"))?;
    validate_text_run_style(&run.style, &child_path(path, "style"))
}

fn validate_rich_text_document(
    document: &RichTextDocument,
    path: &JsonPath<'_>,
) -> Result<(), McrabError> {
    if let Some(background) = &document.background {
        validate_hex_color(background, &child_path(path, "background"))?;
    }
    let paragraphs_path = child_path(path, "paragraphs");
    if document.paragraphs.len() > MAX_RICH_TEXT_PARAGRAPHS {
        return Err(validation(
            paragraphs_path,
            format!(
                "paragraph count {} exceeds maximum {MAX_RICH_TEXT_PARAGRAPHS}",
                document.paragraphs.len()
            ),
        ));
    }
    let mut seen_embedded_ids = BTreeSet::new();
    let mut embedded_count = 0usize;
    for (paragraph_index, paragraph) in document.paragraphs.iter().enumerate() {
        let paragraph_path = index_path(&paragraphs_path, paragraph_index);
        if paragraph.style.indent_level > MAX_INDENT_LEVEL {
            return Err(validation(
                child_path(&child_path(&paragraph_path, "style"), "indent_level"),
                format!(
                    "indent level {} exceeds maximum {MAX_INDENT_LEVEL}",
                    paragraph.style.indent_level
                ),
            ));
        }
        for (key, value, non_negative) in [
            ("left_indent_pt", paragraph.style.left_indent_pt, true),
            ("text_indent_pt", paragraph.style.text_indent_pt, false),
        ] {
            if !value.is_finite()
                || value.abs() > MAX_PAGE_DIMENSION_PT
                || (non_negative && value < 0.0)
            {
                return Err(validation(
                    child_path(&child_path(&paragraph_path, "style"), key),
                    "invalid paragraph indentation",
                ));
            }
        }
        let inlines_path = child_path(&paragraph_path, "inlines");
        if paragraph.inlines.len() > MAX_RICH_TEXT_INLINES_PER_PARAGRAPH {
            return Err(validation(
                inlines_path,
                format!(
                    "inline count {} exceeds maximum {MAX_RICH_TEXT_INLINES_PER_PARAGRAPH}",
                    paragraph.inlines.len()
                ),
            ));
        }
        for (inline_index, inline) in paragraph.inlines.iter().enumerate() {
            let inline_path = index_path(&inlines_path, inline_index);
            match inline {
                InlineNode::Run { text, style } => {
                    validate_rich_text_text(text, &child_path(&inline_path, "text"))?;
                    validate_text_run_style(style, &child_path(&inline_path, "style"))?;
                }
                InlineNode::Hyperlink { url, runs } => {
                    validate_hyperlink_url(url, &child_path(&inline_path, "url"))?;
                    let runs_path = child_path(&inline_path, "runs");
                    if runs.is_empty() {
                        return Err(validation(
                            runs_path,
                            "hyperlink must contain at least one run",
                        ));
                    }
                    if runs.len() > MAX_RICH_TEXT_HYPERLINK_RUNS {
                        return Err(validation(
                            runs_path,
                            format!(
                                "hyperlink run count {} exceeds maximum {MAX_RICH_TEXT_HYPERLINK_RUNS}",
                                runs.len()
                            ),
                        ));
                    }
                    for (run_index, run) in runs.iter().enumerate() {
                        validate_text_run(run, &index_path(&runs_path, run_index))?;
                    }
                }
                InlineNode::EmbeddedMath { id, .. } => {
                    let id_path = child_path(&inline_path, "id");
                    if *id == u64::MAX {
                        return Err(validation(
                            id_path,
                            "embedded math id u64::MAX leaves no representable next id",
                        ));
                    }
                    if !seen_embedded_ids.insert(*id) {
                        return Err(validation(
                            id_path,
                            format!("duplicate embedded math id {id}"),
                        ));
                    }
                    embedded_count = embedded_count.checked_add(1).ok_or_else(|| {
                        validation(inline_path, "embedded math count overflow".to_string())
                    })?;
                    if embedded_count > MAX_RICH_TEXT_EMBEDDED_MATH {
                        return Err(validation(
                            inline_path,
                            format!(
                                "embedded math count exceeds maximum {MAX_RICH_TEXT_EMBEDDED_MATH}"
                            ),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

struct RichTextParseState {
    seen_embedded_ids: HashSet<u64>,
    embedded_count: usize,
}

fn parse_rich_text_document(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<RichTextDocument, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["background", "paragraphs"], path)?;
    let paragraphs_path = child_path(path, "paragraphs");
    let paragraphs_array = require_field(object, "paragraphs", path)?
        .as_array()
        .ok_or_else(|| validation(paragraphs_path, "expected an array of paragraphs"))?;
    if paragraphs_array.len() > MAX_RICH_TEXT_PARAGRAPHS {
        return Err(validation(
            paragraphs_path,
            format!(
                "paragraph count {} exceeds maximum {MAX_RICH_TEXT_PARAGRAPHS}",
                paragraphs_array.len()
            ),
        ));
    }
    let mut state = RichTextParseState {
        seen_embedded_ids: HashSet::new(),
        embedded_count: 0,
    };
    let mut paragraphs = Vec::with_capacity(paragraphs_array.len());
    for (index, value) in paragraphs_array.iter().enumerate() {
        paragraphs.push(parse_paragraph(
            value,
            &index_path(&paragraphs_path, index),
            &mut state,
        )?);
    }
    Ok(RichTextDocument {
        paragraphs,
        background: optional_hex_color(object, "background", path)?,
    })
}

fn parse_paragraph(
    value: &JsonValue,
    path: &JsonPath<'_>,
    state: &mut RichTextParseState,
) -> Result<Paragraph, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["style", "inlines"], path)?;
    let style = match object.get("style") {
        Some(value) => parse_paragraph_style(value, &child_path(path, "style"))?,
        None => ParagraphStyle::default(),
    };
    let inlines_path = child_path(path, "inlines");
    let inlines_array = require_field(object, "inlines", path)?
        .as_array()
        .ok_or_else(|| validation(inlines_path, "expected an array of inline nodes"))?;
    if inlines_array.len() > MAX_RICH_TEXT_INLINES_PER_PARAGRAPH {
        return Err(validation(
            inlines_path,
            format!(
                "inline count {} exceeds maximum {MAX_RICH_TEXT_INLINES_PER_PARAGRAPH}",
                inlines_array.len()
            ),
        ));
    }
    let mut inlines = Vec::with_capacity(inlines_array.len());
    for (index, value) in inlines_array.iter().enumerate() {
        inlines.push(parse_inline(
            value,
            &index_path(&inlines_path, index),
            state,
        )?);
    }
    Ok(Paragraph { style, inlines })
}

fn parse_paragraph_style(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<ParagraphStyle, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "alignment",
            "list_kind",
            "indent_level",
            "style_name",
            "left_indent_pt",
            "text_indent_pt",
        ],
        path,
    )?;
    let alignment = match object.get("alignment") {
        None => TextAlignment::Left,
        Some(JsonValue::String(token)) => TextAlignment::parse(token).ok_or_else(|| {
            validation(
                child_path(path, "alignment"),
                format!("unknown paragraph alignment {token:?}"),
            )
        })?,
        Some(_) => {
            return Err(validation(
                child_path(path, "alignment"),
                "expected a string",
            ));
        }
    };
    let list_kind = match object.get("list_kind") {
        None => ListKind::None,
        Some(JsonValue::String(token)) => ListKind::parse(token).ok_or_else(|| {
            validation(
                child_path(path, "list_kind"),
                format!("unknown list kind {token:?}"),
            )
        })?,
        Some(_) => {
            return Err(validation(
                child_path(path, "list_kind"),
                "expected a string",
            ));
        }
    };
    let indent_level = match optional_u64(object, "indent_level", path)? {
        None => 0,
        Some(value) => {
            if value > u64::from(MAX_INDENT_LEVEL) {
                return Err(validation(
                    child_path(path, "indent_level"),
                    format!("indent level {value} exceeds maximum {MAX_INDENT_LEVEL}"),
                ));
            }
            u8::try_from(value).map_err(|_| {
                validation(
                    child_path(path, "indent_level"),
                    "indent level does not fit in u8",
                )
            })?
        }
    };
    let style_name = match object.get("style_name") {
        None => NamedTextStyle::Normal,
        Some(JsonValue::String(token)) => NamedTextStyle::parse(token).ok_or_else(|| {
            validation(
                child_path(path, "style_name"),
                format!("unknown named text style {token:?}"),
            )
        })?,
        Some(_) => {
            return Err(validation(
                child_path(path, "style_name"),
                "expected a string",
            ));
        }
    };
    let indent_field = |key: &str, non_negative: bool| -> Result<f32, McrabError> {
        let field_path = child_path(path, key);
        let Some(value) = optional_f64(object, key, path)? else {
            return Ok(0.0);
        };
        if value < 0.0 && non_negative {
            return Err(validation(field_path, "expected a non-negative number"));
        }
        if value.abs() > f64::from(MAX_PAGE_DIMENSION_PT) {
            return Err(validation(
                field_path,
                format!("value exceeds maximum {MAX_PAGE_DIMENSION_PT}"),
            ));
        }
        Ok(value as f32)
    };
    let left_indent_pt = indent_field("left_indent_pt", true)?;
    let text_indent_pt = indent_field("text_indent_pt", false)?;
    Ok(ParagraphStyle {
        alignment,
        list_kind,
        indent_level,
        style_name,
        left_indent_pt,
        text_indent_pt,
    })
}

fn parse_inline(
    value: &JsonValue,
    path: &JsonPath<'_>,
    state: &mut RichTextParseState,
) -> Result<InlineNode, McrabError> {
    let object = expect_object(value, path)?;
    let kind_path = child_path(path, "kind");
    let kind = require_field(object, "kind", path)?
        .as_str()
        .ok_or_else(|| validation(kind_path, "expected a string"))?;
    match kind {
        "run" => {
            check_unknown_fields(object, &["kind", "text", "style"], path)?;
            let text = require_string(object, "text", path)?.to_string();
            validate_rich_text_text(&text, &child_path(path, "text"))?;
            let style = match object.get("style") {
                Some(value) => parse_text_run_style(value, &child_path(path, "style"))?,
                None => TextRunStyle::default(),
            };
            Ok(InlineNode::Run { text, style })
        }
        "hyperlink" => {
            check_unknown_fields(object, &["kind", "url", "runs"], path)?;
            let url = require_string(object, "url", path)?.to_string();
            validate_hyperlink_url(&url, &child_path(path, "url"))?;
            let runs_path = child_path(path, "runs");
            let runs_array = require_field(object, "runs", path)?
                .as_array()
                .ok_or_else(|| validation(runs_path, "expected an array of hyperlink runs"))?;
            if runs_array.is_empty() {
                return Err(validation(
                    runs_path,
                    "hyperlink must contain at least one run",
                ));
            }
            if runs_array.len() > MAX_RICH_TEXT_HYPERLINK_RUNS {
                return Err(validation(
                    runs_path,
                    format!(
                        "hyperlink run count {} exceeds maximum {MAX_RICH_TEXT_HYPERLINK_RUNS}",
                        runs_array.len()
                    ),
                ));
            }
            let mut runs = Vec::with_capacity(runs_array.len());
            for (index, value) in runs_array.iter().enumerate() {
                runs.push(parse_text_run(value, &index_path(&runs_path, index))?);
            }
            Ok(InlineNode::Hyperlink { url, runs })
        }
        "embedded_math" => {
            check_unknown_fields(object, &["kind", "id", "statement", "display_only"], path)?;
            let id = require_u64(object, "id", path)?;
            let id_path = child_path(path, "id");
            if id == u64::MAX {
                return Err(validation(
                    id_path,
                    "embedded math id u64::MAX leaves no representable next id",
                ));
            }
            if !state.seen_embedded_ids.insert(id) {
                return Err(validation(
                    id_path,
                    format!("duplicate embedded math id {id}"),
                ));
            }
            state.embedded_count = state
                .embedded_count
                .checked_add(1)
                .ok_or_else(|| validation(id_path, "embedded math count overflow".to_string()))?;
            if state.embedded_count > MAX_RICH_TEXT_EMBEDDED_MATH {
                return Err(validation(
                    id_path,
                    format!("embedded math count exceeds maximum {MAX_RICH_TEXT_EMBEDDED_MATH}"),
                ));
            }
            let statement = parse_statement(
                require_field(object, "statement", path)?,
                &child_path(path, "statement"),
            )?;
            let display_only = optional_bool(object, "display_only", path)?.unwrap_or(false);
            Ok(InlineNode::EmbeddedMath {
                id,
                statement,
                display_only,
            })
        }
        other => Err(unsupported_feature(
            kind_path,
            format!("unknown or reserved inline kind {other:?}"),
        )),
    }
}

fn parse_text_run(value: &JsonValue, path: &JsonPath<'_>) -> Result<TextRun, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["text", "style"], path)?;
    let text = require_string(object, "text", path)?.to_string();
    validate_rich_text_text(&text, &child_path(path, "text"))?;
    let style = match object.get("style") {
        Some(value) => parse_text_run_style(value, &child_path(path, "style"))?,
        None => TextRunStyle::default(),
    };
    Ok(TextRun { text, style })
}

/// Read the optional `font_family` and `font_size` fields.
fn parse_font(
    object: &JsonObject,
    path: &JsonPath<'_>,
) -> Result<(Option<String>, Option<f32>), McrabError> {
    let font_family = match object.get("font_family") {
        None => None,
        Some(JsonValue::String(family)) => {
            validate_font_family(family, &child_path(path, "font_family"))?;
            Some(family.to_string())
        }
        Some(_) => {
            return Err(validation(
                child_path(path, "font_family"),
                "expected a string",
            ));
        }
    };
    let font_size = match object.get("font_size") {
        None => None,
        Some(value) => {
            let number = value.as_f64().ok_or_else(|| {
                validation(child_path(path, "font_size"), "expected a JSON number")
            })?;
            Some(parse_positive_f32(
                number,
                &child_path(path, "font_size"),
                Some(MAX_FONT_SIZE_PT),
            )?)
        }
    };
    Ok((font_family, font_size))
}

fn parse_text_run_style(
    value: &JsonValue,
    path: &JsonPath<'_>,
) -> Result<TextRunStyle, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(
        object,
        &[
            "font_family",
            "font_size",
            "bold",
            "italic",
            "underline",
            "strikethrough",
            "script",
            "color",
            "highlight",
        ],
        path,
    )?;
    let (font_family, font_size) = parse_font(object, path)?;
    let bold = optional_bool(object, "bold", path)?.unwrap_or(false);
    let italic = optional_bool(object, "italic", path)?.unwrap_or(false);
    let underline = optional_bool(object, "underline", path)?.unwrap_or(false);
    let strikethrough = optional_bool(object, "strikethrough", path)?.unwrap_or(false);
    let script = match object.get("script") {
        None => TextScript::Normal,
        Some(JsonValue::String(token)) => TextScript::parse(token).ok_or_else(|| {
            validation(
                child_path(path, "script"),
                format!("unknown text script {token:?}"),
            )
        })?,
        Some(_) => return Err(validation(child_path(path, "script"), "expected a string")),
    };
    let color = match object.get("color") {
        None => None,
        Some(JsonValue::String(value)) => {
            validate_hex_color(value, &child_path(path, "color"))?;
            Some(value.to_string())
        }
        Some(_) => return Err(validation(child_path(path, "color"), "expected a string")),
    };
    let highlight = match object.get("highlight") {
        None => None,
        Some(JsonValue::String(value)) => {
            validate_hex_color(value, &child_path(path, "highlight"))?;
            Some(value.to_string())
        }
        Some(_) => {
            return Err(validation(
                child_path(path, "highlight"),
                "expected a string",
            ));
        }
    };
    Ok(TextRunStyle {
        font_family,
        font_size,
        bold,
        italic,
        underline,
        strikethrough,
        script,
        color,
        highlight,
    })
}

fn parse_include_copy(value: &JsonValue, path: &JsonPath<'_>) -> Result<IncludeCopy, McrabError> {
    let list = |key: &str| {
        let object = expect_object(value, path)?;
        require_field(object, key, path)?
            .as_array()
            .ok_or_else(|| validation(child_path(path, key), "expected an array"))
    };
    check_unknown_fields(expect_object(value, path)?, &["definitions", "files"], path)?;
    let definitions_path = child_path(path, "definitions");
    let definitions = list("definitions")?;
    if definitions.len() > MAX_REGIONS {
        return Err(validation(definitions_path, "too many definitions"));
    }
    let definitions = definitions
        .iter()
        .enumerate()
        .map(|(index, value)| parse_statement(value, &index_path(&definitions_path, index)))
        .collect::<Result<_, _>>()?;
    let files_path = child_path(path, "files");
    let files = list("files")?
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let path = index_path(&files_path, index);
            let object = expect_object(value, &path)?;
            check_unknown_fields(object, &["path", "hash"], &path)?;
            let hash = require_string(object, "hash", &path)?;
            Ok(IncludedFile {
                path: require_string(object, "path", &path)?.to_string(),
                hash: u64::from_str_radix(hash, 16)
                    .map_err(|_| validation(child_path(&path, "hash"), "expected a hash"))?,
            })
        })
        .collect::<Result<Vec<_>, McrabError>>()?;
    let copy = IncludeCopy { definitions, files };
    validate_include_copy(&copy, path)?;
    Ok(copy)
}

fn validate_include_copy(copy: &IncludeCopy, path: &JsonPath<'_>) -> Result<(), McrabError> {
    let files_path = child_path(path, "files");
    if copy.definitions.len() > MAX_REGIONS || copy.files.len() > MAX_REGIONS {
        return Err(validation(files_path, "the copy is too large"));
    }
    for (index, file) in copy.files.iter().enumerate() {
        let path = index_path(&files_path, index);
        validate_include_data(&file.path, &child_path(&path, "path"))?;
    }
    Ok(())
}

fn parse_statement(value: &JsonValue, path: &JsonPath<'_>) -> Result<Statement, McrabError> {
    let object = expect_object(value, path)?;
    let kind_path = child_path(path, "kind");
    let kind = require_field(object, "kind", path)?
        .as_str()
        .ok_or_else(|| validation(kind_path, "expected a string"))?;
    match kind {
        "define" => {
            check_unknown_fields(object, &["kind", "name", "expr"], path)?;
            let name = require_string(object, "name", path)?;
            validate_identifier(name, &child_path(path, "name"))?;
            let expr = parse_expr(
                require_field(object, "expr", path)?,
                &child_path(path, "expr"),
                1,
            )?;
            Ok(Statement::Define {
                name: name.to_string(),
                expr,
            })
        }
        "define_elements" => {
            check_unknown_fields(object, &["kind", "target", "expr"], path)?;
            let target_path = child_path(path, "target");
            let target = parse_expr(require_field(object, "target", path)?, &target_path, 1)?;
            if target.element_target().is_none() {
                return Err(validation(
                    target_path,
                    "expected elements or a column of a named array",
                ));
            }
            let expr = parse_expr(
                require_field(object, "expr", path)?,
                &child_path(path, "expr"),
                1,
            )?;
            Ok(Statement::DefineElements { target, expr })
        }
        "define_destructure" | "global_define_destructure" => {
            check_unknown_fields(object, &["kind", "target", "expr"], path)?;
            let target_path = child_path(path, "target");
            let target = parse_expr(require_field(object, "target", path)?, &target_path, 1)?;
            validate_destructure_target(&target, &target_path)?;
            let expr = parse_expr(
                require_field(object, "expr", path)?,
                &child_path(path, "expr"),
                1,
            )?;
            Ok(if kind == "global_define_destructure" {
                Statement::GlobalDefineDestructure { target, expr }
            } else {
                Statement::DefineDestructure { target, expr }
            })
        }
        "global_define" => {
            check_unknown_fields(object, &["kind", "name", "expr"], path)?;
            let name = require_string(object, "name", path)?;
            validate_identifier(name, &child_path(path, "name"))?;
            let expr = parse_expr(
                require_field(object, "expr", path)?,
                &child_path(path, "expr"),
                1,
            )?;
            Ok(Statement::GlobalDefine {
                name: name.to_string(),
                expr,
            })
        }
        "define_function" => {
            check_unknown_fields(object, &["kind", "name", "params", "body"], path)?;
            let name = require_string(object, "name", path)?;
            validate_identifier(name, &child_path(path, "name"))?;
            let params_path = child_path(path, "params");
            let params_value = require_field(object, "params", path)?;
            let params_array = params_value
                .as_array()
                .ok_or_else(|| validation(params_path, "expected an array of parameter names"))?;
            let mut params = Vec::with_capacity(params_array.len());
            for (index, param) in params_array.iter().enumerate() {
                let param_path = index_path(&params_path, index);
                let param_name = param
                    .as_str()
                    .ok_or_else(|| validation(param_path, "expected a parameter name string"))?;
                validate_identifier(param_name, &param_path)?;
                if params
                    .iter()
                    .any(|existing: &String| existing == param_name)
                {
                    return Err(validation(
                        param_path,
                        format!("duplicate parameter name {param_name:?}"),
                    ));
                }
                params.push(param_name.to_string());
            }
            let body = parse_expr(
                require_field(object, "body", path)?,
                &child_path(path, "body"),
                1,
            )?;
            Ok(Statement::DefineFunction {
                name: name.to_string(),
                params,
                body,
            })
        }
        "evaluate" => {
            check_unknown_fields(object, &["kind", "expr"], path)?;
            let expr = parse_expr(
                require_field(object, "expr", path)?,
                &child_path(path, "expr"),
                1,
            )?;
            Ok(Statement::Evaluate(expr))
        }
        "symbolic_eval" => {
            check_unknown_fields(
                object,
                &["kind", "expr", "keywords", "hide_lhs", "hide_keywords"],
                path,
            )?;
            let expr = parse_expr(
                require_field(object, "expr", path)?,
                &child_path(path, "expr"),
                1,
            )?;
            let symbolic = parse_symbolic_spec(object, path)?;
            Ok(Statement::Evaluate(expr).with_symbolic(symbolic, None))
        }
        "symbolic_chain" => {
            check_unknown_fields(
                object,
                &[
                    "kind",
                    "base",
                    "keywords",
                    "hide_lhs",
                    "hide_keywords",
                    "numeric",
                    "unit",
                ],
                path,
            )?;
            let base_path = child_path(path, "base");
            let base = parse_statement(require_field(object, "base", path)?, &base_path)?;
            if base.symbolic().is_some() {
                return Err(validation(
                    base_path,
                    "expected a definition or an evaluation",
                ));
            }
            let symbolic = parse_symbolic_spec(object, path)?;
            let unit = object
                .get("unit")
                .map(|unit| parse_expr(unit, &child_path(path, "unit"), 1))
                .transpose()?;
            let numeric = optional_bool(object, "numeric", path)?.unwrap_or(false);
            if unit.is_some() && !numeric {
                return Err(validation(
                    child_path(path, "unit"),
                    "a unit needs a numeric evaluation",
                ));
            }
            Ok(base.with_symbolic(symbolic, numeric.then_some(NumericEval { unit })))
        }
        "shown_definition" => {
            check_unknown_fields(object, &["kind", "base", "unit"], path)?;
            let base_path = child_path(path, "base");
            let base = parse_statement(require_field(object, "base", path)?, &base_path)?;
            if !matches!(
                base,
                Statement::Define { .. }
                    | Statement::GlobalDefine { .. }
                    | Statement::DefineElements { .. }
                    | Statement::DefineDestructure { .. }
                    | Statement::GlobalDefineDestructure { .. }
            ) {
                return Err(validation(base_path, "expected a definition of a variable"));
            }
            let unit = object
                .get("unit")
                .map(|unit| parse_expr(unit, &child_path(path, "unit"), 1))
                .transpose()?;
            Ok(base.with_shown_value(NumericEval { unit }))
        }
        other => Err(unsupported_feature(
            kind_path,
            format!("unknown or reserved statement kind {other:?}"),
        )),
    }
}

/// Parse the keyword stack and display flags of a symbolic evaluation.
fn parse_symbolic_spec(
    object: &JsonObject,
    path: &JsonPath<'_>,
) -> Result<SymbolicSpec, McrabError> {
    let keywords_path = child_path(path, "keywords");
    let keywords_array = require_field(object, "keywords", path)?
        .as_array()
        .ok_or_else(|| {
            validation(
                keywords_path,
                "expected an array of symbolic keyword objects",
            )
        })?;
    let mut keywords = Vec::with_capacity(keywords_array.len());
    for (index, value) in keywords_array.iter().enumerate() {
        keywords.push(parse_symbolic_keyword(
            value,
            &index_path(&keywords_path, index),
            1,
        )?);
    }
    Ok(SymbolicSpec {
        keywords,
        hide_lhs: optional_bool(object, "hide_lhs", path)?.unwrap_or(false),
        hide_keywords: optional_bool(object, "hide_keywords", path)?.unwrap_or(false),
    })
}

fn parse_symbolic_keyword(
    value: &JsonValue,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<SymbolicKeyword, McrabError> {
    if depth > MAX_AST_DEPTH {
        return Err(validation(
            path,
            format!("math AST nesting exceeds maximum depth {MAX_AST_DEPTH}"),
        ));
    }
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["name", "arguments"], path)?;
    let name = require_string(object, "name", path)?;
    validate_identifier(name, &child_path(path, "name"))?;
    let arguments = parse_expr_list(object, "arguments", path, depth)?;
    Ok(SymbolicKeyword {
        name: name.to_string(),
        arguments,
    })
}

fn validate_assignment_target(target: &Expr, path: &JsonPath<'_>) -> Result<(), McrabError> {
    match target {
        Expr::Ident(_) | Expr::Index { .. } => Ok(()),
        Expr::Call { name, args }
            if name == mathcrab_core::ast::operator_names::MATRIX_COL
                && args.len() == 2
                && matches!(args.first(), Some(Expr::Ident(_))) =>
        {
            Ok(())
        }
        _ => Err(validation(
            path,
            "local assignment target must be an identifier or indexed expression",
        )),
    }
}

fn validate_destructure_target(target: &Expr, path: &JsonPath<'_>) -> Result<(), McrabError> {
    let entries = target.destructure_entries().ok_or_else(|| {
        validation(
            path,
            "destructuring target must be a non-empty matrix or vector of targets",
        )
    })?;
    for (index, entry) in entries.iter().enumerate() {
        let entry_path = index_path(path, index);
        match entry {
            Expr::Ident(name) => validate_identifier(name, &entry_path)?,
            Expr::Index { target, indices } => {
                let Expr::Ident(name) = target.as_ref() else {
                    return Err(validation(
                        entry_path,
                        "destructuring target entries must be variables or indexed elements",
                    ));
                };
                validate_identifier(name, &entry_path)?;
                if indices.is_empty() || indices.len() > 2 {
                    return Err(validation(
                        entry_path,
                        "destructuring target index expects one or two indices",
                    ));
                }
            }
            _ => {
                return Err(validation(
                    entry_path,
                    "destructuring target entries must be variables or indexed elements",
                ));
            }
        }
    }
    Ok(())
}

fn parse_local_destructure_step(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<ProgramStep, McrabError> {
    check_unknown_fields(object, &["kind", "target", "expr"], path)?;
    let target_path = child_path(path, "target");
    let target = parse_expr(
        require_field(object, "target", path)?,
        &target_path,
        depth + 1,
    )?;
    validate_destructure_target(&target, &target_path)?;
    let expr = parse_expr(
        require_field(object, "expr", path)?,
        &child_path(path, "expr"),
        depth + 1,
    )?;
    Ok(ProgramStep::LocalDestructure { target, expr })
}

#[inline(never)]
fn parse_program_steps_field(
    object: &JsonObject,
    key: &str,
    required: bool,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Vec<ProgramStep>, McrabError> {
    let steps_path = child_path(path, key);
    let value = if required {
        require_field(object, key, path)?
    } else {
        match object.get(key) {
            Some(value) => value,
            None => return Ok(Vec::new()),
        }
    };
    let array = value
        .as_array()
        .ok_or_else(|| validation(steps_path, "expected an array of program steps"))?;
    let mut steps = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        steps.push(parse_program_step(
            item,
            &index_path(&steps_path, index),
            depth + 1,
        )?);
    }
    Ok(steps)
}

#[inline(never)]
fn parse_conditional_branch_kind(
    object: &JsonObject,
    path: &JsonPath<'_>,
) -> Result<ConditionalBranchKind, McrabError> {
    let kind_path = child_path(path, "kind");
    match require_string(object, "kind", path)? {
        "else_if" => Ok(ConditionalBranchKind::ElseIf),
        "also_if" => Ok(ConditionalBranchKind::AlsoIf),
        other => Err(validation(
            kind_path,
            format!("unknown conditional branch kind {other:?}"),
        )),
    }
}

#[inline(never)]
fn parse_conditional_branch(
    value: &JsonValue,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<ConditionalBranch, McrabError> {
    if depth > MAX_AST_DEPTH {
        return Err(validation(
            path,
            format!("math AST nesting exceeds maximum depth {MAX_AST_DEPTH}"),
        ));
    }
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["kind", "condition", "body"], path)?;
    let kind = parse_conditional_branch_kind(object, path)?;
    let condition = parse_expr(
        require_field(object, "condition", path)?,
        &child_path(path, "condition"),
        depth + 1,
    )?;
    let body = parse_program_steps_field(object, "body", true, path, depth)?;
    Ok(ConditionalBranch {
        kind,
        condition,
        body,
    })
}

#[inline(never)]
fn parse_local_assign_step(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<ProgramStep, McrabError> {
    check_unknown_fields(object, &["kind", "target", "expr"], path)?;
    let target_path = child_path(path, "target");
    let target = parse_expr(
        require_field(object, "target", path)?,
        &target_path,
        depth + 1,
    )?;
    validate_assignment_target(&target, &target_path)?;
    let expr = parse_expr(
        require_field(object, "expr", path)?,
        &child_path(path, "expr"),
        depth + 1,
    )?;
    Ok(ProgramStep::LocalAssign { target, expr })
}

#[inline(never)]
fn parse_if_step(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<ProgramStep, McrabError> {
    check_unknown_fields(
        object,
        &["kind", "condition", "then_body", "branches", "else_body"],
        path,
    )?;
    let condition = parse_expr(
        require_field(object, "condition", path)?,
        &child_path(path, "condition"),
        depth + 1,
    )?;
    let then_body = parse_program_steps_field(object, "then_body", true, path, depth)?;
    let branches_path = child_path(path, "branches");
    let branches_value = require_field(object, "branches", path)?;
    let branches_array = branches_value
        .as_array()
        .ok_or_else(|| validation(branches_path, "expected an array of conditional branches"))?;
    let mut branches = Vec::with_capacity(branches_array.len());
    for (index, item) in branches_array.iter().enumerate() {
        branches.push(parse_conditional_branch(
            item,
            &index_path(&branches_path, index),
            depth + 1,
        )?);
    }
    let else_body = match object.get("else_body") {
        Some(_) => Some(parse_program_steps_field(
            object,
            "else_body",
            true,
            path,
            depth,
        )?),
        None => None,
    };
    Ok(ProgramStep::If {
        condition,
        then_body,
        branches,
        else_body,
    })
}

#[inline(never)]
fn parse_for_step(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<ProgramStep, McrabError> {
    check_unknown_fields(object, &["kind", "var", "iterable", "body"], path)?;
    let var = require_string(object, "var", path)?;
    validate_identifier(var, &child_path(path, "var"))?;
    let iterable = parse_expr(
        require_field(object, "iterable", path)?,
        &child_path(path, "iterable"),
        depth + 1,
    )?;
    let body = parse_program_steps_field(object, "body", true, path, depth)?;
    Ok(ProgramStep::For {
        var: var.to_string(),
        iterable,
        body,
    })
}

#[inline(never)]
fn parse_while_step(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<ProgramStep, McrabError> {
    check_unknown_fields(object, &["kind", "condition", "body"], path)?;
    let condition = parse_expr(
        require_field(object, "condition", path)?,
        &child_path(path, "condition"),
        depth + 1,
    )?;
    let body = parse_program_steps_field(object, "body", true, path, depth)?;
    Ok(ProgramStep::While { condition, body })
}

#[inline(never)]
fn parse_try_step(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<ProgramStep, McrabError> {
    check_unknown_fields(object, &["kind", "body", "on_error"], path)?;
    let body = parse_program_steps_field(object, "body", true, path, depth)?;
    let on_error = parse_program_steps_field(object, "on_error", true, path, depth)?;
    Ok(ProgramStep::Try { body, on_error })
}

#[inline(never)]
fn parse_return_step(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<ProgramStep, McrabError> {
    check_unknown_fields(object, &["kind", "expr"], path)?;
    let expr = parse_expr(
        require_field(object, "expr", path)?,
        &child_path(path, "expr"),
        depth + 1,
    )?;
    Ok(ProgramStep::Return(expr))
}

#[inline(never)]
fn parse_expr_step(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<ProgramStep, McrabError> {
    check_unknown_fields(object, &["kind", "expr"], path)?;
    let expr = parse_expr(
        require_field(object, "expr", path)?,
        &child_path(path, "expr"),
        depth + 1,
    )?;
    Ok(ProgramStep::Expr(expr))
}

#[inline(never)]
fn parse_program_step(
    value: &JsonValue,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<ProgramStep, McrabError> {
    if depth > MAX_AST_DEPTH {
        return Err(validation(
            path,
            format!("math AST nesting exceeds maximum depth {MAX_AST_DEPTH}"),
        ));
    }
    let object = expect_object(value, path)?;
    let kind_path = child_path(path, "kind");
    let kind = require_field(object, "kind", path)?
        .as_str()
        .ok_or_else(|| validation(kind_path, "expected a string"))?;
    match kind {
        "local_assign" => parse_local_assign_step(object, path, depth),
        "local_destructure" => parse_local_destructure_step(object, path, depth),
        "if" => parse_if_step(object, path, depth),
        "for" => parse_for_step(object, path, depth),
        "while" => parse_while_step(object, path, depth),
        "try" => parse_try_step(object, path, depth),
        "break" => {
            check_unknown_fields(object, &["kind"], path)?;
            Ok(ProgramStep::Break)
        }
        "continue" => {
            check_unknown_fields(object, &["kind"], path)?;
            Ok(ProgramStep::Continue)
        }
        "return" => parse_return_step(object, path, depth),
        "expr" => parse_expr_step(object, path, depth),
        other => Err(unsupported_feature(
            kind_path,
            format!("unknown or reserved program step kind {other:?}"),
        )),
    }
}

#[inline(never)]
fn parse_iteration_bounds_bounds(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<IterationBounds, McrabError> {
    check_unknown_fields(object, &["kind", "lower", "upper"], path)?;
    let lower = parse_expr(
        require_field(object, "lower", path)?,
        &child_path(path, "lower"),
        depth + 1,
    )?;
    let upper = parse_expr(
        require_field(object, "upper", path)?,
        &child_path(path, "upper"),
        depth + 1,
    )?;
    Ok(IterationBounds::Bounds {
        lower: Box::new(lower),
        upper: Box::new(upper),
    })
}

#[inline(never)]
fn parse_iteration_bounds_range(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<IterationBounds, McrabError> {
    check_unknown_fields(object, &["kind", "expr"], path)?;
    let expr = parse_expr(
        require_field(object, "expr", path)?,
        &child_path(path, "expr"),
        depth + 1,
    )?;
    Ok(IterationBounds::Range(Box::new(expr)))
}

#[inline(never)]
fn parse_iteration_bounds(
    value: &JsonValue,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<IterationBounds, McrabError> {
    if depth > MAX_AST_DEPTH {
        return Err(validation(
            path,
            format!("math AST nesting exceeds maximum depth {MAX_AST_DEPTH}"),
        ));
    }
    let object = expect_object(value, path)?;
    let kind_path = child_path(path, "kind");
    let kind = require_field(object, "kind", path)?
        .as_str()
        .ok_or_else(|| validation(kind_path, "expected a string"))?;
    match kind {
        "bounds" => parse_iteration_bounds_bounds(object, path, depth),
        "range" => parse_iteration_bounds_range(object, path, depth),
        other => Err(unsupported_feature(
            kind_path,
            format!("unknown or reserved iteration bounds kind {other:?}"),
        )),
    }
}

#[inline(never)]
fn parse_expr_list(
    object: &JsonObject,
    key: &str,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Vec<Expr>, McrabError> {
    let list_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    let array = value
        .as_array()
        .ok_or_else(|| validation(list_path, "expected an array of expressions"))?;
    let mut items = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        items.push(parse_expr(item, &index_path(&list_path, index), depth + 1)?);
    }
    Ok(items)
}

#[inline(never)]
fn parse_number_expr(object: &JsonObject, path: &JsonPath<'_>) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "value"], path)?;
    let number_path = child_path(path, "value");
    let value = require_field(object, "value", path)?;
    let number = value
        .as_f64()
        .ok_or_else(|| validation(number_path, "expected a JSON number"))?;
    if !number.is_finite() {
        return Err(validation(number_path, "expected a finite number"));
    }
    Ok(Expr::Number(number))
}

#[inline(never)]
fn parse_ident_expr(object: &JsonObject, path: &JsonPath<'_>) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "name"], path)?;
    let name = require_string(object, "name", path)?;
    validate_identifier(name, &child_path(path, "name"))?;
    Ok(Expr::Ident(name.to_string()))
}

#[inline(never)]
fn parse_neg_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "expr"], path)?;
    let expr = parse_expr(
        require_field(object, "expr", path)?,
        &child_path(path, "expr"),
        depth + 1,
    )?;
    Ok(Expr::Neg(Box::new(expr)))
}

#[inline(never)]
fn parse_binary_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "op", "lhs", "rhs"], path)?;
    let op_path = child_path(path, "op");
    let op = match require_string(object, "op", path)? {
        "add" => BinOp::Add,
        "sub" => BinOp::Sub,
        "mul" => BinOp::Mul,
        "div" => BinOp::Div,
        "pow" => BinOp::Pow,
        other => {
            return Err(validation(
                op_path,
                format!("unknown binary operator {other:?}"),
            ));
        }
    };
    let lhs = parse_expr(
        require_field(object, "lhs", path)?,
        &child_path(path, "lhs"),
        depth + 1,
    )?;
    let rhs = parse_expr(
        require_field(object, "rhs", path)?,
        &child_path(path, "rhs"),
        depth + 1,
    )?;
    Ok(Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    })
}

#[inline(never)]
fn parse_bool_expr(object: &JsonObject, path: &JsonPath<'_>) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "value"], path)?;
    let value_path = child_path(path, "value");
    let value = require_field(object, "value", path)?
        .as_bool()
        .ok_or_else(|| validation(value_path, "expected a boolean"))?;
    Ok(Expr::Bool(value))
}

#[inline(never)]
fn parse_string_expr(object: &JsonObject, path: &JsonPath<'_>) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "value"], path)?;
    let value = require_string(object, "value", path)?;
    Ok(Expr::String(value.to_string()))
}

#[inline(never)]
fn parse_affine_quantity_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "value", "unit"], path)?;
    let value_path = child_path(path, "value");
    let value = require_field(object, "value", path)?
        .as_f64()
        .ok_or_else(|| validation(value_path, "expected a JSON number"))?;
    if !value.is_finite() {
        return Err(validation(value_path, "expected a finite number"));
    }
    let unit = require_string(object, "unit", path)?;
    if unit.is_empty() {
        return Err(validation(
            child_path(path, "unit"),
            "expected a non-empty unit symbol",
        ));
    }
    Ok(Expr::AffineQuantity {
        value,
        unit: unit.to_string(),
    })
}

#[inline(never)]
fn parse_not_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "expr"], path)?;
    let expr = parse_expr(
        require_field(object, "expr", path)?,
        &child_path(path, "expr"),
        depth + 1,
    )?;
    Ok(Expr::Not(Box::new(expr)))
}

#[inline(never)]
fn parse_compare_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "op", "lhs", "rhs"], path)?;
    let op_path = child_path(path, "op");
    let op = match require_string(object, "op", path)? {
        "eq" => CompareOp::Eq,
        "ne" => CompareOp::Ne,
        "lt" => CompareOp::Lt,
        "le" => CompareOp::Le,
        "gt" => CompareOp::Gt,
        "ge" => CompareOp::Ge,
        other => {
            return Err(validation(
                op_path,
                format!("unknown comparison operator {other:?}"),
            ));
        }
    };
    let lhs = parse_expr(
        require_field(object, "lhs", path)?,
        &child_path(path, "lhs"),
        depth + 1,
    )?;
    let rhs = parse_expr(
        require_field(object, "rhs", path)?,
        &child_path(path, "rhs"),
        depth + 1,
    )?;
    Ok(Expr::Compare {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    })
}

#[inline(never)]
fn parse_logical_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "op", "lhs", "rhs"], path)?;
    let op_path = child_path(path, "op");
    let op = match require_string(object, "op", path)? {
        "and" => LogicalOp::And,
        "or" => LogicalOp::Or,
        other => {
            return Err(validation(
                op_path,
                format!("unknown logical operator {other:?}"),
            ));
        }
    };
    let lhs = parse_expr(
        require_field(object, "lhs", path)?,
        &child_path(path, "lhs"),
        depth + 1,
    )?;
    let rhs = parse_expr(
        require_field(object, "rhs", path)?,
        &child_path(path, "rhs"),
        depth + 1,
    )?;
    Ok(Expr::Logical {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    })
}

#[inline(never)]
fn parse_vector_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "items"], path)?;
    let items = parse_expr_list(object, "items", path, depth)?;
    Ok(Expr::Vector(items))
}

#[inline(never)]
fn parse_matrix_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "rows", "cols", "data"], path)?;
    let rows_path = child_path(path, "rows");
    let rows = usize::try_from(require_u64(object, "rows", path)?)
        .map_err(|_| validation(rows_path, "row count does not fit in usize"))?;
    let cols_path = child_path(path, "cols");
    let cols = usize::try_from(require_u64(object, "cols", path)?)
        .map_err(|_| validation(cols_path, "column count does not fit in usize"))?;
    if rows == 0 || cols == 0 {
        return Err(validation(
            if rows == 0 { rows_path } else { cols_path },
            "matrix dimensions must be non-zero",
        ));
    }
    let expected = rows
        .checked_mul(cols)
        .ok_or_else(|| validation(child_path(path, "data"), "matrix dimensions overflow"))?;
    let data = parse_expr_list(object, "data", path, depth)?;
    if data.len() != expected {
        return Err(validation(
            child_path(path, "data"),
            format!(
                "matrix data length {} does not match {}x{}",
                data.len(),
                rows,
                cols
            ),
        ));
    }
    Ok(Expr::Matrix { rows, cols, data })
}

#[inline(never)]
fn parse_range_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "start", "next", "end"], path)?;
    let start = parse_expr(
        require_field(object, "start", path)?,
        &child_path(path, "start"),
        depth + 1,
    )?;
    let next = match object.get("next") {
        Some(value) => Some(Box::new(parse_expr(
            value,
            &child_path(path, "next"),
            depth + 1,
        )?)),
        None => None,
    };
    let end = parse_expr(
        require_field(object, "end", path)?,
        &child_path(path, "end"),
        depth + 1,
    )?;
    Ok(Expr::Range {
        start: Box::new(start),
        next,
        end: Box::new(end),
    })
}

#[inline(never)]
fn parse_index_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "target", "indices"], path)?;
    let target = parse_expr(
        require_field(object, "target", path)?,
        &child_path(path, "target"),
        depth + 1,
    )?;
    let indices = parse_expr_list(object, "indices", path, depth)?;
    if indices.is_empty() {
        return Err(validation(
            child_path(path, "indices"),
            "index requires at least one index expression",
        ));
    }
    Ok(Expr::Index {
        target: Box::new(target),
        indices,
    })
}

#[inline(never)]
fn parse_call_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "name", "args"], path)?;
    let name = require_string(object, "name", path)?;
    validate_identifier(name, &child_path(path, "name"))?;
    let args_path = child_path(path, "args");
    let args_value = require_field(object, "args", path)?;
    let args_array = args_value
        .as_array()
        .ok_or_else(|| validation(args_path, "expected an array of expressions"))?;
    let mut args = Vec::with_capacity(args_array.len());
    for (index, arg) in args_array.iter().enumerate() {
        args.push(parse_expr(arg, &index_path(&args_path, index), depth + 1)?);
    }
    Ok(Expr::Call {
        name: name.to_string(),
        args,
    })
}

#[inline(never)]
fn parse_expr(value: &JsonValue, path: &JsonPath<'_>, depth: usize) -> Result<Expr, McrabError> {
    if depth > MAX_AST_DEPTH {
        return Err(validation(
            path,
            format!("math AST nesting exceeds maximum depth {MAX_AST_DEPTH}"),
        ));
    }
    let object = expect_object(value, path)?;
    let kind_path = child_path(path, "kind");
    let kind = require_field(object, "kind", path)?
        .as_str()
        .ok_or_else(|| validation(kind_path, "expected a string"))?;
    match kind {
        "number" => parse_number_expr(object, path),
        "ident" => parse_ident_expr(object, path),
        "neg" => parse_neg_expr(object, path, depth),
        "binary" => parse_binary_expr(object, path, depth),
        "bool" => parse_bool_expr(object, path),
        "string" => parse_string_expr(object, path),
        "affine_quantity" => parse_affine_quantity_expr(object, path),
        "not" => parse_not_expr(object, path, depth),
        "compare" => parse_compare_expr(object, path, depth),
        "logical" => parse_logical_expr(object, path, depth),
        "vector" => parse_vector_expr(object, path, depth),
        "matrix" => parse_matrix_expr(object, path, depth),
        "range" => parse_range_expr(object, path, depth),
        "index" => parse_index_expr(object, path, depth),
        "call" => parse_call_expr(object, path, depth),
        "derivative" | "partial_derivative" | "integral" | "summation" | "product" | "gradient"
        | "limit" | "program" => parse_extended_expr(kind, object, path, depth),
        other => Err(unsupported_feature(
            kind_path,
            format!("unknown or reserved expression kind {other:?}"),
        )),
    }
}

#[inline(never)]
fn parse_derivative_expr(
    is_partial: bool,
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "var", "order", "body"], path)?;
    let var = require_string(object, "var", path)?;
    validate_identifier(var, &child_path(path, "var"))?;
    let order = match object.get("order") {
        Some(value) => Some(Box::new(parse_expr(
            value,
            &child_path(path, "order"),
            depth + 1,
        )?)),
        None => None,
    };
    let body = Box::new(parse_expr(
        require_field(object, "body", path)?,
        &child_path(path, "body"),
        depth + 1,
    )?);
    if is_partial {
        Ok(Expr::PartialDerivative {
            var: var.to_string(),
            order,
            body,
        })
    } else {
        Ok(Expr::Derivative {
            var: var.to_string(),
            order,
            body,
        })
    }
}

#[inline(never)]
fn parse_integral_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(
        object,
        &["kind", "var", "lower", "upper", "body", "algorithm"],
        path,
    )?;
    let var = require_string(object, "var", path)?;
    validate_identifier(var, &child_path(path, "var"))?;
    let lower = Box::new(parse_expr(
        require_field(object, "lower", path)?,
        &child_path(path, "lower"),
        depth + 1,
    )?);
    let upper = Box::new(parse_expr(
        require_field(object, "upper", path)?,
        &child_path(path, "upper"),
        depth + 1,
    )?);
    let body = Box::new(parse_expr(
        require_field(object, "body", path)?,
        &child_path(path, "body"),
        depth + 1,
    )?);
    let algorithm = match object.get("algorithm") {
        None => IntegralAlgorithm::Auto,
        Some(JsonValue::String(token)) => match *token {
            "auto" => IntegralAlgorithm::Auto,
            "adaptive" => IntegralAlgorithm::Adaptive,
            "romberg" => IntegralAlgorithm::Romberg,
            "infinite" => IntegralAlgorithm::Infinite,
            other => {
                return Err(validation(
                    child_path(path, "algorithm"),
                    format!("unknown integral algorithm {other:?}"),
                ));
            }
        },
        Some(_) => {
            return Err(validation(
                child_path(path, "algorithm"),
                "expected a string",
            ));
        }
    };
    Ok(Expr::Integral {
        var: var.to_string(),
        lower,
        upper,
        body,
        algorithm,
    })
}

#[inline(never)]
fn parse_summation_expr(
    is_product: bool,
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "var", "bounds", "body"], path)?;
    let var = require_string(object, "var", path)?;
    validate_identifier(var, &child_path(path, "var"))?;
    let bounds = parse_iteration_bounds(
        require_field(object, "bounds", path)?,
        &child_path(path, "bounds"),
        depth + 1,
    )?;
    let body = Box::new(parse_expr(
        require_field(object, "body", path)?,
        &child_path(path, "body"),
        depth + 1,
    )?);
    if is_product {
        Ok(Expr::Product {
            var: var.to_string(),
            bounds,
            body,
        })
    } else {
        Ok(Expr::Summation {
            var: var.to_string(),
            bounds,
            body,
        })
    }
}

#[inline(never)]
fn parse_gradient_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "vars", "body"], path)?;
    let vars_path = child_path(path, "vars");
    let vars_value = require_field(object, "vars", path)?;
    let vars_array = vars_value
        .as_array()
        .ok_or_else(|| validation(vars_path, "expected an array of variable names"))?;
    let mut vars = Vec::with_capacity(vars_array.len());
    for (index, item) in vars_array.iter().enumerate() {
        let var_path = index_path(&vars_path, index);
        let var = item
            .as_str()
            .ok_or_else(|| validation(var_path, "expected a variable name string"))?;
        validate_identifier(var, &var_path)?;
        vars.push(var.to_string());
    }
    if vars.is_empty() {
        return Err(validation(
            vars_path,
            "gradient requires at least one variable",
        ));
    }
    let body = Box::new(parse_expr(
        require_field(object, "body", path)?,
        &child_path(path, "body"),
        depth + 1,
    )?);
    Ok(Expr::Gradient { vars, body })
}

#[inline(never)]
fn parse_limit_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(
        object,
        &["kind", "var", "target", "direction", "body"],
        path,
    )?;
    let var = require_string(object, "var", path)?;
    validate_identifier(var, &child_path(path, "var"))?;
    let target = Box::new(parse_expr(
        require_field(object, "target", path)?,
        &child_path(path, "target"),
        depth + 1,
    )?);
    let direction = match object.get("direction") {
        None => LimitDirection::TwoSided,
        Some(JsonValue::String(token)) => match *token {
            "two_sided" => LimitDirection::TwoSided,
            "left" => LimitDirection::Left,
            "right" => LimitDirection::Right,
            other => {
                return Err(validation(
                    child_path(path, "direction"),
                    format!("unknown limit direction {other:?}"),
                ));
            }
        },
        Some(_) => {
            return Err(validation(
                child_path(path, "direction"),
                "expected a string",
            ));
        }
    };
    let body = Box::new(parse_expr(
        require_field(object, "body", path)?,
        &child_path(path, "body"),
        depth + 1,
    )?);
    Ok(Expr::Limit {
        var: var.to_string(),
        target,
        direction,
        body,
    })
}

#[inline(never)]
fn parse_program_expr(
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    check_unknown_fields(object, &["kind", "steps"], path)?;
    let steps = parse_program_steps_field(object, "steps", true, path, depth)?;
    Ok(Expr::Program(steps))
}

#[inline(never)]
fn parse_extended_expr(
    kind: &str,
    object: &JsonObject,
    path: &JsonPath<'_>,
    depth: usize,
) -> Result<Expr, McrabError> {
    match kind {
        "derivative" => parse_derivative_expr(false, object, path, depth),
        "partial_derivative" => parse_derivative_expr(true, object, path, depth),
        "integral" => parse_integral_expr(object, path, depth),
        "summation" => parse_summation_expr(false, object, path, depth),
        "product" => parse_summation_expr(true, object, path, depth),
        "gradient" => parse_gradient_expr(object, path, depth),
        "limit" => parse_limit_expr(object, path, depth),
        "program" => parse_program_expr(object, path, depth),
        _ => Err(unsupported_feature(
            child_path(path, "kind"),
            format!("unknown or reserved expression kind {kind:?}"),
        )),
    }
}

// ---------------------------------------------------------------------------
// Canonical serialization
// ---------------------------------------------------------------------------

fn validate_worksheet(worksheet: &Worksheet) -> Result<(), McrabError> {
    if worksheet.pages.is_empty() {
        return Err(validation("pages", "must contain at least one page"));
    }
    for (index, page) in worksheet.pages.iter().enumerate() {
        let path = index_path(&JsonPath::Root("pages"), index);
        validate_positive_f32(
            page.width,
            &child_path(&path, "width"),
            Some(MAX_PAGE_DIMENSION_PT),
        )?;
        validate_positive_f32(
            page.height,
            &child_path(&path, "height"),
            Some(MAX_PAGE_DIMENSION_PT),
        )?;
    }
    if !(1..=15).contains(&worksheet.settings.precision) {
        return Err(validation(
            "settings.precision",
            format!(
                "precision {} is outside 1..=15",
                worksheet.settings.precision
            ),
        ));
    }
    validate_parsed_settings(
        &worksheet.calculation,
        &JsonPath::Root("settings.calculation"),
        CalculationSettings::validate,
    )?;
    validate_parsed_settings(
        &worksheet.result_format,
        &JsonPath::Root("settings.result_format"),
        ResultFormat::validate,
    )?;
    if worksheet.regions.len() > MAX_REGIONS {
        return Err(validation(
            "regions",
            format!(
                "region count {} exceeds maximum {MAX_REGIONS}",
                worksheet.regions.len()
            ),
        ));
    }
    validate_header_footer(&worksheet.header_footer)?;
    let mut seen = BTreeSet::new();
    let mut total = 0usize;
    for (index, region) in worksheet.regions.iter().enumerate() {
        let path = index_path(&JsonPath::Root("regions"), index);
        let page = worksheet.region_pages.get(&region.id).copied().unwrap_or(0);
        if page >= worksheet.pages.len() {
            return Err(validation(
                child_path(&path, "page"),
                format!(
                    "page index {page} out of range for {} page(s)",
                    worksheet.pages.len()
                ),
            ));
        }
        for id in region.ids() {
            let Some(size) = worksheet.region_sizes.get(&id) else {
                continue;
            };
            let size_path = child_path(&path, "size");
            validate_positive_f32(size.width, &child_path(&size_path, "width"), None)?;
            validate_positive_f32(size.height, &child_path(&size_path, "height"), None)?;
        }
        validate_region_model(region, &path, &mut seen, &mut total, 1)?;
    }
    validate_metadata(&worksheet.metadata)?;
    Ok(())
}

fn validate_region_model(
    region: &Region,
    path: &JsonPath<'_>,
    seen: &mut BTreeSet<u64>,
    total: &mut usize,
    depth: usize,
) -> Result<(), McrabError> {
    if depth > MAX_CONTAINER_DEPTH {
        return Err(validation(
            path,
            format!("container nesting exceeds maximum depth {MAX_CONTAINER_DEPTH}"),
        ));
    }
    if !seen.insert(region.id) {
        return Err(validation(
            child_path(path, "id"),
            format!("duplicate region id {}", region.id),
        ));
    }
    *total = total
        .checked_add(1)
        .ok_or_else(|| validation("regions", "region count overflow"))?;
    if *total > MAX_REGIONS {
        return Err(validation(
            "regions",
            format!("region count exceeds maximum {MAX_REGIONS}"),
        ));
    }
    if !region.pos.x.is_finite() {
        return Err(validation(
            child_path(&child_path(path, "position"), "x"),
            "expected a finite number",
        ));
    }
    if !region.pos.y.is_finite() {
        return Err(validation(
            child_path(&child_path(path, "position"), "y"),
            "expected a finite number",
        ));
    }
    if let Some(display_unit) = &region.display_unit
        && display_unit.trim().is_empty()
    {
        return Err(validation(
            child_path(path, "display_unit"),
            "expected a non-empty unit symbol",
        ));
    }
    if let Some(result_format) = &region.result_format {
        validate_parsed_settings(
            result_format,
            &child_path(path, "result_format"),
            ResultFormatOverride::validate,
        )?;
    }
    match &region.kind {
        RegionKind::Math(_) | RegionKind::Text(_) => {}
        RegionKind::RichText(document) => {
            let rich_text_path = child_path(path, "rich_text");
            validate_rich_text_document(document, &rich_text_path)?;
            let paragraphs_path = child_path(&rich_text_path, "paragraphs");
            for (paragraph_index, paragraph) in document.paragraphs.iter().enumerate() {
                let paragraph_path = index_path(&paragraphs_path, paragraph_index);
                let inlines_path = child_path(&paragraph_path, "inlines");
                for (inline_index, inline) in paragraph.inlines.iter().enumerate() {
                    if let InlineNode::EmbeddedMath { id, .. } = inline
                        && !seen.insert(*id)
                    {
                        let inline_path = index_path(&inlines_path, inline_index);
                        return Err(validation(
                            child_path(&inline_path, "id"),
                            format!("duplicate embedded math id {id}"),
                        ));
                    }
                }
            }
        }
        RegionKind::Image(image) => validate_image_content(image, path)?,
        RegionKind::Table(table) => validate_table_data(table, path)?,
        RegionKind::Area(area) => {
            validate_area_data(area, path)?;
            let children_path = child_path(path, "children");
            for (index, child) in area.children.iter().enumerate() {
                validate_region_model(
                    child,
                    &index_path(&children_path, index),
                    seen,
                    total,
                    depth + 1,
                )?;
            }
        }
        RegionKind::SolveBlock(block) => {
            validate_solve_block_data(block, path)?;
            let children_path = child_path(path, "children");
            for (index, child) in block.children.iter().enumerate() {
                validate_region_model(
                    &child.region,
                    &child_path(&index_path(&children_path, index), "region"),
                    seen,
                    total,
                    depth + 1,
                )?;
            }
        }
        RegionKind::Include(include) => {
            validate_include_data(&include.path, &child_path(path, "path"))?;
            if let Some(copy) = &include.copy {
                validate_include_copy(copy, &child_path(path, "copy"))?;
            }
        }
        RegionKind::Control(control) => {
            validate_control_region(control, &child_path(path, "control"))?;
        }
        RegionKind::Plot(plot) => validate_plot_region(plot, path)?,
    }
    Ok(())
}

fn validate_positive_f32(
    value: f32,
    path: &JsonPath<'_>,
    max: Option<f32>,
) -> Result<(), McrabError> {
    if !value.is_finite() || value <= 0.0 {
        return Err(validation(path, "expected a finite positive number"));
    }
    if let Some(limit) = max
        && value > limit
    {
        return Err(validation(path, format!("value exceeds maximum {limit}")));
    }
    Ok(())
}

fn validate_metadata(metadata: &Metadata) -> Result<(), McrabError> {
    let len = serde_json::to_vec(metadata)
        .map_err(|error| validation("metadata", format!("cannot encode metadata: {error}")))?
        .len();
    if len > MAX_METADATA_BYTES {
        return Err(validation(
            "metadata",
            format!("metadata is {len} bytes, exceeding maximum {MAX_METADATA_BYTES} bytes"),
        ));
    }
    if !metadata.is_empty() {
        check_json_depth(2, &JsonPath::Root("metadata"))?;
        for (key, value) in metadata {
            validate_metadata_value(value, 3, &child_path(&JsonPath::Root("metadata"), key))?;
        }
    }
    Ok(())
}

fn validate_metadata_value(
    value: &Value,
    depth: usize,
    path: &JsonPath<'_>,
) -> Result<(), McrabError> {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(()),
        Value::Number(number) => {
            if let Some(float) = number.as_f64()
                && !float.is_finite()
            {
                return Err(validation(path, "expected a finite JSON number"));
            }
            Ok(())
        }
        Value::Array(values) => {
            check_json_depth(depth, path)?;
            for (index, value) in values.iter().enumerate() {
                validate_metadata_value(value, depth + 1, &index_path(path, index))?;
            }
            Ok(())
        }
        Value::Object(map) => {
            check_json_depth(depth, path)?;
            for (key, value) in map {
                validate_metadata_value(value, depth + 1, &child_path(path, key))?;
            }
            Ok(())
        }
    }
}

struct CanonicalWriter {
    out: String,
    /// Explicit sizes by region id.
    sizes: BTreeMap<u64, Size>,
}

impl CanonicalWriter {
    fn push_indent(&mut self, level: usize) {
        for _ in 0..level {
            self.out.push_str("  ");
        }
    }

    fn push_json_string(&mut self, value: &str, path: &JsonPath<'_>) -> Result<(), McrabError> {
        let encoded = serde_json::to_string(value)
            .map_err(|error| validation(path, format!("cannot encode string: {error}")))?;
        self.out.push_str(&encoded);
        Ok(())
    }

    fn push_f32(&mut self, value: f32, path: &JsonPath<'_>) -> Result<(), McrabError> {
        if !value.is_finite() {
            return Err(validation(path, "expected a finite number"));
        }
        let normalized = if value == 0.0 { 0.0 } else { value };
        let encoded = serde_json::to_string(&normalized)
            .map_err(|error| validation(path, format!("cannot encode number: {error}")))?;
        self.out.push_str(&encoded);
        Ok(())
    }

    fn push_f64(&mut self, value: f64, path: &JsonPath<'_>) -> Result<(), McrabError> {
        if !value.is_finite() {
            return Err(validation(path, "expected a finite number"));
        }
        let normalized = if value == 0.0 { 0.0 } else { value };
        let encoded = serde_json::to_string(&normalized)
            .map_err(|error| validation(path, format!("cannot encode number: {error}")))?;
        self.out.push_str(&encoded);
        Ok(())
    }

    fn write_worksheet(&mut self, worksheet: &Worksheet) -> Result<(), McrabError> {
        self.out.push_str("{\n");
        self.push_indent(1);
        self.out.push_str("\"format\": ");
        self.push_json_string(FORMAT_NAME, &JsonPath::Root("format"))?;
        self.out.push_str(",\n");
        self.push_indent(1);
        self.out.push_str("\"version\": ");
        self.out.push_str(&FORMAT_VERSION.to_string());
        self.out.push_str(",\n");
        self.push_indent(1);
        self.out.push_str("\"title\": ");
        self.push_json_string(&worksheet.title, &JsonPath::Root("title"))?;
        self.out.push_str(",\n");
        self.push_indent(1);
        self.out.push_str("\"pages\": [");
        if !worksheet.pages.is_empty() {
            self.out.push('\n');
            for (index, page) in worksheet.pages.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(",\n");
                }
                self.push_indent(2);
                self.out.push_str("{\n");
                self.push_indent(3);
                self.out.push_str("\"width\": ");
                self.push_f32(
                    page.width,
                    &child_path(&index_path(&JsonPath::Root("pages"), index), "width"),
                )?;
                self.out.push_str(",\n");
                self.push_indent(3);
                self.out.push_str("\"height\": ");
                self.push_f32(
                    page.height,
                    &child_path(&index_path(&JsonPath::Root("pages"), index), "height"),
                )?;
                self.out.push('\n');
                self.push_indent(2);
                self.out.push('}');
            }
            self.out.push('\n');
            self.push_indent(1);
        }
        self.out.push_str("],\n");

        self.push_indent(1);
        self.out.push_str("\"regions\": [");
        let mut ordered: Vec<&Region> = worksheet.regions.iter().collect();
        ordered.sort_by_key(|region| region.id);
        if !ordered.is_empty() {
            self.out.push('\n');
            for (index, region) in ordered.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(",\n");
                }
                let page = worksheet.region_pages.get(&region.id).copied().unwrap_or(0);
                self.write_region(
                    region,
                    Some(page),
                    2,
                    3,
                    &index_path(&JsonPath::Root("regions"), index),
                )?;
            }
            self.out.push('\n');
            self.push_indent(1);
        }
        self.out.push_str("],\n");

        self.push_indent(1);
        self.out.push_str("\"settings\": {\n");
        self.push_indent(2);
        self.out.push_str("\"unit_system\": ");
        let unit_system = match worksheet.settings.unit_system {
            UnitSystem::Si => "si",
            UnitSystem::Us => "us",
            UnitSystem::Cgs => "cgs",
        };
        self.push_json_string(unit_system, &JsonPath::Root("settings.unit_system"))?;
        self.out.push_str(",\n");
        self.push_indent(2);
        self.out.push_str("\"show_units\": ");
        self.out.push_str(if worksheet.settings.show_units {
            "true"
        } else {
            "false"
        });
        self.out.push_str(",\n");
        self.push_indent(2);
        self.out.push_str("\"precision\": ");
        self.out.push_str(&worksheet.settings.precision.to_string());
        if worksheet.calculation != CalculationSettings::default() {
            self.out.push_str(",\n");
            self.push_indent(2);
            self.out.push_str("\"calculation\": ");
            self.write_calculation_settings(
                &worksheet.calculation,
                2,
                3,
                &JsonPath::Root("settings.calculation"),
            )?;
        }
        if worksheet.result_format != ResultFormat::for_new_worksheets() {
            self.out.push_str(",\n");
            self.push_indent(2);
            self.out.push_str("\"result_format\": ");
            self.write_result_format(
                &worksheet.result_format,
                2,
                3,
                &JsonPath::Root("settings.result_format"),
            )?;
        }
        if worksheet.page_presentation != PagePresentation::default() {
            self.out.push_str(",\n");
            self.push_indent(2);
            self.out.push_str("\"page_presentation\": ");
            self.write_page_presentation(
                worksheet.page_presentation,
                2,
                3,
                &JsonPath::Root("settings.page_presentation"),
            )?;
        }
        if let Some(margins) = &worksheet.page_margins {
            validate_page_margins(margins, &JsonPath::Root("settings.page_margins"))?;
            self.out.push_str(",\n");
            self.push_indent(2);
            self.out.push_str("\"page_margins\": {");
            for (index, (key, value)) in [
                ("left", margins.left),
                ("top", margins.top),
                ("right", margins.right),
                ("bottom", margins.bottom),
            ]
            .into_iter()
            .enumerate()
            {
                if index > 0 {
                    self.out.push(',');
                }
                self.out.push('\n');
                self.push_indent(3);
                self.push_json_string(key, &JsonPath::Root("settings.page_margins"))?;
                self.out.push_str(": ");
                self.push_f32(value, &JsonPath::Root("settings.page_margins"))?;
            }
            if worksheet.margins_fitted {
                self.out.push_str(",\n");
                self.push_indent(3);
                self.out.push_str("\"fitted\": true");
            }
            self.out.push('\n');
            self.push_indent(2);
            self.out.push('}');
        }
        if !worksheet.text_defaults.is_default() {
            self.out.push_str(",\n");
            self.push_indent(2);
            self.out.push_str("\"text_defaults\": ");
            self.write_text_defaults(
                &worksheet.text_defaults,
                2,
                &JsonPath::Root("settings.text_defaults"),
            )?;
        }
        self.write_text_styles(&worksheet.text_styles)?;
        self.write_math_format(&worksheet.math_format, 2, &JsonPath::Root("settings"))?;
        self.write_spelling(&worksheet.spelling)?;
        self.out.push('\n');
        self.push_indent(1);
        self.out.push('}');

        if worksheet.header_footer != HeaderFooterSet::default() {
            self.out.push_str(",\n");
            self.push_indent(1);
            self.out.push_str("\"header_footer\": ");
            self.write_header_footer(
                &worksheet.header_footer,
                1,
                2,
                &JsonPath::Root("header_footer"),
            )?;
        }

        if !worksheet.metadata.is_empty() {
            self.out.push_str(",\n");
            self.push_indent(1);
            self.out.push_str("\"metadata\": ");
            let metadata = Value::Object(worksheet.metadata.clone());
            self.write_metadata_value(&metadata, 1, 2, &JsonPath::Root("metadata"))?;
        }
        self.out.push_str("\n}");
        Ok(())
    }

    /// Add a `math_format` field to the object at `path` unless it is empty.
    fn write_math_format(
        &mut self,
        format: &MathFormat,
        indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        if format.is_default() {
            return Ok(());
        }
        let path = &child_path(path, "math_format");
        let field_indent = indent + 1;
        self.out.push_str(",\n");
        self.push_indent(indent);
        self.out.push_str("\"math_format\": {\n");
        let mut first = true;
        if let Some(family) = &format.font_family {
            let path = child_path(path, "font_family");
            validate_font_family(family, &path)?;
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"font_family\": ");
            self.push_json_string(family, &path)?;
        }
        if let Some(size) = format.font_size {
            let path = child_path(path, "font_size");
            validate_positive_f32(size, &path, Some(MAX_FONT_SIZE_PT))?;
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"font_size\": ");
            self.push_f32(size, &path)?;
        }
        for (key, value) in [
            ("bold", format.bold),
            ("italic", format.italic),
            ("underline", format.underline),
        ] {
            if let Some(value) = value {
                self.separate_field(&mut first, field_indent);
                self.push_json_string(key, path)?;
                self.out.push_str(": ");
                self.push_bool(value);
            }
        }
        for (key, value) in [("color", &format.color), ("highlight", &format.highlight)] {
            if let Some(color) = value {
                let path = child_path(path, key);
                validate_hex_color(color, &path)?;
                self.separate_field(&mut first, field_indent);
                self.push_json_string(key, &path)?;
                self.out.push_str(": ");
                self.push_json_string(color, &path)?;
            }
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_text_defaults(
        &mut self,
        defaults: &TextDefaults,
        indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        let mut first = true;
        if !defaults.style.is_default() {
            let style_path = child_path(path, "style");
            validate_text_run_style(&defaults.style, &style_path)?;
            self.push_indent(field_indent);
            self.out.push_str("\"style\": ");
            self.write_text_run_style(&defaults.style, field_indent, 4, &style_path)?;
            first = false;
        }
        if let Some(background) = &defaults.background {
            let background_path = child_path(path, "background");
            validate_hex_color(background, &background_path)?;
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"background\": ");
            self.push_json_string(background, &background_path)?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_spelling(&mut self, settings: &SpellingSettings) -> Result<(), McrabError> {
        if *settings == SpellingSettings::default() {
            return Ok(());
        }
        let path = &JsonPath::Root("settings.spelling");
        validate_spelling(settings, path)?;
        self.out.push_str(",\n");
        self.push_indent(2);
        self.out.push_str("\"spelling\": {\n");
        self.push_indent(3);
        self.out.push_str("\"enabled\": ");
        self.push_bool(settings.enabled);
        if let Some(language) = &settings.language {
            self.out.push_str(",\n");
            self.push_indent(3);
            self.out.push_str("\"language\": ");
            self.push_json_string(language, path)?;
        }
        if !settings.ignored.is_empty() {
            self.out.push_str(",\n");
            self.push_indent(3);
            self.out.push_str("\"ignored\": [");
            for (index, word) in settings.ignored.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(", ");
                }
                self.push_json_string(word, path)?;
            }
            self.out.push(']');
        }
        self.out.push('\n');
        self.push_indent(2);
        self.out.push('}');
        Ok(())
    }

    fn write_text_styles(&mut self, styles: &TextStyles) -> Result<(), McrabError> {
        if styles.own().is_empty() {
            return Ok(());
        }
        let root = &JsonPath::Root("settings.text_styles");
        if styles.own().len() > MAX_TEXT_STYLES {
            return Err(validation(root, "too many text styles"));
        }
        self.out.push_str(",\n");
        self.push_indent(2);
        self.out.push_str("\"text_styles\": [");
        let mut before = TextStyles::default();
        for (index, style) in styles.own().iter().enumerate() {
            let path = &index_path(root, index);
            validate_text_style(style, &before, path)?;
            before.insert(style.clone());
            self.out.push_str(if index == 0 { "\n" } else { ",\n" });
            self.push_indent(3);
            self.out.push_str("{\n");
            self.push_indent(4);
            self.out.push_str("\"name\": ");
            self.push_json_string(&style.name, &child_path(path, "name"))?;
            let paragraph = ParagraphStyle {
                alignment: style.alignment,
                list_kind: style.list_kind,
                indent_level: style.indent_level,
                style_name: style.id,
                left_indent_pt: 0.0,
                text_indent_pt: 0.0,
            };
            if !paragraph.is_default() {
                self.out.push_str(",\n");
                self.push_indent(4);
                self.out.push_str("\"paragraph\": ");
                self.write_paragraph_style(&paragraph, 4, 5, &child_path(path, "paragraph"))?;
            }
            if !style.format.is_default() {
                let path = &child_path(path, "format");
                validate_text_run_style(&style.format, path)?;
                self.out.push_str(",\n");
                self.push_indent(4);
                self.out.push_str("\"format\": ");
                self.write_text_run_style(&style.format, 4, 5, path)?;
            }
            self.out.push('\n');
            self.push_indent(3);
            self.out.push('}');
        }
        self.out.push('\n');
        self.push_indent(2);
        self.out.push(']');
        Ok(())
    }

    fn write_page_presentation(
        &mut self,
        presentation: PagePresentation,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        self.push_indent(field_indent);
        self.out.push_str("\"view_mode\": ");
        self.push_json_string(
            presentation.view_mode.as_str(),
            &child_path(path, "view_mode"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"grid_size\": ");
        self.push_json_string(
            presentation.grid_size.as_str(),
            &child_path(path, "grid_size"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"show_page_frame\": ");
        self.push_bool(presentation.show_page_frame);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"show_hf_grid\": ");
        self.push_bool(presentation.show_hf_grid);
        if !presentation.show_major_grid {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"show_major_grid\": false");
        }
        if let Some(color) = presentation.background_html() {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"background\": ");
            self.push_json_string(&color, &child_path(path, "background"))?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_header_footer(
        &mut self,
        set: &HeaderFooterSet,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        let collections: [(&str, &Vec<HeaderFooterItem>); 4] = [
            ("header", &set.header),
            ("footer", &set.footer),
            ("first_page_header", &set.first_page_header),
            ("first_page_footer", &set.first_page_footer),
        ];
        for (name, items) in collections {
            let items_path = child_path(path, name);
            self.push_indent(field_indent);
            self.push_json_string(name, &items_path)?;
            self.out.push_str(": ");
            if items.is_empty() {
                self.out.push_str("[]");
            } else {
                self.out.push_str("[\n");
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(",\n");
                    }
                    let item_path = index_path(&items_path, index);
                    self.write_header_footer_item(
                        item,
                        field_indent + 1,
                        json_depth + 2,
                        &item_path,
                    )?;
                }
                self.out.push('\n');
                self.push_indent(field_indent);
                self.out.push(']');
            }
            self.out.push_str(",\n");
        }
        self.push_indent(field_indent);
        self.out.push_str("\"different_first_page\": ");
        self.push_bool(set.different_first_page);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"starting_page_number\": ");
        self.out.push_str(&set.starting_page_number.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"total_pages_offset\": ");
        self.out.push_str(&set.total_pages_offset.to_string());
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_header_footer_item(
        &mut self,
        item: &HeaderFooterItem,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        if let Some(position) = item.position {
            self.write_number_pair(
                "position",
                [("x", position.x), ("y", position.y)],
                field_indent,
                path,
            )?;
            self.out.push_str(",\n");
        }
        if let Some(size) = item.size {
            self.write_number_pair(
                "size",
                [("width", size.width), ("height", size.height)],
                field_indent,
                path,
            )?;
            self.out.push_str(",\n");
        }
        match &item.content {
            HeaderFooterContent::Text(text) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"text\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"text\": ");
                self.push_json_string(text, &child_path(path, "text"))?;
                self.out.push('\n');
            }
            HeaderFooterContent::Math(statement) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"math\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"statement\": ");
                self.write_statement(
                    statement,
                    field_indent,
                    json_depth + 1,
                    &child_path(path, "statement"),
                )?;
                self.out.push('\n');
            }
            HeaderFooterContent::Image(image) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"image\",\n");
                self.write_image_content_fields(image, field_indent, json_depth + 1, path)?;
                self.out.push('\n');
            }
            HeaderFooterContent::Field(field) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"field\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"field\": ");
                self.push_json_string(field.as_str(), &child_path(path, "field"))?;
                self.out.push('\n');
            }
            HeaderFooterContent::RichText(rich) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"rich_text\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"alignment\": ");
                self.push_json_string(rich.alignment.as_str(), &child_path(path, "alignment"))?;
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"runs\": ");
                let runs_path = child_path(path, "runs");
                if rich.runs.is_empty() {
                    self.out.push_str("[]\n");
                } else {
                    self.out.push_str("[\n");
                    for (index, run) in rich.runs.iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(",\n");
                        }
                        self.write_header_footer_run(
                            run,
                            field_indent + 1,
                            json_depth + 1,
                            &index_path(&runs_path, index),
                        )?;
                    }
                    self.out.push('\n');
                    self.push_indent(field_indent);
                    self.out.push_str("]\n");
                }
            }
        }
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    /// Write `"name": {"a": .., "b": ..}` without a trailing comma.
    fn write_number_pair(
        &mut self,
        name: &str,
        fields: [(&str, f32); 2],
        indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let pair_path = child_path(path, name);
        self.push_indent(indent);
        self.push_json_string(name, &pair_path)?;
        self.out.push_str(": {\n");
        for (index, (key, value)) in fields.into_iter().enumerate() {
            if index > 0 {
                self.out.push_str(",\n");
            }
            let value_path = child_path(&pair_path, key);
            self.push_indent(indent + 1);
            self.push_json_string(key, &value_path)?;
            self.out.push_str(": ");
            self.push_f32(value, &value_path)?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_header_footer_run(
        &mut self,
        run: &HeaderFooterRun,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        match &run.content {
            HeaderFooterRunContent::Text(text) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"text\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"text\": ");
                self.push_json_string(text, &child_path(path, "text"))?;
                self.out.push_str(",\n");
            }
            HeaderFooterRunContent::Field(field) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"field\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"field\": ");
                self.push_json_string(field.as_str(), &child_path(path, "field"))?;
                self.out.push_str(",\n");
            }
            HeaderFooterRunContent::Math(statement) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"math\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"statement\": ");
                self.write_statement(
                    statement,
                    field_indent,
                    json_depth + 1,
                    &child_path(path, "statement"),
                )?;
                self.out.push_str(",\n");
            }
        }
        self.push_indent(field_indent);
        self.out.push_str("\"style\": ");
        self.write_text_run_style(
            &run.style,
            field_indent,
            json_depth + 1,
            &child_path(path, "style"),
        )?;
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_region(
        &mut self,
        region: &Region,
        page: Option<usize>,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(indent);
        self.write_region_object(region, page, indent, json_depth, path)
    }

    fn write_region_object(
        &mut self,
        region: &Region,
        page: Option<usize>,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        self.out.push_str("{\n");
        let field_indent = indent + 1;
        self.push_indent(field_indent);
        self.out.push_str("\"id\": ");
        self.out.push_str(&region.id.to_string());
        self.out.push_str(",\n");
        if let Some(page) = page {
            self.push_indent(field_indent);
            self.out.push_str("\"page\": ");
            let page_u64 = u64::try_from(page).map_err(|_| {
                validation(child_path(path, "page"), "page index does not fit in u64")
            })?;
            self.out.push_str(&page_u64.to_string());
            self.out.push_str(",\n");
        }
        self.write_number_pair(
            "position",
            [("x", region.pos.x), ("y", region.pos.y)],
            field_indent,
            path,
        )?;
        if let Some(size) = self.sizes.get(&region.id).copied() {
            self.out.push_str(",\n");
            self.write_number_pair(
                "size",
                [("width", size.width), ("height", size.height)],
                field_indent,
                path,
            )?;
        }
        if region.disable_calc {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"disable_calc\": true");
        }
        let effective_show_border = match &region.kind {
            RegionKind::Area(area) => region.show_border || area.show_border,
            _ => region.show_border,
        };
        if effective_show_border {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"show_border\": true");
        }
        if let Some(tag) = &region.tag {
            let tag_path = child_path(path, "tag");
            validate_tag(tag, &tag_path)?;
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"tag\": ");
            self.push_json_string(tag, &tag_path)?;
        }
        if region.optimize {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"optimize\": true");
        }
        if let Some(display_unit) = &region.display_unit {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"display_unit\": ");
            self.push_json_string(display_unit, &child_path(path, "display_unit"))?;
        }
        if let Some(result_format) = &region.result_format {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"result_format\": ");
            self.write_result_format_override(
                result_format,
                field_indent,
                json_depth + 1,
                &child_path(path, "result_format"),
            )?;
        }
        self.write_math_format(&region.math_format, field_indent, path)?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": ");
        match &region.kind {
            RegionKind::Math(statement) => {
                self.out.push_str("\"math\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"statement\": ");
                self.write_statement(
                    statement,
                    field_indent,
                    json_depth + 1,
                    &child_path(path, "statement"),
                )?;
                self.out.push('\n');
            }
            RegionKind::Text(text) => {
                self.out.push_str("\"text\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"text\": ");
                self.push_json_string(text, &child_path(path, "text"))?;
                self.out.push('\n');
            }
            RegionKind::RichText(document) => {
                self.out.push_str("\"rich_text\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"rich_text\": ");
                self.write_rich_text_document(
                    document,
                    field_indent,
                    json_depth + 1,
                    &child_path(path, "rich_text"),
                )?;
                self.out.push('\n');
            }
            RegionKind::Area(area) => {
                self.out.push_str("\"area\",\n");
                let mut first = true;
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"collapsed\": ");
                self.push_bool(area.collapsed);
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"height\": ");
                self.push_f32(area.height, &child_path(path, "height"))?;
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"locked\": ");
                self.push_bool(area.locked);
                if let Some(hash) = &area.protection_hash {
                    self.separate_field(&mut first, field_indent);
                    self.out.push_str("\"protection_hash\": ");
                    self.push_json_string(hash, &child_path(path, "protection_hash"))?;
                }
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"children\": ");
                let children_path = child_path(path, "children");
                if area.children.is_empty() {
                    self.out.push_str("[]");
                } else {
                    self.out.push_str("[\n");
                    for (index, child) in area.children.iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(",\n");
                        }
                        self.write_region(
                            child,
                            None,
                            field_indent + 1,
                            json_depth + 2,
                            &index_path(&children_path, index),
                        )?;
                    }
                    self.out.push('\n');
                    self.push_indent(field_indent);
                    self.out.push(']');
                }
                self.out.push('\n');
            }
            RegionKind::Image(image) => {
                self.out.push_str("\"image\",\n");
                self.write_image_content_fields(image, field_indent, json_depth + 1, path)?;
                self.out.push('\n');
            }
            RegionKind::Table(table) => {
                self.out.push_str("\"table\",\n");
                let mut first = true;
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"columns\": ");
                let columns_path = child_path(path, "columns");
                if table.columns.is_empty() {
                    self.out.push_str("[]");
                } else {
                    self.out.push_str("[\n");
                    for (index, column) in table.columns.iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(",\n");
                        }
                        let column_path = index_path(&columns_path, index);
                        self.push_indent(field_indent + 1);
                        self.out.push_str("{\n");
                        self.push_indent(field_indent + 2);
                        self.out.push_str("\"name\": ");
                        self.push_json_string(&column.name, &child_path(&column_path, "name"))?;
                        if let Some(unit) = &column.unit {
                            self.out.push_str(",\n");
                            self.push_indent(field_indent + 2);
                            self.out.push_str("\"unit\": ");
                            self.push_json_string(unit, &child_path(&column_path, "unit"))?;
                        }
                        self.out.push('\n');
                        self.push_indent(field_indent + 1);
                        self.out.push('}');
                    }
                    self.out.push('\n');
                    self.push_indent(field_indent);
                    self.out.push(']');
                }
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"rows\": ");
                let rows_path = child_path(path, "rows");
                if table.rows.is_empty() {
                    self.out.push_str("[]");
                } else {
                    self.out.push_str("[\n");
                    for (row_index, row) in table.rows.iter().enumerate() {
                        if row_index > 0 {
                            self.out.push_str(",\n");
                        }
                        let row_path = index_path(&rows_path, row_index);
                        self.push_indent(field_indent + 1);
                        self.out.push('[');
                        for (column_index, value) in row.iter().enumerate() {
                            if column_index > 0 {
                                self.out.push_str(", ");
                            }
                            self.push_f64(*value, &index_path(&row_path, column_index))?;
                        }
                        self.out.push(']');
                    }
                    self.out.push('\n');
                    self.push_indent(field_indent);
                    self.out.push(']');
                }
                self.out.push('\n');
            }
            RegionKind::SolveBlock(block) => {
                self.out.push_str("\"solve_block\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"children\": ");
                let children_path = child_path(path, "children");
                if block.children.is_empty() {
                    self.out.push_str("[]\n");
                } else {
                    self.out.push_str("[\n");
                    for (index, child) in block.children.iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(",\n");
                        }
                        let child_path_value = index_path(&children_path, index);
                        let entry_indent = field_indent + 1;
                        let entry_field_indent = entry_indent + 1;
                        self.push_indent(entry_indent);
                        self.out.push_str("{\n");
                        self.push_indent(entry_field_indent);
                        self.out.push_str("\"role\": ");
                        self.push_json_string(
                            child.role.as_str(),
                            &child_path(&child_path_value, "role"),
                        )?;
                        self.out.push_str(",\n");
                        self.push_indent(entry_field_indent);
                        self.out.push_str("\"region\": ");
                        let region_path = child_path(&child_path_value, "region");
                        self.write_region_object(
                            &child.region,
                            None,
                            entry_field_indent,
                            json_depth + 3,
                            &region_path,
                        )?;
                        self.out.push('\n');
                        self.push_indent(entry_indent);
                        self.out.push('}');
                    }
                    self.out.push('\n');
                    self.push_indent(field_indent);
                    self.out.push_str("]\n");
                }
            }
            RegionKind::Include(include) => {
                self.out.push_str("\"include\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"path\": ");
                self.push_json_string(&include.path, &child_path(path, "path"))?;
                if let Some(copy) = &include.copy {
                    self.out.push_str(",\n");
                    self.write_include_copy(copy, field_indent, json_depth, path)?;
                }
                self.out.push('\n');
            }
            RegionKind::Control(control) => {
                self.out.push_str("\"control\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"control\": ");
                self.write_control_region(
                    control,
                    field_indent,
                    json_depth + 1,
                    &child_path(path, "control"),
                )?;
                self.out.push('\n');
            }
            RegionKind::Plot(plot) => {
                self.out.push_str("\"plot\",\n");
                self.write_plot_region_fields(plot, field_indent, json_depth + 1, path)?;
                self.out.push('\n');
            }
        }
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_rich_text_document(
        &mut self,
        document: &RichTextDocument,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        if let Some(background) = &document.background {
            self.push_indent(field_indent);
            self.out.push_str("\"background\": ");
            self.push_json_string(background, &child_path(path, "background"))?;
            self.out.push_str(",\n");
        }
        self.push_indent(field_indent);
        self.out.push_str("\"paragraphs\": ");
        let paragraphs_path = child_path(path, "paragraphs");
        if document.paragraphs.is_empty() {
            self.out.push_str("[]");
        } else {
            self.out.push_str("[\n");
            for (index, paragraph) in document.paragraphs.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(",\n");
                }
                let paragraph_path = index_path(&paragraphs_path, index);
                self.push_indent(field_indent + 1);
                self.write_paragraph(paragraph, field_indent + 1, json_depth + 2, &paragraph_path)?;
            }
            self.out.push('\n');
            self.push_indent(field_indent);
            self.out.push(']');
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_paragraph(
        &mut self,
        paragraph: &Paragraph,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        let mut first = true;
        if !paragraph.style.is_default() {
            self.push_indent(field_indent);
            self.out.push_str("\"style\": ");
            self.write_paragraph_style(
                &paragraph.style,
                field_indent,
                json_depth + 1,
                &child_path(path, "style"),
            )?;
            first = false;
        }
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"inlines\": ");
        let inlines_path = child_path(path, "inlines");
        if paragraph.inlines.is_empty() {
            self.out.push_str("[]");
        } else {
            self.out.push_str("[\n");
            for (index, inline) in paragraph.inlines.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(",\n");
                }
                let inline_path = index_path(&inlines_path, index);
                self.push_indent(field_indent + 1);
                self.write_inline(inline, field_indent + 1, json_depth + 2, &inline_path)?;
            }
            self.out.push('\n');
            self.push_indent(field_indent);
            self.out.push(']');
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_paragraph_style(
        &mut self,
        style: &ParagraphStyle,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        let mut first = true;
        if style.alignment != TextAlignment::Left {
            self.push_indent(field_indent);
            self.out.push_str("\"alignment\": ");
            self.push_json_string(style.alignment.as_str(), &child_path(path, "alignment"))?;
            first = false;
        }
        if style.list_kind != ListKind::None {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"list_kind\": ");
            self.push_json_string(style.list_kind.as_str(), &child_path(path, "list_kind"))?;
        }
        if style.indent_level != 0 {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"indent_level\": ");
            self.out.push_str(&style.indent_level.to_string());
        }
        if style.style_name != NamedTextStyle::Normal {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"style_name\": ");
            self.push_json_string(&style.style_name.token(), &child_path(path, "style_name"))?;
        }
        if style.left_indent_pt != 0.0 {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"left_indent_pt\": ");
            self.push_f32(style.left_indent_pt, &child_path(path, "left_indent_pt"))?;
        }
        if style.text_indent_pt != 0.0 {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"text_indent_pt\": ");
            self.push_f32(style.text_indent_pt, &child_path(path, "text_indent_pt"))?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_inline(
        &mut self,
        inline: &InlineNode,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        match inline {
            InlineNode::Run { text, style } => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"run\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"text\": ");
                self.push_json_string(text, &child_path(path, "text"))?;
                if !style.is_default() {
                    self.out.push_str(",\n");
                    self.push_indent(field_indent);
                    self.out.push_str("\"style\": ");
                    self.write_text_run_style(
                        style,
                        field_indent,
                        json_depth + 1,
                        &child_path(path, "style"),
                    )?;
                }
                self.out.push('\n');
            }
            InlineNode::Hyperlink { url, runs } => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"hyperlink\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"url\": ");
                self.push_json_string(url, &child_path(path, "url"))?;
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"runs\": ");
                let runs_path = child_path(path, "runs");
                if runs.is_empty() {
                    self.out.push_str("[]\n");
                } else {
                    self.out.push_str("[\n");
                    for (index, run) in runs.iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(",\n");
                        }
                        let run_path = index_path(&runs_path, index);
                        self.push_indent(field_indent + 1);
                        self.write_text_run(run, field_indent + 1, json_depth + 2, &run_path)?;
                    }
                    self.out.push('\n');
                    self.push_indent(field_indent);
                    self.out.push_str("]\n");
                }
            }
            InlineNode::EmbeddedMath {
                id,
                statement,
                display_only,
            } => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"embedded_math\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"id\": ");
                self.out.push_str(&id.to_string());
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"statement\": ");
                self.write_statement(
                    statement,
                    field_indent,
                    json_depth + 1,
                    &child_path(path, "statement"),
                )?;
                if *display_only {
                    self.out.push_str(",\n");
                    self.push_indent(field_indent);
                    self.out.push_str("\"display_only\": true");
                }
                self.out.push('\n');
            }
        }
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_text_run(
        &mut self,
        run: &TextRun,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        self.push_indent(field_indent);
        self.out.push_str("\"text\": ");
        self.push_json_string(&run.text, &child_path(path, "text"))?;
        if !run.style.is_default() {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"style\": ");
            self.write_text_run_style(
                &run.style,
                field_indent,
                json_depth + 1,
                &child_path(path, "style"),
            )?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_text_run_style(
        &mut self,
        style: &TextRunStyle,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        let mut first = true;
        if let Some(family) = &style.font_family {
            self.push_indent(field_indent);
            self.out.push_str("\"font_family\": ");
            self.push_json_string(family, &child_path(path, "font_family"))?;
            first = false;
        }
        if let Some(size) = style.font_size {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"font_size\": ");
            self.push_f32(size, &child_path(path, "font_size"))?;
        }
        if style.bold {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"bold\": true");
        }
        if style.italic {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"italic\": true");
        }
        if style.underline {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"underline\": true");
        }
        if style.strikethrough {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"strikethrough\": true");
        }
        if style.script != TextScript::Normal {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"script\": ");
            self.push_json_string(style.script.as_str(), &child_path(path, "script"))?;
        }
        if let Some(color) = &style.color {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"color\": ");
            self.push_json_string(color, &child_path(path, "color"))?;
        }
        if let Some(highlight) = &style.highlight {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"highlight\": ");
            self.push_json_string(highlight, &child_path(path, "highlight"))?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_plot_string_field(
        &mut self,
        first: &mut bool,
        indent: usize,
        key: &str,
        value: &str,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.push_json_string(key, path)?;
        self.out.push_str(": ");
        self.push_json_string(value, path)?;
        Ok(())
    }

    fn write_plot_optional_string_field(
        &mut self,
        first: &mut bool,
        indent: usize,
        key: &str,
        value: Option<&str>,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.push_json_string(key, path)?;
        self.out.push_str(": ");
        match value {
            Some(value) => self.push_json_string(value, path)?,
            None => self.out.push_str("null"),
        }
        Ok(())
    }

    fn write_plot_f64_field(
        &mut self,
        first: &mut bool,
        indent: usize,
        key: &str,
        value: f64,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.push_json_string(key, path)?;
        self.out.push_str(": ");
        self.push_f64(value, path)
    }

    fn write_plot_optional_f64_field(
        &mut self,
        first: &mut bool,
        indent: usize,
        key: &str,
        value: Option<f64>,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.push_json_string(key, path)?;
        self.out.push_str(": ");
        match value {
            Some(value) => self.push_f64(value, path)?,
            None => self.out.push_str("null"),
        }
        Ok(())
    }

    fn write_plot_bool_field(
        &mut self,
        first: &mut bool,
        indent: usize,
        key: &str,
        value: bool,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.push_json_string(key, path)?;
        self.out.push_str(": ");
        self.push_bool(value);
        let _ = path;
        Ok(())
    }

    fn write_plot_usize_field(
        &mut self,
        first: &mut bool,
        indent: usize,
        key: &str,
        value: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.push_json_string(key, path)?;
        self.out.push_str(": ");
        let value_u64 =
            u64::try_from(value).map_err(|_| validation(path, "integer does not fit in u64"))?;
        self.out.push_str(&value_u64.to_string());
        Ok(())
    }

    fn write_plot_color_field(
        &mut self,
        first: &mut bool,
        indent: usize,
        key: &str,
        color: Color,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.push_json_string(key, path)?;
        self.out.push_str(": ");
        self.push_plot_color(color);
        Ok(())
    }

    fn push_plot_color(&mut self, color: Color) {
        self.out.push('[');
        self.out.push_str(&color.r.to_string());
        self.out.push_str(", ");
        self.out.push_str(&color.g.to_string());
        self.out.push_str(", ");
        self.out.push_str(&color.b.to_string());
        self.out.push_str(", ");
        self.out.push_str(&color.a.to_string());
        self.out.push(']');
    }

    fn write_control_region(
        &mut self,
        control: &ControlRegion,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        let mut first = true;
        self.out.push_str("{\n");
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"variable\": ");
        self.push_json_string(&control.variable, &child_path(path, "variable"))?;
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"label\": ");
        self.push_json_string(&control.label, &child_path(path, "label"))?;
        if control.hide_name {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"hide_name\": true");
        }
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"kind\": ");
        self.push_json_string(control.control_kind_name(), &child_path(path, "kind"))?;
        match &control.kind {
            ControlKind::Slider {
                min,
                max,
                step,
                orientation,
                value,
                unit,
            } => {
                for (key, number) in [("min", *min), ("max", *max), ("step", *step)] {
                    self.separate_field(&mut first, field_indent);
                    self.push_json_string(key, &child_path(path, key))?;
                    self.out.push_str(": ");
                    self.push_f64(number, &child_path(path, key))?;
                }
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"orientation\": ");
                self.push_json_string(orientation.as_str(), &child_path(path, "orientation"))?;
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"value\": ");
                self.push_f64(*value, &child_path(path, "value"))?;
                if let Some(unit) = unit {
                    self.separate_field(&mut first, field_indent);
                    self.out.push_str("\"unit\": ");
                    self.push_json_string(unit, &child_path(path, "unit"))?;
                }
            }
            ControlKind::CheckBox {
                checked,
                as_number,
                on,
                off,
                unit,
            } => {
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"checked\": ");
                self.push_bool(*checked);
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"as_number\": ");
                self.push_bool(*as_number);
                for (key, number, usual) in [("on", *on, 1.0), ("off", *off, 0.0)] {
                    if number != usual {
                        self.separate_field(&mut first, field_indent);
                        self.push_json_string(key, &child_path(path, key))?;
                        self.out.push_str(": ");
                        self.push_f64(number, &child_path(path, key))?;
                    }
                }
                if let Some(unit) = unit {
                    self.separate_field(&mut first, field_indent);
                    self.out.push_str("\"unit\": ");
                    self.push_json_string(unit, &child_path(path, "unit"))?;
                }
            }
            ControlKind::Button { pressed } => {
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"pressed\": ");
                self.push_bool(*pressed);
            }
            ControlKind::Choice {
                style,
                columns,
                rows,
                selected,
            } => {
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"selected\": ");
                self.out.push_str(&selected.to_string());
                // One plain column has the short form: a value beside each label.
                let plain = matches!(columns.as_slice(), [column] if column.title.is_empty())
                    && rows.iter().all(|row| matches!(row.values[..], [Some(_)]));
                if !plain {
                    self.separate_field(&mut first, field_indent);
                    self.out.push_str("\"columns\": [\n");
                    let columns_path = child_path(path, "columns");
                    for (index, column) in columns.iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(",\n");
                        }
                        let column_path = index_path(&columns_path, index);
                        self.push_indent(field_indent + 1);
                        self.out.push_str("{ \"title\": ");
                        self.push_json_string(&column.title, &child_path(&column_path, "title"))?;
                        if let Some(unit) = &column.unit {
                            self.out.push_str(", \"unit\": ");
                            self.push_json_string(unit, &child_path(&column_path, "unit"))?;
                        }
                        self.out.push_str(" }");
                    }
                    self.out.push('\n');
                    self.push_indent(field_indent);
                    self.out.push(']');
                }
                let key = match style {
                    ChoiceStyle::Radio => "options",
                    ChoiceStyle::DropDown | ChoiceStyle::List => "rows",
                };
                self.separate_field(&mut first, field_indent);
                self.push_json_string(key, &child_path(path, key))?;
                self.out.push_str(": [\n");
                let rows_path = child_path(path, key);
                for (index, row) in rows.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(",\n");
                    }
                    let row_path = index_path(&rows_path, index);
                    self.push_indent(field_indent + 1);
                    if let ([column], [Some(value)], true) =
                        (columns.as_slice(), row.values.as_slice(), plain)
                    {
                        self.write_control_named_row(
                            &row.label,
                            *value,
                            column.unit.as_deref(),
                            field_indent + 1,
                            &row_path,
                        )?;
                        continue;
                    }
                    self.out.push_str("{ \"label\": ");
                    self.push_json_string(&row.label, &child_path(&row_path, "label"))?;
                    self.out.push_str(", \"values\": [");
                    for (index, value) in row.values.iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(", ");
                        }
                        match value {
                            Some(value) => {
                                self.push_f64(*value, &child_path(&row_path, "values"))?
                            }
                            None => self.out.push_str("null"),
                        }
                    }
                    self.out.push_str("] }");
                }
                self.out.push('\n');
                self.push_indent(field_indent);
                self.out.push(']');
            }
            ControlKind::TextBox {
                text,
                as_text,
                unit,
            } => {
                self.separate_field(&mut first, field_indent);
                self.out.push_str("\"text\": ");
                self.push_json_string(text, &child_path(path, "text"))?;
                if *as_text {
                    self.separate_field(&mut first, field_indent);
                    self.out.push_str("\"as_text\": true");
                }
                if let Some(unit) = unit {
                    self.separate_field(&mut first, field_indent);
                    self.out.push_str("\"unit\": ");
                    self.push_json_string(unit, &child_path(path, "unit"))?;
                }
            }
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_control_named_row(
        &mut self,
        label: &str,
        value: f64,
        unit: Option<&str>,
        indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let field_indent = indent + 1;
        let mut first = true;
        self.out.push_str("{\n");
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"label\": ");
        self.push_json_string(label, &child_path(path, "label"))?;
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"value\": ");
        self.push_f64(value, &child_path(path, "value"))?;
        if let Some(unit) = unit {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"unit\": ");
            self.push_json_string(unit, &child_path(path, "unit"))?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_plot_region_fields(
        &mut self,
        region: &PlotRegion,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let mut first = true;
        let plot_kind = match region.plot.kind {
            PlotKind::Xy => "xy",
            PlotKind::Polar => "polar",
            PlotKind::Contour => "contour",
            PlotKind::Plot3D => "plot3d",
        };
        self.write_plot_string_field(
            &mut first,
            indent,
            "plot_kind",
            plot_kind,
            &child_path(path, "plot_kind"),
        )?;
        self.write_plot_string_field(
            &mut first,
            indent,
            "title",
            &region.plot.title,
            &child_path(path, "title"),
        )?;
        self.write_plot_optional_string_field(
            &mut first,
            indent,
            "x_expression",
            region.x_expression.as_deref(),
            &child_path(path, "x_expression"),
        )?;
        self.write_plot_bool_field(
            &mut first,
            indent,
            "show_axis_expressions",
            region.show_axis_expressions,
            &child_path(path, "show_axis_expressions"),
        )?;
        self.write_plot_bool_field(
            &mut first,
            indent,
            "equal_scale",
            region.equal_scale,
            &child_path(path, "equal_scale"),
        )?;

        let axis_expressions_path = child_path(path, "axis_expressions");
        self.separate_field(&mut first, indent);
        self.out.push_str("\"axis_expressions\": {\n");
        let expression_indent = indent + 1;
        let mut expression_first = true;
        for (key, value) in [
            ("x_min", region.axis_expressions.x_min.as_deref()),
            ("x_max", region.axis_expressions.x_max.as_deref()),
            (
                "x_tick_step",
                region.axis_expressions.x_tick_step.as_deref(),
            ),
            ("y_min", region.axis_expressions.y_min.as_deref()),
            ("y_max", region.axis_expressions.y_max.as_deref()),
            (
                "y_tick_step",
                region.axis_expressions.y_tick_step.as_deref(),
            ),
        ] {
            self.write_plot_optional_string_field(
                &mut expression_first,
                expression_indent,
                key,
                value,
                &child_path(&axis_expressions_path, key),
            )?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');

        self.write_plot_axis_array(
            &mut first,
            indent,
            "x_axes",
            &region.plot.x_axes,
            &child_path(path, "x_axes"),
        )?;
        self.write_plot_axis_array(
            &mut first,
            indent,
            "y_axes",
            &region.plot.y_axes,
            &child_path(path, "y_axes"),
        )?;
        self.write_plot_traces(
            &mut first,
            indent,
            &region.plot.traces,
            &child_path(path, "traces"),
        )?;
        self.write_plot_markers(
            &mut first,
            indent,
            &region.plot.markers,
            &child_path(path, "markers"),
        )?;

        let gridlines_path = child_path(path, "gridlines");
        self.separate_field(&mut first, indent);
        self.out.push_str("\"gridlines\": {\n");
        let grid_indent = indent + 1;
        let mut grid_first = true;
        self.write_plot_bool_field(
            &mut grid_first,
            grid_indent,
            "x",
            region.plot.gridlines.x,
            &child_path(&gridlines_path, "x"),
        )?;
        self.write_plot_bool_field(
            &mut grid_first,
            grid_indent,
            "y",
            region.plot.gridlines.y,
            &child_path(&gridlines_path, "y"),
        )?;
        self.write_plot_color_field(
            &mut grid_first,
            grid_indent,
            "color",
            region.plot.gridlines.color,
            &child_path(&gridlines_path, "color"),
        )?;
        self.write_plot_f64_field(
            &mut grid_first,
            grid_indent,
            "thickness",
            region.plot.gridlines.thickness,
            &child_path(&gridlines_path, "thickness"),
        )?;
        self.write_plot_string_field(
            &mut grid_first,
            grid_indent,
            "line_style",
            region.plot.gridlines.line_style.key(),
            &child_path(&gridlines_path, "line_style"),
        )?;
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');

        let background_path = child_path(path, "background");
        self.separate_field(&mut first, indent);
        self.out.push_str("\"background\": {\n");
        let mut background_first = true;
        let color_path = child_path(&background_path, "color");
        if let Some(color) = region.plot.background.color {
            self.write_plot_color_field(
                &mut background_first,
                indent + 1,
                "color",
                color,
                &color_path,
            )?;
        } else {
            self.separate_field(&mut background_first, indent + 1);
            self.push_json_string("color", &color_path)?;
            self.out.push_str(": null");
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');

        let legend_path = child_path(path, "legend");
        self.separate_field(&mut first, indent);
        self.out.push_str("\"legend\": {\n");
        let legend_indent = indent + 1;
        let mut legend_first = true;
        self.write_plot_bool_field(
            &mut legend_first,
            legend_indent,
            "visible",
            region.plot.legend.visible,
            &child_path(&legend_path, "visible"),
        )?;
        self.write_plot_string_field(
            &mut legend_first,
            legend_indent,
            "position",
            match region.plot.legend.position {
                LegendPosition::Below => "below",
                LegendPosition::TopRight => "top_right",
                LegendPosition::TopLeft => "top_left",
                LegendPosition::BottomRight => "bottom_right",
                LegendPosition::BottomLeft => "bottom_left",
            },
            &child_path(&legend_path, "position"),
        )?;
        self.write_plot_color_field(
            &mut legend_first,
            legend_indent,
            "text_color",
            region.plot.legend.text_color,
            &child_path(&legend_path, "text_color"),
        )?;
        self.separate_field(&mut legend_first, legend_indent);
        self.out.push_str("\"background\": ");
        match region.plot.legend.background {
            Some(color) => self.push_plot_color(color),
            None => self.out.push_str("null"),
        }
        self.write_plot_color_field(
            &mut legend_first,
            legend_indent,
            "border_color",
            region.plot.legend.border_color,
            &child_path(&legend_path, "border_color"),
        )?;
        self.write_plot_f64_field(
            &mut legend_first,
            legend_indent,
            "font_size",
            region.plot.legend.font_size,
            &child_path(&legend_path, "font_size"),
        )?;
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        if let Some(contour) = &region.plot.contour {
            self.write_contour_spec_field(
                &mut first,
                indent,
                contour,
                &child_path(path, "contour"),
            )?;
        }
        if let Some(plot3d) = &region.plot.plot3d {
            self.write_plot3d_spec_field(&mut first, indent, plot3d, &child_path(path, "plot3d"))?;
        }
        Ok(())
    }

    fn write_contour_spec_field(
        &mut self,
        first: &mut bool,
        indent: usize,
        contour: &ContourSpec,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.out.push_str("\"contour\": {\n");
        let field_indent = indent + 1;
        let mut field_first = true;
        self.write_plot_bool_field(
            &mut field_first,
            field_indent,
            "filled",
            contour.filled,
            &child_path(path, "filled"),
        )?;
        self.write_plot_bool_field(
            &mut field_first,
            field_indent,
            "show_labels",
            contour.show_labels,
            &child_path(path, "show_labels"),
        )?;
        self.write_plot_bool_field(
            &mut field_first,
            field_indent,
            "show_colorbar",
            contour.show_colorbar,
            &child_path(path, "show_colorbar"),
        )?;
        self.write_plot_string_field(
            &mut field_first,
            field_indent,
            "colormap",
            contour.colormap.key(),
            &child_path(path, "colormap"),
        )?;
        self.write_plot_color_field(
            &mut field_first,
            field_indent,
            "line_color",
            contour.line_color,
            &child_path(path, "line_color"),
        )?;
        self.write_plot_string_field(
            &mut field_first,
            field_indent,
            "line_style",
            contour.line_style.key(),
            &child_path(path, "line_style"),
        )?;
        self.write_plot_f64_field(
            &mut field_first,
            field_indent,
            "line_thickness",
            contour.line_thickness,
            &child_path(path, "line_thickness"),
        )?;
        self.write_plot_usize_field(
            &mut field_first,
            field_indent,
            "grid_resolution",
            contour.grid_resolution,
            &child_path(path, "grid_resolution"),
        )?;
        let levels_path = child_path(path, "levels");
        self.separate_field(&mut field_first, field_indent);
        self.out.push_str("\"levels\": ");
        match &contour.levels {
            ContourLevels::Auto { count } => {
                self.out.push_str("{\"mode\": \"auto\", \"count\": ");
                self.out.push_str(&count.to_string());
                self.out.push('}');
            }
            ContourLevels::Explicit(levels) => {
                self.out.push_str("{\"mode\": \"explicit\", \"values\": [");
                for (index, value) in levels.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    self.push_f64(*value, &child_path(&levels_path, "values"))?;
                }
                self.out.push_str("]}");
            }
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_plot3d_spec_field(
        &mut self,
        first: &mut bool,
        indent: usize,
        plot3d: &Plot3DSpec,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.out.push_str("\"plot3d\": {\n");
        let field_indent = indent + 1;
        let mut field_first = true;
        self.write_plot_bool_field(
            &mut field_first,
            field_indent,
            "wireframe",
            plot3d.wireframe,
            &child_path(path, "wireframe"),
        )?;
        self.write_plot_bool_field(
            &mut field_first,
            field_indent,
            "surface_fill",
            plot3d.surface_fill,
            &child_path(path, "surface_fill"),
        )?;
        self.write_plot_bool_field(
            &mut field_first,
            field_indent,
            "use_colormap",
            plot3d.use_colormap,
            &child_path(path, "use_colormap"),
        )?;
        self.write_plot_string_field(
            &mut field_first,
            field_indent,
            "colormap",
            plot3d.colormap.key(),
            &child_path(path, "colormap"),
        )?;
        self.write_plot_string_field(
            &mut field_first,
            field_indent,
            "projection",
            plot3d.projection.key(),
            &child_path(path, "projection"),
        )?;
        self.write_plot_f64_field(
            &mut field_first,
            field_indent,
            "yaw_deg",
            plot3d.yaw_deg,
            &child_path(path, "yaw_deg"),
        )?;
        self.write_plot_f64_field(
            &mut field_first,
            field_indent,
            "pitch_deg",
            plot3d.pitch_deg,
            &child_path(path, "pitch_deg"),
        )?;
        self.write_plot_f64_field(
            &mut field_first,
            field_indent,
            "zoom",
            plot3d.zoom,
            &child_path(path, "zoom"),
        )?;
        self.write_plot_bool_field(
            &mut field_first,
            field_indent,
            "show_axes",
            plot3d.show_axes,
            &child_path(path, "show_axes"),
        )?;
        self.write_plot_bool_field(
            &mut field_first,
            field_indent,
            "show_colorbar",
            plot3d.show_colorbar,
            &child_path(path, "show_colorbar"),
        )?;
        self.write_plot_usize_field(
            &mut field_first,
            field_indent,
            "grid_resolution",
            plot3d.grid_resolution,
            &child_path(path, "grid_resolution"),
        )?;
        self.separate_field(&mut field_first, field_indent);
        self.out.push_str("\"z_axis\": ");
        self.write_plot_axis_object(&plot3d.z_axis, field_indent, &child_path(path, "z_axis"))?;
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_plot_axis_array(
        &mut self,
        first: &mut bool,
        indent: usize,
        key: &str,
        axes: &[AxisSpec],
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.push_json_string(key, path)?;
        self.out.push_str(": [");
        if !axes.is_empty() {
            self.out.push('\n');
            for (index, axis) in axes.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(",\n");
                }
                self.push_indent(indent + 1);
                self.write_plot_axis_object(axis, indent + 1, &index_path(path, index))?;
            }
            self.out.push('\n');
            self.push_indent(indent);
        }
        self.out.push(']');
        Ok(())
    }

    fn write_plot_axis_object(
        &mut self,
        axis: &AxisSpec,
        indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.out.push_str("{\n");
        let field_indent = indent + 1;
        let mut first = true;
        self.write_plot_optional_f64_field(
            &mut first,
            field_indent,
            "min",
            axis.min,
            &child_path(path, "min"),
        )?;
        self.write_plot_optional_f64_field(
            &mut first,
            field_indent,
            "max",
            axis.max,
            &child_path(path, "max"),
        )?;
        self.write_plot_optional_f64_field(
            &mut first,
            field_indent,
            "tick_step",
            axis.tick_step,
            &child_path(path, "tick_step"),
        )?;
        self.write_plot_string_field(
            &mut first,
            field_indent,
            "scale",
            match axis.scale {
                AxisScale::Linear => "linear",
                AxisScale::Log10 => "log10",
            },
            &child_path(path, "scale"),
        )?;
        self.write_plot_optional_string_field(
            &mut first,
            field_indent,
            "unit",
            axis.unit.as_deref(),
            &child_path(path, "unit"),
        )?;
        self.write_plot_optional_string_field(
            &mut first,
            field_indent,
            "label",
            axis.label.as_deref(),
            &child_path(path, "label"),
        )?;
        self.write_plot_string_field(
            &mut first,
            field_indent,
            "axis_style",
            match axis.axis_style {
                AxisStyle::Boxed => "boxed",
                AxisStyle::Crossed => "crossed",
                AxisStyle::ZeroAxes => "zero_axes",
            },
            &child_path(path, "axis_style"),
        )?;
        for (key, shown) in [
            ("show_ticks", axis.show_ticks),
            ("show_tick_values", axis.show_tick_values),
        ] {
            if !shown {
                let path = child_path(path, key);
                self.write_plot_bool_field(&mut first, field_indent, key, false, &path)?;
            }
        }
        if axis.tick_format != TickFormat::Automatic {
            self.write_plot_string_field(
                &mut first,
                field_indent,
                "tick_format",
                axis.tick_format.key(),
                &child_path(path, "tick_format"),
            )?;
        }
        if let Some(decimals) = axis.tick_decimals {
            self.write_plot_usize_field(
                &mut first,
                field_indent,
                "tick_decimals",
                usize::from(decimals),
                &child_path(path, "tick_decimals"),
            )?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_plot_traces(
        &mut self,
        first: &mut bool,
        indent: usize,
        traces: &[TraceSpec],
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.out.push_str("\"traces\": [");
        if !traces.is_empty() {
            self.out.push('\n');
            for (index, trace) in traces.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(",\n");
                }
                self.push_indent(indent + 1);
                self.write_plot_trace_object(trace, indent + 1, &index_path(path, index))?;
            }
            self.out.push('\n');
            self.push_indent(indent);
        }
        self.out.push(']');
        Ok(())
    }

    fn write_plot_trace_object(
        &mut self,
        trace: &TraceSpec,
        indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.out.push_str("{\n");
        let field_indent = indent + 1;
        let mut first = true;
        self.write_plot_optional_string_field(
            &mut first,
            field_indent,
            "name",
            trace.name.as_deref(),
            &child_path(path, "name"),
        )?;
        self.write_plot_optional_string_field(
            &mut first,
            field_indent,
            "x_expr",
            trace.x_expr.as_deref(),
            &child_path(path, "x_expr"),
        )?;
        self.write_plot_optional_string_field(
            &mut first,
            field_indent,
            "y_expr",
            trace.y_expr.as_deref(),
            &child_path(path, "y_expr"),
        )?;
        self.write_plot_optional_string_field(
            &mut first,
            field_indent,
            "r_expr",
            trace.r_expr.as_deref(),
            &child_path(path, "r_expr"),
        )?;
        self.write_plot_optional_string_field(
            &mut first,
            field_indent,
            "theta_expr",
            trace.theta_expr.as_deref(),
            &child_path(path, "theta_expr"),
        )?;
        if let Some(data_expr) = trace.data_expr.as_deref() {
            self.write_plot_string_field(
                &mut first,
                field_indent,
                "data_expr",
                data_expr,
                &child_path(path, "data_expr"),
            )?;
        }
        self.write_plot_string_field(
            &mut first,
            field_indent,
            "style",
            trace_style_key(trace),
            &child_path(path, "style"),
        )?;
        self.write_plot_string_field(
            &mut first,
            field_indent,
            "line_style",
            trace.line_style.key(),
            &child_path(path, "line_style"),
        )?;
        self.write_plot_f64_field(
            &mut first,
            field_indent,
            "thickness",
            trace.thickness,
            &child_path(path, "thickness"),
        )?;
        self.write_plot_string_field(
            &mut first,
            field_indent,
            "symbol",
            trace.symbol.key(),
            &child_path(path, "symbol"),
        )?;
        self.write_plot_f64_field(
            &mut first,
            field_indent,
            "symbol_size",
            trace.symbol_size,
            &child_path(path, "symbol_size"),
        )?;
        self.write_plot_color_field(
            &mut first,
            field_indent,
            "color",
            trace.color,
            &child_path(path, "color"),
        )?;
        self.write_plot_usize_field(
            &mut first,
            field_indent,
            "x_axis",
            trace.x_axis,
            &child_path(path, "x_axis"),
        )?;
        self.write_plot_usize_field(
            &mut first,
            field_indent,
            "y_axis",
            trace.y_axis,
            &child_path(path, "y_axis"),
        )?;
        self.write_plot_optional_string_field(
            &mut first,
            field_indent,
            "parameter",
            trace.parameter.as_deref(),
            &child_path(path, "parameter"),
        )?;
        if let Some(points) = trace.points {
            self.write_plot_usize_field(
                &mut first,
                field_indent,
                "points",
                points,
                &child_path(path, "points"),
            )?;
        }
        let domain_path = child_path(path, "domain");
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"domain\": ");
        match &trace.domain {
            TraceDomain::Auto => self.out.push_str("\"auto\""),
            TraceDomain::Range { min, max } => {
                self.out.push_str("{\"kind\": \"range\", \"min\": ");
                self.push_f64(*min, &child_path(&domain_path, "min"))?;
                self.out.push_str(", \"max\": ");
                self.push_f64(*max, &child_path(&domain_path, "max"))?;
                self.out.push('}');
            }
            TraceDomain::Parameter { name, min, max } => {
                self.out.push_str("{\"kind\": \"parameter\", \"name\": ");
                self.push_json_string(name, &child_path(&domain_path, "name"))?;
                self.out.push_str(", \"min\": ");
                self.push_f64(*min, &child_path(&domain_path, "min"))?;
                self.out.push_str(", \"max\": ");
                self.push_f64(*max, &child_path(&domain_path, "max"))?;
                self.out.push('}');
            }
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_plot_markers(
        &mut self,
        first: &mut bool,
        indent: usize,
        markers: &[MarkerSpec],
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.separate_field(first, indent);
        self.out.push_str("\"markers\": [");
        if !markers.is_empty() {
            self.out.push('\n');
            for (index, marker) in markers.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(",\n");
                }
                self.push_indent(indent + 1);
                self.write_plot_marker_object(marker, indent + 1, &index_path(path, index))?;
            }
            self.out.push('\n');
            self.push_indent(indent);
        }
        self.out.push(']');
        Ok(())
    }

    fn write_plot_marker_object(
        &mut self,
        marker: &MarkerSpec,
        indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.out.push_str("{\n");
        let field_indent = indent + 1;
        let mut first = true;
        self.write_plot_string_field(
            &mut first,
            field_indent,
            "orientation",
            match marker.orientation {
                MarkerOrientation::Horizontal => "horizontal",
                MarkerOrientation::Vertical => "vertical",
            },
            &child_path(path, "orientation"),
        )?;
        self.write_plot_f64_field(
            &mut first,
            field_indent,
            "value",
            marker.value,
            &child_path(path, "value"),
        )?;
        self.write_plot_usize_field(
            &mut first,
            field_indent,
            "axis",
            marker.axis,
            &child_path(path, "axis"),
        )?;
        self.write_plot_optional_string_field(
            &mut first,
            field_indent,
            "unit",
            marker.unit.as_deref(),
            &child_path(path, "unit"),
        )?;
        self.write_plot_optional_string_field(
            &mut first,
            field_indent,
            "label",
            marker.label.as_deref(),
            &child_path(path, "label"),
        )?;
        self.write_plot_color_field(
            &mut first,
            field_indent,
            "color",
            marker.color,
            &child_path(path, "color"),
        )?;
        self.write_plot_string_field(
            &mut first,
            field_indent,
            "line_style",
            marker.line_style.key(),
            &child_path(path, "line_style"),
        )?;
        self.write_plot_f64_field(
            &mut first,
            field_indent,
            "thickness",
            marker.thickness,
            &child_path(path, "thickness"),
        )?;
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_image_source(
        &mut self,
        source: &ImageSource,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        match source {
            ImageSource::Embedded { format, base64 } => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"embedded\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"format\": ");
                self.push_json_string(format.as_str(), &child_path(path, "format"))?;
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"data\": ");
                self.push_json_string(base64, &child_path(path, "data"))?;
                self.out.push('\n');
            }
            ImageSource::Path(reference) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"path\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"path\": ");
                self.push_json_string(reference, &child_path(path, "path"))?;
                self.out.push('\n');
            }
        }
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_image_content_fields(
        &mut self,
        image: &ImageContent,
        field_indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let mut first = true;
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"source\": ");
        self.write_image_source(
            &image.source,
            field_indent,
            json_depth,
            &child_path(path, "source"),
        )?;
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"display_width\": ");
        self.push_f32(image.display_width, &child_path(path, "display_width"))?;
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"display_height\": ");
        self.push_f32(image.display_height, &child_path(path, "display_height"))?;
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"preserve_aspect_ratio\": ");
        self.push_bool(image.preserve_aspect_ratio);
        Ok(())
    }

    fn write_include_copy(
        &mut self,
        copy: &IncludeCopy,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let path = child_path(path, "copy");
        self.push_indent(indent);
        self.out.push_str("\"copy\": {\n");
        self.push_indent(indent + 2);
        self.out.push_str("\"files\": [\n");
        let files_path = child_path(&path, "files");
        for (index, file) in copy.files.iter().enumerate() {
            self.push_indent(indent + 4);
            self.out.push_str("{ \"path\": ");
            self.push_json_string(&file.path, &index_path(&files_path, index))?;
            self.out
                .push_str(&format!(", \"hash\": \"{:016x}\" }}", file.hash));
            let last = index + 1 == copy.files.len();
            self.out.push_str(if last { "\n" } else { ",\n" });
        }
        self.push_indent(indent + 2);
        self.out.push_str("],\n");
        self.push_indent(indent + 2);
        self.out.push_str("\"definitions\": [\n");
        let definitions_path = child_path(&path, "definitions");
        for (index, statement) in copy.definitions.iter().enumerate() {
            self.push_indent(indent + 4);
            let path = index_path(&definitions_path, index);
            self.write_statement(statement, indent + 4, json_depth + 3, &path)?;
            let last = index + 1 == copy.definitions.len();
            self.out.push_str(if last { "\n" } else { ",\n" });
        }
        self.push_indent(indent + 2);
        self.out.push_str("]\n");
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_statement(
        &mut self,
        statement: &Statement,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        match statement {
            Statement::Define { name, expr } => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"define\",\n");
                validate_identifier(name, &child_path(path, "name"))?;
                self.push_indent(field_indent);
                self.out.push_str("\"name\": ");
                self.push_json_string(name, &child_path(path, "name"))?;
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"expr\": ");
                self.write_expr(
                    expr,
                    field_indent,
                    json_depth + 1,
                    1,
                    &child_path(path, "expr"),
                )?;
                self.out.push('\n');
            }
            Statement::DefineFunction { name, params, body } => {
                validate_identifier(name, &child_path(path, "name"))?;
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"define_function\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"name\": ");
                self.push_json_string(name, &child_path(path, "name"))?;
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"params\": ");
                let params_path = child_path(path, "params");
                check_json_depth(json_depth + 1, &params_path)?;
                if params.is_empty() {
                    self.out.push_str("[]");
                } else {
                    self.out.push_str("[\n");
                    for (index, param) in params.iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(",\n");
                        }
                        let param_path = index_path(&params_path, index);
                        validate_identifier(param, &param_path)?;
                        if params[..index].iter().any(|existing| existing == param) {
                            return Err(validation(
                                param_path,
                                format!("duplicate parameter name {param:?}"),
                            ));
                        }
                        self.push_indent(field_indent + 1);
                        self.push_json_string(param, &param_path)?;
                    }
                    self.out.push('\n');
                    self.push_indent(field_indent);
                    self.out.push(']');
                }
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"body\": ");
                self.write_expr(
                    body,
                    field_indent,
                    json_depth + 1,
                    1,
                    &child_path(path, "body"),
                )?;
                self.out.push('\n');
            }
            Statement::Evaluate(expr) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"evaluate\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"expr\": ");
                self.write_expr(
                    expr,
                    field_indent,
                    json_depth + 1,
                    1,
                    &child_path(path, "expr"),
                )?;
                self.out.push('\n');
            }
            Statement::DefineElements { target, expr } => {
                let target_path = child_path(path, "target");
                if target.element_target().is_none() {
                    return Err(validation(
                        target_path,
                        "expected elements or a column of a named array",
                    ));
                }
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"define_elements\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"target\": ");
                self.write_expr(target, field_indent, json_depth + 1, 1, &target_path)?;
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"expr\": ");
                self.write_expr(
                    expr,
                    field_indent,
                    json_depth + 1,
                    1,
                    &child_path(path, "expr"),
                )?;
                self.out.push('\n');
            }
            Statement::DefineDestructure { target, expr }
            | Statement::GlobalDefineDestructure { target, expr } => {
                let target_path = child_path(path, "target");
                validate_destructure_target(target, &target_path)?;
                let kind = if matches!(statement, Statement::GlobalDefineDestructure { .. }) {
                    "global_define_destructure"
                } else {
                    "define_destructure"
                };
                self.push_indent(field_indent);
                self.out.push_str(&format!("\"kind\": \"{kind}\",\n"));
                self.push_indent(field_indent);
                self.out.push_str("\"target\": ");
                self.write_expr(target, field_indent, json_depth + 1, 1, &target_path)?;
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"expr\": ");
                self.write_expr(
                    expr,
                    field_indent,
                    json_depth + 1,
                    1,
                    &child_path(path, "expr"),
                )?;
                self.out.push('\n');
            }
            Statement::GlobalDefine { name, expr } => {
                validate_identifier(name, &child_path(path, "name"))?;
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"global_define\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"name\": ");
                self.push_json_string(name, &child_path(path, "name"))?;
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"expr\": ");
                self.write_expr(
                    expr,
                    field_indent,
                    json_depth + 1,
                    1,
                    &child_path(path, "expr"),
                )?;
                self.out.push('\n');
            }
            Statement::SymbolicEval {
                expr,
                keywords,
                hide_lhs,
                hide_keywords,
            } => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"symbolic_eval\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"expr\": ");
                self.write_expr(
                    expr,
                    field_indent,
                    json_depth + 1,
                    1,
                    &child_path(path, "expr"),
                )?;
                self.write_symbolic_spec(
                    keywords,
                    *hide_lhs,
                    *hide_keywords,
                    field_indent,
                    json_depth,
                    path,
                )?;
                self.out.push('\n');
            }
            Statement::SymbolicChain {
                base,
                symbolic,
                numeric,
            } => {
                let base_path = child_path(path, "base");
                if base.symbolic().is_some() {
                    return Err(validation(
                        base_path,
                        "expected a definition or an evaluation",
                    ));
                }
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"symbolic_chain\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"base\": ");
                self.write_statement(base, field_indent, json_depth + 1, &base_path)?;
                self.write_symbolic_spec(
                    &symbolic.keywords,
                    symbolic.hide_lhs,
                    symbolic.hide_keywords,
                    field_indent,
                    json_depth,
                    path,
                )?;
                if let Some(numeric) = numeric {
                    self.out.push_str(",\n");
                    self.push_indent(field_indent);
                    self.out.push_str("\"numeric\": true");
                    if let Some(unit) = &numeric.unit {
                        self.out.push_str(",\n");
                        self.push_indent(field_indent);
                        self.out.push_str("\"unit\": ");
                        self.write_expr(
                            unit,
                            field_indent,
                            json_depth + 1,
                            1,
                            &child_path(path, "unit"),
                        )?;
                    }
                }
                self.out.push('\n');
            }
            Statement::ShownDefinition { base, numeric } => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"shown_definition\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"base\": ");
                self.write_statement(
                    base,
                    field_indent,
                    json_depth + 1,
                    &child_path(path, "base"),
                )?;
                if let Some(unit) = &numeric.unit {
                    self.out.push_str(",\n");
                    self.push_indent(field_indent);
                    self.out.push_str("\"unit\": ");
                    self.write_expr(
                        unit,
                        field_indent,
                        json_depth + 1,
                        1,
                        &child_path(path, "unit"),
                    )?;
                }
                self.out.push('\n');
            }
        }
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    /// Write the keyword stack and the set display flags, each as a further
    /// field of the current object.
    fn write_symbolic_spec(
        &mut self,
        keywords: &[SymbolicKeyword],
        hide_lhs: bool,
        hide_keywords: bool,
        field_indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"keywords\": ");
        let keywords_path = child_path(path, "keywords");
        let keywords_list_depth = json_depth + 1;
        check_json_depth(keywords_list_depth, &keywords_path)?;
        if keywords.is_empty() {
            self.out.push_str("[]");
        } else {
            self.out.push_str("[\n");
            for (index, keyword) in keywords.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(",\n");
                }
                self.push_indent(field_indent + 1);
                self.write_symbolic_keyword(
                    keyword,
                    field_indent + 1,
                    json_depth + 2,
                    &index_path(&keywords_path, index),
                )?;
            }
            self.out.push('\n');
            self.push_indent(field_indent);
            self.out.push(']');
        }
        if hide_lhs {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"hide_lhs\": true");
        }
        if hide_keywords {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"hide_keywords\": true");
        }
        Ok(())
    }

    fn write_symbolic_keyword(
        &mut self,
        keyword: &SymbolicKeyword,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        validate_identifier(&keyword.name, &child_path(path, "name"))?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        self.push_indent(field_indent);
        self.out.push_str("\"name\": ");
        self.push_json_string(&keyword.name, &child_path(path, "name"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"arguments\": ");
        self.write_expr_list(
            &keyword.arguments,
            field_indent,
            json_depth,
            1,
            &child_path(path, "arguments"),
        )?;
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    #[inline(never)]
    fn write_iteration_bounds(
        &mut self,
        bounds: &IterationBounds,
        indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        if ast_depth > MAX_AST_DEPTH {
            return Err(validation(
                path,
                format!("math AST nesting exceeds maximum depth {MAX_AST_DEPTH}"),
            ));
        }
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        match bounds {
            IterationBounds::Bounds { lower, upper } => {
                self.write_bounds_iteration(
                    lower,
                    upper,
                    field_indent,
                    json_depth,
                    ast_depth,
                    path,
                )?;
            }
            IterationBounds::Range(expr) => {
                self.write_range_iteration(expr, field_indent, json_depth, ast_depth, path)?;
            }
        }
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    #[inline(never)]
    fn write_bounds_iteration(
        &mut self,
        lower: &Expr,
        upper: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"bounds\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"lower\": ");
        self.write_expr(
            lower,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "lower"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"upper\": ");
        self.write_expr(
            upper,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "upper"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_range_iteration(
        &mut self,
        expr: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"range\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"expr\": ");
        self.write_expr(
            expr,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "expr"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_program_steps_list(
        &mut self,
        steps: &[ProgramStep],
        indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let list_depth = json_depth + 1;
        check_json_depth(list_depth, path)?;
        if steps.is_empty() {
            self.out.push_str("[]");
            return Ok(());
        }
        self.out.push_str("[\n");
        for (index, step) in steps.iter().enumerate() {
            if index > 0 {
                self.out.push_str(",\n");
            }
            self.push_indent(indent + 1);
            self.write_program_step(
                step,
                indent + 1,
                json_depth + 2,
                ast_depth + 1,
                &index_path(path, index),
            )?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push(']');
        Ok(())
    }

    #[inline(never)]
    fn write_conditional_branch(
        &mut self,
        branch: &ConditionalBranch,
        indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        if ast_depth > MAX_AST_DEPTH {
            return Err(validation(
                path,
                format!("math AST nesting exceeds maximum depth {MAX_AST_DEPTH}"),
            ));
        }
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        let mut first = true;
        self.out.push_str("{\n");
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"kind\": ");
        self.push_json_string(
            match branch.kind {
                ConditionalBranchKind::ElseIf => "else_if",
                ConditionalBranchKind::AlsoIf => "also_if",
            },
            &child_path(path, "kind"),
        )?;
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"condition\": ");
        self.write_expr(
            &branch.condition,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "condition"),
        )?;
        self.separate_field(&mut first, field_indent);
        self.out.push_str("\"body\": ");
        self.write_program_steps_list(
            &branch.body,
            field_indent,
            json_depth,
            ast_depth,
            &child_path(path, "body"),
        )?;
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    #[inline(never)]
    fn write_program_step(
        &mut self,
        step: &ProgramStep,
        indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        if ast_depth > MAX_AST_DEPTH {
            return Err(validation(
                path,
                format!("math AST nesting exceeds maximum depth {MAX_AST_DEPTH}"),
            ));
        }
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        match step {
            ProgramStep::LocalAssign { target, expr } => {
                self.write_local_assign_step(
                    target,
                    expr,
                    field_indent,
                    json_depth,
                    ast_depth,
                    path,
                )?;
            }
            ProgramStep::LocalDestructure { target, expr } => {
                self.write_destructure_step(
                    target,
                    expr,
                    field_indent,
                    json_depth,
                    ast_depth,
                    path,
                )?;
            }
            ProgramStep::If {
                condition,
                then_body,
                branches,
                else_body,
            } => {
                self.write_if_step(
                    condition,
                    then_body,
                    branches,
                    else_body.as_deref(),
                    field_indent,
                    json_depth,
                    ast_depth,
                    path,
                )?;
            }
            ProgramStep::For {
                var,
                iterable,
                body,
            } => {
                self.write_for_step(
                    var,
                    iterable,
                    body,
                    field_indent,
                    json_depth,
                    ast_depth,
                    path,
                )?;
            }
            ProgramStep::While { condition, body } => {
                self.write_while_step(condition, body, field_indent, json_depth, ast_depth, path)?;
            }
            ProgramStep::Try { body, on_error } => {
                self.write_try_step(body, on_error, field_indent, json_depth, ast_depth, path)?;
            }
            ProgramStep::Break => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"break\"");
            }
            ProgramStep::Continue => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"continue\"");
            }
            ProgramStep::Return(expr) => {
                self.write_expr_program_step(
                    "return",
                    expr,
                    field_indent,
                    json_depth,
                    ast_depth,
                    path,
                )?;
            }
            ProgramStep::Expr(expr) => {
                self.write_expr_program_step(
                    "expr",
                    expr,
                    field_indent,
                    json_depth,
                    ast_depth,
                    path,
                )?;
            }
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    #[inline(never)]
    fn write_local_assign_step(
        &mut self,
        target: &Expr,
        expr: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        validate_assignment_target(target, &child_path(path, "target"))?;
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"local_assign\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"target\": ");
        self.write_expr(
            target,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "target"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"expr\": ");
        self.write_expr(
            expr,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "expr"),
        )?;
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_destructure_step(
        &mut self,
        target: &Expr,
        expr: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        validate_destructure_target(target, &child_path(path, "target"))?;
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"local_destructure\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"target\": ");
        self.write_expr(
            target,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "target"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"expr\": ");
        self.write_expr(
            expr,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "expr"),
        )?;
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_if_step(
        &mut self,
        condition: &Expr,
        then_body: &[ProgramStep],
        branches: &[ConditionalBranch],
        else_body: Option<&[ProgramStep]>,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"if\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"condition\": ");
        self.write_expr(
            condition,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "condition"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"then_body\": ");
        self.write_program_steps_list(
            then_body,
            field_indent,
            json_depth,
            ast_depth,
            &child_path(path, "then_body"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"branches\": ");
        let branches_path = child_path(path, "branches");
        let branches_list_depth = json_depth + 1;
        check_json_depth(branches_list_depth, &branches_path)?;
        if branches.is_empty() {
            self.out.push_str("[]");
        } else {
            self.out.push_str("[\n");
            for (index, branch) in branches.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(",\n");
                }
                self.push_indent(field_indent + 1);
                self.write_conditional_branch(
                    branch,
                    field_indent + 1,
                    json_depth + 2,
                    ast_depth + 1,
                    &index_path(&branches_path, index),
                )?;
            }
            self.out.push('\n');
            self.push_indent(field_indent);
            self.out.push(']');
        }
        if let Some(else_body) = else_body {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"else_body\": ");
            self.write_program_steps_list(
                else_body,
                field_indent,
                json_depth,
                ast_depth,
                &child_path(path, "else_body"),
            )?;
        }
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_for_step(
        &mut self,
        var: &str,
        iterable: &Expr,
        body: &[ProgramStep],
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        validate_identifier(var, &child_path(path, "var"))?;
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"for\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"var\": ");
        self.push_json_string(var, &child_path(path, "var"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"iterable\": ");
        self.write_expr(
            iterable,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "iterable"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"body\": ");
        self.write_program_steps_list(
            body,
            field_indent,
            json_depth,
            ast_depth,
            &child_path(path, "body"),
        )?;
        Ok(())
    }

    #[inline(never)]
    fn write_while_step(
        &mut self,
        condition: &Expr,
        body: &[ProgramStep],
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"while\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"condition\": ");
        self.write_expr(
            condition,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "condition"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"body\": ");
        self.write_program_steps_list(
            body,
            field_indent,
            json_depth,
            ast_depth,
            &child_path(path, "body"),
        )?;
        Ok(())
    }

    #[inline(never)]
    fn write_try_step(
        &mut self,
        body: &[ProgramStep],
        on_error: &[ProgramStep],
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"try\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"body\": ");
        self.write_program_steps_list(
            body,
            field_indent,
            json_depth,
            ast_depth,
            &child_path(path, "body"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"on_error\": ");
        self.write_program_steps_list(
            on_error,
            field_indent,
            json_depth,
            ast_depth,
            &child_path(path, "on_error"),
        )?;
        Ok(())
    }

    #[inline(never)]
    fn write_expr_program_step(
        &mut self,
        kind: &str,
        expr: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"");
        self.out.push_str(kind);
        self.out.push_str("\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"expr\": ");
        self.write_expr(
            expr,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "expr"),
        )?;
        Ok(())
    }

    #[inline(never)]
    fn write_extended_expr(
        &mut self,
        expr: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        match expr {
            Expr::Derivative { var, order, body } => self.write_derivative_expr(
                false,
                var,
                order.as_deref(),
                body,
                field_indent,
                json_depth,
                ast_depth,
                path,
            ),
            Expr::PartialDerivative { var, order, body } => self.write_derivative_expr(
                true,
                var,
                order.as_deref(),
                body,
                field_indent,
                json_depth,
                ast_depth,
                path,
            ),
            Expr::Integral {
                var,
                lower,
                upper,
                body,
                algorithm,
            } => self.write_integral_expr(
                var,
                lower,
                upper,
                body,
                *algorithm,
                field_indent,
                json_depth,
                ast_depth,
                path,
            ),
            Expr::Summation { var, bounds, body } => self.write_summation_expr(
                false,
                var,
                bounds,
                body,
                field_indent,
                json_depth,
                ast_depth,
                path,
            ),
            Expr::Product { var, bounds, body } => self.write_summation_expr(
                true,
                var,
                bounds,
                body,
                field_indent,
                json_depth,
                ast_depth,
                path,
            ),
            Expr::Gradient { vars, body } => {
                self.write_gradient_expr(vars, body, field_indent, json_depth, ast_depth, path)
            }
            Expr::Limit {
                var,
                target,
                direction,
                body,
            } => self.write_limit_expr(
                var,
                target,
                *direction,
                body,
                field_indent,
                json_depth,
                ast_depth,
                path,
            ),
            Expr::Program(steps) => {
                self.write_program_expr(steps, field_indent, json_depth, ast_depth, path)
            }
            _ => unreachable!("write_extended_expr called for a basic expression"),
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_derivative_expr(
        &mut self,
        is_partial: bool,
        var: &str,
        order: Option<&Expr>,
        body: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        validate_identifier(var, &child_path(path, "var"))?;
        self.push_indent(field_indent);
        self.out.push_str(if is_partial {
            "\"kind\": \"partial_derivative\",\n"
        } else {
            "\"kind\": \"derivative\",\n"
        });
        self.push_indent(field_indent);
        self.out.push_str("\"var\": ");
        self.push_json_string(var, &child_path(path, "var"))?;
        self.out.push_str(",\n");
        if let Some(order) = order {
            self.push_indent(field_indent);
            self.out.push_str("\"order\": ");
            self.write_expr(
                order,
                field_indent,
                json_depth + 1,
                ast_depth + 1,
                &child_path(path, "order"),
            )?;
            self.out.push_str(",\n");
        }
        self.push_indent(field_indent);
        self.out.push_str("\"body\": ");
        self.write_expr(
            body,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "body"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_integral_expr(
        &mut self,
        var: &str,
        lower: &Expr,
        upper: &Expr,
        body: &Expr,
        algorithm: IntegralAlgorithm,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        validate_identifier(var, &child_path(path, "var"))?;
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"integral\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"var\": ");
        self.push_json_string(var, &child_path(path, "var"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"lower\": ");
        self.write_expr(
            lower,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "lower"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"upper\": ");
        self.write_expr(
            upper,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "upper"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"body\": ");
        self.write_expr(
            body,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "body"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"algorithm\": ");
        self.push_json_string(
            match algorithm {
                IntegralAlgorithm::Auto => "auto",
                IntegralAlgorithm::Adaptive => "adaptive",
                IntegralAlgorithm::Romberg => "romberg",
                IntegralAlgorithm::Infinite => "infinite",
            },
            &child_path(path, "algorithm"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_summation_expr(
        &mut self,
        is_product: bool,
        var: &str,
        bounds: &IterationBounds,
        body: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        validate_identifier(var, &child_path(path, "var"))?;
        self.push_indent(field_indent);
        self.out.push_str(if is_product {
            "\"kind\": \"product\",\n"
        } else {
            "\"kind\": \"summation\",\n"
        });
        self.push_indent(field_indent);
        self.out.push_str("\"var\": ");
        self.push_json_string(var, &child_path(path, "var"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"bounds\": ");
        self.write_iteration_bounds(
            bounds,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "bounds"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"body\": ");
        self.write_expr(
            body,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "body"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_gradient_expr(
        &mut self,
        vars: &[String],
        body: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let vars_path = child_path(path, "vars");
        if vars.is_empty() {
            return Err(validation(
                vars_path,
                "gradient requires at least one variable",
            ));
        }
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"gradient\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"vars\": ");
        let list_depth = json_depth + 1;
        check_json_depth(list_depth, &vars_path)?;
        self.out.push_str("[\n");
        for (index, var) in vars.iter().enumerate() {
            if index > 0 {
                self.out.push_str(",\n");
            }
            let var_path = index_path(&vars_path, index);
            validate_identifier(var, &var_path)?;
            self.push_indent(field_indent + 1);
            self.push_json_string(var, &var_path)?;
        }
        self.out.push('\n');
        self.push_indent(field_indent);
        self.out.push(']');
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"body\": ");
        self.write_expr(
            body,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "body"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_limit_expr(
        &mut self,
        var: &str,
        target: &Expr,
        direction: LimitDirection,
        body: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        validate_identifier(var, &child_path(path, "var"))?;
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"limit\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"var\": ");
        self.push_json_string(var, &child_path(path, "var"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"target\": ");
        self.write_expr(
            target,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "target"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"direction\": ");
        self.push_json_string(
            match direction {
                LimitDirection::TwoSided => "two_sided",
                LimitDirection::Left => "left",
                LimitDirection::Right => "right",
            },
            &child_path(path, "direction"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"body\": ");
        self.write_expr(
            body,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "body"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_program_expr(
        &mut self,
        steps: &[ProgramStep],
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"program\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"steps\": ");
        self.write_program_steps_list(
            steps,
            field_indent,
            json_depth,
            ast_depth,
            &child_path(path, "steps"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_expr(
        &mut self,
        expr: &Expr,
        indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        if ast_depth > MAX_AST_DEPTH {
            return Err(validation(
                path,
                format!("math AST nesting exceeds maximum depth {MAX_AST_DEPTH}"),
            ));
        }
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        match expr {
            Expr::Number(_)
            | Expr::Bool(_)
            | Expr::String(_)
            | Expr::AffineQuantity { .. }
            | Expr::Ident(_) => {
                self.write_literal_expr(expr, field_indent, path)?;
            }
            Expr::Neg(_)
            | Expr::Not(_)
            | Expr::Binary { .. }
            | Expr::Compare { .. }
            | Expr::Logical { .. } => {
                self.write_operator_expr(expr, field_indent, json_depth, ast_depth, path)?;
            }
            Expr::Vector(_)
            | Expr::Matrix { .. }
            | Expr::Range { .. }
            | Expr::Index { .. }
            | Expr::Call { .. } => {
                self.write_collection_expr(expr, field_indent, json_depth, ast_depth, path)?;
            }
            Expr::Derivative { .. }
            | Expr::PartialDerivative { .. }
            | Expr::Integral { .. }
            | Expr::Summation { .. }
            | Expr::Product { .. }
            | Expr::Gradient { .. }
            | Expr::Limit { .. }
            | Expr::Program(_) => {
                self.write_extended_expr(expr, field_indent, json_depth, ast_depth, path)?;
            }
        }
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    #[inline(never)]
    fn write_literal_expr(
        &mut self,
        expr: &Expr,
        field_indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        match expr {
            Expr::Number(value) => self.write_number_expr(*value, field_indent, path),
            Expr::Bool(flag) => {
                self.write_bool_expr(*flag, field_indent);
                Ok(())
            }
            Expr::String(text) => self.write_string_expr(text, field_indent, path),
            Expr::AffineQuantity { value, unit } => {
                self.write_affine_quantity_expr(*value, unit, field_indent, path)
            }
            Expr::Ident(name) => self.write_ident_expr(name, field_indent, path),
            _ => unreachable!("write_literal_expr called for a non-literal expression"),
        }
    }

    #[inline(never)]
    fn write_operator_expr(
        &mut self,
        expr: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        match expr {
            Expr::Neg(inner) => {
                self.write_neg_expr(inner, field_indent, json_depth, ast_depth, path)
            }
            Expr::Not(inner) => {
                self.write_not_expr(inner, field_indent, json_depth, ast_depth, path)
            }
            Expr::Binary { op, lhs, rhs } => {
                self.write_binary_expr(*op, lhs, rhs, field_indent, json_depth, ast_depth, path)
            }
            Expr::Compare { op, lhs, rhs } => {
                self.write_compare_expr(*op, lhs, rhs, field_indent, json_depth, ast_depth, path)
            }
            Expr::Logical { op, lhs, rhs } => {
                self.write_logical_expr(*op, lhs, rhs, field_indent, json_depth, ast_depth, path)
            }
            _ => unreachable!("write_operator_expr called for a non-operator expression"),
        }
    }

    #[inline(never)]
    fn write_collection_expr(
        &mut self,
        expr: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        match expr {
            Expr::Vector(items) => {
                self.write_vector_expr(items, field_indent, json_depth, ast_depth, path)
            }
            Expr::Matrix { rows, cols, data } => self.write_matrix_expr(
                *rows,
                *cols,
                data,
                field_indent,
                json_depth,
                ast_depth,
                path,
            ),
            Expr::Range { start, next, end } => self.write_range_expr(
                start,
                next.as_deref(),
                end,
                field_indent,
                json_depth,
                ast_depth,
                path,
            ),
            Expr::Index { target, indices } => {
                self.write_index_expr(target, indices, field_indent, json_depth, ast_depth, path)
            }
            Expr::Call { name, args } => {
                self.write_call_expr(name, args, field_indent, json_depth, ast_depth, path)
            }
            _ => unreachable!("write_collection_expr called for a non-collection expression"),
        }
    }

    #[inline(never)]
    fn write_number_expr(
        &mut self,
        value: f64,
        field_indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"number\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"value\": ");
        self.push_f64(value, &child_path(path, "value"))?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_bool_expr(&mut self, flag: bool, field_indent: usize) {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"bool\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"value\": ");
        self.out.push_str(if flag { "true" } else { "false" });
        self.out.push('\n');
    }

    #[inline(never)]
    fn write_string_expr(
        &mut self,
        text: &str,
        field_indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"string\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"value\": ");
        self.push_json_string(text, &child_path(path, "value"))?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_affine_quantity_expr(
        &mut self,
        value: f64,
        unit: &str,
        field_indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        if unit.is_empty() {
            return Err(validation(
                child_path(path, "unit"),
                "expected a non-empty unit symbol",
            ));
        }
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"affine_quantity\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"value\": ");
        self.push_f64(value, &child_path(path, "value"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"unit\": ");
        self.push_json_string(unit, &child_path(path, "unit"))?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_ident_expr(
        &mut self,
        name: &str,
        field_indent: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        validate_identifier(name, &child_path(path, "name"))?;
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"ident\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"name\": ");
        self.push_json_string(name, &child_path(path, "name"))?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_neg_expr(
        &mut self,
        inner: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"neg\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"expr\": ");
        self.write_expr(
            inner,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "expr"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_not_expr(
        &mut self,
        inner: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"not\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"expr\": ");
        self.write_expr(
            inner,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "expr"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_compare_expr(
        &mut self,
        op: CompareOp,
        lhs: &Expr,
        rhs: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let op_name = match op {
            CompareOp::Eq => "eq",
            CompareOp::Ne => "ne",
            CompareOp::Lt => "lt",
            CompareOp::Le => "le",
            CompareOp::Gt => "gt",
            CompareOp::Ge => "ge",
        };
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"compare\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"op\": ");
        self.push_json_string(op_name, &child_path(path, "op"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"lhs\": ");
        self.write_expr(
            lhs,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "lhs"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"rhs\": ");
        self.write_expr(
            rhs,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "rhs"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_logical_expr(
        &mut self,
        op: LogicalOp,
        lhs: &Expr,
        rhs: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let op_name = match op {
            LogicalOp::And => "and",
            LogicalOp::Or => "or",
        };
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"logical\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"op\": ");
        self.push_json_string(op_name, &child_path(path, "op"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"lhs\": ");
        self.write_expr(
            lhs,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "lhs"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"rhs\": ");
        self.write_expr(
            rhs,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "rhs"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_vector_expr(
        &mut self,
        items: &[Expr],
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"vector\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"items\": ");
        self.write_expr_list(
            items,
            field_indent,
            json_depth,
            ast_depth,
            &child_path(path, "items"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_matrix_expr(
        &mut self,
        rows: usize,
        cols: usize,
        data: &[Expr],
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        if rows == 0 || cols == 0 {
            return Err(validation(path, "matrix dimensions must be non-zero"));
        }
        let expected = rows
            .checked_mul(cols)
            .ok_or_else(|| validation(child_path(path, "data"), "matrix dimensions overflow"))?;
        if data.len() != expected {
            return Err(validation(
                child_path(path, "data"),
                format!(
                    "matrix data length {} does not match {}x{}",
                    data.len(),
                    rows,
                    cols
                ),
            ));
        }
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"matrix\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"rows\": ");
        self.out.push_str(&rows.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"cols\": ");
        self.out.push_str(&cols.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"data\": ");
        self.write_expr_list(
            data,
            field_indent,
            json_depth,
            ast_depth,
            &child_path(path, "data"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_range_expr(
        &mut self,
        start: &Expr,
        next: Option<&Expr>,
        end: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"range\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"start\": ");
        self.write_expr(
            start,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "start"),
        )?;
        self.out.push_str(",\n");
        if let Some(next) = next {
            self.push_indent(field_indent);
            self.out.push_str("\"next\": ");
            self.write_expr(
                next,
                field_indent,
                json_depth + 1,
                ast_depth + 1,
                &child_path(path, "next"),
            )?;
            self.out.push_str(",\n");
        }
        self.push_indent(field_indent);
        self.out.push_str("\"end\": ");
        self.write_expr(
            end,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "end"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_index_expr(
        &mut self,
        target: &Expr,
        indices: &[Expr],
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        if indices.is_empty() {
            return Err(validation(
                child_path(path, "indices"),
                "index requires at least one index expression",
            ));
        }
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"index\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"target\": ");
        self.write_expr(
            target,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "target"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"indices\": ");
        self.write_expr_list(
            indices,
            field_indent,
            json_depth,
            ast_depth,
            &child_path(path, "indices"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_call_expr(
        &mut self,
        name: &str,
        args: &[Expr],
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        validate_identifier(name, &child_path(path, "name"))?;
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"call\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"name\": ");
        self.push_json_string(name, &child_path(path, "name"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"args\": ");
        let args_path = child_path(path, "args");
        let args_depth = json_depth + 1;
        check_json_depth(args_depth, &args_path)?;
        if args.is_empty() {
            self.out.push_str("[]");
        } else {
            self.out.push_str("[\n");
            for (index, arg) in args.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(",\n");
                }
                self.push_indent(field_indent + 1);
                self.write_expr(
                    arg,
                    field_indent + 1,
                    json_depth + 2,
                    ast_depth + 1,
                    &index_path(&args_path, index),
                )?;
            }
            self.out.push('\n');
            self.push_indent(field_indent);
            self.out.push(']');
        }
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn write_binary_expr(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        field_indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let op_name = match op {
            BinOp::Add => "add",
            BinOp::Sub => "sub",
            BinOp::Mul => "mul",
            BinOp::Div => "div",
            BinOp::Pow => "pow",
        };
        self.push_indent(field_indent);
        self.out.push_str("\"kind\": \"binary\",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"op\": ");
        self.push_json_string(op_name, &child_path(path, "op"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"lhs\": ");
        self.write_expr(
            lhs,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "lhs"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"rhs\": ");
        self.write_expr(
            rhs,
            field_indent,
            json_depth + 1,
            ast_depth + 1,
            &child_path(path, "rhs"),
        )?;
        self.out.push('\n');
        Ok(())
    }

    #[inline(never)]
    fn write_expr_list(
        &mut self,
        items: &[Expr],
        indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        let list_depth = json_depth + 1;
        check_json_depth(list_depth, path)?;
        if items.is_empty() {
            self.out.push_str("[]");
            return Ok(());
        }
        self.out.push_str("[\n");
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                self.out.push_str(",\n");
            }
            self.push_indent(indent + 1);
            self.write_expr(
                item,
                indent + 1,
                json_depth + 2,
                ast_depth + 1,
                &index_path(path, index),
            )?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push(']');
        Ok(())
    }

    fn push_bool(&mut self, value: bool) {
        self.out.push_str(if value { "true" } else { "false" });
    }

    fn separate_field(&mut self, first: &mut bool, indent: usize) {
        if *first {
            *first = false;
        } else {
            self.out.push_str(",\n");
        }
        self.push_indent(indent);
    }

    fn write_calculation_settings(
        &mut self,
        settings: &CalculationSettings,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        self.push_indent(field_indent);
        self.out.push_str("\"origin\": ");
        self.out.push_str(&settings.origin.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"tol\": ");
        self.push_f64(settings.tol, &child_path(path, "tol"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"ctol\": ");
        self.push_f64(settings.ctol, &child_path(path, "ctol"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"random_seed\": ");
        self.out.push_str(&settings.random_seed.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"auto_recalculate\": ");
        self.push_bool(settings.auto_recalculate);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"strict_singularity_check\": ");
        self.push_bool(settings.strict_singularity_check);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"exact_boolean\": ");
        self.push_bool(settings.exact_boolean);
        if settings.strings_use_origin {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"strings_use_origin\": true");
        }
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"units_in_symbolics\": ");
        self.push_bool(settings.units_in_symbolics);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"constants_in_symbolics\": ");
        self.push_bool(settings.constants_in_symbolics);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"zero_over_zero\": ");
        self.push_json_string(
            settings.zero_over_zero.as_str(),
            &child_path(path, "zero_over_zero"),
        )?;
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_result_format(
        &mut self,
        format: &ResultFormat,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        self.push_indent(field_indent);
        self.out.push_str("\"number_style\": ");
        self.push_json_string(
            format.number_style.as_str(),
            &child_path(path, "number_style"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"precision\": ");
        self.out.push_str(&format.precision.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"show_trailing_zeros\": ");
        self.push_bool(format.show_trailing_zeros);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"use_e_notation\": ");
        self.push_bool(format.use_e_notation);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"use_mixed_numbers\": ");
        self.push_bool(format.use_mixed_numbers);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"radix\": ");
        self.push_json_string(format.radix.as_str(), &child_path(path, "radix"))?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"complex_display\": ");
        self.push_json_string(
            format.complex_display.as_str(),
            &child_path(path, "complex_display"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"exponential_threshold\": ");
        self.out.push_str(&format.exponential_threshold.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"zero_threshold\": ");
        self.out.push_str(&format.zero_threshold.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"complex_threshold\": ");
        self.out.push_str(&format.complex_threshold.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"matrix\": ");
        self.write_matrix_format(
            &format.matrix,
            field_indent,
            json_depth + 1,
            &child_path(path, "matrix"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"unit\": ");
        self.write_unit_format(
            &format.unit,
            field_indent,
            json_depth + 1,
            &child_path(path, "unit"),
        )?;
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_table_coordinate(
        &mut self,
        coordinate: TableCoordinate,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        self.push_indent(field_indent);
        self.out.push_str("\"row\": ");
        self.out.push_str(&coordinate.row.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"column\": ");
        self.out.push_str(&coordinate.column.to_string());
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_table_size(
        &mut self,
        size: TableSize,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        self.push_indent(field_indent);
        self.out.push_str("\"rows\": ");
        self.out.push_str(&size.rows.to_string());
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"columns\": ");
        self.out.push_str(&size.columns.to_string());
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_matrix_format(
        &mut self,
        matrix: &MatrixFormat,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        self.push_indent(field_indent);
        self.out.push_str("\"expand_nested_arrays\": ");
        self.push_bool(matrix.expand_nested_arrays);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"show_indices\": ");
        self.push_bool(matrix.show_indices);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"offset\": ");
        self.write_table_coordinate(
            matrix.offset,
            field_indent,
            json_depth + 1,
            &child_path(path, "offset"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"size\": ");
        self.write_table_size(
            matrix.size,
            field_indent,
            json_depth + 1,
            &child_path(path, "size"),
        )?;
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_unit_format(
        &mut self,
        unit: &UnitFormat,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let field_indent = indent + 1;
        self.out.push_str("{\n");
        self.push_indent(field_indent);
        self.out.push_str("\"format_units\": ");
        self.push_bool(unit.format_units);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"simplify_units\": ");
        self.push_bool(unit.simplify_units);
        self.out.push_str(",\n");
        self.push_indent(field_indent);
        self.out.push_str("\"fractional_unit_exponent\": ");
        self.push_bool(unit.fractional_unit_exponent);
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_result_format_override(
        &mut self,
        format: &ResultFormatOverride,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        let has_fields = format.number_style.is_some()
            || format.precision.is_some()
            || format.show_trailing_zeros.is_some()
            || format.use_e_notation.is_some()
            || format.use_mixed_numbers.is_some()
            || format.radix.is_some()
            || format.complex_display.is_some()
            || format.exponential_threshold.is_some()
            || format.zero_threshold.is_some()
            || format.complex_threshold.is_some()
            || format.matrix.is_some()
            || format.unit.is_some();
        if !has_fields {
            self.out.push_str("{}");
            return Ok(());
        }
        let field_indent = indent + 1;
        let mut first = true;
        self.out.push_str("{\n");
        if let Some(value) = format.number_style {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"number_style\": ");
            self.push_json_string(value.as_str(), &child_path(path, "number_style"))?;
        }
        if let Some(value) = format.precision {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"precision\": ");
            self.out.push_str(&value.to_string());
        }
        if let Some(value) = format.show_trailing_zeros {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"show_trailing_zeros\": ");
            self.push_bool(value);
        }
        if let Some(value) = format.use_e_notation {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"use_e_notation\": ");
            self.push_bool(value);
        }
        if let Some(value) = format.use_mixed_numbers {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"use_mixed_numbers\": ");
            self.push_bool(value);
        }
        if let Some(value) = format.radix {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"radix\": ");
            self.push_json_string(value.as_str(), &child_path(path, "radix"))?;
        }
        if let Some(value) = format.complex_display {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"complex_display\": ");
            self.push_json_string(value.as_str(), &child_path(path, "complex_display"))?;
        }
        if let Some(value) = format.exponential_threshold {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"exponential_threshold\": ");
            self.out.push_str(&value.to_string());
        }
        if let Some(value) = format.zero_threshold {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"zero_threshold\": ");
            self.out.push_str(&value.to_string());
        }
        if let Some(value) = format.complex_threshold {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"complex_threshold\": ");
            self.out.push_str(&value.to_string());
        }
        if let Some(matrix) = &format.matrix {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"matrix\": ");
            self.write_matrix_format_override(
                matrix,
                field_indent,
                json_depth + 1,
                &child_path(path, "matrix"),
            )?;
        }
        if let Some(unit) = &format.unit {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"unit\": ");
            self.write_unit_format_override(
                unit,
                field_indent,
                json_depth + 1,
                &child_path(path, "unit"),
            )?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_matrix_format_override(
        &mut self,
        format: &MatrixFormatOverride,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        if format.is_empty() {
            self.out.push_str("{}");
            return Ok(());
        }
        let field_indent = indent + 1;
        let mut first = true;
        self.out.push_str("{\n");
        if let Some(value) = format.expand_nested_arrays {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"expand_nested_arrays\": ");
            self.push_bool(value);
        }
        if let Some(value) = format.show_indices {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"show_indices\": ");
            self.push_bool(value);
        }
        if let Some(offset) = format.offset {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"offset\": ");
            self.write_table_coordinate(
                offset,
                field_indent,
                json_depth + 1,
                &child_path(path, "offset"),
            )?;
        }
        if let Some(size) = format.size {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"size\": ");
            self.write_table_size(
                size,
                field_indent,
                json_depth + 1,
                &child_path(path, "size"),
            )?;
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_unit_format_override(
        &mut self,
        format: &UnitFormatOverride,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        if format.is_empty() {
            self.out.push_str("{}");
            return Ok(());
        }
        let field_indent = indent + 1;
        let mut first = true;
        self.out.push_str("{\n");
        if let Some(value) = format.format_units {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"format_units\": ");
            self.push_bool(value);
        }
        if let Some(value) = format.simplify_units {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"simplify_units\": ");
            self.push_bool(value);
        }
        if let Some(value) = format.fractional_unit_exponent {
            self.separate_field(&mut first, field_indent);
            self.out.push_str("\"fractional_unit_exponent\": ");
            self.push_bool(value);
        }
        self.out.push('\n');
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_metadata_value(
        &mut self,
        value: &Value,
        indent: usize,
        json_depth: usize,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        match value {
            Value::Null => self.out.push_str("null"),
            Value::Bool(true) => self.out.push_str("true"),
            Value::Bool(false) => self.out.push_str("false"),
            Value::String(text) => self.push_json_string(text, path)?,
            Value::Number(number) => self.write_json_number(number, path)?,
            Value::Array(values) => {
                check_json_depth(json_depth, path)?;
                if values.is_empty() {
                    self.out.push_str("[]");
                } else {
                    self.out.push_str("[\n");
                    for (index, value) in values.iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(",\n");
                        }
                        self.push_indent(indent + 1);
                        self.write_metadata_value(
                            value,
                            indent + 1,
                            json_depth + 1,
                            &index_path(path, index),
                        )?;
                    }
                    self.out.push('\n');
                    self.push_indent(indent);
                    self.out.push(']');
                }
            }
            Value::Object(map) => {
                check_json_depth(json_depth, path)?;
                if map.is_empty() {
                    self.out.push_str("{}");
                } else {
                    self.out.push_str("{\n");
                    let mut entries: Vec<(&String, &Value)> = map.iter().collect();
                    entries.sort_by(|left, right| left.0.cmp(right.0));
                    for (index, (key, value)) in entries.into_iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(",\n");
                        }
                        self.push_indent(indent + 1);
                        self.push_json_string(key, &child_path(path, key))?;
                        self.out.push_str(": ");
                        self.write_metadata_value(
                            value,
                            indent + 1,
                            json_depth + 1,
                            &child_path(path, key),
                        )?;
                    }
                    self.out.push('\n');
                    self.push_indent(indent);
                    self.out.push('}');
                }
            }
        }
        Ok(())
    }

    fn write_json_number(
        &mut self,
        number: &Number,
        path: &JsonPath<'_>,
    ) -> Result<(), McrabError> {
        if let Some(integer) = number.as_i64() {
            self.out.push_str(&integer.to_string());
        } else if let Some(integer) = number.as_u64() {
            self.out.push_str(&integer.to_string());
        } else if let Some(float) = number.as_f64() {
            self.push_f64(float, path)?;
        } else {
            return Err(validation(path, "unsupported JSON number representation"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_regions_round_trip_canonically_without_changing_version_zero() {
        use crate::{ChoiceStyle, ControlKind, ControlRegion, SliderOrientation};
        let mut worksheet = Worksheet::new("Controls round trip");
        worksheet.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::Control(ControlRegion {
                variable: "load".into(),
                label: "Load".into(),
                hide_name: false,
                kind: ControlKind::Slider {
                    min: 0.0,
                    max: 100.0,
                    step: 5.0,
                    orientation: SliderOrientation::Horizontal,
                    value: 25.0,
                    unit: Some("kN".into()),
                },
            }),
        );
        worksheet.add(
            Position { x: 72.0, y: 140.0 },
            RegionKind::Control(ControlRegion {
                variable: "enabled".into(),
                label: "Enabled".into(),
                hide_name: false,
                kind: ControlKind::CheckBox {
                    checked: true,
                    as_number: false,
                    on: 1.0,
                    off: 0.0,
                    unit: None,
                },
            }),
        );
        worksheet.add(
            Position { x: 72.0, y: 190.0 },
            RegionKind::Control(ControlRegion {
                variable: "profile".into(),
                label: "Beam profile".into(),
                hide_name: false,
                kind: ControlKind::choice(
                    ChoiceStyle::DropDown,
                    Some("cm^2"),
                    &[("IPE 100", 10.3), ("IPE 300", 53.8)],
                    1,
                ),
            }),
        );
        worksheet.add(
            Position { x: 72.0, y: 270.0 },
            RegionKind::Control(ControlRegion {
                variable: "factor".into(),
                label: "Factor".into(),
                hide_name: false,
                kind: ControlKind::TextBox {
                    text: "2.5".into(),
                    as_text: false,
                    unit: None,
                },
            }),
        );
        worksheet.add(
            Position { x: 72.0, y: 340.0 },
            RegionKind::Control(ControlRegion {
                variable: "material".into(),
                label: "Material".into(),
                hide_name: false,
                kind: ControlKind::choice(
                    ChoiceStyle::Radio,
                    Some("MPa"),
                    &[("Steel", 235.0), ("Titanium", 880.0)],
                    0,
                ),
            }),
        );
        let bytes = to_mcrab_bytes(&worksheet).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains("\"version\": 0"));
        assert!(text.contains("\"kind\": \"slider\""));
        assert!(text.contains("\"kind\": \"combobox\""));
        assert!(text.contains("\"unit\": \"cm^2\""));
        let loaded = from_mcrab_bytes(&bytes).unwrap();
        assert_eq!(loaded, worksheet);
        assert_eq!(to_mcrab_bytes(&loaded).unwrap(), bytes);

        // Reject unknown control units on both serialize and parse.
        let mut bad = Worksheet::new("Bad unit");
        bad.add(
            Position::default(),
            RegionKind::Control(ControlRegion {
                variable: "bad".into(),
                label: "Bad".into(),
                hide_name: false,
                kind: ControlKind::Slider {
                    min: 0.0,
                    max: 1.0,
                    step: 0.1,
                    orientation: SliderOrientation::Horizontal,
                    value: 0.5,
                    unit: Some("bogus".into()),
                },
            }),
        );
        assert!(matches!(
            to_mcrab_bytes(&bad),
            Err(McrabError::Validation { .. })
        ));
    }

    #[test]
    fn control_settings_survive_saving_and_plain_ones_stay_out_of_the_file() {
        use crate::{ControlKind, ControlRegion};
        let control = |variable: &str, hide_name, kind| {
            RegionKind::Control(ControlRegion {
                variable: variable.into(),
                label: String::new(),
                hide_name,
                kind,
            })
        };
        let check = |on, off, unit: Option<&str>| ControlKind::CheckBox {
            checked: true,
            as_number: true,
            on,
            off,
            unit: unit.map(str::to_string),
        };
        let field = |text: &str, as_text| ControlKind::TextBox {
            text: text.into(),
            as_text,
            unit: None,
        };
        let mut plain = Worksheet::new("Plain");
        plain.add(
            Position::default(),
            control("", false, check(1.0, 0.0, None)),
        );
        plain.add(Position::default(), control("n", false, field("2", false)));
        let text = to_mcrab_string(&plain).unwrap();
        for key in ["hide_name", "\"on\"", "\"off\"", "as_text"] {
            assert!(!text.contains(key), "{key} in {text}");
        }
        assert_eq!(from_mcrab_str(&text).unwrap(), plain);

        let mut worksheet = Worksheet::new("Settings");
        worksheet.add(
            Position::default(),
            control("w", true, check(1.5, 0.5, Some("kN"))),
        );
        worksheet.add(
            Position::default(),
            control("t", false, field("any \"text\"", true)),
        );
        let text = to_mcrab_string(&worksheet).unwrap();
        assert_eq!(from_mcrab_str(&text).unwrap(), worksheet);
        assert!(from_mcrab_str(&text.replace("\"as_text\": true", "\"as_text\": false")).is_err());
    }

    #[test]
    fn tables_of_choices_survive_saving_and_short_ones_keep_their_form() {
        use crate::{ChoiceColumn, ChoiceRow, ChoiceStyle, ControlKind, ControlRegion};
        let control = |kind| {
            RegionKind::Control(ControlRegion {
                variable: "beam".into(),
                label: String::new(),
                hide_name: false,
                kind,
            })
        };
        let column = |title: &str, unit: Option<&str>| ChoiceColumn {
            title: title.into(),
            unit: unit.map(str::to_string),
        };
        let row = |label: &str, values: &[Option<f64>]| ChoiceRow {
            label: label.into(),
            values: values.to_vec(),
        };
        let mut worksheet = Worksheet::new("Choices");
        worksheet.add(
            Position::default(),
            control(ControlKind::Choice {
                style: ChoiceStyle::List,
                columns: vec![column("A", Some("cm^2")), column("W", None)],
                rows: vec![
                    row("IPE 100", &[Some(10.3), Some(34.2)]),
                    row("IPE 200", &[Some(28.5), None]),
                ],
                selected: 1,
            }),
        );
        worksheet.add(
            Position::default(),
            control(ControlKind::Choice {
                style: ChoiceStyle::DropDown,
                columns: vec![column("", None)],
                rows: vec![row("only text", &[None])],
                selected: 0,
            }),
        );
        worksheet.add(
            Position::default(),
            control(ControlKind::Button { pressed: true }),
        );
        let text = to_mcrab_string(&worksheet).unwrap();
        let read = from_mcrab_str(&text).unwrap();
        assert_eq!(read, worksheet);
        assert_eq!(to_mcrab_string(&read).unwrap(), text);

        // Rows with units of their own share the unit of the first one.
        let mut mixed = Worksheet::new("Mixed units");
        let rows = [("short", 5.0), ("long", 2.0)];
        mixed.add(
            Position::default(),
            control(ControlKind::choice(
                ChoiceStyle::Radio,
                Some("mm"),
                &rows,
                0,
            )),
        );
        let text = to_mcrab_string(&mixed).unwrap();
        assert!(!text.contains("columns"));
        let (start, end) = text.split_at(text.rfind("\"mm\"").unwrap());
        let of = |unit: &str| format!("{start}{}", end.replacen("mm", unit, 1));
        let read = from_mcrab_str(&of("m")).unwrap();
        let RegionKind::Control(ControlRegion {
            kind: ControlKind::Choice { rows, .. },
            ..
        }) = &read.regions()[0].kind
        else {
            panic!("choices expected");
        };
        assert!((rows[1].values[0].unwrap() - 2000.0).abs() < 1e-9);
        assert!(from_mcrab_str(&of("kg")).is_err());
    }

    #[test]
    fn control_schema_rejects_invalid_payloads_strictly() {
        use crate::{ChoiceStyle, ControlKind, ControlRegion, SliderOrientation};

        let mut worksheet = Worksheet::new("Strict controls");
        worksheet.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::Control(ControlRegion {
                variable: "load".into(),
                label: "Load".into(),
                hide_name: false,
                kind: ControlKind::Slider {
                    min: 0.0,
                    max: 100.0,
                    step: 5.0,
                    orientation: SliderOrientation::Horizontal,
                    value: 25.0,
                    unit: Some("kN".into()),
                },
            }),
        );
        worksheet.add(
            Position { x: 72.0, y: 140.0 },
            RegionKind::Control(ControlRegion {
                variable: "profile".into(),
                label: "Profile".into(),
                hide_name: false,
                kind: ControlKind::choice(
                    ChoiceStyle::DropDown,
                    Some("cm^2"),
                    &[("IPE 100", 10.3), ("IPE 300", 53.8)],
                    1,
                ),
            }),
        );
        let text = to_mcrab_string(&worksheet).unwrap();
        assert!(text.contains("\"kind\": \"slider\""));
        let assert_invalid = |candidate: String, label: &str| {
            assert_ne!(candidate, text, "fixture replacement failed for {label}");
            assert!(
                matches!(
                    from_mcrab_str(&candidate),
                    Err(McrabError::Validation { .. })
                ),
                "expected validation error for {label}, got {:?}",
                from_mcrab_str(&candidate)
            );
        };
        assert_invalid(
            text.replace("\"kind\": \"slider\"", "\"kind\": \"knob\""),
            "unknown control kind",
        );
        assert_invalid(
            text.replace(
                "\"label\": \"Load\"",
                "\"label\": \"Load\", \"extra\": true",
            ),
            "unknown control field",
        );
        assert_invalid(
            text.replace("\"variable\": \"load\"", "\"variable\": \"not valid\""),
            "invalid variable identifier",
        );
        assert_invalid(
            text.replace("\"unit\": \"kN\"", "\"unit\": \"bogus\""),
            "invalid control unit",
        );
        assert_invalid(
            text.replace("\"step\": 5.0", "\"step\": 0.0"),
            "non-positive slider step",
        );
        assert_invalid(
            text.replace("\"value\": 25.0", "\"value\": 120.0"),
            "slider value out of range",
        );
        assert_invalid(
            text.replace("\"selected\": 1", "\"selected\": 9"),
            "out-of-range combo selection",
        );

        let mut textbox = Worksheet::new("Strict textbox");
        textbox.add(
            Position::default(),
            RegionKind::Control(ControlRegion {
                variable: "factor".into(),
                label: "Factor".into(),
                hide_name: false,
                kind: ControlKind::TextBox {
                    text: "2.5".into(),
                    as_text: false,
                    unit: None,
                },
            }),
        );
        let textbox_text = to_mcrab_string(&textbox).unwrap();
        let malformed_textbox = textbox_text.replace("\"text\": \"2.5\"", "\"text\": \"oops\"");
        assert_ne!(malformed_textbox, textbox_text);
        assert!(matches!(
            from_mcrab_str(&malformed_textbox),
            Err(McrabError::Validation { .. })
        ));
    }

    #[test]
    fn canonical_writer_rejects_duplicate_region_ids() {
        let mut worksheet = Worksheet::new("duplicate ids");
        for id in [1, 2, 1] {
            worksheet.regions.push(Region {
                id,
                pos: Position::default(),
                kind: RegionKind::Text(String::new()),
                disable_calc: false,
                show_border: false,
                optimize: false,
                display_unit: None,
                result_format: None,
                math_format: MathFormat::default(),
                tag: None,
            });
        }
        let error = to_mcrab_string(&worksheet).unwrap_err();
        match error {
            McrabError::Validation { path, message } => {
                assert_eq!(path, "regions[2].id");
                assert!(message.contains("duplicate"));
            }
            other => panic!("expected Validation, got {other:?}"),
        }
    }
}
