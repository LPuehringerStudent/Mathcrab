//! Deterministic source-to-layout geometry bridge for the math editor.
//!
//! `mathcrab-render` currently lays out ASTs without parser spans. This
//! module maps draw-op text runs back onto linear source byte ranges in
//! deterministic shaper coordinates (0.6 em advance, 0.8 em ascent, 0.2 em
//! descent), then provides caret placement, selection rectangles and pointer
//! hit-testing. The layout paint pass remains the only source of typeset
//! geometry; this bridge supplies the editor's inverse mapping.

use std::ops::Range;

use mathcrab_render::{LayoutStyle, TextShaper};

use crate::domain::MathLayout;
use crate::render_bridge::{DrawOp, Point, Rect, math_layout_to_draw_ops, text_width_estimate};

/// Deterministic shaper advance ratio in em units.
pub const DETERMINISTIC_ADVANCE_EM: f32 = 0.6;
/// Deterministic shaper ascent ratio in em units.
pub const DETERMINISTIC_ASCENT_EM: f32 = 0.8;
/// Deterministic shaper descent ratio in em units.
pub const DETERMINISTIC_DESCENT_EM: f32 = 0.2;

/// Caret line geometry in content-local document points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaretGeometry {
    /// Horizontal caret position in content-local points.
    pub x: f32,
    /// Baseline y position in content-local points.
    pub baseline: f32,
    /// Effective font size in points.
    pub font_size: f32,
}

impl CaretGeometry {
    /// Top of the caret line.
    pub fn top(&self) -> f32 {
        self.baseline - self.font_size * DETERMINISTIC_ASCENT_EM
    }

    /// Bottom of the caret line.
    pub fn bottom(&self) -> f32 {
        self.baseline + self.font_size * DETERMINISTIC_DESCENT_EM
    }

    /// Caret rectangle of the given width.
    pub fn rect(&self, width: f32) -> Rect {
        let height = (self.bottom() - self.top()).max(0.0);
        Rect::new(self.x, self.top(), width.max(0.0), height)
    }
}

/// One mapped draw-op text run.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutSpan {
    /// Source byte range covered by this run.
    pub source: Range<usize>,
    /// Run top-left origin in content-local points.
    pub origin: Point,
    /// Baseline y coordinate in content-local points.
    pub baseline: f32,
    /// Run font size in points.
    pub font_size: f32,
    /// Deterministic per-character advance in points.
    pub advance: f32,
    /// Source byte range for each display character, when mapped.
    pub char_sources: Vec<Option<Range<usize>>>,
    /// Source byte offset at each display caret slot (`len == chars + 1`).
    pub boundaries: Vec<usize>,
}

impl LayoutSpan {
    /// Number of display characters in this run.
    pub fn char_count(&self) -> usize {
        self.char_sources.len()
    }

    /// Run width in points.
    pub fn width(&self) -> f32 {
        self.advance * self.char_count() as f32
    }

    /// Run bounding rectangle in content-local points.
    pub fn rect(&self) -> Rect {
        let top = self.baseline - self.font_size * DETERMINISTIC_ASCENT_EM;
        let height = self.font_size * (DETERMINISTIC_ASCENT_EM + DETERMINISTIC_DESCENT_EM);
        Rect::new(self.origin.x, top, self.width(), height)
    }

    /// Caret geometry at a character boundary slot.
    pub fn caret_at_slot(&self, slot: usize) -> CaretGeometry {
        let slot = slot.min(self.char_count());
        CaretGeometry {
            x: self.origin.x + self.advance * slot as f32,
            baseline: self.baseline,
            font_size: self.font_size,
        }
    }

    /// Find the slot whose source boundary is closest to `offset`.
    pub fn slot_for_source(&self, offset: usize) -> usize {
        let mut best_slot = 0usize;
        let mut best_distance = usize::MAX;
        for (slot, &boundary) in self.boundaries.iter().enumerate() {
            let distance = boundary.abs_diff(offset);
            if distance <= best_distance {
                best_distance = distance;
                best_slot = slot;
            }
        }
        best_slot
    }

