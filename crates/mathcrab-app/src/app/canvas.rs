//! Worksheet canvas interaction: region chrome, region moves, the blank-canvas
//! crosshair and pointer placement of the math caret.

use super::*;
use crate::render_bridge::Rect;
use crate::struct_editor::{EditCursor, NodePath};
use crate::view_model::{
    REGION_OUTLINE_OFFSET_PX, RESIZE_HANDLE_PX, RegionChromeCandidate, RegionChromeHit,
    RegionChromeState, region_chrome_target,
};
use crate::worksheet_authoring::{
    MovedRegion, insert_vertical_space, move_regions_by_shared_delta, moved_regions,
    nearest_page_for_doc_y, nudge_regions,
};

/// Pointer travel in screen pixels before a held region starts to follow.
const DRAG_DEAD_ZONE_PX: f32 = 3.0;

/// Width of the painted region outline in screen pixels.
const REGION_OUTLINE_PX: f32 = 1.5;

/// Region carried by an active move drag.
#[derive(Debug, Clone)]
struct DraggedRegion {
    moved: MovedRegion,
    /// Painted box when the drag started, in stacked worksheet points.
    start_rect: DocRect,
    /// Body of the parent area when the drag started. The area grows with the
    /// dragged region, so leaving it is judged against the original box.
    area_body: Option<DocRect>,
}

/// Active move drag of one or more regions.
#[derive(Debug, Clone)]
pub(super) struct RegionDrag {
    /// Region under the pointer; its position decides the grid snap.
    region_id: u64,
    before: DocumentSnapshot,
    press_screen: Pos2,
    press_doc: Point,
    last_doc: Point,
    regions: Vec<DraggedRegion>,
    /// The pointer left the dead zone, so releasing it moves the regions.
    started: bool,
    /// The region was being edited when it was grabbed.
    was_editing: bool,
    /// New region without content, which goes back to editing after the move.
    prune_on_exit: Option<u64>,
}

/// A block and its place on the page.
type PlacedBlock = (u64, Rect);

/// Direction of a crosshair step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CrosshairStep {
    Left,
    Right,
    Up,
    Down,
}

/// State needed to paint the outline, grip and handle of one region.
pub(super) struct RegionChromePaint {
    pub(super) color: Color32,
    pub(super) background: Color32,
    pub(super) grip: bool,
    pub(super) handle: bool,
}

/// Paint a region's outline slightly outside its box, the grip that marks where
/// to grab it and its resize handle.
pub(super) fn paint_region_chrome(
    painter: &egui::Painter,
    screen: egui::Rect,
    chrome: &RegionChromePaint,
) {
    let outline = screen.expand(REGION_OUTLINE_OFFSET_PX);
    let stroke = Stroke::new(REGION_OUTLINE_PX, chrome.color);
    painter.rect_stroke(outline, 3.0, stroke, StrokeKind::Middle);
    if chrome.grip {
        let size = Vec2::new(18.0, 8.0);
        let left = (outline.left() + 6.0).min(outline.center().x - size.x * 0.5);
        let grip = egui::Rect::from_min_size(
            Pos2::new(left.max(outline.left()), outline.top() - size.y * 0.5 - 1.0),
            size,
        );
        painter.rect_filled(grip, 4.0, chrome.background);
        painter.rect_stroke(
            grip,
            4.0,
            Stroke::new(1.0, chrome.color),
            StrokeKind::Middle,
        );
        for column in -1..=1 {
            for row in [-1.25_f32, 1.25] {
                let dot = grip.center() + Vec2::new(column as f32 * 4.0, row);
                painter.circle_filled(dot, 0.9, chrome.color);
            }
        }
    }
    if chrome.handle {
        let handle =
            egui::Rect::from_center_size(outline.right_bottom(), Vec2::splat(RESIZE_HANDLE_PX));
        painter.rect_filled(handle, 1.0, chrome.background);
        painter.rect_stroke(handle, 1.0, stroke, StrokeKind::Inside);
    }
}

impl MathcrabApp {
    /// Select every block the rubber band touches right now, so that it shows
    /// what letting go would select.
    pub(super) fn select_in_marquee(&mut self) {
        let Some(marquee) = &self.marquee else {
            return;
        };
        let Some(page) = page_at_doc_point(&self.document.worksheet, marquee.start_doc) else {
            return;
        };
        let origin = self.sheet.page_origin(page);
        let band = marquee.rect();
        let local = DocRect::new(
            band.x - origin.x,
            band.y - origin.y,
            band.width,
            band.height,
        );
        let blocks = (self.sheet.regions.iter())
            .map(|region| (region.id, region.page, region.pos, region.bounds));
        let others = (self.sheet.document_regions.iter())
            .filter(|region| !matches!(region.kind, DocumentRegionKind::Area { .. }))
            .map(|region| (region.id, region.page, region.pos, region.bounds));
        let candidates = blocks.chain(others).map(|(id, page, pos, bounds)| {
            let rect = DocRect::new(pos.x, pos.y, bounds.width, bounds.height);
            (id, page, rect)
        });
        let touched = document_regions::regions_in_marquee(candidates, page, local);
        let kept = marquee.kept.iter().copied();
        let selection: Vec<u64> = kept.chain(touched).collect();
        self.model.set_selection_many(selection);
    }

    /// Give up a running rubber-band selection. Returns whether there was one.
    pub(super) fn cancel_marquee(&mut self) -> bool {
        let Some(marquee) = self.marquee.take() else {
            return false;
        };
        self.model.set_selection_many(marquee.before);
        true
    }

