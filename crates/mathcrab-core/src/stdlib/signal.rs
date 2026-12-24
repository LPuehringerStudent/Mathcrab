//! Fourier transforms, window functions, convolution, and spectral analysis.

use std::f64::consts::PI;

use crate::error::ValueError;
use crate::numeric::{Complex, Number};
use crate::value::{Value, ValueKind};

use super::fitting::least_squares;
use super::util::{real_integer, wrong_arity};
use super::{complex_scalar, real_scalar, roll_index};

mod channels;
mod fft;
mod filters;
mod resampling;
mod spectra;
mod time_frequency;
mod transforms;
mod wavelets;

pub(crate) use spectra::pink_noise;

type ArrayShape = Option<(usize, usize)>;
type ComplexArray = (ArrayShape, Vec<C64>);
type SpectralTriple = (Vec<f64>, Vec<f64>, Vec<C64>);

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct C64 {
    pub(super) re: f64,
    pub(super) im: f64,
}

impl C64 {
    const fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }

    const fn zero() -> Self {
        Self::new(0.0, 0.0)
    }

    fn from_polar(magnitude: f64, angle: f64) -> Self {
        Self::new(magnitude * angle.cos(), magnitude * angle.sin())
    }

    fn add(self, other: Self) -> Self {
        Self::new(self.re + other.re, self.im + other.im)
    }

    fn sub(self, other: Self) -> Self {
        Self::new(self.re - other.re, self.im - other.im)
    }

    fn mul(self, other: Self) -> Self {
        Self::new(
            self.re * other.re - self.im * other.im,
            self.re * other.im + self.im * other.re,
        )
    }

    fn over(self, other: Self) -> Self {
        self.mul(other.conj()).scale(1.0 / other.abs2())
    }

    pub(super) fn scale(self, factor: f64) -> Self {
        Self::new(self.re * factor, self.im * factor)
    }

    fn conj(self) -> Self {
        Self::new(self.re, -self.im)
    }

    fn abs2(self) -> f64 {
        self.re * self.re + self.im * self.im
    }
}

#[inline(never)]
pub(crate) fn dispatch(
    original: &str,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "fft" => builtin_real_fft(args, original == "FFT"),
        "ifft" => builtin_real_ifft(args, original == "IFFT"),
        "cfft" => builtin_complex_fft(args, original == "CFFT", false),
        "icfft" => builtin_complex_fft(args, original == "ICFFT", true),
        "fftshift" => builtin_fftshift(args),
        "hamming" => builtin_window(args, WindowKind::Hamming),
        "hanning" => builtin_window(args, WindowKind::Hanning),
        "blackman" => builtin_window(args, WindowKind::Blackman),
        "triangular" => builtin_window(args, WindowKind::Triangular),
        "kaiser" => builtin_window(args, WindowKind::Kaiser),
        "gaussian" => builtin_window(args, WindowKind::Gaussian),
        "convol" => builtin_convol(args),
        "deconvol" => builtin_deconvol(args),
        "convolve" => builtin_filter(args, Filter::Convolution),
        "crosscorr" | "correlate" => builtin_filter(args, Filter::Correlation),
        "deconvolve" => builtin_deconvolve(args),
        "movavg" => builtin_movavg(args),
        "detrend" => builtin_detrend(args),
        "hilbert" => builtin_hilbert(args),
        "pspectrum" => builtin_pspectrum(args),
        "snr" => builtin_snr(args),
        "coherence" => builtin_coherence(args),
        "cspectrum" => builtin_cspectrum(args),
        _ => {
            return transforms::dispatch(name, args)
                .or_else(|| filters::dispatch(name, args))
                .or_else(|| resampling::dispatch(name, args))
                .or_else(|| spectra::dispatch(name, args))
                .or_else(|| time_frequency::dispatch(name, args))
                .or_else(|| wavelets::dispatch(name, args));
        }
    })
}

// ---------------------------------------------------------------------------
// Complex FFT core (powers of two and Bluestein)
// ---------------------------------------------------------------------------

/// `exp(sign πi k² / n)` for `k < n`.
fn bluestein_chirp(n: usize, sign: f64) -> Vec<C64> {
    let modulus = 2 * n as u64;
    let angle = |k: u64| sign * PI * (k * k % modulus) as f64 / n as f64;
    (0..n as u64)
        .map(|k| C64::from_polar(1.0, angle(k)))
        .collect()
}

fn dft_1d(input: &[C64], sign: f64) -> Result<Vec<C64>, ValueError> {
    let n = input.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    if n == 1 {
        return Ok(input.to_vec());
    }
    if n > 500_000 {
        return Err(ValueError::InvalidArgument(
            "vector is too long for the Fourier transform".into(),
        ));
    }
    if n.is_power_of_two() {
        return Ok(fft::transform(input, sign));
    }
    // Bluestein's algorithm reduces the general-length DFT to a power-of-two
    // convolution of length M >= 2N - 1.
    let m = (2 * n - 1).next_power_of_two();
    let chirp = bluestein_chirp(n, sign);
    let mut a = vec![C64::zero(); m];
    for ((slot, x), &w) in a.iter_mut().zip(input).zip(&chirp) {
        *slot = x.mul(w);
    }
    let mut b = vec![C64::zero(); m];
    b[0] = chirp[0].conj();
    for (k, w) in chirp.iter().enumerate().skip(1) {
        b[k] = w.conj();
        b[m - k] = w.conj();
    }
    let mut spectrum = fft::transform(&a, -1.0);
    for (x, y) in spectrum.iter_mut().zip(fft::transform(&b, -1.0)) {
        *x = x.mul(y);
    }
    let convolution = fft::transform(&spectrum, 1.0);
    let inv_m = 1.0 / m as f64;
    let mut out = Vec::with_capacity(n);
    for (value, &w) in convolution.iter().zip(&chirp) {
        let value = value.scale(inv_m).mul(w);
        if !value.re.is_finite() || !value.im.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        out.push(value);
    }
    Ok(out)
}

