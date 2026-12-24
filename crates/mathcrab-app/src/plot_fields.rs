//! Layout of the expressions around a plot.
//!
//! Every field is typeset like any other math of the worksheet: `sin(x)/x` is
//! a fraction, on the screen, in the PDF and while it is being typed. A tall
//! expression makes its row taller and the plot area below it smaller. Only
//! when the plot has no room left the expression itself is drawn smaller.

use std::borrow::Cow;

use mathcrab_document::PlotRegion;
use mathcrab_plot::{Color, PlotKind, Rect as PlotRect};
use mathcrab_render::{LayoutBox, LayoutStyle};

use crate::export::{MATH_FONT_HEIGHT_RATIO, MathFontShaper};
use crate::plot_ui::{PlotFieldId, field_value, y_axis_has_visible_label};
use crate::render_bridge::{Point, Rect};
use crate::struct_editor::{MathEditNode, MathEditStmt, SlotMap, StructEditor};

/// Height of a field with one line of math.
const FIELD_HEIGHT: f32 = 13.0;
/// Largest font size of a field.
const FIELD_FONT_SIZE: f32 = 9.5;
/// Space above and below the math of a field.
const FIELD_PAD_Y: f32 = 1.0;
/// Space left and right of the math of a field.
const FIELD_PAD_X: f32 = 5.0;
/// Width of the line sample in front of a trace expression, with its gap.
const SWATCH_WIDTH: f32 = 13.0;
/// Vertical gap between stacked trace expressions.
const FIELD_GAP: f32 = 2.0;
/// Space above and below the trace expressions.
const TRACE_STRIP_PAD: f32 = 2.0;
/// Space left of the first trace expression.
const TRACE_STRIP_LEFT: f32 = 4.0;
/// Largest share of the plot height the trace expressions may take.
const TRACE_STRIP_SHARE: f32 = 0.5;
/// Largest share of the plot height the X limits and expression may take.
const BOTTOM_STRIP_SHARE: f32 = 0.3;
/// Largest share of the plot width a Y limit may take.
const Y_LIMIT_SHARE: f32 = 0.35;
/// Distance from the plot area to the row of X limits, below the tick labels.
const X_LIMIT_OFFSET: f32 = 17.0;
/// Part of the X fields that overlaps the empty bottom margin of the scene.
const BOTTOM_OVERLAP: f32 = 5.4;
/// Gap between the Y limits and the tick labels of the plot.
const Y_LIMIT_GAP: f32 = 5.0;
/// Narrowest field, so an empty one stays easy to hit.
const MIN_FIELD_WIDTH: f32 = 22.0;

/// A typeset expression with the place of every part of it.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldMath {
    /// The expression, ready to draw.
    pub layout: LayoutBox,
    /// Where each part of the expression is, for the caret and the selection.
    pub slots: SlotMap,
    /// Font size the expression was typeset with.
    pub font_size: f32,
}

impl FieldMath {
    fn new(editor: &StructEditor, font_size: f32, is_unit: &dyn Fn(&str) -> bool) -> Self {
        let (layout, slots) = editor.to_layout_box_with_eval_and_units(
            &LayoutStyle::new(font_size),
            &MathFontShaper,
            None,
            Some(is_unit),
        );
        Self {
            layout,
            slots,
            font_size,
        }
    }

    fn size(&self) -> (f32, f32) {
        (self.layout.width().0, self.layout.height().0)
    }
}

/// One expression field of a plot, in points from the content origin.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotFieldBox {
    /// Which expression of the plot this is.
    pub id: PlotFieldId,
    /// Accessible label (for example `"Y expression"`).
    pub label: String,
    /// Expression as source text, empty when there is none.
    pub value: String,
    /// Hint shown while the field is empty.
    pub placeholder: String,
    /// The typeset expression, `None` while the field is empty.
    pub math: Option<FieldMath>,
    /// Outline of the field.
    pub rect: Rect,
    /// Font size of the field.
    pub font_size: f32,
    /// Color of the line sample in front of a trace expression.
    pub swatch: Option<Color>,
}

impl PlotFieldBox {
    /// Top left corner of the expression.
    pub fn math_origin(&self) -> Point {
        let height = self.math.as_ref().map_or(0.0, |math| math.size().1);
        let swatch = self.swatch.map_or(0.0, |_| SWATCH_WIDTH);
        Point {
            x: self.rect.x + FIELD_PAD_X + swatch,
            y: self.rect.y + (self.rect.height - height) * 0.5,
        }
    }
}

/// The field being edited, whose current content is not in the plot yet.
#[derive(Debug, Clone, Copy)]
pub struct FieldDraft<'a> {
    /// The edited field.
    pub id: PlotFieldId,
    /// Its content.
    pub editor: &'a StructEditor,
}

