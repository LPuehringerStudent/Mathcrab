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
//! - Math regions containing the common `math50` subset: `real` (including
//!   hex/octal/binary literals), `imag`, `complex`, `str`, `parens`,
//!   `unitedValue` with `u:unitMonomial`/`u:unitReference`, `range` (plain
//!   and stepped), `apply` (`plus`, `minus`, `mult`, `div`, `pow`, `neg`,
//!   `sqrt`, `absval`, `not`, comparisons, `and`/`or`, and identifier
//!   function application), `define` (variable and function definitions in
//!   both `function`/`boundVars` and `apply` target forms), and `eval`,
//!   `provenance`, and result metadata wrappers.
//! - Text regions: plain text is extracted from an inline XAML
//!   `FlowDocument`/`Run` tree. When `item-idref` resolves through
//!   `mathcad/_rels/worksheet.xml.rels` to a `*.XamlPackage` part, text is
//!   extracted from its `Xaml/Document.xaml` member (WPF XAML package). A
//!   missing relationship or part falls back to inline text or `""`.
//! - Nested `<regions>` elements, such as math regions embedded inside a text
//!   region, are flattened recursively; embedded regions without coordinates
//!   inherit their parent region position. Mathcad stores region geometry in
//!   WPF device-independent pixels (96 per inch); `left`, `top`, `width`, and
//!   `height` are converted to document points (72 per inch) with the same
//!   `72/96` factor as `WpfUtils.DipsToPoints`. Missing coordinates default to
//!   `0`; when both explicit `width` and `height` are present and positive
//!   they become the region's optional [`crate::Size`].
//!
//! Unsupported math elements (for example `matrix`, `symEval`, or operators
//! outside the subset above) produce [`McdxError::Unsupported`] with the
//! offending element's local name rather than a guessed translation.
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

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use mathcrab_core::{BinOp, CompareOp, Expr, LogicalOp, Statement, lookup_unit_info};
use roxmltree::{Document, Node};
use zip::ZipArchive;

use crate::{Position, RegionKind, Size, Worksheet};

/// OPC part holding the worksheet XML inside an `.mcdx` package.
const WORKSHEET_PART: &str = "mathcad/worksheet.xml";

/// Upper bound on decompressed worksheet XML accepted from an archive.
const MAX_WORKSHEET_XML_BYTES: u64 = 64 * 1024 * 1024;

/// Upper bound on a decompressed `*.XamlPackage` part.
const MAX_FLOW_DOCUMENT_BYTES: u64 = 64 * 1024 * 1024;

/// Upper bound on decompressed `Xaml/Document.xaml` inside a XAML package.
const MAX_FLOW_DOCUMENT_XAML_BYTES: u64 = 64 * 1024 * 1024;

/// OPC relationship part for the worksheet part (`mathcad/worksheet.xml`).
const WORKSHEET_RELS_PART: &str = "mathcad/_rels/worksheet.xml.rels";

/// Mathcad page geometry is stored in WPF device-independent pixels
/// (96 per inch); worksheet positions use document points (72 per inch).
/// Reference: `Ptc.Wpf.WpfUtils.DipsToPoints` (`dips / 96 * 72`).
const POINTS_PER_DIP: f32 = 72.0 / 96.0;

/// Maximum nesting depth of `<regions>` containers.
const MAX_REGION_DEPTH: usize = 64;

/// Maximum nesting depth of math expressions.
const MAX_EXPR_DEPTH: usize = 256;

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

/// Read a `.mcdx` worksheet from an in-memory byte slice.
pub fn read_mcdx_bytes(bytes: &[u8]) -> Result<Worksheet, McdxError> {
    read_mcdx_reader(Cursor::new(bytes))
}

/// Read a `.mcdx` worksheet from a file path.
pub fn read_mcdx_path(path: impl AsRef<Path>) -> Result<Worksheet, McdxError> {
    let file = File::open(path).map_err(McdxError::Io)?;
    read_mcdx_reader(file)
}

/// Read a `.mcdx` worksheet from any seekable reader.
pub fn read_mcdx_reader<R: Read + Seek>(reader: R) -> Result<Worksheet, McdxError> {
    let mut archive = ZipArchive::new(reader).map_err(McdxError::Zip)?;
    let part_name = find_worksheet_part(&archive)?;
    let xml = read_worksheet_xml(&mut archive, &part_name)?;
    let mut parts = McdxParts::new(&mut archive)?;
    parse_worksheet_xml(&xml, &mut parts)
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
    String::from_utf8(bytes).map_err(|error| {
        McdxError::Invalid(format!("{WORKSHEET_PART} is not valid UTF-8: {error}"))
    })
}