pub(super) fn dft_2d(
    data: &mut [C64],
    rows: usize,
    cols: usize,
    sign: f64,
) -> Result<(), ValueError> {
    let mut row = vec![C64::zero(); cols];
    for r in 0..rows {
        row.copy_from_slice(&data[r * cols..(r + 1) * cols]);
        let transformed = dft_1d(&row, sign)?;
        data[r * cols..(r + 1) * cols].copy_from_slice(&transformed);
    }
    let mut col = vec![C64::zero(); rows];
    for c in 0..cols {
        for r in 0..rows {
            col[r] = data[r * cols + c];
        }
        let transformed = dft_1d(&col, sign)?;
        for r in 0..rows {
            data[r * cols + c] = transformed[r];
        }
    }
    Ok(())
}

fn complex_element(value: &Value) -> Result<C64, ValueError> {
    complex_scalar(value).map(|(re, im)| C64::new(re, im))
}

fn parse_complex_array(value: &Value, allow_scalar: bool) -> Result<ComplexArray, ValueError> {
    let collect = |items: &[Value]| -> Result<Vec<C64>, ValueError> {
        let mut out = vec![C64::zero(); items.len()];
        for (slot, item) in out.iter_mut().zip(items) {
            *slot = match item {
                Value::Number(Number::Real(re)) => C64::new(*re, 0.0),
                item => complex_element(item)?,
            };
        }
        Ok(out)
    };
    match value {
        Value::Number(_) if allow_scalar => Ok((None, vec![complex_element(value)?])),
        Value::Vector(items) => Ok((None, collect(items)?)),
        Value::Matrix(matrix) => {
            let shape = Some((matrix.rows, matrix.cols));
            Ok((shape, collect(&matrix.data)?))
        }
        Value::Range(range) => {
            let items = (0..range.len()).map(|i| complex_element(&range.element(i)?));
            Ok((None, items.collect::<Result<_, _>>()?))
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a vector or matrix",
            found: other.kind(),
        }),
    }
}

/// Arrange scalars, all of them finite, as a vector or matrix.
fn build_array(
    shape: ArrayShape,
    finite: bool,
    scalars: impl Iterator<Item = Number>,
) -> Result<Value, ValueError> {
    if !finite {
        return Err(ValueError::NonFiniteResult);
    }
    let data = scalars.map(Value::Number).collect();
    match shape {
        Some((rows, cols)) => Value::matrix(rows, cols, data),
        None => Ok(Value::Vector(data)),
    }
}

fn build_complex_array(shape: ArrayShape, values: &[C64]) -> Result<Value, ValueError> {
    let finite = values.iter().fold(true, |finite, value| {
        finite & value.re.is_finite() & value.im.is_finite()
    });
    let scalar = |value: &C64| {
        // Adding zero turns -0.0 into +0.0.
        let (re, im) = (value.re + 0.0, value.im + 0.0);
        if im == 0.0 {
            Number::Real(re)
        } else {
            Number::Complex(Complex { re, im })
        }
    };
    build_array(shape, finite, values.iter().map(scalar))
}

fn build_real_array(shape: ArrayShape, values: &[f64]) -> Result<Value, ValueError> {
    let finite = values.iter().all(|value| value.is_finite());
    let scalar = |value: &f64| Number::Real(value + 0.0);
    build_array(shape, finite, values.iter().map(scalar))
}

fn real_input_vector(value: &Value, label: &'static str) -> Result<Vec<f64>, ValueError> {
    match value {
        Value::Vector(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(real_scalar(item, label)?);
            }
            Ok(out)
        }
        Value::Matrix(matrix) if matrix.cols == 1 => {
            let mut out = Vec::with_capacity(matrix.rows);
            for item in &matrix.data {
                out.push(real_scalar(item, label)?);
            }
            Ok(out)
        }
        other => Err(ValueError::TypeMismatch {
            expected: label,
            found: other.kind(),
        }),
    }
}

// ---------------------------------------------------------------------------
// Public Fourier transforms
// ---------------------------------------------------------------------------

fn transform_complex_array(
    value: &Value,
    uppercase: bool,
    inverse: bool,
) -> Result<Value, ValueError> {
    let (shape, mut data) = parse_complex_array(value, false)?;
    if data.is_empty() {
        return Err(ValueError::InvalidArgument(
            "input array must not be empty".into(),
        ));
    }
    let sign = if inverse {
        if uppercase { 1.0 } else { -1.0 }
    } else if uppercase {
        -1.0
    } else {
        1.0
    };
    let count = data.len();
    let scaling = if uppercase {
        if inverse { 1.0 } else { 1.0 / count as f64 }
    } else {
        1.0 / (count as f64).sqrt()
    };
    match shape {
        Some((rows, cols)) => dft_2d(&mut data, rows, cols, sign)?,
        None => data = dft_1d(&data, sign)?,
    }
    for value in &mut data {
        *value = value.scale(scaling);
    }
    build_complex_array(shape, &data)
}

fn builtin_complex_fft(
    args: &[Value],
    uppercase: bool,
    inverse: bool,
) -> Result<Value, ValueError> {
    let name = match (uppercase, inverse) {
        (false, false) => "cfft",
        (false, true) => "icfft",
        (true, false) => "CFFT",
        (true, true) => "ICFFT",
    };
    let value = match args {
        [value] => value,
        _ => return Err(wrong_arity(name, "1", args.len())),
    };
    transform_complex_array(value, uppercase, inverse)
}

