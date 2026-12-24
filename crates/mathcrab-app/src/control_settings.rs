//! Settings of an input control while they are being edited, as typed.
//!
//! Typed text only reaches the worksheet once all of it makes sense.
//! Otherwise [`ControlDraft::apply`] names the field to correct and says what
//! is wrong with it.

use mathcrab_core::{is_reserved_name, is_valid_identifier};
use mathcrab_document::{
    ComboRow, ControlKind, ControlRegion, RadioOption, SliderOrientation,
    validate_control_unit_symbol,
};

pub use crate::number_entry::format_number as format_value;
use crate::number_entry::format_number;
use crate::number_entry::parse_number;

/// One text field of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DraftField {
    /// Name of the variable.
    Name,
    /// Text beside the control.
    Label,
    /// Unit of the value.
    Unit,
    /// Smallest value of a slider.
    Min,
    /// Largest value of a slider.
    Max,
    /// Distance between two values of a slider.
    Step,
    /// Value of a checked box.
    On,
    /// Value of a box that is not checked.
    Off,
    /// Text of a choice.
    ChoiceLabel(usize),
    /// Value of a choice.
    ChoiceValue(usize),
    /// Unit of a choice.
    ChoiceUnit(usize),
}

/// One choice of a drop-down or a radio group, as typed.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceDraft {
    /// Text of the choice.
    pub label: String,
    /// Its value.
    pub value: String,
    /// Unit of the value, or empty.
    pub unit: String,
    /// This is the chosen one.
    pub selected: bool,
}

/// The settings that only one kind of control has.
#[derive(Debug, Clone, PartialEq)]
pub enum DraftKind {
    /// Slider.
    Slider {
        /// Smallest value.
        min: String,
        /// Largest value.
        max: String,
        /// Distance between two values.
        step: String,
        /// Direction of the track.
        orientation: SliderOrientation,
    },
    /// Check box.
    CheckBox {
        /// Gives numbers instead of true and false.
        as_number: bool,
        /// Number while checked.
        on: String,
        /// Number while not checked.
        off: String,
    },
    /// Input field.
    TextBox {
        /// Gives the text instead of a number.
        as_text: bool,
    },
    /// Drop-down or radio buttons.
    Choices(Vec<ChoiceDraft>),
}

/// Settings of one control, as typed.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlDraft {
    /// Name of the variable, or empty.
    pub name: String,
    /// Text beside the control, or empty.
    pub label: String,
    /// Unit of the value, or empty.
    pub unit: String,
    /// The other settings.
    pub kind: DraftKind,
}

fn number(text: &str, field: DraftField) -> Result<f64, (DraftField, String)> {
    parse_number(text).ok_or_else(|| (field, "Enter a number".to_string()))
}

fn unit(text: &str, field: DraftField) -> Result<Option<String>, (DraftField, String)> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match validate_control_unit_symbol(text) {
        Ok(unit) => Ok(Some(unit)),
        Err(_) => Err((
            field,
            format!("“{text}” is not a unit. Write kN, cm^2 or N/mm^2"),
        )),
    }
}

/// Split `25 kN` into the number and the unit, if one was typed with it.
pub fn read_value(text: &str) -> Result<(f64, Option<String>), String> {
    if let Some(value) = parse_number(text) {
        return Ok((value, None));
    }
    let text = text.trim();
    // The longest number at the start, so that `1e3 m` is not `1` and `e3 m`.
    let split = text
        .char_indices()
        .map(|(at, _)| at)
        .rev()
        .find_map(|at| Some((parse_number(&text[..at])?, &text[at..])));
    split
        .and_then(|(value, unit)| {
            let unit = unit.trim().trim_start_matches(['*', '·']).trim();
            Some((value, Some(validate_control_unit_symbol(unit).ok()?)))
        })
        .ok_or_else(|| "Enter a number, with or without a unit".to_string())
}

