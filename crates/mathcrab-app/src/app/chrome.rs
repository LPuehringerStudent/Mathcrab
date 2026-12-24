//! Widgets for Mathcrab's top chrome: the document tab strip, the command bar
//! and the Ribbon.
//!
//! Everything here is painted from [`Palette`] tokens and the vector
//! [`Icon`] set, so both themes and all densities share one look.

use std::borrow::Cow;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontId, Galley, Pos2, Rect, Response, Sense, Stroke, StrokeKind,
    Ui, Vec2, Widget, WidgetInfo,
};

use super::{Palette, UI_FONT_FAMILY};
use crate::icons::{GRID, Icon, STROKE, Shape};

/// Height of the document tab strip.
pub(super) const TAB_STRIP_HEIGHT: f32 = 34.0;
/// Height of the command bar holding File, history, Ribbon tabs and Calculate.
pub(super) const COMMAND_BAR_HEIGHT: f32 = 36.0;
/// Height of one Ribbon control.
pub(super) const TOOL_HEIGHT: f32 = 22.0;
/// Height of a large Ribbon button: three rows of small controls.
pub(super) const LARGE_TOOL_HEIGHT: f32 = TOOL_HEIGHT * 3.0;
/// Font size of Ribbon controls.
pub(super) const TOOL_FONT_SIZE: f32 = 12.0;
/// Height of the buttons that finish a dialog or a menu.
pub(super) const DIALOG_BUTTON_HEIGHT: f32 = 30.0;
/// Font size of command-bar controls and tabs.
pub(super) const BAR_FONT_SIZE: f32 = 12.5;

const TOOL_RADIUS: u8 = 6;
const ICON_GAP: f32 = 6.0;
const CHEVRON_WIDTH: f32 = 11.0;

/// UI font (Inter) at `size`.
pub(super) fn ui_font(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name(UI_FONT_FAMILY.into()))
}

fn palette(ui: &Ui) -> Palette {
    Palette::for_theme(ui.visuals().dark_mode)
}

/// Scale of the icons on large Ribbon buttons (32 pt).
const LARGE_ICON: f32 = 2.0;

/// Paint `icon` centred on `center` at its native 16 pt size.
pub(super) fn paint_icon(
    painter: &egui::Painter,
    icon: Icon,
    center: Pos2,
    ink: Color32,
    accent: Color32,
) {
    paint_icon_scaled(painter, icon, center, 1.0, ink, accent);
}

/// Paint `icon` in the size used on large Ribbon buttons.
pub(super) fn paint_large_icon(
    painter: &egui::Painter,
    icon: Icon,
    center: Pos2,
    ink: Color32,
    accent: Color32,
) {
    paint_icon_scaled(painter, icon, center, LARGE_ICON, ink, accent);
}

/// Paint `icon` enlarged by `scale`. Strokes grow more slowly than the shape,
/// so large icons stay light.
fn paint_icon_scaled(
    painter: &egui::Painter,
    icon: Icon,
    center: Pos2,
    scale: f32,
    ink: Color32,
    accent: Color32,
) {
    let width = STROKE + (scale - 1.0) * 0.55;
    // Snap the grid origin to whole pixels so half-pixel strokes stay crisp.
    let ppp = painter.pixels_per_point();
    let snap = |value: f32| (value * ppp).round() / ppp;
    let origin = Vec2::new(
        snap(center.x - GRID * scale / 2.0),
        snap(center.y - GRID * scale / 2.0),
    );
    let at = |(x, y): (f32, f32)| Pos2::new(origin.x + x * scale, origin.y + y * scale);
    for mark in icon.marks() {
        let color = if mark.accent { accent } else { ink };
        let stroke = Stroke::new(width, color);
        match mark.shape {
            Shape::Line(_) | Shape::Arc(..) => {
                let points: Vec<Pos2> = mark.shape.outline().into_iter().map(at).collect();
                // Round the caps, which epaint cuts square. Dimmed icons skip
                // this: overlapping translucent shapes would show as dots.
                let caps = [points.first(), points.last()];
                let opaque = painter.opacity() >= 1.0;
                for end in caps.into_iter().flatten().filter(|_| opaque) {
                    painter.circle_filled(*end, width / 2.0, color);
                }
                painter.add(egui::Shape::line(points, stroke));
            }
            Shape::Loop(points) => {
                let points = points.iter().copied().map(at).collect();
                painter.add(egui::Shape::closed_line(points, stroke));
            }
            Shape::Fill(points) => {
                let points = points.iter().copied().map(at).collect();
                painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
            }
            Shape::Rect(x0, y0, x1, y1, radius) => {
                let rect = Rect::from_min_max(at((x0, y0)), at((x1, y1)));
                painter.rect_stroke(rect, radius * scale, stroke, StrokeKind::Middle);
            }
            Shape::Circle(x, y, radius) => {
                painter.circle_stroke(at((x, y)), radius * scale, stroke);
            }
            Shape::Dot(x, y, radius) => {
                painter.circle_filled(at((x, y)), radius * scale, color);
            }
        }
    }
}

