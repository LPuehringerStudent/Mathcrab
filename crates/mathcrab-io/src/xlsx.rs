//! Spreadsheet (`.xlsx`) reading and writing (`READEXCEL` / `WRITEEXCEL`).
//!
//! This module uses the same pure-Rust `zip` and `roxmltree` dependencies as
//! `mathcrab-document`: a minimal OOXML workbook reader/writer with bounded
//! decompression and bounded matrix dimensions, no `unsafe`, and no native
//! libraries.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use roxmltree::{Document, Node};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::error::IoError;
use crate::matrix::{CellValue, Matrix, format_number};
use crate::policy::IoPolicy;

/// Maximum number of rows addressable by A1 syntax.
pub const MAX_EXCEL_ROWS: u32 = 1_048_576;
/// Maximum number of columns addressable by A1 syntax (`XFD`).
pub const MAX_EXCEL_COLS: u32 = 16_384;
/// Maximum cells accepted in a single requested/used Excel range.
pub const MAX_EXCEL_RANGE_CELLS: usize = crate::matrix::MAX_MATRIX_CELLS;
const MAX_SHARED_STRINGS: usize = 1_000_000;

const XML_BASE_LIMIT: u64 = 64 * 1024 * 1024;

/// Inclusive 1-based rectangular A1 range such as `A1:D20`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct A1Range {
    /// First row (1-based, inclusive).
    pub start_row: u32,
    /// First column (1-based, inclusive).
    pub start_col: u32,
    /// Last row (1-based, inclusive).
    pub end_row: u32,
    /// Last column (1-based, inclusive).
    pub end_col: u32,
}

impl A1Range {
    /// Parse an A1 cell or range (`A1`, `$B$2:D4`).
    ///
    /// # Errors
    ///
    /// Returns [`IoError::InvalidRange`] for malformed, reversed, or out-of-grid
    /// references.
    pub fn parse(input: &str) -> Result<Self, IoError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(IoError::range("A1 range is empty"));
        }
        let (start, end) = match trimmed.split_once(':') {
            Some((start, end)) => {
                if end.contains(':') {
                    return Err(IoError::range(format!("malformed A1 range '{input}'")));
                }
                (parse_cell_ref(start, input)?, parse_cell_ref(end, input)?)
            }
            None => {
                let cell = parse_cell_ref(trimmed, input)?;
                (cell, cell)
            }
        };
        if start.0 > end.0 || start.1 > end.1 {
            return Err(IoError::range(format!("reversed A1 range '{input}'")));
        }
        Ok(Self {
            start_row: start.0,
            start_col: start.1,
            end_row: end.0,
            end_col: end.1,
        })
    }

    /// Number of rows in the range.
    #[must_use]
    pub fn rows(&self) -> u32 {
        self.end_row - self.start_row + 1
    }

    /// Number of columns in the range.
    #[must_use]
    pub fn cols(&self) -> u32 {
        self.end_col - self.start_col + 1
    }

    /// Total number of cells in the range.
    #[must_use]
    pub fn cell_count(&self) -> u64 {
        u64::from(self.rows()) * u64::from(self.cols())
    }
}

/// One named worksheet for [`write_excel`].
#[derive(Debug, Clone, PartialEq)]
pub struct ExcelSheet {
    /// Worksheet name (1..=31 chars, no `[]:*?/\\`).
    pub name: String,
    /// Matrix contents; zero-based `(row, col)` maps to `A1`-relative cells.
    pub data: Matrix,
}

impl ExcelSheet {
    /// Create a named worksheet.
    #[must_use]
    pub fn new(name: impl Into<String>, data: Matrix) -> Self {
        Self {
            name: name.into(),
            data,
        }
    }
}

