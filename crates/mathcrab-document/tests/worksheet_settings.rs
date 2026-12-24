//! WP-32 tests for calculation settings, result-format schema, per-region
//! overrides, and `.mcrab` backwards compatibility.

use mathcrab_core::{Expr, Statement};
use mathcrab_document::mcrab::{McrabError, from_mcrab_bytes, from_mcrab_str, to_mcrab_string};
use mathcrab_document::{
    CalculationSettings, ComplexDisplay, MatrixFormat, MatrixFormatOverride, NumberStyle, Position,
    Radix, RegionKind, ResultFormat, ResultFormatOverride, Settings, TableCoordinate, TableSize,
    UnitFormat, UnitFormatOverride, Worksheet, ZeroOverZeroPolicy,
};
use serde_json::{Value, json};

fn minimal_doc() -> Value {
    json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    })
}

fn parse_doc(value: &Value) -> Result<Worksheet, McrabError> {
    from_mcrab_str(&serde_json::to_string(value).unwrap())
}

fn expect_validation(error: McrabError, expected: &str) -> McrabError {
    match error {
        McrabError::Validation { ref path, .. } => {
            assert_eq!(path, expected, "unexpected error: {error}");
        }
        other => panic!("expected Validation at {expected}, got {other:?}"),
    }
    error
}

fn full_override() -> ResultFormatOverride {
    ResultFormatOverride {
        number_style: Some(NumberStyle::Scientific),
        precision: Some(0),
        show_trailing_zeros: Some(true),
        use_e_notation: Some(true),
        use_mixed_numbers: Some(true),
        radix: Some(Radix::Binary),
        complex_display: Some(ComplexDisplay::PolarPiRadians),
        exponential_threshold: Some(0),
        zero_threshold: Some(0),
        complex_threshold: Some(0),
        matrix: Some(MatrixFormatOverride {
            expand_nested_arrays: Some(true),
            show_indices: Some(true),
            offset: Some(TableCoordinate::new(1, 2)),
            size: Some(TableSize::new(3, 4)),
        }),
        unit: Some(UnitFormatOverride {
            format_units: Some(false),
            simplify_units: Some(false),
            fractional_unit_exponent: Some(true),
        }),
    }
}

#[test]
fn prime12_defaults_are_exact() {
    let calculation = CalculationSettings::default();
    assert_eq!(calculation.origin, 0);
    assert_eq!(calculation.tol, 1e-3);
    assert_eq!(calculation.ctol, 1e-3);
    assert_eq!(calculation.random_seed, 1);
    assert!(calculation.auto_recalculate);
    assert!(!calculation.strict_singularity_check);
    assert!(calculation.exact_boolean);
    assert!(!calculation.strings_use_origin);
    assert!(!calculation.units_in_symbolics);
    assert!(!calculation.constants_in_symbolics);
    assert_eq!(calculation.zero_over_zero, ZeroOverZeroPolicy::Error);
    assert!(calculation.validate().is_ok());

    let format = ResultFormat::default();
    assert_eq!(format.number_style, NumberStyle::General);
    assert_eq!(format.precision, 3);
    assert!(!format.show_trailing_zeros);
    assert!(!format.use_e_notation);
    assert!(!format.use_mixed_numbers);
    assert_eq!(format.radix, Radix::Decimal);
    assert_eq!(format.complex_display, ComplexDisplay::CartesianI);
    assert_eq!(format.exponential_threshold, 3);
    assert_eq!(format.zero_threshold, 15);
    assert_eq!(format.complex_threshold, 10);
    assert_eq!(
        format.matrix,
        MatrixFormat {
            expand_nested_arrays: false,
            show_indices: false,
            offset: TableCoordinate::new(0, 0),
            size: TableSize::new(1, 1),
        }
    );
    assert_eq!(
        format.unit,
        UnitFormat {
            format_units: true,
            simplify_units: true,
            fractional_unit_exponent: false,
        }
    );
    assert!(format.validate().is_ok());

    assert_eq!(ZeroOverZeroPolicy::default(), ZeroOverZeroPolicy::Error);
    assert_eq!(NumberStyle::default(), NumberStyle::General);
    assert_eq!(Radix::default(), Radix::Decimal);
    assert_eq!(ComplexDisplay::default(), ComplexDisplay::CartesianI);
    assert_eq!(TableCoordinate::default(), TableCoordinate::new(0, 0));
    assert_eq!(TableSize::default(), TableSize::new(1, 1));
    assert_eq!(TableSize::new(0, 0), TableSize::new(1, 1));

    let worksheet = Worksheet::new("defaults");
    assert_eq!(worksheet.calculation, CalculationSettings::default());
    assert_eq!(worksheet.result_format, ResultFormat::for_new_worksheets());
    assert_eq!(worksheet.settings, Settings::default());
}

