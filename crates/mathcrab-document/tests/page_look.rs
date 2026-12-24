//! Paper color and grid lines of a worksheet in its files.

use mathcrab_document::{PagePresentation, Worksheet, worksheet_to_html};

#[test]
fn colors_are_read_with_and_without_opacity() {
    let read = PagePresentation::parse_background;
    assert_eq!(read("#f6faf6"), Some([0xf6, 0xfa, 0xf6]));
    assert_eq!(read("#FFF6FAF6"), Some([0xf6, 0xfa, 0xf6]));
    assert_eq!(read("#00000000"), Some([255, 255, 255]));
    for wrong in ["", "f6faf6", "#f6f", "#gggggg", "#ééé"] {
        assert_eq!(read(wrong), None, "{wrong}");
    }
}

#[test]
fn html_pages_have_the_paper_color() {
    let mut ws = Worksheet::new("Paper");
    assert!(!worksheet_to_html(&ws).contains(";background:"));
    ws.page_presentation.background = Some([0xfd, 0xf8, 0xec]);
    assert!(worksheet_to_html(&ws).contains(";background:#fdf8ec\""));
}
