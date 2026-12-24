//! Functions for pairs of matrices, kernels, coordinates, money, mixed units
//! and files. Expected values come from the library of Mathcad Prime.

use mathcrab_core::{
    Environment, FormatOptions, Number, Value, format_value, format_value_in_unit,
};
use mathcrab_document::symbolic::SymbolicSeeds;
use mathcrab_io::IoPolicy;
use mathcrab_parser::parse_statement;

fn eval_in(env: &mut Environment, source: &str) -> Result<Value, String> {
    let statement = parse_statement(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    env.exec(&statement).map_err(|error| error.to_string())
}

fn eval(source: &str) -> Value {
    eval_in(&mut Environment::new(), source).unwrap_or_else(|error| panic!("{source}: {error}"))
}

fn fails(source: &str) -> String {
    match eval_in(&mut Environment::new(), source) {
        Ok(value) => panic!("{source} gave {value:?}"),
        Err(error) => error,
    }
}

fn numbers(value: &Value) -> Vec<f64> {
    match value {
        Value::Number(Number::Real(value)) => vec![*value],
        Value::Quantity(quantity) => vec![quantity.value.re()],
        Value::Vector(items) => items.iter().flat_map(numbers).collect(),
        Value::Matrix(matrix) => matrix.data.iter().flat_map(numbers).collect(),
        other => panic!("{other:?} is no real number"),
    }
}

#[track_caller]
fn check(source: &str, expected: &[f64]) {
    let found = numbers(&eval(source));
    assert_eq!(found.len(), expected.len(), "{source}: {found:?}");
    for (found, expected) in found.iter().zip(expected) {
        let tolerance = 1e-9 * expected.abs().max(1.0);
        assert!(
            (found - expected).abs() <= tolerance,
            "{source}: {found} instead of {expected}"
        );
    }
}

#[test]
fn generalized_eigenvalues_and_vectors() {
    let pair = "[1,2;3,4],[2,1;1,3]";
    check(
        &format!("genvals({pair})"),
        &[1.471_779_788_708_135, -0.271_779_788_708_134_7],
    );
    check(
        "genvals([4,1,2;1,3,0;2,0,1],[2,0,0;0,1,0;0,0,5])",
        &[3.394_063_468_1, 1.822_106_393_7, -0.016_169_861_82],
    );
    check(
        &format!("genvecs({pair})"),
        &[0.271_779_788_708, 1.0, 1.0, -0.679_449_471_77],
    );
    check(
        &format!("genvecs({pair},\"L\")"),
        &[0.786_299_647_847, 1.0, 1.0, -0.471_779_788_708],
    );
    // A singular second matrix has infinite eigenvalues.
    check("genvals([1,2;3,4],[1,1;1,1])", &[f64::MAX, f64::MAX]);
    check("genvals([2,0;0,3],[1,0;0,0])", &[f64::MAX, 2.0]);
    assert_eq!(
        format_value(
            &eval("genvals([0,1;-1,0],[1,0;0,1])"),
            &FormatOptions::default()
        ),
        "[i, -1i]"
    );
    fails("genvals([1,2;3,4],[1,2,3;4,5,6;7,8,9])");
}

#[test]
fn products_and_lengths() {
    check(
        "kronecker([1,2;3,4],[0,5;6,7])",
        &[
            0.0, 5.0, 0.0, 10.0, 6.0, 7.0, 12.0, 14.0, 0.0, 15.0, 0.0, 20.0, 18.0, 21.0, 24.0, 28.0,
        ],
    );
    check("norm([3;4])", &[5.0]);
    check("norm([3 m;4 m])", &[5.0]);
}

#[test]
fn kernels_with_boundaries_and_overlaps() {
    let short = "[1;2;3;4],[1;10;100]";
    check("convolve([1;2;3;4],[1;10])", &[1.0, 12.0, 23.0, 34.0, 40.0]);
    check(
        &format!("crosscorr({short})"),
        &[321.0, 432.0, 43.0, 4.0, 100.0, 210.0],
    );
    check(
        &format!("convolve({short},0,2)"),
        &[400.0, 1.0, 12.0, 123.0, 234.0, 340.0],
    );
    let long = "[1;2;3;4;5],[1;10;100]";
    for (name, options, expected) in [
        ("convolve", "1,1", [451.0, 512.0, 123.0, 234.0, 345.0]),
        ("convolve", "1,2", [512.0, 123.0, 234.0, 345.0, 451.0]),
        ("convolve", "2,1", [211.0, 112.0, 123.0, 234.0, 345.0]),
        ("convolve", "2,3", [123.0, 234.0, 345.0, 455.0, 554.0]),
        ("convolve", "3,1", [111.0, 112.0, 123.0, 234.0, 345.0]),
        ("crosscorr", "1", [154.0, 215.0, 321.0, 432.0, 543.0]),
        ("crosscorr", "2", [112.0, 211.0, 321.0, 432.0, 543.0]),
        ("crosscorr", "3,2", [211.0, 321.0, 432.0, 543.0, 554.0]),
    ] {
        check(&format!("{name}({long},{options})"), &expected);
    }
    let image = "[1,2,3;4,5,6;7,8,9]";
    let kernel = "[1,10;100,1000]";
    check(
        &format!("convolve({image},{kernel})"),
        &[
            1.0, 12.0, 23.0, 104.0, 1245.0, 2356.0, 407.0, 4578.0, 5689.0,
        ],
    );
    check(
        &format!("convolve({image},{kernel},2,[2;1])"),
        &[
            1144.0, 1245.0, 2356.0, 4477.0, 4578.0, 5689.0, 7777.0, 7878.0, 8989.0,
        ],
    );
    check(
        &format!("crosscorr({image},{kernel})"),
        &[
            1000.0, 2100.0, 3200.0, 4010.0, 5421.0, 6532.0, 7040.0, 8754.0, 9865.0,
        ],
    );
    check(
        &format!("crosscorr({image},[1,1,1;1,1,1;1,1,1],3)"),
        &[21.0, 27.0, 33.0, 39.0, 45.0, 51.0, 57.0, 63.0, 69.0],
    );
    check("deconvolve([1;12;23;34;40],[1;10])", &[1.0, 2.0, 3.0, 4.0]);
    assert!(fails(&format!("convolve({long},4)")).contains("0, 1, 2, or 3"));
    assert!(fails(&format!("convolve({long},1,4)")).contains("kernel dimensions"));
}

#[test]
fn money() {
    check("fvc(0.1,[100;200;300])", &[641.0]);
    check("fvadj(100,[0.1;0.2])", &[132.0]);
    check("cnper(0.05,1000,2000)", &[14.206_699_082_890_461]);
    check("crate(10,1000,2000)", &[0.071_773_462_536_293_13]);
    fails("cnper(0,1000,2000)");
    fails("crate(10,-1000,2000)");
}

#[test]
fn points_and_coordinates() {
    check("logspace(1,1000,4)", &[1.0, 10.0, 100.0, 1000.0]);
    check("logspace(3 m,5 m,1)", &[3.0]);
    check("logpts(-1,2,3)", &[0.1, 0.4, 0.7, 1.0, 4.0, 7.0]);
    check("vec(1,2)", &[1.0, 2.0]);
    check("vec(1..4)", &[1.0, 2.0, 3.0, 4.0]);
    let quarter = std::f64::consts::FRAC_PI_4;
    check("xy2pol(1,-1)", &[2_f64.sqrt(), 7.0 * quarter]);
    check("xy2pol([3 m;0 m])", &[3.0, 0.0]);
    check("pol2xy(2,pi/2)", &[0.0, 2.0]);
    check("cyl2xyz(2,pi,3)", &[-2.0, 0.0, 3.0]);
    check("xyz2cyl(-1,-1,2)", &[2_f64.sqrt(), -3.0 * quarter, 2.0]);
    check("sph2xyz(2,0,pi/2)", &[2.0, 0.0, 0.0]);
    check("xyz2sph(1,1,0)", &[2_f64.sqrt(), quarter, 2.0 * quarter]);
    check("ε(0,1,2)", &[1.0]);
    check("ε(1,0,2)", &[-1.0]);
    check("ε(1,1,2)", &[0.0]);
    fails("ε(1,2,3)");
    fails("xy2pol(1 m, 1 s)");
}

#[test]
fn functions_of_numbers_take_vectors() {
    check("sin([0;pi/2])", &[0.0, 1.0]);
    check("mod([7;8],5)", &[2.0, 3.0]);
    check("atan2([1;0],[0;1])", &[0.0, std::f64::consts::FRAC_PI_2]);
    check("Floor([1.2;2.7],0.5)", &[1.0, 2.5]);
    check("dnorm(0,[0;1],1)", &[0.398_942_280_401, 0.241_970_724_519]);
    // A matrix of one column is a vector.
    check("npv(0.1,[100;200])", &[256.198_347_107_438]);
    check("dot([1;2],[3;4])", &[11.0]);
    fails("sin([1,2;3,4])");
    fails("mod([1;2;3],[1;2])");
}

#[test]
fn text_and_types() {
    let text = |source: &str| match eval(source) {
        Value::String(text) => text,
        other => panic!("{source}: {other:?}"),
    };
    assert_eq!(
        text(r#"format("x is {0}, {1}", 2.5, "a")"#),
        "x is 2.5, \"a\""
    );
    assert_eq!(text(r#"format("{1}{{}}{0}", 1, 2)"#), "2{}1");
    assert_eq!(text("format(5 cm)"), "0.05m");
    assert_eq!(text("format([1;2;3;4])"), "vector{4} [1, 2, ..., 4]");
    assert_eq!(text("format([1,2;3,4])"), "matrix{2,2} [[1, 2], [3, 4]]");
    fails(r#"format("{1}", 1)"#);
    check("ln0(0)", &[-1e307]);
    check("ln0(1)", &[0.0]);
    check("SIUnitsOf(5 cm)", &[1.0]);
    assert!(matches!(eval("SIUnitsOf(5 cm)"), Value::Quantity(_)));
    assert!(numbers(&eval("time(0)"))[0] > 1.7e9);
}

#[test]
fn mixed_units_read_and_write() {
    check(r#"FIF("5' 3-1/2\"")"#, &[1.6129]);
    check("DMS(180,30)", &[180.5_f64.to_radians()]);
    check(r#"hhmmss("1:02:03.5")"#, &[3723.5]);
    let shown = |source: &str, unit: &str| {
        format_value_in_unit(&eval(source), unit, &FormatOptions::default())
    };
    assert_eq!(shown("1.6129 m", "FIF").unwrap(), "5' 3-1/2\"");
    assert_eq!(shown("30.5 deg", "DMS").unwrap(), "[30, 30, 0]");
    assert_eq!(shown("90 min", "hhmmss").unwrap(), "1:30:0");
    assert!(shown("3 s", "FIF").is_err());
}

#[test]
fn clear_removes_definitions() {
    let mut env = Environment::new();
    let mut seeds = SymbolicSeeds::default();
    for line in ["m := 5", "f(x) := x^2", "b := 2", "clear(m, f)"] {
        let statement = parse_statement(line).unwrap();
        seeds.define(&statement);
        env.exec(&statement).unwrap();
    }
    assert!(matches!(eval_in(&mut env, "m"), Ok(Value::Quantity(_))));
    assert!(eval_in(&mut env, "f(2)").is_err());
    assert!(eval_in(&mut env, "b").is_ok());
    assert!(eval_in(&mut env, "clear(TOL)").is_err());
    let resolved = seeds.resolve(&parse_statement("f(3) -> simplify").unwrap());
    assert!(
        resolved
            .symbolic_text()
            .is_none_or(|text| text != Ok("9".into()))
    );
}

#[test]
fn variables_of_an_expression() {
    let mut seeds = SymbolicSeeds::default();
    seeds.define(&parse_statement("f(x) := a*x + b").unwrap());
    let resolve = |source: &str| {
        let resolved = seeds.resolve(&parse_statement(source).unwrap());
        resolved.symbolic_text().unwrap()
    };
    assert_eq!(resolve("getVariables(x^2 + sin(y)) ->").unwrap(), "[x, y]");
    assert_eq!(resolve("getVariables(f) ->").unwrap(), "[a, b, x]");
    assert_eq!(resolve("getVariables(f(t)) ->").unwrap(), "[a, b, t]");
    assert_eq!(resolve("hasVariables(x*y, x) ->").unwrap(), "1");
    assert_eq!(resolve("hasVariables(x*y, x, z) ->").unwrap(), "0");
    assert_eq!(resolve("hasVariables(3) ->").unwrap(), "0");
    assert!(resolve("hasVariables(x, 2) ->").is_err());
}

#[test]
fn files() {
    let folder = std::env::temp_dir().join(format!("mathcrab-files-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut env = Environment::new().with_io_policy(IoPolicy::new(&folder));
    let mut run = |source: &str| {
        eval_in(&mut env, source).unwrap_or_else(|error| panic!("{source}: {error}"))
    };
    std::fs::write(
        folder.join("a.txt"),
        "a, b, c\n1, 2.5,\n\n\"x, y\", 1,234e1, 7\n",
    )
    .unwrap();
    std::fs::write(folder.join("b.txt"), "123456\n789012\n").unwrap();
    std::fs::write(folder.join("c.txt"), "1,5;2,5\n3;4\n").unwrap();

    let table = run(r#"READFILE("a.txt","delimited",2,1,-1)"#);
    let Value::Matrix(table) = table else {
        panic!("no matrix");
    };
    assert_eq!((table.rows, table.cols), (2, 4));
    assert_eq!(table.data[4], Value::String("x, y".into()));
    assert_eq!(numbers(&table.data[2]), [-1.0]);
    assert_eq!(
        numbers(&run(r#"READFILE("b.txt","fixed",[2;4;6])"#)),
        [12.0, 34.0, 56.0, 78.0, 90.0, 12.0]
    );
    assert_eq!(
        numbers(&run(r#"READFILE("b.txt","Fixed",[2;4;6],[2;2],[2;3])"#)),
        [90.0, 12.0]
    );
    assert_eq!(
        numbers(&run(r#"READFILE("c.txt","delimited",1,1,0,",")"#)),
        [1.5, 2.5, 3.0, 4.0]
    );
    for name in ["out.txt", "out.xlsx"] {
        run(&format!(r#"WRITEFILE("{name}",[1,2.5;-3,1e20])"#));
        let read = run(&format!(r#"READFILE("{name}")"#));
        assert_eq!(numbers(&read), [1.0, 2.5, -3.0, 1e20]);
    }

    run(r#"WRITEBIN("a.bin","byte",0,[300,-4;2.6,2.5])"#);
    assert_eq!(
        numbers(&run(r#"READBIN("a.bin","byte",0,2)"#)),
        [255.0, 0.0, 3.0, 3.0]
    );
    assert_eq!(
        numbers(&run(r#"READBIN("a.bin","uint16",1)"#)),
        [65280.0, 771.0]
    );
    assert_eq!(
        numbers(&run(r#"READBIN("a.bin","byte",0,1,1,2)"#)),
        [0.0, 3.0]
    );
    run(r#"WRITEBIN("d.bin","double",1,[1.25;-1e300])"#);
    assert_eq!(
        numbers(&run(r#"READBIN("d.bin","double",1)"#)),
        [1.25, -1e300]
    );

    run(r#"WRITEWAV("s.wav",8000,16,[1,-2;300,-32768;5.9,7])"#);
    assert_eq!(
        numbers(&run(r#"READWAV("s.wav")"#)),
        [1.0, -2.0, 300.0, -32768.0, 5.0, 7.0]
    );
    assert_eq!(
        numbers(&run(r#"GETWAVINFO("s.wav")"#)),
        [2.0, 8000.0, 16.0, 32000.0]
    );
    run(r#"WRITEWAV("t.wav",8000,8,[0;128;255])"#);
    assert_eq!(numbers(&run(r#"READWAV("t.wav")"#)), [0.0, 128.0, 255.0]);
    assert!(eval_in(&mut env, r#"WRITEWAV("t.wav",8000,8,[256])"#).is_err());
    assert!(eval_in(&mut env, r#"READWAV("a.txt")"#).is_err());
    assert!(eval_in(&mut env, r#"READBIN("../x.bin","byte")"#).is_err());
    std::fs::remove_dir_all(&folder).unwrap();
}