fn real_fft_forward(input: &[f64], uppercase: bool) -> Result<Value, ValueError> {
    let n = input.len();
    if n == 0 {
        return Err(ValueError::InvalidArgument(
            "input vector must not be empty".into(),
        ));
    }
    let data: Vec<C64> = input.iter().map(|&x| C64::new(x, 0.0)).collect();
    let sign = if uppercase { -1.0 } else { 1.0 };
    let scaling = if uppercase {
        1.0 / n as f64
    } else {
        1.0 / (n as f64).sqrt()
    };
    let full = dft_1d(&data, sign)?;
    let limit = if n.is_multiple_of(2) { n / 2 + 1 } else { n };
    let out: Vec<C64> = full[..limit]
        .iter()
        .map(|value| value.scale(scaling))
        .collect();
    build_complex_array(None, &out)
}

fn real_fft_inverse(input: &[C64], uppercase: bool) -> Result<Value, ValueError> {
    let len = input.len();
    if len == 0 {
        return Err(ValueError::InvalidArgument(
            "input vector must not be empty".into(),
        ));
    }
    let hermitian = len >= 3
        && !len.is_multiple_of(2)
        && (1..=len / 2).all(|k| {
            let a = input[k];
            let b = input[len - k].conj();
            (a.sub(b)).abs2() <= 1e-12 * (1.0 + a.abs2().max(b.abs2()))
        });
    let (spectrum, n) = if hermitian {
        (input.to_vec(), len)
    } else {
        if len < 2 {
            return Err(ValueError::InvalidArgument(
                "inverse transform input is too short".into(),
            ));
        }
        let n = 2 * (len - 1);
        let mut spectrum = vec![C64::zero(); n];
        spectrum[..len].copy_from_slice(input);
        for k in len..n {
            spectrum[k] = spectrum[n - k].conj();
        }
        (spectrum, n)
    };
    let sign = if uppercase { 1.0 } else { -1.0 };
    let scaling = if uppercase {
        1.0
    } else {
        1.0 / (n as f64).sqrt()
    };
    let transformed = dft_1d(&spectrum, sign)?;
    let out: Vec<f64> = transformed.iter().map(|value| value.re * scaling).collect();
    build_real_array(None, &out)
}

fn builtin_real_fft(args: &[Value], uppercase: bool) -> Result<Value, ValueError> {
    let name = if uppercase { "FFT" } else { "fft" };
    let value = match args {
        [value] => value,
        _ => return Err(wrong_arity(name, "1", args.len())),
    };
    let input = real_input_vector(value, "a real vector")?;
    real_fft_forward(&input, uppercase)
}

fn builtin_real_ifft(args: &[Value], uppercase: bool) -> Result<Value, ValueError> {
    let name = if uppercase { "IFFT" } else { "ifft" };
    let value = match args {
        [value] => value,
        _ => return Err(wrong_arity(name, "1", args.len())),
    };
    let (shape, data) = parse_complex_array(value, false)?;
    if shape.is_some() {
        return Err(ValueError::TypeMismatch {
            expected: "a vector",
            found: ValueKind::Matrix,
        });
    }
    real_fft_inverse(&data, uppercase)
}

fn builtin_fftshift(args: &[Value]) -> Result<Value, ValueError> {
    let value = match args {
        [value] => value,
        _ => return Err(wrong_arity("fftshift", "1", args.len())),
    };
    let (shape, data) = parse_complex_array(value, false)?;
    let shifted = match shape {
        None => {
            let len = data.len();
            let shift = len.saturating_sub(1) / 2;
            (0..len)
                .map(|i| data[roll_index(i, shift, len)])
                .collect::<Vec<_>>()
        }
        Some((rows, cols)) => {
            let row_shift = rows.saturating_sub(1) / 2;
            let col_shift = cols.saturating_sub(1) / 2;
            let mut out = vec![C64::zero(); rows * cols];
            for r in 0..rows {
                let source_row = roll_index(r, row_shift, rows);
                for c in 0..cols {
                    let source_col = roll_index(c, col_shift, cols);
                    out[r * cols + c] = data[source_row * cols + source_col];
                }
            }
            out
        }
    };
    build_complex_array(shape, &shifted)
}

// ---------------------------------------------------------------------------
// Window functions
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum WindowKind {
    Hamming,
    Hanning,
    Blackman,
    Triangular,
    Kaiser,
    Gaussian,
}

fn window_length(value: &Value) -> Result<usize, ValueError> {
    let n = real_integer(value)?;
    if n < 2 {
        return Err(ValueError::InvalidArgument("must be >= 2".into()));
    }
    if n > 8_000_000 {
        return Err(ValueError::InvalidArgument("matrix too big".into()));
    }
    Ok(n as usize)
}

fn bessel_i0(x: f64) -> f64 {
    let ax = x.abs();
    let mut term = 1.0;
    let mut sum = 1.0;
    let half_x = 0.5 * ax;
    for k in 1..=300 {
        let kf = k as f64;
        term *= (half_x * half_x) / (kf * kf);
        sum += term;
        if term <= 1e-16 * sum {
            break;
        }
    }
    sum
}

