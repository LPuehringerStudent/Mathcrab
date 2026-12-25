use std::f64::consts::{PI, TAU};

use mathcrab_core::{Environment, Number, Value};
use mathcrab_parser::parse_statement;
use mathcrab_plot::{
    AxisOverrideExpressions, AxisScale, AxisSpec, AxisStyle, BackgroundSpec, Color, GridSpec,
    LegendPosition, LegendSpec, LineStyle, MarkerOrientation, MarkerSpec, Plot, PlotDrawOp,
    PlotError, PlotKind, PlotLayoutOptions, PlotLimits, PlotScene, SamplingConfig, SymbolKind,
    TextAnchor, TickFormat, TraceDomain, TraceSpec, TraceStyle, auto_range, clip_polyline,
    clip_segment, evaluate_plot, evaluate_plot_default, evaluate_plot_with_env, format_tick,
    format_tick_with_step, layout_plot, log10_ticks, measure_text, nice_linear_step,
    nice_linear_ticks, render_plot, render_plot_default, resolve_axis_expressions,
};
use mathcrab_plot::{Point, Rect};

fn approx(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn all_points_in_area(ops: &[PlotDrawOp], area: Rect) -> bool {
    for op in ops {
        match op {
            PlotDrawOp::Polyline { points, .. } => {
                if !points.iter().all(|point| area.contains(*point)) {
                    return false;
                }
            }
            PlotDrawOp::Point { center, .. } => {
                if !area.contains(*center) {
                    return false;
                }
            }
            PlotDrawOp::Bar { rect, .. } => {
                if !(rect.left() >= area.left() - 1e-9
                    && rect.right() <= area.right() + 1e-9
                    && rect.top() >= area.top() - 1e-9
                    && rect.bottom() <= area.bottom() + 1e-9)
                {
                    return false;
                }
            }
            PlotDrawOp::Marker { from, to, .. } if !area.contains(*from) || !area.contains(*to) => {
                return false;
            }
            _ => {}
        }
    }
    true
}

#[test]
fn linear_xy_function_auto_range_and_ticks() {
    let mut plot = Plot::xy()
        .with_title("x squared")
        .with_x_axis(AxisSpec::new().with_range(-2.0, 2.0).with_label("x"))
        .with_y_axis(AxisSpec::new().with_label("y"));
    plot.add_trace(TraceSpec::function("x^2").with_name("x^2"));

    let evaluated = evaluate_plot_default(&plot).expect("evaluation succeeds");
    assert_eq!(evaluated.kind, PlotKind::Xy);
    assert_eq!(evaluated.traces.len(), 1);
    let trace = &evaluated.traces[0];
    assert_eq!(trace.segments.len(), 1);
    assert!(trace.point_count >= 65);
    assert_eq!(evaluated.x_axes[0].min, -2.0);
    assert_eq!(evaluated.x_axes[0].max, 2.0);
    let y_axis = &evaluated.y_axes[0];
    assert_eq!((y_axis.min, y_axis.max), (0.0, 4.0), "limits are ticks");
    assert!(y_axis.ticks.len() >= 2);
    let first = trace.segments[0][0];
    let last = *trace.segments[0].last().unwrap();
    assert!(approx(first.x, -2.0, 1e-12));
    assert!(approx(first.y, 4.0, 1e-9));
    assert!(approx(last.x, 2.0, 1e-12));
    assert!(approx(last.y, 4.0, 1e-9));

    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(!scene.ops.is_empty());
    let filled = |op: &PlotDrawOp| matches!(op, PlotDrawOp::Rect { fill: Some(_), .. });
    assert!(!scene.ops.iter().any(filled), "the page shows through");
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "x squared"
    )));
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "x"
    )));
    assert!(
        scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Polyline { .. }))
    );
    assert!(all_points_in_area(&scene.ops, scene.plot_area));
}

#[test]
fn log10_axes_generate_decade_ticks_and_map_monotonically() {
    let mut plot = Plot::xy()
        .with_x_axis(
            AxisSpec::new()
                .with_range(1.0, 1000.0)
                .with_scale(AxisScale::Log10)
                .with_label("x"),
        )
        .with_y_axis(
            AxisSpec::new()
                .with_range(1.0, 100.0)
                .with_scale(AxisScale::Log10)
                .with_label("y"),
        );
    plot.add_trace(TraceSpec::xy("[1, 10, 100, 1000]", "[1, 10, 100, 10]"));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let x_labels: Vec<&str> = evaluated.x_axes[0]
        .ticks
        .iter()
        .map(|tick| tick.label.as_str())
        .collect();
    assert_eq!(x_labels, vec!["1", "10", "100", "1000"]);
    let y_labels: Vec<&str> = evaluated.y_axes[0]
        .ticks
        .iter()
        .map(|tick| tick.label.as_str())
        .collect();
    assert_eq!(y_labels, vec!["1", "10", "100"]);

    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    let polyline = scene
        .ops
        .iter()
        .find_map(|op| match op {
            PlotDrawOp::Polyline { points, .. } => Some(points),
            _ => None,
        })
        .expect("polyline");
    assert_eq!(polyline.len(), 4);
    let area = scene.plot_area;
    assert!(approx(polyline[0].x, area.left(), 1e-9));
    assert!(approx(
        polyline[1].x - area.left(),
        (area.right() - area.left()) / 3.0,
        1e-9
    ));
    assert!(approx(
        polyline[2].x - area.left(),
        2.0 * (area.right() - area.left()) / 3.0,
        1e-9
    ));
    assert!(approx(polyline[3].x, area.right(), 1e-9));
    // y decreases on screen as data y grows, and log spacing is uniform in decades.
    assert!(polyline[0].y > polyline[1].y);
    assert!(approx(
        polyline[0].y - polyline[1].y,
        polyline[1].y - polyline[2].y,
        1e-9
    ));
}

#[test]
fn multiple_traces_convert_units_on_shared_axis() {
    let mut plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 1.0))
        .with_y_axis(AxisSpec::new().with_unit("cm").with_label("length"));
    plot.add_trace(TraceSpec::xy("[0, 1]", "[1 m, 2 m]").with_name("metres"));
    plot.add_trace(TraceSpec::xy("[0, 1]", "[100 cm, 200 cm]").with_name("centimetres"));
    plot.add_trace(TraceSpec::xy("[0, 1]", "[1000 mm, 2000 mm]").with_name("millimetres"));

    let evaluated = evaluate_plot_default(&plot).unwrap();
    for trace in &evaluated.traces {
        assert_eq!(trace.segments.len(), 1);
        assert_eq!(trace.segments[0].len(), 2);
        assert!(approx(trace.segments[0][0].y, 100.0, 1e-9));
        assert!(approx(trace.segments[0][1].y, 200.0, 1e-9));
    }
    assert_eq!(evaluated.y_axes[0].unit.as_deref(), Some("cm"));
    assert!(evaluated.y_axes[0].max >= 200.0);
}

#[test]
fn kilonewton_and_degree_display_units() {
    let mut force_plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 1.0))
        .with_y_axis(AxisSpec::new().with_unit("kN"));
    force_plot.add_trace(TraceSpec::xy("[0, 1]", "[1000 N, 2000 N]"));
    let evaluated = evaluate_plot_default(&force_plot).unwrap();
    assert!(approx(evaluated.traces[0].segments[0][0].y, 1.0, 1e-12));
    assert!(approx(evaluated.traces[0].segments[0][1].y, 2.0, 1e-12));

    let mut angle_plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 1.0))
        .with_y_axis(AxisSpec::new().with_unit("deg"));
    angle_plot.add_trace(TraceSpec::xy("[0, 1, 2]", "[0 deg, 90 deg, 180 deg]"));
    let evaluated = evaluate_plot_default(&angle_plot).unwrap();
    let points = &evaluated.traces[0].segments[0];
    assert!(approx(points[1].y, 90.0, 1e-9));
    assert!(approx(points[2].y, 180.0, 1e-9));
}

#[test]
fn function_axis_unit_conversion_binds_si_parameter() {
    // x is displayed in cm but bound to SI metres; y is displayed in mm.
    let mut plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_unit("cm").with_range(0.0, 100.0))
        .with_y_axis(AxisSpec::new().with_unit("mm"));
    plot.add_trace(TraceSpec::function("x * 2"));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let points = &evaluated.traces[0].segments[0];
    let first = points[0];
    let last = *points.last().unwrap();
    assert!(approx(first.x, 0.0, 1e-9));
    assert!(approx(first.y, 0.0, 1e-9));
    assert!(approx(last.x, 100.0, 1e-9));
    assert!(approx(last.y, 2000.0, 1e-9));
}

#[test]
fn dimension_mismatch_and_unit_errors_fail_closed() {
    let mut plot = Plot::xy();
    plot.add_trace(TraceSpec::xy("[0, 1]", "[1 m, 2 m]"));
    plot.add_trace(TraceSpec::xy("[0, 1]", "[1 s, 2 s]"));
    let err = evaluate_plot_default(&plot).unwrap_err();
    assert!(matches!(
        err,
        PlotError::DimensionMismatch {
            axis: "y",
            axis_index: 0,
            ..
        }
    ));

    let mut unit_plot = Plot::xy().with_y_axis(AxisSpec::new().with_unit("cm"));
    unit_plot.add_trace(TraceSpec::xy("[0, 1]", "[1, 2]"));
    let err = evaluate_plot_default(&unit_plot).unwrap_err();
    assert!(matches!(err, PlotError::DimensionMismatch { .. }));

    let mut bad_unit = Plot::xy().with_y_axis(AxisSpec::new().with_unit("not_a_unit"));
    bad_unit.add_trace(TraceSpec::function("x"));
    let err = evaluate_plot_default(&bad_unit).unwrap_err();
    assert_eq!(
        err,
        PlotError::UnknownUnit {
            unit: "not_a_unit".to_string()
        }
    );
}