fn paint_chevron(painter: &egui::Painter, center: Pos2, color: Color32) {
    painter.add(egui::Shape::line(
        vec![
            center + Vec2::new(-2.75, -1.25),
            center + Vec2::new(0.0, 1.5),
            center + Vec2::new(2.75, -1.25),
        ],
        Stroke::new(1.2, color),
    ));
}

fn paint_focus_ring(ui: &Ui, response: &Response, rect: Rect, palette: &Palette) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            TOOL_RADIUS,
            Stroke::new(1.5, palette.focus),
            StrokeKind::Inside,
        );
    }
}

/// Visual weight of a [`Tool`].
#[derive(Debug, Clone, Copy, PartialEq)]
enum Look {
    /// Transparent until hovered.
    Quiet,
    /// Solid brand fill: the one primary action of the window.
    Primary,
    /// Icon above a label of up to two lines: a main command of the Ribbon.
    Large,
    /// Bordered box of a fixed width that shows the current choice of a menu.
    Field(f32),
}

/// A flat icon/label button used across the command bar and the Ribbon.
///
/// The accessible name never changes with the visual density: hiding a label
/// only affects painting.
#[derive(Debug, Clone)]
pub(super) struct Tool<'a> {
    name: Cow<'a, str>,
    text: Option<Cow<'a, str>>,
    icon: Option<Icon>,
    icon_accent: Option<Color32>,
    ink: Option<Color32>,
    show_text: bool,
    selected: bool,
    enabled: bool,
    menu: bool,
    look: Look,
    keycap: Option<&'static str>,
    font_size: f32,
    min_width: f32,
    dialog: bool,
}

impl<'a> Tool<'a> {
    /// Labelled button without an icon.
    pub(super) fn text(name: impl Into<Cow<'a, str>>) -> Self {
        Self {
            name: name.into(),
            text: None,
            icon: None,
            icon_accent: None,
            ink: None,
            show_text: true,
            selected: false,
            enabled: true,
            menu: false,
            look: Look::Quiet,
            keycap: None,
            font_size: TOOL_FONT_SIZE,
            min_width: 0.0,
            dialog: false,
        }
    }

    /// Button with an icon in front of its label.
    pub(super) fn new(icon: Icon, name: impl Into<Cow<'a, str>>) -> Self {
        Self {
            icon: Some(icon),
            ..Self::text(name)
        }
    }