fn window_values(kind: WindowKind, n: usize, param: f64) -> Vec<f64> {
    let denom = (n - 1) as f64;
    let mut out = Vec::with_capacity(n);
    let i0_beta = if matches!(kind, WindowKind::Kaiser) {
        bessel_i0(param)
    } else {
        1.0
    };
    for k in 0..n {
        let t = k as f64 / denom;
        let value = match kind {
            WindowKind::Hamming => 0.54 - 0.46 * (2.0 * PI * t).cos(),
            WindowKind::Hanning => 0.5 - 0.5 * (2.0 * PI * t).cos(),
            WindowKind::Blackman => 0.42 - 0.5 * (2.0 * PI * t).cos() + 0.08 * (4.0 * PI * t).cos(),
            WindowKind::Triangular => {
                if k as f64 <= denom / 2.0 {
                    k as f64 * 2.0 / denom
                } else {
                    2.0 - k as f64 * 2.0 / denom
                }
            }
            WindowKind::Kaiser => {
                let r = 1.0 - 2.0 * k as f64 / denom;
                let arg = param * (1.0 - r * r).max(0.0).sqrt();
                bessel_i0(arg) / i0_beta
            }
            WindowKind::Gaussian => {
                let r = 1.0 - 2.0 * k as f64 / denom;
                (-0.5 * (param * r).powi(2)).exp()
            }
        };
        out.push(value);
    }
    out
}

fn builtin_window(args: &[Value], kind: WindowKind) -> Result<Value, ValueError> {
    let name = match kind {
        WindowKind::Hamming => "hamming",
        WindowKind::Hanning => "hanning",
        WindowKind::Blackman => "blackman",
        WindowKind::Triangular => "triangular",
        WindowKind::Kaiser => "kaiser",
        WindowKind::Gaussian => "gaussian",
    };
    let (n_arg, param) = match kind {
        WindowKind::Kaiser => {
            let (n, b) = match args {
                [n, b] => (n, b),
                _ => return Err(wrong_arity(name, "2", args.len())),
            };
            let beta = real_scalar(b, "a real number")?;
            if !(2.0..=20.0).contains(&beta) {
                return Err(ValueError::InvalidArgument(
                    "parameter must be between 2 and 20".into(),
                ));
            }
            (n, beta)
        }
        WindowKind::Gaussian => {
            let (n, a) = match args {
                [n, a] => (n, a),
                _ => return Err(wrong_arity(name, "2", args.len())),
            };
            let alpha = real_scalar(a, "a real number")?;
            if alpha < 0.0 {
                return Err(ValueError::InvalidArgument(
                    "parameter must be non-negative".into(),
                ));
            }
            (n, alpha)
        }
        _ => match args {
            [n] => (n, 0.0),
            _ => return Err(wrong_arity(name, "1", args.len())),
        },
    };
    let n = window_length(n_arg)?;
    let values = window_values(kind, n, param);
    build_real_array(None, &values)
}

// ---------------------------------------------------------------------------
// Convolution and deconvolution
// ---------------------------------------------------------------------------

