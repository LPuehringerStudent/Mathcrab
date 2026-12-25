use std::collections::BTreeSet;

use mathcrab_core::{
    BinOp, CompareOp, Environment, Expr, LogicalOp, Statement, Value, is_valid_identifier,
};
use mathcrab_document::RegionKind;
use mathcrab_parser::parse_statement;
use mathcrab_testkit::generators::{
    GenConfig, Generator, expr_from_seed, expression_source_from_seed, source_from_seed,
    worksheet_from_seed,
};
use mathcrab_testkit::harness::{
    assert_source, check_invalid_mcrab, check_invalid_source, check_mcrab_bytes_roundtrip,
    check_mcrab_roundtrip, check_parser_roundtrip_expr, check_quantity_adapter, check_source,
    check_worksheet_eval, expect_valid,
};
use mathcrab_units::{lookup_unit_info, unit_symbols};

const SEEDS: &[u64] = &[0, 1, 2, 7, 42, 123, 0xDEAD_BEEF, u64::MAX];
const COVERAGE_SEEDS: std::ops::Range<u64> = 0..32;

#[derive(Default)]
struct AstStats {
    max_depth: usize,
    nodes: usize,
    has_zero: bool,
    has_fractional: bool,
    has_negative: bool,
    has_pi: bool,
    has_e: bool,
    has_i: bool,
    has_j: bool,
    affine_units: BTreeSet<String>,
    units: BTreeSet<String>,
    has_prefixed_unit: bool,
    has_add: bool,
    has_sub: bool,
    has_mul: bool,
    has_div: bool,
    has_pow: bool,
    compare_ops: BTreeSet<String>,
    logical_ops: BTreeSet<String>,
    has_not: bool,
    has_bool_literal: bool,
    strings: Vec<String>,
    vector_empty: bool,
    vector_nonempty: bool,
    matrices: usize,
    ranges_stepped: usize,
    ranges_plain: usize,
    index_single: usize,
    index_double: usize,
    call_names: BTreeSet<String>,
    has_to_unit: bool,
    has_if: bool,
    has_temp_interval_op: bool,
    has_temp_point_diff: bool,
}

impl AstStats {
    fn observe_expr(&mut self, expr: &Expr) {
        self.visit(expr, 1);
    }

    fn note_ident(&mut self, name: &str) {
        match name {
            "pi" => self.has_pi = true,
            "e" => self.has_e = true,
            "i" => self.has_i = true,
            "j" => self.has_j = true,
            _ => {}
        }
        if let Some(info) = lookup_unit_info(name) {
            self.units.insert(name.to_string());
            let base_symbols = unit_symbols();
            if !base_symbols.contains(&name) {
                self.has_prefixed_unit = true;
            }
            let _ = info;
        }
    }

    fn note_string(&mut self, text: &str) {
        if self.strings.len() < 4096 {
            self.strings.push(text.to_string());
        }
    }

