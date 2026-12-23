//! Pure page-view presentation helpers: page/draft geometry, grid spacing,
//! draft-mode scratch gutter, and dynamic header/footer resolution and editing.
//!
//! # Reference source
//!
//! - `managed/Ptc.Controls.Core/Ptc.Controls.Core/WorksheetPageLayout.cs`:
//!   `DraftModeGutterWidthInDips = 19.2` dips (14.4 pt), US standard grid cell
//!   0.2 in (14.4 pt), fine grid half-cell (7.2 pt), major grid lines every
//!   1 in (5 standard cells / 10 fine cells), header/footer margins.
//! - `managed/Ptc.Controls.Worksheet/Ptc.Controls.Worksheet/PageNumberConverter.cs`,
//!   `FileNameConverter.cs`, `FilePathConverter.cs`, `SavedDateConverter.cs`:
//!   dynamic field expansion for `PageNumber`, `TotalPages`, `FileName`,
//!   `FilePath`, and `SavedDate`.
//!
//! Everything in this module is toolkit-free and deterministic so layout and
//! header/footer behaviour can be tested headlessly.

use std::collections::BTreeMap;
use std::path::Path;

use mathcrab_core::Statement;
use mathcrab_document::{
    GridSize, HeaderFooterContent, HeaderFooterField, HeaderFooterItem, HeaderFooterRunContent,
    HeaderFooterSet, ImageContent, InlineNode, Page, PageViewMode, Paragraph, ParagraphStyle,
    Position, RichTextDocument, Size, TextAlignment, TextRunStyle,
};

use crate::domain::PageLayout;
use crate::page_setup::Margins;
use crate::render_bridge::{Point, Rect};
use crate::rich_text_editor::{
    EmbeddedMathMetrics, RichTextLayout, RichTextLayoutOptions, RichTextMeasurer, RunFont,
    effective_font_size, layout_rich_text,
};

/// Draft-mode non-printable scratch gutter width in points (19.2 dips).
pub const DRAFT_GUTTER_WIDTH_PT: f32 = 14.4;

/// US Standard grid spacing in points (0.2 in).
pub const STANDARD_GRID_SPACING_PT: f32 = 14.4;

/// Fine grid spacing in points (half the standard cell).
pub const FINE_GRID_SPACING_PT: f32 = 7.2;

/// Standard grid cells per major grid line (1 in).
pub const STANDARD_MAJOR_GRID_STEP: i32 = 5;

/// Fine grid cells per major grid line (1 in).
pub const FINE_MAJOR_GRID_STEP: i32 = 10;

/// Font size used for resolved header/footer text in points.
pub const HEADER_FOOTER_FONT_SIZE_PT: f32 = 9.0;

/// Padding between a page edge and its header/footer text in points.
pub const HEADER_FOOTER_PADDING_PT: f32 = 8.0;

/// Header or footer band of a worksheet page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HeaderFooterBand {
    /// Top page margin band.
    Header,
    /// Bottom page margin band.
    Footer,
}

impl HeaderFooterBand {
    /// Human-readable band name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Header => "Header",
            Self::Footer => "Footer",
        }
    }

    /// True for the header band.
    pub const fn is_header(self) -> bool {
        matches!(self, Self::Header)
    }
}

/// Dynamic field display names matching Mathcad's header/footer field picker.
pub fn header_footer_field_label(field: HeaderFooterField) -> &'static str {
    match field {
        HeaderFooterField::PageNumber => "PageNumber",
        HeaderFooterField::TotalPages => "TotalPages",
        HeaderFooterField::FileName => "FileName",
        HeaderFooterField::FilePath => "FilePath",
        HeaderFooterField::SavedDate => "SavedDate",
    }
}

/// All five dynamic header/footer fields in picker order.
pub const HEADER_FOOTER_FIELDS: [HeaderFooterField; 5] = [
    HeaderFooterField::PageNumber,
    HeaderFooterField::TotalPages,
    HeaderFooterField::FileName,
    HeaderFooterField::FilePath,
    HeaderFooterField::SavedDate,
];

/// Values used to expand dynamic header/footer fields for one page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderFooterContext {
    /// Zero-based page index within the document.
    pub page_index: usize,
    /// Total pages in the document.
    pub total_pages: usize,
    /// Starting page number configured in [`HeaderFooterSet`].
    pub starting_page_number: u32,
    /// Signed total page count adjustment.
    pub total_pages_offset: i32,
    /// Display file name (falls back to `Untitled`).
    pub file_name: String,
    /// Display file path (absolute or `.../relative`).
    pub file_path: String,
    /// Saved date string (for example `2026-12-21`).
    pub saved_date: String,
}

impl HeaderFooterContext {
    /// Build a context from a worksheet header/footer set and display values.
    pub fn new(
        set: &HeaderFooterSet,
        page_index: usize,
        total_pages: usize,
        file_name: impl Into<String>,
        file_path: impl Into<String>,
        saved_date: impl Into<String>,
    ) -> Self {
        Self {
            page_index,
            total_pages,
            starting_page_number: set.starting_page_number,
            total_pages_offset: set.total_pages_offset,
            file_name: file_name.into(),
            file_path: file_path.into(),
            saved_date: saved_date.into(),
        }
    }

    /// Format the value of one dynamic header/footer field.
    pub fn field_value(&self, field: HeaderFooterField) -> String {
        match field {
            HeaderFooterField::PageNumber => {
                (i64::from(self.starting_page_number) + self.page_index as i64).to_string()
            }
            // Mathcad Prime's `PageNumberConverter` adds the starting-page
            // offset (`starting_page_number - 1`) and the total-pages offset
            // to the worksheet page count.
            HeaderFooterField::TotalPages => (self.total_pages as i64
                + i64::from(self.starting_page_number.saturating_sub(1))
                + i64::from(self.total_pages_offset))
            .max(0)
            .to_string(),
            HeaderFooterField::FileName => {
                let trimmed = self.file_name.trim();
                if trimmed.is_empty() {
                    "Untitled".to_string()
                } else {
                    trimmed.to_string()
                }
            }
            HeaderFooterField::FilePath => self.file_path.clone(),
            HeaderFooterField::SavedDate => self.saved_date.clone(),
        }
    }
}

/// One resolved inline run in a formatted header/footer paragraph.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedHeaderFooterRun {
    /// Styled literal text.
    Text {
        /// Display text.
        text: String,
        /// Character formatting.
        style: TextRunStyle,
    },
    /// A dynamic field together with its expanded value.
    Field {
        /// Field kind.
        field: HeaderFooterField,
        /// Expanded value for the current page.
        value: String,
        /// Character formatting.
        style: TextRunStyle,
    },
    /// Math typeset in two dimensions.
    Math {
        /// Original statement AST.
        statement: Statement,
        /// Linear source text, for search, accessibility and image rows.
        source: String,
        /// Character formatting.
        style: TextRunStyle,
    },
    /// An embedded or referenced image (legacy image items only).
    Image {
        /// Image payload and display dimensions.
        image: ImageContent,
    },
}

