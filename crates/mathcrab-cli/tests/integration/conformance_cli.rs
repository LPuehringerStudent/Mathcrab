//! TP-08 CLI conformance test suite (`docs/specs/cli.md`).
//!
//! Supplements `tests/cli.rs` and crate unit tests without duplicating them,
//! focusing on argument boundaries, case-insensitive extension detection,
//! legacy text semantics, region reading order and failure continuation,
//! strict JSON schema/escaping/determinism checks, full exit-code matrix,
//! `convert` integrity, hostile inputs, and deep recursion on the 16 MiB stack.

use std::collections::{BTreeMap, BTreeSet};
#[cfg(unix)]
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use mathcrab_core::{BinOp, CompareOp, Expr, Statement};
use mathcrab_document::{Page, Position, RegionKind, Worksheet, read_mcdx_bytes, to_mcrab_string};

// ---------------------------------------------------------------------------
// Process & deterministic tempdir helpers (no wall-clock dependence)
// ---------------------------------------------------------------------------

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let pid = std::process::id();
        loop {
            let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("mathcrab-tp08-{label}-{pid}-{id}"));
            match fs::create_dir(&path) {
                Ok(()) => return Self { path },
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create temp directory {}: {error}", path.display()),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path.join(name);
        fs::write(&path, contents).expect("write temp file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn mathcrab(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mathcrab"))
        .args(args)
        .output()
        .expect("run mathcrab binary")
}

fn mathcrab_in_dir(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mathcrab"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run mathcrab binary in temp dir")
}

#[cfg(unix)]
fn mathcrab_os(args: &[OsString]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mathcrab"))
        .args(args)
        .output()
        .expect("run mathcrab binary with OsString args")
}

fn exit_code(output: &Output) -> i32 {
    output
        .status
        .code()
        .expect("mathcrab was terminated by a signal")
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("stdout must be valid UTF-8")
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn utf8_path(path: &Path) -> &str {
    path.to_str().expect("temp path is valid UTF-8")
}

fn expected_line(input: &str, display: &str) -> String {
    format!("{input:<40} → {display}\n")
}

fn assert_no_panic(output: &Output, context: &str) {
    let stderr = stderr_text(output);
    assert!(
        !stderr.contains("panicked") && !stderr.contains("RUST_BACKTRACE"),
        "{context}: process panicked: stderr={stderr}"
    );
}

// ---------------------------------------------------------------------------
// Strict RFC 8259 JSON parser for schema and escaping conformance checks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum JsonValue {
    Null,
    Bool(bool),
    Number { raw: String, value: f64 },
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    fn as_object(&self) -> &BTreeMap<String, JsonValue> {
        match self {
            Self::Object(map) => map,
            other => panic!("expected JSON object, got {other:?}"),
        }
    }

    fn as_array(&self) -> &[JsonValue] {
        match self {
            Self::Array(items) => items,
            other => panic!("expected JSON array, got {other:?}"),
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::String(s) => s,
            other => panic!("expected JSON string, got {other:?}"),
        }
    }

    fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            other => panic!("expected JSON bool, got {other:?}"),
        }
    }

    fn as_f64(&self) -> f64 {
        match self {
            Self::Number { value, .. } => *value,
            other => panic!("expected JSON number, got {other:?}"),
        }
    }

    fn as_u64(&self) -> u64 {
        match self {
            Self::Number { raw, .. } => raw
                .parse::<u64>()
                .unwrap_or_else(|e| panic!("expected JSON integer, got {raw:?}: {e}")),
            other => panic!("expected JSON integer, got {other:?}"),
        }
    }

    fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn parse_all(mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let value = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(format!("trailing bytes at offset {}", self.pos));
        }
        Ok(value)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'n') => self.parse_literal(b"null", JsonValue::Null),
            Some(b't') => self.parse_literal(b"true", JsonValue::Bool(true)),
            Some(b'f') => self.parse_literal(b"false", JsonValue::Bool(false)),
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b'[') => self.parse_array(),
            Some(b'{') => self.parse_object(),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            Some(other) => Err(format!(
                "unexpected byte 0x{other:02x} at offset {}",
                self.pos
            )),
            None => Err("unexpected EOF".to_string()),
        }
    }

    fn parse_literal(&mut self, lit: &[u8], val: JsonValue) -> Result<JsonValue, String> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err(format!("invalid literal at offset {}", self.pos))
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("expected '\"' at offset {}", self.pos));
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = self
                        .peek()
                        .ok_or_else(|| "unterminated escape sequence".to_string())?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            let ch = char::from_u32(u32::from(code))
                                .ok_or_else(|| format!("invalid unicode scalar \\u{code:04x}"))?;
                            out.push(ch);
                        }
                        other => {
                            return Err(format!("invalid escape \\x{other:02x}"));
                        }
                    }
                }
                0x00..=0x1F => {
                    return Err(format!(
                        "unescaped control byte 0x{b:02x} in JSON string at offset {}",
                        self.pos
                    ));
                }
                _ => {
                    let rest = std::str::from_utf8(&self.bytes[self.pos..])
                        .map_err(|e| format!("invalid UTF-8 in JSON string: {e}"))?;
                    let ch = rest.chars().next().expect("non-empty UTF-8 slice");
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
        Err("unterminated JSON string".to_string())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err("truncated \\uXXXX escape".to_string());
        }
        let s = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
            .map_err(|e| format!("invalid hex escape: {e}"))?;
        let value =
            u16::from_str_radix(s, 16).map_err(|e| format!("invalid hex escape '{s}': {e}"))?;
        self.pos += 4;
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid number at offset {start}")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("missing fraction digits at offset {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("missing exponent digits at offset {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let raw = std::str::from_utf8(&self.bytes[start..self.pos])
            .expect("ASCII number bytes")
            .to_string();
        let value = raw
            .parse::<f64>()
            .map_err(|e| format!("invalid float '{raw}': {e}"))?;
        if !value.is_finite() {
            return Err(format!("non-finite JSON number '{raw}'"));
        }
        Ok(JsonValue::Number { raw, value })
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err(format!("expected ',' or ']' at offset {}", self.pos)),
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!(
                    "expected ':' after key '{key}' at offset {}",
                    self.pos
                ));
            }
            self.pos += 1;
            let value = self.parse_value()?;
            if map.insert(key.clone(), value).is_some() {
                return Err(format!("duplicate JSON object key '{key}'"));
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => return Err(format!("expected ',' or '}}' at offset {}", self.pos)),
            }
        }
    }
}

/// Assert compact single-line JSON terminated by exactly one `\n`, then parse
/// strictly according to RFC 8259 (rejecting duplicate keys and control chars).
fn parse_cli_json_stdout(output: &Output, context: &str) -> JsonValue {
    let raw = stdout_text(output);
    assert!(
        raw.ends_with('\n'),
        "{context}: JSON stdout must end with a trailing newline: {raw:?}"
    );
    let line = &raw[..raw.len() - 1];
    assert!(
        !line.contains('\n') && !line.contains('\r'),
        "{context}: JSON stdout must be compact single-line JSON: {raw:?}"
    );
    JsonParser::new(line)
        .parse_all()
        .unwrap_or_else(|e| panic!("{context}: invalid JSON stdout ({e}): {line:?}"))
}

fn assert_object_keys(obj: &BTreeMap<String, JsonValue>, expected: &[&str], context: &str) {
    let actual_set: BTreeSet<&str> = obj.keys().map(String::as_str).collect();
    let expected_set: BTreeSet<&str> = expected.iter().copied().collect();
    assert_eq!(
        actual_set, expected_set,
        "{context}: JSON object keys mismatch"
    );
}

fn assert_approx_eq(actual: f64, expected: f64, tol: f64, context: &str) {
    let diff = (actual - expected).abs();
    assert!(
        diff <= tol,
        "{context}: expected {expected} +/- {tol}, got {actual} (diff={diff})"
    );
}

// ---------------------------------------------------------------------------
// Synthetic `.mcdx` ZIP fixture builders (no external deps)
// ---------------------------------------------------------------------------

fn worksheet_xml(regions: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.mathsoft.com/worksheet50"
           xmlns:ml="http://schemas.mathsoft.com/math50">
  <regions>{regions}</regions>
</worksheet>
"#
    )
}

fn mcdx_bytes(xml: &str) -> Vec<u8> {
    stored_zip(&[("mathcad/worksheet.xml", xml.as_bytes())])
}

fn mcdx_with_regions(regions: &str) -> Vec<u8> {
    mcdx_bytes(&worksheet_xml(regions))
}

fn single_region_mcdx(val: &str) -> Vec<u8> {
    mcdx_with_regions(&format!(
        r#"<region region-id="0" top="10" left="20">
             <math><ml:eval><ml:real>{val}</ml:real></ml:eval></math>
           </region>"#
    ))
}

fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;

        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0x0021);
        push_u32(&mut out, crc);
        push_u32(&mut out, size);
        push_u32(&mut out, size);
        push_u16(&mut out, name_bytes.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0x0021);
        push_u32(&mut central, crc);
        push_u32(&mut central, size);
        push_u32(&mut central, size);
        push_u16(&mut central, name_bytes.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, offset);
        central.extend_from_slice(name_bytes);
    }

    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, entries.len() as u16);
    push_u16(&mut out, entries.len() as u16);
    push_u32(&mut out, central_size);
    push_u32(&mut out, central_offset);
    push_u16(&mut out, 0);
    out
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

// ---------------------------------------------------------------------------
// 1. Argument parser boundaries
// ---------------------------------------------------------------------------

