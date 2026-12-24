//! Layout of input controls: `name := [control] unit`.
//!
//! One layout serves the screen and the PDF. All places are in points from
//! the top left corner of the control's block.

use mathcrab_core::{Expr, Statement};
use mathcrab_document::{
    ChoiceRow, ChoiceStyle, ControlKind, ControlRegion, SliderOrientation, control_unit_expr,
};
use mathcrab_render::{LayoutBox, LayoutOptions, LayoutStyle, layout_statement_with_options};

use crate::domain::Size as DisplaySize;
use crate::domain::{MATH_FONT_SIZE, REGION_PADDING};
use crate::export::MathFontShaper;
use crate::number_entry::format_number;
use crate::render_bridge::{Point, Rect};
use crate::system_fonts::measure_default_text_width;

/// Font size of labels, choices and typed values.
pub const CONTROL_TEXT_SIZE: f32 = 10.5;
/// Font size of the ends of a slider.
const SMALL_TEXT_SIZE: f32 = 8.0;
/// Side of the box that stands for a missing name.
const EMPTY_NAME_SIZE: f32 = 12.0;
const GAP: f32 = 6.0;
const FIELD_HEIGHT: f32 = 19.0;
/// Space left and right of the text in a field.
pub const FIELD_PAD: f32 = 5.0;
const VALUE_WIDTH: f32 = 52.0;
const TEXT_WIDTH: f32 = 96.0;
const SMALLEST_FIELD: f32 = 36.0;
const TRACK_LENGTH: f32 = 140.0;
const VERTICAL_TRACK_LENGTH: f32 = 96.0;
const SHORTEST_TRACK: f32 = 40.0;
/// Height of the line with the ends of a slider.
const ENDS_HEIGHT: f32 = 11.0;
const LABEL_HEIGHT: f32 = 15.0;
/// Height of a row of a list box or radio group.
pub const CHOICE_HEIGHT: f32 = 18.0;
/// Side of a check box or radio button.
pub const MARK_SIZE: f32 = 11.0;
const KNOB_RADIUS: f32 = 6.0;
const TRACK_WIDTH: f32 = 4.0;
/// Width of the arrow at the end of a drop-down.
pub const ARROW_WIDTH: f32 = 17.0;
const WIDEST_MENU: f32 = 220.0;
/// Rows of a list box that was not resized.
const LIST_ROWS: usize = 5;
/// Space between the outline of a list box and its rows.
pub const LIST_EDGE: f32 = 2.0;
const BUTTON_HEIGHT: f32 = 21.0;
const BUTTON_WIDTH: f32 = 72.0;

/// Typeset math inside a control.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlMath {
    /// The math, ready to draw.
    pub layout: LayoutBox,
    /// Its top left corner.
    pub origin: Point,
}

/// Line of plain text inside a control.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlText {
    /// The text.
    pub text: String,
    /// Box of the text, exactly as wide as the text.
    pub rect: Rect,
    /// Font size in points.
    pub size: f32,
    /// Drawn in a quieter color.
    pub muted: bool,
}

/// Visible row of a list box.
#[derive(Debug, Clone, PartialEq)]
pub struct ListRow {
    /// Place of the row.
    pub rect: Rect,
    /// Text of the row.
    pub text: String,
    /// This is the chosen row.
    pub selected: bool,
}

/// Part of a control that reacts to the pointer.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlPart {
    /// Track of a slider with its knob.
    Track {
        /// Place of the whole track; the knob stays inside.
        rect: Rect,
        /// The largest value is at the top.
        vertical: bool,
        /// Place of the knob, from 0 at the minimum to 1 at the maximum.
        fraction: f32,
    },
    /// Field with the value as text.
    Field {
        /// Outline of the field.
        rect: Rect,
        /// Text in the field.
        text: String,
    },
    /// Check box.
    Check {
        /// Outline of the mark.
        mark: Rect,
        /// Mark and label, all of which can be clicked.
        rect: Rect,
        /// The box is checked.
        checked: bool,
    },
    /// One radio button.
    Choice {
        /// Outline of the mark.
        mark: Rect,
        /// Mark and text, all of which can be clicked.
        rect: Rect,
        /// Position in the list of options.
        index: usize,
        /// This is the chosen option.
        selected: bool,
    },
    /// Box with several rows.
    List {
        /// Outline of the box.
        rect: Rect,
        /// The rows that fit, around the chosen one.
        rows: Vec<ListRow>,
    },
    /// Push button.
    Button {
        /// Outline of the button.
        rect: Rect,
        /// Text on it.
        text: String,
    },
    /// Drop-down list.
    Menu {
        /// Outline of the drop-down.
        rect: Rect,
        /// Text of the chosen row.
        text: String,
    },
}