    fn visit(&mut self, expr: &Expr, depth: usize) -> usize {
        self.max_depth = self.max_depth.max(depth);
        self.nodes += 1;
        match expr {
            Expr::Number(value) => {
                if *value == 0.0 {
                    self.has_zero = true;
                }
                if value.fract() != 0.0 {
                    self.has_fractional = true;
                }
                if *value < 0.0 {
                    self.has_negative = true;
                }
                depth
            }
            Expr::Bool(_) => {
                self.has_bool_literal = true;
                depth
            }
            Expr::String(text) => {
                self.note_string(text);
                depth
            }
            Expr::AffineQuantity { value, unit } => {
                self.affine_units.insert(unit.clone());
                if *value < 0.0 {
                    self.has_negative = true;
                }
                depth
            }
            Expr::Ident(name) => {
                self.note_ident(name);
                depth
            }
            Expr::Neg(inner) => {
                self.has_negative = true;
                self.visit(inner, depth + 1)
            }
            Expr::Not(inner) => {
                self.has_not = true;
                self.visit(inner, depth + 1)
            }
            Expr::Call { name, args } => {
                self.call_names.insert(name.clone());
                if name == "to_unit" {
                    self.has_to_unit = true;
                }
                if name == "if" {
                    self.has_if = true;
                }
                let mut max = depth;
                for arg in args {
                    max = max.max(self.visit(arg, depth + 1));
                }
                max
            }
            Expr::Binary { op, lhs, rhs } => {
                match op {
                    BinOp::Add => self.has_add = true,
                    BinOp::Sub => self.has_sub = true,
                    BinOp::Mul => self.has_mul = true,
                    BinOp::Div => self.has_div = true,
                    BinOp::Pow => self.has_pow = true,
                }
                if matches!(op, BinOp::Add | BinOp::Sub)
                    && (contains_affine(lhs) || contains_affine(rhs))
                {
                    if matches!(lhs.as_ref(), Expr::AffineQuantity { .. })
                        && matches!(rhs.as_ref(), Expr::AffineQuantity { .. })
                    {
                        self.has_temp_point_diff = true;
                    } else {
                        self.has_temp_interval_op = true;
                    }
                }
                let left = self.visit(lhs, depth + 1);
                let right = self.visit(rhs, depth + 1);
                left.max(right)
            }
            Expr::Compare { op, lhs, rhs } => {
                self.compare_ops.insert(
                    match op {
                        CompareOp::Eq => "eq",
                        CompareOp::Ne => "ne",
                        CompareOp::Lt => "lt",
                        CompareOp::Le => "le",
                        CompareOp::Gt => "gt",
                        CompareOp::Ge => "ge",
                    }
                    .to_string(),
                );
                let left = self.visit(lhs, depth + 1);
                let right = self.visit(rhs, depth + 1);
                left.max(right)
            }
            Expr::Logical { op, lhs, rhs } => {
                self.logical_ops.insert(
                    match op {
                        LogicalOp::And => "and",
                        LogicalOp::Or => "or",
                    }
                    .to_string(),
                );
                let left = self.visit(lhs, depth + 1);
                let right = self.visit(rhs, depth + 1);
                left.max(right)
            }
            Expr::Vector(items) => {
                if items.is_empty() {
                    self.vector_empty = true;
                } else {
                    self.vector_nonempty = true;
                }
                let mut max = depth;
                for item in items {
                    max = max.max(self.visit(item, depth + 1));
                }
                max
            }
            Expr::Matrix { rows, cols, data } => {
                self.matrices += 1;
                assert_eq!(data.len(), rows * cols, "matrix shape invariant");
                let mut max = depth;
                for item in data {
                    max = max.max(self.visit(item, depth + 1));
                }
                max
            }
            Expr::Range { start, next, end } => {
                if next.is_some() {
                    self.ranges_stepped += 1;
                } else {
                    self.ranges_plain += 1;
                }
                let mut max = self.visit(start, depth + 1);
                if let Some(next) = next {
                    max = max.max(self.visit(next, depth + 1));
                }
                max.max(self.visit(end, depth + 1))
            }
            Expr::Index { target, indices } => {
                if indices.len() == 1 {
                    self.index_single += 1;
                } else if indices.len() == 2 {
                    self.index_double += 1;
                }
                let mut max = self.visit(target, depth + 1);
                for index in indices {
                    max = max.max(self.visit(index, depth + 1));
                }
                max
            }
            Expr::Derivative { .. }
            | Expr::PartialDerivative { .. }
            | Expr::Integral { .. }
            | Expr::Summation { .. }
            | Expr::Product { .. }
            | Expr::Gradient { .. }
            | Expr::Limit { .. }
            | Expr::Program(_) => depth,
        }
    }
}