/// Read a worksheet range from an `.xlsx` workbook.
///
/// `selection` is either a bare sheet name (`"Sheet1"`) or a sheet with an A1
/// range (`"Sheet1!A1:D20"`). A number counts the sheets from 1
/// (`"[1]A1:D20"`). Sheet names with spaces can be single-quoted
/// (`"'Data Sheet'!A1:B2"`). A bare sheet name returns the used rectangle from
/// `A1` to the furthest non-empty cell. Missing cells inside a range are
/// [`CellValue::Empty`].
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, invalid selection/range, missing
/// sheets or parts, malformed ZIP/XML, invalid cell values, or excess size.
pub fn read_excel(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    selection: &str,
) -> Result<Matrix, IoError> {
    let (sheet, range) = parse_selection(selection)?;
    if let Some(range) = &range {
        validate_range_size(range)?;
    }

    let bytes = policy.read_bytes(path)?;
    let limit = policy.max_file_bytes().clamp(1, XML_BASE_LIMIT);
    let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice()))
        .map_err(|error| IoError::invalid(format!("invalid xlsx zip archive: {error}")))?;

    let workbook_xml = read_part_required(&mut archive, "xl/workbook.xml", limit)?;
    let entries = parse_workbook(&workbook_xml)?;
    let sheet_index = match sheet {
        SheetRef::Number(number) if (1..=entries.len()).contains(&number) => number - 1,
        SheetRef::Number(number) => return Err(IoError::SheetNotFound(format!("[{number}]"))),
        SheetRef::Name(name) => entries
            .iter()
            .position(|entry| entry.name == name)
            .or_else(|| {
                entries
                    .iter()
                    .position(|entry| entry.name.eq_ignore_ascii_case(&name))
            })
            .ok_or(IoError::SheetNotFound(name))?,
    };
    let target = entries[sheet_index].rel_id.clone();

    let mut rels = Vec::new();
    if let Some(rels_xml) = read_part_optional(&mut archive, "xl/_rels/workbook.xml.rels", limit)? {
        rels = parse_relationships(&rels_xml)?;
    }
    let sheet_path = match rels
        .iter()
        .find(|(id, _)| id == &target)
        .map(|(_, path)| path.clone())
    {
        Some(path) => path,
        // Fallback for minimal workbooks without relationship ids.
        None => format!("xl/worksheets/sheet{}.xml", sheet_index + 1),
    };

    let shared_strings = match read_part_optional(&mut archive, "xl/sharedStrings.xml", limit)? {
        Some(xml) => parse_shared_strings(&xml)?,
        None => Vec::new(),
    };
    let sheet_xml = read_part_required(&mut archive, &sheet_path, limit)?;
    let cells = parse_sheet_cells(&sheet_xml, &shared_strings, range.as_ref())?;
    build_matrix(cells, range.as_ref())
}

/// List worksheet names in workbook order from an `.xlsx` file.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations or malformed workbook metadata.
pub fn list_excel_sheets(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
) -> Result<Vec<String>, IoError> {
    let bytes = policy.read_bytes(path)?;
    let limit = policy.max_file_bytes().clamp(1, XML_BASE_LIMIT);
    let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice()))
        .map_err(|error| IoError::invalid(format!("invalid xlsx zip archive: {error}")))?;
    let workbook_xml = read_part_required(&mut archive, "xl/workbook.xml", limit)?;
    let entries = parse_workbook(&workbook_xml)?;
    Ok(entries.into_iter().map(|entry| entry.name).collect())
}

/// Write one or more named worksheets to a new `.xlsx` workbook.
///
/// Numbers become numeric cells, text becomes inline strings, booleans become
/// boolean cells, and empty cells are omitted. Output is deterministic for a
/// given input (fixed ZIP timestamps and stable ordering).
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, no sheets, duplicate/invalid
/// sheet names, non-finite numbers, or XML-invalid text.
pub fn write_excel(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    sheets: &[ExcelSheet],
) -> Result<(), IoError> {
    let bytes = encode_workbook(sheets)?;
    policy.write_bytes(path, &bytes)
}

struct WorkbookEntry {
    name: String,
    rel_id: String,
}

/// A sheet by its name, or by its number from 1.
enum SheetRef {
    Name(String),
    Number(usize),
}

fn parse_selection(selection: &str) -> Result<(SheetRef, Option<A1Range>), IoError> {
    let trimmed = selection.trim();
    if trimmed.is_empty() {
        return Err(IoError::range("worksheet selection is empty"));
    }
    let range = |text: &str| match text.trim() {
        "" => Ok(None),
        text => A1Range::parse(text).map(Some),
    };
    let numbered = trimmed.strip_prefix('[').and_then(|rest| {
        let (number, rest) = rest.split_once(']')?;
        Some((number.trim().parse().ok()?, rest))
    });
    if let Some((number, rest)) = numbered {
        return Ok((SheetRef::Number(number), range(rest)?));
    }
    let quoted = trimmed.len() > 1 && trimmed.starts_with('\'') && trimmed.ends_with('\'');
    match trimmed.rsplit_once('!').filter(|_| !quoted) {
        Some((sheet, cells)) => Ok((
            SheetRef::Name(parse_sheet_name(sheet, selection)?),
            range(cells)?,
        )),
        None => Ok((SheetRef::Name(parse_sheet_name(trimmed, selection)?), None)),
    }
}

