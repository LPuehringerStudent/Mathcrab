//! Clicks every command of every Ribbon tab and every entry of its menus, and
//! fails for those that do nothing.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::domain::RegionDisplayKind;
use mathcrab_app::startup::StartupOptions;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

/// Commands that open a dialog of the operating system.
const NATIVE_DIALOGS: [&str; 4] = ["Image…", "CSV data…", "Excel data…", "Worksheet…"];

/// Buttons for what a new worksheet, plot or text already is.
const CURRENT_CHOICES: [&str; 8] = [
    "Boxed",
    "Crossed",
    "Clear formatting",
    "No color",
    "Indent −",
    "Left",
    "Page view",
    "SI",
];

struct Fixture {
    harness: Harness<'static, MathcrabApp>,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    /// Fresh app after clicking and typing `steps`.
    fn after(steps: &[Step]) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-ribbon-every-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let app = MathcrabApp::with_paths(
            StartupOptions { open: None },
            Some(dir.join("preferences.conf")),
            Some(dir.join("recovery")),
        );
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 950.0))
            .with_max_steps(16)
            .allow_missing_glyphs()
            .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
        harness.run_ok();
        let mut fixture = Self { harness, dir };
        fixture.run(steps);
        fixture
    }

    fn run(&mut self, steps: &[Step]) {
        for step in steps {
            match step {
                Step::Click(label) => self.click(label),
                Step::Tab(label) => self.open_tab(label),
                Step::Type(text) => {
                    self.harness.event(egui::Event::Text((*text).to_owned()));
                    self.harness.run_ok();
                }
                Step::Page(x, y) => {
                    let pos = egui::pos2(*x, *y);
                    self.harness.hover_at(pos);
                    self.harness.run_ok();
                    for pressed in [true, false] {
                        self.harness.event(egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        });
                        self.harness.run_ok();
                    }
                }
                Step::SelectAll => {
                    let command = egui::Modifiers::COMMAND;
                    self.harness.key_press_modifiers(command, egui::Key::A);
                    self.harness.run_ok();
                }
                Step::Key(key) => {
                    self.harness.key_press(*key);
                    self.harness.run_ok();
                }
            }
        }
    }

    /// Activate `label`, also when it is scrolled out of sight.
    fn click(&mut self, label: &str) {
        self.harness
            .query_all_by_label(label)
            .next()
            .unwrap_or_else(|| panic!("no {label}"))
            .click_accesskit();
        self.harness.run_ok();
    }

    /// A tab may share its name with a block on the page.
    fn open_tab(&mut self, label: &str) {
        self.harness
            .query_all_by_label(label)
            .find(|node| (35.0..70.0).contains(&node.rect().center().y))
            .unwrap_or_else(|| panic!("no tab {label}"))
            .click_accesskit();
        self.harness.run_ok();
    }

    /// Choose `entry` from the menu of `command`; returns whether that changed
    /// the content.
    fn choose(&mut self, command: &str, entry: &str) -> bool {
        self.click(command);
        let before = self.content();
        let is_box = |node: &egui_kittest::Node<'_>| {
            node.accesskit_node().role() == egui::accesskit::Role::CheckBox
        };
        let is_box = self
            .harness
            .query_all_by_label(entry)
            .next()
            .is_some_and(|node| is_box(&node));
        self.click(entry);
        if is_box {
            // Several boxes can be ticked before the menu is closed.
            self.harness.key_press(egui::Key::Escape);
            self.harness.run_ok();
        }
        assert!(
            !egui::Popup::is_any_open(&self.harness.ctx),
            "{command} stays open after {entry}"
        );
        // A dialog is an effect too. It is closed for the next entry.
        let ends = |end: &&str| self.harness.query_all_by_label(end).next().is_some();
        let dialog = ["Cancel", "Close"].into_iter().find(ends);
        if let Some(end) = dialog {
            self.click(end);
        }
        dialog.is_some() || self.content() != before
    }

    /// Enabled buttons and check boxes inside `area`.
    fn commands(&self, area: impl Fn(egui::Rect) -> bool) -> BTreeSet<String> {
        use egui::accesskit::Role;
        self.harness
            .query_all_by(|node| matches!(node.role(), Role::Button | Role::CheckBox))
            .filter(|node| node.accesskit_node().raw_bounds().is_some())
            .filter(|node| area(node.rect()) && !node.accesskit_node().is_disabled())
            // The entry for the current choice has nothing to change.
            .filter(|node| {
                let chosen =
                    node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True);
                !(chosen && egui::Popup::is_any_open(&self.harness.ctx))
            })
            .filter_map(|node| node.accesskit_node().label())
            .collect()
    }

    /// The document and the expression being edited.
    fn content(&self) -> String {
        let state = self.harness.state();
        let editor = state.struct_editor().map(|editor| editor.stmt());
        // Text being edited is only in the sheet on screen.
        let texts: Vec<_> = state
            .sheet()
            .regions
            .iter()
            .filter(|region| matches!(region.kind, RegionDisplayKind::RichText { .. }))
            .collect();
        let warnings = state.preferences().redefinition_warnings;
        format!(
            "{:?}\n{texts:?}\n{editor:?}\n{warnings:?}",
            state.document().worksheet
        )
    }

    /// Everything a click could change: the document and what is on screen.
    fn snapshot(&self) -> String {
        let mut text = self.content();
        for node in self.harness.query_all_by(|_| true) {
            let inner = node.accesskit_node();
            text += &format!(
                "\n{:?} {:?} {:?} {:?} {:?}",
                inner.role(),
                inner.label(),
                inner.value(),
                inner.toggled(),
                inner.raw_bounds()
            );
        }
        text
    }
}