    /// Move a block that was just added below everything it covers, onto the
    /// next page if there is no room left. Call it before the undo step is
    /// recorded, so that both are one step.
    pub(super) fn settle_new_block(&mut self, id: u64) {
        self.settle_block(id, true);
    }

    /// Send blocks to the next page that have grown over the bottom margin and
    /// would cover the block above them if they were only moved up. Returns
    /// whether there were any.
    pub(super) fn move_overflow_to_next_page(&mut self) -> bool {
        let layout = &self.sheet.layout;
        let covers = |a: DocRect, b: DocRect| {
            a.x + 1.0 < b.right()
                && b.x + 1.0 < a.right()
                && a.y + 1.0 < b.bottom()
                && b.y + 1.0 < a.bottom()
        };
        let rect = |id: u64| {
            let at = layout.placement(id)?;
            Some((
                at.page,
                DocRect::new(at.pos.x, at.pos.y, at.bounds.width, at.bounds.height),
            ))
        };
        let overflowing: Vec<u64> = (layout.moved_inside.iter())
            .filter(|(_, shift)| shift.y < -1.0)
            .map(|(&id, _)| id)
            .filter(|&id| {
                let Some((page, own)) = rect(id) else {
                    return false;
                };
                own.height <= self.page_grid(page).rect().height
                    && (self.document.worksheet.regions().iter())
                        .filter(|other| other.id != id && other.pos.y < own.bottom())
                        .filter_map(|other| rect(other.id))
                        .any(|(other_page, other)| other_page == page && covers(own, other))
            })
            .collect();
        for &id in &overflowing {
            self.settle_block(id, false);
        }
        !overflowing.is_empty()
    }

    /// See [`Self::settle_new_block`]. With `up`, a block that is too close to
    /// the end of the page may also move up into free space.
    fn settle_block(&mut self, id: u64, up: bool) {
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.sync_sheet_if_needed();
        let boxes = |page: usize| -> Vec<(u64, DocRect)> {
            let blocks = (self.sheet.regions.iter())
                .map(|region| (region.id, region.page, region.pos, region.bounds));
            let others = (self.sheet.document_regions.iter())
                .map(|region| (region.id, region.page, region.pos, region.bounds));
            blocks
                .chain(others)
                .filter(|&(_, on, ..)| on == page)
                .map(|(id, _, pos, size)| (id, DocRect::new(pos.x, pos.y, size.width, size.height)))
                .collect()
        };
        let Some(start) = self.document.worksheet.region_page(id) else {
            return;
        };
        let Some(own) =
            (boxes(start).into_iter()).find_map(|(other, rect)| (other == id).then_some(rect))
        else {
            return;
        };
        // Inside an area or a solve block a block belongs to the content.
        let is_inside = |outer: DocRect, inner: DocRect| {
            inner.x > outer.x
                && inner.y > outer.y
                && inner.x < outer.x + outer.width
                && inner.y < outer.y + outer.height
                && (self.sheet.document_regions.iter()).any(|region| {
                    region.pos.x == outer.x
                        && region.pos.y == outer.y
                        && matches!(
                            region.kind,
                            DocumentRegionKind::Area { .. } | DocumentRegionKind::SolveBlock { .. }
                        )
                })
        };
        let is_area = (self.document.worksheet.region(id))
            .is_some_and(|region| matches!(region.kind, RegionKind::Area(_)));
        let area = (!is_area)
            .then(|| {
                let at = mathcrab_document::Position { x: own.x, y: own.y };
                let area = self.sheet.layout.area_body_at(start, at)?;
                Some(self.sheet.layout.area(area)?.clone())
            })
            .flatten()
            .filter(|area| !area.locked);
        let pages = self.document.worksheet.pages.len();
        let margins = self.effective_margins();
        let mut place = None;
        for page in start..pages {
            let taken = boxes(page);
            let taken: Vec<DocRect> = (taken.into_iter())
                .filter(|&(other, rect)| other != id && !is_inside(rect, own))
                .map(|(_, rect)| rect)
                .collect();
            let grid = self.page_grid(page);
            let bottom = self.document.worksheet.pages[page].height - margins.bottom;
            let top = if page == start { own.y } else { grid.origin.y };
            let free = grid.free_row(top, bottom, own, &taken).or_else(|| {
                // Too close to the end of the page: move up as far as needed.
                (up && page == start && area.is_none())
                    .then(|| grid.free_row_above(top, bottom, own, &taken))
                    .flatten()
            });
            if let Some(y) = free {
                place = Some((page, y));
                break;
            }
        }
        let (page, y) = place.unwrap_or_else(|| {
            let geometry = self.document.worksheet.pages[pages - 1];
            self.document.worksheet.insert_page(pages, geometry);
            (pages, self.page_grid(pages).origin.y)
        });
        if page != start {
            self.document.worksheet.set_region_page(id, page);
        }
        if page != start || y != own.y {
            let position = mathcrab_document::Position { x: own.x, y };
            self.document.worksheet.set_region_position(id, position);
        }
        self.current_page = page;
        if let Some(area) = area.filter(|_| page == start) {
            let local = mathcrab_document::Position {
                x: (own.x - area.pos.x).max(document_regions::AREA_CHILD_INDENT_PT),
                y: (y - area.pos.y).max(AREA_HEADER_HEIGHT_PT + 2.0),
            };
            document_regions::adopt_region_into_area(
                &mut self.document.worksheet,
                area.id,
                id,
                local,
            );
            self.structure_revision = self.structure_revision.wrapping_add(1);
        }
    }

    /// Painted box of a region in stacked worksheet points.
    fn region_painted_rect(&self, id: u64, shaper: &EguiShaper<'_>) -> Option<DocRect> {
        if let Some(region) = self.sheet.regions.iter().find(|region| region.id == id) {
            return Some(self.math_region_live_doc_rect(region, shaper));
        }
        let region = self.sheet.document_region(id)?;
        Some(self.sheet.document_region_rect(region))
    }