fn builtin_convol(args: &[Value]) -> Result<Value, ValueError> {
    let (a_arg, b_arg) = match args {
        [a, b] => (a, b),
        _ => return Err(wrong_arity("convol", "2", args.len())),
    };
    let (a_shape, a) = parse_complex_array(a_arg, false)?;
    let (b_shape, b) = parse_complex_array(b_arg, false)?;
    match (a_shape, b_shape) {
        (None, None) => {
            if a.is_empty() || b.is_empty() {
                return Err(ValueError::InvalidArgument(
                    "convolution inputs must not be empty".into(),
                ));
            }
            let mut out = vec![C64::zero(); a.len() + b.len() - 1];
            for (i, &av) in a.iter().enumerate() {
                for (j, &bv) in b.iter().enumerate() {
                    out[i + j] = out[i + j].add(av.mul(bv));
                }
            }
            build_complex_array(None, &out)
        }
        (Some((ar, ac)), Some((br, bc))) => {
            let rows = ar + br - 1;
            let cols = ac + bc - 1;
            let mut out = vec![C64::zero(); rows * cols];
            for i in 0..ar {
                for j in 0..ac {
                    let av = a[i * ac + j];
                    for k in 0..br {
                        for l in 0..bc {
                            let idx = (i + k) * cols + (j + l);
                            out[idx] = out[idx].add(av.mul(b[k * bc + l]));
                        }
                    }
                }
            }
            build_complex_array(Some((rows, cols)), &out)
        }
        _ => Err(ValueError::TypeMismatch {
            expected: "two vectors or two matrices",
            found: ValueKind::Matrix,
        }),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    Convolution,
    Correlation,
}

/// What lies outside the array a kernel is moved over.
#[derive(Clone, Copy, PartialEq)]
enum Boundary {
    Zero,
    Periodic,
    Reflected,
    Edge,
}

impl Boundary {
    fn from_value(value: Option<&Value>) -> Result<Self, ValueError> {
        match value.map_or(Ok(0), real_integer)? {
            0 => Ok(Self::Zero),
            1 => Ok(Self::Periodic),
            2 => Ok(Self::Reflected),
            3 => Ok(Self::Edge),
            _ => Err(ValueError::InvalidArgument(
                "valid values are 0, 1, 2, or 3".into(),
            )),
        }
    }

    /// The position in an array of `len` elements that stands for `index`.
    fn position(self, index: i64, len: usize) -> Option<usize> {
        let last = len as i64 - 1;
        let position = match self {
            Self::Zero if !(0..=last).contains(&index) => return None,
            Self::Zero => index,
            Self::Periodic => index.rem_euclid(last + 1),
            Self::Reflected => {
                let place = index.rem_euclid(2 * (last + 1));
                place.min(2 * last + 1 - place)
            }
            Self::Edge => index.clamp(0, last),
        };
        usize::try_from(position).ok()
    }
}

/// A vector or matrix as rows, columns and elements.
fn parse_table(value: &Value) -> Result<(usize, usize, Vec<C64>), ValueError> {
    let (shape, data) = parse_complex_array(value, false)?;
    if data.is_empty() {
        return Err(ValueError::InvalidArgument(
            "input array must not be empty".into(),
        ));
    }
    let (rows, cols) = shape.unwrap_or((data.len(), 1));
    Ok((rows, cols, data))
}

/// The one-based element of the kernel that starts on the first element of
/// the signal, as row and column.
fn initial_overlap(
    value: Option<&Value>,
    rows: usize,
    cols: usize,
    signal_cols: usize,
) -> Result<(usize, usize), ValueError> {
    let (row, col) = match value {
        None if cols == 1 => (1, 1),
        None => ((rows - rows / 2) as i64, (cols - cols / 2) as i64),
        Some(Value::Vector(items)) if items.len() == 2 => {
            (real_integer(&items[0])?, real_integer(&items[1])?)
        }
        Some(value) => {
            let overlap = real_integer(value)?;
            (overlap, if signal_cols == 1 { 1 } else { overlap })
        }
    };
    let within = |overlap: i64, len: usize| {
        usize::try_from(overlap)
            .ok()
            .filter(|overlap| (1..=len).contains(overlap))
            .ok_or_else(|| {
                ValueError::InvalidArgument(
                    "initial overlap must be less than the kernel dimensions".into(),
                )
            })
    };
    Ok((within(row, rows)?, within(col, cols)?))
}

/// `convolve` and `crosscorr`: a kernel moved over a signal or an image.
fn builtin_filter(args: &[Value], filter: Filter) -> Result<Value, ValueError> {
    let name = match filter {
        Filter::Convolution => "convolve",
        Filter::Correlation => "crosscorr",
    };
    if !(2..=4).contains(&args.len()) {
        return Err(wrong_arity(name, "2, 3 or 4", args.len()));
    }
    let (rows, cols, signal) = parse_table(&args[0])?;
    let (kernel_rows, kernel_cols, kernel) = parse_table(&args[1])?;
    let boundary = Boundary::from_value(args.get(2))?;
    let (row_overlap, col_overlap) = initial_overlap(args.get(3), kernel_rows, kernel_cols, cols)?;

    if boundary == Boundary::Zero && cols == 1 && kernel_cols == 1 {
        let mut out = full_filter(&signal, &kernel, filter);
        out.rotate_right(row_overlap - 1);
        return build_complex_array(None, &out);
    }

    let shift = |overlap: usize, len: usize| match filter {
        Filter::Convolution => overlap as i64 - 1,
        Filter::Correlation => overlap as i64 - len as i64,
    };
    let (row_shift, col_shift) = (
        shift(row_overlap, kernel_rows),
        shift(col_overlap, kernel_cols),
    );
    // The rows and columns of the signal under each element of the kernel.
    let under = |at: usize, shift: i64, step: usize, len: usize| {
        let step = step as i64;
        let index = at as i64 + shift;
        let index = if filter == Filter::Convolution {
            index - step
        } else {
            index + step
        };
        boundary.position(index, len)
    };
    let mut out = Vec::with_capacity(signal.len());
    for row in 0..rows {
        for col in 0..cols {
            let mut sum = C64::zero();
            for kernel_row in 0..kernel_rows {
                let Some(from_row) = under(row, row_shift, kernel_row, rows) else {
                    continue;
                };
                for kernel_col in 0..kernel_cols {
                    if let Some(from_col) = under(col, col_shift, kernel_col, cols) {
                        let weight = kernel[kernel_row * kernel_cols + kernel_col];
                        sum = sum.add(weight.mul(signal[from_row * cols + from_col]));
                    }
                }
            }
            out.push(sum);
        }
    }
    let shape = (cols != 1).then_some((rows, cols));
    build_complex_array(shape, &out)
}

/// Every position at which the kernel touches the signal. A correlation
/// starts with the kernel on the first element; the positions before it follow
/// at the end.
fn full_filter(signal: &[C64], kernel: &[C64], filter: Filter) -> Vec<C64> {
    let len = signal.len() + kernel.len() - 1;
    let mut out = vec![C64::zero(); len];
    for (i, &value) in signal.iter().enumerate() {
        for (k, &weight) in kernel.iter().enumerate() {
            let at = match filter {
                Filter::Convolution => i + k,
                Filter::Correlation if i >= k => i - k,
                Filter::Correlation => len + i - k,
            };
            out[at] = out[at].add(value.mul(weight));
        }
    }
    out
}

/// Undoes `convolve` by dividing the Fourier transforms.
fn builtin_deconvolve(args: &[Value]) -> Result<Value, ValueError> {
    let [result, kernel] = args else {
        return Err(wrong_arity("deconvolve", "2", args.len()));
    };
    let (result_rows, result_cols, result) = parse_table(result)?;
    let (kernel_rows, kernel_cols, kernel) = parse_table(kernel)?;
    if result_cols != 1 || kernel_cols != 1 {
        return Err(ValueError::TypeMismatch {
            expected: "a vector",
            found: ValueKind::Matrix,
        });
    }
    if result_rows < kernel_rows {
        return Err(ValueError::InvalidArgument(
            "deconvolution input vector is too short".into(),
        ));
    }
    let real = result.iter().chain(&kernel).all(|value| value.im == 0.0);
    let len = result_rows + kernel_rows;
    let transform = |mut data: Vec<C64>| {
        data.resize(len, C64::zero());
        dft_1d(&data, -1.0)
    };
    let mut quotient = transform(result)?;
    for (value, divisor) in quotient.iter_mut().zip(transform(kernel)?) {
        let size = divisor.abs2();
        if size > 0.0 {
            *value = value.mul(divisor.conj()).scale(1.0 / size);
        }
    }
    let mut out = dft_1d(&quotient, 1.0)?;
    out.truncate(result_rows - kernel_rows + 1);
    for value in &mut out {
        *value = value.scale(1.0 / len as f64);
        if real {
            value.im = 0.0;
        }
    }
    build_complex_array(None, &out)
}

fn builtin_deconvol(args: &[Value]) -> Result<Value, ValueError> {
    let (vz_arg, vx_arg) = match args {
        [vz, vx] => (vz, vx),
        _ => return Err(wrong_arity("deconvol", "2", args.len())),
    };
    let (z_shape, z) = parse_complex_array(vz_arg, false)?;
    let (x_shape, x) = parse_complex_array(vx_arg, false)?;
    if z_shape.is_some() || x_shape.is_some() {
        return Err(ValueError::TypeMismatch {
            expected: "a vector",
            found: ValueKind::Matrix,
        });
    }
    let n = z.len();
    let m = x.len();
    if m == 0 || n < m {
        return Err(ValueError::InvalidArgument(
            "deconvolution input vector is too short".into(),
        ));
    }
    let p = n - m + 1;
    let all_real = z.iter().all(|v| v.im == 0.0) && x.iter().all(|v| v.im == 0.0);
    if all_real {
        let mut matrix = vec![vec![0.0; p]; n];
        for row in 0..n {
            for col in 0..p {
                if row >= col && row - col < m {
                    matrix[row][col] = x[row - col].re;
                }
            }
        }
        let rhs: Vec<f64> = z.iter().map(|v| v.re).collect();
        let coeffs = least_squares(&matrix, &rhs)?;
        let values: Vec<C64> = coeffs.into_iter().map(|v| C64::new(v, 0.0)).collect();
        build_complex_array(None, &values)
    } else {
        let mut matrix = vec![vec![0.0; 2 * p]; 2 * n];
        for row in 0..n {
            for col in 0..p {
                if row >= col && row - col < m {
                    let h = x[row - col];
                    matrix[row][col] = h.re;
                    matrix[row][p + col] = -h.im;
                    matrix[n + row][col] = h.im;
                    matrix[n + row][p + col] = h.re;
                }
            }
        }
        let mut rhs = vec![0.0; 2 * n];
        for row in 0..n {
            rhs[row] = z[row].re;
            rhs[n + row] = z[row].im;
        }
        let coeffs = least_squares(&matrix, &rhs)?;
        let mut values = Vec::with_capacity(p);
        for col in 0..p {
            values.push(C64::new(coeffs[col], coeffs[p + col]));
        }
        build_complex_array(None, &values)
    }
}

// ---------------------------------------------------------------------------
// Smoothing, detrending, Hilbert transform
// ---------------------------------------------------------------------------

fn builtin_movavg(args: &[Value]) -> Result<Value, ValueError> {
    let (v_arg, n_arg) = match args {
        [v, n] => (v, n),
        _ => return Err(wrong_arity("movavg", "2", args.len())),
    };
    let n = real_integer(n_arg)?;
    if n <= 0 {
        return Err(ValueError::InvalidArgument(
            "window width must be positive".into(),
        ));
    }
    let n = n as usize;
    let (shape, data) = parse_complex_array(v_arg, false)?;
    let moving = |column: &[C64]| -> Vec<C64> {
        let mut out = Vec::with_capacity(column.len());
        for t in 0..column.len() {
            let start = (t + 1).saturating_sub(n);
            let mut sum = C64::zero();
            for value in &column[start..=t] {
                sum = sum.add(*value);
            }
            let count = (t + 1 - start) as f64;
            out.push(sum.scale(1.0 / count));
        }
        out
    };
    match shape {
        None => {
            let out = moving(&data);
            build_complex_array(None, &out)
        }
        Some((rows, cols)) => {
            let mut out = vec![C64::zero(); rows * cols];
            for c in 0..cols {
                let mut column = Vec::with_capacity(rows);
                for r in 0..rows {
                    column.push(data[r * cols + c]);
                }
                let smoothed = moving(&column);
                for r in 0..rows {
                    out[r * cols + c] = smoothed[r];
                }
            }
            build_complex_array(Some((rows, cols)), &out)
        }
    }
}

fn detrend_vector(values: &[C64]) -> Result<Vec<C64>, ValueError> {
    let n = values.len();
    if n < 3 {
        return Err(ValueError::InvalidArgument(
            "array length must be at least 3".into(),
        ));
    }
    let idx: Vec<f64> = (0..n).map(|i| i as f64).collect();
    let re: Vec<f64> = values.iter().map(|v| v.re).collect();
    let im: Vec<f64> = values.iter().map(|v| v.im).collect();
    let (a_re, b_re) = super::fitting::linear_fit(&idx, &re)?;
    let (a_im, b_im) = super::fitting::linear_fit(&idx, &im)?;
    let mut out = Vec::with_capacity(n);
    for (i, value) in values.iter().enumerate() {
        let t = i as f64;
        let mut z = *value;
        z.re -= a_re + b_re * t;
        z.im -= a_im + b_im * t;
        out.push(z);
    }
    Ok(out)
}

fn builtin_detrend(args: &[Value]) -> Result<Value, ValueError> {
    let value = match args {
        [value] => value,
        _ => return Err(wrong_arity("detrend", "1", args.len())),
    };
    let (shape, data) = parse_complex_array(value, false)?;
    match shape {
        None => {
            let out = detrend_vector(&data)?;
            build_complex_array(None, &out)
        }
        Some((rows, cols)) => {
            let mut out = vec![C64::zero(); rows * cols];
            for c in 0..cols {
                let mut column = Vec::with_capacity(rows);
                for r in 0..rows {
                    column.push(data[r * cols + c]);
                }
                let detrended = detrend_vector(&column)?;
                for r in 0..rows {
                    out[r * cols + c] = detrended[r];
                }
            }
            build_complex_array(Some((rows, cols)), &out)
        }
    }
}

fn hilbert_vector(values: &[f64]) -> Result<Vec<f64>, ValueError> {
    let n = values.len();
    if n == 0 {
        return Err(ValueError::InvalidArgument(
            "vector must not be empty".into(),
        ));
    }
    let data: Vec<C64> = values.iter().map(|&x| C64::new(x, 0.0)).collect();
    let mut spectrum = dft_1d(&data, -1.0)?;
    for (k, value) in spectrum.iter_mut().enumerate() {
        let filter = if k == 0 || (n.is_multiple_of(2) && k == n / 2) {
            C64::zero()
        } else if k < n / 2 || (!n.is_multiple_of(2) && k <= n / 2) {
            C64::new(0.0, -1.0)
        } else {
            C64::new(0.0, 1.0)
        };
        *value = value.mul(filter);
    }
    let time = dft_1d(&spectrum, 1.0)?;
    let scale = 1.0 / n as f64;
    let mut out = Vec::with_capacity(n);
    for value in time {
        let re = value.re * scale;
        if !re.is_finite() {
            return Err(ValueError::NonFiniteResult);
        }
        out.push(re);
    }
    Ok(out)
}

fn builtin_hilbert(args: &[Value]) -> Result<Value, ValueError> {
    let value = match args {
        [value] => value,
        _ => return Err(wrong_arity("hilbert", "1", args.len())),
    };
    let real_input = |item: &Value| -> Result<f64, ValueError> {
        match item {
            Value::Number(Number::Real(x)) => Ok(*x),
            Value::Number(Number::Complex(_)) => Err(ValueError::TypeMismatch {
                expected: "a real matrix",
                found: ValueKind::Number,
            }),
            Value::Quantity(_) => Err(ValueError::DimensionMismatch),
            other => Err(ValueError::TypeMismatch {
                expected: "a real number",
                found: other.kind(),
            }),
        }
    };
    match value {
        Value::Vector(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(real_input(item)?);
            }
            let transformed = hilbert_vector(&values)?;
            build_real_array(None, &transformed)
        }
        Value::Matrix(matrix) => {
            let mut out = vec![0.0; matrix.rows * matrix.cols];
            for c in 0..matrix.cols {
                let mut column = Vec::with_capacity(matrix.rows);
                for r in 0..matrix.rows {
                    column.push(real_input(&matrix.data[r * matrix.cols + c])?);
                }
                let transformed = hilbert_vector(&column)?;
                for r in 0..matrix.rows {
                    out[r * matrix.cols + c] = transformed[r];
                }
            }
            build_real_array(Some((matrix.rows, matrix.cols)), &out)
        }
        other => Err(ValueError::TypeMismatch {
            expected: "a real matrix",
            found: other.kind(),
        }),
    }
}

