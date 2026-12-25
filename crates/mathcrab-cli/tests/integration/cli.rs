use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use mathcrab_core::{BinOp, Expr, Statement};
use mathcrab_document::{
    Area, InlineNode, MathFormat, Paragraph, ParagraphStyle, Position, Region, RegionKind,
    RichTextDocument, SolveBlock, SolveBlockChild, SolveBlockRole, Worksheet, read_mcdx_bytes,
    read_mcrab_path, to_mcrab_string,
};
use mathcrab_parser::parse_statement;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("mathcrab-cli-test-{pid}-{nanos}-{id}"));
        fs::create_dir_all(&path).expect("create temp directory");
        Self { path }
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

fn exit_code(output: &Output) -> i32 {
    output
        .status
        .code()
        .expect("mathcrab was terminated by a signal")
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn expected_line(input: &str, display: &str) -> String {
    format!("{input:<40} → {display}\n")
}

fn json_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn utf8_path(path: &Path) -> &str {
    path.to_str().expect("temp path is valid UTF-8")
}

#[test]
fn legacy_eval_success_and_units() {
    let out = mathcrab(&["-e", "1 + 2 * 3"]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), expected_line("1 + 2 * 3", "7"));
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["-e", "2 m + 3 m"]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), expected_line("2 m + 3 m", "5 m"));
    assert_eq!(stderr_text(&out), "");
}

#[test]
fn legacy_eval_reports_parse_and_eval_errors() {
    let out = mathcrab(&["-e", "missing + 1"]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stdout_text(&out), "");
    assert_eq!(
        stderr_text(&out),
        "line 1: this variable is undefined: missing\n"
    );

    let out = mathcrab(&["-e", "1 +"]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stdout_text(&out), "");
    assert_eq!(
        stderr_text(&out),
        "line 1: parse error at 3: expected a number, literal, name, '[' or '('\n"
    );
}

#[test]
fn legacy_file_and_run_text_match() {
    let temp = TempDir::new();
    let path = temp.write(
        "sample.txt",
        "# sample worksheet\nmass := 2 kg\naccel := 3 m/s^2\nforce := mass * accel\nforce =\n",
    );
    let path_str = utf8_path(&path);
    let expected = [
        expected_line("mass := 2 kg", "2 kg"),
        expected_line("accel := 3 m/s^2", "3 m·s^-2"),
        expected_line("force := mass * accel", "6 m·kg·s^-2"),
        expected_line("force =", "6 m·kg·s^-2"),
    ]
    .concat();

    let out = mathcrab(&[path_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), expected);
    assert_eq!(stderr_text(&out), "");

    for args in [
        vec!["run", path_str],
        vec!["run", "--format", "text", path_str],
    ] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 0, "args={args:?}");
        assert_eq!(stdout_text(&out), expected, "args={args:?}");
        assert_eq!(stderr_text(&out), "", "args={args:?}");
    }
}

#[test]
fn example_newton_worksheet_evaluates_and_checks() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/worksheets/newton.mcrab");
    let path_str = utf8_path(&path);

    let out = mathcrab(&[path_str]);
    assert_eq!(exit_code(&out), 0);
    let stdout = stdout_text(&out);
    assert!(stdout.contains("→ 735.8 N\n"), "stdout={stdout}");
    assert!(stdout.contains("→ 2207 J\n"), "stdout={stdout}");
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", path_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), "ok: 7 regions\n");
    assert_eq!(stderr_text(&out), "");

    let canonical = fs::read(&path).expect("read example worksheet");
    let worksheet = read_mcrab_path(&path).expect("parse example worksheet");
    assert_eq!(
        to_mcrab_string(&worksheet).unwrap().as_bytes(),
        canonical.as_slice(),
        "example worksheet must remain canonical"
    );
}

#[test]
fn run_text_json_format_is_deterministic() {
    let temp = TempDir::new();
    let path = temp.write("units.txt", "x := 2 m\ny := x * 3\nx + y =\n");
    let path_str = utf8_path(&path);
    let expected = concat!(
        "{\"ok\":true,\"command\":\"run\",\"source_kind\":\"text\",\"results\":[",
        "{\"line\":1,\"input\":\"x := 2 m\",\"value\":2,\"dimension\":\"m\",\"display\":\"2 m\"},",
        "{\"line\":2,\"input\":\"y := x * 3\",\"value\":6,\"dimension\":\"m\",\"display\":\"6 m\"},",
        "{\"line\":3,\"input\":\"x + y =\",\"value\":8,\"dimension\":\"m\",\"display\":\"8 m\"}",
        "],\"errors\":[]}\n"
    );

    for args in [
        vec!["run", "--format", "json", path_str],
        vec!["run", "--format=json", path_str],
    ] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 0, "args={args:?}");
        assert_eq!(stdout_text(&out), expected, "args={args:?}");
        assert_eq!(stderr_text(&out), "", "args={args:?}");
    }
}

