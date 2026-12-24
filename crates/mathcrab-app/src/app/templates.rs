//! New worksheets from templates, and worksheets saved as templates.

use super::chrome::{MenuRow, Tool};
use super::dialogs::{
    dialog, dialog_buttons, dialog_check, dialog_field, dialog_heading, dialog_list, dialog_note,
};
use super::*;
use crate::templates::{self, TEMPLATE_SOURCES, Template};

/// Choosing the template of a new worksheet.
#[derive(Debug, Clone)]
pub(super) struct NewFromTemplate {
    templates: Vec<Template>,
    /// `None` for a plain worksheet.
    chosen: Option<PathBuf>,
}

/// Naming the template that the worksheet is saved as.
#[derive(Debug, Clone)]
pub(super) struct SaveAsTemplate {
    name: String,
    for_new: bool,
    error: Option<String>,
    /// The name of an existing template that may be replaced.
    replace: Option<String>,
    focus: bool,
}

/// The worksheet that New makes, and what is wrong with the template that was
/// chosen for it.
pub(super) fn fresh_document(preferences: &Preferences) -> (Document, Option<String>) {
    let template = preferences.default_template.as_deref();
    let error = match template.map(templates::new_document) {
        Some(Ok(document)) => return (document, None),
        Some(Err(error)) => Some(format!(
            "This is a plain worksheet, because the template for new worksheets cannot be \
             opened. {error}"
        )),
        None => None,
    };
    (MathcrabApp::blank_document(&preferences.page_setup), error)
}

/// Name of worksheets that were not saved and have no title.
const UNTITLED: &str = "Untitled";

/// The number in `Untitled` (1), `Untitled 2` and so on.
fn untitled_number(name: &str) -> Option<usize> {
    match name.strip_prefix(UNTITLED)? {
        "" => Some(1),
        number => {
            let number = number.strip_prefix(' ')?;
            let plain =
                number.bytes().all(|byte| byte.is_ascii_digit()) && !number.starts_with('0');
            number.parse().ok().filter(|number| plain && *number > 1)
        }
    }
}

fn is_untitled(name: &str) -> bool {
    untitled_number(name).is_some()
}

impl MathcrabApp {
    /// Tell new worksheets apart: `Untitled`, `Untitled 2`, `Untitled 3`, with
    /// the first number that no other open worksheet has.
    ///
    /// `replaced` is the tab the document takes over, if any.
    pub(super) fn number_untitled(&self, document: &mut Document, replaced: Option<usize>) {
        if document.source().is_some() || !is_untitled(&document.display_name()) {
            return;
        }
        let used: Vec<usize> = (0..self.workspace.len())
            .filter(|index| Some(*index) != replaced)
            .filter_map(|index| untitled_number(&self.tab_title(index)?))
            .collect();
        let free = (1..).find(|number| !used.contains(number));
        document.worksheet.title = match free {
            Some(number) if number > 1 => format!("{UNTITLED} {number}"),
            _ => UNTITLED.to_owned(),
        };
    }

    /// Folder with the user's templates.
    pub fn templates_folder(&self) -> Option<PathBuf> {
        templates::folder_for_preferences(self.prefs_path.as_deref()?)
    }

    /// Show the document as a new worksheet, in this tab if it is unused.
    pub(super) fn show_new_document(&mut self, mut document: Document) {
        if self.document_is_pristine_blank() && !self.workspace.is_empty() {
            let here = self.workspace.active_index();
            self.number_untitled(&mut document, Some(here));
            self.apply_loaded_document(document);
        } else {
            self.open_document_in_new_tab(document);
        }
        self.status_error = None;
        self.status_notice = None;
    }

    /// Make a new worksheet from the template in `path`. The template file is
    /// only read.
    pub fn new_from_template(&mut self, path: &Path) -> bool {
        match templates::new_document(path) {
            Ok(document) => {
                self.show_new_document(document);
                true
            }
            Err(error) => {
                self.status_error = Some(error.to_string());
                false
            }
        }
    }

    pub(super) fn open_new_from_template(&mut self) {
        let folder = self.templates_folder();
        let templates = folder.map(|folder| templates::templates_in(&folder));
        let templates = templates.unwrap_or_default();
        let default = self.preferences.default_template.as_deref();
        let chosen = (templates.iter())
            .find(|template| default.is_none_or(|default| template.path == default))
            .map(|template| template.path.clone());
        self.new_from_template = Some(NewFromTemplate { templates, chosen });
    }

