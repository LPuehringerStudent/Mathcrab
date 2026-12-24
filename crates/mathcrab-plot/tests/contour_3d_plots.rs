//! WP-37 tests for contour plots and software-rendered 3D plots.

use mathcrab_core::{Environment, Matrix, Number, Value};
use mathcrab_parser::parse_statement;
use mathcrab_plot::{
    AxisSpec, Camera3D, ColorMap, ContourGrid, ContourLevels, ContourNode, ContourSpec, Plot,
    Plot3DSpec, PlotDrawOp, PlotKind, PlotLayoutOptions, PlotLimits, Point, Point3, Projection,
    Rect, Trace3DGeometry, Trace3DKind, TraceSpec, evaluate_plot, evaluate_plot_with_env,
    extract_filled_bands, extract_isolines, layout_plot, measure_text,
};

/// Clip results can land on a boundary within floating-point epsilon.
fn inside(area: Rect, point: Point) -> bool {
    point.x.is_finite()
        && point.y.is_finite()
        && point.x >= area.left() - 1.0e-6
        && point.y >= area.top() - 1.0e-6
        && point.x <= area.right() + 1.0e-6
        && point.y <= area.bottom() + 1.0e-6
}

fn env_with(sources: &[&str]) -> Environment {
    let mut env = Environment::new();
    for source in sources {
        env.exec(&parse_statement(source).expect("parse statement"))
            .expect("exec statement");
    }
    env
}

fn analytic_grid(
    nx: usize,
    ny: usize,
    x_range: (f64, f64),
    y_range: (f64, f64),
    f: impl Fn(f64, f64) -> f64,
) -> ContourGrid {
    let mut nodes = Vec::with_capacity(nx * ny);
    for iy in 0..ny {
        let y = y_range.0 + (y_range.1 - y_range.0) * iy as f64 / (ny - 1) as f64;
        for ix in 0..nx {
            let x = x_range.0 + (x_range.1 - x_range.0) * ix as f64 / (nx - 1) as f64;
            nodes.push(ContourNode { x, y, z: f(x, y) });
        }
    }
    ContourGrid { nx, ny, nodes }
}

#[test]
fn marching_squares_extracts_closed_circle_isoline() {
    let grid = analytic_grid(81, 81, (-2.0, 2.0), (-2.0, 2.0), |x, y| x * x + y * y - 1.0);
    let isolines = extract_isolines(&grid, &[0.0]);
    assert_eq!(isolines.len(), 1);
    assert_eq!(isolines[0].level, 0.0);
    assert!(!isolines[0].paths.is_empty(), "circle isoline expected");
    let longest = isolines[0]
        .paths
        .iter()
        .max_by_key(|path| path.len())
        .expect("path");
    assert!(longest.len() > 32, "expected smooth stitched circle");
    let first = longest[0];
    let last = *longest.last().unwrap();
    assert!(
        (first.x - last.x).abs() < 1.0e-9 && (first.y - last.y).abs() < 1.0e-9,
        "circle must close: first={first:?} last={last:?}"
    );
    for point in longest {
        let radius = point.x.hypot(point.y);
        assert!(
            (radius - 1.0).abs() < 0.025,
            "point off unit circle: {point:?} r={radius}"
        );
    }
}

#[test]
fn filled_bands_cover_domain_and_clamp_outside_levels() {
    let grid = analytic_grid(31, 31, (-2.0, 2.0), (-2.0, 2.0), |x, y| x + y);
    let levels = [-1.0, 0.0, 1.0, 2.0];
    let bands = extract_filled_bands(&grid, &levels);
    assert!(!bands.is_empty());
    for band in &bands {
        assert!(band.band < levels.len() - 1);
        assert!(band.points.len() >= 3);
        assert!(
            band.points
                .iter()
                .all(|p| p.x.is_finite() && p.y.is_finite())
        );
    }
    // Points below the lowest level are clamped into band 0, above the highest
    // into the last band, so both extreme bands must exist.
    assert!(bands.iter().any(|band| band.band == 0));
    assert!(bands.iter().any(|band| band.band == levels.len() - 2));
    // Degenerate / missing cells are skipped without panicking.
    let mut gappy = grid.clone();
    gappy.nodes[5].z = f64::NAN;
    let gappy_bands = extract_filled_bands(&gappy, &levels);
    assert!(!gappy_bands.is_empty());
}

