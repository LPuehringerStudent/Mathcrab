//! Digital filters: coefficients, gain, delay and response.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::stdlib::real_scalar;
use crate::stdlib::table::Unit;
use crate::stdlib::util::wrong_arity;
use crate::value::Value;

use super::channels::{
    Channels, array, between, complexes, count, from_columns, invalid, real_vector, whole,
};
use super::{C64, dft_1d, parse_win_type, spectral_window};

/// Largest order of the filters given by sections.
const MAX_ORDER: usize = 200;
/// Largest order of a Bessel filter, whose coefficients grow quickly.
const MAX_BESSEL_ORDER: usize = 35;
/// Products of samples and coefficients done one by one.
const DIRECT_PRODUCTS: usize = 4_000_000;
/// Exchanges of the Remez algorithm before it counts as failed.
const MAX_EXCHANGES: usize = 200;

pub(super) fn dispatch(name: &str, args: &[Value]) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "lowpass" | "highpass" => single_edge(name, args),
        "bandpass" | "bandstop" => two_edges(name, args),
        "remez" => remez(args),
        "bessel" => bessel(args),
        "butter" => butter(args),
        "cheby1" => cheby1(args),
        "cheby2" => cheby2(args),
        "iirlow" | "iirhigh" | "iirpass" | "iirstop" => digital(name, args),
        "gain" => gain(args),
        "grpdelay" => group_delay(args),
        "response" => response(args),
        "fftfilt" => fftfilt(args),
        "filtfilt" => filtfilt(args),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Filters with a finite response
// ---------------------------------------------------------------------------

/// Coefficients of an ideal lowpass filter around the middle one.
fn lowpass(edge: f64, length: usize) -> Vec<f64> {
    let middle = (length - 1) as f64 / 2.0;
    (0..length)
        .map(|index| {
            let at = index as f64 - middle;
            if at == 0.0 {
                2.0 * edge
            } else {
                (2.0 * PI * edge * at).sin() / (PI * at)
            }
        })
        .collect()
}

/// The difference of two lowpass filters, under the window `kind`.
fn between_edges(low: f64, high: f64, length: usize, kind: usize) -> Vec<f64> {
    let (above, below) = (lowpass(high, length), lowpass(low, length));
    spectral_window(kind, length)
        .into_iter()
        .zip(above.iter().zip(&below))
        .map(|(weight, (above, below))| weight * (above - below))
        .collect()
}

/// Lowpass filter under a Hanning window.
pub(super) fn smooth_lowpass(edge: f64, length: usize) -> Vec<f64> {
    between_edges(0.0, edge, length, 4)
}

fn single_edge(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    if !(2..=3).contains(&args.len()) {
        return Err(wrong_arity(name, "2 or 3", args.len()));
    }
    let edge = between(&args[0], 0.0, 0.5)?;
    let length = count(&args[1], 2)?;
    let kind = parse_win_type(args, 2)?;
    let (low, high) = if name == "lowpass" {
        (0.0, edge)
    } else {
        (edge, 0.5)
    };
    real_vector(&between_edges(low, high, length, kind), &Unit::plain())
}

fn two_edges(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    if !(3..=4).contains(&args.len()) {
        return Err(wrong_arity(name, "3 or 4", args.len()));
    }
    let (low, high) = edges(&args[0], &args[1])?;
    let length = count(&args[2], 2)?;
    let kind = parse_win_type(args, 3)?;
    let mut taps = between_edges(low, high, length, kind);
    if name == "bandstop" {
        let all = between_edges(0.0, 0.5, length, kind);
        for (tap, all) in taps.iter_mut().zip(all) {
            *tap = all - *tap;
        }
    }
    real_vector(&taps, &Unit::plain())
}

fn edges(low: &Value, high: &Value) -> Result<(f64, f64), ValueError> {
    let (low, high) = (between(low, 0.0, 0.5)?, between(high, 0.0, 0.5)?);
    if low >= high {
        return Err(invalid("the low frequency must be below the high one"));
    }
    Ok((low, high))
}

