//! Deterministic generators for Mathcrab expressions, statements, scripts and
//! worksheets.
//!
//! Every generator method draws from one [`SplitMix64`] stream stored in a
//! [`Generator`], so a seed plus call sequence reproduces the same corpus on
//! every platform. Outputs are bounded by [`GenConfig`] (depth, item counts,
//! range length, script length, region/page counts and string lengths).
//!
//! Generated math is built from typed templates and parser-normalized AST
//! shapes:
//!
//! - numeric expressions avoid zero divisors, invalid transcendental domains
//!   and overflowing magnitudes;
//! - quantity/affine-temperature expressions only use valid dimensional or
//!   affine operations;
//! - arrays/ranges/indexing use in-bounds indices and bounded ranges;
//! - scripts and worksheet math regions are evaluable in order, exercising
//!   definitions, lexical captures, safe recursion, builtins and all AST
//!   categories;
//! - worksheets cover pages, IDs, positions, optional sizes, settings, metadata,
//!   text regions and multi-page layouts.
//!
//! For round-trip invariants, [`crate::source::expr_to_source`] is used to turn
//! generated ASTs into parser-compatible source.
//!
//! # Example
//!
//! ```rust
//! use mathcrab_testkit::generators::{GenConfig, Generator};
//!
//! # fn main() {
//! let mut generator = Generator::new(42, GenConfig::default());
//! let source = generator.source();
//! let worksheet = generator.worksheet();
//! assert!(!source.is_empty());
//! assert!(!worksheet.regions().is_empty());
//! # }
//! ```

use mathcrab_core::{
    BinOp, CompareOp, Expr, LogicalOp, Statement, is_reserved_name, is_valid_identifier,
};
use mathcrab_document::{
    Metadata, Page, Position, RegionKind, Settings, Size, UnitSystem, Worksheet, from_mcrab_str,
};
use mathcrab_units::{lookup_unit_info, unit_symbols};

use crate::rng::SplitMix64;
use crate::source::{expr_to_source, quote_string_literal, statement_to_source};

/// Hard cap on recursion depth used by expression generators.
pub const MAX_GEN_DEPTH: usize = 6;
/// Hard cap on collection/item counts used by generators.
pub const MAX_GEN_ITEMS: usize = 8;
/// Hard cap on generated script lines.
pub const MAX_GEN_SCRIPT_LINES: usize = 32;
/// Hard cap on generated region counts for one worksheet.
pub const MAX_GEN_REGIONS: usize = 24;
/// Hard cap on generated page counts for one worksheet.
pub const MAX_GEN_PAGES: usize = 4;
/// Hard cap on generated range lengths.
pub const MAX_GEN_RANGE_LEN: u64 = 32;
/// Hard cap on generated string/text lengths in Unicode scalar values.
pub const MAX_GEN_STRING_CHARS: usize = 64;

/// Bounded configuration for [`Generator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GenConfig {
    /// Maximum recursive expression depth (default 3).
    pub max_depth: usize,
    /// Maximum vector/matrix item count (default 4).
    pub max_items: usize,
    /// Maximum script line count (default 16).
    pub max_script_lines: usize,
    /// Maximum regions per generated worksheet (default 10).
    pub max_regions: usize,
    /// Maximum pages per generated worksheet (default 3).
    pub max_pages: usize,
    /// Maximum elements in a generated range (default 8).
    pub max_range_len: u64,
    /// Maximum string/text length in scalar values (default 24).
    pub max_string_chars: usize,
}

impl Default for GenConfig {
    fn default() -> Self {
        Self {
            max_depth: 3,
            max_items: 4,
            max_script_lines: 16,
            max_regions: 10,
            max_pages: 3,
            max_range_len: 8,
            max_string_chars: 24,
        }
    }
}

impl GenConfig {
    /// Return a copy clamped to the hard generator caps.
    ///
    /// Zero values are raised to `1` so generators always produce at least one
    /// item, line, page or region and never divide by zero.
    pub fn normalized(self) -> Self {
        Self {
            max_depth: self.max_depth.clamp(1, MAX_GEN_DEPTH),
            max_items: self.max_items.clamp(1, MAX_GEN_ITEMS),
            max_script_lines: self.max_script_lines.clamp(1, MAX_GEN_SCRIPT_LINES),
            max_regions: self.max_regions.clamp(1, MAX_GEN_REGIONS),
            max_pages: self.max_pages.clamp(1, MAX_GEN_PAGES),
            max_range_len: self.max_range_len.clamp(1, MAX_GEN_RANGE_LEN),
            max_string_chars: self.max_string_chars.clamp(1, MAX_GEN_STRING_CHARS),
        }
    }
}

