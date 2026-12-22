//! Pure worksheet view model: page stack layout, zoom/pan, and selection.
//!
//! All coordinates are logical points. The egui adapter multiplies by the
//! window's `pixels_per_point` only when painting, so high-DPI behaviour and
//! interaction math share this single model.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use mathcrab_core::FormatOptions;
use mathcrab_document::Worksheet;

use crate::document_regions::{DocumentLayout, DocumentRegionDisplay};
use crate::domain::{
    PageLayout, RegionDisplay, default_format_options, page_layouts_for_mode, worksheet_displays,
    worksheet_displays_with_editor, worksheet_displays_with_engine_config,
    worksheet_displays_with_engine_config_and_base,
};
use crate::page_setup::{DEFAULT_MARGIN_PT, Margins};
use crate::recalc::{IncrementalEngine, RegionState};
use crate::render_bridge::{Point, Rect};
use crate::session::EditorSession;

/// Minimum supported zoom factor (12.5%, matching Mathcad Prime's zoom floor).
pub const MIN_ZOOM: f32 = 0.125;

/// Maximum supported zoom factor (800%, matching Mathcad Prime's zoom ceiling).
pub const MAX_ZOOM: f32 = 8.0;

/// Default zoom factor (130%, matching Mathcad Prime's default zoom).
pub const DEFAULT_ZOOM: f32 = 1.3;

/// Default initial pan offset in logical points.
pub const DEFAULT_PAN: Point = Point { x: 40.0, y: 40.0 };

/// A worksheet prepared for display: page stack plus region display data.
#[derive(Debug, Clone, PartialEq)]
pub struct WorksheetView {
    /// Pages in vertical stacked order.
    pub pages: Vec<PageLayout>,
    /// Math and text regions in visible drawing order.
    pub regions: Vec<RegionDisplay>,
    /// Non-math/text document region displays (areas, images, tables, solve
    /// blocks, page breaks).
    pub document_regions: Vec<DocumentRegionDisplay>,
    /// Disabled region ids (including disabled subtree descendants).
    pub disabled: BTreeSet<u64>,
    /// Pure document layout placements and area metadata.
    pub layout: DocumentLayout,
}

/// Counts of math-region evaluation states for status bars and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EvalStateSummary {
    /// Fresh successful regions.
    pub ok: usize,
    /// Stale cached regions.
    pub stale: usize,
    /// Pending regions without a result.
    pub pending: usize,
    /// Evaluation/parse error regions.
    pub errors: usize,
    /// Empty or not-run math regions.
    pub empty: usize,
}

impl WorksheetView {
    fn from_displays(worksheet: &Worksheet, displays: crate::domain::WorksheetDisplays) -> Self {
        Self {
            pages: page_layouts_for_mode(&worksheet.pages, worksheet.page_presentation.view_mode),
            regions: displays.regions,
            document_regions: displays.document_regions,
            disabled: displays.disabled,
            layout: displays.layout,
        }
    }

    /// Build a display model from a worksheet.
    pub fn from_worksheet(worksheet: &Worksheet) -> Self {
        let displays = worksheet_displays(worksheet, Margins::uniform(DEFAULT_MARGIN_PT));
        Self::from_displays(worksheet, displays)
    }

    /// Build a display model using an editing session's live math sources.
    pub fn from_worksheet_with_editor(worksheet: &Worksheet, editor: &EditorSession) -> Self {
        let displays =
            worksheet_displays_with_editor(worksheet, editor, Margins::uniform(DEFAULT_MARGIN_PT));
        Self::from_displays(worksheet, displays)
    }

    /// Build a display model from a persistent incremental evaluation engine.
    ///
    /// The engine is synced against the worksheet/editor first and its cached
    /// outcomes are rendered, preserving unchanged independent region caches.
    pub fn from_worksheet_with_engine(
        worksheet: &Worksheet,
        editor: &EditorSession,
        engine: &mut IncrementalEngine,
    ) -> Self {
        let opts = default_format_options(worksheet);
        let empty_units = HashMap::new();
        Self::from_worksheet_with_engine_config(
            worksheet,
            editor,
            engine,
            &opts,
            &empty_units,
            Margins::uniform(DEFAULT_MARGIN_PT),
            true,
        )
    }