    /// Caret geometry for a source offset clamped to this run.
    pub fn caret_for_source(&self, offset: usize) -> CaretGeometry {
        let offset = offset.clamp(self.source.start, self.source.end);
        self.caret_at_slot(self.slot_for_source(offset))
    }

    /// Selection rectangle clipped to this run, if the range intersects it.
    pub fn selection_rect(&self, range: &Range<usize>) -> Option<Rect> {
        let start = range.start.max(self.source.start);
        let end = range.end.min(self.source.end);
        if start >= end {
            return None;
        }
        let start_slot = self.slot_for_source(start);
        let end_slot = self.slot_for_source(end);
        let x1 = self.caret_at_slot(start_slot).x;
        let x2 = self.caret_at_slot(end_slot).x;
        let (x, width) = if x2 >= x1 {
            (x1, x2 - x1)
        } else {
            (x2, x1 - x2)
        };
        if width <= 0.0 {
            return None;
        }
        let top = self.baseline - self.font_size * DETERMINISTIC_ASCENT_EM;
        let height = self.font_size * (DETERMINISTIC_ASCENT_EM + DETERMINISTIC_DESCENT_EM);
        Some(Rect::new(x, top, width, height))
    }
}

/// Source-mapped deterministic geometry for one math layout or linear line.
#[derive(Debug, Clone, PartialEq)]
pub struct MathGeometry {
    /// Mapped text runs in draw order.
    pub spans: Vec<LayoutSpan>,
    /// Content bounds in content-local points.
    pub bounds: Rect,
    /// Source byte length used for clamping.
    pub source_len: usize,
    /// Fallback font size in points.
    pub font_size: f32,
    /// Fallback baseline y coordinate.
    pub baseline: f32,
}

impl MathGeometry {
    /// Build geometry by mapping a [`MathLayout`]'s draw ops back to source.
    pub fn from_math_layout(source: &str, layout: &MathLayout, style: &LayoutStyle) -> Self {
        let ops = math_layout_to_draw_ops(layout, style, Point::default());
        let width = layout.content_width(style).max(1.0);
        let height = layout.content_height().max(1.0);
        let font_size = style.font_size.max(0.0);
        let baseline = layout.body.metrics().baseline.0;
        let mut spans = Vec::new();
        let mut cursor = 0usize;
        let mut fallback_run: Option<(Point, f32, f32, f32)> = None;

        for op in &ops {
            let DrawOp::TextRun {
                origin,
                baseline: run_baseline,
                text,
                font_size: run_font_size,
                muted,
                ..
            } = op
            else {
                continue;
            };
            if text.is_empty() || *muted {
                continue;
            }
            if let Some((char_sources, next_cursor, range)) = map_run(source, cursor, text) {
                let advance = run_font_size.max(0.0) * DETERMINISTIC_ADVANCE_EM;
                let boundaries = build_boundaries(&range, &char_sources);
                spans.push(LayoutSpan {
                    source: range,
                    origin: *origin,
                    baseline: *run_baseline,
                    font_size: *run_font_size,
                    advance,
                    char_sources,
                    boundaries,
                });
                cursor = next_cursor;
            } else if fallback_run.is_none() {
                fallback_run = Some((
                    *origin,
                    *run_baseline,
                    *run_font_size,
                    text_width_estimate(text, *run_font_size),
                ));
            }
        }

        if spans.is_empty() && !source.is_empty() {
            if let Some((origin, run_baseline, run_font_size, run_width)) = fallback_run {
                let char_sources = contiguous_char_sources(source);
                let count = char_sources.len();
                let advance = if count > 0 {
                    (run_width / count as f32).max(0.001)
                } else {
                    DETERMINISTIC_ADVANCE_EM * run_font_size
                };
                let range = 0..source.len();
                let boundaries = build_boundaries(&range, &char_sources);
                spans.push(LayoutSpan {
                    source: range,
                    origin,
                    baseline: run_baseline,
                    font_size: run_font_size,
                    advance,
                    char_sources,
                    boundaries,
                });
            } else {
                let char_sources = contiguous_char_sources(source);
                let count = char_sources.len();
                let advance = if count > 0 {
                    (width / count as f32).max(0.001)
                } else {
                    DETERMINISTIC_ADVANCE_EM * font_size
                };
                let range = 0..source.len();
                let boundaries = build_boundaries(&range, &char_sources);
                spans.push(LayoutSpan {
                    source: range,
                    origin: Point { x: 0.0, y: 0.0 },
                    baseline: height * DETERMINISTIC_ASCENT_EM,
                    font_size,
                    advance,
                    char_sources,
                    boundaries,
                });
            }
        }

        Self {
            spans,
            bounds: Rect::new(0.0, 0.0, width, height),
            source_len: source.len(),
            font_size,
            baseline,
        }
    }