#[test]
fn missing_values_leave_a_gap() {
    let mut plot = Plot::xy();
    plot.add_trace(TraceSpec::xy("[1; 2; 3; 4; 5]", "[1; 2; NaN; 4; 5]"));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let segments = &evaluated.traces[0].segments;
    assert_eq!(segments.len(), 2);
    assert!(segments.iter().all(|segment| segment.len() == 2));
}

#[test]
fn discontinuities_and_domain_gaps_split_segments() {
    let mut plot = Plot::xy().with_x_axis(AxisSpec::new().with_range(-1.0, 1.0));
    plot.add_trace(TraceSpec::function("1/x"));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let trace = &evaluated.traces[0];
    assert!(
        trace.segments.len() >= 2,
        "segments: {}",
        trace.segments.len()
    );
    assert!(
        trace
            .segments
            .iter()
            .all(|segment| !segment.iter().any(|point| point.x.abs() < 1e-9))
    );
    assert!(
        trace
            .segments
            .iter()
            .flatten()
            .all(|point| point.y.is_finite() && point.x.is_finite())
    );

    let mut sqrt_plot = Plot::xy().with_x_axis(AxisSpec::new().with_range(-1.0, 1.0));
    sqrt_plot.add_trace(TraceSpec::function("sqrt(x)"));
    let evaluated = evaluate_plot_default(&sqrt_plot).unwrap();
    assert!(
        evaluated.traces[0]
            .segments
            .iter()
            .flatten()
            .all(|point| point.x >= -1e-9)
    );

    let mut tan_plot = Plot::xy().with_x_axis(AxisSpec::new().with_range(-1.6, 1.6));
    tan_plot.add_trace(TraceSpec::function("tan(x)"));
    let evaluated = evaluate_plot_default(&tan_plot).unwrap();
    let trace = &evaluated.traces[0];
    assert!(trace.segments.len() >= 2, "tan should split at the pole");
    assert!(
        trace
            .segments
            .iter()
            .flatten()
            .all(|point| point.y.is_finite())
    );

    // A pole that does not land on an initial grid point must still split.
    let mut shifted = Plot::xy().with_x_axis(AxisSpec::new().with_range(0.0, 1.0));
    shifted.add_trace(TraceSpec::function("1/(x - 0.3)"));
    let evaluated = evaluate_plot_default(&shifted).unwrap();
    let trace = &evaluated.traces[0];
    assert!(
        trace.segments.len() >= 2,
        "shifted pole should split into segments"
    );
    for segment in &trace.segments {
        let has_left = segment.iter().any(|p| p.x < 0.3);
        let has_right = segment.iter().any(|p| p.x > 0.3);
        assert!(!(has_left && has_right), "segment must not bridge the pole");
    }
}

#[test]
fn polar_r_theta_trace_and_vector_conversion() {
    let mut plot = Plot::polar()
        .with_x_axis(AxisSpec::new().with_unit("deg").with_label("theta"))
        .with_y_axis(AxisSpec::new().with_label("r"));
    plot.add_trace(TraceSpec::polar("2*cos(3*theta)").with_name("rose"));

    let evaluated = evaluate_plot_default(&plot).unwrap();
    assert_eq!(evaluated.kind, PlotKind::Polar);
    let trace = &evaluated.traces[0];
    assert!(trace.point_count >= 65);
    assert!(
        trace
            .segments
            .iter()
            .flatten()
            .all(|p| p.x.is_finite() && p.y.is_finite())
    );
    let first = trace.segments[0][0];
    assert!(approx(first.x, 2.0, 1e-9));
    assert!(approx(first.y, 0.0, 1e-9));
    assert_eq!(evaluated.x_axes[0].min, 0.0);
    assert!(approx(evaluated.x_axes[0].max, 360.0, 1e-9));
    assert_eq!(evaluated.y_axes[0].min, 0.0);
    assert!(evaluated.y_axes[0].max >= 2.0);

    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(all_points_in_area(&scene.ops, scene.plot_area));
    assert!(approx(scene.plot_area.width, scene.plot_area.height, 1e-9));
    assert!(
        scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Polyline { .. }))
    );

    let mut vector_plot = Plot::polar();
    vector_plot.add_trace(TraceSpec::polar_xy("[1, 1, 1]", "[0, 90 deg, 180 deg]"));
    let evaluated = evaluate_plot_default(&vector_plot).unwrap();
    let points = &evaluated.traces[0].segments[0];
    assert_eq!(points.len(), 3);
    assert!(approx(points[0].x, 1.0, 1e-9));
    assert!(approx(points[0].y, 0.0, 1e-9));
    assert!(approx(points[1].x, 0.0, 1e-9));
    assert!(approx(points[1].y, 1.0, 1e-9));
    assert!(approx(points[2].x, -1.0, 1e-9));
    assert!(approx(points[2].y, 0.0, 1e-9));
}

#[test]
fn polar_theta_range_variable_and_parametric() {
    let mut env = Environment::new();
    env.exec(&parse_statement("theta := 0, 90 deg .. 270 deg").unwrap())
        .unwrap();
    let mut plot = Plot::polar();
    plot.add_trace(TraceSpec::polar_xy("1", "theta"));
    let evaluated = evaluate_plot_with_env(&plot, &env, &PlotLimits::default()).unwrap();
    let points = &evaluated.traces[0].segments[0];
    assert_eq!(points.len(), 4);
    assert!(approx(points[1].x, 0.0, 1e-9));
    assert!(approx(points[1].y, 1.0, 1e-9));
    assert!(approx(points[2].x, -1.0, 1e-9));

    let mut parametric = Plot::polar();
    parametric.add_trace(
        TraceSpec::polar_xy("1", "t").with_domain(TraceDomain::Range { min: 0.0, max: TAU }),
    );
    let evaluated = evaluate_plot_default(&parametric).unwrap();
    let trace = &evaluated.traces[0];
    assert!(trace.point_count > 1);
    assert!(
        trace
            .segments
            .iter()
            .flatten()
            .all(|p| approx(p.x.hypot(p.y), 1.0, 1e-9))
    );
}

#[test]
fn markers_units_labels_and_secondary_axis() {
    let mut plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 10.0))
        .with_y_axis(AxisSpec::new().with_range(-5.0, 5.0).with_unit("m"));
    plot.add_trace(TraceSpec::function("x * 1 m"));
    plot.add_marker(
        MarkerSpec::horizontal(100.0)
            .with_unit("cm")
            .with_label("limit"),
    );
    plot.add_marker(MarkerSpec::vertical(2.0).with_color(Color::RED));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    assert_eq!(evaluated.markers.len(), 2);
    assert_eq!(
        evaluated.markers[0].orientation,
        MarkerOrientation::Horizontal
    );
    assert!(approx(evaluated.markers[0].value, 1.0, 1e-12));
    assert_eq!(evaluated.markers[0].label.as_deref(), Some("limit"));

    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    let marker_ops: Vec<&PlotDrawOp> = scene
        .ops
        .iter()
        .filter(|op| matches!(op, PlotDrawOp::Marker { .. }))
        .collect();
    assert_eq!(marker_ops.len(), 2);
    assert!(all_points_in_area(&scene.ops, scene.plot_area));
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "limit"
    )));

    // A marker with an incompatible unit fails closed.
    let mut bad = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 1.0))
        .with_y_axis(AxisSpec::new().with_range(0.0, 1.0));
    bad.add_trace(TraceSpec::function("x"));
    bad.add_marker(MarkerSpec::horizontal(1.0).with_unit("s"));
    let err = evaluate_plot_default(&bad).unwrap_err();
    assert!(matches!(err, PlotError::IncompatibleUnit { .. }));

    // Secondary Y axis: traces use independent ranges and tick labels.
    let mut secondary = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 2.0))
        .with_y_axis(AxisSpec::new().with_label("primary"))
        .with_secondary_y_axis(AxisSpec::new().with_label("secondary"));
    secondary.add_trace(TraceSpec::function("x").with_axes(0, 0));
    secondary.add_trace(
        TraceSpec::function("100*x")
            .with_axes(0, 1)
            .with_color(Color::RED),
    );
    let evaluated = evaluate_plot_default(&secondary).unwrap();
    assert_eq!(evaluated.y_axes.len(), 2);
    assert!(evaluated.y_axes[0].max < 10.0);
    assert!(evaluated.y_axes[1].max > 150.0);
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "secondary"
    )));
    let right_ticks = scene.ops.iter().filter(|op| {
        matches!(
            op,
            PlotDrawOp::Text { position, .. } if position.x > scene.plot_area.right()
        )
    });
    assert!(right_ticks.count() > 0);
}