#[test]
fn validation_bounds_match_prime12_and_clamping_is_bounded() {
    let mut calculation = CalculationSettings {
        tol: 0.0,
        ctol: 1.0,
        ..CalculationSettings::default()
    };
    assert!(calculation.validate().is_ok());
    calculation.origin = i32::MIN;
    calculation.random_seed = u64::MAX;
    assert!(calculation.validate().is_ok());

    for (tol, field) in [
        (-0.001, "tol"),
        (1.001, "tol"),
        (f64::NAN, "tol"),
        (f64::INFINITY, "tol"),
    ] {
        let bad = CalculationSettings {
            tol,
            ..CalculationSettings::default()
        };
        let error = bad.validate().unwrap_err();
        assert_eq!(error.field, field);
    }
    for ctol in [-0.001, 1.001, f64::NAN, f64::NEG_INFINITY] {
        let bad = CalculationSettings {
            ctol,
            ..CalculationSettings::default()
        };
        assert_eq!(bad.validate().unwrap_err().field, "ctol");
    }

    let clamped = CalculationSettings {
        tol: f64::NAN,
        ctol: 9.0,
        ..CalculationSettings::default()
    }
    .clamped();
    assert_eq!(clamped.tol, 1e-3);
    assert_eq!(clamped.ctol, 1.0);
    assert!(clamped.validate().is_ok());
    let clamped_low = CalculationSettings {
        tol: -4.0,
        ctol: f64::NEG_INFINITY,
        ..CalculationSettings::default()
    }
    .clamped();
    assert_eq!(clamped_low.tol, 0.0);
    assert_eq!(clamped_low.ctol, 1e-3);

    let min_format = ResultFormat {
        precision: 0,
        exponential_threshold: 0,
        zero_threshold: 0,
        complex_threshold: 0,
        ..ResultFormat::default()
    };
    assert!(min_format.validate().is_ok());
    let max_format = ResultFormat {
        precision: 15,
        exponential_threshold: 15,
        zero_threshold: 307,
        complex_threshold: 307,
        ..ResultFormat::default()
    };
    assert!(max_format.validate().is_ok());

    for (format, field) in [
        (
            ResultFormat {
                precision: 16,
                ..ResultFormat::default()
            },
            "precision",
        ),
        (
            ResultFormat {
                exponential_threshold: 16,
                ..ResultFormat::default()
            },
            "exponential_threshold",
        ),
        (
            ResultFormat {
                zero_threshold: 308,
                ..ResultFormat::default()
            },
            "zero_threshold",
        ),
        (
            ResultFormat {
                complex_threshold: 308,
                ..ResultFormat::default()
            },
            "complex_threshold",
        ),
        (
            ResultFormat {
                matrix: MatrixFormat {
                    size: TableSize {
                        rows: 0,
                        columns: 1,
                    },
                    ..MatrixFormat::default()
                },
                ..ResultFormat::default()
            },
            "matrix.size.rows",
        ),
        (
            ResultFormat {
                matrix: MatrixFormat {
                    size: TableSize {
                        rows: 1,
                        columns: 0,
                    },
                    ..MatrixFormat::default()
                },
                ..ResultFormat::default()
            },
            "matrix.size.columns",
        ),
    ] {
        let error = format.validate().unwrap_err();
        assert_eq!(error.field, field, "{error}");
    }

    let clamped_format = ResultFormat {
        precision: 200,
        exponential_threshold: 200,
        zero_threshold: 10_000,
        complex_threshold: 10_000,
        matrix: MatrixFormat {
            size: TableSize {
                rows: 0,
                columns: 0,
            },
            ..MatrixFormat::default()
        },
        ..ResultFormat::default()
    }
    .clamped();
    assert_eq!(clamped_format.precision, 15);
    assert_eq!(clamped_format.exponential_threshold, 15);
    assert_eq!(clamped_format.zero_threshold, 307);
    assert_eq!(clamped_format.complex_threshold, 307);
    assert_eq!(clamped_format.matrix.size, TableSize::new(1, 1));
    assert!(clamped_format.validate().is_ok());

    let override_bad = ResultFormatOverride {
        precision: Some(16),
        ..ResultFormatOverride::default()
    };
    assert_eq!(override_bad.validate().unwrap_err().field, "precision");
    assert!(!override_bad.is_empty());
    assert_eq!(override_bad.clamped().precision, Some(15));
    let override_matrix_bad = ResultFormatOverride {
        matrix: Some(MatrixFormatOverride {
            size: Some(TableSize {
                rows: 0,
                columns: 2,
            }),
            ..MatrixFormatOverride::default()
        }),
        ..ResultFormatOverride::default()
    };
    assert_eq!(
        override_matrix_bad.validate().unwrap_err().field,
        "matrix.size.rows"
    );
    assert_eq!(
        override_matrix_bad.clamped().matrix.unwrap().size,
        Some(TableSize::new(1, 2))
    );
}