fn contains_affine(expr: &Expr) -> bool {
    match expr {
        Expr::AffineQuantity { .. } => true,
        Expr::Neg(inner) | Expr::Not(inner) => contains_affine(inner),
        Expr::Call { args, .. } => args.iter().any(contains_affine),
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => contains_affine(lhs) || contains_affine(rhs),
        Expr::Vector(items) => items.iter().any(contains_affine),
        Expr::Matrix { data, .. } => data.iter().any(contains_affine),
        Expr::Range { start, next, end } => {
            contains_affine(start)
                || next.as_deref().is_some_and(contains_affine)
                || contains_affine(end)
        }
        Expr::Index { target, indices } => {
            contains_affine(target) || indices.iter().any(contains_affine)
        }
        Expr::Number(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::Ident(_)
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => false,
    }
}

#[test]
fn typed_generators_are_deterministic_and_satisfy_invariants() {
    for &seed in SEEDS {
        let mut a = Generator::from_seed(seed);
        let mut b = Generator::from_seed(seed);
        let exprs_a = [
            a.number_expr(),
            a.quantity_expr(),
            a.temperature_expr(),
            a.bool_expr(),
            a.string_expr(),
            a.vector_expr(),
            a.matrix_expr(),
            a.range_expr(),
            a.index_expr(),
            a.array_builtin_expr(),
            a.expr(),
            a.expr(),
        ];
        let exprs_b = [
            b.number_expr(),
            b.quantity_expr(),
            b.temperature_expr(),
            b.bool_expr(),
            b.string_expr(),
            b.vector_expr(),
            b.matrix_expr(),
            b.range_expr(),
            b.index_expr(),
            b.array_builtin_expr(),
            b.expr(),
            b.expr(),
        ];
        assert_eq!(exprs_a, exprs_b, "seed={seed} expression stream drifted");
        for (index, expr) in exprs_a.iter().enumerate() {
            Environment::new().eval(expr).unwrap_or_else(|error| {
                panic!("seed={seed} typed expr {index} failed: {error}; {expr:?}")
            });
            expect_valid(check_parser_roundtrip_expr(
                seed,
                &format!("typed expr {index}"),
                expr,
            ));
            expect_valid(check_quantity_adapter(
                seed,
                &format!("quantity adapter {index}"),
                expr,
            ));
        }

        let statement_a = Generator::from_seed(seed).statement();
        let statement_b = Generator::from_seed(seed).statement();
        assert_eq!(statement_a, statement_b);
        expect_valid(mathcrab_testkit::harness::check_parser_roundtrip_statement(
            seed,
            "generated statement",
            &statement_a,
        ));
        assert_eq!(
            expr_from_seed(seed, &GenConfig::default()),
            Generator::from_seed(seed).expr()
        );
        assert_eq!(
            expression_source_from_seed(seed, &GenConfig::default()),
            Generator::from_seed(seed).source_expression()
        );
        let source_a = source_from_seed(seed, &GenConfig::default());
        let source_b = Generator::from_seed(seed).source();
        assert_eq!(source_a, source_b);
        let values = expect_valid(check_source(seed, "generated script", &source_a));
        assert_eq!(values.len(), source_a.lines().count());

        let worksheet_a = worksheet_from_seed(seed, &GenConfig::default());
        let worksheet_b = Generator::from_seed(seed).worksheet();
        assert_eq!(worksheet_a, worksheet_b);
        let bytes = expect_valid(check_mcrab_roundtrip(
            seed,
            "generated worksheet",
            &worksheet_a,
        ));
        let loaded = expect_valid(check_mcrab_bytes_roundtrip(
            seed,
            "generated mcrab bytes",
            &bytes,
        ));
        assert_eq!(loaded, worksheet_a);
        expect_valid(check_worksheet_eval(
            seed,
            "generated worksheet eval",
            &worksheet_a,
        ));
    }
}

#[test]
fn generated_corpus_covers_all_merged_feature_categories() {
    let mut ast = AstStats::default();
    let mut all_literals = BTreeSet::new();
    let mut source_features = SourceFeatures::default();

    for seed in COVERAGE_SEEDS {
        let mut generator = Generator::from_seed(seed);
        let exprs = [
            generator.number_expr(),
            generator.number_expr(),
            generator.quantity_expr(),
            generator.quantity_expr(),
            generator.temperature_expr(),
            generator.temperature_expr(),
            generator.bool_expr(),
            generator.bool_expr(),
            generator.string_expr(),
            generator.string_expr(),
            generator.vector_expr(),
            generator.vector_expr(),
            generator.matrix_expr(),
            generator.range_expr(),
            generator.range_expr(),
            generator.index_expr(),
            generator.index_expr(),
            generator.array_builtin_expr(),
            generator.expr(),
            generator.expr(),
            generator.expr(),
        ];
        for expr in &exprs {
            ast.observe_expr(expr);
        }
        let mut literal_gen = Generator::from_seed(seed);
        for _ in 0..8 {
            let literal = literal_gen.literal_source();
            expect_valid(check_source(seed, "generated literal", &literal));
            all_literals.insert(literal);
        }
        let script = Generator::from_seed(seed).source();
        source_features.observe_script(&script);
    }

    assert!(ast.has_zero, "no zero literal generated");
    assert!(ast.has_fractional, "no fractional literal generated");
    assert!(ast.has_negative, "no negative value generated");
    assert!(ast.has_pi && ast.has_e, "missing pi/e constants");
    assert!(ast.has_i && ast.has_j, "missing complex i/j literals");
    for unit in ["°C", "degC", "°F", "degF"] {
        assert!(
            ast.affine_units.contains(unit),
            "missing affine unit {unit}; saw {:?}",
            ast.affine_units
        );
    }
    assert!(ast.has_temp_interval_op, "missing temperature interval ops");
    assert!(ast.has_temp_point_diff, "missing temperature point diff");
    assert!(ast.has_prefixed_unit, "missing metric-prefixed unit");
    assert!(!ast.units.is_empty(), "no units observed");
    assert!(ast.has_add && ast.has_sub && ast.has_mul && ast.has_div && ast.has_pow);
    assert_eq!(
        ast.compare_ops.len(),
        6,
        "not all compare ops: {:?}",
        ast.compare_ops
    );
    assert_eq!(ast.logical_ops.len(), 2, "not all logical ops");
    assert!(ast.has_not, "missing boolean negation");
    assert!(ast.has_bool_literal, "missing boolean literal");
    assert!(ast.vector_empty && ast.vector_nonempty, "vector coverage");
    assert!(ast.matrices > 0, "missing matrices");
    assert!(
        ast.ranges_plain > 0 && ast.ranges_stepped > 0,
        "range coverage"
    );
    assert!(
        ast.index_single > 0 && ast.index_double > 0,
        "index coverage"
    );
    assert!(ast.has_to_unit, "missing to_unit");
    assert!(ast.has_if, "missing if builtin");
    for builtin in [
        "sin",
        "sqrt",
        "to_unit",
        "sum",
        "product",
        "values",
        "rows",
        "cols",
        "length",
        "transpose",
        "dot",
        "cross",
        "min",
        "max",
        "atan2",
        "mod",
        "abs",
        "re",
        "im",
        "conj",
        "arg",
        "polar",
    ] {
        let needed = matches!(
            builtin,
            "sin"
                | "sqrt"
                | "to_unit"
                | "sum"
                | "values"
                | "rows"
                | "cols"
                | "length"
                | "transpose"
                | "dot"
                | "cross"
                | "min"
                | "max"
                | "if"
                | "abs"
                | "conj"
        );
        if needed {
            assert!(
                ast.call_names.contains(builtin),
                "missing builtin {builtin}; saw {:?}",
                ast.call_names
            );
        }
    }
    assert!(
        ast.strings.iter().any(|s| s.is_empty()),
        "missing empty string"
    );
    assert!(
        ast.strings
            .iter()
            .any(|s| s.chars().any(|ch| ch.is_control())),
        "missing control-character string"
    );
    assert!(
        ast.strings
            .iter()
            .any(|s| s.contains('"') && s.contains('\\')),
        "missing escaped quote/backslash string"
    );
    assert!(
        ast.strings.iter().any(|s| !s.is_ascii()),
        "missing unicode string"
    );

    for expected in [
        "0", "-0", "42", "-17", ".5", "2e3", "1e-9", "pi", "i", "j", "true",
    ] {
        assert!(
            all_literals.contains(expected),
            "literal {expected} never generated; saw {all_literals:?}"
        );
    }
    assert!(
        all_literals
            .iter()
            .any(|s| s.contains('e') || s.contains('E')),
        "no scientific literal"
    );

    source_features.assert_covered();
    assert!(ast.nodes > 0);
}

#[derive(Default)]
struct SourceFeatures {
    functions: usize,
    recursive_functions: BTreeSet<String>,
    captures: usize,
    vectors_indexed: usize,
    matrices_indexed: usize,
    range_sums: usize,
    dot_calls: usize,
}

impl SourceFeatures {
    fn observe_script(&mut self, source: &str) {
        let mut functions: Vec<(String, Vec<String>, Expr)> = Vec::new();
        let mut defined_vars: BTreeSet<String> = BTreeSet::new();
        for line in source.lines().filter(|line| !line.trim().is_empty()) {
            let statement = parse_statement(line).unwrap_or_else(|error| {
                panic!("generated source line failed to parse: {error}\n{line}")
            });
            match statement {
                Statement::Define { name, expr } => {
                    if expr_uses_ident(&expr, &name) {
                        // definitions are self-contained; record variable for capture checks
                    }
                    if let Expr::Index { target, .. } = &expr
                        && let Expr::Ident(var) = target.as_ref()
                        && defined_vars.contains(var)
                    {
                        self.vectors_indexed += 1;
                    }
                    defined_vars.insert(name);
                }
                Statement::DefineFunction { name, params, body } => {
                    self.functions += 1;
                    if expr_uses_ident(&body, &name) {
                        self.recursive_functions.insert(name.clone());
                    }
                    for var in &defined_vars {
                        if !params.contains(var) && expr_uses_ident(&body, var) {
                            self.captures += 1;
                            break;
                        }
                    }
                    functions.push((name, params, body));
                }
                Statement::Evaluate(expr) => match &expr {
                    Expr::Index { target, indices } => {
                        if indices.len() == 2 {
                            self.matrices_indexed += 1;
                        } else if let Expr::Ident(var) = target.as_ref()
                            && defined_vars.contains(var)
                        {
                            self.vectors_indexed += 1;
                        }
                    }
                    Expr::Call { name, .. } if name == "sum" => self.range_sums += 1,
                    Expr::Call { name, .. } if name == "dot" => self.dot_calls += 1,
                    _ => {}
                },
                Statement::GlobalDefine { .. }
                | Statement::DefineElements { .. }
                | Statement::DefineDestructure { .. }
                | Statement::GlobalDefineDestructure { .. }
                | Statement::SymbolicEval { .. }
                | Statement::SymbolicChain { .. }
                | Statement::ShownDefinition { .. } => {}
            }
        }
    }

    fn assert_covered(&self) {
        assert!(self.functions > 0, "no user functions generated");
        assert!(
            self.recursive_functions.len() >= 2,
            "expected fact and fib recursive definitions, saw {:?}",
            self.recursive_functions
        );
        assert!(self.captures > 0, "no lexical-capture function generated");
        assert!(self.vectors_indexed > 0, "no vector indexing generated");
        assert!(self.matrices_indexed > 0, "no matrix indexing generated");
        assert!(self.range_sums > 0, "no range sum generated");
        assert!(self.dot_calls > 0, "no dot call generated");
    }
}

fn expr_uses_ident(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Ident(ident) => ident == name,
        Expr::Neg(inner) | Expr::Not(inner) => expr_uses_ident(inner, name),
        Expr::Call {
            name: call_name,
            args,
        } => call_name == name || args.iter().any(|arg| expr_uses_ident(arg, name)),
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => {
            expr_uses_ident(lhs, name) || expr_uses_ident(rhs, name)
        }
        Expr::Vector(items) => items.iter().any(|item| expr_uses_ident(item, name)),
        Expr::Matrix { data, .. } => data.iter().any(|item| expr_uses_ident(item, name)),
        Expr::Range { start, next, end } => {
            expr_uses_ident(start, name)
                || next
                    .as_deref()
                    .is_some_and(|next| expr_uses_ident(next, name))
                || expr_uses_ident(end, name)
        }
        Expr::Index { target, indices } => {
            expr_uses_ident(target, name)
                || indices.iter().any(|index| expr_uses_ident(index, name))
        }
        Expr::Number(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Derivative { .. }
        | Expr::PartialDerivative { .. }
        | Expr::Integral { .. }
        | Expr::Summation { .. }
        | Expr::Product { .. }
        | Expr::Gradient { .. }
        | Expr::Limit { .. }
        | Expr::Program(_) => false,
    }
}

#[test]
fn generated_worksheets_cover_document_model_features() {
    let mut saw_multi_page = false;
    let mut saw_text = false;
    let mut saw_math = false;
    let mut saw_size = false;
    let mut saw_no_size = false;
    let mut saw_nonzero_page = false;
    let mut unit_systems = BTreeSet::new();
    let mut show_units_values = BTreeSet::new();
    let mut precisions = BTreeSet::new();
    let mut metadata_types = BTreeSet::new();
    let mut metadata_nonempty = 0usize;
    let mut custom_page_sizes = 0usize;

    for seed in COVERAGE_SEEDS {
        let worksheet = Generator::from_seed(seed).worksheet();
        assert!(
            !worksheet.pages.is_empty() && worksheet.pages.len() <= GenConfig::default().max_pages
        );
        assert!(!worksheet.regions().is_empty());
        assert!(worksheet.regions().len() <= GenConfig::default().max_regions);
        assert!(worksheet.title.chars().count() <= GenConfig::default().max_string_chars);
        if worksheet.pages.len() > 1 {
            saw_multi_page = true;
        }
        if worksheet
            .pages
            .iter()
            .any(|page| (page.width - 612.0).abs() > 0.1 || (page.height - 792.0).abs() > 0.1)
        {
            custom_page_sizes += 1;
        }
        for page in &worksheet.pages {
            assert!(page.width.is_finite() && page.width > 0.0);
            assert!(page.height.is_finite() && page.height > 0.0);
            assert!(page.width <= 1_000_000.0 && page.height <= 1_000_000.0);
        }
        unit_systems.insert(format!("{:?}", worksheet.settings.unit_system));
        show_units_values.insert(worksheet.settings.show_units);
        precisions.insert(worksheet.settings.precision);
        assert!((1..=15).contains(&worksheet.settings.precision));
        if !worksheet.metadata.is_empty() {
            metadata_nonempty += 1;
        }
        for value in worksheet.metadata.values() {
            if value.is_null() {
                metadata_types.insert("null");
            }
            if value.is_boolean() {
                metadata_types.insert("bool");
            }
            if value.is_number() {
                metadata_types.insert("number");
            }
            if value.is_string() {
                metadata_types.insert("string");
            }
            if value.is_array() {
                metadata_types.insert("array");
            }
            if value.is_object() {
                metadata_types.insert("object");
            }
        }
        let mut ids = BTreeSet::new();
        for (index, region) in worksheet.regions().iter().enumerate() {
            assert_eq!(region.id, index as u64, "IDs must be sequential");
            assert!(ids.insert(region.id));
            assert!(region.pos.x.is_finite() && region.pos.y.is_finite());
            match &region.kind {
                RegionKind::Math(statement) => {
                    saw_math = true;
                    if let Statement::DefineFunction { name, .. } = statement {
                        assert!(is_valid_identifier(name));
                    }
                }
                RegionKind::Text(text) => {
                    saw_text = true;
                    assert!(text.chars().count() <= GenConfig::default().max_string_chars);
                }
                _ => {}
            }
            if let Some(size) = worksheet.region_size(region.id) {
                saw_size = true;
                assert!(size.width.is_finite() && size.width > 0.0);
                assert!(size.height.is_finite() && size.height > 0.0);
            } else {
                saw_no_size = true;
            }
            if worksheet.region_page(region.id).unwrap_or(0) != 0 {
                saw_nonzero_page = true;
            }
        }
        let order = worksheet.in_reading_order();
        for pair in order.windows(2) {
            let page_a = worksheet.region_page(pair[0].id).unwrap_or(0);
            let page_b = worksheet.region_page(pair[1].id).unwrap_or(0);
            assert!(
                page_a < page_b
                    || (page_a == page_b
                        && (pair[0].pos.y < pair[1].pos.y
                            || (pair[0].pos.y == pair[1].pos.y && pair[0].pos.x <= pair[1].pos.x)))
            );
        }
    }

    assert!(saw_multi_page, "no multi-page worksheet generated");
    assert!(saw_text && saw_math, "need both text and math regions");
    assert!(
        saw_size && saw_no_size,
        "need optional region sizes exercised"
    );
    assert!(saw_nonzero_page, "no region placed on a non-zero page");
    assert_eq!(
        unit_systems.len(),
        3,
        "unit systems coverage: {unit_systems:?}"
    );
    assert_eq!(show_units_values.len(), 2, "show_units coverage");
    assert!(precisions.len() >= 3, "precision coverage: {precisions:?}");
    assert!(metadata_nonempty >= 4, "metadata coverage too thin");
    assert!(custom_page_sizes > 0, "no custom page dimensions generated");
    for expected in ["null", "bool", "number", "string", "array", "object"] {
        assert!(
            metadata_types.contains(expected),
            "metadata type {expected} missing; saw {metadata_types:?}"
        );
    }
}

#[test]
fn tight_config_bounds_depth_counts_lengths_and_scripts() {
    let config = GenConfig {
        max_depth: 1,
        max_items: 2,
        max_script_lines: 3,
        max_regions: 2,
        max_pages: 1,
        max_range_len: 2,
        max_string_chars: 4,
    };
    for seed in COVERAGE_SEEDS {
        let mut generator = Generator::new(seed, config);
        let normalized = generator.config();
        assert_eq!(normalized, config);
        let exprs = [
            generator.number_expr(),
            generator.quantity_expr(),
            generator.temperature_expr(),
            generator.bool_expr(),
            generator.string_expr(),
            generator.vector_expr(),
            generator.matrix_expr(),
            generator.range_expr(),
            generator.index_expr(),
            generator.array_builtin_expr(),
        ];
        for (index, expr) in exprs.iter().enumerate() {
            let mut stats = AstStats::default();
            stats.observe_expr(expr);
            assert!(
                stats.max_depth <= config.max_depth + 5,
                "seed={seed} expr={index} depth={} > {}; {:?}",
                stats.max_depth,
                config.max_depth + 5,
                expr
            );
            match expr {
                Expr::Vector(items) => assert!(items.len() <= config.max_items),
                Expr::Matrix { rows, cols, data } => {
                    assert!(*rows >= 2);
                    assert!(rows * cols <= config.max_items.max(2));
                    assert_eq!(data.len(), rows * cols);
                }
                Expr::Range { .. } => {
                    let value = Environment::new().eval(expr).unwrap();
                    let Value::Range(range) = value else {
                        panic!("range expr did not evaluate to range: {expr:?}");
                    };
                    assert!(range.len() <= config.max_range_len as usize);
                }
                Expr::String(text) => {
                    assert!(text.chars().count() <= config.max_string_chars);
                }
                _ => {}
            }
            Environment::new().eval(expr).unwrap_or_else(|error| {
                panic!("seed={seed} tight expr {index} failed: {error}; {expr:?}")
            });
            expect_valid(check_parser_roundtrip_expr(
                seed,
                &format!("tight expr {index}"),
                expr,
            ));
        }
        let string_value = Environment::new().eval(&generator.string_expr()).unwrap();
        let Value::String(text) = string_value else {
            panic!("string_expr did not evaluate to string");
        };
        assert!(text.chars().count() <= config.max_string_chars);

        let source = generator.source();
        assert!(source.lines().count() <= config.max_script_lines);
        let values = expect_valid(check_source(seed, "tight script", &source));
        for value in &values {
            if let Value::String(text) = value {
                assert!(text.chars().count() <= config.max_string_chars);
            }
            if let Value::Range(range) = value {
                assert!(range.len() <= config.max_range_len as usize);
            }
        }
        let worksheet = generator.worksheet();
        assert!(worksheet.pages.len() <= config.max_pages);
        assert!(worksheet.regions().len() <= config.max_regions);
        assert!(worksheet.title.chars().count() <= config.max_string_chars);
        for region in worksheet.regions() {
            if let RegionKind::Text(text) = &region.kind {
                assert!(text.chars().count() <= config.max_string_chars);
            }
        }
        expect_valid(check_mcrab_roundtrip(seed, "tight worksheet", &worksheet));
    }
}

#[test]
fn generated_invalid_inputs_fail_closed() {
    for seed in COVERAGE_SEEDS {
        let mut source_gen = Generator::from_seed(seed);
        for index in 0..4 {
            let invalid = source_gen.invalid_source();
            expect_valid(check_invalid_source(
                seed,
                &format!("generated invalid source {index}"),
                &invalid,
            ));
        }
        let mut mcrab_gen = Generator::from_seed(seed);
        for index in 0..3 {
            let bytes = mcrab_gen.invalid_mcrab_bytes();
            expect_valid(check_invalid_mcrab(
                seed,
                &format!("generated invalid mcrab {index}"),
                &bytes,
            ));
        }
    }

    let valid_source = Generator::from_seed(5).source_expression();
    let failure = check_invalid_source(5, "valid source must be detected", &valid_source)
        .expect_err("valid source should not pass invalid helper");
    assert_eq!(failure.seed, 5);
    assert_eq!(failure.context, "valid source must be detected");
    assert!(failure.detail.contains("expected parse error"));
    assert!(failure.source.is_some());

    let worksheet = Generator::from_seed(5).worksheet();
    let valid_bytes = mathcrab_document::to_mcrab_bytes(&worksheet).unwrap();
    let failure = check_invalid_mcrab(5, "valid mcrab must be detected", &valid_bytes)
        .expect_err("valid mcrab should not pass invalid helper");
    assert!(failure.detail.contains("expected mcrab rejection"));
}

#[test]
fn source_literals_and_generated_scripts_evaluate_deterministically() {
    for &seed in SEEDS {
        let mut literal_gen = Generator::from_seed(seed);
        for index in 0..6 {
            let literal = literal_gen.literal_source();
            assert_source(seed, &format!("literal {index} {literal}"), &literal);
        }
        let source = Generator::from_seed(seed).source();
        let first = assert_source(seed, "script first", &source);
        let mut second_gen = Generator::from_seed(seed);
        let second_source = second_gen.source();
        assert_eq!(source, second_source);
        let second = expect_valid(check_source(seed, "script second", &second_source));
        assert_eq!(first, second);
        assert_eq!(
            first.len(),
            source
                .lines()
                .filter(|line| !line.trim().is_empty())
                .count()
        );
    }
}