/// Content of one field at its normal size.
struct FieldContent<'a> {
    id: PlotFieldId,
    value: String,
    placeholder: &'static str,
    editor: Option<Cow<'a, StructEditor>>,
    math: Option<FieldMath>,
}

impl FieldContent<'_> {
    fn has_value(&self) -> bool {
        self.editor.is_some()
    }
}

/// Trace expressions above the plot and heights of the rows below it.
#[derive(Default)]
struct Rows {
    traces: Vec<Rect>,
    trace_strip: f32,
    x_limits: f32,
    x_expression: f32,
    bottom_strip: f32,
}

/// The fields of one plot at a given content size.
pub(crate) struct PlotFields<'a> {
    region: &'a PlotRegion,
    is_unit: &'a dyn Fn(&str) -> bool,
    width: f32,
    height: f32,
    font_size: f32,
    row_height: f32,
    contents: Vec<FieldContent<'a>>,
    rows: Rows,
}

impl<'a> PlotFields<'a> {
    /// Typeset the expressions of `region`, with `draft` in place of the
    /// stored one.
    pub(crate) fn new(
        region: &'a PlotRegion,
        (width, height): (f32, f32),
        draft: Option<FieldDraft<'a>>,
        is_unit: &'a dyn Fn(&str) -> bool,
    ) -> Self {
        let row_height = (height * 0.065).clamp(7.0, FIELD_HEIGHT);
        let font_size =
            ((row_height - 2.0 * FIELD_PAD_Y) / MATH_FONT_HEIGHT_RATIO).min(FIELD_FONT_SIZE);
        let ids = if region.show_axis_expressions {
            crate::plot_ui::plot_field_order(region)
        } else {
            Vec::new()
        };
        let contents = ids
            .into_iter()
            .map(|id| {
                let (value, editor) = match draft.filter(|draft| draft.id == id) {
                    Some(draft) if is_empty(draft.editor) => (String::new(), None),
                    Some(draft) => (
                        draft.editor.to_canonical_source(),
                        Some(Cow::Borrowed(draft.editor)),
                    ),
                    None => {
                        let value = field_value(region, id);
                        let editor = (!value.trim().is_empty())
                            .then(|| Cow::Owned(StructEditor::from_stored_source(&value)));
                        (value, editor)
                    }
                };
                let math = editor
                    .as_deref()
                    .map(|editor| FieldMath::new(editor, font_size, is_unit));
                FieldContent {
                    id,
                    value,
                    placeholder: placeholder(region.plot.kind, id),
                    editor,
                    math,
                }
            })
            .collect();
        let mut fields = Self {
            region,
            is_unit,
            width,
            height,
            font_size,
            row_height,
            contents,
            rows: Rows::default(),
        };
        fields.rows = fields.fit_rows();
        fields
    }

    fn fit_rows(&self) -> Rows {
        if self.contents.is_empty() {
            return Rows::default();
        }
        let (traces, trace_strip) = self.fit_traces();
        let tallest = |ids: &[PlotFieldId]| {
            let heights = self.contents.iter().filter(|field| ids.contains(&field.id));
            heights.fold(0.0_f32, |tallest, field| {
                tallest.max(self.natural_height(field))
            })
        };
        let mut x_limits = tallest(&[PlotFieldId::XMin, PlotFieldId::XTickStep, PlotFieldId::XMax]);
        let mut x_expression = tallest(&[PlotFieldId::XExpression]);
        let available = (self.height * BOTTOM_STRIP_SHARE).max(4.0);
        let scale = (available / (x_limits + x_expression).max(0.1)).min(1.0);
        x_limits *= scale;
        x_expression *= scale;
        Rows {
            traces,
            trace_strip,
            x_limits,
            x_expression,
            bottom_strip: (x_limits + x_expression + FIELD_GAP - BOTTOM_OVERLAP).max(0.0),
        }
    }

    /// The trace expressions and the height they take: below each other while
    /// there is room for that, then side by side, and smaller only after that.
    fn fit_traces(&self) -> (Vec<Rect>, f32) {
        let gap = (self.height * 0.008).clamp(1.0, FIELD_GAP);
        let widest = (self.width - 2.0 * TRACE_STRIP_LEFT).max(1.0);
        let sizes: Vec<(f32, f32)> = (self.contents.iter())
            .filter(|content| content.id.is_trace())
            .map(|content| {
                let width = self.natural_width(content).min(widest);
                (width, self.natural_height(content))
            })
            .collect();
        let available = (self.height * TRACE_STRIP_SHARE - 2.0 * TRACE_STRIP_PAD).max(1.0);
        let (mut traces, mut height) = flow(&sizes, 0.0, gap);
        if height > available {
            (traces, height) = flow(&sizes, widest, gap);
        }
        let scale = (available / height.max(0.1)).min(1.0);
        for rect in &mut traces {
            rect.x += TRACE_STRIP_LEFT;
            rect.y = TRACE_STRIP_PAD + rect.y * scale;
            rect.height *= scale;
        }
        (traces, height * scale + 2.0 * TRACE_STRIP_PAD)
    }

