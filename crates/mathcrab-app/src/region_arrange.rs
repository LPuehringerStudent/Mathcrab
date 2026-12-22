//! Pure multi-region selection arrangement: align edges and separate
//! overlapping regions horizontally or vertically.
//!
//! Region positions are page-local points. Align/separate only mutate
//! top-level regions on the same page and never produce non-finite
//! coordinates. Region sizes come from an explicit bounds map measured by the
//! display model (`DisplaySize`) so alignment of right/bottom edges matches
//! the visible region boxes.

use std::collections::BTreeMap;

use mathcrab_document::{Position, RegionKind, Worksheet};

use crate::document_regions::{
    MIN_IMAGE_SIZE_PT, PAGE_BREAK_HEIGHT_PT, TABLE_HEADER_HEIGHT_PT, TABLE_UNIT_HEIGHT_PT,
    solve_block_size, table_size,
};
use crate::domain::Size as DisplaySize;

/// Gap inserted between regions when separating overlaps, in points.
pub const SEPARATION_GAP_PT: f32 = 8.0;

/// Alignment edge for [`align_regions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlignmentEdge {
    /// Align left edges to the leftmost selected region.
    Left,
    /// Align right edges to the rightmost selected region.
    Right,
    /// Align top edges to the topmost selected region.
    Top,
    /// Align bottom edges to the bottommost selected region.
    Bottom,
}

impl AlignmentEdge {
    /// All alignment edges in ribbon order.
    pub const ALL: &'static [Self] = &[Self::Left, Self::Right, Self::Top, Self::Bottom];

    /// Ribbon button label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Left => "Align Left",
            Self::Right => "Align Right",
            Self::Top => "Align Top",
            Self::Bottom => "Align Bottom",
        }
    }
}

/// Separation axis for [`separate_regions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeparationAxis {
    /// Push overlapping regions apart horizontally (left to right).
    Horizontal,
    /// Push overlapping regions apart vertically (top to bottom).
    Vertical,
}

impl SeparationAxis {
    /// Both separation axes in ribbon order.
    pub const ALL: &'static [Self] = &[Self::Horizontal, Self::Vertical];

    /// Ribbon button label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Horizontal => "Separate Horizontally",
            Self::Vertical => "Separate Vertically",
        }
    }
}

/// Result of a region arrangement operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArrangeReport {
    /// Number of regions that were selected/valid and considered.
    pub selected: usize,
    /// Number of regions whose position changed.
    pub moved: usize,
}

impl ArrangeReport {
    /// True when at least one region moved.
    pub const fn changed(self) -> bool {
        self.moved > 0
    }
}

/// Measure default bounds for every top-level region using the pure layout
/// model (used by tests and fallback paths where display bounds are absent).
pub fn default_bounds_map(worksheet: &Worksheet) -> BTreeMap<u64, DisplaySize> {
    let mut bounds = BTreeMap::new();
    for region in worksheet.regions() {
        let size = match &region.kind {
            RegionKind::Image(content) => worksheet
                .region_size(region.id)
                .map(|size| DisplaySize {
                    width: size.width.max(MIN_IMAGE_SIZE_PT),
                    height: size.height.max(MIN_IMAGE_SIZE_PT),
                })
                .unwrap_or(DisplaySize {
                    width: content.display_width.max(MIN_IMAGE_SIZE_PT),
                    height: content.display_height.max(MIN_IMAGE_SIZE_PT),
                }),
            RegionKind::Table(table) => worksheet
                .region_size(region.id)
                .map(|size| DisplaySize {
                    width: size.width.max(40.0),
                    height: size
                        .height
                        .max(TABLE_HEADER_HEIGHT_PT + TABLE_UNIT_HEIGHT_PT),
                })
                .unwrap_or_else(|| table_size(table)),
            RegionKind::PageBreak => DisplaySize {
                width: 40.0,
                height: PAGE_BREAK_HEIGHT_PT,
            },
            RegionKind::SolveBlock(block) => solve_block_size(block, &BTreeMap::new()),
            RegionKind::Include(_) => DisplaySize {
                width: 380.0,
                height: 38.0,
            },
            RegionKind::Control(control) => {
                let (width, height) = crate::controls::control_size(control);
                worksheet
                    .region_size(region.id)
                    .map(|size| DisplaySize {
                        width: size.width.max(40.0),
                        height: size.height.max(20.0),
                    })
                    .unwrap_or(DisplaySize { width, height })
            }
            RegionKind::Area(_) => DisplaySize {
                width: 468.0,
                height: 72.0,
            },
            RegionKind::Math(_) => DisplaySize {
                width: 120.0,
                height: 24.0,
            },
            RegionKind::Text(_) | RegionKind::RichText(_) => DisplaySize {
                width: 160.0,
                height: 24.0,
            },
            RegionKind::Plot(plot) => {
                let (width, height) = crate::plot_ui::default_plot_size(plot.plot.kind);
                DisplaySize { width, height }
            }
        };
        bounds.insert(region.id, size);
    }
    bounds
}