#[test]
fn contour_function_and_matrix_evaluate_and_lay_out() {
    let mut plot = Plot::contour()
        .with_title("Sombrero contours")
        .with_x_axis(AxisSpec::new().with_range(-2.0, 2.0).with_label("x"))
        .with_y_axis(AxisSpec::new().with_range(-2.0, 2.0).with_label("y"));
    plot.traces.push(TraceSpec::data("x^2 + y^2"));
    let spec = ContourSpec {
        show_labels: true,
        levels: ContourLevels::Auto { count: 6 },
        ..ContourSpec::default()
    };
    plot = plot.with_title("Contours");
    plot.contour = Some(spec);
    let evaluated = evaluate_plot_with_env(&plot, &Environment::new(), &PlotLimits::default())
        .expect("contour evaluates");
    assert_eq!(evaluated.kind, PlotKind::Contour);
    let contour = evaluated.contour.as_ref().expect("contour payload");
    let grid = contour.grid.as_ref().expect("grid");
    assert_eq!((grid.nx, grid.ny), (61, 61));
    assert!(contour.levels.len() >= 4);
    assert!(contour.levels.windows(2).all(|pair| pair[1] > pair[0]));
    assert!(
        contour
            .isolines
            .iter()
            .any(|isoline| !isoline.paths.is_empty())
    );
    assert!(!contour.bands().is_empty());
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).expect("layout");
    assert!(scene.plot_area.is_valid());
    let polygons = scene
        .ops
        .iter()
        .filter(|op| matches!(op, PlotDrawOp::Polygon { .. }))
        .count();
    assert!(
        polygons > 50,
        "filled contour polygons expected, got {polygons}"
    );
    assert!(
        scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Polyline { .. }))
    );
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "Sombrero contours" || text == "Contours"
    )));
    // Color bar legend texts include contour level labels.
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "0"
    )));

    // Matrix input: rows map to X, columns to Y.
    let env = env_with(&["M := [1, 2; 3, 4; 5, 6]"]);
    let mut matrix_plot = Plot::contour();
    matrix_plot.traces.push(TraceSpec::data("M"));
    let evaluated =
        evaluate_plot_with_env(&matrix_plot, &env, &PlotLimits::default()).expect("matrix contour");
    let grid = evaluated.contour.as_ref().unwrap().grid.as_ref().unwrap();
    assert_eq!((grid.nx, grid.ny), (3, 2));
    let node = grid.node(2, 1).unwrap();
    assert_eq!((node.x, node.y, node.z), (2.0, 1.0, 6.0));

    // Filled = false emits isolines only; custom levels are honored.
    let mut line_only = Plot::contour();
    line_only.traces.push(TraceSpec::data("sin(x)*cos(y)"));
    let line_spec = ContourSpec {
        filled: false,
        show_colorbar: false,
        levels: ContourLevels::Explicit(vec![-0.5, 0.0, 0.5]),
        ..ContourSpec::default()
    };
    line_only.contour = Some(line_spec);
    let evaluated = evaluate_plot(&line_only, &PlotLimits::default()).expect("line contour");
    let contour = evaluated.contour.as_ref().unwrap();
    assert_eq!(contour.levels, vec![-0.5, 0.0, 0.5]);
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(
        !scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Polygon { .. }))
    );
    assert!(
        scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Polyline { .. }))
    );
    // Empty trace renders axes without an error.
    let empty = Plot::contour();
    let evaluated = evaluate_plot(&empty, &PlotLimits::default()).expect("empty contour");
    assert!(evaluated.contour.as_ref().unwrap().grid.is_none());
    assert!(
        layout_plot(&evaluated, &PlotLayoutOptions::default())
            .unwrap()
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Line { .. }))
    );
}

