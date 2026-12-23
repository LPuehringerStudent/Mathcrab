//! Bounded exact integers/rationals and canonical approximate binary64 values.

use std::cmp::Ordering;
use std::fmt;

use crate::error::{DomainError, LimitKind, SymbolicBudget, SymbolicError};

/// Bounded exact integer backing (opaque to callers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ExactInt(i128);

impl ExactInt {
    /// Wrap an `i128` value. Callers that need bit-budget enforcement should
    /// use the checked arithmetic methods on [`ExactRational`] or a budgeted
    /// parser.
    pub const fn new(value: i128) -> Self {
        Self(value)
    }

    /// Underlying `i128` value.
    pub const fn get(self) -> i128 {
        self.0
    }

    /// Number of magnitude bits (`0` for zero).
    pub const fn bit_length(self) -> u32 {
        let magnitude = self.0.unsigned_abs();
        if magnitude == 0 {
            0
        } else {
            128 - magnitude.leading_zeros()
        }
    }

    /// True when the integer is zero.
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// True when the integer is negative.
    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }

    /// True when the integer is strictly positive.
    pub const fn is_positive(self) -> bool {
        self.0 > 0
    }

    /// Checked addition with bit cap.
    pub fn checked_add(self, rhs: Self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        let value = self.0.checked_add(rhs.0).ok_or(SymbolicError::Overflow {
            what: "integer addition",
        })?;
        check_bits(value, budget)?;
        Ok(Self(value))
    }

    /// Checked subtraction with bit cap.
    pub fn checked_sub(self, rhs: Self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        let value = self.0.checked_sub(rhs.0).ok_or(SymbolicError::Overflow {
            what: "integer subtraction",
        })?;
        check_bits(value, budget)?;
        Ok(Self(value))
    }

    /// Checked multiplication with bit cap.
    pub fn checked_mul(self, rhs: Self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        let value = self.0.checked_mul(rhs.0).ok_or(SymbolicError::Overflow {
            what: "integer multiplication",
        })?;
        check_bits(value, budget)?;
        Ok(Self(value))
    }

    /// Checked negation with bit cap.
    pub fn checked_neg(self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        let value = self.0.checked_neg().ok_or(SymbolicError::Overflow {
            what: "integer negation",
        })?;
        check_bits(value, budget)?;
        Ok(Self(value))
    }

    /// Checked absolute value with bit cap.
    pub fn checked_abs(self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        let value = self.0.checked_abs().ok_or(SymbolicError::Overflow {
            what: "integer absolute value",
        })?;
        check_bits(value, budget)?;
        Ok(Self(value))
    }
}

#[inline]
fn check_bits(value: i128, budget: &SymbolicBudget) -> Result<(), SymbolicError> {
    if budget.max_integer_bits >= u64::BITS && i64::try_from(value).is_ok() {
        return Ok(());
    }
    let bits = ExactInt(value).bit_length();
    if bits > budget.max_integer_bits {
        Err(SymbolicError::LimitExceeded {
            kind: LimitKind::IntegerBits,
            observed: u64::from(bits),
            allowed: u64::from(budget.max_integer_bits),
        })
    } else {
        Ok(())
    }
}

/// Reject a rational whose numerator or denominator exceeds the bit budget.
#[inline]
pub(crate) fn check_rational_bits(
    value: ExactRational,
    budget: &SymbolicBudget,
) -> Result<(), SymbolicError> {
    let (numerator, denominator) = (value.numerator, value.denominator);
    let wider = if numerator.unsigned_abs() > denominator.unsigned_abs() {
        numerator
    } else {
        denominator
    };
    check_bits(wider, budget)
}

/// Compute `gcd(a, b)` for non-negative `u128` values.
///
/// 128-bit remainders are slow, so the reduction drops to a division-free
/// 64-bit loop as soon as both operands fit.
pub(crate) fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    if a == 1 || b == 1 {
        return 1;
    }
    while b != 0 {
        if let (Ok(a), Ok(b)) = (u64::try_from(a), u64::try_from(b)) {
            return u128::from(gcd_u64(a, b));
        }
        (a, b) = (b, a % b);
    }
    a
}

/// Binary gcd.
pub(crate) fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    if a == 0 || b == 0 {
        return a | b;
    }
    let shift = (a | b).trailing_zeros();
    a >>= a.trailing_zeros();
    while b != 0 {
        b >>= b.trailing_zeros();
        (a, b) = (a.min(b), a.abs_diff(b));
    }
    a << shift
}

