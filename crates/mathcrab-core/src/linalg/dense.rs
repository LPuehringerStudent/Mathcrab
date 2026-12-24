//! Dense factorisation kernels over real or complex scalars.
//!
//! Every kernel is generic over [`Scalar`] so that real matrices, by far the
//! most common case, run on plain `f64` instead of dragging a zero imaginary
//! part through each operation. Inner loops walk contiguous row slices; where
//! the textbook algorithm works on columns, the factor is stored transposed.
//! Loop interchanges never change the order in which one element accumulates
//! its terms, so results do not depend on the memory layout.

use crate::error::ValueError;

use super::{C64, invalid_argument};

/// Field element supported by the dense kernels.
pub(super) trait Scalar: Copy + PartialEq {
    const ZERO: Self;
    const ONE: Self;

    fn to_c64(self) -> C64;
    fn add(self, rhs: Self) -> Self;
    fn sub(self, rhs: Self) -> Self;
    fn mul(self, rhs: Self) -> Self;
    fn div(self, rhs: Self) -> Self;
    fn neg(self) -> Self;
    fn conj(self) -> Self;
    fn scale(self, factor: f64) -> Self;
    fn abs(self) -> f64;
    fn norm2(self) -> f64;
    fn re(self) -> f64;
    fn im(self) -> f64;
    fn is_finite(self) -> bool;
}

impl Scalar for f64 {
    const ZERO: Self = 0.0;
    const ONE: Self = 1.0;

    #[inline]
    fn to_c64(self) -> C64 {
        C64::from_f64(self)
    }
    #[inline]
    fn add(self, rhs: Self) -> Self {
        self + rhs
    }
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        self - rhs
    }
    #[inline]
    fn mul(self, rhs: Self) -> Self {
        self * rhs
    }
    #[inline]
    fn div(self, rhs: Self) -> Self {
        self / rhs
    }
    #[inline]
    fn neg(self) -> Self {
        -self
    }
    #[inline]
    fn conj(self) -> Self {
        self
    }
    #[inline]
    fn scale(self, factor: f64) -> Self {
        self * factor
    }
    #[inline]
    fn abs(self) -> f64 {
        f64::abs(self)
    }
    #[inline]
    fn norm2(self) -> f64 {
        self * self
    }
    #[inline]
    fn re(self) -> f64 {
        self
    }
    #[inline]
    fn im(self) -> f64 {
        0.0
    }
    #[inline]
    fn is_finite(self) -> bool {
        f64::is_finite(self)
    }
}

impl Scalar for C64 {
    const ZERO: Self = C64::ZERO;
    const ONE: Self = C64::ONE;

    #[inline]
    fn to_c64(self) -> C64 {
        self
    }
    #[inline]
    fn add(self, rhs: Self) -> Self {
        C64::add(self, rhs)
    }
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        C64::sub(self, rhs)
    }
    #[inline]
    fn mul(self, rhs: Self) -> Self {
        C64::mul(self, rhs)
    }
    #[inline]
    fn div(self, rhs: Self) -> Self {
        C64::div(self, rhs)
    }
    #[inline]
    fn neg(self) -> Self {
        C64::neg(self)
    }
    #[inline]
    fn conj(self) -> Self {
        C64::conj(self)
    }
    #[inline]
    fn scale(self, factor: f64) -> Self {
        C64::scale(self, factor)
    }
    #[inline]
    fn abs(self) -> f64 {
        C64::abs(self)
    }
    #[inline]
    fn norm2(self) -> f64 {
        C64::norm2(self)
    }
    #[inline]
    fn re(self) -> f64 {
        self.re
    }
    #[inline]
    fn im(self) -> f64 {
        self.im
    }
    #[inline]
    fn is_finite(self) -> bool {
        C64::is_finite(self)
    }
}

fn all_finite<T: Scalar>(data: &[T]) -> bool {
    // Without early exits the compiler can check several elements at once.
    data.iter().fold(true, |finite, c| finite & c.is_finite())
}

fn identity<T: Scalar>(n: usize) -> Vec<T> {
    let mut out = vec![T::ZERO; n * n];
    for row in 0..n {
        out[row * n + row] = T::ONE;
    }
    out
}

pub(super) fn transposed<T: Scalar>(rows: usize, cols: usize, data: &[T]) -> Vec<T> {
    let mut out = Vec::with_capacity(data.len());
    for col in 0..cols {
        out.extend(data[col..].iter().step_by(cols).take(rows));
    }
    out
}

/// Conjugate transpose of a `rows × cols` matrix.
pub(super) fn adjoint<T: Scalar>(rows: usize, cols: usize, data: &[T]) -> Vec<T> {
    let mut out = transposed(rows, cols, data);
    conjugate(&mut out);
    out
}

fn conjugate<T: Scalar>(values: &mut [T]) {
    for value in values {
        *value = value.conj();
    }
}

/// Largest finite magnitude in `data`.
pub(super) fn max_abs<T: Scalar>(data: &[T]) -> f64 {
    let larger = |max: f64, value: f64| {
        if value > max && value < f64::INFINITY {
            value
        } else {
            max
        }
    };
    let (chunks, rest) = data.as_chunks::<4>();
    let mut lanes = [0.0; 4];
    for chunk in chunks {
        for (lane, value) in lanes.iter_mut().zip(chunk) {
            *lane = larger(*lane, value.abs());
        }
    }
    let rest = rest.iter().map(|value| value.abs());
    rest.chain(lanes).fold(0.0, larger)
}

/// `target -= factor * source`.
#[inline]
fn subtract_scaled<T: Scalar>(target: &mut [T], factor: T, source: &[T]) {
    for (slot, &value) in target.iter_mut().zip(source) {
        *slot = slot.sub(factor.mul(value));
    }
}

/// Rows combined per pass over a target row. Keeping the target in a register
/// across several terms saves most of the loads and stores of an elimination.
const BLOCK: usize = 4;