impl ResolvedHeaderFooterRun {
    /// Display text for simple text/field/math runs; `None` for images.
    pub fn display_text(&self) -> Option<String> {
        match self {
            Self::Text { text, .. } => Some(text.clone()),
            Self::Field { value, .. } => Some(value.clone()),
            Self::Math { source, .. } => Some(source.clone()),
            Self::Image { .. } => None,
        }
    }

    /// Character style for text/field/math runs.
    pub fn style(&self) -> Option<&TextRunStyle> {
        match self {
            Self::Text { style, .. } | Self::Field { style, .. } | Self::Math { style, .. } => {
                Some(style)
            }
            Self::Image { .. } => None,
        }
    }

    /// Image payload when this run is an image.
    pub fn image(&self) -> Option<&ImageContent> {
        match self {
            Self::Image { image } => Some(image),
            Self::Text { .. } | Self::Field { .. } | Self::Math { .. } => None,
        }
    }
}

/// One resolved aligned paragraph in a header or footer band.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResolvedHeaderFooterParagraph {
    /// Indices of the slot items this paragraph shows. Consecutive flowing
    /// legacy items share one paragraph, one run each.
    pub items: Vec<usize>,
    /// Band-local top-left corner of a placed item; `None` flows.
    pub position: Option<Position>,
    /// Explicit box of the item, when it has one.
    pub size: Option<Size>,
    /// Horizontal alignment inside the band (legacy runs stay left-aligned).
    pub alignment: TextAlignment,
    /// Ordered runs in the paragraph.
    pub runs: Vec<ResolvedHeaderFooterRun>,
}

impl ResolvedHeaderFooterParagraph {
    /// True when this paragraph contains an image run that needs image layout.
    pub fn has_image(&self) -> bool {
        self.runs
            .iter()
            .any(|run| matches!(run, ResolvedHeaderFooterRun::Image { .. }))
    }

    /// Display text for simple text/field/math runs joined without separators.
    pub fn display_text(&self) -> Option<String> {
        let parts: Vec<String> = self
            .runs
            .iter()
            .filter_map(ResolvedHeaderFooterRun::display_text)
            .collect();
        (!parts.is_empty()).then(|| parts.join(""))
    }
}

/// Convert one resolved paragraph into a pure rich-text document for layout.
///
/// Image runs are skipped; callers lay out paragraphs containing images with
/// their own image path. Math runs become embedded math whose id is the run's
/// index, everything else becomes styled inline runs, so the shared
/// proportional rich-text engine handles fonts, wrapping and alignment. Line
/// breaks inside text start a new paragraph.
pub fn resolved_paragraph_to_rich_text(
    paragraph: &ResolvedHeaderFooterParagraph,
) -> RichTextDocument {
    let mut paragraphs = vec![Vec::new()];
    for (index, run) in paragraph.runs.iter().enumerate() {
        match run {
            ResolvedHeaderFooterRun::Text { text, style }
            | ResolvedHeaderFooterRun::Field {
                value: text, style, ..
            } => {
                for (line, text) in text.split('\n').enumerate() {
                    if line > 0 {
                        paragraphs.push(Vec::new());
                    }
                    if let Some(inlines) = paragraphs.last_mut()
                        && !text.is_empty()
                    {
                        inlines.push(InlineNode::Run {
                            text: text.to_string(),
                            style: style.clone(),
                        });
                    }
                }
            }
            ResolvedHeaderFooterRun::Math { statement, .. } => {
                if let Some(inlines) = paragraphs.last_mut() {
                    inlines.push(InlineNode::EmbeddedMath {
                        id: index as u64,
                        statement: statement.clone(),
                    });
                }
            }
            ResolvedHeaderFooterRun::Image { .. } => {}
        }
    }
    let style = ParagraphStyle {
        alignment: paragraph.alignment,
        ..ParagraphStyle::default()
    };
    RichTextDocument::new(
        paragraphs
            .into_iter()
            .map(|inlines| Paragraph::new(style, inlines))
            .collect(),
    )
}

/// Statement and character style of every math run in a header/footer
/// paragraph, keyed by embedded math id.
pub type HeaderFooterMathStyles = BTreeMap<u64, (Statement, TextRunStyle)>;

/// Math styles of a resolved paragraph, matching the ids of
/// [`resolved_paragraph_to_rich_text`].
pub fn resolved_math_styles(paragraph: &ResolvedHeaderFooterParagraph) -> HeaderFooterMathStyles {
    paragraph
        .runs
        .iter()
        .enumerate()
        .filter_map(|(index, run)| match run {
            ResolvedHeaderFooterRun::Math {
                statement, style, ..
            } => Some((index as u64, (statement.clone(), style.clone()))),
            _ => None,
        })
        .collect()
}

/// Measurer that typesets header/footer math at the size of its run.
pub struct HeaderFooterMathMeasurer<'a> {
    /// Measurer of the drawing surface.
    pub inner: &'a dyn RichTextMeasurer,
    /// Styles of the math runs being laid out.
    pub math: &'a HeaderFooterMathStyles,
}

impl std::fmt::Debug for HeaderFooterMathMeasurer<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeaderFooterMathMeasurer")
            .field("math", &self.math)
            .finish_non_exhaustive()
    }
}

impl RichTextMeasurer for HeaderFooterMathMeasurer<'_> {
    fn measure_text(&self, text: &str, font: &RunFont<'_>) -> f32 {
        self.inner.measure_text(text, font)
    }

    fn measure_embedded_math(
        &self,
        statement: &Statement,
        result_text: Option<&str>,
        base_font_size: f32,
    ) -> EmbeddedMathMetrics {
        let size = self
            .math
            .values()
            .find(|(candidate, _)| candidate == statement)
            .map_or(base_font_size, |(_, style)| {
                effective_font_size(style, base_font_size)
            });
        self.inner
            .measure_embedded_math(statement, result_text, size)
    }
}

/// Header items active for `page_index` (first-page header when configured).
pub fn header_items_for_page(set: &HeaderFooterSet, page_index: usize) -> &[HeaderFooterItem] {
    if set.different_first_page && page_index == 0 {
        &set.first_page_header
    } else {
        &set.header
    }
}

/// Footer items active for `page_index` (first-page footer when configured).
pub fn footer_items_for_page(set: &HeaderFooterSet, page_index: usize) -> &[HeaderFooterItem] {
    if set.different_first_page && page_index == 0 {
        &set.first_page_footer
    } else {
        &set.footer
    }
}

