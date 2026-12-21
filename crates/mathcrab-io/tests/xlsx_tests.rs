mod common;

use std::fs;
use std::io::{Cursor, Write};

use common::TempDir;
use mathcrab_io::{
    A1Range, CellValue, ExcelSheet, IoError, IoPolicy, Matrix, list_excel_sheets, read_excel,
    write_excel,
};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn temp_policy(label: &str) -> (TempDir, IoPolicy) {
    let dir = TempDir::new(label);
    let policy = IoPolicy::new(dir.path());
    (dir, policy)
}

fn sample_sheets() -> Vec<ExcelSheet> {
    let sheet1 = Matrix::from_rows(vec![
        vec![
            CellValue::Number(1.0),
            CellValue::Text("alpha".to_string()),
            CellValue::Bool(true),
        ],
        vec![
            CellValue::Text("a & b < c > \"q\" 's'".to_string()),
            CellValue::Empty,
            CellValue::Number(-2.5),
        ],
        vec![
            CellValue::Number(0.125),
            CellValue::Text("  padded  ".to_string()),
            CellValue::Bool(false),
        ],
    ])
    .unwrap();
    let sheet2 = Matrix::from_numeric_rows(&[vec![10.0, 20.0], vec![30.0, 40.0]]).unwrap();
    let sheet3 = Matrix::new(0, 0).unwrap();
    vec![
        ExcelSheet::new("Sheet1", sheet1),
        ExcelSheet::new("Data Sheet", sheet2),
        ExcelSheet::new("Empty", sheet3),
    ]
}

#[test]
fn xlsx_multi_sheet_roundtrip_and_selection() {
    let (dir, policy) = temp_policy("xlsx");
    let sheets = sample_sheets();
    write_excel(&policy, "book.xlsx", &sheets).unwrap();

    assert_eq!(
        list_excel_sheets(&policy, "book.xlsx").unwrap(),
        vec!["Sheet1", "Data Sheet", "Empty"]
    );

    let loaded = read_excel(&policy, "book.xlsx", "Sheet1").unwrap();
    assert_eq!(loaded, sheets[0].data);
    assert_eq!(
        read_excel(&policy, "book.xlsx", "sheet1").unwrap(),
        sheets[0].data
    );
    assert_eq!(
        read_excel(&policy, "book.xlsx", "Data Sheet").unwrap(),
        sheets[1].data
    );
    assert_eq!(
        read_excel(&policy, "book.xlsx", "'Data Sheet'!A1:B2").unwrap(),
        sheets[1].data
    );
    let empty = read_excel(&policy, "book.xlsx", "Empty").unwrap();
    assert!(empty.is_empty());

    // A1 sub-range returns exact shape with omitted cells as Empty.
    let range = read_excel(&policy, "book.xlsx", "Data Sheet!B2:B3").unwrap();
    assert_eq!(
        range,
        Matrix::from_rows(vec![vec![CellValue::Number(40.0)], vec![CellValue::Empty],]).unwrap()
    );
    let range = read_excel(&policy, "book.xlsx", "Sheet1!A2:C3").unwrap();
    assert_eq!(
        range,
        Matrix::from_rows(vec![
            vec![
                CellValue::Text("a & b < c > \"q\" 's'".to_string()),
                CellValue::Empty,
                CellValue::Number(-2.5),
            ],
            vec![
                CellValue::Number(0.125),
                CellValue::Text("  padded  ".to_string()),
                CellValue::Bool(false),
            ],
        ])
        .unwrap()
    );

    // Range larger than used cells is padded with Empty.
    let padded = read_excel(&policy, "book.xlsx", "Data Sheet!A1:C3").unwrap();
    assert_eq!(padded.rows(), 3);
    assert_eq!(padded.cols(), 3);
    assert_eq!(padded.get(2, 2), Some(&CellValue::Empty));

    // Deterministic output for identical input.
    write_excel(&policy, "book2.xlsx", &sheets).unwrap();
    assert_eq!(
        fs::read(dir.path().join("book.xlsx")).unwrap(),
        fs::read(dir.path().join("book2.xlsx")).unwrap()
    );
}

#[test]
fn xlsx_single_quoted_sheet_names_roundtrip() {
    let (dir, policy) = temp_policy("xlsx-quotes");
    let matrix = Matrix::from_rows(vec![vec![CellValue::Number(7.0)]]).unwrap();
    let sheets = vec![ExcelSheet::new("O'Brien Data", matrix.clone())];
    write_excel(&policy, "quote.xlsx", &sheets).unwrap();
    let loaded = read_excel(&policy, "quote.xlsx", "'O''Brien Data'!A1:A1").unwrap();
    assert_eq!(loaded, matrix);

    // Ensure the zip opens and contains the expected workbook path.
    let bytes = fs::read(dir.path().join("quote.xlsx")).unwrap();
    let archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let names: Vec<String> = archive
        .file_names()
        .map(|n| n.unwrap().to_string())
        .collect();
    for expected in [
        "[Content_Types].xml",
        "_rels/.rels",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "xl/worksheets/sheet1.xml",
    ] {
        assert!(
            names.iter().any(|name| name == expected),
            "missing {expected}: {names:?}"
        );
    }
}

