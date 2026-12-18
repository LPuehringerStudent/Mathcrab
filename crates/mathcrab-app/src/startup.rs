//! Command-line startup options for the desktop shell.

use std::ffi::OsString;
use std::path::PathBuf;

/// Parsed startup options.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StartupOptions {
    /// Optional `.mcrab` path to open at startup.
    pub open: Option<PathBuf>,
}

/// Parse application arguments (excluding `argv[0]`).
///
/// Accepted forms:
/// - `--open <path.mcrab>`
/// - `--open=<path.mcrab>`
/// - a single positional `<path.mcrab>`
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
        let text = arg.to_string_lossy();
        if !positional_only && text == "--" {
            positional_only = true;
            continue;
        }
        if !positional_only && text == "--open" {
            let value = args
                .next()
                .ok_or_else(|| "missing path after --open".to_string())?;
            set_open(&mut open, PathBuf::from(value))?;
        } else if !positional_only && text.starts_with("--open=") {
            let value = &text["--open=".len()..];
            if value.is_empty() {
                return Err("missing path after --open=".to_string());
            }
            set_open(&mut open, PathBuf::from(value))?;
        } else if !positional_only && text.starts_with('-') && text != "-" {
            return Err(format!("unknown option {text:?}"));
        } else {
            set_open(&mut open, PathBuf::from(arg))?;
        }
    }

    Ok(StartupOptions { open })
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
}
