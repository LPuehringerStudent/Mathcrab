mod common;

use std::fs;

use common::TempDir;
use mathcrab_io::{
    CellValue, GrayImage, IoError, IoPolicy, Matrix, PrnWriteOptions, RgbMatrices, append_prn,
    read_csv, read_prn, read_text, write_bmp, write_csv, write_prn, write_rgb, write_text,
};

fn temp_policy(label: &str) -> (TempDir, IoPolicy) {
    let dir = TempDir::new(label);
    let policy = IoPolicy::new(dir.path());
    (dir, policy)
}

#[test]
fn sandbox_rejects_traversal_and_absolute_escape() {
    let (dir, policy) = temp_policy("escape");
    fs::write(dir.path().join("ok.txt"), b"hi").unwrap();

    let traversal = read_text(&policy, "../outside.txt").unwrap_err();
    assert!(
        matches!(traversal, IoError::InvalidPath { .. }),
        "{traversal}"
    );

    let absolute = dir.path().parent().unwrap().join("outside-abs.txt");
    let error = read_text(&policy, &absolute).unwrap_err();
    assert!(matches!(error, IoError::PathEscape { .. }), "{error}");

    let nested_traversal = read_text(&policy, "sub/../../outside.txt").unwrap_err();
    assert!(matches!(nested_traversal, IoError::InvalidPath { .. }));

    let empty = read_text(&policy, "").unwrap_err();
    assert!(matches!(empty, IoError::InvalidPath { .. }));

    let ok = fs::read_to_string(dir.path().join("ok.txt")).unwrap();
    assert_eq!(ok, "hi");
    assert_eq!(read_text(&policy, "ok.txt").unwrap(), "hi");
}

#[test]
fn sandbox_allows_nested_paths_and_blocks_symlink_escape() {
    let (dir, policy) = temp_policy("symlink");
    fs::create_dir_all(dir.path().join("nested")).unwrap();
    write_text(&policy, "nested/file.txt", "nested").unwrap();
    assert_eq!(read_text(&policy, "nested/file.txt").unwrap(), "nested");

    let outside = TempDir::new("outside-target");
    fs::write(outside.path().join("secret.txt"), "secret").unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(
            outside.path().join("secret.txt"),
            dir.path().join("link.txt"),
        )
        .unwrap();
        let error = read_text(&policy, "link.txt").unwrap_err();
        assert!(matches!(error, IoError::PathEscape { .. }), "{error}");

        symlink(outside.path(), dir.path().join("linkdir")).unwrap();
        let error = write_text(&policy, "linkdir/escaped.txt", "nope").unwrap_err();
        assert!(matches!(error, IoError::PathEscape { .. }), "{error}");

        // Dangling symlink outside must be refused rather than followed.
        symlink(
            outside.path().join("missing.txt"),
            dir.path().join("dangling.txt"),
        )
        .unwrap();
        let error = write_text(&policy, "dangling.txt", "nope").unwrap_err();
        assert!(matches!(error, IoError::InvalidPath { .. }), "{error}");

        // Absolute path inside the base directory is accepted.
        let inside_abs = dir.path().join("nested/file.txt");
        assert_eq!(read_text(&policy, &inside_abs).unwrap(), "nested");
    }
}

#[test]
fn unrestricted_policy_allows_absolute_outside_base() {
    let (dir, _sandboxed) = temp_policy("unrestricted-base");
    let outside = TempDir::new("unrestricted-out");
    let policy = IoPolicy::unrestricted(dir.path());
    let target = outside.path().join("abs.txt");
    write_text(&policy, &target, "absolute").unwrap();
    assert_eq!(read_text(&policy, &target).unwrap(), "absolute");
}