    /// Whether the pointer can drag a region.
    pub(super) fn region_is_movable(&self, id: u64) -> bool {
        let worksheet = &self.document.worksheet;
        match document_regions::parent_area_of(worksheet, id) {
            // The content of a locked area stays as it is.
            Some(area) => !document_regions::find_region(worksheet, area).is_some_and(
                |region| matches!(&region.kind, RegionKind::Area(area) if area.locked),
            ),
            // Equations are stacked by their solve block.
            None => worksheet.region(id).is_some(),
        }
    }

    /// Whether a region has a size of its own instead of one that follows from
    /// its content.
    pub(super) fn region_is_resizable(&self, id: u64) -> bool {
        self.region_is_movable(id)
            && document_regions::find_region(&self.document.worksheet, id).is_some_and(|region| {
                !matches!(
                    region.kind,
                    RegionKind::Area(_) | RegionKind::SolveBlock(_) | RegionKind::Include(_)
                )
            })
    }

    /// Whether a worksheet point lies on the free space of an open area.
    pub(super) fn is_area_body(&self, id: u64, point: Point) -> bool {
        self.area_body_under_doc_point(point)
            .is_some_and(|(_, area, ..)| area == id)
    }

    fn region_is_container(&self, id: u64) -> bool {
        self.document.worksheet.region(id).is_some_and(|region| {
            matches!(region.kind, RegionKind::Area(_) | RegionKind::SolveBlock(_))
        })
    }

    /// Whether clicking a region's content places a text caret.
    pub(super) fn region_takes_text(&self, id: u64) -> bool {
        document_regions::find_region(&self.document.worksheet, id).is_some_and(|region| {
            matches!(
                region.kind,
                RegionKind::Math(_) | RegionKind::Text(_) | RegionKind::RichText(_)
            )
        })
    }

    /// Region part under a worksheet point, judged by the painted boxes.
    pub(super) fn region_target_at(
        &self,
        point: Point,
        shaper: &EguiShaper<'_>,
    ) -> Option<(u64, RegionChromeHit)> {
        let zoom = self.model.view.zoom();
        let state = |id: u64| {
            if self.editor.active_region() == Some(id) {
                RegionChromeState::Editing
            } else if self.is_region_selected(id) {
                RegionChromeState::Selected
            } else {
                RegionChromeState::Idle
            }
        };
        // Measuring live math is costly, so only regions near the pointer are.
        let near = |rect: DocRect| {
            let pad = 48.0 + 24.0 / zoom;
            DocRect::new(
                rect.x - pad,
                rect.y - pad,
                rect.width * 1.5 + 2.0 * pad,
                rect.height * 1.5 + 2.0 * pad,
            )
            .contains(point)
        };
        let mut candidates = Vec::new();
        for region in self.sheet.regions.iter().rev() {
            if near(self.sheet.region_rect(region)) {
                candidates.push(RegionChromeCandidate {
                    id: region.id,
                    rect: self.math_region_live_doc_rect(region, shaper),
                    state: state(region.id),
                    movable: self.region_is_movable(region.id),
                    resizable: self.region_is_resizable(region.id),
                    container: false,
                });
            }
        }
        for region in self.sheet.document_regions.iter().rev() {
            candidates.push(RegionChromeCandidate {
                id: region.id,
                rect: self.sheet.document_region_rect(region),
                state: state(region.id),
                movable: self.region_is_movable(region.id),
                resizable: self.region_is_resizable(region.id),
                container: self.region_is_container(region.id),
            });
        }
        region_chrome_target(&candidates, point, zoom)
    }

    /// Pointer shape for the region part under the pointer.
    pub(super) fn canvas_cursor(
        &self,
        target: Option<(u64, RegionChromeHit)>,
        over_page: bool,
    ) -> Option<egui::CursorIcon> {
        if self.region_drag.is_some() {
            return Some(egui::CursorIcon::Grabbing);
        }
        if self.resize_drag.is_some() {
            return Some(egui::CursorIcon::ResizeNwSe);
        }
        if self.placement.is_some() {
            return over_page.then_some(egui::CursorIcon::Crosshair);
        }
        match target {
            Some((_, RegionChromeHit::Resize)) => Some(egui::CursorIcon::ResizeNwSe),
            Some((_, RegionChromeHit::Move)) => Some(egui::CursorIcon::Grab),
            Some((id, _)) if self.region_takes_text(id) => Some(egui::CursorIcon::Text),
            // The body of an area is blank space for new regions.
            Some((id, _))
                if self
                    .sheet
                    .layout
                    .area(id)
                    .is_some_and(|area| !area.collapsed) =>
            {
                Some(egui::CursorIcon::Crosshair)
            }
            Some(_) => None,
            None => over_page.then_some(egui::CursorIcon::Crosshair),
        }
    }

    /// Select the region under a drag, keeping a multi-selection it belongs to.
    fn select_for_drag(&mut self, id: u64) {
        if self.is_region_selected(id) {
            self.model.selected_region = Some(id);
        } else {
            self.model.set_selection(Some(id));
        }
        if let Some(page) = document_regions::top_level_region_id(&self.document.worksheet, id)
            .and_then(|top| self.document.worksheet.region_page(top))
        {
            self.current_page = page;
        }
    }