    /// Visible text when it differs from the accessible name.
    pub(super) fn caption(mut self, text: impl Into<Cow<'a, str>>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// Hide the label (the accessible name and tooltip keep it).
    pub(super) fn icon_only(self) -> Self {
        self.labelled(false)
    }

    /// Choose whether the label is painted next to the icon.
    pub(super) fn labelled(mut self, show: bool) -> Self {
        self.show_text = show || self.icon.is_none();
        self
    }

    /// Paint as the active state of a toggle.
    pub(super) fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Enable or disable interaction.
    pub(super) fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Paint as the window's primary action.
    pub(super) fn primary(mut self) -> Self {
        self.look = Look::Primary;
        self
    }

    /// Paint as a main command: a large icon above the label. A line break in
    /// the caption splits long labels.
    pub(super) fn large(mut self) -> Self {
        self.look = Look::Large;
        self
    }

    /// Paint as a field of `width` that shows the current choice.
    pub(super) fn field(mut self, width: f32) -> Self {
        self.look = Look::Field(width);
        self
    }

    /// Reserve at least `width`, so that stacked choices have equal edges.
    pub(super) fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    /// Append a small key hint such as `F5`.
    pub(super) fn keycap(mut self, key: &'static str) -> Self {
        self.keycap = Some(key);
        self
    }

    /// Use the slightly larger command-bar type.
    pub(super) fn bar(mut self) -> Self {
        self.font_size = BAR_FONT_SIZE;
        self
    }

    /// Override the accent colour of the icon (e.g. to preview a colour).
    pub(super) fn icon_accent(mut self, color: Option<Color32>) -> Self {
        self.icon_accent = color;
        self
    }

    /// Paint the label in `color`, for a state that needs attention.
    pub(super) fn ink(mut self, color: Color32) -> Self {
        self.ink = Some(color);
        self
    }

    /// Taller button that finishes a dialog or a menu; outlined unless it is
    /// the [primary](Self::primary) one.
    pub(super) fn dialog(mut self) -> Self {
        self.dialog = true;
        self.font_size = BAR_FONT_SIZE;
        self
    }

    /// Width this button will occupy in `ui`.
    pub(super) fn width(&self, ui: &Ui) -> f32 {
        self.measure(ui).width
    }

    fn measure(&self, ui: &Ui) -> ToolLayout {
        let layout = |text: &str, size: f32| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), ui_font(size), Color32::PLACEHOLDER)
        };
        let label = self
            .show_text
            .then(|| layout(self.text.as_ref().unwrap_or(&self.name), self.font_size));
        let keycap = self.keycap.map(|key| layout(key, 10.0));
        let icon_only = label.is_none() && keycap.is_none();
        let padding = match (self.dialog, icon_only) {
            (true, _) => 16.0,
            (false, true) => 5.0,
            (false, false) => 7.0,
        };
        let mut width = padding * 2.0;
        if self.icon.is_some() {
            width += GRID;
            if !icon_only {
                width += ICON_GAP;
            }
        }
        if let Some(label) = &label {
            width += label.size().x;
        }
        if self.menu {
            width += CHEVRON_WIDTH;
        }
        if let Some(keycap) = &keycap {
            width += keycap.size().x + 10.0;
            if label.is_some() {
                width += ICON_GAP;
            }
        }
        if let Look::Field(field_width) = self.look {
            width = field_width;
        }
        let full_width = width.max(self.min_width).ceil();
        ToolLayout {
            label,
            keycap,
            // The content of a stretched dialog button is centred.
            padding: if self.dialog {
                padding + (full_width - width) / 2.0
            } else {
                padding
            },
            width: full_width,
        }
    }

    /// Paint the large variant of the button.
    fn paint_large(self, ui: &mut Ui) -> Response {
        const LINE: f32 = 14.0;
        let palette = palette(ui);
        let text = self.text.as_ref().unwrap_or(&self.name).to_string();
        let lines: Vec<Arc<Galley>> = text
            .lines()
            .map(|line| {
                ui.painter().layout_no_wrap(
                    line.to_owned(),
                    ui_font(TOOL_FONT_SIZE),
                    Color32::PLACEHOLDER,
                )
            })
            .collect();
        // With two lines the menu arrow follows the second one.
        let arrow_beside = self.menu && lines.len() > 1;
        let text_width = lines.iter().enumerate().fold(0.0_f32, |width, (i, line)| {
            let arrow = if arrow_beside && i > 0 { 12.0 } else { 0.0 };
            width.max(line.size().x + arrow)
        });
        let width = (text_width + 12.0).max(52.0).ceil();
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(width, LARGE_TOOL_HEIGHT), Sense::click());
        let enabled = ui.is_enabled();
        response.widget_info(|| {
            WidgetInfo::selected(egui::Role::Button, enabled, self.selected, &self.name)
        });
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let open = self.menu
            && egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
        let active = self.selected || open;
        let fill = if response.is_pointer_button_down_on() {
            palette.tool_pressed
        } else if active {
            palette.tool_selected
        } else if response.hovered() || response.has_focus() {
            palette.tool_hover
        } else {
            Color32::TRANSPARENT
        };
        let painter = ui.painter();
        painter.rect_filled(rect, TOOL_RADIUS, fill);
        let (ink, icon_ink) = if active {
            (palette.accent_text, palette.accent_text)
        } else {
            (palette.chrome_ink, palette.icon_ink)
        };
        if let Some(icon) = self.icon {
            let center = Pos2::new(rect.center().x, rect.top() + 20.0);
            let accent = self.icon_accent.unwrap_or(palette.icon_accent);
            paint_large_icon(painter, icon, center, icon_ink, accent);
        }
        let count = lines.len();
        for (index, line) in lines.into_iter().enumerate() {
            let y = rect.top() + 37.0 + index as f32 * (LINE - 1.0);
            let beside = arrow_beside && index + 1 == count;
            let shift = if beside { 6.0 } else { 0.0 };
            let size = line.size();
            let pos = Pos2::new(rect.center().x - size.x / 2.0 - shift, y);
            painter.galley_with_override_text_color(pos, line, ink);
            if beside {
                let center = Pos2::new(pos.x + size.x + 8.0, y + LINE / 2.0 + 1.0);
                paint_chevron(painter, center, palette.chrome_muted);
            }
        }
        if self.menu && !arrow_beside {
            let center = Pos2::new(rect.center().x, rect.bottom() - 7.0);
            paint_chevron(painter, center, palette.chrome_muted);
        }
        paint_focus_ring(ui, &response, rect, &palette);
        response
    }

    fn paint(self, ui: &mut Ui) -> Response {
        if self.look == Look::Large {
            return self.paint_large(ui);
        }
        let layout = self.measure(ui);
        let height = if self.dialog {
            DIALOG_BUTTON_HEIGHT
        } else {
            TOOL_HEIGHT
        };
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(layout.width, height), Sense::click());
        let enabled = ui.is_enabled();
        response.widget_info(|| {
            WidgetInfo::selected(egui::Role::Button, enabled, self.selected, &self.name)
        });
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let palette = palette(ui);
        let open = self.menu
            && egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
        let pressed = response.is_pointer_button_down_on();
        let hovered = response.hovered() || response.has_focus();
        let primary = self.look == Look::Primary;
        let fill = match (primary, pressed, hovered) {
            (true, true, _) => palette.accent_solid_pressed,
            (true, false, true) => palette.accent_solid_hover,
            (true, false, false) => palette.accent_solid,
            (false, true, _) => palette.tool_pressed,
            (false, false, _) if self.selected || open => palette.tool_selected,
            (false, false, true) => palette.tool_hover,
            (false, false, false) => Color32::TRANSPARENT,
        };
        let ink = if primary {
            palette.accent_solid_ink
        } else if self.selected || open {
            palette.accent_text
        } else {
            self.ink.unwrap_or(palette.chrome_ink)
        };
        let accent = if primary {
            ink
        } else {
            self.icon_accent.unwrap_or(palette.icon_accent)
        };
        let painter = ui.painter();
        if let Look::Field(_) = self.look {
            let border = if open || hovered {
                palette.icon_accent
            } else {
                palette.field_border
            };
            painter.rect(
                rect.shrink2(Vec2::new(0.0, 1.0)),
                4.0,
                palette.field,
                Stroke::new(1.0, border),
                StrokeKind::Inside,
            );
        } else {
            painter.rect_filled(rect, TOOL_RADIUS, fill);
            if self.dialog && !primary {
                let border = Stroke::new(1.0, palette.field_border);
                painter.rect_stroke(rect, TOOL_RADIUS, border, StrokeKind::Inside);
            }
        }
        let mut x = rect.left() + layout.padding;
        let center_y = rect.center().y;
        if let Some(icon) = self.icon {
            let center = Pos2::new(x + GRID / 2.0, center_y);
            let icon_ink = if primary || self.selected || open {
                ink
            } else {
                palette.icon_ink
            };
            paint_icon(painter, icon, center, icon_ink, accent);
            x += GRID + ICON_GAP;
        }
        if let Some(label) = layout.label {
            let width = label.size().x;
            let y = center_y - label.size().y / 2.0;
            painter.galley_with_override_text_color(Pos2::new(x, y), label, ink);
            x += width + ICON_GAP;
        }
        if let Some(keycap) = layout.keycap {
            let size = Vec2::new(keycap.size().x + 10.0, 15.0);
            let cap = Rect::from_min_size(Pos2::new(x, (center_y - size.y / 2.0).round()), size);
            let (cap_fill, cap_ink) = if primary {
                (ink.gamma_multiply(0.18), ink)
            } else {
                (palette.tool_hover, palette.chrome_muted)
            };
            painter.rect_filled(cap, 4.0, cap_fill);
            let pos = cap.center() - keycap.size() / 2.0;
            painter.galley_with_override_text_color(pos, keycap, cap_ink);
        }
        if self.menu {
            let center = Pos2::new(rect.right() - 9.5, center_y);
            paint_chevron(painter, center, palette.chrome_muted);
        }
        paint_focus_ring(ui, &response, rect, &palette);
        response
    }
}

