//! Math typesetting and plot generation.

use mathcrab_core::Environment;
use mathcrab_plot::{
    AxisSpec, ContourSpec, Plot, Plot3DSpec, PlotLayoutOptions, PlotLimits, SamplingConfig,
    TraceSpec, evaluate_plot_with_env, layout_plot,
};
use mathcrab_render::{LayoutStyle, layout_statement};

use super::parser::CORPUS;
use super::{parse, text};
use crate::runner::{Benchmark, timed};

const STATEMENTS: &[(&str, &str)] = &[
    (
        "calculus",
        "∫(∫(x^2 * exp(-y / (1 + x)), x, 0, y), y, 0, 1) + sum(sqrt(k) / k!, k, 1, 20) + lim(sin(x) / x, x, 0)",
    ),
    (
        "matrix",
        "[a / b, sqrt(x^2 + 1), 0; sin(θ), 1 / (1 + 1 / x), y^2; 4, x_1, exp(-t / τ)]^T * [1; 2; 3]",
    ),
    (
        "program",
        "f(n) := { s <- 0; for k in 1..n { if mod(k, 2) == 0 { s <- s + k^2 / 2 } else { s <- s - sqrt(k) } }; s }",
    ),
    (
        "symbolic",
        "(x + y + 1)^3 / (x^2 - 1) → expand → simplify → collect(x) → factor",
    ),
];

pub(super) fn benchmarks() -> Vec<Benchmark> {
    let mut benchmarks: Vec<_> = STATEMENTS
        .iter()
        .map(|(name, source)| typeset(name, std::slice::from_ref(source)))
        .collect();
    benchmarks.push(typeset("corpus", CORPUS));

    benchmarks.push(plot("xy_2000pt", || {
        let mut plot = Plot::xy().with_x_axis(AxisSpec::new().with_range(-10.0, 10.0));
        plot.add_trace(TraceSpec::function("sin(x) * exp(-x^2 / 20)"));
        plot
    }));
    benchmarks.push(plot("polar_2000pt", || {
        let mut plot = Plot::polar();
        plot.add_trace(TraceSpec::polar("1 + cos(3 * θ)"));
        plot
    }));
    benchmarks.push(plot("contour_64x64", || {
        let mut plot = square(Plot::contour());
        plot.add_trace(TraceSpec::data("sin(x) * cos(y)"));
        plot.contour = Some(ContourSpec {
            grid_resolution: 64,
            ..ContourSpec::default()
        });
        plot
    }));
    benchmarks.push(plot("surface_40x40", || {
        let mut plot = square(Plot::plot3d());
        plot.add_trace(TraceSpec::data("sin(sqrt(x^2 + y^2))"));
        plot.plot3d = Some(Plot3DSpec {
            grid_resolution: 40,
            ..Plot3DSpec::default()
        });
        plot
    }));
    benchmarks
}

fn square(plot: Plot) -> Plot {
    plot.with_x_axis(AxisSpec::new().with_range(-6.0, 6.0))
        .with_y_axis(AxisSpec::new().with_range(-6.0, 6.0))
}

fn typeset(name: &str, sources: &'static [&'static str]) -> Benchmark {
    Benchmark::new(format!("render_plot/typeset/{name}"), move || {
        let statements = sources
            .iter()
            .map(|source| parse(source))
            .collect::<Result<Vec<_>, _>>()?;
        let style = LayoutStyle::default();
        Ok(timed(move || {
            Ok::<_, String>(
                statements
                    .iter()
                    .map(|statement| layout_statement(statement, &style))
                    .collect::<Vec<_>>(),
            )
        }))
    })
}

/// Sampling plus layout into draw operations (for 3D: depth-sorted projection).
fn plot(name: &str, build: fn() -> Plot) -> Benchmark {
    Benchmark::new(format!("render_plot/plot/{name}"), move || {
        let plot = build();
        let env = Environment::new();
        // A uniform grid keeps the point count independent of the refinement
        // heuristics, so algorithm changes stay comparable.
        let limits = PlotLimits {
            sampling: SamplingConfig {
                initial_intervals: 1999,
                max_depth: 0,
                ..SamplingConfig::default()
            },
            ..PlotLimits::default()
        };
        let options = PlotLayoutOptions::default();
        Ok(timed(move || {
            let evaluated = evaluate_plot_with_env(&plot, &env, &limits).map_err(text)?;
            layout_plot(&evaluated, &options).map_err(text)
        }))
    })
}