fn resolve_content(
    content: &HeaderFooterContent,
    context: &HeaderFooterContext,
) -> Vec<ResolvedHeaderFooterRun> {
    let text_run = |text: &str, style: TextRunStyle| ResolvedHeaderFooterRun::Text {
        text: text.to_string(),
        style,
    };
    let field_run = |field: HeaderFooterField, style| ResolvedHeaderFooterRun::Field {
        field,
        value: context.field_value(field),
        style,
    };
    let math_run = |statement: &Statement, style| ResolvedHeaderFooterRun::Math {
        statement: statement.clone(),
        source: mathcrab_render::to_text(statement),
        style,
    };
    let style = TextRunStyle::default();
    match content {
        HeaderFooterContent::Text(text) => vec![text_run(text, style)],
        HeaderFooterContent::Field(field) => vec![field_run(*field, style)],
        HeaderFooterContent::Math(statement) => vec![math_run(statement, style)],
        HeaderFooterContent::Image(image) => vec![ResolvedHeaderFooterRun::Image {
            image: image.clone(),
        }],
        HeaderFooterContent::RichText(rich) => rich
            .runs
            .iter()
            .map(|run| {
                let style = run.style.clone();
                match &run.content {
                    HeaderFooterRunContent::Text(text) => text_run(text, style),
                    HeaderFooterRunContent::Field(field) => field_run(*field, style),
                    HeaderFooterRunContent::Math(statement) => math_run(statement, style),
                }
            })
            .collect(),
    }
}

/// Resolve items for one page into aligned paragraphs with styled runs.
///
/// Flowing items come first: consecutive legacy items keep their historical
/// single-line, left-aligned flow and each
/// [`HeaderFooterContent::RichText`] becomes its own aligned paragraph. Items
/// with a position follow, one paragraph each; they never interrupt the flow.
pub fn resolve_header_footer_items(
    items: &[HeaderFooterItem],
    context: &HeaderFooterContext,
) -> Vec<ResolvedHeaderFooterParagraph> {
    let mut flowing: Vec<ResolvedHeaderFooterParagraph> = Vec::new();
    let mut placed = Vec::new();
    let mut joins_previous = false;
    for (index, item) in items.iter().enumerate() {
        let runs = resolve_content(&item.content, context);
        let alignment = match &item.content {
            HeaderFooterContent::RichText(rich) => rich.alignment,
            _ => TextAlignment::Left,
        };
        let paragraph = ResolvedHeaderFooterParagraph {
            items: vec![index],
            position: item.position,
            size: item.size,
            alignment,
            runs,
        };
        if item.position.is_some() {
            placed.push(paragraph);
            continue;
        }
        let legacy = !matches!(item.content, HeaderFooterContent::RichText(_));
        match flowing.last_mut() {
            Some(previous) if legacy && joins_previous => {
                previous.items.push(index);
                previous.runs.extend(paragraph.runs);
            }
            _ => flowing.push(paragraph),
        }
        joins_previous = legacy;
    }
    flowing.extend(placed);
    flowing
}

/// Resolve items into a single display line joined with spaces.
pub fn resolved_items_text(items: &[ResolvedHeaderFooterParagraph]) -> String {
    items
        .iter()
        .flat_map(|paragraph| paragraph.runs.iter())
        .filter_map(ResolvedHeaderFooterRun::display_text)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Gap left after an image and between items sharing a row, in points.
const HEADER_FOOTER_ITEM_GAP_PT: f32 = 4.0;

/// Drawable content of one placed header/footer paragraph.
#[derive(Debug, Clone, PartialEq)]
pub enum HeaderFooterCellContent {
    /// Styled text and typeset math; segment x coordinates are relative to
    /// the paragraph's `x` and baselines to its `y`.
    Text(RichTextLayout),
    /// Runs of a paragraph containing images, one absolute rectangle per run.
    Inline(Vec<Rect>),
}

/// One header/footer paragraph positioned inside its band.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedHeaderFooterParagraph {
    /// Index into the resolved paragraphs passed to the layout.
    pub paragraph: usize,
    /// Zero-based row; paragraphs on one row are drawn side by side.
    pub row: usize,
    /// Left edge of the paragraph in the band's coordinate space.
    pub x: f32,
    /// Top of the paragraph in the band's coordinate space.
    pub y: f32,
    /// Width text wraps and aligns in.
    pub wrap_width: f32,
    /// Paragraph height in points.
    pub height: f32,
    /// Laid-out content.
    pub content: HeaderFooterCellContent,
}

impl PlacedHeaderFooterParagraph {
    /// Rectangle the drawn content occupies.
    pub fn rect(&self) -> Rect {
        match &self.content {
            HeaderFooterCellContent::Text(layout) => text_cell_rect(
                layout,
                Point {
                    x: self.x,
                    y: self.y,
                },
            ),
            HeaderFooterCellContent::Inline(rects) => {
                let right = rects.iter().map(Rect::right).fold(self.x, f32::max);
                Rect::new(self.x, self.y, right - self.x, self.height)
            }
        }
    }
}

/// Rectangle the glyphs of a text layout drawn at `origin` occupy.
pub fn text_cell_rect(layout: &RichTextLayout, origin: Point) -> Rect {
    let segments = || layout.lines.iter().flat_map(|line| &line.segments);
    let left = segments().map(|s| s.x).reduce(f32::min).unwrap_or(0.0);
    let right = segments()
        .map(|s| s.x + s.visual_width())
        .reduce(f32::max)
        .unwrap_or(left);
    Rect::new(
        origin.x + left,
        origin.y,
        (right - left).max(1.0),
        layout.height.max(HEADER_FOOTER_FONT_SIZE_PT),
    )
}

/// Lay out the text of an item placed at `position` in a band.
///
/// Text with an explicit `size` wraps and aligns inside that width; other text
/// is as wide as its longest line, up to the band width. The box is moved
/// where needed to stay inside the band. Returns the top-left corner the
/// layout is drawn at and the wrapping width.
pub fn layout_placed_text(
    document: &RichTextDocument,
    position: Position,
    size: Option<Size>,
    band: &Rect,
    measurer: &dyn RichTextMeasurer,
    options: &RichTextLayoutOptions,
) -> (Point, f32, RichTextLayout) {
    let lay_out = |document: &RichTextDocument, width: f32| {
        layout_rich_text(
            document,
            width,
            HEADER_FOOTER_FONT_SIZE_PT,
            measurer,
            options,
        )
    };
    let width = match size {
        Some(size) => size.width.max(1.0),
        None => {
            let mut natural = document.clone();
            for paragraph in &mut natural.paragraphs {
                paragraph.style.alignment = TextAlignment::Left;
            }
            let layout = lay_out(&natural, band.width);
            // A little slack keeps rounding from wrapping the last word.
            text_cell_rect(&layout, Point { x: 0.0, y: 0.0 }).width + 0.05
        }
    }
    .min(band.width.max(1.0));
    let layout = lay_out(document, width);
    let height = layout.height.max(HEADER_FOOTER_FONT_SIZE_PT);
    let origin = clamp_into_band(position, width, height, band);
    (origin, width, layout)
}

