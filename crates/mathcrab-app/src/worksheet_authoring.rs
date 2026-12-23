//! Pure worksheet authoring operations built on `mathcrab-document`'s
//! [`Worksheet`] mutation API.
//!
//! Every structural change goes through the document API (`add`,
//! `replace_region_kind`, `set_region_position`, `set_region_page`,
//! `set_region_size`, `duplicate_region`, `remove_region`, `add_page`,
//! `remove_page`) so region ids, optional sizes and page assignments keep the
//! document invariants used by canonical `.mcrab` serialization.

use mathcrab_core::{Expr, Statement};
use mathcrab_document::{Page, Position, Region, RegionKind, RichTextDocument, Size, Worksheet};

use crate::domain::{PAGE_GAP, REGION_PADDING, Size as DisplaySize, page_layouts_for_mode};
use crate::render_bridge::Point;

/// Default arrow-key move step in points.
pub const MOVE_STEP_PT: f32 = 10.0;

/// Default keyboard resize step in points.
pub const RESIZE_STEP_PT: f32 = 10.0;

/// Offset applied to duplicated regions in points.
pub const DUPLICATE_OFFSET_PT: f32 = 16.0;

/// Minimum explicit content width in points.
pub const MIN_CONTENT_WIDTH: f32 = 16.0;

/// Minimum explicit content height in points.
pub const MIN_CONTENT_HEIGHT: f32 = 12.0;

/// Width of a moved region that must stay on the page, in points.
///
/// Prime lets regions extend into the non-printable space right of the page;
/// keeping this much on the page leaves every region reachable.
pub const MIN_ON_PAGE_WIDTH: f32 = 120.0;

/// Region kind offered by the authoring toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionTool {
    /// Create an empty math region focused for linear source entry.
    Math,
    /// Create an empty plain text region focused for multiline text entry.
    Text,
    /// Create a styled rich text box with inline embedded math support.
    RichText,
}

impl RegionTool {
    /// Short toolbar label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Math => "Math region",
            Self::Text => "Text region",
            Self::RichText => "Text box",
        }
    }

    /// Accessible hint shown while placement mode is active.
    pub fn placement_hint(self) -> &'static str {
        match self {
            Self::Math => "Click a page or press Enter to place a math region (Esc cancels)",
            Self::Text => "Click a page or press Enter to place a text region (Esc cancels)",
            Self::RichText => "Click a page or press Enter to place a rich text box (Esc cancels)",
        }
    }
}

/// Resolve a pointer position to the page containing it, if any.
pub fn page_at_doc_point(worksheet: &Worksheet, point: Point) -> Option<usize> {
    page_layouts_for_mode(&worksheet.pages, worksheet.page_presentation.view_mode)
        .into_iter()
        .find(|page| page.rect().contains(point))
        .map(|page| page.index)
}

/// Choose the page nearest to a document y coordinate (clamped to first/last).
pub fn nearest_page_for_doc_y(worksheet: &Worksheet, doc_y: f32) -> usize {
    let layouts = page_layouts_for_mode(&worksheet.pages, worksheet.page_presentation.view_mode);
    if layouts.is_empty() {
        return 0;
    }
    let mut best = 0usize;
    let mut best_distance = f32::INFINITY;
    for page in &layouts {
        let top = page.origin.y;
        let bottom = page.origin.y + page.height;
        let distance = if doc_y < top {
            top - doc_y
        } else if doc_y > bottom {
            doc_y - bottom
        } else {
            0.0
        };
        if distance < best_distance {
            best_distance = distance;
            best = page.index;
        }
    }
    best
}

/// Clamp a page-local top-left position so a region of `size` stays on page.
pub fn clamp_position_to_page(
    worksheet: &Worksheet,
    page: usize,
    pos: Position,
    size: DisplaySize,
) -> Position {
    let Some(page_info) = worksheet.pages.get(page) else {
        return Position::default();
    };
    let width = if size.width.is_finite() {
        size.width
    } else {
        0.0
    };
    let height = if size.height.is_finite() {
        size.height
    } else {
        0.0
    };
    let max_x = (page_info.width - width.max(0.0)).max(0.0);
    let max_y = (page_info.height - height.max(0.0)).max(0.0);
    let x = if pos.x.is_finite() { pos.x } else { 0.0 };
    let y = if pos.y.is_finite() { pos.y } else { 0.0 };
    Position {
        x: x.clamp(0.0, max_x),
        y: y.clamp(0.0, max_y),
    }
}