    /// Build deterministic geometry for a single linear source line.
    pub fn from_linear_source(source: &str, font_size: f32) -> Self {
        let font_size = if font_size.is_finite() {
            font_size.max(0.0)
        } else {
            0.0
        };
        let advance = font_size * DETERMINISTIC_ADVANCE_EM;
        let baseline = font_size * DETERMINISTIC_ASCENT_EM;
        let char_sources = contiguous_char_sources(source);
        let count = char_sources.len();
        let range = 0..source.len();
        let boundaries = build_boundaries(&range, &char_sources);
        let span = LayoutSpan {
            source: range,
            origin: Point { x: 0.0, y: 0.0 },
            baseline,
            font_size,
            advance,
            char_sources,
            boundaries,
        };
        Self {
            spans: vec![span],
            bounds: Rect::new(
                0.0,
                0.0,
                advance * count as f32,
                font_size * (DETERMINISTIC_ASCENT_EM + DETERMINISTIC_DESCENT_EM),
            ),
            source_len: source.len(),
            font_size,
            baseline,
        }
    }

    /// Caret line geometry for a source byte offset.
    pub fn caret_geometry(&self, offset: usize) -> CaretGeometry {
        if self.spans.is_empty() {
            return CaretGeometry {
                x: 0.0,
                baseline: self.baseline,
                font_size: self.font_size,
            };
        }
        let offset = offset.min(self.source_len);
        let mut best_span: Option<&LayoutSpan> = None;
        let mut best_distance = usize::MAX;
        for span in &self.spans {
            let distance = if offset < span.source.start {
                span.source.start.saturating_sub(offset)
            } else {
                offset.saturating_sub(span.source.end)
            };
            if distance < best_distance {
                best_distance = distance;
                best_span = Some(span);
                if distance == 0 {
                    break;
                }
            }
        }
        match best_span {
            Some(span) => span.caret_for_source(offset),
            None => CaretGeometry {
                x: 0.0,
                baseline: self.baseline,
                font_size: self.font_size,
            },
        }
    }

    /// Selection highlight rectangles for a source byte range.
    ///
    /// A selection across a fraction/script produces one rectangle per
    /// source-mapped layout run it intersects.
    pub fn selection_rects(&self, range: &Range<usize>) -> Vec<Rect> {
        if range.start >= range.end {
            return Vec::new();
        }
        let range = range.start.min(self.source_len)..range.end.min(self.source_len);
        let mut rects = Vec::new();
        for span in &self.spans {
            if let Some(rect) = span.selection_rect(&range) {
                rects.push(rect);
            }
        }
        rects
    }