/// Absolute top-left corner of a `width` × `height` box at band-local
/// `position`, moved to stay inside the band. Boxes larger than the band
/// start at its edge.
pub fn clamp_into_band(position: Position, width: f32, height: f32, band: &Rect) -> Point {
    Point {
        x: band.x + position.x.min(band.width - width).max(0.0),
        y: band.y + position.y.min(band.height - height).max(0.0),
    }
}

/// Drawn size of a placed image: its box, scaled down to fit the band.
pub fn placed_image_size(image: &ImageContent, size: Option<Size>, band: &Rect) -> (f32, f32) {
    let (width, height) = size.map_or_else(
        || header_footer_image_natural_size(image),
        |size| (size.width.max(1.0), size.height.max(1.0)),
    );
    let scale = (band.width / width).min(band.height / height).min(1.0);
    (width * scale, height * scale)
}

fn layout_placed_paragraph(
    index: usize,
    row: usize,
    item: &ResolvedHeaderFooterParagraph,
    position: Position,
    band: &Rect,
    measurer: &dyn RichTextMeasurer,
) -> PlacedHeaderFooterParagraph {
    if let Some(image) = item.runs.iter().find_map(ResolvedHeaderFooterRun::image) {
        let (width, height) = placed_image_size(image, item.size, band);
        let origin = clamp_into_band(position, width, height, band);
        return PlacedHeaderFooterParagraph {
            paragraph: index,
            row,
            x: origin.x,
            y: origin.y,
            wrap_width: width,
            height,
            content: HeaderFooterCellContent::Inline(vec![Rect::new(
                origin.x, origin.y, width, height,
            )]),
        };
    }
    let math = resolved_math_styles(item);
    let (origin, wrap_width, layout) = layout_placed_text(
        &resolved_paragraph_to_rich_text(item),
        position,
        item.size,
        band,
        &HeaderFooterMathMeasurer {
            inner: measurer,
            math: &math,
        },
        &RichTextLayoutOptions {
            skip_caret_stops: true,
            ..RichTextLayoutOptions::default()
        },
    );
    PlacedHeaderFooterParagraph {
        paragraph: index,
        row,
        x: origin.x,
        y: origin.y,
        wrap_width,
        height: layout.height.max(HEADER_FOOTER_FONT_SIZE_PT),
        content: HeaderFooterCellContent::Text(layout),
    }
}

/// What a selectable header/footer entry shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderFooterEntryKind {
    /// Text and fields, possibly with inline math.
    Text,
    /// One standalone math statement.
    Math,
    /// One image.
    Image,
}

/// One item of a band as the user sees and grabs it.
///
/// Consecutive flowing legacy items draw as one line of text and act as one
/// entry; an image row has one entry per run.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterEntry {
    /// Indices of the slot items behind the entry.
    pub items: Vec<usize>,
    /// What the entry shows.
    pub kind: HeaderFooterEntryKind,
    /// Drawn rectangle in the band's coordinate space.
    pub rect: Rect,
    /// Top-left corner the text layout is drawn at.
    pub origin: Point,
    /// Width text wraps in.
    pub wrap_width: f32,
    /// Whether the item flows instead of having a position.
    pub flowing: bool,
    /// Whether the entry shares its paragraph with an image.
    pub in_image_row: bool,
    /// Number of text lines.
    pub lines: usize,
}

/// Entries of a laid-out band in drawing order.
pub fn header_footer_entries(
    paragraphs: &[ResolvedHeaderFooterParagraph],
    placed: &[PlacedHeaderFooterParagraph],
) -> Vec<HeaderFooterEntry> {
    let kind_of = |runs: &[ResolvedHeaderFooterRun]| match runs {
        [ResolvedHeaderFooterRun::Image { .. }] => HeaderFooterEntryKind::Image,
        [ResolvedHeaderFooterRun::Math { .. }] => HeaderFooterEntryKind::Math,
        _ => HeaderFooterEntryKind::Text,
    };
    let mut entries = Vec::new();
    for cell in placed {
        let Some(paragraph) = paragraphs.get(cell.paragraph) else {
            continue;
        };
        let flowing = paragraph.position.is_none();
        match &cell.content {
            HeaderFooterCellContent::Text(layout) => entries.push(HeaderFooterEntry {
                items: paragraph.items.clone(),
                kind: kind_of(&paragraph.runs),
                rect: cell.rect(),
                origin: Point {
                    x: cell.x,
                    y: cell.y,
                },
                wrap_width: cell.wrap_width,
                flowing,
                in_image_row: false,
                lines: layout.lines.len(),
            }),
            HeaderFooterCellContent::Inline(rects) => {
                for ((item, run), rect) in paragraph.items.iter().zip(&paragraph.runs).zip(rects) {
                    entries.push(HeaderFooterEntry {
                        items: vec![*item],
                        kind: kind_of(std::slice::from_ref(run)),
                        rect: *rect,
                        origin: Point {
                            x: rect.x,
                            y: rect.y,
                        },
                        wrap_width: rect.width,
                        flowing,
                        in_image_row: flowing,
                        lines: 1,
                    });
                }
            }
        }
    }
    entries
}

/// Horizontal extent of a paragraph that can share its row, relative to the
/// left margin. Wrapped and justified paragraphs need the full width.
fn shareable_extent(
    alignment: TextAlignment,
    content: &HeaderFooterCellContent,
    content_left: f32,
) -> Option<(f32, f32)> {
    if alignment == TextAlignment::Justify {
        return None;
    }
    match content {
        HeaderFooterCellContent::Text(layout) => {
            let [line] = layout.lines.as_slice() else {
                return (layout.lines.is_empty()).then_some((0.0, 0.0));
            };
            let left = line.segments.iter().map(|s| s.x).reduce(f32::min);
            let right = line
                .segments
                .iter()
                .map(|s| s.x + s.visual_width())
                .reduce(f32::max);
            Some((left.unwrap_or(line.text_x), right.unwrap_or(line.text_x)))
        }
        HeaderFooterCellContent::Inline(rects) => Some((
            0.0,
            rects
                .iter()
                .map(|rect| rect.right() - content_left)
                .fold(0.0, f32::max),
        )),
    }
}