    /// Build a display model from a persistent incremental evaluation engine
    /// using explicit formatting options and per-region display-unit overrides.
    pub fn from_worksheet_with_engine_and_options(
        worksheet: &Worksheet,
        editor: &EditorSession,
        engine: &mut IncrementalEngine,
        opts: &FormatOptions,
        display_units: &HashMap<u64, String>,
    ) -> Self {
        Self::from_worksheet_with_engine_config(
            worksheet,
            editor,
            engine,
            opts,
            display_units,
            Margins::uniform(DEFAULT_MARGIN_PT),
            true,
        )
    }

    /// Build a display model from a persistent incremental engine with explicit
    /// margins and optional deferred evaluation (`evaluate = false` supports
    /// Auto Calculation off).
    #[allow(clippy::too_many_arguments)]
    pub fn from_worksheet_with_engine_config(
        worksheet: &Worksheet,
        editor: &EditorSession,
        engine: &mut IncrementalEngine,
        opts: &FormatOptions,
        display_units: &HashMap<u64, String>,
        margins: Margins,
        evaluate: bool,
    ) -> Self {
        let displays = worksheet_displays_with_engine_config(
            worksheet,
            editor,
            engine,
            opts,
            display_units,
            margins,
            evaluate,
        );
        Self::from_displays(worksheet, displays)
    }

    /// Build a display model from a persistent incremental engine with an
    /// explicit worksheet folder for include resolution and sandboxed I/O.
    #[allow(clippy::too_many_arguments)]
    pub fn from_worksheet_with_engine_config_and_base(
        worksheet: &Worksheet,
        editor: &EditorSession,
        engine: &mut IncrementalEngine,
        opts: &FormatOptions,
        display_units: &HashMap<u64, String>,
        margins: Margins,
        evaluate: bool,
        base_dir: Option<&Path>,
    ) -> Self {
        let displays = worksheet_displays_with_engine_config_and_base(
            worksheet,
            editor,
            engine,
            opts,
            display_units,
            margins,
            evaluate,
            base_dir,
        );
        Self::from_displays(worksheet, displays)
    }

    /// Count region evaluation states for status/accessibility summaries.
    pub fn state_summary(&self) -> EvalStateSummary {
        let mut summary = EvalStateSummary::default();
        for region in &self.regions {
            if self.disabled.contains(&region.id)
                || matches!(region.kind, crate::domain::RegionDisplayKind::Text { .. })
            {
                continue;
            }
            match region.eval_state() {
                RegionState::Ok => summary.ok += 1,
                RegionState::Stale => summary.stale += 1,
                RegionState::Pending => summary.pending += 1,
                RegionState::Error => summary.errors += 1,
                RegionState::Empty | RegionState::NotRun => summary.empty += 1,
            }
        }
        summary
    }

    /// Origin of a page in stacked worksheet coordinates.
    pub fn page_origin(&self, page: usize) -> Point {
        self.pages
            .get(page)
            .map_or(Point::default(), |layout| layout.origin)
    }

    /// Region bounds in stacked worksheet coordinates.
    pub fn region_rect(&self, region: &RegionDisplay) -> Rect {
        let origin = self.page_origin(region.page);
        Rect::new(
            origin.x + region.pos.x,
            origin.y + region.pos.y,
            region.bounds.width,
            region.bounds.height,
        )
    }

    /// Topmost region containing a worksheet-space point, if any.
    pub fn hit_test(&self, doc_point: Point) -> Option<u64> {
        if let Some(id) = self
            .regions
            .iter()
            .rev()
            .find(|region| {
                let rect = self.region_rect(region);
                rect.contains(doc_point)
            })
            .map(|region| region.id)
        {
            return Some(id);
        }
        self.document_regions
            .iter()
            .rev()
            .find(|region| self.document_region_rect(region).contains(doc_point))
            .map(|region| region.id)
    }

    /// Document-space rectangle of a document region display.
    pub fn document_region_rect(&self, region: &DocumentRegionDisplay) -> Rect {
        let origin = self.page_origin(region.page);
        Rect::new(
            origin.x + region.pos.x,
            origin.y + region.pos.y,
            region.bounds.width,
            region.bounds.height,
        )
    }

