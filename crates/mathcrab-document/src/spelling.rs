//! Spell check settings of a worksheet.

use std::collections::BTreeSet;

/// The most words a worksheet can ignore.
pub const MAX_IGNORED_WORDS: usize = 10_000;
/// The most bytes of a language tag.
pub const MAX_LANGUAGE_TAG_BYTES: usize = 35;
/// The most bytes of an ignored word.
pub const MAX_IGNORED_WORD_BYTES: usize = 512;

/// How the text of a worksheet is checked for spelling mistakes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellingSettings {
    /// Unknown words are marked.
    pub enabled: bool,
    /// Language tag such as `en-US`; `None` for the usual language of the
    /// person who opens the worksheet.
    pub language: Option<String>,
    /// Words that count as right in this worksheet.
    pub ignored: BTreeSet<String>,
}

impl Default for SpellingSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            language: None,
            ignored: BTreeSet::new(),
        }
    }
}

impl SpellingSettings {
    /// Whether `tag` is written like a language tag.
    pub fn is_language_tag(tag: &str) -> bool {
        tag.len() <= MAX_LANGUAGE_TAG_BYTES
            && tag.split('-').all(|part| {
                (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
            })
    }

    /// Whether `word` can be ignored.
    pub fn is_ignorable(word: &str) -> bool {
        !word.is_empty()
            && word.len() <= MAX_IGNORED_WORD_BYTES
            && !word.contains(char::is_whitespace)
    }
}

#[cfg(test)]
mod tests {
    use super::SpellingSettings;

    #[test]
    fn language_tags() {
        for tag in ["de", "en-US", "sr-Latn-RS"] {
            assert!(SpellingSettings::is_language_tag(tag), "{tag}");
        }
        for tag in ["", "de-", "en US", "deutschland", "../de"] {
            assert!(!SpellingSettings::is_language_tag(tag), "{tag}");
        }
    }
}