#[test]
fn read_only_policy_refuses_all_writes() {
    let (dir, sandboxed) = temp_policy("readonly");
    write_text(&sandboxed, "seed.txt", "seed").unwrap();
    write_prn(
        &sandboxed,
        "seed.prn",
        &Matrix::from_numeric_rows(&[vec![1.0]]).unwrap(),
        &PrnWriteOptions::default(),
    )
    .unwrap();

    let policy = sandboxed.clone().with_read_only(true);
    assert_eq!(read_text(&policy, "seed.txt").unwrap(), "seed");

    for error in [
        write_text(&policy, "new.txt", "x").unwrap_err(),
        write_text(&policy, "seed.txt", "x").unwrap_err(),
        write_csv(
            &policy,
            "new.csv",
            &Matrix::from_rows(vec![vec![CellValue::Number(1.0)]]).unwrap(),
            &Default::default(),
        )
        .unwrap_err(),
        write_prn(
            &policy,
            "new.prn",
            &Matrix::from_numeric_rows(&[vec![1.0]]).unwrap(),
            &PrnWriteOptions::default(),
        )
        .unwrap_err(),
        append_prn(
            &policy,
            "seed.prn",
            &Matrix::from_numeric_rows(&[vec![2.0]]).unwrap(),
            &PrnWriteOptions::default(),
        )
        .unwrap_err(),
    ] {
        assert!(matches!(error, IoError::ReadOnly { .. }), "{error}");
    }
    assert!(!dir.path().join("new.txt").exists());
}

#[test]
fn size_cap_applies_to_reads_writes_and_append() {
    let dir = TempDir::new("sizecap");
    let policy = IoPolicy::new(dir.path()).with_max_file_bytes(8);
    fs::write(dir.path().join("big.txt"), b"0123456789").unwrap();
    let error = read_text(&policy, "big.txt").unwrap_err();
    assert!(
        matches!(
            error,
            IoError::FileTooLarge {
                limit: 8,
                actual: Some(10),
                ..
            }
        ),
        "{error}"
    );

    let write_error = write_text(&policy, "nine.txt", "123456789").unwrap_err();
    assert!(
        matches!(write_error, IoError::FileTooLarge { limit: 8, .. }),
        "{write_error}"
    );
    assert!(!dir.path().join("nine.txt").exists());
    write_text(&policy, "eight.txt", "12345678").unwrap();

    let matrix = Matrix::from_numeric_rows(&[vec![1.0], vec![1.0], vec![1.0], vec![1.0]]).unwrap();
    let options = PrnWriteOptions::default()
        .with_precision(0)
        .with_column_width(0);
    write_prn(
        &policy,
        "small.prn",
        &Matrix::from_numeric_rows(&[vec![1.0]]).unwrap(),
        &options,
    )
    .unwrap();
    let error = append_prn(&policy, "small.prn", &matrix, &options).unwrap_err();
    assert!(matches!(error, IoError::FileTooLarge { .. }), "{error}");
}

#[test]
fn binary_roundtrip_preserves_all_bytes() {
    let (dir, policy) = temp_policy("binary");
    let bytes: Vec<u8> = (0..=255u8).chain([0, 255, 0, 10, 13]).collect();
    mathcrab_io::write_bin(&policy, "data.bin", &bytes).unwrap();
    assert_eq!(mathcrab_io::read_bin(&policy, "data.bin").unwrap(), bytes);
    assert_eq!(fs::read(dir.path().join("data.bin")).unwrap(), bytes);

    let error =
        mathcrab_io::write_bin(&policy, "big.bin", &vec![0u8; 17 * 1024 * 1024]).unwrap_err();
    assert!(matches!(error, IoError::FileTooLarge { .. }), "{error}");
}

#[test]
fn text_rejects_invalid_utf8_and_roundtrips() {
    let (dir, policy) = temp_policy("text");
    write_text(&policy, "unicode.txt", "Grüße\nmath ≥ 1\n").unwrap();
    assert_eq!(
        read_text(&policy, "unicode.txt").unwrap(),
        "Grüße\nmath ≥ 1\n"
    );

    fs::write(dir.path().join("bad.txt"), [0xff, 0xfe, 0xfd]).unwrap();
    let error = read_text(&policy, "bad.txt").unwrap_err();
    assert!(matches!(error, IoError::InvalidData(_)), "{error}");
}