/// Divide by a positive divisor, in 64 bits when both operands fit.
pub(crate) fn divide(value: i128, divisor: i128) -> i128 {
    if divisor == 1 {
        return value;
    }
    match (i64::try_from(value), i64::try_from(divisor)) {
        (Ok(value), Ok(divisor)) => i128::from(value / divisor),
        _ => value / divisor,
    }
}

/// Compare two unsigned 128-bit products without overflow.
fn cmp_products(a: u128, b: u128, c: u128, d: u128) -> Ordering {
    let left = mul_wide(a, b);
    let right = mul_wide(c, d);
    left.cmp(&right)
}

/// 256-bit wide multiplication of two `u128` values, returned as `(hi, lo)`.
fn mul_wide(a: u128, b: u128) -> (u128, u128) {
    let a_lo = a as u64 as u128;
    let a_hi = (a >> 64) as u64 as u128;
    let b_lo = b as u64 as u128;
    let b_hi = (b >> 64) as u64 as u128;

    let p0 = a_lo * b_lo;
    let p1 = a_lo * b_hi;
    let p2 = a_hi * b_lo;
    let p3 = a_hi * b_hi;

    let mid = (p0 >> 64) + (p1 & u128::from(u64::MAX)) + (p2 & u128::from(u64::MAX));
    let lo = (p0 & u128::from(u64::MAX)) | (mid << 64);
    let hi = p3 + (p1 >> 64) + (p2 >> 64) + (mid >> 64);
    (hi, lo)
}

/// Canonical exact rational: denominator > 0 and `gcd(|numerator|, denominator) == 1`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExactRational {
    numerator: i128,
    denominator: i128,
}

impl ExactRational {
    /// Zero (`0/1`).
    pub const fn zero() -> Self {
        Self {
            numerator: 0,
            denominator: 1,
        }
    }

    /// One (`1/1`).
    pub const fn one() -> Self {
        Self {
            numerator: 1,
            denominator: 1,
        }
    }

    pub(crate) const fn from_u16(value: u16) -> Self {
        Self {
            numerator: value as i128,
            denominator: 1,
        }
    }

    pub(crate) const fn from_i64(value: i64) -> Self {
        Self {
            numerator: value as i128,
            denominator: 1,
        }
    }

    /// Construct a canonical rational, reducing and normalizing the sign.
    ///
    /// Construction validates against the default integer-bit budget so an
    /// `i128::MIN` magnitude cannot slip past the 127-bit default.
    pub fn new(numerator: i128, denominator: i128) -> Result<Self, SymbolicError> {
        Self::new_with_budget(numerator, denominator, &SymbolicBudget::default())
    }

    /// Construct a canonical rational under an explicit integer-bit budget.
    pub fn new_with_budget(
        numerator: i128,
        denominator: i128,
        budget: &SymbolicBudget,
    ) -> Result<Self, SymbolicError> {
        if denominator == 0 {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        }
        check_bits(numerator, budget)?;
        check_bits(denominator, budget)?;

        let mut num = numerator;
        let mut den = denominator;
        if den < 0 {
            num = num.checked_neg().ok_or(SymbolicError::Overflow {
                what: "rational sign normalization",
            })?;
            den = den.checked_neg().ok_or(SymbolicError::Overflow {
                what: "rational sign normalization",
            })?;
        }
        if num == 0 {
            return Ok(Self::zero());
        }
        if den == 1 {
            return Ok(Self {
                numerator: num,
                denominator: 1,
            });
        }
        let g = gcd_u128(num.unsigned_abs(), den.unsigned_abs());
        let g_i128 = i128::try_from(g).map_err(|_| SymbolicError::Overflow {
            what: "rational reduction",
        })?;
        num = divide(num, g_i128);
        den = divide(den, g_i128);
        check_bits(num, budget)?;
        check_bits(den, budget)?;
        Ok(Self {
            numerator: num,
            denominator: den,
        })
    }

    /// Integer constructor under the default budget.
    pub fn integer(value: i128) -> Result<Self, SymbolicError> {
        Self::new(value, 1)
    }

    /// Integer constructor under an explicit budget.
    pub fn integer_with_budget(
        value: i128,
        budget: &SymbolicBudget,
    ) -> Result<Self, SymbolicError> {
        Self::new_with_budget(value, 1, budget)
    }