#[test]
fn trace_styles_emit_expected_draw_ops() {
    let base = || {
        Plot::xy()
            .with_x_axis(AxisSpec::new().with_range(-0.5, 2.5))
            .with_y_axis(AxisSpec::new().with_range(-1.0, 5.0))
    };

    let mut lines = base();
    lines.add_trace(
        TraceSpec::xy("[0, 1, 2]", "[0, 1, 4]")
            .with_style(TraceStyle::Lines)
            .with_line_style(LineStyle::Dashed),
    );
    let scene = render_plot_default(&lines).unwrap();
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Polyline { stroke, .. } if stroke.line_style == LineStyle::Dashed
    )));
    assert!(
        !scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Point { .. }))
    );

    let mut points = base();
    points.add_trace(TraceSpec::xy("[0, 1, 2]", "[0, 1, 4]").scatter(SymbolKind::Diamond));
    let scene = render_plot_default(&points).unwrap();
    let point_ops: Vec<&PlotDrawOp> = scene
        .ops
        .iter()
        .filter(|op| matches!(op, PlotDrawOp::Point { .. }))
        .collect();
    assert_eq!(point_ops.len(), 3);
    assert!(point_ops.iter().all(|op| matches!(
        op,
        PlotDrawOp::Point {
            symbol: SymbolKind::Diamond,
            ..
        }
    )));

    let mut both = base();
    both.add_trace(TraceSpec::xy("[0, 1, 2]", "[0, 1, 4]").with_symbol(SymbolKind::Square));
    let scene = render_plot_default(&both).unwrap();
    assert!(
        scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Polyline { .. }))
    );
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Point {
            symbol: SymbolKind::Square,
            ..
        }
    )));

    let mut stem = base();
    stem.add_trace(
        TraceSpec::xy("[0, 1, 2]", "[0, 1, 4]")
            .with_style(TraceStyle::Stem)
            .with_symbol(SymbolKind::Triangle),
    );
    let scene = render_plot_default(&stem).unwrap();
    assert!(
        scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Point { .. }))
    );
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Line { from, to, .. } if (from.x - to.x).abs() < 1e-9
    )));

    let mut bars = base();
    bars.add_trace(TraceSpec::xy("[0, 1, 2]", "[1, 2, 4]").with_style(TraceStyle::Column));
    let scene = render_plot_default(&bars).unwrap();
    let bar_ops: Vec<&PlotDrawOp> = scene
        .ops
        .iter()
        .filter(|op| matches!(op, PlotDrawOp::Bar { .. }))
        .collect();
    assert_eq!(bar_ops.len(), 3);
    assert!(all_points_in_area(&scene.ops, scene.plot_area));

    let mut step = base();
    step.add_trace(TraceSpec::xy("[0, 1, 2]", "[0, 1, 4]").with_style(TraceStyle::Step));
    let scene = render_plot_default(&step).unwrap();
    let step_poly = scene.ops.iter().find_map(|op| match op {
        PlotDrawOp::Polyline { points, .. } if points.len() >= 5 => Some(points),
        _ => None,
    });
    assert!(
        step_poly.is_some(),
        "step trace should emit a stepped polyline"
    );
}

#[test]
fn clipping_keeps_trace_geometry_inside_plot_area() {
    let mut plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(-1.0, 1.0))
        .with_y_axis(AxisSpec::new().with_range(-1.0, 1.0));
    plot.add_trace(TraceSpec::xy("[-2, -1, 0, 1, 2]", "[-2, 1, 0, -1, 2]"));
    plot.add_trace(
        TraceSpec::xy("[-2, -1, 0, 1, 2]", "[-2, 1, 0, -1, 2]")
            .scatter(SymbolKind::Circle)
            .with_color(Color::RED),
    );
    plot.add_trace(
        TraceSpec::xy("[-2, -1, 0, 1, 2]", "[-2, 1, 0, -1, 2]")
            .with_style(TraceStyle::Bar)
            .with_color(Color::GREEN),
    );
    plot.add_marker(MarkerSpec::horizontal(5.0));
    plot.add_marker(MarkerSpec::vertical(-5.0));
    let scene = render_plot_default(&plot).unwrap();
    assert!(all_points_in_area(&scene.ops, scene.plot_area));
    let point_ops = scene
        .ops
        .iter()
        .filter(|op| matches!(op, PlotDrawOp::Point { .. }))
        .count();
    assert_eq!(point_ops, 3, "only the three inside points should remain");
    let marker_ops = scene
        .ops
        .iter()
        .filter(|op| matches!(op, PlotDrawOp::Marker { .. }))
        .count();
    assert_eq!(marker_ops, 0, "out-of-range markers should clip away");
    assert!(
        scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Bar { .. }))
    );

    // Direct clipping primitives.
    let area = Rect::new(0.0, 0.0, 10.0, 10.0);
    let clipped = clip_polyline(
        &[
            Point::new(-5.0, 5.0),
            Point::new(5.0, 5.0),
            Point::new(5.0, 15.0),
            Point::new(15.0, 15.0),
        ],
        area,
    );
    assert_eq!(clipped.len(), 1);
    assert_eq!(clipped[0][0], Point::new(0.0, 5.0));
    assert!(clipped[0].iter().all(|p| area.contains(*p)));
    let segment = clip_segment(
        Point::new(-1.0, 0.5),
        Point::new(2.0, 0.5),
        Rect::new(0.0, 0.0, 1.0, 1.0),
    );
    assert!(segment.is_some());
}

#[test]
fn adaptive_sampling_refines_sharp_curvature_and_is_deterministic() {
    let mut plot = Plot::xy().with_x_axis(AxisSpec::new().with_range(0.0, 1.0));
    plot.add_trace(TraceSpec::function("sin(40*x)"));
    let limits = PlotLimits {
        sampling: SamplingConfig {
            initial_intervals: 32,
            max_points: 2048,
            max_depth: 10,
            tolerance: 1e-4,
            discontinuity_factor: 0.25,
        },
        ..PlotLimits::default()
    };
    let first = evaluate_plot(&plot, &limits).unwrap();
    let second = evaluate_plot(&plot, &limits).unwrap();
    assert_eq!(first, second);
    let trace = &first.traces[0];
    assert!(
        trace.point_count > 33,
        "adaptive refinement should add points, got {}",
        trace.point_count
    );
    assert!(trace.point_count <= 2048);
    assert!(trace.segments.iter().flatten().all(|p| p.y.is_finite()));

    let scene_a = render_plot(
        &plot,
        &Environment::new(),
        &PlotLayoutOptions::default(),
        &limits,
    )
    .unwrap();
    let scene_b = render_plot(
        &plot,
        &Environment::new(),
        &PlotLayoutOptions::default(),
        &limits,
    )
    .unwrap();
    assert_eq!(scene_a, scene_b);
    assert!(all_points_in_area(&scene_a.ops, scene_a.plot_area));
}

#[test]
fn point_caps_and_limits_are_enforced_deterministically() {
    let mut plot = Plot::xy().with_x_axis(AxisSpec::new().with_range(0.0, 1.0));
    plot.add_trace(TraceSpec::function("sin(100*x)"));
    let limits = PlotLimits {
        sampling: SamplingConfig {
            initial_intervals: 16,
            max_points: 40,
            max_depth: 10,
            ..SamplingConfig::default()
        },
        ..PlotLimits::default()
    };
    let evaluated = evaluate_plot(&plot, &limits).unwrap();
    let count = evaluated.traces[0].point_count;
    assert!(count <= 40, "point cap exceeded: {count}");
    assert!(count >= 17);
    let again = evaluate_plot(&plot, &limits).unwrap();
    assert_eq!(evaluated, again);

    let too_many = PlotLimits {
        max_points_per_trace: 50,
        sampling: SamplingConfig {
            max_points: 100,
            ..SamplingConfig::default()
        },
        ..PlotLimits::default()
    };
    let err = evaluate_plot(&plot, &too_many).unwrap_err();
    assert!(matches!(
        err,
        PlotError::LimitExceeded {
            what: "points per trace",
            ..
        }
    ));

    let tight_initial = PlotLimits {
        sampling: SamplingConfig {
            initial_intervals: 10,
            max_points: 5,
            ..SamplingConfig::default()
        },
        ..PlotLimits::default()
    };
    let err = evaluate_plot(&plot, &tight_initial).unwrap_err();
    assert!(matches!(err, PlotError::LimitExceeded { .. }));

    let low_budget = PlotLimits {
        max_eval_calls: 5,
        ..PlotLimits::default()
    };
    let err = evaluate_plot(&plot, &low_budget).unwrap_err();
    assert!(matches!(
        err,
        PlotError::LimitExceeded {
            what: "evaluation calls",
            ..
        }
    ));

    let mut vector_plot = Plot::xy().with_x_axis(AxisSpec::new().with_range(0.0, 1.0));
    vector_plot.add_trace(TraceSpec::xy("[0, 1, 2, 3]", "[0, 1, 2, 3]"));
    let small = PlotLimits {
        max_points_per_trace: 3,
        sampling: SamplingConfig {
            initial_intervals: 1,
            max_points: 3,
            ..SamplingConfig::default()
        },
        ..PlotLimits::default()
    };
    let err = evaluate_plot(&vector_plot, &small).unwrap_err();
    assert!(matches!(
        err,
        PlotError::LimitExceeded {
            what: "points per trace",
            ..
        }
    ));

    let too_many_traces = PlotLimits {
        max_traces: 1,
        ..PlotLimits::default()
    };
    let mut two = Plot::xy().with_x_axis(AxisSpec::new().with_range(0.0, 1.0));
    two.add_trace(TraceSpec::function("x"));
    two.add_trace(TraceSpec::function("2*x"));
    let err = evaluate_plot(&two, &too_many_traces).unwrap_err();
    assert!(matches!(
        err,
        PlotError::LimitExceeded { what: "traces", .. }
    ));
}

