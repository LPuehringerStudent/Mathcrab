//! Crash-safe `.mcrab` file lifecycle helpers: atomic saves, autosave recovery
//! snapshots and directory layout with injectable paths for tests.
//!
//! Canonical serialization and validation always come from
//! `mathcrab-document`; the app never writes an ad-hoc document schema.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mathcrab_document::{McrabError, Worksheet, read_mcrab_path, to_mcrab_bytes};

/// Default debounce interval for idle autosave snapshots in milliseconds.
pub const AUTOSAVE_INTERVAL_MS: u64 = 1500;

/// Maximum number of recovery snapshots shown/retained by the app prompt.
pub const MAX_RECOVERY_SNAPSHOTS: usize = 32;

/// Maximum directory entries inspected by one recovery scan.
pub const MAX_RECOVERY_SCAN_ENTRIES: usize = 1024;

/// File extension used for Mathcrab worksheets.
pub const MCRAB_EXTENSION: &str = "mcrab";

/// Directory name for recovery snapshots under the app data directory.
pub const RECOVERY_DIR_NAME: &str = "recovery";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Error saving a worksheet or recovery snapshot.
#[derive(Debug)]
pub enum SaveError {
    /// Canonical serialization or validation rejected the worksheet model.
    Format(McrabError),
    /// Filesystem operation failed; the original target was left untouched.
    Io(io::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Format(error) => write!(f, "invalid worksheet: {error}"),
            Self::Io(error) => write!(f, "I/O error: {error}"),
        }
    }
}

impl std::error::Error for SaveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Format(error) => Some(error),
            Self::Io(error) => Some(error),
        }
    }
}

impl From<McrabError> for SaveError {
    fn from(error: McrabError) -> Self {
        Self::Format(error)
    }
}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Default recovery directory under the OS application data directory.
pub fn default_autosave_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("org", "Mathcrab", "Mathcrab")
        .map(|dirs| dirs.data_dir().join(RECOVERY_DIR_NAME))
}

/// Derive a testable recovery directory next to an injected preferences file.
///
/// When preferences are disabled (`None`) autosave is disabled too so tests
/// and headless runs never touch the real user home.
pub fn autosave_dir_for_preferences(prefs_path: &Path) -> Option<PathBuf> {
    let parent = prefs_path.parent()?;
    if parent.as_os_str().is_empty() {
        Some(PathBuf::from(RECOVERY_DIR_NAME))
    } else {
        Some(parent.join(RECOVERY_DIR_NAME))
    }
}

/// Stable FNV-1a hash used for recovery snapshot file names.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Hash key for a document identity (`None` means untitled).
pub fn snapshot_key(original: Option<&Path>) -> String {
    match original {
        Some(path) => format!("{:016x}", fnv1a(path.to_string_lossy().as_bytes())),
        None => "untitled".to_string(),
    }
}

/// Snapshot (`.mcrab`) and metadata (`.meta`) paths for a document identity.
pub fn recovery_paths(dir: &Path, original: Option<&Path>) -> (PathBuf, PathBuf) {
    let stem = format!("recovery-{}", snapshot_key(original));
    (
        dir.join(format!("{stem}.mcrab")),
        dir.join(format!("{stem}.meta")),
    )
}

fn temp_sibling(path: &Path) -> PathBuf {
    let count = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "worksheet".to_string());
    path.with_file_name(format!(".{file_name}.tmp-{}-{count}", std::process::id()))
}

/// Write bytes to `target` through a sibling temporary file and rename.
///
/// The target is never truncated before the new contents are fully flushed.
/// On any failure the temporary file is removed and the original target is
/// untouched.
pub fn write_bytes_atomic(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent)?;
    }
    let mut temp = temp_sibling(target);
    let mut attempts = 0u32;
    let mut file = loop {
        match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => break file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && attempts < 32 => {
                attempts += 1;
                temp = temp_sibling(target);
            }
            Err(error) => return Err(error),
        }
    };
    let result = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp, target) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

