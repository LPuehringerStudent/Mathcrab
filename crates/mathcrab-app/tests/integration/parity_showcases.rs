//! WP-44 showcase worksheet acceptance: canonical `.mcrab` round-trip,
//! full worksheet evaluation (including plot rendering and document regions),
//! key numerical results, and PDF + HTML + RTF export for every showcase.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use mathcrab_app::document_regions::DocumentRegionKind;
use mathcrab_app::domain::region_specs;
use mathcrab_app::domain::{
    RegionDisplayKind, default_format_options, evaluate_worksheet, worksheet_displays,
};
use mathcrab_app::export::{PageSelection, export_worksheet_pdf_to_path};
use mathcrab_app::page_setup::{DEFAULT_MARGIN_PT, Margins};
use mathcrab_app::recalc::{RegionEvaluation, full_recompute_with_settings};
use mathcrab_core::{Expr, Statement, Value, format_value};
use mathcrab_document::{
    ExportContext, RegionKind, Worksheet, from_mcrab_str, to_mcrab_string,
    worksheet_to_html_with_context, worksheet_to_rtf_with_context,
};
use mathcrab_plot::PlotKind;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mathcrab-parity-showcases-{}-{label}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn showcase_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("worksheets")
        .join(name)
}

fn load_showcase(name: &str) -> (PathBuf, Worksheet, String) {
    let path = showcase_path(name);
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let worksheet = from_mcrab_str(&text).unwrap_or_else(|e| panic!("parse {name}: {e}"));
    (path, worksheet, text)
}