/// Clamp the page-local top-left position of a region being moved.
///
/// Like [`clamp_position_to_page`], except that the region may extend past the
/// right page edge while [`MIN_ON_PAGE_WIDTH`] points of it stay on the page.
pub fn clamp_moved_position(
    worksheet: &Worksheet,
    page: usize,
    pos: Position,
    size: DisplaySize,
) -> Position {
    clamp_position_to_page(
        worksheet,
        page,
        pos,
        DisplaySize {
            width: size.width.min(MIN_ON_PAGE_WIDTH),
            height: size.height,
        },
    )
}

/// Create a math or text region at `pos` on `page`.
///
/// Math regions are stored with a placeholder `0` AST until the first valid
/// source is saved; the editor session starts their source empty so the
/// focused placeholder is shown. Returns the freshly allocated region id.
pub fn create_region_at(
    worksheet: &mut Worksheet,
    tool: RegionTool,
    page: usize,
    pos: Position,
) -> Option<u64> {
    if page >= worksheet.pages.len() {
        return None;
    }
    let page_info = worksheet.pages[page];
    let pos = Position {
        x: if pos.x.is_finite() {
            pos.x.clamp(0.0, page_info.width)
        } else {
            0.0
        },
        y: if pos.y.is_finite() {
            pos.y.clamp(0.0, page_info.height)
        } else {
            0.0
        },
    };
    let kind = match tool {
        RegionTool::Math => RegionKind::Math(Statement::Evaluate(Expr::Number(0.0))),
        RegionTool::Text => RegionKind::Text(String::new()),
        RegionTool::RichText => RegionKind::RichText(RichTextDocument::from_plain_text("")),
    };
    let id = worksheet.add(pos, kind);
    if page > 0 {
        worksheet.set_region_page(id, page);
    }
    Some(id)
}

/// Duplicate a region with a fresh id and a small diagonal offset.
pub fn duplicate_region(worksheet: &mut Worksheet, id: u64) -> Option<u64> {
    let new_id = worksheet.duplicate_region(id)?;
    if !worksheet.move_region(new_id, DUPLICATE_OFFSET_PT, DUPLICATE_OFFSET_PT) {
        let _ = worksheet.remove_region(new_id);
        return None;
    }
    Some(new_id)
}

/// Remove a region through the document API.
pub fn delete_region(worksheet: &mut Worksheet, id: u64) -> Option<Region> {
    worksheet.remove_region(id)
}

/// Move a region so its top-left lands at `doc_point` in stacked page space.
///
/// The target page is the page under the point (or the nearest page when the
/// point lies in a page gap). The local position is clamped to that page with
/// [`clamp_moved_position`] using the region's current display `bounds`.
pub fn move_region_to_doc_point(
    worksheet: &mut Worksheet,
    id: u64,
    doc_point: Point,
    bounds: DisplaySize,
) -> bool {
    let Some(region) = worksheet.region(id) else {
        return false;
    };
    let old_page = worksheet.region_page(id).unwrap_or(0);
    let old_pos = region.pos;
    if !doc_point.x.is_finite() || !doc_point.y.is_finite() {
        return false;
    }
    let target_page = nearest_page_for_doc_y(worksheet, doc_point.y);
    let layouts = page_layouts_for_mode(&worksheet.pages, worksheet.page_presentation.view_mode);
    let Some(layout) = layouts.get(target_page).copied() else {
        return false;
    };
    let raw = Position {
        x: doc_point.x - layout.origin.x,
        y: doc_point.y - layout.origin.y,
    };
    let clamped = clamp_moved_position(worksheet, target_page, raw, bounds);
    if old_page == target_page && old_pos == clamped {
        return false;
    }
    if old_page != target_page && !worksheet.set_region_page(id, target_page) {
        return false;
    }
    if !worksheet.set_region_position(id, clamped) {
        return false;
    }
    true
}