#[test]
fn defaults_round_trip_with_unchanged_v0_canonical_output() {
    let worksheet = Worksheet::new("");
    let canonical = to_mcrab_string(&worksheet).unwrap();
    let expected = concat!(
        "{\n",
        "  \"format\": \"mathcrab.worksheet\",\n",
        "  \"version\": 0,\n",
        "  \"title\": \"\",\n",
        "  \"pages\": [\n",
        "    {\n",
        "      \"width\": 612.0,\n",
        "      \"height\": 792.0\n",
        "    }\n",
        "  ],\n",
        "  \"regions\": [],\n",
        "  \"settings\": {\n",
        "    \"unit_system\": \"si\",\n",
        "    \"show_units\": true,\n",
        "    \"precision\": 4\n",
        "  }\n",
        "}\n"
    );
    assert_eq!(canonical, expected);
    assert!(!canonical.contains("calculation"));
    assert!(!canonical.contains("result_format"));
    let loaded = from_mcrab_bytes(canonical.as_bytes()).unwrap();
    assert_eq!(loaded, worksheet);
    assert_eq!(loaded.calculation, CalculationSettings::default());
    assert_eq!(loaded.result_format, ResultFormat::for_new_worksheets());

    let legacy = json!({
        "format": "mathcrab.worksheet",
        "version": 0,
        "title": "v0",
        "pages": [{"width": 612.0, "height": 792.0}],
        "regions": [{
            "id": 0,
            "page": 0,
            "position": {"x": 1.0, "y": 2.0},
            "kind": "math",
            "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 1.0}}
        }],
        "settings": {"unit_system": "si", "show_units": true, "precision": 4}
    });
    let loaded = parse_doc(&legacy).unwrap();
    assert_eq!(loaded.calculation, CalculationSettings::default());
    assert_eq!(loaded.result_format, ResultFormat::for_new_worksheets());
    let region = loaded.region(0).unwrap();
    assert!(!region.disable_calc);
    assert!(!region.show_border);
    assert!(!region.optimize);
    assert_eq!(region.display_unit, None);
    assert_eq!(region.result_format, None);
    let canonical = to_mcrab_string(&loaded).unwrap();
    assert!(!canonical.contains("calculation"));
    assert!(!canonical.contains("result_format"));
    assert!(!canonical.contains("disable_calc"));
    assert!(!canonical.contains("display_unit"));
    assert_eq!(from_mcrab_str(&canonical).unwrap(), loaded);
}

#[test]
fn all_settings_and_overrides_round_trip_canonically() {
    let mut worksheet = Worksheet::new("WP-32 settings");
    worksheet.settings = Settings {
        unit_system: mathcrab_document::UnitSystem::Cgs,
        show_units: false,
        precision: 12,
    };
    worksheet.calculation = CalculationSettings {
        origin: -2,
        tol: 0.000_5,
        ctol: 0.25,
        random_seed: u64::MAX,
        auto_recalculate: false,
        strict_singularity_check: true,
        exact_boolean: true,
        strings_use_origin: true,
        units_in_symbolics: true,
        constants_in_symbolics: true,
        zero_over_zero: ZeroOverZeroPolicy::Zero,
    };
    worksheet.result_format = ResultFormat {
        number_style: NumberStyle::Fraction,
        precision: 15,
        show_trailing_zeros: true,
        use_e_notation: true,
        use_mixed_numbers: true,
        radix: Radix::Hexadecimal,
        complex_display: ComplexDisplay::PolarDegrees,
        exponential_threshold: 15,
        zero_threshold: 307,
        complex_threshold: 307,
        matrix: MatrixFormat {
            expand_nested_arrays: true,
            show_indices: true,
            offset: TableCoordinate::new(2, 3),
            size: TableSize::new(4, 5),
        },
        unit: UnitFormat {
            format_units: false,
            simplify_units: false,
            fractional_unit_exponent: true,
        },
    };

    let math_id = worksheet.add(
        Position { x: 72.0, y: 72.0 },
        RegionKind::Math(Statement::Evaluate(Expr::Number(1.0))),
    );
    {
        let region = worksheet.region_mut(math_id).unwrap();
        region.disable_calc = true;
        region.show_border = true;
        region.optimize = true;
        region.display_unit = Some("kN".to_string());
        region.result_format = Some(full_override());
    }
    let empty_override_id = worksheet.add(
        Position { x: 72.0, y: 120.0 },
        RegionKind::Text("empty override".into()),
    );
    worksheet
        .region_mut(empty_override_id)
        .unwrap()
        .result_format = Some(ResultFormatOverride::default());

    let canonical = to_mcrab_string(&worksheet).unwrap();
    for needle in [
        "\"calculation\": {",
        "\"origin\": -2,",
        "\"tol\": 0.0005,",
        "\"ctol\": 0.25,",
        "\"random_seed\": 18446744073709551615,",
        "\"auto_recalculate\": false,",
        "\"strict_singularity_check\": true,",
        "\"exact_boolean\": true,",
        "\"units_in_symbolics\": true,",
        "\"constants_in_symbolics\": true,",
        "\"zero_over_zero\": \"zero\"",
        "\"result_format\": {",
        "\"number_style\": \"fraction\",",
        "\"precision\": 15,",
        "\"show_trailing_zeros\": true,",
        "\"use_e_notation\": true,",
        "\"use_mixed_numbers\": true,",
        "\"radix\": \"hex\",",
        "\"complex_display\": \"polarDegrees\",",
        "\"exponential_threshold\": 15,",
        "\"zero_threshold\": 307,",
        "\"complex_threshold\": 307,",
        "\"matrix\": {",
        "\"expand_nested_arrays\": true,",
        "\"show_indices\": true,",
        "\"offset\": {",
        "\"row\": 2,",
        "\"column\": 3",
        "\"size\": {",
        "\"rows\": 4,",
        "\"columns\": 5",
        "\"format_units\": false,",
        "\"simplify_units\": false,",
        "\"fractional_unit_exponent\": true",
        "\"disable_calc\": true,",
        "\"show_border\": true,",
        "\"optimize\": true,",
        "\"display_unit\": \"kN\",",
        "\"result_format\": {",
        "\"number_style\": \"scientific\",",
        "\"radix\": \"bin\",",
        "\"complex_display\": \"polarPiRadians\",",
        "\"row\": 1,",
        "\"column\": 2",
        "\"rows\": 3,",
        "\"columns\": 4",
        "\"result_format\": {}",
    ] {
        assert!(
            canonical.contains(needle),
            "missing {needle:?} in canonical output:\n{canonical}"
        );
    }

    let loaded = from_mcrab_bytes(canonical.as_bytes()).unwrap();
    assert_eq!(loaded, worksheet);
    assert_eq!(loaded.calculation, worksheet.calculation);
    assert_eq!(loaded.result_format, worksheet.result_format);
    let loaded_math = loaded.region(math_id).unwrap();
    assert!(loaded_math.disable_calc);
    assert!(loaded_math.show_border);
    assert!(loaded_math.optimize);
    assert_eq!(loaded_math.display_unit.as_deref(), Some("kN"));
    assert_eq!(loaded_math.result_format, Some(full_override()));
    assert_eq!(
        loaded.region(empty_override_id).unwrap().result_format,
        Some(ResultFormatOverride::default())
    );
    assert_eq!(to_mcrab_string(&loaded).unwrap(), canonical);
}