/// Place resolved paragraphs inside a header or footer band.
///
/// Consecutive single-line paragraphs with different alignments share a row
/// when they do not overlap, so a left title, centered text and a right page
/// number sit side by side. Text on a shared row is aligned by baseline.
/// Headers grow down from the top of the band and footers up from the bottom.
/// Items with a position are drawn exactly there, moved only where they would
/// leave the band. The canvas and the PDF export both draw this layout.
pub fn layout_header_footer_band(
    items: &[ResolvedHeaderFooterParagraph],
    band: &Rect,
    header: bool,
    padding_left: f32,
    padding_right: f32,
    measurer: &dyn RichTextMeasurer,
) -> Vec<PlacedHeaderFooterParagraph> {
    let font_size = HEADER_FOOTER_FONT_SIZE_PT;
    let content_left = band.x + padding_left;
    let wrap_width = (band.width - padding_left - padding_right).max(1.0);
    let mut placed: Vec<PlacedHeaderFooterParagraph> = Vec::with_capacity(items.len());
    let mut positioned = Vec::new();
    let mut row_extents: Vec<(TextAlignment, (f32, f32))> = Vec::new();
    let mut row = 0;
    for (paragraph, item) in items.iter().enumerate() {
        if let Some(position) = item.position {
            positioned.push((paragraph, item, position));
            continue;
        }
        let (content, height) = if item.has_image() {
            let mut x = content_left;
            let mut height = font_size;
            let rects = item
                .runs
                .iter()
                .map(|run| {
                    let (width, run_height, gap) = match run.image() {
                        Some(image) => {
                            let (width, height) = header_footer_image_size(image, band);
                            (width, height, HEADER_FOOTER_ITEM_GAP_PT)
                        }
                        None => {
                            let font = RunFont {
                                family: None,
                                size_pt: font_size,
                                bold: false,
                                italic: false,
                            };
                            let text = run.display_text().unwrap_or_default();
                            (measurer.measure_text(&text, &font), font_size, 0.0)
                        }
                    };
                    let rect = Rect::new(x, 0.0, width, run_height);
                    x += width + gap;
                    height = height.max(run_height);
                    rect
                })
                .collect();
            (HeaderFooterCellContent::Inline(rects), height)
        } else {
            let math = resolved_math_styles(item);
            let layout = layout_rich_text(
                &resolved_paragraph_to_rich_text(item),
                wrap_width,
                font_size,
                &HeaderFooterMathMeasurer {
                    inner: measurer,
                    math: &math,
                },
                &RichTextLayoutOptions {
                    skip_caret_stops: true,
                    ..RichTextLayoutOptions::default()
                },
            );
            let height = layout.height.max(font_size);
            (HeaderFooterCellContent::Text(layout), height)
        };
        let extent = shareable_extent(item.alignment, &content, content_left);
        let shares_row = extent.is_some_and(|(left, right)| {
            !row_extents.is_empty()
                && row_extents
                    .iter()
                    .all(|(alignment, (other_left, other_right))| {
                        *alignment != item.alignment
                            && (right + HEADER_FOOTER_ITEM_GAP_PT <= *other_left
                                || other_right + HEADER_FOOTER_ITEM_GAP_PT <= left)
                    })
        });
        if !shares_row {
            row_extents.clear();
            if !placed.is_empty() {
                row += 1;
            }
        }
        if let Some(extent) = extent {
            row_extents.push((item.alignment, extent));
        }
        placed.push(PlacedHeaderFooterParagraph {
            paragraph,
            row,
            x: content_left,
            y: 0.0,
            wrap_width,
            height,
            content,
        });
    }

    // Stack the rows from zero, then move the whole block into the band.
    let first_baseline = |cell: &PlacedHeaderFooterParagraph| match &cell.content {
        HeaderFooterCellContent::Text(layout) => layout.lines.first().map(|line| line.baseline),
        HeaderFooterCellContent::Inline(_) => None,
    };
    let mut total_height = 0.0_f32;
    for cells in placed.chunk_by_mut(|a, b| a.row == b.row) {
        let baseline = cells.iter().filter_map(first_baseline).fold(0.0, f32::max);
        let mut row_height = 0.0_f32;
        for cell in cells {
            let shift = first_baseline(cell).map_or(0.0, |own| baseline - own);
            cell.y = total_height + shift;
            row_height = row_height.max(shift + cell.height);
        }
        total_height += row_height;
    }
    let top = band.y + HEADER_FOOTER_PADDING_PT;
    let start = if header {
        top
    } else {
        (band.bottom() - HEADER_FOOTER_PADDING_PT - total_height).max(top)
    };
    for cell in &mut placed {
        cell.y += start;
        if let HeaderFooterCellContent::Inline(rects) = &mut cell.content {
            for rect in rects {
                rect.y = cell.y;
            }
        }
    }
    row = placed.len();
    for (paragraph, item, position) in positioned {
        placed.push(layout_placed_paragraph(
            paragraph, row, item, position, band, measurer,
        ));
        row += 1;
    }
    placed
}

/// Format a Unix timestamp (seconds since 1970-01-01 UTC) as `YYYY-MM-DD`.
pub fn format_unix_date_ymd(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Convert days since 1970-01-01 into a proleptic Gregorian `(year, month, day)`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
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
    (year, month as u32, day as u32)
}

/// Current UTC date formatted as `YYYY-MM-DD`.
pub fn current_utc_date_ymd() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format_unix_date_ymd(secs)
}

/// Saved date for an optional worksheet path (file modification time or now).
pub fn saved_date_for_path(path: Option<&Path>) -> String {
    let modified = path
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs());
    modified.map_or_else(current_utc_date_ymd, format_unix_date_ymd)
}

/// Display file name for a worksheet path, falling back to `Untitled`.
///
/// Both POSIX (`/`) and Windows (`\`) separators are recognised on every
/// platform so the same worksheet metadata renders consistently in headers,
/// footers and exported PDFs.
pub fn file_name_display(path: Option<&Path>, fallback: &str) -> String {
    if let Some(path) = path {
        let text = path.to_string_lossy();
        let trimmed = text.trim_end_matches(['/', '\\']);
        let name = trimmed.rsplit(['/', '\\']).next().unwrap_or("");
        let is_drive_only = name.len() == 2
            && name.as_bytes()[0].is_ascii_alphabetic()
            && name.as_bytes()[1] == b':';
        if !name.is_empty() && !is_drive_only {
            return name.to_string();
        }
    }
    let trimmed = fallback.trim();
    if trimmed.is_empty() {
        "Untitled".to_string()
    } else {
        trimmed.to_string()
    }
}

