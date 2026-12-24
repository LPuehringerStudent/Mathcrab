//! Keeping blocks between the page margins.
//!
//! Only headers and footers belong in the margins. Mathcad lets blocks hang
//! over them and cuts them off in print; here a block always ends up inside
//! the writing area:
//!
//! - [`keep_inside`] moves a block that would reach into a margin back in.
//! - A block that is too large on its own is made smaller first: text wraps
//!   earlier, math gets a smaller font, plots and images shrink. [`Room`] says
//!   how much space there is.
//! - [`fitted_margins`] is for files that were never checked. It makes their
//!   margins smaller instead, so that blocks keep their places.
//! - [`center_content`] makes the side margins of such a file equal.
//!
//! Everything here is pure geometry in page-local points.

use std::collections::BTreeMap;

use mathcrab_document::{Page, PageMargins, Position, Region, RegionKind, Worksheet};

use crate::document_regions::{
    AREA_CHILD_INDENT_PT, AREA_HEADER_HEIGHT_PT, DocumentLayout, SOLVE_BLOCK_BAND_PADDING_PT,
    SOLVE_BLOCK_LABEL_WIDTH_PT,
};
use crate::domain::{REGION_PADDING, Size};
use crate::page_grid::standard_cell_pt;
use crate::page_setup::{MAX_MARGIN_PT, Margins};
use crate::render_bridge::Rect;

/// Overhang that is only the padding of a block and rounding, not content.
const SLACK_PT: f32 = 2.0 * REGION_PADDING + 2.0;
/// Narrowest an area gets when it starts far to the right.
const MIN_AREA_WIDTH_PT: f32 = 120.0;
/// Text at the end of a row moves to the left before its lines get shorter.
const MIN_WRAP_WIDTH_PT: f32 = 120.0;
/// Space between a block and the one it is pushed towards.
const NEIGHBOUR_GAP_PT: f32 = 4.0;
/// Math is not made smaller than this for the sake of a block beside it.
const MIN_SCALE_BESIDE_OTHERS: f32 = 0.6;

/// Where blocks of `page` may be: between the margins of the worksheet, or on
/// the whole page while it has none of its own.
pub fn writing_area(worksheet: &Worksheet, page: usize) -> Rect {
    let geometry = worksheet.pages.get(page).copied().unwrap_or_default();
    match worksheet.page_margins {
        Some(_) => Margins::of_worksheet(worksheet, Margins::default()).writing_area(geometry),
        None => Rect::new(0.0, 0.0, geometry.width, geometry.height),
    }
}

/// `position` moved as little as possible so that a block of `size` stays in
/// `area`. A block that is larger than the area starts at its corner.
pub fn position_inside(area: Rect, position: Position, size: Size) -> Position {
    let axis = |value: f32, start: f32, end: f32, length: f32| {
        let value = if value.is_finite() { value } else { start };
        let length = if length.is_finite() {
            length.max(0.0)
        } else {
            0.0
        };
        value.min(end - length).max(start)
    };
    Position {
        x: axis(position.x, area.x, area.right(), size.width),
        y: axis(position.y, area.y, area.bottom(), size.height),
    }
}

/// `size` made smaller to fit into `room`, keeping its proportions.
pub fn scaled_into(size: Size, room: Size) -> Size {
    let scale = (room.width / size.width.max(1.0))
        .min(room.height / size.height.max(1.0))
        .min(1.0);
    Size {
        width: size.width * scale,
        height: size.height * scale,
    }
}

/// Space for one block, including its padding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    /// Largest size of the block.
    pub size: Size,
    /// Factor for the font of math.
    pub scale: f32,
}

impl Room {
    /// Room without any limit.
    pub const UNLIMITED: Self = Self {
        size: Size {
            width: f32::INFINITY,
            height: f32::INFINITY,
        },
        scale: 1.0,
    };

    /// Whether a block of this size has to be made smaller.
    pub fn is_exceeded_by(&self, size: Size) -> bool {
        size.width > self.size.width + 0.01 || size.height > self.size.height + 0.01
    }

    /// `width` limited to what fits between the padding of the block.
    pub fn limit_width(&self, width: f32) -> f32 {
        width.min(self.size.width - 2.0 * REGION_PADDING).max(1.0)
    }