fn parse_sheet_name(raw: &str, whole: &str) -> Result<String, IoError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(IoError::range(format!(
            "worksheet name is empty in selection '{whole}'"
        )));
    }
    let name = if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        trimmed[1..trimmed.len() - 1].replace("''", "'")
    } else {
        trimmed.to_string()
    };
    if name.is_empty() {
        return Err(IoError::range(format!(
            "worksheet name is empty in selection '{whole}'"
        )));
    }
    Ok(name)
}

fn parse_cell_ref(raw: &str, whole: &str) -> Result<(u32, u32), IoError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(IoError::range(format!("empty cell reference in '{whole}'")));
    }
    let bytes = trimmed.as_bytes();
    let mut index = 0usize;
    if bytes.get(index) == Some(&b'$') {
        index += 1;
    }
    let col_start = index;
    while let Some(byte) = bytes.get(index) {
        if byte.is_ascii_alphabetic() {
            index += 1;
        } else {
            break;
        }
    }
    if index == col_start || index - col_start > 3 {
        return Err(IoError::range(format!(
            "invalid cell column in '{trimmed}'"
        )));
    }
    let mut col: u32 = 0;
    for byte in &bytes[col_start..index] {
        let digit = u32::from(byte.to_ascii_uppercase() - b'A') + 1;
        col = col
            .checked_mul(26)
            .and_then(|value| value.checked_add(digit))
            .ok_or_else(|| IoError::range(format!("cell column overflow in '{trimmed}'")))?;
    }
    if col == 0 || col > MAX_EXCEL_COLS {
        return Err(IoError::range(format!(
            "cell column out of Excel bounds in '{trimmed}'"
        )));
    }
    if bytes.get(index) == Some(&b'$') {
        index += 1;
    }
    let row_start = index;
    while let Some(byte) = bytes.get(index) {
        if byte.is_ascii_digit() {
            index += 1;
        } else {
            break;
        }
    }
    if index == row_start || index != bytes.len() {
        return Err(IoError::range(format!("invalid cell row in '{trimmed}'")));
    }
    let row: u32 = trimmed[row_start..index]
        .parse()
        .map_err(|_| IoError::range(format!("invalid cell row in '{trimmed}'")))?;
    if row == 0 || row > MAX_EXCEL_ROWS {
        return Err(IoError::range(format!(
            "cell row out of Excel bounds in '{trimmed}'"
        )));
    }
    Ok((row, col))
}

fn validate_range_size(range: &A1Range) -> Result<(), IoError> {
    let count = range.cell_count();
    if count > MAX_EXCEL_RANGE_CELLS as u64 {
        return Err(IoError::range(format!(
            "A1 range contains {count} cells, exceeding limit of {MAX_EXCEL_RANGE_CELLS}"
        )));
    }
    Ok(())
}

fn read_part_required<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Result<String, IoError> {
    read_part_optional(archive, name, limit)?
        .ok_or_else(|| IoError::invalid(format!("xlsx archive is missing part '{name}'")))
}

fn read_part_optional<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Result<Option<String>, IoError> {
    let wanted = name.replace('\\', "/").trim_start_matches('/').to_string();
    let mut actual_name = None;
    for entry in archive.file_names() {
        let entry = entry.map_err(|error| {
            IoError::invalid(format!("cannot inspect xlsx part names: {error}"))
        })?;
        if entry.replace('\\', "/").trim_start_matches('/') == wanted {
            actual_name = Some(entry.to_string());
            break;
        }
    }
    let Some(actual_name) = actual_name else {
        return Ok(None);
    };
    let file = archive
        .by_name(&actual_name)
        .map_err(|error| IoError::invalid(format!("cannot read xlsx part '{wanted}': {error}")))?;
    if file.size() > limit {
        return Err(IoError::FileTooLarge {
            path: std::path::PathBuf::from(&wanted),
            limit,
            actual: Some(file.size()),
        });
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| IoError::invalid(format!("cannot read xlsx part '{wanted}': {error}")))?;
    if bytes.len() as u64 > limit {
        return Err(IoError::FileTooLarge {
            path: std::path::PathBuf::from(&wanted),
            limit,
            actual: Some(bytes.len() as u64),
        });
    }
    let text = String::from_utf8(bytes)
        .map_err(|error| IoError::invalid(format!("xlsx part '{wanted}' is not UTF-8: {error}")))?;
    Ok(Some(text))
}

