//! Input controls on the worksheet: drawing them, using them, and the panel
//! with their settings.

use eframe::egui::{self, Color32, Key, Pos2, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo};
use mathcrab_document::{
    ControlKind, ControlRegion, MAX_CONTROL_LABEL_LEN, MAX_CONTROL_ROWS, RegionKind,
    SliderOrientation,
};

use super::chrome::{MenuRow, Tool, paint_icon, segmented, ui_font};
use super::dialogs::{dialog_field, dialog_note};
use super::menus::select_all;
use super::{
    DocRect, DocumentSnapshot, DrawOpPaintStyle, MathcrabApp, Palette, Point,
    StructuralTransaction, doc_point_to_screen, doc_rect_to_screen, layout_to_draw_ops,
    paint_dashed_rect, paint_draw_ops, rich_text_font_family,
};
use crate::control_layout::{
    CONTROL_TEXT_SIZE, ControlInk, ControlPart, ControlShape, FIELD_PAD, layout_control,
};
use crate::control_settings::{
    ChoiceDraft, ControlDraft, DraftField, DraftKind, format_value, read_value,
};
use crate::controls::{
    control_definition, control_title, new_control, set_control, snap_slider_value,
};
use crate::document_regions;
use crate::domain::Size as DisplaySize;
use crate::icons::Icon;
use crate::ribbon_model::InputControlTool;
use crate::view_model::ViewState;

const PANEL_LABEL_WIDTH: f32 = 84.0;
const PANEL_FIELD_WIDTH: f32 = 200.0;
const PANEL_ROW_HEIGHT: f32 = 26.0;

/// What the user did with the controls of a worksheet during one frame.
#[derive(Default)]
pub(super) struct ControlOutput {
    /// New content of a control.
    change: Option<(u64, ControlRegion)>,
    /// Control that was used, which selects its block.
    used: Option<u64>,
    /// Control whose settings were asked for, and the field to start in.
    settings: Option<(u64, DraftField)>,
    /// Right click, which opens the menu of the block.
    pub(super) menu: Option<Pos2>,
}

/// The open settings panel.
#[derive(Debug)]
pub(super) struct ControlPanel {
    id: u64,
    draft: ControlDraft,
    before: DocumentSnapshot,
    /// Field to put the keyboard into on the next frame.
    focus: Option<DraftField>,
    /// A field is being typed in. Its text counts once the field is left.
    typing: bool,
    /// Just opened, so the click that opened it does not close it again.
    fresh: bool,
}

/// Where a control is on the screen.
pub(super) struct ControlPlace<'a> {
    pub(super) id: u64,
    /// Block of the control in worksheet points.
    pub(super) block: DocRect,
    pub(super) view: &'a ViewState,
    pub(super) canvas_min: Pos2,
    /// Visible part of the block.
    pub(super) clip: egui::Rect,
    /// The control can be used.
    pub(super) enabled: bool,
}

impl ControlPlace<'_> {
    fn rect(&self, rect: DocRect) -> egui::Rect {
        let rect = DocRect::new(
            self.block.x + rect.x,
            self.block.y + rect.y,
            rect.width,
            rect.height,
        );
        doc_rect_to_screen(self.view, rect, self.canvas_min)
    }

    fn point(&self, point: Point) -> Pos2 {
        let point = Point {
            x: self.block.x + point.x,
            y: self.block.y + point.y,
        };
        doc_point_to_screen(self.view, point, self.canvas_min)
    }
}

/// Font of labels and values, the same as in text blocks and the PDF.
fn text_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, rich_text_font_family(None, false, false))
}

