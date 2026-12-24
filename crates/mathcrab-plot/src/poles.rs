//! Finds where a sampled curve runs off to infinity, so that the automatic
//! range can show the rest of it.

use crate::eval::PlotPoint;

/// Part of the plotted width that is left out beside a pole.
const REACH: f64 = 0.02;
/// The same as a part of the longest piece, for curves with many poles.
const REACH_IN_PIECE: f64 = 0.15;
/// A pole is only looked for where sampling went down to this part of the
/// width; that happens beside a gap or a very steep piece.
const FINE: f64 = 1.0 / 5000.0;

/// Points of every segment that are not right beside a pole.
///
/// Segments without a pole, and curves that are not sampled from left to
/// right, are returned whole.
pub(crate) fn away_from_poles(segments: &[Vec<PlotPoint>]) -> Vec<&[PlotPoint]> {
    let whole = || segments.iter().map(Vec::as_slice).collect();
    let (Some(first), Some(last)) = (
        segments.first().and_then(|segment| segment.first()),
        segments.last().and_then(|segment| segment.last()),
    ) else {
        return Vec::new();
    };
    let width = last.x - first.x;
    let ascending = segments
        .iter()
        .all(|segment| segment.windows(2).all(|pair| pair[0].x < pair[1].x));
    if !ascending || width.is_nan() || width <= 0.0 {
        return whole();
    }
    let longest = segments
        .iter()
        .map(|segment| span(segment))
        .fold(0.0, f64::max);
    let reach = (width * REACH).min(longest * REACH_IN_PIECE);
    segments
        .iter()
        .map(|segment| {
            let from_left = || segment.iter().map(|point| (point.x, point.y));
            let from_right = || segment.iter().rev().map(|point| (-point.x, point.y));
            let mut kept = segment.as_slice();
            if ends_in_pole(from_left, width) {
                let edge = first_x(segment) + reach;
                kept = &kept[kept.partition_point(|point| point.x < edge)..];
            }
            if ends_in_pole(from_right, width) {
                let edge = first_x(segment) + span(segment) - reach;
                kept = &kept[..kept.partition_point(|point| point.x <= edge)];
            }
            kept
        })
        .collect()
}

fn first_x(segment: &[PlotPoint]) -> f64 {
    segment.first().map_or(0.0, |point| point.x)
}

fn span(segment: &[PlotPoint]) -> f64 {
    segment.last().map_or(0.0, |point| point.x) - first_x(segment)
}

/// Whether the values grow faster and faster towards the first point.
///
/// Compares the change over a distance with the change over the next one of
/// twice the size: near a pole the closer one is larger, at an ordinary end
/// (also a steep one like that of a square root) it is smaller.
fn ends_in_pole<I: Iterator<Item = (f64, f64)>>(points: impl Fn() -> I, width: f64) -> bool {
    let mut start = points();
    let (Some((x, _)), Some((next, _))) = (start.next(), start.next()) else {
        return false;
    };
    let near = 4.0 * (next - x);
    if near > 4.0 * width * FINE {
        return false;
    }
    let value_at = |distance: f64| {
        let mut before = None;
        for (at, value) in points() {
            if at >= x + distance {
                let (from, old) = before.unwrap_or((at, value));
                let part = if at > from {
                    (x + distance - from) / (at - from)
                } else {
                    0.0
                };
                return Some(old + (value - old) * part);
            }
            before = Some((at, value));
        }
        None
    };
    let (Some(a), Some(b), Some(c)) = (value_at(near), value_at(2.0 * near), value_at(4.0 * near))
    else {
        // Hardly any room beside the gap: whatever is there is part of it.
        return true;
    };
    (a - b).abs() > 1.15 * (b - c).abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Samples of `f` that get denser towards both ends, as sampling does.
    fn piece(from: f64, to: f64, f: impl Fn(f64) -> f64) -> Vec<PlotPoint> {
        let half = (to - from) * 0.5;
        let mut offsets: Vec<f64> = (0..40).map(|i| half * 0.7f64.powi(i)).collect();
        offsets.reverse();
        let left = offsets.iter().map(|offset| from + offset);
        let right = offsets.iter().rev().skip(1).map(|offset| to - offset);
        left.chain(right)
            .map(|x| PlotPoint { x, y: f(x) })
            .collect()
    }

    fn highest(segments: &[Vec<PlotPoint>]) -> f64 {
        let kept = away_from_poles(segments);
        kept.into_iter()
            .flatten()
            .map(|point| point.y)
            .fold(f64::NEG_INFINITY, f64::max)
    }

    #[test]
    fn both_sides_of_a_pole_are_left_out() {
        let curve = [
            piece(-10.0, 0.0, |x| 1.0 / x),
            piece(0.0, 10.0, |x| 1.0 / x),
        ];
        let top = highest(&curve);
        assert!((2.0..3.0).contains(&top), "{top}");
    }

    #[test]
    fn ordinary_ends_are_kept() {
        for f in [f64::exp, f64::sqrt, |x: f64| x * x, |_: f64| 3.0] {
            let curve = [piece(0.0, 10.0, f)];
            let all = curve[0].iter().map(|point| point.y).fold(0.0, f64::max);
            assert_eq!(highest(&curve), all);
        }
    }

    #[test]
    fn curves_that_run_back_are_kept() {
        let mut curve = piece(0.0, 1.0, |x| 1.0 / x);
        curve.push(PlotPoint { x: 0.0, y: 0.0 });
        assert_eq!(away_from_poles(&[curve.clone()]), [curve.as_slice()]);
    }
}
