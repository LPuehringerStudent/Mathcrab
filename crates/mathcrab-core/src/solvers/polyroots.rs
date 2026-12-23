//! Polynomial root finding matching Mathcad Prime 12 `polyroots`.
//!
//! Coefficients are supplied from the constant term `c_0` to the leading term
//! `c_n` (`c_0 + c_1 x + ... + c_n x^n`). Roots are found with Laguerre's
//! deflation method and validated/refined against a companion-matrix shifted
//! QR eigenvalue computation. Both real and complex roots are returned, with
//! near-real imaginary parts snapped to zero and deterministic ordering by
//! `(real, imaginary)` part.
//!
//! Dimensional coefficients are supported: when coefficient dimensions form a
//! geometric progression `dim(c_{k-1}) / dim(c_k) = dim(x)`, the returned
//! roots carry `dim(x)`.

use mathcrab_units::Dimension;

use crate::error::ValueError;
use crate::numeric::Number;
use crate::value::Value;

use super::ScalarMeta;

/// Maximum polynomial degree accepted by [`polyroots`] (guards QR cost).
pub const MAX_POLY_DEGREE: usize = 128;

/// Small complex helper used by the polynomial root kernels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct C64 {
    re: f64,
    im: f64,
}

impl C64 {
    const ZERO: Self = Self { re: 0.0, im: 0.0 };
    const ONE: Self = Self { re: 1.0, im: 0.0 };

    #[inline]
    fn new(re: f64, im: f64) -> Self {
        Self {
            // Adding zero turns -0.0 into +0.0 without a branch.
            re: re + 0.0,
            im: im + 0.0,
        }
    }

    #[inline]
    fn from_f64(x: f64) -> Self {
        Self::new(x, 0.0)
    }

    #[inline]
    fn from_number(n: Number) -> Self {
        Self::new(n.re(), n.im())
    }

    #[inline]
    fn is_zero(self) -> bool {
        self.re == 0.0 && self.im == 0.0
    }

    #[inline]
    fn is_finite(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }

    #[inline]
    fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }

    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self::new(self.re + rhs.re, self.im + rhs.im)
    }

    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.re - rhs.re, self.im - rhs.im)
    }

    #[inline]
    fn mul(self, rhs: Self) -> Self {
        Self::new(
            self.re * rhs.re - self.im * rhs.im,
            self.re * rhs.im + self.im * rhs.re,
        )
    }

    #[inline]
    fn scale(self, s: f64) -> Self {
        Self::new(self.re * s, self.im * s)
    }

    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.re, -self.im)
    }

    #[inline]
    fn conj(self) -> Self {
        Self::new(self.re, -self.im)
    }

    #[inline]
    fn div(self, rhs: Self) -> Option<Self> {
        if rhs.is_zero() {
            return None;
        }
        if rhs.re.abs() >= rhs.im.abs() {
            let r = rhs.im / rhs.re;
            let den = rhs.re + rhs.im * r;
            Some(Self::new(
                (self.re + self.im * r) / den,
                (self.im - self.re * r) / den,
            ))
        } else {
            let r = rhs.re / rhs.im;
            let den = rhs.im + rhs.re * r;
            Some(Self::new(
                (self.re * r + self.im) / den,
                (self.im * r - self.re) / den,
            ))
        }
    }

    #[inline]
    fn sqrt(self) -> Self {
        let r = self.abs();
        if r == 0.0 {
            return Self::ZERO;
        }
        let re = ((r + self.re) / 2.0).max(0.0).sqrt();
        let im_abs = ((r - self.re) / 2.0).max(0.0).sqrt();
        let im = if self.im < 0.0 { -im_abs } else { im_abs };
        Self::new(re, im)
    }
}