/// True when `text` looks like a rooted POSIX or Windows path.
///
/// `Path::is_absolute` is platform-dependent (a Windows drive path is not
/// absolute on Unix and `/tmp/...` is not absolute on Windows), so the header
/// and footer converters use this explicit cross-platform check instead.
fn is_rooted_path_text(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes
        .first()
        .is_some_and(|byte| *byte == b'/' || *byte == b'\\')
    {
        return true;
    }
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

/// Display file path: full path when rooted (POSIX or Windows), else
/// `.../relative`.
pub fn file_path_display(path: Option<&Path>) -> String {
    let Some(path) = path else {
        return ".../Untitled".to_string();
    };
    let text = path.to_string_lossy();
    if text.is_empty() {
        ".../Untitled".to_string()
    } else if is_rooted_path_text(&text) {
        text.into_owned()
    } else {
        format!(".../{text}")
    }
}

/// Grid spacing in points for a worksheet grid size.
pub const fn grid_spacing_pt(size: GridSize) -> f32 {
    match size {
        GridSize::Standard => STANDARD_GRID_SPACING_PT,
        GridSize::Fine => FINE_GRID_SPACING_PT,
    }
}

/// Number of grid cells between major grid lines for a grid size.
pub const fn major_grid_step(size: GridSize) -> i32 {
    match size {
        GridSize::Standard => STANDARD_MAJOR_GRID_STEP,
        GridSize::Fine => FINE_MAJOR_GRID_STEP,
    }
}

/// Which grid lines to draw at `zoom` for `size` given a minimum screen spacing.
///
/// Returns `Some(1)` for every grid line, `Some(major)` for only the major
/// one-inch lines, or `None` when even major lines would be too dense.
pub fn grid_line_step(zoom: f32, size: GridSize, min_screen_spacing_px: f32) -> Option<i32> {
    let spacing = grid_spacing_pt(size);
    let major = major_grid_step(size);
    let spacing_px = spacing * zoom;
    if spacing_px >= min_screen_spacing_px {
        Some(1)
    } else if spacing_px * major as f32 >= min_screen_spacing_px {
        Some(major)
    } else {
        None
    }
}

/// Visual geometry for one page in either Page View or Draft View.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageVisualGeometry {
    /// Zero-based page index.
    pub index: usize,
    /// Full page rectangle in stacked document coordinates.
    pub page_rect: Rect,
    /// Printable content rectangle after margins.
    pub printable_rect: Rect,
    /// Non-printable right-side scratch gutter shown in Draft View.
    pub gutter_rect: Option<Rect>,
    /// Top margin band used for header editing.
    pub header_band: Rect,
    /// Bottom margin band used for footer editing.
    pub footer_band: Rect,
}

/// Compute visual geometry for a page in the requested view mode.
pub fn page_visual_geometry(
    layout: &PageLayout,
    margins: Margins,
    mode: PageViewMode,
) -> PageVisualGeometry {
    let margins = margins.sanitized_for(layout.width, layout.height);
    let page_rect = layout.rect();
    let content_x = layout.origin.x + margins.left;
    let content_y = layout.origin.y + margins.top;
    let content_width = (layout.width - margins.left - margins.right).max(0.0);
    let content_height = (layout.height - margins.top - margins.bottom).max(0.0);
    let printable_rect = Rect::new(content_x, content_y, content_width, content_height);
    let gutter_rect = match mode {
        PageViewMode::Page => None,
        PageViewMode::Draft => Some(Rect::new(
            printable_rect.right(),
            layout.origin.y,
            margins.right.max(DRAFT_GUTTER_WIDTH_PT),
            layout.height,
        )),
    };
    let header_band = Rect::new(layout.origin.x, layout.origin.y, layout.width, margins.top);
    let footer_band = Rect::new(
        layout.origin.x,
        layout.origin.y + layout.height - margins.bottom,
        layout.width,
        margins.bottom,
    );
    PageVisualGeometry {
        index: layout.index,
        page_rect,
        printable_rect,
        gutter_rect,
        header_band,
        footer_band,
    }
}

/// Compute visual geometry for all pages using their stacked layout origins.
pub fn page_visual_geometries(
    pages: &[Page],
    layouts: &[PageLayout],
    margins: Margins,
    mode: PageViewMode,
) -> Vec<PageVisualGeometry> {
    layouts
        .iter()
        .filter(|layout| pages.get(layout.index).is_some())
        .map(|layout| page_visual_geometry(layout, margins, mode))
        .collect()
}

/// True when a document point lies in the header or footer band of any page.
///
/// Returns `(page_index, band)` for the topmost matching band.
pub fn header_footer_hit_test(
    layouts: &[PageLayout],
    margins: Margins,
    mode: PageViewMode,
    point: Point,
) -> Option<(usize, HeaderFooterBand)> {
    for layout in layouts.iter().rev() {
        let geometry = page_visual_geometry(layout, margins, mode);
        if geometry.header_band.contains(point) {
            return Some((layout.index, HeaderFooterBand::Header));
        }
        if geometry.footer_band.contains(point) {
            return Some((layout.index, HeaderFooterBand::Footer));
        }
    }
    None
}

/// True when a document point lies in the draft-mode non-printable gutter.
pub fn draft_gutter_at(layouts: &[PageLayout], margins: Margins, point: Point) -> Option<usize> {
    layouts.iter().find_map(|layout| {
        let geometry = page_visual_geometry(layout, margins, PageViewMode::Draft);
        geometry
            .gutter_rect
            .filter(|gutter| gutter.contains(point))
            .map(|_| layout.index)
    })
}

/// Default display size for a header/footer image (clamped to band height).
pub fn header_footer_image_size(image: &ImageContent, band: &Rect) -> (f32, f32) {
    let max_height = (band.height - 2.0 * HEADER_FOOTER_PADDING_PT).max(8.0);
    let width = image.display_width.max(1.0);
    let height = image.display_height.max(1.0);
    if height <= max_height {
        (width, height)
    } else {
        let scale = max_height / height;
        (width * scale, max_height)
    }
}