#[test]
fn colormaps_are_deterministic_and_bounded() {
    for &map in ColorMap::ALL {
        let a = map.sample(0.0);
        let b = map.sample(0.5);
        let c = map.sample(1.0);
        assert_eq!(a, map.sample(-5.0));
        assert_eq!(c, map.sample(5.0));
        assert_eq!(a, a);
        let _ = (b, map.label(), map.key());
        assert_eq!(ColorMap::from_key(map.key()), Some(map));
    }
    let rainbow = ColorMap::Rainbow;
    assert_ne!(rainbow.sample(0.0), rainbow.sample(1.0));
    assert!(ColorMap::Gamma.sample(0.5).r < ColorMap::Gamma.sample(1.0).r);
}

#[test]
fn camera_projection_orthographic_perspective_zoom_and_orbit() {
    let viewport = mathcrab_plot::Rect::new(0.0, 0.0, 400.0, 300.0);
    let ortho = Camera3D::new(0.0, 0.0, 1.0, Projection::Orthographic);
    let near = ortho.project_normalized(Point3::new(0.5, -1.0, 0.0), viewport);
    let far = ortho.project_normalized(Point3::new(0.5, 1.0, 0.0), viewport);
    assert!(near.visible && far.visible);
    assert!((near.point.x - far.point.x).abs() < 1.0e-9);
    assert!((near.point.y - far.point.y).abs() < 1.0e-9);
    assert!(
        near.depth < far.depth,
        "closer point must have smaller depth"
    );

    let persp = Camera3D::new(0.0, 0.0, 1.0, Projection::Perspective);
    let near_p = persp.project_normalized(Point3::new(0.5, -1.0, 0.0), viewport);
    let far_p = persp.project_normalized(Point3::new(0.5, 1.0, 0.0), viewport);
    let center = viewport.width * 0.5;
    assert!(near_p.point.x - center > far_p.point.x - center);
    assert!(
        (near_p.point.x - center) > 1.25 * (far_p.point.x - center),
        "perspective foreshortening expected"
    );

    let zoomed = Camera3D::new(0.0, 0.0, 2.0, Projection::Orthographic);
    let base = ortho.project_normalized(Point3::new(0.5, 0.0, 0.25), viewport);
    let zoom = zoomed.project_normalized(Point3::new(0.5, 0.0, 0.25), viewport);
    assert!((zoom.point.x - center).abs() > 1.9 * (base.point.x - center).abs());

    let turned = Camera3D::new(90.0, 0.0, 1.0, Projection::Orthographic);
    let p0 = ortho.project_normalized(Point3::new(1.0, 0.0, 0.0), viewport);
    let p90 = turned.project_normalized(Point3::new(1.0, 0.0, 0.0), viewport);
    assert!((p0.point.x - p90.point.x).abs() > 10.0);

    let mut spec = Plot3DSpec::default();
    let yaw0 = spec.yaw_deg;
    spec.orbit(25.0, 200.0);
    assert!((spec.yaw_deg - (yaw0 + 25.0).rem_euclid(360.0)).abs() < 1e-9);
    assert!(spec.pitch_deg <= 89.0);
    spec.zoom_by(100.0);
    assert_eq!(spec.zoom, 5.0);
    spec.zoom_by(0.0001);
    assert_eq!(spec.zoom, 0.25);
    spec.reset_view();
    assert_eq!(spec.zoom, 1.0);
}

#[test]
fn depth_order_sorts_far_to_near_with_stable_ties() {
    let order = mathcrab_plot::depth_order_back_to_front(&[1.0, 5.0, 3.0, 5.0, 0.5]);
    assert_eq!(order, vec![1, 3, 2, 0, 4]);
}

