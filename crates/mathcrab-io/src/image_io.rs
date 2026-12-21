//! Image matrix I/O (`READ_IMAGE`, `READRGB`, `WRITERGB`) with bounded decoding.

use std::io::Cursor;
use std::path::Path;

use image::{GrayImage as DecodedGray, ImageFormat, ImageReader, Limits, RgbImage as DecodedRgb};

use crate::error::IoError;
use crate::matrix::{CellValue, Matrix};
use crate::policy::IoPolicy;

/// Maximum accepted image width or height in pixels.
pub const MAX_IMAGE_DIMENSION: u32 = 4096;
/// Maximum accepted total pixel count (2,000,000, keeping RGB reads comfortably
/// inside the matrix cell cap of 4,000,000).
pub const MAX_IMAGE_PIXELS: u32 = 2_000_000;

/// Grayscale image with row-major 8-bit samples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrayImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Row-major grayscale samples, `width * height` entries.
    pub pixels: Vec<u8>,
}

impl GrayImage {
    /// Construct and validate a grayscale image.
    ///
    /// # Errors
    ///
    /// Returns [`IoError::InvalidData`] for zero/oversized dimensions or a
    /// pixel buffer whose length does not equal `width * height`.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, IoError> {
        validate_dimensions(width, height)?;
        let expected = usize::try_from(u64::from(width) * u64::from(height))
            .map_err(|_| IoError::invalid("image pixel count overflows usize"))?;
        if pixels.len() != expected {
            return Err(IoError::invalid(format!(
                "grayscale pixel buffer has {} bytes, expected {expected}",
                pixels.len()
            )));
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Convert the grayscale image into a numeric [`Matrix`] of `0..=255` values.
    ///
    /// # Errors
    ///
    /// Returns [`IoError`] if matrix dimensions exceed matrix limits.
    pub fn to_matrix(&self) -> Result<Matrix, IoError> {
        validate_dimensions(self.width, self.height)?;
        let expected = usize::try_from(u64::from(self.width) * u64::from(self.height))
            .map_err(|_| IoError::invalid("image pixel count overflows usize"))?;
        if self.pixels.len() != expected {
            return Err(IoError::invalid(format!(
                "grayscale pixel buffer has {} bytes, expected {expected}",
                self.pixels.len()
            )));
        }
        let mut matrix = Matrix::new(self.height as usize, self.width as usize)?;
        for row in 0..self.height as usize {
            for col in 0..self.width as usize {
                let value = f64::from(self.pixels[row * self.width as usize + col]);
                matrix.set(row, col, CellValue::Number(value))?;
            }
        }
        Ok(matrix)
    }

    /// Build a grayscale image from a numeric [`Matrix`].
    ///
    /// Values must be finite and within `0.0..=255.0`; they are rounded to the
    /// nearest integer.
    ///
    /// # Errors
    ///
    /// Returns [`IoError`] for non-numeric/out-of-range values or oversized
    /// dimensions.
    pub fn from_matrix(matrix: &Matrix) -> Result<Self, IoError> {
        let width = u32::try_from(matrix.cols())
            .map_err(|_| IoError::invalid("image width exceeds u32"))?;
        let height = u32::try_from(matrix.rows())
            .map_err(|_| IoError::invalid("image height exceeds u32"))?;
        validate_dimensions(width, height)?;
        let mut pixels = Vec::with_capacity(matrix.len());
        for row in 0..matrix.rows() {
            for col in 0..matrix.cols() {
                let value = pixel_value(matrix, row, col)?;
                pixels.push(value);
            }
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }
}

/// RGB image represented as three stacked `rows x cols` numeric matrices.
#[derive(Debug, Clone, PartialEq)]
pub struct RgbMatrices {
    /// Red channel matrix (`0..=255` numbers).
    pub red: Matrix,
    /// Green channel matrix (`0..=255` numbers).
    pub green: Matrix,
    /// Blue channel matrix (`0..=255` numbers).
    pub blue: Matrix,
}

impl RgbMatrices {
    /// Validate that all three channels are numeric matrices of identical shape.
    ///
    /// # Errors
    ///
    /// Returns [`IoError::InvalidData`] for mismatched dimensions or invalid
    /// pixel values, and [`IoError::InvalidRange`] for oversized dimensions.
    pub fn new(red: Matrix, green: Matrix, blue: Matrix) -> Result<Self, IoError> {
        if red.rows() != green.rows()
            || red.cols() != green.cols()
            || red.rows() != blue.rows()
            || red.cols() != blue.cols()
        {
            return Err(IoError::invalid(format!(
                "RGB channel dimensions differ: red {}x{}, green {}x{}, blue {}x{}",
                red.rows(),
                red.cols(),
                green.rows(),
                green.cols(),
                blue.rows(),
                blue.cols()
            )));
        }
        let width =
            u32::try_from(red.cols()).map_err(|_| IoError::invalid("image width exceeds u32"))?;
        let height =
            u32::try_from(red.rows()).map_err(|_| IoError::invalid("image height exceeds u32"))?;
        validate_dimensions(width, height)?;
        for row in 0..red.rows() {
            for col in 0..red.cols() {
                for channel in [&red, &green, &blue] {
                    let _ = pixel_value(channel, row, col)?;
                }
            }
        }
        Ok(Self { red, green, blue })
    }

    /// Image width in pixels (columns).
    #[must_use]
    pub fn width(&self) -> usize {
        self.red.cols()
    }

    /// Image height in pixels (rows).
    #[must_use]
    pub fn height(&self) -> usize {
        self.red.rows()
    }
}

/// Read an image and decode it to 8-bit grayscale (`READ_IMAGE`).
///
/// Supported formats are PNG and BMP (the codecs enabled for this crate).
/// Dimensions and allocation are bounded by [`MAX_IMAGE_DIMENSION`] and
/// [`MAX_IMAGE_PIXELS`] both before and after decoding.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, unsupported formats, malformed
/// images, or dimensions exceeding limits.
pub fn read_image(policy: &IoPolicy, path: impl AsRef<Path>) -> Result<GrayImage, IoError> {
    let bytes = policy.read_bytes(path)?;
    let format = detect_format(&bytes)?;
    let limits = decode_limits();
    let mut reader = ImageReader::with_format(Cursor::new(bytes.as_slice()), format);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|error| IoError::invalid(format!("failed to decode image: {error}")))?;
    validate_dimensions(decoded.width(), decoded.height())?;
    let gray: DecodedGray = decoded.to_luma8();
    GrayImage::new(gray.width(), gray.height(), gray.into_raw())
}

/// Read a colour image into three stacked R/G/B numeric matrices (`READRGB`).
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, unsupported formats, malformed
/// images, or dimensions exceeding limits.
pub fn read_rgb(policy: &IoPolicy, path: impl AsRef<Path>) -> Result<RgbMatrices, IoError> {
    let bytes = policy.read_bytes(path)?;
    let format = detect_format(&bytes)?;
    let limits = decode_limits();
    let mut reader = ImageReader::with_format(Cursor::new(bytes.as_slice()), format);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|error| IoError::invalid(format!("failed to decode image: {error}")))?;
    validate_dimensions(decoded.width(), decoded.height())?;
    let rgb: DecodedRgb = decoded.to_rgb8();
    rgb_to_matrices(&rgb)
}

