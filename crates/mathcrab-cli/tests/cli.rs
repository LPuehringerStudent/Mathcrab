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
fn prints_new_value_kinds() {
    let cases = [
        ("20 °C + 5 K", "25 °C"),
        ("true && !false", "true"),
        ("\"hello\" + \" world\"", "\"hello world\""),
        ("abs((3 + 4i) Ω)", "5 Ω"),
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