#[test]
fn arg_boundaries_help_and_version_extra_args_and_short_flags() {
    // Top-level help/version with extra args must fail with usage error (exit 2).
    for args in [
        &["--help", "extra"][..],
        &["-h", "extra"][..],
        &["--version", "extra"][..],
        &["-V", "extra"][..],
    ] {
        let out = mathcrab(args);
        assert_eq!(exit_code(&out), 2, "args={args:?}");
        assert_eq!(stdout_text(&out), "", "args={args:?}");
        let stderr = stderr_text(&out);
        assert!(stderr.contains("error: "), "args={args:?} stderr={stderr}");
        assert!(
            stderr.contains("unexpected argument 'extra'"),
            "args={args:?} stderr={stderr}"
        );
        assert!(
            stderr.contains("usage: mathcrab"),
            "args={args:?} stderr={stderr}"
        );
    }

    // Subcommand short `-h` prints full help and exits 0.
    for args in [
        &["run", "-h"][..],
        &["import", "-h"][..],
        &["check", "-h"][..],
        &["convert", "-h"][..],
    ] {
        let out = mathcrab(args);
        assert_eq!(exit_code(&out), 0, "args={args:?}");
        assert_eq!(stderr_text(&out), "", "args={args:?}");
        assert!(
            stdout_text(&out).contains("Usage:"),
            "args={args:?} stdout={}",
            stdout_text(&out)
        );
    }

    // Subcommand `--version` / `-V` is rejected as an unknown option (exit 2).
    for args in [
        &["run", "--version"][..],
        &["check", "-V"][..],
        &["import", "--version"][..],
        &["convert", "-V"][..],
    ] {
        let out = mathcrab(args);
        assert_eq!(exit_code(&out), 2, "args={args:?}");
        assert_eq!(stdout_text(&out), "", "args={args:?}");
        assert!(stderr_text(&out).contains("unknown option"));
        assert!(stderr_text(&out).contains("usage: mathcrab"));
    }
}

#[test]
fn arg_boundaries_flag_ordering_and_format_forms() {
    let temp = TempDir::new("flag-order");
    let txt = temp.write("calc.txt", "2 + 3 =\n");
    let txt_str = utf8_path(&txt);
    let mcdx = temp.write("calc.bin", single_region_mcdx("7"));
    let mcdx_str = utf8_path(&mcdx);

    // Options after positional path, repeated `--format` (last wins), `--format=json` & split form.
    for args in [
        vec!["run", txt_str, "--format=json"],
        vec!["run", "--format", "text", "--format=json", txt_str],
        vec!["run", txt_str, "--format", "json"],
    ] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 0, "args={args:?}");
        let json = parse_cli_json_stdout(&out, &format!("{args:?}"));
        let obj = json.as_object();
        assert!(obj["ok"].as_bool());
        assert_eq!(obj["command"].as_str(), "run");
        assert_eq!(obj["source_kind"].as_str(), "text");
    }

    // `import` accepts `--mcdx` and options in any order.
    for args in [
        vec!["import", "--mcdx", "--format=json", mcdx_str],
        vec!["import", mcdx_str, "--format", "json", "--mcdx"],
        vec!["run", mcdx_str, "--mcdx", "--format=json"],
    ] {
        let out = mathcrab(&args);
        assert_eq!(
            exit_code(&out),
            0,
            "args={args:?} stderr={}",
            stderr_text(&out)
        );
        let json = parse_cli_json_stdout(&out, &format!("{args:?}"));
        let obj = json.as_object();
        assert!(obj["ok"].as_bool());
        assert_eq!(obj["source_kind"].as_str(), "mcdx");
        assert_eq!(obj["results"].as_array().len(), 1);
    }

    // `check` accepts options before/after path.
    let out = mathcrab(&["check", mcdx_str, "--format=json", "--mcdx"]);
    assert_eq!(exit_code(&out), 0);
    let json = parse_cli_json_stdout(&out, "check flags after path");
    assert_eq!(json.as_object()["command"].as_str(), "check");
    assert_eq!(json.as_object()["source_kind"].as_str(), "mcdx");
    assert_eq!(json.as_object()["checked"].as_u64(), 1);

    let out = mathcrab(&["check", "--mcdx", mcdx_str, "--format", "text"]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), "ok: 1 region\n");

    // `convert` flag ordering: flags between paths, after paths, repeated `--format`.
    let out1 = temp.path().join("a.mcrab");
    let out2 = temp.path().join("b.mcrab");
    let out = mathcrab(&[
        "convert",
        mcdx_str,
        "--force",
        utf8_path(&out1),
        "--format=json",
    ]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    let json = parse_cli_json_stdout(&out, "convert interleaved flags");
    assert!(json.as_object()["ok"].as_bool());
    assert_eq!(json.as_object()["regions"].as_u64(), 1);

    let out = mathcrab(&[
        "convert",
        "--format=text",
        "--format",
        "json",
        mcdx_str,
        utf8_path(&out2),
        "--force",
    ]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    let json = parse_cli_json_stdout(&out, "convert repeated format");
    assert!(json.as_object()["ok"].as_bool());
}

#[test]
fn arg_boundaries_end_of_options_and_dash_paths() {
    let temp = TempDir::new("dash-paths");
    temp.write("-dash.txt", "10 + 5 =\n");
    temp.write("--double-dash.txt", "20 + 2 =\n");
    temp.write("-", "3 * 4 =\n");
    temp.write("-in.mcdx", single_region_mcdx("9"));

    // `--` ends option parsing for `run`, `check`, `import`, `convert`.
    let out = mathcrab_in_dir(temp.path(), &["run", "--", "-dash.txt"]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), expected_line("10 + 5 =", "15"));

    let out = mathcrab_in_dir(temp.path(), &["check", "--", "--double-dash.txt"]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), "ok: 1 statement\n");

    let out = mathcrab_in_dir(temp.path(), &["import", "--", "-in.mcdx"]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), "region 0 (87, 79.5) → 9\n");

    let out = mathcrab_in_dir(
        temp.path(),
        &["convert", "--format=json", "--", "-in.mcdx", "-out.mcrab"],
    );
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert!(temp.path().join("-out.mcrab").exists());
    let json = parse_cli_json_stdout(&out, "convert dash paths");
    assert_eq!(json.as_object()["input"].as_str(), "-in.mcdx");
    assert_eq!(json.as_object()["output"].as_str(), "-out.mcrab");

    // Bare `-` is treated as a positional file path by subcommands.
    let out = mathcrab_in_dir(temp.path(), &["run", "-"]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), expected_line("3 * 4 =", "12"));

    let out = mathcrab_in_dir(temp.path(), &["check", "-"]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), "ok: 1 statement\n");

    // When `-` does not exist in cwd, `run -` fails with exit 3 (I/O), not exit 2 (usage).
    let empty_dir = TempDir::new("no-dash-file");
    let out = mathcrab_in_dir(empty_dir.path(), &["run", "-"]);
    assert_eq!(exit_code(&out), 3, "stderr={}", stderr_text(&out));
    assert!(stderr_text(&out).contains("cannot read"));

    // `--` followed by `--help` treats `--help` as a file path, not the help flag.
    let out = mathcrab_in_dir(empty_dir.path(), &["run", "--", "--help"]);
    assert_eq!(exit_code(&out), 3, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), "");
    assert!(stderr_text(&out).contains("cannot read"));

    // Top-level legacy invocation rejects leading `-` (including bare `-` and `--`).
    for flag in ["-", "--"] {
        let out = mathcrab_in_dir(temp.path(), &[flag]);
        assert_eq!(exit_code(&out), 2, "flag={flag}");
        assert_eq!(stdout_text(&out), "");
        assert!(stderr_text(&out).contains("unknown option"));
        assert!(stderr_text(&out).contains("usage: mathcrab"));
    }
}

#[test]
fn arg_boundaries_missing_and_invalid_values_exit_2() {
    let temp = TempDir::new("bad-usage");
    let file = temp.write("a.txt", "1 =\n");
    let file_str = utf8_path(&file);
    let mcdx = temp.write("a.mcdx", single_region_mcdx("1"));
    let mcdx_str = utf8_path(&mcdx);
    let mcrab_out = temp.path().join("out.mcrab");
    let mcrab_out_str = utf8_path(&mcrab_out);
    let no_ext = temp.path().join("out");
    let bad_suffix = temp.path().join("out.mcrab.bak");
    let dot_mcrab = temp.path().join(".mcrab");

    let cases: Vec<(Vec<&str>, &str)> = vec![
        (vec!["import"], "missing worksheet path for 'import'"),
        (vec!["import", "--format"], "requires a value"),
        (
            vec!["import", "--format=", mcdx_str],
            "invalid --format value ''",
        ),
        (
            vec!["import", "--format=xml", mcdx_str],
            "invalid --format value 'xml'",
        ),
        (
            vec!["import", mcdx_str, file_str],
            "unexpected extra argument",
        ),
        (
            vec!["import", "--force", mcdx_str],
            "unknown option '--force'",
        ),
        (vec!["check", "--format"], "requires a value"),
        (
            vec!["check", "--format=", file_str],
            "invalid --format value ''",
        ),
        (
            vec!["check", "--format=yaml", file_str],
            "invalid --format value 'yaml'",
        ),
        (
            vec!["check", file_str, mcdx_str],
            "unexpected extra argument",
        ),
        (
            vec!["check", "--force", file_str],
            "unknown option '--force'",
        ),
        (
            vec!["run", "--format=", file_str],
            "invalid --format value ''",
        ),
        (vec!["run", "--force", file_str], "unknown option '--force'"),
        (
            vec!["convert", "--force"],
            "missing input path for 'convert'",
        ),
        (
            vec!["convert", "--force", mcdx_str],
            "missing output path for 'convert'",
        ),
        (
            vec!["convert", "--format=", mcdx_str, mcrab_out_str],
            "invalid --format value ''",
        ),
        (
            vec!["convert", "--format=xml", mcdx_str, mcrab_out_str],
            "invalid --format value 'xml'",
        ),
        (
            vec!["convert", mcdx_str, utf8_path(&no_ext)],
            "must have a .mcrab extension",
        ),
        (
            vec!["convert", mcdx_str, utf8_path(&bad_suffix)],
            "must have a .mcrab extension",
        ),
        (
            vec!["convert", mcdx_str, utf8_path(&dot_mcrab)],
            "must have a .mcrab extension",
        ),
    ];

    for (args, expected) in cases {
        let out = mathcrab(&args);
        assert_eq!(
            exit_code(&out),
            2,
            "args={args:?} stderr={}",
            stderr_text(&out)
        );
        assert_eq!(stdout_text(&out), "", "args={args:?}");
        let stderr = stderr_text(&out);
        assert!(stderr.contains("error: "), "args={args:?} stderr={stderr}");
        assert!(stderr.contains(expected), "args={args:?} stderr={stderr}");
        assert!(
            stderr.contains("usage: mathcrab"),
            "args={args:?} stderr={stderr}"
        );
        assert_no_panic(&out, &format!("{args:?}"));
    }
}