struct ToolLayout {
    label: Option<Arc<Galley>>,
    keycap: Option<Arc<Galley>>,
    padding: f32,
    width: f32,
}

impl Widget for Tool<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        if self.enabled {
            self.paint(ui)
        } else {
            ui.add_enabled_ui(false, |ui| self.paint(ui)).inner
        }
    }
}

/// Drop-down menu opened by a [`Tool`].
pub(super) fn tool_menu(
    ui: &mut Ui,
    mut tool: Tool<'_>,
    hint: &str,
    content: impl FnOnce(&mut Ui),
) {
    tool.menu = true;
    let response = ui.add(tool);
    egui::Popup::menu(&response)
        .gap(4.0)
        .style(egui::containers::menu::menu_style)
        // Contents close the menu when something is chosen, so that a click
        // into a text field or beside an entry leaves it open.
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.spacing_mut().button_padding = Vec2::new(8.0, 4.0);
            content(ui);
        });
    if !hint.is_empty() {
        response.on_hover_text(hint);
    }
}

/// Menu row with an icon column and a right-aligned shortcut. It fills the
/// menu's minimum width, so set that before adding rows.
pub(super) struct MenuRow<'a> {
    icon: Option<Icon>,
    label: &'a str,
    shortcut: &'a str,
    submenu: bool,
    checked: Option<bool>,
    swatch: Option<Color32>,
    sample: Option<Sample<'a>>,
    enabled: bool,
}

