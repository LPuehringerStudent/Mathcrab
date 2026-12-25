//! Pure vector PDF export for Mathcrab worksheets.
//!
//! The exporter reuses the same laid-out math draw operations and text
//! wrapping geometry as the screen painter ([`crate::render_bridge`],
//! [`crate::text_layout`]) and writes them through `krilla` as real PDF paths
//! and selectable text. Page dimensions come verbatim from
//! [`mathcrab_document::Page`] in points, so exported geometry matches the
//! on-screen page stack (minus view transforms, selection chrome, carets and
//! editing overlays).
//!
//! # Fonts
//!
//! Regular, italic and bold Liberation Sans TrueType faces are compiled into
//! the binary from `assets/fonts/` and embedded as subsets by `krilla`.
//! Liberation Sans is distributed under the SIL Open Font License 1.1; the
//! license notice is embedded in every exported PDF as an attachment and is
//! also available at `assets/fonts/LICENSE.txt`. No system font lookup happens
//! at export time, so output is deterministic on every machine and wasm build.
//! Characters missing from the bundled faces are drawn with the font's
//! `.notdef` glyph by `krilla` instead of panicking or aborting the export.
//!
//! # Bounds
//!
//! Export work is bounded by [`MAX_EXPORT_PAGES`], [`MAX_EXPORT_REGIONS`],
//! [`MAX_EXPORT_DRAW_OPS`] and [`MAX_EXPORT_TEXT_BYTES`]. Exceeding a limit
//! returns an [`ExportError`] before an unbounded list is materialized; the
//! target path is only written atomically after the complete PDF is built in
//! memory, so failures never leave a truncated or corrupt file.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::Path;

use krilla::Data as PdfData;
use krilla::Document as PdfDocument;
use krilla::action::{Action, LinkAction};
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::color::rgb;
use krilla::destination::{Destination, XyzDestination};
use krilla::embed::{AssociationKind, EmbeddedFile, MimeType};
use krilla::error::KrillaError;
use krilla::geom::Transform as PdfTransform;
use krilla::geom::{Path as PdfPath, PathBuilder, Point as PdfPoint, Rect as PdfRect};
use krilla::image::Image as PdfImage;
use krilla::metadata::{DateTime, Metadata};
use krilla::num::NormalizedF32;
use krilla::page::{Page as PdfPage, PageSettings};
use krilla::paint::{Fill, FillRule, LineCap, LineJoin, Stroke, StrokeDash};
use krilla::surface::Surface;
use mathcrab_core::NameLabel;
use mathcrab_document::{ControlRegion, HeaderFooterSet, LinkTarget, Page, Worksheet};
use mathcrab_plot::{
    Color as PlotColor, LineStyle as PlotLineStyle, PlotDrawOp, SymbolKind as PlotSymbolKind,
    SymbolShape, TextAnchor as PlotTextAnchor, measure_text as measure_plot_text,
};
use mathcrab_render::{
    Baseline, Height, LayoutOptions, LayoutStyle, Metrics, TextShaper, TextStyle, Width,
    layout_statement_with_options,
};

use crate::control_layout::{CONTROL_TEXT_SIZE, ControlInk, ControlShape, FIELD_PAD};
use crate::domain::Size as DisplaySize;

pub use mathcrab_document::export::{
    ExportContext, worksheet_to_html, worksheet_to_html_with_context, worksheet_to_rtf,
    worksheet_to_rtf_with_context,
};

/// Render a worksheet as a self-contained HTML document.
pub fn export_worksheet_html(worksheet: &Worksheet) -> String {
    worksheet_to_html(worksheet)
}

/// Render a worksheet as an RTF 1 document.
pub fn export_worksheet_rtf(worksheet: &Worksheet) -> String {
    worksheet_to_rtf(worksheet)
}

use crate::document_colors::{DocColor, DocumentColors};
use crate::document_io::write_bytes_atomic;
use crate::page_setup::{Margins, PageSetup};
use crate::pdf_fonts::PdfFonts;
use crate::plot_fields::PlotFieldBox;

use crate::document_regions::{DocumentRegionDisplay, DocumentRegionKind};
use crate::domain::{
    EvalOutcome, REGION_PADDING, RegionDisplay, RegionDisplayKind, TEXT_FONT_SIZE,
    TEXT_LINE_HEIGHT, math_lines_for,
};
use crate::formatting::{embedded_result_layout, formatted_result_layout, layout_equals_result};
use crate::icons::{GRID, Icon, STROKE, Shape};
use crate::math_look::MathLook;
use crate::page_presentation::HeaderFooterCellContent;
use crate::render_bridge::{DrawOp, Point, Rect, layout_to_draw_ops, math_layout_to_draw_ops};
use crate::rich_text_editor::{
    EMBEDDED_MATH_PAD_X, EMBEDDED_MATH_RESULT_GAP, EmbeddedMathMetrics, RichTextLayoutOptions,
    RichTextSegmentKind, layout_rich_text, parse_html_color, readable_ink,
};
use crate::session::EditorSession;
use crate::system_fonts::{FaceMetrics, SYNTHETIC_BOLD_EM, SYNTHETIC_ITALIC_SHEAR};
use crate::text_layout::TextGeometry;

/// Regular Liberation Sans face bundled for deterministic PDF text output.
pub const FONT_REGULAR_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Regular.ttf");

/// Italic Liberation Sans face bundled for math identifiers.
pub const FONT_ITALIC_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Italic.ttf");

/// Bold Liberation Sans face bundled for bold runs and bold-italic fallback.
pub const FONT_BOLD_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Bold.ttf");

/// Regular Liberation Serif face used for authentic Mathcad math typography.
pub const MATH_FONT_REGULAR_BYTES: &[u8] =
    include_bytes!("../assets/fonts/LiberationSerif-Regular.ttf");

/// Italic Liberation Serif face used for math variables and bold-italic units.
pub const MATH_FONT_ITALIC_BYTES: &[u8] =
    include_bytes!("../assets/fonts/LiberationSerif-Italic.ttf");

/// Bold Liberation Serif face used for math keywords and labels.
pub const MATH_FONT_BOLD_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationSerif-Bold.ttf");

/// Bold-italic Liberation Serif face used for Mathcad bold-italic unit labels.
pub const MATH_FONT_BOLD_ITALIC_BYTES: &[u8] =
    include_bytes!("../assets/fonts/LiberationSerif-BoldItalic.ttf");

/// Noto Sans Math fallback face (SIL Open Font License 1.1) covering math
/// symbols absent from Liberation Serif (`∈`, `∇`, `⟨`, `⟩`, `ℝ`, `▯`).
pub const MATH_FALLBACK_BYTES: &[u8] = include_bytes!("../assets/fonts/NotoSansMath-Regular.ttf");

/// Vertical ascent ratio of the bundled Liberation Serif faces (hhea ascent /
/// units-per-em), shared by screen harfbuzz/fontdue shaper and PDF output.
pub const MATH_FONT_ASCENT_RATIO: f32 = 0.891;
/// Full line-height ratio of the bundled Liberation Serif faces.
pub const MATH_FONT_HEIGHT_RATIO: f32 = 1.15;

/// SIL Open Font License 1.1 notice for the bundled Liberation Sans and
/// Liberation Serif faces.
pub const FONT_LICENSE_TEXT: &str = include_str!("../assets/fonts/LICENSE.txt");

/// Font-metric shaper backed by the bundled Liberation Serif faces.
///
/// Used for deterministic PDF math layout and for the pure domain display
/// layout so committed math, active editing and PDF export share identical
/// glyph widths and baselines.
#[derive(Debug, Clone, Copy, Default)]
pub struct MathFontShaper;

struct BundledMathMetrics {
    regular: FaceMetrics<'static>,
    italic: FaceMetrics<'static>,
    bold: FaceMetrics<'static>,
    bold_italic: FaceMetrics<'static>,
    fallback: FaceMetrics<'static>,
}

fn bundled_math_metrics() -> &'static BundledMathMetrics {
    use std::sync::OnceLock;
    static METRICS: OnceLock<BundledMathMetrics> = OnceLock::new();
    METRICS.get_or_init(|| {
        let parse = |bytes| {
            FaceMetrics::parse(bytes)
                .expect("bundled math fonts parse")
                .with_ascii_table()
        };
        BundledMathMetrics {
            regular: parse(MATH_FONT_REGULAR_BYTES),
            italic: parse(MATH_FONT_ITALIC_BYTES),
            bold: parse(MATH_FONT_BOLD_BYTES),
            bold_italic: parse(MATH_FONT_BOLD_ITALIC_BYTES),
            fallback: parse(MATH_FALLBACK_BYTES),
        }
    })
}

impl TextShaper for MathFontShaper {
    fn measure(&self, text: &str, font_size: f32, style: TextStyle) -> Metrics {
        if !font_size.is_finite() || font_size <= 0.0 {
            return Metrics::ZERO;
        }
        let metrics = bundled_math_metrics();
        let face = match (style.bold, style.italic) {
            (true, true) => &metrics.bold_italic,
            (true, false) => &metrics.bold,
            (false, true) => &metrics.italic,
            (false, false) => &metrics.regular,
        };
        let mut width = 0.0_f32;
        for ch in text.chars() {
            let face = if face.has_glyph(ch) {
                face
            } else {
                &metrics.fallback
            };
            width += face.char_width(ch, font_size);
        }
        let width = width.max(0.0);
        let height = font_size * MATH_FONT_HEIGHT_RATIO;
        let baseline = (font_size * MATH_FONT_ASCENT_RATIO).clamp(0.0, height);
        Metrics::new(Width(width), Height(height), Baseline(baseline))
    }
}

/// Name used when the font license notice is embedded in exported PDFs.
pub const EMBEDDED_LICENSE_FILE_NAME: &str = "Mathcrab-Font-License-OFL-1.1.txt";

/// Maximum number of pages accepted by one export.
pub const MAX_EXPORT_PAGES: usize = 4096;

/// Maximum number of regions processed by one export.
pub const MAX_EXPORT_REGIONS: usize = 100_000;

/// Maximum number of vector/text draw operations emitted into one PDF.
pub const MAX_EXPORT_DRAW_OPS: usize = 2_000_000;

/// Maximum total UTF-8 text bytes emitted as PDF text runs in one export.
pub const MAX_EXPORT_TEXT_BYTES: usize = 16 * 1024 * 1024;

/// Maximum accepted page width or height in points.
pub const MAX_EXPORT_PAGE_DIMENSION_PT: f32 = 1_000_000.0;

/// Which document pages an export should include.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageSelection {
    /// Export every page of the worksheet in document order.
    #[default]
    AllPages,
    /// Export only the zero-based page index given here.
    SinglePage(usize),
}

impl PageSelection {
    /// Selection for a zero-based current page index.
    pub const fn current_page(page: usize) -> Self {
        Self::SinglePage(page)
    }
}

/// Summary of a completed PDF export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportReport {
    /// Number of pages written to the PDF.
    pub page_count: usize,
    /// Size of the complete PDF byte stream.
    pub bytes: usize,
}

/// Failure while building or writing a PDF export.
#[derive(Debug)]
pub enum ExportError {
    /// The worksheet has no pages to export.
    NoPages,
    /// A single-page selection refers to a page index outside the worksheet.
    PageOutOfRange {
        /// Requested zero-based page index.
        requested: usize,
        /// Number of pages available in the worksheet.
        available: usize,
    },
    /// A page has a non-finite, non-positive or oversized dimension.
    InvalidPage {
        /// Zero-based page index.
        page: usize,
        /// Invalid width in points.
        width: f32,
        /// Invalid height in points.
        height: f32,
    },
    /// The selected page count exceeds [`MAX_EXPORT_PAGES`].
    TooManyPages {
        /// Configured page limit.
        limit: usize,
    },
    /// The worksheet region count exceeds [`MAX_EXPORT_REGIONS`].
    TooManyRegions {
        /// Configured region limit.
        limit: usize,
    },
    /// Drawing the worksheet would exceed [`MAX_EXPORT_DRAW_OPS`].
    TooManyDrawOps {
        /// Configured operation limit.
        limit: usize,
    },
    /// Text content would exceed [`MAX_EXPORT_TEXT_BYTES`].
    TooMuchText {
        /// Configured text byte limit.
        limit: usize,
    },
    /// A bundled font face could not be parsed by `krilla`.
    FontUnavailable {
        /// Human-readable face name (`regular`, `italic` or `bold`).
        face: &'static str,
    },
    /// `krilla` failed while serializing the PDF document.
    Pdf(KrillaError),
    /// Writing the finished PDF bytes to the target path failed.
    Io(io::Error),
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPages => f.write_str("worksheet has no pages to export"),
            Self::PageOutOfRange {
                requested,
                available,
            } => write!(
                f,
                "page {} is out of range for a {}-page worksheet",
                requested + 1,
                available
            ),
            Self::InvalidPage {
                page,
                width,
                height,
            } => write!(
                f,
                "page {} has invalid dimensions {width} x {height} pt",
                page + 1
            ),
            Self::TooManyPages { limit } => {
                write!(f, "export exceeds the {limit}-page limit")
            }
            Self::TooManyRegions { limit } => {
                write!(f, "export exceeds the {limit}-region limit")
            }
            Self::TooManyDrawOps { limit } => {
                write!(f, "export exceeds the {limit}-draw-operation limit")
            }
            Self::TooMuchText { limit } => {
                write!(f, "export exceeds the {limit}-byte text limit")
            }
            Self::FontUnavailable { face } => {
                write!(f, "bundled {face} PDF font could not be loaded")
            }
            Self::Pdf(error) => write!(f, "PDF serialization failed: {error}"),
            Self::Io(error) => write!(f, "I/O error: {error}"),
        }
    }
}

impl std::error::Error for ExportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Pdf(error) => Some(error),
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<KrillaError> for ExportError {
    fn from(error: KrillaError) -> Self {
        Self::Pdf(error)
    }
}