/// Move a region by a delta in points with page-boundary handling.
///
/// Moving above the top edge of a page crosses onto the previous page at its
/// bottom edge when one exists; moving below the bottom edge crosses onto the
/// next page at its top edge. On the first/last page the position is clamped
/// within the page. All mutations use `set_region_page` and
/// `set_region_position`.
pub fn move_region_by_paged(
    worksheet: &mut Worksheet,
    id: u64,
    dx: f32,
    dy: f32,
    bounds: DisplaySize,
) -> bool {
    if !dx.is_finite() || !dy.is_finite() {
        return false;
    }
    let Some(region) = worksheet.region(id) else {
        return false;
    };
    let current_page = worksheet.region_page(id).unwrap_or(0);
    let layouts = page_layouts_for_mode(&worksheet.pages, worksheet.page_presentation.view_mode);
    let Some(current) = layouts.get(current_page).copied() else {
        return false;
    };
    let old_pos = region.pos;
    let old_page = current_page;

    let height = if bounds.height.is_finite() {
        bounds.height.max(0.0)
    } else {
        0.0
    };

    let desired_x = old_pos.x + dx;
    let desired_y = old_pos.y + dy;
    let mut target_page = current_page;
    let mut local_y = desired_y;

    if desired_y < 0.0 && dy < 0.0 && current_page > 0 {
        let prev = layouts[current_page - 1];
        target_page = current_page - 1;
        local_y = (prev.height - height).max(0.0);
    } else if desired_y + height > current.height && dy > 0.0 && current_page + 1 < layouts.len() {
        target_page = current_page + 1;
        local_y = 0.0;
    }

    let target_pos = clamp_moved_position(
        worksheet,
        target_page,
        Position {
            x: desired_x,
            y: local_y,
        },
        bounds,
    );
    if target_page == old_page && target_pos == old_pos {
        return false;
    }
    if target_page != old_page && !worksheet.set_region_page(id, target_page) {
        return false;
    }
    if !worksheet.set_region_position(id, target_pos) {
        if target_page != old_page {
            let _ = worksheet.set_region_page(id, old_page);
        }
        return false;
    }
    true
}

/// Resize a region by `(dw, dh)` points through `set_region_size`.
///
/// The explicit size is a minimum/content-box size: text regions wrap to its
/// width and both math/text bounds grow to at least this size when larger than
/// their natural content. Existing explicit size is used as the starting
/// point when present; otherwise the current display bounds minus region
/// padding seed it.
pub fn resize_region_by(
    worksheet: &mut Worksheet,
    id: u64,
    current_bounds: DisplaySize,
    dw: f32,
    dh: f32,
) -> bool {
    if !dw.is_finite() || !dh.is_finite() || worksheet.region(id).is_none() {
        return false;
    }
    let base = worksheet.region_size(id).unwrap_or(Size {
        width: (current_bounds.width - 2.0 * REGION_PADDING).max(MIN_CONTENT_WIDTH),
        height: (current_bounds.height - 2.0 * REGION_PADDING).max(MIN_CONTENT_HEIGHT),
    });
    let new_size = Size {
        width: (base.width + dw).max(MIN_CONTENT_WIDTH),
        height: (base.height + dh).max(MIN_CONTENT_HEIGHT),
    };
    if new_size == base && worksheet.region_size(id) == Some(new_size) {
        return false;
    }
    worksheet.set_region_size(id, Some(new_size))
}

/// Add a default-sized page and return its index.
pub fn add_page(worksheet: &mut Worksheet) -> Option<usize> {
    worksheet.add_page(Page::default())
}

/// Add a page with an explicit geometry and return its zero-based index.
///
/// Returns `None` without modifying the worksheet when the page dimensions are
/// invalid (matching [`Worksheet::add_page`]).
pub fn add_page_with_geometry(worksheet: &mut Worksheet, page: Page) -> Option<usize> {
    worksheet.add_page(page)
}

