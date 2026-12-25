//! Headless `egui_kittest` checks for M3 stale/error/result rendering and
//! incremental updates through the live M2 editor path.

use std::path::PathBuf;

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::editor::Selection;
use mathcrab_app::recalc::RegionState;
use mathcrab_app::startup::StartupOptions;

fn sample_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.mcrab")
}

fn build_harness(app: MathcrabApp) -> Harness<'static, MathcrabApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 850.0))
        .with_pixels_per_point(2.0)
        .with_max_steps(12)
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut MathcrabApp| {
                app.show(ui);
            },
            app,
        );
    harness.run();
    harness
}

fn edit_region(harness: &mut Harness<'static, MathcrabApp>, label: &str, source: &str) {
    harness.get_by_label_contains(label).click();
    harness.run();
    // Clicking math edits it; Escape keeps it selected for keyboard entry.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Text(source.into()));
    harness.run();
}

fn region_state(harness: &Harness<'static, MathcrabApp>, id: u64) -> RegionState {
    harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == id)
        .expect("region exists")
        .eval_state()
}

#[test]
fn definition_edit_updates_dependents_and_keeps_unrelated_cache() {
    let app = MathcrabApp::with_preferences_path(
        StartupOptions {
            open: Some(sample_path()),
        },
        None,
    );
    assert!(app.status_error().is_none());
    let mut harness = build_harness(app);
    assert_eq!(harness.state().evaluator().evaluation_count(2), 1);

    // Region 0 is `F := 4`, region 1 is `F/2`, region 2 is `sqrt(16)`.
    edit_region(&mut harness, "Math region 0:", "F := 8");
    assert_eq!(
        harness.state().editor().active_selection(),
        Some(Selection::caret(6))
    );
    let label = harness
        .get_by_label_contains("Math region 1:")
        .accesskit_node()
        .label()
        .unwrap()
        .to_string();
    assert!(label.contains("F/2"), "label: {label}");
    assert!(label.contains("= 4"), "dependent result updates: {label}");
    assert!(!label.contains("stale"));
    assert_eq!(region_state(&harness, 0), RegionState::Ok);
    assert_eq!(region_state(&harness, 1), RegionState::Ok);
    assert_eq!(region_state(&harness, 2), RegionState::Ok);
    let RegionDisplayKind::Math { outcome, .. } = &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == 1)
        .unwrap()
        .kind
    else {
        panic!("expected math region");
    };
    assert_eq!(outcome, &Some(EvalOutcome::Value("4".into())));

    // Incremental engine only re-evaluated region 0 and its dependent 1.
    assert_eq!(harness.state().evaluator().evaluation_count(0), 2);
    assert_eq!(harness.state().evaluator().evaluation_count(1), 2);
    assert_eq!(
        harness.state().evaluator().evaluation_count(2),
        1,
        "unrelated sqrt region cache remains"
    );
    assert!(harness.state().document().dirty);
}

#[test]
fn parse_invalid_upstream_marks_dependent_stale_and_errors_attach_to_regions() {
    let app = MathcrabApp::with_preferences_path(
        StartupOptions {
            open: Some(sample_path()),
        },
        None,
    );
    let mut harness = build_harness(app);

    // Break the upstream definition with a genuinely invalid token: the last
    // valid AST is retained; the definition and its F-dependent region both
    // receive stale markers. (An unfinished placeholder such as `F := ▯` is a
    // valid incomplete structural expression and is covered separately.)
    edit_region(&mut harness, "Math region 0:", "F := @");
    assert_eq!(region_state(&harness, 0), RegionState::Stale);
    assert_eq!(region_state(&harness, 1), RegionState::Stale);
    assert_eq!(region_state(&harness, 2), RegionState::Ok);
    let upstream_label = harness
        .get_by_label_contains("Math region 0:")
        .accesskit_node()
        .label()
        .unwrap()
        .to_string();
    assert!(upstream_label.contains("parse error"), "{upstream_label}");
    assert!(upstream_label.contains("stale"), "{upstream_label}");
    let dependent_label = harness
        .get_by_label_contains("Math region 1:")
        .accesskit_node()
        .label()
        .unwrap()
        .to_string();
    assert!(dependent_label.contains("stale: 2"), "{dependent_label}");
    let dependent_value = harness
        .get_by_label_contains("Math region 1:")
        .accesskit_node()
        .value()
        .unwrap()
        .to_string();
    assert!(dependent_value.contains("stale: 2"), "{dependent_value}");
    let RegionDisplayKind::Math { outcome, .. } = &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == 1)
        .unwrap()
        .kind
    else {
        panic!("expected math region");
    };
    assert_eq!(
        outcome,
        &Some(EvalOutcome::Stale {
            text: "2".into(),
            was_error: false,
        })
    );

    // Complete the source: dependent recalculates stale -> fresh.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness.event(egui::Event::Text("F := 6".into()));
    harness.run();
    assert_eq!(region_state(&harness, 0), RegionState::Ok);
    assert_eq!(region_state(&harness, 1), RegionState::Ok);
    let label = harness
        .get_by_label_contains("Math region 1:")
        .accesskit_node()
        .label()
        .unwrap()
        .to_string();
    assert!(label.contains("= 3"), "{label}");
    assert!(!label.contains("stale"), "{label}");

    // Evaluation error attaches to the edited region only and renders text.
    harness.key_press(egui::Key::Escape);
    harness.run();
    edit_region(&mut harness, "Math region 1:", "F / 0 =");
    assert_eq!(region_state(&harness, 0), RegionState::Ok);
    assert_eq!(region_state(&harness, 1), RegionState::Error);
    assert_eq!(region_state(&harness, 2), RegionState::Ok);
    let error_label = harness
        .get_by_label_contains("Math region 1:")
        .accesskit_node()
        .label()
        .unwrap()
        .to_string();
    assert!(error_label.contains("error"), "{error_label}");
    assert!(error_label.contains("division by zero"), "{error_label}");
    let RegionDisplayKind::Math { outcome, .. } = &harness
        .state()
        .sheet()
        .regions
        .iter()
        .find(|region| region.id == 1)
        .unwrap()
        .kind
    else {
        panic!("expected math region");
    };
    assert!(outcome.as_ref().is_some_and(EvalOutcome::is_error));
}
