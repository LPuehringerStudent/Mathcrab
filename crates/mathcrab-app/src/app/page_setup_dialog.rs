//! The Page setup window: paper, orientation and margins beside a picture of
//! the page they give.

use eframe::egui::{self, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use mathcrab_document::GridSize;

use super::chrome::{Tool, ui_font};
use super::dialogs::{
    choice_tile, dialog, dialog_buttons, dialog_check, dialog_heading, paint_two_lines,
};
use super::menus::NumberField;
use super::{MathcrabApp, Palette};
use crate::number_entry::NumberRule;
use crate::page_grid::PageGrid;
use crate::page_setup::{MAX_MARGIN_PT, MarginPreset, PageOrientation, PageSetup, PageSize};

const PREVIEW_WIDTH: f32 = 208.0;
const SETTINGS_WIDTH: f32 = 372.0;
const COLUMN_GAP: f32 = 24.0;
const TILE_GAP: f32 = 6.0;

/// What the open window will apply.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PageSetupDraft {
    setup: PageSetup,
    /// Also use the setup for new worksheets.
    remember: bool,
}

impl MathcrabApp {
    /// Open the Page setup window with the pages of this worksheet.
    pub fn open_page_setup_dialog(&mut self) {
        self.finish_editing();
        self.close_dialogs();
        let page = self.document.worksheet.pages.first().copied();
        let setup = page
            .and_then(|page| PageSetup::of_page(page, self.effective_margins()))
            .unwrap_or(self.preferences.page_setup)
            .sanitized();
        self.page_setup_dialog = Some(PageSetupDraft {
            setup,
            // A file someone made does not silently change your own default.
            remember: self.document.path.is_none(),
        });
        self.dialog_focus_pending = true;
    }

    /// Give every page of the worksheet this setup as one undo step, and use
    /// it for new worksheets when `remember` is set. Returns whether the
    /// worksheet changed.
    pub fn apply_page_setup(&mut self, setup: PageSetup, remember: bool) -> bool {
        let default = self.preferences.page_setup;
        let changed = self.update_page_setup(setup, true);
        if !remember {
            self.preferences.page_setup = default;
            self.persist_preferences();
        }
        changed
    }

    pub(super) fn show_page_setup_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.page_setup_dialog else {
            return;
        };
        let focus = std::mem::take(&mut self.dialog_focus_pending);
        let width = PREVIEW_WIDTH + COLUMN_GAP + SETTINGS_WIDTH;
        let (apply, cancel) = dialog(ctx, "page-setup", "Page setup", width, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                // Painted last, when the height of the settings is known.
                let (preview, _) =
                    ui.allocate_exact_size(Vec2::new(PREVIEW_WIDTH, 0.0), Sense::hover());
                ui.add_space(COLUMN_GAP);
                let settings = ui.vertical(|ui| {
                    ui.set_width(SETTINGS_WIDTH);
                    settings(ui, &mut draft, focus);
                });
                let height = settings.response.rect.height();
                let area = Rect::from_min_size(preview.min, Vec2::new(PREVIEW_WIDTH, height));
                page_preview(ui, area, &draft.setup.sanitized());
            });
            dialog_buttons(
                ui,
                "Apply",
                "Change every page of this worksheet; Ctrl+Z undoes it",
                |ui| {
                    let reset = Tool::text("Reset").dialog();
                    let reset = ui.add(reset);
                    if reset
                        .on_hover_text("Letter, portrait, normal margins")
                        .clicked()
                    {
                        draft.setup = PageSetup::default();
                    }
                },
            )
        });
        self.page_setup_dialog = Some(draft);
        if apply {
            self.apply_page_setup(draft.setup, draft.remember);
        }
        if apply || cancel {
            self.close_dialogs();
        }
    }
}