    fn natural_height(&self, content: &FieldContent<'_>) -> f32 {
        content.math.as_ref().map_or(self.row_height, |math| {
            self.row_height.max(math.size().1 + 2.0 * FIELD_PAD_Y)
        })
    }

    fn natural_width(&self, content: &FieldContent<'_>) -> f32 {
        let text = match &content.math {
            Some(math) => math.size().0,
            None => {
                mathcrab_plot::measure_text(content.placeholder, f64::from(self.font_size)).width
                    as f32
            }
        };
        let swatch = if content.id.is_trace() {
            SWATCH_WIDTH
        } else {
            0.0
        };
        (text + swatch + 2.0 * FIELD_PAD_X).max(MIN_FIELD_WIDTH + swatch)
    }

    fn content(&self, id: PlotFieldId) -> Option<&FieldContent<'a>> {
        self.contents.iter().find(|content| content.id == id)
    }

    /// Part of the content the plot itself is drawn in.
    pub(crate) fn scene_rect(&self) -> Rect {
        let top = self.rows.trace_strip;
        let height = (self.height - top - self.rows.bottom_strip).max(0.0);
        Rect::new(0.0, top, self.width, height)
    }

    /// Space left of the plot for the Y limits. Empty ones are inside the plot
    /// and need none.
    pub(crate) fn left_reserve(&self) -> f32 {
        [PlotFieldId::YMin, PlotFieldId::YTickStep, PlotFieldId::YMax]
            .into_iter()
            .filter_map(|id| self.content(id))
            .filter(|content| content.has_value())
            .map(|content| self.y_limit_width(content) + Y_LIMIT_GAP)
            .fold(0.0, f32::max)
    }

    fn y_limit_width(&self, content: &FieldContent<'_>) -> f32 {
        self.natural_width(content)
            .min((self.width * Y_LIMIT_SHARE).max(MIN_FIELD_WIDTH))
    }

    /// Place every field around the plot area `area`.
    pub(crate) fn place(&self, area: PlotRect) -> Vec<PlotFieldBox> {
        let left = area.x as f32;
        let top = area.y as f32;
        let plot_width = (area.right() as f32 - left).max(1.0);
        let plot_height = (area.bottom() as f32 - top).max(1.0);
        let right = left + plot_width;
        let bottom = top + plot_height;
        let outside_left = if y_axis_has_visible_label(self.region) {
            crate::plot_ui::Y_LABEL_RIGHT
        } else {
            crate::plot_ui::PLOT_OUTER_MARGIN + 2.5
        };
        let x_limits_y = (bottom + X_LIMIT_OFFSET).min((self.height - 4.0).max(0.0));
        let x_scale = {
            let wanted = self.rows.x_limits + self.rows.x_expression + FIELD_GAP;
            ((self.height - x_limits_y) / wanted.max(0.1)).min(1.0)
        };
        self.contents
            .iter()
            .map(|content| {
                let natural = self.natural_width(content);
                let rect = match content.id {
                    PlotFieldId::TraceY(index) => {
                        self.rows.traces.get(index).copied().unwrap_or_default()
                    }
                    id @ (PlotFieldId::YMin | PlotFieldId::YTickStep | PlotFieldId::YMax) => {
                        let height = self
                            .natural_height(content)
                            .min(((plot_height - 6.0) / 3.0).max(2.0));
                        let y = match id {
                            PlotFieldId::YMax => top + 2.0,
                            PlotFieldId::YTickStep => top + (plot_height - height) * 0.5,
                            _ => bottom - height - 2.0,
                        };
                        if content.has_value() {
                            Rect::new(outside_left, y, self.y_limit_width(content), height)
                        } else {
                            let widest = (plot_width * 0.35).max(18.0);
                            Rect::new(left + 3.0, y, natural.min(widest), height)
                        }
                    }
                    PlotFieldId::XExpression => {
                        let width = natural.min(plot_width);
                        Rect::new(
                            left + (plot_width - width) * 0.5,
                            x_limits_y + (self.rows.x_limits + FIELD_GAP) * x_scale,
                            width,
                            self.rows.x_expression * x_scale,
                        )
                    }
                    id @ (PlotFieldId::XMin | PlotFieldId::XTickStep | PlotFieldId::XMax) => {
                        let width = natural.min((plot_width / 3.0 - 2.0).max(12.0));
                        let x = match id {
                            PlotFieldId::XMin => left,
                            PlotFieldId::XTickStep => left + (plot_width - width) * 0.5,
                            _ => right - width,
                        };
                        let height = self.natural_height(content).min(self.rows.x_limits);
                        Rect::new(x, x_limits_y, width, height * x_scale)
                    }
                };
                self.field_box(content, rect)
            })
            .collect()
    }

    /// The field with its expression drawn smaller where it would not fit.
    fn field_box(&self, content: &FieldContent<'_>, rect: Rect) -> PlotFieldBox {
        let kind = self.region.plot.kind;
        let x = rect.x.clamp(0.0, self.width.max(0.0));
        let y = rect.y.clamp(0.0, self.height.max(0.0));
        let rect = Rect::new(
            x,
            y,
            rect.width.min(self.width - x).max(0.1),
            rect.height.min(self.height - y).max(0.1),
        );
        let trace = match content.id {
            PlotFieldId::TraceY(index) => Some(index),
            _ => None,
        };
        let swatch = trace.map(|index| {
            let trace = self.region.plot.traces.get(index);
            trace.map_or_else(|| Color::palette(index), |trace| trace.color)
        });
        let category = content.id.category(kind);
        let label = match trace {
            Some(index) => format!("{category} (trace {})", index + 1),
            None => category.to_string(),
        };
        let inner_width = rect.width - 2.0 * FIELD_PAD_X - swatch.map_or(0.0, |_| SWATCH_WIDTH);
        let inner_height = rect.height - 2.0 * FIELD_PAD_Y.min(rect.height * 0.1);
        let one_line = inner_height / MATH_FONT_HEIGHT_RATIO;
        let (math, font_size) = match (&content.math, content.editor.as_deref()) {
            (Some(math), Some(editor)) => {
                let (width, height) = math.size();
                let scale = (inner_width.max(1.0) / width.max(0.1))
                    .min(inner_height.max(0.1) / height.max(0.1));
                if scale < 0.999 {
                    let font_size = (math.font_size * scale).max(1.0);
                    let smaller = FieldMath::new(editor, font_size, self.is_unit);
                    (Some(smaller), font_size)
                } else {
                    (Some(math.clone()), math.font_size)
                }
            }
            _ => (None, self.font_size.min(one_line).max(1.0)),
        };
        PlotFieldBox {
            id: content.id,
            label,
            value: content.value.clone(),
            placeholder: content.placeholder.to_string(),
            math,
            rect,
            font_size,
            swatch,
        }
    }
}

