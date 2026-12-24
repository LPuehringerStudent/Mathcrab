//! Pure page-setup model and conversions for worksheet pages and PDF export.
//!
//! Page sizes are expressed in PostScript points (1 pt = 1/72 inch), matching
//! [`mathcrab_document::Page`]. All conversions are deterministic and never
//! mutate an existing document unless an explicit worksheet-mutating helper is
//! called.

use mathcrab_document::{Page, Worksheet};

use crate::render_bridge::Rect;

/// Width of a US Letter page in portrait orientation, in points.
pub const LETTER_WIDTH_PT: f32 = 612.0;
/// Height of a US Letter page in portrait orientation, in points.
pub const LETTER_HEIGHT_PT: f32 = 792.0;
/// Width of an A4 page in portrait orientation, in points.
pub const A4_WIDTH_PT: f32 = 595.276;
/// Height of an A4 page in portrait orientation, in points.
pub const A4_HEIGHT_PT: f32 = 841.89;
/// Default uniform page margin in points (1 inch, Mathcad Standard US margin).
pub const DEFAULT_MARGIN_PT: f32 = 72.0;
/// Largest accepted margin on any side in points (2 inches).
pub const MAX_MARGIN_PT: f32 = 144.0;
/// Smallest content width guaranteed by margin sanitisation, in points.
pub const MIN_CONTENT_WIDTH_PT: f32 = 72.0;
/// Smallest content height guaranteed by margin sanitisation, in points.
pub const MIN_CONTENT_HEIGHT_PT: f32 = 72.0;
/// Tolerance used when comparing page dimensions in points.
pub const PAGE_DIMENSION_EPSILON_PT: f32 = 0.01;

/// Supported physical page sizes: those of Mathcad Prime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageSize {
    /// ISO A5, 148 x 210 mm.
    A5,
    /// ISO A4, 210 x 297 mm (595.276 x 841.89 pt portrait).
    A4,
    /// ISO A3, 297 x 420 mm.
    A3,
    /// ISO A2, 420 x 594 mm.
    A2,
    /// ISO A1, 594 x 841 mm.
    A1,
    /// US Letter, 8.5 x 11 inches (612 x 792 pt portrait).
    #[default]
    Letter,
    /// US Legal, 8.5 x 14 inches.
    Legal,
    /// US Ledger, 11 x 17 inches.
    Ledger,
}

impl PageSize {
    /// Metric sizes, small to large.
    pub const METRIC: [Self; 5] = [Self::A5, Self::A4, Self::A3, Self::A2, Self::A1];
    /// US sizes, small to large.
    pub const US: [Self; 3] = [Self::Letter, Self::Legal, Self::Ledger];

    /// Parse a preference token; unknown tokens return `None`.
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim().to_ascii_lowercase();
        if value == "us-letter" {
            return Some(Self::Letter);
        }
        (Self::METRIC.into_iter())
            .chain(Self::US)
            .find(|size| size.as_str() == value)
    }

    /// Stable serialized preference token.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::A5 => "a5",
            Self::A4 => "a4",
            Self::A3 => "a3",
            Self::A2 => "a2",
            Self::A1 => "a1",
            Self::Letter => "letter",
            Self::Legal => "legal",
            Self::Ledger => "ledger",
        }
    }

    /// Human-readable display label.
    pub fn label(self) -> &'static str {
        match self {
            Self::A5 => "A5",
            Self::A4 => "A4",
            Self::A3 => "A3",
            Self::A2 => "A2",
            Self::A1 => "A1",
            Self::Letter => "Letter",
            Self::Legal => "Legal",
            Self::Ledger => "Ledger",
        }
    }

    /// Whether the size is measured in inches.
    pub fn is_us(self) -> bool {
        Self::US.contains(&self)
    }

    /// Portrait dimensions as printed on the pack: millimetres or inches.
    pub fn portrait_dimensions(self) -> (f32, f32) {
        match self {
            Self::A5 => (148.0, 210.0),
            Self::A4 => (210.0, 297.0),
            Self::A3 => (297.0, 420.0),
            Self::A2 => (420.0, 594.0),
            Self::A1 => (594.0, 841.0),
            Self::Letter => (8.5, 11.0),
            Self::Legal => (8.5, 14.0),
            Self::Ledger => (11.0, 17.0),
        }
    }

    /// Portrait dimensions `(width, height)` in points.
    pub fn portrait_dimensions_pt(self) -> (f32, f32) {
        if self == Self::A4 {
            // Kept exactly as existing files store it.
            return (A4_WIDTH_PT, A4_HEIGHT_PT);
        }
        let (width, height) = self.portrait_dimensions();
        let unit = self.unit_pt();
        (width * unit, height * unit)
    }

    /// Points in the unit of the size: a millimetre or an inch.
    pub fn unit_pt(self) -> f32 {
        if self.is_us() {
            72.0
        } else {
            mathcrab_document::POINTS_PER_CM / 10.0
        }
    }
}