    /// Leave edit mode because a drag started, returning whether `grabbed` was
    /// being edited and the region to prune if it is still empty.
    pub(super) fn commit_edit_for_drag(&mut self, grabbed: Option<u64>) -> (bool, Option<u64>) {
        if !self.editor.is_editing() {
            return (false, None);
        }
        let was_editing = grabbed.is_some() && self.editor.active_region() == grabbed;
        let is_empty = was_editing
            && self
                .editor
                .active_source()
                .is_none_or(|source| source.trim().is_empty());
        // Dragging a region that was just created must not delete it.
        let prune = if is_empty {
            self.prune_empty_region_on_exit.take()
        } else {
            None
        };
        self.finish_editing();
        self.flush_editor_journal();
        self.sync_sheet_if_needed();
        (was_editing, prune)
    }

    /// Start moving the selection by dragging region `id`. Returns `false` when
    /// the region cannot be dragged.
    pub(super) fn begin_region_drag(
        &mut self,
        id: u64,
        press_screen: Pos2,
        press_doc: Point,
        (was_editing, prune_on_exit): (bool, Option<u64>),
        shaper: &EguiShaper<'_>,
    ) -> bool {
        // An equation of a solve block takes the whole block along.
        let id = match self
            .sheet
            .layout
            .placement(id)
            .and_then(|child| child.parent)
        {
            Some(block) if document_regions::is_solve_block_child(&self.document.worksheet, id) => {
                block
            }
            _ => id,
        };
        self.select_for_drag(id);
        if !self.region_is_movable(id) {
            return false;
        }
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let worksheet = &self.document.worksheet;
        let bounds = |id| self.selected_region_bounds(id);
        let mut moved = moved_regions(worksheet, &self.selected_ids(), bounds);
        if !moved.iter().any(|region| region.id == id) {
            moved = moved_regions(worksheet, &[id], bounds);
        }
        self.start_where_drawn(&mut moved);
        let regions: Vec<DraggedRegion> = moved
            .into_iter()
            .filter_map(|moved| {
                let area_body = moved.parent_area.and_then(|area_id| {
                    let area = self.sheet.layout.area(area_id)?;
                    let origin = self.sheet.page_origin(area.page);
                    Some(DocRect::new(
                        origin.x + area.pos.x,
                        origin.y + area.pos.y + area.collapsed_height,
                        area.width,
                        area.height - area.collapsed_height,
                    ))
                });
                Some(DraggedRegion {
                    start_rect: self.region_painted_rect(moved.id, shaper)?,
                    moved,
                    area_body,
                })
            })
            .collect();
        if !regions.iter().any(|region| region.moved.id == id) {
            return false;
        }
        self.region_drag = Some(RegionDrag {
            region_id: id,
            before,
            press_screen,
            press_doc,
            last_doc: press_doc,
            regions,
            started: false,
            was_editing,
            prune_on_exit,
        });
        true
    }

    /// Let blocks that are kept out of a margin start from where they are drawn
    /// instead of where they are stored.
    fn start_where_drawn(&self, regions: &mut [MovedRegion]) {
        for region in regions {
            if let Some(shift) = self.sheet.layout.moved_inside.get(&region.id) {
                region.start.x += shift.x;
                region.start.y += shift.y;
            }
        }
    }

    /// Largest size a block can get without reaching into a margin.
    pub(super) fn room_to_resize(&self, id: u64) -> crate::domain::Size {
        let Some(placement) = self.sheet.layout.placement(id) else {
            return crate::writing_area::Room::UNLIMITED.size;
        };
        let area = crate::writing_area::writing_area(&self.document.worksheet, placement.page);
        crate::domain::Size {
            width: area.right() - placement.pos.x,
            height: area.bottom() - placement.pos.y,
        }
    }

    /// Let the dragged regions follow the pointer.
    pub(super) fn update_region_drag(&mut self, pointer: Pos2, doc_point: Point) {
        let Some(drag) = self.region_drag.as_mut() else {
            return;
        };
        if !drag.started && pointer.distance(drag.press_screen) < DRAG_DEAD_ZONE_PX {
            return;
        }
        drag.started = true;
        drag.last_doc = doc_point;
        let delta = Point {
            x: doc_point.x - drag.press_doc.x,
            y: doc_point.y - drag.press_doc.y,
        };
        let id = drag.region_id;
        let regions: Vec<MovedRegion> = drag.regions.iter().map(|region| region.moved).collect();
        self.apply_region_moves(&regions, delta);
        if let Some(page) = self.document.worksheet.region_page(id) {
            self.current_page = page;
        }
    }

    fn apply_region_moves(&mut self, regions: &[MovedRegion], delta: Point) {
        if move_regions_by_shared_delta(&mut self.document.worksheet, regions, delta) {
            self.structure_revision = self.structure_revision.wrapping_add(1);
            self.sync_sheet_if_needed();
        }
    }

    /// Correction that puts a dragged region on the worksheet grid.
    fn grid_snap_correction(&self, region: &DraggedRegion, delta: Point) -> Point {
        let target = if region.moved.parent_area.is_some() {
            Point {
                x: region.start_rect.x + delta.x,
                y: region.start_rect.y + delta.y,
            }
        } else {
            let origin = self.sheet.page_origin(region.moved.page);
            Point {
                x: origin.x + region.moved.start.x + delta.x,
                y: origin.y + region.moved.start.y + delta.y,
            }
        };
        let page = if region.moved.parent_area.is_some() {
            region.moved.page
        } else {
            nearest_page_for_doc_y(&self.document.worksheet, target.y)
        };
        let origin = self.sheet.page_origin(page);
        let correction = self
            .page_grid(page)
            .correction(mathcrab_document::Position {
                x: target.x - origin.x,
                y: target.y - origin.y,
            });
        Point {
            x: correction.x,
            y: correction.y,
        }
    }

