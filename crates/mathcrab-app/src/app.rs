//! egui/eframe adapter for the Mathcrab desktop shell.
//!
//! State mutation, document loading, evaluation and coordinate transforms live
//! in the toolkit-free modules; this file only maps events to the view model
//! and paints the page canvas with egui's `Painter`.

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Color32, FontId, Pos2, Stroke, StrokeKind, Vec2,
    text::{LayoutJob, TextFormat},
};
use mathcrab_render::LayoutStyle;

use crate::domain::{
    Document, MATH_FONT_SIZE, REGION_PADDING, RESULT_FONT_SIZE, TEXT_FONT_SIZE, load_document,
};
use crate::prefs::{
    Preferences, ThemePreference, default_preferences_path, load_preferences, save_preferences,
};
use crate::render_bridge::{DrawOp, Point, Rect as DocRect, math_layout_to_draw_ops};
use crate::startup::StartupOptions;
use crate::view_model::{DEFAULT_PAN, ViewState, ViewportModel, WorksheetView};

/// Desktop application state and egui view.
#[derive(Debug)]
pub struct MathcrabApp {
    document: Document,
    sheet: WorksheetView,
    model: ViewportModel,
    preferences: Preferences,
    prefs_path: Option<PathBuf>,
    status_error: Option<String>,
    last_title: String,
    last_canvas_size: Vec2,
}

impl MathcrabApp {
    /// Construct the application using the default OS preferences path.
    pub fn new(options: StartupOptions) -> Self {
        Self::with_preferences_path(options, default_preferences_path())
    }

    /// Construct the application with an explicit (or disabled) preferences path.
    pub fn with_preferences_path(options: StartupOptions, prefs_path: Option<PathBuf>) -> Self {
        let preferences = prefs_path
            .as_deref()
            .map_or_else(Preferences::default, load_preferences);
        let blank = Document::new_blank();
        let sheet = WorksheetView::from_worksheet(&blank.worksheet);
        let mut app = Self {
            document: blank,
            sheet,
            model: ViewportModel::new(),
            preferences,
            prefs_path,
            status_error: None,
            last_title: String::new(),
            last_canvas_size: Vec2::new(800.0, 600.0),
        };
        app.model.view = ViewState::new(app.preferences.zoom, DEFAULT_PAN);
        app.sheet = WorksheetView::from_worksheet(&app.document.worksheet);
        if let Some(path) = options.open {
            app.open_path(path);
        }
        app
    }

    /// Current open document.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Current view model (zoom/pan and selection).
    pub fn view_model(&self) -> &ViewportModel {
        &self.model
    }

    /// Current display model for the open worksheet.
    pub fn sheet(&self) -> &WorksheetView {
        &self.sheet
    }

    /// Current preferences.
    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// Latest open/drop status error, if any.
    pub fn status_error(&self) -> Option<&str> {
        self.status_error.as_deref()
    }

    /// Open a `.mcrab` path, keeping the previous document on failure.
    ///
    /// Returns `true` when the document loaded; errors are stored in
    /// [`Self::status_error`] for the status bar instead of panicking.
    pub fn open_path(&mut self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        match load_document(path) {
            Ok(document) => {
                self.document = document;
                self.sheet = WorksheetView::from_worksheet(&self.document.worksheet);
                self.model.selected_region = None;
                self.model.view = ViewState::new(self.preferences.zoom, DEFAULT_PAN);
                self.status_error = None;
                self.last_title.clear();
                true
            }
            Err(error) => {
                self.status_error = Some(format!("Failed to open {}: {error}", path.display()));
                false
            }
        }
    }

    /// Handle a path dropped on the window.
    ///
    /// `.mcrab` files are opened; other extensions produce a clear error and
    /// leave the current document untouched.
    pub fn drop_path(&mut self, path: &Path) {
        let is_mcrab = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mcrab"));
        if is_mcrab {
            self.open_path(path);
        } else {
            self.status_error = Some(format!(
                "Unsupported dropped file {}: expected a .mcrab worksheet",
                path.display()
            ));
        }
    }

