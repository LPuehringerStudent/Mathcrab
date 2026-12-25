//! Self-contained HTML and RTF export for worksheet documents.
//!
//! The exporters are pure, deterministic functions over a [`Worksheet`]. They
//! require no GUI toolkit or external assets:
//!
//! - [`worksheet_to_html`] emits a complete HTML document with an embedded
//!   stylesheet, typeset MathML for math regions and embedded math, styled rich
//!   text runs, inline SVG plots, images, input tables, collapsible areas,
//!   solve blocks, and header/footer dynamic fields.
//! - [`worksheet_to_rtf`] emits a complete RTF 1 document with styled rich
//!   text, linear math notation with evaluated results, plot equation
//!   summaries, tables, and header/footer fields.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use mathcrab_core::{
    BinOp, CompareOp, ConditionalBranchKind, Environment, Expr, FormatOptions, IntegralAlgorithm,
    IterationBounds, LimitDirection, LogicalOp, NameLabel, Number, NumericEval, ProgramStep,
    Statement, SymbolicKeyword, Value, format_value, format_value_in_unit, is_valid_identifier,
    literal_identifier_text,
};
use mathcrab_plot::{
    AxisOverrideExpressions, Color as PlotColor, PlotDrawOp, PlotLayoutOptions, PlotLimits,
    PlotScene, Stroke as PlotStroke, SymbolKind as PlotSymbolKind, SymbolShape, TextAnchor,
    evaluate_plot_with_env, layout_plot, resolve_axis_expressions,
};

use crate::richtext::{
    InlineNode, ListKind, Paragraph, RichTextDocument, TextAlignment, TextRunStyle,
};
use crate::symbolic::{SymbolicSeeds, symbolic_result_expr};
use crate::{
    Area, HeaderFooterContent, HeaderFooterField, HeaderFooterItem, HeaderFooterRunContent,
    ImageContent, ImageFormat, ImageSource, LinkTarget, PlotRegion, Position, Region, RegionKind,
    Size, SolveBlock, SolveBlockRole, TableData, Worksheet,
};

/// Header/footer field context for HTML and RTF export.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportContext {
    /// Display file name for `FileName` fields.
    pub file_name: String,
    /// Display file path for `FilePath` fields.
    pub file_path: String,
    /// Saved date string for `SavedDate` fields.
    pub saved_date: String,
}

impl ExportContext {
    /// Context derived from a worksheet title only.
    pub fn for_worksheet(worksheet: &Worksheet) -> Self {
        let title = worksheet.title.trim();
        Self {
            file_name: if title.is_empty() {
                "Untitled".to_string()
            } else {
                title.to_string()
            },
            file_path: String::new(),
            saved_date: String::new(),
        }
    }

    /// Context derived from an optional source path.
    ///
    /// Both POSIX and Windows separators are recognised for the display file
    /// name; the saved date uses the file's modification time when available.
    pub fn for_path(worksheet: &Worksheet, path: Option<&Path>) -> Self {
        let fallback = worksheet.title.trim();
        let file_name = match path {
            Some(path) => path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if fallback.is_empty() {
                        "Untitled".to_string()
                    } else {
                        fallback.to_string()
                    }
                }),
            None => {
                if fallback.is_empty() {
                    "Untitled".to_string()
                } else {
                    fallback.to_string()
                }
            }
        };
        let file_path = path
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let saved_date = match path
            .and_then(|path| std::fs::metadata(path).ok())
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        {
            Some(duration) => format_unix_date_ymd(duration.as_secs()),
            None => String::new(),
        };
        Self {
            file_name,
            file_path,
            saved_date,
        }
    }
}

fn format_unix_date_ymd(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02}")
}

/// Render a worksheet as a self-contained HTML document.
pub fn worksheet_to_html(worksheet: &Worksheet) -> String {
    worksheet_to_html_with_context(worksheet, &ExportContext::for_worksheet(worksheet))
}

