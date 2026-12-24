//! Data analysis, tests of association, interpolation, prediction and
//! smoothing, compared with the values Mathcad Prime calculates.

use std::f64::consts::SQRT_2;

use mathcrab_core::{Environment, Value, format_value};
use mathcrab_parser::parse_statement;

fn run(origin: i64, line: &str) -> Result<Value, String> {
    let mut env = Environment::new();
    let mut last = Err("nothing ran".into());
    for line in [format!("ORIGIN := {origin}").as_str(), line] {
        let statement = parse_statement(line).unwrap_or_else(|error| panic!("{line}: {error}"));
        last = env.exec(&statement).map_err(|error| error.to_string());
    }
    last
}

/// Text of the value, or of the error behind `error: `.
fn text(line: &str) -> String {
    match run(0, line) {
        Ok(value) => format_value(&value, &Default::default()),
        Err(error) => format!("error: {error}"),
    }
}

/// All numbers in a value, arrays inside arrays included.
fn numbers(value: &Value) -> Vec<f64> {
    match value {
        Value::Number(number) => vec![number.re()],
        Value::Quantity(quantity) => vec![quantity.value.re()],
        Value::Vector(items) => items.iter().flat_map(numbers).collect(),
        Value::Matrix(matrix) => matrix.data.iter().flat_map(numbers).collect(),
        other => panic!("no number: {other:?}"),
    }
}

/// Mathcad's own tail probabilities are only good to about 1e-7.
fn check(cases: &[(i64, &str, &[f64])]) {
    for (origin, line, expected) in cases {
        let value = run(*origin, line).unwrap_or_else(|error| panic!("{line}: {error}"));
        let found = numbers(&value);
        assert_eq!(found.len(), expected.len(), "{line}: {found:?}");
        for (found, expected) in found.iter().zip(*expected) {
            let allowed = 4e-7 * expected.abs().max(1e-3);
            assert!(
                (found - expected).abs() <= allowed || expected.abs() < 1e-60,
                "{line}: {found} instead of {expected}"
            );
        }
    }
}

#[test]
fn outliers() {
    check(&[
        (
            0,
            "Grubbs([199.31;199.53;200.19;200.82;201.92;201.95;202.18;245.57], 0.05)",
            &[7.0, 2.639220383928334, -1.163607886601274],
        ),
        (
            1,
            "Grubbs([199.31;199.53;200.19;200.82;201.92;201.95;202.18;245.57], 0.9)",
            &[8.0, 2.639220383928334, -0.60756838237839],
        ),
        (
            1,
            "Grubbs([1;2;3;4;5], 0.05)",
            &[
                1.0,
                SQRT_2,
                -0.16570808076846744,
                5.0,
                SQRT_2,
                -0.16570808076846744,
            ],
        ),
        (
            1,
            "GrubbsClassic([1;2;3;4;5], 0.05)",
            &[1.0, SQRT_2, -0.16570808076846744],
        ),
        (
            0,
            "Grubbs([1,2,3;4,3,500;2,3,1], 0.05)",
            &[1.0, 2.0, 2.828376530392952, -1.2959620653506605],
        ),
        (
            0,
            "ThreeSigma([1;2;1;2;1;2;1;2;1;2;1;2;1;2;50])",
            &[14.0, 3.73867843877898],
        ),
        (1, "ThreeSigma([1;2;1;5])", &[4.0, 1.6774842736586515]),
        (1, "trim([1,2;3,4;5,6], 2)", &[1.0, 2.0, 5.0, 6.0]),
    ]);
}

#[test]
fn ranks() {
    check(&[
        (0, "order([-2;3;-1;1])", &[0.0, 3.0, 1.0, 2.0]),
        (1, "order([-2;3;-1;3])", &[1.0, 3.0, 2.0, 4.0]),
        (1, "Rank([3;1;2;2])", &[4.0, 1.0, 2.5, 2.5]),
        (0, "rank([1,2;2,4])", &[1.0]),
    ]);
}

#[test]
fn local_extrema() {
    check(&[
        (0, "localmax([1,1;2,5;3,2;4,7;5,1])", &[2.0, 5.0, 4.0, 7.0]),
        (
            0,
            "localmin([1,1;2,5;3,2;4,7;5,1])",
            &[1.0, 1.0, 3.0, 2.0, 5.0, 1.0],
        ),
        (
            0,
            "localmax([1;2;3;4], [30;20;10], [3,1,9,1;5,0,2,6;7,3,1,9])",
            &[1.0, 10.0, 7.0, 3.0, 30.0, 9.0, 4.0, 10.0, 9.0],
        ),
    ]);
}