#[cfg(unix)]
#[test]
fn arg_boundaries_non_utf8_args_unix() {
    use std::os::unix::ffi::OsStringExt;

    let temp = TempDir::new("non-utf8-args");
    let valid_txt = temp.write("ok.txt", "1 + 1 =\n");
    let bad_utf8 = OsString::from_vec(vec![0xff, 0xfe, b'x']);

    // `-e` requires valid UTF-8 expression -> exit 2.
    let out = mathcrab_os(&[OsString::from("-e"), bad_utf8.clone()]);
    assert_eq!(exit_code(&out), 2);
    assert_eq!(stdout_text(&out), "");
    assert!(stderr_text(&out).contains("not valid UTF-8"));
    assert!(stderr_text(&out).contains("usage: mathcrab"));

    // `--format` value must be valid UTF-8 -> exit 2.
    for args in [
        vec![
            OsString::from("run"),
            OsString::from("--format"),
            bad_utf8.clone(),
            valid_txt.as_os_str().to_os_string(),
        ],
        vec![
            OsString::from("convert"),
            OsString::from("--format"),
            bad_utf8.clone(),
            OsString::from("in.mcdx"),
            OsString::from("out.mcrab"),
        ],
    ] {
        let out = mathcrab_os(&args);
        assert_eq!(exit_code(&out), 2, "args={args:?}");
        assert_eq!(stdout_text(&out), "", "args={args:?}");
        assert!(stderr_text(&out).contains("not valid UTF-8"));
        assert!(stderr_text(&out).contains("usage: mathcrab"));
    }

    // Non-UTF-8 missing path is accepted as a path argument and fails at I/O (exit 3), never panics.
    let missing_non_utf8 = temp
        .path()
        .join(OsString::from_vec(vec![b'm', 0xff, b'.', b't']));
    let out = mathcrab_os(&[missing_non_utf8.as_os_str().to_os_string()]);
    assert_eq!(exit_code(&out), 3);
    assert_no_panic(&out, "legacy missing non-UTF-8 path");

    // Non-UTF-8 existing text file path can be opened and evaluated cleanly.
    // APFS rejects invalid UTF-8 byte sequences in filenames, so this part is
    // only meaningful on Unix filesystems that allow arbitrary bytes.
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let existing_non_utf8 = temp
            .path()
            .join(OsString::from_vec(vec![b'f', 0xfe, b'.', b't', b'x', b't']));
        fs::write(&existing_non_utf8, b"6 * 7 =\n").expect("write non-utf8 filename");
        let out = mathcrab_os(&[
            OsString::from("run"),
            existing_non_utf8.as_os_str().to_os_string(),
        ]);
        assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
        assert_eq!(stdout_text(&out), expected_line("6 * 7 =", "42"));
    }
}

// ---------------------------------------------------------------------------
// 2. Case-insensitive extension detection & overrides
// ---------------------------------------------------------------------------

#[test]
fn extension_detection_case_insensitive_and_overrides() {
    let temp = TempDir::new("ext-detect");

    let mut ws = Worksheet::new("Ext");
    ws.add(
        Position { x: 10.0, y: 10.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(42.0))),
    );
    let canonical_mcrab = to_mcrab_string(&ws).unwrap();
    let mcdx_raw = single_region_mcdx("42");

    // `.mcrab`, `.MCRAB`, `.McRaB` via legacy `<file>`, `run`, `check`.
    for name in ["lower.mcrab", "UPPER.MCRAB", "Mixed.McRaB"] {
        let p = temp.write(name, &canonical_mcrab);
        let p_str = utf8_path(&p);

        let out = mathcrab(&[p_str]);
        assert_eq!(exit_code(&out), 0, "legacy {name}");
        assert_eq!(
            stdout_text(&out),
            "region 0 (10, 10) → 42\n",
            "legacy {name}"
        );

        let out = mathcrab(&["run", "--format=json", p_str]);
        assert_eq!(exit_code(&out), 0, "run {name}");
        let json = parse_cli_json_stdout(&out, name);
        assert_eq!(json.as_object()["source_kind"].as_str(), "mcrab");

        let out = mathcrab(&["check", "--format=json", p_str]);
        assert_eq!(exit_code(&out), 0, "check {name}");
        let json = parse_cli_json_stdout(&out, name);
        assert_eq!(json.as_object()["source_kind"].as_str(), "mcrab");
    }

    // `.mcdx`, `.MCDX`, `.McDx` via `run`, `check`, `import`.
    for name in ["lower.mcdx", "UPPER.MCDX", "Mixed.McDx"] {
        let p = temp.write(name, &mcdx_raw);
        let p_str = utf8_path(&p);

        for sub in ["run", "check", "import"] {
            let out = mathcrab(&[sub, "--format=json", p_str]);
            assert_eq!(
                exit_code(&out),
                0,
                "{sub} {name}: stderr={}",
                stderr_text(&out)
            );
            let json = parse_cli_json_stdout(&out, &format!("{sub} {name}"));
            assert_eq!(json.as_object()["source_kind"].as_str(), "mcdx");
        }
    }

    // Extensionless and arbitrary extensions default to `text`.
    for name in ["worksheet", "calc.math", "notes.mc", "UPPER.TXT"] {
        let p = temp.write(name, "1 + 2 =\n");
        let p_str = utf8_path(&p);
        for sub in ["run", "check"] {
            let out = mathcrab(&[sub, "--format=json", p_str]);
            assert_eq!(exit_code(&out), 0, "{sub} {name}");
            let json = parse_cli_json_stdout(&out, &format!("{sub} {name}"));
            assert_eq!(json.as_object()["source_kind"].as_str(), "text");
        }
    }

    // `--mcdx` override wins over `.mcrab` and `.txt` in both `run` and `check`.
    let mcrab_file = temp.write("forced.mcrab", &canonical_mcrab);
    let txt_file = temp.write("forced.txt", "1 + 2 =\n");
    for path in [&mcrab_file, &txt_file] {
        let p_str = utf8_path(path);
        for sub in ["run", "check"] {
            let out = mathcrab(&[sub, "--mcdx", "--format=json", p_str]);
            assert_eq!(exit_code(&out), 4, "{sub} --mcdx {p_str}");
            let json = parse_cli_json_stdout(&out, &format!("{sub} --mcdx {p_str}"));
            assert_eq!(json.as_object()["source_kind"].as_str(), "mcdx");
            assert!(!json.as_object()["ok"].as_bool());
        }
        // `import` always forces `.mcdx` regardless of extension.
        let out = mathcrab(&["import", "--format=json", p_str]);
        assert_eq!(exit_code(&out), 4, "import {p_str}");
        let json = parse_cli_json_stdout(&out, &format!("import {p_str}"));
        assert_eq!(json.as_object()["source_kind"].as_str(), "mcdx");
    }

    // Legacy `mathcrab <file.mcdx>` does NOT invoke `.mcdx` importer; binary zip fails UTF-8 text read with exit 3.
    let mcdx_path = temp.write("legacy.mcdx", &mcdx_raw);
    let out = mathcrab(&[utf8_path(&mcdx_path)]);
    assert_eq!(exit_code(&out), 3, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), "");
    assert!(stderr_text(&out).contains("not valid UTF-8"));

    // `convert` accepts arbitrary input extension and case-insensitive `.mcrab` output extension.
    let bin_input = temp.write("raw.bin", &mcdx_raw);
    for out_name in ["upper-out.MCRAB", "mixed-out.McRaB"] {
        let out_path = temp.path().join(out_name);
        let out = mathcrab(&["convert", utf8_path(&bin_input), utf8_path(&out_path)]);
        assert_eq!(
            exit_code(&out),
            0,
            "{out_name}: stderr={}",
            stderr_text(&out)
        );
        assert!(out_path.exists());
    }
}

// ---------------------------------------------------------------------------
// 3. Legacy text evaluation behavior & `-e` formatting
// ---------------------------------------------------------------------------

