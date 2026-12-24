//! App evaluation and dependency integration for rich text inline embedded
//! math (WP-38 / issue #108).

use mathcrab_app::dependency::DependencyIndex;
use mathcrab_app::domain::{
    EvalOutcome, RegionDisplay, RegionDisplayKind, evaluate_worksheet,
    evaluate_worksheet_with_engine, region_specs,
};
use mathcrab_app::recalc::{IncrementalEngine, full_recompute};
use mathcrab_app::session::EditorSession;
use mathcrab_core::{FormatOptions, Statement};
use mathcrab_document::{
    Area, InlineNode, Paragraph, ParagraphStyle, Position, Region, RegionKind, RichTextDocument,
    Worksheet,
};
use mathcrab_parser::parse_statement;

fn parse(source: &str) -> Statement {
    parse_statement(source).unwrap_or_else(|error| panic!("parse `{source}`: {error}"))
}

fn rich_text_with_embedded(inlines: Vec<InlineNode>) -> RichTextDocument {
    RichTextDocument::new(vec![Paragraph::new(ParagraphStyle::default(), inlines)])
}

/// Upstream `x := 10`, rich text inline math evaluating `x * 2` and defining
/// `y := x + 5`, another inline evaluation `y * 3`, and a downstream `y + x`.
fn embedded_math_worksheet() -> (Worksheet, u64, u64) {
    let mut worksheet = Worksheet::new("embedded math app");
    let _upstream = worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Math(parse("x := 10")),
    );
    let document = RichTextDocument::new(vec![
        Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::plain_run("The doubled value is "),
                InlineNode::embedded_math(100, parse("x * 2")),
                InlineNode::plain_run("."),
            ],
        ),
        Paragraph::new(
            ParagraphStyle::default(),
            vec![
                InlineNode::embedded_math(101, parse("y := x + 5")),
                InlineNode::plain_run(" and "),
                InlineNode::embedded_math(102, parse("y * 3")),
            ],
        ),
    ]);
    let rich_id = worksheet.add(Position { x: 0.0, y: 10.0 }, RegionKind::RichText(document));
    let downstream = worksheet.add(
        Position { x: 0.0, y: 20.0 },
        RegionKind::Math(parse("y + x")),
    );
    (worksheet, rich_id, downstream)
}

fn math_outcome(displays: &[RegionDisplay], id: u64) -> Option<EvalOutcome> {
    displays
        .iter()
        .find(|display| display.id == id)
        .and_then(|display| match &display.kind {
            RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
            RegionDisplayKind::Text { .. }
            | RegionDisplayKind::RichText { .. }
            | RegionDisplayKind::Plot { .. } => None,
        })
}

#[test]
fn region_specs_include_embedded_math_in_paragraph_and_inline_order() {
    let (worksheet, rich_id, downstream_id) = embedded_math_worksheet();
    let specs = region_specs(&worksheet, None);
    let ids: Vec<u64> = specs.iter().map(|spec| spec.id).collect();
    assert_eq!(ids, vec![0, rich_id, 100, 101, 102, downstream_id]);

    let rich_spec = specs
        .iter()
        .find(|spec| spec.id == rich_id)
        .expect("rich text region spec");
    assert!(rich_spec.is_text);
    assert_eq!(rich_spec.statement, None);
    assert_eq!(rich_spec.source, "The doubled value is .\n and ");

    let embedded_100 = specs
        .iter()
        .find(|spec| spec.id == 100)
        .expect("embedded 100 spec");
    assert!(!embedded_100.is_text);
    assert_eq!(embedded_100.statement, Some(parse("x * 2")));
    assert_eq!(
        specs
            .iter()
            .find(|spec| spec.id == 101)
            .and_then(|spec| spec.statement.clone()),
        Some(parse("y := x + 5"))
    );
    assert_eq!(
        specs
            .iter()
            .find(|spec| spec.id == 102)
            .and_then(|spec| spec.statement.clone()),
        Some(parse("y * 3"))
    );
}

#[test]
fn evaluate_worksheet_evaluates_embedded_math_for_downstream_regions() {
    let (worksheet, _rich_id, downstream_id) = embedded_math_worksheet();
    let displays = evaluate_worksheet(&worksheet);
    assert_eq!(
        math_outcome(&displays, downstream_id),
        Some(EvalOutcome::Value("25".into()))
    );

    let specs = region_specs(&worksheet, None);
    let evaluations = full_recompute(&specs);
    let opts = FormatOptions::default();
    assert_eq!(
        evaluations[&100].outcome_signature(&opts),
        "ok|false|false|value:20"
    );
    assert_eq!(
        evaluations[&101].outcome_signature(&opts),
        "ok|false|false|value:15"
    );
    assert_eq!(
        evaluations[&102].outcome_signature(&opts),
        "ok|false|false|value:45"
    );
    assert_eq!(
        evaluations[&downstream_id].outcome_signature(&opts),
        "ok|false|false|value:25"
    );
}