/// Render a worksheet as HTML using an explicit header/footer context.
pub fn worksheet_to_html_with_context(worksheet: &Worksheet, context: &ExportContext) -> String {
    let options = export_format_options(worksheet);
    let evaluation = evaluate_worksheet(worksheet, true);
    let plot_bytes: usize = evaluation.plots.values().map(String::len).sum();
    let mut out = String::with_capacity(HTML_CSS.len() + plot_bytes + 16 * 1024);
    out.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
    let title = if worksheet.title.trim().is_empty() {
        "Mathcrab Worksheet"
    } else {
        worksheet.title.trim()
    };
    let _ = writeln!(out, "<title>{}</title>", escape_html(title));
    out.push_str("<style>\n");
    out.push_str(HTML_CSS);
    out.push_str("</style>\n</head>\n<body>\n");
    let total_pages = worksheet.pages.len();
    for (page_index, page) in worksheet.pages.iter().enumerate() {
        let width = finite_positive(page.width, 612.0);
        let height = finite_positive(page.height, 792.0);
        let paper = worksheet
            .page_presentation
            .background_html()
            .map(|color| format!(";background:{color}"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "<section class=\"page\" data-page=\"{}\" style=\"width:{:.2}pt;height:{:.2}pt{paper}\">",
            page_index + 1,
            width,
            height
        );
        let (header, footer) = page_header_footer(worksheet, page_index);
        let bands = header_footer_bands(worksheet, page_index);
        for (element, items, band) in [("header", &header, bands[0]), ("footer", &footer, bands[1])]
        {
            let (flowing, placed) = split_placed_items(items);
            if !flowing.is_empty() {
                let _ = write!(out, "<{element} class=\"page-{element}\">");
                render_header_footer_html(
                    worksheet,
                    &flowing,
                    page_index,
                    total_pages,
                    context,
                    &mut out,
                );
                let _ = writeln!(out, "</{element}>");
            }
            if !placed.is_empty() {
                render_placed_html(
                    worksheet,
                    element,
                    band,
                    &placed,
                    page_index,
                    total_pages,
                    context,
                    &mut out,
                );
            }
        }
        let mut regions: Vec<&Region> = worksheet
            .regions()
            .iter()
            .filter(|region| worksheet.region_page(region.id).unwrap_or(0) == page_index)
            .collect();
        regions.sort_by(|a, b| {
            a.pos
                .y
                .total_cmp(&b.pos.y)
                .then(a.pos.x.total_cmp(&b.pos.x))
                .then(a.id.cmp(&b.id))
        });
        for region in regions {
            render_region_html(worksheet, region, &evaluation, &options, &mut out, 0);
        }
        out.push_str("</section>\n");
    }
    out.push_str("</body>\n</html>\n");
    out
}

/// Render a worksheet as an RTF 1 document.
pub fn worksheet_to_rtf(worksheet: &Worksheet) -> String {
    worksheet_to_rtf_with_context(worksheet, &ExportContext::for_worksheet(worksheet))
}

/// Render a worksheet as RTF 1 using an explicit header/footer context.
pub fn worksheet_to_rtf_with_context(worksheet: &Worksheet, context: &ExportContext) -> String {
    let options = export_format_options(worksheet);
    let evaluation = evaluate_worksheet(worksheet, false);
    let colors = collect_rtf_colors(worksheet);
    let mut out = String::new();
    out.push_str("{\\rtf1\\ansi\\ansicpg1252\\deff0\n");
    out.push_str("{\\fonttbl{\\f0\\fswiss Helvetica;}{\\f1\\fmodern Courier New;}}\n");
    out.push_str("{\\colortbl ;\\red0\\green0\\blue0;");
    for (red, green, blue) in &colors {
        let _ = write!(out, "\\red{red}\\green{green}\\blue{blue};");
    }
    out.push_str("}\n\\viewkind4\\uc1\n");
    // Page geometry and margins so Word/LibreOffice lay out header/footer
    // bands and printable content consistently.
    let first_page = worksheet.pages.first().copied().unwrap_or_default();
    let page_width = finite_positive(first_page.width, 612.0);
    let page_height = finite_positive(first_page.height, 792.0);
    let margins = worksheet
        .page_margins
        .map(|m| (m.left, m.top, m.right, m.bottom))
        .unwrap_or((72.0, 72.0, 72.0, 72.0));
    let twips = |points: f32| -> i64 { (points * 20.0).round() as i64 };
    let _ = writeln!(
        out,
        r"\paperw{}\paperh{}\margl{}\margr{}\margt{}\margb{}",
        twips(page_width),
        twips(page_height),
        twips(margins.0),
        twips(margins.2),
        twips(margins.1),
        twips(margins.3),
    );
    let total_pages = worksheet.pages.len();
    let regular_header = worksheet.header_footer.header.clone();
    let regular_footer = worksheet.header_footer.footer.clone();
    let first_header = worksheet.header_footer.first_page_header.clone();
    let first_footer = worksheet.header_footer.first_page_footer.clone();
    let different_first = worksheet.header_footer.different_first_page;
    if different_first {
        out.push_str("\\titlepg\n");
        render_header_footer_rtf_group(
            worksheet,
            "headerf",
            &first_header,
            0,
            total_pages,
            context,
            &colors,
            &mut out,
        );
        render_header_footer_rtf_group(
            worksheet,
            "footerf",
            &first_footer,
            0,
            total_pages,
            context,
            &colors,
            &mut out,
        );
    }
    render_header_footer_rtf_group(
        worksheet,
        "header",
        &regular_header,
        0,
        total_pages,
        context,
        &colors,
        &mut out,
    );
    render_header_footer_rtf_group(
        worksheet,
        "footer",
        &regular_footer,
        0,
        total_pages,
        context,
        &colors,
        &mut out,
    );
    for page_index in 0..worksheet.pages.len() {
        let mut regions: Vec<&Region> = worksheet
            .regions()
            .iter()
            .filter(|region| worksheet.region_page(region.id).unwrap_or(0) == page_index)
            .collect();
        regions.sort_by(|a, b| {
            a.pos
                .y
                .total_cmp(&b.pos.y)
                .then(a.pos.x.total_cmp(&b.pos.x))
                .then(a.id.cmp(&b.id))
        });
        for region in regions {
            render_region_rtf(
                worksheet,
                region,
                &evaluation,
                &options,
                &colors,
                &mut out,
                0,
            );
        }
        if page_index + 1 < worksheet.pages.len() {
            out.push_str("\\page\n");
        }
    }
    out.push('}');
    out.push('\n');
    out
}

fn export_format_options(worksheet: &Worksheet) -> FormatOptions {
    FormatOptions {
        significant_digits: worksheet.settings.precision.clamp(1, 15),
        show_units: worksheet.settings.show_units,
        simplify_units: true,
        unicode_exponents: true,
        ..FormatOptions::default()
    }
}

fn finite_positive(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}

struct Evaluation {
    results: HashMap<u64, Result<Value, String>>,
    /// Worksheet text of each symbolic result.
    symbolic: HashMap<u64, Result<String, String>>,
    /// Rendered SVG of each plot region, empty unless plots were requested.
    plots: HashMap<u64, String>,
}

fn export_environment(worksheet: &Worksheet) -> Environment {
    let settings = worksheet.calculation.clamped();
    let mut env = Environment::new();
    env.set_origin(i64::from(settings.origin));
    let tol = if settings.tol > 0.0 {
        settings.tol
    } else {
        mathcrab_core::DEFAULT_TOL
    };
    let ctol = if settings.ctol > 0.0 {
        settings.ctol
    } else {
        mathcrab_core::DEFAULT_CTOL
    };
    let _ = env.set_tol(tol);
    let _ = env.set_ctol(ctol);
    env.define(
        "rand_seed",
        Value::Number(Number::Real(settings.random_seed as f64)),
    );
    env
}

/// Evaluate the worksheet in reading order. Plots see the definitions above
/// them, so they are rendered on the way instead of keeping a copy of the scope.
fn evaluate_worksheet(worksheet: &Worksheet, render_plots: bool) -> Evaluation {
    let mut env = export_environment(worksheet);
    let mut results = HashMap::new();
    let mut symbolic = HashMap::new();
    let mut plots = HashMap::new();
    let disabled = worksheet.disabled_region_ids();
    // Definitions are kept in symbolic form only when something reads them.
    let mut seeds = worksheet
        .evaluation_order_math()
        .iter()
        .any(|item| !disabled.contains(&item.region().id) && item.statement().symbolic().is_some())
        .then(|| SymbolicSeeds::for_settings(&worksheet.calculation));
    let mut run = |env: &mut Environment, id: u64, statement: &Statement| {
        let resolved = match &seeds {
            Some(seeds) => seeds.resolve(statement),
            None => SymbolicSeeds::for_settings(&worksheet.calculation).resolve(statement),
        };
        let symbolic_ok = match resolved.symbolic_text() {
            Some(text) => {
                let ok = text.is_ok();
                symbolic.insert(id, text);
                ok
            }
            None => false,
        };
        if matches!(statement, Statement::SymbolicEval { .. }) {
            return;
        }
        let outcome = env
            .exec(&resolved.statement)
            .map_err(|error| error.to_string());
        // `a := (x + 1)^2 → expand` has a meaning without a value for `x`.
        if let Some(seeds) = &mut seeds
            && (outcome.is_ok() || symbolic_ok)
        {
            seeds.define_resolved(statement, &resolved);
        }
        results.insert(id, outcome);
    };
    for region in worksheet.evaluation_order() {
        if disabled.contains(&region.id) {
            continue;
        }
        match &region.kind {
            RegionKind::Math(statement) => run(&mut env, region.id, statement),
            RegionKind::RichText(document) => {
                for embedded in document.embedded_math() {
                    if embedded.display_only {
                        continue;
                    }
                    run(&mut env, embedded.id, embedded.statement);
                }
            }
            RegionKind::Plot(plot) if render_plots => {
                let mut svg = String::new();
                render_plot_svg(worksheet, region.id, plot, &env, &mut svg);
                plots.insert(region.id, svg);
            }
            _ => {}
        }
    }
    Evaluation {
        results,
        symbolic,
        plots,
    }
}

fn page_header_footer(
    worksheet: &Worksheet,
    page_index: usize,
) -> (Vec<HeaderFooterItem>, Vec<HeaderFooterItem>) {
    if page_index == 0 && worksheet.header_footer.different_first_page {
        (
            worksheet.header_footer.first_page_header.clone(),
            worksheet.header_footer.first_page_footer.clone(),
        )
    } else {
        (
            worksheet.header_footer.header.clone(),
            worksheet.header_footer.footer.clone(),
        )
    }
}

fn field_text(
    worksheet: &Worksheet,
    field: HeaderFooterField,
    page_index: usize,
    total_pages: usize,
    context: &ExportContext,
) -> String {
    match field {
        HeaderFooterField::PageNumber => (i64::from(worksheet.header_footer.starting_page_number)
            + page_index as i64)
            .max(0)
            .to_string(),
        HeaderFooterField::TotalPages => {
            let total = total_pages as i64
                + i64::from(
                    worksheet
                        .header_footer
                        .starting_page_number
                        .saturating_sub(1),
                )
                + i64::from(worksheet.header_footer.total_pages_offset);
            total.max(0).to_string()
        }
        HeaderFooterField::FileName => {
            let name = context.file_name.trim();
            if !name.is_empty() {
                name.to_string()
            } else {
                let title = worksheet.title.trim();
                if title.is_empty() {
                    "Untitled".to_string()
                } else {
                    title.to_string()
                }
            }
        }
        HeaderFooterField::FilePath => context.file_path.clone(),
        HeaderFooterField::SavedDate => {
            if !context.saved_date.trim().is_empty() {
                context.saved_date.clone()
            } else {
                worksheet
                    .metadata
                    .get("saved_date")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_string()
            }
        }
    }
}

/// Join rendered header/footer pieces with smart single spaces between
/// non-whitespace boundaries.
fn join_header_footer_pieces(pieces: Vec<(String, bool, bool)>) -> Vec<(String, bool, bool)> {
    let mut out: Vec<(String, bool, bool)> = Vec::with_capacity(pieces.len());
    let mut previous_ends_space = true;
    for mut piece in pieces {
        if piece.0.is_empty() {
            continue;
        }
        if !out.is_empty() && !previous_ends_space && !piece.1 {
            piece.0.insert(0, ' ');
        }
        previous_ends_space = piece.2;
        out.push(piece);
    }
    out
}

fn boundary_spaces(text: &str) -> (bool, bool) {
    let starts = text.chars().next().is_some_and(char::is_whitespace);
    let ends = text.chars().last().is_some_and(char::is_whitespace);
    (starts, ends)
}

/// One header/footer paragraph rendered to a target markup.
struct HeaderFooterCell {
    alignment: TextAlignment,
    markup: String,
    /// Estimated width in points, or `None` when it cannot share a row.
    width: Option<f32>,
}

/// Default header/footer font size in points.
const HEADER_FOOTER_FONT_SIZE_PT: f32 = 9.0;

/// Estimated width of header/footer text. Exact glyph metrics are up to the
/// program that opens the export; this only decides whether items fit a row.
fn estimated_text_width(text: &str, style: &TextRunStyle) -> Option<f32> {
    if text.contains(['\n', '\t']) {
        return None;
    }
    let size = style.font_size.unwrap_or(HEADER_FOOTER_FONT_SIZE_PT);
    Some(text.chars().count() as f32 * size * 0.5)
}

/// Group consecutive cells with different alignments onto shared rows.
fn header_footer_rows(cells: &[HeaderFooterCell], available: f32) -> Vec<&[HeaderFooterCell]> {
    let fits = |row: &[HeaderFooterCell]| {
        let mut sides = [0.0_f32; 3];
        for (index, cell) in row.iter().enumerate() {
            let slot = match cell.alignment {
                TextAlignment::Left => 0,
                TextAlignment::Center => 1,
                TextAlignment::Right => 2,
                TextAlignment::Justify => return false,
            };
            let repeated = row[..index]
                .iter()
                .any(|other| other.alignment == cell.alignment);
            let Some(width) = cell.width.filter(|_| !repeated) else {
                return false;
            };
            sides[slot] = width;
        }
        let [left, center, right] = sides;
        if row
            .iter()
            .any(|cell| cell.alignment == TextAlignment::Center)
        {
            left.max(right) * 2.0 + center <= available
        } else {
            left + right <= available
        }
    };
    let mut rows = Vec::new();
    let mut start = 0;
    for end in 1..=cells.len() {
        if end == cells.len() || !fits(&cells[start..=end]) {
            rows.push(&cells[start..end]);
            start = end;
        }
    }
    rows
}

/// Width between the left and right margins of a page, in points.
fn header_footer_content_width(worksheet: &Worksheet, page_index: usize) -> f32 {
    let page = worksheet.pages.get(page_index).copied().unwrap_or_default();
    let (left, right) = worksheet
        .page_margins
        .map_or((72.0, 72.0), |margins| (margins.left, margins.right));
    (finite_positive(page.width, 612.0) - left - right).max(1.0)
}

/// Split items into aligned paragraphs, rendering each piece with `render`.
///
/// `render` returns markup for one run plus the plain text used to estimate
/// its width (empty for images, which know their own width).
/// Consecutive unformatted items join into one left-aligned paragraph.
fn header_footer_cells(
    items: &[HeaderFooterItem],
    mut render: impl FnMut(HeaderFooterPiece<'_>) -> (String, String),
) -> Vec<HeaderFooterCell> {
    let plain = TextRunStyle::default();
    let mut cells = Vec::new();
    for group in items.chunk_by(|a, b| {
        !matches!(a.content, HeaderFooterContent::RichText(_))
            && !matches!(b.content, HeaderFooterContent::RichText(_))
    }) {
        let mut width = Some(0.0_f32);
        let mut add_width = |text: &str, style: &TextRunStyle| {
            width = width
                .zip(estimated_text_width(text, style))
                .map(|(total, next)| total + next);
        };
        if let [item] = group
            && let HeaderFooterContent::RichText(rich) = &item.content
        {
            let mut markup = String::new();
            for run in &rich.runs {
                let piece = match &run.content {
                    HeaderFooterRunContent::Text(text) => HeaderFooterPiece::Text(text, &run.style),
                    HeaderFooterRunContent::Field(field) => {
                        HeaderFooterPiece::Field(*field, &run.style)
                    }
                    HeaderFooterRunContent::Math(statement) => {
                        HeaderFooterPiece::Math(statement, &run.style)
                    }
                };
                let (html, text) = render(piece);
                add_width(&text, &run.style);
                markup.push_str(&html);
            }
            cells.push(HeaderFooterCell {
                alignment: rich.alignment,
                markup,
                width,
            });
            continue;
        }
        let mut pieces = Vec::with_capacity(group.len());
        let mut image_width = 0.0;
        for item in group {
            let (piece, joins_text) = match &item.content {
                HeaderFooterContent::Text(text) => (HeaderFooterPiece::Text(text, &plain), true),
                HeaderFooterContent::Field(field) => {
                    (HeaderFooterPiece::Field(*field, &plain), true)
                }
                HeaderFooterContent::Math(statement) => {
                    (HeaderFooterPiece::Math(statement, &plain), false)
                }
                HeaderFooterContent::Image(image) => {
                    image_width += image.display_width;
                    (HeaderFooterPiece::Image(image), false)
                }
                HeaderFooterContent::RichText(_) => continue,
            };
            let (markup, text) = render(piece);
            add_width(&text, &plain);
            let (starts, ends) = if joins_text {
                boundary_spaces(&text)
            } else {
                (false, false)
            };
            pieces.push((markup, starts, ends));
        }
        cells.push(HeaderFooterCell {
            alignment: TextAlignment::Left,
            markup: join_header_footer_pieces(pieces)
                .into_iter()
                .map(|(markup, _, _)| markup)
                .collect(),
            width: width.map(|width| width + image_width),
        });
    }
    cells
}

/// Content passed to a header/footer markup renderer.
enum HeaderFooterPiece<'a> {
    Text(&'a str, &'a TextRunStyle),
    Field(HeaderFooterField, &'a TextRunStyle),
    Math(&'a Statement, &'a TextRunStyle),
    Image(&'a ImageContent),
}

/// Split a slot into its flowing items and its placed ones. An explicit box
/// of a placed image becomes its display size.
fn split_placed_items(
    items: &[HeaderFooterItem],
) -> (Vec<HeaderFooterItem>, Vec<(Position, HeaderFooterItem)>) {
    let mut flowing = Vec::new();
    let mut placed = Vec::new();
    for item in items {
        let mut item = item.clone();
        if let (HeaderFooterContent::Image(image), Some(size)) = (&mut item.content, item.size) {
            image.display_width = size.width;
            image.display_height = size.height;
        }
        match item.position {
            Some(position) => placed.push((position, item)),
            None => flowing.push(item),
        }
    }
    (flowing, placed)
}

/// Keep the corner of a placed item inside its band.
fn clamp_to_band(position: Position, band: Size, item: &HeaderFooterItem) -> Position {
    let (width, height) = match &item.content {
        HeaderFooterContent::Image(image) => (image.display_width, image.display_height),
        _ => (
            item.size.map_or(0.0, |size| size.width),
            HEADER_FOOTER_FONT_SIZE_PT,
        ),
    };
    Position {
        x: position.x.min(band.width - width).max(0.0),
        y: position.y.min(band.height - height).max(0.0),
    }
}

/// Header and footer band boxes of a page as `(top, size)`.
fn header_footer_bands(worksheet: &Worksheet, page_index: usize) -> [(f32, Size); 2] {
    let page = worksheet.pages.get(page_index).copied().unwrap_or_default();
    let width = finite_positive(page.width, 612.0);
    let height = finite_positive(page.height, 792.0);
    let (top, bottom) = worksheet
        .page_margins
        .map_or((72.0, 72.0), |margins| (margins.top, margins.bottom));
    let band = |height| Size { width, height };
    [(0.0, band(top)), (height - bottom, band(bottom))]
}

/// Write the placed items of a slot as absolutely positioned boxes.
#[allow(clippy::too_many_arguments)]
fn render_placed_html(
    worksheet: &Worksheet,
    element: &str,
    (top, band): (f32, Size),
    items: &[(Position, HeaderFooterItem)],
    page_index: usize,
    total_pages: usize,
    context: &ExportContext,
    out: &mut String,
) {
    let _ = writeln!(
        out,
        "<{element} class=\"hf-band\" style=\"top:{top:.2}pt;height:{:.2}pt\">",
        band.height
    );
    for (position, item) in items {
        let at = clamp_to_band(*position, band, item);
        let _ = write!(
            out,
            "<div class=\"hf-item\" style=\"left:{:.2}pt;top:{:.2}pt",
            at.x, at.y
        );
        if let Some(size) = item.size {
            let _ = write!(out, ";width:{:.2}pt;white-space:pre-wrap", size.width);
        }
        let cells = html_header_footer_cells(
            worksheet,
            std::slice::from_ref(item),
            page_index,
            total_pages,
            context,
        );
        for cell in cells {
            let _ = write!(
                out,
                ";text-align:{}\">{}",
                header_footer_alignment(cell.alignment),
                cell.markup
            );
        }
        out.push_str("</div>\n");
    }
    let _ = writeln!(out, "</{element}>");
}

fn html_header_footer_cells(
    worksheet: &Worksheet,
    items: &[HeaderFooterItem],
    page_index: usize,
    total_pages: usize,
    context: &ExportContext,
) -> Vec<HeaderFooterCell> {
    header_footer_cells(items, |piece| match piece {
        HeaderFooterPiece::Text(text, style) => (html_run(text, style), text.to_string()),
        HeaderFooterPiece::Field(field, style) => {
            let value = field_text(worksheet, field, page_index, total_pages, context);
            (html_run(&value, style), value)
        }
        HeaderFooterPiece::Math(statement, style) => {
            let css = html_style_css(style);
            let mut html = if css.is_empty() {
                String::from("<span class=\"inline-math\">")
            } else {
                format!(
                    "<span class=\"inline-math\" style=\"{}\">",
                    escape_attr(&css)
                )
            };
            html.push_str(&mathml_statement(statement));
            html.push_str("</span>");
            let source = statement_linear(statement);
            (html, source)
        }
        HeaderFooterPiece::Image(image) => (image_html(image), String::new()),
    })
}

fn render_header_footer_html(
    worksheet: &Worksheet,
    items: &[HeaderFooterItem],
    page_index: usize,
    total_pages: usize,
    context: &ExportContext,
    out: &mut String,
) {
    let cells = html_header_footer_cells(worksheet, items, page_index, total_pages, context);
    // Unformatted content stays directly inside the header/footer element.
    if !items
        .iter()
        .any(|item| matches!(item.content, HeaderFooterContent::RichText(_)))
    {
        for cell in &cells {
            out.push_str(&cell.markup);
        }
        return;
    }
    let available = header_footer_content_width(worksheet, page_index);
    for row in header_footer_rows(&cells, available) {
        let shared = row.len() > 1;
        if shared {
            let centered = row
                .iter()
                .any(|cell| cell.alignment == TextAlignment::Center);
            out.push_str(if centered {
                "<div class=\"hf-row hf-row-centered\">"
            } else {
                "<div class=\"hf-row\">"
            });
        }
        for cell in row {
            let alignment = header_footer_alignment(cell.alignment);
            let zone = if shared {
                format!(" hf-{alignment}")
            } else {
                String::new()
            };
            let _ = write!(
                out,
                "<div class=\"hf-paragraph{zone}\" style=\"text-align:{alignment}\">{}</div>",
                cell.markup
            );
            if !shared {
                out.push('\n');
            }
        }
        if shared {
            out.push_str("</div>\n");
        }
    }
}

fn header_footer_alignment(token: TextAlignment) -> &'static str {
    match token {
        TextAlignment::Left => "left",
        TextAlignment::Center => "center",
        TextAlignment::Right => "right",
        TextAlignment::Justify => "justify",
    }
}

fn rtf_alignment(alignment: TextAlignment) -> &'static str {
    match alignment {
        TextAlignment::Left => "\\ql ",
        TextAlignment::Center => "\\qc ",
        TextAlignment::Right => "\\qr ",
        TextAlignment::Justify => "\\qj ",
    }
}

#[allow(clippy::too_many_arguments)]
fn render_header_footer_rtf_group(
    worksheet: &Worksheet,
    group: &str,
    items: &[HeaderFooterItem],
    page_index: usize,
    total_pages: usize,
    context: &ExportContext,
    colors: &[(u8, u8, u8)],
    out: &mut String,
) {
    if items.is_empty() {
        return;
    }
    let run = |text: &str, style: &TextRunStyle| {
        if style.is_default() {
            rtf_escape(text)
        } else {
            rtf_run(text, style, colors)
        }
    };
    let render = |piece: HeaderFooterPiece<'_>| match piece {
        HeaderFooterPiece::Text(text, style) => (run(text, style), text.to_string()),
        HeaderFooterPiece::Field(field, style) => {
            let value = field_text(worksheet, field, page_index, total_pages, context);
            let result = run(&value, style);
            let markup = match field {
                HeaderFooterField::PageNumber => {
                    format!("{{\\field{{\\*\\fldinst PAGE}}{{\\fldrslt {result}}}}}")
                }
                HeaderFooterField::TotalPages => {
                    format!("{{\\field{{\\*\\fldinst NUMPAGES}}{{\\fldrslt {result}}}}}")
                }
                _ => result,
            };
            (markup, value)
        }
        HeaderFooterPiece::Math(statement, style) => {
            let source = statement_linear(statement);
            (run(&source, style), source)
        }
        HeaderFooterPiece::Image(image) => {
            let label = format!(
                "[Image {:.0}x{:.0}pt]",
                image.display_width, image.display_height
            );
            (rtf_escape(&label), label)
        }
    };
    let (flowing, placed) = split_placed_items(items);
    let cells = header_footer_cells(&flowing, render);
    let available = header_footer_content_width(worksheet, page_index);
    let _ = write!(out, "{{\\{group} ");
    // Placed items are frames positioned from the page corner.
    let [header_band, footer_band] = header_footer_bands(worksheet, page_index);
    let (top, band) = if group.starts_with("header") {
        header_band
    } else {
        footer_band
    };
    let twips = |points: f32| (points * 20.0).round() as i64;
    for (position, item) in &placed {
        let at = clamp_to_band(*position, band, item);
        let _ = write!(
            out,
            "\\pard\\plain\\pvpg\\phpg\\posx{}\\posy{}",
            twips(at.x),
            twips(top + at.y)
        );
        if let Some(size) = item.size {
            let _ = write!(out, "\\absw{}", twips(size.width));
        }
        for cell in header_footer_cells(std::slice::from_ref(item), render) {
            let _ = write!(
                out,
                "\\f0\\fs18\\cf1{}{}",
                rtf_alignment(cell.alignment),
                cell.markup
            );
        }
        out.push_str("\\par ");
    }
    if cells.is_empty() {
        // A frame needs a paragraph to anchor to.
        out.push_str("\\pard\\plain\\par ");
    }
    for row in header_footer_rows(&cells, available) {
        out.push_str("\\pard\\plain\\f0\\fs18\\cf1");
        if let [cell] = row {
            out.push_str(rtf_alignment(cell.alignment));
            out.push_str(&cell.markup);
        } else {
            // Side-by-side items use a center and a right tab stop, the usual
            // word-processor layout for headers and footers.
            let twips = (available * 20.0).round() as i64;
            let zone = |alignment| row.iter().find(|cell| cell.alignment == alignment);
            let center = zone(TextAlignment::Center);
            let right = zone(TextAlignment::Right);
            out.push_str("\\ql");
            if center.is_some() {
                let _ = write!(out, "\\tqc\\tx{}", twips / 2);
            }
            if right.is_some() {
                let _ = write!(out, "\\tqr\\tx{twips}");
            }
            out.push(' ');
            if let Some(cell) = zone(TextAlignment::Left) {
                out.push_str(&cell.markup);
            }
            for cell in [center, right].into_iter().flatten() {
                out.push_str("\\tab ");
                out.push_str(&cell.markup);
            }
        }
        out.push_str("\\par ");
    }
    out.push_str("}\n");
}