#[test]
fn run_text_reports_errors_in_text_and_json() {
    let temp = TempDir::new();
    let path = temp.write("errors.txt", "1 + 2 =\nnope =\nbad (\n");
    let path_str = utf8_path(&path);
    let expected_stderr = concat!(
        "line 2: this variable is undefined: nope\n",
        "line 3: parse error at 5: expected a number, literal, name, '[' or '('\n"
    );

    let out = mathcrab(&["run", path_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stdout_text(&out), expected_line("1 + 2 =", "3"));
    assert_eq!(stderr_text(&out), expected_stderr);

    let out = mathcrab(&["run", "--format", "json", path_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(
        stdout_text(&out),
        concat!(
            "{\"ok\":false,\"command\":\"run\",\"source_kind\":\"text\",\"results\":[",
            "{\"line\":1,\"input\":\"1 + 2 =\",\"value\":3,\"dimension\":\"\",\"display\":\"3\"}",
            "],\"errors\":[",
            "{\"line\":2,\"input\":\"nope =\",\"message\":\"this variable is undefined: nope\"},",
            "{\"line\":3,\"input\":\"bad (\",\"message\":\"parse error at 5: expected a number, literal, name, '[' or '('\"}",
            "]}\n"
        )
    );
    assert_eq!(stderr_text(&out), expected_stderr);
}

#[test]
fn division_by_zero_reports_error_in_text_and_json() {
    let temp = TempDir::new();
    let path = temp.write("division.txt", "1/0 =\n");
    let path_str = utf8_path(&path);

    let out = mathcrab(&["run", "--format", "json", path_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(
        stdout_text(&out),
        concat!(
            "{\"ok\":false,\"command\":\"run\",\"source_kind\":\"text\",\"results\":[],\"errors\":[",
            "{\"line\":1,\"input\":\"1/0 =\",\"message\":\"division by zero\"}",
            "]}\n"
        )
    );
    assert_eq!(stderr_text(&out), "line 1: division by zero\n");
}

#[test]
fn check_valid_and_invalid_worksheets() {
    let temp = TempDir::new();
    let valid = temp.write("valid.txt", "x := 2\ny := x + 1\nx =\ny =\n");
    let valid_str = utf8_path(&valid);

    let out = mathcrab(&["check", valid_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), "ok: 4 statements\n");
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", "--format", "json", valid_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(
        stdout_text(&out),
        "{\"ok\":true,\"command\":\"check\",\"source_kind\":\"text\",\"checked\":4,\"errors\":[]}\n"
    );
    assert_eq!(stderr_text(&out), "");

    let invalid = temp.write("invalid.txt", "x := 2\ny := unknown + 1\nx =\nbad (\n");
    let invalid_str = utf8_path(&invalid);
    let expected_stderr = concat!(
        "line 2: this variable is undefined: unknown\n",
        "line 4: parse error at 5: expected a number, literal, name, '[' or '('\n"
    );

    let out = mathcrab(&["check", invalid_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stdout_text(&out), "");
    assert_eq!(stderr_text(&out), expected_stderr);

    let out = mathcrab(&["check", "--format", "json", invalid_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(
        stdout_text(&out),
        concat!(
            "{\"ok\":false,\"command\":\"check\",\"source_kind\":\"text\",\"checked\":4,\"errors\":[",
            "{\"line\":2,\"input\":\"y := unknown + 1\",\"message\":\"this variable is undefined: unknown\"},",
            "{\"line\":4,\"input\":\"bad (\",\"message\":\"parse error at 5: expected a number, literal, name, '[' or '('\"}",
            "]}\n"
        )
    );
    assert_eq!(stderr_text(&out), expected_stderr);
}

#[test]
fn malformed_and_unusual_text_inputs_do_not_panic() {
    let temp = TempDir::new();
    let cases: [(&str, &[u8], i32); 6] = [
        ("empty.txt", b"", 0),
        ("comments.txt", b"# only a comment\n\n   \n", 0),
        ("parens.txt", b"((((\n", 1),
        ("number.txt", b"1e+ =\n", 1),
        ("char.txt", b"1 + \"\n", 1),
        ("unicode.txt", "π =\n".as_bytes(), 0),
    ];

    for (name, contents, expected_code) in cases {
        let path = temp.write(name, contents);
        let path_str = utf8_path(&path);
        for subcommand in ["run", "check"] {
            let out = mathcrab(&[subcommand, path_str]);
            assert_eq!(
                exit_code(&out),
                expected_code,
                "{subcommand} {name}: stderr={}",
                stderr_text(&out)
            );
            assert!(
                !stderr_text(&out).contains("panicked"),
                "{subcommand} {name} panicked: {}",
                stderr_text(&out)
            );
        }
    }

    let binary = temp.write("binary.txt", [0xffu8, 0xfe, 0x00]);
    let binary_str = utf8_path(&binary);
    for args in [
        vec![binary_str],
        vec!["run", binary_str],
        vec!["check", binary_str],
    ] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 3, "args={args:?}");
        assert_eq!(stdout_text(&out), "", "args={args:?}");
        let stderr = stderr_text(&out);
        assert!(stderr.contains("not valid UTF-8"), "stderr={stderr}");
        assert!(!stderr.contains("panicked"), "stderr={stderr}");
    }
}

#[test]
fn missing_files_return_io_error_code() {
    let temp = TempDir::new();
    let missing = temp.path().join("does-not-exist.mcrab");
    let missing_str = utf8_path(&missing);
    for args in [
        vec![missing_str],
        vec!["run", missing_str],
        vec!["check", missing_str],
    ] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 3, "args={args:?}");
        assert_eq!(stdout_text(&out), "", "args={args:?}");
        let stderr = stderr_text(&out);
        assert!(stderr.contains("cannot read"), "stderr={stderr}");
        assert!(!stderr.contains("panicked"), "stderr={stderr}");
    }

    let missing_text = temp.path().join("does-not-exist.txt");
    let missing_text_str = utf8_path(&missing_text);
    for args in [
        vec![missing_text_str],
        vec!["run", missing_text_str],
        vec!["check", missing_text_str],
    ] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 3, "args={args:?}");
        assert_eq!(stdout_text(&out), "", "args={args:?}");
        let stderr = stderr_text(&out);
        assert!(stderr.contains("cannot read"), "stderr={stderr}");
        assert!(!stderr.contains("panicked"), "stderr={stderr}");
    }

    let missing_mcdx = temp.path().join("does-not-exist.mcdx");
    let missing_mcdx_str = utf8_path(&missing_mcdx);
    for args in [
        vec!["import", missing_mcdx_str],
        vec!["run", "--mcdx", missing_mcdx_str],
    ] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 3, "args={args:?}");
        assert_eq!(stdout_text(&out), "", "args={args:?}");
        let stderr = stderr_text(&out);
        assert!(stderr.contains("cannot read"), "stderr={stderr}");
    }
}

#[test]
fn usage_errors_exit_2_with_stderr_message() {
    let temp = TempDir::new();
    let path = temp.write("sheet.txt", "1 + 1 =\n");
    let path_str = utf8_path(&path);

    let cases: [(&[&str], &str); 11] = [
        (&[], "missing worksheet or command"),
        (&["--bogus"], "unknown option '--bogus'"),
        (&["-e"], "expects exactly one expression"),
        (&["-e", "1", "2"], "expects exactly one expression"),
        (&["run"], "missing worksheet path for 'run'"),
        (&["check"], "missing worksheet path for 'check'"),
        (&["run", path_str, "--format"], "requires a value"),
        (
            &["run", "--format", "xml", path_str],
            "invalid --format value 'xml'",
        ),
        (&["run", "--bogus", path_str], "unknown option '--bogus'"),
        (&["run", path_str, "extra"], "unexpected extra argument"),
        (&[path_str, "extra"], "unexpected argument"),
    ];

    for (args, expected) in cases {
        let out = mathcrab(args);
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
    }
}

#[test]
fn help_and_version_are_available() {
    for args in [
        vec!["--help"],
        vec!["-h"],
        vec!["run", "--help"],
        vec!["import", "--help"],
        vec!["check", "--help"],
        vec!["convert", "--help"],
    ] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 0, "args={args:?}");
        assert_eq!(stderr_text(&out), "", "args={args:?}");
        let stdout = stdout_text(&out);
        assert!(stdout.contains("Usage:"), "stdout={stdout}");
        assert!(
            stdout.contains("mathcrab run [OPTIONS] <file>"),
            "stdout={stdout}"
        );
        assert!(stdout.contains("Exit codes:"), "stdout={stdout}");
        assert!(
            stdout.contains("mathcrab convert [OPTIONS] <input.mcdx> <output.mcrab>"),
            "stdout={stdout}"
        );
    }

    for flag in ["--version", "-V"] {
        let out = mathcrab(&[flag]);
        assert_eq!(exit_code(&out), 0);
        assert_eq!(
            stdout_text(&out),
            format!("mathcrab {}\n", env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(stderr_text(&out), "");
    }
}

#[test]
fn imports_and_runs_synthetic_mcdx() {
    let temp = TempDir::new();
    let path = temp.write("example.mcdx", valid_mcdx_fixture());
    let path_str = utf8_path(&path);
    let forced = temp.write("forced.bin", valid_mcdx_fixture());
    let forced_str = utf8_path(&forced);
    let expected_text = concat!(
        "region 1 (99, 126) → 2\n",
        "region 3 (79.5, 184.5) → 6\n",
        "region 0 (81, 222) → 8\n",
        "region 4 (72, 237) → 8 m\n"
    );

    let out = mathcrab(&["import", path_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), expected_text);
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["import", forced_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), expected_text);
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["run", "--mcdx", forced_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), expected_text);
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", "--mcdx", forced_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), "ok: 4 regions\n");
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["run", path_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), expected_text);
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", path_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), "ok: 4 regions\n");
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["import", "--format", "json", path_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(
        stdout_text(&out),
        concat!(
            "{\"ok\":true,\"command\":\"import\",\"source_kind\":\"mcdx\",\"results\":[",
            "{\"region_id\":1,\"x\":99,\"y\":126,\"value\":2,\"dimension\":\"\",\"display\":\"2\"},",
            "{\"region_id\":3,\"x\":79.5,\"y\":184.5,\"value\":6,\"dimension\":\"\",\"display\":\"6\"},",
            "{\"region_id\":0,\"x\":81,\"y\":222,\"value\":8,\"dimension\":\"\",\"display\":\"8\"},",
            "{\"region_id\":4,\"x\":72,\"y\":237,\"value\":8,\"dimension\":\"m\",\"display\":\"8 m\"}",
            "],\"errors\":[]}\n"
        )
    );
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", "--format", "json", path_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(
        stdout_text(&out),
        "{\"ok\":true,\"command\":\"check\",\"source_kind\":\"mcdx\",\"checked\":4,\"errors\":[]}\n"
    );
    assert_eq!(stderr_text(&out), "");
}

