//! Design of experiments: design matrices, factor screening, regression and
//! Monte Carlo samples.
//!
//! A design matrix has a row of titles, then one row for each run: its number,
//! its block and the level of every factor. The functions follow the
//! documented behaviour of Mathcad Prime, and the tests compare them with
//! values calculated by it. Where its results are wrong, the code says so.

use std::sync::atomic::AtomicU64;

use crate::error::ValueError;
use crate::value::Value;

use super::fitting::FunctionCall;
use super::table::{Unit, elements, number, number_with_unit, real_with_unit};
use super::util::{one_arg, real_integer, string_ref, wrong_arity};

mod analysis;
mod designs;
mod plots;
mod regression;
mod samples;

/// Most values a result of these functions may have.
const MAX_CELLS: usize = 2_000_000;
/// Factors that have a letter of their own.
const MAX_FACTORS: usize = 26;
/// Name of the call inside a function made by `polyfit`. The space keeps it
/// out of worksheets.
const POLYNOMIAL_VALUE: &str = "polyfit value";

fn invalid(message: impl Into<String>) -> ValueError {
    ValueError::InvalidArgument(message.into())
}

/// Dispatch by lowercase name, with `call` for functions of the worksheet.
pub(crate) fn dispatch(
    original: &str,
    name: &str,
    args: &[Value],
    rng: &AtomicU64,
    call: FunctionCall<'_>,
) -> Option<Result<Value, ValueError>> {
    Some(match name {
        "fullfact" => designs::full_factorial(args),
        "fractfact" => designs::fractional_factorial(args),
        "fractruns" => designs::runs(args),
        "fractresol" => designs::resolution(args),
        "fractalias" => designs::aliases(args),
        "plackettburman" => designs::plackett_burman(args),
        "boxbehnken" => designs::box_behnken(args),
        "boxwilson" => designs::box_wilson(args),
        "taguchi" => designs::taguchi(args),
        "mtaguchi" => designs::mixed_taguchi(args),
        "randomize" => designs::randomize(args, rng),
        "doelabel" => designs::label(args),
        "block" => designs::block(args),
        "foldover" => designs::foldover(args),
        "quickscreen" => analysis::quickscreen(args),
        "effects" => analysis::effects(args),
        "anova" => analysis::anova(args),
        "effectsgraph" => plots::effects_graph(args),
        "boxplot" => plots::box_plot(args),
        "boxplotgraph" => plots::box_plot_graph(args),
        "pareto" => plots::pareto(args),
        "polyfit" => regression::polyfit(args),
        "polyfitc" => regression::coefficients(args),
        "polyfitstat" => regression::statistics(args),
        "multidfit" => regression::multidfit(args, call),
        POLYNOMIAL_VALUE => regression::polynomial_value(args),
        "montecarlo" => samples::monte_carlo(args, rng, call),
        "normal" if original == "Normal" => samples::normal(args, rng),
        "lognormal" if original == "LogNormal" => samples::log_normal(args, rng),
        "uniform" if original == "Uniform" => samples::uniform(args, rng),
        "weibull" if original == "Weibull" => samples::weibull(args, rng),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Arguments
// ---------------------------------------------------------------------------

fn positive_integer(value: &Value, what: &str) -> Result<usize, ValueError> {
    match real_integer(value) {
        Ok(count) if count >= 1 => {
            usize::try_from(count).map_err(|_| invalid(format!("{what} is too large")))
        }
        Err(ValueError::DimensionMismatch) => Err(ValueError::DimensionMismatch),
        _ => Err(invalid(format!("{what} must be a positive integer"))),
    }
}

/// Parts of a list in a string, in capital letters.
fn split_list(text: &str) -> Result<Vec<String>, ValueError> {
    let parts: Vec<String> = text
        .split([' ', ',', '\t', ':', ';'])
        .filter(|part| !part.is_empty())
        .map(str::to_uppercase)
        .collect();
    if parts.is_empty() {
        return Err(invalid("the string must not be empty"));
    }
    Ok(parts)
}

/// `A`, `B`, … `Z`, `A1`, `B1`, …
fn letter(index: usize) -> String {
    let letter = char::from(b'A' + (index % MAX_FACTORS) as u8);
    match index / MAX_FACTORS {
        0 => letter.to_string(),
        round => format!("{letter}{round}"),
    }
}

/// The factors that the letters of `word` stand for, in their order.
fn factors_of(word: &str, count: usize) -> Result<Vec<usize>, ValueError> {
    word.chars()
        .map(|c| {
            let index = (c as usize).wrapping_sub('A' as usize);
            if index < count.min(MAX_FACTORS) {
                Ok(index)
            } else {
                Err(invalid(format!("there is no factor {c} in \"{word}\"")))
            }
        })
        .collect()
}

/// A set of factors as bits. A factor times itself is 1 at both levels, so a
/// letter written twice cancels out.
fn mask_of(factors: &[usize]) -> u32 {
    factors.iter().fold(0, |mask, factor| mask ^ (1 << factor))
}

/// An effect to report: one factor or an interaction of several.
#[derive(Debug, Clone, PartialEq)]
struct Effect {
    /// As in the argument: `AB`.
    name: String,
    factors: Vec<usize>,
}

/// The effects asked for with the optional last argument of an analysis.
#[derive(Debug)]
struct Wanted {
    effects: Vec<Effect>,
    /// Whether the blocks are named. `None` when they can't be, with an order.
    blocks: Option<bool>,
}

impl Wanted {
    fn new(argument: Option<&Value>, factors: usize) -> Result<Self, ValueError> {
        match argument {
            Some(Value::String(text)) => Self::named(text, factors),
            Some(order) => {
                let order = positive_integer(order, "the order")?;
                if order > factors {
                    return Err(invalid("the order is higher than the number of factors"));
                }
                Self::up_to(order, factors)
            }
            None => Self::up_to(1, factors),
        }
    }

    fn named(text: &str, factors: usize) -> Result<Self, ValueError> {
        let mut parts = split_list(text)?;
        let count = parts.len();
        parts.retain(|part| part != "BLOCKS");
        let blocks = parts.len() < count;
        let mut effects: Vec<Effect> = Vec::with_capacity(parts.len());
        for name in parts {
            let found = factors_of(&name, factors)?;
            let mut sorted = found.clone();
            sorted.sort_unstable();
            if sorted.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(invalid(format!("\"{name}\" has a factor twice")));
            }
            let mask = mask_of(&found);
            if effects.iter().any(|other| mask_of(&other.factors) == mask) {
                return Err(invalid(format!("the effect \"{name}\" is there twice")));
            }
            effects.push(Effect {
                name,
                factors: found,
            });
        }
        Ok(Self {
            effects,
            blocks: Some(blocks),
        })
    }

    fn up_to(order: usize, factors: usize) -> Result<Self, ValueError> {
        let mut effects = Vec::new();
        for size in 1..=order {
            for_each_combination(factors, size, |chosen| {
                if effects.len() >= 10_000 {
                    return Err(invalid("there are too many interactions of this order"));
                }
                effects.push(Effect {
                    name: chosen.iter().map(|&factor| letter(factor)).collect(),
                    factors: chosen.to_vec(),
                });
                Ok(())
            })?;
        }
        Ok(Self {
            effects,
            blocks: None,
        })
    }
}

/// Every choice of `size` numbers below `count`, in alphabetical order.
fn for_each_combination(
    count: usize,
    size: usize,
    mut visit: impl FnMut(&[usize]) -> Result<(), ValueError>,
) -> Result<(), ValueError> {
    if size > count {
        return Ok(());
    }
    let mut chosen: Vec<usize> = (0..size).collect();
    loop {
        visit(&chosen)?;
        let Some(last) = (0..size)
            .rev()
            .find(|&place| chosen[place] < count - size + place)
        else {
            return Ok(());
        };
        chosen[last] += 1;
        for place in last + 1..size {
            chosen[place] = chosen[place - 1] + 1;
        }
    }
}

// ---------------------------------------------------------------------------
// Design matrices
// ---------------------------------------------------------------------------

fn text(text: &str) -> Value {
    Value::String(text.into())
}

/// A matrix with a row of titles above `rows`.
fn titled(titles: &[&str], rows: Vec<Vec<Value>>) -> Result<Value, ValueError> {
    let count = rows.len() + 1;
    let mut cells: Vec<Value> = titles.iter().copied().map(text).collect();
    for row in rows {
        debug_assert_eq!(row.len(), titles.len());
        cells.extend(row);
    }
    Value::matrix(count, titles.len(), cells)
}

/// A design matrix given as an argument.
#[derive(Debug, Clone)]
struct Design {
    names: Vec<String>,
    runs: Vec<Value>,
    blocks: Vec<usize>,
    /// Levels of each factor, run by run.
    levels: Vec<Vec<Value>>,
}

impl Design {
    fn new(value: &Value) -> Result<Self, ValueError> {
        let (rows, cols, cells) = elements(value)?;
        let format = || {
            invalid(
                "this is no design matrix: it has a row of titles, then the run, the block and the levels",
            )
        };
        if rows < 2 || cols < 3 {
            return Err(format());
        }
        let names: Vec<String> = cells[2..cols]
            .iter()
            .map(|cell| string_ref(cell).map(str::to_owned))
            .collect::<Result<_, _>>()
            .map_err(|_| format())?;
        if cells[..2].iter().any(|cell| string_ref(cell).is_err()) {
            return Err(format());
        }
        let column = |col: usize| cells[cols..].iter().skip(col).step_by(cols).cloned();
        let blocks = column(1)
            .map(|cell| positive_integer(&cell, "the number of a block"))
            .collect::<Result<_, _>>()?;
        let levels: Vec<Vec<Value>> = (2..cols).map(|col| column(col).collect()).collect();
        for column in &levels {
            if column.iter().all(|level| string_ref(level).is_ok()) {
                continue;
            }
            let (_, unit) = real_with_unit(&column[0])?;
            for level in column {
                if !real_with_unit(level)?.1.same_kind(&unit) {
                    return Err(ValueError::DimensionMismatch);
                }
            }
        }
        Ok(Self {
            names,
            runs: column(0).collect(),
            blocks,
            levels,
        })
    }

    fn factors(&self) -> usize {
        self.names.len()
    }

    fn rows(&self) -> usize {
        self.runs.len()
    }

    /// Number and size of the blocks, which have to be in order and equal.
    fn block_sizes(&self) -> Result<(usize, usize), ValueError> {
        let count = self.blocks.iter().copied().max().unwrap_or(1);
        let size = self.rows() / count;
        let expected = |run: usize| run / size.max(1) + 1;
        if !self.rows().is_multiple_of(count)
            || (0..self.rows()).any(|run| self.blocks[run] != expected(run))
        {
            return Err(invalid(
                "the blocks of the design must be in order and have the same size",
            ));
        }
        Ok((count, size))
    }

    /// Levels as 1 and -1, which is how two-level designs are written.
    fn signs(&self) -> Result<Vec<Vec<f64>>, ValueError> {
        self.levels
            .iter()
            .map(|column| {
                column
                    .iter()
                    .map(|level| match real_with_unit(level) {
                        Ok((x, unit)) if unit.is_plain() && x.abs() == 1.0 => Ok(x),
                        _ => Err(invalid(
                            "the design must have two levels for each factor, -1 and 1",
                        )),
                    })
                    .collect()
            })
            .collect()
    }

    fn into_value(self) -> Result<Value, ValueError> {
        let mut titles = vec!["Run", "Block"];
        titles.extend(self.names.iter().map(String::as_str));
        let mut rows = Vec::with_capacity(self.runs.len());
        for (run, label) in self.runs.iter().enumerate() {
            let mut row = vec![label.clone(), number(self.blocks[run] as f64)?];
            row.extend(self.levels.iter().map(|column| column[run].clone()));
            rows.push(row);
        }
        titled(&titles, rows)
    }

    /// A new design with numbered runs.
    fn from_columns(
        names: Vec<String>,
        blocks: Vec<usize>,
        columns: &[Vec<f64>],
    ) -> Result<Self, ValueError> {
        let numbers = |column: &[f64]| column.iter().map(|&x| number(x)).collect();
        Ok(Self {
            names,
            runs: (1..=blocks.len())
                .map(|run| number(run as f64))
                .collect::<Result<_, _>>()?,
            blocks,
            levels: columns
                .iter()
                .map(|column| numbers(column))
                .collect::<Result<_, _>>()?,
        })
    }
}

/// Measured results: one row for each run, one column for each repetition.
#[derive(Debug)]
struct Results {
    rows: usize,
    cols: usize,
    /// `None` where a value is missing.
    data: Vec<Option<f64>>,
    unit: Unit,
}

impl Results {
    fn new(value: &Value, rows: usize) -> Result<Self, ValueError> {
        let (found, cols, cells) = elements(value)?;
        if found != rows {
            return Err(invalid(format!(
                "there must be a row of results for each of the {rows} runs"
            )));
        }
        let mut unit: Option<Unit> = None;
        let mut data = Vec::with_capacity(cells.len());
        for cell in &cells {
            if matches!(cell, Value::Undefined) {
                data.push(None);
                continue;
            }
            let (x, found) = real_with_unit(cell)?;
            if !unit.get_or_insert_with(|| found.clone()).same_kind(&found) {
                return Err(ValueError::DimensionMismatch);
            }
            data.push(Some(x));
        }
        let results = Self {
            rows,
            cols,
            data,
            unit: unit.unwrap_or_else(Unit::plain),
        };
        if (0..rows).any(|run| results.of_run(run).next().is_none()) {
            return Err(invalid("every run needs at least one result"));
        }
        Ok(results)
    }

    fn of_run(&self, run: usize) -> impl Iterator<Item = f64> + '_ {
        self.data[run * self.cols..(run + 1) * self.cols]
            .iter()
            .filter_map(|x| *x)
    }

    fn averages(&self) -> Vec<f64> {
        (0..self.rows)
            .map(|run| {
                let count = self.of_run(run).count();
                self.of_run(run).sum::<f64>() / count as f64
            })
            .collect()
    }

    /// Average of all results, whichever run they belong to.
    fn average(&self) -> f64 {
        let count = self.data.iter().flatten().count();
        self.data.iter().flatten().sum::<f64>() / count as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations_are_in_alphabetical_order() {
        let mut found = Vec::new();
        for_each_combination(4, 2, |chosen| {
            found.push(chosen.iter().map(|&i| letter(i)).collect::<String>());
            Ok(())
        })
        .unwrap();
        assert_eq!(found, ["AB", "AC", "AD", "BC", "BD", "CD"]);
    }

    #[test]
    fn letters_go_on_after_z() {
        assert_eq!(letter(25), "Z");
        assert_eq!(letter(26), "A1");
        assert_eq!(letter(46), "U1");
    }
}
