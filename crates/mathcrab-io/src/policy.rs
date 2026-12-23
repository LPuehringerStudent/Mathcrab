//! Access policy and path-resolution boundary for every I/O call.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::error::IoError;

/// Default maximum file size accepted by [`IoPolicy`] (16 MiB).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// File-access policy applied to every read, write, append, and image call.
///
/// A policy always has a base worksheet directory. By default it is also
/// *sandboxed*: relative paths are confined to the base directory, paths with
/// `..` components are rejected, absolute paths outside the base directory are
/// rejected, and symlink escapes are refused by canonicalizing the nearest
/// existing ancestor. Call [`IoPolicy::unrestricted`] (or
/// [`IoPolicy::with_sandboxed`] with `false`) to allow arbitrary filesystem paths
/// while keeping read-only and size-cap enforcement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IoPolicy {
    base_dir: PathBuf,
    read_only: bool,
    sandboxed: bool,
    max_file_bytes: u64,
}

impl IoPolicy {
    /// Create a sandboxed, writable policy rooted at `base_dir`.
    ///
    /// The directory must exist when a path is resolved; resolution fails with
    /// [`IoError::Io`] otherwise.
    #[must_use]
    pub fn new(base_dir: impl Into<PathBuf>) -> Self {
        Self {
            base_dir: base_dir.into(),
            read_only: false,
            sandboxed: true,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
        }
    }

    /// Create an unrestricted policy rooted at `base_dir`.
    ///
    /// Relative paths still resolve against `base_dir`, but absolute paths and
    /// `..` components are permitted. Read-only mode and the size cap still apply.
    #[must_use]
    pub fn unrestricted(base_dir: impl Into<PathBuf>) -> Self {
        Self::new(base_dir).with_sandboxed(false)
    }

    /// Enable or disable read-only mode.
    ///
    /// In read-only mode every write and append fails with [`IoError::ReadOnly`].
    #[must_use]
    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Enable or disable sandbox confinement.
    #[must_use]
    pub fn with_sandboxed(mut self, sandboxed: bool) -> Self {
        self.sandboxed = sandboxed;
        self
    }

    /// Set the maximum accepted file size in bytes (`0` allows only empty files).
    #[must_use]
    pub fn with_max_file_bytes(mut self, max_file_bytes: u64) -> Self {
        self.max_file_bytes = max_file_bytes;
        self
    }

    /// Base worksheet directory.
    #[must_use]
    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    /// Whether writes and appends are refused.
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Whether path-sandbox confinement is active.
    #[must_use]
    pub fn is_sandboxed(&self) -> bool {
        self.sandboxed
    }

    /// Configured maximum file size in bytes.
    #[must_use]
    pub fn max_file_bytes(&self) -> u64 {
        self.max_file_bytes
    }

    /// Resolve a path for reading and verify sandbox, existence, and size limits.
    pub fn resolve_read(&self, path: impl AsRef<Path>) -> Result<PathBuf, IoError> {
        let input = path.as_ref();
        let candidate = self.candidate_path(input)?;
        let canonical_base = self.canonical_base()?;

        if self.sandboxed {
            // Reject an obviously outside absolute path before touching the
            // filesystem so missing outside paths still report PathEscape.
            if input.is_absolute()
                && !candidate.starts_with(&canonical_base)
                && !candidate.starts_with(&self.base_dir)
            {
                return Err(IoError::PathEscape {
                    path: input.to_path_buf(),
                    base: canonical_base,
                });
            }
            let resolved = fs::canonicalize(&candidate)
                .map_err(|source| IoError::io(candidate.clone(), source))?;
            ensure_inside(&resolved, input, &canonical_base)?;
            return Ok(resolved);
        }

        fs::canonicalize(&candidate).map_err(|source| IoError::io(candidate, source))
    }

    /// Resolve a path for writing or appending and verify sandbox and read-only rules.
    pub fn resolve_write(&self, path: impl AsRef<Path>) -> Result<PathBuf, IoError> {
        let input = path.as_ref();
        if self.read_only {
            return Err(IoError::ReadOnly {
                path: input.to_path_buf(),
            });
        }
        let candidate = self.candidate_path(input)?;
        let canonical_base = self.canonical_base()?;

        if self.sandboxed {
            let resolved = resolve_for_write(&candidate, input, &canonical_base)?;
            ensure_inside(&resolved, input, &canonical_base)?;
            return Ok(resolved);
        }

        Ok(candidate)
    }

    /// Read a whole file, enforcing sandbox and the configured size cap.
    ///
    /// The read is bounded to `max_file_bytes + 1` bytes so a racing writer
    /// cannot force an unbounded allocation.
    pub(crate) fn read_bytes(&self, path: impl AsRef<Path>) -> Result<Vec<u8>, IoError> {
        let input = path.as_ref();
        let resolved = self.resolve_read(input)?;
        let metadata = fs::metadata(&resolved).map_err(|source| IoError::io(input, source))?;
        if !metadata.is_file() {
            return Err(IoError::InvalidPath {
                path: input.to_path_buf(),
                reason: "path is not a regular file".to_string(),
            });
        }
        let len = metadata.len();
        if len > self.max_file_bytes {
            return Err(IoError::FileTooLarge {
                path: input.to_path_buf(),
                limit: self.max_file_bytes,
                actual: Some(len),
            });
        }
        let file = File::open(&resolved).map_err(|source| IoError::io(input, source))?;
        let mut bytes = Vec::new();
        file.take(self.max_file_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|source| IoError::io(input, source))?;
        if bytes.len() as u64 > self.max_file_bytes {
            return Err(IoError::FileTooLarge {
                path: input.to_path_buf(),
                limit: self.max_file_bytes,
                actual: Some(bytes.len() as u64),
            });
        }
        Ok(bytes)
    }