fn normalize_part_name(name: &str) -> String {
    name.replace('\\', "/").trim_start_matches('/').to_string()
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

/// Archive access needed while flattening regions (external XAML packages).
struct McdxParts<'a, R: Read + Seek> {
    archive: &'a mut ZipArchive<R>,
    entries: HashMap<String, String>,
    flow_relationships: HashMap<String, String>,
}

impl<'a, R: Read + Seek> McdxParts<'a, R> {
    fn new(archive: &'a mut ZipArchive<R>) -> Result<Self, McdxError> {
        let mut entries = HashMap::new();
        for name in archive.file_names().flatten() {
            entries
                .entry(normalize_part_name(&name))
                .or_insert_with(|| name.into_owned());
        }
        let rels_name = normalize_part_name(WORKSHEET_RELS_PART);
        let flow_relationships = match entries.get(&rels_name).cloned() {
            Some(actual) => {
                let bytes = read_bounded_entry(
                    archive,
                    &actual,
                    MAX_FLOW_DOCUMENT_BYTES,
                    WORKSHEET_RELS_PART,
                )?
                .unwrap_or_default();
                parse_flow_relationships(&bytes)?
            }
            None => HashMap::new(),
        };
        Ok(Self {
            archive,
            entries,
            flow_relationships,
        })
    }

    fn read_part(&mut self, normalized: &str, limit: u64) -> Result<Option<Vec<u8>>, McdxError> {
        let Some(actual) = self.entries.get(normalized).cloned() else {
            return Ok(None);
        };
        read_bounded_entry(self.archive, &actual, limit, normalized)
    }

    fn flow_document_text(&mut self, item_idref: &str) -> Result<Option<String>, McdxError> {
        let Some(target) = self.flow_relationships.get(item_idref).cloned() else {
            return Ok(None);
        };
        let bytes = self
            .read_part(&target, MAX_FLOW_DOCUMENT_BYTES)?
            .ok_or_else(|| {
                McdxError::Invalid(format!(
                    "flowDocument relationship '{item_idref}' targets missing part '{target}'"
                ))
            })?;
        extract_xaml_package_text(&bytes, &target).map(Some)
    }
}