#[test]
fn range_variable_and_vector_traces_from_environment() {
    let mut env = Environment::new();
    env.exec(&parse_statement("x := 0, 0.5 .. 2").unwrap())
        .unwrap();
    let mut plot = Plot::xy();
    plot.add_trace(TraceSpec::xy("x", "x^2"));
    let evaluated = evaluate_plot_with_env(&plot, &env, &PlotLimits::default()).unwrap();
    let trace = &evaluated.traces[0];
    assert_eq!(trace.segments.len(), 1);
    assert_eq!(trace.segments[0].len(), 5);
    let ys: Vec<f64> = trace.segments[0].iter().map(|p| p.y).collect();
    assert!(approx(ys[0], 0.0, 1e-12));
    assert!(approx(ys[1], 0.25, 1e-12));
    assert!(approx(ys[4], 4.0, 1e-12));

    let mut plot2 = Plot::xy();
    plot2.add_trace(TraceSpec::xy("0..2", "sin(x)"));
    let evaluated = evaluate_plot_default(&plot2).unwrap();
    assert_eq!(evaluated.traces[0].segments[0].len(), 3);

    let mut env2 = Environment::new();
    env2.define(
        "xs",
        Value::vector(vec![
            Value::Number(Number::Real(0.0)),
            Value::Number(Number::Real(1.0)),
        ])
        .unwrap(),
    );
    env2.define(
        "ys",
        Value::vector(vec![
            Value::Number(Number::Real(10.0)),
            Value::Number(Number::Real(20.0)),
        ])
        .unwrap(),
    );
    let mut plot3 = Plot::xy();
    plot3.add_trace(TraceSpec::xy("xs", "ys"));
    let evaluated = evaluate_plot_with_env(&plot3, &env2, &PlotLimits::default()).unwrap();
    let points = &evaluated.traces[0].segments[0];
    assert_eq!(points.len(), 2);
    assert!(approx(points[0].y, 10.0, 1e-12));
    assert!(approx(points[1].y, 20.0, 1e-12));
}

#[test]
fn parametric_xy_trace_samples_circle() {
    let mut plot = Plot::xy();
    plot.add_trace(
        TraceSpec::xy("cos(t)", "sin(t)").with_domain(TraceDomain::Range { min: 0.0, max: TAU }),
    );
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let trace = &evaluated.traces[0];
    assert_eq!(trace.segments.len(), 1);
    assert!(trace.point_count >= 65);
    for point in &trace.segments[0] {
        assert!(approx(point.x.hypot(point.y), 1.0, 1e-9));
    }
}

#[test]
fn axis_override_expressions_convert_units() {
    let mut env = Environment::new();
    env.exec(&parse_statement("ymax := 4 m").unwrap()).unwrap();
    env.exec(&parse_statement("step := 1 m").unwrap()).unwrap();
    let spec = AxisSpec::new().with_unit("cm").with_label("y");
    let resolved = resolve_axis_expressions(
        &env,
        &spec,
        AxisOverrideExpressions {
            min: Some("0 m"),
            max: Some("ymax"),
            tick_step: Some("step"),
        },
    )
    .unwrap();
    assert_eq!(resolved.min, Some(0.0));
    assert!(approx(resolved.max.unwrap(), 400.0, 1e-9));
    assert!(approx(resolved.tick_step.unwrap(), 100.0, 1e-9));

    let err = resolve_axis_expressions(
        &env,
        &spec,
        AxisOverrideExpressions {
            tick_step: Some("-1 m"),
            ..AxisOverrideExpressions::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, PlotError::InvalidConfiguration(_)));
}

#[test]
fn empty_plot_and_bad_inputs_report_errors() {
    let empty = Plot::xy();
    let evaluated = evaluate_plot_default(&empty).unwrap();
    assert!(evaluated.traces.is_empty());
    assert_eq!(evaluated.x_axes[0].min, 0.0);
    assert_eq!(evaluated.x_axes[0].max, 1.0);
    let scene = render_plot_default(&empty).unwrap();
    assert!(!scene.ops.is_empty());
    assert!(all_points_in_area(&scene.ops, scene.plot_area));

    let mut parse_bad = Plot::xy();
    parse_bad.add_trace(TraceSpec::function("sin("));
    assert!(matches!(
        evaluate_plot_default(&parse_bad).unwrap_err(),
        PlotError::Parse { .. }
    ));

    let mut missing = Plot::xy();
    missing.add_trace(TraceSpec::default());
    assert!(matches!(
        evaluate_plot_default(&missing).unwrap_err(),
        PlotError::MissingExpression { .. }
    ));

    let mut missing_domain = Plot::xy();
    missing_domain.add_trace(TraceSpec::function("x^2"));
    assert!(matches!(
        evaluate_plot_default(&missing_domain).unwrap_err(),
        PlotError::MissingDomain { trace: 0 }
    ));

    let mut shape = Plot::xy();
    shape.add_trace(TraceSpec::xy("[1, 2]", "[1, 2, 3]"));
    assert!(matches!(
        evaluate_plot_default(&shape).unwrap_err(),
        PlotError::ShapeMismatch {
            x_len: 2,
            y_len: 3,
            ..
        }
    ));

    let mut bad_domain = Plot::xy();
    bad_domain
        .add_trace(TraceSpec::function("x").with_domain(TraceDomain::Range { min: 2.0, max: 1.0 }));
    assert!(matches!(
        evaluate_plot_default(&bad_domain).unwrap_err(),
        PlotError::InvalidDomain { .. }
    ));

    let mut bad_range = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 1.0))
        .with_y_axis(AxisSpec::new().with_range(5.0, 5.0));
    bad_range.add_trace(TraceSpec::function("x"));
    assert!(matches!(
        evaluate_plot_default(&bad_range).unwrap_err(),
        PlotError::InvalidRange { .. }
    ));

    let mut bad_log = Plot::xy()
        .with_x_axis(
            AxisSpec::new()
                .with_range(0.0, 10.0)
                .with_scale(AxisScale::Log10),
        )
        .with_y_axis(AxisSpec::new().with_range(0.0, 1.0));
    bad_log.add_trace(TraceSpec::function("x"));
    assert!(matches!(
        evaluate_plot_default(&bad_log).unwrap_err(),
        PlotError::InvalidLogRange { .. }
    ));

    let mut complex_only = Plot::xy();
    complex_only.add_trace(TraceSpec::xy("[0, 1]", "[sqrt(-1), sqrt(-1)]"));
    assert!(matches!(
        evaluate_plot_default(&complex_only).unwrap_err(),
        PlotError::NoValidSamples { trace: 0 }
    ));

    let mut bad_layout = Plot::xy();
    bad_layout
        .add_trace(TraceSpec::function("x").with_domain(TraceDomain::Range { min: 0.0, max: 1.0 }));
    let options = PlotLayoutOptions {
        width: 20.0,
        height: 20.0,
        ..PlotLayoutOptions::default()
    };
    assert!(matches!(
        render_plot(
            &bad_layout,
            &Environment::new(),
            &options,
            &PlotLimits::default()
        )
        .unwrap_err(),
        PlotError::InvalidLayout(_)
    ));
}

#[test]
fn tick_generators_and_text_metrics_are_deterministic() {
    assert_eq!(nice_linear_step(10.0, 5), 2.0);
    assert_eq!(
        nice_linear_ticks(0.0, 10.0, 5),
        vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0]
    );
    assert_eq!(log10_ticks(1.0, 1000.0), vec![1.0, 10.0, 100.0, 1000.0]);
    assert_eq!(log10_ticks(0.1, 100.0), vec![0.1, 1.0, 10.0, 100.0]);
    assert!(log10_ticks(-1.0, 10.0).is_empty());

    let (lo, hi) = auto_range(0.0, 10.0, 0.05, AxisScale::Linear).unwrap();
    assert!(approx(lo, -0.5, 1e-12));
    assert!(approx(hi, 10.5, 1e-12));
    let (lo, hi) = auto_range(1.0, 100.0, 0.1, AxisScale::Log10).unwrap();
    assert!(lo > 0.0 && lo < 1.0);
    assert!(hi > 100.0);
    assert!(auto_range(-1.0, 1.0, 0.05, AxisScale::Log10).is_err());

    assert_eq!(format_tick(0.30000000000000004), "0.3");
    assert_eq!(format_tick(-0.0), "0");
    assert_eq!(format_tick(1000.0), "1000");
    assert_eq!(format_tick(1_000_000.0), "10⁶");

    let metrics = measure_text("12.5", 10.0);
    assert!(metrics.width > 0.0);
    assert!(metrics.height > metrics.ascent);
    assert_eq!(metrics, measure_text("12.5", 10.0));
    assert_eq!(measure_text("", 10.0).width, 0.0);
}

#[test]
fn explicit_tick_step_labels_preserve_full_step_precision() {
    assert_eq!(format_tick_with_step(0.25, 0.25), "0.25");
    assert_eq!(format_tick_with_step(0.15, 0.15), "0.15");
    assert_eq!(format_tick_with_step(1.25, 0.125), "1.25");
    assert_eq!(format_tick_with_step(0.5, 0.1), "0.5");
    assert_eq!(format_tick_with_step(25.0, 25.0), "25");

    let mut plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 1.0).with_tick_step(0.25))
        .with_y_axis(AxisSpec::new().with_range(0.0, 1.0));
    plot.add_trace(TraceSpec::function("x"));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let labels: Vec<&str> = evaluated.x_axes[0]
        .ticks
        .iter()
        .map(|tick| tick.label.as_str())
        .collect();
    assert_eq!(labels, vec!["0", "0.25", "0.5", "0.75", "1"]);
}

