//! Faces, glyph metrics and text shaping for PDF export.
//!
//! Parsing and hashing the bundled fonts takes longer than drawing a page, so
//! they are loaded once per thread and shared by every export.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use krilla::Document as PdfDocument;
use krilla::geom::Point as PdfPoint;
use krilla::surface::Surface;
use krilla::text::{Font, GlyphId, KrillaGlyph, TextDirection};
use rustybuzz::{Direction, Script, ShapePlan, UnicodeBuffer, script};

use crate::export::{
    ExportError, FONT_BOLD_BYTES, FONT_ITALIC_BYTES, FONT_REGULAR_BYTES, MATH_FALLBACK_BYTES,
    MATH_FONT_BOLD_BYTES, MATH_FONT_BOLD_ITALIC_BYTES, MATH_FONT_ITALIC_BYTES,
    MATH_FONT_REGULAR_BYTES,
};
use crate::system_fonts::{FaceMetrics, ResolvedFont, system_fonts};

/// A bundled face that stays parsed between text runs.
pub(crate) struct BundledFace {
    font: Font,
    metrics: FaceMetrics<'static>,
    shaper: Shaper,
}

impl BundledFace {
    fn load(bytes: &'static [u8], face: &'static str) -> Result<Self, ExportError> {
        let unavailable = || ExportError::FontUnavailable { face };
        Ok(Self {
            font: Font::new(bytes.into(), 0).ok_or_else(unavailable)?,
            metrics: FaceMetrics::parse(bytes)
                .ok_or_else(unavailable)?
                .with_ascii_table(),
            shaper: Shaper::new(bytes).ok_or_else(unavailable)?,
        })
    }

    pub(crate) fn metrics(&self) -> &FaceMetrics<'static> {
        &self.metrics
    }

    /// Draw `text` in one line, starting at the baseline point `start`.
    pub(crate) fn draw(&self, surface: &mut Surface<'_>, start: PdfPoint, size: f32, text: &str) {
        let glyphs = self.shaper.shape(text, self.font.units_per_em());
        surface.draw_glyphs(start, &glyphs, self.font.clone(), text, size, false);
    }
}

/// Text properties a shaping plan depends on.
type PlanKey = (Direction, Option<Script>);

/// Shapes text exactly like `krilla`'s `draw_text`, which parses the whole
/// font again for every run.
struct Shaper {
    face: rustybuzz::Face<'static>,
    plans: RefCell<Vec<(PlanKey, Rc<ShapePlan>)>>,
}

impl Shaper {
    fn new(bytes: &'static [u8]) -> Option<Self> {
        Some(Self {
            face: rustybuzz::Face::from_slice(bytes, 0)?,
            plans: RefCell::default(),
        })
    }

    fn plan(&self, key: PlanKey) -> Rc<ShapePlan> {
        let mut plans = self.plans.borrow_mut();
        if let Some((_, plan)) = plans.iter().find(|(known, _)| *known == key) {
            return plan.clone();
        }
        let plan = Rc::new(ShapePlan::new(&self.face, key.0, key.1, None, &[]));
        plans.push((key, plan.clone()));
        plan
    }

    fn shape(&self, text: &str, units_per_em: f32) -> Vec<KrillaGlyph> {
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let direction = buffer.direction();
        let script = Some(buffer.script()).filter(|script| *script != script::UNKNOWN);
        let shaped =
            rustybuzz::shape_with_plan(&self.face, &self.plan((direction, script)), buffer);
        let infos = shaped.glyph_infos();
        let forward = matches!(direction, Direction::LeftToRight | Direction::TopToBottom);
        infos
            .iter()
            .zip(shaped.glyph_positions())
            .enumerate()
            .map(|(index, (info, position))| {
                // The cluster ends where the next one in text order starts.
                let other = |glyph: &&rustybuzz::GlyphInfo| glyph.cluster != info.cluster;
                let next = if forward {
                    infos[index + 1..].iter().find(other)
                } else {
                    infos[..index].iter().rev().find(other)
                };
                let end = next.map_or(text.len(), |glyph| glyph.cluster as usize);
                KrillaGlyph::new(
                    GlyphId::new(info.glyph_id),
                    position.x_advance as f32 / units_per_em,
                    position.x_offset as f32 / units_per_em,
                    position.y_offset as f32 / units_per_em,
                    position.y_advance as f32 / units_per_em,
                    info.cluster as usize..end,
                    None,
                )
            })
            .collect()
    }
}

/// Font faces shared by every page of one export.
///
/// UI/text/plot chrome uses Liberation Sans while math regions use Liberation
/// Serif (regular, italic, bold, bold-italic) so PDF output matches the
/// on-screen Mathcad typography.
pub(crate) struct PdfFonts {
    regular: BundledFace,
    italic: BundledFace,
    bold: BundledFace,
    math_regular: BundledFace,
    math_italic: BundledFace,
    math_bold: BundledFace,
    math_bold_italic: BundledFace,
    math_fallback: BundledFace,
    /// Faces chosen by text runs, loaded when a run first uses them.
    text_faces: RefCell<HashMap<TextFaceKey, Rc<PdfTextFace>>>,
}

