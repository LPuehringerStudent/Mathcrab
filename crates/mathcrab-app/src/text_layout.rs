//! Wrapped-text geometry for plain text regions.
//!
//! Text regions are plain multiline UTF-8 wrapped to a region width. Wrapping,
//! caret placement, selection rectangles and pointer hit testing are computed
//! here without any toolkit dependency so they can be tested headlessly and
//! shared by the painter and editor. Real font metrics can be supplied via
//! [`TextMeasurer`], while [`DeterministicTextMeasurer`] preserves headless
//! deterministic geometry.

use crate::editor::{grapheme_boundaries, snap_grapheme_boundary};
use crate::render_bridge::{Point, Rect};

/// Deterministic per-character advance ratio in em units.
pub const TEXT_ADVANCE_EM: f32 = 0.55;

/// Pure font-metric measurement interface for proportional or fixed-width text.
///
/// Callers in the UI layer can implement this trait on top of real font shaping
/// metrics while keeping this module free of toolkit dependencies.
pub trait TextMeasurer {
    /// Measure the horizontal advance width of `text` in points at `font_size`.
    fn measure_width(&self, text: &str, font_size: f32) -> f32;

    /// Horizontal x offset in points of `byte_offset` within a single visual `line`.
    ///
    /// Clamps `byte_offset` to `line.len()` and snaps it to a grapheme boundary
    /// before measuring the prefix slice.
    fn char_x_offset(&self, line: &str, byte_offset: usize, font_size: f32) -> f32 {
        let clamped = snap_grapheme_boundary(line, byte_offset.min(line.len()));
        finite_non_negative(self.measure_width(&line[..clamped], font_size))
    }

    /// Map a line-local horizontal `x` coordinate in points to the nearest
    /// grapheme-safe UTF-8 byte offset within `line`.
    fn hit_test_x(&self, line: &str, x: f32, font_size: f32) -> usize {
        if line.is_empty() || !x.is_finite() || x <= 0.0 {
            return 0;
        }
        let total_width = self.char_x_offset(line, line.len(), font_size);
        if total_width <= 0.0 {
            return 0;
        }
        if x >= total_width {
            return line.len();
        }
        let boundaries = grapheme_boundaries(line);
        let mut best_offset = 0usize;
        let mut best_dist = x;
        for &boundary in boundaries.iter().skip(1) {
            let bx = self.char_x_offset(line, boundary, font_size);
            let dist = (x - bx).abs();
            if dist <= best_dist {
                best_dist = dist;
                best_offset = boundary;
            }
        }
        best_offset
    }
}

/// Deterministic fixed-advance text measurer using [`TEXT_ADVANCE_EM`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeterministicTextMeasurer;

impl TextMeasurer for DeterministicTextMeasurer {
    fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        let advance = finite_non_negative(font_size) * TEXT_ADVANCE_EM;
        if advance <= 0.0 {
            return 0.0;
        }
        text.chars().count() as f32 * advance
    }
}

/// One visual wrapped line inside a text region.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    /// UTF-8 byte start of this line in the source text.
    pub start: usize,
    /// UTF-8 byte end of this line (excludes trailing newline and wrap break).
    pub end: usize,
    /// Number of Unicode scalar values rendered on this line.
    pub chars: usize,
    /// Measured or estimated line width in points.
    pub width: f32,
}

/// Cached grapheme-boundary x positions for one visual line.
#[derive(Debug, Clone, PartialEq)]
struct LineMetrics {
    /// Pairs of `(source_byte_offset, x_points)` for every grapheme boundary on
    /// the line in strictly increasing byte-offset order.
    stops: Vec<(usize, f32)>,
}

fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

fn finite_non_negative(value: f32) -> f32 {
    finite_or_zero(value).max(0.0)
}