/// Paints an example of a choice into a rectangle, in the given ink.
pub(super) type Sample<'a> = &'a dyn Fn(&egui::Painter, Rect, Color32);

/// Size of the example at the end of a row.
const SAMPLE_SIZE: Vec2 = Vec2::new(46.0, 20.0);

impl<'a> MenuRow<'a> {
    /// Row labelled `label`; `shortcut` may be empty.
    pub(super) fn new(icon: Option<Icon>, label: &'a str, shortcut: &'a str) -> Self {
        Self {
            icon,
            label,
            shortcut,
            submenu: false,
            checked: None,
            swatch: None,
            sample: None,
            enabled: true,
        }
    }

    /// One of several choices; the current one carries a tick.
    pub(super) fn choice(label: &'a str, current: bool) -> Self {
        Self {
            checked: Some(current),
            ..Self::new(None, label, "")
        }
    }

    /// Paint a square of `color` at the end of the row.
    pub(super) fn swatch(mut self, color: Color32) -> Self {
        self.swatch = Some(color);
        self
    }

    /// Mark a row that has an icon as the current choice.
    pub(super) fn current(mut self, current: bool) -> Self {
        self.checked = Some(current);
        self
    }

    /// Paint an example of the choice at the end of the row.
    pub(super) fn sample(mut self, sample: Sample<'a>) -> Self {
        self.sample = Some(sample);
        self
    }

    /// Show an example of the choice at the end of the row.
    pub(super) fn example(mut self, example: &'a str) -> Self {
        self.shortcut = example;
        self
    }

    /// Dim the row and ignore clicks unless `enabled`.
    pub(super) fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Paint an arrow for a nested menu.
    pub(super) fn submenu(mut self) -> Self {
        self.submenu = true;
        self
    }
}

impl Widget for MenuRow<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let width = ui.min_rect().width();
        ui.add_enabled_ui(self.enabled, |ui| self.paint(ui, width))
            .inner
    }
}

impl MenuRow<'_> {
    /// Width the row needs. A menu whose rows differ sets the widest one as
    /// its smallest width, so that the right edges line up.
    pub(super) fn natural_width(&self, ui: &Ui) -> f32 {
        let width = |text: &str, size: f32| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), ui_font(size), Color32::BLACK)
                .size()
                .x
        };
        self.lead()
            + width(self.label, 13.0)
            + 28.0
            + width(self.shortcut, 11.5)
            + self.sample_width()
            + 10.0
    }

    fn sample_width(&self) -> f32 {
        self.sample.map_or(0.0, |_| SAMPLE_SIZE.x)
    }

    fn lead(&self) -> f32 {
        if self.icon.is_some() || self.checked.is_some() {
            32.0
        } else {
            10.0
        }
    }

    fn paint(self, ui: &mut Ui, width: f32) -> Response {
        let palette = palette(ui);
        let layout = |text: &str, size: f32, color: Color32| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), ui_font(size), color)
        };
        let label = layout(self.label, 13.0, palette.chrome_ink);
        let shortcut = layout(self.shortcut, 11.5, palette.chrome_muted);
        let lead = self.lead();
        let natural = lead + label.size().x + 28.0 + shortcut.size().x + self.sample_width() + 10.0;
        let size = Vec2::new(natural.max(width), 28.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let enabled = ui.is_enabled();
        response.widget_info(|| {
            WidgetInfo::selected(
                egui::Role::Button,
                enabled,
                self.checked.unwrap_or_default(),
                self.label,
            )
        });
        let painter = ui.painter();
        // The place of the tick is taken by the icon.
        let marked = self.icon.is_some() && self.checked == Some(true);
        if marked {
            painter.rect_filled(rect, TOOL_RADIUS, palette.tool_selected);
        }
        if (response.hovered() || response.has_focus()) && !marked {
            let fill = if response.is_pointer_button_down_on() {
                palette.tool_pressed
            } else {
                palette.tool_hover
            };
            painter.rect_filled(rect, TOOL_RADIUS, fill);
        }
        let y = rect.center().y;
        if let Some(icon) = self.icon {
            let center = Pos2::new(rect.left() + 16.0, y);
            paint_icon(painter, icon, center, palette.icon_ink, palette.icon_accent);
        }
        if self.checked == Some(true) && !marked {
            let tick = [(-4.0, 0.3), (-1.2, 3.2), (4.2, -3.2)]
                .map(|(x, dy)| Pos2::new(rect.left() + 16.0 + x, y + dy));
            painter.add(egui::Shape::line(
                tick.to_vec(),
                Stroke::new(1.7, palette.icon_accent),
            ));
        }
        let label_pos = Pos2::new(rect.left() + lead, y - label.size().y / 2.0);
        painter.galley(label_pos, label, palette.chrome_ink);
        let shortcut_pos = Pos2::new(
            rect.right() - 10.0 - shortcut.size().x,
            y - shortcut.size().y / 2.0,
        );
        painter.galley(shortcut_pos, shortcut, palette.chrome_muted);
        if let Some(sample) = self.sample {
            let min = Pos2::new(rect.right() - 10.0 - SAMPLE_SIZE.x, y - SAMPLE_SIZE.y / 2.0);
            sample(
                painter,
                Rect::from_min_size(min, SAMPLE_SIZE),
                palette.chrome_ink,
            );
        }
        if let Some(color) = self.swatch {
            let center = Pos2::new(rect.right() - 17.0, y);
            painter.rect_filled(
                Rect::from_center_size(center, Vec2::splat(14.0)),
                3.0,
                color,
            );
        }
        if self.submenu {
            let center = Pos2::new(rect.right() - 14.0, y);
            paint_icon(
                painter,
                Icon::PageNext,
                center,
                palette.chrome_muted,
                palette.chrome_muted,
            );
        }
        paint_focus_ring(ui, &response, rect, &palette);
        response
    }
}