// ---------------------------------------------------------------------------
// Spectral analysis (Welch averaged periodogram)
// ---------------------------------------------------------------------------

fn parse_win_type(args: &[Value], index: usize) -> Result<usize, ValueError> {
    match args.get(index) {
        None => Ok(1),
        Some(value) => {
            let w = real_integer(value)?;
            if !(0..=7).contains(&w) {
                return Err(ValueError::InvalidArgument("Unknown window type".into()));
            }
            Ok(w as usize)
        }
    }
}

/// Window of `n` samples by its number: 1 rectangular, 2 tapered
/// rectangular, 3 triangular, 4 Hanning, 5 Hamming, 6 Blackman, 7 Nuttall.
fn spectral_window(wintype: usize, n: usize) -> Vec<f64> {
    match wintype {
        0 | 1 => vec![1.0; n],
        2 => {
            let mut out = vec![1.0; n];
            let h = n.saturating_sub(2) / 10;
            for i in 0..=h {
                let value = 0.5 * (1.0 - (PI * i as f64 / (h + 1) as f64).cos());
                out[i] = value;
                if n > 0 && i < n {
                    out[n - 1 - i] = value;
                }
            }
            out
        }
        3 => window_values(WindowKind::Triangular, n, 0.0),
        4 => window_values(WindowKind::Hanning, n, 0.0),
        5 => window_values(WindowKind::Hamming, n, 0.0),
        6 => window_values(WindowKind::Blackman, n, 0.0),
        7 => {
            let last = n.saturating_sub(1);
            let value = |k: usize| {
                if k == 0 || k == last {
                    return 0.0;
                }
                let t = k as f64 / last as f64;
                0.363_581_9 - 0.489_177_5 * (2.0 * PI * t).cos()
                    + 0.136_599_5 * (4.0 * PI * t).cos()
                    - 0.010_641_1 * (6.0 * PI * t).cos()
            };
            (0..n).map(value).collect()
        }
        _ => vec![1.0; n],
    }
}