#[test]
fn legacy_text_trim_crlf_comments_and_exact_line_numbers() {
    let temp = TempDir::new("text-lines");
    // Line 1: empty
    // Line 2: whitespace only
    // Line 3: # comment
    // Line 4: indented # comment
    // Line 5: trimmed valid definition (with CRLF)
    // Line 6: blank
    // Line 7: undefined variable error
    // Line 8: # another comment
    // Line 9: parse error
    // Line 10: valid evaluation referencing line 5
    let src = "\r\n   \t  \r\n# top comment\r\n   # indented comment\r\n   x := 11   \t\r\n\r\n  nope + 1  \r\n# mid comment\r\n  1 + * 2  \r\n  x * 2 =  \r\n";
    let path = temp.write("crlf.txt", src);
    let path_str = utf8_path(&path);

    let expected_stdout = [
        expected_line("x := 11", "11"),
        expected_line("x * 2 =", "22"),
    ]
    .concat();

    for args in [vec![path_str], vec!["run", path_str]] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 1, "args={args:?}");
        assert_eq!(stdout_text(&out), expected_stdout, "args={args:?}");
        let stderr = stderr_text(&out);
        let err_lines: Vec<&str> = stderr.lines().collect();
        assert_eq!(err_lines.len(), 2, "stderr={stderr}");
        assert!(
            err_lines[0].starts_with("line 7: ") && err_lines[0].contains("nope"),
            "err_lines[0]={}",
            err_lines[0]
        );
        assert!(
            err_lines[1].starts_with("line 9: ") && err_lines[1].contains("parse error"),
            "err_lines[1]={}",
            err_lines[1]
        );
    }

    // JSON reports exact trimmed `input` and 1-based `line` numbers.
    let out = mathcrab(&["run", "--format=json", path_str]);
    assert_eq!(exit_code(&out), 1);
    let json = parse_cli_json_stdout(&out, "crlf json");
    let obj = json.as_object();
    assert!(!obj["ok"].as_bool());
    let results = obj["results"].as_array();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].as_object()["line"].as_u64(), 5);
    assert_eq!(results[0].as_object()["input"].as_str(), "x := 11");
    assert_eq!(results[1].as_object()["line"].as_u64(), 10);
    assert_eq!(results[1].as_object()["input"].as_str(), "x * 2 =");

    let errors = obj["errors"].as_array();
    assert_eq!(errors.len(), 2);
    assert_eq!(errors[0].as_object()["line"].as_u64(), 7);
    assert_eq!(errors[0].as_object()["input"].as_str(), "nope + 1");
    assert_eq!(errors[1].as_object()["line"].as_u64(), 9);
    assert_eq!(errors[1].as_object()["input"].as_str(), "1 + * 2");
}

#[test]
fn legacy_text_accumulated_env_across_parse_and_eval_errors() {
    let temp = TempDir::new("env-across-errors");
    let path = temp.write(
        "accum.txt",
        "base := 10\nbroken := nope + 1\nbad (\nderived := base * 3\nderived + 5 =\n",
    );
    let path_str = utf8_path(&path);
    let expected_stdout = [
        expected_line("base := 10", "10"),
        expected_line("derived := base * 3", "30"),
        expected_line("derived + 5 =", "35"),
    ]
    .concat();

    for args in [vec![path_str], vec!["run", path_str]] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 1, "args={args:?}");
        assert_eq!(stdout_text(&out), expected_stdout, "args={args:?}");
        let stderr = stderr_text(&out);
        assert!(stderr.contains("line 2:"), "stderr={stderr}");
        assert!(stderr.contains("line 3:"), "stderr={stderr}");
    }

    let out = mathcrab(&["run", "--format=json", path_str]);
    assert_eq!(exit_code(&out), 1);
    let json = parse_cli_json_stdout(&out, "env across errors json");
    assert_eq!(json.as_object()["results"].as_array().len(), 3);
    assert_eq!(
        json.as_object()["results"].as_array()[2].as_object()["value"].as_f64(),
        35.0
    );
    assert_eq!(json.as_object()["errors"].as_array().len(), 2);
}

#[test]
fn eval_flag_identity_spacing_and_display_edge_cases() {
    // Leading/trailing whitespace is trimmed.
    let out = mathcrab(&["-e", "   2 + 3   "]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), expected_line("2 + 3", "5"));
    assert_eq!(stderr_text(&out), "");

    // Empty or comment-only `-e` exits 0 with no output.
    for expr in ["", "   ", "# comment only"] {
        let out = mathcrab(&["-e", expr]);
        assert_eq!(exit_code(&out), 0, "expr={expr:?}");
        assert_eq!(stdout_text(&out), "", "expr={expr:?}");
        assert_eq!(stderr_text(&out), "", "expr={expr:?}");
    }

    // Long expression (>40 chars) is never truncated and still separates with ` → `.
    let long_expr = "1 + 2 + 3 + 4 + 5 + 6 + 7 + 8 + 9 + 10 + 11 + 12";
    assert!(long_expr.len() > 40);
    let out = mathcrab(&["-e", long_expr]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), format!("{long_expr} → 78\n"));

    // Short expression (<40 chars) pads to width 40 before ` → `.
    let out = mathcrab(&["-e", "1"]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), format!("{:<40} → 1\n", "1"));

    // Display edge cases: Unicode identifier, booleans, escaped strings, pure imaginary.
    for (expr, expected) in [
        ("α := 7", "7"),
        ("2 > 5", "false"),
        ("\"a\\\"b\"", "\"a\\\"b\""),
        ("0 + 1i", "i"),
    ] {
        let out = mathcrab(&["-e", expr]);
        assert_eq!(
            exit_code(&out),
            0,
            "expr={expr} stderr={}",
            stderr_text(&out)
        );
        assert_eq!(
            stdout_text(&out),
            expected_line(expr, expected),
            "expr={expr}"
        );
        assert_eq!(stderr_text(&out), "");
    }
}

// ---------------------------------------------------------------------------
// 4. Region reading order, failure continuation, singular/plural summaries
// ---------------------------------------------------------------------------

#[test]
fn region_reading_order_multipage_same_y_and_text_skipping() {
    let temp = TempDir::new("reading-order");

    // Multi-page `.mcrab`: page 0 executes completely before page 1 even if
    // page 1 has smaller `y`. Within a page, same `y` ties break by `x`.
    let mut ws = Worksheet::new("Multipage reading order");
    let page1 = ws.add_page(Page::default()).expect("add second page");

    // Page 1, y=10 (added first, must run LAST after page 0 y=500).
    let r_page1 = ws.add(
        Position { x: 12.5, y: 33.25 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("b".to_string())),
            rhs: Box::new(Expr::Number(2.0)),
        })),
    );
    assert!(ws.set_region_page(r_page1, page1));

    // Page 1 text region (must be skipped).
    let r_p1_text = ws.add(
        Position { x: 0.0, y: 1.0 },
        RegionKind::Text("Page 1 heading".to_string()),
    );
    assert!(ws.set_region_page(r_p1_text, page1));

    // Page 0, y=500: b := a + 6 (must run after y=100 row).
    let r_b = ws.add(
        Position { x: 0.0, y: 500.0 },
        RegionKind::Math(Statement::Define {
            name: "b".to_string(),
            expr: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Ident("a".to_string())),
                rhs: Box::new(Expr::Number(6.0)),
            },
        }),
    );

    // Page 0, y=100, x=50: evaluates a + 1 (added BEFORE x=10, must run AFTER x=10).
    let r_a_use = ws.add(
        Position { x: 50.0, y: 100.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("a".to_string())),
            rhs: Box::new(Expr::Number(1.0)),
        })),
    );

    // Page 0, y=100, x=10: defines a := 4 (must run FIRST among math regions).
    let r_a_def = ws.add(
        Position { x: 10.0, y: 100.0 },
        RegionKind::Math(Statement::Define {
            name: "a".to_string(),
            expr: Expr::Number(4.0),
        }),
    );

    // Page 0 text region (must be skipped).
    ws.add(
        Position { x: 0.0, y: 5.0 },
        RegionKind::Text("Page 0 heading".to_string()),
    );

    let mcrab_path = temp.write("multipage.mcrab", to_mcrab_string(&ws).unwrap());
    let mcrab_str = utf8_path(&mcrab_path);

    let out = mathcrab(&["run", mcrab_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(
        stdout_text(&out),
        format!(
            "region {r_a_def} (10, 100) → 4\n\
             region {r_a_use} (50, 100) → 5\n\
             region {r_b} (0, 500) → 10\n\
             region {r_page1} (12.5, 33.25) → 20\n"
        )
    );

    let out = mathcrab(&["run", "--format=json", mcrab_str]);
    assert_eq!(exit_code(&out), 0);
    let json = parse_cli_json_stdout(&out, "multipage json");
    let results = json.as_object()["results"].as_array();
    assert_eq!(results.len(), 4);
    assert_eq!(results[0].as_object()["region_id"].as_u64(), r_a_def);
    assert_eq!(results[1].as_object()["region_id"].as_u64(), r_a_use);
    assert_eq!(results[2].as_object()["region_id"].as_u64(), r_b);
    let last = results[3].as_object();
    assert_eq!(last["region_id"].as_u64(), r_page1);
    assert_approx_eq(last["x"].as_f64(), 12.5, 1e-6, "fractional x");
    assert_approx_eq(last["y"].as_f64(), 33.25, 1e-6, "fractional y");
    assert_eq!(last["value"].as_f64(), 20.0);

    // Same-top tie-breaking in synthetic `.mcdx` with interleaved text region.
    let mcdx_path = temp.write(
        "same_top.mcdx",
        mcdx_with_regions(
            r#"
            <region region-id="10" top="40" left="80">
              <math><ml:eval><ml:apply><ml:plus/><ml:id>k</ml:id><ml:real>1</ml:real></ml:apply></ml:eval></math>
            </region>
            <region region-id="11" top="40" left="40">
              <text><FlowDocument><Paragraph><Run>Note</Run></Paragraph></FlowDocument></text>
            </region>
            <region region-id="12" top="40" left="10">
              <math><ml:define><ml:id>k</ml:id><ml:real>5</ml:real></ml:define></math>
            </region>
            "#,
        ),
    );
    let out = mathcrab(&["import", utf8_path(&mcdx_path)]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(
        stdout_text(&out),
        "region 2 (79.5, 102) → 5\nregion 0 (132, 102) → 6\n"
    );
}

#[test]
fn region_failure_continuation_in_mcrab_and_mcdx() {
    let temp = TempDir::new("region-continuation");

    // `.mcrab`: R0 defines x:=10, R1 fails (undefined), R2 text (skipped),
    // R3 uses x+5 -> 15 (must succeed!), R4 fails (1/0).
    let mut ws = Worksheet::new("Continuation");
    let r0 = ws.add(
        Position { x: 0.0, y: 10.0 },
        RegionKind::Math(Statement::Define {
            name: "x".to_string(),
            expr: Expr::Number(10.0),
        }),
    );
    let r1 = ws.add(
        Position { x: 0.0, y: 20.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("nope".to_string())),
            rhs: Box::new(Expr::Number(1.0)),
        })),
    );
    ws.add(
        Position { x: 0.0, y: 30.0 },
        RegionKind::Text("ignored text region".to_string()),
    );
    let r3 = ws.add(
        Position { x: 0.0, y: 40.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("x".to_string())),
            rhs: Box::new(Expr::Number(5.0)),
        })),
    );
    let r4 = ws.add(
        Position { x: 0.0, y: 50.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(Expr::Number(0.0)),
        })),
    );
    let mcrab_path = temp.write("cont.mcrab", to_mcrab_string(&ws).unwrap());

    // Equivalent synthetic `.mcdx`.
    let mcdx_path = temp.write(
        "cont.mcdx",
        mcdx_with_regions(
            r#"
            <region region-id="0" top="10" left="0">
              <math><ml:define><ml:id>x</ml:id><ml:real>10</ml:real></ml:define></math>
            </region>
            <region region-id="1" top="20" left="0">
              <math><ml:eval><ml:apply><ml:plus/><ml:id>nope</ml:id><ml:real>1</ml:real></ml:apply></ml:eval></math>
            </region>
            <region region-id="2" top="30" left="0">
              <text><FlowDocument><Paragraph><Run>ignored</Run></Paragraph></FlowDocument></text>
            </region>
            <region region-id="3" top="40" left="0">
              <math><ml:eval><ml:apply><ml:plus/><ml:id>x</ml:id><ml:real>5</ml:real></ml:apply></ml:eval></math>
            </region>
            <region region-id="4" top="50" left="0">
              <math><ml:eval><ml:apply><ml:div/><ml:real>1</ml:real><ml:real>0</ml:real></ml:apply></ml:eval></math>
            </region>
            "#,
        ),
    );

    for (path, expected_source, scale) in [
        (&mcrab_path, "mcrab", 1.0_f64),
        (&mcdx_path, "mcdx", 0.75_f64),
    ] {
        let p_str = utf8_path(path);

        // `.mcdx` coordinates are body-relative DIPs converted to points
        // (×0.75) and shifted by the default 72 pt page margins.
        let margin = if expected_source == "mcdx" { 72.0 } else { 0.0 };
        // `run` text: outputs BOTH successes on stdout and BOTH errors on stderr.
        let out = mathcrab(&["run", p_str]);
        assert_eq!(exit_code(&out), 1, "{expected_source} run text");
        assert_eq!(
            stdout_text(&out),
            format!(
                "region {r0} ({margin}, {}) → 10\nregion {r3} ({margin}, {}) → 15\n",
                margin + 10.0 * scale,
                margin + 40.0 * scale
            ),
            "{expected_source} run text stdout"
        );
        assert_eq!(
            stderr_text(&out),
            format!(
                "region {r1} ({margin}, {}): this variable is undefined: nope\n\
                 region {r4} ({margin}, {}): division by zero\n",
                margin + 20.0 * scale,
                margin + 50.0 * scale
            ),
            "{expected_source} run text stderr"
        );

        // `run --format=json`
        let out = mathcrab(&["run", "--format=json", p_str]);
        assert_eq!(exit_code(&out), 1, "{expected_source} run json");
        let json = parse_cli_json_stdout(&out, &format!("{expected_source} run json"));
        let obj = json.as_object();
        assert!(!obj["ok"].as_bool());
        assert_eq!(obj["source_kind"].as_str(), expected_source);
        let results = obj["results"].as_array();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].as_object()["region_id"].as_u64(), r0);
        assert_eq!(results[1].as_object()["region_id"].as_u64(), r3);
        assert_eq!(results[1].as_object()["value"].as_f64(), 15.0);
        let errors = obj["errors"].as_array();
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].as_object()["region_id"].as_u64(), r1);
        assert_eq!(errors[1].as_object()["region_id"].as_u64(), r4);

        // `check` text: empty stdout on failure, both errors on stderr.
        let out = mathcrab(&["check", p_str]);
        assert_eq!(exit_code(&out), 1, "{expected_source} check text");
        assert_eq!(stdout_text(&out), "");
        assert_eq!(stderr_text(&out).lines().count(), 2);

        // `check --format=json`: `checked == 4` (text region skipped), 2 errors.
        let out = mathcrab(&["check", "--format=json", p_str]);
        assert_eq!(exit_code(&out), 1, "{expected_source} check json");
        let json = parse_cli_json_stdout(&out, &format!("{expected_source} check json"));
        let obj = json.as_object();
        assert!(!obj["ok"].as_bool());
        assert_eq!(obj["checked"].as_u64(), 4);
        assert_eq!(obj["errors"].as_array().len(), 2);
    }
}

