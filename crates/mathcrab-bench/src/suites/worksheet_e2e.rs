//! Whole showcase worksheets.

use mathcrab_app::domain::{evaluate_worksheet_with_engine, region_specs, worksheet_displays};
use mathcrab_app::export::{PageSelection, export_worksheet_pdf};
use mathcrab_app::page_setup::{DEFAULT_MARGIN_PT, Margins};
use mathcrab_app::recalc::{IncrementalEngine, RegionSpec};
use mathcrab_app::session::EditorSession;
use mathcrab_core::Statement;
use mathcrab_document::{RegionKind, Worksheet};

use super::{SHOWCASES, parse, showcase, text};
use crate::runner::{Benchmark, timed};

/// Fresh engine that evaluated `specs`; fails when any region has an error.
pub(super) fn evaluated_engine(
    worksheet: &Worksheet,
    specs: &[RegionSpec],
) -> Result<IncrementalEngine, String> {
    let mut engine = IncrementalEngine::new();
    engine.set_calculation_settings(worksheet.calculation);
    engine.sync(specs);
    match specs
        .iter()
        .find(|spec| engine.state(spec.id).is_some_and(|state| state.is_error()))
    {
        Some(spec) => Err(format!("region {} ({}) failed", spec.id, spec.source)),
        None => Ok(engine),
    }
}

pub(super) fn benchmarks() -> Vec<Benchmark> {
    let mut benchmarks = Vec::new();
    for name in SHOWCASES {
        benchmarks.push(Benchmark::new(
            format!("worksheet_e2e/full_eval/{name}"),
            move || {
                let worksheet = showcase(name)?;
                let specs = region_specs(&worksheet, None);
                Ok(timed(move || evaluated_engine(&worksheet, &specs)))
            },
        ));
        // Evaluation, typesetting and plots: everything needed to paint.
        benchmarks.push(Benchmark::new(
            format!("worksheet_e2e/full_display/{name}"),
            move || {
                let worksheet = showcase(name)?;
                let margins = Margins::uniform(DEFAULT_MARGIN_PT);
                Ok(timed(move || {
                    Ok::<_, String>(worksheet_displays(&worksheet, margins))
                }))
            },
        ));
        benchmarks.push(Benchmark::new(
            format!("worksheet_e2e/incremental_eval/{name}"),
            move || {
                let sheets = edit_variants(name)?;
                let variants = [0, 1].map(|index| region_specs(&sheets[index], None));
                let mut engine = evaluated_engine(&sheets[1], &variants[1])?;
                let mut turn = 0;
                Ok(timed(move || {
                    let report = engine.sync(&variants[turn]);
                    turn ^= 1;
                    // The input itself plus at least one dependent.
                    if report.evaluated.len() < 2 {
                        return Err("edit did not trigger a recalculation");
                    }
                    Ok(report)
                }))
            },
        ));
        // The desktop app's work per committed edit: recalculate, then rebuild
        // every region's typesetting and plots.
        benchmarks.push(Benchmark::new(
            format!("worksheet_e2e/incremental_display/{name}"),
            move || {
                let variants = edit_variants(name)?.map(|sheet| {
                    let editor = EditorSession::from_worksheet(&sheet);
                    (sheet, editor)
                });
                let mut engine = IncrementalEngine::new();
                let mut turn = 0;
                Ok(timed(move || {
                    let (worksheet, editor) = &variants[turn];
                    turn ^= 1;
                    Ok::<_, String>(evaluate_worksheet_with_engine(
                        worksheet,
                        editor,
                        &mut engine,
                    ))
                }))
            },
        ));
    }
    benchmarks.push(Benchmark::new(
        "worksheet_e2e/pdf_export/beam_deflection",
        || {
            let worksheet = showcase("beam_deflection")?;
            Ok(timed(move || {
                export_worksheet_pdf(&worksheet, PageSelection::AllPages).map_err(text)
            }))
        },
    ));
    benchmarks
}

/// The showcase with one upstream input edited, and the original.
fn edit_variants(name: &str) -> Result<[Worksheet; 2], String> {
    let original = showcase(name)?;
    let mut edited = original.clone();
    edit_upstream_input(name, &mut edited)?;
    let variants = [edited, original];
    for worksheet in &variants {
        evaluated_engine(worksheet, &region_specs(worksheet, None))?;
    }
    Ok(variants)
}

/// Change one input that later regions depend on.
fn edit_upstream_input(name: &str, worksheet: &mut Worksheet) -> Result<(), String> {
    let (variable, source) = match name {
        "beam_deflection" => ("L", "L := 6.5 * m"),
        "ode_damped_oscillator" => ("mass", "mass := 2.5 * kg"),
        "symbolic_algebra" => ("A", "A := [5, 1; 2, 3]"),
        _ => ("x_mm", ""),
    };
    let id = worksheet
        .regions()
        .iter()
        .find(|region| match &region.kind {
            RegionKind::Math(Statement::Define { name, .. }) => name == variable,
            RegionKind::Table(_) => source.is_empty(),
            _ => false,
        })
        .map(|region| region.id)
        .ok_or_else(|| format!("{name} has no input {variable}"))?;
    let region = worksheet.region_mut(id).ok_or("region vanished")?;
    match &mut region.kind {
        RegionKind::Math(statement) => *statement = parse(source)?,
        RegionKind::Table(table) => table.rows[0][0] = 0.6,
        _ => return Err("unexpected input region".into()),
    }
    Ok(())
}