/// `target ← step(…step(target, f₀, s₀)…, fₙ, sₙ)` element by element, with
/// the sources taken from column `from` on of consecutive `width`-wide rows.
#[inline(always)]
fn combine_rows<T: Scalar>(
    target: &mut [T],
    factors: &[T],
    (sources, width, from): (&[T], usize, usize),
    step: impl Fn(T, T, T) -> T,
) {
    let len = target.len();
    let row = |index: usize| &sources[index * width + from..][..len];
    let (blocks, rest) = factors.as_chunks::<BLOCK>();
    for (index, &[a, b, c, d]) in blocks.iter().enumerate() {
        let first = index * BLOCK;
        let pairs = row(first).iter().zip(row(first + 1));
        let others = row(first + 2).iter().zip(row(first + 3));
        for ((slot, (&s0, &s1)), (&s2, &s3)) in target.iter_mut().zip(pairs).zip(others) {
            *slot = step(step(step(step(*slot, a, s0), b, s1), c, s2), d, s3);
        }
    }
    for (index, &factor) in rest.iter().enumerate() {
        let source = row(blocks.len() * BLOCK + index);
        for (slot, &value) in target.iter_mut().zip(source) {
            *slot = step(*slot, factor, value);
        }
    }
}

/// `target -= Σ factors[i] * sources[i]`.
#[inline]
fn subtract_rows<T: Scalar>(target: &mut [T], factors: &[T], sources: (&[T], usize, usize)) {
    combine_rows(target, factors, sources, |sum, factor, value| {
        sum.sub(factor.mul(value))
    });
}

/// `target += Σ factors[i] * sources[i]`.
#[inline]
fn add_rows<T: Scalar>(target: &mut [T], factors: &[T], sources: (&[T], usize, usize)) {
    combine_rows(target, factors, sources, |sum, factor, value| {
        sum.add(factor.mul(value))
    });
}

/// `Σ f(a[i], b[i])` summed in independent lanes.
#[inline]
fn sum_pairs<T: Scalar>(a: &[T], b: &[T], f: impl Fn(T, T) -> T) -> T {
    const LANES: usize = 8;
    let len = a.len().min(b.len());
    let (a_chunks, a_rest) = a[..len].as_chunks::<LANES>();
    let (b_chunks, b_rest) = b[..len].as_chunks::<LANES>();
    let mut lanes = [T::ZERO; LANES];
    for (xs, ys) in a_chunks.iter().zip(b_chunks) {
        for ((lane, &x), &y) in lanes.iter_mut().zip(xs).zip(ys) {
            *lane = lane.add(f(x, y));
        }
    }
    let tail = a_rest
        .iter()
        .zip(b_rest)
        .fold(T::ZERO, |sum, (&x, &y)| sum.add(f(x, y)));
    lanes.into_iter().fold(tail, T::add)
}

/// `Σ conj(a[i]) * b[i]`.
#[inline]
fn dot<T: Scalar>(a: &[T], b: &[T]) -> T {
    sum_pairs(a, b, |x, y| x.conj().mul(y))
}

fn norm<T: Scalar>(values: &[T]) -> f64 {
    values.iter().map(|c| c.norm2()).sum::<f64>().sqrt()
}

/// Rows `a < b` of a row-major matrix.
fn two_rows<T>(data: &mut [T], width: usize, a: usize, b: usize) -> (&mut [T], &mut [T]) {
    let (head, tail) = data.split_at_mut(b * width);
    (&mut head[a * width..][..width], &mut tail[..width])
}

/// `A B` for `A` with `inner` columns.
pub(super) fn product<T: Scalar>(inner: usize, a: &[T], cols: usize, b: &[T]) -> Vec<T> {
    let mut out = vec![T::ZERO; a.len() / inner * cols];
    for (row, target) in a.chunks_exact(inner).zip(out.chunks_exact_mut(cols)) {
        add_rows(target, row, (b, cols, 0));
    }
    out
}

// ---------------------------------------------------------------------------
// Elimination
// ---------------------------------------------------------------------------

/// Outcome of [`eliminate`].
struct Pivots {
    /// Original index of the row now at each position.
    order: Vec<usize>,
    /// Number of row exchanges is odd.
    odd: bool,
    /// Every pivot was finite and larger than the tolerance.
    regular: bool,
}

/// Replace `m` by its LU factors under partial pivoting: `U` on and above the
/// diagonal, the multipliers of `L` below it.
///
/// Columns are factored in panels so that every row below a panel receives
/// its updates in one pass, in the same order as column by column.
fn eliminate<T: Scalar>(m: &mut [T], rows: usize, cols: usize, tol: f64) -> Pivots {
    let mut pivots = Pivots {
        order: (0..rows).collect(),
        odd: false,
        regular: true,
    };
    let steps = rows.min(cols);
    for start in (0..steps).step_by(BLOCK) {
        let end = (start + BLOCK).min(steps);
        for k in start..end {
            let mut pivot = k;
            let mut max = m[k * cols + k].abs();
            for row in k + 1..rows {
                let value = m[row * cols + k].abs();
                if value > max {
                    max = value;
                    pivot = row;
                }
            }
            if max <= tol || !max.is_finite() {
                pivots.regular = false;
                if max == 0.0 || !max.is_finite() {
                    continue;
                }
            }
            if pivot != k {
                let (first, second) = two_rows(m, cols, k, pivot);
                first.swap_with_slice(second);
                pivots.order.swap(k, pivot);
                pivots.odd = !pivots.odd;
            }
            let (head, below) = m.split_at_mut((k + 1) * cols);
            let pivot_row = &head[k * cols + k..][..end - k];
            for row in below.chunks_exact_mut(cols) {
                let row = &mut row[k..end];
                let factor = row[0].div(pivot_row[0]);
                row[0] = factor;
                subtract_scaled(&mut row[1..], factor, &pivot_row[1..]);
            }
        }
        for k in start + 1..end {
            let (head, row) = m.split_at_mut(k * cols);
            let (factors, tail) = row[start..cols].split_at_mut(end - start);
            subtract_rows(
                tail,
                &factors[..k - start],
                (&head[start * cols..], cols, end),
            );
        }
        let (head, below) = m.split_at_mut(end * cols);
        for row in below.chunks_exact_mut(cols) {
            let (factors, tail) = row[start..].split_at_mut(end - start);
            subtract_rows(tail, factors, (&head[start * cols..], cols, end));
        }
    }
    pivots
}

pub(super) fn determinant<T: Scalar>(n: usize, data: &[T]) -> Result<T, ValueError> {
    if !all_finite(data) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut m = data.to_vec();
    let pivots = eliminate(&mut m, n, n, 0.0);
    if !pivots.regular {
        return Ok(T::ZERO);
    }
    let sign = if pivots.odd { T::ONE.neg() } else { T::ONE };
    let det = m.iter().step_by(n + 1).fold(sign, |det, &d| det.mul(d));
    if !det.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(det)
}

