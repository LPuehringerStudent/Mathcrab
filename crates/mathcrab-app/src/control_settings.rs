//! Settings of an input control while they are being edited, as typed.
//!
//! Typed text only reaches the worksheet once all of it makes sense.
//! Otherwise [`ControlDraft::apply`] names the field to correct and says what
//! is wrong with it.

use crate::struct_editor::raised_digits_as_powers;
use mathcrab_core::{is_reserved_name, is_valid_identifier};
use mathcrab_document::{
    ChoiceColumn, ChoiceRow, ChoiceStyle, ControlKind, ControlRegion, MAX_CONTROL_COLUMNS,
    MAX_CONTROL_LABEL_LEN, MAX_CONTROL_ROWS, SliderOrientation, validate_control_unit_symbol,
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
    /// Value of a choice: its row and its column.
    ChoiceValue(usize, usize),
    /// Heading of a value column.
    ColumnTitle(usize),
    /// Unit of a value column.
    ColumnUnit(usize),
}

/// Value column of a table of choices, as typed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColumnDraft {
    /// Heading, or empty.
    pub title: String,
    /// Unit of all values below it, or empty.
    pub unit: String,
}

/// One choice, as typed.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceDraft {
    /// Text of the choice.
    pub label: String,
    /// One value for each column.
    pub values: Vec<String>,
    /// This is the chosen one.
    pub selected: bool,
}