    /// Look up a document region display by id.
    pub fn document_region(&self, id: u64) -> Option<&DocumentRegionDisplay> {
        self.document_regions.iter().find(|region| region.id == id)
    }

    /// Bounding size of any displayed region (math/text or document region).
    pub fn bounds_for_id(&self, id: u64) -> Option<crate::domain::Size> {
        self.regions
            .iter()
            .find(|region| region.id == id)
            .map(|region| region.bounds)
            .or_else(|| {
                self.document_regions
                    .iter()
                    .find(|region| region.id == id)
                    .map(|region| region.bounds)
            })
    }

    /// Bounds map for every displayed region, keyed by region id.
    pub fn bounds_map(&self) -> BTreeMap<u64, crate::domain::Size> {
        let mut map = BTreeMap::new();
        for region in &self.regions {
            map.insert(region.id, region.bounds);
        }
        for region in &self.document_regions {
            map.insert(region.id, region.bounds);
        }
        map
    }

    /// Page index containing a worksheet-space point, if it is over a page.
    pub fn page_at(&self, doc_point: Point) -> Option<usize> {
        self.pages
            .iter()
            .find(|page| page.rect().contains(doc_point))
            .map(|page| page.index)
    }

    /// Bounding rectangle covering all pages (at least one page wide).
    pub fn total_bounds(&self) -> Rect {
        let mut max_right = 0.0_f32;
        let mut max_bottom = 0.0_f32;
        for page in &self.pages {
            max_right = max_right.max(page.origin.x + page.width);
            max_bottom = max_bottom.max(page.origin.y + page.height);
        }
        Rect::new(0.0, 0.0, max_right, max_bottom)
    }
}

/// Zoom and pan state for the page canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewState {
    zoom: f32,
    pan: Point,
}

impl Default for ViewState {
    fn default() -> Self {
        Self::new(DEFAULT_ZOOM, DEFAULT_PAN)
    }
}

impl ViewState {
    /// Construct a view state, clamping zoom and sanitizing pan.
    pub fn new(zoom: f32, pan: Point) -> Self {
        Self {
            zoom: clamp_zoom(zoom),
            pan: Point {
                x: finite_or(pan.x, DEFAULT_PAN.x),
                y: finite_or(pan.y, DEFAULT_PAN.y),
            },
        }
    }

    /// Current zoom factor.
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Current pan offset in logical points.
    pub fn pan(&self) -> Point {
        self.pan
    }