/// Filter whose largest weighted error on a grid of frequencies is as small
/// as possible, by the method of Parks and McClellan.
fn remez(args: &[Value]) -> Result<Value, ValueError> {
    let [grid, wanted, weights, length] = args else {
        return Err(wrong_arity("remez", "4", args.len()));
    };
    let read = |value: &Value| Ok(Channels::real_vector(value)?.plain()?.reals());
    let (grid, wanted, weights): (Vec<f64>, Vec<f64>, Vec<f64>) =
        (read(grid)?, read(wanted)?, read(weights)?);
    if grid.len() != wanted.len() || grid.len() != weights.len() {
        return Err(invalid("array size mismatch"));
    }
    if grid.iter().any(|at| !(0.0..=0.5).contains(at)) || grid.windows(2).any(|at| at[0] >= at[1]) {
        return Err(invalid(
            "the frequencies must rise and lie between 0 and 0.5",
        ));
    }
    if weights.iter().any(|weight| *weight < 0.0) {
        return Err(invalid("the weights must not be negative"));
    }
    let length = whole(length, 3, 2_000)?;
    let is_even = length % 2 == 0;
    // An even length has the factor cos(πf) in its response.
    let factor = |at: f64| if is_even { (PI * at).cos() } else { 1.0 };
    let points: Vec<Target> = grid
        .iter()
        .zip(wanted.iter().zip(&weights))
        .map(|(&at, (&wanted, &weight))| Target {
            x: (2.0 * PI * at).cos(),
            wanted: wanted / factor(at),
            weight: weight * factor(at),
        })
        .filter(|point| point.weight > 1.0e-9)
        .collect();
    let terms = if is_even { length / 2 } else { length / 2 + 1 };
    let best = exchange(&points, terms)?;
    let samples: Vec<f64> = (0..=(length - 1) / 2)
        .map(|k| {
            let at = k as f64 / length as f64;
            best.at((2.0 * PI * at).cos()) * factor(at)
        })
        .collect();
    let taps: Vec<f64> = (0..length)
        .map(|index| {
            let place = index as f64 - (length - 1) as f64 / 2.0;
            let waves = samples.iter().enumerate().skip(1).map(|(k, sample)| {
                2.0 * sample * (2.0 * PI * k as f64 * place / length as f64).cos()
            });
            (samples[0] + waves.sum::<f64>()) / length as f64
        })
        .collect();
    real_vector(&taps, &Unit::plain())
}

struct Target {
    /// Cosine of the frequency.
    x: f64,
    wanted: f64,
    weight: f64,
}

/// Polynomial through points, in barycentric form.
struct Interpolation {
    nodes: Vec<(f64, f64, f64)>,
}

impl Interpolation {
    fn at(&self, x: f64) -> f64 {
        let (mut above, mut below) = (0.0, 0.0);
        for (node, value, weight) in &self.nodes {
            let distance = x - node;
            if distance.abs() < 1.0e-14 {
                return *value;
            }
            above += weight / distance * value;
            below += weight / distance;
        }
        above / below
    }
}

/// Barycentric weights, scaled so that long products stay in range.
fn barycentric(nodes: &[f64]) -> Vec<f64> {
    let logs: Vec<(f64, f64)> = nodes
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let others = nodes.iter().enumerate().filter(|(j, _)| *j != i);
            others.fold((0.0, 1.0), |(log, sign), (_, other)| {
                let distance = x - other;
                (log - distance.abs().ln(), sign * distance.signum())
            })
        })
        .collect();
    let largest = logs.iter().fold(f64::NEG_INFINITY, |a, b| a.max(b.0));
    logs.iter()
        .map(|(log, sign)| sign * (log - largest).exp())
        .collect()
}

