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
//!   `pages`, `regions`, `settings`, and optional `metadata` (omitted when
//!   empty). Region fields: `id`, `page`, `position`, optional `size`, optional
//!   per-region flags/formatting (`disable_calc`, `show_border`, `optimize`,
//!   `display_unit`, `result_format`; each omitted when at its default/absent),
//!   `kind`, then the kind payload (`statement` for math, `text` for text).
//! - `settings` always emits the legacy v0 `unit_system`, `show_units`, and
//!   `precision` fields. Optional `calculation` and `result_format` objects
//!   carry [`CalculationSettings`] and [`crate::ResultFormat`];
//!   they are omitted when equal to their Prime 12 defaults so existing v0
//!   files keep byte-identical canonical output. When present, missing
//!   subfields default to those same Prime 12 values.
//! - Regions are written sorted by ascending `id`; IDs are unique and stable.
//!   `Worksheet::next_id` is not stored and is recomputed as `max(id) + 1`
//!   (or `0` for an empty worksheet) when loading.
//! - `Statement::Define` is `{"kind":"define","name":...,"expr":...}`,
//!   `Statement::DefineFunction` is
//!   `{"kind":"define_function","name":...,"params":[...],"body":...}`, and
//!   `Statement::Evaluate` is `{"kind":"evaluate","expr":...}`.
//! - Expressions are tagged with `kind`: `number`, `bool`, `string`,
//!   `affine_quantity`, `ident`, `neg`, `not`, `binary` (`op` one of `add`,
//!   `sub`, `mul`, `div`, `pow`), `compare` (`op` one of `eq`, `ne`, `lt`,
//!   `le`, `gt`, `ge`), `logical` (`op` one of `and`, `or`), `vector`
//!   (`items`), `matrix` (`rows`, `cols`, `data`), `range` (`start`, optional
//!   `next`, `end`), `index` (`target`, `indices`), and `call`:
//!   `{"kind":"call","name":...,"args":[...]}`.
//! - Text regions preserve the exact UTF-8 string, including newlines,
//!   quotes, backslashes and non-ASCII characters. No trimming is performed.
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

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp, Statement, is_valid_identifier};
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

use crate::settings::{
    CalculationSettings, ComplexDisplay, MatrixFormat, MatrixFormatOverride, NumberStyle, Radix,
    ResultFormat, ResultFormatOverride, SettingsError, TableCoordinate, TableSize, UnitFormat,
    UnitFormatOverride, ZeroOverZeroPolicy,
};
use crate::{Metadata, Page, Position, Region, RegionKind, Settings, Size, UnitSystem, Worksheet};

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
            | Self::UnsupportedFeature { .. } => None,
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

fn child_path(parent: &str, key: &str) -> String {
    if parent.is_empty() {
        key.to_string()
    } else {
        format!("{parent}.{key}")
    }
}

fn index_path(parent: &str, index: usize) -> String {
    format!("{parent}[{index}]")
}

fn validate_identifier(name: &str, path: &str) -> Result<(), McrabError> {
    if is_valid_identifier(name) {
        Ok(())
    } else {
        Err(validation(
            path,
            format!("identifier {name:?} is not a valid Mathcrab identifier"),
        ))
    }
}

fn check_json_depth(depth: usize, path: &str) -> Result<(), McrabError> {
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
    let mut writer = CanonicalWriter { out: String::new() };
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
    let value = parse_strict_json(text)?;
    let object = expect_object(&value, "$")?;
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

// ---------------------------------------------------------------------------
// Strict JSON parsing
// ---------------------------------------------------------------------------

struct StrictValueSeed {
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for StrictValueSeed {
    type Value = Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(StrictValueVisitor { depth: self.depth })
    }
}

struct StrictValueVisitor {
    depth: usize,
}

impl<'de> Visitor<'de> for StrictValueVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(Value::Number(Number::from(value)))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(Value::Number(Number::from(value)))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("non-finite JSON number"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(Value::String(value.to_string()))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(Value::String(value))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        if self.depth > MAX_JSON_DEPTH {
            return Err(de::Error::custom(format!(
                "JSON nesting exceeds maximum depth {MAX_JSON_DEPTH}"
            )));
        }
        let mut values = Vec::new();
        while let Some(value) = seq.next_element_seed(StrictValueSeed {
            depth: self.depth + 1,
        })? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        if self.depth > MAX_JSON_DEPTH {
            return Err(de::Error::custom(format!(
                "JSON nesting exceeds maximum depth {MAX_JSON_DEPTH}"
            )));
        }
        let mut values = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if values.contains_key(&key) {
                return Err(de::Error::custom(format!("duplicate object key {key:?}")));
            }
            let value = map.next_value_seed(StrictValueSeed {
                depth: self.depth + 1,
            })?;
            values.insert(key, value);
        }
        Ok(Value::Object(values))
    }
}