#[test]
fn override_application_merges_only_specified_fields() {
    let base = ResultFormat {
        number_style: NumberStyle::Engineering,
        precision: 6,
        show_trailing_zeros: true,
        use_e_notation: true,
        use_mixed_numbers: false,
        radix: Radix::Octal,
        complex_display: ComplexDisplay::CartesianJ,
        exponential_threshold: 5,
        zero_threshold: 16,
        complex_threshold: 12,
        matrix: MatrixFormat {
            expand_nested_arrays: true,
            show_indices: true,
            offset: TableCoordinate::new(7, 8),
            size: TableSize::new(9, 10),
        },
        unit: UnitFormat {
            format_units: false,
            simplify_units: false,
            fractional_unit_exponent: true,
        },
    };
    let override_format = ResultFormatOverride {
        precision: Some(2),
        radix: Some(Radix::Binary),
        matrix: Some(MatrixFormatOverride {
            show_indices: Some(false),
            size: Some(TableSize::new(2, 2)),
            ..MatrixFormatOverride::default()
        }),
        unit: Some(UnitFormatOverride {
            simplify_units: Some(true),
            ..UnitFormatOverride::default()
        }),
        ..ResultFormatOverride::default()
    };
    let merged = base.apply_override(&override_format);
    assert_eq!(merged.precision, 2);
    assert_eq!(merged.radix, Radix::Binary);
    assert_eq!(merged.number_style, NumberStyle::Engineering);
    assert_eq!(merged.complex_display, ComplexDisplay::CartesianJ);
    assert_eq!(merged.matrix.offset, TableCoordinate::new(7, 8));
    assert_eq!(merged.matrix.size, TableSize::new(2, 2));
    assert!(!merged.matrix.show_indices);
    assert!(merged.matrix.expand_nested_arrays);
    assert!(merged.unit.simplify_units);
    assert!(!merged.unit.format_units);
    assert!(merged.unit.fractional_unit_exponent);
    assert_eq!(override_format.apply_to(&base), merged);

    let empty = ResultFormatOverride::default();
    assert!(empty.is_empty());
    assert_eq!(empty.apply_to(&base), base);
    assert_eq!(base.apply_override(&empty), base);
}