/// Compact check box in the Ribbon style. Reports [`Response::changed`].
pub(super) fn tool_check(ui: &mut Ui, enabled: bool, checked: &mut bool, label: &str) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let palette = palette(ui);
        let galley = ui.painter().layout_no_wrap(
            label.to_owned(),
            ui_font(TOOL_FONT_SIZE),
            palette.chrome_ink,
        );
        let size = Vec2::new((galley.size().x + 32.0).ceil(), TOOL_HEIGHT);
        let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
        if response.clicked() {
            *checked = !*checked;
            response.mark_changed();
        }
        let is_enabled = ui.is_enabled();
        response.widget_info(|| {
            WidgetInfo::selected(egui::Role::CheckBox, is_enabled, *checked, label)
        });
        let painter = ui.painter();
        if response.hovered() || response.has_focus() {
            painter.rect_filled(rect, TOOL_RADIUS, palette.tool_hover);
        }
        let center = Pos2::new(rect.left() + 13.0, rect.center().y);
        let mark = Rect::from_center_size(center, Vec2::splat(13.0));
        if *checked {
            painter.rect_filled(mark, 3.5, palette.accent_solid);
            let tick = [(-3.0, 0.2), (-0.8, 2.5), (3.2, -2.3)]
                .map(|(x, y)| mark.center() + Vec2::new(x, y));
            painter.add(egui::Shape::line(
                tick.to_vec(),
                Stroke::new(1.6, palette.accent_solid_ink),
            ));
        } else {
            painter.rect(
                mark,
                3.5,
                palette.field,
                Stroke::new(1.0, palette.field_border),
                StrokeKind::Inside,
            );
        }
        let pos = Pos2::new(rect.left() + 25.0, rect.center().y - galley.size().y / 2.0);
        painter.galley(pos, galley, palette.chrome_ink);
        paint_focus_ring(ui, &response, rect, &palette);
        response
    })
    .inner
}

/// Group mutually exclusive [`Tool`]s on a recessed track.
pub(super) fn segmented(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let palette = palette(ui);
    let track = ui.painter().add(egui::Shape::Noop);
    let response = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            content(ui);
        })
        .response;
    ui.painter().set(
        track,
        egui::Shape::rect_filled(response.rect, TOOL_RADIUS, palette.field),
    );
}

/// Text baseline-aligned with neighbouring tools.
pub(super) fn tool_label(ui: &mut Ui, text: impl Into<String>) -> Response {
    let color = palette(ui).chrome_ink;
    static_text(ui, text.into(), TOOL_FONT_SIZE, color)
}

fn static_text(ui: &mut Ui, text: String, size: f32, color: Color32) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.clone(), ui_font(size), color);
    let width = (galley.size().x + 12.0).ceil();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, TOOL_HEIGHT), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &text));
    let pos = Pos2::new(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, color);
    response
}

