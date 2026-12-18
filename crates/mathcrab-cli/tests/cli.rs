use std::path::PathBuf;
use std::process::Command;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_mathcrab")
}

#[test]
fn evaluates_expression_flag() {
    let output = Command::new(binary())
        .args(["-e", "3 + 4i"])
        .output()
        .expect("run mathcrab");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    assert!(stdout.contains("3 + 4i"), "{stdout}");
}

#[test]
fn preserves_newton_example_output() {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.pop();
    path.pop();
    path.push("examples/worksheets/newton.mcrab");
    let output = Command::new(binary())
        .arg(&path)
        .output()
        .expect("run mathcrab");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    assert!(stdout.contains("→ 735.75 m·kg·s^-2"), "{stdout}");
    assert!(stdout.contains("→ 2207.25 m^2·kg·s^-2"), "{stdout}");
}

#[test]
fn reports_errors_with_line_numbers_and_failure_exit() {
    let output = Command::new(binary())
        .args(["-e", "1 / 0"])
        .output()
        .expect("run mathcrab");
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("utf8");
    assert!(stderr.contains("line 1: division by zero"), "{stderr}");
}

#[test]
fn prints_vectors_matrices_and_ranges() {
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
        let output = Command::new(binary())
            .args(["-e", expr])
            .output()
            .expect("run mathcrab");
        assert!(
            output.status.success(),
            "expr: {expr}, stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).expect("utf8");
        assert!(stdout.contains(expected), "expr: {expr}, stdout: {stdout}");
    }
}

#[test]
fn reports_array_and_range_errors() {
    let cases = [
        (
            "[1, 2, 3][3]",
            "line 1: index 3 out of bounds for index (length 3)",
        ),
        (
            "[1, 2; 3, 4][2, 0]",
            "line 1: index 2 out of bounds for row (length 2)",
        ),
        ("0, 0 .. 5", "line 1: invalid range: step must be non-zero"),
        (
            "0..2000000",
            "line 1: range exceeds maximum length of 1000000",
        ),
        (
            "[1, 2] * [3, 4]",
            "line 1: expected a matrix or scalar for vector multiplication, found a vector",
        ),
    ];
    for (expr, expected) in cases {
        let output = Command::new(binary())
            .args(["-e", expr])
            .output()
            .expect("run mathcrab");
        assert!(!output.status.success(), "expr: {expr}");
        let stderr = String::from_utf8(output.stderr).expect("utf8");
        assert!(stderr.contains(expected), "expr: {expr}, stderr: {stderr}");
    }
}

#[test]
fn prints_new_value_kinds() {
    let cases = [
        ("20 °C + 5 K", "25 °C"),
        ("true && !false", "true"),
        ("\"hello\" + \" world\"", "\"hello world\""),
        ("abs((3 + 4i) Ω)", "5 Ω"),
        ("sin(0)", "0"),
    ];
    for (expr, expected) in cases {
        let output = Command::new(binary())
            .args(["-e", expr])
            .output()
            .expect("run mathcrab");
        assert!(output.status.success(), "expr: {expr}");
        let stdout = String::from_utf8(output.stdout).expect("utf8");
        assert!(stdout.contains(expected), "expr: {expr}, stdout: {stdout}");
    }
}

fn temp_worksheet(name: &str, contents: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "mathcrab-wp11-{}-{}-{name}.mcrab",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    std::fs::write(&path, contents).expect("write temp worksheet");
    path
}

#[test]
fn evaluates_function_worksheet_definitions_and_calls() {
    let path = temp_worksheet(
        "functions",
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
    let output = Command::new(binary())
        .arg(&path)
        .output()
        .expect("run mathcrab");
    let _ = std::fs::remove_file(&path);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    assert!(stdout.contains("→ 25"), "{stdout}");
    assert!(stdout.contains("→ 6"), "{stdout}");
    assert!(stdout.contains("→ 120"), "{stdout}");
    assert!(stdout.contains("→ 6 m^2"), "{stdout}");
}

#[test]
fn reports_function_errors_with_line_numbers() {
    let path = temp_worksheet(
        "function_errors",
        "f(x, y) := x + y\n\
         f(1) =\n\
         fact(n) := if(n <= 1, 1, n * fact(n - 1))\n\
         fact(100000) =\n\
         bad(x, x) := x\n",
    );
    let output = Command::new(binary())
        .arg(&path)
        .output()
        .expect("run mathcrab");
    let _ = std::fs::remove_file(&path);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("utf8");
    assert!(
        stderr.contains("line 2: function f expects 2 argument(s), got 1"),
        "{stderr}"
    );
    assert!(
        stderr.contains("line 4: recursion limit of 256 exceeded while calling fact"),
        "{stderr}"
    );
    assert!(
        stderr.contains("line 5: parse error") && stderr.contains("duplicate parameter name: x"),
        "{stderr}"
    );

    let output = Command::new(binary())
        .args(["-e", "f(1)"])
        .output()
        .expect("run mathcrab");
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("utf8");
    assert!(
        stderr.contains("line 1: this function is undefined: f"),
        "{stderr}"
    );
}