/// Wrap plain text into visual lines bounded by `max_width` points using
/// `measurer` for horizontal width calculations.
///
/// Hard newlines always start a new line. A trailing newline produces an
/// empty trailing line, matching text-editor caret placement. Soft wrapping
/// occurs only on grapheme boundaries and never splits UTF-8 sequences or
/// combining clusters.
pub fn wrap_text_with_measurer(
    text: &str,
    max_width: f32,
    font_size: f32,
    measurer: &dyn TextMeasurer,
) -> Vec<TextLine> {
    let width_limit = if max_width.is_finite() && max_width > 0.0 {
        max_width
    } else {
        f32::MAX
    };
    let font_size = finite_non_negative(font_size);
    let mut lines = Vec::new();

    let mut seg_start = 0usize;
    loop {
        let rel_nl = text[seg_start..].find('\n');
        let seg_end = match rel_nl {
            Some(pos) => seg_start + pos,
            None => text.len(),
        };
        let segment = &text[seg_start..seg_end];

        if segment.is_empty() {
            lines.push(TextLine {
                start: seg_start,
                end: seg_start,
                chars: 0,
                width: 0.0,
            });
        } else {
            let boundaries = grapheme_boundaries(segment);
            let mut line_start = seg_start;
            let mut line_chars = 0usize;
            let mut line_width = 0.0_f32;
            let mut last_space: Option<(usize, usize, f32)> = None;
            let measure = |range: &str| -> f32 {
                if font_size > 0.0 {
                    finite_non_negative(measurer.measure_width(range, font_size))
                } else {
                    0.0
                }
            };

            for pair in boundaries.windows(2) {
                let g_start = seg_start + pair[0];
                let g_end = seg_start + pair[1];
                let grapheme = &text[g_start..g_end];
                let g_chars = grapheme.chars().count();
                let candidate_width = measure(&text[line_start..g_end]);

                if line_chars > 0 && candidate_width > width_limit {
                    if let Some((break_at, break_chars, break_width)) = last_space
                        .take()
                        .filter(|(break_at, _, _)| *break_at > line_start)
                    {
                        lines.push(TextLine {
                            start: line_start,
                            end: break_at,
                            chars: break_chars,
                            width: break_width,
                        });
                        line_start = break_at;
                        line_chars = text[line_start..g_start].chars().count();
                        line_width = measure(&text[line_start..g_start]);
                    }
                    let candidate_after_break = measure(&text[line_start..g_end]);
                    if line_chars > 0 && candidate_after_break > width_limit {
                        lines.push(TextLine {
                            start: line_start,
                            end: g_start,
                            chars: line_chars,
                            width: line_width,
                        });
                        line_start = g_start;
                        line_chars = 0;
                        last_space = None;
                    }
                }
                line_chars += g_chars;
                line_width = measure(&text[line_start..g_end]);
                if grapheme.chars().all(char::is_whitespace) {
                    last_space = Some((g_end, line_chars, line_width));
                }
            }

            lines.push(TextLine {
                start: line_start,
                end: seg_end,
                chars: line_chars,
                width: line_width,
            });
        }

        match rel_nl {
            Some(_) => seg_start = seg_end + 1,
            None => break,
        }
    }

    lines
}

/// Wrap plain text into visual lines bounded by `max_width` points.
///
/// Hard newlines always start a new line. A trailing newline produces an
/// empty trailing line, matching text-editor caret placement. Wrapping happens
/// between grapheme-safe UTF-8 boundaries using [`DeterministicTextMeasurer`].
pub fn wrap_text(text: &str, max_width: f32, font_size: f32) -> Vec<TextLine> {
    wrap_text_with_measurer(text, max_width, font_size, &DeterministicTextMeasurer)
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
    /// Deterministic per-character advance in points (retained for compatibility).
    pub advance: f32,
    /// Maximum content width used for wrapping.
    pub max_width: f32,
    /// Cached per-line measured grapheme x-positions from construction.
    line_metrics: Vec<LineMetrics>,
}

impl TextGeometry {
    /// Build wrapped geometry for `text` inside `max_width` points using
    /// [`DeterministicTextMeasurer`].
    pub fn new(text: &str, max_width: f32, font_size: f32, line_height: f32) -> Self {
        Self::new_with_measurer(
            text,
            max_width,
            font_size,
            line_height,
            &DeterministicTextMeasurer,
        )
    }

