//! Literal underscores in imported identifiers stay literal.

use mathcrab_core::Expr;
use mathcrab_render::{LayoutBox, LayoutStyle, layout};

#[test]
fn literal_underscore_word_is_not_a_subscript() {
    let laid_out = layout(
        &Expr::Ident("Experimental_Data".into()),
        &LayoutStyle::default(),
    );
    match laid_out {
        LayoutBox::Text(text) => assert_eq!(text.text, "Experimental_Data"),
        other => panic!("expected literal text, got {other:?}"),
    }
    let subscript = layout(&Expr::Ident("S_ry".into()), &LayoutStyle::default());
    assert!(matches!(subscript, LayoutBox::Subscript(_)));
}