const NONNEG_NUMBERS: &[f64] = &[
    0.0, 0.25, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 7.5, 10.0, 42.0,
];
const POSITIVE_NONZERO: &[f64] = &[0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 10.0];
const SMALL_REAL: &[f64] = &[-2.0, -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5, 2.0];
const POSITIVE_LOG_ARGS: &[f64] = &[0.25, 0.5, 1.0, 2.0, 3.0, 4.0, 10.0, 100.0];
const POW_EXPONENTS: &[f64] = &[1.0, 2.0, 3.0];
const AFFINE_UNITS: &[&str] = &["°C", "degC", "°F", "degF"];
const TEMP_TARGETS: &[&str] = &["°C", "degC", "°F", "degF", "K", "degR", "°R"];
const AFFINE_TEMPS: &[f64] = &[-200.0, -40.0, -17.5, 0.0, 20.5, 37.0, 100.0, 212.0];
const PREFIXED_UNITS: &[&str] = &[
    "km", "mm", "cm", "um", "ms", "kg", "mg", "kN", "kPa", "MHz", "GHz", "kJ", "kW", "mV", "mA",
    "kmol", "mL",
];
const CURATED_STRINGS: &[&str] = &[
    "",
    "mathcrab",
    "hello world",
    "a\nb",
    "quote \" and \\ slash",
    "café Ω µ °C",
    "tab\tline",
    "null\0byte",
    "日本語 😀",
    "x = 1",
    "line1\r\nline2",
    "\u{0001}control",
];
const CURATED_TEXT_CHARS: &[char] = &[
    'a', 'b', 'c', 'Z', '0', '9', ' ', '\n', '\t', '"', '\\', 'é', 'Ω', 'µ', '°', '日', '😀',
    '\u{0001}',
];
const LITERAL_SOURCES: &[&str] = &[
    "0", "-0", "42", "-17", "3.1415", ".5", "0.25", "2e3", "1.25e-3", "-2.5E+2", "1e12", "1e-9",
    "pi", "e", "i", "j", "true", "false",
];
const INVALID_SOURCES: &[&str] = &[
    "1 +",
    "(1",
    "1e999",
    "\"unterminated",
    "[1, 2; 3]",
    "f(x, x) := x",
    "f(if) := 1",
    "@",
    "1 & 2",
    "1, 2",
];
const PAGE_SHAPES: &[(f32, f32)] = &[
    (612.0, 792.0),
    (595.5, 842.0),
    (842.0, 595.5),
    (500.25, 700.75),
];
const METADATA_KEYS: &[&str] = &["author", "note", "tag", "café", "z", "alpha"];
const METADATA_CHARS: &[char] = &[
    'a', 'b', 'c', 'Z', '0', ' ', '-', '_', 'é', 'Ω', 'µ', '"', '\\', '\n', '😀',
];

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn compare(op: CompareOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Compare {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn logical(op: LogicalOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Logical {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        args,
    }
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn number_expr(value: f64) -> Expr {
    if value == 0.0 {
        Expr::Number(0.0)
    } else if value < 0.0 {
        Expr::Neg(Box::new(Expr::Number(-value)))
    } else {
        Expr::Number(value)
    }
}

fn compare_op_all(index: u64) -> CompareOp {
    match index % 6 {
        0 => CompareOp::Eq,
        1 => CompareOp::Ne,
        2 => CompareOp::Lt,
        3 => CompareOp::Le,
        4 => CompareOp::Gt,
        _ => CompareOp::Ge,
    }
}

/// Stateful deterministic generator combining a seeded PRNG and bounded config.
#[derive(Debug, Clone)]
pub struct Generator {
    rng: SplitMix64,
    config: GenConfig,
    seed: u64,
    serial: u64,
}

impl Generator {
    /// Create a generator for `seed`, clamping `config` to the hard caps.
    pub fn new(seed: u64, config: GenConfig) -> Self {
        Self {
            rng: SplitMix64::new(seed),
            config: config.normalized(),
            seed,
            serial: 0,
        }
    }

    /// Create a generator with [`GenConfig::default`].
    pub fn from_seed(seed: u64) -> Self {
        Self::new(seed, GenConfig::default())
    }

    /// The seed this generator was created with.
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// The normalized configuration in effect.
    pub const fn config(&self) -> GenConfig {
        self.config
    }

    /// Borrow the underlying PRNG for callers that need extra draws.
    pub fn rng(&mut self) -> &mut SplitMix64 {
        &mut self.rng
    }

    fn next_serial(&mut self) -> u64 {
        let value = self.serial;
        self.serial = self.serial.wrapping_add(1);
        value
    }

    fn pick_one<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        match self.rng.pick(items) {
            Some(item) => item,
            // All internal tables are non-empty constants; this fallback keeps
            // the helper total without panicking if a table is ever emptied.
            None => &items[0],
        }
    }

    fn pick_owned(&mut self, items: &[&'static str]) -> String {
        match self.rng.pick(items) {
            Some(item) => (*item).to_string(),
            None => String::new(),
        }
    }

    fn real_literal_value(&mut self, signed: bool) -> Expr {
        let mut value = *self.pick_one(NONNEG_NUMBERS);
        if signed && value != 0.0 && self.rng.next_bool() {
            value = -value;
        }
        number_expr(value)
    }

    fn real_leaf(&mut self, signed: bool) -> Expr {
        match self.rng.below(6) {
            0 => ident("pi"),
            1 => ident("e"),
            _ => self.real_literal_value(signed),
        }
    }

    fn positive_real_literal(&mut self) -> Expr {
        number_expr(*self.pick_one(POSITIVE_NONZERO))
    }

    fn nonzero_real_literal(&mut self) -> Expr {
        let value = *self.pick_one(POSITIVE_NONZERO);
        if self.rng.next_bool() {
            number_expr(-value)
        } else {
            number_expr(value)
        }
    }

    fn small_real_literal(&mut self) -> Expr {
        let value = *self.pick_one(SMALL_REAL);
        number_expr(value)
    }

    /// Generate `atan2(x, y)` with a defined (non-origin) argument pair.
    fn atan2_expr(&mut self) -> Expr {
        let x = self.small_real_literal();
        let mut y = self.small_real_literal();
        if matches!(&x, Expr::Number(value) if *value == 0.0)
            && matches!(&y, Expr::Number(value) if *value == 0.0)
        {
            y = number_expr(1.0);
        }
        call("atan2", vec![x, y])
    }

    fn positive_log_literal(&mut self) -> Expr {
        number_expr(*self.pick_one(POSITIVE_LOG_ARGS))
    }

    fn number_leaf(&mut self) -> Expr {
        match self.rng.below(8) {
            0 => ident("pi"),
            1 => ident("e"),
            2 => ident("i"),
            3 => ident("j"),
            _ => self.real_literal_value(true),
        }
    }

    fn complex_literal(&mut self) -> Expr {
        let real = self.real_literal_value(true);
        let imag = self.nonzero_real_literal();
        let unit = if self.rng.next_bool() { "i" } else { "j" };
        let imag_term = bin(BinOp::Mul, imag, ident(unit));
        match self.rng.below(3) {
            0 => bin(BinOp::Add, real, imag_term),
            1 => bin(BinOp::Sub, real, imag_term),
            _ => imag_term,
        }
    }

    fn small_complex_literal(&mut self) -> Expr {
        if self.rng.next_bool() {
            return self.small_real_literal();
        }
        let real = self.small_real_literal();
        let imag = self.small_real_literal();
        let unit = if self.rng.next_bool() { "i" } else { "j" };
        let imag_term = bin(BinOp::Mul, imag, ident(unit));
        bin(BinOp::Add, real, imag_term)
    }

    fn linear_units(&self) -> Vec<&'static str> {
        unit_symbols()
            .into_iter()
            .filter(|symbol| {
                // `.mcrab` identifier validation is ASCII-only, while the
                // parser lexer also accepts Unicode identifiers such as `Ω`
                // and `°R`. Keep generated Ident leaves round-trippable through
                // both parser and document serialization.
                is_ascii_document_identifier(symbol)
                    && lookup_unit_info(symbol)
                        .is_some_and(|info| !info.affine && !info.dim.is_dimensionless())
            })
            .collect()
    }

    fn linear_unit(&mut self) -> String {
        if self.rng.next_bool() {
            self.pick_owned(PREFIXED_UNITS)
        } else {
            let units = self.linear_units();
            match self.rng.pick(&units) {
                Some(symbol) => (*symbol).to_string(),
                None => "m".to_string(),
            }
        }
    }

    fn quantity_literal_with_unit(&mut self, unit: &str) -> Expr {
        let scalar = self.real_literal_value(true);
        bin(BinOp::Mul, scalar, ident(unit))
    }

    fn quantity_positive_literal(&mut self, unit: &str) -> Expr {
        bin(BinOp::Mul, self.positive_real_literal(), ident(unit))
    }

    fn quantity_expr_inner(&mut self, depth: usize) -> Expr {
        if depth == 0 {
            let unit = self.linear_unit();
            return self.quantity_literal_with_unit(&unit);
        }
        match self.rng.below(7) {
            0 => {
                let unit = self.linear_unit();
                self.quantity_literal_with_unit(&unit)
            }
            1 => {
                let unit = self.linear_unit();
                let lhs = self.quantity_literal_with_unit(&unit);
                let rhs = self.quantity_literal_with_unit(&unit);
                let op = if self.rng.next_bool() {
                    BinOp::Add
                } else {
                    BinOp::Sub
                };
                bin(op, lhs, rhs)
            }
            2 => {
                let unit = self.linear_unit();
                let scalar = self.real_expr_inner(depth - 1);
                let quantity = self.quantity_literal_with_unit(&unit);
                bin(BinOp::Mul, scalar, quantity)
            }
            3 => {
                let unit = self.linear_unit();
                let quantity = self.quantity_literal_with_unit(&unit);
                bin(BinOp::Div, quantity, self.nonzero_real_literal())
            }
            4 => {
                let source = self.linear_unit();
                let dim = match lookup_unit_info(&source) {
                    Some(info) => info.dim,
                    None => return self.quantity_literal_with_unit("m"),
                };
                let targets: Vec<&'static str> = self
                    .linear_units()
                    .into_iter()
                    .filter(|symbol| lookup_unit_info(symbol).is_some_and(|info| info.dim == dim))
                    .collect();
                let target = match self.rng.pick(&targets) {
                    Some(symbol) => (*symbol).to_string(),
                    None => "m".to_string(),
                };
                call(
                    "to_unit",
                    vec![
                        self.quantity_literal_with_unit(&source),
                        Expr::String(target),
                    ],
                )
            }
            5 => {
                let unit = self.linear_unit();
                let base = self.quantity_positive_literal(&unit);
                let squared = bin(BinOp::Pow, base, Expr::Number(2.0));
                call("sqrt", vec![squared])
            }
            _ => call(
                "if",
                vec![
                    self.bool_expr_inner(depth - 1),
                    self.quantity_expr_inner(depth - 1),
                    self.quantity_expr_inner(depth - 1),
                ],
            ),
        }
    }

    fn temperature_point(&mut self, unit: &str) -> Expr {
        let value = if self.rng.next_bool() {
            let quantized = (self.rng.range_f64(-200.0, 200.0) * 4.0).round() / 4.0;
            if quantized == 0.0 { 0.0 } else { quantized }
        } else {
            *self.pick_one(AFFINE_TEMPS)
        };
        Expr::AffineQuantity {
            value,
            unit: unit.to_string(),
        }
    }

    fn temperature_point_literal(&mut self) -> Expr {
        let unit = self.pick_owned(AFFINE_UNITS);
        self.temperature_point(&unit)
    }

    fn temperature_interval(&mut self) -> Expr {
        let delta = 1.0 + f64::from(self.rng.below(10) as u32);
        bin(BinOp::Mul, Expr::Number(delta), ident("K"))
    }

    fn temperature_expr_inner(&mut self, depth: usize) -> Expr {
        if depth == 0 {
            return match self.rng.below(4) {
                0 => self.temperature_point_literal(),
                1 => {
                    let point = self.temperature_point_literal();
                    let target = self.pick_owned(TEMP_TARGETS);
                    call("to_unit", vec![point, Expr::String(target)])
                }
                2 => {
                    let point = self.temperature_point_literal();
                    let interval = self.temperature_interval();
                    bin(BinOp::Add, point, interval)
                }
                _ => {
                    let point = self.temperature_point_literal();
                    let interval = self.temperature_interval();
                    bin(BinOp::Sub, point, interval)
                }
            };
        }
        match self.rng.below(7) {
            0 => self.temperature_point_literal(),
            1 => {
                let point = self.temperature_point_literal();
                let interval = self.temperature_interval();
                bin(BinOp::Add, point, interval)
            }
            2 => {
                let point = self.temperature_point_literal();
                let interval = self.temperature_interval();
                bin(BinOp::Sub, point, interval)
            }
            3 => {
                let interval = self.temperature_interval();
                let point = self.temperature_point_literal();
                bin(BinOp::Add, interval, point)
            }
            4 => {
                let unit = self.pick_owned(AFFINE_UNITS);
                let left = self.temperature_point(&unit);
                let right = self.temperature_point(&unit);
                bin(BinOp::Sub, left, right)
            }
            5 => {
                let point = self.temperature_point_literal();
                let target = self.pick_owned(TEMP_TARGETS);
                call("to_unit", vec![point, Expr::String(target)])
            }
            _ => call(
                "if",
                vec![
                    self.bool_expr_inner(depth - 1),
                    self.temperature_expr_inner(depth - 1),
                    self.temperature_expr_inner(depth - 1),
                ],
            ),
        }
    }

    fn real_expr_inner(&mut self, depth: usize) -> Expr {
        if depth == 0 {
            return self.real_leaf(true);
        }
        match self.rng.below(12) {
            0 => self.real_leaf(true),
            1 => Expr::Neg(Box::new(self.real_expr_inner(depth - 1))),
            2 => {
                let lhs = self.real_expr_inner(depth - 1);
                let rhs = self.real_expr_inner(depth - 1);
                let op = match self.rng.below(3) {
                    0 => BinOp::Add,
                    1 => BinOp::Sub,
                    _ => BinOp::Mul,
                };
                bin(op, lhs, rhs)
            }
            3 => {
                let lhs = self.real_expr_inner(depth - 1);
                let rhs = self.nonzero_real_literal();
                bin(BinOp::Div, lhs, rhs)
            }
            4 => {
                let base = self.positive_real_literal();
                let exponent = number_expr(*self.pick_one(POW_EXPONENTS));
                bin(BinOp::Pow, base, exponent)
            }
            5 => {
                let name =
                    self.pick_owned(&["sin", "cos", "tan", "sinh", "cosh", "tanh", "atan", "exp"]);
                call(&name, vec![self.small_real_literal()])
            }
            6 => {
                let name = self.pick_owned(&["ln", "log", "log10", "log2"]);
                call(&name, vec![self.positive_log_literal()])
            }
            7 => call("sqrt", vec![self.positive_real_literal()]),
            8 => {
                let name =
                    self.pick_owned(&["ceil", "floor", "round", "trunc", "sign", "signum", "abs"]);
                let arg = self.real_expr_inner(depth - 1);
                call(&name, vec![arg])
            }
            9 => {
                let name = self.pick_owned(&["min", "max"]);
                let arity = 2 + self.rng.below(2) as usize;
                let mut args = Vec::with_capacity(arity);
                for _ in 0..arity {
                    args.push(self.real_expr_inner(depth - 1));
                }
                call(&name, args)
            }
            10 => {
                if self.rng.next_bool() {
                    self.atan2_expr()
                } else {
                    call(
                        "mod",
                        vec![self.small_real_literal(), self.nonzero_real_literal()],
                    )
                }
            }
            _ => call(
                "if",
                vec![
                    self.bool_expr_inner(depth - 1),
                    self.real_expr_inner(depth - 1),
                    self.real_expr_inner(depth - 1),
                ],
            ),
        }
    }

    fn number_expr_inner(&mut self, depth: usize) -> Expr {
        if depth == 0 {
            return self.number_leaf();
        }
        match self.rng.below(13) {
            0 => self.number_leaf(),
            1 => self.complex_literal(),
            2 => Expr::Neg(Box::new(self.number_expr_inner(depth - 1))),
            3 => {
                let lhs = self.number_expr_inner(depth - 1);
                let rhs = self.number_expr_inner(depth - 1);
                let op = match self.rng.below(3) {
                    0 => BinOp::Add,
                    1 => BinOp::Sub,
                    _ => BinOp::Mul,
                };
                bin(op, lhs, rhs)
            }
            4 => {
                let lhs = self.number_expr_inner(depth - 1);
                let rhs = self.nonzero_real_literal();
                bin(BinOp::Div, lhs, rhs)
            }
            5 => {
                let base = self.positive_real_literal();
                let exponent = number_expr(*self.pick_one(POW_EXPONENTS));
                bin(BinOp::Pow, base, exponent)
            }
            6 => {
                let name = self.pick_owned(&["sin", "cos", "tan", "sinh", "cosh", "tanh", "atan"]);
                call(&name, vec![self.small_complex_literal()])
            }
            7 => {
                let name =
                    self.pick_owned(&["sqrt", "abs", "re", "im", "conj", "conjugate", "arg"]);
                let arg = self.number_expr_inner(depth - 1);
                call(&name, vec![arg])
            }
            8 => {
                let name = self.pick_owned(&["ln", "log", "log10", "log2"]);
                call(&name, vec![self.positive_log_literal()])
            }
            9 => {
                let name = self.pick_owned(&["ceil", "floor", "round", "trunc", "sign", "signum"]);
                let arg = self.real_expr_inner(depth - 1);
                call(&name, vec![arg])
            }
            10 => {
                if self.rng.next_bool() {
                    self.atan2_expr()
                } else {
                    call(
                        "mod",
                        vec![self.small_real_literal(), self.nonzero_real_literal()],
                    )
                }
            }
            11 => {
                let name = self.pick_owned(&["min", "max"]);
                let arity = 2 + self.rng.below(2) as usize;
                let mut args = Vec::with_capacity(arity);
                for _ in 0..arity {
                    args.push(self.real_expr_inner(depth - 1));
                }
                call(&name, args)
            }
            _ => call(
                "if",
                vec![
                    self.bool_expr_inner(depth - 1),
                    self.number_expr_inner(depth - 1),
                    self.number_expr_inner(depth - 1),
                ],
            ),
        }
    }

    fn string_leaf_limit(&mut self, limit: usize) -> String {
        let limit = limit.max(1);
        if self.rng.next_bool() {
            let text = *self.pick_one(CURATED_STRINGS);
            return text.chars().take(limit).collect();
        }
        let len = self.rng.below(limit as u64 + 1) as usize;
        let mut out = String::new();
        for _ in 0..len {
            out.push(*self.pick_one(CURATED_TEXT_CHARS));
        }
        out
    }

    fn string_leaf(&mut self) -> String {
        let limit = self.config.max_string_chars;
        self.string_leaf_limit(limit)
    }

    fn string_expr_limited(&mut self, depth: usize, limit: usize) -> Expr {
        let limit = limit.max(1);
        if depth == 0 || limit < 2 {
            return Expr::String(self.string_leaf_limit(limit));
        }
        match self.rng.below(3) {
            0 => Expr::String(self.string_leaf_limit(limit)),
            1 => {
                let left_limit = limit / 2;
                let right_limit = limit - left_limit;
                let lhs = self.string_expr_limited(depth - 1, left_limit);
                let rhs = self.string_expr_limited(depth - 1, right_limit);
                bin(BinOp::Add, lhs, rhs)
            }
            _ => call(
                "if",
                vec![
                    self.bool_expr_inner(depth - 1),
                    self.string_expr_limited(depth - 1, limit),
                    self.string_expr_limited(depth - 1, limit),
                ],
            ),
        }
    }

    fn string_expr_inner(&mut self, depth: usize) -> Expr {
        let limit = self.config.max_string_chars;
        self.string_expr_limited(depth, limit)
    }

    fn bool_expr_inner(&mut self, depth: usize) -> Expr {
        if depth == 0 {
            return match self.rng.below(4) {
                0 => Expr::Bool(self.rng.next_bool()),
                1 => {
                    let lhs = self.real_literal_value(true);
                    let rhs = self.real_literal_value(true);
                    compare(compare_op_all(self.rng.below(6)), lhs, rhs)
                }
                2 => {
                    let lhs = Expr::String(self.string_leaf());
                    let rhs = Expr::String(self.string_leaf());
                    compare(CompareOp::Eq, lhs, rhs)
                }
                _ => {
                    let flag = self.rng.next_bool();
                    compare(CompareOp::Eq, Expr::Bool(flag), Expr::Bool(!flag))
                }
            };
        }
        match self.rng.below(10) {
            0 => Expr::Bool(self.rng.next_bool()),
            1 => Expr::Not(Box::new(self.bool_expr_inner(depth - 1))),
            2 => {
                let lhs = self.bool_expr_inner(depth - 1);
                let rhs = self.bool_expr_inner(depth - 1);
                let op = if self.rng.next_bool() {
                    LogicalOp::And
                } else {
                    LogicalOp::Or
                };
                logical(op, lhs, rhs)
            }
            3 => {
                let lhs = self.real_expr_inner(depth - 1);
                let rhs = self.real_expr_inner(depth - 1);
                compare(compare_op_all(self.rng.below(6)), lhs, rhs)
            }
            4 => {
                let lhs = self.string_expr_inner(depth - 1);
                let rhs = self.string_expr_inner(depth - 1);
                let op = if self.rng.next_bool() {
                    CompareOp::Eq
                } else {
                    CompareOp::Ne
                };
                compare(op, lhs, rhs)
            }
            5 => {
                let lhs = self.bool_expr_inner(depth - 1);
                let rhs = self.bool_expr_inner(depth - 1);
                let op = if self.rng.next_bool() {
                    CompareOp::Eq
                } else {
                    CompareOp::Ne
                };
                compare(op, lhs, rhs)
            }
            6 => {
                let unit = self.linear_unit();
                let lhs = self.quantity_literal_with_unit(&unit);
                let rhs = self.quantity_literal_with_unit(&unit);
                let op = if self.rng.next_bool() {
                    CompareOp::Eq
                } else {
                    CompareOp::Ne
                };
                compare(op, lhs, rhs)
            }
            7 => {
                // Deliberate lazy short-circuit: the unevaluated branch divides
                // by zero but must never raise.
                let error_cmp = compare(
                    CompareOp::Eq,
                    bin(BinOp::Div, Expr::Number(1.0), Expr::Number(0.0)),
                    Expr::Number(0.0),
                );
                if self.rng.next_bool() {
                    logical(LogicalOp::And, Expr::Bool(false), error_cmp)
                } else {
                    logical(LogicalOp::Or, Expr::Bool(true), error_cmp)
                }
            }
            8 => {
                // String equality through a direct literal comparison.
                let lhs = Expr::String(self.string_leaf());
                let rhs = Expr::String(self.string_leaf());
                compare(CompareOp::Eq, lhs, rhs)
            }
            _ => call(
                "if",
                vec![
                    self.bool_expr_inner(depth - 1),
                    self.bool_expr_inner(depth - 1),
                    self.bool_expr_inner(depth - 1),
                ],
            ),
        }
    }

    fn vector_expr_inner(&mut self, depth: usize) -> Expr {
        let len = if depth == 0 {
            1 + self.rng.below(self.config.max_items as u64) as usize
        } else {
            self.rng.below(self.config.max_items as u64 + 1) as usize
        };
        let kind = self.rng.below(5);
        let child_depth = depth.saturating_sub(1);
        let mut items = Vec::with_capacity(len);
        let mut unit = String::new();
        if kind == 2 {
            unit = self.linear_unit();
        }
        for _ in 0..len {
            let item = match kind {
                0 => self.real_expr_inner(child_depth),
                1 => self.number_expr_inner(child_depth),
                2 => self.quantity_literal_with_unit(&unit),
                3 => self.bool_expr_inner(child_depth),
                _ => self.string_expr_inner(child_depth),
            };
            items.push(item);
        }
        Expr::Vector(items)
    }

    fn matrix_expr_inner(&mut self, depth: usize) -> Expr {
        // The parser normalizes a one-row bracket literal to a vector, so a
        // round-trippable matrix literal needs at least two rows.
        let budget = self.config.max_items.max(2);
        let rows = 2 + self.rng.below((budget - 1) as u64) as usize;
        let max_cols = (budget / rows).max(1);
        let cols = 1 + self.rng.below(max_cols as u64) as usize;
        let child_depth = depth.saturating_sub(1);
        let quantity_mode = self.rng.next_bool();
        let unit = if quantity_mode {
            self.linear_unit()
        } else {
            String::new()
        };
        let mut data = Vec::with_capacity(rows.saturating_mul(cols));
        for _ in 0..rows.saturating_mul(cols) {
            if quantity_mode {
                data.push(self.quantity_literal_with_unit(&unit));
            } else {
                data.push(self.real_expr_inner(child_depth));
            }
        }
        Expr::Matrix { rows, cols, data }
    }

    fn range_expr_value(&mut self) -> Expr {
        let max_len = self.config.max_range_len;
        let unit_mode = self.rng.next_bool();
        if unit_mode {
            // Mathcad reference `range_operators` help: unitful ranges always
            // include an explicit second value (step).
            let unit = self.linear_unit();
            let start = self.rng.below(5);
            let step = 1 + self.rng.below(3);
            let elements = 1 + self.rng.below(max_len);
            let end = start + step * (elements.saturating_sub(1));
            let start_expr = bin(BinOp::Mul, Expr::Number(start as f64), ident(&unit));
            let next_expr = bin(
                BinOp::Mul,
                Expr::Number((start + step) as f64),
                ident(&unit),
            );
            let end_expr = bin(BinOp::Mul, Expr::Number(end as f64), ident(&unit));
            return Expr::Range {
                start: Box::new(start_expr),
                next: Some(Box::new(next_expr)),
                end: Box::new(end_expr),
            };
        }
        let start = self.rng.below(6) as i64 - 2;
        if self.rng.next_bool() {
            let step = 1 + self.rng.below(3) as i64;
            let elements = 1 + self.rng.below(max_len) as i64;
            let end = start + step * (elements - 1);
            let next = Some(Box::new(number_expr((start + step) as f64)));
            Expr::Range {
                start: Box::new(number_expr(start as f64)),
                next,
                end: Box::new(number_expr(end as f64)),
            }
        } else {
            let span = self.rng.below(max_len) as i64;
            let end = start + span;
            Expr::Range {
                start: Box::new(number_expr(start as f64)),
                next: None,
                end: Box::new(number_expr(end as f64)),
            }
        }
    }

    fn index_expr_inner(&mut self, depth: usize) -> Expr {
        let child_depth = depth.saturating_sub(1);
        match self.rng.below(3) {
            0 => {
                let len = 1 + self.rng.below(self.config.max_items.min(4) as u64) as usize;
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(self.real_expr_inner(child_depth));
                }
                let index = self.rng.below(len as u64) as usize;
                Expr::Index {
                    target: Box::new(Expr::Vector(items)),
                    indices: vec![Expr::Number(index as f64)],
                }
            }
            1 => {
                let budget = self.config.max_items.max(2);
                let rows = 2 + self.rng.below((budget - 1).min(2) as u64) as usize;
                let max_cols = (budget / rows).clamp(1, 2);
                let cols = 1 + self.rng.below(max_cols as u64) as usize;
                let mut data = Vec::with_capacity(rows * cols);
                for _ in 0..rows * cols {
                    data.push(self.real_literal_value(true));
                }
                let row = self.rng.below(rows as u64) as usize;
                let col = self.rng.below(cols as u64) as usize;
                Expr::Index {
                    target: Box::new(Expr::Matrix { rows, cols, data }),
                    indices: vec![Expr::Number(row as f64), Expr::Number(col as f64)],
                }
            }
            _ => {
                let elements = 1 + self.rng.below(self.config.max_range_len) as usize;
                let target = Expr::Range {
                    start: Box::new(Expr::Number(0.0)),
                    next: None,
                    end: Box::new(Expr::Number((elements - 1) as f64)),
                };
                let index = self.rng.below(elements as u64) as usize;
                Expr::Index {
                    target: Box::new(target),
                    indices: vec![Expr::Number(index as f64)],
                }
            }
        }
    }

    fn array_builtin_expr_inner(&mut self, depth: usize) -> Expr {
        let child_depth = depth.saturating_sub(1);
        match self.rng.below(8) {
            0 => call("rows", vec![self.matrix_expr_inner(child_depth)]),
            1 => call("cols", vec![self.matrix_expr_inner(child_depth)]),
            2 => call("length", vec![self.vector_expr_inner(child_depth)]),
            3 => call("transpose", vec![self.matrix_expr_inner(child_depth)]),
            4 => {
                let len = 1 + self.rng.below(self.config.max_items as u64) as usize;
                let mut lhs = Vec::with_capacity(len);
                let mut rhs = Vec::with_capacity(len);
                for _ in 0..len {
                    lhs.push(self.real_expr_inner(child_depth));
                    rhs.push(self.real_expr_inner(child_depth));
                }
                call("dot", vec![Expr::Vector(lhs), Expr::Vector(rhs)])
            }
            5 if self.config.max_items >= 3 => {
                let mut lhs = Vec::with_capacity(3);
                let mut rhs = Vec::with_capacity(3);
                for _ in 0..3 {
                    lhs.push(self.real_expr_inner(child_depth));
                    rhs.push(self.real_expr_inner(child_depth));
                }
                call("cross", vec![Expr::Vector(lhs), Expr::Vector(rhs)])
            }
            5 => {
                let len = 1 + self.rng.below(self.config.max_items as u64) as usize;
                let mut lhs = Vec::with_capacity(len);
                let mut rhs = Vec::with_capacity(len);
                for _ in 0..len {
                    lhs.push(self.real_expr_inner(child_depth));
                    rhs.push(self.real_expr_inner(child_depth));
                }
                call("dot", vec![Expr::Vector(lhs), Expr::Vector(rhs)])
            }
            6 => call("values", vec![self.range_expr_value()]),
            _ => {
                let name = self.pick_owned(&["sum", "product"]);
                let range = Expr::Range {
                    start: Box::new(Expr::Number(1.0)),
                    next: None,
                    end: Box::new(Expr::Number(
                        1.0 + self.rng.below(self.config.max_range_len.min(4)) as f64,
                    )),
                };
                call(&name, vec![range])
            }
        }
    }

    /// Generate an evaluable numeric expression (real or complex).
    pub fn number_expr(&mut self) -> Expr {
        let depth = self.config.max_depth;
        self.number_expr_inner(depth)
    }

    /// Generate an evaluable linear quantity expression.
    pub fn quantity_expr(&mut self) -> Expr {
        let depth = self.config.max_depth;
        self.quantity_expr_inner(depth)
    }

    /// Generate an evaluable affine-temperature expression.
    pub fn temperature_expr(&mut self) -> Expr {
        let depth = self.config.max_depth;
        self.temperature_expr_inner(depth)
    }

    /// Generate an evaluable boolean expression.
    pub fn bool_expr(&mut self) -> Expr {
        let depth = self.config.max_depth;
        self.bool_expr_inner(depth)
    }

    /// Generate an evaluable string expression.
    pub fn string_expr(&mut self) -> Expr {
        let depth = self.config.max_depth;
        self.string_expr_inner(depth)
    }

    /// Generate an evaluable vector literal/expression.
    pub fn vector_expr(&mut self) -> Expr {
        let depth = self.config.max_depth;
        self.vector_expr_inner(depth)
    }

    /// Generate an evaluable matrix literal/expression.
    pub fn matrix_expr(&mut self) -> Expr {
        let depth = self.config.max_depth;
        self.matrix_expr_inner(depth)
    }

    /// Generate an evaluable numeric or quantity range expression.
    pub fn range_expr(&mut self) -> Expr {
        self.range_expr_value()
    }

    /// Generate an evaluable in-bounds indexing expression.
    pub fn index_expr(&mut self) -> Expr {
        let depth = self.config.max_depth;
        self.index_expr_inner(depth)
    }

    /// Generate an evaluable array/range builtin application.
    pub fn array_builtin_expr(&mut self) -> Expr {
        let depth = self.config.max_depth;
        self.array_builtin_expr_inner(depth)
    }

    /// Generate an evaluable expression drawn from every category.
    pub fn expr(&mut self) -> Expr {
        match self.rng.below(10) {
            0 => self.number_expr(),
            1 => self.quantity_expr(),
            2 => self.temperature_expr(),
            3 => self.bool_expr(),
            4 => self.string_expr(),
            5 => self.vector_expr(),
            6 => self.matrix_expr(),
            7 => self.range_expr_value(),
            8 => self.index_expr(),
            _ => self.array_builtin_expr(),
        }
    }

    /// Generate a single parser-normalized, self-contained statement.
    ///
    /// The statement parses and evaluates successfully in a fresh environment.
    pub fn statement(&mut self) -> Statement {
        let serial = self.next_serial();
        match self.rng.below(3) {
            0 => Statement::Evaluate(self.expr()),
            1 => Statement::Define {
                name: format!("var{serial}"),
                expr: self.expr(),
            },
            _ => {
                let name = format!("fn{serial}");
                let body = bin(
                    BinOp::Add,
                    bin(BinOp::Mul, ident("x"), Expr::Number(2.0)),
                    self.real_literal_value(true),
                );
                Statement::DefineFunction {
                    name,
                    params: vec!["x".to_string()],
                    body,
                }
            }
        }
    }

    /// Generate a parser-compatible single-expression source string.
    pub fn source_expression(&mut self) -> String {
        expr_to_source(&self.expr())
    }

    /// Generate one lexer/parser literal form (integer, float, scientific,
    /// negative, zero, constant, imaginary, boolean).
    pub fn literal_source(&mut self) -> String {
        self.pick_owned(LITERAL_SOURCES)
    }

    /// Generate a source script guaranteed to parse and evaluate in order.
    ///
    /// Lines cover typed evaluations, variable/function definitions, lexical
    /// captures, safe recursion (`fact`, `fib`), indexed vector/matrix/range
    /// lookups and array builtins within [`GenConfig::max_script_lines`].
    pub fn source(&mut self) -> String {
        let max_lines = self.config.max_script_lines;
        let statements = self.script_statements_bounded(max_lines);
        let mut out = String::new();
        for statement in &statements {
            out.push_str(&statement_to_source(statement));
            out.push('\n');
        }
        out
    }

    fn append_segment(&mut self, kind: u64, out: &mut Vec<Statement>) {
        match kind {
            0 => out.push(Statement::Evaluate(self.expr())),
            1 => {
                let serial = self.next_serial();
                out.push(Statement::Define {
                    name: format!("var{serial}"),
                    expr: self.expr(),
                });
            }
            2 => out.push(Statement::Evaluate(self.number_expr())),
            3 => out.push(Statement::Evaluate(self.quantity_expr())),
            4 => out.push(Statement::Evaluate(self.temperature_expr())),
            5 => out.push(Statement::Evaluate(self.bool_expr())),
            6 => out.push(Statement::Evaluate(self.string_expr())),
            7 => out.push(Statement::Evaluate(self.vector_expr())),
            8 => out.push(Statement::Evaluate(self.matrix_expr())),
            9 => out.push(Statement::Evaluate(self.range_expr_value())),
            10 => out.push(Statement::Evaluate(self.index_expr())),
            11 => out.push(Statement::Evaluate(self.array_builtin_expr())),
            12 => {
                let serial = self.next_serial();
                let name = format!("f{serial}");
                let body = bin(
                    BinOp::Add,
                    bin(BinOp::Mul, ident("x"), ident("y")),
                    self.real_literal_value(true),
                );
                out.push(Statement::DefineFunction {
                    name: name.clone(),
                    params: vec!["x".to_string(), "y".to_string()],
                    body,
                });
                let arg_x = self.real_literal_value(true);
                let arg_y = self.real_literal_value(true);
                out.push(Statement::Evaluate(call(&name, vec![arg_x, arg_y])));
            }
            13 => {
                let serial = self.next_serial();
                let captured = format!("a{serial}");
                let name = format!("g{serial}");
                let value = self.real_literal_value(true);
                out.push(Statement::Define {
                    name: captured.clone(),
                    expr: value,
                });
                let body = bin(BinOp::Mul, ident(&captured), ident("x"));
                out.push(Statement::DefineFunction {
                    name: name.clone(),
                    params: vec!["x".to_string()],
                    body,
                });
                out.push(Statement::Define {
                    name: captured,
                    expr: self.real_literal_value(true),
                });
                out.push(Statement::Evaluate(call(
                    &name,
                    vec![self.real_literal_value(true)],
                )));
            }
            14 => {
                let serial = self.next_serial();
                let name = format!("fact{serial}");
                let condition = compare(CompareOp::Le, ident("n"), Expr::Number(1.0));
                let recursive = call(&name, vec![bin(BinOp::Sub, ident("n"), Expr::Number(1.0))]);
                let step = bin(BinOp::Mul, ident("n"), recursive);
                out.push(Statement::DefineFunction {
                    name: name.clone(),
                    params: vec!["n".to_string()],
                    body: call("if", vec![condition, Expr::Number(1.0), step]),
                });
                let argument = 1 + self.rng.below(6);
                out.push(Statement::Evaluate(call(
                    &name,
                    vec![Expr::Number(argument as f64)],
                )));
            }
            15 => {
                let serial = self.next_serial();
                let name = format!("fib{serial}");
                let condition = compare(CompareOp::Le, ident("n"), Expr::Number(1.0));
                let left = call(&name, vec![bin(BinOp::Sub, ident("n"), Expr::Number(1.0))]);
                let right = call(&name, vec![bin(BinOp::Sub, ident("n"), Expr::Number(2.0))]);
                let step = bin(BinOp::Add, left, right);
                out.push(Statement::DefineFunction {
                    name: name.clone(),
                    params: vec!["n".to_string()],
                    body: call("if", vec![condition, ident("n"), step]),
                });
                let argument = 1 + self.rng.below(8);
                out.push(Statement::Evaluate(call(
                    &name,
                    vec![Expr::Number(argument as f64)],
                )));
            }
            16 => {
                let serial = self.next_serial();
                let name = format!("vec{serial}");
                let len = self.config.max_items.min(3);
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(self.real_literal_value(true));
                }
                out.push(Statement::Define {
                    name: name.clone(),
                    expr: Expr::Vector(items),
                });
                out.push(Statement::Evaluate(Expr::Index {
                    target: Box::new(ident(&name)),
                    indices: vec![Expr::Number(0.0)],
                }));
            }
            17 => {
                let serial = self.next_serial();
                let name = format!("mat{serial}");
                let budget = self.config.max_items.max(2);
                let rows = 2;
                let cols = (budget / rows).clamp(1, 2);
                let mut data = Vec::with_capacity(rows * cols);
                for _ in 0..rows * cols {
                    data.push(self.real_literal_value(true));
                }
                out.push(Statement::Define {
                    name: name.clone(),
                    expr: Expr::Matrix { rows, cols, data },
                });
                out.push(Statement::Evaluate(Expr::Index {
                    target: Box::new(ident(&name)),
                    indices: vec![Expr::Number(0.0), Expr::Number((cols - 1) as f64)],
                }));
            }
            18 => {
                let serial = self.next_serial();
                let name = format!("rng{serial}");
                let max_end = (self.config.max_range_len.saturating_sub(1)).min(4);
                let end = self.rng.below(max_end + 1) as f64;
                out.push(Statement::Define {
                    name: name.clone(),
                    expr: Expr::Range {
                        start: Box::new(Expr::Number(0.0)),
                        next: None,
                        end: Box::new(Expr::Number(end)),
                    },
                });
                out.push(Statement::Evaluate(call("sum", vec![ident(&name)])));
            }
            19 => {
                let serial = self.next_serial();
                let name = format!("dv{serial}");
                let len = self.config.max_items.min(3);
                let items = (1..=len).map(|value| Expr::Number(value as f64)).collect();
                out.push(Statement::Define {
                    name: name.clone(),
                    expr: Expr::Vector(items),
                });
                out.push(Statement::Evaluate(call(
                    "dot",
                    vec![ident(&name), ident(&name)],
                )));
            }
            _ => {
                let serial = self.next_serial();
                let name = format!("pick{serial}");
                out.push(Statement::Define {
                    name: name.clone(),
                    expr: self.expr(),
                });
                out.push(Statement::Evaluate(ident(&name)));
            }
        }
    }

    fn segment_line_count(&self, kind: u64) -> usize {
        match kind {
            12 | 14 | 15 | 16 | 17 | 18 | 19 | 20 => 2,
            13 => 4,
            _ => 1,
        }
    }

    fn script_statements_bounded(&mut self, max_lines: usize) -> Vec<Statement> {
        let mut out = Vec::with_capacity(max_lines);
        while out.len() < max_lines {
            let remaining = max_lines - out.len();
            let mut eligible = Vec::with_capacity(21);
            for kind in 0..=20 {
                if self.segment_line_count(kind) <= remaining {
                    eligible.push(kind);
                }
            }
            if eligible.is_empty() {
                break;
            }
            let kind = *self.pick_one(&eligible);
            self.append_segment(kind, &mut out);
        }
        out
    }

    fn random_text(&mut self) -> String {
        if self.rng.next_bool() {
            let text = *self.pick_one(CURATED_STRINGS);
            let limit = self.config.max_string_chars;
            return text.chars().take(limit).collect();
        }
        let max = self.config.max_string_chars;
        let len = self.rng.below(max as u64 + 1) as usize;
        let mut out = String::new();
        for _ in 0..len {
            out.push(*self.pick_one(CURATED_TEXT_CHARS));
        }
        out
    }

    fn metadata_chars(&mut self, max: usize) -> String {
        let len = self.rng.below(max as u64 + 1) as usize;
        let mut out = String::new();
        for _ in 0..len {
            out.push(*self.pick_one(METADATA_CHARS));
        }
        out
    }

    fn metadata_scalar_json(&mut self) -> String {
        match self.rng.below(5) {
            0 => "null".to_string(),
            1 => {
                if self.rng.next_bool() {
                    "true".to_string()
                } else {
                    "false".to_string()
                }
            }
            2 => {
                let value = self.rng.range_i64_inclusive(-10_000, 10_000);
                value.to_string()
            }
            3 => {
                let value = (self.rng.range_f64(-1000.0, 1000.0) * 4.0).round() / 4.0;
                let normalized = if value == 0.0 { 0.0 } else { value };
                if normalized.fract() == 0.0 {
                    format!("{normalized:.1}")
                } else {
                    format!("{normalized}")
                }
            }
            _ => json_escape(&self.metadata_chars(self.config.max_string_chars.min(16))),
        }
    }

    fn metadata_value_json(&mut self, depth: usize) -> String {
        if depth >= 2 {
            return self.metadata_scalar_json();
        }
        match self.rng.below(4) {
            0 | 1 => self.metadata_scalar_json(),
            2 => {
                let len = self.rng.below(4) as usize;
                let mut parts = Vec::with_capacity(len);
                for _ in 0..len {
                    parts.push(self.metadata_scalar_json());
                }
                format!("[{}]", parts.join(","))
            }
            _ => {
                let len = 1 + self.rng.below(2) as usize;
                let mut keys: Vec<&str> = METADATA_KEYS.to_vec();
                self.rng.shuffle(&mut keys);
                let mut parts = Vec::with_capacity(len);
                for (index, key) in keys.into_iter().take(len).enumerate() {
                    let unique_key = format!("{key}{index}");
                    let value = self.metadata_value_json(depth + 1);
                    parts.push(format!("{}:{}", json_escape(&unique_key), value));
                }
                format!("{{{}}}", parts.join(","))
            }
        }
    }

    fn generate_metadata(&mut self, page: Page) -> Metadata {
        let entries = if self.rng.below(4) == 0 {
            0
        } else {
            1 + self.rng.below(3) as usize
        };
        let mut keys: Vec<&str> = METADATA_KEYS.to_vec();
        self.rng.shuffle(&mut keys);
        let mut fields = Vec::with_capacity(entries);
        for (index, key) in keys.into_iter().take(entries).enumerate() {
            let value = self.metadata_value_json(0);
            fields.push(format!(
                "{}:{}",
                json_escape(&format!("{key}{index}")),
                value
            ));
        }
        let metadata_json = format!("{{{}}}", fields.join(","));
        let doc = format!(
            concat!(
                "{{\"format\":\"mathcrab.worksheet\",\"version\":0,\"title\":\"\",",
                "\"pages\":[{{\"width\":{},\"height\":{}}}],\"regions\":[],",
                "\"settings\":{{\"unit_system\":\"si\",\"show_units\":true,\"precision\":4}},",
                "\"metadata\":{}}}"
            ),
            page.width, page.height, metadata_json
        );
        match from_mcrab_str(&doc) {
            Ok(worksheet) => worksheet.metadata,
            Err(_) => Metadata::new(),
        }
    }

    fn random_page(&mut self) -> Page {
        if self.rng.below(3) == 0 {
            let (width, height) = *self.pick_one(PAGE_SHAPES);
            Page { width, height }
        } else {
            let width = ((200.0 + self.rng.range_f64(0.0, 1000.0) * 4.0).round() / 4.0) as f32;
            let height = ((200.0 + self.rng.range_f64(0.0, 1000.0) * 4.0).round() / 4.0) as f32;
            Page {
                width: width.clamp(1.0_f32, 1_000_000.0_f32),
                height: height.clamp(1.0_f32, 1_000_000.0_f32),
            }
        }
    }

    /// Generate a valid worksheet with pages, regions, IDs, positions,
    /// optional sizes, settings, metadata, text/math regions and bounded
    /// multi-page layouts.
    ///
    /// Every math region is generated from evaluable statements and placed so
    /// that reading order matches generation order; evaluating the math regions
    /// in reading order succeeds.
    pub fn worksheet(&mut self) -> Worksheet {
        let title = self.random_text();
        let page_count = if self.config.max_pages <= 1 {
            1
        } else {
            1 + self.rng.below(self.config.max_pages as u64) as usize
        };
        let mut pages = Vec::with_capacity(page_count);
        for _ in 0..page_count {
            pages.push(self.random_page());
        }
        let unit_system = match self.rng.below(3) {
            0 => UnitSystem::Si,
            1 => UnitSystem::Us,
            _ => UnitSystem::Cgs,
        };
        let settings = Settings {
            unit_system,
            show_units: self.rng.next_bool(),
            precision: 1 + self.rng.below(15) as u8,
        };
        let first_page = pages.first().copied().unwrap_or_default();
        let metadata = self.generate_metadata(first_page);

        let target = 1 + self.rng.below(self.config.max_regions as u64) as usize;
        let max_text = (target - 1).min(3);
        let mut text_count = if max_text > 0 {
            self.rng.below(max_text as u64 + 1) as usize
        } else {
            0
        };
        if target >= 2 && self.rng.below(3) == 0 {
            text_count = text_count.max(1);
        }
        let math_count = target.saturating_sub(text_count).max(1);
        let statements = self.script_statements_bounded(math_count);

        let mut regions: Vec<RegionKind> = statements.into_iter().map(RegionKind::Math).collect();
        for _ in 0..text_count {
            let text = self.random_text();
            let insert_at = self.rng.below(regions.len() as u64 + 1) as usize;
            regions.insert(insert_at, RegionKind::Text(text));
        }

        let mut worksheet = Worksheet::new(title);
        worksheet.pages = pages;
        worksheet.settings = settings;
        worksheet.metadata = metadata;
        let page_total = worksheet.pages.len();
        let region_count = regions.len();
        for (index, kind) in regions.into_iter().enumerate() {
            let x = 36.0 + self.rng.below(1600) as f32 * 0.25;
            let y = 72.0 + index as f32 * 48.0 + self.rng.below(15) as f32 * 0.25;
            let id = worksheet.add(Position { x, y }, kind);
            if self.rng.below(3) != 0 {
                let width = 20.0 + self.rng.below(2000) as f32 * 0.25;
                let height = 20.0 + self.rng.below(2000) as f32 * 0.25;
                worksheet.set_region_size(id, Some(Size { width, height }));
            }
            if page_total > 1 {
                // Non-decreasing page assignment preserves page-then-geometry
                // reading order matching generation order.
                let page = (index * page_total) / region_count.max(1);
                worksheet.set_region_page(id, page);
            }
        }
        worksheet
    }

    /// Generate a source string that is guaranteed to fail parsing cleanly.
    pub fn invalid_source(&mut self) -> String {
        match self.rng.below(3) {
            0 => {
                let expr = self.source_expression();
                format!("({expr}")
            }
            1 => {
                let literal = self.literal_source();
                format!("{literal} @")
            }
            _ => self.pick_owned(INVALID_SOURCES),
        }
    }

    /// Generate `.mcrab` bytes that are guaranteed to be rejected cleanly.
    pub fn invalid_mcrab_bytes(&mut self) -> Vec<u8> {
        match self.rng.below(4) {
            0 => vec![0xFF, 0x00, 0x7B, 0x7D],
            1 => {
                let mut bytes = vec![0xEF, 0xBB, 0xBF];
                bytes.extend_from_slice(b"{}");
                bytes
            }
            2 => b"{\"format\":\"mathcrab.worksheet\",\"version\":99}".to_vec(),
            _ => {
                let worksheet = self.worksheet();
                match mathcrab_document::to_mcrab_bytes(&worksheet) {
                    Ok(bytes) if bytes.len() > 2 => bytes[..bytes.len() - 2].to_vec(),
                    _ => b"{".to_vec(),
                }
            }
        }
    }
}