fn render_region_html(
    worksheet: &Worksheet,
    region: &Region,
    evaluation: &Evaluation,
    options: &FormatOptions,
    out: &mut String,
    depth: usize,
) {
    render_region_html_at(worksheet, region, evaluation, options, out, depth, false);
}

#[allow(clippy::too_many_arguments)]
fn render_region_html_at(
    worksheet: &Worksheet,
    region: &Region,
    evaluation: &Evaluation,
    options: &FormatOptions,
    out: &mut String,
    depth: usize,
    contained: bool,
) {
    if depth > 32 {
        return;
    }
    let explicit = worksheet.region_size(region.id);
    let mut style_attr = String::new();
    if let Some(tag) = link_target_tag(worksheet, region) {
        let _ = write!(style_attr, " id=\"{}\"", escape_attr(tag));
    }
    if !contained {
        style_attr.push_str(" style=\"");
        let mut property = |name: &str, value: f32| {
            style_attr.push_str(name);
            push_fixed2(f64::from(value), &mut style_attr);
            style_attr.push_str("pt;");
        };
        property("left:", region.pos.x);
        property("top:", region.pos.y);
        if let Some(size) = explicit {
            property("width:", size.width);
            property("height:", size.height);
        }
        style_attr.push('"');
    }
    let class = |name: &str| {
        if contained {
            format!("region {name} contained")
        } else {
            format!("region {name}")
        }
    };
    match &region.kind {
        RegionKind::Math(statement) => {
            let _ = write!(
                out,
                "<div class=\"{}\"{}>",
                class("math-region"),
                style_attr
            );
            out.push_str(&mathml_statement(statement));
            append_html_statement_results(
                statement,
                region.display_unit.as_deref(),
                region.id,
                evaluation,
                options,
                out,
            );
            out.push_str("</div>\n");
        }
        RegionKind::Text(text) => {
            let _ = writeln!(
                out,
                "<div class=\"{}\"{}><pre class=\"plain-text\">{}</pre></div>",
                class("text-region"),
                style_attr,
                escape_html(text)
            );
        }
        RegionKind::RichText(document) => {
            let _ = write!(out, "<div class=\"{}\"{}>", class("rich-text"), style_attr);
            if let Some(background) = &document.background {
                let _ = write!(
                    out,
                    "<div style=\"background-color:{}\">",
                    escape_attr(&css_color(background))
                );
            }
            render_rich_text_html(document, evaluation, options, out);
            if document.background.is_some() {
                out.push_str("</div>");
            }
            out.push_str("</div>\n");
        }
        RegionKind::Plot(plot) => {
            let _ = write!(
                out,
                "<div class=\"{}\"{}>",
                class("plot-region"),
                style_attr
            );
            match evaluation.plots.get(&region.id) {
                Some(svg) => out.push_str(svg),
                None => render_plot_svg(worksheet, region.id, plot, &Environment::default(), out),
            }
            out.push_str("</div>\n");
        }
        RegionKind::Area(area) => {
            let open = if area.collapsed { "" } else { " open" };
            let _ = writeln!(
                out,
                "<details class=\"region area-region{}{}\"{}><summary>Area</summary>",
                if contained { " contained" } else { "" },
                open,
                style_attr
            );
            for child in &area.children {
                render_region_html_at(worksheet, child, evaluation, options, out, depth + 1, true);
            }
            out.push_str("</details>\n");
        }
        RegionKind::SolveBlock(block) => {
            let _ = writeln!(
                out,
                "<div class=\"{}\"{}><div class=\"container-label\">Solve block</div>",
                class("solve-block"),
                style_attr
            );
            render_solve_block_html(worksheet, block, evaluation, options, out, depth + 1);
            out.push_str("</div>\n");
        }
        RegionKind::Image(image) => {
            let _ = writeln!(
                out,
                "<div class=\"{}\"{}>{}</div>",
                class("image-region"),
                style_attr,
                image_html(image)
            );
        }
        RegionKind::Table(table) => {
            let _ = write!(
                out,
                "<div class=\"{}\"{}>",
                class("table-region"),
                style_attr
            );
            render_table_html(table, out);
            out.push_str("</div>\n");
        }
        RegionKind::Include(include) => {
            let _ = writeln!(
                out,
                "<div class=\"{}\"{}>Included worksheet: <code>{}</code></div>",
                class("include-region"),
                style_attr,
                escape_html(&include.path)
            );
        }
        RegionKind::Control(control) => {
            let label = if control.label.trim().is_empty() {
                control.variable.as_str()
            } else {
                control.label.as_str()
            };
            let _ = writeln!(
                out,
                "<div class=\"{}\"{}><span class=\"control-label\">{}</span> <span class=\"control-value\">{}</span></div>",
                class("control-region"),
                style_attr,
                escape_html(label),
                escape_html(&control.value_readout())
            );
        }
    }
}

fn render_region_inner_html(
    worksheet: &Worksheet,
    region: &Region,
    evaluation: &Evaluation,
    options: &FormatOptions,
    out: &mut String,
    depth: usize,
) {
    render_region_html_at(worksheet, region, evaluation, options, out, depth, true);
}

fn render_solve_block_html(
    worksheet: &Worksheet,
    block: &SolveBlock,
    evaluation: &Evaluation,
    options: &FormatOptions,
    out: &mut String,
    depth: usize,
) {
    for child in &block.children {
        let label = match child.role {
            SolveBlockRole::Guess => "Guess",
            SolveBlockRole::Constraint => "Constraint",
            SolveBlockRole::Solver => "Solver",
        };
        let _ = writeln!(
            out,
            "<div class=\"solve-child role-{}\"><span class=\"solve-role\">{}</span>",
            label.to_lowercase(),
            label
        );
        render_region_inner_html(worksheet, &child.region, evaluation, options, out, depth);
        out.push_str("</div>\n");
    }
}

/// Without keywords the statement already ends in the arrow.
fn needs_result_arrow(statement: &Statement) -> bool {
    statement
        .symbolic()
        .is_some_and(|symbolic| !symbolic.keywords.is_empty())
}

/// Append the symbolic and then the numeric result of a statement.
fn append_html_statement_results(
    statement: &Statement,
    unit: Option<&str>,
    id: u64,
    evaluation: &Evaluation,
    options: &FormatOptions,
    out: &mut String,
) {
    let symbolic = evaluation.symbolic.get(&id);
    if let Some(result) = symbolic {
        append_html_symbolic_result(statement, result, out);
    }
    // One message is enough when the symbolic evaluation failed.
    if statement.shows_value()
        && !matches!(symbolic, Some(Err(_)))
        && let Some(result) = evaluation.results.get(&id)
    {
        append_html_result(statement, unit, result, options, out);
    }
}

/// Value text in `unit`, or in the one chained behind a symbolic evaluation.
fn result_text(
    statement: &Statement,
    unit: Option<&str>,
    value: &Value,
    options: &FormatOptions,
) -> String {
    statement
        .chained_numeric()
        .and_then(NumericEval::unit_text)
        .or_else(|| unit.map(str::to_string))
        .and_then(|unit| format_value_in_unit(value, &unit, options).ok())
        .unwrap_or_else(|| format_value(value, options))
}

/// Typeset a symbolic result behind the arrow of its keyword stack.
fn append_html_symbolic_result(
    statement: &Statement,
    result: &Result<String, String>,
    out: &mut String,
) {
    let arrow = if needs_result_arrow(statement) {
        "<mo>→</mo>"
    } else {
        ""
    };
    match result {
        Ok(text) => {
            let body = match symbolic_result_expr(text) {
                Some(expr) => mathml_expr(&expr),
                None => format!("<mtext>{}</mtext>", escape_xml(text)),
            };
            let _ = write!(
                out,
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\"><mrow>{arrow}{body}</mrow></math>"
            );
        }
        Err(error) => {
            let _ = write!(
                out,
                "<span class=\"result error\"> error: {}</span>",
                escape_html(error)
            );
        }
    }
}

fn append_html_result(
    statement: &Statement,
    unit: Option<&str>,
    result: &Result<Value, String>,
    options: &FormatOptions,
    out: &mut String,
) {
    match result {
        Ok(value) => {
            let _ = write!(
                out,
                "<span class=\"result\"> = {}</span>",
                escape_html(&result_text(statement, unit, value, options))
            );
        }
        Err(error) => {
            let _ = write!(
                out,
                "<span class=\"result error\"> error: {}</span>",
                escape_html(error)
            );
        }
    }
}

