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

/// Real parts of `data` when no element has an imaginary part.
pub(super) fn real_parts(data: &[C64]) -> Option<Vec<f64>> {
    data.iter()
        .all(|c| c.im == 0.0)
        .then(|| data.iter().map(|c| c.re).collect())
}

pub(super) fn to_complex<T: Scalar>(data: Vec<T>) -> Vec<C64> {
    data.into_iter().map(T::to_c64).collect()
}

fn all_finite<T: Scalar>(data: &[T]) -> bool {
    data.iter().all(|c| c.is_finite())
}

fn identity<T: Scalar>(n: usize) -> Vec<T> {
    let mut out = vec![T::ZERO; n * n];
    for row in 0..n {
        out[row * n + row] = T::ONE;
    }
    out
}

fn transposed<T: Scalar>(rows: usize, cols: usize, data: &[T]) -> Vec<T> {
    let mut out = Vec::with_capacity(data.len());
    for col in 0..cols {
        out.extend((0..rows).map(|row| data[row * cols + col]));
    }
    out
}

/// Largest finite magnitude in `data`.
pub(super) fn max_abs<T: Scalar>(data: &[T]) -> f64 {
    data.iter()
        .map(|c| c.abs())
        .filter(|v| v.is_finite())
        .fold(0.0, f64::max)
}

/// `target -= factor * source`.
#[inline]
fn subtract_scaled<T: Scalar>(target: &mut [T], factor: T, source: &[T]) {
    for (slot, &value) in target.iter_mut().zip(source) {
        *slot = slot.sub(factor.mul(value));
    }
}

/// `target += factor * source`.
#[inline]
fn add_scaled<T: Scalar>(target: &mut [T], factor: T, source: &[T]) {
    for (slot, &value) in target.iter_mut().zip(source) {
        *slot = slot.add(factor.mul(value));
    }
}

/// `Σ conj(a[i]) * b[i]`, accumulated front to back.
#[inline]
fn dot<T: Scalar>(a: &[T], b: &[T]) -> T {
    a.iter()
        .zip(b)
        .fold(T::ZERO, |sum, (&x, &y)| sum.add(x.conj().mul(y)))
}

fn norm<T: Scalar>(values: &[T]) -> f64 {
    values.iter().map(|c| c.norm2()).sum::<f64>().sqrt()
}

/// Two distinct rows of a row-major matrix, in argument order.
fn two_rows<T>(data: &mut [T], width: usize, a: usize, b: usize) -> (&mut [T], &mut [T]) {
    debug_assert_ne!(a, b);
    let (low, high) = (a.min(b), a.max(b));
    let (head, tail) = data.split_at_mut(high * width);
    let low_row = &mut head[low * width..(low + 1) * width];
    let high_row = &mut tail[..width];
    if a < b {
        (low_row, high_row)
    } else {
        (high_row, low_row)
    }
}

fn swap_rows<T>(data: &mut [T], width: usize, a: usize, b: usize) {
    if a != b {
        let (first, second) = two_rows(data, width, a, b);
        first.swap_with_slice(second);
    }
}

/// Row at or below `k` holding the largest entry of column `k`.
fn find_pivot<T: Scalar>(data: &[T], rows: usize, cols: usize, k: usize) -> (usize, f64) {
    let mut pivot = k;
    let mut max = data[k * cols + k].abs();
    for row in k + 1..rows {
        let value = data[row * cols + k].abs();
        if value > max {
            max = value;
            pivot = row;
        }
    }
    (pivot, max)
}

pub(super) fn determinant<T: Scalar>(n: usize, data: &[T]) -> Result<T, ValueError> {
    if !all_finite(data) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut m = data.to_vec();
    let mut det = T::ONE;
    for k in 0..n {
        let (pivot, max) = find_pivot(&m, n, n, k);
        if max == 0.0 || !max.is_finite() {
            return Ok(T::ZERO);
        }
        if pivot != k {
            swap_rows(&mut m, n, k, pivot);
            det = det.neg();
        }
        let (head, below) = m.split_at_mut((k + 1) * n);
        let pivot_row = &head[k * n..];
        let diagonal = pivot_row[k];
        det = det.mul(diagonal);
        for row in below.chunks_exact_mut(n) {
            let factor = row[k].div(diagonal);
            if factor != T::ZERO {
                subtract_scaled(&mut row[k + 1..], factor, &pivot_row[k + 1..]);
            }
        }
    }
    if !det.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(det)
}