    /// Replace the current document with a blank worksheet.
    pub fn new_blank(&mut self) {
        self.document = Document::new_blank();
        self.sheet = WorksheetView::from_worksheet(&self.document.worksheet);
        self.model.selected_region = None;
        self.model.view = ViewState::new(self.preferences.zoom, DEFAULT_PAN);
        self.status_error = None;
        self.last_title.clear();
    }

    /// Open the native file dialog and load the picked `.mcrab` file.
    ///
    /// The dialog blocks the UI thread for M1 (native modal dialogs); the
    /// document load itself is fail-closed and reports errors in the status bar.
    pub fn open_with_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Mathcrab worksheet", &["mcrab"])
            .pick_file()
        {
            self.open_path(path);
        }
    }

    fn persist_preferences(&self) {
        if let Some(path) = &self.prefs_path {
            let _ = save_preferences(path, &self.preferences);
        }
    }

    fn sync_zoom_preference(&mut self) {
        let zoom = self.model.view.zoom();
        if (self.preferences.zoom - zoom).abs() > f32::EPSILON {
            self.preferences.zoom = zoom;
            self.persist_preferences();
        }
    }

    /// Render one frame of the application.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.apply_theme(&ctx);
        self.process_global_events(&ctx);
        self.update_window_title(&ctx);

        let mut open_clicked = false;
        let mut new_clicked = false;
        let mut zoom_in = false;
        let mut zoom_out = false;
        let mut zoom_reset = false;
        let mut theme_clicked = false;
        let mut dismiss_error = false;

        let theme_label = format!("Theme: {}", self.preferences.theme);
        let zoom_percent = (self.model.view.zoom() * 100.0).round() as i32;

        egui::Panel::top("mathcrab_toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Open…").clicked() {
                    open_clicked = true;
                }
                if ui.button("New").clicked() {
                    new_clicked = true;
                }
                ui.separator();
                if ui.button("Zoom −").clicked() {
                    zoom_out = true;
                }
                if ui.button(format!("{zoom_percent}%")).clicked() {
                    zoom_reset = true;
                }
                if ui.button("Zoom +").clicked() {
                    zoom_in = true;
                }
                ui.separator();
                if ui.button(&theme_label).clicked() {
                    theme_clicked = true;
                }
            });
        });

        if open_clicked {
            self.open_with_dialog();
        }
        if new_clicked {
            self.new_blank();
        }
        if zoom_out {
            self.zoom_from_center(1.0 / 1.1);
        }
        if zoom_in {
            self.zoom_from_center(1.1);
        }
        if zoom_reset {
            self.model.view.reset();
            self.sync_zoom_preference();
        }
        if theme_clicked {
            self.preferences.theme = self.preferences.theme.next();
            self.persist_preferences();
            self.apply_theme(&ctx);
        }

        let error_text = self.status_error.clone();
        let document_name = self.document.display_name();
        let region_count = self.sheet.regions.len();
        let selected = self.model.selected_region;
        let zoom = self.model.view.zoom();

        egui::Panel::bottom("mathcrab_status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(error) = &error_text {
                    ui.colored_label(Color32::from_rgb(200, 60, 60), format!("Error: {error}"));
                    if ui.button("Dismiss").clicked() {
                        dismiss_error = true;
                    }
                } else {
                    let selection = selected
                        .map_or_else(|| "No selection".to_string(), |id| format!("Region {id}"));
                    ui.label(format!(
                        "{document_name} · {region_count} region(s) · {selection} · {:.0}%",
                        zoom * 100.0
                    ));
                }
            });
        });
        if dismiss_error {
            self.status_error = None;
        }

        egui::CentralPanel::default().show(ui, |ui| {
            self.paint_canvas(ui);
        });
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        let preference = match self.preferences.theme {
            ThemePreference::System => egui::ThemePreference::System,
            ThemePreference::Light => egui::ThemePreference::Light,
            ThemePreference::Dark => egui::ThemePreference::Dark,
        };
        ctx.set_theme(preference);
    }

    fn process_global_events(&mut self, ctx: &egui::Context) {
        let dropped_paths: Vec<PathBuf> = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        for path in dropped_paths {
            self.drop_path(&path);
        }

        let (open, new) = ctx.input(|input| {
            let command = input.modifiers.command;
            (
                command && input.key_pressed(egui::Key::O),
                command && input.key_pressed(egui::Key::N),
            )
        });
        if open {
            self.open_with_dialog();
        }
        if new {
            self.new_blank();
        }
    }

    fn update_window_title(&mut self, ctx: &egui::Context) {
        let title = self.document.window_title();
        if title != self.last_title {
            self.last_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }

    fn zoom_from_center(&mut self, factor: f32) {
        let anchor = Point {
            x: self.last_canvas_size.x / 2.0,
            y: self.last_canvas_size.y / 2.0,
        };
        self.model.view.zoom_at(anchor, factor);
        self.sync_zoom_preference();
    }

    fn paint_canvas(&mut self, ui: &mut egui::Ui) {
        let available = ui.available_size();
        let (canvas_rect, response) =
            ui.allocate_exact_size(available, egui::Sense::click_and_drag());
        if canvas_rect.width() <= 0.0 || canvas_rect.height() <= 0.0 {
            return;
        }
        self.last_canvas_size = canvas_rect.size();

        // Keyboard zoom shortcuts work even without the pointer over the canvas.
        let (key_zoom_in, key_zoom_out, key_zoom_reset) = ui.input(|input| {
            let command = input.modifiers.command;
            (
                command
                    && (input.key_pressed(egui::Key::Plus) || input.key_pressed(egui::Key::Equals)),
                command && input.key_pressed(egui::Key::Minus),
                command && input.key_pressed(egui::Key::Num0),
            )
        });
        if key_zoom_in {
            self.zoom_from_center(1.1);
        }
        if key_zoom_out {
            self.zoom_from_center(1.0 / 1.1);
        }
        if key_zoom_reset {
            self.model.view.reset();
            self.sync_zoom_preference();
        }

        let canvas_min = canvas_rect.min;
        let pointer = ui.input(|input| input.pointer.hover_pos());
        let (scroll_delta, zoom_delta) =
            ui.input(|input| (input.smooth_scroll_delta, input.zoom_delta()));
        if let Some(pointer) = pointer
            && canvas_rect.contains(pointer)
        {
            let anchor = Point {
                x: pointer.x - canvas_min.x,
                y: pointer.y - canvas_min.y,
            };
            if (zoom_delta - 1.0).abs() > 1e-4 {
                self.model.view.zoom_at(anchor, zoom_delta);
                self.sync_zoom_preference();
            } else if scroll_delta != Vec2::ZERO {
                self.model.view.pan_by(scroll_delta.x, scroll_delta.y);
            }
        }

        if response.dragged_by(egui::PointerButton::Primary)
            || response.dragged_by(egui::PointerButton::Middle)
        {
            let delta = response.drag_delta();
            self.model.view.pan_by(delta.x, delta.y);
        }
        if response.clicked()
            && let Some(position) = response.interact_pointer_pos()
        {
            let canvas_point = Point {
                x: position.x - canvas_min.x,
                y: position.y - canvas_min.y,
            };
            self.model.select_at_canvas_point(&self.sheet, canvas_point);
        }

        let dark = ui.visuals().dark_mode;
        let palette = Palette::for_theme(dark);
        let painter = ui.painter_at(canvas_rect);
        painter.rect_filled(canvas_rect, 0.0, palette.canvas_bg);

        // Page backgrounds and borders.
        for page in &self.sheet.pages {
            let screen = doc_rect_to_screen(&self.model.view, page.rect(), canvas_min);
            if !screen.intersects(canvas_rect) {
                continue;
            }
            painter.rect_filled(screen, 1.0, palette.page);
            painter.rect_stroke(
                screen,
                1.0,
                Stroke::new(1.0, palette.page_border),
                StrokeKind::Inside,
            );
        }

        // Regions: background, clipped content, then accessibility node.
        for region in &self.sheet.regions {
            let doc_rect = self.sheet.region_rect(region);
            let screen = doc_rect_to_screen(&self.model.view, doc_rect, canvas_min);
            let selected = self.model.selected_region == Some(region.id);
            if screen.intersects(canvas_rect) {
                if selected {
                    painter.rect_filled(screen, 2.0, palette.selection_fill);
                }
                painter.rect_stroke(
                    screen,
                    2.0,
                    Stroke::new(
                        1.0,
                        if selected {
                            palette.selection_border
                        } else {
                            palette.region_border
                        },
                    ),
                    StrokeKind::Inside,
                );

                let clip = screen.intersect(canvas_rect);
                if clip.is_positive() {
                    let region_painter = painter.with_clip_rect(clip);
                    self.paint_region(&region_painter, region, canvas_min, palette);
                }
            }

            // Keep every region in the accessibility tree even when off-screen
            // so screen readers and tests can enumerate the whole worksheet.
            let accessibility_id = ui.make_persistent_id(("mathcrab-region", region.id));
            let region_response = ui.interact(screen, accessibility_id, egui::Sense::hover());
            let label = region.accessible_label();
            region_response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::accesskit::Role::Button,
                    true,
                    selected,
                    label.clone(),
                )
            });
        }
    }

    fn paint_region(
        &self,
        painter: &egui::Painter,
        region: &crate::domain::RegionDisplay,
        canvas_min: Pos2,
        palette: Palette,
    ) {
        let zoom = self.model.view.zoom();
        match &region.kind {
            crate::domain::RegionDisplayKind::Math {
                layout, outcome, ..
            } => {
                let page_origin = self.sheet.page_origin(region.page);
                let content_origin = Point {
                    x: page_origin.x + region.pos.x + REGION_PADDING,
                    y: page_origin.y + region.pos.y + REGION_PADDING,
                };
                let style = LayoutStyle::new(MATH_FONT_SIZE);
                let ops = math_layout_to_draw_ops(layout, &style, content_origin);
                paint_draw_ops(painter, canvas_min, &self.model.view, &ops, palette.ink);

                if let Some(outcome) = outcome {
                    let result_doc_y = content_origin.y + layout.content_height() + 2.0;
                    let result_screen = doc_point_to_screen(
                        &self.model.view,
                        Point {
                            x: content_origin.x,
                            y: result_doc_y,
                        },
                        canvas_min,
                    );
                    let color = if outcome.is_error() {
                        palette.error
                    } else {
                        palette.result
                    };
                    let text = if outcome.is_error() {
                        outcome.text().to_string()
                    } else {
                        format!("= {}", outcome.text())
                    };
                    let size = (RESULT_FONT_SIZE * zoom).max(1.0);
                    let font = FontId::proportional(size);
                    let job = LayoutJob::simple_singleline(text, font, color);
                    let galley = painter.layout_job(job);
                    painter.galley(result_screen, galley, color);
                }
            }
            crate::domain::RegionDisplayKind::Text { text } => {
                let page_origin = self.sheet.page_origin(region.page);
                let doc_origin = Point {
                    x: page_origin.x + region.pos.x + REGION_PADDING,
                    y: page_origin.y + region.pos.y + REGION_PADDING,
                };
                let origin = doc_point_to_screen(&self.model.view, doc_origin, canvas_min);
                let size = (TEXT_FONT_SIZE * zoom).max(1.0);
                let wrap_width =
                    ((region.bounds.width - 2.0 * REGION_PADDING).max(1.0) * zoom).max(1.0);
                let font = FontId::proportional(size);
                let job = LayoutJob::simple(text.clone(), font, palette.ink, wrap_width);
                let galley = painter.layout_job(job);
                painter.galley(origin, galley, palette.ink);
            }
        }
    }
}