    pub(super) fn show_new_from_template(&mut self, ctx: &egui::Context) {
        const WIDTH: f32 = 480.0;
        const LIST_HEIGHT: f32 = 218.0;
        let Some(mut state) = self.new_from_template.take() else {
            return;
        };
        let (mut browse, mut edit, mut folder, mut done) = (false, false, false, false);
        let mut default = self.preferences.default_template.clone();
        let (apply, cancel) = dialog(ctx, "new-from-template", "New from template", WIDTH, |ui| {
            dialog_list(ui, WIDTH, LIST_HEIGHT, |ui| {
                let plain = (None, "Blank worksheet");
                let templates = (state.templates.iter())
                    .map(|template| (Some(&template.path), template.name.as_str()));
                for (path, name) in std::iter::once(plain).chain(templates) {
                    let used = path == default.as_ref();
                    let row = MenuRow::choice(name, path == state.chosen.as_ref())
                        .example(if used { "For new worksheets" } else { "" });
                    let response = ui.add(row);
                    done |= response.double_clicked();
                    if response.clicked() {
                        state.chosen = path.cloned();
                    }
                }
            });
            ui.add_space(6.0);
            if state.templates.is_empty() {
                dialog_note(
                    ui,
                    "You have no templates yet. “Save as template…” in the File menu makes one \
                     of the open worksheet.",
                );
                ui.add_space(4.0);
            }
            let mut for_new = default == state.chosen;
            dialog_check(ui, &mut for_new, "Use for every new worksheet (Ctrl+N)");
            if for_new {
                default = state.chosen.clone();
            } else if default == state.chosen {
                default = None;
            }
            dialog_buttons(ui, "Create", "Make a new worksheet (Enter)", |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                browse = ui
                    .add(Tool::text("Browse…").dialog())
                    .on_hover_text("Start from another Mathcrab or Mathcad file")
                    .clicked();
                edit = ui
                    .add_enabled(state.chosen.is_some(), Tool::text("Edit").dialog())
                    .on_hover_text("Open the template itself to change it")
                    .clicked();
                folder = ui
                    .add(Tool::text("Open folder").dialog())
                    .on_hover_text("Add, rename or delete template files")
                    .clicked();
            })
        });
        if default != self.preferences.default_template {
            self.preferences.default_template = default;
            self.persist_preferences();
        }
        if cancel || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            return;
        }
        if browse {
            let files =
                rfd::FileDialog::new().add_filter("Templates and worksheets", &TEMPLATE_SOURCES);
            if let Some(path) = files.pick_file() {
                self.new_from_template(&path);
                return;
            }
        }
        if folder {
            self.open_templates_folder();
        }
        if edit && let Some(path) = &state.chosen {
            self.open_path(path);
            return;
        }
        if apply || done || ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
            match &state.chosen {
                Some(path) => {
                    self.new_from_template(path);
                }
                None => {
                    let blank = Self::blank_document(&self.preferences.page_setup);
                    self.show_new_document(blank);
                }
            }
            return;
        }
        self.new_from_template = Some(state);
    }

    fn open_templates_folder(&mut self) {
        let Some(folder) = self.templates_folder() else {
            return;
        };
        let opened = std::fs::create_dir_all(&folder)
            .map_err(|error| error.to_string())
            .and_then(|()| crate::platform::open_file(&folder).map_err(|error| error.to_string()));
        if let Err(error) = opened {
            let folder = folder.display();
            self.status_error = Some(format!("Cannot open the folder {folder}: {error}"));
        }
    }

    pub(super) fn open_save_as_template(&mut self) {
        let name = self.document.display_name();
        let name = match Path::new(&name).file_stem() {
            Some(stem) if !is_untitled(&name) => stem.to_string_lossy().into_owned(),
            _ => String::new(),
        };
        self.save_as_template = Some(SaveAsTemplate {
            name,
            for_new: false,
            error: None,
            replace: None,
            focus: true,
        });
    }

    pub(super) fn show_save_as_template(&mut self, ctx: &egui::Context) {
        const WIDTH: f32 = 360.0;
        let Some(mut state) = self.save_as_template.take() else {
            return;
        };
        let mut submitted = false;
        let (apply, cancel) = dialog(ctx, "save-as-template", "Save as template", WIDTH, |ui| {
            dialog_heading(ui, "Name");
            let field = dialog_field(ui, &mut state.name, "Lab report", WIDTH);
            if std::mem::take(&mut state.focus) {
                field.request_focus();
                super::menus::select_all(ui, field.id, &state.name);
            }
            if field.changed() {
                state.error = None;
                state.replace = None;
            }
            submitted = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            ui.add_space(4.0);
            match &state.error {
                Some(error) => {
                    let palette = Palette::for_theme(ui.visuals().dark_mode);
                    ui.colored_label(palette.status_error, error);
                }
                None => dialog_note(
                    ui,
                    "New worksheets can start with the page setup, headers, styles, settings and \
                     blocks of this one.",
                ),
            }
            ui.add_space(6.0);
            dialog_check(
                ui,
                &mut state.for_new,
                "Use for every new worksheet (Ctrl+N)",
            );
            let replace = state.replace.is_some();
            let action = if replace { "Replace" } else { "Save" };
            dialog_buttons(ui, action, "Save the template (Enter)", |_| {})
        });
        if cancel || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            return;
        }
        if apply || submitted {
            let replace = state.replace.as_deref() == Some(state.name.trim());
            match self.save_template(&state.name, replace) {
                Ok(path) => {
                    if state.for_new {
                        self.preferences.default_template = Some(path);
                        self.persist_preferences();
                    }
                    return;
                }
                Err(TemplateError::Exists) => {
                    let name = state.name.trim().to_owned();
                    state.error = Some(format!("There is already a template “{name}”"));
                    state.replace = Some(name);
                }
                Err(TemplateError::Failed(error)) => state.error = Some(error),
            }
            state.focus = true;
        }
        self.save_as_template = Some(state);
    }

    /// Save the worksheet as the template `name`. The worksheet itself keeps
    /// its file and its unsaved changes.
    fn save_template(&mut self, name: &str, replace: bool) -> Result<PathBuf, TemplateError> {
        let failed = |error: &dyn std::fmt::Display| TemplateError::Failed(error.to_string());
        let folder = self
            .templates_folder()
            .ok_or_else(|| failed(&"There is no folder for templates"))?;
        let path = templates::path_for_name(&folder, name).map_err(|error| failed(&error))?;
        if path.exists() && !replace {
            return Err(TemplateError::Exists);
        }
        std::fs::create_dir_all(&folder).map_err(|error| failed(&error))?;
        let (_, _, worksheet) = self.worksheets_for_saving();
        save_worksheet_atomic(&path, &worksheet).map_err(|error| failed(&error))?;
        self.status_error = None;
        self.status_notice = Some(format!("Saved the template “{}”", name.trim()));
        Ok(path)
    }
}

enum TemplateError {
    /// A template has this name.
    Exists,
    Failed(String),
}
