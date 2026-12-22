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

use std::fmt;
use std::io;
use std::path::Path;

use krilla::Data as PdfData;
use krilla::Document as PdfDocument;
use krilla::action::{Action, LinkAction};
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::color::rgb;
use krilla::embed::{AssociationKind, EmbeddedFile, MimeType};
use krilla::error::KrillaError;
use krilla::geom::Transform as PdfTransform;
use krilla::geom::{PathBuilder, Point as PdfPoint, Rect as PdfRect};
use krilla::image::Image as PdfImage;
use krilla::metadata::{DateTime, Metadata};
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{Fill, FillRule, LineCap, LineJoin, Stroke, StrokeDash};
use krilla::surface::Surface;
use krilla::text::{Font, TextDirection};
use mathcrab_document::{HeaderFooterSet, Page, Worksheet};
use mathcrab_plot::{
    Color as PlotColor, LineStyle as PlotLineStyle, PlotDrawOp, SymbolKind as PlotSymbolKind,
    TextAnchor as PlotTextAnchor, measure_text as measure_plot_text,
};
use mathcrab_render::{
    Baseline, Height, LayoutOptions, LayoutStyle, Metrics, TextShaper, TextStyle, Width,
    layout_statement_with_options,
};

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

use crate::document_io::write_bytes_atomic;
use crate::page_setup::{Margins, PageSetup};

use crate::document_regions::{DocumentRegionDisplay, DocumentRegionKind};
use crate::domain::{
    EvalOutcome, MATH_FONT_SIZE, REGION_PADDING, RegionDisplay, RegionDisplayKind, TEXT_FONT_SIZE,
    TEXT_LINE_HEIGHT, math_lines_for,
};
use crate::formatting::{embedded_result_layout, formatted_result_layout, layout_equals_result};
use crate::render_bridge::{DrawOp, Point, Rect, layout_to_draw_ops, math_layout_to_draw_ops};
use crate::rich_text_editor::{
    EMBEDDED_MATH_PAD_X, EMBEDDED_MATH_RESULT_GAP, EmbeddedMathMetrics, RichTextLayoutOptions,
    RichTextSegmentKind, layout_rich_text, parse_html_color,
};
use crate::session::EditorSession;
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
    regular: TrueTypeMetrics,
    italic: TrueTypeMetrics,
    bold: TrueTypeMetrics,
    bold_italic: TrueTypeMetrics,
}

fn bundled_math_fallback_metrics() -> &'static TrueTypeMetrics {
    use std::sync::OnceLock;
    static FALLBACK: OnceLock<TrueTypeMetrics> = OnceLock::new();
    FALLBACK.get_or_init(|| {
        TrueTypeMetrics::parse(MATH_FALLBACK_BYTES)
            .expect("bundled Noto Sans Math fallback metrics")
    })
}