/// Color of a part of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlInk {
    /// Inside of fields, marks and knobs.
    Paper,
    /// Outline of fields and marks.
    Border,
    /// Empty part of a track.
    Track,
    /// Chosen, checked and filled parts.
    Accent,
    /// Behind the text of a chosen row.
    Chosen,
    /// Surface of a button.
    Raised,
}

/// Simple shape a control is drawn from.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlShape {
    /// Box with round corners.
    Box {
        /// Outline.
        rect: Rect,
        /// Radius of the corners.
        radius: f32,
        /// Color inside.
        fill: ControlInk,
        /// Color of the outline.
        line: Option<ControlInk>,
    },
    /// Circle.
    Circle {
        /// Middle.
        center: Point,
        /// Distance from the middle to the outline.
        radius: f32,
        /// Color inside.
        fill: ControlInk,
        /// Color and width of the outline.
        line: Option<(ControlInk, f32)>,
    },
    /// Connected lines.
    Line {
        /// Corners of the line.
        points: Vec<Point>,
        /// Thickness.
        width: f32,
        /// Color.
        ink: ControlInk,
    },
}

impl ControlPart {
    /// The shapes of this part, back to front, without its text.
    pub fn shapes(&self) -> Vec<ControlShape> {
        let outlined = |rect: Rect, radius: f32| ControlShape::Box {
            rect,
            radius,
            fill: ControlInk::Paper,
            line: Some(ControlInk::Border),
        };
        let middle = |rect: &Rect| Point {
            x: rect.x + rect.width / 2.0,
            y: rect.y + rect.height / 2.0,
        };
        match self {
            Self::Track {
                rect,
                vertical,
                fraction,
            } => {
                let knob = self.knob().unwrap_or_else(|| middle(rect));
                let center = middle(rect);
                let half = TRACK_WIDTH / 2.0;
                let (track, filled) = if *vertical {
                    let x = center.x - half;
                    let end = rect.y + rect.height;
                    (
                        Rect::new(x, rect.y, TRACK_WIDTH, rect.height),
                        Rect::new(x, knob.y, TRACK_WIDTH, end - knob.y),
                    )
                } else {
                    let y = center.y - half;
                    (
                        Rect::new(rect.x, y, rect.width, TRACK_WIDTH),
                        Rect::new(rect.x, y, knob.x - rect.x, TRACK_WIDTH),
                    )
                };
                let mut shapes = vec![ControlShape::Box {
                    rect: track,
                    radius: half,
                    fill: ControlInk::Track,
                    line: None,
                }];
                if *fraction > 0.0 {
                    shapes.push(ControlShape::Box {
                        rect: filled,
                        radius: half,
                        fill: ControlInk::Accent,
                        line: None,
                    });
                }
                shapes.push(ControlShape::Circle {
                    center: knob,
                    radius: KNOB_RADIUS - 0.75,
                    fill: ControlInk::Paper,
                    line: Some((ControlInk::Accent, 1.5)),
                });
                shapes
            }
            Self::Field { rect, .. } => vec![outlined(*rect, 3.0)],
            Self::Button { rect, .. } => vec![ControlShape::Box {
                rect: *rect,
                radius: 4.0,
                fill: ControlInk::Raised,
                line: Some(ControlInk::Border),
            }],
            Self::List { rect, rows } => {
                let chosen = rows.iter().filter(|row| row.selected);
                std::iter::once(outlined(*rect, 3.0))
                    .chain(chosen.map(|row| ControlShape::Box {
                        rect: row.rect,
                        radius: 2.0,
                        fill: ControlInk::Chosen,
                        line: None,
                    }))
                    .collect()
            }
            Self::Check { mark, checked, .. } => {
                if !checked {
                    return vec![outlined(*mark, 2.0)];
                }
                let at = |x: f32, y: f32| Point {
                    x: mark.x + mark.width * x,
                    y: mark.y + mark.height * y,
                };
                vec![
                    ControlShape::Box {
                        rect: *mark,
                        radius: 2.0,
                        fill: ControlInk::Accent,
                        line: None,
                    },
                    ControlShape::Line {
                        points: vec![at(0.22, 0.52), at(0.42, 0.72), at(0.79, 0.29)],
                        width: 1.5,
                        ink: ControlInk::Paper,
                    },
                ]
            }
            Self::Choice { mark, selected, .. } => {
                let center = middle(mark);
                let radius = mark.width / 2.0;
                let ink = if *selected {
                    ControlInk::Accent
                } else {
                    ControlInk::Border
                };
                let mut shapes = vec![ControlShape::Circle {
                    center,
                    radius: radius - 0.5,
                    fill: ControlInk::Paper,
                    line: Some((ink, 1.0)),
                }];
                if *selected {
                    shapes.push(ControlShape::Circle {
                        center,
                        radius: radius * 0.5,
                        fill: ControlInk::Accent,
                        line: None,
                    });
                }
                shapes
            }
            Self::Menu { rect, .. } => {
                let x = rect.x + rect.width - ARROW_WIDTH / 2.0 - 1.0;
                let y = rect.y + rect.height / 2.0;
                let tip = |dx: f32, dy: f32| Point {
                    x: x + dx,
                    y: y + dy,
                };
                vec![
                    outlined(*rect, 3.0),
                    ControlShape::Line {
                        points: vec![tip(-3.0, -1.5), tip(0.0, 1.5), tip(3.0, -1.5)],
                        width: 1.2,
                        ink: ControlInk::Border,
                    },
                ]
            }
        }
    }

