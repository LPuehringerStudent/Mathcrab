//! Monte Carlo simulation and the distributions to choose from.

use super::super::prob;
use super::*;

/// How often to try again when samples are outside of their limits.
const MAX_TRIES: usize = 100_000;

/// A variable that varies around its nominal value.
struct Variable {
    label: Value,
    nominal: f64,
    deviation: f64,
    unit: Unit,
    low: f64,
    high: f64,
    /// Function that returns samples; the normal distribution without one.
    distribution: Option<Value>,
}

impl Variable {
    fn new(row: &[Value]) -> Result<Self, ValueError> {
        let (nominal, unit) = real_with_unit(&row[1])?;
        let (deviation, found) = real_with_unit(&row[2])?;
        if !found.same_kind(&unit) {
            return Err(ValueError::DimensionMismatch);
        }
        if deviation < 0.0 {
            return Err(invalid("a standard deviation must not be negative"));
        }
        Ok(Self {
            label: row[0].clone(),
            nominal,
            deviation,
            unit,
            low: f64::NEG_INFINITY,
            high: f64::INFINITY,
            distribution: None,
        })
    }

    fn limit(&mut self, limits: &[Value]) -> Result<(), ValueError> {
        for (place, limit) in limits.iter().enumerate() {
            if matches!(limit, Value::Undefined) {
                continue;
            }
            let (x, found) = real_with_unit(limit)?;
            if !found.same_kind(&self.unit) {
                return Err(ValueError::DimensionMismatch);
            }
            if place == 0 {
                self.low = x;
            } else {
                self.high = x;
            }
        }
        if self.low >= self.nominal || self.high <= self.nominal {
            return Err(invalid("the nominal values must be between their limits"));
        }
        Ok(())
    }

    fn sample(&self, rng: &AtomicU64, call: FunctionCall<'_>) -> Result<f64, ValueError> {
        for _ in 0..MAX_TRIES {
            let deviate = match &self.distribution {
                None => prob::standard_normal(rng),
                Some(function) => {
                    let sample = single(call(function, vec![number(1.0)?])?);
                    super::super::util::real_number(&sample)?
                }
            };
            let x = self.nominal + self.deviation * deviate;
            if (self.low..=self.high).contains(&x) {
                return Ok(x);
            }
        }
        Err(invalid("hardly any sample is between the limits"))
    }
}

/// The element of an array with one, or the value itself.
pub(super) fn single(value: Value) -> Value {
    match value {
        Value::Vector(mut items) if items.len() == 1 => items.remove(0),
        Value::Matrix(mut matrix) if matrix.data.len() == 1 => matrix.data.remove(0),
        other => other,
    }
}

/// Values of a function for samples of its variables.
pub(super) fn monte_carlo(
    args: &[Value],
    rng: &AtomicU64,
    call: FunctionCall<'_>,
) -> Result<Value, ValueError> {
    let [function, count, variables, options @ ..] = args else {
        return Err(wrong_arity("montecarlo", "3 to 5", args.len()));
    };
    if options.len() > 2 {
        return Err(wrong_arity("montecarlo", "3 to 5", args.len()));
    }
    let Value::Function(definition) = function else {
        return Err(ValueError::TypeMismatch {
            expected: "a function",
            found: function.kind(),
        });
    };
    let count = positive_integer(count, "the number of samples")?;
    let (rows, cols, cells) = elements(variables)?;
    if cols != 3 {
        return Err(invalid(
            "each variable needs a name, a nominal value and a standard deviation",
        ));
    }
    if definition.params.len() != rows {
        return Err(invalid(format!("the function must take {rows} arguments")));
    }
    if count.saturating_mul(rows + 1) > MAX_CELLS {
        return Err(invalid("there are too many samples"));
    }
    let mut variables: Vec<Variable> = cells
        .chunks(3)
        .map(Variable::new)
        .collect::<Result<_, _>>()?;
    let mut kinds = Vec::new();
    for option in options {
        let (found, cols, cells) = match option {
            Value::Function(_) => (1, 1, vec![option.clone()]),
            _ => elements(option)?,
        };
        if found != rows || !(1..=2).contains(&cols) || kinds.contains(&cols) {
            return Err(invalid(
                "optional arguments are a matrix with the limits and a vector with the distributions",
            ));
        }
        kinds.push(cols);
        for (variable, row) in variables.iter_mut().zip(cells.chunks(cols)) {
            match row {
                [Value::Undefined] => {}
                [Value::Function(function)] if function.params.len() == 1 => {
                    variable.distribution = Some(row[0].clone());
                }
                [_] => {
                    return Err(invalid(
                        "a distribution must be a function of the number of samples",
                    ));
                }
                _ => variable.limit(row)?,
            }
        }
    }
    let mut table: Vec<Value> = variables.iter().map(|v| v.label.clone()).collect();
    table.push(text("Output"));
    for _ in 0..count {
        let sample = variables
            .iter()
            .map(|variable| variable.unit.of(variable.sample(rng, call)?))
            .collect::<Result<Vec<Value>, ValueError>>()?;
        table.extend_from_slice(&sample);
        let output = single(call(function, sample)?);
        real_with_unit(&output)?;
        table.push(output);
    }
    Value::matrix(count + 1, rows + 1, table)
}

fn samples(
    name: &str,
    args: &[Value],
    mut sample: impl FnMut() -> f64,
) -> Result<Value, ValueError> {
    let count = positive_integer(one_arg(name, args)?, "the number of samples")?;
    if count > MAX_CELLS {
        return Err(invalid("there are too many samples"));
    }
    Value::vector(
        (0..count)
            .map(|_| number(sample()))
            .collect::<Result<_, _>>()?,
    )
}

pub(super) fn normal(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    samples("Normal", args, || prob::standard_normal(rng))
}

pub(super) fn log_normal(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    samples("LogNormal", args, || prob::standard_normal(rng).exp())
}

/// From -6 to 6, which is six standard deviations to each side.
pub(super) fn uniform(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    samples("Uniform", args, || 12.0 * prob::uniform(rng) - 6.0)
}

pub(super) fn weibull(args: &[Value], rng: &AtomicU64) -> Result<Value, ValueError> {
    samples("Weibull", args, || -prob::uniform(rng).max(1e-300).ln())
}
