//! LU factorisation of dense and banded matrices for the implicit solvers.

/// LU factors of a dense or banded matrix, stored row-major.
pub(crate) struct Factors {
    n: usize,
    band: usize,
    pub lu: Vec<f64>,
    pivots: Vec<usize>,
}

impl Factors {
    pub fn new(n: usize, band: Option<usize>) -> Self {
        Self {
            n,
            band: band.map_or(n, |band| band.min(n)),
            lu: vec![0.0; n * n],
            pivots: vec![0; n],
        }
    }

    /// Factor the matrix stored in `lu`; false when it is singular.
    pub fn factor(&mut self) -> bool {
        let n = self.n;
        for col in 0..n {
            let last_row = (col + self.band + 1).min(n);
            // Row exchanges widen the upper band up to twice its width.
            let last_col = (col + 2 * self.band + 1).min(n);
            let pivot = (col..last_row)
                .max_by(|&a, &b| {
                    let [a, b] = [a, b].map(|row| self.lu[row * n + col].abs());
                    a.total_cmp(&b)
                })
                .unwrap_or(col);
            let value = self.lu[pivot * n + col];
            if !value.is_finite() || value.abs() <= 1e-300 {
                return false;
            }
            self.pivots[col] = pivot;
            let (upper, lower) = self.lu.split_at_mut((col + 1) * n);
            let upper = &mut upper[col * n + col..col * n + last_col];
            if pivot != col {
                let start = (pivot - col - 1) * n + col;
                upper.swap_with_slice(&mut lower[start..start + last_col - col]);
            }
            for row in lower.chunks_exact_mut(n).take(last_row - col - 1) {
                let row = &mut row[col..last_col];
                let factor = row[0] / value;
                row[0] = factor;
                if factor != 0.0 {
                    for (slot, above) in row[1..].iter_mut().zip(&upper[1..]) {
                        *slot -= factor * above;
                    }
                }
            }
        }
        true
    }

    /// Solve in place; false when the solution is not finite.
    pub fn solve(&self, b: &mut [f64]) -> bool {
        let n = self.n;
        for col in 0..n {
            b.swap(col, self.pivots[col]);
            let value = b[col];
            if value != 0.0 {
                for (row, slot) in b.iter_mut().enumerate().skip(col + 1).take(self.band) {
                    *slot -= self.lu[row * n + col] * value;
                }
            }
        }
        for row in (0..n).rev() {
            let last_col = (row + 2 * self.band + 1).min(n);
            let factors = &self.lu[row * n + row..row * n + last_col];
            let known: f64 = factors[1..]
                .iter()
                .zip(&b[row + 1..last_col])
                .map(|(factor, value)| factor * value)
                .sum();
            b[row] = (b[row] - known) / factors[0];
        }
        b.iter().all(|value| value.is_finite())
    }
}