struct WelchConfig {
    segments: usize,
    segment_start: Vec<usize>,
    segment_len: usize,
    window: Vec<f64>,
}

fn welch_config(
    signal_len: usize,
    args: &[Value],
    n_index: usize,
    r_index: usize,
    w_index: usize,
) -> Result<WelchConfig, ValueError> {
    let n = real_integer(
        args.get(n_index)
            .ok_or_else(|| ValueError::InvalidArgument("missing subdivision count".into()))?,
    )?;
    if n < 1 || n as usize >= signal_len {
        return Err(ValueError::InvalidArgument(
            "number of intervals must be < length of array".into(),
        ));
    }
    let n = n as usize;
    let r = real_scalar(
        args.get(r_index)
            .ok_or_else(|| ValueError::InvalidArgument("missing overlap fraction".into()))?,
        "a real number",
    )?;
    if !(0.0..1.0).contains(&r) {
        return Err(ValueError::InvalidArgument(
            "overlap fraction must satisfy 0 <= r < 1".into(),
        ));
    }
    let wintype = parse_win_type(args, w_index)?;
    let mut best_l = 0usize;
    for l in 1..=signal_len {
        let overlap = (l as f64 * r).floor() as usize;
        let span = (l - overlap) * n + overlap;
        if span < signal_len {
            best_l = l;
        } else {
            break;
        }
    }
    if best_l == 0 {
        return Err(ValueError::InvalidArgument(
            "signal is too short for the requested subdivisions".into(),
        ));
    }
    let overlap = (best_l as f64 * r).floor() as usize;
    let step = best_l - overlap;
    if step == 0 {
        return Err(ValueError::InvalidArgument(
            "invalid overlap fraction".into(),
        ));
    }
    let segment_start: Vec<usize> = (0..n).map(|i| i * step).collect();
    let window = spectral_window(wintype, best_l);
    if window.iter().all(|weight| *weight == 0.0) {
        return Err(ValueError::InvalidArgument("window has zero energy".into()));
    }
    Ok(WelchConfig {
        segments: n,
        segment_start,
        segment_len: best_l,
        window,
    })
}

