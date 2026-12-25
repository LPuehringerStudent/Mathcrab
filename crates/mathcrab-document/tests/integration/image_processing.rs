//! Image processing, compared with the values Mathcad Prime calculates, or
//! with values derived by hand where its results differ on purpose.

use std::path::PathBuf;

use mathcrab_core::{Environment, Value, format_value};
use mathcrab_io::IoPolicy;
use mathcrab_parser::parse_statement;

fn run_in(env: &mut Environment, line: &str) -> Result<Value, String> {
    let statement = parse_statement(line).unwrap_or_else(|error| panic!("{line}: {error}"));
    env.exec(&statement).map_err(|error| error.to_string())
}

/// The result of the last of several lines, which are separated by `|`.
fn run(lines: &str) -> Result<Value, String> {
    let mut env = Environment::new();
    let results = lines.split('|').map(|line| run_in(&mut env, line.trim()));
    results.last().unwrap()
}

fn text(lines: &str) -> String {
    match run(lines) {
        Ok(value) => format_value(&value, &Default::default()),
        Err(error) => format!("error: {error}"),
    }
}

fn collect(value: &Value, found: &mut Vec<f64>) {
    match value {
        Value::Number(number) => found.push(number.re()),
        Value::Vector(items) => items.iter().for_each(|item| collect(item, found)),
        Value::Matrix(matrix) => matrix.data.iter().for_each(|item| collect(item, found)),
        other => panic!("not a number: {other:?}"),
    }
}

fn numbers(lines: &str) -> Vec<f64> {
    let value = run(lines).unwrap_or_else(|error| panic!("{lines}: {error}"));
    let mut found = Vec::new();
    collect(&value, &mut found);
    found
}

fn check_text(cases: &[(&str, &str)]) {
    for (lines, expected) in cases {
        assert_eq!(text(lines), *expected, "{lines}");
    }
}

/// Rows of an image drawn with `#` for 1 and `.` for 0, as a matrix.
fn drawn(rows: &[&str]) -> String {
    let row = |row: &&str| {
        let cells = row.chars().map(|c| if c == '#' { "1" } else { "0" });
        cells.collect::<Vec<_>>().join(",")
    };
    format!("[{}]", rows.iter().map(row).collect::<Vec<_>>().join(";"))
}

#[track_caller]
fn check_drawing(line: &str, expected: &[&str]) {
    assert_eq!(numbers(line), numbers(&drawn(expected)), "{line}");
}

/// Each line of the file has a call and the value of Mathcad for it.
#[test]
fn values_agree_with_mathcad() {
    let mut count = 0;
    for line in include_str!("../image_processing.txt").lines() {
        let (call, expected) = line.split_once(" = ").unwrap();
        let (found, expected) = (numbers(call), numbers(expected));
        assert_eq!(found.len(), expected.len(), "{call}");
        for (found, expected) in found.iter().zip(expected) {
            let near = (found - expected).abs() <= 1e-6 * expected.abs().max(1e-6);
            assert!(near, "{call}: {found} instead of {expected}");
        }
        count += 1;
    }
    assert!(count > 40, "{count}");
}

#[test]
fn filters_in_the_frequency_domain() {
    // Without a change, the image comes back.
    let image = "M := [1,2,3,9;4,5,6,8;7,8,10,3]";
    for line in [
        "funconv(M, f) - M",
        "funcdeconv(M, f) - M",
        "matconv(M, [1,1,1;1,1,1]) - M",
        "matdeconv(funconv(M, g), [1,1,1;1,1,1]/2) - M",
    ] {
        let found = numbers(&format!("{image} | f(x) := 1 | g(x) := 1/2 | {line}"));
        assert!(found.iter().all(|x| x.abs() < 1e-12), "{line}: {found:?}");
    }
    // Only frequency zero is left: the mean of the image.
    let found = numbers(&format!(
        "{image} | f(x) := if(x == 0, 1, 0) | funconv(M, f)"
    ));
    assert!(found.iter().all(|x| (x - 5.5).abs() < 1e-12), "{found:?}");
    check_text(&[
        (
            "f(x) := x | funcdeconv([1,2,3;4,5,6;7,8,9], f, 0)",
            "error: invalid function argument: the filter is zero at some frequencies; give a third argument above zero",
        ),
        (
            "matconv([1,2,3;4,5,6;7,8,9], [1,2,3])",
            "error: invalid function argument: the filter for this image must have 2 rows and 2 columns",
        ),
    ]);
}