/// Solve `A X = B` for `rhs_cols` right-hand sides by Gauss-Jordan elimination
/// with partial pivoting.
pub(super) fn solve<T: Scalar>(
    n: usize,
    a: &[T],
    rhs_cols: usize,
    b: &[T],
) -> Result<Vec<T>, ValueError> {
    if !all_finite(a) || !all_finite(b) {
        return Err(ValueError::NonFiniteResult);
    }
    let scale = max_abs(a);
    if scale == 0.0 {
        return Err(invalid_argument("matrix is singular"));
    }
    let tol = scale * 1e-14 * n.max(1) as f64;
    let mut m = a.to_vec();
    let mut x = b.to_vec();
    for k in 0..n {
        let (pivot, max) = find_pivot(&m, n, n, k);
        if max <= tol || !max.is_finite() {
            return Err(invalid_argument("matrix is singular"));
        }
        swap_rows(&mut m, n, k, pivot);
        swap_rows(&mut x, rhs_cols, k, pivot);
        // Columns up to `k` are unit vectors already and never read again.
        let diagonal = m[k * n + k];
        for value in &mut m[k * n + k + 1..(k + 1) * n] {
            *value = value.div(diagonal);
        }
        for value in &mut x[k * rhs_cols..(k + 1) * rhs_cols] {
            *value = value.div(diagonal);
        }
        for i in (0..n).filter(|&i| i != k) {
            let factor = m[i * n + k];
            if factor == T::ZERO {
                continue;
            }
            let (row, pivot_row) = two_rows(&mut m, n, i, k);
            subtract_scaled(&mut row[k + 1..], factor, &pivot_row[k + 1..]);
            let (row, pivot_row) = two_rows(&mut x, rhs_cols, i, k);
            subtract_scaled(row, factor, pivot_row);
        }
    }
    if !all_finite(&x) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(x)
}

pub(super) fn inverse<T: Scalar>(n: usize, data: &[T]) -> Result<Vec<T>, ValueError> {
    solve(n, data, n, &identity(n))
}

/// Pivoted LU factors `(P, L, U)` with `P A = L U`.
pub(super) fn lu<T: Scalar>(rows: usize, cols: usize, a: &[T]) -> (Vec<T>, Vec<T>, Vec<T>) {
    let k = rows.min(cols);
    let mut u = a.to_vec();
    let mut l = vec![T::ZERO; rows * k];
    for i in 0..k {
        l[i * k + i] = T::ONE;
    }
    let mut perm: Vec<usize> = (0..rows).collect();
    for col in 0..k {
        let (pivot, max) = find_pivot(&u, rows, cols, col);
        if max == 0.0 || !max.is_finite() {
            continue;
        }
        if pivot != col {
            swap_rows(&mut u, cols, col, pivot);
            perm.swap(col, pivot);
            let (first, second) = two_rows(&mut l, k, col, pivot);
            first[..col].swap_with_slice(&mut second[..col]);
        }
        let (head, below) = u.split_at_mut((col + 1) * cols);
        let pivot_row = &head[col * cols..];
        let diagonal = pivot_row[col];
        let lower = l.chunks_exact_mut(k).skip(col + 1);
        for (row, lower_row) in below.chunks_exact_mut(cols).zip(lower) {
            let factor = row[col].div(diagonal);
            lower_row[col] = factor;
            row[col] = T::ZERO;
            if factor != T::ZERO {
                subtract_scaled(&mut row[col + 1..], factor, &pivot_row[col + 1..]);
            }
        }
    }
    let mut p = vec![T::ZERO; rows * rows];
    for (row, &col) in perm.iter().enumerate() {
        p[row * rows + col] = T::ONE;
    }
    u.truncate(k * cols);
    (p, l, u)
}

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
    for (row, &weight) in rows.chunks_exact(width).zip(v) {
        add_scaled(dots, weight.conj(), &row[from..]);
    }
    for value in dots.iter_mut() {
        *value = value.scale(beta);
    }
    for (row, &weight) in rows.chunks_exact_mut(width).zip(v) {
        subtract_scaled(&mut row[from..], weight, dots);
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
    // Accumulating Q^T turns the column updates of Q into row updates.
    let mut qt = identity::<T>(rows);
    let mut v = Vec::with_capacity(rows);
    let mut dots = Vec::with_capacity(rows.max(cols));
    for step in 0..rows.min(cols) {
        v.clear();
        v.extend((step..rows).map(|row| r[row * cols + step]));
        let Some(beta) = householder(&mut v) else {
            continue;
        };
        reflect_rows(&mut r[step * cols..], cols, step, (&v, beta), &mut dots);
        for row in step + 1..rows {
            r[row * cols + step] = T::ZERO;
        }
        for value in &mut v {
            *value = value.conj();
        }
        reflect_rows(&mut qt[step * rows..], rows, 0, (&v, beta), &mut dots);
    }
    if !all_finite(&qt) || !all_finite(&r) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok((transposed(rows, rows, &qt), r))
}