fn render_rich_text_html(
    document: &RichTextDocument,
    evaluation: &Evaluation,
    options: &FormatOptions,
    out: &mut String,
) {
    let mut numbered_counter = 0usize;
    for paragraph in &document.paragraphs {
        let look = crate::TextStyle::built_in(paragraph.style.style_name);
        let class = match paragraph.style.style_name {
            crate::NamedTextStyle::Normal | crate::NamedTextStyle::Custom(_) => "rt-paragraph",
            crate::NamedTextStyle::Title => "rt-paragraph rt-title",
            crate::NamedTextStyle::Subtitle => "rt-paragraph rt-subtitle",
            crate::NamedTextStyle::Heading1 => "rt-paragraph rt-heading1",
            crate::NamedTextStyle::Heading2 => "rt-paragraph rt-heading2",
            crate::NamedTextStyle::Heading3 => "rt-paragraph rt-heading3",
        };
        let align = match paragraph.style.alignment {
            TextAlignment::Left => "left",
            TextAlignment::Center => "center",
            TextAlignment::Right => "right",
            TextAlignment::Justify => "justify",
        };
        let indent = u32::from(paragraph.style.indent_level) * 24;
        let left = indent as f32 + paragraph.style.left_indent_pt.max(0.0);
        let margin_left = if paragraph.style.left_indent_pt == 0.0 {
            format!("{indent}pt")
        } else {
            format!("{left:.2}pt")
        };
        let _ = write!(
            out,
            "<p class=\"{class}\" style=\"text-align:{align};margin-left:{margin_left}\">"
        );
        match paragraph.style.list_kind {
            ListKind::Bullet => out.push_str("<span class=\"list-marker\">• </span>"),
            ListKind::Numbered => {
                numbered_counter += 1;
                let _ = write!(
                    out,
                    "<span class=\"list-marker\">{numbered_counter}. </span>"
                );
            }
            ListKind::None => {
                numbered_counter = 0;
            }
        }
        for inline in &paragraph.inlines {
            match inline {
                InlineNode::Run { text, style } => {
                    out.push_str(&html_run(text, &completed(style, &look)));
                }
                InlineNode::Hyperlink { url, runs } => {
                    let _ = write!(out, "<a href=\"{}\">", escape_attr(url));
                    for run in runs {
                        out.push_str(&html_run(&run.text, &completed(&run.style, &look)));
                    }
                    out.push_str("</a>");
                }
                InlineNode::EmbeddedMath {
                    id,
                    statement,
                    display_only,
                } => {
                    out.push_str("<span class=\"inline-math\">");
                    out.push_str(&mathml_statement(statement));
                    if !*display_only {
                        append_html_statement_results(
                            statement, None, *id, evaluation, options, out,
                        );
                    }
                    out.push_str("</span>");
                }
            }
        }
        out.push_str("</p>\n");
    }
}

/// `style` with what it leaves to the style of its paragraph.
fn completed(style: &TextRunStyle, look: &crate::TextStyle) -> TextRunStyle {
    let mut style = style.clone();
    look.complete(&mut style);
    style
}

fn html_run(text: &str, style: &TextRunStyle) -> String {
    let css = html_style_css(style);
    if css.is_empty() {
        escape_html(text).into_owned()
    } else {
        format!(
            "<span style=\"{}\">{}</span>",
            escape_attr(&css),
            escape_html(text)
        )
    }
}

fn html_style_css(style: &TextRunStyle) -> String {
    let mut css = String::new();
    if let Some(family) = &style.font_family {
        let _ = write!(css, "font-family:{};", escape_css_value(family));
    }
    if let Some(size) = style.font_size {
        let _ = write!(css, "font-size:{size}pt;");
    }
    if style.bold {
        css.push_str("font-weight:bold;");
    }
    if style.italic {
        css.push_str("font-style:italic;");
    }
    let mut decorations = Vec::new();
    if style.underline {
        decorations.push("underline");
    }
    if style.strikethrough {
        decorations.push("line-through");
    }
    if !decorations.is_empty() {
        let _ = write!(css, "text-decoration:{};", decorations.join(" "));
    }
    match style.script {
        crate::TextScript::Normal => {}
        crate::TextScript::Subscript => css.push_str("vertical-align:sub;font-size:0.75em;"),
        crate::TextScript::Superscript => css.push_str("vertical-align:super;font-size:0.75em;"),
    }
    if let Some(color) = &style.color {
        let _ = write!(css, "color:{};", css_color(color));
    }
    if let Some(highlight) = &style.highlight {
        let _ = write!(css, "background-color:{};", css_color(highlight));
    }
    css
}

fn css_color(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() == 9 && value.starts_with('#') {
        format!("#{}", &value[3..])
    } else {
        value.to_string()
    }
}

fn escape_css_value(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control() && *ch != ';' && *ch != '"' && *ch != '\'')
        .collect()
}

fn render_table_html(table: &TableData, out: &mut String) {
    out.push_str("<table class=\"input-table\"><thead><tr>");
    for column in &table.columns {
        let unit = column
            .unit
            .as_ref()
            .map(|unit| format!(" <span class=\"unit\">({})</span>", escape_html(unit)))
            .unwrap_or_default();
        let _ = write!(out, "<th>{}{unit}</th>", escape_html(&column.name));
    }
    out.push_str("</tr></thead><tbody>");
    for row in &table.rows {
        out.push_str("<tr>");
        for value in row {
            let _ = write!(out, "<td>{}</td>", escape_html(&format_number(*value)));
        }
        out.push_str("</tr>");
    }
    out.push_str("</tbody></table>\n");
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn image_html(image: &ImageContent) -> String {
    let source = match &image.source {
        ImageSource::Embedded { format, base64 } => {
            let mime = match format {
                ImageFormat::Png => "image/png",
                ImageFormat::Jpeg => "image/jpeg",
            };
            format!("data:{mime};base64,{base64}")
        }
        ImageSource::Path(path) => path.clone(),
    };
    format!(
        "<img class=\"region-image\" alt=\"Worksheet image\" src=\"{}\" style=\"width:{:.2}pt;height:{:.2}pt\">",
        escape_attr(&source),
        image.display_width,
        image.display_height
    )
}

fn render_plot_svg(
    worksheet: &Worksheet,
    region_id: u64,
    region: &PlotRegion,
    env: &Environment,
    out: &mut String,
) {
    let default_size = match region.kind() {
        mathcrab_plot::PlotKind::Xy => (300.0_f32, 230.0_f32),
        mathcrab_plot::PlotKind::Polar => (250.0_f32, 250.0_f32),
        mathcrab_plot::PlotKind::Contour => (320.0_f32, 260.0_f32),
        mathcrab_plot::PlotKind::Plot3D => (320.0_f32, 280.0_f32),
    };
    let (width, height) = worksheet
        .region_size(region_id)
        .map(|size| {
            (
                finite_positive(size.width, default_size.0),
                finite_positive(size.height, default_size.1),
            )
        })
        .unwrap_or(default_size);
    let mut plot = region.plot.clone();
    region.bind_defined_abscissa(env, &mut plot);
    let x_override = AxisOverrideExpressions {
        min: region.axis_expressions.x_min.as_deref(),
        max: region.axis_expressions.x_max.as_deref(),
        tick_step: region.axis_expressions.x_tick_step.as_deref(),
    };
    if let Some(axis) = plot.x_axes.first_mut()
        && let Ok(updated) = resolve_axis_expressions(env, axis, x_override)
    {
        *axis = updated;
    }
    let y_override = AxisOverrideExpressions {
        min: region.axis_expressions.y_min.as_deref(),
        max: region.axis_expressions.y_max.as_deref(),
        tick_step: region.axis_expressions.y_tick_step.as_deref(),
    };
    if let Some(axis) = plot.y_axes.first_mut()
        && let Ok(updated) = resolve_axis_expressions(env, axis, y_override)
    {
        *axis = updated;
    }
    if let Some(hint) = region
        .x_expression
        .as_deref()
        .map(str::trim)
        .filter(|value| is_valid_identifier(value))
    {
        let default_parameter = match plot.kind {
            mathcrab_plot::PlotKind::Xy
            | mathcrab_plot::PlotKind::Contour
            | mathcrab_plot::PlotKind::Plot3D => "x",
            mathcrab_plot::PlotKind::Polar => "theta",
        };
        if hint != default_parameter && hint != "θ" {
            for trace in &mut plot.traces {
                if trace.parameter.is_none() {
                    trace.parameter = Some(hint.to_string());
                }
            }
        }
    }
    let limits = PlotLimits::default();
    let evaluated = match evaluate_plot_with_env(&plot, env, &limits) {
        Ok(evaluated) => evaluated,
        Err(error) => {
            let _ = write!(
                out,
                "<div class=\"plot-error\">Plot error: {}</div>",
                escape_html(&error.to_string())
            );
            return;
        }
    };
    let options = PlotLayoutOptions {
        width: f64::from(width),
        height: f64::from(height),
        outer_margin: 4.0,
        extra_left_margin: 0.0,
        font_size: 9.0,
        title_font_size: 11.0,
        tick_length: 3.0,
        label_gap: 3.0,
        axis_line_width: 0.8,
        bar_width_ratio: 0.8,
    };
    let scene = match layout_plot(&evaluated, &options) {
        Ok(scene) => scene,
        Err(error) => {
            let _ = write!(
                out,
                "<div class=\"plot-error\">Plot layout error: {}</div>",
                escape_html(&error.to_string())
            );
            return;
        }
    };
    render_scene_svg(&scene, out);
}

fn render_scene_svg(scene: &PlotScene, out: &mut String) {
    let width = finite_positive(scene.width as f32, 1.0);
    let height = finite_positive(scene.height as f32, 1.0);
    let _ = writeln!(
        out,
        "<svg class=\"plot-svg\" xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.2}pt\" height=\"{height:.2}pt\" viewBox=\"0 0 {:.2} {:.2}\" role=\"img\">",
        scene.width, scene.height
    );
    for op in &scene.ops {
        match op {
            PlotDrawOp::Rect { rect, fill, stroke } => {
                out.push_str("<rect");
                push_lengths(
                    [
                        ("x", rect.x),
                        ("y", rect.y),
                        ("width", rect.width),
                        ("height", rect.height),
                    ],
                    out,
                );
                match fill {
                    Some(color) => push_svg_fill(*color, out),
                    None => out.push_str(" fill=\"none\""),
                }
                if let Some(stroke) = stroke {
                    push_svg_stroke(*stroke, out);
                }
                out.push_str("/>\n");
            }
            PlotDrawOp::Polyline { points, stroke } => {
                if points.len() < 2 {
                    continue;
                }
                out.push_str("<polyline fill=\"none\" points=\"");
                push_points(points, out);
                out.push('"');
                push_svg_stroke(*stroke, out);
                out.push_str("/>\n");
            }
            PlotDrawOp::Line { from, to, stroke } | PlotDrawOp::Marker { from, to, stroke } => {
                out.push_str("<line");
                push_lengths(
                    [("x1", from.x), ("y1", from.y), ("x2", to.x), ("y2", to.y)],
                    out,
                );
                push_svg_stroke(*stroke, out);
                out.push_str(" />\n");
            }
            PlotDrawOp::Polygon {
                points,
                fill,
                stroke,
            } => {
                if points.len() < 3 {
                    continue;
                }
                out.push_str("<polygon points=\"");
                push_points(points, out);
                out.push('"');
                push_svg_fill(*fill, out);
                if let Some(stroke) = stroke {
                    push_svg_stroke(*stroke, out);
                }
                out.push_str("/>\n");
            }
            PlotDrawOp::Bar { rect, color } => {
                out.push_str("<rect");
                push_lengths(
                    [
                        ("x", rect.x),
                        ("y", rect.y),
                        ("width", rect.width),
                        ("height", rect.height),
                    ],
                    out,
                );
                push_svg_fill(*color, out);
                out.push_str("/>\n");
            }
            PlotDrawOp::Point {
                center,
                symbol,
                size,
                color,
            } => {
                push_svg_symbol(*symbol, *center, size.max(0.5), *color, out);
            }
            PlotDrawOp::Text {
                position,
                text,
                color,
                font_size,
                anchor,
                rotation_deg,
            } => {
                let anchor = match anchor {
                    TextAnchor::Start => "start",
                    TextAnchor::Middle => "middle",
                    TextAnchor::End => "end",
                };
                out.push_str("<text");
                push_lengths([("x", position.x), ("y", position.y)], out);
                let _ = write!(
                    out,
                    " fill=\"{}\" font-family=\"Helvetica, Arial, sans-serif\"",
                    plot_color_hex(*color)
                );
                push_lengths([("font-size", *font_size)], out);
                let _ = write!(out, " text-anchor=\"{anchor}\"{}", svg_opacity_attr(*color));
                if rotation_deg.abs() > 1e-9 {
                    let _ = write!(
                        out,
                        " transform=\"rotate({:.2} {:.2} {:.2})\"",
                        rotation_deg, position.x, position.y
                    );
                }
                let _ = writeln!(out, ">{}</text>", escape_html(text));
            }
        }
    }
    out.push_str("</svg>\n");
}

fn push_svg_symbol(
    symbol: PlotSymbolKind,
    center: mathcrab_plot::Point,
    size: f64,
    color: PlotColor,
    out: &mut String,
) {
    let outline = PlotStroke::new(
        color,
        mathcrab_plot::symbol_line_width(size),
        mathcrab_plot::LineStyle::Solid,
    );
    let paint = |filled: bool, out: &mut String| {
        if filled {
            push_svg_fill(color, out);
        } else {
            out.push_str(" fill=\"none\"");
            push_svg_stroke(outline, out);
        }
        out.push_str("/>\n");
    };
    match mathcrab_plot::symbol_shape(symbol, center, size) {
        None => {}
        Some(SymbolShape::Circle {
            center,
            radius,
            filled,
        }) => {
            out.push_str("<circle");
            push_lengths([("cx", center.x), ("cy", center.y), ("r", radius)], out);
            paint(filled, out);
        }
        Some(SymbolShape::Polygon { points, filled }) => {
            out.push_str("<polygon points=\"");
            push_points(&points, out);
            out.push('"');
            paint(filled, out);
        }
        Some(SymbolShape::Strokes(strokes)) => {
            for [from, to] in strokes {
                out.push_str("<line");
                push_lengths(
                    [("x1", from.x), ("y1", from.y), ("x2", to.x), ("y2", to.y)],
                    out,
                );
                paint(false, out);
            }
        }
    }
}

fn push_points(points: &[mathcrab_plot::Point], out: &mut String) {
    out.reserve(points.len() * 14);
    for point in points {
        push_fixed2(point.x, out);
        out.push(',');
        push_fixed2(point.y, out);
        out.push(' ');
    }
}

/// Append `value` exactly as `{:.2}` formats it.
fn push_fixed2(value: f64, out: &mut String) {
    let scaled = value.abs() * 100.0;
    let hundredths = scaled.round();
    // Close to a tie only the exact decimal expansion rounds correctly.
    let is_tie = ((scaled - hundredths).abs() - 0.5).abs() < 1e-6;
    let is_small = scaled < 1e9;
    if is_tie || !is_small {
        let _ = write!(out, "{value:.2}");
        return;
    }
    if value.is_sign_negative() {
        out.push('-');
    }
    let hundredths = hundredths as u32;
    let mut digits = [b'0'; 10];
    let mut start = digits.len();
    let mut rest = hundredths;
    while rest > 0 || start > digits.len() - 3 {
        start -= 1;
        digits[start] = b'0' + (rest % 10) as u8;
        rest /= 10;
    }
    let split = digits.len() - 2;
    out.extend(digits[start..split].iter().copied().map(char::from));
    out.push('.');
    out.extend(digits[split..].iter().copied().map(char::from));
}

/// Append ` name="value"` pairs of lengths in points.
fn push_lengths<const N: usize>(attributes: [(&str, f64); N], out: &mut String) {
    for (name, value) in attributes {
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        push_fixed2(value, out);
        out.push('"');
    }
}

fn push_svg_fill(color: PlotColor, out: &mut String) {
    out.push_str(" fill=\"");
    push_color_hex(color, out);
    out.push('"');
    if color.a != 255 {
        out.push_str(&svg_opacity_attr(color));
    }
}

fn push_svg_stroke(stroke: PlotStroke, out: &mut String) {
    out.push_str(" stroke=\"");
    push_color_hex(stroke.color, out);
    out.push('"');
    push_lengths([("stroke-width", stroke.thickness)], out);
    if stroke.color.a != 255 {
        out.push_str(&svg_opacity_attr(stroke.color));
    }
    let dash = stroke.line_style.dash_pattern();
    if !dash.is_empty() {
        out.push_str(" stroke-dasharray=\"");
        for (index, value) in dash.iter().enumerate() {
            if index > 0 {
                out.push(' ');
            }
            push_fixed2(value * stroke.thickness, out);
        }
        out.push('"');
    }
}

fn push_color_hex(color: PlotColor, out: &mut String) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    out.push('#');
    for channel in [color.r, color.g, color.b] {
        for digit in [channel >> 4, channel & 15] {
            out.push(char::from(DIGITS[usize::from(digit)]));
        }
    }
}

