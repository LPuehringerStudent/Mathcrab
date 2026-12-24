//! Design of experiments, compared with the values Mathcad Prime calculates,
//! or with values derived by hand where its results are wrong.

use mathcrab_core::{Environment, Value, format_value};
use mathcrab_parser::parse_statement;

/// Results of an experiment with two factors and five repetitions.
const YIELD: &str = "[116.1,116.9,112.6,118.7,114.9; 116.5,115.5,119.2,114.7,118.3; \
    106.7,107.5,105.9,107.1,106.5; 123.2,125.1,124.5,124,124.7]";
/// Sixteen settings of a temperature and a feed rate, and the viscosity.
const SETTINGS: &str = "[80,8;93,9;100,10;82,12;90,11;99,8;81,8;96,10;94,12;93,11;97,13;95,11;\
    100,8;85,12;86,9;87,12]";
const VISCOSITY: &str =
    "[2256;2340;2426;2293;2330;2368;2250;2409;2364;2379;2440;2364;2404;2317;2309;2328]";

fn run(lines: &[&str]) -> Result<Value, String> {
    let mut env = Environment::new();
    let mut last = Err("nothing ran".into());
    for line in lines {
        let statement = parse_statement(line).unwrap_or_else(|error| panic!("{line}: {error}"));
        last = env.exec(&statement).map_err(|error| error.to_string());
    }
    last
}

/// Text of the value, or of the error behind `error: `.
fn text(line: &str) -> String {
    match run(&[line]) {
        Ok(value) => format_value(&value, &Default::default()),
        Err(error) => format!("error: {error}"),
    }
}

fn collect(value: &Value, found: &mut Vec<f64>) {
    match value {
        Value::Number(number) => found.push(number.re()),
        Value::Quantity(quantity) => found.push(quantity.value.re()),
        Value::Vector(items) => items.iter().for_each(|item| collect(item, found)),
        Value::Matrix(matrix) => matrix.data.iter().for_each(|item| collect(item, found)),
        Value::Undefined => found.push(f64::NAN),
        _ => {}
    }
}

/// All numbers in the result of the last line. Names are left out and missing
/// values are `NAN`.
fn numbers(lines: &[&str]) -> Vec<f64> {
    let value = run(lines).unwrap_or_else(|error| panic!("{lines:?}: {error}"));
    let mut found = Vec::new();
    collect(&value, &mut found);
    found
}

fn check(line: &str, expected: &[f64]) {
    let found = numbers(&[line]);
    assert_eq!(found.len(), expected.len(), "{line}: {found:?}");
    for (found, expected) in found.iter().zip(expected) {
        let near = (found - expected).abs() <= 2e-7 * expected.abs().max(1e-9);
        assert!(
            near || found.is_nan() && expected.is_nan(),
            "{line}: {found} instead of {expected}"
        );
    }
}

fn check_text(cases: &[(&str, &str)]) {
    for (line, expected) in cases {
        assert_eq!(text(line), *expected, "{line}");
    }
}

const NONE: f64 = f64::NAN;