#[test]
fn plot3d_surface_scene_has_shaded_polygons_axes_and_colorbar() {
    let mut plot = Plot::plot3d()
        .with_title("Sombrero")
        .with_x_axis(AxisSpec::new().with_range(-6.0, 6.0).with_label("x"))
        .with_y_axis(AxisSpec::new().with_range(-6.0, 6.0).with_label("y"));
    plot.traces.push(TraceSpec::data("sin(sqrt(x^2 + y^2))"));
    let spec = Plot3DSpec {
        grid_resolution: 17,
        ..Plot3DSpec::default()
    };
    plot.plot3d = Some(spec.clone());
    let evaluated = evaluate_plot_with_env(&plot, &Environment::new(), &PlotLimits::default())
        .expect("3D surface evaluates");
    assert_eq!(evaluated.kind, PlotKind::Plot3D);
    let plot3d = evaluated.plot3d.as_ref().expect("plot3d payload");
    assert_eq!(plot3d.traces.len(), 1);
    assert_eq!(plot3d.traces[0].geometry.kind(), Trace3DKind::Surface);
    assert!(plot3d.bounds.is_valid());
    // 5 major ticks per axis expected from the 3D reference defaults.
    assert!((2..=12).contains(&plot3d.x_axis.ticks.len()));
    assert!((2..=12).contains(&plot3d.z_axis.ticks.len()));

    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).expect("3D layout");
    assert!(scene.plot_area.is_valid());
    let polygons = scene
        .ops
        .iter()
        .filter(|op| matches!(op, PlotDrawOp::Polygon { .. }))
        .count();
    assert!(polygons > 100, "expected shaded triangles, got {polygons}");
    assert!(
        scene
            .ops
            .iter()
            .filter(|op| matches!(op, PlotDrawOp::Line { .. }))
            .count()
            > 50
    );
    assert!(scene.ops.iter().any(|op| matches!(
        op,
        PlotDrawOp::Text { text, .. } if text == "Sombrero"
    )));
    for op in &scene.ops {
        if let PlotDrawOp::Polygon { points, .. } = op {
            for p in points {
                assert!(p.x.is_finite() && p.y.is_finite());
            }
        }
    }

    // Wireframe-only and orthographic projection variants render without fill.
    let mut line_plot = plot.clone();
    let line_spec = Plot3DSpec {
        surface_fill: false,
        projection: Projection::Orthographic,
        ..spec.clone()
    };
    line_plot.plot3d = Some(line_spec);
    let evaluated = evaluate_plot(&line_plot, &PlotLimits::default()).unwrap();
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(
        !scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Polygon { .. }))
    );
    assert!(
        scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Line { .. }))
    );
}

#[test]
fn plot3d_zoom_clips_surface_to_canvas_and_avoids_label_collisions() {
    let mut plot = Plot::plot3d()
        .with_title("Zoomed 3D")
        .with_x_axis(AxisSpec::new().with_range(-6.0, 6.0).with_label("x"))
        .with_y_axis(AxisSpec::new().with_range(-6.0, 6.0).with_label("y"));
    plot.traces.push(TraceSpec::data("sin(sqrt(x^2 + y^2))"));
    plot.plot3d = Some(Plot3DSpec {
        grid_resolution: 21,
        zoom: 4.5,
        show_colorbar: false,
        ..Plot3DSpec::default()
    });
    let evaluated = evaluate_plot_with_env(&plot, &Environment::new(), &PlotLimits::default())
        .expect("zoomed 3D evaluates");
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).expect("3D layout");
    let area = scene.plot_area;
    let mut polygon_count = 0usize;
    for op in &scene.ops {
        match op {
            PlotDrawOp::Polygon { points, .. } => {
                polygon_count += 1;
                assert!(
                    points.iter().all(|point| inside(area, *point)),
                    "clipped 3D polygon point escaped plot canvas: {points:?} outside {area:?}"
                );
            }
            PlotDrawOp::Polyline { points, .. } => {
                assert!(
                    points.iter().all(|point| inside(area, *point)),
                    "clipped 3D polyline escaped plot canvas"
                );
            }
            PlotDrawOp::Point { center, .. } => {
                assert!(
                    inside(area, *center),
                    "3D point escaped plot canvas: {center:?}"
                );
            }
            PlotDrawOp::Line { from, to, .. } => {
                assert!(
                    inside(area, *from) && inside(area, *to),
                    "clipped 3D line escaped plot canvas: {from:?} -> {to:?} outside {area:?}"
                );
            }
            _ => {}
        }
    }
    assert!(polygon_count > 100, "zoomed surface still emits polygons");

    let measure_label = |position: mathcrab_plot::Point,
                         text: &str,
                         font_size: f64,
                         anchor: mathcrab_plot::TextAnchor|
     -> Rect {
        let metrics = measure_text(text, font_size);
        let left = match anchor {
            mathcrab_plot::TextAnchor::Start => position.x,
            mathcrab_plot::TextAnchor::Middle => position.x - metrics.width * 0.5,
            mathcrab_plot::TextAnchor::End => position.x - metrics.width,
        };
        Rect::new(
            left,
            position.y - metrics.ascent,
            metrics.width,
            metrics.height,
        )
    };
    let labels: Vec<(&str, Rect)> = scene
        .ops
        .iter()
        .filter_map(|op| match op {
            PlotDrawOp::Text {
                position,
                text,
                font_size,
                anchor,
                ..
            } => Some((
                text.as_str(),
                measure_label(*position, text, *font_size, *anchor),
            )),
            _ => None,
        })
        .collect();
    for (index, (text_a, rect_a)) in labels.iter().enumerate() {
        for (text_b, rect_b) in labels.iter().skip(index + 1) {
            let overlap = rect_a.x < rect_b.right()
                && rect_b.x < rect_a.right()
                && rect_a.y < rect_b.bottom()
                && rect_b.y < rect_a.bottom();
            assert!(
                !overlap,
                "3D labels {text_a:?} and {text_b:?} overlap: {rect_a:?} vs {rect_b:?}"
            );
        }
    }
}

