//! Shared building blocks of the Ribbon: menus, the matrix size picker and
//! number fields.
//!
//! Every menu of the Ribbon is one of these:
//!
//! - [`picture_menu`]: things that are recognised by their look. Titled
//!   sections of tiles; picture, name, then the shortcut in muted ink.
//! - [`list_menu`]: things that need a sentence of explanation. Name and
//!   description, two columns.
//! - [`super::chrome::MenuRow`]: plain commands and choices, one per row, with
//!   the shortcut right-aligned.
//!
//! All of them share one width, and longer ones start with a search field.
//! [`NumberField`] is an exact value that is typed, stepped or reset.

use eframe::egui::{self, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo};
use mathcrab_render::LayoutStyle;

use super::chrome::{TOOL_FONT_SIZE, TOOL_HEIGHT, Tool, paint_icon, ui_font};
use super::{DrawOpPaintStyle, EguiShaper, Palette, ViewState, paint_draw_ops};
use crate::icons::Icon;
use crate::math_palette::{MathTile, MathTileSection};
use crate::number_entry::{NumberRule, format_number};
use crate::render_bridge::{Point, layout_to_draw_ops};
use crate::struct_editor::MathEditAction;

const TILE_GAP: f32 = 4.0;
const TILE_MATH_SIZE: f32 = 25.0;
/// Menus with more entries than this start with a search field.
const SEARCH_THRESHOLD: usize = 12;
/// Width of every picture and list menu.
const MENU_WIDTH: f32 = 556.0;

/// Size of the tiles in one section of a [`picture_menu`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TileShape {
    /// Five per row, with room for a typeset template.
    Operator,
    /// Five per row, for one large symbol and a longer name.
    Symbol,
    /// Eight per row, for single letters.
    Letter,
}

impl TileShape {
    const fn columns(self) -> usize {
        match self {
            Self::Operator | Self::Symbol => 5,
            Self::Letter => 8,
        }
    }

    /// Height of the picture.
    const fn picture(self) -> f32 {
        match self {
            Self::Operator => 58.0,
            Self::Symbol | Self::Letter => 30.0,
        }
    }

    fn size(self) -> Vec2 {
        let columns = self.columns() as f32;
        let width = (MENU_WIDTH - TILE_GAP * (columns - 1.0)) / columns;
        Vec2::new(width.floor(), self.picture() + 40.0)
    }
}

/// Picture of a [`Tile`].
#[derive(Debug, Clone, Copy)]
pub(super) enum TileArt<'a> {
    /// The expression the tile inserts, typeset.
    Math(&'a MathTile),
    /// A symbol set in large type.
    Glyph(&'a str),
    /// A name in large type, with the part after `_` as a subscript.
    Name(&'a str),
}

/// One entry of a [`picture_menu`].
#[derive(Debug, Clone, Copy)]
pub(super) struct Tile<'a, T> {
    pub(super) name: &'a str,
    /// Keys that do the same; may be empty.
    pub(super) shortcut: &'a str,
    /// Shown on hover and searched.
    pub(super) hint: &'a str,
    pub(super) art: TileArt<'a>,
    /// What choosing the tile returns.
    pub(super) value: T,
}

/// Titled group of [`Tile`]s.
pub(super) struct TileSection<'a, T> {
    pub(super) title: &'a str,
    pub(super) shape: TileShape,
    pub(super) tiles: Vec<Tile<'a, T>>,
}

fn matches(query: &str, texts: &[&str]) -> bool {
    let query = query.trim().to_lowercase();
    texts
        .iter()
        .any(|text| text.to_lowercase().contains(&query))
}

/// Scrolling body of a menu, as tall as the window allows, so the last row
/// stays reachable in small windows.
fn menu_body(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let height = ui.ctx().content_rect().bottom() - ui.cursor().top() - 24.0;
    egui::ScrollArea::vertical()
        .max_height(height.max(200.0))
        .min_scrolled_height(height.max(200.0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(TILE_GAP);
            content(ui);
        });
}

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