#[test]
fn grid_background_legend_and_axis_styles() {
    let mut plot = Plot::xy()
        .with_title("styled")
        .with_background(BackgroundSpec {
            color: Some(Color::rgb(250, 250, 245)),
        })
        .with_gridlines(GridSpec {
            x: true,
            y: true,
            color: Color::GRAY,
            thickness: 0.25,
            line_style: LineStyle::Dotted,
        })
        .with_legend(LegendSpec {
            visible: true,
            position: LegendPosition::TopLeft,
            font_size: 8.0,
            ..LegendSpec::default()
        })
        .with_x_axis(
            AxisSpec::new()
                .with_range(-1.0, 1.0)
                .with_style(AxisStyle::Crossed),
        )
        .with_y_axis(
            AxisSpec::new()
                .with_range(-1.0, 1.0)
                .with_style(AxisStyle::Crossed),
        );
    plot.add_trace(
        TraceSpec::function("x")
            .with_name("linear")
            .with_color(Color::GREEN),
    );
    let scene = render_plot_default(&plot).unwrap();
    assert!(matches!(
        scene.ops.first(),
        Some(PlotDrawOp::Rect {
            fill: Some(color),
            ..
        }) if *color == Color::rgb(250, 250, 245)
    ));
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Line { stroke, .. } if stroke.line_style == LineStyle::Dotted && stroke.color == Color::GRAY
    )));
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "linear"
    )));
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text {
            anchor: TextAnchor::Middle,
            ..
        }
    )));

    let mut zero = Plot::xy()
        .with_x_axis(
            AxisSpec::new()
                .with_range(-1.0, 1.0)
                .with_style(AxisStyle::ZeroAxes),
        )
        .with_y_axis(
            AxisSpec::new()
                .with_range(-1.0, 1.0)
                .with_style(AxisStyle::ZeroAxes),
        )
        .with_gridlines(GridSpec::hidden());
    zero.add_trace(TraceSpec::function("x"));
    let scene = render_plot_default(&zero).unwrap();
    // ZeroAxes draws zero lines but no frame rectangle around the plot area.
    let frame = scene.ops.iter().any(|op| {
        matches!(
            op,
            PlotDrawOp::Rect { rect, stroke: Some(_), .. } if *rect == scene.plot_area
        )
    });
    assert!(!frame);

    let mut hidden_legend = Plot::xy().with_legend(LegendSpec {
        visible: false,
        ..LegendSpec::default()
    });
    hidden_legend.add_trace(
        TraceSpec::function("x")
            .with_domain(TraceDomain::Range { min: 0.0, max: 1.0 })
            .with_name("hidden"),
    );
    let scene = render_plot_default(&hidden_legend).unwrap();
    assert!(!scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "hidden"
    )));
}

#[test]
fn marker_clipping_and_custom_style_fields() {
    let mut plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 10.0))
        .with_y_axis(AxisSpec::new().with_range(0.0, 10.0));
    plot.add_trace(
        TraceSpec::function("x")
            .with_domain(TraceDomain::Range {
                min: 0.0,
                max: 10.0,
            })
            .with_style(TraceStyle::Lines)
            .with_line_style(LineStyle::DashDot)
            .with_thickness(2.5)
            .with_color(Color::PURPLE),
    );
    plot.add_marker(
        MarkerSpec::horizontal(5.0)
            .with_color(Color::ORANGE)
            .with_line_style(LineStyle::Dotted)
            .with_thickness(1.5)
            .with_label("mid"),
    );
    let scene = render_plot_default(&plot).unwrap();
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Polyline { stroke, .. }
            if stroke.color == Color::PURPLE
                && stroke.thickness == 2.5
                && stroke.line_style == LineStyle::DashDot
    )));
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Marker { stroke, .. }
            if stroke.color == Color::ORANGE
                && stroke.thickness == 1.5
                && stroke.line_style == LineStyle::Dotted
    )));
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "mid"
    )));
}

#[test]
fn polar_markers_and_axis_styles() {
    let mut plot = Plot::polar()
        .with_x_axis(AxisSpec::new().with_style(AxisStyle::ZeroAxes))
        .with_y_axis(AxisSpec::new().with_range(0.0, 2.0));
    plot.add_trace(TraceSpec::polar("1 + 0.5*cos(theta)"));
    plot.add_marker(MarkerSpec::vertical(0.5).with_label("v"));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(all_points_in_area(&scene.ops, scene.plot_area));
    assert!(
        scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Marker { .. }))
    );
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "v"
    )));
}

#[test]
fn function_trace_with_explicit_domain_overrides_axis_range() {
    let mut plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 10.0))
        .with_y_axis(AxisSpec::new().with_range(0.0, 10.0));
    plot.add_trace(
        TraceSpec::function("x^2").with_domain(TraceDomain::Range { min: 0.0, max: 2.0 }),
    );
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let points = &evaluated.traces[0].segments[0];
    assert!(approx(points.first().unwrap().x, 0.0, 1e-12));
    assert!(approx(points.last().unwrap().x, 2.0, 1e-12));
    assert!(approx(points.last().unwrap().y, 4.0, 1e-9));
}

#[test]
fn polar_to_cartesian_helper_and_angle_units() {
    let (x, y) = mathcrab_plot::polar_to_cartesian(2.0, PI / 2.0);
    assert!(approx(x, 0.0, 1e-12));
    assert!(approx(y, 2.0, 1e-12));

    let mut plot = Plot::polar().with_x_axis(AxisSpec::new().with_unit("deg"));
    plot.add_trace(TraceSpec::polar_xy("1", "[0, 45 deg, 90 deg]"));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let points = &evaluated.traces[0].segments[0];
    assert!(approx(points[1].x, 2.0_f64.sqrt() / 2.0, 1e-9));
    assert!(approx(points[1].y, 2.0_f64.sqrt() / 2.0, 1e-9));
}

#[test]
fn secondary_x_axis_tick_step_and_symbol_variants() {
    let mut plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 1.0))
        .with_secondary_x_axis(
            AxisSpec::new()
                .with_range(0.0, 100.0)
                .with_tick_step(25.0)
                .with_label("percent"),
        )
        .with_y_axis(AxisSpec::new().with_range(0.0, 1.0));
    plot.add_trace(TraceSpec::function("x").with_axes(0, 0));
    plot.add_trace(TraceSpec::function("x").with_axes(1, 0));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let labels: Vec<&str> = evaluated.x_axes[1]
        .ticks
        .iter()
        .map(|tick| tick.label.as_str())
        .collect();
    assert_eq!(labels, vec!["0", "25", "50", "75", "100"]);
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "percent"
    )));
    let top_ticks = scene.ops.iter().filter(|op| {
        matches!(
            op,
            PlotDrawOp::Text { position, .. } if position.y < scene.plot_area.top()
        )
    });
    assert!(top_ticks.count() > 0);

    let symbols = [
        SymbolKind::Circle,
        SymbolKind::Square,
        SymbolKind::Diamond,
        SymbolKind::Cross,
        SymbolKind::Plus,
        SymbolKind::Triangle,
    ];
    let line_styles = [
        LineStyle::Solid,
        LineStyle::Dashed,
        LineStyle::Dotted,
        LineStyle::DashDot,
    ];
    for (index, symbol) in symbols.into_iter().enumerate() {
        let mut p = Plot::xy()
            .with_x_axis(AxisSpec::new().with_range(0.0, 2.0))
            .with_y_axis(AxisSpec::new().with_range(0.0, 4.0));
        p.add_trace(
            TraceSpec::xy("[0, 1, 2]", "[0, 1, 4]")
                .with_symbol(symbol)
                .with_line_style(line_styles[index % line_styles.len()]),
        );
        let scene = render_plot_default(&p).unwrap();
        assert!(scene.ops.iter().any(|op| matches!(
            op,
            PlotDrawOp::Point { symbol: found, .. } if *found == symbol
        )));
        assert!(scene.ops.iter().any(|op| matches!(
            op,
            PlotDrawOp::Polyline { stroke, .. } if stroke.line_style == line_styles[index % line_styles.len()]
        )));
    }
}

#[test]
fn crossed_axes_draw_zero_lines_at_data_origin() {
    let mut plot = Plot::xy()
        .with_x_axis(
            AxisSpec::new()
                .with_range(-2.0, 2.0)
                .with_style(AxisStyle::Crossed),
        )
        .with_y_axis(
            AxisSpec::new()
                .with_range(-1.0, 3.0)
                .with_style(AxisStyle::Crossed),
        )
        .with_gridlines(GridSpec::hidden());
    plot.add_trace(TraceSpec::function("x").with_domain(TraceDomain::Range {
        min: -2.0,
        max: 2.0,
    }));
    let scene = render_plot_default(&plot).unwrap();
    let area = scene.plot_area;
    let expected_y = area.bottom() - (area.bottom() - area.top()) * 0.25;
    let horizontal_zero = scene.ops.iter().any(|op| {
        matches!(
            op,
            PlotDrawOp::Line { from, to, .. }
                if (from.y - expected_y).abs() < 1e-9 && (to.y - expected_y).abs() < 1e-9
        )
    });
    assert!(horizontal_zero, "horizontal zero axis should sit at y=0");
    let expected_x = area.left() + (area.right() - area.left()) * 0.5;
    let vertical_zero = scene.ops.iter().any(|op| {
        matches!(
            op,
            PlotDrawOp::Line { from, to, .. }
                if (from.x - expected_x).abs() < 1e-9 && (to.x - expected_x).abs() < 1e-9
        )
    });
    assert!(vertical_zero, "vertical zero axis should sit at x=0");
}

