//! Which factors and interactions matter: averages, effects and analysis of
//! variance.

use super::super::prob;
use super::*;

/// The different levels of a factor, and which one each run has.
pub(super) struct Factor {
    pub(super) levels: Vec<Value>,
    pub(super) of_run: Vec<usize>,
}

impl Factor {
    /// Numbers go up, names stay in the order of the runs.
    pub(super) fn new(design: &Design, factor: usize) -> Result<Self, ValueError> {
        let column = &design.levels[factor];
        let numbers: Option<Vec<f64>> = column
            .iter()
            .map(|level| real_with_unit(level).ok().map(|(x, _)| x))
            .collect();
        let Some(numbers) = numbers else {
            let mut levels: Vec<Value> = Vec::new();
            let mut of_run = Vec::with_capacity(column.len());
            for level in column {
                let place = levels.iter().position(|other| other == level);
                of_run.push(place.unwrap_or(levels.len()));
                if place.is_none() {
                    levels.push(level.clone());
                }
            }
            return Ok(Self { levels, of_run });
        };
        let mut order: Vec<usize> = (0..column.len()).collect();
        order.sort_by(|&a, &b| numbers[a].total_cmp(&numbers[b]));
        let mut levels: Vec<Value> = Vec::new();
        let mut of_run = vec![0; column.len()];
        let mut last = f64::NAN;
        for run in order {
            if levels.is_empty() || numbers[run] != last {
                last = numbers[run];
                levels.push(column[run].clone());
            }
            of_run[run] = levels.len() - 1;
        }
        Ok(Self { levels, of_run })
    }
}

/// A design with its results.
struct Experiment {
    design: Design,
    factors: Vec<Factor>,
    /// Number of blocks.
    blocks: usize,
    results: Results,
    averages: Vec<f64>,
    average: f64,
}

/// `A` from `A=BC`.
fn stem(name: &str) -> &str {
    name.split('=').next().unwrap_or(name)
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, count) = values.fold((0.0, 0_usize), |(sum, count), x| (sum + x, count + 1));
    (count > 0).then_some(sum / count as f64)
}

impl Experiment {
    fn new(design: &Value, results: &Value) -> Result<Self, ValueError> {
        let design = Design::new(design)?;
        let results = Results::new(results, design.rows())?;
        let (blocks, _) = design.block_sizes()?;
        let averages = results.averages();
        Ok(Self {
            factors: (0..design.factors())
                .map(|factor| Factor::new(&design, factor))
                .collect::<Result<_, _>>()?,
            design,
            blocks,
            results,
            average: mean(averages.iter().copied()).unwrap_or(f64::NAN),
            averages,
        })
    }

    fn runs(&self) -> usize {
        self.averages.len()
    }

    /// Name of an effect in a table: `D=ABC`, `AB`, or `Temp.Time` if the
    /// factors have names of their own.
    fn title(&self, effect: &Effect) -> String {
        if let [factor] = effect.factors[..] {
            return self.design.names[factor].clone();
        }
        let names = effect
            .factors
            .iter()
            .map(|&f| (f, stem(&self.design.names[f])));
        if names.clone().all(|(factor, name)| name == letter(factor)) {
            effect.name.clone()
        } else {
            names.map(|(_, name)| name).collect::<Vec<_>>().join(".")
        }
    }

    /// Which combination of levels of `factors` each run has, with the first
    /// one changing slowest, and how many there are.
    fn cells(&self, factors: &[usize]) -> Result<(Vec<usize>, usize), ValueError> {
        let mut cells = vec![0; self.runs()];
        let mut count = 1_usize;
        for &factor in factors {
            let factor = &self.factors[factor];
            count = count
                .checked_mul(factor.levels.len())
                .filter(|&count| count <= MAX_CELLS)
                .ok_or_else(|| invalid("there are too many combinations of levels"))?;
            for (cell, level) in cells.iter_mut().zip(&factor.of_run) {
                *cell = *cell * factor.levels.len() + level;
            }
        }
        Ok((cells, count))
    }

    /// Product of the levels as -1 and 1, if all the factors have two.
    fn signs(&self, factors: &[usize]) -> Option<Vec<f64>> {
        let two = |&factor: &usize| self.factors[factor].levels.len() == 2;
        factors.iter().all(two).then(|| {
            (0..self.runs())
                .map(|run| {
                    let sign =
                        |&factor: &usize| 2.0 * self.factors[factor].of_run[run] as f64 - 1.0;
                    factors.iter().map(sign).product()
                })
                .collect()
        })
    }

