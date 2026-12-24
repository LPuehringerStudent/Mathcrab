//! New worksheets from templates, and worksheets saved as templates.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{
    PageMargins, Position, RegionKind, Worksheet, read_mcrab_path, to_mcrab_string,
};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Folder {
    fn new() -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let name = format!("mathcrab-templates-{}-{id}", std::process::id());
        let folder = Self(std::env::temp_dir().join(name));
        fs::create_dir_all(folder.template("").parent().unwrap()).unwrap();
        folder
    }

    fn template(&self, name: &str) -> PathBuf {
        self.0.join("templates").join(format!("{name}.mcrabt"))
    }

    /// Start the app, as after closing it.
    fn app(&self, open: Option<&Path>) -> Harness<'static, MathcrabApp> {
        let options = StartupOptions {
            open: open.map(Path::to_path_buf),
        };
        let preferences = Some(self.0.join("preferences.conf"));
        let app = MathcrabApp::with_paths(options, preferences, Some(self.0.join("recovery")));
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 950.0))
            .with_max_steps(16)
            .allow_missing_glyphs()
            .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
        harness.run();
        harness
    }
}

/// A worksheet with one definition, wide side margins and seven decimals.
fn sheet() -> Worksheet {
    let mut sheet = Worksheet::new("Company sheet");
    let statement = mathcrab_parser::parse_statement("rate := 7").unwrap();
    sheet.add(Position { x: 110.0, y: 90.0 }, RegionKind::Math(statement));
    sheet.settings.precision = 7;
    sheet.page_margins = Some(PageMargins {
        top: 72.0,
        right: 97.2,
        bottom: 72.0,
        left: 97.2,
    });
    sheet
}

fn write(path: &Path) -> String {
    let text = to_mcrab_string(&sheet()).unwrap();
    fs::write(path, &text).unwrap();
    text
}

fn choose(harness: &mut Harness<'static, MathcrabApp>, label: &str) {
    let entry = harness.query_all_by_label(label).last();
    entry.unwrap_or_else(|| panic!("no {label}")).click();
    harness.run();
}

fn file_menu(harness: &mut Harness<'static, MathcrabApp>, command: &str) {
    choose(harness, "File");
    choose(harness, command);
}

fn type_name(harness: &mut Harness<'static, MathcrabApp>, name: &str) {
    harness.event(egui::Event::Text(name.to_owned()));
    harness.run();
}

fn is_from_template(app: &MathcrabApp) -> bool {
    let document = app.document();
    let sheet = &document.worksheet;
    document.path.is_none()
        && !document.dirty
        && sheet.regions().len() == 1
        && sheet.settings.precision == 7
        && sheet
            .page_margins
            .is_some_and(|margins| (margins.left - 97.2).abs() < 0.01)
}

#[test]
fn a_new_worksheet_starts_with_the_template_and_leaves_its_file_alone() {
    let folder = Folder::new();
    let template = folder.template("Lab report");
    let text = write(&template);
    let mut harness = folder.app(None);
    file_menu(&mut harness, "New from template…");
    choose(&mut harness, "Create");
    assert!(is_from_template(harness.state()));
    assert_eq!(harness.state().document().display_name(), "Untitled");
    assert_eq!(harness.state().tab_count(), 1);

    let copy = folder.0.join("mine.mcrab");
    assert!(harness.state_mut().save_to_path(&copy));
    assert_eq!(read_mcrab_path(&copy).unwrap().regions().len(), 1);
    assert_eq!(fs::read_to_string(&template).unwrap(), text);
}

#[test]
fn a_worksheet_is_saved_as_the_template_for_new_ones() {
    let folder = Folder::new();
    let path = folder.0.join("company.mcrab");
    write(&path);
    let mut harness = folder.app(Some(&path));
    file_menu(&mut harness, "Save as template…");
    type_name(&mut harness, "My sheet");
    choose(&mut harness, "Use for every new worksheet (Ctrl+N)");
    choose(&mut harness, "Save");
    assert!(folder.template("My sheet").is_file());
    // The worksheet itself is still the same file.
    assert_eq!(harness.state().document().path.as_ref(), Some(&path));

    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
    harness.run();
    assert_eq!(harness.state().tab_count(), 2);
    assert!(is_from_template(harness.state()));
    // Also after a restart, until a plain worksheet is chosen again.
    let mut harness = folder.app(None);
    assert!(is_from_template(harness.state()));
    file_menu(&mut harness, "New from template…");
    choose(&mut harness, "Blank worksheet");
    choose(&mut harness, "Use for every new worksheet (Ctrl+N)");
    choose(&mut harness, "Create");
    assert!(harness.state().document().worksheet.regions().is_empty());
    let harness = folder.app(None);
    assert!(harness.state().document().worksheet.regions().is_empty());
}

#[test]
fn an_existing_template_is_only_replaced_when_asked() {
    let folder = Folder::new();
    let template = folder.template("Lab report");
    fs::write(&template, "old").unwrap();
    let path = folder.0.join("company.mcrab");
    write(&path);
    let mut harness = folder.app(Some(&path));
    file_menu(&mut harness, "Save as template…");
    type_name(&mut harness, "Lab report");
    choose(&mut harness, "Save");
    let message = "There is already a template “Lab report”";
    assert!(harness.query_by_label(message).is_some());
    assert_eq!(fs::read_to_string(&template).unwrap(), "old");
    choose(&mut harness, "Replace");
    assert_eq!(read_mcrab_path(&template).unwrap().regions().len(), 1);
}

#[test]
fn a_broken_or_missing_template_gives_a_plain_worksheet_and_a_message() {
    let folder = Folder::new();
    let template = folder.template("Broken");
    let preferences = format!("default_template={}\n", template.display());
    fs::write(
        folder.0.join("preferences.conf"),
        preferences.replace('\\', "\\\\"),
    )
    .unwrap();
    for broken in [false, true] {
        if broken {
            fs::write(&template, "{ not a worksheet").unwrap();
        }
        let mut harness = folder.app(None);
        for _ in 0..2 {
            let app = harness.state();
            assert!(app.document().worksheet.regions().is_empty());
            let error = app.status_error().unwrap_or_default();
            assert!(error.starts_with("This is a plain worksheet"), "{error}");
            harness.state_mut().new_blank();
            harness.run();
        }
    }
}

#[test]
fn an_opened_template_is_changed_itself() {
    let folder = Folder::new();
    let template = folder.template("Lab report");
    write(&template);
    let mut harness = folder.app(None);
    assert!(harness.state_mut().open_path(&template));
    assert_eq!(harness.state().document().path.as_ref(), Some(&template));
}