    /// Numerator.
    pub const fn numerator(self) -> ExactInt {
        ExactInt(self.numerator)
    }

    /// Denominator (always positive).
    pub const fn denominator(self) -> ExactInt {
        ExactInt(self.denominator)
    }

    /// Raw numerator value.
    pub const fn numerator_i128(self) -> i128 {
        self.numerator
    }

    /// Raw denominator value.
    pub const fn denominator_i128(self) -> i128 {
        self.denominator
    }

    /// True when the rational is zero.
    pub const fn is_zero(self) -> bool {
        self.numerator == 0
    }

    /// True when the rational is one.
    pub(crate) const fn is_one(self) -> bool {
        self.numerator == 1 && self.denominator == 1
    }

    /// True when the rational is an integer.
    pub const fn is_integer(self) -> bool {
        self.denominator == 1
    }

    /// True when the rational is negative.
    pub const fn is_negative(self) -> bool {
        self.numerator < 0
    }

    /// True when the rational is strictly positive.
    pub const fn is_positive(self) -> bool {
        self.numerator > 0
    }

    /// Sign of the rational: `-1`, `0` or `1`.
    pub const fn signum(self) -> i8 {
        if self.numerator < 0 {
            -1
        } else if self.numerator > 0 {
            1
        } else {
            0
        }
    }

    /// Convert to `i128` when the value is an integer that fits.
    pub const fn as_integer(self) -> Option<i128> {
        if self.denominator == 1 {
            Some(self.numerator)
        } else {
            None
        }
    }

    /// Numerator and denominator when both fit in 64 bits, where sums of
    /// products cannot overflow `i128` and need no checks.
    #[inline]
    fn small(self) -> Option<(i64, i64)> {
        match (
            i64::try_from(self.numerator),
            i64::try_from(self.denominator),
        ) {
            (Ok(numerator), Ok(denominator)) => Some((numerator, denominator)),
            _ => None,
        }
    }

    /// `self + rhs` for operands of at most 64 bits; `None` when an operand or
    /// the unreduced sum is larger, or the budget is tighter than 64 bits.
    #[inline]
    fn add_small(self, rhs: Self, budget: &SymbolicBudget) -> Option<Self> {
        if budget.max_integer_bits < u64::BITS {
            return None;
        }
        let ((a, b), (c, d)) = (self.small()?, rhs.small()?);
        if b == 1 && d == 1 {
            return Some(Self {
                numerator: i128::from(a.checked_add(c)?),
                denominator: 1,
            });
        }
        let numerator = a.checked_mul(d)?.checked_add(c.checked_mul(b)?)?;
        let denominator = b.checked_mul(d)?;
        if numerator == 0 {
            return Some(Self::zero());
        }
        let gcd = i64::try_from(gcd_u64(numerator.unsigned_abs(), denominator as u64)).ok()?;
        Some(Self {
            numerator: i128::from(numerator / gcd),
            denominator: i128::from(denominator / gcd),
        })
    }

    /// Checked negation with bit cap.
    pub fn neg(self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        let num = self
            .numerator
            .checked_neg()
            .ok_or(SymbolicError::Overflow {
                what: "rational negation",
            })?;
        check_bits(num, budget)?;
        Ok(Self {
            numerator: num,
            denominator: self.denominator,
        })
    }

    /// Checked absolute value with bit cap.
    pub fn abs(self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        if self.numerator < 0 {
            self.neg(budget)
        } else {
            Ok(self)
        }
    }

    /// Checked reciprocal; returns `DivisionByZero` for zero.
    pub fn recip(self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        if self.numerator == 0 {
            return Err(SymbolicError::Domain(DomainError::DivisionByZero));
        }
        let (num, den) = if self.numerator < 0 {
            (
                self.denominator
                    .checked_neg()
                    .ok_or(SymbolicError::Overflow {
                        what: "rational reciprocal",
                    })?,
                self.numerator
                    .checked_neg()
                    .ok_or(SymbolicError::Overflow {
                        what: "rational reciprocal",
                    })?,
            )
        } else {
            (self.denominator, self.numerator)
        };
        check_bits(num, budget)?;
        check_bits(den, budget)?;
        Ok(Self {
            numerator: num,
            denominator: den,
        })
    }