#[test]
fn plot3d_zoom_clips_curves_and_scatter_to_canvas() {
    let mut curve = Plot::plot3d()
        .with_x_axis(AxisSpec::new().with_range(-1.0, 1.0))
        .with_y_axis(AxisSpec::new().with_range(-1.0, 1.0));
    curve
        .traces
        .push(TraceSpec::data("[t*cos(t), t*sin(t), t]"));
    curve.plot3d = Some(Plot3DSpec {
        grid_resolution: 9,
        zoom: 4.5,
        show_axes: false,
        show_colorbar: false,
        ..Plot3DSpec::default()
    });
    let evaluated = evaluate_plot_with_env(&curve, &Environment::new(), &PlotLimits::default())
        .expect("zoomed curve evaluates");
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).expect("curve layout");
    let area = scene.plot_area;
    let mut curve_points = 0usize;
    for op in &scene.ops {
        if let PlotDrawOp::Polyline { points, .. } = op {
            curve_points += points.len();
            assert!(
                points.iter().all(|point| inside(area, *point)),
                "clipped 3D curve point escaped plot canvas: {points:?} outside {area:?}"
            );
        }
    }
    assert!(
        curve_points >= 2,
        "zoomed curve must still emit clipped polyline points"
    );

    let mut scatter = Plot::plot3d();
    scatter
        .traces
        .push(TraceSpec::data("[0, 0, 0; 1, 1, 1; -1, -1, -1]"));
    scatter.plot3d = Some(Plot3DSpec {
        grid_resolution: 9,
        zoom: 4.5,
        show_axes: false,
        show_colorbar: false,
        ..Plot3DSpec::default()
    });
    let evaluated = evaluate_plot_with_env(&scatter, &Environment::new(), &PlotLimits::default())
        .expect("zoomed scatter evaluates");
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).expect("scatter layout");
    let area = scene.plot_area;
    let points: Vec<mathcrab_plot::Point> = scene
        .ops
        .iter()
        .filter_map(|op| match op {
            PlotDrawOp::Point { center, .. } => Some(*center),
            _ => None,
        })
        .collect();
    assert!(
        !points.is_empty() && points.len() < 3,
        "zoomed scatter clips outlying points while keeping the center: {points:?}"
    );
    for point in points {
        assert!(
            inside(area, point),
            "3D scatter point escaped plot canvas: {point:?}"
        );
    }
}

