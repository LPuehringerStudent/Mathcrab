//! egui/eframe adapter for the Mathcrab desktop shell and M2 math editor.
//!
//! State mutation, editing, parsing, evaluation, geometry mapping and
//! coordinate transforms live in the toolkit-free modules; this file only maps
//! events to the view model and paints the page canvas with egui's `Painter`.
//!
//! Editor bindings:
//! - Click a region to select it; `Enter` or `F2` starts editing a selected
//!   math region (text regions stay read-only in M2). Double-clicking a math
//!   region also starts editing.
//! - `Esc` leaves edit mode while keeping the edited source and result.
//! - `Left`/`Right`/`Up`/`Down`, `Home`/`End`, `Ctrl/Cmd+Home`/`End`,
//!   `Shift`+movement for selection, `Backspace`, `Delete`, `Enter` (inserts a
//!   source newline; evaluation updates live on every edit).
//! - `Ctrl/Cmd+A`, `Ctrl/Cmd+C`/`X`/`V` (plain UTF-8 linear source),
//!   `Ctrl/Cmd+Z`, `Shift+Ctrl/Cmd+Z` and `Ctrl+Y`.
//! - `Alt+1` fraction, `Alt+2` power, `Alt+3` sqrt, `Alt+4` parentheses; the
//!   same actions are toolbar buttons. IME preedit renders at the caret and
//!   commits as one transaction; preedit text is never parsed as math.
//! - Standard M1 zoom/pan/open/new shortcuts and dropped `.mcrab` files
//!   continue to work.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{
    self, Color32, FontId, Pos2, Stroke, StrokeKind, Vec2,
    text::{LayoutJob, TextFormat},
};
use mathcrab_render::LayoutStyle;

use crate::domain::{
    Document, MATH_FONT_SIZE, REGION_PADDING, RESULT_FONT_SIZE, RegionDisplay, RegionDisplayKind,
    SOURCE_FONT_SIZE, TEXT_FONT_SIZE, load_document, math_line_layout,
};
use crate::editor::Template;
use crate::layout_map::MathGeometry;
use crate::prefs::{
    Preferences, ThemePreference, default_preferences_path, load_preferences, save_preferences,
};
use crate::recalc::IncrementalEngine;
use crate::render_bridge::{DrawOp, Point, Rect as DocRect, math_layout_to_draw_ops};
use crate::session::EditorSession;
use crate::startup::StartupOptions;
use crate::view_model::{DEFAULT_PAN, ViewState, ViewportModel, WorksheetView};

#[derive(Debug, Clone)]
struct ActiveGeometry {
    region_id: u64,
    content_origin: Point,
    lines: crate::domain::MathLineLayout,
    layout_geometry: Option<MathGeometry>,
    linear_geometry: MathGeometry,
    parsed_valid: bool,
}