    /// Checked addition with bit cap.
    pub fn add(self, rhs: Self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        if let Some(sum) = self.add_small(rhs, budget) {
            return Ok(sum);
        }
        if self.denominator == 1 && rhs.denominator == 1 {
            let numerator =
                self.numerator
                    .checked_add(rhs.numerator)
                    .ok_or(SymbolicError::Overflow {
                        what: "rational addition",
                    })?;
            check_bits(numerator, budget)?;
            return Ok(Self {
                numerator,
                denominator: 1,
            });
        }
        let g = gcd_u128(self.denominator as u128, rhs.denominator as u128);
        let g_i128 = i128::try_from(g).map_err(|_| SymbolicError::Overflow {
            what: "rational addition",
        })?;
        let lhs_scale = divide(rhs.denominator, g_i128);
        let rhs_scale = divide(self.denominator, g_i128);

        let lhs_term = self
            .numerator
            .checked_mul(lhs_scale)
            .ok_or(SymbolicError::Overflow {
                what: "rational addition",
            })?;
        let rhs_term = rhs
            .numerator
            .checked_mul(rhs_scale)
            .ok_or(SymbolicError::Overflow {
                what: "rational addition",
            })?;
        let numerator = lhs_term
            .checked_add(rhs_term)
            .ok_or(SymbolicError::Overflow {
                what: "rational addition",
            })?;
        let denominator =
            self.denominator
                .checked_mul(lhs_scale)
                .ok_or(SymbolicError::Overflow {
                    what: "rational addition",
                })?;
        Self::new_with_budget(numerator, denominator, budget)
    }

    /// Checked subtraction with bit cap.
    pub fn sub(self, rhs: Self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        self.add(rhs.neg(budget)?, budget)
    }

    /// Checked multiplication with cross-cancellation and bit cap.
    pub fn mul(self, rhs: Self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        if self.numerator == 0 || rhs.numerator == 0 {
            return Ok(Self::zero());
        }
        if self.denominator == 1 && rhs.denominator == 1 {
            let numerator =
                self.numerator
                    .checked_mul(rhs.numerator)
                    .ok_or(SymbolicError::Overflow {
                        what: "rational multiplication",
                    })?;
            check_bits(numerator, budget)?;
            return Ok(Self {
                numerator,
                denominator: 1,
            });
        }
        let g1 = gcd_u128(self.numerator.unsigned_abs(), rhs.denominator as u128);
        let g2 = gcd_u128(rhs.numerator.unsigned_abs(), self.denominator as u128);
        let g1_i128 = i128::try_from(g1).map_err(|_| SymbolicError::Overflow {
            what: "rational multiplication",
        })?;
        let g2_i128 = i128::try_from(g2).map_err(|_| SymbolicError::Overflow {
            what: "rational multiplication",
        })?;
        let a = divide(self.numerator, g1_i128);
        let d = divide(rhs.denominator, g1_i128);
        let c = divide(rhs.numerator, g2_i128);
        let b = divide(self.denominator, g2_i128);
        let numerator = a.checked_mul(c).ok_or(SymbolicError::Overflow {
            what: "rational multiplication",
        })?;
        let denominator = b.checked_mul(d).ok_or(SymbolicError::Overflow {
            what: "rational multiplication",
        })?;
        // Both inputs are reduced and the cross factors are gone, so the
        // product is already in lowest terms.
        check_bits(numerator, budget)?;
        check_bits(denominator, budget)?;
        Ok(Self {
            numerator,
            denominator,
        })
    }

    /// Checked division with bit cap.
    pub fn div(self, rhs: Self, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        self.mul(rhs.recip(budget)?, budget)
    }

    /// Checked integer power (negative exponents invert, zero base errors for
    /// negative exponents).
    pub fn pow_i32(self, exponent: i32, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        if exponent == 0 {
            if self.is_zero() {
                return Err(SymbolicError::Domain(DomainError::DivisionByZero));
            }
            return Ok(Self::one());
        }
        let negative = exponent < 0;
        let magnitude = exponent.unsigned_abs();
        let mut result = Self::one();
        let mut base = if negative { self.recip(budget)? } else { self };
        let mut exp = magnitude;
        while exp > 0 {
            if exp & 1 == 1 {
                result = result.mul(base, budget)?;
            }
            exp >>= 1;
            if exp > 0 {
                base = base.mul(base, budget)?;
            }
        }
        Ok(result)
    }

