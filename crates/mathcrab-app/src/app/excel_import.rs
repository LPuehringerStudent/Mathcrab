//! Picking the cells of an Excel file: a preview to select in, which becomes a
//! definition with `READEXCEL`.

use eframe::egui::{Align2, Color32, Rect, Sense, Vec2, pos2, vec2};
use mathcrab_io::{A1Range, CellValue, IoPolicy, Matrix, list_excel_sheets, read_excel};

use super::chrome::{MenuRow, Tool, tool_menu, ui_font};
use super::dialogs::{dialog, dialog_buttons, dialog_field, dialog_heading, dialog_note};
use super::*;
use crate::controls;

const WIDTH: f32 = 640.0;
const CELL: Vec2 = Vec2::new(84.0, 22.0);
/// Width of the row numbers.
const NUMBERS: f32 = 48.0;
const GRID_HEIGHT: f32 = 266.0;
/// Rows and columns that are shown even if the sheet has less.
const FEWEST: (usize, usize) = (11, 7);

/// Cells `(row, column)` from the first to the last, counted from 0.
type Cells = ((usize, usize), (usize, usize));

/// The Excel file being picked from.
#[derive(Debug, Clone)]
pub(super) struct ExcelImport {
    /// Path the definition uses, relative to the worksheet.
    file: String,
    sheets: Vec<String>,
    sheet: usize,
    /// All cells of the chosen sheet, or why they cannot be shown.
    cells: Result<Matrix, String>,
    /// Typed or selected range, empty for the whole sheet.
    range: String,
    /// Cell where the selection began.
    anchor: Option<(usize, usize)>,
    /// Name of the definition.
    name: String,
    error: Option<String>,
}

impl ExcelImport {
    fn open(policy: &IoPolicy, file: String, name: String) -> Result<Self, String> {
        let sheets = list_excel_sheets(policy, &file).map_err(|error| error.to_string())?;
        if sheets.is_empty() {
            return Err("The file has no sheets".to_owned());
        }
        let mut import = Self {
            file,
            sheets,
            sheet: 0,
            cells: Err(String::new()),
            range: String::new(),
            anchor: None,
            name,
            error: None,
        };
        import.choose_sheet(policy, 0);
        Ok(import)
    }

    fn choose_sheet(&mut self, policy: &IoPolicy, sheet: usize) {
        self.sheet = sheet;
        self.range.clear();
        self.anchor = None;
        self.error = None;
        let selection = quoted_sheet(&self.sheets[sheet]);
        self.cells = read_excel(policy, &self.file, &selection).map_err(|error| error.to_string());
    }

    /// The selected cells, `None` for the whole sheet.
    fn selected(&self) -> Result<Option<Cells>, String> {
        if self.range.trim().is_empty() {
            return Ok(None);
        }
        let range = A1Range::parse(&self.range)
            .map_err(|_| "Enter a range such as A1:C10, or nothing for the whole sheet")?;
        let index = |number: u32| number as usize - 1;
        Ok(Some((
            (index(range.start_row), index(range.start_col)),
            (index(range.end_row), index(range.end_col)),
        )))
    }

    fn select(&mut self, from: (usize, usize), to: (usize, usize)) {
        let first = (from.0.min(to.0), from.1.min(to.1));
        let last = (from.0.max(to.0), from.1.max(to.1));
        let name = |(row, column)| format!("{}{}", column_name(column), row + 1);
        self.range = if first == last {
            name(first)
        } else {
            format!("{}:{}", name(first), name(last))
        };
        self.error = None;
    }

    /// Rows and columns of the sheet that have something in them.
    fn used(&self) -> (usize, usize) {
        let cells = self.cells.as_ref().ok();
        cells.map_or((0, 0), |cells| (cells.rows(), cells.cols()))
    }

    /// How many cells the definition reads.
    fn size(&self) -> (usize, usize) {
        match self.selected() {
            Ok(Some((first, last))) => (last.0 - first.0 + 1, last.1 - first.1 + 1),
            _ => self.used(),
        }
    }

    /// Second argument of `READEXCEL`.
    fn selection(&self) -> String {
        let sheet = quoted_sheet(&self.sheets[self.sheet]);
        match self.range.trim() {
            "" => sheet,
            range => format!("{sheet}!{}", range.to_ascii_uppercase()),
        }
    }

    fn statement(&self) -> Result<Statement, String> {
        self.selected()?;
        self.cells.clone()?;
        let source = format!("{} := 0", self.name.trim());
        let Ok(Statement::Define { name, .. }) = mathcrab_parser::parse_statement(&source) else {
            return Err("The name must be a variable such as data".to_owned());
        };
        Ok(controls::excel_import_statement(
            &self.file,
            &self.selection(),
            &name,
        ))
    }
}

