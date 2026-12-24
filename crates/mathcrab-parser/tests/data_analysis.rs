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

const LINE: &str = "[0;1;2;3;4;5], [1.1;2.9;5.2;6.8;9.1;10.7]";
const WAVE: &str = "[0;1;2;3;4;5;6;7;8;9], [0;0.8;0.9;0.1;-0.8;-1;-0.3;0.7;1;0.4]";

/// Numbers in the result of a call with `f(x, b) := b0 + b1·x` and
/// `g(x, a, b) := a·e^(b·x)` defined.
fn fitted(line: &str) -> Vec<f64> {
    let mut env = Environment::new();
    let mut last = None;
    for line in ["f(x, b) := b[0] + b[1]*x", "g(x, a, b) := a*exp(b*x)", line] {
        let statement = parse_statement(line).unwrap_or_else(|error| panic!("{line}: {error}"));
        last = Some(
            env.exec(&statement)
                .unwrap_or_else(|error| panic!("{line}: {error}")),
        );
    }
    numbers(&last.expect("a result"))
}

fn assert_near(found: &[f64], expected: &[f64], allowed: f64, line: &str) {
    assert_eq!(found.len(), expected.len(), "{line}: {found:?}");
    for (x, y) in found.iter().zip(expected) {
        assert!(
            (x - y).abs() <= allowed * y.abs().max(1e-3),
            "{line}: {x} instead of {y}"
        );
    }
}

#[test]
fn fits_have_confidence_limits() {
    let line = format!("confidence({LINE}, f, [1.1; 1.9], 0.95)");
    let expected = [
        0.5220687197498539,
        2.776445105197791,
        0.17243362300514944,
        0.0,
    ];
    assert_near(&fitted(&line), &expected, 1e-6, &line);

    // The exact solution of the linear problem; Mathcad stops at 1.0953.
    let line = format!("LeastSquaresFit({LINE}, f, [1; 1], 0.95)");
    let expected = [
        1.0952380952,
        0.7099595821,
        1.4805166084,
        1.9485714286,
        1.8213181238,
        2.0758247333,
    ];
    assert_near(&fitted(&line), &expected, 1e-8, &line);

    // Mathcad's results, which are good to about four digits.
    let curve = "[0;1;2;3;4;5], [10;6;3.7;2.2;1.3;0.8], g, [5; -1], 0.95";
    let line = format!("LeastSquaresFit({curve})");
    let expected = [
        9.993493048932034,
        9.899550875520081,
        10.087435222343988,
        -0.504220608139297,
        -0.5130537177315703,
        -0.4953874985470238,
    ];
    assert_near(&fitted(&line), &expected, 1e-4, &line);
    let line = format!("LeastSquaresFit({curve}, [0, 20; -0.4, 0])");
    let expected = [
        9.282399165050531,
        7.642429886996981,
        10.922368443104082,
        -0.4,
        -0.5328877661427388,
        -0.26711223385726124,
    ];
    assert_near(&fitted(&line), &expected, 1e-5, &line);
}

#[test]
fn rational_fits() {
    let line = format!("rationalfit({LINE}, 0.95, 1, 1)");
    let found = fitted(&line);
    let values: Vec<f64> = found.iter().step_by(3).copied().collect();
    let expected = [1.036961711951984, 2.0468641949885895, 0.00909977751804601];
    assert_near(&values, &expected, 1e-5, &line);
    // The interval is the one of the t distribution with 3 degrees of freedom.
    assert_near(&[found[2] - found[0]], &[0.6164777], 1e-5, &line);

    // Thurber's data on electron mobility, with the values NIST certifies.
    let x = "[-3.067;-2.981;-2.921;-2.912;-2.84;-2.797;-2.702;-2.699;-2.633;-2.481;-2.363;\
             -2.322;-1.501;-1.46;-1.274;-1.212;-1.1;-1.046;-0.915;-0.714;-0.566;-0.545;-0.4;\
             -0.309;-0.109;-0.103;0.01;0.119;0.377;0.79;0.963;1.006;1.115;1.572;1.841;2.047;2.2]";
    let y = "[80.574;84.248;87.264;87.195;89.076;89.608;89.868;90.101;92.405;95.854;100.696;\
             101.06;401.672;390.724;567.534;635.316;733.054;759.087;894.206;990.785;1090.109;\
             1080.914;1122.643;1178.351;1260.531;1273.514;1288.339;1327.543;1353.863;1414.509;\
             1425.208;1421.384;1442.962;1464.35;1468.705;1447.894;1457.628]";
    let line = format!("rationalfit({x}, {y}, 0.95, 3, 3)");
    let found = fitted(&line);
    let values: Vec<f64> = found.iter().step_by(3).copied().collect();
    let certified = [
        1288.1396800,
        1491.0792535,
        583.23836877,
        75.416644291,
        0.96629502864,
        0.39797285797,
        0.049727297349,
    ];
    assert_near(&values, &certified, 1e-6, "Thurber");
    // t(0.975, 30 degrees of freedom) times the certified deviation.
    assert_near(
        &[found[2] - found[0]],
        &[2.0422724563 * 4.6647963344],
        1e-5,
        "Thurber",
    );
}

