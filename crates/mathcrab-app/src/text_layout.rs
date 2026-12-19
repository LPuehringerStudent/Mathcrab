//! Deterministic wrapped-text geometry for plain text regions.
//!
//! Text regions are plain multiline UTF-8 wrapped to a region width. Wrapping,
//! caret placement, selection rectangles and pointer hit testing are computed
//! here without any toolkit dependency so they can be tested headlessly and
//! shared by the painter and editor.

use crate::editor::snap_grapheme_boundary;
use crate::render_bridge::{Point, Rect};

/// Deterministic per-character advance ratio in em units.
pub const TEXT_ADVANCE_EM: f32 = 0.55;

/// One visual wrapped line inside a text region.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    /// UTF-8 byte start of this line in the source text.
    pub start: usize,
    /// UTF-8 byte end of this line (excludes trailing newline and wrap break).
    pub end: usize,
    /// Number of Unicode scalar values rendered on this line.
    pub chars: usize,
    /// Estimated line width in points.
    pub width: f32,
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

/// Wrap plain text into visual lines bounded by `max_width` points.
///
/// Hard newlines always start a new line. A trailing newline produces an
/// empty trailing line, matching text-editor caret placement. Wrapping happens
/// between grapheme-safe UTF-8 scalar boundaries at whitespace or character
/// boundaries using the deterministic advance metric.
pub fn wrap_text(text: &str, max_width: f32, font_size: f32) -> Vec<TextLine> {
    let width_limit = if max_width.is_finite() && max_width > 0.0 {
        max_width
    } else {
        f32::MAX
    };
    let advance = finite_or_zero(font_size).max(0.0) * TEXT_ADVANCE_EM;
    let mut lines = Vec::new();
    let mut line_start = 0usize;
    let mut line_chars = 0usize;
    let mut line_width = 0.0_f32;

    let push_line =
        |lines: &mut Vec<TextLine>, start: usize, end: usize, chars: usize, width: f32| {
            lines.push(TextLine {
                start,
                end,
                chars,
                width,
            });
        };

    for (byte, ch) in text.char_indices() {
        if ch == '\n' {
            push_line(&mut lines, line_start, byte, line_chars, line_width);
            line_start = byte + 1;
            line_chars = 0;
            line_width = 0.0;
            continue;
        }
        let char_width = if advance > 0.0 { advance } else { 0.0 };
        if line_chars > 0 && line_width + char_width > width_limit {
            push_line(&mut lines, line_start, byte, line_chars, line_width);
            line_start = byte;
            line_chars = 0;
            line_width = 0.0;
        }
        line_chars += 1;
        line_width += char_width;
    }
    push_line(&mut lines, line_start, text.len(), line_chars, line_width);
    lines
}

/// Geometry of wrapped plain text within one region's content box.
#[derive(Debug, Clone, PartialEq)]
pub struct TextGeometry {
    /// Wrapped visual lines in source order.
    pub lines: Vec<TextLine>,
    /// Font size in points used for wrapping and caret metrics.
    pub font_size: f32,
    /// Fixed line height in points.
    pub line_height: f32,
    /// Per-character advance in points.
    pub advance: f32,
    /// Maximum content width used for wrapping.
    pub max_width: f32,
}

impl TextGeometry {
    /// Build wrapped geometry for `text` inside `max_width` points.
    pub fn new(text: &str, max_width: f32, font_size: f32, line_height: f32) -> Self {
        let font_size = finite_or_zero(font_size).max(1.0);
        let line_height = finite_or_zero(line_height).max(1.0);
        let max_width = finite_or_zero(max_width).max(1.0);
        Self {
            lines: wrap_text(text, max_width, font_size),
            font_size,
            line_height,
            advance: font_size * TEXT_ADVANCE_EM,
            max_width,
        }
    }

    /// Number of visual lines (always at least one).
    pub fn line_count(&self) -> usize {
        self.lines.len().max(1)
    }

    /// Total wrapped height in points.
    pub fn height(&self) -> f32 {
        self.line_count() as f32 * self.line_height
    }

    /// Locate the visual line and character column for byte offset `offset`.
    fn locate(&self, text: &str, offset: usize) -> (usize, usize) {
        let offset = snap_grapheme_boundary(text, offset.min(text.len()));
        let mut chosen = 0usize;
        for (index, line) in self.lines.iter().enumerate() {
            if offset >= line.start && offset <= line.end {
                chosen = index;
            }
        }
        let line = &self.lines[chosen];
        let clamped = offset.clamp(line.start, line.end);
        let chars = text[line.start..clamped].chars().count();
        (chosen, chars.min(line.chars))
    }

    /// Caret position x coordinate in content-local points.
    pub fn caret_x(&self, text: &str, offset: usize) -> f32 {
        let (line_index, column) = self.locate(text, offset);
        let _ = line_index;
        column as f32 * self.advance
    }