#[test]
fn factorial_designs() {
    check_text(&[
        (
            "fullfact(2)",
            r#"["Run", "Block", "A", "B"; 1, 1, -1, -1; 2, 1, 1, -1; 3, 1, -1, 1; 4, 1, 1, 1]"#,
        ),
        (
            "fullfact(2, [2;3])",
            r#"["Run", "Block", "A", "B"; 1, 1, 0, 0; 2, 1, 1, 0; 3, 1, 0, 1; 4, 1, 1, 1; 5, 1, 0, 2; 6, 1, 1, 2]"#,
        ),
        (
            r#"fractfact("a, b, c=-ab")"#,
            r#"["Run", "Block", "A", "B", "C=-AB"; 1, 1, -1, -1, -1; 2, 1, 1, -1, 1; 3, 1, -1, 1, 1; 4, 1, 1, 1, -1]"#,
        ),
        (
            "fractfact(3, 1)",
            r#"["Run", "Block", "A", "B", "C=AB"; 1, 1, -1, -1, 1; 2, 1, 1, -1, -1; 3, 1, -1, 1, -1; 4, 1, 1, 1, 1]"#,
        ),
        (r#"fractruns("A,B,C,D=AB,E=AC,F=BC,G=ABC")"#, "8"),
        (r#"fractresol("A,B,C,D=AB,E=AC,F=BC,G=ABC")"#, "3"),
        (r#"fractresol("A,B,C")"#, "0"),
        // Mathcad counts the minus sign as a letter: 4.
        (r#"fractresol("A,B,C=-AB")"#, "3"),
        (
            r#"fractalias("A,B,C,D=AB,E=AC,F=BC,G=ABC", "B,C,f", 2)"#,
            r#"["B", "AD, CF, EG"; "C", "AE, BF, DG"; "f", "AG, BC, DE"]"#,
        ),
        (
            r#"fractalias("A,B,C,D=ABC", "A,AB")"#,
            r#"["A", "BCD"; "AB", "CD"]"#,
        ),
        // Mathcad finds none, as it takes "-CD" for three letters.
        (r#"fractalias("A,B,C,D=-ABC", "AB", 2)"#, r#"["AB", "-CD"]"#),
    ]);
    // Mathcad has no design if its first two lengths of products are not
    // enough. There are 26 of them for five factors.
    assert_eq!(numbers(&["fractfact(13, 8)"]).len(), 32 * 15);
}

#[test]
fn response_surface_designs() {
    check(
        "submatrix(boxwilson(2), 5, 13, 2, 3)",
        &[
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            std::f64::consts::SQRT_2,
            0.0,
            -std::f64::consts::SQRT_2,
            0.0,
            0.0,
            std::f64::consts::SQRT_2,
            0.0,
            -std::f64::consts::SQRT_2,
        ],
    );
    check(
        "submatrix(boxwilson(5, 1, 2), 16, 19, 0, 6)",
        &[
            16.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 17.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 18.0, 1.0, 2.0,
            0.0, 0.0, 0.0, 0.0, 19.0, 1.0, -2.0, 0.0, 0.0, 0.0, 0.0,
        ],
    );
    check(
        "submatrix(boxbehnken(3), 1, 5, 2, 4)",
        &[
            -1.0, -1.0, 0.0, 1.0, -1.0, 0.0, -1.0, 1.0, 0.0, 1.0, 1.0, 0.0, -1.0, 0.0, -1.0,
        ],
    );
}

#[test]
fn screening_designs() {
    check_text(&[
        (
            "plackettburman(8)",
            r#"["Run", "Block", "A", "B", "C", "D", "E", "F", "G"; 1, 1, 1, -1, -1, 1, -1, 1, 1; 2, 1, 1, 1, -1, -1, 1, -1, 1; 3, 1, 1, 1, 1, -1, -1, 1, -1; 4, 1, -1, 1, 1, 1, -1, -1, 1; 5, 1, 1, -1, 1, 1, 1, -1, -1; 6, 1, -1, 1, -1, 1, 1, 1, -1; 7, 1, -1, -1, 1, -1, 1, 1, 1; 8, 1, -1, -1, -1, -1, -1, -1, -1]"#,
        ),
        (
            "taguchi(3, 2)",
            r#"["Run", "Block", "A", "B", "C"; 1, 1, -1, -1, -1; 2, 1, -1, 1, 1; 3, 1, 1, -1, 1; 4, 1, 1, 1, -1]"#,
        ),
    ]);
    // Mathcad lists this one as taguchi(5, 6).
    assert_eq!(numbers(&["taguchi(6, 5)"]).len(), 25 * 8);
    assert_eq!(text("mtaguchi(1, 2, 7, 3)"), text("mtaguchi(7, 3, 1, 2)"));
}

#[test]
fn blocks_labels_and_order() {
    check_text(&[
        (
            "block(fullfact(2), 2)",
            r#"["Run", "Block", "A", "B"; 1, 1, 1, -1; 2, 1, -1, 1; 3, 2, -1, -1; 4, 2, 1, 1]"#,
        ),
        (
            r#"block(fullfact(2), "B")"#,
            r#"["Run", "Block", "A", "B"; 1, 1, -1, -1; 2, 1, 1, -1; 3, 2, -1, 1; 4, 2, 1, 1]"#,
        ),
        (
            r#"foldover(fractfact(3, 1), "A")"#,
            r#"["Run", "Block", "A", "B", "C=AB"; 1, 1, -1, -1, 1; 2, 1, 1, -1, -1; 3, 1, -1, 1, -1; 4, 1, 1, 1, 1; 5, 2, 1, -1, 1; 6, 2, -1, -1, -1; 7, 2, 1, 1, -1; 8, 2, -1, 1, 1]"#,
        ),
        (
            r#"doelabel(fullfact(2, [2;3]), ["T","lo","hi",NaN; "t",1*s,2*s,5*s])"#,
            r#"["Run", "Block", "T", "t"; 1, 1, "lo", 1 s; 2, 1, "hi", 1 s; 3, 1, "lo", 2 s; 4, 1, "hi", 2 s; 5, 1, "lo", 5 s; 6, 1, "hi", 5 s]"#,
        ),
    ]);
    let runs = numbers(&["submatrix(randomize(block(fullfact(4), 2)), 1, 16, 0, 0)"]);
    let mut sorted = runs.clone();
    sorted.sort_by(f64::total_cmp);
    assert_ne!(runs, sorted);
    assert!(runs[..8].iter().all(|run| *run <= 8.0), "{runs:?}");
    assert_eq!(sorted, (1..=16).map(f64::from).collect::<Vec<_>>());
}

#[test]
fn averages_and_effects() {
    check_text(&[
        (
            r#"quickscreen(block(fullfact(2), 2), [1;2;4;8], 2)"#,
            r#"["Factor", "(-) Avg", "(+) Avg", "(+) - (-)"; "A", 3, 4.5, 1.5; "B", 2.5, 5, 2.5; "AB", 1.5, 6, 4.5; "Blocks", 1.5, 6, 4.5]"#,
        ),
        (
            "effects(fullfact(2), [1*m; 2*m; 4*m; 8*m], 2)",
            r#"["Factor", "Effects"; "A", ["Level of A", "Effect of A"; -1, -1.25 m; 1, 1.25 m]; "B", ["Level of B", "Effect of B"; -1, -2.25 m; 1, 2.25 m]; "A.B", ["Level of A", "Level of B", "Effect of A.B"; -1, -1, 0.75 m; -1, 1, -0.75 m; 1, -1, -0.75 m; 1, 1, 0.75 m]]"#,
        ),
        (
            r#"effects(block(fullfact(2), 2), [1;2;4;8], "Blocks")"#,
            r#"["Block", "Effect"; 1, -2.25; 2, 2.25]"#,
        ),
        // Runs with a missing result count as much as the others.
        (
            r#"effects(fullfact(2), [1,2;3,NaN;2,4;6,8], "A")"#,
            r#"["Level of A", "Effect of A"; -1, -1.375; 1, 1.375]"#,
        ),
        (
            "effectsgraph(quickscreen(fullfact(2), [1;2;4;8]))",
            r#"[["A", "B"], [2.5, 5; 1.5, 6]]"#,
        ),
    ]);
    // One run of eight differs, which every effect has the same part in.
    let line = r#"effects(fullfact(3), [0;0;0;0;0;0;0;8], "ABC")"#;
    let effect: Vec<f64> = numbers(&[line]).chunks(4).map(|row| row[3]).collect();
    assert_eq!(effect, [-1.0, 1.0, 1.0, -1.0, 1.0, -1.0, -1.0, 1.0]);
}

#[test]
fn analysis_of_variance() {
    check(
        "anova(fullfact(1, 5), [7,7,15,11,9;12,17,12,18,18;14,18,18,19,19;19,25,22,19,23;7,10,11,15,11])",
        &[
            475.76,
            4.0,
            118.94,
            14.756823821339935,
            9.127937124042695e-6,
            161.2,
            20.0,
            8.06,
            NONE,
            NONE,
            636.96,
            24.0,
            NONE,
            NONE,
            NONE,
        ],
    );
    check(
        "anova(fullfact(2, [2;3]), [1,2;3,5;2,4;6,8;1,1;9,7], 2)",
        &[
            60.75,
            1.0,
            60.75,
            42.8823529411764,
            0.0006066357879088713,
            67.0 / 6.0,
            2.0,
            67.0 / 12.0,
            3.941176470588229,
            0.08073549389178059,
            10.5,
            2.0,
            5.25,
            3.7058823529411673,
            0.08953564659571389,
            8.5,
            6.0,
            8.5 / 6.0,
            NONE,
            NONE,
            1091.0 / 12.0,
            11.0,
            NONE,
            NONE,
            NONE,
        ],
    );
}

/// The interaction is the difference between the blocks. Mathcad has a fifth
/// of its sum of squares for the blocks, once for each repetition.
#[test]
fn blocks_have_the_variance_of_the_effect_behind_them() {
    let of = |line: &str, row: usize| {
        let found = numbers(&[&format!("anova({line})")]);
        found[5 * row..5 * row + 3].to_vec()
    };
    let plain = format!("fullfact(2), {YIELD}, 2");
    // The same results in the order of the runs of the blocked design.
    let blocked = format!(
        "block(fullfact(2), 2), stack(submatrix({YIELD},1,2,0,4), submatrix({YIELD},0,0,0,4), submatrix({YIELD},3,3,0,4))"
    );
    for (a, b) in of(&plain, 2).iter().zip(of(&blocked, 2)) {
        assert!((a - b).abs() < 1e-9, "{a} {b}");
    }
    for (a, b) in of(&plain, 3).iter().zip(of(&blocked, 3)) {
        assert!((a - b).abs() < 1e-9, "{a} {b}");
    }
}

/// In this design AB and CD are one effect. Mathcad takes them out of the
/// error twice.
#[test]
fn effects_that_are_the_same_count_once() {
    let results = "[0.638,0.496,0.562,0.564;0.659,0.549,0.842,0.910;0.489,0.509,0.493,0.632;\
        0.623,0.457,0.910,0.898;0.477,0.513,0.529,0.507;0.636,0.604,0.657,0.913;\
        0.541,0.495,0.531,0.757;0.584,0.386,0.953,0.875]";
    let named = numbers(&[&format!(
        r#"anova(fractfact(4, 1), {results}, "A,B,C,D,AB,AC,BC")"#
    )]);
    let error = [0.5637657499999956, 24.0, 0.023490239583333152];
    let all = numbers(&[&format!("anova(fractfact(4, 1), {results}, 2)")]);
    for (row, found) in [(7, &named), (10, &all)] {
        for (found, expected) in found[5 * row..].iter().zip(error) {
            assert!((found - expected).abs() < 1e-9 * expected, "{found}");
        }
    }
}

#[test]
fn polynomials() {
    let line = |rest: &str| format!("polyfitc({SETTINGS}, {VISCOSITY}, {rest})");
    let linear = [
        1566.0777714258556,
        61.59183582802273,
        1433.0166998089935,
        1699.1388430427178,
        NONE,
        25.426710380880216,
        9.015010959956271e-13,
        7.621290076699497,
        0.6184296432532392,
        6.285254059187734,
        8.95732609421126,
        1.0000714591968236,
        12.323617019080492,
        7.588669359570588e-9,
        8.584845886332115,
        2.438683810547159,
        3.316389819002792,
        13.853301953661438,
        1.0000714591967983,
        3.520278376886409,
        0.0018824029454466151,
    ];
    for terms in ["1", r#""B, A""#, "[1,0,0;1,1,0;1,0,1]"] {
        check(&line(terms), &linear);
    }
    let found = numbers(&[&line("2")]);
    let expected = [
        3401.9859314278356,
        -32.57299629896176,
        -1.3184031632724946,
        0.37436908007894354,
        0.2028276024064447,
        -1.0614733652648165,
    ];
    for (row, expected) in found.chunks(7).zip(expected) {
        assert!(
            (row[0] - expected).abs() < 1e-8 * expected.abs(),
            "{}",
            row[0]
        );
    }
    check_text(&[
        // The data don't tell the factors apart.
        (
            "polyfitc([1,2;2,4;3,6;4,8], [1;2;3;5], 1)",
            r#"["Term", "Coefficient", "Std Error", "95% CI Low", "95% CI High", "VIF", "T", "P"; "Intercept", -0.5, NaN, NaN, NaN, NaN, NaN, NaN; "A", 0.65, NaN, NaN, NaN, NaN, NaN, NaN; "B", 0.325, NaN, NaN, NaN, NaN, NaN, NaN]"#,
        ),
        (
            "polyfitstat([1;2;3], [1;2;4], 2)",
            "error: invalid function argument: there are too few points for statistics of so many terms",
        ),
    ]);
    let lines = [
        "f := polyfit([1*m; 2*m; 3*m; 4*m], [2*s; 5*s; 10*s; 17*s], 2)",
        "[f(5*m); f([6*m])]",
    ];
    for (found, expected) in numbers(&lines).iter().zip([26.0, 37.0]) {
        assert!((found - expected).abs() < 1e-11, "{found}");
    }
    assert!(run(&[lines[0], "f(5*s)"]).is_err());
}

/// Standard errors and the rest of a fit without an intercept, by hand.
/// Mathcad subtracts the average that the polynomial doesn't have.
#[test]
fn polynomials_without_intercept() {
    // b = Σxy/Σx² = 28.3/14, s² = (Σy² - b·Σxy)/2.
    let slope: f64 = 28.3 / 14.0;
    let y = [2.1, 3.9, 18.4 / 3.0];
    let variance = (y.iter().map(|y| y * y).sum::<f64>() - 28.3 * slope) / 2.0;
    let found = numbers(&["polyfitc([1;2;3], [2.1;3.9;18.4/3], [1,1])"]);
    let error = (variance / 14.0).sqrt();
    for (found, expected) in found.iter().zip([slope, error]) {
        assert!((found - expected).abs() < 1e-12, "{found} {expected}");
    }
    // Nothing inflates the variance of the only term.
    assert!((found[4] - 1.0).abs() < 1e-12, "{found:?}");
}

#[test]
fn statistics_of_a_polynomial() {
    let line = "polyfitstat([1;2;3;4;5;5], [1.1,1.2;1.9,NaN;3.2,3;3.9,4.1;5.2,5;5.1,4.8], 1)";
    let found = numbers(&[line]);
    let expected = [
        0.1075290658380335,
        0.9964554860135394,
        0.9955693575169242,
        0.9904492259508852,
        0.12462168338419966,
        3.1216216216216233,
        // Coefficients.
        0.075,
        0.1075290658380335,
        -0.22354854851249983,
        0.3735485485124984,
        NONE,
        0.6974858324629047,
        0.2619570265283844,
        0.9875,
        0.029448047473474553,
        0.9057391127346396,
        1.0692608872653608,
        1.0,
        33.533632438262494,
        2.358459936235846e-6,
        // Analysis of variance.
        13.002083333333331,
        1.0,
        13.002083333333331,
        1124.5045045044906,
        4.716919872582714e-6,
        13.002083333333331,
        1.0,
        13.002083333333331,
        1124.5045045044906,
        4.716919872582714e-6,
        0.04625,
        4.0,
        0.0115625,
        NONE,
        NONE,
        0.0,
        0.0,
        0.0,
        NONE,
        NONE,
        0.1325,
        6.0,
        0.022083333333333344,
        NONE,
        NONE,
        13.048333333333332,
        5.0,
        NONE,
        NONE,
        NONE,
        // Diagnostics of the first run.
        0.0,
        1.15,
        1.0625,
        0.0875,
        0.575,
        1.2482101653376148,
        1.383496476323673,
        1.0539605349293997,
        1.609227755971249,
    ];
    for (place, (found, expected)) in found.iter().zip(expected).enumerate() {
        let near = (found - expected).abs() <= 1e-7 * expected.abs().max(1e-5);
        assert!(
            near || found.is_nan() && expected.is_nan(),
            "{place}: {found} instead of {expected}"
        );
    }
}

#[test]
fn any_function_of_several_factors() {
    let lines = [
        "F(x, b) := b[0]*exp(-b[1]*x[0]) + b[2]*x[1]",
        "b := [3; 0.25; 2]",
        "X := [0,1;1,2;2,1;3,4;4,0;6,3]",
        "Y := [5; 3*exp(-0.25)+4; 3*exp(-0.5)+2; 3*exp(-0.75)+8; 3*exp(-1); 3*exp(-1.5)+6]",
        "multidfit(X, Y, [1;1;1], F)",
    ];
    for (found, expected) in numbers(&lines).iter().zip([3.0, 0.25, 2.0]) {
        assert!((found - expected).abs() < 1e-8, "{found}");
    }
    let lines = [
        "F(x, b) := b[0]*x[0] + b[1]",
        "multidfit([1*m; 2*m; 4*m], [3*s; 5*s; 9*s], [1*s/m; 1*s], F)",
    ];
    for (found, expected) in numbers(&lines).iter().zip([2.0, 1.0]) {
        assert!((found - expected).abs() < 1e-8, "{found}");
    }
}

#[test]
fn simulation() {
    let power = "P(V, R) := V^2/R";
    let line = r#"montecarlo(P, 400, ["V",10*V,1*V; "R",50*ohm,2*ohm], [9*V,NaN; NaN,51*ohm], [Normal; Uniform])"#;
    let found = numbers(&[power, line]);
    assert_eq!(found.len(), 1200);
    for row in found.chunks(3) {
        assert!(row[0] >= 9.0 && row[1] <= 51.0, "{row:?}");
        assert!((row[0] * row[0] / row[1] - row[2]).abs() < 1e-12);
    }
    let count = |test: fn(&[f64]) -> bool| found.chunks(3).filter(|row| test(row)).count();
    // Three more deviations up are rare, six down are not in a uniform one.
    assert!(count(|row| row[0] > 13.5) < 5);
    assert!(count(|row| row[1] < 44.0) > 100);

    let samples = numbers(&["Normal(4000)"]);
    let mean = samples.iter().sum::<f64>() / 4000.0;
    let variance = samples.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / 4000.0;
    assert!(
        mean.abs() < 0.06 && (variance - 1.0).abs() < 0.08,
        "{mean} {variance}"
    );
    let samples = numbers(&["Uniform(1000)"]);
    assert!(samples.iter().all(|x| x.abs() <= 6.0) && samples.iter().any(|x| *x > 5.0));
    let outside = r#"montecarlo(P, 1, ["V",10,0; "R",50,2], [11,12; NaN,NaN])"#;
    assert!(run(&[power, outside]).is_err());
}

#[test]
fn tables_for_plots() {
    check_text(&[
        (
            "boxplot([1,2;2,3;3,4;4,5;100,NaN;5,-50])",
            "[1.75, -24; 3.5, 3; 28.75, 4.5; 1, -50; 5, 5; 100, NaN]",
        ),
        ("boxplot([3])", "[3; 3; 3; 3; 3]"),
        (
            "boxplotgraph([1,2;2,3;3,4;4,5;100,NaN;5,-50])",
            r#"[["A", "B"], [1.75, 3.5, 28.75, 1, 5, 100; -24, 3, 4.5, -50, 5, NaN]]"#,
        ),
        (
            r#"pareto(["a",1;"b",3;"c",2;"d",3])"#,
            r#"["d", 3, 33.3333333333; "b", 3, 66.6666666667; "c", 2, 88.8888888889; "a", 1, 100]"#,
        ),
    ]);
}

#[test]
fn wrong_arguments_have_messages() {
    for (line, part) in [
        ("fractfact(3, 2)", "not enough runs"),
        (r#"fractfact("A,B,D=AB")"#, "alphabetical order"),
        (r#"fractfact("A,B,C=AD")"#, "no factor D"),
        ("plackettburman(10)", "multiple of 4"),
        ("boxbehnken(8)", "from 3 to 7"),
        ("boxwilson(2, 3)", "expects 1 or 3"),
        ("taguchi(5, 2)", "(4, 2)"),
        ("block(fullfact(3), 3)", "2, 4 blocks"),
        (r#"block(fullfact(3), "A,B,AB")"#, "same size"),
        ("foldover(fullfact(2))", "fractional"),
        (r#"quickscreen(fullfact(2), [1;2;3;4], "A,A")"#, "twice"),
        ("quickscreen(fullfact(2), [1;2;3;4], 3)", "higher than"),
        ("quickscreen([1,2;3,4], [1;2])", "no design matrix"),
        ("anova(fullfact(2), [1;2;3;4])", "at least two"),
        (
            "anova(taguchi(4,3), augment(fullfact(3), fullfact(3)), 2)",
            "expected",
        ),
        ("effects(fullfact(2), [1;2;3])", "each of the 4 runs"),
        (r#"pareto(["a",0;"b",3])"#, "positive"),
        ("montecarlo(sin, 3, [\"x\",1,1;\"y\",1,1])", "must take 2"),
    ] {
        let found = text(line);
        assert!(
            found.starts_with("error: ") && found.contains(part),
            "{line}: {found}"
        );
    }
}

#[test]
fn built_in_functions_are_values() {
    assert_eq!(text("sin"), "sin");
    assert_eq!(text("[Normal; Uniform]"), "[Normal; Uniform]");
    assert_eq!(numbers(&["h(f, x) := f(x) + 1", "h(sqrt, 9)"]), [4.0]);
    // Variables of the same name come first.
    assert_eq!(numbers(&["mean := 3", "mean"]), [3.0]);
    assert!(run(&["unknown"]).is_err());
}