#[test]
fn polar_default_angular_ticks_use_30_degree_steps_and_legend_uses_expression_fallback() {
    let mut plot = Plot::polar()
        .with_x_axis(AxisSpec::new().with_unit("deg").with_range(0.0, 360.0))
        .with_y_axis(AxisSpec::new().with_label("r").with_range(0.0, 2.5));
    plot.add_trace(TraceSpec::polar("1 + cos(theta)"));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    let values: Vec<f64> = evaluated.x_axes[0]
        .ticks
        .iter()
        .map(|tick| tick.value)
        .collect();
    assert_eq!(
        values,
        vec![
            0.0, 30.0, 60.0, 90.0, 120.0, 150.0, 180.0, 210.0, 240.0, 270.0, 300.0, 330.0, 360.0
        ]
    );
    let labels: Vec<&str> = evaluated.x_axes[0]
        .ticks
        .iter()
        .map(|tick| tick.label.as_str())
        .collect();
    assert_eq!(labels[0], "0°");
    assert_eq!(labels[1], "30°");
    assert_eq!(labels[12], "360°");

    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    let measure_label = |position: Point, text: &str, font_size: f64, anchor: TextAnchor| -> Rect {
        let metrics = measure_text(text, font_size);
        let left = match anchor {
            TextAnchor::Start => position.x,
            TextAnchor::Middle => position.x - metrics.width * 0.5,
            TextAnchor::End => position.x - metrics.width,
        };
        Rect::new(
            left,
            position.y - metrics.ascent,
            metrics.width,
            metrics.height,
        )
    };
    let collect_texts = |predicate: &dyn Fn(&str) -> bool| -> Vec<(&str, Rect)> {
        scene
            .ops
            .iter()
            .filter_map(|op| match op {
                PlotDrawOp::Text {
                    position,
                    text,
                    font_size,
                    anchor,
                    ..
                } if predicate(text) => Some((
                    text.as_str(),
                    measure_label(*position, text, *font_size, *anchor),
                )),
                _ => None,
            })
            .collect()
    };
    let tick_texts = collect_texts(&|text| text.ends_with('°'));
    assert_eq!(
        tick_texts.len(),
        12,
        "12 distinct angular labels fit (0° and 360° coincide and deduplicate)"
    );
    for (index, (text_a, rect_a)) in tick_texts.iter().enumerate() {
        for (text_b, rect_b) in tick_texts.iter().skip(index + 1) {
            let overlap = rect_a.x < rect_b.right()
                && rect_b.x < rect_a.right()
                && rect_a.y < rect_b.bottom()
                && rect_b.y < rect_a.bottom();
            assert!(!overlap, "polar labels {text_a} and {text_b} overlap");
        }
    }

    // The outermost radial tick label near 0° is nudged clear of the angular
    // labels instead of being dropped or sitting on the circle border text.
    let radial_tick_labels: Vec<&str> = evaluated.y_axes[0]
        .ticks
        .iter()
        .filter(|tick| tick.value > 0.0)
        .map(|tick| tick.label.as_str())
        .collect();
    let radial_texts = collect_texts(&|text| radial_tick_labels.contains(&text));
    assert!(
        radial_texts.iter().any(|(text, _)| *text == "2.5"),
        "outermost radial tick label must render: {radial_texts:?}"
    );
    for (radial_text, radial_rect) in &radial_texts {
        let padded = Rect::new(
            radial_rect.x - 1.0,
            radial_rect.y - 1.0,
            radial_rect.width + 2.0,
            radial_rect.height + 2.0,
        );
        for (angular_text, angular_rect) in &tick_texts {
            let overlap = padded.x < angular_rect.right()
                && angular_rect.x < padded.right()
                && padded.y < angular_rect.bottom()
                && angular_rect.y < padded.bottom();
            assert!(
                !overlap,
                "radial label {radial_text} sits too close to angular label {angular_text}: {radial_rect:?} vs {angular_rect:?}"
            );
        }
    }

    let mut xy = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 1.0))
        .with_y_axis(AxisSpec::new().with_range(0.0, 1.0));
    xy.add_trace(TraceSpec::function("x^2"));
    xy.legend.visible = true;
    let evaluated = evaluate_plot_default(&xy).unwrap();
    assert_eq!(evaluated.traces[0].name.as_deref(), Some("x^2"));
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "x^2"
    )));
    xy.legend.visible = false;
    let evaluated = evaluate_plot_default(&xy).unwrap();
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(!scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "x^2"
    )));

    // Explicit trace names win over the expression fallback, while blank
    // names still fall back to the expression.
    let mut named = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 1.0))
        .with_y_axis(AxisSpec::new().with_range(0.0, 1.0));
    named.add_trace(TraceSpec::function("sin(x)").with_name("f(x) m"));
    named.legend.visible = true;
    let evaluated = evaluate_plot_default(&named).unwrap();
    assert_eq!(evaluated.traces[0].name.as_deref(), Some("f(x) m"));
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "f(x) m"
    )));
    assert!(!scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "sin(x)"
    )));

    let mut blank_name = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 1.0))
        .with_y_axis(AxisSpec::new().with_range(0.0, 1.0));
    blank_name.add_trace(TraceSpec::function("cos(x)").with_name("   "));
    blank_name.legend.visible = true;
    let evaluated = evaluate_plot_default(&blank_name).unwrap();
    assert_eq!(evaluated.traces[0].name.as_deref(), Some("cos(x)"));
}

#[test]
fn log_axis_skips_non_positive_samples_and_degree_function_round_trip() {
    let mut log_plot = Plot::xy().with_x_axis(
        AxisSpec::new()
            .with_range(1.0, 10.0)
            .with_scale(AxisScale::Log10),
    );
    log_plot.add_trace(TraceSpec::xy("[-1, 0, 1, 10]", "[0, 0, 0, 1]"));
    let evaluated = evaluate_plot_default(&log_plot).unwrap();
    let trace = &evaluated.traces[0];
    assert_eq!(trace.point_count, 2);
    assert!(trace.segments.iter().flatten().all(|p| p.x >= 1.0));

    let mut deg_plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_unit("deg").with_range(0.0, 360.0))
        .with_y_axis(AxisSpec::new().with_unit("deg"));
    deg_plot.add_trace(TraceSpec::function("x"));
    let evaluated = evaluate_plot_default(&deg_plot).unwrap();
    let points = &evaluated.traces[0].segments[0];
    let last = *points.last().unwrap();
    assert!(approx(last.x, 360.0, 1e-9));
    assert!(approx(last.y, 360.0, 1e-9));
}

/// An XY plot of `y` over `x` with axes through zero, as new plots have them.
fn through_zero(y: &str, from: f64, to: f64) -> Plot {
    let mut plot = Plot::xy()
        .with_x_axis(
            AxisSpec::new()
                .with_range(from, to)
                .with_style(AxisStyle::Crossed),
        )
        .with_y_axis(AxisSpec::new().with_style(AxisStyle::Crossed));
    plot.add_trace(TraceSpec::function(y));
    plot
}

fn arrowheads(scene: &PlotScene) -> usize {
    let is_head =
        |op: &&PlotDrawOp| matches!(op, PlotDrawOp::Polygon { points, .. } if points.len() == 3);
    scene.ops.iter().filter(is_head).count()
}

/// The bold axis lines of a scene.
fn axis_lines(scene: &PlotScene) -> Vec<(Point, Point)> {
    let bold = |op: &PlotDrawOp| match op {
        PlotDrawOp::Line { from, to, stroke } if stroke.thickness > 1.5 => Some((*from, *to)),
        _ => None,
    };
    scene.ops.iter().filter_map(bold).collect()
}

#[test]
fn default_axes_are_two_bold_lines_with_an_arrowhead_each() {
    let scene = render_plot_default(&through_zero("sin(x)", -10.0, 10.0)).unwrap();
    let area = scene.plot_area;
    let lines = axis_lines(&scene);
    assert_eq!(lines.len(), 2);
    assert_eq!(arrowheads(&scene), 2);
    let framed = |op: &PlotDrawOp| {
        matches!(
            op,
            PlotDrawOp::Rect {
                stroke: Some(_),
                ..
            }
        )
    };
    assert!(!scene.ops.iter().any(framed), "no box");
    let middle = Point::new(area.x + area.width * 0.5, area.y + area.height * 0.5);
    assert!((lines[0].0.y - middle.y).abs() < 1e-6, "x axis at y = 0");
    assert!((lines[1].0.x - middle.x).abs() < 1e-6, "y axis at x = 0");
    // The arrows point to larger values.
    for op in &scene.ops {
        if let PlotDrawOp::Polygon { points, .. } = op {
            let tip = points[0];
            assert!(tip.x > area.right() || tip.y < area.top(), "{tip:?}");
        }
    }
}

#[test]
fn axis_sits_at_the_edge_when_zero_is_out_of_range() {
    let scene = render_plot_default(&through_zero("x + 100", 5.0, 10.0)).unwrap();
    let area = scene.plot_area;
    let lines = axis_lines(&scene);
    assert_eq!(lines[0].0.y, area.bottom());
    assert_eq!(lines[1].0.x, area.left());
    assert_eq!(arrowheads(&scene), 2);
}

