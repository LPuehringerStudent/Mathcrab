//! Power-of-two Fourier transforms: a radix-4 Stockham algorithm.
//!
//! Data is held in groups of four real and four imaginary parts so that every
//! butterfly after the first stage works on whole groups. A Stockham transform
//! writes each stage to a second buffer in natural order and needs no
//! bit-reversal permutation.

use std::cell::RefCell;
use std::f64::consts::PI;

use super::C64;

const LANES: usize = 4;

/// Real and imaginary parts of four consecutive elements.
#[derive(Clone, Copy)]
struct Group {
    re: [f64; LANES],
    im: [f64; LANES],
}

#[inline(always)]
fn zip(a: [f64; LANES], b: [f64; LANES], f: impl Fn(f64, f64) -> f64) -> [f64; LANES] {
    std::array::from_fn(|lane| f(a[lane], b[lane]))
}

impl Group {
    const ZERO: Self = Self {
        re: [0.0; LANES],
        im: [0.0; LANES],
    };

    #[inline(always)]
    fn add(self, other: Self) -> Self {
        Self {
            re: zip(self.re, other.re, |a, b| a + b),
            im: zip(self.im, other.im, |a, b| a + b),
        }
    }

    #[inline(always)]
    fn sub(self, other: Self) -> Self {
        Self {
            re: zip(self.re, other.re, |a, b| a - b),
            im: zip(self.im, other.im, |a, b| a - b),
        }
    }

    #[inline(always)]
    fn mul(self, other: Self) -> Self {
        let product = |a, b| zip(a, b, |a, b| a * b);
        Self {
            re: zip(
                product(self.re, other.re),
                product(self.im, other.im),
                |a, b| a - b,
            ),
            im: zip(
                product(self.re, other.im),
                product(self.im, other.re),
                |a, b| a + b,
            ),
        }
    }

    /// Multiply by `-i`.
    #[inline(always)]
    fn rotated(self) -> Self {
        Self {
            re: self.im,
            im: self.re.map(|x| -x),
        }
    }

    #[inline(always)]
    fn new(values: [C64; LANES]) -> Self {
        Self {
            re: values.map(|value| value.re),
            im: values.map(|value| value.im),
        }
    }
}

/// Four-point forward transform.
#[inline(always)]
fn butterfly([a, b, c, d]: [Group; 4]) -> [Group; 4] {
    let (even, odd) = (a.add(c), b.add(d));
    let (even_difference, odd_difference) = (a.sub(c), b.sub(d).rotated());
    [
        even.add(odd),
        even_difference.add(odd_difference),
        even.sub(odd),
        even_difference.sub(odd_difference),
    ]
}

/// Twiddle factors and scratch space for one transform length.
struct Plan {
    len: usize,
    /// Factors of the radix-2 stage, present for odd powers of two.
    halves: Vec<Group>,
    /// Factors `w^j, w^2j, w^3j` of the radix-4 stages, stage by stage.
    quarters: Vec<[Group; 3]>,
    /// `exp(-πi k / len)` for `k ≤ len / 2`, used to split the spectrum of
    /// packed real data.
    roots: Vec<C64>,
    data: Vec<Group>,
    scratch: Vec<Group>,
}

impl Plan {
    const EMPTY: Self = Self {
        len: 0,
        halves: Vec::new(),
        quarters: Vec::new(),
        roots: Vec::new(),
        data: Vec::new(),
        scratch: Vec::new(),
    };