/// Reduce a square matrix to upper Hessenberg form by similarity.
pub(super) fn hessenberg<T: Scalar>(n: usize, a: &[T]) -> Vec<T> {
    let mut h = a.to_vec();
    let mut v = Vec::with_capacity(n);
    let mut dots = Vec::with_capacity(n);
    for k in 0..n.saturating_sub(2) {
        v.clear();
        v.extend((k + 1..n).map(|row| h[row * n + k]));
        let Some(beta) = householder(&mut v) else {
            continue;
        };
        reflect_rows(&mut h[(k + 1) * n..], n, 0, (&v, beta), &mut dots);
        // Right multiplication; four rows at a time hide the latency of the
        // strictly ordered sums.
        let mut blocks = h.chunks_exact_mut(4 * n);
        for block in &mut blocks {
            let mut sums = [T::ZERO; 4];
            for (j, &weight) in v.iter().enumerate() {
                for (row, sum) in sums.iter_mut().enumerate() {
                    *sum = sum.add(block[row * n + k + 1 + j].mul(weight));
                }
            }
            for (row, sum) in block.chunks_exact_mut(n).zip(sums) {
                reflect_tail(&mut row[k + 1..], sum.scale(beta), &v);
            }
        }
        for row in blocks.into_remainder().chunks_exact_mut(n) {
            let tail = &mut row[k + 1..];
            let sum = tail
                .iter()
                .zip(&v)
                .fold(T::ZERO, |sum, (&x, &weight)| sum.add(x.mul(weight)));
            reflect_tail(tail, sum.scale(beta), &v);
        }
        for row in k + 2..n {
            h[row * n + k] = T::ZERO;
        }
    }
    h
}

/// `row -= factor * v^H`.
#[inline]
fn reflect_tail<T: Scalar>(row: &mut [T], factor: T, v: &[T]) {
    for (slot, &weight) in row.iter_mut().zip(v) {
        *slot = slot.sub(factor.mul(weight.conj()));
    }
}