fn parse_workbook(xml: &str) -> Result<Vec<WorkbookEntry>, IoError> {
    let document = Document::parse(xml)
        .map_err(|error| IoError::invalid(format!("invalid workbook XML: {error}")))?;
    let root = document.root_element();
    if local_name(root) != "workbook" {
        return Err(IoError::invalid(format!(
            "expected <workbook>, found <{}>",
            local_name(root)
        )));
    }
    let Some(sheets) = root
        .children()
        .find(|child| child.is_element() && local_name(*child) == "sheets")
    else {
        return Err(IoError::invalid("workbook has no <sheets> element"));
    };
    let mut entries = Vec::new();
    for sheet in sheets
        .children()
        .filter(|child| child.is_element() && local_name(*child) == "sheet")
    {
        let name = sheet
            .attribute("name")
            .ok_or_else(|| IoError::invalid("worksheet entry is missing a name"))?
            .to_string();
        let rel_id = sheet
            .attributes()
            .find(|attribute| attribute.name() == "id")
            .map(|attribute| attribute.value().to_string())
            .ok_or_else(|| IoError::invalid(format!("worksheet '{name}' is missing r:id")))?;
        entries.push(WorkbookEntry { name, rel_id });
    }
    Ok(entries)
}

fn parse_relationships(xml: &str) -> Result<Vec<(String, String)>, IoError> {
    let document = Document::parse(xml).map_err(|error| {
        IoError::invalid(format!("invalid workbook relationships XML: {error}"))
    })?;
    let root = document.root_element();
    if local_name(root) != "Relationships" {
        return Err(IoError::invalid(format!(
            "expected <Relationships>, found <{}>",
            local_name(root)
        )));
    }
    let mut rels = Vec::new();
    for rel in root
        .children()
        .filter(|child| child.is_element() && local_name(*child) == "Relationship")
    {
        let Some(id) = rel.attribute("Id") else {
            continue;
        };
        let Some(target) = rel.attribute("Target") else {
            continue;
        };
        rels.push((id.to_string(), normalize_zip_path("xl", target)?));
    }
    Ok(rels)
}

fn normalize_zip_path(base: &str, target: &str) -> Result<String, IoError> {
    let replaced = target.replace('\\', "/");
    let combined = if let Some(stripped) = replaced.strip_prefix('/') {
        stripped.to_string()
    } else {
        format!("{base}/{replaced}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in combined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(IoError::invalid(format!(
                        "xlsx relationship target '{target}' escapes package"
                    )));
                }
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err(IoError::invalid(format!(
            "xlsx relationship target '{target}' is empty"
        )));
    }
    Ok(parts.join("/"))
}

fn parse_shared_strings(xml: &str) -> Result<Vec<String>, IoError> {
    let document = Document::parse(xml)
        .map_err(|error| IoError::invalid(format!("invalid sharedStrings XML: {error}")))?;
    let root = document.root_element();
    if local_name(root) != "sst" {
        return Err(IoError::invalid(format!(
            "expected <sst>, found <{}>",
            local_name(root)
        )));
    }
    let mut strings = Vec::new();
    for si in root
        .children()
        .filter(|child| child.is_element() && local_name(*child) == "si")
    {
        if strings.len() >= MAX_SHARED_STRINGS {
            return Err(IoError::invalid(format!(
                "shared strings exceed limit of {MAX_SHARED_STRINGS}"
            )));
        }
        strings.push(collect_t_elements(si));
    }
    Ok(strings)
}

/// Collect text from `<t>` elements, including nested rich-text runs.
fn collect_t_elements(node: Node<'_, '_>) -> String {
    let mut text = String::new();
    for descendant in node.descendants() {
        if descendant.is_element()
            && local_name(descendant) == "t"
            && let Some(value) = descendant.text()
        {
            text.push_str(value);
        }
    }
    text
}

