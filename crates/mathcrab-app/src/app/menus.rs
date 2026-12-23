//! Shared building blocks of the Ribbon: picture menus and number fields.
//!
//! - [`tile_menu`]: operators as pictures. Titled sections, always
//!   [`TILE_COLUMNS`] per row; icon, name, then the shortcut in muted ink.
//! - [`super::chrome::MenuRow`]: plain commands, one per row, with the shortcut
//!   right-aligned.
//! - [`NumberField`]: an exact value that is typed, stepped or reset.

use eframe::egui::{self, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo};
use mathcrab_render::LayoutStyle;

use super::chrome::{TOOL_FONT_SIZE, TOOL_HEIGHT, paint_icon, ui_font};
use super::{DrawOpPaintStyle, EguiShaper, Palette, ViewState, paint_draw_ops};
use crate::icons::Icon;
use crate::math_palette::{MathTile, MathTileSection};
use crate::number_entry::{NumberRule, format_number};
use crate::render_bridge::{Point, layout_to_draw_ops};
use crate::struct_editor::MathEditAction;

/// Tiles per row in every picture menu.
const TILE_COLUMNS: usize = 5;
const TILE_SIZE: Vec2 = Vec2::new(108.0, 98.0);
const TILE_GAP: f32 = 4.0;
/// Largest icon a tile can hold.
const TILE_ICON: Vec2 = Vec2::new(96.0, 58.0);
const TILE_MATH_SIZE: f32 = 25.0;
/// Menus with more tiles than this start with a search field.
const SEARCH_THRESHOLD: usize = 12;
const MENU_WIDTH: f32 = TILE_SIZE.x * TILE_COLUMNS as f32 + TILE_GAP * (TILE_COLUMNS as f32 - 1.0);

/// Section heading inside a menu.
pub(super) fn menu_heading(ui: &mut Ui, title: &str) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(title)
            .font(ui_font(11.5))
            .color(palette.chrome_muted),
    );
}

/// Show `sections` as a picture menu and return the chosen action.
///
/// The menu closes when a tile is chosen. In menus with a search field, Enter
/// chooses the first match.
pub(super) fn tile_menu(ui: &mut Ui, sections: &[MathTileSection]) -> Option<MathEditAction> {
    ui.set_width(MENU_WIDTH);
    let count: usize = sections.iter().map(|section| section.tiles.len()).sum();
    let (query, submitted) = if count > SEARCH_THRESHOLD {
        search_field(ui)
    } else {
        (String::new(), false)
    };
    let mut chosen = None;
    // Leave room for the rest of the menu frame, so the last row stays on
    // screen in small windows.
    let height = ui.ctx().content_rect().bottom() - ui.cursor().top() - 24.0;
    egui::ScrollArea::vertical()
        .max_height(height.max(TILE_SIZE.y * 2.0))
        .min_scrolled_height(height.max(TILE_SIZE.y * 2.0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(TILE_GAP);
            let mut empty = true;
            for section in sections {
                let tiles: Vec<&MathTile> = section
                    .tiles
                    .iter()
                    .filter(|tile| tile.matches(&query))
                    .collect();
                if tiles.is_empty() {
                    continue;
                }
                menu_heading(ui, section.title);
                for row in tiles.chunks(TILE_COLUMNS) {
                    ui.horizontal(|ui| {
                        for tile in row {
                            let first = std::mem::take(&mut empty);
                            if math_tile(ui, tile).clicked() || (submitted && first) {
                                chosen = Some(tile.action);
                            }
                        }
                    });
                }
            }
            if empty {
                menu_heading(ui, "No match");
            }
        });
    if chosen.is_some() {
        ui.close();
    }
    chosen
}

/// Search field of a menu. Returns the query and whether Enter was pressed.
/// It starts empty and focused each time the menu opens.
fn search_field(ui: &mut Ui) -> (String, bool) {
    let id = ui.scope_id().with("menu-search");
    let pass = ui.ctx().cumulative_pass_nr();
    let (mut query, last_pass): (String, u64) =
        ui.data(|data| data.get_temp(id)).unwrap_or_default();
    // A pass without the menu in between means it was closed.
    let opened = last_pass == 0 || pass > last_pass + 1;
    if opened {
        query.clear();
    }
    let response = ui.add(
        egui::TextEdit::singleline(&mut query)
            .id(id.with("text"))
            .hint_text("Search")
            .font(ui_font(TOOL_FONT_SIZE))
            .margin(egui::Margin::symmetric(8, 5))
            .desired_width(f32::INFINITY),
    );
    if opened {
        response.request_focus();
    }
    let submitted = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    ui.data_mut(|data| data.insert_temp(id, (query.clone(), pass)));
    (query, submitted)
}