/// How much `inverse` magnifies rounding errors in the rows of `a`. Scaling a
/// row, as another unit does, leaves it unchanged.
pub(super) fn condition<T: Scalar>(n: usize, a: &[T], inverse: &[T]) -> f64 {
    let sums: Vec<f64> = a
        .chunks_exact(n)
        .map(|row| row.iter().map(|value| value.abs()).sum())
        .collect();
    let growth = |row: &[T]| row.iter().zip(&sums).map(|(v, sum)| v.abs() * sum).sum();
    inverse.chunks_exact(n).map(growth).fold(0.0, f64::max)
}

/// LU factors of a matrix that is regular to working precision.
///
/// A pivot counts as zero when it is no larger than the rounding error of the
/// terms that cancelled in it. Large and small rows or columns, as units bring
/// them about, are therefore no reason to refuse a matrix.
fn regular_factors<T: Scalar>(n: usize, a: &[T]) -> Result<(Vec<T>, Vec<usize>), ValueError> {
    if !all_finite(a) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut m = a.to_vec();
    let pivots = eliminate(&mut m, n, n, 0.0);
    let cancelled = |k: usize| {
        let pivot = m[k * n + k].abs();
        let terms: f64 = (0..k)
            .map(|j| m[k * n + j].abs() * m[j * n + k].abs())
            .sum();
        pivot <= (terms + pivot) * f64::EPSILON * n as f64
    };
    if !pivots.regular || (0..n).any(cancelled) {
        return Err(invalid_argument("matrix is singular"));
    }
    Ok((m, pivots.order))
}

/// Overwrite `x` with the solution of `U X = x` for the upper triangle `U`
/// of `factors`.
fn back_substitute<T: Scalar>(
    n: usize,
    factors: &[T],
    width: usize,
    x: &mut [T],
) -> Result<(), ValueError> {
    for (k, upper) in factors.chunks_exact(n).enumerate().rev() {
        let (head, solved) = x.split_at_mut((k + 1) * width);
        let row = &mut head[k * width..];
        subtract_rows(row, &upper[k + 1..], (solved, width, 0));
        for value in row {
            *value = value.div(upper[k]);
        }
    }
    if !all_finite(x) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(())
}

/// Solve `A X = B` for `width` right-hand sides by elimination with partial
/// pivoting.
pub(super) fn solve<T: Scalar>(
    n: usize,
    a: &[T],
    width: usize,
    b: &[T],
) -> Result<Vec<T>, ValueError> {
    if !all_finite(b) {
        return Err(ValueError::NonFiniteResult);
    }
    let (factors, order) = regular_factors(n, a)?;
    let mut x = Vec::with_capacity(b.len());
    for &row in &order {
        x.extend_from_slice(&b[row * width..][..width]);
    }
    for (k, lower) in factors.chunks_exact(n).enumerate() {
        let (solved, rest) = x.split_at_mut(k * width);
        subtract_rows(&mut rest[..width], &lower[..k], (solved, width, 0));
    }
    back_substitute(n, &factors, width, &mut x)?;
    Ok(x)
}

pub(super) fn inverse<T: Scalar>(n: usize, a: &[T]) -> Result<Vec<T>, ValueError> {
    let (factors, order) = regular_factors(n, a)?;
    // The inverse of `L` is lower triangular as well.
    let mut x = identity(n);
    for (k, lower) in factors.chunks_exact(n).enumerate() {
        let (solved, rest) = x.split_at_mut(k * n);
        for first in (0..k).step_by(BLOCK) {
            let last = (first + BLOCK).min(k);
            let sources = (&solved[first * n..], n, 0);
            subtract_rows(&mut rest[..last], &lower[first..last], sources);
        }
    }
    back_substitute(n, &factors, n, &mut x)?;
    // A⁻¹ = U⁻¹ L⁻¹ P
    let mut out = vec![T::ZERO; n * n];
    for (row, target) in x.chunks_exact(n).zip(out.chunks_exact_mut(n)) {
        for (&value, &col) in row.iter().zip(&order) {
            target[col] = value;
        }
    }
    Ok(out)
}

/// Pivoted LU factors `(P, L, U)` with `P A = L U`.
pub(super) fn lu<T: Scalar>(rows: usize, cols: usize, a: &[T]) -> (Vec<T>, Vec<T>, Vec<T>) {
    let k = rows.min(cols);
    let mut u = a.to_vec();
    let pivots = eliminate(&mut u, rows, cols, 0.0);
    let mut p = vec![T::ZERO; rows * rows];
    let mut l = vec![T::ZERO; rows * k];
    for (row, &col) in pivots.order.iter().enumerate() {
        p[row * rows + col] = T::ONE;
        let lower = row.min(k);
        l[row * k..][..lower].copy_from_slice(&u[row * cols..][..lower]);
        if row < k {
            l[row * k + row] = T::ONE;
            u[row * cols..][..lower].fill(T::ZERO);
        }
    }
    u.truncate(k * cols);
    (p, l, u)
}

/// Lower-triangular Cholesky factor of a Hermitian positive definite matrix.
pub(super) fn cholesky<T: Scalar>(n: usize, a: &[T]) -> Result<Vec<T>, ValueError> {
    if !all_finite(a) {
        return Err(ValueError::NonFiniteResult);
    }
    let scale = max_abs(a).max(1.0);
    if !is_hermitian(n, a) {
        return Err(invalid_argument(
            "matrix must be symmetric or Hermitian positive definite",
        ));
    }
    // Row `j` of `lt` holds column `j` of the factor.
    let mut lt = vec![T::ZERO; n * n];
    let mut factors = Vec::with_capacity(n);
    for j in 0..n {
        let (done, rest) = lt.split_at_mut(j * n);
        let column = &mut rest[j..n];
        for (slot, &value) in column.iter_mut().zip(a[j * n + j..].iter().step_by(n)) {
            *slot = value;
        }
        factors.clear();
        factors.extend(done.chunks_exact(n).map(|previous| previous[j].conj()));
        subtract_rows(column, &factors, (done, n, j));
        let diagonal = column[0];
        if diagonal.im().abs() > 1e-10 * scale {
            return Err(invalid_argument(
                "matrix must be Hermitian positive definite",
            ));
        }
        if diagonal.re() <= 0.0 || !diagonal.re().is_finite() {
            return Err(invalid_argument("non-positive definite matrix"));
        }
        let root = T::ONE.scale(diagonal.re().sqrt());
        column[0] = root;
        for value in &mut column[1..] {
            *value = value.div(root);
        }
    }
    Ok(transposed(n, n, &lt))
}