    /// Build wrapped geometry for `text` inside `wrap_width` points using
    /// `measurer` for proportional font metrics.
    ///
    /// Per-line grapheme boundary x-positions are measured once and cached so
    /// [`Self::caret_x`], [`Self::caret_rect`], [`Self::selection_rects`] and
    /// [`Self::hit_test`] automatically use the measured font metrics without
    /// extra measurement passes at paint or input time.
    pub fn new_with_measurer(
        text: &str,
        wrap_width: f32,
        font_size: f32,
        line_height: f32,
        measurer: &dyn TextMeasurer,
    ) -> Self {
        let font_size = finite_or_zero(font_size).max(1.0);
        let line_height = finite_or_zero(line_height).max(1.0);
        let max_width = finite_or_zero(wrap_width).max(1.0);
        let lines = wrap_text_with_measurer(text, max_width, font_size, measurer);
        let line_metrics = lines
            .iter()
            .map(|line| {
                let slice = &text[line.start..line.end];
                let boundaries = grapheme_boundaries(slice);
                let stops = boundaries
                    .into_iter()
                    .map(|rel| {
                        let x = if rel == 0 {
                            0.0
                        } else {
                            measurer.char_x_offset(slice, rel, font_size)
                        };
                        (line.start + rel, x)
                    })
                    .collect();
                LineMetrics { stops }
            })
            .collect();
        Self {
            lines,
            font_size,
            line_height,
            advance: font_size * TEXT_ADVANCE_EM,
            max_width,
            line_metrics,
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

    /// Locate the visual line index and clamped byte offset for `offset`.
    fn locate_line(&self, text: &str, offset: usize) -> (usize, usize) {
        let offset = snap_grapheme_boundary(text, offset.min(text.len()));
        let mut chosen = 0usize;
        for (index, line) in self.lines.iter().enumerate() {
            if offset >= line.start && offset <= line.end {
                chosen = index;
            }
        }
        let line = &self.lines[chosen];
        let clamped = offset.clamp(line.start, line.end);
        (chosen, clamped)
    }

    /// Safe `(line_start, line_end)` byte bounds clamped to `text` on UTF-8 boundaries.
    fn line_bounds_in(&self, line: &TextLine, text: &str) -> (usize, usize) {
        let start = snap_grapheme_boundary(text, line.start.min(text.len()));
        let end = snap_grapheme_boundary(text, line.end.min(text.len())).max(start);
        (start, end)
    }

    /// Look up cached x position in points for `offset` on `line_index`.
    fn cached_x_for_offset(&self, line_index: usize, text: &str, offset: usize) -> f32 {
        if let Some(metrics) = self.line_metrics.get(line_index) {
            return match metrics
                .stops
                .binary_search_by_key(&offset, |&(byte, _)| byte)
            {
                Ok(idx) => metrics.stops[idx].1,
                Err(0) => 0.0,
                Err(idx) => metrics.stops[idx - 1].1,
            };
        }
        let line = &self.lines[line_index];
        let (line_start, line_end) = self.line_bounds_in(line, text);
        let clamped = offset.clamp(line_start, line_end);
        text[line_start..clamped].chars().count() as f32 * self.advance
    }

    /// Caret vertical position and height for `line_index`.
    fn caret_vertical(&self, line_index: usize) -> (f32, f32) {
        let caret_height = (self.font_size * 1.2).min(self.line_height);
        let y =
            line_index as f32 * self.line_height + (self.line_height - caret_height).max(0.0) / 2.0;
        (y, caret_height)
    }

    /// Caret position x coordinate in content-local points using the cached
    /// font metrics captured when this geometry was built.
    pub fn caret_x(&self, text: &str, offset: usize) -> f32 {
        let (line_index, clamped) = self.locate_line(text, offset);
        self.cached_x_for_offset(line_index, text, clamped)
    }

    /// Caret position x coordinate in content-local points measured directly
    /// with `measurer`.
    pub fn caret_x_with_measurer(
        &self,
        text: &str,
        offset: usize,
        measurer: &dyn TextMeasurer,
    ) -> f32 {
        let (line_index, clamped) = self.locate_line(text, offset);
        let (line_start, line_end) = self.line_bounds_in(&self.lines[line_index], text);
        let rel = clamped.clamp(line_start, line_end) - line_start;
        measurer.char_x_offset(&text[line_start..line_end], rel, self.font_size)
    }

    /// Caret line rectangle in content-local points using cached font metrics.
    pub fn caret_rect(&self, text: &str, offset: usize) -> Rect {
        let (line_index, clamped) = self.locate_line(text, offset);
        let (y, caret_height) = self.caret_vertical(line_index);
        let x = self.cached_x_for_offset(line_index, text, clamped);
        Rect::new(x, y, 0.0, caret_height)
    }

    /// Caret line rectangle in content-local points measured directly with `measurer`.
    pub fn caret_rect_with_measurer(
        &self,
        text: &str,
        offset: usize,
        measurer: &dyn TextMeasurer,
    ) -> Rect {
        let (line_index, clamped) = self.locate_line(text, offset);
        let (y, caret_height) = self.caret_vertical(line_index);
        let (line_start, line_end) = self.line_bounds_in(&self.lines[line_index], text);
        let rel = clamped.clamp(line_start, line_end) - line_start;
        let x = measurer.char_x_offset(&text[line_start..line_end], rel, self.font_size);
        Rect::new(x, y, 0.0, caret_height)
    }

    fn selection_rects_impl(
        &self,
        text: &str,
        range: &std::ops::Range<usize>,
        measurer: Option<&dyn TextMeasurer>,
    ) -> Vec<Rect> {
        if range.start >= range.end {
            return Vec::new();
        }
        let start = snap_grapheme_boundary(text, range.start.min(text.len()));
        let end = snap_grapheme_boundary(text, range.end.min(text.len()));
        if start >= end {
            return Vec::new();
        }
        let mut rects = Vec::new();
        for (line_index, line) in self.lines.iter().enumerate() {
            let (line_start, line_end) = self.line_bounds_in(line, text);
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
            let from_clamped = from.clamp(line_start, line_end);
            let to_clamped = to.clamp(line_start, line_end);
            let (start_x, mut end_x) = match measurer {
                Some(m) => {
                    let slice = &text[line_start..line_end];
                    (
                        m.char_x_offset(slice, from_clamped - line_start, self.font_size),
                        m.char_x_offset(slice, to_clamped - line_start, self.font_size),
                    )
                }
                None => (
                    self.cached_x_for_offset(line_index, text, from_clamped),
                    self.cached_x_for_offset(line_index, text, to_clamped),
                ),
            };
            if includes_newline {
                end_x += self.advance;
            }
            let width = (end_x - start_x).max(0.0);
            if width <= 0.0 {
                continue;
            }
            let (y, caret_height) = self.caret_vertical(line_index);
            rects.push(Rect::new(start_x, y, width, caret_height));
        }
        rects
    }

    /// Selection rectangles per visual line in content-local points using cached
    /// font metrics.
    pub fn selection_rects(&self, text: &str, range: &std::ops::Range<usize>) -> Vec<Rect> {
        self.selection_rects_impl(text, range, None)
    }

    /// Selection rectangles per visual line in content-local points measured
    /// directly with `measurer`.
    pub fn selection_rects_with_measurer(
        &self,
        text: &str,
        range: &std::ops::Range<usize>,
        measurer: &dyn TextMeasurer,
    ) -> Vec<Rect> {
        self.selection_rects_impl(text, range, Some(measurer))
    }

    /// Resolve the visual line index for a content-local `y` coordinate.
    fn line_index_for_y(&self, y: f32) -> usize {
        if self.line_height > 0.0 && y.is_finite() && y >= 0.0 {
            ((y / self.line_height).floor() as usize).min(self.lines.len() - 1)
        } else {
            0
        }
    }

    /// Map a content-local pointer point to the nearest source byte offset using
    /// cached font metrics.
    pub fn hit_test(&self, text: &str, point: Point) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let line_index = self.line_index_for_y(point.y);
        let line = &self.lines[line_index];
        if line.chars == 0 {
            return snap_grapheme_boundary(text, line.start.min(text.len()));
        }
        if let Some(metrics) = self.line_metrics.get(line_index) {
            if !point.x.is_finite() || point.x <= 0.0 {
                return snap_grapheme_boundary(text, line.start.min(text.len()));
            }
            let last_x = metrics.stops.last().map_or(0.0, |&(_, x)| x);
            if last_x <= 0.0 {
                return snap_grapheme_boundary(text, line.start.min(text.len()));
            }
            if point.x >= last_x {
                return snap_grapheme_boundary(text, line.end.min(text.len()));
            }
            let mut best_offset = line.start;
            let mut best_dist = point.x;
            for &(byte, bx) in metrics.stops.iter().skip(1) {
                let dist = (point.x - bx).abs();
                if dist <= best_dist {
                    best_dist = dist;
                    best_offset = byte;
                }
            }
            return snap_grapheme_boundary(text, best_offset.min(text.len()));
        }
        snap_grapheme_boundary(text, line.start.min(text.len()))
    }

    /// Map a content-local pointer point to the nearest source byte offset
    /// measured directly with `measurer`.
    pub fn hit_test_with_measurer(
        &self,
        text: &str,
        point: Point,
        measurer: &dyn TextMeasurer,
    ) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let line_index = self.line_index_for_y(point.y);
        let line = &self.lines[line_index];
        if line.chars == 0 {
            return snap_grapheme_boundary(text, line.start.min(text.len()));
        }
        let (line_start, line_end) = self.line_bounds_in(line, text);
        let rel = measurer.hit_test_x(&text[line_start..line_end], point.x, self.font_size);
        snap_grapheme_boundary(text, (line_start + rel).min(text.len()))
    }