    /// Convert to `f64`; returns `NonFiniteApprox` on overflow.
    pub fn to_f64(self) -> Result<f64, SymbolicError> {
        let value = self.numerator as f64 / self.denominator as f64;
        if value.is_finite() {
            Ok(if value == 0.0 { 0.0 } else { value })
        } else {
            Err(SymbolicError::Domain(DomainError::NonFiniteApprox))
        }
    }

    /// Exact comparison of two rationals without overflow.
    pub fn cmp_exact(self, rhs: Self) -> Ordering {
        let lhs_sign = self.signum();
        let rhs_sign = rhs.signum();
        if lhs_sign != rhs_sign {
            return lhs_sign.cmp(&rhs_sign);
        }
        if lhs_sign == 0 {
            return Ordering::Equal;
        }
        if self.denominator == rhs.denominator {
            return self.numerator.cmp(&rhs.numerator);
        }
        if let (Some((a, b)), Some((c, d))) = (self.small(), rhs.small()) {
            return (i128::from(a) * i128::from(d)).cmp(&(i128::from(c) * i128::from(b)));
        }
        let cmp = cmp_products(
            self.numerator.unsigned_abs(),
            rhs.denominator as u128,
            rhs.numerator.unsigned_abs(),
            self.denominator as u128,
        );
        if lhs_sign > 0 { cmp } else { cmp.reverse() }
    }

    /// Parse an exact decimal/scientific literal without going through `f64`.
    ///
    /// Accepts signs, decimal fractions and `e`/`E` exponents. The result is
    /// exact (for example `0.1` becomes `1/10`).
    pub fn from_decimal_str(text: &str, budget: &SymbolicBudget) -> Result<Self, SymbolicError> {
        let bytes = text.as_bytes();
        if bytes.is_empty() {
            return Err(SymbolicError::InvalidInput {
                message: "empty numeric literal".into(),
            });
        }
        let mut index = 0usize;
        let mut negative = false;
        if bytes[index] == b'+' || bytes[index] == b'-' {
            negative = bytes[index] == b'-';
            index += 1;
        }
        let start_digits = index;
        let mut digits = String::new();
        let mut fractional_digits: i64 = 0;
        let mut seen_dot = false;
        let mut seen_digit = false;
        while index < bytes.len() {
            let byte = bytes[index];
            if byte.is_ascii_digit() {
                seen_digit = true;
                digits.push(byte as char);
                if seen_dot {
                    fractional_digits =
                        fractional_digits
                            .checked_add(1)
                            .ok_or(SymbolicError::Overflow {
                                what: "decimal literal scale",
                            })?;
                }
                index += 1;
            } else if byte == b'.' && !seen_dot {
                seen_dot = true;
                index += 1;
            } else {
                break;
            }
        }
        if !seen_digit || index == start_digits {
            return Err(SymbolicError::InvalidInput {
                message: format!("invalid numeric literal '{text}'"),
            });
        }
        let mut exponent: i64 = 0;
        if index < bytes.len() && (bytes[index] == b'e' || bytes[index] == b'E') {
            index += 1;
            let mut exp_negative = false;
            if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
                exp_negative = bytes[index] == b'-';
                index += 1;
            }
            let exp_start = index;
            let mut exp_value: i64 = 0;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                exp_value = exp_value
                    .checked_mul(10)
                    .and_then(|v| v.checked_add(i64::from(bytes[index] - b'0')))
                    .ok_or(SymbolicError::Overflow {
                        what: "decimal exponent",
                    })?;
                if exp_value > 1_000_000 {
                    return Err(SymbolicError::LimitExceeded {
                        kind: LimitKind::IntegerBits,
                        observed: u64::MAX,
                        allowed: u64::from(budget.max_integer_bits),
                    });
                }
                index += 1;
            }
            if index == exp_start {
                return Err(SymbolicError::InvalidInput {
                    message: format!("invalid numeric exponent in '{text}'"),
                });
            }
            exponent = if exp_negative { -exp_value } else { exp_value };
        }
        if index != bytes.len() {
            return Err(SymbolicError::InvalidInput {
                message: format!("invalid trailing characters in numeric literal '{text}'"),
            });
        }
        let trimmed = digits.trim_start_matches('0');
        if trimmed.is_empty() {
            return Ok(Self::zero());
        }
        // Reject absurd digit counts before doing arithmetic.
        let estimated_bits = (trimmed.len() as u64).saturating_mul(4);
        if estimated_bits > u64::from(budget.max_integer_bits).saturating_add(8) {
            return Err(SymbolicError::LimitExceeded {
                kind: LimitKind::IntegerBits,
                observed: estimated_bits,
                allowed: u64::from(budget.max_integer_bits),
            });
        }
        let mut numerator = 0i128;
        for byte in trimmed.bytes() {
            numerator = numerator
                .checked_mul(10)
                .and_then(|v| v.checked_add(i128::from(byte - b'0')))
                .ok_or(SymbolicError::Overflow {
                    what: "exact literal numerator",
                })?;
        }
        if negative {
            numerator = numerator.checked_neg().ok_or(SymbolicError::Overflow {
                what: "exact literal sign",
            })?;
        }
        let scale = exponent
            .checked_sub(fractional_digits)
            .ok_or(SymbolicError::Overflow {
                what: "decimal scale",
            })?;
        if scale == 0 {
            return Self::new_with_budget(numerator, 1, budget);
        }
        if scale > 0 {
            let factor = pow10_i128(scale as u32, budget)?;
            let scaled_num = numerator
                .checked_mul(factor)
                .ok_or(SymbolicError::Overflow {
                    what: "exact literal scaling",
                })?;
            check_bits(scaled_num, budget)?;
            Self::new_with_budget(scaled_num, 1, budget)
        } else {
            let factor = pow10_i128(scale.unsigned_abs() as u32, budget)?;
            Self::new_with_budget(numerator, factor, budget)
        }
    }
}