#[derive(Clone, Copy)]
enum Step {
    Click(&'static str),
    Tab(&'static str),
    Type(&'static str),
    Key(egui::Key),
    SelectAll,
    /// Click the page here.
    Page(f32, f32),
}

/// Click everything on `tab` after `steps`; returns the commands without
/// effect.
fn dead_commands(steps: &[Step], tab: &'static str) -> Vec<String> {
    let ribbon = |rect: egui::Rect| rect.top() > 69.0 && rect.bottom() < 162.0;
    let mut steps = steps.to_vec();
    steps.push(Step::Tab(tab));
    let start = Fixture::after(&steps);
    let everything = start.commands(|_| true);
    let commands = start.commands(ribbon);
    assert!(!commands.is_empty(), "{tab} is empty");
    let mut dead = Vec::new();
    for command in &commands {
        let skipped = [&NATIVE_DIALOGS[..], &CURRENT_CHOICES[..]].concat();
        if skipped.contains(&command.as_str()) {
            continue;
        }
        let mut fixture = Fixture::after(&steps);
        let before = fixture.snapshot();
        fixture.click(command);
        if fixture.snapshot() == before {
            dead.push(format!("{tab} > {command}"));
            continue;
        }
        if !egui::Popup::is_any_open(&fixture.harness.ctx) {
            continue;
        }
        let entries = fixture.commands(|_| true);
        // Pointing and typing in the matrix picker has tests of its own.
        // An equation breaks after an operator, and there is none here. Neither
        // is there a spelling mistake.
        let inserts = |entry: &&String| {
            !entry.contains("crease ")
                && !["Matrix size", "Equation break", "Next mistake"].contains(&&***entry)
        };
        // One app serves several entries. An entry that does nothing after the
        // others gets a second chance in a fresh one.
        fixture = Fixture::after(&steps);
        for (index, entry) in entries.difference(&everything).filter(inserts).enumerate() {
            // Expressions must not grow without limit, and the name of some
            // commands contains the current choice.
            if index % 10 == 9 || fixture.harness.query_all_by_label(command).next().is_none() {
                fixture = Fixture::after(&steps);
            }
            if !fixture.choose(command, entry) {
                fixture = Fixture::after(&steps);
                if !fixture.choose(command, entry) {
                    dead.push(format!("{tab} > {command} > {entry}"));
                }
            }
        }
    }
    dead
}

fn check(steps: &[Step], tab: &'static str) {
    let dead = dead_commands(steps, tab);
    assert!(dead.is_empty(), "without effect:\n{}", dead.join("\n"));
}

#[test]
fn insert_tab() {
    check(&[], "Insert");
}

#[test]
fn math_tab_on_an_empty_page() {
    check(&[], "Math");
}

const EDIT_MATH: [Step; 3] = [
    Step::Click("Math region"),
    Step::Key(egui::Key::Enter),
    Step::Type("x"),
];

#[test]
fn math_tab_while_editing() {
    check(&EDIT_MATH, "Math");
}

#[test]
fn results_tab() {
    check(&[], "Results");
}

#[test]
fn calculate_tab() {
    check(&[], "Calculate");
}

#[test]
fn page_tab() {
    check(&[], "Page");
}

#[test]
fn text_tab() {
    let steps = [
        Step::Click("Text box"),
        Step::Page(360.0, 480.0),
        Step::Type("words"),
        Step::SelectAll,
    ];
    check(&steps, "Text");
}

#[test]
fn xy_plot_tab() {
    check(&[Step::Click("XY plot")], "Plot");
}

#[test]
fn surface_plot_tab() {
    check(&[Step::Click("3D plot")], "Plot");
}

#[test]
fn matrix_tab() {
    let steps = [
        Step::Click("Math"),
        Step::Click("Matrices"),
        Step::Click("Insert matrix"),
    ];
    check(&steps, "Matrix");
}

#[test]
fn area_tab() {
    check(&[Step::Click("Collapsible area")], "Area");
}