    /// Top-left y coordinate of a visual line in content-local points.
    pub fn line_top(&self, line_index: usize) -> f32 {
        line_index as f32 * self.line_height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Variable-width proportional mock measurer for testing font-metric layout.
    ///
    /// - Narrow characters (`'i'`, `'l'`, `'1'`, `' '`, `':'`, `'.'`, `','`): 0.25 em
    /// - Wide characters (`'m'`, `'w'`, `'W'`, `'M'`): 0.90 em
    /// - Combining marks (`U+0300..=U+036F`): 0.00 em
    /// - All other characters: 0.55 em
    struct ProportionalMockMeasurer;

    impl ProportionalMockMeasurer {
        fn char_em(ch: char) -> f32 {
            match ch {
                'i' | 'l' | '1' | ' ' | ':' | '.' | ',' => 0.25,
                'm' | 'w' | 'W' | 'M' => 0.90,
                '\u{0300}'..='\u{036F}' => 0.0,
                _ => 0.55,
            }
        }
    }

    impl TextMeasurer for ProportionalMockMeasurer {
        fn measure_width(&self, text: &str, font_size: f32) -> f32 {
            let font_size = finite_non_negative(font_size);
            text.chars().map(Self::char_em).sum::<f32>() * font_size
        }
    }

    #[test]
    fn wraps_at_word_boundaries_before_splitting_words() {
        let text = "alpha beta gamma";
        let lines = wrap_text(text, 65.0, 10.0);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(&text[lines[0].start..lines[0].end], "alpha beta ");
        assert_eq!(&text[lines[1].start..lines[1].end], "gamma");
        assert!(lines[0].width <= 65.0 + 1e-4);
        assert!(lines[1].width <= 65.0 + 1e-4);

        // A single word longer than the line still hard-wraps on grapheme
        // boundaries and preserves every character.
        let long = "supercalifragilistic";
        let lines = wrap_text(long, 25.0, 10.0);
        assert!(lines.len() > 1);
        let mut rebuilt = String::new();
        for line in &lines {
            rebuilt.push_str(&long[line.start..line.end]);
        }
        assert_eq!(rebuilt, long);
    }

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

    #[test]
    fn proportional_caret_has_zero_drift_on_load_case_text() {
        let text = "Load case 1: gravity";
        let font_size = 14.0;
        let measurer = ProportionalMockMeasurer;
        let geom = TextGeometry::new_with_measurer(text, 400.0, font_size, 18.0, &measurer);

        let expected_end = measurer.measure_width(text, font_size);
        let naive_end = text.chars().count() as f32 * font_size * TEXT_ADVANCE_EM;
        // Narrow chars (' ', '1', ':', 'i') make the proportional string strictly narrower.
        assert!(expected_end < naive_end - 10.0);

        let caret_end = geom.caret_x(text, text.len());
        assert!((caret_end - expected_end).abs() < 1e-4);
        assert!((geom.caret_rect(text, text.len()).x - expected_end).abs() < 1e-4);
        assert!(
            (geom.caret_x_with_measurer(text, text.len(), &measurer) - expected_end).abs() < 1e-4
        );
        assert!(
            (geom.caret_rect_with_measurer(text, text.len(), &measurer).x - expected_end).abs()
                < 1e-4
        );

        // Every grapheme boundary matches exact prefix measurement with zero drift.
        for boundary in grapheme_boundaries(text) {
            let expected = measurer.measure_width(&text[..boundary], font_size);
            assert!((geom.caret_x(text, boundary) - expected).abs() < 1e-4);
            assert!((geom.caret_rect(text, boundary).x - expected).abs() < 1e-4);
            assert!(
                (geom.caret_x_with_measurer(text, boundary, &measurer) - expected).abs() < 1e-4
            );
        }
    }

    #[test]
    fn proportional_wrapping_respects_narrow_and_wide_glyphs() {
        let measurer = ProportionalMockMeasurer;
        let font_size = 10.0;
        let wrap_width = 25.0;

        // Ten narrow 'i' chars = 10 * 2.5 = 25.0 pt -> fits on 1 line.
        let narrow = wrap_text_with_measurer("iiiiiiiiii", wrap_width, font_size, &measurer);
        assert_eq!(narrow.len(), 1);
        assert!((narrow[0].width - 25.0).abs() < 1e-4);

        // Four wide 'W' chars = 9.0 pt each -> 2 per line (18.0 pt <= 25.0 pt, 3 would be 27.0 pt).
        let wide = wrap_text_with_measurer("WWWW", wrap_width, font_size, &measurer);
        assert_eq!(wide.len(), 2);
        assert_eq!((wide[0].start, wide[0].end, wide[0].chars), (0, 2, 2));
        assert!((wide[0].width - 18.0).abs() < 1e-4);
        assert_eq!((wide[1].start, wide[1].end, wide[1].chars), (2, 4, 2));
        assert!((wide[1].width - 18.0).abs() < 1e-4);

        // Mixed narrow/wide line wraps accurately at wrap_width.
        let mixed_text = "iiWWllmm11";
        let mixed = wrap_text_with_measurer(mixed_text, wrap_width, font_size, &measurer);
        assert!(mixed.len() >= 2);
        let mut reconstructed = String::new();
        for line in &mixed {
            assert!(line.width <= wrap_width + 1e-4);
            reconstructed.push_str(&mixed_text[line.start..line.end]);
        }
        assert_eq!(reconstructed, mixed_text);
    }

    #[test]
    fn proportional_hit_test_round_trips_unicode_greek_and_combining_marks() {
        let measurer = ProportionalMockMeasurer;
        let font_size = 12.0;
        let text = "αβγ e\u{0301} miW1\nλ\u{0308}ilW";
        let geom = TextGeometry::new_with_measurer(text, 300.0, font_size, 18.0, &measurer);
        assert_eq!(geom.line_count(), 2);

        let boundaries = grapheme_boundaries(text);
        for &boundary in &boundaries {
            // Skip the byte immediately after '\n' only if we want to test line 1 start too:
            // actually caret_rect handles every boundary cleanly, including line 1 start!
            // Note: on the byte immediately before '\n', caret is at end of line 0.
            let rect = geom.caret_rect(text, boundary);
            let probe = Point {
                x: rect.x,
                y: rect.y + rect.height / 2.0,
            };
            let hit_cached = geom.hit_test(text, probe);
            let hit_direct = geom.hit_test_with_measurer(text, probe, &measurer);
            assert_eq!(
                hit_cached, boundary,
                "cached hit_test round-trip failed at byte {boundary}"
            );
            assert_eq!(
                hit_direct, boundary,
                "direct hit_test_with_measurer round-trip failed at byte {boundary}"
            );
            assert!(text.is_char_boundary(hit_cached));
        }

        // Edge cases on TextMeasurer::hit_test_x directly.
        assert_eq!(measurer.hit_test_x("", 10.0, font_size), 0);
        assert_eq!(measurer.hit_test_x("iW", -5.0, font_size), 0);
        assert_eq!(measurer.hit_test_x("iW", 0.0, font_size), 0);
        assert_eq!(measurer.hit_test_x("iW", f32::NAN, font_size), 0);
        assert_eq!(measurer.hit_test_x("iW", 999.0, font_size), 2);
        // 'i' is 3.0 pt, 'W' is 10.8 pt (total 13.8 pt). x = 4.0 is closer to boundary 1 (3.0) than 2 (13.8).
        assert_eq!(measurer.hit_test_x("iW", 4.0, font_size), 1);
        // x = 10.0 is closer to boundary 2 (13.8) than 1 (3.0).
        assert_eq!(measurer.hit_test_x("iW", 10.0, font_size), 2);
        // Combining cluster 'e\u{0301}' is never split by char_x_offset or hit_test_x.
        let combining = "e\u{0301}W";
        assert_eq!(
            measurer.char_x_offset(combining, 1, font_size),
            0.0,
            "mid-cluster byte snaps to cluster start"
        );
        let hit_mid = measurer.hit_test_x(combining, 4.0, font_size);
        assert!(grapheme_boundaries(combining).contains(&hit_mid));
    }

    #[test]
    fn proportional_selection_rects_match_measured_x_ranges() {
        let measurer = ProportionalMockMeasurer;
        let font_size = 10.0;
        // Single line: "iWm" -> widths: 'i'=2.5, 'W'=9.0, 'm'=9.0.
        let single = "iWm";
        let geom = TextGeometry::new_with_measurer(single, 200.0, font_size, 14.0, &measurer);
        let rects = geom.selection_rects(single, &(1..3));
        assert_eq!(rects.len(), 1);
        assert!((rects[0].x - 2.5).abs() < 1e-4);
        assert!((rects[0].width - 18.0).abs() < 1e-4);
        assert_eq!(
            rects,
            geom.selection_rects_with_measurer(single, &(1..3), &measurer)
        );

        // Multi-line selection across a hard newline.
        let multi = "iiW\nmm1";
        let multi_geom = TextGeometry::new_with_measurer(multi, 200.0, font_size, 14.0, &measurer);
        // Select from second 'i' (byte 1) through second 'm' (byte 6).
        let multi_rects = multi_geom.selection_rects(multi, &(1..6));
        assert_eq!(multi_rects.len(), 2);
        // Line 0: from 'i' (x = 2.5) to end of "iiW" (x = 14.0) plus newline advance (5.5).
        assert!((multi_rects[0].x - 2.5).abs() < 1e-4);
        assert!((multi_rects[0].width - (14.0 - 2.5 + multi_geom.advance)).abs() < 1e-4);
        // Line 1: from start (x = 0.0) across "mm" (width = 18.0).
        assert!((multi_rects[1].x - 0.0).abs() < 1e-4);
        assert!((multi_rects[1].width - 18.0).abs() < 1e-4);
        assert_eq!(
            multi_rects,
            multi_geom.selection_rects_with_measurer(multi, &(1..6), &measurer)
        );

        // Multi-line selection across a soft wrap (no newline advance added).
        let soft = "WWWW";
        let soft_geom = TextGeometry::new_with_measurer(soft, 25.0, font_size, 14.0, &measurer);
        assert_eq!(soft_geom.line_count(), 2);
        let soft_rects = soft_geom.selection_rects(soft, &(1..3));
        assert_eq!(soft_rects.len(), 2);
        assert!((soft_rects[0].x - 9.0).abs() < 1e-4);
        assert!((soft_rects[0].width - 9.0).abs() < 1e-4);
        assert!((soft_rects[1].x - 0.0).abs() < 1e-4);
        assert!((soft_rects[1].width - 9.0).abs() < 1e-4);
    }

    #[test]
    fn deterministic_measurer_matches_legacy_constructors() {
        let text = "Load case 1: gravity\nαβγδε";
        let legacy_lines = wrap_text(text, 40.0, 12.0);
        let measured_lines = wrap_text_with_measurer(text, 40.0, 12.0, &DeterministicTextMeasurer);
        assert_eq!(legacy_lines, measured_lines);

        let legacy_geom = TextGeometry::new(text, 40.0, 12.0, 16.0);
        let measured_geom =
            TextGeometry::new_with_measurer(text, 40.0, 12.0, 16.0, &DeterministicTextMeasurer);
        assert_eq!(legacy_geom, measured_geom);
    }
}
