//! Spell check of text blocks: the word lists, what counts as a word, and
//! suggestions for unknown ones.
//!
//! Everything runs offline with the lists in `dictionaries`.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Once, OnceLock};

use mathcrab_document::{InlineNode, Paragraph, TextScript, Worksheet};

use crate::rich_text_editor::{EMBEDDED_MATH_MARKER, paragraph_flat_text};

/// The most suggestions for a word.
pub const MAX_SUGGESTIONS: usize = 5;
/// Letters a word in the user's dictionary may have.
pub const MAX_WORD_CHARS: usize = 128;
/// Remembered answers before starting over.
const MAX_REMEMBERED: usize = 50_000;

/// A language that can be checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Language {
    /// American English.
    #[default]
    EnglishUs,
    /// British English.
    EnglishUk,
    /// German.
    German,
}

impl Language {
    /// All languages by name.
    pub const ALL: [Self; 3] = [Self::EnglishUs, Self::EnglishUk, Self::German];

    /// Name shown to the user.
    pub const fn name(self) -> &'static str {
        match self {
            Self::EnglishUs => "English (US)",
            Self::EnglishUk => "English (UK)",
            Self::German => "German",
        }
    }

    /// Tag stored in worksheets.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::EnglishUs => "en-US",
            Self::EnglishUk => "en-GB",
            Self::German => "de-DE",
        }
    }

    /// The dictionary for a language tag such as `de-AT`.
    pub fn for_tag(tag: &str) -> Option<Self> {
        let tag = tag.to_ascii_lowercase();
        let (language, region) = tag.split_once('-').unwrap_or((&tag, ""));
        match (language, region) {
            ("en", "" | "us") => Some(Self::EnglishUs),
            ("en", _) => Some(Self::EnglishUk),
            ("de", _) => Some(Self::German),
            _ => None,
        }
    }

    fn slot(self) -> &'static OnceLock<WordList> {
        static LISTS: [OnceLock<WordList>; 3] = [const { OnceLock::new() }; 3];
        &LISTS[self as usize]
    }

    /// The words, if they have been read already.
    fn loaded(self) -> Option<&'static WordList> {
        self.slot().get()
    }

    /// Read the words now.
    pub fn load(self) {
        self.words();
    }

    fn words(self) -> &'static WordList {
        self.slot().get_or_init(|| WordList::read(self))
    }

    /// Read the words on another thread, once, and call `done` afterwards.
    fn load_in_background(self, done: impl FnOnce() + Send + 'static) {
        static STARTED: [Once; 3] = [const { Once::new() }; 3];
        STARTED[self as usize].call_once(|| {
            std::thread::spawn(move || {
                self.load();
                done();
            });
        });
    }
}

/// Mistakes that look like German compounds.
const WRONG_COMPOUNDS: [&str; 5] = [
    "wiederst",
    "wiederspr",
    "wiederleg",
    "wiederspieg",
    "standart",
];

/// Place of a word in the text of a list.
#[derive(Debug, Clone, Copy)]
struct Entry {
    start: u32,
    length: u8,
    common: bool,
}

/// All words of a language.
struct WordList {
    language: Language,
    text: String,
    /// Sorted by the bytes of the words.
    entries: Vec<Entry>,
    /// First parts of German compounds that are not words themselves.
    heads: HashSet<&'static str>,
    extra: HashSet<&'static str>,
}

impl WordList {
    fn read(language: Language) -> Self {
        let (packed, extra): (&[u8], &str) = match language {
            Language::EnglishUs | Language::EnglishUk => (
                include_bytes!("../dictionaries/en.txt.gz"),
                include_str!("../dictionaries/extra-en.txt"),
            ),
            Language::German => (
                include_bytes!("../dictionaries/de.txt.gz"),
                include_str!("../dictionaries/extra-de.txt"),
            ),
        };
        let other_region = match language {
            Language::EnglishUs => ">",
            Language::EnglishUk => "<",
            Language::German => "",
        };
        let mut text = String::new();
        let read = flate2::read::GzDecoder::new(packed).read_to_string(&mut text);
        debug_assert!(read.is_ok(), "the lists are part of the program");
        let mut entries = Vec::with_capacity(text.len() / 12);
        let mut start = 0;
        for line in text.split('\n') {
            let mut fields = line.split('\t');
            let word = fields.next().unwrap_or_default();
            let mut common = false;
            let mut elsewhere = false;
            for mark in fields {
                common |= mark == "*";
                elsewhere |= mark == other_region;
            }
            if let (false, false, Ok(from), Ok(length)) = (
                word.is_empty(),
                elsewhere,
                u32::try_from(start),
                u8::try_from(word.len()),
            ) {
                entries.push(Entry {
                    start: from,
                    length,
                    common,
                });
            }
            start += line.len() + 1;
        }
        let names = include_str!("../dictionaries/extra-common.txt").lines();
        let extra = || extra.lines();
        Self {
            language,
            text,
            entries,
            heads: extra().filter_map(|line| line.strip_suffix('-')).collect(),
            extra: extra()
                .filter(|line| !line.ends_with('-'))
                .chain(names)
                .collect(),
        }
    }