/// Sheet name as Excel writes it in front of a range.
fn quoted_sheet(name: &str) -> String {
    let plain = name.chars().all(|c| c.is_alphanumeric() || c == '_');
    if plain && !name.is_empty() {
        name.to_owned()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// `A` for the first column, `AA` after `Z`.
fn column_name(mut column: usize) -> String {
    let mut name = String::new();
    loop {
        let letter = (column % 26) as u8;
        name.insert(0, char::from(b'A' + letter));
        if column < 26 {
            return name;
        }
        column = column / 26 - 1;
    }
}

fn shown(cell: &CellValue) -> String {
    match cell {
        CellValue::Empty => String::new(),
        CellValue::Number(number) => {
            let plain = number.to_string();
            if plain.len() <= 11 {
                plain
            } else {
                format!("{number:.5e}")
            }
        }
        CellValue::Text(text) => text.replace(['\n', '\t'], " "),
        CellValue::Bool(true) => "TRUE".to_owned(),
        CellValue::Bool(false) => "FALSE".to_owned(),
    }
}

/// The sheet with its row numbers and column letters, which stay in view.
fn sheet_preview(ui: &mut egui::Ui, import: &mut ExcelImport) {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let used = import.used();
    // Two free rows and columns show that the sheet ends there.
    let rows = (used.0 + 2).max(FEWEST.0);
    let columns = (used.1 + 2).max(FEWEST.1);
    let whole = import.selected() == Ok(None);
    let selected = match import.selected() {
        Ok(Some(cells)) => Some(cells),
        Ok(None) if used.0 > 0 => Some(((0, 0), (used.0 - 1, used.1 - 1))),
        _ => None,
    };
    let size = vec2(WIDTH, GRID_HEIGHT);
    let (outer, _) = ui.allocate_exact_size(size, Sense::hover());
    let body = Rect::from_min_max(outer.min + vec2(NUMBERS, CELL.y), outer.max);
    let mut area = ui.new_child(egui::UiBuilder::new().max_rect(body));
    let output = egui::ScrollArea::both()
        .id_salt((&import.file, import.sheet))
        .auto_shrink(false)
        .show_viewport(&mut area, |ui, _| {
            let size = vec2(columns as f32 * CELL.x, rows as f32 * CELL.y);
            let (all, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Grid, true, "Cells of the sheet")
            });
            let cell_at = |pos: egui::Pos2| {
                let at = pos - all.min;
                let index = |at: f32, step: f32, count: usize| {
                    ((at / step).max(0.0) as usize).min(count - 1)
                };
                (index(at.y, CELL.y, rows), index(at.x, CELL.x, columns))
            };
            let pressed = ui.input(|input| input.pointer.primary_pressed());
            if let Some(pos) = response.interact_pointer_pos()
                && (response.dragged() || response.clicked() || pressed)
            {
                let cell = cell_at(pos);
                let extend = ui.input(|input| input.modifiers.shift) && !response.dragged();
                if pressed && !extend || import.anchor.is_none() {
                    import.anchor = Some(cell);
                }
                import.select(import.anchor.unwrap_or(cell), cell);
                let min = all.min + vec2(cell.1 as f32 * CELL.x, cell.0 as f32 * CELL.y);
                ui.scroll_to_rect(Rect::from_min_size(min, CELL), None);
            }
            let clip = ui.clip_rect();
            let painter = ui.painter();
            painter.rect_filled(clip, 0.0, palette.field);
            let (first, last) = (cell_at(clip.min), cell_at(clip.max));
            for row in first.0..=last.0 {
                for column in first.1..=last.1 {
                    let min = all.min + vec2(column as f32 * CELL.x, row as f32 * CELL.y);
                    let rect = Rect::from_min_size(min, CELL);
                    let inside = selected.is_some_and(|(from, to)| {
                        (from.0..=to.0).contains(&row) && (from.1..=to.1).contains(&column)
                    });
                    if inside {
                        painter.rect_filled(rect, 0.0, palette.selection_fill);
                    }
                    let line = Stroke::new(1.0, palette.field_border.gamma_multiply(0.45));
                    painter.line_segment([rect.right_top(), rect.right_bottom()], line);
                    painter.line_segment([rect.left_bottom(), rect.right_bottom()], line);
                    let value = (import.cells.as_ref().ok())
                        .and_then(|cells| cells.get(row, column))
                        .filter(|cell| !cell.is_empty());
                    let Some(value) = value else { continue };
                    let (x, align) = match value {
                        CellValue::Number(_) => (rect.right() - 6.0, Align2::RIGHT_CENTER),
                        _ => (rect.left() + 6.0, Align2::LEFT_CENTER),
                    };
                    painter
                        .with_clip_rect(rect.shrink2(vec2(3.0, 0.0)).intersect(clip))
                        .text(
                            pos2(x, rect.center().y),
                            align,
                            shown(value),
                            ui_font(12.0),
                            palette.chrome_ink,
                        );
                }
            }
            if let Some((from, to)) = selected {
                let corner = |(row, column): (usize, usize)| {
                    all.min + vec2(column as f32 * CELL.x, row as f32 * CELL.y)
                };
                let rect = Rect::from_min_max(corner(from), corner((to.0 + 1, to.1 + 1)));
                let border = Stroke::new(if whole { 1.0 } else { 1.5 }, palette.selection_border);
                painter.rect_stroke(rect, 0.0, border, egui::StrokeKind::Inside);
            }
            all.min
        });
    let origin = output.inner;
    let visible = output.inner_rect;

    // The headers: click for a whole column or row, the corner for all.
    let painter = ui.painter_at(outer);
    let header = |rect: Rect, clip: Rect, text: &str, active: bool| {
        let painter = painter.with_clip_rect(clip);
        let fill = if active {
            palette.accent_fill
        } else {
            palette.chrome
        };
        painter.rect_filled(rect, 0.0, fill);
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(0.5, palette.field_border),
            egui::StrokeKind::Inside,
        );
        let ink: Color32 = if active {
            palette.accent_text
        } else {
            palette.chrome_muted
        };
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            ui_font(11.5),
            ink,
        );
    };
    let top = Rect::from_min_max(
        pos2(visible.left(), outer.top()),
        pos2(visible.right(), body.top()),
    );
    let left = Rect::from_min_max(
        pos2(outer.left(), visible.top()),
        pos2(body.left(), visible.bottom()),
    );
    let first = |offset: f32, step: f32| (offset / step).max(0.0) as usize;
    for column in first(visible.left() - origin.x, CELL.x)..columns {
        let min = pos2(origin.x + column as f32 * CELL.x, outer.top());
        if min.x >= visible.right() {
            break;
        }
        let active = selected.is_some_and(|(from, to)| (from.1..=to.1).contains(&column));
        header(
            Rect::from_min_size(min, CELL),
            top,
            &column_name(column),
            active,
        );
    }
    for row in first(visible.top() - origin.y, CELL.y)..rows {
        let min = pos2(outer.left(), origin.y + row as f32 * CELL.y);
        if min.y >= visible.bottom() {
            break;
        }
        let active = selected.is_some_and(|(from, to)| (from.0..=to.0).contains(&row));
        let rect = Rect::from_min_size(min, vec2(NUMBERS, CELL.y));
        header(rect, left, &(row + 1).to_string(), active);
    }
    let corner = Rect::from_min_size(outer.min, vec2(NUMBERS, CELL.y));
    header(corner, corner, "", whole);
    let last = (used.0.max(1) - 1, used.1.max(1) - 1);
    let click = |name: &str, rect: Rect| {
        let response = ui.interact(rect, ui.scope_id().with(name), Sense::click_and_drag());
        let pressed = ui.input(|input| input.pointer.primary_down());
        response
            .interact_pointer_pos()
            .filter(|_| pressed || response.clicked())
    };
    let columns_at = |pos: egui::Pos2| first(pos.x - origin.x, CELL.x).min(columns - 1);
    let rows_at = |pos: egui::Pos2| first(pos.y - origin.y, CELL.y).min(rows - 1);
    if let Some(pos) = click("columns", top) {
        let column = columns_at(pos);
        if ui.input(|input| input.pointer.primary_pressed()) {
            import.anchor = Some((0, column));
        }
        let from = import.anchor.map_or(column, |(_, column)| column);
        import.select((0, from), (last.0, column));
    }
    if let Some(pos) = click("rows", left) {
        let row = rows_at(pos);
        if ui.input(|input| input.pointer.primary_pressed()) {
            import.anchor = Some((row, 0));
        }
        let from = import.anchor.map_or(row, |(row, _)| row);
        import.select((from, 0), (row, last.1));
    }
    if click("corner", corner).is_some() {
        import.range.clear();
        import.error = None;
    }
    ui.painter().rect_stroke(
        outer,
        3.0,
        Stroke::new(1.0, palette.field_border),
        egui::StrokeKind::Outside,
    );
}