/// One QR step `H = QR → RQ` on an upper Hessenberg matrix of order `m`.
///
/// Only two entries of every reflector are non-zero and `Q` is Hessenberg
/// again, so the step skips the terms known to vanish.
pub(super) fn hessenberg_qr_step<T: Scalar>(m: usize, r: &mut [T]) -> Result<Vec<T>, ValueError> {
    if !all_finite(r) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut q = identity::<T>(m);
    let mut dots = Vec::with_capacity(m);
    for step in 0..m {
        let len = (m - step).min(2);
        let mut column = [r[step * m + step], T::ZERO];
        if len == 2 {
            column[1] = r[(step + 1) * m + step];
        }
        let v = &mut column[..len];
        let Some(beta) = householder(v) else {
            continue;
        };
        let pair = &mut r[step * m..(step + len) * m];
        reflect_rows(pair, m, step, (v, beta), &mut dots);
        if len == 2 {
            r[(step + 1) * m + step] = T::ZERO;
        }
        for row in q.chunks_exact_mut(m).take(step + len) {
            let tail = &mut row[step..step + len];
            let sum = tail
                .iter()
                .zip(v.iter())
                .fold(T::ZERO, |sum, (&x, &weight)| sum.add(x.mul(weight)));
            reflect_tail(tail, sum.scale(beta), v);
        }
    }
    if !all_finite(&q) || !all_finite(r) {
        return Err(ValueError::NonFiniteResult);
    }
    let mut next = vec![T::ZERO; m * m];
    for (i, out) in next.chunks_exact_mut(m).enumerate() {
        for k in i..m {
            let from = k.saturating_sub(1);
            add_scaled(
                &mut out[from..],
                r[i * m + k],
                &q[k * m + from..(k + 1) * m],
            );
        }
    }
    if !all_finite(&next) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(next)
}

pub(super) fn is_hermitian<T: Scalar>(n: usize, a: &[T]) -> bool {
    let tol = 1e-11 * max_abs(a).max(1.0);
    (0..n).all(|i| {
        a[i * n + i].im().abs() <= tol
            && (i + 1..n).all(|j| a[i * n + j].sub(a[j * n + i].conj()).abs() <= tol)
    })
}

/// Largest off-diagonal magnitude of every row of the upper triangle.
///
/// Finding the next Jacobi pivot only needs these maxima, and one rotation
/// touches two rows and two columns, so keeping them current costs `O(n)`
/// instead of a full scan. Ties keep the leftmost entry of the topmost row.
struct RowMaxima {
    entries: Vec<(f64, usize)>,
}

impl RowMaxima {
    fn new<T: Scalar>(n: usize, m: &[T]) -> Self {
        Self {
            entries: (0..n).map(|row| Self::scan(n, m, row)).collect(),
        }
    }

    fn scan<T: Scalar>(n: usize, m: &[T], row: usize) -> (f64, usize) {
        const LANES: usize = 4;
        let larger = |a: f64, b: f64| if b > a { b } else { a };
        let values = &m[row * n + row + 1..(row + 1) * n];
        // Independent lanes let the compiler use vector maxima.
        let mut lanes = [0.0; LANES];
        let (chunks, rest) = values.as_chunks::<LANES>();
        for chunk in chunks {
            for (lane, value) in lanes.iter_mut().zip(chunk) {
                *lane = larger(*lane, value.abs());
            }
        }
        let max = rest
            .iter()
            .map(|value| value.abs())
            .chain(lanes)
            .fold(0.0, larger);
        let position = values.iter().position(|value| value.abs() == max);
        (max, position.map_or(0, |index| row + 1 + index))
    }

    fn pivot(&self) -> (f64, usize, usize) {
        let mut best = (0.0, 0, 0);
        for (row, &(value, col)) in self.entries.iter().enumerate() {
            if value > best.0 {
                best = (value, row, col);
            }
        }
        best
    }

    /// Refresh after a rotation in the plane `(p, q)` with `p < q`.
    fn update<T: Scalar>(&mut self, n: usize, m: &[T], p: usize, q: usize) {
        for row in 0..=q {
            if row == p || row == q || [p, q].contains(&self.entries[row].1) {
                self.entries[row] = Self::scan(n, m, row);
                continue;
            }
            for col in [p, q] {
                if col <= row {
                    continue;
                }
                let value = m[row * n + col].abs();
                let (max, at) = self.entries[row];
                if value > max || (value == max && value > 0.0 && col < at) {
                    self.entries[row] = (value, col);
                }
            }
        }
    }
}