#[test]
fn principal_components() {
    check(&[
        (
            0,
            "loadings(Nipals([2.5,2.4;0.5,0.7;2.2,2.9;1.9,2.2;3.1,3;2.3,2.7;2,1.6;1,1.1;1.5,1.6;1.1,0.9], 1, 100, \"noscale\", 1e-12))",
            &[0.6778734, 0.7351786],
        ),
        (
            0,
            "PCAvariance(Nipals([2.5,2.4;0.5,0.7;2.2,2.9;1.9,2.2;3.1,3;2.3,2.7;2,1.6;1,1.1;1.5,1.6;1.1,0.9], 1, 100, \"noscale\", 1e-12))",
            &[0.9631813143486457],
        ),
        (
            0,
            "PCAeigenvals(Nipals2(Nipals([2.5,2.4;0.5,0.7;2.2,2.9;1.9,2.2;3.1,3;2.3,2.7;2,1.6;1,1.1;1.5,1.6;1.1,0.9], 1, 100, \"noscale\", 1e-12), 1))",
            &[11.556249409555054, 0.44175059044494913],
        ),
        (
            0,
            "PCAeigenvals(Nipals([2.5,2.4;0.5,0.7;2.2,2.9;1.9,2.2;3.1,3;2.3,2.7;2,1.6;1,1.1;1.5,1.6;1.1,0.9], 2, 100, \"scale\", 1e-12))",
            &[17.33336345423021, 0.6666365457697947],
        ),
        (
            0,
            "PCAvariance(Nipals([1,4,2;7,3,1;2,2,9;5,0,4], 3, 200, \"noscale\", 1e-12))",
            &[0.659538847684894, 0.9493697280056281, 1.0],
        ),
    ]);
}

#[test]
fn association() {
    check(&[
        (
            0,
            "Ftest([1;2;3;4;5], [2;2;3;9])",
            &[4.533333333333333, 0.17833425576341586],
        ),
        (
            0,
            "kendltau([1;2;3;4;5], [2;1;4;3;5])",
            &[0.6, 1.4696938456699065, 0.14164470352],
        ),
        (
            0,
            "kendltau([1;2;2;4;5], [2;1;4;4;5])",
            &[0.66666666667, 1.632993161855452, 0.1024704413],
        ),
        (
            0,
            "kendltau2([10,5;3,12])",
            &[0.4708709557974187, 3.654358144648123, 2.578262843759476e-4],
        ),
        (
            0,
            "kendltau2([10,5,2;3,12,4;1,1,7])",
            &[0.5004440457132046, 4.846548640824203, 1.2562788e-06],
        ),
        (
            0,
            "Spear([1;2;3;4;5], [2;1;4;3;5])",
            &[4.0, -1.6, 0.1095986, 0.8, 0.10408803866182376],
        ),
        (
            0,
            "Spear([1;2;2;4;5;9], [2;1;4;4;5;3])",
            &[
                17.5,
                -1.0851506361396037,
                0.277854974,
                0.4852941176470588,
                0.3292047247099821,
            ],
        ),
        (
            0,
            "contingtbl([10,5;3,12])",
            &[
                6.65158371040724,
                1.0,
                0.009906773011363312,
                0.4708709557974187,
                0.4260064336151292,
            ],
        ),
        (
            0,
            "contingtbl([10,5,2;3,12,4])",
            &[
                7.2294523906252195,
                2.0,
                0.0269242962065824,
                0.44812735016043337,
                0.40894305207670034,
            ],
        ),
    ]);
}

#[test]
fn probability_plots() {
    check(&[
        (
            0,
            "qqplot([3;1;2;5;4])",
            &[
                1.0,
                -2.7303398360594837,
                1.5135256314452248,
                -0.6674127189667566,
                3.0080705425198033,
                0.0033716480667694,
                4.50261545359438,
                0.6758621322062233,
                5.0,
                3.305951378661675,
            ],
        ),
        (
            0,
            "qqplot([3;1;2;5;4], \"weibull\")",
            &[
                0.0,
                -5.754507186005944,
                0.41444178454946795,
                -1.2354899784622415,
                1.101298857448181,
                -0.3626341125102853,
                1.5046584398479117,
                0.3278923334023622,
                1.6094379124341003,
                2.0354686388886205,
            ],
        ),
        (
            0,
            "qqplot([3;1;2;5;4], [1;9;3])",
            &[1.0, 1.0, 3.0080705425198033, 3.0322821700792133, 5.0, 9.0],
        ),
    ]);
}