#[test]
fn check_and_convert_singular_plural_summaries() {
    let temp = TempDir::new("singular-plural");

    // Text `check`: 0 statements, 1 statement, 2 statements.
    for (name, content, expected) in [
        ("t0.txt", "# only comments\n\n", "ok: 0 statements\n"),
        ("t1.txt", "1 + 1 =\n", "ok: 1 statement\n"),
        ("t2.txt", "1 =\n2 =\n", "ok: 2 statements\n"),
    ] {
        let p = temp.write(name, content);
        let out = mathcrab(&["check", utf8_path(&p)]);
        assert_eq!(exit_code(&out), 0, "{name}");
        assert_eq!(stdout_text(&out), expected, "{name}");
        assert_eq!(stderr_text(&out), "");
    }

    // `.mcrab` `check`: 0 regions (text-only), 1 region (1 math + 1 text), 2 regions.
    let mut ws0 = Worksheet::new("Zero math");
    ws0.add(Position { x: 0.0, y: 0.0 }, RegionKind::Text("note".into()));
    let mut ws1 = Worksheet::new("One math");
    ws1.add(Position { x: 0.0, y: 0.0 }, RegionKind::Text("note".into()));
    ws1.add(
        Position { x: 0.0, y: 20.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(1.0))),
    );
    let mut ws2 = Worksheet::new("Two math");
    ws2.add(
        Position { x: 0.0, y: 10.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(1.0))),
    );
    ws2.add(
        Position { x: 0.0, y: 20.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(2.0))),
    );

    for (name, ws, expected) in [
        ("m0.mcrab", &ws0, "ok: 0 regions\n"),
        ("m1.mcrab", &ws1, "ok: 1 region\n"),
        ("m2.mcrab", &ws2, "ok: 2 regions\n"),
    ] {
        let p = temp.write(name, to_mcrab_string(ws).unwrap());
        let out = mathcrab(&["check", utf8_path(&p)]);
        assert_eq!(exit_code(&out), 0, "{name}");
        assert_eq!(stdout_text(&out), expected, "{name}");
        assert_eq!(stderr_text(&out), "");
    }

    // `.mcdx` `check` & `convert`: 0 regions, 1 region (singular), 2 regions.
    let mcdx0 = temp.write("d0.mcdx", mcdx_with_regions(""));
    let mcdx1 = temp.write("d1.mcdx", single_region_mcdx("1"));
    let mcdx2 = temp.write(
        "d2.mcdx",
        mcdx_with_regions(
            r#"
            <region region-id="0" top="10" left="0"><math><ml:eval><ml:real>1</ml:real></ml:eval></math></region>
            <region region-id="1" top="20" left="0"><math><ml:eval><ml:real>2</ml:real></ml:eval></math></region>
            "#,
        ),
    );

    for (path, check_expected, convert_suffix, count) in [
        (&mcdx0, "ok: 0 regions\n", "(0 regions)\n", 0u64),
        (&mcdx1, "ok: 1 region\n", "(1 region)\n", 1u64),
        (&mcdx2, "ok: 2 regions\n", "(2 regions)\n", 2u64),
    ] {
        let p_str = utf8_path(path);
        let out = mathcrab(&["check", p_str]);
        assert_eq!(exit_code(&out), 0, "check {p_str}");
        assert_eq!(stdout_text(&out), check_expected, "check {p_str}");

        let out_mcrab = temp.path().join(format!("conv_{count}.mcrab"));
        let out = mathcrab(&["convert", p_str, utf8_path(&out_mcrab)]);
        assert_eq!(exit_code(&out), 0, "convert {p_str}");
        assert_eq!(
            stdout_text(&out),
            format!(
                "converted {} -> {} {convert_suffix}",
                path.display(),
                out_mcrab.display()
            )
        );
    }
}

// ---------------------------------------------------------------------------
// 5. JSON schemas, all Value kinds, escaping, determinism, load/convert errors
// ---------------------------------------------------------------------------