fn svg_opacity_attr(color: PlotColor) -> String {
    if color.a == 255 {
        String::new()
    } else {
        format!(
            " fill-opacity=\"{:.3}\" stroke-opacity=\"{:.3}\"",
            f32::from(color.a) / 255.0,
            f32::from(color.a) / 255.0
        )
    }
}

fn plot_color_hex(color: PlotColor) -> String {
    let mut hex = String::with_capacity(7);
    push_color_hex(color, &mut hex);
    hex
}

// ---------------------------------------------------------------------------
// MathML typesetting
// ---------------------------------------------------------------------------

fn escape_xml(text: &str) -> Cow<'_, str> {
    match NameLabel::strip_all(text) {
        Cow::Borrowed(text) => escape_markup(text),
        Cow::Owned(text) => Cow::Owned(escape_markup(&text).into_owned()),
    }
}

fn escape_markup(text: &str) -> Cow<'_, str> {
    let is_special = |byte: u8| matches!(byte, b'&' | b'<' | b'>' | b'"' | b'\'');
    if !text.bytes().any(is_special) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    Cow::Owned(out)
}

fn escape_html(text: &str) -> Cow<'_, str> {
    escape_xml(text)
}

fn escape_attr(text: &str) -> Cow<'_, str> {
    escape_xml(text)
}

/// Defined name and `:=` or `≡`; empty for an evaluation.
fn mathml_definition_head(statement: &Statement) -> String {
    match statement {
        Statement::Define { name, .. } => format!(
            "<mi>{}</mi><mo>:=</mo>",
            escape_xml(&literal_identifier_text(name))
        ),
        Statement::GlobalDefine { name, .. } => format!(
            "<mi>{}</mi><mo>≡</mo>",
            escape_xml(&literal_identifier_text(name))
        ),
        Statement::DefineElements { target, .. } => {
            format!("{}<mo>:=</mo>", mathml_expr(target))
        }
        Statement::DefineDestructure { target, .. } => {
            format!("{}<mo>:=</mo>", mathml_expr(target))
        }
        Statement::GlobalDefineDestructure { target, .. } => {
            format!("{}<mo>≡</mo>", mathml_expr(target))
        }
        Statement::DefineFunction { name, params, .. } => {
            let params = params
                .iter()
                .map(|param| format!("<mi>{}</mi>", escape_xml(&literal_identifier_text(param))))
                .collect::<Vec<_>>()
                .join("<mo>,</mo>");
            format!(
                "<mrow><mi>{}</mi><mo>(</mo>{params}<mo>)</mo></mrow><mo>:=</mo>",
                escape_xml(name)
            )
        }
        _ => String::new(),
    }
}

/// Expression, arrow and keyword stack of a symbolic evaluation.
fn mathml_symbolic(
    expr: &Expr,
    keywords: &[SymbolicKeyword],
    hide_lhs: bool,
    hide_keywords: bool,
) -> String {
    let mut parts = Vec::new();
    if !hide_lhs {
        parts.push(mathml_expr(expr));
    }
    if !hide_keywords {
        parts.push("<mo>→</mo>".to_string());
        for keyword in keywords {
            let args = if keyword.arguments.is_empty() {
                String::new()
            } else {
                format!(
                    "<mrow><mo>(</mo>{}<mo>)</mo></mrow>",
                    keyword
                        .arguments
                        .iter()
                        .map(mathml_expr)
                        .collect::<Vec<_>>()
                        .join("<mo>,</mo>")
                )
            };
            parts.push(format!("<mi>{}</mi>{args}", escape_xml(&keyword.name)));
        }
    }
    parts.concat()
}