fn settings(ui: &mut Ui, draft: &mut PageSetupDraft, focus: bool) {
    ui.spacing_mut().item_spacing = Vec2::splat(TILE_GAP);
    let setup = &mut draft.setup;
    for (heading, sizes) in [
        ("Metric paper, in mm", &PageSize::METRIC[..]),
        ("US paper, in inches", &PageSize::US[..]),
    ] {
        dialog_heading(ui, heading);
        ui.horizontal(|ui| {
            for &size in sizes {
                let selected = setup.size == size;
                let (width, height) = size.portrait_dimensions();
                let detail = format!("{width} × {height}");
                let tile = choice_tile(
                    ui,
                    tile_size(sizes.len(), 42.0),
                    selected,
                    size.label(),
                    |painter, rect, palette, ink| {
                        let detail = (detail.as_str(), palette.chrome_muted);
                        paint_two_lines(painter, rect, (size.label(), ink), detail);
                    },
                );
                if focus && selected {
                    tile.request_focus();
                }
                if tile.clicked() {
                    *setup = setup.with_size(size);
                }
            }
        });
        ui.add_space(4.0);
    }

    dialog_heading(ui, "Orientation");
    ui.horizontal(|ui| {
        for orientation in [PageOrientation::Portrait, PageOrientation::Landscape] {
            let sheet = match orientation {
                PageOrientation::Portrait => Vec2::new(14.0, 19.0),
                PageOrientation::Landscape => Vec2::new(19.0, 14.0),
            };
            let tile = choice_tile(
                ui,
                tile_size(2, 34.0),
                setup.orientation == orientation,
                orientation.label(),
                |painter, rect, palette, ink| {
                    paint_sheet_label(painter, rect, sheet, 0.0, orientation.label(), palette, ink);
                },
            );
            if tile.clicked() {
                setup.orientation = orientation;
            }
        }
    });
    ui.add_space(4.0);

    let unit = if setup.size.is_us() { "inches" } else { "mm" };
    dialog_heading(ui, &format!("Margins, in {unit}"));
    let current = setup.margin_preset();
    ui.horizontal(|ui| {
        for preset in MarginPreset::ALL {
            let inset = match preset {
                MarginPreset::Narrow => 2.0,
                MarginPreset::Normal => 3.5,
                MarginPreset::Wide => 5.0,
            };
            let sheet = Vec2::new(16.0, 20.0);
            let tile = choice_tile(
                ui,
                tile_size(3, 34.0),
                current == Some(preset),
                preset.label(),
                |painter, rect, palette, ink| {
                    paint_sheet_label(painter, rect, sheet, inset, preset.label(), palette, ink);
                },
            );
            if tile.clicked() {
                setup.margins = preset.margins(setup.size);
            }
        }
    });
    let size = setup.size;
    let margins = &mut setup.margins;
    for pair in [
        [
            ("Top margin", &mut margins.top),
            ("Bottom margin", &mut margins.bottom),
        ],
        [
            ("Left margin", &mut margins.left),
            ("Right margin", &mut margins.right),
        ],
    ] {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (index, (name, value)) in pair.into_iter().enumerate() {
                let half = (SETTINGS_WIDTH - COLUMN_GAP) / 2.0;
                let label_width = half - NumberField::BOX_WIDTH;
                if index > 0 {
                    ui.add_space(COLUMN_GAP);
                }
                margin_field(ui, name, value, size, label_width);
            }
        });
    }
    ui.add_space(4.0);
    dialog_check(ui, &mut draft.remember, "Use for new worksheets too");
}

/// Size of one of `count` tiles that fill a row.
fn tile_size(count: usize, height: f32) -> Vec2 {
    let gaps = TILE_GAP * (count - 1) as f32;
    Vec2::new((SETTINGS_WIDTH - gaps) / count as f32, height)
}

fn margin_field(ui: &mut Ui, name: &str, value: &mut f32, size: PageSize, label_width: f32) {
    let unit = f64::from(size.unit_pt());
    let (decimals, step) = if size.is_us() {
        (100.0, 0.1)
    } else {
        (10.0, 1.0)
    };
    let round = |value: f64| (value * decimals).round() / decimals;
    let field = NumberField {
        name,
        hint: "Distance from the edge of the paper to the squares",
        value: round(f64::from(*value) / unit),
        default: None,
        rule: NumberRule::length(0.0, round(f64::from(MAX_MARGIN_PT) / unit), step),
        label_width,
    };
    if let Some(typed) = field.show(ui) {
        *value = (typed * unit) as f32;
    }
}