#[test]
fn json_schema_all_value_kinds_and_null_rules() {
    let temp = TempDir::new("json-values");
    let path = temp.write(
        "all_values.txt",
        concat!(
            "42 =\n",
            "3 - 4i =\n",
            "250 cm =\n",
            "(3 + 4i) Ω =\n",
            "32 °F =\n",
            "2 < 3 =\n",
            "2 > 3 =\n",
            "\"hi \\\"there\\\" \\\\ ok\" =\n",
            "[1, 2, 3] =\n",
            "[1, 2; 3, 4] =\n",
            "0, 2 .. 10 =\n",
            "sq(t) := t^2\n",
            "missing_var =\n",
        ),
    );

    let out = mathcrab(&["run", "--format=json", utf8_path(&path)]);
    assert_eq!(exit_code(&out), 1);

    let json = parse_cli_json_stdout(&out, "all values json");
    let root = json.as_object();
    assert_object_keys(
        root,
        &["ok", "command", "source_kind", "results", "errors"],
        "run root",
    );
    assert!(!root["ok"].as_bool());
    assert_eq!(root["command"].as_str(), "run");
    assert_eq!(root["source_kind"].as_str(), "text");

    let results = root["results"].as_array();
    assert_eq!(results.len(), 12);
    for (idx, item) in results.iter().enumerate() {
        assert_object_keys(
            item.as_object(),
            &["line", "input", "value", "dimension", "display"],
            &format!("result[{idx}]"),
        );
    }

    // 0: Real dimensionless
    let r0 = results[0].as_object();
    assert_eq!(r0["value"].as_f64(), 42.0);
    assert_eq!(r0["dimension"].as_str(), "");
    assert_eq!(r0["display"].as_str(), "42");

    // 1: Complex dimensionless -> null value, empty dimension
    let r1 = results[1].as_object();
    assert!(r1["value"].is_null());
    assert_eq!(r1["dimension"].as_str(), "");
    assert_eq!(r1["display"].as_str(), "3 - 4i");

    // 2: Real quantity -> SI f64 value + dimension string
    let r2 = results[2].as_object();
    assert_approx_eq(r2["value"].as_f64(), 2.5, 1e-12, "250 cm in m");
    assert_eq!(r2["dimension"].as_str(), "m");
    assert!(!r2["display"].as_str().is_empty());

    // 3: Complex quantity -> null value, NON-EMPTY dimension string
    let r3 = results[3].as_object();
    assert!(
        r3["value"].is_null(),
        "complex quantity must have null value"
    );
    assert!(
        !r3["dimension"].as_str().is_empty(),
        "complex quantity must retain its dimension string"
    );
    assert!(r3["display"].as_str().contains("3 + 4i"));

    // 4: Affine temperature -> kelvin f64 + "K" dimension + original display
    let r4 = results[4].as_object();
    assert_approx_eq(r4["value"].as_f64(), 273.15, 1e-12, "32 °F in K");
    assert_eq!(r4["dimension"].as_str(), "K");
    assert_eq!(r4["display"].as_str(), "32 °F");

    // 5 & 6: Booleans -> null value
    let r5 = results[5].as_object();
    assert!(r5["value"].is_null());
    assert_eq!(r5["dimension"].as_str(), "");
    assert_eq!(r5["display"].as_str(), "true");

    let r6 = results[6].as_object();
    assert!(r6["value"].is_null());
    assert_eq!(r6["dimension"].as_str(), "");
    assert_eq!(r6["display"].as_str(), "false");

    // 7: String -> null value, properly escaped
    let r7 = results[7].as_object();
    assert!(r7["value"].is_null());
    assert_eq!(r7["dimension"].as_str(), "");
    assert_eq!(r7["display"].as_str(), "\"hi \\\"there\\\" \\\\ ok\"");

    // 8: Vector -> null value
    let r8 = results[8].as_object();
    assert!(r8["value"].is_null());
    assert_eq!(r8["dimension"].as_str(), "");
    assert_eq!(r8["display"].as_str(), "[1, 2, 3]");

    // 9: Matrix -> null value
    let r9 = results[9].as_object();
    assert!(r9["value"].is_null());
    assert_eq!(r9["dimension"].as_str(), "");
    assert_eq!(r9["display"].as_str(), "[1, 2; 3, 4]");

    // 10: Range -> null value
    let r10 = results[10].as_object();
    assert!(r10["value"].is_null());
    assert_eq!(r10["dimension"].as_str(), "");
    assert_eq!(r10["display"].as_str(), "0, 2 .. 10");

    // 11: Function -> null value
    let r11 = results[11].as_object();
    assert!(r11["value"].is_null());
    assert_eq!(r11["dimension"].as_str(), "");
    assert_eq!(r11["display"].as_str(), "sq(t)");

    // Error entry exact schema
    let errors = root["errors"].as_array();
    assert_eq!(errors.len(), 1);
    let err0 = errors[0].as_object();
    assert_object_keys(err0, &["line", "input", "message"], "error[0]");
    assert_eq!(err0["line"].as_u64(), 13);
    assert_eq!(err0["input"].as_str(), "missing_var =");
    assert!(err0["message"].as_str().contains("missing_var"));
}

#[test]
fn json_escaping_and_control_characters() {
    let temp = TempDir::new("json-escaping");
    // Line 1: valid string containing tab, backspace, formfeed, and control char 0x01.
    // Line 2: invalid expression containing quotes, backslashes, and control char 0x07.
    let line1 = "\"q\\\"b\\\\t\tb\u{08}f\u{0c}c\u{01}\" =";
    let line2 = "bad \"quote\" \\ \u{07}";
    let path = temp.write("escape.txt", format!("{line1}\n{line2}\n"));

    let out = mathcrab(&["run", "--format=json", utf8_path(&path)]);
    assert_eq!(exit_code(&out), 1);
    assert_no_panic(&out, "json escaping");

    let raw = stdout_text(&out);
    // Raw JSON must escape control chars rather than emitting raw control bytes.
    assert!(raw.contains("\\t"), "raw={raw}");
    assert!(raw.contains("\\b"), "raw={raw}");
    assert!(raw.contains("\\f"), "raw={raw}");
    assert!(raw.contains("\\u0001"), "raw={raw}");
    assert!(raw.contains("\\u0007"), "raw={raw}");

    let json = parse_cli_json_stdout(&out, "json escaping");
    let root = json.as_object();
    assert_eq!(
        root["results"].as_array()[0].as_object()["input"].as_str(),
        line1
    );
    assert_eq!(
        root["errors"].as_array()[0].as_object()["input"].as_str(),
        line2
    );
}

#[test]
fn json_and_text_output_deterministic_across_repeated_runs() {
    let temp = TempDir::new("determinism");
    let txt = temp.write("det.txt", "a := 2 m\nb := 3 s\nv := a / b\nnope =\n");
    let mcdx = temp.write("det.mcdx", single_region_mcdx("12.5"));
    let mut ws = Worksheet::new("Det");
    ws.add(
        Position { x: 1.5, y: 2.5 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(Expr::Number(8.0)),
        })),
    );
    let mcrab = temp.write("det.mcrab", to_mcrab_string(&ws).unwrap());

    let invocations: Vec<Vec<&str>> = vec![
        vec!["run", utf8_path(&txt)],
        vec!["run", "--format=json", utf8_path(&txt)],
        vec!["check", "--format=json", utf8_path(&txt)],
        vec!["run", "--format=json", utf8_path(&mcrab)],
        vec!["import", "--format=json", utf8_path(&mcdx)],
    ];

    for args in invocations {
        let first = mathcrab(&args);
        for run_idx in 1..3 {
            let next = mathcrab(&args);
            assert_eq!(
                exit_code(&first),
                exit_code(&next),
                "args={args:?} run={run_idx}"
            );
            assert_eq!(
                first.stdout, next.stdout,
                "stdout mismatch args={args:?} run={run_idx}"
            );
            assert_eq!(
                first.stderr, next.stderr,
                "stderr mismatch args={args:?} run={run_idx}"
            );
        }
    }
}

#[test]
fn json_load_and_convert_error_schemas_complete_matrix() {
    let temp = TempDir::new("json-error-matrix");
    let missing_txt = temp.path().join("missing.txt");
    let bad_utf8_txt = temp.write("bad.txt", [0xffu8, 0xfe, 0x00]);
    let missing_mcrab = temp.path().join("missing.mcrab");
    let bad_mcrab = temp.write("bad.mcrab", b"{not valid json");
    let missing_mcdx = temp.path().join("missing.mcdx");
    let bad_mcdx = temp.write("bad.mcdx", b"not a zip");
    let valid_mcdx = temp.write("good.mcdx", single_region_mcdx("5"));
    let existing_out = temp.write("exists.mcrab", b"placeholder");
    let no_parent_out = temp.path().join("nope").join("out.mcrab");
    let dir_out = temp.path().join("dir.mcrab");
    fs::create_dir(&dir_out).unwrap();

    // `run` and `import` load errors: exact keys ok/command/source_kind/results/errors.
    let run_cases: Vec<(Vec<&str>, i32, &str, &str)> = vec![
        (
            vec!["run", "--format=json", utf8_path(&missing_txt)],
            3,
            "run",
            "text",
        ),
        (
            vec!["run", "--format=json", utf8_path(&bad_utf8_txt)],
            3,
            "run",
            "text",
        ),
        (
            vec!["run", "--format=json", utf8_path(&missing_mcrab)],
            3,
            "run",
            "mcrab",
        ),
        (
            vec!["run", "--format=json", utf8_path(&bad_mcrab)],
            4,
            "run",
            "mcrab",
        ),
        (
            vec!["run", "--format=json", utf8_path(&missing_mcdx)],
            3,
            "run",
            "mcdx",
        ),
        (
            vec!["run", "--format=json", utf8_path(&bad_mcdx)],
            4,
            "run",
            "mcdx",
        ),
        (
            vec!["import", "--format=json", utf8_path(&missing_mcdx)],
            3,
            "import",
            "mcdx",
        ),
        (
            vec!["import", "--format=json", utf8_path(&bad_mcdx)],
            4,
            "import",
            "mcdx",
        ),
    ];
    for (args, expected_code, expected_cmd, expected_src) in run_cases {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), expected_code, "args={args:?}");
        let json = parse_cli_json_stdout(&out, &format!("{args:?}"));
        let obj = json.as_object();
        assert_object_keys(
            obj,
            &["ok", "command", "source_kind", "results", "errors"],
            &format!("{args:?}"),
        );
        assert!(!obj["ok"].as_bool());
        assert_eq!(obj["command"].as_str(), expected_cmd);
        assert_eq!(obj["source_kind"].as_str(), expected_src);
        assert!(obj["results"].as_array().is_empty());
        let errors = obj["errors"].as_array();
        assert_eq!(errors.len(), 1);
        assert_object_keys(
            errors[0].as_object(),
            &["message"],
            &format!("{args:?} err"),
        );
        let msg = errors[0].as_object()["message"].as_str();
        assert_eq!(
            stderr_text(&out),
            format!("{msg}\n"),
            "stderr matches JSON message"
        );
    }

    // `check` load errors: exact keys ok/command/source_kind/checked/errors, checked == 0.
    let check_cases: Vec<(Vec<&str>, i32, &str)> = vec![
        (
            vec!["check", "--format=json", utf8_path(&missing_txt)],
            3,
            "text",
        ),
        (
            vec!["check", "--format=json", utf8_path(&bad_utf8_txt)],
            3,
            "text",
        ),
        (
            vec!["check", "--format=json", utf8_path(&missing_mcrab)],
            3,
            "mcrab",
        ),
        (
            vec!["check", "--format=json", utf8_path(&bad_mcrab)],
            4,
            "mcrab",
        ),
        (
            vec!["check", "--format=json", utf8_path(&missing_mcdx)],
            3,
            "mcdx",
        ),
        (
            vec!["check", "--format=json", utf8_path(&bad_mcdx)],
            4,
            "mcdx",
        ),
    ];
    for (args, expected_code, expected_src) in check_cases {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), expected_code, "args={args:?}");
        let json = parse_cli_json_stdout(&out, &format!("{args:?}"));
        let obj = json.as_object();
        assert_object_keys(
            obj,
            &["ok", "command", "source_kind", "checked", "errors"],
            &format!("{args:?}"),
        );
        assert!(!obj["ok"].as_bool());
        assert_eq!(obj["command"].as_str(), "check");
        assert_eq!(obj["source_kind"].as_str(), expected_src);
        assert_eq!(obj["checked"].as_u64(), 0);
        let errors = obj["errors"].as_array();
        assert_eq!(errors.len(), 1);
        assert_object_keys(
            errors[0].as_object(),
            &["message"],
            &format!("{args:?} err"),
        );
        let msg = errors[0].as_object()["message"].as_str();
        assert_eq!(stderr_text(&out), format!("{msg}\n"));
    }

    // `convert` errors: exact keys ok/command/source_kind/target_kind/errors.
    let convert_cases: Vec<(Vec<&str>, i32)> = vec![
        (
            vec![
                "convert",
                "--format=json",
                utf8_path(&missing_mcdx),
                utf8_path(&no_parent_out),
            ],
            3,
        ),
        (
            vec![
                "convert",
                "--format=json",
                utf8_path(&bad_mcdx),
                utf8_path(&no_parent_out),
            ],
            4,
        ),
        (
            vec![
                "convert",
                "--format=json",
                utf8_path(&valid_mcdx),
                utf8_path(&existing_out),
            ],
            3,
        ),
        (
            vec![
                "convert",
                "--format=json",
                utf8_path(&valid_mcdx),
                utf8_path(&no_parent_out),
            ],
            3,
        ),
        (
            vec![
                "convert",
                "--format=json",
                "--force",
                utf8_path(&valid_mcdx),
                utf8_path(&dir_out),
            ],
            3,
        ),
    ];
    for (args, expected_code) in convert_cases {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), expected_code, "args={args:?}");
        let json = parse_cli_json_stdout(&out, &format!("{args:?}"));
        let obj = json.as_object();
        assert_object_keys(
            obj,
            &["ok", "command", "source_kind", "target_kind", "errors"],
            &format!("{args:?}"),
        );
        assert!(!obj["ok"].as_bool());
        assert_eq!(obj["command"].as_str(), "convert");
        assert_eq!(obj["source_kind"].as_str(), "mcdx");
        assert_eq!(obj["target_kind"].as_str(), "mcrab");
        let errors = obj["errors"].as_array();
        assert_eq!(errors.len(), 1);
        assert_object_keys(
            errors[0].as_object(),
            &["message"],
            &format!("{args:?} err"),
        );
        let msg = errors[0].as_object()["message"].as_str();
        assert_eq!(stderr_text(&out), format!("{msg}\n"));
    }
}

