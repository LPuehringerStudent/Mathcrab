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
//! - Math regions containing the `math50` subset: `real`, `id`, `apply`
//!   (`plus`, `minus`, `mult`, `div`, `pow`, `neg`, `sqrt`, `absval`), `define`,
//!   and `eval` (the wrapped expression is returned as an evaluation).
//! - Text regions: plain text is extracted from an inline XAML
//!   `FlowDocument`/`Run` tree. Text backed only by an external
//!   `*.XamlPackage` part (referenced through `item-idref`) is imported as an
//!   empty string; the XAML package is not decoded.
//! - Nested `<regions>` elements, such as math regions embedded inside a text
//!   region, are flattened recursively. Region `left`/`top` attributes become
//!   [`Position`] coordinates in points; missing coordinates default to `0`.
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

use std::fmt;
use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use mathcrab_core::{BinOp, Expr, Statement};
use roxmltree::{Document, Node};
use zip::ZipArchive;

use crate::{Position, RegionKind, Worksheet};

/// OPC part holding the worksheet XML inside an `.mcdx` package.
const WORKSHEET_PART: &str = "mathcad/worksheet.xml";

/// Upper bound on decompressed worksheet XML accepted from an archive.
const MAX_WORKSHEET_XML_BYTES: u64 = 64 * 1024 * 1024;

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

    let part_name = {
        let mut found = None;
        for name in archive.file_names().flatten() {
            if normalize_part_name(&name) == WORKSHEET_PART {
                found = Some(name.into_owned());
                break;
            }
        }
        found.ok_or_else(|| McdxError::MissingPart(WORKSHEET_PART.to_string()))?
    };

    let xml = {
        let file = archive.by_name(&part_name).map_err(McdxError::Zip)?;
        if file.size() > MAX_WORKSHEET_XML_BYTES {
            return Err(McdxError::Invalid(format!(
                "{WORKSHEET_PART} exceeds {MAX_WORKSHEET_XML_BYTES} bytes"
            )));
        }

        let mut bytes = Vec::new();
        file.take(MAX_WORKSHEET_XML_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(McdxError::Io)?;
        if bytes.len() as u64 > MAX_WORKSHEET_XML_BYTES {
            return Err(McdxError::Invalid(format!(
                "{WORKSHEET_PART} exceeds {MAX_WORKSHEET_XML_BYTES} bytes"
            )));
        }
        String::from_utf8(bytes).map_err(|error| {
            McdxError::Invalid(format!("{WORKSHEET_PART} is not valid UTF-8: {error}"))
        })?
    };

    parse_worksheet_xml(&xml)
}

fn normalize_part_name(name: &str) -> String {
    name.replace('\\', "/").trim_start_matches('/').to_string()
}

fn parse_worksheet_xml(xml: &str) -> Result<Worksheet, McdxError> {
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
            flatten_regions(child, &mut worksheet, 0)?;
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

fn flatten_regions(
    regions: Node<'_, '_>,
    worksheet: &mut Worksheet,
    depth: usize,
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
        flatten_region(child, worksheet, depth)?;
    }
    Ok(())
}

fn flatten_region(
    region: Node<'_, '_>,
    worksheet: &mut Worksheet,
    depth: usize,
) -> Result<(), McdxError> {
    let position = parse_position(region)?;
    let mut saw_content = false;

    for child in region.children() {
        if !child.is_element() {
            continue;
        }
        match local_name(child) {
            "math" => {
                saw_content = true;
                let statement = parse_math_region(child)?;
                worksheet.add(position, RegionKind::Math(statement));
            }
            "text" => {
                saw_content = true;
                let text = extract_text(child);
                worksheet.add(position, RegionKind::Text(text));
                for nested in child.children() {
                    if nested.is_element() && local_name(nested) == "regions" {
                        flatten_regions(nested, worksheet, depth + 1)?;
                    }
                }
            }
            "regions" => {
                saw_content = true;
                flatten_regions(child, worksheet, depth + 1)?;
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

fn parse_position(region: Node<'_, '_>) -> Result<Position, McdxError> {
    let y = parse_coordinate(region, "top")?;
    let x = parse_coordinate(region, "left")?;
    Ok(Position { x, y })
}

fn parse_coordinate(node: Node<'_, '_>, attribute: &str) -> Result<f32, McdxError> {
    let Some(raw) = attr_local(node, attribute) else {
        return Ok(0.0);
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
    Ok(value)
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

    let name = match local_name(target) {
        "id" => parse_id(target)?,
        other => {
            return Err(McdxError::Unsupported {
                element: other.to_string(),
            });
        }
    };
    let expr = parse_expr(value, depth + 1)?;
    Ok(Statement::Define { name, expr })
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
        "apply" => parse_apply(node, depth),
        other => Err(McdxError::Unsupported {
            element: other.to_string(),
        }),
    }
}

fn parse_apply(node: Node<'_, '_>, depth: usize) -> Result<Expr, McdxError> {
    let mut children = node.children().filter(|child| child.is_element());
    let operator_node = children
        .next()
        .ok_or_else(|| McdxError::Invalid("apply has no operator".to_string()))?;
    let operator = local_name(operator_node);
    let operands: Vec<Node<'_, '_>> = children.collect();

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
        // Function application has an expression as its first child; this
        // importer only claims the explicit operator subset above.
        "real" | "id" | "apply" | "define" | "eval" => Err(McdxError::Unsupported {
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
        if descendant.is_text() {
            if let Some(chunk) = descendant.text() {
                text.push_str(chunk);
            }
        }
    }
    text
}

fn extract_text(text_region: Node<'_, '_>) -> String {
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
    output.trim().to_string()
}

fn collect_run(run: Node<'_, '_>, output: &mut String) {
    for descendant in run.descendants() {
        if descendant.is_text() {
            if let Some(chunk) = descendant.text() {
                output.push_str(chunk);
            }
        }
    }
}

fn collect_flow(node: Node<'_, '_>, output: &mut String) {
    for child in node.children() {
        if child.is_text() {
            if let Some(chunk) = child.text() {
                if !chunk.trim().is_empty() {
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