#[test]
fn mcdx_eval_errors_report_region_locations() {
    let temp = TempDir::new();
    let path = temp.write("error.mcdx", error_mcdx_fixture());
    let path_str = utf8_path(&path);
    let expected_stderr = "region 0 (87, 79.5): this variable is undefined: missing\n";

    let out = mathcrab(&["import", path_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stdout_text(&out), "");
    assert_eq!(stderr_text(&out), expected_stderr);

    let out = mathcrab(&["import", "--format", "json", path_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(
        stdout_text(&out),
        concat!(
            "{\"ok\":false,\"command\":\"import\",\"source_kind\":\"mcdx\",\"results\":[],\"errors\":[",
            "{\"region_id\":0,\"x\":87,\"y\":79.5,\"message\":\"this variable is undefined: missing\"}",
            "]}\n"
        )
    );
    assert_eq!(stderr_text(&out), expected_stderr);

    let out = mathcrab(&["check", path_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stdout_text(&out), "");
    assert_eq!(stderr_text(&out), expected_stderr);
}

#[test]
fn malformed_mcdx_imports_fail_cleanly() {
    let temp = TempDir::new();

    let broken = temp.write("broken.mcdx", b"this is not a zip archive");
    let broken_str = utf8_path(&broken);
    let out = mathcrab(&["import", broken_str]);
    assert_eq!(exit_code(&out), 4);
    assert_eq!(stdout_text(&out), "");
    let stderr = stderr_text(&out);
    assert!(stderr.contains("cannot import"), "stderr={stderr}");
    assert!(stderr.contains("zip error"), "stderr={stderr}");
    assert!(!stderr.contains("panicked"), "stderr={stderr}");

    let out = mathcrab(&["run", "--mcdx", "--format", "json", broken_str]);
    assert_eq!(exit_code(&out), 4);
    let stdout = stdout_text(&out);
    assert!(stdout.contains("\"ok\":false"), "stdout={stdout}");
    assert!(
        stdout.contains("\"source_kind\":\"mcdx\""),
        "stdout={stdout}"
    );
    assert!(
        stdout.contains("\"errors\":[{\"message\":\"cannot import "),
        "stdout={stdout}"
    );
    assert_eq!(stderr_text(&out), stderr);

    let out = mathcrab(&["check", "--format", "json", broken_str]);
    assert_eq!(exit_code(&out), 4);
    let stdout = stdout_text(&out);
    assert!(stdout.contains("\"command\":\"check\""), "stdout={stdout}");
    assert!(stdout.contains("\"checked\":0"), "stdout={stdout}");
    assert!(stdout.contains("\"ok\":false"), "stdout={stdout}");
    assert!(stderr_text(&out).contains("cannot import"));

    let header: &[u8] = b"<header/>";
    let missing_part = temp.write(
        "missing-part.mcdx",
        stored_zip(&[("mathcad/header.xml", header)]),
    );
    let out = mathcrab(&["import", utf8_path(&missing_part)]);
    assert_eq!(exit_code(&out), 4);
    assert!(
        stderr_text(&out).contains("missing part: mathcad/worksheet.xml"),
        "stderr={}",
        stderr_text(&out)
    );

    let invalid_xml = temp.write(
        "invalid-xml.mcdx",
        mcdx_bytes("<worksheet><regions><region></regions></worksheet>"),
    );
    let out = mathcrab(&["import", utf8_path(&invalid_xml)]);
    assert_eq!(exit_code(&out), 4);
    assert!(
        stderr_text(&out).contains("worksheet XML error"),
        "stderr={}",
        stderr_text(&out)
    );

    let unsupported = temp.write(
        "unsupported.mcdx",
        mcdx_with_regions(
            r#"<region region-id="0"><math><ml:chem><ml:real>1</ml:real></ml:chem></math></region>"#,
        ),
    );
    let out = mathcrab(&["import", utf8_path(&unsupported)]);
    assert_eq!(exit_code(&out), 4);
    assert!(
        stderr_text(&out).contains("unsupported math element: chem"),
        "stderr={}",
        stderr_text(&out)
    );
}

#[test]
fn mcdx_bare_and_disabled_regions_skip_evaluation() {
    let temp = TempDir::new();
    let path = temp.write(
        "display-only.mcdx",
        mcdx_with_regions(
            r#"
            <region region-id="0" top="10" left="0">
              <math><ml:id>M</ml:id></math>
            </region>
            <region region-id="1" top="20" left="0">
              <math>
                <ml:apply>
                  <ml:equal/>
                  <ml:id>W</ml:id>
                  <ml:apply><ml:mult/><ml:id>M</ml:id><ml:id>g</ml:id></ml:apply>
                </ml:apply>
              </math>
            </region>
            <region region-id="2" top="30" left="0">
              <math><ml:eval><ml:apply><ml:plus/><ml:real>1</ml:real><ml:real>2</ml:real></ml:apply></ml:eval></math>
            </region>
            <region region-id="3" top="40" left="0" disable-calculation="true">
              <math><ml:eval><ml:id>missing</ml:id></ml:eval></math>
            </region>
            <region region-id="4" top="50" left="0">
              <math><ml:define><ml:id>x</ml:id><ml:real>2</ml:real></ml:define></math>
            </region>
            <region region-id="5" top="60" left="0">
              <math>
                <ml:symEval>
                  <ml:apply><ml:plus/><ml:id>x</ml:id><ml:id>x</ml:id></ml:apply>
                  <ml:command><ml:sequence>
                    <ml:id>explicit</ml:id><ml:id>simplify</ml:id>
                  </ml:sequence></ml:command>
                </ml:symEval>
              </math>
            </region>
            "#,
        ),
    );
    let path_str = utf8_path(&path);
    let out = mathcrab(&["check", path_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), "ok: 3 regions\n");
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", "--format=json", path_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    let json = stdout_text(&out);
    assert!(json.contains("\"checked\":3"), "stdout={json}");
    assert!(json.contains("\"errors\":[]"), "stdout={json}");
}

#[test]
fn evaluates_complex_booleans_strings_and_affine_temperatures() {
    let cases = [
        ("3 + 4i", "3 + 4i"),
        ("20 °C + 5 K", "25 °C"),
        ("true && !false", "true"),
        ("\"hello\" + \" world\"", "\"hello world\""),
        ("abs((3 + 4i) Ω)", "5 Ω"),
        ("to_unit(32 °F, \"°C\")", "0 °C"),
        ("sin(0)", "0"),
    ];
    for (expr, expected) in cases {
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
        assert_eq!(stderr_text(&out), "", "expr={expr}");
    }

    for (expr, expected) in [
        ("1 / 0", "line 1: division by zero\n"),
        (
            "20 °C * 2",
            "line 1: temperature points do not support this operation\n",
        ),
        (
            "\"x\" + 1",
            "line 1: expected a number or quantity, found a string\n",
        ),
    ] {
        let out = mathcrab(&["-e", expr]);
        assert_eq!(exit_code(&out), 1, "expr={expr}");
        assert_eq!(stdout_text(&out), "", "expr={expr}");
        assert_eq!(stderr_text(&out), expected, "expr={expr}");
    }
}

#[test]
fn evaluates_vectors_matrices_and_ranges() {
    let cases = [
        ("[1, 2, 3]", "[1, 2, 3]"),
        ("[1, 2; 3, 4] * [5, 6]", "[17, 39]"),
        ("transpose([1, 2, 3; 4, 5, 6])", "[1, 4; 2, 5; 3, 6]"),
        ("dot([1, 2, 3], [4, 5, 6])", "32"),
        ("cross([1, 2, 3], [4, 5, 6])", "[-3, 6, -3]"),
        ("values(0, 2..10)", "[0, 2, 4, 6, 8, 10]"),
        ("sum(0, 2..10)", "30"),
        ("product(1, 2..7)", "5040"),
        ("0 cm, 1 cm .. 10 cm", "0, 1 .. 10 cm"),
        ("[1, 2] * [3, 4]", "11"),
        ("[1 m, 25 cm]", "[1 m, 25 cm]"),
        ("[20 °C, 30 °C] + [5 K, 0 K]", "[25 °C, 30 °C]"),
    ];
    for (expr, expected) in cases {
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
        assert_eq!(stderr_text(&out), "", "expr={expr}");
    }

    for (expr, expected) in [
        (
            "[1, 2, 3][3]",
            "line 1: index 3 out of bounds for index (length 3)\n",
        ),
        (
            "[1, 2; 3, 4][2, 0]",
            "line 1: index 2 out of bounds for row (length 2)\n",
        ),
        (
            "0, 0 .. 5",
            "line 1: invalid range: step must be non-zero\n",
        ),
        (
            "0..2000000",
            "line 1: range exceeds maximum length of 1000000\n",
        ),
        (
            "[1, 2] * [3, 4, 5]",
            "line 1: invalid function argument: dot product requires equal vector lengths, got 2 and 3\n",
        ),
    ] {
        let out = mathcrab(&["-e", expr]);
        assert_eq!(exit_code(&out), 1, "expr={expr}");
        assert_eq!(stdout_text(&out), "", "expr={expr}");
        assert_eq!(stderr_text(&out), expected, "expr={expr}");
    }
}

#[test]
fn evaluates_function_worksheet_definitions_and_calls() {
    let temp = TempDir::new();
    let path = temp.write(
        "functions.txt",
        "f(x, y) := x^2 + y^2\n\
         f(3, 4) =\n\
         a := 2\n\
         g(x) := a * x\n\
         a := 10\n\
         g(3) =\n\
         fact(n) := if(n <= 1, 1, n * fact(n - 1))\n\
         fact(5) =\n\
         area(w, h) := w * h\n\
         area(2 m, 3 m) =\n",
    );
    let out = mathcrab(&[utf8_path(&path)]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    let stdout = stdout_text(&out);
    assert!(stdout.contains("→ 25"), "stdout={stdout}");
    assert!(stdout.contains("→ 6"), "stdout={stdout}");
    assert!(stdout.contains("→ 120"), "stdout={stdout}");
    assert!(stdout.contains("→ 6 m^2"), "stdout={stdout}");
    assert_eq!(stderr_text(&out), "");
}

#[test]
fn reports_function_errors_with_line_numbers() {
    let temp = TempDir::new();
    let path = temp.write(
        "function_errors.txt",
        "f(x, y) := x + y\n\
         f(1) =\n\
         fact(n) := if(n <= 1, 1, n * fact(n - 1))\n\
         fact(100000) =\n\
         bad(x, x) := x\n",
    );
    let out = mathcrab(&[utf8_path(&path)]);
    assert_eq!(exit_code(&out), 1);
    let stderr = stderr_text(&out);
    assert!(
        stderr.contains("line 2: function f expects 2 argument(s), got 1"),
        "stderr={stderr}"
    );
    assert!(
        stderr.contains("line 4: recursion limit of 256 exceeded while calling fact"),
        "stderr={stderr}"
    );
    assert!(
        stderr.contains("line 5: parse error") && stderr.contains("duplicate parameter name: x"),
        "stderr={stderr}"
    );

    let out = mathcrab(&["-e", "f(1)"]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stderr_text(&out), "line 1: this function is undefined: f\n");
}

#[test]
fn run_json_serializes_new_value_kinds_with_null_numeric_value() {
    let temp = TempDir::new();
    let path = temp.write(
        "values.txt",
        "3 + 4i =\n[1, 2] =\nf(x, y) := x + y\nf(1, 2) =\n20 °C =\n",
    );
    let out = mathcrab(&["run", "--format", "json", utf8_path(&path)]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(
        stdout_text(&out),
        concat!(
            "{\"ok\":true,\"command\":\"run\",\"source_kind\":\"text\",\"results\":[",
            "{\"line\":1,\"input\":\"3 + 4i =\",\"value\":null,\"dimension\":\"\",\"display\":\"3 + 4i\"},",
            "{\"line\":2,\"input\":\"[1, 2] =\",\"value\":null,\"dimension\":\"\",\"display\":\"[1, 2]\"},",
            "{\"line\":3,\"input\":\"f(x, y) := x + y\",\"value\":null,\"dimension\":\"\",\"display\":\"f(x, y)\"},",
            "{\"line\":4,\"input\":\"f(1, 2) =\",\"value\":3,\"dimension\":\"\",\"display\":\"3\"},",
            "{\"line\":5,\"input\":\"20 °C =\",\"value\":293.15,\"dimension\":\"K\",\"display\":\"20 °C\"}",
            "],\"errors\":[]}\n"
        )
    );
    assert_eq!(stderr_text(&out), "");
}

// --- native `.mcrab` and conversion tests ----------------------------------

fn native_mcrab_worksheet() -> Worksheet {
    let mut worksheet = Worksheet::new("Synthetic native worksheet");
    // Added deliberately out of reading order: evaluation must sort by y then x.
    worksheet.add(
        Position { x: 30.0, y: 90.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Call {
            name: "f".to_string(),
            args: vec![Expr::Number(3.0), Expr::Number(4.0)],
        })),
    );
    worksheet.add(
        Position { x: 0.0, y: 10.0 },
        RegionKind::Math(Statement::DefineFunction {
            name: "f".to_string(),
            params: vec!["x".to_string(), "y".to_string()],
            body: Expr::Binary {
                op: BinOp::Add,
                lhs: Box::new(Expr::Binary {
                    op: BinOp::Pow,
                    lhs: Box::new(Expr::Ident("x".to_string())),
                    rhs: Box::new(Expr::Number(2.0)),
                }),
                rhs: Box::new(Expr::Binary {
                    op: BinOp::Pow,
                    lhs: Box::new(Expr::Ident("y".to_string())),
                    rhs: Box::new(Expr::Number(2.0)),
                }),
            },
        }),
    );
    worksheet.add(
        Position { x: 0.0, y: 70.0 },
        RegionKind::Text("Native worksheet note\nsecond line".to_string()),
    );
    worksheet.add(
        Position { x: 0.0, y: 30.0 },
        RegionKind::Math(Statement::Define {
            name: "v".to_string(),
            expr: Expr::Vector(vec![
                Expr::Number(1.0),
                Expr::Number(2.0),
                Expr::Number(3.0),
            ]),
        }),
    );
    worksheet.add(
        Position { x: 10.0, y: 50.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Index {
            target: Box::new(Expr::Ident("v".to_string())),
            indices: vec![Expr::Number(1.0)],
        })),
    );
    worksheet.add(
        Position { x: 0.0, y: 50.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("v".to_string())),
            rhs: Box::new(Expr::Number(2.0)),
        })),
    );
    worksheet.add(
        Position { x: 0.0, y: 110.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Number(8.0)),
            rhs: Box::new(Expr::Ident("m".to_string())),
        })),
    );
    worksheet
}

