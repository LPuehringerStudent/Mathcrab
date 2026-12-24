//! Design matrices and changes of them.

use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;

use super::super::prob;
use super::super::util::real_number;
use super::*;

// ---------------------------------------------------------------------------
// Factorial designs
// ---------------------------------------------------------------------------

/// Every combination of levels, the first factor changing fastest.
fn all_combinations(levels: &[usize]) -> Result<Vec<Vec<f64>>, ValueError> {
    let runs = levels
        .iter()
        .try_fold(1_usize, |runs, &count| runs.checked_mul(count))
        .filter(|runs| runs.saturating_mul(levels.len() + 2) <= MAX_CELLS)
        .ok_or_else(|| invalid("the design would have too many runs"))?;
    let two_levels = levels.iter().all(|&count| count == 2);
    let mut repeats = 1;
    let mut columns = Vec::with_capacity(levels.len());
    for &count in levels {
        let level = |run: usize| (run / repeats % count) as f64;
        columns.push(
            (0..runs)
                .map(|run| {
                    if two_levels {
                        2.0 * level(run) - 1.0
                    } else {
                        level(run)
                    }
                })
                .collect(),
        );
        repeats *= count;
    }
    Ok(columns)
}

fn design(names: Vec<String>, columns: &[Vec<f64>]) -> Result<Value, ValueError> {
    Design::from_columns(names, vec![1; columns[0].len()], columns)?.into_value()
}

fn letters(count: usize) -> Vec<String> {
    (0..count).map(letter).collect()
}

pub(super) fn full_factorial(args: &[Value]) -> Result<Value, ValueError> {
    let (count, levels) = match args {
        [count] => (count, None),
        [count, levels] => (count, Some(levels)),
        _ => return Err(wrong_arity("fullfact", "1 or 2", args.len())),
    };
    let count = positive_integer(count, "the number of factors")?;
    if count > 2 * MAX_FACTORS {
        return Err(invalid("there are too many factors"));
    }
    let what = "the number of levels";
    let levels = match levels {
        None => vec![2; count],
        Some(levels @ (Value::Vector(_) | Value::Matrix(_) | Value::Range(_))) => {
            let (rows, cols, items) = elements(levels)?;
            if cols != 1 || rows != count {
                return Err(invalid("there must be a number of levels for each factor"));
            }
            items
                .iter()
                .map(|item| positive_integer(item, what))
                .collect::<Result<_, _>>()?
        }
        Some(levels) => vec![positive_integer(levels, what)?; count],
    };
    design(letters(count), &all_combinations(&levels)?)
}

/// A two-level design with fewer runs than combinations. Its first factors
/// run through all combinations; each other one is a product of them.
#[derive(Debug)]
struct Fraction {
    /// Factors that run through all combinations.
    base: usize,
    generators: Vec<Generator>,
}

#[derive(Debug)]
struct Generator {
    negative: bool,
    word: String,
    mask: u32,
}

/// Default generators, first the number of factors.
const GENERATORS: &str = "3:AB 4:ABC 5:ABCD 5:AB,AC 6:ABCDE 6:ABC,BCD 6:AB,AC,BC 7:ABCDEF \
    7:ABCD,ABDE 7:ABC,BCD,ACD 7:AB,AC,BC,ABC 8:ABCDEFG 8:ABCD,ABEF 8:ABC,ABD,BCDE \
    8:BCD,ACD,ABC,ABD 9:ACDFG,BCEFG 9:ABCD,ACEF,CDEF 9:BCDE,ACDE,ABDE,ABCE \
    9:ABC,BCD,ACD,ABD,ABCD 10:ABCG,BCDE,ACDF 10:BCDF,ACDF,ABDE,ABCE \
    10:ABCD,ABCE,ABDE,ACDE,BCDE 10:ABC,BCD,ACD,ABD,ABCD,AB 11:ABCG,BCDE,ACDF,ABCDEFG \
    11:CDE,ABCD,ABF,BDEF,ADEF 11:ABC,BCD,CDE,ACD,ADE,BDE 11:ABC,BCD,ACD,ABD,ABCD,AB,AC \
    12:ACDG,ABCD,BCFG,ABDEFG,CDEF 12:DEF,ABC,BCDE,BCDF,ABEF,ACEF \
    12:ACE,ACD,ABD,ABE,CDE,ABCDE,ADE 12:ABC,ABD,ACD,BCD,ABCD,AB,AC,AD";