    /// Averages of the runs for each combination of levels.
    fn cell_averages(&self, factors: &[usize]) -> Result<Vec<Option<f64>>, ValueError> {
        let (cells, count) = self.cells(factors)?;
        let mut sums = vec![(0.0, 0_usize); count];
        for (&cell, x) in cells.iter().zip(&self.averages) {
            sums[cell].0 += x;
            sums[cell].1 += 1;
        }
        let average = |&(sum, count): &(f64, usize)| (count > 0).then_some(sum / count as f64);
        Ok(sums.iter().map(average).collect())
    }

    /// What an effect adds to the average of each run.
    ///
    /// For three and more factors, Mathcad leaves the interactions of fewer
    /// of them in the result. They are taken out here.
    fn effect(&self, effect: &Effect) -> Result<Vec<f64>, ValueError> {
        let factors = &effect.factors;
        let all = self.cell_averages(factors)?;
        if all.contains(&None) {
            // Some combinations are missing, as in fractional designs.
            let signs = self.signs(factors).filter(|signs| {
                let sum: f64 = signs.iter().sum();
                sum == 0.0
            });
            let signs = signs.ok_or_else(|| {
                invalid(format!(
                    "this design can't tell the effect {} from others",
                    self.title(effect)
                ))
            })?;
            let products = signs.iter().zip(&self.averages).map(|(sign, x)| sign * x);
            let half = mean(products).unwrap_or(0.0);
            return Ok(signs.iter().map(|sign| sign * half).collect());
        }
        if factors.len() > 16 {
            return Err(invalid("there are too many factors in one effect"));
        }
        let mut total = vec![0.0; self.runs()];
        for subset in 0_usize..1 << factors.len() {
            let chosen: Vec<usize> = (0..factors.len())
                .filter(|place| subset & (1 << place) != 0)
                .map(|place| factors[place])
                .collect();
            let sign = if (factors.len() - chosen.len()).is_multiple_of(2) {
                1.0
            } else {
                -1.0
            };
            if chosen.is_empty() {
                total.iter_mut().for_each(|x| *x += sign * self.average);
                continue;
            }
            let averages = self.cell_averages(&chosen)?;
            for (x, cell) in total.iter_mut().zip(self.cells(&chosen)?.0) {
                *x += sign * averages[cell].unwrap_or(0.0);
            }
        }
        Ok(total)
    }

    fn block_averages(&self) -> Vec<f64> {
        let size = self.runs() / self.blocks;
        self.averages
            .chunks(size)
            .map(|runs| runs.iter().sum::<f64>() / size as f64)
            .collect()
    }
}

fn arguments<'a>(
    name: &'static str,
    args: &'a [Value],
) -> Result<(Experiment, Option<&'a Value>), ValueError> {
    match args {
        [design, results] => Ok((Experiment::new(design, results)?, None)),
        [design, results, effects] => Ok((Experiment::new(design, results)?, Some(effects))),
        _ => Err(wrong_arity(name, "2 or 3", args.len())),
    }
}

/// Average of the results at the low and at the high level.
pub(super) fn quickscreen(args: &[Value]) -> Result<Value, ValueError> {
    let (experiment, wanted) = arguments("quickscreen", args)?;
    let columns = experiment.design.signs()?;
    if experiment.blocks > 2 {
        return Err(invalid("the design may have at most two blocks"));
    }
    let unit = &experiment.results.unit;
    let row = |name: &str, signs: &[f64]| {
        let side = |sign: f64| {
            let runs = signs.iter().zip(&experiment.averages);
            mean(runs.filter(|(s, _)| **s == sign).map(|(_, x)| *x)).ok_or_else(|| {
                invalid(format!(
                    "this design can't tell the effect {name} from the average"
                ))
            })
        };
        let (low, high) = (side(-1.0)?, side(1.0)?);
        Ok(vec![
            text(name),
            unit.of(low)?,
            unit.of(high)?,
            unit.of(high - low)?,
        ])
    };
    let mut rows = Vec::new();
    let named = matches!(wanted, Some(Value::String(_)));
    let wanted = Wanted::new(wanted, columns.len())?;
    for effect in &wanted.effects {
        let signs: Vec<f64> = (0..experiment.runs())
            .map(|run| effect.factors.iter().map(|&f| columns[f][run]).product())
            .collect();
        let title = if named {
            effect.name.clone()
        } else {
            experiment.title(effect)
        };
        rows.push(row(&title, &signs)?);
    }
    if wanted.blocks == Some(true) && experiment.blocks < 2 {
        return Err(invalid("the design has no blocks"));
    }
    if experiment.blocks == 2 && wanted.blocks != Some(false) {
        let blocks = experiment.design.blocks.iter();
        let signs: Vec<f64> = blocks.map(|&block| 2.0 * block as f64 - 3.0).collect();
        rows.push(row("Blocks", &signs)?);
    }
    titled(&["Factor", "(-) Avg", "(+) Avg", "(+) - (-)"], rows)
}

