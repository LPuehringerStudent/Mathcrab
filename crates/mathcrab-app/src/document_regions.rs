//! Pure Document-ribbon region models, layout and authoring operations.
//!
//! This module owns the toolkit-free logic for Mathcad's document regions:
//!
//! - **Collapsible areas** (`Area`): full-width bands that push or pull down
//!   regions below them while keeping children in evaluation order regardless
//!   of collapse state (`Ptc.Controls.CollapsibleArea`).
//! - **Image regions** (`ImageControl`),
//!   **input tables** (`SpecTableControl`), **solve-block containers**
//!   (`Ptc.Controls.SolveBlock`), and include placeholders.
//! - Pure layout computations used by the canvas painter and PDF exporter.
//! - Editing helpers for areas, images, tables and solve blocks.
//!
//! All coordinates are points; area child positions are relative to their
//! containing area's top-left corner, matching Mathcad's
//! `AreaItemLocationInWorksheetStrategy` offset rule.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use mathcrab_core::{BinOp, Expr, Statement, is_valid_identifier, lookup_unit_info};
use mathcrab_document::{
    Area, ControlRegion, ImageContent, ImageFormat, ImageSource, Position, Region, RegionKind,
    Size, SolveBlock, SolveBlockChild, SolveBlockRole, TableColumn, TableData, Worksheet,
};

use crate::controls::{control_accessible_label, control_definition};
use crate::domain::{PageLayout, Size as DisplaySize};
use crate::include_sheets::{self, IncludeStatus};
use crate::page_setup::Margins;
use crate::render_bridge::Rect;
use crate::solve_block_ui::{SolveBlockEvaluation, SolveBlockSections, collect_sections};
use crate::writing_area::{Room, area_width, scaled_into};

/// Header band height of a collapsible area in points.
pub const AREA_HEADER_HEIGHT_PT: f32 = 22.0;

/// Default expanded height of a newly inserted collapsible area in points
/// (Mathcad's major grid line height, 1 inch).
pub const AREA_DEFAULT_HEIGHT_PT: f32 = 72.0;

/// Horizontal indent used for newly inserted area children in points.
pub const AREA_CHILD_INDENT_PT: f32 = 16.0;

/// Padding below area content in points.
pub const AREA_CONTENT_PADDING_PT: f32 = 8.0;

/// Default display width for images in points.
pub const DEFAULT_IMAGE_SIZE_PT: f32 = 120.0;

/// Minimum image region dimension in points.
pub const MIN_IMAGE_SIZE_PT: f32 = 16.0;

/// Table header row height in points.
pub const TABLE_HEADER_HEIGHT_PT: f32 = 18.0;

/// Table units row height in points.
pub const TABLE_UNIT_HEIGHT_PT: f32 = 16.0;

/// Table data row height in points.
pub const TABLE_ROW_HEIGHT_PT: f32 = 18.0;

/// Table column width in points.
pub const TABLE_COLUMN_WIDTH_PT: f32 = 72.0;

/// Maximum input-table columns accepted by authoring operations.
pub const TABLE_MAX_COLUMNS: usize = 64;

/// Maximum input-table rows accepted by authoring operations.
pub const TABLE_MAX_ROWS: usize = 4096;

/// Solve-block section header height in points.
pub const SOLVE_BLOCK_SECTION_HEADER_PT: f32 = 18.0;

/// Solve-block inner padding in points.
pub const SOLVE_BLOCK_PADDING_PT: f32 = 10.0;

/// Minimum solve-block container width in points.
pub const SOLVE_BLOCK_MIN_WIDTH_PT: f32 = 300.0;

/// Height of one solve-block equation line in points.
pub const SOLVE_BLOCK_LINE_PT: f32 = 18.0;

/// Width of the vertical label gutter for solve-block bands in points.
pub const SOLVE_BLOCK_LABEL_WIDTH_PT: f32 = 24.0;

/// Inner padding of one solve-block band in points.
pub const SOLVE_BLOCK_BAND_PADDING_PT: f32 = 6.0;

/// Vertical gap between child regions inside one solve-block band in points.
pub const SOLVE_BLOCK_BAND_GAP_PT: f32 = 4.0;

/// Minimum height of the Guess Values and Constraints bands in points.
pub const SOLVE_BLOCK_BAND_MIN_HEIGHT_PT: f32 = 52.0;

/// Minimum height of the Solver band in points.
pub const SOLVE_BLOCK_SOLVER_MIN_HEIGHT_PT: f32 = 42.0;

/// Visual geometry of one solve-block band (`Guess Values`, `Constraints`,
/// `Solver`) in coordinates relative to the solve block's top-left corner.
#[derive(Debug, Clone, PartialEq)]
pub struct SolveBlockBandVisual {
    /// Band role.
    pub role: SolveBlockRole,
    /// Human-readable Prime 12 band label.
    pub label: &'static str,
    /// Full band rectangle in solve-block-local points.
    pub rect: Rect,
    /// Editable content rectangle in solve-block-local points.
    pub content_rect: Rect,
    /// Child region ids rendered inside this band.
    pub child_ids: Vec<u64>,
}

/// Visual layout of a solve-block container and its child regions.
#[derive(Debug, Clone, PartialEq)]
pub struct SolveBlockVisual {
    /// Solve block region id.
    pub id: u64,
    /// Three bands in reference order (Guess, Constraints, Solver).
    pub bands: Vec<SolveBlockBandVisual>,
    /// Width of the vertical label gutter in points.
    pub label_width: f32,
    /// Child region offsets and sizes relative to the block top-left corner.
    pub child_offsets: BTreeMap<u64, (Position, DisplaySize)>,
    /// Total bounding size in points.
    pub size: DisplaySize,
}

/// Visual placement of one top-level or nested region after container layout.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionPlacement {
    /// Stable region id.
    pub id: u64,
    /// Parent container id (`Area` or `SolveBlock`) when nested.
    pub parent: Option<u64>,
    /// Zero-based page index.
    pub page: usize,
    /// Visual page-local top-left position.
    pub pos: Position,
    /// Visual bounding size.
    pub bounds: DisplaySize,
    /// True when the region is hidden (collapsed area child, disabled subtree).
    pub hidden: bool,
    /// Nesting depth for indentation/styling.
    pub depth: usize,
}

/// Visual geometry of a collapsible area band and its clickable chevron.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaVisual {
    /// Area region id.
    pub id: u64,
    /// Zero-based page index.
    pub page: usize,
    /// Visual page-local band position.
    pub pos: Position,
    /// Band width in points.
    pub width: f32,
    /// Current visible band height (header only when collapsed).
    pub height: f32,
    /// Full expanded height in points.
    pub expanded_height: f32,
    /// Collapsed header height in points.
    pub collapsed_height: f32,
    /// Whether the area is collapsed.
    pub collapsed: bool,
    /// Whether the area border is visible.
    pub show_border: bool,
    /// Whether the area is locked.
    pub locked: bool,
    /// Header strip rectangle in page-local coordinates.
    pub header_rect: Rect,
    /// Clickable collapse/expand chevron rectangle in page-local coordinates.
    pub chevron_rect: Rect,
}

/// Complete pure document layout for one worksheet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DocumentLayout {
    /// Placement of every top-level and nested region by id.
    pub placements: BTreeMap<u64, RegionPlacement>,
    /// Visual metadata for each collapsible area.
    pub areas: BTreeMap<u64, AreaVisual>,
    /// Visual band geometry for each solve block by region id.
    pub solve_blocks: BTreeMap<u64, SolveBlockVisual>,
    /// Region ids disabled from calculation (including descendants).
    pub disabled: BTreeSet<u64>,
    /// Margins the blocks are kept between.
    pub margins: Margins,
    /// Blocks that would reach into a margin where they are stored, and how
    /// far they are drawn from there.
    pub moved_inside: BTreeMap<u64, Position>,
}

impl DocumentLayout {
    /// Placement for a region id, if present.
    pub fn placement(&self, id: u64) -> Option<&RegionPlacement> {
        self.placements.get(&id)
    }

    /// Visible placement for a region id, if present and not hidden.
    pub fn visible_placement(&self, id: u64) -> Option<&RegionPlacement> {
        self.placements
            .get(&id)
            .filter(|placement| !placement.hidden)
    }

    /// Visual geometry of an area band, if present.
    pub fn area(&self, id: u64) -> Option<&AreaVisual> {
        self.areas.get(&id)
    }

    /// Area id whose chevron contains a page-local page point.
    pub fn area_chevron_at(&self, page: usize, point: Position) -> Option<u64> {
        self.areas
            .values()
            .find(|area| {
                area.page == page
                    && area.chevron_rect.contains(crate::render_bridge::Point {
                        x: point.x,
                        y: point.y,
                    })
            })
            .map(|area| area.id)
    }

    /// Area id whose header band contains a page-local point.
    pub fn area_header_at(&self, page: usize, point: Position) -> Option<u64> {
        self.areas
            .values()
            .find(|area| {
                area.page == page
                    && area.header_rect.contains(crate::render_bridge::Point {
                        x: point.x,
                        y: point.y,
                    })
            })
            .map(|area| area.id)
    }

    /// Expanded area id whose editable body (below the header band) contains
    /// a page-local point.
    pub fn area_body_at(&self, page: usize, point: Position) -> Option<u64> {
        self.areas
            .values()
            .find(|area| {
                if area.page != page || area.collapsed {
                    return false;
                }
                let local = crate::render_bridge::Point {
                    x: point.x,
                    y: point.y,
                };
                local.x >= area.pos.x
                    && local.x <= area.pos.x + area.width
                    && local.y >= area.pos.y + area.collapsed_height
                    && local.y <= area.pos.y + area.height
            })
            .map(|area| area.id)
    }

    /// Solve-block visual metadata for a region id.
    pub fn solve_block(&self, id: u64) -> Option<&SolveBlockVisual> {
        self.solve_blocks.get(&id)
    }

    /// Page and page-local position where the first equation of a solve block
    /// band is placed.
    pub fn solve_block_band_origin(
        &self,
        block_id: u64,
        role: SolveBlockRole,
    ) -> Option<(usize, Position)> {
        let visual = self.solve_blocks.get(&block_id)?;
        let placement = self.placements.get(&block_id).filter(|p| !p.hidden)?;
        let band = visual.bands.iter().find(|band| band.role == role)?;
        Some((
            placement.page,
            Position {
                x: placement.pos.x + band.content_rect.x,
                y: placement.pos.y + band.content_rect.y,
            },
        ))
    }

    /// Solve block id and band role whose band contains a page-local point.
    pub fn solve_block_band_at(
        &self,
        page: usize,
        point: Position,
    ) -> Option<(u64, SolveBlockRole)> {
        for visual in self.solve_blocks.values() {
            let Some(placement) = self.placements.get(&visual.id) else {
                continue;
            };
            if placement.page != page || placement.hidden {
                continue;
            }
            let local = crate::render_bridge::Point {
                x: point.x - placement.pos.x,
                y: point.y - placement.pos.y,
            };
            if let Some(band) = visual.bands.iter().find(|band| band.rect.contains(local)) {
                return Some((visual.id, band.role));
            }
        }
        None
    }
}

