//! Command-line startup options for the desktop shell.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

/// Parsed startup options.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StartupOptions {
    /// Optional `.mcrab` or `.mcdx` path to open at startup.
    pub open: Option<PathBuf>,
}

/// Parse application arguments (excluding `argv[0]`).
///
/// Accepted forms:
/// - `--open <path.mcrab|path.mcdx>`
/// - `--open=<path.mcrab|path.mcdx>`
/// - a single positional `<path.mcrab|path.mcdx>`
///
/// Unknown flags and extra positional arguments return a usage message.
pub fn parse_args<I, S>(args: I) -> Result<StartupOptions, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut args = args.into_iter().map(Into::into);
    let mut open: Option<PathBuf> = None;
    let mut positional_only = false;

    while let Some(arg) = args.next() {
        if !positional_only && arg == "--" {
            positional_only = true;
            continue;
        }
        if !positional_only && arg == "--open" {
            let value = args
                .next()
                .ok_or_else(|| "missing path after --open".to_string())?;
            set_open(&mut open, PathBuf::from(value))?;
        } else if !positional_only && let Some(value) = open_equals_value(&arg) {
            if value.is_empty() {
                return Err("missing path after --open=".to_string());
            }
            set_open(&mut open, PathBuf::from(value))?;
        } else if !positional_only && arg.to_string_lossy().starts_with('-') && arg != "-" {
            return Err(format!("unknown option {:?}", arg.to_string_lossy()));
        } else {
            set_open(&mut open, PathBuf::from(arg))?;
        }
    }

    Ok(StartupOptions { open })
}

#[cfg(unix)]
fn open_equals_value(arg: &OsStr) -> Option<OsString> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    arg.as_bytes()
        .strip_prefix(b"--open=")
        .map(|rest| OsString::from_vec(rest.to_vec()))
}

#[cfg(windows)]
fn open_equals_value(arg: &OsStr) -> Option<OsString> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    const PREFIX: [u16; 7] = [
        b'-' as u16,
        b'-' as u16,
        b'o' as u16,
        b'p' as u16,
        b'e' as u16,
        b'n' as u16,
        b'=' as u16,
    ];
    let wide: Vec<u16> = arg.encode_wide().collect();
    wide.strip_prefix(&PREFIX)
        .map(|rest| OsString::from_wide(rest))
}

#[cfg(not(any(unix, windows)))]
fn open_equals_value(arg: &OsStr) -> Option<OsString> {
    arg.to_str()
        .and_then(|text| text.strip_prefix("--open="))
        .map(OsString::from)
}

fn set_open(open: &mut Option<PathBuf>, path: PathBuf) -> Result<(), String> {
    if open.is_some() {
        return Err("expected at most one worksheet path".to_string());
    }
    if path.as_os_str().is_empty() {
        return Err("worksheet path is empty".to_string());
    }
    *open = Some(path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_flag_and_positional() {
        let options = parse_args(["--open", "sample.mcrab"]).unwrap();
        assert_eq!(options.open, Some(PathBuf::from("sample.mcrab")));

        let options = parse_args(["--open=other.mcrab"]).unwrap();
        assert_eq!(options.open, Some(PathBuf::from("other.mcrab")));

        let options = parse_args(["first.mcrab"]).unwrap();
        assert_eq!(options.open, Some(PathBuf::from("first.mcrab")));

        let options = parse_args(Vec::<String>::new()).unwrap();
        assert_eq!(options.open, None);
    }

    #[test]
    fn rejects_unknown_flags_and_extra_paths() {
        assert!(parse_args(["--bogus"]).is_err());
        assert!(parse_args(["--open"]).is_err());
        assert!(parse_args(["--open="]).is_err());
        assert!(parse_args(["a.mcrab", "b.mcrab"]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn preserves_non_utf8_open_equals_path() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let raw = b"/tmp/sheet-\xff.mcrab".to_vec();
        let mut arg = OsString::from("--open=");
        arg.push(OsString::from_vec(raw.clone()));
        let options = parse_args([arg]).unwrap();
        assert_eq!(options.open.unwrap().as_os_str().as_bytes(), raw);
    }
}