/// Ready-made margins, as in Mathcad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarginPreset {
    /// Half the normal margins.
    Narrow,
    /// 25 mm on metric paper, 1 in on US paper.
    Normal,
    /// Twice the normal margins.
    Wide,
}

impl MarginPreset {
    /// All presets, narrow to wide.
    pub const ALL: [Self; 3] = [Self::Narrow, Self::Normal, Self::Wide];

    /// Human-readable display label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Narrow => "Narrow",
            Self::Normal => "Normal",
            Self::Wide => "Wide",
        }
    }

    /// The margins this preset stands for on a paper size.
    pub fn margins(self, size: PageSize) -> Margins {
        let normal = if size.is_us() {
            DEFAULT_MARGIN_PT
        } else {
            25.0 * size.unit_pt()
        };
        Margins::uniform(match self {
            Self::Narrow => normal / 2.0,
            Self::Normal => normal,
            Self::Wide => normal * 2.0,
        })
    }
}

/// Page orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageOrientation {
    /// Width is the shorter edge, height the longer edge.
    #[default]
    Portrait,
    /// Width is the longer edge, height the shorter edge.
    Landscape,
}

impl PageOrientation {
    /// Parse a preference token; unknown tokens return `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "portrait" => Some(Self::Portrait),
            "landscape" => Some(Self::Landscape),
            _ => None,
        }
    }

    /// Stable serialized preference token.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Portrait => "portrait",
            Self::Landscape => "landscape",
        }
    }

    /// Human-readable display label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Portrait => "Portrait",
            Self::Landscape => "Landscape",
        }
    }
}

/// Page margins in points from each page edge.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Margins {
    /// Top margin in points.
    pub top: f32,
    /// Right margin in points.
    pub right: f32,
    /// Bottom margin in points.
    pub bottom: f32,
    /// Left margin in points.
    pub left: f32,
}

impl Margins {
    /// The margins of a worksheet, or `fallback` if it has none of its own.
    pub fn of_worksheet(worksheet: &Worksheet, fallback: Self) -> Self {
        let Some(margins) = worksheet.page_margins else {
            return fallback.sanitized();
        };
        let page = worksheet.pages.first().copied().unwrap_or_default();
        Self {
            top: margins.top,
            right: margins.right,
            bottom: margins.bottom,
            left: margins.left,
        }
        .sanitized_for(page.width, page.height)
    }

    /// The part of a `page` between these margins, where blocks may be.
    pub fn writing_area(self, page: Page) -> Rect {
        let margins = self.sanitized_for(page.width, page.height);
        Rect::new(
            margins.left,
            margins.top,
            page.width - margins.left - margins.right,
            page.height - margins.top - margins.bottom,
        )
    }