impl Fraction {
    /// The default design for `factors` factors with 2^(factors - power) runs.
    fn with_defaults(factors: usize, power: usize) -> Result<Self, ValueError> {
        if factors > MAX_FACTORS {
            return Err(invalid("there may be at most 26 factors"));
        }
        // Each product of two or more of the first factors makes one more.
        let base = factors.saturating_sub(power);
        if base < 2 || power > (1_usize << base) - 1 - base {
            return Err(invalid("there are not enough runs for this many factors"));
        }
        let known = GENERATORS.split_whitespace().find_map(|entry| {
            let (count, words) = entry.split_once(':')?;
            let words: Vec<String> = words.split(',').map(str::to_owned).collect();
            (count.parse() == Ok(factors) && words.len() == power).then_some(words)
        });
        let words = match known {
            Some(words) => words,
            None => {
                let mut words = Vec::with_capacity(power);
                for size in (2..=base).rev() {
                    for_each_combination(base, size, |chosen| {
                        if words.len() < power {
                            words.push(chosen.iter().map(|&factor| letter(factor)).collect());
                        }
                        Ok(())
                    })?;
                }
                words
            }
        };
        let generators = words
            .into_iter()
            .map(|word| Generator::new(word, false, base))
            .collect::<Result<_, _>>()?;
        Ok(Self { base, generators })
    }

    /// The design written as `A, B, C=AB`.
    fn parse(text: &str) -> Result<Self, ValueError> {
        let parts = split_list(text)?;
        if parts.len() > MAX_FACTORS {
            return Err(invalid("there may be at most 26 factors"));
        }
        let base = parts.iter().take_while(|part| !part.contains('=')).count();
        let mut generators = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            let (name, word) = match part.split_once('=') {
                Some((name, word)) => (name, Some(word)),
                None => (part.as_str(), None),
            };
            if name != letter(index) {
                return Err(invalid(format!(
                    "the factors must be in alphabetical order, with those that are products last: \
                     {} is expected in place of \"{part}\"",
                    letter(index)
                )));
            }
            let Some(word) = word else {
                if index >= base {
                    return Err(invalid("the factors that are products must be last"));
                }
                continue;
            };
            let negative = word.starts_with('-');
            let word = word.strip_prefix(['-', '+']).unwrap_or(word);
            generators.push(Generator::new(word.into(), negative, base)?);
        }
        Ok(Self { base, generators })
    }

    fn factors(&self) -> usize {
        self.base + self.generators.len()
    }

    fn columns(&self) -> Result<Vec<Vec<f64>>, ValueError> {
        let mut columns = all_combinations(&vec![2; self.base])?;
        let runs = columns[0].len();
        if runs.saturating_mul(self.factors() + 2) > MAX_CELLS {
            return Err(invalid("the design would have too many runs"));
        }
        for generator in &self.generators {
            let sign = if generator.negative { -1.0 } else { 1.0 };
            let column = (0..runs)
                .map(|run| sign * product(&columns[..self.base], generator.mask, run))
                .collect();
            columns.push(column);
        }
        Ok(columns)
    }

    /// Visit every product of factors that is the same in all runs, with
    /// whether it is -1.
    fn for_each_constant(&self, mut visit: impl FnMut(u32, bool)) {
        let words: Vec<(u32, bool)> = self
            .generators
            .iter()
            .enumerate()
            .map(|(index, generator)| {
                let own = 1 << (self.base + index);
                (generator.mask | own, generator.negative)
            })
            .collect();
        let (mut mask, mut negative) = (0, false);
        // Each step of a Gray code changes one of the words in the product.
        for step in 1_u32..1 << words.len() {
            let (word, sign) = words[step.trailing_zeros() as usize];
            mask ^= word;
            negative ^= sign;
            visit(mask, negative);
        }
    }
}

impl Generator {
    fn new(word: String, negative: bool, base: usize) -> Result<Self, ValueError> {
        let mask = mask_of(&factors_of(&word, base)?);
        if mask == 0 {
            return Err(invalid("a generator needs at least one factor"));
        }
        Ok(Self {
            negative,
            word,
            mask,
        })
    }
}

/// Product of the factors in `mask` in one run.
fn product(columns: &[Vec<f64>], mask: u32, run: usize) -> f64 {
    columns
        .iter()
        .enumerate()
        .filter(|(factor, _)| *factor < 32 && mask & (1 << factor) != 0)
        .map(|(_, column)| column[run])
        .product()
}