fn find_math_region_id(worksheet: &Worksheet, predicate: impl Fn(&Statement) -> bool) -> u64 {
    fn visit(
        regions: &[mathcrab_document::Region],
        predicate: &impl Fn(&Statement) -> bool,
    ) -> Option<u64> {
        for region in regions {
            match &region.kind {
                RegionKind::Math(statement) if predicate(statement) => return Some(region.id),
                RegionKind::Area(area) => {
                    if let Some(id) = visit(&area.children, predicate) {
                        return Some(id);
                    }
                }
                RegionKind::SolveBlock(block) => {
                    for child in &block.children {
                        if let RegionKind::Math(statement) = &child.region.kind
                            && predicate(statement)
                        {
                            return Some(child.region.id);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }
    visit(worksheet.regions(), &predicate).expect("math region matching predicate")
}

fn define_id(worksheet: &Worksheet, name: &str) -> u64 {
    find_math_region_id(worksheet, |statement| {
        matches!(
            statement,
            Statement::Define { name: n, .. }
                | Statement::GlobalDefine { name: n, .. }
                | Statement::DefineFunction { name: n, .. }
                if n == name
        )
    })
}

fn evaluate_region_value(
    _worksheet: &Worksheet,
    region_id: u64,
    evaluations: &BTreeMap<u64, RegionEvaluation>,
) -> Value {
    evaluations
        .get(&region_id)
        .and_then(|evaluation| evaluation.result.clone())
        .unwrap_or_else(|| panic!("missing evaluation for region {region_id}"))
        .unwrap_or_else(|error| panic!("region {region_id} failed: {error}"))
}

fn real_number(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.re(),
        Value::Quantity(quantity) => match quantity.value {
            mathcrab_core::Number::Real(value) => value,
            other => panic!("expected real quantity, got {other:?}"),
        },
        other => panic!("expected real scalar, got {other:?}"),
    }
}

fn close(actual: f64, expected: f64, tolerance: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
        "{label}: actual={actual:.12e}, expected={expected:.12e}, tol={tolerance:e}"
    );
}

fn assert_clean_evaluation(worksheet: &Worksheet) {
    let displays = worksheet_displays(worksheet, Margins::uniform(DEFAULT_MARGIN_PT));
    for display in &displays.regions {
        match &display.kind {
            RegionDisplayKind::Math {
                source,
                outcome,
                parse_error,
                eval_state,
                ..
            } => {
                assert!(
                    parse_error.is_none(),
                    "parse error in math region {source:?}: {parse_error:?}"
                );
                assert!(
                    !eval_state.is_error(),
                    "eval state error in math region {source:?}"
                );
                if let Some(outcome) = outcome {
                    assert!(
                        !outcome.is_error(),
                        "evaluation error in math region {source:?}: {}",
                        outcome.text()
                    );
                    assert!(
                        !outcome.is_pending() && !outcome.is_stale(),
                        "unresolved math outcome in {source:?}: {outcome:?}"
                    );
                }
            }
            RegionDisplayKind::RichText {
                document, outcomes, ..
            } => {
                for embedded in document.embedded_math() {
                    if let Some(outcome) = outcomes.get(&embedded.id).and_then(|o| o.as_ref()) {
                        assert!(
                            !outcome.is_error(),
                            "embedded math error in rich text: {}",
                            outcome.text()
                        );
                    }
                }
            }
            RegionDisplayKind::Plot { plot, render } => {
                assert!(
                    render.is_ok(),
                    "plot error in {:?}: {:?}",
                    plot.plot.title,
                    render.error
                );
                let evaluated = render.evaluated.as_ref().expect("evaluated plot");
                assert!(!evaluated.traces.is_empty() || evaluated.kind == PlotKind::Contour);
            }
            RegionDisplayKind::Text { .. } => {}
        }
    }
    for region in &displays.document_regions {
        match &region.kind {
            DocumentRegionKind::Area { has_errors, .. } => {
                assert!(!has_errors, "area {} has errors", region.id);
            }
            DocumentRegionKind::Control { control, error } => {
                assert!(error.is_none(), "control {control:?} error: {error:?}");
            }
            DocumentRegionKind::SolveBlock {
                result: Some(result),
                ..
            } => {
                assert!(
                    result.is_ok(),
                    "solve block {} error: {result:?}",
                    region.id
                );
            }
            _ => {}
        }
    }
}

#[test]
fn showcase_worksheets_roundtrip_evaluate_and_export_cleanly() {
    let dir = temp_dir("exports");
    for name in [
        "beam_deflection.mcrab",
        "ode_damped_oscillator.mcrab",
        "symbolic_algebra.mcrab",
        "statistics_fit.mcrab",
    ] {
        let (source_path, worksheet, original) = load_showcase(name);
        let canonical = to_mcrab_string(&worksheet).unwrap();
        assert_eq!(
            canonical, original,
            "{name}: canonical .mcrab bytes are stable"
        );
        let reparsed = from_mcrab_str(&original).unwrap();
        assert_eq!(reparsed, worksheet, "{name}: model round-trip");
        assert!(!worksheet.header_footer.header.is_empty(), "{name}: header");
        assert!(!worksheet.header_footer.footer.is_empty(), "{name}: footer");

        assert_clean_evaluation(&worksheet);

        // PDF export to a real file.
        let pdf_path = dir.join(format!("{name}.pdf"));
        let report =
            export_worksheet_pdf_to_path(&pdf_path, &worksheet, PageSelection::AllPages).unwrap();
        assert_eq!(
            report.page_count,
            worksheet.pages.len(),
            "{name}: PDF pages"
        );
        let pdf = fs::read(&pdf_path).unwrap();
        assert_eq!(pdf.len(), report.bytes, "{name}: PDF size");
        assert!(pdf.starts_with(b"%PDF-"), "{name}: PDF header");
        assert!(
            String::from_utf8_lossy(&pdf).trim_end().ends_with("%%EOF"),
            "{name}: PDF trailer"
        );
        assert!(pdf.len() > 5_000, "{name}: PDF too small: {}", pdf.len());

        // HTML export (self-contained with MathML/SVG).
        let context = ExportContext::for_path(&worksheet, Some(&source_path));
        let html = worksheet_to_html_with_context(&worksheet, &context);
        assert_eq!(html, worksheet_to_html_with_context(&worksheet, &context));
        assert!(html.starts_with("<!DOCTYPE html>"), "{name}: HTML doctype");
        assert!(html.trim_end().ends_with("</html>"), "{name}: HTML close");
        let escaped_title = worksheet.title.replace('&', "&amp;");
        assert!(html.contains(&escaped_title), "{name}: HTML title");
        let html_path = dir.join(format!("{name}.html"));
        fs::write(&html_path, html.as_bytes()).unwrap();
        assert!(
            fs::metadata(&html_path).unwrap().len() > 2_000,
            "{name}: HTML file"
        );

        // RTF export.
        let rtf = worksheet_to_rtf_with_context(&worksheet, &context);
        assert_eq!(rtf, worksheet_to_rtf_with_context(&worksheet, &context));
        assert!(rtf.starts_with("{\\rtf1"), "{name}: RTF header");
        assert!(rtf.trim_end().ends_with('}'), "{name}: RTF close");
        assert!(
            rtf.contains("Mathcrab") || rtf.contains("Mathcad"),
            "{name}: RTF content"
        );
        let rtf_path = dir.join(format!("{name}.rtf"));
        fs::write(&rtf_path, rtf.as_bytes()).unwrap();
        assert!(
            fs::metadata(&rtf_path).unwrap().len() > 1_000,
            "{name}: RTF file"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn beam_deflection_showcase_has_units_calculus_plots_and_rich_text() {
    let (_, worksheet, _) = load_showcase("beam_deflection.mcrab");
    let evaluations =
        full_recompute_with_settings(&region_specs(&worksheet, None), worksheet.calculation);
    let opts = default_format_options(&worksheet);

    let delta_mm = evaluations
        .get(&define_id(&worksheet, "delta_mm"))
        .and_then(|e| e.result.clone())
        .unwrap()
        .unwrap();
    let delta_text = format_value(&delta_mm, &opts);
    assert!(delta_text.ends_with("mm"), "{delta_text}");
    let delta_value: f64 = delta_text
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    close(delta_value, 22.689, 1e-3, "beam delta_mm");

    let sigma_max = evaluations
        .get(&define_id(&worksheet, "sigma_max"))
        .and_then(|e| e.result.clone())
        .unwrap()
        .unwrap();
    let sigma_text = format_value(&sigma_max, &opts);
    assert!(sigma_text.ends_with("MPa"), "{sigma_text}");
    let sigma_value: f64 = sigma_text
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    close(sigma_value, 254.118, 1e-3, "beam sigma_max");

    close(
        real_number(&evaluate_region_value(
            &worksheet,
            define_id(&worksheet, "delta_diff"),
            &evaluations,
        )),
        0.0,
        1e-9,
        "beam analytical deflection residual",
    );
    close(
        real_number(&evaluate_region_value(
            &worksheet,
            define_id(&worksheet, "V_res"),
            &evaluations,
        )),
        0.0,
        1e-9,
        "beam dM/dx = V residual",
    );
    close(
        real_number(&evaluate_region_value(
            &worksheet,
            define_id(&worksheet, "I_residual"),
            &evaluations,
        )),
        0.0,
        1e-9,
        "beam integral residual",
    );
    assert!(
        real_number(&evaluate_region_value(
            &worksheet,
            define_id(&worksheet, "theta_quarter"),
            &evaluations,
        ))
        .abs()
            > 0.0
    );

    let displays = evaluate_worksheet(&worksheet);
    let plots: Vec<_> = displays
        .iter()
        .filter_map(|display| match &display.kind {
            RegionDisplayKind::Plot { render, .. } => Some(render),
            _ => None,
        })
        .collect();
    assert_eq!(
        plots.len(),
        3,
        "beam should have shear, moment and deflection plots"
    );
    for render in &plots {
        assert!(render.is_ok(), "plot error: {:?}", render.error);
    }
    assert!(
        displays.iter().any(|display| matches!(
            &display.kind,
            RegionDisplayKind::RichText { document, .. }
                if document.embedded_math().count() >= 5
        )),
        "beam should have live inline embedded math in rich text"
    );
    assert!(
        worksheet
            .header_footer
            .header
            .iter()
            .any(|item| item.content
                == mathcrab_document::HeaderFooterContent::Field(
                    mathcrab_document::HeaderFooterField::PageNumber
                )),
        "header page field"
    );
    assert!(
        worksheet
            .header_footer
            .footer
            .iter()
            .any(|item| item.content
                == mathcrab_document::HeaderFooterContent::Field(
                    mathcrab_document::HeaderFooterField::FileName
                )),
        "footer filename field"
    );
    // Explicit SI unit strings used in the showcase.
    let serialized = to_mcrab_string(&worksheet).unwrap();
    for unit in ["kN", "GPa", "cm"] {
        assert!(serialized.contains(unit), "missing unit {unit}");
    }
    assert!(serialized.contains("integral"));
    assert!(serialized.contains("derivative"));
}

#[test]
fn ode_damped_oscillator_showcase_has_solvers_controls_plots_and_area() {
    let (_, worksheet, _) = load_showcase("ode_damped_oscillator.mcrab");
    let evaluations =
        full_recompute_with_settings(&region_specs(&worksheet, None), worksheet.calculation);

    let sol_rk = evaluate_region_value(&worksheet, define_id(&worksheet, "sol_rk"), &evaluations);
    let Value::Matrix(sol_rk_matrix) = sol_rk else {
        panic!("sol_rk should be a matrix");
    };
    assert_eq!((sol_rk_matrix.rows, sol_rk_matrix.cols), (41, 3));
    let sol_adapt =
        evaluate_region_value(&worksheet, define_id(&worksheet, "sol_adapt"), &evaluations);
    match sol_adapt {
        Value::Matrix(matrix) => assert_eq!((matrix.rows, matrix.cols), (41, 3)),
        other => panic!("sol_adapt should be a matrix, got {other:?}"),
    }
    assert!(matches!(
        evaluate_region_value(&worksheet, define_id(&worksheet, "ode_sol"), &evaluations),
        Value::Function(_)
    ));
    let opts = default_format_options(&worksheet);
    let rk_adapt_diff = evaluate_region_value(
        &worksheet,
        define_id(&worksheet, "rk_adapt_diff"),
        &evaluations,
    );
    let rk_adapt_text = format_value(&rk_adapt_diff, &opts);
    assert!(rk_adapt_text.ends_with("mm"), "{rk_adapt_text}");
    assert!(
        real_number(&rk_adapt_diff).abs() < 1e-6,
        "RK4 vs Rkadapt difference too large"
    );
    let ode_ana_diff = evaluate_region_value(
        &worksheet,
        define_id(&worksheet, "ode_ana_diff"),
        &evaluations,
    );
    let ode_ana_text = format_value(&ode_ana_diff, &opts);
    assert!(ode_ana_text.ends_with("mm"), "{ode_ana_text}");
    assert!(
        real_number(&ode_ana_diff).abs() < 1e-6,
        "Odesolve vs analytical difference too large"
    );
    for helper in [
        "decay",
        "osc",
        "disp_ana",
        "vel_ana",
        "phase_r",
        "phase_theta",
    ] {
        define_id(&worksheet, helper);
    }

    let controls: Vec<_> = worksheet
        .regions()
        .iter()
        .filter_map(|region| match &region.kind {
            RegionKind::Control(control) => Some(control),
            _ => None,
        })
        .collect();
    assert_eq!(controls.len(), 2, "two slider controls expected");
    assert!(controls.iter().any(|control| control.variable == "zeta"));
    assert!(controls.iter().any(|control| control.variable == "f_n"));
    assert!(matches!(
        controls[0].kind,
        mathcrab_document::ControlKind::Slider { .. }
    ));

    let area = worksheet
        .regions()
        .iter()
        .find_map(|region| match &region.kind {
            RegionKind::Area(area) => Some(area),
            _ => None,
        })
        .expect("collapsible derivation area");
    assert!(area.children.len() >= 6);
    assert!(!area.collapsed);
    for name in ["omega_n", "k", "c_damp", "omega_d", "y0", "D"] {
        assert!(
            area.children.iter().any(|child| matches!(
                &child.kind,
                RegionKind::Math(Statement::Define { name: defined, .. })
                    if defined == name
            ) || matches!(
                &child.kind,
                RegionKind::Math(Statement::DefineFunction { name: defined, .. })
                    if defined == name
            )),
            "collapsible derivation area should define {name}"
        );
    }

    let displays = evaluate_worksheet(&worksheet);
    let mut plot_kinds = Vec::new();
    for display in &displays {
        if let RegionDisplayKind::Plot { plot, render } = &display.kind {
            assert!(render.is_ok(), "ODE plot error: {:?}", render.error);
            plot_kinds.push(plot.kind());
        }
    }
    plot_kinds.sort_by_key(|kind| format!("{kind:?}"));
    assert!(plot_kinds.contains(&PlotKind::Xy));
    assert!(plot_kinds.contains(&PlotKind::Polar));
}

#[test]
fn symbolic_algebra_showcase_uses_supported_keywords_and_matrix_eigenanalysis() {
    let (_, worksheet, _) = load_showcase("symbolic_algebra.mcrab");
    let mut keywords = std::collections::BTreeSet::new();
    for region in worksheet.regions() {
        if let RegionKind::Math(Statement::SymbolicEval {
            keywords: stack, ..
        }) = &region.kind
            && let Some(first) = stack.first()
        {
            keywords.insert(first.name.clone());
        }
    }
    for required in [
        "simplify",
        "expand",
        "factor",
        "collect",
        "substitute",
        "parfrac",
        "float",
        "explicit",
        "assume",
        "combine",
        "solve",
        "series",
        "limit",
        "rewrite",
        "rectangular",
        "confrac",
        "laplace",
        "invlaplace",
        "fourier",
        "ztrans",
        "invztrans",
    ] {
        assert!(
            keywords.contains(required),
            "missing symbolic keyword {required}: {keywords:?}"
        );
    }
    let operators = worksheet
        .regions()
        .iter()
        .filter(|region| {
            matches!(
                &region.kind,
                RegionKind::Math(Statement::SymbolicEval {
                    expr: Expr::Derivative { .. }
                        | Expr::PartialDerivative { .. }
                        | Expr::Integral { .. }
                        | Expr::Limit { .. },
                    ..
                })
            )
        })
        .count();
    assert!(operators >= 6, "calculus operators with →: {operators}");

    // The calculus and solving pages are laid out without overlapping results.
    let mut displays = worksheet_displays(&worksheet, Margins::uniform(DEFAULT_MARGIN_PT)).regions;
    displays.retain(|display| display.page >= 1);
    assert!(displays.len() > 40);
    let mut collisions = Vec::new();
    for (index, first) in displays.iter().enumerate() {
        assert!(
            first.pos.x + first.bounds.width <= worksheet.pages[first.page].width,
            "{} runs off the page",
            first.accessible_label()
        );
        for second in &displays[index + 1..] {
            let apart = first.page != second.page
                || first.pos.x + first.bounds.width <= second.pos.x
                || second.pos.x + second.bounds.width <= first.pos.x
                || first.pos.y + first.bounds.height <= second.pos.y
                || second.pos.y + second.bounds.height <= first.pos.y;
            if !apart {
                collisions.push(format!(
                    "{} (bottom {}) and {} (top {})",
                    first.accessible_label(),
                    first.pos.y + first.bounds.height,
                    second.accessible_label(),
                    second.pos.y
                ));
            }
        }
    }
    assert!(collisions.is_empty(), "{collisions:#?}");
    let explicit_args = worksheet
        .regions()
        .iter()
        .find_map(|region| match &region.kind {
            RegionKind::Math(Statement::SymbolicEval { keywords, .. }) => keywords
                .iter()
                .find(|keyword| keyword.name == "explicit")
                .map(|keyword| keyword.arguments.clone()),
            _ => None,
        })
        .expect("explicit keyword");
    assert!(
        matches!(explicit_args.as_slice(), [Expr::Ident(name)] if name == "a"),
        "explicit should name the worksheet variable a, got {explicit_args:?}"
    );
    let layout = worksheet_displays(&worksheet, Margins::uniform(DEFAULT_MARGIN_PT)).layout;
    let parfrac = layout.placement(7).expect("parfrac placement");
    let float = layout.placement(8).expect("float placement");
    let clearance = float.pos.y - (parfrac.pos.y + parfrac.bounds.height);
    assert!(
        clearance >= 16.0,
        "pi -> float, 6 should breathe below parfrac, clearance={clearance}"
    );

    let evaluations =
        full_recompute_with_settings(&region_specs(&worksheet, None), worksheet.calculation);
    let lambda = evaluate_region_value(&worksheet, define_id(&worksheet, "lambda"), &evaluations);
    let Value::Vector(items) = lambda else {
        panic!("lambda should be a vector");
    };
    assert_eq!(items.len(), 2);
    close(real_number(&items[0]), 5.0, 1e-9, "eigenvalue 1");
    close(real_number(&items[1]), 2.0, 1e-9, "eigenvalue 2");
    close(
        real_number(&evaluate_region_value(
            &worksheet,
            define_id(&worksheet, "det_A"),
            &evaluations,
        )),
        10.0,
        1e-12,
        "det(A)",
    );
    close(
        real_number(&evaluate_region_value(
            &worksheet,
            define_id(&worksheet, "lambda_prod"),
            &evaluations,
        )),
        10.0,
        1e-12,
        "eigenvalue product = det",
    );
    close(
        real_number(&evaluate_region_value(
            &worksheet,
            define_id(&worksheet, "lambda_sum"),
            &evaluations,
        )),
        7.0,
        1e-12,
        "eigenvalue sum = trace",
    );
    let inv = evaluate_region_value(&worksheet, define_id(&worksheet, "inv_A"), &evaluations);
    assert!(matches!(inv, Value::Matrix(_)));
    let v = evaluate_region_value(&worksheet, define_id(&worksheet, "V"), &evaluations);
    assert!(matches!(v, Value::Matrix(_)));

    assert_clean_evaluation(&worksheet);
}

#[test]
fn statistics_fit_showcase_has_table_distributions_fits_plots() {
    let (_, worksheet, _) = load_showcase("statistics_fit.mcrab");
    let evaluations =
        full_recompute_with_settings(&region_specs(&worksheet, None), worksheet.calculation);
    let opts = default_format_options(&worksheet);

    let table_region = worksheet
        .regions()
        .iter()
        .find_map(|region| match &region.kind {
            RegionKind::Table(table) => Some(table),
            _ => None,
        })
        .expect("input table");
    assert_eq!(table_region.columns.len(), 2);
    assert_eq!(table_region.columns[0].name, "x_mm");
    assert_eq!(table_region.columns[1].name, "y_kN");
    assert_eq!(table_region.rows.len(), 10);

    let check = |name: &str, expected: f64| {
        let value = evaluate_region_value(&worksheet, define_id(&worksheet, name), &evaluations);
        let text = format_value(&value, &opts);
        let parsed: f64 = text
            .parse()
            .unwrap_or_else(|_| panic!("{name} text {text:?}"));
        close(parsed, expected, 1e-4, name);
    };
    check("n_pts", 10.0);
    check("mean_x", 2.75);
    check("mean_y", 7.01);
    check("s_x", 1.513825);
    check("s_y", 3.125327);
    check("corr_xy", 0.968160);
    check("p_2s", 0.954500);
    check("z_95", 1.959964);
    check("pdf_peak", 0.398942);
    check("slope_fit", 1.998788);
    check("intercept_fit", 1.513333);
    check("lin_at_2_5", 7.3);
    check("quad_at_2_5", 7.322424);
    check("spline_at_2_5", 7.3);

    assert!(matches!(
        evaluate_region_value(&worksheet, define_id(&worksheet, "fit_lin"), &evaluations),
        Value::Vector(_)
    ));
    assert!(matches!(
        evaluate_region_value(&worksheet, define_id(&worksheet, "hist_data"), &evaluations),
        Value::Matrix(_)
    ));

    let displays = evaluate_worksheet(&worksheet);
    let plot_count = displays
        .iter()
        .filter(|display| matches!(display.kind, RegionDisplayKind::Plot { .. }))
        .count();
    assert_eq!(
        plot_count, 3,
        "normal PDF, scatter/curve fit and histogram plots"
    );
    for display in &displays {
        if let RegionDisplayKind::Plot { render, .. } = &display.kind {
            assert!(render.is_ok(), "statistics plot error: {:?}", render.error);
        }
    }
    assert!(
        worksheet.regions().iter().any(|region| matches!(
            &region.kind,
            RegionKind::Area(area) if !area.collapsed && area.children.len() == 3
        )),
        "baseline vector area expected"
    );

    // Both 10-row vectors sit side-by-side with comfortable margins inside the
    // collapsible area instead of stacking and overflowing its bottom border.
    let layout = worksheet_displays(&worksheet, Margins::uniform(DEFAULT_MARGIN_PT)).layout;
    let area = layout.areas.values().next().expect("baseline vector area");
    let x_place = layout.placement(4).expect("x_mm placement");
    let y_place = layout.placement(5).expect("y_kN placement");
    assert_eq!(x_place.parent, Some(area.id));
    assert_eq!(y_place.parent, Some(area.id));
    assert!(
        (x_place.pos.y - y_place.pos.y).abs() < 0.01,
        "vectors should share a baseline row: {} vs {}",
        x_place.pos.y,
        y_place.pos.y
    );
    assert!(
        y_place.pos.x >= x_place.pos.x + x_place.bounds.width + 8.0,
        "y_kN should sit to the right of x_mm: x_mm right={}, y_kN left={}",
        x_place.pos.x + x_place.bounds.width,
        y_place.pos.x
    );
    let area_right = area.pos.x + area.width;
    let area_bottom = area.pos.y + area.height;
    for (label, placement) in [("x_mm", x_place), ("y_kN", y_place)] {
        assert!(
            placement.pos.x >= area.pos.x
                && placement.pos.x + placement.bounds.width <= area_right - 8.0,
            "{label} should fit horizontally inside the area"
        );
        assert!(
            placement.pos.y + placement.bounds.height <= area_bottom - 8.0,
            "{label} should leave bottom margin inside the area: bottom={}, area bottom={}",
            placement.pos.y + placement.bounds.height,
            area_bottom
        );
    }
}