#[test]
fn every_enum_variant_round_trips_through_mcrab() {
    let number_styles = [
        NumberStyle::General,
        NumberStyle::Decimal,
        NumberStyle::Scientific,
        NumberStyle::Engineering,
        NumberStyle::Fraction,
        NumberStyle::Percent,
    ];
    let radixes = [
        Radix::Decimal,
        Radix::Binary,
        Radix::Octal,
        Radix::Hexadecimal,
    ];
    let complex = [
        ComplexDisplay::CartesianI,
        ComplexDisplay::CartesianJ,
        ComplexDisplay::PolarRadians,
        ComplexDisplay::PolarPiRadians,
        ComplexDisplay::PolarDegrees,
    ];
    let policies = [ZeroOverZeroPolicy::Error, ZeroOverZeroPolicy::Zero];

    for style in number_styles {
        let mut ws = Worksheet::new("");
        ws.result_format.number_style = style;
        let loaded = from_mcrab_str(&to_mcrab_string(&ws).unwrap()).unwrap();
        assert_eq!(loaded.result_format.number_style, style);
        assert_eq!(loaded, ws);
    }
    for radix in radixes {
        let mut ws = Worksheet::new("");
        ws.result_format.radix = radix;
        let loaded = from_mcrab_str(&to_mcrab_string(&ws).unwrap()).unwrap();
        assert_eq!(loaded.result_format.radix, radix);
        assert_eq!(loaded, ws);
    }
    for display in complex {
        let mut ws = Worksheet::new("");
        ws.result_format.complex_display = display;
        let loaded = from_mcrab_str(&to_mcrab_string(&ws).unwrap()).unwrap();
        assert_eq!(loaded.result_format.complex_display, display);
        assert_eq!(loaded, ws);
    }
    for policy in policies {
        let mut ws = Worksheet::new("");
        ws.calculation.zero_over_zero = policy;
        let loaded = from_mcrab_str(&to_mcrab_string(&ws).unwrap()).unwrap();
        assert_eq!(loaded.calculation.zero_over_zero, policy);
        assert_eq!(loaded, ws);
    }

    assert_eq!(
        "general".parse::<NumberStyle>().unwrap(),
        NumberStyle::General
    );
    assert_eq!(
        "decimal".parse::<NumberStyle>().unwrap(),
        NumberStyle::Decimal
    );
    assert_eq!(
        "scientific".parse::<NumberStyle>().unwrap(),
        NumberStyle::Scientific
    );
    assert_eq!(
        "engineering".parse::<NumberStyle>().unwrap(),
        NumberStyle::Engineering
    );
    assert_eq!(
        "fraction".parse::<NumberStyle>().unwrap(),
        NumberStyle::Fraction
    );
    assert_eq!(
        "percent".parse::<NumberStyle>().unwrap(),
        NumberStyle::Percent
    );
    assert!("bogus".parse::<NumberStyle>().is_err());

    assert_eq!("dec".parse::<Radix>().unwrap(), Radix::Decimal);
    assert_eq!("decimal".parse::<Radix>().unwrap(), Radix::Decimal);
    assert_eq!("bin".parse::<Radix>().unwrap(), Radix::Binary);
    assert_eq!("binary".parse::<Radix>().unwrap(), Radix::Binary);
    assert_eq!("oct".parse::<Radix>().unwrap(), Radix::Octal);
    assert_eq!("octal".parse::<Radix>().unwrap(), Radix::Octal);
    assert_eq!("hex".parse::<Radix>().unwrap(), Radix::Hexadecimal);
    assert_eq!("hexadecimal".parse::<Radix>().unwrap(), Radix::Hexadecimal);
    assert!("base7".parse::<Radix>().is_err());
    assert_eq!(Radix::Binary.base(), 2);
    assert_eq!(Radix::Octal.base(), 8);
    assert_eq!(Radix::Hexadecimal.base(), 16);
    assert_eq!(Radix::Decimal.base(), 10);
    assert_eq!(Radix::Binary.prefix(), "0b");
    assert_eq!(Radix::Octal.prefix(), "0o");
    assert_eq!(Radix::Hexadecimal.prefix(), "0x");
    assert_eq!(Radix::Decimal.prefix(), "");
    assert_eq!(Radix::Binary.suffix(), "b");
    assert_eq!(Radix::Octal.suffix(), "o");
    assert_eq!(Radix::Hexadecimal.suffix(), "h");
    assert_eq!(Radix::Decimal.suffix(), "");

    for (token, expected) in [
        ("i", ComplexDisplay::CartesianI),
        ("j", ComplexDisplay::CartesianJ),
        ("polarRadians", ComplexDisplay::PolarRadians),
        ("polarPiRadians", ComplexDisplay::PolarPiRadians),
        ("polarDegrees", ComplexDisplay::PolarDegrees),
    ] {
        assert_eq!(token.parse::<ComplexDisplay>().unwrap(), expected);
    }
    assert!("polar".parse::<ComplexDisplay>().is_err());
    assert_eq!(
        "error".parse::<ZeroOverZeroPolicy>().unwrap(),
        ZeroOverZeroPolicy::Error
    );
    assert_eq!(
        "zero".parse::<ZeroOverZeroPolicy>().unwrap(),
        ZeroOverZeroPolicy::Zero
    );
    assert_eq!(
        "0".parse::<ZeroOverZeroPolicy>().unwrap(),
        ZeroOverZeroPolicy::Zero
    );
    assert!("one".parse::<ZeroOverZeroPolicy>().is_err());
}

#[test]
fn partial_objects_and_token_aliases_are_accepted() {
    let mut doc = minimal_doc();
    doc["settings"]["calculation"] = json!({"origin": 1, "zero_over_zero": "0"});
    doc["settings"]["result_format"] = json!({
        "number_style": "scientific",
        "precision": 7,
        "matrix": {"show_indices": true},
        "unit": {"format_units": false}
    });
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "math",
        "statement": {"kind": "evaluate", "expr": {"kind": "number", "value": 1.0}},
        "disable_calc": true,
        "display_unit": "m",
        "result_format": {
            "radix": "binary",
            "matrix": {"size": {"rows": 2, "columns": 3}},
            "unit": {"simplify_units": false}
        }
    }]);
    let loaded = parse_doc(&doc).unwrap();
    assert_eq!(loaded.calculation.origin, 1);
    assert_eq!(loaded.calculation.tol, 1e-3);
    assert!(loaded.calculation.auto_recalculate);
    assert_eq!(loaded.calculation.zero_over_zero, ZeroOverZeroPolicy::Zero);
    assert_eq!(loaded.result_format.number_style, NumberStyle::Scientific);
    assert_eq!(loaded.result_format.precision, 7);
    assert_eq!(
        loaded.result_format.complex_display,
        ComplexDisplay::CartesianI
    );
    assert!(loaded.result_format.matrix.show_indices);
    assert_eq!(loaded.result_format.matrix.size, TableSize::new(1, 1));
    assert_eq!(
        loaded.result_format.matrix.offset,
        TableCoordinate::new(0, 0)
    );
    assert!(!loaded.result_format.unit.format_units);
    assert!(loaded.result_format.unit.simplify_units);
    let region = loaded.region(0).unwrap();
    assert!(region.disable_calc);
    assert!(!region.show_border);
    assert_eq!(region.display_unit.as_deref(), Some("m"));
    let region_format = region.result_format.as_ref().unwrap();
    assert_eq!(region_format.radix, Some(Radix::Binary));
    assert_eq!(
        region_format.matrix,
        Some(MatrixFormatOverride {
            size: Some(TableSize::new(2, 3)),
            ..MatrixFormatOverride::default()
        })
    );
    assert_eq!(
        region_format.unit,
        Some(UnitFormatOverride {
            simplify_units: Some(false),
            ..UnitFormatOverride::default()
        })
    );

    let canonical = to_mcrab_string(&loaded).unwrap();
    assert!(canonical.contains("\"radix\": \"bin\""));
    assert!(canonical.contains("\"zero_over_zero\": \"zero\""));
    let reloaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(reloaded, loaded);
}