/// Show the operators in `sections` and return the chosen edit.
pub(super) fn tile_menu(ui: &mut Ui, sections: &[MathTileSection]) -> Option<MathEditAction> {
    let sections: Vec<_> = sections
        .iter()
        .map(|section| TileSection {
            title: section.title,
            shape: TileShape::Operator,
            tiles: section
                .tiles
                .iter()
                .map(|tile| Tile {
                    name: tile.name,
                    shortcut: tile.shortcut,
                    hint: tile.hint,
                    art: TileArt::Math(tile),
                    value: tile.action,
                })
                .collect(),
        })
        .collect();
    picture_menu(ui, &sections)
}

/// Show `sections` as tiles and return the value of the chosen one.
///
/// The menu closes when a tile is chosen. In menus with a search field, Enter
/// chooses the first match.
pub(super) fn picture_menu<T: Copy>(ui: &mut Ui, sections: &[TileSection<'_, T>]) -> Option<T> {
    ui.set_width(MENU_WIDTH);
    let count = sections.iter().map(|section| section.tiles.len()).sum();
    let (query, submitted) = menu_search(ui, count);
    let mut chosen = None;
    menu_body(ui, |ui| {
        let mut empty = true;
        for section in sections {
            let tiles: Vec<_> = section
                .tiles
                .iter()
                .filter(|tile| matches(&query, &[tile.name, tile.shortcut, tile.hint]))
                .collect();
            if tiles.is_empty() {
                continue;
            }
            menu_heading(ui, section.title);
            for row in tiles.chunks(section.shape.columns()) {
                ui.horizontal(|ui| {
                    for tile in row {
                        let first = std::mem::take(&mut empty);
                        if picture_tile(ui, section.shape, tile).clicked() || (submitted && first) {
                            chosen = Some(tile.value);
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

/// One entry of a [`list_menu`].
#[derive(Debug, Clone, Copy)]
pub(super) struct ListEntry<'a, T> {
    pub(super) name: &'a str,
    /// Keys that do the same; shown on hover, may be empty.
    pub(super) shortcut: &'a str,
    pub(super) description: &'a str,
    pub(super) value: T,
}

/// Show titled `sections` of names with descriptions in two columns, and return
/// the value of the chosen entry. It behaves like [`picture_menu`].
pub(super) fn list_menu<T: Copy>(
    ui: &mut Ui,
    sections: &[(&str, Vec<ListEntry<'_, T>>)],
) -> Option<T> {
    ui.set_width(MENU_WIDTH);
    let count = sections.iter().map(|(_, entries)| entries.len()).sum();
    let (query, submitted) = menu_search(ui, count);
    let mut chosen = None;
    menu_body(ui, |ui| {
        let mut empty = true;
        for (title, entries) in sections {
            let entries: Vec<_> = entries
                .iter()
                .filter(|entry| matches(&query, &[entry.name, entry.shortcut, entry.description]))
                .collect();
            if entries.is_empty() {
                continue;
            }
            menu_heading(ui, title);
            // Read down the first column, then down the second.
            let rows = entries.len().div_ceil(2);
            for row in 0..rows {
                ui.horizontal(|ui| {
                    for index in [row, row + rows] {
                        let Some(entry) = entries.get(index) else {
                            continue;
                        };
                        let first = index == 0 && std::mem::take(&mut empty);
                        if list_entry(ui, entry).clicked() || (submitted && first) {
                            chosen = Some(entry.value);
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

fn list_entry<T>(ui: &mut Ui, entry: &ListEntry<'_, T>) -> Response {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let size = Vec2::new(((MENU_WIDTH - TILE_GAP) / 2.0).floor(), 40.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, entry.name));
    tile_background(ui, rect, &response, &palette);
    let painter = ui.painter();
    let line = |text: &str, size: f32, color: egui::Color32, y: f32, width: f32| {
        let mut job =
            egui::text::LayoutJob::simple_singleline(text.to_owned(), ui_font(size), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        let galley = painter.layout_job(job);
        painter.galley(Pos2::new(rect.left() + 10.0, rect.top() + y), galley, color);
    };
    let width = rect.width() - 20.0;
    line(entry.name, 13.0, palette.chrome_ink, 4.0, width);
    line(entry.description, 11.0, palette.chrome_muted, 21.0, width);
    if !entry.shortcut.is_empty() {
        let galley = painter.layout_no_wrap(
            entry.shortcut.to_owned(),
            ui_font(10.5),
            palette.chrome_muted,
        );
        let pos = Pos2::new(rect.right() - 10.0 - galley.size().x, rect.top() + 6.0);
        painter.galley(pos, galley, palette.chrome_muted);
    }
    response.on_hover_text(entry.description)
}

/// Search field for menus with more than [`SEARCH_THRESHOLD`] entries.
fn menu_search(ui: &mut Ui, count: usize) -> (String, bool) {
    if count > SEARCH_THRESHOLD {
        search_field(ui)
    } else {
        (String::new(), false)
    }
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

/// Highlight a tile or list entry under the pointer or with the focus.
pub(super) fn tile_background(ui: &Ui, rect: Rect, response: &Response, palette: &Palette) {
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
}

/// One tile: picture, name and shortcut.
fn picture_tile<T>(ui: &mut Ui, shape: TileShape, tile: &Tile<'_, T>) -> Response {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let (rect, response) = ui.allocate_exact_size(shape.size(), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, tile.name));
    if ui.is_rect_visible(rect) {
        tile_background(ui, rect, &response, &palette);
        let painter = ui.painter();
        let picture = Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + 4.0 + shape.picture() / 2.0),
            Vec2::new(rect.width() - 12.0, shape.picture()),
        );
        match tile.art {
            TileArt::Math(math) => paint_math_icon(ui, math, picture, palette),
            TileArt::Glyph(glyph) => {
                painter.text(
                    picture.center(),
                    egui::Align2::CENTER_CENTER,
                    glyph,
                    ui_font(21.0),
                    palette.chrome_ink,
                );
            }
            TileArt::Name(name) => {
                let (base, subscript) = name.split_once('_').unwrap_or((name, ""));
                let mut job = egui::text::LayoutJob::simple_singleline(
                    base.to_owned(),
                    ui_font(21.0),
                    palette.chrome_ink,
                );
                let small = egui::TextFormat::simple(ui_font(13.0), palette.chrome_ink);
                job.append(subscript, 1.0, small);
                let galley = painter.layout_job(job);
                let pos = picture.center() - galley.size() / 2.0;
                painter.galley(pos, galley, palette.chrome_ink);
            }
        }
        // Long names shrink instead of running into the next tile.
        let line = |text: &str, size: f32, color: egui::Color32, y: f32| {
            let mut galley = painter.layout_no_wrap(text.to_owned(), ui_font(size), color);
            let fit = (rect.width() - 4.0) / galley.size().x;
            if fit < 1.0 {
                galley = painter.layout_no_wrap(text.to_owned(), ui_font(size * fit), color);
            }
            let pos = Pos2::new(rect.center().x - galley.size().x / 2.0, y);
            painter.galley(pos, galley, color);
        };
        let text = rect.top() + shape.picture() + 7.0;
        line(tile.name, 12.0, palette.chrome_ink, text);
        line(tile.shortcut, 10.5, palette.chrome_muted, text + 15.0);
    }
    response.on_hover_text(tile.hint)
}

/// Rows and columns of the clickable grid in the matrix size picker.
const PICKER_GRID: (usize, usize) = (6, 9);
/// Largest number of rows or columns the picker inserts.
const PICKER_LIMIT: usize = 50;

/// State of an open matrix size picker. Sizes are rows, then columns.
#[derive(Debug, Clone, Copy)]
struct PickerState {
    /// Size set with the fields or the arrow keys.
    size: (usize, usize),
    /// Size under the pointer, shown instead of `size` while it is there.
    pointed: Option<(usize, usize)>,
    /// Whether the arrow keys chose `size`, so the squares show it.
    keyed: bool,
    last_pass: u64,
}

/// Choose the size of a new matrix by pointing, with the arrow keys or by
/// typing it. Returns rows and columns. Everything shows the same size: the
/// squares, the picture of the matrix, the two fields and the button. The
/// picker forgets it when it closes.
pub(super) fn matrix_size_picker(ui: &mut Ui) -> Option<(usize, usize)> {
    const CELL: f32 = 24.0;
    const STEP: f32 = CELL + 3.0;
    const GAP: f32 = 20.0;
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let id = ui.scope_id().with("matrix-size");
    let pass = ui.ctx().cumulative_pass_nr();
    let known: Option<PickerState> = ui.data(|data| data.get_temp(id));
    let known = known.filter(|state| pass <= state.last_pass + 1);
    let opened = known.is_none();
    let mut state = known.unwrap_or(PickerState {
        size: (3, 3),
        pointed: None,
        keyed: false,
        last_pass: pass,
    });
    state.last_pass = pass;
    let (max_rows, max_cols) = PICKER_GRID;
    let grid_size = Vec2::new(
        max_cols as f32 * STEP - (STEP - CELL),
        max_rows as f32 * STEP - (STEP - CELL),
    );
    let mut chosen = None;
    ui.add_space(2.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let (rect, response) = ui.allocate_exact_size(grid_size, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, "Matrix size"));
        if opened {
            response.request_focus();
        }
        let pointed = response.hover_pos().map(|pos| {
            let cell = |offset: f32, max: usize| ((offset / STEP) as usize).min(max - 1) + 1;
            (
                cell(pos.y - rect.top(), max_rows),
                cell(pos.x - rect.left(), max_cols),
            )
        });
        let clicked = response.clicked_by(egui::PointerButton::Primary);
        let moved = |event: &egui::Event| matches!(event, egui::Event::PointerMoved(_));
        if ui.input(|input| input.events.iter().any(moved)) || clicked {
            state.pointed = pointed;
        }
        if response.has_focus() {
            let filter = egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            };
            ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, filter));
            let pressed = |key| ui.input(|input| input.key_pressed(key));
            let before = state
                .pointed
                .or(state.keyed.then_some(state.size))
                .unwrap_or_default();
            let step = |value: usize, back, forward, max: usize| {
                let forward = usize::from(pressed(forward));
                (value + forward)
                    .saturating_sub(usize::from(pressed(back)))
                    .min(max)
            };
            let after = (
                step(before.0, egui::Key::ArrowUp, egui::Key::ArrowDown, max_rows),
                step(
                    before.1,
                    egui::Key::ArrowLeft,
                    egui::Key::ArrowRight,
                    max_cols,
                ),
            );
            if after != before {
                // The first arrow key always gives a valid size.
                state.size = (after.0.max(1), after.1.max(1));
                state.keyed = true;
                state.pointed = None;
            }
            if pressed(egui::Key::Enter) {
                chosen = state.pointed.or(state.keyed.then_some(state.size));
            }
        }
        if clicked {
            chosen = pointed;
        }
        let size = state.pointed.unwrap_or(state.size);
        let marked = state.pointed.or(state.keyed.then_some(state.size));
        let (rows, cols) = marked.unwrap_or_default();
        for row in 0..max_rows {
            for col in 0..max_cols {
                let min = rect.min + Vec2::new(col as f32 * STEP, row as f32 * STEP);
                let cell = Rect::from_min_size(min, Vec2::splat(CELL));
                let (fill, border) = if row < rows && col < cols {
                    (palette.tool_selected, palette.icon_accent)
                } else {
                    (palette.field, palette.field_border)
                };
                ui.painter().rect(
                    cell,
                    4.0,
                    fill,
                    Stroke::new(1.0, border),
                    StrokeKind::Inside,
                );
            }
        }
        ui.add_space(GAP);
        let width = MENU_WIDTH - grid_size.x - GAP;
        ui.vertical(|ui| {
            ui.set_width(width);
            let button_height = super::chrome::DIALOG_BUTTON_HEIGHT;
            let preview = grid_size.y - 10.0 - TOOL_HEIGHT - 10.0 - button_height;
            let (box_rect, _) = ui.allocate_exact_size(Vec2::new(width, preview), Sense::hover());
            ui.painter().rect_filled(box_rect, 6.0, palette.field);
            paint_matrix(
                ui.painter(),
                box_rect.with_max_y(box_rect.max.y - 22.0),
                size,
                &palette,
            );
            let caption = box_rect.with_min_y(box_rect.max.y - 22.0);
            let plural = |count: usize| if count == 1 { "" } else { "s" };
            let (rows, cols) = size;
            let text = format!("{rows} row{} × {cols} column{}", plural(rows), plural(cols));
            ui.put(
                caption,
                egui::Label::new(
                    egui::RichText::new(text)
                        .font(ui_font(TOOL_FONT_SIZE))
                        .color(palette.chrome_ink),
                )
                .selectable(false),
            );
            ui.add_space(10.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let field = |ui: &mut Ui, name, value: usize, label_width| {
                    let field = NumberField {
                        name,
                        hint: "Size of the new matrix",
                        value: value as f64,
                        default: None,
                        rule: NumberRule::whole(1.0, PICKER_LIMIT as f64),
                        label_width,
                    };
                    field.show(ui).map(|typed| typed as usize)
                };
                let typed_rows = field(ui, "Rows", rows, 40.0);
                let columns_label = 62.0;
                ui.add_space(ui.available_width() - columns_label - NumberField::BOX_WIDTH);
                let typed_cols = field(ui, "Columns", cols, columns_label);
                if typed_rows.is_some() || typed_cols.is_some() {
                    state.size = (typed_rows.unwrap_or(rows), typed_cols.unwrap_or(cols));
                    state.pointed = None;
                    state.keyed = false;
                }
            });
            // Enter in a field inserts, unless the field refused its text.
            let field_focus = |test: fn(&egui::Memory, egui::Id) -> bool| {
                let ids = ["Rows", "Columns"].map(NumberField::text_id);
                ui.memory(|memory| ids.iter().any(|id| test(memory, *id)))
            };
            if ui.input(|input| input.key_pressed(egui::Key::Enter))
                && field_focus(egui::Memory::had_focus_last_frame)
                && !field_focus(egui::Memory::has_focus)
            {
                chosen = Some(state.size);
            }
            ui.add_space(10.0);
            let (rows, cols) = state.pointed.unwrap_or(state.size);
            let insert = Tool::text("Insert matrix")
                .caption(format!("Insert {rows} × {cols} matrix"))
                .primary()
                .dialog()
                .min_width(width);
            if ui.add(insert).clicked() {
                chosen = Some(state.size);
            }
        });
    });
    ui.add_space(6.0);
    ui.data_mut(|data| data.insert_temp(id, state));
    if chosen.is_some() {
        ui.close();
    }
    chosen
}

/// Picture of an empty matrix of `size` (rows, columns) centred in `rect`.
fn paint_matrix(painter: &egui::Painter, rect: Rect, size: (usize, usize), palette: &Palette) {
    const LARGEST: f32 = 15.5;
    const SMALLEST: f32 = 3.5;
    let room = rect.shrink2(Vec2::new(22.0, 9.0)).size();
    let pitch = (room.y / size.0 as f32)
        .min(room.x / size.1 as f32)
        .clamp(SMALLEST, LARGEST);
    // Too many to draw one by one: as many as fit still show the shape.
    let rows = size.0.min((room.y / pitch + 0.01) as usize);
    let cols = size.1.min((room.x / pitch + 0.01) as usize);
    let body = Rect::from_center_size(
        rect.center(),
        Vec2::new(cols as f32 * pitch, rows as f32 * pitch),
    );
    let side = pitch * 0.62;
    for row in 0..rows {
        for col in 0..cols {
            let center =
                body.min + Vec2::new((col as f32 + 0.5) * pitch, (row as f32 + 0.5) * pitch);
            let slot = Rect::from_center_size(center, Vec2::splat(side));
            if side >= 5.0 {
                let stroke = Stroke::new(1.0, palette.icon_accent);
                painter.rect_stroke(slot, 1.5, stroke, StrokeKind::Inside);
            } else {
                painter.rect_filled(slot, 0.0, palette.icon_accent);
            }
        }
    }
    let ink = Stroke::new(1.4, palette.chrome_ink);
    let bracket = body.expand2(Vec2::new(5.0, 3.0));
    for (x, tip) in [(bracket.left(), 4.0), (bracket.right(), -4.0)] {
        painter.add(egui::Shape::line(
            vec![
                Pos2::new(x + tip, bracket.top()),
                Pos2::new(x, bracket.top()),
                Pos2::new(x, bracket.bottom()),
                Pos2::new(x + tip, bracket.bottom()),
            ],
            ink,
        ));
    }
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
            look: None,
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
    /// Value the reset button restores. `None` leaves the button out, and the
    /// label then lines up with a heading above it.
    pub(super) default: Option<f64>,
    pub(super) rule: NumberRule,
    /// Width reserved for the label, so stacked fields line up.
    pub(super) label_width: f32,
}

impl NumberField<'_> {
    const TEXT_WIDTH: f32 = 62.0;
    const STEPPER_WIDTH: f32 = 16.0;
    const RESET_WIDTH: f32 = 20.0;
    /// Width of the box with its stepper.
    pub(super) const BOX_WIDTH: f32 = Self::TEXT_WIDTH + Self::STEPPER_WIDTH;

    fn id(name: &str) -> egui::Id {
        egui::Id::unique(("number-field", name))
    }

    /// Focus id of the text of the field called `name`.
    fn text_id(name: &str) -> egui::Id {
        Self::id(name).with("text")
    }

    /// Put the keyboard into the field when the menu around it opens. Call
    /// this after [`Self::show`].
    pub(super) fn focus_when_opened(&self, ui: &Ui) {
        let id = Self::id(self.name).with("last pass");
        let pass = ui.ctx().cumulative_pass_nr();
        let last: Option<u64> = ui.data(|data| data.get_temp(id));
        ui.data_mut(|data| data.insert_temp(id, pass));
        // A pass without the menu in between means it was closed.
        if last.is_none_or(|last| pass > last + 1) {
            let text = Self::text_id(self.name);
            ui.memory_mut(|memory| memory.request_focus(text));
            select_all(ui, text, &format_number(self.value));
        }
    }

    /// Show the field with its label; returns the new value when it changes.
    pub(super) fn show(&self, ui: &mut Ui) -> Option<f64> {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            self.show_row(ui)
        })
        .inner
    }

    fn show_row(&self, ui: &mut Ui) -> Option<f64> {
        let palette = Palette::for_theme(ui.visuals().dark_mode);
        let label_size = Vec2::new(self.label_width, TOOL_HEIGHT);
        let (label_rect, label) = ui.allocate_exact_size(label_size, Sense::hover());
        label.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, self.name));
        let inset = self.default.map_or(0.0, |_| 6.0);
        ui.painter().text(
            label_rect.left_center() + Vec2::new(inset, 0.0),
            egui::Align2::LEFT_CENTER,
            self.name,
            ui_font(TOOL_FONT_SIZE),
            palette.chrome_ink,
        );
        let label = label.on_hover_text(self.hint);
        let reset_width = self.default.map_or(0.0, |_| Self::RESET_WIDTH);
        let size = Vec2::new(Self::BOX_WIDTH + reset_width, TOOL_HEIGHT);
        let (outer, _) = ui.allocate_exact_size(size, Sense::hover());
        let field = Rect::from_min_size(outer.min, Vec2::new(Self::BOX_WIDTH, TOOL_HEIGHT))
            .shrink2(Vec2::new(0.0, 1.0));
        ui.painter().rect_filled(field, 4.0, palette.field);

        let id = Self::id(self.name);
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
                    .id(Self::text_id(self.name))
                    .frame(egui::Frame::NONE)
                    .font(ui_font(TOOL_FONT_SIZE))
                    .text_color(palette.chrome_ink)
                    .align(egui::Align2::LEFT_CENTER),
            )
            .labelled_by(label.id);

        let read = self.rule.read(&text);
        let mut changed = None;
        if response.gained_focus() {
            select_all(ui, response.id, &text);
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
        if let Some(default) = self.default
            && self.value != default
            && self.reset_button(ui, reset, id, default, &palette)
        {
            changed = Some(default);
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

    fn reset_button(
        &self,
        ui: &Ui,
        rect: Rect,
        id: egui::Id,
        default: f64,
        palette: &Palette,
    ) -> bool {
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
            .on_hover_text(format!("Reset to {}", format_number(default)))
            .clicked()
    }
}

/// Select the whole text, so typing replaces the old value.
pub(super) fn select_all(ui: &Ui, id: egui::Id, text: &str) {
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let range = egui::text::CCursorRange::two(
        egui::text::CCursor::new(0),
        egui::text::CCursor::new(text.chars().count()),
    );
    state.cursor.set_char_range(Some(range));
    state.store(ui.ctx(), id);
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