fn exchange(points: &[Target], terms: usize) -> Result<Interpolation, ValueError> {
    let needed = terms + 1;
    let too_coarse = || invalid("the grid of frequencies needs more points for this length");
    if points.len() <= needed {
        return Err(too_coarse());
    }
    let mut chosen: Vec<usize> = (0..needed)
        .map(|k| k * (points.len() - 1) / (needed - 1))
        .collect();
    for _ in 0..MAX_EXCHANGES {
        let nodes: Vec<f64> = chosen.iter().map(|&at| points[at].x).collect();
        let weights = barycentric(&nodes);
        let alternating = |k: usize| if k.is_multiple_of(2) { 1.0 } else { -1.0 };
        let (mut above, mut below) = (0.0, 0.0);
        for (k, &at) in chosen.iter().enumerate() {
            above += weights[k] * points[at].wanted;
            below += alternating(k) * weights[k] / points[at].weight;
        }
        let error = above / below;
        // All points but one define the polynomial.
        let kept = &nodes[..terms];
        let inner = barycentric(kept);
        let best = Interpolation {
            nodes: (0..terms)
                .map(|k| {
                    let point = &points[chosen[k]];
                    let value = point.wanted - alternating(k) * error / point.weight;
                    (point.x, value, inner[k])
                })
                .collect(),
        };
        let errors: Vec<f64> = points
            .iter()
            .map(|point| point.weight * (point.wanted - best.at(point.x)))
            .collect();
        let largest = errors.iter().fold(0.0_f64, |most, e| most.max(e.abs()));
        if largest <= error.abs() * (1.0 + 1.0e-10) || largest < 1.0e-13 {
            return Ok(best);
        }
        // The largest error of each run with one sign.
        let mut peaks: Vec<usize> = Vec::new();
        for (at, value) in errors.iter().enumerate() {
            match peaks.last_mut() {
                Some(last) if errors[*last].signum() == value.signum() => {
                    if value.abs() > errors[*last].abs() {
                        *last = at;
                    }
                }
                _ => peaks.push(at),
            }
        }
        while peaks.len() > needed {
            // Dropping an end keeps the signs alternating.
            if errors[peaks[0]].abs() < errors[peaks[peaks.len() - 1]].abs() {
                peaks.remove(0);
            } else {
                peaks.pop();
            }
        }
        if peaks.len() < needed {
            return Err(too_coarse());
        }
        if peaks == chosen {
            return Ok(best);
        }
        chosen = peaks;
    }
    Err(invalid("no filter found for these requirements"))
}

// ---------------------------------------------------------------------------
// Analog filters
// ---------------------------------------------------------------------------

/// Numerator and denominator by rising powers.
type Section = (Vec<f64>, Vec<f64>);

/// Sections side by side, each with a column for the numerator and one for
/// the denominator.
fn section_table(sections: &[Section]) -> Result<Value, ValueError> {
    let rows = sections
        .iter()
        .map(|(top, bottom)| top.len().max(bottom.len()))
        .max()
        .unwrap_or(1);
    let at = |column: &[f64], row: usize| column.get(row).copied().unwrap_or(0.0);
    let columns: Vec<Vec<C64>> = sections
        .iter()
        .flat_map(|(top, bottom)| [top, bottom])
        .map(|column| {
            (0..rows)
                .map(|row| C64::new(at(column, row), 0.0))
                .collect()
        })
        .collect();
    from_columns(&columns, &Unit::plain())
}

fn positive(value: &Value) -> Result<f64, ValueError> {
    let value = real_scalar(value, "a real number")?;
    if value > 0.0 {
        Ok(value)
    } else {
        Err(invalid("must be greater than 0"))
    }
}

fn above_one(value: &Value) -> Result<f64, ValueError> {
    let value = real_scalar(value, "a real number")?;
    if value > 1.0 {
        Ok(value)
    } else {
        Err(invalid("must be greater than 1"))
    }
}