/// Serialize and save a worksheet to `path` atomically using canonical
/// `.mcrab` bytes from `mathcrab-document`.
pub fn save_worksheet_atomic(path: &Path, worksheet: &Worksheet) -> Result<(), SaveError> {
    let bytes = to_mcrab_bytes(worksheet)?;
    write_bytes_atomic(path, &bytes)?;
    Ok(())
}

fn escape_meta(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_meta(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Recovery metadata written alongside a snapshot `.mcrab`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoverySnapshot {
    /// Canonical `.mcrab` snapshot file.
    pub snapshot_path: PathBuf,
    /// Sidecar metadata file with original path and timestamp.
    pub metadata_path: PathBuf,
    /// Original document path, if the snapshot came from a saved document.
    pub original_path: Option<PathBuf>,
    /// Unix timestamp seconds when the snapshot was written.
    pub timestamp_secs: u64,
}

impl RecoverySnapshot {
    /// Display name for prompts: original file name or `Untitled`.
    pub fn display_name(&self) -> String {
        self.original_path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Untitled".to_string())
    }

    /// Time since the snapshot was written, for prompts: `5 minutes ago`.
    pub fn age(&self) -> String {
        let written = UNIX_EPOCH + Duration::from_secs(self.timestamp_secs);
        // A clock that was set back makes the snapshot look like the future.
        let elapsed = SystemTime::now().duration_since(written);
        describe_age(elapsed.map_or(0, |elapsed| elapsed.as_secs()))
    }
}

fn describe_age(seconds: u64) -> String {
    let (count, unit) = match seconds {
        0..60 => return "just now".to_string(),
        60..3_600 => (seconds / 60, "minute"),
        3_600..86_400 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

fn serialize_meta(original: Option<&Path>, timestamp_secs: u64) -> String {
    let mut out = String::from("version=1\n");
    if let Some(path) = original {
        out.push_str("original=");
        out.push_str(&escape_meta(&path.to_string_lossy()));
        out.push('\n');
    }
    out.push_str(&format!("timestamp={timestamp_secs}\n"));
    out
}

fn parse_meta(text: &str) -> Option<(Option<PathBuf>, u64)> {
    let mut version = None;
    let mut original = None;
    let mut timestamp = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "version" => {
                version = value.trim().parse::<u32>().ok();
            }
            "original" => {
                let decoded = unescape_meta(value);
                if !decoded.is_empty() {
                    original = Some(PathBuf::from(decoded));
                }
            }
            "timestamp" => {
                timestamp = value.trim().parse::<u64>().ok();
            }
            _ => {}
        }
    }
    if version? != 1 {
        return None;
    }
    Some((original, timestamp?))
}

/// Current Unix timestamp in seconds, or 0 if the clock is before the epoch.
pub fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Write a canonical recovery snapshot and sidecar metadata atomically.
///
/// Both files are written through temporary siblings in `dir`, which is
/// created if missing. A crash between the two renames leaves at most a
/// mismatched metadata pair that [`list_recovery_snapshots`] ignores.
pub fn write_recovery_snapshot_at(
    dir: &Path,
    worksheet: &Worksheet,
    original: Option<&Path>,
    timestamp_secs: u64,
) -> Result<RecoverySnapshot, SaveError> {
    fs::create_dir_all(dir)?;
    let bytes = to_mcrab_bytes(worksheet)?;
    let (snapshot_path, metadata_path) = recovery_paths(dir, original);
    write_bytes_atomic(&snapshot_path, &bytes)?;
    let meta = serialize_meta(original, timestamp_secs);
    if let Err(error) = write_bytes_atomic(&metadata_path, meta.as_bytes()) {
        let _ = fs::remove_file(&snapshot_path);
        return Err(error.into());
    }
    Ok(RecoverySnapshot {
        snapshot_path,
        metadata_path,
        original_path: original.map(Path::to_path_buf),
        timestamp_secs,
    })
}

/// Write a recovery snapshot stamped with the current wall clock.
pub fn write_recovery_snapshot(
    dir: &Path,
    worksheet: &Worksheet,
    original: Option<&Path>,
) -> Result<RecoverySnapshot, SaveError> {
    write_recovery_snapshot_at(dir, worksheet, original, unix_timestamp_secs())
}

/// List valid recovery snapshots in `dir`, newest first.
///
/// Corrupt metadata, unreadable snapshots or invalid `.mcrab` payloads are
/// ignored instead of failing the scan. At most [`MAX_RECOVERY_SNAPSHOTS`]
/// entries are returned.
pub fn list_recovery_snapshots(dir: &Path) -> Vec<RecoverySnapshot> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut snapshots = Vec::new();
    for entry in entries.flatten().take(MAX_RECOVERY_SCAN_ENTRIES) {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some(MCRAB_EXTENSION) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !stem.starts_with("recovery-") {
            continue;
        }
        let metadata_path = path.with_extension("meta");
        let Ok(meta_text) = fs::read_to_string(&metadata_path) else {
            continue;
        };
        let Some((original, timestamp_secs)) = parse_meta(&meta_text) else {
            continue;
        };
        if read_mcrab_path(&path).is_err() {
            continue;
        }
        snapshots.push(RecoverySnapshot {
            snapshot_path: path,
            metadata_path,
            original_path: original,
            timestamp_secs,
        });
    }
    snapshots.sort_by(|a, b| {
        b.timestamp_secs
            .cmp(&a.timestamp_secs)
            .then_with(|| a.snapshot_path.cmp(&b.snapshot_path))
    });
    snapshots.truncate(MAX_RECOVERY_SNAPSHOTS);
    snapshots
}

/// Remove one recovery snapshot and its metadata sidecar.
pub fn remove_recovery_snapshot(snapshot: &RecoverySnapshot) -> io::Result<()> {
    remove_if_exists(&snapshot.snapshot_path)?;
    remove_if_exists(&snapshot.metadata_path)?;
    Ok(())
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Remove the snapshot for a document identity (`None` = untitled).
pub fn remove_recovery_for(dir: &Path, original: Option<&Path>) -> io::Result<()> {
    let (snapshot, metadata) = recovery_paths(dir, original);
    remove_if_exists(&snapshot)?;
    remove_if_exists(&metadata)?;
    Ok(())
}

/// Remove all recovery `.mcrab` and `.meta` files in `dir`.
pub fn remove_all_recovery(dir: &Path) -> io::Result<()> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_recovery = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.starts_with("recovery-")
                    && matches!(
                        path.extension().and_then(|ext| ext.to_str()),
                        Some("mcrab" | "meta")
                    )
            });
        if is_recovery {
            remove_if_exists(&path)?;
        }
    }
    Ok(())
}