#[test]
fn a_flat_image_has_no_edges() {
    let flat = "M := matrix(6, 7, f)";
    for function in [
        "rowgrad(M)",
        "colgrad(M)",
        "getnoise(M)",
        "canny(M, 1, 1, 2)",
    ] {
        let found = numbers(&format!("f(i,j) := 9 | {flat} | {function}"));
        assert_eq!(found, [0.0; 42], "{function}");
    }
    // Neither has an even slope.
    let found = numbers(&format!("f(i,j) := 7*i + 3*j | {flat} | canny(M, 1, 1, 2)"));
    assert_eq!(found, [0.0; 42]);
}

#[test]
fn opening_and_closing_keep_the_edges_right() {
    let image = drawn(&["##...##", "##.#...", "##..###", "....###"]);
    let square = "[1,1;1,1]";
    check_drawing(
        &format!("open({image}, {square}, 1)"),
        &["##.....", "##.....", "##..###", "....###"],
    );
    let image = drawn(&["##.####", "#####.#", "##.####"]);
    check_drawing(
        &format!("close({image}, {square}, 1)"),
        &["#######", "#######", "#######"],
    );
    // Opening never adds light and closing never takes any, up to the border.
    for (line, sign) in [("M - gray_open(M, E)", 1.0), ("gray_close(M, E) - M", 1.0)] {
        let found = numbers(&format!(
            "M := [200,14,30,12;130,255,12,71;20,90,90,130] | E := [0,5;3,9] | {line}"
        ));
        assert!(found.iter().all(|x| x * sign >= 0.0), "{line}: {found:?}");
    }
}

#[test]
fn thin_lines_and_skeletons() {
    let bar = drawn(&["......", ".####.", ".####.", ".####.", "......"]);
    let line = numbers(&format!("thin({bar}, 1)"));
    assert!((2.0..=3.0).contains(&line.iter().sum()), "{line:?}");
    // A square does not vanish, and a ring stays closed.
    assert_eq!(numbers("rows(thin([1,1;1,1], 1))"), [2.0]);
    assert!(numbers("thin([1,1;1,1], 1)").contains(&1.0));
    let ring = drawn(&["#####", "#####", "##.##", "#####", "#####"]);
    check_drawing(
        &format!("thin({ring}, 1)"),
        &[".....", "..#..", ".#.#.", "..#..", "....."],
    );
    check_drawing(
        &format!("skeleton({}, 1)", drawn(&["#####", "#####", "#####"])),
        &["#...#", ".###.", "#...#"],
    );
    check_drawing(
        &format!("skeleton({}, 1)", drawn(&["....", ".##.", ".##."])),
        &["....", ".##.", ".##."],
    );
}

#[test]
fn distances_are_exact() {
    let found = numbers("distform([1,0,0;0,0,0;0,0,0], 1)");
    let expected = [0.0_f64, 1.0, 4.0, 1.0, 2.0, 5.0, 4.0, 5.0, 8.0].map(f64::sqrt);
    assert_eq!(found, expected);
    // Every pixel against the direct calculation.
    let image = "f(i,j) := if(mod(i^2 + 3*j + i*j, 11) == 0, 1, 0) | M := matrix(9, 13, f)";
    let pixels = numbers(&format!("{image} | M"));
    let found = numbers(&format!("{image} | distform(M, 1)"));
    for (index, distance) in found.iter().enumerate() {
        let place = |index: usize| ((index / 13) as f64, (index % 13) as f64);
        let nearest = (0..pixels.len())
            .filter(|&other| pixels[other] == 1.0)
            .map(|other| (place(index).0 - place(other).0).hypot(place(index).1 - place(other).1))
            .fold(f64::INFINITY, f64::min);
        assert!((distance - nearest).abs() < 1e-12, "{index}");
    }
}