    fn word(&self, entry: Entry) -> &str {
        let start = entry.start as usize;
        &self.text[start..start + usize::from(entry.length)]
    }

    fn contains(&self, word: &str) -> bool {
        self.extra.contains(word)
            || (self.entries)
                .binary_search_by(|entry| self.word(*entry).as_bytes().cmp(word.as_bytes()))
                .is_ok()
    }

    /// Whether a word is spelled right. The first word of a sentence has a
    /// capital letter that the list does not have.
    fn accepts(&self, word: &str) -> bool {
        if self.contains(word) || uncapitalized(word).is_some_and(|word| self.contains(&word)) {
            return true;
        }
        match self.language {
            Language::EnglishUs | Language::EnglishUk => word
                .strip_suffix("'s")
                .or_else(|| word.strip_suffix("s'"))
                .is_some_and(|stem| self.accepts(stem)),
            Language::German => {
                // `wieder` and `wider` are mixed up often, and `Wiederstand`
                // looks like a compound.
                let lower = word.to_lowercase();
                !WRONG_COMPOUNDS.iter().any(|start| lower.starts_with(start))
                    && self.is_compound(word, 0)
            }
        }
    }

    /// Whether `part` starts a compound, such as `Wärme` or `Strömungs`.
    fn is_head(&self, part: &str) -> bool {
        /// Endings of nouns that get an `s` in front of the next part.
        const LINKED: [&str; 9] = [
            "ung", "heit", "keit", "schaft", "ion", "tät", "arbeit", "ing", "thek",
        ];
        const SHORTEST: usize = 4;
        let known = |part: &str| {
            let upper = capitalized(part);
            self.heads.contains(upper.as_str())
                || part.chars().count() >= SHORTEST && {
                    self.contains(&upper)
                        || uncapitalized(part).is_some_and(|lower| self.contains(&lower))
                        || self.contains(part)
                }
        };
        known(part)
            || part.strip_suffix('s').is_some_and(|stem| {
                let stem = stem.to_lowercase();
                LINKED.iter().any(|ending| stem.ends_with(ending)) && known(&stem)
            })
    }

    /// Whether `part` can be the end of a compound: a noun after a noun, or a
    /// lowercase word such as `abhängig`.
    fn is_tail(&self, part: &str) -> bool {
        const SHORT: [&str; 16] = [
            "bau", "eis", "fuß", "gas", "hub", "maß", "öl", "ort", "rad", "tag", "tor", "ton",
            "typ", "uhr", "weg", "zug",
        ];
        SHORT.contains(&part)
            || part.chars().count() >= 4
                && (self.contains(&capitalized(part)) || self.contains(part))
    }

    /// Whether the word consists of up to four known parts.
    fn is_compound(&self, word: &str, depth: usize) -> bool {
        const MOST_PARTS: usize = 4;
        if depth + 1 >= MOST_PARTS {
            return false;
        }
        word.char_indices().skip(2).any(|(at, _)| {
            let (head, tail) = word.split_at(at);
            tail.len() > 2
                && self.is_head(head)
                && (self.is_tail(tail) || self.is_compound(tail, depth + 1))
        })
    }