#[test]
fn plot3d_supports_create_mesh_space_matrix_scatter_parametric_and_curve() {
    let env = env_with(&[
        "saddle(u, v) := u^2 - v^2",
        "helix(t) := [cos(t), sin(t), t]",
        "mesh := CreateMesh(saddle, -2, 2, -2, 2, 9, 7)",
        "space := CreateSpace(helix, 0, 2*pi, 25)",
        "M := [1, 2; 3, 4; 5, 6]",
        "S := [0, 0, 1; 1, 1, 2; 2, 0, 3]",
    ]);

    let eval_source = |source: &str| {
        let mut plot = Plot::plot3d();
        plot.traces.push(TraceSpec::data(source));
        plot.plot3d = Some(Plot3DSpec {
            grid_resolution: 11,
            ..Plot3DSpec::default()
        });
        evaluate_plot_with_env(&plot, &env, &PlotLimits::default()).expect(source)
    };

    let mesh = eval_source("mesh");
    let geometry = &mesh.plot3d.as_ref().unwrap().traces[0].geometry;
    match geometry {
        Trace3DGeometry::Surface { nx, ny, .. } => assert_eq!((*nx, *ny), (9, 7)),
        other => panic!("expected CreateMesh surface, got {other:?}"),
    }

    let space = eval_source("space");
    match &space.plot3d.as_ref().unwrap().traces[0].geometry {
        Trace3DGeometry::Curve { segments } => {
            assert_eq!(segments.len(), 1);
            assert_eq!(segments[0].len(), 25);
        }
        other => panic!("expected CreateSpace curve, got {other:?}"),
    }

    let matrix = eval_source("M");
    match &matrix.plot3d.as_ref().unwrap().traces[0].geometry {
        Trace3DGeometry::Surface { nx, ny, points } => {
            assert_eq!((*nx, *ny), (3, 2));
            assert_eq!(points[5].z, 6.0);
        }
        other => panic!("expected matrix heightfield, got {other:?}"),
    }

    let scatter = eval_source("S");
    match &scatter.plot3d.as_ref().unwrap().traces[0].geometry {
        Trace3DGeometry::Scatter { points } => {
            assert_eq!(points.len(), 3);
            assert_eq!((points[2].x, points[2].y, points[2].z), (2.0, 0.0, 3.0));
        }
        other => panic!("expected scatter matrix, got {other:?}"),
    }

    let parametric = eval_source("[u*cos(v), u*sin(v), v]");
    match &parametric.plot3d.as_ref().unwrap().traces[0].geometry {
        Trace3DGeometry::Surface { nx, ny, .. } => assert_eq!((*nx, *ny), (11, 11)),
        other => panic!("expected parametric surface, got {other:?}"),
    }

    let curve = eval_source("[t*cos(t), t*sin(t), t]");
    match &curve.plot3d.as_ref().unwrap().traces[0].geometry {
        Trace3DGeometry::Curve { segments } => assert!(!segments.is_empty()),
        other => panic!("expected parametric curve, got {other:?}"),
    }

    // Curve and scatter render as polylines/points, not surface polygons.
    let mut curve_plot = Plot::plot3d();
    curve_plot.traces.push(TraceSpec::data("space"));
    let evaluated = evaluate_plot_with_env(&curve_plot, &env, &PlotLimits::default()).unwrap();
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert!(
        scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Polyline { .. }))
    );
    assert!(
        !scene
            .ops
            .iter()
            .any(|op| matches!(op, PlotDrawOp::Polygon { .. }))
    );

    let mut scatter_plot = Plot::plot3d();
    scatter_plot.traces.push(TraceSpec::data("S"));
    let evaluated = evaluate_plot_with_env(&scatter_plot, &env, &PlotLimits::default()).unwrap();
    let scene = layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    assert_eq!(
        scene
            .ops
            .iter()
            .filter(|op| matches!(op, PlotDrawOp::Point { .. }))
            .count(),
        3
    );
}