impl eframe::App for MathcrabApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

#[derive(Debug, Clone, Copy)]
struct Palette {
    canvas_bg: Color32,
    page: Color32,
    page_border: Color32,
    ink: Color32,
    region_border: Color32,
    selection_fill: Color32,
    selection_border: Color32,
    result: Color32,
    error: Color32,
}

impl Palette {
    fn for_theme(dark: bool) -> Self {
        if dark {
            Self {
                canvas_bg: Color32::from_rgb(28, 30, 34),
                page: Color32::from_rgb(246, 244, 238),
                page_border: Color32::from_rgb(90, 92, 98),
                ink: Color32::from_rgb(24, 26, 30),
                region_border: Color32::from_rgba_unmultiplied(60, 70, 90, 70),
                selection_fill: Color32::from_rgba_unmultiplied(70, 130, 240, 36),
                selection_border: Color32::from_rgb(70, 130, 240),
                result: Color32::from_rgb(30, 100, 180),
                error: Color32::from_rgb(190, 40, 40),
            }
        } else {
            Self {
                canvas_bg: Color32::from_rgb(226, 228, 232),
                page: Color32::from_rgb(255, 254, 250),
                page_border: Color32::from_rgb(170, 174, 182),
                ink: Color32::from_rgb(20, 22, 26),
                region_border: Color32::from_rgba_unmultiplied(60, 70, 90, 55),
                selection_fill: Color32::from_rgba_unmultiplied(70, 130, 240, 28),
                selection_border: Color32::from_rgb(40, 100, 220),
                result: Color32::from_rgb(20, 90, 170),
                error: Color32::from_rgb(180, 30, 30),
            }
        }
    }
}