fn parse_sheet_cells(
    xml: &str,
    shared_strings: &[String],
    range: Option<&A1Range>,
) -> Result<BTreeMap<(u32, u32), CellValue>, IoError> {
    let document = Document::parse(xml)
        .map_err(|error| IoError::invalid(format!("invalid worksheet XML: {error}")))?;
    let root = document.root_element();
    if local_name(root) != "worksheet" {
        return Err(IoError::invalid(format!(
            "expected <worksheet>, found <{}>",
            local_name(root)
        )));
    }
    let mut cells = BTreeMap::new();
    let Some(sheet_data) = root
        .children()
        .find(|child| child.is_element() && local_name(*child) == "sheetData")
    else {
        return Ok(cells);
    };

    let mut next_row = 1u32;
    for row_node in sheet_data
        .children()
        .filter(|child| child.is_element() && local_name(*child) == "row")
    {
        let row_index = match row_node.attribute("r") {
            Some(raw) => parse_positive_u32(raw, "row")?,
            None => next_row,
        };
        if row_index == 0 || row_index > MAX_EXCEL_ROWS {
            return Err(IoError::invalid(format!(
                "row index {row_index} is outside Excel bounds"
            )));
        }
        next_row = row_index
            .checked_add(1)
            .ok_or_else(|| IoError::invalid("row index overflow"))?;

        let mut next_col = 1u32;
        for cell_node in row_node
            .children()
            .filter(|child| child.is_element() && local_name(*child) == "c")
        {
            let (cell_row, cell_col) = match cell_node.attribute("r") {
                Some(reference) => parse_cell_ref(reference, reference)?,
                None => (row_index, next_col),
            };
            if cell_col == 0 || cell_col > MAX_EXCEL_COLS {
                return Err(IoError::invalid(format!(
                    "column index {cell_col} is outside Excel bounds"
                )));
            }
            next_col = cell_col
                .checked_add(1)
                .ok_or_else(|| IoError::invalid("column index overflow"))?;

            let in_range = range.is_none_or(|r| {
                cell_row >= r.start_row
                    && cell_row <= r.end_row
                    && cell_col >= r.start_col
                    && cell_col <= r.end_col
            });
            if !in_range {
                continue;
            }
            let value = parse_cell_value(cell_node, shared_strings)?;
            if !value.is_empty() {
                cells.insert((cell_row, cell_col), value);
            }
        }
    }
    Ok(cells)
}

fn parse_cell_value(node: Node<'_, '_>, shared_strings: &[String]) -> Result<CellValue, IoError> {
    let cell_type = node.attribute("t").unwrap_or("n");
    let value_text = node
        .children()
        .find(|child| child.is_element() && local_name(*child) == "v")
        .and_then(|child| child.text())
        .map(str::trim);
    let inline = node
        .children()
        .find(|child| child.is_element() && local_name(*child) == "is")
        .map(collect_t_elements);

    match cell_type {
        "n" => match value_text {
            None | Some("") => Ok(CellValue::Empty),
            Some(raw) => {
                let value: f64 = raw
                    .parse()
                    .map_err(|_| IoError::invalid(format!("invalid numeric cell value '{raw}'")))?;
                if !value.is_finite() {
                    return Err(IoError::invalid(format!(
                        "non-finite numeric cell value '{raw}'"
                    )));
                }
                Ok(CellValue::Number(value))
            }
        },
        "s" => {
            let Some(raw) = value_text else {
                return Ok(CellValue::Empty);
            };
            let index: usize = raw
                .parse()
                .map_err(|_| IoError::invalid(format!("invalid shared string index '{raw}'")))?;
            let value = shared_strings.get(index).ok_or_else(|| {
                IoError::invalid(format!(
                    "shared string index {index} is out of range ({} strings)",
                    shared_strings.len()
                ))
            })?;
            Ok(CellValue::Text(value.clone()))
        }
        "inlineStr" => match inline {
            Some(text) => Ok(CellValue::Text(text)),
            None => Ok(CellValue::Empty),
        },
        "str" => match value_text {
            Some(text) => Ok(CellValue::Text(text.to_string())),
            None => Ok(CellValue::Empty),
        },
        "b" => match value_text {
            Some("1") | Some("true") | Some("TRUE") => Ok(CellValue::Bool(true)),
            Some("0") | Some("false") | Some("FALSE") => Ok(CellValue::Bool(false)),
            Some(other) => Err(IoError::invalid(format!(
                "invalid boolean cell value '{other}'"
            ))),
            None => Ok(CellValue::Empty),
        },
        "e" | "d" => match value_text {
            Some(text) => Ok(CellValue::Text(text.to_string())),
            None => Ok(CellValue::Empty),
        },
        other => Err(IoError::invalid(format!("unsupported cell type '{other}'"))),
    }
}

