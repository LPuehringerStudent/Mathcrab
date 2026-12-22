//! Strict `.mcrab` persistence and validation tests for plot regions.

use mathcrab_document::{
    MAX_PLOT_MARKERS, MAX_PLOT_STRING_BYTES, MAX_PLOT_TRACES, McrabError, from_mcrab_str,
    to_mcrab_string,
};
use serde_json::{Value, json};

fn minimal_plot_doc() -> Value {
    json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "Plot validation",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [{
            "id": 0,
            "page": 0,
            "position": {"x": 24.0, "y": 36.0},
            "kind": "plot",
            "plot_kind": "xy",
            "title": "",
            "x_axes": [{"min": -10.0, "max": 10.0, "tick_step": 2.0, "scale": "linear", "axis_style": "boxed"}],
            "y_axes": [{}],
            "traces": [{"y_expr": "sin(x)", "color": [31, 119, 180, 255]}]
        }],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    })
}

fn parse_doc(doc: &Value) -> Result<mathcrab_document::Worksheet, McrabError> {
    from_mcrab_str(&doc.to_string())
}

fn expect_validation(error: McrabError, expected_path: &str) {
    match error {
        McrabError::Validation { ref path, .. } => {
            assert_eq!(path, expected_path, "unexpected error: {error}");
        }
        other => panic!("expected Validation at {expected_path}, got {other:?}"),
    }
}

fn expect_path(doc: &Value, expected_path: &str) {
    let error = parse_doc(doc).expect_err("document must be rejected");
    expect_validation(error, expected_path);
}

#[test]
fn minimal_plot_round_trips_canonically_and_validates_limits() {
    let doc = minimal_plot_doc();
    let worksheet = parse_doc(&doc).expect("minimal plot parses");
    let encoded = to_mcrab_string(&worksheet).expect("serialize");
    let decoded = from_mcrab_str(&encoded).expect("canonical plot parses");
    assert_eq!(decoded, worksheet);
    assert_eq!(to_mcrab_string(&decoded).unwrap(), encoded);
    assert!(encoded.contains("\"kind\": \"plot\""));
}

#[test]
fn rejects_unknown_fields_at_every_plot_level() {
    let mut doc = minimal_plot_doc();
    doc["regions"][0]["bogus"] = json!(1);
    expect_path(&doc, "regions[0].bogus");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["axis_expressions"] = json!({"x_min": "0", "bogus": "1"});
    expect_path(&doc, "regions[0].axis_expressions.bogus");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["x_axes"][0]["bogus"] = json!(true);
    expect_path(&doc, "regions[0].x_axes[0].bogus");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["bogus"] = json!("x");
    expect_path(&doc, "regions[0].traces[0].bogus");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["gridlines"] = json!({"x": true, "bogus": 1});
    expect_path(&doc, "regions[0].gridlines.bogus");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["background"] = json!({"color": [255, 255, 255, 255], "extra": 1});
    expect_path(&doc, "regions[0].background.extra");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["legend"] = json!({"visible": true, "extra": 1});
    expect_path(&doc, "regions[0].legend.extra");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["markers"] = json!([{"orientation": "vertical", "value": 1.0, "extra": 1}]);
    expect_path(&doc, "regions[0].markers[0].extra");
}