    /// Middle of the knob of a slider.
    pub fn knob(&self) -> Option<Point> {
        let Self::Track {
            rect,
            vertical,
            fraction,
        } = self
        else {
            return None;
        };
        let along = |start: f32, length: f32, part: f32| {
            start + KNOB_RADIUS + (length - 2.0 * KNOB_RADIUS) * part
        };
        Some(if *vertical {
            Point {
                x: rect.x + rect.width / 2.0,
                y: along(rect.y, rect.height, 1.0 - fraction),
            }
        } else {
            Point {
                x: along(rect.x, rect.width, *fraction),
                y: rect.y + rect.height / 2.0,
            }
        })
    }

    /// Where on the track of a slider `point` is: 0 at the minimum, 1 at the
    /// maximum.
    pub fn along_track(&self, point: Point) -> Option<f32> {
        let Self::Track { rect, vertical, .. } = self else {
            return None;
        };
        let part = |at: f32, start: f32, length: f32| {
            ((at - start - KNOB_RADIUS) / (length - 2.0 * KNOB_RADIUS)).clamp(0.0, 1.0)
        };
        Some(if *vertical {
            1.0 - part(point.y, rect.y, rect.height)
        } else {
            part(point.x, rect.x, rect.width)
        })
    }

    /// Texts drawn inside this part, with the boxes they have to fit in.
    pub fn texts(&self) -> Vec<(&str, Rect)> {
        match self {
            Self::Field { rect, text } => vec![(text, *rect)],
            Self::Button { rect, text } => {
                let width = measure_default_text_width(text, CONTROL_TEXT_SIZE) + 2.0 * FIELD_PAD;
                let left = rect.x + (rect.width - width).max(0.0) / 2.0;
                let rect = Rect::new(left, rect.y, width.min(rect.width) + 0.1, rect.height);
                vec![(text, rect)]
            }
            Self::Menu { rect, text } => vec![(
                text,
                Rect::new(rect.x, rect.y, rect.width - ARROW_WIDTH, rect.height),
            )],
            Self::List { rows, .. } => rows
                .iter()
                .map(|row| (row.text.as_str(), row.rect))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Everything that is drawn for one control.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlLayout {
    /// Size of the whole block.
    pub size: DisplaySize,
    /// `name :=`, unless it is hidden.
    pub name: Option<ControlMath>,
    /// Place of the name, which can be clicked to change it.
    pub name_rect: Option<Rect>,
    /// Box that asks for a name while there is none.
    pub empty_name: Option<Rect>,
    /// Unit behind the value.
    pub unit: Option<ControlMath>,
    /// Labels.
    pub texts: Vec<ControlText>,
    /// Interactive parts.
    pub parts: Vec<ControlPart>,
}

fn text_at(text: &str, x: f32, center_y: f32, size: f32, muted: bool) -> ControlText {
    let height = size * 1.2;
    ControlText {
        text: text.to_string(),
        rect: Rect::new(
            x,
            center_y - height / 2.0,
            measure_default_text_width(text, size),
            height,
        ),
        size,
        muted,
    }
}

/// `name :=`; the name is never taken for a unit.
fn name_math(name: &str) -> LayoutBox {
    let definition = Statement::Define {
        name: name.to_string(),
        expr: Expr::Ident(String::new()),
    };
    layout_statement_with_options(
        &definition,
        &LayoutStyle::new(MATH_FONT_SIZE),
        &MathFontShaper,
        LayoutOptions::with_unit_predicate(&|_| false),
    )
}

fn unit_math(unit: &str) -> Option<LayoutBox> {
    Some(mathcrab_render::layout_with_options(
        &control_unit_expr(unit)?,
        &LayoutStyle::new(MATH_FONT_SIZE),
        &MathFontShaper,
        LayoutOptions::with_unit_predicate(&|_| true),
    ))
}

/// Size of the control itself, without its name, unit and label.
fn body_size(control: &ControlRegion, stretch: (f32, f32)) -> (f32, f32) {
    match &control.kind {
        ControlKind::Slider {
            orientation: SliderOrientation::Horizontal,
            ..
        } => {
            let track = (TRACK_LENGTH + stretch.0).max(SHORTEST_TRACK);
            (track + GAP + VALUE_WIDTH, FIELD_HEIGHT)
        }
        ControlKind::Slider { min, max, .. } => {
            let ends = [min, max]
                .map(|end| measure_default_text_width(&format_number(*end), SMALL_TEXT_SIZE));
            let track = (VERTICAL_TRACK_LENGTH + stretch.1).max(SHORTEST_TRACK);
            let width = 2.0 * KNOB_RADIUS + 3.0 + ends[0].max(ends[1]) + GAP + VALUE_WIDTH;
            (width, track)
        }
        ControlKind::TextBox { .. } => ((TEXT_WIDTH + stretch.0).max(SMALLEST_FIELD), FIELD_HEIGHT),
        ControlKind::CheckBox { .. } => {
            let label = measure_default_text_width(&control.label, CONTROL_TEXT_SIZE);
            let label = if label > 0.0 { label + 5.0 } else { 0.0 };
            (MARK_SIZE + label, FIELD_HEIGHT)
        }
        ControlKind::Button { .. } => {
            let text = measure_default_text_width(button_text(control), CONTROL_TEXT_SIZE);
            let natural = (text + 4.0 * FIELD_PAD).max(BUTTON_WIDTH);
            (
                (natural + stretch.0).max(SMALLEST_FIELD),
                (BUTTON_HEIGHT + stretch.1).max(BUTTON_HEIGHT),
            )
        }
        ControlKind::Choice { style, rows, .. } => {
            let widest = (rows.iter())
                .map(|row| measure_default_text_width(&row.label, CONTROL_TEXT_SIZE))
                .fold(0.0, f32::max);
            let text = widest.min(WIDEST_MENU) + 2.0 * FIELD_PAD;
            match style {
                ChoiceStyle::DropDown => {
                    let natural = (text + ARROW_WIDTH).max(TEXT_WIDTH);
                    ((natural + stretch.0).max(SMALLEST_FIELD), FIELD_HEIGHT)
                }
                ChoiceStyle::List => {
                    let natural = (text + 2.0 * LIST_EDGE).max(TEXT_WIDTH);
                    let height = CHOICE_HEIGHT * rows.len().min(LIST_ROWS) as f32;
                    (
                        (natural + stretch.0).max(SMALLEST_FIELD),
                        (height + stretch.1).max(CHOICE_HEIGHT) + 2.0 * LIST_EDGE,
                    )
                }
                ChoiceStyle::Radio => (MARK_SIZE + 5.0 + widest, CHOICE_HEIGHT * rows.len() as f32),
            }
        }
    }
}

/// Text on a push button.
fn button_text(control: &ControlRegion) -> &str {
    if control.label.is_empty() {
        "Button"
    } else {
        &control.label
    }
}

/// How many rows of a list box fit into its outline.
pub fn list_fit(rows: usize, outline: Rect) -> usize {
    let inside = outline.height - 2.0 * LIST_EDGE;
    ((inside / CHOICE_HEIGHT + 0.01) as usize).clamp(1, rows.max(1))
}

/// First visible row of a list box that shows the chosen row and was scrolled
/// to row `first`.
pub fn list_start(rows: usize, selected: usize, fit: usize, first: usize) -> usize {
    first
        .clamp((selected + 1).saturating_sub(fit), selected)
        .min(rows.saturating_sub(fit))
}

/// The rows of a list box inside its outline when `first` is on top.
pub fn list_rows(rows: &[ChoiceRow], selected: usize, outline: Rect, first: usize) -> Vec<ListRow> {
    let fit = list_fit(rows.len(), outline);
    (rows.iter().enumerate().skip(first).take(fit))
        .map(|(index, row)| ListRow {
            rect: Rect::new(
                outline.x + LIST_EDGE,
                outline.y + LIST_EDGE + CHOICE_HEIGHT * (index - first) as f32,
                outline.width - 2.0 * LIST_EDGE,
                CHOICE_HEIGHT,
            ),
            text: row.label.clone(),
            selected: index == selected,
        })
        .collect()
}

/// Lay out `control`. `size` is the size the block was dragged to, if any:
/// tracks and fields take the room, nothing ever gets cut off.
pub fn layout_control(control: &ControlRegion, size: Option<DisplaySize>) -> ControlLayout {
    let natural = layout_stretched(control, (0.0, 0.0));
    match size {
        Some(size) if size != natural.size => layout_stretched(
            control,
            (
                size.width - natural.size.width,
                size.height - natural.size.height,
            ),
        ),
        _ => natural,
    }
}

fn layout_stretched(control: &ControlRegion, stretch: (f32, f32)) -> ControlLayout {
    let (body_width, body_height) = body_size(control, stretch);
    let name = (!control.hide_name).then(|| name_math(&control.variable));
    let unit = control.shown_unit().and_then(unit_math);
    let tallest = [&name, &unit]
        .into_iter()
        .flatten()
        .map(|math| math.height().0)
        .fold(body_height, f32::max);
    // A check box has its label beside it, a button inside it, and everything
    // else above it.
    let label = Some(control.label.as_str())
        .filter(|label| !label.is_empty())
        .filter(|_| {
            !matches!(
                control.kind,
                ControlKind::CheckBox { .. } | ControlKind::Button { .. }
            )
        });
    let top = REGION_PADDING + label.map_or(0.0, |_| LABEL_HEIGHT);
    let center = top + tallest / 2.0;

    let mut texts = Vec::new();
    let mut x = REGION_PADDING;
    let mut empty_name = None;
    if name.is_some() && control.variable.is_empty() {
        empty_name = Some(Rect::new(
            x,
            center - EMPTY_NAME_SIZE / 2.0,
            EMPTY_NAME_SIZE,
            EMPTY_NAME_SIZE,
        ));
        x += EMPTY_NAME_SIZE;
    }
    let name = name.map(|layout| {
        let math = ControlMath {
            origin: Point {
                x,
                y: center - layout.height().0 / 2.0,
            },
            layout,
        };
        x += math.layout.width().0 + GAP / 2.0;
        math
    });
    let name_rect = name
        .is_some()
        .then(|| Rect::new(REGION_PADDING, top, x - REGION_PADDING, tallest));

    let mut right = x;
    if let Some(label) = label {
        let text = text_at(label, x, REGION_PADDING + 6.0, CONTROL_TEXT_SIZE, false);
        right = right.max(x + text.rect.width);
        texts.push(text);
    }
    let body = Rect::new(x, center - body_height / 2.0, body_width, body_height);
    let parts = body_parts(control, body, &mut texts);
    x += body_width;
    let unit = unit.map(|layout| {
        x += 4.0;
        let math = ControlMath {
            origin: Point {
                x,
                y: center - layout.height().0 / 2.0,
            },
            layout,
        };
        x += math.layout.width().0;
        math
    });
    right = right.max(x);
    let mut bottom = top + tallest;
    if let ControlKind::Slider {
        orientation: SliderOrientation::Horizontal,
        ..
    } = control.kind
    {
        bottom = bottom.max(body.y + body.height + ENDS_HEIGHT);
    }
    ControlLayout {
        size: DisplaySize {
            width: right + REGION_PADDING,
            height: bottom + REGION_PADDING,
        },
        name,
        name_rect,
        empty_name,
        unit,
        texts,
        parts,
    }
}

fn body_parts(
    control: &ControlRegion,
    body: Rect,
    texts: &mut Vec<ControlText>,
) -> Vec<ControlPart> {
    let center = body.y + body.height / 2.0;
    let mark = |center: f32| Rect::new(body.x, center - MARK_SIZE / 2.0, MARK_SIZE, MARK_SIZE);
    let field = |text: String| ControlPart::Field {
        rect: Rect::new(
            body.x + body.width - VALUE_WIDTH,
            center - FIELD_HEIGHT / 2.0,
            VALUE_WIDTH,
            FIELD_HEIGHT,
        ),
        text,
    };
    match &control.kind {
        ControlKind::Slider {
            min,
            max,
            value,
            orientation,
            ..
        } => {
            let fraction = ((value - min) / (max - min)).clamp(0.0, 1.0) as f32;
            let [low, high] = [min, max].map(|end| format_number(*end));
            let small = |text: &str| measure_default_text_width(text, SMALL_TEXT_SIZE);
            let vertical = *orientation == SliderOrientation::Vertical;
            let rect = if vertical {
                let x = body.x + 2.0 * KNOB_RADIUS + 3.0;
                for (text, y) in [
                    (&high, body.y + KNOB_RADIUS),
                    (&low, body.y + body.height - KNOB_RADIUS),
                ] {
                    texts.push(text_at(text, x, y, SMALL_TEXT_SIZE, true));
                }
                Rect::new(body.x, body.y, 2.0 * KNOB_RADIUS, body.height)
            } else {
                let length = body.width - GAP - VALUE_WIDTH;
                let y = body.y + body.height + ENDS_HEIGHT / 2.0 - 2.0;
                let at_right = body.x + length - small(&high);
                texts.push(text_at(&low, body.x, y, SMALL_TEXT_SIZE, true));
                texts.push(text_at(&high, at_right, y, SMALL_TEXT_SIZE, true));
                Rect::new(body.x, body.y, length, body.height)
            };
            vec![
                ControlPart::Track {
                    rect,
                    vertical,
                    fraction,
                },
                field(format_number(*value)),
            ]
        }
        ControlKind::TextBox { text, .. } => vec![ControlPart::Field {
            rect: body,
            text: text.clone(),
        }],
        ControlKind::CheckBox { checked, .. } => {
            if !control.label.is_empty() {
                let x = body.x + MARK_SIZE + 5.0;
                texts.push(text_at(&control.label, x, center, CONTROL_TEXT_SIZE, false));
            }
            vec![ControlPart::Check {
                mark: mark(center),
                rect: body,
                checked: *checked,
            }]
        }
        ControlKind::Button { .. } => vec![ControlPart::Button {
            rect: body,
            text: button_text(control).to_string(),
        }],
        ControlKind::Choice {
            style,
            rows,
            selected,
            ..
        } => match style {
            ChoiceStyle::DropDown => vec![ControlPart::Menu {
                rect: body,
                text: rows
                    .get(*selected)
                    .map_or_else(String::new, |row| row.label.clone()),
            }],
            ChoiceStyle::List => vec![ControlPart::List {
                rect: body,
                rows: {
                    let fit = list_fit(rows.len(), body);
                    let first = list_start(rows.len(), *selected, fit, 0);
                    list_rows(rows, *selected, body, first)
                },
            }],
            ChoiceStyle::Radio => rows
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    let y = body.y + CHOICE_HEIGHT * (index as f32 + 0.5);
                    let x = body.x + MARK_SIZE + 5.0;
                    texts.push(text_at(&row.label, x, y, CONTROL_TEXT_SIZE, false));
                    let top = y - CHOICE_HEIGHT / 2.0;
                    ControlPart::Choice {
                        mark: mark(y),
                        rect: Rect::new(body.x, top, body.width, CHOICE_HEIGHT),
                        index,
                        selected: index == *selected,
                    }
                })
                .collect(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::{
        DEFAULT_CHOICES, checkbox_control, choice_control, new_control, slider_control,
        textbox_control,
    };
    use crate::ribbon_model::InputControlTool;

    fn all_kinds() -> Vec<ControlRegion> {
        vec![
            slider_control("F", "Force", 0.0, 50.0, 1.0, 25.0, Some("kN")),
            crate::controls::vertical_slider_control("p", "", -5.0, 5.0, 1.0, 0.0, Some("N/m^2")),
            checkbox_control("c", "Include wind", true, true),
            choice_control(
                "A",
                "Section",
                ChoiceStyle::DropDown,
                None,
                &DEFAULT_CHOICES,
                1,
            ),
            choice_control("L", "List", ChoiceStyle::List, None, &DEFAULT_CHOICES, 1),
            new_control(InputControlTool::Button),
            textbox_control("n", "Count", "12", None),
            choice_control("m", "", ChoiceStyle::Radio, None, &DEFAULT_CHOICES, 0),
        ]
    }

    fn part_rect(part: &ControlPart) -> Rect {
        match part {
            ControlPart::Track { rect, .. }
            | ControlPart::Field { rect, .. }
            | ControlPart::Check { rect, .. }
            | ControlPart::Choice { rect, .. }
            | ControlPart::List { rect, .. }
            | ControlPart::Button { rect, .. }
            | ControlPart::Menu { rect, .. } => *rect,
        }
    }

    #[test]
    fn everything_stays_inside_the_block() {
        for control in all_kinds() {
            for size in [None, Some((400.0, 160.0)), Some((20.0, 10.0))] {
                let size = size.map(|(width, height)| DisplaySize { width, height });
                let layout = layout_control(&control, size);
                let rects = (layout.parts.iter().map(part_rect))
                    .chain(layout.texts.iter().map(|text| text.rect))
                    .chain(layout.name_rect)
                    .chain(layout.unit.iter().map(|unit| {
                        let math = &unit.layout;
                        Rect::new(
                            unit.origin.x,
                            unit.origin.y,
                            math.width().0,
                            math.height().0,
                        )
                    }));
                for rect in rects {
                    assert!(rect.x >= 0.0 && rect.y >= 0.0, "{control:?}: {rect:?}");
                    assert!(
                        rect.x + rect.width <= layout.size.width + 0.01
                            && rect.y + rect.height <= layout.size.height + 0.01,
                        "{control:?}: {rect:?} outside {:?}",
                        layout.size
                    );
                }
            }
        }
    }

    #[test]
    fn a_dragged_size_goes_to_the_track_or_field() {
        for control in all_kinds() {
            let natural = layout_control(&control, None);
            assert_eq!(layout_control(&control, Some(natural.size)), natural);
        }
        let slider = &all_kinds()[0];
        let natural = layout_control(slider, None).size;
        let wide = layout_control(
            slider,
            Some(DisplaySize {
                width: natural.width + 80.0,
                height: natural.height,
            }),
        );
        assert!((wide.size.width - natural.width - 80.0).abs() < 0.01);
    }

    #[test]
    fn a_long_list_shows_the_rows_around_the_chosen_one() {
        let names: Vec<String> = (0..20).map(|index| format!("Row {index}")).collect();
        let rows: Vec<_> = names.iter().map(|name| (name.as_str(), 0.0)).collect();
        for (selected, first) in [(0, "Row 0"), (4, "Row 0"), (12, "Row 8"), (19, "Row 15")] {
            let control = choice_control("n", "", ChoiceStyle::List, None, &rows, selected);
            let layout = layout_control(&control, None);
            let ControlPart::List { rows, .. } = &layout.parts[0] else {
                panic!("list expected");
            };
            assert_eq!((rows.len(), rows[0].text.as_str()), (5, first));
            assert_eq!(rows.iter().filter(|row| row.selected).count(), 1);
        }
    }

    #[test]
    fn the_track_reads_back_the_place_of_its_knob() {
        for vertical in [false, true] {
            let rect = if vertical {
                Rect::new(10.0, 20.0, 12.0, 90.0)
            } else {
                Rect::new(10.0, 20.0, 90.0, 12.0)
            };
            for fraction in [0.0, 0.25, 1.0] {
                let track = ControlPart::Track {
                    rect,
                    vertical,
                    fraction,
                };
                let read = track.along_track(track.knob().unwrap()).unwrap();
                assert!((read - fraction).abs() < 1.0e-5);
            }
        }
    }

    #[test]
    fn a_missing_name_leaves_a_box_and_a_hidden_name_leaves_nothing() {
        let mut control = checkbox_control("", "", false, true);
        let layout = layout_control(&control, None);
        assert!(layout.empty_name.is_some() && layout.name.is_some());
        control.hide_name = true;
        let layout = layout_control(&control, None);
        assert!(layout.empty_name.is_none() && layout.name.is_none());
        assert!(layout.name_rect.is_none());
    }
}
