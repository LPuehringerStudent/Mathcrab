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
    GridSize, HeaderFooterField, HeaderFooterItem, HeaderFooterRichText, HeaderFooterRun,
    HeaderFooterRunContent, HeaderFooterSet, ImageContent, InlineNode, MAX_FONT_FAMILY_BYTES,
    MAX_HEADER_FOOTER_ITEMS, MAX_PAGE_NUMBER, MAX_TOTAL_PAGES_OFFSET, Page, PageViewMode,
    Paragraph, ParagraphStyle, RichTextDocument, TextAlignment, TextRunStyle,
};

use crate::domain::PageLayout;
use crate::page_setup::Margins;
use crate::render_bridge::{Point, Rect};
use crate::rich_text_editor::{
    RichTextLayout, RichTextLayoutOptions, RichTextMeasurer, RunFont, layout_rich_text,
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
    /// A math region rendered from its linear source.
    Math {
        /// Original statement AST.
        statement: Statement,
        /// Linear source text used for drawing.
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
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedHeaderFooterParagraph {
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
/// their own image path. Text, field and math runs become styled inline runs so
/// the shared proportional rich-text engine handles fonts, wrapping and
/// alignment.
pub fn resolved_paragraph_to_rich_text(
    paragraph: &ResolvedHeaderFooterParagraph,
) -> RichTextDocument {
    let inlines = paragraph
        .runs
        .iter()
        .filter_map(|run| match run {
            ResolvedHeaderFooterRun::Text { text, style }
            | ResolvedHeaderFooterRun::Field {
                value: text, style, ..
            }
            | ResolvedHeaderFooterRun::Math {
                source: text,
                style,
                ..
            } => Some(InlineNode::Run {
                text: text.clone(),
                style: style.clone(),
            }),
            ResolvedHeaderFooterRun::Image { .. } => None,
        })
        .collect();
    RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle {
            alignment: paragraph.alignment,
            ..ParagraphStyle::default()
        },
        inlines,
    )])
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

fn resolve_legacy_item(
    item: &HeaderFooterItem,
    context: &HeaderFooterContext,
) -> Option<ResolvedHeaderFooterRun> {
    let style = TextRunStyle::default();
    match item {
        HeaderFooterItem::Text(text) => Some(ResolvedHeaderFooterRun::Text {
            text: text.clone(),
            style,
        }),
        HeaderFooterItem::Field(field) => Some(ResolvedHeaderFooterRun::Field {
            field: *field,
            value: context.field_value(*field),
            style,
        }),
        HeaderFooterItem::Math(statement) => Some(ResolvedHeaderFooterRun::Math {
            statement: statement.clone(),
            source: mathcrab_render::to_text(statement),
            style,
        }),
        HeaderFooterItem::Image(image) => Some(ResolvedHeaderFooterRun::Image {
            image: image.clone(),
        }),
        HeaderFooterItem::RichText(_) => None,
    }
}

/// Resolve items for one page into aligned paragraphs with styled runs.
///
/// Consecutive legacy items keep their historical single-line, left-aligned
/// flow; each [`HeaderFooterItem::RichText`] becomes its own aligned paragraph.
pub fn resolve_header_footer_items(
    items: &[HeaderFooterItem],
    context: &HeaderFooterContext,
) -> Vec<ResolvedHeaderFooterParagraph> {
    let mut paragraphs = Vec::new();
    let mut legacy_runs: Vec<ResolvedHeaderFooterRun> = Vec::new();
    for item in items {
        match item {
            HeaderFooterItem::RichText(rich) => {
                if !legacy_runs.is_empty() {
                    paragraphs.push(ResolvedHeaderFooterParagraph {
                        alignment: TextAlignment::Left,
                        runs: std::mem::take(&mut legacy_runs),
                    });
                }
                let runs = rich
                    .runs
                    .iter()
                    .map(|run| {
                        let style = run.style.clone();
                        match &run.content {
                            HeaderFooterRunContent::Text(text) => ResolvedHeaderFooterRun::Text {
                                text: text.clone(),
                                style,
                            },
                            HeaderFooterRunContent::Field(field) => {
                                ResolvedHeaderFooterRun::Field {
                                    field: *field,
                                    value: context.field_value(*field),
                                    style,
                                }
                            }
                            HeaderFooterRunContent::Math(statement) => {
                                ResolvedHeaderFooterRun::Math {
                                    statement: statement.clone(),
                                    source: mathcrab_render::to_text(statement),
                                    style,
                                }
                            }
                        }
                    })
                    .collect();
                paragraphs.push(ResolvedHeaderFooterParagraph {
                    alignment: rich.alignment,
                    runs,
                });
            }
            legacy => {
                if let Some(run) = resolve_legacy_item(legacy, context) {
                    legacy_runs.push(run);
                }
            }
        }
    }
    if !legacy_runs.is_empty() {
        paragraphs.push(ResolvedHeaderFooterParagraph {
            alignment: TextAlignment::Left,
            runs: legacy_runs,
        });
    }
    paragraphs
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
    /// Styled text; segment x coordinates are relative to the left margin and
    /// baselines are relative to the paragraph top.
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
    /// Top of the paragraph in the band's coordinate space.
    pub y: f32,
    /// Paragraph height in points.
    pub height: f32,
    /// Laid-out content.
    pub content: HeaderFooterCellContent,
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
/// The canvas, the editor preview and the PDF export all draw this layout.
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
    let mut row_extents: Vec<(TextAlignment, (f32, f32))> = Vec::new();
    let mut row = 0;
    for (paragraph, item) in items.iter().enumerate() {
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
            let layout = layout_rich_text(
                &resolved_paragraph_to_rich_text(item),
                wrap_width,
                font_size,
                measurer,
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
            if paragraph > 0 {
                row += 1;
            }
        }
        if let Some(extent) = extent {
            row_extents.push((item.alignment, extent));
        }
        placed.push(PlacedHeaderFooterParagraph {
            paragraph,
            row,
            y: 0.0,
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
    placed
}

/// Clean a font family typed into the editor without disturbing the caret.
///
/// Spaces are kept because names such as `Times New Roman` pass through a
/// trailing space while being typed; [`HeaderFooterEditor::apply_to_set`]
/// trims them. The length limit counts bytes, as the document validator does.
pub fn font_family_input(text: &str) -> Option<String> {
    let mut clean = String::new();
    for ch in text.chars().filter(|ch| !ch.is_control()) {
        if clean.len() + ch.len_utf8() > MAX_FONT_FAMILY_BYTES {
            break;
        }
        clean.push(ch);
    }
    (!clean.is_empty()).then_some(clean)
}

/// Copy of `set` with surrounding whitespace removed from font families.
fn with_trimmed_font_families(set: &HeaderFooterSet) -> HeaderFooterSet {
    let mut set = set.clone();
    for items in [
        &mut set.header,
        &mut set.footer,
        &mut set.first_page_header,
        &mut set.first_page_footer,
    ] {
        for item in items {
            let HeaderFooterItem::RichText(rich) = item else {
                continue;
            };
            for run in &mut rich.runs {
                if let Some(family) = &run.style.font_family {
                    let trimmed = family.trim();
                    run.style.font_family = (!trimmed.is_empty()).then(|| trimmed.to_string());
                }
            }
        }
    }
    set
}

/// True when an item would draw something.
fn item_has_content(item: &HeaderFooterItem) -> bool {
    match item {
        HeaderFooterItem::Text(text) => !text.trim().is_empty(),
        HeaderFooterItem::RichText(rich) => rich.runs.iter().any(|run| match &run.content {
            HeaderFooterRunContent::Text(text) => !text.trim().is_empty(),
            HeaderFooterRunContent::Field(_) | HeaderFooterRunContent::Math(_) => true,
        }),
        HeaderFooterItem::Math(_) | HeaderFooterItem::Image(_) | HeaderFooterItem::Field(_) => true,
    }
}

/// Committed header/footer set plus in-progress editing state.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterEditor {
    /// Which band is being edited.
    pub band: HeaderFooterBand,
    /// Whether the first-page variant of the band is being edited.
    pub first_page: bool,
    /// Working copy of every header/footer slot and pagination setting.
    pub working: HeaderFooterSet,
    /// Stable widget ids parallel to the active slot's items.
    pub item_ids: Vec<u64>,
    next_item_id: u64,
    /// Selected item index for list actions, when any.
    pub selected: Option<usize>,
    /// In-progress math source text keyed by stable widget key while invalid.
    pub math_drafts: BTreeMap<String, String>,
    /// Parse diagnostics for math source drafts.
    pub math_errors: BTreeMap<String, String>,
    /// True while the dialog asks whether to discard unsaved changes.
    pub confirm_discard: bool,
    /// Set the editor was opened with, for detecting unsaved changes.
    original: HeaderFooterSet,
    /// Active slot's items when the first-page flag was last synchronized.
    synced_items: Vec<HeaderFooterItem>,
}

impl HeaderFooterEditor {
    /// Start editing the selected band of `set`.
    pub fn begin(set: &HeaderFooterSet, band: HeaderFooterBand, first_page: bool) -> Self {
        let mut editor = Self {
            band,
            first_page,
            working: set.clone(),
            item_ids: Vec::new(),
            next_item_id: 1,
            selected: None,
            math_drafts: BTreeMap::new(),
            math_errors: BTreeMap::new(),
            confirm_discard: false,
            original: with_trimmed_font_families(set),
            synced_items: Vec::new(),
        };
        editor.refresh_slot_ids();
        editor
    }

    fn refresh_slot_ids(&mut self) {
        let len = self.active_items().len();
        self.item_ids = (1..=len as u64).collect();
        self.next_item_id = len as u64 + 1;
        self.selected = None;
        self.math_drafts.clear();
        self.math_errors.clear();
        self.synced_items = self.active_items().clone();
    }

    /// Whether closing the editor now would lose changes.
    pub fn is_dirty(&self) -> bool {
        !self.math_errors.is_empty() || with_trimmed_font_families(&self.working) != self.original
    }

    /// First item whose math source does not parse, as `(index, message)`.
    pub fn first_math_error(&self) -> Option<(usize, &str)> {
        self.item_ids.iter().enumerate().find_map(|(index, id)| {
            self.math_errors
                .iter()
                .find(|(key, _)| math_key_belongs_to(key, *id))
                .map(|(_, message)| (index, message.as_str()))
        })
    }

    /// Forget math source drafts and errors of one item.
    fn forget_math(&mut self, id: u64) {
        self.math_drafts
            .retain(|key, _| !math_key_belongs_to(key, id));
        self.math_errors
            .retain(|key, _| !math_key_belongs_to(key, id));
    }

    /// Turn on "different first page" after content was added to a first-page
    /// slot. Merely viewing the slot leaves the option alone.
    pub fn sync_first_page_flag(&mut self) {
        if !self.first_page || *self.active_items() == self.synced_items {
            return;
        }
        self.synced_items = self.active_items().clone();
        if self.synced_items.iter().any(item_has_content) {
            self.working.different_first_page = true;
        }
    }

    fn active_items(&self) -> &Vec<HeaderFooterItem> {
        match (self.band, self.first_page) {
            (HeaderFooterBand::Header, false) => &self.working.header,
            (HeaderFooterBand::Footer, false) => &self.working.footer,
            (HeaderFooterBand::Header, true) => &self.working.first_page_header,
            (HeaderFooterBand::Footer, true) => &self.working.first_page_footer,
        }
    }

    fn active_items_mut(&mut self) -> &mut Vec<HeaderFooterItem> {
        match (self.band, self.first_page) {
            (HeaderFooterBand::Header, false) => &mut self.working.header,
            (HeaderFooterBand::Footer, false) => &mut self.working.footer,
            (HeaderFooterBand::Header, true) => &mut self.working.first_page_header,
            (HeaderFooterBand::Footer, true) => &mut self.working.first_page_footer,
        }
    }

    /// Draft items currently being edited.
    pub fn items(&self) -> &[HeaderFooterItem] {
        self.active_items()
    }

    /// Mutable view of the active slot's items without changing item count.
    pub fn items_mut(&mut self) -> &mut [HeaderFooterItem] {
        self.active_items_mut()
    }

    /// Stable widget ids parallel to [`Self::items`].
    pub fn ids(&self) -> &[u64] {
        &self.item_ids
    }

    /// Switch the edited slot without discarding working edits.
    ///
    /// Refused while a math item is invalid, because its source text exists
    /// only in the draft and would be lost.
    pub fn switch_slot(&mut self, band: HeaderFooterBand, first_page: bool) -> bool {
        if (self.band == band && self.first_page == first_page) || !self.math_errors.is_empty() {
            return false;
        }
        self.sync_first_page_flag();
        self.band = band;
        self.first_page = first_page;
        self.refresh_slot_ids();
        true
    }

    /// Set the "different first page" option, switching back to the regular
    /// slot when the first-page variant is disabled while editing it.
    pub fn set_different_first_page(&mut self, different: bool) -> bool {
        if self.working.different_first_page == different {
            return false;
        }
        if !different && self.first_page && !self.switch_slot(self.band, false) {
            return false;
        }
        self.working.different_first_page = different;
        true
    }

    /// Set the starting page number, clamped to the persisted range.
    pub fn set_starting_page_number(&mut self, value: u32) -> bool {
        let value = value.min(MAX_PAGE_NUMBER);
        if self.working.starting_page_number == value {
            return false;
        }
        self.working.starting_page_number = value;
        true
    }

    /// Set the signed total-pages offset, clamped to the persisted range.
    pub fn set_total_pages_offset(&mut self, value: i32) -> bool {
        let value = value.clamp(-MAX_TOTAL_PAGES_OFFSET, MAX_TOTAL_PAGES_OFFSET);
        if self.working.total_pages_offset == value {
            return false;
        }
        self.working.total_pages_offset = value;
        true
    }

    fn push_item(&mut self, item: HeaderFooterItem) -> bool {
        if self.active_items().len() >= MAX_HEADER_FOOTER_ITEMS {
            return false;
        }
        let id = self.next_item_id.max(1);
        self.next_item_id = id.saturating_add(1);
        let len = {
            let items = self.active_items_mut();
            items.push(item);
            items.len()
        };
        self.item_ids.push(id);
        self.selected = len.checked_sub(1);
        true
    }

    /// Append a dynamic field item.
    pub fn insert_field(&mut self, field: HeaderFooterField) -> bool {
        self.push_item(HeaderFooterItem::Field(field))
    }

    /// Append a plain text item.
    pub fn insert_text(&mut self, text: impl Into<String>) -> bool {
        self.push_item(HeaderFooterItem::Text(text.into()))
    }

    /// Append a math item.
    pub fn insert_math(&mut self, statement: Statement) -> bool {
        self.push_item(HeaderFooterItem::Math(statement))
    }

    /// Append an image item.
    pub fn insert_image(&mut self, image: ImageContent) -> bool {
        self.push_item(HeaderFooterItem::Image(image))
    }

    /// Append a formatted rich-text paragraph.
    pub fn insert_rich_text(
        &mut self,
        alignment: TextAlignment,
        runs: Vec<HeaderFooterRun>,
    ) -> bool {
        self.push_item(HeaderFooterItem::RichText(HeaderFooterRichText {
            alignment,
            runs,
        }))
    }

    /// Replace the text of an existing plain-text (or single text-run rich) item.
    pub fn set_text(&mut self, index: usize, text: impl Into<String>) -> bool {
        let Some(item) = self.active_items_mut().get_mut(index) else {
            return false;
        };
        match item {
            HeaderFooterItem::Text(existing) => {
                *existing = text.into();
                true
            }
            HeaderFooterItem::RichText(rich) if rich.runs.len() == 1 => {
                if let HeaderFooterRunContent::Text(existing) = &mut rich.runs[0].content {
                    *existing = text.into();
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Replace the field of a single-field item.
    pub fn set_field(&mut self, index: usize, field: HeaderFooterField) -> bool {
        let Some(item) = self.active_items_mut().get_mut(index) else {
            return false;
        };
        match item {
            HeaderFooterItem::Field(existing) => {
                *existing = field;
                true
            }
            HeaderFooterItem::RichText(rich) if rich.runs.len() == 1 => {
                if let HeaderFooterRunContent::Field(existing) = &mut rich.runs[0].content {
                    *existing = field;
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Convert a legacy text, field or math item to a formatted paragraph.
    ///
    /// Image items stay legacy images; returns `false` for them and when
    /// `index` is out of range.
    pub fn ensure_rich(&mut self, index: usize) -> bool {
        let Some(item) = self.active_items().get(index).cloned() else {
            return false;
        };
        if matches!(item, HeaderFooterItem::RichText(_)) {
            return true;
        }
        let style = TextRunStyle::default();
        let content = match item {
            HeaderFooterItem::Text(text) => HeaderFooterRunContent::Text(text),
            HeaderFooterItem::Field(field) => HeaderFooterRunContent::Field(field),
            HeaderFooterItem::Math(statement) => HeaderFooterRunContent::Math(statement),
            HeaderFooterItem::Image(_) | HeaderFooterItem::RichText(_) => return false,
        };
        self.active_items_mut()[index] = HeaderFooterItem::RichText(HeaderFooterRichText {
            alignment: TextAlignment::Left,
            runs: vec![HeaderFooterRun { content, style }],
        });
        // Math source keeps its draft and error under the inline run's key.
        if let Some(id) = self.item_ids.get(index) {
            let (from, to) = (math_item_key(*id), math_run_key(*id, 0));
            for map in [&mut self.math_drafts, &mut self.math_errors] {
                if let Some(value) = map.remove(&from) {
                    map.insert(to.clone(), value);
                }
            }
        }
        true
    }

    /// Set alignment on a text/field/math item, converting legacy items first.
    pub fn set_item_alignment(&mut self, index: usize, alignment: TextAlignment) -> bool {
        if !self.ensure_rich(index) {
            return false;
        }
        let Some(HeaderFooterItem::RichText(rich)) = self.active_items_mut().get_mut(index) else {
            return false;
        };
        if rich.alignment == alignment {
            return false;
        }
        rich.alignment = alignment;
        true
    }

    /// Apply a character-style update to every run of a formatted item.
    pub fn update_item_style(
        &mut self,
        index: usize,
        mut update: impl FnMut(&mut TextRunStyle),
    ) -> bool {
        if !self.ensure_rich(index) {
            return false;
        }
        let Some(HeaderFooterItem::RichText(rich)) = self.active_items_mut().get_mut(index) else {
            return false;
        };
        for run in &mut rich.runs {
            update(&mut run.style);
        }
        true
    }

    /// Append an inline field run to a formatted paragraph.
    pub fn insert_inline_field(&mut self, index: usize, field: HeaderFooterField) -> bool {
        if !self.ensure_rich(index) {
            return false;
        }
        let Some(HeaderFooterItem::RichText(rich)) = self.active_items_mut().get_mut(index) else {
            return false;
        };
        if rich.runs.len() >= MAX_HEADER_FOOTER_ITEMS {
            return false;
        }
        rich.runs.push(HeaderFooterRun {
            content: HeaderFooterRunContent::Field(field),
            style: TextRunStyle::default(),
        });
        true
    }

    /// Append an inline math run to a formatted paragraph.
    pub fn insert_inline_math(&mut self, index: usize, statement: Statement) -> bool {
        if !self.ensure_rich(index) {
            return false;
        }
        let Some(HeaderFooterItem::RichText(rich)) = self.active_items_mut().get_mut(index) else {
            return false;
        };
        if rich.runs.len() >= MAX_HEADER_FOOTER_ITEMS {
            return false;
        }
        rich.runs.push(HeaderFooterRun {
            content: HeaderFooterRunContent::Math(statement),
            style: TextRunStyle::default(),
        });
        true
    }

    /// Parse and replace a legacy math item's statement.
    pub fn set_math_source(&mut self, index: usize, source: &str) -> Result<(), String> {
        let statement = mathcrab_parser::parse_statement(source).map_err(|err| err.to_string())?;
        if let Some(id) = self.item_ids.get(index).copied() {
            self.forget_math(id);
        }
        let Some(item) = self.active_items_mut().get_mut(index) else {
            return Err("header/footer item index is out of range".to_string());
        };
        match item {
            HeaderFooterItem::Math(existing) => {
                *existing = statement;
                Ok(())
            }
            HeaderFooterItem::RichText(rich) => {
                let run = rich
                    .runs
                    .iter_mut()
                    .find_map(|run| match &mut run.content {
                        HeaderFooterRunContent::Math(existing) => Some(existing),
                        _ => None,
                    })
                    .ok_or_else(|| "header/footer item has no math run".to_string())?;
                *run = statement;
                Ok(())
            }
            _ => Err("header/footer item is not math".to_string()),
        }
    }

    /// Remove the item at `index`, returning `true` when one was removed.
    pub fn remove_item(&mut self, index: usize) -> bool {
        let len = self.active_items().len();
        if index >= len {
            return false;
        }
        self.active_items_mut().remove(index);
        if index < self.item_ids.len() {
            let id = self.item_ids.remove(index);
            self.forget_math(id);
        }
        self.selected = match self.selected {
            Some(selected) if selected == index => None,
            Some(selected) if selected > index => Some(selected - 1),
            other => other,
        };
        true
    }

    /// Move an item to an absolute index in `0..len`.
    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        let len = self.active_items().len();
        if from >= len || to >= len || from == to {
            return false;
        }
        let items = self.active_items_mut();
        let item = items.remove(from);
        items.insert(to, item);
        if from < self.item_ids.len() && to < self.item_ids.len() {
            let id = self.item_ids.remove(from);
            self.item_ids.insert(to, id);
        }
        self.selected = Some(to);
        true
    }

    /// Move the item one position toward the start of the list.
    pub fn move_item_up(&mut self, index: usize) -> bool {
        index > 0 && self.move_item(index, index - 1)
    }

    /// Move the item one position toward the end of the list.
    pub fn move_item_down(&mut self, index: usize) -> bool {
        let len = self.active_items().len();
        index + 1 < len && self.move_item(index, index + 1)
    }

    /// Write the working draft back into `set`, trimming font family names.
    pub fn apply_to_set(&self, set: &mut HeaderFooterSet) {
        *set = with_trimmed_font_families(&self.working);
    }
}

/// Draft key of a standalone math item.
pub fn math_item_key(id: u64) -> String {
    format!("item-{id}")
}

/// Draft key of an inline math run.
pub fn math_run_key(id: u64, run: usize) -> String {
    format!("run-{id}-{run}")
}

fn math_key_belongs_to(key: &str, id: u64) -> bool {
    key == math_item_key(id) || key.starts_with(&format!("run-{id}-"))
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

/// Page-local y coordinate where a new area's children begin (below its band).
pub fn default_header_text_for_band(band: HeaderFooterBand) -> &'static str {
    match band {
        HeaderFooterBand::Header => "Header",
        HeaderFooterBand::Footer => "Footer",
    }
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
            header: vec![HeaderFooterItem::Text("H".into())],
            footer: vec![HeaderFooterItem::Text("F".into())],
            first_page_header: vec![HeaderFooterItem::Text("FH".into())],
            first_page_footer: vec![HeaderFooterItem::Text("FF".into())],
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
                HeaderFooterItem::Text("Page".into()),
                HeaderFooterItem::Field(HeaderFooterField::TotalPages),
            ],
            &ctx,
        );
        assert_eq!(resolved_items_text(&resolved), "Page 2");
    }

    #[test]
    fn header_footer_editor_round_trips_and_edits_items() {
        let mut set = HeaderFooterSet::default();
        let mut editor = HeaderFooterEditor::begin(&set, HeaderFooterBand::Header, false);
        editor.insert_text("Title: ");
        editor.insert_field(HeaderFooterField::FileName);
        editor.insert_field(HeaderFooterField::PageNumber);
        assert!(editor.set_text(0, "Report: "));
        assert!(!editor.set_text(1, "nope"));
        assert!(editor.remove_item(2));
        editor.apply_to_set(&mut set);
        assert_eq!(
            set.header,
            vec![
                HeaderFooterItem::Text("Report: ".into()),
                HeaderFooterItem::Field(HeaderFooterField::FileName),
            ]
        );
        let mut footer = HeaderFooterEditor::begin(&set, HeaderFooterBand::Footer, false);
        footer.insert_field(HeaderFooterField::TotalPages);
        footer.apply_to_set(&mut set);
        assert_eq!(
            set.footer,
            vec![HeaderFooterItem::Field(HeaderFooterField::TotalPages)]
        );
        assert_eq!(
            header_footer_field_label(HeaderFooterField::SavedDate),
            "SavedDate"
        );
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

    #[test]
    fn header_footer_editor_ids_stay_stable_across_remove_add_and_switch() {
        use mathcrab_document::{HeaderFooterField, HeaderFooterItem};

        let mut set = HeaderFooterSet {
            header: vec![
                HeaderFooterItem::Text("one".into()),
                HeaderFooterItem::Text("two".into()),
                HeaderFooterItem::Text("three".into()),
            ],
            footer: vec![HeaderFooterItem::Field(HeaderFooterField::PageNumber)],
            ..HeaderFooterSet::default()
        };
        let mut editor = HeaderFooterEditor::begin(&set, HeaderFooterBand::Header, false);
        assert_eq!(editor.ids(), &[1, 2, 3]);
        assert!(editor.remove_item(1));
        assert_eq!(editor.ids(), &[1, 3]);
        assert_eq!(editor.items()[1], HeaderFooterItem::Text("three".into()));
        assert!(editor.insert_text("four"));
        assert_eq!(editor.ids(), &[1, 3, 4]);
        assert!(editor.move_item_up(1));
        assert_eq!(editor.ids(), &[3, 1, 4]);
        assert_eq!(editor.items()[0], HeaderFooterItem::Text("three".into()));
        assert!(editor.move_item_down(0));
        assert_eq!(editor.ids(), &[1, 3, 4]);

        assert!(editor.switch_slot(HeaderFooterBand::Footer, false));
        assert_eq!(editor.ids(), &[1]);
        assert_eq!(
            editor.items(),
            &[HeaderFooterItem::Field(HeaderFooterField::PageNumber)]
        );
        assert!(editor.switch_slot(HeaderFooterBand::Header, true));
        assert!(editor.items().is_empty());
        assert!(editor.set_different_first_page(true));
        assert!(editor.working.different_first_page);
        assert!(editor.set_starting_page_number(7));
        assert!(editor.set_total_pages_offset(-2));
        assert!(editor.set_starting_page_number(u32::MAX));
        assert_eq!(editor.working.starting_page_number, MAX_PAGE_NUMBER);
        assert!(!editor.set_starting_page_number(MAX_PAGE_NUMBER));
        editor.apply_to_set(&mut set);
        assert_eq!(set.starting_page_number, MAX_PAGE_NUMBER);
        assert_eq!(set.total_pages_offset, -2);
        assert!(set.different_first_page);
        assert_eq!(set.header.len(), 3);
    }

    #[test]
    fn header_footer_editor_formats_fields_math_and_images() {
        use mathcrab_core::Expr;
        use mathcrab_document::{HeaderFooterField, HeaderFooterItem};

        let mut set = HeaderFooterSet {
            header: vec![HeaderFooterItem::Text("Page ".into())],
            ..HeaderFooterSet::default()
        };
        let mut editor = HeaderFooterEditor::begin(&set, HeaderFooterBand::Header, false);
        assert!(editor.insert_inline_field(0, HeaderFooterField::PageNumber));
        assert!(editor.update_item_style(0, |style| {
            style.bold = true;
            style.italic = true;
            style.underline = true;
            style.font_size = Some(14.0);
            style.font_family = Some("Tahoma".into());
            style.color = Some("#c00000".into());
        }));
        assert!(editor.set_item_alignment(0, TextAlignment::Center));
        assert!(editor.insert_field(HeaderFooterField::TotalPages));
        assert!(editor.insert_math(Statement::Evaluate(Expr::Number(2.0))));
        assert!(editor.set_math_source(2, "x + 1").is_ok());
        let image = ImageContent {
            source: mathcrab_document::ImageSource::Path("logo.png".into()),
            display_width: 30.0,
            display_height: 12.0,
            preserve_aspect_ratio: true,
        };
        assert!(editor.insert_image(image.clone()));
        assert!(editor.item_ids.len() == 4);
        editor.apply_to_set(&mut set);

        let context =
            HeaderFooterContext::new(&set, 1, 3, "beam.mcrab", ".../beam.mcrab", "2026-12-23");
        let paragraphs = resolve_header_footer_items(&set.header, &context);
        assert_eq!(paragraphs.len(), 2);
        assert_eq!(paragraphs[0].alignment, TextAlignment::Center);
        assert_eq!(paragraphs[0].runs.len(), 2);
        let ResolvedHeaderFooterRun::Text { text, style } = &paragraphs[0].runs[0] else {
            panic!("styled text expected");
        };
        assert_eq!(text, "Page ");
        assert!(style.bold && style.italic && style.underline);
        assert_eq!(style.font_size, Some(14.0));
        assert_eq!(style.color.as_deref(), Some("#c00000"));
        let ResolvedHeaderFooterRun::Field {
            field,
            value,
            style,
        } = &paragraphs[0].runs[1]
        else {
            panic!("inline field expected");
        };
        assert_eq!(*field, HeaderFooterField::PageNumber);
        assert_eq!(value, "2");
        assert!(style.bold);
        let math = resolved_items_text(&paragraphs);
        assert!(math.contains("Page"), "{math}");
        assert!(math.contains('2'), "{math}");
        assert!(math.contains("x + 1"), "{math}");
        assert_eq!(paragraphs[1].runs.len(), 3);
        assert_eq!(
            paragraphs[1].runs[2],
            ResolvedHeaderFooterRun::Image { image }
        );
        let rich = resolved_paragraph_to_rich_text(&paragraphs[0]);
        assert_eq!(rich.paragraphs.len(), 1);
        assert_eq!(rich.paragraphs[0].style.alignment, TextAlignment::Center);
        assert_eq!(rich.paragraphs[0].inlines.len(), 2);
        assert_eq!(
            paragraphs[0].runs[0]
                .style()
                .unwrap()
                .font_family
                .as_deref(),
            Some("Tahoma")
        );
    }

    fn paragraph(alignment: TextAlignment, text: &str) -> ResolvedHeaderFooterParagraph {
        ResolvedHeaderFooterParagraph {
            alignment,
            runs: vec![ResolvedHeaderFooterRun::Text {
                text: text.into(),
                style: TextRunStyle::default(),
            }],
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
    fn font_family_limit_counts_bytes_and_commit_trims() {
        assert_eq!(font_family_input("Times "), Some("Times ".into()));
        assert_eq!(font_family_input("\n"), None);
        let long = font_family_input(&"é".repeat(MAX_FONT_FAMILY_BYTES)).unwrap();
        assert_eq!(long.len(), MAX_FONT_FAMILY_BYTES);

        let mut set = HeaderFooterSet {
            header: vec![HeaderFooterItem::Text("a".into())],
            ..HeaderFooterSet::default()
        };
        let mut editor = HeaderFooterEditor::begin(&set, HeaderFooterBand::Header, false);
        for (typed, stored) in [(" Times New Roman ", Some("Times New Roman")), ("  ", None)] {
            editor.update_item_style(0, |style| style.font_family = font_family_input(typed));
            editor.apply_to_set(&mut set);
            let HeaderFooterItem::RichText(rich) = &set.header[0] else {
                panic!("formatted item expected");
            };
            assert_eq!(rich.runs[0].style.font_family.as_deref(), stored);
        }
    }

    #[test]
    fn first_page_flag_follows_added_content_only() {
        let set = HeaderFooterSet::default();
        let mut editor = HeaderFooterEditor::begin(&set, HeaderFooterBand::Header, true);
        editor.sync_first_page_flag();
        assert!(!editor.working.different_first_page && !editor.is_dirty());
        editor.insert_text("");
        editor.sync_first_page_flag();
        assert!(!editor.working.different_first_page);
        editor.set_text(0, "Cover");
        editor.sync_first_page_flag();
        assert!(editor.working.different_first_page && editor.is_dirty());
        // Turning the option off again sticks, even when the slot is reopened.
        assert!(editor.set_different_first_page(false));
        assert!(editor.switch_slot(HeaderFooterBand::Header, true));
        editor.sync_first_page_flag();
        assert!(!editor.working.different_first_page);
    }

    #[test]
    fn invalid_math_blocks_slot_changes_and_follows_its_item() {
        let mut editor =
            HeaderFooterEditor::begin(&HeaderFooterSet::default(), HeaderFooterBand::Header, false);
        editor.insert_text("title");
        editor.insert_math(Statement::Evaluate(mathcrab_core::Expr::Number(1.0)));
        editor.math_drafts.insert(math_item_key(2), "1 +".into());
        editor.math_errors.insert(math_item_key(2), "bad".into());
        assert_eq!(editor.first_math_error(), Some((1, "bad")));
        assert!(!editor.switch_slot(HeaderFooterBand::Footer, false));
        // Formatting the item keeps both the source text and the error.
        assert!(editor.ensure_rich(1));
        assert_eq!(editor.math_drafts[&math_run_key(2, 0)], "1 +");
        assert_eq!(editor.first_math_error(), Some((1, "bad")));
        assert!(editor.remove_item(1));
        assert_eq!(editor.first_math_error(), None);
        assert!(editor.switch_slot(HeaderFooterBand::Footer, false));
    }
}
