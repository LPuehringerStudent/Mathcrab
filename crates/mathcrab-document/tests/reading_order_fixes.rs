//! Regression tests for multi-page reading order (RFC 0002).

use mathcrab_document::{Position, RegionKind, Worksheet};

#[test]
fn reading_order_orders_pages_before_geometry() {
    let mut worksheet = Worksheet::new("pages");
    let first_page_low = worksheet.add(Position { x: 0.0, y: 500.0 }, RegionKind::Text("a".into()));
    let second_page_high = worksheet.add(Position { x: 0.0, y: 0.0 }, RegionKind::Text("b".into()));
    assert!(worksheet.set_region_page(second_page_high, 1));

    let order: Vec<u64> = worksheet
        .in_reading_order()
        .iter()
        .map(|region| region.id)
        .collect();
    assert_eq!(order, vec![first_page_low, second_page_high]);

    // Same-page geometry and stable tie order are preserved.
    let first_page_top = worksheet.add(Position { x: 0.0, y: 10.0 }, RegionKind::Text("c".into()));
    let first_page_tie = worksheet.add(Position { x: 0.0, y: 10.0 }, RegionKind::Text("d".into()));
    let order: Vec<u64> = worksheet
        .in_reading_order()
        .iter()
        .map(|region| region.id)
        .collect();
    assert_eq!(
        order,
        vec![
            first_page_top,
            first_page_tie,
            first_page_low,
            second_page_high
        ]
    );
}