    /// `height` limited to what fits between the padding of the block.
    pub fn limit_height(&self, height: f32) -> f32 {
        height.min(self.size.height - 2.0 * REGION_PADDING).max(1.0)
    }

    /// The same room with math as much smaller as `size` is too large.
    #[must_use]
    pub fn shrunk_for(mut self, size: Size) -> Self {
        let inner = |length: f32| (length - 2.0 * REGION_PADDING).max(1.0);
        let ratio = (inner(self.size.width) / inner(size.width))
            .min(inner(self.size.height) / inner(size.height))
            .min(1.0);
        self.scale *= ratio * 0.998;
        self
    }
}

/// Room for every block, given the sizes blocks would have without a limit.
///
/// A block that is too wide for the place where it stands is moved to the left
/// by [`keep_inside`]. It must not cover the block beside it there, so math
/// gets a smaller font instead if that is enough.
pub fn rooms(
    worksheet: &Worksheet,
    wanted: &DocumentLayout,
    margins: Margins,
) -> BTreeMap<u64, Room> {
    let mut rooms = BTreeMap::new();
    for region in worksheet.regions() {
        let Some(own) = wanted.placement(region.id) else {
            continue;
        };
        let page = worksheet.pages.get(own.page).copied().unwrap_or_default();
        let area = margins.writing_area(page);
        let mut room = Size {
            width: area.width,
            height: area.height,
        };
        let right_of = |x: f32| area.right() - x.max(area.x);
        match &region.kind {
            RegionKind::Text(_) | RegionKind::RichText(_)
                if worksheet
                    .region_size(region.id)
                    .is_none_or(|size| size.width <= 0.0) =>
            {
                // Text without a width of its own wraps at the margin.
                room.width = right_of(own.pos.x).max(MIN_WRAP_WIDTH_PT).min(area.width);
            }
            RegionKind::Text(_) | RegionKind::RichText(_)
                if own.pos.x + own.bounds.width - area.right() <= SLACK_PT =>
            {
                // As wide as the page in Mathcad, which counts no padding.
                room.width = right_of(own.pos.x);
            }
            RegionKind::Math(_) if own.pos.x + own.bounds.width > area.right() => {
                let beside = (wanted.placements.values())
                    .filter(|other| {
                        other.id != own.id
                            && other.parent.is_none()
                            && other.page == own.page
                            && other.pos.x < own.pos.x
                            && other.pos.y < own.pos.y + own.bounds.height
                            && own.pos.y < other.pos.y + other.bounds.height
                    })
                    .map(|other| other.pos.x + other.bounds.width + NEIGHBOUR_GAP_PT)
                    .fold(area.x, f32::max)
                    .min(own.pos.x.max(area.x));
                let width = right_of(beside);
                if width >= own.bounds.width * MIN_SCALE_BESIDE_OTHERS {
                    room.width = width;
                }
            }
            _ => {}
        }
        add_rooms(region, room, wanted, area.right(), &mut rooms);
    }
    rooms
}

/// Width of an area that starts at `x`, in a space of `room` that ends at
/// `right`.
pub fn area_width(x: f32, right: f32, room: f32) -> f32 {
    (right - x).max(MIN_AREA_WIDTH_PT).min(room)
}

fn add_rooms(
    region: &Region,
    room: Size,
    wanted: &DocumentLayout,
    right: f32,
    rooms: &mut BTreeMap<u64, Room>,
) {
    let entry = Room {
        size: room,
        scale: 1.0,
    };
    rooms.insert(region.id, entry);
    match &region.kind {
        RegionKind::Area(area) => {
            let inside = Size {
                width: area_width(
                    wanted.placement(region.id).map_or(0.0, |own| own.pos.x),
                    right,
                    room.width,
                ) - AREA_CHILD_INDENT_PT,
                height: room.height - AREA_HEADER_HEIGHT_PT,
            };
            for child in &area.children {
                add_rooms(child, inside, wanted, right, rooms);
            }
        }
        RegionKind::SolveBlock(block) => {
            let inside = Size {
                width: room.width
                    - SOLVE_BLOCK_LABEL_WIDTH_PT
                    - 2.0 * SOLVE_BLOCK_BAND_PADDING_PT
                    - 12.0,
                height: room.height,
            };
            for child in &block.children {
                add_rooms(&child.region, inside, wanted, right, rooms);
            }
        }
        _ => {}
    }
}