#[test]
fn poles_do_not_ruin_the_automatic_range() {
    for (y, largest) in [
        ("sin(x)/x^2", 5.0),
        ("tan(x)", 5.0),
        ("1/x", 5.0),
        ("1/(x-sqrt(2))", 5.0),
        ("1/x^2", 10.0),
    ] {
        let plot = evaluate_plot_default(&through_zero(y, -10.0, 10.0)).unwrap();
        let axis = &plot.y_axes[0];
        assert!(axis.max <= largest && axis.min >= -largest, "{y}: {axis:?}");
        assert!(axis.max >= 1.0, "{y}: {axis:?}");
    }
    let plot = evaluate_plot_default(&through_zero("1/x", 0.0, 10.0)).unwrap();
    assert!((2.0..20.0).contains(&plot.y_axes[0].max));
}

#[test]
fn ordinary_curves_keep_their_whole_range() {
    for (y, low, high) in [
        ("sin(x)", -1.0, 1.0),
        ("x^2", 0.0, 100.0),
        ("e^x", 0.0, 22026.0),
        ("exp(-100*x^2)", 0.0, 1.0),
        ("floor(x)", -10.0, 10.0),
    ] {
        let plot = evaluate_plot_default(&through_zero(y, -10.0, 10.0)).unwrap();
        let axis = &plot.y_axes[0];
        assert!(
            axis.min <= low + 1e-3 && axis.max >= high * 0.999,
            "{y}: {axis:?}"
        );
    }
    let plot = evaluate_plot_default(&through_zero("sin(x)", -10.0, 10.0)).unwrap();
    assert_eq!((plot.y_axes[0].min, plot.y_axes[0].max), (-1.0, 1.0));
}

#[test]
fn curves_are_not_joined_across_a_jump() {
    let pieces = |y: &str, from, to| {
        let plot = evaluate_plot_default(&through_zero(y, from, to)).unwrap();
        plot.traces[0].segments.len()
    };
    // tan has poles at ±π/2, ±3π/2 and ±5π/2 between -10 and 10.
    assert_eq!(pieces("tan(x)", -10.0, 10.0), 6 + 1);
    assert_eq!(pieces("1/x", -10.0, 10.0), 2);
    assert_eq!(pieces("floor(x)", -9.5, 9.5), 20);
    // Steep is not a jump.
    assert_eq!(pieces("atan(5000*x)", -10.0, 10.0), 1);
    assert_eq!(pieces("sqrt(abs(x))", -10.0, 10.0), 1);
}

fn matrix_plot(x: &str, y: &str, style: TraceStyle) -> Plot {
    let mut plot = Plot::xy();
    plot.add_trace(TraceSpec::xy(x, y).with_style(style));
    plot
}

fn lines(scene: &PlotScene, color: Color) -> Vec<(Point, Point)> {
    scene
        .ops
        .iter()
        .filter_map(|op| match op {
            PlotDrawOp::Line { from, to, stroke } if stroke.color == color => Some((*from, *to)),
            _ => None,
        })
        .collect()
}