#[test]
fn xlsx_errors_are_typed_and_fail_closed() {
    let (dir, policy) = temp_policy("xlsx-errors");
    let sheets = sample_sheets();
    write_excel(&policy, "book.xlsx", &sheets).unwrap();

    assert!(matches!(
        read_excel(&policy, "book.xlsx", "NoSuchSheet").unwrap_err(),
        IoError::SheetNotFound(_)
    ));
    assert!(matches!(
        read_excel(&policy, "book.xlsx", "Sheet1!D1:A1").unwrap_err(),
        IoError::InvalidRange(_)
    ));
    assert!(matches!(
        read_excel(&policy, "book.xlsx", "Sheet1!A0").unwrap_err(),
        IoError::InvalidRange(_)
    ));
    assert!(matches!(
        read_excel(&policy, "book.xlsx", "Sheet1!XFE1").unwrap_err(),
        IoError::InvalidRange(_)
    ));
    assert!(matches!(
        read_excel(&policy, "book.xlsx", "").unwrap_err(),
        IoError::InvalidRange(_)
    ));

    // Write-side validation.
    assert!(matches!(
        write_excel(&policy, "empty.xlsx", &[]).unwrap_err(),
        IoError::InvalidData(_)
    ));
    let one = Matrix::from_rows(vec![vec![CellValue::Number(1.0)]]).unwrap();
    assert!(matches!(
        write_excel(
            &policy,
            "dup.xlsx",
            &[
                ExcelSheet::new("Same", one.clone()),
                ExcelSheet::new("same", one.clone()),
            ]
        )
        .unwrap_err(),
        IoError::InvalidData(_)
    ));
    for bad_name in [
        "",
        "bad/name",
        "bad:name",
        "this-name-is-way-too-long-for-excel",
        "'quoted",
    ] {
        let error = write_excel(
            &policy,
            "bad.xlsx",
            &[ExcelSheet::new(bad_name, one.clone())],
        )
        .unwrap_err();
        assert!(
            matches!(error, IoError::InvalidData(_)),
            "{bad_name}: {error}"
        );
    }
    let nan = Matrix::from_rows(vec![vec![CellValue::Number(f64::NAN)]]).unwrap();
    assert!(matches!(
        write_excel(&policy, "nan.xlsx", &[ExcelSheet::new("S", nan)]).unwrap_err(),
        IoError::InvalidData(_)
    ));
    let control =
        Matrix::from_rows(vec![vec![CellValue::Text("bad\u{0001}char".to_string())]]).unwrap();
    assert!(matches!(
        write_excel(&policy, "ctrl.xlsx", &[ExcelSheet::new("S", control)]).unwrap_err(),
        IoError::InvalidData(_)
    ));

    // Malformed files.
    fs::write(dir.path().join("garbage.xlsx"), b"not a zip").unwrap();
    assert!(matches!(
        read_excel(&policy, "garbage.xlsx", "Sheet1").unwrap_err(),
        IoError::InvalidData(_)
    ));
    assert!(matches!(
        list_excel_sheets(&policy, "garbage.xlsx").unwrap_err(),
        IoError::InvalidData(_)
    ));

    // Valid zip without workbook.
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("dummy.txt", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"x").unwrap();
    fs::write(
        dir.path().join("noworkbook.xlsx"),
        zip.finish().unwrap().into_inner(),
    )
    .unwrap();
    assert!(matches!(
        read_excel(&policy, "noworkbook.xlsx", "Sheet1").unwrap_err(),
        IoError::InvalidData(_)
    ));

    // Read-only and size cap.
    let read_only = policy.clone().with_read_only(true);
    assert!(matches!(
        write_excel(&read_only, "ro.xlsx", &sheets).unwrap_err(),
        IoError::ReadOnly { .. }
    ));
    let tiny = policy.clone().with_max_file_bytes(10);
    assert!(matches!(
        read_excel(&tiny, "book.xlsx", "Sheet1").unwrap_err(),
        IoError::FileTooLarge { .. }
    ));
    assert!(matches!(
        write_excel(&tiny, "tiny.xlsx", &sheets).unwrap_err(),
        IoError::FileTooLarge { .. }
    ));
}

