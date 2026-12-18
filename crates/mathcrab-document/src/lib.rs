//! Worksheet model: a free-form page of positioned regions.
//!
//! Like Mathcad, regions are evaluated in reading order (top-to-bottom,
//! then left-to-right), independent of the order they were created in.

use mathcrab_core::Statement;

pub mod mcdx;

pub use mcdx::{McdxError, read_mcdx_bytes, read_mcdx_path, read_mcdx_reader};

/// Position of a region on the page, in points from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Position {
    pub x: f32,
    pub y: f32,
}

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

#[derive(Debug, Clone, Default)]
pub struct Worksheet {
    pub title: String,
    regions: Vec<Region>,
    next_id: u64,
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
}
