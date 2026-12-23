//! Formatting of math: font, size, emphasis and colors.

/// Formatting of the math in a worksheet or in one math block.
///
/// Every property is optional. What a block leaves open comes from the
/// worksheet, and what the worksheet leaves open is the built-in look. Bold and
/// italic add to the style each kind of name has on its own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MathFormat {
    /// Font family for letters and digits.
    pub font_family: Option<String>,
    /// Font size in points. Indices, exponents, fractions and roots scale with
    /// it.
    pub font_size: Option<f32>,
    /// Draw everything bold.
    pub bold: Option<bool>,
    /// Draw everything italic.
    pub italic: Option<bool>,
    /// Underline the math.
    pub underline: Option<bool>,
    /// Color of the math as `#rrggbb` or `#aarrggbb`. `None` is automatic.
    pub color: Option<String>,
    /// Color behind the math, written like [`Self::color`].
    pub highlight: Option<String>,
}

impl MathFormat {
    /// True when nothing is set.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// This format with everything it leaves open taken from `base`.
    pub fn over(&self, base: &Self) -> Self {
        Self {
            font_family: self
                .font_family
                .clone()
                .or_else(|| base.font_family.clone()),
            font_size: self.font_size.or(base.font_size),
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            underline: self.underline.or(base.underline),
            color: self.color.clone().or_else(|| base.color.clone()),
            highlight: self.highlight.clone().or_else(|| base.highlight.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_overrides_only_what_it_sets() {
        let worksheet = MathFormat {
            font_size: Some(14.0),
            bold: Some(true),
            ..MathFormat::default()
        };
        let block = MathFormat {
            bold: Some(false),
            color: Some("#c00000".into()),
            ..MathFormat::default()
        };
        let both = block.over(&worksheet);
        assert_eq!(both.font_size, Some(14.0));
        assert_eq!(both.bold, Some(false));
        assert_eq!(both.color.as_deref(), Some("#c00000"));
        assert!(
            MathFormat::default()
                .over(&MathFormat::default())
                .is_default()
        );
    }
}