/// One operator: typeset icon, name and shortcut.
fn math_tile(ui: &mut Ui, tile: &MathTile) -> Response {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let (rect, response) = ui.allocate_exact_size(TILE_SIZE, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, tile.name));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() || response.has_focus() {
            let fill = if response.is_pointer_button_down_on() {
                palette.tool_pressed
            } else {
                palette.tool_hover
            };
            painter.rect_filled(rect, 7.0, fill);
        }
        if response.has_focus() {
            painter.rect_stroke(
                rect,
                7.0,
                Stroke::new(1.5, palette.focus),
                StrokeKind::Inside,
            );
        }
        let icon = Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + 4.0 + TILE_ICON.y / 2.0),
            TILE_ICON,
        );
        paint_math_icon(ui, tile, icon, palette);
        let line = |text: &str, size: f32, color: egui::Color32, y: f32| {
            let galley = painter.layout_no_wrap(text.to_owned(), ui_font(size), color);
            let pos = Pos2::new(rect.center().x - galley.size().x / 2.0, y);
            painter.galley(pos, galley, color);
        };
        line(tile.name, 12.0, palette.chrome_ink, rect.top() + 65.0);
        line(tile.shortcut, 10.5, palette.chrome_muted, rect.top() + 80.0);
    }
    response.on_hover_text(tile.hint)
}

/// Typeset `tile` centred in `rect`, shrinking it if it would not fit.
fn paint_math_icon(ui: &Ui, tile: &MathTile, rect: Rect, mut palette: Palette) {
    let painter = ui.painter();
    let shaper = EguiShaper::new(painter, 1.0);
    let editor = tile.preview();
    let layout_at = |size: f32| editor.to_layout_box(&LayoutStyle::new(size), &shaper).0;
    let mut layout = layout_at(TILE_MATH_SIZE);
    let fit = (rect.width() / layout.width().0).min(rect.height() / layout.height().0);
    if fit < 1.0 {
        layout = layout_at(TILE_MATH_SIZE * fit);
    }
    let origin = Point {
        x: (rect.width() - layout.width().0) / 2.0,
        y: (rect.height() - layout.height().0) / 2.0,
    };
    palette.ink = palette.chrome_ink;
    palette.placeholder_border = palette.icon_accent;
    paint_draw_ops(
        painter,
        rect.min,
        &ViewState::new(1.0, Point { x: 0.0, y: 0.0 }),
        &layout_to_draw_ops(&layout, origin),
        palette,
        DrawOpPaintStyle {
            override_color: None,
            is_unit: &|_| false,
            embedded_eval: None,
        },
    );
}

/// Text being typed into a [`NumberField`], kept until it is committed.
#[derive(Debug, Clone, Default)]
struct NumberDraft(String);

/// Field for one exact value, with a stepper and a reset button.
///
/// The value changes on Enter, when the field loses focus, or by the buttons.
/// Text that `rule` rejects never replaces the old value. The width never
/// depends on the value, so neighbouring controls stay where they are.
pub(super) struct NumberField<'a> {
    pub(super) name: &'a str,
    pub(super) hint: &'a str,
    pub(super) value: f64,
    pub(super) default: f64,
    pub(super) rule: NumberRule,
    /// Width reserved for the label, so stacked fields line up.
    pub(super) label_width: f32,
}