fn native_mcrab_text_output() -> String {
    concat!(
        "region 1 (0, 10) → f(x, y)\n",
        "region 3 (0, 30) → [1, 2, 3]\n",
        "region 5 (0, 50) → [2, 4, 6]\n",
        "region 4 (10, 50) → 2\n",
        "region 0 (30, 90) → 25\n",
        "region 6 (0, 110) → 8 m\n"
    )
    .to_string()
}

#[test]
fn runs_and_checks_native_mcrab_text_and_json() {
    let temp = TempDir::new();
    let worksheet = native_mcrab_worksheet();
    let path = temp.write("native.mcrab", to_mcrab_string(&worksheet).unwrap());
    let path_str = utf8_path(&path);
    let expected_text = native_mcrab_text_output();

    for args in [
        vec!["run", path_str],
        vec!["run", "--format", "text", path_str],
    ] {
        let out = mathcrab(&args);
        assert_eq!(
            exit_code(&out),
            0,
            "args={args:?} stderr={}",
            stderr_text(&out)
        );
        assert_eq!(stdout_text(&out), expected_text, "args={args:?}");
        assert_eq!(stderr_text(&out), "", "args={args:?}");
    }

    let out = mathcrab(&["run", "--format=json", path_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(
        stdout_text(&out),
        concat!(
            "{\"ok\":true,\"command\":\"run\",\"source_kind\":\"mcrab\",\"results\":[",
            "{\"region_id\":1,\"x\":0,\"y\":10,\"value\":null,\"dimension\":\"\",\"display\":\"f(x, y)\"},",
            "{\"region_id\":3,\"x\":0,\"y\":30,\"value\":null,\"dimension\":\"\",\"display\":\"[1, 2, 3]\"},",
            "{\"region_id\":5,\"x\":0,\"y\":50,\"value\":null,\"dimension\":\"\",\"display\":\"[2, 4, 6]\"},",
            "{\"region_id\":4,\"x\":10,\"y\":50,\"value\":2,\"dimension\":\"\",\"display\":\"2\"},",
            "{\"region_id\":0,\"x\":30,\"y\":90,\"value\":25,\"dimension\":\"\",\"display\":\"25\"},",
            "{\"region_id\":6,\"x\":0,\"y\":110,\"value\":8,\"dimension\":\"m\",\"display\":\"8 m\"}",
            "],\"errors\":[]}\n"
        )
    );
    assert_eq!(stderr_text(&out), "");

    for args in [
        vec!["check", path_str],
        vec!["check", "--format", "text", path_str],
    ] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 0, "args={args:?}");
        assert_eq!(stdout_text(&out), "ok: 6 regions\n", "args={args:?}");
        assert_eq!(stderr_text(&out), "", "args={args:?}");
    }

    let out = mathcrab(&["check", "--format=json", path_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(
        stdout_text(&out),
        "{\"ok\":true,\"command\":\"check\",\"source_kind\":\"mcrab\",\"checked\":6,\"errors\":[]}\n"
    );
    assert_eq!(stderr_text(&out), "");
}

#[test]
fn legacy_mcrab_file_and_uppercase_extension_use_native_reader() {
    let temp = TempDir::new();
    let worksheet = native_mcrab_worksheet();
    let canonical = to_mcrab_string(&worksheet).unwrap();
    let path = temp.write("legacy.mcrab", &canonical);
    let path_str = utf8_path(&path);
    let expected_text = native_mcrab_text_output();

    let out = mathcrab(&[path_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), expected_text);
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["run", path_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), expected_text);

    let upper = temp.write("upper.MCRAB", &canonical);
    let out = mathcrab(&["run", "--format", "json", utf8_path(&upper)]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert!(
        stdout_text(&out).contains("\"source_kind\":\"mcrab\""),
        "stdout={}",
        stdout_text(&out)
    );
}

fn rich_text_conversion_worksheet() -> Worksheet {
    let mut worksheet = Worksheet::new("Rich text embedded math");
    worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(Statement::Define {
            name: "x".into(),
            expr: Expr::Number(10.0),
        }),
    );
    let document = RichTextDocument::new(vec![
        Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::plain_run("The doubled value is "),
                InlineNode::embedded_math(
                    100,
                    Statement::Evaluate(Expr::Binary {
                        op: BinOp::Mul,
                        lhs: Box::new(Expr::Ident("x".into())),
                        rhs: Box::new(Expr::Number(2.0)),
                    }),
                ),
                InlineNode::plain_run("."),
            ],
        ),
        Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::embedded_math(
                    101,
                    Statement::Define {
                        name: "y".into(),
                        expr: Expr::Binary {
                            op: BinOp::Add,
                            lhs: Box::new(Expr::Ident("x".into())),
                            rhs: Box::new(Expr::Number(5.0)),
                        },
                    },
                ),
                InlineNode::plain_run(" and "),
                InlineNode::embedded_math(
                    102,
                    Statement::Evaluate(Expr::Binary {
                        op: BinOp::Mul,
                        lhs: Box::new(Expr::Ident("y".into())),
                        rhs: Box::new(Expr::Number(3.0)),
                    }),
                ),
            ],
        ),
    ]);
    worksheet.add(Position { x: 0.0, y: 10.0 }, RegionKind::RichText(document));
    worksheet.add(
        Position { x: 0.0, y: 20.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("y".into())),
            rhs: Box::new(Expr::Ident("x".into())),
        })),
    );
    worksheet
}