/// How far each level moves the result away from the average.
pub(super) fn effects(args: &[Value]) -> Result<Value, ValueError> {
    let (experiment, argument) = arguments("effects", args)?;
    let wanted = Wanted::new(argument, experiment.factors.len())?;
    let unit = &experiment.results.unit;
    let mut tables = Vec::new();
    if wanted.blocks == Some(true) {
        let rows = experiment.block_averages().into_iter().enumerate();
        let rows = rows
            .map(|(block, x)| {
                Ok(vec![
                    number((block + 1) as f64)?,
                    unit.of(x - experiment.average)?,
                ])
            })
            .collect::<Result<_, ValueError>>()?;
        tables.push(("Blocks".to_owned(), titled(&["Block", "Effect"], rows)?));
    }
    for effect in &wanted.effects {
        let values = experiment.effect(effect)?;
        let names: Vec<&str> = effect
            .factors
            .iter()
            .map(|&factor| experiment.design.names[factor].as_str())
            .collect();
        let short = names.iter().map(|name| stem(name)).collect::<Vec<_>>();
        let (short, names) = match names[..] {
            [name] => (short[0].to_owned(), (vec![name], name.to_owned())),
            _ => (short.join("."), (short.clone(), short.join("."))),
        };
        let (names, whole) = names;
        let mut titles: Vec<String> = names
            .iter()
            .map(|name| format!("Level of {name}"))
            .collect();
        titles.push(format!("Effect of {whole}"));
        let (cells, _) = experiment.cells(&effect.factors)?;
        // The first run of each combination that there is, in their order.
        let mut runs: Vec<usize> = (0..cells.len()).collect();
        runs.sort_by_key(|&run| cells[run]);
        runs.dedup_by_key(|run| cells[*run]);
        let rows = runs
            .into_iter()
            .map(|run| {
                let levels = effect.factors.iter().map(|&factor| {
                    let factor = &experiment.factors[factor];
                    factor.levels[factor.of_run[run]].clone()
                });
                let mut row: Vec<Value> = levels.collect();
                row.push(unit.of(values[run])?);
                Ok(row)
            })
            .collect::<Result<_, ValueError>>()?;
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        tables.push((short, titled(&titles, rows)?));
    }
    if tables.len() == 1 && matches!(argument, Some(Value::String(_))) {
        return Ok(tables.remove(0).1);
    }
    let rows = tables
        .into_iter()
        .map(|(name, table)| vec![text(&name), table]);
    titled(&["Factor", "Effects"], rows.collect())
}

/// Part of the variance that has a cause.
struct Source {
    name: String,
    sum: f64,
    freedom: usize,
    /// Direction of the effect in each run, for two levels.
    signs: Option<Vec<f64>>,
    /// None for the blocks.
    factors: Vec<usize>,
}

/// How two sources of variance go together in a design.
enum Relation {
    Independent,
    /// The first one is a part of the second one.
    Same,
    Mixed,
}

fn relation(experiment: &Experiment, a: &Source, b: &Source) -> Result<Relation, ValueError> {
    if let Some(signs) = &a.signs {
        // For two levels, look at the sums of the signs.
        let sums: Vec<f64> = if b.factors.is_empty() {
            let blocks = signs.chunks(experiment.runs() / experiment.blocks);
            let sums = blocks.map(|block| block.iter().sum::<f64>() * experiment.blocks as f64);
            sums.collect()
        } else if let Some(others) = &b.signs {
            vec![signs.iter().zip(others).map(|(x, y)| x * y).sum()]
        } else {
            Vec::new()
        };
        if !sums.is_empty() {
            return Ok(if sums.iter().all(|sum| *sum == 0.0) {
                Relation::Independent
            } else if sums.iter().all(|sum| sum.abs() == signs.len() as f64) {
                Relation::Same
            } else {
                Relation::Mixed
            });
        }
    }
    // Otherwise every combination of levels has to be there equally often.
    let mut factors = a.factors.clone();
    factors.extend(
        b.factors
            .iter()
            .filter(|factor| !a.factors.contains(factor)),
    );
    let (mut cells, mut count) = experiment.cells(&factors)?;
    if b.factors.is_empty() {
        let blocks = &experiment.design.blocks;
        cells.iter_mut().zip(blocks).for_each(|(cell, block)| {
            *cell = *cell * experiment.blocks + block - 1;
        });
        count *= experiment.blocks;
    }
    let mut counts = vec![0_usize; count];
    cells.iter().for_each(|&cell| counts[cell] += 1);
    Ok(if counts.iter().all(|&n| n == counts[0]) {
        Relation::Independent
    } else {
        Relation::Mixed
    })
}