/// Eigenvalues of a Hermitian matrix and its eigenvectors as rows, found with
/// the classical Jacobi method.
pub(super) fn hermitian_eigen<T: Scalar>(
    n: usize,
    a: &[T],
) -> Result<(Vec<f64>, Vec<T>), ValueError> {
    let mut m = a.to_vec();
    for i in 0..n {
        m[i * n + i] = T::ONE.scale(m[i * n + i].re());
        for j in i + 1..n {
            let average = m[i * n + j].add(m[j * n + i].conj()).scale(0.5);
            m[i * n + j] = average;
            m[j * n + i] = average.conj();
        }
    }
    let mut vectors = identity::<T>(n);
    let tol = 1e-14 * max_abs(&m).max(1.0);
    let max_rotations = 200usize.saturating_mul(n).saturating_mul(n).max(32);
    let mut maxima = RowMaxima::new(n, &m);
    for _ in 0..max_rotations {
        let (max, p, q) = maxima.pivot();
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
        maxima.update(n, &m, p, q);
    }
    if !all_finite(&vectors) {
        return Err(ValueError::NonFiniteResult);
    }
    let values = (0..n).map(|i| m[i * n + i].re()).collect();
    Ok((values, vectors))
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

/// [`hermitian_eigen`] ordered by descending eigenvalue.
pub(super) fn sorted_hermitian_eigen<T: Scalar>(
    n: usize,
    a: &[T],
) -> Result<(Vec<f64>, Vec<T>), ValueError> {
    let (values, vectors) = hermitian_eigen(n, a)?;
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
    for j in 0..n {
        let (done, rest) = lt.split_at_mut(j * n);
        let column = &mut rest[j..n];
        for (slot, row) in column.iter_mut().zip(j..n) {
            *slot = a[row * n + j];
        }
        for previous in done.chunks_exact(n) {
            subtract_scaled(column, previous[j].conj(), &previous[j..]);
        }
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

/// Singular values with the factors `U` and `V^H`.
pub(super) type SvdParts<T> = (Vec<f64>, Vec<T>, Vec<T>);

/// Thin singular value decomposition through the Gram matrix `A^H A`.
pub(super) fn svd<T: Scalar>(rows: usize, cols: usize, a: &[T]) -> Result<SvdParts<T>, ValueError> {
    if !all_finite(a) {
        return Err(ValueError::NonFiniteResult);
    }
    if cols == 0 {
        return Ok((Vec::new(), Vec::new(), Vec::new()));
    }
    let mut gram = vec![T::ZERO; cols * cols];
    for row in a.chunks_exact(cols) {
        for (i, out) in gram.chunks_exact_mut(cols).enumerate() {
            add_scaled(&mut out[i..], row[i].conj(), &row[i..]);
        }
    }
    for i in 0..cols {
        for j in 0..i {
            gram[i * cols + j] = gram[j * cols + i].conj();
        }
    }
    // Singular vectors are rows of `vt` and `ut` from here on.
    let (values, mut vt) = sorted_hermitian_eigen(cols, &gram)?;
    let s: Vec<f64> = values.iter().map(|value| value.max(0.0).sqrt()).collect();
    let zero_tol = s[0] * 1e-13;
    let at = transposed(rows, cols, a);
    let mut ut = vec![T::ZERO; cols * rows];
    for j in 0..cols {
        if s[j] <= zero_tol || s[j] == 0.0 {
            continue;
        }
        let (previous, rest) = ut.split_at_mut(j * rows);
        let column = &mut rest[..rows];
        for (source, &weight) in at.chunks_exact(rows).zip(&vt[j * cols..]) {
            add_scaled(column, weight, source);
        }
        for value in column.iter_mut() {
            *value = value.scale(1.0 / s[j]);
        }
        for other in previous.chunks_exact(rows) {
            let overlap = dot(other, column);
            subtract_scaled(column, overlap, other);
        }
        let length = norm(column);
        if length > 0.0 {
            for value in column.iter_mut() {
                *value = value.scale(1.0 / length);
            }
        }
    }
    complete_basis(rows, cols, &mut ut)?;
    for value in &mut vt {
        *value = value.conj();
    }
    if s.iter().any(|x| !x.is_finite()) || !all_finite(&ut) || !all_finite(&vt) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok((s, transposed(cols, rows, &ut), vt))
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

    fn product<T: Scalar>(rows: usize, inner: usize, a: &[T], b: &[T]) -> Vec<T> {
        let cols = b.len() / inner;
        let mut out = vec![T::ZERO; rows * cols];
        for (row, target) in a.chunks_exact(inner).zip(out.chunks_exact_mut(cols)) {
            for (&factor, source) in row.iter().zip(b.chunks_exact(cols)) {
                add_scaled(target, factor, source);
            }
        }
        out
    }

    fn assert_close<T: Scalar>(left: &[T], right: &[T]) {
        assert_eq!(left.len(), right.len());
        for (a, b) in left.iter().zip(right) {
            assert!(a.sub(*b).abs() < 1e-10);
        }
    }

    fn check_factorisations<T: Scalar>(rows: usize, cols: usize, a: &[T]) {
        let (q, r) = qr(rows, cols, a).unwrap();
        assert_close(&product(rows, rows, &q, &r), a);

        let (p, l, u) = lu(rows, cols, a);
        assert_close(
            &product(rows, rows, &p, a),
            &product(rows, rows.min(cols), &l, &u),
        );

        let (s, u, vh) = svd(rows, cols, a).unwrap();
        let mut scaled = vh;
        for (row, &value) in scaled.chunks_exact_mut(cols).zip(&s) {
            for entry in row {
                *entry = entry.scale(value);
            }
        }
        assert_close(&product(rows, cols, &u, &scaled), a);

        if rows == cols {
            let inverse = inverse(rows, a).unwrap();
            assert_close(&product(rows, rows, a, &inverse), &identity::<T>(rows));
        }
    }

    #[test]
    fn factorisations_reproduce_the_matrix() {
        for (rows, cols) in [(1, 1), (5, 5), (7, 4), (9, 9)] {
            check_factorisations(rows, cols, &samples(rows * cols, 0.7));
            check_factorisations(rows, cols, &complex_samples(rows * cols));
        }
    }

    #[test]
    fn rank_deficient_svd_completes_the_basis() {
        let a = [1.0, 2.0, 2.0, 4.0, 3.0, 6.0];
        let (s, u, _) = svd(3, 2, &a).unwrap();
        assert!(s[1] < 1e-7);
        let gram = product(2, 3, &transposed(3, 2, &u), &u);
        assert_close(&gram, &identity::<f64>(2));
    }

    #[test]
    fn hessenberg_qr_step_is_a_similarity() {
        let n = 6;
        let mut h = hessenberg(n, &complex_samples(n * n));
        let trace = |m: &[C64]| (0..n).fold(C64::ZERO, |sum, i| sum.add(m[i * n + i]));
        let before = (trace(&h), determinant(n, &h).unwrap());
        let next = hessenberg_qr_step(n, &mut h).unwrap();
        let after = (trace(&next), determinant(n, &next).unwrap());
        assert_close(&[before.0, before.1], &[after.0, after.1]);
        for row in 2..n {
            assert!(next[row * n..row * n + row - 1].iter().all(|c| c.is_zero()));
        }
    }

    #[test]
    fn row_maxima_track_rotated_planes() {
        let n = 7;
        // Coarse values provoke ties between entries.
        let mut m: Vec<f64> = samples(n * n, 1.9)
            .iter()
            .map(|x| (x * 3.0).round())
            .collect();
        let mut maxima = RowMaxima::new(n, &m);
        for round in 0..200 {
            let p = round % (n - 1);
            let q = p + 1 + round % (n - 1 - p);
            for (i, value) in samples(n, round as f64).into_iter().enumerate() {
                let value = (value * 3.0).round();
                m[i * n + p] = value;
                m[p * n + i] = value;
                m[i * n + q] = -value;
                m[q * n + i] = -value;
            }
            maxima.update(n, &m, p, q);
            assert_eq!(
                maxima.pivot(),
                RowMaxima::new(n, &m).pivot(),
                "round {round}"
            );
        }
    }
}