#[test]
fn csv_roundtrip_mixed_types_delimiters_and_quoting() {
    let (_dir, policy) = temp_policy("csv-mixed");
    let matrix = Matrix::from_rows(vec![
        vec![
            CellValue::Number(1.5),
            CellValue::Number(-0.0),
            CellValue::Text("hello, world".to_string()),
        ],
        vec![
            CellValue::Text("multi\nline".to_string()),
            CellValue::Text("say \"hi\"".to_string()),
            CellValue::Text("123".to_string()),
        ],
        vec![
            CellValue::Text(" padded ".to_string()),
            CellValue::Bool(true),
            CellValue::Empty,
        ],
        vec![
            CellValue::Text(String::new()),
            CellValue::Text("plain".to_string()),
            CellValue::Number(42.0),
        ],
    ])
    .unwrap();

    write_csv(&policy, "mixed.csv", &matrix, &Default::default()).unwrap();
    let loaded = read_csv(&policy, "mixed.csv", &Default::default()).unwrap();
    assert_eq!(loaded, matrix);

    write_csv(
        &policy,
        "semi.csv",
        &matrix,
        &mathcrab_io::CsvWriteOptions::default().with_delimiter(';'),
    )
    .unwrap();
    let loaded = read_csv(
        &policy,
        "semi.csv",
        &mathcrab_io::CsvReadOptions::default().with_delimiter(';'),
    )
    .unwrap();
    assert_eq!(loaded, matrix);
}

#[test]
fn csv_ranges_headers_and_empty_modes() {
    let (dir, policy) = temp_policy("csv-range");
    fs::write(
        dir.path().join("data.csv"),
        "name,value,extra\nalpha,1,\nbeta,2,x\ngamma,3,\"\"\n",
    )
    .unwrap();

    let options = mathcrab_io::CsvReadOptions::default()
        .with_skip_header(true)
        .with_row_range(1..=2)
        .with_col_range(0..=1);
    let matrix = read_csv(&policy, "data.csv", &options).unwrap();
    assert_eq!(matrix.rows(), 2);
    assert_eq!(matrix.cols(), 2);
    assert_eq!(matrix.get(0, 0), Some(&CellValue::Text("beta".to_string())));
    assert_eq!(matrix.get(0, 1), Some(&CellValue::Number(2.0)));
    assert_eq!(
        matrix.get(1, 0),
        Some(&CellValue::Text("gamma".to_string()))
    );
    assert_eq!(matrix.get(1, 1), Some(&CellValue::Number(3.0)));

    let empty = read_csv(&policy, "data.csv", &Default::default()).unwrap();
    assert_eq!(empty.rows(), 4);
    assert_eq!(empty.cols(), 3);
    assert_eq!(empty.get(1, 2), Some(&CellValue::Empty));
    assert_eq!(empty.get(3, 2), Some(&CellValue::Text(String::new())));

    let as_zero = read_csv(
        &policy,
        "data.csv",
        &mathcrab_io::CsvReadOptions::default().with_empty_cell(mathcrab_io::EmptyCellMode::Zero),
    )
    .unwrap();
    assert_eq!(as_zero.get(1, 2), Some(&CellValue::Number(0.0)));

    let as_text = read_csv(
        &policy,
        "data.csv",
        &mathcrab_io::CsvReadOptions::default().with_empty_cell(mathcrab_io::EmptyCellMode::Text),
    )
    .unwrap();
    assert_eq!(as_text.get(1, 2), Some(&CellValue::Text(String::new())));

    let wide_range = read_csv(
        &policy,
        "data.csv",
        &mathcrab_io::CsvReadOptions::default().with_col_range(2..=4),
    )
    .unwrap();
    assert_eq!(wide_range.cols(), 3);
    assert_eq!(
        wide_range.get(0, 0),
        Some(&CellValue::Text("extra".to_string()))
    );
    assert_eq!(wide_range.get(0, 1), Some(&CellValue::Empty));
}