    /// Replace the zoom factor, clamped to 12.5%..=800%.
    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = clamp_zoom(zoom);
    }

    /// Replace the pan offset.
    pub fn set_pan(&mut self, pan: Point) {
        self.pan = Point {
            x: finite_or(pan.x, 0.0),
            y: finite_or(pan.y, 0.0),
        };
    }

    /// Map worksheet-space points to canvas-relative logical points.
    pub fn doc_to_screen(&self, doc: Point) -> Point {
        Point {
            x: doc.x * self.zoom + self.pan.x,
            y: doc.y * self.zoom + self.pan.y,
        }
    }

    /// Map canvas-relative logical points back to worksheet space.
    pub fn screen_to_doc(&self, screen: Point) -> Point {
        Point {
            x: (screen.x - self.pan.x) / self.zoom,
            y: (screen.y - self.pan.y) / self.zoom,
        }
    }

    /// Transform a worksheet rectangle into canvas-relative logical points.
    pub fn rect_to_screen(&self, rect: Rect) -> Rect {
        let origin = self.doc_to_screen(Point {
            x: rect.x,
            y: rect.y,
        });
        Rect::new(
            origin.x,
            origin.y,
            rect.width * self.zoom,
            rect.height * self.zoom,
        )
    }

    /// Pan by a delta in logical points.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        if dx.is_finite() {
            self.pan.x += dx;
        }
        if dy.is_finite() {
            self.pan.y += dy;
        }
    }

    /// Multiply zoom by `factor`, keeping the worksheet point under
    /// `anchor_screen` fixed on screen.
    pub fn zoom_at(&mut self, anchor_screen: Point, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let new_zoom = clamp_zoom(self.zoom * factor);
        if (new_zoom - self.zoom).abs() <= f32::EPSILON {
            return;
        }
        let anchor_doc = self.screen_to_doc(anchor_screen);
        self.zoom = new_zoom;
        self.pan = Point {
            x: anchor_screen.x - anchor_doc.x * new_zoom,
            y: anchor_screen.y - anchor_doc.y * new_zoom,
        };
    }

    /// Reset zoom to 100% and pan to the default page offset.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Keep the worksheet reachable while scrolling: the first page never
    /// drops below `top` (its resting position is [`DEFAULT_PAN`]), and the end
    /// of the last page (at `document_bottom` worksheet points) stops halfway
    /// up the viewport.
    pub fn clamp_vertically(&mut self, viewport_height: f32, document_bottom: f32, top: f32) {
        if !viewport_height.is_finite() || !document_bottom.is_finite() || viewport_height <= 0.0 {
            return;
        }
        let top = finite_or(top, DEFAULT_PAN.y).max(DEFAULT_PAN.y);
        let bottom = (viewport_height * 0.5 - document_bottom * self.zoom).min(top);
        self.pan.y = self.pan.y.clamp(bottom, top);
    }

    /// Horizontally center a page of `page_width` points inside a canvas
    /// viewport of `viewport_width` points whenever the scaled page fits in
    /// the viewport. Preserves manual horizontal pan when zoomed in wider than
    /// the viewport.
    pub fn center_horizontally(&mut self, viewport_width: f32, page_width: f32) {
        if !viewport_width.is_finite()
            || !page_width.is_finite()
            || viewport_width <= 0.0
            || page_width <= 0.0
        {
            return;
        }
        let scaled_width = page_width * self.zoom;
        if scaled_width <= viewport_width {
            self.pan.x = ((viewport_width - scaled_width) * 0.5).max(0.0);
        }
    }
}

/// Canvas interaction state: zoom/pan plus the selected region ids.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ViewportModel {
    /// Zoom and pan state.
    pub view: ViewState,
    /// Primary selected region id (last clicked/added), if any.
    pub selected_region: Option<u64>,
    /// Full multi-region selection ordered deterministically by id.
    pub selected_regions: BTreeSet<u64>,
}

impl ViewportModel {
    /// Construct a viewport model with the default view and no selection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the whole selection with one region (`None` clears it).
    pub fn set_selection(&mut self, region: Option<u64>) {
        self.selected_region = region;
        self.selected_regions.clear();
        if let Some(id) = region {
            self.selected_regions.insert(id);
        }
    }

    /// Replace the selection with multiple region ids; the primary becomes the
    /// last id in reading/order input.
    pub fn set_selection_many(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.selected_regions = ids.into_iter().collect();
        self.selected_region = self.selected_regions.iter().next_back().copied();
    }

    /// Toggle one region in the multi-selection (`Ctrl+Click`).
    pub fn toggle_selection(&mut self, region: u64) {
        if self.selected_regions.remove(&region) {
            if self.selected_region == Some(region) {
                self.selected_region = self.selected_regions.iter().next_back().copied();
            }
        } else {
            self.selected_regions.insert(region);
            self.selected_region = Some(region);
        }
    }

    /// Clear all selected regions.
    pub fn clear_selection(&mut self) {
        self.selected_region = None;
        self.selected_regions.clear();
    }

    /// Selected region ids in ascending order.
    pub fn selection_ids(&self) -> Vec<u64> {
        self.selected_regions.iter().copied().collect()
    }

    /// Select the topmost region under a canvas-relative screen point.
    ///
    /// Passing a point outside every region clears the selection.
    pub fn select_at_canvas_point(
        &mut self,
        sheet: &WorksheetView,
        canvas_point: Point,
    ) -> Option<u64> {
        let doc_point = self.view.screen_to_doc(canvas_point);
        let hit = sheet.hit_test(doc_point);
        self.set_selection(hit);
        hit
    }