/// Put boxes next to each other into rows of at most `width`, centered on
/// their row. Returns them with the height of all rows.
fn flow(sizes: &[(f32, f32)], width: f32, gap: f32) -> (Vec<Rect>, f32) {
    let mut boxes: Vec<Rect> = Vec::with_capacity(sizes.len());
    let (mut row, mut x, mut y, mut row_height) = (0, 0.0_f32, 0.0_f32, 0.0_f32);
    for &(box_width, box_height) in sizes {
        if boxes.len() > row && x + box_width > width {
            center_row(&mut boxes[row..], row_height);
            row = boxes.len();
            y += row_height + gap;
            (x, row_height) = (0.0, 0.0);
        }
        boxes.push(Rect::new(x, y, box_width, box_height));
        x += box_width + 2.0 * gap;
        row_height = row_height.max(box_height);
    }
    center_row(&mut boxes[row..], row_height);
    (boxes, y + row_height)
}

fn center_row(boxes: &mut [Rect], row_height: f32) {
    for rect in boxes {
        rect.y += (row_height - rect.height) * 0.5;
    }
}

/// Whether nothing has been typed.
pub(crate) fn is_empty(editor: &StructEditor) -> bool {
    matches!(editor.stmt(), MathEditStmt::Bare(MathEditNode::Placeholder))
}

fn placeholder(kind: PlotKind, id: PlotFieldId) -> &'static str {
    match (id, kind) {
        (PlotFieldId::TraceY(_), PlotKind::Xy) => "y(x)",
        (PlotFieldId::TraceY(_), PlotKind::Polar) => "r(θ)",
        (PlotFieldId::TraceY(_), PlotKind::Contour) => "f(x,y) or M",
        (PlotFieldId::TraceY(_), PlotKind::Plot3D) => "f(x,y) or CreateMesh(...)",
        (PlotFieldId::XExpression, PlotKind::Polar) => "θ",
        (PlotFieldId::XExpression, _) => "x",
        (PlotFieldId::XMin | PlotFieldId::YMin, _) => "min",
        (PlotFieldId::XTickStep | PlotFieldId::YTickStep, _) => "tick",
        (PlotFieldId::XMax | PlotFieldId::YMax, _) => "max",
    }
}