struct RectBox {
    id: u64,
    page: usize,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl RectBox {
    fn right(&self) -> f32 {
        self.x + self.width
    }

    fn bottom(&self) -> f32 {
        self.y + self.height
    }

    fn overlaps_y(&self, other: &Self) -> bool {
        self.y < other.bottom() && self.bottom() > other.y
    }

    fn overlaps_x(&self, other: &Self) -> bool {
        self.x < other.right() && self.right() > other.x
    }
}

fn selected_boxes(
    worksheet: &Worksheet,
    ids: &[u64],
    bounds: &BTreeMap<u64, DisplaySize>,
) -> Vec<RectBox> {
    let mut seen = std::collections::BTreeSet::new();
    let mut boxes = Vec::new();
    for &id in ids {
        if !seen.insert(id) {
            continue;
        }
        let Some(region) = worksheet.region(id) else {
            continue;
        };
        let size = bounds.get(&id).copied().unwrap_or(DisplaySize {
            width: 100.0,
            height: 24.0,
        });
        if !size.width.is_finite() || !size.height.is_finite() {
            continue;
        }
        boxes.push(RectBox {
            id,
            page: worksheet.region_page(id).unwrap_or(0),
            x: region.pos.x,
            y: region.pos.y,
            width: size.width.max(0.0),
            height: size.height.max(0.0),
        });
    }
    boxes
}

/// Align selected regions to one edge, per page.
pub fn align_regions(
    worksheet: &mut Worksheet,
    ids: &[u64],
    edge: AlignmentEdge,
    bounds: &BTreeMap<u64, DisplaySize>,
) -> ArrangeReport {
    let boxes = selected_boxes(worksheet, ids, bounds);
    let mut report = ArrangeReport {
        selected: boxes.len(),
        moved: 0,
    };
    let mut pages: BTreeMap<usize, Vec<RectBox>> = BTreeMap::new();
    for b in boxes {
        pages.entry(b.page).or_default().push(b);
    }
    for (_, group) in pages {
        if group.len() < 2 {
            continue;
        }
        let target = match edge {
            AlignmentEdge::Left => group.iter().map(|b| b.x).fold(f32::INFINITY, f32::min),
            AlignmentEdge::Right => group
                .iter()
                .map(|b| b.right())
                .fold(f32::NEG_INFINITY, f32::max),
            AlignmentEdge::Top => group.iter().map(|b| b.y).fold(f32::INFINITY, f32::min),
            AlignmentEdge::Bottom => group
                .iter()
                .map(|b| b.bottom())
                .fold(f32::NEG_INFINITY, f32::max),
        };
        for b in group {
            let new_pos = match edge {
                AlignmentEdge::Left => Position { x: target, y: b.y },
                AlignmentEdge::Right => Position {
                    x: target - b.width,
                    y: b.y,
                },
                AlignmentEdge::Top => Position { x: b.x, y: target },
                AlignmentEdge::Bottom => Position {
                    x: b.x,
                    y: target - b.height,
                },
            };
            if let Some(region) = worksheet.region(b.id)
                && region.pos != new_pos
                && worksheet.set_region_position(b.id, new_pos)
            {
                report.moved += 1;
            }
        }
    }
    report
}

/// Separate overlapping selected regions along one axis, per page.
pub fn separate_regions(
    worksheet: &mut Worksheet,
    ids: &[u64],
    axis: SeparationAxis,
    gap: f32,
    bounds: &BTreeMap<u64, DisplaySize>,
) -> ArrangeReport {
    let gap = if gap.is_finite() {
        gap.max(0.0)
    } else {
        SEPARATION_GAP_PT
    };
    let boxes = selected_boxes(worksheet, ids, bounds);
    let mut report = ArrangeReport {
        selected: boxes.len(),
        moved: 0,
    };
    let mut pages: BTreeMap<usize, Vec<RectBox>> = BTreeMap::new();
    for b in boxes {
        pages.entry(b.page).or_default().push(b);
    }
    for (_, mut group) in pages {
        if group.len() < 2 {
            continue;
        }
        match axis {
            SeparationAxis::Horizontal => {
                group.sort_by(|a, b| {
                    a.x.total_cmp(&b.x)
                        .then(a.y.total_cmp(&b.y))
                        .then(a.id.cmp(&b.id))
                });
                let mut placed: Vec<RectBox> = Vec::with_capacity(group.len());
                for mut current in group {
                    loop {
                        let mut moved = false;
                        for prev in &placed {
                            if current.overlaps_y(prev)
                                && current.x < prev.right() + gap
                                && current.right() > prev.x - gap
                            {
                                current.x = prev.right() + gap;
                                moved = true;
                            }
                        }
                        if !moved {
                            break;
                        }
                    }
                    placed.push(current);
                }
                for b in placed {
                    if apply_position(worksheet, &b) {
                        report.moved += 1;
                    }
                }
            }
            SeparationAxis::Vertical => {
                group.sort_by(|a, b| {
                    a.y.total_cmp(&b.y)
                        .then(a.x.total_cmp(&b.x))
                        .then(a.id.cmp(&b.id))
                });
                let mut placed: Vec<RectBox> = Vec::with_capacity(group.len());
                for mut current in group {
                    loop {
                        let mut moved = false;
                        for prev in &placed {
                            if current.overlaps_x(prev)
                                && current.y < prev.bottom() + gap
                                && current.bottom() > prev.y - gap
                            {
                                current.y = prev.bottom() + gap;
                                moved = true;
                            }
                        }
                        if !moved {
                            break;
                        }
                    }
                    placed.push(current);
                }
                for b in placed {
                    if apply_position(worksheet, &b) {
                        report.moved += 1;
                    }
                }
            }
        }
    }
    report
}

fn apply_position(worksheet: &mut Worksheet, b: &RectBox) -> bool {
    let new_pos = Position { x: b.x, y: b.y };
    if let Some(region) = worksheet.region(b.id)
        && region.pos != new_pos
        && worksheet.set_region_position(b.id, new_pos)
    {
        return true;
    }
    false
}

/// Borrowed view of already measured bounds for callers that keep sizes in a
/// map of separate width/height tuples.
pub fn bounds_from_tuples(
    bounds: impl IntoIterator<Item = (u64, (f32, f32))>,
) -> BTreeMap<u64, DisplaySize> {
    bounds
        .into_iter()
        .map(|(id, (width, height))| (id, DisplaySize { width, height }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{Expr, Statement};

    fn text_sheet() -> (Worksheet, Vec<u64>) {
        let mut ws = Worksheet::new("arrange");
        let ids = vec![
            ws.add(Position { x: 40.0, y: 80.0 }, RegionKind::Text("a".into())),
            ws.add(Position { x: 10.0, y: 120.0 }, RegionKind::Text("b".into())),
            ws.add(Position { x: 90.0, y: 60.0 }, RegionKind::Text("c".into())),
        ];
        (ws, ids)
    }

    #[test]
    fn aligns_all_edges_within_page() {
        let (mut ws, ids) = text_sheet();
        let bounds = bounds_from_tuples([
            (ids[0], (80.0, 20.0)),
            (ids[1], (100.0, 30.0)),
            (ids[2], (60.0, 40.0)),
        ]);
        let report = align_regions(&mut ws, &ids, AlignmentEdge::Left, &bounds);
        assert_eq!(
            report,
            ArrangeReport {
                selected: 3,
                moved: 2
            }
        );
        assert!(ids.iter().all(|id| ws.region(*id).unwrap().pos.x == 10.0));

        align_regions(&mut ws, &ids, AlignmentEdge::Top, &bounds);
        assert!(ids.iter().all(|id| ws.region(*id).unwrap().pos.y == 60.0));

        align_regions(&mut ws, &ids, AlignmentEdge::Right, &bounds);
        for (id, width) in [(ids[0], 80.0), (ids[1], 100.0), (ids[2], 60.0)] {
            let pos = ws.region(id).unwrap().pos;
            assert!((pos.x + width - 110.0).abs() < 1e-4);
        }

        align_regions(&mut ws, &ids, AlignmentEdge::Bottom, &bounds);
        for (id, height) in [(ids[0], 20.0), (ids[1], 30.0), (ids[2], 40.0)] {
            let pos = ws.region(id).unwrap().pos;
            assert!((pos.y + height - 100.0).abs() < 1e-4);
        }
        assert_eq!(
            align_regions(&mut ws, &ids, AlignmentEdge::Bottom, &bounds),
            ArrangeReport {
                selected: 3,
                moved: 0
            }
        );
    }

    #[test]
    fn horizontal_and_vertical_separation_remove_overlaps() {
        let mut ws = Worksheet::new("overlap");
        let a = ws.add(Position { x: 40.0, y: 40.0 }, RegionKind::Text("a".into()));
        let b = ws.add(Position { x: 50.0, y: 50.0 }, RegionKind::Text("b".into()));
        let c = ws.add(Position { x: 45.0, y: 45.0 }, RegionKind::Text("c".into()));
        let bounds = bounds_from_tuples([(a, (80.0, 30.0)), (b, (80.0, 30.0)), (c, (80.0, 30.0))]);
        let report = separate_regions(
            &mut ws,
            &[a, b, c],
            SeparationAxis::Horizontal,
            8.0,
            &bounds,
        );
        assert!(report.moved >= 2);
        let rects: Vec<(f32, f32)> = [a, b, c]
            .iter()
            .map(|id| {
                let pos = ws.region(*id).unwrap().pos;
                (pos.x, pos.x + 80.0)
            })
            .collect();
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let (ax0, ax1) = rects[i];
                let (bx0, bx1) = rects[j];
                assert!(
                    ax1 + 8.0 <= bx0 + 1e-3 || bx1 + 8.0 <= ax0 + 1e-3,
                    "rects overlap: {rects:?}"
                );
            }
        }

        let mut ws = Worksheet::new("vertical");
        let a = ws.add(Position { x: 40.0, y: 40.0 }, RegionKind::Text("a".into()));
        let b = ws.add(Position { x: 45.0, y: 45.0 }, RegionKind::Text("b".into()));
        let bounds = bounds_from_tuples([(a, (80.0, 30.0)), (b, (80.0, 30.0))]);
        let report = separate_regions(&mut ws, &[a, b], SeparationAxis::Vertical, 8.0, &bounds);
        assert_eq!(report.moved, 1);
        let pos_a = ws.region(a).unwrap().pos;
        let pos_b = ws.region(b).unwrap().pos;
        assert!(pos_b.y >= pos_a.y + 30.0 + 8.0 - 1e-3);
    }

    #[test]
    fn pages_are_aligned_independently_and_unknown_ids_ignored() {
        let mut ws = Worksheet::new("pages");
        ws.add_page(mathcrab_document::Page::default());
        let a = ws.add(Position { x: 20.0, y: 20.0 }, RegionKind::Text("a".into()));
        let b = ws.add(Position { x: 100.0, y: 40.0 }, RegionKind::Text("b".into()));
        ws.set_region_page(b, 1);
        let bounds = bounds_from_tuples([(a, (60.0, 20.0)), (b, (60.0, 20.0))]);
        let report = align_regions(&mut ws, &[a, b, 999], AlignmentEdge::Left, &bounds);
        assert_eq!(report.selected, 2);
        assert_eq!(report.moved, 0);
        assert_eq!(ws.region(a).unwrap().pos.x, 20.0);
        assert_eq!(ws.region(b).unwrap().pos.x, 100.0);
    }

    #[test]
    fn default_bounds_cover_common_region_kinds() {
        let mut ws = Worksheet::new("bounds");
        ws.add(
            Position::default(),
            RegionKind::Math(Statement::Evaluate(Expr::Number(1.0))),
        );
        let bounds = default_bounds_map(&ws);
        let size = bounds.values().next().unwrap();
        assert!(size.width > 0.0 && size.height > 0.0);
    }
}