fn mathml_statement(statement: &Statement) -> String {
    let body = match statement {
        Statement::Define { expr, .. }
        | Statement::GlobalDefine { expr, .. }
        | Statement::DefineElements { expr, .. }
        | Statement::DefineDestructure { expr, .. }
        | Statement::GlobalDefineDestructure { expr, .. }
        | Statement::DefineFunction { body: expr, .. } => format!(
            "<mrow>{}{}</mrow>",
            mathml_definition_head(statement),
            mathml_expr(expr)
        ),
        Statement::SymbolicEval {
            expr,
            keywords,
            hide_lhs,
            hide_keywords,
        } => {
            format!(
                "<mrow>{}</mrow>",
                mathml_symbolic(expr, keywords, *hide_lhs, *hide_keywords)
            )
        }
        Statement::SymbolicChain { base, symbolic, .. } => {
            let tail = mathml_symbolic(
                base.expr(),
                &symbolic.keywords,
                symbolic.hide_lhs,
                symbolic.hide_keywords,
            );
            format!("<mrow>{}{tail}</mrow>", mathml_definition_head(base))
        }
        Statement::ShownDefinition { base, .. } => return mathml_statement(base),
        Statement::Evaluate(expr) => mathml_expr(expr),
    };
    format!("<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">{body}</math>")
}

fn mathml_precedence(expr: &Expr) -> u8 {
    match expr {
        Expr::Binary { op, .. } => match op {
            BinOp::Pow => 3,
            BinOp::Mul | BinOp::Div => 2,
            BinOp::Add | BinOp::Sub => 1,
        },
        Expr::Neg(_) | Expr::Not(_) => 3,
        Expr::Compare { .. } | Expr::Logical { .. } | Expr::Range { .. } => 0,
        _ => 4,
    }
}

fn mathml_operand(expr: &Expr, min_precedence: u8) -> String {
    let rendered = mathml_expr(expr);
    if mathml_precedence(expr) < min_precedence {
        format!("<mrow><mo>(</mo>{rendered}<mo>)</mo></mrow>")
    } else {
        rendered
    }
}

fn mathml_power_base(expr: &Expr) -> String {
    let rendered = mathml_expr(expr);
    if mathml_precedence(expr) < 4 {
        format!("<mrow><mo>(</mo>{rendered}<mo>)</mo></mrow>")
    } else {
        rendered
    }
}

fn mathml_expr(expr: &Expr) -> String {
    match expr {
        Expr::Number(value) => format!("<mn>{}</mn>", escape_xml(&format_number(*value))),
        Expr::Bool(value) => format!("<mi>{value}</mi>"),
        Expr::String(text) => format!("<mtext>{}</mtext>", escape_xml(text)),
        Expr::AffineQuantity { value, unit } => format!(
            "<mrow><mn>{}</mn><mspace width=\"0.167em\"/><mi>{}</mi></mrow>",
            escape_xml(&format_number(*value)),
            escape_xml(unit)
        ),
        Expr::Ident(name) => format!("<mi>{}</mi>", escape_xml(&literal_identifier_text(name))),
        Expr::Neg(inner) => format!("<mrow><mo>-</mo>{}</mrow>", mathml_expr(inner)),
        Expr::Not(inner) => format!("<mrow><mo>¬</mo>{}</mrow>", mathml_expr(inner)),
        Expr::Call { name, args } => mathml_call(name, args),
        Expr::Binary { op, lhs, rhs } => match op {
            BinOp::Div => format!("<mfrac>{}{}</mfrac>", mathml_expr(lhs), mathml_expr(rhs)),
            BinOp::Pow => {
                let base = mathml_power_base(lhs);
                let exponent = match rhs.as_ref() {
                    Expr::Binary { op: BinOp::Pow, .. } => mathml_expr(rhs),
                    _ => mathml_operand(rhs, 4),
                };
                format!("<msup>{base}{exponent}</msup>")
            }
            BinOp::Add => format!(
                "<mrow>{}<mo>+</mo>{}</mrow>",
                mathml_operand(lhs, 1),
                mathml_operand(rhs, 1)
            ),
            BinOp::Sub => {
                let right = if matches!(rhs.as_ref(), Expr::Neg(_)) {
                    format!("<mrow><mo>(</mo>{}<mo>)</mo></mrow>", mathml_expr(rhs))
                } else {
                    mathml_operand(rhs, 2)
                };
                format!("<mrow>{}<mo>-</mo>{right}</mrow>", mathml_operand(lhs, 1))
            }
            BinOp::Mul => {
                let right = if matches!(
                    rhs.as_ref(),
                    Expr::Neg(_) | Expr::Binary { op: BinOp::Div, .. }
                ) {
                    format!("<mrow><mo>(</mo>{}<mo>)</mo></mrow>", mathml_expr(rhs))
                } else {
                    mathml_operand(rhs, 2)
                };
                format!(
                    "<mrow>{}<mo>&#x2062;</mo>{right}</mrow>",
                    mathml_operand(lhs, 2)
                )
            }
        },
        Expr::Compare { op, lhs, rhs } => {
            let symbol = match op {
                CompareOp::Eq => "=",
                CompareOp::Ne => "≠",
                CompareOp::Lt => "<",
                CompareOp::Le => "≤",
                CompareOp::Gt => ">",
                CompareOp::Ge => "≥",
            };
            format!(
                "<mrow>{}<mo>{symbol}</mo>{}</mrow>",
                mathml_operand(lhs, 1),
                mathml_operand(rhs, 1)
            )
        }
        Expr::Logical { op, lhs, rhs } => {
            let symbol = match op {
                LogicalOp::And => "∧",
                LogicalOp::Or => "∨",
            };
            format!(
                "<mrow>{}<mo>{symbol}</mo>{}</mrow>",
                mathml_operand(lhs, 0),
                mathml_operand(rhs, 0)
            )
        }
        Expr::Vector(items) => format!(
            "<mrow><mo>[</mo>{}<mo>]</mo></mrow>",
            items
                .iter()
                .map(mathml_expr)
                .collect::<Vec<_>>()
                .join("<mo>,</mo>")
        ),
        Expr::Matrix { rows, cols, data } => {
            let mut out = String::from("<mrow><mo>[</mo><mtable>");
            for row in 0..*rows {
                out.push_str("<mtr>");
                for col in 0..*cols {
                    out.push_str("<mtd>");
                    if let Some(cell) = data.get(row * *cols + col) {
                        out.push_str(&mathml_expr(cell));
                    }
                    out.push_str("</mtd>");
                }
                out.push_str("</mtr>");
            }
            out.push_str("</mtable><mo>]</mo></mrow>");
            out
        }
        Expr::Range { start, next, end } => match next {
            Some(next) => format!(
                "<mrow>{}<mo>,</mo>{}<mo>..</mo>{}</mrow>",
                mathml_expr(start),
                mathml_expr(next),
                mathml_expr(end)
            ),
            None => format!(
                "<mrow>{}<mo>..</mo>{}</mrow>",
                mathml_expr(start),
                mathml_expr(end)
            ),
        },
        Expr::Index { target, indices } => format!(
            "<mrow>{}<mo>[</mo>{}<mo>]</mo></mrow>",
            mathml_expr(target),
            indices
                .iter()
                .map(mathml_expr)
                .collect::<Vec<_>>()
                .join("<mo>,</mo>")
        ),
        Expr::Derivative { var, order, body } | Expr::PartialDerivative { var, order, body } => {
            let partial = matches!(expr, Expr::PartialDerivative { .. });
            let d = if partial { "∂" } else { "d" };
            let var = escape_xml(var);
            let (numerator, denominator) = match order {
                Some(order) => {
                    let order_ml = mathml_expr(order);
                    (
                        format!("<msup><mi>{d}</mi>{order_ml}</msup>"),
                        format!("<mrow><mi>{d}</mi><msup><mi>{var}</mi>{order_ml}</msup></mrow>"),
                    )
                }
                None => (
                    format!("<mi>{d}</mi>"),
                    format!("<mrow><mi>{d}</mi><mi>{var}</mi></mrow>"),
                ),
            };
            format!(
                "<mrow><mfrac>{numerator}{denominator}</mfrac><mrow>{}</mrow></mrow>",
                mathml_expr(body)
            )
        }
        Expr::Integral {
            var,
            lower,
            upper,
            body,
            algorithm,
        } => {
            let _ = algorithm;
            format!(
                "<mrow><msubsup><mo>∫</mo>{}{}</msubsup>{}<mo>d</mo><mi>{}</mi></mrow>",
                mathml_expr(lower),
                mathml_expr(upper),
                mathml_expr(body),
                escape_xml(var)
            )
        }
        Expr::Summation { var, bounds, body } => mathml_iteration("∑", var, bounds, body),
        Expr::Product { var, bounds, body } => mathml_iteration("∏", var, bounds, body),
        Expr::Gradient { vars, body } => {
            let vars_ml = vars
                .iter()
                .map(|var| format!("<mi>{}</mi>", escape_xml(var)))
                .collect::<Vec<_>>()
                .join("<mo>,</mo>");
            format!(
                "<mrow><msub><mo>∇</mo><mrow>{vars_ml}</mrow></msub>{}</mrow>",
                mathml_expr(body)
            )
        }
        Expr::Limit {
            var,
            target,
            direction,
            body,
        } => {
            let side = match direction {
                LimitDirection::TwoSided => "",
                LimitDirection::Left => "<mo>-</mo>",
                LimitDirection::Right => "<mo>+</mo>",
            };
            format!(
                "<mrow><munder><mo>lim</mo><mrow><mi>{}</mi>{side}<mo>→</mo>{}</mrow></munder>{}</mrow>",
                escape_xml(var),
                mathml_expr(target),
                mathml_expr(body)
            )
        }
        Expr::Program(steps) => mathml_program(steps),
    }
}

fn mathml_iteration(symbol: &str, var: &str, bounds: &IterationBounds, body: &Expr) -> String {
    match bounds {
        IterationBounds::Bounds { lower, upper } => format!(
            "<mrow><munderover><mo>{symbol}</mo><mrow><mi>{}</mi><mo>=</mo>{}</mrow>{}</munderover>{}</mrow>",
            escape_xml(var),
            mathml_expr(lower),
            mathml_expr(upper),
            mathml_expr(body)
        ),
        IterationBounds::Range(range) => format!(
            "<mrow><munder><mo>{symbol}</mo><mrow><mi>{}</mi><mo>∈</mo>{}</mrow></munder>{}</mrow>",
            escape_xml(var),
            mathml_expr(range),
            mathml_expr(body)
        ),
    }
}

fn mathml_call(name: &str, args: &[Expr]) -> String {
    let arg_ml = |index: usize| {
        args.get(index)
            .map(mathml_expr)
            .unwrap_or_else(|| "<mi></mi>".to_string())
    };
    match (name, args.len()) {
        ("factorial", 1) => format!("<mrow>{}<mo>!</mo></mrow>", arg_ml(0)),
        ("percent", 1) => format!("<mrow>{}<mo>%</mo></mrow>", arg_ml(0)),
        ("conjugate", 1) => format!("<mover><mrow>{}</mrow><mo>‾</mo></mover>", arg_ml(0)),
        ("transpose", 1) => format!("<msup>{}<mi>T</mi></msup>", mathml_power_base(&args[0])),
        ("det", 1) => format!("<mrow><mo>|</mo>{}<mo>|</mo></mrow>", arg_ml(0)),
        ("vector_sum", 1) => format!("<mrow><mo>∑</mo>{}</mrow>", arg_ml(0)),
        ("vectorize", 1) => format!("<mover><mrow>{}</mrow><mo>→</mo></mover>", arg_ml(0)),
        ("polar", 2) => format!(
            "<mrow>{}<mo>∠</mo>{}</mrow>",
            mathml_expr(&args[0]),
            mathml_expr(&args[1])
        ),
        ("cross", 2) => format!(
            "<mrow>{}<mo>×</mo>{}</mrow>",
            mathml_expr(&args[0]),
            mathml_expr(&args[1])
        ),
        ("inverse", 1) => format!("<msup>{}<mn>-1</mn></msup>", mathml_power_base(&args[0])),
        ("matrow", 2) | ("matcol", 2) => format!(
            "<msub>{}<mrow>{}</mrow></msub>",
            mathml_expr(&args[0]),
            mathml_expr(&args[1])
        ),
        ("xor", 2) => format!(
            "<mrow>{}<mo>⊕</mo>{}</mrow>",
            mathml_expr(&args[0]),
            mathml_expr(&args[1])
        ),
        ("element_of", 2) => format!(
            "<mrow>{}<mo>∈</mo>{}</mrow>",
            mathml_expr(&args[0]),
            mathml_expr(&args[1])
        ),
        _ => {
            let rendered = args
                .iter()
                .map(mathml_expr)
                .collect::<Vec<_>>()
                .join("<mo>,</mo>");
            format!(
                "<mrow><mi>{}</mi><mo>(</mo>{rendered}<mo>)</mo></mrow>",
                escape_xml(name)
            )
        }
    }
}

fn mathml_program(steps: &[ProgramStep]) -> String {
    let mut out = String::from("<mtable columnalign=\"left\">");
    for step in steps {
        out.push_str("<mtr><mtd>");
        out.push_str(&mathml_program_step(step));
        out.push_str("</mtd></mtr>");
    }
    out.push_str("</mtable>");
    out
}

fn mathml_program_step(step: &ProgramStep) -> String {
    match step {
        ProgramStep::LocalAssign { target, expr }
        | ProgramStep::LocalDestructure { target, expr } => format!(
            "<mrow>{}<mo>←</mo>{}</mrow>",
            mathml_expr(target),
            mathml_expr(expr)
        ),
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            let mut out = format!(
                "<mrow><mi>if</mi><mspace width=\"0.25em\"/>{}</mrow>",
                mathml_expr(condition)
            );
            out.push_str(&mathml_program(then_body));
            for branch in branches {
                let label = match branch.kind {
                    ConditionalBranchKind::ElseIf => "else if",
                    ConditionalBranchKind::AlsoIf => "also if",
                };
                let _ = write!(
                    out,
                    "<mrow><mi>{label}</mi><mspace width=\"0.25em\"/>{}</mrow>",
                    mathml_expr(&branch.condition)
                );
                out.push_str(&mathml_program(&branch.body));
            }
            if let Some(else_body) = else_body {
                out.push_str("<mi>else</mi>");
                out.push_str(&mathml_program(else_body));
            }
            out
        }
        ProgramStep::For {
            var,
            iterable,
            body,
        } => {
            let mut out = format!(
                "<mrow><mi>for</mi><mspace width=\"0.25em\"/><mi>{}</mi><mspace width=\"0.25em\"/><mo>∈</mo><mspace width=\"0.25em\"/>{}</mrow>",
                escape_xml(var),
                mathml_expr(iterable)
            );
            out.push_str(&mathml_program(body));
            out
        }
        ProgramStep::While { condition, body } => {
            let mut out = format!(
                "<mrow><mi>while</mi><mspace width=\"0.25em\"/>{}</mrow>",
                mathml_expr(condition)
            );
            out.push_str(&mathml_program(body));
            out
        }
        ProgramStep::Try { body, on_error } => {
            let mut out = String::from("<mi>try</mi>");
            out.push_str(&mathml_program(body));
            out.push_str("<mi>on error</mi>");
            out.push_str(&mathml_program(on_error));
            out
        }
        ProgramStep::Break => "<mi>break</mi>".to_string(),
        ProgramStep::Continue => "<mi>continue</mi>".to_string(),
        ProgramStep::Return(expr) => format!(
            "<mrow><mi>return</mi><mspace width=\"0.25em\"/>{}</mrow>",
            mathml_expr(expr)
        ),
        ProgramStep::Expr(expr) => mathml_expr(expr),
    }
}

// ---------------------------------------------------------------------------
// RTF rendering
// ---------------------------------------------------------------------------

fn collect_rtf_colors(worksheet: &Worksheet) -> Vec<(u8, u8, u8)> {
    fn push_unique(colors: &mut Vec<(u8, u8, u8)>, color: (u8, u8, u8)) {
        if color != (0, 0, 0) && !colors.contains(&color) && colors.len() < 200 {
            colors.push(color);
        }
    }
    fn collect_style(style: &TextRunStyle, colors: &mut Vec<(u8, u8, u8)>) {
        if let Some(value) = &style.color
            && let Some(rgb) = parse_hex_rgb(value)
        {
            push_unique(colors, rgb);
        }
        if let Some(value) = &style.highlight
            && let Some(rgb) = parse_hex_rgb(value)
        {
            push_unique(colors, rgb);
        }
    }
    fn collect_document(document: &RichTextDocument, colors: &mut Vec<(u8, u8, u8)>) {
        if let Some(rgb) = document.background.as_deref().and_then(parse_hex_rgb) {
            push_unique(colors, rgb);
        }
        for paragraph in &document.paragraphs {
            for inline in &paragraph.inlines {
                match inline {
                    InlineNode::Run { style, .. } => collect_style(style, colors),
                    InlineNode::Hyperlink { runs, .. } => {
                        for run in runs {
                            collect_style(&run.style, colors);
                        }
                    }
                    InlineNode::EmbeddedMath { .. } => {}
                }
            }
        }
    }
    let mut colors = Vec::new();
    for region in worksheet.evaluation_order() {
        if let RegionKind::RichText(document) = &region.kind {
            collect_document(document, &mut colors);
        }
    }
    for items in [
        &worksheet.header_footer.header,
        &worksheet.header_footer.footer,
        &worksheet.header_footer.first_page_header,
        &worksheet.header_footer.first_page_footer,
    ] {
        for item in items {
            if let HeaderFooterContent::RichText(rich) = &item.content {
                for run in &rich.runs {
                    collect_style(&run.style, &mut colors);
                }
            }
        }
    }
    colors
}

fn parse_hex_rgb(value: &str) -> Option<(u8, u8, u8)> {
    let hex = value.trim().strip_prefix('#')?;
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some((r, g, b))
        }
        6 => Some((
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
        )),
        8 => Some((
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
            u8::from_str_radix(&hex[6..8], 16).ok()?,
        )),
        _ => None,
    }
}

fn rtf_color_index(value: Option<&str>, colors: &[(u8, u8, u8)]) -> usize {
    let Some(rgb) = value.and_then(parse_hex_rgb) else {
        return 1;
    };
    if rgb == (0, 0, 0) {
        return 1;
    }
    colors
        .iter()
        .position(|existing| *existing == rgb)
        .map(|index| index + 2)
        .unwrap_or(1)
}

fn rtf_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in NameLabel::strip_all(text).chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\par "),
            '\r' => {}
            '\t' => out.push_str("\\tab "),
            ch if (ch as u32) < 128 => out.push(ch),
            ch => {
                let mut units = [0u16; 2];
                for unit in ch.encode_utf16(&mut units) {
                    let signed = *unit as i16;
                    let _ = write!(out, "\\u{signed}?");
                }
            }
        }
    }
    out
}

/// The tag of a block if links lead to it: of several blocks with the same tag
/// only the first counts.
fn link_target_tag<'a>(worksheet: &Worksheet, region: &'a Region) -> Option<&'a str> {
    let tag = region.tag.as_deref()?;
    let first = worksheet.block_with_tag(tag)?;
    (first.id == region.id).then_some(tag)
}

/// Bookmark for a tag in a word processor, where names are at most 40 letters,
/// digits and underscores.
fn rtf_bookmark(tag: &str) -> String {
    let readable: String = tag
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(24)
        .collect();
    // FNV-1a, so that shortened or replaced names stay different.
    let hash = tag.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    format!("tag_{readable}_{hash:08x}")
}