    /// Plan for a power of two `len ≥ 4`.
    fn new(len: usize) -> Self {
        let roots: Vec<C64> = (0..=len / 2)
            .map(|k| C64::from_polar(1.0, -PI * k as f64 / len as f64))
            .collect();
        // exp(-2πi k / len) for k < len
        let root = |k: usize| {
            let (quadrant, k) = (4 * k / len, k % (len / 4).max(1));
            let mut value = roots[2 * k];
            for _ in 0..quadrant {
                value = C64::new(value.im, -value.re);
            }
            value
        };
        let mut halves = Vec::new();
        let mut quarters = Vec::with_capacity(len / 8);
        let mut done = LANES;
        if len.trailing_zeros() % 2 == 1 {
            let stride = len / (2 * done);
            halves.push(Group::new([0, 1, 2, 3].map(|lane| root(lane * stride))));
            done *= 2;
        }
        while done < len {
            let stride = len / (4 * done);
            quarters.extend((0..done / LANES).map(|group| {
                [1, 2, 3].map(|power| {
                    Group::new(
                        [0, 1, 2, 3].map(|lane| root((group * LANES + lane) * power * stride)),
                    )
                })
            }));
            done *= 4;
        }
        Self {
            len,
            halves,
            quarters,
            roots,
            data: vec![Group::ZERO; len / LANES],
            scratch: vec![Group::ZERO; len / LANES],
        }
    }

    /// Transform `input` in forward direction, leaving the result in `data`.
    #[inline]
    fn run(&mut self, input: impl Fn(usize) -> C64) {
        let blocks = self.len / LANES;
        // First stage: four-point transforms without twiddle factors, one
        // group of output each.
        for (k, slot) in self.data.iter_mut().enumerate() {
            let (a, b) = (input(k), input(k + blocks));
            let (c, d) = (input(k + 2 * blocks), input(k + 3 * blocks));
            let (even, odd) = (a.add(c), b.add(d));
            let (even_difference, odd_difference) = (a.sub(c), b.sub(d));
            let rotated = C64::new(odd_difference.im, -odd_difference.re);
            let out = [
                even.add(odd),
                even_difference.add(rotated),
                even.sub(odd),
                even_difference.sub(rotated),
            ];
            *slot = Group::new(out);
        }
        // Groups per finished sub-transform.
        let mut width = 1;
        if let [twiddle] = self.halves[..] {
            let (low, high) = self.data.split_at(blocks / 2);
            let outputs = self.scratch.as_chunks_mut::<2>().0;
            for ((out, &a), &b) in outputs.iter_mut().zip(low).zip(high) {
                let b = b.mul(twiddle);
                *out = [a.add(b), a.sub(b)];
            }
            std::mem::swap(&mut self.data, &mut self.scratch);
            width = 2;
        }
        let mut factors = self.quarters.as_slice();
        while width < blocks {
            let (stage, later) = factors.split_at(width);
            factors = later;
            let (first, second) = self.data.split_at(blocks / 2);
            let (a, b) = first.split_at(blocks / 4);
            let (c, d) = second.split_at(blocks / 4);
            let inputs = a.chunks_exact(width).zip(b.chunks_exact(width));
            let inputs = inputs.zip(c.chunks_exact(width).zip(d.chunks_exact(width)));
            let outputs = self.scratch.chunks_exact_mut(4 * width);
            for (((a, b), (c, d)), out) in inputs.zip(outputs) {
                let (low, high) = out.split_at_mut(2 * width);
                let (out0, out1) = low.split_at_mut(width);
                let (out2, out3) = high.split_at_mut(width);
                let inputs = a.iter().zip(b).zip(c.iter().zip(d)).zip(stage);
                let outputs = out0.iter_mut().zip(out1).zip(out2.iter_mut().zip(out3));
                for ((((&a, &b), (&c, &d)), w), ((o0, o1), (o2, o3))) in inputs.zip(outputs) {
                    let terms = [a, b.mul(w[0]), c.mul(w[1]), d.mul(w[2])];
                    [*o0, *o1, *o2, *o3] = butterfly(terms);
                }
            }
            std::mem::swap(&mut self.data, &mut self.scratch);
            width *= 4;
        }
    }

    #[inline(always)]
    fn output(&self, k: usize) -> C64 {
        let group = &self.data[k / LANES];
        C64::new(group.re[k % LANES], group.im[k % LANES])
    }
}

