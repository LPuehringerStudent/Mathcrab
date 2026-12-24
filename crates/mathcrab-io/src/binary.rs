//! Binary number files (`READBIN`, `WRITEBIN`) and WAV sound files.

use std::path::Path;

use crate::error::IoError;
use crate::matrix::{CellValue, MAX_MATRIX_CELLS, Matrix};
use crate::policy::IoPolicy;

/// How one number is stored in a binary file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryType {
    /// Unsigned 8-bit integer.
    Byte,
    /// Unsigned 16-bit integer.
    Uint16,
    /// Unsigned 32-bit integer.
    Uint32,
    /// Signed 16-bit integer.
    Int16,
    /// Signed 32-bit integer.
    Int32,
    /// 32-bit floating-point number.
    Float,
    /// 64-bit floating-point number.
    Double,
}

impl BinaryType {
    /// The type with a worksheet name such as `"uint16"`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "byte" => Self::Byte,
            "uint16" => Self::Uint16,
            "uint32" => Self::Uint32,
            "int16" => Self::Int16,
            "int32" => Self::Int32,
            "float" => Self::Float,
            "double" => Self::Double,
            _ => return None,
        })
    }

    /// Bytes one number takes.
    #[must_use]
    pub fn size(self) -> usize {
        match self {
            Self::Byte => 1,
            Self::Uint16 | Self::Int16 => 2,
            Self::Uint32 | Self::Int32 | Self::Float => 4,
            Self::Double => 8,
        }
    }

    fn decode(self, bytes: &[u8], big_endian: bool) -> f64 {
        let mut raw = [0; 8];
        for (index, slot) in raw[..bytes.len()].iter_mut().enumerate() {
            *slot = bytes[if big_endian {
                bytes.len() - 1 - index
            } else {
                index
            }];
        }
        let [a, b, c, d, ..] = raw;
        match self {
            Self::Byte => f64::from(a),
            Self::Uint16 => f64::from(u16::from_le_bytes([a, b])),
            Self::Int16 => f64::from(i16::from_le_bytes([a, b])),
            Self::Uint32 => f64::from(u32::from_le_bytes([a, b, c, d])),
            Self::Int32 => f64::from(i32::from_le_bytes([a, b, c, d])),
            Self::Float => f64::from(f32::from_le_bytes([a, b, c, d])),
            Self::Double => f64::from_le_bytes(raw),
        }
    }

    /// Integers are rounded, and stop at the ends of their range.
    fn encode(self, value: f64, big_endian: bool, out: &mut Vec<u8>) {
        let rounded = value.round();
        let start = out.len();
        // Casts to integers saturate.
        match self {
            Self::Byte => out.push(rounded as u8),
            Self::Uint16 => out.extend((rounded as u16).to_le_bytes()),
            Self::Int16 => out.extend((rounded as i16).to_le_bytes()),
            Self::Uint32 => out.extend((rounded as u32).to_le_bytes()),
            Self::Int32 => out.extend((rounded as i32).to_le_bytes()),
            Self::Float => out.extend((value as f32).to_le_bytes()),
            Self::Double => out.extend(value.to_le_bytes()),
        }
        if big_endian {
            out[start..].reverse();
        }
    }
}

/// Which part of a binary file is read, and as what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BinaryReadOptions {
    /// Type of the numbers.
    pub number: BinaryType,
    /// Whether the most significant byte comes first.
    pub big_endian: bool,
    /// Columns of the result, at least 1.
    pub cols: usize,
    /// Bytes before the first number.
    pub skip: usize,
    /// Most rows to read, or `None` for all of them.
    pub max_rows: Option<usize>,
}

fn number_matrix(cols: usize, values: &[f64]) -> Result<Matrix, IoError> {
    if values.iter().any(|value| !value.is_finite()) {
        return Err(IoError::invalid("the file holds a value that is no number"));
    }
    let row = |row: &[f64]| row.iter().copied().map(CellValue::Number).collect();
    Matrix::from_rows(values.chunks_exact(cols).map(row).collect())
}