    /// Construct uniform margins on every side.
    pub fn uniform(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    /// Clamp each side to a finite `0..=MAX_MARGIN_PT` range.
    ///
    /// Non-finite values fall back to [`DEFAULT_MARGIN_PT`].
    pub fn sanitized(self) -> Self {
        Self {
            top: sanitize_margin(self.top),
            right: sanitize_margin(self.right),
            bottom: sanitize_margin(self.bottom),
            left: sanitize_margin(self.left),
        }
    }

    /// Sanitize margins and ensure a positive content area remains for a page
    /// of `width` by `height` points.
    pub fn sanitized_for(self, width: f32, height: f32) -> Self {
        let mut margins = self.sanitized();
        let page_width = if width.is_finite() && width > 0.0 {
            width
        } else {
            LETTER_WIDTH_PT
        };
        let page_height = if height.is_finite() && height > 0.0 {
            height
        } else {
            LETTER_HEIGHT_PT
        };
        let max_horizontal = (page_width - MIN_CONTENT_WIDTH_PT).max(0.0);
        let horizontal = margins.left + margins.right;
        if horizontal > max_horizontal && horizontal > 0.0 {
            let scale = max_horizontal / horizontal;
            margins.left *= scale;
            margins.right *= scale;
        }
        let max_vertical = (page_height - MIN_CONTENT_HEIGHT_PT).max(0.0);
        let vertical = margins.top + margins.bottom;
        if vertical > max_vertical && vertical > 0.0 {
            let scale = max_vertical / vertical;
            margins.top *= scale;
            margins.bottom *= scale;
        }
        margins
    }
}

fn sanitize_margin(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, MAX_MARGIN_PT)
    } else {
        DEFAULT_MARGIN_PT
    }
}

/// Complete page setup: paper size, orientation and margins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSetup {
    /// Physical page size.
    pub size: PageSize,
    /// Page orientation.
    pub orientation: PageOrientation,
    /// Page margins in points.
    pub margins: Margins,
}

impl Default for PageSetup {
    fn default() -> Self {
        Self {
            size: PageSize::Letter,
            orientation: PageOrientation::Portrait,
            margins: Margins::uniform(DEFAULT_MARGIN_PT),
        }
    }
}

impl PageSetup {
    /// Setup that describes an existing page, or `None` for a paper size the
    /// app does not know.
    pub fn of_page(page: Page, margins: Margins) -> Option<Self> {
        (PageSize::METRIC.into_iter())
            .chain(PageSize::US)
            .flat_map(|size| {
                [PageOrientation::Portrait, PageOrientation::Landscape].map(|orientation| Self {
                    size,
                    orientation,
                    margins,
                })
            })
            .find(|setup| {
                let (width, height) = setup.page_dimensions_pt();
                (page.width - width).abs() < 1.0 && (page.height - height).abs() < 1.0
            })
    }

    /// The preset that gives the same page, if any.
    pub fn margin_preset(&self) -> Option<MarginPreset> {
        let fitted = |margins: Margins| {
            let margins = margins.fitted_to_grid(self.page());
            [margins.top, margins.right, margins.bottom, margins.left]
        };
        let own = fitted(self.margins);
        MarginPreset::ALL.into_iter().find(|preset| {
            let other = fitted(preset.margins(self.size));
            (own.iter().zip(other)).all(|(a, b)| (a - b).abs() < 0.5)
        })
    }

    /// Change the paper size. A margin preset stays the same preset.
    pub fn with_size(mut self, size: PageSize) -> Self {
        let preset = self.margin_preset();
        self.size = size;
        if let Some(preset) = preset {
            self.margins = preset.margins(size);
        }
        self
    }

    /// Clamp margins and reject invalid values deterministically.
    pub fn sanitized(&self) -> Self {
        let (width, height) = self.page_dimensions_pt();
        Self {
            size: self.size,
            orientation: self.orientation,
            margins: self.margins.sanitized_for(width, height),
        }
    }

    /// Page dimensions `(width, height)` in points with orientation applied.
    pub fn page_dimensions_pt(&self) -> (f32, f32) {
        let (portrait_width, portrait_height) = self.size.portrait_dimensions_pt();
        match self.orientation {
            PageOrientation::Portrait => (portrait_width, portrait_height),
            PageOrientation::Landscape => (portrait_height, portrait_width),
        }
    }

    /// Convert to a document [`Page`] using the sanitized orientation/size.
    pub fn page(&self) -> Page {
        let (width, height) = self.page_dimensions_pt();
        Page { width, height }
    }