#[test]
fn run_and_check_evaluate_rich_text_embedded_math_in_reading_order() {
    let temp = TempDir::new();
    let worksheet = rich_text_conversion_worksheet();
    let path = temp.write("rich_text.mcrab", to_mcrab_string(&worksheet).unwrap());
    let path_str = utf8_path(&path);
    let expected_text = concat!(
        "region 0 (0, 0) → 10\n",
        "region 100 (0, 10) → 20\n",
        "region 101 (0, 10) → 15\n",
        "region 102 (0, 10) → 45\n",
        "region 2 (0, 20) → 25\n"
    );

    let out = mathcrab(&["run", path_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), expected_text);
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["run", "--format", "json", path_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    let json = stdout_text(&out);
    assert!(json.contains("\"ok\":true"), "stdout={json}");
    assert!(
        json.contains("{\"region_id\":100,\"x\":0,\"y\":10,\"value\":20,"),
        "stdout={json}"
    );
    assert!(
        json.contains("{\"region_id\":101,\"x\":0,\"y\":10,\"value\":15,"),
        "stdout={json}"
    );
    assert!(
        json.contains("{\"region_id\":102,\"x\":0,\"y\":10,\"value\":45,"),
        "stdout={json}"
    );
    assert!(
        json.contains("{\"region_id\":2,\"x\":0,\"y\":20,\"value\":25,"),
        "stdout={json}"
    );
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", path_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), "ok: 5 regions\n");
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", "--format", "json", path_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(
        stdout_text(&out),
        "{\"ok\":true,\"command\":\"check\",\"source_kind\":\"mcrab\",\"checked\":5,\"errors\":[]}\n"
    );
    assert_eq!(stderr_text(&out), "");
}