/// Draw a control and let the pointer and the keyboard use it.
pub(super) fn show_control(
    ui: &mut Ui,
    control: &ControlRegion,
    error: Option<&str>,
    place: &ControlPlace<'_>,
    palette: Palette,
    output: &mut ControlOutput,
) {
    let size = DisplaySize {
        width: place.block.width,
        height: place.block.height,
    };
    let layout = layout_control(control, Some(size));
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(("mathcrab-control", place.id)));
    ui.set_clip_rect(place.clip);
    if !place.enabled {
        ui.disable();
    }
    let painter = ui.painter().clone();
    let zoom = place.view.zoom();
    let ink = if place.enabled {
        palette.ink
    } else {
        palette.disabled_ink
    };
    for (math, is_unit) in [(&layout.name, false), (&layout.unit, true)] {
        let Some(math) = math else { continue };
        let origin = Point {
            x: place.block.x + math.origin.x,
            y: place.block.y + math.origin.y,
        };
        paint_draw_ops(
            &painter,
            place.canvas_min,
            place.view,
            &layout_to_draw_ops(&math.layout, origin),
            palette,
            DrawOpPaintStyle {
                override_color: (!place.enabled).then_some(palette.disabled_ink),
                is_unit: &|_| is_unit,
                embedded_eval: None,
                look: None,
            },
        );
    }
    if let Some(rect) = layout.name_rect {
        let response = ui.interact(place.rect(rect), ui.scope_id().with("name"), Sense::click());
        response.widget_info(|| {
            WidgetInfo::labeled(
                egui::Role::Button,
                true,
                format!("Name of {}", control_title(control)),
            )
        });
        if let Some(empty) = layout.empty_name {
            let rect = place.rect(empty);
            painter.rect_filled(
                rect,
                1.0,
                palette.struct_selection_fill.gamma_multiply(0.35),
            );
            let stroke = Stroke::new(1.0, palette.placeholder_border);
            paint_dashed_rect(&painter, rect, stroke, (2.0 * zoom).clamp(1.5, 3.5));
        }
        if response.clicked() {
            output.settings = Some((place.id, DraftField::Name));
        }
        if response.secondary_clicked() {
            output.menu = response.interact_pointer_pos();
        }
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Change the name and the settings");
    }
    for text in &layout.texts {
        let rect = place.rect(text.rect);
        painter.text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            &text.text,
            text_font((text.size * zoom).max(1.0)),
            if text.muted {
                ink.gamma_multiply(0.65)
            } else {
                ink
            },
        );
    }
    let title = control_title(control);
    for (index, part) in layout.parts.iter().enumerate() {
        let part = PartView {
            control,
            part,
            index,
            place,
            title: &title,
            palette,
        };
        part.show(&mut ui, output);
    }
    if let Some(error) = error {
        painter.text(
            place.point(Point {
                x: 4.0,
                y: place.block.height,
            }),
            egui::Align2::LEFT_BOTTOM,
            error,
            text_font((8.0 * zoom).max(1.0)),
            palette.error,
        );
    }
}

/// One interactive part while it is shown.
struct PartView<'a> {
    control: &'a ControlRegion,
    part: &'a ControlPart,
    index: usize,
    place: &'a ControlPlace<'a>,
    title: &'a str,
    palette: Palette,
}