pub(super) fn fractional_factorial(args: &[Value]) -> Result<Value, ValueError> {
    let fraction = match args {
        [Value::String(generators)] => Fraction::parse(generators)?,
        [Value::String(_), _] => {
            return Err(invalid("generators in a string need no second argument"));
        }
        [factors, power] => Fraction::with_defaults(
            positive_integer(factors, "the number of factors")?,
            positive_integer(power, "the power of the fraction")?,
        )?,
        _ => return Err(wrong_arity("fractfact", "1 or 2", args.len())),
    };
    let mut names = letters(fraction.base);
    for (index, generator) in fraction.generators.iter().enumerate() {
        names.push(format!(
            "{}={}{}",
            letter(fraction.base + index),
            if generator.negative { "-" } else { "" },
            generator.word
        ));
    }
    design(names, &fraction.columns()?)
}

fn parse_generators(value: &Value) -> Result<Fraction, ValueError> {
    Fraction::parse(string_ref(value)?)
}

pub(super) fn runs(args: &[Value]) -> Result<Value, ValueError> {
    let fraction = parse_generators(one_arg("fractruns", args)?)?;
    number(f64::from(1_u32 << fraction.base))
}

/// Mathcad counts the minus sign of a word as a factor; it is none here.
pub(super) fn resolution(args: &[Value]) -> Result<Value, ValueError> {
    let fraction = parse_generators(one_arg("fractresol", args)?)?;
    let mut shortest: Option<u32> = None;
    fraction.for_each_constant(|mask, _| {
        let length = mask.count_ones();
        shortest = Some(shortest.map_or(length, |found| found.min(length)));
    });
    number(f64::from(shortest.unwrap_or(0)))
}

pub(super) fn aliases(args: &[Value]) -> Result<Value, ValueError> {
    let (generators, effects, order) = match args {
        [generators, effects] => (generators, effects, None),
        [generators, effects, order] => (generators, effects, Some(order)),
        _ => return Err(wrong_arity("fractalias", "2 or 3", args.len())),
    };
    let fraction = parse_generators(generators)?;
    let order = order
        .map(|order| positive_integer(order, "the order"))
        .transpose()?;
    if order.is_none() && fraction.generators.len() > 12 {
        return Err(invalid(
            "there are too many aliases; ask for those of one order",
        ));
    }
    let labels = string_ref(effects)?;
    let labels = labels
        .split([' ', ',', '\t', ':', ';'])
        .filter(|part| !part.is_empty());
    let mut cells = Vec::new();
    for (label, effect) in labels.zip(split_list(string_ref(effects)?)?) {
        let effect = mask_of(&factors_of(&effect, fraction.factors())?);
        let mut found = BTreeSet::new();
        fraction.for_each_constant(|mask, negative| {
            let alias = effect ^ mask;
            let length = alias.count_ones();
            if alias != 0 && order.is_none_or(|order| length as usize == order) {
                let name: String = (0..MAX_FACTORS)
                    .filter(|factor| alias & (1 << factor) != 0)
                    .map(letter)
                    .collect();
                found.insert((length, name, negative));
            }
        });
        let names: Vec<String> = found
            .into_iter()
            .map(|(_, name, negative)| if negative { format!("-{name}") } else { name })
            .collect();
        cells.extend([text(label), text(&names.join(", "))]);
    }
    if cells.is_empty() {
        return Err(invalid("the string must not be empty"));
    }
    Value::matrix(cells.len() / 2, 2, cells)
}

// ---------------------------------------------------------------------------
// Plackett-Burman, Box-Wilson and tables
// ---------------------------------------------------------------------------

/// First column of the designs in which every other column is the one before
/// moved down by one run. A last run has -1 everywhere.
const CYCLES: &[&str] = &[
    "+++-+--",
    "++-+++---+-",
    "++++-+-++--+---",
    "++--++++-+-+----++-",
    "+++++-+-++--++--+-+----",
    "----+-+-+++-++---+++++--++-+--+",
    "-+-+++---+++++-+++--+----+-+-++--+-",
    "++--+-+--+++-+++++---+-+++-----+---++-+-++-",
    "+++++-++++--+-+-+++--+--++-++---+-+-++----+----",
];

/// The design with 28 runs is made of three squares, moved on in each third.
const SQUARES: [&str; 3] = [
    "+-++++---++-+++----+++++------+-++++---++-+++----++++++++---+-++++---++-+++----++",
    "-+---+--+--++--+--+---+--+---+-+---++----++---+-+---+---+--+-+-+--+----+-+--+-+--",
    "++-+-++-+-++++-++-+-+-++-+++-+++-+-+++--++++--+++-+-+++-++-+++-++-++--++-++-+++-+",
];