impl ActiveGeometry {
    fn source_offset_at(&self, local: Point) -> usize {
        if let Some(source_y) = self.lines.source_y {
            let source_bottom = source_y + crate::domain::SOURCE_LINE_HEIGHT;
            if local.y >= source_y - 1.0 && local.y <= source_bottom + 1.0 {
                return self.linear_geometry.hit_test(Point {
                    x: local.x,
                    y: local.y - source_y,
                });
            }
        }
        if self.parsed_valid
            && let Some(layout_geometry) = &self.layout_geometry
        {
            return layout_geometry.hit_test(local);
        }
        let source_y = self.lines.source_y.unwrap_or(0.0);
        self.linear_geometry.hit_test(Point {
            x: local.x,
            y: local.y - source_y,
        })
    }
}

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
    editor: EditorSession,
    evaluator: IncrementalEngine,
    last_sheet_revision: u64,
    last_sheet_active: Option<u64>,
    active_geometry: Option<ActiveGeometry>,
    drag_selection_anchor: Option<(u64, usize)>,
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
        let editor = EditorSession::from_worksheet(&blank.worksheet);
        let mut evaluator = IncrementalEngine::new();
        let sheet =
            WorksheetView::from_worksheet_with_engine(&blank.worksheet, &editor, &mut evaluator);
        let mut app = Self {
            document: blank,
            sheet,
            model: ViewportModel::new(),
            preferences,
            prefs_path,
            status_error: None,
            last_title: String::new(),
            last_canvas_size: Vec2::new(800.0, 600.0),
            editor,
            evaluator,
            last_sheet_revision: 0,
            last_sheet_active: None,
            active_geometry: None,
            drag_selection_anchor: None,
        };
        app.model.view = ViewState::new(app.preferences.zoom, DEFAULT_PAN);
        app.last_sheet_revision = app.editor.revision();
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

    /// Current editing session (sources, history, parse state).
    pub fn editor(&self) -> &EditorSession {
        &self.editor
    }

    /// Mutable editing session, for programmatic updates and tests.
    pub fn editor_mut(&mut self) -> &mut EditorSession {
        &mut self.editor
    }

    /// Region currently in edit mode, if any.
    pub fn editing_region(&self) -> Option<u64> {
        self.editor.active_region()
    }

    /// Persistent incremental evaluation engine for the open document.
    pub fn evaluator(&self) -> &IncrementalEngine {
        &self.evaluator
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
                self.editor.reset_for_worksheet(&self.document.worksheet);
                self.evaluator.reset();
                self.sheet = WorksheetView::from_worksheet_with_engine(
                    &self.document.worksheet,
                    &self.editor,
                    &mut self.evaluator,
                );
                self.model.selected_region = None;
                self.model.view = ViewState::new(self.preferences.zoom, DEFAULT_PAN);
                self.status_error = None;
                self.last_title.clear();
                self.last_sheet_revision = self.editor.revision();
                self.last_sheet_active = None;
                self.active_geometry = None;
                self.drag_selection_anchor = None;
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
        self.editor.reset_for_worksheet(&self.document.worksheet);
        self.evaluator.reset();
        self.sheet = WorksheetView::from_worksheet_with_engine(
            &self.document.worksheet,
            &self.editor,
            &mut self.evaluator,
        );
        self.model.selected_region = None;
        self.model.view = ViewState::new(self.preferences.zoom, DEFAULT_PAN);
        self.status_error = None;
        self.last_title.clear();
        self.last_sheet_revision = self.editor.revision();
        self.last_sheet_active = None;
        self.active_geometry = None;
        self.drag_selection_anchor = None;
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

    fn sync_sheet_if_needed(&mut self) {
        let revision = self.editor.revision();
        let active = self.editor.active_region();
        if revision == self.last_sheet_revision && active == self.last_sheet_active {
            return;
        }
        self.last_sheet_revision = revision;
        self.last_sheet_active = active;
        self.sheet = WorksheetView::from_worksheet_with_engine(
            &self.document.worksheet,
            &self.editor,
            &mut self.evaluator,
        );
        if self.editor.dirty() {
            self.document.mark_dirty();
        }
        self.rebuild_active_geometry();
    }

    fn rebuild_active_geometry(&mut self) {
        self.active_geometry = None;
        let Some(region_id) = self.editor.active_region() else {
            return;
        };
        let Some(region) = self
            .sheet
            .regions
            .iter()
            .find(|region| region.id == region_id)
        else {
            return;
        };
        let RegionDisplayKind::Math {
            source,
            layout,
            outcome,
            parse_error,
            editing,
            ..
        } = &region.kind
        else {
            return;
        };
        let page_origin = self.sheet.page_origin(region.page);
        let content_origin = Point {
            x: page_origin.x + region.pos.x + REGION_PADDING,
            y: page_origin.y + region.pos.y + REGION_PADDING,
        };
        let style = LayoutStyle::new(MATH_FONT_SIZE);
        let lines = math_line_layout(
            layout.content_height(),
            *editing,
            parse_error.is_some(),
            outcome.is_some(),
        );
        let parsed_valid = parse_error.is_none() && !source.trim().is_empty();
        let layout_geometry =
            parsed_valid.then(|| MathGeometry::from_math_layout(source, layout, &style));
        let linear_geometry = MathGeometry::from_linear_source(source, SOURCE_FONT_SIZE);
        self.active_geometry = Some(ActiveGeometry {
            region_id,
            content_origin,
            lines,
            layout_geometry,
            linear_geometry,
            parsed_valid,
        });
    }

    fn start_editing_selected(&mut self) -> bool {
        let Some(region_id) = self.model.selected_region else {
            return false;
        };
        self.editor.open_region(&self.document.worksheet, region_id)
    }

    fn finish_editing(&mut self) {
        self.editor.close_region();
        self.active_geometry = None;
        self.drag_selection_anchor = None;
    }

    fn perform_undo(&mut self) -> bool {
        if self.editor.undo().is_some() {
            if self.editor.dirty() {
                self.document.mark_dirty();
            }
            true
        } else {
            false
        }
    }

    fn perform_redo(&mut self) -> bool {
        if self.editor.redo().is_some() {
            if self.editor.dirty() {
                self.document.mark_dirty();
            }
            true
        } else {
            false
        }
    }

    fn perform_template(&mut self, template: Template) -> bool {
        if self.editor.insert_template(template) {
            if self.editor.dirty() {
                self.document.mark_dirty();
            }
            true
        } else {
            false
        }
    }

    /// Render one frame of the application.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.apply_theme(&ctx);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(0);
        self.editor.set_now_ms(now_ms);
        self.process_global_events(&ctx);
        self.process_editor_events(&ctx);
        self.sync_sheet_if_needed();

        let mut open_clicked = false;
        let mut new_clicked = false;
        let mut zoom_in = false;
        let mut zoom_out = false;
        let mut zoom_reset = false;
        let mut theme_clicked = false;
        let mut undo_clicked = false;
        let mut redo_clicked = false;
        let mut template_clicked: Option<Template> = None;
        let mut dismiss_error = false;

        let theme_label = format!("Theme: {}", self.preferences.theme);
        let zoom_percent = (self.model.view.zoom() * 100.0).round() as i32;
        let editing = self.editor.is_editing();
        let can_undo = self.editor.can_undo();
        let can_redo = self.editor.can_redo();

        egui::Panel::top("mathcrab_toolbar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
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
                ui.separator();
                if ui
                    .add_enabled(can_undo, egui::Button::new("Undo"))
                    .on_hover_text("Undo (Ctrl/Cmd+Z)")
                    .clicked()
                {
                    undo_clicked = true;
                }
                if ui
                    .add_enabled(can_redo, egui::Button::new("Redo"))
                    .on_hover_text("Redo (Shift+Ctrl/Cmd+Z or Ctrl+Y)")
                    .clicked()
                {
                    redo_clicked = true;
                }
                ui.separator();
                for template in Template::ALL {
                    let button = egui::Button::new(template.label());
                    let response = ui.add_enabled(editing, button).on_hover_text(format!(
                        "Insert {} template (Alt+{})",
                        template.label(),
                        template.shortcut_number()
                    ));
                    if response.clicked() {
                        template_clicked = Some(template);
                    }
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
        if undo_clicked {
            self.perform_undo();
        }
        if redo_clicked {
            self.perform_redo();
        }
        if let Some(template) = template_clicked {
            self.perform_template(template);
        }
        self.sync_sheet_if_needed();
        self.update_window_title(&ctx);

        let error_text = self.status_error.clone();
        let document_name = self.document.display_name();
        let region_count = self.sheet.regions.len();
        let selected = self.model.selected_region;
        let active_region = self.editor.active_region();
        let zoom = self.model.view.zoom();
        let state_summary = self.sheet.state_summary();
        let eval_status = format!(
            "{} ok · {} stale · {} pending · {} error(s)",
            state_summary.ok, state_summary.stale, state_summary.pending, state_summary.errors
        );

        egui::Panel::bottom("mathcrab_status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(error) = &error_text {
                    ui.colored_label(Color32::from_rgb(200, 60, 60), format!("Error: {error}"));
                    if ui.button("Dismiss").clicked() {
                        dismiss_error = true;
                    }
                } else if let Some(region_id) = active_region {
                    ui.label(format!(
                        "{document_name} · {region_count} region(s) · Editing region {region_id} (Esc to finish) · {eval_status} · {:.0}%",
                        zoom * 100.0
                    ));
                } else {
                    let selection = selected
                        .map_or_else(|| "No selection".to_string(), |id| format!("Region {id}"));
                    ui.label(format!(
                        "{document_name} · {region_count} region(s) · {selection} · {eval_status} · {:.0}%",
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

    fn process_editor_events(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|input| input.events.clone());
        for event in events {
            match event {
                egui::Event::Copy => {
                    if self.editor.is_editing()
                        && let Some(text) = self.editor.copy_selection()
                    {
                        ctx.copy_text(text);
                    }
                }
                egui::Event::Cut => {
                    if self.editor.is_editing()
                        && let Some(text) = self.editor.cut_selection()
                    {
                        ctx.copy_text(text);
                    }
                }
                egui::Event::Paste(text) => {
                    if self.editor.is_editing() {
                        self.editor.paste(&text);
                    }
                }
                egui::Event::Text(text) => {
                    if self.editor.is_editing() {
                        self.editor.insert_text(&text);
                    }
                }
                egui::Event::Ime(ime) => {
                    if self.editor.is_editing() {
                        match ime {
                            egui::ImeEvent::Preedit { text, .. } => {
                                self.editor.set_ime_preedit(&text);
                            }
                            egui::ImeEvent::Commit(text) => {
                                self.editor.commit_ime(&text);
                            }
                            egui::ImeEvent::DeleteSurrounding {
                                before_chars,
                                after_chars,
                            } => {
                                self.editor
                                    .delete_ime_surrounding(before_chars, after_chars);
                            }
                            _ => {}
                        }
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    self.handle_editor_key(ctx, key, modifiers);
                }
                _ => {}
            }
        }
        if self.editor.dirty() {
            self.document.mark_dirty();
        }
    }

    fn handle_editor_key(
        &mut self,
        ctx: &egui::Context,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) {
        let command = modifiers.command || modifiers.ctrl;
        let extend = modifiers.shift;
        if self.editor.is_editing() {
            if command {
                match key {
                    egui::Key::Z => {
                        if modifiers.shift {
                            self.perform_redo();
                        } else {
                            self.perform_undo();
                        }
                    }
                    egui::Key::Y => {
                        self.perform_redo();
                    }
                    egui::Key::A => {
                        self.editor.select_all();
                    }
                    egui::Key::C => {
                        if let Some(text) = self.editor.copy_selection() {
                            ctx.copy_text(text);
                        }
                    }
                    egui::Key::X => {
                        if let Some(text) = self.editor.cut_selection() {
                            ctx.copy_text(text);
                        }
                    }
                    egui::Key::Home => {
                        self.editor.move_document_start(extend);
                    }
                    egui::Key::End => {
                        self.editor.move_document_end(extend);
                    }
                    _ => {}
                }
                return;
            }
            if modifiers.alt {
                let template = match key {
                    egui::Key::Num1 => Some(Template::Fraction),
                    egui::Key::Num2 => Some(Template::Power),
                    egui::Key::Num3 => Some(Template::Sqrt),
                    egui::Key::Num4 => Some(Template::Parentheses),
                    _ => None,
                };
                if let Some(template) = template {
                    self.perform_template(template);
                }
                return;
            }
            match key {
                egui::Key::Escape => self.finish_editing(),
                egui::Key::ArrowLeft => {
                    self.editor.move_left(extend);
                }
                egui::Key::ArrowRight => {
                    self.editor.move_right(extend);
                }
                egui::Key::ArrowUp => {
                    self.editor.move_up(extend);
                }
                egui::Key::ArrowDown => {
                    self.editor.move_down(extend);
                }
                egui::Key::Home => {
                    self.editor.move_home(extend);
                }
                egui::Key::End => {
                    self.editor.move_end(extend);
                }
                egui::Key::Backspace => {
                    self.editor.backspace();
                }
                egui::Key::Delete => {
                    self.editor.delete();
                }
                egui::Key::Enter => {
                    self.editor.insert_newline();
                }
                _ => {}
            }
            return;
        }

        if command {
            match key {
                egui::Key::Z => {
                    if modifiers.shift {
                        self.perform_redo();
                    } else {
                        self.perform_undo();
                    }
                }
                egui::Key::Y => {
                    self.perform_redo();
                }
                _ => {}
            }
            return;
        }
        if matches!(key, egui::Key::Enter | egui::Key::F2) {
            self.start_editing_selected();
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

    fn active_region_contains_doc(&self, doc_point: Point) -> bool {
        let Some(region_id) = self.editor.active_region() else {
            return false;
        };
        let Some(region) = self
            .sheet
            .regions
            .iter()
            .find(|region| region.id == region_id)
        else {
            return false;
        };
        self.sheet.region_rect(region).contains(doc_point)
    }

    fn pointer_source_offset_at(&self, doc_point: Point) -> Option<usize> {
        let geometry = self.active_geometry.as_ref()?;
        if self.editor.active_region() != Some(geometry.region_id) {
            return None;
        }
        let local = Point {
            x: doc_point.x - geometry.content_origin.x,
            y: doc_point.y - geometry.content_origin.y,
        };
        Some(geometry.source_offset_at(local))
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

        // Editing drag selection takes precedence over panning inside the
        // active region; dragging elsewhere continues to pan the page.
        let primary_down = ui.input(|input| input.pointer.primary_down());
        let mut handled_region_drag = false;
        if self.editor.is_editing()
            && response.drag_started_by(egui::PointerButton::Primary)
            && let Some(position) = response.interact_pointer_pos()
        {
            let canvas_point = Point {
                x: position.x - canvas_min.x,
                y: position.y - canvas_min.y,
            };
            let doc_point = self.model.view.screen_to_doc(canvas_point);
            if self.active_region_contains_doc(doc_point)
                && let Some(offset) = self.pointer_source_offset_at(doc_point)
                && let Some(region_id) = self.editor.active_region()
            {
                self.drag_selection_anchor = Some((region_id, offset));
                self.editor.set_caret(offset);
                handled_region_drag = true;
            }
        }
        if let Some((region_id, anchor)) = self.drag_selection_anchor {
            if !primary_down {
                self.drag_selection_anchor = None;
                handled_region_drag = true;
            } else if response.dragged_by(egui::PointerButton::Primary) {
                let position = response
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|input| input.pointer.interact_pos()));
                if let Some(position) = position
                    && self.editor.active_region() == Some(region_id)
                {
                    let canvas_point = Point {
                        x: position.x - canvas_min.x,
                        y: position.y - canvas_min.y,
                    };
                    let doc_point = self.model.view.screen_to_doc(canvas_point);
                    if let Some(offset) = self.pointer_source_offset_at(doc_point) {
                        self.editor.set_selection(anchor, offset);
                    }
                }
                handled_region_drag = true;
            }
        }
        if !handled_region_drag
            && self.drag_selection_anchor.is_none()
            && (response.dragged_by(egui::PointerButton::Primary)
                || response.dragged_by(egui::PointerButton::Middle))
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
            let doc_point = self.model.view.screen_to_doc(canvas_point);
            if self.editor.is_editing() {
                if self.active_region_contains_doc(doc_point) {
                    if let Some(offset) = self.pointer_source_offset_at(doc_point) {
                        if response.double_clicked() {
                            self.editor.select_word_at(offset);
                        } else if ui.input(|input| input.modifiers.shift) {
                            let anchor = self
                                .editor
                                .active_selection()
                                .map_or(offset, |selection| selection.anchor);
                            self.editor.set_selection(anchor, offset);
                        } else {
                            self.editor.set_caret(offset);
                        }
                    }
                } else {
                    self.finish_editing();
                    let hit = self.sheet.hit_test(doc_point);
                    self.model.selected_region = hit;
                }
            } else {
                self.model.select_at_canvas_point(&self.sheet, canvas_point);
                if response.double_clicked()
                    && let Some(region_id) = self.model.selected_region
                {
                    self.editor.open_region(&self.document.worksheet, region_id);
                }
            }
        }
        if self.editor.dirty() {
            self.document.mark_dirty();
        }
        self.sync_sheet_if_needed();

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
            let (label, value, role, editing) = match &region.kind {
                RegionDisplayKind::Math {
                    source,
                    outcome,
                    parse_error,
                    editing,
                    ..
                } => {
                    let mut value = if source.trim().is_empty() {
                        "(empty math region)".to_string()
                    } else {
                        source.clone()
                    };
                    if let Some(diagnostic) = parse_error {
                        value.push_str(&format!("\n{diagnostic}"));
                    }
                    if let Some(outcome) = outcome {
                        value.push_str(&format!("\n{}", outcome.display_text()));
                    }
                    let role = if *editing {
                        egui::accesskit::Role::MultilineTextInput
                    } else {
                        egui::accesskit::Role::Button
                    };
                    (region.accessible_label(), value, role, *editing)
                }
                RegionDisplayKind::Text { text } => (
                    region.accessible_label(),
                    text.clone(),
                    egui::accesskit::Role::Button,
                    false,
                ),
            };
            let mut info = egui::WidgetInfo::new(role);
            info.label = Some(label);
            info.current_text_value = Some(value);
            info.selected = Some(selected);
            if editing {
                info.hint_text = Some("Editing math source. Esc leaves edit mode.".into());
            }
            region_response.widget_info(|| info.clone());
        }
    }

    fn paint_region(
        &self,
        painter: &egui::Painter,
        region: &RegionDisplay,
        canvas_min: Pos2,
        palette: Palette,
    ) {
        let zoom = self.model.view.zoom();
        match &region.kind {
            RegionDisplayKind::Math {
                source,
                layout,
                outcome,
                parse_error,
                editing,
                ..
            } => {
                let page_origin = self.sheet.page_origin(region.page);
                let content_origin = Point {
                    x: page_origin.x + region.pos.x + REGION_PADDING,
                    y: page_origin.y + region.pos.y + REGION_PADDING,
                };
                let style = LayoutStyle::new(MATH_FONT_SIZE);
                let ops = math_layout_to_draw_ops(layout, &style, content_origin);
                let layout_ink = if parse_error.is_some() {
                    palette.stale_ink
                } else {
                    palette.ink
                };
                paint_draw_ops(painter, canvas_min, &self.model.view, &ops, layout_ink);

                let lines = math_line_layout(
                    layout.content_height(),
                    *editing,
                    parse_error.is_some(),
                    outcome.is_some(),
                );
                let active = self
                    .active_geometry
                    .as_ref()
                    .filter(|geometry| geometry.region_id == region.id);
                let selection = self.editor.active_selection();

                if *editing && let Some(geometry) = active {
                    let source_y = lines.source_y.unwrap_or(0.0);
                    let source_origin = Point {
                        x: content_origin.x,
                        y: content_origin.y + source_y,
                    };
                    let selection = selection.unwrap_or_default();
                    if let Some(diagnostic) = parse_error {
                        for rect in geometry.linear_geometry.selection_rects(&diagnostic.span) {
                            let screen = local_rect_to_screen(
                                &self.model.view,
                                rect,
                                source_origin,
                                canvas_min,
                            );
                            painter.rect_filled(screen, 0.0, palette.error_fill);
                        }
                    }
                    for rect in geometry
                        .linear_geometry
                        .selection_rects(&selection.byte_range())
                    {
                        let screen =
                            local_rect_to_screen(&self.model.view, rect, source_origin, canvas_min);
                        painter.rect_filled(screen, 0.0, palette.editor_selection);
                    }
                    let source_origin_screen =
                        doc_point_to_screen(&self.model.view, source_origin, canvas_min);
                    let source_font_size = (SOURCE_FONT_SIZE * zoom).max(1.0);
                    let job = LayoutJob::simple_singleline(
                        source.clone(),
                        FontId::monospace(source_font_size),
                        palette.ink,
                    );
                    let galley = painter.layout_job(job);
                    painter.galley(source_origin_screen, galley, palette.ink);

                    let caret = geometry.linear_geometry.caret_geometry(selection.focus);
                    let caret_top = doc_point_to_screen(
                        &self.model.view,
                        Point {
                            x: source_origin.x + caret.x,
                            y: source_origin.y + caret.top(),
                        },
                        canvas_min,
                    );
                    let caret_bottom = doc_point_to_screen(
                        &self.model.view,
                        Point {
                            x: source_origin.x + caret.x,
                            y: source_origin.y + caret.bottom(),
                        },
                        canvas_min,
                    );
                    painter.line_segment(
                        [caret_top, caret_bottom],
                        Stroke::new((1.5 * zoom).max(1.0), palette.caret),
                    );

                    let preedit = self.editor.ime_preedit();
                    if !preedit.is_empty() {
                        let preedit_pos = doc_point_to_screen(
                            &self.model.view,
                            Point {
                                x: source_origin.x + caret.x,
                                y: source_origin.y,
                            },
                            canvas_min,
                        );
                        painter.text(
                            preedit_pos,
                            egui::Align2::LEFT_TOP,
                            preedit,
                            FontId::monospace(source_font_size),
                            palette.result,
                        );
                        let underline = egui::Rect::from_min_size(
                            preedit_pos,
                            Vec2::new(
                                crate::render_bridge::text_width_estimate(
                                    preedit,
                                    source_font_size / zoom.max(f32::EPSILON),
                                ) * zoom,
                                source_font_size * 1.2,
                            ),
                        );
                        painter.line_segment(
                            [underline.left_bottom(), underline.right_bottom()],
                            Stroke::new(1.0, palette.result),
                        );
                    }

                    if let Some(layout_geometry) = &geometry.layout_geometry {
                        for rect in layout_geometry.selection_rects(&selection.byte_range()) {
                            let screen = local_rect_to_screen(
                                &self.model.view,
                                rect,
                                content_origin,
                                canvas_min,
                            );
                            painter.rect_filled(screen, 0.0, palette.editor_selection);
                        }
                        let layout_caret = layout_geometry.caret_geometry(selection.focus);
                        let top = doc_point_to_screen(
                            &self.model.view,
                            Point {
                                x: content_origin.x + layout_caret.x,
                                y: content_origin.y + layout_caret.top(),
                            },
                            canvas_min,
                        );
                        let bottom = doc_point_to_screen(
                            &self.model.view,
                            Point {
                                x: content_origin.x + layout_caret.x,
                                y: content_origin.y + layout_caret.bottom(),
                            },
                            canvas_min,
                        );
                        painter.line_segment(
                            [top, bottom],
                            Stroke::new((1.5 * zoom).max(1.0), palette.caret),
                        );
                    }
                }

                if let Some(diagnostic) = parse_error
                    && let Some(diagnostic_y) = lines.diagnostic_y
                {
                    let diagnostic_origin = Point {
                        x: content_origin.x,
                        y: content_origin.y + diagnostic_y,
                    };
                    let screen =
                        doc_point_to_screen(&self.model.view, diagnostic_origin, canvas_min);
                    let size = (RESULT_FONT_SIZE * zoom).max(1.0);
                    let job = LayoutJob::simple_singleline(
                        diagnostic.to_string(),
                        FontId::proportional(size),
                        palette.error,
                    );
                    let galley = painter.layout_job(job);
                    painter.galley(screen, galley, palette.error);
                }

                if let Some(outcome) = outcome {
                    let result_doc_y =
                        content_origin.y + lines.result_y.unwrap_or(layout.content_height() + 2.0);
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
                    } else if outcome.is_pending() {
                        palette.pending
                    } else if outcome.is_stale() {
                        palette.stale
                    } else {
                        palette.result
                    };
                    let size = (RESULT_FONT_SIZE * zoom).max(1.0);
                    let font = FontId::proportional(size);
                    let job = LayoutJob::simple_singleline(outcome.display_text(), font, color);
                    let galley = painter.layout_job(job);
                    painter.galley(result_screen, galley, color);
                }
            }
            RegionDisplayKind::Text { text } => {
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
    stale_ink: Color32,
    region_border: Color32,
    selection_fill: Color32,
    selection_border: Color32,
    editor_selection: Color32,
    error_fill: Color32,
    caret: Color32,
    result: Color32,
    stale: Color32,
    pending: Color32,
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
                stale_ink: Color32::from_rgba_unmultiplied(24, 26, 30, 120),
                region_border: Color32::from_rgba_unmultiplied(60, 70, 90, 70),
                selection_fill: Color32::from_rgba_unmultiplied(70, 130, 240, 36),
                selection_border: Color32::from_rgb(70, 130, 240),
                editor_selection: Color32::from_rgba_unmultiplied(70, 130, 240, 90),
                error_fill: Color32::from_rgba_unmultiplied(190, 40, 40, 80),
                caret: Color32::from_rgb(20, 90, 200),
                result: Color32::from_rgb(30, 100, 180),
                stale: Color32::from_rgb(170, 110, 20),
                pending: Color32::from_rgb(110, 90, 170),
                error: Color32::from_rgb(190, 40, 40),
            }
        } else {
            Self {
                canvas_bg: Color32::from_rgb(226, 228, 232),
                page: Color32::from_rgb(255, 254, 250),
                page_border: Color32::from_rgb(170, 174, 182),
                ink: Color32::from_rgb(20, 22, 26),
                stale_ink: Color32::from_rgba_unmultiplied(20, 22, 26, 110),
                region_border: Color32::from_rgba_unmultiplied(60, 70, 90, 55),
                selection_fill: Color32::from_rgba_unmultiplied(70, 130, 240, 28),
                selection_border: Color32::from_rgb(40, 100, 220),
                editor_selection: Color32::from_rgba_unmultiplied(70, 130, 240, 80),
                error_fill: Color32::from_rgba_unmultiplied(180, 30, 30, 70),
                caret: Color32::from_rgb(30, 90, 200),
                result: Color32::from_rgb(20, 90, 170),
                stale: Color32::from_rgb(160, 100, 20),
                pending: Color32::from_rgb(100, 80, 160),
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

fn local_rect_to_screen(
    view: &ViewState,
    local: DocRect,
    origin: Point,
    canvas_min: Pos2,
) -> egui::Rect {
    let doc_origin = doc_point_to_screen(
        view,
        Point {
            x: origin.x + local.x,
            y: origin.y + local.y,
        },
        canvas_min,
    );
    egui::Rect::from_min_size(
        doc_origin,
        Vec2::new(
            (local.width * view.zoom()).max(0.0),
            (local.height * view.zoom()).max(0.0),
        ),
    )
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
    use crate::domain::EvalOutcome;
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

    #[test]
    fn editing_through_session_updates_sheet_without_mutating_worksheet() {
        let path = temp_path("edit-session");
        fs::write(&path, to_mcrab_string(&synthetic_worksheet()).unwrap()).unwrap();
        let mut app = MathcrabApp::with_preferences_path(
            StartupOptions {
                open: Some(path.clone()),
            },
            None,
        );
        app.model.selected_region = Some(1);
        assert!(app.start_editing_selected());
        app.sync_sheet_if_needed();
        assert_eq!(app.editing_region(), Some(1));
        assert!(app.editor_mut().select_all());
        assert!(app.editor_mut().insert_text("F/4"));
        app.sync_sheet_if_needed();
        let RegionDisplayKind::Math { outcome, .. } = &app.sheet().regions[1].kind else {
            panic!("expected math region");
        };
        assert_eq!(outcome, &Some(EvalOutcome::Value("1".into())));
        assert!(app.document().dirty);
        // Invalid input keeps stale result and inline diagnostic.
        assert!(app.editor_mut().select_all());
        assert!(app.editor_mut().insert_text("1 +"));
        app.sync_sheet_if_needed();
        let RegionDisplayKind::Math {
            parse_error,
            outcome,
            ..
        } = &app.sheet().regions[1].kind
        else {
            panic!("expected math region");
        };
        assert!(parse_error.is_some());
        assert!(outcome.as_ref().is_some_and(EvalOutcome::is_stale));
        assert!(
            app.sheet().regions[1]
                .accessible_label()
                .contains("parse error")
        );
        let _ = fs::remove_file(path);
    }
}