    /// Words that are likely meant by `word`, best first.
    fn suggestions(&self, word: &str) -> Vec<String> {
        let mut found = self.similar(word);
        let only_compounds = found.is_empty();
        let mut add = |cost: u32, text: String| {
            if !found.iter().any(|(_, known)| *known == text) {
                found.push((cost, text));
            }
        };
        // A missing space.
        for (at, _) in word.char_indices().skip(1) {
            let (left, right) = word.split_at(at);
            let known = |part: &str| {
                (part.chars().count() > 2 && self.is_common(part))
                    || [
                        "a", "I", "in", "is", "of", "to", "it", "zu", "im", "am", "an", "es",
                    ]
                    .contains(&part)
            };
            if known(left) && known(right) {
                add(15, format!("{left} {right}"));
            }
        }
        // A mistake in the last part of a compound.
        if self.language == Language::German && only_compounds {
            let longest = (word.char_indices().skip(3))
                .map(|(at, _)| word.split_at(at))
                .filter(|(head, tail)| tail.chars().count() >= 4 && self.is_head(head))
                .last();
            if let Some((head, tail)) = longest {
                for (cost, tail) in self.similar(&capitalized(tail)) {
                    let tail = uncapitalized(&tail).unwrap_or(tail);
                    add(cost, format!("{head}{tail}"));
                }
            }
        }
        found.sort();
        let worst = found.first().map_or(0, |(cost, _)| cost + 9);
        found.retain(|(cost, _)| *cost <= worst);
        let mut texts: Vec<String> = Vec::new();
        for (_, text) in found {
            let text = if starts_uppercase(word) {
                capitalized(&text)
            } else {
                text
            };
            let lower = text.to_lowercase();
            if !texts.iter().any(|known| known.to_lowercase() == lower) {
                texts.push(text);
            }
        }
        texts.truncate(MAX_SUGGESTIONS);
        texts
    }

    fn is_common(&self, word: &str) -> bool {
        self.language == Language::German && self.contains(word)
            || (self.entries)
                .binary_search_by(|entry| self.word(*entry).as_bytes().cmp(word.as_bytes()))
                .is_ok_and(|at| self.entries[at].common)
    }

    /// Words of the list with at most two mistakes, with a cost each.
    fn similar(&self, word: &str) -> Vec<(u32, String)> {
        let wanted: Vec<char> = word.to_lowercase().chars().collect();
        let most = if wanted.len() <= 4 { 1 } else { 2 };
        let wanted_letters = letter_set(word);
        let mut distance = Distance::default();
        let mut found = Vec::new();
        let listed = (self.entries.iter()).map(|entry| (self.word(*entry), entry.common));
        let extra = self.extra.iter().map(|word| (*word, false));
        for (candidate, common) in listed.chain(extra) {
            // A letter takes at most two bytes in these languages.
            if candidate.len() + most < wanted.len() || candidate.len() > 2 * (wanted.len() + most)
            {
                continue;
            }
            // Every mistake adds and removes at most one letter, which has at
            // most two bytes. This is much faster than counting them.
            let letters = letter_set(candidate);
            let different = |set: u32| set.count_ones() as usize > 2 * most;
            if different(wanted_letters & !letters) || different(letters & !wanted_letters) {
                continue;
            }
            let Some(mistakes) = distance.between(&wanted, candidate, most) else {
                continue;
            };
            let mut cost = 10 * mistakes as u32;
            let other_start = candidate.chars().next().map(lowercase) != wanted.first().copied();
            cost += if other_start { 6 } else { 0 };
            cost += if common { 0 } else { 4 };
            cost += u32::from(starts_uppercase(candidate) != starts_uppercase(word));
            // Swapped or doubled letters are typing mistakes more often than
            // a different word.
            let mut letters: Vec<char> = candidate.chars().map(lowercase).collect();
            let mut typed = wanted.clone();
            if mistakes == 1 && letters.len() != typed.len() {
                letters.dedup();
                typed.dedup();
                cost -= if letters == typed { 5 } else { 0 };
            } else if mistakes == 1 {
                letters.sort_unstable();
                typed.sort_unstable();
                cost -= if letters == typed { 5 } else { 0 };
            }
            found.push((cost, candidate.to_owned()));
        }
        found.sort();
        found.truncate(3 * MAX_SUGGESTIONS);
        found
    }
}

/// Counts missing, additional, wrong and swapped letters.
#[derive(Default)]
struct Distance {
    rows: [Vec<usize>; 3],
    other: Vec<char>,
}

impl Distance {
    /// Mistakes between two words, `None` for more than `most`.
    fn between(&mut self, word: &[char], other: &str, most: usize) -> Option<usize> {
        self.other.clear();
        self.other.extend(other.chars().map(lowercase));
        let (width, height) = (word.len(), self.other.len());
        if width.abs_diff(height) > most {
            return None;
        }
        let [before, last, row] = &mut self.rows;
        last.clear();
        last.extend(0..=width);
        for y in 1..=height {
            row.clear();
            row.push(y);
            let mut best = y;
            for x in 1..=width {
                let same = word[x - 1] == self.other[y - 1];
                let mut value = (last[x - 1] + usize::from(!same))
                    .min(last[x] + 1)
                    .min(row[x - 1] + 1);
                if x > 1
                    && y > 1
                    && word[x - 1] == self.other[y - 2]
                    && word[x - 2] == self.other[y - 1]
                {
                    value = value.min(before[x - 2] + 1);
                }
                best = best.min(value);
                row.push(value);
            }
            if best > most {
                return None;
            }
            std::mem::swap(before, last);
            std::mem::swap(last, row);
        }
        Some(last[width]).filter(|mistakes| *mistakes <= most)
    }
}