fn parse_strict_json(text: &str) -> Result<Value, McrabError> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    deserializer.disable_recursion_limit();
    let value = StrictValueSeed { depth: 1 }
        .deserialize(&mut deserializer)
        .map_err(map_json_error)?;
    deserializer.end().map_err(map_json_error)?;
    Ok(value)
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

fn expect_object<'a>(value: &'a Value, path: &str) -> Result<&'a Map<String, Value>, McrabError> {
    value
        .as_object()
        .ok_or_else(|| validation(path, "expected a JSON object"))
}

fn check_unknown_fields(
    object: &Map<String, Value>,
    allowed: &[&str],
    path: &str,
) -> Result<(), McrabError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(validation(
                child_path(path, key),
                format!("unknown field {key:?}"),
            ));
        }
    }
    Ok(())
}

fn require_field<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<&'a Value, McrabError> {
    object
        .get(key)
        .ok_or_else(|| validation(child_path(path, key), "missing required field"))
}

fn require_string<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<&'a str, McrabError> {
    let field_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    value
        .as_str()
        .ok_or_else(|| validation(field_path, "expected a string"))
}

fn require_bool(object: &Map<String, Value>, key: &str, path: &str) -> Result<bool, McrabError> {
    let field_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    value
        .as_bool()
        .ok_or_else(|| validation(field_path, "expected a boolean"))
}

fn require_u64(object: &Map<String, Value>, key: &str, path: &str) -> Result<u64, McrabError> {
    let field_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    value.as_u64().ok_or_else(|| {
        validation(
            field_path,
            "expected a non-negative integer representable as u64",
        )
    })
}

fn require_f64(object: &Map<String, Value>, key: &str, path: &str) -> Result<f64, McrabError> {
    let field_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    let number = value
        .as_f64()
        .ok_or_else(|| validation(&field_path, "expected a JSON number"))?;
    if !number.is_finite() {
        return Err(validation(&field_path, "expected a finite number"));
    }
    Ok(number)
}

