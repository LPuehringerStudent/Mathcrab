//! Statement parsing.

use super::text;
use crate::runner::{Benchmark, timed};

/// Realistic statements covering the whole linear grammar.
pub(super) const CORPUS: &[&str] = &[
    // Units and fractions.
    "L := 6 * m",
    "w := 12 * kN / m",
    "E := 210 * GPa",
    "I := 4250 * cm^4",
    "T := 20 °C",
    "delta := 5 * w * L^4 / (384 * E * I)",
    "sigma := to_unit(M_max * (h / 2) / I, \"MPa\")",
    "Re_D := rho * v * D / mu",
    "f_n := 1 / (2 * pi) * sqrt(k / m_1)",
    "eta := (T_h - T_c) / (T_h + T_c / (1 + 1 / (2 + x)))",
    "P := n * R * T / (V - n * b) - a * n^2 / V^2",
    "x_1 := (-b + sqrt(b^2 - 4 * a * c)) / (2 * a)",
    "g ≡ 9.81 * m / s^2",
    "u := 1.602e-19 * V",
    // Functions, logic and postfix operators.
    "V(x) := w * (L / 2 - x)",
    "M(x) := w * x * (L - x) / 2",
    "f(x, y) := exp(-(x^2 + y^2) / 2) * cos(3 * x)",
    "h(t) := if(t < 0, 0, if(t < 1, t, 1))",
    "n! / (k! * (n - k)!)",
    "50% * total",
    "a < b && b <= c || !(d == e)",
    "p ⊕ q",
    "x ∈ [1, 2, 3]",
    "|z|",
    "r ∠ θ",
    "3 + 4i",
    // Vectors, matrices and ranges.
    "v := [1, 2, 3, 4, 5]",
    "A := [4, -2, 1; -2, 4, -2; 1, -2, 4]",
    "B := A^T * A + 2 * identity(3)",
    "x := M⁻¹ * b",
    "u × v",
    "A[1, 2] + A[2, 1]",
    "M^<1>",
    "i := 0..10",
    "t := 0, 0.1..10",
    "∑v",
    // Calculus.
    "∫(x^2 * sin(x), x, 0, pi)",
    "int(exp(-x^2), x, -10, 10)",
    "∫(∫(x * y, x, 0, y), y, 0, 1)",
    "d/dx x^3 + 2 * x",
    "d^2/dx^2 sin(x)^2",
    "∂/∂x x * y",
    "diff(x^3 * ln(x), x, 2)",
    "sum(1 / k^2, k, 1, 100)",
    "sum(k^2, k in 1..5)",
    "prod(k, k, 1, 5)",
    "lim(sin(x) / x, x, 0)",
    "grad(x^2 + y^2, x, y)",
    // Programs.
    "s(n) := { a <- 0; for k in 1..n { a <- a + k }; a }",
    "c(n) := { i <- 0; while n > 1 { if mod(n, 2) == 0 { n <- n / 2 } else { n <- 3 * n + 1 }; i <- i + 1 }; i }",
    "q(x) := { if x > 0 { return x } else if x == 0 { return 0 } else { return -x } }",
    "{ try { return 1 / x } on error { return 0 } }",
    // Symbolic evaluation.
    "(x + 1)^3 -> expand",
    "x^2 - 1 → factor",
    "(x + 1)^3 → expand → factor",
    "x^2 + 2 * x * y + y^2 → simplify, max → factor hide_lhs",
    "x * y + x → collect(x)",
    "1 / (x^2 - 1) → parfrac(x)",
    "a * x + b → substitute(x == 2) → float(5)",
];

pub(super) fn benchmarks() -> Vec<Benchmark> {
    vec![Benchmark::new("parser/corpus", || {
        for source in CORPUS {
            super::parse(source)?;
        }
        Ok(timed(|| {
            CORPUS
                .iter()
                .map(|source| mathcrab_parser::parse_statement(std::hint::black_box(source)))
                .collect::<Result<Vec<_>, _>>()
                .map_err(text)
        }))
    })]
}