/// Table of choices, as typed.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceTable {
    /// How the choices are offered.
    pub style: ChoiceStyle,
    /// The value columns.
    pub columns: Vec<ColumnDraft>,
    /// The choices.
    pub rows: Vec<ChoiceDraft>,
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
    /// Drop-down, list box or radio buttons.
    Choices(ChoiceTable),
    /// Push button.
    Button,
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
    match validate_control_unit_symbol(&raised_digits_as_powers(text)) {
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

/// Shorten `text` to what a control can keep.
pub fn clip_label(text: &mut String) {
    if text.len() > MAX_CONTROL_LABEL_LEN {
        let mut end = MAX_CONTROL_LABEL_LEN;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

/// Split a heading such as `A [cm^2]`, `A (cm^2)` or `A in cm^2` into title
/// and unit.
fn split_heading(text: &str) -> ColumnDraft {
    let text = text.trim();
    let bracketed = [('[', ']'), ('(', ')')].into_iter().find_map(|(from, to)| {
        let (title, rest) = text.split_once(from)?;
        Some((title, rest.strip_suffix(to)?))
    });
    let split = bracketed.or_else(|| text.rsplit_once(" in "));
    match split.and_then(|(title, unit)| {
        Some((
            title.trim(),
            validate_control_unit_symbol(unit.trim()).ok()?,
        ))
    }) {
        Some((title, unit)) => ColumnDraft {
            title: title.to_string(),
            unit,
        },
        None => ColumnDraft {
            title: text.to_string(),
            unit: String::new(),
        },
    }
}

/// Cells of a table copied from a spreadsheet, or `None` for ordinary text.
fn read_cells(text: &str) -> Option<Vec<Vec<String>>> {
    let text = text.trim_end_matches(['\r', '\n']);
    if !text.contains(['\t', '\n']) {
        return None;
    }
    let row = |line: &str| {
        let line = line.trim_end_matches('\r');
        line.split('\t')
            .map(|cell| {
                let mut cell = cell.trim().to_string();
                clip_label(&mut cell);
                cell
            })
            .collect()
    };
    Some(text.split('\n').map(row).collect())
}

impl ChoiceTable {
    /// Add a choice below the others.
    pub fn add_row(&mut self) {
        let number = (self.rows.len() + 1).to_string();
        self.rows.push(ChoiceDraft {
            label: format!("Option {number}"),
            values: vec![number; self.columns.len()],
            selected: false,
        });
    }

    /// Add an empty value column after the others.
    pub fn add_column(&mut self) {
        self.columns.push(ColumnDraft::default());
        for row in &mut self.rows {
            row.values.push(String::new());
        }
    }

    /// Remove a value column.
    pub fn remove_column(&mut self, at: usize) {
        self.columns.remove(at);
        for row in &mut self.rows {
            row.values.remove(at);
        }
    }

    /// Paste cells of a spreadsheet, starting at `field`. Rows and columns
    /// are added as needed. A table pasted into the first choice replaces all
    /// choices, and its headings become the headings here.
    ///
    /// Returns `false` for ordinary text, which belongs into the field.
    pub fn paste(&mut self, field: DraftField, text: &str) -> bool {
        let Some(mut cells) = read_cells(text) else {
            return false;
        };
        let width = cells.iter().map(Vec::len).max().unwrap_or_default();
        // Rows of the grid: headings, units, then the choices.
        let (row, column) = match field {
            DraftField::ColumnTitle(column) => (0, column + 1),
            DraftField::ColumnUnit(column) => (1, column + 1),
            DraftField::ChoiceLabel(row) => (row + 2, 0),
            DraftField::ChoiceValue(row, column) => (row + 2, column + 1),
            _ => return false,
        };
        if field == DraftField::ChoiceLabel(0) && width > 1 {
            self.replace(cells, width.min(MAX_CONTROL_COLUMNS + 1) - 1);
            return true;
        }
        cells.truncate((MAX_CONTROL_ROWS + 2).saturating_sub(row));
        let columns = (column + width - 1).min(MAX_CONTROL_COLUMNS);
        while self.columns.len() < columns {
            self.add_column();
        }
        while self.rows.len() + 2 < row + cells.len() {
            self.add_row();
        }
        for (row, cells) in (row..).zip(cells) {
            for (column, cell) in (column..=columns).zip(cells) {
                let place = match (row, column) {
                    (0 | 1, 0) => continue,
                    (0, column) => &mut self.columns[column - 1].title,
                    (1, column) => &mut self.columns[column - 1].unit,
                    (row, 0) => &mut self.rows[row - 2].label,
                    (row, column) => &mut self.rows[row - 2].values[column - 1],
                };
                *place = cell;
            }
        }
        true
    }

    fn replace(&mut self, mut cells: Vec<Vec<String>>, columns: usize) {
        for row in &mut cells {
            row.resize(columns + 1, String::new());
        }
        let has = |row: &[String], wanted: &dyn Fn(&str) -> bool| {
            let mut filled = row[1..].iter().filter(|cell| !cell.is_empty()).peekable();
            filled.peek().is_some() && filled.all(|cell| wanted(cell))
        };
        let is_text = |cell: &str| parse_number(cell).is_none();
        let is_unit = |cell: &str| {
            let cell = cell.trim_matches(['[', ']', '(', ')']);
            is_text(cell) && validate_control_unit_symbol(cell).is_ok()
        };
        if cells.len() > 1 && has(&cells[0], &is_text) {
            let titles = cells.remove(0);
            self.columns = titles[1..].iter().map(|cell| split_heading(cell)).collect();
            if cells.len() > 1 && has(&cells[0], &is_unit) {
                let units = cells.remove(0);
                for (column, unit) in self.columns.iter_mut().zip(&units[1..]) {
                    if !unit.is_empty() {
                        column.unit = unit.trim_matches(['[', ']', '(', ')']).to_string();
                    }
                }
            }
        } else {
            self.columns.resize_with(columns, ColumnDraft::default);
        }
        let chosen = (self.rows.iter().find(|row| row.selected)).map(|row| row.label.clone());
        self.rows = cells
            .into_iter()
            .take(MAX_CONTROL_ROWS)
            .map(|mut row| ChoiceDraft {
                values: row.split_off(1),
                label: row.remove(0),
                selected: false,
            })
            .collect();
        // The same choice stays chosen if the new table still has it.
        let chosen = self
            .rows
            .iter()
            .position(|row| Some(&row.label) == chosen.as_ref());
        self.rows[chosen.unwrap_or_default()].selected = true;
    }

    fn apply(&self) -> Result<ControlKind, (DraftField, String)> {
        let mut columns = Vec::with_capacity(self.columns.len());
        for (at, column) in self.columns.iter().enumerate() {
            columns.push(ChoiceColumn {
                title: column.title.trim().to_string(),
                unit: unit(&column.unit, DraftField::ColumnUnit(at))?,
            });
        }
        let mut rows = Vec::with_capacity(self.rows.len());
        for (at, row) in self.rows.iter().enumerate() {
            let label = row.label.trim();
            if label.is_empty() {
                let message = "Enter the text of this choice";
                return Err((DraftField::ChoiceLabel(at), message.to_string()));
            }
            let mut values = Vec::with_capacity(columns.len());
            for (column, text) in row.values.iter().enumerate() {
                values.push(if columns.len() == 1 && text.trim().is_empty() {
                    None
                } else {
                    Some(number(text, DraftField::ChoiceValue(at, column))?)
                });
            }
            rows.push(ChoiceRow {
                label: label.to_string(),
                values,
            });
        }
        Ok(ControlKind::Choice {
            style: self.style,
            columns,
            rows,
            selected: (self.rows.iter().position(|row| row.selected)).unwrap_or_default(),
        })
    }
}

impl ControlDraft {
    /// The settings `control` has now.
    pub fn new(control: &ControlRegion) -> Self {
        let text = |unit: &Option<String>| unit.clone().unwrap_or_default();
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
            ControlKind::Button { .. } => (String::new(), DraftKind::Button),
            ControlKind::Choice {
                style,
                columns,
                rows,
                selected,
            } => (
                String::new(),
                DraftKind::Choices(ChoiceTable {
                    style: *style,
                    columns: (columns.iter())
                        .map(|column| ColumnDraft {
                            title: column.title.clone(),
                            unit: text(&column.unit),
                        })
                        .collect(),
                    rows: (rows.iter().enumerate())
                        .map(|(at, row)| ChoiceDraft {
                            label: row.label.clone(),
                            values: (row.values.iter())
                                .map(|value| value.map_or_else(String::new, format_number))
                                .collect(),
                            selected: at == *selected,
                        })
                        .collect(),
                }),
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
            (DraftKind::Choices(table), _) => table.apply()?,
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
        choices.rows.swap(0, 2);
        choices.rows.remove(1);
        let changed = draft.apply(&control).unwrap();
        let ControlKind::Choice { rows, selected, .. } = changed.kind else {
            panic!("radio buttons expected");
        };
        assert_eq!((rows.len(), selected), (2, 1));
        assert_eq!(rows[selected].label, "Option 1");
    }

    fn table() -> ChoiceTable {
        match draft(InputControlTool::ComboBox).1.kind {
            DraftKind::Choices(table) => table,
            _ => panic!("choices expected"),
        }
    }

    #[test]
    fn a_pasted_table_replaces_the_choices_and_brings_its_headings() {
        let plain = "IPE 100\t10,3\t171\r\nIPE 160\t20,1\t869\r\n";
        for (heading, titles) in [
            ("", ["", ""]),
            ("Profile\tA [cm^2]\tI (cm^4)\r\n", ["A", "I"]),
            ("Profile\tA in cm^2\tI in cm^4\n", ["A", "I"]),
            ("Profile\tA\tI\n\tcm^2\tcm^4\n", ["A", "I"]),
            ("Profile\tA\tI\n\t[cm^2]\t[cm^4]\n", ["A", "I"]),
        ] {
            let mut table = table();
            assert!(table.paste(DraftField::ChoiceLabel(0), &format!("{heading}{plain}")));
            let Ok(ControlKind::Choice {
                columns,
                rows,
                selected: 0,
                ..
            }) = table.apply()
            else {
                panic!("{heading:?} gives a table");
            };
            assert_eq!([&*columns[0].title, &*columns[1].title], titles);
            let units = [&columns[0].unit, &columns[1].unit].map(|unit| unit.as_deref());
            let expected =
                [Some("cm^2"), Some("cm^4")].map(|unit| unit.filter(|_| !heading.is_empty()));
            assert_eq!(units, expected, "{heading:?}");
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[1].label, "IPE 160");
            assert_eq!(rows[1].values, [Some(20.1), Some(869.0)]);
        }
    }

    #[test]
    fn a_pasted_table_keeps_the_chosen_row_if_it_is_still_there() {
        let mut table = table();
        assert!(table.paste(DraftField::ChoiceLabel(0), "Other\t5\nOption 1\t7"));
        assert!(table.rows[1].selected && !table.rows[0].selected);
    }

    #[test]
    fn pasted_cells_start_at_the_field_and_add_what_is_missing() {
        let mut table = table();
        assert!(!table.paste(DraftField::ChoiceLabel(0), "just text"));
        assert!(!table.paste(DraftField::Name, "a\tb"));
        assert!(table.paste(DraftField::ChoiceValue(2, 0), "7\t8\n9\t10"));
        assert_eq!((table.columns.len(), table.rows.len()), (2, 4));
        assert_eq!(table.rows[0].values, ["1", ""]);
        assert_eq!(table.rows[2].values, ["7", "8"]);
        assert_eq!(table.rows[3].label, "Option 4");
        assert_eq!(table.rows[3].values, ["9", "10"]);
        assert!(table.paste(DraftField::ColumnTitle(1), "I\ncm^4\n1\n2\n3\n4"));
        assert_eq!(table.columns[1].title, "I");
        assert_eq!(table.columns[1].unit, "cm^4");
        assert_eq!(table.rows[0].values, ["1", "1"]);
        assert!(table.paste(DraftField::ChoiceLabel(1), "x\ny"));
        assert_eq!((&*table.rows[1].label, &*table.rows[2].label), ("x", "y"));
    }

    #[test]
    fn a_huge_table_is_cut_to_what_a_control_can_keep() {
        let row = vec!["1"; MAX_CONTROL_COLUMNS + 9].join("\t");
        let text = vec![row; MAX_CONTROL_ROWS + 9].join("\n");
        for field in [
            DraftField::ChoiceLabel(0),
            DraftField::ChoiceLabel(1),
            DraftField::ChoiceValue(2, 0),
        ] {
            let mut table = table();
            assert!(table.paste(field, &text));
            assert_eq!(table.columns.len(), MAX_CONTROL_COLUMNS);
            assert_eq!(table.rows.len(), MAX_CONTROL_ROWS);
        }
    }

    #[test]
    fn a_value_may_be_missing_only_in_the_only_column() {
        let mut table = table();
        table.rows[1].values[0].clear();
        assert!(table.apply().is_ok());
        table.add_column();
        let wrong = table.apply().unwrap_err().0;
        assert_eq!(wrong, DraftField::ChoiceValue(0, 1));
        table.remove_column(1);
        assert!(table.apply().is_ok());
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