#[test]
fn xlsx_reads_shared_strings_formulas_and_sparse_cells() {
    let (dir, policy) = temp_policy("xlsx-shared");
    let shared = r#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="2" uniqueCount="2">
<si><t>hello</t></si>
<si><r><t>rich </t></r><r><t>text</t></r></si>
</sst>"#;
    let workbook = r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#;
    let sheet = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
<row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1"><v>3.5</v></c></row>
<row r="3"><c r="B3" t="s"><v>1</v></c><c r="C3" t="str"><v>=SUM(C1,1)</v></c></row>
<row r="4"><c r="A4" t="inlineStr"><is><t>inline</t></is></c><c r="B4" t="b"><v>1</v></c></row>
</sheetData></worksheet>"#;

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    for (name, body) in [
        ("xl/workbook.xml", workbook),
        ("xl/_rels/workbook.xml.rels", rels),
        ("xl/sharedStrings.xml", shared),
        ("xl/worksheets/sheet1.xml", sheet),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    fs::write(
        dir.path().join("shared.xlsx"),
        zip.finish().unwrap().into_inner(),
    )
    .unwrap();

    let matrix = read_excel(&policy, "shared.xlsx", "S").unwrap();
    assert_eq!(matrix.rows(), 4);
    assert_eq!(matrix.cols(), 3);
    assert_eq!(
        matrix.get(0, 0),
        Some(&CellValue::Text("hello".to_string()))
    );
    assert_eq!(matrix.get(0, 1), Some(&CellValue::Empty));
    assert_eq!(matrix.get(0, 2), Some(&CellValue::Number(3.5)));
    assert_eq!(matrix.get(1, 0), Some(&CellValue::Empty));
    assert_eq!(matrix.get(2, 0), Some(&CellValue::Empty));
    assert_eq!(
        matrix.get(2, 1),
        Some(&CellValue::Text("rich text".to_string()))
    );
    assert_eq!(
        matrix.get(2, 2),
        Some(&CellValue::Text("=SUM(C1,1)".to_string()))
    );
    assert_eq!(
        matrix.get(3, 0),
        Some(&CellValue::Text("inline".to_string()))
    );
    assert_eq!(matrix.get(3, 1), Some(&CellValue::Bool(true)));

    let sub = read_excel(&policy, "shared.xlsx", "S!B3:C4").unwrap();
    assert_eq!(
        sub,
        Matrix::from_rows(vec![
            vec![
                CellValue::Text("rich text".to_string()),
                CellValue::Text("=SUM(C1,1)".to_string()),
            ],
            vec![CellValue::Bool(true), CellValue::Empty],
        ])
        .unwrap()
    );

    // Invalid shared string index fails closed.
    let mut bad_zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in [
        ("xl/workbook.xml", workbook),
        ("xl/_rels/workbook.xml.rels", rels),
        ("xl/sharedStrings.xml", shared),
        (
            "xl/worksheets/sheet1.xml",
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="s"><v>99</v></c></row></sheetData></worksheet>"#,
        ),
    ] {
        bad_zip
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        bad_zip.write_all(body.as_bytes()).unwrap();
    }
    fs::write(
        dir.path().join("badidx.xlsx"),
        bad_zip.finish().unwrap().into_inner(),
    )
    .unwrap();
    assert!(matches!(
        read_excel(&policy, "badidx.xlsx", "S").unwrap_err(),
        IoError::InvalidData(_)
    ));
}

#[test]
fn a1_range_parsing() {
    let range = A1Range::parse("$A$1:D20").unwrap();
    assert_eq!(
        (
            range.start_row,
            range.start_col,
            range.end_row,
            range.end_col
        ),
        (1, 1, 20, 4)
    );
    assert_eq!(range.rows(), 20);
    assert_eq!(range.cols(), 4);
    assert_eq!(range.cell_count(), 80);

    let single = A1Range::parse("c3").unwrap();
    assert_eq!(
        (
            single.start_row,
            single.start_col,
            single.end_row,
            single.end_col
        ),
        (3, 3, 3, 3)
    );
    assert_eq!(single.cell_count(), 1);

    let max = A1Range::parse("XFD1048576").unwrap();
    assert_eq!((max.start_row, max.start_col), (1_048_576, 16_384));

    for bad in [
        "", "A0", "A", "1", "A1:B2:C3", "D1:A1", "XFE1", "A1048577", "A1:", "A1: B2 C",
    ] {
        assert!(
            matches!(A1Range::parse(bad), Err(IoError::InvalidRange(_))),
            "{bad}"
        );
    }

    let huge = A1Range::parse("A1:XFD1048576").unwrap();
    assert!(huge.cell_count() > mathcrab_io::MAX_EXCEL_RANGE_CELLS as u64);
}