fn sign(c: u8) -> f64 {
    match c {
        b'+' => 1.0,
        b'-' => -1.0,
        _ => 0.0,
    }
}

fn plackett_burman_columns(runs: usize) -> Vec<Vec<f64>> {
    match runs {
        28 => (0..27)
            .map(|factor| {
                let cell = |run: usize| {
                    let square = SQUARES[(factor / 9 + 3 - run / 9) % 3].as_bytes();
                    sign(square[run % 9 * 9 + factor % 9])
                };
                (0..27).map(cell).chain([-1.0]).collect()
            })
            .collect(),
        // Mathcad repeats the cycle of 20 runs instead, which leaves most of
        // the factors correlated. This is the design with 20 runs doubled.
        40 => {
            let half = plackett_burman_columns(20);
            let twice = |sign: f64| {
                move |column: &Vec<f64>| {
                    let again = column.iter().map(|x| sign * x);
                    column.iter().copied().chain(again).collect::<Vec<f64>>()
                }
            };
            let mut columns: Vec<Vec<f64>> = half.iter().map(twice(1.0)).collect();
            columns.push(twice(-1.0)(&vec![1.0; 20]));
            columns.extend(half.iter().map(twice(-1.0)));
            columns
        }
        _ => {
            let cycle = CYCLES
                .iter()
                .find(|cycle| cycle.len() + 1 == runs)
                .map_or(&[][..], |cycle| cycle.as_bytes());
            let count = cycle.len();
            (0..count)
                .map(|factor| {
                    (0..count)
                        .map(|run| sign(cycle[(run + count - factor) % count]))
                        .chain([-1.0])
                        .collect()
                })
                .collect()
        }
    }
}

pub(super) fn plackett_burman(args: &[Value]) -> Result<Value, ValueError> {
    let runs = positive_integer(one_arg("plackettburman", args)?, "the number of runs")?;
    if !runs.is_multiple_of(4) || !(8..=48).contains(&runs) {
        return Err(invalid(
            "the number of runs must be a multiple of 4 from 8 to 48",
        ));
    }
    design(letters(runs - 1), &plackett_burman_columns(runs))
}

pub(super) fn box_wilson(args: &[Value]) -> Result<Value, ValueError> {
    let (factors, options) = match args {
        [factors] => (factors, None),
        [factors, centers, distance] => (factors, Some((centers, distance))),
        _ => return Err(wrong_arity("boxwilson", "1 or 3", args.len())),
    };
    let factors = positive_integer(factors, "the number of factors")?;
    let mut columns = match factors {
        2..=4 => all_combinations(&vec![2; factors])?,
        5..=7 => Fraction::with_defaults(factors, 1)?.columns()?,
        8..=9 => Fraction::with_defaults(factors, 2)?.columns()?,
        _ => return Err(invalid("the number of factors must be from 2 to 9")),
    };
    let corners = columns[0].len() as f64;
    let (centers, distance) = match options {
        Some((centers, distance)) => (
            positive_integer(centers, "the number of center points")?,
            real_number(distance)?,
        ),
        None => (
            (4.0 * (corners + 1.0).sqrt() - 2.0 * factors as f64).ceil() as usize,
            corners.powf(0.25),
        ),
    };
    if centers.saturating_mul(factors) > MAX_CELLS {
        return Err(invalid("the design would have too many runs"));
    }
    for (factor, column) in columns.iter_mut().enumerate() {
        column.extend(std::iter::repeat_n(0.0, centers + 2 * factors));
        let first = corners as usize + centers + 2 * factor;
        column[first] = distance;
        column[first + 1] = -distance;
    }
    design(letters(factors), &columns)
}

/// A design from the file of tables.
struct Tabulated {
    /// `taguchi 4 3`: a kind, then numbers of factors and levels.
    title: &'static str,
    blocks: usize,
    lines: Vec<&'static str>,
}

fn tables() -> &'static [Tabulated] {
    static TABLES: OnceLock<Vec<Tabulated>> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut tables: Vec<Tabulated> = Vec::new();
        let lines = include_str!("tables.txt").lines();
        for line in lines.filter(|line| !line.starts_with('#')) {
            if let Some((title, blocks)) = line.split_once(" blocks ") {
                tables.push(Tabulated {
                    title,
                    blocks: blocks.parse().unwrap_or(1),
                    lines: Vec::new(),
                });
            } else if let Some(table) = tables.last_mut() {
                table.lines.push(line);
            }
        }
        tables
    })
}