    /// Drop the dragged regions as one undo step. The dragged region lands on
    /// the grid unless `freehand` is set and the others keep their distance.
    pub(super) fn finish_region_drag(&mut self, freehand: bool) {
        let Some(drag) = self.region_drag.take() else {
            return;
        };
        if !drag.started {
            // Held without moving: nothing changes, not even edit mode.
            if drag.was_editing {
                self.start_editing_region(drag.region_id);
                self.prune_empty_region_on_exit = drag.prune_on_exit;
            }
            return;
        }
        let mut delta = Point {
            x: drag.last_doc.x - drag.press_doc.x,
            y: drag.last_doc.y - drag.press_doc.y,
        };
        if !freehand
            && let Some(anchor) = drag.regions.iter().find(|r| r.moved.id == drag.region_id)
        {
            let correction = self.grid_snap_correction(anchor, delta);
            delta.x += correction.x;
            delta.y += correction.y;
        }
        let moved: Vec<MovedRegion> = drag.regions.iter().map(|region| region.moved).collect();
        self.apply_region_moves(&moved, delta);

        let mut anchor_id = drag.region_id;
        let mut ids = self.selected_ids();
        for region in &drag.regions {
            let id = region.moved.id;
            let pointer = (id == drag.region_id).then_some(drag.last_doc);
            let corner = Point {
                x: region.start_rect.x + delta.x,
                y: region.start_rect.y + delta.y,
            };
            let new_id = if region.moved.parent_area.is_some() {
                self.detach_dropped_child(region, corner, pointer)
            } else {
                self.adopt_dropped_region(id, corner, region.start_rect, pointer);
                None
            };
            if let Some(new_id) = new_id {
                for selected in &mut ids {
                    if *selected == id {
                        *selected = new_id;
                    }
                }
                if anchor_id == id {
                    anchor_id = new_id;
                    self.pending_region_focus = Some(new_id);
                }
            }
        }
        self.model.set_selection_many(ids);
        self.select_for_drag(anchor_id);
        self.finish_structural(
            if drag.regions.len() > 1 {
                "move regions"
            } else {
                "move region"
            },
            drag.before,
        );
        if drag.prune_on_exit.is_some() {
            self.start_editing_region(anchor_id);
            self.prune_empty_region_on_exit = Some(anchor_id);
        }
    }

    /// Turn an area child dropped outside its area into a top-level region,
    /// returning its new id.
    fn detach_dropped_child(
        &mut self,
        region: &DraggedRegion,
        corner: Point,
        pointer: Option<Point>,
    ) -> Option<u64> {
        let id = region.moved.id;
        let probe = pointer.unwrap_or(Point {
            x: corner.x + region.start_rect.width * 0.5,
            y: corner.y + region.start_rect.height * 0.5,
        });
        if region.area_body.is_none_or(|body| body.contains(probe)) {
            return None;
        }
        let page = page_at_doc_point(&self.document.worksheet, probe).unwrap_or(region.moved.page);
        let origin = self.sheet.page_origin(page);
        let raw = mathcrab_document::Position {
            x: (corner.x - origin.x).max(0.0),
            y: (corner.y - origin.y).max(0.0),
        };
        let pos = clamp_position_to_page(&self.document.worksheet, page, raw, region.moved.bounds);
        let new_id =
            document_regions::detach_area_child(&mut self.document.worksheet, id, page, pos)?;
        if !self.editor.duplicate_region_source(id, new_id) {
            self.editor
                .ensure_region_from_worksheet(&self.document.worksheet, new_id);
        }
        self.editor.remove_region_source(id);
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.sync_sheet_if_needed();
        Some(new_id)
    }

    /// Move a top-level region dropped on an expanded area into that area.
    fn adopt_dropped_region(
        &mut self,
        id: u64,
        corner: Point,
        rect: DocRect,
        pointer: Option<Point>,
    ) {
        let is_area =
            |region: &mathcrab_document::Region| matches!(region.kind, RegionKind::Area(_));
        if self.document.worksheet.region(id).is_none_or(is_area) {
            return;
        }
        let center = Point {
            x: corner.x + rect.width * 0.5,
            y: corner.y + rect.height * 0.5,
        };
        let Some((page, area_id, area_pos, _)) = pointer
            .and_then(|pointer| self.area_body_under_doc_point(pointer))
            .or_else(|| self.area_body_under_doc_point(center))
        else {
            return;
        };
        let locked =
            self.document.worksheet.region(area_id).is_some_and(
                |region| matches!(&region.kind, RegionKind::Area(area) if area.locked),
            );
        if locked {
            self.status_notice = Some("Area is locked".to_string());
            return;
        }
        let origin = self.sheet.page_origin(page);
        let local = mathcrab_document::Position {
            x: (corner.x - origin.x - area_pos.x).max(document_regions::AREA_CHILD_INDENT_PT),
            y: (corner.y - origin.y - area_pos.y).max(AREA_HEADER_HEIGHT_PT + 2.0),
        };
        if document_regions::adopt_region_into_area(
            &mut self.document.worksheet,
            area_id,
            id,
            local,
        ) {
            self.current_page = page;
            self.structure_revision = self.structure_revision.wrapping_add(1);
            self.sync_sheet_if_needed();
        }
    }

    /// Abort a running move or resize and put every region back.
    pub(super) fn cancel_region_drag(&mut self) -> bool {
        let (before, resume) = if let Some(drag) = self.region_drag.take() {
            (drag.before, drag.prune_on_exit)
        } else if let Some(drag) = self.resize_drag.take() {
            (drag.before, drag.prune_on_exit)
        } else {
            return false;
        };
        self.document.worksheet = before.worksheet;
        self.current_page = before.current_page;
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.sync_sheet_if_needed();
        if let Some(id) = resume {
            self.start_editing_region(id);
            self.prune_empty_region_on_exit = Some(id);
        }
        true
    }