fn doc_point_to_screen(view: &ViewState, point: Point, canvas_min: Pos2) -> Pos2 {
    let screen = view.doc_to_screen(point);
    Pos2::new(canvas_min.x + screen.x, canvas_min.y + screen.y)
}

fn doc_rect_to_screen(view: &ViewState, rect: DocRect, canvas_min: Pos2) -> egui::Rect {
    let origin = doc_point_to_screen(
        view,
        Point {
            x: rect.x,
            y: rect.y,
        },
        canvas_min,
    );
    let size = Vec2::new(
        (rect.width * view.zoom()).max(0.0),
        (rect.height * view.zoom()).max(0.0),
    );
    egui::Rect::from_min_size(origin, size)
}

fn paint_draw_ops(
    painter: &egui::Painter,
    canvas_min: Pos2,
    view: &ViewState,
    ops: &[DrawOp],
    ink: Color32,
) {
    let zoom = view.zoom();
    for op in ops {
        match op {
            DrawOp::TextRun {
                origin,
                baseline,
                text,
                font_size,
                italic,
                ..
            } => {
                if text.is_empty() {
                    continue;
                }
                let size = (*font_size * zoom).max(1.0);
                let screen_origin = doc_point_to_screen(view, *origin, canvas_min);
                let baseline_y = doc_point_to_screen(
                    view,
                    Point {
                        x: origin.x,
                        y: *baseline,
                    },
                    canvas_min,
                )
                .y;
                let font = FontId::proportional(size);
                let mut format = TextFormat::simple(font.clone(), ink);
                format.italics = *italic;
                let mut job = LayoutJob::default();
                job.append(text, 0.0, format);
                let galley = painter.layout_job(job);
                let baseline_offset = galley
                    .rows
                    .first()
                    .and_then(|row| row.row.glyphs.first().map(|glyph| row.pos.y + glyph.pos.y))
                    .unwrap_or(size * 0.8);
                painter.galley(
                    Pos2::new(screen_origin.x, baseline_y - baseline_offset),
                    galley,
                    ink,
                );
            }
            DrawOp::Rule { rect } => {
                let screen = doc_rect_to_screen(view, *rect, canvas_min);
                painter.rect_filled(screen, 0.0, ink);
            }
            DrawOp::Line { from, to, width } => {
                let from = doc_point_to_screen(view, *from, canvas_min);
                let to = doc_point_to_screen(view, *to, canvas_min);
                painter.line_segment([from, to], Stroke::new((*width * zoom).max(0.5), ink));
            }
            DrawOp::Polyline {
                points,
                closed,
                width,
            } => {
                let mut screen_points: Vec<Pos2> = points
                    .iter()
                    .map(|point| doc_point_to_screen(view, *point, canvas_min))
                    .collect();
                if *closed
                    && screen_points.len() >= 2
                    && screen_points.first() != screen_points.last()
                {
                    screen_points.push(screen_points[0]);
                }
                if screen_points.len() >= 2 {
                    painter.line(screen_points, Stroke::new((*width * zoom).max(0.5), ink));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::{BinOp, Expr, Statement};
    use mathcrab_document::{Position, RegionKind, Worksheet, to_mcrab_string};
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

    fn temp_path(label: &str) -> PathBuf {
        let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "mathcrab-app-ui-{}-{label}-{id}.mcrab",
            std::process::id()
        ))
    }

    fn synthetic_worksheet() -> Worksheet {
        let mut ws = Worksheet::new("Synthetic");
        ws.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::Math(Statement::Define {
                name: "F".into(),
                expr: Expr::Number(4.0),
            }),
        );
        ws.add(
            Position { x: 72.0, y: 120.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Ident("F".into())),
                rhs: Box::new(Expr::Number(2.0)),
            })),
        );
        ws.add(
            Position { x: 72.0, y: 184.0 },
            RegionKind::Text("Plain worksheet text".into()),
        );
        ws
    }

    #[test]
    fn startup_opens_fixture_and_reports_malformed_files() {
        let path = temp_path("fixture");
        fs::write(&path, to_mcrab_string(&synthetic_worksheet()).unwrap()).unwrap();
        let app = MathcrabApp::with_preferences_path(
            StartupOptions {
                open: Some(path.clone()),
            },
            None,
        );
        assert_eq!(app.sheet().regions.len(), 3);
        assert!(app.status_error().is_none());
        assert!(app.document().window_title().contains("fixture"));

        let bad = temp_path("bad");
        fs::write(&bad, b"not json").unwrap();
        let app = MathcrabApp::with_preferences_path(
            StartupOptions {
                open: Some(bad.clone()),
            },
            None,
        );
        assert_eq!(app.sheet().regions.len(), 0);
        assert!(app.status_error().is_some());
        assert!(app.document().window_title().contains("Untitled"));
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(bad);
    }

    #[test]
    fn opening_bad_file_keeps_previous_document_and_drop_handles_extensions() {
        let path = temp_path("keep");
        fs::write(&path, to_mcrab_string(&synthetic_worksheet()).unwrap()).unwrap();
        let mut app = MathcrabApp::with_preferences_path(StartupOptions::default(), None);
        assert!(app.open_path(&path));
        let error = temp_path("missing");
        assert!(!app.open_path(&error));
        assert_eq!(app.sheet().regions.len(), 3);
        assert!(app.status_error().unwrap().contains("Failed to open"));

        app.drop_path(Path::new("notes.txt"));
        assert!(
            app.status_error()
                .unwrap()
                .contains("Unsupported dropped file")
        );
        app.drop_path(&path);
        assert!(app.status_error().is_none());
        app.new_blank();
        assert_eq!(app.sheet().regions.len(), 0);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn zoom_preference_is_persisted() {
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-app-prefs-ui-{}-{}",
            std::process::id(),
            NEXT_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join("preferences.conf");
        let mut app =
            MathcrabApp::with_preferences_path(StartupOptions::default(), Some(path.clone()));
        app.zoom_from_center(1.5);
        assert!((app.preferences().zoom - 1.5).abs() < 1e-4);
        let loaded = load_preferences(&path);
        assert!((loaded.zoom - 1.5).abs() < 1e-4);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn palette_has_contrast_between_ink_and_page() {
        for dark in [false, true] {
            let palette = Palette::for_theme(dark);
            assert_ne!(palette.ink, palette.page);
            assert_ne!(palette.result, palette.page);
        }
    }
}