/// Short vertical hairline between command-bar sections.
pub(super) fn bar_divider(ui: &mut Ui) {
    let palette = palette(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(13.0, TOOL_HEIGHT), Sense::hover());
    ui.painter().vline(
        rect.center().x.floor() + 0.5,
        rect.shrink2(Vec2::new(0.0, 4.0)).y_range(),
        Stroke::new(1.0, palette.edge),
    );
}

/// One Ribbon tab in the command bar; the active tab carries a coral underline.
///
/// `padding` is the space on either side of the label. Contextual tabs have a
/// tinted background, because they come and go with the selection.
pub(super) fn ribbon_tab(
    ui: &mut Ui,
    label: &str,
    active: bool,
    contextual: bool,
    padding: f32,
) -> Response {
    let palette = palette(ui);
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        ui_font(BAR_FONT_SIZE),
        Color32::PLACEHOLDER,
    );
    let size = Vec2::new((galley.size().x + padding * 2.0).ceil(), COMMAND_BAR_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, active, label));
    let pill = rect.shrink2(Vec2::new(1.0, 6.0));
    let painter = ui.painter();
    if response.is_pointer_button_down_on() {
        painter.rect_filled(pill, TOOL_RADIUS, palette.tool_pressed);
    } else if response.hovered() && !active {
        painter.rect_filled(pill, TOOL_RADIUS, palette.tool_hover);
    } else if contextual {
        painter.rect_filled(pill, TOOL_RADIUS, palette.tool_selected);
    }
    let ink = if active || contextual {
        palette.accent_text
    } else if response.hovered() {
        palette.chrome_ink
    } else {
        palette.chrome_soft
    };
    let pos = rect.center() - galley.size() / 2.0;
    painter.galley_with_override_text_color(pos, galley, ink);
    if active {
        let line = Rect::from_min_max(
            Pos2::new(rect.left() + padding - 1.0, rect.bottom() - 2.5),
            Pos2::new(rect.right() - padding + 1.0, rect.bottom()),
        );
        let radius = CornerRadius {
            nw: 2,
            ne: 2,
            sw: 0,
            se: 0,
        };
        painter.rect_filled(line, radius, palette.accent_glow);
    }
    paint_focus_ring(ui, &response, pill, &palette);
    response
}

/// Fade the strip edges that hide scrolled-out controls.
pub(super) fn fade_edges(ui: &Ui, strip: Rect, solid: Color32, offset: f32, hidden: f32) {
    const FADE: f32 = 28.0;
    let clear = solid.gamma_multiply(0.0);
    let fade = |outer: f32, inner: f32| {
        let mut mesh = egui::Mesh::default();
        for (x, color) in [(outer, solid), (inner, clear)] {
            mesh.colored_vertex(Pos2::new(x, strip.top() + 1.0), color);
            mesh.colored_vertex(Pos2::new(x, strip.bottom() - 1.0), color);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 2, 3);
        ui.painter().add(mesh);
    };
    if offset > 1.0 {
        fade(strip.left(), strip.left() + FADE);
    }
    if offset < hidden - 1.0 {
        fade(strip.right(), strip.right() - FADE);
    }
}

/// Let the plain mouse wheel scroll the horizontal areas inside `ui`.
pub(super) fn sideways_wheel(ui: &mut Ui) {
    ui.style_mut().always_scroll_the_only_direction = true;
}

/// What a click in the document tab strip asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TabStripAction {
    /// Activate the tab at this index.
    Switch(usize),
    /// Close the tab at this index.
    Close(usize),
    /// Open a new document tab.
    New,
}

/// One open document as shown in the tab strip.
#[derive(Debug, Clone)]
pub(super) struct DocumentTab {
    /// Document name.
    pub(super) title: String,
    /// Whether this is the visible document.
    pub(super) active: bool,
    /// Whether it has unsaved changes.
    pub(super) dirty: bool,
}

