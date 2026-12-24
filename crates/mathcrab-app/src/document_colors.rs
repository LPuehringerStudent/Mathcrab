//! Colours of everything that belongs to the worksheet itself.
//!
//! The canvas painter ([`crate::app`]) and the PDF exporter
//! ([`crate::export`]) both take their colours from [`DocumentColors`], so a
//! block looks the same on screen and on paper. Application chrome, selection,
//! carets and other editing overlays are not part of the document and stay in
//! the application palette.
//!
//! The canvas picks a set with [`DocumentColors::for_theme`]. The exporter
//! always uses [`DocumentColors::EXPORT`], the light set, whatever theme the
//! application runs in.

use crate::control_layout::ControlInk;
use crate::document_regions::DocumentRegionKind;
use crate::include_sheets::IncludeStatus;

/// An sRGB colour with straight (not premultiplied) alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DocColor {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel; `255` is opaque.
    pub a: u8,
}

impl DocColor {
    /// An opaque colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }

    /// A colour with straight alpha.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// The same colour with its alpha scaled by `factor` (clamped to `0..=1`).
    #[must_use]
    pub fn faded(self, factor: f32) -> Self {
        let a = (f32::from(self.a) * factor.clamp(0.0, 1.0)).round() as u8;
        Self { a, ..self }
    }

    /// Alpha as an opacity in `0.0..=1.0`.
    pub fn opacity(self) -> f32 {
        f32::from(self.a) / 255.0
    }
}

impl From<[u8; 3]> for DocColor {
    fn from([r, g, b]: [u8; 3]) -> Self {
        Self::rgb(r, g, b)
    }
}

/// Orange of units and constants: the accent, dark enough to read as thin
/// letters on paper and apart from the red of errors.
const MATH_ORANGE: DocColor = DocColor::rgb(200, 76, 10);

/// Opacity of the lines between solve block bands relative to its border.
const SOLVE_SEPARATOR_OPACITY: f32 = 0.35;

/// One complete set of document colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentColors {
    /// Worksheet paper.
    pub page: DocColor,
    /// Text, math and rules. Pure black, which printers print without a raster.
    pub ink: DocColor,
    /// Evaluation results.
    pub result: DocColor,
    /// Error messages and the border of failed blocks.
    pub error: DocColor,
    /// Unit symbols in math.
    pub unit: DocColor,
    /// Built-in constants in math (`π`, `∞`, `τ`).
    pub constant: DocColor,
    /// Hyperlinks without an explicit colour.
    pub link: DocColor,
    /// Dimmed ink of disabled blocks and missing content.
    pub disabled: DocColor,
    /// Area header band, include and missing-image fill.
    pub area_band: DocColor,
    /// Area and include border and label ink.
    pub area_border: DocColor,
    /// Input table header fill.
    pub table_header: DocColor,
    /// Input table grid lines and image frame.
    pub table_grid: DocColor,
    /// Solve block fill.
    pub solve_panel: DocColor,
    /// Solve block border and band label ink.
    pub solve_border: DocColor,
    /// Secondary text, such as the state of an include.
    pub muted: DocColor,
    /// Marks that ask for attention and the filled parts of input controls.
    pub accent: DocColor,
    /// Text in the accent colour, dark enough to read.
    pub accent_text: DocColor,
    /// Inside of tables and of the fields and marks of input controls.
    pub paper: DocColor,
    /// Outline of the fields and marks of input controls.
    pub control_border: DocColor,
    /// Empty part of a slider's track.
    pub control_track: DocColor,
    /// Behind the text of a chosen row in a list box.
    pub control_chosen: DocColor,
    /// Surface of a button.
    pub control_button: DocColor,
}

impl DocumentColors {
    /// Colours of the light theme.
    pub const LIGHT: Self = Self {
        page: DocColor::rgb(255, 254, 250),
        ink: DocColor::rgb(0, 0, 0),
        result: DocColor::rgb(0, 0, 0),
        error: DocColor::rgb(180, 30, 30),
        unit: MATH_ORANGE,
        constant: MATH_ORANGE,
        link: DocColor::rgb(0x05, 0x63, 0xc1),
        disabled: DocColor::rgba(120, 124, 132, 170),
        area_band: DocColor::rgb(240, 238, 232),
        area_border: DocColor::rgb(140, 148, 162),
        table_header: DocColor::rgb(247, 238, 229),
        table_grid: DocColor::rgb(160, 168, 182),
        solve_panel: DocColor::rgb(253, 248, 242),
        solve_border: DocColor::rgb(166, 98, 52),
        muted: DocColor::rgb(96, 100, 110),
        accent: DocColor::rgb(217, 86, 15),
        accent_text: DocColor::rgb(176, 68, 8),
        paper: DocColor::rgb(255, 255, 255),
        control_border: DocColor::rgb(150, 156, 168),
        control_track: DocColor::rgb(214, 214, 214),
        control_chosen: DocColor::rgb(252, 220, 198),
        control_button: DocColor::rgb(240, 236, 230),
    };