#[test]
fn unknown_fields_in_new_settings_and_regions_are_rejected() {
    let mut doc = minimal_doc();
    doc["settings"]["calculation"] = json!({"extra": 1});
    expect_validation(parse_doc(&doc).unwrap_err(), "settings.calculation.extra");

    let mut doc = minimal_doc();
    doc["settings"]["result_format"] = json!({"extra": 1});
    expect_validation(parse_doc(&doc).unwrap_err(), "settings.result_format.extra");

    let mut doc = minimal_doc();
    doc["settings"]["result_format"] = json!({"matrix": {"extra": 1}});
    expect_validation(
        parse_doc(&doc).unwrap_err(),
        "settings.result_format.matrix.extra",
    );

    let mut doc = minimal_doc();
    doc["settings"]["result_format"] = json!({"unit": {"extra": 1}});
    expect_validation(
        parse_doc(&doc).unwrap_err(),
        "settings.result_format.unit.extra",
    );

    let region = |extra: Value| {
        json!([{
            "id": 0,
            "page": 0,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "text",
            "text": "",
            "result_format": extra
        }])
    };
    let mut doc = minimal_doc();
    doc["regions"] = region(json!({"extra": 1}));
    expect_validation(
        parse_doc(&doc).unwrap_err(),
        "regions[0].result_format.extra",
    );

    let mut doc = minimal_doc();
    doc["regions"] = region(json!({"matrix": {"extra": 1}}));
    expect_validation(
        parse_doc(&doc).unwrap_err(),
        "regions[0].result_format.matrix.extra",
    );

    let mut doc = minimal_doc();
    doc["regions"] = region(json!({"unit": {"extra": 1}}));
    expect_validation(
        parse_doc(&doc).unwrap_err(),
        "regions[0].result_format.unit.extra",
    );

    let mut doc = minimal_doc();
    doc["regions"] = json!([{
        "id": 0,
        "page": 0,
        "position": {"x": 0.0, "y": 0.0},
        "kind": "text",
        "text": "",
        "extra": true
    }]);
    expect_validation(parse_doc(&doc).unwrap_err(), "regions[0].extra");
}