fn render_region_rtf(
    worksheet: &Worksheet,
    region: &Region,
    evaluation: &Evaluation,
    options: &FormatOptions,
    colors: &[(u8, u8, u8)],
    out: &mut String,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    if let Some(tag) = link_target_tag(worksheet, region) {
        let name = rtf_bookmark(tag);
        let _ = writeln!(out, "{{\\*\\bkmkstart {name}}}{{\\*\\bkmkend {name}}}");
    }
    match &region.kind {
        RegionKind::Math(statement) => {
            let text = statement_with_results(
                statement,
                region.display_unit.as_deref(),
                region.id,
                evaluation,
                options,
            );
            let _ = writeln!(out, "\\pard\\plain\\f0\\fs22 {}\\par", rtf_escape(&text));
        }
        RegionKind::Text(text) => {
            for line in text.split('\n') {
                let _ = writeln!(out, "\\pard\\plain\\f0\\fs22 {}\\par", rtf_escape(line));
            }
        }
        RegionKind::RichText(document) => {
            render_rich_text_rtf(document, evaluation, options, colors, out);
        }
        RegionKind::Plot(plot) => {
            let title = if plot.plot.title.trim().is_empty() {
                match plot.kind() {
                    mathcrab_plot::PlotKind::Xy => "XY plot".to_string(),
                    mathcrab_plot::PlotKind::Polar => "Polar plot".to_string(),
                    mathcrab_plot::PlotKind::Contour => "Contour plot".to_string(),
                    mathcrab_plot::PlotKind::Plot3D => "3D plot".to_string(),
                }
            } else {
                plot.plot.title.clone()
            };
            let _ = writeln!(
                out,
                "\\pard\\plain\\f0\\b\\fs22 {}\\b0\\par",
                rtf_escape(&title)
            );
            for trace in &plot.plot.traces {
                let label = trace.name.clone().unwrap_or_default();
                let expression = match plot.kind() {
                    mathcrab_plot::PlotKind::Xy => trace
                        .y_expr
                        .clone()
                        .or_else(|| trace.x_expr.clone())
                        .unwrap_or_default(),
                    mathcrab_plot::PlotKind::Polar => trace
                        .r_expr
                        .clone()
                        .unwrap_or_else(|| trace.theta_expr.clone().unwrap_or_default()),
                    mathcrab_plot::PlotKind::Contour | mathcrab_plot::PlotKind::Plot3D => {
                        trace.data_expr.clone().unwrap_or_default()
                    }
                };
                let _ = writeln!(
                    out,
                    "\\pard\\plain\\f0\\fs20 {}\\par",
                    rtf_escape(&format!("{label}: {expression}"))
                );
            }
            if let Some(size) = worksheet.region_size(region.id) {
                let _ = writeln!(
                    out,
                    "\\pard\\plain\\f0\\fs16 {}\\par",
                    rtf_escape(&format!("[Plot {:.0}x{:.0} pt]", size.width, size.height))
                );
            }
        }
        RegionKind::Area(area) => {
            let _ = writeln!(out, "\\pard\\plain\\f0\\b Area\\b0\\par");
            render_area_children_rtf(worksheet, area, evaluation, options, colors, out, depth + 1);
        }
        RegionKind::SolveBlock(block) => {
            let _ = writeln!(out, "\\pard\\plain\\f0\\b Solve block\\b0\\par");
            for child in &block.children {
                let role = match child.role {
                    SolveBlockRole::Guess => "Guess",
                    SolveBlockRole::Constraint => "Constraint",
                    SolveBlockRole::Solver => "Solver",
                };
                let _ = writeln!(out, "\\pard\\plain\\f0\\i {}\\i0\\par", role);
                render_region_rtf(
                    worksheet,
                    &child.region,
                    evaluation,
                    options,
                    colors,
                    out,
                    depth + 1,
                );
            }
        }
        RegionKind::Image(image) => {
            let _ = writeln!(
                out,
                "\\pard\\plain\\f0\\fs18 {}\\par",
                rtf_escape(&format!(
                    "[Image {:.0}x{:.0} pt]",
                    image.display_width, image.display_height
                ))
            );
        }
        RegionKind::Table(table) => {
            let header = table
                .columns
                .iter()
                .map(|column| match &column.unit {
                    Some(unit) => format!("{} ({unit})", column.name),
                    None => column.name.clone(),
                })
                .collect::<Vec<_>>()
                .join("\\tab ");
            let _ = writeln!(
                out,
                "\\pard\\plain\\f0\\b {}\\b0\\par",
                rtf_escape(&header.replace("\\tab ", "\t"))
            );
            for row in &table.rows {
                let line = row
                    .iter()
                    .map(|value| format_number(*value))
                    .collect::<Vec<_>>()
                    .join("\t");
                let _ = writeln!(out, "\\pard\\plain\\f0\\fs20 {}\\par", rtf_escape(&line));
            }
        }
        RegionKind::Include(include) => {
            let _ = writeln!(
                out,
                "\\pard\\plain\\f0\\fs20 {}\\par",
                rtf_escape(&format!("[Included worksheet: {}]", include.path))
            );
        }
        RegionKind::Control(control) => {
            let label = if control.label.trim().is_empty() {
                control.variable.as_str()
            } else {
                control.label.as_str()
            };
            let _ = writeln!(
                out,
                "\\pard\\plain\\f0\\fs20 {}\\par",
                rtf_escape(&format!("{}: {}", label, control.value_readout()))
            );
        }
    }
}

fn render_area_children_rtf(
    worksheet: &Worksheet,
    area: &Area,
    evaluation: &Evaluation,
    options: &FormatOptions,
    colors: &[(u8, u8, u8)],
    out: &mut String,
    depth: usize,
) {
    for child in &area.children {
        render_region_rtf(worksheet, child, evaluation, options, colors, out, depth);
    }
}

fn render_rich_text_rtf(
    document: &RichTextDocument,
    evaluation: &Evaluation,
    options: &FormatOptions,
    colors: &[(u8, u8, u8)],
    out: &mut String,
) {
    let mut numbered_counter = 0usize;
    let shading = match rtf_color_index(document.background.as_deref(), colors) {
        index if document.background.is_some() && index > 1 => format!("\\cbpat{index}"),
        _ => String::new(),
    };
    for paragraph in &document.paragraphs {
        render_paragraph_rtf(
            paragraph,
            &shading,
            evaluation,
            options,
            colors,
            out,
            &mut numbered_counter,
        );
    }
}

fn render_paragraph_rtf(
    paragraph: &Paragraph,
    shading: &str,
    _evaluation: &Evaluation,
    _options: &FormatOptions,
    colors: &[(u8, u8, u8)],
    out: &mut String,
    numbered_counter: &mut usize,
) {
    let align = match paragraph.style.alignment {
        TextAlignment::Left => "\\ql",
        TextAlignment::Center => "\\qc",
        TextAlignment::Right => "\\qr",
        TextAlignment::Justify => "\\qj",
    };
    let look = crate::TextStyle::built_in(paragraph.style.style_name);
    let size = look.format.font_size.map_or(22.0, |size| size * 2.0);
    let indent = u32::from(paragraph.style.indent_level) * 360
        + (paragraph.style.left_indent_pt.max(0.0) * 20.0).round() as u32;
    let _ = write!(
        out,
        "\\pard\\plain\\f0{align}\\fs{size}\\li{indent}{shading} "
    );
    match paragraph.style.list_kind {
        ListKind::Bullet => out.push_str("\\bullet  "),
        ListKind::Numbered => {
            *numbered_counter += 1;
            let _ = write!(out, "{}. ", *numbered_counter);
        }
        ListKind::None => *numbered_counter = 0,
    }
    for inline in &paragraph.inlines {
        match inline {
            InlineNode::Run { text, style } => {
                out.push_str(&rtf_run(text, &completed(style, &look), colors));
            }
            InlineNode::Hyperlink { url, runs } => {
                out.push_str("{\\field{\\*\\fldinst HYPERLINK ");
                if let LinkTarget::Tag(tag) = LinkTarget::parse(url) {
                    let _ = write!(out, "\\\\l \"{}", rtf_bookmark(&tag));
                } else {
                    out.push('"');
                    out.push_str(&rtf_escape(url));
                }
                out.push_str("\"}{\\fldrslt ");
                for run in runs {
                    out.push_str(&rtf_run(&run.text, &completed(&run.style, &look), colors));
                }
                out.push_str("}}");
            }
            InlineNode::EmbeddedMath { statement, .. } => {
                out.push_str(&rtf_escape(&mathml_plain_fallback(statement)));
            }
        }
    }
    out.push_str("\\par\n");
}

fn rtf_run(text: &str, style: &TextRunStyle, colors: &[(u8, u8, u8)]) -> String {
    let mut segments: Vec<String> = Vec::new();
    let mut control = String::new();
    if let Some(family) = &style.font_family {
        if family.to_ascii_lowercase().contains("courier")
            || family.to_ascii_lowercase().contains("consolas")
        {
            control.push_str("\\f1");
        } else {
            control.push_str("\\f0");
        }
    }
    if let Some(size) = style.font_size {
        let half_points = (size * 2.0).round().clamp(2.0, 400.0) as u32;
        let _ = write!(control, "\\fs{half_points}");
    }
    if style.bold {
        control.push_str("\\b");
    }
    if style.italic {
        control.push_str("\\i");
    }
    if style.underline {
        control.push_str("\\ul");
    }
    if style.strikethrough {
        control.push_str("\\strike");
    }
    match style.script {
        crate::TextScript::Normal => {}
        crate::TextScript::Subscript => control.push_str("\\sub"),
        crate::TextScript::Superscript => control.push_str("\\super"),
    }
    if let Some(color) = &style.color {
        let index = rtf_color_index(Some(color), colors);
        if index > 1 {
            let _ = write!(control, "\\cf{index}");
        }
    }
    if let Some(highlight) = &style.highlight {
        let index = rtf_color_index(Some(highlight), colors);
        if index > 1 {
            let _ = write!(control, "\\highlight{index}");
        }
    }
    if control.is_empty() {
        rtf_escape(text)
    } else {
        segments.push(format!("{{{control} {}}}", rtf_escape(text)));
        segments.concat()
    }
}

/// Linear text of a statement followed by its symbolic and numeric results.
fn statement_with_results(
    statement: &Statement,
    unit: Option<&str>,
    id: u64,
    evaluation: &Evaluation,
    options: &FormatOptions,
) -> String {
    let mut text = statement_linear(statement);
    match evaluation.symbolic.get(&id) {
        Some(Ok(result)) => {
            let arrow = if needs_result_arrow(statement) {
                " →"
            } else {
                ""
            };
            let _ = write!(text, "{arrow} {result}");
        }
        Some(Err(error)) => {
            let _ = write!(text, " (error: {error})");
            return text;
        }
        None => {}
    }
    if statement.shows_value() {
        match evaluation.results.get(&id) {
            Some(Ok(value)) => {
                let _ = write!(text, " = {}", result_text(statement, unit, value, options));
            }
            Some(Err(error)) => {
                let _ = write!(text, " (error: {error})");
            }
            None => {}
        }
    }
    text
}

/// `expr → keyword(arguments) -> keyword` in linear text.
fn symbolic_linear(expr: &Expr, keywords: &[SymbolicKeyword]) -> String {
    let mut out = format!("{} →", expr_linear(expr));
    for (index, keyword) in keywords.iter().enumerate() {
        out.push_str(if index == 0 { " " } else { " -> " });
        out.push_str(&keyword.name);
        if !keyword.arguments.is_empty() {
            let arguments: Vec<String> = keyword.arguments.iter().map(expr_linear).collect();
            let _ = write!(out, "({})", arguments.join(", "));
        }
    }
    out
}

fn statement_linear(statement: &Statement) -> String {
    match statement {
        Statement::Define { name, expr } => format!("{name} := {}", expr_linear(expr)),
        Statement::GlobalDefine { name, expr } => format!("{name} ≡ {}", expr_linear(expr)),
        Statement::DefineElements { target, expr } => {
            format!("{} := {}", expr_linear(target), expr_linear(expr))
        }
        Statement::DefineDestructure { target, expr } => {
            format!("{} := {}", expr_linear(target), expr_linear(expr))
        }
        Statement::GlobalDefineDestructure { target, expr } => {
            format!("{} ≡ {}", expr_linear(target), expr_linear(expr))
        }
        Statement::DefineFunction { name, params, body } => {
            format!("{name}({}) := {}", params.join(", "), expr_linear(body))
        }
        Statement::SymbolicEval { expr, keywords, .. } => symbolic_linear(expr, keywords),
        Statement::SymbolicChain { base, symbolic, .. } => {
            let head = match &**base {
                Statement::Define { name, .. } => format!("{name} := "),
                Statement::GlobalDefine { name, .. } => format!("{name} ≡ "),
                Statement::DefineElements { target, .. } => format!("{} := ", expr_linear(target)),
                Statement::DefineDestructure { target, .. } => {
                    format!("{} := ", expr_linear(target))
                }
                Statement::GlobalDefineDestructure { target, .. } => {
                    format!("{} ≡ ", expr_linear(target))
                }
                Statement::DefineFunction { name, params, .. } => {
                    format!("{name}({}) := ", params.join(", "))
                }
                _ => String::new(),
            };
            head + &symbolic_linear(base.expr(), &symbolic.keywords)
        }
        Statement::ShownDefinition { base, .. } => statement_linear(base),
        Statement::Evaluate(expr) => expr_linear(expr),
    }
}