/// Paint the document tab strip with the app mark on the left.
pub(super) fn document_tab_strip(
    ui: &mut Ui,
    mark: Option<egui::load::SizedTexture>,
    tabs: &[DocumentTab],
) -> Option<TabStripAction> {
    let palette = palette(ui);
    let mut action = None;
    let size = Vec2::new(ui.available_width(), TAB_STRIP_HEIGHT);
    let (strip, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().hline(
        strip.x_range(),
        strip.bottom() - 0.5,
        Stroke::new(1.0, palette.edge),
    );
    let mark_rect = Rect::from_center_size(
        Pos2::new(strip.left() + 22.0, strip.center().y),
        Vec2::splat(20.0),
    );
    if let Some(texture) = mark {
        egui::Image::from_texture(texture).paint_at(ui, mark_rect);
    }
    let tabs_rect = Rect::from_min_max(
        Pos2::new(strip.left() + 42.0, strip.top()),
        Pos2::new(strip.right() - 8.0, strip.bottom()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(tabs_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
    );
    sideways_wheel(&mut child);
    egui::ScrollArea::horizontal()
        .id_salt("mathcrab-document-tabs")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut child, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal_top(|ui| {
                for (index, tab) in tabs.iter().enumerate() {
                    if let Some(clicked) = document_tab(ui, index, tab, &palette) {
                        action = Some(clicked);
                    }
                }
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.add_space(5.0);
                    let new_tab = Tool::new(Icon::Plus, "+").icon_only();
                    if ui
                        .add(new_tab)
                        .on_hover_text(super::shortcuts::with_keys(
                            "New document tab",
                            super::shortcuts::keys_of(&super::shortcuts::Run::NewTab),
                        ))
                        .clicked()
                    {
                        action = Some(TabStripAction::New);
                    }
                });
            });
        });
    action
}

fn document_tab(
    ui: &mut Ui,
    index: usize,
    tab: &DocumentTab,
    palette: &Palette,
) -> Option<TabStripAction> {
    const MAX_TITLE_WIDTH: f32 = 220.0;
    let mut job = egui::text::LayoutJob::simple_singleline(
        tab.title.clone(),
        ui_font(BAR_FONT_SIZE),
        Color32::PLACEHOLDER,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(MAX_TITLE_WIDTH);
    let title = ui.painter().layout_job(job);
    let size = Vec2::new((title.size().x + 44.0).ceil(), TAB_STRIP_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let name = if tab.dirty {
        format!("{} *", tab.title)
    } else {
        tab.title.clone()
    };
    response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, tab.active, &name));

    let slot = Rect::from_center_size(
        Pos2::new(rect.right() - 17.0, rect.center().y + 2.0),
        Vec2::splat(18.0),
    );
    let close = ui.interact(slot, response.id.with("close"), Sense::click());
    close.widget_info(|| {
        WidgetInfo::labeled(egui::Role::Button, true, format!("Close {}", tab.title))
    });

    let painter = ui.painter();
    let body = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + 5.0), rect.max);
    let hovered = response.hovered() || close.hovered();
    if tab.active {
        // Folder tab: the fill covers the strip's bottom hairline so the tab
        // runs into the command bar below.
        let radius = CornerRadius {
            nw: 8,
            ne: 8,
            sw: 0,
            se: 0,
        };
        painter.rect_filled(body, radius, palette.edge);
        let inner = Rect::from_min_max(
            body.min + Vec2::splat(1.0),
            Pos2::new(body.right() - 1.0, body.bottom()),
        );
        let inner_radius = CornerRadius {
            nw: 7,
            ne: 7,
            sw: 0,
            se: 0,
        };
        painter.rect_filled(inner, inner_radius, palette.chrome);
    } else if hovered {
        let pill = Rect::from_min_max(body.min, Pos2::new(body.right(), body.bottom() - 4.0));
        painter.rect_filled(pill, 7.0, palette.tool_hover);
    }
    let ink = if tab.active {
        palette.chrome_ink
    } else {
        palette.chrome_soft
    };
    let title_pos = Pos2::new(
        rect.left() + 13.0,
        rect.center().y + 2.0 - title.size().y / 2.0,
    );
    painter.galley_with_override_text_color(title_pos, title, ink);

    let reveal_close = hovered || close.has_focus() || (tab.active && !tab.dirty);
    if reveal_close {
        if close.hovered() || close.has_focus() {
            painter.rect_filled(slot, 5.0, palette.tool_pressed);
        }
        let ink = if close.hovered() {
            palette.chrome_ink
        } else {
            palette.chrome_muted
        };
        paint_icon(painter, Icon::Close, slot.center(), ink, ink);
    } else if tab.dirty {
        painter.circle_filled(slot.center(), 3.5, palette.dirty_dot);
    }
    paint_focus_ring(ui, &response, body, palette);

    let close = close.on_hover_text(super::shortcuts::with_keys(
        &format!("Close {}", tab.title),
        super::shortcuts::keys_of(&super::shortcuts::Run::CloseTab),
    ));
    let hint = if tab.dirty {
        format!("Switch to {} (unsaved changes)", tab.title)
    } else {
        format!("Switch to {}", tab.title)
    };
    let response = response.on_hover_text(hint);
    if close.clicked() || response.middle_clicked() {
        Some(TabStripAction::Close(index))
    } else if response.clicked() {
        Some(TabStripAction::Switch(index))
    } else {
        None
    }
}
