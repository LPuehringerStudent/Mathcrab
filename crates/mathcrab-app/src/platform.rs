//! Isolated platform integration for opening and printing exported PDFs.
//!
//! Every OS process spawn lives in this module and is gated per target so the
//! pure export, document and UI modules stay portable. Native desktop targets
//! open files through the system handler (`open`, `xdg-open` or the Windows
//! shell) and submit print jobs through the platform print hook (`lp` on Unix,
//! the PowerShell `Print` verb on Windows). WebAssembly and unknown targets
//! return [`PlatformError::Unsupported`] instead of panicking; callers surface
//! the exported path in the status bar so the user can open it manually.

use std::fmt;
use std::path::Path;

/// Error returned when a platform open or print action could not be started.
#[derive(Debug)]
pub enum PlatformError {
    /// The current target has no native viewer or print integration.
    Unsupported,
    /// Spawning the helper process failed; the PDF file itself is untouched.
    Spawn {
        /// Helper executable or shell that could not be started.
        program: &'static str,
        /// Underlying process-spawn error.
        source: std::io::Error,
    },
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("not supported on this platform"),
            Self::Spawn { program, source } => {
                write!(f, "failed to start {program}: {source}")
            }
        }
    }
}

impl std::error::Error for PlatformError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn { source, .. } => Some(source),
            Self::Unsupported => None,
        }
    }
}

/// Win32 process flag that keeps a console helper from flashing a window.
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(not(target_arch = "wasm32"))]
fn spawn_detached(
    mut command: std::process::Command,
    label: &'static str,
) -> Result<(), PlatformError> {
    // Detach stdio so a viewer or print helper never inherits or blocks the
    // desktop process's terminal streams.
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
        .spawn()
        .map(|_child| ())
        .map_err(|source| PlatformError::Spawn {
            program: label,
            source,
        })
}

/// Open `path` with the operating system's default application.
///
/// Spawns the helper without waiting so the UI frame is never blocked. The
/// process may exit immediately after handing the file to an already running
/// viewer instance; a spawn failure is reported as [`PlatformError::Spawn`].
#[cfg(target_arch = "wasm32")]
pub fn open_file(_path: &Path) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}

/// Open `path` with the operating system's default application.
///
/// Spawns the helper without waiting so the UI frame is never blocked. The
/// process may exit immediately after handing the file to an already running
/// viewer instance; a spawn failure is reported as [`PlatformError::Spawn`].
#[cfg(all(not(target_arch = "wasm32"), target_os = "macos"))]
pub fn open_file(path: &Path) -> Result<(), PlatformError> {
    let mut command = std::process::Command::new("open");
    command.arg(path);
    spawn_detached(command, "open")
}

/// Open `path` with the operating system's default application.
///
/// Spawns the helper without waiting so the UI frame is never blocked. The
/// process may exit immediately after handing the file to an already running
/// viewer instance; a spawn failure is reported as [`PlatformError::Spawn`].
#[cfg(all(not(target_arch = "wasm32"), target_os = "windows"))]
pub fn open_file(path: &Path) -> Result<(), PlatformError> {
    // `cmd /C start` would treat `&` and other characters that are legal in
    // file names as shell syntax, and would flash a console window.
    let mut command = std::process::Command::new("rundll32");
    command.arg("shell32.dll,ShellExec_RunDLL").arg(path);
    spawn_detached(command, "rundll32")
}

/// Open `path` with the operating system's default application.
///
/// Spawns the helper without waiting so the UI frame is never blocked. The
/// process may exit immediately after handing the file to an already running
/// viewer instance; a spawn failure is reported as [`PlatformError::Spawn`].
#[cfg(all(not(target_arch = "wasm32"), unix, not(target_os = "macos")))]
pub fn open_file(path: &Path) -> Result<(), PlatformError> {
    let mut command = std::process::Command::new("xdg-open");
    command.arg(path);
    spawn_detached(command, "xdg-open")
}

/// Open `path` with the operating system's default application.
///
/// Spawns the helper without waiting so the UI frame is never blocked. The
/// process may exit immediately after handing the file to an already running
/// viewer instance; a spawn failure is reported as [`PlatformError::Spawn`].
#[cfg(all(
    not(target_arch = "wasm32"),
    not(unix),
    not(target_os = "windows"),
    not(target_os = "macos")
))]
pub fn open_file(_path: &Path) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}

/// Submit `path` to the operating system's print queue.
///
/// On Unix and macOS this spawns `lp` with the exported PDF path. On Windows
/// it invokes the PowerShell `Print` shell verb with the path passed through
/// an environment variable to avoid quoting issues. WebAssembly and unknown
/// targets return [`PlatformError::Unsupported`]; callers should fall back to
/// [`open_file`] and report the exported path.
#[cfg(target_arch = "wasm32")]
pub fn print_file(_path: &Path) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}

/// Submit `path` to the operating system's print queue.
///
/// On Unix and macOS this spawns `lp` with the exported PDF path. On Windows
/// it invokes the PowerShell `Print` shell verb with the path passed through
/// an environment variable to avoid quoting issues. WebAssembly and unknown
/// targets return [`PlatformError::Unsupported`]; callers should fall back to
/// [`open_file`] and report the exported path.
#[cfg(all(not(target_arch = "wasm32"), unix))]
pub fn print_file(path: &Path) -> Result<(), PlatformError> {
    let mut command = std::process::Command::new("lp");
    command.arg(path);
    spawn_detached(command, "lp")
}

/// Submit `path` to the operating system's print queue.
///
/// On Unix and macOS this spawns `lp` with the exported PDF path. On Windows
/// it invokes the PowerShell `Print` shell verb with the path passed through
/// an environment variable to avoid quoting issues. WebAssembly and unknown
/// targets return [`PlatformError::Unsupported`]; callers should fall back to
/// [`open_file`] and report the exported path.
#[cfg(all(not(target_arch = "wasm32"), target_os = "windows"))]
pub fn print_file(path: &Path) -> Result<(), PlatformError> {
    use std::os::windows::process::CommandExt;

    let mut command = std::process::Command::new("powershell");
    command
        .args([
            "-NoProfile",
            "-Command",
            "Start-Process -FilePath $env:MATHCRAB_PDF -Verb Print",
        ])
        .env("MATHCRAB_PDF", path)
        .creation_flags(CREATE_NO_WINDOW);
    spawn_detached(command, "powershell")
}

/// Submit `path` to the operating system's print queue.
///
/// On Unix and macOS this spawns `lp` with the exported PDF path. On Windows
/// it invokes the PowerShell `Print` shell verb with the path passed through
/// an environment variable to avoid quoting issues. WebAssembly and unknown
/// targets return [`PlatformError::Unsupported`]; callers should fall back to
/// [`open_file`] and report the exported path.
#[cfg(all(not(target_arch = "wasm32"), not(unix), not(target_os = "windows")))]
pub fn print_file(_path: &Path) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn open_file_handles_shell_characters_in_the_path() {
        let dir = std::env::temp_dir().join(format!("mathcrab-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("beam & load (100%) é.cmd");
        std::fs::write(&script, "@echo opened> \"%~dp0opened.txt\"\r\n@exit\r\n").unwrap();

        open_file(&script).unwrap();

        let marker = dir.join("opened.txt");
        let deadline = Instant::now() + Duration::from_secs(20);
        while !marker.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let opened = marker.exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(opened, "the file was not opened");
    }
}