fn mathml_plain_fallback(statement: &Statement) -> String {
    statement_linear(statement)
}

fn linear_precedence(expr: &Expr) -> u8 {
    match expr {
        Expr::Binary { op, .. } => match op {
            BinOp::Pow => 3,
            BinOp::Mul | BinOp::Div => 2,
            BinOp::Add | BinOp::Sub => 1,
        },
        Expr::Neg(_) | Expr::Not(_) => 3,
        Expr::Compare { .. } | Expr::Logical { .. } | Expr::Range { .. } | Expr::Program(_) => 0,
        _ => 4,
    }
}

fn expr_linear(expr: &Expr) -> String {
    match expr {
        Expr::Number(value) => format_number(*value),
        Expr::Bool(value) => if *value { "true" } else { "false" }.to_string(),
        Expr::String(text) => format!("{text:?}"),
        Expr::AffineQuantity { value, unit } => format!("{} {unit}", format_number(*value)),
        Expr::Ident(name) => literal_identifier_text(name).into_owned(),
        Expr::Neg(inner) => format!("-({})", expr_linear(inner)),
        Expr::Not(inner) => format!("!({})", expr_linear(inner)),
        Expr::Call { name, args } => match (name.as_str(), args.len()) {
            ("factorial", 1) => format!("({})!", expr_linear(&args[0])),
            ("percent", 1) => format!("({})%", expr_linear(&args[0])),
            ("conjugate", 1) => format!("conj({})", expr_linear(&args[0])),
            ("transpose", 1) => format!("({})^T", expr_linear(&args[0])),
            ("det", 1) => format!("det({})", expr_linear(&args[0])),
            ("vector_sum", 1) => format!("sum({})", expr_linear(&args[0])),
            ("vectorize", 1) => format!("vectorize({})", expr_linear(&args[0])),
            ("polar", 2) => format!("({}) ∠ ({})", expr_linear(&args[0]), expr_linear(&args[1])),
            ("cross", 2) => format!("({}) × ({})", expr_linear(&args[0]), expr_linear(&args[1])),
            ("inverse", 1) => format!("({})^-1", expr_linear(&args[0])),
            ("xor", 2) => format!("({}) ⊕ ({})", expr_linear(&args[0]), expr_linear(&args[1])),
            ("element_of", 2) => {
                format!("({}) ∈ ({})", expr_linear(&args[0]), expr_linear(&args[1]))
            }
            _ => format!(
                "{name}({})",
                args.iter().map(expr_linear).collect::<Vec<_>>().join(", ")
            ),
        },
        Expr::Binary { op, lhs, rhs } => {
            let precedence = linear_precedence(lhs);
            let left = |min: u8| {
                if precedence < min {
                    format!("({})", expr_linear(lhs))
                } else {
                    expr_linear(lhs)
                }
            };
            let right_precedence = linear_precedence(rhs);
            let right = |min: u8, wrap_neg: bool| {
                let needs =
                    right_precedence < min || (wrap_neg && matches!(rhs.as_ref(), Expr::Neg(_)));
                if needs {
                    format!("({})", expr_linear(rhs))
                } else {
                    expr_linear(rhs)
                }
            };
            match op {
                BinOp::Add => format!("{} + {}", left(1), right(1, false)),
                BinOp::Sub => format!("{} - {}", left(1), right(2, true)),
                BinOp::Mul => format!(
                    "{} * {}",
                    left(2),
                    if matches!(
                        rhs.as_ref(),
                        Expr::Neg(_) | Expr::Binary { op: BinOp::Div, .. }
                    ) {
                        format!("({})", expr_linear(rhs))
                    } else {
                        right(2, false)
                    }
                ),
                BinOp::Div => format!("{} / {}", left(2), right(3, true)),
                BinOp::Pow => {
                    let base = if linear_precedence(lhs) < 4 {
                        format!("({})", expr_linear(lhs))
                    } else {
                        expr_linear(lhs)
                    };
                    let exponent = match rhs.as_ref() {
                        Expr::Binary { op: BinOp::Pow, .. } => expr_linear(rhs),
                        other if linear_precedence(other) < 4 => {
                            format!("({})", expr_linear(other))
                        }
                        other => expr_linear(other),
                    };
                    format!("{base} ^ {exponent}")
                }
            }
        }
        Expr::Compare { op, lhs, rhs } => {
            let symbol = match op {
                CompareOp::Eq => "=",
                CompareOp::Ne => "≠",
                CompareOp::Lt => "<",
                CompareOp::Le => "≤",
                CompareOp::Gt => ">",
                CompareOp::Ge => "≥",
            };
            format!("{} {symbol} {}", expr_linear(lhs), expr_linear(rhs))
        }
        Expr::Logical { op, lhs, rhs } => {
            let symbol = match op {
                LogicalOp::And => "&&",
                LogicalOp::Or => "||",
            };
            format!("{} {symbol} {}", expr_linear(lhs), expr_linear(rhs))
        }
        Expr::Vector(items) => format!(
            "[{}]",
            items.iter().map(expr_linear).collect::<Vec<_>>().join(", ")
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
                        out.push_str(&expr_linear(cell));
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
                expr_linear(start),
                expr_linear(next),
                expr_linear(end)
            ),
            None => format!("{} .. {}", expr_linear(start), expr_linear(end)),
        },
        Expr::Index { target, indices } => format!(
            "{}[{}]",
            expr_linear(target),
            indices
                .iter()
                .map(expr_linear)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::Derivative { var, order, body } => match order {
            Some(order) => format!("diff({}, {var}, {})", expr_linear(body), expr_linear(order)),
            None => format!("diff({}, {var})", expr_linear(body)),
        },
        Expr::PartialDerivative { var, order, body } => match order {
            Some(order) => format!(
                "pdiff({}, {var}, {})",
                expr_linear(body),
                expr_linear(order)
            ),
            None => format!("pdiff({}, {var})", expr_linear(body)),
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
                expr_linear(body),
                expr_linear(lower),
                expr_linear(upper)
            )
        }
        Expr::Summation { var, bounds, body } => match bounds {
            IterationBounds::Bounds { lower, upper } => format!(
                "sum({}, {var}, {}, {})",
                expr_linear(body),
                expr_linear(lower),
                expr_linear(upper)
            ),
            IterationBounds::Range(range) => {
                format!(
                    "sum({}, {var} in {})",
                    expr_linear(body),
                    expr_linear(range)
                )
            }
        },
        Expr::Product { var, bounds, body } => match bounds {
            IterationBounds::Bounds { lower, upper } => format!(
                "prod({}, {var}, {}, {})",
                expr_linear(body),
                expr_linear(lower),
                expr_linear(upper)
            ),
            IterationBounds::Range(range) => {
                format!(
                    "prod({}, {var} in {})",
                    expr_linear(body),
                    expr_linear(range)
                )
            }
        },
        Expr::Gradient { vars, body } => {
            format!("grad({}, {})", expr_linear(body), vars.join(", "))
        }
        Expr::Limit {
            var,
            target,
            direction,
            body,
        } => {
            let side = match direction {
                LimitDirection::TwoSided => "",
                LimitDirection::Left => ", left",
                LimitDirection::Right => ", right",
            };
            format!(
                "lim({}, {var}, {}{side})",
                expr_linear(body),
                expr_linear(target)
            )
        }
        Expr::Program(steps) => steps
            .iter()
            .map(program_step_linear)
            .collect::<Vec<_>>()
            .join("; "),
    }
}

fn program_step_linear(step: &ProgramStep) -> String {
    match step {
        ProgramStep::LocalAssign { target, expr } => {
            format!("{} := {}", expr_linear(target), expr_linear(expr))
        }
        ProgramStep::LocalDestructure { target, expr } => {
            format!("{} ← {}", expr_linear(target), expr_linear(expr))
        }
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            let mut out = format!(
                "if {} ({})",
                expr_linear(condition),
                then_body
                    .iter()
                    .map(program_step_linear)
                    .collect::<Vec<_>>()
                    .join("; ")
            );
            for branch in branches {
                let label = match branch.kind {
                    ConditionalBranchKind::ElseIf => "elseif",
                    ConditionalBranchKind::AlsoIf => "alsoif",
                };
                out.push_str(&format!(
                    " {label} {} ({})",
                    expr_linear(&branch.condition),
                    branch
                        .body
                        .iter()
                        .map(program_step_linear)
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
            if let Some(else_body) = else_body {
                out.push_str(&format!(
                    " else ({})",
                    else_body
                        .iter()
                        .map(program_step_linear)
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
            out
        }
        ProgramStep::For {
            var,
            iterable,
            body,
        } => format!(
            "for {var} in {} ({})",
            expr_linear(iterable),
            body.iter()
                .map(program_step_linear)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        ProgramStep::While { condition, body } => format!(
            "while {} ({})",
            expr_linear(condition),
            body.iter()
                .map(program_step_linear)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        ProgramStep::Try { body, on_error } => format!(
            "try ({}) on error ({})",
            body.iter()
                .map(program_step_linear)
                .collect::<Vec<_>>()
                .join("; "),
            on_error
                .iter()
                .map(program_step_linear)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        ProgramStep::Break => "break".to_string(),
        ProgramStep::Continue => "continue".to_string(),
        ProgramStep::Return(expr) => format!("return {}", expr_linear(expr)),
        ProgramStep::Expr(expr) => expr_linear(expr),
    }
}

const HTML_CSS: &str = r#"
:root { color-scheme: light; }
body { margin: 0; padding: 24px; background: #e9edf2; color: #111; font-family: Helvetica, Arial, sans-serif; }
.page { position: relative; box-sizing: border-box; margin: 0 auto 24px; background: #fff; box-shadow: 0 1px 8px rgba(0,0,0,.18); overflow: hidden; page-break-after: always; }
.page-header { position: absolute; top: 12pt; left: 24pt; right: 24pt; font-size: 10pt; color: #333; border-bottom: 0.5pt solid #bbb; padding-bottom: 3pt; }
.page-footer { position: absolute; bottom: 12pt; left: 24pt; right: 24pt; font-size: 10pt; color: #333; border-top: 0.5pt solid #bbb; padding-top: 3pt; }
.hf-band { position: absolute; left: 0; right: 0; overflow: hidden; font-size: 9pt; line-height: 1.2; }
.hf-item { position: absolute; white-space: pre; }
.hf-item img { display: block; }
.hf-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; column-gap: 4pt; align-items: baseline; }
.hf-row-centered { grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr); }
.hf-row > * { grid-row: 1; }
.hf-left { grid-column: 1; }
.hf-center { grid-column: 2; }
.hf-right { grid-column: -2; }
.region { position: absolute; box-sizing: border-box; padding: 2pt; }
.region.contained { position: static; display: block; padding: 2pt 0; }
.math-region { font-size: 12pt; }
.plain-text { margin: 0; font-family: Helvetica, Arial, sans-serif; font-size: 12pt; white-space: pre-wrap; }
.rich-text p { margin: 0 0 0.35em; white-space: pre-wrap; }
.result { color: #1a5fb4; }
.result.error { color: #b00020; }
.inline-result { color: #1a5fb4; font-size: 0.85em; }
.plot-region { overflow: visible; }
.plot-svg { display: block; background: #fff; }
.plot-error { color: #b00020; font-size: 10pt; }
.region-image { display: block; max-width: 100%; }
.input-table { border-collapse: collapse; font-size: 11pt; }
.input-table th, .input-table td { border: 0.5pt solid #999; padding: 2pt 6pt; text-align: right; }
.input-table th { background: #f3f5f8; font-weight: 600; text-align: center; }
.area-region { border: 0.75pt solid #9aa7b8; background: #f8fafc; min-width: 240pt; }
.area-region > summary { cursor: pointer; font-weight: 600; padding: 2pt 4pt; background: #eaf0f7; }
.solve-block { border: 0.75pt dashed #9aa7b8; padding: 4pt; }
.container-label { font-size: 10pt; font-weight: 600; color: #445; margin-bottom: 2pt; }
.solve-role { font-size: 9pt; color: #556; margin-right: 6pt; }
.include-region { font-size: 10pt; color: #445; border-left: 2pt solid #9aa7b8; padding-left: 4pt; }
.control-region { font-size: 10pt; border: 0.5pt solid #9aa7b8; background: #f8fafc; padding: 2pt 4pt; }
.control-label { font-weight: 600; }
.control-value { color: #1a5fb4; }
math { font-family: "Cambria Math", "STIX Two Math", "Latin Modern Math", serif; }
a { color: #1a5fb4; }
@media print {
  body { background: #fff; padding: 0; }
  .page { margin: 0; box-shadow: none; }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_point_output_matches_the_standard_formatter() {
        let mut values = vec![
            0.0,
            -0.0,
            0.005,
            0.015,
            1.005,
            2.675,
            0.125,
            0.375,
            -0.001,
            -0.004_999,
            9.995,
            99.999,
            9_999_999.994,
            1e7,
            1e300,
            -123_456.785,
            f64::INFINITY,
            f64::NAN,
        ];
        // Eighths and thousandths cover exact and near ties.
        values.extend((-4000..4000).map(|step| f64::from(step) / 8.0));
        values.extend((-20_000..20_000).map(|step| f64::from(step) / 1000.0));
        values.extend((1..20_000).map(|step| (f64::from(step) * 0.7).sin() * 612.0));
        for value in values {
            let mut out = String::new();
            push_fixed2(value, &mut out);
            assert_eq!(out, format!("{value:.2}"));
        }
    }
}