    /// Whether a document page already matches this setup's dimensions.
    pub fn matches_page(&self, page: &Page) -> bool {
        let (width, height) = self.page_dimensions_pt();
        (page.width - width).abs() <= PAGE_DIMENSION_EPSILON_PT
            && (page.height - height).abs() <= PAGE_DIMENSION_EPSILON_PT
    }

    /// Content rectangle after applying sanitized margins, in page-local
    /// points with origin at the page's top-left corner.
    pub fn content_rect_pt(&self) -> Rect {
        let (width, height) = self.page_dimensions_pt();
        let margins = self.margins.sanitized_for(width, height);
        let content_width = (width - margins.left - margins.right).max(0.0);
        let content_height = (height - margins.top - margins.bottom).max(0.0);
        Rect::new(margins.left, margins.top, content_width, content_height)
    }

    /// Margins a new worksheet gets: these margins, changed by less than half
    /// a grid square so that only whole squares fit between them.
    pub fn document_margins(&self) -> mathcrab_document::PageMargins {
        let margins = self.margins.fitted_to_grid(self.page());
        mathcrab_document::PageMargins {
            left: margins.left,
            top: margins.top,
            right: margins.right,
            bottom: margins.bottom,
        }
    }

    /// Short human-readable summary used by tooltips, status and tests.
    pub fn summary(&self) -> String {
        let setup = self.sanitized();
        let (width, height) = setup.page_dimensions_pt();
        format!(
            "{setup} · margins {:.0}/{:.0}/{:.0}/{:.0} pt · page {:.0} × {:.0} pt",
            setup.margins.top,
            setup.margins.right,
            setup.margins.bottom,
            setup.margins.left,
            width,
            height
        )
    }

    /// Replace every page geometry in a worksheet with this setup's page.
    ///
    /// This is only for explicit document-wide changes or fresh blank
    /// documents; opening an existing document never calls this.
    pub fn apply_to_worksheet_pages(&self, worksheet: &mut Worksheet) {
        let page = self.page();
        worksheet.pages.fill(page);
    }
}