#[test]
fn rational_fits_without_poles() {
    let x = "[1;2;3;4;5;6;7;8;9;10;11;12;13;14;15]";
    let y = "[1.07;0.44;0.35;0.3;0.16;0.2;0.12;0.15;0.07;0.12;0.1;0.04;0.09;0.05;0.08]";
    let roots_inside = |name: &str| {
        let point = run(0, &format!("{name}({x}, {y}, 0.95, 3, 5)")).expect("a fit");
        let Value::Matrix(matrix) = point else {
            panic!("no matrix");
        };
        let b: Vec<f64> = (4..9)
            .map(|row| numbers(&matrix.data[3 * row])[0])
            .collect();
        let bottom = |x: f64| 1.0 + b.iter().rev().fold(0.0, |sum, b| (sum + b) * x);
        (0..=14000).any(|k| bottom(1.0 + f64::from(k) / 1000.0) <= 0.0)
    };
    assert!(!roots_inside("rationalfitnp"));
}

#[test]
fn splines_that_find_their_knots() {
    check(&[
        (
            0,
            &format!("Spline2({WAVE}, 3)"),
            &[
                4.0,
                2.0,
                0.0,
                4.5,
                9.0,
                -0.08105378159606705,
                2.8783882939741563,
                -4.558766946417044,
                2.3616633522492143,
                0.4112539107116252,
                0.14394005789058387,
                0.0,
                2.441306193930716,
                0.9997645365407039,
                0.0592896332253254,
            ],
        ),
        (
            0,
            &format!("Spline2({WAVE}, 2)"),
            &[
                3.0,
                3.0,
                0.0,
                3.0300946787564933,
                6.271255958421328,
                9.0,
                -0.023848410549925272,
                1.9526186797684753,
                -2.0214137944404897,
                1.7263704968708193,
                0.41170087537817324,
                0.04271297781196388,
                0.0,
                2.5466668124322154,
                0.9999087109654359,
                0.09220564927716565,
            ],
        ),
        (
            0,
            &format!("Spline2({WAVE}, 1, 0.5)"),
            &[
                2.0,
                5.0,
                0.0,
                1.8,
                3.6,
                5.4,
                7.2,
                9.0,
                0.0471606282571565,
                1.211270952952791,
                -0.6210679213275621,
                -1.0891761377604274,
                1.0813751613696245,
                0.482190688377397,
                0.16431329131436662,
                0.0,
                3.5236337839512952,
                1.0,
                0.7348945674703073,
            ],
        ),
        (
            0,
            &format!("Spline2({WAVE}, 3, [1;1;1;1;2;1;1;1;1;1], [0;3;6;9])"),
            &[
                4.0,
                3.0,
                0.0,
                3.0,
                6.0,
                9.0,
                -0.04050038342621959,
                1.7863045599500493,
                -0.23678326387119816,
                -1.637490250195458,
                2.283652703580193,
                0.35385718411977957,
                0.21139043114239783,
                0.0,
                2.4951294941555457,
                0.9999996741650463,
                0.006573833905973186,
            ],
        ),
        (
            0,
            &format!("Binterp(1.5, Spline2({WAVE}, 3, [0;3;6;9]))"),
            &[
                0.9722300052257881,
                -0.277831928471026,
                -0.8976691197303426,
                0.7596722458270261,
            ],
        ),
        (
            0,
            &format!("Binterp([0; 12], Spline2({WAVE}, 3, [0;3;6;9]))"),
            &[
                -0.0482155000420102,
                -22.1552834286975,
                1.9233030276798921,
                -14.75816215888939,
                -2.0371774884708818,
                -5.961460897794199,
                0.7596722458270261,
                -1.1244348160208497,
            ],
        ),
        (
            0,
            &format!("DWS(Spline2({WAVE}, 1))"),
            &[2.5814304767218803],
        ),
    ]);
    // Points on a parabola need one interval, whatever rounding leaves.
    let line = "Spline2([0;1;2;3;4;5;6;7], [0;1;4;9;16;25;36;49], 2)";
    assert_eq!(numbers(&run(0, line).expect("a spline"))[1], 1.0);
}

#[test]
fn wrong_fits_are_errors() {
    for line in [
        "rationalfit([0;1;2], [1;2;3], 0.95, 1, 1)",
        "rationalfit([0;1;2;3], [1;2;3;4], 1, 1, 0)",
        "rationalfit([0;1;2;3], [1;2;3;4], 0.95, -1, 0)",
        "rationalfit([0;1;2;3], [1;2;3;4], 0.95, 1, 0, 0.001, [0,1;0,1])",
        "rationalfit([0;1;2;3], [1;2;3;4], 0.95, 1, 0, [0,1])",
        "LeastSquaresFit([0;1;2;3], [1;2;3;4], 5, [1;1], 0.95)",
        "LeastSquaresFit([0;1;2;3], [1;2;3;4], sin, [1;1], 0.95)",
        "Spline2([0;1;2;3], [0;1;4;9], 3)",
        "Spline2([0;1;2;3;4;5], [0;1;4;9;2;3], 4)",
        "Spline2([0;1;2;3;4;5], [0;1;4;9;2;3], 1, 2)",
        "Spline2([0;0;0;0;0;0], [0;1;4;9;2;3], 1)",
        "Binterp(1, [4;1;0;1])",
        "DWS([1;2;3])",
    ] {
        assert!(text(line).starts_with("error"), "{line}: {}", text(line));
    }
}
