//! Destructuring definitions in the app's structural editor and dependency graph.

use mathcrab_app::dependency::DependencyIndex;
use mathcrab_app::struct_editor::StructEditor;
use mathcrab_core::{Expr, Statement};
use mathcrab_parser::parse_statement;

#[test]
fn struct_editor_round_trips_destructuring_definitions_and_programs() {
    for source in [
        "[a; b] := [1; 2]",
        "[a, b] := [1, 2]",
        "[a; b] ≡ [1; 2]",
        "[x[i+1]; y[i+1]] := [i; i^2]",
        "{ [a; b] <- [1; 2]; a + b }",
        "{ [a; b] ← [b; a]; [a; b] }",
    ] {
        let statement = parse_statement(source).unwrap_or_else(|error| panic!("{source}: {error}"));
        let editor = StructEditor::from_statement(&statement);
        let round_trip = editor.to_statement().expect("complete statement");
        assert!(
            matches!(
                round_trip,
                Statement::DefineDestructure { .. }
                    | Statement::GlobalDefineDestructure { .. }
                    | Statement::Evaluate(Expr::Program(_))
            ),
            "{source}: {round_trip:?}"
        );
        let again = StructEditor::from_statement(&round_trip);
        assert_eq!(again.to_statement(), Some(round_trip.clone()), "{source}");
        let from_source = StructEditor::from_source(source).unwrap();
        assert_eq!(from_source.to_statement(), Some(round_trip), "{source}");
    }
}

#[test]
fn dependency_graph_registers_every_destructured_target() {
    let statements: Vec<(u64, Option<Statement>)> =
        ["x := 1", "y := 2", "[a; b] := [x; y]", "a + b"]
            .into_iter()
            .enumerate()
            .map(|(index, source)| {
                (
                    index as u64,
                    Some(
                        parse_statement(source).unwrap_or_else(|error| panic!("{source}: {error}")),
                    ),
                )
            })
            .collect();
    let index = DependencyIndex::build(&statements);
    let defined: Vec<&str> = index
        .statements
        .get(&2)
        .unwrap()
        .defines
        .iter()
        .map(|define| define.name.as_str())
        .collect();
    assert_eq!(defined, vec!["a", "b"]);
    assert_eq!(index.bindings.get("a"), Some(&2));
    assert_eq!(index.bindings.get("b"), Some(&2));
    assert!(index.unresolved.is_empty(), "{:?}", index.unresolved);
    assert!(index.redefinitions.is_empty());
    assert!(index.cycles.is_empty());
}
