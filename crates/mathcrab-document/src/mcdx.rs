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
//! - Math regions containing the `math50` subset: `real`, `id`, `parens`,
//!   `apply` (`plus`, `minus`, `mult`, `div`, `pow`, `neg`, `sqrt`, `absval`,
//!   and function application where the callee is an `id`), `define`
//!   (variable and simple identifier-parameter function definitions), and
//!   `eval` (the wrapped expression is returned as an evaluation).
//! - Text regions: plain text is extracted from an inline XAML
//!   `FlowDocument`/`Run` tree. When `item-idref` resolves through
//!   `mathcad/_rels/worksheet.xml.rels` to a `*.XamlPackage` part, text is
//!   extracted from its `Xaml/Document.xaml` member (WPF XAML package). A
//!   missing relationship or part falls back to inline text or `""`.
//! - Nested `<regions>` elements, such as math regions embedded inside a text
//!   region, are flattened recursively. Mathcad stores region geometry in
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

use mathcrab_core::{BinOp, Expr, Statement};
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
                    element: "apply".to_string(),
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
        other => Err(McdxError::Unsupported {
            element: other.to_string(),
        }),
    }
}

fn parse_expr(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    if depth > MAX_EXPR_DEPTH {
        return Err(McdxError::Invalid(
            "math expression nesting is too deep".to_string(),
        ));
    }
    match local_name(node) {
        "real" => parse_real(node),
        "id" => Ok(Expr::Ident(parse_id(node)?)),
        "parens" => parse_parens(node, depth),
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

fn parse_apply(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let mut children = node.children().filter(|child| child.is_element());
    let operator_node = children
        .next()
        .ok_or_else(|| McdxError::Invalid("apply has no operator".to_string()))?;
    let operator = local_name(operator_node);
    let operands: Vec<Node<'_, '_>> = children.collect();

    if operator == "id" {
        let name = parse_id(operator_node)?;
        let mut args = Vec::with_capacity(operands.len());
        for operand in operands {
            args.push(parse_expr(operand, depth + 1)?);
        }
        return Ok(Expr::Call { name, args });
    }

    match operator {
        "plus" | "minus" | "mult" | "div" | "pow" => {
            if operands.len() != 2 {
                return Err(McdxError::Invalid(format!(
                    "binary operator <{operator}> expects 2 operands, got {}",
                    operands.len()
                )));
            }
            let op = match operator {
                "plus" => BinOp::Add,
                "minus" => BinOp::Sub,
                "mult" => BinOp::Mul,
                "div" => BinOp::Div,
                _ => BinOp::Pow,
            };
            let lhs = parse_expr(operands[0], depth + 1)?;
            let rhs = parse_expr(operands[1], depth + 1)?;
            Ok(Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            })
        }
        "neg" | "sqrt" | "absval" => {
            if operands.len() != 1 {
                return Err(McdxError::Invalid(format!(
                    "unary operator <{operator}> expects 1 operand, got {}",
                    operands.len()
                )));
            }
            let argument = parse_expr(operands[0], depth + 1)?;
            Ok(match operator {
                "neg" => Expr::Neg(Box::new(argument)),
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
        // Function application whose callee is not a plain identifier has no
        // direct AST representation; keep it explicit rather than guessing.
        "real" | "apply" | "define" | "eval" | "parens" => Err(McdxError::Unsupported {
            element: "apply".to_string(),
        }),
        other => Err(McdxError::Unsupported {
            element: other.to_string(),
        }),
    }
}

fn parse_real(node: Node<'_, '_>) -> Result<Expr, McdxError> {
    let text = element_text(node);
    let text = text.trim();
    if text.is_empty() {
        return Err(McdxError::Invalid("empty <real> value".to_string()));
    }

    let base = attr_local(node, "base").unwrap_or("10").trim();
    let value = match base {
        "" | "10" => text
            .parse::<f64>()
            .map_err(|_| McdxError::Invalid(format!("invalid <real> value '{text}'")))?,
        "2" | "8" | "16" => parse_radix_real(text, base)?,
        other => {
            return Err(McdxError::Invalid(format!(
                "unsupported <real> base '{other}'"
            )));
        }
    };
    if !value.is_finite() {
        return Err(McdxError::Invalid(format!(
            "non-finite <real> value '{text}'"
        )));
    }
    Ok(Expr::Number(value))
}

fn parse_radix_real(text: &str, base: &str) -> Result<f64, McdxError> {
    let radix: u32 = base
        .parse()
        .map_err(|_| McdxError::Invalid(format!("invalid <real> base '{base}'")))?;
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let magnitude = u128::from_str_radix(digits, radix).map_err(|_| {
        McdxError::Invalid(format!("invalid <real> value '{text}' for base {base}"))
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