#[test]
fn malformed_new_settings_report_path_qualified_errors() {
    let cases: &[(&str, Value, &str)] = &[
        (
            "calculation",
            json!("not-an-object"),
            "settings.calculation",
        ),
        (
            "calculation",
            json!({"origin": 1.5}),
            "settings.calculation.origin",
        ),
        (
            "calculation",
            json!({"origin": "1"}),
            "settings.calculation.origin",
        ),
        (
            "calculation",
            json!({"origin": 2147483648_i64}),
            "settings.calculation.origin",
        ),
        (
            "calculation",
            json!({"tol": true}),
            "settings.calculation.tol",
        ),
        (
            "calculation",
            json!({"tol": 1.5}),
            "settings.calculation.tol",
        ),
        (
            "calculation",
            json!({"ctol": -0.1}),
            "settings.calculation.ctol",
        ),
        (
            "calculation",
            json!({"random_seed": -1}),
            "settings.calculation.random_seed",
        ),
        (
            "calculation",
            json!({"random_seed": 1.5}),
            "settings.calculation.random_seed",
        ),
        (
            "calculation",
            json!({"auto_recalculate": "yes"}),
            "settings.calculation.auto_recalculate",
        ),
        (
            "calculation",
            json!({"strict_singularity_check": 1}),
            "settings.calculation.strict_singularity_check",
        ),
        (
            "calculation",
            json!({"exact_boolean": null}),
            "settings.calculation.exact_boolean",
        ),
        (
            "calculation",
            json!({"units_in_symbolics": 0}),
            "settings.calculation.units_in_symbolics",
        ),
        (
            "calculation",
            json!({"constants_in_symbolics": []}),
            "settings.calculation.constants_in_symbolics",
        ),
        (
            "calculation",
            json!({"zero_over_zero": "maybe"}),
            "settings.calculation.zero_over_zero",
        ),
        (
            "calculation",
            json!({"zero_over_zero": 0}),
            "settings.calculation.zero_over_zero",
        ),
    ];
    for (field, value, expected) in cases {
        let mut doc = minimal_doc();
        if *field == "calculation" {
            doc["settings"]["calculation"] = value.clone();
        }
        expect_validation(parse_doc(&doc).unwrap_err(), expected);
    }

    let result_cases: &[(Value, &str)] = &[
        (json!("bad"), "settings.result_format"),
        (
            json!({"number_style": "compact"}),
            "settings.result_format.number_style",
        ),
        (
            json!({"number_style": 1}),
            "settings.result_format.number_style",
        ),
        (json!({"precision": 16}), "settings.result_format.precision"),
        (json!({"precision": -1}), "settings.result_format.precision"),
        (
            json!({"precision": 1.5}),
            "settings.result_format.precision",
        ),
        (
            json!({"show_trailing_zeros": 1}),
            "settings.result_format.show_trailing_zeros",
        ),
        (
            json!({"use_e_notation": "true"}),
            "settings.result_format.use_e_notation",
        ),
        (
            json!({"use_mixed_numbers": []}),
            "settings.result_format.use_mixed_numbers",
        ),
        (json!({"radix": "base7"}), "settings.result_format.radix"),
        (
            json!({"complex_display": "polar"}),
            "settings.result_format.complex_display",
        ),
        (
            json!({"exponential_threshold": 16}),
            "settings.result_format.exponential_threshold",
        ),
        (
            json!({"zero_threshold": 308}),
            "settings.result_format.zero_threshold",
        ),
        (
            json!({"complex_threshold": 308}),
            "settings.result_format.complex_threshold",
        ),
        (json!({"matrix": false}), "settings.result_format.matrix"),
        (
            json!({"matrix": {"expand_nested_arrays": 1}}),
            "settings.result_format.matrix.expand_nested_arrays",
        ),
        (
            json!({"matrix": {"show_indices": "yes"}}),
            "settings.result_format.matrix.show_indices",
        ),
        (
            json!({"matrix": {"offset": {"row": 1}}}),
            "settings.result_format.matrix.offset.column",
        ),
        (
            json!({"matrix": {"offset": {"row": -1, "column": 0}}}),
            "settings.result_format.matrix.offset.row",
        ),
        (
            json!({"matrix": {"size": {"rows": 0, "columns": 1}}}),
            "settings.result_format.matrix.size.rows",
        ),
        (
            json!({"matrix": {"size": {"rows": 1, "columns": 0}}}),
            "settings.result_format.matrix.size.columns",
        ),
        (
            json!({"matrix": {"size": {"rows": 1}}}),
            "settings.result_format.matrix.size.columns",
        ),
        (json!({"unit": []}), "settings.result_format.unit"),
        (
            json!({"unit": {"format_units": "no"}}),
            "settings.result_format.unit.format_units",
        ),
        (
            json!({"unit": {"simplify_units": 0}}),
            "settings.result_format.unit.simplify_units",
        ),
        (
            json!({"unit": {"fractional_unit_exponent": 1}}),
            "settings.result_format.unit.fractional_unit_exponent",
        ),
    ];
    for (value, expected) in result_cases {
        let mut doc = minimal_doc();
        doc["settings"]["result_format"] = value.clone();
        expect_validation(parse_doc(&doc).unwrap_err(), expected);
    }
}

#[test]
fn malformed_region_settings_report_path_qualified_errors() {
    let base_region = |extra: Value| {
        let mut region = json!({
            "id": 0,
            "page": 0,
            "position": {"x": 0.0, "y": 0.0},
            "kind": "text",
            "text": ""
        });
        if let Value::Object(map) = extra {
            for (key, value) in map {
                region[key] = value;
            }
        }
        region
    };
    let parse_region = |extra: Value| {
        let mut doc = minimal_doc();
        doc["regions"] = json!([base_region(extra)]);
        parse_doc(&doc)
    };

    expect_validation(
        parse_region(json!({"disable_calc": 1})).unwrap_err(),
        "regions[0].disable_calc",
    );
    expect_validation(
        parse_region(json!({"show_border": "yes"})).unwrap_err(),
        "regions[0].show_border",
    );
    expect_validation(
        parse_region(json!({"optimize": []})).unwrap_err(),
        "regions[0].optimize",
    );
    expect_validation(
        parse_region(json!({"display_unit": 4})).unwrap_err(),
        "regions[0].display_unit",
    );
    expect_validation(
        parse_region(json!({"display_unit": ""})).unwrap_err(),
        "regions[0].display_unit",
    );
    expect_validation(
        parse_region(json!({"display_unit": "   "})).unwrap_err(),
        "regions[0].display_unit",
    );
    expect_validation(
        parse_region(json!({"result_format": "bad"})).unwrap_err(),
        "regions[0].result_format",
    );
    expect_validation(
        parse_region(json!({"result_format": {"precision": 16}})).unwrap_err(),
        "regions[0].result_format.precision",
    );
    expect_validation(
        parse_region(json!({"result_format": {"exponential_threshold": 16}})).unwrap_err(),
        "regions[0].result_format.exponential_threshold",
    );
    expect_validation(
        parse_region(json!({"result_format": {"zero_threshold": 308}})).unwrap_err(),
        "regions[0].result_format.zero_threshold",
    );
    expect_validation(
        parse_region(json!({"result_format": {"complex_threshold": 308}})).unwrap_err(),
        "regions[0].result_format.complex_threshold",
    );
    expect_validation(
        parse_region(json!({"result_format": {"number_style": "bad"}})).unwrap_err(),
        "regions[0].result_format.number_style",
    );
    expect_validation(
        parse_region(json!({"result_format": {"radix": "bad"}})).unwrap_err(),
        "regions[0].result_format.radix",
    );
    expect_validation(
        parse_region(json!({"result_format": {"complex_display": "bad"}})).unwrap_err(),
        "regions[0].result_format.complex_display",
    );
    expect_validation(
        parse_region(json!({"result_format": {"matrix": {"size": {"rows": 0, "columns": 1}}}}))
            .unwrap_err(),
        "regions[0].result_format.matrix.size.rows",
    );
    expect_validation(
        parse_region(json!({"result_format": {"matrix": {"size": {"rows": 1, "columns": 0}}}}))
            .unwrap_err(),
        "regions[0].result_format.matrix.size.columns",
    );
    expect_validation(
        parse_region(json!({"result_format": {"matrix": {"offset": {"row": 0, "column": -1}}}}))
            .unwrap_err(),
        "regions[0].result_format.matrix.offset.column",
    );
    expect_validation(
        parse_region(json!({"result_format": {"unit": {"format_units": 1}}})).unwrap_err(),
        "regions[0].result_format.unit.format_units",
    );
}

