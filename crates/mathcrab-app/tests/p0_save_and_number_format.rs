//! Regression tests for the P0 save and P1 number-format audit fixes.

use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind, evaluate_worksheet};
use mathcrab_core::{BinOp, Expr, Statement};
use mathcrab_document::{
    NumberStyle, Position, RegionKind, ResultFormat, ResultFormatOverride, Worksheet,
};
use mathcrab_parser::parse_statement;

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|error| panic!("failed to parse `{source}`: {error}"))
}

fn outcome_text(regions: &[mathcrab_app::domain::RegionDisplay], id: u64) -> String {
    let region = regions
        .iter()
        .find(|region| region.id == id)
        .expect("region display");
    match &region.kind {
        RegionDisplayKind::Math {
            outcome: Some(EvalOutcome::Value(text)),
            ..
        } => text.clone(),
        other => panic!("expected value outcome for region {id}, got {other:?}"),
    }
}

fn fraction_of(numerator: f64, denominator: f64) -> Expr {
    Expr::Binary {
        op: BinOp::Div,
        lhs: Box::new(Expr::Number(numerator)),
        rhs: Box::new(Expr::Number(denominator)),
    }
}

#[test]
fn default_general_format_uses_prime_decimal_places_and_exponential_threshold() {
    let mut ws = Worksheet::new("number format");
    let force = ws.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(parse("735.75 N")),
    );
    let energy = ws.add(
        Position { x: 0.0, y: 40.0 },
        RegionKind::Math(parse("2207 J")),
    );
    let third = ws.add(Position { x: 0.0, y: 80.0 }, RegionKind::Math(parse("1/3")));
    let regions = evaluate_worksheet(&ws);
    assert_eq!(outcome_text(&regions, force), "735.75 N");
    assert_eq!(outcome_text(&regions, energy), "(2.207 · 10³) J");
    assert_eq!(outcome_text(&regions, third), "0.333");
}

#[test]
fn matrix_cells_use_worksheet_and_region_result_format() {
    let matrix = Expr::Matrix {
        rows: 2,
        cols: 2,
        data: vec![
            fraction_of(1.0, 3.0),
            Expr::Number(2207.0),
            Expr::Number(735.75),
            fraction_of(2.0, 3.0),
        ],
    };
    let mut ws = Worksheet::new("matrix format");
    let id = ws.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(matrix.clone())),
    );
    assert_eq!(ws.result_format, ResultFormat::for_new_worksheets());
    let regions = evaluate_worksheet(&ws);
    assert_eq!(
        outcome_text(&regions, id),
        "[0.333, 2.207 · 10³; 735.75, 0.667]"
    );
    let RegionDisplayKind::Math {
        result_matrix: Some(grid),
        ..
    } = &regions[0].kind
    else {
        panic!("expected formatted matrix result");
    };
    assert_eq!(grid.cells, vec!["0.333", "2.207 · 10³", "735.75", "0.667"]);

    // Per-region precision override applies to every matrix cell.
    ws.region_mut(id).unwrap().result_format = Some(ResultFormatOverride {
        precision: Some(1),
        number_style: Some(NumberStyle::Decimal),
        ..ResultFormatOverride::default()
    });
    let regions = evaluate_worksheet(&ws);
    let RegionDisplayKind::Math {
        result_matrix: Some(grid),
        ..
    } = &regions[0].kind
    else {
        panic!("expected formatted matrix result");
    };
    assert_eq!(grid.cells, vec!["0.3", "2207", "735.8", "0.7"]);
}

#[test]
fn matrix_fraction_cells_convert_exact_values() {
    let matrix = Expr::Matrix {
        rows: 2,
        cols: 2,
        data: vec![
            fraction_of(-2.0, 3.0),
            fraction_of(-4.0, 3.0),
            fraction_of(1.0, 6.0),
            fraction_of(5.0, 4.0),
        ],
    };
    let mut ws = Worksheet::new("matrix fractions");
    let id = ws.add(
        Position::default(),
        RegionKind::Math(Statement::Evaluate(matrix)),
    );
    ws.region_mut(id).unwrap().result_format = Some(ResultFormatOverride {
        number_style: Some(NumberStyle::Fraction),
        ..ResultFormatOverride::default()
    });
    let regions = evaluate_worksheet(&ws);
    let RegionDisplayKind::Math {
        result_matrix: Some(grid),
        ..
    } = &regions[0].kind
    else {
        panic!("expected formatted matrix result");
    };
    assert_eq!(grid.cells, vec!["-2/3", "-4/3", "1/6", "5/4"]);
    assert_eq!(outcome_text(&regions, id), "[-2/3, -4/3; 1/6, 5/4]");

    ws.region_mut(id).unwrap().result_format = Some(ResultFormatOverride {
        number_style: Some(NumberStyle::Fraction),
        use_mixed_numbers: Some(true),
        ..ResultFormatOverride::default()
    });
    let regions = evaluate_worksheet(&ws);
    let RegionDisplayKind::Math {
        result_matrix: Some(grid),
        ..
    } = &regions[0].kind
    else {
        panic!("expected formatted matrix result");
    };
    assert_eq!(grid.cells, vec!["-2/3", "-1 1/3", "1/6", "1 1/4"]);
}
