//! Mathcrab's own branding: app id, brand colours and the bundled raster art
//! (window icon, splash). Toolkit-free; [`crate::app`] uploads the decoded
//! images as textures. Sources and provenance are listed in `docs/assets.md`.

/// Application id; matches the freedesktop `.desktop` file in `packaging/linux/`.
pub const APP_ID: &str = "io.github.lpuehringerstudent.Mathcrab";

/// Brand orange (`#F26B1D`), the single accent colour of icons and UI.
pub const ACCENT: [u8; 3] = [0xF2, 0x6B, 0x1D];

/// 256 px app icon (PNG), rendered from `assets/branding/icon/mathcrab.svg`.
pub const APP_ICON_PNG: &[u8] = include_bytes!("../assets/branding/icon/mathcrab-256.png");

/// Splash and About artwork (PNG, 16:10), rendered from
/// `assets/branding/splash/splash.blend`. It holds only the logo; version and
/// status text are drawn on top at runtime.
pub const SPLASH_PNG: &[u8] = include_bytes!("../assets/branding/splash/splash.png");

/// UI font: Inter Regular (SIL OFL 1.1, see `assets/fonts/Inter-OFL.txt`),
/// a static instance subset to Latin, Greek, punctuation, arrows and maths
/// operators. Missing glyphs fall back to egui's bundled fonts.
pub const UI_FONT_TTF: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");

/// Fraction of the splash height, from the bottom, kept free of artwork for
/// runtime text.
pub const SPLASH_TEXT_STRIP: f32 = 0.16;

/// A decoded straight-alpha RGBA8 image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row-major RGBA bytes, `width * height * 4` long.
    pub rgba: Vec<u8>,
}

/// Decodes PNG bytes (such as [`APP_ICON_PNG`] or [`SPLASH_PNG`]).
///
/// # Errors
/// Returns the decoder message if the bytes are not a valid PNG.
pub fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|error| error.to_string())?
        .into_rgba8();
    Ok(RgbaImage {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

/// Text for the splash strip and About dialog, e.g. `"Version 0.1.0"`.
#[must_use]
pub fn version_line() -> String {
    format!("Version {}", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_pngs_decode() {
        let icon = decode_png(APP_ICON_PNG).expect("app icon decodes");
        assert_eq!((icon.width, icon.height), (256, 256));
        let splash = decode_png(SPLASH_PNG).expect("splash decodes");
        assert_eq!(splash.width * 10, splash.height * 16, "splash is 16:10");
        assert_eq!(
            splash.rgba.len(),
            (splash.width * splash.height * 4) as usize
        );
    }

    #[test]
    fn invalid_png_is_an_error() {
        assert!(decode_png(b"not a png").is_err());
    }
}
