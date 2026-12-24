//! Sandboxed file access and data I/O for Mathcrab worksheets.
//!
//! This crate implements the file-reading and file-writing functions used by
//! Mathcad-style worksheets (`READCSV`, `WRITECSV`, `READPRN`, `WRITEPRN`,
//! `APPENDPRN`, `READTEXT`, `WRITETEXT`, `READBIN`, `WRITEBIN`, `READEXCEL`,
//! `WRITEEXCEL`, `READFILE`, `WRITEFILE`, `READWAV`, `WRITEWAV`, `READ_IMAGE`,
//! `WRITEBMP`, `READRGB`, `WRITERGB`) without depending on `mathcrab-core`, GUI code or any `unsafe`.
//!
//! Every operation takes an explicit [`IoPolicy`] that defines the base
//! worksheet directory, optional read-only mode, sandbox confinement, and a
//! maximum file size. Sandboxed policies reject `..` traversal, absolute paths
//! outside the base directory, and symlink escapes.
//!
//! # Example
//!
//! ```
//! use mathcrab_io::{CsvReadOptions, CsvWriteOptions, IoPolicy, Matrix, CellValue, read_csv, write_csv};
//!
//! # fn main() -> Result<(), mathcrab_io::IoError> {
//! let dir = std::env::temp_dir().join(format!("mathcrab-io-doc-{}", std::process::id()));
//! std::fs::create_dir_all(&dir).map_err(|error| mathcrab_io::IoError::InvalidData(error.to_string()))?;
//! let policy = IoPolicy::new(&dir);
//! let matrix = Matrix::from_rows(vec![
//!     vec![CellValue::Number(1.0), CellValue::Text("alpha".to_string())],
//!     vec![CellValue::Empty, CellValue::Bool(true)],
//! ])?;
//! write_csv(&policy, "sample.csv", &matrix, &CsvWriteOptions::default())?;
//! let loaded = read_csv(&policy, "sample.csv", &CsvReadOptions::default())?;
//! assert_eq!(matrix, loaded);
//! std::fs::remove_dir_all(&dir).ok();
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod binary;
pub mod csv;
pub mod error;
pub mod image_io;
pub mod matrix;
pub mod policy;
pub mod prn_io;
pub mod raw;
pub mod table;
pub mod xlsx;

pub use binary::{
    BinaryReadOptions, BinaryType, WavInfo, read_binary, read_wav, read_wav_info, write_binary,
    write_wav,
};
pub use csv::{CsvReadOptions, CsvWriteOptions, EmptyCellMode, read_csv, write_csv};
pub use error::IoError;
pub use image_io::{
    GrayImage, MAX_IMAGE_DIMENSION, MAX_IMAGE_PIXELS, RgbImage, read_image, read_rgb, write_gray,
    write_rgb,
};
pub use matrix::{CellValue, MAX_MATRIX_CELLS, Matrix};
pub use policy::{DEFAULT_MAX_FILE_BYTES, IoPolicy};
pub use prn_io::{PrnWriteOptions, append_prn, read_prn, write_prn};
pub use raw::{read_bin, read_text, write_bin, write_text};
pub use table::{Columns, Span, TableOptions, read_table, write_table};
pub use xlsx::{
    A1Range, ExcelSheet, MAX_EXCEL_COLS, MAX_EXCEL_RANGE_CELLS, MAX_EXCEL_ROWS, list_excel_sheets,
    read_excel, write_excel,
};