    /// Map a content-local pointer point to the nearest source byte offset.
    pub fn hit_test(&self, point: Point) -> usize {
        if self.spans.is_empty() {
            return 0;
        }
        let mut best_span = &self.spans[0];
        let mut best_distance = f32::INFINITY;
        for span in &self.spans {
            let rect = span.rect();
            let dx = if point.x < rect.x {
                rect.x - point.x
            } else if point.x > rect.right() {
                point.x - rect.right()
            } else {
                0.0
            };
            let dy = if point.y < rect.y {
                rect.y - point.y
            } else if point.y > rect.bottom() {
                point.y - rect.bottom()
            } else {
                0.0
            };
            let distance = dx * dx + dy * dy;
            if distance < best_distance {
                best_distance = distance;
                best_span = span;
            }
        }
        let slot = if best_span.advance > 0.0 {
            ((point.x - best_span.origin.x) / best_span.advance)
                .round()
                .clamp(0.0, best_span.char_count() as f32) as usize
        } else {
            0
        };
        best_span
            .boundaries
            .get(slot)
            .copied()
            .unwrap_or(best_span.source.end)
    }
}

fn contiguous_char_sources(source: &str) -> Vec<Option<Range<usize>>> {
    source
        .char_indices()
        .map(|(byte, ch)| Some(byte..byte + ch.len_utf8()))
        .collect()
}

fn build_boundaries(source: &Range<usize>, char_sources: &[Option<Range<usize>>]) -> Vec<usize> {
    let count = char_sources.len();
    let mut boundaries = vec![source.start; count + 1];
    let mut position = source.start;
    for (index, char_source) in char_sources.iter().enumerate() {
        match char_source {
            Some(range) => {
                if index == 0 || boundaries[index] < range.start {
                    boundaries[index] = range.start;
                }
                boundaries[index + 1] = range.end;
                position = range.end;
            }
            None => {
                boundaries[index] = position;
                boundaries[index + 1] = position;
            }
        }
    }
    for index in 1..boundaries.len() {
        if boundaries[index] < boundaries[index - 1] {
            boundaries[index] = boundaries[index - 1];
        }
    }
    boundaries
}

fn normalize_glyph(ch: char) -> char {
    match ch {
        '−' => '-',
        '·' => '*',
        other => other,
    }
}

type CharSources = Vec<Option<Range<usize>>>;
type RunMapping = (CharSources, usize, Range<usize>);

fn map_run(source: &str, cursor: usize, text: &str) -> Option<RunMapping> {
    if text.is_empty() {
        return None;
    }
    let cursor = cursor.min(source.len());
    let source_slice = &source[cursor..];

    if !text.chars().any(|ch| ch == '−' || ch == '·')
        && let Some(relative) = source_slice.find(text)
    {
        let start = cursor + relative;
        let mut char_sources = Vec::with_capacity(text.chars().count());
        let mut byte = start;
        for ch in text.chars() {
            let end = byte + ch.len_utf8();
            char_sources.push(Some(byte..end));
            byte = end;
        }
        if byte <= source.len() {
            return Some((char_sources, byte, start..byte));
        }
    }

    let mut char_sources = Vec::with_capacity(text.chars().count());
    let mut search_from = cursor;
    let mut min_start: Option<usize> = None;
    let mut max_end = cursor;

    for ch in text.chars() {
        if ch.is_whitespace() {
            if let Some(next) = source[search_from..].chars().next()
                && next.is_whitespace()
            {
                let end = search_from + next.len_utf8();
                char_sources.push(Some(search_from..end));
                search_from = end;
            } else {
                char_sources.push(None);
            }
            continue;
        }
        let target = normalize_glyph(ch);
        let mut found: Option<(usize, usize)> = None;
        for (relative, source_char) in source[search_from..].char_indices() {
            if normalize_glyph(source_char) == target {
                let start = search_from + relative;
                found = Some((start, source_char.len_utf8()));
                break;
            }
        }
        let (start, len) = found?;
        let end = start + len;
        if min_start.is_none() {
            min_start = Some(start);
        }
        max_end = end;
        char_sources.push(Some(start..end));
        search_from = end;
    }

    let start = min_start?;
    if !char_sources.iter().any(Option::is_some) {
        return None;
    }
    Some((char_sources, search_from, start..max_end))
}