    /// Screen-space rectangle of a region relative to the canvas origin.
    pub fn region_screen_rect(&self, sheet: &WorksheetView, region: &RegionDisplay) -> Rect {
        self.view.rect_to_screen(sheet.region_rect(region))
    }
}

fn clamp_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        DEFAULT_ZOOM
    }
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{BinOp, Expr, Statement};
    use mathcrab_document::{Position, RegionKind, Worksheet};

    fn worksheet_with_two_regions() -> Worksheet {
        let mut ws = Worksheet::new("View test");
        ws.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Number(1.0)),
                rhs: Box::new(Expr::Number(2.0)),
            })),
        );
        ws.add(
            Position { x: 300.0, y: 72.0 },
            RegionKind::Text("right".into()),
        );
        ws
    }

    #[test]
    fn multi_selection_tracks_ctrl_click_toggles_and_primary() {
        let mut model = ViewportModel::new();
        model.set_selection(Some(1));
        model.toggle_selection(2);
        assert_eq!(model.selection_ids(), vec![1, 2]);
        assert_eq!(model.selected_region, Some(2));
        model.toggle_selection(1);
        assert_eq!(model.selection_ids(), vec![2]);
        assert_eq!(model.selected_region, Some(2));
        model.toggle_selection(2);
        assert!(model.selection_ids().is_empty());
        assert_eq!(model.selected_region, None);
        model.set_selection_many([5, 3, 5, 7]);
        assert_eq!(model.selection_ids(), vec![3, 5, 7]);
        assert_eq!(model.selected_region, Some(7));
        model.clear_selection();
        assert_eq!(model.selected_region, None);
        assert!(model.selected_regions.is_empty());
    }

    #[test]
    fn marquee_rect_intersection_selects_overlapping_regions_on_page() {
        let candidates = vec![
            (1, 0, Rect::new(10.0, 10.0, 40.0, 20.0)),
            (2, 0, Rect::new(80.0, 80.0, 40.0, 20.0)),
            (3, 1, Rect::new(10.0, 10.0, 40.0, 20.0)),
        ];
        let selected = crate::document_regions::regions_in_marquee(
            candidates,
            0,
            Rect::new(5.0, 5.0, 90.0, 50.0),
        );
        assert_eq!(selected, vec![1]);
    }

    #[test]
    fn zoom_clamps_and_preserves_anchor() {
        let mut view = ViewState::new(1.0, Point { x: 10.0, y: 20.0 });
        let anchor = Point { x: 150.0, y: 120.0 };
        let before = view.screen_to_doc(anchor);
        view.zoom_at(anchor, 2.0);
        assert_eq!(view.zoom(), 2.0);
        let after = view.screen_to_doc(anchor);
        assert!((before.x - after.x).abs() < 1e-4);
        assert!((before.y - after.y).abs() < 1e-4);

        view.set_zoom(0.01);
        assert_eq!(view.zoom(), MIN_ZOOM);
        view.set_zoom(100.0);
        assert_eq!(view.zoom(), MAX_ZOOM);
        view.set_zoom(f32::NAN);
        assert_eq!(view.zoom(), DEFAULT_ZOOM);
    }

    #[test]
    fn pan_is_additive_and_round_trips_screen_coords() {
        let mut view = ViewState::default();
        view.pan_by(15.0, -5.0);
        let pan = view.pan();
        assert_eq!(pan, Point { x: 55.0, y: 35.0 });
        let doc = Point { x: 123.0, y: 456.0 };
        let back = view.screen_to_doc(view.doc_to_screen(doc));
        assert!((doc.x - back.x).abs() < 1e-4);
        assert!((doc.y - back.y).abs() < 1e-4);
    }

    #[test]
    fn hit_test_and_selection_use_transformed_coordinates() {
        let ws = worksheet_with_two_regions();
        let sheet = WorksheetView::from_worksheet(&ws);
        assert_eq!(sheet.pages.len(), 1);

        let region = &sheet.regions[0];
        let rect = sheet.region_rect(region);
        let center = Point {
            x: rect.x + rect.width / 2.0,
            y: rect.y + rect.height / 2.0,
        };
        assert_eq!(sheet.hit_test(center), Some(region.id));
        assert_eq!(sheet.hit_test(Point { x: 0.0, y: 0.0 }), None);

        let mut model = ViewportModel::new();
        model.view.zoom_at(Point { x: 0.0, y: 0.0 }, 2.0);
        model.view.pan_by(15.0, 25.0);
        let screen = model.view.doc_to_screen(center);
        assert_eq!(
            model.select_at_canvas_point(&sheet, screen),
            Some(region.id)
        );
        assert_eq!(model.selected_region, Some(region.id));

        let miss = model.view.doc_to_screen(Point { x: 1.0, y: 1.0 });
        assert_eq!(model.select_at_canvas_point(&sheet, miss), None);
        assert_eq!(model.selected_region, None);
    }

    #[test]
    fn draft_view_removes_inter_page_gaps_and_still_stacks_pages() {
        use mathcrab_document::{Page, PageViewMode};

        let mut ws = Worksheet::new("Draft");
        ws.pages = vec![Page::default(), Page::default()];
        let page = WorksheetView::from_worksheet(&ws);
        assert!(page.pages[1].origin.y >= page.pages[0].height);

        ws.page_presentation.view_mode = PageViewMode::Draft;
        let draft = WorksheetView::from_worksheet(&ws);
        assert_eq!(draft.pages[0].origin.y, 0.0);
        assert_eq!(draft.pages[1].origin.y, draft.pages[0].height);
        assert!(
            crate::page_presentation::page_visual_geometry(
                &draft.pages[0],
                crate::page_setup::PageSetup::default().margins.sanitized(),
                PageViewMode::Draft,
            )
            .gutter_rect
            .is_some()
        );
    }

    #[test]
    fn multi_page_layout_stacks_pages_vertically() {
        use mathcrab_document::Page;
        let mut ws = Worksheet::new("Pages");
        ws.pages = vec![
            Page {
                width: 612.0,
                height: 792.0,
            },
            Page {
                width: 612.0,
                height: 792.0,
            },
        ];
        let id = ws.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::Text("page two".into()),
        );
        assert!(ws.set_region_page(id, 1));
        let sheet = WorksheetView::from_worksheet(&ws);
        assert_eq!(sheet.pages.len(), 2);
        assert!(sheet.pages[1].origin.y >= 792.0 + crate::domain::PAGE_GAP);
        let region = &sheet.regions[0];
        assert_eq!(region.page, 1);
        let rect = sheet.region_rect(region);
        assert!(rect.y > 792.0);
        assert_eq!(
            sheet.hit_test(Point {
                x: rect.x + 1.0,
                y: rect.y + 1.0
            }),
            Some(id)
        );
    }

    #[test]
    fn scrolling_stops_at_both_ends_of_the_document() {
        let mut view = ViewState::new(1.0, DEFAULT_PAN);
        view.pan_by(0.0, 500.0);
        view.clamp_vertically(800.0, 2000.0, DEFAULT_PAN.y);
        assert_eq!(view.pan().y, DEFAULT_PAN.y, "no void above the first page");
        view.pan_by(0.0, -90_000.0);
        view.clamp_vertically(800.0, 2000.0, DEFAULT_PAN.y);
        assert_eq!(view.pan().y, -1600.0, "the last page stays in view");
        // A document shorter than the viewport rests at the top.
        view.clamp_vertically(800.0, 300.0, DEFAULT_PAN.y);
        assert_eq!(view.pan().y, DEFAULT_PAN.y);
    }

    #[test]
    fn center_horizontally_centers_when_fitting_and_preserves_pan_when_wider() {
        let mut view = ViewState::default();
        view.center_horizontally(1280.0, 612.0);
        let expected = (1280.0 - 612.0 * DEFAULT_ZOOM) / 2.0;
        assert!((view.pan().x - expected).abs() < 1e-4);
        assert_eq!(view.pan().y, DEFAULT_PAN.y);

        // When zoomed in wider than viewport, manual pan.x is preserved.
        view.set_zoom(3.0);
        view.set_pan(Point { x: -120.0, y: 20.0 });
        view.center_horizontally(1280.0, 612.0);
        assert_eq!(view.pan().x, -120.0);
    }
}