/// Requested family, bold and italic.
type TextFaceKey = (Option<String>, bool, bool);

/// The face that draws the text runs of one requested family and style.
pub(crate) struct PdfTextFace {
    source: TextFaceSource,
    pub(crate) resolved: ResolvedFont,
}

enum TextFaceSource {
    Bundled(Box<BundledFace>),
    Installed(Font),
}

impl PdfTextFace {
    fn load(family: Option<&str>, bold: bool, italic: bool) -> Option<Self> {
        let resolved = system_fonts().resolve(family, bold, italic);
        if let Some(bytes) = resolved.bundled_bytes() {
            return Some(Self {
                source: TextFaceSource::Bundled(Box::new(BundledFace::load(bytes, "text").ok()?)),
                resolved,
            });
        }
        let axes: Vec<_> = resolved
            .weight_axis
            .map(|weight| (krilla::text::Tag::new(b"wght"), weight))
            .into_iter()
            .collect();
        let font = Font::new_variable(resolved.data.clone().into(), resolved.index, &axes)?;
        (resolved.metrics().is_some() && can_embed(&font)).then_some(Self {
            source: TextFaceSource::Installed(font),
            resolved,
        })
    }
}

/// Whether `krilla` can write `font`. It reports a damaged or unsupported font
/// only when the finished document is serialized, which would lose the whole
/// export, so try each font alone first.
fn can_embed(font: &Font) -> bool {
    let mut document = PdfDocument::new();
    let mut page = document.start_page();
    let mut surface = page.surface();
    draw_installed(&mut surface, font, PdfPoint::from_xy(0.0, 0.0), 12.0, "Aa1");
    surface.finish();
    page.finish();
    document.finish().is_ok()
}

fn draw_installed(surface: &mut Surface<'_>, font: &Font, start: PdfPoint, size: f32, text: &str) {
    surface.draw_text(start, font.clone(), size, text, false, TextDirection::Auto);
}

/// Part of a text run that one face draws.
pub(crate) struct TextChunk<'a> {
    pub(crate) text: &'a str,
    source: ChunkSource<'a>,
}

#[derive(Clone)]
enum ChunkSource<'a> {
    Bundled(&'a BundledFace),
    Installed(&'a Font, Box<FaceMetrics<'a>>),
}

impl ChunkSource<'_> {
    fn has_glyph(&self, ch: char) -> bool {
        match self {
            Self::Bundled(face) => face.metrics.has_glyph(ch),
            Self::Installed(_, metrics) => metrics.has_glyph(ch),
        }
    }
}

impl TextChunk<'_> {
    pub(crate) fn width(&self, font_size: f32) -> f32 {
        match &self.source {
            ChunkSource::Bundled(face) => face.metrics.measure_width(self.text, font_size),
            ChunkSource::Installed(_, metrics) => metrics.measure_width(self.text, font_size),
        }
    }

    pub(crate) fn draw(&self, surface: &mut Surface<'_>, start: PdfPoint, size: f32) {
        match &self.source {
            ChunkSource::Bundled(face) => face.draw(surface, start, size, self.text),
            ChunkSource::Installed(font, _) => {
                draw_installed(surface, font, start, size, self.text);
            }
        }
    }
}

impl PdfFonts {
    /// The fonts of this thread, loaded on first use.
    pub(crate) fn shared() -> Result<Rc<Self>, ExportError> {
        thread_local! {
            static FONTS: RefCell<Option<Rc<PdfFonts>>> = const { RefCell::new(None) };
        }
        FONTS.with_borrow_mut(|fonts| {
            if let Some(fonts) = fonts {
                return Ok(fonts.clone());
            }
            Ok(fonts.insert(Rc::new(Self::load()?)).clone())
        })
    }

    fn load() -> Result<Self, ExportError> {
        Ok(Self {
            regular: BundledFace::load(FONT_REGULAR_BYTES, "regular")?,
            italic: BundledFace::load(FONT_ITALIC_BYTES, "italic")?,
            bold: BundledFace::load(FONT_BOLD_BYTES, "bold")?,
            math_regular: BundledFace::load(MATH_FONT_REGULAR_BYTES, "math regular")?,
            math_italic: BundledFace::load(MATH_FONT_ITALIC_BYTES, "math italic")?,
            math_bold: BundledFace::load(MATH_FONT_BOLD_BYTES, "math bold")?,
            math_bold_italic: BundledFace::load(MATH_FONT_BOLD_ITALIC_BYTES, "math bold italic")?,
            math_fallback: BundledFace::load(MATH_FALLBACK_BYTES, "math fallback")?,
            text_faces: RefCell::default(),
        })
    }