fn parse_positive_u32(raw: &str, what: &str) -> Result<u32, IoError> {
    let value: u32 = raw
        .trim()
        .parse()
        .map_err(|_| IoError::invalid(format!("invalid {what} index '{raw}'")))?;
    Ok(value)
}

fn build_matrix(
    cells: BTreeMap<(u32, u32), CellValue>,
    range: Option<&A1Range>,
) -> Result<Matrix, IoError> {
    match range {
        Some(range) => {
            validate_range_size(range)?;
            let rows = range.rows() as usize;
            let cols = range.cols() as usize;
            let mut matrix = Matrix::new(rows, cols)?;
            for ((row, col), value) in cells {
                if row >= range.start_row
                    && row <= range.end_row
                    && col >= range.start_col
                    && col <= range.end_col
                {
                    let target_row = (row - range.start_row) as usize;
                    let target_col = (col - range.start_col) as usize;
                    matrix.set(target_row, target_col, value)?;
                }
            }
            Ok(matrix)
        }
        None => {
            let max_row = cells.keys().map(|(row, _)| *row).max().unwrap_or(0);
            let max_col = cells.keys().map(|(_, col)| *col).max().unwrap_or(0);
            if max_row == 0 || max_col == 0 {
                return Matrix::new(0, 0);
            }
            let rows = max_row as usize;
            let cols = max_col as usize;
            let total_cells = rows
                .checked_mul(cols)
                .filter(|total| *total <= MAX_EXCEL_RANGE_CELLS)
                .ok_or_else(|| {
                    IoError::range(format!(
                        "used sheet range {rows} x {cols} exceeds limit of {MAX_EXCEL_RANGE_CELLS}"
                    ))
                })?;
            debug_assert!(total_cells <= MAX_EXCEL_RANGE_CELLS);
            let mut matrix = Matrix::new(rows, cols)?;
            for ((row, col), value) in cells {
                matrix.set((row - 1) as usize, (col - 1) as usize, value)?;
            }
            Ok(matrix)
        }
    }
}

fn encode_workbook(sheets: &[ExcelSheet]) -> Result<Vec<u8>, IoError> {
    if sheets.is_empty() {
        return Err(IoError::invalid(
            "workbook must contain at least one worksheet",
        ));
    }
    let mut seen = Vec::with_capacity(sheets.len());
    for sheet in sheets {
        validate_sheet_name(&sheet.name)?;
        let lower = sheet.name.to_ascii_lowercase();
        if seen.contains(&lower) {
            return Err(IoError::invalid(format!(
                "duplicate worksheet name '{}'",
                sheet.name
            )));
        }
        seen.push(lower);
    }

    let mut content_types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>",
    );
    let mut workbook_sheets = String::new();
    let mut workbook_rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    let mut worksheet_parts: Vec<(String, String)> = Vec::with_capacity(sheets.len());

    for (index, sheet) in sheets.iter().enumerate() {
        let sheet_number = index + 1;
        let escaped_name = escape_xml(&sheet.name)?;
        workbook_sheets.push_str(&format!(
            "<sheet name=\"{escaped_name}\" sheetId=\"{sheet_number}\" r:id=\"rId{sheet_number}\"/>"
        ));
        workbook_rels.push_str(&format!(
            "<Relationship Id=\"rId{sheet_number}\" \
Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" \
Target=\"worksheets/sheet{sheet_number}.xml\"/>"
        ));
        content_types.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{sheet_number}.xml\" \
ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
        worksheet_parts.push((
            format!("xl/worksheets/sheet{sheet_number}.xml"),
            encode_worksheet(&sheet.data)?,
        ));
    }
    content_types.push_str("</Types>");
    workbook_rels.push_str("</Relationships>");

    let workbook = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
