//! Mathcrab's UI icon set (`assets/icons/*.svg`) and a toolkit-free
//! rasteriser.
//!
//! Icons are line drawings on a 24×24 grid whose base strokes use
//! `currentColor`; [`rasterize`] substitutes the theme's text colour so one
//! SVG serves light and dark themes. Accents keep the brand orange. Style
//! rules for new icons are in `docs/assets.md`.

use resvg::{tiny_skia, usvg};

macro_rules! icons {
    ($($variant:ident => $file:literal),+ $(,)?) => {
        /// One icon of the bundled set.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon {
            $(
                #[doc = concat!("`assets/icons/", $file, ".svg`")]
                $variant,
            )+
        }

        impl Icon {
            /// Every icon, in declaration order.
            pub const ALL: &'static [Icon] = &[$(Icon::$variant),+];

            /// File stem in `assets/icons/`.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self { $(Icon::$variant => $file),+ }
            }

            /// SVG source.
            #[must_use]
            pub const fn svg(self) -> &'static str {
                match self {
                    $(Icon::$variant => include_str!(concat!("../assets/icons/", $file, ".svg"))),+
                }
            }
        }
    };
}

icons! {
    FileNew => "file-new",
    FileOpen => "file-open",
    Save => "save",
    SaveAs => "save-as",
    ExportPdf => "export-pdf",
    Print => "print",
    Undo => "undo",
    Redo => "redo",
    Duplicate => "duplicate",
    Delete => "delete",
    ZoomIn => "zoom-in",
    ZoomOut => "zoom-out",
    PageSetup => "page-setup",
    PageAdd => "page-add",
    PageRemove => "page-remove",
    PagePrev => "page-prev",
    PageNext => "page-next",
    MathRegion => "math-region",
    TextRegion => "text-region",
    Define => "define",
    Evaluate => "evaluate",
    Calculate => "calculate",
    Matrix => "matrix",
    Integral => "integral",
    Sum => "sum",
    Units => "units",
    PlotXy => "plot-xy",
    Help => "help",
    Keyboard => "keyboard",
    Preferences => "preferences",
    History => "history",
    Theme => "theme",
}

/// A rasterised icon: premultiplied RGBA8, `size × size` pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconRaster {
    /// Edge length in pixels.
    pub size: u32,
    /// Row-major premultiplied RGBA bytes.
    pub rgba_premultiplied: Vec<u8>,
}

/// Renders `icon` at `size` pixels with `current_color` (straight RGBA) for
/// the base strokes.
///
/// # Errors
/// Returns a message if the size is zero or the SVG fails to parse (the
/// bundled set is covered by tests).
pub fn rasterize(icon: Icon, size: u32, current_color: [u8; 4]) -> Result<IconRaster, String> {
    let [r, g, b, a] = current_color;
    let color = format!("#{r:02X}{g:02X}{b:02X}");
    let mut source = icon.svg().replace("currentColor", &color);
    if a < 255 {
        // Base-colour alpha applies to the whole icon (used for muted states).
        source = source.replacen(
            "<svg ",
            &format!("<svg opacity=\"{:.3}\" ", f32::from(a) / 255.0),
            1,
        );
    }
    let tree = usvg::Tree::from_str(&source, &usvg::Options::default(), &Default::default())
        .map_err(|error| format!("icon {}: {error}", icon.name()))?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size)
        .ok_or_else(|| "icon size must be non-zero".to_owned())?;
    let view = tree.size();
    let transform =
        tiny_skia::Transform::from_scale(size as f32 / view.width(), size as f32 / view.height());
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Ok(IconRaster {
        size,
        rgba_premultiplied: pixmap.take(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opaque_pixels(raster: &IconRaster) -> impl Iterator<Item = &[u8; 4]> {
        raster
            .rgba_premultiplied
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 200)
    }

    #[test]
    fn every_icon_renders_with_ink() {
        for &icon in Icon::ALL {
            let raster = rasterize(icon, 32, [20, 20, 20, 255]).expect("renders");
            assert_eq!(raster.rgba_premultiplied.len(), 32 * 32 * 4);
            assert!(
                opaque_pixels(&raster).count() > 20,
                "{} is empty",
                icon.name()
            );
        }
    }

    #[test]
    fn current_color_follows_theme_and_accent_stays_orange() {
        let light = rasterize(Icon::Save, 48, [255, 255, 255, 255]).expect("renders");
        assert!(opaque_pixels(&light).any(|px| px[0] > 240 && px[1] > 240 && px[2] > 240));
        // The accent arrow keeps the brand orange regardless of theme colour.
        assert!(opaque_pixels(&light).any(|px| px[0] > 200 && px[1] < 140 && px[2] < 80));
    }

    #[test]
    fn icon_sources_follow_style_rules() {
        for &icon in Icon::ALL {
            let svg = icon.svg();
            assert!(svg.contains(r#"viewBox="0 0 24 24""#), "{}", icon.name());
            assert!(svg.contains(r#"stroke="currentColor""#), "{}", icon.name());
            assert!(!svg.contains("<text"), "{} uses text", icon.name());
        }
    }

    #[test]
    fn zero_size_is_an_error() {
        assert!(rasterize(Icon::Help, 0, [0, 0, 0, 255]).is_err());
    }
}