fn pow10_i128(exponent: u32, budget: &SymbolicBudget) -> Result<i128, SymbolicError> {
    let mut result = 1i128;
    for _ in 0..exponent {
        result = result.checked_mul(10).ok_or(SymbolicError::LimitExceeded {
            kind: LimitKind::IntegerBits,
            observed: u64::from(budget.max_integer_bits).saturating_add(1),
            allowed: u64::from(budget.max_integer_bits),
        })?;
        check_bits(result, budget)?;
    }
    Ok(result)
}

impl Ord for ExactRational {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cmp_exact(*other)
    }
}

impl PartialOrd for ExactRational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for ExactRational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.denominator == 1 {
            write!(f, "ExactRational({})", self.numerator)
        } else {
            write!(f, "ExactRational({}/{})", self.numerator, self.denominator)
        }
    }
}

impl fmt::Display for ExactRational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.denominator == 1 {
            write!(f, "{}", self.numerator)
        } else {
            write!(f, "{}/{}", self.numerator, self.denominator)
        }
    }
}

/// Canonical approximate binary64 bits: NaN, infinities and `-0.0` are rejected.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ApproxF64(u64);

impl ApproxF64 {
    /// Construct from `f64`, rejecting NaN/infinities and canonicalizing `-0.0`.
    pub fn new(value: f64) -> Result<Self, SymbolicError> {
        if !value.is_finite() {
            return Err(SymbolicError::Domain(DomainError::NonFiniteApprox));
        }
        if value == 0.0 {
            return Ok(Self(0));
        }
        Ok(Self(value.to_bits()))
    }

    /// Construct from raw IEEE-754 bits, rejecting NaNs/infinities.
    pub fn from_bits(bits: u64) -> Result<Self, SymbolicError> {
        Self::new(f64::from_bits(bits))
    }

    /// Decoded `f64` value.
    pub const fn value(self) -> f64 {
        f64::from_bits(self.0)
    }

    /// Canonical IEEE-754 bits.
    pub const fn bits(self) -> u64 {
        self.0
    }

    /// True when the approximation is zero.
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// True when the approximation is strictly negative.
    pub const fn is_negative(self) -> bool {
        self.value() < 0.0
    }

    /// True when the approximation is strictly positive.
    pub const fn is_positive(self) -> bool {
        self.value() > 0.0
    }

    /// Convert back to `f64`.
    pub const fn to_f64(self) -> f64 {
        self.value()
    }
}

impl fmt::Debug for ApproxF64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ApproxF64({:?})", self.value())
    }
}

impl fmt::Display for ApproxF64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Rust's shortest round-trip Display is locale-independent.
        write!(f, "{}", self.value())
    }
}
