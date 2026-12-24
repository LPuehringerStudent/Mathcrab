//! Shared look of the dialogs: one frame, one title, one row of buttons.
//!
//! A dialog names what it is about in its title, groups its settings under
//! short headings, and ends with a row of buttons: extras on the left, then
//! Cancel and the one primary action on the right.

use eframe::egui::{self, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo};

use super::Palette;
use super::chrome::{TOOL_HEIGHT, Tool, tool_check, ui_font};

const MARGIN: f32 = 22.0;

/// Show a modal dialog `width` points wide inside its margins.
pub(super) fn dialog<R>(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    width: f32,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    let palette = Palette::for_theme(ctx.global_style().visuals.dark_mode);
    let frame = egui::Frame::popup(&ctx.global_style())
        .fill(palette.chrome_raised)
        .stroke(Stroke::new(1.0, palette.edge))
        .corner_radius(12.0)
        .inner_margin(MARGIN);
    egui::Modal::new(egui::Id::unique(id))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.label(
                egui::RichText::new(title)
                    .font(ui_font(18.0))
                    .color(palette.chrome_ink),
            );
            ui.add_space(12.0);
            content(ui)
        })
        .inner
}

/// Heading of a group of settings.
pub(super) fn dialog_heading(ui: &mut Ui, title: &str) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    ui.label(
        egui::RichText::new(title)
            .font(ui_font(12.0))
            .color(palette.chrome_muted),
    );
    ui.add_space(1.0);
}

/// Check box whose mark lines up with the headings.
pub(super) fn dialog_check(ui: &mut Ui, checked: &mut bool, label: &str) {
    // The mark sits this far inside the area that lights up when hovered.
    const INSET: f32 = 6.5;
    let size = Vec2::new(ui.available_width(), TOOL_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let rect = rect.with_min_x(rect.min.x - INSET);
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    tool_check(&mut row, true, checked, label);
}

/// Last row of a dialog: `extras` on the left; Cancel and `action` on the
/// right. Returns whether the action, and whether Cancel, was clicked.
pub(super) fn dialog_buttons(
    ui: &mut Ui,
    action: &str,
    hint: &str,
    extras: impl FnOnce(&mut Ui),
) -> (bool, bool) {
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        extras(ui);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let action = Tool::text(action).primary().dialog().min_width(92.0);
            let apply = ui.add(action).on_hover_text(hint).clicked();
            let cancel = Tool::text("Cancel").dialog().min_width(92.0);
            let cancel = ui
                .add(cancel)
                .on_hover_text("Close without changing anything (Esc)")
                .clicked();
            (apply, cancel)
        })
        .inner
    })
    .inner
}

/// One of several choices that are all visible: a picture or value drawn by
/// `paint` in the ink it is given, and the name below or beside it.
pub(super) fn choice_tile(
    ui: &mut Ui,
    size: Vec2,
    selected: bool,
    name: &str,
    paint: impl FnOnce(&egui::Painter, Rect, &Palette, egui::Color32),
) -> Response {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, selected, name));
    let fill = if selected {
        palette.tool_selected
    } else if response.hovered() {
        palette.tool_hover
    } else {
        palette.field
    };
    let border = if response.has_focus() {
        Stroke::new(1.5, palette.focus)
    } else if selected {
        Stroke::new(1.0, palette.icon_accent)
    } else {
        Stroke::new(1.0, palette.field_border)
    };
    let painter = ui.painter();
    painter.rect(rect, 6.0, fill, border, StrokeKind::Inside);
    let ink = if selected {
        palette.accent_text
    } else {
        palette.chrome_ink
    };
    paint(painter, rect, &palette, ink);
    response
}

/// Name with a smaller second line, centred in `rect`.
pub(super) fn paint_two_lines(
    painter: &egui::Painter,
    rect: Rect,
    (name, ink): (&str, egui::Color32),
    (detail, muted): (&str, egui::Color32),
) {
    let center = rect.center();
    let at = |dy: f32| Pos2::new(center.x, center.y + dy);
    painter.text(
        at(-7.0),
        egui::Align2::CENTER_CENTER,
        name,
        ui_font(12.5),
        ink,
    );
    painter.text(
        at(8.0),
        egui::Align2::CENTER_CENTER,
        detail,
        ui_font(10.5),
        muted,
    );
}

/// Explanation in small, quiet letters.
pub(super) fn dialog_note(ui: &mut Ui, text: &str) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    ui.label(
        egui::RichText::new(text)
            .font(ui_font(12.0))
            .color(palette.chrome_muted),
    );
}

/// One-line text field with a border, `width` points wide.
pub(super) fn dialog_field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let edit = egui::TextEdit::singleline(text)
        .hint_text(hint)
        .font(ui_font(13.0))
        .text_color(palette.chrome_ink)
        .background_color(palette.field)
        .margin(egui::Margin::symmetric(8, 5));
    let size = Vec2::new(width, TOOL_HEIGHT);
    let response = ui.add_sized(size, edit);
    let border = if response.has_focus() {
        Stroke::new(1.5, palette.focus)
    } else {
        Stroke::new(1.0, palette.field_border)
    };
    let painter = ui.painter();
    painter.rect_stroke(response.rect, 5.0, border, StrokeKind::Inside);
    response
}

/// Box with rows to choose from. More rows than fit in `height` scroll.
pub(super) fn dialog_list(ui: &mut Ui, width: f32, height: f32, rows: impl FnOnce(&mut Ui)) {
    const MARGIN: f32 = 4.0;
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let frame = egui::Frame::new()
        .fill(palette.field)
        .stroke(Stroke::new(1.0, palette.field_border))
        .corner_radius(5.0)
        .inner_margin(MARGIN);
    frame.show(ui, |ui| {
        ui.set_width(width - 2.0 * MARGIN - 2.0);
        egui::ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    ui.set_min_width(ui.available_width());
                    rows(ui);
                });
            });
    });
}

/// Last row of a dialog that only shows something. Returns whether Close was
/// clicked; `focus` puts the keyboard on it.
pub(super) fn dialog_close(ui: &mut Ui, focus: bool) -> bool {
    ui.add_space(14.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let close = Tool::text("Close").primary().dialog().min_width(92.0);
        let close = ui.add(close).on_hover_text("Close (Esc)");
        if focus {
            close.request_focus();
        }
        close.clicked()
    })
    .inner
}
