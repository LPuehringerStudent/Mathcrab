//! Minimal double-double arithmetic used by the Bessel and Airy series.
//!
//! Several power series in the special-function library cancel by 10-14
//! decimal digits for moderate arguments.  Keeping the series accumulator in
//! double-double precision preserves the accuracy needed for the reference
//! tolerance without relying on external arbitrary-precision crates.

/// Double-double number `hi + lo` with `|lo| <= ulp(hi) / 2`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Dd {
    pub(crate) hi: f64,
    pub(crate) lo: f64,
}

#[inline]
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let bb = s - a;
    let err = (a - (s - bb)) + (b - bb);
    (s, err)
}

#[inline]
fn quick_two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let err = b - (s - a);
    (s, err)
}

#[inline]
fn two_prod(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    let err = a.mul_add(b, -p);
    (p, err)
}

impl Dd {
    /// Construct an exact double-double from one `f64`.
    #[inline]
    pub(crate) fn new(value: f64) -> Self {
        Self { hi: value, lo: 0.0 }
    }

    /// Convert back to the nearest `f64`.
    #[inline]
    pub(crate) fn to_f64(self) -> f64 {
        self.hi + self.lo
    }

    /// True when both components are zero.
    #[inline]
    pub(crate) fn is_zero(self) -> bool {
        self.hi == 0.0 && self.lo == 0.0
    }

    /// Additive inverse.
    #[inline]
    pub(crate) fn neg(self) -> Self {
        Self {
            hi: -self.hi,
            lo: -self.lo,
        }
    }

    /// Checked addition of two double-double values.
    #[inline]
    pub(crate) fn add(self, other: Self) -> Self {
        let (s, e) = two_sum(self.hi, other.hi);
        let e = e + self.lo + other.lo;
        let (hi, lo) = quick_two_sum(s, e);
        Self { hi, lo }
    }

    /// Subtraction.
    #[inline]
    pub(crate) fn sub(self, other: Self) -> Self {
        self.add(other.neg())
    }

    /// Multiplication.
    #[inline]
    pub(crate) fn mul(self, other: Self) -> Self {
        let (p, e) = two_prod(self.hi, other.hi);
        let e = e + self.hi * other.lo + self.lo * other.hi + self.lo * other.lo;
        let (hi, lo) = quick_two_sum(p, e);
        Self { hi, lo }
    }

    /// Multiply by an exact `f64` scalar.
    #[inline]
    pub(crate) fn mul_f64(self, scalar: f64) -> Self {
        self.mul(Self::new(scalar))
    }

    /// Divide by another double-double value.
    pub(crate) fn div(self, other: Self) -> Self {
        debug_assert!(other.hi != 0.0);
        let q1 = self.hi / other.hi;
        let r1 = self.sub(other.mul(Self::new(q1)));
        let q2 = r1.hi / other.hi;
        let r2 = r1.sub(other.mul(Self::new(q2)));
        let q3 = r2.hi / other.hi;
        let (hi, lo) = two_sum(q1, q2 + q3);
        Self { hi, lo }
    }

    /// Divide by an exact non-zero `f64` scalar.
    pub(crate) fn div_f64(self, divisor: f64) -> Self {
        debug_assert!(divisor != 0.0);
        let d = Self::new(divisor);
        let q1 = self.hi / divisor;
        let r1 = self.sub(Self::new(q1).mul(d));
        let q2 = r1.hi / divisor;
        let r2 = r1.sub(Self::new(q2).mul(d));
        let q3 = r2.hi / divisor;
        let (hi, lo) = two_sum(q1, q2 + q3);
        Self { hi, lo }
    }
}