/// Write stacked R/G/B matrices as a colour image (`WRITERGB`).
///
/// The output format is chosen from the destination extension: `.png` or
/// `.bmp`. Other extensions are rejected with [`IoError::UnsupportedFormat`].
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, invalid channel dimensions or
/// pixel values, unsupported extensions, or encoder failures.
pub fn write_rgb(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    matrices: &RgbMatrices,
) -> Result<(), IoError> {
    let input = path.as_ref();
    let resolved = policy.resolve_write(input)?;
    let format = match resolved
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => ImageFormat::Png,
        Some("bmp") => ImageFormat::Bmp,
        Some(other) => {
            return Err(IoError::UnsupportedFormat(format!(
                "image extension '.{other}' is not supported (use .png or .bmp)"
            )));
        }
        None => {
            return Err(IoError::UnsupportedFormat(
                "image path has no extension (use .png or .bmp)".to_string(),
            ));
        }
    };
    let image = matrices_to_rgb(matrices)?;
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), format)
        .map_err(|error| IoError::invalid(format!("failed to encode image: {error}")))?;
    policy.write_bytes(input, &bytes)
}

/// Write a grayscale [`GrayImage`] as a BMP file (`WRITE_BMP` companion to
/// `READ_IMAGE`).
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, invalid dimensions, or encoder
/// failures.
pub fn write_bmp(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    image: &GrayImage,
) -> Result<(), IoError> {
    validate_dimensions(image.width, image.height)?;
    let decoded = DecodedGray::from_raw(image.width, image.height, image.pixels.clone())
        .ok_or_else(|| IoError::invalid("grayscale pixel buffer does not match dimensions"))?;
    let mut bytes = Vec::new();
    decoded
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Bmp)
        .map_err(|error| IoError::invalid(format!("failed to encode BMP: {error}")))?;
    policy.write_bytes(path, &bytes)
}