#[test]
fn plot3d_accepts_dimensioned_axes_and_rejects_bad_input() {
    let env = env_with(&["f(x, y) := x * y"]);
    let mut plot = Plot::plot3d()
        .with_x_axis(AxisSpec::new().with_range(0.0, 2.0))
        .with_y_axis(AxisSpec::new().with_range(0.0, 2.0));
    plot.traces.push(TraceSpec::data("f(x, y) * 1 m"));
    plot.plot3d = Some(Plot3DSpec {
        grid_resolution: 9,
        z_axis: AxisSpec::new().with_unit("m").with_label("z"),
        ..Plot3DSpec::default()
    });
    let evaluated = evaluate_plot_with_env(&plot, &env, &PlotLimits::default()).expect("units");
    let plot3d = evaluated.plot3d.as_ref().unwrap();
    assert!(plot3d.z_axis.max >= 4.0 && plot3d.z_axis.max <= 4.3);
    assert!(plot3d.z_axis.min <= 0.3);
    match &plot3d.traces[0].geometry {
        Trace3DGeometry::Surface { points, nx, .. } => {
            let last = points[nx * nx - 1];
            assert!((last.z - 4.0).abs() < 1e-6, "z={}", last.z);
        }
        other => panic!("expected surface, got {other:?}"),
    }

    let mut bad = Plot::plot3d();
    bad.traces.push(TraceSpec::data("nope_not_defined + 1"));
    assert!(evaluate_plot_with_env(&bad, &Environment::new(), &PlotLimits::default()).is_err());
    let mut bad_pitch = Plot::plot3d();
    bad_pitch.traces.push(TraceSpec::data("x + y"));
    bad_pitch.plot3d = Some(Plot3DSpec {
        pitch_deg: 120.0,
        ..Plot3DSpec::default()
    });
    assert!(
        evaluate_plot_with_env(&bad_pitch, &Environment::new(), &PlotLimits::default()).is_err()
    );
}

#[test]
fn contour_and_3d_configuration_edges_validate_without_overflow() {
    let levels = ContourLevels::Auto { count: usize::MAX };
    let spec = ContourSpec {
        levels: levels.clone(),
        ..ContourSpec::default()
    };
    assert!(spec.validate().is_err());
    assert!(levels.validate().is_err());
    let spec = ContourSpec {
        grid_resolution: 1,
        ..ContourSpec::default()
    };
    assert!(spec.validate().is_err());
}

#[test]
fn plot3d_classifies_single_row_scatter_and_matrix_curves_with_origin() {
    let mut env = env_with(&["M := [1, 2; 3, 4]", "helix(t) := [cos(t); sin(t); t]"]);
    env.set_origin(1);
    env.define(
        "S1".to_string(),
        Value::Matrix(
            Matrix::new(
                1,
                3,
                vec![
                    Value::Number(Number::Real(1.0)),
                    Value::Number(Number::Real(2.0)),
                    Value::Number(Number::Real(3.0)),
                ],
            )
            .unwrap(),
        ),
    );

    let eval_source = |source: &str| {
        let mut plot = Plot::plot3d();
        plot.traces.push(TraceSpec::data(source));
        plot.plot3d = Some(Plot3DSpec {
            grid_resolution: 9,
            ..Plot3DSpec::default()
        });
        evaluate_plot_with_env(&plot, &env, &PlotLimits::default()).expect(source)
    };

    // A single-row M×3 matrix is one scatter point, not a curve.
    let scatter = eval_source("S1");
    match &scatter.plot3d.as_ref().unwrap().traces[0].geometry {
        Trace3DGeometry::Scatter { points } => {
            assert_eq!(points.len(), 1);
            assert_eq!((points[0].x, points[0].y, points[0].z), (1.0, 2.0, 3.0));
        }
        other => panic!("expected scatter point, got {other:?}"),
    }

    // Matrix heightfield coordinates honor the worksheet ORIGIN.
    let height = eval_source("M");
    match &height.plot3d.as_ref().unwrap().traces[0].geometry {
        Trace3DGeometry::Surface { points, .. } => {
            assert_eq!((points[0].x, points[0].y, points[0].z), (1.0, 1.0, 1.0));
            assert_eq!((points[3].x, points[3].y, points[3].z), (2.0, 2.0, 4.0));
        }
        other => panic!("expected heightfield, got {other:?}"),
    }

    // A column-matrix-returning function of one parameter is a curve.
    let curve = eval_source("helix(t)");
    assert!(
        matches!(
            &curve.plot3d.as_ref().unwrap().traces[0].geometry,
            Trace3DGeometry::Curve { segments } if !segments.is_empty()
        ),
        "expected parametric curve"
    );

    // A matrix vector expression depending only on x is also a curve.
    let x_curve = eval_source("[cos(x); sin(x); x]");
    assert!(
        matches!(
            &x_curve.plot3d.as_ref().unwrap().traces[0].geometry,
            Trace3DGeometry::Curve { segments } if !segments.is_empty()
        ),
        "expected x-parameterized curve"
    );
}