#[test]
fn interpolation() {
    check(&[
        (
            0,
            "polycoeff([0;1;2;3], [1;3;2;5])",
            &[1.0, 5.8333333333333, -5.0, 1.1666666666667],
        ),
        (0, "polyint([0;1;2;3], [1;3;2;5], 1.5)", &[2.4375, -0.4375]),
        (0, "polyint([0;1;2;3], [1;3;2;5], 1)", &[3.0, 0.0]),
        (0, "polyint([0;1;2;3], [1;3;2;5], 7)", &[197.0, 140.0]),
        (
            0,
            "polyiter([0;1;2;3;4], [1;3;2;5;4], 3.6, 2, 0.001)",
            &[0.0, 2.0, -5.84],
        ),
        (
            0,
            "polyiter([0;1;2;3;4], [0;1;4;9;16], 1.5, 4, 0.001)",
            &[1.0, 3.0, 2.25],
        ),
        (
            0,
            "rationalint([1;2;3;4], [1;0.5;0.333;0.25], 2.5)",
            &[0.4, 0.00017996400719854025],
        ),
        (
            0,
            "rationalint([0;1;2;3], [1;3;2;5], 9)",
            &[-0.6645161290322577, -4.2799007444168735],
        ),
        (
            0,
            "Thielecoeff([0;1;2;3], [1;3;2;5])",
            &[1.0, 0.5, 0.6666666666666666, 0.13636363636363638],
        ),
        (
            0,
            "Thielecoeff([1;2;3;4], [1;1;1;1])",
            &[1.0, 1e65, 1e-65, 1e65],
        ),
        (
            0,
            "Thiele([0;1;2;3], [1;0.5;-0.6666666666666666;0.5], 1.5)",
            &[8.5],
        ),
        (
            0,
            "Bicubic2D([0;1;2;3], [0;1;2;3], [0,1,2,3;1,3,2,5;4,2,6,1;3,8,2,7], 0.25, 2.7)",
            &[3.08699375],
        ),
        (
            0,
            "Bicubic2D([0;1;2;3], [0;1;2;3], [0,1,2,3;1,3,2,5;4,2,6,1;3,8,2,7], 5, 1)",
            &[7.6],
        ),
    ]);
}

#[test]
fn prediction_and_smoothing() {
    check(&[
        (0, "predict([1;2;4;3], 1, 2)", &[2.64, 2.3232]),
        (
            0,
            "predict([1;2;4;3;5;6;8;7;9;10], 3, 4)",
            &[
                10.486000246904435,
                10.475164435702855,
                10.216982392733737,
                9.735189418369572,
            ],
        ),
        (
            0,
            "expsmooth([1;2;4;3;5], 0.3)",
            &[1.0, 1.3, 2.11, 2.377, 3.1639],
        ),
        (
            0,
            "VSmooth([1;9;2;3;8;4;5;5;1;6], 3)",
            &[
                3.00048828125,
                3.0,
                3.0,
                3.0,
                4.0,
                5.0,
                5.0,
                5.0,
                5.0,
                4.999267578125,
            ],
        ),
        (
            0,
            "VSmooth([1;9;2;3;8;4;5;5;1;6], [3;5])",
            &[3.0, 3.0, 3.0, 3.0, 4.0, 5.0, 5.0, 5.0, 5.0, 5.0],
        ),
    ]);
}

#[test]
fn missing_values() {
    for (line, expected) in [
        ("markNaN([1; 2; 3; 4], [1; 2])", "[1; NaN; NaN; 4]"),
        ("markNaN([1, 2; 3, 4], [1; 0])", "[1, 2; NaN, 4]"),
        ("matchNaN([1; NaN; 3; NaN])", "[1, 3]"),
        ("filterNaN([1, NaN; 3, NaN; 4, 2])", "[4, 2]"),
    ] {
        assert_eq!(text(line), expected, "{line}");
    }
}

#[test]
fn units_stay_with_the_data() {
    for line in [
        "expsmooth([1; 2]*m, 0.5) - [1; 1.5]*m",
        "polyint([0; 1]*s, [1; 3]*m, 0.5*s) - [2; 1]*m",
        "predict([1; 2; 4; 3]*m, 1, 1) - [2.64]*m",
    ] {
        let value = run(0, line).unwrap_or_else(|error| panic!("{line}: {error}"));
        assert!(numbers(&value).iter().all(|x| x.abs() < 1e-12), "{line}");
    }
    assert!(text("polyint([0; 1]*s, [1; 3]*m, 0.5)").starts_with("error"));
    assert!(text("Ftest([1; 2]*m, [1; 3]*s)").starts_with("error"));
}

#[test]
fn wrong_arguments_are_errors() {
    for line in [
        "Grubbs([1; 2], 0.05)",
        "Grubbs([1; 1; 1; 1], 0.05)",
        "trim([1; 2], [0; 1])",
        "trim([1; 2], 5)",
        "matchNaN([1; 2])",
        "localmax([1, 1; 2, 5; 3, 2], 0)",
        "scores([1, 2; 3, 4])",
        "Nipals([1, 2; 3, 5; 4, 4], 1, 100, \"foo\", 1e-6)",
        "Ftest([1; 1], [1; 2])",
        "kendltau([1; 1], [1; 2])",
        "contingtbl([1, 2])",
        "contingtbl([1, 0; 2, 0])",
        "qqplot([1; 2; 3], \"uniform\")",
        "polyint([1; 1], [1; 2], 1)",
        "polyiter([0; 1; 2], [1; 2; 3], 1, 3, 0.1)",
        "rationalint([0; 1; 2; 3], [1; 3; 2; 5], 1.5)",
        "Bicubic2D([1; 0], [0; 1], [1, 2; 3, 4], 0.5, 0.5)",
        "predict([1; 2; 3], 3, 1)",
        "expsmooth([1; 2], 1.5)",
        "VSmooth([1; 2; 3], 2)",
    ] {
        assert!(text(line).starts_with("error"), "{line}: {}", text(line));
    }
}