#[test]
fn serialization_rejects_out_of_range_model_values_with_paths() {
    let mut worksheet = Worksheet::new("invalid");
    worksheet.calculation.tol = 1.5;
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "settings.calculation.tol",
    );
    worksheet.calculation.tol = 1e-3;
    worksheet.calculation.ctol = f64::NAN;
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "settings.calculation.ctol",
    );
    worksheet.calculation.ctol = 1e-3;

    worksheet.result_format.precision = 16;
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "settings.result_format.precision",
    );
    worksheet.result_format.precision = 3;
    worksheet.result_format.exponential_threshold = 16;
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "settings.result_format.exponential_threshold",
    );
    worksheet.result_format.exponential_threshold = 3;
    worksheet.result_format.zero_threshold = 308;
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "settings.result_format.zero_threshold",
    );
    worksheet.result_format.zero_threshold = 15;
    worksheet.result_format.complex_threshold = 308;
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "settings.result_format.complex_threshold",
    );
    worksheet.result_format.complex_threshold = 10;
    worksheet.result_format.matrix.size.rows = 0;
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "settings.result_format.matrix.size.rows",
    );
    worksheet.result_format.matrix.size.rows = 1;

    let id = worksheet.add(Position::default(), RegionKind::Text(String::new()));
    worksheet.region_mut(id).unwrap().display_unit = Some(" ".to_string());
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "regions[0].display_unit",
    );
    worksheet.region_mut(id).unwrap().display_unit = None;
    worksheet.region_mut(id).unwrap().result_format = Some(ResultFormatOverride {
        precision: Some(16),
        ..ResultFormatOverride::default()
    });
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "regions[0].result_format.precision",
    );
    worksheet.region_mut(id).unwrap().result_format = Some(ResultFormatOverride {
        matrix: Some(MatrixFormatOverride {
            size: Some(TableSize {
                rows: 1,
                columns: 0,
            }),
            ..MatrixFormatOverride::default()
        }),
        ..ResultFormatOverride::default()
    });
    expect_validation(
        to_mcrab_string(&worksheet).unwrap_err(),
        "regions[0].result_format.matrix.size.columns",
    );
}

#[test]
fn duplicate_region_preserves_new_region_settings() {
    let mut worksheet = Worksheet::new("duplicate");
    let source = worksheet.add(Position { x: 1.0, y: 2.0 }, RegionKind::Text("x".into()));
    {
        let region = worksheet.region_mut(source).unwrap();
        region.disable_calc = true;
        region.show_border = true;
        region.optimize = true;
        region.display_unit = Some("mm".to_string());
        region.result_format = Some(full_override());
    }
    let copy = worksheet.duplicate_region(source).unwrap();
    let mut expected = worksheet.region(source).unwrap().clone();
    expected.id = copy;
    assert_eq!(worksheet.region(copy).unwrap(), &expected);
    let canonical = to_mcrab_string(&worksheet).unwrap();
    let loaded = from_mcrab_str(&canonical).unwrap();
    assert_eq!(loaded, worksheet);
    assert_eq!(
        loaded.region(copy).unwrap().display_unit.as_deref(),
        Some("mm")
    );
    assert_eq!(
        loaded.region(copy).unwrap().result_format,
        Some(full_override())
    );
    // Replacing the kind keeps the per-region settings.
    assert!(
        worksheet
            .replace_region_kind(copy, RegionKind::Text("changed".into()))
            .is_some()
    );
    let region = worksheet.region(copy).unwrap();
    assert!(region.disable_calc);
    assert_eq!(region.display_unit.as_deref(), Some("mm"));
}