fn detect_format(bytes: &[u8]) -> Result<ImageFormat, IoError> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| IoError::invalid(format!("cannot detect image format: {error}")))?;
    match reader.format() {
        Some(format @ (ImageFormat::Png | ImageFormat::Bmp)) => Ok(format),
        Some(other) => Err(IoError::UnsupportedFormat(format!(
            "image format {other:?} is not supported (use PNG or BMP)"
        ))),
        None => Err(IoError::invalid(
            "cannot detect image format from file contents",
        )),
    }
}

fn decode_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    // 64 MiB lets the decoder work on RGBA intermediates while remaining bounded.
    limits.max_alloc = Some(64 * 1024 * 1024);
    limits
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), IoError> {
    if width == 0 || height == 0 {
        return Err(IoError::invalid("image dimensions must be non-zero"));
    }
    if width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(IoError::range(format!(
            "image dimensions {width} x {height} exceed maximum {MAX_IMAGE_DIMENSION} per side"
        )));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > u64::from(MAX_IMAGE_PIXELS) {
        return Err(IoError::range(format!(
            "image contains {pixels} pixels, exceeding limit of {MAX_IMAGE_PIXELS}"
        )));
    }
    Ok(())
}

fn pixel_value(matrix: &Matrix, row: usize, col: usize) -> Result<u8, IoError> {
    match matrix.get(row, col) {
        Some(CellValue::Number(value)) if value.is_finite() && *value >= 0.0 && *value <= 255.0 => {
            Ok(value.round() as u8)
        }
        Some(other) => Err(IoError::invalid(format!(
            "image pixel at row {row}, column {col} must be a number in 0..=255, found {other}"
        ))),
        None => Err(IoError::invalid(format!(
            "image pixel ({row}, {col}) is out of bounds"
        ))),
    }
}

fn rgb_to_matrices(rgb: &DecodedRgb) -> Result<RgbMatrices, IoError> {
    let width = rgb.width() as usize;
    let height = rgb.height() as usize;
    let mut red = Matrix::new(height, width)?;
    let mut green = Matrix::new(height, width)?;
    let mut blue = Matrix::new(height, width)?;
    for (index, pixel) in rgb.pixels().enumerate() {
        let row = index / width;
        let col = index % width;
        red.set(row, col, CellValue::Number(f64::from(pixel[0])))?;
        green.set(row, col, CellValue::Number(f64::from(pixel[1])))?;
        blue.set(row, col, CellValue::Number(f64::from(pixel[2])))?;
    }
    Ok(RgbMatrices { red, green, blue })
}

fn matrices_to_rgb(matrices: &RgbMatrices) -> Result<DecodedRgb, IoError> {
    let width =
        u32::try_from(matrices.width()).map_err(|_| IoError::invalid("image width exceeds u32"))?;
    let height = u32::try_from(matrices.height())
        .map_err(|_| IoError::invalid("image height exceeds u32"))?;
    validate_dimensions(width, height)?;
    if matrices.red.rows() != matrices.green.rows()
        || matrices.red.cols() != matrices.green.cols()
        || matrices.red.rows() != matrices.blue.rows()
        || matrices.red.cols() != matrices.blue.cols()
    {
        return Err(IoError::invalid("RGB channel dimensions differ"));
    }
    let mut pixels = Vec::with_capacity(matrices.width() * matrices.height() * 3);
    for row in 0..matrices.height() {
        for col in 0..matrices.width() {
            pixels.push(pixel_value(&matrices.red, row, col)?);
            pixels.push(pixel_value(&matrices.green, row, col)?);
            pixels.push(pixel_value(&matrices.blue, row, col)?);
        }
    }
    DecodedRgb::from_raw(width, height, pixels)
        .ok_or_else(|| IoError::invalid("RGB pixel buffer does not match dimensions"))
}