    /// Colours of the dark theme: slightly dimmed paper, still dark on light.
    pub const DARK: Self = Self {
        page: DocColor::rgb(246, 244, 238),
        error: DocColor::rgb(190, 40, 40),
        disabled: DocColor::rgba(90, 94, 102, 150),
        area_band: DocColor::rgb(232, 230, 224),
        area_border: DocColor::rgb(120, 126, 138),
        table_header: DocColor::rgb(240, 232, 222),
        table_grid: DocColor::rgb(150, 156, 168),
        solve_panel: DocColor::rgb(245, 239, 230),
        ..Self::LIGHT
    };

    /// Colours of exported documents: always the light set.
    pub const EXPORT: Self = Self::LIGHT;

    /// Colours of the canvas in the light or dark application theme.
    pub const fn for_theme(dark: bool) -> Self {
        if dark { Self::DARK } else { Self::LIGHT }
    }

    /// Colour of one part of an input control.
    pub const fn control(&self, ink: ControlInk) -> DocColor {
        match ink {
            ControlInk::Paper => self.paper,
            ControlInk::Border => self.control_border,
            ControlInk::Track => self.control_track,
            ControlInk::Accent => self.accent,
            ControlInk::Chosen => self.control_chosen,
            ControlInk::Raised => self.control_button,
        }
    }

    /// Colours of one document block. `disabled` dims blocks that are excluded
    /// from calculation.
    pub fn block(&self, kind: &DocumentRegionKind, disabled: bool) -> BlockColors {
        let ink = if disabled { self.disabled } else { self.ink };
        match kind {
            DocumentRegionKind::Area { .. } => BlockColors {
                fill: self.paper,
                header_fill: self.area_band,
                border: self.area_border,
                separator: self.area_border,
                text: self.area_border,
                detail_text: self.area_border,
            },
            DocumentRegionKind::Image { .. } => BlockColors {
                fill: self.area_band,
                header_fill: self.area_band,
                border: self.table_grid,
                separator: self.table_grid,
                text: self.disabled,
                detail_text: self.disabled,
            },
            DocumentRegionKind::Table { .. } => BlockColors {
                fill: self.paper,
                header_fill: self.table_header,
                border: self.table_grid,
                separator: self.table_grid,
                text: ink,
                detail_text: self.result,
            },
            DocumentRegionKind::SolveBlock { result, .. } => BlockColors {
                fill: self.solve_panel,
                header_fill: self.solve_panel,
                border: if matches!(result, Some(Err(_))) {
                    self.error
                } else {
                    self.solve_border
                },
                separator: self.solve_border.faded(SOLVE_SEPARATOR_OPACITY),
                text: self.solve_border,
                detail_text: self.solve_border,
            },
            DocumentRegionKind::Include { status, .. } => {
                let (border, text, detail_text) = if status.is_error() {
                    (self.error, self.error, self.error)
                } else if status.is_outdated() {
                    (self.accent, self.ink, self.accent_text)
                } else if matches!(status, IncludeStatus::Disabled) {
                    (self.disabled, self.disabled, self.disabled)
                } else {
                    (self.area_border, ink, self.muted)
                };
                BlockColors {
                    fill: self.area_band,
                    header_fill: self.area_band,
                    border,
                    separator: border,
                    text,
                    detail_text,
                }
            }
            // The parts of a control are coloured by `DocumentColors::control`.
            DocumentRegionKind::Control { error, .. } => BlockColors {
                fill: self.paper,
                header_fill: self.paper,
                border: self.control_border,
                separator: self.control_track,
                text: if error.is_some() { self.error } else { ink },
                detail_text: ink,
            },
        }
    }
}

/// Colours of one document block, resolved for its kind and state.
///
/// Blocks without a separate header or detail text repeat their main colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockColors {
    /// Body fill; for areas, the fill of the expand/collapse box.
    pub fill: DocColor,
    /// Header fill: the area band or the table header rows.
    pub header_fill: DocColor,
    /// Outer border.
    pub border: DocColor,
    /// Inner lines: table grid, solve block band separators, area toggle.
    pub separator: DocColor,
    /// Main text.
    pub text: DocColor,
    /// Secondary text: table units and include status.
    pub detail_text: DocColor,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_uses_the_light_colors() {
        assert_eq!(DocumentColors::EXPORT, DocumentColors::for_theme(false));
        assert_ne!(DocumentColors::EXPORT, DocumentColors::for_theme(true));
    }

    #[test]
    fn solve_blocks_are_tinted_orange_in_both_themes() {
        for dark in [false, true] {
            let colors = DocumentColors::for_theme(dark);
            for color in [colors.solve_panel, colors.solve_border] {
                assert!(color.r > color.g && color.g > color.b, "{color:?}");
            }
        }
    }

    #[test]
    fn fading_scales_only_alpha() {
        let color = DocColor::rgb(166, 98, 52);
        assert_eq!(color.faded(0.35), DocColor::rgba(166, 98, 52, 89));
        assert_eq!(color.faded(2.0), color);
        assert_eq!(color.faded(0.0).opacity(), 0.0);
    }
}