impl From<io::Error> for ExportError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

struct PdfRichTextMeasurer<'a> {
    fonts: &'a PdfFonts,
}

impl crate::rich_text_editor::RichTextMeasurer for PdfRichTextMeasurer<'_> {
    fn measure_text(&self, text: &str, font: &crate::rich_text_editor::RunFont<'_>) -> f32 {
        let face = self.fonts.text_face(font.family, font.bold, font.italic);
        self.fonts
            .text_chunks(&face, text)
            .iter()
            .map(|chunk| chunk.width(font.size_pt))
            .sum()
    }

    /// Reserve exactly the box that `draw_rich_text_region` typesets, so the
    /// words after an equation follow it without a gap.
    fn measure_embedded_math(
        &self,
        statement: &mathcrab_core::Statement,
        result_text: Option<&str>,
        base_font_size: f32,
    ) -> EmbeddedMathMetrics {
        let style = LayoutStyle::new(base_font_size);
        let unit_pred = |name: &str| mathcrab_core::lookup_unit_info(name).is_some();
        let math = layout_statement_with_options(
            statement,
            &style,
            &MathFontShaper,
            LayoutOptions::with_unit_predicate(&unit_pred),
        );
        let result = result_text
            .filter(|text| !text.is_empty())
            .map(|text| embedded_result_layout(text, &style, &MathFontShaper));
        EmbeddedMathMetrics::around(&math, result.as_ref(), base_font_size)
    }
}

/// Running counters enforcing bounded work across the whole export.
#[derive(Debug, Default)]
struct ExportBudget {
    ops: usize,
    text_bytes: usize,
}

impl ExportBudget {
    fn record_op(&mut self) -> Result<(), ExportError> {
        if self.ops >= MAX_EXPORT_DRAW_OPS {
            return Err(ExportError::TooManyDrawOps {
                limit: MAX_EXPORT_DRAW_OPS,
            });
        }
        self.ops += 1;
        Ok(())
    }

    fn record_text(&mut self, text: &str) -> Result<(), ExportError> {
        let next = self.text_bytes.saturating_add(text.len());
        if next > MAX_EXPORT_TEXT_BYTES {
            return Err(ExportError::TooMuchText {
                limit: MAX_EXPORT_TEXT_BYTES,
            });
        }
        self.text_bytes = next;
        Ok(())
    }
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

fn valid_page_dimension(value: f32) -> bool {
    value.is_finite() && value > 0.0 && value <= MAX_EXPORT_PAGE_DIMENSION_PT
}

/// Resolve the selected zero-based page indices in deterministic order.
fn selected_page_indices(
    total_pages: usize,
    selection: PageSelection,
) -> Result<Vec<usize>, ExportError> {
    if total_pages == 0 {
        return Err(ExportError::NoPages);
    }
    match selection {
        PageSelection::AllPages => {
            if total_pages > MAX_EXPORT_PAGES {
                return Err(ExportError::TooManyPages {
                    limit: MAX_EXPORT_PAGES,
                });
            }
            Ok((0..total_pages).collect())
        }
        PageSelection::SinglePage(index) => {
            if index >= total_pages {
                return Err(ExportError::PageOutOfRange {
                    requested: index,
                    available: total_pages,
                });
            }
            Ok(vec![index])
        }
    }
}

/// Number of PDF pages a selection will produce for a worksheet with
/// `total_pages` pages, without building the PDF.
pub fn selected_page_count(
    total_pages: usize,
    selection: PageSelection,
) -> Result<usize, ExportError> {
    selected_page_indices(total_pages, selection).map(|pages| pages.len())
}

/// The shared document colours; exports never follow the application theme.
const COLORS: DocumentColors = DocumentColors::EXPORT;

/// Opacity of muted runs, matching Prime's 0.6-opacity matrix headings.
pub(crate) const MUTED_OPACITY: f32 = 0.6;

fn pdf_color(color: DocColor) -> rgb::Color {
    rgb::Color::new(color.r, color.g, color.b)
}

fn color_opacity(color: DocColor) -> NormalizedF32 {
    NormalizedF32::new(color.opacity()).unwrap_or(NormalizedF32::ONE)
}

fn color_fill(color: DocColor) -> Fill {
    Fill {
        paint: pdf_color(color).into(),
        opacity: color_opacity(color),
        rule: FillRule::NonZero,
    }
}

fn color_stroke(color: DocColor, width: f32) -> Stroke {
    Stroke {
        paint: pdf_color(color).into(),
        opacity: color_opacity(color),
        // Match the screen painter's minimum visible stroke width at 100%.
        width: finite_or_zero(width).max(0.5),
        line_cap: LineCap::Butt,
        line_join: LineJoin::Miter,
        ..Stroke::default()
    }
}

fn page_selected(selection: PageSelection, page: usize, total_pages: usize) -> bool {
    match selection {
        PageSelection::AllPages => page < total_pages,
        PageSelection::SinglePage(selected) => page == selected,
    }
}

fn fill_rect(surface: &mut Surface<'_>, rect: Rect, color: DocColor) {
    let x = finite_or_zero(rect.x);
    let y = finite_or_zero(rect.y);
    let width = finite_or_zero(rect.width);
    let height = finite_or_zero(rect.height);
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let mut builder = PathBuilder::new();
    builder.move_to(x, y);
    builder.line_to(x + width, y);
    builder.line_to(x + width, y + height);
    builder.line_to(x, y + height);
    builder.close();
    if let Some(path) = builder.finish() {
        surface.set_fill(Some(color_fill(color)));
        surface.set_stroke(None);
        surface.draw_path(&path);
    }
}

fn draw_line(surface: &mut Surface<'_>, from: Point, to: Point, width: f32, color: DocColor) {
    if from == to {
        return;
    }
    draw_polyline(surface, &[from, to], false, width, color);
}

fn draw_polyline(
    surface: &mut Surface<'_>,
    points: &[Point],
    closed: bool,
    width: f32,
    color: DocColor,
) {
    if points.len() < 2 {
        return;
    }
    let mut builder = PathBuilder::new();
    let first = points[0];
    builder.move_to(finite_or_zero(first.x), finite_or_zero(first.y));
    for point in &points[1..] {
        builder.line_to(finite_or_zero(point.x), finite_or_zero(point.y));
    }
    if closed {
        let last = points[points.len() - 1];
        if last != first {
            builder.line_to(finite_or_zero(first.x), finite_or_zero(first.y));
        }
        builder.close();
    }
    if let Some(path) = builder.finish() {
        surface.set_fill(None);
        surface.set_stroke(Some(color_stroke(color, width)));
        surface.draw_path(&path);
    }
}

struct TextRunSpec<'a> {
    x: f32,
    baseline: f32,
    text: &'a str,
    font_size: f32,
    italic: bool,
    bold: bool,
    muted: bool,
    rotation_deg: f32,
    /// Select the serif math face family instead of the sans text family.
    math: bool,
    color: DocColor,
}

fn draw_text_run(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    run: TextRunSpec<'_>,
    budget: &mut ExportBudget,
) -> Result<(), ExportError> {
    budget.record_op()?;
    if run.text.is_empty() {
        return Ok(());
    }
    budget.record_text(run.text)?;
    let font_size = finite_or_zero(run.font_size);
    if font_size <= 0.0 {
        return Ok(());
    }
    let color = if run.muted {
        run.color.faded(MUTED_OPACITY)
    } else {
        run.color
    };
    surface.set_fill(Some(color_fill(color)));
    surface.set_stroke(None);
    let face = if run.math {
        fonts.math(run.italic, run.bold)
    } else {
        fonts.sans(run.italic, run.bold)
    };
    let baseline = finite_or_zero(run.baseline);
    if run.math && run.rotation_deg.abs() <= 1.0e-6 {
        let fallback = fonts.math_fallback();
        let mut x = finite_or_zero(run.x);
        let mut rest = run.text;
        while let Some(first) = rest.chars().next() {
            let missing =
                |ch: char| !face.metrics().has_glyph(ch) && fallback.metrics().has_glyph(ch);
            let use_fallback = missing(first);
            let end = rest
                .find(|ch| missing(ch) != use_fallback)
                .unwrap_or(rest.len());
            let (chunk, tail) = rest.split_at(end);
            let face = if use_fallback { fallback } else { face };
            face.draw(surface, PdfPoint::from_xy(x, baseline), font_size, chunk);
            x += face.metrics().measure_width(chunk, font_size).max(0.0);
            rest = tail;
        }
        return Ok(());
    }
    if run.rotation_deg.abs() > 1.0e-6 {
        let width = if run.math {
            face.metrics().measure_width(run.text, font_size)
        } else {
            measure_plot_text(run.text, f64::from(font_size)).width as f32
        };
        let cx = finite_or_zero(run.x);
        surface.push_transform(&PdfTransform::from_translate(cx, baseline));
        surface.push_transform(&PdfTransform::from_rotate(run.rotation_deg));
        face.draw(
            surface,
            PdfPoint::from_xy(-width / 2.0, font_size * 0.3),
            font_size,
            run.text,
        );
        surface.pop();
        surface.pop();
    } else {
        face.draw(
            surface,
            PdfPoint::from_xy(finite_or_zero(run.x), baseline),
            font_size,
            run.text,
        );
    }
    Ok(())
}

fn draw_draw_op(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    op: &DrawOp,
    budget: &mut ExportBudget,
) -> Result<(), ExportError> {
    draw_math_op(surface, fonts, op, None, None, budget)
}

/// Draw one operation completely in `ink`, or in its usual colors, with the
/// font and emphasis of `look`.
fn draw_math_op(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    op: &DrawOp,
    look: Option<&MathLook>,
    ink: Option<DocColor>,
    budget: &mut ExportBudget,
) -> Result<(), ExportError> {
    let line_ink = ink.unwrap_or(COLORS.ink);
    match op {
        DrawOp::TextRun {
            origin,
            baseline,
            text,
            font_size,
            italic,
            bold,
            label,
            muted,
            rotation_deg,
            ..
        } => {
            let color = if ink.is_some() || *muted {
                line_ink
            } else if *label == Some(NameLabel::Constant) {
                COLORS.constant
            } else if *italic && *bold {
                COLORS.unit
            } else if matches!(text.as_str(), "π" | "∞" | "τ") {
                COLORS.constant
            } else {
                COLORS.ink
            };
            let own = TextStyle {
                italic: *italic,
                bold: *bold,
            };
            let style = look.map_or(own, |look| look.text_style(own));
            let family = look.and_then(|look| look.run_family(text, style));
            if let Some(family) = family
                && rotation_deg.abs() <= 1.0e-6
            {
                return draw_styled_pdf_text(
                    surface,
                    fonts,
                    StyledTextSpec {
                        x: origin.x,
                        baseline: *baseline,
                        text,
                        family: Some(family),
                        font_size: *font_size,
                        bold: style.bold,
                        italic: style.italic,
                        color: if *muted {
                            color.faded(MUTED_OPACITY)
                        } else {
                            color
                        },
                    },
                    budget,
                );
            }
            draw_text_run(
                surface,
                fonts,
                TextRunSpec {
                    x: origin.x,
                    baseline: *baseline,
                    text,
                    font_size: *font_size,
                    italic: style.italic,
                    bold: style.bold,
                    muted: *muted,
                    rotation_deg: *rotation_deg,
                    math: true,
                    color,
                },
                budget,
            )
        }
        DrawOp::Rule { rect } => {
            budget.record_op()?;
            fill_rect(surface, *rect, line_ink);
            Ok(())
        }
        DrawOp::Line { from, to, width } => {
            budget.record_op()?;
            draw_polyline(surface, &[*from, *to], false, *width, line_ink);
            Ok(())
        }
        DrawOp::Polyline {
            points,
            closed,
            width,
        } => {
            budget.record_op()?;
            draw_polyline(surface, points, *closed, *width, line_ink);
            Ok(())
        }
    }
}

/// Link annotation emitted after a page surface finishes.
struct ExportLink {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    url: String,
    alt: String,
}

/// Colour of a text run: its own, or `otherwise`.
fn text_run_color(style: &mathcrab_document::TextRunStyle, otherwise: DocColor) -> DocColor {
    let own = style.color.as_deref().and_then(parse_html_color);
    own.map_or(otherwise, |[r, g, b, a]| DocColor::rgba(r, g, b, a))
}

struct RichTextViewport<'a> {
    document: &'a mathcrab_document::RichTextDocument,
    outcomes: &'a std::collections::BTreeMap<u64, Option<EvalOutcome>>,
    wrap_width: f32,
    content_origin: Point,
    /// The whole region, which the background fills.
    block: Rect,
}

