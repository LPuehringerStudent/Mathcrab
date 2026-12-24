//! Definitions of array elements in the worksheet: `v[k] := k^2`.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::{EvalOutcome, RegionDisplayKind};
use mathcrab_app::startup::StartupOptions;
use mathcrab_app::struct_editor::{MathEditAction, StructEditor};
use mathcrab_document::{Position, RegionKind, Worksheet, to_mcrab_string};
use mathcrab_parser::parse_statement;

#[test]
fn elements_are_typed_like_in_a_formula() {
    for (text, source) in [
        ("v[k:k^2", "v[k] := k^2"),
        ("v[k:=k^2", "v[k] := k^2"),
        ("M[i,j:i+j", "M[i, j] := i + j"),
        ("v[2:7=", "v[2] := 7 ="),
    ] {
        let mut editor = StructEditor::new_empty();
        for ch in text.chars() {
            editor.apply(MathEditAction::InsertChar(ch));
        }
        assert_eq!(
            editor.to_statement(),
            parse_statement(source).ok(),
            "{text}"
        );
        let again = StructEditor::from_statement(&editor.to_statement().unwrap());
        assert_eq!(again.to_statement(), editor.to_statement(), "{text}");
        let again = StructEditor::from_source(&editor.to_canonical_source()).unwrap();
        assert_eq!(again.to_statement(), editor.to_statement(), "{text}");
        assert_eq!(editor.stmt().defined_name(), source.split('[').next());
        editor.apply(MathEditAction::Undo);
        assert_ne!(editor.to_statement(), parse_statement(source).ok());
    }
    // Only a name can be an array, and `≡` defines whole values.
    for text in ["sin(x)[k:2", "3[k:2"] {
        let mut editor = StructEditor::new_empty();
        for ch in text.chars() {
            editor.apply(MathEditAction::InsertChar(ch));
        }
        assert_eq!(editor.to_statement(), None, "{text}");
    }
}

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct Ui {
    harness: Harness<'static, MathcrabApp>,
    dir: PathBuf,
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Ui {
    fn open(lines: &[&str]) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("mathcrab-elements-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut worksheet = Worksheet::new("elements");
        for (index, line) in lines.iter().enumerate() {
            let y = 72.0 + 50.0 * index as f32;
            let statement = parse_statement(line).unwrap();
            worksheet.add(Position { x: 72.0, y }, RegionKind::Math(statement));
        }
        let path = dir.join("worksheet.mcrab");
        fs::write(&path, to_mcrab_string(&worksheet).unwrap()).unwrap();
        let app = MathcrabApp::with_paths(
            StartupOptions { open: Some(path) },
            Some(dir.join("preferences.conf")),
            Some(dir.join("recovery")),
        );
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 950.0))
            .with_step_dt(0.05)
            .with_max_steps(20)
            .allow_missing_glyphs()
            .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
        harness.run();
        Self { harness, dir }
    }

    fn outcomes(&self) -> Vec<Option<EvalOutcome>> {
        let regions = &self.harness.state().sheet().regions;
        regions
            .iter()
            .map(|region| match &region.kind {
                RegionDisplayKind::Math { outcome, .. } => outcome.clone(),
                other => panic!("no math: {other:?}"),
            })
            .collect()
    }
}

#[test]
fn the_worksheet_uses_the_elements() {
    let mut ui = Ui::open(&["k := 0..3", "x[0] := 16", "x[k + 1] := x[k] / 2", "x[4] ="]);
    let last = |ui: &Ui| format!("{:?}", ui.outcomes()[3]);
    assert!(last(&ui).contains("\"1\""), "{}", last(&ui));
    assert!(
        ui.harness.state().sheet().redefinitions.is_empty(),
        "more elements are no redefinition"
    );
    ui.harness.run();
}