impl PartView<'_> {
    fn show(&self, ui: &mut Ui, output: &mut ControlOutput) {
        let id = ui.scope_id().with(self.index);
        let (rect, sense) = match self.part {
            ControlPart::Track { rect, .. } => (*rect, Sense::click_and_drag()),
            ControlPart::Check { rect, .. }
            | ControlPart::Choice { rect, .. }
            | ControlPart::Menu { rect, .. } => (*rect, Sense::click()),
            ControlPart::Field { rect, text } => {
                self.paint(ui, None);
                self.show_field(ui, id, *rect, text, output);
                return;
            }
        };
        let response = ui.interact(self.place.rect(rect), id, sense);
        self.paint(ui, Some(&response));
        let next = match self.part {
            ControlPart::Track { vertical, .. } => self.use_track(ui, &response, *vertical),
            ControlPart::Check { checked, .. } => self.use_check(ui, &response, *checked),
            ControlPart::Choice {
                index, selected, ..
            } => self.use_choice(ui, &response, *index, *selected),
            ControlPart::Menu { text, .. } => self.use_menu(ui, &response, text),
            ControlPart::Field { .. } => None,
        };
        if response.secondary_clicked() {
            output.menu = response.interact_pointer_pos();
        } else if response.is_pointer_button_down_on() || response.clicked() {
            output.used = Some(self.place.id);
        }
        output.change(self.place.id, self.control, next);
    }

    /// Draw the part. `response` lights it up under the pointer.
    fn paint(&self, ui: &Ui, response: Option<&egui::Response>) {
        let painter = ui.painter();
        let zoom = self.place.view.zoom();
        let hot = response.is_some_and(|response| response.hovered() || response.dragged());
        let color = |ink: ControlInk| {
            let color = match ink {
                ControlInk::Paper => Color32::WHITE,
                ControlInk::Border if hot => self.palette.active_math_border,
                ControlInk::Border => self.palette.control_border,
                ControlInk::Track => Color32::from_rgb(214, 214, 214),
                ControlInk::Accent => self.palette.active_math_border,
            };
            if self.place.enabled || ink == ControlInk::Paper {
                color
            } else {
                color.gamma_multiply(0.45)
            }
        };
        for shape in self.part.shapes() {
            match shape {
                ControlShape::Box {
                    rect,
                    radius,
                    fill,
                    line,
                } => {
                    let rect = self.place.rect(rect);
                    painter.rect_filled(rect, radius * zoom, color(fill));
                    if let Some(line) = line {
                        let stroke = Stroke::new(1.0, color(line));
                        painter.rect_stroke(rect, radius * zoom, stroke, StrokeKind::Inside);
                    }
                }
                ControlShape::Circle {
                    center,
                    radius,
                    fill,
                    line,
                } => {
                    let stroke = line.map_or(Stroke::NONE, |(ink, width)| {
                        Stroke::new((width * zoom).max(1.0), color(ink))
                    });
                    let center = self.place.point(center);
                    painter.circle(center, radius * zoom, color(fill), stroke);
                }
                ControlShape::Line { points, width, ink } => {
                    let points = points.iter().map(|point| self.place.point(*point));
                    let stroke = Stroke::new(width * zoom, color(ink));
                    painter.add(egui::Shape::line(points.collect(), stroke));
                }
            }
        }
        if let Some(response) = response
            && response.has_focus()
        {
            if let Some(knob) = self.part.knob() {
                let halo = self.palette.focus.gamma_multiply(0.35);
                let stroke = Stroke::new(3.0 * zoom, halo);
                painter.circle_stroke(self.place.point(knob), 7.5 * zoom, stroke);
                return;
            }
            let around = match self.part {
                ControlPart::Check { mark, .. } | ControlPart::Choice { mark, .. } => {
                    self.place.rect(*mark)
                }
                _ => response.rect,
            };
            let stroke = Stroke::new(1.5, self.palette.focus);
            painter.rect_stroke(around.expand(2.0), 4.0, stroke, StrokeKind::Outside);
        }
        if let ControlPart::Menu { .. } = self.part
            && let Some((text, rect)) = self.part.text()
        {
            let rect = self.place.rect(rect);
            let left = rect.left_center() + Vec2::new(FIELD_PAD * zoom, 0.0);
            painter
                .with_clip_rect(rect.intersect(self.place.clip))
                .text(
                    left,
                    egui::Align2::LEFT_CENTER,
                    text,
                    text_font(CONTROL_TEXT_SIZE * zoom),
                    self.palette.ink,
                );
        }
    }

    fn use_track(&self, ui: &Ui, response: &egui::Response, vertical: bool) -> Option<ControlKind> {
        let ControlKind::Slider {
            min,
            max,
            step,
            value,
            ..
        } = &self.control.kind
        else {
            return None;
        };
        response.widget_info(|| WidgetInfo::slider(ui.is_enabled(), *value, self.title));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_min_numeric_value(*min);
            node.set_max_numeric_value(*max);
            node.set_numeric_value_step(*step);
            node.add_action(egui::accesskit::Action::SetValue);
        });
        let snapped = |value: f64| snap_slider_value(*min, *max, *step, value);
        let mut next = None;
        if (response.is_pointer_button_down_on() || response.dragged())
            && ui.input(|input| input.pointer.primary_down())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            response.request_focus();
            let point = self.place.view.screen_to_doc(Point {
                x: pointer.x - self.place.canvas_min.x,
                y: pointer.y - self.place.canvas_min.y,
            });
            let along = self.part.along_track(Point {
                x: point.x - self.place.block.x,
                y: point.y - self.place.block.y,
            })?;
            next = Some(snapped(min + (max - min) * f64::from(along)));
        }
        if response.has_focus() {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                );
            });
            let pressed = |key: Key| {
                ui.input_mut(|input| input.count_and_consume_key(egui::Modifiers::NONE, key) as f64)
            };
            let steps = pressed(Key::ArrowRight) + pressed(Key::ArrowUp)
                - pressed(Key::ArrowLeft)
                - pressed(Key::ArrowDown)
                + 10.0 * (pressed(Key::PageUp) - pressed(Key::PageDown));
            if steps != 0.0 {
                next = Some(snapped(value + steps * step));
            }
            if pressed(Key::Home) > 0.0 {
                next = Some(*min);
            }
            if pressed(Key::End) > 0.0 {
                next = Some(*max);
            }
        }
        ui.input(|input| {
            use egui::accesskit::{Action, ActionData};
            for request in input.accesskit_action_requests(response.id, Action::SetValue) {
                if let Some(ActionData::NumericValue(value)) = request.data {
                    next = Some(snapped(value));
                }
            }
        });
        if ui.is_enabled() {
            let cursor = if vertical {
                egui::CursorIcon::ResizeVertical
            } else {
                egui::CursorIcon::ResizeHorizontal
            };
            response.clone().on_hover_and_drag_cursor(cursor);
        }
        self.with_value(next?)
    }

    /// The control with another number in it.
    fn with_value(&self, next: f64) -> Option<ControlKind> {
        let mut kind = self.control.kind.clone();
        match &mut kind {
            ControlKind::Slider { value, .. } => *value = next,
            ControlKind::TextBox { text, .. } => *text = format_value(next),
            _ => return None,
        }
        Some(kind)
    }

    fn use_check(&self, ui: &Ui, response: &egui::Response, checked: bool) -> Option<ControlKind> {
        response.widget_info(|| {
            WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), checked, self.title)
        });
        let mut kind = self.control.kind.clone();
        if let ControlKind::CheckBox { checked, .. } = &mut kind {
            *checked = !*checked;
        }
        response.clicked().then_some(kind)
    }

    fn use_choice(
        &self,
        ui: &Ui,
        response: &egui::Response,
        index: usize,
        chosen: bool,
    ) -> Option<ControlKind> {
        let mut kind = self.control.kind.clone();
        let ControlKind::RadioButton { options, selected } = &mut kind else {
            return None;
        };
        let label = options.get(index)?.label.as_str();
        response.widget_info(|| {
            WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), chosen, label)
        });
        *selected = index;
        response.clicked().then_some(kind)
    }

    fn use_menu(&self, ui: &Ui, response: &egui::Response, text: &str) -> Option<ControlKind> {
        response.widget_info(|| {
            let mut info = WidgetInfo::new(egui::Role::ComboBox);
            info.enabled = ui.is_enabled();
            info.label = Some(self.title.to_string());
            info.current_text_value = Some(text.to_string());
            info
        });
        let ControlKind::ComboBox { rows, selected } = &self.control.kind else {
            return None;
        };
        let mut chosen = None;
        egui::Popup::menu(response)
            .gap(3.0)
            .style(egui::containers::menu::menu_style)
            .show(|ui| {
                ui.set_min_width(response.rect.width().max(120.0));
                ui.spacing_mut().item_spacing.y = 1.0;
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for (index, row) in rows.iter().enumerate() {
                            let row = MenuRow::choice(&row.label, index == *selected);
                            if ui.add(row).clicked() {
                                chosen = Some(index);
                                ui.close();
                            }
                        }
                    });
            });
        chosen.map(|selected| ControlKind::ComboBox {
            rows: rows.clone(),
            selected,
        })
    }

    /// Field for the exact value. It takes effect with Enter or when the
    /// field is left, like any other block.
    fn show_field(
        &self,
        ui: &mut Ui,
        id: egui::Id,
        rect: DocRect,
        stored: &str,
        output: &mut ControlOutput,
    ) {
        let zoom = self.place.view.zoom();
        let rect = self.place.rect(rect);
        let draft: Option<String> = ui.data(|data| data.get_temp(id));
        let mut text = draft.unwrap_or_else(|| stored.to_string());
        let room = rect.shrink2(Vec2::new(FIELD_PAD * zoom, 0.0));
        let mut field = ui.new_child(egui::UiBuilder::new().max_rect(room));
        field.set_clip_rect(rect.intersect(self.place.clip));
        let response = field.add_sized(
            room.size(),
            egui::TextEdit::singleline(&mut text)
                .id(id.with("text"))
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .font(text_font(CONTROL_TEXT_SIZE * zoom))
                .text_color(self.palette.ink)
                .align(egui::Align2::LEFT_CENTER),
        );
        let is_slider = matches!(self.control.kind, ControlKind::Slider { .. });
        response.widget_info(|| {
            let mut info = WidgetInfo::text_edit(ui.is_enabled(), &text, &text, "");
            info.label = Some(if is_slider {
                format!("Value of {}", self.title)
            } else {
                self.title.to_string()
            });
            info
        });
        let read = self.read(&text);
        if response.gained_focus() {
            select_all(ui, response.id, &text);
            output.used = Some(self.place.id);
        }
        if response.secondary_clicked() {
            output.menu = response.interact_pointer_pos();
        }
        let entered = ui.input(|input| input.key_pressed(Key::Enter));
        let cancelled = ui.input(|input| input.key_pressed(Key::Escape));
        if response.has_focus() {
            ui.data_mut(|data| data.insert_temp(id, text));
        } else if response.lost_focus() && entered && read.is_err() {
            // Keep the text so it can be corrected.
            ui.data_mut(|data| data.insert_temp(id, text));
            response.request_focus();
        } else if response.lost_focus() || response.changed() {
            ui.data_mut(|data| data.remove::<String>(id));
            if !cancelled {
                output.change(self.place.id, self.control, read.clone().ok());
            }
        }
        let line = match &read {
            Err(_) => Stroke::new(1.5, self.palette.error),
            Ok(_) if response.has_focus() => Stroke::new(1.5, self.palette.active_math_border),
            Ok(_) if response.hovered() => Stroke::new(1.0, self.palette.active_math_border),
            Ok(_) => Stroke::NONE,
        };
        ui.painter()
            .rect_stroke(rect, 3.0 * zoom, line, StrokeKind::Inside);
        if let Err(message) = read
            && response.has_focus()
        {
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                id.with("message"),
                egui::PopupAnchor::ParentRect(rect),
            )
            .show(|ui| ui.label(message));
        }
    }

    /// The control with `text` typed into its field, or what is wrong with it.
    fn read(&self, text: &str) -> Result<ControlKind, String> {
        let mut kind = self.control.kind.clone();
        match &mut kind {
            ControlKind::TextBox {
                text: stored,
                as_text: true,
                ..
            } => {
                if text.len() > mathcrab_document::MAX_CONTROL_TEXT_LEN {
                    return Err("The text is too long".to_string());
                }
                *stored = text.to_string();
            }
            ControlKind::TextBox {
                text: stored, unit, ..
            } => {
                let (value, typed) = read_value(text)?;
                *stored = format_value(value);
                if typed.is_some() {
                    *unit = typed;
                }
            }
            ControlKind::Slider {
                min,
                max,
                value,
                unit,
                ..
            } => {
                let (next, typed) = read_value(text)?;
                if !(*min..=*max).contains(&next) {
                    let (min, max) = (format_value(*min), format_value(*max));
                    return Err(format!("Enter a number from {min} to {max}"));
                }
                *value = next;
                if typed.is_some() {
                    *unit = typed;
                }
            }
            _ => {}
        }
        Ok(kind)
    }
}