fn draw_rich_text_region(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    viewport: &RichTextViewport<'_>,
    budget: &mut ExportBudget,
    links: &mut Vec<ExportLink>,
) -> Result<(), ExportError> {
    let content_origin = viewport.content_origin;
    let background = viewport.document.background.as_deref();
    if let Some([r, g, b, a]) = background.and_then(parse_html_color)
        && a > 0
    {
        budget.record_op()?;
        fill_rect(surface, viewport.block, DocColor::rgba(r, g, b, a));
    }
    let automatic = |background: Option<&str>, otherwise: DocColor| {
        background
            .and_then(readable_ink)
            .map_or(otherwise, DocColor::from)
    };
    let block_ink = automatic(background, COLORS.ink);
    // Math keeps its own colors unless they would vanish on a dark block.
    let math_ink = (block_ink != COLORS.ink).then_some(block_ink);
    let mut embedded_results = std::collections::BTreeMap::new();
    for (id, outcome) in viewport.outcomes {
        if let Some(outcome) = outcome {
            embedded_results.insert(*id, outcome.embedded_text());
        }
    }
    let layout = layout_rich_text(
        viewport.document,
        viewport.wrap_width,
        TEXT_FONT_SIZE,
        &PdfRichTextMeasurer { fonts },
        &RichTextLayoutOptions {
            embedded_results,
            active_embedded: None,
            skip_caret_stops: true,
        },
    );
    // Mathcad anchors rich-text regions at the first line's baseline
    // (`RichTextBase.VerticalAlignmentOffset = -Baseline`), so the text block
    // shifts up by its first-line baseline instead of starting at the region top.
    let draw_origin = Point {
        x: content_origin.x,
        y: content_origin.y
            - REGION_PADDING
            - layout.lines.first().map_or(0.0, |line| line.baseline),
    };
    // On a dark block only the underline marks a link.
    let link_color = math_ink.unwrap_or(COLORS.link);
    for line in &layout.lines {
        let baseline = draw_origin.y + line.baseline;
        if let Some(marker) = &line.marker {
            draw_styled_pdf_text(
                surface,
                fonts,
                StyledTextSpec {
                    x: draw_origin.x + marker.x,
                    baseline,
                    text: &marker.text,
                    family: None,
                    font_size: TEXT_FONT_SIZE,
                    bold: true,
                    italic: false,
                    color: block_ink,
                },
                budget,
            )?;
        }
        for segment in &line.segments {
            match &segment.kind {
                RichTextSegmentKind::Text {
                    inline: _,
                    run: _,
                    text,
                    style,
                    url,
                } => {
                    if text.is_empty() {
                        continue;
                    }
                    let x = draw_origin.x + segment.x;
                    let segment_baseline = draw_origin.y + segment.baseline;
                    let visual_width = segment.visual_width();
                    // Background highlight rectangle.
                    if let Some(highlight) = style.highlight.as_deref()
                        && let Some([r, g, b, a]) = parse_html_color(highlight)
                        && a > 0
                    {
                        budget.record_op()?;
                        fill_rect(
                            surface,
                            Rect::new(
                                x,
                                segment_baseline - segment.font_size * 0.95,
                                visual_width,
                                segment.font_size * 1.25,
                            ),
                            DocColor::rgba(r, g, b, a),
                        );
                    }
                    let color = text_run_color(
                        style,
                        if url.is_some() {
                            link_color
                        } else {
                            automatic(style.highlight.as_deref(), block_ink)
                        },
                    );
                    for (chunk_dx, chunk) in segment.justified_chunks() {
                        draw_styled_pdf_text(
                            surface,
                            fonts,
                            StyledTextSpec {
                                x: x + chunk_dx,
                                baseline: segment_baseline,
                                text: chunk,
                                family: style.font_family.as_deref(),
                                font_size: segment.font_size,
                                bold: style.bold,
                                italic: style.italic,
                                color,
                            },
                            budget,
                        )?;
                    }
                    if style.underline || url.is_some() {
                        budget.record_op()?;
                        draw_line(
                            surface,
                            Point {
                                x,
                                y: segment_baseline + segment.font_size * 0.13,
                            },
                            Point {
                                x: x + visual_width,
                                y: segment_baseline + segment.font_size * 0.13,
                            },
                            (segment.font_size * 0.06).max(0.6),
                            color,
                        );
                    }
                    if style.strikethrough {
                        budget.record_op()?;
                        draw_line(
                            surface,
                            Point {
                                x,
                                y: segment_baseline - segment.font_size * 0.28,
                            },
                            Point {
                                x: x + visual_width,
                                y: segment_baseline - segment.font_size * 0.28,
                            },
                            (segment.font_size * 0.06).max(0.6),
                            color,
                        );
                    }
                    if let Some(url) = url {
                        links.push(ExportLink {
                            x,
                            y: segment_baseline - segment.font_size * 0.9,
                            width: visual_width,
                            height: segment.font_size * 1.2,
                            url: url.clone(),
                            alt: text.clone(),
                        });
                    }
                }
                RichTextSegmentKind::EmbeddedMath {
                    statement,
                    result_text,
                    ..
                } => {
                    let math_style = LayoutStyle::new(TEXT_FONT_SIZE);
                    let unit_pred = |name: &str| mathcrab_core::lookup_unit_info(name).is_some();
                    let layout_box = layout_statement_with_options(
                        statement,
                        &math_style,
                        &MathFontShaper,
                        LayoutOptions::with_unit_predicate(&unit_pred),
                    );
                    let math_top = draw_origin.y + segment.baseline - layout_box.baseline().0;
                    let math_origin = Point {
                        x: draw_origin.x + segment.x + EMBEDDED_MATH_PAD_X,
                        y: math_top,
                    };
                    let ops = layout_to_draw_ops(&layout_box, math_origin);
                    for op in &ops {
                        draw_math_op(surface, fonts, op, None, math_ink, budget)?;
                    }
                    if let Some(result) = result_text {
                        let math_width = layout_box.width().0.max(0.0);
                        let result_x = math_origin.x + math_width + EMBEDDED_MATH_RESULT_GAP;
                        if result == crate::domain::EMBEDDED_ERROR_TEXT {
                            draw_text_run(
                                surface,
                                fonts,
                                TextRunSpec {
                                    x: result_x,
                                    baseline: draw_origin.y + segment.baseline,
                                    text: result,
                                    font_size: TEXT_FONT_SIZE,
                                    italic: false,
                                    bold: false,
                                    muted: false,
                                    rotation_deg: 0.0,
                                    math: false,
                                    color: COLORS.error,
                                },
                                budget,
                            )?;
                        } else {
                            let combined =
                                embedded_result_layout(result, &math_style, &MathFontShaper);
                            let baseline = draw_origin.y + segment.baseline;
                            let origin = Point {
                                x: result_x,
                                y: baseline - combined.baseline().0,
                            };
                            for op in layout_to_draw_ops(&combined, origin) {
                                draw_math_op(surface, fonts, &op, None, math_ink, budget)?;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

struct StyledTextSpec<'a> {
    x: f32,
    baseline: f32,
    text: &'a str,
    family: Option<&'a str>,
    font_size: f32,
    bold: bool,
    italic: bool,
    color: DocColor,
}

fn draw_styled_pdf_text(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    spec: StyledTextSpec<'_>,
    budget: &mut ExportBudget,
) -> Result<(), ExportError> {
    budget.record_op()?;
    if spec.text.is_empty() {
        return Ok(());
    }
    budget.record_text(spec.text)?;
    let font_size = finite_or_zero(spec.font_size);
    if font_size <= 0.0 {
        return Ok(());
    }
    surface.set_fill(Some(color_fill(spec.color)));
    let face = fonts.text_face(spec.family, spec.bold, spec.italic);
    surface.set_stroke(face.resolved.synthetic_bold.then(|| Stroke {
        paint: pdf_color(spec.color).into(),
        opacity: color_opacity(spec.color),
        width: font_size * SYNTHETIC_BOLD_EM,
        ..Stroke::default()
    }));
    let origin_x = finite_or_zero(spec.x);
    let origin_y = finite_or_zero(spec.baseline);
    if face.resolved.synthetic_italic {
        surface.push_transform(&PdfTransform::from_translate(origin_x, origin_y));
        surface.push_transform(&PdfTransform::from_row(
            1.0,
            0.0,
            -SYNTHETIC_ITALIC_SHEAR,
            1.0,
            0.0,
            0.0,
        ));
        let mut x = 0.0;
        for chunk in fonts.text_chunks(&face, spec.text) {
            chunk.draw(surface, PdfPoint::from_xy(x, 0.0), font_size);
            x += chunk.width(font_size);
        }
        surface.pop();
        surface.pop();
    } else {
        let mut x = origin_x;
        for chunk in fonts.text_chunks(&face, spec.text) {
            chunk.draw(surface, PdfPoint::from_xy(x, origin_y), font_size);
            x += chunk.width(font_size);
        }
    }
    surface.set_stroke(None);
    Ok(())
}

fn plot_paint(color: PlotColor) -> rgb::Color {
    rgb::Color::new(color.r, color.g, color.b)
}

fn plot_opacity(color: PlotColor) -> NormalizedF32 {
    NormalizedF32::new(f32::from(color.a) / 255.0).unwrap_or(NormalizedF32::ONE)
}

fn plot_fill(color: PlotColor) -> Fill {
    Fill {
        paint: plot_paint(color).into(),
        opacity: plot_opacity(color),
        rule: FillRule::NonZero,
    }
}

fn plot_stroke(color: PlotColor, thickness: f64, line_style: PlotLineStyle) -> Stroke {
    let width = finite_or_zero(thickness as f32).max(0.25);
    let pattern = line_style.dash_pattern();
    let dash = if pattern.is_empty() {
        None
    } else {
        Some(StrokeDash {
            array: pattern
                .iter()
                .map(|entry| (*entry * thickness) as f32)
                .collect(),
            offset: 0.0,
        })
    };
    Stroke {
        paint: plot_paint(color).into(),
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        opacity: plot_opacity(color),
        dash,
        ..Stroke::default()
    }
}

struct PlotTextSpec<'a> {
    position: mathcrab_plot::Point,
    text: &'a str,
    color: PlotColor,
    font_size: f64,
    anchor: PlotTextAnchor,
    rotation_deg: f64,
}

fn draw_plot_text(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    spec: PlotTextSpec<'_>,
    origin: Point,
    budget: &mut ExportBudget,
) -> Result<(), ExportError> {
    let PlotTextSpec {
        position,
        text,
        color,
        font_size,
        anchor,
        rotation_deg,
    } = spec;
    budget.record_op()?;
    if text.is_empty() {
        return Ok(());
    }
    budget.record_text(text)?;
    let font_size = finite_or_zero(font_size as f32);
    if font_size <= 0.0 {
        return Ok(());
    }
    let width = measure_plot_text(text, f64::from(font_size)).width as f32;
    let offset_x = match anchor {
        PlotTextAnchor::Start => 0.0,
        PlotTextAnchor::Middle => -width * 0.5,
        PlotTextAnchor::End => -width,
    };
    let x = finite_or_zero(position.x as f32) + origin.x;
    let y = finite_or_zero(position.y as f32) + origin.y;
    let paint = plot_paint(color);
    let opacity = plot_opacity(color);
    surface.set_fill(Some(Fill {
        paint: paint.into(),
        opacity,
        rule: FillRule::NonZero,
    }));
    surface.set_stroke(None);
    if rotation_deg.abs() > 1.0e-9 {
        surface.push_transform(&PdfTransform::from_translate(x, y));
        surface.push_transform(&PdfTransform::from_rotate(rotation_deg as f32));
        fonts
            .sans(false, false)
            .draw(surface, PdfPoint::from_xy(offset_x, 0.0), font_size, text);
        surface.pop();
        surface.pop();
    } else {
        fonts
            .sans(false, false)
            .draw(surface, PdfPoint::from_xy(x + offset_x, y), font_size, text);
    }
    Ok(())
}

fn push_polygon_path(builder: &mut PathBuilder, points: &[(f32, f32)]) {
    if points.is_empty() {
        return;
    }
    builder.move_to(points[0].0, points[0].1);
    for &(x, y) in &points[1..] {
        builder.line_to(x, y);
    }
    builder.close();
}

fn draw_plot_symbol(
    surface: &mut Surface<'_>,
    center: mathcrab_plot::Point,
    symbol: PlotSymbolKind,
    size: f64,
    color: PlotColor,
    origin: Point,
    budget: &mut ExportBudget,
) -> Result<(), ExportError> {
    let center = mathcrab_plot::Point::new(
        center.x + f64::from(origin.x),
        center.y + f64::from(origin.y),
    );
    let size = if size.is_finite() { size.max(0.5) } else { 0.5 };
    let at = |point: mathcrab_plot::Point| (point.x as f32, point.y as f32);
    let (outlines, filled): (Vec<Vec<(f32, f32)>>, bool) =
        match mathcrab_plot::symbol_shape(symbol, center, size) {
            None => return Ok(()),
            Some(SymbolShape::Circle {
                center,
                radius,
                filled,
            }) => {
                let corners = (0..24).map(|index| {
                    let angle = std::f64::consts::TAU * f64::from(index) / 24.0;
                    at(mathcrab_plot::Point::new(
                        center.x + radius * angle.cos(),
                        center.y + radius * angle.sin(),
                    ))
                });
                (vec![corners.collect()], filled)
            }
            Some(SymbolShape::Polygon { points, filled }) => {
                (vec![points.into_iter().map(at).collect()], filled)
            }
            Some(SymbolShape::Strokes(strokes)) => (
                strokes
                    .into_iter()
                    .map(|ends| ends.map(at).to_vec())
                    .collect(),
                false,
            ),
        };
    for outline in outlines {
        budget.record_op()?;
        let mut builder = PathBuilder::new();
        if let [from, to] = outline.as_slice() {
            builder.move_to(from.0, from.1);
            builder.line_to(to.0, to.1);
        } else {
            push_polygon_path(&mut builder, &outline);
        }
        let Some(path) = builder.finish() else {
            continue;
        };
        if filled {
            surface.set_fill(Some(plot_fill(color)));
            surface.set_stroke(None);
        } else {
            surface.set_fill(None);
            surface.set_stroke(Some(plot_stroke(
                color,
                mathcrab_plot::symbol_line_width(size),
                PlotLineStyle::Solid,
            )));
        }
        surface.draw_path(&path);
    }
    Ok(())
}

/// Expression of a plot field, without the box it is edited in.
fn draw_plot_field(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    field: &PlotFieldBox,
    origin: Point,
    budget: &mut ExportBudget,
) -> Result<(), ExportError> {
    let Some(math) = &field.math else {
        return Ok(());
    };
    if let Some(color) = field.swatch {
        let y = f64::from(field.rect.y + field.rect.height * 0.5);
        let x = f64::from(field.rect.x + 4.0);
        let sample = PlotDrawOp::Polyline {
            points: vec![
                mathcrab_plot::Point::new(x, y),
                mathcrab_plot::Point::new(x + 8.0, y),
            ],
            stroke: mathcrab_plot::Stroke {
                color,
                thickness: 1.8,
                line_style: PlotLineStyle::Solid,
            },
        };
        draw_plot_op(surface, fonts, &sample, origin, budget)?;
    }
    let start = field.math_origin();
    let start = Point {
        x: origin.x + start.x,
        y: origin.y + start.y,
    };
    for op in layout_to_draw_ops(&math.layout, start) {
        draw_draw_op(surface, fonts, &op, budget)?;
    }
    Ok(())
}

fn draw_plot_op(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    op: &PlotDrawOp,
    origin: Point,
    budget: &mut ExportBudget,
) -> Result<(), ExportError> {
    match op {
        PlotDrawOp::Polyline { points, stroke } => {
            budget.record_op()?;
            if points.len() < 2 {
                return Ok(());
            }
            let mut builder = PathBuilder::new();
            builder.move_to(points[0].x as f32 + origin.x, points[0].y as f32 + origin.y);
            for point in &points[1..] {
                builder.line_to(point.x as f32 + origin.x, point.y as f32 + origin.y);
            }
            if let Some(path) = builder.finish() {
                surface.set_fill(None);
                surface.set_stroke(Some(plot_stroke(
                    stroke.color,
                    stroke.thickness,
                    stroke.line_style,
                )));
                surface.draw_path(&path);
            }
            Ok(())
        }
        PlotDrawOp::Point {
            center,
            symbol,
            size,
            color,
        } => draw_plot_symbol(surface, *center, *symbol, *size, *color, origin, budget),
        PlotDrawOp::Bar { rect, color } => {
            budget.record_op()?;
            let mut builder = PathBuilder::new();
            builder.move_to(rect.x as f32 + origin.x, rect.y as f32 + origin.y);
            builder.line_to(
                (rect.x + rect.width) as f32 + origin.x,
                rect.y as f32 + origin.y,
            );
            builder.line_to(
                (rect.x + rect.width) as f32 + origin.x,
                (rect.y + rect.height) as f32 + origin.y,
            );
            builder.line_to(
                rect.x as f32 + origin.x,
                (rect.y + rect.height) as f32 + origin.y,
            );
            builder.close();
            if let Some(path) = builder.finish() {
                surface.set_fill(Some(plot_fill(*color)));
                surface.set_stroke(None);
                surface.draw_path(&path);
            }
            Ok(())
        }
        PlotDrawOp::Marker { from, to, stroke } | PlotDrawOp::Line { from, to, stroke } => {
            budget.record_op()?;
            let mut builder = PathBuilder::new();
            builder.move_to(from.x as f32 + origin.x, from.y as f32 + origin.y);
            builder.line_to(to.x as f32 + origin.x, to.y as f32 + origin.y);
            if let Some(path) = builder.finish() {
                surface.set_fill(None);
                surface.set_stroke(Some(plot_stroke(
                    stroke.color,
                    stroke.thickness,
                    stroke.line_style,
                )));
                surface.draw_path(&path);
            }
            Ok(())
        }
        PlotDrawOp::Polygon {
            points,
            fill,
            stroke,
        } => {
            budget.record_op()?;
            if points.len() < 3 {
                return Ok(());
            }
            let mut builder = PathBuilder::new();
            builder.move_to(points[0].x as f32 + origin.x, points[0].y as f32 + origin.y);
            for point in &points[1..] {
                builder.line_to(point.x as f32 + origin.x, point.y as f32 + origin.y);
            }
            builder.close();
            if let Some(path) = builder.finish() {
                surface.set_fill(Some(plot_fill(*fill)));
                surface.set_stroke(
                    stroke.map(|stroke| {
                        plot_stroke(stroke.color, stroke.thickness, stroke.line_style)
                    }),
                );
                surface.draw_path(&path);
            }
            Ok(())
        }
        PlotDrawOp::Rect { rect, fill, stroke } => {
            budget.record_op()?;
            let mut builder = PathBuilder::new();
            builder.move_to(rect.x as f32 + origin.x, rect.y as f32 + origin.y);
            builder.line_to(
                (rect.x + rect.width) as f32 + origin.x,
                rect.y as f32 + origin.y,
            );
            builder.line_to(
                (rect.x + rect.width) as f32 + origin.x,
                (rect.y + rect.height) as f32 + origin.y,
            );
            builder.line_to(
                rect.x as f32 + origin.x,
                (rect.y + rect.height) as f32 + origin.y,
            );
            builder.close();
            if let Some(path) = builder.finish() {
                surface.set_fill(fill.map(plot_fill));
                surface.set_stroke(
                    stroke.map(|stroke| {
                        plot_stroke(stroke.color, stroke.thickness, stroke.line_style)
                    }),
                );
                surface.draw_path(&path);
            }
            Ok(())
        }
        PlotDrawOp::Text {
            position,
            text,
            color,
            font_size,
            anchor,
            rotation_deg,
        } => draw_plot_text(
            surface,
            fonts,
            PlotTextSpec {
                position: *position,
                text,
                color: *color,
                font_size: *font_size,
                anchor: *anchor,
                rotation_deg: *rotation_deg,
            },
            origin,
            budget,
        ),
    }
}

fn draw_region(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    region: &RegionDisplay,
    budget: &mut ExportBudget,
    content_offset: Point,
    links: &mut Vec<ExportLink>,
) -> Result<(), ExportError> {
    let pos_x = finite_or_zero(region.pos.x) + content_offset.x;
    let pos_y = finite_or_zero(region.pos.y) + content_offset.y;
    let content_origin = Point {
        x: pos_x + REGION_PADDING,
        y: pos_y + REGION_PADDING,
    };
    match &region.kind {
        RegionDisplayKind::Math {
            source,
            layout,
            outcome,
            result_embedded,
            look,
            ..
        } => {
            // An empty block only shows a hint, which is not part of the
            // document.
            if source.trim().is_empty() {
                return Ok(());
            }
            let block = Rect::new(pos_x, pos_y, region.bounds.width, region.bounds.height);
            if let Some([r, g, b, a]) = look.highlight().and_then(parse_html_color)
                && a > 0
            {
                budget.record_op()?;
                fill_rect(surface, block, DocColor::rgba(r, g, b, a));
            }
            let style = look.layout_style();
            let shaper = look.shaper(&MathFontShaper);
            let ink = look
                .color()
                .and_then(parse_html_color)
                .map(|[r, g, b, _]| [r, g, b])
                .or_else(|| {
                    look.highlight()
                        .and_then(readable_ink)
                        .filter(|ink| *ink != [0; 3])
                })
                .map(DocColor::from);
            if let Some(line) = look.underline(block) {
                budget.record_op()?;
                fill_rect(surface, line, ink.unwrap_or(COLORS.ink));
            }
            // Mathcad anchors a math region at its baseline (`VerticalAlignmentOffset
            // = -TextBaselineOffset`), not at the top of its layout box.  Placing the
            // body baseline on `region.pos.y` keeps matrices, fractions and their
            // region boxes at the same Y coordinate as Mathcad Prime.
            let body_baseline = finite_or_zero(layout.body.metrics().baseline.0);
            let math_origin = Point {
                x: content_origin.x,
                y: pos_y - body_baseline,
            };
            let ops = math_layout_to_draw_ops(layout, &style, math_origin);
            for op in &ops {
                draw_math_op(surface, fonts, op, Some(look), ink, budget)?;
            }
            if let Some(outcome) = outcome
                && !*result_embedded
            {
                // Editing/parse diagnostic lines are UI overlays, so place the
                // result as if the region were not being edited.
                let lines = math_lines_for(layout, look.font_size(), false, false, Some(outcome));
                if let (Some(origin), Some(baseline)) = (lines.result_origin, lines.result_baseline)
                {
                    if outcome.placement() == crate::domain::ResultPlacement::Inline {
                        let raw = outcome.sheet_text();
                        let clean = raw.strip_prefix("= ").unwrap_or(&raw);
                        let result_layout = formatted_result_layout(clean, &style, &shaper);
                        let combined = layout_equals_result(result_layout, &style, &shaper);
                        let result_baseline = math_origin.y + baseline;
                        let result_origin = Point {
                            x: math_origin.x + origin.x,
                            y: result_baseline - combined.baseline().0,
                        };
                        for op in layout_to_draw_ops(&combined, result_origin) {
                            draw_math_op(surface, fonts, &op, Some(look), ink, budget)?;
                        }
                    } else {
                        // The frame of the canvas. The message is only there
                        // for the block in use: it would cover the next one.
                        let content = DisplaySize {
                            width: layout.content_width(&style),
                            height: layout.content_height().max(look.font_size()),
                        };
                        budget.record_op()?;
                        draw_frame(
                            surface,
                            Rect::new(
                                block.x,
                                block.y,
                                (content.width + 2.0 * REGION_PADDING).max(24.0),
                                content.height + 2.0 * REGION_PADDING,
                            ),
                            2.0,
                            (COLORS.error, 1.2),
                        );
                    }
                }
            }
        }
        RegionDisplayKind::Text { text, .. } => {
            let wrap_width = (finite_or_zero(region.bounds.width) - 2.0 * REGION_PADDING).max(1.0);
            let geometry = TextGeometry::new_with_measurer(
                text,
                wrap_width,
                TEXT_FONT_SIZE,
                TEXT_LINE_HEIGHT,
                &crate::system_fonts::SystemTextMeasurer,
            );
            for (index, line) in geometry.lines.iter().enumerate() {
                if line.start >= line.end || line.end > text.len() {
                    continue;
                }
                let line_text = &text[line.start..line.end];
                // Text regions are baseline-anchored in Mathcad Prime, like math
                // regions.  Line 0's baseline sits on the region Y coordinate.
                let line_top = (pos_y - TEXT_FONT_SIZE * 0.8) + geometry.line_top(index);
                draw_text_run(
                    surface,
                    fonts,
                    TextRunSpec {
                        x: content_origin.x,
                        baseline: line_top + TEXT_FONT_SIZE * 0.8,
                        text: line_text,
                        font_size: TEXT_FONT_SIZE,
                        italic: false,
                        bold: false,
                        muted: false,
                        rotation_deg: 0.0,
                        math: false,
                        color: COLORS.ink,
                    },
                    budget,
                )?;
            }
        }
        RegionDisplayKind::RichText {
            document, outcomes, ..
        } => {
            let wrap_width = (finite_or_zero(region.bounds.width) - 2.0 * REGION_PADDING).max(1.0);
            draw_rich_text_region(
                surface,
                fonts,
                &RichTextViewport {
                    document,
                    outcomes,
                    wrap_width,
                    content_origin,
                    block: Rect::new(
                        content_origin.x - REGION_PADDING,
                        content_origin.y - REGION_PADDING,
                        finite_or_zero(region.bounds.width),
                        finite_or_zero(region.bounds.height),
                    ),
                },
                budget,
                links,
            )?;
        }
        RegionDisplayKind::Plot { render, .. } => {
            for op in &render.scene.ops {
                draw_plot_op(surface, fonts, op, content_origin, budget)?;
            }
            for field in &render.fields {
                draw_plot_field(surface, fonts, field, content_origin, budget)?;
            }
            if let Some(error) = &render.error {
                draw_text_run(
                    surface,
                    fonts,
                    TextRunSpec {
                        x: content_origin.x + render.scene.plot_area.x as f32 + 8.0,
                        baseline: content_origin.y + render.scene.plot_area.y as f32 + 23.0,
                        text: &format!("Plot error: {error}"),
                        font_size: 9.0,
                        italic: false,
                        bold: false,
                        muted: false,
                        rotation_deg: 0.0,
                        math: false,
                        color: COLORS.error,
                    },
                    budget,
                )?;
            }
        }
    }
    Ok(())
}

/// Build a vector PDF from already-laid-out regions and worksheet pages.
///
/// `pages` supply each PDF page size in points and `regions` come from
/// [`crate::domain::evaluate_worksheet`] /
/// [`crate::domain::evaluate_worksheet_with_editor`] (or a live app
/// display cache). Regions are filtered to each selected page and ordered
/// top-to-bottom then left-to-right with region id as a tiebreaker, matching
/// worksheet reading order independent of slice order. Pages are emitted in
/// ascending document order. The returned bytes are a complete PDF beginning
/// with `%PDF-`.
pub fn export_pdf_from_regions(
    title: &str,
    pages: &[Page],
    regions: &[RegionDisplay],
    selection: PageSelection,
) -> Result<Vec<u8>, ExportError> {
    export_pdf_from_regions_inner(title, pages, regions, selection, None)
}

/// Build a vector PDF using an explicit [`PageSetup`] for page size,
/// orientation and margins.
///
/// The setup drives the PDF page box (Letter/A4, portrait/landscape) and
/// offsets page-local region geometry by the sanitized left/top margins.
/// Existing document pages are never mutated; callers decide whether the setup
/// applies to the current export only. Passing [`PageSetup::default`] matches
/// the document default geometry for US Letter pages with default margins.
pub fn export_pdf_from_regions_with_setup(
    title: &str,
    pages: &[Page],
    regions: &[RegionDisplay],
    selection: PageSelection,
    setup: &PageSetup,
) -> Result<Vec<u8>, ExportError> {
    export_pdf_from_regions_inner(title, pages, regions, selection, Some(setup))
}

fn export_pdf_from_regions_inner(
    title: &str,
    pages: &[Page],
    regions: &[RegionDisplay],
    selection: PageSelection,
    setup: Option<&PageSetup>,
) -> Result<Vec<u8>, ExportError> {
    let page_indices = selected_page_indices(pages.len(), selection)?;
    if regions.len() > MAX_EXPORT_REGIONS {
        return Err(ExportError::TooManyRegions {
            limit: MAX_EXPORT_REGIONS,
        });
    }
    // Preflight text weight before any wrapping allocates per-line geometry
    // for the selected pages; emitted runs are counted again as they are drawn.
    let mut preflight_text_bytes = 0usize;
    for region in regions {
        if !page_selected(selection, region.page, pages.len()) {
            continue;
        }
        let bytes = match &region.kind {
            RegionDisplayKind::Math { source, .. } => source.len(),
            RegionDisplayKind::Text { text, .. } => text.len(),
            RegionDisplayKind::RichText { document, .. } => document.plain_text().len(),
            RegionDisplayKind::Plot { render, .. } => render
                .scene
                .ops
                .iter()
                .map(|op| match op {
                    PlotDrawOp::Text { text, .. } => text.len(),
                    _ => 0,
                })
                .sum::<usize>()
                .saturating_add(render.error.as_ref().map_or(0, String::len)),
        };
        preflight_text_bytes = preflight_text_bytes.saturating_add(bytes);
        if preflight_text_bytes > MAX_EXPORT_TEXT_BYTES {
            return Err(ExportError::TooMuchText {
                limit: MAX_EXPORT_TEXT_BYTES,
            });
        }
    }
    let sanitized_setup = setup.map(PageSetup::sanitized);
    let setup_dimensions = sanitized_setup.map(|setup| setup.page_dimensions_pt());
    let content_offset = sanitized_setup.map_or(Point::default(), |setup| Point {
        x: setup.margins.left,
        y: setup.margins.top,
    });
    for &page_index in &page_indices {
        let (width, height) = match setup_dimensions {
            Some((width, height)) => (width, height),
            None => (pages[page_index].width, pages[page_index].height),
        };
        if !valid_page_dimension(width) || !valid_page_dimension(height) {
            return Err(ExportError::InvalidPage {
                page: page_index,
                width,
                height,
            });
        }
    }

    let fonts = PdfFonts::shared()?;
    let mut document = PdfDocument::new();

    let mut metadata = Metadata::new()
        .creator("Mathcrab".to_string())
        .producer("Mathcrab PDF export (krilla)".to_string())
        .description(
            "Vector worksheet export with embedded subset fonts. Liberation Sans is licensed under the SIL Open Font License 1.1; the license notice is embedded as an attachment."
                .to_string(),
        )
        .keywords(vec![
            "Mathcrab".to_string(),
            "worksheet".to_string(),
            "vector".to_string(),
        ]);
    if !title.trim().is_empty() {
        metadata = metadata.title(title.to_string());
    }
    document.set_metadata(metadata);

    // Embed the OFL notice so the exported PDF carries its own font license.
    let _ = document.embed_file(EmbeddedFile {
        path: EMBEDDED_LICENSE_FILE_NAME.to_string(),
        mime_type: MimeType::new("text/plain"),
        description: Some(
            "SIL Open Font License 1.1 notice for the embedded Liberation Sans fonts".to_string(),
        ),
        association_kind: AssociationKind::Supplement,
        data: FONT_LICENSE_TEXT.as_bytes().into(),
        modification_date: Some(DateTime::new(2024).month(1).day(1)),
        compress: Some(true),
        location: None,
    });

    let mut budget = ExportBudget::default();
    for page_index in page_indices {
        let (width, height) = match setup_dimensions {
            Some((width, height)) => (width, height),
            None => (pages[page_index].width, pages[page_index].height),
        };
        let settings = PageSettings::from_wh(width, height).ok_or(ExportError::InvalidPage {
            page: page_index,
            width,
            height,
        })?;
        let mut page_writer = document.start_page_with(settings);
        let mut links = Vec::new();
        {
            let mut surface = page_writer.surface();

            let mut page_regions: Vec<&RegionDisplay> = regions
                .iter()
                .filter(|region| region.page == page_index)
                .collect();
            page_regions.sort_by(|a, b| {
                finite_or_zero(a.pos.y)
                    .total_cmp(&finite_or_zero(b.pos.y))
                    .then(finite_or_zero(a.pos.x).total_cmp(&finite_or_zero(b.pos.x)))
                    .then(a.id.cmp(&b.id))
            });
            for region in page_regions {
                draw_region(
                    &mut surface,
                    &fonts,
                    region,
                    &mut budget,
                    content_offset,
                    &mut links,
                )?;
            }

            surface.finish();
        }
        add_links(&mut page_writer, links, &HashMap::new(), &HashMap::new());
        page_writer.finish();
    }

    let bytes = document.finish()?;
    Ok(bytes)
}

/// Metadata used to expand dynamic header/footer fields during PDF export.
#[derive(Debug, Clone, Default)]
pub struct HeaderFooterExportContext {
    /// Display file name.
    pub file_name: String,
    /// Display file path.
    pub file_path: String,
    /// Saved date string.
    pub saved_date: String,
    /// Base directory for resolving relative image region paths.
    pub image_base_dir: Option<std::path::PathBuf>,
    /// Worksheet margins to use for header/footer bands; falls back to the
    /// explicit page setup margins (or the one-inch default).
    pub page_margins: Option<Margins>,
    /// Color of the paper, `None` to print on the plain page.
    pub page_background: Option<[u8; 3]>,
    /// For each tag, the ids of its block and of the blocks around it, from
    /// the inside out. Links lead to the first one that is on a page.
    pub link_targets: HashMap<String, Vec<u64>>,
}

impl HeaderFooterExportContext {
    /// Build a context for an exported worksheet and optional source path.
    pub fn for_worksheet(worksheet: &Worksheet, path: Option<&Path>) -> Self {
        let file_name = crate::page_presentation::file_name_display(path, &worksheet.title);
        let file_path = crate::page_presentation::file_path_display(path);
        let saved_date = crate::page_presentation::saved_date_for_path(path);
        let image_base_dir = path.and_then(|path| path.parent().map(Path::to_path_buf));
        Self {
            file_name,
            file_path,
            saved_date,
            image_base_dir,
            page_margins: None,
            page_background: worksheet.page_presentation.background,
            link_targets: link_targets(worksheet),
        }
    }
}

/// See [`HeaderFooterExportContext::link_targets`].
pub(crate) fn link_targets(worksheet: &Worksheet) -> HashMap<String, Vec<u64>> {
    let mut targets = HashMap::new();
    for (tag, region) in worksheet.tagged_blocks() {
        let mut ids = vec![region.id];
        let mut areas = crate::document_regions::ancestor_areas(worksheet, region.id);
        areas.reverse();
        ids.extend(areas);
        ids.extend(crate::document_regions::top_level_region_id(
            worksheet, region.id,
        ));
        targets.entry(tag.to_owned()).or_insert(ids);
    }
    targets
}

/// Where a link in the PDF leads. `None` for a block that is not exported.
fn pdf_link_target(
    url: String,
    targets: &HashMap<String, Vec<u64>>,
    places: &HashMap<u64, (usize, PdfPoint)>,
) -> Option<Target> {
    let LinkTarget::Tag(tag) = LinkTarget::parse(&url) else {
        return Some(Target::Action(Action::Link(LinkAction::new(url))));
    };
    let mut places = targets.get(&tag)?.iter().filter_map(|id| places.get(id));
    let &(page, point) = places.next()?;
    let destination = XyzDestination::new(page, point);
    Some(Target::Destination(Destination::Xyz(destination)))
}

fn add_links(
    page: &mut PdfPage<'_>,
    links: Vec<ExportLink>,
    targets: &HashMap<String, Vec<u64>>,
    places: &HashMap<u64, (usize, PdfPoint)>,
) {
    for link in links {
        let rect = PdfRect::from_xywh(link.x, link.y, link.width.max(0.1), link.height.max(0.1));
        if let Some(rect) = rect
            && let Some(target) = pdf_link_target(link.url, targets, places)
        {
            page.add_annotation(Annotation::new_link(
                LinkAnnotation::new(rect, target),
                Some(link.alt),
            ));
        }
    }
}

fn stroke_rect(surface: &mut Surface<'_>, rect: Rect, width: f32, color: DocColor) {
    let width_pts = finite_or_zero(rect.width);
    let height_pts = finite_or_zero(rect.height);
    if width_pts <= 0.0 || height_pts <= 0.0 {
        return;
    }
    let x = finite_or_zero(rect.x);
    let y = finite_or_zero(rect.y);
    draw_polyline(
        surface,
        &[
            Point { x, y },
            Point {
                x: x + width_pts,
                y,
            },
            Point {
                x: x + width_pts,
                y: y + height_pts,
            },
            Point {
                x,
                y: y + height_pts,
            },
        ],
        true,
        width,
        color,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_text_line(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    budget: &mut ExportBudget,
    x: f32,
    baseline: f32,
    text: &str,
    font_size: f32,
    bold: bool,
    color: DocColor,
) -> Result<(), ExportError> {
    draw_text_run(
        surface,
        fonts,
        TextRunSpec {
            x,
            baseline,
            text,
            font_size,
            italic: false,
            bold,
            muted: false,
            rotation_deg: 0.0,
            math: false,
            color,
        },
        budget,
    )
}

fn pdf_image_from_bytes(bytes: &[u8]) -> Option<PdfImage> {
    let data = PdfData::from(bytes.to_vec());
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        PdfImage::from_png(data, true).ok()
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        PdfImage::from_jpeg(data, true).ok()
    } else {
        None
    }
}

fn draw_pdf_image(
    surface: &mut Surface<'_>,
    bytes: &[u8],
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> bool {
    let Some(image) = pdf_image_from_bytes(bytes) else {
        return false;
    };
    let Some(size) = krilla::geom::Size::from_wh(width.max(0.1), height.max(0.1)) else {
        return false;
    };
    surface.push_transform(&krilla::geom::Transform::from_translate(
        finite_or_zero(x),
        finite_or_zero(y),
    ));
    surface.draw_image(image, size);
    surface.pop();
    true
}

/// Fill `rect` with round corners. The border lies inside, as on the canvas.
fn draw_box(
    surface: &mut Surface<'_>,
    rect: Rect,
    radius: f32,
    fill: DocColor,
    border: Option<(DocColor, f32)>,
) {
    let inset = border.map_or(0.0, |(_, width)| width / 2.0);
    let inner = Rect::new(
        rect.x + inset,
        rect.y + inset,
        (rect.width - 2.0 * inset).max(0.1),
        (rect.height - 2.0 * inset).max(0.1),
    );
    if let Some(path) = rounded_rect(inner, (radius - inset).max(0.0)) {
        surface.set_fill(Some(color_fill(fill)));
        surface.set_stroke(border.map(|(color, width)| color_stroke(color, width)));
        surface.draw_path(&path);
    }
}

/// Stroke the outline of `rect` with round corners, inside of it.
fn draw_frame(surface: &mut Surface<'_>, rect: Rect, radius: f32, (ink, width): (DocColor, f32)) {
    let inset = width / 2.0;
    let inner = Rect::new(
        rect.x + inset,
        rect.y + inset,
        (rect.width - width).max(0.1),
        (rect.height - width).max(0.1),
    );
    if let Some(path) = rounded_rect(inner, (radius - inset).max(0.0)) {
        surface.set_fill(None);
        surface.set_stroke(Some(color_stroke(ink, width)));
        surface.draw_path(&path);
    }
}

/// Draw an icon of the application around `center`.
fn draw_icon(
    surface: &mut Surface<'_>,
    icon: Icon,
    center: Point,
    ink: DocColor,
    accent: DocColor,
) {
    let at = |(x, y): (f32, f32)| Point {
        x: center.x + x - GRID / 2.0,
        y: center.y + y - GRID / 2.0,
    };
    for mark in icon.marks() {
        let color = if mark.accent { accent } else { ink };
        let points: Vec<Point> = mark.shape.outline().into_iter().map(at).collect();
        let (closed, filled) = match mark.shape {
            Shape::Line(_) | Shape::Arc(..) => (false, false),
            Shape::Loop(_) | Shape::Circle(..) | Shape::Rect(..) => (true, false),
            Shape::Fill(_) | Shape::Dot(..) => (true, true),
        };
        if filled {
            draw_polygon(surface, &points, color);
        } else {
            draw_polyline(surface, &points, closed, STROKE, color);
        }
    }
}

/// Fill the polygon with these corners.
fn draw_polygon(surface: &mut Surface<'_>, points: &[Point], color: DocColor) {
    let mut path = PathBuilder::new();
    for (index, point) in points.iter().enumerate() {
        if index == 0 {
            path.move_to(point.x, point.y);
        } else {
            path.line_to(point.x, point.y);
        }
    }
    path.close();
    if let Some(path) = path.finish() {
        surface.set_fill(Some(color_fill(color)));
        surface.set_stroke(None);
        surface.draw_path(&path);
    }
}

/// Side of the expand/collapse box in an area header, as on the canvas.
const AREA_TOGGLE_SIZE_PT: f32 = 12.0;

fn draw_document_region(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    region: &DocumentRegionDisplay,
    budget: &mut ExportBudget,
    content_offset: Point,
    context: &HeaderFooterExportContext,
) -> Result<(), ExportError> {
    let x = finite_or_zero(region.pos.x) + content_offset.x;
    let y = finite_or_zero(region.pos.y) + content_offset.y;
    let width = finite_or_zero(region.bounds.width).max(0.1);
    let height = finite_or_zero(region.bounds.height).max(0.1);
    // Disabled blocks are dimmed only on the canvas, as an editing aid.
    let colors = COLORS.block(&region.kind, false);
    match &region.kind {
        DocumentRegionKind::Area {
            collapsed,
            show_border,
            locked,
            child_count,
            ..
        } => {
            // Header band background and border.
            let header_height = (crate::document_regions::AREA_HEADER_HEIGHT_PT).min(height);
            fill_rect(
                surface,
                Rect::new(x, y, width, header_height),
                colors.header_fill,
            );
            if *show_border {
                stroke_rect(surface, Rect::new(x, y, width, height), 1.0, colors.border);
            }
            // Expand/collapse box: minus when expanded, plus when collapsed.
            let toggle = Rect::new(
                x + 4.0,
                y + (header_height - AREA_TOGGLE_SIZE_PT) * 0.5,
                AREA_TOGGLE_SIZE_PT,
                AREA_TOGGLE_SIZE_PT,
            );
            fill_rect(surface, toggle, colors.fill);
            stroke_rect(surface, toggle, 1.0, colors.border);
            let arm = AREA_TOGGLE_SIZE_PT * 0.28;
            let center = Point {
                x: toggle.x + AREA_TOGGLE_SIZE_PT * 0.5,
                y: toggle.y + AREA_TOGGLE_SIZE_PT * 0.5,
            };
            draw_line(
                surface,
                Point {
                    x: center.x - arm,
                    ..center
                },
                Point {
                    x: center.x + arm,
                    ..center
                },
                1.3,
                colors.separator,
            );
            if *collapsed {
                draw_line(
                    surface,
                    Point {
                        y: center.y - arm,
                        ..center
                    },
                    Point {
                        y: center.y + arm,
                        ..center
                    },
                    1.3,
                    colors.separator,
                );
            }
            let title = crate::document_regions::area_title(*child_count, *collapsed, *locked);
            draw_text_line(
                surface,
                fonts,
                budget,
                x + 22.0,
                y + header_height * 0.68,
                &title,
                9.0,
                false,
                colors.text,
            )?;
        }
        DocumentRegionKind::Image { content } => {
            let bytes = crate::document_regions::image_content_bytes(
                content,
                context.image_base_dir.as_deref(),
            );
            let drawn = bytes
                .ok()
                .is_some_and(|bytes| draw_pdf_image(surface, &bytes, x, y, width, height));
            if !drawn {
                fill_rect(surface, Rect::new(x, y, width, height), colors.fill);
                draw_text_line(
                    surface,
                    fonts,
                    budget,
                    x + 4.0,
                    y + 12.0,
                    "Image unavailable",
                    8.0,
                    false,
                    colors.text,
                )?;
            }
        }
        DocumentRegionKind::Table { table } => {
            let columns = table.columns.len().max(1);
            let col_width = width / columns as f32;
            let total_rows = 2 + table.rows.len();
            let row_height = height / total_rows.max(1) as f32;
            fill_rect(surface, Rect::new(x, y, width, height), colors.fill);
            fill_rect(
                surface,
                Rect::new(x, y, width, row_height * 2.0),
                colors.header_fill,
            );
            // Outer and horizontal grid lines.
            stroke_rect(surface, Rect::new(x, y, width, height), 0.6, colors.border);
            for row in 1..total_rows {
                let ly = y + row as f32 * row_height;
                draw_polyline(
                    surface,
                    &[
                        Point { x, y: ly },
                        Point {
                            x: x + width,
                            y: ly,
                        },
                    ],
                    false,
                    0.4,
                    colors.separator,
                );
            }
            for col in 1..columns {
                let lx = x + col as f32 * col_width;
                draw_polyline(
                    surface,
                    &[
                        Point { x: lx, y },
                        Point {
                            x: lx,
                            y: y + height,
                        },
                    ],
                    false,
                    0.4,
                    colors.separator,
                );
            }
            // The size on the canvas, or less in very low rows.
            let font_size = (row_height * 0.72).clamp(4.0, 8.5);
            for (col, column) in table.columns.iter().enumerate() {
                let cx = x + col as f32 * col_width + 3.0;
                draw_text_line(
                    surface,
                    fonts,
                    budget,
                    cx,
                    y + row_height * 0.68,
                    &column.name,
                    font_size,
                    false,
                    colors.text,
                )?;
                draw_text_line(
                    surface,
                    fonts,
                    budget,
                    cx,
                    y + row_height * 1.68,
                    column.unit.as_deref().unwrap_or(""),
                    font_size,
                    false,
                    colors.detail_text,
                )?;
            }
            for (row_index, row) in table.rows.iter().enumerate() {
                let baseline = y + (row_index + 2) as f32 * row_height + row_height * 0.68;
                for col in 0..table.columns.len() {
                    let value = row.get(col).copied().unwrap_or(0.0);
                    let text = format_table_number(value);
                    draw_text_line(
                        surface,
                        fonts,
                        budget,
                        x + col as f32 * col_width + 3.0,
                        baseline,
                        &text,
                        font_size,
                        false,
                        colors.text,
                    )?;
                }
            }
        }
        DocumentRegionKind::SolveBlock { .. } => {
            // Container chrome only: child math regions are rendered from the
            // worksheet display regions at their own positions, so drawing the
            // collected section source text here as well would double-render
            // every guess, constraint and solver expression over the children.
            let block = Rect::new(x, y, width, height);
            draw_box(surface, block, 3.0, colors.fill, Some((colors.border, 1.2)));
            let label_width = crate::document_regions::SOLVE_BLOCK_LABEL_WIDTH_PT
                .min(width * 0.3)
                .max(1.0);
            let min_heights = [
                crate::document_regions::SOLVE_BLOCK_BAND_MIN_HEIGHT_PT,
                crate::document_regions::SOLVE_BLOCK_BAND_MIN_HEIGHT_PT,
                crate::document_regions::SOLVE_BLOCK_SOLVER_MIN_HEIGHT_PT,
            ];
            let min_total: f32 = min_heights.iter().sum();
            let scale = if min_total > 0.0 {
                height / min_total
            } else {
                1.0
            };
            let labels = ["Guess Values", "Constraints", "Solver"];
            let mut band_y = y;
            for (index, label) in labels.iter().enumerate() {
                if index > 0 {
                    draw_polyline(
                        surface,
                        &[
                            Point { x, y: band_y },
                            Point {
                                x: x + width,
                                y: band_y,
                            },
                        ],
                        false,
                        0.8,
                        colors.separator,
                    );
                }
                let band_height = min_heights[index] * scale;
                let center_y = band_y + band_height * 0.5;
                draw_text_run(
                    surface,
                    fonts,
                    TextRunSpec {
                        x: x + label_width * 0.5,
                        baseline: center_y,
                        text: label,
                        font_size: 8.5,
                        italic: false,
                        bold: false,
                        muted: false,
                        rotation_deg: -90.0,
                        math: false,
                        color: colors.text,
                    },
                    budget,
                )?;
                band_y += band_height;
            }
        }
        DocumentRegionKind::Include { path, status } => {
            let block = Rect::new(x, y, width, height);
            draw_box(surface, block, 4.0, colors.fill, Some((colors.border, 1.0)));
            draw_icon(
                surface,
                Icon::Include,
                Point {
                    x: x + 15.0,
                    y: y + height / 2.0,
                },
                COLORS.muted,
                COLORS.accent_text,
            );
            // The baseline of text whose middle is at `middle`, as on the canvas.
            let baseline = |middle: f32, size: f32| y + middle + size * 0.35;
            draw_text_line(
                surface,
                fonts,
                budget,
                x + 30.0,
                baseline(13.0, 9.5),
                path,
                9.5,
                false,
                colors.text,
            )?;
            draw_text_line(
                surface,
                fonts,
                budget,
                x + 30.0,
                baseline(height - 11.0, 8.0),
                &fit_text(&status.summary(), 8.0, width - 34.0),
                8.0,
                false,
                colors.detail_text,
            )?;
        }
        DocumentRegionKind::Control { control, error } => {
            draw_control(
                surface,
                fonts,
                budget,
                control,
                region.bounds,
                Point { x, y },
            )?;
            if let Some(error) = error {
                draw_text_line(
                    surface,
                    fonts,
                    budget,
                    x + 4.0,
                    y + height - 2.0,
                    error,
                    8.0,
                    false,
                    colors.text,
                )?;
            }
        }
    }
    Ok(())
}

/// Draw an input control as it looks on the worksheet. A missing name leaves
/// no trace on paper.
fn draw_control(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    budget: &mut ExportBudget,
    control: &ControlRegion,
    size: DisplaySize,
    origin: Point,
) -> Result<(), ExportError> {
    let layout = crate::control_layout::layout_control(control, Some(size));
    let at = |point: Point| Point {
        x: origin.x + point.x,
        y: origin.y + point.y,
    };
    let named = !control.variable.is_empty();
    for math in layout.name.iter().filter(|_| named).chain(&layout.unit) {
        for op in layout_to_draw_ops(&math.layout, at(math.origin)) {
            draw_draw_op(surface, fonts, &op, budget)?;
        }
    }
    for part in &layout.parts {
        for shape in part.shapes() {
            budget.record_op()?;
            draw_control_shape(surface, &shape, origin);
        }
        for (text, rect) in part.texts() {
            let left = at(Point {
                x: rect.x + FIELD_PAD,
                y: rect.y + rect.height / 2.0 + CONTROL_TEXT_SIZE * 0.35,
            });
            let room = rect.width - 2.0 * FIELD_PAD;
            let text = fit_text(text, CONTROL_TEXT_SIZE, room);
            draw_text_line(
                surface,
                fonts,
                budget,
                left.x,
                left.y,
                &text,
                CONTROL_TEXT_SIZE,
                false,
                COLORS.ink,
            )?;
        }
    }
    for text in &layout.texts {
        let left = at(Point {
            x: text.rect.x,
            y: text.rect.y + text.rect.height / 2.0 + text.size * 0.35,
        });
        let spec = TextRunSpec {
            x: left.x,
            baseline: left.y,
            text: &text.text,
            font_size: text.size,
            italic: false,
            bold: false,
            muted: text.muted,
            rotation_deg: 0.0,
            math: false,
            color: COLORS.ink,
        };
        draw_text_run(surface, fonts, spec, budget)?;
    }
    Ok(())
}

/// `text`, shortened with an ellipsis until it is at most `room` wide.
fn fit_text(text: &str, size: f32, room: f32) -> String {
    let width = |text: &str| crate::system_fonts::measure_default_text_width(text, size);
    if width(text) <= room {
        return text.to_string();
    }
    let mut shorter = text.to_string();
    while shorter.pop().is_some() && width(&shorter) + width("…") > room {}
    shorter + "…"
}

fn draw_control_shape(surface: &mut Surface<'_>, shape: &ControlShape, origin: Point) {
    let line = |ink: ControlInk, width: f32| color_stroke(COLORS.control(ink), width);
    let fill = |ink: ControlInk| color_fill(COLORS.control(ink));
    match shape {
        ControlShape::Line { points, width, ink } => {
            let points: Vec<Point> = (points.iter())
                .map(|point| Point {
                    x: origin.x + point.x,
                    y: origin.y + point.y,
                })
                .collect();
            draw_polyline(surface, &points, false, *width, COLORS.control(*ink));
        }
        ControlShape::Box {
            rect,
            radius,
            fill: inside,
            line: outline,
        } => {
            let rect = Rect::new(
                origin.x + rect.x,
                origin.y + rect.y,
                rect.width,
                rect.height,
            );
            if let Some(path) = rounded_rect(rect, *radius) {
                surface.set_fill(Some(fill(*inside)));
                surface.set_stroke(outline.map(|ink| line(ink, 0.8)));
                surface.draw_path(&path);
            }
        }
        ControlShape::Circle {
            center,
            radius,
            fill: inside,
            line: outline,
        } => {
            let rect = Rect::new(
                origin.x + center.x - radius,
                origin.y + center.y - radius,
                2.0 * radius,
                2.0 * radius,
            );
            if let Some(path) = rounded_rect(rect, *radius) {
                surface.set_fill(Some(fill(*inside)));
                surface.set_stroke(outline.map(|(ink, width)| line(ink, width)));
                surface.draw_path(&path);
            }
        }
    }
}

/// Outline of `rect` with corners of `radius`; a circle when it is half the
/// side of a square.
fn rounded_rect(rect: Rect, radius: f32) -> Option<PdfPath> {
    // How far the control points of a quarter circle are from its corner.
    const CORNER: f32 = 1.0 - 0.552_285;
    let r = radius.min(rect.width / 2.0).min(rect.height / 2.0).max(0.0);
    let c = r * CORNER;
    let (left, top) = (rect.x, rect.y);
    let (right, bottom) = (rect.x + rect.width, rect.y + rect.height);
    let mut path = PathBuilder::new();
    path.move_to(left + r, top);
    path.line_to(right - r, top);
    path.cubic_to(right - c, top, right, top + c, right, top + r);
    path.line_to(right, bottom - r);
    path.cubic_to(right, bottom - c, right - c, bottom, right - r, bottom);
    path.line_to(left + r, bottom);
    path.cubic_to(left + c, bottom, left, bottom - c, left, bottom - r);
    path.line_to(left, top + r);
    path.cubic_to(left, top + c, left + c, top, left + r, top);
    path.close();
    path.finish()
}

fn format_table_number(value: f64) -> String {
    if !value.is_finite() {
        return "n/a".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let mut text = format!("{value:.6}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

/// Typeset one header/footer math run with its left end at `baseline_left`.
fn draw_header_footer_math(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    budget: &mut ExportBudget,
    statement: &mathcrab_core::Statement,
    style: Option<&mathcrab_document::TextRunStyle>,
    baseline_left: Point,
) -> Result<(), ExportError> {
    let base = crate::page_presentation::HEADER_FOOTER_FONT_SIZE_PT;
    let size = style.map_or(base, |style| {
        crate::rich_text_editor::effective_font_size(style, base)
    });
    let unit_pred = |name: &str| mathcrab_core::lookup_unit_info(name).is_some();
    let layout = layout_statement_with_options(
        statement,
        &LayoutStyle::new(size),
        &MathFontShaper,
        LayoutOptions::with_unit_predicate(&unit_pred),
    );
    let origin = Point {
        x: baseline_left.x,
        y: baseline_left.y - layout.baseline().0,
    };
    for op in layout_to_draw_ops(&layout, origin) {
        draw_draw_op(surface, fonts, &op, budget)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_page_header_footer(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    budget: &mut ExportBudget,
    header_footer: &HeaderFooterSet,
    context: &HeaderFooterExportContext,
    page_index: usize,
    total_pages: usize,
    page_width: f32,
    page_height: f32,
    margins: Margins,
) -> Result<(), ExportError> {
    let margins = margins.sanitized_for(page_width, page_height);
    let field_context = crate::page_presentation::HeaderFooterContext::new(
        header_footer,
        page_index,
        total_pages,
        context.file_name.clone(),
        context.file_path.clone(),
        context.saved_date.clone(),
    );
    let header_items = crate::page_presentation::resolve_header_footer_items(
        crate::page_presentation::header_items_for_page(header_footer, page_index),
        &field_context,
    );
    let footer_items = crate::page_presentation::resolve_header_footer_items(
        crate::page_presentation::footer_items_for_page(header_footer, page_index),
        &field_context,
    );
    // Header/footer bands are page-local (independent of the printable-content
    // margin offset used for regions): the header sits in the top margin and
    // the footer in the bottom margin.
    let header_band = Rect::new(0.0, 0.0, page_width, margins.top);
    let footer_band = Rect::new(
        0.0,
        page_height - margins.bottom,
        page_width,
        margins.bottom,
    );
    let base_font_size = crate::page_presentation::HEADER_FOOTER_FONT_SIZE_PT;
    let measurer = PdfRichTextMeasurer { fonts };
    let mut draw_items = |items: &[crate::page_presentation::ResolvedHeaderFooterParagraph],
                          band: Rect,
                          header: bool|
     -> Result<(), ExportError> {
        if items.is_empty() {
            return Ok(());
        }
        let placed = crate::page_presentation::layout_header_footer_band(
            items,
            &band,
            header,
            margins.left,
            margins.right,
            &measurer,
        );
        let mut clip_builder = PathBuilder::new();
        clip_builder.move_to(band.x, band.y);
        clip_builder.line_to(band.right(), band.y);
        clip_builder.line_to(band.right(), band.bottom());
        clip_builder.line_to(band.x, band.bottom());
        clip_builder.close();
        let clipped = if let Some(path) = clip_builder.finish() {
            surface.push_clip_path(&path, &FillRule::NonZero);
            true
        } else {
            false
        };
        let result = (|| -> Result<(), ExportError> {
            for cell in &placed {
                let paragraph = &items[cell.paragraph];
                let math = crate::page_presentation::resolved_math_styles(paragraph);
                match &cell.content {
                    HeaderFooterCellContent::Text(layout) => {
                        for line in &layout.lines {
                            let baseline = cell.y + line.baseline;
                            for segment in &line.segments {
                                let (text, style, url) = match &segment.kind {
                                    RichTextSegmentKind::Text {
                                        text, style, url, ..
                                    } => (text, style, url),
                                    RichTextSegmentKind::EmbeddedMath { id, statement, .. } => {
                                        draw_header_footer_math(
                                            surface,
                                            fonts,
                                            budget,
                                            statement,
                                            math.get(id).map(|(_, style)| style),
                                            Point {
                                                x: cell.x + segment.x + EMBEDDED_MATH_PAD_X,
                                                y: cell.y + segment.baseline,
                                            },
                                        )?;
                                        continue;
                                    }
                                };
                                if text.is_empty() {
                                    continue;
                                }
                                let x = cell.x + segment.x;
                                if let Some(highlight) = style.highlight.as_deref()
                                    && let Some([r, g, b, a]) = parse_html_color(highlight)
                                    && a > 0
                                {
                                    budget.record_op()?;
                                    fill_rect(
                                        surface,
                                        Rect::new(
                                            x,
                                            baseline - segment.font_size * 0.95,
                                            segment.visual_width(),
                                            segment.font_size * 1.25,
                                        ),
                                        DocColor::rgba(r, g, b, a),
                                    );
                                }
                                let color = text_run_color(
                                    style,
                                    if url.is_some() {
                                        COLORS.link
                                    } else {
                                        COLORS.ink
                                    },
                                );
                                for (chunk_dx, chunk) in segment.justified_chunks() {
                                    draw_styled_pdf_text(
                                        surface,
                                        fonts,
                                        StyledTextSpec {
                                            x: x + chunk_dx,
                                            baseline,
                                            text: chunk,
                                            family: style.font_family.as_deref(),
                                            font_size: segment.font_size,
                                            bold: style.bold,
                                            italic: style.italic,
                                            color,
                                        },
                                        budget,
                                    )?;
                                }
                                let decoration_width = (segment.font_size * 0.06).max(0.6);
                                if style.underline || url.is_some() {
                                    budget.record_op()?;
                                    draw_line(
                                        surface,
                                        Point {
                                            x,
                                            y: baseline + segment.font_size * 0.13,
                                        },
                                        Point {
                                            x: x + segment.visual_width(),
                                            y: baseline + segment.font_size * 0.13,
                                        },
                                        decoration_width,
                                        color,
                                    );
                                }
                                if style.strikethrough {
                                    budget.record_op()?;
                                    draw_line(
                                        surface,
                                        Point {
                                            x,
                                            y: baseline - segment.font_size * 0.28,
                                        },
                                        Point {
                                            x: x + segment.visual_width(),
                                            y: baseline - segment.font_size * 0.28,
                                        },
                                        decoration_width,
                                        color,
                                    );
                                }
                            }
                        }
                    }
                    HeaderFooterCellContent::Inline(rects) => {
                        for (run, rect) in paragraph.runs.iter().zip(rects) {
                            if let Some(image) = run.image() {
                                if let Ok(bytes) = crate::document_regions::image_content_bytes(
                                    image,
                                    context.image_base_dir.as_deref(),
                                ) {
                                    draw_pdf_image(
                                        surface,
                                        &bytes,
                                        rect.x,
                                        rect.y,
                                        rect.width,
                                        rect.height,
                                    );
                                }
                            } else if let Some(text) = run.display_text() {
                                draw_text_line(
                                    surface,
                                    fonts,
                                    budget,
                                    rect.x,
                                    rect.y + base_font_size * 0.8,
                                    &text,
                                    base_font_size,
                                    false,
                                    COLORS.ink,
                                )?;
                            }
                        }
                    }
                }
            }
            Ok(())
        })();
        if clipped {
            surface.pop();
        }
        result
    };
    draw_items(&header_items, header_band, true)?;
    draw_items(&footer_items, footer_band, false)?;
    Ok(())
}

/// Export a worksheet with document regions, images, tables, solve blocks and
/// dynamic headers/footers to PDF bytes.
#[allow(clippy::too_many_arguments)]
pub fn export_pdf_with_presentation(
    title: &str,
    pages: &[Page],
    regions: &[RegionDisplay],
    document_regions: &[DocumentRegionDisplay],
    header_footer: &HeaderFooterSet,
    context: &HeaderFooterExportContext,
    selection: PageSelection,
    setup: Option<&PageSetup>,
) -> Result<Vec<u8>, ExportError> {
    let page_indices = selected_page_indices(pages.len(), selection)?;
    if regions.len() + document_regions.len() > MAX_EXPORT_REGIONS {
        return Err(ExportError::TooManyRegions {
            limit: MAX_EXPORT_REGIONS,
        });
    }
    // Preflight text weight before layout allocations.
    let mut preflight_text_bytes = 0usize;
    let mut add_text = |bytes: usize| -> Result<(), ExportError> {
        preflight_text_bytes = preflight_text_bytes.saturating_add(bytes);
        if preflight_text_bytes > MAX_EXPORT_TEXT_BYTES {
            return Err(ExportError::TooMuchText {
                limit: MAX_EXPORT_TEXT_BYTES,
            });
        }
        Ok(())
    };
    for region in regions {
        if !page_selected(selection, region.page, pages.len()) {
            continue;
        }
        let bytes = match &region.kind {
            RegionDisplayKind::Math { source, .. } => source.len(),
            RegionDisplayKind::Text { text, .. } => text.len(),
            RegionDisplayKind::RichText { document, .. } => document.plain_text().len(),
            RegionDisplayKind::Plot { render, .. } => render
                .scene
                .ops
                .iter()
                .map(|op| match op {
                    PlotDrawOp::Text { text, .. } => text.len(),
                    _ => 0,
                })
                .sum::<usize>()
                .saturating_add(render.error.as_ref().map_or(0, String::len)),
        };
        add_text(bytes)?;
    }
    for region in document_regions {
        if !page_selected(selection, region.page, pages.len()) {
            continue;
        }
        match &region.kind {
            DocumentRegionKind::Table { table } => {
                for column in &table.columns {
                    add_text(column.name.len() + column.unit.as_deref().map_or(0, str::len))?;
                }
                add_text(table.rows.len() * table.columns.len() * 8)?;
            }
            DocumentRegionKind::SolveBlock { sections, result } => {
                for line in sections
                    .guesses
                    .iter()
                    .chain(sections.constraints.iter())
                    .chain(sections.solver.iter())
                {
                    add_text(line.len())?;
                }
                if let Some(result) = result {
                    match result {
                        Ok(eval) => add_text(eval.result_text.len())?,
                        Err(error) => add_text(error.len())?,
                    }
                }
            }
            DocumentRegionKind::Include { path, status } => {
                add_text(path.len())?;
                add_text(status.summary().len())?;
            }
            DocumentRegionKind::Control { control, error } => {
                add_text(control.label.len())?;
                add_text(control.variable.len())?;
                add_text(control.value_readout().len())?;
                if let Some(error) = error {
                    add_text(error.len())?;
                }
            }
            DocumentRegionKind::Area { .. } | DocumentRegionKind::Image { .. } => {}
        }
    }
    let sanitized_setup = setup.map(PageSetup::sanitized);
    let setup_dimensions = sanitized_setup.map(|setup| setup.page_dimensions_pt());
    // Regions and document regions are stored in page-local points from the
    // page's top-left corner; the page setup supplies the page box and
    // header/footer margins, never an additional content offset.
    let content_offset = Point::default();
    let margins = context
        .page_margins
        .or_else(|| sanitized_setup.map(|setup| setup.margins))
        .unwrap_or(Margins::uniform(crate::page_setup::DEFAULT_MARGIN_PT));
    for &page_index in &page_indices {
        let (width, height) = match setup_dimensions {
            Some((width, height)) => (width, height),
            None => (pages[page_index].width, pages[page_index].height),
        };
        if !valid_page_dimension(width) || !valid_page_dimension(height) {
            return Err(ExportError::InvalidPage {
                page: page_index,
                width,
                height,
            });
        }
        let page_context = crate::page_presentation::HeaderFooterContext::new(
            header_footer,
            page_index,
            pages.len(),
            context.file_name.clone(),
            context.file_path.clone(),
            context.saved_date.clone(),
        );
        for item in crate::page_presentation::resolve_header_footer_items(
            crate::page_presentation::header_items_for_page(header_footer, page_index),
            &page_context,
        )
        .iter()
        .chain(
            crate::page_presentation::resolve_header_footer_items(
                crate::page_presentation::footer_items_for_page(header_footer, page_index),
                &page_context,
            )
            .iter(),
        ) {
            if let Some(text) = item.display_text() {
                add_text(text.len())?;
            }
        }
    }

    let fonts = PdfFonts::shared()?;
    let mut document = PdfDocument::new();
    let mut metadata = Metadata::new()
        .creator("Mathcrab".to_string())
        .producer("Mathcrab PDF export (krilla)".to_string())
        .description(
            "Vector worksheet export with embedded subset fonts. Liberation Sans is licensed under the SIL Open Font License 1.1; the license notice is embedded as an attachment."
                .to_string(),
        )
        .keywords(vec![
            "Mathcrab".to_string(),
            "worksheet".to_string(),
            "vector".to_string(),
        ]);
    if !title.trim().is_empty() {
        metadata = metadata.title(title.to_string());
    }
    document.set_metadata(metadata);
    let _ = document.embed_file(EmbeddedFile {
        path: EMBEDDED_LICENSE_FILE_NAME.to_string(),
        mime_type: MimeType::new("text/plain"),
        description: Some(
            "SIL Open Font License 1.1 notice for the embedded Liberation Sans fonts".to_string(),
        ),
        association_kind: AssociationKind::Supplement,
        data: FONT_LICENSE_TEXT.as_bytes().into(),
        modification_date: Some(DateTime::new(2024).month(1).day(1)),
        compress: Some(true),
        location: None,
    });

    enum PageItem<'a> {
        Region(&'a RegionDisplay),
        Document(&'a DocumentRegionDisplay),
    }
    let blocks = regions
        .iter()
        .map(|region| (region.id, region.page, region.pos));
    let containers = document_regions
        .iter()
        .map(|region| (region.id, region.page, region.pos));
    let places = blocks
        .chain(containers)
        .filter_map(|(id, page, pos)| {
            let page = page_indices.iter().position(|&index| index == page)?;
            let point = PdfPoint::from_xy(finite_or_zero(pos.x), finite_or_zero(pos.y));
            Some((id, (page, point)))
        })
        .collect();
    let mut budget = ExportBudget::default();
    for page_index in page_indices {
        let (width, height) = match setup_dimensions {
            Some((width, height)) => (width, height),
            None => (pages[page_index].width, pages[page_index].height),
        };
        let settings = PageSettings::from_wh(width, height).ok_or(ExportError::InvalidPage {
            page: page_index,
            width,
            height,
        })?;
        let mut page_writer = document.start_page_with(settings);
        let mut links = Vec::new();
        {
            let mut surface = page_writer.surface();
            // The print is black, so a dark page stays blank paper.
            if let Some([r, g, b]) = context.page_background.filter(|&[r, g, b]| {
                readable_ink(&format!("#{r:02x}{g:02x}{b:02x}")) == Some([0; 3])
            }) {
                let paper = Rect::new(0.0, 0.0, width, height);
                fill_rect(&mut surface, paper, DocColor::rgb(r, g, b));
            }
            draw_page_header_footer(
                &mut surface,
                &fonts,
                &mut budget,
                header_footer,
                context,
                page_index,
                pages.len(),
                width,
                height,
                margins,
            )?;
            let mut items: Vec<(u8, f32, f32, u64, PageItem<'_>)> = Vec::new();
            for region in regions.iter().filter(|region| region.page == page_index) {
                items.push((
                    3,
                    finite_or_zero(region.pos.y),
                    finite_or_zero(region.pos.x),
                    region.id,
                    PageItem::Region(region),
                ));
            }
            for region in document_regions
                .iter()
                .filter(|region| region.page == page_index)
            {
                let z = match region.kind {
                    DocumentRegionKind::Area { .. } => 0,
                    _ => 1,
                };
                items.push((
                    z,
                    finite_or_zero(region.pos.y),
                    finite_or_zero(region.pos.x),
                    region.id,
                    PageItem::Document(region),
                ));
            }
            items.sort_by(|a, b| {
                a.0.cmp(&b.0)
                    .then(a.1.total_cmp(&b.1))
                    .then(a.2.total_cmp(&b.2))
                    .then(a.3.cmp(&b.3))
            });
            for (_, _, _, _, item) in items {
                match item {
                    PageItem::Region(region) => {
                        draw_region(
                            &mut surface,
                            &fonts,
                            region,
                            &mut budget,
                            content_offset,
                            &mut links,
                        )?;
                    }
                    PageItem::Document(region) => {
                        draw_document_region(
                            &mut surface,
                            &fonts,
                            region,
                            &mut budget,
                            content_offset,
                            context,
                        )?;
                    }
                }
            }
            surface.finish();
        }
        add_links(&mut page_writer, links, &context.link_targets, &places);
        page_writer.finish();
    }
    let bytes = document.finish()?;
    Ok(bytes)
}

/// Build a presentation PDF and write it atomically to `path`.
#[allow(clippy::too_many_arguments)]
pub fn export_pdf_with_presentation_to_path(
    path: &Path,
    title: &str,
    pages: &[Page],
    regions: &[RegionDisplay],
    document_regions: &[DocumentRegionDisplay],
    header_footer: &HeaderFooterSet,
    context: &HeaderFooterExportContext,
    selection: PageSelection,
    setup: Option<&PageSetup>,
) -> Result<ExportReport, ExportError> {
    let page_count = selected_page_count(pages.len(), selection)?;
    let bytes = export_pdf_with_presentation(
        title,
        pages,
        regions,
        document_regions,
        header_footer,
        context,
        selection,
        setup,
    )?;
    write_bytes_atomic(path, &bytes)?;
    Ok(ExportReport {
        page_count,
        bytes: bytes.len(),
    })
}

/// Export a worksheet's pages to PDF bytes without an editor session.
pub fn export_worksheet_pdf(
    worksheet: &Worksheet,
    selection: PageSelection,
) -> Result<Vec<u8>, ExportError> {
    let displays = crate::domain::worksheet_displays(
        worksheet,
        Margins::uniform(crate::page_setup::DEFAULT_MARGIN_PT),
    );
    let context = HeaderFooterExportContext::for_worksheet(worksheet, None);
    export_pdf_with_presentation(
        &worksheet.title,
        &worksheet.pages,
        &displays.regions,
        &displays.document_regions,
        &worksheet.header_footer,
        &context,
        selection,
        None,
    )
}

/// Export a worksheet using an [`EditorSession`]'s live sources and results.
pub fn export_worksheet_with_editor_pdf(
    worksheet: &Worksheet,
    editor: &EditorSession,
    selection: PageSelection,
) -> Result<Vec<u8>, ExportError> {
    let displays = crate::domain::worksheet_displays_with_editor(
        worksheet,
        editor,
        Margins::uniform(crate::page_setup::DEFAULT_MARGIN_PT),
    );
    let context = HeaderFooterExportContext::for_worksheet(worksheet, None);
    export_pdf_with_presentation(
        &worksheet.title,
        &worksheet.pages,
        &displays.regions,
        &displays.document_regions,
        &worksheet.header_footer,
        &context,
        selection,
        None,
    )
}

/// Build a PDF from laid-out regions and write it atomically to `path`.
///
/// The PDF is completely serialized in memory before the target is touched.
/// On success [`ExportReport`] describes the page count and byte size; on
/// failure any temporary sibling file is removed and the previous target file
/// (if any) is left untouched.
pub fn export_pdf_to_path(
    path: &Path,
    title: &str,
    pages: &[Page],
    regions: &[RegionDisplay],
    selection: PageSelection,
) -> Result<ExportReport, ExportError> {
    let page_count = selected_page_count(pages.len(), selection)?;
    let bytes = export_pdf_from_regions(title, pages, regions, selection)?;
    write_bytes_atomic(path, &bytes)?;
    Ok(ExportReport {
        page_count,
        bytes: bytes.len(),
    })
}

/// Build a PDF with an explicit [`PageSetup`] and write it atomically.
///
/// Equivalent to [`export_pdf_to_path`] but uses the supplied page size,
/// orientation and margins for the PDF page box and layout offset.
pub fn export_pdf_to_path_with_setup(
    path: &Path,
    title: &str,
    pages: &[Page],
    regions: &[RegionDisplay],
    selection: PageSelection,
    setup: &PageSetup,
) -> Result<ExportReport, ExportError> {
    let page_count = selected_page_count(pages.len(), selection)?;
    let bytes = export_pdf_from_regions_with_setup(title, pages, regions, selection, setup)?;
    write_bytes_atomic(path, &bytes)?;
    Ok(ExportReport {
        page_count,
        bytes: bytes.len(),
    })
}

/// Export a worksheet to a PDF file atomically.
pub fn export_worksheet_pdf_to_path(
    path: &Path,
    worksheet: &Worksheet,
    selection: PageSelection,
) -> Result<ExportReport, ExportError> {
    let displays = crate::domain::worksheet_displays(
        worksheet,
        Margins::uniform(crate::page_setup::DEFAULT_MARGIN_PT),
    );
    let context = HeaderFooterExportContext::for_worksheet(worksheet, None);
    export_pdf_with_presentation_to_path(
        path,
        &worksheet.title,
        &worksheet.pages,
        &displays.regions,
        &displays.document_regions,
        &worksheet.header_footer,
        &context,
        selection,
        None,
    )
}

/// Export a worksheet with live editor content to a PDF file atomically.
pub fn export_worksheet_with_editor_pdf_to_path(
    path: &Path,
    worksheet: &Worksheet,
    editor: &EditorSession,
    selection: PageSelection,
) -> Result<ExportReport, ExportError> {
    let displays = crate::domain::worksheet_displays_with_editor(
        worksheet,
        editor,
        Margins::uniform(crate::page_setup::DEFAULT_MARGIN_PT),
    );
    let context = HeaderFooterExportContext::for_worksheet(worksheet, None);
    export_pdf_with_presentation_to_path(
        path,
        &worksheet.title,
        &worksheet.pages,
        &displays.regions,
        &displays.document_regions,
        &worksheet.header_footer,
        &context,
        selection,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::evaluate_worksheet;
    use mathcrab_core::{BinOp, Expr, Statement};
    use mathcrab_document::{Position, RegionKind};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

    fn temp_path(label: &str) -> std::path::PathBuf {
        let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "mathcrab-pdf-unit-{}-{label}-{id}.pdf",
            std::process::id()
        ))
    }

    fn sample_worksheet() -> Worksheet {
        let mut ws = Worksheet::new("Unit export");
        ws.add(
            Position { x: 40.0, y: 50.0 },
            RegionKind::Math(Statement::Define {
                name: "F".into(),
                expr: Expr::Number(4.0),
            }),
        );
        ws.add(
            Position { x: 40.0, y: 90.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Ident("F".into())),
                rhs: Box::new(Expr::Number(2.0)),
            })),
        );
        ws.add(
            Position { x: 40.0, y: 150.0 },
            RegionKind::Text("Plain notes".into()),
        );
        ws
    }

    #[test]
    fn bundled_fonts_parse_and_license_is_ofl() {
        let fonts = PdfFonts::shared().expect("bundled fonts must load");
        assert!(fonts.sans(false, false).metrics().has_glyph('A'));
        assert!(FONT_LICENSE_TEXT.contains("SIL OPEN FONT LICENSE"));
        assert!(FONT_LICENSE_TEXT.contains("Liberation"));
    }

    #[test]
    fn page_selection_validates_bounds_and_limits() {
        assert!(matches!(
            selected_page_indices(0, PageSelection::AllPages),
            Err(ExportError::NoPages)
        ));
        assert!(matches!(
            selected_page_indices(2, PageSelection::SinglePage(2)),
            Err(ExportError::PageOutOfRange {
                requested: 2,
                available: 2
            })
        ));
        assert_eq!(selected_page_count(3, PageSelection::AllPages).unwrap(), 3);
        assert_eq!(
            selected_page_count(3, PageSelection::SinglePage(1)).unwrap(),
            1
        );
        let too_many = vec![Page::default(); MAX_EXPORT_PAGES + 1];
        assert!(matches!(
            export_pdf_from_regions("", &too_many, &[], PageSelection::AllPages),
            Err(ExportError::TooManyPages { .. })
        ));
    }

    #[test]
    fn export_is_deterministic_and_handles_regions_out_of_order() {
        let ws = sample_worksheet();
        let first = export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap();
        let second = export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap();
        assert!(first.starts_with(b"%PDF"));
        assert_eq!(first, second, "same worksheet exports identical bytes");

        let mut regions = evaluate_worksheet(&ws);
        regions.reverse();
        let reordered =
            export_pdf_from_regions(&ws.title, &ws.pages, &regions, PageSelection::AllPages)
                .unwrap();
        assert_eq!(
            first, reordered,
            "region slice order must not affect reading-order output"
        );
    }

    #[test]
    fn invalid_pages_and_budget_limits_return_errors() {
        let ws = sample_worksheet();
        let invalid = vec![Page {
            width: f32::NAN,
            height: 792.0,
        }];
        let regions = evaluate_worksheet(&ws);
        assert!(matches!(
            export_pdf_from_regions("bad", &invalid, &regions, PageSelection::AllPages),
            Err(ExportError::InvalidPage { page: 0, .. })
        ));
        let zero = vec![Page {
            width: 0.0,
            height: 792.0,
        }];
        assert!(matches!(
            export_pdf_from_regions("bad", &zero, &regions, PageSelection::AllPages),
            Err(ExportError::InvalidPage { page: 0, .. })
        ));

        let mut budget = ExportBudget {
            ops: MAX_EXPORT_DRAW_OPS,
            text_bytes: 0,
        };
        assert!(matches!(
            budget.record_op(),
            Err(ExportError::TooManyDrawOps { .. })
        ));
        let mut budget = ExportBudget {
            ops: 0,
            text_bytes: MAX_EXPORT_TEXT_BYTES,
        };
        assert!(matches!(
            budget.record_text("x"),
            Err(ExportError::TooMuchText { .. })
        ));
    }

    #[test]
    fn explicit_page_setup_is_deterministic_and_does_not_mutate_pages() {
        use crate::page_setup::{PageOrientation, PageSize};
        let ws = sample_worksheet();
        let regions = evaluate_worksheet(&ws);
        let pages_before = ws.pages.clone();
        let setup = PageSetup {
            size: PageSize::A4,
            orientation: PageOrientation::Landscape,
            ..PageSetup::default()
        };
        let first = export_pdf_from_regions_with_setup(
            &ws.title,
            &ws.pages,
            &regions,
            PageSelection::AllPages,
            &setup,
        )
        .unwrap();
        let second = export_pdf_from_regions_with_setup(
            &ws.title,
            &ws.pages,
            &regions,
            PageSelection::AllPages,
            &setup,
        )
        .unwrap();
        assert!(first.starts_with(b"%PDF"));
        assert_eq!(first, second, "setup export is deterministic");
        assert_eq!(
            ws.pages, pages_before,
            "export never mutates document pages"
        );

        let no_margins = PageSetup {
            margins: crate::page_setup::Margins::uniform(0.0),
            ..setup
        };
        let with_margins = export_pdf_from_regions_with_setup(
            &ws.title,
            &ws.pages,
            &regions,
            PageSelection::AllPages,
            &no_margins,
        )
        .unwrap();
        assert_ne!(
            with_margins, first,
            "margins offset exported page-local geometry"
        );
    }

    #[test]
    fn oversized_text_is_rejected_before_layout() {
        let oversized = "a".repeat(MAX_EXPORT_TEXT_BYTES + 1);
        let regions = vec![RegionDisplay {
            id: 0,
            page: 0,
            pos: Position::default(),
            bounds: crate::domain::Size {
                width: 400.0,
                height: 20.0,
            },
            kind: RegionDisplayKind::Text {
                text: oversized,
                editing: false,
            },
        }];
        assert!(matches!(
            export_pdf_from_regions(
                "huge text",
                &[Page::default()],
                &regions,
                PageSelection::AllPages
            ),
            Err(ExportError::TooMuchText { .. })
        ));
    }

    #[test]
    fn empty_worksheet_exports_blank_page_and_invalid_path_fails_cleanly() {
        let ws = Worksheet::new("Blank");
        let bytes = export_worksheet_pdf(&ws, PageSelection::AllPages).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
        assert!(bytes.ends_with(b"%%EOF\n") || bytes.ends_with(b"%%EOF"));

        let dir = temp_path("directory");
        std::fs::create_dir_all(&dir).unwrap();
        let report = export_worksheet_pdf_to_path(&dir, &ws, PageSelection::AllPages);
        assert!(matches!(report, Err(ExportError::Io(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