/// The reason of a failed file operation without the number that the operating
/// system adds: `No such file or directory (os error 2)`.
pub(crate) fn plain_io_reason(reason: &str) -> String {
    let Some((text, code)) = reason
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" (os error "))
    else {
        return reason.to_owned();
    };
    if code == "2" && !text.contains(": ") {
        "the file was not found".to_owned()
    } else {
        text.trim_end_matches('.').to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{Expr, Statement};
    use mathcrab_document::{Position, RegionKind};

    #[test]
    fn snapshot_age_reads_naturally() {
        for (seconds, text) in [
            (0, "just now"),
            (60, "1 minute ago"),
            (3_599, "59 minutes ago"),
            (7_200, "2 hours ago"),
            (86_400, "1 day ago"),
        ] {
            assert_eq!(describe_age(seconds), text);
        }
    }
    use std::sync::atomic::AtomicUsize;

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-doc-io-{}-{label}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn sample_worksheet() -> Worksheet {
        let mut ws = Worksheet::new("IO sample");
        ws.add(
            Position { x: 12.0, y: 34.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Number(42.0))),
        );
        ws.add(
            Position { x: 40.0, y: 80.0 },
            RegionKind::Text("line one\nline two".into()),
        );
        ws
    }

    #[test]
    fn atomic_save_round_trips_canonical_mcrab_and_cleans_temp_files() {
        let dir = temp_dir("save");
        let path = dir.join("nested").join("sheet.mcrab");
        let ws = sample_worksheet();
        save_worksheet_atomic(&path, &ws).unwrap();
        let loaded = read_mcrab_path(&path).unwrap();
        assert_eq!(loaded, ws);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.ends_with('\n'));
        assert_eq!(text, mathcrab_document::to_mcrab_string(&ws).unwrap());
        let leftovers: Vec<_> = fs::read_dir(dir.join("nested"))
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_serialization_does_not_touch_existing_target() {
        let dir = temp_dir("fail");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("target.mcrab");
        fs::write(&path, b"original").unwrap();
        let ws = sample_worksheet();
        // A model with no pages is rejected by canonical serialization before
        // the target is touched.
        let mut invalid = ws.clone();
        invalid.pages.clear();
        let err = save_worksheet_atomic(&path, &invalid).unwrap_err();
        assert!(matches!(err, SaveError::Format(_)));
        assert_eq!(fs::read(&path).unwrap(), b"original");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn recovery_snapshots_round_trip_and_corrupt_entries_are_ignored() {
        let dir = temp_dir("recovery");
        let ws = sample_worksheet();
        let original = Path::new("/tmp/somewhere/worksheet.mcrab");
        let snapshot =
            write_recovery_snapshot_at(&dir, &ws, Some(original), 1_700_000_000).unwrap();
        assert_eq!(snapshot.original_path.as_deref(), Some(original));
        assert_eq!(snapshot.display_name(), "worksheet.mcrab");
        let loaded = read_mcrab_path(&snapshot.snapshot_path).unwrap();
        assert_eq!(loaded, ws);

        let untitled = write_recovery_snapshot_at(&dir, &ws, None, 1_700_000_100).unwrap();
        assert_eq!(untitled.display_name(), "Untitled");

        // Corrupt metadata and invalid snapshot payloads are skipped.
        fs::write(dir.join("recovery-deadbeef.mcrab"), b"not json").unwrap();
        fs::write(
            dir.join("recovery-deadbeef.meta"),
            b"version=1\ntimestamp=1\n",
        )
        .unwrap();
        let listed = list_recovery_snapshots(&dir);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].timestamp_secs, 1_700_000_100);
        assert_eq!(listed[1].original_path.as_deref(), Some(original));

        remove_recovery_snapshot(&listed[0]).unwrap();
        assert_eq!(list_recovery_snapshots(&dir).len(), 1);
        remove_recovery_for(&dir, Some(original)).unwrap();
        assert!(list_recovery_snapshots(&dir).is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn snapshot_paths_are_stable_and_preferences_dir_maps_to_sibling() {
        let a = snapshot_key(Some(Path::new("/a/b.mcrab")));
        let b = snapshot_key(Some(Path::new("/a/b.mcrab")));
        assert_eq!(a, b);
        assert_ne!(a, snapshot_key(None));
        assert_eq!(
            autosave_dir_for_preferences(Path::new("/tmp/x/preferences.conf")),
            Some(PathBuf::from("/tmp/x/recovery"))
        );
        assert_eq!(
            autosave_dir_for_preferences(Path::new("prefs.conf")),
            Some(PathBuf::from("recovery"))
        );
    }

    #[test]
    fn reasons_have_no_system_error_numbers() {
        for (reason, plain) in [
            (
                "No such file or directory (os error 2)",
                "the file was not found",
            ),
            ("Permission denied (os error 13)", "Permission denied"),
            ("Access is denied. (os error 5)", "Access is denied"),
            ("not a worksheet", "not a worksheet"),
        ] {
            assert_eq!(plain_io_reason(reason), plain);
        }
    }
}