/// Move everything in `layout` that reaches into a margin back between them.
pub fn keep_inside(worksheet: &Worksheet, layout: &mut DocumentLayout, margins: Margins) {
    let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut top_level = Vec::new();
    for placement in layout.placements.values() {
        match placement.parent {
            Some(parent) => children.entry(parent).or_default().push(placement.id),
            None => top_level.push(placement.id),
        }
    }
    for id in top_level {
        let page = layout.placements[&id].page;
        let page = worksheet.pages.get(page).copied().unwrap_or_default();
        settle(layout, &children, id, margins.writing_area(page), true);
    }
}

/// Settle one block and what is in it into `area`. Blocks in a collapsible
/// area may only be moved sideways, as the area grows with them.
fn settle(
    layout: &mut DocumentLayout,
    children: &BTreeMap<u64, Vec<u64>>,
    id: u64,
    area: Rect,
    vertically: bool,
) {
    let Some(placement) = layout.placements.get_mut(&id) else {
        return;
    };
    let before = placement.pos;
    let is_area = layout.areas.contains_key(&id);
    let needed = Size {
        width: if is_area {
            MIN_AREA_WIDTH_PT.min(area.width)
        } else {
            placement.bounds.width
        },
        height: placement.bounds.height,
    };
    let mut after = position_inside(area, before, needed);
    if !vertically {
        after.y = before.y;
    }
    placement.pos = after;
    if is_area {
        placement.bounds.width = area.right() - after.x;
    }
    let shift = Position {
        x: after.x - before.x,
        y: after.y - before.y,
    };
    if shift != Position::default() {
        layout.moved_inside.insert(id, shift);
    }
    let bounds = placement.bounds;
    let inner = children.get(&id).map_or(&[][..], Vec::as_slice);
    if let Some(visual) = layout.areas.get_mut(&id) {
        visual.pos = after;
        visual.width = bounds.width;
        visual.header_rect.x += shift.x;
        visual.header_rect.y += shift.y;
        visual.header_rect.width = bounds.width;
        visual.chevron_rect.x += shift.x;
        visual.chevron_rect.y += shift.y;
        let body = Rect::new(after.x, after.y, bounds.width, bounds.height);
        for &child in inner {
            // What stands inside keeps its place on the page sideways.
            shift_block(layout, children, child, 0.0, shift.y);
            settle(layout, children, child, body, false);
        }
    } else {
        for &child in inner {
            shift_block(layout, children, child, shift.x, shift.y);
        }
    }
}

fn shift_block(
    layout: &mut DocumentLayout,
    children: &BTreeMap<u64, Vec<u64>>,
    id: u64,
    dx: f32,
    dy: f32,
) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    if let Some(placement) = layout.placements.get_mut(&id) {
        placement.pos.x += dx;
        placement.pos.y += dy;
    }
    if let Some(visual) = layout.areas.get_mut(&id) {
        for (x, y) in [
            (&mut visual.pos.x, &mut visual.pos.y),
            (&mut visual.header_rect.x, &mut visual.header_rect.y),
            (&mut visual.chevron_rect.x, &mut visual.chevron_rect.y),
        ] {
            *x += dx;
            *y += dy;
        }
    }
    for &child in children.get(&id).map_or(&[][..], Vec::as_slice) {
        shift_block(layout, children, child, dx, dy);
    }
}