#[test]
#[allow(clippy::reversed_empty_ranges)]
fn csv_rejects_malformed_and_invalid_options() {
    let (dir, policy) = temp_policy("csv-bad");
    fs::write(dir.path().join("unterminated.csv"), "a,\"broken\n").unwrap();
    let error = read_csv(&policy, "unterminated.csv", &Default::default()).unwrap_err();
    assert!(matches!(error, IoError::Parse { .. }), "{error}");

    fs::write(dir.path().join("trailing.csv"), "\"a\"x,b\n").unwrap();
    let error = read_csv(&policy, "trailing.csv", &Default::default()).unwrap_err();
    assert!(matches!(error, IoError::Parse { .. }), "{error}");

    fs::write(dir.path().join("ok.csv"), "1,2\n").unwrap();
    let reversed_rows = read_csv(
        &policy,
        "ok.csv",
        &mathcrab_io::CsvReadOptions::default().with_row_range(2..=1),
    )
    .unwrap_err();
    assert!(matches!(reversed_rows, IoError::InvalidRange(_)));

    let reversed_cols = read_csv(
        &policy,
        "ok.csv",
        &mathcrab_io::CsvReadOptions::default().with_col_range(3..=1),
    )
    .unwrap_err();
    assert!(matches!(reversed_cols, IoError::InvalidRange(_)));

    let bad_delimiter = read_csv(
        &policy,
        "ok.csv",
        &mathcrab_io::CsvReadOptions::default().with_delimiter('\n'),
    )
    .unwrap_err();
    assert!(matches!(bad_delimiter, IoError::InvalidData(_)));

    let non_finite = Matrix::from_rows(vec![vec![CellValue::Number(f64::NAN)]]).unwrap();
    let error = write_csv(&policy, "nan.csv", &non_finite, &Default::default()).unwrap_err();
    assert!(matches!(error, IoError::InvalidData(_)), "{error}");

    fs::write(dir.path().join("latin1.csv"), [0xff, 0xfe]).unwrap();
    let error = read_csv(&policy, "latin1.csv", &Default::default()).unwrap_err();
    assert!(matches!(error, IoError::InvalidData(_)), "{error}");
}

#[test]
fn prn_format_precision_append_and_errors() {
    let (dir, policy) = temp_policy("prn");
    let first = Matrix::from_numeric_rows(&[vec![1.0, 2.5], vec![-3.0, 0.125]]).unwrap();
    let options = PrnWriteOptions::default()
        .with_precision(3)
        .with_column_width(8);
    write_prn(&policy, "matrix.prn", &first, &options).unwrap();
    let raw = fs::read_to_string(dir.path().join("matrix.prn")).unwrap();
    assert_eq!(raw, "   1.000    2.500\n  -3.000    0.125\n");

    let loaded = read_prn(&policy, "matrix.prn").unwrap();
    assert_eq!(loaded, first);

    let second = Matrix::from_numeric_rows(&[vec![4.0, 5.0]]).unwrap();
    append_prn(&policy, "matrix.prn", &second, &options).unwrap();
    let appended = read_prn(&policy, "matrix.prn").unwrap();
    assert_eq!(appended.rows(), 3);
    assert_eq!(appended.get(2, 1), Some(&CellValue::Number(5.0)));

    // Appending to a file without a trailing newline still works.
    fs::write(dir.path().join("nonl.prn"), "1 2").unwrap();
    append_prn(&policy, "nonl.prn", &second, &options).unwrap();
    let text = fs::read_to_string(dir.path().join("nonl.prn")).unwrap();
    assert!(text.starts_with("1 2\n"));
    assert_eq!(read_prn(&policy, "nonl.prn").unwrap().rows(), 2);

    // Append creates a missing file.
    append_prn(&policy, "created.prn", &second, &options).unwrap();
    assert_eq!(read_prn(&policy, "created.prn").unwrap(), second);

    let mismatch = Matrix::from_numeric_rows(&[vec![1.0, 2.0, 3.0]]).unwrap();
    let error = append_prn(&policy, "matrix.prn", &mismatch, &options).unwrap_err();
    assert!(matches!(error, IoError::InvalidData(_)), "{error}");

    let non_numeric = Matrix::from_rows(vec![vec![CellValue::Text("x".to_string())]]).unwrap();
    let error = write_prn(&policy, "bad.prn", &non_numeric, &options).unwrap_err();
    assert!(matches!(error, IoError::InvalidData(_)), "{error}");

    let bad_precision = PrnWriteOptions::default().with_precision(18);
    let error = write_prn(&policy, "bad.prn", &first, &bad_precision).unwrap_err();
    assert!(matches!(error, IoError::InvalidData(_)), "{error}");

    fs::write(dir.path().join("ragged.prn"), "1 2\n3\n").unwrap();
    let error = read_prn(&policy, "ragged.prn").unwrap_err();
    assert!(matches!(error, IoError::Parse { line: 2, .. }), "{error}");

    fs::write(dir.path().join("text.prn"), "1 abc\n").unwrap();
    let error = read_prn(&policy, "text.prn").unwrap_err();
    assert!(matches!(error, IoError::Parse { line: 1, .. }), "{error}");

    fs::write(dir.path().join("nan.prn"), "1 NaN\n").unwrap();
    let error = read_prn(&policy, "nan.prn").unwrap_err();
    assert!(matches!(error, IoError::Parse { line: 1, .. }), "{error}");

    fs::write(dir.path().join("blank.prn"), "\n \n").unwrap();
    assert!(read_prn(&policy, "blank.prn").unwrap().is_empty());
}