/// The letters of a word as bits, the same for capital and small letters.
fn letter_set(word: &str) -> u32 {
    word.bytes().fold(0, |set, byte| set | 1 << (byte & 31))
}

fn lowercase(letter: char) -> char {
    letter.to_lowercase().next().unwrap_or(letter)
}

fn starts_uppercase(word: &str) -> bool {
    word.starts_with(char::is_uppercase)
}

fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(letters).collect()
}

/// The word with a small first letter, `None` if it has one already.
fn uncapitalized(word: &str) -> Option<String> {
    let mut letters = word.chars();
    let first = letters.next().filter(|first| first.is_uppercase())?;
    Some(first.to_lowercase().chain(letters).collect())
}

/// The word as the lists write it.
fn plain(word: &str) -> String {
    word.replace('’', "'")
}

/// Byte ranges of the words of a paragraph that are worth checking, in its
/// flattened text.
///
/// Left out are embedded math, addresses and paths, anything with digits,
/// abbreviations and names in capitals such as `PDF` or `kN`, symbols with an
/// index, and single letters.
pub fn words_to_check(paragraph: &Paragraph) -> Vec<Range<usize>> {
    let text = paragraph_flat_text(paragraph);
    let scripts = script_ranges(paragraph);
    let has_index = |word: &Range<usize>| {
        scripts
            .iter()
            .any(|script| script.start <= word.end && word.start <= script.end)
    };
    let mut words = Vec::new();
    let separates = |c: char| c.is_whitespace() || c == EMBEDDED_MATH_MARKER;
    let mut start = 0;
    for chunk in text.split(separates) {
        let from = start;
        // Every separator before the end is one character.
        start += chunk.len()
            + text[start + chunk.len()..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        if !is_prose(chunk) {
            continue;
        }
        let is_letter = |c: char| c.is_alphabetic() || matches!(c, '\'' | '’' | '\u{ad}');
        let mut at = from;
        for part in chunk.split(|c| !is_letter(c)) {
            let part_start = at;
            at += part.len();
            at += text[at..].chars().next().map_or(0, char::len_utf8);
            let quotes = |c| matches!(c, '\'' | '’');
            let word = part.trim_start_matches(quotes);
            let word_start = part_start + part.len() - word.len();
            let word = word.trim_end_matches(quotes);
            let range = word_start..word_start + word.len();
            if is_checkable(word) && !has_index(&range) {
                words.push(range);
            }
        }
    }
    words
}

/// Whether the text between two spaces is language.
fn is_prose(chunk: &str) -> bool {
    let letter = char::is_alphabetic;
    let dotted = || {
        let mut parts = chunk.split('.').peekable();
        std::iter::from_fn(|| Some((parts.next()?, parts.peek().copied()?)))
            .any(|(left, right)| left.ends_with(letter) && right.starts_with(letter))
    };
    !chunk.contains(|c: char| c.is_numeric() || matches!(c, '@' | '_' | '\\' | '#' | '='))
        && !chunk.contains("://")
        && !dotted()
}

fn is_checkable(word: &str) -> bool {
    let mut letters = word.chars();
    let first = letters.next();
    let latin = |c: char| c < '\u{250}' || c == '’';
    first.is_some_and(latin)
        && letters.clone().next().is_some()
        && letters.all(|c| latin(c) && !c.is_uppercase())
}

/// Ranges of raised and lowered text.
fn script_ranges(paragraph: &Paragraph) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut at = 0;
    for inline in &paragraph.inlines {
        let mut run = |text: &str, script: TextScript| {
            if script != TextScript::Normal && !text.trim().is_empty() {
                ranges.push(at..at + text.len());
            }
            at += text.len();
        };
        match inline {
            InlineNode::Run { text, style } => run(text, style.script),
            InlineNode::Hyperlink { runs, .. } => {
                for part in runs {
                    run(&part.text, part.style.script);
                }
            }
            InlineNode::EmbeddedMath { .. } => at += EMBEDDED_MATH_MARKER.len_utf8(),
        }
    }
    ranges
}

/// Checks words with the lists and the user's own dictionary.
#[derive(Debug, Default)]
pub struct SpellChecker {
    path: Option<PathBuf>,
    own: BTreeSet<String>,
    remembered: RefCell<HashMap<Language, HashMap<String, bool>>>,
}