/// Reduced row echelon form in place, with the numerical rank.
pub(super) fn rref<T: Scalar>(rows: usize, cols: usize, m: &mut [T]) -> usize {
    let tol = 1e-12 * max_abs(m).max(1.0) * rows.max(cols) as f64;
    let mut rank = 0;
    let mut pivot_row = Vec::with_capacity(cols);
    for col in 0..cols {
        if rank == rows {
            break;
        }
        let mut best = rank;
        let mut max = m[rank * cols + col].abs();
        for row in rank + 1..rows {
            let value = m[row * cols + col].abs();
            if value > max {
                max = value;
                best = row;
            }
        }
        if max <= tol || !max.is_finite() {
            continue;
        }
        if best != rank {
            let (first, second) = two_rows(m, cols, rank, best);
            first.swap_with_slice(second);
        }
        let row = &mut m[rank * cols..][..cols];
        let pivot = row[col];
        for value in row.iter_mut() {
            *value = value.div(pivot);
        }
        pivot_row.clear();
        pivot_row.extend_from_slice(row);
        for (index, row) in m.chunks_exact_mut(cols).enumerate() {
            let factor = row[col];
            if index != rank && factor != T::ZERO {
                subtract_scaled(row, factor, &pivot_row);
            }
        }
        rank += 1;
    }
    for value in m {
        if value.abs() <= tol * 1e-3 {
            *value = T::ZERO;
        }
    }
    rank
}

// ---------------------------------------------------------------------------
// Orthogonal reductions
// ---------------------------------------------------------------------------

/// Turn the column `x` into the Householder vector that maps it onto a
/// multiple of the first unit vector, returning `2 / |v|²`, or `None` when no
/// reflection is needed.
fn householder<T: Scalar>(x: &mut [T]) -> Option<f64> {
    let length = norm(x);
    if length == 0.0 || !length.is_finite() {
        return None;
    }
    let first = x[0].abs();
    let phase = if first == 0.0 {
        T::ONE
    } else {
        x[0].scale(1.0 / first)
    };
    x[0] = x[0].sub(phase.scale(-length));
    let v_norm2: f64 = x.iter().map(|c| c.norm2()).sum();
    if v_norm2 <= f64::MIN_POSITIVE || !v_norm2.is_finite() {
        return None;
    }
    Some(2.0 / v_norm2)
}

/// Apply `I - beta v v^H` from the left to the rows in `rows`, restricted to
/// the columns from `from` on.
fn reflect_rows<T: Scalar>(
    rows: &mut [T],
    width: usize,
    from: usize,
    (v, beta): (&[T], f64),
    dots: &mut Vec<T>,
) {
    dots.clear();
    dots.resize(width - from, T::ZERO);
    combine_rows(dots, v, (rows, width, from), |sum, weight, value| {
        sum.add(weight.conj().mul(value))
    });
    for value in dots.iter_mut() {
        *value = value.scale(beta);
    }
    for (row, &weight) in rows.chunks_exact_mut(width).zip(v) {
        subtract_scaled(&mut row[from..], weight, dots);
    }
}

/// Reflectors `I - beta v v^H` of a reduction, where `v` of step `k` starts at
/// row `k + shift`.
struct Reflectors<T> {
    n: usize,
    shift: usize,
    vectors: Vec<T>,
    betas: Vec<f64>,
}

impl<T: Scalar> Reflectors<T> {
    fn new(n: usize, shift: usize) -> Self {
        Self {
            n,
            shift,
            vectors: Vec::with_capacity(n * n),
            betas: Vec::with_capacity(n),
        }
    }

    /// Reflector mapping column `step` of the `n`-row matrix `m` onto a
    /// multiple of a unit vector.
    fn push(&mut self, m: &[T], width: usize) -> Option<(&[T], f64)> {
        let step = self.betas.len();
        let start = self.vectors.len();
        self.vectors.resize(start + step, T::ZERO);
        let column = m[step..].iter().step_by(width).skip(step + self.shift);
        self.vectors.extend(column);
        self.vectors.resize(start + self.n, T::ZERO);
        let len = self.n - self.shift - step;
        let v = &mut self.vectors[start + step..][..len];
        let beta = householder(v);
        self.betas.push(beta.unwrap_or(0.0));
        beta.map(|beta| (&*v, beta))
    }

    /// Product of all reflectors in order of creation.
    fn product(&self, dots: &mut Vec<T>) -> Vec<T> {
        let n = self.n;
        let mut q = identity::<T>(n);
        // Backwards, the part a reflector acts on is still an identity
        // outside its trailing block.
        for (step, &beta) in self.betas.iter().enumerate().rev() {
            if beta != 0.0 {
                let from = step + self.shift;
                let v = &self.vectors[step * n + step..][..n - from];
                reflect_rows(&mut q[from * n..], n, from, (v, beta), dots);
            }
        }
        q
    }
}

/// Householder QR factors `(Q, R)` with a square `Q`.
pub(super) fn qr<T: Scalar>(
    rows: usize,
    cols: usize,
    a: &[T],
) -> Result<(Vec<T>, Vec<T>), ValueError> {
    if !all_finite(a) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut r = a.to_vec();
    let mut reflectors = Reflectors::new(rows, 0);
    let mut dots = Vec::with_capacity(rows.max(cols));
    for step in 0..rows.min(cols) {
        if let Some(reflector) = reflectors.push(&r, cols) {
            reflect_rows(&mut r[step * cols..], cols, step, reflector, &mut dots);
            for value in r[step..].iter_mut().step_by(cols).skip(step + 1) {
                *value = T::ZERO;
            }
        }
    }
    let q = reflectors.product(&mut dots);
    if !all_finite(&q) || !all_finite(&r) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok((q, r))
}