// ---------------------------------------------------------------------------
// 6. Exit-code matrix & `convert` integrity
// ---------------------------------------------------------------------------

#[test]
fn exit_code_matrix_unreadable_directory_and_mcrab_validation_errors() {
    let temp = TempDir::new("exit-matrix");
    let dir_input = temp.path().join("subdir.mcrab");
    fs::create_dir(&dir_input).unwrap();
    let dir_str = utf8_path(&dir_input);
    let out_mcrab = temp.path().join("out.mcrab");

    // Passing a directory as input fails with exit 3 across all read subcommands.
    for args in [
        vec![dir_str],
        vec!["run", dir_str],
        vec!["check", dir_str],
        vec!["import", dir_str],
        vec!["convert", dir_str, utf8_path(&out_mcrab)],
    ] {
        let out = mathcrab(&args);
        assert_eq!(
            exit_code(&out),
            3,
            "args={args:?} stderr={}",
            stderr_text(&out)
        );
        assert!(stderr_text(&out).contains("cannot read"), "args={args:?}");
        assert_no_panic(&out, &format!("{args:?}"));
    }

    // Comprehensive `.mcrab` validation/format failures all map to exit 4.
    let invalid_mcrabs: [(&str, &str); 8] = [
        (
            "dup-id.mcrab",
            r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612,"height":792}],"regions":[{"id":0,"page":0,"position":{"x":0,"y":0},"kind":"text","text":"a"},{"id":0,"page":0,"position":{"x":0,"y":10},"kind":"text","text":"b"}],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
        ),
        (
            "dup-key.mcrab",
            r#"{"format":"mathcrab.worksheet","format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612,"height":792}],"regions":[],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
        ),
        (
            "bad-page-idx.mcrab",
            r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612,"height":792}],"regions":[{"id":0,"page":3,"position":{"x":0,"y":0},"kind":"text","text":"a"}],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
        ),
        (
            "zero-page.mcrab",
            r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":0,"height":792}],"regions":[],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
        ),
        (
            "bad-precision.mcrab",
            r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612,"height":792}],"regions":[],"settings":{"unit_system":"si","show_units":true,"precision":16}}"#,
        ),
        (
            "missing-pages.mcrab",
            r#"{"format":"mathcrab.worksheet","version":0,"title":"","regions":[],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
        ),
        (
            "trailing-bytes.mcrab",
            r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612,"height":792}],"regions":[],"settings":{"unit_system":"si","show_units":true,"precision":4}} trailing"#,
        ),
        (
            "unsupported-kind.mcrab",
            r#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612,"height":792}],"regions":[{"id":0,"page":0,"position":{"x":0,"y":0},"kind":"plot"}],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
        ),
    ];

    for (name, body) in invalid_mcrabs {
        let p = temp.write(name, body);
        let p_str = utf8_path(&p);
        for args in [
            vec![p_str],
            vec!["run", p_str],
            vec!["check", p_str],
            vec!["run", "--format=json", p_str],
        ] {
            let out = mathcrab(&args);
            assert_eq!(
                exit_code(&out),
                4,
                "{name} args={args:?} stderr={}",
                stderr_text(&out)
            );
            assert!(
                stderr_text(&out).contains(name),
                "{name}: stderr must include path context: {}",
                stderr_text(&out)
            );
            assert_no_panic(&out, name);
        }
    }
}