fn bessel(args: &[Value]) -> Result<Value, ValueError> {
    let [order, scale] = args else {
        return Err(wrong_arity("bessel", "2", args.len()));
    };
    let order = whole(order, 1, MAX_BESSEL_ORDER)?;
    let scale = positive(scale)?;
    // The last coefficient of a reverse Bessel polynomial is 1.
    let mut bottom = vec![1.0; order + 1];
    for k in (0..order).rev() {
        bottom[k] = bottom[k + 1] * ((2 * order - k) * (k + 1)) as f64 / (2 * (order - k)) as f64;
    }
    for (power, coefficient) in bottom.iter_mut().enumerate() {
        *coefficient *= scale.powi(power as i32);
    }
    let top = vec![bottom[0]];
    section_table(&[(top, bottom)])
}

/// Angles of the poles above the axis, the ones close to it first.
fn pole_angles(order: usize) -> impl Iterator<Item = f64> {
    (1..=order / 2).map(move |k| PI * (2 * k - 1) as f64 / (2 * order) as f64)
}

fn butter(args: &[Value]) -> Result<Value, ValueError> {
    let [order] = args else {
        return Err(wrong_arity("butter", "1", args.len()));
    };
    let order = whole(order, 1, MAX_ORDER)?;
    let mut sections: Vec<Section> = pole_angles(order)
        .map(|angle| (vec![1.0], vec![1.0, 2.0 * angle.sin(), 1.0]))
        .collect();
    if order % 2 == 1 {
        sections.push((vec![1.0], vec![1.0, 1.0, 0.0]));
    }
    section_table(&sections)
}

fn cheby1(args: &[Value]) -> Result<Value, ValueError> {
    let [order, ripple] = args else {
        return Err(wrong_arity("cheby1", "2", args.len()));
    };
    let order = whole(order, 1, MAX_ORDER)?;
    let ripple = positive(ripple)?;
    let stretch = (1.0 / ripple).asinh() / order as f64;
    let (sinh, cosh) = (stretch.sinh(), stretch.cosh());
    let mut sections: Vec<Section> = pole_angles(order)
        .map(|angle| {
            let size = (sinh * angle.sin()).powi(2) + (cosh * angle.cos()).powi(2);
            (vec![size], vec![size, 2.0 * sinh * angle.sin(), 1.0])
        })
        .collect();
    if order % 2 == 1 {
        sections.push((vec![sinh], vec![sinh, 1.0, 0.0]));
    } else {
        // The ripple of an even order starts at its lowest value.
        sections[0].0[0] /= (1.0 + ripple * ripple).sqrt();
    }
    section_table(&sections)
}

fn cheby2(args: &[Value]) -> Result<Value, ValueError> {
    let [order, scale, attenuation] = args else {
        return Err(wrong_arity("cheby2", "3", args.len()));
    };
    let order = whole(order, 1, MAX_ORDER)?;
    let (scale, attenuation) = (above_one(scale)?, above_one(attenuation)?);
    let stretch = (attenuation * attenuation - 1.0).sqrt().asinh() / order as f64;
    let (sinh, cosh) = (stretch.sinh(), stretch.cosh());
    let mut sections: Vec<Section> = pole_angles(order)
        .map(|angle| {
            let size = (sinh * angle.sin()).powi(2) + (cosh * angle.cos()).powi(2);
            let zero = (scale / angle.cos()).powi(2);
            let pole = scale * scale / size;
            let damping = 2.0 * scale * sinh * angle.sin() / size;
            (
                vec![pole * zero, 0.0, pole],
                vec![pole * zero, damping * zero, zero],
            )
        })
        .collect();
    if order % 2 == 1 {
        let pole = scale / sinh;
        sections.push((vec![pole], vec![pole, 1.0, 0.0]));
    }
    section_table(&sections)
}

// ---------------------------------------------------------------------------
// Digital filters from analog ones
// ---------------------------------------------------------------------------