/// Remove page `index`, keeping at least one page.
pub fn remove_page(worksheet: &mut Worksheet, index: usize) -> bool {
    worksheet.remove_page(index)
}

/// Spacing between stacked pages, re-exported for drag math.
pub const PAGE_STACK_GAP: f32 = PAGE_GAP;

#[cfg(test)]
mod tests {
    use super::*;

    fn blank() -> Worksheet {
        Worksheet::new("Authoring")
    }

    #[test]
    fn creates_regions_on_first_and_later_pages_with_ids() {
        let mut ws = blank();
        let math =
            create_region_at(&mut ws, RegionTool::Math, 0, Position { x: 72.0, y: 72.0 }).unwrap();
        assert_eq!(math, 0);
        assert!(matches!(ws.region(math).unwrap().kind, RegionKind::Math(_)));
        assert_eq!(ws.region_page(math), Some(0));

        let page_one = add_page(&mut ws).unwrap();
        let text = create_region_at(
            &mut ws,
            RegionTool::Text,
            page_one,
            Position { x: 20.0, y: 30.0 },
        )
        .unwrap();
        assert_eq!(text, 1);
        assert_eq!(ws.region_page(text), Some(1));
        assert_eq!(ws.region(text).unwrap().pos, Position { x: 20.0, y: 30.0 });
        assert_eq!(
            create_region_at(&mut ws, RegionTool::Text, 9, Position::default()),
            None
        );
        assert_eq!(
            clamp_position_to_page(
                &ws,
                0,
                Position { x: 9999.0, y: -5.0 },
                DisplaySize {
                    width: 100.0,
                    height: 50.0
                }
            ),
            Position { x: 512.0, y: 0.0 }
        );
    }

    #[test]
    fn duplicate_delete_and_size_preserve_ids_and_metadata() {
        let mut ws = blank();
        let id =
            create_region_at(&mut ws, RegionTool::Text, 0, Position { x: 40.0, y: 60.0 }).unwrap();
        assert!(
            ws.replace_region_kind(id, RegionKind::Text("hello".into()))
                .is_some()
        );
        assert!(resize_region_by(
            &mut ws,
            id,
            DisplaySize {
                width: 80.0,
                height: 40.0
            },
            20.0,
            10.0
        ));
        let size = ws.region_size(id).unwrap();

        let copy = duplicate_region(&mut ws, id).unwrap();
        assert_eq!(copy, id + 1);
        assert_eq!(ws.region(copy).unwrap().pos, Position { x: 56.0, y: 76.0 });
        assert_eq!(ws.region(copy).unwrap().kind, ws.region(id).unwrap().kind);
        assert_eq!(ws.region_size(copy), Some(size));
        assert_eq!(delete_region(&mut ws, id).unwrap().id, id);
        assert!(ws.region(id).is_none());
        assert!(ws.region_size(id).is_none());
        let next = create_region_at(&mut ws, RegionTool::Text, 0, Position::default()).unwrap();
        assert_eq!(next, copy + 1);
        let ids: std::collections::BTreeSet<u64> = ws.regions().iter().map(|r| r.id).collect();
        assert_eq!(ids.len(), ws.regions().len());
    }