#[test]
fn rejects_invalid_enums_types_colors_and_ranges() {
    let mut doc = minimal_plot_doc();
    doc["regions"][0]["plot_kind"] = json!("donut");
    expect_path(&doc, "regions[0].plot_kind");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["x_axes"][0]["scale"] = json!("log2");
    expect_path(&doc, "regions[0].x_axes[0].scale");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["x_axes"][0]["axis_style"] = json!("dashed");
    expect_path(&doc, "regions[0].x_axes[0].axis_style");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["style"] = json!("zigzag");
    expect_path(&doc, "regions[0].traces[0].style");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["line_style"] = json!("wavy");
    expect_path(&doc, "regions[0].traces[0].line_style");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["symbol"] = json!("star");
    expect_path(&doc, "regions[0].traces[0].symbol");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["color"] = json!([0, 0, 0, 256]);
    expect_path(&doc, "regions[0].traces[0].color[3]");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["color"] = json!([0, 0, 0]);
    expect_path(&doc, "regions[0].traces[0].color");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["thickness"] = json!(0.0);
    expect_path(&doc, "regions[0].traces[0].thickness");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["symbol_size"] = json!(-2.0);
    expect_path(&doc, "regions[0].traces[0].symbol_size");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["x_axes"][0]["min"] = json!("low");
    expect_path(&doc, "regions[0].x_axes[0].min");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["x_axes"][0]["scale"] = json!("log10");
    doc["regions"][0]["x_axes"][0]["min"] = json!(0.0);
    expect_path(&doc, "regions[0].x_axes[0].min");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["x_axes"][0]["tick_step"] = json!(-1.0);
    expect_path(&doc, "regions[0].x_axes[0].tick_step");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["x_axes"][0]["unit"] = json!("  ");
    expect_path(&doc, "regions[0].x_axes[0].unit");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["x_expression"] = json!(42);
    expect_path(&doc, "regions[0].x_expression");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["gridlines"] = json!({"thickness": 0.0});
    expect_path(&doc, "regions[0].gridlines.thickness");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["legend"] = json!({"position": "middle", "font_size": 0.0});
    expect_path(&doc, "regions[0].legend.position");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["legend"] = json!({"font_size": 0.0});
    expect_path(&doc, "regions[0].legend.font_size");
}

#[test]
fn rejects_axis_trace_and_marker_cardinality_or_index_errors() {
    let mut doc = minimal_plot_doc();
    doc["regions"][0]["x_axes"] = json!([]);
    expect_path(&doc, "regions[0].x_axes");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["x_axes"] = json!([{}, {}, {}]);
    expect_path(&doc, "regions[0].x_axes");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["y_axis"] = json!(1);
    expect_path(&doc, "regions[0].traces[0].y_axis");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["plot_kind"] = json!("polar");
    doc["regions"][0]["x_axes"][0]["unit"] = json!("deg");
    doc["regions"][0]["y_axes"] = json!([{}, {}]);
    doc["regions"][0]["traces"] = json!([{"r_expr": "1", "x_axis": 0, "y_axis": 1}]);
    expect_path(&doc, "regions[0].traces[0]");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["plot_kind"] = json!("polar");
    doc["regions"][0]["x_axes"][0]["unit"] = json!("deg");
    doc["regions"][0]["markers"] = json!([{"orientation": "vertical", "value": 1.0, "axis": 1}]);
    expect_path(&doc, "regions[0].markers[0].axis");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["markers"] = json!([{"orientation": "diagonal", "value": 1.0}]);
    expect_path(&doc, "regions[0].markers[0].orientation");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"] = json!(
        (0..=MAX_PLOT_TRACES)
            .map(|_| json!({"y_expr": "x"}))
            .collect::<Vec<_>>()
    );
    expect_path(&doc, "regions[0].traces");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["markers"] = json!(
        (0..=MAX_PLOT_MARKERS)
            .map(|_| json!({"orientation": "vertical", "value": 1.0}))
            .collect::<Vec<_>>()
    );
    expect_path(&doc, "regions[0].markers");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["title"] = json!("x".repeat(MAX_PLOT_STRING_BYTES + 1));
    expect_path(&doc, "regions[0].title");
}

#[test]
fn rejects_invalid_trace_domains_and_oversized_axis_expressions() {
    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["domain"] = json!({"kind": "spiral"});
    expect_path(&doc, "regions[0].traces[0].domain.kind");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["traces"][0]["domain"] =
        json!({"kind": "parameter", "name": "  ", "min": 0.0, "max": 1.0});
    expect_path(&doc, "regions[0].traces[0].domain.name");

    let mut doc = minimal_plot_doc();
    doc["regions"][0]["axis_expressions"] = json!({"x_max": "x".repeat(MAX_PLOT_STRING_BYTES + 1)});
    expect_path(&doc, "regions[0].axis_expressions.x_max");
}