impl Tabulated {
    fn find(title: &str) -> Option<&'static Self> {
        tables().iter().find(|table| table.title == title)
    }

    fn columns(&self) -> Vec<Vec<f64>> {
        let level = |c: u8| match c {
            b'1'..=b'9' => f64::from(c - b'0'),
            _ => sign(c),
        };
        (0..self.lines[0].len())
            .map(|factor| {
                let cells = self.lines.iter().map(|line| line.as_bytes()[factor]);
                cells.map(level).collect()
            })
            .collect()
    }

    fn to_value(&self) -> Result<Value, ValueError> {
        let columns = self.columns();
        let size = self.lines.len() / self.blocks;
        let blocks = (0..self.lines.len()).map(|run| run / size + 1).collect();
        Design::from_columns(letters(columns.len()), blocks, &columns)?.into_value()
    }
}

pub(super) fn box_behnken(args: &[Value]) -> Result<Value, ValueError> {
    let factors = positive_integer(one_arg("boxbehnken", args)?, "the number of factors")?;
    Tabulated::find(&format!("boxbehnken {factors}"))
        .ok_or_else(|| invalid("the number of factors must be from 3 to 7"))?
        .to_value()
}

/// The designs that there are, for messages.
fn taguchi_designs(mixed: bool) -> String {
    let mut designs = Vec::new();
    for table in tables() {
        let Some(title) = table.title.strip_prefix("taguchi ") else {
            continue;
        };
        let numbers: Vec<&str> = title.split(' ').collect();
        if (numbers.len() == 4) == mixed {
            designs.push(format!("({})", numbers.join(", ")));
        }
    }
    designs.join(", ")
}

/// Mathcad has the design with six factors of five levels as five factors of
/// six levels, and two cells of the one with 21 factors swapped.
pub(super) fn taguchi(args: &[Value]) -> Result<Value, ValueError> {
    let [factors, levels] = args else {
        return Err(wrong_arity("taguchi", "2", args.len()));
    };
    let factors = positive_integer(factors, "the number of factors")?;
    let levels = positive_integer(levels, "the number of levels")?;
    Tabulated::find(&format!("taguchi {factors} {levels}"))
        .ok_or_else(|| {
            let designs = taguchi_designs(false);
            invalid(format!("there are only these Taguchi designs: {designs}"))
        })?
        .to_value()
}

pub(super) fn mixed_taguchi(args: &[Value]) -> Result<Value, ValueError> {
    let [factors, levels, more, more_levels] = args else {
        return Err(wrong_arity("mtaguchi", "4", args.len()));
    };
    let count = |value: &Value| positive_integer(value, "the numbers of factors and levels");
    let first = (count(factors)?, count(levels)?);
    let second = (count(more)?, count(more_levels)?);
    let title = |a: (usize, usize), b: (usize, usize)| {
        Tabulated::find(&format!("taguchi {} {} {} {}", a.0, a.1, b.0, b.1))
    };
    title(first, second)
        .or_else(|| title(second, first))
        .ok_or_else(|| {
            let designs = taguchi_designs(true);
            invalid(format!("there are only these Taguchi designs: {designs}"))
        })?
        .to_value()
}

// ---------------------------------------------------------------------------
// Changes
// ---------------------------------------------------------------------------

/// Mix the runs of each block.
pub(super) fn randomize(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    let design = Design::new(one_arg("randomize", args)?)?;
    let (_, size) = design.block_sizes()?;
    let mut order: Vec<usize> = (0..design.rows()).collect();
    for block in order.chunks_exact_mut(size) {
        for place in 0..size - 1 {
            let other = place + (prob::uniform(rng) * (size - place) as f64) as usize;
            block.swap(place, other.min(size - 1));
        }
    }
    let sorted = |column: &Vec<Value>| order.iter().map(|&run| column[run].clone()).collect();
    Design {
        runs: sorted(&design.runs),
        levels: design.levels.iter().map(sorted).collect(),
        ..design
    }
    .into_value()
}