impl ControlOutput {
    fn change(&mut self, id: u64, control: &ControlRegion, next: Option<ControlKind>) {
        if let Some(kind) = next.filter(|kind| *kind != control.kind) {
            let control = ControlRegion {
                kind,
                ..control.clone()
            };
            self.change = Some((id, control));
        }
    }
}

impl MathcrabApp {
    /// Insert an input control without a name, and ask for one.
    pub fn insert_input_control(&mut self, tool: InputControlTool) -> Option<u64> {
        self.finish_editing();
        self.flush_editor_journal();
        let (page, pos) = self.next_free_insert_position();
        let before = self.capture_snapshot();
        let id = self
            .document
            .worksheet
            .add(pos, RegionKind::Control(new_control(tool)));
        if page > 0 {
            self.document.worksheet.set_region_page(id, page);
        }
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.insertion = None;
        self.settle_new_block(id);
        self.finish_structural("insert input control", before);
        self.status_error = None;
        self.open_control_settings(id, DraftField::Name);
        Some(id)
    }

    /// Show or hide `name :=` of the selected control. Returns `false` when
    /// no control is selected.
    pub fn toggle_selected_control_name(&mut self) -> bool {
        let Some(id) = self.model.selected_region else {
            return false;
        };
        if self.control(id).is_none() {
            return false;
        }
        if self.locked_area_blocks(id) {
            self.status_notice = Some("Area is locked".to_string());
            return true;
        }
        self.finish_editing();
        let before = self.capture_snapshot();
        crate::controls::toggle_control_name(&mut self.document.worksheet, id);
        self.finish_structural("show or hide name", before);
        true
    }