/// Display variant for a non-text, non-math document region.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum DocumentRegionKind {
    /// Collapsible area band.
    Area {
        /// Whether the area is collapsed.
        collapsed: bool,
        /// Whether the border is visible.
        show_border: bool,
        /// Whether the area is locked.
        locked: bool,
        /// Expanded height in points.
        height: f32,
        /// Number of direct children.
        child_count: usize,
        /// True when any descendant region carries an evaluation error.
        has_errors: bool,
    },
    /// Image region with embedded or path-referenced payload.
    Image {
        /// Image content metadata.
        content: ImageContent,
    },
    /// Input table defining column vectors.
    Table {
        /// Editable table data.
        table: TableData,
    },
    /// Solve-block container with extracted sections and solver result.
    SolveBlock {
        /// Section source lines.
        sections: SolveBlockSections,
        /// Core solver evaluation result, if computed.
        result: Option<Result<SolveBlockEvaluation, String>>,
    },
    /// Included worksheet placeholder with resolved status/warnings.
    Include {
        /// Relative path of the included worksheet.
        path: String,
        /// Resolved include status and definitions count.
        status: IncludeStatus,
    },
    /// Interactive input control bound to a worksheet variable.
    Control {
        /// Control payload and current value.
        control: ControlRegion,
        /// Evaluation diagnostic (for example invalid TextBox text/unit).
        error: Option<String>,
    },
}

/// Positioned display item for a document region kind.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentRegionDisplay {
    /// Stable region id.
    pub id: u64,
    /// Zero-based page index.
    pub page: usize,
    /// Visual page-local position.
    pub pos: Position,
    /// Visual bounding size.
    pub bounds: DisplaySize,
    /// Kind-specific display data.
    pub kind: DocumentRegionKind,
}

impl DocumentRegionDisplay {
    /// Accessible label including kind and key content.
    pub fn accessible_label(&self) -> String {
        match &self.kind {
            DocumentRegionKind::Area {
                collapsed,
                locked,
                child_count,
                ..
            } => format!(
                "Collapsible area {}: {} child region(s), {}{}",
                self.id,
                child_count,
                if *collapsed { "collapsed" } else { "expanded" },
                if *locked { ", locked" } else { "" }
            ),
            DocumentRegionKind::Image { content } => format!(
                "Image region {}: {:.0} × {:.0} pt",
                self.id, content.display_width, content.display_height
            ),
            DocumentRegionKind::Table { table } => {
                let columns: Vec<&str> = table
                    .columns
                    .iter()
                    .map(|column| column.name.as_str())
                    .collect();
                format!(
                    "Input table {}: {} row(s), columns {}",
                    self.id,
                    table.rows.len(),
                    columns.join(", ")
                )
            }
            DocumentRegionKind::SolveBlock { sections, result } => {
                let mut label = format!("Solve block {}: {}", self.id, sections.guesses.join("; "));
                if !sections.constraints.is_empty() {
                    label.push_str(" | ");
                    label.push_str(&sections.constraints.join("; "));
                }
                if let Some(solver) = &sections.solver {
                    label.push_str(" | ");
                    label.push_str(solver);
                }
                if let Some(result) = result {
                    match result {
                        Ok(eval) => {
                            label.push_str(" = ");
                            label.push_str(&eval.result_text);
                        }
                        Err(error) => {
                            label.push_str(" error: ");
                            label.push_str(error);
                        }
                    }
                }
                label
            }
            DocumentRegionKind::Include { path, status } => {
                format!(
                    "Included worksheet {}: {path} ({})",
                    self.id,
                    status.summary()
                )
            }
            DocumentRegionKind::Control { control, error } => {
                let mut label = format!(
                    "Input control {}: {}",
                    self.id,
                    control_accessible_label(control)
                );
                if let Some(error) = error {
                    label.push_str(&format!(" [error: {error}]"));
                }
                label
            }
        }
    }
}

/// Solve the pure document layout for one worksheet.
///
/// `measured` supplies content sizes for non-container regions (math/text
/// bounds from [`crate::domain`]). Missing entries use deterministic defaults.
/// Collapsed areas pull below regions upward by `expanded_height -
/// collapsed_height`; expanding restores stored positions. Hidden children stay
/// in the evaluation order of the document model. Nothing reaches into the
/// margins.
pub fn compute_layout(
    worksheet: &Worksheet,
    measured: &BTreeMap<u64, DisplaySize>,
    margins: Margins,
) -> DocumentLayout {
    let mut layout = stored_layout(worksheet, measured, margins, true);
    crate::writing_area::keep_inside(worksheet, &mut layout, margins);
    layout
}

/// The layout with every block exactly where it is stored, even in a margin.
/// With `limited`, blocks larger than the writing area are made smaller.
pub fn stored_layout(
    worksheet: &Worksheet,
    measured: &BTreeMap<u64, DisplaySize>,
    margins: Margins,
    limited: bool,
) -> DocumentLayout {
    let mut layout = DocumentLayout {
        margins,
        ..DocumentLayout::default()
    };
    collect_disabled(worksheet.regions(), false, &mut layout.disabled);

    for page_index in 0..worksheet.pages.len() {
        let page_width = worksheet
            .pages
            .get(page_index)
            .map_or(612.0, |page| page.width.max(1.0));
        let room = if limited {
            let area = margins.writing_area(worksheet.pages[page_index]);
            DisplaySize {
                width: area.width,
                height: area.height,
            }
        } else {
            Room::UNLIMITED.size
        };
        let mut top_level: Vec<&Region> = worksheet
            .regions()
            .iter()
            .filter(|region| worksheet.region_page(region.id).unwrap_or(0) == page_index)
            .collect();
        top_level.sort_by(|a, b| {
            a.pos
                .y
                .total_cmp(&b.pos.y)
                .then(a.pos.x.total_cmp(&b.pos.x))
                .then(a.id.cmp(&b.id))
        });
        let mut shift = 0.0_f32;
        for region in top_level {
            let visual_pos = Position {
                x: region.pos.x,
                y: region.pos.y + shift,
            };
            match &region.kind {
                RegionKind::Area(area) => {
                    let width = (page_width - visual_pos.x - margins.right).max(120.0);
                    let mut max_bottom = 0.0_f32;
                    let children_hidden = area.collapsed;
                    let mut child_placements = Vec::new();
                    layout_area_children(
                        region.id,
                        visual_pos,
                        &area.children,
                        measured,
                        worksheet,
                        children_hidden,
                        1,
                        &mut child_placements,
                        &mut layout.areas,
                        &mut layout.solve_blocks,
                        page_index,
                        page_width,
                        margins,
                        DisplaySize {
                            width: area_width(visual_pos.x, page_width - margins.right, room.width)
                                - AREA_CHILD_INDENT_PT,
                            height: room.height - AREA_HEADER_HEIGHT_PT,
                        },
                        &mut max_bottom,
                    );
                    let expanded_height = area
                        .height
                        .max(AREA_HEADER_HEIGHT_PT + AREA_CONTENT_PADDING_PT)
                        .max(max_bottom + AREA_CONTENT_PADDING_PT);
                    let collapsed_height = AREA_HEADER_HEIGHT_PT;
                    let visible_height = if area.collapsed {
                        collapsed_height
                    } else {
                        expanded_height
                    };
                    let header_rect =
                        Rect::new(visual_pos.x, visual_pos.y, width, AREA_HEADER_HEIGHT_PT);
                    let chevron_rect = Rect::new(
                        visual_pos.x + 4.0,
                        visual_pos.y + 4.0,
                        14.0,
                        (AREA_HEADER_HEIGHT_PT - 8.0).max(8.0),
                    );
                    layout.areas.insert(
                        region.id,
                        AreaVisual {
                            id: region.id,
                            page: page_index,
                            pos: visual_pos,
                            width,
                            height: visible_height,
                            expanded_height,
                            collapsed_height,
                            collapsed: area.collapsed,
                            show_border: area.show_border || region.show_border,
                            locked: area.locked,
                            header_rect,
                            chevron_rect,
                        },
                    );
                    layout.placements.insert(
                        region.id,
                        RegionPlacement {
                            id: region.id,
                            parent: None,
                            page: page_index,
                            pos: visual_pos,
                            bounds: DisplaySize {
                                width,
                                height: visible_height,
                            },
                            hidden: false,
                            depth: 0,
                        },
                    );
                    for placement in child_placements {
                        layout.placements.insert(placement.id, placement);
                    }
                    shift += visible_height - expanded_height;
                }
                RegionKind::SolveBlock(block) => {
                    let visual = solve_block_visual_layout(region.id, block, measured);
                    let bounds = visual.size;
                    layout.placements.insert(
                        region.id,
                        RegionPlacement {
                            id: region.id,
                            parent: None,
                            page: page_index,
                            pos: visual_pos,
                            bounds,
                            hidden: false,
                            depth: 0,
                        },
                    );
                    for (child_id, (offset, size)) in &visual.child_offsets {
                        layout.placements.insert(
                            *child_id,
                            RegionPlacement {
                                id: *child_id,
                                parent: Some(region.id),
                                page: page_index,
                                pos: Position {
                                    x: visual_pos.x + offset.x,
                                    y: visual_pos.y + offset.y,
                                },
                                bounds: *size,
                                hidden: false,
                                depth: 1,
                            },
                        );
                    }
                    layout.solve_blocks.insert(region.id, visual);
                }
                RegionKind::Image(content) => {
                    // Imported pictures may be thin rules or banners smaller than
                    // the interactive 16 pt minimum.  Keep their exact imported
                    // bounding box so they land on the same row as in Mathcad.
                    let bounds = worksheet
                        .region_size(region.id)
                        .map(|size| DisplaySize {
                            width: size.width.max(0.1),
                            height: size.height.max(0.1),
                        })
                        .unwrap_or_else(|| DisplaySize {
                            width: content.display_width.max(0.1),
                            height: content.display_height.max(0.1),
                        });
                    let bounds = scaled_into(bounds, room);
                    layout.placements.insert(
                        region.id,
                        RegionPlacement {
                            id: region.id,
                            parent: None,
                            page: page_index,
                            pos: visual_pos,
                            bounds,
                            hidden: false,
                            depth: 0,
                        },
                    );
                }
                RegionKind::Table(table) => {
                    let bounds = table_bounds(worksheet, region.id, table).limited_to(room);
                    layout.placements.insert(
                        region.id,
                        RegionPlacement {
                            id: region.id,
                            parent: None,
                            page: page_index,
                            pos: visual_pos,
                            bounds,
                            hidden: false,
                            depth: 0,
                        },
                    );
                }
                RegionKind::Include(include) => {
                    layout.placements.insert(
                        region.id,
                        RegionPlacement {
                            id: region.id,
                            parent: None,
                            page: page_index,
                            pos: visual_pos,
                            bounds: DisplaySize {
                                width: 380.0_f32.min(room.width),
                                height: 38.0,
                            },
                            hidden: false,
                            depth: 0,
                        },
                    );
                    let _ = include;
                }
                RegionKind::Control(control) => {
                    let bounds = control_bounds(worksheet, region.id, control);
                    layout.placements.insert(
                        region.id,
                        RegionPlacement {
                            id: region.id,
                            parent: None,
                            page: page_index,
                            pos: visual_pos,
                            bounds,
                            hidden: false,
                            depth: 0,
                        },
                    );
                }
                RegionKind::Math(_)
                | RegionKind::Text(_)
                | RegionKind::Plot(_)
                | RegionKind::RichText(_) => {
                    let bounds = measured.get(&region.id).copied().unwrap_or(DisplaySize {
                        width: 120.0,
                        height: 24.0,
                    });
                    layout.placements.insert(
                        region.id,
                        RegionPlacement {
                            id: region.id,
                            parent: None,
                            page: page_index,
                            pos: visual_pos,
                            bounds,
                            hidden: false,
                            depth: 0,
                        },
                    );
                }
            }
        }
    }
    layout
}