/// Return deterministic text metrics ratios from the layout shaper default.
pub fn deterministic_metrics_match(shaper: &dyn TextShaper) -> bool {
    let metrics = shaper.measure("x", 10.0, mathcrab_render::TextStyle::NORMAL);
    (metrics.width.0 - 10.0 * DETERMINISTIC_ADVANCE_EM).abs() < 1e-4
        && (metrics.baseline.0 - 10.0 * DETERMINISTIC_ASCENT_EM).abs() < 1e-4
        && (metrics.height.0 - 10.0 * (DETERMINISTIC_ASCENT_EM + DETERMINISTIC_DESCENT_EM)).abs()
            < 1e-4
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{BinOp, Expr};
    use mathcrab_render::{DeterministicShaper, layout};

    fn style() -> LayoutStyle {
        LayoutStyle::new(12.0)
    }

    fn geometry_for(source: &str, expr: &Expr) -> (MathGeometry, MathLayout) {
        let body = layout(expr, &style());
        let math_layout = MathLayout { head: None, body };
        let geometry = MathGeometry::from_math_layout(source, &math_layout, &style());
        (geometry, math_layout)
    }

    #[test]
    fn fraction_click_maps_to_numerator_and_denominator_source() {
        let expr = Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(Expr::Number(2.0)),
        };
        let source = "(1)/(2)";
        let (geometry, _) = geometry_for(source, &expr);
        assert_eq!(geometry.spans.len(), 2);
        assert_eq!(geometry.spans[0].source, 1..2);
        assert_eq!(geometry.spans[1].source, 5..6);

        let numerator = geometry.spans[0].rect();
        let click_num = Point {
            x: numerator.x + 0.1,
            y: numerator.y + numerator.height / 2.0,
        };
        let hit_num = geometry.hit_test(click_num);
        assert!((1..=2).contains(&hit_num), "numerator hit was {hit_num}");

        let denominator = geometry.spans[1].rect();
        let click_den = Point {
            x: denominator.x + 0.1,
            y: denominator.y + denominator.height / 2.0,
        };
        let hit_den = geometry.hit_test(click_den);
        assert!((5..=6).contains(&hit_den), "denominator hit was {hit_den}");

        let num_caret = geometry.caret_geometry(1);
        let den_caret = geometry.caret_geometry(5);
        assert!(num_caret.baseline < den_caret.baseline);
        assert!(num_caret.top() >= 0.0);
        assert!(num_caret.bottom() <= geometry.bounds.height + 1e-4);

        let rects = geometry.selection_rects(&(1..6));
        assert_eq!(rects.len(), 2);
        assert!(rects[0].y < rects[1].y);
        assert!(geometry.selection_rects(&(1..1)).is_empty());
    }

    #[test]
    fn superscript_and_radical_map_to_script_and_radicand() {
        let power = Expr::Binary {
            op: BinOp::Pow,
            lhs: Box::new(Expr::Ident("x".into())),
            rhs: Box::new(Expr::Number(2.0)),
        };
        let (geometry, _) = geometry_for("x^2", &power);
        assert_eq!(geometry.spans.len(), 2);
        assert_eq!(geometry.spans[0].source, 0..1);
        assert_eq!(geometry.spans[1].source, 2..3);
        let script_rect = geometry.spans[1].rect();
        let hit_script = geometry.hit_test(Point {
            x: script_rect.x + 0.1,
            y: script_rect.y + script_rect.height / 2.0,
        });
        assert!((2..=3).contains(&hit_script));
        assert!(geometry.caret_geometry(2).baseline < geometry.caret_geometry(0).baseline);

        let radical = Expr::Call {
            name: "sqrt".into(),
            args: vec![Expr::Number(16.0)],
        };
        let (geometry, _) = geometry_for("sqrt(16)", &radical);
        assert_eq!(geometry.spans.len(), 1);
        assert_eq!(geometry.spans[0].source, 5..7);
        let radicand = geometry.spans[0].rect();
        let hit_radicand = geometry.hit_test(Point {
            x: radicand.x + radicand.width * 0.25,
            y: radicand.y + radicand.height / 2.0,
        });
        assert!((5..=7).contains(&hit_radicand));
    }

    #[test]
    fn head_and_unicode_source_mapping_stays_within_utf8_boundaries() {
        let statement = mathcrab_core::Statement::Define {
            name: "F".into(),
            expr: Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Ident("α".into())),
                rhs: Box::new(Expr::Number(2.0)),
            },
        };
        let source = "F := (α/2)";
        let math_layout = {
            let body = layout(
                match &statement {
                    mathcrab_core::Statement::Define { expr, .. } => expr,
                    _ => unreachable!(),
                },
                &style(),
            );
            MathLayout {
                head: Some("F := ".into()),
                body,
            }
        };
        let geometry = MathGeometry::from_math_layout(source, &math_layout, &style());
        assert!(geometry.spans.len() >= 3);
        for span in &geometry.spans {
            assert!(source.is_char_boundary(span.source.start));
            assert!(source.is_char_boundary(span.source.end));
            for &boundary in &span.boundaries {
                assert!(boundary <= source.len());
                assert!(source.is_char_boundary(boundary));
            }
        }
        for offset in 0..=source.len() {
            let caret = geometry.caret_geometry(offset);
            assert!(caret.x.is_finite());
            assert!(caret.top().is_finite());
            assert!(caret.bottom() >= caret.top());
        }
        let alpha_span = geometry
            .spans
            .iter()
            .find(|span| source[span.source.clone()].contains('α'))
            .expect("alpha mapped");
        let rect = alpha_span.rect();
        let hit = geometry.hit_test(Point {
            x: rect.x + 0.1,
            y: rect.y + rect.height / 2.0,
        });
        assert!(source.is_char_boundary(hit));
        assert!(alpha_span.source.contains(&hit) || hit == alpha_span.source.end);
    }

    #[test]
    fn linear_source_geometry_tracks_graphemes_and_selection() {
        let source = "α + 🙂 / 2";
        let geometry = MathGeometry::from_linear_source(source, 10.0);
        assert_eq!(geometry.spans.len(), 1);
        assert_eq!(geometry.source_len, source.len());
        assert_eq!(geometry.hit_test(Point { x: 0.0, y: 4.0 }), 0);
        let end_hit = geometry.hit_test(Point {
            x: geometry.bounds.width + 100.0,
            y: 4.0,
        });
        assert_eq!(end_hit, source.len());
        let emoji_start = source.find('🙂').unwrap();
        let rects = geometry.selection_rects(&(emoji_start..emoji_start + '🙂'.len_utf8()));
        assert_eq!(rects.len(), 1);
        assert!(rects[0].width > 0.0);
        let caret = geometry.caret_geometry(emoji_start);
        assert!(caret.x > 0.0);
        assert!(caret.x < geometry.bounds.width);
    }

    #[test]
    fn unmatched_fallback_layout_still_maps_without_panicking() {
        let expr = Expr::Compare {
            op: mathcrab_core::CompareOp::Eq,
            lhs: Box::new(Expr::Ident("x".into())),
            rhs: Box::new(Expr::Number(2.0)),
        };
        let source = "x == 2";
        let (geometry, _) = geometry_for(source, &expr);
        assert!(!geometry.spans.is_empty());
        for offset in [0, 1, source.len(), source.len() + 5] {
            let caret = geometry.caret_geometry(offset);
            assert!(caret.x.is_finite());
            assert!(
                geometry.hit_test(Point {
                    x: caret.x,
                    y: caret.baseline
                }) <= source.len()
            );
        }
    }

    #[test]
    fn deterministic_shaper_matches_geometry_constants() {
        assert!(deterministic_metrics_match(&DeterministicShaper::default()));
    }
}
