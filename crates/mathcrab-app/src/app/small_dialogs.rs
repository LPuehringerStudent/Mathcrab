//! The dialogs with only a few settings, and the shortcuts window.

use eframe::egui::{self, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo};

use super::chrome::{TOOL_FONT_SIZE, Tool, ui_font};
use super::dialogs::{
    choice_tile, dialog, dialog_buttons, dialog_check, dialog_close, dialog_field, dialog_heading,
    dialog_note,
};
use super::shortcuts::{self, Group, Shortcut};
use super::{MathcrabApp, Palette};
use crate::branding;
use crate::prefs::ThemePreference;
use crate::rich_text_editor::HyperlinkOperation;

/// Width of one of the two columns of the shortcuts window.
const COLUMN: f32 = 350.0;
const COLUMN_GAP: f32 = 34.0;
/// Room for the scroll bar beside the columns.
const SCROLL_BAR: f32 = 14.0;
const ROW_HEIGHT: f32 = 23.0;
const HEADING_HEIGHT: f32 = 25.0;
const GROUP_GAP: f32 = 12.0;

/// One line of the shortcuts window: a name and all keys that do it.
struct Line {
    name: &'static str,
    keys: Vec<&'static str>,
}

/// The lines of `group` that match `query`. Keys that do the same share one.
fn lines(group: &Group, query: &str) -> Vec<Line> {
    let query = query.trim().to_lowercase();
    let found = |text: &str| text.to_lowercase().contains(&query);
    let whole_group = found(group.title);
    let mut lines: Vec<Line> = Vec::new();
    for Shortcut { name, keys, .. } in &group.shortcuts {
        match lines.iter_mut().find(|line| line.name == *name) {
            Some(line) => line.keys.push(keys),
            None => lines.push(Line {
                name,
                keys: vec![keys],
            }),
        }
    }
    lines
        .retain(|line| whole_group || found(line.name) || line.keys.iter().any(|keys| found(keys)));
    lines
}

/// Draw one key cap that ends at `right` and return where it starts.
fn key_cap(painter: &egui::Painter, right: f32, y: f32, key: &str, palette: &Palette) -> f32 {
    let galley = painter.layout_no_wrap(key.to_owned(), ui_font(11.0), palette.chrome_soft);
    let width = (galley.size().x + 11.0).max(18.0);
    let cap = Rect::from_center_size(Pos2::new(right - width / 2.0, y), Vec2::new(width, 18.0));
    let border = Stroke::new(1.0, palette.field_border);
    painter.rect(cap, 4.0, palette.field, border, StrokeKind::Inside);
    painter.galley(
        cap.center() - galley.size() / 2.0,
        galley,
        palette.chrome_soft,
    );
    cap.left()
}

/// The single keys of a combination such as `Ctrl++`.
fn caps(keys: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = keys;
    while let Some(plus) = rest.find('+').filter(|at| *at > 0 && *at + 1 < rest.len()) {
        parts.push(&rest[..plus]);
        rest = &rest[plus + 1..];
    }
    parts.push(rest);
    parts
}

fn shortcut_group(ui: &mut Ui, title: &str, lines: &[Line], palette: &Palette) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(COLUMN, HEADING_HEIGHT), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, title));
    ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        title,
        ui_font(12.0),
        palette.accent_text,
    );
    for line in lines {
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(COLUMN, ROW_HEIGHT), Sense::hover());
        let spoken = format!("{}: {}", line.name, line.keys.join(" or "));
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &spoken));
        let painter = ui.painter();
        painter.hline(
            rect.x_range(),
            rect.top() - 0.5,
            Stroke::new(1.0, palette.hairline),
        );
        painter.text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            line.name,
            ui_font(TOOL_FONT_SIZE),
            palette.chrome_ink,
        );
        let mut right = rect.right();
        for (index, keys) in line.keys.iter().rev().enumerate() {
            if index > 0 {
                let word = painter.text(
                    Pos2::new(right - 4.0, rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    "or",
                    ui_font(10.5),
                    palette.chrome_muted,
                );
                right = word.left() - 4.0;
            }
            for key in caps(keys).into_iter().rev() {
                right = key_cap(painter, right, rect.center().y, key, palette) - 3.0;
            }
        }
    }
    ui.add_space(GROUP_GAP);
}