/// Reduce a square matrix to upper Hessenberg form by similarity.
pub(super) fn hessenberg<T: Scalar>(n: usize, a: &[T]) -> Vec<T> {
    let mut h = a.to_vec();
    let mut reflectors = Reflectors::new(n, 1);
    let mut dots = Vec::with_capacity(n);
    for k in 0..n.saturating_sub(2) {
        let Some((v, beta)) = reflectors.push(&h, n) else {
            continue;
        };
        reflect_rows(&mut h[(k + 1) * n..], n, k, (v, beta), &mut dots);
        for row in h.chunks_exact_mut(n) {
            let tail = &mut row[k + 1..];
            let sum = sum_pairs(tail, v, T::mul).scale(beta);
            for (slot, &weight) in tail.iter_mut().zip(v) {
                *slot = slot.sub(sum.mul(weight.conj()));
            }
        }
        for value in h[k..].iter_mut().step_by(n).skip(k + 2) {
            *value = T::ZERO;
        }
    }
    h
}

/// One shifted QR step `H - μI = QR`, `H ← RQ + μI` on the leading `m × m`
/// block of an upper Hessenberg matrix whose rows start `n` elements apart.
///
/// The similarity leaves out the last sign change of `Q`, which does not
/// affect the eigenvalues.
pub(super) fn hessenberg_qr_step<T: Scalar>(
    n: usize,
    m: usize,
    h: &mut [T],
    shift: T,
) -> Result<(), ValueError> {
    for i in 0..m {
        h[i * n + i] = h[i * n + i].sub(shift);
    }
    // `R` replaces row after row from the top; its columns are final, and can
    // take the reflection from the right, two rows behind.
    let mut pending: Option<([T; 2], f64)> = None;
    for step in 0..m {
        let mut current = None;
        if step + 1 < m {
            let mut v = [h[step * n + step], h[(step + 1) * n + step]];
            if let Some(beta) = householder(&mut v) {
                let (upper, lower) = h[step * n..].split_at_mut(n);
                for (x, y) in upper[step..m].iter_mut().zip(&mut lower[step..m]) {
                    let sum = v[0].conj().mul(*x).add(v[1].conj().mul(*y)).scale(beta);
                    *x = x.sub(v[0].mul(sum));
                    *y = y.sub(v[1].mul(sum));
                }
                lower[step] = T::ZERO;
                current = Some((v, beta));
            }
        }
        if let Some((v, beta)) = pending {
            for row in h.chunks_mut(n).take(step + 1) {
                let [x, y] = [row[step - 1], row[step]];
                let sum = x.mul(v[0]).add(y.mul(v[1])).scale(beta);
                row[step - 1] = x.sub(sum.mul(v[0].conj()));
                row[step] = y.sub(sum.mul(v[1].conj()));
            }
        }
        pending = current;
    }
    let mut finite = true;
    for (i, row) in h.chunks_mut(n).take(m).enumerate() {
        row[i] = row[i].add(shift);
        finite &= all_finite(&row[..m]);
    }
    if finite {
        Ok(())
    } else {
        Err(ValueError::NonFiniteResult)
    }
}

// ---------------------------------------------------------------------------
// Hermitian eigenvalues and singular values
// ---------------------------------------------------------------------------

pub(super) fn is_hermitian<T: Scalar>(n: usize, a: &[T]) -> bool {
    let tol = 1e-11 * max_abs(a).max(1.0);
    (0..n).all(|i| {
        let row = &a[i * n + i..(i + 1) * n];
        let column = a[i * n + i..].iter().step_by(n);
        row[0].im().abs() <= tol
            && row
                .iter()
                .zip(column)
                .skip(1)
                .all(|(x, y)| x.sub(y.conj()).abs() <= tol)
    })
}

/// Largest order solved with Jacobi rotations, which are accurate and need no
/// set-up but take several times longer than a reduction for larger matrices.
const MAX_JACOBI_ORDER: usize = 16;

/// Eigenvalues of a Hermitian matrix in descending order.
pub(super) fn hermitian_eigenvalues<T: Scalar>(n: usize, a: &[T]) -> Result<Vec<f64>, ValueError> {
    if n <= MAX_JACOBI_ORDER {
        return hermitian_eigen(n, a).map(|(values, _)| values);
    }
    let mut tridiagonal = Tridiagonal::new(n, a);
    tridiagonal.diagonalise::<T>(&mut [])?;
    let mut values = tridiagonal.diagonal;
    values.sort_by(|x, y| y.total_cmp(x));
    Ok(values)
}