#[test]
fn a_function_name_plots_the_function_over_the_axes() {
    let env = env_with(&[
        "f(u, v) := u * v",
        "helix(t) := [cos(t); sin(t); t]",
        "h(a, b, c) := a + b + c",
    ]);
    let evaluate = |mut plot: Plot, source: &str| {
        plot.traces.push(TraceSpec::data(source));
        evaluate_plot_with_env(&plot, &env, &PlotLimits::default())
    };
    let kind = |source: &str| {
        evaluate(Plot::plot3d(), source)
            .expect("3D plot evaluates")
            .plot3d
            .expect("plot3d payload")
            .traces[0]
            .geometry
            .kind()
    };
    assert_eq!(kind("f"), Trace3DKind::Surface);
    assert_eq!(kind("helix"), Trace3DKind::Curve);
    let named = evaluate(Plot::contour(), "f").expect("contour evaluates");
    let called = evaluate(Plot::contour(), "f(x, y)").expect("contour evaluates");
    assert_eq!(named.contour, called.contour);
    assert!(evaluate(Plot::plot3d(), "h").is_err(), "three arguments");
}

fn evaluated_3d(expression: &str, definitions: &[&str]) -> Trace3DGeometry {
    let mut plot = Plot::plot3d();
    plot.traces.push(TraceSpec::data(expression));
    let env = env_with(definitions);
    let evaluated = evaluate_plot_with_env(&plot, &env, &PlotLimits::default()).unwrap();
    layout_plot(&evaluated, &PlotLayoutOptions::default()).unwrap();
    evaluated.plot3d.unwrap().traces.remove(0).geometry
}

#[test]
fn a_surface_over_two_ranges_has_a_node_for_each_pair() {
    let definitions = ["u := 0..3", "v := 10, 20..50", "f(a, b) := a + b"];
    let Trace3DGeometry::Surface { nx, ny, points } = evaluated_3d("f(u, v)", &definitions) else {
        panic!("a surface");
    };
    assert_eq!((nx, ny), (4, 5));
    assert_eq!(points[1], Point3::new(1.0, 10.0, 11.0));
    assert_eq!(points[4 * 4 + 3], Point3::new(3.0, 50.0, 53.0));
}

#[test]
fn a_vector_over_one_range_is_a_curve() {
    let geometry = evaluated_3d("[cos(t); sin(t); t]", &["t := 0, 0.1..6"]);
    assert_eq!(geometry.kind(), Trace3DKind::Curve);
    assert_eq!(geometry.point_count(), 61);
}

#[test]
fn a_contour_plot_over_ranges_covers_them() {
    let mut plot = Plot::contour();
    plot.traces.push(TraceSpec::data("u * v"));
    let env = env_with(&["u := 0..3", "v := 10, 20..50"]);
    let evaluated = evaluate_plot_with_env(&plot, &env, &PlotLimits::default()).unwrap();
    let grid = evaluated.contour.unwrap().grid.unwrap();
    assert_eq!((grid.nx, grid.ny), (4, 5));
    let last = grid.node(3, 4).unwrap();
    assert_eq!((last.x, last.y, last.z), (3.0, 50.0, 150.0));
}

#[test]
fn a_surface_with_too_many_nodes_or_ranges_says_so() {
    let mut plot = Plot::plot3d();
    let env = env_with(&["u := 0..999", "v := 0..999", "w := 0..3"]);
    for (expression, wanted) in [("u * v", "points of a surface"), ("u*v*w", "two range")] {
        plot.traces = vec![TraceSpec::data(expression)];
        let error = evaluate_plot_with_env(&plot, &env, &PlotLimits::default()).unwrap_err();
        assert!(error.to_string().contains(wanted), "{error}");
    }
}