fn bars(scene: &PlotScene) -> Vec<Rect> {
    scene
        .ops
        .iter()
        .filter_map(|op| match op {
            PlotDrawOp::Bar { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect()
}

fn texts(scene: &PlotScene) -> Vec<String> {
    scene
        .ops
        .iter()
        .filter_map(|op| match op {
            PlotDrawOp::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn columns_stand_on_zero_and_bars_start_at_it() {
    let columns =
        render_plot_default(&matrix_plot("[1, 2, 3]", "[2, -1, 4]", TraceStyle::Column)).unwrap();
    let rects = bars(&columns);
    assert_eq!(rects.len(), 3);
    assert!(approx(rects[0].bottom(), rects[1].top(), 1e-6));
    assert!(rects[2].height > rects[0].height);

    let horizontal =
        render_plot_default(&matrix_plot("[2, -1, 4]", "[1, 2, 3]", TraceStyle::Bar)).unwrap();
    let rects = bars(&horizontal);
    assert_eq!(rects.len(), 3);
    assert!(approx(rects[0].left(), rects[1].right(), 1e-6));
    assert!(rects[2].width > rects[0].width);
    assert!(
        rects[2].bottom() < rects[0].top(),
        "larger y values are higher up"
    );
}

#[test]
fn columns_of_several_traces_stand_side_by_side() {
    let mut plot = matrix_plot("[1, 2, 3]", "[2, 3, 4]", TraceStyle::Column);
    plot.add_trace(TraceSpec::xy("[1, 2, 3]", "[1, 2, 3]").with_style(TraceStyle::Column));
    let rects = bars(&render_plot_default(&plot).unwrap());
    assert_eq!(rects.len(), 6);
    for (left, right) in rects[..3].iter().zip(&rects[3..]) {
        assert!(left.right() <= right.left() + 1e-9);
        assert!(right.left() - left.right() < left.width);
    }
    assert!(rects[3].right() < rects[1].left());
}

#[test]
fn error_bars_join_both_values_of_a_row() {
    let plot = matrix_plot("[1, 2, 3]", "[1, 2; 2, 4; 3, 5]", TraceStyle::Error);
    let color = plot.traces[0].color;
    let scene = render_plot_default(&plot).unwrap();
    let drawn = lines(&scene, color);
    // One line and two caps for each row.
    assert_eq!(drawn.len(), 9);
    let upright = drawn.iter().filter(|(a, b)| approx(a.x, b.x, 1e-9));
    assert_eq!(upright.count(), 3);

    let wrong = matrix_plot("[1, 2, 3]", "[1, 2, 3]", TraceStyle::Error);
    let error = render_plot_default(&wrong).unwrap_err();
    assert!(matches!(error, PlotError::TooFewValues { .. }), "{error}");
}

#[test]
fn error_bars_line_up_with_the_columns_of_the_same_measurement() {
    let mut plot = Plot::xy();
    for (mean, spread) in [("[2, 3]", "[1, 3; 2, 4]"), ("[4, 5]", "[3, 5; 4, 6]")] {
        plot.add_trace(TraceSpec::xy("[1, 2]", mean).with_style(TraceStyle::Column));
        plot.add_trace(
            TraceSpec::xy("[1, 2]", spread)
                .with_style(TraceStyle::Error)
                .with_color(Color::RED),
        );
    }
    let scene = render_plot_default(&plot).unwrap();
    let columns = bars(&scene);
    let mut upright: Vec<f64> = lines(&scene, Color::RED)
        .iter()
        .filter(|(a, b)| approx(a.x, b.x, 1e-9))
        .map(|(a, _)| a.x)
        .collect();
    let mut middles: Vec<f64> = columns.iter().map(|r| r.left() + r.width * 0.5).collect();
    upright.sort_by(f64::total_cmp);
    middles.sort_by(f64::total_cmp);
    assert_eq!(upright.len(), 4);
    for (error, column) in upright.iter().zip(&middles) {
        assert!(
            (error - column).abs() < columns[0].width * 0.1,
            "{error} {column}"
        );
    }
}

#[test]
fn a_box_shows_quartiles_whiskers_and_outliers() {
    let plot = matrix_plot(
        "[1, 2]",
        "[3, 4, 6, 1, 8, 11, 11; 2, 5, 7, 1, 9, 12, 13]",
        TraceStyle::Box,
    );
    let scene = render_plot_default(&plot).unwrap();
    let outliers: Vec<Point> = scene
        .ops
        .iter()
        .filter_map(|op| match op {
            PlotDrawOp::Point { center, symbol, .. } => {
                assert_eq!(*symbol, SymbolKind::HollowCircle);
                Some(*center)
            }
            _ => None,
        })
        .collect();
    assert_eq!(outliers.len(), 4);
    assert!(approx(outliers[0].y, outliers[1].y, 1e-9));
    assert!(
        outliers[0].x < outliers[1].x,
        "equal outliers are side by side"
    );
    assert!(approx(outliers[2].x, outliers[3].x, 1e-9));
    let filled = scene.ops.iter().filter(|op| {
        matches!(op, PlotDrawOp::Rect { fill: Some(fill), stroke: Some(_), .. } if fill.a < 255)
    });
    assert_eq!(filled.count(), 2);
    // Two whiskers with an end each, and the median, for every box.
    assert_eq!(lines(&scene, plot.traces[0].color).len(), 10);
}

#[test]
fn effects_and_waterfalls_draw_a_line_for_each_row_or_column() {
    let effects = evaluate_plot_default(&matrix_plot(
        "[1, 2, 3]",
        "[1, 2; 5, 4; 3, 3]",
        TraceStyle::Effects,
    ))
    .unwrap();
    let segments = &effects.traces[0].segments;
    assert_eq!(segments.len(), 3);
    assert!(approx(segments[1][0].x, 1.75, 1e-9) && approx(segments[1][1].x, 2.25, 1e-9));
    assert!(approx(segments[1][0].y, 5.0, 1e-9) && approx(segments[1][1].y, 4.0, 1e-9));

    for style in [TraceStyle::Waterfall, TraceStyle::Lines] {
        let sets =
            evaluate_plot_default(&matrix_plot("[1, 2, 3]", "[1, 2; 5, 4; 3, 3]", style)).unwrap();
        let segments = &sets.traces[0].segments;
        assert_eq!(segments.len(), 2, "{style:?}");
        assert_eq!(
            segments[1].iter().map(|p| p.y).collect::<Vec<_>>(),
            [2.0, 4.0, 3.0]
        );
    }
}

#[test]
fn texts_name_the_places_on_an_axis() {
    let plot = matrix_plot(
        r#"["Steel", "Copper", "Oak"]"#,
        "[210, 120, 11]",
        TraceStyle::Column,
    );
    let scene = render_plot_default(&plot).unwrap();
    let written = texts(&scene);
    for name in ["Steel", "Copper", "Oak"] {
        assert!(written.iter().any(|text| text == name), "{written:?}");
    }
    let crowded = PlotLayoutOptions {
        width: 160.0,
        ..PlotLayoutOptions::default()
    };
    let long = matrix_plot(
        r#"["Structural steel", "Cold drawn copper", "European oak"]"#,
        "[210, 120, 11]",
        TraceStyle::Column,
    );
    let written = texts(&layout_plot(&evaluate_plot_default(&long).unwrap(), &crowded).unwrap());
    assert!(
        written.iter().any(|text| text.ends_with('…')),
        "{written:?}"
    );
}

#[test]
fn a_trace_can_hide_its_line_and_a_single_point_stays_visible() {
    let mut plot = Plot::xy();
    plot.add_trace(TraceSpec::xy("[0, 1, 2]", "[0, 1, 4]").scatter(SymbolKind::HollowStar));
    let scene = render_plot_default(&plot).unwrap();
    assert!(
        !scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Polyline { .. }))
    );

    let single = render_plot_default(&matrix_plot("[1]", "[2]", TraceStyle::Lines)).unwrap();
    assert!(single.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Point {
            symbol: SymbolKind::Cross,
            ..
        }
    )));
}

#[test]
fn a_function_uses_the_chosen_number_of_points() {
    let mut plot = Plot::xy().with_x_axis(AxisSpec::new().with_range(0.0, 10.0));
    plot.add_trace(TraceSpec::function("sin(x)").with_points(12));
    let evaluated = evaluate_plot_default(&plot).unwrap();
    assert_eq!(evaluated.traces[0].point_count, 12);
}

#[test]
fn ticks_and_their_values_can_be_hidden_and_formatted() {
    let plain = matrix_plot("[0, 1, 2]", "[0, 1000, 4000]", TraceStyle::Lines);
    let count = |plot: &Plot| {
        let scene = render_plot_default(plot).unwrap();
        (
            lines(&scene, Color::BLACK).len(),
            texts(&scene),
            scene.plot_area,
        )
    };
    let (marks, values, area) = count(&plain);

    let mut hidden = plain.clone();
    hidden.y_axes[0].show_tick_values = false;
    let (_, fewer, wider) = count(&hidden);
    assert!(fewer.len() < values.len());
    assert!(
        wider.width > area.width,
        "the plot uses the room of the values"
    );
    hidden.y_axes[0].show_ticks = false;
    assert!(count(&hidden).0 < marks);

    let mut written = plain.clone();
    written.y_axes[0].tick_format = TickFormat::Scientific;
    written.y_axes[0].tick_decimals = Some(2);
    let (_, values, _) = count(&written);
    assert!(values.iter().any(|text| text == "2.00·10³"), "{values:?}");
}

/// Points of a trace, one list for each line.
fn lines_of(statements: &[&str], trace: TraceSpec) -> Result<Vec<Vec<(f64, f64)>>, String> {
    let mut env = Environment::new();
    for statement in statements {
        env.exec(&parse_statement(statement).unwrap()).unwrap();
    }
    let mut plot = Plot::xy();
    plot.add_trace(trace);
    let evaluated = evaluate_plot_with_env(&plot, &env, &PlotLimits::default())
        .map_err(|error| error.to_string())?;
    let points = |segment: &Vec<mathcrab_plot::PlotPoint>| {
        let round = |value: f64| (value * 1e9).round() / 1e9;
        segment.iter().map(|p| (round(p.x), round(p.y))).collect()
    };
    Ok(evaluated.traces[0].segments.iter().map(points).collect())
}

#[test]
fn each_value_of_a_range_variable_gives_a_point() {
    let data = ["k := 0..3", "v := [5; 6; 8; 1]", "w := [1; 2; 3]"];
    for (trace, expected) in [
        (
            TraceSpec::xy("k", "v[k]"),
            vec![(0.0, 5.0), (1.0, 6.0), (2.0, 8.0), (3.0, 1.0)],
        ),
        (
            TraceSpec::xy("k/2", "k^2"),
            vec![(0.0, 0.0), (0.5, 1.0), (1.0, 4.0), (1.5, 9.0)],
        ),
        (
            TraceSpec::xy("v[k]", "-k"),
            vec![(5.0, 0.0), (6.0, -1.0), (8.0, -2.0), (1.0, -3.0)],
        ),
        // Without x, over the range variable or the indices of a vector.
        (
            TraceSpec::function("v[k]"),
            vec![(0.0, 5.0), (1.0, 6.0), (2.0, 8.0), (3.0, 1.0)],
        ),
        (
            TraceSpec::function("w"),
            vec![(0.0, 1.0), (1.0, 2.0), (2.0, 3.0)],
        ),
    ] {
        let found = lines_of(&data, trace).unwrap();
        assert_eq!(found, [expected]);
    }
}

#[test]
fn a_second_range_variable_gives_more_lines() {
    let found = lines_of(
        &["x := 0, 0.5 .. 1", "n := 1..2"],
        TraceSpec::xy("x", "n*x"),
    );
    assert_eq!(
        found.unwrap(),
        [
            [(0.0, 0.0), (0.5, 0.5), (1.0, 1.0)],
            [(0.0, 0.0), (0.5, 1.0), (1.0, 2.0)],
        ]
    );
    let found = lines_of(&["x := -1..1"], TraceSpec::xy("x", "1/x"));
    assert_eq!(found.unwrap(), [[(-1.0, -1.0)], [(1.0, 1.0)]]);
}

#[test]
fn a_plot_names_the_variable_that_is_undefined() {
    for trace in [
        TraceSpec::xy("w", "other"),
        TraceSpec::xy("k", "other"),
        TraceSpec::xy("other", "w"),
        TraceSpec::xy("k", "other*k"),
    ] {
        let error = lines_of(&["k := 0..2", "w := [1; 2; 3]"], trace).unwrap_err();
        assert!(error.contains("other"), "{error}");
    }
}

#[test]
fn polar_traces_run_over_range_variables() {
    let mut env = Environment::new();
    env.exec(&parse_statement("a := 0..5").unwrap()).unwrap();
    let mut plot = Plot::polar();
    plot.add_trace(TraceSpec::polar_xy("1 + a", "a"));
    let evaluated = evaluate_plot_with_env(&plot, &env, &PlotLimits::default()).unwrap();
    assert_eq!(evaluated.traces[0].segments[0].len(), 6);
}

#[test]
fn long_data_is_read_completely_and_drawn_with_the_points_that_are_seen() {
    let count = 100_000;
    // One value far from the others must stay visible.
    let peak = 54_321;
    let value = |index: usize| {
        if index == peak {
            9.0
        } else {
            (index as f64 * 0.01).sin()
        }
    };
    let numbers = |of: &dyn Fn(usize) -> f64| {
        Value::vector(
            (0..count)
                .map(|index| Value::Number(Number::real(of(index)).unwrap()))
                .collect(),
        )
        .unwrap()
    };
    let mut env = Environment::new();
    env.define("xs", numbers(&|index| index as f64));
    env.define("ys", numbers(&value));
    let mut plot = Plot::xy();
    plot.add_trace(TraceSpec::xy("xs", "ys"));
    let evaluated = evaluate_plot_with_env(&plot, &env, &PlotLimits::default()).unwrap();
    let points: usize = evaluated.traces[0].segments.iter().map(Vec::len).sum();
    assert_eq!(points, count);

    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    let line: Vec<Point> = (scene.ops.iter())
        .filter_map(|op| match op {
            PlotDrawOp::Polyline { points, .. } if points.len() > 100 => Some(points.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!((1_000..12_000).contains(&line.len()), "{}", line.len());
    let top = line.iter().map(|point| point.y).fold(f64::MAX, f64::min);
    let usual = line.iter().filter(|point| point.y < top + 50.0).count();
    assert!((1..=2).contains(&usual), "{usual}");
}

#[test]
fn legend_below_reserves_a_margin_clear_of_the_x_axis_and_tick_labels() {
    let mut plot = Plot::xy()
        .with_x_axis(AxisSpec::new().with_range(0.0, 10.0).with_label("x"))
        .with_y_axis(AxisSpec::new().with_range(0.0, 1.0));
    plot.add_trace(
        TraceSpec::function("x / 10")
            .with_name("first trace")
            .with_color(Color::BLUE),
    );
    plot.add_trace(
        TraceSpec::function("x / 20")
            .with_name("second trace")
            .with_color(Color::RED),
    );
    plot.legend.visible = true;
    assert_eq!(plot.legend.position, LegendPosition::Below);
    let scene = render_plot_default(&plot).unwrap();
    let legend_rect = scene
        .ops
        .iter()
        .find_map(|op| match op {
            PlotDrawOp::Rect {
                rect,
                stroke: Some(_),
                ..
            } if rect.y > scene.plot_area.bottom() => Some(*rect),
            _ => None,
        })
        .expect("legend box below the x axis");
    assert!(
        legend_rect.top() >= scene.plot_area.bottom() + 10.0,
        "legend {legend_rect:?} must clear the x-axis/tick labels below {:?}",
        scene.plot_area
    );
    for text in scene.ops.iter().filter_map(|op| match op {
        PlotDrawOp::Text { position, text, .. }
            if text != "first trace" && text != "second trace" =>
        {
            Some((position.y, text))
        }
        _ => None,
    }) {
        assert!(
            text.0 < legend_rect.top(),
            "axis text {text:?} overlaps the below legend"
        );
    }
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { position, text, .. }
            if text == "first trace" && position.y > legend_rect.top()
    )));
}