    #[test]
    fn arrow_move_crosses_pages_at_edges_and_clamps_on_ends() {
        let mut ws = blank();
        let first_page_height = ws.pages[0].height;
        let page_one = add_page(&mut ws).unwrap();
        let id =
            create_region_at(&mut ws, RegionTool::Text, 0, Position { x: 20.0, y: 10.0 }).unwrap();
        let bounds = DisplaySize {
            width: 100.0,
            height: 40.0,
        };

        // Moving up on the first page clamps at y=0.
        assert!(move_region_by_paged(&mut ws, id, 0.0, -30.0, bounds));
        assert_eq!(ws.region(id).unwrap().pos, Position { x: 20.0, y: 0.0 });
        assert_eq!(ws.region_page(id), Some(0));

        // Moving up from page 1 crosses to the previous page's bottom.
        assert!(ws.set_region_page(id, page_one));
        assert!(ws.set_region_position(id, Position { x: 30.0, y: 5.0 }));
        assert!(move_region_by_paged(&mut ws, id, 0.0, -10.0, bounds));
        assert_eq!(ws.region_page(id), Some(0));
        assert_eq!(
            ws.region(id).unwrap().pos,
            Position {
                x: 30.0,
                y: first_page_height - 40.0
            }
        );

        // Moving down past the bottom of page 0 crosses to page 1 top.
        assert!(ws.set_region_position(
            id,
            Position {
                x: 30.0,
                y: first_page_height - 40.0
            }
        ));
        assert!(move_region_by_paged(&mut ws, id, 10.0, 10.0, bounds));
        assert_eq!(ws.region_page(id), Some(1));
        assert_eq!(ws.region(id).unwrap().pos, Position { x: 40.0, y: 0.0 });

        // On the last page moving down clamps to its bottom edge.
        let last_height = ws.pages[1].height;
        assert!(move_region_by_paged(&mut ws, id, 0.0, 10_000.0, bounds));
        assert_eq!(ws.region_page(id), Some(1));
        assert_eq!(
            ws.region(id).unwrap().pos,
            Position {
                x: 40.0,
                y: last_height - 40.0
            }
        );
    }

    #[test]
    fn doc_point_move_maps_across_page_gap_and_is_bounded() {
        let mut ws = blank();
        let page_one = add_page(&mut ws).unwrap();
        let id =
            create_region_at(&mut ws, RegionTool::Text, 0, Position { x: 10.0, y: 10.0 }).unwrap();
        let bounds = DisplaySize {
            width: 80.0,
            height: 30.0,
        };
        let layouts = crate::domain::page_layouts(&ws.pages);
        let target_doc = Point {
            x: layouts[page_one].origin.x + 50.0,
            y: layouts[page_one].origin.y + 60.0,
        };
        assert!(move_region_to_doc_point(&mut ws, id, target_doc, bounds));
        assert_eq!(ws.region_page(id), Some(page_one));
        assert_eq!(ws.region(id).unwrap().pos, Position { x: 50.0, y: 60.0 });

        // Pointer over the gap snaps to the nearest page and clamps.
        let gap_y = ws.pages[0].height + PAGE_GAP / 2.0;
        assert!(move_region_to_doc_point(
            &mut ws,
            id,
            Point {
                x: 5000.0,
                y: gap_y
            },
            bounds
        ));
        let page = ws.region_page(id).unwrap();
        let region = ws.region(id).unwrap();
        assert!(page == 0 || page == 1);
        assert!(region.pos.x <= ws.pages[page].width - bounds.width);
        assert!(region.pos.y >= 0.0);
    }

    #[test]
    fn moved_regions_may_overhang_the_right_page_edge() {
        let mut ws = blank();
        let id = create_region_at(&mut ws, RegionTool::Text, 0, Position::default()).unwrap();
        let bounds = DisplaySize {
            width: 368.0,
            height: 40.0,
        };
        let limit = ws.pages[0].width - MIN_ON_PAGE_WIDTH;
        assert!(move_region_to_doc_point(
            &mut ws,
            id,
            Point { x: 456.0, y: 0.0 },
            bounds
        ));
        assert_eq!(ws.region(id).unwrap().pos.x, 456.0);
        assert!(move_region_by_paged(&mut ws, id, 5000.0, 0.0, bounds));
        assert_eq!(ws.region(id).unwrap().pos.x, limit);
        assert!(move_region_by_paged(&mut ws, id, -5000.0, 0.0, bounds));
        assert_eq!(ws.region(id).unwrap().pos.x, 0.0);
    }

    #[test]
    fn pages_add_remove_relocate_regions_and_keep_one_page() {
        let mut ws = blank();
        let page_one = add_page(&mut ws).unwrap();
        let id =
            create_region_at(&mut ws, RegionTool::Text, page_one, Position::default()).unwrap();
        assert!(remove_page(&mut ws, 0));
        assert_eq!(ws.pages.len(), 1);
        assert_eq!(ws.region_page(id), Some(0));
        assert!(!remove_page(&mut ws, 0));
    }
}