#[test]
fn features_of_shapes() {
    // A line of three pixels going up to the right, on a background of zeros.
    let found = numbers("shape_features([0,0,1;0,1,0;1,0,0])");
    assert_eq!(found.len(), 2 * 51);
    let line = &found[51..];
    let spread = (2.0_f64 / 3.0).sqrt();
    assert_eq!(line[..4], [1.0, 1.0, spread, spread]);
    assert!((line[4] - (4.0_f64 / 3.0).sqrt()).abs() < 1e-12);
    assert_eq!(line[5], 0.0);
    assert_eq!(line[6..8], [3.0, 1.0 / 3.0]);
    assert!((line[8] - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
    assert_eq!(line[9], -1.0);
    assert_eq!(line[10..14], [0.0, 2.0, 0.0, 2.0]);
    // A block of two by six is three times as long as wide by its spread.
    let block = numbers("shape_features([1,1,1,1,1,1;1,1,1,1,1,1])");
    assert!((block[9].powi(2) - (35.0 / 12.0) / 0.25).abs() < 1e-9);
    assert_eq!(block[8], 0.0);
    // An upright one points up.
    let upright = numbers("shape_features([1;1;1])");
    assert!((upright[8].abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
}

#[test]
fn moving_and_turning() {
    let image = "M := [1,2,3;4,5,6]";
    check_text(&[
        (&format!("{image} | rotate(M, 90)"), "[3, 6; 2, 5; 1, 4]"),
        (&format!("{image} | rotate(M, -90)"), "[4, 1; 5, 2; 6, 3]"),
        (&format!("{image} | rotate(M, 540)"), "[6, 5, 4; 3, 2, 1]"),
        (&format!("{image} | horzflip(M)"), "[3, 2, 1; 6, 5, 4]"),
        (&format!("{image} | vertflip(M)"), "[4, 5, 6; 1, 2, 3]"),
        (
            &format!("{image} | translate(M, 1, -1, 0)"),
            "[0, 0, 0; 2, 3, 0]",
        ),
        (
            &format!("{image} | zoom(M, 1/2, 2)"),
            "[2.5, 2.5, 3.5, 3.5, 4.5, 4.5]",
        ),
        (
            &format!("{image} | zoom(M, 0, 1)"),
            "error: invalid function argument: the factors must be positive",
        ),
    ]);
    // A symmetrical image stays symmetrical, and its middle in the middle.
    let found = numbers("rotate([1,2,1;2,9,2;1,2,1], 30)");
    let mut turned = found.clone();
    turned.reverse();
    let near = |(a, b): (&f64, &f64)| (a - b).abs() < 1e-12;
    assert!(found.iter().zip(&turned).all(near), "{found:?}");
    assert_eq!(found.len(), 16);
}

#[test]
fn origin_counts_positions() {
    check_text(&[
        ("putregion([1,2;3,4], 9, 0, 1)", "[1, 9; 3, 4]"),
        (
            "ORIGIN := 1 | putregion([1,2;3,4], 9, 1, 2)",
            "[1, 9; 3, 4]",
        ),
        (
            "ORIGIN := 1 | putregion([1,2;3,4], 9, 0, 1)",
            "error: invalid function argument: the second image must lie inside the first one",
        ),
        (
            "subcolor([1,2,3,4,5,6;7,8,9,10,11,12], 1, 1, 0, 1)",
            "[7, 8, 9, 10, 11, 12]",
        ),
        (
            "ORIGIN := 1 | subcolor([1,2,3,4,5,6;7,8,9,10,11,12], 1, 2, 2, 2)",
            "[2, 4, 6; 8, 10, 12]",
        ),
        ("ORIGIN := 1 | levelmap([0,1;2,0], [9;8;7])", "[9, 8; 7, 9]"),
        ("ORIGIN := 1 | extract([1,2,3;4,5,6], 2)", "[2, 5]"),
    ]);
}

#[test]
fn colors() {
    check_text(&[
        ("rgb_to_hls(255, 0, 0)", "[0, 127.5, 255]"),
        ("hls_to_rgb(240, 127.5, 255)", "[0, 0, 255]"),
        ("hsv_to_rgb([480; 255; 100])", "[0, 100, 0]"),
        ("rgb_to_hsv([0;0;0])", "[0, 0, 0]"),
        (
            "rgb_to_gray([1,2,10,20,100,200;0,0,0,0,0,0])",
            "[17.569, 35.138; 0, 0]",
        ),
        ("extract([1,2,3;4,5,6])", "[[1, 4], [2, 5], [3, 6]]"),
        ("replace([1,2,3;4,5,6], [8;9], 2)", "[1, 8, 3; 4, 9, 6]"),
        (
            "gray_to_rgb([0,9;7,8], [9,1,2,3;7,4,5,6])",
            "[0, 1, 0, 2, 0, 3; 4, 8, 5, 8, 6, 8]",
        ),
        (
            "rgb_to_hls(256, 0, 0)",
            "error: invalid function argument: red, green and blue must be from 0 to 255",
        ),
    ]);
    // There and back again.
    let image = "M := [10,200,30,40,0,255;255,1,77,78,79,80]";
    for system in ["hls", "hsv", "yiq", "ycbcr"] {
        let line = format!("{image} | {system}_to_rgb(rgb_to_{system}(M))");
        assert_eq!(numbers(&line), numbers(&format!("{image} | M")), "{system}");
    }
}

#[test]
fn brightness() {
    check_text(&[
        // Dark and bright values are told apart.
        ("binarize([10,12,200;11,210,190])", "[0, 0, 1; 0, 1, 1]"),
        ("binarize([1,2,3,4], 3)", "[0, 0, 1, 1]"),
        ("binarize([1,2,3,4], 2, 3, 7, 8)", "[8, 7, 7, 8]"),
        ("f(x) := x^2 | funmap([1,2;3,4], f)", "[1, 4; 9, 16]"),
        ("threshold([1,2,3], 2)", "[0, 2, 3]"),
        ("imhist([0;255;300;128], 2)", "[1, 2]"),
        ("imhist2([5;5], 3)", "[2, 0, 0]"),
        ("mask([1,2,3], [0,1,5])", "[0, 2, 3]"),
        ("and([1,5], [3,2])", "[1, 2]"),
        ("or([1,5], [3,2])", "[3, 5]"),
        ("addnoise([5,250], 0, 9)", "[5, 250]"),
        (
            "scale([4,4], 0, 1)",
            "error: invalid function argument: all values are equal, so they cannot be scaled",
        ),
    ]);
    // About half of the pixels change with a probability of one half.
    let found = numbers("f(i,j) := 100 | addnoise(matrix(50, 50, f), 0.5, 20)");
    let of = |value: f64| found.iter().filter(|&&x| x == value).count();
    assert_eq!(of(80.0) + of(100.0) + of(120.0), 2500);
    assert!((1100..1400).contains(&of(100.0)), "{}", of(100.0));
    assert!((500..750).contains(&of(80.0)), "{}", of(80.0));
}

#[test]
fn short_names_stay_free_for_variables() {
    check_text(&[
        ("open := 3 | close := 4 | open + close", "7"),
        ("or := 2 | mask := or*3", "6"),
        ("scale(x) := 2*x | scale(4)", "8"),
        ("center := [1;2] | center[1]", "2"),
    ]);
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn image_files() {
    let name = format!("mathcrab-image-files-{}", std::process::id());
    let folder = Folder(std::env::temp_dir().join(name));
    std::fs::create_dir_all(&folder.0).unwrap();
    let mut env = Environment::new();
    env.set_io_policy(Some(IoPolicy::new(&folder.0)));
    let mut run = |line: &str| match run_in(&mut env, line) {
        Ok(value) => format_value(&value, &Default::default()),
        Err(error) => error,
    };
    run(r#"WRITEBMP("gray.bmp", [0,100;200,255])"#);
    assert_eq!(run(r#"READBMP("gray.bmp")"#), "[0, 100; 200, 255]");
    assert_eq!(run(r#"READ_IMAGE("gray.bmp")"#), "[0, 100; 200, 255]");

    let color = "[10,20,30,40,50,60;0,255,0,255,0,255]";
    for file in ["c.bmp", "c.png", "c.tif", "c.ppm"] {
        run(&format!(r#"WRITERGB("{file}", {color})"#));
        let found = run(&format!(r#"READRGB("{file}")"#));
        assert_eq!(found, "[10, 20, 30, 40, 50, 60; 0, 255, 0, 255, 0, 255]");
    }
    assert_eq!(run(r#"READ_RED("c.bmp")"#), "[10, 20; 0, 255]");
    assert_eq!(run(r#"READ_GREEN("c.bmp")"#), "[30, 40; 0, 255]");
    assert_eq!(run(r#"READ_BLUE("c.bmp")"#), "[50, 60; 0, 255]");
    for (whole, parts) in [
        ("HLS", ["HUE", "LIGHT", "HLS_SAT"]),
        ("HSV", ["HUE", "HSV_SAT", "VALUE"]),
    ] {
        let lower = whole.to_lowercase();
        let found = run(&format!(r#"READ_{whole}("c.bmp")"#));
        assert_eq!(found, run(&format!("rgb_to_{lower}({color})")));
        for (index, part) in parts.iter().enumerate() {
            let channel = format!(r#"extract(READ_{whole}("c.bmp"), {})"#, index + 1);
            assert_eq!(run(&format!(r#"READ_{part}("c.bmp")"#)), run(&channel));
        }
        run(&format!(
            r#"WRITE_{whole}("d.png", rgb_to_{lower}({color}))"#
        ));
        assert_eq!(run(r#"READRGB("d.png")"#), run(color));
    }
    for (line, part) in [
        (r#"WRITEBMP("x.bmp", [256])"#, "from 0 to 255"),
        (r#"WRITERGB("x.bmp", [1,2])"#, "multiple of 3"),
        (r#"WRITEBMP("x.gif", [1])"#, "not supported"),
        (r#"WRITEBMP("../x.bmp", [1])"#, "failed"),
        (r#"READBMP("none.bmp")"#, "failed"),
    ] {
        let error = run(line);
        assert!(error.contains(part), "{line}: {error}");
    }
}
