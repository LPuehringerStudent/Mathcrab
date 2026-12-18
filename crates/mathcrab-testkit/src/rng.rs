//! Deterministic SplitMix64 pseudo-random number generator and bounded helpers.
//!
//! Every generator in this crate draws from a [`SplitMix64`] instance seeded
//! explicitly by the caller. The same seed and call sequence always produce the
//! same values on every platform; no OS entropy, time or thread-local state is
//! consulted.
//!
//! # Example
//!
//! ```rust
//! use mathcrab_testkit::rng::SplitMix64;
//!
//! let mut rng_a = SplitMix64::new(42);
//! let mut rng_b = SplitMix64::new(42);
//! assert_eq!(rng_a.next_u64(), rng_b.next_u64());
//! assert_eq!(rng_a.next_u64(), rng_b.next_u64());
//! ```

/// Deterministic SplitMix64 generator (Steele, Lea & Flood, 2014).
///
/// The internal state advances by the golden-ratio constant on every
/// [`next_u64`](Self::next_u64) call and is mixed with the standard
/// multiplicative finalizer. The zero state is valid; seed `0` is reproducible
/// and produces the canonical first output `0xE220_A839_7B1D_CDAF`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitMix64 {
    state: u64,
}

const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const MIX_MUL_A: u64 = 0xBF58_476D_1CE4_E5B9;
const MIX_MUL_B: u64 = 0x94D0_49BB_1331_11EB;

/// Mix one `u64` with the SplitMix64 finalizer.
const fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(MIX_MUL_A);
    z = (z ^ (z >> 27)).wrapping_mul(MIX_MUL_B);
    z ^ (z >> 31)
}

impl SplitMix64 {
    /// Create a generator from a 64-bit seed.
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Current internal state (useful for logging and reproducing a stream).
    pub const fn state(&self) -> u64 {
        self.state
    }

    /// Advance the stream and return the next 64-bit value.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GAMMA);
        mix64(self.state)
    }

    /// Return the next 32-bit value (the high half of the next 64-bit draw).
    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// Return the next boolean (the low bit of the next 64-bit draw).
    pub fn next_bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    /// Return a uniformly distributed value in `0..bound`.
    ///
    /// `bound == 0` returns `0` rather than panicking; `bound == 1` always
    /// returns `0`. Uses the multiply-high method, which performs a fixed
    /// number of operations and never loops.
    pub fn below(&mut self, bound: u64) -> u64 {
        if bound <= 1 {
            return 0;
        }
        let product = u128::from(self.next_u64()) * u128::from(bound);
        (product >> 64) as u64
    }

    /// Return a value in the inclusive range `min..=max`.
    ///
    /// If `min > max`, the bounds are swapped; if they are equal, `min` is
    /// returned without consuming a draw. The full `u64` range is supported.
    pub fn range_inclusive(&mut self, min: u64, max: u64) -> u64 {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        if lo == hi {
            return lo;
        }
        let span = u128::from(hi) - u128::from(lo) + 1;
        let offset = if span == u128::from(u64::MAX) + 1 {
            u128::from(self.next_u64())
        } else {
            (u128::from(self.next_u64()) * span) >> 64
        };
        (u128::from(lo) + offset) as u64
    }

    /// Return a value in the inclusive signed range `min..=max`.
    ///
    /// Bounds are swapped when reversed and equal bounds return `min` without
    /// consuming a draw. The full `i64` range is supported.
    pub fn range_i64_inclusive(&mut self, min: i64, max: i64) -> i64 {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        if lo == hi {
            return lo;
        }
        let span = (i128::from(hi) - i128::from(lo) + 1) as u128;
        let offset = if span == (1u128 << 64) {
            u128::from(self.next_u64())
        } else {
            (u128::from(self.next_u64()) * span) >> 64
        };
        (i128::from(lo) + offset as i128) as i64
    }

    /// Return a value in `[0, 1)` with 53 bits of precision.
    pub fn unit_f64(&mut self) -> f64 {
        // 53 bits is exactly representable in a binary64 significand.
        (self.next_u64() >> 11) as f64 * (1.0 / ((1u64 << 53) as f64))
    }

    /// Return a finite value in `[min, max)`.
    ///
    /// Equal or reversed bounds collapse to a finite endpoint; non-finite
    /// inputs collapse to `0.0` or the finite endpoint rather than producing
    /// NaN.
    pub fn range_f64(&mut self, min: f64, max: f64) -> f64 {
        if !min.is_finite() || !max.is_finite() {
            return if min.is_finite() {
                min
            } else if max.is_finite() {
                max
            } else {
                0.0
            };
        }
        if min >= max {
            return min;
        }
        let span = max - min;
        if !span.is_finite() {
            return min + (max / 2.0 - min / 2.0);
        }
        let value = min + self.unit_f64() * span;
        if value.is_finite() { value } else { min }
    }

    /// Pick one element uniformly from `items`, or `None` when empty.
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            None
        } else {
            let index = self.below(items.len() as u64) as usize;
            items.get(index)
        }
    }

    /// Shuffle a slice in place with a deterministic Fisher-Yates pass.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        if items.len() < 2 {
            return;
        }
        for i in (1..items.len()).rev() {
            let j = self.below(i as u64 + 1) as usize;
            items.swap(i, j);
        }
    }

    /// Derive an independent deterministic child seed for a named stream.
    ///
    /// Useful for splitting one parent seed into independent sub-corpus seeds
    /// without sharing generator state.
    pub const fn derive_seed(seed: u64, stream: u64) -> u64 {
        mix64(seed ^ mix64(stream.wrapping_add(GAMMA)))
    }
}

/// Derive an independent deterministic child seed for `(seed, stream)`.
///
/// Standalone convenience wrapper around [`SplitMix64::derive_seed`].
pub const fn derive_seed(seed: u64, stream: u64) -> u64 {
    SplitMix64::derive_seed(seed, stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitmix64_matches_known_reference_vector() {
        let mut rng = SplitMix64::new(0);
        assert_eq!(
            rng.next_u64(),
            0xE220_A839_7B1D_CDAF,
            "seed 0 first draw must match the reference SplitMix64 vector"
        );
        assert_eq!(rng.next_u64(), 0x6E78_9E6A_A1B9_65F4);
        assert_eq!(rng.next_u64(), 0x06C4_5D18_8009_454F);
    }

    #[test]
    fn bounded_helpers_handle_degenerate_ranges() {
        let mut rng = SplitMix64::new(7);
        assert_eq!(rng.below(0), 0);
        assert_eq!(rng.below(1), 0);
        assert_eq!(rng.range_inclusive(5, 5), 5);
        assert_eq!(rng.range_inclusive(10, 2).min(2), 2);
        assert_eq!(rng.range_inclusive(10, 2).max(10), 10);
        assert_eq!(rng.range_i64_inclusive(-3, -3), -3);
        assert!((-3..=7).contains(&rng.range_i64_inclusive(7, -3)));
        assert_eq!(rng.range_f64(f64::NAN, 4.0), 4.0);
        assert_eq!(rng.range_f64(3.0, f64::INFINITY), 3.0);
        assert_eq!(rng.range_f64(2.0, 2.0), 2.0);
        let unit = rng.unit_f64();
        assert!((0.0..1.0).contains(&unit));
    }
}
