//! WP-37 `.mcrab` persistence tests for contour and 3D plot regions.

use mathcrab_document::mcrab::{from_mcrab_str, to_mcrab_string};
use mathcrab_document::{PlotRegion, Position, RegionKind, Size, Worksheet};
use mathcrab_plot::{
    AxisSpec, Color, ColorMap, ContourLevels, ContourSpec, LineStyle, Plot3DSpec, Projection,
    TraceSpec,
};

fn contour_region() -> PlotRegion {
    let mut region = PlotRegion::contour();
    region.plot.title = "Filled contour".into();
    region.plot.traces = vec![TraceSpec::data("sin(x)*cos(y)").with_name("z(x,y)")];
    region.plot.contour = Some(ContourSpec {
        filled: false,
        show_labels: true,
        show_colorbar: false,
        colormap: ColorMap::Gamma,
        line_color: Color::rgb(10, 20, 30),
        line_style: LineStyle::Dashed,
        line_thickness: 1.5,
        grid_resolution: 33,
        levels: ContourLevels::Explicit(vec![-1.0, 0.0, 1.0]),
    });
    region.axis_expressions.x_min = Some("-pi".into());
    region.axis_expressions.x_max = Some("pi".into());
    region.axis_expressions.y_max = Some("2".into());
    region.show_axis_expressions = false;
    region
}

fn plot3d_region() -> PlotRegion {
    let mut region = PlotRegion::plot3d();
    region.plot.title = "Sombrero 3D".into();
    region.plot.traces = vec![
        TraceSpec::data("sin(sqrt(x^2+y^2))")
            .with_name("surface")
            .with_color(Color::ORANGE),
        TraceSpec::data("CreateSpace(c, 12)").with_name("curve"),
    ];
    region.plot.plot3d = Some(Plot3DSpec {
        wireframe: false,
        surface_fill: true,
        use_colormap: false,
        colormap: ColorMap::Topographical,
        projection: Projection::Orthographic,
        yaw_deg: 42.5,
        pitch_deg: -15.25,
        zoom: 1.75,
        show_axes: false,
        show_colorbar: false,
        grid_resolution: 21,
        z_axis: AxisSpec::new()
            .with_range(-1.0, 5.0)
            .with_tick_step(2.0)
            .with_unit("m")
            .with_label("height"),
    });
    region.axis_expressions.y_min = Some("-2*pi".into());
    region
}

#[test]
fn contour_and_plot3d_regions_round_trip_through_mcrab() {
    let mut ws = Worksheet::new("WP-37 plots");
    let contour = contour_region();
    let contour_id = ws.add(
        Position { x: 40.0, y: 40.0 },
        RegionKind::Plot(contour.clone()),
    );
    ws.set_region_size(
        contour_id,
        Some(Size {
            width: 320.0,
            height: 260.0,
        }),
    );
    let plot3d = plot3d_region();
    let plot3d_id = ws.add(
        Position { x: 380.0, y: 40.0 },
        RegionKind::Plot(plot3d.clone()),
    );
    ws.set_region_size(
        plot3d_id,
        Some(Size {
            width: 320.0,
            height: 280.0,
        }),
    );

    let encoded = to_mcrab_string(&ws).expect("encode");
    assert!(encoded.contains("\"plot_kind\": \"contour\""));
    assert!(encoded.contains("\"plot_kind\": \"plot3d\""));
    assert!(encoded.contains("\"contour\": {"));
    assert!(encoded.contains("\"plot3d\": {"));
    assert!(encoded.contains("\"data_expr\": \"sin(x)*cos(y)\""));
    assert!(encoded.contains("\"mode\": \"explicit\""));
    assert!(encoded.contains("\"projection\": \"orthographic\""));
    assert!(encoded.contains("\"colormap\": \"gamma\""));
    assert!(encoded.contains("\"grid_resolution\": 33"));
    assert_eq!(encoded.matches("\"data_expr\"").count(), 3);

    let decoded = from_mcrab_str(&encoded).expect("decode");
    assert_eq!(decoded, ws);
    let RegionKind::Plot(decoded_contour) = &decoded.region(contour_id).unwrap().kind else {
        panic!("contour region expected");
    };
    assert_eq!(decoded_contour, &contour);
    let RegionKind::Plot(decoded_plot3d) = &decoded.region(plot3d_id).unwrap().kind else {
        panic!("3D region expected");
    };
    assert_eq!(decoded_plot3d, &plot3d);

    // Re-encoding canonical output is byte-identical.
    assert_eq!(to_mcrab_string(&decoded).unwrap(), encoded);
}