fn windowed_dft(signal: &[C64], start: usize, window: &[f64]) -> Result<Vec<C64>, ValueError> {
    let mut segment = Vec::with_capacity(window.len());
    for (j, &w) in window.iter().enumerate() {
        segment.push(signal[start + j].scale(w));
    }
    dft_1d(&segment, -1.0)
}

fn builtin_pspectrum(args: &[Value]) -> Result<Value, ValueError> {
    if !(args.len() == 3 || args.len() == 4) {
        return Err(wrong_arity("pspectrum", "3 or 4", args.len()));
    }
    let (_, signal) = parse_complex_array(&args[0], false)?;
    let cfg = welch_config(signal.len(), args, 1, 2, 3)?;
    let len = cfg.segment_len;
    let mut power = vec![0.0_f64; len];
    for start in &cfg.segment_start {
        let transformed = windowed_dft(&signal, *start, &cfg.window)?;
        for (k, value) in transformed.iter().enumerate() {
            power[k] += value.abs2() / len as f64;
        }
    }
    let scale = 1.0 / cfg.segments as f64;
    let values: Vec<f64> = power.into_iter().map(|p| p * scale).collect();
    build_real_array(None, &values)
}

fn two_signal_spectra(args: &[Value], name: &str) -> Result<SpectralTriple, ValueError> {
    if !(args.len() == 4 || args.len() == 5) {
        return Err(wrong_arity(name, "4 or 5", args.len()));
    }
    let (_, x) = parse_complex_array(&args[0], false)?;
    let (_, y) = parse_complex_array(&args[1], false)?;
    if x.len() != y.len() {
        return Err(ValueError::InvalidArgument(
            "signal vectors must have the same length".into(),
        ));
    }
    let cfg = welch_config(x.len(), args, 2, 3, 4)?;
    let len = cfg.segment_len;
    let mut pxx = vec![0.0_f64; len];
    let mut pyy = vec![0.0_f64; len];
    let mut cross = vec![C64::zero(); len];
    for start in &cfg.segment_start {
        let fx = windowed_dft(&x, *start, &cfg.window)?;
        let fy = windowed_dft(&y, *start, &cfg.window)?;
        for k in 0..len {
            pxx[k] += fx[k].abs2() / len as f64;
            pyy[k] += fy[k].abs2() / len as f64;
            cross[k] = cross[k].add(fx[k].conj().mul(fy[k]).scale(1.0 / len as f64));
        }
    }
    let scale = 1.0 / cfg.segments as f64;
    for k in 0..len {
        pxx[k] *= scale;
        pyy[k] *= scale;
        cross[k] = cross[k].scale(scale);
    }
    Ok((pxx, pyy, cross))
}

fn builtin_coherence(args: &[Value]) -> Result<Value, ValueError> {
    let (pxx, pyy, cross) = two_signal_spectra(args, "coherence")?;
    let mut out = Vec::with_capacity(pxx.len());
    for k in 0..pxx.len() {
        let denom = pxx[k] * pyy[k];
        let value = if denom > 0.0 {
            (cross[k].abs2() / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(value);
    }
    build_real_array(None, &out)
}

fn builtin_snr(args: &[Value]) -> Result<Value, ValueError> {
    let (pxx, pyy, cross) = two_signal_spectra(args, "snr")?;
    let mut out = Vec::with_capacity(pxx.len());
    for k in 0..pxx.len() {
        let denom = pxx[k] * pyy[k];
        let coherence = if denom > 0.0 {
            (cross[k].abs2() / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let remaining = 1.0 - coherence;
        let value = if remaining <= 1e-15 {
            1e15
        } else {
            coherence / remaining
        };
        out.push(value);
    }
    build_real_array(None, &out)
}

fn builtin_cspectrum(args: &[Value]) -> Result<Value, ValueError> {
    let (_, _, cross) = two_signal_spectra(args, "cspectrum")?;
    build_complex_array(None, &cross)
}