fn number_to_f32(number: f64, path: &str) -> Result<f32, McrabError> {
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

fn parse_positive_f32(number: f64, path: &str, max: Option<f32>) -> Result<f32, McrabError> {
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

fn parse_worksheet(object: &Map<String, Value>) -> Result<Worksheet, McrabError> {
    let found_format = match object.get("format") {
        None => "missing".to_string(),
        Some(Value::String(value)) => format!("{value:?}"),
        Some(_) => "<non-string>".to_string(),
    };
    if object.get("format").and_then(Value::as_str) != Some(FORMAT_NAME) {
        return Err(McrabError::UnsupportedFormat(found_format));
    }

    let found_version = match object.get("version") {
        None => "missing".to_string(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::String(value)) => format!("{value:?}"),
        Some(other) => other.to_string(),
    };
    match object.get("version") {
        Some(Value::Number(number)) => match number.as_u64() {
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
            "format", "version", "title", "pages", "regions", "settings", "metadata",
        ],
        "",
    )?;

    let title = require_string(object, "title", "")?.to_string();
    let pages = parse_pages(require_field(object, "pages", "")?)?;
    let regions = parse_regions(require_field(object, "regions", "")?, pages.len())?;
    let (settings, calculation, result_format) =
        parse_worksheet_settings(require_field(object, "settings", "")?)?;
    let metadata = match object.get("metadata") {
        Some(value) => parse_metadata(value)?,
        None => Metadata::new(),
    };

    let mut next_id = 0u64;
    let mut region_sizes = std::collections::BTreeMap::new();
    let mut region_pages = std::collections::BTreeMap::new();
    for (index, parsed) in regions.iter().enumerate() {
        let max_next = parsed.id.checked_add(1).ok_or_else(|| {
            validation(
                child_path(&index_path("regions", index), "id"),
                "region id u64::MAX leaves no representable next id",
            )
        })?;
        if max_next > next_id {
            next_id = max_next;
        }
        if let Some(size) = parsed.size {
            region_sizes.insert(parsed.id, size);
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
        metadata,
        region_sizes,
        region_pages,
        regions: regions.into_iter().map(|parsed| parsed.region).collect(),
        next_id,
    })
}

struct ParsedRegion {
    id: u64,
    page: usize,
    size: Option<Size>,
    region: Region,
}

fn parse_pages(value: &Value) -> Result<Vec<Page>, McrabError> {
    let array = value
        .as_array()
        .ok_or_else(|| validation("pages", "expected an array of pages"))?;
    if array.is_empty() {
        return Err(validation("pages", "must contain at least one page"));
    }
    let mut pages = Vec::with_capacity(array.len());
    for (index, value) in array.iter().enumerate() {
        let path = index_path("pages", index);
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

fn parse_worksheet_settings(
    value: &Value,
) -> Result<(Settings, CalculationSettings, ResultFormat), McrabError> {
    let object = expect_object(value, "settings")?;
    check_unknown_fields(
        object,
        &[
            "unit_system",
            "show_units",
            "precision",
            "calculation",
            "result_format",
        ],
        "settings",
    )?;
    let unit_system = match require_string(object, "unit_system", "settings")? {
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
    let show_units = require_bool(object, "show_units", "settings")?;
    let precision_value = require_u64(object, "precision", "settings")?;
    if !(1..=15).contains(&precision_value) {
        return Err(validation(
            "settings.precision",
            format!("precision {precision_value} is outside 1..=15"),
        ));
    }
    let calculation = match object.get("calculation") {
        Some(value) => parse_calculation_settings(value, "settings.calculation")?,
        None => CalculationSettings::default(),
    };
    let result_format = match object.get("result_format") {
        Some(value) => parse_result_format(value, "settings.result_format")?,
        None => ResultFormat::default(),
    };
    Ok((
        Settings {
            unit_system,
            show_units,
            precision: precision_value as u8,
        },
        calculation,
        result_format,
    ))
}

fn optional_bool(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<Option<bool>, McrabError> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(validation(child_path(path, key), "expected a boolean")),
    }
}

fn optional_u64(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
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
    object: &Map<String, Value>,
    key: &str,
    path: &str,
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
    object: &Map<String, Value>,
    key: &str,
    path: &str,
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
    object: &Map<String, Value>,
    key: &str,
    path: &str,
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
    object: &Map<String, Value>,
    key: &str,
    path: &str,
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
    object: &Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<Option<T>, McrabError>
where
    T: std::str::FromStr<Err = SettingsError>,
{
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(token)) => token
            .parse::<T>()
            .map(Some)
            .map_err(|error| validation(child_path(path, key), error.message)),
        Some(_) => Err(validation(child_path(path, key), "expected a string")),
    }
}

fn validate_parsed_settings<T>(
    result: &T,
    path: &str,
    validate: impl FnOnce(&T) -> Result<(), SettingsError>,
) -> Result<(), McrabError> {
    validate(result).map_err(|error| validation(child_path(path, &error.field), error.message))
}

fn parse_calculation_settings(
    value: &Value,
    path: &str,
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

fn parse_number_style(object: &Map<String, Value>, path: &str) -> Result<NumberStyle, McrabError> {
    Ok(
        optional_token::<NumberStyle>(object, "number_style", path)?
            .unwrap_or(NumberStyle::General),
    )
}

fn parse_radix(object: &Map<String, Value>, path: &str) -> Result<Radix, McrabError> {
    Ok(optional_token::<Radix>(object, "radix", path)?.unwrap_or(Radix::Decimal))
}

fn parse_complex_display(
    object: &Map<String, Value>,
    path: &str,
) -> Result<ComplexDisplay, McrabError> {
    Ok(
        optional_token::<ComplexDisplay>(object, "complex_display", path)?
            .unwrap_or(ComplexDisplay::CartesianI),
    )
}

fn parse_result_format(value: &Value, path: &str) -> Result<ResultFormat, McrabError> {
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

fn parse_matrix_format(value: &Value, path: &str) -> Result<MatrixFormat, McrabError> {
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

fn parse_unit_format(value: &Value, path: &str) -> Result<UnitFormat, McrabError> {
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

fn parse_table_coordinate(value: &Value, path: &str) -> Result<TableCoordinate, McrabError> {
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

fn parse_table_size(value: &Value, path: &str) -> Result<TableSize, McrabError> {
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
    value: &Value,
    path: &str,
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
    value: &Value,
    path: &str,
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

fn parse_unit_format_override(value: &Value, path: &str) -> Result<UnitFormatOverride, McrabError> {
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
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<String>, McrabError> {
    match object.get("display_unit") {
        None => Ok(None),
        Some(Value::String(unit)) => {
            if unit.trim().is_empty() {
                return Err(validation(
                    child_path(path, "display_unit"),
                    "expected a non-empty unit symbol",
                ));
            }
            Ok(Some(unit.clone()))
        }
        Some(_) => Err(validation(
            child_path(path, "display_unit"),
            "expected a string",
        )),
    }
}

fn parse_metadata(value: &Value) -> Result<Metadata, McrabError> {
    let object = expect_object(value, "metadata")?;
    let len = serde_json::to_vec(object)
        .map_err(|error| validation("metadata", format!("cannot encode metadata: {error}")))?
        .len();
    if len > MAX_METADATA_BYTES {
        return Err(validation(
            "metadata",
            format!("metadata is {len} bytes, exceeding maximum {MAX_METADATA_BYTES} bytes"),
        ));
    }
    Ok(object.clone())
}

fn parse_regions(value: &Value, page_count: usize) -> Result<Vec<ParsedRegion>, McrabError> {
    let array = value
        .as_array()
        .ok_or_else(|| validation("regions", "expected an array of regions"))?;
    if array.len() > MAX_REGIONS {
        return Err(validation(
            "regions",
            format!("region count {} exceeds maximum {MAX_REGIONS}", array.len()),
        ));
    }
    let mut seen_ids = HashSet::with_capacity(array.len());
    let mut regions = Vec::with_capacity(array.len());
    for (index, value) in array.iter().enumerate() {
        let path = index_path("regions", index);
        let object = expect_object(value, &path)?;
        let id = require_u64(object, "id", &path)?;
        if !seen_ids.insert(id) {
            return Err(validation(
                child_path(&path, "id"),
                format!("duplicate region id {id}"),
            ));
        }
        let page_u64 = require_u64(object, "page", &path)?;
        let page = usize::try_from(page_u64).map_err(|_| {
            validation(
                child_path(&path, "page"),
                format!("page index {page_u64} does not fit in usize"),
            )
        })?;
        if page >= page_count {
            return Err(validation(
                child_path(&path, "page"),
                format!("page index {page} out of range for {page_count} page(s)"),
            ));
        }
        let position = parse_position(
            require_field(object, "position", &path)?,
            &child_path(&path, "position"),
        )?;
        let size_path = child_path(&path, "size");
        let size = match object.get("size") {
            Some(value) => Some(parse_size(value, &size_path)?),
            None => None,
        };
        let disable_calc = optional_bool(object, "disable_calc", &path)?.unwrap_or(false);
        let show_border = optional_bool(object, "show_border", &path)?.unwrap_or(false);
        let optimize = optional_bool(object, "optimize", &path)?.unwrap_or(false);
        let display_unit = parse_optional_display_unit(object, &path)?;
        let result_format = match object.get("result_format") {
            Some(value) => Some(parse_result_format_override(
                value,
                &child_path(&path, "result_format"),
            )?),
            None => None,
        };
        let kind_path = child_path(&path, "kind");
        let kind = require_field(object, "kind", &path)?
            .as_str()
            .ok_or_else(|| validation(&kind_path, "expected a string"))?;
        let (allowed, region_kind) = match kind {
            "math" => {
                let statement = parse_statement(
                    require_field(object, "statement", &path)?,
                    &child_path(&path, "statement"),
                )?;
                (
                    &[
                        "id",
                        "page",
                        "position",
                        "size",
                        "kind",
                        "statement",
                        "disable_calc",
                        "show_border",
                        "optimize",
                        "display_unit",
                        "result_format",
                    ][..],
                    RegionKind::Math(statement),
                )
            }
            "text" => {
                let text = require_string(object, "text", &path)?.to_string();
                (
                    &[
                        "id",
                        "page",
                        "position",
                        "size",
                        "kind",
                        "text",
                        "disable_calc",
                        "show_border",
                        "optimize",
                        "display_unit",
                        "result_format",
                    ][..],
                    RegionKind::Text(text),
                )
            }
            other => {
                return Err(unsupported_feature(
                    kind_path,
                    format!("unknown or reserved region kind {other:?}"),
                ));
            }
        };
        check_unknown_fields(object, allowed, &path)?;
        regions.push(ParsedRegion {
            id,
            page,
            size,
            region: Region {
                id,
                pos: position,
                kind: region_kind,
                disable_calc,
                show_border,
                optimize,
                display_unit,
                result_format,
            },
        });
    }
    Ok(regions)
}

fn parse_position(value: &Value, path: &str) -> Result<Position, McrabError> {
    let object = expect_object(value, path)?;
    check_unknown_fields(object, &["x", "y"], path)?;
    let x_path = child_path(path, "x");
    let y_path = child_path(path, "y");
    let x = number_to_f32(require_f64(object, "x", path)?, &x_path)?;
    let y = number_to_f32(require_f64(object, "y", path)?, &y_path)?;
    Ok(Position { x, y })
}

fn parse_size(value: &Value, path: &str) -> Result<Size, McrabError> {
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

fn parse_statement(value: &Value, path: &str) -> Result<Statement, McrabError> {
    let object = expect_object(value, path)?;
    let kind_path = child_path(path, "kind");
    let kind = require_field(object, "kind", path)?
        .as_str()
        .ok_or_else(|| validation(&kind_path, "expected a string"))?;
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
        "define_function" => {
            check_unknown_fields(object, &["kind", "name", "params", "body"], path)?;
            let name = require_string(object, "name", path)?;
            validate_identifier(name, &child_path(path, "name"))?;
            let params_path = child_path(path, "params");
            let params_value = require_field(object, "params", path)?;
            let params_array = params_value
                .as_array()
                .ok_or_else(|| validation(&params_path, "expected an array of parameter names"))?;
            let mut params = Vec::with_capacity(params_array.len());
            for (index, param) in params_array.iter().enumerate() {
                let param_path = index_path(&params_path, index);
                let param_name = param
                    .as_str()
                    .ok_or_else(|| validation(&param_path, "expected a parameter name string"))?;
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
        other => Err(unsupported_feature(
            kind_path,
            format!("unknown or reserved statement kind {other:?}"),
        )),
    }
}

fn parse_expr_list(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
    depth: usize,
) -> Result<Vec<Expr>, McrabError> {
    let list_path = child_path(path, key);
    let value = require_field(object, key, path)?;
    let array = value
        .as_array()
        .ok_or_else(|| validation(&list_path, "expected an array of expressions"))?;
    let mut items = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        items.push(parse_expr(item, &index_path(&list_path, index), depth + 1)?);
    }
    Ok(items)
}

fn parse_expr(value: &Value, path: &str, depth: usize) -> Result<Expr, McrabError> {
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
        .ok_or_else(|| validation(&kind_path, "expected a string"))?;
    match kind {
        "number" => {
            check_unknown_fields(object, &["kind", "value"], path)?;
            let number_path = child_path(path, "value");
            let value = require_field(object, "value", path)?;
            let number = value
                .as_f64()
                .ok_or_else(|| validation(&number_path, "expected a JSON number"))?;
            if !number.is_finite() {
                return Err(validation(&number_path, "expected a finite number"));
            }
            Ok(Expr::Number(number))
        }
        "ident" => {
            check_unknown_fields(object, &["kind", "name"], path)?;
            let name = require_string(object, "name", path)?;
            validate_identifier(name, &child_path(path, "name"))?;
            Ok(Expr::Ident(name.to_string()))
        }
        "neg" => {
            check_unknown_fields(object, &["kind", "expr"], path)?;
            let expr = parse_expr(
                require_field(object, "expr", path)?,
                &child_path(path, "expr"),
                depth + 1,
            )?;
            Ok(Expr::Neg(Box::new(expr)))
        }
        "binary" => {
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
        "bool" => {
            check_unknown_fields(object, &["kind", "value"], path)?;
            let value_path = child_path(path, "value");
            let value = require_field(object, "value", path)?
                .as_bool()
                .ok_or_else(|| validation(value_path, "expected a boolean"))?;
            Ok(Expr::Bool(value))
        }
        "string" => {
            check_unknown_fields(object, &["kind", "value"], path)?;
            let value = require_string(object, "value", path)?;
            Ok(Expr::String(value.to_string()))
        }
        "affine_quantity" => {
            check_unknown_fields(object, &["kind", "value", "unit"], path)?;
            let value_path = child_path(path, "value");
            let value = require_field(object, "value", path)?
                .as_f64()
                .ok_or_else(|| validation(&value_path, "expected a JSON number"))?;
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
        "not" => {
            check_unknown_fields(object, &["kind", "expr"], path)?;
            let expr = parse_expr(
                require_field(object, "expr", path)?,
                &child_path(path, "expr"),
                depth + 1,
            )?;
            Ok(Expr::Not(Box::new(expr)))
        }
        "compare" => {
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
        "logical" => {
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
        "vector" => {
            check_unknown_fields(object, &["kind", "items"], path)?;
            let items = parse_expr_list(object, "items", path, depth)?;
            Ok(Expr::Vector(items))
        }
        "matrix" => {
            check_unknown_fields(object, &["kind", "rows", "cols", "data"], path)?;
            let rows_path = child_path(path, "rows");
            let rows = usize::try_from(require_u64(object, "rows", path)?)
                .map_err(|_| validation(&rows_path, "row count does not fit in usize"))?;
            let cols_path = child_path(path, "cols");
            let cols = usize::try_from(require_u64(object, "cols", path)?)
                .map_err(|_| validation(&cols_path, "column count does not fit in usize"))?;
            if rows == 0 || cols == 0 {
                return Err(validation(
                    if rows == 0 { rows_path } else { cols_path },
                    "matrix dimensions must be non-zero",
                ));
            }
            let expected = rows.checked_mul(cols).ok_or_else(|| {
                validation(child_path(path, "data"), "matrix dimensions overflow")
            })?;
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
        "range" => {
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
        "index" => {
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
        "call" => {
            check_unknown_fields(object, &["kind", "name", "args"], path)?;
            let name = require_string(object, "name", path)?;
            validate_identifier(name, &child_path(path, "name"))?;
            let args_path = child_path(path, "args");
            let args_value = require_field(object, "args", path)?;
            let args_array = args_value
                .as_array()
                .ok_or_else(|| validation(&args_path, "expected an array of expressions"))?;
            let mut args = Vec::with_capacity(args_array.len());
            for (index, arg) in args_array.iter().enumerate() {
                args.push(parse_expr(arg, &index_path(&args_path, index), depth + 1)?);
            }
            Ok(Expr::Call {
                name: name.to_string(),
                args,
            })
        }
        other => Err(unsupported_feature(
            kind_path,
            format!("unknown or reserved expression kind {other:?}"),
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
        let path = index_path("pages", index);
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
        "settings.calculation",
        CalculationSettings::validate,
    )?;
    validate_parsed_settings(
        &worksheet.result_format,
        "settings.result_format",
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
    let mut seen = BTreeSet::new();
    for (index, region) in worksheet.regions.iter().enumerate() {
        let path = index_path("regions", index);
        if !seen.insert(region.id) {
            return Err(validation(
                child_path(&path, "id"),
                format!("duplicate region id {}", region.id),
            ));
        }
        if !region.pos.x.is_finite() {
            return Err(validation(
                child_path(&child_path(&path, "position"), "x"),
                "expected a finite number",
            ));
        }
        if !region.pos.y.is_finite() {
            return Err(validation(
                child_path(&child_path(&path, "position"), "y"),
                "expected a finite number",
            ));
        }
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
        if let Some(size) = worksheet.region_sizes.get(&region.id) {
            validate_positive_f32(
                size.width,
                &child_path(&child_path(&path, "size"), "width"),
                None,
            )?;
            validate_positive_f32(
                size.height,
                &child_path(&child_path(&path, "size"), "height"),
                None,
            )?;
        }
        if let Some(display_unit) = &region.display_unit
            && display_unit.trim().is_empty()
        {
            return Err(validation(
                child_path(&path, "display_unit"),
                "expected a non-empty unit symbol",
            ));
        }
        if let Some(result_format) = &region.result_format {
            validate_parsed_settings(
                result_format,
                &child_path(&path, "result_format"),
                ResultFormatOverride::validate,
            )?;
        }
    }
    validate_metadata(&worksheet.metadata)?;
    Ok(())
}

fn validate_positive_f32(value: f32, path: &str, max: Option<f32>) -> Result<(), McrabError> {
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
        check_json_depth(2, "metadata")?;
        for (key, value) in metadata {
            validate_metadata_value(value, 3, &child_path("metadata", key))?;
        }
    }
    Ok(())
}

fn validate_metadata_value(value: &Value, depth: usize, path: &str) -> Result<(), McrabError> {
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
}

impl CanonicalWriter {
    fn push_indent(&mut self, level: usize) {
        for _ in 0..level {
            self.out.push_str("  ");
        }
    }

    fn push_json_string(&mut self, value: &str, path: &str) -> Result<(), McrabError> {
        let encoded = serde_json::to_string(value)
            .map_err(|error| validation(path, format!("cannot encode string: {error}")))?;
        self.out.push_str(&encoded);
        Ok(())
    }

    fn push_f32(&mut self, value: f32, path: &str) -> Result<(), McrabError> {
        if !value.is_finite() {
            return Err(validation(path, "expected a finite number"));
        }
        let normalized = if value == 0.0 { 0.0 } else { value };
        let encoded = serde_json::to_string(&normalized)
            .map_err(|error| validation(path, format!("cannot encode number: {error}")))?;
        self.out.push_str(&encoded);
        Ok(())
    }

    fn push_f64(&mut self, value: f64, path: &str) -> Result<(), McrabError> {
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
        self.push_json_string(FORMAT_NAME, "format")?;
        self.out.push_str(",\n");
        self.push_indent(1);
        self.out.push_str("\"version\": ");
        self.out.push_str(&FORMAT_VERSION.to_string());
        self.out.push_str(",\n");
        self.push_indent(1);
        self.out.push_str("\"title\": ");
        self.push_json_string(&worksheet.title, "title")?;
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
                    &child_path(&index_path("pages", index), "width"),
                )?;
                self.out.push_str(",\n");
                self.push_indent(3);
                self.out.push_str("\"height\": ");
                self.push_f32(
                    page.height,
                    &child_path(&index_path("pages", index), "height"),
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
                let size = worksheet.region_sizes.get(&region.id).copied();
                self.write_region(region, page, size, 2, 3, &index_path("regions", index))?;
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
        self.push_json_string(unit_system, "settings.unit_system")?;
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
            self.write_calculation_settings(&worksheet.calculation, 2, 3, "settings.calculation")?;
        }
        if worksheet.result_format != ResultFormat::default() {
            self.out.push_str(",\n");
            self.push_indent(2);
            self.out.push_str("\"result_format\": ");
            self.write_result_format(&worksheet.result_format, 2, 3, "settings.result_format")?;
        }
        self.out.push('\n');
        self.push_indent(1);
        self.out.push('}');

        if !worksheet.metadata.is_empty() {
            self.out.push_str(",\n");
            self.push_indent(1);
            self.out.push_str("\"metadata\": ");
            let metadata = Value::Object(worksheet.metadata.clone());
            self.write_metadata_value(&metadata, 1, 2, "metadata")?;
        }
        self.out.push_str("\n}");
        Ok(())
    }

    fn write_region(
        &mut self,
        region: &Region,
        page: usize,
        size: Option<Size>,
        indent: usize,
        json_depth: usize,
        path: &str,
    ) -> Result<(), McrabError> {
        check_json_depth(json_depth, path)?;
        self.push_indent(indent);
        self.out.push_str("{\n");
        let field_indent = indent + 1;
        self.push_indent(field_indent);
        self.out.push_str("\"id\": ");
        self.out.push_str(&region.id.to_string());
        self.out.push_str(",\n");

        self.push_indent(field_indent);
        self.out.push_str("\"page\": ");
        let page_u64 = u64::try_from(page)
            .map_err(|_| validation(child_path(path, "page"), "page index does not fit in u64"))?;
        self.out.push_str(&page_u64.to_string());
        self.out.push_str(",\n");

        self.push_indent(field_indent);
        self.out.push_str("\"position\": {\n");
        self.push_indent(field_indent + 1);
        self.out.push_str("\"x\": ");
        self.push_f32(
            region.pos.x,
            &child_path(&child_path(path, "position"), "x"),
        )?;
        self.out.push_str(",\n");
        self.push_indent(field_indent + 1);
        self.out.push_str("\"y\": ");
        self.push_f32(
            region.pos.y,
            &child_path(&child_path(path, "position"), "y"),
        )?;
        self.out.push('\n');
        self.push_indent(field_indent);
        self.out.push('}');
        if let Some(size) = size {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"size\": {\n");
            self.push_indent(field_indent + 1);
            self.out.push_str("\"width\": ");
            self.push_f32(size.width, &child_path(&child_path(path, "size"), "width"))?;
            self.out.push_str(",\n");
            self.push_indent(field_indent + 1);
            self.out.push_str("\"height\": ");
            self.push_f32(
                size.height,
                &child_path(&child_path(path, "size"), "height"),
            )?;
            self.out.push('\n');
            self.push_indent(field_indent);
            self.out.push('}');
        }
        if region.disable_calc {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"disable_calc\": true");
        }
        if region.show_border {
            self.out.push_str(",\n");
            self.push_indent(field_indent);
            self.out.push_str("\"show_border\": true");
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
        }
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_statement(
        &mut self,
        statement: &Statement,
        indent: usize,
        json_depth: usize,
        path: &str,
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
        }
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_expr(
        &mut self,
        expr: &Expr,
        indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &str,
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
            Expr::Number(value) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"number\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"value\": ");
                self.push_f64(*value, &child_path(path, "value"))?;
                self.out.push('\n');
            }
            Expr::Bool(flag) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"bool\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"value\": ");
                self.out.push_str(if *flag { "true" } else { "false" });
                self.out.push('\n');
            }
            Expr::String(text) => {
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"string\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"value\": ");
                self.push_json_string(text, &child_path(path, "value"))?;
                self.out.push('\n');
            }
            Expr::AffineQuantity { value, unit } => {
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
                self.push_f64(*value, &child_path(path, "value"))?;
                self.out.push_str(",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"unit\": ");
                self.push_json_string(unit, &child_path(path, "unit"))?;
                self.out.push('\n');
            }
            Expr::Ident(name) => {
                validate_identifier(name, &child_path(path, "name"))?;
                self.push_indent(field_indent);
                self.out.push_str("\"kind\": \"ident\",\n");
                self.push_indent(field_indent);
                self.out.push_str("\"name\": ");
                self.push_json_string(name, &child_path(path, "name"))?;
                self.out.push('\n');
            }
            Expr::Neg(inner) => {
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
            }
            Expr::Not(inner) => {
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
            }
            Expr::Compare { op, lhs, rhs } => {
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
            }
            Expr::Logical { op, lhs, rhs } => {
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
            }
            Expr::Vector(items) => {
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
            }
            Expr::Matrix { rows, cols, data } => {
                if *rows == 0 || *cols == 0 {
                    return Err(validation(path, "matrix dimensions must be non-zero"));
                }
                let expected = rows.checked_mul(*cols).ok_or_else(|| {
                    validation(child_path(path, "data"), "matrix dimensions overflow")
                })?;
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
            }
            Expr::Range { start, next, end } => {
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
            }
            Expr::Index { target, indices } => {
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
            }
            Expr::Derivative { .. }
            | Expr::PartialDerivative { .. }
            | Expr::Integral { .. }
            | Expr::Summation { .. }
            | Expr::Product { .. }
            | Expr::Gradient { .. }
            | Expr::Limit { .. } => {
                return Err(unsupported_feature(
                    path,
                    "calculus AST serialization is not yet supported in .mcrab v0",
                ));
            }
            Expr::Program(_) => {
                return Err(unsupported_feature(
                    path,
                    "program AST serialization is not yet supported in .mcrab v0",
                ));
            }
            Expr::Call { name, args } => {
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
            }
            Expr::Binary { op, lhs, rhs } => {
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
            }
        }
        self.push_indent(indent);
        self.out.push('}');
        Ok(())
    }

    fn write_expr_list(
        &mut self,
        items: &[Expr],
        indent: usize,
        json_depth: usize,
        ast_depth: usize,
        path: &str,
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
        path: &str,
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
        path: &str,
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
        path: &str,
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
        path: &str,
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
        path: &str,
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
        path: &str,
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
        path: &str,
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
        path: &str,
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
        path: &str,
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
        path: &str,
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

    fn write_json_number(&mut self, number: &Number, path: &str) -> Result<(), McrabError> {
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