#[test]
fn run_evaluates_embedded_math_inside_collapsed_areas_and_reports_errors() {
    let temp = TempDir::new();
    let mut worksheet = Worksheet::new("Collapsed area embedded math");
    let child_id = worksheet.allocate_region_id().unwrap();
    let child = Region {
        id: child_id,
        pos: Position { x: 0.0, y: 5.0 },
        kind: RegionKind::RichText(RichTextDocument::new(vec![Paragraph::new(
            ParagraphStyle::default(),
            vec![InlineNode::embedded_math(
                50,
                Statement::Define {
                    name: "z".into(),
                    expr: Expr::Number(4.0),
                },
            )],
        )])),
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: mathcrab_document::MathFormat::default(),
        tag: None,
    };
    worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Area(Area {
            collapsed: true,
            show_border: false,
            height: 40.0,
            locked: false,
            protection_hash: None,
            children: vec![child],
        }),
    );
    worksheet.add(
        Position { x: 0.0, y: 100.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Ident("z".into())),
            rhs: Box::new(Expr::Number(2.0)),
        })),
    );
    let path = temp.write("collapsed_area.mcrab", to_mcrab_string(&worksheet).unwrap());
    let path_str = utf8_path(&path);

    let out = mathcrab(&["run", path_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(
        stdout_text(&out),
        concat!("region 50 (0, 5) → 4\n", "region 2 (0, 100) → 8\n")
    );
    assert_eq!(stderr_text(&out), "");

    // Embedded math failures report the embedded id and parent position.
    let mut failing = Worksheet::new("Failing embedded math");
    let document = RichTextDocument::new(vec![Paragraph::new(
        ParagraphStyle::default(),
        vec![InlineNode::embedded_math(
            100,
            Statement::Evaluate(Expr::Ident("missing".into())),
        )],
    )]);
    failing.add(Position { x: 5.0, y: 15.0 }, RegionKind::RichText(document));
    let failing_path = temp.write("failing.mcrab", to_mcrab_string(&failing).unwrap());
    let out = mathcrab(&["run", utf8_path(&failing_path)]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stdout_text(&out), "");
    assert_eq!(
        stderr_text(&out),
        "region 100 (5, 15): this variable is undefined: missing\n"
    );
}

#[test]
fn native_mcrab_eval_errors_report_region_locations() {
    let temp = TempDir::new();
    let mut worksheet = Worksheet::new("Eval error");
    worksheet.add(
        Position { x: 20.0, y: 30.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(Expr::Ident("missing".to_string())),
            rhs: Box::new(Expr::Number(1.0)),
        })),
    );
    worksheet.add(
        Position { x: 0.0, y: 10.0 },
        RegionKind::Text("note".to_string()),
    );
    let path = temp.write("error.mcrab", to_mcrab_string(&worksheet).unwrap());
    let path_str = utf8_path(&path);
    let expected_stderr = "region 0 (20, 30): this variable is undefined: missing\n";

    let out = mathcrab(&["run", path_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stdout_text(&out), "");
    assert_eq!(stderr_text(&out), expected_stderr);

    let out = mathcrab(&["run", "--format", "json", path_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(
        stdout_text(&out),
        concat!(
            "{\"ok\":false,\"command\":\"run\",\"source_kind\":\"mcrab\",\"results\":[],\"errors\":[",
            "{\"region_id\":0,\"x\":20,\"y\":30,\"message\":\"this variable is undefined: missing\"}",
            "]}\n"
        )
    );
    assert_eq!(stderr_text(&out), expected_stderr);

    let out = mathcrab(&["check", path_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(stdout_text(&out), "");
    assert_eq!(stderr_text(&out), expected_stderr);

    let out = mathcrab(&["check", "--format", "json", path_str]);
    assert_eq!(exit_code(&out), 1);
    assert_eq!(
        stdout_text(&out),
        concat!(
            "{\"ok\":false,\"command\":\"check\",\"source_kind\":\"mcrab\",\"checked\":1,\"errors\":[",
            "{\"region_id\":0,\"x\":20,\"y\":30,\"message\":\"this variable is undefined: missing\"}",
            "]}\n"
        )
    );
    assert_eq!(stderr_text(&out), expected_stderr);
}

#[test]
fn malformed_and_missing_native_mcrab_fail_closed() {
    let temp = TempDir::new();

    let missing = temp.path().join("missing.mcrab");
    let missing_str = utf8_path(&missing);
    for args in [vec!["run", missing_str], vec!["check", missing_str]] {
        let out = mathcrab(&args);
        assert_eq!(exit_code(&out), 3, "args={args:?}");
        assert_eq!(stdout_text(&out), "", "args={args:?}");
        let stderr = stderr_text(&out);
        assert!(stderr.contains("cannot read"), "stderr={stderr}");
        assert!(!stderr.contains("panicked"), "stderr={stderr}");
    }
    let out = mathcrab(&["run", "--format", "json", missing_str]);
    assert_eq!(exit_code(&out), 3);
    let stdout = stdout_text(&out);
    assert!(stdout.contains("\"ok\":false"), "stdout={stdout}");
    assert!(
        stdout.contains("\"source_kind\":\"mcrab\""),
        "stdout={stdout}"
    );
    assert!(
        stdout.contains("\"errors\":[{\"message\":\"cannot read"),
        "stdout={stdout}"
    );
    assert!(stderr_text(&out).contains("cannot read"));

    // A valid native worksheet explicitly forced through the .mcdx importer
    // reports mcdx source kind and fails as an import error.
    let native = temp.write(
        "forced.mcrab",
        to_mcrab_string(&native_mcrab_worksheet()).unwrap(),
    );
    let out = mathcrab(&["run", "--mcdx", "--format", "json", utf8_path(&native)]);
    assert_eq!(exit_code(&out), 4);
    let stdout = stdout_text(&out);
    assert!(
        stdout.contains("\"source_kind\":\"mcdx\""),
        "stdout={stdout}"
    );
    assert!(stdout.contains("\"ok\":false"), "stdout={stdout}");
    assert!(stderr_text(&out).contains("cannot import"));

    let invalid_json = temp.write("invalid-json.mcrab", b"not json");
    let invalid_utf8 = temp.write("invalid-utf8.mcrab", [0xff, 0xfe, 0x00]);
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend_from_slice(to_mcrab_string(&Worksheet::new("")).unwrap().as_bytes());
    let bom_path = temp.write("bom.mcrab", bom);
    let bad_format = temp.write(
        "bad-format.mcrab",
        br#"{"format":"other","version":0,"title":"","pages":[{"width":612.0,"height":792.0}],"regions":[],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
    );
    let bad_version = temp.write(
        "bad-version.mcrab",
        br#"{"format":"mathcrab.worksheet","version":1,"title":"","pages":[{"width":612.0,"height":792.0}],"regions":[],"settings":{"unit_system":"si","show_units":true,"precision":4}}"#,
    );
    let unknown_field = temp.write(
        "unknown.mcrab",
        br#"{"format":"mathcrab.worksheet","version":0,"title":"","pages":[{"width":612.0,"height":792.0}],"regions":[],"settings":{"unit_system":"si","show_units":true,"precision":4},"bogus":1}"#,
    );
    let cases = [
        (&invalid_json, "invalid JSON"),
        (&invalid_utf8, "invalid UTF-8"),
        (&bom_path, "UTF-8 BOM"),
        (&bad_format, "unsupported .mcrab format"),
        (&bad_version, "unsupported .mcrab version"),
        (&unknown_field, "unknown field"),
    ];

    for (path, expected) in cases {
        let path_str = utf8_path(path);
        for command in ["run", "check"] {
            let out = mathcrab(&[command, path_str]);
            assert_eq!(exit_code(&out), 4, "{command} {expected}");
            assert_eq!(stdout_text(&out), "", "{command} {expected}");
            let stderr = stderr_text(&out);
            assert!(stderr.contains("cannot load"), "stderr={stderr}");
            assert!(stderr.contains(expected), "stderr={stderr}");
            assert!(!stderr.contains("panicked"), "stderr={stderr}");
        }

        let out = mathcrab(&["run", "--format", "json", path_str]);
        assert_eq!(exit_code(&out), 4, "json run {expected}");
        let stdout = stdout_text(&out);
        assert!(stdout.contains("\"ok\":false"), "stdout={stdout}");
        assert!(
            stdout.contains("\"source_kind\":\"mcrab\""),
            "stdout={stdout}"
        );
        assert!(
            stdout.contains("\"errors\":[{\"message\":\"cannot load"),
            "stdout={stdout}"
        );
        let stderr = stderr_text(&out);
        assert!(stderr.contains(expected), "stderr={stderr}");

        let out = mathcrab(&["check", "--format", "json", path_str]);
        assert_eq!(exit_code(&out), 4, "json check {expected}");
        let stdout = stdout_text(&out);
        assert!(stdout.contains("\"command\":\"check\""), "stdout={stdout}");
        assert!(
            stdout.contains("\"source_kind\":\"mcrab\""),
            "stdout={stdout}"
        );
        assert!(stdout.contains("\"checked\":0"), "stdout={stdout}");
        assert!(stdout.contains("\"ok\":false"), "stdout={stdout}");
    }

    let out = mathcrab(&[utf8_path(&invalid_json)]);
    assert_eq!(exit_code(&out), 4);
    assert_eq!(stdout_text(&out), "");
    assert!(stderr_text(&out).contains("cannot load"));
}

#[test]
fn convert_mcdx_to_mcrab_is_canonical_and_runs() {
    let temp = TempDir::new();
    let fixture = valid_mcdx_fixture();
    let input = temp.write("example.mcdx", &fixture);
    let output = temp.path().join("converted.mcrab");
    let input_str = utf8_path(&input);
    let output_str = utf8_path(&output);

    let out = mathcrab(&["convert", input_str, output_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(
        stdout_text(&out),
        format!(
            "converted {} -> {} (5 regions)\n",
            input.display(),
            output.display()
        )
    );
    assert_eq!(stderr_text(&out), "");

    let imported = read_mcdx_bytes(&fixture).unwrap();
    let expected_canonical = to_mcrab_string(&imported).unwrap();
    let bytes = fs::read(&output).unwrap();
    assert_eq!(bytes, expected_canonical.as_bytes());
    let loaded = read_mcrab_path(&output).unwrap();
    assert_eq!(loaded, imported);
    assert_eq!(loaded.regions().len(), 5);
    assert_eq!(
        loaded.regions()[2].kind,
        RegionKind::Text("Example".to_string())
    );
    assert_eq!(
        to_mcrab_string(&loaded).unwrap().as_bytes(),
        bytes.as_slice()
    );

    let expected_run = concat!(
        "region 1 (99, 126) → 2\n",
        "region 3 (79.5, 184.5) → 6\n",
        "region 0 (81, 222) → 8\n",
        "region 4 (72, 237) → 8 m\n"
    );
    let out = mathcrab(&["run", input_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), expected_run);

    let out = mathcrab(&["run", output_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(stdout_text(&out), expected_run);
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["run", "--format", "json", output_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(
        stdout_text(&out),
        concat!(
            "{\"ok\":true,\"command\":\"run\",\"source_kind\":\"mcrab\",\"results\":[",
            "{\"region_id\":1,\"x\":99,\"y\":126,\"value\":2,\"dimension\":\"\",\"display\":\"2\"},",
            "{\"region_id\":3,\"x\":79.5,\"y\":184.5,\"value\":6,\"dimension\":\"\",\"display\":\"6\"},",
            "{\"region_id\":0,\"x\":81,\"y\":222,\"value\":8,\"dimension\":\"\",\"display\":\"8\"},",
            "{\"region_id\":4,\"x\":72,\"y\":237,\"value\":8,\"dimension\":\"m\",\"display\":\"8 m\"}",
            "],\"errors\":[]}\n"
        )
    );
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", output_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), "ok: 4 regions\n");
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", "--format", "json", output_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(
        stdout_text(&out),
        "{\"ok\":true,\"command\":\"check\",\"source_kind\":\"mcrab\",\"checked\":4,\"errors\":[]}\n"
    );
    assert_eq!(stderr_text(&out), "");
}

#[test]
fn convert_json_and_overwrite_and_write_failures() {
    let temp = TempDir::new();
    let input = temp.write("example.mcdx", valid_mcdx_fixture());
    let input_str = utf8_path(&input);
    let output = temp.path().join("converted.mcrab");
    let output_str = utf8_path(&output);

    let out = mathcrab(&["convert", "--format", "json", input_str, output_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(
        stdout_text(&out),
        format!(
            "{{\"ok\":true,\"command\":\"convert\",\"source_kind\":\"mcdx\",\"target_kind\":\"mcrab\",\"input\":\"{}\",\"output\":\"{}\",\"regions\":5}}\n",
            json_escape(&input.display().to_string()),
            json_escape(&output.display().to_string())
        )
    );
    assert_eq!(stderr_text(&out), "");
    let original = fs::read(&output).unwrap();

    let out = mathcrab(&["convert", input_str, output_str]);
    assert_eq!(exit_code(&out), 3);
    assert_eq!(stdout_text(&out), "");
    let stderr = stderr_text(&out);
    assert!(
        stderr.contains("output file already exists"),
        "stderr={stderr}"
    );
    assert!(stderr.contains("--force"), "stderr={stderr}");
    assert!(!stderr.contains("panicked"), "stderr={stderr}");
    assert_eq!(fs::read(&output).unwrap(), original);

    let out = mathcrab(&["convert", "--format", "json", input_str, output_str]);
    assert_eq!(exit_code(&out), 3);
    let stdout = stdout_text(&out);
    assert!(stdout.contains("\"ok\":false"), "stdout={stdout}");
    assert!(
        stdout.contains("\"command\":\"convert\""),
        "stdout={stdout}"
    );
    assert!(
        stdout.contains("\"target_kind\":\"mcrab\""),
        "stdout={stdout}"
    );
    assert!(
        stdout.contains("output file already exists"),
        "stdout={stdout}"
    );
    assert!(stderr_text(&out).contains("output file already exists"));
    assert_eq!(fs::read(&output).unwrap(), original);

    let out = mathcrab(&["convert", "--force", input_str, output_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(
        stdout_text(&out),
        format!(
            "converted {} -> {} (5 regions)\n",
            input.display(),
            output.display()
        )
    );
    assert_eq!(fs::read(&output).unwrap(), original);

    // Failed imports never create or overwrite output files.
    let broken = temp.write("broken.mcdx", b"this is not a zip archive");
    let broken_str = utf8_path(&broken);
    let new_output = temp.path().join("new.mcrab");
    let new_output_str = utf8_path(&new_output);
    let out = mathcrab(&["convert", broken_str, new_output_str]);
    assert_eq!(exit_code(&out), 4);
    assert_eq!(stdout_text(&out), "");
    let stderr = stderr_text(&out);
    assert!(stderr.contains("cannot import"), "stderr={stderr}");
    assert!(stderr.contains("zip error"), "stderr={stderr}");
    assert!(!stderr.contains("panicked"), "stderr={stderr}");
    assert!(!new_output.exists());

    let out = mathcrab(&["convert", "--format", "json", broken_str, new_output_str]);
    assert_eq!(exit_code(&out), 4);
    let stdout = stdout_text(&out);
    assert!(stdout.contains("\"ok\":false"), "stdout={stdout}");
    assert!(stdout.contains("cannot import"), "stdout={stdout}");
    assert!(!new_output.exists());

    let out = mathcrab(&["convert", "--force", broken_str, output_str]);
    assert_eq!(exit_code(&out), 4);
    assert_eq!(fs::read(&output).unwrap(), original);

    let missing_input = temp.path().join("missing.mcdx");
    let out = mathcrab(&["convert", utf8_path(&missing_input), new_output_str]);
    assert_eq!(exit_code(&out), 3);
    assert_eq!(stdout_text(&out), "");
    assert!(stderr_text(&out).contains("cannot read"));
    assert!(!new_output.exists());

    let unsupported = temp.write(
        "unsupported.mcdx",
        mcdx_with_regions(
            r#"<region region-id="0"><math><ml:chem><ml:real>1</ml:real></ml:chem></math></region>"#,
        ),
    );
    let out = mathcrab(&["convert", utf8_path(&unsupported), new_output_str]);
    assert_eq!(exit_code(&out), 4);
    assert!(stderr_text(&out).contains("unsupported math element: chem"));
    assert!(!new_output.exists());

    let no_parent = temp.path().join("missing-dir").join("out.mcrab");
    let out = mathcrab(&["convert", input_str, utf8_path(&no_parent)]);
    assert_eq!(exit_code(&out), 3);
    assert_eq!(stdout_text(&out), "");
    assert!(stderr_text(&out).contains("cannot write"));
    assert!(!no_parent.exists());

    let blocked = temp.path().join("blocked.mcrab");
    fs::create_dir(&blocked).unwrap();
    let out = mathcrab(&["convert", input_str, utf8_path(&blocked)]);
    assert_eq!(exit_code(&out), 3);
    assert!(stderr_text(&out).contains("output file already exists"));
    let out = mathcrab(&["convert", "--force", input_str, utf8_path(&blocked)]);
    assert_eq!(exit_code(&out), 3);
    assert!(stderr_text(&out).contains("cannot write"));
    assert!(blocked.is_dir());
}

#[test]
fn convert_usage_errors_exit_2_with_stderr_message() {
    let temp = TempDir::new();
    let input = temp.write("example.mcdx", valid_mcdx_fixture());
    let input_str = utf8_path(&input);
    let output = temp.path().join("out.mcrab");
    let output_str = utf8_path(&output);
    let bad_output = temp.path().join("out.txt");
    let bad_output_str = utf8_path(&bad_output);

    let cases: [(&[&str], &str); 8] = [
        (&["convert"], "missing input path for 'convert'"),
        (&["convert", input_str], "missing output path for 'convert'"),
        (
            &["convert", input_str, output_str, "extra"],
            "unexpected extra argument",
        ),
        (
            &["convert", input_str, bad_output_str],
            "must have a .mcrab extension",
        ),
        (&["convert", "--format"], "requires a value"),
        (
            &["convert", "--format", "xml", input_str, output_str],
            "invalid --format value 'xml'",
        ),
        (
            &["convert", "--bogus", input_str, output_str],
            "unknown option '--bogus'",
        ),
        (
            &["convert", "--mcdx", input_str, output_str],
            "unknown option '--mcdx'",
        ),
    ];

    for (args, expected) in cases {
        let out = mathcrab(args);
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
        assert!(
            !stderr.contains("panicked"),
            "args={args:?} stderr={stderr}"
        );
    }
    assert!(!output.exists());
    assert!(!bad_output.exists());
}

// --- synthetic `.mcdx` fixture helpers ---------------------------------------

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

fn valid_mcdx_fixture() -> Vec<u8> {
    mcdx_with_regions(
        r#"
        <region region-id="0" top="200" left="12">
          <math>
            <ml:eval>
              <ml:apply>
                <ml:plus/>
                <ml:id>y</ml:id>
                <ml:id>x</ml:id>
              </ml:apply>
            </ml:eval>
          </math>
        </region>
        <region region-id="1" top="72" left="36">
          <math>
            <ml:define>
              <ml:id>x</ml:id>
              <ml:real>2</ml:real>
            </ml:define>
          </math>
        </region>
        <region region-id="2" top="100" left="0">
          <text>
            <FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <Paragraph><Run>Example</Run></Paragraph>
            </FlowDocument>
          </text>
        </region>
        <region region-id="3" top="150" left="10">
          <math>
            <ml:define>
              <ml:id>y</ml:id>
              <ml:apply>
                <ml:mult/>
                <ml:id>x</ml:id>
                <ml:real>3</ml:real>
              </ml:apply>
            </ml:define>
          </math>
        </region>
        <region region-id="4" top="220" left="0">
          <math>
            <ml:eval>
              <ml:apply>
                <ml:mult/>
                <ml:apply>
                  <ml:plus/>
                  <ml:id>y</ml:id>
                  <ml:id>x</ml:id>
                </ml:apply>
                <ml:id>m</ml:id>
              </ml:apply>
            </ml:eval>
          </math>
        </region>
        "#,
    )
}

fn error_mcdx_fixture() -> Vec<u8> {
    mcdx_with_regions(
        r#"
        <region region-id="0" top="10" left="20">
          <math>
            <ml:eval>
              <ml:apply>
                <ml:plus/>
                <ml:id>missing</ml:id>
                <ml:real>1</ml:real>
              </ml:apply>
            </ml:eval>
          </math>
        </region>
        "#,
    )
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
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[test]
fn worksheet_settings_control_cli_display_precision_and_unit_visibility() {
    let temp = TempDir::new();
    let mut ws = Worksheet::new("Settings");
    ws.settings.precision = 3;
    ws.settings.show_units = false;
    ws.add(
        Position { x: 0.0, y: 10.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Div,
            lhs: Box::new(Expr::Number(1.0)),
            rhs: Box::new(Expr::Number(3.0)),
        })),
    );
    ws.add(
        Position { x: 0.0, y: 20.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Binary {
            op: BinOp::Mul,
            lhs: Box::new(Expr::Number(5.0)),
            rhs: Box::new(Expr::Ident("m".to_string())),
        })),
    );
    let path = temp.write("settings.mcrab", to_mcrab_string(&ws).unwrap());
    let out = mathcrab(&["run", utf8_path(&path)]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert_eq!(
        stdout_text(&out),
        "region 0 (0, 10) → 0.333\nregion 1 (0, 20) → 5\n"
    );
    let out = mathcrab(&["run", "--format", "json", utf8_path(&path)]);
    assert_eq!(exit_code(&out), 0);
    let stdout = stdout_text(&out);
    assert!(stdout.contains("\"display\":\"0.333\""), "stdout={stdout}");
    assert!(stdout.contains("\"display\":\"5\""), "stdout={stdout}");
}

#[test]
fn convert_html_and_rtf_exports_and_reports_mcdx_warnings() {
    let temp = TempDir::new();
    let input = temp.write(
        "warning.mcdx",
        mcdx_with_regions(
            r#"
            <region region-id="0" top="10" left="0">
              <math><ml:define><ml:id>x</ml:id><ml:real>6</ml:real></ml:define></math>
            </region>
            <region region-id="1" top="40" left="0">
              <math><ml:eval><ml:apply><ml:mult/><ml:id>x</ml:id><ml:real>7</ml:real></ml:apply></ml:eval></math>
            </region>
            <region region-id="2" top="80" left="0">
              <text><FlowDocument xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><Paragraph><Run>Styled note</Run></Paragraph></FlowDocument></text>
            </region>
            <region region-id="3" top="120" left="0">
              <excelComponent resultRef="9"><regions/></excelComponent>
            </region>
            "#,
        ),
    );
    let input_str = utf8_path(&input);

    let html_path = temp.path().join("out.html");
    let html_str = utf8_path(&html_path);
    let out = mathcrab(&["convert", input_str, html_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert!(
        stdout_text(&out).contains("(3 regions)"),
        "stdout={}",
        stdout_text(&out)
    );
    let stderr = stderr_text(&out);
    assert!(
        stderr.contains("warning: region 3")
            && stderr.contains("unsupported_control")
            && stderr.contains("excelComponent"),
        "stderr={stderr}"
    );
    let html = fs::read_to_string(&html_path).unwrap();
    assert!(html.starts_with("<!DOCTYPE html>"), "html={html}");
    assert!(html.contains("<math xmlns=\"http://www.w3.org/1998/Math/MathML\""));
    assert!(html.contains("Styled note"));
    assert!(html.trim_end().ends_with("</html>"));

    let rtf_path = temp.path().join("out.rtf");
    let rtf_str = utf8_path(&rtf_path);
    let out = mathcrab(&["convert", "--format", "json", input_str, rtf_str]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    let stdout = stdout_text(&out);
    assert!(
        stdout.contains("\"target_kind\":\"rtf\""),
        "stdout={stdout}"
    );
    assert!(stdout.contains("\"regions\":3"), "stdout={stdout}");
    assert!(stdout.contains("\"warnings\":["), "stdout={stdout}");
    assert!(
        stderr_text(&out).contains("unsupported_control"),
        "stderr={}",
        stderr_text(&out)
    );
    let rtf = fs::read_to_string(&rtf_path).unwrap();
    assert!(rtf.starts_with("{\\rtf1"), "rtf={rtf}");
    assert!(rtf.contains("Styled note"));
    assert!(rtf.contains("42"));
    assert!(rtf.trim_end().ends_with('}'));

    // Explicit --format html accepts .htm and rejects mismatched extensions.
    let htm_path = temp.path().join("out.htm");
    let out = mathcrab(&[
        "convert",
        "--format",
        "html",
        input_str,
        utf8_path(&htm_path),
    ]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    assert!(
        fs::read_to_string(&htm_path)
            .unwrap()
            .starts_with("<!DOCTYPE html>")
    );

    let bad_html = temp.path().join("bad.html");
    let out = mathcrab(&[
        "convert",
        input_str,
        utf8_path(&bad_html),
        "--format",
        "rtf",
    ]);
    assert_eq!(exit_code(&out), 2);
    assert!(stderr_text(&out).contains(".rtf extension"));
    assert!(!bad_html.exists());

    let bad_rtf = temp.path().join("bad.rtf");
    let out = mathcrab(&[
        "convert",
        "--format",
        "html",
        input_str,
        utf8_path(&bad_rtf),
    ]);
    assert_eq!(exit_code(&out), 2);
    assert!(stderr_text(&out).contains(".html or .htm extension"));
    assert!(!bad_rtf.exists());
}

#[test]
fn solve_block_results_propagate_in_worksheet_run() {
    fn child(id: u64, role: SolveBlockRole, source: &str) -> SolveBlockChild {
        SolveBlockChild {
            role,
            region: Region {
                id,
                pos: Position::default(),
                kind: RegionKind::Math(parse_statement(source).unwrap()),
                disable_calc: false,
                show_border: false,
                optimize: false,
                display_unit: None,
                result_format: None,
                math_format: MathFormat::default(),
                tag: None,
            },
        }
    }

    let mut ws = Worksheet::new("solve block");
    ws.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(parse_statement("x := 1").unwrap()),
    );
    let block = ws.add(
        Position { x: 0.0, y: 20.0 },
        RegionKind::SolveBlock(SolveBlock {
            children: vec![
                child(100, SolveBlockRole::Constraint, "x^2 == 4"),
                child(101, SolveBlockRole::Solver, "x := find(x)"),
            ],
        }),
    );
    let downstream = ws.add(
        Position { x: 0.0, y: 40.0 },
        RegionKind::Math(parse_statement("x + 1").unwrap()),
    );
    let temp = TempDir::new();
    let path = temp.write("solve.mcrab", to_mcrab_string(&ws).unwrap());
    let out = mathcrab(&["run", "--format", "json", utf8_path(&path)]);
    assert_eq!(exit_code(&out), 0, "stderr={}", stderr_text(&out));
    let stdout = stdout_text(&out);
    assert!(
        stdout.contains(&format!("\"region_id\":{block}")),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "{{\"region_id\":{downstream},\"x\":0,\"y\":40,\"value\":3"
        )),
        "{stdout}"
    );
    assert!(stdout.contains("\"errors\":[]"), "{stdout}");
    assert_eq!(stderr_text(&out), "");
}