fn is_ascii_document_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Convenience: generate one expression from `seed` with default config.
pub fn expr_from_seed(seed: u64, config: &GenConfig) -> Expr {
    Generator::new(seed, *config).expr()
}

/// Convenience: generate one statement from `seed` with default config.
pub fn statement_from_seed(seed: u64, config: &GenConfig) -> Statement {
    Generator::new(seed, *config).statement()
}

/// Convenience: generate one source script from `seed` with default config.
pub fn source_from_seed(seed: u64, config: &GenConfig) -> String {
    Generator::new(seed, *config).source()
}

/// Convenience: generate one worksheet from `seed` with default config.
pub fn worksheet_from_seed(seed: u64, config: &GenConfig) -> Worksheet {
    Generator::new(seed, *config).worksheet()
}

/// Convenience: render a generated expression as parser-compatible source.
pub fn expression_source_from_seed(seed: u64, config: &GenConfig) -> String {
    Generator::new(seed, *config).source_expression()
}

/// Convenience: quote a Rust string as a Mathcrab string literal.
pub fn string_literal(text: &str) -> String {
    quote_string_literal(text)
}

/// True when `name` is usable as a generated variable/function identifier.
pub fn is_generated_identifier(name: &str) -> bool {
    is_valid_identifier(name) && !is_reserved_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generator_is_reproducible_and_seed_sensitive() {
        let mut a = Generator::from_seed(123);
        let mut b = Generator::from_seed(123);
        assert_eq!(a.source(), b.source());
        assert_eq!(a.worksheet(), b.worksheet());

        let mut c = Generator::from_seed(124);
        let mut d = Generator::from_seed(123);
        let first = d.source();
        // A fresh generator with a different seed should eventually diverge.
        let mut differs = false;
        for _ in 0..4 {
            if c.source() != first {
                differs = true;
                break;
            }
        }
        assert!(differs, "different seeds should produce different streams");
    }

    #[test]
    fn config_clamps_bounds() {
        let config = GenConfig {
            max_depth: 0,
            max_items: 0,
            max_script_lines: 0,
            max_regions: 0,
            max_pages: 0,
            max_range_len: 0,
            max_string_chars: 0,
        }
        .normalized();
        assert_eq!(config.max_depth, 1);
        assert_eq!(config.max_items, 1);
        assert_eq!(config.max_script_lines, 1);
        assert_eq!(config.max_regions, 1);
        assert_eq!(config.max_pages, 1);
        assert_eq!(config.max_range_len, 1);
        assert_eq!(config.max_string_chars, 1);
    }

    fn assert_expr_respects_max_items(expr: &Expr, max_items: usize, context: &str) {
        match expr {
            Expr::Vector(items) => {
                assert!(
                    items.len() <= max_items,
                    "{context}: vector len {} > max_items {max_items}: {expr:?}",
                    items.len()
                );
                for item in items {
                    assert_expr_respects_max_items(item, max_items, context);
                }
            }
            Expr::Matrix { rows, cols, data } => {
                let budget = max_items.max(2);
                assert!(
                    data.len() <= budget,
                    "{context}: matrix {rows}x{cols} len {} > budget {budget}: {expr:?}",
                    data.len()
                );
                assert_eq!(data.len(), rows * cols);
                for item in data {
                    assert_expr_respects_max_items(item, max_items, context);
                }
            }
            Expr::Neg(inner) | Expr::Not(inner) => {
                assert_expr_respects_max_items(inner, max_items, context);
            }
            Expr::Call { args, .. } => {
                for arg in args {
                    assert_expr_respects_max_items(arg, max_items, context);
                }
            }
            Expr::Binary { lhs, rhs, .. }
            | Expr::Compare { lhs, rhs, .. }
            | Expr::Logical { lhs, rhs, .. } => {
                assert_expr_respects_max_items(lhs, max_items, context);
                assert_expr_respects_max_items(rhs, max_items, context);
            }
            Expr::Range { start, next, end } => {
                assert_expr_respects_max_items(start, max_items, context);
                if let Some(next) = next {
                    assert_expr_respects_max_items(next, max_items, context);
                }
                assert_expr_respects_max_items(end, max_items, context);
            }
            Expr::Index { target, indices } => {
                assert_expr_respects_max_items(target, max_items, context);
                for index in indices {
                    assert_expr_respects_max_items(index, max_items, context);
                }
            }
            Expr::Number(_)
            | Expr::Bool(_)
            | Expr::String(_)
            | Expr::AffineQuantity { .. }
            | Expr::Ident(_)
            | Expr::Derivative { .. }
            | Expr::PartialDerivative { .. }
            | Expr::Integral { .. }
            | Expr::Summation { .. }
            | Expr::Product { .. }
            | Expr::Gradient { .. }
            | Expr::Limit { .. }
            | Expr::Program(_) => {}
        }
    }

    #[test]
    fn generators_enforce_max_items_in_index_builtins_and_scripts() {
        for raw_max_items in [0_usize, 1, 2, 4] {
            let raw = GenConfig {
                max_items: raw_max_items,
                ..GenConfig::default()
            };
            let max_items = raw.normalized().max_items;
            for seed in 0_u64..48 {
                let mut generator = Generator::new(seed, raw);
                let index = generator.index_expr();
                assert_expr_respects_max_items(
                    &index,
                    max_items,
                    &format!("seed={seed} raw_max_items={raw_max_items} index_expr"),
                );
                let builtin = generator.array_builtin_expr();
                assert_expr_respects_max_items(
                    &builtin,
                    max_items,
                    &format!("seed={seed} raw_max_items={raw_max_items} array_builtin_expr"),
                );
                let script = generator.source();
                for (line_idx, line) in script
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .enumerate()
                {
                    let stmt = mathcrab_parser::parse_statement(line).unwrap();
                    let expr = match &stmt {
                        Statement::Define { expr, .. }
                        | Statement::GlobalDefine { expr, .. }
                        | Statement::Evaluate(expr) => expr,
                        Statement::DefineFunction { body, .. } => body,
                        Statement::SymbolicEval { expr, .. } => expr,
                    };
                    assert_expr_respects_max_items(
                        expr,
                        max_items,
                        &format!(
                            "seed={seed} raw_max_items={raw_max_items} script line {}",
                            line_idx + 1
                        ),
                    );
                }
            }
        }
    }
}