/// Write names and real levels in place of letters and numbers.
pub(super) fn label(args: &[Value]) -> Result<Value, ValueError> {
    let [design, labels] = args else {
        return Err(wrong_arity("doelabel", "2", args.len()));
    };
    let mut design = Design::new(design)?;
    let (rows, cols, cells) = elements(labels)?;
    if rows < design.factors() {
        return Err(invalid("there must be a row of labels for each factor"));
    }
    for factor in 0..design.factors() {
        let row = &cells[factor * cols..(factor + 1) * cols];
        let name = string_ref(&row[0])
            .map_err(|_| invalid("the first column must have the names of the factors"))?;
        let found = analysis::Factor::new(&design, factor)?;
        let levels = row
            .get(1..=found.levels.len())
            .filter(|levels| !levels.iter().any(|level| matches!(level, Value::Undefined)))
            .ok_or_else(|| {
                let count = found.levels.len();
                invalid(format!("the factor \"{name}\" needs {count} levels"))
            })?;
        let mut unit = None;
        for level in levels.iter().filter(|level| string_ref(level).is_err()) {
            let (_, found) = number_with_unit(level)?;
            if !unit.get_or_insert_with(|| found.clone()).same_kind(&found) {
                return Err(ValueError::DimensionMismatch);
            }
        }
        design.names[factor] = name.to_owned();
        design.levels[factor] = found.of_run.iter().map(|&i| levels[i].clone()).collect();
    }
    design.into_value()
}

/// Default generators of blocks: numbers of factors and runs, then the
/// products that are the same within a block.
///
/// In Mathcad, some of those for nine and more factors name the factors
/// without the letter I and so ask for one that isn't there. They are
/// corrected here.
const BLOCK_GENERATORS: &str = "2 4 AB|3 8 ABC|3 8 AB,AC|4 16 ABCD|4 16 ABD,ACD|4 16 AB,BC,CD|\
    4 8 AB|4 8 AB,AC|5 32 ABCDE|5 32 ABC,CDE|5 32 ABE,BCE,CDE|5 32 AB,AC,CD,DE|5 16 AB|\
    5 16 AB,AC|5 16 AB,AC,AD|5 8 BC|6 64 ABCDEF|6 64 ABCF,CDEF|6 64 ACE,ABEF,ABCD|\
    6 64 ABF,ACF,CDF,DEF|6 64 AB,BC,CD,DE,EF|6 32 ABF|6 32 BC,ABF|6 32 AD,BC,ABF|\
    6 32 AB,BC,CD,DE|6 16 ACD|6 16 AE,ACD|6 16 AB,BC,BF|6 8 BE|7 128 ABCDEFG|7 128 ABCFG,CDEFG|\
    7 128 ABC,DEF,AFG|7 128 ABCD,EFG,CDE,ADG|7 128 ABG,BCG,CDG,DEG,EFG|7 128 AB,BC,CD,DE,EF,FG|\
    7 64 CDE|7 64 ACF,CDE|7 64 ACF,ADG,CDE|7 64 AB,AC,EF,EG|7 32 CDE|7 32 CF,CDE|7 32 AB,AD,CG|\
    7 16 ABD|7 16 AB,AC|7 16 AB,AC,AD|8 128 ABCD|8 128 ABCD,ABEF|8 128 ABCD,ABEF,BCEG|\
    8 128 BF,DE,ABG,AEH|8 128 AC,BD,BF,DE,AEH|8 64 ACE|8 64 ACE,BDF|8 64 BC,FH,BDF|\
    8 64 BC,DE,FH,BDF|8 32 ABE|8 32 EH,ABE|8 32 AB,AC,BD|8 16 AB|8 16 AB,AC|8 16 AB,AC,AD|\
    9 128 CDEI|9 128 ABFI,CDEI|9 128 ACF,AHI,BCI|9 128 AE,CG,BCI,BDE|9 64 BCE|9 64 ABF,ACI|\
    9 64 AD,AH,BDE|9 64 AC,AD,AI,BF|9 32 AEF|9 32 AB,CD|9 32 AB,AC,CD|9 16 AB|9 16 AB,AC|\
    10 128 ADG|10 128 ADG,BDF|10 128 AEH,AGJ,CDH|10 128 BH,EG,IJ,ADG|10 64 AGJ|10 64 CD,AGJ|\
    10 64 AG,CI,CJ|10 64 AC,AG,CI,CJ|10 32 AB|10 32 AB,BC|10 32 AB,AC,AH|10 16 AC|10 16 AD,AG|\
    11 128 ADJ|11 128 ADJ,BFH|11 128 ADI,AHK,BFH|11 128 BC,DF,GK,BFH|11 64 AHJ|11 64 FK,AHI|\
    11 64 CD,CE,DK|11 64 AB,AC,AE,AF|11 32 ABD|11 32 AJ,ABD|11 32 AB,AC,AD|11 16 AD|11 16 AE,AH|\
    12 128 ACF|12 128 BG,BJ|12 128 BG,BI,AGL|12 128 BG,BI,FL,AGL|12 64 ABL|12 64 AB,AC|\
    12 64 AB,AC,BL|12 64 AB,AD,BE,BL|12 32 ABC|12 32 DG,DH|12 32 AB,AC,AD|12 16 AG|12 16 AF,AG";