impl ControlDraft {
    /// The settings `control` has now.
    pub fn new(control: &ControlRegion) -> Self {
        let text = |unit: &Option<String>| unit.clone().unwrap_or_default();
        let choice = |label: &str, value: f64, unit: &Option<String>, selected: bool| ChoiceDraft {
            label: label.to_string(),
            value: format_number(value),
            unit: text(unit),
            selected,
        };
        let (unit, kind) = match &control.kind {
            ControlKind::Slider {
                min,
                max,
                step,
                orientation,
                unit,
                ..
            } => (
                text(unit),
                DraftKind::Slider {
                    min: format_number(*min),
                    max: format_number(*max),
                    step: format_number(*step),
                    orientation: *orientation,
                },
            ),
            ControlKind::CheckBox {
                as_number,
                on,
                off,
                unit,
                ..
            } => (
                text(unit),
                DraftKind::CheckBox {
                    as_number: *as_number,
                    on: format_number(*on),
                    off: format_number(*off),
                },
            ),
            ControlKind::TextBox { as_text, unit, .. } => {
                (text(unit), DraftKind::TextBox { as_text: *as_text })
            }
            ControlKind::ComboBox { rows, selected } => (
                String::new(),
                DraftKind::Choices(
                    (rows.iter().enumerate())
                        .map(|(at, row)| choice(&row.label, row.value, &row.unit, at == *selected))
                        .collect(),
                ),
            ),
            ControlKind::RadioButton { options, selected } => (
                String::new(),
                DraftKind::Choices(
                    (options.iter().enumerate())
                        .map(|(at, row)| choice(&row.label, row.value, &row.unit, at == *selected))
                        .collect(),
                ),
            ),
        };
        Self {
            name: control.variable.clone(),
            label: control.label.clone(),
            unit,
            kind,
        }
    }