    fn control(&self, id: u64) -> Option<&ControlRegion> {
        match &document_regions::find_region(&self.document.worksheet, id)?.kind {
            RegionKind::Control(control) => Some(control),
            _ => None,
        }
    }

    /// Open the settings of control `id` below its block.
    pub(super) fn open_control_settings(&mut self, id: u64, field: DraftField) -> bool {
        let Some(control) = self.control(id) else {
            return false;
        };
        let draft = ControlDraft::new(control);
        self.close_control_settings();
        if self.locked_area_blocks(id) {
            self.status_notice = Some("Area is locked".to_string());
            return false;
        }
        self.finish_editing();
        self.commit_control_undo();
        self.model.set_selection(Some(id));
        self.pending_region_focus = None;
        self.control_panel = Some(ControlPanel {
            id,
            draft,
            before: self.capture_snapshot(),
            focus: Some(field),
            typing: false,
            fresh: true,
        });
        true
    }

    /// Close the settings. Everything done there is one step for undo.
    pub(super) fn close_control_settings(&mut self) {
        if let Some(panel) = self.control_panel.take() {
            self.finish_structural("change control settings", panel.before);
        }
    }

    /// Apply what was done with the controls and calculate again.
    ///
    /// Changes on one control are one step for undo until the pointer is
    /// released.
    pub(super) fn apply_control_output(&mut self, output: ControlOutput, pointer_down: bool) {
        if let Some(id) = output.used
            && self.selected_ids() != [id]
        {
            self.finish_editing();
            self.model.set_selection(Some(id));
            self.insertion = None;
        }
        if let Some((id, field)) = output.settings {
            self.open_control_settings(id, field);
        }
        if let Some((id, control)) = output.change {
            self.flush_editor_journal();
            if (self.control_edit_before.as_ref()).is_some_and(|(pending, _)| *pending != id) {
                self.commit_control_undo();
            }
            if self.control_edit_before.is_none() {
                self.control_edit_before = Some((id, self.capture_snapshot()));
            }
            self.replace_control(id, control);
        }
        if !pointer_down {
            self.commit_control_undo();
        }
    }