fn default_block_generators(
    factors: usize,
    runs: usize,
    blocks: usize,
) -> Result<Vec<String>, ValueError> {
    let mut possible = Vec::new();
    for entry in BLOCK_GENERATORS.split('|') {
        let parts: Vec<&str> = entry.split_whitespace().collect();
        let [count, of_runs, words] = parts[..] else {
            continue;
        };
        if count.parse() == Ok(factors) && of_runs.parse() == Ok(runs) {
            let words: Vec<String> = words.split(',').map(str::to_owned).collect();
            if 1 << words.len() == blocks {
                return Ok(words);
            }
            possible.push((1 << words.len()).to_string());
        }
    }
    Err(invalid(if possible.is_empty() {
        "there is no default for the blocks of this design; name the generators instead".into()
    } else {
        format!(
            "this design can have {} blocks; for others, name the generators",
            possible.join(", ")
        )
    }))
}

/// Split a design into blocks by the products of factors that are the same in
/// all runs of a block.
pub(super) fn block(args: &[Value]) -> Result<Value, ValueError> {
    let [design, blocks] = args else {
        return Err(wrong_arity("block", "2", args.len()));
    };
    let design = Design::new(design)?;
    let signs = design.signs()?;
    if design.block_sizes()?.0 != 1 {
        return Err(invalid("the design has blocks already"));
    }
    let (factors, runs) = (design.factors(), design.rows());
    let words = match blocks {
        Value::String(words) => split_list(words)?,
        count => match positive_integer(count, "the number of blocks")? {
            1 => return design.into_value(),
            count => default_block_generators(factors, runs, count)?,
        },
    };
    let masks: Vec<u32> = words
        .iter()
        .map(|word| Ok(mask_of(&factors_of(word, factors)?)))
        .collect::<Result<_, ValueError>>()?;
    let count = 1_usize
        .checked_shl(masks.len() as u32)
        .filter(|&count| count <= runs && runs.is_multiple_of(count))
        .ok_or_else(|| invalid("there are more blocks than runs"))?;
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); count];
    for run in 0..runs {
        let place = masks.iter().fold(0, |place, &mask| {
            2 * place + usize::from(product(&signs, mask, run) > 0.0)
        });
        members[place].push(run);
    }
    if members.iter().any(|runs| runs.len() != members[0].len()) {
        return Err(invalid(
            "these generators don't make blocks of the same size; one follows from the others",
        ));
    }
    let order: Vec<usize> = members.concat();
    let columns: Vec<Vec<f64>> = signs
        .iter()
        .map(|column| order.iter().map(|&run| column[run]).collect())
        .collect();
    let blocks = (0..runs).map(|run| run / (runs / count) + 1).collect();
    Design::from_columns(letters(factors), blocks, &columns)?.into_value()
}