    /// `control` with these settings, or the field to correct and why.
    pub fn apply(&self, control: &ControlRegion) -> Result<ControlRegion, (DraftField, String)> {
        let name = self.name.trim();
        if !name.is_empty() && !is_valid_identifier(name) {
            return Err((
                DraftField::Name,
                "Start with a letter; then letters, digits and _ may follow".to_string(),
            ));
        }
        if !name.is_empty() && is_reserved_name(name) {
            return Err((
                DraftField::Name,
                format!("“{name}” already means something else"),
            ));
        }
        let kind = match (&self.kind, &control.kind) {
            (
                DraftKind::Slider {
                    min,
                    max,
                    step,
                    orientation,
                },
                ControlKind::Slider { value, .. },
            ) => {
                let min = number(min, DraftField::Min)?;
                let max = number(max, DraftField::Max)?;
                if min >= max {
                    let message = "The maximum has to be larger than the minimum";
                    return Err((DraftField::Max, message.to_string()));
                }
                let step = number(step, DraftField::Step)?;
                if step <= 0.0 || step > max - min {
                    let message =
                        format!("Enter a step above 0, up to {}", format_number(max - min));
                    return Err((DraftField::Step, message));
                }
                ControlKind::Slider {
                    min,
                    max,
                    step,
                    orientation: *orientation,
                    value: value.clamp(min, max),
                    unit: unit(&self.unit, DraftField::Unit)?,
                }
            }
            (DraftKind::CheckBox { as_number, on, off }, ControlKind::CheckBox { checked, .. }) => {
                ControlKind::CheckBox {
                    checked: *checked,
                    as_number: *as_number,
                    on: number(on, DraftField::On)?,
                    off: number(off, DraftField::Off)?,
                    unit: unit(&self.unit, DraftField::Unit)?,
                }
            }
            (DraftKind::TextBox { as_text }, ControlKind::TextBox { text, .. }) => {
                ControlKind::TextBox {
                    text: match parse_number(text) {
                        _ if *as_text => text.clone(),
                        Some(value) => format_number(value),
                        None => "0".to_string(),
                    },
                    as_text: *as_text,
                    unit: unit(&self.unit, DraftField::Unit)?,
                }
            }
            (DraftKind::Choices(choices), kind) => {
                let mut rows = Vec::with_capacity(choices.len());
                for (at, choice) in choices.iter().enumerate() {
                    let label = choice.label.trim();
                    if label.is_empty() {
                        let message = "Enter the text of this choice";
                        return Err((DraftField::ChoiceLabel(at), message.to_string()));
                    }
                    let value = number(&choice.value, DraftField::ChoiceValue(at))?;
                    let unit = unit(&choice.unit, DraftField::ChoiceUnit(at))?;
                    rows.push((label.to_string(), value, unit));
                }
                let selected = choices.iter().position(|choice| choice.selected);
                let selected = selected.unwrap_or_default();
                if let ControlKind::RadioButton { .. } = kind {
                    ControlKind::RadioButton {
                        options: (rows.into_iter())
                            .map(|(label, value, unit)| RadioOption { label, value, unit })
                            .collect(),
                        selected,
                    }
                } else {
                    ControlKind::ComboBox {
                        rows: (rows.into_iter())
                            .map(|(label, value, unit)| ComboRow { label, value, unit })
                            .collect(),
                        selected,
                    }
                }
            }
            // The draft always belongs to the control it was made from.
            (_, kind) => kind.clone(),
        };
        Ok(ControlRegion {
            variable: name.to_string(),
            label: self.label.trim().to_string(),
            hide_name: control.hide_name,
            kind,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::new_control;
    use crate::ribbon_model::InputControlTool;

    fn draft(tool: InputControlTool) -> (ControlRegion, ControlDraft) {
        let control = new_control(tool);
        let draft = ControlDraft::new(&control);
        (control, draft)
    }

    #[test]
    fn untouched_settings_change_nothing() {
        for tool in InputControlTool::ALL {
            let (control, draft) = draft(*tool);
            assert_eq!(draft.apply(&control), Ok(control));
        }
    }

    #[test]
    fn a_slider_takes_a_range_and_refuses_an_empty_one() {
        let (control, mut draft) = draft(InputControlTool::Slider);
        draft.name = "F".into();
        draft.unit = "kN".into();
        let range = |min: &str, max: &str, step: &str| DraftKind::Slider {
            min: min.into(),
            max: max.into(),
            step: step.into(),
            orientation: SliderOrientation::Horizontal,
        };
        draft.kind = range("0", "50", "0,5");
        let changed = draft.apply(&control).unwrap();
        assert_eq!(changed.variable, "F");
        assert!(matches!(
            changed.kind,
            ControlKind::Slider { max: 50.0, step: 0.5, ref unit, .. } if unit.as_deref() == Some("kN")
        ));
        for (kind, field) in [
            (range("50", "0", "1"), DraftField::Max),
            (range("5", "5", "1"), DraftField::Max),
            (range("a", "5", "1"), DraftField::Min),
            (range("0", "5", "0"), DraftField::Step),
            (range("0", "5", "6"), DraftField::Step),
        ] {
            draft.kind = kind;
            assert_eq!(draft.apply(&control).unwrap_err().0, field);
        }
    }

    #[test]
    fn the_value_moves_into_a_new_range() {
        let (control, mut draft) = draft(InputControlTool::Slider);
        draft.kind = DraftKind::Slider {
            min: "10".into(),
            max: "20".into(),
            step: "1".into(),
            orientation: SliderOrientation::Vertical,
        };
        let changed = draft.apply(&control).unwrap();
        assert!(matches!(
            changed.kind,
            ControlKind::Slider { value: 10.0, .. }
        ));
    }

    #[test]
    fn names_and_units_are_checked() {
        let (control, mut draft) = draft(InputControlTool::TextBox);
        for name in ["2x", "a b", "a+b", "if"] {
            draft.name = name.into();
            assert_eq!(draft.apply(&control).unwrap_err().0, DraftField::Name);
        }
        draft.name = " F_max ".into();
        assert_eq!(draft.apply(&control).unwrap().variable, "F_max");
        draft.unit = "bogus".into();
        assert_eq!(draft.apply(&control).unwrap_err().0, DraftField::Unit);
    }

    #[test]
    fn the_chosen_row_stays_chosen_when_rows_move() {
        let (control, mut draft) = draft(InputControlTool::RadioButton);
        let DraftKind::Choices(choices) = &mut draft.kind else {
            panic!("choices expected");
        };
        choices.swap(0, 2);
        choices.remove(1);
        let changed = draft.apply(&control).unwrap();
        let ControlKind::RadioButton { options, selected } = changed.kind else {
            panic!("radio buttons expected");
        };
        assert_eq!((options.len(), selected), (2, 1));
        assert_eq!(options[selected].label, "Option 1");
    }

    #[test]
    fn typed_values_may_carry_a_unit() {
        assert_eq!(read_value("2,5"), Ok((2.5, None)));
        assert_eq!(read_value("25 kN"), Ok((25.0, Some("kN".into()))));
        assert_eq!(read_value("1e3·N/mm^2"), Ok((1e3, Some("N/mm^2".into()))));
        assert!(read_value("kN").is_err());
        assert!(read_value("3 apples").is_err());
        assert!(read_value("").is_err());
    }
}
