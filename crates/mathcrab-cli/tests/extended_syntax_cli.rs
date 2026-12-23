//! CLI tests for admission of calculus, programs, extended operators and
//! symbolic evaluation through `-e`, `run` and `check --format json`.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("mathcrab-cli-extended-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).expect("create scratch dir");
        Self { dir }
    }
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.join(name);
        fs::write(&path, text).expect("write scratch worksheet");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn mathcrab(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mathcrab"))
        .args(args)
        .output()
        .expect("run mathcrab")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}
fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}
fn line_output(input: &str, display: &str) -> String {
    format!("{input:<40} → {display}\n")
}

#[test]
fn evaluate_symbolic_statements_in_eval_and_text_worksheets() {
    let out = mathcrab(&["-e", "(x+1)^3 -> expand"]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert_eq!(
        stdout(&out),
        line_output("(x+1)^3 -> expand", "1 + 3*x + 3*x^2 + x^3")
    );
    assert_eq!(stderr(&out), "");

    let out = mathcrab(&["-e", "expand((x+1)^3) ->"]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert_eq!(
        stdout(&out),
        line_output("expand((x+1)^3) ->", "1 + 3*x + 3*x^2 + x^3")
    );

    let out = mathcrab(&["-e", "x^2 - 1 -> factor"]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert_eq!(
        stdout(&out),
        line_output("x^2 - 1 -> factor", "(-1 + x)*(1 + x)")
    );

    let out = mathcrab(&["-e", "(x+1)^3 → expand -> factor"]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert!(stdout(&out).contains("→"));
    assert_eq!(stderr(&out), "");

    let scratch = Scratch::new();
    let path = scratch.write("symbolic.txt", "x^2 - 1 -> factor\n(x+1)^3 -> expand\n");
    let path_str = path.to_str().unwrap();
    let out = mathcrab(&["run", path_str]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert_eq!(
        stdout(&out),
        format!(
            "{}{}",
            line_output("x^2 - 1 -> factor", "(-1 + x)*(1 + x)"),
            line_output("(x+1)^3 -> expand", "1 + 3*x + 3*x^2 + x^3")
        )
    );

    let out = mathcrab(&["run", "--format", "json", path_str]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    let json = stdout(&out);
    assert!(json.contains("\"ok\":true"), "{json}");
    assert!(json.contains("\"display\":\"(-1 + x)*(1 + x)\""), "{json}");
    assert!(
        json.contains("\"display\":\"1 + 3*x + 3*x^2 + x^3\""),
        "{json}"
    );
    assert!(json.contains("\"value\":null"), "{json}");

    let out = mathcrab(&["check", "--format", "json", path_str]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "{\"ok\":true,\"command\":\"check\",\"source_kind\":\"text\",\"checked\":2,\"errors\":[]}\n"
    );
}

#[test]
fn calculus_and_program_worksheets_run_and_check_cleanly() {
    let out = mathcrab(&["-e", "int(sin(x), x, 0, pi) ="]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert_eq!(stdout(&out), line_output("int(sin(x), x, 0, pi) =", "2"));

    let out = mathcrab(&["-e", "sum(k^2, k, 1, 5) ="]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert_eq!(stdout(&out), line_output("sum(k^2, k, 1, 5) =", "55"));

    let out = mathcrab(&["-e", "f(n) := { s <- 0; for k in 1..n { s <- s + k }; s }"]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert_eq!(
        stdout(&out),
        line_output(
            "f(n) := { s <- 0; for k in 1..n { s <- s + k }; s }",
            "f(n)"
        )
    );

    let scratch = Scratch::new();
    let path = scratch.write(
        "calculus_program.txt",
        concat!(
            "f(n) := { s <- 0; for k in 1..n { s <- s + k }; s }\n",
            "f(10) =\n",
            "int(sin(x), x, 0, pi) =\n",
            "sum(k^2, k, 1, 5) =\n",
            "prod(k, k, 1, 5) =\n",
            "x := 2\n",
            "d/dx x^2 =\n",
            "lim(sin(x)/x, x, 0) =\n",
        ),
    );
    let path_str = path.to_str().unwrap();
    let out = mathcrab(&["run", path_str]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("→ 55\n"), "{text}");
    assert!(text.contains("→ 2\n"), "{text}");
    assert!(text.contains("→ 120\n"), "{text}");
    assert!(text.contains("→ 4\n"), "{text}");
    let limit_line = text
        .lines()
        .find(|line| line.starts_with("lim(sin(x)/x, x, 0) ="))
        .expect("limit result line");
    let limit_value: f64 = limit_line
        .split('→')
        .nth(1)
        .expect("arrow")
        .trim()
        .parse()
        .expect("numeric limit value");
    assert!((limit_value - 1.0).abs() < 1e-6, "{limit_value}");
    assert_eq!(stderr(&out), "");
    let out = mathcrab(&["check", "--format", "json", path_str]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert!(stdout(&out).contains("\"ok\":true"));
}

#[test]
fn symbolic_assume_comparisons_and_modifiers_run_cleanly() {
    let out = mathcrab(&["-e", "sqrt(x^2) -> assume(x > 0) -> simplify"]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert_eq!(
        stdout(&out),
        line_output("sqrt(x^2) -> assume(x > 0) -> simplify", "x")
    );
    assert_eq!(stderr(&out), "");

    let out = mathcrab(&["-e", "sqrt(x^2) -> simplify, max"]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert_eq!(
        stdout(&out),
        line_output("sqrt(x^2) -> simplify, max", "abs(x)")
    );
    assert_eq!(stderr(&out), "");
}

#[test]
fn symbolic_calculus_uses_earlier_definitions() {
    let scratch = Scratch::new();
    let path = scratch.write(
        "calculus.txt",
        "f(x) := x^2 + 1\ndiff(f(x), x) ->\nint(f(x), x, 0, 3) ->\nf(x) - 5 -> solve, x\n",
    );
    let out = mathcrab(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    let shown = stdout(&out);
    for line in [
        line_output("diff(f(x), x) ->", "2*x"),
        line_output("int(f(x), x, 0, 3) ->", "12"),
        line_output("f(x) - 5 -> solve, x", "[-2, 2]"),
    ] {
        assert!(shown.contains(&line), "{shown}");
    }

    let out = mathcrab(&["-e", "exp(x) + x -> solve, x"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("unsupported"), "{}", stderr(&out));
}

#[test]
fn symbolic_definitions_chains_and_prime_derivatives() {
    let scratch = Scratch::new();
    let path = scratch.write(
        "chains.txt",
        "f(x) := x^3\nf′(2)\ng(x) := f′(x) ->\ng(3)\n1/2 + 1/4 -> =\n",
    );
    let out = mathcrab(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    let text = stdout(&out);
    for (input, display) in [
        ("f′(2)", "12"),
        ("g(x) := f′(x) ->", "3*x^2"),
        ("g(3)", "27"),
        ("1/2 + 1/4 -> =", "3/4 = 0.75"),
    ] {
        assert!(text.contains(&line_output(input, display)), "{text}");
    }
}

#[test]
fn inches_and_compound_lengths_evaluate() {
    for (input, display) in [
        ("1 in", "1 in"),
        ("12 in + 1 ft", "24 in"),
        ("1 ft + 12 in", "2 ft"),
        ("12 in + 1 ft == 2 ft", "true"),
    ] {
        let out = mathcrab(&["-e", input]);
        assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
        assert_eq!(stdout(&out), line_output(input, display));
    }

    let scratch = Scratch::new();
    let path = scratch.write(
        "inches.txt",
        "f(n) := { s <- 0 ft; for i in 1..n { s <- s + i in }; s }\nf(3)\n",
    );
    let out = mathcrab(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    assert!(stdout(&out).contains(&line_output("f(3)", "0.5 ft")));
}

#[test]
fn every_unit_and_constant_of_issue_212_evaluates() {
    let units = [
        "DMS",
        "barn",
        "katal",
        "BTU15",
        "cal15",
        "cal20",
        "CBTU",
        "dcal",
        "Btu",
        "IBTU",
        "mBTU",
        "mcal",
        "tBTU",
        "tcal",
        "gpm",
        "cfm",
        "mgd",
        "dyne",
        "kgf",
        "tonnef",
        "kip",
        "ozf",
        "tonf",
        "pcf",
        "pci",
        "klf",
        "kpi",
        "plf",
        "Hza",
        "Angstrom",
        "a₀",
        "cubit",
        "FIF",
        "furlong",
        "in",
        "Smoot",
        "Oe",
        "G",
        "gm",
        "¤",
        "μ₀",
        "ε₀",
        "bhp",
        "ehp",
        "mhp",
        "hpUK",
        "hhp",
        "in_Hg",
        "ksf",
        "fortnight",
        "hhmmss",
        "ft·kip",
        "in·kip",
        "in·lbf",
        "in·ozf",
        "c",
        "poise",
        "stokes",
    ];
    let constants = [
        "ℏ", "e.c", "μ.0", "ε.0", "m.u", "N.A", "σ", "R.∞", "Φ.0", "e_c", "μ_0", "ε_0", "m_u",
        "N_A", "R_∞", "Φ_0",
    ];
    let mut worksheet = String::new();
    for unit in units {
        worksheet.push_str(&format!("2 {unit}\n"));
    }
    for constant in constants {
        worksheet.push_str(&format!("{constant}\n"));
    }
    let scratch = Scratch::new();
    let path = scratch.write("names.txt", &worksheet);
    let out = mathcrab(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), units.len() + constants.len());
    assert!(text.contains(&line_output("2 kip", "2 kip")), "{text}");
    assert!(
        text.contains(&line_output("N.A", "6.02214076e23 mol^-1")),
        "{text}"
    );
}

#[test]
fn currency_and_subscripted_names_stay_symbols_in_symbolic_results() {
    for (input, display) in [("x*¤ -> simplify", "x*¤"), ("R.∞*x -> simplify", "R_∞*x")] {
        let out = mathcrab(&["-e", input]);
        assert_eq!(out.status.code(), Some(0), "stderr={}", stderr(&out));
        let text = stdout(&out);
        let shown = text.rsplit('→').next().unwrap().trim();
        let mut factors: Vec<_> = shown.split('*').collect();
        let mut expected: Vec<_> = display.split('*').collect();
        factors.sort_unstable();
        expected.sort_unstable();
        assert_eq!(factors, expected, "{text}");
    }
}
