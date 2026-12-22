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

use std::path::Path;

use mathcrab_core::Statement;
use mathcrab_document::{
    GridSize, HeaderFooterField, HeaderFooterItem, HeaderFooterSet, ImageContent, Page,
    PageViewMode,
};

use crate::domain::PageLayout;
use crate::page_setup::Margins;
use crate::render_bridge::{Point, Rect};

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

/// Header/footer content resolved to display strings and images for one page.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedHeaderFooterItem {
    /// Plain static text.
    Text(String),
    /// A dynamic field together with its formatted value.
    Field {
        /// Field kind.
        field: HeaderFooterField,
        /// Expanded value for the current page.
        value: String,
    },
    /// A math region rendered from its linear source.
    Math {
        /// Original statement AST.
        statement: Statement,
        /// Linear source text used for drawing.
        source: String,
    },
    /// An embedded or referenced image.
    Image(ImageContent),
}

impl ResolvedHeaderFooterItem {
    /// Display text for simple text/field/math items; `None` for images.
    pub fn display_text(&self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text.clone()),
            Self::Field { value, .. } => Some(value.clone()),
            Self::Math { source, .. } => Some(source.clone()),
            Self::Image(_) => None,
        }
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

/// Resolve text, fields, math and images for one page into display items.
pub fn resolve_header_footer_items(
    items: &[HeaderFooterItem],
    context: &HeaderFooterContext,
) -> Vec<ResolvedHeaderFooterItem> {
    items
        .iter()
        .map(|item| match item {
            HeaderFooterItem::Text(text) => ResolvedHeaderFooterItem::Text(text.clone()),
            HeaderFooterItem::Field(field) => ResolvedHeaderFooterItem::Field {
                field: *field,
                value: context.field_value(*field),
            },
            HeaderFooterItem::Math(statement) => ResolvedHeaderFooterItem::Math {
                statement: statement.clone(),
                source: mathcrab_render::to_text(statement),
            },
            HeaderFooterItem::Image(image) => ResolvedHeaderFooterItem::Image(image.clone()),
        })
        .collect()
}

/// Resolve items into a single display line joined with spaces.
pub fn resolved_items_text(items: &[ResolvedHeaderFooterItem]) -> String {
    items
        .iter()
        .filter_map(ResolvedHeaderFooterItem::display_text)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Committed header/footer set plus in-progress editing state.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterEditor {
    /// Which band is being edited.
    pub band: HeaderFooterBand,
    /// Whether the first-page variant of the band is being edited.
    pub first_page: bool,
    /// Editable draft items.
    pub draft: Vec<HeaderFooterItem>,
}

impl HeaderFooterEditor {
    /// Start editing the selected band of `set`.
    pub fn begin(set: &HeaderFooterSet, band: HeaderFooterBand, first_page: bool) -> Self {
        let source = match (band, first_page) {
            (HeaderFooterBand::Header, false) => &set.header,
            (HeaderFooterBand::Footer, false) => &set.footer,
            (HeaderFooterBand::Header, true) => &set.first_page_header,
            (HeaderFooterBand::Footer, true) => &set.first_page_footer,
        };
        Self {
            band,
            first_page,
            draft: source.clone(),
        }
    }

    /// Append a dynamic field item.
    pub fn insert_field(&mut self, field: HeaderFooterField) {
        self.draft.push(HeaderFooterItem::Field(field));
    }

    /// Append a plain text item.
    pub fn insert_text(&mut self, text: impl Into<String>) {
        self.draft.push(HeaderFooterItem::Text(text.into()));
    }

    /// Replace the text of an existing plain-text item.
    pub fn set_text(&mut self, index: usize, text: impl Into<String>) -> bool {
        let Some(item) = self.draft.get_mut(index) else {
            return false;
        };
        match item {
            HeaderFooterItem::Text(existing) => {
                *existing = text.into();
                true
            }
            _ => false,
        }
    }

    /// Remove the item at `index`, returning `true` when one was removed.
    pub fn remove_item(&mut self, index: usize) -> bool {
        if index < self.draft.len() {
            self.draft.remove(index);
            true
        } else {
            false
        }
    }

    /// Write the draft back into `set` at the active slot.
    pub fn apply_to_set(&self, set: &mut HeaderFooterSet) {
        let target = match (self.band, self.first_page) {
            (HeaderFooterBand::Header, false) => &mut set.header,
            (HeaderFooterBand::Footer, false) => &mut set.footer,
            (HeaderFooterBand::Header, true) => &mut set.first_page_header,
            (HeaderFooterBand::Footer, true) => &mut set.first_page_footer,
        };
        *target = self.draft.clone();
    }

    /// Draft items currently being edited.
    pub fn items(&self) -> &[HeaderFooterItem] {
        &self.draft
    }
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

/// Starting point for a line of header/footer text within a band rectangle.
pub fn header_footer_text_origin(band: &Rect, header: bool, padding_left: f32) -> Point {
    let y = if header {
        band.y + HEADER_FOOTER_PADDING_PT
    } else {
        band.bottom() - HEADER_FOOTER_FONT_SIZE_PT - HEADER_FOOTER_PADDING_PT
    };
    Point {
        x: band.x + padding_left,
        y,
    }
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
}
