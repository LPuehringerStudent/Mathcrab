//! How the math of a block looks once its own format and the worksheet's are
//! combined.
//!
//! The canvas and the PDF export both measure through [`LookShaper`] and draw
//! runs with [`MathLook`], so a formatted block is the same in both. The layout
//! tree itself stays unformatted: its bold and italic still tell what a name
//! is.

use mathcrab_document::MathFormat;
use mathcrab_render::{LayoutStyle, Metrics, TextShaper, TextStyle, Width};

use crate::domain::{MATH_FONT_SIZE, REGION_PADDING};
use crate::render_bridge::Rect;
use crate::system_fonts::system_fonts;

/// Resolved look of the math in one block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MathLook {
    format: MathFormat,
}

impl MathLook {
    /// Look of a block with `block` as its own format.
    pub fn new(worksheet: &MathFormat, block: &MathFormat) -> Self {
        Self {
            format: block.over(worksheet),
        }
    }

    /// This look with everything `scale` times as large, for math that would
    /// not fit on the page otherwise.
    #[must_use]
    pub fn scaled(mut self, scale: f32) -> Self {
        self.format.font_size = Some(self.font_size() * scale);
        self
    }

    /// Font size of the block in points.
    pub fn font_size(&self) -> f32 {
        self.format.font_size.unwrap_or(MATH_FONT_SIZE)
    }

    /// Layout proportions at this font size.
    pub fn layout_style(&self) -> LayoutStyle {
        LayoutStyle::new(self.font_size())
    }

    /// Line below the formula of an underlined block that fills `block`.
    pub fn underline(&self, block: Rect) -> Option<Rect> {
        let thickness = self.font_size() * 0.06;
        (self.format.underline == Some(true)).then(|| {
            Rect::new(
                block.x + REGION_PADDING,
                block.bottom() - REGION_PADDING + thickness,
                block.width - 2.0 * REGION_PADDING,
                thickness,
            )
        })
    }

    /// The combined format behind this look.
    pub fn format(&self) -> &MathFormat {
        &self.format
    }

    /// Chosen color of the math, `None` for automatic.
    pub fn color(&self) -> Option<&str> {
        self.format.color.as_deref()
    }

    /// Color behind the block.
    pub fn highlight(&self) -> Option<&str> {
        self.format.highlight.as_deref()
    }

    /// Style a run is drawn in, given the style its kind of name has.
    pub fn text_style(&self, own: TextStyle) -> TextStyle {
        TextStyle {
            bold: own.bold || self.format.bold == Some(true),
            italic: own.italic || self.format.italic == Some(true),
        }
    }

    /// Family that draws `text` in `style`, or `None` for the math font.
    /// Operators and anything the family lacks stay in the math font.
    pub fn run_family(&self, text: &str, style: TextStyle) -> Option<&str> {
        let family = self.format.font_family.as_deref()?;
        let written = |ch: char| ch.is_alphanumeric() || ".,-− '′".contains(ch);
        if !text.chars().all(written) || !text.contains(char::is_alphanumeric) {
            return None;
        }
        let font = system_fonts().resolve(Some(family), style.bold, style.italic);
        let metrics = font.metrics()?;
        text.chars()
            .all(|ch| metrics.has_glyph(ch))
            .then_some(family)
    }

    /// `inner` with this look applied to what it measures.
    pub fn shaper<'a>(&'a self, inner: &'a dyn TextShaper) -> LookShaper<'a> {
        LookShaper { look: self, inner }
    }
}

/// Measures runs in the font and style of a [`MathLook`].
#[derive(Clone, Copy)]
pub struct LookShaper<'a> {
    look: &'a MathLook,
    inner: &'a dyn TextShaper,
}

impl std::fmt::Debug for LookShaper<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LookShaper")
            .field("look", self.look)
            .finish_non_exhaustive()
    }
}

impl TextShaper for LookShaper<'_> {
    fn measure(&self, text: &str, font_size: f32, style: TextStyle) -> Metrics {
        let style = self.look.text_style(style);
        let mut metrics = self.inner.measure(text, font_size, style);
        if let Some(family) = self.look.run_family(text, style) {
            let font = system_fonts().resolve(Some(family), style.bold, style.italic);
            if let Some(face) = font.metrics() {
                metrics.width = Width(face.measure_width(text, font_size));
            }
        }
        metrics
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::MathFontShaper;
    use crate::system_fonts::BUNDLED_SERIF_FAMILY;

    fn look(format: MathFormat) -> MathLook {
        MathLook::new(&MathFormat::default(), &format)
    }

    #[test]
    fn plain_math_keeps_the_built_in_look() {
        let look = MathLook::default();
        assert_eq!(look.font_size(), MATH_FONT_SIZE);
        assert_eq!(look.run_family("x", TextStyle::ITALIC), None);
        assert_eq!(
            look.shaper(&MathFontShaper)
                .measure("x", 12.0, TextStyle::ITALIC),
            MathFontShaper.measure("x", 12.0, TextStyle::ITALIC)
        );
    }

    #[test]
    fn emphasis_adds_to_the_style_of_a_name() {
        let bold = look(MathFormat {
            bold: Some(true),
            ..MathFormat::default()
        });
        assert_eq!(bold.text_style(TextStyle::ITALIC), TextStyle::BOLD_ITALIC);
        assert_eq!(bold.text_style(TextStyle::NORMAL), TextStyle::BOLD);
        let wide = bold
            .shaper(&MathFontShaper)
            .measure("mass", 12.0, TextStyle::NORMAL);
        assert_eq!(wide, MathFontShaper.measure("mass", 12.0, TextStyle::BOLD));
    }

    #[test]
    fn a_family_draws_names_but_not_operators() {
        let serif = look(MathFormat {
            font_family: Some(BUNDLED_SERIF_FAMILY.into()),
            ..MathFormat::default()
        });
        for (text, own_font) in [("mass", true), ("12.5", true), ("+", false), ("(", false)] {
            let family = serif.run_family(text, TextStyle::NORMAL);
            assert_eq!(family.is_some(), own_font, "{text}");
        }
    }
}