/// Default display size for a header/footer image without a band context.
pub fn header_footer_image_natural_size(image: &ImageContent) -> (f32, f32) {
    (image.display_width.max(1.0), image.display_height.max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::page_layouts;
    use crate::page_setup::PageSetup;
    use mathcrab_document::{HeaderFooterItem, Page};

    #[test]
    fn date_formatter_handles_epoch_and_known_dates() {
        assert_eq!(format_unix_date_ymd(0), "1970-01-01");
        assert_eq!(format_unix_date_ymd(86_400), "1970-01-02");
        // 2026-12-21T00:00:00Z = 1797811200
        assert_eq!(format_unix_date_ymd(1_797_811_200), "2026-12-21");
    }

    #[test]
    fn grid_spacing_matches_mathcad_standard_and_fine() {
        assert_eq!(grid_spacing_pt(GridSize::Standard), 14.4);
        assert_eq!(grid_spacing_pt(GridSize::Fine), 7.2);
        assert_eq!(major_grid_step(GridSize::Standard), 5);
        assert_eq!(major_grid_step(GridSize::Fine), 10);
        assert_eq!(grid_line_step(1.0, GridSize::Standard, 5.0), Some(1));
        assert_eq!(grid_line_step(0.25, GridSize::Standard, 5.0), Some(5));
        assert_eq!(grid_line_step(0.75, GridSize::Fine, 5.0), Some(1));
        assert_eq!(grid_line_step(0.25, GridSize::Fine, 5.0), Some(10));
        assert_eq!(grid_line_step(0.05, GridSize::Standard, 5.0), None);
    }

    #[test]
    fn dynamic_fields_expand_with_page_and_file_context() {
        let set = HeaderFooterSet {
            starting_page_number: 3,
            total_pages_offset: -1,
            ..HeaderFooterSet::default()
        };
        let ctx = HeaderFooterContext::new(
            &set,
            1,
            4,
            "beam.mcrab",
            "/home/user/beam.mcrab",
            "2026-12-21",
        );
        assert_eq!(ctx.field_value(HeaderFooterField::PageNumber), "4");
        // Page count 4 + (starting page 3 - 1) + offset -1 = 5.
        assert_eq!(ctx.field_value(HeaderFooterField::TotalPages), "5");
        assert_eq!(ctx.field_value(HeaderFooterField::FileName), "beam.mcrab");
        assert_eq!(
            ctx.field_value(HeaderFooterField::FilePath),
            "/home/user/beam.mcrab"
        );
        assert_eq!(ctx.field_value(HeaderFooterField::SavedDate), "2026-12-21");
        let empty = HeaderFooterContext::new(&set, 0, 1, "", "", "");
        assert_eq!(empty.field_value(HeaderFooterField::FileName), "Untitled");
        assert_eq!(empty.field_value(HeaderFooterField::PageNumber), "3");
    }

    #[test]
    fn first_page_header_and_footer_selection_respects_flag() {
        let set = HeaderFooterSet {
            header: vec![HeaderFooterItem::text("H")],
            footer: vec![HeaderFooterItem::text("F")],
            first_page_header: vec![HeaderFooterItem::text("FH")],
            first_page_footer: vec![HeaderFooterItem::text("FF")],
            different_first_page: true,
            ..HeaderFooterSet::default()
        };
        assert_eq!(header_items_for_page(&set, 0), &set.first_page_header);
        assert_eq!(header_items_for_page(&set, 1), &set.header);
        assert_eq!(footer_items_for_page(&set, 0), &set.first_page_footer);
        assert_eq!(footer_items_for_page(&set, 2), &set.footer);

        let ctx = HeaderFooterContext::new(&set, 1, 2, "x.mcrab", ".../x.mcrab", "2026-12-21");
        let resolved = resolve_header_footer_items(
            &[
                HeaderFooterItem::text("Page"),
                HeaderFooterItem::field(HeaderFooterField::TotalPages),
            ],
            &ctx,
        );
        assert_eq!(resolved_items_text(&resolved), "Page 2");
    }

    #[test]
    fn draft_and_page_geometry_report_printable_boundary_and_gutter() {
        let pages = vec![Page::default()];
        let layouts = page_layouts(&pages);
        let margins = PageSetup::default().margins.sanitized();
        let page = page_visual_geometry(&layouts[0], margins, PageViewMode::Page);
        assert!(page.gutter_rect.is_none());
        assert_eq!(page.printable_rect.x, 72.0);
        assert_eq!(page.printable_rect.y, 72.0);
        assert_eq!(page.printable_rect.width, 468.0);
        assert_eq!(page.header_band.height, 72.0);
        assert_eq!(page.footer_band.bottom(), 792.0);

        let draft = page_visual_geometry(&layouts[0], margins, PageViewMode::Draft);
        let gutter = draft.gutter_rect.expect("draft gutter");
        assert_eq!(gutter.x, 540.0);
        assert_eq!(gutter.width, 72.0);
        assert_eq!(gutter.height, 792.0);

        assert_eq!(
            header_footer_hit_test(
                &layouts,
                margins,
                PageViewMode::Page,
                Point { x: 300.0, y: 30.0 }
            ),
            Some((0, HeaderFooterBand::Header))
        );
        assert_eq!(
            header_footer_hit_test(
                &layouts,
                margins,
                PageViewMode::Page,
                Point { x: 300.0, y: 770.0 }
            ),
            Some((0, HeaderFooterBand::Footer))
        );
        assert_eq!(
            draft_gutter_at(&layouts, margins, Point { x: 560.0, y: 300.0 }),
            Some(0)
        );
        assert_eq!(
            draft_gutter_at(&layouts, margins, Point { x: 200.0, y: 300.0 }),
            None
        );
    }

    #[test]
    fn saved_path_helpers_match_converter_rules() {
        let abs = Path::new("/tmp/beam.mcrab");
        assert_eq!(file_name_display(Some(abs), "x"), "beam.mcrab");
        assert_eq!(file_path_display(Some(abs)), "/tmp/beam.mcrab");
        let rel = Path::new("docs/beam.mcrab");
        assert_eq!(file_path_display(Some(rel)), ".../docs/beam.mcrab");
        assert_eq!(file_name_display(None, ""), "Untitled");
        assert_eq!(file_path_display(None), ".../Untitled");
    }

    #[test]
    fn saved_path_helpers_handle_posix_and_windows_paths_cross_platform() {
        // POSIX absolute path; must stay unchanged even when tests run on Windows.
        assert_eq!(
            file_path_display(Some(Path::new("/tmp/beam.mcrab"))),
            "/tmp/beam.mcrab"
        );
        assert_eq!(
            file_name_display(Some(Path::new("/tmp/beam.mcrab")), "fallback"),
            "beam.mcrab"
        );

        // Windows drive-letter and UNC paths; must be treated as rooted on Unix too.
        let windows = r"C:\Users\engineer\beam.mcrab";
        assert_eq!(file_path_display(Some(Path::new(windows))), windows);
        assert_eq!(
            file_name_display(Some(Path::new(windows)), "fallback"),
            "beam.mcrab"
        );
        let forward_drive = "D:/work/beam.mcrab";
        assert_eq!(
            file_path_display(Some(Path::new(forward_drive))),
            forward_drive
        );
        assert_eq!(
            file_name_display(Some(Path::new(forward_drive)), "fallback"),
            "beam.mcrab"
        );
        let unc = r"\\server\share\beam.mcrab";
        assert_eq!(file_path_display(Some(Path::new(unc))), unc);
        assert_eq!(
            file_name_display(Some(Path::new(unc)), "fallback"),
            "beam.mcrab"
        );

        // Relative Windows-style path is shortened with the shared prefix.
        assert_eq!(
            file_path_display(Some(Path::new(r"docs\beam.mcrab"))),
            r".../docs\beam.mcrab"
        );
        assert_eq!(
            file_name_display(Some(Path::new(r"docs\beam.mcrab")), "fallback"),
            "beam.mcrab"
        );
        // Drive roots have no file name and fall back cleanly.
        assert_eq!(
            file_name_display(Some(Path::new(r"C:\")), "fallback"),
            "fallback"
        );
    }

    fn paragraph(alignment: TextAlignment, text: &str) -> ResolvedHeaderFooterParagraph {
        ResolvedHeaderFooterParagraph {
            alignment,
            runs: vec![ResolvedHeaderFooterRun::Text {
                text: text.into(),
                style: TextRunStyle::default(),
            }],
            ..ResolvedHeaderFooterParagraph::default()
        }
    }

    fn image_paragraph(height: f32) -> ResolvedHeaderFooterParagraph {
        ResolvedHeaderFooterParagraph {
            alignment: TextAlignment::Left,
            runs: vec![ResolvedHeaderFooterRun::Image {
                image: ImageContent {
                    source: mathcrab_document::ImageSource::Path("logo.png".into()),
                    display_width: 30.0,
                    display_height: height,
                    preserve_aspect_ratio: true,
                },
            }],
            ..ResolvedHeaderFooterParagraph::default()
        }
    }

    fn place(
        items: &[ResolvedHeaderFooterParagraph],
        band: &Rect,
        header: bool,
    ) -> Vec<PlacedHeaderFooterParagraph> {
        let measurer = crate::rich_text_editor::DeterministicRichTextMeasurer;
        layout_header_footer_band(items, band, header, 72.0, 72.0, &measurer)
    }

    #[test]
    fn left_center_and_right_items_share_one_row() {
        let band = Rect::new(0.0, 0.0, 612.0, 72.0);
        let mut large = paragraph(TextAlignment::Right, "Page 1");
        if let ResolvedHeaderFooterRun::Text { style, .. } = &mut large.runs[0] {
            style.font_size = Some(18.0);
        }
        let items = [
            paragraph(TextAlignment::Left, "Title"),
            paragraph(TextAlignment::Center, "Draft"),
            large,
            paragraph(TextAlignment::Left, "Second line"),
        ];
        let placed = place(&items, &band, true);
        let rows: Vec<usize> = placed.iter().map(|cell| cell.row).collect();
        assert_eq!(rows, [0, 0, 0, 1]);
        let baselines: Vec<f32> = placed
            .iter()
            .map(|cell| match &cell.content {
                HeaderFooterCellContent::Text(layout) => cell.y + layout.lines[0].baseline,
                HeaderFooterCellContent::Inline(_) => panic!("text expected"),
            })
            .collect();
        assert!((baselines[0] - baselines[1]).abs() < 1e-3);
        assert!((baselines[0] - baselines[2]).abs() < 1e-3);
        assert!(placed[3].y >= placed[2].y + placed[2].height - 1e-3);
    }

    #[test]
    fn overlapping_wrapped_or_equally_aligned_items_stack() {
        let band = Rect::new(0.0, 0.0, 612.0, 72.0);
        let half = "x".repeat(70);
        for items in [
            [
                paragraph(TextAlignment::Left, &half),
                paragraph(TextAlignment::Right, &half),
            ],
            [
                paragraph(TextAlignment::Left, &"long words ".repeat(40)),
                paragraph(TextAlignment::Right, "1"),
            ],
            [
                paragraph(TextAlignment::Right, "a"),
                paragraph(TextAlignment::Right, "b"),
            ],
            [
                paragraph(TextAlignment::Justify, "a"),
                paragraph(TextAlignment::Right, "b"),
            ],
        ] {
            let placed = place(&items, &band, true);
            assert_eq!((placed[0].row, placed[1].row), (0, 1), "{items:?}");
            assert!(placed[1].y >= placed[0].y + placed[0].height - 1e-3);
        }
    }

    #[test]
    fn images_stay_inside_header_and_footer_bands() {
        for (header, band) in [
            (true, Rect::new(0.0, 0.0, 612.0, 72.0)),
            (false, Rect::new(0.0, 720.0, 612.0, 72.0)),
        ] {
            for height in [15.0, 47.0, 400.0] {
                let items = [
                    image_paragraph(height),
                    paragraph(TextAlignment::Right, "Page 1"),
                ];
                let placed = place(&items, &band, header);
                assert_eq!(placed[1].row, 0, "a logo shares its row");
                let HeaderFooterCellContent::Inline(rects) = &placed[0].content else {
                    panic!("image cell expected");
                };
                assert!(rects[0].y >= band.y + HEADER_FOOTER_PADDING_PT - 1e-3);
                assert!(rects[0].bottom() <= band.bottom() - HEADER_FOOTER_PADDING_PT + 1e-3);
            }
        }
    }

    #[test]
    fn placed_items_keep_their_corner_and_leave_the_flow_alone() {
        use mathcrab_core::Expr;
        for (header, band) in [
            (true, Rect::new(0.0, 0.0, 612.0, 72.0)),
            (false, Rect::new(0.0, 720.0, 612.0, 72.0)),
        ] {
            let items = [
                HeaderFooterItem::text("Page "),
                HeaderFooterItem::text("Draft").at(200.0, 30.0),
                HeaderFooterItem::field(HeaderFooterField::PageNumber),
                HeaderFooterItem::math(Statement::Evaluate(Expr::Number(2.0))).at(300.0, 20.0),
                HeaderFooterItem::text("right edge").at(605.0, 90.0),
            ];
            let context =
                HeaderFooterContext::new(&HeaderFooterSet::default(), 1, 3, "a", "a", "d");
            let paragraphs = resolve_header_footer_items(&items, &context);
            assert_eq!(paragraphs[0].items, [0, 2]);
            assert_eq!(paragraphs[0].display_text().as_deref(), Some("Page 2"));
            let placed = place(&paragraphs, &band, header);
            let entries = header_footer_entries(&paragraphs, &placed);
            assert_eq!(entries.len(), 4);
            assert!(entries[0].flowing && entries[0].kind == HeaderFooterEntryKind::Text);
            let at = |entry: &HeaderFooterEntry| (entry.rect.x - band.x, entry.rect.y - band.y);
            assert_eq!(at(&entries[1]), (200.0, 30.0));
            assert_eq!(entries[2].kind, HeaderFooterEntryKind::Math);
            assert_eq!(at(&entries[2]), (300.0, 20.0));
            // Text past the edge moves back inside.
            assert!(entries[3].rect.right() <= band.right() + 0.1);
            assert!(entries[3].rect.bottom() <= band.bottom() + 0.1);
        }
    }

    #[test]
    fn placed_text_box_aligns_and_wraps_inside_its_width() {
        let band = Rect::new(0.0, 0.0, 612.0, 72.0);
        let mut item = paragraph(TextAlignment::Right, "Page 1");
        item.position = Some(Position { x: 72.0, y: 20.0 });
        item.size = Some(Size {
            width: 468.0,
            height: 12.0,
        });
        let placed = place(std::slice::from_ref(&item), &band, true);
        assert!((placed[0].rect().right() - 540.0).abs() < 0.1);
        item.size = Some(Size {
            width: 20.0,
            height: 12.0,
        });
        let placed = place(&[item], &band, true);
        let HeaderFooterCellContent::Text(layout) = &placed[0].content else {
            panic!("text cell expected");
        };
        assert!(layout.lines.len() > 1);
    }

    #[test]
    fn placed_images_shrink_to_the_band() {
        let band = Rect::new(0.0, 0.0, 612.0, 72.0);
        let mut item = image_paragraph(144.0);
        item.position = Some(Position { x: 600.0, y: 10.0 });
        let rect = place(&[item], &band, true)[0].rect();
        assert_eq!((rect.width, rect.height), (15.0, 72.0));
        assert_eq!((rect.x, rect.y), (597.0, 0.0));
    }
}