<sheets>{workbook_sheets}</sheets></workbook>"
    );
    let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" \
Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" \
Target=\"xl/workbook.xml\"/></Relationships>";

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut write_part = |name: &str, content: &str| -> Result<(), IoError> {
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(DateTime::default());
        zip.start_file(name, options)
            .map_err(|error| IoError::invalid(format!("zip write error for '{name}': {error}")))?;
        zip.write_all(content.as_bytes())
            .map_err(|error| IoError::invalid(format!("zip write error for '{name}': {error}")))
    };
    write_part("[Content_Types].xml", &content_types)?;
    write_part("_rels/.rels", root_rels)?;
    write_part("xl/workbook.xml", &workbook)?;
    write_part("xl/_rels/workbook.xml.rels", &workbook_rels)?;
    for (name, xml) in &worksheet_parts {
        write_part(name, xml)?;
    }
    let cursor = zip
        .finish()
        .map_err(|error| IoError::invalid(format!("zip finish error: {error}")))?;
    Ok(cursor.into_inner())
}

fn validate_sheet_name(name: &str) -> Result<(), IoError> {
    let length = name.chars().count();
    if length == 0 || length > 31 {
        return Err(IoError::invalid(format!(
            "worksheet name '{name}' must be 1..=31 characters"
        )));
    }
    if name
        .chars()
        .any(|ch| matches!(ch, '[' | ']' | ':' | '*' | '?' | '/' | '\\'))
    {
        return Err(IoError::invalid(format!(
            "worksheet name '{name}' contains a forbidden character"
        )));
    }
    if name.starts_with('\'') || name.ends_with('\'') {
        return Err(IoError::invalid(format!(
            "worksheet name '{name}' cannot start or end with an apostrophe"
        )));
    }
    if name.chars().any(|ch| ch.is_control()) {
        return Err(IoError::invalid(format!(
            "worksheet name '{name}' contains a control character"
        )));
    }
    Ok(())
}

fn encode_worksheet(matrix: &Matrix) -> Result<String, IoError> {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
    );
    for row in 0..matrix.rows() {
        let row_number = u32::try_from(row + 1)
            .map_err(|_| IoError::range("worksheet row count exceeds Excel bounds"))?;
        if row_number > MAX_EXCEL_ROWS {
            return Err(IoError::range(format!(
                "worksheet row {row_number} exceeds Excel limit {MAX_EXCEL_ROWS}"
            )));
        }
        let mut row_xml = String::new();
        for col in 0..matrix.cols() {
            let col_number = u32::try_from(col + 1)
                .map_err(|_| IoError::range("worksheet column count exceeds Excel bounds"))?;
            if col_number > MAX_EXCEL_COLS {
                return Err(IoError::range(format!(
                    "worksheet column {col_number} exceeds Excel limit {MAX_EXCEL_COLS}"
                )));
            }
            let Some(cell) = matrix.get(row, col) else {
                return Err(IoError::invalid(format!(
                    "cell ({row}, {col}) is out of bounds"
                )));
            };
            let reference = format!("{}{}", column_letters(col_number), row_number);
            match cell {
                CellValue::Empty => {}
                CellValue::Number(value) => {
                    row_xml.push_str(&format!(
                        "<c r=\"{reference}\"><v>{}</v></c>",
                        format_number(*value)?
                    ));
                }
                CellValue::Bool(value) => {
                    row_xml.push_str(&format!(
                        "<c r=\"{reference}\" t=\"b\"><v>{}</v></c>",
                        u8::from(*value)
                    ));
                }
                CellValue::Text(value) => {
                    row_xml.push_str(&format!(
                        "<c r=\"{reference}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                        escape_xml(value)?
                    ));
                }
            }
        }
        if !row_xml.is_empty() {
            xml.push_str(&format!("<row r=\"{row_number}\">{row_xml}</row>"));
        }
    }
    xml.push_str("</sheetData></worksheet>");
    Ok(xml)
}

fn column_letters(mut column: u32) -> String {
    let mut letters = Vec::new();
    while column > 0 {
        let remainder = (column - 1) % 26;
        letters.push((b'A' + remainder as u8) as char);
        column = (column - 1) / 26;
    }
    letters.iter().rev().collect()
}

fn escape_xml(value: &str) -> Result<String, IoError> {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if !is_xml_char(ch) {
            return Err(IoError::invalid(format!(
                "text contains character U+{:04X} that is not valid in XML",
                u32::from(ch)
            )));
        }
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    Ok(escaped)
}

fn is_xml_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r') || (ch >= ' ' && ch != '\u{FFFE}' && ch != '\u{FFFF}')
}

fn local_name<'a, 'input>(node: Node<'a, 'input>) -> &'a str {
    node.tag_name().name()
}