fn invalid_argument(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

fn extract_coefficients(value: &Value) -> Result<Vec<(C64, ScalarMeta)>, ValueError> {
    let items: &[Value] = match value {
        Value::Vector(items) => items,
        Value::Matrix(matrix) => {
            if matrix.rows != 1 && matrix.cols != 1 {
                return Err(ValueError::TypeMismatch {
                    expected: "a vector",
                    found: value.kind(),
                });
            }
            &matrix.data
        }
        other => {
            return Err(ValueError::TypeMismatch {
                expected: "a vector",
                found: other.kind(),
            });
        }
    };
    if items.len() < 2 {
        return Err(invalid_argument(
            "polyroots requires a coefficient vector with at least two entries",
        ));
    }
    if items.len() > MAX_POLY_DEGREE + 1 {
        return Err(invalid_argument(format!(
            "polynomial degree exceeds maximum of {MAX_POLY_DEGREE}"
        )));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let (number, meta) = ScalarMeta::from_any(item, "a real or complex scalar")?;
        out.push((C64::from_number(number), meta));
    }
    Ok(out)
}

fn polynomial_dimension(metas: &[ScalarMeta]) -> Result<Dimension, ValueError> {
    let first = metas[0].dim;
    if metas.iter().all(|meta| meta.dim == first) {
        // All terms share a dimension: x is dimensionless.
        return Ok(Dimension::DIMENSIONLESS);
    }
    let mut ratio: Option<Dimension> = None;
    for pair in metas.windows(2) {
        let step = pair[0]
            .dim
            .checked_div(pair[1].dim)
            .ok_or(ValueError::DimensionOverflow)?;
        match ratio {
            None => ratio = Some(step),
            Some(existing) if existing != step => {
                return Err(invalid_argument(
                    "polynomial coefficient dimensions do not form a geometric progression",
                ));
            }
            Some(_) => {}
        }
    }
    Ok(ratio.unwrap_or(Dimension::DIMENSIONLESS))
}

/// Evaluate `p(z)`, `p'(z)`, and `p''(z)` for ascending coefficients.
fn eval_with_derivatives(coeffs: &[C64], z: C64) -> (C64, C64, C64) {
    let n = coeffs.len().saturating_sub(1);
    let mut p = coeffs[n];
    let mut dp = C64::ZERO;
    let mut ddp = C64::ZERO;
    for i in (0..n).rev() {
        ddp = ddp.mul(z).add(dp.scale(2.0));
        dp = dp.mul(z).add(p);
        p = p.mul(z).add(coeffs[i]);
    }
    (p, dp, ddp)
}

fn eval_poly(coeffs: &[C64], z: C64) -> C64 {
    let mut p = C64::ZERO;
    for c in coeffs.iter().rev() {
        p = p.mul(z).add(*c);
    }
    p
}

fn laguerre_root(coeffs: &[C64], degree: usize) -> Result<C64, ValueError> {
    let n = degree as f64;
    let mut z = if degree == 1 {
        coeffs[0].neg().div(coeffs[1]).unwrap_or(C64::ONE)
    } else {
        C64::new(0.4, 0.9)
    };
    if !z.is_finite() {
        z = C64::new(0.0, 0.4);
    }
    let scale = coeffs
        .iter()
        .take(degree + 1)
        .map(|c| c.abs())
        .fold(1.0_f64, f64::max);
    for _ in 0..200 {
        let (p, dp, ddp) = eval_with_derivatives(&coeffs[..=degree], z);
        if p.abs() <= 1e-15 * scale {
            return Ok(z);
        }
        let Some(g) = dp.div(p) else {
            z = z.add(C64::new(0.1, 0.3));
            continue;
        };
        let h = g.mul(g).sub(ddp.div(p).unwrap_or(C64::ZERO));
        let inner = h.scale(n).sub(g.mul(g)).scale(n - 1.0);
        let mut denom = inner.sqrt();
        if (g.add(denom)).abs() < (g.sub(denom)).abs() {
            denom = denom.neg();
        }
        let denom_sum = g.add(denom);
        let Some(delta) = C64::from_f64(n).div(denom_sum) else {
            // Degenerate derivative: nudge the guess.
            z = z.add(C64::new(0.01, 0.02));
            continue;
        };
        if !delta.is_finite() {
            return Err(invalid_argument(
                "Laguerre iteration produced a non-finite step",
            ));
        }
        let next = z.sub(delta);
        if delta.abs() <= 1e-14 * (1.0 + next.abs()) {
            return Ok(next);
        }
        z = next;
    }
    Err(invalid_argument(
        "Laguerre polynomial root iteration did not converge",
    ))
}

fn laguerre_roots(coeffs: &[C64]) -> Result<Vec<C64>, ValueError> {
    let degree = coeffs.len() - 1;
    let mut work = coeffs.to_vec();
    let mut roots = Vec::with_capacity(degree);
    for current_degree in (1..=degree).rev() {
        let root = laguerre_root(&work, current_degree)?;
        if !root.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        roots.push(root);
        // Synthetic division of work[0..=current_degree] by (z - root).
        let mut quotient = vec![C64::ZERO; current_degree];
        quotient[current_degree - 1] = work[current_degree];
        for i in (1..current_degree).rev() {
            quotient[i - 1] = work[i].add(root.mul(quotient[i]));
        }
        work[..current_degree].copy_from_slice(&quotient);
    }
    Ok(roots)
}

fn companion_matrix(coeffs: &[C64]) -> Vec<C64> {
    let degree = coeffs.len() - 1;
    let mut matrix = vec![C64::ZERO; degree * degree];
    // Column companion matrix: subdiagonal ones, last column -a_0..-a_{n-1}.
    for row in 1..degree {
        matrix[row * degree + (row - 1)] = C64::ONE;
    }
    for row in 0..degree {
        matrix[row * degree + (degree - 1)] = coeffs[row].neg();
    }
    matrix
}

fn bottom_2x2_shift(h: &[C64], n: usize, m: usize) -> C64 {
    let a = h[(m - 2) * n + (m - 2)];
    let b = h[(m - 2) * n + (m - 1)];
    let c = h[(m - 1) * n + (m - 2)];
    let d = h[(m - 1) * n + (m - 1)];
    let trace = a.add(d);
    let det = a.mul(d).sub(b.mul(c));
    let disc = trace.mul(trace).sub(det.scale(4.0)).sqrt();
    let lambda1 = trace.add(disc).scale(0.5);
    let lambda2 = trace.sub(disc).scale(0.5);
    if lambda1.sub(d).abs() <= lambda2.sub(d).abs() {
        lambda1
    } else {
        lambda2
    }
}

fn qr_eigenvalues(mut h: Vec<C64>, n: usize) -> Result<Vec<C64>, ValueError> {
    if n == 0 {
        return Ok(Vec::new());
    }
    if n == 1 {
        return Ok(vec![h[0]]);
    }
    let mut eigenvalues = vec![C64::ZERO; n];
    let mut m = n;
    let mut total_iterations = 0usize;
    let max_total = 5000usize.saturating_mul(n);
    let mut per_size_iterations = 0usize;
    while m > 1 {
        if total_iterations >= max_total {
            return Err(invalid_argument(
                "companion matrix QR eigenvalue iteration did not converge",
            ));
        }
        let sub = h[(m - 1) * n + (m - 2)];
        let scale = h[(m - 2) * n + (m - 2)].abs()
            + h[(m - 1) * n + (m - 1)].abs()
            + h[(m - 1) * n + (m - 2)].abs()
            + 1.0;
        if sub.abs() <= 1e-14 * scale {
            h[(m - 1) * n + (m - 2)] = C64::ZERO;
            eigenvalues[m - 1] = h[(m - 1) * n + (m - 1)];
            m -= 1;
            per_size_iterations = 0;
            continue;
        }
        let shift = if per_size_iterations > 0 && per_size_iterations.is_multiple_of(12) {
            C64::new(0.75, 0.5)
        } else {
            bottom_2x2_shift(&h, n, m)
        };
        // Modified Gram-Schmidt QR of active (H[0..m,0..m] - shift I).
        let mut columns = vec![vec![C64::ZERO; m]; m];
        for col in 0..m {
            for row in 0..m {
                let mut value = h[row * n + col];
                if row == col {
                    value = value.sub(shift);
                }
                columns[col][row] = value;
            }
        }
        let mut q = vec![vec![C64::ZERO; m]; m];
        let mut r = vec![C64::ZERO; m * m];
        for col in 0..m {
            let mut v = columns[col].clone();
            for prev in 0..col {
                let mut dot = C64::ZERO;
                for row in 0..m {
                    dot = dot.add(q[prev][row].conj().mul(v[row]));
                }
                r[prev * m + col] = dot;
                for row in 0..m {
                    v[row] = v[row].sub(q[prev][row].mul(dot));
                }
            }
            let norm = v
                .iter()
                .map(|c| c.mul(c.conj()).re)
                .sum::<f64>()
                .max(0.0)
                .sqrt();
            if norm == 0.0 || !norm.is_finite() {
                // Rank-deficient shifted matrix: deflate using an exceptional step.
                per_size_iterations += 1;
                total_iterations += 1;
                if per_size_iterations > 500 {
                    return Err(invalid_argument(
                        "companion matrix QR eigenvalue iteration stalled",
                    ));
                }
                let mut exceptional = h.clone();
                exceptional[(m - 1) * n + (m - 1)] =
                    exceptional[(m - 1) * n + (m - 1)].add(C64::new(1e-6, 1e-6));
                h = exceptional;
                continue;
            }
            for row in 0..m {
                q[col][row] = v[row].scale(1.0 / norm);
            }
            r[col * m + col] = C64::from_f64(norm);
        }
        // H = R Q + shift I, keeping the active upper-Hessenberg shape.
        let mut next = vec![C64::ZERO; m * m];
        for i in 0..m {
            for j in 0..m {
                let mut sum = C64::ZERO;
                for k in 0..m {
                    let r_ik = if i <= k { r[i * m + k] } else { C64::ZERO };
                    sum = sum.add(r_ik.mul(q[k][j]));
                }
                if i == j {
                    sum = sum.add(shift);
                }
                next[i * m + j] = sum;
            }
        }
        for i in 0..m {
            for j in 0..m {
                h[i * n + j] = if i > j + 1 {
                    C64::ZERO
                } else {
                    next[i * m + j]
                };
            }
        }
        per_size_iterations += 1;
        total_iterations += 1;
    }
    eigenvalues[0] = h[0];
    if eigenvalues.iter().any(|c| !c.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    Ok(eigenvalues)
}

fn max_relative_residual(coeffs: &[C64], roots: &[C64]) -> f64 {
    let scale = coeffs.iter().map(|c| c.abs()).fold(1.0_f64, f64::max);
    roots
        .iter()
        .map(|root| eval_poly(coeffs, *root).abs() / scale)
        .fold(0.0_f64, f64::max)
}

fn polish_roots(coeffs: &[C64], roots: &mut [C64]) {
    for root in roots.iter_mut() {
        let mut z = *root;
        let initial = eval_poly(coeffs, z).abs();
        let mut best = z;
        let mut best_residual = initial;
        for _ in 0..24 {
            let (p, dp, _) = eval_with_derivatives(coeffs, z);
            let Some(step) = p.div(dp) else {
                break;
            };
            if !step.is_finite() {
                break;
            }
            let next = z.sub(step);
            if !next.is_finite() {
                break;
            }
            let residual = eval_poly(coeffs, next).abs();
            if residual <= best_residual {
                best = next;
                best_residual = residual;
            }
            z = next;
            if step.abs() <= 1e-15 * (1.0 + z.abs()) {
                break;
            }
        }
        if best_residual <= initial {
            *root = best;
        }
    }
}

/// Find all real and complex roots of a polynomial given coefficients from the
/// constant term `c_0` to the leading term `c_n`.
///
/// Accepts a [`Value::Vector`] or a one-row/one-column [`Value::Matrix`] of
/// real or complex coefficients and returns a vector of roots carrying any
/// dimensional unit implied by a geometric coefficient dimension progression.
pub fn polyroots(value: &Value) -> Result<Value, ValueError> {
    let extracted = extract_coefficients(value)?;
    let root_dim = polynomial_dimension(
        &extracted
            .iter()
            .map(|(_, meta)| meta.clone())
            .collect::<Vec<_>>(),
    )?;
    let mut coeffs: Vec<C64> = extracted.into_iter().map(|(c, _)| c).collect();
    // Trim zero leading coefficients (highest degree terms).
    while coeffs.len() > 1 && coeffs.last().is_some_and(|c| c.is_zero()) {
        coeffs.pop();
    }
    if coeffs.len() < 2 {
        return Err(invalid_argument(
            "polynomial must have degree at least one (non-zero leading coefficient)",
        ));
    }
    let lead = *coeffs.last().unwrap();
    let Some(inv_lead) = C64::ONE.div(lead) else {
        return Err(invalid_argument(
            "leading polynomial coefficient must be non-zero",
        ));
    };
    if !inv_lead.is_finite() {
        return Err(ValueError::NonFiniteResult);
    }
    for c in &mut coeffs {
        *c = c.mul(inv_lead);
    }
    let all_real = coeffs.iter().all(|c| c.im == 0.0);
    let degree = coeffs.len() - 1;

    let mut roots = match laguerre_roots(&coeffs) {
        Ok(mut candidate) => {
            polish_roots(&coeffs, &mut candidate);
            let laguerre_residual = max_relative_residual(&coeffs, &candidate);
            // The companion matrix is a far slower fallback, so consult it
            // only when Laguerre's roots are poor.
            let companion = (laguerre_residual > 1e-8)
                .then(|| qr_eigenvalues(companion_matrix(&coeffs), degree).ok())
                .flatten();
            match companion {
                Some(mut comp) => {
                    polish_roots(&coeffs, &mut comp);
                    if max_relative_residual(&coeffs, &comp) < laguerre_residual {
                        comp
                    } else {
                        candidate
                    }
                }
                None => candidate,
            }
        }
        Err(_) => {
            let mut comp = qr_eigenvalues(companion_matrix(&coeffs), degree)?;
            polish_roots(&coeffs, &mut comp);
            comp
        }
    };
    if roots.len() != degree || roots.iter().any(|r| !r.is_finite()) {
        return Err(ValueError::NonFiniteResult);
    }
    // Snap near-real roots and order deterministically.
    for root in &mut roots {
        let threshold = 1e-9 * (1.0 + root.re.abs() + root.im.abs());
        if root.im.abs() <= threshold {
            root.im = 0.0;
        }
        if all_real && root.im.abs() <= 1e-7 * (1.0 + root.re.abs()) {
            root.im = 0.0;
        }
        if root.re == 0.0 {
            root.re = 0.0;
        }
    }
    roots.sort_by(|a, b| {
        a.re.total_cmp(&b.re).then_with(|| {
            let ai = if a.im == 0.0 { 0.0 } else { a.im };
            let bi = if b.im == 0.0 { 0.0 } else { b.im };
            ai.total_cmp(&bi)
        })
    });
    let mut out = Vec::with_capacity(roots.len());
    for root in roots {
        let Some(number) = Number::complex(root.re, root.im).ok() else {
            return Err(ValueError::NonFiniteResult);
        };
        if root_dim.is_dimensionless() {
            out.push(Value::Number(number));
        } else {
            out.push(Value::quantity(number, root_dim, None)?);
        }
    }
    Value::vector(out)
}
