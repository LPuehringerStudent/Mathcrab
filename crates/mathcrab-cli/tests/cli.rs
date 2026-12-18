use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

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
        "sample.mcrab",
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
    assert!(stdout.contains("→ 735.75 m·kg·s^-2\n"), "stdout={stdout}");
    assert!(
        stdout.contains("→ 2207.25 m^2·kg·s^-2\n"),
        "stdout={stdout}"
    );
    assert_eq!(stderr_text(&out), "");

    let out = mathcrab(&["check", path_str]);
    assert_eq!(exit_code(&out), 0);
    assert_eq!(stdout_text(&out), "ok: 7 statements\n");
    assert_eq!(stderr_text(&out), "");
}

#[test]
fn run_text_json_format_is_deterministic() {
    let temp = TempDir::new();
    let path = temp.write("units.mcrab", "x := 2 m\ny := x * 3\nx + y =\n");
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
    let path = temp.write("errors.mcrab", "1 + 2 =\nnope =\nbad (\n");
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
    let path = temp.write("division.mcrab", "1/0 =\n");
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
    let valid = temp.write("valid.mcrab", "x := 2\ny := x + 1\nx =\ny =\n");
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

    let invalid = temp.write("invalid.mcrab", "x := 2\ny := unknown + 1\nx =\nbad (\n");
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
        ("empty.mcrab", b"", 0),
        ("comments.mcrab", b"# only a comment\n\n   \n", 0),
        ("parens.mcrab", b"((((\n", 1),
        ("number.mcrab", b"1e+ =\n", 1),
        ("char.mcrab", b"1 + \"\n", 1),
        ("unicode.mcrab", "π =\n".as_bytes(), 0),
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

    let binary = temp.write("binary.mcrab", [0xffu8, 0xfe, 0x00]);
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
    let path = temp.write("sheet.mcrab", "1 + 1 =\n");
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
    for args in [vec!["--help"], vec!["-h"], vec!["run", "--help"]] {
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
        "region 1 (36, 72) → 2\n",
        "region 3 (10, 150) → 6\n",
        "region 0 (12, 200) → 8\n",
        "region 4 (0, 220) → 8 m\n"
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
            "{\"region_id\":1,\"x\":36,\"y\":72,\"value\":2,\"dimension\":\"\",\"display\":\"2\"},",
            "{\"region_id\":3,\"x\":10,\"y\":150,\"value\":6,\"dimension\":\"\",\"display\":\"6\"},",
            "{\"region_id\":0,\"x\":12,\"y\":200,\"value\":8,\"dimension\":\"\",\"display\":\"8\"},",
            "{\"region_id\":4,\"x\":0,\"y\":220,\"value\":8,\"dimension\":\"m\",\"display\":\"8 m\"}",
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
    let expected_stderr = "region 0 (20, 10): this variable is undefined: missing\n";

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
            "{\"region_id\":0,\"x\":20,\"y\":10,\"message\":\"this variable is undefined: missing\"}",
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
            r#"<region region-id="0"><math><ml:matrix><ml:real>1</ml:real></ml:matrix></math></region>"#,
        ),
    );
    let out = mathcrab(&["import", utf8_path(&unsupported)]);
    assert_eq!(exit_code(&out), 4);
    assert!(
        stderr_text(&out).contains("unsupported math element: matrix"),
        "stderr={}",
        stderr_text(&out)
    );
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
        ("0 cm..10 cm", "0, 1 .. 10 cm"),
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
            "[1, 2] * [3, 4]",
            "line 1: expected a matrix or scalar for vector multiplication, found a vector\n",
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
        "functions.mcrab",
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
        "function_errors.mcrab",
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
        "values.mcrab",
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
            <ml:apply>
              <ml:mult/>
              <ml:apply>
                <ml:plus/>
                <ml:id>y</ml:id>
                <ml:id>x</ml:id>
              </ml:apply>
              <ml:id>m</ml:id>
            </ml:apply>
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