/// Eigenvalues of a Hermitian matrix in descending order with the matching
/// eigenvectors as rows.
pub(super) fn hermitian_eigen<T: Scalar>(
    n: usize,
    a: &[T],
) -> Result<(Vec<f64>, Vec<T>), ValueError> {
    let (values, vectors) = if n <= MAX_JACOBI_ORDER {
        jacobi(n, a)
    } else {
        let mut tridiagonal = Tridiagonal::new(n, a);
        let mut vectors = tridiagonal.basis();
        tridiagonal.diagonalise(&mut vectors)?;
        (tridiagonal.diagonal, vectors)
    };
    if !all_finite(&vectors) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| {
        values[j]
            .partial_cmp(&values[i])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut sorted = Vec::with_capacity(n * n);
    for &index in &order {
        sorted.extend_from_slice(&vectors[index * n..(index + 1) * n]);
    }
    Ok((order.iter().map(|&index| values[index]).collect(), sorted))
}

/// `a` with exact Hermitian symmetry.
fn symmetrised<T: Scalar>(n: usize, a: &[T]) -> Vec<T> {
    let mut m = a.to_vec();
    for i in 0..n {
        m[i * n + i] = T::ONE.scale(m[i * n + i].re());
        for j in i + 1..n {
            let average = m[i * n + j].add(m[j * n + i].conj()).scale(0.5);
            m[i * n + j] = average;
            m[j * n + i] = average.conj();
        }
    }
    m
}

/// Unordered eigenvalues, and eigenvectors as rows, by the classical Jacobi
/// method.
fn jacobi<T: Scalar>(n: usize, a: &[T]) -> (Vec<f64>, Vec<T>) {
    let mut m = symmetrised(n, a);
    let mut vectors = identity::<T>(n);
    let tol = 1e-14 * max_abs(&m).max(1.0);
    for _ in 0..(200 * n * n).max(32) {
        let (mut max, mut p, mut q) = (0.0, 0, 0);
        for (row, values) in m.chunks_exact(n).enumerate() {
            for (col, value) in values.iter().enumerate().skip(row + 1) {
                if value.abs() > max {
                    (max, p, q) = (value.abs(), row, col);
                }
            }
        }
        if max <= tol || !max.is_finite() {
            break;
        }
        let phase = m[p * n + q].scale(1.0 / max);
        let app = m[p * n + p].re();
        let aqq = m[q * n + q].re();
        let tau = (aqq - app) / (2.0 * max);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        // M ← U^H M U with U acting on the plane (p, q).
        let (right_p, right_q) = (phase.conj().scale(-s), phase.conj().scale(c));
        for row in m.chunks_exact_mut(n) {
            let (x, y) = (row[p], row[q]);
            row[p] = x.scale(c).add(y.mul(right_p));
            row[q] = x.scale(s).add(y.mul(right_q));
        }
        let left = (phase.scale(-s), phase.scale(c));
        rotate_rows(two_rows(&mut m, n, p, q), (c, s), left);
        rotate_rows(two_rows(&mut vectors, n, p, q), (c, s), (right_p, right_q));
    }
    let values = (0..n).map(|i| m[i * n + i].re()).collect();
    (values, vectors)
}

/// `(x, y) ← (c x + wp y, s x + wq y)` element by element.
#[inline]
fn rotate_rows<T: Scalar>((xs, ys): (&mut [T], &mut [T]), (c, s): (f64, f64), (wp, wq): (T, T)) {
    for (x_slot, y_slot) in xs.iter_mut().zip(ys) {
        let (x, y) = (*x_slot, *y_slot);
        *x_slot = x.scale(c).add(y.mul(wp));
        *y_slot = x.scale(s).add(y.mul(wq));
    }
}

/// Householder reduction `A = Q T Q^H` of a Hermitian matrix to a real
/// symmetric tridiagonal one.
struct Tridiagonal<T> {
    /// Divided out beforehand so that squares can neither overflow nor vanish.
    scale: f64,
    diagonal: Vec<f64>,
    /// Entry `k` couples rows `k` and `k + 1`; the last one is padding.
    off_diagonal: Vec<f64>,
    reflectors: Reflectors<T>,
    /// Unit factors that make the off-diagonal of `T` real.
    phases: Vec<T>,
}

impl<T: Scalar> Tridiagonal<T> {
    fn new(n: usize, a: &[T]) -> Self {
        let mut m = symmetrised(n, a);
        let scale = match max_abs(&m) {
            0.0 => 1.0,
            max => max,
        };
        for value in &mut m {
            *value = value.scale(1.0 / scale);
        }
        let mut reflectors = Reflectors::new(n, 1);
        let mut w = Vec::with_capacity(n);
        let mut phases = vec![T::ONE; n];
        let mut off_diagonal = vec![0.0; n];
        for k in 0..n - 1 {
            let mut coupling = m[(k + 1) * n + k];
            if k + 2 < n
                && let Some((v, beta)) = reflectors.push(&m, n)
            {
                let from = k + 1;
                // H x = x - v, as v^H x = |v|² / 2.
                coupling = coupling.sub(v[0]);
                // conj(w) = beta conj(A v) - …, from the rows of A = A^H.
                w.clear();
                w.resize(v.len(), T::ZERO);
                let trailing = &mut m[from * n..];
                combine_rows(&mut w, v, (trailing, n, from), |sum, weight, value| {
                    sum.add(weight.conj().mul(value))
                });
                let overlap = sum_pairs(&w, v, T::mul).re();
                for (slot, &x) in w.iter_mut().zip(v) {
                    let centred = slot.sub(x.conj().scale(0.5 * beta * overlap));
                    *slot = centred.scale(beta);
                }
                // A ← A - v w^H - w v^H
                for (row, (&x, &y)) in trailing.chunks_exact_mut(n).zip(v.iter().zip(&w)) {
                    let y = y.conj();
                    for (slot, (&right, &left)) in row[from..].iter_mut().zip(w.iter().zip(v)) {
                        *slot = slot.sub(x.mul(right)).sub(y.mul(left.conj()));
                    }
                }
            }
            let length = coupling.abs();
            off_diagonal[k] = length;
            phases[k + 1] = if length == 0.0 {
                phases[k]
            } else {
                phases[k].mul(coupling.scale(1.0 / length))
            };
        }
        Self {
            scale,
            diagonal: m.iter().step_by(n + 1).map(|value| value.re()).collect(),
            off_diagonal,
            reflectors,
            phases,
        }
    }

    /// Columns of `Q`, as rows.
    fn basis(&self) -> Vec<T> {
        let n = self.diagonal.len();
        let q = self.reflectors.product(&mut Vec::with_capacity(n));
        let mut basis = transposed(n, n, &q);
        for (row, &phase) in basis.chunks_exact_mut(n).zip(&self.phases) {
            for value in row {
                *value = value.mul(phase);
            }
        }
        basis
    }

    /// Implicit QL iteration, applying every rotation to the rows of
    /// `vectors`, which may be empty.
    fn diagonalise<V: Scalar>(&mut self, vectors: &mut [V]) -> Result<(), ValueError> {
        const MAX_ITERATIONS: usize = 60;
        let (d, e) = (&mut self.diagonal, &mut self.off_diagonal);
        let n = d.len();
        for l in 0..n {
            let mut iterations = 0;
            loop {
                let negligible =
                    |k: &usize| e[*k].abs() <= f64::EPSILON * (d[*k].abs() + d[*k + 1].abs());
                let end = (l..n - 1).find(negligible).unwrap_or(n - 1);
                if end == l {
                    break;
                }
                iterations += 1;
                if iterations > MAX_ITERATIONS {
                    return Err(invalid_argument(
                        "matrix eigenvalue iteration did not converge",
                    ));
                }
                let ratio = (d[l + 1] - d[l]) / (2.0 * e[l]);
                let root = ratio.hypot(1.0);
                let mut g = d[end] - d[l] + e[l] / (ratio + root.copysign(ratio));
                let (mut c, mut s, mut p) = (1.0, 1.0, 0.0);
                let mut split = false;
                for i in (l..end).rev() {
                    let f = s * e[i];
                    let b = c * e[i];
                    let r = (f * f + g * g).sqrt();
                    e[i + 1] = r;
                    if r == 0.0 {
                        d[i + 1] -= p;
                        e[end] = 0.0;
                        split = true;
                        break;
                    }
                    s = f / r;
                    c = g / r;
                    let shifted = d[i + 1] - p;
                    let r = (d[i] - shifted) * s + 2.0 * c * b;
                    p = s * r;
                    d[i + 1] = shifted + p;
                    g = c * r - b;
                    if !vectors.is_empty() {
                        let (lower, upper) = two_rows(vectors, n, i, i + 1);
                        for (x, y) in lower.iter_mut().zip(upper) {
                            let (a, b) = (*x, *y);
                            *y = a.scale(s).add(b.scale(c));
                            *x = a.scale(c).sub(b.scale(s));
                        }
                    }
                }
                if !split {
                    d[l] -= p;
                    e[l] = g;
                    e[end] = 0.0;
                }
            }
        }
        for value in d.iter_mut() {
            *value *= self.scale;
        }
        if all_finite(d) {
            Ok(())
        } else {
            Err(ValueError::NonFiniteResult)
        }
    }
}

/// Singular values with the factors `U` and `V^H`.
pub(super) type SvdParts<T> = (Vec<f64>, Vec<T>, Vec<T>);

/// `A^H A`.
fn gram<T: Scalar>(cols: usize, a: &[T]) -> Result<Vec<T>, ValueError> {
    if !all_finite(a) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut gram = vec![T::ZERO; cols * cols];
    let mut factors = Vec::with_capacity(BLOCK);
    for rows in a.chunks(BLOCK * cols) {
        for (i, out) in gram.chunks_exact_mut(cols).enumerate() {
            factors.clear();
            factors.extend(rows[i..].iter().step_by(cols).map(|x| x.conj()));
            add_rows(&mut out[i..], &factors, (rows, cols, i));
        }
    }
    for i in 0..cols {
        for j in 0..i {
            gram[i * cols + j] = gram[j * cols + i].conj();
        }
    }
    Ok(gram)
}

fn singular_value(eigenvalue: f64) -> f64 {
    eigenvalue.max(0.0).sqrt()
}

/// Singular values in descending order.
pub(super) fn singular_values<T: Scalar>(cols: usize, a: &[T]) -> Result<Vec<f64>, ValueError> {
    let mut values = hermitian_eigenvalues(cols, &gram(cols, a)?)?;
    for value in &mut values {
        *value = singular_value(*value);
    }
    if !all_finite(&values) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(values)
}

/// Unit vector `v` minimising `|A v|`.
pub(super) fn least_direction<T: Scalar>(cols: usize, a: &[T]) -> Result<Vec<T>, ValueError> {
    let (_, mut vectors) = hermitian_eigen(cols, &gram(cols, a)?)?;
    Ok(vectors.split_off((cols - 1) * cols))
}

/// Thin singular value decomposition through the Gram matrix `A^H A`, with
/// the singular vectors as rows of the results.
fn svd_rows<T: Scalar>(rows: usize, cols: usize, a: &[T]) -> Result<SvdParts<T>, ValueError> {
    let (mut s, vt) = hermitian_eigen(cols, &gram(cols, a)?)?;
    for value in &mut s {
        *value = singular_value(*value);
    }
    let zero_tol = s[0] * 1e-13;
    let at = transposed(rows, cols, a);
    let mut ut = vec![T::ZERO; cols * rows];
    let mut overlaps = Vec::with_capacity(cols);
    for j in 0..cols {
        if s[j] <= zero_tol || s[j] == 0.0 {
            continue;
        }
        let (previous, rest) = ut.split_at_mut(j * rows);
        let column = &mut rest[..rows];
        add_rows(column, &vt[j * cols..][..cols], (&at, rows, 0));
        for value in column.iter_mut() {
            *value = value.scale(1.0 / s[j]);
        }
        for block in previous.chunks(BLOCK * rows) {
            overlaps.clear();
            overlaps.extend(block.chunks_exact(rows).map(|other| dot(other, column)));
            subtract_rows(column, &overlaps, (block, rows, 0));
        }
        let length = norm(column);
        if length > 0.0 {
            for value in column.iter_mut() {
                *value = value.scale(1.0 / length);
            }
        }
    }
    complete_basis(rows, cols, &mut ut)?;
    if !all_finite(&s) || !all_finite(&ut) || !all_finite(&vt) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok((s, ut, vt))
}

/// Thin singular value decomposition `A = U diag(s) V^H` with `rows ≥ cols`.
pub(super) fn svd<T: Scalar>(rows: usize, cols: usize, a: &[T]) -> Result<SvdParts<T>, ValueError> {
    let (s, ut, mut vt) = svd_rows(rows, cols, a)?;
    conjugate(&mut vt);
    Ok((s, transposed(cols, rows, &ut), vt))
}

/// Moore-Penrose inverse, `cols × rows`.
pub(super) fn pseudoinverse<T: Scalar>(
    rows: usize,
    cols: usize,
    a: &[T],
) -> Result<Vec<T>, ValueError> {
    if rows < cols {
        let wide = pseudoinverse(cols, rows, &adjoint(rows, cols, a))?;
        return Ok(adjoint(rows, cols, &wide));
    }
    let (s, mut ut, vt) = svd_rows(rows, cols, a)?;
    conjugate(&mut ut);
    let tol = s[0] * 1e-12 * rows as f64;
    let mut out = vec![T::ZERO; cols * rows];
    let mut factors = Vec::with_capacity(cols);
    for (i, target) in out.chunks_exact_mut(rows).enumerate() {
        factors.clear();
        factors.extend(vt[i..].iter().step_by(cols).zip(&s).map(|(v, &s)| {
            if s <= tol || s == 0.0 {
                T::ZERO
            } else {
                v.scale(1.0 / s)
            }
        }));
        add_rows(target, &factors, (&ut, rows, 0));
    }
    if !all_finite(&out) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(out)
}

/// Replace vanishing rows of `ut`, which belong to zero singular values, so
/// that all rows form an orthonormal set.
fn complete_basis<T: Scalar>(rows: usize, cols: usize, ut: &mut [T]) -> Result<(), ValueError> {
    let mut norms: Vec<f64> = ut.chunks_exact(rows).map(norm).collect();
    for j in 0..cols {
        if norms[j] > 1e-8 {
            continue;
        }
        let candidate = (0..rows).find_map(|basis| {
            let mut candidate = vec![T::ZERO; rows];
            candidate[basis] = T::ONE;
            for (index, other) in ut.chunks_exact(rows).enumerate() {
                if index != j && norms[index] > 1e-8 {
                    let overlap = dot(other, &candidate);
                    subtract_scaled(&mut candidate, overlap, other);
                }
            }
            let length = norm(&candidate);
            (length > 1e-8).then_some((candidate, length))
        });
        let Some((candidate, length)) = candidate else {
            return Err(invalid_argument(
                "unable to complete orthonormal singular vector basis",
            ));
        };
        let row = &mut ut[j * rows..(j + 1) * rows];
        for (slot, value) in row.iter_mut().zip(candidate) {
            *slot = value.scale(1.0 / length);
        }
        norms[j] = norm(row);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic values in `[-1, 1]`.
    fn samples(count: usize, seed: f64) -> Vec<f64> {
        (0..count)
            .map(|i| ((i as f64 * 12.9898 + seed).sin() * 43_758.545_3).fract())
            .collect()
    }

    fn complex_samples(count: usize) -> Vec<C64> {
        samples(count, 0.3)
            .into_iter()
            .zip(samples(count, 4.1))
            .map(|(re, im)| C64::new(re, im))
            .collect()
    }

    fn assert_close<T: Scalar>(left: &[T], right: &[T]) {
        assert_eq!(left.len(), right.len());
        for (a, b) in left.iter().zip(right) {
            assert!(a.sub(*b).abs() < 1e-10);
        }
    }

    fn check_factorisations<T: Scalar>(rows: usize, cols: usize, a: &[T]) {
        let (q, r) = qr(rows, cols, a).unwrap();
        assert_close(&product(rows, &q, cols, &r), a);

        let (p, l, u) = lu(rows, cols, a);
        assert_close(
            &product(rows, &p, cols, a),
            &product(rows.min(cols), &l, cols, &u),
        );

        let (s, u, vh) = svd(rows, cols, a).unwrap();
        let mut scaled = vh;
        for (row, &value) in scaled.chunks_exact_mut(cols).zip(&s) {
            for entry in row {
                *entry = entry.scale(value);
            }
        }
        assert_close(&product(cols, &u, cols, &scaled), a);

        if rows == cols {
            let inverse = inverse(rows, a).unwrap();
            assert_close(&product(rows, a, rows, &inverse), &identity::<T>(rows));
        }
    }

    #[test]
    fn factorisations_reproduce_the_matrix() {
        for (rows, cols) in [(1, 1), (5, 5), (7, 4), (9, 9), (24, 21)] {
            check_factorisations(rows, cols, &samples(rows * cols, 0.7));
            check_factorisations(rows, cols, &complex_samples(rows * cols));
        }
    }

    #[test]
    fn rank_deficient_svd_completes_the_basis() {
        let a = [1.0, 2.0, 2.0, 4.0, 3.0, 6.0];
        let (s, u, _) = svd(3, 2, &a).unwrap();
        assert!(s[1] < 1e-7);
        let gram = product(3, &transposed(3, 2, &u), 2, &u);
        assert_close(&gram, &identity::<f64>(2));
    }

    #[test]
    fn hessenberg_qr_step_is_a_similarity() {
        let n = 6;
        let mut h = hessenberg(n, &complex_samples(n * n));
        let trace = |m: &[C64]| (0..n).fold(C64::ZERO, |sum, i| sum.add(m[i * n + i]));
        let before = (trace(&h), determinant(n, &h).unwrap());
        hessenberg_qr_step(n, n, &mut h, C64::new(0.3, -0.2)).unwrap();
        let after = (trace(&h), determinant(n, &h).unwrap());
        assert_close(&[before.0, before.1], &[after.0, after.1]);
        for row in 2..n {
            assert!(h[row * n..row * n + row - 1].iter().all(|c| c.is_zero()));
        }
    }

    fn check_hermitian_eigen<T: Scalar>(n: usize, a: &[T]) {
        let a = symmetrised(n, a);
        let (values, rows) = hermitian_eigen(n, &a).unwrap();
        assert!(values.is_sorted_by(|x, y| x >= y));
        let mut scaled = rows.clone();
        for (row, &value) in scaled.chunks_exact_mut(n).zip(&values) {
            for entry in row {
                *entry = entry.scale(value);
            }
        }
        conjugate(&mut scaled);
        assert_close(&product(n, &transposed(n, n, &rows), n, &scaled), &a);
        let alone = hermitian_eigenvalues(n, &a).unwrap();
        assert_close(&values, &alone);
    }

    #[test]
    fn hermitian_eigenvectors_diagonalise_both_solver_ranges() {
        for n in [1, 2, MAX_JACOBI_ORDER, MAX_JACOBI_ORDER + 1, 40] {
            check_hermitian_eigen(n, &samples(n * n, 2.3));
            check_hermitian_eigen(n, &complex_samples(n * n));
            check_hermitian_eigen(n, &identity::<f64>(n));
            check_hermitian_eigen(n, &vec![1.0; n * n]);
        }
    }

    #[test]
    fn eigenvalues_of_extreme_magnitude_stay_finite() {
        let n = MAX_JACOBI_ORDER + 4;
        for scale in [1e-200, 1e200] {
            let a: Vec<f64> = samples(n * n, 5.1).iter().map(|x| x * scale).collect();
            let a = symmetrised(n, &a);
            let sum: f64 = hermitian_eigenvalues(n, &a).unwrap().iter().sum();
            let trace: f64 = a.iter().step_by(n + 1).sum();
            assert!((sum - trace).abs() < 1e-12 * scale);
        }
    }

    #[test]
    fn solving_agrees_with_the_inverse_and_rejects_singular_matrices() {
        for n in [1, 3, 4, 9, 22] {
            let (a, b) = (samples(n * n, 0.9), samples(n * 2, 1.7));
            let x = solve(n, &a, 2, &b).unwrap();
            assert_close(&product(n, &inverse(n, &a).unwrap(), 2, &b), &x);
            assert_close(&product(n, &a, 2, &x), &b);
        }
        let ones = vec![1.0; 36];
        assert!(solve(6, &ones, 6, &ones).is_err());
        assert!(inverse(6, &ones).is_err());
        assert_eq!(determinant(6, &ones).unwrap(), 0.0);
        let (p, l, u) = lu(6, 6, &ones);
        assert_close(&product(6, &l, 6, &u), &product(6, &p, 6, &ones));
    }

    #[test]
    fn pseudoinverse_satisfies_the_penrose_equation() {
        for (rows, cols) in [(7, 4), (4, 7), (5, 5)] {
            let a = complex_samples(rows * cols);
            let inverse = pseudoinverse(rows, cols, &a).unwrap();
            let projector = product(cols, &a, rows, &inverse);
            assert_close(&product(rows, &projector, cols, &a), &a);
        }
    }
}