impl MathcrabApp {
    /// Show the cells of an Excel file to pick from.
    pub fn open_excel_import(&mut self, path: &Path) -> bool {
        let policy = controls::worksheet_io_policy(self.document.path.as_deref());
        let name = controls::unique_control_variable(
            &self.document.worksheet,
            DataImportKind::Excel.default_variable(),
        );
        let opened = controls::relative_worksheet_path(path, self.document.path.as_deref())
            .and_then(|file| ExcelImport::open(&policy, file, name));
        match opened {
            Ok(import) => {
                self.status_error = None;
                self.excel_import = Some(import);
                true
            }
            Err(error) => {
                self.status_error = Some(format!("Cannot read the Excel file: {error}"));
                false
            }
        }
    }

    pub(super) fn show_excel_import(&mut self, ctx: &egui::Context) {
        let Some(mut import) = self.excel_import.take() else {
            return;
        };
        let mut browse = false;
        let mut sheet = None;
        let (apply, cancel) = dialog(ctx, "excel-import", "Excel data", WIDTH, |ui| {
            let row = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(vec2(WIDTH, 30.0), row, |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(&import.file);
                browse = ui.add(Tool::text("Browse…").dialog()).clicked();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let current = import.sheets[import.sheet].as_str();
                    let tool = Tool::text(current).field(180.0);
                    tool_menu(ui, tool, "Sheet", |ui| {
                        for (index, name) in import.sheets.iter().enumerate() {
                            if ui
                                .add(MenuRow::choice(name, index == import.sheet))
                                .clicked()
                            {
                                sheet = Some(index);
                                ui.close();
                            }
                        }
                    });
                    ui.label("Sheet");
                });
            });
            ui.add_space(8.0);
            sheet_preview(ui, &mut import);
            ui.add_space(10.0);
            let half = (WIDTH - 16.0) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.vertical(|ui| {
                    ui.set_width(half);
                    dialog_heading(ui, "Range");
                    if dialog_field(ui, &mut import.range, "Whole sheet", half).changed() {
                        import.error = None;
                    }
                });
                ui.vertical(|ui| {
                    ui.set_width(half);
                    dialog_heading(ui, "Name");
                    if dialog_field(ui, &mut import.name, "data", half).changed() {
                        import.error = None;
                    }
                });
            });
            ui.add_space(4.0);
            let error = (import.error.clone())
                .or_else(|| import.cells.clone().err())
                .or_else(|| import.selected().err());
            match error {
                Some(error) => {
                    let palette = Palette::for_theme(ui.visuals().dark_mode);
                    ui.colored_label(palette.status_error, error);
                }
                None => {
                    let (rows, columns) = import.size();
                    let rows = document_regions::counted(rows, "row");
                    let columns = document_regions::counted(columns, "column");
                    dialog_note(ui, &format!("{rows}, {columns}. Empty cells become NaN."));
                }
            }
            dialog_buttons(
                ui,
                "Insert",
                "Insert a definition with these cells (Enter)",
                |_| {},
            )
        });
        if let Some(sheet) = sheet {
            let policy = controls::worksheet_io_policy(self.document.path.as_deref());
            import.choose_sheet(&policy, sheet);
        }
        let key = |key| ctx.input(|input| input.key_pressed(key));
        if cancel || key(egui::Key::Escape) {
            return;
        }
        if browse && let Some(path) = self.pick_data_file(DataImportKind::Excel) {
            let policy = controls::worksheet_io_policy(self.document.path.as_deref());
            let opened = controls::relative_worksheet_path(&path, self.document.path.as_deref())
                .and_then(|file| ExcelImport::open(&policy, file, import.name.clone()));
            match opened {
                Ok(opened) => import = opened,
                Err(error) => import.error = Some(error),
            }
        }
        if apply || key(egui::Key::Enter) {
            match import.statement() {
                Ok(statement) => {
                    self.insert_data_definition(statement);
                    return;
                }
                Err(error) => import.error = Some(error),
            }
        }
        self.excel_import = Some(import);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_are_named_like_in_excel() {
        for (column, name) in [(0, "A"), (25, "Z"), (26, "AA"), (701, "ZZ"), (702, "AAA")] {
            assert_eq!(column_name(column), name);
        }
    }

    #[test]
    fn sheet_names_are_quoted_when_needed() {
        assert_eq!(quoted_sheet("Sheet1"), "Sheet1");
        assert_eq!(quoted_sheet("Größe"), "Größe");
        assert_eq!(quoted_sheet("My data"), "'My data'");
        assert_eq!(quoted_sheet("Bob's!"), "'Bob''s!'");
    }
}