impl NumberField<'_> {
    const TEXT_WIDTH: f32 = 62.0;
    const STEPPER_WIDTH: f32 = 16.0;
    const RESET_WIDTH: f32 = 20.0;

    /// Show the field with its label; returns the new value when it changes.
    pub(super) fn show(&self, ui: &mut Ui) -> Option<f64> {
        let palette = Palette::for_theme(ui.visuals().dark_mode);
        let left = ui.cursor().left();
        let label = super::chrome::tool_label(ui, self.name).on_hover_text(self.hint);
        let padding = left + self.label_width - ui.cursor().left();
        ui.add_space(padding);
        let size = Vec2::new(
            Self::TEXT_WIDTH + Self::STEPPER_WIDTH + Self::RESET_WIDTH,
            TOOL_HEIGHT,
        );
        let (outer, _) = ui.allocate_exact_size(size, Sense::hover());
        let field = Rect::from_min_size(
            outer.min,
            Vec2::new(Self::TEXT_WIDTH + Self::STEPPER_WIDTH, TOOL_HEIGHT),
        )
        .shrink2(Vec2::new(0.0, 1.0));
        ui.painter().rect_filled(field, 4.0, palette.field);

        let id = egui::Id::unique(("number-field", self.name));
        let draft: Option<NumberDraft> = ui.data(|data| data.get_temp(id));
        let mut text = draft.map_or_else(|| format_number(self.value), |draft| draft.0);
        let text_rect = field
            .with_max_x(field.right() - Self::STEPPER_WIDTH)
            .shrink2(Vec2::new(6.0, 0.0));
        // Painted on top of the allocated field, so the row layout is unaffected.
        let mut text_ui = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
        let response = text_ui
            .add_sized(
                text_rect.size(),
                egui::TextEdit::singleline(&mut text)
                    .id(id.with("text"))
                    .frame(egui::Frame::NONE)
                    .font(ui_font(TOOL_FONT_SIZE))
                    .text_color(palette.chrome_ink)
                    .align(egui::Align2::LEFT_CENTER),
            )
            .labelled_by(label.id);

        let read = self.rule.read(&text);
        let mut changed = None;
        if response.gained_focus() {
            select_all(ui, &response, &text);
        }
        if response.has_focus() {
            ui.data_mut(|data| data.insert_temp(id, NumberDraft(text)));
        } else if response.lost_focus() {
            ui.data_mut(|data| data.remove::<NumberDraft>(id));
            let cancelled = ui.input(|input| input.key_pressed(egui::Key::Escape));
            let entered = ui.input(|input| input.key_pressed(egui::Key::Enter));
            match &read {
                Ok(value) if !cancelled => changed = Some(*value),
                // Keep the text so it can be corrected.
                Err(_) if entered => {
                    ui.data_mut(|data| data.insert_temp(id, NumberDraft(text)));
                    response.request_focus();
                }
                _ => {}
            }
        }

        let border = match &read {
            Err(_) => palette.error,
            Ok(_) if response.has_focus() => palette.icon_accent,
            Ok(_) => palette.field_border,
        };
        ui.painter()
            .rect_stroke(field, 4.0, Stroke::new(1.0, border), StrokeKind::Inside);
        let stepper = field.with_min_x(field.right() - Self::STEPPER_WIDTH);
        for up in [true, false] {
            let half = if up {
                stepper.with_max_y(stepper.center().y)
            } else {
                stepper.with_min_y(stepper.center().y)
            };
            let name = format!("{} {}", if up { "Increase" } else { "Decrease" }, self.name);
            if arrow_button(ui, half, id.with(up), &name, up, &palette) {
                changed = Some(self.rule.stepped(self.value, up));
            }
        }
        let reset = outer.with_min_x(outer.right() - Self::RESET_WIDTH);
        if self.value != self.default && self.reset_button(ui, reset, id, &palette) {
            changed = Some(self.default);
        }

        match read {
            Err(message) if response.has_focus() => {
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    id.with("message"),
                    egui::PopupAnchor::ParentRect(field),
                )
                .show(|ui| ui.label(message));
            }
            _ => {
                response.on_hover_text(self.hint);
            }
        }
        changed.filter(|value| *value != self.value)
    }

    fn reset_button(&self, ui: &Ui, rect: Rect, id: egui::Id, palette: &Palette) -> bool {
        let response = ui.interact(rect, id.with("reset"), Sense::click());
        let name = format!("Reset {}", self.name);
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &name));
        let ink = if response.hovered() || response.has_focus() {
            palette.icon_accent
        } else {
            palette.chrome_muted
        };
        paint_icon(ui.painter(), Icon::Undo, rect.center(), ink, ink);
        response
            .on_hover_text(format!("Reset to {}", format_number(self.default)))
            .clicked()
    }
}

/// Select the whole text, so typing replaces the old value.
fn select_all(ui: &Ui, response: &Response, text: &str) {
    let mut state = egui::TextEdit::load_state(ui.ctx(), response.id).unwrap_or_default();
    let range = egui::text::CCursorRange::two(
        egui::text::CCursor::new(0),
        egui::text::CCursor::new(text.chars().count()),
    );
    state.cursor.set_char_range(Some(range));
    state.store(ui.ctx(), response.id);
}

/// Half of a stepper: a small triangle that lights up under the pointer.
fn arrow_button(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    name: &str,
    up: bool,
    palette: &Palette,
) -> bool {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, name));
    let ink = if response.hovered() || response.has_focus() {
        palette.icon_accent
    } else {
        palette.chrome_muted
    };
    let tip = if up { -2.0 } else { 2.0 };
    let center = rect.center();
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            center + Vec2::new(-3.0, -tip),
            center + Vec2::new(3.0, -tip),
            center + Vec2::new(0.0, tip),
        ],
        ink,
        Stroke::NONE,
    ));
    response.clicked()
}