#[test]
fn matrix_helpers_and_limits() {
    let mut matrix = Matrix::new(2, 3).unwrap();
    matrix.set(0, 2, CellValue::Number(7.0)).unwrap();
    assert_eq!(matrix.rows(), 2);
    assert_eq!(matrix.cols(), 3);
    assert_eq!(matrix.len(), 6);
    assert_eq!(matrix.get(0, 2), Some(&CellValue::Number(7.0)));
    assert_eq!(matrix.get(2, 0), None);
    assert!(matrix.set(5, 5, CellValue::Empty).is_err());
    assert_eq!(matrix.row(1).unwrap().len(), 3);

    let text = CellValue::Text("x".to_string());
    assert_eq!(text.as_text(), Some("x"));
    assert_eq!(CellValue::Bool(true).as_bool(), Some(true));
    assert_eq!(CellValue::Number(2.0).as_number(), Some(2.0));
    assert!(CellValue::Empty.is_empty());
    assert_eq!(CellValue::from(1.5), CellValue::Number(1.5));
    assert_eq!(CellValue::from("a"), CellValue::Text("a".to_string()));

    assert!(Matrix::from_rows(vec![vec![CellValue::Empty], vec![]]).is_err());
    assert!(Matrix::new(usize::MAX, 2).is_err());
    assert!(Matrix::new(5000, 5000).is_err());

    let numeric = Matrix::from_numeric_rows(&[vec![1.0, 2.0]]).unwrap();
    assert_eq!(numeric.to_numeric_rows().unwrap(), vec![vec![1.0, 2.0]]);
    assert!(Matrix::from_numeric_rows(&[vec![f64::INFINITY]]).is_err());
    let mixed = Matrix::from_rows(vec![vec![CellValue::Number(1.0), CellValue::Empty]]).unwrap();
    assert!(mixed.to_numeric_rows().is_err());
}

#[test]
fn image_gray_and_rgb_roundtrip_bmp_and_png() {
    let (dir, policy) = temp_policy("images");
    let gray_matrix = Matrix::from_numeric_rows(&[vec![0.0, 255.0], vec![64.0, 128.0]]).unwrap();
    let gray = GrayImage::from_matrix(&gray_matrix).unwrap();
    assert_eq!(gray.to_matrix().unwrap(), gray_matrix);
    assert_eq!(gray.width, 2);
    assert_eq!(gray.height, 2);
    assert_eq!(gray.pixels, vec![0, 255, 64, 128]);

    write_bmp(&policy, "gray.bmp", &gray).unwrap();
    let reread = mathcrab_io::read_image(&policy, "gray.bmp").unwrap();
    assert_eq!(reread, gray);

    let raw = gray_matrix.to_numeric_rows().unwrap();
    let red = Matrix::from_numeric_rows(&raw).unwrap();
    let green_raw: Vec<Vec<f64>> = raw
        .iter()
        .map(|row| row.iter().map(|v| 255.0 - v).collect())
        .collect();
    let green = Matrix::from_numeric_rows(&green_raw).unwrap();
    let blue_raw: Vec<Vec<f64>> = raw
        .iter()
        .map(|row| row.iter().map(|v| (v / 2.0).floor()).collect())
        .collect();
    let blue = Matrix::from_numeric_rows(&blue_raw).unwrap();
    let rgb = RgbMatrices::new(red.clone(), green.clone(), blue.clone()).unwrap();

    write_rgb(&policy, "color.png", &rgb).unwrap();
    let loaded = mathcrab_io::read_rgb(&policy, "color.png").unwrap();
    assert_eq!(loaded, rgb);

    write_rgb(&policy, "color.bmp", &rgb).unwrap();
    let loaded_bmp = mathcrab_io::read_rgb(&policy, "color.bmp").unwrap();
    assert_eq!(loaded_bmp, rgb);

    // Deterministic encoders: writing twice yields identical bytes.
    write_rgb(&policy, "color2.png", &rgb).unwrap();
    assert_eq!(
        fs::read(dir.path().join("color.png")).unwrap(),
        fs::read(dir.path().join("color2.png")).unwrap()
    );
    write_bmp(&policy, "gray2.bmp", &gray).unwrap();
    assert_eq!(
        fs::read(dir.path().join("gray.bmp")).unwrap(),
        fs::read(dir.path().join("gray2.bmp")).unwrap()
    );
}