#[allow(clippy::too_many_arguments)]
fn layout_area_children(
    parent_id: u64,
    base: Position,
    children: &[Region],
    measured: &BTreeMap<u64, DisplaySize>,
    worksheet: &Worksheet,
    parent_hidden: bool,
    depth: usize,
    placements: &mut Vec<RegionPlacement>,
    areas: &mut BTreeMap<u64, AreaVisual>,
    solve_blocks: &mut BTreeMap<u64, SolveBlockVisual>,
    page: usize,
    page_width: f32,
    margins: Margins,
    room: DisplaySize,
    max_bottom: &mut f32,
) {
    let mut ordered: Vec<&Region> = children.iter().collect();
    ordered.sort_by(|a, b| {
        a.pos
            .y
            .total_cmp(&b.pos.y)
            .then(a.pos.x.total_cmp(&b.pos.x))
            .then(a.id.cmp(&b.id))
    });
    let mut shift = 0.0_f32;
    for child in ordered {
        let local_pos = Position {
            x: child.pos.x,
            y: child.pos.y + shift,
        };
        let visual_pos = Position {
            x: base.x + local_pos.x,
            y: base.y + local_pos.y,
        };
        // Disabled regions stay visible (dimmed) like their top-level peers;
        // only ancestors of a collapsed area hide their children.
        let hidden = parent_hidden;
        match &child.kind {
            RegionKind::Area(area) => {
                let width = (page_width - base.x - margins.right).max(120.0);
                let mut nested_bottom = 0.0_f32;
                let mut nested_placements = Vec::new();
                layout_area_children(
                    child.id,
                    visual_pos,
                    &area.children,
                    measured,
                    worksheet,
                    hidden || area.collapsed,
                    depth + 1,
                    &mut nested_placements,
                    areas,
                    solve_blocks,
                    page,
                    page_width,
                    margins,
                    DisplaySize {
                        width: area_width(visual_pos.x, page_width - margins.right, room.width)
                            - AREA_CHILD_INDENT_PT,
                        height: room.height - AREA_HEADER_HEIGHT_PT,
                    },
                    &mut nested_bottom,
                );
                let expanded_height = area
                    .height
                    .max(AREA_HEADER_HEIGHT_PT + AREA_CONTENT_PADDING_PT)
                    .max(nested_bottom + AREA_CONTENT_PADDING_PT);
                let collapsed_height = AREA_HEADER_HEIGHT_PT;
                let visible_height = if area.collapsed {
                    collapsed_height
                } else {
                    expanded_height
                };
                let header_rect =
                    Rect::new(visual_pos.x, visual_pos.y, width, AREA_HEADER_HEIGHT_PT);
                let chevron_rect = Rect::new(
                    visual_pos.x + 4.0,
                    visual_pos.y + 4.0,
                    14.0,
                    (AREA_HEADER_HEIGHT_PT - 8.0).max(8.0),
                );
                areas.insert(
                    child.id,
                    AreaVisual {
                        id: child.id,
                        page,
                        pos: visual_pos,
                        width,
                        height: visible_height,
                        expanded_height,
                        collapsed_height,
                        collapsed: area.collapsed,
                        show_border: area.show_border || child.show_border,
                        locked: area.locked,
                        header_rect,
                        chevron_rect,
                    },
                );
                placements.push(RegionPlacement {
                    id: child.id,
                    parent: Some(parent_id),
                    page,
                    pos: visual_pos,
                    bounds: DisplaySize {
                        width,
                        height: visible_height,
                    },
                    hidden,
                    depth,
                });
                placements.extend(nested_placements);
                *max_bottom = max_bottom.max(local_pos.y + visible_height);
                shift += visible_height - expanded_height;
            }
            RegionKind::Image(content) => {
                let bounds = DisplaySize {
                    width: content.display_width.max(0.1),
                    height: content.display_height.max(0.1),
                };
                let bounds = scaled_into(bounds, room);
                placements.push(RegionPlacement {
                    id: child.id,
                    parent: Some(parent_id),
                    page,
                    pos: visual_pos,
                    bounds,
                    hidden,
                    depth,
                });
                *max_bottom = max_bottom.max(local_pos.y + bounds.height);
            }
            RegionKind::Table(table) => {
                let bounds = table_bounds(worksheet, child.id, table).limited_to(room);
                placements.push(RegionPlacement {
                    id: child.id,
                    parent: Some(parent_id),
                    page,
                    pos: visual_pos,
                    bounds,
                    hidden,
                    depth,
                });
                *max_bottom = max_bottom.max(local_pos.y + bounds.height);
            }
            RegionKind::SolveBlock(block) => {
                let visual = solve_block_visual_layout(child.id, block, measured);
                let bounds = visual.size;
                placements.push(RegionPlacement {
                    id: child.id,
                    parent: Some(parent_id),
                    page,
                    pos: visual_pos,
                    bounds,
                    hidden,
                    depth,
                });
                for (child_id, (offset, size)) in &visual.child_offsets {
                    placements.push(RegionPlacement {
                        id: *child_id,
                        parent: Some(child.id),
                        page,
                        pos: Position {
                            x: visual_pos.x + offset.x,
                            y: visual_pos.y + offset.y,
                        },
                        bounds: *size,
                        hidden,
                        depth: depth + 1,
                    });
                }
                solve_blocks.insert(child.id, visual);
                *max_bottom = max_bottom.max(local_pos.y + bounds.height);
            }
            RegionKind::Include(_) => {
                placements.push(RegionPlacement {
                    id: child.id,
                    parent: Some(parent_id),
                    page,
                    pos: visual_pos,
                    bounds: DisplaySize {
                        width: 380.0_f32.min(room.width),
                        height: 38.0,
                    },
                    hidden,
                    depth,
                });
                *max_bottom = max_bottom.max(local_pos.y + 38.0);
            }
            RegionKind::Control(control) => {
                let bounds = control_bounds(worksheet, child.id, control);
                placements.push(RegionPlacement {
                    id: child.id,
                    parent: Some(parent_id),
                    page,
                    pos: visual_pos,
                    bounds,
                    hidden,
                    depth,
                });
                *max_bottom = max_bottom.max(local_pos.y + bounds.height);
            }
            RegionKind::Math(_)
            | RegionKind::Text(_)
            | RegionKind::Plot(_)
            | RegionKind::RichText(_) => {
                let bounds = measured.get(&child.id).copied().unwrap_or(DisplaySize {
                    width: 120.0,
                    height: 24.0,
                });
                placements.push(RegionPlacement {
                    id: child.id,
                    parent: Some(parent_id),
                    page,
                    pos: visual_pos,
                    bounds,
                    hidden,
                    depth,
                });
                *max_bottom = max_bottom.max(local_pos.y + bounds.height);
            }
        }
    }
}

/// Size of a control's block: as dragged by its corner, but never so small
/// that something is cut off.
pub fn control_bounds(worksheet: &Worksheet, id: u64, control: &ControlRegion) -> DisplaySize {
    let dragged = worksheet.region_size(id).map(|size| DisplaySize {
        width: size.width,
        height: size.height,
    });
    crate::control_layout::layout_control(control, dragged).size
}

fn collect_disabled(regions: &[Region], parent_disabled: bool, out: &mut BTreeSet<u64>) {
    for region in regions {
        let disabled = parent_disabled || region.disable_calc;
        if disabled {
            out.insert(region.id);
        }
        match &region.kind {
            RegionKind::Area(area) => collect_disabled(&area.children, disabled, out),
            RegionKind::SolveBlock(block) => {
                let children: Vec<Region> = block
                    .children
                    .iter()
                    .map(|child| child.region.clone())
                    .collect();
                collect_disabled(&children, disabled, out);
            }
            _ => {}
        }
    }
}

/// All region ids disabled from calculation (including descendants of disabled
/// containers).
pub fn disabled_region_ids(worksheet: &Worksheet) -> BTreeSet<u64> {
    let mut out = BTreeSet::new();
    collect_disabled(worksheet.regions(), false, &mut out);
    out
}