fn product(a: &[C64], b: &[C64]) -> Vec<C64> {
    let mut out = vec![C64::zero(); a.len() + b.len() - 1];
    for (i, a) in a.iter().enumerate() {
        for (j, b) in b.iter().enumerate() {
            out[i + j] = out[i + j].add(a.mul(*b));
        }
    }
    out
}

/// `Σ c·above^k·below^(degree - k)`.
fn composed(coefficients: &[C64], degree: usize, above: &[C64], below: &[C64]) -> Vec<C64> {
    let power = |base: &[C64], count: usize| {
        (0..count).fold(vec![C64::new(1.0, 0.0)], |out, _| product(&out, base))
    };
    let mut sum = vec![C64::zero(); degree * (above.len() - 1) + 1];
    for (k, coefficient) in coefficients.iter().enumerate().take(degree + 1) {
        let term = product(&power(above, k), &power(below, degree - k));
        for (sum, term) in sum.iter_mut().zip(term) {
            *sum = sum.add(term.mul(*coefficient));
        }
    }
    sum
}

/// The bilinear transform of each section, with the band moved to where it
/// belongs.
fn digital(name: &str, args: &[Value]) -> Result<Value, ValueError> {
    let has_band = matches!(name, "iirpass" | "iirstop");
    let expected = if has_band { 3 } else { 2 };
    if args.len() != expected {
        return Err(wrong_arity(
            name,
            if has_band { "3" } else { "2" },
            args.len(),
        ));
    }
    let filter = Channels::new(&args[0])?.plain()?;
    if filter.cols % 2 != 0 {
        return Err(invalid(
            "the coefficients need pairs of columns, as butter gives them",
        ));
    }
    let open = |value: &Value| match real_scalar(value, "a real number")? {
        edge if edge > 0.0 && edge < 0.5 => Ok(edge),
        _ => Err(invalid("must be above 0 and below 0.5")),
    };
    // The analog frequency is `scale·above/below` in the digital one.
    let (above, below) = if has_band {
        let (low, high) = (open(&args[1])?, open(&args[2])?);
        if low >= high {
            return Err(invalid("the low frequency must be below the high one"));
        }
        let middle = (PI * (low + high)).cos() / (PI * (high - low)).cos();
        let width = (PI * (high - low)).tan();
        if name == "iirpass" {
            let above = [1.0, -2.0 * middle, 1.0].map(|value| value / width);
            (above.to_vec(), vec![1.0, 0.0, -1.0])
        } else {
            let above = [width, 0.0, -width];
            (above.to_vec(), vec![1.0, -2.0 * middle, 1.0])
        }
    } else {
        let edge = (PI * open(&args[1])?).tan();
        if name == "iirlow" {
            (vec![1.0 / edge, -1.0 / edge], vec![1.0, 1.0])
        } else {
            (vec![edge, edge], vec![1.0, -1.0])
        }
    };
    let (above, below) = (complexes(&above), complexes(&below));
    let rows = (filter.rows - 1) * (above.len() - 1) + 1;
    let mut columns = Vec::with_capacity(filter.cols);
    for pair in 0..filter.cols / 2 {
        let top = filter.column(2 * pair);
        let bottom = filter.column(2 * pair + 1);
        let last = |column: &[C64]| column.iter().rposition(|value| value.abs2() > 0.0);
        let degree = last(&top).max(last(&bottom)).unwrap_or(0);
        let mut sides = [&top, &bottom].map(|side| composed(side, degree, &above, &below));
        let first = sides[1][0];
        if first.abs2() == 0.0 {
            return Err(invalid("the filter has no response at this frequency"));
        }
        for side in &mut sides {
            for value in side.iter_mut() {
                *value = value.over(first);
            }
            side.resize(rows, C64::zero());
        }
        columns.extend(sides);
    }
    from_columns(&columns, &Unit::plain())
}

// ---------------------------------------------------------------------------
// What a filter does
// ---------------------------------------------------------------------------