    /// Move several selected regions by one shared step as one undo step.
    pub(super) fn move_selection_by(&mut self, ids: &[u64], dx: f32, dy: f32) -> bool {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let mut regions = moved_regions(&self.document.worksheet, ids, |id| {
            self.selected_region_bounds(id)
        });
        self.start_where_drawn(&mut regions);
        if !nudge_regions(&mut self.document.worksheet, &regions, dx, dy) {
            return false;
        }
        self.finish_structural("move regions", before)
    }

    /// Place the caret of the edited math region at a worksheet point.
    pub(super) fn place_math_cursor(&mut self, point: Point, shaper: &EguiShaper<'_>) -> bool {
        if self.plot_field_edit.is_some() {
            return self.place_plot_field_cursor(point);
        }
        let Some(region_id) = self.editor.active_region() else {
            return false;
        };
        let Some(region) = self.sheet.regions.iter().find(|r| r.id == region_id) else {
            return false;
        };
        let origin = self.sheet.page_origin(region.page);
        let local = Point {
            x: point.x - origin.x - region.pos.x - REGION_PADDING,
            y: point.y - origin.y - region.pos.y - REGION_PADDING,
        };
        let eval_text = match &region.kind {
            RegionDisplayKind::Math { outcome, .. } => {
                self.active_eval_embedded_text(region_id, outcome.as_ref())
            }
            _ => None,
        };
        let look = region.math_look();
        let shaper = &look.shaper(shaper);
        let defined_names = self.defined_names_up_to(region_id);
        let unit_pred = |name: &str| is_unit_symbol_in_scope(name, &defined_names);
        let Some((_, se)) = &mut self.struct_editor else {
            return false;
        };
        let (_, slot_map) = se.to_layout_box_with_eval_and_units(
            &look.layout_style(),
            shaper,
            eval_text.as_deref(),
            Some(&unit_pred),
        );
        se.place_cursor_at_point(local, &slot_map, shaper)
    }

    /// Start selecting math by dragging from a worksheet point.
    pub(super) fn begin_math_drag_selection(&mut self, point: Point, shaper: &EguiShaper<'_>) {
        if self.place_math_cursor(point, shaper)
            && let Some((region_id, se)) = &self.struct_editor
        {
            self.math_drag_anchor = Some((*region_id, se.cursor().clone()));
            self.history.break_coalescing();
        }
    }

    /// Select the smallest expression holding both ends of a drag.
    pub(super) fn update_math_drag_selection(&mut self, point: Point, shaper: &EguiShaper<'_>) {
        let Some((region_id, anchor)) = self.math_drag_anchor.clone() else {
            return;
        };
        if self.math_region() != Some(region_id) || !self.place_math_cursor(point, shaper) {
            return;
        }
        if let Some((_, se)) = &mut self.struct_editor {
            let cursor = math_drag_cursor(&anchor, se.cursor());
            se.set_cursor(cursor);
        }
    }

    /// Move the crosshair one grid step, entering the region it lands on.
    pub(super) fn step_crosshair(&mut self, step: CrosshairStep) -> bool {
        let Some(point) = self.insertion_point() else {
            return false;
        };
        let grid = self.page_grid(point.page);
        let (dx, dy) = match step {
            CrosshairStep::Left => (-1.0, 0.0),
            CrosshairStep::Right => (1.0, 0.0),
            CrosshairStep::Up => (0.0, -1.0),
            CrosshairStep::Down => (0.0, 1.0),
        };
        let snapped = grid.correction(point.pos);
        let target = mathcrab_document::Position {
            x: point.pos.x + snapped.x + dx * grid.cell,
            y: point.pos.y + snapped.y + dy * grid.cell,
        };
        let (page, target) = match step {
            CrosshairStep::Down if self.leaves_page_below(point) => {
                // Holding the key does not pile up empty pages.
                let last = point.page + 1 == self.document.worksheet.pages.len();
                let mut placements = self.sheet.layout.placements.values();
                if last && point.page > 0 && placements.all(|at| at.page != point.page) {
                    return false;
                }
                if last {
                    return self.continue_on_next_page(point);
                }
                let y = self.page_grid(point.page + 1).origin.y;
                (
                    point.page + 1,
                    mathcrab_document::Position { x: target.x, y },
                )
            }
            CrosshairStep::Up if target.y < grid.origin.y - 0.5 => {
                let Some(above) = point.page.checked_sub(1) else {
                    return false;
                };
                let grid = self.page_grid(above);
                let y = grid.rect().bottom() - grid.cell;
                (above, mathcrab_document::Position { x: target.x, y })
            }
            _ => (point.page, target),
        };
        let pos = self.snap_to_grid(page, target);
        let origin = self.sheet.page_origin(page);
        let doc = Point {
            x: origin.x + pos.x,
            y: origin.y + pos.y,
        };
        let mut parent_area = None;
        if let Some(id) = self.sheet.hit_test(doc) {
            let area_body = self
                .sheet
                .layout
                .area_body_at(page, pos)
                .filter(|area| *area == id);
            if area_body.is_some() {
                parent_area = area_body;
            } else {
                self.enter_region_from_crosshair(id, step);
                self.current_page = page;
                return true;
            }
        }
        self.set_crosshair(InsertionPoint {
            page,
            pos,
            parent_area,
            parent_band: None,
        });
        true
    }

    /// Whether a step down from `point` leaves the last row of its page.
    fn leaves_page_below(&self, point: InsertionPoint) -> bool {
        let grid = self.page_grid(point.page);
        point.pos.y + grid.cell > grid.rect().bottom() - 0.5
    }