/// Region ids nested inside solve-block containers (including nested areas).
pub fn solve_block_child_ids(worksheet: &Worksheet) -> BTreeSet<u64> {
    fn visit(regions: &[Region], out: &mut BTreeSet<u64>) {
        for region in regions {
            match &region.kind {
                RegionKind::Area(area) => visit(&area.children, out),
                RegionKind::SolveBlock(block) => {
                    for child in &block.children {
                        out.insert(child.region.id);
                        if let RegionKind::Area(area) = &child.region.kind {
                            visit(&area.children, out);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = BTreeSet::new();
    visit(worksheet.regions(), &mut out);
    out
}

/// Region ids nested inside collapsible areas (including nested solve blocks'
/// children when placed inside an area).
pub fn area_child_ids(worksheet: &Worksheet) -> BTreeSet<u64> {
    fn visit(regions: &[Region], out: &mut BTreeSet<u64>) {
        for region in regions {
            if let RegionKind::Area(area) = &region.kind {
                for child in &area.children {
                    out.insert(child.id);
                    visit(std::slice::from_ref(child), out);
                }
            }
        }
    }
    let mut out = BTreeSet::new();
    visit(worksheet.regions(), &mut out);
    out
}

/// Title of an area. How much is in it only matters while that is hidden.
pub fn area_title(child_count: usize, collapsed: bool, locked: bool) -> String {
    let mut title = "Area".to_string();
    if collapsed {
        title.push_str(&format!(" · {}", counted(child_count, "block")));
    }
    if locked {
        title.push_str(" · locked");
    }
    title
}

/// `1 block`, `2 blocks`.
pub fn counted(count: usize, name: &str) -> String {
    format!("{count} {name}{}", if count == 1 { "" } else { "s" })
}

/// Size of an input table: the one it was given, or room for its cells.
fn table_bounds(worksheet: &Worksheet, id: u64, table: &TableData) -> DisplaySize {
    worksheet.region_size(id).map_or_else(
        || table_size(table),
        |size| DisplaySize {
            width: size.width.max(40.0),
            height: size
                .height
                .max(TABLE_HEADER_HEIGHT_PT + TABLE_UNIT_HEIGHT_PT),
        },
    )
}

/// Default visual size of an input table region.
pub fn table_size(table: &TableData) -> DisplaySize {
    let cols = table.columns.len().max(1) as f32;
    let rows = table.rows.len() as f32;
    DisplaySize {
        width: cols * TABLE_COLUMN_WIDTH_PT,
        height: TABLE_HEADER_HEIGHT_PT + TABLE_UNIT_HEIGHT_PT + rows * TABLE_ROW_HEIGHT_PT,
    }
}

/// Compute the three-band visual layout of a solve block and its child
/// region offsets relative to the block's top-left corner.
pub fn solve_block_visual_layout(
    id: u64,
    block: &SolveBlock,
    measured: &BTreeMap<u64, DisplaySize>,
) -> SolveBlockVisual {
    const ROLES: [SolveBlockRole; 3] = [
        SolveBlockRole::Guess,
        SolveBlockRole::Constraint,
        SolveBlockRole::Solver,
    ];
    let child_size = |child_id: u64| -> DisplaySize {
        measured.get(&child_id).copied().unwrap_or(DisplaySize {
            width: 120.0,
            height: 24.0,
        })
    };

    let mut role_children: Vec<Vec<&Region>> = Vec::with_capacity(3);
    for role in ROLES {
        let mut children: Vec<&Region> = block
            .children
            .iter()
            .filter(|child| child.role == role)
            .map(|child| &child.region)
            .collect();
        children.sort_by(|a, b| {
            a.pos
                .y
                .total_cmp(&b.pos.y)
                .then(a.pos.x.total_cmp(&b.pos.x))
                .then(a.id.cmp(&b.id))
        });
        role_children.push(children);
    }

    let mut content_width = 170.0_f32;
    for children in &role_children {
        for child in children {
            content_width = content_width.max(child_size(child.id).width);
        }
    }
    let label_width = SOLVE_BLOCK_LABEL_WIDTH_PT;
    let total_width = SOLVE_BLOCK_MIN_WIDTH_PT
        .max(label_width + 2.0 * SOLVE_BLOCK_BAND_PADDING_PT + content_width + 12.0);

    let mut bands = Vec::with_capacity(3);
    let mut child_offsets = BTreeMap::new();
    let mut cursor_y = 0.0_f32;
    for (role, children) in ROLES.into_iter().zip(role_children.iter()) {
        let label = crate::solve_block_ui::role_label(role);
        let label_height = crate::render_bridge::text_width_estimate(label, 8.5) + 12.0;
        let mut children_height = 0.0_f32;
        for (index, child) in children.iter().enumerate() {
            if index > 0 {
                children_height += SOLVE_BLOCK_BAND_GAP_PT;
            }
            children_height += child_size(child.id).height.max(12.0);
        }
        let min_height = if role == SolveBlockRole::Solver {
            SOLVE_BLOCK_SOLVER_MIN_HEIGHT_PT
        } else {
            SOLVE_BLOCK_BAND_MIN_HEIGHT_PT
        };
        let band_height = min_height
            .max(label_height)
            .max(children_height + 2.0 * SOLVE_BLOCK_BAND_PADDING_PT);
        let rect = Rect::new(0.0, cursor_y, total_width, band_height);
        let content_rect = Rect::new(
            label_width + SOLVE_BLOCK_BAND_PADDING_PT,
            cursor_y + SOLVE_BLOCK_BAND_PADDING_PT,
            (total_width - label_width - 2.0 * SOLVE_BLOCK_BAND_PADDING_PT).max(20.0),
            (band_height - 2.0 * SOLVE_BLOCK_BAND_PADDING_PT).max(12.0),
        );
        let mut flow_y = content_rect.y;
        let mut child_ids = Vec::with_capacity(children.len());
        for child in children {
            let size = child_size(child.id);
            child_ids.push(child.id);
            child_offsets.insert(
                child.id,
                (
                    Position {
                        x: content_rect.x,
                        y: flow_y,
                    },
                    size,
                ),
            );
            flow_y += size.height.max(12.0) + SOLVE_BLOCK_BAND_GAP_PT;
        }
        bands.push(SolveBlockBandVisual {
            role,
            label,
            rect,
            content_rect,
            child_ids,
        });
        cursor_y += band_height;
    }
    let size = DisplaySize {
        width: total_width,
        height: cursor_y
            .max(SOLVE_BLOCK_SOLVER_MIN_HEIGHT_PT + 2.0 * SOLVE_BLOCK_BAND_MIN_HEIGHT_PT),
    };
    SolveBlockVisual {
        id,
        bands,
        label_width,
        child_offsets,
        size,
    }
}

/// Visual size of a solve-block container.
pub fn solve_block_size(block: &SolveBlock, measured: &BTreeMap<u64, DisplaySize>) -> DisplaySize {
    solve_block_visual_layout(0, block, measured).size
}

/// Build display records for all non-math/text document regions.
pub fn build_document_region_displays(
    worksheet: &Worksheet,
    layout: &DocumentLayout,
    solve_results: &BTreeMap<u64, Result<SolveBlockEvaluation, String>>,
    error_ids: &BTreeSet<u64>,
) -> Vec<DocumentRegionDisplay> {
    let statuses = include_sheets::include_statuses(worksheet, None);
    build_document_region_displays_with_statuses(
        worksheet,
        layout,
        solve_results,
        error_ids,
        &statuses,
    )
}

/// Build display records for all non-math/text document regions including
/// resolved Include Worksheet statuses.
pub fn build_document_region_displays_with_statuses(
    worksheet: &Worksheet,
    layout: &DocumentLayout,
    solve_results: &BTreeMap<u64, Result<SolveBlockEvaluation, String>>,
    error_ids: &BTreeSet<u64>,
    include_statuses: &BTreeMap<u64, IncludeStatus>,
) -> Vec<DocumentRegionDisplay> {
    fn visit(
        regions: &[Region],
        layout: &DocumentLayout,
        solve_results: &BTreeMap<u64, Result<SolveBlockEvaluation, String>>,
        error_ids: &BTreeSet<u64>,
        include_statuses: &BTreeMap<u64, IncludeStatus>,
        displays: &mut Vec<DocumentRegionDisplay>,
    ) {
        for region in regions {
            let Some(placement) = layout.placement(region.id) else {
                continue;
            };
            if placement.hidden {
                continue;
            }
            let kind = match &region.kind {
                RegionKind::Area(area) => {
                    let child_ids = collect_area_descendants(area);
                    DocumentRegionKind::Area {
                        collapsed: area.collapsed,
                        show_border: area.show_border || region.show_border,
                        locked: area.locked,
                        height: layout
                            .area(region.id)
                            .map_or(area.height, |visual| visual.expanded_height),
                        child_count: area.children.len(),
                        has_errors: child_ids.iter().any(|id| error_ids.contains(id)),
                    }
                }
                RegionKind::Image(content) => DocumentRegionKind::Image {
                    content: content.clone(),
                },
                RegionKind::Table(table) => DocumentRegionKind::Table {
                    table: table.clone(),
                },
                RegionKind::SolveBlock(block) => DocumentRegionKind::SolveBlock {
                    sections: collect_sections(block),
                    result: solve_results.get(&region.id).cloned(),
                },
                RegionKind::Include(include) => DocumentRegionKind::Include {
                    path: include.path.clone(),
                    status: include_statuses
                        .get(&region.id)
                        .cloned()
                        .unwrap_or(IncludeStatus::Disabled),
                },
                RegionKind::Control(control) => DocumentRegionKind::Control {
                    control: control.clone(),
                    error: control_definition(control)
                        .err()
                        .filter(|_| !control.variable.is_empty()),
                },
                RegionKind::Math(_)
                | RegionKind::Text(_)
                | RegionKind::Plot(_)
                | RegionKind::RichText(_) => continue,
            };
            displays.push(DocumentRegionDisplay {
                id: region.id,
                page: placement.page,
                pos: placement.pos,
                bounds: placement.bounds,
                kind,
            });
            if let RegionKind::Area(area) = &region.kind {
                visit(
                    &area.children,
                    layout,
                    solve_results,
                    error_ids,
                    include_statuses,
                    displays,
                );
            }
        }
    }
    let mut displays = Vec::new();
    visit(
        worksheet.regions(),
        layout,
        solve_results,
        error_ids,
        include_statuses,
        &mut displays,
    );
    displays
}

fn collect_area_descendants(area: &Area) -> Vec<u64> {
    let mut ids = Vec::new();
    for child in &area.children {
        ids.push(child.id);
        if let RegionKind::Area(nested) = &child.kind {
            ids.extend(collect_area_descendants(nested));
        }
    }
    ids
}

/// Default page-local position for a newly inserted full-width area band.
pub fn default_band_position(worksheet: &Worksheet, page: usize, margins: Margins) -> Position {
    let page_height = worksheet.pages.get(page).map_or(792.0, |info| info.height);
    let count = worksheet.regions().len() as f32;
    let y =
        (margins.top.max(24.0) + count * 18.0).min((page_height - AREA_DEFAULT_HEIGHT_PT).max(0.0));
    Position { x: margins.left, y }
}

/// Insert a full-width collapsible area on `page` at `pos`.
pub fn insert_collapsible_area(
    worksheet: &mut Worksheet,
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
    let area = Area {
        collapsed: false,
        show_border: true,
        height: AREA_DEFAULT_HEIGHT_PT,
        locked: false,
        protection_hash: None,
        children: Vec::new(),
    };
    let id = worksheet.add(pos, RegionKind::Area(area));
    if page > 0 {
        worksheet.set_region_page(id, page);
    }
    Some(id)
}

/// Append a child region to a top-level area at `local_pos` (relative to the
/// area's top-left corner).
pub fn append_area_child(
    worksheet: &mut Worksheet,
    area_id: u64,
    local_pos: Position,
    kind: RegionKind,
) -> Option<u64> {
    let child_id = worksheet.allocate_region_id()?;
    let region = worksheet.region_mut(area_id)?;
    let RegionKind::Area(area) = &mut region.kind else {
        return None;
    };
    let child = Region {
        id: child_id,
        pos: local_pos,
        kind,
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: mathcrab_document::MathFormat::default(),
        tag: None,
    };
    area.children.push(child);
    recompute_area_height(area);
    // Keep evaluation/reading order consistent by storing children in the
    // area model; `Worksheet::evaluation_order` sorts children by geometry.
    Some(child_id)
}

fn recompute_area_height(area: &mut Area) {
    let bottom = area
        .children
        .iter()
        .map(|child| child.pos.y + 28.0)
        .fold(AREA_HEADER_HEIGHT_PT, f32::max);
    area.height = (bottom + AREA_CONTENT_PADDING_PT)
        .ceil()
        .max(AREA_HEADER_HEIGHT_PT + AREA_CONTENT_PADDING_PT);
}

/// Move an existing top-level region into an area at `local_pos`, preserving
/// the region id and editor association.
pub fn adopt_region_into_area(
    worksheet: &mut Worksheet,
    area_id: u64,
    region_id: u64,
    local_pos: Position,
) -> bool {
    let is_area = worksheet
        .region(area_id)
        .is_some_and(|region| matches!(region.kind, RegionKind::Area(_)));
    let Some(region) = worksheet.region(region_id) else {
        return false;
    };
    // As in Prime, areas do not go into areas.
    if !is_area || matches!(region.kind, RegionKind::Area(_)) {
        return false;
    }
    let sizes = worksheet.sizes_within(region);
    let Some(mut child) = worksheet.remove_region(region_id) else {
        return false;
    };
    child.pos = Position {
        x: local_pos.x.max(0.0),
        y: local_pos.y.max(0.0),
    };
    let Some(area_region) = worksheet.region_mut(area_id) else {
        return false;
    };
    let RegionKind::Area(area) = &mut area_region.kind else {
        return false;
    };
    area.children.push(child);
    recompute_area_height(area);
    for (id, size) in sizes {
        worksheet.set_region_size(id, Some(size));
    }
    true
}

/// Update a nested area child's area-local position.
pub fn set_area_child_position(
    worksheet: &mut Worksheet,
    child_id: u64,
    local_pos: Position,
) -> bool {
    if !local_pos.x.is_finite() || !local_pos.y.is_finite() {
        return false;
    }
    let Some(region) = find_region_mut(worksheet, child_id) else {
        return false;
    };
    let clamped = Position {
        x: local_pos.x.max(0.0),
        y: local_pos.y.max(0.0),
    };
    if region.pos == clamped {
        return false;
    }
    region.pos = clamped;
    if let Some(area_id) = parent_area_of(worksheet, child_id)
        && let Some(area_region) = worksheet.region_mut(area_id)
        && let RegionKind::Area(area) = &mut area_region.kind
    {
        recompute_area_height(area);
    }
    true
}

/// Detach an area child back to a top-level region on `page` at `pos`,
/// returning the new top-level region id.
pub fn detach_area_child(
    worksheet: &mut Worksheet,
    child_id: u64,
    page: usize,
    pos: Position,
) -> Option<u64> {
    if page >= worksheet.pages.len() {
        return None;
    }
    let sizes = worksheet.sizes_within(find_region(worksheet, child_id)?);
    let parent_area = parent_area_of(worksheet, child_id);
    let child = remove_region_anywhere(worksheet, child_id)?;
    if let Some(area_id) = parent_area
        && let Some(area_region) = worksheet.region_mut(area_id)
        && let RegionKind::Area(area) = &mut area_region.kind
    {
        recompute_area_height(area);
    }
    let page_info = worksheet.pages[page];
    let clamped = Position {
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
    let new_id = worksheet.add(clamped, child.kind);
    if let Some(region) = worksheet.region_mut(new_id) {
        region.disable_calc = child.disable_calc;
        region.show_border = child.show_border;
        region.optimize = child.optimize;
        region.display_unit = child.display_unit;
        region.result_format = child.result_format;
        region.math_format = child.math_format;
        region.tag = child.tag;
    }
    if page > 0 {
        worksheet.set_region_page(new_id, page);
    }
    for (id, size) in sizes {
        let id = if id == child_id { new_id } else { id };
        worksheet.set_region_size(id, Some(size));
    }
    Some(new_id)
}

/// Toggle an area's collapsed flag, returning the new state.
pub fn toggle_area_collapsed(worksheet: &mut Worksheet, area_id: u64) -> Option<bool> {
    let region = worksheet.region_mut(area_id)?;
    let RegionKind::Area(area) = &mut region.kind else {
        return None;
    };
    area.collapsed = !area.collapsed;
    Some(area.collapsed)
}

/// Set an area's collapsed flag explicitly.
pub fn set_area_collapsed(worksheet: &mut Worksheet, area_id: u64, collapsed: bool) -> bool {
    let Some(region) = worksheet.region_mut(area_id) else {
        return false;
    };
    let RegionKind::Area(area) = &mut region.kind else {
        return false;
    };
    if area.collapsed == collapsed {
        return false;
    }
    area.collapsed = collapsed;
    true
}

/// Toggle an area's border visibility (syncing `Region::show_border`).
pub fn toggle_area_border(worksheet: &mut Worksheet, area_id: u64) -> Option<bool> {
    let region = worksheet.region_mut(area_id)?;
    let RegionKind::Area(area) = &mut region.kind else {
        return None;
    };
    let next = !(area.show_border || region.show_border);
    area.show_border = next;
    region.show_border = next;
    Some(next)
}

/// Set an area's border visibility (syncing `Region::show_border`).
pub fn set_area_border_visible(worksheet: &mut Worksheet, area_id: u64, visible: bool) -> bool {
    let Some(region) = worksheet.region_mut(area_id) else {
        return false;
    };
    let RegionKind::Area(area) = &mut region.kind else {
        return false;
    };
    let changed = area.show_border != visible || region.show_border != visible;
    area.show_border = visible;
    region.show_border = visible;
    changed
}

/// Toggle an area's locked flag.
pub fn toggle_area_locked(worksheet: &mut Worksheet, area_id: u64) -> Option<bool> {
    let region = worksheet.region_mut(area_id)?;
    let RegionKind::Area(area) = &mut region.kind else {
        return None;
    };
    area.locked = !area.locked;
    Some(area.locked)
}

/// Insert an Include Worksheet region on `page` at `pos`.
///
/// Requires a safe relative `.mcrab` path; absolute paths, traversal
/// components, control characters, and other extensions are rejected.
pub fn insert_include(
    worksheet: &mut Worksheet,
    page: usize,
    pos: Position,
    path: impl Into<String>,
) -> Option<u64> {
    if page >= worksheet.pages.len() {
        return None;
    }
    let path = path.into();
    if path.trim().is_empty()
        || path.starts_with('/')
        || path.starts_with('\\')
        || path.contains('\0')
        || path.chars().any(char::is_control)
        || !path.to_ascii_lowercase().ends_with(".mcrab")
        || path
            .split(['/', '\\'])
            .any(|part| part.is_empty() || part == "..")
    {
        return None;
    }
    let id = worksheet.add(
        pos,
        RegionKind::Include(mathcrab_document::IncludeWorksheet { path, copy: None }),
    );
    if page > 0 {
        worksheet.set_region_page(id, page);
    }
    Some(id)
}

/// Insert an image region on `page` at `pos`.
pub fn insert_image(
    worksheet: &mut Worksheet,
    page: usize,
    pos: Position,
    content: ImageContent,
) -> Option<u64> {
    if page >= worksheet.pages.len() {
        return None;
    }
    let id = worksheet.add(pos, RegionKind::Image(content.clone()));
    if page > 0 {
        worksheet.set_region_page(id, page);
    }
    let _ = worksheet.set_region_size(
        id,
        Some(Size {
            width: content.display_width.max(MIN_IMAGE_SIZE_PT),
            height: content.display_height.max(MIN_IMAGE_SIZE_PT),
        }),
    );
    Some(id)
}

/// Insert an empty input table with two starter columns and three rows.
pub fn insert_input_table(worksheet: &mut Worksheet, page: usize, pos: Position) -> Option<u64> {
    if page >= worksheet.pages.len() {
        return None;
    }
    let table = TableData {
        columns: vec![
            TableColumn {
                name: "x".into(),
                unit: None,
            },
            TableColumn {
                name: "y".into(),
                unit: None,
            },
        ],
        rows: vec![vec![0.0, 0.0], vec![1.0, 1.0], vec![2.0, 2.0]],
    };
    let id = worksheet.add(pos, RegionKind::Table(table));
    if page > 0 {
        worksheet.set_region_page(id, page);
    }
    Some(id)
}

/// Insert a clean, empty three-band Solve Block container.
///
/// The container starts with no hardcoded demo equations; each band
/// (`Guess Values`, `Constraints`, `Solver`) accepts ordinary editable math
/// regions created by clicking/typing in the band.
pub fn insert_solve_block(worksheet: &mut Worksheet, page: usize, pos: Position) -> Option<u64> {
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
    let block = default_solve_block(worksheet);
    let id = worksheet.add(pos, RegionKind::SolveBlock(block));
    if page > 0 {
        worksheet.set_region_page(id, page);
    }
    Some(id)
}

/// Build an empty three-section solve block.
pub fn default_solve_block(_worksheet: &mut Worksheet) -> SolveBlock {
    SolveBlock {
        children: Vec::new(),
    }
}

/// Append a new child math region to a solve block band, preserving insertion
/// order and allocating a fresh worksheet region id.
pub fn append_solve_block_child(
    worksheet: &mut Worksheet,
    block_id: u64,
    role: SolveBlockRole,
    kind: RegionKind,
) -> Option<u64> {
    let child_id = worksheet.allocate_region_id()?;
    let region = find_region_mut(worksheet, block_id)?;
    let RegionKind::SolveBlock(block) = &mut region.kind else {
        return None;
    };
    if block.children.len() >= 1024 {
        return None;
    }
    let next_y = block
        .children
        .iter()
        .filter(|child| child.role == role)
        .map(|child| child.region.pos.y + 28.0)
        .fold(0.0_f32, f32::max);
    block.children.push(SolveBlockChild {
        role,
        region: Region {
            id: child_id,
            pos: Position { x: 0.0, y: next_y },
            kind,
            disable_calc: false,
            show_border: false,
            optimize: false,
            display_unit: None,
            result_format: None,
            math_format: mathcrab_document::MathFormat::default(),
            tag: None,
        },
    });
    Some(child_id)
}

/// Return the solve block id and band role containing `region_id`.
pub fn solve_block_role_of(worksheet: &Worksheet, region_id: u64) -> Option<(u64, SolveBlockRole)> {
    fn search(regions: &[Region], region_id: u64) -> Option<(u64, SolveBlockRole)> {
        for region in regions {
            match &region.kind {
                RegionKind::Area(area) => {
                    if let Some(found) = search(&area.children, region_id) {
                        return Some(found);
                    }
                }
                RegionKind::SolveBlock(block) => {
                    for child in &block.children {
                        if child.region.id == region_id {
                            return Some((region.id, child.role));
                        }
                        if let Some(found) = search(std::slice::from_ref(&child.region), region_id)
                        {
                            return Some(found);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }
    search(worksheet.regions(), region_id)
}

/// Direct parent collapsible area of `region_id`, if any.
pub fn parent_area_of(worksheet: &Worksheet, region_id: u64) -> Option<u64> {
    fn search(regions: &[Region], region_id: u64, current_area: Option<u64>) -> Option<u64> {
        for region in regions {
            if region.id == region_id {
                return current_area;
            }
            match &region.kind {
                RegionKind::Area(area) => {
                    if let Some(found) = search(&area.children, region_id, Some(region.id)) {
                        return Some(found);
                    }
                }
                RegionKind::SolveBlock(block) => {
                    for child in &block.children {
                        if let Some(found) =
                            search(std::slice::from_ref(&child.region), region_id, current_area)
                        {
                            return Some(found);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }
    search(worksheet.regions(), region_id, None)
}

/// True when `region_id` is a direct child of a solve block.
pub fn is_solve_block_child(worksheet: &Worksheet, region_id: u64) -> bool {
    solve_block_role_of(worksheet, region_id).is_some()
}

/// Resize an image region, preserving aspect ratio when its content requests
/// it. Returns `true` when the stored size changed.
pub fn resize_image_by(worksheet: &mut Worksheet, id: u64, dw: f32, dh: f32) -> bool {
    resize_image_from(worksheet, id, None, (dw, dh), Room::UNLIMITED.size)
}

/// Resize an image to `start` (its present size by default) plus a delta, but
/// no larger than `room`.
pub fn resize_image_from(
    worksheet: &mut Worksheet,
    id: u64,
    start: Option<DisplaySize>,
    (dw, dh): (f32, f32),
    room: DisplaySize,
) -> bool {
    if !dw.is_finite() || !dh.is_finite() {
        return false;
    }
    let Some(region) = find_region(worksheet, id) else {
        return false;
    };
    let RegionKind::Image(content) = &region.kind else {
        return false;
    };
    let stored = worksheet.region_size(id);
    let start = start.unwrap_or_else(|| DisplaySize {
        width: stored.map_or(content.display_width, |size| size.width),
        height: stored.map_or(content.display_height, |size| size.height),
    });
    let base_width = start.width.max(MIN_IMAGE_SIZE_PT);
    let base_height = start.height.max(MIN_IMAGE_SIZE_PT);
    let aspect = if content.display_width > 0.0 && content.display_height > 0.0 {
        content.display_width / content.display_height
    } else {
        1.0
    };
    let (new_width, new_height) =
        if content.preserve_aspect_ratio && aspect.is_finite() && aspect > 0.0 {
            // A corner handle supplies both deltas; a vertical-only or
            // horizontal-only drag still scales along the dominant axis while
            // preserving the source aspect ratio.
            let width_from_width = (base_width + dw).max(MIN_IMAGE_SIZE_PT);
            let height_from_height = (base_height + dh).max(MIN_IMAGE_SIZE_PT);
            let width = if dh == 0.0 || (dw != 0.0 && dw.abs() >= (dh * aspect).abs()) {
                width_from_width
            } else {
                (height_from_height * aspect).max(MIN_IMAGE_SIZE_PT)
            };
            let mut height = width / aspect;
            let mut width = width;
            if height < MIN_IMAGE_SIZE_PT {
                height = MIN_IMAGE_SIZE_PT;
                width = (height * aspect).max(MIN_IMAGE_SIZE_PT);
            }
            (width, height)
        } else {
            (
                (base_width + dw).max(MIN_IMAGE_SIZE_PT),
                (base_height + dh).max(MIN_IMAGE_SIZE_PT),
            )
        };
    let wanted = DisplaySize {
        width: new_width,
        height: new_height,
    };
    let limited = if content.preserve_aspect_ratio {
        scaled_into(wanted, room)
    } else {
        wanted.limited_to(room)
    };
    let size = Size {
        width: limited.width,
        height: limited.height,
    };
    if worksheet.region_size(id) == Some(size) {
        return false;
    }
    if let Some(region) = find_region_mut(worksheet, id)
        && let RegionKind::Image(content) = &mut region.kind
    {
        content.display_width = new_width;
        content.display_height = new_height;
    }
    worksheet.set_region_size(id, Some(size))
}

/// Editable state of an input table.
pub fn table_clone_for_edit(worksheet: &Worksheet, id: u64) -> Option<TableData> {
    match &worksheet.region(id)?.kind {
        RegionKind::Table(table) => Some(table.clone()),
        _ => None,
    }
}

/// Replace the table data of region `id`, returning `true` if valid.
pub fn replace_table_data(worksheet: &mut Worksheet, id: u64, table: TableData) -> bool {
    if !validate_table(&table) {
        return false;
    }
    worksheet
        .replace_region_kind(id, RegionKind::Table(table))
        .is_some()
}

fn validate_table(table: &TableData) -> bool {
    if table.columns.is_empty() || table.columns.len() > TABLE_MAX_COLUMNS {
        return false;
    }
    if table.rows.len() > TABLE_MAX_ROWS {
        return false;
    }
    let mut names = BTreeSet::new();
    for column in &table.columns {
        if !is_valid_identifier(&column.name) || !names.insert(column.name.clone()) {
            return false;
        }
        if let Some(unit) = &column.unit
            && !unit.trim().is_empty()
            && lookup_unit_info(unit.trim()).is_none()
        {
            return false;
        }
    }
    table
        .rows
        .iter()
        .all(|row| row.len() == table.columns.len() && row.iter().all(|value| value.is_finite()))
}

/// Set one numeric cell of an input table.
pub fn set_table_cell(
    worksheet: &mut Worksheet,
    id: u64,
    row: usize,
    column: usize,
    value: f64,
) -> bool {
    if !value.is_finite() {
        return false;
    }
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Table(table) = &mut region.kind else {
        return false;
    };
    let Some(cell) = table.rows.get_mut(row).and_then(|row| row.get_mut(column)) else {
        return false;
    };
    if *cell == value {
        return false;
    }
    *cell = value;
    true
}

/// Rename a table column header (must be a unique valid identifier).
pub fn set_table_column_name(
    worksheet: &mut Worksheet,
    id: u64,
    column: usize,
    name: &str,
) -> bool {
    let trimmed = name.trim();
    if !is_valid_identifier(trimmed) {
        return false;
    }
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Table(table) = &mut region.kind else {
        return false;
    };
    if column >= table.columns.len() {
        return false;
    }
    if table
        .columns
        .iter()
        .enumerate()
        .any(|(index, col)| index != column && col.name == trimmed)
    {
        return false;
    }
    if table.columns[column].name == trimmed {
        return false;
    }
    table.columns[column].name = trimmed.to_string();
    true
}

/// Set or clear a table column's display unit header.
pub fn set_table_column_unit(
    worksheet: &mut Worksheet,
    id: u64,
    column: usize,
    unit: Option<&str>,
) -> bool {
    let normalized = unit
        .map(str::trim)
        .filter(|unit| !unit.is_empty())
        .map(str::to_string);
    if let Some(symbol) = &normalized
        && lookup_unit_info(symbol).is_none()
    {
        return false;
    }
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Table(table) = &mut region.kind else {
        return false;
    };
    let Some(col) = table.columns.get_mut(column) else {
        return false;
    };
    if col.unit == normalized {
        return false;
    }
    col.unit = normalized;
    true
}

/// Append a zero-filled row to an input table.
pub fn add_table_row(worksheet: &mut Worksheet, id: u64) -> bool {
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Table(table) = &mut region.kind else {
        return false;
    };
    if table.rows.len() >= TABLE_MAX_ROWS {
        return false;
    }
    table.rows.push(vec![0.0; table.columns.len()]);
    true
}

/// Remove row `row` from an input table (a table may be empty).
pub fn remove_table_row(worksheet: &mut Worksheet, id: u64, row: usize) -> bool {
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Table(table) = &mut region.kind else {
        return false;
    };
    if row >= table.rows.len() {
        return false;
    }
    table.rows.remove(row);
    true
}

/// Append a uniquely named zero-filled column to an input table.
pub fn add_table_column(worksheet: &mut Worksheet, id: u64) -> bool {
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Table(table) = &mut region.kind else {
        return false;
    };
    if table.columns.len() >= TABLE_MAX_COLUMNS {
        return false;
    }
    let mut index = table.columns.len() + 1;
    let name = loop {
        let candidate = format!("c{index}");
        if !table.columns.iter().any(|col| col.name == candidate) {
            break candidate;
        }
        index += 1;
    };
    table.columns.push(TableColumn { name, unit: None });
    for row in &mut table.rows {
        row.push(0.0);
    }
    true
}

/// Remove column `column` from an input table, keeping at least one column.
pub fn remove_table_column(worksheet: &mut Worksheet, id: u64, column: usize) -> bool {
    let Some(region) = worksheet.region_mut(id) else {
        return false;
    };
    let RegionKind::Table(table) = &mut region.kind else {
        return false;
    };
    if table.columns.len() <= 1 || column >= table.columns.len() {
        return false;
    }
    table.columns.remove(column);
    for row in &mut table.rows {
        if column < row.len() {
            row.remove(column);
        }
    }
    true
}

/// Convert each input-table column into a synthetic definition statement
/// (`name := [v0, v1, …]` with each value multiplied by the column unit when
/// present). Used by the evaluation engine and dependency extractor.
pub fn table_column_statements(table: &TableData) -> Vec<Statement> {
    let mut statements = Vec::with_capacity(table.columns.len());
    for (column, definition) in table.columns.iter().enumerate() {
        let elements: Vec<Expr> = table
            .rows
            .iter()
            .map(|row| {
                let value = row.get(column).copied().unwrap_or(0.0);
                let number = Expr::Number(if value.is_finite() { value } else { 0.0 });
                if let Some(unit) = definition
                    .unit
                    .as_deref()
                    .map(str::trim)
                    .filter(|unit| !unit.is_empty())
                    && lookup_unit_info(unit).is_some()
                {
                    Expr::Binary {
                        op: BinOp::Mul,
                        lhs: Box::new(number),
                        rhs: Box::new(Expr::Ident(unit.to_string())),
                    }
                } else {
                    number
                }
            })
            .collect();
        statements.push(Statement::Define {
            name: definition.name.clone(),
            expr: Expr::Vector(elements),
        });
    }
    statements
}

/// Find a top-level or nested region by id.
pub fn find_region(worksheet: &Worksheet, id: u64) -> Option<&Region> {
    fn search(regions: &[Region], id: u64) -> Option<&Region> {
        for region in regions {
            if region.id == id {
                return Some(region);
            }
            match &region.kind {
                RegionKind::Area(area) => {
                    if let Some(found) = search(&area.children, id) {
                        return Some(found);
                    }
                }
                RegionKind::SolveBlock(block) => {
                    for child in &block.children {
                        if child.region.id == id {
                            return Some(&child.region);
                        }
                        if let Some(found) = search(std::slice::from_ref(&child.region), id) {
                            return Some(found);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }
    search(worksheet.regions(), id)
}

/// Mutable lookup for a top-level or nested (area/solve-block) region.
pub fn find_region_mut(worksheet: &mut Worksheet, id: u64) -> Option<&mut Region> {
    fn search_inside(region: &mut Region, id: u64) -> Option<&mut Region> {
        if region.id == id {
            return Some(region);
        }
        match &mut region.kind {
            RegionKind::Area(area) => {
                for child in &mut area.children {
                    if let Some(found) = search_inside(child, id) {
                        return Some(found);
                    }
                }
            }
            RegionKind::SolveBlock(block) => {
                for child in &mut block.children {
                    if let Some(found) = search_inside(&mut child.region, id) {
                        return Some(found);
                    }
                }
            }
            _ => {}
        }
        None
    }
    let top = top_level_region_id(worksheet, id)?;
    if top == id {
        worksheet.region_mut(id)
    } else {
        let top_region = worksheet.region_mut(top)?;
        search_inside(top_region, id)
    }
}

/// Toggle `disable_calc` on exactly the selected top-level or nested region.
pub fn toggle_region_disable_calc(worksheet: &mut Worksheet, id: u64) -> Option<bool> {
    let region = find_region_mut(worksheet, id)?;
    region.disable_calc = !region.disable_calc;
    Some(region.disable_calc)
}

/// Toggle `show_border` on exactly the selected top-level or nested region,
/// keeping an area's two persisted border flags in sync.
pub fn toggle_region_show_border(worksheet: &mut Worksheet, id: u64) -> Option<bool> {
    let region = find_region_mut(worksheet, id)?;
    let next = !region.show_border;
    region.show_border = next;
    if let RegionKind::Area(area) = &mut region.kind {
        area.show_border = next;
    }
    Some(next)
}

/// Remove a top-level or nested (area/solve-block) region by id.
pub fn remove_region_anywhere(worksheet: &mut Worksheet, id: u64) -> Option<Region> {
    fn remove_inside(region: &mut Region, id: u64) -> Option<Region> {
        match &mut region.kind {
            RegionKind::Area(area) => {
                if let Some(index) = area.children.iter().position(|child| child.id == id) {
                    return Some(area.children.remove(index));
                }
                for child in &mut area.children {
                    if let Some(removed) = remove_inside(child, id) {
                        return Some(removed);
                    }
                }
            }
            RegionKind::SolveBlock(block) => {
                if let Some(index) = block
                    .children
                    .iter()
                    .position(|child| child.region.id == id)
                {
                    return Some(block.children.remove(index).region);
                }
                for child in &mut block.children {
                    if let Some(removed) = remove_inside(&mut child.region, id) {
                        return Some(removed);
                    }
                }
            }
            _ => {}
        }
        None
    }
    if worksheet.region(id).is_some() {
        return worksheet.remove_region(id);
    }
    let top = top_level_region_id(worksheet, id)?;
    let top_region = worksheet.region_mut(top)?;
    remove_inside(top_region, id)
}

/// Return the top-level region id containing `id` (or `id` itself).
pub fn top_level_region_id(worksheet: &Worksheet, id: u64) -> Option<u64> {
    fn contains(region: &Region, id: u64) -> bool {
        region.id == id
            || match &region.kind {
                RegionKind::Area(area) => area.children.iter().any(|child| contains(child, id)),
                RegionKind::SolveBlock(block) => block
                    .children
                    .iter()
                    .any(|child| contains(&child.region, id)),
                _ => false,
            }
    }
    worksheet
        .regions()
        .iter()
        .find(|region| contains(region, id))
        .map(|region| region.id)
}

/// Find ancestor collapsible areas containing region `id`, outermost first.
pub fn ancestor_areas(worksheet: &Worksheet, id: u64) -> Vec<u64> {
    fn search(regions: &[Region], id: u64, areas: &mut Vec<u64>, found: &mut bool) -> bool {
        for region in regions {
            if region.id == id {
                *found = true;
                return true;
            }
            if let RegionKind::Area(area) = &region.kind {
                areas.push(region.id);
                if search(&area.children, id, areas, found) {
                    return true;
                }
                areas.pop();
            }
        }
        false
    }
    let mut areas = Vec::new();
    let mut found = false;
    search(worksheet.regions(), id, &mut areas, &mut found);
    if found { areas } else { Vec::new() }
}

/// Expand every collapsed ancestor area containing `id`, returning `true` when
/// the document changed.
pub fn expand_ancestors_for_region(worksheet: &mut Worksheet, id: u64) -> bool {
    let ancestors = ancestor_areas(worksheet, id);
    let mut changed = false;
    for area_id in ancestors {
        if let Some(region) = worksheet.region_mut(area_id)
            && let RegionKind::Area(area) = &mut region.kind
            && area.collapsed
        {
            area.collapsed = false;
            changed = true;
        }
    }
    changed
}

/// Return page-local rectangles for all regions selected by a marquee.
pub fn regions_in_marquee(
    regions: impl IntoIterator<Item = (u64, usize, Rect)>,
    page: usize,
    marquee: Rect,
) -> Vec<u64> {
    regions
        .into_iter()
        .filter(|(_, region_page, rect)| {
            *region_page == page
                && rect.x < marquee.right()
                && rect.right() > marquee.x
                && rect.y < marquee.bottom()
                && rect.bottom() > marquee.y
        })
        .map(|(id, _, _)| id)
        .collect()
}

/// Decoded image payload in RGBA8 form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
    /// Pixel width.
    pub width: u32,
    /// Pixel height.
    pub height: u32,
    /// Row-major RGBA8 pixels.
    pub rgba: Vec<u8>,
}

/// Decode PNG or JPEG bytes to RGBA8 using the `image` crate.
pub fn decode_image_bytes(bytes: &[u8]) -> Result<DecodedImage, String> {
    if bytes.is_empty() {
        return Err("empty image payload".to_string());
    }
    let image =
        image::load_from_memory(bytes).map_err(|error| format!("image decode failed: {error}"))?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err("image has zero dimensions".to_string());
    }
    Ok(DecodedImage {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

/// Resolve an [`ImageSource`] to raw PNG/JPEG bytes.
pub fn image_source_bytes(
    source: &ImageSource,
    base_dir: Option<&Path>,
) -> Result<Vec<u8>, String> {
    match source {
        ImageSource::Embedded { base64, .. } => decode_base64(base64),
        ImageSource::Path(relative) => {
            let path = match base_dir {
                Some(dir) => dir.join(relative),
                None => Path::new(relative).to_path_buf(),
            };
            std::fs::read(&path)
                .map_err(|error| format!("cannot read image {}: {error}", path.display()))
        }
    }
}

/// Decode an [`ImageContent`] payload, returning bytes when decodable.
pub fn image_content_bytes(
    content: &ImageContent,
    base_dir: Option<&Path>,
) -> Result<Vec<u8>, String> {
    image_source_bytes(&content.source, base_dir)
}

/// Build [`ImageContent`] from PNG/JPEG bytes, clamped to `max_width` points
/// while preserving the source aspect ratio.
pub fn image_content_from_bytes(bytes: &[u8], max_width: f32) -> Result<ImageContent, String> {
    let format = detect_image_format(bytes)?;
    let decoded = decode_image_bytes(bytes)?;
    let natural_width = (decoded.width as f32) * 0.75;
    let natural_height = (decoded.height as f32) * 0.75;
    let max_width = if max_width.is_finite() && max_width > 0.0 {
        max_width
    } else {
        DEFAULT_IMAGE_SIZE_PT
    };
    let mut scale = if natural_width > max_width {
        max_width / natural_width
    } else {
        1.0
    };
    let mut width = natural_width * scale;
    let mut height = natural_height * scale;
    // Enlarge uniformly when the source is smaller than the minimum display
    // size so tiny PNG/JPEG icons keep their aspect ratio instead of stretching.
    if width < MIN_IMAGE_SIZE_PT || height < MIN_IMAGE_SIZE_PT {
        let up = (MIN_IMAGE_SIZE_PT / width.max(0.01)).max(MIN_IMAGE_SIZE_PT / height.max(0.01));
        scale *= up;
        width = natural_width * scale;
        height = natural_height * scale;
        if width > max_width {
            let cap = max_width / width.max(0.01);
            width *= cap;
            height *= cap;
        }
    }
    Ok(ImageContent {
        source: ImageSource::Embedded {
            format,
            base64: encode_base64(bytes),
        },
        display_width: width,
        display_height: height,
        preserve_aspect_ratio: true,
    })
}

/// Load a PNG/JPEG file into [`ImageContent`].
pub fn image_content_from_path(path: &Path, max_width: f32) -> Result<ImageContent, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("cannot read image {}: {error}", path.display()))?;
    image_content_from_bytes(&bytes, max_width)
}

fn detect_image_format(bytes: &[u8]) -> Result<ImageFormat, String> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        Ok(ImageFormat::Jpeg)
    } else {
        Err("image must be a PNG or JPEG file".to_string())
    }
}

/// Standard base64 encoding (no whitespace).
pub fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Strict standard base64 decoding (whitespace-free, padded).
pub fn decode_base64(text: &str) -> Result<Vec<u8>, String> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err("invalid base64 length".to_string());
    }
    let value = |byte: u8| -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some(u32::from(byte - b'A')),
            b'a'..=b'z' => Some(26 + u32::from(byte - b'a')),
            b'0'..=b'9' => Some(52 + u32::from(byte - b'0')),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (chunk_index, chunk) in bytes.chunks(4).enumerate() {
        let last = chunk_index + 1 == bytes.len() / 4;
        let pad = chunk.iter().filter(|byte| **byte == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return Err("invalid base64 padding".to_string());
        }
        let mut triple = 0u32;
        let mut seen_pad = false;
        for (index, &byte) in chunk.iter().enumerate() {
            triple <<= 6;
            if byte == b'=' {
                if index < 2 {
                    return Err("invalid base64 padding".to_string());
                }
                seen_pad = true;
                continue;
            }
            if seen_pad {
                return Err("invalid base64 padding".to_string());
            }
            let Some(six) = value(byte) else {
                return Err("invalid base64 character".to_string());
            };
            triple |= six;
        }
        out.push(((triple >> 16) & 0xFF) as u8);
        if pad < 2 {
            out.push(((triple >> 8) & 0xFF) as u8);
        }
        if pad < 1 {
            out.push((triple & 0xFF) as u8);
        }
    }
    Ok(out)
}

/// Construct a `PageLayout` list reference helper for tests and callers that
/// only hold raw page dimensions.
pub fn page_layouts_for(pages: &[mathcrab_document::Page]) -> Vec<PageLayout> {
    crate::domain::page_layouts(pages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{Expr, Statement};
    use mathcrab_document::{ImageFormat, ImageSource};

    fn sample_sheet() -> Worksheet {
        Worksheet::new("regions")
    }

    #[test]
    fn collapsible_area_layout_pulls_and_pushes_below_regions() {
        let mut ws = sample_sheet();
        let area = insert_collapsible_area(&mut ws, 0, Position { x: 72.0, y: 72.0 }).unwrap();
        append_area_child(
            &mut ws,
            area,
            Position { x: 16.0, y: 28.0 },
            RegionKind::Math(Statement::Define {
                name: "x".into(),
                expr: Expr::Number(5.0),
            }),
        )
        .unwrap();
        let below = ws.add(
            Position { x: 72.0, y: 240.0 },
            RegionKind::Text("below".into()),
        );
        let measured = BTreeMap::from([
            (
                area,
                DisplaySize {
                    width: 468.0,
                    height: 100.0,
                },
            ),
            (
                below,
                DisplaySize {
                    width: 120.0,
                    height: 24.0,
                },
            ),
        ]);
        let layout = compute_layout(&ws, &measured, Margins::uniform(72.0));
        let area_visual = layout.area(area).unwrap();
        assert!(!area_visual.collapsed);
        assert!(area_visual.expanded_height >= AREA_HEADER_HEIGHT_PT);
        assert_eq!(layout.placement(below).unwrap().pos.y, 240.0);

        assert_eq!(toggle_area_collapsed(&mut ws, area), Some(true));
        let collapsed = compute_layout(&ws, &measured, Margins::uniform(72.0));
        let visual = collapsed.area(area).unwrap();
        let delta = visual.expanded_height - visual.collapsed_height;
        assert!(delta > 0.0);
        assert_eq!(
            collapsed.placement(area).unwrap().bounds.height,
            AREA_HEADER_HEIGHT_PT
        );
        assert_eq!(collapsed.placement(below).unwrap().pos.y, 240.0 - delta);
        // Child is hidden but still placed in the layout.
        let child_placement = collapsed
            .placements
            .values()
            .find(|placement| placement.parent == Some(area))
            .unwrap();
        assert!(child_placement.hidden);
        assert_eq!(child_placement.pos.y, 72.0 + 28.0);

        assert_eq!(toggle_area_collapsed(&mut ws, area), Some(false));
        let expanded = compute_layout(&ws, &measured, Margins::uniform(72.0));
        assert_eq!(expanded.placement(below).unwrap().pos.y, 240.0);
    }

    #[test]
    fn area_border_and_lock_toggles_stay_in_sync() {
        let mut ws = sample_sheet();
        let id = insert_collapsible_area(&mut ws, 0, Position { x: 72.0, y: 72.0 }).unwrap();
        assert_eq!(toggle_area_border(&mut ws, id), Some(false));
        assert!(!ws.region(id).unwrap().show_border);
        assert_eq!(toggle_area_border(&mut ws, id), Some(true));
        assert!(ws.region(id).unwrap().show_border);
        assert_eq!(toggle_area_locked(&mut ws, id), Some(true));
        let RegionKind::Area(area) = &ws.region(id).unwrap().kind else {
            panic!("area");
        };
        assert!(area.locked);
    }

    #[test]
    fn insert_image_and_table_regions() {
        let mut ws = sample_sheet();
        let png = image_content_from_bytes(
            &decode_base64(
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
            )
            .unwrap(),
            120.0,
        )
        .unwrap();
        assert!(png.preserve_aspect_ratio);
        let image_id =
            insert_image(&mut ws, 0, Position { x: 72.0, y: 80.0 }, png.clone()).unwrap();
        assert_eq!(
            ws.region_size(image_id).unwrap().width,
            png.display_width.max(16.0)
        );
        assert!(resize_image_by(&mut ws, image_id, 40.0, 0.0));
        let RegionKind::Image(resized) = &ws.region(image_id).unwrap().kind else {
            panic!("image");
        };
        let ratio_before = png.display_width / png.display_height;
        let ratio_after = resized.display_width / resized.display_height;
        assert!((ratio_before - ratio_after).abs() < 1e-3);

        let table_id = insert_input_table(&mut ws, 0, Position { x: 72.0, y: 160.0 }).unwrap();
        assert_eq!(
            table_clone_for_edit(&ws, table_id).unwrap().columns.len(),
            2
        );
    }

    #[test]
    fn table_columns_define_vectors_and_support_grid_editing() {
        let mut ws = sample_sheet();
        let id = insert_input_table(&mut ws, 0, Position { x: 72.0, y: 72.0 }).unwrap();
        assert!(set_table_column_name(&mut ws, id, 0, "time"));
        assert!(!set_table_column_name(&mut ws, id, 0, "1bad"));
        assert!(!set_table_column_name(&mut ws, id, 1, "time"));
        assert!(set_table_column_unit(&mut ws, id, 0, Some("s")));
        assert!(!set_table_column_unit(&mut ws, id, 0, Some("nope")));
        assert!(set_table_cell(&mut ws, id, 1, 0, 2.5));
        assert!(!set_table_cell(&mut ws, id, 99, 0, 1.0));
        assert!(add_table_row(&mut ws, id));
        assert!(add_table_column(&mut ws, id));
        assert!(remove_table_row(&mut ws, id, 0));
        assert!(remove_table_column(&mut ws, id, 2));
        let table = table_clone_for_edit(&ws, id).unwrap();
        assert_eq!(table.columns.len(), 2);
        let statements = table_column_statements(&table);
        assert_eq!(statements.len(), table.columns.len());
        assert!(matches!(&statements[0], Statement::Define { name, .. } if name == "time"));
        assert!(remove_table_column(&mut ws, id, 1));
        assert!(!remove_table_column(&mut ws, id, 0));
        assert!(!set_table_column_name(&mut ws, id, 0, "bad name"));
    }

    #[test]
    fn solve_block_insertion_and_layout_use_three_editable_bands() {
        let mut ws = sample_sheet();
        let id = insert_solve_block(&mut ws, 0, Position { x: 72.0, y: 400.0 }).unwrap();
        let RegionKind::SolveBlock(block) = &ws.region(id).unwrap().kind else {
            panic!("solve block");
        };
        assert!(
            block.children.is_empty(),
            "a new solve block must not contain a hardcoded demo"
        );
        let layout = compute_layout(&ws, &BTreeMap::new(), Margins::uniform(72.0));
        let placement = layout.placement(id).unwrap();
        assert!(placement.bounds.width >= SOLVE_BLOCK_MIN_WIDTH_PT);
        assert!(placement.bounds.height >= 120.0);
        let visual = layout.solve_block(id).unwrap();
        assert_eq!(visual.bands.len(), 3);
        assert_eq!(visual.bands[0].role, SolveBlockRole::Guess);
        assert_eq!(visual.bands[1].role, SolveBlockRole::Constraint);
        assert_eq!(visual.bands[2].role, SolveBlockRole::Solver);
        assert_eq!(visual.bands[0].label, "Guess Values");
        assert_eq!(visual.bands[1].label, "Constraints");
        assert_eq!(visual.bands[2].label, "Solver");

        let guess = append_solve_block_child(
            &mut ws,
            id,
            SolveBlockRole::Guess,
            RegionKind::Math(Statement::Define {
                name: "x".into(),
                expr: Expr::Number(2.0),
            }),
        )
        .unwrap();
        let constraint = append_solve_block_child(
            &mut ws,
            id,
            SolveBlockRole::Constraint,
            RegionKind::Math(Statement::Evaluate(Expr::Compare {
                op: mathcrab_core::CompareOp::Eq,
                lhs: Box::new(Expr::Binary {
                    op: BinOp::Pow,
                    lhs: Box::new(Expr::Ident("x".into())),
                    rhs: Box::new(Expr::Number(2.0)),
                }),
                rhs: Box::new(Expr::Number(4.0)),
            })),
        )
        .unwrap();
        let solver = append_solve_block_child(
            &mut ws,
            id,
            SolveBlockRole::Solver,
            RegionKind::Math(Statement::Evaluate(Expr::Call {
                name: "Find".into(),
                args: vec![Expr::Ident("x".into())],
            })),
        )
        .unwrap();
        assert_eq!(
            solve_block_role_of(&ws, guess),
            Some((id, SolveBlockRole::Guess))
        );
        assert_eq!(
            solve_block_role_of(&ws, constraint),
            Some((id, SolveBlockRole::Constraint))
        );
        assert_eq!(
            solve_block_role_of(&ws, solver),
            Some((id, SolveBlockRole::Solver))
        );
        let measured = BTreeMap::from([
            (
                guess,
                DisplaySize {
                    width: 90.0,
                    height: 24.0,
                },
            ),
            (
                constraint,
                DisplaySize {
                    width: 110.0,
                    height: 24.0,
                },
            ),
            (
                solver,
                DisplaySize {
                    width: 80.0,
                    height: 24.0,
                },
            ),
        ]);
        let layout = compute_layout(&ws, &measured, Margins::uniform(72.0));
        let visual = layout.solve_block(id).unwrap();
        assert_eq!(visual.child_offsets.len(), 3);
        for child in [guess, constraint, solver] {
            assert_eq!(
                layout.placement(child).unwrap().parent,
                Some(id),
                "solve child must be laid out inside its block"
            );
        }
        let block = match &ws.region(id).unwrap().kind {
            RegionKind::SolveBlock(block) => block,
            _ => panic!("solve block"),
        };
        let sections = collect_sections(block);
        assert_eq!(sections.guesses.len(), 1);
        assert_eq!(sections.constraints.len(), 1);
        assert!(sections.solver.is_some());
    }

    #[test]
    fn ancestor_areas_expand_when_revealing_hidden_region() {
        let mut ws = sample_sheet();
        let area = insert_collapsible_area(&mut ws, 0, Position { x: 72.0, y: 72.0 }).unwrap();
        let child = append_area_child(
            &mut ws,
            area,
            Position { x: 16.0, y: 28.0 },
            RegionKind::Text("secret".into()),
        )
        .unwrap();
        assert!(set_area_collapsed(&mut ws, area, true));
        assert_eq!(ancestor_areas(&ws, child), vec![area]);
        assert!(find_region(&ws, child).is_some());
        assert!(expand_ancestors_for_region(&mut ws, child));
        let RegionKind::Area(area_data) = &ws.region(area).unwrap().kind else {
            panic!("area");
        };
        assert!(!area_data.collapsed);
    }

    #[test]
    fn base64_round_trips_and_rejects_bad_input() {
        for data in [b"".as_slice(), b"a", b"ab", b"abc", b"hello world"] {
            let encoded = encode_base64(data);
            assert_eq!(decode_base64(&encoded).unwrap(), data);
        }
        assert!(decode_base64("abc").is_err());
        assert!(decode_base64("****").is_err());
        assert!(decode_base64("AA=A").is_err());
    }

    #[test]
    fn marquee_intersection_respects_page_and_rect_overlap() {
        let rects = vec![
            (1, 0, Rect::new(10.0, 10.0, 50.0, 20.0)),
            (2, 0, Rect::new(100.0, 100.0, 40.0, 40.0)),
            (3, 1, Rect::new(10.0, 10.0, 50.0, 20.0)),
        ];
        let marquee = Rect::new(0.0, 0.0, 80.0, 40.0);
        assert_eq!(regions_in_marquee(rects, 0, marquee), vec![1]);
    }

    #[test]
    fn image_content_rejects_unknown_format_and_decodes_png() {
        let png = decode_base64(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
        )
        .unwrap();
        let decoded = decode_image_bytes(&png).unwrap();
        assert_eq!((decoded.width, decoded.height), (1, 1));
        assert_eq!(decoded.rgba.len(), 4);
        assert!(image_content_from_bytes(b"not an image", 100.0).is_err());
        let content = ImageContent {
            source: ImageSource::Embedded {
                format: ImageFormat::Png,
                base64: encode_base64(&png),
            },
            display_width: 20.0,
            display_height: 20.0,
            preserve_aspect_ratio: true,
        };
        assert_eq!(image_content_bytes(&content, None).unwrap(), png);
    }
}