    /// Face for a text run, falling back to the bundled sans face when the
    /// chosen font cannot be embedded.
    pub(crate) fn text_face(
        &self,
        family: Option<&str>,
        bold: bool,
        italic: bool,
    ) -> Rc<PdfTextFace> {
        self.text_faces
            .borrow_mut()
            .entry((family.map(str::to_owned), bold, italic))
            .or_insert_with(|| {
                Rc::new(
                    PdfTextFace::load(family, bold, italic)
                        .or_else(|| PdfTextFace::load(None, bold, italic))
                        .expect("bundled text faces are embeddable"),
                )
            })
            .clone()
    }

    /// Split `text` into runs drawn by `face` or, for characters it lacks, by
    /// a bundled font, as the canvas does.
    pub(crate) fn text_chunks<'a>(
        &'a self,
        face: &'a PdfTextFace,
        text: &'a str,
    ) -> Vec<TextChunk<'a>> {
        let primary = match &face.source {
            TextFaceSource::Bundled(face) => ChunkSource::Bundled(face),
            TextFaceSource::Installed(font) => ChunkSource::Installed(
                font,
                Box::new(
                    face.resolved
                        .metrics()
                        .unwrap_or_else(|| self.regular.metrics.clone()),
                ),
            ),
        };
        let chain = [
            primary,
            ChunkSource::Bundled(&self.regular),
            ChunkSource::Bundled(&self.math_fallback),
        ];
        let mut chunks: Vec<(usize, Range<usize>)> = Vec::new();
        for (start, ch) in text.char_indices() {
            let end = start + ch.len_utf8();
            let choice = chain
                .iter()
                .position(|source| source.has_glyph(ch))
                .unwrap_or(0);
            match chunks.last_mut() {
                Some((last, range)) if *last == choice => range.end = end,
                _ => chunks.push((choice, start..end)),
            }
        }
        chunks
            .into_iter()
            .map(|(choice, range)| TextChunk {
                text: &text[range],
                source: chain[choice].clone(),
            })
            .collect()
    }

    /// Sans face for text and plot labels.
    pub(crate) fn sans(&self, italic: bool, bold: bool) -> &BundledFace {
        if bold {
            // Only regular, italic and bold sans faces are bundled for text
            // regions; bold-italic runs use the bold face.
            &self.bold
        } else if italic {
            &self.italic
        } else {
            &self.regular
        }
    }

    /// Serif face for math.
    pub(crate) fn math(&self, italic: bool, bold: bool) -> &BundledFace {
        match (bold, italic) {
            (true, true) => &self.math_bold_italic,
            (true, false) => &self.math_bold,
            (false, true) => &self.math_italic,
            (false, false) => &self.math_regular,
        }
    }

    /// Face for math symbols that the serif faces lack.
    pub(crate) fn math_fallback(&self) -> &BundledFace {
        &self.math_fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_uses_the_chosen_family_and_bundled_fallback_glyphs() {
        let fonts = PdfFonts::shared().expect("bundled fonts must load");
        let serif = fonts.text_face(Some("Liberation Serif"), false, false);
        assert_eq!(serif.resolved.family, "Liberation Serif");
        let missing = fonts.text_face(Some("No Such Font 123"), true, true);
        assert_eq!(missing.resolved.family, "Liberation Sans");

        // Liberation Serif has no `∇`; the bundled math font draws it.
        let chunks: Vec<&str> = fonts
            .text_chunks(&serif, "a∇b")
            .into_iter()
            .map(|chunk| chunk.text)
            .collect();
        assert_eq!(chunks.concat(), "a∇b");
        assert!(chunks.contains(&"∇"), "{chunks:?}");
    }

    /// One page with `text`, drawn by `krilla` itself or by the shared face.
    fn page(bytes: &'static [u8], text: &str, shared: bool) -> Vec<u8> {
        let face = BundledFace::load(bytes, "test").expect("bundled font");
        let start = PdfPoint::from_xy(20.0, 40.0);
        let mut document = PdfDocument::new();
        let mut page = document.start_page();
        let mut surface = page.surface();
        if shared {
            face.draw(&mut surface, start, 12.0, text);
        } else {
            draw_installed(&mut surface, &face.font, start, 12.0, text);
        }
        surface.finish();
        page.finish();
        document.finish().expect("valid PDF")
    }

    #[test]
    fn shared_faces_draw_the_same_glyphs_as_krilla() {
        for text in [
            "AV fi office 12.5",
            "e\u{301}a\u{308}\u{323}x",
            "Σ α·β",
            "שלום עולם",
            "= (…)",
            "a\u{200d}b",
        ] {
            for bytes in [FONT_REGULAR_BYTES, MATH_FONT_ITALIC_BYTES] {
                assert_eq!(page(bytes, text, true), page(bytes, text, false), "{text}");
            }
        }
    }
}