    /// Take the crosshair to the first row of the next page, in the same
    /// column. After the last page, a page is added.
    fn continue_on_next_page(&mut self, point: InsertionPoint) -> bool {
        let next = point.page + 1;
        if next == self.document.worksheet.pages.len() && !self.insert_page_after(point.page) {
            return false;
        }
        self.start_page(next, Some(point.pos.x));
        true
    }

    fn set_crosshair(&mut self, point: InsertionPoint) {
        self.insertion = Some(point);
        self.current_page = point.page;
        let origin = self.sheet.page_origin(point.page);
        let top_left = self.model.view.doc_to_screen(Point {
            x: origin.x + point.pos.x,
            y: origin.y + point.pos.y,
        });
        let zoom = self.model.view.zoom();
        // Scroll just far enough to keep the crosshair in view.
        let scroll = |start: f32, size: f32, viewport: f32| {
            if start < 0.0 || viewport <= size {
                -start
            } else {
                (viewport - size - start).min(0.0)
            }
        };
        let dx = scroll(
            top_left.x,
            INSERTION_BOX.width * zoom,
            self.last_canvas_size.x,
        );
        let dy = scroll(
            top_left.y,
            INSERTION_BOX.height * zoom,
            self.last_canvas_size.y,
        );
        self.model.view.pan_by(dx, dy);
    }

    /// Activate the region the crosshair ran into, with the caret on the side
    /// it was entered from. Regions without a caret are selected.
    fn enter_region_from_crosshair(&mut self, id: u64, step: CrosshairStep) {
        self.insertion = None;
        self.model.set_selection(Some(id));
        self.pending_region_focus = Some(id);
        if !self.region_takes_text(id) || !self.start_editing_region(id) {
            return;
        }
        let at_start = matches!(step, CrosshairStep::Right | CrosshairStep::Down);
        if let Some(editor) = self.editor.active_rich_text_editor_mut() {
            if at_start {
                editor.move_document_start(false);
            } else {
                editor.move_document_end(false);
            }
        } else if self.active_math_editing() {
            self.place_math_cursor_at_edge(id, at_start);
        } else if at_start {
            self.editor.move_document_start(false);
        } else {
            self.editor.move_document_end(false);
        }
    }

    fn place_math_cursor_at_edge(&mut self, region_id: u64, at_start: bool) {
        let Some((id, se)) = &mut self.struct_editor else {
            return;
        };
        if *id != region_id {
            return;
        }
        let action = if at_start {
            MathEditAction::MoveLeft
        } else {
            MathEditAction::MoveRight
        };
        // The caret of a freshly opened region sits at one end; walk to the
        // other. The bound only guards against a cursor that never settles.
        for _ in 0..4096 {
            let before = se.cursor().clone();
            se.apply(action);
            if *se.cursor() == before {
                break;
            }
        }
    }

    /// `Enter` on the blank canvas: insert one grid row at the crosshair and
    /// move the crosshair below it, like Prime's `InsertSpaceCommand`.
    pub(super) fn insert_line_at_crosshair(&mut self) -> bool {
        let Some(point) = self.insertion_point() else {
            return false;
        };
        if point.parent_area.is_none() && self.leaves_page_below(point) {
            return self.continue_on_next_page(point);
        }
        let spacing = self.page_grid(point.page).cell;
        self.shift_blocks_below(point, spacing, "insert space");
        let target = mathcrab_document::Position {
            x: point.pos.x,
            y: point.pos.y + spacing,
        };
        let page = point.page;
        let pos = self.snap_to_grid(page, target);
        // The crosshair stays inside the area it is in.
        if point.parent_area.is_some()
            && self.sheet.layout.area_body_at(page, pos) != point.parent_area
        {
            return true;
        }
        self.set_crosshair(InsertionPoint { page, pos, ..point });
        true
    }

    /// Blocks on the page or in the area of the crosshair, split into the ones
    /// that start above or beside it and the ones that start below it.
    fn blocks_around(&self, point: InsertionPoint) -> (Vec<PlacedBlock>, Vec<PlacedBlock>) {
        let bounds = self.sheet.bounds_map();
        self.sheet
            .layout
            .placements
            .values()
            .filter(|at| at.page == point.page && at.parent == point.parent_area)
            .map(|at| {
                let size = bounds.get(&at.id).copied().unwrap_or_default();
                (
                    at.id,
                    Rect::new(at.pos.x, at.pos.y, size.width, size.height),
                )
            })
            .partition(|(_, block)| block.y <= point.pos.y + 0.5)
    }

    /// Move the blocks below the crosshair down, or up when `amount` is
    /// negative.
    fn shift_blocks_below(&mut self, point: InsertionPoint, amount: f32, label: &str) -> bool {
        self.flush_editor_journal();
        let (_, below) = self.blocks_around(point);
        let below: Vec<u64> = below.into_iter().map(|(id, _)| id).collect();
        let before = self.capture_snapshot();
        let bounds = self.sheet.bounds_map();
        let moved = insert_vertical_space(&mut self.document.worksheet, &below, amount, |id| {
            bounds.get(&id).copied().unwrap_or_default()
        });
        if moved {
            self.finish_structural(label, before);
        }
        moved
    }