/// Repeat a design with some or all of its levels reversed, as second block.
pub(super) fn foldover(args: &[Value]) -> Result<Value, ValueError> {
    let (design, reversed) = match args {
        [design] => (design, None),
        [design, reversed] => (design, Some(reversed)),
        _ => return Err(wrong_arity("foldover", "1 or 2", args.len())),
    };
    let design = Design::new(design)?;
    let mut columns = design.signs()?;
    let (factors, runs) = (design.factors(), design.rows());
    let full = u32::try_from(factors)
        .ok()
        .and_then(|n| 1_usize.checked_shl(n));
    if !runs.is_power_of_two() || full.is_some_and(|full| runs >= full) {
        return Err(invalid("the design must be a fractional factorial"));
    }
    if design.block_sizes()?.0 != 1 {
        return Err(invalid("the design has blocks already"));
    }
    let mut reverse = vec![reversed.is_none(); factors];
    if let Some(names) = reversed {
        for name in split_list(string_ref(names)?)? {
            match factors_of(&name, factors)?[..] {
                [factor] => reverse[factor] = true,
                _ => return Err(invalid(format!("\"{name}\" is not one factor"))),
            }
        }
    }
    for (column, reverse) in columns.iter_mut().zip(reverse) {
        let sign = if reverse { -1.0 } else { 1.0 };
        column.extend_from_within(..);
        column[runs..].iter_mut().for_each(|x| *x *= sign);
    }
    let blocks = (0..2 * runs).map(|run| run / runs + 1).collect();
    Design::from_columns(design.names, blocks, &columns)?.into_value()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether every pair of levels of two factors is there equally often.
    fn balanced(a: &[f64], b: &[f64]) -> bool {
        let runs = a.len();
        let count = |x: f64, y: f64| (0..runs).filter(|&run| a[run] == x && b[run] == y).count();
        let of = |column: &[f64], x: f64| column.iter().filter(|&&y| y == x).count();
        a.iter()
            .all(|&x| b.iter().all(|&y| count(x, y) * runs == of(a, x) * of(b, y)))
    }

    fn assert_orthogonal(name: &str, columns: &[Vec<f64>]) {
        for (i, a) in columns.iter().enumerate() {
            for b in &columns[..i] {
                assert!(balanced(a, b), "{name}: factor {}", letter(i));
            }
        }
    }

    #[test]
    fn plackett_burman_designs_are_orthogonal() {
        for runs in (8..=48).step_by(4) {
            let columns = plackett_burman_columns(runs);
            assert_eq!((columns.len(), columns[0].len()), (runs - 1, runs));
            assert_orthogonal(&runs.to_string(), &columns);
        }
    }

    #[test]
    fn taguchi_tables_are_orthogonal_and_have_what_their_titles_say() {
        let mut count = 0;
        for table in tables() {
            let Some(title) = table.title.strip_prefix("taguchi ") else {
                continue;
            };
            count += 1;
            let columns = table.columns();
            assert_orthogonal(title, &columns);
            let numbers: Vec<usize> = title.split(' ').map(|n| n.parse().unwrap()).collect();
            let mut levels: Vec<usize> = columns
                .iter()
                .map(|column| {
                    let mut found = column.clone();
                    found.sort_by(f64::total_cmp);
                    found.dedup();
                    found.len()
                })
                .collect();
            let expected = numbers.chunks(2).flat_map(|n| vec![n[1]; n[0]]);
            let mut expected: Vec<usize> = expected.collect();
            levels.sort_unstable();
            expected.sort_unstable();
            assert_eq!(levels, expected, "{title}");
        }
        assert_eq!(count, 31);
    }

    #[test]
    fn box_behnken_tables_are_balanced() {
        for (factors, runs) in [(3, 15), (4, 27), (5, 46), (6, 54), (7, 62)] {
            let table = Tabulated::find(&format!("boxbehnken {factors}")).unwrap();
            let columns = table.columns();
            assert_eq!((columns.len(), columns[0].len()), (factors, runs));
            for (i, a) in columns.iter().enumerate() {
                assert_eq!(a.iter().sum::<f64>(), 0.0);
                for b in &columns[..i] {
                    assert_eq!(a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>(), 0.0);
                }
            }
        }
    }

    /// Resolution of the default fractions, from the table in the reference.
    #[test]
    fn default_generators_have_the_best_resolution() {
        for (factors, power, expected) in [
            (3, 1, 3),
            (5, 1, 5),
            (6, 2, 4),
            (7, 4, 3),
            (8, 2, 5),
            (9, 2, 6),
            (10, 3, 5),
            (11, 4, 5),
            (12, 8, 3),
            // Without an entry in the table.
            (13, 8, 3),
            (15, 11, 3),
        ] {
            let fraction = Fraction::with_defaults(factors, power).unwrap();
            assert_eq!(fraction.factors(), factors);
            let mut shortest = u32::MAX;
            fraction.for_each_constant(|mask, _| shortest = shortest.min(mask.count_ones()));
            assert_eq!(shortest, expected, "{factors} {power}");
            assert_orthogonal(&format!("{factors} {power}"), &fraction.columns().unwrap());
        }
        assert!(Fraction::with_defaults(16, 12).is_err());
    }

    #[test]
    fn every_default_blocking_works() {
        for entry in BLOCK_GENERATORS.split('|') {
            let parts: Vec<&str> = entry.split_whitespace().collect();
            let (factors, runs): (usize, usize) =
                (parts[0].parse().unwrap(), parts[1].parse().unwrap());
            let count = 1 << parts[2].split(',').count();
            let power = factors - runs.trailing_zeros() as usize;
            let given = if power == 0 {
                full_factorial(&[number(factors as f64).unwrap()])
            } else {
                fractional_factorial(&[
                    number(factors as f64).unwrap(),
                    number(power as f64).unwrap(),
                ])
            };
            let result = block(&[given.unwrap(), number(f64::from(count)).unwrap()]);
            let blocked = Design::new(&result.unwrap_or_else(|e| panic!("{entry}: {e}"))).unwrap();
            assert_eq!(
                blocked.block_sizes().unwrap(),
                (count as usize, runs / count as usize)
            );
        }
    }
}