    fn replace_control(&mut self, id: u64, control: ControlRegion) {
        if set_control(&mut self.document.worksheet, id, control) {
            self.document.mark_dirty();
            self.structure_revision = self.structure_revision.wrapping_add(1);
            self.sync_sheet_if_needed();
        }
    }

    /// Close the settings and finish what is being dragged.
    pub(super) fn finish_control_edits(&mut self) {
        self.close_control_settings();
        self.commit_control_undo();
    }

    /// Finish the pending change of a control as one step for undo.
    fn commit_control_undo(&mut self) {
        let Some((_, before)) = self.control_edit_before.take() else {
            return;
        };
        let after = self.capture_snapshot();
        if before.worksheet == after.worksheet && before.editor == after.editor {
            return;
        }
        self.history.record_structural(StructuralTransaction {
            label: "adjust input control".to_string(),
            before,
            after,
        });
        self.history.break_coalescing();
    }

    /// Show the open settings panel, and the button that opens it beside a
    /// selected control.
    pub(super) fn show_control_settings(&mut self, ui: &Ui, canvas_rect: egui::Rect) {
        let id = match (&self.control_panel, self.selected_ids()) {
            (Some(panel), _) => panel.id,
            (None, ids) if ids.len() == 1 => ids[0],
            _ => return,
        };
        let block = (self.control(id).is_some())
            .then(|| self.sheet.document_region(id))
            .flatten()
            .map(|region| {
                let rect = self.sheet.document_region_rect(region);
                doc_rect_to_screen(&self.model.view, rect, canvas_rect.min)
            });
        let Some(block) = block else {
            self.close_control_settings();
            return;
        };
        if self.control_panel.is_none() {
            if block.intersects(canvas_rect) && self.settings_button(ui, block, canvas_rect) {
                self.open_control_settings(id, DraftField::Name);
            }
            return;
        }
        let Some(control) = self.control(id).cloned() else {
            return;
        };
        let Some(panel) = &mut self.control_panel else {
            return;
        };
        let mut done = false;
        let shown = egui::Popup::new(
            egui::Id::unique("mathcrab-control-settings"),
            ui.ctx().clone(),
            block,
            ui.layer_id(),
        )
        .open(true)
        .gap(10.0)
        .kind(egui::PopupKind::Popup)
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .show(|ui| {
            ui.set_max_width(420.0);
            egui::Frame::NONE
                .inner_margin(8.0)
                .show(ui, |ui| done = panel.show(ui, &control));
        });
        let fresh = std::mem::take(&mut panel.fresh);
        let outside = shown.is_some_and(|shown| {
            ui.input(|input| {
                input.pointer.any_pressed()
                    && (input.pointer.interact_pos())
                        .is_some_and(|pointer| !shown.response.rect.contains(pointer))
            })
        });
        let escape = ui.input(|input| input.key_pressed(Key::Escape));
        let close = done || (outside && !fresh);
        // Escape drops what is being typed.
        let settled = close || !(panel.typing || escape);
        if let Some(next) = (panel.draft.apply(&control).ok()).filter(|_| settled) {
            self.replace_control(id, next);
        }
        if close || escape {
            self.close_control_settings();
        }
    }

    fn settings_button(&self, ui: &Ui, block: egui::Rect, canvas_rect: egui::Rect) -> bool {
        let palette = Palette::for_theme(ui.visuals().dark_mode);
        // On the outline, where it covers neither the block nor its neighbours.
        let at = Pos2::new(block.right() - 16.0, block.top() - 2.0);
        let rect = egui::Rect::from_center_size(at, Vec2::new(26.0, 20.0));
        if !canvas_rect.contains_rect(rect) || self.any_dialog_open() {
            return false;
        }
        let id = egui::Id::unique("mathcrab-control-settings-button");
        let response = ui.interact(rect, id, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, "Control settings"));
        let fill = if response.hovered() {
            palette.tool_hover
        } else {
            palette.chrome_raised
        };
        let border = Stroke::new(1.0, palette.selection_border);
        let painter = ui.painter();
        painter.rect(rect, 5.0, fill, border, StrokeKind::Inside);
        let (ink, accent) = (palette.icon_ink, palette.icon_accent);
        paint_icon(painter, Icon::Preferences, rect.center(), ink, accent);
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Settings (Enter)")
            .clicked()
    }
}