impl std::fmt::Display for PageSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {}",
            self.size.label(),
            self.orientation.label().to_ascii_lowercase()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_setup_is_letter_portrait_with_standard_inch_margins() {
        let setup = PageSetup::default();
        assert_eq!(setup.size, PageSize::Letter);
        assert_eq!(setup.orientation, PageOrientation::Portrait);
        assert_eq!(setup.margins, Margins::uniform(DEFAULT_MARGIN_PT));
        assert_eq!(setup.page_dimensions_pt(), (612.0, 792.0));
        assert_eq!(
            setup.page(),
            Page {
                width: 612.0,
                height: 792.0
            }
        );

        let content = setup.content_rect_pt();
        assert_eq!(content.x, 72.0);
        assert_eq!(content.y, 72.0);
        assert_eq!(content.width, 468.0);
        assert_eq!(content.height, 648.0);
        assert!(setup.matches_page(&Page::default()));
    }

    #[test]
    fn sizes_and_orientation_convert_deterministically() {
        let letter_landscape = PageSetup {
            size: PageSize::Letter,
            orientation: PageOrientation::Landscape,
            ..PageSetup::default()
        };
        assert_eq!(letter_landscape.page_dimensions_pt(), (792.0, 612.0));
        assert_eq!(letter_landscape.page().width, 792.0);
        assert_eq!(letter_landscape.page().height, 612.0);

        let a4_portrait = PageSetup {
            size: PageSize::A4,
            orientation: PageOrientation::Portrait,
            ..PageSetup::default()
        };
        assert_eq!((A4_WIDTH_PT, A4_HEIGHT_PT), (595.276, 841.89));
        assert_eq!(
            a4_portrait.page_dimensions_pt(),
            (A4_WIDTH_PT, A4_HEIGHT_PT)
        );
        let a4_landscape = PageSetup {
            orientation: PageOrientation::Landscape,
            ..a4_portrait
        };
        assert_eq!(
            a4_landscape.page_dimensions_pt(),
            (A4_HEIGHT_PT, A4_WIDTH_PT)
        );
        assert_eq!(a4_landscape.content_rect_pt().x, 72.0);
        assert_eq!(a4_landscape.content_rect_pt().y, 72.0);
    }

    #[test]
    fn sanitize_clamps_invalid_margins_and_keeps_content_positive() {
        let bad = PageSetup {
            size: PageSize::Letter,
            orientation: PageOrientation::Portrait,
            margins: Margins {
                top: f32::NAN,
                right: -20.0,
                bottom: 9999.0,
                left: f32::INFINITY,
            },
        };
        let sanitized = bad.sanitized();
        assert_eq!(sanitized.margins.top, DEFAULT_MARGIN_PT);
        assert_eq!(sanitized.margins.right, 0.0);
        assert_eq!(sanitized.margins.bottom, MAX_MARGIN_PT);
        assert_eq!(sanitized.margins.left, DEFAULT_MARGIN_PT);
        let content = sanitized.content_rect_pt();
        assert!(content.width > 0.0);
        assert!(content.height > 0.0);

        let clamped = Margins {
            top: 400.0,
            right: 400.0,
            bottom: 400.0,
            left: 400.0,
        }
        .sanitized_for(LETTER_WIDTH_PT, LETTER_HEIGHT_PT);
        assert!(clamped.left + clamped.right <= LETTER_WIDTH_PT - MIN_CONTENT_WIDTH_PT + 1e-4);
        assert!(clamped.top + clamped.bottom <= LETTER_HEIGHT_PT - MIN_CONTENT_HEIGHT_PT + 1e-4);
    }

    #[test]
    fn tokens_parse_and_round_trip() {
        assert_eq!(PageSize::parse("Letter"), Some(PageSize::Letter));
        assert_eq!(PageSize::parse(" a4 "), Some(PageSize::A4));
        for size in PageSize::METRIC.into_iter().chain(PageSize::US) {
            assert_eq!(PageSize::parse(size.as_str()), Some(size));
        }
        assert_eq!(PageSize::parse("legal-ish"), None);
        assert_eq!(
            PageOrientation::parse("LANDSCAPE"),
            Some(PageOrientation::Landscape)
        );
        assert_eq!(PageOrientation::parse("sideways"), None);
        assert_eq!(PageSize::A4.as_str(), "a4");
        assert_eq!(PageOrientation::Landscape.as_str(), "landscape");
    }

    #[test]
    fn margin_presets_survive_a_change_of_paper() {
        for preset in MarginPreset::ALL {
            let letter = PageSetup {
                margins: preset.margins(PageSize::Letter),
                ..PageSetup::default()
            };
            assert_eq!(letter.margin_preset(), Some(preset));
            for size in PageSize::METRIC.into_iter().chain(PageSize::US) {
                let changed = letter.with_size(size);
                assert_eq!(changed.margin_preset(), Some(preset), "{size:?}");
                // What a worksheet stores is recognised again.
                let stored = PageSetup {
                    margins: changed.margins.fitted_to_grid(changed.page()),
                    ..changed
                };
                assert_eq!(stored.margin_preset(), Some(preset), "{size:?}");
                let found = PageSetup::of_page(changed.page(), changed.margins);
                assert_eq!(found, Some(changed));
            }
        }
        let own = PageSetup {
            margins: Margins {
                left: 110.0,
                ..Margins::uniform(DEFAULT_MARGIN_PT)
            },
            ..PageSetup::default()
        };
        assert_eq!(own.margin_preset(), None);
        assert_eq!(own.with_size(PageSize::A4).margins, own.margins);
        let odd = Page {
            width: 500.0,
            height: 500.0,
        };
        assert_eq!(PageSetup::of_page(odd, own.margins), None);
    }

    #[test]
    fn apply_to_worksheet_pages_is_explicit_and_deterministic() {
        let mut ws = Worksheet::new("Page setup");
        ws.add_page(Page::default()).unwrap();
        let setup = PageSetup {
            size: PageSize::A4,
            orientation: PageOrientation::Landscape,
            ..PageSetup::default()
        };
        setup.apply_to_worksheet_pages(&mut ws);
        assert_eq!(ws.pages.len(), 2);
        assert_eq!(ws.pages[0], setup.page());
        assert_eq!(ws.pages[1], setup.page());
    }
}