/// `margins` made smaller where blocks reach into them, so that every block
/// can stay where it is. `wanted` is the layout before [`keep_inside`].
///
/// A margin shrinks by whole grid squares, which keeps blocks on the grid.
/// The left and right margins are always equal; top and bottom are fitted
/// separately. A block that hangs over the edge of the page has to move anyway
/// and does not count on that side.
pub fn fitted_margins(worksheet: &Worksheet, wanted: &DocumentLayout, margins: Margins) -> Margins {
    if wanted.placements.is_empty() {
        let page = worksheet.pages.first().copied().unwrap_or_default();
        let sides = margins.left.min(margins.right);
        let equal = Margins {
            left: sides,
            right: sides,
            ..margins
        };
        return equal.fitted_to_grid(page);
    }
    let mut over = Margins::default();
    // Space between the last block and the bottom edge of the page.
    let mut free = f32::INFINITY;
    for placement in wanted.placements.values() {
        if placement.hidden {
            continue;
        }
        let Some(&page) = worksheet.pages.get(placement.page) else {
            continue;
        };
        let area = margins.writing_area(page);
        let start = placement.pos;
        let end = Position {
            x: start.x + placement.bounds.width,
            y: start.y + placement.bounds.height,
        };
        let is_area = wanted.areas.contains_key(&placement.id);
        free = free.min(page.height - end.y);
        let reach = |side: &mut f32, distance: f32, on_page: bool| {
            if on_page && distance > SLACK_PT {
                *side = side.max(distance);
            }
        };
        reach(&mut over.top, area.y - start.y, start.y >= 0.0);
        if !is_area {
            // Areas fill the width by themselves.
            reach(&mut over.left, area.x - start.x, start.x >= 0.0);
            reach(
                &mut over.right,
                end.x - area.right(),
                end.x <= page.width + SLACK_PT,
            );
        }
        reach(
            &mut over.bottom,
            end.y - area.bottom(),
            end.y <= page.height + SLACK_PT,
        );
    }
    let page: Page = worksheet.pages.first().copied().unwrap_or_default();
    let cell = standard_cell_pt(page);
    let side = |margin: f32, over: f32| {
        if over <= 0.0 {
            return margin;
        }
        let squares = margin - (over / cell - 0.01).ceil() * cell;
        if squares >= 0.0 {
            squares
        } else {
            (margin - over).max(0.0)
        }
    };
    let margins = margins.sanitized_for(page.width, page.height);
    // The side margins are always equal, so the narrower one counts for both.
    // Top and bottom follow only what stands there.
    let sides = side(margins.left, over.left).min(side(margins.right, over.right));
    let sides = equal_sides(page.width, sides, cell);
    let mut fitted = Margins {
        top: side(margins.top, over.top),
        right: sides,
        bottom: side(margins.bottom, over.bottom),
        left: sides,
    };
    // The part of a square that is left over is not drawn as a square, so it
    // goes to the bottom margin when nothing stands there.
    let cells = (page.height - fitted.top - fitted.bottom) / cell;
    let rest = (cells - (cells + 0.01).floor()).max(0.0) * cell;
    let bottom = fitted.bottom + rest;
    if rest > 0.01 && bottom <= free + SLACK_PT && bottom <= MAX_MARGIN_PT {
        fitted.bottom = bottom;
    }
    fitted
}

/// Give a worksheet that was just opened equal side margins with whole squares
/// between them. Its content moves along by less than a square, so blocks that
/// were on the lines of the grid still are. Without blocks nothing is done.
pub fn center_content(worksheet: &mut Worksheet, fallback: Margins) {
    if worksheet.margins_fitted || worksheet.regions().is_empty() {
        return;
    }
    let page: Page = worksheet.pages.first().copied().unwrap_or_default();
    let cell = standard_cell_pt(page);
    let own = Margins::of_worksheet(worksheet, fallback).sanitized_for(page.width, page.height);
    let sides = equal_sides(page.width, own.left.min(own.right), cell);
    worksheet.page_margins = Some(PageMargins {
        left: sides,
        top: own.top,
        right: sides,
        bottom: own.bottom,
    });
    // The shortest way from the old lines to the new ones.
    let squares = (sides - own.left) / cell;
    let shift = (squares - squares.round()) * cell;
    if shift.abs() < 0.01 {
        return;
    }
    let places: Vec<_> = worksheet.regions().iter().map(|r| (r.id, r.pos)).collect();
    for (id, pos) in places {
        // What hangs over the left edge of the page is put inside later.
        if pos.x >= 0.0 {
            let x = (pos.x + shift).max(0.0);
            worksheet.set_region_position(id, Position { x, ..pos });
        }
    }
}

/// The largest side margin up to `margin` that leaves whole squares between
/// two equal margins. Without room for that, `margin` itself.
fn equal_sides(width: f32, margin: f32, cell: f32) -> f32 {
    let cells = ((width - 2.0 * margin) / cell - 0.01).ceil();
    let fitted = (width - cells * cell) / 2.0;
    if fitted >= 0.0 && (fitted - margin).abs() > 0.01 {
        fitted
    } else {
        margin
    }
}