/// Fields of the panel: which one is wrong, and which one gets the keyboard.
struct Fields {
    wrong: Option<DraftField>,
    focus: Option<DraftField>,
    /// A field is being typed in, so its text may not be complete yet.
    typing: std::cell::Cell<bool>,
}

impl Fields {
    fn show(&self, ui: &mut Ui, field: DraftField, name: &str, text: &mut String, width: f32) {
        let hint = match field {
            DraftField::Label => "Optional",
            DraftField::Unit | DraftField::ChoiceUnit(_) => "None",
            _ => "",
        };
        let palette = Palette::for_theme(ui.visuals().dark_mode);
        let response = dialog_field(ui, text, hint, width);
        if text.len() > MAX_CONTROL_LABEL_LEN {
            let mut end = MAX_CONTROL_LABEL_LEN;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        response.widget_info(|| {
            let mut info = WidgetInfo::text_edit(true, &*text, &*text, hint);
            info.label = Some(name.to_string());
            info
        });
        if self.focus == Some(field) {
            response.request_focus();
        }
        if response.has_focus() {
            self.typing.set(true);
        }
        if response.gained_focus() || self.focus == Some(field) {
            select_all(ui, response.id, text);
        }
        if self.wrong == Some(field) {
            let stroke = Stroke::new(1.5, palette.error);
            ui.painter()
                .rect_stroke(response.rect, 5.0, stroke, StrokeKind::Inside);
        }
    }
}

/// Row of the panel; everything in it starts at the same height.
fn line(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let size = Vec2::new(0.0, PANEL_ROW_HEIGHT);
    let layout = egui::Layout::left_to_right(egui::Align::Min);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_min_height(PANEL_ROW_HEIGHT);
        content(ui);
    });
}

/// Row of the panel: a name on the left and its setting on the right.
fn panel_row(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    line(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let size = Vec2::new(PANEL_LABEL_WIDTH, PANEL_ROW_HEIGHT);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            name,
            ui_font(13.0),
            palette.chrome_ink,
        );
        content(ui);
    });
}

/// Two exclusive settings beside each other.
fn panel_switch<T: Copy + PartialEq>(ui: &mut Ui, current: &mut T, choices: [(&str, T); 2]) {
    segmented(ui, |ui| {
        for (name, value) in choices {
            let tool = Tool::text(name).selected(*current == value);
            if ui.add(tool).clicked() {
                *current = value;
            }
        }
    });
}

impl ControlPanel {
    /// Show the settings. Returns whether the user is done with them.
    /// `self.typing` tells afterwards whether a field is still being typed in.
    fn show(&mut self, ui: &mut Ui, control: &ControlRegion) -> bool {
        let palette = Palette::for_theme(ui.visuals().dark_mode);
        let problem = self.draft.apply(control).err();
        let fields = Fields {
            wrong: problem.as_ref().map(|(field, _)| *field),
            focus: self.focus.take(),
            typing: std::cell::Cell::new(false),
        };
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.label(
            egui::RichText::new(kind_name(control))
                .font(ui_font(15.0))
                .color(palette.chrome_ink),
        );
        let ControlDraft {
            name,
            label,
            unit,
            kind,
        } = &mut self.draft;
        let wide = PANEL_FIELD_WIDTH;
        panel_row(ui, "Name", |ui| {
            fields.show(ui, DraftField::Name, "Name", name, wide);
        });
        panel_row(ui, "Label", |ui| {
            fields.show(ui, DraftField::Label, "Label", label, wide);
        });
        let mut unit_row = |ui: &mut Ui| {
            panel_row(ui, "Unit", |ui| {
                fields.show(ui, DraftField::Unit, "Unit", unit, wide);
            });
        };
        match kind {
            DraftKind::Slider {
                min,
                max,
                step,
                orientation,
            } => {
                for (field, title, text) in [
                    (DraftField::Min, "Minimum", min),
                    (DraftField::Max, "Maximum", max),
                    (DraftField::Step, "Step", step),
                ] {
                    panel_row(ui, title, |ui| fields.show(ui, field, title, text, wide));
                }
                unit_row(ui);
                panel_row(ui, "Direction", |ui| {
                    let choices = [
                        ("Horizontal", SliderOrientation::Horizontal),
                        ("Vertical", SliderOrientation::Vertical),
                    ];
                    panel_switch(ui, orientation, choices);
                });
            }
            DraftKind::CheckBox { as_number, on, off } => {
                panel_row(ui, "Result", |ui| {
                    panel_switch(ui, as_number, [("Number", true), ("True or false", false)]);
                });
                if *as_number {
                    for (field, title, text) in [
                        (DraftField::On, "Checked", on),
                        (DraftField::Off, "Unchecked", off),
                    ] {
                        panel_row(ui, title, |ui| fields.show(ui, field, title, text, wide));
                    }
                    unit_row(ui);
                }
            }
            DraftKind::TextBox { as_text } => {
                panel_row(ui, "Result", |ui| {
                    panel_switch(ui, as_text, [("Number", false), ("Text", true)]);
                });
                if !*as_text {
                    unit_row(ui);
                }
            }
            DraftKind::Choices(choices) => show_choices(ui, choices, &fields),
        }
        // The key that opened the panel does not close it again.
        let mut done = !self.fresh && ui.input(|input| input.key_pressed(Key::Enter));
        let panel_width = ui.min_rect().width();
        ui.horizontal(|ui| {
            // The line is always there, so nothing moves when it changes.
            let width = panel_width - 64.0 - ui.spacing().item_spacing.x;
            let size = Vec2::new(width, 34.0);
            ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_min_size(size);
                match &problem {
                    Some((_, message)) => {
                        let text = egui::RichText::new(message).font(ui_font(12.0));
                        ui.label(text.color(palette.status_error));
                    }
                    None if control.variable.is_empty() => {
                        dialog_note(ui, "Give it a name to use its value in math.");
                    }
                    None => {
                        let shown = control_definition(control);
                        dialog_note(ui, &shown.map_or_else(|error| error, |(text, _)| text));
                    }
                }
            });
            done |= (ui.add(Tool::text("Done").primary().dialog().min_width(64.0)))
                .on_hover_text("Close the settings (Enter)")
                .clicked();
        });
        self.typing = fields.typing.get();
        // A mistake keeps the panel open until it is corrected.
        done && problem.is_none()
    }
}