#[test]
fn legacy_xy_and_polar_regions_keep_v0_output_without_new_fields() {
    let mut ws = Worksheet::new("Legacy plots");
    ws.add(
        Position { x: 40.0, y: 40.0 },
        RegionKind::Plot(PlotRegion::xy()),
    );
    ws.add(
        Position { x: 40.0, y: 200.0 },
        RegionKind::Plot(PlotRegion::polar()),
    );
    let encoded = to_mcrab_string(&ws).unwrap();
    assert!(!encoded.contains("\"data_expr\""));
    assert!(!encoded.contains("\"contour\""));
    assert!(!encoded.contains("\"plot3d\""));
    assert_eq!(from_mcrab_str(&encoded).unwrap(), ws);

    // A minimal v0 XY JSON document written before WP-37 still loads.
    let v0 = r#"{
  "format": "mathcrab.worksheet",
  "version": 0,
  "title": "v0",
  "pages": [
    {
      "width": 612.0,
      "height": 792.0
    }
  ],
  "regions": [
    {
      "id": 0,
      "page": 0,
      "position": {
        "x": 72.0,
        "y": 72.0
      },
      "kind": "plot",
      "plot_kind": "xy",
      "title": "",
      "x_expression": null,
      "show_axis_expressions": true,
      "equal_scale": false,
      "axis_expressions": {
        "x_min": null,
        "x_max": null,
        "x_tick_step": null,
        "y_min": null,
        "y_max": null,
        "y_tick_step": null
      },
      "x_axes": [
        {
          "min": -10.0,
          "max": 10.0,
          "tick_step": null,
          "scale": "linear",
          "unit": null,
          "label": "x",
          "axis_style": "boxed"
        }
      ],
      "y_axes": [
        {
          "min": null,
          "max": null,
          "tick_step": null,
          "scale": "linear",
          "unit": null,
          "label": "y",
          "axis_style": "boxed"
        }
      ],
      "traces": [
        {
          "name": null,
          "x_expr": null,
          "y_expr": "sin(x)",
          "r_expr": null,
          "theta_expr": null,
          "style": "lines",
          "line_style": "solid",
          "thickness": 1.0,
          "symbol": "circle",
          "symbol_size": 3.0,
          "color": [31, 119, 180, 255],
          "x_axis": 0,
          "y_axis": 0,
          "parameter": null,
          "domain": "auto"
        }
      ],
      "markers": [],
      "gridlines": {
        "x": true,
        "y": true,
        "color": [208, 208, 208, 255],
        "thickness": 0.5,
        "line_style": "solid"
      },
      "background": {
        "color": [255, 255, 255, 255]
      },
      "legend": {
        "visible": true,
        "position": "top_right",
        "text_color": [0, 0, 0, 255],
        "background": [255, 255, 255, 255],
        "border_color": [128, 128, 128, 255],
        "font_size": 9.0
      }
    }
  ],
  "settings": {
    "unit_system": "si",
    "show_units": true,
    "precision": 4
  }
}"#;
    let loaded = from_mcrab_str(v0).expect("legacy v0 loads");
    assert_eq!(loaded.regions().len(), 1);
    let RegionKind::Plot(plot) = &loaded.regions()[0].kind else {
        panic!("plot region expected");
    };
    assert_eq!(plot.plot.traces[0].y_expr.as_deref(), Some("sin(x)"));
    assert_eq!(plot.plot.traces[0].data_expr, None);
    assert_eq!(plot.plot.contour, None);
    assert_eq!(plot.plot.plot3d, None);
}

#[test]
fn invalid_contour_and_3d_fields_fail_closed() {
    let mut ws = Worksheet::new("bad");
    let mut contour = PlotRegion::contour();
    contour.plot.contour = Some(ContourSpec {
        grid_resolution: 1,
        ..ContourSpec::default()
    });
    ws.add(Position { x: 0.0, y: 0.0 }, RegionKind::Plot(contour));
    let error = to_mcrab_string(&ws).unwrap_err().to_string();
    assert!(error.contains("grid_resolution"), "{error}");

    let mut ws = Worksheet::new("bad3d");
    let mut plot3d = PlotRegion::plot3d();
    plot3d.plot.plot3d = Some(Plot3DSpec {
        pitch_deg: 120.0,
        ..Plot3DSpec::default()
    });
    ws.add(Position { x: 0.0, y: 0.0 }, RegionKind::Plot(plot3d));
    let error = to_mcrab_string(&ws).unwrap_err().to_string();
    assert!(error.contains("pitch_deg"), "{error}");

    let mut ws = Worksheet::new("badlevels");
    let mut contour = PlotRegion::contour();
    contour.plot.contour = Some(ContourSpec {
        levels: ContourLevels::Explicit(vec![1.0]),
        ..ContourSpec::default()
    });
    ws.add(Position { x: 0.0, y: 0.0 }, RegionKind::Plot(contour));
    let error = to_mcrab_string(&ws).unwrap_err().to_string();
    assert!(error.contains("levels"), "{error}");
}
