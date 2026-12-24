//! Rules for number fields: what may be typed, how values are shown and what
//! one click on the stepper does.

/// How the stepper of a number field changes its value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NumberStep {
    /// To the next or previous whole number.
    One,
    /// To the next or previous power of ten.
    Decade,
    /// By a fixed amount; any number in range is accepted.
    By(f64),
}

/// Accepted values of a number field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberRule {
    /// Smallest accepted value.
    pub min: f64,
    /// Largest accepted value.
    pub max: f64,
    /// Stepper behaviour; [`NumberStep::One`] also requires whole numbers.
    pub step: NumberStep,
}

/// Smallest power of ten the stepper offers.
const SMALLEST_DECADE: i32 = -15;

impl NumberRule {
    /// Rule for whole numbers from `min` to `max`.
    pub const fn whole(min: f64, max: f64) -> Self {
        Self {
            min,
            max,
            step: NumberStep::One,
        }
    }

    /// Rule for a tolerance from 0 to 1.
    pub const fn tolerance() -> Self {
        Self {
            min: 0.0,
            max: 1.0,
            step: NumberStep::Decade,
        }
    }

    /// Rule for any number from `min` to `max` with steps of `step`.
    pub const fn length(min: f64, max: f64, step: f64) -> Self {
        Self {
            min,
            max,
            step: NumberStep::By(step),
        }
    }

    /// Read typed text, or explain in one sentence what is accepted.
    pub fn read(&self, text: &str) -> Result<f64, String> {
        parse_number(text)
            .filter(|value| (self.min..=self.max).contains(value))
            .filter(|value| self.step != NumberStep::One || value.fract() == 0.0)
            .ok_or_else(|| self.expectation())
    }

    fn expectation(&self) -> String {
        let (kind, example) = match self.step {
            NumberStep::One => ("whole number", ""),
            NumberStep::Decade => ("number", ", for example 1e-5"),
            NumberStep::By(_) => ("number", ""),
        };
        format!(
            "Enter a {kind} from {} to {}{example}",
            format_number(self.min),
            format_number(self.max)
        )
    }

    /// The value one step above or below `value`.
    pub fn stepped(&self, value: f64, up: bool) -> f64 {
        let next = match self.step {
            NumberStep::One => value + if up { 1.0 } else { -1.0 },
            NumberStep::Decade => step_decade(value, up),
            NumberStep::By(step) => {
                // To the next multiple, without binary rounding noise.
                let steps = value / step;
                let steps = if up {
                    (steps + 1.0e-6).floor() + 1.0
                } else {
                    (steps - 1.0e-6).ceil() - 1.0
                };
                (steps * step * 1.0e6).round() / 1.0e6
            }
        };
        next.clamp(self.min, self.max)
    }
}

/// The nearest power of ten above or below `value`.
fn step_decade(value: f64, up: bool) -> f64 {
    let exponent = (SMALLEST_DECADE..=308)
        .find(|exponent| {
            let decade = power_of_ten(*exponent);
            if up { decade > value } else { decade >= value }
        })
        .unwrap_or(308);
    if up {
        power_of_ten(exponent)
    } else if exponent == SMALLEST_DECADE {
        0.0
    } else {
        power_of_ten(exponent - 1)
    }
}

/// Exactly the value written as `1e<exponent>`, unlike repeated division.
fn power_of_ten(exponent: i32) -> f64 {
    format!("1e{exponent}").parse().unwrap_or(f64::INFINITY)
}

/// Parse a finite number. Accepts `0.001`, `0,001`, `1e-3` and `10^-3`.
pub fn parse_number(text: &str) -> Option<f64> {
    let mut text: String = text
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .map(|ch| if ch == '−' { '-' } else { ch })
        .collect();
    if text.matches(',').count() == 1 && !text.contains('.') {
        text = text.replace(',', ".");
    }
    if let Some(exponent) = text.strip_prefix("10^") {
        text = format!("1e{exponent}");
    }
    text.parse().ok().filter(|value: &f64| value.is_finite())
}

/// Shortest text that reads back as exactly `value`; very small and very large
/// values use scientific notation.
pub fn format_number(value: f64) -> String {
    let magnitude = value.abs();
    if value == 0.0 {
        "0".to_owned()
    } else if (1.0e-3..1.0e16).contains(&magnitude) {
        value.to_string()
    } else {
        format!("{value:e}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_usual_spellings_exactly() {
        for text in ["1e-5", "1E-5", " 0.00001 ", "0,00001", "10^-5", "1e−5"] {
            assert_eq!(parse_number(text), Some(1e-5), "{text}");
        }
        for text in ["", "abc", "NaN", "inf", "1e999", "1,2,3", "1e-"] {
            assert_eq!(parse_number(text), None, "{text}");
        }
    }

    #[test]
    fn formatted_values_read_back_exactly() {
        for value in [0.0, 1.0, 0.001, 1e-5, 2.5e-7, 0.123_456_789, -12.0, 1e20] {
            assert_eq!(parse_number(&format_number(value)), Some(value));
        }
        assert_eq!(format_number(0.001), "0.001");
        assert_eq!(format_number(1e-5), "1e-5");
    }

    #[test]
    fn rejects_values_outside_the_rule_with_a_reason() {
        let tolerance = NumberRule::tolerance();
        assert_eq!(tolerance.read("1e-5"), Ok(1e-5));
        assert_eq!(
            tolerance.read("2"),
            Err("Enter a number from 0 to 1, for example 1e-5".to_owned())
        );
        let origin = NumberRule::whole(-10.0, 10.0);
        assert_eq!(origin.read("-3"), Ok(-3.0));
        assert!(origin.read("1.5").is_err());
        assert!(origin.read("11").is_err());
    }

    #[test]
    fn tolerances_step_by_powers_of_ten() {
        let rule = NumberRule::tolerance();
        assert_eq!(rule.stepped(1e-3, true), 1e-2);
        assert_eq!(rule.stepped(1e-3, false), 1e-4);
        assert_eq!(rule.stepped(5e-4, true), 1e-3);
        assert_eq!(rule.stepped(5e-4, false), 1e-4);
        assert_eq!(rule.stepped(1.0, true), 1.0);
        assert_eq!(rule.stepped(0.0, true), 1e-15);
        assert_eq!(rule.stepped(1e-15, false), 0.0);
        assert_eq!(rule.stepped(0.0, false), 0.0);
    }

    #[test]
    fn whole_numbers_step_by_one_within_limits() {
        let rule = NumberRule::whole(0.0, 2.0);
        assert_eq!(rule.stepped(1.0, true), 2.0);
        assert_eq!(rule.stepped(2.0, true), 2.0);
        assert_eq!(rule.stepped(0.0, false), 0.0);
    }
}
