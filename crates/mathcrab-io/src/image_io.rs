//! Image files (`READ_IMAGE`, `READRGB`, `WRITEBMP`, `WRITERGB`) with bounded
//! decoding.

use std::io::Cursor;
use std::path::Path;

use image::{
    DynamicImage, GrayImage as DecodedGray, ImageFormat, ImageReader, Limits,
    RgbImage as DecodedRgb,
};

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

/// Colour image with 8-bit red, green and blue samples for each pixel in turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Row-major samples, `3 * width * height` entries.
    pub pixels: Vec<u8>,
}

impl RgbImage {
    /// Construct and validate a colour image.
    ///
    /// # Errors
    ///
    /// Returns [`IoError::InvalidData`] for zero dimensions or a pixel buffer
    /// of the wrong length, and [`IoError::InvalidRange`] for oversized ones.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, IoError> {
        validate_dimensions(width, height)?;
        if pixels.len() as u64 != 3 * u64::from(width) * u64::from(height) {
            return Err(IoError::invalid(
                "RGB pixel buffer does not match dimensions",
            ));
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }
}

/// Read an image and decode it to 8-bit grayscale (`READ_IMAGE`, `READBMP`).
///
/// Reads PNG, BMP, JPEG, GIF, TIFF, TGA, PBM, PGM and PPM files; the first
/// picture counts if there are several. Dimensions and allocation are bounded
/// by [`MAX_IMAGE_DIMENSION`] and [`MAX_IMAGE_PIXELS`] both before and after
/// decoding.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, unsupported formats, malformed
/// images, or dimensions exceeding limits.
pub fn read_image(policy: &IoPolicy, path: impl AsRef<Path>) -> Result<GrayImage, IoError> {
    let gray: DecodedGray = decode(policy, path.as_ref())?.to_luma8();
    GrayImage::new(gray.width(), gray.height(), gray.into_raw())
}

/// Read a colour image (`READRGB`) from the same formats as [`read_image`].
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, unsupported formats, malformed
/// images, or dimensions exceeding limits.
pub fn read_rgb(policy: &IoPolicy, path: impl AsRef<Path>) -> Result<RgbImage, IoError> {
    let rgb: DecodedRgb = decode(policy, path.as_ref())?.to_rgb8();
    RgbImage::new(rgb.width(), rgb.height(), rgb.into_raw())
}

fn decode(policy: &IoPolicy, path: &Path) -> Result<DynamicImage, IoError> {
    let bytes = policy.read_bytes(path)?;
    let format = detect_format(path, &bytes)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes.as_slice()), format);
    reader.limits(decode_limits());
    let decoded = reader
        .decode()
        .map_err(|error| IoError::invalid(format!("failed to decode image: {error}")))?;
    validate_dimensions(decoded.width(), decoded.height())?;
    Ok(decoded)
}

/// Write a colour image (`WRITERGB`). The extension of the file chooses the
/// format: `.bmp`, `.png`, `.ppm` or `.tif`.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, invalid dimensions, unsupported
/// extensions, or encoder failures.
pub fn write_rgb(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    image: &RgbImage,
) -> Result<(), IoError> {
    validate_dimensions(image.width, image.height)?;
    let pixels = DecodedRgb::from_raw(image.width, image.height, image.pixels.clone())
        .ok_or_else(|| IoError::invalid("RGB pixel buffer does not match dimensions"))?;
    encode(policy, path.as_ref(), &pixels.into())
}

/// Write a grayscale image (`WRITEBMP`) in the formats of [`write_rgb`] or
/// `.pgm`.
///
/// # Errors
///
/// Returns [`IoError`] for policy violations, invalid dimensions, unsupported
/// extensions, or encoder failures.
pub fn write_gray(
    policy: &IoPolicy,
    path: impl AsRef<Path>,
    image: &GrayImage,
) -> Result<(), IoError> {
    validate_dimensions(image.width, image.height)?;
    let pixels = DecodedGray::from_raw(image.width, image.height, image.pixels.clone())
        .ok_or_else(|| IoError::invalid("grayscale pixel buffer does not match dimensions"))?;
    let extension = extension(path.as_ref());
    let image = DynamicImage::from(pixels);
    match extension.as_deref() {
        // A `.ppm` file always has colours.
        Some("ppm") => encode(policy, path.as_ref(), &image.to_rgb8().into()),
        _ => encode(policy, path.as_ref(), &image),
    }
}

fn extension(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?;
    Some(extension.to_ascii_lowercase())
}

fn encode(policy: &IoPolicy, path: &Path, image: &DynamicImage) -> Result<(), IoError> {
    let is_gray = image.as_luma8().is_some();
    let format = match extension(path).as_deref() {
        Some("png") => ImageFormat::Png,
        Some("bmp") => ImageFormat::Bmp,
        Some("tif" | "tiff") => ImageFormat::Tiff,
        Some("ppm") => ImageFormat::Pnm,
        Some("pgm") if is_gray => ImageFormat::Pnm,
        Some(other) => {
            return Err(IoError::UnsupportedFormat(format!(
                "image extension '.{other}' is not supported (use .bmp, .png, .ppm or .tif)"
            )));
        }
        None => {
            return Err(IoError::UnsupportedFormat(
                "image path has no extension (use .bmp, .png, .ppm or .tif)".to_string(),
            ));
        }
    };
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), format)
        .map_err(|error| IoError::invalid(format!("failed to encode image: {error}")))?;
    policy.write_bytes(path, &bytes)
}

fn detect_format(path: &Path, bytes: &[u8]) -> Result<ImageFormat, IoError> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| IoError::invalid(format!("cannot detect image format: {error}")))?;
    match reader.format() {
        Some(
            format @ (ImageFormat::Png
            | ImageFormat::Bmp
            | ImageFormat::Jpeg
            | ImageFormat::Gif
            | ImageFormat::Tiff
            | ImageFormat::Pnm),
        ) => Ok(format),
        Some(other) => Err(IoError::UnsupportedFormat(format!(
            "image format {other:?} is not supported (use PNG, BMP, JPEG, GIF, TIFF, TGA or PPM)"
        ))),
        // These files do not say what they are.
        None if extension(path).as_deref() == Some("tga") => Ok(ImageFormat::Tga),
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