    /// Write `bytes`, enforcing sandbox, read-only, and the configured size cap.
    pub(crate) fn write_bytes(&self, path: impl AsRef<Path>, bytes: &[u8]) -> Result<(), IoError> {
        let input = path.as_ref();
        if self.read_only {
            return Err(IoError::ReadOnly {
                path: input.to_path_buf(),
            });
        }
        let resolved = self.resolve_write(input)?;
        self.check_write_size(input, bytes.len() as u64)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&resolved)
            .map_err(|source| IoError::io(input, source))?;
        file.write_all(bytes)
            .map_err(|source| IoError::io(input, source))?;
        file.flush().map_err(|source| IoError::io(input, source))
    }

    /// Validate a write payload against the configured size cap.
    pub(crate) fn check_write_size(&self, path: &Path, len: u64) -> Result<(), IoError> {
        if len > self.max_file_bytes {
            return Err(IoError::FileTooLarge {
                path: path.to_path_buf(),
                limit: self.max_file_bytes,
                actual: Some(len),
            });
        }
        Ok(())
    }

    fn canonical_base(&self) -> Result<PathBuf, IoError> {
        fs::canonicalize(&self.base_dir).map_err(|source| IoError::io(&self.base_dir, source))
    }

    fn candidate_path(&self, input: &Path) -> Result<PathBuf, IoError> {
        if input.as_os_str().is_empty() {
            return Err(IoError::InvalidPath {
                path: input.to_path_buf(),
                reason: "path is empty".to_string(),
            });
        }
        if input.as_os_str().to_string_lossy().contains('\0') {
            return Err(IoError::InvalidPath {
                path: input.to_path_buf(),
                reason: "path contains a NUL byte".to_string(),
            });
        }

        if self.sandboxed {
            for component in input.components() {
                if matches!(component, Component::ParentDir) {
                    return Err(IoError::InvalidPath {
                        path: input.to_path_buf(),
                        reason: "parent-directory traversal ('..') is not allowed in sandbox mode"
                            .to_string(),
                    });
                }
            }
        }

        if input.is_absolute() {
            Ok(input.to_path_buf())
        } else {
            Ok(self.base_dir.join(input))
        }
    }
}

/// Drop the UTF-8 byte-order mark that Excel and Notepad write on Windows.
///
/// Mathcad's file readers skip it too (`EfiIO` opens files with byte-order
/// mark detection). Left in place it would corrupt the first value.
pub(crate) fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

fn ensure_inside(resolved: &Path, original: &Path, base: &Path) -> Result<(), IoError> {
    if resolved.starts_with(base) {
        Ok(())
    } else {
        Err(IoError::PathEscape {
            path: original.to_path_buf(),
            base: base.to_path_buf(),
        })
    }
}

/// Resolve a possibly not-yet-existing write target by canonicalizing the
/// nearest existing ancestor and appending the remaining components.
///
/// If the target itself exists (including as a symlink), it is canonicalized
/// so that a symlink pointing outside the sandbox is rejected. Dangling
/// symlinks are refused because their target cannot be contained.
fn resolve_for_write(candidate: &Path, original: &Path, base: &Path) -> Result<PathBuf, IoError> {
    match fs::symlink_metadata(candidate) {
        Ok(meta) => {
            let canonical = fs::canonicalize(candidate).map_err(|source| {
                let reason = if meta.file_type().is_symlink() {
                    "dangling symlink target cannot be resolved".to_string()
                } else {
                    format!("cannot resolve path: {source}")
                };
                IoError::InvalidPath {
                    path: original.to_path_buf(),
                    reason,
                }
            })?;
            ensure_inside(&canonical, original, base)?;
            return Ok(canonical);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => return Err(IoError::io(original, source)),
    }

    let mut missing = Vec::new();
    let mut ancestor = candidate.to_path_buf();
    loop {
        if fs::symlink_metadata(&ancestor).is_ok() {
            break;
        }
        match ancestor.file_name() {
            Some(name) => {
                missing.push(name.to_os_string());
                if !ancestor.pop() {
                    break;
                }
            }
            None => break,
        }
    }
    let canonical_ancestor =
        fs::canonicalize(&ancestor).map_err(|source| IoError::io(original, source))?;
    if !canonical_ancestor.starts_with(base) {
        return Err(IoError::PathEscape {
            path: original.to_path_buf(),
            base: base.to_path_buf(),
        });
    }
    let mut resolved = canonical_ancestor;
    for component in missing.iter().rev() {
        resolved.push(component);
    }
    Ok(resolved)
}