impl SpellChecker {
    /// A checker with the words in the file at `path`. Without a path, added
    /// words last until the program ends.
    pub fn new(path: Option<PathBuf>) -> Self {
        let text = path.as_deref().map(std::fs::read_to_string);
        let text = text.and_then(Result::ok).unwrap_or_default();
        let words = text.trim_start_matches('\u{feff}').lines().map(str::trim);
        Self {
            own: words.filter(|word| !word.is_empty()).map(plain).collect(),
            path,
            remembered: RefCell::default(),
        }
    }

    /// The file with the user's words beside the one with the preferences.
    pub fn path_for_preferences(preferences: &Path) -> Option<PathBuf> {
        preferences
            .parent()
            .map(|folder| folder.join("dictionary.txt"))
    }

    /// Whether `language` can be checked now. Otherwise its words are read in
    /// the background, and `done` is called afterwards.
    pub fn ready(&self, language: Language, done: impl FnOnce() + Send + 'static) -> bool {
        language.loaded().is_some() || {
            language.load_in_background(done);
            false
        }
    }

    /// Whether `word` is unknown. Nothing is unknown before the list is read.
    pub fn is_unknown(&self, language: Language, word: &str) -> bool {
        let Some(list) = language.loaded() else {
            return false;
        };
        let mut remembered = self.remembered.borrow_mut();
        let answers = remembered.entry(language).or_default();
        if let Some(unknown) = answers.get(word) {
            return *unknown;
        }
        let spelled = plain(word).replace('\u{ad}', "");
        let own = |word: &str| self.own.contains(word);
        let unknown = !(own(&spelled)
            || uncapitalized(&spelled).is_some_and(|word| own(&word))
            || mathcrab_core::lookup_unit_info(&spelled).is_some()
            || list.accepts(&spelled));
        if answers.len() >= MAX_REMEMBERED {
            answers.clear();
        }
        answers.insert(word.to_owned(), unknown);
        unknown
    }

    /// Ranges of the unknown words in the flattened text of a paragraph.
    pub fn unknown_words(
        &self,
        language: Language,
        ignored: &BTreeSet<String>,
        paragraph: &Paragraph,
    ) -> Vec<Range<usize>> {
        let text = paragraph_flat_text(paragraph);
        let mut words = words_to_check(paragraph);
        words.retain(|range| {
            let word = &text[range.clone()];
            self.is_unknown(language, word) && !ignored.contains(&plain(word))
        });
        words
    }

    /// Words that are likely meant by `word`, best first.
    pub fn suggestions(&self, language: Language, word: &str) -> Vec<String> {
        let word = plain(word).replace('\u{ad}', "");
        let mut suggestions = language
            .loaded()
            .map(|list| list.suggestions(&word))
            .unwrap_or_default();
        let letters: Vec<char> = word.to_lowercase().chars().collect();
        let mut distance = Distance::default();
        let own = (self.own.iter())
            .filter(|own| {
                distance.between(&letters, own, 1).is_some() && !suggestions.contains(own)
            })
            .cloned()
            .collect::<Vec<_>>();
        suggestions.splice(0..0, own);
        suggestions.truncate(MAX_SUGGESTIONS);
        suggestions
    }

    /// The user's words in alphabetical order.
    pub fn own_words(&self) -> impl Iterator<Item = &str> {
        self.own.iter().map(String::as_str)
    }

    /// Add a word to the user's dictionary.
    pub fn add(&mut self, word: &str) -> std::io::Result<()> {
        let word = plain(word.trim());
        if !word.is_empty() && word.chars().count() <= MAX_WORD_CHARS {
            self.own.insert(word);
        }
        self.save()
    }

    /// Remove a word from the user's dictionary.
    pub fn remove(&mut self, word: &str) -> std::io::Result<()> {
        self.own.remove(word);
        self.save()
    }

    fn save(&mut self) -> std::io::Result<()> {
        self.remembered.borrow_mut().clear();
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let text: String = self.own.iter().map(|word| format!("{word}\n")).collect();
        std::fs::write(path, text)
    }
}

/// The language the text of a worksheet is checked in; `None` if it is not
/// checked. `usual` is the language of worksheets that do not name one.
pub fn language_of(worksheet: &Worksheet, usual: Language) -> Option<Language> {
    let settings = &worksheet.spelling;
    if !settings.enabled {
        return None;
    }
    match &settings.language {
        Some(tag) => Language::for_tag(tag),
        None => Some(usual),
    }
}

/// The word as it is stored in the ignored words of a worksheet.
pub fn stored_word(word: &str) -> String {
    plain(word)
}