fn bundled_math_metrics() -> &'static BundledMathMetrics {
    use std::sync::OnceLock;
    static METRICS: OnceLock<BundledMathMetrics> = OnceLock::new();
    METRICS.get_or_init(|| BundledMathMetrics {
        regular: TrueTypeMetrics::parse(MATH_FONT_REGULAR_BYTES)
            .expect("bundled Liberation Serif regular metrics"),
        italic: TrueTypeMetrics::parse(MATH_FONT_ITALIC_BYTES)
            .expect("bundled Liberation Serif italic metrics"),
        bold: TrueTypeMetrics::parse(MATH_FONT_BOLD_BYTES)
            .expect("bundled Liberation Serif bold metrics"),
        bold_italic: TrueTypeMetrics::parse(MATH_FONT_BOLD_ITALIC_BYTES)
            .expect("bundled Liberation Serif bold-italic metrics"),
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
        let fallback = bundled_math_fallback_metrics();
        let mut width = 0.0_f32;
        for ch in text.chars() {
            let primary_face = if face.glyph_id(ch as u32) == 0 {
                fallback
            } else {
                face
            };
            width += primary_face.measure_width(&ch.to_string(), font_size);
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

/// Minimal TrueType advance-width parser for the bundled Liberation Sans
/// faces.
///
/// The PDF writer exposes glyph outlines and shaping but not public advance
/// widths, so export layout reads `head`, `hhea`, `hmtx` and `cmap` directly
/// from the same static TrueType bytes. This keeps PDF rich-text wrapping and
/// run placement aligned with the actual embedded glyph metrics without adding
/// a dependency.
#[derive(Debug, Clone)]
struct TrueTypeMetrics {
    data: &'static [u8],
    units_per_em: f32,
    hmtx_offset: usize,
    number_of_hmetrics: u16,
    cmap: CmapMetrics,
}

#[derive(Debug, Clone)]
enum CmapMetrics {
    /// Format 4 segment mapping (BMP Unicode).
    Format4 {
        seg_count: usize,
        end_codes: usize,
        start_codes: usize,
        id_deltas: usize,
        id_range_offsets: usize,
    },
    /// Format 12 grouped mapping (full Unicode).
    Format12 { groups: Vec<(u32, u32, u32)> },
    /// Unsupported/empty mapping: every character maps to glyph 0.
    None,
}

fn ttf_u16(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..offset + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn ttf_u32(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

impl TrueTypeMetrics {
    fn parse(data: &'static [u8]) -> Option<Self> {
        let num_tables = ttf_u16(data, 4)? as usize;
        let mut head = None;
        let mut hhea = None;
        let mut hmtx = None;
        let mut cmap = None;
        for index in 0..num_tables {
            let record = 12 + index * 16;
            let tag = data.get(record..record + 4)?;
            let offset = ttf_u32(data, record + 8)? as usize;
            match tag {
                b"head" => head = Some(offset),
                b"hhea" => hhea = Some(offset),
                b"hmtx" => hmtx = Some(offset),
                b"cmap" => cmap = Some(offset),
                _ => {}
            }
        }
        let head = head?;
        let hhea = hhea?;
        let hmtx_offset = hmtx?;
        let cmap_offset = cmap?;
        let units_per_em = f32::from(ttf_u16(data, head + 18)?);
        let number_of_hmetrics = ttf_u16(data, hhea + 34)?;
        let cmap_metrics = Self::parse_cmap(data, cmap_offset)?;
        Some(Self {
            data,
            units_per_em: if units_per_em > 0.0 {
                units_per_em
            } else {
                1000.0
            },
            hmtx_offset,
            number_of_hmetrics,
            cmap: cmap_metrics,
        })
    }

    fn parse_cmap(data: &[u8], cmap_offset: usize) -> Option<CmapMetrics> {
        let num_tables = ttf_u16(data, cmap_offset + 2)? as usize;
        let mut format4 = None;
        let mut format12 = None;
        for index in 0..num_tables {
            let record = cmap_offset + 4 + index * 8;
            let platform = ttf_u16(data, record)?;
            let encoding = ttf_u16(data, record + 2)?;
            let relative = ttf_u32(data, record + 4)? as usize;
            let subtable = cmap_offset + relative;
            let format = ttf_u16(data, subtable)?;
            let unicode = platform == 0 || (platform == 3 && matches!(encoding, 1 | 10));
            if !unicode {
                continue;
            }
            if format == 12 {
                format12 = Some(subtable);
            } else if format == 4 {
                format4 = Some(subtable);
            }
        }
        if let Some(subtable) = format12
            && let Some(metrics) = Self::parse_cmap12(data, subtable)
        {
            return Some(metrics);
        }
        if let Some(subtable) = format4
            && let Some(metrics) = Self::parse_cmap4(data, subtable)
        {
            return Some(metrics);
        }
        Some(CmapMetrics::None)
    }

    fn parse_cmap4(data: &[u8], subtable: usize) -> Option<CmapMetrics> {
        let seg_count_x2 = ttf_u16(data, subtable + 6)? as usize;
        let seg_count = seg_count_x2 / 2;
        let end_codes = subtable + 14;
        let start_codes = end_codes + seg_count * 2 + 2;
        let id_deltas = start_codes + seg_count * 2;
        let id_range_offsets = id_deltas + seg_count * 2;
        // Validate table bounds.
        ttf_u16(data, id_range_offsets + seg_count * 2 - 2)?;
        Some(CmapMetrics::Format4 {
            seg_count,
            end_codes,
            start_codes,
            id_deltas,
            id_range_offsets,
        })
    }

    fn parse_cmap12(data: &[u8], subtable: usize) -> Option<CmapMetrics> {
        let num_groups = ttf_u32(data, subtable + 12)? as usize;
        if num_groups > 65_536 {
            return None;
        }
        let mut groups = Vec::with_capacity(num_groups);
        for index in 0..num_groups {
            let base = subtable + 16 + index * 12;
            let start = ttf_u32(data, base)?;
            let end = ttf_u32(data, base + 4)?;
            let start_glyph = ttf_u32(data, base + 8)?;
            groups.push((start, end, start_glyph));
        }
        Some(CmapMetrics::Format12 { groups })
    }

    fn glyph_id(&self, code: u32) -> u32 {
        match &self.cmap {
            CmapMetrics::Format12 { groups } => {
                for &(start, end, start_glyph) in groups {
                    if code >= start && code <= end {
                        return start_glyph + (code - start);
                    }
                }
                0
            }
            CmapMetrics::Format4 {
                seg_count,
                end_codes,
                start_codes,
                id_deltas,
                id_range_offsets,
            } => {
                if code > 0xFFFF {
                    return 0;
                }
                let code = code as u16;
                for index in 0..*seg_count {
                    let end = ttf_u16(self.data, end_codes + index * 2).unwrap_or(0);
                    if code <= end {
                        let start = ttf_u16(self.data, start_codes + index * 2).unwrap_or(0);
                        if code < start {
                            return 0;
                        }
                        let delta = ttf_u16(self.data, id_deltas + index * 2).unwrap_or(0);
                        let range_offset =
                            ttf_u16(self.data, id_range_offsets + index * 2).unwrap_or(0);
                        if range_offset == 0 {
                            return u32::from(code.wrapping_add(delta));
                        }
                        let address = id_range_offsets
                            + index * 2
                            + usize::from(range_offset)
                            + 2 * usize::from(code - start);
                        let glyph = ttf_u16(self.data, address).unwrap_or(0);
                        if glyph == 0 {
                            return 0;
                        }
                        return u32::from(glyph.wrapping_add(delta));
                    }
                }
                0
            }
            CmapMetrics::None => 0,
        }
    }

    fn advance_units(&self, glyph: u32) -> f32 {
        let count = usize::from(self.number_of_hmetrics);
        if count == 0 {
            return 0.0;
        }
        let index = if glyph as usize >= count {
            count - 1
        } else {
            glyph as usize
        };
        f32::from(ttf_u16(self.data, self.hmtx_offset + index * 4).unwrap_or(0))
    }

    fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        if !font_size.is_finite() || font_size <= 0.0 {
            return 0.0;
        }
        let mut units = 0.0_f32;
        for ch in text.chars() {
            let glyph = self.glyph_id(ch as u32);
            units += self.advance_units(glyph);
        }
        units * font_size / self.units_per_em
    }
}

struct PdfRichTextMeasurer<'a> {
    fonts: &'a PdfFonts,
}

impl crate::rich_text_editor::RichTextMeasurer for PdfRichTextMeasurer<'_> {
    fn measure_text(&self, text: &str, font: &crate::rich_text_editor::RunFont<'_>) -> f32 {
        let metrics = if font.bold {
            &self.fonts.bold_metrics
        } else if font.italic {
            &self.fonts.italic_metrics
        } else {
            &self.fonts.regular_metrics
        };
        metrics.measure_width(text, font.size_pt)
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

/// Bundled font faces shared by every page of one export.
///
/// UI/text/plot chrome uses Liberation Sans while math regions use Liberation
/// Serif (regular, italic, bold, bold-italic) so PDF output matches the
/// on-screen Mathcad typography.
struct PdfFonts {
    regular: Font,
    italic: Font,
    bold: Font,
    regular_metrics: TrueTypeMetrics,
    italic_metrics: TrueTypeMetrics,
    bold_metrics: TrueTypeMetrics,
    math_regular: Font,
    math_italic: Font,
    math_bold: Font,
    math_bold_italic: Font,
    math_regular_metrics: TrueTypeMetrics,
    math_italic_metrics: TrueTypeMetrics,
    math_bold_metrics: TrueTypeMetrics,
    math_bold_italic_metrics: TrueTypeMetrics,
    math_fallback: Font,
    math_fallback_metrics: TrueTypeMetrics,
}

impl PdfFonts {
    fn load() -> Result<Self, ExportError> {
        let regular = Font::new(FONT_REGULAR_BYTES.into(), 0)
            .ok_or(ExportError::FontUnavailable { face: "regular" })?;
        let italic = Font::new(FONT_ITALIC_BYTES.into(), 0)
            .ok_or(ExportError::FontUnavailable { face: "italic" })?;
        let bold = Font::new(FONT_BOLD_BYTES.into(), 0)
            .ok_or(ExportError::FontUnavailable { face: "bold" })?;
        let regular_metrics = TrueTypeMetrics::parse(FONT_REGULAR_BYTES)
            .ok_or(ExportError::FontUnavailable { face: "regular" })?;
        let italic_metrics = TrueTypeMetrics::parse(FONT_ITALIC_BYTES)
            .ok_or(ExportError::FontUnavailable { face: "italic" })?;
        let bold_metrics = TrueTypeMetrics::parse(FONT_BOLD_BYTES)
            .ok_or(ExportError::FontUnavailable { face: "bold" })?;
        let math_regular =
            Font::new(MATH_FONT_REGULAR_BYTES.into(), 0).ok_or(ExportError::FontUnavailable {
                face: "math regular",
            })?;
        let math_italic =
            Font::new(MATH_FONT_ITALIC_BYTES.into(), 0).ok_or(ExportError::FontUnavailable {
                face: "math italic",
            })?;
        let math_bold = Font::new(MATH_FONT_BOLD_BYTES.into(), 0)
            .ok_or(ExportError::FontUnavailable { face: "math bold" })?;
        let math_bold_italic = Font::new(MATH_FONT_BOLD_ITALIC_BYTES.into(), 0).ok_or(
            ExportError::FontUnavailable {
                face: "math bold italic",
            },
        )?;
        let math_regular_metrics = TrueTypeMetrics::parse(MATH_FONT_REGULAR_BYTES).ok_or(
            ExportError::FontUnavailable {
                face: "math regular",
            },
        )?;
        let math_italic_metrics =
            TrueTypeMetrics::parse(MATH_FONT_ITALIC_BYTES).ok_or(ExportError::FontUnavailable {
                face: "math italic",
            })?;
        let math_bold_metrics = TrueTypeMetrics::parse(MATH_FONT_BOLD_BYTES)
            .ok_or(ExportError::FontUnavailable { face: "math bold" })?;
        let math_bold_italic_metrics = TrueTypeMetrics::parse(MATH_FONT_BOLD_ITALIC_BYTES).ok_or(
            ExportError::FontUnavailable {
                face: "math bold italic",
            },
        )?;
        let math_fallback =
            Font::new(MATH_FALLBACK_BYTES.into(), 0).ok_or(ExportError::FontUnavailable {
                face: "math fallback",
            })?;
        let math_fallback_metrics =
            TrueTypeMetrics::parse(MATH_FALLBACK_BYTES).ok_or(ExportError::FontUnavailable {
                face: "math fallback",
            })?;
        Ok(Self {
            regular,
            italic,
            bold,
            regular_metrics,
            italic_metrics,
            bold_metrics,
            math_regular,
            math_italic,
            math_bold,
            math_bold_italic,
            math_regular_metrics,
            math_italic_metrics,
            math_bold_metrics,
            math_bold_italic_metrics,
            math_fallback,
            math_fallback_metrics,
        })
    }

    fn math_primary_metrics(&self, italic: bool, bold: bool) -> &TrueTypeMetrics {
        match (bold, italic) {
            (true, true) => &self.math_bold_italic_metrics,
            (true, false) => &self.math_bold_metrics,
            (false, true) => &self.math_italic_metrics,
            (false, false) => &self.math_regular_metrics,
        }
    }

    fn select(&self, italic: bool, bold: bool) -> Font {
        if bold {
            // Only regular, italic and bold sans faces are bundled for text
            // regions; bold-italic runs use the bold face.
            self.bold.clone()
        } else if italic {
            self.italic.clone()
        } else {
            self.regular.clone()
        }
    }

    fn select_math(&self, italic: bool, bold: bool) -> Font {
        match (bold, italic) {
            (true, true) => self.math_bold_italic.clone(),
            (true, false) => self.math_bold.clone(),
            (false, true) => self.math_italic.clone(),
            (false, false) => self.math_regular.clone(),
        }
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

fn black_fill() -> Fill {
    Fill {
        paint: rgb::Color::new(0, 0, 0).into(),
        opacity: NormalizedF32::ONE,
        rule: FillRule::NonZero,
    }
}

fn black_stroke(width: f32) -> Stroke {
    Stroke {
        paint: rgb::Color::new(0, 0, 0).into(),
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

fn draw_rule(surface: &mut Surface<'_>, rect: Rect) {
    draw_colored_rect(surface, rect, rgb::Color::new(0, 0, 0), 1.0);
}

fn draw_colored_rect(surface: &mut Surface<'_>, rect: Rect, color: rgb::Color, opacity: f32) {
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
        surface.set_fill(Some(Fill {
            paint: color.into(),
            opacity: NormalizedF32::new(opacity.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE),
            rule: FillRule::NonZero,
        }));
        surface.set_stroke(None);
        surface.draw_path(&path);
    }
}

fn draw_colored_line(
    surface: &mut Surface<'_>,
    from: Point,
    to: Point,
    width: f32,
    color: rgb::Color,
) {
    if (to.x - from.x).abs() <= 0.0 && (to.y - from.y).abs() <= 0.0 {
        return;
    }
    let mut builder = PathBuilder::new();
    builder.move_to(finite_or_zero(from.x), finite_or_zero(from.y));
    builder.line_to(finite_or_zero(to.x), finite_or_zero(to.y));
    if let Some(path) = builder.finish() {
        surface.set_fill(None);
        surface.set_stroke(Some(Stroke {
            paint: color.into(),
            width: finite_or_zero(width).max(0.5),
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            ..Stroke::default()
        }));
        surface.draw_path(&path);
    }
}

fn draw_polyline(surface: &mut Surface<'_>, points: &[Point], closed: bool, width: f32) {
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
        surface.set_stroke(Some(black_stroke(width)));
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
    /// Optional fill color override (defaults to black).
    color: Option<rgb::Color>,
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
    let fill = if run.muted {
        // 60% black over white matches Prime's 0.6-opacity matrix headings.
        gray_fill(102)
    } else if let Some(color) = run.color {
        Fill {
            paint: color.into(),
            opacity: NormalizedF32::ONE,
            rule: FillRule::NonZero,
        }
    } else {
        black_fill()
    };
    surface.set_fill(Some(fill));
    surface.set_stroke(None);
    let font = if run.math {
        fonts.select_math(run.italic, run.bold)
    } else {
        fonts.select(run.italic, run.bold)
    };
    if run.math && run.rotation_deg.abs() <= 1.0e-6 {
        let primary = fonts.select_math(run.italic, run.bold);
        let primary_metrics = fonts.math_primary_metrics(run.italic, run.bold);
        let fallback_metrics = &fonts.math_fallback_metrics;
        let mut x = finite_or_zero(run.x);
        let mut chunk = String::new();
        let mut chunk_fallback = false;
        let mut flush = |chunk: &mut String, chunk_fallback: bool, x: &mut f32| {
            if chunk.is_empty() {
                return;
            }
            let face = if chunk_fallback {
                fonts.math_fallback.clone()
            } else {
                primary.clone()
            };
            let metrics = if chunk_fallback {
                fallback_metrics
            } else {
                primary_metrics
            };
            surface.draw_text(
                PdfPoint::from_xy(*x, finite_or_zero(run.baseline)),
                face,
                font_size,
                chunk.as_str(),
                false,
                TextDirection::Auto,
            );
            *x += metrics.measure_width(chunk, font_size).max(0.0);
            chunk.clear();
        };
        for ch in run.text.chars() {
            let missing = primary_metrics.glyph_id(ch as u32) == 0
                && fallback_metrics.glyph_id(ch as u32) != 0;
            if !chunk.is_empty() && missing != chunk_fallback {
                flush(&mut chunk, chunk_fallback, &mut x);
            }
            chunk_fallback = missing;
            chunk.push(ch);
        }
        flush(&mut chunk, chunk_fallback, &mut x);
        return Ok(());
    }
    if run.rotation_deg.abs() > 1.0e-6 {
        let width = if run.math {
            fonts
                .math_primary_metrics(run.italic, run.bold)
                .measure_width(run.text, font_size)
        } else {
            measure_plot_text(run.text, f64::from(font_size)).width as f32
        };
        let cx = finite_or_zero(run.x);
        let cy = finite_or_zero(run.baseline);
        surface.push_transform(&PdfTransform::from_translate(cx, cy));
        surface.push_transform(&PdfTransform::from_rotate(run.rotation_deg));
        surface.draw_text(
            PdfPoint::from_xy(-width / 2.0, font_size * 0.3),
            font,
            font_size,
            run.text,
            false,
            TextDirection::Auto,
        );
        surface.pop();
        surface.pop();
    } else {
        surface.draw_text(
            PdfPoint::from_xy(finite_or_zero(run.x), finite_or_zero(run.baseline)),
            font,
            font_size,
            run.text,
            false,
            TextDirection::Auto,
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
    match op {
        DrawOp::TextRun {
            origin,
            baseline,
            text,
            font_size,
            italic,
            bold,
            muted,
            rotation_deg,
            ..
        } => {
            let color = if *muted {
                None
            } else if *italic && *bold {
                Some(rgb::Color::new(0x00, 0x00, 0x8b))
            } else if matches!(text.as_str(), "π" | "∞" | "τ") {
                Some(rgb::Color::new(0x55, 0x6b, 0x2f))
            } else {
                None
            };
            draw_text_run(
                surface,
                fonts,
                TextRunSpec {
                    x: origin.x,
                    baseline: *baseline,
                    text,
                    font_size: *font_size,
                    italic: *italic,
                    bold: *bold,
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
            draw_rule(surface, *rect);
            Ok(())
        }
        DrawOp::Line { from, to, width } => {
            budget.record_op()?;
            draw_polyline(surface, &[*from, *to], false, *width);
            Ok(())
        }
        DrawOp::Polyline {
            points,
            closed,
            width,
        } => {
            budget.record_op()?;
            draw_polyline(surface, points, *closed, *width);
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

fn pdf_color_from_style(
    style: &mathcrab_document::TextRunStyle,
    default: rgb::Color,
) -> (rgb::Color, f32) {
    if let Some(value) = style.color.as_deref()
        && let Some([r, g, b, a]) = parse_html_color(value)
    {
        return (rgb::Color::new(r, g, b), f32::from(a) / 255.0);
    }
    (default, 1.0)
}

struct RichTextViewport<'a> {
    document: &'a mathcrab_document::RichTextDocument,
    outcomes: &'a std::collections::BTreeMap<u64, Option<EvalOutcome>>,
    wrap_width: f32,
    content_origin: Point,
}

fn draw_rich_text_region(
    surface: &mut Surface<'_>,
    fonts: &PdfFonts,
    viewport: &RichTextViewport<'_>,
    budget: &mut ExportBudget,
    links: &mut Vec<ExportLink>,
) -> Result<(), ExportError> {
    let content_origin = viewport.content_origin;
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
        },
    );
    let link_color = rgb::Color::new(0x05, 0x63, 0xC1);
    for line in &layout.lines {
        let baseline = content_origin.y + line.baseline;
        if let Some(marker) = &line.marker {
            let marker_color = rgb::Color::new(0, 0, 0);
            draw_styled_pdf_text(
                surface,
                fonts,
                StyledTextSpec {
                    x: content_origin.x + marker.x,
                    baseline,
                    text: &marker.text,
                    font_size: TEXT_FONT_SIZE,
                    bold: true,
                    italic: false,
                    color: marker_color,
                    opacity: 1.0,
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
                    let x = content_origin.x + segment.x;
                    let segment_baseline = content_origin.y + segment.baseline;
                    let visual_width = segment.visual_width();
                    // Background highlight rectangle.
                    if let Some(highlight) = style.highlight.as_deref()
                        && let Some([r, g, b, a]) = parse_html_color(highlight)
                        && a > 0
                    {
                        budget.record_op()?;
                        draw_colored_rect(
                            surface,
                            Rect::new(
                                x,
                                segment_baseline - segment.font_size * 0.95,
                                visual_width,
                                segment.font_size * 1.25,
                            ),
                            rgb::Color::new(r, g, b),
                            f32::from(a) / 255.0,
                        );
                    }
                    let (color, mut opacity) = pdf_color_from_style(
                        style,
                        if url.is_some() {
                            link_color
                        } else {
                            rgb::Color::new(0, 0, 0)
                        },
                    );
                    if url.is_some() && style.color.is_none() {
                        opacity = 1.0;
                    }
                    for (chunk_dx, chunk) in segment.justified_chunks() {
                        draw_styled_pdf_text(
                            surface,
                            fonts,
                            StyledTextSpec {
                                x: x + chunk_dx,
                                baseline: segment_baseline,
                                text: chunk,
                                font_size: segment.font_size,
                                bold: style.bold,
                                italic: style.italic,
                                color,
                                opacity,
                            },
                            budget,
                        )?;
                    }
                    let decoration_color = if url.is_some() && style.color.is_none() {
                        link_color
                    } else {
                        color
                    };
                    if style.underline || url.is_some() {
                        budget.record_op()?;
                        draw_colored_line(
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
                            decoration_color,
                        );
                    }
                    if style.strikethrough {
                        budget.record_op()?;
                        draw_colored_line(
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
                            decoration_color,
                        );
                    }
                    if let Some(url) = url
                        && !url.starts_with('#')
                    {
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
                    let math_top = content_origin.y + segment.baseline - layout_box.baseline().0;
                    let math_origin = Point {
                        x: content_origin.x + segment.x + EMBEDDED_MATH_PAD_X,
                        y: math_top,
                    };
                    let ops = layout_to_draw_ops(&layout_box, math_origin);
                    for op in &ops {
                        draw_draw_op(surface, fonts, op, budget)?;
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
                                    baseline: content_origin.y + segment.baseline,
                                    text: result,
                                    font_size: TEXT_FONT_SIZE,
                                    italic: false,
                                    bold: false,
                                    muted: false,
                                    rotation_deg: 0.0,
                                    math: false,
                                    color: Some(rgb::Color::new(0xB4, 0x1E, 0x1E)),
                                },
                                budget,
                            )?;
                        } else {
                            let combined =
                                embedded_result_layout(result, &math_style, &MathFontShaper);
                            let baseline = content_origin.y + segment.baseline;
                            let origin = Point {
                                x: result_x,
                                y: baseline - combined.baseline().0,
                            };
                            for op in layout_to_draw_ops(&combined, origin) {
                                draw_draw_op(surface, fonts, &op, budget)?;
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
    font_size: f32,
    bold: bool,
    italic: bool,
    color: rgb::Color,
    opacity: f32,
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
    surface.set_fill(Some(Fill {
        paint: spec.color.into(),
        opacity: NormalizedF32::new(spec.opacity.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE),
        rule: FillRule::NonZero,
    }));
    surface.set_stroke(None);
    surface.draw_text(
        PdfPoint::from_xy(finite_or_zero(spec.x), finite_or_zero(spec.baseline)),
        fonts.select(spec.italic, spec.bold),
        font_size,
        spec.text,
        false,
        TextDirection::Auto,
    );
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
        surface.draw_text(
            PdfPoint::from_xy(offset_x, 0.0),
            fonts.select(false, false),
            font_size,
            text,
            false,
            TextDirection::Auto,
        );
        surface.pop();
        surface.pop();
    } else {
        surface.draw_text(
            PdfPoint::from_xy(x + offset_x, y),
            fonts.select(false, false),
            font_size,
            text,
            false,
            TextDirection::Auto,
        );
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
    let cx = center.x as f32 + origin.x;
    let cy = center.y as f32 + origin.y;
    let r = finite_or_zero(size as f32).max(0.5);
    match symbol {
        PlotSymbolKind::Cross | PlotSymbolKind::Plus => {
            let (a, b) = if symbol == PlotSymbolKind::Cross {
                ((-r, -r, r, r), (-r, r, r, -r))
            } else {
                ((0.0, -r, 0.0, r), (-r, 0.0, r, 0.0))
            };
            for (x1, y1, x2, y2) in [a, b] {
                budget.record_op()?;
                let mut builder = PathBuilder::new();
                builder.move_to(cx + x1, cy + y1);
                builder.line_to(cx + x2, cy + y2);
                if let Some(path) = builder.finish() {
                    surface.set_fill(None);
                    surface.set_stroke(Some(Stroke {
                        paint: plot_paint(color).into(),
                        width: (r * 0.35).max(0.5),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        opacity: plot_opacity(color),
                        ..Stroke::default()
                    }));
                    surface.draw_path(&path);
                }
            }
            Ok(())
        }
        PlotSymbolKind::Circle => {
            budget.record_op()?;
            let points: Vec<(f32, f32)> = (0..16)
                .map(|index| {
                    let angle = std::f32::consts::TAU * index as f32 / 16.0;
                    (cx + r * angle.cos(), cy + r * angle.sin())
                })
                .collect();
            let mut builder = PathBuilder::new();
            push_polygon_path(&mut builder, &points);
            if let Some(path) = builder.finish() {
                surface.set_fill(Some(plot_fill(color)));
                surface.set_stroke(None);
                surface.draw_path(&path);
            }
            Ok(())
        }
        PlotSymbolKind::Square => {
            budget.record_op()?;
            let mut builder = PathBuilder::new();
            push_polygon_path(
                &mut builder,
                &[
                    (cx - r, cy - r),
                    (cx + r, cy - r),
                    (cx + r, cy + r),
                    (cx - r, cy + r),
                ],
            );
            if let Some(path) = builder.finish() {
                surface.set_fill(Some(plot_fill(color)));
                surface.set_stroke(None);
                surface.draw_path(&path);
            }
            Ok(())
        }
        PlotSymbolKind::Diamond => {
            budget.record_op()?;
            let mut builder = PathBuilder::new();
            push_polygon_path(
                &mut builder,
                &[(cx, cy - r), (cx + r, cy), (cx, cy + r), (cx - r, cy)],
            );
            if let Some(path) = builder.finish() {
                surface.set_fill(Some(plot_fill(color)));
                surface.set_stroke(None);
                surface.draw_path(&path);
            }
            Ok(())
        }
        PlotSymbolKind::Triangle => {
            budget.record_op()?;
            let mut builder = PathBuilder::new();
            push_polygon_path(
                &mut builder,
                &[(cx, cy - r), (cx + r, cy + r), (cx - r, cy + r)],
            );
            if let Some(path) = builder.finish() {
                surface.set_fill(Some(plot_fill(color)));
                surface.set_stroke(None);
                surface.draw_path(&path);
            }
            Ok(())
        }
    }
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
            editing,
            result_embedded,
            ..
        } => {
            // An empty region being edited only shows the UI placeholder;
            // keep that chrome out of exported documents.
            if *editing && source.trim().is_empty() {
                return Ok(());
            }
            let style = LayoutStyle::new(MATH_FONT_SIZE);
            let ops = math_layout_to_draw_ops(layout, &style, content_origin);
            for op in &ops {
                draw_draw_op(surface, fonts, op, budget)?;
            }
            if let Some(outcome) = outcome
                && !*result_embedded
            {
                // Editing/parse diagnostic lines are UI overlays, so place the
                // result as if the region were not being edited.
                let lines = math_lines_for(layout, false, false, Some(outcome));
                if let (Some(origin), Some(baseline)) = (lines.result_origin, lines.result_baseline)
                {
                    if outcome.placement() == crate::domain::ResultPlacement::Inline {
                        let raw = outcome.sheet_text();
                        let clean = raw.strip_prefix("= ").unwrap_or(&raw);
                        let result_layout = formatted_result_layout(clean, &style, &MathFontShaper);
                        let combined = layout_equals_result(result_layout, &style, &MathFontShaper);
                        let result_baseline = content_origin.y + baseline;
                        let result_origin = Point {
                            x: content_origin.x + origin.x,
                            y: result_baseline - combined.baseline().0,
                        };
                        for op in layout_to_draw_ops(&combined, result_origin) {
                            draw_draw_op(surface, fonts, &op, budget)?;
                        }
                    } else {
                        let display_text = outcome.sheet_text();
                        let error_color = if outcome.is_error() || outcome.stale_was_error() {
                            Some(rgb::Color::new(0xB4, 0x1E, 0x1E))
                        } else {
                            None
                        };
                        draw_text_run(
                            surface,
                            fonts,
                            TextRunSpec {
                                x: content_origin.x + origin.x,
                                baseline: content_origin.y + baseline,
                                text: &display_text,
                                font_size: lines.result_font_size,
                                italic: false,
                                bold: false,
                                muted: false,
                                rotation_deg: 0.0,
                                math: false,
                                color: error_color,
                            },
                            budget,
                        )?;
                    }
                }
            }
        }
        RegionDisplayKind::Text { text, .. } => {
            let wrap_width = (finite_or_zero(region.bounds.width) - 2.0 * REGION_PADDING).max(1.0);
            let geometry = TextGeometry::new(text, wrap_width, TEXT_FONT_SIZE, TEXT_LINE_HEIGHT);
            for (index, line) in geometry.lines.iter().enumerate() {
                if line.start >= line.end || line.end > text.len() {
                    continue;
                }
                let line_text = &text[line.start..line.end];
                let line_top = content_origin.y + geometry.line_top(index);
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
                        color: None,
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
                },
                budget,
                links,
            )?;
        }
        RegionDisplayKind::Plot { render, .. } => {
            for op in &render.scene.ops {
                draw_plot_op(surface, fonts, op, content_origin, budget)?;
            }
            if let Some(error) = &render.error {
                draw_text_run(
                    surface,
                    fonts,
                    TextRunSpec {
                        x: content_origin.x + 6.0,
                        baseline: content_origin.y + 16.0,
                        text: &format!("Plot error: {error}"),
                        font_size: 9.0,
                        italic: false,
                        bold: false,
                        muted: false,
                        rotation_deg: 0.0,
                        math: false,
                        color: None,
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

    let fonts = PdfFonts::load()?;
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
        for link in links {
            if let Some(rect) =
                PdfRect::from_xywh(link.x, link.y, link.width.max(0.1), link.height.max(0.1))
            {
                page_writer.add_annotation(Annotation::new_link(
                    LinkAnnotation::new(
                        rect,
                        Target::Action(Action::Link(LinkAction::new(link.url))),
                    ),
                    Some(link.alt),
                ));
            }
        }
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
        }
    }
}

fn gray_fill(value: u8) -> Fill {
    Fill {
        paint: rgb::Color::new(value, value, value).into(),
        opacity: NormalizedF32::ONE,
        rule: FillRule::NonZero,
    }
}

fn fill_rect_with(surface: &mut Surface<'_>, rect: Rect, value: u8) {
    let width = finite_or_zero(rect.width);
    let height = finite_or_zero(rect.height);
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let x = finite_or_zero(rect.x);
    let y = finite_or_zero(rect.y);
    let mut builder = PathBuilder::new();
    builder.move_to(x, y);
    builder.line_to(x + width, y);
    builder.line_to(x + width, y + height);
    builder.line_to(x, y + height);
    builder.close();
    if let Some(path) = builder.finish() {
        surface.set_fill(Some(gray_fill(value)));
        surface.set_stroke(None);
        surface.draw_path(&path);
    }
}

fn stroke_rect_with(surface: &mut Surface<'_>, rect: Rect, width: f32) {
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
            color: None,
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
            fill_rect_with(surface, Rect::new(x, y, width, header_height), 238);
            if *show_border {
                stroke_rect_with(surface, Rect::new(x, y, width, height), 0.8);
            }
            // Chevron (expanded = down triangle, collapsed = right triangle).
            let cx = x + 10.0;
            let cy = y + header_height * 0.5;
            let chevron = if *collapsed {
                vec![
                    Point {
                        x: cx - 3.0,
                        y: cy - 4.5,
                    },
                    Point { x: cx + 4.0, y: cy },
                    Point {
                        x: cx - 3.0,
                        y: cy + 4.5,
                    },
                ]
            } else {
                vec![
                    Point {
                        x: cx - 4.5,
                        y: cy - 3.0,
                    },
                    Point {
                        x: cx + 4.5,
                        y: cy - 3.0,
                    },
                    Point { x: cx, y: cy + 4.0 },
                ]
            };
            draw_polyline(surface, &chevron, true, 1.2);
            let label = if *collapsed {
                format!("Collapsible Area ({child_count} hidden, collapsed)")
            } else {
                format!("Collapsible Area ({child_count} region(s))")
            };
            let mut title = label;
            if *locked {
                title.push_str(" [Locked]");
            }
            draw_text_line(
                surface,
                fonts,
                budget,
                x + 22.0,
                y + header_height * 0.68,
                &title,
                9.0,
                true,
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
                fill_rect_with(surface, Rect::new(x, y, width, height), 235);
                stroke_rect_with(surface, Rect::new(x, y, width, height), 0.6);
                draw_text_line(
                    surface,
                    fonts,
                    budget,
                    x + 4.0,
                    y + 12.0,
                    "Image unavailable",
                    8.0,
                    false,
                )?;
            }
        }
        DocumentRegionKind::Table { table } => {
            let columns = table.columns.len().max(1);
            let col_width = width / columns as f32;
            let total_rows = 2 + table.rows.len();
            let row_height = height / total_rows.max(1) as f32;
            fill_rect_with(surface, Rect::new(x, y, width, height), 252);
            // Outer and horizontal grid lines.
            stroke_rect_with(surface, Rect::new(x, y, width, height), 0.6);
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
                );
            }
            let font_size = row_height.clamp(6.0, 9.0) * 0.72;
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
                    true,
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
                    )?;
                }
            }
        }
        DocumentRegionKind::SolveBlock { result, .. } => {
            // Container chrome only: child math regions are rendered from the
            // worksheet display regions at their own positions, so drawing the
            // collected section source text here as well would double-render
            // every guess, constraint and solver expression over the children.
            fill_rect_with(surface, Rect::new(x, y, width, height), 250);
            stroke_rect_with(surface, Rect::new(x, y, width, height), 1.0);
            if matches!(result, Some(Err(_))) {
                // Keep a red error accent on the outer right edge without
                // changing the vector text content.
                fill_rect_with(surface, Rect::new(x + width - 2.0, y, 2.0, height), 178);
            }
            let label_width = crate::document_regions::SOLVE_BLOCK_LABEL_WIDTH_PT
                .min(width * 0.3)
                .max(1.0);
            fill_rect_with(surface, Rect::new(x, y, label_width, height), 236);
            draw_polyline(
                surface,
                &[
                    Point {
                        x: x + label_width,
                        y,
                    },
                    Point {
                        x: x + label_width,
                        y: y + height,
                    },
                ],
                false,
                0.8,
            );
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
                        0.5,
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
                        bold: true,
                        muted: false,
                        rotation_deg: -90.0,
                        math: false,
                        color: None,
                    },
                    budget,
                )?;
                band_y += band_height;
            }
        }
        DocumentRegionKind::PageBreak => {}
        DocumentRegionKind::Include { path, status } => {
            fill_rect_with(surface, Rect::new(x, y, width, height), 248);
            stroke_rect_with(surface, Rect::new(x, y, width, height), 0.5);
            draw_text_line(
                surface,
                fonts,
                budget,
                x + 4.0,
                y + height * 0.7,
                &format!("Included worksheet: {path} — {}", status.summary()),
                8.0,
                false,
            )?;
        }
        DocumentRegionKind::Control { control, error } => {
            fill_rect_with(surface, Rect::new(x, y, width, height), 250);
            stroke_rect_with(surface, Rect::new(x, y, width, height), 0.5);
            let text = match error {
                Some(error) => format!("{}: {error}", control.label),
                None => format!(
                    "{} ({}): {}",
                    control.label,
                    control.variable,
                    control.value_readout()
                ),
            };
            draw_text_line(
                surface,
                fonts,
                budget,
                x + 4.0,
                y + (height * 0.5 + 3.0).min(height - 2.0),
                &text,
                8.5,
                false,
            )?;
        }
    }
    Ok(())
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
    // the footer in the bottom margin. `header_footer_text_origin` adds the
    // left content margin itself.
    let header_band = Rect::new(0.0, 0.0, page_width, margins.top);
    let footer_band = Rect::new(
        0.0,
        page_height - margins.bottom,
        page_width,
        margins.bottom,
    );
    let mut draw_items = |items: &[crate::page_presentation::ResolvedHeaderFooterItem],
                          band: Rect,
                          header: bool|
     -> Result<(), ExportError> {
        let origin =
            crate::page_presentation::header_footer_text_origin(&band, header, margins.left);
        let mut cursor_x = origin.x;
        let baseline = origin.y + crate::page_presentation::HEADER_FOOTER_FONT_SIZE_PT * 0.8;
        for item in items {
            match item {
                crate::page_presentation::ResolvedHeaderFooterItem::Text(text) => {
                    draw_text_line(
                        surface,
                        fonts,
                        budget,
                        cursor_x,
                        baseline,
                        text,
                        crate::page_presentation::HEADER_FOOTER_FONT_SIZE_PT,
                        false,
                    )?;
                    cursor_x += fonts
                        .regular_metrics
                        .measure_width(text, crate::page_presentation::HEADER_FOOTER_FONT_SIZE_PT);
                }
                crate::page_presentation::ResolvedHeaderFooterItem::Field { value, .. } => {
                    draw_text_line(
                        surface,
                        fonts,
                        budget,
                        cursor_x,
                        baseline,
                        value,
                        crate::page_presentation::HEADER_FOOTER_FONT_SIZE_PT,
                        false,
                    )?;
                    cursor_x += fonts
                        .regular_metrics
                        .measure_width(value, crate::page_presentation::HEADER_FOOTER_FONT_SIZE_PT);
                }
                crate::page_presentation::ResolvedHeaderFooterItem::Math { source, .. } => {
                    draw_text_line(
                        surface,
                        fonts,
                        budget,
                        cursor_x,
                        baseline,
                        source,
                        crate::page_presentation::HEADER_FOOTER_FONT_SIZE_PT,
                        false,
                    )?;
                    cursor_x += fonts.regular_metrics.measure_width(
                        source,
                        crate::page_presentation::HEADER_FOOTER_FONT_SIZE_PT,
                    );
                }
                crate::page_presentation::ResolvedHeaderFooterItem::Image(image) => {
                    let (img_w, img_h) =
                        crate::page_presentation::header_footer_image_size(image, &band);
                    if let Ok(bytes) = crate::document_regions::image_content_bytes(
                        image,
                        context.image_base_dir.as_deref(),
                    ) {
                        let img_y = baseline - img_h + 2.0;
                        if draw_pdf_image(surface, &bytes, cursor_x, img_y, img_w, img_h) {
                            cursor_x += img_w + 4.0;
                        }
                    }
                }
            }
        }
        Ok(())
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
            DocumentRegionKind::Area { .. }
            | DocumentRegionKind::Image { .. }
            | DocumentRegionKind::PageBreak => {}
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

    let fonts = PdfFonts::load()?;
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
                    DocumentRegionKind::PageBreak => 1,
                    _ => 2,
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
        for link in links {
            if let Some(rect) =
                PdfRect::from_xywh(link.x, link.y, link.width.max(0.1), link.height.max(0.1))
            {
                page_writer.add_annotation(Annotation::new_link(
                    LinkAnnotation::new(
                        rect,
                        Target::Action(Action::Link(LinkAction::new(link.url))),
                    ),
                    Some(link.alt),
                ));
            }
        }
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
        let fonts = PdfFonts::load().expect("bundled fonts must load");
        assert!(!fonts.select(false, false).units_per_em().is_nan());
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
