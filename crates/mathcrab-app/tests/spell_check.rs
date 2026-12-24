//! Finding and correcting unknown words in the running program.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mathcrab_app::app::MathcrabApp;
use mathcrab_app::spelling::{Language, SpellChecker, words_to_check};
use mathcrab_app::startup::StartupOptions;
use mathcrab_document::{
    InlineNode, Paragraph, Position, RegionKind, RichTextDocument, TextRunStyle, TextScript,
    Worksheet, from_mcrab_str, to_mcrab_string,
};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct Fixture {
    harness: Harness<'static, MathcrabApp>,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn paragraph(text: &str) -> Paragraph {
    Paragraph {
        inlines: vec![InlineNode::run(text, TextRunStyle::default())],
        ..Paragraph::default()
    }
}

impl Fixture {
    fn new(text: &str) -> Self {
        // Without a frame in which the words are still being read.
        Language::EnglishUs.load();
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-spelling-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let mut sheet = Worksheet::new("Text");
        let document = RichTextDocument {
            paragraphs: vec![paragraph(text)],
            ..RichTextDocument::default()
        };
        sheet.add(
            Position { x: 90.0, y: 90.0 },
            RegionKind::RichText(document),
        );
        let path = dir.join("text.mcrab");
        fs::write(&path, to_mcrab_string(&sheet).unwrap()).unwrap();
        let options = StartupOptions { open: Some(path) };
        let app = MathcrabApp::with_preferences_path(options, Some(dir.join("preferences.conf")));
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1200.0, 900.0))
            .build_ui_state(|ui, app: &mut MathcrabApp| app.show(ui), app);
        harness.run();
        Self { harness, dir }
    }

    fn next_mistake(&mut self) {
        self.harness.key_press(egui::Key::F7);
        self.harness.run();
    }

    fn choose(&mut self, label: &str) {
        self.harness.get_by_label(label).click();
        self.harness.run();
    }

    fn offers(&self, label: &str) -> bool {
        self.harness.query_by_label(label).is_some()
    }

    fn worksheet(&mut self) -> Worksheet {
        self.harness
            .key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        self.harness.run();
        from_mcrab_str(&fs::read_to_string(self.dir.join("text.mcrab")).unwrap()).unwrap()
    }

    fn text(&mut self) -> String {
        match &self.worksheet().regions()[0].kind {
            RegionKind::RichText(text) => text.plain_text(),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_suggestion_replaces_the_word() {
    let mut fixture = Fixture::new("The lenght of teh beam.");
    fixture.next_mistake();
    fixture.choose("length");
    fixture.next_mistake();
    fixture.choose("the");
    assert_eq!(fixture.text(), "The length of the beam.");
    fixture.next_mistake();
    assert!(!fixture.offers("Add to dictionary"));
}

#[test]
fn f7_goes_on_while_the_menu_is_open_and_starts_again_at_the_top() {
    let mut fixture = Fixture::new("The lenght of teh beam.");
    fixture.next_mistake();
    assert!(fixture.offers("length"));
    fixture.next_mistake();
    assert!(fixture.offers("the") && !fixture.offers("length"));
    fixture.next_mistake();
    assert!(fixture.offers("length"));
}

#[test]
fn ignored_words_are_saved_in_the_worksheet() {
    let mut fixture = Fixture::new("Values from Leonding.");
    fixture.next_mistake();
    fixture.choose("Ignore in this worksheet");
    fixture.next_mistake();
    assert!(!fixture.offers("Ignore in this worksheet"));
    let ignored = fixture.worksheet().spelling.ignored;
    assert_eq!(ignored, BTreeSet::from(["Leonding".to_owned()]));
}

#[test]
fn added_words_are_kept_in_a_file_and_can_be_removed() {
    let mut fixture = Fixture::new("Values from Leonding.");
    let file = fixture.dir.join("dictionary.txt");
    fixture.next_mistake();
    fixture.choose("Add to dictionary");
    assert_eq!(fs::read_to_string(&file).unwrap(), "Leonding\n");
    let reopened = SpellChecker::new(Some(file.clone()));
    assert!(!reopened.is_unknown(Language::EnglishUs, "Leonding"));

    fixture.choose("Text");
    fixture.choose("Spelling");
    fixture.choose("My dictionary…");
    fixture.choose("Remove Leonding");
    assert_eq!(fs::read_to_string(&file).unwrap(), "");
}

#[test]
fn the_check_can_be_switched_off_and_the_language_changed() {
    let mut fixture = Fixture::new("Die Berechung der Kraft.");
    Language::German.load();
    fixture.choose("Text");
    fixture.choose("Spelling");
    fixture.choose("German");
    fixture.next_mistake();
    assert!(fixture.offers("Berechnung"));
    fixture.choose("Berechnung");
    assert_eq!(fixture.text(), "Die Berechnung der Kraft.");
    let settings = fixture.worksheet().spelling;
    assert_eq!(settings.language.as_deref(), Some("de-DE"));

    fixture.choose("Spelling");
    fixture.choose("Check spelling");
    assert!(!fixture.worksheet().spelling.enabled);
}

fn unknown(language: Language, text: &str) -> Vec<String> {
    language.load();
    let checker = SpellChecker::new(None);
    let paragraph = paragraph(text);
    let words = checker.unknown_words(language, &BTreeSet::new(), &paragraph);
    words
        .into_iter()
        .map(|range| text[range].to_owned())
        .collect()
}

#[test]
fn english_and_german_text() {
    let none: [&str; 0] = [];
    let right = "It’s the engineer's “well-known” value: color, can't, e.g. 5 kN/m or mm (max).";
    assert_eq!(unknown(Language::EnglishUs, right), none);
    assert_eq!(unknown(Language::EnglishUs, "colour"), ["colour"]);
    assert_eq!(unknown(Language::EnglishUk, "colour and color"), ["color"]);

    let right = "Zunächst wird die Querschnittsfläche bzw. das Flächenträgheitsmoment, z.B. des \
                 Stahlbetonbalkens, sowie der Wärmeübergangskoeffizient temperaturabhängig \
                 berechnet. Ein- und Ausgabe: Übertragungsfunktion, Öldruck, Zahnradgetriebe.";
    assert_eq!(unknown(Language::German, right), none);
    let wrong = "die spannung im Querschnit und der Wiederstand";
    assert_eq!(
        unknown(Language::German, wrong),
        ["spannung", "Querschnit", "Wiederstand"]
    );
}

#[test]
fn best_suggestions() {
    Language::EnglishUs.load();
    Language::German.load();
    let checker = SpellChecker::new(None);
    for (language, wrong, right) in [
        (Language::EnglishUs, "teh", "the"),
        (Language::EnglishUs, "Recieve", "Receive"),
        (Language::EnglishUs, "inthe", "in the"),
        (Language::EnglishUs, "paris", "Paris"),
        (Language::German, "spannung", "Spannung"),
        (
            Language::German,
            "Temperaturdiferenz",
            "Temperaturdifferenz",
        ),
        (Language::German, "nähmlich", "nämlich"),
    ] {
        assert!(checker.is_unknown(language, wrong), "{wrong}");
        let suggestions = checker.suggestions(language, wrong);
        assert_eq!(suggestions.first().map(String::as_str), Some(right));
    }
    assert!(checker.suggestions(Language::German, "Xqzwvbnm").is_empty());
}

#[test]
fn only_prose_is_checked() {
    let text = "a bc PDF kWh x1 www.site.net/abc mail@home.net C:\\temp file_name it's $";
    let words: Vec<_> = (words_to_check(&paragraph(text)).into_iter())
        .map(|range| &text[range])
        .collect();
    assert_eq!(words, ["bc", "it's"]);

    // The index of `Fmax` belongs to a symbol, not to a word.
    let script = TextRunStyle {
        script: TextScript::Subscript,
        ..TextRunStyle::default()
    };
    let symbol = Paragraph {
        inlines: vec![
            InlineNode::run("load Fo", TextRunStyle::default()),
            InlineNode::run("maxx", script),
            InlineNode::run(" ist", TextRunStyle::default()),
        ],
        ..Paragraph::default()
    };
    let words = words_to_check(&symbol);
    assert_eq!(words, [0..4, 12..15]);
}

#[test]
fn a_long_text_is_checked_quickly_again() {
    Language::EnglishUs.load();
    let checker = SpellChecker::new(None);
    let text = paragraph(&"The bending moment is calulated from the lenght. ".repeat(400));
    let check = || checker.unknown_words(Language::EnglishUs, &BTreeSet::new(), &text);
    assert_eq!(check().len(), 800);
    // A frame in a release build takes far less than this debug build. The best
    // of a few runs counts, as other programs may keep the machine busy.
    let best = (0..5)
        .map(|_| {
            let start = Instant::now();
            check();
            start.elapsed()
        })
        .min()
        .unwrap();
    assert!(best.as_millis() < 100, "{best:?}");
}

#[test]
fn settings_survive_saving_and_strange_files_are_refused() {
    let mut sheet = Worksheet::new("Text");
    assert!(!to_mcrab_string(&sheet).unwrap().contains("spelling"));
    sheet.spelling.enabled = false;
    sheet.spelling.language = Some("fr-FR".to_owned());
    sheet.spelling.ignored = BTreeSet::from(["Größe".to_owned(), "O'Neil".to_owned()]);
    let text = to_mcrab_string(&sheet).unwrap();
    assert_eq!(from_mcrab_str(&text).unwrap().spelling, sheet.spelling);
    let bad = text.replace("fr-FR", "../../fr");
    assert!(from_mcrab_str(&bad).is_err());
}
