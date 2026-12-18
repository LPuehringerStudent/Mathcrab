//! Worksheet model: a free-form page of positioned regions.
//!
//! Like Mathcad, regions are evaluated in reading order (top-to-bottom,
//! then left-to-right), independent of the order they were created in.
//!
//! Native `.mcrab` save/load is provided by [`mcrab`]; read-only `.mcdx`
//! import is provided by [`mcdx`].

use std::collections::BTreeMap;

use mathcrab_core::Statement;

pub mod mcdx;
pub mod mcrab;

pub use mcdx::{McdxError, read_mcdx_bytes, read_mcdx_path, read_mcdx_reader};
pub use mcrab::{
    FORMAT_NAME, FORMAT_VERSION, MAX_AST_DEPTH, MAX_FILE_BYTES, MAX_JSON_DEPTH, MAX_METADATA_BYTES,
    MAX_PAGE_DIMENSION_PT, MAX_REGIONS, MAX_SUPPORTED_VERSION, McrabError, from_mcrab_bytes,
    from_mcrab_str, read_mcrab_path, read_mcrab_reader, to_mcrab_bytes, to_mcrab_string,
    write_mcrab_path,
};

/// Default page width in points (US Letter).
pub const DEFAULT_PAGE_WIDTH_PT: f32 = 612.0;

/// Default page height in points (US Letter).
pub const DEFAULT_PAGE_HEIGHT_PT: f32 = 792.0;

/// Position of a region on the page, in points from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Position {
    /// Horizontal offset in points from the page's left edge.
    pub x: f32,
    /// Vertical offset in points from the page's top edge.
    pub y: f32,
}

/// Optional explicit region size in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    /// Region width in points; finite and positive.
    pub width: f32,
    /// Region height in points; finite and positive.
    pub height: f32,
}

/// Geometry of one worksheet page in points, measured from the top-left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Page {
    /// Page width in points; finite and positive.
    pub width: f32,
    /// Page height in points; finite and positive.
    pub height: f32,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            width: DEFAULT_PAGE_WIDTH_PT,
            height: DEFAULT_PAGE_HEIGHT_PT,
        }
    }
}

/// Preferred display unit system stored in worksheet settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnitSystem {
    /// SI units.
    #[default]
    Si,
    /// US customary units.
    Us,
    /// CGS units.
    Cgs,
}

/// Worksheet-wide presentation settings persisted in `.mcrab` files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Preferred display unit system.
    pub unit_system: UnitSystem,
    /// Whether displayed results include their units.
    pub show_units: bool,
    /// Number of significant digits used when displaying numeric results (`1..=15`).
    pub precision: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            unit_system: UnitSystem::Si,
            show_units: true,
            precision: 4,
        }
    }
}

/// Free-form provenance/annotation map preserved by `.mcrab` save/load.
///
/// Values are any valid JSON value; keys are sorted in canonical output.
pub type Metadata = serde_json::Map<String, serde_json::Value>;

#[derive(Debug, Clone, PartialEq)]
pub enum RegionKind {
    Math(Statement),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub id: u64,
    pub pos: Position,
    pub kind: RegionKind,
}

/// A worksheet document.
///
/// The model always has at least one [`Page`] when created through
/// [`Worksheet::new`]/[`Worksheet::default`]. Region order is insertion order;
/// reading order is derived from geometry and never persisted.
#[derive(Debug, Clone, PartialEq)]
pub struct Worksheet {
    /// Worksheet title; may be empty and is never trimmed.
    pub title: String,
    /// Page geometry; the index is the page number used by regions.
    pub pages: Vec<Page>,
    /// Worksheet-wide presentation settings.
    pub settings: Settings,
    /// Free-form provenance/annotation map; omitted from canonical output when empty.
    pub metadata: Metadata,
    pub(crate) region_sizes: BTreeMap<u64, Size>,
    pub(crate) region_pages: BTreeMap<u64, usize>,
    pub(crate) regions: Vec<Region>,
    pub(crate) next_id: u64,
}

impl Default for Worksheet {
    fn default() -> Self {
        Self {
            title: String::new(),
            pages: vec![Page::default()],
            settings: Settings::default(),
            metadata: Metadata::new(),
            region_sizes: BTreeMap::new(),
            region_pages: BTreeMap::new(),
            regions: Vec::new(),
            next_id: 0,
        }
    }
}

impl Worksheet {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn add(&mut self, pos: Position, kind: RegionKind) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.regions.push(Region { id, pos, kind });
        id
    }

    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// Optional explicit size attached to the region with `id`, if any.
    pub fn region_size(&self, id: u64) -> Option<Size> {
        self.region_sizes.get(&id).copied()
    }

    /// Set or clear the optional explicit size of an existing region.
    ///
    /// Returns `false` if no region with `id` exists.
    pub fn set_region_size(&mut self, id: u64, size: Option<Size>) -> bool {
        if !self.regions.iter().any(|region| region.id == id) {
            return false;
        }
        match size {
            Some(size) => {
                self.region_sizes.insert(id, size);
            }
            None => {
                self.region_sizes.remove(&id);
            }
        }
        true
    }

    /// Zero-based page index of the region with `id`, if it exists.
    pub fn region_page(&self, id: u64) -> Option<usize> {
        self.regions
            .iter()
            .find(|region| region.id == id)
            .map(|_| self.region_pages.get(&id).copied().unwrap_or(0))
    }

    /// Move an existing region to a zero-based page index.
    ///
    /// Returns `false` if no region with `id` exists.
    pub fn set_region_page(&mut self, id: u64, page: usize) -> bool {
        if !self.regions.iter().any(|region| region.id == id) {
            return false;
        }
        if page == 0 {
            self.region_pages.remove(&id);
        } else {
            self.region_pages.insert(id, page);
        }
        true
    }

    /// Regions in evaluation order.
    pub fn in_reading_order(&self) -> Vec<&Region> {
        let mut v: Vec<&Region> = self.regions.iter().collect();
        v.sort_by(|a, b| {
            a.pos
                .y
                .total_cmp(&b.pos.y)
                .then(a.pos.x.total_cmp(&b.pos.x))
        });
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_order_is_top_down_then_left_right() {
        let mut ws = Worksheet::new("t");
        let c = ws.add(Position { x: 0.0, y: 50.0 }, RegionKind::Text("c".into()));
        let b = ws.add(Position { x: 100.0, y: 0.0 }, RegionKind::Text("b".into()));
        let a = ws.add(Position { x: 0.0, y: 0.0 }, RegionKind::Text("a".into()));
        let order: Vec<u64> = ws.in_reading_order().iter().map(|r| r.id).collect();
        assert_eq!(order, vec![a, b, c]);
    }

    #[test]
    fn region_metadata_helpers_track_existing_ids() {
        let mut ws = Worksheet::new("t");
        let id = ws.add(Position::default(), RegionKind::Text("x".into()));
        assert_eq!(ws.region_page(id), Some(0));
        assert!(ws.set_region_page(id, 2));
        assert_eq!(ws.region_page(id), Some(2));
        assert!(!ws.set_region_page(99, 1));
        let size = Size {
            width: 10.0,
            height: 20.0,
        };
        assert!(ws.set_region_size(id, Some(size)));
        assert_eq!(ws.region_size(id), Some(size));
        assert!(ws.set_region_size(id, None));
        assert_eq!(ws.region_size(id), None);
        assert!(!ws.set_region_size(99, Some(size)));
    }
}