impl MathcrabApp {
    pub(super) fn show_shortcuts_dialog(&mut self, ctx: &egui::Context) {
        if !self.shortcuts_dialog_open {
            return;
        }
        let focus = std::mem::take(&mut self.dialog_focus_pending);
        let palette = Palette::for_theme(ctx.global_style().visuals.dark_mode);
        let query_id = egui::Id::unique("shortcuts-search");
        let mut query: String = if focus {
            String::new()
        } else {
            ctx.data(|data| data.get_temp(query_id)).unwrap_or_default()
        };
        let width = COLUMN * 2.0 + COLUMN_GAP + SCROLL_BAR;
        let height = (ctx.content_rect().height() - 230.0).clamp(160.0, 520.0);
        let close = dialog(ctx, "shortcuts", "Keyboard shortcuts", width, |ui| {
            let field = dialog_field(ui, &mut query, "Search", width);
            field.widget_info(|| {
                WidgetInfo::labeled(egui::Role::TextInput, true, "Search shortcuts")
            });
            if focus {
                field.request_focus();
            }
            ui.add_space(8.0);
            let found: Vec<_> = (shortcuts::groups().iter())
                .map(|group| (group.title, lines(group, &query)))
                .filter(|(_, lines)| !lines.is_empty())
                .collect();
            let size =
                |lines: &[Line]| HEADING_HEIGHT + GROUP_GAP + lines.len() as f32 * ROW_HEIGHT;
            // Groups stay in order; the first column takes the first half.
            let total: f32 = found.iter().map(|(_, lines)| size(lines)).sum();
            let mut filled = 0.0;
            let split = (found.iter())
                .position(|(_, lines)| {
                    let half = filled + size(lines) / 2.0 > total / 2.0 && filled > 0.0;
                    filled += size(lines);
                    half
                })
                .unwrap_or(found.len());
            egui::ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    if found.is_empty() {
                        dialog_note(ui, "No shortcut matches.");
                    }
                    ui.horizontal_top(|ui| {
                        for (index, part) in [&found[..split], &found[split..]].iter().enumerate() {
                            if index > 0 {
                                ui.add_space(COLUMN_GAP);
                            }
                            ui.vertical(|ui| {
                                ui.set_width(COLUMN);
                                for (title, lines) in *part {
                                    shortcut_group(ui, title, lines, &palette);
                                }
                            });
                        }
                    });
                });
            if cfg!(target_os = "macos") {
                dialog_note(ui, "Ctrl is the ⌘ key.");
            }
            dialog_close(ui, false)
        });
        ctx.data_mut(|data| data.insert_temp(query_id, query));
        if close {
            self.close_dialogs();
        }
    }

    pub(super) fn show_about_dialog(&mut self, ctx: &egui::Context) {
        if !self.about_dialog_open {
            return;
        }
        let icon = self.art.app_icon(ctx);
        let focus = std::mem::take(&mut self.dialog_focus_pending);
        let close = dialog(ctx, "about", "About Mathcrab", 380.0, |ui| {
            ui.horizontal(|ui| {
                if let Some(texture) = icon {
                    ui.add(egui::Image::from_texture(texture).fit_to_exact_size(Vec2::splat(72.0)));
                    ui.add_space(10.0);
                }
                ui.vertical(|ui| {
                    ui.label(branding::version_line());
                    dialog_note(ui, "Live engineering calculations with units.");
                    dialog_note(ui, concat!("Licence: ", env!("CARGO_PKG_LICENSE")));
                    ui.hyperlink_to("Source code", env!("CARGO_PKG_REPOSITORY"));
                });
            });
            dialog_close(ui, focus)
        });
        if close {
            self.close_dialogs();
        }
    }

    pub(super) fn show_close_tab_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.workspace.pending_close().cloned() else {
            return;
        };
        let title = format!("Save {}?", pending.title);
        let mut discard = false;
        let (save, cancel) = dialog(ctx, "close-tab", &title, 380.0, |ui| {
            dialog_note(ui, "Closing it without saving loses the latest changes.");
            dialog_buttons(ui, "Save", "Save the worksheet, then close it", |ui| {
                discard = ui.add(Tool::text("Don't save").dialog()).clicked();
            })
        });
        if save {
            self.confirm_close_pending_save();
        } else if discard {
            self.confirm_close_pending_discard();
        } else if cancel {
            self.cancel_close_pending();
        }
    }

    pub(super) fn show_display_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.display_dialog else {
            return;
        };
        let focus = std::mem::take(&mut self.dialog_focus_pending);
        let width = 348.0;
        let (apply, cancel) = dialog(ctx, "display", "Display settings", width, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            dialog_heading(ui, "Theme");
            ui.horizontal(|ui| {
                for (theme, name) in [
                    (ThemePreference::System, "System"),
                    (ThemePreference::Light, "Light"),
                    (ThemePreference::Dark, "Dark"),
                ] {
                    let selected = draft.theme == theme;
                    let size = Vec2::new(112.0, 84.0);
                    let tile = choice_tile(ui, size, selected, name, |painter, rect, _, ink| {
                        theme_picture(painter, rect, theme);
                        painter.text(
                            Pos2::new(rect.center().x, rect.bottom() - 13.0),
                            egui::Align2::CENTER_CENTER,
                            name,
                            ui_font(12.5),
                            ink,
                        );
                    });
                    if focus && selected {
                        tile.request_focus();
                    }
                    if tile.clicked() {
                        draft.theme = theme;
                    }
                }
            });
            ui.add_space(4.0);
            dialog_check(ui, &mut draft.show_grid, "Show page grid");
            dialog_check(ui, &mut draft.reduce_motion, "Reduce motion");
            dialog_buttons(ui, "Apply", "Use and remember these settings", |_| {})
        });
        self.display_dialog = Some(draft);
        if apply {
            self.preferences.theme = draft.theme;
            self.preferences.reduce_motion = draft.reduce_motion;
            self.preferences.show_grid = draft.show_grid;
            self.persist_preferences();
            self.apply_theme(ctx);
            self.apply_display_preferences(ctx);
        }
        if apply || cancel {
            self.close_dialogs();
        }
    }

    pub(super) fn show_table_editor_dialog(&mut self, ctx: &egui::Context) {
        const CELL: f32 = 96.0;
        const LABEL: f32 = 46.0;
        let Some(mut editor) = self.table_editor.take() else {
            return;
        };
        let columns = editor.draft.columns.len();
        let widest = (ctx.content_rect().width() - 100.0).max(380.0);
        let width = (LABEL + columns as f32 * (CELL + 6.0) + 10.0).clamp(420.0, widest.min(900.0));
        let height = (ctx.content_rect().height() - 290.0).clamp(120.0, 420.0);
        let (apply, cancel) = dialog(ctx, "table-editor", "Edit table", width, |ui| {
            dialog_note(
                ui,
                "Each column becomes a vector with this name. The unit applies to all its values.",
            );
            ui.add_space(8.0);
            egui::ScrollArea::both().max_height(height).show(ui, |ui| {
                let label = |ui: &mut Ui, text: &str| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(LABEL, 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(LABEL);
                            dialog_heading(ui, text);
                        },
                    );
                };
                egui::Grid::new("mathcrab-table-editor-grid")
                    .spacing(Vec2::splat(6.0))
                    .show(ui, |ui| {
                        label(ui, "Name");
                        for (col, column) in editor.draft.columns.iter_mut().enumerate() {
                            dialog_field(ui, &mut column.name, "Name", CELL)
                                .on_hover_text(format!("Name of column {}", col + 1));
                        }
                        ui.end_row();
                        label(ui, "Unit");
                        for (col, column) in editor.draft.columns.iter_mut().enumerate() {
                            let mut unit = column.unit.clone().unwrap_or_default();
                            if dialog_field(ui, &mut unit, "No unit", CELL)
                                .on_hover_text(format!("Unit of column {}", col + 1))
                                .changed()
                            {
                                let unit = unit.trim();
                                column.unit = (!unit.is_empty()).then(|| unit.to_owned());
                            }
                        }
                        ui.end_row();
                        for (row, values) in editor.draft.rows.iter_mut().enumerate() {
                            label(ui, &(row + 1).to_string());
                            for value in values.iter_mut() {
                                let field = egui::DragValue::new(value).speed(1.0);
                                ui.add_sized(Vec2::new(CELL, 24.0), field);
                            }
                            ui.end_row();
                        }
                    });
            });
            dialog_buttons(ui, "Apply", "Update the table on the page", |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if ui.add(Tool::text("Add row").dialog()).clicked() {
                    editor.draft.rows.push(vec![0.0; columns]);
                }
                if ui.add(Tool::text("Add column").dialog()).clicked() {
                    editor.add_column();
                }
            })
        });
        self.table_editor = Some(editor);
        if cancel {
            self.cancel_table_editor();
        } else if apply {
            self.apply_table_editor();
        }
    }

    pub(super) fn show_hyperlink_dialog(&mut self, ctx: &egui::Context) {
        const WIDTH: f32 = 400.0;
        let Some(state) = self.hyperlink_dialog.as_mut() else {
            return;
        };
        let editing = state.dialog.original_url.is_some();
        let title = if editing { "Edit link" } else { "Insert link" };
        let mut remove = false;
        let mut submitted = false;
        let (apply, cancel) = dialog(ctx, "hyperlink", title, WIDTH, |ui| {
            let entered = |ui: &Ui, field: &egui::Response| {
                field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
            };
            dialog_heading(ui, "Address");
            let address = dialog_field(ui, &mut state.dialog.url, "https://example.com", WIDTH)
                .on_hover_text("A web address, or # and the name of a bookmark");
            if std::mem::take(&mut state.focus_address) {
                address.request_focus();
            }
            if address.changed() {
                state.dialog.error = None;
            }
            submitted |= entered(ui, &address);
            ui.add_space(8.0);
            dialog_heading(ui, "Text to show");
            let text = ui
                .add_enabled_ui(state.dialog.can_edit_text, |ui| {
                    dialog_field(ui, &mut state.dialog.text, "Same as the address", WIDTH)
                })
                .inner;
            submitted |= entered(ui, &text);
            if let Some(error) = &state.dialog.error {
                ui.add_space(6.0);
                let palette = Palette::for_theme(ui.visuals().dark_mode);
                ui.colored_label(palette.status_error, error);
            }
            let action = if editing { "Update" } else { "Insert" };
            dialog_buttons(ui, action, "Link the selected text", |ui| {
                if editing {
                    remove = ui.add(Tool::text("Remove link").dialog()).clicked();
                }
            })
        });
        let region_id = state.region_id;
        let active = self.editor.active_region() == Some(region_id);
        let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
        if cancel || remove || escape {
            if remove && active {
                self.apply_rich_edit("remove hyperlink", |editor| editor.remove_hyperlink());
            }
            self.hyperlink_dialog = None;
            return;
        }
        if !(apply || submitted) || !state.dialog.validate() || !active {
            return;
        }
        let url = state.dialog.url.trim().to_owned();
        let text = Some(state.dialog.text.trim().to_owned()).filter(|text| !text.is_empty());
        let mut error = None;
        let done = match state.dialog.operation() {
            HyperlinkOperation::Delete => {
                self.apply_rich_edit("remove hyperlink", |editor| editor.remove_hyperlink())
            }
            HyperlinkOperation::Insert | HyperlinkOperation::Edit => {
                self.apply_rich_edit("insert hyperlink", |editor| {
                    error = editor.apply_hyperlink(&url, text.as_deref()).err();
                    error.is_none()
                })
            }
            HyperlinkOperation::None => false,
        };
        if done {
            self.hyperlink_dialog = None;
        } else if let Some(state) = self.hyperlink_dialog.as_mut()
            && error.is_some()
        {
            state.dialog.error = error;
        }
    }
}

