//! Error type shared by all `mathcrab-io` operations.

use std::fmt;
use std::path::PathBuf;

/// Errors returned by sandboxed file access and data I/O operations.
#[derive(Debug)]
#[non_exhaustive]
pub enum IoError {
    /// An underlying filesystem operation failed.
    Io {
        /// Path that was being accessed.
        path: PathBuf,
        /// Operating-system error.
        source: std::io::Error,
    },
    /// A write or append was attempted while the policy is read-only.
    ReadOnly {
        /// Path that was rejected.
        path: PathBuf,
    },
    /// A path resolved outside the policy's base directory while sandboxed.
    PathEscape {
        /// Original or resolved path that escaped.
        path: PathBuf,
        /// Canonical sandbox base directory.
        base: PathBuf,
    },
    /// A path was empty, malformed, or not a regular file.
    InvalidPath {
        /// Rejected path.
        path: PathBuf,
        /// Reason the path was rejected.
        reason: String,
    },
    /// A file exceeded the policy's maximum file size.
    FileTooLarge {
        /// Path that exceeded the cap.
        path: PathBuf,
        /// Configured byte limit.
        limit: u64,
        /// Observed byte count, when known.
        actual: Option<u64>,
    },
    /// Input could not be parsed; carries a line number when applicable.
    Parse {
        /// 1-based line number where parsing failed, or 0 when not line-specific.
        line: usize,
        /// Human-readable parse failure.
        message: String,
    },
    /// File contents were structurally invalid or unsupported.
    InvalidData(String),
    /// A row, column, cell, or A1 range was invalid or reversed.
    InvalidRange(String),
    /// A file format or image extension is not supported.
    UnsupportedFormat(String),
    /// A requested worksheet sheet does not exist in the workbook.
    SheetNotFound(String),
}

impl IoError {
    /// Build an [`IoError::Io`] with path context.
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    /// Build an [`IoError::Parse`] error.
    pub(crate) fn parse(line: usize, message: impl Into<String>) -> Self {
        Self::Parse {
            line,
            message: message.into(),
        }
    }

    /// Build an [`IoError::InvalidData`] error.
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidData(message.into())
    }

    /// Build an [`IoError::InvalidRange`] error.
    pub(crate) fn range(message: impl Into<String>) -> Self {
        Self::InvalidRange(message.into())
    }
}

impl fmt::Display for IoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "i/o error on '{}': {source}", path.display()),
            Self::ReadOnly { path } => {
                write!(
                    f,
                    "policy is read-only; refusing to write '{}'",
                    path.display()
                )
            }
            Self::PathEscape { path, base } => write!(
                f,
                "path '{}' escapes sandbox base '{}'",
                path.display(),
                base.display()
            ),
            Self::InvalidPath { path, reason } => {
                write!(f, "invalid path '{}': {reason}", path.display())
            }
            Self::FileTooLarge {
                path,
                limit,
                actual,
            } => match actual {
                Some(actual) => write!(
                    f,
                    "file '{}' is {actual} bytes, exceeding limit of {limit} bytes",
                    path.display()
                ),
                None => write!(
                    f,
                    "file '{}' exceeds limit of {limit} bytes",
                    path.display()
                ),
            },
            Self::Parse { line, message } => {
                if *line == 0 {
                    write!(f, "parse error: {message}")
                } else {
                    write!(f, "parse error on line {line}: {message}")
                }
            }
            Self::InvalidData(message) => write!(f, "invalid data: {message}"),
            Self::InvalidRange(message) => write!(f, "invalid range: {message}"),
            Self::UnsupportedFormat(format) => write!(f, "unsupported format: {format}"),
            Self::SheetNotFound(name) => write!(f, "worksheet not found: '{name}'"),
        }
    }
}

impl std::error::Error for IoError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