/// Read numbers of one type (`READBIN`), row by row. A last row that isn't
/// complete is left out.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, a file without one whole row,
/// or numbers that aren't finite.
pub fn read_binary(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    options: &BinaryReadOptions,
) -> Result<Matrix, IoError> {
    let bytes = policy.read_bytes(path)?;
    let bytes = bytes.get(options.skip..).unwrap_or_default();
    let size = options.number.size();
    let cols = options.cols.max(1);
    let available = bytes.len() / size / cols;
    let rows = options
        .max_rows
        .map_or(available, |most| most.min(available));
    if rows == 0 {
        return Err(IoError::invalid("the file has no complete row"));
    }
    if rows * cols > MAX_MATRIX_CELLS {
        return Err(IoError::invalid("the file has too many numbers"));
    }
    let numbers = bytes.chunks_exact(size).take(rows * cols);
    let values = numbers.map(|bytes| options.number.decode(bytes, options.big_endian));
    number_matrix(cols, &values.collect::<Vec<_>>())
}

fn numbers(matrix: &Matrix) -> Result<Vec<f64>, IoError> {
    let mut values = Vec::with_capacity(matrix.rows() * matrix.cols());
    for row in 0..matrix.rows() {
        for col in 0..matrix.cols() {
            let value = matrix.get(row, col).and_then(CellValue::as_number);
            values.push(value.ok_or_else(|| IoError::invalid("every element must be a number"))?);
        }
    }
    Ok(values)
}

/// Write numbers of one type (`WRITEBIN`), row by row.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations or elements that aren't numbers.
pub fn write_binary(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    matrix: &Matrix,
    number: BinaryType,
    big_endian: bool,
) -> Result<(), IoError> {
    let values = numbers(matrix)?;
    let mut bytes = Vec::with_capacity(values.len() * number.size());
    for value in values {
        number.encode(value, big_endian, &mut bytes);
    }
    policy.write_bytes(path, &bytes)
}

/// Properties of a WAV file (`GETWAVINFO`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavInfo {
    /// Number of channels.
    pub channels: u16,
    /// Samples per second in each channel.
    pub sample_rate: u32,
    /// Bits of one sample.
    pub bits: u16,
    /// Average bytes per second.
    pub bytes_per_second: u32,
}

/// The properties and the samples of a WAV file.
fn parse_wav(bytes: &[u8]) -> Result<(WavInfo, &[u8]), IoError> {
    let u16_at = |bytes: &[u8], at: usize| {
        let pair = bytes.get(at..at + 2)?;
        Some(u16::from_le_bytes([pair[0], pair[1]]))
    };
    let u32_at = |bytes: &[u8], at: usize| {
        let four = bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes([four[0], four[1], four[2], four[3]]))
    };
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(IoError::invalid("not a WAV file"));
    }
    let mut info = None;
    let mut rest = &bytes[12..];
    while let Some(size) = u32_at(rest, 4) {
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        let body = &rest[8..];
        // Recorders that were cut off leave a size beyond the end.
        let body = &body[..size.min(body.len())];
        match &rest[..4] {
            b"fmt " => {
                let part = |at| u16_at(body, at);
                let format = part(0);
                // Extensible files name the real format further on.
                let format = if format == Some(0xfffe) {
                    part(24)
                } else {
                    format
                };
                if format != Some(1) {
                    return Err(IoError::invalid("only uncompressed WAV files can be read"));
                }
                info = part(2)
                    .zip(u32_at(body, 4))
                    .zip(part(14).zip(u32_at(body, 8)));
            }
            b"data" => {
                let Some(((channels, sample_rate), (bits, bytes_per_second))) = info else {
                    break;
                };
                if channels == 0 {
                    break;
                }
                let info = WavInfo {
                    channels,
                    sample_rate,
                    bits,
                    bytes_per_second,
                };
                return Ok((info, body));
            }
            _ => {}
        }
        // Parts start at even positions.
        rest = rest.get(8 + size + size % 2..).unwrap_or_default();
    }
    Err(IoError::invalid("the WAV file is damaged"))
}