#[test]
fn dependency_graph_and_incremental_recalc_track_embedded_math() {
    let (worksheet, _rich_id, downstream_id) = embedded_math_worksheet();
    let mut editor = EditorSession::from_worksheet(&worksheet);
    let mut engine = IncrementalEngine::new();
    let initial = evaluate_worksheet_with_engine(&worksheet, &editor, &mut engine);
    assert_eq!(
        math_outcome(&initial, downstream_id),
        Some(EvalOutcome::Value("25".into()))
    );

    let graph = engine.graph().clone();
    assert_eq!(graph.bindings.get("y"), Some(&101));
    assert!(
        graph
            .dependencies
            .get(&100)
            .is_some_and(|deps| deps.contains(&0))
    );
    assert!(
        graph
            .dependencies
            .get(&101)
            .is_some_and(|deps| deps.contains(&0))
    );
    assert!(
        graph
            .dependencies
            .get(&downstream_id)
            .is_some_and(|deps| deps.contains(&0) && deps.contains(&101))
    );
    assert!(
        graph
            .dependents
            .get(&101)
            .is_some_and(|deps| deps.contains(&downstream_id))
    );
    assert_eq!(
        DependencyIndex::build(&[
            (0, Some(parse("x := 10"))),
            (100, Some(parse("x * 2"))),
            (101, Some(parse("y := x + 5"))),
            (downstream_id, Some(parse("y + x"))),
        ])
        .plan(),
        vec![0, 100, 101, downstream_id]
    );

    let count_100 = engine.evaluation_count(100);
    let count_101 = engine.evaluation_count(101);
    let count_102 = engine.evaluation_count(102);

    assert!(editor.open_region(&worksheet, 0));
    assert!(editor.select_all());
    assert!(editor.insert_text("x := 20"));

    let updated = evaluate_worksheet_with_engine(&worksheet, &editor, &mut engine);
    assert_eq!(
        math_outcome(&updated, downstream_id),
        Some(EvalOutcome::Value("45".into()))
    );
    assert!(engine.evaluation_count(100) > count_100);
    assert!(engine.evaluation_count(101) > count_101);
    assert!(engine.evaluation_count(102) > count_102);
    let opts = FormatOptions::default();
    assert_eq!(
        engine.evaluation(100).unwrap().outcome_signature(&opts),
        "ok|false|false|value:40"
    );
    assert_eq!(
        engine.evaluation(101).unwrap().outcome_signature(&opts),
        "ok|false|false|value:25"
    );
    assert_eq!(
        engine.evaluation(102).unwrap().outcome_signature(&opts),
        "ok|false|false|value:75"
    );
    assert_eq!(
        engine
            .evaluation(downstream_id)
            .unwrap()
            .outcome_signature(&opts),
        "ok|false|false|value:45"
    );
}

#[test]
fn app_region_specs_and_evaluation_include_embedded_math_inside_collapsed_areas() {
    let mut worksheet = Worksheet::new("collapsed area app");
    let child_id = worksheet.allocate_region_id().unwrap();
    let child = Region {
        id: child_id,
        pos: Position { x: 0.0, y: 5.0 },
        kind: RegionKind::RichText(rich_text_with_embedded(vec![
            InlineNode::plain_run("inline "),
            InlineNode::embedded_math(50, parse("z := 4")),
        ])),
        disable_calc: false,
        show_border: false,
        optimize: false,
        display_unit: None,
        result_format: None,
        math_format: mathcrab_document::MathFormat::default(),
        tag: None,
    };
    worksheet.add(
        Position { x: 0.0, y: 0.0 },
        RegionKind::Area(Area {
            collapsed: true,
            show_border: false,
            height: 40.0,
            locked: false,
            protection_hash: None,
            children: vec![child],
        }),
    );
    let downstream_id = worksheet.add(
        Position { x: 0.0, y: 100.0 },
        RegionKind::Math(parse("z * 2")),
    );

    let specs = region_specs(&worksheet, None);
    let ids: Vec<u64> = specs.iter().map(|spec| spec.id).collect();
    assert_eq!(ids, vec![child_id, 50, downstream_id]);

    let displays = evaluate_worksheet(&worksheet);
    assert_eq!(
        math_outcome(&displays, downstream_id),
        Some(EvalOutcome::Value("8".into()))
    );
}