#[test]
fn image_rejects_bad_data_formats_and_dimensions() {
    let (dir, policy) = temp_policy("image-bad");
    fs::write(dir.path().join("junk.png"), b"not an image").unwrap();
    let error = mathcrab_io::read_image(&policy, "junk.png").unwrap_err();
    assert!(matches!(error, IoError::InvalidData(_)), "{error}");

    // JPEG magic bytes are detected but codec is not enabled.
    fs::write(
        dir.path().join("photo.jpg"),
        [0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10],
    )
    .unwrap();
    let error = mathcrab_io::read_rgb(&policy, "photo.jpg").unwrap_err();
    assert!(matches!(error, IoError::UnsupportedFormat(_)), "{error}");

    let matrix = Matrix::from_rows(vec![vec![CellValue::Number(10.0)]]).unwrap();
    let rgb = RgbMatrices {
        red: matrix.clone(),
        green: matrix.clone(),
        blue: matrix,
    };
    let error = write_rgb(&policy, "out.gif", &rgb).unwrap_err();
    assert!(matches!(error, IoError::UnsupportedFormat(_)), "{error}");
    let error = write_rgb(&policy, "noext", &rgb).unwrap_err();
    assert!(matches!(error, IoError::UnsupportedFormat(_)), "{error}");

    let out_of_range = Matrix::from_rows(vec![vec![CellValue::Number(300.0)]]).unwrap();
    let error = GrayImage::from_matrix(&out_of_range).unwrap_err();
    assert!(matches!(error, IoError::InvalidData(_)), "{error}");

    let negative = Matrix::from_rows(vec![vec![CellValue::Number(-1.0)]]).unwrap();
    assert!(GrayImage::from_matrix(&negative).is_err());

    let wide = Matrix::new(1, 4097).unwrap();
    let error = GrayImage::from_matrix(&wide).unwrap_err();
    assert!(matches!(error, IoError::InvalidRange(_)), "{error}");

    // 1000 x 3000 exceeds the pixel cap even though each side and the matrix
    // cell count are in bounds.
    let tall = Matrix::new(1000, 3000).unwrap();
    let error = GrayImage::from_matrix(&tall).unwrap_err();
    assert!(matches!(error, IoError::InvalidRange(_)), "{error}");

    let mismatched = RgbMatrices::new(
        Matrix::new(1, 2).unwrap(),
        Matrix::new(2, 1).unwrap(),
        Matrix::new(1, 2).unwrap(),
    )
    .unwrap_err();
    assert!(matches!(mismatched, IoError::InvalidData(_)));

    assert!(GrayImage::new(0, 1, vec![]).is_err());
    assert!(GrayImage::new(2, 2, vec![0, 1, 2]).is_err());

    // Read-only image writes fail with ReadOnly.
    let read_only = policy.clone().with_read_only(true);
    let gray = GrayImage::new(1, 1, vec![0]).unwrap();
    let error = write_bmp(&read_only, "ro.bmp", &gray).unwrap_err();
    assert!(matches!(error, IoError::ReadOnly { .. }), "{error}");
}

#[test]
fn readers_skip_a_utf8_byte_order_mark() {
    let (dir, policy) = temp_policy("bom");
    let one = CellValue::Number(1.0);
    fs::write(dir.path().join("a.csv"), "\u{feff}1,2\r\n3,4\r\n").unwrap();
    fs::write(dir.path().join("a.prn"), "\u{feff}1 2\r\n3 4\r\n").unwrap();
    fs::write(dir.path().join("a.txt"), "\u{feff}hi").unwrap();

    let csv = read_csv(&policy, "a.csv", &Default::default()).unwrap();
    assert_eq!(csv.get(0, 0), Some(&one));
    assert_eq!(read_prn(&policy, "a.prn").unwrap().get(0, 0), Some(&one));
    assert_eq!(read_text(&policy, "a.txt").unwrap(), "hi");
}