/// A small window in the colours of `theme`; System shows both halves.
fn theme_picture(painter: &egui::Painter, tile: Rect, theme: ThemePreference) {
    let window = Rect::from_min_max(
        tile.min + Vec2::new(12.0, 11.0),
        Pos2::new(tile.right() - 12.0, tile.bottom() - 27.0),
    );
    let halves = match theme {
        ThemePreference::Light => vec![(window, false)],
        ThemePreference::Dark => vec![(window, true)],
        ThemePreference::System => {
            let (left, right) = window.split_left_right_at_fraction(0.5);
            vec![(left, false), (right, true)]
        }
    };
    for (half, dark) in halves {
        let palette = Palette::for_theme(dark);
        let painter = painter.with_clip_rect(half);
        painter.rect_filled(window, 4.0, palette.canvas_bg);
        let bar = Rect::from_min_size(window.min, Vec2::new(window.width(), 11.0));
        painter.rect_filled(bar, 4.0, palette.ribbon);
        let page = Rect::from_min_max(window.min + Vec2::new(18.0, 16.0), window.max);
        let page = page.with_max_x(window.right() - 18.0);
        painter.rect_filled(page, 0.0, palette.page);
        let ink = Stroke::new(1.5, palette.ink);
        painter.hline(page.shrink(6.0).x_range(), page.top() + 7.0, ink);
        painter.hline(page.left() + 6.0..=page.center().x, page.top() + 13.0, ink);
    }
    let border = Palette::for_theme(theme == ThemePreference::Dark).field_border;
    painter.rect_stroke(window, 4.0, Stroke::new(1.0, border), StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations_split_into_single_keys() {
        assert_eq!(caps("Ctrl+Shift+T"), ["Ctrl", "Shift", "T"]);
        assert_eq!(caps("Ctrl++"), ["Ctrl", "+"]);
        assert_eq!(caps("F5"), ["F5"]);
    }

    #[test]
    fn search_finds_names_keys_and_groups() {
        let find = |query: &str| -> Vec<&str> {
            (shortcuts::groups().iter())
                .flat_map(|group| lines(group, query))
                .map(|line| line.name)
                .collect()
        };
        assert_eq!(find("ctrl+enter"), ["New page"]);
        assert!(find("TRANSP").contains(&"Transpose"));
        assert!(find("programs").len() > 8);
        let calculate = lines(&shortcuts::groups()[1], "calculate");
        assert_eq!(calculate[0].keys, ["F5", "F9", "Ctrl+F5"]);
    }
}
