//! Text metrics abstraction.
//!
//! The layout engine never touches fonts or shaping libraries. It asks a
//! [`TextShaper`] for the bounding metrics of a styled run, and the app
//! adapter supplies a font-backed implementation at paint time. The default
//! [`DeterministicShaper`] uses fixed per-character advances so tests and the
//! headless tooling get stable geometry without any font dependency.

use crate::geometry::{Baseline, Height, Metrics, Width};
use crate::tree::TextStyle;

/// Vertical and horizontal metrics provider for text runs.
///
/// Implementations receive the raw text, the requested font size in points
/// (already script-scaled by the layout engine) and the text style. Widths may
/// be fractional; the layout engine clamps negative or non-finite results so a
/// misbehaving shaper cannot poison a tree with invalid geometry.
pub trait TextShaper {
    /// Measure a single-line text run.
    ///
    /// `font_size` is in points. `baseline` in the returned metrics is measured
    /// downward from the top of the run.
    fn measure(&self, text: &str, font_size: f32, style: TextStyle) -> Metrics;
}

/// Font-free shaper with deterministic monospace-like metrics.
///
/// Each Unicode scalar value advances by `advance_ratio * font_size` points.
/// The vertical box has `ascent_ratio * font_size` above the baseline and
/// `descent_ratio * font_size` below it; the total height is therefore
/// `(ascent_ratio + descent_ratio) * font_size`.
///
/// Defaults: `advance_ratio = 0.6`, `ascent_ratio = 0.8`,
/// `descent_ratio = 0.2`. Style (`italic`, `bold`) does not change the
/// deterministic metrics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeterministicShaper {
    /// Horizontal advance per character as a fraction of the font size.
    pub advance_ratio: f32,
    /// Ascent above the baseline as a fraction of the font size.
    pub ascent_ratio: f32,
    /// Descent below the baseline as a fraction of the font size.
    pub descent_ratio: f32,
}

impl Default for DeterministicShaper {
    fn default() -> Self {
        Self {
            advance_ratio: 0.6,
            ascent_ratio: 0.8,
            descent_ratio: 0.2,
        }
    }
}

impl TextShaper for DeterministicShaper {
    fn measure(&self, text: &str, font_size: f32, _style: TextStyle) -> Metrics {
        let size = if font_size.is_finite() {
            font_size.max(0.0)
        } else {
            0.0
        };
        let advance = sanitize_ratio(self.advance_ratio) * size;
        let ascent = sanitize_ratio(self.ascent_ratio) * size;
        let descent = sanitize_ratio(self.descent_ratio) * size;
        let chars = text.chars().count() as f32;
        Metrics::new(
            Width(chars * advance),
            Height(ascent + descent),
            Baseline(ascent),
        )
    }
}

fn sanitize_ratio(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}