fn kind_name(control: &ControlRegion) -> &'static str {
    match control.kind {
        ControlKind::Slider { .. } => InputControlTool::Slider,
        ControlKind::CheckBox { .. } => InputControlTool::CheckBox,
        ControlKind::ComboBox { .. } => InputControlTool::ComboBox,
        ControlKind::TextBox { .. } => InputControlTool::TextBox,
        ControlKind::RadioButton { .. } => InputControlTool::RadioButton,
    }
    .label()
}

/// The choices as rows with a text, a value and a unit.
fn show_choices(ui: &mut Ui, choices: &mut Vec<ChoiceDraft>, fields: &Fields) {
    const WIDTHS: [f32; 3] = [150.0, 64.0, 64.0];
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (title, width) in ["Choice", "Value", "Unit"].into_iter().zip(WIDTHS) {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 14.0), Sense::hover());
            ui.painter().text(
                rect.left_center(),
                egui::Align2::LEFT_CENTER,
                title,
                ui_font(12.0),
                palette.chrome_muted,
            );
        }
    });
    let count = choices.len();
    let mut moved = None;
    let mut removed = None;
    egui::ScrollArea::vertical()
        .max_height(230.0)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(4.0);
            for (at, choice) in choices.iter_mut().enumerate() {
                line(ui, |ui| {
                    let number = at + 1;
                    for ((field, title, text), width) in [
                        (
                            DraftField::ChoiceLabel(at),
                            format!("Choice {number}"),
                            &mut choice.label,
                        ),
                        (
                            DraftField::ChoiceValue(at),
                            format!("Value {number}"),
                            &mut choice.value,
                        ),
                        (
                            DraftField::ChoiceUnit(at),
                            format!("Unit {number}"),
                            &mut choice.unit,
                        ),
                    ]
                    .into_iter()
                    .zip(WIDTHS)
                    {
                        fields.show(ui, field, &title, text, width);
                    }
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let tool = |ui: &mut Ui, icon, enabled, name: &str| {
                        let tool = Tool::new(icon, format!("{name} {number}"));
                        ui.add(tool.icon_only().enabled(enabled))
                            .on_hover_text(name.trim_end_matches(" choice"))
                            .clicked()
                    };
                    if tool(ui, Icon::MoveUp, at > 0, "Move up choice") {
                        moved = Some((at, at - 1));
                    }
                    if tool(ui, Icon::MoveDown, at + 1 < count, "Move down choice") {
                        moved = Some((at, at + 1));
                    }
                    if tool(ui, Icon::Close, count > 1, "Remove choice") {
                        removed = Some(at);
                    }
                });
            }
        });
    if let Some((from, to)) = moved {
        choices.swap(from, to);
    }
    if let Some(at) = removed {
        choices.remove(at);
    }
    let add = Tool::new(Icon::Plus, "Add choice").enabled(count < MAX_CONTROL_ROWS);
    if ui.add(add).clicked() {
        choices.push(ChoiceDraft {
            label: format!("Option {}", count + 1),
            value: (count + 1).to_string(),
            unit: choices
                .last()
                .map_or_else(String::new, |last| last.unit.clone()),
            selected: false,
        });
    }
}