/// Read the properties of a WAV file (`GETWAVINFO`).
///
/// # Errors
///
/// Returns [`IoError`] for policy violations or files that aren't
/// uncompressed WAV files.
pub fn read_wav_info(policy: &IoPolicy, path: impl AsRef<Path>) -> Result<WavInfo, IoError> {
    let bytes = policy.read_bytes(path)?;
    parse_wav(&bytes).map(|(info, _)| info)
}

/// Read a WAV file (`READWAV`), one channel per column. Samples of 8 bits lie
/// between 0 and 255, wider ones are signed.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, files that aren't uncompressed
/// WAV files of 8, 16, 24 or 32 bits, or too many samples.
pub fn read_wav(policy: &IoPolicy, path: impl AsRef<Path>) -> Result<Matrix, IoError> {
    let bytes = policy.read_bytes(path)?;
    let (info, samples) = parse_wav(&bytes)?;
    let size = usize::from(info.bits / 8);
    if !matches!(info.bits, 8 | 16 | 24 | 32) {
        return Err(IoError::invalid(format!(
            "WAV files of {} bits can't be read",
            info.bits
        )));
    }
    let cols = usize::from(info.channels);
    let rows = samples.len() / size / cols;
    if rows == 0 {
        return Err(IoError::invalid("the WAV file has no samples"));
    }
    if rows * cols > MAX_MATRIX_CELLS {
        return Err(IoError::invalid("the WAV file has too many samples"));
    }
    let samples = samples.chunks_exact(size).take(rows * cols);
    let values = samples.map(|sample| match *sample {
        [a] => f64::from(a),
        [a, b] => f64::from(i16::from_le_bytes([a, b])),
        [a, b, c] => f64::from(i32::from_le_bytes([0, a, b, c]) >> 8),
        [a, b, c, d] => f64::from(i32::from_le_bytes([a, b, c, d])),
        _ => 0.0,
    });
    number_matrix(cols, &values.collect::<Vec<_>>())
}

/// Write a WAV file of up to 16 bits (`WRITEWAV`), one channel per column.
/// Samples of up to 8 bits lie between 0 and 255, wider ones are signed.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, unsupported properties, or
/// samples that don't fit.
pub fn write_wav(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    matrix: &Matrix,
    sample_rate: u32,
    bits: u16,
) -> Result<(), IoError> {
    if !(1..=16).contains(&bits) {
        return Err(IoError::invalid("the resolution must be 1 to 16 bits"));
    }
    let size: u16 = if bits <= 8 { 1 } else { 2 };
    let range = if size == 1 {
        0.0..=255.0
    } else {
        -32768.0..=32767.0
    };
    let values = numbers(matrix)?;
    if let Some(value) = values.iter().find(|value| !range.contains(&value.trunc())) {
        return Err(IoError::invalid(format!(
            "the sample {value} is not between {} and {}",
            range.start(),
            range.end()
        )));
    }
    let channels = u16::try_from(matrix.cols())
        .ok()
        .filter(|&channels| channels > 0)
        .ok_or_else(|| IoError::invalid("a WAV file has 1 to 65535 channels"))?;
    let too_large = || IoError::invalid("the WAV file would be too large");
    let block = channels.checked_mul(size).ok_or_else(too_large)?;
    let rate = sample_rate
        .checked_mul(u32::from(block))
        .ok_or_else(too_large)?;
    let length = u32::try_from(values.len() * usize::from(size))
        .ok()
        .filter(|&length| length < u32::MAX - 64)
        .ok_or_else(too_large)?;

    let mut bytes = Vec::with_capacity(44 + values.len() * usize::from(size));
    bytes.extend(b"RIFF");
    bytes.extend((36 + length + length % 2).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(channels.to_le_bytes());
    bytes.extend(sample_rate.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend(block.to_le_bytes());
    bytes.extend(bits.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(length.to_le_bytes());
    for value in values {
        if size == 1 {
            bytes.push(value as u8);
        } else {
            bytes.extend((value as i16).to_le_bytes());
        }
    }
    if length % 2 == 1 {
        bytes.push(0);
    }
    policy.write_bytes(path, &bytes)
}