/// Sections as pairs of columns, the second one with 1 in front. A filter
/// with one column has a finite response.
struct Digital {
    sections: Vec<(Vec<C64>, Option<Vec<C64>>)>,
}

impl Digital {
    fn new(value: &Value) -> Result<Self, ValueError> {
        let filter = Channels::new(value)?.plain()?;
        if filter.cols == 1 {
            return Ok(Self {
                sections: vec![(filter.data, None)],
            });
        }
        if filter.cols % 2 != 0 {
            return Err(invalid(
                "a filter needs one column, or two columns for each section",
            ));
        }
        let sections = (0..filter.cols / 2).map(|pair| {
            let (mut top, mut bottom) = (filter.column(2 * pair), filter.column(2 * pair + 1));
            let first = bottom[0];
            if first.abs2() == 0.0 {
                return Err(invalid("the first number of a denominator must not be 0"));
            }
            for value in top.iter_mut().chain(&mut bottom) {
                *value = value.over(first);
            }
            Ok((top, Some(bottom)))
        });
        Ok(Self {
            sections: sections.collect::<Result<_, _>>()?,
        })
    }

    fn gain(&self, frequency: f64) -> Result<C64, ValueError> {
        let mut gain = C64::new(1.0, 0.0);
        for (top, bottom) in &self.sections {
            gain = gain.mul(response_at(top, frequency, false));
            if let Some(bottom) = bottom {
                let below = response_at(bottom, frequency, false);
                if below.abs2() == 0.0 {
                    return Err(ValueError::DivisionByZero);
                }
                gain = gain.over(below);
            }
        }
        Ok(gain)
    }

    /// Samples from the turned phase of the response at a frequency.
    fn delay(&self, frequency: f64) -> Option<f64> {
        let of = |side: &[C64]| {
            let value = response_at(side, frequency, false);
            let size: f64 = side.iter().map(|value| value.abs2()).sum();
            (value.abs2() > 1.0e-20 * size)
                .then(|| response_at(side, frequency, true).over(value).re)
        };
        self.sections.iter().try_fold(0.0, |delay, (top, bottom)| {
            let below = match bottom {
                Some(bottom) => of(bottom)?,
                None => 0.0,
            };
            Some(delay + of(top)? - below)
        })
    }

    /// `length` samples of the response to a signal followed by zeros.
    fn run(&self, signal: &[C64], length: usize) -> Vec<C64> {
        let mut signal = signal.to_vec();
        signal.resize(length, C64::zero());
        for (top, bottom) in &self.sections {
            let mut out: Vec<C64> = Vec::with_capacity(length);
            for at in 0..length {
                let mut value = C64::zero();
                for (back, weight) in top.iter().enumerate().take(at + 1) {
                    value = value.add(weight.mul(signal[at - back]));
                }
                let earlier = bottom.iter().flatten().enumerate().take(at + 1).skip(1);
                for (back, weight) in earlier {
                    value = value.sub(weight.mul(out[at - back]));
                }
                out.push(value);
            }
            signal = out;
        }
        signal
    }
}

/// `Σ c·exp(-2πi·f·k)`, with a factor `k` for the slope of the phase.
fn response_at(coefficients: &[C64], frequency: f64, by_index: bool) -> C64 {
    let terms = coefficients.iter().enumerate();
    terms.fold(C64::zero(), |sum, (k, coefficient)| {
        let size = if by_index { k as f64 } else { 1.0 };
        let turn = C64::from_polar(size, -2.0 * PI * frequency * k as f64);
        sum.add(coefficient.mul(turn))
    })
}