fn parse_flow_relationships(bytes: &[u8]) -> Result<HashMap<String, String>, McdxError> {
    let text = std::str::from_utf8(bytes).map_err(|error| {
        McdxError::Invalid(format!("{WORKSHEET_RELS_PART} is not valid UTF-8: {error}"))
    })?;
    let document = Document::parse(text).map_err(McdxError::Xml)?;
    let root = document.root_element();
    if local_name(root) != "Relationships" {
        return Err(McdxError::Invalid(format!(
            "expected <Relationships> in {WORKSHEET_RELS_PART}, found <{}>",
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

fn extract_xaml_package_text(package: &[u8], target: &str) -> Result<String, McdxError> {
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
    let xaml = String::from_utf8(bytes).map_err(|error| {
        McdxError::Invalid(format!(
            "XamlPackage '{target}' Xaml/Document.xaml is not valid UTF-8: {error}"
        ))
    })?;
    extract_xaml_document_text(&xaml, target)
}

fn extract_xaml_document_text(xaml: &str, target: &str) -> Result<String, McdxError> {
    let document = Document::parse(xaml).map_err(|error| {
        McdxError::Invalid(format!(
            "XamlPackage '{target}' Xaml/Document.xaml is not well-formed XML: {error}"
        ))
    })?;
    let root = document.root_element();
    let mut output = String::new();
    if local_name(root) == "Run" {
        collect_run(root, &mut output);
    } else {
        collect_flow(root, &mut output);
    }
    Ok(output.trim().to_string())
}

fn parse_worksheet_xml<R: Read + Seek>(
    xml: &str,
    parts: &mut McdxParts<'_, R>,
) -> Result<Worksheet, McdxError> {
    let document = Document::parse(xml).map_err(McdxError::Xml)?;
    let root = document.root_element();
    if local_name(root) != "worksheet" {
        return Err(McdxError::Invalid(format!(
            "expected <worksheet> root element, found <{}>",
            local_name(root)
        )));
    }

    let mut regions_found = false;
    let mut worksheet = Worksheet::new("");
    for child in root.children() {
        if child.is_element() && local_name(child) == "regions" {
            regions_found = true;
            flatten_regions(child, &mut worksheet, parts, 0, None)?;
        }
    }
    if !regions_found {
        return Err(McdxError::Invalid(
            "worksheet has no <regions> element".to_string(),
        ));
    }
    Ok(worksheet)
}

fn local_name<'a, 'input>(node: Node<'a, 'input>) -> &'a str {
    node.tag_name().name()
}

fn attr_local<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}

fn flatten_regions<R: Read + Seek>(
    regions: Node<'_, '_>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    depth: usize,
    parent_position: Option<Position>,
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
        flatten_region(child, worksheet, parts, depth, parent_position)?;
    }
    Ok(())
}

fn add_region(worksheet: &mut Worksheet, position: Position, size: Option<Size>, kind: RegionKind) {
    let id = worksheet.add(position, kind);
    if let Some(size) = size {
        worksheet.set_region_size(id, Some(size));
    }
}

fn flatten_region<R: Read + Seek>(
    region: Node<'_, '_>,
    worksheet: &mut Worksheet,
    parts: &mut McdxParts<'_, R>,
    depth: usize,
    parent_position: Option<Position>,
) -> Result<(), McdxError> {
    let position = parse_position(region, parent_position)?;
    let size = parse_region_size(region)?;
    let mut saw_content = false;

    for child in region.children() {
        if !child.is_element() {
            continue;
        }
        match local_name(child) {
            "math" => {
                saw_content = true;
                let statement = parse_math_region(child)?;
                add_region(worksheet, position, size, RegionKind::Math(statement));
            }
            "text" => {
                saw_content = true;
                let text = extract_text(child, parts)?;
                add_region(worksheet, position, size, RegionKind::Text(text));
                for nested in child.children() {
                    if nested.is_element() && local_name(nested) == "regions" {
                        flatten_regions(nested, worksheet, parts, depth + 1, Some(position))?;
                    }
                }
            }
            "regions" => {
                saw_content = true;
                flatten_regions(child, worksheet, parts, depth + 1, Some(position))?;
            }
            "mc14-conversion-loss-annotations" | "metadata" | "indexes" | "rendering" => {}
            other => {
                return Err(McdxError::Unsupported {
                    element: other.to_string(),
                });
            }
        }
    }

    if !saw_content {
        return Err(McdxError::Invalid(
            "region has no supported content".to_string(),
        ));
    }
    Ok(())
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

fn parse_math_region(region: Node<'_, '_>) -> Result<Statement, McdxError> {
    let mut expression_node = None;
    for child in region.children() {
        if !child.is_element() {
            continue;
        }
        match local_name(child) {
            "resultFormat" | "formattingOverride" => {}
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
    match local_name(expression_node) {
        "define" => parse_define(expression_node, 0),
        "eval" => Ok(Statement::Evaluate(parse_eval(expression_node, 0)?)),
        _ => Ok(Statement::Evaluate(parse_expr(expression_node, 0)?)),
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
    let mut children = node.children().filter(|child| child.is_element());
    let target = children
        .next()
        .ok_or_else(|| McdxError::Invalid("define has no target".to_string()))?;
    let value = children
        .next()
        .ok_or_else(|| McdxError::Invalid("define has no expression".to_string()))?;
    if let Some(extra) = children.next() {
        return Err(McdxError::Invalid(format!(
            "unexpected extra <{}> in define",
            local_name(extra)
        )));
    }

    match local_name(target) {
        "id" => {
            let name = parse_id(target)?;
            let expr = parse_expr(value, depth + 1)?;
            Ok(Statement::Define { name, expr })
        }
        "apply" => {
            let mut parts = target.children().filter(|child| child.is_element());
            let callee = parts.next().ok_or_else(|| {
                McdxError::Invalid("define target apply has no callee".to_string())
            })?;
            if local_name(callee) != "id" {
                return Err(McdxError::Unsupported {
                    element: local_name(callee).to_string(),
                });
            }
            let name = parse_id(callee)?;
            let mut params = Vec::new();
            for param in parts {
                if local_name(param) != "id" {
                    return Err(McdxError::Unsupported {
                        element: local_name(param).to_string(),
                    });
                }
                let param_name = parse_id(param)?;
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
            let body = parse_expr(value, depth + 1)?;
            Ok(Statement::DefineFunction { name, params, body })
        }
        "function" => parse_function_define(target, value, depth),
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
    let mut children = function.children().filter(|child| child.is_element());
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
    let name = parse_id(name_node)?;
    let mut params = Vec::new();
    for param_node in bound_vars.children().filter(|child| child.is_element()) {
        let param_node = unwrap_parens(param_node)?;
        if local_name(param_node) != "id" {
            return Err(McdxError::Invalid(format!(
                "function parameter must be an <id>, found <{}>",
                local_name(param_node)
            )));
        }
        let param_name = parse_id(param_node)?;
        if params.iter().any(|existing| existing == &param_name) {
            return Err(McdxError::Invalid(format!(
                "duplicate function parameter '{param_name}' in define"
            )));
        }
        params.push(param_name);
    }
    let body = parse_expr(value, depth + 1)?;
    Ok(Statement::DefineFunction { name, params, body })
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
        let mut children = node.children().filter(|child| child.is_element());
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
        return Err(McdxError::Invalid(
            "math expression nesting is too deep".to_string(),
        ));
    }
    match local_name(node) {
        "real" => parse_real(node),
        "imag" => parse_imag(node),
        "complex" => parse_complex(node, depth),
        "str" => Ok(Expr::String(element_text(node))),
        "parens" => parse_parens(node, depth),
        "range" => parse_range(node, depth),
        "unitedValue" => parse_united_value(node, depth),
        "eval" => parse_eval(node, depth),
        "provenance" => parse_provenance(node, depth),
        "id" => Ok(Expr::Ident(parse_id(node)?)),
        "apply" => parse_apply(node, depth),
        other => Err(McdxError::Unsupported {
            element: other.to_string(),
        }),
    }
}

fn parse_parens(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let mut children = node.children().filter(|child| child.is_element());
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
        .rfind(|child| child.is_element())
        .ok_or_else(|| McdxError::Invalid("provenance has no expression".to_string()))?;
    parse_expr(last, depth + 1)
}

fn parse_apply(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let mut children = node.children().filter(|child| child.is_element());
    let operator_node = children
        .next()
        .ok_or_else(|| McdxError::Invalid("apply has no operator".to_string()))?;
    let operator = local_name(operator_node);
    let operands: Vec<Node<'_, '_>> = children.collect();

    match operator {
        "plus" | "minus" | "mult" | "div" | "pow" | "equal" | "notEqual" | "lessThan"
        | "lessOrEqual" | "greaterThan" | "greaterOrEqual" | "and" | "or" => {
            if operands.len() != 2 {
                return Err(McdxError::Invalid(format!(
                    "binary operator <{operator}> expects 2 operands, got {}",
                    operands.len()
                )));
            }
            let lhs = parse_expr(operands[0], depth + 1)?;
            let rhs = parse_expr(operands[1], depth + 1)?;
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
        "neg" | "sqrt" | "absval" | "not" => {
            if operands.len() != 1 {
                return Err(McdxError::Invalid(format!(
                    "unary operator <{operator}> expects 1 operand, got {}",
                    operands.len()
                )));
            }
            let argument = parse_expr(operands[0], depth + 1)?;
            Ok(match operator {
                "neg" => Expr::Neg(Box::new(argument)),
                "not" => Expr::Not(Box::new(argument)),
                "sqrt" => Expr::Call {
                    name: "sqrt".to_string(),
                    args: vec![argument],
                },
                _ => Expr::Call {
                    name: "abs".to_string(),
                    args: vec![argument],
                },
            })
        }
        "id" => {
            let name = parse_id(operator_node)?;
            let mut args = Vec::new();
            for operand in operands {
                if local_name(operand) == "sequence" {
                    let mut saw_child = false;
                    for child in operand.children().filter(|child| child.is_element()) {
                        saw_child = true;
                        args.push(parse_expr(child, depth + 1)?);
                    }
                    if !saw_child {
                        return Err(McdxError::Invalid("sequence has no arguments".to_string()));
                    }
                } else {
                    args.push(parse_expr(operand, depth + 1)?);
                }
            }
            Ok(Expr::Call { name, args })
        }
        // Function application has an expression as its first child; a
        // non-identifier callee cannot be represented in the Mathcrab AST, so
        // report the offending callee element.
        "real" | "imag" | "complex" | "str" | "parens" | "range" | "unitedValue" | "sequence"
        | "apply" | "define" | "eval" | "function" => Err(McdxError::Unsupported {
            element: operator.to_string(),
        }),
        other => Err(McdxError::Unsupported {
            element: other.to_string(),
        }),
    }
}

fn parse_range(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let children: Vec<Node<'_, '_>> = node.children().filter(|child| child.is_element()).collect();
    if children.len() != 2 {
        return Err(McdxError::Invalid(format!(
            "range expects 2 children, got {}",
            children.len()
        )));
    }
    if local_name(children[0]) == "sequence" {
        let seq: Vec<Node<'_, '_>> = children[0]
            .children()
            .filter(|child| child.is_element())
            .collect();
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
    let children: Vec<Node<'_, '_>> = node.children().filter(|child| child.is_element()).collect();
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

struct ParsedUnitMonomial {
    expr: Expr,
    single_affine: Option<String>,
}

fn parse_unit_monomial(node: Node<'_, '_>) -> Result<ParsedUnitMonomial, McdxError> {
    let references: Vec<Node<'_, '_>> =
        node.children().filter(|child| child.is_element()).collect();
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

/// Resolve Mathcad's unit canonical names to Mathcrab unit symbols.
fn canonical_unit_symbol(canonical: &str) -> Option<String> {
    let name = canonical.trim();
    if name.is_empty() {
        return None;
    }
    if lookup_unit_info(name).is_some() {
        return Some(name.to_string());
    }
    let lower = name.to_ascii_lowercase();
    let direct = match lower.as_str() {
        "meter" | "metre" => Some("m"),
        "kilogram" => Some("kg"),
        "gram" => Some("g"),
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
    };
    if let Some(symbol) = direct {
        return Some(symbol.to_string());
    }
    // Metric prefix names used by Mathcad's unit descriptor canonical names
    // (for example `kilometer`, `millimeter`, `microsecond`, `megawatt`).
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
        let Some(base_symbol) = canonical_unit_symbol(rest) else {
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
    let children: Vec<Node<'_, '_>> = node.children().filter(|child| child.is_element()).collect();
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
    Expr::Binary {
        op: BinOp::Mul,
        lhs: Box::new(Expr::Number(magnitude)),
        rhs: Box::new(Expr::Ident(symbol.to_string())),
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
    let text = element_text(node);
    let name = text.trim();
    if name.is_empty() {
        return Err(McdxError::Invalid("empty <id>".to_string()));
    }
    Ok(name.to_string())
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

fn extract_text<R: Read + Seek>(
    text_region: Node<'_, '_>,
    parts: &mut McdxParts<'_, R>,
) -> Result<String, McdxError> {
    let mut output = String::new();
    for child in text_region.children() {
        if !child.is_element() {
            continue;
        }
        match local_name(child) {
            "FlowDocument" => collect_flow(child, &mut output),
            "Run" => collect_run(child, &mut output),
            _ => {}
        }
    }
    let inline = output.trim().to_string();
    if let Some(item_idref) = attr_local(text_region, "item-idref")
        && !item_idref.trim().is_empty()
        && let Some(text) = parts.flow_document_text(item_idref.trim())?
    {
        return Ok(text);
    }
    Ok(inline)
}

fn collect_run(run: Node<'_, '_>, output: &mut String) {
    for descendant in run.descendants() {
        if descendant.is_text()
            && let Some(chunk) = descendant.text()
        {
            output.push_str(chunk);
        }
    }
}

fn collect_flow(node: Node<'_, '_>, output: &mut String) {
    for child in node.children() {
        if child.is_text() {
            if let Some(chunk) = child.text() {
                if chunk.chars().all(char::is_whitespace) {
                    // Pretty-printed XAML indentation contains line breaks and
                    // is not content. A horizontal whitespace node between
                    // runs (for example `<Run>Hello</Run> <Run>world</Run>`)
                    // is preserved as a single separating space.
                    if !chunk.contains(['\n', '\r'])
                        && !output.is_empty()
                        && !output.chars().last().is_some_and(char::is_whitespace)
                    {
                        output.push(' ');
                    }
                } else {
                    output.push_str(chunk);
                }
            }
        } else if child.is_element() {
            match local_name(child) {
                "Run" => collect_run(child, output),
                "LineBreak" => push_newline(output),
                "Paragraph" | "Section" | "ListItem" | "TableCell" | "BlockUIContainer"
                | "Figure" | "Floater" => {
                    let start = output.len();
                    collect_flow(child, output);
                    if output.len() > start {
                        push_newline(output);
                    }
                }
                _ => collect_flow(child, output),
            }
        }
    }
}

fn push_newline(output: &mut String) {
    if !output.is_empty() && !output.ends_with('\n') {
        output.push('\n');
    }
}