/// Small sheet of paper with its margins, and a name beside it.
fn paint_sheet_label(
    painter: &egui::Painter,
    rect: Rect,
    sheet: Vec2,
    inset: f32,
    name: &str,
    palette: &Palette,
    ink: egui::Color32,
) {
    let text = painter.layout_no_wrap(name.to_owned(), ui_font(12.5), ink);
    let slot = 20.0;
    let left = rect.center().x - (slot + 8.0 + text.size().x) / 2.0;
    let paper = Rect::from_center_size(Pos2::new(left + slot / 2.0, rect.center().y), sheet);
    let outline = Stroke::new(1.2, ink);
    painter.rect(paper, 1.5, palette.page, outline, StrokeKind::Inside);
    if inset > 0.0 {
        let content = paper.shrink(inset);
        painter.rect_filled(content, 0.0, palette.icon_accent.gamma_multiply(0.55));
    }
    let at = Pos2::new(left + slot + 8.0, rect.center().y - text.size().y / 2.0);
    painter.galley(at, text, ink);
}

/// The page to scale, with its squares, above a line that describes it.
fn page_preview(ui: &mut Ui, area: Rect, setup: &PageSetup) {
    const CAPTION: f32 = 54.0;
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let painter = ui.painter().clone();
    painter.rect_filled(area, 8.0, palette.canvas_bg);
    let page = setup.page();
    let margins = setup.margins.fitted_to_grid(page);
    let grid = PageGrid::new(page, margins, GridSize::Standard);

    let room = area.with_max_y(area.max.y - CAPTION).shrink(18.0);
    let scale = (room.width() / page.width).min(room.height() / page.height);
    let sheet = Rect::from_center_size(room.center(), Vec2::new(page.width, page.height) * scale);
    painter.add(
        egui::Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: palette.page_shadow,
        }
        .as_shape(sheet, 1.0),
    );
    painter.rect_filled(sheet, 1.0, palette.page);
    let squares = grid.rect();
    let content = Rect::from_min_size(
        sheet.min + Vec2::new(squares.x, squares.y) * scale,
        Vec2::new(squares.width, squares.height) * scale,
    );
    let cell = grid.cell * scale;
    let line = |index: i32, count: i32| {
        let strong = index % grid.major == 0 || index == count;
        // Squares this small would only be a gray wash.
        (strong || cell >= 2.5).then(|| {
            let color = if strong {
                palette.grid_major
            } else {
                palette.grid_minor
            };
            Stroke::new(1.0, color)
        })
    };
    for index in 0..=grid.columns {
        if let Some(stroke) = line(index, grid.columns) {
            let x = content.left() + index as f32 * cell;
            painter.vline(x, content.y_range(), stroke);
        }
    }
    for index in 0..=grid.rows {
        if let Some(stroke) = line(index, grid.rows) {
            let y = content.top() + index as f32 * cell;
            painter.hline(content.x_range(), y, stroke);
        }
    }

    let square = if setup.size.is_us() { "0.2 in" } else { "5 mm" };
    let lines = [
        (setup.to_string(), palette.chrome_ink, 12.5, 30.0),
        (
            format!("{} × {} squares of {square}", grid.columns, grid.rows),
            palette.chrome_muted,
            11.0,
            13.0,
        ),
    ];
    for (text, color, size, up) in lines {
        let rect = Rect::from_center_size(
            Pos2::new(area.center().x, area.max.y - up),
            Vec2::new(area.width(), 16.0),
        );
        let mut line = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let text = egui::RichText::new(text).font(ui_font(size)).color(color);
        line.centered_and_justified(|ui| ui.add(egui::Label::new(text).selectable(false)));
    }
}