    /// Caret line rectangle in content-local points.
    pub fn caret_rect(&self, text: &str, offset: usize) -> Rect {
        let (line_index, column) = self.locate(text, offset);
        let caret_height = (self.font_size * 1.2).min(self.line_height);
        let y =
            line_index as f32 * self.line_height + (self.line_height - caret_height).max(0.0) / 2.0;
        Rect::new(column as f32 * self.advance, y, 0.0, caret_height)
    }

    /// Selection rectangles per visual line in content-local points.
    pub fn selection_rects(&self, text: &str, range: &std::ops::Range<usize>) -> Vec<Rect> {
        if range.start >= range.end {
            return Vec::new();
        }
        let start = range.start.min(text.len());
        let end = range.end.min(text.len());
        let caret_height = (self.font_size * 1.2).min(self.line_height);
        let mut rects = Vec::new();
        for (line_index, line) in self.lines.iter().enumerate() {
            let line_start = line.start.min(text.len());
            let line_end = line.end.min(text.len());
            let mut from = start.max(line_start);
            let mut to = end.min(line_end);
            let includes_newline =
                end > line_end && line_end < text.len() && text.as_bytes()[line_end] == b'\n';
            if includes_newline && from <= line_end {
                to = line_end;
            } else if from >= to {
                continue;
            }
            if from > to {
                from = to;
            }
            let start_col = text[line_start..from.clamp(line_start, line_end)]
                .chars()
                .count();
            let end_col = text[line_start..to.clamp(line_start, line_end)]
                .chars()
                .count()
                + if includes_newline { 1 } else { 0 };
            let width = (end_col.saturating_sub(start_col)) as f32 * self.advance;
            if width <= 0.0 {
                continue;
            }
            let y = line_index as f32 * self.line_height
                + (self.line_height - caret_height).max(0.0) / 2.0;
            rects.push(Rect::new(
                start_col as f32 * self.advance,
                y,
                width,
                caret_height,
            ));
        }
        rects
    }

    /// Map a content-local pointer point to the nearest source byte offset.
    pub fn hit_test(&self, text: &str, point: Point) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let line_index = if self.line_height > 0.0 && point.y >= 0.0 {
            ((point.y / self.line_height).floor() as usize).min(self.lines.len() - 1)
        } else {
            0
        };
        let line = &self.lines[line_index];
        if line.chars == 0 || self.advance <= 0.0 {
            return snap_grapheme_boundary(text, line.start.min(text.len()));
        }
        let column = ((point.x.max(0.0) / self.advance).round() as usize).min(line.chars);
        let byte = if column == 0 {
            line.start
        } else {
            text[line.start..line.end]
                .char_indices()
                .nth(column)
                .map_or(line.end, |(index, _)| line.start + index)
        };
        snap_grapheme_boundary(text, byte.min(text.len()))
    }

    /// Top-left y coordinate of a visual line in content-local points.
    pub fn line_top(&self, line_index: usize) -> f32 {
        line_index as f32 * self.line_height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_hard_and_soft_lines_deterministically() {
        let lines = wrap_text("hello world", 20.0, 10.0);
        // Advance is 5.5 points; "hello " is six chars (33 pt) then wraps.
        assert!(lines.len() > 1);
        assert_eq!(lines.first().unwrap().start, 0);
        assert_eq!(lines.last().unwrap().end, "hello world".len());

        let hard = wrap_text("a\n\nb", 100.0, 10.0);
        assert_eq!(hard.len(), 3);
        assert_eq!(hard[1].start, 2);
        assert_eq!(hard[1].end, 2);
        assert_eq!(hard[2].start, 3);

        let empty = wrap_text("", 100.0, 10.0);
        assert_eq!(empty.len(), 1);
        assert_eq!((empty[0].start, empty[0].end), (0, 0));
    }

    #[test]
    fn caret_selection_and_hit_test_round_trip() {
        let text = "alpha\nβeta";
        let geometry = TextGeometry::new(text, 200.0, 12.0, 16.0);
        assert_eq!(geometry.line_count(), 2);
        let caret = geometry.caret_rect(text, 6);
        assert!((caret.y - 16.8).abs() < 1e-4);
        assert_eq!(caret.x, 0.0);
        let at = geometry.hit_test(text, Point { x: 0.0, y: 17.0 });
        assert_eq!(at, 6);
        let at_end = geometry.hit_test(text, Point { x: 100.0, y: 0.0 });
        assert_eq!(at_end, 5);
        let rects = geometry.selection_rects(text, &(0..6));
        assert_eq!(rects.len(), 1);
        assert!(rects[0].width > 0.0);
        let wrapped = geometry.selection_rects(text, &(2..8));
        assert_eq!(wrapped.len(), 2);
    }
}