/// Analysis of variance.
///
/// Mathcad calculates the sum of squares of the blocks as if there was one
/// result for each run, and takes effects that a design can't tell apart out
/// of the error more than once. Both are right here, so `Error` and what
/// follows from it differ in these cases.
pub(super) fn anova(args: &[Value]) -> Result<Value, ValueError> {
    let (experiment, wanted) = arguments("anova", args)?;
    let results = &experiment.results;
    if results.data.contains(&None) {
        return Err(invalid("no result may be missing"));
    }
    if results.cols < 2 {
        return Err(invalid("every run needs at least two results"));
    }
    let repeats = results.cols as f64;
    let named = matches!(wanted, Some(Value::String(_)));
    let wanted = Wanted::new(wanted, experiment.factors.len())?;
    let mut sources = Vec::with_capacity(wanted.effects.len() + 1);
    for effect in &wanted.effects {
        let levels = |&factor: &usize| experiment.factors[factor].levels.len() - 1;
        sources.push(Source {
            name: if named {
                effect.name.clone()
            } else {
                experiment.title(effect)
            },
            sum: repeats
                * experiment
                    .effect(effect)?
                    .iter()
                    .map(|x| x * x)
                    .sum::<f64>(),
            freedom: effect.factors.iter().map(levels).product(),
            signs: experiment.signs(&effect.factors),
            factors: effect.factors.clone(),
        });
    }
    if experiment.blocks > 1 {
        let size = (experiment.runs() / experiment.blocks) as f64;
        let averages = experiment.block_averages();
        let squares = averages.iter().map(|x| (x - experiment.average).powi(2));
        sources.push(Source {
            name: "Blocks".into(),
            sum: repeats * size * squares.sum::<f64>(),
            freedom: experiment.blocks - 1,
            signs: None,
            factors: Vec::new(),
        });
    }
    // Each source counts once. Effects that are the same within every block are
    // a part of the blocks, which come first.
    let mut order: Vec<&Source> = sources.iter().collect();
    order.rotate_right(usize::from(experiment.blocks > 1));
    let mut counted: Vec<&Source> = Vec::with_capacity(order.len());
    for (place, source) in order.iter().enumerate() {
        let mut same = false;
        for other in &order[..place] {
            match relation(&experiment, source, other)? {
                Relation::Independent => {}
                Relation::Same => same = true,
                Relation::Mixed => {
                    return Err(invalid(format!(
                        "this design can't separate {} from {}",
                        source.name, other.name
                    )));
                }
            }
        }
        if !same {
            counted.push(source);
        }
    }
    let count = results.data.len();
    let average = results.average();
    let squares = results.data.iter().flatten().map(|x| (x - average).powi(2));
    let total: f64 = squares.sum();
    let (mut rest, mut freedom) = (total, (count - 1) as isize);
    for source in counted {
        rest -= source.sum;
        freedom -= source.freedom as isize;
    }
    if freedom <= 0 {
        return Err(invalid("there are too few results for so many effects"));
    }
    // What is left of rounding is no error.
    let rest = if rest < 1e-13 * total { 0.0 } else { rest };
    let freedom = freedom as f64;
    let error = rest / freedom;
    let square = results.unit.times(&results.unit)?;
    let nothing = || Value::Undefined;
    let mut rows = Vec::with_capacity(sources.len() + 2);
    for source in &sources {
        let degrees = source.freedom as f64;
        if source.freedom == 0 {
            return Err(invalid(format!("the factor {} has one level", source.name)));
        }
        let variance = source.sum / degrees;
        let mut row = vec![
            text(&source.name),
            square.of(source.sum)?,
            number(degrees)?,
            square.of(variance)?,
        ];
        row.extend(f_test(variance, degrees, error, freedom)?);
        rows.push(row);
    }
    rows.push(vec![
        text("Error"),
        square.of(rest)?,
        number(freedom)?,
        square.of(error)?,
        nothing(),
        nothing(),
    ]);
    rows.push(vec![
        text("Total"),
        square.of(total)?,
        number((count - 1) as f64)?,
        nothing(),
        nothing(),
        nothing(),
    ]);
    titled(&["Source", "SSE", "DF", "MSE", "F", "P"], rows)
}

/// Ratio of two variances and the probability of a larger one by chance.
/// Both are missing without a variance to compare with.
pub(super) fn f_test(
    variance: f64,
    freedom: f64,
    error: f64,
    error_freedom: f64,
) -> Result<[Value; 2], ValueError> {
    let ratio = variance / error;
    if !ratio.is_finite() {
        return Ok([Value::Undefined, Value::Undefined]);
    }
    let probability = prob::f_upper_tail(ratio, freedom, error_freedom)?;
    Ok([number(ratio)?, number(probability)?])
}