/// Longest transform whose plan is kept for the next call.
const MAX_CACHED_LEN: usize = 1 << 16;

thread_local! {
    /// Plan of the most recent transform length on this thread.
    static PLAN: RefCell<Plan> = const { RefCell::new(Plan::EMPTY) };
}

fn with_plan<R>(len: usize, run: impl FnOnce(&mut Plan) -> R) -> R {
    PLAN.with_borrow_mut(|plan| {
        if plan.len != len {
            *plan = Plan::new(len);
        }
        let result = run(plan);
        if len > MAX_CACHED_LEN {
            *plan = Plan::EMPTY;
        }
        result
    })
}

/// Unscaled transform `Σ x[j] exp(±2πi jk / n)` of a power-of-two length with
/// the sign of `sign` in the exponent.
pub(super) fn transform(input: &[C64], sign: f64) -> Vec<C64> {
    let n = input.len();
    debug_assert!(n.is_power_of_two());
    if n >= 2 * LANES && input.iter().all(|value| value.im == 0.0) {
        return transform_real(input, sign);
    }
    if n < LANES {
        return match *input {
            [a, b] => vec![a.add(b), a.sub(b)],
            _ => input.to_vec(),
        };
    }
    with_plan(n, |plan| {
        if sign < 0.0 {
            plan.run(|index| input[index]);
            (0..n).map(|k| plan.output(k)).collect()
        } else {
            // Exchanging real and imaginary parts reverses the direction.
            let swapped = |value: C64| C64::new(value.im, value.re);
            plan.run(|index| swapped(input[index]));
            (0..n).map(|k| swapped(plan.output(k))).collect()
        }
    })
}

/// [`transform`] of real data through a complex transform of half the length.
fn transform_real(input: &[C64], sign: f64) -> Vec<C64> {
    let n = input.len();
    let half = n / 2;
    let directed = |value: C64| if sign < 0.0 { value } else { value.conj() };
    let mut out = vec![C64::zero(); n];
    with_plan(half, |plan| {
        plan.run(|index| C64::new(input[2 * index].re, input[2 * index + 1].re));
        let first = plan.output(0);
        out[0] = C64::new(first.re + first.im, 0.0);
        out[half] = C64::new(first.re - first.im, 0.0);
        for (k, &root) in plan.roots.iter().enumerate().skip(1) {
            // Spectra of the samples at even and at odd positions.
            let (a, b) = (plan.output(k), plan.output(half - k).conj());
            let even = a.add(b).scale(0.5);
            let difference = a.sub(b).scale(0.5);
            let odd = C64::new(difference.im, -difference.re).mul(root);
            let (low, high) = (even.add(odd), even.sub(odd));
            out[k] = directed(low);
            out[n - k] = directed(low.conj());
            out[half - k] = directed(high.conj());
            out[half + k] = directed(high);
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive(input: &[C64], sign: f64) -> Vec<C64> {
        let n = input.len();
        (0..n)
            .map(|k| {
                input.iter().enumerate().fold(C64::zero(), |sum, (j, &x)| {
                    let angle = sign * 2.0 * PI * (j * k % n) as f64 / n as f64;
                    sum.add(x.mul(C64::from_polar(1.0, angle)))
                })
            })
            .collect()
    }

    #[test]
    fn every_power_of_two_matches_the_definition() {
        for exponent in 0..=9 {
            let n = 1 << exponent;
            let sample = |k: usize| (k as f64 * 0.7 + (k * k % 11) as f64).sin();
            for imaginary in [0.0, 1.0] {
                let input: Vec<C64> = (0..n)
                    .map(|k| C64::new(sample(k), imaginary * sample(k + 5)))
                    .collect();
                for sign in [-1.0, 1.0] {
                    for (a, b) in transform(&input, sign).iter().zip(naive(&input, sign)) {
                        assert!(a.sub(b).abs2() < 1e-20 * n as f64, "{n} {sign}");
                    }
                }
            }
        }
    }
}