    /// Whole empty rows between `point` and the blocks below it, which can be
    /// removed without a block running into another one. `None` when there is
    /// nothing below.
    fn empty_rows_below(&self, point: InsertionPoint) -> Option<f32> {
        let (above, below) = self.blocks_around(point);
        let cell = self.page_grid(point.page).cell;
        // Next to a block on the row of the crosshair nothing moves up, so
        // blocks keep their order.
        let row_taken = (above.iter()).any(|(_, block)| block.y > point.pos.y - 0.5);
        let start = point.pos.y + if row_taken { cell } else { 0.0 };
        let room = below
            .iter()
            .map(|(_, block)| {
                let limit = above
                    .iter()
                    .filter(|(_, other)| {
                        other.x < block.x + block.width && block.x < other.x + other.width
                    })
                    .map(|(_, other)| other.y + other.height)
                    .fold(start, f32::max);
                block.y - limit
            })
            .min_by(f32::total_cmp)?;
        // Rounding must not hide a row that was just added.
        Some(((room + 0.05) / cell).floor().max(0.0))
    }

    /// Whether there is an empty row below the crosshair to remove.
    pub(super) fn has_empty_line_below(&self) -> bool {
        self.insertion_point()
            .and_then(|point| self.empty_rows_below(point))
            .is_some_and(|rows| rows >= 1.0)
    }

    /// Add an empty row at the crosshair, which stays where it is.
    pub(super) fn add_line_at_crosshair(&mut self) -> bool {
        let Some(point) = self.insertion_point() else {
            return false;
        };
        let cell = self.page_grid(point.page).cell;
        let added = self.shift_blocks_below(point, cell, "add line");
        if !added {
            self.status_notice = Some(
                if self.blocks_around(point).1.is_empty() {
                    "There is nothing below the cursor to move"
                } else {
                    "There is no room left on this page"
                }
                .to_owned(),
            );
        }
        added
    }

    /// Pull the blocks below the crosshair up by one empty row, or by all empty
    /// rows with `all`.
    pub(super) fn remove_space_at_crosshair(&mut self, all: bool) -> bool {
        let Some(point) = self.insertion_point() else {
            return false;
        };
        let rows = self.empty_rows_below(point).unwrap_or(0.0);
        if rows < 1.0 {
            self.status_notice = Some("There is no empty line to remove below the cursor".into());
            return false;
        }
        let cell = self.page_grid(point.page).cell;
        let rows = if all { rows } else { 1.0 };
        self.shift_blocks_below(point, -rows * cell, "remove space")
    }

    /// `Backspace` on the blank canvas takes back what `Enter` did: the empty
    /// row above the crosshair goes and the crosshair moves up.
    pub(super) fn remove_line_above_crosshair(&mut self) -> bool {
        let Some(point) = self.insertion_point() else {
            return false;
        };
        let grid = self.page_grid(point.page);
        let row_above = InsertionPoint {
            pos: mathcrab_document::Position {
                x: point.pos.x,
                y: point.pos.y - grid.cell,
            },
            ..point
        };
        let outside = match point.parent_area {
            Some(area) => self.sheet.layout.area_body_at(point.page, row_above.pos) != Some(area),
            None => row_above.pos.y < grid.origin.y - 0.5,
        };
        let covered = self.blocks_around(row_above).0.iter().any(|(_, block)| {
            block.y + block.height > row_above.pos.y + 0.5
                && block.x <= point.pos.x
                && point.pos.x < block.x + block.width
        });
        if outside || covered {
            return false;
        }
        match self.empty_rows_below(row_above) {
            Some(rows) if rows < 1.0 => return false,
            Some(_) => {
                self.shift_blocks_below(row_above, -grid.cell, "remove space");
            }
            None => {}
        }
        self.set_crosshair(row_above);
        true
    }

    /// Paste clipboard text on the canvas: copied regions when the text came
    /// from them, otherwise a new text region at the crosshair.
    pub(super) fn paste_on_canvas(&mut self, text: &str) -> bool {
        let is_region_copy =
            !self.region_clipboard.is_empty() && self.region_clipboard_summary == text;
        if is_region_copy || self.insertion_point().is_none() || text.trim().is_empty() {
            return self.paste_region_clipboard();
        }
        if self
            .create_region_on_current_page(RegionTool::RichText)
            .is_none()
        {
            return false;
        }
        let text = text.replace("\r\n", "\n");
        self.apply_rich_edit("paste", |editor| editor.paste(&text))
    }
}

/// Cursor that selects the smallest expression containing the leaves of both
/// cursors, or a plain caret while the pointer has not left its start.
fn math_drag_cursor(anchor: &EditCursor, head: &EditCursor) -> EditCursor {
    let NodePath(from) = &anchor.path;
    let NodePath(to) = &head.path;
    let mut cursor = EditCursor::new(anchor.path.clone(), anchor.caret);
    if from == to {
        cursor.leaf_selected = anchor.caret != head.caret;
    } else {
        let shared = from.iter().zip(to).take_while(|(a, b)| a == b).count();
        // A selection stays on one side of a definition.
        cursor.selection_depth = from.len() - shared.max(1).min(from.len());
        cursor.leaf_selected = cursor.selection_depth == 0;
    }
    cursor
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_drag_selects_the_smallest_shared_expression() {
        let root = NodePath::single(PathStep::StmtBare);
        let num = root.with(PathStep::FractionNum);
        let den = root.with(PathStep::FractionDen);
        let anchor = EditCursor::new(num.clone(), 1);
        assert!(!math_drag_cursor(&anchor, &anchor).has_selection());
        let within = math_drag_cursor(&anchor, &EditCursor::new(num.clone(), 0));
        assert!(within.leaf_selected);
        assert_eq!(within.selected_path(), num);
        let across = math_drag_cursor(&anchor, &EditCursor::new(den, 0));
        assert_eq!(across.selected_path(), root);
        let other_side = NodePath::single(PathStep::StmtDefineRhs);
        let bounded = math_drag_cursor(&anchor, &EditCursor::new(other_side, 0));
        assert_eq!(bounded.selected_path(), root);
    }
}
