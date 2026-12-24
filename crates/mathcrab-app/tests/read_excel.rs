//! Ranges, empty cells and blank rows of `READEXCEL`.

use mathcrab_core::Environment;
use mathcrab_io::{CellValue, ExcelSheet, IoPolicy, Matrix, write_excel};

#[test]
fn ranges_empty_cells_and_blank_rows() {
    let dir = std::env::temp_dir().join(format!("mathcrab-read-excel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 1 _ / _ _ / 3 4
    let mut cells = Matrix::new(3, 2).unwrap();
    for (row, column, number) in [(0, 0, 1.0), (2, 0, 3.0), (2, 1, 4.0)] {
        cells.set(row, column, CellValue::Number(number)).unwrap();
    }
    let policy = IoPolicy::new(&dir);
    let sheets = [
        ExcelSheet::new("Wow!", cells),
        ExcelSheet::new("Sheet2", Matrix::new(1, 1).unwrap()),
    ];
    write_excel(&policy, "book.xlsx", &sheets).unwrap();
    let mut env = Environment::new();
    env.set_io_policy(Some(policy));
    let mut read = |arguments: &str| {
        let source = format!("READEXCEL(\"book.xlsx\"{arguments})");
        let statement = mathcrab_parser::parse_statement(&source).unwrap();
        env.exec(&statement)
            .map_or_else(|error| error.to_string(), |value| value.to_string())
    };
    let all = "[1, NaN; NaN, NaN; 3, 4]";
    for arguments in [
        "",
        ", \"'Wow!'\"",
        ", \"'Wow!'!\"",
        ", \"[1]\"",
        ", \"[1]A1:B3\"",
    ] {
        assert_eq!(read(arguments), all, "{arguments}");
    }
    assert_eq!(read(", \"[1]A3:B3\""), "[3, 4]");
    assert_eq!(read(", \"[1]\", 0"), "[1, 0; 0, 0; 3, 4]");
    assert_eq!(read(", \"[1]\", 0, \"skip\""), "[1, 0; 3, 4]");
    assert_eq!(read(", \"[1]\", 0, \"stop\""), "[1, 0]");
    assert_eq!(read(", \"[1]\", 0, \"read\""), read(", \"[1]\", 0"));
    assert!(read(", \"[1]\", 0, \"no\"").contains("blank rows"));
    assert!(read(", \"[3]\"").contains("[3]"));
    let _ = std::fs::remove_dir_all(dir);
}