#[test]
fn convert_force_replaces_content_and_write_failures_leave_no_artifacts() {
    let temp = TempDir::new("convert-integrity");
    let fixture_a = single_region_mcdx("100");
    let fixture_b = mcdx_with_regions(
        r#"
        <region region-id="0" top="10" left="20"><math><ml:define><ml:id>a</ml:id><ml:real>200</ml:real></ml:define></math></region>
        <region region-id="1" top="40" left="20"><math><ml:eval><ml:id>a</ml:id></ml:eval></math></region>
        "#,
    );
    let in_a = temp.write("a.mcdx", &fixture_a);
    let in_b = temp.write("b.mcdx", &fixture_b);
    let broken = temp.write("broken.mcdx", b"corrupt");
    let output = temp.path().join("target.mcrab");

    let expected_a = to_mcrab_string(&read_mcdx_bytes(&fixture_a).unwrap()).unwrap();
    let expected_b = to_mcrab_string(&read_mcdx_bytes(&fixture_b).unwrap()).unwrap();
    assert_ne!(expected_a, expected_b);

    // Initial convert writes canonical fixture A bytes.
    let out = mathcrab(&["convert", utf8_path(&in_a), utf8_path(&output)]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(fs::read(&output).unwrap(), expected_a.as_bytes());

    // Without `--force`, converting B fails (exit 3) and preserves fixture A verbatim.
    let out = mathcrab(&["convert", utf8_path(&in_b), utf8_path(&output)]);
    assert_eq!(exit_code(&out), 3);
    assert_eq!(fs::read(&output).unwrap(), expected_a.as_bytes());

    // With `--force`, converting B replaces the file with canonical fixture B bytes.
    let out = mathcrab(&["convert", "--force", utf8_path(&in_b), utf8_path(&output)]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(fs::read(&output).unwrap(), expected_b.as_bytes());

    // Failed import even with `--force` never truncates or alters existing output.
    let out = mathcrab(&["convert", "--force", utf8_path(&broken), utf8_path(&output)]);
    assert_eq!(exit_code(&out), 4);
    assert_eq!(fs::read(&output).unwrap(), expected_b.as_bytes());

    // Failed write to non-existent parent dir creates neither the directory nor stray temp files.
    let before_entries: BTreeSet<_> = fs::read_dir(temp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let missing_parent_out = temp.path().join("no_such_dir").join("out.mcrab");
    let out = mathcrab(&["convert", utf8_path(&in_a), utf8_path(&missing_parent_out)]);
    assert_eq!(exit_code(&out), 3);
    assert!(!missing_parent_out.exists());
    let after_entries: BTreeSet<_> = fs::read_dir(temp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        before_entries, after_entries,
        "write failure left stray files"
    );
}

// ---------------------------------------------------------------------------
// 7. Hostile inputs & deep recursion on large stack
// ---------------------------------------------------------------------------

#[test]
fn hostile_inputs_never_panic_and_return_documented_exit_codes() {
    let temp = TempDir::new("hostile");

    // Deeply nested parentheses and unary operators in `-e` and text files.
    let deep_parens = format!("{}1{}", "(".repeat(250), ")".repeat(250));
    let deep_unary = format!("{}1", "-".repeat(250));
    for expr in [&deep_parens, &deep_unary] {
        let out = mathcrab(&["-e", expr]);
        assert!(matches!(exit_code(&out), 0 | 1), "code={}", exit_code(&out));
        assert_no_panic(&out, "deep -e");
    }
    let deep_txt = temp.write("deep.txt", format!("{deep_parens} =\n{deep_unary} =\n"));
    for sub in ["run", "check"] {
        let out = mathcrab(&[sub, utf8_path(&deep_txt)]);
        assert!(matches!(exit_code(&out), 0 | 1));
        assert_no_panic(&out, "deep text");
    }

    // Deeply nested JSON in `.mcrab` (exceeds MAX_JSON_DEPTH = 128) -> exit 4, no panic.
    let deep_json = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let deep_mcrab = temp.write("deep.mcrab", &deep_json);
    let out = mathcrab(&["run", "--format=json", utf8_path(&deep_mcrab)]);
    assert_eq!(exit_code(&out), 4);
    assert_no_panic(&out, "deep mcrab");
    let parsed = parse_cli_json_stdout(&out, "deep mcrab json");
    assert!(!parsed.as_object()["ok"].as_bool());

    // Deeply nested XML in `.mcdx` -> exit 4, no panic.
    let deep_xml_expr = format!(
        "{}<ml:real>1</ml:real>{}",
        "<ml:parens>".repeat(300),
        "</ml:parens>".repeat(300)
    );
    let deep_mcdx = temp.write(
        "deep.mcdx",
        mcdx_with_regions(&format!(
            r#"<region region-id="0" top="0" left="0"><math>{deep_xml_expr}</math></region>"#
        )),
    );
    let out = mathcrab(&["import", utf8_path(&deep_mcdx)]);
    assert_eq!(exit_code(&out), 4);
    assert_no_panic(&out, "deep mcdx");

    // Corrupt/truncated ZIP archives -> exit 4, no panic.
    let valid_zip = single_region_mcdx("1");
    let truncated_zip = &valid_zip[..valid_zip.len() / 2];
    let mut bad_crc_zip = valid_zip.clone();
    // Flip a byte inside the local file payload (after 30-byte header + filename len 21).
    bad_crc_zip[52] ^= 0xff;
    let corrupt_zips: [(&str, &[u8]); 4] = [
        ("empty.mcdx", b""),
        ("local-only.mcdx", b"PK\x03\x04\x14\x00\x00\x00"),
        ("truncated.mcdx", truncated_zip),
        ("bad-crc.mcdx", &bad_crc_zip),
    ];
    for (name, bytes) in corrupt_zips {
        let p = temp.write(name, bytes);
        let out = mathcrab(&["import", utf8_path(&p)]);
        assert_eq!(exit_code(&out), 4, "{name}");
        assert_no_panic(&out, name);
    }

    // Odd/huge Unicode, NUL byte in text, very long line.
    let long_valid_line = format!("{}1 =", "0 + ".repeat(4000));
    let unicode_ok = temp.write(
        "unicode_ok.txt",
        format!(
            "# 🦀 café עברית 日本語 e\u{0301}\n\
             \"🦀 café 日本語\" =\n\
             {long_valid_line}\n"
        ),
    );
    let out = mathcrab(&["run", "--format=json", utf8_path(&unicode_ok)]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_no_panic(&out, "unicode ok");
    let json = parse_cli_json_stdout(&out, "unicode ok json");
    assert_eq!(json.as_object()["results"].as_array().len(), 2);

    let odd_err_cases: [(&str, &[u8]); 5] = [
        ("nul-bytes.txt", b"1 + \x00 2\n"),
        ("eof-str.txt", b"\"unterminated"),
        ("eof-call.txt", b"sin(1,"),
        ("eof-vec.txt", b"[1, 2"),
        ("eof-mat.txt", b"[1, 2; 3"),
    ];
    for (name, bytes) in odd_err_cases {
        let p = temp.write(name, bytes);
        for sub in ["run", "check"] {
            let out = mathcrab(&[sub, utf8_path(&p)]);
            assert_eq!(exit_code(&out), 1, "{sub} {name}");
            assert_no_panic(&out, name);
        }
    }
}

#[test]
fn deep_recursion_on_large_stack_reports_clean_error_and_allows_deep_valid_calls() {
    let temp = TempDir::new("deep-recursion");

    // Deep valid recursion (200 frames, below MAX_CALL_DEPTH = 256) succeeds on the 16 MiB stack.
    let deep_ok = temp.write(
        "deep_ok.txt",
        "countdown(n) := if(n <= 0, 0, countdown(n - 1))\ncountdown(200) =\n",
    );
    let out = mathcrab(&["run", "--format=json", utf8_path(&deep_ok)]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_no_panic(&out, "deep valid recursion");
    let json = parse_cli_json_stdout(&out, "deep valid recursion json");
    assert!(json.as_object()["ok"].as_bool());
    assert_eq!(
        json.as_object()["results"].as_array()[1].as_object()["value"].as_f64(),
        0.0
    );

    // `fact(100000)` cleanly reports recursion limit in `run --format=json`, `check`, and `check --format=json`.
    let deep_err = temp.write(
        "deep_err.txt",
        "fact(n) := if(n <= 1, 1, n * fact(n - 1))\nfact(100000) =\n",
    );
    let deep_err_str = utf8_path(&deep_err);

    let out = mathcrab(&["run", "--format=json", deep_err_str]);
    assert_eq!(exit_code(&out), 1);
    assert_no_panic(&out, "fact(100000) run json");
    let json = parse_cli_json_stdout(&out, "fact(100000) run json");
    let errors = json.as_object()["errors"].as_array();
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].as_object()["message"]
            .as_str()
            .contains("recursion limit of 256 exceeded while calling fact"),
        "error={:?}",
        errors[0]
    );
    assert!(stderr_text(&out).contains("recursion limit of 256 exceeded while calling fact"));

    let out = mathcrab(&["check", "--format=json", deep_err_str]);
    assert_eq!(exit_code(&out), 1);
    assert_no_panic(&out, "fact(100000) check json");
    let json = parse_cli_json_stdout(&out, "fact(100000) check json");
    assert!(!json.as_object()["ok"].as_bool());
    assert_eq!(json.as_object()["checked"].as_u64(), 2);

    // Same recursion limit verified through a native `.mcrab` worksheet.
    let mut ws = Worksheet::new("Recursion");
    ws.add(
        Position { x: 0.0, y: 10.0 },
        RegionKind::Math(Statement::DefineFunction {
            name: "fact".to_string(),
            params: vec!["n".to_string()],
            body: Expr::Call {
                name: "if".to_string(),
                args: vec![
                    Expr::Compare {
                        op: CompareOp::Le,
                        lhs: Box::new(Expr::Ident("n".to_string())),
                        rhs: Box::new(Expr::Number(1.0)),
                    },
                    Expr::Number(1.0),
                    Expr::Binary {
                        op: BinOp::Mul,
                        lhs: Box::new(Expr::Ident("n".to_string())),
                        rhs: Box::new(Expr::Call {
                            name: "fact".to_string(),
                            args: vec![Expr::Binary {
                                op: BinOp::Sub,
                                lhs: Box::new(Expr::Ident("n".to_string())),
                                rhs: Box::new(Expr::Number(1.0)),
                            }],
                        }),
                    },
                ],
            },
        }),
    );
    ws.add(
        Position { x: 0.0, y: 30.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "fact".to_string(),
            args: vec![Expr::Number(100_000.0)],
        })),
    );
    let mcrab_rec = temp.write("recursion.mcrab", to_mcrab_string(&ws).unwrap());
    let out = mathcrab(&["run", "--format=json", utf8_path(&mcrab_rec)]);
    assert_eq!(exit_code(&out), 1);
    assert_no_panic(&out, "fact(100000) mcrab");
    let json = parse_cli_json_stdout(&out, "fact(100000) mcrab json");
    let errors = json.as_object()["errors"].as_array();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].as_object()["region_id"].as_u64(), 1);
    assert!(
        errors[0].as_object()["message"]
            .as_str()
            .contains("recursion limit of 256 exceeded while calling fact")
    );
}

#[test]
fn file_functions_work_inside_the_worksheet_folder_only() {
    let temp = TempDir::new("file-functions");
    let folder = temp.path().join("sheet");
    fs::create_dir(&folder).unwrap();
    temp.write("secret.csv", "1");
    let sheet = temp.write(
        "sheet/io.txt",
        "WRITECSV(\"out.csv\", [1, 2; 3, 4]) =\nREADCSV(\"out.csv\") =\nREADCSV(\"../secret.csv\") =\n",
    );

    for args in [vec!["run", utf8_path(&sheet)], vec![utf8_path(&sheet)]] {
        let out = mathcrab(&args);
        let stdout = stdout_text(&out);
        assert_eq!(exit_code(&out), 1);
        assert_eq!(stdout.matches("→ [1, 2; 3, 4]").count(), 2, "{stdout}");
        assert!(stderr_text(&out).contains("line 3"));
        assert!(folder.join("out.csv").is_file());
    }
}

#[test]
fn text_worksheet_may_start_with_a_byte_order_mark() {
    let temp = TempDir::new("bom");
    let sheet = temp.write("bom.txt", "\u{feff}1 + 1 =\r\n");
    let out = mathcrab(&["run", utf8_path(&sheet)]);
    assert_eq!(exit_code(&out), 0, "{}", stderr_text(&out));
    assert!(stdout_text(&out).contains("→ 2"));
}

#[test]
fn worksheet_origin_setting_applies() {
    let temp = TempDir::new("origin");
    let mut worksheet = Worksheet::new("origin");
    worksheet.calculation.origin = 1;
    worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(mathcrab_parser::parse_statement("[5, 6, 7][1] =").unwrap()),
    );
    let path = temp.path().join("origin.mcrab");
    mathcrab_document::write_mcrab_path(&path, &worksheet).unwrap();
    let out = mathcrab(&["run", utf8_path(&path)]);
    assert!(stdout_text(&out).contains("→ 5"), "{}", stdout_text(&out));
}