fn gain(args: &[Value]) -> Result<Value, ValueError> {
    let [filter, frequency] = args else {
        return Err(wrong_arity("gain", "2", args.len()));
    };
    let filter = Digital::new(filter)?;
    if !matches!(
        frequency,
        Value::Vector(_) | Value::Matrix(_) | Value::Range(_)
    ) {
        let gain = filter.gain(between(frequency, 0.0, 1.0)?)?;
        return array(1, 1, &[gain], &Unit::plain()).map(first_element);
    }
    let frequencies = Channels::real_vector(frequency)?.plain()?.reals();
    if frequencies.iter().any(|at| !(0.0..=1.0).contains(at)) {
        return Err(invalid("must be between 0 and 1"));
    }
    let gains = frequencies.into_iter().map(|at| filter.gain(at));
    let gains = gains.collect::<Result<Vec<_>, _>>()?;
    array(gains.len(), 1, &gains, &Unit::plain())
}

fn first_element(value: Value) -> Value {
    match value {
        Value::Vector(mut items) if items.len() == 1 => items.remove(0),
        other => other,
    }
}

fn group_delay(args: &[Value]) -> Result<Value, ValueError> {
    let [filter, half] = args else {
        return Err(wrong_arity("grpdelay", "2", args.len()));
    };
    let filter = Digital::new(filter)?;
    let half = count(half, 1)?;
    let delays: Vec<f64> = (0..2 * half)
        .map(|k| {
            let at = k as f64 / (2 * half) as f64;
            // The phase jumps where the response is zero, but the delays
            // beside that frequency agree.
            filter.delay(at).unwrap_or_else(|| {
                let beside = [at - 1.0e-4, at + 1.0e-4].map(|at| filter.delay(at).unwrap_or(0.0));
                (beside[0] + beside[1]) / 2.0
            })
        })
        .collect();
    real_vector(&delays, &Unit::plain())
}

fn response(args: &[Value]) -> Result<Value, ValueError> {
    let [signal, filter, length] = args else {
        return Err(wrong_arity("response", "3", args.len()));
    };
    let signal = Channels::new(signal)?;
    let filter = Digital::new(filter)?;
    let length = count(length, 1)?;
    signal.each_channel(|samples| {
        let used = samples.len().min(length);
        Ok(filter.run(&samples[..used], length))
    })
}

/// Response of a filter with one column over the full length.
fn fftfilt(args: &[Value]) -> Result<Value, ValueError> {
    if !(2..=3).contains(&args.len()) {
        return Err(wrong_arity("fftfilt", "2 or 3", args.len()));
    }
    let signal = Channels::new(&args[0])?;
    let filter = Channels::vector(&args[1])?.plain()?;
    // The length of the transforms only changes how the result is computed.
    if let Some(length) = args.get(2) {
        count(length, 1)?;
    }
    let is_real = signal.is_real() && filter.is_real();
    signal.each_channel(|samples| {
        let length = samples.len() + filter.rows - 1;
        if samples.len() * filter.rows <= DIRECT_PRODUCTS {
            return Ok(product(samples, &filter.data));
        }
        let transform = |values: &[C64]| {
            let mut padded = values.to_vec();
            padded.resize(length.next_power_of_two(), C64::zero());
            dft_1d(&padded, -1.0)
        };
        let (samples, taps) = (transform(samples)?, transform(&filter.data)?);
        let products: Vec<C64> = samples.iter().zip(&taps).map(|(a, b)| a.mul(*b)).collect();
        let scale = 1.0 / products.len() as f64;
        let mut out = dft_1d(&products, 1.0)?;
        out.truncate(length);
        for value in &mut out {
            *value = value.scale(scale);
            if is_real {
                value.im = 0.0;
            }
        }
        Ok(out)
    })
}

/// The filter forwards and then backwards, which leaves no delay.
fn filtfilt(args: &[Value]) -> Result<Value, ValueError> {
    let [signal, filter] = args else {
        return Err(wrong_arity("filtfilt", "2", args.len()));
    };
    let signal = Channels::new(signal)?;
    let filter = Digital::new(filter)?;
    signal.each_channel(|samples| {
        let mut out = filter.run(samples, samples.len());
        out.reverse();
        let mut out = filter.run(&out, samples.len());
        out.reverse();
        Ok(out)
    })
}
